use modtext::diagnostics::Lines;
use modtext::{format, html, ir, longform, markdown, Diagnostics, Doc, Event, Language};
use std::io::{Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
usage: modtext <command> <file> [-o <output>] [--from <kind>] [--fragment] [--no-raw-html]

commands:
  render    write the document as HTML (--fragment omits the page wrapper)
  format    write the document as %Text, with shorthand
  expand    write the document as %Text in expanded long form
  markdown  write the document as MarkDown
  compile   write the document in its stored form (requires -o)
  events    print the document's event stream
  check     report problems in the document and write nothing

<file> may be %Text source, MarkDown (.md, .markdown), a stored document, or - for
stdin.  --from mt, md or mtb says which, whatever the file is called.

--no-raw-html shows HTML held in the document as text instead of writing it into the
page.  Use it when rendering documents from people who should not be able to run scripts
in the reader's browser.

Problems are reported as file:line:column on stderr.  A document with problems makes the
exit status 1 and nothing is written for it.";

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(message) => {
            eprintln!("modtext: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Returns whether the document was free of problems.
fn run() -> Result<bool, String> {
    let mut command = None;
    let mut input = None;
    let mut output = None;
    let mut from = None;
    let mut fragment = false;
    let mut options = html::Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(true);
            }
            "-o" | "--output" => output = Some(args.next().ok_or("-o needs a path")?),
            "--from" => from = Some(args.next().ok_or("--from needs mt, md or mtb")?),
            "--fragment" => fragment = true,
            "--no-raw-html" => options.raw_html = false,
            _ if command.is_none() => command = Some(arg),
            _ if input.is_none() => input = Some(arg),
            _ => return Err(format!("unexpected argument `{arg}`\n\n{USAGE}")),
        }
    }
    let (Some(command), Some(input)) = (command, input) else {
        return Err(USAGE.to_string());
    };
    let commands = [
        "render", "format", "expand", "markdown", "compile", "events", "check",
    ];
    if !commands.contains(&command.as_str()) {
        return Err(format!("unknown command `{command}`\n\n{USAGE}"));
    }
    if command == "compile" && output.is_none() {
        return Err("compile needs -o <output>".to_string());
    }

    let mut bytes = Vec::new();
    if input == "-" {
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    } else {
        bytes = std::fs::read(&input).map_err(|e| format!("{input}: {e}"))?;
    }

    // Whatever kind of input it is, it becomes the same stream of events.  A stored document
    // says what it is in its first bytes.
    let kind = match from.as_deref() {
        Some(kind @ ("mt" | "md" | "mtb")) => kind,
        Some(other) => return Err(format!("--from takes mt, md or mtb, not `{other}`")),
        None if ir::is_document(&bytes) => "mtb",
        None if input.ends_with(".md") || input.ends_with(".markdown") => "md",
        None => "mt",
    };
    let language = Language::standard();
    let diagnostics = Diagnostics::new();
    let doc;
    let mut source = None;
    let mut events: Box<dyn Iterator<Item = Event>> = if kind == "mtb" {
        doc = Doc::from_bytes(&bytes).map_err(|e| format!("{input}: {e}"))?;
        Box::new(language.process(doc.events(), &diagnostics))
    } else {
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("{input}: not valid UTF-8"))?;
        source = Some(text);
        match kind {
            "md" => Box::new(language.process(markdown::Source::new(text, language), &diagnostics)),
            _ => Box::new(language.parse(text, &diagnostics)),
        }
    };

    // The document is read once.  What is made from it is held until it is known to have no
    // problems: in memory when it is going to the terminal, and otherwise in a file beside
    // the one asked for, which is moved into place at the end.
    let temporary = output.as_ref().map(|path| format!("{path}.tmp"));
    let mut held = Vec::new();
    let mut warnings = Vec::new();
    let made = {
        let mut out: Box<dyn Write + '_> = match &temporary {
            Some(path) => {
                let file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
                Box::new(std::io::BufWriter::new(file))
            }
            None => Box::new(&mut held),
        };
        let made = match command.as_str() {
            "render" if fragment => html::render_with(&mut events, language, options, &mut out)
                .map_err(|e| e.to_string()),
            "render" => html::render_page(&mut events, language, options, &input, &mut out)
                .map_err(|e| e.to_string()),
            "format" => format::write(&mut events, language, &mut out).map_err(|e| e.to_string()),
            "expand" => longform::write(&mut events, language, &mut out).map_err(|e| e.to_string()),
            "markdown" => match markdown::write(&mut events, language, &mut out) {
                Ok(lost) => {
                    warnings = lost;
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            },
            "events" => write_events(&mut events, &mut out).map_err(|e| e.to_string()),
            "compile" => ir::build(&mut events)
                .map_err(|e| e.to_string())
                .and_then(|stored| out.write_all(&stored).map_err(|e| e.to_string())),
            _ => Ok(()),
        };
        made.and_then(|()| out.flush().map_err(|e| e.to_string()))
    };
    // Whatever stopped the writing, the rest of the document is still read, so that every
    // problem in it is reported.
    events.for_each(drop);

    let problems = diagnostics.take();
    let lines = source.map(Lines::new);
    for problem in &problems {
        eprintln!("{}", problem.display(&input, lines.as_ref()));
    }
    let finished = match (&made, problems.is_empty()) {
        (Ok(()), true) => Ok(true),
        (_, false) => Ok(false),
        (Err(why), true) => Err(why.clone()),
    };
    match (&temporary, &output) {
        (Some(temporary), Some(path)) if finished == Ok(true) => {
            std::fs::rename(temporary, path).map_err(|e| format!("{path}: {e}"))?;
        }
        (Some(temporary), _) => drop(std::fs::remove_file(temporary)),
        _ if finished == Ok(true) => {
            std::io::stdout()
                .write_all(&held)
                .map_err(|e| e.to_string())?;
        }
        _ => {}
    }
    if finished == Ok(true) {
        for name in warnings {
            eprintln!("{input}: warning: MarkDown has no form for `%{name}`; only its contents were written");
        }
    }
    finished
}

fn write_events<'a>(
    events: impl Iterator<Item = Event<'a>>,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let mut depth = 0usize;
    for event in events {
        if event == Event::End {
            depth = depth.saturating_sub(1);
        }
        writeln!(out, "{:indent$}{event:?}", "", indent = depth * 2)?;
        if matches!(event, Event::Start(_)) {
            depth += 1;
        }
    }
    Ok(())
}
