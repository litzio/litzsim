//! Transfer function acceptance tests against analytic solutions. The
//! trapezoidal limits are fixed in docs/spikes/2026-12-06-transfer-function.md,
//! about three times the leading error term `(ph)²/12`, before these results.

use litzsim_core::circuit::Document;
use litzsim_core::solver::{simulate, simulate_with_warnings};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};
use std::f64::consts::TAU;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn column(wave: &Waveform, channel: &str) -> usize {
    wave.channels()
        .iter()
        .position(|c| c.name == channel)
        .unwrap()
}

/// `(time, value)` of `channel` after each evaluation. A boundary records
/// the held left value before the new output, so keep the last row at a time.
fn evaluated(wave: &Waveform, channel: &str) -> Vec<(f64, f64)> {
    let out = column(wave, channel);
    let mut rows: Vec<(f64, f64)> = Vec::new();
    for row in wave.rows() {
        match rows.last_mut() {
            Some(last) if last.0 == row[0] => last.1 = row[out],
            _ => rows.push((row[0], row[out])),
        }
    }
    rows
}

fn output(wave: &Waveform) -> Vec<(f64, f64)> {
    evaluated(wave, "TF_out")
}

fn transfer(numerator: &[f64], denominator: &[f64]) -> Value {
    json!({
        "type": "transferFunction", "record": {"output": true},
        "parameters": {"numerator": numerator, "denominator": denominator}
    })
}

/// A step from 0 to 1 at t = 0 into `function`, without electrical parts.
fn step_response(function: Value, step: f64, stop: f64) -> Value {
    json!({
        "version": 16, "layout": {},
        "simulation": {"timeStep_s": step, "stopTime_s": stop},
        "parts": {
            "U": {"type": "step", "parameters": {"stepTime_s": 0, "before": 0, "after": 1}},
            "TF": function
        },
        "nets": {"u": ["U.out", "TF.in"]}
    })
}

fn max_error(rows: &[(f64, f64)], exact: impl Fn(f64) -> f64) -> f64 {
    rows.iter()
        .map(|&(t, y)| (y - exact(t)).abs())
        .fold(0.0, f64::max)
}

/// Recording on a 1 µs grid stores the full run's rows at those times,
/// including event rows, and reports the same warnings.
fn assert_recording_interval_keeps_rows(value: &Value) {
    let (full, warnings) = simulate_with_warnings(&document(value), |_| false).unwrap();
    let mut coarse = value.clone();
    coarse["simulation"]["outputStep_s"] = json!(1e-6);
    let (coarse, coarse_warnings) = simulate_with_warnings(&document(&coarse), |_| false).unwrap();
    assert_eq!(
        serde_json::to_value(&coarse_warnings).unwrap(),
        serde_json::to_value(&warnings).unwrap()
    );
    assert_eq!(coarse.channels(), full.channels());
    let rows: Vec<_> = full.rows().collect();
    let mut cursor = 0;
    for row in coarse.rows() {
        while (rows[cursor][0] - row[0]).abs() > 8.0 * f64::EPSILON * row[0] {
            cursor += 1;
        }
        assert_eq!(row[1..], rows[cursor][1..], "at {}", row[0]);
        cursor += 1;
    }
    assert_eq!(coarse.rows().last(), full.rows().last());
}

#[test]
fn first_order_lag_is_second_order_accurate() {
    let tau = 100e-6;
    let lag = |step| step_response(transfer(&[1.0], &[tau, 1.0]), step, 1e-3);
    let error = |step| {
        let wave = simulate(&document(&lag(step)), || false).unwrap();
        let rows = output(&wave);
        assert_eq!(rows.last().unwrap().0, 1e-3);
        max_error(&rows, |t| 1.0 - (-t / tau).exp())
    };
    let coarse = error(1e-6);
    let fine = error(0.5e-6);
    println!(
        "first-order lag: max error {coarse:.3e}, halved step ratio {:.3}",
        coarse / fine
    );
    assert!(coarse <= 1e-5, "{coarse}");
    assert!((3.5..=4.5).contains(&(coarse / fine)), "{}", coarse / fine);
    assert_recording_interval_keeps_rows(&lag(1e-6));
}

#[test]
fn resonant_controller_grows_linearly_at_resonance() {
    let omega = TAU * 50.0;
    // A sensor reads sin ωt across a resistor at the left of each step.
    let value = json!({
        "version": 16, "layout": {},
        "simulation": {"timeStep_s": 1e-6, "stopTime_s": 0.2},
        "parts": {
            "V1": {"type": "sine", "parameters": {"amplitude_V": 1, "frequency_Hz": 50, "internalResistance_ohm": 0}},
            "R1": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "GND": {"type": "ground", "parameters": {}},
            "VS": {"type": "voltageSensor", "parameters": {"gain": 1}},
            "TF": transfer(&[1.0, 0.0], &[1.0, 0.0, omega * omega])
        },
        "nets": {
            "p": ["V1.p", "R1.p", "VS.p"],
            "n": ["V1.n", "R1.n", "VS.n", "GND.ref"],
            "u": ["VS.out", "TF.in"]
        }
    });
    let wave = simulate(&document(&value), || false).unwrap();
    let rows = output(&wave);
    assert_eq!(rows.last().unwrap().0, 0.2);
    let exact = |t: f64| t / 2.0 * (omega * t).sin();
    let tail: Vec<_> = rows.into_iter().filter(|&(t, _)| t >= 0.18).collect();
    let peak = tail
        .iter()
        .map(|&(t, _)| exact(t).abs())
        .fold(0.0, f64::max);
    let relative = max_error(&tail, exact) / peak;
    println!("resonant controller: last 20 ms max error / peak {relative:.3e}");
    assert!(relative <= 1e-6, "{relative}");
    assert_recording_interval_keeps_rows(&value);
}

