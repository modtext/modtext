//! A pulldown parser: an iterator of events over %Text source.
//!
//! The rules it implements are the "Syntax reference" in REFERENCE.mt.  It works one top-level
//! block (paragraph, heading, list, ...) at a time, and every piece of text it emits is a slice
//! of the source.
//!
//! The parser never fails.  Problems are reported to the `Diagnostics` it was given, and the
//! stream it produces is well formed regardless.

use crate::diagnostics::Diagnostics;
use crate::event::{Event, Param, Span};
use crate::module::{literal_after, params_of, Body, Language, Level, Part};
use std::borrow::Cow;
use std::collections::VecDeque;

/// How deeply blocks and styles may nest.
pub const MAX_NESTING: usize = 128;

enum State {
    Start,
    Body,
    Done,
}

/// Iterates the events of a document: a `Document` block containing everything in the source.
pub struct Parser<'a> {
    src: &'a str,
    language: &'a Language,
    diagnostics: &'a Diagnostics,
    /// Byte offset of the next unread text.
    pos: usize,
    /// Whether `pos` is part way through a line, after a block which stood alone.
    mid_line: bool,
    /// Events of the current top-level block.
    queue: VecDeque<Event<'a>>,
    state: State,
}

/// Where blocks are being read: at the top of the document, between a block's braces, or
/// within a list item.
#[derive(Clone, Copy)]
struct Scope {
    /// Where the text being read ends.
    end: usize,
    /// How many columns of each line's indentation belong to whatever encloses it.
    indent: usize,
    /// Whether a line which is just `}` ends it.
    braced: bool,
    /// Whether a list marker interrupts a paragraph, as it does within a list item.
    lists_interrupt: bool,
    /// How many blocks enclose it.
    depth: usize,
}

/// A line as it is read within a scope: without the indentation which is the scope's.
#[derive(Clone, Copy)]
struct Line<'a> {
    text: &'a str,
    /// Where `text` begins.
    start: usize,
    /// Where the line after it begins.
    next: usize,
}

