//! Why a recorded output keeps its former values (#532). Each circuit runs as
//! usual, and again with both sides evaluated at every boundary. The rows and the
//! reasons have to agree, and every update has to repeat.
use super::boundary_trace::with_sides;
use super::control::sides::KeptReason::{self, *};
use super::{BranchPoint, simulate, simulate_observed};
use crate::circuit::{Document, batch::Resistances};
use crate::waves::{Waveform, record_only};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[path = "../../tests/same_time_rows/circuits.rs"]
mod circuits;
use circuits::*;

type Kept = Option<KeptReason>;
const JUMP: Kept = Some(UnlocatedJump);

struct Observed {
    wave: Waveform,
    kept: BTreeMap<(u64, usize), Kept>,
    /// The first column of a control output.
    first: usize,
    reproduced: u64,
}

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn rows(wave: &Waveform) -> Vec<Vec<u64>> {
    let bits = |row: &[f64]| row.iter().map(|value| value.to_bits()).collect();
    wave.rows().map(bits).collect()
}

#[track_caller]
fn observe(value: &Value) -> Observed {
    observe_with(&document(value), |run| run())
}

#[track_caller]
fn observe_with(
    document: &Document,
    scope: impl Fn(&mut dyn FnMut() -> Waveform) -> Waveform,
) -> Observed {
    let [(plain, usual, before), (wave, full, times)] = [false, true].map(|exhaustive| {
        let mut times = Vec::new();
        let mut run = || {
            let observe = |time: f64| {
                times.push(time.to_bits());
                false
            };
            simulate_observed(document, observe).unwrap()
        };
        let (wave, sides) = with_sides(exhaustive, || scope(&mut run));
        (wave, sides, times)
    });
    assert!(rows(&plain) == rows(&wave) && before == times);
    assert_eq!(usual.kept, full.kept);
    assert_eq!(full.mismatched, 0);

    let outputs = full.kept.keys().map(|&(_, output)| output + 1).max();
    let first = wave.channels().len() - outputs.unwrap_or(0);
    let mut names: Vec<_> = full
        .kept
        .iter()
        .filter(|(_, kept)| kept.is_some())
        .collect();
    names.sort_by_key(|((_, output), _)| *output);
    names.dedup_by_key(|((_, output), _)| *output);
    let name =
        |((_, output), _): &(&(u64, usize), &Kept)| &wave.channels()[first + output].name[..];
    let names: Vec<_> = names.iter().map(name).collect();
    assert_eq!(wave.kept_channels(), Some(names.clone()));
    assert_eq!(plain.kept_channels(), Some(names));
    Observed {
        kept: full.kept,
        first,
        reproduced: full.reproduced,
        wave,
    }
}

impl Observed {
    /// The left and right row of `time`. A single row is both.
    #[track_caller]
    fn sides(&self, time: f64) -> [&[f64]; 2] {
        let mut rows = self.wave.rows().filter(|row| row[0] == time);
        let left = rows.next().unwrap_or_else(|| panic!("no row at {time} s"));
        let right = rows.next().unwrap_or(left);
        assert!(rows.next().is_none(), "three rows at {time} s");
        [left, right]
    }

    fn rows_at(&self, time: f64) -> usize {
        self.wave.rows().filter(|row| row[0] == time).count()
    }

    #[track_caller]
    fn read(&self, time: f64, name: &str) -> ([f64; 2], Kept) {
        let mut channels = self.wave.channels().iter();
        let column = channels.position(|channel| channel.name == name).unwrap();
        let kept = self.kept[&(time.to_bits(), column - self.first)];
        (self.sides(time).map(|row| row[column]), kept)
    }

    #[track_caller]
    fn reasons<const N: usize>(&self, times: [f64; N], name: &str) -> [Kept; N] {
        times.map(|time| self.read(time, name).1)
    }

    /// The first time after `start`.
    fn time_after(&self, start: f64) -> f64 {
        let mut times = self.wave.rows().map(|row| row[0]);
        times.find(|&time| time > start).unwrap()
    }
}

fn integrator() -> Value {
    block(
        "integrator",
        json!({"initialValue": 0, "min": "-inf", "max": "inf"}),
    )
}

fn connect(value: &mut Value, net: &str, pins: &[&str]) {
    let net = value["nets"][net].as_array_mut().unwrap();
    net.extend(pins.iter().map(|&pin| Value::from(pin)));
}