#[test]
fn lead_follows_split_steps() {
    let (zero, pole) = (TAU * 1.7e3, TAU * 14.5e3);
    let stop = 200e-6;
    // A 100 kHz PWM with duty 0.4123 switches off 4.123 µs into each period,
    // between the 50 ns grid points, so accepted steps are split there.
    let mut value = step_response(
        transfer(&[1.0 / zero, 1.0], &[1.0 / pole, 1.0]),
        50e-9,
        stop,
    );
    for (id, part) in [
        ("V1", json!({"type": "dc", "parameters": {"voltage_V": 1}})),
        ("Q1", json!({"type": "nmos", "parameters": {}})),
        (
            "R1",
            json!({"type": "resistor", "parameters": {"resistance_ohm": 1}}),
        ),
        ("GND", json!({"type": "ground", "parameters": {}})),
        (
            "PWM",
            json!({"type": "pwm", "parameters": {"frequency_Hz": 100e3, "duty": 0.4123}}),
        ),
    ] {
        value["parts"][id] = part;
    }
    value["nets"]["input"] = json!(["V1.p", "Q1.d"]);
    value["nets"]["load"] = json!(["Q1.s", "R1.p"]);
    value["nets"]["ground"] = json!(["V1.n", "R1.n", "GND.ref"]);
    value["nets"]["gate"] = json!(["PWM.out", "Q1.g"]);
    let wave = simulate(&document(&value), || false).unwrap();
    let rows = output(&wave);
    assert_eq!(rows.last().unwrap().0, stop);
    let ratio = pole / zero;
    let first = rows[0].1;
    assert!(
        ((first - ratio) / ratio).abs() <= 1e-12,
        "y(0) = {first}, expected {ratio}"
    );
    // The edges 4.123 µs + k · 10 µs are accepted step ends.
    for k in 0..20 {
        let edge = 4.123e-6 + f64::from(k) * 10e-6;
        assert!(
            rows.iter().any(|&(t, _)| (t - edge).abs() <= 1e-15),
            "no step ends at {edge}"
        );
    }
    let error = max_error(&rows, |t| 1.0 + (ratio - 1.0) * (-pole * t).exp());
    println!("lead with split steps: max error {error:.3e}");
    assert!(error <= 1.5e-5, "{error}");
    assert_recording_interval_keeps_rows(&value);
}

#[test]
fn third_order_step_matches_residues() {
    let poles = [1e3, 20e3, 50e3].map(|f| TAU * f);
    let [p1, p2, p3] = poles;
    let denominator = [1.0, p1 + p2 + p3, p1 * p2 + p1 * p3 + p2 * p3, p1 * p2 * p3];
    let value = step_response(transfer(&[p1 * p2 * p3], &denominator), 10e-9, 1e-3);
    let wave = simulate(&document(&value), || false).unwrap();
    let rows = output(&wave);
    assert_eq!(rows.last().unwrap().0, 1e-3);
    // y = 1 − Σᵢ Πⱼ≠ᵢ pⱼ/(pⱼ − pᵢ) · e^(−pᵢt)
    let exact = |t: f64| {
        1.0 - (0..3)
            .map(|i| {
                let weight: f64 = (0..3)
                    .filter(|&j| j != i)
                    .map(|j| poles[j] / (poles[j] - poles[i]))
                    .product();
                weight * (-poles[i] * t).exp()
            })
            .sum::<f64>()
    };
    let error = max_error(&rows, exact);
    println!("third order: max error {error:.3e}");
    assert!(error <= 1e-8, "{error}");
    assert_recording_interval_keeps_rows(&value);
}

