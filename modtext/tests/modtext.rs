use modtext::html::{self, Handling};
use modtext::{ir, longform, Diagnostics, Doc, Event, Param, Parser, StreamError};
use std::borrow::Cow;

/// The problems in a document, as `line:column: message`.
fn problems(src: &str, diagnostics: &Diagnostics) -> Vec<String> {
    let lines = modtext::diagnostics::Lines::new(src);
    let found = diagnostics.take();
    found
        .iter()
        .map(|d| d.display("", Some(&lines)).replacen(": error", "", 1)[1..].to_string())
        .collect()
}

/// Render a document, returning its HTML and its problems.
fn render(src: &str) -> (String, Vec<String>) {
    let diagnostics = Diagnostics::new();
    let out = html::to_string(Parser::new(src, &diagnostics)).unwrap();
    (out, problems(src, &diagnostics))
}

/// Render a document which is expected to have no problems.
fn fragment(src: &str) -> String {
    let (out, problems) = render(src);
    assert!(problems.is_empty(), "{problems:?}");
    out
}

fn long(src: &str) -> String {
    longform::to_string(Parser::new(src, &Diagnostics::new())).unwrap()
}

fn compile(src: &str) -> Vec<u8> {
    ir::build(Parser::new(src, &Diagnostics::new())).unwrap()
}

/// Source, long form and IR must all describe the same document.
fn assert_round_trips(src: &str) {
    let compiled = compile(src);
    let expanded = long(src);
    assert_eq!(long(&expanded), expanded, "long form is not stable");
    assert!(compile(&expanded) == compiled, "long form changed the document");
    let diagnostics = Diagnostics::new();
    Parser::new(&expanded, &diagnostics).for_each(drop);
    assert!(diagnostics.is_empty(), "long form has problems: {:?}", problems(&expanded, &diagnostics));

    let doc = Doc::from_bytes(&compiled).unwrap();
    assert!(ir::build(doc.events()).unwrap() == compiled, "IR did not round trip");
    assert_eq!(longform::to_string(doc.events()).unwrap(), expanded);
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
    assert_eq!(
        fragment("1) one\n2) two\nstill two\n"),
        "<ul class=\"list\">\n<li><span class=\"marker\">1)</span> one</li>\n\
         <li><span class=\"marker\">2)</span> two\nstill two</li>\n</ul>\n"
    );
    assert!(fragment("\\*) bold\n\\_) underline").contains("<span class=\"marker\">*)</span> bold"));
    // A marker in the middle of a paragraph does not start a list.
    assert_eq!(fragment("there are\n2) things"), "<p>there are\n2) things</p>\n");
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
    let params = Parser::new(src, &diagnostics)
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
fn render_errors_name_the_processor() {
    let diagnostics = Diagnostics::new();
    let err = html::to_string(Parser::new("%Style[wobbly]{x}", &diagnostics)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "%Style: expected one of bold|italic|underline|strikethrough"
    );
    let err = html::to_string(Parser::new("%Nope{x}", &diagnostics)).unwrap_err();
    assert_eq!(err.to_string(), "%Nope: no processor registered with this name");
}

#[test]
fn custom_processors_can_be_registered() {
    let mut registry = html::Registry::html();
    registry.register("Aside", |_, _| Ok(Handling::wrap("<aside>", "</aside>")));
    let mut out = Vec::new();
    let diagnostics = Diagnostics::new();
    registry
        .render(Parser::new("say %Aside{ok}", &diagnostics), &mut out)
        .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "<p>say <aside>ok</aside></p>\n");
}

#[test]
fn the_parser_is_lazy_borrows_its_text_and_records_where_blocks_are() {
    let src = "# One\n\nfirst *paragraph*\n\nsecond \\* paragraph\n\n```\ncode\n```\n";
    let diagnostics = Diagnostics::new();
    let mut parser = Parser::new(src, &diagnostics);
    assert!(matches!(parser.next(), Some(Event::Start(tag)) if tag.processor == "Document"));
    assert!(matches!(parser.next(), Some(Event::Start(tag)) if tag.processor == "Heading"));
    assert_eq!(parser.next(), Some(Event::Text("One".into())));

    let mut depth = 0i32;
    let mut written = Vec::new();
    for event in Parser::new(src, &diagnostics) {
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
        assert_eq!(longform::to_string(events.clone()), Err(expected), "{events:?}");
        match html::to_string(events.clone()) {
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
