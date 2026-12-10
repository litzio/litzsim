use litzsim_core::waves::Waveform;
use litzsim_core::{circuit::Document, solver::simulate};
use serde_json::{Value, json};
use std::f64::consts::{PI, TAU};

const TOLERANCE: f64 = 1e-13;

fn run(value: &Value) -> Waveform {
    let doc = Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap();
    simulate(&doc, || false).unwrap()
}

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|channel| channel.name == name)
        .unwrap_or_else(|| panic!("missing channel {name}"))
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

fn example() -> Value {
    serde_json::from_str(include_str!("../../../examples/clarke-park.litzsim")).unwrap()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= TOLERANCE,
        "{actual} vs {expected}"
    );
}

#[test]
fn round_trip_restores_unbalanced_phases_and_records_every_output() {
    for alignment in ["cos", "sin"] {
        let mut value = example();
        value["parts"]["PARK"]["parameters"]["alignment"] = json!(alignment);
        value["parts"]["IPARK"]["parameters"]["alignment"] = json!(alignment);
        let waveform = run(&value);
        let names = [
            "CLARKE_alpha",
            "CLARKE_beta",
            "CLARKE_zero",
            "PARK_d",
            "PARK_q",
            "IPARK_alpha",
            "IPARK_beta",
            "ICLARKE_a",
            "ICLARKE_b",
            "ICLARKE_c",
        ];
        let channels = names.map(|name| column(&waveform, name));
        assert_eq!(waveform.channels().len(), channels.len() + 1);
        for row in waveform.rows() {
            let [alpha, beta, zero, d, q, alpha_back, beta_back, a, b, c] =
                channels.map(|index| row[index]);
            close(alpha, 2.0);
            close(beta, 2.0 / 3.0_f64.sqrt());
            close(zero, 1.0);
            close(alpha_back, alpha);
            close(beta_back, beta);
            close(a, 3.0);
            close(b, 1.0);
            close(c, -1.0);
            if row[0] == 0.0 {
                let (expected_d, expected_q) = if alignment == "cos" {
                    (alpha, beta)
                } else {
                    (-beta, alpha)
                };
                close(d, expected_d);
                close(q, expected_q);
            }
        }
    }
}

