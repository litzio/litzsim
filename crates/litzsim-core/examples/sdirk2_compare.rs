use litzsim_core::{circuit, solver, waves};
use std::{env, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [method, input, output, audit @ ..] = args.as_slice() else {
        panic!("usage: sdirk2_compare be|trap|sdirk2 INPUT OUTPUT [--audit]");
    };
    let method = match method.to_str() {
        Some("be") => solver::IntegrationMethod::BackwardEuler,
        Some("trap") => solver::IntegrationMethod::Trapezoidal,
        Some("sdirk2") => solver::IntegrationMethod::Sdirk2,
        _ => panic!("expected be, trap, or sdirk2"),
    };
    let audit = match audit {
        [] => false,
        [flag] if flag == "--audit" => true,
        _ => panic!("expected --audit"),
    };
    let opened = circuit::open(Path::new(input)).expect("open circuit");
    match solver::simulate_for_method(&opened.document, method, audit, |_| false) {
        Ok((wave, warnings, step, audit)) => {
            waves::write(Path::new(output), &wave).expect("write waveform");
            println!(
                "{}",
                serde_json::json!({"audit": audit, "step": step, "warnings": warnings})
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!(
                "{}",
                serde_json::to_string(&error).expect("serialize diagnostic")
            );
            ExitCode::FAILURE
        }
    }
}
