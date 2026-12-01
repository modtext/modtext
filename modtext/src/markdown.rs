//! MarkDown in and out.
//!
//! `Source` reads MarkDown (CommonMark with tables, footnotes, task lists and strikethrough) as
//! a stream of events, and nothing in what it reads records that it was MarkDown.  Which
//! processors those events are of is not decided here: each processor says, where it is
//! defined, what it is to MarkDown, and this module works from that.  So MarkDown goes through the same passes and into the
//! same sinks as %Text does.  `write` is a sink which prints events as MarkDown.
//!
//! Reading keeps everything MarkDown says.  It does not keep how it was spelled where two
//! spellings say the same thing: which character marked emphasis, whether a link was written
//! inline or by reference, how a heading was underlined.  A definition nothing refers to says
//! nothing, and is not kept.
//!
//! Writing is not exact either, because %Text says things MarkDown cannot.  Underline is
//! written as `<u>` HTML.  A list which is not numbered gets one bullet, and a marker which is
//! not that bullet is kept as the start of its item's text.  The name on an inline literal is
//! dropped.  A processor MarkDown has no form for is written as its contents alone, and its
//! name is returned so that the caller can say so.

use crate::event::WriteError;
use crate::event::{Balance, Event, Param, Span, StreamError, Tag};
use crate::module::{Language, Level};
use pulldown_cmark as md;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::io;
use std::ops::Range;

/// What a processor's blocks can be to MarkDown.  A processor is given a role where it is
/// defined, and reading and writing MarkDown go by roles alone.
///
/// A role comes with the parameters MarkDown needs of it, after any the role was given with:
/// a heading's level; a list's `ordered` if it is numbered; an item's marker, and `task=done`
/// or `task=todo` if it is a task; a row's `head`; a cell's `left`, `center` or `right`; a
/// link's or image's address, and `title=` if it has one; a footnote's name; a block of code's
/// language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Document,
    Paragraph,
    Heading,
    Quote,
    List,
    Item,
    Table,
    Row,
    Cell,
    Footnote,
    FootnoteRef,
    Emphasis,
    Strong,
    Strikethrough,
    Link,
    /// Its body is its description.
    Image,
    /// Text which is not markup, within text.
    Code,
    /// The same, standing alone.
    CodeBlock,
    Html,
    HtmlBlock,
    Comment,
    Break,
    Rule,
    /// Something MarkDown has no form of its own for, written with this before and after it.
    Wrap(&'static str, &'static str),
    /// Text written exactly as it is.
    Verbatim,
}

impl Role {
    /// Whether blocks of this role stand on their own lines.  A comment may do either.
    fn stands_alone(self) -> bool {
        use Role::*;
        matches!(
            self,
            Document
                | Paragraph
                | Heading
                | Quote
                | List
                | Item
                | Table
                | Row
                | Cell
                | Footnote
                | CodeBlock
                | HtmlBlock
                | Comment
                | Rule
        )
    }
}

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

/// The text of a block made of lines.  The last line of a file may have no line ending, which
/// says nothing about the block: it is a line all the same.
fn whole_lines(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// What an HTML comment says, if that is all some HTML is.
fn comment(html: &str) -> Option<&str> {
    let inside = html.trim().strip_prefix("<!--")?.strip_suffix("-->")?;
    (!inside.contains("-->")).then(|| inside.trim())
}

fn symbol<'a>(name: &'static str) -> Vec<Param<'a>> {
    vec![Param::Symbol(Cow::Borrowed(name))]
}

/// Turns MarkDown into events, a top-level block at a time.
struct Translator<'a> {
    src: &'a str,
    language: &'a Language,
    events: Box<dyn Iterator<Item = (md::Event<'a>, Range<usize>)> + 'a>,
    /// The next number of each open list, for the ones which are numbered.
    lists: Vec<Option<u64>>,
    /// The column alignments of each open table, and the next column.
    tables: Vec<(Vec<md::Alignment>, usize)>,
    out: Vec<Event<'a>>,
}

