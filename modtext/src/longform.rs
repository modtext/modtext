//! Prints an event stream in the expanded long form, e.g.
//! `%Style[bold]{%Style[italic]{bold and italicized text}}`.
//!
//! The output is itself valid %Text and parses back to the same document.  The root block is
//! implied: its children are printed as the top-level blocks of the output.

use crate::event::{Balance, Event, Param, StreamError, Tag};
use crate::module::{Body, Language};
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    /// The events were not one well-formed document.
    Stream(StreamError),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Stream(e) => e.fmt(f),
            Error::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<StreamError> for Error {
    fn from(e: StreamError) -> Self {
        Error::Stream(e)
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

struct Frame {
    raw: bool,
    container: bool,
    children: usize,
}

/// Write events as long-form %Text in the given language.
pub fn write<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    out: &mut W,
) -> Result<(), Error> {
    let mut balance = Balance::default();
    let mut stack: Vec<Frame> = Vec::new();
    // The last character written in the current run of text, which decides escaping.
    let mut previous: Option<char> = None;
    let mut buffer = String::new();

    for event in events {
        match &event {
            Event::Start(_) => balance.start()?,
            Event::Text(_) => balance.text()?,
            Event::End => balance.end()?,
        }
        match event {
            Event::Start(tag) => {
                let top_level = stack.len() == 1;
                if let Some(parent) = stack.last_mut() {
                    if top_level {
                        if parent.children > 0 {
                            out.write_all(b"\n\n")?;
                        }
                    } else if parent.container {
                        out.write_all(b"\n    ")?;
                    }
                    parent.children += 1;
                    buffer.clear();
                    write_tag(&tag, &mut buffer);
                    out.write_all(buffer.as_bytes())?;
                }
                stack.push(Frame {
                    raw: language.body(&tag.processor) == Body::Raw,
                    container: language.body(&tag.processor) == Body::Blocks,
                    children: 0,
                });
                previous = None;
            }
            Event::Text(text) => {
                let Some(frame) = stack.last_mut() else {
                    continue;
                };
                frame.children += 1;
                buffer.clear();
                if frame.raw {
                    for c in text.chars() {
                        if matches!(c, '\\' | '{' | '}') {
                            buffer.push('\\');
                        }
                        buffer.push(c);
                    }
                } else {
                    write_text(&text, language, &mut previous, &mut buffer);
                }
                out.write_all(buffer.as_bytes())?;
            }
            Event::End => {
                let Some(frame) = stack.pop() else {
                    continue;
                };
                if stack.is_empty() {
                    out.write_all(b"\n")?;
                } else {
                    if frame.container && frame.children > 0 {
                        out.write_all(b"\n")?;
                    }
                    out.write_all(b"}")?;
                }
                previous = None;
            }
        }
    }
    Ok(balance.finish()?)
}

pub fn to_string<'a>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
) -> Result<String, StreamError> {
    let mut out = Vec::new();
    match write(events, language, &mut out) {
        Ok(()) => Ok(String::from_utf8(out).expect("long form is UTF-8")),
        Err(Error::Stream(e)) => Err(e),
        Err(Error::Io(e)) => unreachable!("writing to memory cannot fail: {e}"),
    }
}

pub(crate) fn write_tag(tag: &Tag, out: &mut String) {
    out.push('%');
    out.push_str(&tag.processor);
    if !tag.params.is_empty() {
        out.push('[');
        for (i, param) in tag.params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            match param {
                Param::Symbol(s) => out.push_str(s),
                Param::Str(s) => {
                    out.push('"');
                    for c in s.chars() {
                        if matches!(c, '\\' | '"') {
                            out.push('\\');
                        }
                        out.push(c);
                    }
                    out.push('"');
                }
                Param::Int(i) => out.push_str(&i.to_string()),
                Param::Float(f) => out.push_str(&format!("{f:?}")),
            }
        }
        out.push(']');
    }
    out.push('{');
}

/// Write text so that the parser reads every character back literally.  Style symbols are only
/// escaped where they could otherwise open a style.
fn write_text(text: &str, language: &Language, previous: &mut Option<char>, out: &mut String) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let escape = match c {
            '\\' | '%' | '{' | '}' => true,
            _ if !c.is_ascii() => false,
            _ if language.verbatim().is_some_and(|(symbol, _)| symbol == c as u8) => true,
            _ if language.delimiter(c as u8).is_some() => {
                let before_ok = previous.is_none_or(|p| !p.is_alphanumeric());
                before_ok && chars.peek().is_none_or(|n| !n.is_whitespace())
            }
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(c);
        *previous = Some(c);
    }
}
