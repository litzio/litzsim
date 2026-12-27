//! Two rows at one time are the left and right limits of that time (#532).
//! Every signal in the left row is evaluated from the inputs just before the
//! event, and every signal in the right row from the inputs just after it.
//! The expected values below are derived by hand from the block equations.
//!
//! The control circuits run on a 1/4 s grid, so grid times and most values are
//! exact in binary and compare without a tolerance.
use litzsim_core::{
    circuit::{Document, batch::Resistances},
    solver::{BranchPoint, simulate, simulate_observed},
    waves::{self, Waveform},
};
use serde_json::{Value, json};

#[path = "same_time_rows/circuits.rs"]
mod circuits;
mod wave;
use circuits::*;
use wave::column;

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
/// The default kernel narrows a natural switching time to this fraction of
/// the step (`ROOT_STEP_FRACTION` in the finite-switch kernel).
const ROOT_STEP_FRACTION: f64 = 1e-3;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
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

/// `AREA` integrates t with the rectangle rule and `SQUARE` integrates t² with
/// the trapezoidal rule. Both depend on how an interval is divided.
fn add_uneven_integrals(value: &mut Value) {
    value["parts"]["AREA"] = block(
        "integrator",
        json!({"initialValue": 0, "min": "-inf", "max": "inf"}),
    );
    value["parts"]["POWER"] = block("multiply", json!({"inputs": "**", "iconShape": "round"}));
    value["parts"]["SQUARE"] = block(
        "transferFunction",
        json!({"numerator": [1], "denominator": [1, 0]}),
    );
    let ramp = value["nets"]["ramp"].as_array_mut().unwrap();
    ramp.extend(["AREA.in", "POWER.in1", "POWER.in2"].map(Value::from));
    value["nets"]["power"] = json!(["POWER.out", "SQUARE.in"]);
}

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

fn rows_at(wave: &Waveform, time: f64) -> usize {
    wave.rows().filter(|row| row[0] == time).count()
}

