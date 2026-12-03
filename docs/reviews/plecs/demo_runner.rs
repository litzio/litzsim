use litzsim_core::{circuit, solver, waves};
use std::{env, path::Path};

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [method, input, output] = args.as_slice() else {
        panic!("usage: plecs-demo-runner be|trap INPUT OUTPUT");
    };
    let method = match method.to_str() {
        Some("be") => solver::IntegrationMethod::BackwardEuler,
        Some("trap") => solver::IntegrationMethod::Trapezoidal,
        _ => panic!("expected be or trap"),
    };
    let opened = circuit::open(Path::new(input)).expect("open circuit");
    let (wave, warnings, _, _) =
        solver::simulate_for_method(&opened.document, method, false, |_| false)
            .expect("simulate circuit");
    for warning in warnings {
        eprintln!("{warning:?}");
    }
    waves::write(Path::new(output), &wave).expect("write waveform");
}
