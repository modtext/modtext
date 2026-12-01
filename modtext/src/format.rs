//! Prints events as %Text the way a person would write it: with shorthand.
//!
//! This is the parser run backwards, and it works from the same table of shorthand in the
//! language.  It handles one top-level block at a time.  For each it writes the most readable
//! form it can, then reads that form back and compares: shorthand is only used where it reads
//! back as exactly the block it was given.  Failing that it writes the block out in full, and
//! failing that it uses the long form, which always reads back.

use crate::diagnostics::Diagnostics;
use crate::event::{Balance, Event, Param, Span, Tag};
use crate::longform::{self, Error};
use crate::module::{Body, Language, Level};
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

/// Events with everything which does not affect meaning removed: where blocks were written,
/// and how runs of text happen to be divided.
fn normalized<'a>(events: impl IntoIterator<Item = Event<'a>>) -> Vec<Event<'a>> {
    let mut out: Vec<Event<'a>> = Vec::new();
    for event in events {
        match event {
            Event::Start(mut tag) => {
                tag.span = None;
                out.push(Event::Start(tag));
            }
            Event::Text(text) if text.is_empty() => {}
            Event::Text(text) => match out.last_mut() {
                Some(Event::Text(previous)) => previous.to_mut().push_str(&text),
                _ => out.push(Event::Text(text)),
            },
            Event::End => out.push(Event::End),
        }
    }
    out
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
    /// One top-level block, in the most readable form which reads back as itself.
    fn top(&self, node: &Node) -> String {
        let mut expected = vec![Event::start(self.language.document(), vec![], Span::new(0, 0))];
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
            let mut candidate = String::new();
            self.explicit(tag, children, &mut candidate);
            if reads_back(&candidate) {
                return candidate;
            }
        }
        let long = longform::to_string(expected, self.language).unwrap_or_default();
        long.trim_end().to_string()
    }

    /// The shorthand for a block which stands on its own lines, if it has one.
    fn sugar(&self, tag: &Tag, children: &[Node]) -> Option<String> {
        let language = self.language;
        let name = tag.processor.as_ref();

        if language.paragraph() == Some(name) && tag.params.is_empty() {
            let text = self.lines(children, false)?;
            return (!text.is_empty()).then_some(text);
        }
        if let Some((symbol, max, _)) = language.prefix().filter(|(.., n)| *n == name) {
            if let [Param::Int(level)] = tag.params.as_slice() {
                let mut text = String::new();
                self.inline(children, &mut text);
                let fits = (1..=max as i64).contains(level) && !text.contains('\n');
                let marks = (symbol as char).to_string().repeat(*level as usize);
                return (fits && text == text.trim()).then(|| format!("{marks} {text}"));
            }
        }
        if let Some((symbol, _)) = language.line().filter(|(_, n)| *n == name) {
            let text = text_of(children).filter(|t| !t.contains('\n') && tag.params.is_empty())?;
            let symbol = symbol as char;
            return Some(if text.is_empty() { symbol.to_string() } else { format!("{symbol} {text}") });
        }
        if let Some((fence, _)) = language.fence().filter(|(_, n)| *n == name) {
            let info = match tag.params.as_slice() {
                [] => "",
                [Param::Symbol(info) | Param::Str(info)] => info.as_ref(),
                _ => return None,
            };
            let text = text_of(children)?;
            let fits = !info.contains('\n') && text.lines().all(|line| line.trim_end() != fence);
            return fits.then(|| match text.as_str() {
                "" => format!("{fence}{info}\n{fence}"),
                text => format!("{fence}{info}\n{text}\n{fence}"),
            });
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
                if tag.processor != item || marker.is_empty() {
                    return None;
                }
                for c in marker.chars() {
                    if matches!(c, '\\' | ')') {
                        out.push('\\');
                    }
                    out.push(c);
                }
                out.push(')');
                let text = self.lines(children, true)?;
                if !text.is_empty() {
                    out.push(' ');
                    out.push_str(&text);
                }
                out.push('\n');
            }
            out.pop();
            return (!out.is_empty()).then_some(out);
        }
        None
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
            let starts_something = parser::fenced(language, line).is_some()
                || parser::prefixed(language, line).is_some()
                || parser::line_block(language, line).is_some();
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
            if let Some(symbol) = language.delimiter_for(&tag.processor, &tag.params) {
                // The same conditions the parser puts on a symbol opening and closing.
                let before_ok = out.chars().next_back().is_none_or(|c| !c.is_alphanumeric());
                let after_ok = match nodes.get(index + 1) {
                    Some(Node::Text(text)) => text.chars().next().is_some_and(|c| !c.is_alphanumeric()),
                    _ => true,
                };
                let edge = |node: Option<&Node>, first: bool| match node {
                    Some(Node::Text(text)) => {
                        let c = if first { text.chars().next() } else { text.chars().next_back() };
                        c.is_some_and(|c| !c.is_whitespace())
                    }
                    Some(Node::Block(..)) => true,
                    None => false,
                };
                if before_ok && after_ok && edge(children.first(), true) && edge(children.last(), false) {
                    out.push(symbol);
                    self.inline(children, out);
                    out.push(symbol);
                    continue;
                }
            }
            if let Some((symbol, _)) = language.verbatim().filter(|(_, n)| *n == tag.processor) {
                let symbol = symbol as char;
                let name = match tag.params.as_slice() {
                    [] => Some(None),
                    [Param::Symbol(name)] if parser::is_ident(name) => Some(Some(name)),
                    _ => None,
                };
                let text = text_of(children).filter(|t| !t.is_empty() && !t.contains(symbol));
                if let (Some(name), Some(text)) = (name, text) {
                    out.push(symbol);
                    if let Some(name) = name {
                        out.push_str(&format!("[{name}] "));
                    }
                    out.push_str(&text);
                    out.push(symbol);
                    continue;
                }
            }
            self.explicit(tag, children, out);
        }
    }

    /// Text, with every character which could be read as markup escaped.
    fn text(&self, text: &str, out: &mut String) {
        let language = self.language;
        let mut previous = out.chars().next_back();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            // At the end of the run what follows is not known, so the worst is assumed.
            let next = chars.peek().copied();
            let escape = match c {
                '\\' | '{' | '}' => true,
                // Only a name and then parameters make a block: a brace would be escaped.
                '%' => {
                    let mut rest = chars.clone().skip_while(|c| c.is_alphanumeric() || "_-".contains(*c));
                    next.is_some_and(char::is_alphabetic) && rest.next() == Some('[')
                }
                _ if !c.is_ascii() => false,
                _ if language.verbatim().is_some_and(|(symbol, _)| symbol == c as u8) => true,
                _ if language.delimiter(c as u8).is_some() => {
                    let opens = previous.is_none_or(|p| !p.is_alphanumeric())
                        && next.is_none_or(|n| !n.is_whitespace());
                    let closes = previous.is_none_or(|p| !p.is_whitespace())
                        && next.is_none_or(|n| !n.is_alphanumeric());
                    opens || closes
                }
                _ => false,
            };
            if escape {
                out.push('\\');
            }
            out.push(c);
            previous = Some(c);
        }
    }
}

/// Write events as %Text with shorthand, in the given language.
pub fn write<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    out: &mut W,
) -> Result<(), Error> {
    let printer = Printer { language };
    let mut balance = Balance::default();
    // The blocks open below the root, each with the children gathered so far.
    let mut open: Vec<(Tag<'a>, Vec<Node<'a>>)> = Vec::new();
    let mut written = false;
    let mut emit = |node: Node<'a>, out: &mut W| -> io::Result<()> {
        if std::mem::replace(&mut written, true) {
            out.write_all(b"\n")?;
        }
        out.write_all(printer.top(&node).as_bytes())?;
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
        Err(Error::Stream(e)) => Err(e),
        Err(Error::Io(e)) => unreachable!("writing to memory cannot fail: {e}"),
    }
}
