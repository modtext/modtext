//! MarkDown in and out.
//!
//! `Source` reads CommonMark (plus strikethrough) as a stream of events using the standard
//! processors, so MarkDown goes through the same passes and into the same sinks as %Text does.
//! `write` is a sink which prints events as MarkDown.
//!
//! The two languages do not cover the same ground, so neither direction is exact:
//!
//! Reading: link and image titles are dropped, raw HTML becomes `%escape{...}`, and whether a
//! list was written with `-`, `*` or `+` is forgotten.
//!
//! Writing: underline is written as `<u>` HTML and comments as HTML comments.  A list which is
//! not ordered is written with `-`, with any marker but `-` kept as the start of the item's text.
//! The name on an inline literal is dropped.  A processor MarkDown has no form for is written as
//! its contents alone, and its name is returned so that the caller can say so.

use crate::event::{Balance, Event, Param, Span, StreamError, Tag};
use crate::longform::Error;
use pulldown_cmark as md;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::io;

fn cow(text: md::CowStr<'_>) -> Cow<'_, str> {
    match text {
        md::CowStr::Borrowed(text) => Cow::Borrowed(text),
        other => Cow::Owned(other.to_string()),
    }
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_alphabetic())
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

enum State {
    Start,
    Body,
    Done,
}

/// Iterates the events of a MarkDown document.
pub struct Source<'a> {
    events: Box<dyn Iterator<Item = (md::Event<'a>, std::ops::Range<usize>)> + 'a>,
    length: usize,
    /// The next number of each open list, for the ones which are numbered.
    lists: Vec<Option<u64>>,
    queue: VecDeque<Event<'a>>,
    state: State,
}

impl<'a> Source<'a> {
    pub fn new(src: &'a str) -> Self {
        let options = md::Options::ENABLE_STRIKETHROUGH;
        Source {
            events: Box::new(md::Parser::new_ext(src, options).into_offset_iter()),
            length: src.len(),
            lists: Vec::new(),
            queue: VecDeque::new(),
            state: State::Start,
        }
    }

    fn start(&mut self, processor: &'static str, params: Vec<Param<'a>>, span: Span) {
        self.queue.push_back(Event::start(processor, params, span));
    }

    /// A block with nothing in it but text.
    fn leaf(&mut self, processor: &'static str, params: Vec<Param<'a>>, text: Cow<'a, str>, span: Span) {
        self.start(processor, params, span);
        if !text.is_empty() {
            self.queue.push_back(Event::Text(text));
        }
        self.queue.push_back(Event::End);
    }

    /// The text of everything up to the end of the block which has just started.
    fn text_to_end(&mut self) -> String {
        let mut text = String::new();
        let mut depth = 1usize;
        for (event, _) in self.events.by_ref() {
            match event {
                md::Event::Start(_) => depth += 1,
                md::Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                md::Event::Text(t) | md::Event::Code(t) | md::Event::Html(t) | md::Event::InlineHtml(t) => {
                    text.push_str(&t)
                }
                md::Event::SoftBreak | md::Event::HardBreak => text.push('\n'),
                _ => {}
            }
        }
        text
    }

    fn translate(&mut self, event: md::Event<'a>, span: Span) {
        let symbol = |name: &'static str| vec![Param::Symbol(Cow::Borrowed(name))];
        match event {
            md::Event::Start(tag) => match tag {
                md::Tag::Paragraph => self.start("Paragraph", vec![], span),
                md::Tag::Heading { level, .. } => {
                    self.start("Heading", vec![Param::Int(level as i64)], span)
                }
                md::Tag::BlockQuote(_) => self.start("Quote", vec![], span),
                md::Tag::CodeBlock(kind) => {
                    let info = match &kind {
                        md::CodeBlockKind::Fenced(info) => info.trim(),
                        md::CodeBlockKind::Indented => "",
                    };
                    let params = match info {
                        "" => vec![],
                        _ if is_ident(info) => vec![Param::Symbol(Cow::Owned(info.to_string()))],
                        _ => vec![Param::Str(Cow::Owned(info.to_string()))],
                    };
                    let mut text = self.text_to_end();
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    self.leaf("LiteralBlock", params, Cow::Owned(text), span);
                }
                md::Tag::HtmlBlock => {
                    let text = self.text_to_end();
                    self.start("Paragraph", vec![], span);
                    self.leaf("escape", vec![], Cow::Owned(text.trim_end().to_string()), span);
                    self.queue.push_back(Event::End);
                }
                md::Tag::List(first) => {
                    self.lists.push(first);
                    let params = if first.is_some() { symbol("ordered") } else { vec![] };
                    self.start("List", params, span);
                }
                md::Tag::Item => {
                    let marker = match self.lists.last_mut() {
                        Some(Some(number)) => {
                            *number += 1;
                            Cow::Owned((*number - 1).to_string())
                        }
                        _ => Cow::Borrowed("-"),
                    };
                    self.start("Item", vec![Param::Str(marker)], span);
                }
                md::Tag::Emphasis => self.start("Style", symbol("italic"), span),
                md::Tag::Strong => self.start("Style", symbol("bold"), span),
                md::Tag::Strikethrough => self.start("Style", symbol("strikethrough"), span),
                md::Tag::Link { dest_url, .. } => {
                    self.start("Link", vec![Param::Str(cow(dest_url))], span)
                }
                md::Tag::Image { dest_url, .. } => {
                    let description = self.text_to_end();
                    let mut params = vec![Param::Str(cow(dest_url))];
                    if !description.is_empty() {
                        params.push(Param::Str(Cow::Owned(description)));
                    }
                    self.start("Image", params, span);
                    self.queue.push_back(Event::End);
                }
                // Extensions which are not switched on, so never seen.  Should that change,
                // the check pass will say that this is not a known processor.
                _ => self.start("Unsupported", vec![], span),
            },
            md::Event::End(tag) => {
                if matches!(tag, md::TagEnd::List(_)) {
                    self.lists.pop();
                }
                self.queue.push_back(Event::End);
            }
            md::Event::Text(text) => self.queue.push_back(Event::Text(cow(text))),
            md::Event::Code(text) => self.leaf("Literal", vec![], cow(text), span),
            md::Event::Html(text) | md::Event::InlineHtml(text) => {
                self.leaf("escape", vec![], cow(text), span)
            }
            md::Event::SoftBreak => self.queue.push_back(Event::Text(Cow::Borrowed("\n"))),
            md::Event::HardBreak => self.leaf("Break", vec![], Cow::Borrowed(""), span),
            md::Event::Rule => self.leaf("Rule", vec![], Cow::Borrowed(""), span),
            md::Event::InlineMath(text) | md::Event::DisplayMath(text) | md::Event::FootnoteReference(text) => {
                self.queue.push_back(Event::Text(cow(text)))
            }
            md::Event::TaskListMarker(_) => {}
        }
    }
}

impl<'a> Iterator for Source<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        loop {
            if let Some(event) = self.queue.pop_front() {
                return Some(event);
            }
            match self.state {
                State::Start => {
                    self.state = State::Body;
                    return Some(Event::start("Document", vec![], Span::new(0, self.length)));
                }
                State::Body => match self.events.next() {
                    Some((event, range)) => self.translate(event, Span::new(range.start, range.end)),
                    None => {
                        self.state = State::Done;
                        return Some(Event::End);
                    }
                },
                State::Done => return None,
            }
        }
    }
}

