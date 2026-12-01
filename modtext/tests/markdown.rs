//! Holds the MarkDown reader, writer and the HTML made from MarkDown to a reference:
//! `pulldown-cmark`'s own reading of the same source.
//!
//! It runs over the files in `tests/markdown`.  Set `MODTEXT_MARKDOWN_CORPUS` to a directory to
//! run it over every `.md` file beneath that as well, and pass `--nocapture` to see the counts.

use modtext::{
    format, html, ir, markdown, standard, Diagnostics, Event, Language, Module, Param, Processor,
};
use pulldown_cmark as md;
use std::path::{Path, PathBuf};

fn lang() -> &'static Language {
    Language::standard()
}

fn fixtures() -> Vec<(PathBuf, String)> {
    fn gather(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                gather(&path, out);
            } else if path.extension().is_some_and(|e| e == "md") {
                out.push(path);
            }
        }
    }
    let mut paths = Vec::new();
    gather(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/markdown"),
        &mut paths,
    );
    assert!(!paths.is_empty(), "the fixtures are missing");
    if let Ok(corpus) = std::env::var("MODTEXT_MARKDOWN_CORPUS") {
        gather(Path::new(&corpus), &mut paths);
    }
    paths.sort();
    let read = |path: PathBuf| std::fs::read_to_string(&path).ok().map(|text| (path, text));
    paths.into_iter().filter_map(read).collect()
}

/// What a document says, in terms which belong to neither MarkDown's parser nor ours.
#[derive(Debug, Clone, PartialEq)]
enum Said {
    Open(String),
    Close,
    Text(String),
    Leaf(String),
}

fn say_text(out: &mut Vec<Said>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Said::Text(previous)) => previous.push_str(text),
        _ => out.push(Said::Text(text.to_string())),
    }
}

/// What an HTML comment says, if that is all some HTML is.
fn comment(html: &str) -> Option<&str> {
    let inside = html.trim().strip_prefix("<!--")?.strip_suffix("-->")?;
    (!inside.contains("-->")).then(|| inside.trim())
}

fn options() -> md::Options {
    md::Options::ENABLE_STRIKETHROUGH
        | md::Options::ENABLE_TABLES
        | md::Options::ENABLE_FOOTNOTES
        | md::Options::ENABLE_TASKLISTS
}

