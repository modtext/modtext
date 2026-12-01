use modtext::html::{self, Handling};
use modtext::module::{Capture, LanguageError, ParamKind, Part, Sugar};
use modtext::{format, ir, longform, standard, Diagnostics, Doc, Event, Language};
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
    assert!(
        compile(&expanded) == compiled,
        "long form changed the document"
    );
    let diagnostics = Diagnostics::new();
    Parser::new(&expanded, lang(), &diagnostics).for_each(drop);
    assert!(
        diagnostics.is_empty(),
        "long form has problems: {:?}",
        problems(&expanded, &diagnostics)
    );

    let written = format::to_string(lang().parse(src, &Diagnostics::new()), lang()).unwrap();
    assert!(
        compile(&written) == compiled,
        "shorthand changed the document:\n{written}"
    );
    assert_eq!(
        format::to_string(lang().parse(&written, &Diagnostics::new()), lang()).unwrap(),
        written,
        "shorthand is not stable"
    );

    let doc = Doc::from_bytes(&compiled).unwrap();
    assert!(
        ir::build(doc.events()).unwrap() == compiled,
        "IR did not round trip"
    );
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
    assert_eq!(
        fragment("%Text is 100% text"),
        "<p>%Text is 100% text</p>\n"
    );
}

#[test]
fn escapes() {
    assert_eq!(
        fragment(r"\*not bold\* and \\"),
        "<p>*not bold* and \\</p>\n"
    );
    assert_eq!(fragment(r"\**bold*\*"), "<p>*<strong>bold</strong>*</p>\n");
    assert_eq!(fragment(r"\%Comment{shown}"), "<p>%Comment{shown}</p>\n");
}

#[test]
fn a_closer_pairs_with_the_nearest_opener_and_the_rest_is_text() {
    assert_eq!(
        fragment("*bold /both* italic/"),
        "<p><strong>bold /both</strong> italic/</p>\n"
    );
    assert_eq!(
        fragment("an *unclosed opener"),
        "<p>an *unclosed opener</p>\n"
    );
    // A style cannot close outside the block it opened in.
    assert_eq!(
        fragment("say %Quote{an *unclosed} opener*"),
        "<p>say <blockquote>an *unclosed</blockquote>\n opener*</p>\n"
    );
}

#[test]
fn headings_comments_and_literals() {
    let src =
        "# Title\n; hidden\n\nText with `code <b>` and `[sh] ls`.\n\n```rust\nlet x = *y*;\n```\n";
    assert_eq!(
        fragment(src),
        "<h1>Title</h1>\n<p>Text with <code>code &lt;b&gt;</code> and <code data-processor=\"sh\">ls</code>.</p>\n\
         <pre><code data-processor=\"rust\">let x = *y*;\n</code></pre>\n"
    );
}

#[test]
fn lists() {
    // Markers which count up make an ordered list.
    assert_eq!(
        fragment("1) one\n2) two\nstill two\n"),
        "<ol>\n<li value=\"1\">one</li>\n<li value=\"2\">two\nstill two</li>\n</ol>\n"
    );
    assert_eq!(
        long("3) c\n4) d"),
        "%List[ordered]{\n    %Item[\"3\"]{c}\n    %Item[\"4\"]{d}\n}\n"
    );
    // Any other markers are shown as written.
    assert_eq!(
        fragment("\\*) bold\n\\_) underline"),
        "<ul class=\"list\">\n<li><span class=\"marker\">*)</span> bold</li>\n\
         <li><span class=\"marker\">_)</span> underline</li>\n</ul>\n"
    );
    assert!(fragment("1) a\n3) c").starts_with("<ul class=\"list\">"));
    // Markers which are all the same symbol make an unordered list, shown with bullets.
    assert_eq!(
        fragment("-) a\n-) b"),
        "<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n"
    );
    assert_eq!(long("*) a"), "%List[unordered]{\n    %Item[\"*\"]{a}\n}\n");
    assert!(fragment("a) one\na) one").contains("<span class=\"marker\">a)</span> one"));
    // A marker in the middle of a paragraph does not start a list.
    assert_eq!(
        fragment("there are\n2) things"),
        "<p>there are\n2) things</p>\n"
    );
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
    fn shout<'a>(block: Vec<Event<'a>>, _: &Language) -> Vec<Event<'a>> {
        let last = block.len() - 1;
        let inside = block
            .into_iter()
            .enumerate()
            .filter(|(i, _)| *i != 0 && *i != last);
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
    assert!(
        problems[0].ends_with("`%Quote` is nested more than 128 deep"),
        "{problems:?}"
    );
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
        check("%Quote[loud]{x}"),
        ["1:1: `%Quote` expects no parameters"]
    );
    assert_eq!(
        check("%Item[\"1\"]{stray}"),
        ["1:1: `%Item` may only appear directly inside `%List`"]
    );
    assert_eq!(
        check("%List{stray}"),
        ["1:1: text is not allowed directly inside `%List`"]
    );
    assert_eq!(
        check("%Literal[sh]{ls} and %LiteralBlock{x}"),
        [] as [&str; 0]
    );
}

