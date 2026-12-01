use modtext::diagnostics::Lines;
use modtext::{format, html, ir, longform, markdown, Diagnostics, Doc, Event, Language};
use std::io::{BufWriter, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
usage: modtext <command> <file> [-o <output>] [--from <kind>] [--fragment]

commands:
  render    write the document as HTML (--fragment omits the page wrapper)
  format    write the document as %Text, with shorthand
  expand    write the document as %Text in expanded long form
  markdown  write the document as MarkDown
  compile   write the document as a flatbuffer IR (requires -o)
  events    print the document's event stream
  check     report problems in the document and write nothing

<file> may be %Text source, MarkDown (.md, .markdown), a compiled IR (.mtb), or -
for stdin.  --from mt, md or mtb says which, whatever the file is called.
Problems are reported as file:line:column on stderr.  A document with problems
makes the exit status 1 and nothing is written for it.";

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
    let mut fragment = false;
    let mut from = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(true);
            }
            "-o" | "--output" => output = Some(args.next().ok_or("-o needs a path")?),
            "--fragment" => fragment = true,
            "--from" => from = Some(args.next().ok_or("--from needs mt, md or mtb")?),
            _ if command.is_none() => command = Some(arg),
            _ if input.is_none() => input = Some(arg),
            _ => return Err(format!("unexpected argument `{arg}`\n\n{USAGE}")),
        }
    }
    let (Some(command), Some(input)) = (command, input) else {
        return Err(USAGE.to_string());
    };
    let commands = ["render", "format", "expand", "markdown", "compile", "events", "check"];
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

    // Either kind of input becomes the same stream of events.
    let language = Language::standard();
    let kind = match from.as_deref() {
        Some(kind @ ("mt" | "md" | "mtb")) => kind,
        Some(other) => return Err(format!("--from takes mt, md or mtb, not `{other}`")),
        None if input.ends_with(".mtb") => "mtb",
        None if input.ends_with(".md") || input.ends_with(".markdown") => "md",
        None => "mt",
    };
    let doc;
    let mut source = None;
    if kind == "mtb" {
        doc = Some(Doc::from_bytes(&bytes).map_err(|e| format!("{input}: {e}"))?);
    } else {
        doc = None;
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("{input}: not valid UTF-8"))?;
        source = Some(text);
    }
    let events = |diagnostics| -> Box<dyn Iterator<Item = Event> + '_> {
        match (&doc, source.unwrap_or("")) {
            (Some(doc), _) => Box::new(language.process(doc.events(), diagnostics)),
            (None, text) if kind == "md" => {
                Box::new(language.process(markdown::Source::new(text), diagnostics))
            }
            (None, text) => Box::new(language.parse(text, diagnostics)),
        }
    };

    // Check the whole document first, so that every problem is reported and nothing is written
    // for a document which has any.  Reading it is cheap next to holding its output back.
    let diagnostics = Diagnostics::new();
    events(&diagnostics).for_each(drop);
    let problems = diagnostics.take();
    let lines = source.map(Lines::new);
    for problem in &problems {
        eprintln!("{}", problem.display(&input, lines.as_ref()));
    }
    if !problems.is_empty() || command == "check" {
        return Ok(problems.is_empty());
    }

    // A file is written under a temporary name and moved into place once it is complete.
    let temporary = output.as_ref().map(|path| format!("{path}.tmp"));
    let mut out: Box<dyn Write> = match &temporary {
        Some(path) => {
            let file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
            Box::new(BufWriter::new(file))
        }
        None => Box::new(BufWriter::new(std::io::stdout().lock())),
    };
    let events = events(&diagnostics);
    let written = match command.as_str() {
        "render" if fragment => html::render(events, language, &mut out).map_err(|e| e.to_string()),
        "render" => {
            html::render_page(events, language, &input, &mut out).map_err(|e| e.to_string())
        }
        "format" => format::write(events, language, &mut out).map_err(|e| e.to_string()),
        "expand" => longform::write(events, language, &mut out).map_err(|e| e.to_string()),
        "markdown" => match markdown::write(events, &mut out) {
            Ok(lost) => {
                for name in lost {
                    eprintln!("{input}: warning: MarkDown has no form for `%{name}`; only its contents were written");
                }
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        },
        "events" => write_events(events, &mut out).map_err(|e| e.to_string()),
        _ => ir::build(events)
            .map_err(|e| e.to_string())
            .and_then(|compiled| out.write_all(&compiled).map_err(|e| e.to_string())),
    };
    let written = written.and_then(|()| out.flush().map_err(|e| e.to_string()));
    drop(out);
    if let (Some(temporary), Some(path)) = (&temporary, &output) {
        if written.is_ok() {
            std::fs::rename(temporary, path).map_err(|e| format!("{path}: {e}"))?;
        } else {
            let _ = std::fs::remove_file(temporary);
        }
    }
    written.map(|()| true)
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