/// What the reference parser says a MarkDown document says.
///
/// Only spelling is left out: whether a link was inline, by reference or in angle brackets,
/// whether code was fenced or indented, where in an item its checkbox was noted, and whether
/// the last line of a file, when it is a line of code or HTML, has a line ending.
fn reference(src: &str) -> Vec<Said> {
    let mut out = Vec::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut tables: Vec<(Vec<md::Alignment>, usize)> = Vec::new();
    let mut html: Option<String> = None;
    let mut in_code = false;
    let inline_html = |out: &mut Vec<Said>, text: &str| match comment(text) {
        Some(note) => out.push(Said::Leaf(format!("comment {note:?}"))),
        None => out.push(Said::Leaf(format!("html {text:?}"))),
    };
    for event in md::Parser::new_ext(src, options()) {
        match event {
            md::Event::Start(tag) => {
                let open = match tag {
                    md::Tag::Paragraph => "paragraph".to_string(),
                    md::Tag::Heading { level, .. } => format!("heading {}", level as usize),
                    md::Tag::BlockQuote(_) => "quote".to_string(),
                    md::Tag::CodeBlock(kind) => {
                        in_code = true;
                        match kind {
                            md::CodeBlockKind::Fenced(info) => format!("code {:?}", info.trim()),
                            md::CodeBlockKind::Indented => format!("code {:?}", ""),
                        }
                    }
                    md::Tag::HtmlBlock => {
                        html = Some(String::new());
                        continue;
                    }
                    md::Tag::List(first) => {
                        lists.push(first);
                        if first.is_some() {
                            "list ordered"
                        } else {
                            "list unordered"
                        }
                        .to_string()
                    }
                    md::Tag::Item => match lists.last_mut() {
                        Some(Some(number)) => {
                            *number += 1;
                            format!("item {}", *number - 1)
                        }
                        _ => "item".to_string(),
                    },
                    md::Tag::Emphasis => "italic".to_string(),
                    md::Tag::Strong => "bold".to_string(),
                    md::Tag::Strikethrough => "strikethrough".to_string(),
                    md::Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        ..
                    } => match link_type {
                        md::LinkType::Email => {
                            format!("link {:?} {:?}", format!("mailto:{dest_url}"), &*title)
                        }
                        _ => format!("link {:?} {:?}", &*dest_url, &*title),
                    },
                    md::Tag::Image {
                        dest_url, title, ..
                    } => format!("image {:?} {:?}", &*dest_url, &*title),
                    md::Tag::Table(alignments) => {
                        tables.push((alignments, 0));
                        "table".to_string()
                    }
                    md::Tag::TableHead | md::Tag::TableRow => {
                        if let Some((_, column)) = tables.last_mut() {
                            *column = 0;
                        }
                        if matches!(tag, md::Tag::TableHead) {
                            "row head"
                        } else {
                            "row"
                        }
                        .to_string()
                    }
                    md::Tag::TableCell => {
                        let mut alignment = md::Alignment::None;
                        if let Some((alignments, column)) = tables.last_mut() {
                            alignment = alignments
                                .get(*column)
                                .copied()
                                .unwrap_or(md::Alignment::None);
                            *column += 1;
                        }
                        format!("cell {}", format!("{alignment:?}").to_lowercase())
                    }
                    md::Tag::FootnoteDefinition(name) => format!("footnote {:?}", &*name),
                    other => format!("unsupported {other:?}"),
                };
                out.push(Said::Open(open));
            }
            md::Event::End(md::TagEnd::HtmlBlock) => {
                let mut text = html.take().unwrap_or_default();
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                match comment(&text) {
                    Some(note) => out.push(Said::Leaf(format!("comment {note:?}"))),
                    None => {
                        out.push(Said::Open("htmlblock".to_string()));
                        say_text(&mut out, &text);
                        out.push(Said::Close);
                    }
                }
            }
            md::Event::End(tag) => {
                match tag {
                    md::TagEnd::List(_) => drop(lists.pop()),
                    md::TagEnd::Table => drop(tables.pop()),
                    md::TagEnd::CodeBlock => {
                        if let Some(Said::Text(text)) = out.last_mut().filter(|_| in_code) {
                            if !text.ends_with('\n') {
                                text.push('\n');
                            }
                        }
                        in_code = false;
                    }
                    _ => {}
                }
                out.push(Said::Close);
            }
            md::Event::Text(text) | md::Event::Html(text) if html.is_some() => {
                html.as_mut().unwrap().push_str(&text)
            }
            md::Event::Text(text) => say_text(&mut out, &text),
            md::Event::Html(text) | md::Event::InlineHtml(text) => inline_html(&mut out, &text),
            md::Event::Code(text) => out.push(Said::Leaf(format!("code {:?}", &*text))),
            md::Event::SoftBreak => say_text(&mut out, "\n"),
            md::Event::HardBreak => out.push(Said::Leaf("break".to_string())),
            md::Event::Rule => out.push(Said::Leaf("rule".to_string())),
            md::Event::FootnoteReference(name) => {
                out.push(Said::Leaf(format!("footnoteref {:?}", &*name)))
            }
            md::Event::TaskListMarker(done) => {
                let item = out
                    .iter()
                    .rposition(|said| matches!(said, Said::Open(open) if open.starts_with("item")));
                let task = Said::Leaf(format!("task {}", if done { "done" } else { "todo" }));
                out.insert(item.map_or(out.len(), |i| i + 1), task);
            }
            other => out.push(Said::Leaf(format!("unsupported {other:?}"))),
        }
    }
    out
}

