//! Two rows at one time are the left and right limits of that time (#532).
//! Every signal in the left row is evaluated from the inputs just before the
//! event, and every signal in the right row from the inputs just after it.
//! The expected values below are derived by hand from the block equations.
//! Tests marked `#532` hold the rule that the recorder does not follow yet.
//!
//! The control circuits run on a 1/4 s grid, so grid times and most values are
//! exact in binary and compare without a tolerance.
use litzsim_core::{
    circuit::{Document, batch::Resistances},
    solver::{BranchPoint, simulate, simulate_observed},
    waves::{self, Waveform},
};
use serde_json::{Value, json};

mod wave;
use wave::column;

const GRID: f64 = 0.25;
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
/// The default kernel narrows a natural switching time to this fraction of
/// the step (`ROOT_STEP_FRACTION` in the finite-switch kernel).
const ROOT_STEP_FRACTION: f64 = 1e-3;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn block(kind: &str, parameters: Value) -> Value {
    json!({"type": kind, "parameters": parameters, "record": {"output": true}})
}

fn ramp(slope: f64) -> Value {
    block(
        "ramp",
        json!({"startTime_s": 0, "slope_per_s": slope, "finalValue": 100}),
    )
}

fn sum(inputs: &str) -> Value {
    block("sum", json!({"inputs": inputs, "iconShape": "round"}))
}

fn sampler(frequency: f64, phase_deg: f64) -> Value {
    block(
        "sampler",
        json!({"soc": {"mode": "fixed", "frequency_Hz": frequency, "phase_deg": phase_deg}}),
    )
}

fn circuit(parts: Value, nets: Value) -> Value {
    json!({
        "version": 32, "layout": {},
        "simulation": {"timeStep_s": GRID, "stopTime_s": 1.5},
        "parts": parts, "nets": nets
    })
}

fn run(value: &Value) -> Waveform {
    simulate(&document(value), || false).unwrap()
}

/// The left and right value of `name` at `time`. A single row is both.
#[track_caller]
fn sides(wave: &Waveform, time: f64, name: &str) -> [f64; 2] {
    let index = column(wave, name);
    let mut rows = wave.rows().filter(|row| row[0] == time);
    let left = rows.next().unwrap_or_else(|| panic!("no row at {time} s"));
    let right = rows.next_back().unwrap_or(left);
    [left[index], right[index]]
}

#[track_caller]
fn assert_near(actual: [f64; 2], expected: [f64; 2], tolerance: f64) {
    assert!(
        std::iter::zip(actual, expected).all(|(a, e)| (a - e).abs() <= tolerance),
        "left and right are {actual:?}, expected {expected:?} within {tolerance:e}"
    );
}

/// `RAMP` is t. `Z` holds 0 and captures the constant 10 at 1 s, and `W`
/// captures -10 at the same time.
fn ramp_and_samples() -> Value {
    circuit(
        json!({
            "RAMP": ramp(1.0),
            "TEN": block("constant", json!({"value": 10})),
            "NEG": block("constant", json!({"value": -10})),
            "Z": sampler(0.5, 180.0), "W": sampler(0.5, 180.0),
            "ONE": sum("++"), "BOTH": sum("+++"),
            "LIM": block("limiter", json!({"min": -100, "max": 0.875}))
        }),
        json!({
            "ramp": ["RAMP.out", "ONE.in1", "BOTH.in1"],
            "ten": ["TEN.out", "Z.in"], "neg": ["NEG.out", "W.in"],
            "z": ["Z.out", "ONE.in2", "BOTH.in2"], "w": ["W.out", "BOTH.in3"],
            "one": ["ONE.out", "LIM.in"]
        }),
    )
}

#[test]
#[ignore = "#532: a ramp gets a second row with its previous grid value (step 2)"]
fn continuous_signal_has_one_value_at_each_time() {
    // t is continuous, so every row at time t holds t. No time has an event
    // before the 100 s corner, so no time has two rows.
    let wave = run(&circuit(json!({"RAMP": ramp(1.0)}), json!({})));
    let time_and_value: Vec<_> = wave.rows().map(|row| [row[0], row[1]]).collect();
    for [time, value] in &time_and_value {
        assert_eq!(value, time, "{time_and_value:?}");
    }
    assert!(time_and_value.is_sorted_by(|a, b| a[0] < b[0]));
}