/// `MIX` is sign(t - 7/8) + t. `NEXT` integrates the wrapped integral, `SEEN`
/// samples `MIX`, `AFTER` adds the sample to t and `PROBE` reads `MIX`.
fn behind_unlocated_jumps() -> Value {
    let mut value = unlocated_jumps();
    value["parts"]["MIX"] = sum("++");
    value["parts"]["NEXT"] = integrator();
    value["parts"]["SEEN"] = sampler(1.0, 0.0);
    value["parts"]["AFTER"] = sum("++");
    value["parts"]["PROBE"] = json!({"type": "voltageProbe", "parameters": {}});
    value["nets"]["sign"] = json!(["SIGN.out", "MIX.in1"]);
    connect(&mut value, "ramp", &["MIX.in2", "AFTER.in1"]);
    value["nets"]["integral"] = json!(["I.out", "NEXT.in"]);
    value["nets"]["mix"] = json!(["MIX.out", "SEEN.in", "PROBE.p"]);
    value["nets"]["seen"] = json!(["SEEN.out", "AFTER.in2"]);
    value
}

#[test]
fn unlocated_jumps_keep_the_former_values() {
    let mut value = behind_unlocated_jumps();
    let observed = observe(&value);
    for (name, kept) in [
        // Theta wraps at 0.8 s and the integral at 7/8 s. Both are certain
        // again at the next stored time.
        ("V_theta", [None, JUMP, None]),
        ("I_out", [None, JUMP, None]),
        // No later time removes the jump from what NEXT has integrated.
        ("NEXT_out", [None, JUMP, JUMP]),
        // The solver does not search for the branches of these blocks at all.
        ("ANGLE_out", [JUMP; 3]),
        ("SIGN_out", [JUMP; 3]),
        ("MIX_out", [JUMP; 3]),
        ("PROBE", [JUMP; 3]),
        // The mark ends at a value that the solver really published.
        ("SEEN_out", [None; 3]),
        ("AFTER_out", [None; 3]),
    ] {
        assert_eq!(observed.reasons([0.75, 1.0, 1.25], name), kept, "{name}");
    }
    // The former rule repeats [-1 + 3/4, 1 + 1] at 1 s. Reading t again on the
    // left would give 0. At 3/4 s only such an output differs.
    assert_eq!(observed.read(1.0, "MIX_out").0, [-0.25, 2.0]);
    assert_eq!(observed.read(0.75, "MIX_out").0, [-0.5, -0.25]);
    // A jump in a part of the run that is not stored still marks the state, and
    // so does one between two stored times.
    let mut late = value.clone();
    late["simulation"]["outputStart_s"] = json!(1.25);
    let late = observe(&late);
    assert_eq!(late.wave.rows().next().unwrap()[0], 1.25);
    assert_eq!(late.reasons([1.25, 1.5], "NEXT_out"), [JUMP; 2]);
    value["simulation"]["outputStep_s"] = json!(0.5);
    let coarse = observe(&value);
    assert_eq!(
        coarse.reasons([0.5, 1.0, 1.5], "V_theta"),
        [None, JUMP, None]
    );
    assert_eq!(
        coarse.reasons([0.5, 1.0, 1.5], "NEXT_out"),
        [None, JUMP, JUMP]
    );
}

/// `P` falls at 1/8 s, between two grid times, and drives nothing.
fn unstored_observation(mut parts: Value, nets: Value, stop: f64) -> Value {
    parts["P"] = json!({"type": "pwm", "parameters": {"frequency_Hz": 4, "duty": 0.5}});
    let mut value = circuit(parts, nets);
    value["simulation"] = json!({"timeStep_s": GRID, "stopTime_s": stop, "outputStep_s": GRID});
    value
}

fn wrapped(maximum: f64) -> Value {
    json!({"type": "integrator", "parameters": {
        "initialValue": 0, "min": 0, "max": maximum, "limitMode": "wrap"
    }})
}

