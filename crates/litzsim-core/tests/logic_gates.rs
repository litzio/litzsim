//! AND, OR and XOR blocks: truth values, gate drive at the instant of each
//! input change, and which signals may drive a gate through logic. The criteria
//! are fixed in issue #1074 before the results.
use super::analog_control::assert_common_trace_bits;
use super::document;
use super::not_gate::{
    EDGE_TOLERANCE, MIDPOINT_LOAD_OHMS, PERIOD, SWITCH_OFF_OHMS, SWITCH_ON_OHMS, VDC,
    assert_stride_invariant, bridge, carrier, comparator_bridge, comparator_tie_cases, constant,
    digital_pwm_soc_fixture, edges, initial_gate_cases, switching_chain_cases,
};
use litzsim_core::circuit::{Document, Operation, apply};
use litzsim_core::solver::simulate;
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

mod wave;
use wave::column;

const DEAD_TIME: f64 = PERIOD / 20.0;

fn logic(kind: &str, inputs: usize) -> Value {
    json!({"type": kind, "parameters": {"inputCount": inputs}, "record": {"output": true}})
}

fn not() -> Value {
    json!({"type": "not", "parameters": {}, "record": {"output": true}})
}

fn comparator() -> Value {
    json!({"type": "comparator", "parameters": {}, "record": {"output": true}})
}

fn step(at: f64, before: f64, after: f64) -> Value {
    json!({"type": "step", "parameters": {"stepTime_s": at, "before": before, "after": after},
        "record": {"output": true}})
}

fn digital_pwm(duty: f64, dead_time: f64) -> Value {
    json!({"type": "digitalPwm", "parameters": {
        "frequency_Hz": 1.0 / PERIOD, "socEvent": "zero", "isrDelay_s": 0,
        "shadowLoad": "zero", "deadTime_s": dead_time, "initialDuty": duty
    }, "record": {"output": true}})
}

fn run(value: &Value) -> Waveform {
    simulate(&document(value), || false).unwrap()
}

fn merge(mut value: Value, parts: Value, nets: Value) -> Value {
    for (key, extra) in [("parts", parts), ("nets", nets)] {
        for (id, item) in extra.as_object().unwrap() {
            value[key][id] = item.clone();
        }
    }
    value
}

/// At every recorded row the logic outputs are the truth values of the inputs
/// recorded in the same row.
fn assert_truths(wave: &Waveform, truths: &[(&str, &str, &[&str])]) {
    for &(name, kind, inputs) in truths {
        let output = column(wave, name);
        let inputs: Vec<_> = inputs.iter().map(|name| column(wave, name)).collect();
        for row in wave.rows() {
            let count = inputs.iter().filter(|&&input| row[input] != 0.0).count();
            let expected = match kind {
                "and" => count == inputs.len(),
                "or" => count > 0,
                "xor" => count % 2 == 1,
                _ => count == 0,
            };
            assert_eq!(row[output], f64::from(expected), "{name} at {} s", row[0]);
        }
    }
}

