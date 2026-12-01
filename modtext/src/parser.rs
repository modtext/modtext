//! A pulldown parser: an iterator of events over %Text source.
//!
//! The parser knows the *shape* of the sugar (which symbols open which blocks) but nothing about
//! what any processor means; that is left to whoever consumes the events.  It works one
//! top-level block (paragraph, heading, list, ...) at a time, and every piece of text it emits
//! is a slice of the source.
//!
//! Low-level form: `%Name[param, ...]{body}`.  Parameters and body are each optional, but at
//! least one must be present (so a bare `%Text` in prose stays text).
//!
//! Sugar, by line:
//!   `# Heading`        -> `%Heading[1]{...}` (one to six octothorpes)
//!   `; comment`        -> `%Comment{...}`
//!   ```` ```name ````  -> `%LiteralBlock[name]{...}` up to the closing fence
//!   `1) item`          -> `%List{%Item["1"]{...}}` (a list starts at the top of a paragraph)
//!   anything else      -> `%Paragraph{...}`, ended by a blank line
//!
//! Sugar, inline:
//!   `*bold*` `/italic/` `_underline_` `~strikethrough~` -> `%Style[kind]{...}`
//!   `` `text` `` and `` `[name] text` ``                    -> `%Literal{...}` / `%Literal[name]{...}`
//!   `\x`                                                  -> the literal character `x`
//!
//! A style symbol only opens when it follows whitespace or punctuation and precedes a
//! non-space, and only closes when it follows a non-space and precedes whitespace or
//! punctuation.  A closer pairs with the nearest earlier opener of the same symbol in the same
//! block body; openers left unpaired are plain text.
//!
//! Blocks and styles may nest `MAX_NESTING` deep; anything opened beyond that is plain text.

use crate::event::{Event, Param};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

/// Which processors get special treatment while parsing.
pub struct Syntax {
    /// Processors whose body is taken verbatim instead of being parsed for markup.
    pub raw: HashSet<String>,
    /// Processors which stay inside a paragraph even when they start a line.
    pub inline: HashSet<String>,
    /// Processors whose whitespace-only text children are dropped.
    pub containers: HashSet<String>,
}

impl Default for Syntax {
    fn default() -> Self {
        let set = |names: &[&str]| names.iter().map(|s| s.to_string()).collect();
        Syntax {
            raw: set(&["Comment", "Literal", "LiteralBlock", "escape"]),
            inline: set(&["Style", "Literal", "Link", "escape"]),
            containers: set(&["Document", "List"]),
        }
    }
}

impl Syntax {
    /// The shared default syntax.
    pub fn standard() -> &'static Syntax {
        static STANDARD: OnceLock<Syntax> = OnceLock::new();
        STANDARD.get_or_init(Syntax::default)
    }
}

/// How deeply blocks and styles may nest.
pub const MAX_NESTING: usize = 128;

pub fn style_name(c: char) -> Option<&'static str> {
    match c {
        '*' => Some("bold"),
        '/' => Some("italic"),
        '_' => Some("underline"),
        '~' => Some("strikethrough"),
        _ => None,
    }
}

enum State {
    Start,
    Body,
    Done,
}