impl Line<'_> {
    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Where the line's text ends, not counting space at its end.
    fn end(&self) -> usize {
        self.start + self.text.trim_end().len()
    }

    /// Where the line's text begins, not counting space at its start.
    fn content(&self) -> usize {
        self.start + (self.text.len() - self.text.trim_start().len())
    }
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str, language: &'a Language, diagnostics: &'a Diagnostics) -> Self {
        Parser {
            src,
            language,
            diagnostics,
            pos: 0,
            mid_line: false,
            queue: VecDeque::new(),
            state: State::Start,
        }
    }

    /// Parse the next top-level block into the queue.  Returns false at the end of the source.
    fn next_block(&mut self) -> bool {
        let mut p = Inline::new(self.src, self.language, self.diagnostics);
        let scope = Scope {
            end: self.src.len(),
            indent: 0,
            braced: false,
            lists_interrupt: false,
            depth: 0,
        };
        if self.block(&mut p, scope).is_none() {
            return false;
        }
        self.queue = p.out.into();
        true
    }

    /// The line beginning at `pos`, as it reads within a scope.
    fn line(&self, pos: usize, scope: Scope) -> Option<Line<'a>> {
        if pos >= scope.end {
            return None;
        }
        let (raw, next) = line_at(self.src, pos);
        let raw = &raw[..raw.len().min(scope.end - pos)];
        let mut columns = 0;
        let mut at = 0;
        for (index, c) in raw.char_indices() {
            columns += match c {
                _ if columns >= scope.indent => break,
                ' ' => 1,
                '\t' => 4,
                _ => break,
            };
            at = index + 1;
        }
        Some(Line {
            text: &raw[at..],
            start: pos + at,
            next: next.min(scope.end),
        })
    }

    /// Whether a line carries on the paragraph before it.
    fn continues(&self, line: Line, scope: Scope) -> bool {
        let text = line.text.trim_start();
        let language = self.language;
        !(line.is_blank()
            || (scope.braced && text.trim() == "}")
            || fenced(language, text).is_some()
            || language.match_line(text).is_some()
            || (scope.lists_interrupt && language.list().is_some() && list_marker(text).is_some()))
    }

    /// Read every block there is in a scope.
    fn blocks(&mut self, p: &mut Inline<'a>, scope: Scope) {
        while self.block(p, scope).is_some() {}
    }

    /// Read the next block in a scope.  Returns `None` when there is none, and otherwise
    /// whether the block is a paragraph written as one.
    fn block(&mut self, p: &mut Inline<'a>, scope: Scope) -> Option<bool> {
        let src = self.src;
        let language = self.language;
        let mid_line = std::mem::take(&mut self.mid_line);
        if !mid_line {
            loop {
                let line = self.line(self.pos, scope)?;
                if scope.braced && line.text.trim() == "}" {
                    return None;
                }
                if !line.is_blank() {
                    break;
                }
                self.pos = line.next;
            }
        }
        let line = self.line(self.pos, scope)?;
        let (text, start, next) = (line.text, line.start, line.next);
        let line_span = Span::new(start, line.end());

        if mid_line {
            self.paragraph(p, scope);
            return Some(true);
        }
        if let Some((info, fence, name)) = fenced(language, text) {
            let closes = |text: &str| {
                let text = text.trim_end();
                text.len() >= fence.len() && text.chars().all(|c| fence.starts_with(c))
            };
            // The text of a literal block is its lines, each with its line ending.
            let mut lines = Vec::new();
            let mut cursor = next;
            let mut closed = false;
            while let Some(l) = self.line(cursor, scope) {
                cursor = l.next;
                if closes(l.text) {
                    closed = true;
                    break;
                }
                lines.push((l.start, l.next));
            }
            self.pos = cursor;
            if !closed {
                self.diagnostics
                    .report(Some(line_span), "this literal block is never closed");
            }
            let info = info.trim();
            let params = match info {
                "" => vec![],
                _ if is_ident(info) => vec![Param::Symbol(Cow::Borrowed(info))],
                _ => vec![Param::Str(Cow::Borrowed(info))],
            };
            p.out
                .push(Event::start(name, params, Span::new(start, self.pos)));
            // Lines which follow on from each other in the source are one piece of text.
            let mut run: Option<(usize, usize)> = None;
            for (from, to) in lines {
                match &mut run {
                    Some((_, end)) if *end == from => *end = to,
                    _ => {
                        p.out
                            .extend(run.map(|(a, b)| Event::Text(Cow::Borrowed(&src[a..b]))));
                        run = Some((from, to));
                    }
                }
            }
            p.out.extend(
                run.filter(|(a, b)| a < b)
                    .map(|(a, b)| Event::Text(Cow::Borrowed(&src[a..b]))),
            );
            p.out.push(Event::End);
            return Some(false);
        }
        if let Some(found) = language.match_line(text.trim_end()) {
            p.out.push(Event::start(
                found.rule.processor.as_str(),
                found.params,
                line_span,
            ));
            match found.body {
                Some(body) if found.rule.raw => {
                    if !body.is_empty() {
                        p.out.push(Event::Text(Cow::Borrowed(body)));
                    }
                }
                Some(body) => {
                    let at = offset(src, body);
                    p.run(at, at + body.len(), scope.depth + 1, Vec::new());
                }
                None => {}
            }
            p.out.push(Event::End);
            self.pos = next;
            return Some(false);
        }
        if self.standalone_block(p, scope, line) {
            return Some(false);
        }
        if let Some(((marker, rest), names)) = list_marker(text).zip(language.list()) {
            self.list(p, scope, line, marker, rest, names);
            return Some(false);
        }
        self.paragraph(p, scope);
        Some(true)
    }

    fn paragraph(&mut self, p: &mut Inline<'a>, scope: Scope) {
        let Some(first) = self.line(self.pos, scope) else {
            return;
        };
        let start = first.content();
        let mut end = first.end();
        let mut cursor = first.next;
        // The space a line begins with is not part of the text.
        let mut holes = Vec::new();
        while let Some(line) = self
            .line(cursor, scope)
            .filter(|line| self.continues(*line, scope))
        {
            if line.content() > cursor {
                holes.push((cursor, line.content()));
            }
            end = line.end();
            cursor = line.next;
        }
        self.pos = cursor;
        if start >= end {
            return;
        }
        match self.language.paragraph() {
            Some(name) => {
                p.out
                    .push(Event::start(name, vec![], Span::new(start, end)));
                p.run(start, end, scope.depth + 1, holes);
                p.out.push(Event::End);
            }
            None => p.run(start, end, scope.depth, holes),
        }
    }

    /// A line beginning with a block stands alone unless the block's processor is inline.
    fn standalone_block(&mut self, p: &mut Inline<'a>, scope: Scope, line: Line<'a>) -> bool {
        let src = self.src;
        let Some(rest) = line.text.strip_prefix('%') else {
            return false;
        };
        let name_end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        if !is_ident(name)
            || !rest[name_end..].starts_with(['[', '{'])
            || self.language.level(name) == Level::Inline
        {
            return false;
        }
        p.limit = scope.end;
        p.depth = scope.depth;
        p.holes.clear();
        p.pos = line.start;
        let Some(params) = p.head() else {
            // Already reported; the line is read as a paragraph instead.
            p.quiet = Some(line.start);
            return false;
        };

        // With nothing after its brace, what the block holds is blocks, up to a line which is
        // just the closing brace.
        let holds_blocks = self.language.body(name) != Body::Raw
            && src[p.pos..line.next].trim_end() == "{"
            && scope.depth + 1 < MAX_NESTING;
        if holds_blocks {
            let event = p.out.len();
            p.out
                .push(start(name, params, Span::new(line.start, p.pos)));
            self.pos = line.next;
            // What it holds is indented as far as its first line is.
            let mut inner = Scope {
                indent: 0,
                braced: true,
                lists_interrupt: false,
                depth: scope.depth + 1,
                ..scope
            };
            let mut ahead = self.pos;
            while let Some(first) = self.line(ahead, inner) {
                if !first.is_blank() {
                    let indentation = &first.text[..first.content() - first.start];
                    inner.indent = indentation
                        .chars()
                        .map(|c| if c == '\t' { 4 } else { 1 })
                        .sum();
                    break;
                }
                ahead = first.next;
            }
            self.blocks(p, inner);
            match self.line(self.pos, inner) {
                Some(close) if close.text.trim() == "}" => self.pos = close.next,
                _ => {
                    let message = format!("`%{name}{{` is never closed");
                    self.diagnostics
                        .report(Some(Span::new(line.start, line.end())), message);
                }
            }
            p.out.push(Event::End);
            p.set_span(event, Span::new(line.start, self.pos.min(scope.end)));
            return true;
        }

        p.pos = line.start;
        if !p.block() {
            p.quiet = Some(line.start);
            return false;
        }
        // Anything left on the line begins a new paragraph.
        let end = p.pos;
        let eol = src[end..scope.end]
            .find('\n')
            .map_or(scope.end, |i| end + i);
        let rest = &src[end..eol];
        if rest.trim().is_empty() {
            self.pos = (eol + 1).min(scope.end);
        } else {
            self.pos = end + (rest.len() - rest.trim_start().len());
            self.mid_line = true;
        }
        true
    }

    /// Read a list, beginning with the line which is its first item's.
    fn list(
        &mut self,
        p: &mut Inline<'a>,
        scope: Scope,
        first: Line<'a>,
        marker: Cow<'a, str>,
        rest: &'a str,
        (list_name, item_name): (&'a str, &'static str),
    ) {
        let src = self.src;
        let list = p.out.len();
        p.out.push(Event::start(
            list_name,
            vec![],
            Span::new(first.start, first.end()),
        ));
        let indented = |line: &Line| line.text.starts_with([' ', '\t']);
        let mut item = Some((first, marker, rest));
        let mut cursor = first.next;
        let mut list_end = first.end();
        while let Some((line, marker, rest)) = item.take() {
            // The item's own text begins this many columns in; what is indented under it,
            // further than the marker, belongs to it.
            let content = if rest.is_empty() {
                line.end()
            } else {
                offset(src, rest)
            };
            let columns = src[line.start..content].chars().count();
            let mut end = line.end();
            let mut loose = false;
            cursor = line.next;
            while let Some(next) = self.line(cursor, scope) {
                if scope.braced && next.text.trim() == "}" {
                    break;
                }
                if next.is_blank() {
                    // Blank lines belong to the item if something indented follows them.
                    let mut ahead = next.next;
                    let mut after = None;
                    while let Some(line) = self.line(ahead, scope) {
                        if !line.is_blank() {
                            after = Some(line);
                            break;
                        }
                        ahead = line.next;
                    }
                    match after.filter(indented) {
                        Some(_) => {
                            loose = true;
                            cursor = ahead;
                        }
                        None => break,
                    }
                } else if indented(&next) {
                    end = next.end();
                    cursor = next.next;
                } else if let Some((marker, rest)) = list_marker(next.text) {
                    item = Some((next, marker, rest));
                    break;
                } else if self.continues(next, scope) {
                    end = next.end();
                    cursor = next.next;
                } else {
                    break;
                }
            }
            list_end = end;

            p.out.push(Event::start(
                item_name,
                vec![Param::Str(marker)],
                Span::new(line.start, end),
            ));
            if content < end {
                let inner = Scope {
                    end,
                    indent: scope.indent + columns,
                    braced: false,
                    lists_interrupt: true,
                    depth: scope.depth + 2,
                };
                if inner.depth >= MAX_NESTING {
                    p.run(content, end, inner.depth, Vec::new());
                } else {
                    let before = p.out.len();
                    let mid_line = std::mem::take(&mut self.mid_line);
                    self.pos = content;
                    let begins_with_text = self.block(p, inner) == Some(true);
                    self.blocks(p, inner);
                    self.mid_line = mid_line;
                    // An item with no blank line in it is tight: the text it begins with
                    // is its own, and not a paragraph within it.
                    if begins_with_text && !loose {
                        p.unwrap(before);
                    }
                }
            }
            p.out.push(Event::End);
        }
        p.out.push(Event::End);
        p.set_span(list, Span::new(first.start, list_end));
        self.pos = cursor;
    }
}

