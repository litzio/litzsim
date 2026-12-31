use litzsim_core::waves::Waveform;
use litzsim_core::{circuit::Document, solver::simulate};
use serde_json::{Value, json};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

const VALUE_TOLERANCE: f64 = 1e-14;

fn run(value: Value) -> Waveform {
    let document = Document::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
    simulate(&document, || false).unwrap()
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

fn block(kind: &str) -> Value {
    json!({"type": kind, "parameters": {}, "record": {"output": true}})
}

mod wave;
use wave::column;

#[test]
fn sin_and_cos_match_quadrants_and_axis_values() {
    let diagonal = FRAC_1_SQRT_2;
    for (angle, sine, cosine) in [
        (0.0, 0.0, 1.0),
        (-0.0, -0.0, 1.0),
        (FRAC_PI_4, diagonal, diagonal),
        (FRAC_PI_2, 1.0, 0.0),
        (3.0 * FRAC_PI_4, diagonal, -diagonal),
        (PI, 0.0, -1.0),
        (-3.0 * FRAC_PI_4, -diagonal, -diagonal),
        (-FRAC_PI_2, -1.0, 0.0),
        (-FRAC_PI_4, -diagonal, diagonal),
        (TAU, 0.0, 1.0),
    ] {
        let wave = run(json!({
            "version": 19, "layout": {},
            "simulation": {"timeStep_s": 1, "stopTime_s": 1},
            "parts": {"IN": constant(angle), "SIN": block("sin"), "COS": block("cos")},
            "nets": {"angle": ["IN.out", "SIN.in", "COS.in"]}
        }));
        let row = wave.rows().next().unwrap();
        assert!(
            (row[column(&wave, "SIN_out")] - sine).abs() <= VALUE_TOLERANCE,
            "{angle}"
        );
        assert!(
            (row[column(&wave, "COS_out")] - cosine).abs() <= VALUE_TOLERANCE,
            "{angle}"
        );
        if angle == 0.0 {
            assert_eq!(row[column(&wave, "SIN_out")].to_bits(), sine.to_bits());
        }
    }
}

#[test]
fn atan2_matches_quadrants_axes_and_signed_zero() {
    for (y, x, expected) in [
        (1.0, 1.0, FRAC_PI_4),
        (1.0, -1.0, 3.0 * FRAC_PI_4),
        (-1.0, -1.0, -3.0 * FRAC_PI_4),
        (-1.0, 1.0, -FRAC_PI_4),
        (1.0, 0.0, FRAC_PI_2),
        (-1.0, 0.0, -FRAC_PI_2),
        (0.0, 1.0, 0.0),
        (0.0, -1.0, PI),
        (-0.0, -1.0, -PI),
        (0.0, 0.0, 0.0),
        (-0.0, 0.0, -0.0),
        (0.0, -0.0, PI),
        (-0.0, -0.0, -PI),
    ] {
        let wave = run(json!({
            "version": 19, "layout": {},
            "simulation": {"timeStep_s": 1, "stopTime_s": 1},
            "parts": {"Y": constant(y), "X": constant(x), "ANGLE": block("atan2")},
            "nets": {"y": ["Y.out", "ANGLE.y"], "x": ["X.out", "ANGLE.x"]}
        }));
        let angle = column(&wave, "ANGLE_out");
        assert_eq!(wave.channels()[angle].unit, "rad");
        let actual = wave.rows().next().unwrap()[angle];
        assert!(
            (actual - expected).abs() <= VALUE_TOLERANCE,
            "atan2({y}, {x}) = {actual}"
        );
        if expected == 0.0 {
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }
}

#[test]
fn comparator_finds_two_crossings_within_one_step() {
    // sin(pi*t) and cos(2*pi*t) meet 1/2 at t = 1/6 and 5/6.
    // atan2(u, 1) meets (pi/4)*u at u = 0 and 1, with u = 2*t - 1/2.
    // Each comparator starts and ends on the same side of its threshold.
    for (kind, slope, input, times, levels) in [
        ("sin", PI, "in", [1.0 / 6.0, 5.0 / 6.0], [1.0, 0.0]),
        ("cos", TAU, "in", [1.0 / 6.0, 5.0 / 6.0], [0.0, 1.0]),
        ("atan2", 2.0, "y", [0.25, 0.75], [1.0, 0.0]),
    ] {
        let mut case = ramp_comparator(kind, slope, input);
        if kind == "atan2" {
            case["parts"]["OFFSET"] = constant(0.5);
            case["parts"]["SHIFT"] =
                json!({"type": "sum", "parameters": {"inputs": "+-", "iconShape": "round"}});
            case["parts"]["REF"] = json!({"type": "gain", "parameters": {"gain": FRAC_PI_4}});
            case["parts"]["X"] = constant(1.0);
            case["nets"]["input"] = json!(["RAMP.out", "SHIFT.in1"]);
            case["nets"]["offset"] = json!(["OFFSET.out", "SHIFT.in2"]);
            case["nets"]["y"] = json!(["SHIFT.out", "TRIG.y", "REF.in"]);
            case["nets"]["x"] = json!(["X.out", "TRIG.x"]);
        }
        super::pulse_edges(
            case,
            "CMP_out",
            [0.01, 1.],
            None,
            [(times[0], levels[0]), (times[1], levels[1])],
        );
    }
}

fn ramp_comparator(kind: &str, slope: f64, input: &str) -> Value {
    json!({
        "version": 19, "layout": {},
        "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {
            "RAMP": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": slope, "finalValue": 10}},
            "TRIG": block(kind), "REF": constant(0.5), "CMP": block("comparator")
        },
        "nets": {
            "input": ["RAMP.out", format!("TRIG.{input}")],
            "trig": ["TRIG.out", "CMP.plus"], "reference": ["REF.out", "CMP.minus"]
        }
    })
}

#[test]
fn comparator_finds_ripple_pulses_on_a_triangle() {
    // Roots of triangle(t) = bias + 0.1*sin(2*pi*f*t). In the second case
    // only the fifth ripple period crosses, even within a single 10 us step.
    for (hz, bias, stop, expected) in [
        (
            100_000.,
            0.43,
            100e-6,
            &[16.877547e-6, 19.261059e-6, 24.121598e-6, 79.635408e-6][..],
        ),
        (500_000., 0.27, 10e-6, &[9.315620440e-6, 9.727920202e-6][..]),
    ] {
        let mut case = ramp_comparator("sin", TAU * hz, "in");
        let parts = &mut case["parts"];
        parts["RAMP"]["parameters"]["finalValue"] = json!(100.);
        parts["REF"] = constant(bias);
        parts["GAIN"] = json!({"type":"gain", "parameters":{"gain":0.1}});
        parts["SUM"] = json!({"type":"sum", "parameters":{"inputs":"++","iconShape":"round"}});
        parts["TRI"] = json!({"type":"carrier","parameters":{
            "waveform":0,"frequency_Hz":10000,"amplitude_pp":1,"offset":0.5,"phase_deg":0
        }});
        case["nets"]["trig"] = json!(["TRIG.out", "GAIN.in"]);
        case["nets"]["reference"] = json!(["REF.out", "SUM.in2"]);
        case["nets"]["ripple"] = json!(["GAIN.out", "SUM.in1"]);
        case["nets"]["threshold"] = json!(["SUM.out", "CMP.minus"]);
        case["nets"]["carrier"] = json!(["TRI.out", "CMP.plus"]);
        for step in [5e-6, 10e-6] {
            case["simulation"] = json!({"timeStep_s":step,"stopTime_s":stop});
            let doc = Document::from_bytes(&serde_json::to_vec(&case).unwrap()).unwrap();
            let (wave, warnings, applied) =
                litzsim_core::solver::simulate_with_details(&doc, |_| false).unwrap();
            assert_eq!(applied.applied_s, step);
            assert_eq!(warnings.len(), usize::from(step == 10e-6));
            if let Some(warning) = warnings.first() {
                assert_eq!(warning.code, "coarseTimeStep");
            }
            let output = column(&wave, "CMP_out");
            let mut level = 0.;
            let mut edges = Vec::new();
            for row in wave.rows() {
                if row[output] != level {
                    level = row[output];
                    edges.push((row[0], level));
                }
            }
            assert_eq!(edges.len(), expected.len(), "{hz} {step}: {edges:?}");
            for (i, &(at, level)) in edges.iter().enumerate() {
                assert_eq!(level, if i % 2 == 0 { 1. } else { 0. });
                assert!((at - expected[i]).abs() <= 1e-12, "{hz} {step}: {edges:?}");
            }
        }
    }
}

fn sine_comparator(hz: f64, threshold: f64, step: f64) -> Waveform {
    let mut case = ramp_comparator("sin", TAU * hz, "in");
    case["parts"]["RAMP"]["parameters"]["finalValue"] = json!(20.);
    case["parts"]["REF"] = constant(threshold);
    case["simulation"] = json!({"timeStep_s":step,"stopTime_s":3./hz});
    run(case)
}

#[test]
fn comparator_does_not_repeat_a_falling_edge_inside_the_tie_band() {
    for (hz, threshold) in [(1., 1. - 1e-6_f64), (50., 1. - 1e-6), (1., 1. - 1e-9)] {
        let offset = threshold.acos() / TAU;
        // Half the input tie band, converted to time at the falling crossing.
        let lead = 0.5e-12 / (TAU * hz * (1. - threshold * threshold).sqrt());
        let step = (1.25 + offset) / hz - lead;
        let wave = sine_comparator(hz, threshold, step);
        // Four grid rows plus at most two limits for each of six edges.
        assert!(
            wave.row_count() <= 16,
            "{hz} {threshold}: {}",
            wave.row_count()
        );
        let output = column(&wave, "CMP_out");
        let mut level = 0.;
        let mut edges = 0;
        for row in wave.rows() {
            if row[output] == level {
                continue;
            }
            let rising = edges % 2 == 0;
            let peak = (edges / 2) as f64 + 0.25;
            // The fourth edge is accepted at the grid tie, before the raw zero.
            let expected = if edges == 3 {
                step
            } else if rising {
                (peak - offset) / hz
            } else {
                (peak + offset) / hz
            };
            level = row[output];
            assert_eq!(level, if rising { 1. } else { 0. });
            assert!(
                (row[0] - expected).abs() <= 1e-12,
                "{hz} {threshold} edge {edges}: {} vs {expected}",
                row[0]
            );
            edges += 1;
        }
        assert_eq!(edges, 6);
    }
}

#[test]
fn comparator_finds_the_second_extremum_across_three_periods() {
    // The first maximum and both grid endpoints are above the threshold.
    let wave = sine_comparator(1., -0.5, 3.);
    let output = column(&wave, "CMP_out");
    let mut level = 1.;
    let mut edges = Vec::new();
    for row in wave.rows() {
        if row[output] != level {
            level = row[output];
            edges.push((row[0], level));
        }
    }
    assert_eq!(edges.len(), 6);
    for (i, &(time, level)) in edges.iter().enumerate() {
        let falling = i % 2 == 0;
        let expected = (i / 2) as f64 + if falling { 7. / 12. } else { 11. / 12. };
        assert_eq!(level, if falling { 0. } else { 1. });
        assert!((time - expected).abs() <= 1e-12);
    }
}

#[test]
fn comparator_does_not_switch_on_sine_contact() {
    for threshold in [1., 1. - 0.5e-12] {
        let wave = sine_comparator(1., threshold, 3.);
        let output = column(&wave, "CMP_out");
        assert!(wave.rows().all(|row| row[output] == 0.));
    }
}

#[test]
fn comparator_tracks_crossings_at_large_clock_times() {
    let phase = 0.5_f64.asin() / TAU;
    for start in [512., 1024., 4096.] {
        // Delay a 1 Hz half-cycle instead of simulating thousands of cycles.
        // Split the falling flank at 3/8 or put both edges in one step.
        for step in [start + 0.375, start + 0.5] {
            let mut case = ramp_comparator("sin", TAU, "in");
            case["parts"]["RAMP"]["parameters"]["startTime_s"] = json!(start);
            case["simulation"] = json!({"timeStep_s": step, "stopTime_s": start + 0.5});
            let wave = run(case);
            let output = column(&wave, "CMP_out");
            let mut level = 0.;
            let mut edges = Vec::new();
            for row in wave.rows() {
                if row[output] != level {
                    level = row[output];
                    edges.push(row[0]);
                }
            }
            assert_eq!(edges.len(), 2);
            for (actual, expected) in edges
                .into_iter()
                .zip([start + phase, start + (0.5 - phase)])
            {
                assert!(
                    (actual - expected).abs() <= 8. * (expected.next_up() - expected),
                    "step {step}, {actual} vs {expected}"
                );
            }
        }
    }
}

fn sine_power_stage() -> Value {
    let mut case = ramp_comparator("sin", TAU * 50., "in");
    case["simulation"] = json!({"timeStep_s":0.0003,"stopTime_s":0.006});
    let p = &mut case["parts"];
    p["REF"] = constant(0.);
    p["RAMP"]["record"] = json!({"output":true});
    p["G"] = json!({"type":"gain","parameters":{"gain":2},"record":{"output":true}});
    p["V"] = json!({"type":"dc","parameters":{"voltage_V":10}});
    p["R"] = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
    p["Q"] = json!({"type":"nmos","parameters":{}});
    p["GND"] = json!({"type":"ground","parameters":{}});
    let n = &mut case["nets"];
    n["input"] = json!(["RAMP.out", "TRIG.in", "G.in"]);
    n["gate"] = json!(["CMP.out", "Q.g"]);
    n["supply"] = json!(["V.p", "R.p"]);
    n["load"] = json!(["R.n", "Q.d"]);
    n["return"] = json!(["Q.s", "GND.ref", "V.n"]);
    case
}

#[test]
fn sine_crest_without_switch_keeps_endpoint_values() {
    let wave = run(sine_power_stage());
    let row = wave.rows().find(|r| (r[0] - 0.0051).abs() < 1e-15).unwrap();
    let angle = TAU * 50. * 0.0051;
    for (name, expected) in [
        ("RAMP_out", angle),
        ("TRIG_out", angle.sin()),
        ("G_out", 2. * angle),
    ] {
        let actual = row[column(&wave, name)];
        assert!(
            (actual - expected).abs() < 1e-12,
            "{name}: {actual} vs {expected}"
        );
    }
}

#[test]
fn sine_crest_probe_does_not_advance_control_state() {
    let mut case = sine_power_stage();
    case["parts"]["I"] = json!({"type":"integrator","parameters":{"initialValue":0,"min":-100,"max":100},"record":{"output":true}});
    case["nets"]["input"]
        .as_array_mut()
        .unwrap()
        .push(json!("I.in"));
    let wave = run(case.clone());
    // A unity gain keeps the same signal but bypasses the extremum search.
    case["parts"]["B"] = json!({"type":"gain","parameters":{"gain":1}});
    case["nets"]["trig"] = json!(["TRIG.out", "B.in"]);
    case["nets"]["buffered"] = json!(["B.out", "CMP.plus"]);
    let reference = run(case);
    let sample = |w: &Waveform| {
        w.rows().find(|r| (r[0] - 0.0054).abs() < 1e-15).unwrap()[column(w, "I_out")]
    };
    assert_eq!(sample(&wave), sample(&reference));
}
