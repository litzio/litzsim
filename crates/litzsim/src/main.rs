mod commands;
mod help;
mod plot;
mod runs;
mod schematic;
mod svg;

use serde_json::json;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

fn serve(input: impl BufRead, output: impl Write) -> io::Result<()> {
    runs::capture_executable();
    let mut output = io::BufWriter::with_capacity(64 * 1024, output);
    let mut runs = runs::Runs::default();
    for line in input.lines() {
        let response = commands::serve_request(&mut runs, &line?);
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {
            help::print(None);
        }
        [flag] if flag == "--help" || flag == "-h" => {
            help::print(None);
        }
        [cmd, flag] if (flag == "--help" || flag == "-h") && help::print(Some(cmd)) => {}
        [flag] if flag == "--version" => println!("litzsim {}", litzsim_core::VERSION),
        [mode, path] if mode == "_supervise" => {
            if let Err(error) = runs::supervise(path.as_ref(), false) {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        }
        [mode, path, flag] if mode == "_supervise" && flag == "--owned" => {
            if let Err(error) = runs::supervise(path.as_ref(), true) {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        }
        [mode, path] if mode == "_solve" => {
            if !runs::solve(path.as_ref()) {
                return ExitCode::FAILURE;
            }
        }
        [mode] if mode == "serve" => {
            if let Err(error) = serve(io::stdin().lock(), io::stdout().lock()) {
                eprintln!("LitzSim I/O error: {error}");
                return ExitCode::FAILURE;
            }
        }
        _ => {
            let response = commands::file_command(&args)
                .unwrap_or_else(|error| json!({ "ok": false, "error": error }));
            println!("{response}");
            if response["ok"] != true {
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
