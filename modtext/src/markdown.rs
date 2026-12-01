//! MarkDown in and out.
//!
//! `Source` reads MarkDown (CommonMark with tables, footnotes, task lists and strikethrough) as
//! a stream of events using the standard processors, so MarkDown goes through the same passes
//! and into the same sinks as %Text does.  `write` is a sink which prints events as MarkDown.
//!
//! Reading loses nothing.  What a document says becomes blocks.  How it was spelled, wherever
//! that is not how `write` would spell the same blocks, is kept beside them in a `%MarkDown`
//! block holding the source itself.  `write` uses that source for as long as it still reads as
//! the blocks it is kept with, so MarkDown which is read and written comes back as it was, and
//! MarkDown which has been edited in between is written from what it now says.
//!
//! Writing is not exact, because %Text says things MarkDown cannot.  Underline is written as
//! `<u>` HTML and comments as HTML comments.  A list which is not numbered gets one bullet,
//! and a marker which is not that bullet is kept as the start of its item's text.  The name on an inline literal is dropped.  A
//! processor MarkDown has no form for is written as its contents alone, and its name is
//! returned so that the caller can say so.

use crate::event::{normalized, Balance, Event, Param, Span, StreamError, Tag};
use crate::longform::Error;
use pulldown_cmark as md;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::ops::Range;

/// The processor which records how blocks were written in MarkDown.
pub const SOURCE: &str = "MarkDown";

fn options() -> md::Options {
    md::Options::ENABLE_STRIKETHROUGH
        | md::Options::ENABLE_TABLES
        | md::Options::ENABLE_FOOTNOTES
        | md::Options::ENABLE_TASKLISTS
}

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

fn symbol<'a>(name: &'static str) -> Vec<Param<'a>> {
    vec![Param::Symbol(Cow::Borrowed(name))]
}

/// One top-level block of a MarkDown document.
struct Block<'a> {
    events: Vec<Event<'a>>,
    /// Where it is in the source.
    range: Range<usize>,
    /// The link definitions and footnotes it refers to; footnotes begin with `^`.
    uses: Vec<String>,
}

/// Turns MarkDown into events, a top-level block at a time.
struct Translator<'a> {
    src: &'a str,
    events: Box<dyn Iterator<Item = (md::Event<'a>, Range<usize>)> + 'a>,
    /// The next number of each open list, for the ones which are numbered.
    lists: Vec<Option<u64>>,
    /// The column alignments of each open table, and the next column.
    tables: Vec<(Vec<md::Alignment>, usize)>,
    out: Vec<Event<'a>>,
    uses: Vec<String>,
}

impl<'a> Translator<'a> {
    fn new(src: &'a str) -> Self {
        Self::over(src, md::Parser::new_ext(src, options()))
    }

    fn over(src: &'a str, parser: md::Parser<'a>) -> Self {
        Translator {
            src,
            events: Box::new(parser.into_offset_iter()),
            lists: Vec::new(),
            tables: Vec::new(),
            out: Vec::new(),
            uses: Vec::new(),
        }
    }