/// The truth values above, at most one switch on, and switch voltages that are
/// those of the recorded gates.
fn assert_drive(
    wave: &Waveform,
    truths: &[(&str, &str, &[&str])],
    [high_gate, low_gate]: [&str; 2],
) {
    assert_truths(wave, truths);
    let [high, low, q1, q2] = [high_gate, low_gate, "Q1_V", "Q2_V"].map(|name| column(wave, name));
    let limit = 2.0 * (VDC / (2.0 * MIDPOINT_LOAD_OHMS) + VDC / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS;
    for row in wave.rows() {
        let time = row[0];
        let expected = match (row[high], row[low]) {
            (0.0, 0.0) => [VDC / 2.0; 2],
            (1.0, 0.0) => [0.0, VDC],
            (0.0, 1.0) => [VDC, 0.0],
            gates => panic!("gates {gates:?} at {time} s"),
        };
        for (voltage, expected) in [row[q1], row[q2]].into_iter().zip(expected) {
            assert!(
                (voltage - expected).abs() <= limit,
                "switch voltage {voltage}, expected {expected}, at {time} s"
            );
        }
    }
}

fn assert_edges(wave: &Waveform, name: &str, expected: &[(f64, f64)]) {
    let found = edges(wave, column(wave, name));
    assert_eq!(found.len(), expected.len(), "{name}: {found:?}");
    for (found, expected) in found.iter().zip(expected) {
        assert!(
            (found.0 - expected.0).abs() <= EDGE_TOLERANCE && found.1 == expected.1,
            "{name}: {found:?}, expected {expected:?}"
        );
    }
}

/// No recorded quantity names the comparators, so only the gate drive can make
/// their crossings accepted boundaries. The crossings lie between grid times.
#[test]
fn comparator_crossings_behind_logic_switch_the_gate_at_the_crossing() {
    let mut value = comparator_bridge(constant(0.55), carrier(false));
    value["parts"]["CMP"] = json!({"type": "comparator", "parameters": {}});
    value = merge(
        value,
        json!({
            "CAR2": carrier(true),
            "LIMIT": constant(0.83),
            "CMP2": {"type": "comparator", "parameters": {}},
            "NOT2": {"type": "not", "parameters": {}},
            "NOT3": {"type": "not", "parameters": {}},
            "AND1": logic("and", 2),
            "OR1": logic("or", 2)
        }),
        json!({
            "carrier2": ["CAR2.out", "CMP2.minus"],
            "limit": ["LIMIT.out", "CMP2.plus"],
            "high": ["CMP.out", "NOT1.in", "NOT2.in", "AND1.in1"],
            "limited": ["CMP2.out", "NOT3.in", "AND1.in2"],
            "low": ["NOT2.out", "OR1.in1"],
            "lowLimited": ["NOT3.out", "OR1.in2"],
            "g1": ["AND1.out", "Q1.g"],
            "g2": ["OR1.out", "Q2.g"]
        }),
    );
    let wave = run(&value);
    assert_drive(
        &wave,
        &[("OR1_out", "not", &["AND1_out"])],
        ["AND1_out", "OR1_out"],
    );
    // Below 0.55 on the triangle until 0.275 T and again from 0.725 T, and below
    // 0.83 on the sawtooth until 0.83 T.
    let expected: Vec<_> = (0..5)
        .flat_map(|k| {
            let start = f64::from(k) * PERIOD;
            [(0.275, 0.0), (0.725, 1.0), (0.83, 0.0), (1.0, 1.0)]
                .map(|(at, level)| (start + at * PERIOD, level))
        })
        .collect();
    assert_edges(&wave, "AND1_out", &expected);
    assert_stride_invariant(&value);
}

/// PWM outputs change before the logic reads them, at the same boundary. A zero
/// duty latched at a cycle start never lets the previous level through.
#[test]
fn a_pwm_edge_reaches_the_gate_at_the_same_boundary() {
    let value = bridge(
        json!({
            "PWM": {"type": "pwm", "parameters": {"frequency_Hz": 1.0 / PERIOD, "duty": 0.37},
                    "record": {"output": true}},
            "DUTY": step(1.5 * PERIOD, 0.62, 0.0),
            "PWM2": {"type": "dutyPwm", "parameters": {"frequency_Hz": 1.0 / PERIOD},
                     "record": {"output": true}},
            "XOR1": logic("xor", 2),
            "NOT1": not(),
            "AND1": logic("and", 3)
        }),
        json!({
            "duty": ["DUTY.out", "PWM2.duty"],
            "a": ["PWM.out", "XOR1.in1"],
            "b": ["PWM2.out", "XOR1.in2"],
            "g1": ["XOR1.out", "Q1.g", "NOT1.in", "AND1.in1"],
            "g2": ["NOT1.out", "AND1.in2", "AND1.in3", "Q2.g"]
        }),
    );
    let wave = run(&value);
    assert_drive(
        &wave,
        &[
            ("XOR1_out", "xor", &["PWM_out", "PWM2_out"]),
            ("AND1_out", "and", &["XOR1_out", "NOT1_out"]),
        ],
        ["XOR1_out", "NOT1_out"],
    );
    // The two PWMs rise together at the first starts, so only the difference of
    // their falling edges remains. From 2 T on the duty is 0.
    let mut expected = Vec::new();
    for k in 0..5 {
        let start = f64::from(k) * PERIOD;
        if k < 2 {
            expected.extend([(start + 0.37 * PERIOD, 1.0), (start + 0.62 * PERIOD, 0.0)]);
        } else {
            expected.extend([(start, 1.0), (start + 0.37 * PERIOD, 0.0)]);
        }
    }
    expected.push((5.0 * PERIOD, 1.0));
    assert_edges(&wave, "XOR1_out", &expected);
    assert_edges(&wave, "AND1_out", &[]);
    assert_stride_invariant(&value);
}

/// Shutdown and restart by an enable comparator inside and between the pulses
/// of each kind of modulator.
#[test]
fn an_enable_signal_cuts_and_restores_the_gates_at_its_own_instant() {
    let enabled = |parts: Value, nets: Value| {
        merge(
            bridge(parts, nets),
            json!({
                "ON": step(2.13 * PERIOD, 1.0, 0.0),
                "BACK": step(3.27 * PERIOD, 0.0, 1.0),
                "LEVEL": {"type": "sum", "parameters": {"inputs": "++", "iconShape": "rectangular"}},
                "HALF": constant(0.5),
                "EN": comparator(),
                "AND1": logic("and", 2),
                "AND2": logic("and", 2)
            }),
            json!({
                "on": ["ON.out", "LEVEL.in1"],
                "back": ["BACK.out", "LEVEL.in2"],
                "level": ["LEVEL.out", "EN.plus"],
                "half": ["HALF.out", "EN.minus"],
                "enable": ["EN.out", "AND1.in2", "AND2.in2"],
                "g1": ["AND1.out", "Q1.g"],
                "g2": ["AND2.out", "Q2.g"]
            }),
        )
    };
    let pwm = enabled(
        json!({
            "PWM": {"type": "pwm", "parameters": {"frequency_Hz": 1.0 / PERIOD, "duty": 0.5},
                    "record": {"output": true}},
            "NOT1": not()
        }),
        json!({"a": ["PWM.out", "NOT1.in", "AND1.in1"], "b": ["NOT1.out", "AND2.in1"]}),
    );
    let digital = enabled(
        json!({"DUTY": constant(0.4), "DPWM": digital_pwm(0.4, DEAD_TIME)}),
        json!({
            "duty": ["DUTY.out", "DPWM.duty"],
            "a": ["DPWM.gateA", "AND1.in1"],
            "b": ["DPWM.gateB", "AND2.in1"]
        }),
    );
    let phase_shift = enabled(
        json!({
            "F": constant(1.0 / PERIOD),
            "PH": constant(90.0),
            "PSPWM": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
                "deadTime_s": DEAD_TIME, "minFrequency_Hz": 50_000, "maxFrequency_Hz": 200_000
            }}
        }),
        json!({
            "f": ["F.out", "PSPWM.frequency"],
            "ph": ["PH.out", "PSPWM.phase"],
            "a": ["PSPWM.gateA", "AND1.in1"],
            "b": ["PSPWM.gateB", "AND2.in1"]
        }),
    );
    for (value, high, low) in [
        (pwm, "PWM_out", "NOT1_out"),
        (digital, "DPWM_gateA", "DPWM_gateB"),
        (phase_shift, "PSPWM_gateA", "PSPWM_gateB"),
    ] {
        let wave = run(&value);
        assert_edges(
            &wave,
            "EN_out",
            &[(2.13 * PERIOD, 0.0), (3.27 * PERIOD, 1.0)],
        );
        assert_drive(
            &wave,
            &[
                ("AND1_out", "and", &[high, "EN_out"]),
                ("AND2_out", "and", &[low, "EN_out"]),
            ],
            ["AND1_out", "AND2_out"],
        );
        // 2.13 T lies inside a high-side pulse of every modulator.
        let cut = edges(&wave, column(&wave, "AND1_out"));
        assert!(
            cut.iter().any(
                |&(time, level)| level == 0.0 && (time - 2.13 * PERIOD).abs() <= EDGE_TOLERANCE
            ),
            "{high}: {cut:?}"
        );
        assert_stride_invariant(&value);
    }
}

