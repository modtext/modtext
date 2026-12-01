//! The standard modules: the markup language described in README.mt and REFERENCE.mt.

use crate::event::{Event, Param, Tag};
use crate::html::{escape, Context, Handling};
use crate::markdown::Role;
use crate::module::{Body, Capture, Language, Level, Module, ParamKind, Part, Processor, Sugar};
use crate::rewrite::Pass;
use std::borrow::Cow;
use std::collections::HashMap;

/// Every standard module.  Add your own to these to extend the language.
pub fn modules() -> Vec<Module> {
    vec![
        document(),
        styles(),
        literals(),
        lists(),
        tables(),
        footnotes(),
        html(),
    ]
}

fn wrap(
    open: &'static str,
    close: &'static str,
) -> impl Fn(&Tag, &Context) -> Result<Handling, String> + Send + Sync {
    move |_, _| Ok(Handling::wrap(open, close))
}

/// Whether an address may be written into a page as something the reader's browser will follow
/// or load.  A document may hold any address; this is about what HTML is made from it.  Only
/// addresses known to be harmless pass: anything else could run code in the reader's browser,
/// or hand the address to whatever program on their machine claims it.
fn may_follow(address: &str, image: bool) -> bool {
    // Browsers ignore these characters wherever they appear in a scheme.
    let cleaned: String = address
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let cleaned = cleaned.trim_start_matches(|c: char| c.is_ascii_control() || c == ' ');
    let scheme_end = cleaned.find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)));
    match scheme_end {
        // A relative address has no scheme.
        Some(end) if cleaned[end..].starts_with(':') && end > 0 => {
            let scheme = cleaned[..end].to_ascii_lowercase();
            match scheme.as_str() {
                "http" | "https" => true,
                "mailto" => !image,
                "data" => {
                    image
                        && cleaned[end + 1..]
                            .to_ascii_lowercase()
                            .starts_with("image/")
                }
                _ => false,
            }
        }
        _ => true,
    }
}

/// What is written in place of a link or image whose address may not be followed: its contents,
/// with the address there to be read.
fn unfollowed(address: &str) -> Handling {
    Handling::wrap(
        format!("<span class=\"unfollowed\" title=\"{}\">", escape(address)),
        "</span>",
    )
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
                .markdown(Role::Document)
                .sugar(Sugar::Document)
                .html(wrap("", "")),
        )
        .with(
            Processor::block("Paragraph")
                .markdown(Role::Paragraph)
                .sugar(Sugar::Paragraph)
                .html(wrap("<p>", "</p>\n")),
        )
        .with(
            Processor::block("Heading")
                .markdown(Role::Heading)
                .params([ParamKind::Int { min: 1, max: 6 }])
                .sugar(Sugar::line([
                    Part::Count {
                        symbol: '#',
                        max: 6,
                    },
                    Part::Lit(" "),
                    Part::Body,
                ]))
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Int(level)] => Ok(Handling::wrap(
                        format!("<h{level}>"),
                        format!("</h{level}>\n"),
                    )),
                    _ => mismatch(),
                }),
        )
        .with(
            Processor::block("Quote")
                .markdown(Role::Quote)
                .html(wrap("<blockquote>", "</blockquote>\n")),
        )
        .with(
            Processor::block("Rule")
                .markdown(Role::Rule)
                .html(wrap("<hr>\n", "")),
        )
        .with(
            Processor::inline("Break")
                .markdown(Role::Break)
                .html(wrap("<br>\n", "")),
        )
        .with(
            // The body describes the image, for when it cannot be seen.
            Processor::inline("Image")
                .markdown(Role::Image)
                .params([ParamKind::Str])
                .named_param("title", ParamKind::Str)
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Str(address)] if !may_follow(address, true) => Ok(unfollowed(address)),
                    [Param::Str(address)] => {
                        let title = tag
                            .named_str("title")
                            .map(|title| format!(" title=\"{}\"", escape(title)));
                        let open = format!(
                            "<img src=\"{}\"{} alt=\"",
                            escape(address),
                            title.unwrap_or_default()
                        );
                        Ok(Handling::TextOnly {
                            open: open.into(),
                            close: "\">".into(),
                        })
                    }
                    _ => mismatch(),
                }),
        )
        .with(
            Processor::inline("Link")
                .markdown(Role::Link)
                .params([ParamKind::Str])
                .named_param("title", ParamKind::Str)
                .html(|tag, _| match tag.params.as_slice() {
                    [Param::Str(url)] if !may_follow(url, false) => Ok(unfollowed(url)),
                    [Param::Str(url)] => {
                        let title = tag
                            .named_str("title")
                            .map(|title| format!(" title=\"{}\"", escape(title)));
                        let open =
                            format!("<a href=\"{}\"{}>", escape(url), title.unwrap_or_default());
                        Ok(Handling::wrap(open, "</a>"))
                    }
                    _ => mismatch(),
                }),
        )
        .with(
            Processor::block("Comment")
                .markdown(Role::Comment)
                .body(Body::Raw)
                .sugar(Sugar::line([Part::Lit(";"), Part::Body]))
                .html(|_, _| Ok(Handling::Skip)),
        )
}

