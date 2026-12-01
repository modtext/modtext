use modtext::{html, ir, longform, Doc, Event, Parser};
use std::io::{BufWriter, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
usage: modtext <command> <file> [-o <output>] [--fragment]

commands:
  render   format the document as HTML (--fragment omits the page wrapper)
  expand   print the document in expanded long form
  events   print the document's event stream
  compile  write the document as a flatbuffer IR (requires -o)

<file> may be %Text source, a compiled .mtb IR, or - for source on stdin.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("modtext: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut command = None;
    let mut input = None;
    let mut output = None;
    let mut fragment = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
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
    if !matches!(command.as_str(), "render" | "expand" | "events" | "compile") {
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
    let doc;
    let events: Box<dyn Iterator<Item = Event>> = if input.ends_with(".mtb") {
        doc = Doc::from_bytes(&bytes).map_err(|e| format!("{input}: {e}"))?;
        Box::new(doc.events())
    } else {
        let source = std::str::from_utf8(&bytes).map_err(|_| format!("{input}: not valid UTF-8"))?;
        Box::new(Parser::new(source))
    };

    // Render into memory when writing a file, so a failed render leaves no partial file.
    let mut buffer = Vec::new();
    let stdout = std::io::stdout();
    let mut out: Box<dyn Write> = match output {
        Some(_) => Box::new(&mut buffer),
        None => Box::new(BufWriter::new(stdout.lock())),
    };
    match command.as_str() {
        "render" if fragment => html::render(events, &mut out).map_err(|e| e.to_string())?,
        "render" => html::render_page(events, &input, &mut out).map_err(|e| e.to_string())?,
        "expand" => longform::write(events, &mut out).map_err(|e| e.to_string())?,
        "events" => {
            let mut depth = 0usize;
            for event in events {
                if event == Event::End {
                    depth = depth.saturating_sub(1);
                }
                writeln!(out, "{:indent$}{event:?}", "", indent = depth * 2)
                    .map_err(|e| e.to_string())?;
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
        }
        _ => {
            let compiled = ir::build(events).map_err(|e| e.to_string())?;
            out.write_all(&compiled).map_err(|e| e.to_string())?;
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    if let Some(path) = output {
        std::fs::write(&path, buffer).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}
