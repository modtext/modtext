use modtext::html::{self, Handling};
use modtext::{ir, longform, Doc, Event, Param, Parser};
use std::borrow::Cow;

fn fragment(src: &str) -> String {
    html::to_string(Parser::new(src)).unwrap()
}

fn compile(src: &str) -> Vec<u8> {
    ir::build(Parser::new(src)).unwrap()
}

/// Source, long form and IR must all describe the same document.
fn assert_round_trips(src: &str) {
    let compiled = compile(src);
    let long = longform::to_string(Parser::new(src));
    assert_eq!(
        longform::to_string(Parser::new(&long)),
        long,
        "long form is not stable"
    );
    assert!(compile(&long) == compiled, "long form changed the document:\n{long}");

    let doc = Doc::from_bytes(&compiled).unwrap();
    assert!(ir::build(doc.events()).unwrap() == compiled, "IR did not round trip");
    assert_eq!(html::to_string(doc.events()).unwrap(), fragment(src));
    assert_eq!(longform::to_string(doc.events()), long);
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
        longform::to_string(Parser::new("*/bold and italicized text/*")),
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
}

#[test]
fn improperly_nested_styles_fall_back_to_text() {
    assert_eq!(
        fragment("*bold /both* italic/"),
        "<p><strong>bold /both</strong> italic/</p>\n"
    );
    assert_eq!(fragment("an *unclosed opener"), "<p>an *unclosed opener</p>\n");
    // A style cannot close outside the block it opened in.
    assert_eq!(
        fragment("%Quote{an *unclosed} opener*"),
        "<p><blockquote>an *unclosed</blockquote>\n opener*</p>\n"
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
fn block_processors() {
    assert_eq!(
        fragment("%Comment{\n  hidden\n\n  *still* hidden\n}\n\nshown"),
        "<p>shown</p>\n"
    );
    assert_eq!(
        fragment("%Quote{to *be*}\n\nsee %Link[\"https://example.com\"]{here}"),
        "<blockquote>to <strong>be</strong></blockquote>\n<p>see <a href=\"https://example.com\">here</a></p>\n"
    );
    assert_eq!(
        fragment("keep %escape{*this* {as is}} raw"),
        "<p>keep <span data-escaped>*this* {as is}</span> raw</p>\n"
    );
}

#[test]
fn parameters() {
    let src = "%Thing[sym, \"a \\\"string\\\"\", -3, 1.5]{x}";
    let params = Parser::new(src)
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
    // %Thing has no HTML processor, but the IR and long form carry it regardless.
    let compiled = compile(src);
    let doc = Doc::from_bytes(&compiled).unwrap();
    assert_eq!(longform::to_string(doc.events()), format!("{src}\n"));
    assert!(compile(&longform::to_string(doc.events())) == compiled);
}

#[test]
fn render_errors_name_the_processor() {
    let err = html::to_string(Parser::new("%Style[wobbly]{x}")).unwrap_err();
    assert_eq!(
        err.to_string(),
        "%Style: expected one of bold|italic|underline|strikethrough"
    );
    let err = html::to_string(Parser::new("%Nope{x}")).unwrap_err();
    assert_eq!(err.to_string(), "%Nope: no processor registered with this name");
    assert!(html::to_string(Parser::new("%Link[\"javascript:alert(1)\"]{x}")).is_err());
    assert!(html::to_string(Parser::new("%Item[\"1\"]{stray}")).is_err());
}

#[test]
fn custom_processors_can_be_registered() {
    let mut registry = html::Registry::html();
    registry.register("Shout", |_, _| {
        Ok(Handling::Capture(Box::new(|body| Ok(body.to_uppercase()))))
    });
    registry.register("Aside", |_, _| Ok(Handling::wrap("<aside>", "</aside>")));
    let mut out = Vec::new();
    registry
        .render(Parser::new("say %Shout{hello *there*} %Aside{ok}"), &mut out)
        .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "<p>say HELLO <STRONG>THERE</STRONG> <aside>ok</aside></p>\n"
    );
}

#[test]
fn the_parser_is_lazy_and_borrows_its_text() {
    let src = "# One\n\nfirst *paragraph*\n\nsecond \\* paragraph\n\n```\ncode\n```\n";
    let mut parser = Parser::new(src);
    assert!(matches!(parser.next(), Some(Event::Start(tag)) if tag.processor == "Document"));
    assert!(matches!(parser.next(), Some(Event::Start(tag)) if tag.processor == "Heading"));
    assert_eq!(parser.next(), Some(Event::Text("One".into())));

    let mut depth = 0i32;
    for event in Parser::new(src) {
        match event {
            Event::Start(_) => depth += 1,
            Event::End => depth -= 1,
            Event::Text(text) => assert!(matches!(text, Cow::Borrowed(_)), "copied {text:?}"),
        }
        assert!(depth >= 0);
    }
    assert_eq!(depth, 0);
}

#[test]
fn the_builder_rejects_malformed_streams() {
    let mut builder = modtext::DocBuilder::new();
    assert_eq!(builder.text("stray"), Err(ir::BuildError::OutsideRoot));
    assert_eq!(builder.end(), Err(ir::BuildError::UnmatchedEnd));
    builder.start("Document", &[]).unwrap();
    assert_eq!(builder.finish(), Err(ir::BuildError::Incomplete));
    assert!(Doc::from_bytes(b"definitely not a document").is_err());
}

#[test]
fn hostile_input_is_handled_in_bounded_stack_and_time() {
    let units = [
        "*a /b _c ~d ", "%A{ ", "%A{*", "%Comment{ { ", "a` ", "*a* ", "%A[", "\\", "%A[\"x",
        "%A{ x\n\n", "%Comment{ x\n\n", "%Comment{ { x\n\n", "1) *a\n", "%A{ %Comment{ ",
    ];
    for unit in units {
        let src = unit.repeat(20_000);
        let out = fragment(&src);
        assert!(out.starts_with("<p>") || out.starts_with("<ul"), "{unit:?}");
        assert_round_trips(&src);
    }
    // Nesting deeper than the limit degrades to text rather than failing.
    let deep = format!("{}x{}", "%Quote{".repeat(500), "}".repeat(500));
    assert_eq!(fragment(&deep).matches("<blockquote>").count(), modtext::parser::MAX_NESTING);
    assert_round_trips(&deep);
    let deep = format!("{}x{}", "*a ".repeat(500), " a*".repeat(500));
    assert_round_trips(&deep);
}

#[test]
fn round_trips() {
    for src in [
        "plain",
        "a *b /c/ d* e\nf",
        "tricky: \\*x\\* 100% {braces} `code` a_b_c /x y/ ~ * _",
        "# H\n\n1) a\n2) *b*\n\\*) c\n\n```\nraw {\\ }\n```\n\n; note\n\n%Quote{q}",
        "%Comment{\n  multi\n\n  line {nested} \\\\ \n}",
        "  indented\n    lines \u{1F631} and \u{e9}*\u{e9}*\n",
        "windows\r\nline *endings*\r\n\r\n# heading\r\n",
    ] {
        assert_round_trips(src);
    }
}

#[test]
fn project_documents_parse_render_and_round_trip() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    for name in ["README.mt", "DESIGN.mt"] {
        let src = std::fs::read_to_string(format!("{root}/{name}")).unwrap();
        assert_round_trips(&src);
        assert!(fragment(&src).starts_with("<h1>"), "{name}");
    }
}

#[test]
fn readme_renders_as_intended() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let out = fragment(&std::fs::read_to_string(format!("{root}/README.mt")).unwrap());
    assert!(out.contains("<h1>The %Text (ModText) Modular Text Modification System</h1>"));
    assert!(out.contains("<li><span class=\"marker\">1)</span> Be readable</li>"));
    assert!(out.contains("*<strong>bold text by surrounding it in asterisks."));
    assert!(out.contains("Short form: */<strong><em>bold and italicized text</em></strong>/*"));
    assert!(out.contains("Long form: <strong><em>bold and italicized text</em></strong>"));
    assert!(out.contains("%Comment{"), "the escaped block comment example stays visible");
    assert!(out.contains("<code data-processor=\"processor\">some text to process"));
}