/// Inputs that change in opposite directions at one instant leave the output as
/// it was: the gate gets no pulse of zero width, not even a recorded one.
#[test]
fn opposite_changes_at_one_instant_make_no_pulse() {
    let comparators = bridge(
        json!({
            "S": step(1.37 * PERIOD, 0.0, 1.0),
            "HALF": constant(0.5),
            "A": comparator(),
            "B": comparator()
        }),
        json!({
            "s": ["S.out", "A.plus", "B.minus"],
            "half": ["HALF.out", "A.minus", "B.plus"],
            "a": ["A.out"], "b": ["B.out"]
        }),
    );
    // Two modulators with the same schedule publish one after the other.
    let modulators = bridge(
        json!({
            "DUTY": constant(0.4),
            "D1": digital_pwm(0.4, 0.0),
            "D2": digital_pwm(0.4, 0.0)
        }),
        json!({
            "duty": ["DUTY.out", "D1.duty", "D2.duty"],
            "a": ["D1.gateA"], "b": ["D2.gateB"]
        }),
    );
    for (mut value, a, b) in [
        (comparators, "A_out", "B_out"),
        (modulators, "D1_gateA", "D2_gateB"),
    ] {
        for (id, kind) in [("AND1", "and"), ("OR1", "or"), ("XOR1", "xor")] {
            value["parts"][id] = logic(kind, 2);
            for (net, pin) in [("a", "in1"), ("b", "in2")] {
                let pins = value["nets"][net].as_array_mut().unwrap();
                pins.push(json!(format!("{id}.{pin}")));
            }
        }
        value["nets"]["g1"] = json!(["OR1.out", "Q1.g"]);
        value["nets"]["g2"] = json!(["AND1.out", "Q2.g"]);
        let wave = run(&value);
        assert_drive(
            &wave,
            &[
                ("AND1_out", "and", &[a, b]),
                ("OR1_out", "or", &[a, b]),
                ("XOR1_out", "xor", &[a, b]),
            ],
            ["OR1_out", "AND1_out"],
        );
        assert!(!edges(&wave, column(&wave, a)).is_empty(), "{a} changes");
        for output in ["AND1_out", "OR1_out", "XOR1_out"] {
            assert_edges(&wave, output, &[]);
        }
    }
}

