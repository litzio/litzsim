//! NOT gates: complementary switch drive from one command and 0/1 signal
//! inversion. The criteria are fixed in issue #344 before the results.
mod common;

use common::exact_wave;
use litzsim_core::circuit::Document;
use litzsim_core::solver::{
    simulate, simulate_exact, simulate_with_details, simulate_with_warnings,
};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

const PERIOD: f64 = 1e-5;
const VDC: f64 = 10.0;
const MIDPOINT_LOAD_OHMS: f64 = 10.0;
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
/// The comparator edge tolerance of tests/analog_control.rs.
const EDGE_TOLERANCE: f64 = 1e-12;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn column(wave: &Waveform, channel: &str) -> usize {
    wave.channels()
        .iter()
        .position(|c| c.name == channel)
        .unwrap_or_else(|| panic!("missing channel {channel}"))
}

/// A half-bridge whose midpoint returns through a resistor to VDC / 2.
/// Both switches on would short the supply; both off leaves the midpoint at
/// VDC / 2, so either error shows in the recorded switch voltages.
fn bridge(control: Value, nets: Value) -> Value {
    let mut value = json!({
        "version": 16,
        "simulation": {"timeStep_s": PERIOD / 10.0, "stopTime_s": 5.0 * PERIOD},
        "parts": {
            "V1": {"type": "dc", "parameters": {"voltage_V": VDC}},
            "VREF": {"type": "dc", "parameters": {"voltage_V": VDC / 2.0}},
            "Q1": {"type": "nmos", "parameters": {}, "record": {"voltage": true}},
            "Q2": {"type": "nmos", "parameters": {}, "record": {"voltage": true}},
            "R1": {"type": "resistor", "parameters": {"resistance_ohm": MIDPOINT_LOAD_OHMS}},
            "GND": {"type": "ground", "parameters": {}}
        },
        "nets": {
            "dc": ["V1.p", "Q1.d"],
            "mid": ["Q1.s", "Q2.d", "R1.p"],
            "ref": ["R1.n", "VREF.p"],
            "ground": ["GND.ref", "V1.n", "VREF.n", "Q2.s"]
        },
        "layout": {}
    });
    for (id, part) in control.as_object().unwrap() {
        value["parts"][id] = part.clone();
    }
    for (net, pins) in nets.as_object().unwrap() {
        value["nets"][net] = pins.clone();
    }
    value
}

fn comparator_bridge(command: Value, carrier: Value) -> Value {
    bridge(
        json!({
            "CMD": command,
            "CAR": carrier,
            "CMP": {"type": "comparator", "parameters": {}, "record": {"output": true}},
            "NOT1": {"type": "not", "parameters": {}, "record": {"output": true}}
        }),
        json!({
            "command": ["CMD.out", "CMP.plus"],
            "carrier": ["CAR.out", "CMP.minus"],
            "high": ["CMP.out", "Q1.g", "NOT1.in"],
            "low": ["NOT1.out", "Q2.g"]
        }),
    )
}