    fn next_block(&mut self) -> Option<Block<'a>> {
        let (event, range) = self.events.next()?;
        let mut depth = self.translate(event, Span::new(range.start, range.end));
        while depth > 0 {
            let Some((event, range)) = self.events.next() else {
                break;
            };
            depth += self.translate(event, Span::new(range.start, range.end));
        }
        Some(Block {
            events: std::mem::take(&mut self.out),
            range,
            uses: std::mem::take(&mut self.uses),
        })
    }

    fn start(&mut self, processor: &'static str, params: Vec<Param<'a>>, span: Span) -> i32 {
        self.out.push(Event::start(processor, params, span));
        1
    }

    /// A block with nothing in it but text.
    fn leaf(&mut self, processor: &'static str, params: Vec<Param<'a>>, text: Cow<'a, str>, span: Span) -> i32 {
        self.out.push(Event::start(processor, params, span));
        if !text.is_empty() {
            self.out.push(Event::Text(text));
        }
        self.out.push(Event::End);
        0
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

    fn refers(&mut self, kind: md::LinkType, id: &str) {
        use md::LinkType::{Collapsed, Reference, Shortcut};
        if matches!(kind, Reference | Collapsed | Shortcut) {
            self.uses.push(id.to_string());
        }
    }

    /// Translate one event, returning how many more blocks are open after it than before.
    fn translate(&mut self, event: md::Event<'a>, span: Span) -> i32 {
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
                    self.leaf("LiteralBlock", params, Cow::Owned(text), span)
                }
                md::Tag::HtmlBlock => {
                    let text = self.text_to_end();
                    self.start("Paragraph", vec![], span);
                    self.leaf("escape", vec![], Cow::Owned(text.trim_end().to_string()), span);
                    self.out.push(Event::End);
                    0
                }
                md::Tag::List(first) => {
                    self.lists.push(first);
                    let params = if first.is_some() { symbol("ordered") } else { vec![] };
                    self.start("List", params, span)
                }
                md::Tag::Item => {
                    let marker = match self.lists.last_mut() {
                        Some(Some(number)) => {
                            *number += 1;
                            Cow::Owned((*number - 1).to_string())
                        }
                        // The bullet as it was written.
                        _ => match self.src.get(span.start..span.start + 1) {
                            Some(bullet @ ("*" | "+")) => Cow::Borrowed(bullet),
                            _ => Cow::Borrowed("-"),
                        },
                    };
                    self.start("Item", vec![Param::Str(marker)], span)
                }
                md::Tag::Emphasis => self.start("Style", symbol("italic"), span),
                md::Tag::Strong => self.start("Style", symbol("bold"), span),
                md::Tag::Strikethrough => self.start("Style", symbol("strikethrough"), span),
                md::Tag::Link { link_type, dest_url, title, id } => {
                    self.refers(link_type, &id);
                    let mut params = vec![Param::Str(cow(dest_url))];
                    if !title.is_empty() {
                        params.push(Param::Str(cow(title)));
                    }
                    self.start("Link", params, span)
                }
                md::Tag::Image { link_type, dest_url, title, id } => {
                    self.refers(link_type, &id);
                    let description = self.text_to_end();
                    let mut params = vec![Param::Str(cow(dest_url))];
                    if !description.is_empty() || !title.is_empty() {
                        params.push(Param::Str(Cow::Owned(description)));
                    }
                    if !title.is_empty() {
                        params.push(Param::Str(cow(title)));
                    }
                    self.leaf("Image", params, Cow::Borrowed(""), span)
                }
                md::Tag::Table(alignments) => {
                    self.tables.push((alignments, 0));
                    self.start("Table", vec![], span)
                }
                md::Tag::TableHead | md::Tag::TableRow => {
                    if let Some((_, column)) = self.tables.last_mut() {
                        *column = 0;
                    }
                    let head = matches!(tag, md::Tag::TableHead);
                    self.start("Row", if head { symbol("head") } else { vec![] }, span)
                }
                md::Tag::TableCell => {
                    let mut alignment = md::Alignment::None;
                    if let Some((alignments, column)) = self.tables.last_mut() {
                        alignment = alignments.get(*column).copied().unwrap_or(md::Alignment::None);
                        *column += 1;
                    }
                    let params = match alignment {
                        md::Alignment::None => vec![],
                        md::Alignment::Left => symbol("left"),
                        md::Alignment::Center => symbol("center"),
                        md::Alignment::Right => symbol("right"),
                    };
                    self.start("Cell", params, span)
                }
                md::Tag::FootnoteDefinition(name) => {
                    self.start("Footnote", vec![Param::Str(cow(name))], span)
                }
                // Extensions which are not switched on, so never seen.  Should that change,
                // the check pass will say that this is not a known processor.
                _ => self.start("Unsupported", vec![], span),
            },
            md::Event::End(tag) => {
                match tag {
                    md::TagEnd::List(_) => drop(self.lists.pop()),
                    md::TagEnd::Table => drop(self.tables.pop()),
                    _ => {}
                }
                self.out.push(Event::End);
                -1
            }
            md::Event::Text(text) => {
                self.out.push(Event::Text(cow(text)));
                0
            }
            md::Event::Code(text) => self.leaf("Literal", vec![], cow(text), span),
            md::Event::Html(text) | md::Event::InlineHtml(text) => {
                self.leaf("escape", vec![], cow(text), span)
            }
            md::Event::SoftBreak => {
                self.out.push(Event::Text(Cow::Borrowed("\n")));
                0
            }
            md::Event::HardBreak => self.leaf("Break", vec![], Cow::Borrowed(""), span),
            md::Event::Rule => self.leaf("Rule", vec![], Cow::Borrowed(""), span),
            md::Event::FootnoteReference(name) => {
                self.uses.push(format!("^{name}"));
                self.leaf("FootnoteRef", vec![Param::Str(cow(name))], Cow::Borrowed(""), span)
            }
            md::Event::TaskListMarker(done) => {
                let item = self.out.iter_mut().rev().find_map(|event| match event {
                    Event::Start(tag) if tag.processor == "Item" => Some(tag),
                    _ => None,
                });
                if let Some(item) = item.filter(|item| item.params.len() == 1) {
                    item.params.extend(symbol(if done { "done" } else { "todo" }));
                }
                0
            }
            md::Event::InlineMath(text) | md::Event::DisplayMath(text) => {
                self.out.push(Event::Text(cow(text)));
                0
            }
        }
    }
}