/// What an open block needs remembered while it is written.
enum Open {
    Document,
    /// Text flows through it, and there is nothing to do when it ends.
    Plain,
    /// A block which ends its line.
    Line,
    Heading,
    Quote,
    List { ordered: bool, items: usize, loose: bool },
    /// Whether the item holds blocks yet, and how far its contents are indented.
    Item { blocks: bool, width: usize },
    /// Something to write when it ends.
    Close(Cow<'static, str>),
    /// Raw text gathered until the block ends.
    Raw { tag: Tag<'static>, text: String, inline: bool },
}

struct Writer<'w, W> {
    out: &'w mut W,
    open: Vec<Open>,
    /// What every line begins with: quote markers and list indentation.
    prefix: String,
    line_start: bool,
    /// How many line endings the output currently ends with.
    newlines: usize,
    /// Whether the next block needs no gap before it: at the very start, or just after a list
    /// marker.
    fresh: bool,
    /// How many blocks are open which must stay on one line.
    one_line: usize,
    /// Text waiting to be written, so that a run of text is escaped as a whole however many
    /// events it arrived in.
    pending: String,
    /// The last character written.
    last: Option<char>,
    lost: Vec<String>,
}

impl<W: io::Write> Writer<'_, W> {
    /// Write text exactly, beginning each line with the prefix.
    fn raw(&mut self, text: &str) -> io::Result<()> {
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                if self.line_start {
                    self.out.write_all(self.prefix.trim_end().as_bytes())?;
                }
                self.out.write_all(b"\n")?;
                self.last = Some('\n');
                self.line_start = true;
                self.newlines += 1;
            }
            if !line.is_empty() {
                if self.line_start {
                    self.out.write_all(self.prefix.as_bytes())?;
                }
                self.out.write_all(line.as_bytes())?;
                self.last = line.chars().next_back();
                self.line_start = false;
                self.newlines = 0;
                self.fresh = false;
            }
        }
        Ok(())
    }

    fn end_line(&mut self) -> io::Result<()> {
        if !self.line_start {
            self.raw("\n")?;
        }
        Ok(())
    }

    /// Separate a new block from whatever came before it.
    fn gap(&mut self) -> io::Result<()> {
        if self.fresh {
            return Ok(());
        }
        self.end_line()?;
        while self.newlines < 2 {
            self.raw("\n")?;
        }
        Ok(())
    }

    /// Write text so that MarkDown reads every character literally.
    fn text(&mut self, text: &str) -> io::Result<()> {
        let mut out = String::with_capacity(text.len() + 8);
        let chars: Vec<char> = text.chars().collect();
        // Whether only spaces have been written on this line, so that a block marker could
        // still begin here.
        let mut at_start = self.line_start;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            if c == '\n' {
                out.push(if self.one_line > 0 { ' ' } else { '\n' });
                at_start = self.one_line == 0;
                i += 1;
                continue;
            }
            // MarkDown ignores how far a line of text is indented.
            if at_start && matches!(c, ' ' | '\t') {
                i += 1;
                continue;
            }
            if at_start && c.is_ascii_digit() {
                let digits = chars[i..].iter().take_while(|c| c.is_ascii_digit()).count();
                out.extend(&chars[i..i + digits]);
                i += digits;
                if matches!(chars.get(i), Some('.' | ')')) {
                    out.push('\\');
                }
                at_start = false;
                continue;
            }
            let escape = match c {
                '\\' | '`' | '*' | '[' | ']' | '<' | '&' | '~' => true,
                '_' => {
                    let before = i.checked_sub(1).map_or(self.last, |p| Some(chars[p]));
                    !(before.is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphanumeric))
                }
                '#' | '>' | '=' => at_start,
                '-' | '+' => at_start && next.is_none_or(|n| n == ' ' || n == '-'),
                _ => false,
            };
            if escape {
                out.push('\\');
            }
            out.push(c);
            at_start &= c == ' ';
            i += 1;
        }
        self.raw(&out)
    }

    fn inline_parent(&self) -> bool {
        matches!(self.open.last(), Some(Open::Plain | Open::Heading | Open::Close(_)))
            || matches!(self.open.last(), Some(Open::Item { blocks: false, .. }) if !self.fresh)
    }

    /// Note that the enclosing list item holds a block, and separate this one from the last.
    fn block(&mut self) -> io::Result<()> {
        let mut tight = false;
        if let Some(Open::Item { blocks, .. }) = self.open.last_mut() {
            // A list straight after an item's text belongs to that text.
            tight = !*blocks && !self.fresh;
            *blocks = true;
        }
        if tight {
            self.end_line()
        } else {
            self.gap()
        }
    }

    /// Write the text gathered so far.
    fn flush(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut self.pending);
        self.text(&pending)
    }

    fn start(&mut self, tag: Tag<'_>) -> io::Result<()> {
        self.flush()?;
        let symbol = match tag.params.as_slice() {
            [Param::Symbol(symbol)] => symbol.as_ref(),
            _ => "",
        };
        let open = match tag.processor.as_ref() {
            "Document" => Open::Document,
            "Paragraph" => {
                let in_item = matches!(self.open.last(), Some(Open::Item { .. }));
                if in_item {
                    if let Some(Open::List { loose, .. }) = self.open.iter_mut().rev().nth(1) {
                        *loose = true;
                    }
                }
                self.block()?;
                Open::Plain
            }
            "Heading" => {
                self.block()?;
                let level = match tag.params.as_slice() {
                    [Param::Int(level @ 1..=6)] => *level as usize,
                    _ => 1,
                };
                self.raw(&format!("{} ", "#".repeat(level)))?;
                self.one_line += 1;
                Open::Heading
            }
            "Quote" => {
                self.block()?;
                self.prefix.push_str("> ");
                Open::Quote
            }
            "List" => {
                if matches!(self.open.last(), Some(Open::Item { .. })) {
                    self.block()?;
                } else {
                    self.gap()?;
                }
                Open::List {
                    ordered: symbol == "ordered",
                    items: 0,
                    loose: false,
                }
            }
            "Item" => {
                let marker = match tag.params.as_slice() {
                    [Param::Str(marker)] => marker.as_ref(),
                    _ => "-",
                };
                let mut bullet = "- ".to_string();
                let mut shown = None;
                if let Some(Open::List { ordered, items, loose }) = self.open.last_mut() {
                    *items += 1;
                    let first = *items == 1;
                    let (ordered, loose) = (*ordered, *loose);
                    if ordered {
                        bullet = format!("{}. ", marker.parse::<u64>().unwrap_or(1));
                    } else if marker != "-" {
                        shown = Some(format!("{marker}) "));
                    }
                    if !first {
                        self.end_line()?;
                        if loose {
                            self.gap()?;
                        }
                    }
                }
                self.raw(&bullet)?;
                self.prefix.push_str(&" ".repeat(bullet.len()));
                self.fresh = true;
                if let Some(shown) = shown {
                    self.text(&shown)?;
                }
                Open::Item {
                    blocks: false,
                    width: bullet.len(),
                }
            }
            "Style" => {
                let (open, close) = match symbol {
                    "bold" => ("**", "**"),
                    "italic" => ("*", "*"),
                    "strikethrough" => ("~~", "~~"),
                    _ => ("<u>", "</u>"),
                };
                self.raw(open)?;
                Open::Close(Cow::Borrowed(close))
            }
            "Link" => {
                let address = match tag.params.as_slice() {
                    [Param::Str(address)] => address.as_ref(),
                    _ => "",
                };
                self.raw("[")?;
                Open::Close(Cow::Owned(format!("]({})", link_address(address))))
            }
            "Image" => {
                let (address, description) = match tag.params.as_slice() {
                    [Param::Str(address)] => (address.as_ref(), ""),
                    [Param::Str(address), Param::Str(description)] => {
                        (address.as_ref(), description.as_ref())
                    }
                    _ => ("", ""),
                };
                self.raw("![")?;
                self.one_line += 1;
                self.text(description)?;
                self.one_line -= 1;
                self.raw(&format!("]({})", link_address(address)))?;
                Open::Plain
            }
            "Break" => {
                self.raw("\\\n")?;
                Open::Plain
            }
            "Rule" => {
                self.block()?;
                self.raw("---")?;
                Open::Line
            }
            "Literal" | "LiteralBlock" | "Comment" | "escape" => {
                let inline = self.inline_parent();
                Open::Raw {
                    tag: Tag {
                        processor: Cow::Owned(tag.processor.to_string()),
                        params: tag.params.iter().map(owned).collect(),
                        span: None,
                    },
                    text: String::new(),
                    inline,
                }
            }
            other => {
                if !self.lost.iter().any(|name| name == other) {
                    self.lost.push(other.to_string());
                }
                Open::Plain
            }
        };
        self.open.push(open);
        Ok(())
    }

    fn end(&mut self) -> io::Result<()> {
        self.flush()?;
        match self.open.pop() {
            Some(Open::Line) => self.end_line(),
            Some(Open::Heading) => {
                self.one_line -= 1;
                self.end_line()
            }
            Some(Open::Quote) => {
                self.prefix.truncate(self.prefix.len() - 2);
                self.end_line()
            }
            Some(Open::Item { width, .. }) => {
                self.prefix.truncate(self.prefix.len() - width);
                self.fresh = false;
                self.end_line()
            }
            Some(Open::Close(close)) => self.raw(&close),
            Some(Open::Raw { tag, text, inline }) => self.raw_block(&tag, &text, inline),
            Some(Open::Document | Open::Plain | Open::List { .. }) | None => Ok(()),
        }
    }

    fn raw_block(&mut self, tag: &Tag, text: &str, inline: bool) -> io::Result<()> {
        let longest_run = |text: &str| {
            let mut longest = 0;
            let mut run = 0;
            for c in text.chars() {
                run = if c == '`' { run + 1 } else { 0 };
                longest = longest.max(run);
            }
            longest
        };
        match tag.processor.as_ref() {
            "Literal" => {
                let ticks = "`".repeat(longest_run(text) + 1);
                let pad = text.starts_with('`') || text.ends_with('`') || text.trim().is_empty();
                let pad = if pad && !text.is_empty() { " " } else { "" };
                self.raw(&format!("{ticks}{pad}{text}{pad}{ticks}"))
            }
            "LiteralBlock" => {
                self.block()?;
                let fence = "`".repeat((longest_run(text) + 1).max(3));
                let info = match tag.params.first() {
                    Some(Param::Symbol(info) | Param::Str(info)) => info.as_ref(),
                    _ => "",
                };
                self.raw(&format!("{fence}{info}\n"))?;
                if !text.is_empty() {
                    self.raw(text)?;
                    self.raw("\n")?;
                }
                self.raw(&fence)?;
                self.end_line()
            }
            "Comment" => {
                if !inline {
                    self.block()?;
                }
                let mut text = text.to_string();
                while text.contains("--") {
                    text = text.replace("--", "- -");
                }
                self.raw(&format!("<!-- {} -->", text.trim()))?;
                if inline {
                    Ok(())
                } else {
                    self.end_line()
                }
            }
            _ => self.raw(text),
        }
    }
}