#[test]
fn initial_state_holds_and_matches_pi() {
    let (kp, ki, x0) = (0.3, 2.0e3, 0.25);
    // ki/s from x₀ with zero input holds ki · x₀.
    let mut held = step_response(transfer(&[ki], &[1.0, 0.0]), 1e-6, 1e-3);
    held["parts"]["U"]["parameters"]["after"] = json!(0);
    held["parts"]["TF"]["parameters"]["initialState"] = json!([x0]);
    let wave = simulate(&document(&held), || false).unwrap();
    let rows = output(&wave);
    let worst = rows
        .iter()
        .map(|&(_, y)| ((y - ki * x0) / (ki * x0)).abs())
        .fold(0.0, f64::max);
    assert!(worst <= 1e-12, "{worst}");

    // kp + ki/s with initialState I₀/ki follows an unsaturated PI with
    // initialIntegral I₀ for 1000 steps of a constant error.
    let integral = 0.4;
    let mut value = json!({
        "version": 16, "layout": {},
        "simulation": {"timeStep_s": 1e-6, "stopTime_s": 1e-3},
        "parts": {
            "E": {"type": "constant", "parameters": {"value": 0.7}},
            "TF": transfer(&[kp, ki], &[1.0, 0.0]),
            "PI": {"type": "pi", "record": {"output": true}, "parameters": {
                "kp": kp, "ki": ki, "initialIntegral": integral, "min": -1e9, "max": 1e9
            }}
        },
        "nets": {"e": ["E.out", "TF.in", "PI.in"]}
    });
    value["parts"]["TF"]["parameters"]["initialState"] = json!([integral / ki]);
    let wave = simulate(&document(&value), || false).unwrap();
    let (tf, pi) = (column(&wave, "TF_out"), column(&wave, "PI_out"));
    let rows: Vec<_> = wave.rows().collect();
    assert!(rows.len() > 1000);
    let worst = rows
        .iter()
        .map(|row| ((row[tf] - row[pi]) / row[pi]).abs())
        .fold(0.0, f64::max);
    println!("PI comparison: max relative difference {worst:.3e}");
    assert!(worst <= 1e-12, "{worst}");
}

#[test]
fn clocks_stop_at_the_transfer_function() {
    // ZOH (10 kHz) → TF → PI: the PI does not inherit the sampler's clock.
    let value = json!({
        "version": 16, "layout": {},
        "simulation": {"timeStep_s": 1e-6, "stopTime_s": 300e-6},
        "parts": {
            "U": {"type": "constant", "parameters": {"value": 1}},
            "ZOH": {"type": "sampler", "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 0}}},
            "TF": transfer(&[1.0], &[1e-4, 1.0]),
            "PI": {"type": "pi", "record": {"output": true}, "parameters": {
                "kp": 0, "ki": 1000, "initialIntegral": 0, "min": -10, "max": 10
            }}
        },
        "nets": {"u": ["U.out", "ZOH.in"], "held": ["ZOH.out", "TF.in"], "y": ["TF.out", "PI.in"]}
    });
    let sheet = document(&value);
    let drawing = serde_json::to_value(litzsim_core::layout::layout(&sheet).unwrap()).unwrap();
    assert_eq!(drawing["inheritedClocks"]["PI"]["state"], "continuous");
    let wave = simulate(&sheet, || false).unwrap();
    // A clocked PI would hold its output between 100 µs ticks.
    let values: Vec<_> = evaluated(&wave, "PI_out")
        .into_iter()
        .filter(|&(t, _)| t > 0.0 && t < 100e-6)
        .map(|(_, y)| y)
        .collect();
    assert!(values.windows(2).all(|pair| pair[1] > pair[0]));

    // The continuous feedback component cannot take a clocked input.
    let mut looped = value.clone();
    looped["parts"]["SUM"] =
        json!({"type": "sum", "parameters": {"inputs": "++", "iconShape": "round"}});
    looped["nets"]["held"] = json!(["ZOH.out", "SUM.in1"]);
    looped["nets"]["sum"] = json!(["SUM.out", "TF.in"]);
    looped["nets"]["y"] = json!(["TF.out", "PI.in", "SUM.in2"]);
    let error = simulate(&document(&looped), || false).unwrap_err();
    assert!(
        error
            .message
            .contains("requires unclocked inputs and blocks"),
        "{}",
        error.message
    );
}

#[test]
#[ignore = "#535: a recording-only ZOH changes accepted transfer function output"]
fn observation_events_do_not_advance_the_state() {
    // An observation ZOH between steps evaluates the block from the accepted
    // state. The accepted outputs stay bit-identical without it.
    let base = step_response(transfer(&[1.0, 0.0], &[1e-4, 1.0, 1e4]), 1e-6, 50e-6);
    let mut observed = base.clone();
    observed["parts"]["ZOH"] = json!({
        "type": "sampler", "record": {"output": true},
        "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 333333, "phase_deg": 133.2}}
    });
    observed["nets"]["y"] = json!(["TF.out", "ZOH.in"]);
    let alone = output(&simulate(&document(&base), || false).unwrap());
    let wave = simulate(&document(&observed), || false).unwrap();
    let with_observer = output(&wave);
    assert!(with_observer.len() > alone.len());
    for (t, y) in alone {
        let &(_, observed) = with_observer.iter().find(|&&(time, _)| time == t).unwrap();
        assert_eq!(observed.to_bits(), y.to_bits(), "at {t}");
    }
}

#[test]
fn example_saves_and_reopens_identically() {
    let bytes = include_bytes!("../../../examples/buck-transfer-function.litzsim");
    let document = Document::from_bytes(bytes).unwrap();
    let saved = document.to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert_eq!(reopened, document);
    assert_eq!(reopened.to_bytes(), saved);
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert!(stored["parts"]["TF1"]["parameters"]["numerator"].is_array());
}
