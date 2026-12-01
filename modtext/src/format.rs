//! Prints events as %Text the way a person would write it: with shorthand.
//!
//! This is the parser run backward, and it works from the same table of shorthand in the
//! language.  It handles one top-level block at a time.  For each it writes the most readable
//! form it can, then reads that form back and compares: shorthand is only used where it reads
//! back as exactly the block it was given.  Failing that it writes the block out in full, and
//! failing that it uses the long form, which always reads back.

use crate::diagnostics::Diagnostics;
use crate::event::WriteError;
use crate::event::{normalized, Balance, Event, Param, Span, Tag};
use crate::longform;
use crate::module::{literal_after, Body, Language, Level, LineRule, Part, TextRule};
use crate::parser;
use std::borrow::Cow;
use std::io;

enum Node<'a> {
    Text(Cow<'a, str>),
    Block(Tag<'a>, Vec<Node<'a>>),
}

fn events_of<'a>(node: &Node<'a>, out: &mut Vec<Event<'a>>) {
    match node {
        Node::Text(text) => out.push(Event::Text(text.clone())),
        Node::Block(tag, children) => {
            out.push(Event::Start(tag.clone()));
            for child in children {
                events_of(child, out);
            }
            out.push(Event::End);
        }
    }
}

fn text_of(children: &[Node]) -> Option<String> {
    let mut text = String::new();
    for child in children {
        match child {
            Node::Text(t) => text.push_str(t),
            Node::Block(..) => return None,
        }
    }
    Some(text)
}

struct Printer<'l> {
    language: &'l Language,
}

