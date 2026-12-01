use modtext::html::{self, Handling};
use modtext::module::{LanguageError, Sugar};
use modtext::{format, ir, longform, markdown, standard, Diagnostics, Doc, Event, Language};
use modtext::{Module, Param, Parser};
use modtext::{Processor, StreamError};
use std::borrow::Cow;

fn lang() -> &'static Language {
    Language::standard()
}

/// The problems reported, as `line:column: message`.
fn problems(src: &str, diagnostics: &Diagnostics) -> Vec<String> {
    let lines = modtext::diagnostics::Lines::new(src);
    let found = diagnostics.take();
    found
        .iter()
        .map(|d| match d.span {
            Some(span) => {
                let (line, column) = lines.line_and_column(span.start);
                format!("{line}:{column}: {}", d.message)
            }
            None => d.message.clone(),
        })
        .collect()
}

/// The problems in a document.
fn check(src: &str) -> Vec<String> {
    let diagnostics = Diagnostics::new();
    lang().parse(src, &diagnostics).for_each(drop);
    problems(src, &diagnostics)
}

/// Render a document, returning its HTML and its problems.
fn render(src: &str) -> (String, Vec<String>) {
    let diagnostics = Diagnostics::new();
    let out = html::to_string(lang().parse(src, &diagnostics), lang()).unwrap();
    (out, problems(src, &diagnostics))
}

/// Render a document which is expected to have no problems.
fn fragment(src: &str) -> String {
    let (out, problems) = render(src);
    assert!(problems.is_empty(), "{problems:?}");
    out
}

fn long(src: &str) -> String {
    longform::to_string(lang().parse(src, &Diagnostics::new()), lang()).unwrap()
}

fn compile(src: &str) -> Vec<u8> {
    ir::build(lang().parse(src, &Diagnostics::new())).unwrap()
}

/// Source, long form and IR must all describe the same document.
fn assert_round_trips(src: &str) {
    let compiled = compile(src);
    let expanded = long(src);
    assert_eq!(long(&expanded), expanded, "long form is not stable");
    assert!(compile(&expanded) == compiled, "long form changed the document");
    let diagnostics = Diagnostics::new();
    Parser::new(&expanded, lang(), &diagnostics).for_each(drop);
    assert!(diagnostics.is_empty(), "long form has problems: {:?}", problems(&expanded, &diagnostics));

    let written = format::to_string(lang().parse(src, &Diagnostics::new()), lang()).unwrap();
    assert!(compile(&written) == compiled, "shorthand changed the document:\n{written}");
    assert_eq!(
        format::to_string(lang().parse(&written, &Diagnostics::new()), lang()).unwrap(),
        written,
        "shorthand is not stable"
    );

    let doc = Doc::from_bytes(&compiled).unwrap();
    assert!(ir::build(doc.events()).unwrap() == compiled, "IR did not round trip");
    assert_eq!(longform::to_string(doc.events(), lang()).unwrap(), expanded);
}

#[test]
fn inline_styles() {
    assert_eq!(
        fragment("some *bold*, /italic/, _underlined_ and ~struck~ text"),
        "<p>some <strong>bold</strong>, <em>italic</em>, <u>underlined</u> and <s>struck</s> text</p>\n"
    );
}

#[test]
fn nested_styles_match_the_readme_long_form() {
    assert_eq!(
        long("*/bold and italicized text/*"),
        "%Paragraph{%Style[bold]{%Style[italic]{bold and italicized text}}}\n"
    );
    assert!(
        compile("*/bold and italicized text/*")
            == compile("%Style[bold]{%Style[italic]{bold and italicized text}}")
    );
}

#[test]
fn symbols_in_prose_are_left_alone() {
    assert_eq!(
        fragment("modular/extensible and/or snake_case_name, 2 * 3 * 4, (/formatting)"),
        "<p>modular/extensible and/or snake_case_name, 2 * 3 * 4, (/formatting)</p>\n"
    );
    assert_eq!(fragment("%Text is 100% text"), "<p>%Text is 100% text</p>\n");
}

#[test]
fn escapes() {
    assert_eq!(fragment(r"\*not bold\* and \\"), "<p>*not bold* and \\</p>\n");
    assert_eq!(fragment(r"\**bold*\*"), "<p>*<strong>bold</strong>*</p>\n");
    assert_eq!(fragment(r"\%Comment{shown}"), "<p>%Comment{shown}</p>\n");
}