#[test]
fn a_stored_document_is_checked_too() {
    let compiled = compile("%Nope{x}");
    let doc = Doc::from_bytes(&compiled).unwrap();
    let diagnostics = Diagnostics::new();
    lang().process(doc.events(), &diagnostics).for_each(drop);
    assert_eq!(
        problems("", &diagnostics),
        ["`%Nope` is not a known processor"]
    );
    // Rendering what the language does not know is refused rather than guessed at.
    let err = html::to_string(doc.events(), lang()).unwrap_err();
    assert_eq!(err.to_string(), "%Nope is not a known processor");
}

#[test]
fn a_module_adds_processors_and_their_shorthand_to_the_language() {
    let extras = Module::new("extras")
        .with(
            Processor::inline("Sup")
                .sugar(Sugar::delimiter("^", []))
                .html(|_, _| Ok(Handling::wrap("<sup>", "</sup>"))),
        )
        .with(Processor::block("Aside").html(|_, _| Ok(Handling::wrap("<aside>", "</aside>\n"))));
    let language = Language::new(standard::modules().into_iter().chain([extras])).unwrap();

    let src = "the 2 ^nd^ of *May*\n\n%Aside{a note}";
    let diagnostics = Diagnostics::new();
    let out = html::to_string(language.parse(src, &diagnostics), &language).unwrap();
    assert_eq!(
        out,
        "<p>the 2 <sup>nd</sup> of <strong>May</strong></p>\n<aside>a note</aside>\n"
    );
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
    let out = html::to_string(
        plain.parse("no *styles* here\n1) or lists", &diagnostics),
        &plain,
    );
    assert_eq!(out.unwrap(), "<p>no *styles* here\n1) or lists</p>\n");
    assert!(diagnostics.is_empty());
}

#[test]
fn modules_which_disagree_cannot_form_a_language() {
    let clash = |processor| {
        Language::new(
            standard::modules()
                .into_iter()
                .chain([Module::new("x").with(processor)]),
        )
        .err()
    };
    let star = Sugar::delimiter("*", []);
    assert_eq!(
        clash(Processor::inline("Strong").sugar(star)),
        Some(LanguageError::SugarConflict(
            "the shorthand `*`...`*`".into()
        ))
    );
    assert_eq!(
        clash(Processor::inline("Style")),
        Some(LanguageError::DuplicateProcessor("Style".into()))
    );
    let percent = clash(Processor::inline("Percent").sugar(Sugar::delimiter("%", [])));
    assert!(matches!(percent, Some(LanguageError::BadShorthand(name, _)) if name == "Percent"));
    assert_eq!(
        Language::new([standard::styles()]).err(),
        Some(LanguageError::NoDocument)
    );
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
        assert_eq!(
            longform::to_string(events.clone(), lang()),
            Err(expected),
            "{events:?}"
        );
        match html::to_string(events.clone(), lang()) {
            Err(html::RenderError::Stream(error)) => assert_eq!(error, expected, "{events:?}"),
            other => panic!("{events:?}: {other:?}"),
        }
    }
    assert_eq!(
        Doc::from_bytes(b"definitely not a document").err(),
        Some(ir::ReadError::NotADocument)
    );
    assert_eq!(
        Doc::from_bytes(b"").err(),
        Some(ir::ReadError::NotADocument)
    );
    // A stored document says what it is, and what is damaged is not read.
    let stored = compile("some *text*");
    assert!(ir::is_document(&stored) && &stored[4..8] == b"MTX1");
    assert!(matches!(
        Doc::from_bytes(&stored[..stored.len() / 2]).err(),
        Some(ir::ReadError::Malformed(_))
    ));
}

