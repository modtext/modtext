//! The formatting phase: renders a stream of events as HTML.
//!
//! How each processor is rendered comes from the language.  Rendering is a single pass which
//! writes as it goes and buffers nothing.

use crate::event::{Balance, Event, StreamError, Tag};
use crate::module::Language;
use std::borrow::Cow;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum RenderError {
    Processor {
        processor: String,
        message: String,
    },
    /// The events were not one well-formed document.
    Stream(StreamError),
    Io(io::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Processor { processor, message } => write!(f, "%{processor} {message}"),
            RenderError::Stream(e) => e.fmt(f),
            RenderError::Io(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<StreamError> for RenderError {
    fn from(e: StreamError) -> Self {
        RenderError::Stream(e)
    }
}

impl From<io::Error> for RenderError {
    fn from(e: io::Error) -> Self {
        RenderError::Io(e)
    }
}

fn error<T>(tag: &Tag, message: impl Into<String>) -> Result<T, RenderError> {
    Err(RenderError::Processor {
        processor: tag.processor.to_string(),
        message: message.into(),
    })
}

/// What a processor wants done with a block, decided when the block starts.
pub enum Handling {
    /// Write `open`, stream the body through, then write `close`.
    Wrap {
        open: Cow<'static, str>,
        close: Cow<'static, str>,
    },
    /// Write `open`, then only the text of the body, then `close`: for a body which is shown
    /// somewhere markup cannot go, such as an attribute.
    TextOnly {
        open: Cow<'static, str>,
        close: Cow<'static, str>,
    },
    /// Write `open`, then the text of the body exactly as it is, then `close`: for a body which
    /// is already HTML.
    Raw {
        open: Cow<'static, str>,
        close: Cow<'static, str>,
    },
    /// Drop the block and everything in it.
    Skip,
}

impl Handling {
    pub fn wrap(open: impl Into<Cow<'static, str>>, close: impl Into<Cow<'static, str>>) -> Self {
        Handling::Wrap {
            open: open.into(),
            close: close.into(),
        }
    }
}

/// Choices about the HTML which is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Whether HTML held in the document is written as HTML.  Anyone who can write the
    /// document can then write anything into the page, scripts included, so turn this off for
    /// documents from people who should not be able to.  The HTML is then shown as text.
    pub raw_html: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { raw_html: true }
    }
}

/// Where a block sits in the document, and how it is being rendered.
pub struct Context<'c> {
    /// The enclosing block, if any.
    pub parent: Option<&'c Tag<'c>>,
    pub options: Options,
}

/// Render a stream of events to `out` as an HTML fragment.
pub fn render<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    out: &mut W,
) -> Result<(), RenderError> {
    render_with(events, language, Options::default(), out)
}

/// Render a stream of events to `out` as an HTML fragment, with choices about how.
pub fn render_with<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    options: Options,
    out: &mut W,
) -> Result<(), RenderError> {
    // Each open block and what to write when it closes.
    let mut open: Vec<(Tag<'a>, Cow<'static, str>)> = Vec::new();
    let mut skipping = 0usize;
    // How many blocks were open when one asked for its body as text only.
    let mut text_only: Option<usize> = None;
    // The same, for one which asked for its body to be written as it is.
    let mut raw: Option<usize> = None;
    let mut balance = Balance::default();

    for event in events {
        match &event {
            Event::Start(_) => balance.start()?,
            Event::Text(_) => balance.text()?,
            Event::End => balance.end()?,
        }
        if skipping > 0 {
            match event {
                Event::Start(_) => skipping += 1,
                Event::End => skipping -= 1,
                Event::Text(_) => {}
            }
            continue;
        }
        match event {
            Event::Start(tag) if text_only.is_some() => open.push((tag, Cow::Borrowed(""))),
            Event::Start(tag) => {
                let Some(processor) = language.get(&tag.processor) else {
                    return error(&tag, "is not a known processor");
                };
                let Some(html) = processor.html_fn() else {
                    return error(&tag, "cannot be rendered as HTML");
                };
                let context = Context {
                    parent: open.last().map(|(parent, _)| parent),
                    options,
                };
                match html(&tag, &context) {
                    Ok(Handling::Wrap {
                        open: opening,
                        close,
                    }) => {
                        out.write_all(opening.as_bytes())?;
                        open.push((tag, close));
                    }
                    Ok(Handling::TextOnly {
                        open: opening,
                        close,
                    }) => {
                        out.write_all(opening.as_bytes())?;
                        open.push((tag, close));
                        text_only = Some(open.len());
                    }
                    Ok(Handling::Raw {
                        open: opening,
                        close,
                    }) => {
                        out.write_all(opening.as_bytes())?;
                        open.push((tag, close));
                        text_only = Some(open.len());
                        raw = Some(open.len());
                    }
                    Ok(Handling::Skip) => skipping = 1,
                    Err(message) => return error(&tag, message),
                }
            }
            Event::Text(text) if raw.is_some() => out.write_all(text.as_bytes())?,
            Event::Text(text) => out.write_all(escape(&text).as_bytes())?,
            Event::End => {
                if text_only == Some(open.len()) {
                    text_only = None;
                    raw = None;
                }
                let (_, close) = open.pop().ok_or(StreamError::UnmatchedEnd)?;
                out.write_all(close.as_bytes())?;
            }
        }
    }
    Ok(balance.finish()?)
}

/// Escape text for HTML, without copying when there is nothing to escape.
pub fn escape(text: &str) -> Cow<'_, str> {
    if !text.contains(['&', '<', '>', '"']) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// Render events to an HTML fragment held in memory.
pub fn to_string<'a>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
) -> Result<String, RenderError> {
    let mut out = Vec::new();
    render(events, language, &mut out)?;
    Ok(String::from_utf8(out).expect("rendered HTML is UTF-8"))
}

/// Render events to a complete, minimally styled HTML page.
pub fn render_page<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    language: &Language,
    options: Options,
    title: &str,
    out: &mut W,
) -> Result<(), RenderError> {
    write!(
        out,
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{}</title>
<style>
  body {{ max-width: 44rem; margin: 2rem auto; padding: 0 1rem; line-height: 1.55;
         font-family: system-ui, sans-serif; color-scheme: light dark; }}
  pre {{ padding: 0.75rem; overflow-x: auto; border: 1px solid color-mix(in srgb, currentColor 25%, transparent); }}
  blockquote {{ margin-left: 0; padding-left: 1rem; border-left: 3px solid color-mix(in srgb, currentColor 30%, transparent); }}
  ul.list {{ list-style: none; padding-left: 1rem; }}
  ul.list .marker {{ font-family: monospace; font-weight: bold; }}
</style>
</head>
<body>
"#,
        escape(title)
    )?;
    render_with(events, language, options, out)?;
    out.write_all(b"</body>\n</html>\n")?;
    Ok(())
}