#[test]
fn a_closer_pairs_with_the_nearest_opener_and_the_rest_is_text() {
    assert_eq!(
        fragment("*bold /both* italic/"),
        "<p><strong>bold /both</strong> italic/</p>\n"
    );
    assert_eq!(fragment("an *unclosed opener"), "<p>an *unclosed opener</p>\n");
    // A style cannot close outside the block it opened in.
    assert_eq!(
        fragment("say %Quote{an *unclosed} opener*"),
        "<p>say <blockquote>an *unclosed</blockquote>\n opener*</p>\n"
    );
}

#[test]
fn headings_comments_and_literals() {
    let src = "# Title\n; hidden\n\nText with `code <b>` and `[sh] ls`.\n\n```rust\nlet x = *y*;\n```\n";
    assert_eq!(
        fragment(src),
        "<h1>Title</h1>\n<p>Text with <code>code &lt;b&gt;</code> and <code data-processor=\"sh\">ls</code>.</p>\n\
         <pre><code data-processor=\"rust\">let x = *y*;</code></pre>\n"
    );
}

#[test]
fn lists() {
    // Markers which count up make an ordered list.
    assert_eq!(
        fragment("1) one\n2) two\nstill two\n"),
        "<ol>\n<li value=\"1\">one</li>\n<li value=\"2\">two\nstill two</li>\n</ol>\n"
    );
    assert_eq!(long("3) c\n4) d"), "%List[ordered]{\n    %Item[\"3\"]{c}\n    %Item[\"4\"]{d}\n}\n");
    // Any other markers are shown as written.
    assert_eq!(
        fragment("\\*) bold\n\\_) underline"),
        "<ul class=\"list\">\n<li><span class=\"marker\">*)</span> bold</li>\n\
         <li><span class=\"marker\">_)</span> underline</li>\n</ul>\n"
    );
    assert!(fragment("1) a\n3) c").starts_with("<ul class=\"list\">"));
    assert!(fragment("-) a\n-) b").contains("<span class=\"marker\">-)</span> a"));
    // A marker in the middle of a paragraph does not start a list.
    assert_eq!(fragment("there are\n2) things"), "<p>there are\n2) things</p>\n");
}

#[test]
fn a_list_can_have_its_numbers_generated() {
    let src = "#) first\n#) second, *still*\nsecond\n#) third";
    assert_eq!(
        long(src),
        "%List[ordered]{\n    %Item[\"1\"]{first}\n    \
         %Item[\"2\"]{second, %Style[bold]{still}\nsecond}\n    %Item[\"3\"]{third}\n}\n"
    );
    assert!(fragment(src).starts_with("<ol>\n<li value=\"1\">first</li>"));
    // Generated and written numbers may be mixed, as long as they agree.
    assert!(compile("1) a\n#) b") == compile("#) a\n2) b"));
    assert!(fragment("#) a\n7) b").contains("<span class=\"marker\">1)</span> a"));
    // The generated document is what is stored, and generating again changes nothing.
    assert_round_trips(src);
    // A list which says what it is, is believed.
    assert_eq!(
        long("%List[ordered]{%Item[\"#\"]{a}}"),
        "%List[ordered]{\n    %Item[\"#\"]{a}\n}\n"
    );
}

#[test]
fn a_processor_can_rewrite_its_blocks_without_seeing_formatted_output() {
    // Shouting changes the text and leaves the structure inside it alone.
    fn shout<'a>(block: Vec<Event<'a>>) -> Vec<Event<'a>> {
        let last = block.len() - 1;
        let inside = block.into_iter().enumerate().filter(|(i, _)| *i != 0 && *i != last);
        inside
            .map(|(_, event)| match event {
                Event::Text(text) => Event::Text(text.to_uppercase().into()),
                other => other,
            })
            .collect()
    }
    let extras = Module::new("extras").with(Processor::inline("Shout").rewrite(shout));
    let language = Language::new(standard::modules().into_iter().chain([extras])).unwrap();
    let diagnostics = Diagnostics::new();
    let src = "say %Shout{hello *there*, %Shout{you}}\n\n1) %Shout{one}\n2) two";
    let out = html::to_string(language.parse(src, &diagnostics), &language).unwrap();
    assert_eq!(
        out,
        "<p>say HELLO <strong>THERE</strong>, YOU</p>\n\
         <ol>\n<li value=\"1\">ONE</li>\n<li value=\"2\">two</li>\n</ol>\n"
    );
    assert!(diagnostics.is_empty());
}

