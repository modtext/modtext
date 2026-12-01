//! The formatting phase: a registry of processors, and the default set which renders HTML.
//!
//! Rendering is a single pass over an event stream, writing output as it goes.  Nothing is
//! buffered unless a processor asks to capture its body.

use crate::event::{Balance, Event, Param, StreamError, Tag};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum RenderError {
    Processor { processor: String, message: String },
    /// The events were not one well-formed document.
    Stream(StreamError),
    Io(io::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Processor { processor, message } => write!(f, "%{processor}: {message}"),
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

fn error<T>(tag: &Tag, message: &str) -> Result<T, RenderError> {
    Err(RenderError::Processor {
        processor: tag.processor.to_string(),
        message: message.to_string(),
    })
}

/// What a processor wants done with a block, decided when the block starts.
pub enum Handling {
    /// Write `open`, stream the body through, then write `close`.
    Wrap {
        open: Cow<'static, str>,
        close: Cow<'static, str>,
    },
    /// Buffer the rendered body and write whatever the function makes of it.
    Capture(Box<dyn FnOnce(String) -> Result<String, RenderError>>),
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

/// Where a block sits in the document.
pub struct Context<'c> {
    /// The processor of the enclosing block, if any.
    pub parent: Option<&'c str>,
}

pub type Processor = Box<dyn Fn(&Tag, &Context) -> Result<Handling, RenderError>>;

enum Scope {
    Close(Cow<'static, str>),
    Capture(Box<dyn FnOnce(String) -> Result<String, RenderError>>),
}

#[derive(Default)]
pub struct Registry {
    processors: HashMap<String, Processor>,
}

impl Registry {
    /// A registry with no processors.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<F>(&mut self, name: &str, processor: F)
    where
        F: Fn(&Tag, &Context) -> Result<Handling, RenderError> + 'static,
    {
        self.processors.insert(name.to_string(), Box::new(processor));
    }

    /// Render a stream of events to `out`.
    pub fn render<'a, W: io::Write>(
        &self,
        events: impl IntoIterator<Item = Event<'a>>,
        out: &mut W,
    ) -> Result<(), RenderError> {
        let mut scopes: Vec<(Cow<'a, str>, Scope)> = Vec::new();
        let mut captures: Vec<String> = Vec::new();
        let mut skipping = 0usize;
        let mut balance = Balance::default();
        let mut emit = |captures: &mut Vec<String>, text: &str| match captures.last_mut() {
            Some(buffer) => {
                buffer.push_str(text);
                Ok(())
            }
            None => out.write_all(text.as_bytes()),
        };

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
                Event::Start(tag) => {
                    let Some(processor) = self.processors.get(tag.processor.as_ref()) else {
                        return error(&tag, "no processor registered with this name");
                    };
                    let context = Context {
                        parent: scopes.last().map(|(name, _)| name.as_ref()),
                    };
                    match processor(&tag, &context)? {
                        Handling::Wrap { open, close } => {
                            emit(&mut captures, &open)?;
                            scopes.push((tag.processor, Scope::Close(close)));
                        }
                        Handling::Capture(finish) => {
                            captures.push(String::new());
                            scopes.push((tag.processor, Scope::Capture(finish)));
                        }
                        Handling::Skip => skipping = 1,
                    }
                }
                Event::Text(text) => emit(&mut captures, &escape(&text))?,
                Event::End => match scopes.pop().ok_or(StreamError::UnmatchedEnd)?.1 {
                    Scope::Close(close) => emit(&mut captures, &close)?,
                    Scope::Capture(finish) => {
                        let body = captures.pop().unwrap_or_default();
                        emit(&mut captures, &finish(body)?)?;
                    }
                },
            }
        }
        Ok(balance.finish()?)
    }

    /// The default %Text module set, rendering to HTML.
    pub fn html() -> Self {
        let mut r = Registry::new();
        let wrap = |open: &'static str, close: &'static str| {
            move |_: &Tag, _: &Context| Ok(Handling::wrap(open, close))
        };

        r.register("Document", wrap("", ""));
        r.register("Paragraph", wrap("<p>", "</p>\n"));
        r.register("Quote", wrap("<blockquote>", "</blockquote>\n"));
        r.register("Comment", |_, _| Ok(Handling::Skip));
        r.register("escape", wrap("<span data-escaped>", "</span>"));
        r.register("Heading", |tag, _| match tag.params.as_slice() {
            [Param::Int(level @ 1..=6)] => {
                Ok(Handling::wrap(format!("<h{level}>"), format!("</h{level}>\n")))
            }
            _ => error(tag, "expected a single level parameter from 1 to 6"),
        });
        r.register("Style", |tag, _| {
            let kind = match tag.params.as_slice() {
                [Param::Symbol(kind)] => kind.as_ref(),
                _ => "",
            };
            Ok(match kind {
                "bold" => Handling::wrap("<strong>", "</strong>"),
                "italic" => Handling::wrap("<em>", "</em>"),
                "underline" => Handling::wrap("<u>", "</u>"),
                "strikethrough" => Handling::wrap("<s>", "</s>"),
                _ => return error(tag, "expected one of bold|italic|underline|strikethrough"),
            })
        });
        r.register("Literal", |tag, _| {
            Ok(Handling::wrap(format!("<code{}>", processor_attr(tag)), "</code>"))
        });
        r.register("LiteralBlock", |tag, _| {
            Ok(Handling::wrap(
                format!("<pre><code{}>", processor_attr(tag)),
                "</code></pre>\n",
            ))
        });
        r.register("Link", |tag, _| match tag.params.as_slice() {
            [Param::Str(url)] if is_safe_url(url) => {
                Ok(Handling::wrap(format!("<a href=\"{}\">", escape(url)), "</a>"))
            }
            [Param::Str(_)] => error(tag, "only http, https, mailto and relative URLs are allowed"),
            _ => error(tag, "expected a single URL string parameter"),
        });
        // Lists have a single representation: every item states its own marker.
        r.register("List", wrap("<ul class=\"list\">\n", "</ul>\n"));
        r.register("Item", |tag, context| {
            if context.parent != Some("List") {
                return error(tag, "an item must be directly inside a %List");
            }
            match tag.params.as_slice() {
                [Param::Str(marker)] => Ok(Handling::wrap(
                    format!("<li><span class=\"marker\">{})</span> ", escape(marker)),
                    "</li>\n",
                )),
                _ => error(tag, "expected a single marker string parameter"),
            }
        });
        r
    }
}

fn processor_attr(tag: &Tag) -> String {
    match tag.params.first() {
        Some(Param::Symbol(name)) | Some(Param::Str(name)) => {
            format!(" data-processor=\"{}\"", escape(name))
        }
        _ => String::new(),
    }
}

fn is_safe_url(url: &str) -> bool {
    match url.find([':', '/', '?', '#']) {
        Some(i) if url[i..].starts_with(':') => {
            matches!(url[..i].to_ascii_lowercase().as_str(), "http" | "https" | "mailto")
        }
        _ => true,
    }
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

/// Render events to an HTML fragment with the default processors.
pub fn render<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
    out: &mut W,
) -> Result<(), RenderError> {
    Registry::html().render(events, out)
}

/// Render events to an HTML fragment held in memory.
pub fn to_string<'a>(events: impl IntoIterator<Item = Event<'a>>) -> Result<String, RenderError> {
    let mut out = Vec::new();
    render(events, &mut out)?;
    Ok(String::from_utf8(out).expect("rendered HTML is UTF-8"))
}

/// Render events to a complete, minimally styled HTML page.
pub fn render_page<'a, W: io::Write>(
    events: impl IntoIterator<Item = Event<'a>>,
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
    render(events, out)?;
    out.write_all(b"</body>\n</html>\n")?;
    Ok(())
}