/// Iterates the events of a document: a `Document` block containing everything in the source.
pub struct Parser<'a> {
    src: &'a str,
    syntax: &'a Syntax,
    /// Byte offset of the next unread line.
    pos: usize,
    /// Events of the current top-level block.
    queue: VecDeque<Event<'a>>,
    state: State,
    /// What is known about blocks which could run to the end of the source, kept across
    /// top-level blocks so that the rest of the source is not rescanned for each one.
    memo: Memo,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> Self {
        Self::with_syntax(src, Syntax::standard())
    }

    pub fn with_syntax(src: &'a str, syntax: &'a Syntax) -> Self {
        Parser {
            src,
            syntax,
            pos: 0,
            queue: VecDeque::new(),
            state: State::Start,
            memo: Memo::default(),
        }
    }

    /// Parse the next top-level block into the queue.  Returns false at the end of the source.
    fn next_block(&mut self) -> bool {
        let src = self.src;
        loop {
            if self.pos >= src.len() {
                return false;
            }
            let (line, next) = line_at(src, self.pos);
            if !line.trim().is_empty() {
                break;
            }
            self.pos = next;
        }
        let start = self.pos;
        let (line, next) = line_at(src, start);
        let mut p = Inline::new(src, self.syntax);

        if let Some(info) = line.strip_prefix("```") {
            let mut content_end = src.len();
            let mut cursor = next;
            self.pos = src.len();
            while cursor < src.len() {
                let (l, n) = line_at(src, cursor);
                if l.trim_end() == "```" {
                    content_end = cursor;
                    self.pos = n;
                    break;
                }
                cursor = n;
            }
            let content = &src[next.min(content_end)..content_end];
            let content = content.strip_suffix('\n').unwrap_or(content);
            let content = content.strip_suffix('\r').unwrap_or(content);
            let info = info.trim();
            let params = match info {
                "" => vec![],
                _ if is_ident(info) => vec![Param::Symbol(Cow::Borrowed(info))],
                _ => vec![Param::Str(Cow::Borrowed(info))],
            };
            p.out.push(Event::start("LiteralBlock", params));
            if !content.is_empty() {
                p.out.push(Event::Text(Cow::Borrowed(content)));
            }
            p.out.push(Event::End);
        } else if let Some((level, text)) = heading(line) {
            p.out.push(Event::start("Heading", vec![Param::Int(level as i64)]));
            let at = offset(src, text);
            p.run(at, at + text.len(), 1);
            p.out.push(Event::End);
            self.pos = next;
        } else if let Some(text) = line.strip_prefix(';') {
            let text = text.strip_prefix(' ').unwrap_or(text);
            p.out.push(Event::start("Comment", vec![]));
            if !text.is_empty() {
                p.out.push(Event::Text(Cow::Borrowed(text)));
            }
            p.out.push(Event::End);
            self.pos = next;
        } else if self.standalone_block(&mut p, start) {
            // A block standing on its own lines, e.g. a multi-line `%Comment{ ... }`.
        } else if let Some((marker, rest)) = list_marker(line) {
            p.out.push(Event::start("List", vec![]));
            let mut marker = marker;
            let mut item_start = offset(src, rest);
            let mut item_end = item_start + rest.len();
            let mut cursor = next;
            while cursor < src.len() {
                let (l, n) = line_at(src, cursor);
                if !continues(l) {
                    break;
                }
                if let Some((next_marker, rest)) = list_marker(l) {
                    p.item(std::mem::replace(&mut marker, next_marker), item_start, item_end);
                    item_start = offset(src, rest);
                    item_end = item_start + rest.len();
                } else {
                    item_end = cursor + l.trim_end().len();
                }
                cursor = n;
            }
            p.item(marker, item_start, item_end);
            p.out.push(Event::End);
            self.pos = cursor;
        } else {
            let first = start + (line.len() - line.trim_start().len());
            let mut end = start + line.trim_end().len();
            let mut cursor = next;
            while cursor < src.len() {
                let (l, n) = line_at(src, cursor);
                if !continues(l) {
                    break;
                }
                end = cursor + l.trim_end().len();
                cursor = n;
            }
            p.out.push(Event::start("Paragraph", vec![]));
            p.run(first, end, 1);
            p.out.push(Event::End);
            self.pos = cursor;
        }

        self.queue = p.out.into();
        true
    }

    fn standalone_block(&mut self, p: &mut Inline<'a>, start: usize) -> bool {
        let src = self.src;
        if !src[start..].starts_with('%') {
            return false;
        }
        p.pos = start;
        p.limit = src.len();
        std::mem::swap(&mut p.memo, &mut self.memo);
        let parsed = p.block();
        std::mem::swap(&mut p.memo, &mut self.memo);
        if parsed == Parsed::Block {
            let end = p.pos;
            let eol = src[end..].find('\n').map_or(src.len(), |i| end + i);
            let inline = matches!(p.out.first(), Some(Event::Start(tag))
                if self.syntax.inline.contains(tag.processor.as_ref()));
            if !inline && src[end..eol].trim().is_empty() {
                self.pos = (eol + 1).min(src.len());
                return true;
            }
        }
        p.out.clear();
        false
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
                    return Some(Event::start("Document", vec![]));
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
    (line.strip_suffix('\r').unwrap_or(line), (end + 1).min(src.len()))
}