#[test]
fn blocks_at_the_start_of_a_line_stand_alone() {
    assert_eq!(
        fragment("%Comment{\n  hidden\n\n  *still* hidden\n}\n\nshown"),
        "<p>shown</p>\n"
    );
    assert_eq!(
        fragment("%Quote{to *be*}\n\nsee %Link[\"https://example.com\"]{here}"),
        "<blockquote>to <strong>be</strong></blockquote>\n<p>see <a href=\"https://example.com\">here</a></p>\n"
    );
    // Text after the block's close begins a new paragraph.
    assert_eq!(
        fragment("%Quote{q} and *more*\nhere"),
        "<blockquote>q</blockquote>\n<p>and <strong>more</strong>\nhere</p>\n"
    );
    // An inline processor stays in its paragraph.
    assert_eq!(
        fragment("%Style[bold]{b} then"),
        "<p><strong>b</strong> then</p>\n"
    );
    assert_eq!(
        fragment("keep %escape{*this* {as is}} raw"),
        "<p>keep <span data-escaped>*this* {as is}</span> raw</p>\n"
    );
}

#[test]
fn unclosed_blocks_are_errors_and_never_leak_their_contents() {
    let (out, problems) = render("before\n\n%Comment{ secret\n\nmore secret\n");
    assert_eq!(out, "<p>before</p>\n");
    assert_eq!(problems, ["3:1: `%Comment{` is never closed"]);

    let (out, problems) = render("see %Comment{ secret\nstill secret\n\nshown");
    assert_eq!(out, "<p>see </p>\n<p>shown</p>\n");
    assert_eq!(problems, ["1:5: `%Comment{` is never closed"]);

    let (out, problems) = render("a *b %Quote{c* d");
    assert_eq!(out, "<p>a *b <blockquote>c* d</blockquote>\n</p>\n");
    assert_eq!(problems, ["1:6: `%Quote{` is never closed"]);

    let (out, problems) = render("text\n\n```\ncode");
    assert_eq!(out, "<p>text</p>\n<pre><code>code</code></pre>\n");
    assert_eq!(problems, ["3:1: this literal block is never closed"]);
}

#[test]
fn unreadable_parameters_are_errors() {
    let (out, problems) = render("a %Link[\"x\" oops]{y}");
    assert_eq!(out, "<p>a %Link[&quot;x&quot; oops]{y}</p>\n");
    assert_eq!(problems, ["1:3: the parameters of `%Link` cannot be read"]);

    // Reported once, though the line is first tried as a block standing alone.
    let (_, problems) = render("%Quote[1.2.3]{y}");
    assert_eq!(problems, ["1:1: the parameters of `%Quote` cannot be read"]);
}

#[test]
fn nesting_too_deeply_is_an_error() {
    let limit = modtext::parser::MAX_NESTING;
    let deep = format!("{}x{}", "%Quote{".repeat(limit + 2), "}".repeat(limit + 2));
    let (out, problems) = render(&deep);
    assert_eq!(out.matches("<blockquote>").count(), limit);
    assert_eq!(problems.len(), 2);
    assert!(problems[0].ends_with("`%Quote` is nested more than 128 deep"), "{problems:?}");
    assert_round_trips(&deep);
    assert_round_trips(&format!("{}x{}", "*a ".repeat(500), " a*".repeat(500)));
}