/// What a stream of our events says, in the same terms.
fn said<'a>(events: impl IntoIterator<Item = Event<'a>>) -> Vec<Said> {
    let mut out = Vec::new();
    // For each open block: whether it is a list and of what kind, and whether it is a leaf
    // whose text is being gathered.
    let mut open: Vec<(String, Option<(String, String)>)> = Vec::new();
    let mut depth = 0usize;
    for event in events {
        match event {
            Event::Start(tag) => {
                depth += 1;
                let symbol = |index: usize| match tag.params.get(index) {
                    Some(Param::Symbol(symbol)) => symbol.to_string(),
                    _ => String::new(),
                };
                let string = |index: usize| match tag.params.get(index) {
                    Some(Param::Str(text) | Param::Symbol(text)) => text.to_string(),
                    _ => String::new(),
                };
                let name = tag.processor.to_string();
                let mut leaf = None;
                let mut task = None;
                let said = match name.as_str() {
                    "Document" => None,
                    "Paragraph" => Some("paragraph".to_string()),
                    "Heading" => match tag.params.as_slice() {
                        [Param::Int(level)] => Some(format!("heading {level}")),
                        _ => Some("heading ?".to_string()),
                    },
                    "Quote" => Some("quote".to_string()),
                    "LiteralBlock" => Some(format!("code {:?}", string(0))),
                    "HtmlBlock" => Some("htmlblock".to_string()),
                    "List" => Some(format!("list {}", symbol(0))),
                    "Item" => {
                        if let Some(state) = tag.named_str("task") {
                            task = Some(format!("task {state}"));
                        }
                        let ordered = open
                            .last()
                            .is_some_and(|(parent, _)| parent == "list ordered");
                        Some(if ordered {
                            format!("item {}", string(0))
                        } else {
                            "item".to_string()
                        })
                    }
                    "Style" => Some(symbol(0)),
                    "Link" => Some(format!(
                        "link {:?} {:?}",
                        string(0),
                        tag.named_str("title").unwrap_or("")
                    )),
                    "Image" => Some(format!(
                        "image {:?} {:?}",
                        string(0),
                        tag.named_str("title").unwrap_or("")
                    )),
                    "Table" => Some("table".to_string()),
                    "Row" => Some(
                        if tag.params.is_empty() {
                            "row"
                        } else {
                            "row head"
                        }
                        .to_string(),
                    ),
                    "Cell" => Some(format!(
                        "cell {}",
                        if tag.params.is_empty() {
                            "none".to_string()
                        } else {
                            symbol(0)
                        }
                    )),
                    "Footnote" => Some(format!("footnote {:?}", string(0))),
                    "Literal" => {
                        leaf = Some(("code".to_string(), String::new()));
                        None
                    }
                    "Comment" | "Html" => {
                        leaf = Some((name.to_lowercase(), String::new()));
                        None
                    }
                    "Break" | "Rule" => {
                        out.push(Said::Leaf(name.to_lowercase()));
                        None
                    }
                    "FootnoteRef" => {
                        out.push(Said::Leaf(format!("footnoteref {:?}", string(0))));
                        None
                    }
                    other => Some(format!("unknown {other}")),
                };
                let kind = said.clone().unwrap_or_default();
                if let Some(said) = said {
                    out.push(Said::Open(said));
                }
                if let Some(task) = task {
                    out.push(Said::Leaf(task));
                }
                open.push((kind, leaf));
            }
            Event::Text(text) => match open.last_mut() {
                Some((_, Some((_, gathered)))) => gathered.push_str(&text),
                _ => say_text(&mut out, &text),
            },
            Event::End => {
                depth -= 1;
                match open.pop() {
                    Some((_, Some((kind, text)))) => {
                        let text = if kind == "comment" {
                            text.trim().to_string()
                        } else {
                            text
                        };
                        out.push(Said::Leaf(format!("{kind} {text:?}")));
                    }
                    Some((kind, None)) if !kind.is_empty() => out.push(Said::Close),
                    _ => {}
                }
            }
        }
    }
    assert_eq!(depth, 0);
    out
}

/// Where two accounts of a document first part ways.
fn difference(ours: &[Said], theirs: &[Said]) -> Option<String> {
    if ours == theirs {
        return None;
    }
    let at = ours.iter().zip(theirs).take_while(|(a, b)| a == b).count();
    let window =
        |said: &[Said]| format!("{:?}", &said[at.saturating_sub(3)..said.len().min(at + 4)]);
    Some(format!(
        "at {at}\nours: {}\nreference: {}",
        window(ours),
        window(theirs)
    ))
}

fn read<'a>(src: &'a str, diagnostics: &'a Diagnostics) -> impl Iterator<Item = Event<'a>> {
    lang().process(markdown::Source::new(src, lang()), diagnostics)
}

/// Run a check over every fixture, and fail with the files it failed for.
fn over_fixtures(what: &str, check: impl Fn(&str) -> Result<(), String>) {
    let files = fixtures();
    let mut failures = Vec::new();
    for (path, src) in &files {
        if let Err(why) = check(src) {
            failures.push(format!("{}: {why}", path.display()));
        }
    }
    println!(
        "{what}: {} of {} files",
        files.len() - failures.len(),
        files.len()
    );
    let shown: Vec<&str> = failures
        .iter()
        .take(5)
        .map(|f| &f[..f.len().min(1500)])
        .collect();
    assert!(
        failures.is_empty(),
        "{what} failed for {} files:\n{}",
        failures.len(),
        shown.join("\n\n")
    );
}

