//! Transfer function acceptance tests against analytic solutions. The
//! trapezoidal limits are fixed in docs/spikes/2026-12-06-transfer-function.md,
//! about three times the leading error term `(ph)²/12`, before these results.

use super::document;
use litzsim_core::circuit::Document;
use litzsim_core::solver::{simulate, simulate_with_warnings};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};
use std::f64::consts::TAU;

mod wave;
use wave::column;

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
        "version": 19, "layout": {},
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
        "version": 19, "layout": {},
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
        "version": 19, "layout": {},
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
        "version": 19, "layout": {},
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

fn filters() -> [(Value, Value); 5] {
    let w = TAU * 100.;
    let q = w * w;
    [
        (
            json!({"type":"lowPassFilter","parameters":{"order":1,"gain":1,"frequency_Hz":100,"dampingRatio":0.5}}),
            transfer(&[w], &[1., w]),
        ),
        (
            json!({"type":"lowPassFilter","parameters":{"order":2,"gain":1,"frequency_Hz":100,"dampingRatio":0.5}}),
            transfer(&[q], &[1., w, q]),
        ),
        (
            json!({"type":"notchFilter","parameters":{"frequency_Hz":100,"gain":1,"bandwidth_Hz":50}}),
            transfer(&[1., 0., q], &[1., w / 2., q]),
        ),
        (
            json!({"type":"prController","parameters":{"frequency_Hz":100,"kp":1,"kr":2,"bandwidth_rad_s":100}}),
            transfer(&[1., 600., q], &[1., 200., q]),
        ),
        (
            json!({"type":"leadLag","parameters":{"zeroFrequency_Hz":100,"poleFrequency_Hz":200,"gain":1}}),
            transfer(&[2., 2. * w], &[1., 2. * w]),
        ),
    ]
}

fn sine_input(mut block: Value, n: usize, cycles: usize, f: f64) -> Value {
    block["record"] = json!({"output":true});
    let mut v = step_response(block, 1. / (f * n as f64), cycles as f64 / f);
    v["version"] = json!(37);
    v["parts"]["S"] = json!({"type":"mathFunction","parameters":{"inputCount":1,"expression":format!("x*sin(2*pi*{f}*t)")}});
    v["nets"] = json!({"a":["U.out","S.in1"],"b":["S.out","TF.in"]});
    v
}

fn run(v: &Value) -> Waveform {
    simulate(&document(v), || false).unwrap()
}

#[test]
fn filters_match_transfer_function_bits_for_step_sine_and_switching_buck() {
    let buck: Value = serde_json::from_slice(include_bytes!(
        "../../../examples/buck-transfer-function.litzsim"
    ))
    .unwrap();
    for (mut block, reference) in filters() {
        block["record"] = json!({"output":true});
        let mut step = step_response(block.clone(), 1e-5, 0.02);
        step["version"] = json!(37);
        for (mut v, id) in [
            (step, "TF"),
            (sine_input(block.clone(), 1000, 2, 100.), "TF"),
            (buck.clone(), "TF1"),
        ] {
            v["parts"][id] = block.clone();
            let a = run(&v);
            v["parts"][id] = reference.clone();
            let b = run(&v);
            assert_eq!(a.channels(), b.channels());
            assert!(
                a.rows()
                    .flatten()
                    .map(|x| x.to_bits())
                    .eq(b.rows().flatten().map(|x| x.to_bits())),
                "{block} {id}"
            );
        }
    }
}

// Project the last period onto sin and cos to get the real and imaginary parts of H(jw).
fn phasor(wave: &Waveform, f: f64, n: usize) -> (f64, f64) {
    let out = column(wave, "TF_out");
    let (mut re, mut im) = (0., 0.);
    for row in wave.rows().rev().take(n) {
        let (s, c) = (TAU * f * row[0]).sin_cos();
        re += row[out] * s;
        im += row[out] * c;
    }
    (2. * re / n as f64, 2. * im / n as f64)
}

#[test]
fn sine_response_at_cutoff_resonance_notch_and_half_power_edges() {
    // At the two half-power points f0² - f² = ± B f.
    let center = (100_f64.powi(2) + 25_f64.powi(2)).sqrt();
    for (i, f, x, y) in [
        (0, 100., 0.5, -0.5),
        (1, 100., 0., -1.),
        (2, 100., 0., 0.),
        (2, center - 25., 0.5, -0.5),
        (2, center + 25., 0.5, 0.5),
        (3, 100., 3., 0.),
        (4, 100., 1.2, 0.4),
    ] {
        let wave = run(&sine_input(filters()[i].0.clone(), 1024, 24, f));
        let (re, im) = phasor(&wave, f, 1024);
        assert!(
            (re - x).hypot(im - y) <= 1e-4 * f64::hypot(x, y).max(1.),
            "{i} {f}: {re} {im}"
        );
    }
}