/// Bold, italic, underline and strikethrough.
pub fn styles() -> Module {
    const KINDS: &[&str] = &["bold", "italic", "underline", "strikethrough"];
    let delimiter =
        |symbol, kind: &'static str| Sugar::delimiter(symbol, [Param::Symbol(Cow::Borrowed(kind))]);
    Module::new("styles").with(
        Processor::inline("Style")
            .params([ParamKind::OneOf(KINDS)])
            .markdown_with([Param::Symbol(Cow::Borrowed("bold"))], Role::Strong)
            .markdown_with([Param::Symbol(Cow::Borrowed("italic"))], Role::Emphasis)
            .markdown_with(
                [Param::Symbol(Cow::Borrowed("strikethrough"))],
                Role::Strikethrough,
            )
            .markdown_with(
                [Param::Symbol(Cow::Borrowed("underline"))],
                Role::Wrap("<u>", "</u>"),
            )
            .sugar(delimiter("*", "bold"))
            .sugar(delimiter("/", "italic"))
            .sugar(delimiter("_", "underline"))
            .sugar(delimiter("~", "strikethrough"))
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

/// Hand the text of a literal to the processor it names, if that processor takes literals: the
/// literal becomes a block of that processor with the text as its body.  A name which is not
/// such a processor is only a name, as a language is on a listing of code.
fn hand_over<'a>(mut block: Vec<Event<'a>>, language: &Language) -> Vec<Event<'a>> {
    let Some(Event::Start(literal)) = block.first() else {
        return block;
    };
    let [Param::Symbol(name)] = literal.params.as_slice() else {
        return block;
    };
    let Some(target) = language
        .get(name)
        .filter(|processor| processor.is_given_literals())
    else {
        return block;
    };
    let span = literal.span;
    let stands_alone = language.level(&literal.processor) == Level::Block;
    block[0] = Event::Start(Tag {
        processor: Cow::Owned(target.name().to_string()),
        params: Vec::new(),
        named: Vec::new(),
        span,
    });
    // A block of text standing on its own is a paragraph.
    if let Some(paragraph) = language
        .paragraph()
        .filter(|_| stands_alone && target.level() == Level::Inline)
    {
        block.insert(
            0,
            Event::Start(Tag {
                processor: Cow::Owned(paragraph.to_string()),
                params: Vec::new(),
                named: Vec::new(),
                span,
            }),
        );
        block.push(Event::End);
    }
    block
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
                .markdown(Role::Code)
                .body(Body::Raw)
                .optional_params([ParamKind::Name])
                .rewrite(hand_over)
                .sugar(Sugar::text([Part::Lit("`"), Part::Body, Part::Lit("`")]))
                .sugar(Sugar::text([
                    Part::Lit("`["),
                    Part::Param(Capture::Symbol),
                    Part::Lit("] "),
                    Part::Body,
                    Part::Lit("`"),
                ]))
                .html(|tag, _| {
                    Ok(Handling::wrap(
                        format!("<code{}>", processor_attr(tag)),
                        "</code>",
                    ))
                }),
        )
        .with(
            Processor::block("LiteralBlock")
                .markdown(Role::CodeBlock)
                .body(Body::Raw)
                .optional_params([ParamKind::Name])
                .rewrite(hand_over)
                .sugar(Sugar::Fence {
                    symbol: '`',
                    min: 3,
                })
                .html(|tag, _| {
                    let open = format!("<pre><code{}>", processor_attr(tag));
                    Ok(Handling::wrap(open, "</code></pre>\n"))
                }),
        )
        .with(
            Processor::inline("escape")
                .markdown(Role::Verbatim)
                .body(Body::Raw)
                .takes_literals()
                .html(wrap("<span data-escaped>", "</span>")),
        )
}

/// The marker which asks for an item's number to be generated.
pub const NUMBER_MARKER: &str = "#";