fn carrier(sawtooth: bool) -> Value {
    json!({"type": "carrier", "parameters": {
        "waveform": u8::from(sawtooth), "frequency_Hz": 1.0 / PERIOD,
        "amplitude_pp": 1, "offset": 0.5, "phase_deg": 0
    }})
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

fn edges(wave: &Waveform, channel: usize) -> Vec<(f64, f64)> {
    let mut rows = wave.rows();
    let mut previous = rows.next().unwrap().to_vec();
    let mut edges = Vec::new();
    for row in rows {
        if row[channel] != previous[channel] {
            assert_eq!(
                row[0], previous[0],
                "a transition records both limits at one time"
            );
            edges.push((row[0], row[channel]));
        }
        previous = row.to_vec();
    }
    edges
}

/// Checks every recorded row and returns the high-side gate edges.
fn assert_complementary(wave: &Waveform, high: &str, low: &str) -> Vec<(f64, f64)> {
    let [high, low, q1, q2] = [high, low, "Q1_V", "Q2_V"].map(|name| column(wave, name));
    // The conducting switch carries the load (towards VDC / 2) and
    // the leakage of the blocking switch. Both voltage errors are its drop.
    let limit = 2.0 * (VDC / (2.0 * MIDPOINT_LOAD_OHMS) + VDC / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS;
    for row in wave.rows() {
        let time = row[0];
        assert!(
            matches!((row[high], row[low]), (0.0, 1.0) | (1.0, 0.0)),
            "gates {} and {} at {time} s",
            row[high],
            row[low]
        );
        for (gate, voltage) in [(high, q1), (low, q2)] {
            let expected = if row[gate] == 1.0 { 0.0 } else { VDC };
            assert!(
                (row[voltage] - expected).abs() <= limit,
                "switch voltage {} with gate {} at {time} s",
                row[voltage],
                row[gate]
            );
        }
    }
    let high_edges = edges(wave, high);
    let low_edges: Vec<_> = edges(wave, low)
        .into_iter()
        .map(|(time, level)| (time, 1.0 - level))
        .collect();
    assert_eq!(high_edges, low_edges, "switching times differ");
    high_edges
}

fn json(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

/// Audit counts without measured run time and CPU cycles.
fn counts(value: impl serde::Serialize) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.retain(|key, _| !matches!(key.as_str(), "timeS" | "threadCycles"));
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = json(value);
    strip(&mut value);
    value
}

/// Recording every step or every microsecond keeps the events, diagnostics
/// and the samples on the coarser grid.
fn assert_stride_invariant(value: &Value) {
    let mut coarse = value.clone();
    coarse["simulation"]["outputStep_s"] = json!(PERIOD / 10.0);
    let run = |value: &Value| simulate_with_details(&document(value), |_| false).unwrap();
    let (fine_wave, fine_warnings, fine_step) = run(value);
    let (coarse_wave, coarse_warnings, coarse_step) = run(&coarse);
    assert_eq!(json(&fine_warnings), json(&coarse_warnings));
    assert_eq!(json(&fine_step), json(&coarse_step));
    let mut fine_rows = fine_wave.rows();
    for row in coarse_wave.rows() {
        assert!(
            fine_rows.any(|fine| fine == row),
            "coarse row at {} s is not recorded every step",
            row[0]
        );
    }
}

fn assert_exact_stride_audit(value: &Value) {
    let mut coarse = value.clone();
    coarse["simulation"]["outputStep_s"] = json!(PERIOD / 10.0);
    let run = |value: &Value| simulate_exact(&document(value), true, |_| false).unwrap();
    let (_, _, _, fine_audit) = run(value);
    let (_, _, _, coarse_audit) = run(&coarse);
    let [fine_audit, coarse_audit] = [fine_audit, coarse_audit].map(|audit| {
        let audit = audit.unwrap();
        (counts(audit.commutation), counts(audit.work_counters))
    });
    assert_eq!(fine_audit, coarse_audit);
}

#[test]
fn one_comparator_and_a_not_switch_both_bridge_gates_together() {
    let value = comparator_bridge(constant(0.3), carrier(false));
    let wave = simulate(&document(&value), || false).unwrap();
    let edges = assert_complementary(&wave, "CMP_out", "NOT1_out");
    // Turn-off at 0.15 T and turn-on at 0.85 T of each triangle period.
    assert_eq!(edges.len(), 10);
    for (k, pair) in edges.chunks_exact(2).enumerate() {
        let start = k as f64 * PERIOD;
        assert_eq!([pair[0].1, pair[1].1], [0.0, 1.0]);
        assert!((pair[0].0 - (start + 0.15 * PERIOD)).abs() <= EDGE_TOLERANCE);
        assert!((pair[1].0 - (start + 0.85 * PERIOD)).abs() <= EDGE_TOLERANCE);
    }
    assert_stride_invariant(&value);
}

fn comparator_tie_cases() -> [(Value, bool); 8] {
    let ramp = json!({"type": "ramp", "parameters": {
        "startTime_s": 0, "slope_per_s": 1.0 / (5.0 * PERIOD), "finalValue": 1
    }});
    // Triangle ties at a midpoint, at its peak and at its valley, a ramp
    // crossing inside steps, and sawtooth resets at the command level.
    [
        (constant(0.5), false),
        (constant(1.0), false),
        (constant(0.0), false),
        (ramp.clone(), false),
        (constant(0.0), true),
        (constant(1.0), true),
        (constant(0.5), true),
        (ramp, true),
    ]
}

#[test]
fn comparator_ties_and_continuous_crossings_switch_both_gates_together() {
    for (command, sawtooth) in comparator_tie_cases() {
        let value = comparator_bridge(command.clone(), carrier(sawtooth));
        let wave = simulate(&document(&value), || false).unwrap();
        let edges = assert_complementary(&wave, "CMP_out", "NOT1_out");
        let constant_level = command["parameters"]["value"].as_f64();
        if !matches!(constant_level, Some(0.0 | 1.0)) {
            assert!(!edges.is_empty(), "{command} with sawtooth {sawtooth}");
        }
        assert_stride_invariant(&value);
    }
}

fn sawtooth_reset_fixture() -> Value {
    let step = json!({"type": "step", "parameters": {
        "stepTime_s": 2.0 * PERIOD, "before": 0.25, "after": 0.75
    }});
    comparator_bridge(step, carrier(true))
}

#[test]
fn command_step_at_a_sawtooth_reset_switches_both_gates_together() {
    let value = sawtooth_reset_fixture();
    let wave = simulate(&document(&value), || false).unwrap();
    let edges = assert_complementary(&wave, "CMP_out", "NOT1_out");
    assert!(
        edges
            .iter()
            .any(|&(time, level)| level == 1.0 && (time - 2.0 * PERIOD).abs() <= EDGE_TOLERANCE)
    );
    assert_stride_invariant(&value);
}

fn switching_chain_cases() -> [(Value, &'static str, &'static str, usize); 3] {
    let pwm = bridge(
        json!({
            "PWM": {"type": "pwm", "parameters": {"frequency_Hz": 1.0 / PERIOD, "duty": 0.3},
                    "record": {"output": true}},
            "NOT1": {"type": "not", "parameters": {}, "record": {"output": true}}
        }),
        json!({"high": ["PWM.out", "Q1.g", "NOT1.in"], "low": ["NOT1.out", "Q2.g"]}),
    );
    let digital = bridge(
        json!({
            "DUTY": constant(0.3),
            "DPWM": {"type": "digitalPwm", "parameters": {
                "frequency_Hz": 1.0 / PERIOD, "socEvent": "zero", "isrDelay_s": 0,
                "shadowLoad": "zero", "deadTime_s": 0, "initialDuty": 0.3
            }, "record": {"output": true}},
            "NOT1": {"type": "not", "parameters": {}, "record": {"output": true}}
        }),
        json!({
            "duty": ["DUTY.out", "DPWM.duty"],
            "high": ["DPWM.gateA", "Q1.g", "NOT1.in"],
            "low": ["NOT1.out", "Q2.g"]
        }),
    );
    // Two NOTs: the high side is the first NOT and the low side the second.
    let mut chain = comparator_bridge(constant(0.3), carrier(false));
    chain["parts"]["NOT2"] = json!({"type": "not", "parameters": {}, "record": {"output": true}});
    chain["nets"]["high"] = json!(["CMP.out", "NOT1.in"]);
    chain["nets"]["low"] = json!(["NOT1.out", "Q1.g", "NOT2.in"]);
    chain["nets"]["inverted"] = json!(["NOT2.out", "Q2.g"]);
    [
        (pwm, "PWM_out", "NOT1_out", 10),
        // Centered on each zero: off at kT + 0.15 T and on at kT + 0.85 T.
        (digital, "DPWM_gateA", "NOT1_out", 10),
        (chain, "NOT1_out", "NOT2_out", 10),
    ]
}

#[test]
fn pwm_digital_pwm_and_not_chains_switch_both_gates_together() {
    for (value, high, low, count) in switching_chain_cases() {
        let wave = simulate(&document(&value), || false).unwrap();
        let edges = assert_complementary(&wave, high, low);
        assert_eq!(edges.len(), count, "{high}: {edges:?}");
        assert_stride_invariant(&value);
    }
}

/// A sensor-dependent gate is open for the initial sensor read, and so is
/// its NOT. The midpoint then reads VDC / 2 through the load.
fn initial_gate_cases() -> [(Value, &'static str); 2] {
    let mut comparator = bridge(
        json!({
            "VS": {"type": "voltageSensor", "parameters": {"gain": 1}},
            "HALF": constant(VDC / 4.0),
            "CMP": {"type": "comparator", "parameters": {}, "record": {"output": true}},
            "NOT1": {"type": "not", "parameters": {}, "record": {"output": true}}
        }),
        json!({
            "sense": ["VS.out", "CMP.plus"],
            "threshold": ["HALF.out", "CMP.minus"],
            "high": ["CMP.out", "Q1.g", "NOT1.in"],
            "low": ["NOT1.out", "Q2.g"]
        }),
    );
    comparator["nets"]["mid"] = json!(["Q1.s", "Q2.d", "R1.p", "VS.p"]);
    comparator["nets"]["ground"] = json!(["GND.ref", "V1.n", "VREF.n", "Q2.s", "VS.n"]);
    let mut duty = bridge(
        json!({
            "VS": {"type": "voltageSensor", "parameters": {"gain": 0.1}},
            "PWM": {"type": "dutyPwm", "parameters": {"frequency_Hz": 1.0 / PERIOD},
                    "record": {"output": true}},
            "NOT1": {"type": "not", "parameters": {}, "record": {"output": true}}
        }),
        json!({
            "sense": ["VS.out", "PWM.duty"],
            "high": ["PWM.out", "Q1.g", "NOT1.in"],
            "low": ["NOT1.out", "Q2.g"]
        }),
    );
    duty["nets"] = comparator["nets"].clone();
    duty["nets"].as_object_mut().unwrap().remove("threshold");
    duty["nets"]["sense"] = json!(["VS.out", "PWM.duty"]);
    duty["nets"]["high"] = json!(["PWM.out", "Q1.g", "NOT1.in"]);
    [(comparator, "CMP_out"), (duty, "PWM_out")]
}

#[test]
fn sensor_dependent_inverted_gates_stay_open_for_the_initial_read() {
    for (value, high) in initial_gate_cases() {
        let wave = simulate(&document(&value), || false).unwrap();
        let first = wave.rows().next().unwrap();
        assert_eq!(first[0], 0.0);
        assert_eq!(first[column(&wave, high)], 1.0, "{high}");
        assert_complementary(&wave, high, "NOT1_out");
        assert_stride_invariant(&value);
    }
}

/// A digital PWM solves zero with both gates off, so a NOT of its gate is
/// open too for the first SOC. The sensed midpoint is then VDC / 2 through
/// the load, and the first sample and applied duty are 0.1 * 5 V = 0.5. The
/// same loop with the low side on `gateB` (no dead time) is the reference.
fn digital_pwm_soc_fixture(low: &str, method: &str) -> Value {
    let mut value = bridge(
        json!({
            "VS": {"type": "voltageSensor", "parameters": {"gain": 0.1}},
            "ZOH": {"type": "sampler", "parameters": {
                "soc": {"mode": "pwmSoc", "pwm": "DPWM"}
            }, "record": {"output": true}},
            "DPWM": {"type": "digitalPwm", "parameters": {
                "frequency_Hz": 1.0 / PERIOD, "socEvent": "zero", "isrDelay_s": 0,
                "shadowLoad": "zero", "deadTime_s": 0, "initialDuty": 0.3
            }, "record": {"output": true}},
            "NOT1": {"type": "not", "parameters": {}}
        }),
        json!({
            "sense": ["VS.out", "ZOH.in"],
            "duty": ["ZOH.out", "DPWM.duty"],
            "high": ["DPWM.gateA", "Q1.g", "NOT1.in"]
        }),
    );
    value["nets"]["mid"] = json!(["Q1.s", "Q2.d", "R1.p", "VS.p"]);
    value["nets"]["ground"] = json!(["GND.ref", "V1.n", "VREF.n", "Q2.s", "VS.n"]);
    value["nets"]["low"] = json!([low, "Q2.g"]);
    value["simulation"]["integrationMethod"] = json!(method);
    value
}

#[test]
fn digital_pwm_inverted_gate_stays_open_for_the_first_soc() {
    for method in ["backwardEuler", "trapezoidal"] {
        let inverted = digital_pwm_soc_fixture("NOT1.out", method);
        let mut direct = digital_pwm_soc_fixture("DPWM.gateB", method);
        direct["parts"].as_object_mut().unwrap().remove("NOT1");
        direct["nets"]["high"] = json!(["DPWM.gateA", "Q1.g"]);
        let [inverted_wave, direct_wave] =
            [&inverted, &direct].map(|value| simulate(&document(value), || false).unwrap());
        let channels = ["ZOH_out", "DPWM_duty", "DPWM_gateA", "Q1_V", "Q2_V"];
        let first_after_zero = |wave: &Waveform| {
            let row = wave.rows().find(|row| row[0] > 0.0).unwrap().to_vec();
            channels.map(|channel| row[column(wave, channel)])
        };
        // The first SOC reads 0.5 and the first load applies it.
        let [sample, duty, ..] = first_after_zero(&inverted_wave);
        for value in [sample, duty] {
            assert!((value - 0.5).abs() <= 1e-12 * 0.5, "{method}: {value}");
        }
        for channel in channels {
            let [a, b] = [&inverted_wave, &direct_wave].map(|wave| {
                let index = column(wave, channel);
                wave.rows()
                    .map(|row| (row[0], row[index]))
                    .collect::<Vec<_>>()
            });
            assert_eq!(a, b, "{method} {channel}");
        }
        let gate = column(&inverted_wave, "DPWM_gateA");
        assert!(!edges(&inverted_wave, gate).is_empty(), "{method}");
        assert_stride_invariant(&inverted);
    }
}

#[test]
fn exact_not_gate_audits_are_invariant_to_recording_stride() {
    assert_exact_stride_audit(&comparator_bridge(constant(0.3), carrier(false)));
    for (command, sawtooth) in comparator_tie_cases() {
        assert_exact_stride_audit(&comparator_bridge(command, carrier(sawtooth)));
    }
    assert_exact_stride_audit(&sawtooth_reset_fixture());
    for (value, ..) in switching_chain_cases() {
        assert_exact_stride_audit(&value);
    }
    for (value, _) in initial_gate_cases() {
        assert_exact_stride_audit(&value);
    }
    for method in ["backwardEuler", "trapezoidal"] {
        assert_exact_stride_audit(&digital_pwm_soc_fixture("NOT1.out", method));
    }
}

#[test]
fn not_of_a_continuous_signal_cannot_drive_a_gate() {
    let error = |value: &Value| simulate(&document(value), || false).unwrap_err();
    let mut direct = comparator_bridge(constant(0.3), carrier(false));
    direct["nets"]["high"] = json!(["CMP.out", "Q1.g"]);
    direct["nets"]["command"] = json!(["CMD.out", "CMP.plus", "NOT1.in"]);
    let rejected = error(&direct);
    assert_eq!(rejected.target_id.as_deref(), Some("NOT1"));
    assert!(
        rejected
            .message
            .contains("NOT1 drives Q2.g but inverts CMD.out"),
        "{}",
        rejected.message
    );

    // Through a chain, the NOT that receives the continuous signal is named.
    let mut chain = direct.clone();
    chain["parts"]["NOT2"] = json!({"type": "not", "parameters": {}});
    chain["nets"]["command"] = json!(["CMD.out", "CMP.plus", "NOT2.in"]);
    chain["nets"]["middle"] = json!(["NOT2.out", "NOT1.in"]);
    let rejected = error(&chain);
    assert_eq!(rejected.target_id.as_deref(), Some("NOT2"));
    assert!(rejected.message.contains("inverts CMD.out"));

    let mut cycle = direct.clone();
    cycle["parts"]["NOT2"] = json!({"type": "not", "parameters": {}});
    cycle["nets"]["command"] = json!(["CMD.out", "CMP.plus"]);
    cycle["nets"]["low"] = json!(["NOT1.out", "Q2.g", "NOT2.in"]);
    cycle["nets"]["middle"] = json!(["NOT2.out", "NOT1.in"]);
    assert!(error(&cycle).message.starts_with("Algebraic loop: "));

    // A NOT of a digital PWM gate keeps that gate's NMOS-only use.
    let mut digital = bridge(
        json!({
            "DUTY": constant(0.3),
            "DPWM": {"type": "digitalPwm", "parameters": {
                "frequency_Hz": 1.0 / PERIOD, "socEvent": "zero", "isrDelay_s": 0,
                "shadowLoad": "zero", "deadTime_s": 0, "initialDuty": 0.3
            }},
            "NOT1": {"type": "not", "parameters": {}},
            "G": {"type": "gain", "parameters": {"gain": 2}}
        }),
        json!({
            "duty": ["DUTY.out", "DPWM.duty"],
            "high": ["DPWM.gateA", "Q1.g", "NOT1.in"],
            "low": ["NOT1.out", "Q2.g", "G.in"]
        }),
    );
    let rejected = error(&digital);
    assert_eq!(rejected.target_id.as_deref(), Some("G"));
    assert!(
        rejected.message.contains("G.in cannot use NOT1.out"),
        "{}",
        rejected.message
    );
    digital["parts"].as_object_mut().unwrap().remove("G");
    digital["nets"]["low"] = json!(["NOT1.out", "Q2.g"]);
    simulate(&document(&digital), || false).unwrap();
}

#[test]
fn not_outputs_feed_samplers_and_operations_at_their_source_events() {
    let mut value = comparator_bridge(constant(0.3), carrier(false));
    for (id, part) in [
        ("ZOH_CMP", "sampler"),
        ("ZOH_NOT", "sampler"),
        ("MUL", "multiply"),
    ] {
        value["parts"][id] = json!({"type": part, "parameters": {}, "record": {"output": true}});
    }
    // Samples at the comparator edges and between them.
    let soc = json!({"mode": "fixed", "frequency_Hz": 20.0 / PERIOD, "phase_deg": 0});
    value["parts"]["ZOH_CMP"]["parameters"]["soc"] = soc.clone();
    value["parts"]["ZOH_NOT"]["parameters"]["soc"] = soc;
    value["parts"]["THREE"] = constant(3.0);
    value["nets"]["high"] = json!(["CMP.out", "Q1.g", "NOT1.in", "ZOH_CMP.in"]);
    value["nets"]["low"] = json!(["NOT1.out", "Q2.g", "ZOH_NOT.in", "MUL.a"]);
    value["nets"]["three"] = json!(["THREE.out", "MUL.b"]);
    // PLECS Logical Operator NOT: only an exact zero is false.
    let levels = [-0.5, -0.0, 0.0, 1e-300, 1.0];
    for (k, level) in levels.into_iter().enumerate() {
        value["parts"][format!("C{k}")] = constant(level);
        value["parts"][format!("N{k}")] =
            json!({"type": "not", "parameters": {}, "record": {"output": true}});
        value["nets"][format!("level{k}")] = json!([format!("C{k}.out"), format!("N{k}.in")]);
    }
    let wave = simulate(&document(&value), || false).unwrap();
    let edges = assert_complementary(&wave, "CMP_out", "NOT1_out");
    assert_eq!(edges.len(), 10);
    let [zoh_cmp, zoh_not, not, mul] =
        ["ZOH_CMP_out", "ZOH_NOT_out", "NOT1_out", "MUL_out"].map(|name| column(&wave, name));
    let mut sampled = false;
    for row in wave.rows() {
        assert_eq!(row[mul], 3.0 * row[not], "at {} s", row[0]);
        if row[0] > 0.0 {
            assert_eq!(row[zoh_not], 1.0 - row[zoh_cmp], "at {} s", row[0]);
            sampled |= row[zoh_not] == 1.0;
        }
        for (k, level) in levels.into_iter().enumerate() {
            let output = row[column(&wave, &format!("N{k}_out"))];
            assert_eq!(output, f64::from(level == 0.0), "NOT {level}");
        }
    }
    assert!(sampled);
}

/// The registered synchronous buck driven by one comparator: triangle
/// carrier, 0.1 -> 0.9 ramp command, the conditions of
/// tools/verify/not-gate/compare_inverted.py `triangle-ramp-low` (#352).
/// The low side is the NOT of the high-side comparator or a comparator on
/// swapped inputs.
fn low_duty_synchronous_buck(not: bool) -> Value {
    const STOP: f64 = 2e-4;
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/synchronous-buck.litzsim")).unwrap();
    value["simulation"] = json!({"timeStep_s": 1e-7, "stopTime_s": STOP});
    for id in ["PWM", "CMP1"] {
        value["parts"].as_object_mut().unwrap().remove(id);
        value["layout"].as_object_mut().unwrap().remove(id);
    }
    for net in ["gate", "carrier", "threshold", "lowgate"] {
        value["nets"].as_object_mut().unwrap().remove(net);
    }
    value["parts"]["CAR1"]["parameters"]["waveform"] = json!(0);
    let record = json!({"output": true});
    value["parts"]["RAMP"] = json!({"type": "ramp", "parameters": {
        "startTime_s": 0, "slope_per_s": 0.8 / STOP, "finalValue": 0.8
    }});
    value["parts"]["OFFSET"] = constant(0.1);
    value["parts"]["CMD"] =
        json!({"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}});
    value["parts"]["CMP_H"] = json!({"type": "comparator", "parameters": {}, "record": record});
    value["nets"]["ramp"] = json!(["RAMP.out", "CMD.in1"]);
    value["nets"]["offset"] = json!(["OFFSET.out", "CMD.in2"]);
    value["nets"]["command"] = json!(["CMD.out", "CMP_H.plus"]);
    value["nets"]["carrier"] = json!(["CAR1.out", "CMP_H.minus"]);
    if not {
        value["parts"]["LOW"] = json!({"type": "not", "parameters": {}, "record": record});
        value["nets"]["high"] = json!(["CMP_H.out", "Q1.g", "LOW.in"]);
    } else {
        value["parts"]["LOW"] = json!({"type": "comparator", "parameters": {}, "record": record});
        value["nets"]["command"] = json!(["CMD.out", "CMP_H.plus", "LOW.minus"]);
        value["nets"]["carrier"] = json!(["CAR1.out", "CMP_H.minus", "LOW.plus"]);
        value["nets"]["high"] = json!(["CMP_H.out", "Q1.g"]);
    }
    value["nets"]["low"] = json!(["LOW.out", "Q2.g"]);
    value
}

/// The L1 audit of tools/verify/release-criterion/verification.py: measured
/// rows within eta 1e-12, no unverified or unresolved interval, no negative
/// rectifier margin and no storage jump.
fn assert_l1(audit: &Value) {
    let residuals = std::iter::once(&audit["linearResidual"]).chain(
        audit["eventStepResidual"]
            .as_object()
            .into_iter()
            .flat_map(|events| events.values()),
    );
    for (k, residual) in residuals.enumerate() {
        assert_eq!(residual["unmeasuredRows"], 0, "{residual}");
        if k == 0 || residual["evaluatedRows"] != 0 {
            assert_eq!(residual["status"], "measured", "{residual}");
            assert!(
                residual["maximum"]["eta"].as_f64().unwrap() <= 1e-12,
                "{residual}"
            );
        }
        if k != 0 {
            assert_eq!(residual["violations"], 0, "{residual}");
        }
    }
    let commutation = &audit["commutation"];
    assert_eq!(commutation["unverifiedEndpoints"], 0);
    assert_eq!(commutation["unresolvedIntervals"], json!([]));
    for field in ["conductingCurrent", "blockingVoltage"] {
        let minimum = &commutation[field]["minimum"];
        assert!(
            minimum.is_null() || minimum["value"].as_f64().unwrap() >= 0.0,
            "{field} {minimum}"
        );
    }
    for field in ["maxCapacitorVoltageJump", "maxInductorCurrentJump"] {
        let maximum = &audit[field];
        assert!(
            maximum.is_null() || maximum["value"] == 0.0,
            "{field} {maximum}"
        );
    }
}

#[test]
fn low_duty_synchronous_buck_enters_the_low_side_diode_at_the_current_reversal() {
    let run = |not| {
        let value = low_duty_synchronous_buck(not);
        let (wave, warnings) = simulate_with_warnings(&document(&value), |_| false).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(wave.rows().last().unwrap()[0], 2e-4);
        wave
    };
    let waves = [run(true), run(false)];
    // Both drives switch the same edges, so the runs are identical.
    assert_eq!(waves[0].channels(), waves[1].channels());
    assert!(waves[0].rows().eq(waves[1].rows()));
    let wave = &waves[0];
    let [high, low, current] = ["CMP_H_out", "LOW_out", "L1_A"].map(|name| column(wave, name));
    assert!(wave.rows().all(|row| row[high] + row[low] == 1.0));
    // At the low-side transition the high side leaks from the DC
    // bus. The body diode mode boundary also allows a 0.1 nV margin.
    let supply = low_duty_synchronous_buck(true)["parts"]["V1"]["parameters"]["voltage_V"]
        .as_f64()
        .unwrap();
    let limit = 2.0 * (supply / SWITCH_OFF_OHMS + 1e-10 / SWITCH_ON_OHMS);
    let mut entry = wave.rows().filter(|row| 35e-6 < row[0] && row[0] < 35.1e-6);
    let left = entry.next().expect("left limit at diode entry");
    let right = entry.last().expect("right limit at diode entry");
    assert_eq!(left[0], right[0]);
    for row in [left, right] {
        assert_eq!(row[low], 1.0, "{row:?}");
        assert!(
            row[current].abs() <= limit,
            "{:e} > {limit:e}",
            row[current]
        );
    }
}

#[test]
fn exact_low_duty_synchronous_buck_audit() {
    for not in [true, false] {
        let value = low_duty_synchronous_buck(not);
        let (wave, warnings, _, audit) =
            simulate_exact(&document(&value), true, |_| false).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(wave.rows().last().unwrap()[0], 2e-4);
        assert_l1(&json(audit.unwrap()));
        assert_eq!(
            wave.rows().collect::<Vec<_>>(),
            exact_wave(&document(&value), || false)
                .unwrap()
                .rows()
                .collect::<Vec<_>>()
        );
    }
}