#[test]
fn held_outputs_step_at_their_own_event() {
    let mut value = ramp_and_samples();
    // CLOCKED inherits the 2 Hz ticks of SLOW. With kp = ki = 1 and the
    // nominal 1/2 s period: x = 0, 1/2, 1 at 0, 1/2, 1 s, so I = 0, 1/4, 3/4
    // and x + I = 0, 3/4, 7/4. The 3/4 s grid row lies between two ticks.
    value["parts"]["SLOW"] = sampler(2.0, 0.0);
    value["parts"]["CLOCKED"] = block(
        "pi",
        json!({"kp": 1, "ki": 1, "initialIntegral": 0, "min": "-inf", "max": "inf"}),
    );
    value["parts"]["STEP"] = block("step", json!({"stepTime_s": 1, "before": 2, "after": 5}));
    value["nets"]["ramp"]
        .as_array_mut()
        .unwrap()
        .push(json!("SLOW.in"));
    value["nets"]["slow"] = json!(["SLOW.out", "CLOCKED.in"]);
    let wave = run(&value);
    // The captured, computed and scheduled values keep the value before the
    // event in the left row. They are not evaluated again from left inputs.
    assert_eq!(sides(&wave, 1.0, "Z_out"), [0.0, 10.0]);
    assert_eq!(sides(&wave, 1.0, "W_out"), [0.0, -10.0]);
    assert_eq!(sides(&wave, 1.0, "STEP_out"), [2.0, 5.0]);
    assert_eq!(sides(&wave, 1.0, "SLOW_out"), [0.5, 1.0]);
    assert_eq!(sides(&wave, 0.75, "CLOCKED_out"), [0.75, 0.75]);
    assert_eq!(sides(&wave, 1.0, "CLOCKED_out"), [0.75, 1.75]);
}

#[test]
#[ignore = "#532: the left ramp and its sum are the values of the previous boundary (step 2)"]
fn ramp_plus_sample_is_summed_on_each_side() {
    // Left: 1 + 0. Right: 1 + 10.
    let wave = run(&ramp_and_samples());
    assert_eq!(
        ["RAMP_out", "ONE_out"].map(|name| sides(&wave, 1.0, name)),
        [[1.0, 1.0], [1.0, 11.0]]
    );
}

#[test]
#[ignore = "#532: the left sum is the value of the previous boundary (step 2)"]
fn cancelling_samples_leave_their_sum_continuous() {
    // Left: 1 + 0 + 0. Right: 1 + 10 - 10. Both samples step, the sum does not.
    let wave = run(&ramp_and_samples());
    assert_eq!(sides(&wave, 1.0, "BOTH_out"), [1.0, 1.0]);
}

#[test]
#[ignore = "#532: the left limiter output is the value of the previous boundary (step 2)"]
fn limiter_hides_a_step_of_its_input() {
    // The input steps from 1 to 11. Both sides lie above the 7/8 limit, which
    // the ramp reached inside the last grid interval.
    let wave = run(&ramp_and_samples());
    assert_eq!(
        ["ONE_out", "LIM_out"].map(|name| sides(&wave, 1.0, name)),
        [[1.0, 11.0], [0.875, 0.875]]
    );
}

#[test]
#[ignore = "#532: the left sawtooth is the value of the previous boundary (step 2)"]
fn sawtooth_resets_from_its_peak() {
    // One 1 Hz period from 0 to 1 resets at 1 s. The gain doubles each side.
    let wave = run(&circuit(
        json!({
            "SAW": block("carrier", json!({
                "waveform": 1, "frequency_Hz": 1, "amplitude_pp": 1, "offset": 0.5, "phase_deg": 0
            })),
            "TWICE": block("gain", json!({"gain": 2}))
        }),
        json!({"saw": ["SAW.out", "TWICE.in"]}),
    ));
    assert_eq!(
        ["SAW_out", "TWICE_out"].map(|name| sides(&wave, 1.0, name)),
        [[1.0, 0.0], [2.0, 0.0]]
    );
}