#[test]
fn balanced_cosines_produce_dc_in_both_alignments_and_round_trip_without_zero() {
    for (alignment, expected_d, expected_q) in [("cos", 1.0, 0.0), ("sin", 0.0, 1.0)] {
        let mut value = example();
        value["parts"]["CLARKE"]["parameters"] = json!({});
        value["parts"]["ICLARKE"]["parameters"] = json!({});
        value["parts"]["PARK"]["parameters"] = if alignment == "cos" {
            json!({})
        } else {
            json!({"alignment": alignment})
        };
        value["parts"]["IPARK"]["parameters"] = value["parts"]["PARK"]["parameters"].clone();
        value["nets"].as_object_mut().unwrap().remove("zero");
        for (phase, shift) in [("A", 0.0), ("B", -TAU / 3.0), ("C", TAU / 3.0)] {
            value["parts"][phase] = json!({"type": "cos", "parameters": {}});
            let offset = format!("{phase}_OFFSET");
            let sum = format!("{phase}_SUM");
            value["parts"][&offset] = constant(shift);
            value["parts"][&sum] =
                json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
            value["nets"][format!("{phase}_offset")] =
                json!([format!("{offset}.out"), format!("{sum}.in2")]);
            value["nets"][format!("{phase}_angle")] =
                json!([format!("{sum}.out"), format!("{phase}.in")]);
            value["nets"]["theta"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{sum}.in1")));
        }
        value["parts"]["THETA"]["record"] = json!({"output": true});
        let waveform = run(&value);
        let theta_column = column(&waveform, "THETA_out");
        let columns = ["PARK_d", "PARK_q", "ICLARKE_a", "ICLARKE_b", "ICLARKE_c"]
            .map(|name| column(&waveform, name));
        assert!(
            waveform
                .channels()
                .iter()
                .all(|channel| channel.name != "CLARKE_zero")
        );
        for row in waveform.rows() {
            let [d, q, a, b, c] = columns.map(|index| row[index]);
            let theta = row[theta_column];
            close(d, expected_d);
            close(q, expected_q);
            close(a, theta.cos());
            close(b, (theta - TAU / 3.0).cos());
            close(c, (theta + TAU / 3.0).cos());
        }
    }
}

#[test]
#[ignore = "#269: two Park threshold crossings inside one step are missed"]
fn comparator_finds_two_crossings_on_the_secondary_park_output() {
    let value = json!({
        "version": 17, "layout": {},
        "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {
            "A": constant(-1.0), "B": constant(0.0), "REF": constant(0.5),
            "THETA": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": PI, "finalValue": 10}},
            "PARK": {"type": "alphaBetaToDq", "parameters": {}},
            "CMP": {"type": "comparator", "parameters": {}, "record": {"output": true}}
        },
        "nets": {
            "a": ["A.out", "PARK.alpha"], "b": ["B.out", "PARK.beta"],
            "theta": ["THETA.out", "PARK.theta"], "q": ["PARK.q", "CMP.plus"],
            "reference": ["REF.out", "CMP.minus"]
        }
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
    let waveform = simulate(&doc, || false).unwrap();
    let output = column(&waveform, "CMP_out");
    let mut level = 0.0;
    let mut edges = Vec::new();
    for row in waveform.rows() {
        if row[output] != level {
            level = row[output];
            edges.push((row[0], level));
        }
    }
    // q = sin(pi*t). Both ends of the sole grid step lie below 0.5.
    assert_eq!(edges.len(), 2, "{edges:?}");
    for ((time, level), (expected, expected_level)) in
        edges.into_iter().zip([(1.0 / 6.0, 1.0), (5.0 / 6.0, 0.0)])
    {
        assert!((time - expected).abs() <= 1e-12, "{time} vs {expected}");
        assert_eq!(level, expected_level);
    }
}

#[test]
fn sensor_deferred_secondary_output_drives_resistance_and_probe() {
    let waveform = run(&json!({
        "version": 17, "layout": {},
        "simulation": {"timeStep_s": 1e-4, "stopTime_s": 1e-3},
        "parts": {
            "V": {"type": "dc", "parameters": {"voltage_V": 4}},
            "GND": {"type": "ground", "parameters": {}},
            "R": {"type": "variableResistor", "parameters": {}, "record": {"current": true}},
            "VS": {"type": "voltageSensor", "parameters": {"gain": 0.5}},
            "ZERO": constant(0.0),
            "IPARK": {"type": "dqToAlphaBeta", "parameters": {}},
            "VP": {"type": "voltageProbe", "parameters": {}}
        },
        "nets": {
            "positive": ["V.p", "VS.p", "R.p"], "ground": ["V.n", "VS.n", "R.n", "GND.ref"],
            "q": ["VS.out", "IPARK.q"], "zero": ["ZERO.out", "IPARK.d", "IPARK.theta"],
            "beta": ["IPARK.beta", "R.r", "VP.p"]
        }
    }));
    let current = column(&waveform, "R_A");
    let probe = column(&waveform, "VP");
    for row in waveform.rows() {
        close(row[current], 2.0);
        close(row[probe], 2.0);
    }
}

#[test]
fn secondary_output_updates_at_a_zero_duty_late_sample() {
    let waveform = run(&json!({
        "version": 17, "layout": {},
        "simulation": {"timeStep_s": 0.125, "stopTime_s": 1.0},
        "parts": {
            "ZERO": constant(0.0), "Q": constant(2.0),
            "PWM": {"type": "dutyPwm", "parameters": {"frequency_Hz": 1.0}},
            "SAMPLE": {"type": "sampler", "parameters": {"soc": {"mode": "onCenter", "pwm": "PWM"}}},
            "IPARK": {"type": "dqToAlphaBeta", "parameters": {}, "record": {"output": true}}
        },
        "nets": {
            "zero": ["ZERO.out", "PWM.duty", "IPARK.d", "IPARK.theta"],
            "q": ["Q.out", "SAMPLE.in"],
            "held": ["SAMPLE.out", "IPARK.q"]
        }
    }));
    // A duty of zero schedules the sample exactly at the latch. The output
    // at that boundary must already reflect the sample, before any grid step.
    let beta = column(&waveform, "IPARK_beta");
    let first = waveform.rows().next().unwrap();
    assert_eq!(first[0], 0.0);
    close(first[beta], 2.0);
}
