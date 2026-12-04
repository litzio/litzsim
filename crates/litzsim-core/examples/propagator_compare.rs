use litzsim_core::{circuit, solver, waves};
use std::{env, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let [method, input, output, repeat, instrument] = args.as_slice() else {
        panic!("usage: propagator_compare be|trap|exp|pade INPUT OUTPUT REPEAT 0|1");
    };
    let repeat: usize = repeat.parse().expect("positive repeat");
    let instrument = match instrument.as_str() {
        "0" => false,
        "1" => true,
        _ => panic!("instrument must be 0 or 1"),
    };
    assert!(repeat > 0);
    for iteration in 0..repeat {
        let opened = circuit::open(Path::new(input)).expect("open circuit");
        match solver::simulate_propagator_spike(&opened.document, method, instrument) {
            Ok((wave, info)) => {
                let last = iteration + 1 == repeat;
                let path = if last {
                    Path::new(output).to_owned()
                } else {
                    Path::new(output).with_extension(format!("{iteration}.wv"))
                };
                waves::write(&path, &wave).expect("write waveform");
                if last {
                    println!("{info}");
                }
            }
            Err(error) => {
                println!("{}", serde_json::to_string(&error).unwrap());
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