/// u(t) = t + 2·1(t ≥ 1) drives `parts`, so u(1⁻) = 1 and u(1⁺) = 3, and its
/// integral at 1 s is 1/2.
fn ramp_with_step(mut parts: Value) -> Value {
    let mut input = vec![json!("U.out")];
    input.extend(
        parts
            .as_object()
            .unwrap()
            .keys()
            .map(|id| json!(format!("{id}.in"))),
    );
    parts["RAMP"] = ramp(1.0);
    parts["STEP"] = block("step", json!({"stepTime_s": 1, "before": 0, "after": 2}));
    parts["U"] = sum("++");
    circuit(
        parts,
        json!({"ramp": ["RAMP.out", "U.in1"], "step": ["STEP.out", "U.in2"], "u": input}),
    )
}

#[test]
#[ignore = "#532: the left PI output is the value of the previous boundary (step 2)"]
fn pi_steps_by_its_proportional_term_and_saturates() {
    // kp = 8, ki = 1. The integral is 1/2 on both sides, so the output before
    // the limits is 8·1 + 1/2 = 8.5 and 8·3 + 1/2 = 24.5.
    let pi = |max: Value| {
        block(
            "pi",
            json!({"kp": 8, "ki": 1, "initialIntegral": 0, "min": "-inf", "max": max}),
        )
    };
    let wave = run(&ramp_with_step(json!({
        "FREE": pi(json!("inf")), "ENTERS": pi(json!(10)), "CUT": pi(json!(7))
    })));
    // The PI integrates with the rectangle rule. For a rising input its error
    // is at most h·ki·(u(1⁺) - u(0)), whichever side of the step it reads.
    let rectangle = GRID * 3.0;
    let free = sides(&wave, 1.0, "FREE_out");
    let enters = sides(&wave, 1.0, "ENTERS_out");
    let cut = sides(&wave, 1.0, "CUT_out");
    println!("FREE {free:?}, ENTERS {enters:?}, CUT {cut:?}");
    // A limit between the two sides cuts the right one. A limit below both
    // sides hides the step.
    assert_eq!([enters[1], cut[1]], [10.0, 7.0]);
    assert_near(free, [8.5, 24.5], rectangle);
    assert_near(enters, [8.5, 10.0], rectangle);
    assert_eq!(cut, [7.0, 7.0]);
}

#[test]
#[ignore = "#532: the left output is the value of the previous boundary (step 2)"]
fn transfer_function_steps_by_its_direct_feedthrough() {
    // (4s + 1)/s = 4 + 1/s. The integral is 1/2 on both sides, so the output
    // is 4·1 + 1/2 = 4.5 and 4·3 + 1/2 = 12.5.
    let wave = run(&ramp_with_step(json!({
        "TF": block("transferFunction", json!({"numerator": [4, 1], "denominator": [1, 0]}))
    })));
    // The trapezoidal rule is exact for the ramp. Reading u(1⁺) at the end of
    // the last interval adds at most h/2 times the step of 2.
    let trapezoid = GRID / 2.0 * 2.0;
    assert_near(sides(&wave, 1.0, "TF_out"), [4.5, 12.5], trapezoid);
}

/// `E` is 16·t volts. `Q` connects it to 1 kΩ until its PWM falls at 1/2 s.
/// `VM` measures the load, `VS` has a gain of 3 and `Z` samples `VS` at 1/2 s.
fn switched_ramp() -> Value {
    circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "RAMP": ramp(1.0),
            "E": {"type": "signalVoltage", "parameters": {"gain": 16}},
            "PWM": block("pwm", json!({"frequency_Hz": 1, "duty": 0.5})),
            "Q": {"type": "nmos", "parameters": {}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "VM": {"type": "voltmeter", "parameters": {}},
            "VS": block("voltageSensor", json!({"gain": 3})),
            "Z": sampler(1.0, 180.0)
        }),
        json!({
            "ground": ["GND.ref", "E.n", "R.n", "VM.n", "VS.n"],
            "command": ["RAMP.out", "E.in"], "input": ["E.p", "Q.d"],
            "load": ["Q.s", "R.p", "VM.p", "VS.p"],
            "gate": ["PWM.out", "Q.g"], "sense": ["VS.out", "Z.in"]
        }),
    )
}

/// The load voltage on each side of the 1/2 s edge. 16·(1/2) = 8 V divides
/// between the switch and the 1 kΩ load.
fn load_at_the_edge() -> [f64; 2] {
    [SWITCH_ON_OHMS, SWITCH_OFF_OHMS].map(|ohms| 8.0 * 1000.0 / (1000.0 + ohms))
}