#[test]
fn hostile_input_is_handled_in_bounded_stack_and_time() {
    let units = [
        "*a /b _c ~d ",
        "%Quote{ ",
        "%Quote{*",
        "%Comment{ { ",
        "a` ",
        "*a* ",
        "%Quote[",
        "\\",
        "%Quote[\"x",
        "%Quote{ x\n\n",
        "%Comment{ x\n\n",
        "%Comment{ { x\n\n",
        "1) *a\n",
        "%Quote{ %Comment{ ",
        "%Quote{x} ",
        "```\n",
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
    for name in ["README.mt", "REFERENCE.mt", "DESIGN.mt"] {
        let src = std::fs::read_to_string(format!("{root}/{name}")).unwrap();
        assert!(fragment(&src).starts_with("<h1>"), "{name}");
        assert_round_trips(&src);
    }
}

#[test]
fn a_document_may_hold_any_address_but_html_only_follows_harmless_ones() {
    // Holding an address is not a problem with a document.
    let src = "%Link[\"javascript:alert(1)\"]{a} %Link[\"crate::module::Type\", title=\"t\"]{b} %Image[\"data:text/html,x\"]{c}";
    assert_eq!(check(src), [] as [&str; 0]);
    // Writing it into a page as something to follow or load is.
    assert_eq!(
        fragment(src),
        "<p><span class=\"unfollowed\" title=\"javascript:alert(1)\">a</span> \
         <span class=\"unfollowed\" title=\"crate::module::Type\">b</span> \
         <span class=\"unfollowed\" title=\"data:text/html,x\">c</span></p>\n"
    );
    for address in [
        " JaVa\tScript:alert(1)",
        "vbscript:x",
        "data:image/png;base64,AAAA",
        "file:///etc/passwd",
        "x-app://do",
    ] {
        let out = fragment(&format!("%Link[\"{address}\"]{{x}}"));
        assert!(
            out.contains("unfollowed") && !out.contains("href"),
            "{address}: {out}"
        );
    }
    assert_eq!(
        fragment("%Link[\"https://example.com/a?b=1&c=2\"]{a} %Link[\"../x.html#y\"]{b} %Link[\"mailto:a@b.c\"]{c} %Link[\"//cdn/x\"]{d}"),
        "<p><a href=\"https://example.com/a?b=1&amp;c=2\">a</a> <a href=\"../x.html#y\">b</a> \
         <a href=\"mailto:a@b.c\">c</a> <a href=\"//cdn/x\">d</a></p>\n"
    );
    // An image may be loaded from the page's own data, but only if it is an image.
    assert_eq!(
        fragment("%Image[\"data:image/png;base64,AAAA\", title=\"t\"]{a *b*} %Image[\"mailto:a@b.c\"]{c}"),
        "<p><img src=\"data:image/png;base64,AAAA\" title=\"t\" alt=\"a b\"> \
         <span class=\"unfollowed\" title=\"mailto:a@b.c\">c</span></p>\n"
    );
}

#[test]
fn html_in_a_document_is_written_as_html_and_escaped_text_is_shown() {
    assert_eq!(
        fragment("a %Html{<b>}bold%Html{</b>} and %escape{<i>shown</i>}\n\n%HtmlBlock{<div class=\"x\">\n  kept & as is\n</div>\n}"),
        "<p>a <b>bold</b> and <span data-escaped>&lt;i&gt;shown&lt;/i&gt;</span></p>\n\
         <div class=\"x\">\n  kept & as is\n</div>\n"
    );
}

/// A module of shorthand none of whose forms the parser was ever told about.
fn web() -> Module {
    let address = |tag: &modtext::Tag| match tag.params.as_slice() {
        [Param::Str(address) | Param::Symbol(address)] => Ok(html::escape(address).into_owned()),
        _ => Err("needs one parameter".to_string()),
    };
    Module::new("web")
        .with(
            // [text](address)
            Processor::inline("Ref")
                .params([ParamKind::Str])
                .sugar(Sugar::text([
                    Part::Lit("["),
                    Part::Body,
                    Part::Lit("]("),
                    Part::Param(Capture::Str),
                    Part::Lit(")"),
                ]))
                .html(move |tag, _| {
                    Ok(Handling::wrap(
                        format!("<a href=\"{}\">", address(tag)?),
                        "</a>",
                    ))
                }),
        )
        .with(
            // ![description](address)
            Processor::inline("Pic")
                .params([ParamKind::Str])
                .sugar(Sugar::text([
                    Part::Lit("!["),
                    Part::Body,
                    Part::Lit("]("),
                    Part::Param(Capture::Str),
                    Part::Lit(")"),
                ]))
                .html(move |tag, _| {
                    Ok(Handling::TextOnly {
                        open: format!("<img src=\"{}\" alt=\"", address(tag)?).into(),
                        close: "\">".into(),
                    })
                }),
        )
        .with(
            // [^name], which has no body at all
            Processor::inline("Note")
                .params([ParamKind::Name])
                .sugar(Sugar::text([
                    Part::Lit("[^"),
                    Part::Param(Capture::Symbol),
                    Part::Lit("]"),
                ]))
                .html(move |tag, _| {
                    Ok(Handling::wrap(format!("<sup>{}</sup>", address(tag)?), ""))
                }),
        )
        .with(
            // ==text==, with a symbol of two characters
            Processor::inline("Mark")
                .sugar(Sugar::delimiter("==", []))
                .html(|_, _| Ok(Handling::wrap("<mark>", "</mark>"))),
        )
        .with(
            // A line which is nothing but ---
            Processor::block("Divider")
                .sugar(Sugar::line([Part::Lit("---")]))
                .html(|_, _| Ok(Handling::wrap("<hr>\n", ""))),
        )
        .with(
            // > text
            Processor::block("Aside")
                .sugar(Sugar::line([Part::Lit("> "), Part::Body]))
                .html(|_, _| Ok(Handling::wrap("<aside>", "</aside>\n"))),
        )
        .with(
            // @name: text, a line with a parameter written in it
            Processor::block("Key")
                .params([ParamKind::Name])
                .sugar(Sugar::line([
                    Part::Lit("@"),
                    Part::Param(Capture::Symbol),
                    Part::Lit(": "),
                    Part::Body,
                ]))
                .html(move |tag, _| {
                    Ok(Handling::wrap(
                        format!("<p class=\"{}\">", address(tag)?),
                        "</p>\n",
                    ))
                }),
        )
}

fn with_web() -> Language {
    Language::new(standard::modules().into_iter().chain([web()])).unwrap()
}

#[test]
fn a_module_can_define_forms_of_shorthand_the_parser_was_never_told_about() {
    let language = with_web();
    let src = "See [the *docs*](https://example.com/a_(b\\)) and ![a cat](cat.png), a note[^n1], ==marked== text.\n\n\
               ---\n\n> quoted /words/\n\n@author: Ada *L*\n";
    let diagnostics = Diagnostics::new();
    assert_eq!(
        html::to_string(language.parse(src, &diagnostics), &language).unwrap(),
        "<p>See <a href=\"https://example.com/a_(b)\">the <strong>docs</strong></a> and \
         <img src=\"cat.png\" alt=\"a cat\">, a note<sup>n1</sup>, <mark>marked</mark> text.</p>\n\
         <hr>\n<aside>quoted <em>words</em></aside>\n<p class=\"author\">Ada <strong>L</strong></p>\n"
    );
    assert!(diagnostics.is_empty(), "{:?}", problems(src, &diagnostics));
    assert_eq!(
        longform::to_string(language.parse(src, &diagnostics), &language).unwrap(),
        "%Paragraph{See %Ref[\"https://example.com/a_(b)\"]{the %Style[bold]{docs}} and %Pic[\"cat.png\"]{a cat}, \
         a note%Note[n1]{}, %Mark{marked} text.}\n\n%Divider{}\n\n%Aside{quoted %Style[italic]{words}}\n\n\
         %Key[author]{Ada %Style[bold]{L}}\n"
    );
    // The printer writes the same shorthand back, from the same definitions.
    assert_eq!(
        format::to_string(language.parse(src, &diagnostics), &language).unwrap(),
        src
    );
}

#[test]
fn text_which_only_looks_like_module_shorthand_is_left_alone_and_written_back_safely() {
    let language = with_web();
    let diagnostics = Diagnostics::new();
    let render = |src: &str| html::to_string(language.parse(src, &diagnostics), &language).unwrap();
    assert_eq!(
        render("a [bracket] and (parentheses), wow! and a ] ( apart, 2 == 2, a ==b and [^not a name]"),
        "<p>a [bracket] and (parentheses), wow! and a ] ( apart, 2 == 2, a ==b and [^not a name]</p>\n"
    );
    assert_eq!(
        render("\\[not](a link) and [one](with \\) in it)"),
        "<p>[not](a link) and <a href=\"with ) in it\">one</a></p>\n"
    );
    // A body is closed by the nearest thing which could close it.
    assert_eq!(render("[a [b](c) d"), "<p>[a <a href=\"c\">b</a> d</p>\n");
    assert_eq!(
        render("[a ![b](c) d](e)"),
        "<p><a href=\"e\">a <img src=\"c\" alt=\"b\"> d</a></p>\n"
    );

    // Whatever text a document holds, the printer writes it so that it reads back as text.
    for text in [
        "[x](y) ![x](y) [^n] ==m== ](",
        "--- not alone",
        "wow!",
        "x]",
        "a [b",
    ] {
        let mut builder = modtext::DocBuilder::new();
        builder.start("Document", &[]).unwrap();
        builder.start("Paragraph", &[]).unwrap();
        builder.text(text).unwrap();
        builder
            .start("Ref", &[Param::Str("u)v\\w".into())])
            .unwrap();
        builder.text(text).unwrap();
        builder.end().unwrap();
        builder.end().unwrap();
        builder.end().unwrap();
        let stored = builder.finish().unwrap();
        let doc = Doc::from_bytes(&stored).unwrap();
        let written = format::to_string(doc.events(), &language).unwrap();
        assert!(
            ir::build(language.parse(&written, &diagnostics)).unwrap() == stored,
            "{text:?} written as {written:?}"
        );
        assert!(
            written.contains("]("),
            "the link is still written as shorthand: {written}"
        );
    }
    assert!(diagnostics.is_empty());

    // Unfinished shorthand costs no more than finished shorthand does.
    for unit in ["[", "](", "[a](", "[^", "![", "==a ", "[a](b) "] {
        render(&unit.repeat(20_000));
    }
}

#[test]
fn shorthand_which_could_not_be_read_is_refused_when_the_language_is_made() {
    let refused = |processor: Processor| match Language::new(
        standard::modules()
            .into_iter()
            .chain([Module::new("x").with(processor)]),
    ) {
        Err(LanguageError::BadShorthand(name, why)) => Some((name, why)),
        _ => None,
    };
    let x = || Processor::inline("X");
    for bad in [
        Sugar::text([Part::Body, Part::Lit("!")]),
        Sugar::text([Part::Lit("a"), Part::Body, Part::Lit("a")]),
        Sugar::text([Part::Lit("<"), Part::Param(Capture::Str)]),
        Sugar::text([Part::Lit("<"), Part::Body]),
        Sugar::text([
            Part::Lit("<"),
            Part::Param(Capture::Str),
            Part::Lit(">"),
            Part::Body,
            Part::Lit("!"),
        ]),
        Sugar::text([
            Part::Lit("<"),
            Part::Param(Capture::Str),
            Part::Param(Capture::Str),
            Part::Lit(">"),
        ]),
        Sugar::line([Part::Body]),
        Sugar::line([Part::Lit(">"), Part::Body, Part::Lit("<")]),
    ] {
        assert!(
            refused(x().sugar(bad.clone())).is_some_and(|(name, _)| name == "X"),
            "{bad:?}"
        );
    }
    let (_, why) =
        refused(x().sugar(Sugar::text([Part::Lit("<"), Part::Param(Capture::Str)]))).unwrap();
    assert_eq!(why, "a parameter or body must be followed by a literal");
    // A processor which holds blocks cannot be written within text.
    assert!(refused(
        x().body(modtext::module::Body::Blocks)
            .sugar(Sugar::delimiter("^", []))
    )
    .is_some());
}

#[test]
fn html_in_a_document_can_be_shown_instead_of_written() {
    let src = "a %Html{<script>x()</script>} b\n\n%HtmlBlock{<div onclick=\"x()\">\n}";
    let shown = html::Options { raw_html: false };
    let mut out = Vec::new();
    html::render_with(
        lang().parse(src, &Diagnostics::new()),
        lang(),
        shown,
        &mut out,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "<p>a &lt;script&gt;x()&lt;/script&gt; b</p>\n<pre>&lt;div onclick=&quot;x()&quot;&gt;\n</pre>\n"
    );
    assert!(fragment(src).contains("<script>x()</script>"));
}

#[test]
fn a_literal_which_names_a_processor_is_handed_to_it() {
    fn shout<'a>(block: Vec<Event<'a>>, _: &Language) -> Vec<Event<'a>> {
        let upper = |event| match event {
            Event::Text(text) => Event::Text(text.to_uppercase().into()),
            other => other,
        };
        block.into_iter().map(upper).collect()
    }
    let extras = Module::new("extras")
        .with(
            Processor::inline("Shout")
                .takes_literals()
                .rewrite(shout)
                .html(|_, _| Ok(Handling::wrap("<b>", "</b>"))),
        )
        .with(Processor::inline("Quiet").html(|_, _| Ok(Handling::wrap("<i>", "</i>"))));
    let language = Language::new(standard::modules().into_iter().chain([extras])).unwrap();
    let diagnostics = Diagnostics::new();
    let src = "say `[Shout] it *loud*` and `[Quiet] not this` and `[rust] nor this`\n\n```Shout\na block\n```\n\n```escape\n<left> *be*\n```\n";
    assert_eq!(
        html::to_string(language.parse(src, &diagnostics), &language).unwrap(),
        // The text is the processor's body as it stands: nothing in it is markup.  A processor
        // which has not asked for literals is only a name on one.
        "<p>say <b>IT *LOUD*</b> and <code data-processor=\"Quiet\">not this</code> and \
         <code data-processor=\"rust\">nor this</code></p>\n<p><b>A BLOCK\n</b></p>\n\
         <p><span data-escaped>&lt;left&gt; *be*\n</span></p>\n"
    );
    assert!(diagnostics.is_empty(), "{:?}", problems(src, &diagnostics));
    // What is stored is the block it became.
    assert_eq!(
        longform::to_string(language.parse("`[Shout] hi`", &diagnostics), &language).unwrap(),
        "%Paragraph{%Shout{HI}}\n"
    );
}