impl<'a> Translator<'a> {
    fn new(src: &'a str, language: &'a Language) -> Self {
        Translator {
            src,
            language,
            events: Box::new(md::Parser::new_ext(src, options()).into_offset_iter()),
            lists: Vec::new(),
            tables: Vec::new(),
            out: Vec::new(),
        }
    }

    /// The events of the next top-level block.
    fn next_block(&mut self) -> Option<Vec<Event<'a>>> {
        let (event, range) = self.events.next()?;
        let mut depth = self.translate(event, Span::new(range.start, range.end));
        while depth > 0 {
            let Some((event, range)) = self.events.next() else {
                break;
            };
            depth += self.translate(event, Span::new(range.start, range.end));
        }
        Some(std::mem::take(&mut self.out))
    }

    /// The processor which has a role, and the parameters which give it that role followed by
    /// those MarkDown supplies.  A role no processor has is read as a processor nothing knows,
    /// which the check pass then reports.
    /// The same, with a parameter given by name.
    fn named(
        &mut self,
        role: Role,
        params: Vec<Param<'a>>,
        named: Option<(&'static str, Param<'a>)>,
        span: Span,
    ) -> i32 {
        let mut event = self.tag(role, params, span);
        if let Event::Start(tag) = &mut event {
            tag.named
                .extend(named.map(|(name, value)| (Cow::Borrowed(name), value)));
        }
        self.out.push(event);
        1
    }

    fn tag(&self, role: Role, params: Vec<Param<'a>>, span: Span) -> Event<'a> {
        match self.language.markdown_processor(role) {
            Some((name, given)) => {
                let mut all: Vec<Param<'a>> = given.to_vec();
                all.extend(params);
                Event::start(name, all, span)
            }
            None => Event::start(format!("MarkDown{role:?}"), params, span),
        }
    }

    fn start(&mut self, role: Role, params: Vec<Param<'a>>, span: Span) -> i32 {
        self.out.push(self.tag(role, params, span));
        1
    }

    /// A block with nothing in it but text.
    fn leaf(&mut self, role: Role, params: Vec<Param<'a>>, text: Cow<'a, str>, span: Span) -> i32 {
        self.out.push(self.tag(role, params, span));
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
                md::Event::Text(t)
                | md::Event::Code(t)
                | md::Event::Html(t)
                | md::Event::InlineHtml(t) => text.push_str(&t),
                md::Event::SoftBreak | md::Event::HardBreak => text.push('\n'),
                _ => {}
            }
        }
        text
    }

    /// Translate one event, returning how many more blocks are open after it than before.
    fn translate(&mut self, event: md::Event<'a>, span: Span) -> i32 {
        match event {
            md::Event::Start(tag) => match tag {
                md::Tag::Paragraph => self.start(Role::Paragraph, vec![], span),
                md::Tag::Heading { level, .. } => {
                    self.start(Role::Heading, vec![Param::Int(level as i64)], span)
                }
                md::Tag::BlockQuote(_) => self.start(Role::Quote, vec![], span),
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
                    let text = whole_lines(self.text_to_end());
                    self.leaf(Role::CodeBlock, params, Cow::Owned(text), span)
                }
                md::Tag::HtmlBlock => {
                    let text = whole_lines(self.text_to_end());
                    match comment(&text) {
                        Some(note) => {
                            self.leaf(Role::Comment, vec![], Cow::Owned(note.to_string()), span)
                        }
                        None => self.leaf(Role::HtmlBlock, vec![], Cow::Owned(text), span),
                    }
                }
                md::Tag::List(first) => {
                    self.lists.push(first);
                    let params = if first.is_some() {
                        symbol("ordered")
                    } else {
                        vec![]
                    };
                    self.start(Role::List, params, span)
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
                    self.start(Role::Item, vec![Param::Str(marker)], span)
                }
                md::Tag::Emphasis => self.start(Role::Emphasis, vec![], span),
                md::Tag::Strong => self.start(Role::Strong, vec![], span),
                md::Tag::Strikethrough => self.start(Role::Strikethrough, vec![], span),
                md::Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    ..
                } => {
                    // `<someone@example.com>` means a link which sends mail.
                    let address = match link_type {
                        md::LinkType::Email => Cow::Owned(format!("mailto:{dest_url}")),
                        _ => cow(dest_url),
                    };
                    let title = (!title.is_empty()).then(|| ("title", Param::Str(cow(title))));
                    self.named(Role::Link, vec![Param::Str(address)], title, span)
                }
                md::Tag::Image {
                    dest_url, title, ..
                } => {
                    let title = (!title.is_empty()).then(|| ("title", Param::Str(cow(title))));
                    self.named(Role::Image, vec![Param::Str(cow(dest_url))], title, span)
                }
                md::Tag::Table(alignments) => {
                    self.tables.push((alignments, 0));
                    self.start(Role::Table, vec![], span)
                }
                md::Tag::TableHead | md::Tag::TableRow => {
                    if let Some((_, column)) = self.tables.last_mut() {
                        *column = 0;
                    }
                    let head = matches!(tag, md::Tag::TableHead);
                    self.start(Role::Row, if head { symbol("head") } else { vec![] }, span)
                }
                md::Tag::TableCell => {
                    let mut alignment = md::Alignment::None;
                    if let Some((alignments, column)) = self.tables.last_mut() {
                        alignment = alignments
                            .get(*column)
                            .copied()
                            .unwrap_or(md::Alignment::None);
                        *column += 1;
                    }
                    let params = match alignment {
                        md::Alignment::None => vec![],
                        md::Alignment::Left => symbol("left"),
                        md::Alignment::Center => symbol("center"),
                        md::Alignment::Right => symbol("right"),
                    };
                    self.start(Role::Cell, params, span)
                }
                md::Tag::FootnoteDefinition(name) => {
                    self.start(Role::Footnote, vec![Param::Str(cow(name))], span)
                }
                // Extensions which are not switched on, so never seen.  Should that change,
                // the check pass will say that this is not a known processor.
                other => {
                    self.out
                        .push(Event::start(format!("MarkDown{other:?}"), vec![], span));
                    1
                }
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
            md::Event::Code(text) => self.leaf(Role::Code, vec![], cow(text), span),
            md::Event::Html(text) | md::Event::InlineHtml(text) => match comment(&text) {
                Some(note) => self.leaf(Role::Comment, vec![], Cow::Owned(note.to_string()), span),
                None => self.leaf(Role::Html, vec![], cow(text), span),
            },
            md::Event::SoftBreak => {
                self.out.push(Event::Text(Cow::Borrowed("\n")));
                0
            }
            md::Event::HardBreak => self.leaf(Role::Break, vec![], Cow::Borrowed(""), span),
            md::Event::Rule => self.leaf(Role::Rule, vec![], Cow::Borrowed(""), span),
            md::Event::FootnoteReference(name) => self.leaf(
                Role::FootnoteRef,
                vec![Param::Str(cow(name))],
                Cow::Borrowed(""),
                span,
            ),
            md::Event::TaskListMarker(done) => {
                let language = self.language;
                let item = self.out.iter_mut().rev().find_map(|event| match event {
                    Event::Start(tag) if language.markdown_role(tag) == Some(Role::Item) => {
                        Some(tag)
                    }
                    _ => None,
                });
                if let Some(item) = item.filter(|item| item.named("task").is_none()) {
                    let task = Param::Symbol(Cow::Borrowed(if done { "done" } else { "todo" }));
                    item.named.push((Cow::Borrowed("task"), task));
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

enum State {
    Start,
    Body,
    Done,
}

/// Iterates the events of a MarkDown document.
pub struct Source<'a> {
    src: &'a str,
    blocks: Translator<'a>,
    queue: VecDeque<Event<'a>>,
    state: State,
}

impl<'a> Source<'a> {
    /// Read MarkDown as blocks of whichever processors of a language say they are what
    /// MarkDown is made of.
    pub fn new(src: &'a str, language: &'a Language) -> Self {
        Source {
            src,
            blocks: Translator::new(src, language),
            queue: VecDeque::new(),
            state: State::Start,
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
                    return Some(self.blocks.tag(
                        Role::Document,
                        vec![],
                        Span::new(0, self.src.len()),
                    ));
                }
                State::Body => match self.blocks.next_block() {
                    Some(events) => self.queue = events.into(),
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

struct PendingItem {
    first: bool,
    bullet: String,
    task: Option<&'static str>,
    shown: Option<String>,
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
    /// A list has one mark throughout, or MarkDown reads it as several: a bullet, or what
    /// follows each number.  `avoid` is the mark of a list this one directly follows, which it
    /// must differ from or MarkDown reads the two as one.
    ///
    /// A list is loose once an item of it holds a paragraph.  `lone` is how far the contents of
    /// its only item so far are indented, when that item holds one paragraph and nothing else.
    List {
        ordered: bool,
        items: usize,
        loose: bool,
        mark: Option<String>,
        avoid: Option<String>,
        lone: Option<usize>,
    },
    /// How many blocks the item holds, whether the last thing in it was text and not a block,
    /// and how far its contents are indented.
    Item {
        blocks: usize,
        text_last: bool,
        width: usize,
    },
    /// Whether this is the heading row, and the alignment of each cell so far.
    Row {
        head: bool,
        alignments: Vec<&'static str>,
    },
    Cell,
    /// Something to write when it ends.
    Close(Cow<'static, str>),
    /// Raw text gathered until the block ends.
    Raw {
        role: Role,
        info: String,
        text: String,
        inline: bool,
    },
}

struct Writer<'w, W> {
    out: &'w mut W,
    language: &'w Language,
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
    /// The mark of a list which has just ended, and how many blocks were open around it.
    ended_list: Option<(usize, String)>,
    /// An item which has started but whose marker is not written yet, because how it is set
    /// apart from the item before depends on what it turns out to hold.
    item: Option<PendingItem>,
    /// How many headings are open.
    headings: usize,
    /// Whether the current line is finished but its line ending not yet written.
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
            }
        }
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
                    !(before.is_some_and(char::is_alphanumeric)
                        && next.is_some_and(char::is_alphanumeric))
                }
                '|' => self.cells > 0,
                // Octothorpes at the end of a heading would be read as closing it.
                '#' if self.headings > 0 => next.is_none_or(|n| n == '#'),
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
        self.begin_item(false)?;
        let pending = std::mem::take(&mut self.pending);
        self.ended_list = None;
        self.in_text();
        self.text(&pending)
    }

    /// Note that what is being written, if it is directly in a list item, is part of its text.
    fn in_text(&mut self) {
        if let Some(Open::Item { text_last, .. }) = self.open.last_mut() {
            *text_last = true;
        }
    }

    fn inline_parent(&self) -> bool {
        matches!(
            self.open.last(),
            Some(Open::Plain | Open::Heading | Open::Cell | Open::Close(_))
        ) || matches!(self.open.last(), Some(Open::Item { blocks: 0, .. }) if !self.fresh)
    }

    /// Note that the enclosing list item holds a block, and separate this one from the last.
    fn block(&mut self) -> io::Result<()> {
        let loose = match self.open.iter().rev().nth(1) {
            Some(Open::List { loose, .. }) => *loose,
            _ => true,
        };
        let mut tight = false;
        if let Some(Open::Item {
            blocks, text_last, ..
        }) = self.open.last_mut()
        {
            // In an item of a list which is not loose nothing is set apart by a blank line,
            // and nor is a block straight after an item's text.
            tight = std::mem::take(text_last) || !loose;
            *blocks += 1;
        }
        if tight {
            self.end_line()
        } else {
            self.gap()
        }
    }

    /// Write the marker of an item which has started, now that what it begins with is known.
    fn begin_item(&mut self, with_paragraph: bool) -> io::Result<()> {
        let Some(item) = self.item.take() else {
            return Ok(());
        };
        let mut loose = false;
        if let Some(Open::List {
            loose: list_loose, ..
        }) = self.open.iter_mut().rev().nth(1)
        {
            *list_loose |= with_paragraph;
            loose = *list_loose;
        }
        if !item.first {
            self.end_line()?;
            if loose {
                self.gap()?;
            }
        }
        self.raw(&item.bullet)?;
        self.prefix.push_str(&" ".repeat(item.bullet.len()));
        self.fresh = true;
        if let Some(task) = item.task {
            self.raw(task)?;
            self.fresh = true;
        }
        if let Some(shown) = item.shown {
            self.text(&shown)?;
        }
        Ok(())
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
        let role = self.language.markdown_role(&tag);
        self.begin_item(role == Some(Role::Paragraph))?;
        // An exclamation mark straight before a link would make it an image.
        if role == Some(Role::Link) && self.pending.ends_with('!') {
            self.pending.pop();
            self.flush()?;
            self.raw("\\!")?;
        }
        self.flush()?;
        let ended_list = self.ended_list.take();
        // Something MarkDown has no form for is written as part of the text if it is within text.
        let stands_alone = match role {
            Some(role) => role.stands_alone(),
            None => self.language.level(&tag.processor) == Level::Block,
        };
        if !stands_alone {
            self.in_text();
        }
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
        let open = match role {
            Some(Role::Document | Role::Table) => {
                if role == Some(Role::Table) {
                    self.block()?;
                }
                Open::Group
            }
            Some(Role::Paragraph) => {
                let in_item = matches!(self.open.last(), Some(Open::Item { .. }));
                if in_item {
                    if let Some(Open::List { loose, .. }) = self.open.iter_mut().rev().nth(1) {
                        *loose = true;
                    }
                }
                self.block()?;
                Open::Plain
            }
            Some(Role::Heading) => {
                self.block()?;
                let level = match tag.params.as_slice() {
                    [Param::Int(level @ 1..=6)] => *level as usize,
                    _ => 1,
                };
                self.raw(&format!("{} ", "#".repeat(level)))?;
                self.one_line += 1;
                self.headings += 1;
                Open::Heading
            }
            Some(Role::Quote) => {
                self.block()?;
                // Part way along a line, as straight after a list marker, the first line's
                // mark has to be written here.
                if !self.line_start && !self.owed {
                    self.raw("> ")?;
                }
                self.prefix.push_str("> ");
                Open::Prefixed(2)
            }
            Some(Role::Footnote) => {
                self.block()?;
                self.raw(&format!("[^{}]: ", strings.first().copied().unwrap_or("")))?;
                self.prefix.push_str("    ");
                self.fresh = true;
                Open::Prefixed(4)
            }
            Some(Role::FootnoteRef) => {
                self.raw(&format!("[^{}]", strings.first().copied().unwrap_or("")))?;
                Open::Plain
            }
            Some(Role::List) => {
                if matches!(self.open.last(), Some(Open::Item { .. })) {
                    self.block()?;
                } else {
                    self.gap()?;
                }
                Open::List {
                    ordered: first == "ordered",
                    items: 0,
                    loose: false,
                    mark: None,
                    avoid: ended_list
                        .filter(|(depth, _)| *depth == self.open.len())
                        .map(|(_, mark)| mark),
                    lone: None,
                }
            }
            Some(Role::Item) => {
                let marker = strings.first().copied().unwrap_or("-");
                let mut bullet = "- ".to_string();
                let mut shown = None;
                let mut first = true;
                if let Some(Open::List {
                    ordered,
                    items,
                    mark,
                    avoid,
                    lone,
                    ..
                }) = self.open.last_mut()
                {
                    *items += 1;
                    first = *items == 1;
                    *lone = None;
                    let ordered = *ordered;
                    // The first item decides the list's mark.
                    let mark = mark.get_or_insert_with(|| {
                        let wanted = match marker {
                            _ if ordered => ".",
                            "*" | "+" => marker,
                            _ => "-",
                        };
                        match (avoid.as_deref() == Some(wanted), wanted) {
                            (false, _) => wanted,
                            (true, ".") => ")",
                            (true, "-") => "*",
                            (true, _) => "-",
                        }
                        .to_string()
                    });
                    if ordered {
                        bullet = format!("{}{mark} ", marker.parse::<u64>().unwrap_or(1));
                    } else {
                        bullet = format!("{mark} ");
                        // A marker which is not the list's bullet, or one of the other bullets
                        // standing in for it, is kept as the start of its item's text.
                        if !matches!(marker, "-" | "*" | "+") {
                            shown = Some(format!("{marker}) "));
                        }
                    }
                }
                let task = match tag.named_str("task") {
                    Some("done") => Some("[x] "),
                    Some(_) => Some("[ ] "),
                    None => None,
                };
                let width = bullet.len();
                self.item = Some(PendingItem {
                    first,
                    bullet,
                    task,
                    shown,
                });
                Open::Item {
                    blocks: 0,
                    text_last: false,
                    width,
                }
            }
            Some(Role::Row) => {
                self.end_line()?;
                self.raw("|")?;
                Open::Row {
                    head: first == "head",
                    alignments: Vec::new(),
                }
            }
            Some(Role::Cell) => {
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
            Some(role @ (Role::Emphasis | Role::Strong | Role::Strikethrough | Role::Wrap(..))) => {
                let (open, close) = match role {
                    Role::Strong => ("**", "**"),
                    Role::Emphasis => ("*", "*"),
                    Role::Strikethrough => ("~~", "~~"),
                    Role::Wrap(open, close) => (open, close),
                    _ => ("", ""),
                };
                self.raw(open)?;
                Open::Close(Cow::Borrowed(close))
            }
            Some(Role::Link) => {
                let address = strings.first().copied().unwrap_or("");
                self.raw("[")?;
                Open::Close(Cow::Owned(format!(
                    "]({})",
                    link_target(address, tag.named_str("title"))
                )))
            }
            Some(Role::Image) => {
                let address = strings.first().copied().unwrap_or("");
                self.raw("![")?;
                Open::Close(Cow::Owned(format!(
                    "]({})",
                    link_target(address, tag.named_str("title"))
                )))
            }
            Some(Role::Break) => {
                self.raw("\\\n")?;
                Open::Plain
            }
            Some(Role::Rule) => {
                self.block()?;
                self.raw("---")?;
                Open::Line
            }
            Some(
                role @ (Role::Code
                | Role::CodeBlock
                | Role::Comment
                | Role::Verbatim
                | Role::Html
                | Role::HtmlBlock),
            ) => {
                let inline = self.inline_parent();
                let info = match tag.params.last() {
                    Some(Param::Symbol(info) | Param::Str(info)) => info.to_string(),
                    _ => String::new(),
                };
                Open::Raw {
                    role,
                    info,
                    text: String::new(),
                    inline,
                }
            }
            None => {
                if !self.lost.iter().any(|name| *name == tag.processor) {
                    self.lost.push(tag.processor.to_string());
                }
                Open::Plain
            }
        };
        self.open.push(open);
        Ok(())
    }

    fn end(&mut self) -> io::Result<()> {
        self.begin_item(false)?;
        self.flush()?;
        match self.open.pop() {
            Some(Open::Line) => self.end_line(),
            Some(Open::Heading) => {
                self.one_line -= 1;
                self.headings -= 1;
                self.end_line()
            }
            Some(Open::Prefixed(width)) => {
                self.prefix.truncate(self.prefix.len() - width);
                self.fresh = false;
                self.end_line()
            }
            Some(Open::Item { width, blocks, .. }) => {
                self.prefix.truncate(self.prefix.len() - width);
                self.fresh = false;
                if let Some(Open::List {
                    loose: true,
                    items: 1,
                    lone,
                    ..
                }) = self.open.last_mut()
                {
                    *lone = (blocks == 1).then_some(width);
                }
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
            Some(Open::Raw {
                role,
                info,
                text,
                inline,
            }) => self.raw_block(role, &info, &text, inline),
            Some(Open::List { mark, lone, .. }) => {
                // A list is loose when something in it is set apart by a blank line.  One item
                // holding one paragraph has nothing to set apart, so a definition which defines
                // nothing is: the one way MarkDown has to say this.
                if let Some(width) = lone {
                    self.prefix.push_str(&" ".repeat(width));
                    self.gap()?;
                    self.raw("[//]: #")?;
                    self.prefix.truncate(self.prefix.len() - width);
                    self.end_line()?;
                }
                self.ended_list = mark.map(|mark| (self.open.len(), mark));
                Ok(())
            }
            Some(Open::Group | Open::Plain) | None => Ok(()),
        }
    }

    fn raw_block(&mut self, role: Role, info: &str, text: &str, inline: bool) -> io::Result<()> {
        let longest_run = |text: &str| {
            let mut longest = 0;
            let mut run = 0;
            for c in text.chars() {
                run = if c == '`' { run + 1 } else { 0 };
                longest = longest.max(run);
            }
            longest
        };
        match role {
            Role::Code => {
                let ticks = "`".repeat(longest_run(text) + 1);
                // A space at each end is taken off when read, unless there is nothing but spaces.
                let spaced =
                    text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty();
                let pad = text.starts_with('`') || text.ends_with('`') || spaced;
                let pad = if pad { " " } else { "" };
                self.raw(&format!("{ticks}{pad}{text}{pad}{ticks}"))
            }
            Role::CodeBlock => {
                self.block()?;
                let fence = "`".repeat((longest_run(text) + 1).max(3));
                self.raw(&format!("{fence}{info}\n"))?;
                self.raw(text)?;
                if !text.is_empty() && !text.ends_with('\n') {
                    self.raw("\n")?;
                }
                self.raw(&fence)?;
                self.end_line()
            }
            Role::Comment => {
                if !inline {
                    self.block()?;
                }
                // Only the end of a comment cannot appear within one.
                let text = text.trim().replace("-->", "-- >");
                self.raw(&format!("<!-- {text} -->"))?;
                if inline {
                    Ok(())
                } else {
                    self.end_line()
                }
            }
            Role::HtmlBlock => {
                self.block()?;
                self.raw(text)?;
                self.end_line()
            }
            _ => self.raw(text),
        }
    }
}

/// An address, and perhaps a title, as they appear between the parentheses of a link.
fn link_target(address: &str, title: Option<&str>) -> String {
    let mut depth = 0i32;
    let mut balanced = true;
    for c in address.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        balanced &= depth >= 0;
    }
    let plain = !address.is_empty()
        && balanced
        && depth == 0
        && !address.starts_with('<')
        && !address.chars().any(|c| c.is_whitespace() || c.is_control());
    let mut out = String::with_capacity(address.len() + 2);
    if !plain {
        out.push('<');
    }
    let chars: Vec<char> = address.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let escape = match c {
            // A backslash before punctuation would be read as escaping it.
            '\\' => chars.get(i + 1).is_none_or(|n| n.is_ascii_punctuation()),
            '<' | '>' => !plain,
            // An ampersand which begins something read as a character's name.
            '&' => {
                let name = chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '#')
                    .count();
                name > 0 && chars.get(i + 1 + name) == Some(&';')
            }
            '\n' | '\r' => continue,
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
    }
    if !plain {
        out.push('>');
    }
    if let Some(title) = title {
        out.push_str(&format!(
            " \"{}\"",
            title.replace('\\', "\\\\").replace('"', "\\\"")
        ));
    }
    out
}

/// Write events as MarkDown.  Returns the names of processors which MarkDown has no form for,
/// and whose contents alone were written.
pub fn write<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    out: &mut W,
) -> Result<Vec<String>, WriteError> {
    let mut balance = Balance::default();
    let mut writer = Writer {
        out,
        language,
        open: Vec::new(),
        prefix: String::new(),
        line_start: true,
        newlines: 0,
        fresh: true,
        one_line: 0,
        cells: 0,
        pending: String::new(),
        last: None,
        ended_list: None,
        item: None,
        headings: 0,
        owed: false,
        lost: Vec::new(),
    };
    for event in events {
        match &event {
            Event::Start(_) => balance.start()?,
            Event::Text(_) => balance.text()?,
            Event::End => balance.end()?,
        }
        writer.event(event)?;
    }
    balance.finish()?;
    writer.end_line()?;
    writer.settle()?;
    Ok(writer.lost)
}

pub fn to_string<'a>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
) -> Result<(String, Vec<String>), StreamError> {
    let mut out = Vec::new();
    match write(events, language, &mut out) {
        Ok(lost) => Ok((String::from_utf8(out).expect("MarkDown is UTF-8"), lost)),
        Err(WriteError::Stream(e)) => Err(e),
        Err(WriteError::Io(e)) => unreachable!("writing to memory cannot fail: {e}"),
    }
}