#[test]
fn parameters() {
    let src = "%Thing[sym, \"a \\\"string\\\"\", -3, 1.5]{x}";
    let diagnostics = Diagnostics::new();
    let params = Parser::new(src, lang(), &diagnostics)
        .find_map(|event| match event {
            Event::Start(tag) if tag.processor == "Thing" => Some(tag.params),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        params,
        vec![
            Param::Symbol("sym".into()),
            Param::Str("a \"string\"".into()),
            Param::Int(-3),
            Param::Float(1.5),
        ]
    );
    assert_eq!(long(src), format!("{src}\n"));
    assert_round_trips(src);
}

#[test]
fn misused_processors_are_reported_where_they_are_written() {
    assert_eq!(
        check("a %Style[wobbly]{x}"),
        ["1:3: `%Style` expects one of bold|italic|underline|strikethrough"]
    );
    assert_eq!(check("%Nope{x}"), ["1:1: `%Nope` is not a known processor"]);
    assert_eq!(
        check("\n%Heading[7]{x}"),
        ["2:1: `%Heading` expects a whole number from 1 to 6"]
    );
    assert_eq!(
        check("%Link[\"javascript:alert(1)\"]{x}"),
        ["1:1: `%Link` expects an address in a string, which may not be javascript, vbscript or data, optionally a string"]
    );
    assert_eq!(check("%Quote[loud]{x}"), ["1:1: `%Quote` expects no parameters"]);
    assert_eq!(
        check("%Item[\"1\"]{stray}"),
        ["1:1: `%Item` may only appear directly inside `%List`"]
    );
    assert_eq!(
        check("%List{stray}"),
        ["1:1: text is not allowed directly inside `%List`"]
    );
    assert_eq!(check("%Literal[sh]{ls} and %LiteralBlock{x}"), [] as [&str; 0]);
}

#[test]
fn a_stored_document_is_checked_too() {
    let compiled = compile("%Nope{x}");
    let doc = Doc::from_bytes(&compiled).unwrap();
    let diagnostics = Diagnostics::new();
    lang().process(doc.events(), &diagnostics).for_each(drop);
    assert_eq!(problems("", &diagnostics), ["`%Nope` is not a known processor"]);
    // Rendering what the language does not know is refused rather than guessed at.
    let err = html::to_string(doc.events(), lang()).unwrap_err();
    assert_eq!(err.to_string(), "%Nope is not a known processor");
}

#[test]
fn a_module_adds_processors_and_their_shorthand_to_the_language() {
    let extras = Module::new("extras")
        .with(
            Processor::inline("Sup")
                .sugar(Sugar::Delimiter { symbol: '^', params: vec![] })
                .html(|_, _| Ok(Handling::wrap("<sup>", "</sup>"))),
        )
        .with(Processor::block("Aside").html(|_, _| Ok(Handling::wrap("<aside>", "</aside>\n"))));
    let language = Language::new(standard::modules().into_iter().chain([extras])).unwrap();

    let src = "the 2 ^nd^ of *May*\n\n%Aside{a note}";
    let diagnostics = Diagnostics::new();
    let out = html::to_string(language.parse(src, &diagnostics), &language).unwrap();
    assert_eq!(out, "<p>the 2 <sup>nd</sup> of <strong>May</strong></p>\n<aside>a note</aside>\n");
    assert!(diagnostics.is_empty());
    assert_eq!(
        longform::to_string(language.parse(src, &diagnostics), &language).unwrap(),
        "%Paragraph{the 2 %Sup{nd} of %Style[bold]{May}}\n\n%Aside{a note}\n"
    );

    // The standard language has neither, and says so.
    assert_eq!(
        check(src),
        ["3:1: `%Aside` is not a known processor"],
        "and `^` is plain text"
    );
}

#[test]
fn shorthand_exists_only_if_a_module_provides_it() {
    let plain = Language::new([standard::document(), standard::literals()]).unwrap();
    let diagnostics = Diagnostics::new();
    let out = html::to_string(plain.parse("no *styles* here\n1) or lists", &diagnostics), &plain);
    assert_eq!(out.unwrap(), "<p>no *styles* here\n1) or lists</p>\n");
    assert!(diagnostics.is_empty());
}

#[test]
fn modules_which_disagree_cannot_form_a_language() {
    let clash = |processor| Language::new(standard::modules().into_iter().chain([Module::new("x").with(processor)])).err();
    let star = Sugar::Delimiter { symbol: '*', params: vec![] };
    assert_eq!(
        clash(Processor::inline("Strong").sugar(star)),
        Some(LanguageError::SugarConflict("the symbol `*`".into()))
    );
    assert_eq!(
        clash(Processor::inline("Style")),
        Some(LanguageError::DuplicateProcessor("Style".into()))
    );
    let percent = Sugar::Delimiter { symbol: '%', params: vec![] };
    assert_eq!(
        clash(Processor::inline("Percent").sugar(percent)),
        Some(LanguageError::InvalidSymbol('%'))
    );
    assert_eq!(Language::new([standard::styles()]).err(), Some(LanguageError::NoDocument));
}

#[test]
fn the_parser_is_lazy_borrows_its_text_and_records_where_blocks_are() {
    let src = "# One\n\nfirst *paragraph*\n\nsecond \\* paragraph\n\n```\ncode\n```\n";
    let diagnostics = Diagnostics::new();
    let mut parser = Parser::new(src, lang(), &diagnostics);
    assert!(matches!(parser.next(), Some(Event::Start(tag)) if tag.processor == "Document"));
    assert!(matches!(parser.next(), Some(Event::Start(tag)) if tag.processor == "Heading"));
    assert_eq!(parser.next(), Some(Event::Text("One".into())));

    let mut depth = 0i32;
    let mut written = Vec::new();
    for event in Parser::new(src, lang(), &diagnostics) {
        match event {
            Event::Start(tag) => {
                depth += 1;
                let span = tag.span.unwrap();
                written.push((tag.processor.to_string(), &src[span.start..span.end]));
            }
            Event::End => depth -= 1,
            Event::Text(text) => assert!(matches!(text, Cow::Borrowed(_)), "copied {text:?}"),
        }
        assert!(depth >= 0);
    }
    assert_eq!(depth, 0);
    assert_eq!(written[1], ("Heading".to_string(), "# One"));
    assert_eq!(written[2], ("Paragraph".to_string(), "first *paragraph*"));
    assert_eq!(written[3], ("Style".to_string(), "*paragraph*"));
}

#[test]
fn every_sink_rejects_malformed_streams_the_same_way() {
    let start = || Event::start("Document", vec![], modtext::Span::new(0, 0));
    let text = || Event::Text("stray".into());
    let cases = [
        (vec![text()], StreamError::OutsideRoot),
        (vec![Event::End], StreamError::UnmatchedEnd),
        (vec![start()], StreamError::Incomplete),
        (vec![], StreamError::Incomplete),
        (vec![start(), Event::End, start()], StreamError::OutsideRoot),
        (vec![start(), Event::End, text()], StreamError::OutsideRoot),
    ];
    for (events, expected) in cases {
        assert_eq!(ir::build(events.clone()), Err(expected), "{events:?}");
        assert_eq!(longform::to_string(events.clone(), lang()), Err(expected), "{events:?}");
        match html::to_string(events.clone(), lang()) {
            Err(html::RenderError::Stream(error)) => assert_eq!(error, expected, "{events:?}"),
            other => panic!("{events:?}: {other:?}"),
        }
    }
    assert!(Doc::from_bytes(b"definitely not a document").is_err());
}

#[test]
fn hostile_input_is_handled_in_bounded_stack_and_time() {
    let units = [
        "*a /b _c ~d ", "%Quote{ ", "%Quote{*", "%Comment{ { ", "a` ", "*a* ", "%Quote[", "\\",
        "%Quote[\"x", "%Quote{ x\n\n", "%Comment{ x\n\n", "%Comment{ { x\n\n", "1) *a\n",
        "%Quote{ %Comment{ ", "%Quote{x} ", "```\n",
    ];
    for unit in units {
        let src = unit.repeat(20_000);
        render(&src);
        assert_round_trips(&src);
    }
}

#[test]
fn round_trips() {
    for src in [
        "plain",
        "a *b /c/ d* e\nf",
        "tricky: \\*x\\* 100% {braces} `code` a_b_c /x y/ ~ * _",
        "# H\n\n1) a\n2) *b*\n\\*) c\n\n```\nraw {\\ }\n```\n\n; note\n\n%Quote{q}",
        "%Comment{\n  multi\n\n  line {nested} \\\\ \n}",
        "%Quote{q} trailing *text*\n\n%Quote{unclosed *and",
        "  indented\n    lines \u{1F631} and \u{e9}*\u{e9}*\n",
        "windows\r\nline *endings*\r\n\r\n# heading\r\n",
    ] {
        assert_round_trips(src);
    }
}

#[test]
fn the_project_documents_are_valid_and_round_trip() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    for name in ["README.mt", "DESIGN.mt"] {
        let src = std::fs::read_to_string(format!("{root}/{name}")).unwrap();
        assert!(fragment(&src).starts_with("<h1>"), "{name}");
        assert_round_trips(&src);
    }
}