#[test]
fn a_wrap_seen_only_between_stored_times_marks_the_next_one() {
    // R = 12·t, and I integrates sin(R) from the last update. The observation at
    // 1/8 s reads 1/8·sin(3/2) = 0.1247 and wraps at 0.1. The update at 1/4 s
    // reads 1/4·sin(3) = 0.0353 and does not. The step between the two is no
    // proof of a jump, so Y = R + I keeps both former values.
    let mut slope = ramp(12.0);
    slope["parameters"]["finalValue"] = json!(3);
    slope.as_object_mut().unwrap().remove("record");
    let observed = observe(&unstored_observation(
        json!({
            "R": slope, "U": {"type": "sin", "parameters": {}}, "I": wrapped(0.1), "Y": sum("++")
        }),
        json!({"r": ["R.out", "U.in", "Y.in1"], "u": ["U.out", "I.in"], "i": ["I.out", "Y.in2"]}),
        GRID,
    ));
    let right = 3.0 + GRID * 3f64.sin();
    assert_eq!(observed.read(GRID, "Y_out"), ([0.0, right], JUMP));
}

#[test]
fn an_observation_reads_the_input_of_its_own_time() {
    // R = 4·t up to 1 and U = 1 - R. At 1/8 s the integral of U is
    // 1/8·1/2 = 1/16, below the wrap at 0.1. With the input 1 of the last update
    // it would be 1/8. So nothing wraps, and Y = R + I is 1 on both sides.
    let mut slope = ramp(4.0);
    slope["parameters"]["finalValue"] = json!(1);
    let observed = observe(&unstored_observation(
        json!({
            "R": slope, "ONE": block("constant", json!({"value": 1})), "U": sum("+-"),
            "I": wrapped(0.1), "Y": sum("++")
        }),
        json!({
            "one": ["ONE.out", "U.in1"], "r": ["R.out", "U.in2", "Y.in1"],
            "u": ["U.out", "I.in"], "i": ["I.out", "Y.in2"]
        }),
        0.5,
    ));
    assert_eq!(observed.read(GRID, "Y_out"), ([1.0, 1.0], None));
}