/// How `write` spells a block which has no record of how it was written.
fn canonical<'a>(block: &[Event<'a>]) -> String {
    let mut events = vec![Event::start("Document", vec![], Span::new(0, 0))];
    events.extend(block.iter().cloned());
    events.push(Event::End);
    let (mut text, _) = to_string(events).unwrap_or_default();
    text.truncate(text.trim_end_matches('\n').len());
    text
}

enum State {
    Start,
    Body,
    Done,
}

/// Iterates the events of a MarkDown document.
pub struct Source<'a> {
    src: &'a str,
    blocks: Translator<'a>,
    /// Where each link definition is written, by its label in lower case.
    definitions: HashMap<String, Range<usize>>,
    /// Where each footnote is written, by its name.
    footnotes: HashMap<String, Range<usize>>,
    /// How much of the source has been accounted for.
    cursor: usize,
    /// Whether any block has been read yet.
    begun: bool,
    queue: VecDeque<Event<'a>>,
    state: State,
}

impl<'a> Source<'a> {
    pub fn new(src: &'a str) -> Self {
        let parser = md::Parser::new_ext(src, options());
        let definitions = parser
            .reference_definitions()
            .iter()
            .map(|(label, definition)| (label.to_lowercase(), definition.span.clone()))
            .collect();
        let mut footnotes = HashMap::new();
        if src.contains("[^") {
            for (event, range) in md::Parser::new_ext(src, options()).into_offset_iter() {
                if let md::Event::Start(md::Tag::FootnoteDefinition(name)) = event {
                    footnotes.insert(name.to_string(), range);
                }
            }
        }
        Source {
            src,
            blocks: Translator::over(src, parser),
            definitions,
            footnotes,
            cursor: 0,
            begun: false,
            queue: VecDeque::new(),
            state: State::Start,
        }
    }

    /// Queue the next block, with a record of its source if `write` would spell it differently.
    fn next_block(&mut self) -> bool {
        let src = self.src;
        let Some(block) = self.blocks.next_block() else {
            // Whatever follows the last block: blank lines, definitions, or no line ending.
            let rest = &src[self.cursor..];
            if rest != if self.begun { "\n" } else { "" } {
                let span = Span::new(self.cursor, src.len());
                self.queue.push_back(Event::start(SOURCE, vec![Param::Str(Cow::Borrowed(rest))], span));
                self.queue.push_back(Event::End);
            }
            return false;
        };
        let content = src[block.range.clone()].trim_end();
        let end = (block.range.start + content.len()).max(self.cursor);
        // Everything from the end of the block before: what separates them, then the block.
        let written = &src[self.cursor..end];
        let span = Span::new(self.cursor, end);
        self.cursor = end;

        let spelled = canonical(&block.events);
        let same = match self.begun {
            true => written.strip_prefix("\n\n") == Some(spelled.as_str()),
            false => written == spelled,
        };
        self.begun = true;
        if same {
            self.queue.extend(block.events);
            return true;
        }
        let mut params = vec![Param::Str(Cow::Borrowed(written))];
        let mut referred: Vec<Range<usize>> = block
            .uses
            .iter()
            .filter_map(|name| match name.strip_prefix('^') {
                Some(footnote) => self.footnotes.get(footnote),
                None => self.definitions.get(&name.to_lowercase()),
            })
            .cloned()
            .collect();
        referred.sort_by_key(|range| range.start);
        referred.dedup();
        if !referred.is_empty() {
            let context: Vec<&str> = referred.into_iter().map(|range| src[range].trim()).collect();
            params.push(Param::Str(Cow::Owned(context.join("\n\n"))));
        }
        self.queue.push_back(Event::start(SOURCE, params, span));
        self.queue.extend(block.events);
        self.queue.push_back(Event::End);
        true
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
                    return Some(Event::start("Document", vec![], Span::new(0, self.src.len())));
                }
                State::Body => {
                    if !self.next_block() {
                        self.state = State::Done;
                        self.queue.push_back(Event::End);
                    }
                }
                State::Done => return None,
            }
        }
    }
}