/// MarkDown read as events in the standard language.
fn from_markdown<'a>(src: &'a str, diagnostics: &'a Diagnostics) -> impl Iterator<Item = Event<'a>> {
    lang().process(markdown::Source::new(src), diagnostics)
}

fn markdown_to_text(src: &str) -> String {
    let diagnostics = Diagnostics::new();
    let out = format::to_string(from_markdown(src, &diagnostics), lang()).unwrap();
    assert!(diagnostics.is_empty(), "{:?}", problems(src, &diagnostics));
    out
}

fn text_to_markdown(src: &str) -> String {
    let (out, lost) = markdown::to_string(lang().parse(src, &Diagnostics::new())).unwrap();
    assert!(lost.is_empty(), "{lost:?}");
    out
}

const MARKDOWN: &str = "\
# Title with *emphasis*

A paragraph with **bold**, *italic*, ~~struck~~, `code` and a
[link](https://example.com). snake_case stays.

> A quote
> over lines.
>
> Second paragraph.

1. first
2. second
   - nested a
   - nested b
3. third

- loose one

- loose two

```rust
fn main() { let x = *y; }
```

![alt text](img.png) and <b>html</b>\\
hard break.

---

<div>block html</div>
";

#[test]
fn markdown_is_written_as_text_with_shorthand_where_it_has_one() {
    assert_eq!(
        markdown_to_text("# A *title*\n\nSome **bold**, *italic* and ~~struck~~ `code`.\n\n3. c\n4. d\n\n- a\n- b\n"),
        "# A /title/\n\nSome *bold*, /italic/ and ~struck~ `code`.\n\n3) c\n4) d\n\n-) a\n-) b\n"
    );
    assert_eq!(
        markdown_to_text("See [the *site*](https://example.com) or ![a cat](cat.png).\n\n---\n\n> quoted\n"),
        "See %Link[\"https://example.com\"]{the /site/} or %Image[\"cat.png\", \"a cat\"]{}.\n\n\
         %Rule{}\n\n%Quote{%Paragraph{quoted}}\n"
    );
    // Characters which mean something in %Text but not in MarkDown are escaped.
    assert_eq!(
        markdown_to_text("100% {sure} /not italic/ and 50%Off{x}\n\n; not a comment\n"),
        "100% \\{sure\\} \\/not italic\\/ and 50%Off\\{x\\}\n\n\\; not a comment\n"
    );
}

#[test]
fn text_is_written_as_markdown() {
    assert_eq!(
        text_to_markdown("# A /title/\n\nSome *bold*, /italic/, ~struck~ and _underlined_ `code`.\n\n; a note\n\n#) a\n#) b\n"),
        "# A *title*\n\nSome **bold**, *italic*, ~~struck~~ and <u>underlined</u> `code`.\n\n\
         <!-- a note -->\n\n1. a\n2. b\n"
    );
    // Markers MarkDown has no form for are kept as text.
    assert_eq!(text_to_markdown("\\_) underline\n\\*) bold\n"), "- \\_) underline\n- \\*) bold\n");
    // A bullet MarkDown does have is used, for the whole list.
    assert_eq!(text_to_markdown("+) a\n+) b\n-) c\n"), "+ a\n+ b\n+ -) c\n");
    // Characters which mean something in MarkDown but not in %Text are escaped.
    assert_eq!(
        text_to_markdown("1. not a list, [not a link], <b> and %Literal{a ` b} a_b _\n\\# not a heading"),
        "1\\. not a list, \\[not a link\\], \\<b> and ``a ` b`` a_b \\_\n\\# not a heading\n"
    );
    assert_eq!(
        text_to_markdown("```\ncode with ``` in it\n```\n\n%Quote{said *she*}\n\n%Link[\"a b(c)\"]{x}"),
        "````\ncode with ``` in it\n````\n\n> said **she**\n\n[x](a%20b%28c%29)\n"
    );
}

#[test]
fn what_markdown_cannot_say_is_reported() {
    let extras = Module::new("extras").with(Processor::inline("Sup"));
    let language = Language::new(standard::modules().into_iter().chain([extras])).unwrap();
    let diagnostics = Diagnostics::new();
    let events = language.parse("x %Sup{2} and %escape{<i>raw</i>}", &diagnostics);
    let (out, lost) = markdown::to_string(events).unwrap();
    assert_eq!(out, "x 2 and <i>raw</i>\n");
    assert_eq!(lost, ["Sup"]);
}

#[test]
fn markdown_survives_a_trip_through_text() {
    let diagnostics = Diagnostics::new();
    let compiled = ir::build(from_markdown(MARKDOWN, &diagnostics)).unwrap();
    assert!(diagnostics.is_empty(), "{:?}", problems(MARKDOWN, &diagnostics));

    // MarkDown -> %Text reads back as the same document.
    let text = markdown_to_text(MARKDOWN);
    assert!(compile(&text) == compiled, "{text}");
    assert_eq!(check(&text), [] as [&str; 0]);

    // MarkDown -> %Text -> MarkDown is the MarkDown we started with.
    assert_eq!(text_to_markdown(&text), MARKDOWN);

    // And the long form and the stored form carry it just as well.
    let doc = Doc::from_bytes(&compiled).unwrap();
    let (from_stored, _) = markdown::to_string(doc.events()).unwrap();
    assert_eq!(from_stored, MARKDOWN);
    assert_eq!(text_to_markdown(&longform::to_string(doc.events(), lang()).unwrap()), MARKDOWN);
}

#[test]
fn text_survives_a_trip_through_markdown_where_markdown_can_say_it() {
    let src = "# One /two/\n\nSome *bold /and italic/* with ~strike~, `code`, 100% and a\n\
               %Link[\"https://example.com\"]{link}.\n\n1) a\n2) b *c*\n\n```sh\nls *\n```\n\n\
               %Quote{quoted}\n\n%Rule{}\n";
    let there = text_to_markdown(src);
    let back = markdown_to_text(&there);
    // A quotation comes back holding a paragraph, which is how MarkDown sees it.
    assert_eq!(back.replace("%Quote{%Paragraph{quoted}}", "%Quote{quoted}"), src);
    assert_eq!(text_to_markdown(&back), there);
}

#[test]
fn markdown_is_checked_like_any_other_source() {
    let src = "fine\n\n[x](javascript:alert(1))\n";
    let diagnostics = Diagnostics::new();
    from_markdown(src, &diagnostics).for_each(drop);
    assert_eq!(
        problems(src, &diagnostics),
        ["3:1: `%Link` expects an address in a string, which may not be javascript, vbscript or data, optionally a string"]
    );
    assert_eq!(
        html::to_string(from_markdown("# Hi\n\n1. a\n2. b\n", &diagnostics), lang()).unwrap(),
        "<h1>Hi</h1>\n<ol>\n<li value=\"1\">a</li>\n<li value=\"2\">b</li>\n</ol>\n"
    );
}

#[test]
fn the_project_documents_can_be_written_as_markdown_and_read_back() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    for name in ["README.mt", "DESIGN.mt"] {
        let src = std::fs::read_to_string(format!("{root}/{name}")).unwrap();
        let there = text_to_markdown(&src);
        // Reading it back and writing it again settles: nothing more is lost on later trips.
        assert_eq!(text_to_markdown(&markdown_to_text(&there)), there, "{name}");
    }
}

