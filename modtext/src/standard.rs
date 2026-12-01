//! The standard modules: the markup language described in README.mt.

use crate::event::{Param, Tag};
use crate::html::{escape, Context, Handling};
use crate::module::{Body, Module, ParamKind, Processor, Sugar};
use std::borrow::Cow;

/// Every standard module.  Add your own to these to extend the language.
pub fn modules() -> Vec<Module> {
    vec![document(), styles(), literals(), lists()]
}

fn wrap(
    open: &'static str,
    close: &'static str,
) -> impl Fn(&Tag, &Context) -> Result<Handling, String> + Send + Sync {
    move |_, _| Ok(Handling::wrap(open, close))
}

fn mismatch<T>() -> Result<T, String> {
    Err("was given parameters it does not take".to_string())
}

/// The shape of a document: paragraphs, headings, quotations, links and comments.
pub fn document() -> Module {
    Module::new("document")
        .with(
            Processor::block("Document")
                .body(Body::Blocks)
                .sugar(Sugar::Document)
                .html(wrap("", "")),
        )
        .with(
            Processor::block("Paragraph")
                .sugar(Sugar::Paragraph)
                .html(wrap("<p>", "</p>\n")),
        )
        .with(
            Processor::block("Heading")
                .params([ParamKind::Int { min: 1, max: 6 }])
                .sugar(Sugar::Prefix { symbol: '#', max: 6 })
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Int(level)] => {
                        Ok(Handling::wrap(format!("<h{level}>"), format!("</h{level}>\n")))
                    }
                    _ => mismatch(),
                }),
        )
        .with(Processor::block("Quote").html(wrap("<blockquote>", "</blockquote>\n")))
        .with(
            Processor::inline("Link")
                .params([ParamKind::Url])
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Str(url)] => {
                        Ok(Handling::wrap(format!("<a href=\"{}\">", escape(url)), "</a>"))
                    }
                    _ => mismatch(),
                }),
        )
        .with(
            Processor::block("Comment")
                .body(Body::Raw)
                .sugar(Sugar::Line { symbol: ';' })
                .html(|_, _| Ok(Handling::Skip)),
        )
}

/// Bold, italic, underline and strikethrough.
pub fn styles() -> Module {
    const KINDS: &[&str] = &["bold", "italic", "underline", "strikethrough"];
    let delimiter = |symbol, kind: &'static str| Sugar::Delimiter {
        symbol,
        params: vec![Param::Symbol(Cow::Borrowed(kind))],
    };
    Module::new("styles").with(
        Processor::inline("Style")
            .params([ParamKind::OneOf(KINDS)])
            .sugar(delimiter('*', "bold"))
            .sugar(delimiter('/', "italic"))
            .sugar(delimiter('_', "underline"))
            .sugar(delimiter('~', "strikethrough"))
            .html(|tag, _| match tag.params.as_slice() {
                [Param::Symbol(kind)] => Ok(match kind.as_ref() {
                    "bold" => Handling::wrap("<strong>", "</strong>"),
                    "italic" => Handling::wrap("<em>", "</em>"),
                    "underline" => Handling::wrap("<u>", "</u>"),
                    "strikethrough" => Handling::wrap("<s>", "</s>"),
                    _ => return mismatch(),
                }),
                _ => mismatch(),
            }),
    )
}

/// Text which is not markup.
pub fn literals() -> Module {
    fn processor_attr(tag: &Tag) -> String {
        match tag.params.first() {
            Some(Param::Symbol(name)) | Some(Param::Str(name)) => {
                format!(" data-processor=\"{}\"", escape(name))
            }
            _ => String::new(),
        }
    }
    Module::new("literals")
        .with(
            Processor::inline("Literal")
                .body(Body::Raw)
                .optional_params([ParamKind::Name])
                .sugar(Sugar::Verbatim { symbol: '`' })
                .html(|tag, _| {
                    Ok(Handling::wrap(format!("<code{}>", processor_attr(tag)), "</code>"))
                }),
        )
        .with(
            Processor::block("LiteralBlock")
                .body(Body::Raw)
                .optional_params([ParamKind::Name])
                .sugar(Sugar::Fence { fence: "```" })
                .html(|tag, _| {
                    let open = format!("<pre><code{}>", processor_attr(tag));
                    Ok(Handling::wrap(open, "</code></pre>\n"))
                }),
        )
        .with(
            Processor::inline("escape")
                .body(Body::Raw)
                .html(wrap("<span data-escaped>", "</span>")),
        )
}

/// Lists, in their single representation: every item states its own marker.
pub fn lists() -> Module {
    Module::new("lists")
        .with(
            Processor::block("List")
                .body(Body::Blocks)
                .sugar(Sugar::List { item: "Item" })
                .html(wrap("<ul class=\"list\">\n", "</ul>\n")),
        )
        .with(
            Processor::block("Item")
                .params([ParamKind::Str])
                .inside("List")
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Str(marker)] => Ok(Handling::wrap(
                        format!("<li><span class=\"marker\">{})</span> ", escape(marker)),
                        "</li>\n",
                    )),
                    _ => mismatch(),
                }),
        )
}
