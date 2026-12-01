//! Prints an event stream in the expanded long form, e.g.
//! `%Style[bold]{%Style[italic]{bold and italicized text}}`.
//!
//! The output is itself valid %Text and parses back to the same document.  The root block is
//! implied: its children are printed as the top-level blocks of the output.

use crate::event::{Balance, Event, Param, StreamError, Tag, WriteError};
use crate::module::{Body, Language};
use std::io;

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
) -> Result<(), WriteError> {
    let mut balance = Balance::default();
    let mut stack: Vec<Frame> = Vec::new();
    let mut buffer = String::new();
    let mut pending = String::new();

    for event in events {
        match &event {
            Event::Start(_) => balance.start()?,
            Event::Text(_) => balance.text()?,
            Event::End => balance.end()?,
        }
        if !matches!(event, Event::Text(_)) && !pending.is_empty() {
            if let Some(frame) = stack.last_mut() {
                frame.children += 1;
                buffer.clear();
                if frame.raw {
                    for c in pending.chars() {
                        if matches!(c, '\\' | '{' | '}') {
                            buffer.push('\\');
                        }
                        buffer.push(c);
                    }
                } else {
                    crate::format::escape_text(language, &pending, &mut buffer);
                }
                out.write_all(buffer.as_bytes())?;
            }
            pending.clear();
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
            }
            // A run of text is written as a whole, however many events it arrives in, so
            // that the same document is always written the same way.
            Event::Text(text) => pending.push_str(&text),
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
        Err(WriteError::Stream(e)) => Err(e),
        Err(WriteError::Io(e)) => unreachable!("writing to memory cannot fail: {e}"),
    }
}

pub(crate) fn write_tag(tag: &Tag, out: &mut String) {
    fn value(param: &Param, out: &mut String) {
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
    out.push('%');
    out.push_str(&tag.processor);
    if !tag.params.is_empty() || !tag.named.is_empty() {
        out.push('[');
        let mut first = true;
        let mut separate = |out: &mut String| {
            if !std::mem::replace(&mut first, false) {
                out.push_str(", ");
            }
        };
        for param in &tag.params {
            separate(out);
            value(param, out);
        }
        for (name, param) in &tag.named {
            separate(out);
            out.push_str(name);
            out.push('=');
            value(param, out);
        }
        out.push(']');
    }
    out.push('{');
}