/// Room for rounding in a solution whose resistances span twelve decades.
const DIVIDER_ROUNDING_V: f64 = 1e-9;

#[test]
fn sampler_captures_the_voltage_before_the_switch_opens() {
    let wave = run(&switched_ramp());
    let load = load_at_the_edge();
    assert_eq!(sides(&wave, 0.5, "PWM_out"), [1.0, 0.0]);
    assert_near(sides(&wave, 0.5, "VM_V"), load, DIVIDER_ROUNDING_V);
    // The meter falls to 0.8 mV while the sample keeps three times the
    // voltage before the edge.
    let captured = sides(&wave, 0.5, "Z_out");
    assert_near(captured, [0.0, 3.0 * load[0]], 3.0 * DIVIDER_ROUNDING_V);
    assert_eq!(captured[1], 3.0 * sides(&wave, 0.5, "VM_V")[0]);
}

#[test]
#[ignore = "#532: the left sensor output is the value of the previous boundary (step 2)"]
fn sensor_reads_the_left_electrical_solution_in_the_left_row() {
    let wave = run(&switched_ramp());
    let left = [
        sides(&wave, 0.5, "VS_out")[0],
        3.0 * sides(&wave, 0.5, "VM_V")[0],
    ];
    assert_near(
        left,
        [3.0 * load_at_the_edge()[0]; 2],
        3.0 * DIVIDER_ROUNDING_V,
    );
}

#[test]
#[ignore = "#532: the right sensor output is the value captured before the edge (step 2)"]
fn sensor_reads_the_right_electrical_solution_in_the_right_row() {
    let wave = run(&switched_ramp());
    let right = [
        sides(&wave, 0.5, "VS_out")[1],
        3.0 * sides(&wave, 0.5, "VM_V")[1],
    ];
    assert_near(
        right,
        [3.0 * load_at_the_edge()[1]; 2],
        3.0 * DIVIDER_ROUNDING_V,
    );
}

/// `E` is t - 0.6 volts and drives a diode into 1 kΩ, so the diode turns on at
/// 0.6 s, between the grid times 1/2 and 3/4 s, without a control event.
/// `VS` reads the unrelated source `F` of t volts.
fn natural_turn_on() -> (Waveform, f64) {
    let wave = run(&circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "RAMP": ramp(1.0),
            "LEVEL": block("constant", json!({"value": 0.6})),
            "SHIFT": sum("+-"),
            "E": {"type": "signalVoltage", "parameters": {}},
            "D": {"type": "diode", "parameters": {}, "record": {"current": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "F": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
            "RF": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "VS": block("voltageSensor", json!({"gain": 3})),
            "Z": sampler(2.0, 0.0),
            "ONE": block("constant", json!({"value": 1})),
            "COUNT": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"}))
        }),
        json!({
            "ground": ["GND.ref", "E.n", "R.n", "F.n", "RF.n", "VS.n"],
            "ramp": ["RAMP.out", "SHIFT.in1", "F.in", "Z.in"],
            "level": ["LEVEL.out", "SHIFT.in2"], "shift": ["SHIFT.out", "E.in"],
            "input": ["E.p", "D.a"], "load": ["D.k", "R.p"],
            "free": ["F.p", "RF.p", "VS.p"], "one": ["ONE.out", "COUNT.in"]
        }),
    ));
    let turn_on = wave
        .rows()
        .map(|row| row[0])
        .find(|&time| 0.5 < time && time < 0.75)
        .expect("a row at the diode turn-on");
    assert!((turn_on - 0.6).abs() <= 2.0 * GRID * ROOT_STEP_FRACTION);
    (wave, turn_on)
}

#[test]
fn natural_turn_on_advances_no_control() {
    let (wave, turn_on) = natural_turn_on();
    // Z captured t at 1/2 s and has its next tick at 1 s.
    assert_eq!(sides(&wave, turn_on, "Z_out"), [0.5, 0.5]);
    // The integral of 1 is t. An extra update at the turn-on would show here.
    for time in [0.5, 0.75, 1.0] {
        assert_eq!(sides(&wave, time, "COUNT_out")[1], time);
    }
    // The electrical rows belong to the turn-on itself.
    assert_near(sides(&wave, turn_on, "F_V"), [turn_on; 2], 1e-12);
    // At 3/4 s the diode carries 0.15 V over the load and its own resistance.
    let current = 0.15 / (1000.0 + SWITCH_ON_OHMS);
    assert_near(sides(&wave, 0.75, "D_A"), [current; 2], 1e-12);
}