/// MarkDown written back out after being read, three ways: directly, through %Text with its
/// shorthand, and through the stored form.
fn markdown_round_trips(src: &str) -> [String; 3] {
    let diagnostics = Diagnostics::new();
    let direct = markdown::to_string(from_markdown(src, &diagnostics)).unwrap().0;
    assert!(diagnostics.is_empty(), "{:?}", problems(src, &diagnostics));
    let text = format::to_string(from_markdown(src, &diagnostics), lang()).unwrap();
    let through_text = markdown::to_string(lang().parse(&text, &diagnostics)).unwrap().0;
    assert!(diagnostics.is_empty(), "{:?}\n{text}", problems(&text, &diagnostics));
    let compiled = ir::build(from_markdown(src, &diagnostics)).unwrap();
    let doc = Doc::from_bytes(&compiled).unwrap();
    let through_stored = markdown::to_string(lang().process(doc.events(), &diagnostics)).unwrap().0;
    [direct, through_text, through_stored]
}

const SPELLINGS: &str = "Setext heading\n==============\n\n\n\nSome _emphasis_ and __strong__ text,   with   spaces\nand a [reference link][ref] and a [shortcut] and <https://auto.link>.  \nHard break above, &amp; an entity, a\\_b and 2 * 3.\n\n\
1) paren list\n2) second\n\n* star\n* bullets\n\n+ plus\n\n1. one\n1. one again\n\n~~~python\ntilde fence\n~~~\n\n    indented code\n\n\
| a | b |\n|:--|--:|\n| 1 | 2 \\| 3 |\n\n- [x] done\n- [ ] not done\n\nA note[^n] here.\n\n[^n]: The note,\n    over two lines.\n\n***\n\n\
[ref]: https://example.com/ref  'A title'\n[shortcut]: <https://example.com/short>\n\n<details>\n<summary>html</summary>\n</details>\n\ntrailing text without a final newline";