#[test]
fn what_is_read_is_what_markdown_says() {
    over_fixtures("read as the reference reads them", |src| {
        let diagnostics = Diagnostics::new();
        let ours = said(read(src, &diagnostics));
        if !diagnostics.is_empty() {
            return Err(format!("{:?}", diagnostics.take()));
        }
        difference(&ours, &reference(src)).map_or(Ok(()), Err)
    });
}

/// The text a reader of a page would see, with nothing to tell words apart by: tags, comments
/// and footnote numbering removed, entities read, and space ignored.
fn visible(html: &str) -> String {
    fn remove(text: &str, open: &str, close: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find(open) {
            out.push_str(&rest[..start]);
            rest = match rest[start..].find(close) {
                Some(end) => &rest[start + end + close.len()..],
                None => "",
            };
        }
        out.push_str(rest);
        out
    }
    let text = remove(html, "<!--", "-->");
    let text = remove(&text, "<sup", "</sup>");
    let text = remove(&text, "<", ">");
    let mut text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&");
    text.retain(|c| !c.is_whitespace());
    text
}

#[test]
fn html_made_from_markdown_shows_what_the_reference_html_shows() {
    over_fixtures("rendered with the text the reference renders", |src| {
        let diagnostics = Diagnostics::new();
        let ours = html::to_string(read(src, &diagnostics), lang()).map_err(|e| e.to_string())?;
        let mut theirs = String::new();
        md::html::push_html(&mut theirs, md::Parser::new_ext(src, options()));
        let (ours, theirs) = (visible(&ours), visible(&theirs));
        if ours == theirs {
            return Ok(());
        }
        let at = ours
            .chars()
            .zip(theirs.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let window = |text: &str| {
            text.chars()
                .skip(at.saturating_sub(40))
                .take(100)
                .collect::<String>()
        };
        Err(format!(
            "\nours:      {}\nreference: {}",
            window(&ours),
            window(&theirs)
        ))
    });
}

#[test]
fn markdown_which_is_written_still_says_the_same_thing() {
    over_fixtures("written as MarkDown which reads back the same", |src| {
        let diagnostics = Diagnostics::new();
        let before = said(read(src, &diagnostics));
        let (written, lost) =
            markdown::to_string(read(src, &diagnostics), lang()).map_err(|e| e.to_string())?;
        if !lost.is_empty() {
            return Err(format!(
                "nothing MarkDown says should be beyond MarkDown: {lost:?}"
            ));
        }
        if let Some(changed) = difference(&said(read(&written, &diagnostics)), &before) {
            return Err(format!("writing changed what it says, {changed}"));
        }
        // Writing what was written changes nothing more.
        let (again, _) =
            markdown::to_string(read(&written, &diagnostics), lang()).map_err(|e| e.to_string())?;
        if again != written {
            let line = again
                .lines()
                .zip(written.lines())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            return Err(format!("writing is not settled at line {}", line + 1));
        }
        Ok(())
    });
}

#[test]
fn markdown_which_is_written_as_text_still_says_the_same_thing() {
    over_fixtures("written as %Text which reads back the same", |src| {
        let diagnostics = Diagnostics::new();
        let stored = ir::build(read(src, &diagnostics)).map_err(|e| e.to_string())?;
        let text = format::to_string(read(src, &diagnostics), lang()).map_err(|e| e.to_string())?;
        let problems = Diagnostics::new();
        let read_back = ir::build(lang().parse(&text, &problems)).map_err(|e| e.to_string())?;
        if !problems.is_empty() {
            return Err(format!(
                "the %Text has problems: {:?}",
                problems.take().first()
            ));
        }
        if read_back != stored {
            let changed = difference(
                &said(lang().parse(&text, &problems)),
                &said(read(src, &diagnostics)),
            );
            return Err(format!(
                "the %Text says something else, {}",
                changed.unwrap_or_default()
            ));
        }
        Ok(())
    });
}

/// How often MarkDown comes back character for character.  Nothing is kept to make this so:
/// it happens when the author spelled things the way the writer does.
#[test]
fn how_much_markdown_comes_back_exactly() {
    let files = fixtures();
    let mut exact = 0;
    for (_, src) in &files {
        let diagnostics = Diagnostics::new();
        let (written, _) = markdown::to_string(read(src, &diagnostics), lang()).unwrap();
        exact += usize::from(written == *src);
    }
    println!(
        "written back character for character: {exact} of {} files",
        files.len()
    );
    // The plain fixture is written the way the writer writes.
    let plain = include_str!("markdown/plain.md");
    let diagnostics = Diagnostics::new();
    assert_eq!(
        markdown::to_string(read(plain, &diagnostics), lang())
            .unwrap()
            .0,
        plain
    );
}

fn text_to_markdown(src: &str) -> String {
    let diagnostics = Diagnostics::new();
    let (out, lost) = markdown::to_string(lang().parse(src, &diagnostics), lang()).unwrap();
    assert!(
        diagnostics.is_empty() && lost.is_empty(),
        "{:?} {lost:?}",
        diagnostics.take()
    );
    out
}

fn markdown_to_text(src: &str) -> String {
    let diagnostics = Diagnostics::new();
    let out = format::to_string(read(src, &diagnostics), lang()).unwrap();
    assert!(diagnostics.is_empty(), "{:?}", diagnostics.take());
    out
}

#[test]
fn markdown_becomes_ordinary_text_however_it_was_spelled() {
    // Nothing in the result knows it was MarkDown, or how the MarkDown was written.
    let spelled_one_way = "Title\n=====\n\nSome _emphasis_ and __strength__ [here][r] <!-- note -->.\n\n* a\n* b\n\n1) x\n2) y\n\nText.\n\n    code\n\n[r]: /target 'T'\n";
    let spelled_another = "# Title\n\nSome *emphasis* and **strength** [here](/target \"T\") <!--note-->.\n\n* a\n* b\n\n1. x\n2. y\n\nText.\n\n```\ncode\n```\n";
    let text = "# Title\n\nSome /emphasis/ and *strength* %Link[\"/target\", title=\"T\"]{here} %Comment{note}.\n\n*) a\n*) b\n\n1) x\n2) y\n\nText.\n\n```\ncode\n```\n";
    assert_eq!(markdown_to_text(spelled_one_way), text);
    assert_eq!(markdown_to_text(spelled_another), text);
    assert_eq!(
        text_to_markdown(text),
        spelled_another.replace("<!--note-->", "<!-- note -->")
    );
}

#[test]
fn text_is_written_as_markdown() {
    assert_eq!(
        text_to_markdown("# A /title/\n\nSome *bold*, /italic/, ~struck~ and _underlined_ `code`.\n\n; a note\n\n#) a\n#) b\n"),
        "# A *title*\n\nSome **bold**, *italic*, ~~struck~~ and <u>underlined</u> `code`.\n\n\
         <!-- a note -->\n\n1. a\n2. b\n"
    );
    // A marker MarkDown has no form for is kept as text; a bullet it does have is used.
    assert_eq!(
        text_to_markdown("\\_) underline\n\\~) strike\n"),
        "- \\_) underline\n- \\~) strike\n"
    );
    assert_eq!(text_to_markdown("+) a\n+) b\n"), "+ a\n+ b\n");
    // Two lists in a row are given different marks, or MarkDown would read them as one.
    assert_eq!(
        text_to_markdown("-) a\n\n-) b\n\n1) c\n\n1) d\n"),
        "- a\n\n* b\n\n1. c\n\n1) d\n"
    );
    // Characters which mean something in MarkDown but not in %Text are escaped.
    assert_eq!(
        text_to_markdown("1. not a list, [not a link], <b>, a_b _ and wow!%Link[\"/x\"]{y}\n\\# not a heading\n\n# C# ends in ##"),
        "1\\. not a list, \\[not a link\\], \\<b>, a_b \\_ and wow\\![y](/x)\n\\# not a heading\n\n# C# ends in \\#\\#\n"
    );
    assert_eq!(
        text_to_markdown("```\ncode with ``` in it\n```\n\n%Quote{said *she*}\n\n%Link[\"a b(c\"]{x} %Link[\"/a_(b)\", title=\"t \\\"q\\\"\"]{y}"),
        "````\ncode with ``` in it\n````\n\n> said **she**\n\n[x](<a b(c>) [y](/a_(b) \"t \\\"q\\\"\")\n"
    );
}

#[test]
fn tables_tasks_footnotes_images_and_html_are_written_as_markdown() {
    let src = "%Table{\n    %Row[head]{%Cell[left]{a}%Cell{b | c}}\n    %Row{%Cell[left]{1}%Cell{*2*}}\n}\n\n\
               %List{\n    %Item[\"-\", task=done]{yes}\n    %Item[\"-\", task=todo]{no}\n}\n\n\
               See%FootnoteRef[\"a\"]{} and %Image[\"i.png\", title=\"t\"]{a /cat/} %Html{<br>}.\n\n\
               %Footnote[\"a\"]{%Paragraph{First.}%Paragraph{Second.}}\n\n%HtmlBlock{<hr class=\"x\">\n}\n";
    let there = text_to_markdown(src);
    assert_eq!(
        there,
        "| a | b \\| c |\n| :--- | --- |\n| 1 | **2** |\n\n- [x] yes\n- [ ] no\n\n\
         See[^a] and ![a *cat*](i.png \"t\") <br>.\n\n[^a]: First.\n\n    Second.\n\n<hr class=\"x\">\n"
    );
    // And MarkDown written that way is read back as the same document.
    let diagnostics = Diagnostics::new();
    let read_back = ir::build(read(&there, &diagnostics)).unwrap();
    assert!(read_back == ir::build(lang().parse(src, &diagnostics)).unwrap());
}

#[test]
fn a_module_says_what_its_processors_are_to_markdown() {
    use modtext::markdown::Role;
    let extras = Module::new("extras")
        // Something MarkDown has no form for, with a way to write it all the same.
        .with(Processor::inline("Sup").markdown(Role::Wrap("<sup>", "</sup>")))
        // A second processor which is emphasis: written as emphasis, though MarkDown's own
        // emphasis is still read as the first to have said so.
        .with(Processor::inline("Stress").markdown(Role::Emphasis))
        // And one which says nothing, whose contents alone can be written.
        .with(Processor::inline("Mystery"));
    let language = Language::new(standard::modules().into_iter().chain([extras])).unwrap();
    let diagnostics = Diagnostics::new();
    let events = language.parse(
        "x %Sup{2}, %Stress{really}, %Mystery{what} and %escape{<i>raw</i>}",
        &diagnostics,
    );
    let (out, lost) = markdown::to_string(events, &language).unwrap();
    assert_eq!(out, "x <sup>2</sup>, *really*, what and <i>raw</i>\n");
    assert_eq!(lost, ["Mystery"]);

    // A language in which other processors are what MarkDown is made of reads MarkDown as
    // those processors.
    let mine = Module::new("mine")
        .with(
            Processor::block("Doc")
                .body(modtext::module::Body::Blocks)
                .sugar(modtext::module::Sugar::Document)
                .markdown(Role::Document),
        )
        .with(Processor::block("Para").markdown(Role::Paragraph))
        .with(Processor::inline("Loud").markdown(Role::Strong));
    let language = Language::new([mine]).unwrap();
    let read: Vec<String> = markdown::Source::new("some **text**\n", &language)
        .filter_map(|event| match event {
            Event::Start(tag) => Some(tag.processor.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(read, ["Doc", "Para", "Loud"]);
    // What it has no processor for is not dropped: the check pass says so.
    let diagnostics = Diagnostics::new();
    language
        .process(
            markdown::Source::new("# a heading\n", &language),
            &diagnostics,
        )
        .for_each(drop);
    assert_eq!(
        diagnostics.take()[0].message,
        "`%MarkDownHeading` is not a known processor"
    );
}

#[test]
fn problems_in_markdown_are_reported_where_they_are() {
    // Footnotes, tables and tasks are read; nothing here is a problem.
    let src = "| a |\n|---|\n| b |\n\n- [ ] task[^n]\n\n[^n]: note\n";
    let diagnostics = Diagnostics::new();
    read(src, &diagnostics).for_each(drop);
    assert!(diagnostics.is_empty(), "{:?}", diagnostics.take());
    assert_eq!(
        html::to_string(read("# Hi\n\n1. a\n2. b\n\n<b>raw</b> <!-- gone -->\n", &diagnostics), lang()).unwrap(),
        "<h1>Hi</h1>\n<ol>\n<li value=\"1\">a</li>\n<li value=\"2\">b</li>\n</ol>\n<p><b>raw</b> </p>\n"
    );
}