#[test]
fn an_angle_without_a_reset_time_keeps_its_former_values() {
    let angle = |frequency: f64, phase: f64| {
        observe(&circuit(
            json!({
                "GND": {"type": "ground", "parameters": {}},
                "V": {"type": "sine", "parameters": {
                    "amplitude_V": 1, "frequency_Hz": frequency, "phase_deg": phase,
                    "thetaOutput": "zeroToTwoPi"
                }, "record": {"output": true}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "HALF": block("gain", json!({"gain": 0.5})), "AREA": integrator()
            }),
            json!({
                "ground": ["GND.ref", "V.n", "R.n"], "supply": ["V.p", "R.p"],
                "theta": ["V.theta", "HALF.in", "AREA.in"]
            }),
        ))
    };
    let grid: [f64; 7] = std::array::from_fn(|k| k as f64 * GRID);
    // The angle falls and jumps from 0 up to 2π. The solver computes no reset
    // time for it: 1 s with phase 0, and 0.2 s and 1.2 s with phase 72 degrees.
    for phase in [0.0, 72.0] {
        let observed = angle(-1.0, phase);
        for name in ["V_theta", "HALF_out", "AREA_out"] {
            assert_eq!(observed.reasons(grid, name), [JUMP; 7], "{name}, {phase}");
        }
    }
    // Without a frequency the angle never moves.
    let still = angle(0.0, 72.0);
    let turn = std::f64::consts::TAU;
    assert_eq!(still.wave.rows().len(), 7);
    for time in grid {
        assert_eq!(still.read(time, "V_theta"), ([turn * 0.2; 2], None));
    }
}

#[test]
fn an_input_that_jumped_between_updates_ends_the_trajectory_until_the_next() {
    // T captures t at 5/8 s and moves the direct path of LAG by 4·5/8. The solver
    // advances the state with the new input over the whole interval, so the next
    // event at 11/16 s has no trajectory to continue. The update at 3/4 s starts
    // a new one although no output steps there, and 7/8 s continues from it.
    let mut value = observation_between_grid_times();
    value["parts"]["LAG"] = lead();
    value["nets"]["sample"] = json!(["T.out", "LAG.in"]);
    for (id, phase) in [("AGAIN", 123.75), ("LATER", 157.5)] {
        value["parts"][id] = sampler(0.5, phase);
        connect(&mut value, "ramp", &[&format!("{id}.in")]);
    }
    let observed = observe(&value);
    assert_eq!(observed.read(0.625, "LAG_out"), ([0.0, 2.5], None));
    assert_eq!(observed.rows_at(0.75), 1);
    assert_eq!(
        observed.reasons([0.6875, 0.75, 0.875, 1.0], "LAG_out"),
        [Some(BrokenTrajectory), None, None, None]
    );
}

#[test]
fn a_rejected_integral_leaves_no_trajectory_to_read() {
    // The update at 1/4 s computes 0.9 + 1/4 and cuts the output to 1, but the
    // limit rejects the increment. A sample 0.01 s after 1/2 s then evaluates
    // 0.9 + 0.01. That fall is not a motion of the output.
    let pi = |max: Value| {
        block(
            "pi",
            json!({"kp": 0, "ki": 1, "initialIntegral": 0.9, "min": 0, "max": max}),
        )
    };
    let observed = observe(&circuit(
        json!({
            "ONE": block("constant", json!({"value": 1})),
            "CUT": pi(json!(1)), "FREE": pi(json!("inf")),
            "Z": sampler(0.5, 0.51 * 180.0), "BEHIND": block("gain", json!({"gain": 2}))
        }),
        json!({"one": ["ONE.out", "CUT.in", "FREE.in"], "cut": ["CUT.out", "Z.in", "BEHIND.in"]}),
    ));
    let time = observed.time_after(0.5);
    assert!((time - 0.51).abs() < 1e-12);
    let captured = observed.read(time, "Z_out").0[1];
    assert!((captured - 0.91).abs() < 1e-12);
    for (name, value) in [("CUT_out", 1.0), ("BEHIND_out", 2.0)] {
        let kept = ([value; 2], Some(BrokenTrajectory));
        assert_eq!(observed.read(time, name), kept);
        // The update itself repeats its cut output from the shared integral.
        assert_eq!(observed.read(0.75, name), ([value; 2], None));
    }
    let (free, kept) = observed.read(time, "FREE_out");
    assert!(kept.is_none() && free[0] == free[1] && (free[0] - 1.41).abs() < 1e-12);
}

#[test]
fn a_transfer_function_passes_on_a_sample_taken_after_its_update() {
    // With duty 0 the on-center sample falls on the start of each PWM cycle, so
    // it is taken after the latch at 1 s. The update of TF has already read the
    // old sample 0 and accepts the output 0.
    let observed = observe(&circuit(
        json!({
            "RAMP": ramp(1.0), "ZERO": block("constant", json!({"value": 0})),
            "PWM": block("dutyPwm", json!({"frequency_Hz": 1})),
            "Z": block("sampler", json!({"soc": {"mode": "onCenter", "pwm": "PWM"}})),
            "TF": lead()
        }),
        json!({
            "ramp": ["RAMP.out", "Z.in"], "zero": ["ZERO.out", "PWM.duty"],
            "z": ["Z.out", "TF.in"]
        }),
    ));
    assert_eq!(observed.read(1.0, "Z_out"), ([0.0, 1.0], None));
    assert_eq!(observed.read(1.0, "TF_out"), ([0.0, 4.0], None));
    assert_eq!(observed.reproduced, 6);
}

#[test]
fn a_branch_continues_what_the_common_part_has_seen() {
    // The common part ends before, between and after the unlocated jumps, and
    // twice between the event that ends a trajectory and the next update.
    let mut value = behind_unlocated_jumps();
    value["parts"]["T"] = sampler(0.5, 112.5);
    value["parts"]["LAG"] = lead();
    value["parts"]["AGAIN"] = sampler(0.5, 123.75);
    connect(&mut value, "ramp", &["T.in", "AGAIN.in"]);
    value["nets"]["sample"] = json!(["T.out", "LAG.in"]);
    for start in [0.0, 1.25] {
        value["simulation"]["outputStart_s"] = json!(start);
        let document = document(&value);
        let whole = simulate(&document, || false).unwrap();
        for tick in 1..6 {
            let until = f64::from(tick) * GRID;
            let branch = BranchPoint::solve(&document, until, |_| false).unwrap();
            // Both start from the same copy.
            for _ in 0..2 {
                let resumed = branch.resume(&Resistances::default(), &mut None, |_| false);
                let (resumed, ..) = resumed.unwrap();
                assert!(rows(&resumed) == rows(&whole), "from {until} s");
                assert_eq!(resumed.kept_channels(), whole.kept_channels());
            }
        }
    }
}

#[test]
fn only_the_selected_outputs_decide_the_rows() {
    let document = document(&behind_unlocated_jumps());
    let all = simulate(&document, || false).unwrap();
    let select = |names: &[&str]| {
        let names: Vec<_> = names.iter().map(|&name| name.into()).collect();
        observe_with(&document, |run| record_only(&names, run))
    };
    // Other outputs step and keep their former values, but nothing of these.
    let ramp = select(&["RAMP_out"]);
    assert!(ramp.wave.rows().len() == 7 && all.rows().len() > 7);
    assert_eq!(ramp.wave.kept_channels(), Some(vec![]));
    // The jump behind a selected probe is found through blocks that are not.
    let probe = select(&["PROBE", "AFTER_out"]);
    assert_eq!(probe.reasons([0.75, 1.0], "PROBE"), [JUMP; 2]);
    assert_eq!(probe.reasons([0.75, 1.0], "AFTER_out"), [None; 2]);
    assert_eq!(probe.read(1.0, "PROBE").0, [-0.25, 2.0]);
}

#[test]
fn a_sample_at_a_natural_switching_shares_its_rows() {
    // The diode turns on at a time that the solver finds. S samples 10 there, so
    // the sample and the switching are two events of one time.
    let mut value = turn_on_circuit();
    let alone = observe(&value);
    let time = alone.time_after(0.5);
    value["parts"]["S"] = sampler(0.5, time * 180.0);
    value["parts"]["TEN"] = block("constant", json!({"value": 10}));
    value["parts"]["BOTH"] = sum("++");
    connect(&mut value, "ramp", &["BOTH.in1"]);
    value["nets"]["ten"] = json!(["TEN.out", "S.in"]);
    value["nets"]["held"] = json!(["S.out", "BOTH.in2"]);
    let observed = observe(&value);
    assert_eq!(observed.time_after(0.5), time);
    assert_eq!(observed.time_after(time), 0.75);
    // The first left side and the last right side.
    assert_eq!(observed.read(time, "S_out"), ([0.0, 10.0], None));
    assert_eq!(observed.read(time, "BOTH_out"), ([time, time + 10.0], None));
    // Behind the sample alone the two events of an unlocated output meet.
    value["parts"]["SIGN"] = block(
        "mathFunction",
        json!({"inputCount": 2, "expression": "sign(x1 - 0.55) + x2"}),
    );
    connect(&mut value, "ramp", &["SIGN.in1"]);
    connect(&mut value, "held", &["SIGN.in2"]);
    let kept = observe(&value);
    assert_eq!(kept.time_after(0.5), time);
    // At 1/2 s the sign is -1, and at the sample 1 + 10.
    assert_eq!(kept.read(time, "SIGN_out"), ([-1.0, 11.0], JUMP));
}

/// The switch closes at a time that updates the controls, and no control output
/// steps before the sensor reads the new solution.
#[test]
fn a_switch_alone_steps_a_sensor() {
    let value = circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "E": {"type": "dc", "parameters": {"voltage_V": 8}},
            "S": {"type": "timedSwitch", "parameters": {
                "initiallyClosed": 0, "switchTime_s": 0.5
            }},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "VS": block("voltageSensor", json!({"gain": 3})),
            "SUM": sum("++"), "ONE": block("constant", json!({"value": 1}))
        }),
        json!({
            "ground": ["GND.ref", "E.n", "R.n", "VS.n"], "input": ["E.p", "S.p"],
            "load": ["S.n", "R.p", "VS.p"], "sense": ["VS.out", "SUM.in1"],
            "one": ["ONE.out", "SUM.in2"]
        }),
    );
    let observed = observe(&value);
    let ([left, right], kept) = observed.read(0.5, "VS_out");
    // 8 V divides between the switch, 10 megohm and then 10 microhm, and the load.
    let expected = [10e6, 10e-6].map(|ohms| 3.0 * 8.0 * 1000.0 / (1000.0 + ohms));
    assert!((left - expected[0]).abs() < 1e-9 && (right - expected[1]).abs() < 1e-9);
    assert_eq!(kept, None);
    let sum = [left + 1.0, right + 1.0];
    assert_eq!(observed.read(0.5, "SUM_out").0, sum);
}