impl Printer<'_> {
    /// A block which stands on its own lines, in the most readable form which reads back as
    /// itself.  Blocks within it are written the same way, each checked on its own.
    fn block(&self, node: &Node) -> String {
        let mut expected = vec![Event::start(
            self.language.document(),
            vec![],
            Span::new(0, 0),
        )];
        events_of(node, &mut expected);
        expected.push(Event::End);
        let expected = normalized(expected);
        let reads_back = |candidate: &str| {
            let diagnostics = Diagnostics::new();
            normalized(self.language.parse(candidate, &diagnostics)) == expected
        };

        if let Node::Block(tag, children) = node {
            if let Some(candidate) = self.sugar(tag, children).filter(|c| reads_back(c)) {
                return candidate;
            }
            // Blocks which have shorthand of their own are worth setting out on their own
            // lines; otherwise the block is written out along one.
            let nested = || self.nested(tag, children).filter(|c| reads_back(c));
            let worth_nesting = children.iter().any(|child| self.has_shorthand(child));
            if let Some(candidate) = nested().filter(|_| worth_nesting) {
                return candidate;
            }
            let mut candidate = String::new();
            self.explicit(tag, children, &mut candidate);
            if reads_back(&candidate) {
                return candidate;
            }
            if let Some(candidate) = nested().filter(|_| !worth_nesting) {
                return candidate;
            }
        }
        let long = longform::to_string(expected, self.language).unwrap_or_default();
        long.trim_end().to_string()
    }

    /// Whether a node is a block which is written on lines of its own.
    fn stands_alone(&self, node: &Node) -> bool {
        matches!(node, Node::Block(tag, _) if self.language.level(&tag.processor) == Level::Block)
    }

    /// Whether a block, or something within it, would be written with shorthand for whole
    /// lines.
    fn has_shorthand(&self, node: &Node) -> bool {
        let Node::Block(tag, children) = node else {
            return false;
        };
        let language = self.language;
        let name = tag.processor.as_ref();
        language.paragraph() == Some(name)
            || language.fences().any(|(.., fence)| fence == name)
            || language.list().is_some_and(|(list, _)| list == name)
            || language
                .line_rules()
                .iter()
                .any(|rule| rule.processor == name)
            || (children.iter().all(|child| self.stands_alone(child))
                && children.iter().any(|child| self.has_shorthand(child)))
    }

    /// A block written with what it holds on lines of their own between its braces, if what
    /// it holds is all blocks.
    fn nested(&self, tag: &Tag, children: &[Node]) -> Option<String> {
        let holds_blocks = self.language.body(&tag.processor) != Body::Raw
            && !children.is_empty()
            && children.iter().all(|child| self.stands_alone(child));
        if !holds_blocks {
            return None;
        }
        let mut out = String::new();
        longform::write_tag(tag, &mut out);
        let blocks: Vec<String> = children.iter().map(|child| self.block(child)).collect();
        out.push('\n');
        out.push_str(&blocks.join("\n\n"));
        out.push_str("\n}");
        Some(out)
    }

    /// The shorthand for a block which stands on its own lines, if it has one.
    fn sugar(&self, tag: &Tag, children: &[Node]) -> Option<String> {
        let language = self.language;
        let name = tag.processor.as_ref();
        // Shorthand has nowhere to write a parameter given by name.
        if !tag.named.is_empty() {
            return None;
        }

        if language.paragraph() == Some(name) && tag.params.is_empty() {
            let text = self.lines(children, false)?;
            return (!text.is_empty()).then_some(text);
        }
        let mut lines = language
            .line_rules()
            .iter()
            .filter(|rule| rule.processor == name);
        if let Some(line) = lines.find_map(|rule| self.line(rule, tag, children)) {
            return Some(line);
        }
        if let Some((symbol, min, _)) = language.fences().find(|(.., n)| *n == name) {
            let info = match tag.params.as_slice() {
                [] => "",
                [Param::Symbol(info) | Param::Str(info)] => info.as_ref(),
                _ => return None,
            };
            let text = text_of(children)?;
            let fits = !info.contains('\n')
                && (text.is_empty() || text.ends_with('\n'))
                && !info.contains(symbol);
            // Longer than any run of the symbol which begins a line of the text, so that none
            // of them closes it.
            let run = |line: &str| line.chars().take_while(|c| *c == symbol).count();
            let length = text
                .lines()
                .map(run)
                .max()
                .map_or(min, |longest| min.max(longest + 1));
            let fence = symbol.to_string().repeat(length);
            return fits.then(|| format!("{fence}{info}\n{text}{fence}"));
        }
        if let Some((_, item)) = language.list().filter(|(n, _)| *n == name) {
            let mut out = String::new();
            for child in children {
                let Node::Block(tag, children) = child else {
                    return None;
                };
                let [Param::Str(marker)] = tag.params.as_slice() else {
                    return None;
                };
                if tag.processor != item || marker.is_empty() || !tag.named.is_empty() {
                    return None;
                }
                let mut written = String::new();
                for c in marker.chars() {
                    if matches!(c, '\\' | ')') {
                        written.push('\\');
                    }
                    written.push(c);
                }
                written.push(')');
                // What an item holds beyond its own text is written under it, indented as far
                // as its text is.
                let pad = " ".repeat(written.chars().count() + 1);
                let under = |text: &str| -> String {
                    let lines = text.lines().map(|line| match line {
                        "" => String::new(),
                        line => format!("{pad}{line}"),
                    });
                    lines.collect::<Vec<_>>().join("\n")
                };
                let own = children
                    .iter()
                    .take_while(|child| !self.stands_alone(child))
                    .count();
                let (text, blocks) = children.split_at(own);
                let paragraph = |node: &Node| matches!(node, Node::Block(tag, _) if language.paragraph() == Some(tag.processor.as_ref()));
                let content = if blocks.is_empty()
                    || (text.is_empty() && blocks.len() == 1 && paragraph(&blocks[0]))
                {
                    // Text alone; and a paragraph alone has nothing to set it apart, so it is
                    // written out in full.
                    self.lines(children, true)?
                } else if !blocks.iter().all(|block| self.stands_alone(block)) {
                    return None;
                } else if text.is_empty() {
                    // Blocks, set apart from each other by blank lines.
                    let blocks: Vec<String> =
                        blocks.iter().map(|block| self.block(block)).collect();
                    under(&blocks.join("\n\n")).trim_start().to_string()
                } else {
                    // The item's text, then blocks straight under it.
                    let mut content = self.lines(text, true)?;
                    for block in blocks {
                        content.push('\n');
                        content.push_str(&under(&self.block(block)));
                    }
                    content
                };
                out.push_str(&written);
                if !content.is_empty() {
                    out.push(' ');
                    out.push_str(&content);
                }
                out.push('\n');
            }
            out.pop();
            return (!out.is_empty()).then_some(out);
        }
        None
    }

    /// A block written as one of its processor's shorthands for a whole line, if it can be.
    fn line(&self, rule: &LineRule, tag: &Tag, children: &[Node]) -> Option<String> {
        let mut params = tag.params.iter();
        let mut out = String::new();
        let mut has_body = false;
        for part in &rule.parts {
            match part {
                Part::Lit(literal) => out.push_str(literal),
                Part::Count { symbol, max } => match params.next()? {
                    Param::Int(count) if (1..=*max as i64).contains(count) => {
                        out.extend(std::iter::repeat_n(*symbol, *count as usize));
                    }
                    _ => return None,
                },
                Part::Param(capture) => {
                    out.push_str(
                        &capture
                            .write(params.next()?)
                            .filter(|text| !text.contains('\n'))?,
                    );
                }
                Part::Given(given) => {
                    if params.next()? != given {
                        return None;
                    }
                }
                Part::Body if rule.raw => {
                    has_body = true;
                    let text = text_of(children).filter(|text| !text.contains('\n'))?;
                    // A space sets the body apart, and is not part of it.
                    if !text.is_empty() {
                        out.push(' ');
                        out.push_str(&text);
                    }
                }
                Part::Body => {
                    has_body = true;
                    let mut text = String::new();
                    self.inline(children, &mut text);
                    if text.contains('\n') || text != text.trim() {
                        return None;
                    }
                    out.push_str(&text);
                }
            }
        }
        (params.next().is_none() && (has_body || children.is_empty())).then_some(out)
    }

    /// Write a block as one of its processor's shorthands within text, if it can be.  Whether
    /// it can is settled before anything is written.
    fn shorthand(
        &self,
        rule: &TextRule,
        tag: &Tag,
        children: &[Node],
        after_ok: bool,
        out: &mut String,
    ) -> bool {
        if !tag.named.is_empty() {
            return false;
        }
        let mut params = tag.params.iter();
        let mut written = Vec::new();
        for part in &rule.parts {
            match part {
                Part::Given(given) => {
                    if !params.next().is_some_and(|param| param == given) {
                        return false;
                    }
                }
                Part::Param(capture) => {
                    match params.next().and_then(|param| capture.write(param)) {
                        Some(text) if !text.contains('\n') => written.push(text),
                        _ => return false,
                    }
                }
                Part::Count { .. } => return false,
                Part::Lit(_) | Part::Body => {}
            }
        }
        if params.next().is_some() {
            return false;
        }
        let body_at = rule.rest.iter().position(|part| *part == Part::Body);
        let mut raw_body = None;
        if rule.close.is_none() {
            match (body_at, text_of(children)) {
                (None, _) if children.is_empty() => {}
                // Raw text cannot hold whatever ends it, and there must be some.
                (Some(at), Some(text))
                    if !text.is_empty()
                        && literal_after(&rule.rest[at + 1..])
                            .is_some_and(|l| !text.contains(l)) =>
                {
                    raw_body = Some(text);
                }
                _ => return false,
            }
        } else if rule.flanking {
            // The same conditions the parser puts on where such a shorthand opens and closes.
            let before_ok = out.chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            let edge = |node: Option<&Node>, first: bool| match node {
                Some(Node::Text(text)) => {
                    let c = if first {
                        text.chars().next()
                    } else {
                        text.chars().next_back()
                    };
                    c.is_some_and(|c| !c.is_whitespace())
                }
                Some(Node::Block(..)) => true,
                None => false,
            };
            if !(before_ok
                && after_ok
                && edge(children.first(), true)
                && edge(children.last(), false))
            {
                return false;
            }
        }

        out.push_str(rule.open);
        if let Some(close) = rule.close {
            self.inline(children, out);
            out.push_str(close);
        }
        let mut written = written.into_iter();
        for (index, part) in rule.rest.iter().enumerate() {
            match part {
                Part::Lit(literal) => out.push_str(literal),
                Part::Param(_) => {
                    // A backslash keeps whatever ends the parameter from ending it early.
                    let value = written.next().unwrap_or_default();
                    let until = literal_after(&rule.rest[index + 1..]).unwrap_or("\\");
                    for (at, c) in value.char_indices() {
                        if c == '\\' || value[at..].starts_with(until) {
                            out.push('\\');
                        }
                        out.push(c);
                    }
                }
                Part::Body => out.push_str(raw_body.as_deref().unwrap_or_default()),
                Part::Given(_) | Part::Count { .. } => {}
            }
        }
        true
    }

    /// Text which runs over lines, with anything at the start of a line which would be read as
    /// the start of something else escaped.  In a list every line is at risk of being read as a
    /// new item; in a paragraph only the first is.
    fn lines(&self, children: &[Node], in_list: bool) -> Option<String> {
        if let Some(Node::Block(first, _)) = children.first() {
            // A block-level block at the start of a line would stand alone.
            if !in_list && self.language.level(&first.processor) == Level::Block {
                return None;
            }
        }
        let mut text = String::new();
        self.inline(children, &mut text);
        if text != text.trim() || text.lines().any(|line| line.trim().is_empty()) {
            return None;
        }
        let language = self.language;
        let mut out = String::with_capacity(text.len());
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let starts_something =
                parser::fenced(language, line).is_some() || language.match_line(line).is_some();
            let marker = language.list().is_some()
                && (in_list || index == 0)
                && !(in_list && index == 0)
                && parser::list_marker(line).is_some();
            match line.find(')').filter(|_| marker) {
                Some(close) => {
                    out.push_str(&line[..close]);
                    out.push('\\');
                    out.push_str(&line[close..]);
                }
                None => {
                    if starts_something {
                        out.push('\\');
                    }
                    out.push_str(line);
                }
            }
        }
        Some(out)
    }

    /// A block written out as `%Name[parameters]{body}`, with shorthand inside it.
    fn explicit(&self, tag: &Tag, children: &[Node], out: &mut String) {
        longform::write_tag(tag, out);
        match self.language.body(&tag.processor) {
            Body::Raw => {
                for c in text_of(children).unwrap_or_default().chars() {
                    if matches!(c, '\\' | '{' | '}') {
                        out.push('\\');
                    }
                    out.push(c);
                }
            }
            Body::Blocks => {
                for child in children {
                    out.push_str("\n    ");
                    self.inline(std::slice::from_ref(child), out);
                }
                if !children.is_empty() {
                    out.push('\n');
                }
            }
            Body::Markup => self.inline(children, out),
        }
        out.push('}');
    }

    fn inline(&self, nodes: &[Node], out: &mut String) {
        let language = self.language;
        for (index, node) in nodes.iter().enumerate() {
            let (tag, children) = match node {
                Node::Text(text) => {
                    self.text(text, out);
                    continue;
                }
                Node::Block(tag, children) => (tag, children),
            };
            // Whether what follows could be the end of a word.
            let after_ok = match nodes.get(index + 1) {
                Some(Node::Text(text)) => text.chars().next().is_some_and(|c| !c.is_alphanumeric()),
                _ => true,
            };
            let mut rules = language
                .text_rules()
                .iter()
                .filter(|rule| rule.processor == tag.processor);
            if rules.any(|rule| self.shorthand(rule, tag, children, after_ok, out)) {
                continue;
            }
            self.explicit(tag, children, out);
        }
    }

    /// Text, with every character which could be read as markup escaped.
    fn text(&self, text: &str, out: &mut String) {
        escape_text(self.language, text, out);
    }
}

