use litzsim_core::circuit::{Document, Operation, apply, preview};
use litzsim_core::{solver, waves::Waveform};
use serde_json::{Value, json};
use std::f64::consts::TAU;

fn document(source: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(source).unwrap()).unwrap()
}

fn run(source: &Value) -> Waveform {
    solver::simulate(&document(source), || false).unwrap()
}

fn block(count: usize, expression: &str) -> Value {
    json!({"type":"mathFunction","parameters":{"inputCount":count,"expression":expression},
        "record":{"output":true}})
}

fn fixture() -> Value {
    json!({
        "version":34, "simulation":{"timeStep_s":0.001,"stopTime_s":0.010},
        "parts":{
            "One":{"type":"constant","parameters":{"value":1}},
            "MATH1":block(1, "x1")
        },
        "nets":{"one":["One.out","MATH1.in1"]},
        "layout":{"One":{"x":0,"y":0},"MATH1":{"x":4,"y":0}}
    })
}

mod wave;
use wave::column;

#[test]
fn math_driven_voltage_matches_the_sine_source_at_rc_endpoints() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/math-function.litzsim")).unwrap();
    let driven = run(&source);
    assert_eq!(driven.rows().last().unwrap()[0], 0.024);

    source["parts"]["MATH1"]["parameters"]["expression"] = json!("1/(t-0.00001)");
    let (wave, warnings) = solver::simulate_with_warnings(&document(&source), |_| false).unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "divisionByZero");
    assert_eq!(warnings[0].part_ids, ["MATH1"]);
    assert!(warnings[0].message.contains("at 0.00001 s"));
    let output = column(&wave, "MATH1_out");
    let right = |time| wave.rows().rev().find(|row| row[0] == time).unwrap()[output];
    assert_eq!(right(0.00001), 0.0);
    assert_eq!(right(0.00002), 1.0 / 0.00001);
    assert_eq!(wave.rows().last().unwrap()[0], 0.024);

    source["parts"]["V1"] = json!({
        "type":"sine","parameters":{"amplitude_V":2,"frequency_Hz":60,"internalResistance_ohm":0},
        "record":{"voltage":true}
    });
    for id in ["BIAS", "MATH1"] {
        source["parts"].as_object_mut().unwrap().remove(id);
        source["layout"].as_object_mut().unwrap().remove(id);
    }
    for net in ["bias", "command"] {
        source["nets"].as_object_mut().unwrap().remove(net);
    }
    let reference = run(&source);
    let channels = ["V1_V", "C1_V"];
    let actual = channels.map(|name| column(&driven, name));
    let expected = channels.map(|name| column(&reference, name));
    let mut rows = driven.rows().peekable();
    for reference in reference.rows() {
        let mut sample = rows.next().unwrap();
        assert_eq!(sample[0], reference[0]);
        while rows.peek().is_some_and(|next| next[0] == sample[0]) {
            sample = rows.next().unwrap();
        }
        for (a, b) in actual.into_iter().zip(expected) {
            assert!(
                (sample[a] - reference[b]).abs() <= 1e-10,
                "at {} s: {} vs {}",
                sample[0],
                sample[a],
                reference[b]
            );
        }
    }
    assert!(rows.next().is_none());
}

#[test]
fn math_matches_the_existing_signal_blocks_and_uses_time_and_variables() {
    let mut source = fixture();
    source["variables"] = json!({"frequency":"60Hz", "amplitude":2});
    source["parts"]["MATH1"] = block(1, "sin(2*pi*frequency*t)*amplitude");
    source["parts"]["MATH2"] = block(1, "sin(x)");
    source["parts"]["MATH3"] = block(2, "x1*x2");
    source["parts"]["Time"] =
        json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1,"finalValue":1}});
    source["parts"]["Angle"] = json!({"type":"gain","parameters":{"gain":TAU*60.0}});
    source["parts"]["Sin"] = json!({"type":"sin","parameters":{},"record":{"output":true}});
    source["parts"]["Two"] = json!({"type":"constant","parameters":{"value":2}});
    source["parts"]["Product"] = json!({"type":"multiply","parameters":{"inputs":"**","iconShape":"rectangular"},"record":{"output":true}});
    source["parts"]["Amplitude"] =
        json!({"type":"gain","parameters":{"gain":2},"record":{"output":true}});
    source["nets"]["time"] = json!(["Time.out", "Angle.in"]);
    source["nets"]["angle"] = json!(["Angle.out", "Sin.in", "MATH2.in1"]);
    source["nets"]["sin"] = json!(["Sin.out", "Product.in1", "MATH3.in1", "Amplitude.in"]);
    source["nets"]["two"] = json!(["Two.out", "Product.in2", "MATH3.in2"]);
    let (waveform, warnings) =
        solver::simulate_with_warnings(&document(&source), |_| false).unwrap();
    // The sine and product start at zero without dividing by zero.
    assert!(warnings.is_empty());
    for (formula, reference) in [
        ("MATH1_out", "Amplitude_out"),
        ("MATH2_out", "Sin_out"),
        ("MATH3_out", "Product_out"),
    ] {
        let actual = column(&waveform, formula);
        let expected = column(&waveform, reference);
        for row in waveform.rows() {
            assert_eq!(row[actual], row[expected], "{formula} at {}", row[0]);
        }
    }
}

