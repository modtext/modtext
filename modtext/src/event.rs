//! The event stream every phase speaks.
//!
//! A document is a stream of `Start`, `Text` and `End` events forming exactly one root block.
//! Sources (the parser, a stored IR document) produce them; sinks (the IR builder, formatters,
//! the long-form printer) consume them.  Events borrow from whatever produced them, so a
//! pipeline can run without copying text or materializing a tree.
//!
//! A text run may arrive as several consecutive `Text` events.

use std::borrow::Cow;
use std::fmt;
use std::io;

/// A range of bytes in the source a block was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Param<'a> {
    Symbol(Cow<'a, str>),
    Str(Cow<'a, str>),
    Int(i64),
    Float(f64),
}

/// The opening of a block: a processor name and the parameters passed to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag<'a> {
    pub processor: Cow<'a, str>,
    /// The parameters given in order.
    pub params: Vec<Param<'a>>,
    /// The parameters given by name, which come after those.
    pub named: Vec<(Cow<'a, str>, Param<'a>)>,
    /// Where the block was written, when it came from source.
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event<'a> {
    Start(Tag<'a>),
    Text(Cow<'a, str>),
    End,
}

impl<'a> Event<'a> {
    pub fn start(processor: impl Into<Cow<'a, str>>, params: Vec<Param<'a>>, span: Span) -> Self {
        Event::Start(Tag {
            processor: processor.into(),
            params,
            named: Vec::new(),
            span: Some(span),
        })
    }
}

impl<'a> Tag<'a> {
    /// The parameter given by a name, if one was.
    pub fn named(&self, name: &str) -> Option<&Param<'a>> {
        self.named
            .iter()
            .find(|(given, _)| given == name)
            .map(|(_, value)| value)
    }

    /// The string given by a name, if one was.
    pub fn named_str(&self, name: &str) -> Option<&str> {
        match self.named(name) {
            Some(Param::Str(text) | Param::Symbol(text)) => Some(text),
            _ => None,
        }
    }
}

/// Events with everything which does not affect meaning removed: where blocks were written,
/// and how runs of text happen to be divided.
pub(crate) fn normalized<'a>(events: impl IntoIterator<Item = Event<'a>>) -> Vec<Event<'a>> {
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

/// The ways a stream of events can fail to be one well-formed document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamError {
    /// Text or a block arrived outside the root block.
    OutsideRoot,
    /// An `End` arrived with no block open.
    UnmatchedEnd,
    /// The stream finished with blocks still open, or with no root block at all.
    Incomplete,
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            StreamError::OutsideRoot => "content outside the root block",
            StreamError::UnmatchedEnd => "a block was ended that was never started",
            StreamError::Incomplete => "the document has no root block or has unclosed blocks",
        })
    }
}

impl std::error::Error for StreamError {}

/// What can go wrong in a sink which writes a stream of events out.
#[derive(Debug)]
pub enum WriteError {
    /// The events were not one well-formed document.
    Stream(StreamError),
    Io(io::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Stream(e) => e.fmt(f),
            WriteError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<StreamError> for WriteError {
    fn from(e: StreamError) -> Self {
        WriteError::Stream(e)
    }
}

impl From<io::Error> for WriteError {
    fn from(e: io::Error) -> Self {
        WriteError::Io(e)
    }
}

/// Tracks whether a stream of events is well formed.  Every sink uses this, so they all agree
/// on what a malformed stream is.
#[derive(Default)]
pub(crate) struct Balance {
    depth: usize,
    closed: bool,
}

impl Balance {
    pub(crate) fn depth(&self) -> usize {
        self.depth
    }

    pub(crate) fn start(&mut self) -> Result<(), StreamError> {
        if self.closed {
            return Err(StreamError::OutsideRoot);
        }
        self.depth += 1;
        Ok(())
    }

    pub(crate) fn text(&self) -> Result<(), StreamError> {
        if self.depth == 0 {
            return Err(StreamError::OutsideRoot);
        }
        Ok(())
    }

    pub(crate) fn end(&mut self) -> Result<(), StreamError> {
        if self.depth == 0 {
            return Err(StreamError::UnmatchedEnd);
        }
        self.depth -= 1;
        self.closed = self.depth == 0;
        Ok(())
    }

    pub(crate) fn finish(&self) -> Result<(), StreamError> {
        if self.closed {
            Ok(())
        } else {
            Err(StreamError::Incomplete)
        }
    }
}