fn owned(param: &Param) -> Param<'static> {
    match param {
        Param::Symbol(s) => Param::Symbol(Cow::Owned(s.to_string())),
        Param::Str(s) => Param::Str(Cow::Owned(s.to_string())),
        Param::Int(i) => Param::Int(*i),
        Param::Float(f) => Param::Float(*f),
    }
}

/// An address as it may appear between the parentheses of a link.
fn link_address(address: &str) -> String {
    let mut out = String::with_capacity(address.len());
    for c in address.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Write events as MarkDown.  Returns the names of processors which MarkDown has no form for,
/// and whose contents alone were written.
pub fn write<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    out: &mut W,
) -> Result<Vec<String>, Error> {
    let mut balance = Balance::default();
    let mut writer = Writer {
        out,
        open: Vec::new(),
        prefix: String::new(),
        line_start: true,
        newlines: 0,
        fresh: true,
        one_line: 0,
        pending: String::new(),
        last: None,
        lost: Vec::new(),
    };
    for event in events {
        match event {
            Event::Start(tag) => {
                balance.start()?;
                writer.start(tag)?;
            }
            Event::Text(text) => {
                balance.text()?;
                match writer.open.last_mut() {
                    Some(Open::Raw { text: gathered, .. }) => gathered.push_str(&text),
                    _ => writer.pending.push_str(&text),
                }
            }
            Event::End => {
                balance.end()?;
                writer.end()?;
            }
        }
    }
    balance.finish()?;
    writer.end_line()?;
    Ok(writer.lost)
}

pub fn to_string<'a>(
    events: impl IntoIterator<Item = Event<'a>>,
) -> Result<(String, Vec<String>), StreamError> {
    let mut out = Vec::new();
    match write(events, &mut out) {
        Ok(lost) => Ok((String::from_utf8(out).expect("MarkDown is UTF-8"), lost)),
        Err(Error::Stream(e)) => Err(e),
        Err(Error::Io(e)) => unreachable!("writing to memory cannot fail: {e}"),
    }
}