/// Whether MarkDown source still reads as the blocks it is recorded with.  `context` is source
/// from elsewhere in the document which it refers to.
fn reads_as(source: &str, context: &str, blocks: &[Event]) -> bool {
    // The context goes first, because where a name is defined twice the first definition is
    // the one which counts, and the context holds the ones which counted.
    let whole;
    let (text, from) = if context.is_empty() {
        (source, 0)
    } else {
        whole = format!("{context}\n\n{source}");
        (whole.as_str(), context.len() + 2)
    };
    let mut translator = Translator::new(text);
    let mut read = Vec::new();
    while let Some(block) = translator.next_block() {
        // The context is there to be referred to, not to be compared.
        if block.range.start >= from {
            read.extend(block.events);
        }
    }
    normalized(read) == normalized(blocks.iter().cloned())
}

/// The definitions and footnotes written in some MarkDown, by name, with their source.
fn defined(text: &str) -> Vec<(String, &str)> {
    let parser = md::Parser::new_ext(text, options());
    let definitions = parser.reference_definitions();
    let mut found: Vec<(String, &str)> = definitions
        .iter()
        .map(|(label, definition)| (label.to_lowercase(), text[definition.span.clone()].trim()))
        .collect();
    for (event, range) in parser.into_offset_iter() {
        if let md::Event::Start(md::Tag::FootnoteDefinition(name)) = event {
            found.push((format!("^{name}"), text[range].trim()));
        }
    }
    found
}

/// What an open block needs remembered while it is written.
enum Open {
    /// Holds blocks, and there is nothing to do when it ends.
    Group,
    /// Text flows through it, and there is nothing to do when it ends.
    Plain,
    /// A block which ends its line.
    Line,
    Heading,
    /// A block whose lines all begin with something this many bytes long.
    Prefixed(usize),
    /// A list which is not ordered has one bullet throughout, or MarkDown reads it as several.
    List { ordered: bool, items: usize, loose: bool, bullet: Option<String> },
    /// Whether the item holds blocks yet, and how far its contents are indented.
    Item { blocks: bool, width: usize },
    /// Whether this is the heading row, and the alignment of each cell so far.
    Row { head: bool, alignments: Vec<&'static str> },
    Cell,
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
    /// How many table cells are open.
    cells: usize,
    /// Text waiting to be written, so that a run of text is escaped as a whole however many
    /// events it arrived in.
    pending: String,
    /// The last character written.
    last: Option<char>,
    /// Whether the output ends with recorded source, which says how the document ends.
    exact_end: bool,
    /// Whether the current line is finished but its line ending not yet written.  Recorded
    /// source brings its own.
    owed: bool,
    lost: Vec<String>,
}

impl<W: io::Write> Writer<'_, W> {
    /// Write text exactly, beginning each line with the prefix.
    fn newline(&mut self) -> io::Result<()> {
        if self.line_start {
            self.out.write_all(self.prefix.trim_end().as_bytes())?;
        }
        self.out.write_all(b"\n")?;
        self.last = Some('\n');
        self.line_start = true;
        self.newlines += 1;
        self.exact_end = false;
        Ok(())
    }

