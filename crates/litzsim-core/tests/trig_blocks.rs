use litzsim_core::waves::Waveform;
use litzsim_core::{circuit::Document, solver::simulate};
use serde_json::{Value, json};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};

const VALUE_TOLERANCE: f64 = 1e-14;
const EDGE_TOLERANCE_S: f64 = 1e-12;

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

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|channel| channel.name == name)
        .unwrap()
}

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
            "version": 17, "layout": {},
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
            "version": 17, "layout": {},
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
#[ignore = "#269: two trigonometric crossings inside one step are missed"]
fn comparator_finds_two_crossings_within_one_step() {
    // sin(pi*t) and cos(2*pi*t) meet 1/2 at t = 1/6 and 5/6.
    // atan2(u, 1) meets (pi/4)*u at u = 0 and 1, with u = 2*t - 1/2.
    // Each comparator starts and ends on the same side of its threshold.
    for (kind, slope, input, times, levels) in [
        ("sin", PI, "in", [1.0 / 6.0, 5.0 / 6.0], [1.0, 0.0]),
        ("cos", TAU, "in", [1.0 / 6.0, 5.0 / 6.0], [0.0, 1.0]),
        ("atan2", 2.0, "y", [0.25, 0.75], [1.0, 0.0]),
    ] {
        let mut case = json!({
            "version": 17, "layout": {},
            "simulation": {"timeStep_s": 1, "stopTime_s": 1},
            "parts": {
                "RAMP": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": slope, "finalValue": 10}},
                "TRIG": block(kind), "REF": constant(0.5), "CMP": block("comparator")
            },
            "nets": {
                "input": ["RAMP.out", format!("TRIG.{input}")],
                "trig": ["TRIG.out", "CMP.plus"], "reference": ["REF.out", "CMP.minus"]
            }
        });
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
        let doc = Document::from_bytes(&serde_json::to_vec(&case).unwrap()).unwrap();
        let wave = simulate(&doc, || false).unwrap();
        let output = column(&wave, "CMP_out");
        let mut rows = wave.rows();
        let mut level = rows.next().unwrap()[output];
        let mut edges = Vec::new();
        for row in rows {
            if row[output] != level {
                level = row[output];
                edges.push((row[0], level));
            }
        }
        assert_eq!(edges.len(), 2, "{kind}: {edges:?}");
        for ((time, level), (expected_time, expected_level)) in
            edges.into_iter().zip(times.into_iter().zip(levels))
        {
            assert_eq!(level, expected_level, "{kind} at {time}");
            assert!(
                (time - expected_time).abs() <= EDGE_TOLERANCE_S,
                "{kind}: {time} vs {expected_time}"
            );
        }
    }
}