#[test]
#[ignore = "#532: time sources and sensors keep the previous boundary's values at a natural switching (step 2)"]
fn natural_turn_on_reads_time_sources_and_sensors_at_its_own_time() {
    // Nothing in the control graph steps, so both rows hold t, t - 0.6 and 3t.
    let (wave, time) = natural_turn_on();
    let values = ["RAMP_out", "SHIFT_out", "VS_out"].map(|name| sides(&wave, time, name));
    let expected = [time, time - 0.6, 3.0 * time];
    println!("at {time} s: {values:?}");
    for (value, expected) in std::iter::zip(values, expected) {
        assert_near(value, [expected; 2], 1e-12);
    }
}

/// `Z` captures the constant 10 and `T` captures t at 5/8 s, halfway between
/// two grid times. Neither drives an electrical part, so the step is not split.
fn observation_between_grid_times() -> Waveform {
    run(&circuit(
        json!({
            "RAMP": ramp(1.0), "TEN": block("constant", json!({"value": 10})),
            "Z": sampler(0.5, 112.5), "T": sampler(0.5, 112.5), "SUM": sum("++")
        }),
        json!({
            "ramp": ["RAMP.out", "SUM.in1", "T.in"], "ten": ["TEN.out", "Z.in"],
            "z": ["Z.out", "SUM.in2"]
        }),
    ))
}

#[test]
fn observation_captures_its_input_at_its_own_time() {
    let wave = observation_between_grid_times();
    assert_eq!(sides(&wave, 0.625, "Z_out"), [0.0, 10.0]);
    assert_eq!(sides(&wave, 0.625, "T_out"), [0.0, 0.625]);
}

#[test]
#[ignore = "#532: the ramp and the left sum keep the previous boundary's values (step 2)"]
fn observation_reads_both_sides_at_its_own_time() {
    // Left: 5/8 + 0. Right: 5/8 + 10.
    let wave = observation_between_grid_times();
    assert_eq!(
        ["RAMP_out", "SUM_out"].map(|name| sides(&wave, 0.625, name)),
        [[0.625, 0.625], [0.625, 10.625]]
    );
}

#[test]
fn jumps_at_unlocated_times_add_no_event() {
    // Four outputs jump between the grid times 3/4 and 1 s: theta wraps at
    // 1 - 72/360 = 0.8 s, and at 7/8 s the integral of 1 wraps, the angle of
    // (-1, t - 7/8) goes from -π to π and sign(t - 7/8) goes from -1 to 1. The
    // solver does not search for these times. This test keeps that
    // approximation, and does not fix the values at 1 s.
    let wave = run(&circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "V": {"type": "sine", "parameters": {
                "amplitude_V": 1, "frequency_Hz": 1, "phase_deg": 72, "thetaOutput": "zeroToTwoPi"
            }, "record": {"output": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "ONE": block("constant", json!({"value": 1})),
            "I": block("integrator", json!({
                "initialValue": 0, "min": 0, "max": 0.875, "limitMode": "wrap"
            })),
            "RAMP": ramp(1.0), "LEVEL": block("constant", json!({"value": 0.875})),
            "Y": sum("+-"), "X": block("constant", json!({"value": -1})),
            "ANGLE": block("atan2", json!({})),
            "SIGN": block("mathFunction", json!({"inputCount": 1, "expression": "sign(x1)"}))
        }),
        json!({
            "ground": ["GND.ref", "V.n", "R.n"], "supply": ["V.p", "R.p"],
            "one": ["ONE.out", "I.in"], "ramp": ["RAMP.out", "Y.in1"],
            "level": ["LEVEL.out", "Y.in2"], "y": ["Y.out", "ANGLE.y", "SIGN.in1"], "x": ["X.out", "ANGLE.x"]
        }),
    ));
    assert!(wave.rows().all(|row| row[0] <= 0.75 || row[0] >= 1.0));
    let turn = std::f64::consts::TAU;
    let [theta, integral, angle] =
        ["V_theta", "I_out", "ANGLE_out"].map(|name| column(&wave, name));
    for row in wave.rows() {
        assert!((0.0..turn).contains(&row[theta]));
        assert!((0.0..0.875).contains(&row[integral]));
        assert!((-turn / 2.0..=turn / 2.0).contains(&row[angle]));
    }
    // Each output did jump: the first two fall and the others rise.
    let change = |name| sides(&wave, 1.25, name)[1] - sides(&wave, 0.5, name)[1];
    assert!(change("V_theta") < 0.0 && change("I_out") < 0.0);
    assert!(change("ANGLE_out") > turn / 2.0);
    assert_eq!(change("SIGN_out"), 2.0);
}