impl<'a> Iterator for Parser<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        loop {
            if let Some(event) = self.queue.pop_front() {
                return Some(event);
            }
            match self.state {
                State::Start => {
                    self.state = State::Body;
                    let span = Span::new(0, self.src.len());
                    return Some(Event::start(self.language.document(), vec![], span));
                }
                State::Body => {
                    if !self.next_block() {
                        self.state = State::Done;
                        return Some(Event::End);
                    }
                }
                State::Done => return None,
            }
        }
    }
}

/// The line starting at `pos` (without its line ending) and the offset of the line after it.
fn line_at(src: &str, pos: usize) -> (&str, usize) {
    let end = src[pos..].find('\n').map_or(src.len(), |i| pos + i);
    let line = &src[pos..end];
    (
        line.strip_suffix('\r').unwrap_or(line),
        (end + 1).min(src.len()),
    )
}

/// The byte offset of `part` within `src`.  `part` must be a slice of `src`.
fn offset(src: &str, part: &str) -> usize {
    part.as_ptr() as usize - src.as_ptr() as usize
}

/// A fenced block's opening line: what follows the fence, the fence, and the processor.
pub(crate) fn fenced<'a>(
    language: &'a Language,
    line: &'a str,
) -> Option<(&'a str, &'a str, &'a str)> {
    language.fences().find_map(|(symbol, min, name)| {
        let length: usize = line
            .chars()
            .take_while(|c| *c == symbol)
            .map(char::len_utf8)
            .sum();
        let (fence, info) = line.split_at(length);
        // What follows cannot hold the symbol, or a line of text with a run of it would open one.
        (fence.chars().count() >= min && !info.contains(symbol)).then_some((info, fence, name))
    })
}