const NESTED: &str = "\
%Quote{
A quotation
over lines.

Its second paragraph.

-) a list in it
}

1) first
2) second, wrapped
with *style*
   -) nested a
   -) nested b
      1) deep
3) third

   a second paragraph in the item

   ```sh
   ls
     indented
   ```
4) # a heading in an item
";

#[test]
fn blocks_hold_blocks() {
    assert_eq!(
        fragment(NESTED),
        "<blockquote><p>A quotation\nover lines.</p>\n<p>Its second paragraph.</p>\n\
         <ul>\n<li>a list in it</li>\n</ul>\n</blockquote>\n\
         <ol>\n<li value=\"1\">first</li>\n\
         <li value=\"2\">second, wrapped\nwith <strong>style</strong><ul>\n<li>nested a</li>\n\
         <li>nested b<ol>\n<li value=\"1\">deep</li>\n</ol>\n</li>\n</ul>\n</li>\n\
         <li value=\"3\"><p>third</p>\n<p>a second paragraph in the item</p>\n\
         <pre><code data-processor=\"sh\">ls\n  indented\n</code></pre>\n</li>\n\
         <li value=\"4\"><h1>a heading in an item</h1>\n</li>\n</ol>\n"
    );
    // It is written back the way it was written.
    let written = format::to_string(lang().parse(NESTED, &Diagnostics::new()), lang()).unwrap();
    assert_eq!(written, NESTED);
    assert_round_trips(NESTED);
}