/// The AND-OR selection that swaps the two gates of a leg. The dead time of the
/// modulator passes unchanged and the swap itself never turns both switches on.
#[test]
fn and_or_selection_swaps_the_gates_and_keeps_the_dead_time() {
    let value = bridge(
        json!({
            "DUTY": constant(0.4),
            "DPWM": digital_pwm(0.4, DEAD_TIME),
            "S": step(2.13 * PERIOD, 0.0, 1.0),
            "HALF": constant(0.5),
            "SEL": comparator(),
            "NOT1": not(),
            "AND1": logic("and", 2), "AND2": logic("and", 2),
            "AND3": logic("and", 2), "AND4": logic("and", 2),
            "OR1": logic("or", 2), "OR2": logic("or", 2)
        }),
        json!({
            "duty": ["DUTY.out", "DPWM.duty"],
            "s": ["S.out", "SEL.plus"],
            "half": ["HALF.out", "SEL.minus"],
            "swap": ["SEL.out", "NOT1.in", "AND2.in1", "AND4.in1"],
            "keep": ["NOT1.out", "AND1.in1", "AND3.in1"],
            "a": ["DPWM.gateA", "AND1.in2", "AND4.in2"],
            "b": ["DPWM.gateB", "AND2.in2", "AND3.in2"],
            "h1": ["AND1.out", "OR1.in1"], "h2": ["AND2.out", "OR1.in2"],
            "l1": ["AND3.out", "OR2.in1"], "l2": ["AND4.out", "OR2.in2"],
            "g1": ["OR1.out", "Q1.g"], "g2": ["OR2.out", "Q2.g"]
        }),
    );
    let wave = run(&value);
    assert_drive(
        &wave,
        &[
            ("NOT1_out", "not", &["SEL_out"]),
            ("AND1_out", "and", &["NOT1_out", "DPWM_gateA"]),
            ("AND2_out", "and", &["SEL_out", "DPWM_gateB"]),
            ("OR1_out", "or", &["AND1_out", "AND2_out"]),
            ("OR2_out", "or", &["AND3_out", "AND4_out"]),
        ],
        ["OR1_out", "OR2_out"],
    );
    let swap = 2.13 * PERIOD;
    let [a, b, g1, g2] =
        ["DPWM_gateA", "DPWM_gateB", "OR1_out", "OR2_out"].map(|name| column(&wave, name));
    for row in wave.rows() {
        let before = (row[a], row[b]);
        let gates = (row[g1], row[g2]);
        if row[0] < swap - EDGE_TOLERANCE {
            assert_eq!(gates, before, "{} s", row[0]);
        } else if row[0] > swap + EDGE_TOLERANCE {
            assert_eq!(gates, (before.1, before.0), "{} s", row[0]);
        }
    }
    // Between the fall of one gate and the rise of the other both stay off for
    // the modulator's dead time, except at the swap, where they change together.
    let mut changes: Vec<_> = [g1, g2]
        .into_iter()
        .flat_map(|gate| edges(&wave, gate))
        .collect();
    changes.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
    let gaps: Vec<_> = changes
        .windows(2)
        .filter(|pair| (pair[0].1, pair[1].1) == (0.0, 1.0))
        .map(|pair| pair[1].0 - pair[0].0)
        .collect();
    assert_eq!(
        gaps.iter().filter(|&&gap| gap == 0.0).count(),
        1,
        "{gaps:?}"
    );
    assert!(gaps.len() > 8, "{gaps:?}");
    for gap in gaps.into_iter().filter(|&gap| gap != 0.0) {
        assert!((gap - DEAD_TIME).abs() <= EDGE_TOLERANCE, "{gap}");
    }
    assert_stride_invariant(&value);
}

/// Logic of a modulator gate that drives no switch is recorded at the changes of
/// all its inputs, although nothing else needs the comparator's crossings.
#[test]
fn recorded_logic_follows_every_input_without_driving_a_switch() {
    let mut value = bridge(
        json!({
            "DUTY": constant(0.4),
            "DPWM": digital_pwm(0.4, DEAD_TIME),
            "CMD": constant(0.55),
            "CAR": carrier(false),
            "CMP": comparator(),
            "XOR1": logic("xor", 2)
        }),
        json!({
            "duty": ["DUTY.out", "DPWM.duty"],
            "cmd": ["CMD.out", "CMP.plus"],
            "car": ["CAR.out", "CMP.minus"],
            "a": ["DPWM.gateA", "Q1.g", "XOR1.in1"],
            "b": ["DPWM.gateB", "Q2.g"],
            "c": ["CMP.out", "XOR1.in2"]
        }),
    );
    let check = |value: &Value| {
        let wave = run(value);
        assert_drive(
            &wave,
            &[("XOR1_out", "xor", &["DPWM_gateA", "CMP_out"])],
            ["DPWM_gateA", "DPWM_gateB"],
        );
        let found = edges(&wave, column(&wave, "XOR1_out"));
        assert!(
            found
                .iter()
                .any(|&(time, _)| (time - 0.275 * PERIOD).abs() <= EDGE_TOLERANCE),
            "{found:?}"
        );
        assert_stride_invariant(value);
    };
    check(&value);
    // Without a modulator the output is a signal like any other: logic of any
    // values may feed a gain.
    value["parts"]["XOR1"] = logic("xor", 3);
    value["parts"]["G"] = json!({"type": "gain", "parameters": {"gain": 3.0},
        "record": {"output": true}});
    value["parts"]["TINY"] = constant(-1e-300);
    value["nets"]["a"] = json!(["DPWM.gateA", "Q1.g"]);
    value["nets"]["tiny"] = json!(["TINY.out", "XOR1.in1", "XOR1.in3"]);
    value["nets"]["x"] = json!(["XOR1.out", "G.in"]);
    let wave = run(&value);
    let [cmp, out, gain] = ["CMP_out", "XOR1_out", "G_out"].map(|name| column(&wave, name));
    for row in wave.rows() {
        assert_eq!(row[out], row[cmp], "{} s", row[0]);
        assert_eq!(row[gain], 3.0 * row[out], "{} s", row[0]);
    }
}