pub(crate) fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_alphabetic())
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// Recognize `<marker>) text`, where the marker is a number, a single letter, or up to three
/// symbols (which may be backslash-escaped).  Returns the marker and the item's first line.
pub(crate) fn list_marker(line: &str) -> Option<(Cow<'_, str>, &str)> {
    let mut unescaped = String::new();
    let mut escaped = false;
    let mut count = 0;
    let mut chars = line.char_indices();
    let close = loop {
        let (i, c) = chars.next()?;
        match c {
            ')' => break i,
            _ if count == 3 || c.is_whitespace() => return None,
            '\\' => {
                unescaped.push(chars.next()?.1);
                escaped = true;
            }
            c => unescaped.push(c),
        }
        count += 1;
    };
    let rest = &line[close + 1..];
    if count == 0 || !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let valid = unescaped.chars().all(|c| c.is_ascii_digit())
        || (count == 1 && unescaped.chars().all(|c| c.is_alphabetic()))
        || unescaped.chars().all(|c| !c.is_alphanumeric());
    let marker = if escaped {
        Cow::Owned(unescaped)
    } else {
        Cow::Borrowed(&line[..close])
    };
    valid.then(|| (marker, rest.trim()))
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    /// The end of the run of text being parsed.
    Limit,
    /// The `}` closing a block body.
    Brace,
}

/// The opening literal of a shorthand which may yet turn out to open one.
#[derive(Clone, Copy)]
struct Opener {
    open: &'static str,
    at: usize,
    /// Index in `out` of the text event holding the literal, replaced by a `Start` if it pairs.
    event: usize,
}

/// A stretch of text known not to hold a literal.
struct Absent {
    literal: &'static str,
    /// Whether the search was through raw text.
    raw: bool,
    from: usize,
    to: usize,
}

/// The parameters of a block: those given in order, then those given by name.
type Params<'a> = (Vec<Param<'a>>, Vec<(Cow<'a, str>, Param<'a>)>);