#[test]
fn how_a_line_is_indented_is_not_part_of_its_text() {
    // However the lines of a paragraph or an item are indented, the text is the same.
    assert!(
        compile("a paragraph\n    indented\n\tby a tab")
            == compile("a paragraph\nindented\nby a tab")
    );
    assert!(compile("1) an item\n   wrapped\n2) next") == compile("1) an item\nwrapped\n2) next"));
    // An item with no blank line in it holds its text; with one, paragraphs.
    assert_eq!(
        long("1) a\n   b"),
        "%List[ordered]{\n    %Item[\"1\"]{a\nb}\n}\n"
    );
    assert_eq!(
        long("1) a\n\n   b"),
        "%List[ordered]{\n    %Item[\"1\"]{%Paragraph{a}%Paragraph{b}}\n}\n"
    );
    // A blank line with nothing indented after it ends the list, as it always has.
    assert_eq!(fragment("-) a\n\nb"), "<ul>\n<li>a</li>\n</ul>\n<p>b</p>\n");
}

#[test]
fn braces_which_hold_blocks_close_on_a_line_of_their_own() {
    // On one line, a block holds text.  With nothing after its brace, it holds blocks.
    assert_eq!(
        fragment("%Quote{some *text*}"),
        "<blockquote>some <strong>text</strong></blockquote>\n"
    );
    assert_eq!(
        fragment("%Quote{\n    # Indented as\n\n    you like\n}\n\nafter"),
        "<blockquote><h1>Indented as</h1>\n<p>you like</p>\n</blockquote>\n<p>after</p>\n"
    );
    assert_eq!(
        fragment("%Quote{\n%Quote{\ninner\n}\n\nouter\n}"),
        "<blockquote><blockquote><p>inner</p>\n</blockquote>\n<p>outer</p>\n</blockquote>\n"
    );
    let (out, problems) = render("%Quote{\nnever closed\n\nmore");
    assert_eq!(
        out,
        "<blockquote><p>never closed</p>\n<p>more</p>\n</blockquote>\n"
    );
    assert_eq!(problems, ["1:1: `%Quote{` is never closed"]);

    // Nesting as deep as is allowed, and deeper, by braces and by indentation.
    let braces = format!("{}x\n{}", "%Quote{\n".repeat(300), "}\n".repeat(300));
    let (out, problems) = render(&braces);
    assert_eq!(
        out.matches("<blockquote>").count(),
        modtext::parser::MAX_NESTING
    );
    assert!(
        problems[0].ends_with("`%Quote` is nested more than 128 deep"),
        "{:?}",
        problems.first()
    );
    let mut items = String::new();
    for depth in 0..300 {
        items.push_str(&format!("{}-) item\n", "   ".repeat(depth)));
    }
    assert!(render(&items).0.matches("<ul>").count() < modtext::parser::MAX_NESTING);
    assert_round_trips(&items);
}

