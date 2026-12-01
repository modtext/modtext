use modtext::diagnostics::Lines;
use modtext::{html, ir, longform, Diagnostics, Doc, Event, Parser};
use std::io::{BufWriter, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
usage: modtext <command> <file> [-o <output>] [--fragment]

commands:
  render   format the document as HTML (--fragment omits the page wrapper)
  expand   print the document in expanded long form
  events   print the document's event stream
  compile  write the document as a flatbuffer IR (requires -o)
  check    report problems in the document and write nothing

<file> may be %Text source, a compiled .mtb IR, or - for source on stdin.
Problems are reported as file:line:column on stderr, and make the exit status 1.
With -o, nothing is written if there are problems.";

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
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(true);
            }
            "-o" | "--output" => output = Some(args.next().ok_or("-o needs a path")?),
            "--fragment" => fragment = true,
            _ if command.is_none() => command = Some(arg),
            _ if input.is_none() => input = Some(arg),
            _ => return Err(format!("unexpected argument `{arg}`\n\n{USAGE}")),
        }
    }
    let (Some(command), Some(input)) = (command, input) else {
        return Err(USAGE.to_string());
    };
    if !matches!(command.as_str(), "render" | "expand" | "events" | "compile" | "check") {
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
    let diagnostics = Diagnostics::new();
    let doc;
    let mut source = None;
    let events: Box<dyn Iterator<Item = Event>> = if input.ends_with(".mtb") {
        doc = Doc::from_bytes(&bytes).map_err(|e| format!("{input}: {e}"))?;
        Box::new(doc.events())
    } else {
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("{input}: not valid UTF-8"))?;
        source = Some(text);
        Box::new(Parser::new(text, &diagnostics))
    };

    // A file is written under a temporary name and only moved into place if all went well.
    let temporary = output.as_ref().map(|path| format!("{path}.tmp"));
    let mut out: Box<dyn Write> = match &temporary {
        Some(path) => {
            let file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
            Box::new(BufWriter::new(file))
        }
        None => Box::new(BufWriter::new(std::io::stdout().lock())),
    };
    let written = match command.as_str() {
        "render" if fragment => html::render(events, &mut out).map_err(|e| e.to_string()),
        "render" => html::render_page(events, &input, &mut out).map_err(|e| e.to_string()),
        "expand" => longform::write(events, &mut out).map_err(|e| e.to_string()),
        "events" => write_events(events, &mut out).map_err(|e| e.to_string()),
        "check" => {
            events.for_each(drop);
            Ok(())
        }
        _ => ir::build(events)
            .map_err(|e| e.to_string())
            .and_then(|compiled| out.write_all(&compiled).map_err(|e| e.to_string())),
    };
    let written = written.and_then(|()| out.flush().map_err(|e| e.to_string()));
    drop(out);

    let problems = diagnostics.take();
    let lines = source.map(Lines::new);
    for problem in &problems {
        eprintln!("{}", problem.display(&input, lines.as_ref()));
    }
    let clean = problems.is_empty() && written.is_ok();
    if let (Some(temporary), Some(path)) = (&temporary, &output) {
        if clean {
            std::fs::rename(temporary, path).map_err(|e| format!("{path}: {e}"))?;
        } else {
            let _ = std::fs::remove_file(temporary);
        }
    }
    written.map(|()| clean)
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