/// Logic of a modulator gate that no switch gate reads is an observer, like any
/// other recorded block. The PWM and the comparator it reads must not split the
/// steps of the power stage, yet their own instants must still show in it.
#[test]
fn logic_of_modulator_gates_that_drives_no_switch_leaves_the_power_stage_alone() {
    const FALL: f64 = 3.273e-6;
    const STEP: f64 = 51.373e-6;
    let mut digital: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    digital.as_object_mut().unwrap().remove("routes");
    digital["simulation"]["stopTime_s"] = json!(100e-6);
    let mut phase_shift = merge(
        digital.clone(),
        json!({
            "F": constant(250e3), "PH": constant(0.0),
            "PS": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
                "deadTime_s": 2e-8, "minFrequency_Hz": 200e3, "maxFrequency_Hz": 300e3
            }}
        }),
        json!({"f": ["F.out", "PS.frequency"], "ph": ["PH.out", "PS.phase"]}),
    );
    for (net, pin, tag) in [
        ("gate_high", "PS.gateA", "Tag_gH_1.p"),
        ("gate_low", "PS.gateB", "Tag_gL_1.p"),
    ] {
        phase_shift["nets"][net] = json!([pin, tag]);
    }
    let shared = merge(
        digital.clone(),
        json!({"GATE": logic("and", 2), "ONE": constant(1.0)}),
        json!({
            "gate_high": ["DPWM1.gateA", "GATE.in1"],
            "one": ["ONE.out", "GATE.in2"],
            "driven": ["GATE.out", "Tag_gH_1.p"]
        }),
    );
    let pwm = json!({"type": "pwm", "record": {"output": true},
        "parameters": {"frequency_Hz": 1.0 / PERIOD, "duty": FALL / PERIOD}});
    // The base circuit, the added blocks, the pins they add to the base's nets,
    // their own nets and the truth of each recorded output.
    type Truth<'a> = (&'a str, &'a str, &'a [&'a str]);
    let cases: [(&Value, Value, &[(&str, &str)], Value, &[Truth]); 4] = [
        (
            &digital,
            json!({"EX": pwm, "OBS": logic("and", 2)}),
            &[("gate_high", "OBS.in1")],
            json!({"ex": ["EX.out", "OBS.in2"]}),
            &[("OBS_out", "and", &["DPWM1_gateA", "EX_out"])],
        ),
        (
            &phase_shift,
            json!({
                "EX": comparator(), "SAW": carrier(true), "LEVEL": constant(FALL / PERIOD),
                "OBS": logic("xor", 2)
            }),
            &[("gate_high", "OBS.in1")],
            json!({
                "saw": ["SAW.out", "EX.minus"],
                "level": ["LEVEL.out", "EX.plus"],
                "ex": ["EX.out", "OBS.in2"]
            }),
            &[("OBS_out", "xor", &["PS_gateA", "EX_out"])],
        ),
        (
            &digital,
            json!({
                "EX": pwm, "NB": not(), "OBS": logic("or", 2), "NOBS": not(),
                "LAST": logic("xor", 2)
            }),
            &[("gate_low", "NB.in")],
            json!({
                "nb": ["NB.out", "OBS.in1"],
                "ex": ["EX.out", "OBS.in2", "LAST.in2"],
                "obs": ["OBS.out", "NOBS.in"],
                "nobs": ["NOBS.out", "LAST.in1"]
            }),
            &[
                ("NB_out", "not", &["DPWM1_gateB"]),
                ("OBS_out", "or", &["NB_out", "EX_out"]),
                ("NOBS_out", "not", &["OBS_out"]),
                ("LAST_out", "xor", &["NOBS_out", "EX_out"]),
            ],
        ),
        (
            &shared,
            json!({"EX": pwm, "ST": step(STEP, 0.0, 1.0), "OBS": logic("xor", 3)}),
            &[("driven", "OBS.in1")],
            json!({"ex": ["EX.out", "OBS.in2"], "st": ["ST.out", "OBS.in3"]}),
            &[
                ("GATE_out", "and", &["DPWM1_gateA"]),
                ("OBS_out", "xor", &["GATE_out", "EX_out", "ST_out"]),
            ],
        ),
    ];
    for (index, (base, parts, taps, nets, truths)) in cases.into_iter().enumerate() {
        for method in ["trapezoidal", "backwardEuler"] {
            let mut base = base.clone();
            base["simulation"]["integrationMethod"] = json!(method);
            let mut watch = merge(base.clone(), parts.clone(), nets.clone());
            for &(net, pin) in taps {
                watch["nets"][net].as_array_mut().unwrap().push(json!(pin));
            }
            // With an output step the observers add no row either.
            let [thinned, thinned_watch] = [&base, &watch].map(run);
            assert_eq!(thinned.rows().len(), thinned_watch.rows().len());
            assert_common_trace_bits(&thinned, &thinned_watch);
            for value in [&mut base, &mut watch] {
                value["simulation"]
                    .as_object_mut()
                    .unwrap()
                    .remove("outputStep_s");
            }
            let wave = run(&watch);
            assert_common_trace_bits(&run(&base), &wave);

            assert_truths(&wave, truths);
            let falls: Vec<_> = edges(&wave, column(&wave, "EX_out"))
                .into_iter()
                .filter(|&(_, level)| level == 0.0)
                .map(|(time, _)| time)
                .collect();
            assert_eq!(falls.len(), 10, "case {index} {method}");
            for (k, time) in falls.iter().enumerate() {
                assert!(
                    (time - (k as f64 * PERIOD + FALL)).abs() <= EDGE_TOLERANCE,
                    "case {index} {method}: EX falls at {time} s"
                );
            }
            let obs = edges(&wave, column(&wave, "OBS_out"));
            if parts["ST"].is_object() {
                assert!(
                    obs.iter()
                        .any(|(edge, _)| (edge - STEP).abs() <= EDGE_TOLERANCE)
                );
            }
            assert!(
                falls
                    .iter()
                    .any(|time| obs.iter().any(|(edge, _)| edge == time)),
                "case {index} {method}: no fall of EX reaches OBS"
            );
        }
    }
}

