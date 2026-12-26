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
#[path = "clocked_initial_output.rs"]
mod clocked_initial_output;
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