#[test]
fn footnotes_are_numbered_in_the_order_they_are_met() {
    let src = "One%FootnoteRef[\"zebra\"]{}, two%FootnoteRef[\"apple\"]{} and one again%FootnoteRef[\"zebra\"]{}.\n\n\
               %Footnote[\"apple\"]{\nabout apples\n}\n\n%Footnote[\"zebra\"]{\nabout zebras\n}\n\n%Footnote[\"unused\"]{\nnobody asked\n}\n";
    assert_eq!(
        fragment(src),
        "<p>One<sup><a href=\"#fn-zebra\">1</a></sup>, two<sup><a href=\"#fn-apple\">2</a></sup> \
         and one again<sup><a href=\"#fn-zebra\">1</a></sup>.</p>\n\
         <aside class=\"footnote\" id=\"fn-apple\"><sup>2</sup>\n<p>about apples</p>\n</aside>\n\
         <aside class=\"footnote\" id=\"fn-zebra\"><sup>1</sup>\n<p>about zebras</p>\n</aside>\n\
         <aside class=\"footnote\" id=\"fn-unused\"><sup>3</sup>\n<p>nobody asked</p>\n</aside>\n"
    );
    // The numbers are part of the document from then on, and numbering it again changes nothing.
    assert!(long(src).starts_with(
        "%Paragraph{One%FootnoteRef[\"zebra\", number=1]{}, two%FootnoteRef[\"apple\", number=2]{}"
    ));
    assert_round_trips(src);
}