#[test]
fn markdown_comes_back_exactly_as_it_was_written() {
    for src in [
        SPELLINGS,
        MARKDOWN,
        "",
        "\n",
        "\n\n# leading blank lines\n\n\n",
        "windows\r\nline endings\r\n\r\n* and\r\n* a list\r\n",
        "tabs\tand trailing spaces   \n\n\tcode by tab\n",
        "> quote\nlazy continuation\n> - list in quote\n\n[only a definition]: /somewhere\n",
        // A name defined twice means the first definition, wherever it is used.
        "[a][x] one\n\n[x]: /one\n\n[b][x] two\n\n[x]: /two\n\n[c][x] three\n",
    ] {
        for (way, out) in ["directly", "through %Text", "through the stored form"].iter().zip(markdown_round_trips(src)) {
            assert_eq!(out, src, "{way}");
        }
    }
}

#[test]
fn everything_markdown_says_is_read() {
    let diagnostics = Diagnostics::new();
    let html = html::to_string(from_markdown(SPELLINGS, &diagnostics), lang()).unwrap();
    assert!(diagnostics.is_empty(), "{:?}", problems(SPELLINGS, &diagnostics));
    for expected in [
        "<h1>Setext heading</h1>",
        "<em>emphasis</em> and <strong>strong</strong>",
        "<a href=\"https://example.com/ref\" title=\"A title\">reference link</a>",
        "<a href=\"https://example.com/short\">shortcut</a>",
        "<a href=\"https://auto.link\">https://auto.link</a>.<br>",
        "&amp; an entity, a_b and 2 * 3.",
        "<ol>\n<li value=\"1\">paren list</li>",
        "<pre><code>indented code</code></pre>",
        "<pre><code data-processor=\"python\">tilde fence</code></pre>",
        "<table>\n<tr><th style=\"text-align: left\">a</th><th style=\"text-align: right\">b</th></tr>",
        "<tr><td style=\"text-align: left\">1</td><td style=\"text-align: right\">2 | 3</td></tr>\n</table>",
        "<li><input type=\"checkbox\" disabled checked> done</li>",
        "<li><input type=\"checkbox\" disabled> not done</li>",
        "A note<sup><a href=\"#fn-n\">n</a></sup> here.",
        "<aside class=\"footnote\" id=\"fn-n\"><sup>n</sup>\n<p>The note,\nover two lines.</p>",
        "<hr>",
    ] {
        assert!(html.contains(expected), "missing {expected}\n{html}");
    }
    // The bullet a list was written with is its marker.
    let text = markdown_to_text("* star\n\n+ plus\n\n- dash\n");
    assert_eq!(text, "*) star\n\n+) plus\n\n-) dash\n");
}