    /// Write the line ending which is owed, if one is.
    fn settle(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.owed) {
            self.newline()?;
        }
        Ok(())
    }

    fn raw(&mut self, text: &str) -> io::Result<()> {
        if !text.is_empty() {
            self.settle()?;
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.newline()?;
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
                self.exact_end = false;
            }
        }
        Ok(())
    }

    /// Write recorded source, which is already exactly what belongs in the output.
    fn exact(&mut self, source: &str, ends_document: bool) -> io::Result<()> {
        self.owed = false;
        self.out.write_all(source.as_bytes())?;
        self.exact_end = ends_document;
        if source.is_empty() {
            return Ok(());
        }
        let ending = source.len() - source.trim_end_matches('\n').len();
        self.newlines = if ending == source.len() { self.newlines + ending } else { ending };
        self.line_start = ending > 0;
        self.last = source.chars().next_back();
        self.fresh = false;
        Ok(())
    }

    fn end_line(&mut self) -> io::Result<()> {
        self.owed |= !self.line_start;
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
        let mut at_start = self.line_start || self.owed;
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
                '|' => self.cells > 0,
                '#' | '>' | '=' => at_start,
                '-' | '+' => at_start && next.is_none_or(|n| n == ' ' || n == '-'),
                _ => false,
            };
            if escape {
                out.push('\\');
            }
            out.push(c);
            at_start = false;
            i += 1;
        }
        self.raw(&out)
    }

    /// Write the text gathered so far.
    fn flush(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut self.pending);
        self.text(&pending)
    }

    fn inline_parent(&self) -> bool {
        matches!(self.open.last(), Some(Open::Plain | Open::Heading | Open::Cell | Open::Close(_)))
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

    fn event(&mut self, event: Event<'_>) -> io::Result<()> {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::Text(text) => {
                match self.open.last_mut() {
                    Some(Open::Raw { text: gathered, .. }) => gathered.push_str(&text),
                    _ => self.pending.push_str(&text),
                }
                Ok(())
            }
            Event::End => self.end(),
        }
    }

    fn start(&mut self, tag: Tag<'_>) -> io::Result<()> {
        self.flush()?;
        let first = match tag.params.first() {
            Some(Param::Symbol(symbol)) => symbol.as_ref(),
            _ => "",
        };
        let strings: Vec<&str> = tag
            .params
            .iter()
            .filter_map(|param| match param {
                Param::Str(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        let open = match tag.processor.as_ref() {
            "Document" | SOURCE | "Table" => {
                if tag.processor == "Table" {
                    self.block()?;
                }
                Open::Group
            }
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
                Open::Prefixed(2)
            }
            "Footnote" => {
                self.block()?;
                self.raw(&format!("[^{}]: ", strings.first().copied().unwrap_or("")))?;
                self.prefix.push_str("    ");
                self.fresh = true;
                Open::Prefixed(4)
            }
            "FootnoteRef" => {
                self.raw(&format!("[^{}]", strings.first().copied().unwrap_or("")))?;
                Open::Plain
            }
            "List" => {
                if matches!(self.open.last(), Some(Open::Item { .. })) {
                    self.block()?;
                } else {
                    self.gap()?;
                }
                Open::List {
                    ordered: first == "ordered",
                    items: 0,
                    loose: false,
                    bullet: None,
                }
            }
            "Item" => {
                let marker = strings.first().copied().unwrap_or("-");
                let mut bullet = "- ".to_string();
                let mut shown = None;
                if let Some(Open::List { ordered, items, loose, bullet: chosen }) = self.open.last_mut() {
                    *items += 1;
                    let first = *items == 1;
                    let (ordered, loose) = (*ordered, *loose);
                    if ordered {
                        bullet = format!("{}. ", marker.parse::<u64>().unwrap_or(1));
                    } else {
                        // The first item decides the bullet.  A marker which is not that bullet
                        // is kept as the start of its item's text.
                        let chosen = chosen.get_or_insert_with(|| match marker {
                            "*" | "+" => marker.to_string(),
                            _ => "-".to_string(),
                        });
                        bullet = format!("{chosen} ");
                        if marker != chosen {
                            shown = Some(format!("{marker}) "));
                        }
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
                if let Some(Param::Symbol(task)) = tag.params.get(1) {
                    self.raw(if task == "done" { "[x] " } else { "[ ] " })?;
                    self.fresh = true;
                }
                if let Some(shown) = shown {
                    self.text(&shown)?;
                }
                Open::Item {
                    blocks: false,
                    width: bullet.len(),
                }
            }
            "Row" => {
                self.end_line()?;
                self.raw("|")?;
                Open::Row {
                    head: first == "head",
                    alignments: Vec::new(),
                }
            }
            "Cell" => {
                if let Some(Open::Row { alignments, .. }) = self.open.last_mut() {
                    alignments.push(match first {
                        "left" => ":---",
                        "center" => ":---:",
                        "right" => "---:",
                        _ => "---",
                    });
                }
                self.raw(" ")?;
                self.one_line += 1;
                self.cells += 1;
                Open::Cell
            }
            "Style" => {
                let (open, close) = match first {
                    "bold" => ("**", "**"),
                    "italic" => ("*", "*"),
                    "strikethrough" => ("~~", "~~"),
                    _ => ("<u>", "</u>"),
                };
                self.raw(open)?;
                Open::Close(Cow::Borrowed(close))
            }
            "Link" => {
                let address = strings.first().copied().unwrap_or("");
                self.raw("[")?;
                Open::Close(Cow::Owned(format!("]({})", link_target(address, strings.get(1).copied()))))
            }
            "Image" => {
                let address = strings.first().copied().unwrap_or("");
                self.raw("![")?;
                self.one_line += 1;
                self.text(strings.get(1).copied().unwrap_or(""))?;
                self.one_line -= 1;
                self.raw(&format!("]({})", link_target(address, strings.get(2).copied())))?;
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
            Some(Open::Prefixed(width)) => {
                self.prefix.truncate(self.prefix.len() - width);
                self.fresh = false;
                self.end_line()
            }
            Some(Open::Item { width, .. }) => {
                self.prefix.truncate(self.prefix.len() - width);
                self.fresh = false;
                self.end_line()
            }
            Some(Open::Row { head, alignments }) => {
                self.end_line()?;
                if head {
                    self.raw("|")?;
                    for alignment in alignments {
                        self.raw(&format!(" {alignment} |"))?;
                    }
                    self.end_line()?;
                }
                Ok(())
            }
            Some(Open::Cell) => {
                self.one_line -= 1;
                self.cells -= 1;
                self.raw(" |")
            }
            Some(Open::Close(close)) => self.raw(&close),
            Some(Open::Raw { tag, text, inline }) => self.raw_block(&tag, &text, inline),
            Some(Open::Group | Open::Plain | Open::List { .. }) | None => Ok(()),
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

/// An address, and perhaps a title, as they appear between the parentheses of a link.
fn link_target(address: &str, title: Option<&str>) -> String {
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
    if let Some(title) = title {
        out.push_str(&format!(" \"{}\"", title.replace('\\', "\\\\").replace('"', "\\\"")));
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
        cells: 0,
        pending: String::new(),
        last: None,
        exact_end: false,
        owed: false,
        lost: Vec::new(),
    };
    // Recorded source which was used, where it refers to something defined elsewhere.
    let mut used: Vec<(String, String)> = Vec::new();

    let mut events = events.into_iter();
    while let Some(event) = events.next() {
        match event {
            // Blocks recorded with their source, at the top level: use the source if it still
            // reads as these blocks, and write the blocks themselves if it does not.
            Event::Start(tag) if tag.processor == SOURCE && balance.depth() == 1 => {
                balance.start()?;
                let mut blocks = Vec::new();
                let mut depth = 1usize;
                while depth > 0 {
                    let Some(event) = events.next() else {
                        break;
                    };
                    match event {
                        Event::Start(_) => depth += 1,
                        Event::End => depth -= 1,
                        Event::Text(_) => {}
                    }
                    if depth > 0 {
                        blocks.push(event);
                    }
                }
                if depth > 0 {
                    break;
                }
                balance.end()?;
                let (source, context) = match tag.params.as_slice() {
                    [Param::Str(source)] => (Some(source.as_ref()), ""),
                    [Param::Str(source), Param::Str(context)] => (Some(source.as_ref()), context.as_ref()),
                    _ => (None, ""),
                };
                match source.filter(|source| reads_as(source, context, &blocks)) {
                    Some(source) => {
                        // Source with no blocks is what follows the last block.
                        writer.exact(source, blocks.is_empty())?;
                        if !context.is_empty() || source.contains("]:") {
                            used.push((source.to_string(), context.to_string()));
                        }
                    }
                    None => {
                        for event in blocks {
                            writer.event(event)?;
                        }
                    }
                }
            }
            Event::Start(_) => {
                balance.start()?;
                writer.event(event)?;
            }
            Event::Text(_) => {
                balance.text()?;
                writer.event(event)?;
            }
            Event::End => {
                balance.end()?;
                writer.event(event)?;
            }
        }
    }
    balance.finish()?;

    // Source which was used may refer to a definition written beside a block which has since
    // changed, and so was not written.  Anything left undefined is defined at the end.
    let written: Vec<String> = used
        .iter()
        .flat_map(|(source, _)| defined(source))
        .map(|(name, _)| name)
        .collect();
    let mut missing: Vec<(String, &str)> = Vec::new();
    for (_, context) in &used {
        for (name, text) in defined(context) {
            if !written.contains(&name) && !missing.iter().any(|(n, _)| *n == name) {
                missing.push((name, text));
            }
        }
    }
    for (_, text) in missing {
        writer.gap()?;
        writer.raw(text)?;
    }
    if !writer.exact_end {
        writer.end_line()?;
        writer.settle()?;
    }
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