const STEP: f64 = 5e-7;

/// A closed-loop buck in discontinuous conduction. The 10 kHz sampler ticks
/// off the grid, a sampled PI sets the duty and the diode turns off by itself.
/// `OBS`, `MIX` and `SEEN` only observe the output.
fn regulator() -> Value {
    json!({
        "version": 32, "layout": {},
        "simulation": {"timeStep_s": STEP, "stopTime_s": 4000.0 * STEP},
        "parts": {
            "GND": {"type": "ground", "parameters": {}},
            "V1": {"type": "dc", "parameters": {"voltage_V": 5}},
            "Q1": {"type": "nmos", "parameters": {}, "record": {"current": true}},
            "D1": {"type": "diode", "parameters": {}, "record": {"current": true, "voltage": true}},
            "L1": {"type": "inductor", "parameters": {"inductance_H": 1e-3, "initialCurrent_A": 0},
                   "record": {"current": true}},
            "C1": {"type": "capacitor", "parameters": {"capacitance_F": 1e-5, "initialVoltage_V": 0}},
            "R1": {"type": "resistor", "parameters": {"resistance_ohm": 200}},
            "VC": {"type": "voltmeter", "parameters": {}},
            "VS": block("voltageSensor", json!({"gain": 1})),
            "ZOH": sampler(10e3, 37.0),
            "REF": block("constant", json!({"value": 2.5})),
            "ERR": sum("+-"),
            "PI": block("pi", json!({"kp": 0.025, "ki": 125, "initialIntegral": 0, "min": 0, "max": 1})),
            "PWM": block("dutyPwm", json!({"frequency_Hz": 10e3})),
            "RAMP": ramp(1000.0),
            "OBS": sampler(30e3, 100.0),
            "MIX": sum("++"),
            "LEVEL": block("constant", json!({"value": 1.25})),
            "SEEN": block("comparator", json!({}))
        },
        "nets": {
            "input": ["V1.p", "Q1.d"], "sw": ["Q1.s", "D1.k", "L1.p"],
            "output": ["L1.n", "C1.p", "R1.p", "VC.p", "VS.p"],
            "ground": ["GND.ref", "V1.n", "D1.a", "C1.n", "R1.n", "VC.n", "VS.n"],
            "sense": ["VS.out", "ZOH.in", "OBS.in", "SEEN.plus"],
            "feedback": ["ZOH.out", "ERR.in2"], "reference": ["REF.out", "ERR.in1"],
            "error": ["ERR.out", "PI.in"], "duty": ["PI.out", "PWM.duty"],
            "gate": ["PWM.out", "Q1.g"], "level": ["LEVEL.out", "SEEN.minus"],
            "ramp": ["RAMP.out", "MIX.in1"], "observed": ["OBS.out", "MIX.in2"]
        }
    })
}

/// The waveform and the time of every accepted boundary.
fn traced(value: &Value) -> (Waveform, Vec<f64>) {
    let mut times = Vec::new();
    let wave = simulate_observed(&document(value), |time| {
        times.push(time);
        false
    })
    .unwrap();
    (wave, times)
}

type Sides = (f64, [Vec<u64>; 2]);

/// The bits of the left and right values at each time, for the channels of
/// `names`. A single row is both sides, so an extra row without a change in
/// these channels compares equal.
fn limits(wave: &Waveform, names: &[String]) -> Vec<Sides> {
    let columns: Vec<_> = names.iter().map(|name| column(wave, name)).collect();
    let mut limits: Vec<Sides> = Vec::new();
    for row in wave.rows() {
        let bits: Vec<_> = columns.iter().map(|&i| row[i].to_bits()).collect();
        match limits.last_mut() {
            Some((time, [_, right])) if *time == row[0] => *right = bits,
            _ => limits.push((row[0], [bits.clone(), bits])),
        }
    }
    limits
}