/// Both zeros are false and any other value is true, for every combination of
/// two to eight inputs.
#[test]
fn truth_tables_hold_for_two_to_eight_inputs() {
    let (no, yes) = ([0.0, -0.0], [1.0, -1.0, 1e-300, 7.5]);
    for count in 2..=8 {
        for pattern in 0..1usize << count {
            let values: Vec<_> = (0..count)
                .map(|i| match pattern >> i & 1 {
                    0 => no[(pattern + i) % no.len()],
                    _ => yes[(pattern + i) % yes.len()],
                })
                .collect();
            let mut value = json!({
                "version": 35, "layout": {}, "nets": {},
                "simulation": {"timeStep_s": 1.0, "stopTime_s": 1.0},
                "parts": {"A": logic("and", count), "O": logic("or", count), "X": logic("xor", count)}
            });
            for (i, &level) in values.iter().enumerate() {
                let n = i + 1;
                value["parts"][format!("C{n}")] = constant(level);
                value["nets"][format!("n{n}")] = json!([
                    format!("C{n}.out"),
                    format!("A.in{n}"),
                    format!("O.in{n}"),
                    format!("X.in{n}")
                ]);
            }
            let truths = pattern.count_ones() as usize;
            let expected = [truths == count, truths > 0, truths % 2 == 1].map(f64::from);
            let wave = run(&value);
            for row in wave.rows() {
                let found = ["A_out", "O_out", "X_out"].map(|name| row[column(&wave, name)]);
                assert_eq!(found, expected, "{values:?}");
            }
        }
    }
}

/// Put a pass-through logic block before every NMOS gate of a sheet.
fn pass_gates_through(sheet: &mut Value, kind: &str, other: f64) -> usize {
    let gates: Vec<_> = sheet["parts"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, part)| part["type"] == "nmos")
        .map(|(id, _)| id.clone())
        .collect();
    let mut constants = Vec::new();
    for (index, id) in gates.iter().enumerate() {
        let block = format!("PASS{index}");
        let gate = json!(format!("{id}.g"));
        for pins in sheet["nets"].as_object_mut().unwrap().values_mut() {
            for pin in pins.as_array_mut().unwrap() {
                if *pin == gate {
                    *pin = json!(format!("{block}.in1"));
                }
            }
        }
        let mut part = logic(kind, 2);
        part.as_object_mut().unwrap().remove("record");
        sheet["parts"][&block] = part;
        sheet["nets"][format!("pass{index}")] = json!([format!("{block}.out"), gate]);
        constants.push(json!(format!("{block}.in2")));
    }
    if !gates.is_empty() {
        sheet["parts"]["PASSLEVEL"] = constant(other);
        constants.push(json!("PASSLEVEL.out"));
        sheet["nets"]["passLevel"] = constants.into();
    }
    // Fixed drawings name the terminals that moved to the logic blocks.
    for key in ["bends", "routes"] {
        sheet.as_object_mut().unwrap().remove(key);
    }
    gates.len()
}