#[test]
fn a_pass_sees_the_whole_document_and_keeps_what_it_needs() {
    use modtext::rewrite::Pass;
    // Counts the paragraphs, and says how many there were at the end of the document.
    #[derive(Default)]
    struct Tally {
        depth: usize,
        paragraphs: usize,
    }
    impl Pass for Tally {
        fn event<'a>(&mut self, event: Event<'a>, out: &mut Vec<Event<'a>>) {
            match &event {
                Event::Start(tag) => {
                    self.depth += 1;
                    self.paragraphs += usize::from(tag.processor == "Paragraph");
                }
                Event::End => {
                    self.depth -= 1;
                    // The document is ending: say the count before it does.
                    if self.depth == 0 {
                        out.push(Event::start("Paragraph", vec![], modtext::Span::new(0, 0)));
                        out.push(Event::Text(
                            format!("{} paragraphs", self.paragraphs).into(),
                        ));
                        out.push(Event::End);
                    }
                }
                Event::Text(_) => {}
            }
            out.push(event);
        }
    }
    let language = Language::new(
        standard::modules()
            .into_iter()
            .chain([Module::new("tally").pass(Tally::default)]),
    )
    .unwrap();
    let diagnostics = Diagnostics::new();
    let render = |src: &str| html::to_string(language.parse(src, &diagnostics), &language).unwrap();
    assert_eq!(
        render("one\n\ntwo\n\n-) not one"),
        "<p>one</p>\n<p>two</p>\n<ul>\n<li>not one</li>\n</ul>\n<p>2 paragraphs</p>\n"
    );
    // Each document starts the count again.
    assert_eq!(render("only"), "<p>only</p>\n<p>1 paragraphs</p>\n");
}