/// Write text so that the parser reads every character back literally.  What came before it
/// is taken from the end of `out`.
pub(crate) fn escape_text(language: &Language, text: &str, out: &mut String) {
    let mut previous = out.chars().next_back();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let escape = match c {
            '\\' | '{' | '}' => true,
            // Only a name and then parameters make a block: a brace would be escaped.
            '%' => {
                let mut following = after
                    .chars()
                    .skip_while(|c| c.is_alphanumeric() || "_-".contains(*c));
                after.chars().next().is_some_and(char::is_alphabetic)
                    && following.next() == Some('[')
            }
            _ if !c.is_ascii() => false,
            _ => language.text_rules().iter().any(|rule| {
                let symbol = |literal: &str, flanking: bool| {
                    // At the end of the run what follows is not known, so the worst is assumed.
                    if !(rest.starts_with(literal) || literal.starts_with(rest)) {
                        return false;
                    }
                    let next = rest
                        .get(literal.len()..)
                        .and_then(|after| after.chars().next());
                    let opens = previous.is_none_or(|p| !p.is_alphanumeric())
                        && next.is_none_or(|n| !n.is_whitespace());
                    let closes = previous.is_none_or(|p| !p.is_whitespace())
                        && next.is_none_or(|n| !n.is_alphanumeric());
                    !flanking || opens || closes
                };
                symbol(rule.open, rule.flanking && rule.close.is_some())
                    || rule.close.is_some_and(|close| symbol(close, rule.flanking))
            }),
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
        previous = Some(c);
        rest = after;
    }
}