#[test]
fn math_preserves_comparator_switching_and_reports_algebraic_loops() {
    let mut source: Value = serde_json::from_str(include_str!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    let reference = run(&source);
    source["parts"]["REF"] = std::mem::take(&mut source["parts"]["CMD"]);
    source["parts"]["REF"]["record"] = json!({});
    source["parts"]["CMD"] = block(1, "x1*1");
    source["nets"]["formula_input"] = json!(["REF.out", "CMD.in1"]);
    let changed = run(&source);
    assert_eq!(changed.channels(), reference.channels());
    assert!(changed.rows().eq(reference.rows()));

    source["nets"]
        .as_object_mut()
        .unwrap()
        .remove("formula_input");
    let pins = source["nets"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .filter_map(Value::as_array_mut)
        .find(|pins| pins.contains(&json!("CMD.out")))
        .unwrap();
    pins.push(json!("CMD.in1"));
    let error = solver::simulate(&document(&source), || false).unwrap_err();
    assert!(error.message.contains("Algebraic loop"), "{error:?}");
}

#[test]
fn changing_the_input_count_preserves_connected_pins() {
    let blank = Document::new();
    let placed = apply(
        &blank,
        &blank.revision(),
        &[Operation::Add {
            definition: None,
            clock_inputs: Default::default(),
            kind: "mathFunction".into(),
            inputs: None,
            grid: None,
        }],
    )
    .unwrap()
    .document;
    let reloaded = Document::from_bytes(&placed.to_bytes()).unwrap();
    assert_eq!(placed.revision(), reloaded.revision());

    let doc = document(&fixture());
    let count = |value| Operation::SetParameter {
        id: "MATH1".into(),
        key: "inputCount".into(),
        value: json!(value),
    };
    let grown = apply(&doc, &doc.revision(), &[count(2)]).unwrap().document;
    let layout = serde_json::to_value(litzsim_core::layout::layout(&grown).unwrap()).unwrap();
    assert!(layout["pins"]["MATH1.in2"].is_object());
    let mut source: Value = serde_json::from_slice(&grown.to_bytes()).unwrap();
    source["nets"]["one"]
        .as_array_mut()
        .unwrap()
        .push(json!("MATH1.in2"));
    let connected = document(&source);
    let error = apply(&connected, &connected.revision(), &[count(1)]).unwrap_err();
    assert!(error.message.contains("Disconnect MATH1.in2"), "{error:?}");
    let error = preview(&doc, &doc.revision(), &[count(11)]).unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/MATH1/parameters/inputCount")
    );
}

#[test]
fn edits_validate_names_and_arity_without_running_the_formula() {
    let mut source = fixture();
    source["variables"] = json!({"gain": 2});
    let doc = document(&source);
    for (expression, reason, message) in [
        ("sin(", "syntax", "Expected"),
        ("hypot()", "syntax", "argument"),
        ("T+1", "undefined", "lowercase t"),
        ("x2", "undefined", "x2"),
        ("missing", "undefined", "missing"),
        ("x1\nx1", "syntax", "single-line"),
    ] {
        let op = Operation::SetParameter {
            id: "MATH1".into(),
            key: "expression".into(),
            value: json!(expression),
        };
        let error = preview(&doc, &doc.revision(), &[op]).unwrap_err();
        assert_eq!(error.reason, Some(reason), "{error:?}");
        assert_eq!(
            error.path.as_deref(),
            Some("/parts/MATH1/parameters/expression")
        );
        assert!(error.message.contains(message), "{error:?}");
    }
    for name in ["x", "x1", "t"] {
        let ops = [
            Operation::SetVariable {
                name: name.into(),
                value: json!(2),
            },
            Operation::SetParameter {
                id: "MATH1".into(),
                key: "expression".into(),
                value: json!(name),
            },
        ];
        let error = preview(&doc, &doc.revision(), &ops).unwrap_err();
        assert_eq!(error.reason, Some("syntax"));
        assert!(error.message.contains("Ambiguous"), "{error:?}");
        let detail = error.expression.unwrap();
        assert_eq!(
            (detail.reason, detail.start, detail.end),
            ("ambiguousName", 0, name.len())
        );
    }
    // Names the block cannot resolve point at themselves, in UTF-16 offsets.
    for (expression, reason, start, end) in [
        ("x1 + 2*missing", "undefinedVariable", 7, 14),
        ("x1 + x2", "undefinedVariable", 5, 7),
        ("x1 + sqrtt(x1)", "unknownFunction", 5, 10),
    ] {
        let op = Operation::SetParameter {
            id: "MATH1".into(),
            key: "expression".into(),
            value: json!(expression),
        };
        let detail = preview(&doc, &doc.revision(), &[op])
            .unwrap_err()
            .expression
            .unwrap();
        assert_eq!(
            (detail.reason, detail.start, detail.end),
            (reason, start, end)
        );
    }
    let updated = apply(
        &doc,
        &doc.revision(),
        &[Operation::SetParameter {
            id: "MATH1".into(),
            key: "expression".into(),
            value: json!("gain/(t-0.002)"),
        }],
    )
    .unwrap()
    .document;
    assert_eq!(
        updated.evaluated_parameters().variables["gain"].uses,
        ["/parts/MATH1/parameters/expression"]
    );
    let (wave, warnings) = solver::simulate_with_warnings(&updated, |_| false).unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].part_ids, ["MATH1"]);
    assert!(warnings[0].message.contains("at 0.002 s"));
    let output = column(&wave, "MATH1_out");
    assert_eq!(
        wave.rows().rev().find(|row| row[0] == 0.002).unwrap()[output],
        0.0
    );

    source["parts"]["MATH1"] = block(1, "1e308*x*2");
    let error = solver::simulate(&document(&source), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("MATH1"));
    assert_eq!(error.reason, Some("nonFinite"));
    assert!(error.message.contains("at 0 s"));
}