#[test]
fn parameters_can_be_given_by_name() {
    assert_eq!(
        fragment("%Link[\"/a\", title=\"A \\\"title\\\"\"]{x} and %Image[\"p.png\",title=\"T\"]{y}"),
        "<p><a href=\"/a\" title=\"A &quot;title&quot;\">x</a> and <img src=\"p.png\" title=\"T\" alt=\"y\"></p>\n"
    );
    // They are part of the document, wherever it goes.
    let src = "%Link[\"/a\", title=\"T\"]{x}\n\n%List{\n    %Item[\"-\", task=done]{y}\n}";
    assert_eq!(long(src), "%Paragraph{%Link[\"/a\", title=\"T\"]{x}}\n\n%List[unordered]{\n    %Item[\"-\", task=done]{y}\n}\n");
    assert_round_trips(src);
    // A name the processor does not have, one given twice, or a value in order after a name.
    assert_eq!(check("%Link[\"/a\", color=\"red\"]{x}").len(), 1);
    assert_eq!(check("%Link[\"/a\", title=\"a\", title=\"b\"]{x}").len(), 1);
    assert_eq!(
        check("%Link[title=\"a\", \"/a\"]{x}"),
        ["1:1: the parameters of `%Link` cannot be read"]
    );
    assert_eq!(
        check("%Item[\"-\", task=later]{x}")[0],
        "1:1: `%Item` expects a string, optionally task= one of done|todo"
    );
}