/// The start of a block with its parameters.
fn start<'a>(name: &'a str, (params, named): Params<'a>, span: Span) -> Event<'a> {
    let mut event = Event::start(name, params, span);
    if let Event::Start(tag) = &mut event {
        tag.named = named;
    }
    event
}

/// Parses inline markup within `src[pos..limit]`, appending events to `out`.
struct Inline<'a> {
    src: &'a str,
    language: &'a Language,
    diagnostics: &'a Diagnostics,
    pos: usize,
    limit: usize,
    /// How many blocks enclose the current position.
    depth: usize,
    /// Opening literals still waiting to be closed, innermost last.
    open: Vec<Opener>,
    /// Stretches of the text known not to hold a literal, so that none is searched twice.  The
    /// flag is whether the search was through raw text.
    absent: Vec<Absent>,
    /// The offset of a block whose problem has already been reported.
    quiet: Option<usize>,
    /// Stretches of the text which are not part of it: the space each line begins with.
    holes: Vec<(usize, usize)>,
    /// The next of them.
    hole: usize,
    out: Vec<Event<'a>>,
}

impl<'a> Inline<'a> {
    fn new(src: &'a str, language: &'a Language, diagnostics: &'a Diagnostics) -> Self {
        Inline {
            src,
            language,
            diagnostics,
            pos: 0,
            limit: 0,
            depth: 0,
            open: Vec::new(),
            absent: Vec::new(),
            quiet: None,
            holes: Vec::new(),
            hole: 0,
            out: Vec::new(),
        }
    }

    /// Parse `src[start..end]` as inline markup, leaving out the `holes` in it.  `depth` is how
    /// many blocks the shorthand around it stands for, so that nesting is counted the same as in
    /// the equivalent long form.
    fn run(&mut self, start: usize, end: usize, depth: usize, holes: Vec<(usize, usize)>) {
        self.pos = start;
        self.limit = end;
        self.depth = depth;
        self.holes = holes;
        self.hole = 0;
        self.open.clear();
        self.absent.clear();
        self.nodes(End::Limit);
        self.holes.clear();
    }

    /// Take away the block which starts at `event`, leaving what it holds.
    fn unwrap(&mut self, event: usize) {
        let mut depth = 0usize;
        let end = self.out[event..].iter().position(|e| {
            match e {
                Event::Start(_) => depth += 1,
                Event::End => depth -= 1,
                Event::Text(_) => {}
            }
            depth == 0
        });
        if let Some(end) = end {
            self.out.remove(event + end);
            self.out.remove(event);
        }
    }

    fn set_span(&mut self, event: usize, span: Span) {
        if let Event::Start(tag) = &mut self.out[event] {
            tag.span = Some(span);
        }
    }

    fn report(&self, origin: usize, end: usize, message: String) {
        if self.quiet != Some(origin) {
            self.diagnostics
                .report(Some(Span::new(origin, end)), message);
        }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        (at < self.limit).then(|| self.src.as_bytes()[at])
    }

    fn char_at(&self, at: usize) -> Option<char> {
        if at < self.limit {
            self.src[at..].chars().next()
        } else {
            None
        }
    }

    fn char_before(&self, at: usize) -> Option<char> {
        self.src[..at].chars().next_back()
    }

    /// Emit `src[start..end]` as text, extending the previous event when they are contiguous.
    fn text(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let src = self.src;
        // A pending opener must stay a separate event so that it can become a `Start`.
        let pending = self
            .open
            .last()
            .is_some_and(|o| o.event + 1 == self.out.len());
        if let Some(Event::Text(Cow::Borrowed(previous))) = self.out.last_mut().filter(|_| !pending)
        {
            let previous_start = offset(src, previous);
            if previous_start + previous.len() == start {
                *previous = &src[previous_start..end];
                return;
            }
        }
        self.out.push(Event::Text(Cow::Borrowed(&src[start..end])));
    }

    /// Whether a literal `len` long at `at` is where a word could begin.
    fn opens(&self, at: usize, len: usize) -> bool {
        let before_ok = self.char_before(at).is_none_or(|c| !c.is_alphanumeric());
        before_ok && self.char_at(at + len).is_some_and(|c| !c.is_whitespace())
    }

    /// Whether a literal `len` long at `at` is where a word could end.
    fn closes(&self, at: usize, len: usize) -> bool {
        let before_ok = self.char_before(at).is_some_and(|c| !c.is_whitespace());
        before_ok && self.char_at(at + len).is_none_or(|c| !c.is_alphanumeric())
    }