/// The byte offset of `part` within `src`.  `part` must be a slice of `src`.
fn offset(src: &str, part: &str) -> usize {
    part.as_ptr() as usize - src.as_ptr() as usize
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|&b| b == b'#').count();
    let rest = &line[level..];
    ((1..=6).contains(&level) && rest.starts_with(' ')).then(|| (level, rest.trim()))
}

fn starts_construct(line: &str) -> bool {
    line.starts_with("```") || line.starts_with(';') || heading(line).is_some()
}

/// Whether a line carries on the paragraph or list before it.
fn continues(line: &str) -> bool {
    !line.trim().is_empty() && !starts_construct(line)
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_alphabetic())
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// Recognise `<marker>) text`, where the marker is a number, a single letter, or up to three
/// symbols (which may be backslash-escaped).  Returns the marker and the item's first line.
fn list_marker(line: &str) -> Option<(Cow<'_, str>, &str)> {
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

#[derive(Clone, Copy, PartialEq)]
enum Parsed {
    Block,
    /// Not a block; the `%` is plain text.
    NotABlock,
    /// A block whose body runs to the end of the text without closing.  Nothing enclosing it
    /// can close either.
    Unclosed,
}

/// Failures already discovered for one stretch of text, so that nothing is scanned twice.
#[derive(Default)]
struct Memo {
    /// Blocks found not to close, by the offset of their `%`.
    failed: HashMap<usize, Parsed>,
    /// Braces a raw body scan found to have no partner, by offset.
    unmatched: HashSet<usize>,
    /// The same for braces read as markup, which follow different rules.
    unmatched_inline: HashSet<usize>,
}

/// A style symbol which may yet turn out to open a style.
struct Opener {
    symbol: u8,
    at: usize,
    /// Index in `out` of the text event holding the symbol, replaced by a `Start` if it pairs.
    event: usize,
}

fn is_special(b: u8) -> bool {
    matches!(b, b'\\' | b'{' | b'}' | b'`' | b'%' | b'*' | b'/' | b'_' | b'~')
}

/// Parses inline markup within `src[pos..limit]`, appending events to `out`.
struct Inline<'a> {
    src: &'a str,
    syntax: &'a Syntax,
    pos: usize,
    limit: usize,
    /// How many `%Name{` bodies enclose the current position.
    depth: usize,
    /// Style symbols still waiting for a closer, innermost last.
    open: Vec<Opener>,
    memo: Memo,
    out: Vec<Event<'a>>,
}

impl<'a> Inline<'a> {
    fn new(src: &'a str, syntax: &'a Syntax) -> Self {
        Inline {
            src,
            syntax,
            pos: 0,
            limit: 0,
            depth: 0,
            open: Vec::new(),
            memo: Memo::default(),
            out: Vec::new(),
        }
    }

    /// Parse `src[start..end]` as inline markup.  `depth` is how many blocks the sugar around
    /// it stands for, so that nesting is counted the same as in the equivalent long form.
    fn run(&mut self, start: usize, end: usize, depth: usize) {
        self.pos = start;
        self.limit = end;
        self.depth = depth;
        self.memo = Memo::default();
        self.open.clear();
        self.nodes(End::Limit);
    }

    fn item(&mut self, marker: Cow<'a, str>, start: usize, end: usize) {
        self.out.push(Event::start("Item", vec![Param::Str(marker)]));
        self.run(start, end, 2);
        self.out.push(Event::End);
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
        let pending = self.open.last().is_some_and(|o| o.event + 1 == self.out.len());
        if let Some(Event::Text(Cow::Borrowed(previous))) = self.out.last_mut().filter(|_| !pending) {
            let previous_start = offset(src, previous);
            if previous_start + previous.len() == start {
                *previous = &src[previous_start..end];
                return;
            }
        }
        self.out.push(Event::Text(Cow::Borrowed(&src[start..end])));
    }

    fn is_opener(&self) -> bool {
        let before_ok = self.char_before(self.pos).is_none_or(|c| !c.is_alphanumeric());
        before_ok && self.char_at(self.pos + 1).is_some_and(|c| !c.is_whitespace())
    }