fn run(value: &Value) -> Waveform {
    simulate(&document(value), || false).unwrap()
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
fn continuous_signal_has_one_value_at_each_time() {
    let wave = run(&circuit(json!({"RAMP": ramp(1.0)}), json!({})));
    let time_and_value: Vec<_> = wave.rows().map(|row| [row[0], row[1]]).collect();
    // t is continuous, so every row at time t holds t. No time has an event
    // before the 100 s corner, so no time has two rows.
    for [time, value] in &time_and_value {
        assert_eq!(value, time, "{time_and_value:?}");
    }
    assert!(time_and_value.is_sorted_by(|a, b| a[0] < b[0]));
    assert_eq!(time_and_value.len(), 7);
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
fn ramp_plus_sample_is_summed_on_each_side() {
    let wave = run(&ramp_and_samples());
    let read = |time, name| sides(&wave, time, name);
    // Left: 1 + 0. Right: 1 + 10.
    assert_eq!(
        ["RAMP_out", "ONE_out"].map(|name| read(1.0, name)),
        [[1.0, 1.0], [1.0, 11.0]]
    );
}

#[test]
fn cancelling_samples_leave_their_sum_continuous() {
    let wave = run(&ramp_and_samples());
    let read = |time, name| sides(&wave, time, name);
    // Left: 1 + 0 + 0. Right: 1 + 10 - 10. Both samples step, the sum does not.
    assert_eq!(read(1.0, "BOTH_out"), [1.0, 1.0]);
}

#[test]
fn limiter_hides_a_step_of_its_input() {
    let wave = run(&ramp_and_samples());
    let read = |time, name| sides(&wave, time, name);
    // The input steps from 1 to 11. Both sides lie above the 7/8 limit, which
    // the ramp reached inside the last grid interval.
    assert_eq!(
        ["ONE_out", "LIM_out"].map(|name| read(1.0, name)),
        [[1.0, 11.0], [0.875, 0.875]]
    );
}

#[test]
fn only_a_step_adds_a_second_row() {
    // The grid times from 0 to 3/2 s, and both samples at 1 s.
    let wave = run(&ramp_and_samples());
    let times: Vec<_> = wave.rows().map(|row| row[0]).collect();
    assert_eq!(times, [0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.25, 1.5]);
}

#[test]
fn sawtooth_resets_from_its_peak() {
    let wave = run(&sawtooth());
    let read = |time, name| sides(&wave, time, name);
    // One 1 Hz period from 0 to 1 resets at 1 s. The gain doubles each side.
    assert_eq!(
        ["SAW_out", "TWICE_out"].map(|name| read(1.0, name)),
        [[1.0, 0.0], [2.0, 0.0]]
    );
    assert_eq!(rows_at(&wave, 0.75), 1);
}

#[test]
fn angle_resets_from_its_upper_end() {
    let half = std::f64::consts::PI;
    for (range, reset, expected) in [
        ("zeroToTwoPi", 1.0, [2.0 * half, 0.0]),
        ("minusPiToPi", 0.5, [half, -half]),
    ] {
        let wave = run(&circuit(
            json!({
                "GND": {"type": "ground", "parameters": {}},
                "V": {"type": "sine", "parameters": {
                    "amplitude_V": 1, "frequency_Hz": 1, "phase_deg": 0, "thetaOutput": range
                }, "record": {"output": true}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "HALF": block("gain", json!({"gain": 0.5}))
            }),
            json!({
                "ground": ["GND.ref", "V.n", "R.n"], "supply": ["V.p", "R.p"],
                "theta": ["V.theta", "HALF.in"]
            }),
        ));
        assert_eq!(sides(&wave, reset, "V_theta"), expected);
        assert_eq!(
            sides(&wave, reset, "HALF_out"),
            expected.map(|angle| angle / 2.0)
        );
        assert_eq!(rows_at(&wave, reset + GRID), 1);
    }
}

fn sawtooth() -> Value {
    circuit(
        json!({
            "SAW": block("carrier", json!({
                "waveform": 1, "frequency_Hz": 1, "amplitude_pp": 1, "offset": 0.5, "phase_deg": 0
            })),
            "TWICE": block("gain", json!({"gain": 2}))
        }),
        json!({"saw": ["SAW.out", "TWICE.in"]}),
    )
}

#[test]
fn pi_steps_by_its_proportional_term_and_saturates() {
    let wave = run(&stepped_pis());
    let read = |time, name| sides(&wave, time, name);
    // kp = 8, ki = 1. The integral is 1/2 on both sides, so the output before
    // the limits is 8·1 + 1/2 = 8.5 and 8·3 + 1/2 = 24.5.
    // The PI integrates with the rectangle rule. For a rising input its error
    // is at most h·ki·(u(1⁺) - u(0)), whichever side of the step it reads.
    let rectangle = GRID * 3.0;
    let free = read(1.0, "FREE_out");
    let enters = read(1.0, "ENTERS_out");
    let cut = read(1.0, "CUT_out");
    println!("FREE {free:?}, ENTERS {enters:?}, CUT {cut:?}");
    // A limit between the two sides cuts the right one. A limit below both
    // sides hides the step.
    assert_eq!([enters[1], cut[1]], [10.0, 7.0]);
    assert_near(free, [8.5, 24.5], rectangle);
    assert_near(enters, [8.5, 10.0], rectangle);
    assert_eq!(cut, [7.0, 7.0]);
}

fn pi(max: Value) -> Value {
    block(
        "pi",
        json!({"kp": 8, "ki": 1, "initialIntegral": 0, "min": "-inf", "max": max}),
    )
}

fn stepped_pis() -> Value {
    ramp_with_step(json!({
        "FREE": pi(json!("inf")), "ENTERS": pi(json!(10)), "CUT": pi(json!(7))
    }))
}

#[test]
fn transfer_function_steps_by_its_direct_feedthrough() {
    let wave = run(&ramp_with_step(json!({"TF": lead()})));
    let read = |time, name| sides(&wave, time, name);
    // (4s + 1)/s = 4 + 1/s. The integral is 1/2 on both sides, so the output
    // is 4·1 + 1/2 = 4.5 and 4·3 + 1/2 = 12.5.
    // The trapezoidal rule is exact for the ramp. Reading u(1⁺) at the end of
    // the last interval adds at most h/2 times the step of 2.
    let trapezoid = GRID / 2.0 * 2.0;
    assert_near(read(1.0, "TF_out"), [4.5, 12.5], trapezoid);
}

#[test]
fn both_sides_share_the_accepted_integral() {
    // Closing at u(1-) = 1 gives 3/8 + 1/4 for PI and 1/2 for TF.
    let wave = run(&stepped_pis());
    assert_eq!(sides(&wave, 1.0, "FREE_out"), [8.625, 24.625]);
    assert_eq!(sides(&wave, 1.0, "ENTERS_out"), [8.625, 10.0]);
    assert_eq!(rows_at(&wave, 0.75), 1);
    let wave = run(&ramp_with_step(json!({"TF": lead()})));
    assert_eq!(sides(&wave, 1.0, "TF_out"), [4.5, 12.5]);
    assert_eq!(rows_at(&wave, 0.75), 1);
}

#[test]
fn a_later_step_preserves_the_left_state_and_samples() {
    let circuit = |step: f64| {
        let mut value = ramp_with_step(json!({
            "PI": pi(json!("inf")), "NINE": pi(json!(9)), "TF": lead(),
            "I": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"}))
        }));
        value["parts"]["STEP"]["parameters"]["after"] = json!(step);
        for id in ["PI", "NINE", "TF", "I"] {
            let sample = format!("Z{id}");
            value["parts"][&sample] = sampler(0.5, 180.0);
            value["nets"][format!("out{id}")] =
                json!([format!("{id}.out"), format!("{sample}.in")]);
        }
        run(&value)
    };
    let [flat, stepped] = [0.0, 2.0].map(circuit);
    // By hand: u(1⁻) = 1 and the integral from the left inputs is 5/8 for the
    // rectangle rule and 1/2 for the trapezoidal rule.
    let before = [8.625, 8.625, 4.5, 0.625];
    let accepted = [[8.625, 24.625], [8.625, 9.0], [4.5, 12.5], [0.625; 2]];
    // Add 3.25/4 to 5/8, or (3 + 3.25)/8 to 1/2 for TF.
    let following = [27.4375, 9.0, 14.28125, 1.4375];
    for (i, id) in ["PI", "NINE", "TF", "I"].into_iter().enumerate() {
        let sampled = |wave: &Waveform| sides(wave, 1.0, &format!("Z{id}_out"))[1];
        assert_eq!([sampled(&flat), sampled(&stepped)], [before[i]; 2], "{id}");
        // Without a step the three choices are one value.
        let name = format!("{id}_out");
        assert_eq!(sides(&flat, 1.0, &name), [before[i]; 2], "{id}");
        let values = sides(&stepped, 1.0, &name);
        assert_eq!(values, accepted[i], "{id}");
        assert_eq!(values[0], sampled(&stepped), "{id}: a causal left side");
        if id == "I" {
            assert_eq!(values[1] - before[i], 0.0);
        }
        // The next update starts again from the accepted state.
        let next = sides(&stepped, 1.25, &name);
        assert_eq!(next[0], next[1], "{id}");
        assert_eq!(next[1], following[i], "{id}");
    }
}

#[test]
fn releasing_the_pi_limit_reveals_the_integral_saved_before_the_step() {
    let mut value = ramp_with_step(json!({"PI": pi(json!(9))}));
    value["parts"]["RAMP"]["parameters"]["finalValue"] = json!(1);
    value["parts"]["DROP"] = block(
        "step",
        json!({"stepTime_s": 1.25, "before": 0, "after": -3}),
    );
    value["parts"]["U"] = sum("+++");
    value["nets"]["drop"] = json!(["DROP.out", "U.in3"]);
    value["parts"]["Z"] = sampler(0.5, 180.0);
    value["nets"]["pi"] = json!(["PI.out", "Z.in"]);
    let wave = run(&value);
    // At 1 s, 8 + 5/8 is accepted. At 1.25 s, 24 + 5/8 + 3/4 is refused.
    assert_eq!(sides(&wave, 1.0, "Z_out"), [0.0, 8.625]);
    assert_eq!(sides(&wave, 1.0, "PI_out"), [8.625, 9.0]);
    assert_eq!(sides(&wave, 1.25, "PI_out"), [9.0, 0.625]);
    assert_eq!(sides(&wave, 1.5, "PI_out"), [0.625; 2]);
}

#[test]
fn feedback_correction_precedes_the_step_and_next_prediction_uses_it() {
    let wave = run(&circuit(
        json!({
            "STEP": block("step", json!({"stepTime_s": 1, "before": 0, "after": 2})),
            "ERR": sum("+-"),
            "I": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"})),
            "Z": sampler(0.5, 180.0)
        }),
        json!({"step": ["STEP.out", "ERR.in1"], "error": ["ERR.out", "I.in"],
               "state": ["I.out", "ERR.in2", "Z.in"]}),
    ));
    // x' = step - x stays zero through 1 s, then predicts 1/2
    // and corrects to (2 + 1.5)/8 = 7/16.
    assert_eq!(sides(&wave, 1.0, "Z_out"), [0.0; 2]);
    assert_eq!(sides(&wave, 1.0, "I_out"), [0.; 2]);
    assert_eq!(sides(&wave, 1.25, "I_out"), [0.4375; 2]);
}

#[test]
fn feedback_direct_terms_see_the_step_without_advancing_either_integral() {
    let wave = run(&circuit(
        json!({
            "STEP": block("step", json!({"stepTime_s":1,"before":0,"after":2})),
            "ERR": sum("+-"),
            "PI": pi(json!(9)),
            "TF": lead(),
            "I": block("integrator", json!({"initialValue":0,"min":"-inf","max":"inf"}))
        }),
        json!({"s":["STEP.out","ERR.in1"],"e":["ERR.out","PI.in"],
               "p":["PI.out","TF.in"],"y":["TF.out","I.in"],"x":["I.out","ERR.in2"]}),
    ));
    // All integrals are zero. Only min(8·2, 9) and its direct gain 4 remain.
    assert_eq!(sides(&wave, 1., "PI_out"), [0., 9.]);
    assert_eq!(sides(&wave, 1., "TF_out"), [0., 36.]);
    assert_eq!(sides(&wave, 1., "I_out"), [0.; 2]);
}

#[test]
fn rejected_pi_candidate_is_visible_until_the_input_returns_to_zero() {
    for jump in [0.0, 1e-8] {
        let wave = run(&circuit(
            json!({
                "U": block("step", json!({"stepTime_s": 1, "before": 1, "after": 1.0 + jump})),
                "END": block("step", json!({"stepTime_s": 1.25, "before": 0, "after": -1.0 - jump})),
                "SUM": sum("++"),
                "PI": block("pi", json!({"kp": 1, "ki": 1, "initialIntegral": 0.9, "min": "-inf", "max": 2}))
            }),
            json!({"u": ["U.out", "SUM.in1"], "end": ["END.out", "SUM.in2"],
                   "error": ["SUM.out", "PI.in"]}),
        ));
        // Refuse 1 + 0.9 + 0.25. A changed input exposes 0.9 + (1 + jump).
        let right = if jump == 0.0 { 2.0 } else { 1.90000001 };
        assert_near(sides(&wave, 1.0, "PI_out"), [2.0, right], 1e-12);
        assert_eq!(sides(&wave, 1.25, "PI_out")[1], 0.9);
    }
}

#[test]
fn sensor_history_starts_the_next_trapezoid_with_the_post_switch_voltage() {
    let mut value = switched_ramp();
    value["parts"]["TF"] = block(
        "transferFunction",
        json!({"numerator": [1], "denominator": [1, 0]}),
    );
    value["nets"]["sense"] = json!(["VS.out", "Z.in", "TF.in"]);
    let wave = run(&value);
    let [on, off] = load_at_the_edge().map(|v| 3.0 * v);
    // The ramp reaches 1.5 times its edge voltage at the next grid point.
    // Both ends of the next trapezoid are off: the sensor rises from off to 1.5 * off.
    let area = 0.5 * on / 2.0;
    let next = area + GRID * (off + 1.5 * off) / 2.0;
    assert_near(sides(&wave, 0.5, "TF_out"), [area; 2], DIVIDER_ROUNDING_V);
    assert_near(sides(&wave, 0.75, "TF_out"), [next; 2], DIVIDER_ROUNDING_V);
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

/// The electrical solution of a gate edge has two sides, even where the stored
/// channels are equal on both. An edge that nothing stores and that switches
/// nothing leaves one row. The end of a run is no exception to either.
#[test]
fn the_end_of_a_run_follows_the_rule_of_every_other_time() {
    let gated = switched_ramp();
    let mut idle = gated.clone();
    idle["parts"]["Q"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 1000}});
    idle["nets"]["input"] = json!(["E.p", "Q.p"]);
    idle["nets"]["load"] = json!(["Q.n", "R.p", "VM.p", "VS.p"]);
    idle["nets"].as_object_mut().unwrap().remove("gate");
    for (mut value, count) in [(gated, 2), (idle, 1)] {
        for stop in [0.5, 1.5] {
            value["simulation"]["stopTime_s"] = json!(stop);
            let wave = waves::record_only(&["RAMP_out".to_owned()], || run(&value));
            assert_eq!(rows_at(&wave, 0.5), count, "stop at {stop} s");
            assert_eq!(sides(&wave, 0.5, "RAMP_out"), [0.5; 2]);
        }
    }
}

#[test]
fn sensor_reads_the_left_electrical_solution_in_the_left_row() {
    let wave = run(&switched_ramp());
    let read = |time, name| sides(&wave, time, name);
    let left = [read(0.5, "VS_out")[0], 3.0 * read(0.5, "VM_V")[0]];
    assert_near(
        left,
        [3.0 * load_at_the_edge()[0]; 2],
        3.0 * DIVIDER_ROUNDING_V,
    );
}

#[test]
fn sensor_reads_the_right_electrical_solution_in_the_right_row() {
    let wave = run(&switched_ramp());
    let read = |time, name| sides(&wave, time, name);
    let right = [read(0.5, "VS_out")[1], 3.0 * read(0.5, "VM_V")[1]];
    assert_near(
        right,
        [3.0 * load_at_the_edge()[1]; 2],
        3.0 * DIVIDER_ROUNDING_V,
    );
}

#[test]
fn controls_read_the_sensor_of_each_side() {
    // CONT reads the sensor itself and CLOCK the sample of it. LOOP is the
    // feedback loop y' = PI(VS - y).
    let mut value = switched_ramp();
    let gains = |ki: f64| {
        block(
            "pi",
            json!({"kp": 2, "ki": ki, "initialIntegral": 0, "min": "-inf", "max": "inf"}),
        )
    };
    value["parts"]["CONT"] = gains(1.0);
    value["parts"]["CLOCK"] = gains(0.0);
    value["parts"]["ERR"] = sum("+-");
    value["parts"]["LOOP"] = gains(1.0);
    value["parts"]["Y"] = block(
        "integrator",
        json!({"initialValue": 0, "min": "-inf", "max": "inf"}),
    );
    value["nets"]["sense"] = json!(["VS.out", "Z.in", "CONT.in", "ERR.in1"]);
    value["nets"]["held"] = json!(["Z.out", "CLOCK.in"]);
    value["nets"]["error"] = json!(["ERR.out", "LOOP.in"]);
    value["nets"]["rate"] = json!(["LOOP.out", "Y.in"]);
    value["nets"]["back"] = json!(["Y.out", "ERR.in2"]);
    let wave = run(&value);
    let read = |time, name| sides(&wave, time, name);
    // The integral over the two intervals is 1/4·(1/2 + 1) of the left value.
    let [left, right] = load_at_the_edge().map(|volts| 3.0 * volts);
    let integral = GRID * 1.5 * left;
    let expected = [2.0 * left + integral, 2.0 * right + integral];
    assert_near(read(0.5, "CONT_out"), expected, 1e-8);
    // The clocked PI holds what it computed from the sample before the edge.
    assert_near(read(0.5, "CLOCK_out"), [0.0, 2.0 * left], 1e-8);
    // The state of the loop has one value. Its PI steps by kp times the step
    // of the sensor.
    let state = read(0.5, "Y_out");
    assert_eq!(state[0], state[1]);
    let inner = read(0.5, "LOOP_out");
    assert_near([inner[1] - inner[0]; 2], [2.0 * (right - left); 2], 1e-8);
    assert_eq!(wave.kept_channels(), Some(vec![]));
}

fn switched_sensor() -> Value {
    circuit(
        json!({
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":1}},
            "Q":{"type":"timedSwitch","parameters":{"initiallyClosed":1,"switchTime_s":1}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1000}},
            "S":block("voltageSensor",json!({"gain":1})),
            "I":block("integrator",json!({"initialValue":0,"min":"-inf","max":"inf"})),
            "F":block("transferFunction",json!({"numerator":[1],"denominator":[1,0]}))
        }),
        json!({
            "g":["G.ref","V.n","R.n","S.n"], "v":["V.p","Q.p"],
            "r":["Q.n","S.p","R.p"], "s":["S.out","I.in","F.in"]
        }),
    )
}

#[test]
fn sensor_opens_the_next_interval_after_switching() {
    let wave = run(&switched_sensor());
    let a = 1000. / (1000. + SWITCH_ON_OHMS);
    let b = 1000. / (1000. + SWITCH_OFF_OHMS);
    assert_near(sides(&wave, 1., "S_out"), [a, b], 1e-12);
    for name in ["I_out", "F_out"] {
        assert_near(sides(&wave, 1., name), [a; 2], 1e-12);
        assert_near(sides(&wave, 1.25, name), [a + GRID * b; 2], 1e-12);
    }
    assert_near(
        sides(&wave, 1.25, "F_out"),
        sides(&wave, 1.25, "I_out"),
        1e-12,
    );
}

#[test]
fn switched_sensor_releases_the_pi_limit_in_the_right_row() {
    let mut value = switched_sensor();
    value["version"] = json!(35);
    value["parts"].as_object_mut().unwrap().remove("I");
    value["parts"]["PI"] = block(
        "pi",
        json!({"kp": 8, "ki": 2, "initialIntegral": 0, "min": "-inf", "max": 3}),
    );
    value["nets"]["s"] = json!(["S.out", "PI.in"]);
    value["nets"]["u"] = json!(["PI.out", "F.in"]);
    let wave = run(&value);
    // Every increment up to 1 s was refused. Opening Q leaves only the
    // proportional term, both in the record and at the start of F's interval.
    let sensor = 1000. / (1000. + SWITCH_OFF_OHMS);
    let right = 8. * sensor;
    assert_near(sides(&wave, 1., "PI_out"), [3., right], right * 1e-9);
    let area = 3. + right * GRID + sensor * GRID * GRID;
    assert_near(sides(&wave, 1.25, "F_out"), [area; 2], 1e-12);
}

#[test]
fn unrelated_switch_keeps_the_refused_pi_candidate_in_filter_history() {
    let mut value = switched_sensor();
    value["parts"]["ONE"] = block("constant", json!({"value": 1}));
    value["parts"]["PI"] = block(
        "pi",
        json!({"kp": 1, "ki": 1, "initialIntegral": 0.9, "min": "-inf", "max": 2}),
    );
    value["parts"]["H"] = block(
        "transferFunction",
        json!({"numerator": [1], "denominator": [1, 1]}),
    );
    value["nets"]["constant"] = json!(["ONE.out", "PI.in"]);
    value["nets"]["command"] = json!(["PI.out", "H.in"]);
    let wave = run(&value);
    // Each 0.25 increment is refused. Q opens at 1 s without changing PI.in,
    // so the filter still starts from the limited output 2, not 1 + 0.9.
    assert_eq!(sides(&wave, 1.0, "PI_out"), [2.0; 2]);
    // 9 y[k+1] = 7 y[k] + u[k] + u[k+1]. Only u[0] is 1.9.
    let first = (1.9 + 2.0) / 9.0;
    let fifth = 2.0 + (first - 2.0) * (7.0_f64 / 9.0).powi(4);
    assert_near(sides(&wave, 1.25, "H_out"), [fifth; 2], 1e-12);
}

#[test]
fn feedback_starts_from_the_new_voltage_and_the_corrected_state() {
    let mut value = switched_sensor();
    value["parts"]["ERR"] = sum("+-");
    value["nets"]["s"] = json!(["S.out", "ERR.in1", "F.in"]);
    value["nets"]["e"] = json!(["ERR.out", "I.in"]);
    value["nets"]["x"] = json!(["I.out", "ERR.in2"]);
    let wave = run(&value);
    let a = 1000. / (1000. + SWITCH_ON_OHMS);
    let b = 1000. / (1000. + SWITCH_OFF_OHMS);
    // x' = v - x. Predictor x+h(v-x), correction x+(h-h²/2)(v-x).
    let x = a * (1. - (25_f64 / 32.).powi(4));
    assert_near(sides(&wave, 1., "I_out"), [x; 2], 1e-12);
    assert_near(
        sides(&wave, 1.25, "I_out"),
        [x + 7. / 32. * (b - x); 2],
        1e-12,
    );
}

#[test]
fn sensor_history_does_not_relatch_the_sample_or_pwm() {
    let mut value = switched_sensor();
    value["parts"]["Z"] = sampler(0.5, 180.);
    value["parts"]["PWM"] = block("dutyPwm", json!({"frequency_Hz":1}));
    value["nets"]["s"] = json!(["S.out", "I.in", "F.in", "Z.in", "PWM.duty"]);
    let wave = run(&value);
    let a = 1000. / (1000. + SWITCH_ON_OHMS);
    // The 1 s command saw a. Relatching b would drop the gate before 1.25 s.
    assert_near(sides(&wave, 1.25, "Z_out"), [a; 2], 1e-12);
    assert_eq!(sides(&wave, 1.25, "PWM_out"), [1.; 2]);
    assert_near(
        sides(&wave, 1.25, "F_out"),
        [a + GRID * 1000. / (1000. + SWITCH_OFF_OHMS); 2],
        1e-12,
    );
}

#[test]
fn a_natural_edge_does_not_replace_the_starting_sensor_value() {
    let mut value = turn_on_circuit();
    value["parts"]["H"] = block(
        "transferFunction",
        json!({"numerator":[1],"denominator":[1,0]}),
    );
    value["nets"]["sensor"] = json!(["VS.out", "H.in"]);
    let wave = run(&value);
    let _ = turn_on_time(&wave);
    // VS = 3t. The diode edge at 0.6 must not replace the 0.5 s endpoint.
    assert_near(sides(&wave, 0.75, "H_out"), [1.5 * 0.75 * 0.75; 2], 1e-12);
}

/// `E` is t - 0.6 volts and drives a diode into 1 kΩ, so the diode turns on at
/// 0.6 s, between the grid times 1/2 and 3/4 s, without a control event.
/// `VS` reads the unrelated source `F` of t volts.
fn natural_turn_on() -> (Waveform, f64) {
    let wave = run(&turn_on_circuit());
    let turn_on = turn_on_time(&wave);
    (wave, turn_on)
}

fn turn_on_time(wave: &Waveform) -> f64 {
    let turn_on = wave
        .rows()
        .map(|row| row[0])
        .find(|&time| 0.5 < time && time < 0.75)
        .expect("a row at the diode turn-on");
    assert!((turn_on - 0.6).abs() <= 2.0 * GRID * ROOT_STEP_FRACTION);
    turn_on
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
fn natural_turn_on_reads_time_sources_and_sensors_at_its_own_time() {
    let (wave, time) = natural_turn_on();
    let read = |time, name| sides(&wave, time, name);
    // Nothing in the control graph steps, so both rows hold t, t - 0.6 and 3t.
    let values = ["RAMP_out", "SHIFT_out", "VS_out"].map(|name| read(time, name));
    let expected = [time, time - 0.6, 3.0 * time];
    println!("at {time} s: {values:?}");
    for (value, expected) in std::iter::zip(values, expected) {
        assert_near(value, [expected; 2], 1e-12);
    }
}

/// The updates at 1/4, 1/2 and 3/4 s give 1/4·(1/4 + 1/2 + 3/4) = 3/8 for t and
/// 1/4·(1/16 + 1/4 + 9/32) = 19/128 for t². One more update at `extra` changes
/// the first by (extra - 1/2)·(3/4 - extra) and the second by an eighth of that.
#[track_caller]
fn assert_no_extra_update(wave: &Waveform, extra: f64) {
    let missing = (extra - 0.5) * (0.75 - extra);
    assert!(missing > 0.01, "an extra update would show");
    for (name, value) in [("AREA_out", 0.375), ("SQUARE_out", 0.1484375)] {
        assert_eq!(sides(wave, 0.75, name), [value; 2]);
    }
}

#[test]
fn natural_turn_on_reads_the_states_at_its_own_time() {
    let mut value = turn_on_circuit();
    add_uneven_integrals(&mut value);
    let wave = run(&value);
    let time = turn_on_time(&wave);
    // The states are read at the turn-on from the update at 1/2 s.
    let read = |time, name| sides(&wave, time, name);
    let elapsed = time - 0.5;
    assert_eq!(read(time, "COUNT_out"), [0.5 + elapsed; 2]);
    assert_eq!(read(time, "AREA_out"), [0.1875 + time * elapsed; 2]);
    // The junction switched although no recorded output steps by more than the
    // diode current.
    assert_eq!(rows_at(&wave, time), 2);
    assert_no_extra_update(&wave, time);
}

#[test]
fn observation_captures_its_input_at_its_own_time() {
    let wave = run(&observation_between_grid_times());
    assert_eq!(sides(&wave, 0.625, "Z_out"), [0.0, 10.0]);
    assert_eq!(sides(&wave, 0.625, "T_out"), [0.0, 0.625]);

    // The sampler fires between integration ticks. Its two limits must
    // survive a recording start rounded one representable value higher.
    let mut circuit = observation_between_grid_times();
    circuit["simulation"]["outputStart_s"] = json!(0.625_f64.next_up());
    let tail = run(&circuit);
    assert_eq!(sides(&tail, 0.625, "Z_out"), [0.0, 10.0]);
}

#[test]
fn observation_reads_both_sides_at_its_own_time() {
    let wave = run(&observation_between_grid_times());
    let read = |time, name| sides(&wave, time, name);
    // Left: 5/8 + 0. Right: 5/8 + 10.
    assert_eq!(
        ["RAMP_out", "SUM_out"].map(|name| read(0.625, name)),
        [[0.625, 0.625], [0.625, 10.625]]
    );
}

#[test]
fn observation_reads_the_states_at_its_own_time() {
    // `Z` and `T` step at 5/8 s, and AGAIN captures t at 11/16 s.
    let mut value = observation_between_grid_times();
    add_uneven_integrals(&mut value);
    value["parts"]["AGAIN"] = sampler(0.5, 123.75);
    let ramp = value["nets"]["ramp"].as_array_mut().unwrap();
    ramp.push(json!("AGAIN.in"));
    let wave = run(&value);
    // The interval starts at the update at 1/2 s for both events.
    for time in [0.625, 0.6875] {
        let area = 0.1875 + time * (time - 0.5);
        assert_eq!(sides(&wave, time, "AREA_out"), [area; 2]);
    }
    assert_no_extra_update(&wave, 0.625);
}

#[test]
fn jumps_at_unlocated_times_add_no_event() {
    // Four outputs jump between the grid times 3/4 and 1 s: theta wraps at
    // 1 - 72/360 = 0.8 s, and at 7/8 s the integral of 1 wraps, the angle of
    // (-1, t - 7/8) goes from -π to π and sign(t - 7/8) goes from -1 to 1. The
    // solver does not search for these times. This test keeps that
    // approximation, and does not fix the values at 1 s.
    let wave = run(&unlocated_jumps());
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
fn every_row_of_a_regulator_solves_its_blocks() {
    // Both rows of a time hold t, the sensor of their own solution and the sum
    // of their own inputs, off the grid too.
    let wave = run(&regulator());
    let [mix, ramp, held, sensor, meter] =
        ["MIX_out", "RAMP_out", "OBS_out", "VS_out", "VC_V"].map(|name| column(&wave, name));
    for row in wave.rows() {
        assert_eq!(row[ramp], 1000.0 * row[0]);
        assert_eq!(row[mix], row[ramp] + row[held]);
        assert_eq!(row[sensor], row[meter]);
    }
    assert!(wave.rows().any(|row| !is_grid(row[0])));
    assert_eq!(wave.kept_channels(), Some(vec![]));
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