fn names(wave: &Waveform) -> Vec<String> {
    wave.channels()[1..]
        .iter()
        .map(|channel| channel.name.clone())
        .collect()
}

fn rows(wave: &Waveform) -> Vec<Vec<u64>> {
    wave.rows()
        .map(|row| row.iter().map(|value| value.to_bits()).collect())
        .collect()
}

#[track_caller]
fn assert_limits(actual: &[Sides], expected: &[Sides]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in std::iter::zip(actual, expected) {
        assert_eq!(actual, expected, "at {} and {} s", actual.0, expected.0);
    }
}

/// Every time of `part` has the same two sides in `full`. `part` has a row at
/// each accepted time that has one in `full`. A restart expiry has none, and
/// whether an observation between accepted times adds a row is left free.
#[track_caller]
fn assert_contained(part: &[Sides], full: &[Sides], accepted: &[f64]) {
    let mut part = part.iter().peekable();
    for expected in full {
        let is_accepted = accepted
            .binary_search_by(|time| time.total_cmp(&expected.0))
            .is_ok();
        if let Some(actual) = part.next_if(|(time, _)| *time == expected.0) {
            assert_eq!(actual, expected, "at {} s", expected.0);
        } else {
            assert!(!is_accepted, "no row at the accepted {} s", expected.0);
        }
    }
    assert_eq!(part.next(), None, "a time without a row in the full record");
}

fn is_grid(time: f64) -> bool {
    (time - (time / STEP).round() * STEP).abs() <= 1e-9 * STEP
}

#[test]
fn recording_choices_keep_the_solution_samples_and_gate_times() {
    // Recording only selects what is stored of one computation, so all
    // comparisons here are exact.
    let full = regulator();
    let (all, accepted) = traced(&full);
    // The run holds what the comparison is about: samples and gate edges off
    // the grid, and the diode turning off with its current.
    let diode = column(&all, "D1_A");
    let zero_current = all
        .rows()
        .zip(all.rows().skip(1))
        .filter(|(a, b)| a[diode] > 1e-6 && b[diode].abs() <= 1e-6 && b[0] > a[0])
        .count();
    assert!(zero_current > 5, "{zero_current} diode turn-offs");
    assert!(accepted.iter().filter(|&&time| !is_grid(time)).count() > 40);

    // Compare the electrical channels and the PWM output without the other
    // recorded outputs, and then without the observing blocks themselves.
    let mut quiet = full.clone();
    for (id, part) in quiet["parts"].as_object_mut().unwrap() {
        if id != "PWM" && part["record"]["output"] == json!(true) {
            part.as_object_mut().unwrap().remove("record");
        }
    }
    let mut unobserved = quiet.clone();
    for id in ["OBS", "MIX", "SEEN", "RAMP", "LEVEL"] {
        unobserved["parts"].as_object_mut().unwrap().remove(id);
    }
    let nets = unobserved["nets"].as_object_mut().unwrap();
    for net in ["level", "ramp", "observed"] {
        nets.remove(net);
    }
    nets["sense"] = json!(["VS.out", "ZOH.in"]);
    for variant in [&quiet, &unobserved] {
        let (wave, times) = traced(variant);
        assert_eq!(times, accepted);
        let shared = names(&wave);
        assert_contained(&limits(&wave, &shared), &limits(&all, &shared), &accepted);
    }

    // The sampled value, the controller and the gate are the same when only
    // they are stored.
    let selected = ["ZOH_out", "PI_out", "PWM_out"].map(String::from);
    let (chosen, times) = waves::record_only(&selected, || traced(&full));
    assert_eq!(times, accepted);
    assert_eq!(names(&chosen).len(), selected.len());
    assert_contained(
        &limits(&chosen, &selected),
        &limits(&all, &selected),
        &accepted,
    );

    let channels = names(&all);
    let everything = limits(&all, &channels);
    // A coarse output grid stores the same two sides at its own times.
    let mut coarse = full.clone();
    let output = 8.0 * STEP;
    coarse["simulation"]["outputStep_s"] = json!(output);
    let (coarse, times) = traced(&coarse);
    assert_eq!(times, accepted);
    let stored: Vec<_> = everything
        .iter()
        .filter(|(time, _)| (time - (time / output).round() * output).abs() <= 1e-9 * STEP)
        .cloned()
        .collect();
    assert_limits(&limits(&coarse, &channels), &stored);

    // A later start drops the rows before it, on and off the grid.
    for start in [2000.0 * STEP, 2000.3 * STEP] {
        let mut late = full.clone();
        late["simulation"]["outputStart_s"] = json!(start);
        let (late, times) = traced(&late);
        assert_eq!(times, accepted);
        let stored: Vec<_> = everything
            .iter()
            .filter(|(time, _)| *time >= start)
            .cloned()
            .collect();
        assert_limits(&limits(&late, &channels), &stored);
    }
}