/// Write events as %Text with shorthand, in the given language.
pub fn write<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    out: &mut W,
) -> Result<(), WriteError> {
    let printer = Printer { language };
    let mut balance = Balance::default();
    // The blocks open below the root, each with the children gathered so far.
    let mut open: Vec<(Tag<'a>, Vec<Node<'a>>)> = Vec::new();
    let mut written = false;
    let mut emit = |node: Node<'a>, out: &mut W| -> io::Result<()> {
        if std::mem::replace(&mut written, true) {
            out.write_all(b"\n")?;
        }
        out.write_all(printer.block(&node).as_bytes())?;
        out.write_all(b"\n")
    };

    for event in events {
        match event {
            Event::Start(tag) => {
                balance.start()?;
                if balance.depth() > 1 {
                    open.push((tag, Vec::new()));
                }
            }
            Event::Text(text) => {
                balance.text()?;
                match open.last_mut() {
                    // Runs of text are joined, so that the end of a run is the end of the text.
                    Some((_, children)) => match children.last_mut() {
                        Some(Node::Text(previous)) => previous.to_mut().push_str(&text),
                        _ => children.push(Node::Text(text)),
                    },
                    None => emit(Node::Text(text), out)?,
                }
            }
            Event::End => {
                balance.end()?;
                if let Some((tag, children)) = open.pop() {
                    let node = Node::Block(tag, children);
                    match open.last_mut() {
                        Some((_, children)) => children.push(node),
                        None => emit(node, out)?,
                    }
                }
            }
        }
    }
    Ok(balance.finish()?)
}

pub fn to_string<'a>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
) -> Result<String, crate::event::StreamError> {
    let mut out = Vec::new();
    match write(events, language, &mut out) {
        Ok(()) => Ok(String::from_utf8(out).expect("%Text is UTF-8")),
        Err(WriteError::Stream(e)) => Err(e),
        Err(WriteError::Io(e)) => unreachable!("writing to memory cannot fail: {e}"),
    }
}
