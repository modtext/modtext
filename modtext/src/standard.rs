//! The standard modules: the markup language described in README.mt.

use crate::event::{Event, Param, Tag};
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

/// The shape of a document: paragraphs, headings, quotations, rules, line breaks, links,
/// images and comments.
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
        .with(Processor::block("Rule").html(wrap("<hr>\n", "")))
        .with(Processor::inline("Break").html(wrap("<br>\n", "")))
        .with(
            Processor::inline("Image")
                .params([ParamKind::Url])
                .optional_params([ParamKind::Str])
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Str(address)] => {
                        Ok(Handling::wrap(format!("<img src=\"{}\" alt=\"\">", escape(address)), ""))
                    }
                    [Param::Str(address), Param::Str(description)] => Ok(Handling::wrap(
                        format!("<img src=\"{}\" alt=\"{}\">", escape(address), escape(description)),
                        "",
                    )),
                    _ => mismatch(),
                }),
        )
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

/// The marker which asks for an item's number to be generated.
pub const NUMBER_MARKER: &str = "#";

/// The symbol generator for lists.  Every `#` marker is replaced by the item's position, and a
/// list whose markers then count up one at a time is marked as ordered.  A list which already
/// says what it is, is left alone.
fn generate_markers<'a>(mut block: Vec<Event<'a>>) -> Vec<Event<'a>> {
    if !matches!(block.first(), Some(Event::Start(list)) if list.params.is_empty()) {
        return block;
    }
    let mut depth = 0usize;
    let mut numbers = Vec::new();
    let mut counting = true;
    for event in &mut block {
        match event {
            Event::Start(item) => {
                depth += 1;
                if depth != 2 {
                    continue;
                }
                let position = numbers.len() as i64 + 1;
                if let [Param::Str(marker)] = item.params.as_mut_slice() {
                    if marker == NUMBER_MARKER {
                        *marker = Cow::Owned(position.to_string());
                    }
                    let number = marker.parse::<i64>().ok();
                    counting &= number.is_some_and(|n| numbers.last().is_none_or(|l| n == l + 1));
                    numbers.push(number.unwrap_or(0));
                } else {
                    counting = false;
                }
            }
            Event::End => depth -= 1,
            Event::Text(_) => {}
        }
    }
    if counting && !numbers.is_empty() {
        if let Some(Event::Start(list)) = block.first_mut() {
            list.params.push(Param::Symbol(Cow::Borrowed("ordered")));
        }
    }
    block
}

/// Lists, in their single representation: every item states its own marker.
pub fn lists() -> Module {
    fn ordered(tag: &Tag) -> bool {
        matches!(tag.params.as_slice(), [Param::Symbol(kind)] if kind == "ordered")
    }
    Module::new("lists")
        .with(
            Processor::block("List")
                .body(Body::Blocks)
                .optional_params([ParamKind::OneOf(&["ordered"])])
                .sugar(Sugar::List { item: "Item" })
                .rewrite(generate_markers)
                .html(|tag, _| {
                    Ok(if ordered(tag) {
                        Handling::wrap("<ol>\n", "</ol>\n")
                    } else {
                        Handling::wrap("<ul class=\"list\">\n", "</ul>\n")
                    })
                }),
        )
        .with(
            Processor::block("Item")
                .params([ParamKind::Str])
                .inside("List")
                .html(|tag, context| {
                    let [Param::Str(marker)] = tag.params.as_slice() else {
                        return mismatch();
                    };
                    // An ordered list numbers its own items; otherwise the marker is shown.
                    let number = marker.parse::<i64>().ok().filter(|_| context.parent.is_some_and(ordered));
                    let open = match number {
                        Some(number) => format!("<li value=\"{number}\">"),
                        None => format!("<li><span class=\"marker\">{})</span> ", escape(marker)),
                    };
                    Ok(Handling::wrap(open, "</li>\n"))
                }),
        )
}