    /// Where `literal` next appears at or after `from`.  In raw text that is anywhere in what
    /// is left; otherwise it is on the same line and not straight after a backslash.
    fn find(&mut self, literal: &'static str, from: usize, raw: bool) -> Option<usize> {
        let src = self.src;
        let known = self
            .absent
            .iter()
            .find(|a| a.literal == literal && a.raw == raw);
        if known.is_some_and(|a| (a.from..a.to).contains(&from)) {
            return None;
        }
        let bound = match raw {
            true => self.limit,
            false => src[from..self.limit]
                .find('\n')
                .map_or(self.limit, |i| from + i),
        };
        let text = &src[from..bound];
        let found = if raw {
            text.find(literal)
        } else {
            let mut at = 0;
            loop {
                match text[at..].find(['\\', literal.as_bytes()[0] as char]) {
                    Some(i) if text[at + i..].starts_with('\\') => {
                        let escaped = text[at + i + 1..].chars().next().map_or(0, char::len_utf8);
                        at += i + 1 + escaped;
                    }
                    Some(i) if text[at + i..].starts_with(literal) => break Some(at + i),
                    Some(i) => at += i + 1,
                    None => break None,
                }
            }
        };
        if found.is_none() {
            self.absent
                .retain(|a| !(a.literal == literal && a.raw == raw));
            self.absent.push(Absent {
                literal,
                raw,
                from,
                to: bound,
            });
        }
        found.map(|i| from + i)
    }

    /// Read the parts of a shorthand which are not markup, from `from`.  Returns the
    /// parameters written, the body if there is one, and where the shorthand ends.
    fn read_parts(
        &mut self,
        parts: &[Part],
        from: usize,
    ) -> Option<(Vec<Param<'a>>, Option<&'a str>, usize)> {
        let src = self.src;
        let mut at = from;
        let mut written = Vec::new();
        let mut body = None;
        for (index, part) in parts.iter().enumerate() {
            match part {
                Part::Lit(literal) => {
                    if !src[at..self.limit].starts_with(literal) {
                        return None;
                    }
                    at += literal.len();
                }
                Part::Given(_) | Part::Count { .. } => {}
                Part::Param(capture) => {
                    let end = self.find(literal_after(&parts[index + 1..])?, at, false)?;
                    let text = &src[at..end];
                    let text = if text.contains('\\') {
                        let mut unescaped = String::with_capacity(text.len());
                        let mut chars = text.chars();
                        while let Some(c) = chars.next() {
                            unescaped.push(if c == '\\' {
                                chars.next().unwrap_or(c)
                            } else {
                                c
                            });
                        }
                        Cow::Owned(unescaped)
                    } else {
                        Cow::Borrowed(text)
                    };
                    written.push(capture.read(text)?);
                    at = end;
                }
                Part::Body => {
                    let end = self.find(literal_after(&parts[index + 1..])?, at, true)?;
                    if end == at {
                        return None;
                    }
                    body = Some(&src[at..end]);
                    at = end;
                }
            }
        }
        Some((written, body, at))
    }

    /// Read the shorthand which closes or opens at the current position, if one does.
    fn shorthand(&mut self, scope: usize) -> bool {
        let language = self.language;
        let src = self.src;
        let at = self.pos;
        let text = &src[at..self.limit];
        let first = text.as_bytes()[0];

        // A literal which closes a body pairs with the nearest thing it could close.
        for close in language
            .closers(first)
            .iter()
            .filter(|close| text.starts_with(**close))
        {
            for index in (scope..self.open.len()).rev() {
                let Opener {
                    open,
                    at: opened,
                    event,
                } = self.open[index];
                let Some(rule) = language.wrapping(open, close) else {
                    continue;
                };
                if rule.flanking && !(opened + open.len() < at && self.closes(at, close.len())) {
                    continue;
                }
                let Some((written, _, end)) = self.read_parts(&rule.rest, at + close.len()) else {
                    continue;
                };
                // Anything opened inside and still waiting stays plain text.
                self.open.truncate(index);
                let params = params_of(&rule.parts, written);
                self.out[event] =
                    Event::start(rule.processor.as_str(), params, Span::new(opened, end));
                self.out.push(Event::End);
                self.pos = end;
                return true;
            }
        }

        for rule in language
            .openers(first)
            .filter(|rule| text.starts_with(rule.open))
        {
            let len = rule.open.len();
            if rule.close.is_some() {
                if (rule.flanking && !self.opens(at, len))
                    || self.depth + self.open.len() >= MAX_NESTING
                {
                    continue;
                }
                self.open.push(Opener {
                    open: rule.open,
                    at,
                    event: self.out.len(),
                });
                self.out
                    .push(Event::Text(Cow::Borrowed(&src[at..at + len])));
                self.pos = at + len;
                return true;
            }
            if let Some((written, body, end)) = self.read_parts(&rule.rest, at + len) {
                let params = params_of(&rule.parts, written);
                self.out.push(Event::start(
                    rule.processor.as_str(),
                    params,
                    Span::new(at, end),
                ));
                self.out
                    .extend(body.map(|body| Event::Text(Cow::Borrowed(body))));
                self.out.push(Event::End);
                self.pos = end;
                return true;
            }
        }
        false
    }