/// The symbol generator for lists.  Every `#` marker is replaced by the item's position.  A
/// list whose markers then count up one at a time is marked as ordered, and one whose markers
/// are all the same symbol as unordered.  A list which already says what it is, is left alone.
fn generate_markers<'a>(mut block: Vec<Event<'a>>, _: &Language) -> Vec<Event<'a>> {
    if !matches!(block.first(), Some(Event::Start(list)) if list.params.is_empty()) {
        return block;
    }
    let mut depth = 0usize;
    let mut numbers = Vec::new();
    let mut counting = true;
    // The marker every item has had so far, while they have all had the same one.
    let mut bullet: Option<Option<String>> = None;
    for event in &mut block {
        match event {
            Event::Start(item) => {
                depth += 1;
                if depth != 2 {
                    continue;
                }
                let position = numbers.len() as i64 + 1;
                if let Some(Param::Str(marker)) = item.params.first_mut() {
                    if marker == NUMBER_MARKER {
                        *marker = Cow::Owned(position.to_string());
                    }
                    let same = bullet.get_or_insert_with(|| Some(marker.to_string()));
                    if same.as_deref() != Some(marker.as_ref()) {
                        *same = None;
                    }
                    let number = marker.parse::<i64>().ok();
                    counting &= number.is_some_and(|n| numbers.last().is_none_or(|l| n == l + 1));
                    numbers.push(number.unwrap_or(0));
                } else {
                    counting = false;
                    bullet = Some(None);
                }
            }
            Event::End => depth -= 1,
            Event::Text(_) => {}
        }
    }
    let symbols =
        |marker: &String| !marker.is_empty() && marker.chars().all(|c| !c.is_alphanumeric());
    let kind = if counting && !numbers.is_empty() {
        Some("ordered")
    } else if bullet.flatten().as_ref().is_some_and(symbols) {
        Some("unordered")
    } else {
        None
    };
    if let (Some(kind), Some(Event::Start(list))) = (kind, block.first_mut()) {
        list.params.push(Param::Symbol(Cow::Borrowed(kind)));
    }
    block
}

/// Lists, in their single representation: every item states its own marker.
pub fn lists() -> Module {
    fn kind<'t>(tag: &'t Tag) -> &'t str {
        match tag.params.as_slice() {
            [Param::Symbol(kind)] => kind,
            _ => "",
        }
    }
    Module::new("lists")
        .with(
            Processor::block("List")
                .markdown(Role::List)
                .body(Body::Blocks)
                .optional_params([ParamKind::OneOf(&["ordered", "unordered"])])
                .sugar(Sugar::List { item: "Item" })
                .rewrite(generate_markers)
                .html(|tag, _| {
                    Ok(match kind(tag) {
                        "ordered" => Handling::wrap("<ol>\n", "</ol>\n"),
                        "unordered" => Handling::wrap("<ul>\n", "</ul>\n"),
                        _ => Handling::wrap("<ul class=\"list\">\n", "</ul>\n"),
                    })
                }),
        )
        .with(
            Processor::block("Item")
                .markdown(Role::Item)
                .params([ParamKind::Str])
                .named_param("task", ParamKind::OneOf(&["done", "todo"]))
                .inside("List")
                .html(|tag, context| {
                    let Some(Param::Str(marker)) = tag.params.first() else {
                        return mismatch();
                    };
                    // An item which is a task shows whether it is done instead of its marker.
                    if let Some(task) = tag.named_str("task") {
                        let checked = if task == "done" { " checked" } else { "" };
                        let open = format!("<li><input type=\"checkbox\" disabled{checked}> ");
                        return Ok(Handling::wrap(open, "</li>\n"));
                    }
                    // An ordered list numbers its own items and an unordered one has bullets;
                    // otherwise the marker is shown.
                    let list = context.parent.map_or("", kind);
                    let open = match (list, marker.parse::<i64>()) {
                        ("ordered", Ok(number)) => format!("<li value=\"{number}\">"),
                        ("unordered", _) => "<li>".to_string(),
                        _ => format!("<li><span class=\"marker\">{})</span> ", escape(marker)),
                    };
                    Ok(Handling::wrap(open, "</li>\n"))
                }),
        )
}