    fn is_closer(&self) -> bool {
        let before_ok = self.char_before(self.pos).is_some_and(|c| !c.is_whitespace());
        before_ok && self.char_at(self.pos + 1).is_none_or(|c| !c.is_alphanumeric())
    }

    /// Parse up to `end`.  Returns false if `end` is never reached, in which case the caller
    /// rewinds and treats whatever opened this run as plain text.
    fn nodes(&mut self, end: End) -> bool {
        // Styles pair up within one body; openers still pending at its end stay plain text.
        let scope = self.open.len();
        let reached = self.scan(end, scope);
        self.open.truncate(scope);
        reached
    }

    fn scan(&mut self, end: End, scope: usize) -> bool {
        // Offsets of the plain-text braces open within this body.
        let mut braces: Vec<usize> = Vec::new();
        loop {
            let Some(c) = self.byte(self.pos) else {
                if end == End::Brace {
                    // Every brace still open has no partner, whichever block asks later.
                    self.memo.unmatched_inline.extend(braces);
                }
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
                b'{' => braces.push(at),
                b'}' if !braces.is_empty() => {
                    braces.pop();
                }
                b'}' if end == End::Brace => {
                    self.pos += 1;
                    return true;
                }
                b'`' => {
                    let close = self.src[at + 1..self.limit].find('`');
                    if let Some(length) = close.filter(|&length| length > 0) {
                        self.literal(at + 1, at + 1 + length);
                        self.pos = at + 2 + length;
                        continue;
                    }
                }
                b'%' => {
                    let mark = self.out.len();
                    let parsed = self.block();
                    if parsed == Parsed::Block {
                        continue;
                    }
                    self.out.truncate(mark);
                    self.pos = at;
                    if parsed == Parsed::Unclosed && end == End::Brace {
                        self.memo.unmatched_inline.extend(braces);
                        return false;
                    }
                }
                _ if style_name(c as char).is_some() => {
                    let opener = if self.is_closer() {
                        (scope..self.open.len())
                            .rev()
                            .find(|&i| self.open[i].symbol == c && self.open[i].at + 1 < at)
                    } else {
                        None
                    };
                    if let Some(index) = opener {
                        // Anything opened inside and still pending stays plain text.
                        let event = self.open[index].event;
                        self.open.truncate(index);
                        let kind = Param::Symbol(Cow::Borrowed(style_name(c as char).unwrap()));
                        self.out[event] = Event::start("Style", vec![kind]);
                        self.out.push(Event::End);
                        self.pos = at + 1;
                        continue;
                    }
                    if self.is_opener() && self.depth + self.open.len() < MAX_NESTING {
                        self.open.push(Opener {
                            symbol: c,
                            at,
                            event: self.out.len(),
                        });
                        self.out.push(Event::Text(Cow::Borrowed(&self.src[at..at + 1])));
                        self.pos = at + 1;
                        continue;
                    }
                }
                _ => {
                    // Plain text: take everything up to the next significant byte at once.
                    let bytes = self.src.as_bytes();
                    let mut stop = at + 1;
                    while stop < self.limit && !is_special(bytes[stop]) {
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

    /// Parse `%Name[params]{body}` starting at the `%`.  On failure the caller must rewind.
    fn block(&mut self) -> Parsed {
        let src = self.src;
        let origin = self.pos;
        if let Some(&known) = self.memo.failed.get(&origin) {
            return known;
        }
        if self.depth + self.open.len() >= MAX_NESTING {
            return Parsed::NotABlock;
        }
        let start = self.pos + 1;
        let mut at = start;
        while let Some(c) = self.char_at(at) {
            if !(c.is_alphanumeric() || c == '_' || c == '-') {
                break;
            }
            at += c.len_utf8();
        }
        let name = &src[start..at];
        if !is_ident(name) {
            return Parsed::NotABlock;
        }
        self.pos = at;
        let mut params = Vec::new();
        let has_params = self.byte(self.pos) == Some(b'[');
        if has_params {
            self.pos += 1;
            match self.params() {
                Some(parsed) => params = parsed,
                None => return Parsed::NotABlock,
            }
        }
        let has_body = self.byte(self.pos) == Some(b'{');
        if !has_params && !has_body {
            return Parsed::NotABlock;
        }
        self.out.push(Event::start(name, params));
        let children = self.out.len();
        if has_body {
            self.pos += 1;
            let raw = self.syntax.raw.contains(name);
            let closed = if raw {
                self.raw_body()
            } else if self.memo.unmatched_inline.contains(&(self.pos - 1)) {
                false
            } else {
                self.depth += 1;
                let closed = self.nodes(End::Brace);
                self.depth -= 1;
                closed
            };
            if !closed {
                // A raw body reads braces by its own rules, so its failure says nothing about
                // the blocks around it.
                let failure = if raw { Parsed::NotABlock } else { Parsed::Unclosed };
                self.memo.failed.insert(origin, failure);
                return failure;
            }
        }
        if self.syntax.containers.contains(name) {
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
        Parsed::Block
    }

    fn skip_whitespace(&mut self) {
        while let Some(c) = self.char_at(self.pos).filter(|c| c.is_whitespace()) {
            self.pos += c.len_utf8();
        }
    }

    /// Parse a comma-separated parameter list, starting just after the `[`.
    fn params(&mut self) -> Option<Vec<Param<'a>>> {
        let src = self.src;
        let mut params = Vec::new();
        self.skip_whitespace();
        if self.byte(self.pos) == Some(b']') {
            self.pos += 1;
            return Some(params);
        }
        loop {
            self.skip_whitespace();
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
                params.push(Param::Str(if escaped {
                    let mut value = String::with_capacity(raw.len());
                    let mut chars = raw.chars();
                    while let Some(c) = chars.next() {
                        value.push(if c == '\\' { chars.next()? } else { c });
                    }
                    Cow::Owned(value)
                } else {
                    Cow::Borrowed(raw)
                }));
            } else {
                let start = self.pos;
                while let Some(c) = self
                    .char_at(self.pos)
                    .filter(|&c| c.is_alphanumeric() || "_-+.".contains(c))
                {
                    self.pos += c.len_utf8();
                }
                let word = &src[start..self.pos];
                if let Ok(int) = word.parse::<i64>() {
                    params.push(Param::Int(int));
                } else if is_ident(word) {
                    params.push(Param::Symbol(Cow::Borrowed(word)));
                } else if let Ok(float) = word.parse::<f64>() {
                    params.push(Param::Float(float));
                } else {
                    return None;
                }
            }
            self.skip_whitespace();
            match self.byte(self.pos)? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(params);
                }
                _ => return None,
            }
        }
    }

    /// Take a body verbatim up to the balancing `}`.  `\{`, `\}` and `\\` are unescaped.
    fn raw_body(&mut self) -> bool {
        let opening = self.pos - 1;
        if self.memo.unmatched.contains(&opening) {
            return false;
        }
        // Offsets of the braces open within the body.
        let mut open: Vec<usize> = Vec::new();
        let mut segment = self.pos;
        loop {
            let Some(c) = self.byte(self.pos) else {
                // Every brace still open has no partner, whichever block asks about it later.
                self.memo.unmatched.insert(opening);
                self.memo.unmatched.extend(open);
                return false;
            };
            match c {
                b'\\' if matches!(self.byte(self.pos + 1), Some(b'{' | b'}' | b'\\')) => {
                    self.text(segment, self.pos);
                    segment = self.pos + 1;
                    self.pos += 2;
                    continue;
                }
                b'}' if open.is_empty() => {
                    self.text(segment, self.pos);
                    self.pos += 1;
                    return true;
                }
                b'{' => open.push(self.pos),
                b'}' => {
                    open.pop();
                }
                _ => {}
            }
            self.pos += 1;
        }
    }

    /// `` `text` `` or `` `[processor] text` ``, given the range between the backticks.
    fn literal(&mut self, start: usize, end: usize) {
        let src = self.src;
        let content = &src[start..end];
        let named = content
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
            .filter(|(name, _)| is_ident(name));
        match named {
            Some((name, text)) => {
                let name = Param::Symbol(Cow::Borrowed(name));
                self.out.push(Event::start("Literal", vec![name]));
                self.out.push(Event::Text(Cow::Borrowed(text)));
            }
            None => {
                self.out.push(Event::start("Literal", vec![]));
                self.out.push(Event::Text(Cow::Borrowed(content)));
            }
        }
        self.out.push(Event::End);
    }
}
