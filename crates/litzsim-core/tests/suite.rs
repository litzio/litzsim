// Every integration test file of the core, built as one executable by `litzsim-core-tests`.
// `scripts/lint.mjs` fails when a test file in this folder is missing here.
#[path = "ac_injection.rs"]
mod ac_injection;
#[path = "analog_control.rs"]
mod analog_control;
#[path = "buck_dual_loop.rs"]
mod buck_dual_loop;
#[path = "clarke_park.rs"]
mod clarke_park;
#[path = "cllc_esr.rs"]
mod cllc_esr;
#[path = "control_feedback.rs"]
mod control_feedback;
#[path = "digital_pwm.rs"]
mod digital_pwm;
#[path = "divide.rs"]
mod divide;
#[path = "engine_benchmarks.rs"]
mod engine_benchmarks;
#[path = "finite_switch.rs"]
mod finite_switch;
#[path = "first_solve.rs"]
mod first_solve;
#[path = "inductor_cutsets.rs"]
mod inductor_cutsets;
#[path = "initial_state.rs"]
mod initial_state;
#[path = "limit_report.rs"]
mod limit_report;
#[path = "logic_gates.rs"]
mod logic_gates;
#[path = "math_function.rs"]
mod math_function;
#[path = "moved_terminals.rs"]
mod moved_terminals;
#[path = "natural_switching.rs"]
mod natural_switching;
#[path = "not_gate.rs"]
mod not_gate;
#[path = "phase_shift_pwm.rs"]
mod phase_shift_pwm;
#[path = "product_block.rs"]
mod product_block;
#[path = "psim_reference.rs"]
mod psim_reference;
#[path = "reference_solver.rs"]
mod reference_solver;
#[path = "same_time_rows.rs"]
mod same_time_rows;
#[path = "sine_phase.rs"]
mod sine_phase;
#[path = "solver.rs"]
mod solver;
#[path = "step.rs"]
mod step;
#[path = "subcircuit.rs"]
mod subcircuit;
#[path = "subcircuit_clock.rs"]
mod subcircuit_clock;
#[path = "totem_pole.rs"]
mod totem_pole;
#[path = "transfer_function.rs"]
mod transfer_function;
#[path = "trig_blocks.rs"]
mod trig_blocks;
#[path = "variables.rs"]
mod variables;

use litzsim_core::circuit::Document;

fn document(value: &serde_json::Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn document_via_string(value: &serde_json::Value) -> Document {
    Document::from_bytes(value.to_string().as_bytes()).unwrap()
}

fn pulse_edges(
    mut case: serde_json::Value,
    signal: &str,
    steps: [f64; 2],
    gate_current: Option<&str>,
    expected: [(f64, f64); 2],
) {
    use litzsim_core::{circuit::Document, solver::simulate_with_details};
    for method in ["backwardEuler", "trapezoidal"] {
        let mut reference = expected;
        for step in steps {
            case["simulation"]["integrationMethod"] = serde_json::json!(method);
            case["simulation"]["timeStep_s"] = serde_json::json!(step);
            let doc = Document::from_bytes(&serde_json::to_vec(&case).unwrap()).unwrap();
            let (wave, warnings, applied) = simulate_with_details(&doc, |_| false).unwrap();
            assert!(warnings.is_empty());
            assert_eq!(applied.applied_s, step);
            let column = |name: &str| wave.channels().iter().position(|c| c.name == name).unwrap();
            let output = column(signal);
            let current = gate_current.map(column);
            let mut level = wave.rows().next().unwrap()[output];
            let mut edges = Vec::new();
            let mut peak = 0.0_f64;
            for row in wave.rows() {
                if level != row[output] {
                    level = row[output];
                    edges.push((row[0], level));
                }
                if let Some(i) = current {
                    peak = peak.max(row[i]);
                }
            }
            if current.is_some() {
                assert!((peak - 10. / (10. + 1e-5)).abs() <= 1e-9);
            }
            assert_eq!(edges.len(), 2, "{method} {step}: {edges:?}");
            for (i, &(time, value)) in edges.iter().enumerate() {
                assert_eq!(value, expected[i].1);
                assert!((time - expected[i].0).abs() <= 1e-12);
                assert!((time - reference[i].0).abs() <= 1e-12);
                reference[i] = (time, value);
            }
        }
    }
}