#[test]
fn a_discontinuous_formula_changes_at_the_grid_without_its_own_event() {
    let mut source = fixture();
    source["parts"]["MATH1"] = block(1, "sign(t-0.0015)");
    let waveform = run(&source);
    let output = column(&waveform, "MATH1_out");
    assert!(waveform.rows().all(|row| row[0] != 0.0015));
    let first_high = waveform.rows().find(|row| row[output] > 0.0).unwrap();
    assert_eq!(first_high[0], 0.002);
}

#[test]
fn intermediate_divisions_use_zero_without_warning_on_accepted_steps() {
    let mut sampled = fixture();
    sampled["parts"]["One"] = json!({
        "type":"step","parameters":{"stepTime_s":0.001,"before":0,"after":1}
    });
    sampled["parts"]["MATH1"] = block(1, "5+1/(x+(t-0.001))");
    sampled["parts"]["Z"] = json!({
        "type":"sampler", "parameters":{"soc":{"mode":"fixed","frequency_Hz":1000,"phase_deg":0}},
        "record":{"output":true}
    });
    sampled["nets"]["sample"] = json!(["MATH1.out", "Z.in"]);
    let (wave, warnings) = solver::simulate_with_warnings(&document(&sampled), |_| false).unwrap();
    assert!(warnings.is_empty());
    let row = wave.rows().rev().find(|r| r[0] == 0.001).unwrap();
    assert_eq!(row[column(&wave, "Z_out")], 0.0);
    assert_eq!(row[column(&wave, "MATH1_out")], 6.0);

    // The RC restart has a half step before the first 10 µs grid point.
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/math-function.litzsim")).unwrap();
    source["parts"]["MATH1"] = block(1, "1/(t-0.000005)");
    let (_, warnings) = solver::simulate_with_warnings(&document(&source), |_| false).unwrap();
    assert!(warnings.is_empty());
}