fn type2(fp: f64, min: Value, max: Value) -> Value {
    json!({"type":"type2","parameters":{"gain":1,"zeroFrequency_Hz":100,"poleFrequency_Hz":fp,"min":min,"max":max},"record":{"output":true}})
}

fn series(v: &Value) -> Value {
    let mut v = v.clone();
    let p = &v["parts"]["TF"]["parameters"];
    let kp = p["gain"].as_f64().unwrap();
    let ki = kp * (TAU * p["zeroFrequency_Hz"].as_f64().unwrap());
    let w = TAU * p["poleFrequency_Hz"].as_f64().unwrap();
    let (min, max) = (p["min"].clone(), p["max"].clone());
    let start = 0_f64.clamp(
        min.as_f64().unwrap_or(f64::NEG_INFINITY),
        max.as_f64().unwrap_or(f64::INFINITY),
    );
    for pins in v["nets"].as_object_mut().unwrap().values_mut() {
        for pin in pins.as_array_mut().unwrap() {
            if pin == "TF.in" {
                *pin = json!("PI.in");
            }
        }
    }
    v["parts"]["PI"] =
        json!({"type":"pi","parameters":{"kp":kp,"ki":ki,"initialIntegral":0,"min":min,"max":max}});
    v["parts"]["P"] = transfer(&[w], &[1., w]);
    v["parts"]["P"]["parameters"]["initialState"] = json!([start / w]);
    v["parts"]["TF"] =
        json!({"type":"limiter","parameters":{"min":min,"max":max},"record":{"output":true}});
    v["nets"]["mid"] = json!(["PI.out", "P.in"]);
    v["nets"]["pole"] = json!(["P.out", "TF.in"]);
    v
}