#[test]
fn earlier_stop_keeps_the_solution_up_to_the_stop() {
    let full = regulator();
    let (all, accepted) = traced(&full);
    let channels = names(&all);
    let everything = limits(&all, &channels);
    // A stop on the grid ends the same step, so the stop itself is exact too.
    // A stop inside a step solves a shorter last step, whose end is another
    // discrete solution. Only the times up to that step's start are exact.
    let last = 3000.0 * STEP;
    for stop in [last, 3000.5 * STEP] {
        let mut short = full.clone();
        short["simulation"]["stopTime_s"] = json!(stop);
        let (short, times) = traced(&short);
        assert_eq!(times.last(), Some(&stop));
        let before = |time: &f64| *time <= last;
        assert!(
            times
                .iter()
                .filter(|t| before(t))
                .eq(accepted.iter().filter(|t| before(t)))
        );
        let [short, long] = [&limits(&short, &channels), &everything].map(|limits| {
            limits
                .iter()
                .filter(|(time, _)| before(time))
                .cloned()
                .collect::<Vec<_>>()
        });
        assert_limits(&short, &long);
    }
}

#[test]
fn resumed_branch_repeats_the_whole_run() {
    let document = document(&regulator());
    let mut accepted = Vec::new();
    let all = simulate_observed(&document, |time| {
        accepted.push(time);
        false
    })
    .unwrap();
    // 2000 steps end on a PWM period start. 2461 end between two edges.
    for tick in [2000.0, 2461.0] {
        let until = tick * STEP;
        let mut times = Vec::new();
        let branch = BranchPoint::solve(&document, until, |time| {
            times.push(time);
            false
        })
        .unwrap();
        assert_eq!(times.last(), Some(&until));
        let (resumed, ..) = branch
            .resume(&Resistances::default(), &mut None, |time| {
                times.push(time);
                false
            })
            .unwrap();
        // The branch time is reported by both parts.
        times.dedup();
        assert_eq!(times, accepted);
        // Without a changed resistance the resumed run takes the same steps
        // from the same state, so every stored row is identical.
        assert!(rows(&resumed) == rows(&all), "branch at {until} s");
    }
}

#[test]
fn partial_publishing_keeps_the_rows() {
    let document = document(&regulator());
    let mut accepted = Vec::new();
    let all = simulate_observed(&document, |time| {
        accepted.push(time);
        false
    })
    .unwrap();
    let file = std::env::temp_dir().join(format!("litzsim-same-time-{}", std::process::id()));

    // Publishing at every boundary changes neither the boundaries nor a row.
    let mut times = Vec::new();
    let (wave, error) = waves::stream_staged(&file, |handle| {
        let mut published = false;
        let wave = simulate_observed(&document, |time| {
            times.push(time);
            published |= handle.written_time().is_some();
            handle.request_flush();
            false
        });
        assert!(published, "rows reach the file during the run");
        wave
    });
    assert!(error.is_none());
    waves::finish_staged(&file, &mut wave.unwrap()).unwrap();
    let published = waves::read(&file);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(times, accepted);
    assert!(rows(&published.unwrap()) == rows(&all));

    // A canceled run keeps complete pairs up to the last published time.
    let half = document.stop_time_s() / 2.0;
    let (written, _) = waves::stream_staged(&file, |handle| {
        let canceled = simulate_observed(&document, |time| {
            handle.request_flush();
            time > half
        });
        assert_eq!(canceled.unwrap_err().code, "simulationCanceled");
        handle.written_time().unwrap()
    });
    waves::finish_staged_until(&file, written).unwrap();
    let kept = waves::read(&file);
    std::fs::remove_file(&file).unwrap();
    assert!(written > half - 10.0 * STEP);
    let mut expected = rows(&all);
    expected.retain(|row| f64::from_bits(row[0]) <= written);
    assert!(rows(&kept.unwrap()) == expected);
}