fn assert_same_waves(name: &str, expected: &Waveform, found: &Waveform) {
    let names =
        |wave: &Waveform| -> Vec<_> { wave.channels().iter().map(|c| c.name.clone()).collect() };
    assert_eq!(names(expected), names(found), "{name}");
    let bits = |wave: &Waveform| -> Vec<Vec<u64>> {
        wave.rows()
            .map(|row| row.iter().map(|v| v.to_bits()).collect())
            .collect()
    };
    assert!(bits(expected) == bits(found), "{name} differs");
}

fn assert_pass_through(name: &str, value: &Value) {
    let direct = run(value);
    for (kind, other) in [("and", 1.0), ("or", 0.0), ("xor", 0.0)] {
        let mut logic = value.clone();
        let mut gates = pass_gates_through(&mut logic, kind, other);
        if let Some(definitions) = logic.get_mut("subcircuits") {
            let definitions = definitions.as_object_mut().unwrap();
            for definition in definitions.values_mut() {
                gates += pass_gates_through(definition, kind, other);
            }
        }
        assert!(gates > 0, "{name} has gates");
        assert_same_waves(&format!("{name} through {kind}"), &direct, &run(&logic));
    }
}

#[test]
fn pass_through_logic_gives_the_bits_of_the_direct_drive() {
    let ties = comparator_tie_cases()
        .map(|(command, sawtooth)| comparator_bridge(command, carrier(sawtooth)));
    let chains = switching_chain_cases().map(|(value, ..)| value);
    let initial = initial_gate_cases().map(|(value, _)| value);
    let soc = ["backwardEuler", "trapezoidal"]
        .map(|method| digital_pwm_soc_fixture("DPWM.gateB", method));
    for (index, value) in ties
        .iter()
        .chain(&chains)
        .chain(&initial)
        .chain(&soc)
        .enumerate()
    {
        assert_pass_through(&format!("bridge {index}"), value);
        // An XOR with 1 is the NOT it replaces.
        if value["parts"]["NOT1"].is_object() && index < ties.len() + chains.len() + initial.len() {
            let mut inverted = value.clone();
            let mut block = logic("xor", 2);
            block["record"] = value["parts"]["NOT1"]["record"].clone();
            inverted["parts"]["NOT1"] = block;
            inverted["parts"]["ONE"] = constant(1.0);
            inverted["nets"]["one"] = json!(["ONE.out", "NOT1.in2"]);
            for pins in inverted["nets"].as_object_mut().unwrap().values_mut() {
                for pin in pins.as_array_mut().unwrap() {
                    if *pin == json!("NOT1.in") {
                        *pin = json!("NOT1.in1");
                    }
                }
            }
            assert_same_waves(
                &format!("bridge {index} inverted"),
                &run(value),
                &run(&inverted),
            );
        }
    }
}

#[test]
fn pass_through_logic_keeps_the_examples() {
    for (name, source) in [
        (
            "synchronous-buck",
            include_str!("../../../examples/synchronous-buck.litzsim"),
        ),
        (
            "interleaved-buck",
            include_str!("../../../examples/interleaved-buck.litzsim"),
        ),
        (
            "digital-pwm-buck",
            include_str!("../../../examples/digital-pwm-buck.litzsim"),
        ),
        (
            "clllc-current-loop",
            include_str!("../../../examples/clllc-current-loop.litzsim"),
        ),
    ] {
        assert_pass_through(name, &serde_json::from_str(source).unwrap());
    }
}

fn rejection(value: &Value) -> (String, String) {
    let error = simulate(&document(value), || false).unwrap_err();
    (error.target_id.unwrap_or_default(), error.message)
}

