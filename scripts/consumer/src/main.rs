//! Uses the published surface of modtext end to end: read source, check it, render it, store
//! it and read it back, and convert to and from MarkDown.

use modtext::{html, ir, markdown, Diagnostics, Doc, Language};

fn main() {
    let language = Language::standard();
    let source = "# Title\n\nSome *bold* text, and a list:\n\n1) one\n2) two\n";

    let diagnostics = Diagnostics::new();
    let rendered = html::to_string(language.parse(source, &diagnostics), language).unwrap();
    assert!(diagnostics.is_empty());
    assert_eq!(
        rendered,
        "<h1>Title</h1>\n<p>Some <strong>bold</strong> text, and a list:</p>\n\
         <ol>\n<li value=\"1\">one</li>\n<li value=\"2\">two</li>\n</ol>\n"
    );

    let stored = ir::build(language.parse(source, &diagnostics)).unwrap();
    let document = Doc::from_bytes(&stored).unwrap();
    let from_stored = html::to_string(document.events(), language).unwrap();
    assert_eq!(from_stored, rendered);

    let (written, lost) = markdown::to_string(document.events(), language).unwrap();
    assert!(lost.is_empty());
    assert_eq!(written, "# Title\n\nSome **bold** text, and a list:\n\n1. one\n2. two\n");
    let read_back = language.process(markdown::Source::new(&written, language), &diagnostics);
    assert_eq!(html::to_string(read_back, language).unwrap(), rendered);

    let problems = Diagnostics::new();
    language.parse("%Nope{x}", &problems).for_each(drop);
    assert_eq!(problems.take().len(), 1);

    println!("consumer: the packaged crates work as published");
}
