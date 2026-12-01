//! The `modtext` command, run as a person would run it.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// A directory of this test's own to write in.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("modtext-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn modtext(args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_modtext"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn a_good_document_is_written_and_the_command_succeeds() {
    let out = modtext(&["render", "-", "--fragment"], "# Hi\n\nsome *text*\n");
    assert!(out.status.success());
    assert_eq!(
        text(&out.stdout),
        "<h1>Hi</h1>\n<p>some <strong>text</strong></p>\n"
    );
    assert_eq!(text(&out.stderr), "");

    let page = modtext(&["render", "-"], "x\n");
    assert!(
        text(&page.stdout).starts_with("<!doctype html>")
            && text(&page.stdout).contains("<p>x</p>")
    );

    assert_eq!(
        text(&modtext(&["format", "-"], "%Style[bold]{b}\n").stdout),
        "*b*\n"
    );
    assert_eq!(
        text(&modtext(&["expand", "-"], "*b*\n").stdout),
        "%Paragraph{%Style[bold]{b}}\n"
    );
    assert_eq!(
        text(&modtext(&["markdown", "-"], "*b* and /i/\n").stdout),
        "**b** and *i*\n"
    );
    assert!(text(&modtext(&["events", "-"], "x\n").stdout).contains("Text(\"x\")"));
}

#[test]
fn a_document_with_problems_fails_and_nothing_is_written_for_it() {
    let dir = scratch("problems");
    let source = dir.join("bad.mt");
    std::fs::write(
        &source,
        "fine\n\nsee %Nope{x} and %Style[wobbly]{y}\n\n%Comment{ never closed\n",
    )
    .unwrap();
    let source = source.to_str().unwrap();

    // Every problem is reported, with where it is, and nothing reaches the output.
    let out = modtext(&["render", source, "--fragment"], "");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stdout), "");
    let problems = text(&out.stderr);
    for expected in [
        "bad.mt:3:5: error: `%Nope` is not a known processor",
        "bad.mt:3:18: error: `%Style` expects one of bold|italic|underline|strikethrough",
        "bad.mt:5:1: error: `%Comment{` is never closed",
    ] {
        assert!(problems.contains(expected), "{problems}");
    }
    assert_eq!(problems.lines().count(), 3);

    // No file is left behind, finished or not.
    let wanted = dir.join("bad.html");
    let out = modtext(&["render", source, "-o", wanted.to_str().unwrap()], "");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "only the source should be there"
    );

    // Checking says the same and writes nothing either way.
    assert_eq!(modtext(&["check", source], "").status.code(), Some(1));
    let good = modtext(&["check", "-"], "all *good*\n");
    assert!(good.status.success() && good.stdout.is_empty() && good.stderr.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_kind_of_input_becomes_the_same_document() {
    let dir = scratch("kinds");
    let stored = dir.join("doc.bin");
    let markdown = dir.join("doc.md");
    std::fs::write(&markdown, "# Title\n\nSome **bold** text.\n").unwrap();
    let from_text = modtext(
        &["render", "-", "--fragment"],
        "# Title\n\nSome *bold* text.\n",
    );

    // MarkDown is known by its name, or by being told.
    let by_name = modtext(&["render", markdown.to_str().unwrap(), "--fragment"], "");
    let by_telling = modtext(
        &["render", "-", "--from", "md", "--fragment"],
        "# Title\n\nSome **bold** text.\n",
    );
    assert_eq!(text(&by_name.stdout), text(&from_text.stdout));
    assert_eq!(text(&by_telling.stdout), text(&from_text.stdout));

    // A stored document is known by what it holds, whatever it is called.
    let compiled = modtext(
        &["compile", "-", "-o", stored.to_str().unwrap()],
        "# Title\n\nSome *bold* text.\n",
    );
    assert!(compiled.status.success());
    let from_stored = modtext(&["render", stored.to_str().unwrap(), "--fragment"], "");
    assert_eq!(text(&from_stored.stdout), text(&from_text.stdout));
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        2,
        "nothing temporary is left"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn html_in_a_document_is_only_shown_when_asked_not_to_write_it() {
    let source = "a %Html{<b>bold</b>}\n";
    assert_eq!(
        text(&modtext(&["render", "-", "--fragment"], source).stdout),
        "<p>a <b>bold</b></p>\n"
    );
    assert_eq!(
        text(&modtext(&["render", "-", "--fragment", "--no-raw-html"], source).stdout),
        "<p>a &lt;b&gt;bold&lt;/b&gt;</p>\n"
    );
}

#[test]
fn what_cannot_be_done_is_said_plainly() {
    let unknown = modtext(&["frobnicate", "-"], "");
    assert_eq!(unknown.status.code(), Some(1));
    assert!(text(&unknown.stderr).contains("unknown command `frobnicate`"));
    assert!(text(&modtext(&["compile", "-"], "x").stderr).contains("compile needs -o"));
    assert!(text(&modtext(&["render", "/no/such/file.mt"], "").stderr).contains("/no/such/file.mt"));
    assert!(text(&modtext(&["--help"], "").stdout).starts_with("usage: modtext"));
    // MarkDown has no form for some things, and says which.
    let lossy = modtext(&["markdown", "-"], "%Quote{x} %Mystery{y}\n");
    assert_eq!(
        lossy.status.code(),
        Some(1),
        "an unknown processor is a problem first"
    );
}

/// Every README is written in %Text, and the MarkDown beside it is only that file written as
/// MarkDown by the command.  The project's own goes in `.github`, where it is shown in place
/// of one at the top.
#[test]
fn each_markdown_readme_is_its_readme_written_as_markdown() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let readmes = [
        ("README.mt", ".github/README.md"),
        ("editors/vim/README.mt", "editors/vim/README.md"),
        ("editors/helix/README.mt", "editors/helix/README.md"),
        ("editors/vscode/README.mt", "editors/vscode/README.md"),
        (
            "editors/tree-sitter-modtext/README.mt",
            "editors/tree-sitter-modtext/README.md",
        ),
        ("schema/README.mt", "schema/README.md"),
    ];
    for (source, projection) in readmes {
        let written = modtext(&["markdown", &format!("{root}/{source}")], "");
        assert!(
            written.status.success(),
            "{source}: {}",
            text(&written.stderr)
        );
        let kept = std::fs::read_to_string(format!("{root}/{projection}")).unwrap_or_default();
        assert!(
            text(&written.stdout) == kept,
            "{projection} is out of date: run `modtext markdown {source} -o {projection}`"
        );
    }
    // The queries Neovim is given are the grammar's own.
    for query in ["highlights.scm", "injections.scm"] {
        let read =
            |dir: &str| std::fs::read_to_string(format!("{root}/editors/{dir}/{query}")).unwrap();
        assert!(
            read("vim/queries/modtext") == read("tree-sitter-modtext/queries"),
            "editors/vim/queries/modtext/{query} is not the grammar's: copy it from editors/tree-sitter-modtext/queries"
        );
    }
    // No MarkDown README is kept which is not one of these.
    let top = std::path::Path::new(root).join("README.md");
    assert!(
        !top.exists(),
        "the project's README is README.mt; its MarkDown belongs in .github"
    );
}