/// Tables: rows of cells, the first of which may be a heading row.
pub fn tables() -> Module {
    Module::new("tables")
        .with(
            Processor::block("Table")
                .markdown(Role::Table)
                .body(Body::Blocks)
                .html(wrap("<table>\n", "</table>\n")),
        )
        .with(
            Processor::block("Row")
                .markdown(Role::Row)
                .body(Body::Blocks)
                .optional_params([ParamKind::OneOf(&["head"])])
                .inside("Table")
                .html(wrap("<tr>", "</tr>\n")),
        )
        .with(
            Processor::block("Cell")
                .markdown(Role::Cell)
                .optional_params([ParamKind::OneOf(&["left", "center", "right"])])
                .inside("Row")
                .html(|tag, context| {
                    let head = context.parent.is_some_and(|row| !row.params.is_empty());
                    let name = if head { "th" } else { "td" };
                    let align = match tag.params.as_slice() {
                        [Param::Symbol(align)] => format!(" style=\"text-align: {align}\""),
                        _ => String::new(),
                    };
                    Ok(Handling::wrap(
                        format!("<{name}{align}>"),
                        format!("</{name}>"),
                    ))
                }),
        )
}

/// Numbers footnotes in the order they are first met, whether that is where one is referred
/// to or where it is written.  The number is added after the name; a footnote which already
/// has one keeps it.
#[derive(Default)]
struct NumberFootnotes {
    numbers: HashMap<String, i64>,
}

impl Pass for NumberFootnotes {
    fn event<'a>(&mut self, mut event: Event<'a>, out: &mut Vec<Event<'a>>) {
        if let Event::Start(tag) = &mut event {
            if matches!(tag.processor.as_ref(), FOOTNOTE | FOOTNOTE_REF) {
                let next = self.numbers.len() as i64 + 1;
                if let [Param::Str(name)] = tag.params.as_slice() {
                    match tag.named("number") {
                        Some(Param::Int(number)) => {
                            self.numbers.entry(name.to_string()).or_insert(*number);
                        }
                        _ => {
                            let number = *self.numbers.entry(name.to_string()).or_insert(next);
                            tag.named
                                .push((Cow::Borrowed("number"), Param::Int(number)));
                        }
                    }
                }
            }
        }
        out.push(event);
    }
}

const FOOTNOTE: &str = "Footnote";
const FOOTNOTE_REF: &str = "FootnoteRef";

/// Footnotes: a reference within text, and the note it refers to by name.  Each is given a
/// number, which is what the reader sees.
pub fn footnotes() -> Module {
    // The name, for the address; and what is shown, which is the number when there is one.
    fn parts(tag: &Tag) -> Result<(String, String), String> {
        match (tag.params.as_slice(), tag.named("number")) {
            ([Param::Str(name)], Some(Param::Int(number))) => {
                Ok((escape(name).into_owned(), number.to_string()))
            }
            ([Param::Str(name)], _) => Ok((escape(name).into_owned(), escape(name).into_owned())),
            _ => mismatch(),
        }
    }
    let number = ParamKind::Int {
        min: 1,
        max: i64::MAX,
    };
    Module::new("footnotes")
        .with(
            Processor::inline(FOOTNOTE_REF)
                .markdown(Role::FootnoteRef)
                .params([ParamKind::Str])
                .named_param("number", number.clone())
                .html(|tag, _| {
                    let (name, shown) = parts(tag)?;
                    Ok(Handling::wrap(
                        format!("<sup><a href=\"#fn-{name}\">{shown}</a></sup>"),
                        "",
                    ))
                }),
        )
        .with(
            Processor::block(FOOTNOTE)
                .markdown(Role::Footnote)
                .body(Body::Blocks)
                .params([ParamKind::Str])
                .named_param("number", number)
                .html(|tag, _| {
                    let (name, shown) = parts(tag)?;
                    let open =
                        format!("<aside class=\"footnote\" id=\"fn-{name}\"><sup>{shown}</sup>\n");
                    Ok(Handling::wrap(open, "</aside>\n"))
                }),
        )
        .pass(NumberFootnotes::default)
}

/// HTML which is part of the document as it stands: wherever HTML is what is being written, it
/// is written as it is, and it is not shown to the reader as text.  For text to be passed
/// through to some later stage untouched and marked as such, there is `escape`.
pub fn html() -> Module {
    // When HTML is not to be written as HTML, it is shown as the text it is.
    let raw = |shown_open: &'static str, shown_close: &'static str| {
        move |_: &Tag, context: &Context| {
            Ok(if context.options.raw_html {
                Handling::Raw {
                    open: "".into(),
                    close: "".into(),
                }
            } else {
                Handling::wrap(shown_open, shown_close)
            })
        }
    };
    Module::new("html")
        .with(
            Processor::inline("Html")
                .body(Body::Raw)
                .markdown(Role::Html)
                .html(raw("", "")),
        )
        .with(
            Processor::block("HtmlBlock")
                .body(Body::Raw)
                .markdown(Role::HtmlBlock)
                .html(raw("<pre>", "</pre>\n")),
        )
}
