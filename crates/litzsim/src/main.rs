mod commands;
mod help;
mod runs;

use serde_json::json;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

fn serve(input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut runs = runs::Runs::default();
    for line in input.lines() {
        let response = commands::serve_request(&mut runs, &line?);
        writeln!(output, "{}", serde_json::to_string(&response)?)?;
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
        [mode, path, flags @ ..] if mode == "_supervise" || mode == "_solve" => {
            let (owned, flags) = match flags {
                [flag, rest @ ..] if mode == "_supervise" && flag == "--owned" => (true, rest),
                _ => (false, flags),
            };
            let kernel = match commands::run_options(flags) {
                Ok(kernel) => kernel,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            };
            if mode == "_supervise" {
                if let Err(error) = runs::supervise(path.as_ref(), owned, kernel) {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            } else if !runs::solve(path.as_ref(), kernel) {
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