    /// Parse up to `end`.  Returns whether `end` was reached before the text ran out.
    fn nodes(&mut self, end: End) -> bool {
        // Styles pair up within one body; openers still pending at its end stay plain text.
        let scope = self.open.len();
        let reached = self.scan(end, scope);
        self.open.truncate(scope);
        reached
    }

    fn scan(&mut self, end: End, scope: usize) -> bool {
        let language = self.language;
        let mut open_braces = 0usize;
        loop {
            // Step over the space a line begins with.
            while let Some(&(from, to)) = self.holes.get(self.hole) {
                if self.pos < from {
                    break;
                }
                self.hole += 1;
                if self.pos == from {
                    self.pos = to;
                }
            }
            let Some(c) = self.byte(self.pos) else {
                return end == End::Limit;
            };
            let at = self.pos;
            match c {
                b'\\' => {
                    let escaped = self.char_at(at + 1).map_or(0, char::len_utf8);
                    if escaped == 0 {
                        self.text(at, at + 1);
                    } else {
                        self.text(at + 1, at + 1 + escaped);
                    }
                    self.pos = at + 1 + escaped;
                    continue;
                }
                b'{' => open_braces += 1,
                b'}' if open_braces > 0 => open_braces -= 1,
                b'}' if end == End::Brace => {
                    self.pos += 1;
                    return true;
                }
                b'%' => {
                    if self.block() {
                        continue;
                    }
                    self.pos = at;
                }
                _ if language.is_special(c) => {
                    if self.shorthand(scope) {
                        continue;
                    }
                }
                _ => {
                    // Plain text: take everything up to the next significant byte at once.
                    let bytes = self.src.as_bytes();
                    let mut stop = at + 1;
                    let hole = self.holes.get(self.hole).map_or(self.limit, |hole| hole.0);
                    while stop < self.limit && stop != hole && !language.is_special(bytes[stop]) {
                        stop += 1;
                    }
                    self.text(at, stop);
                    self.pos = stop;
                    continue;
                }
            }
            // A significant byte which turned out to be ordinary text.
            self.text(at, at + 1);
            self.pos = at + 1;
        }
    }