#[test]
fn only_switching_signals_and_constants_drive_a_gate_through_logic() {
    let base = merge(
        comparator_bridge(constant(0.3), carrier(false)),
        json!({"AND1": logic("and", 2), "ONE": constant(1.0)}),
        json!({
            "high": ["CMP.out", "NOT1.in", "AND1.in1"],
            "one": ["ONE.out", "AND1.in2"],
            "g1": ["AND1.out", "Q1.g"]
        }),
    );
    run(&base);

    // A continuous signal is named with the logic block that reads it.
    let mut continuous = base.clone();
    continuous["nets"]["carrier"] = json!(["CAR.out", "CMP.minus", "AND1.in2"]);
    continuous["nets"]["one"] = json!(["ONE.out"]);
    let (target, message) = rejection(&continuous);
    assert_eq!(target, "AND1");
    assert!(
        message.contains("AND1 drives Q1.g but reads CAR.out"),
        "{message}"
    );

    // The same signal behind a NOT and an OR in front of the gate's AND.
    let nested = merge(
        base.clone(),
        json!({"OR1": logic("or", 2), "NOT2": not()}),
        json!({
            "carrier": ["CAR.out", "CMP.minus", "NOT2.in"],
            "one": ["ONE.out", "OR1.in1"],
            "inverted": ["NOT2.out", "OR1.in2"],
            "or": ["OR1.out", "AND1.in2"]
        }),
    );
    let (target, message) = rejection(&nested);
    assert_eq!(target, "NOT2");
    assert!(
        message.contains("NOT2 drives Q1.g through AND1 but reads CAR.out"),
        "{message}"
    );

    // Logic that reads its own output, alone and behind a NOT.
    let mut cycle = base.clone();
    cycle["nets"]["one"] = json!(["ONE.out"]);
    cycle["nets"]["g1"] = json!(["AND1.out", "AND1.in2", "Q1.g"]);
    let (_, message) = rejection(&cycle);
    assert!(message.starts_with("Algebraic loop: AND1"), "{message}");
    let long = merge(
        cycle,
        json!({"NOT2": not()}),
        json!({"g1": ["AND1.out", "NOT2.in"], "back": ["NOT2.out", "AND1.in2", "Q1.g"]}),
    );
    let (_, message) = rejection(&long);
    assert!(message.starts_with("Algebraic loop: "), "{message}");

    // Logic of a modulator gate, and a NOT of it, stay in the gate drive.
    let digital = merge(
        bridge(
            json!({
                "DUTY": constant(0.3), "DPWM": digital_pwm(0.3, 0.0), "ONE": constant(1.0),
                "AND1": logic("and", 2), "NOT1": not(),
                "G": {"type": "gain", "parameters": {"gain": 1}}
            }),
            json!({
                "duty": ["DUTY.out", "DPWM.duty"],
                "a": ["DPWM.gateA", "AND1.in1"],
                "one": ["ONE.out", "AND1.in2"],
                "g1": ["AND1.out", "Q1.g", "NOT1.in"],
                "g2": ["NOT1.out", "Q2.g"]
            }),
        ),
        json!({}),
        json!({}),
    );
    for (net, text) in [
        (
            "g1",
            "G.in cannot use AND1.out: logic of a digital PWM gate",
        ),
        (
            "g2",
            "G.in cannot use NOT1.out: a NOT of a digital PWM gate",
        ),
    ] {
        let mut value = digital.clone();
        value["nets"][net]
            .as_array_mut()
            .unwrap()
            .push(json!("G.in"));
        let (target, message) = rejection(&value);
        assert_eq!(target, "G");
        assert!(message.contains(text), "{message}");
    }
    // A loop through logic that also reads a modulator gate is still a loop.
    let mut value = digital;
    value["parts"].as_object_mut().unwrap().remove("G");
    value["nets"]["one"] = json!(["ONE.out"]);
    value["nets"]["g2"] = json!(["NOT1.out", "Q2.g", "AND1.in2"]);
    let (_, message) = rejection(&value);
    assert!(message.starts_with("Algebraic loop: "), "{message}");
}

fn stored(document: &Document) -> Value {
    serde_json::from_slice(&document.to_bytes()).unwrap()
}

#[test]
fn v29_files_only_change_their_number_and_logic_blocks_reopen() {
    const V29: &str = include_str!("../../../tests/fixtures/v29/synchronous-buck.litzsim");
    let (opened, version) = Document::from_bytes_with_version(V29.as_bytes()).unwrap();
    assert_eq!(version, Some(29));
    let mut expected: Value = serde_json::from_str(V29).unwrap();
    expected["version"] = json!(35);
    assert_eq!(stored(&opened), expected);

    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "add", "type": "and", "grid": [40, 10]},
        {"op": "add", "type": "or", "grid": [40, 20]},
        {"op": "add", "type": "xor", "grid": [40, 30]},
        {"op": "setParameter", "id": "OR1", "key": "inputCount", "value": 5},
        {"op": "connect", "a": "CMP1.out", "b": "OR1.in5"}
    ]))
    .unwrap();
    let edited = apply(&opened, &opened.revision(), &ops).unwrap().document;
    let parts = stored(&edited)["parts"].clone();
    for (id, kind, count) in [
        ("AND1", "and", 2.0),
        ("OR1", "or", 5.0),
        ("XOR1", "xor", 2.0),
    ] {
        assert_eq!(parts[id]["type"], kind);
        assert_eq!(parts[id]["parameters"], json!({"inputCount": count}));
    }
    let (reopened, version) = Document::from_bytes_with_version(&edited.to_bytes()).unwrap();
    assert_eq!(version, None);
    assert_eq!(reopened, edited);

    // A connected input keeps the count, and the count stays in its range.
    let set = |count: Value| {
        let ops: Vec<Operation> = serde_json::from_value(json!([
            {"op": "setParameter", "id": "OR1", "key": "inputCount", "value": count}
        ]))
        .unwrap();
        apply(&edited, &edited.revision(), &ops)
    };
    let message = set(json!(4)).unwrap_err().message;
    assert!(message.contains("Disconnect OR1.in5"), "{message}");
    for count in [json!(1), json!(9), json!(2.5), json!(-2), json!("N")] {
        let error = set(count).unwrap_err();
        assert_eq!(error.message, "inputCount must be an integer from 2 to 8");
    }
    set(json!(8)).unwrap();
}