#[test]
fn type2_sweep_observes_pi_clipping_behind_the_pole() {
    use litzsim_core::circuit::{ac_sweep::adaptive, step::ac_target};
    let sweep = |v: &Value, hz: f64, peak| {
        let p = ac_target::explicit(&document(v), "INJ", "INJ_in", "INJ_out", true).unwrap();
        let settings = adaptive::Settings {
            from: hz,
            to: hz,
            points: 1,
            peak,
            jobs: 1,
            measure_periodic: false,
        };
        let result = adaptive::measure(&p, &settings, &|| false, |_| {}).unwrap();
        assert!(!serde_json::to_string(&result).unwrap().contains(".pi\""));
        result
    };
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-analog-pi.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    for id in ["LOAD", "R2", "PI"] {
        v["parts"].as_object_mut().unwrap().remove(id);
        v["layout"].as_object_mut().unwrap().remove(id);
    }
    v["nets"].as_object_mut().unwrap().remove("load");
    v["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "LOAD.n");
    v["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "R2.p");
    v["parts"]["CMD"]["parameters"]["value"] = json!(9);
    v["parts"]["L1"]["parameters"] = json!({"inductance_H":1e-5,"initialCurrent_A":3.6});
    v["parts"]["C1"]["parameters"] =
        json!({"capacitance_F":0.00022,"esr_ohm":0.05,"initialVoltage_V":9});
    v["parts"]["INJ"] = json!({"type":"acInjection","parameters":{}});
    v["nets"]["feedback_2"] = json!(["INJ.in", "Tag_vout_2.p"]);
    v["nets"]["injected"] = json!(["INJ.out", "ERR.in2"]);
    v["nets"]["error"] = json!(["ERR.out", "TF.in"]);
    v["nets"]["duty"] = json!(["TF.out", "CMP1.plus"]);
    v["parts"]["TF"] = json!({"type":"type2","parameters":{
        "gain":3,"zeroFrequency_Hz":500,"poleFrequency_Hz":20000,"min":0.05,"max":0.9},"record":{"output":true}});
    v["simulation"] = json!({"timeStep_s":1e-7,"stopTime_s":0.004});
    let wave = run(&v);
    let y = column(&wave, "TF_out");
    assert!(wave.channels().iter().all(|c| !c.name.ends_with(".pi")));
    assert!(
        wave.rows()
            .filter(|r| r[0] >= 0.0036)
            .all(|r| r[y] > 0.05 && r[y] < 0.9)
    );
    let reference = sweep(&series(&v), 1000., None);
    assert_eq!(reference.reasons, ["limit"]);
    assert_eq!(reference.limits[0]["blockId"], "PI");

    // The expanded path must identify the owner, even without output recording.
    let nested: Value = serde_json::from_str(include_str!("subcircuits/nested.litzsim")).unwrap();
    let mut stage = nested["subcircuits"]["Stage"].clone();
    stage.as_object_mut().unwrap().remove("variables");
    stage["parts"]["G1"] = v["parts"]["TF"].take();
    stage["parts"]["G1"]
        .as_object_mut()
        .unwrap()
        .remove("record");
    v["subcircuits"] = json!({"Stage":stage});
    v["parts"]["TF"] = json!({"type":"subcircuit","definition":"Stage","parameters":{}});
    let blocked = sweep(&v, 1000., None);
    assert_eq!(blocked.reasons, reference.reasons);
    assert!(blocked.rows.is_empty());
    assert_eq!(blocked.limits.len(), 1);
    assert_eq!(blocked.limits[0]["blockId"], "TF/G1");

    // Only the excitation clips the PI, so both circuits must reduce the tone.
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    for id in ["ZOH_V", "PI"] {
        v["parts"].as_object_mut().unwrap().remove(id);
        v["layout"].as_object_mut().unwrap().remove(id);
    }
    v["nets"].as_object_mut().unwrap().remove("feedback");
    v["nets"]["injected"] = json!(["INJ.out", "ERR.in2"]);
    v["nets"]["error"] = json!(["ERR.out", "TF.in"]);
    v["nets"]["duty"] = json!(["TF.out", "PWM.duty"]);
    v["parts"]["TF"] = json!({"type":"type2","parameters":{
        "gain":0.1,"zeroFrequency_Hz":50,"poleFrequency_Hz":200,"min":0,"max":0.5024}});
    let reference = sweep(&series(&v), 500., Some(0.15));
    let measured = sweep(&v, 500., Some(0.15));
    assert!(measured.reasons.is_empty() && measured.limits.is_empty());
    let (a, b) = (&measured.rows[0], &reference.rows[0]);
    assert!(b.peak < 0.15 && b.reading.values().is_some());
    assert_eq!(a.peak, b.peak);
    assert_eq!(a.reading.reasons, b.reading.reasons);
    assert_eq!(a.reading.values(), b.reading.values());
}

fn limited(v: &Value) -> (Waveform, litzsim_core::solver::LimitReport) {
    let mut report = None;
    let (wave, ..) =
        litzsim_core::solver::simulate_with_limits(&document(v), &[], None, &mut report, |_| false)
            .unwrap();
    (wave, report.unwrap())
}

fn compare_series(v: &Value, lo: f64, hi: f64) -> f64 {
    let (a, limits) = limited(v);
    let (b, reference) = limited(&series(v));
    assert_eq!(a.channels().len(), 2);
    let out = column(&a, "TF_out");
    let (pole, y) = (column(&b, "P_out"), column(&b, "TF_out"));
    let mut excess = 0_f64;
    assert_eq!(a.rows().len(), b.rows().len());
    for (actual, expected) in a.rows().zip(b.rows()) {
        assert_eq!(actual[0], expected[0]);
        assert_eq!(
            actual[out].to_bits(),
            expected[y].to_bits(),
            "at {}",
            actual[0]
        );
        assert!((lo..=hi).contains(&actual[out]));
        excess = excess.max((expected[pole] - expected[y]).abs());
    }
    assert_eq!(limits.blocks.len(), reference.blocks.len());
    for (block, other) in limits.blocks.iter().zip(reference.blocks.iter()) {
        assert_eq!(block.part_id, "TF");
        assert_eq!(other.part_id, "PI");
        assert_eq!(
            (
                block.count,
                block.first_s,
                block.last_s,
                block.above_s,
                block.below_s
            ),
            (
                other.count,
                other.first_s,
                other.last_s,
                other.above_s,
                other.below_s
            )
        );
    }
    excess
}

#[test]
fn type2_limits_only_the_output_even_at_a_coarse_step_and_in_feedback() {
    // At 21 Hz the initial state times the pole falls one ulp below -0.9.
    for (fp, scale, lo, hi) in [
        (10000., 0.1, 0., 1.),
        (10000., 1., 0.1, 0.9),
        (10000., 2., 0., 1.),
        (10000., 5., 0., 1.),
        (10000., TAU, 0., 1.),
        (21., 1., -0.9, -0.9),
    ] {
        let h = if scale == TAU {
            1e-4
        } else {
            scale / (TAU * fp)
        };
        let mut v = step_response(type2(fp, json!(lo), json!(hi)), h, 64. * h);
        v["version"] = json!(37);
        let excess = compare_series(&v, lo, hi);
        if scale <= 2. {
            assert!(excess <= 32. * f64::EPSILON);
        }
        if scale > 2. || fp == 21. {
            assert!(excess > 0.);
        }
        v["parts"]["E"] =
            json!({"type":"sum","parameters":{"inputs":"+-","iconShape":"rectangular"}});
        v["nets"] = json!({"u":["U.out","E.in1"],"e":["E.out","TF.in"],"y":["TF.out","E.in2"]});
        let excess = compare_series(&v, lo, hi);
        if scale <= 2. {
            assert!(excess <= 32. * f64::EPSILON);
        }
    }
    let v = sine_input(type2(500., json!(-0.3), json!(0.3)), 1000, 4, 100.);
    let (_, report) = limited(&v);
    let b = &report.blocks[0];
    assert!(b.count >= 8 && b.above_s > 0. && b.below_s > 0.);
    assert!(compare_series(&v, -0.3, 0.3) <= 32. * f64::EPSILON);
}

#[test]
fn type2_inherits_pi_first_order_error_with_or_without_large_limits() {
    let (z, p) = (100. * TAU, 500. * TAU);
    // (1 - j)/(1 + 0.2j)
    let exact = (0.8_f64 / 1.04, -1.2_f64 / 1.04);
    let mut last: Option<[f64; 3]> = None;
    for n in [1000, 2000, 4000] {
        let mut v = sine_input(type2(500., json!("-inf"), json!("inf")), n, 6, 100.);
        compare_series(&v, f64::NEG_INFINITY, f64::INFINITY);
        let wave = run(&v);
        let (re, im) = phasor(&wave, 100., n);
        v["parts"]["TF"] = type2(500., json!(-1e6), json!(1e6));
        assert!(run(&v).rows().eq(wave.rows()));
        v["parts"]["TF"] = transfer(&[p, z * p], &[1., p, 0.]);
        let diff = run(&v)
            .rows()
            .zip(wave.rows())
            .map(|(a, b)| (a[1] - b[1]).abs())
            .fold(0., f64::max);
        let errors = [
            diff,
            (re.hypot(im) - exact.0.hypot(exact.1)).abs(),
            (im.atan2(re) - exact.1.atan2(exact.0)).abs(),
        ];
        if let Some(previous) = last {
            for (old, new) in previous.into_iter().zip(errors) {
                assert!((0.4..=0.6).contains(&(new / old)), "{old} {new}");
            }
        }
        last = Some(errors);
    }
}

#[test]
fn filter_equations_use_each_subcircuit_instances_values_after_reopening() {
    let mut v = step_response(filters()[0].0.clone(), 1e-5, 1e-4);
    v["version"] = json!(37);
    v["parts"]["TF"]["parameters"]["frequency_Hz"] = json!("fsw / 2");
    v["parts"]["TF"]["record"] = json!({"output":true});
    v["parts"]["out"] = json!({"type":"outputPort","parameters":{"side":"right"}});
    v["nets"]["output"] = json!(["TF.out", "out.p"]);
    let mut source = json!({"version":37,"simulation":v["simulation"],"layout":{},"nets":{},"parts":{},
        "subcircuits":{"Stage":{"variables":{"fsw":"2k"},"parts":v["parts"],"nets":v["nets"],"layout":{}}}});
    for (id, f) in [("X1", "2k"), ("X2", "4k")] {
        source["parts"][id] =
            json!({"type":"subcircuit","definition":"Stage","parameters":{"fsw":f}});
        source["parts"][format!("V{id}")] = json!({"type":"voltageProbe","parameters":{}});
        source["nets"][id] = json!([format!("{id}.out"), format!("V{id}.p")]);
    }
    let saved = document(&source).to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert_eq!(saved, reopened.to_bytes());
    let wave = simulate(&reopened, || false).unwrap();
    for (id, f) in [("X1", 1000.), ("X2", 2000.)] {
        let w = TAU * f;
        let expected = run(&step_response(transfer(&[w], &[1., w]), 1e-5, 1e-4));
        assert_eq!(evaluated(&wave, &format!("{id}/TF_out")), output(&expected));
    }
    source["version"] = json!(36);
    let error = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/subcircuits/Stage/parts/TF/type")
    );
}
