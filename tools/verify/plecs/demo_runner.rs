use litzsim_core::{circuit, solver, waves};
use std::{env, path::Path};

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [input, output] = args.as_slice() else {
        panic!("usage: plecs-demo-runner INPUT OUTPUT");
    };
    let opened = circuit::open(Path::new(input)).expect("open circuit");
    let (wave, warnings) =
        solver::simulate_with_warnings(&opened.document, |_| false).expect("simulate circuit");
    for warning in warnings {
        eprintln!("{warning:?}");
    }
    waves::write(Path::new(output), &wave).expect("write waveform");
}