#[test]
fn what_markdown_says_can_be_written_without_its_source() {
    // The same things, written as %Text: nothing here records any MarkDown.
    let src = "%Table{\n    %Row[head]{%Cell[left]{a}%Cell{b | c}}\n    %Row{%Cell[left]{1}%Cell{*2*}}\n}\n\n\
               %List{\n    %Item[\"-\", done]{yes}\n    %Item[\"-\", todo]{no}\n}\n\n\
               See%FootnoteRef[\"a\"]{} and %Link[\"/x\", \"the \\\"title\\\"\"]{this} %Image[\"i.png\", \"\", \"t\"]{}.\n\n\
               %Footnote[\"a\"]{%Paragraph{First.}%Paragraph{Second.}}\n";
    assert_eq!(check(src), [] as [&str; 0]);
    let there = text_to_markdown(src);
    assert_eq!(
        there,
        "| a | b \\| c |\n| :--- | --- |\n| 1 | **2** |\n\n- [x] yes\n- [ ] no\n\n\
         See[^a] and [this](/x \"the \\\"title\\\"\") ![](i.png \"t\").\n\n[^a]: First.\n\n    Second.\n"
    );
    // And MarkDown written that way is read back as the same document.
    let diagnostics = Diagnostics::new();
    assert!(ir::build(from_markdown(&there, &diagnostics)).unwrap() == compile(src));
}

#[test]
fn recorded_markdown_is_only_used_while_it_still_says_the_same_thing() {
    let src = "Title\n=====\n\nSome _emphasis_ [here][r] and [there][r].\n\nUnchanged _too_ [also][r].\n\n[r]: /target\n";
    let text = markdown_to_text(src);
    assert!(text.contains("%MarkDown[\"Title\n=====\"]{\n    %Heading[1]{Title}\n}"), "{text}");
    assert_eq!(text_to_markdown(&text), src);

    // Edit the heading, and the paragraph beside which the definition was written.
    let edited = text.replace("%Heading[1]{Title}", "%Heading[1]{New title}").replace("/emphasis/", "/stress/");
    assert_ne!(edited, text);
    assert_eq!(
        text_to_markdown(&edited),
        // The edited blocks are written from what they now say; the untouched one is as it
        // was, and the definition it relies on is still there.
        "# New title\n\nSome *stress* [here](/target) and [there](/target).\n\nUnchanged _too_ [also][r].\n\n[r]: /target\n"
    );
}

#[test]
fn addresses_which_run_code_are_refused_and_others_are_kept() {
    assert_eq!(check("%Link[\"crate::module::Type\"]{a} %Link[\"ftp://x/y\"]{b} %Link[\"1.96.0\"]{c}"), [] as [&str; 0]);
    for address in ["javascript:alert(1)", " JaVa\tScript:alert(1)", "data:text/html,x", "vbscript:x"] {
        let src = format!("%Link[\"{address}\"]{{x}}");
        assert_eq!(check(&src).len(), 1, "{address}");
    }
}