    /// Read the name and parameters of a block starting at the `%`, leaving the position after
    /// them.  Returns `None`, having reported why if there is a reason, if this is not a block.
    fn head(&mut self) -> Option<Params<'a>> {
        let src = self.src;
        let origin = self.pos;
        let start = origin + 1;
        let mut at = start;
        while let Some(c) = self.char_at(at) {
            if !(c.is_alphanumeric() || c == '_' || c == '-') {
                break;
            }
            at += c.len_utf8();
        }
        let name = &src[start..at];
        let has_params = self.byte(at) == Some(b'[');
        if !is_ident(name) || !(has_params || self.byte(at) == Some(b'{')) {
            return None;
        }
        if self.depth + self.open.len() >= MAX_NESTING {
            let message = format!("`%{name}` is nested more than {MAX_NESTING} deep");
            self.report(origin, at, message);
            return None;
        }
        self.pos = at;
        if !has_params {
            return Some((Vec::new(), Vec::new()));
        }
        self.pos += 1;
        let params = self.params();
        if params.is_none() {
            let end = self.pos.clamp(at + 1, self.limit);
            self.report(
                origin,
                end,
                format!("the parameters of `%{name}` cannot be read"),
            );
        }
        params
    }

    /// Parse `%Name[params]{body}` starting at the `%`.  Returns false, having emitted nothing,
    /// if this is not a block; the caller then treats the `%` as text.
    fn block(&mut self) -> bool {
        let src = self.src;
        let origin = self.pos;
        let Some(params) = self.head() else {
            return false;
        };
        let name_end =
            src[origin + 1..].find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'));
        let name = &src[origin + 1..origin + 1 + name_end.unwrap_or(0)];
        let event = self.out.len();
        self.out
            .push(start(name, params, Span::new(origin, self.pos)));
        let children = self.out.len();
        if self.byte(self.pos) == Some(b'{') {
            self.pos += 1;
            let body = self.pos;
            let closed = if self.language.body(name) == Body::Raw {
                self.raw_body()
            } else {
                self.depth += 1;
                let closed = self.nodes(End::Brace);
                self.depth -= 1;
                closed
            };
            if !closed {
                self.report(origin, body, format!("`%{name}{{` is never closed"));
            }
        }
        if self.language.body(name) == Body::Blocks {
            let mut depth = 0usize;
            let body: Vec<_> = self.out.drain(children..).collect();
            for event in body {
                match &event {
                    Event::Start(_) => depth += 1,
                    Event::End => depth -= 1,
                    Event::Text(text) if depth == 0 && text.trim().is_empty() => continue,
                    Event::Text(_) => {}
                }
                self.out.push(event);
            }
        }
        self.out.push(Event::End);
        self.set_span(event, Span::new(origin, self.pos));
        true
    }

    fn skip_whitespace(&mut self) {
        while let Some(c) = self.char_at(self.pos).filter(|c| c.is_whitespace()) {
            self.pos += c.len_utf8();
        }
    }

    /// Read one value in a parameter list: a string, a number or a symbol.
    fn value(&mut self) -> Option<Param<'a>> {
        let src = self.src;
        if self.byte(self.pos)? == b'"' {
            let start = self.pos + 1;
            let mut at = start;
            let mut escaped = false;
            loop {
                match self.byte(at)? {
                    b'"' => break,
                    b'\\' => {
                        escaped = true;
                        at += 1 + self.char_at(at + 1)?.len_utf8();
                    }
                    _ => at += 1,
                }
            }
            let raw = &src[start..at];
            self.pos = at + 1;
            return Some(Param::Str(if escaped {
                let mut value = String::with_capacity(raw.len());
                let mut chars = raw.chars();
                while let Some(c) = chars.next() {
                    value.push(if c == '\\' { chars.next()? } else { c });
                }
                Cow::Owned(value)
            } else {
                Cow::Borrowed(raw)
            }));
        }
        let start = self.pos;
        while let Some(c) = self
            .char_at(self.pos)
            .filter(|&c| c.is_alphanumeric() || "_-+.".contains(c))
        {
            self.pos += c.len_utf8();
        }
        let word = &src[start..self.pos];
        if let Ok(int) = word.parse::<i64>() {
            Some(Param::Int(int))
        } else if is_ident(word) {
            Some(Param::Symbol(Cow::Borrowed(word)))
        } else {
            word.parse::<f64>().ok().map(Param::Float)
        }
    }

    /// Parse a comma-separated parameter list, starting just after the `[`: values given in
    /// order, then any given by name as `name=value`.
    fn params(&mut self) -> Option<Params<'a>> {
        let mut params = Vec::new();
        let mut named = Vec::new();
        self.skip_whitespace();
        if self.byte(self.pos) == Some(b']') {
            self.pos += 1;
            return Some((params, named));
        }
        loop {
            self.skip_whitespace();
            match (self.value()?, self.byte(self.pos)) {
                (Param::Symbol(name), Some(b'=')) => {
                    self.pos += 1;
                    named.push((name, self.value()?));
                }
                // Once a parameter has been named, the rest must be.
                (value, _) if named.is_empty() => params.push(value),
                _ => return None,
            }
            self.skip_whitespace();
            match self.byte(self.pos)? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some((params, named));
                }
                _ => return None,
            }
        }
    }

    /// Take a body verbatim up to the balancing `}`.  `\{`, `\}` and `\\` are unescaped.
    /// Returns whether the body was closed before the text ran out.
    fn raw_body(&mut self) -> bool {
        let mut depth = 0usize;
        let mut segment = self.pos;
        loop {
            let Some(c) = self.byte(self.pos) else {
                self.text(segment, self.pos);
                return false;
            };
            match c {
                b'\\' if matches!(self.byte(self.pos + 1), Some(b'{' | b'}' | b'\\')) => {
                    self.text(segment, self.pos);
                    segment = self.pos + 1;
                    self.pos += 2;
                    continue;
                }
                b'}' if depth == 0 => {
                    self.text(segment, self.pos);
                    self.pos += 1;
                    return true;
                }
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            self.pos += 1;
        }
    }
}
