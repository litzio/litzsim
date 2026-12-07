use litzsim_core::circuit::{self, Document, Error, SaveMode};
use serde_json::{Value, json};

const RC: &[u8] = include_bytes!("../../../examples/rc.litzsim");

fn blank() -> Value {
    serde_json::to_value(Document::new()).unwrap()
}

fn read(value: &Value) -> Result<Document, Error> {
    Document::from_bytes(&serde_json::to_vec(value).unwrap())
}

fn rejection(value: &Value, reason: &str, path: &str) -> Error {
    let error = read(value).unwrap_err();
    assert_eq!(error.reason, Some(reason), "{error:?}");
    assert_eq!(error.path.as_deref(), Some(path), "{error:?}");
    error
}

#[test]
fn migrates_v13_only_on_save_and_rejects_mixed_versions() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["version"] = json!(13);
    let original = serde_json::to_vec_pretty(&source).unwrap();
    let folder = std::env::temp_dir().join(format!("litzsim-v14-test-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let folder = Cleanup(folder);
    let path = folder.0.join("rc.litzsim");
    std::fs::write(&path, &original).unwrap();
    let before = circuit::open(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), original);
    circuit::save(
        &path,
        &before.document,
        SaveMode::Replace {
            expected_disk_revision: &before.disk_revision,
        },
    )
    .unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["version"], 15);
    assert!(saved.get("variables").is_none());
    assert_eq!(circuit::open(&path).unwrap().document, before.document);

    for extra in [json!({}), json!({"gain": "2"}), Value::Null] {
        let mut mixed = source.clone();
        mixed["variables"] = extra;
        assert!(read(&mixed).is_err());
    }
    let mut mixed = source.clone();
    mixed["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("1k");
    assert!(read(&mixed).is_err());
    for parameters in [
        json!({"numerator": ["1"], "denominator": [1, 1000]}),
        json!({"expression": "1/(s+1k)"}),
    ] {
        let mut mixed = source.clone();
        mixed["parts"]["TF"] = json!({"type": "transferFunction", "parameters": parameters});
        assert!(read(&mixed).is_err());
    }
    for unsupported in [0, 1, 12, 16] {
        source["version"] = json!(unsupported);
        assert!(
            read(&source)
                .unwrap_err()
                .message
                .contains("unsupported circuit version")
        );
    }
}

#[test]
fn round_trips_sources_and_resolves_both_transfer_modes_after_frequency_change() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"f_c":"1k", "w_c":"2*pi*f_c", "K_p":2, "esr":"1u"});
    source["parts"]["C1"]["parameters"]["esr_ohm"] = json!(" esr ");
    source["parts"]["TF1"] = json!({
        "type":"transferFunction", "parameters":{"expression":"(K_p*w_c)/(s+w_c)", "initialState":[0.125]}
    });
    source["parts"]["TF2"] = json!({
        "type":"transferFunction", "parameters":{"numerator":["K_p*w_c"],"denominator":[1,"w_c"],"initialState":[0.125]}
    });
    let first = read(&source).unwrap();
    source["variables"]["f_c"] = json!("2k");
    let updated = read(&source).unwrap();
    assert_ne!(first.revision(), updated.revision());
    let saved = updated.to_bytes();
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(stored["variables"], source["variables"]);
    assert_eq!(stored["parts"]["C1"]["parameters"]["esr_ohm"], " esr ");
    assert_eq!(
        stored["parts"]["TF1"]["parameters"]["expression"],
        "(K_p*w_c)/(s+w_c)"
    );
    assert_eq!(
        stored["parts"]["TF2"]["parameters"]["denominator"][1],
        "w_c"
    );
    assert_eq!(Document::from_bytes(&saved).unwrap(), updated);

    let close = |actual: f64, expected: f64| {
        assert!(
            (actual - expected).abs() <= expected.abs() * 1e-14,
            "{actual} != {expected}"
        );
    };
    for (document, frequency) in [(&first, 1000.0), (&updated, 2000.0)] {
        let numeric = serde_json::to_value(document.numeric()).unwrap();
        assert!(numeric.get("variables").is_none());
        assert_eq!(numeric["parts"]["C1"]["parameters"]["esr_ohm"], 1e-6);
        let wc = 2.0 * std::f64::consts::PI * frequency;
        let tf1 = &numeric["parts"]["TF1"]["parameters"];
        let tf2 = &numeric["parts"]["TF2"]["parameters"];
        for (key, expected) in [
            ("numerator", vec![2.0 * wc]),
            ("denominator", vec![1.0, wc]),
        ] {
            for (index, expected) in expected.into_iter().enumerate() {
                let a = tf1[key][index].as_f64().unwrap();
                let b = tf2[key][index].as_f64().unwrap();
                close(a, expected);
                close(b, expected);
                close(a, b);
            }
        }
        assert_eq!(tf1["initialState"], tf2["initialState"]);
    }
}

#[test]
fn parses_scalar_precedence_si_boundaries_and_reverse_dependencies() {
    let cases = [
        ("a_result", 10_000.0001),
        ("100u", 0.0001),
        ("10k", 10_000.0),
        ("5m", 0.005),
        ("1.2e-1M", 120_000.0),
        ("m", 7.0),
        ("M", 8.0),
        ("-2^2", -4.0),
        ("2^-2", 0.25),
        ("2^3^2", 512.0),
        ("sqrt(.25)+1.", 1.5),
    ];
    let mut source = blank();
    source["variables"] =
        json!({"a_result":"b_middle + 100u", "b_middle":"z_value", "z_value":"10k", "m":7, "M":8});
    for (formula, expected) in cases {
        source["parts"]["G"] = json!({"type":"gain", "parameters":{"gain":formula}});
        let document = read(&source).unwrap();
        let numeric = serde_json::to_value(document.numeric()).unwrap();
        assert_eq!(
            numeric["parts"]["G"]["parameters"]["gain"], expected,
            "{formula}"
        );
    }
}

#[test]
fn diagnoses_expression_failures_at_source_paths() {
    let mut source = blank();
    for (formula, reason) in [
        ("10kHz", "syntax"),
        ("2pi", "syntax"),
        ("2 f_c", "syntax"),
        ("1e+", "syntax"),
        ("s", "syntax"),
        ("f_c", "undefined"),
        ("1/0", "nonFinite"),
        ("sqrt(-1)", "nonFinite"),
        ("1e308*10", "nonFinite"),
        ("(-2)^.5", "nonFinite"),
    ] {
        source["variables"] = json!({"bad":formula});
        rejection(&source, reason, "/variables/bad");
    }
    for (name, escaped) in [
        ("10z", "10z"),
        ("a/b~c", "a~1b~0c"),
        ("pi", "pi"),
        ("sqrt", "sqrt"),
        ("s", "s"),
    ] {
        source["variables"] = json!({(name):1});
        rejection(&source, "syntax", &format!("/variables/{escaped}"));
    }
    source["variables"] = json!({"f_c":"w_c", "w_c":"f_c"});
    let error = rejection(&source, "cycle", "/variables/w_c");
    assert_eq!(error.chain.unwrap(), ["f_c", "w_c", "f_c"]);
    source["variables"] = json!({"negative":-2});
    for value in [json!(-2), json!("negative")] {
        source["parts"]["R"] = json!({"type":"resistor", "parameters":{"resistance_ohm":value}});
        rejection(&source, "domain", "/parts/R/parameters/resistance_ohm");
    }
    let duplicate = r#"{"version":14,"variables":{"z":1,"z":2},"parts":{},"nets":{},"layout":{},"simulation":{"timeStep_s":1,"stopTime_s":1}}"#;
    assert!(
        Document::from_bytes(duplicate.as_bytes())
            .unwrap_err()
            .message
            .contains("duplicate key: z")
    );
}

#[test]
fn validates_transfer_polynomials_and_reports_original_fields() {
    let mut source = blank();
    source["variables"] = json!({"zero":0});
    let path = "/parts/TF/parameters";
    for (parameters, reason, field) in [
        (
            json!({"expression":"1/(zero*s+s^0)"}),
            "domain",
            "expression",
        ),
        (
            json!({"expression":"1/(s^2-s^2+s)"}),
            "domain",
            "expression",
        ),
        (json!({"expression":"s^2/(s+1)"}), "domain", "expression"),
        (json!({"expression":"1/(s^4+1)"}), "domain", "expression"),
        (json!({"expression":"1/(s^-1+1)"}), "domain", "expression"),
        (json!({"expression":"(1/s)/(s+1)"}), "domain", "expression"),
        (
            json!({"expression":"sqrt(s)/(s+1)"}),
            "domain",
            "expression",
        ),
        (json!({"expression":"s+1"}), "syntax", "expression"),
        (
            json!({"expression":"1/(s+1)","numerator":[1]}),
            "domain",
            "expression",
        ),
        (
            json!({"expression":"1/(s+1)","initialState":["zero"]}),
            "domain",
            "initialState",
        ),
        (json!({"numerator":[1]}), "domain", "denominator"),
        (
            json!({"numerator":[1],"denominator":["zero",1]}),
            "domain",
            "denominator",
        ),
        (
            json!({"numerator":["missing"],"denominator":[1,1]}),
            "undefined",
            "numerator/0",
        ),
    ] {
        source["parts"]["TF"] = json!({"type":"transferFunction","parameters":parameters});
        rejection(&source, reason, &format!("{path}/{field}"));
    }
    source["parts"]["TF"]["parameters"] = json!({
        "expression": "(2*(s+1)/sqrt(4))/((s+1)^3)"
    });
    let document = read(&source).unwrap();
    let numeric = serde_json::to_value(document.numeric()).unwrap();
    assert_eq!(
        numeric.pointer(&format!("{path}/numerator")).unwrap(),
        &json!([1.0, 1.0])
    );
    assert_eq!(
        numeric.pointer(&format!("{path}/denominator")).unwrap(),
        &json!([1.0, 3.0, 3.0, 1.0])
    );
}

#[test]
fn resolves_source_preview_and_pwm_clock_settings_through_core_entry_points() {
    use litzsim_core::{layout, solver};
    let mut source = blank();
    source["variables"] = json!({"rate":"10k"});
    source["parts"]["PWM"] = json!({
        "type":"pwm", "parameters":{"frequency_Hz":"rate","duty":0.25}
    });
    source["parts"]["ZOH"] = json!({
        "type":"sampler", "parameters":{"soc":{"mode":"pwm","pwm":"PWM","position":0.5}}
    });
    let document = read(&source).unwrap();
    assert_eq!(
        serde_json::to_value(solver::source_preview(&document, "PWM").unwrap()).unwrap(),
        serde_json::to_value(solver::source_preview(document.numeric(), "PWM").unwrap()).unwrap()
    );
    let schematic = serde_json::to_value(layout::layout(&document).unwrap()).unwrap();
    assert_eq!(schematic["revision"], document.revision());
    assert!(
        schematic["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|symbol| {
                symbol["id"] == "ZOH"
                    && symbol["clock"]["modes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|mode| mode["mode"] == "pwm" && mode["references"] == json!(["PWM"]))
            })
    );
}

#[test]
fn rename_then_remove_branch_uses_the_current_formula_circuit_layout() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("1k");
    let document = read(&source).unwrap();
    let operations: Vec<circuit::Operation> = serde_json::from_value(json!([
        {"op":"rename","id":"VC","newId":"VMOUT"},
        {"op":"removeBranch","terminals":["V1.p","R1.p"],"from":[0,32],"to":[96,32]}
    ]))
    .unwrap();

    let edited = circuit::apply(&document, &document.revision(), &operations).unwrap();
    let inspected = edited.document.inspect();
    assert!(!inspected.pin_nets.contains_key("VC.p"));
    assert_eq!(inspected.pin_nets["VMOUT.p"], Some("output"));
    assert_eq!(inspected.pin_nets["V1.p"], None);
    assert_eq!(inspected.pin_nets["R1.p"], None);
    let saved: Value = serde_json::from_slice(&edited.document.to_bytes()).unwrap();
    assert_eq!(saved["parts"]["R1"]["parameters"]["resistance_ohm"], "1k");
}

#[test]
fn batch_attributes_a_parameter_failure_to_its_own_edit() {
    let document = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<circuit::Operation>>(json!([
        {"op":"setParameter", "id":"C1", "key":"capacitance_F", "value":"-1u"},
        {"op":"setParameter", "id":"C1", "key":"initialVoltage_V", "value":2}
    ]))
    .unwrap();
    let error = circuit::apply(&document, &document.revision(), &ops).unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/C1/parameters/capacitance_F")
    );
    assert_eq!(error.operation, Some(1));
}

#[test]
fn batch_validates_variable_drafts_and_attributes_indirect_failures() {
    let document = Document::from_bytes(RC).unwrap();
    let apply = |document: &Document, ops: Value| {
        let ops = serde_json::from_value::<Vec<circuit::Operation>>(ops).unwrap();
        circuit::apply(document, &document.revision(), &ops)
    };
    let edited = apply(
        &document,
        json!([
            {"op":"setVariable", "name":"cap", "value":"base + base/2"},
            {"op":"setParameter", "id":"C1", "key":"capacitance_F", "value":"cap"},
            {"op":"setVariable", "name":"base", "value":"unit"},
            {"op":"setVariable", "name":"unit", "value":"2u"}
        ]),
    )
    .unwrap()
    .document;
    assert_eq!(json!(edited.inspect())["variables"]["cap"]["value"], 3e-6);
    assert_eq!(
        json!(edited.inspect())["variables"]["base"]["uses"],
        json!(["/variables/cap"])
    );

    let error = apply(
        &edited,
        json!([
            {"op":"setVariable", "name":"unit", "value":"-2u"},
            {"op":"setParameter", "id":"C1", "key":"initialVoltage_V", "value":2}
        ]),
    )
    .unwrap_err();
    assert_eq!(error.operation, Some(1));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/C1/parameters/capacitance_F")
    );
    assert_eq!(error.reason, Some("domain"));

    let changed = apply(
        &edited,
        json!([
            {"op":"setVariable", "name":"unit", "value":"0.002m"}
        ]),
    )
    .unwrap();
    assert_ne!(
        changed.receipt.after_revision,
        changed.receipt.before_revision
    );
    assert_eq!(changed.receipt.changed_variables, ["unit"]);
    assert_eq!(changed.receipt.affected_parts, ["C1"]);
    assert!(changed.receipt.modified.is_empty());

    for (draft, reason) in [
        ("10kHz", "syntax"),
        ("missing", "undefined"),
        ("1/0", "nonFinite"),
        ("cap", "cycle"),
    ] {
        let error = apply(
            &edited,
            json!([{"op":"setVariable", "name":"unit", "value":draft}]),
        )
        .unwrap_err();
        assert_eq!(error.reason, Some(reason), "{error:?}");
        assert_eq!(error.operation, Some(1));
        if reason == "cycle" {
            assert_eq!(error.chain.unwrap(), ["base", "unit", "cap", "base"]);
        }
    }
    let error = apply(
        &document,
        json!([
            {"op":"setParameter", "id":"R1", "key":"resistance_ohm", "value":"-1k"}
        ]),
    )
    .unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/R1/parameters/resistance_ohm")
    );
    assert_eq!(error.reason, Some("domain"));
}

#[test]
fn transfer_edits_validate_the_complete_mode_and_keep_initial_state_diagnostics() {
    let mut source = blank();
    source["variables"] = json!({"order":1,"lead":1,"offset":"2k"});
    source["parts"]["TF"] = json!({
        "type":"transferFunction",
        "parameters":{"expression":"1/(s^order+offset)", "initialState":[0.25]}
    });
    let document = read(&source).unwrap();
    let apply = |document: &Document, ops: Value| {
        let ops = serde_json::from_value::<Vec<circuit::Operation>>(ops).unwrap();
        circuit::apply(document, &document.revision(), &ops)
    };
    let numerator =
        json!({"op":"setParameter", "id":"TF", "key":"numerator", "value":["offset",1,1]});
    let denominator =
        json!({"op":"setParameter", "id":"TF", "key":"denominator", "value":["lead", 1, "offset"]});
    for (operations, missing) in [
        (json!([numerator]), "denominator"),
        (json!([denominator]), "numerator"),
    ] {
        let incomplete = apply(&document, operations).unwrap_err();
        assert_eq!(incomplete.operation, Some(1));
        assert_eq!(
            incomplete.path.unwrap(),
            format!("/parts/TF/parameters/{missing}")
        );
    }

    for (operations, index) in [
        (json!([numerator, denominator]), 2),
        (json!([denominator, numerator]), 1),
    ] {
        let edited = apply(&document, operations).unwrap();
        assert_eq!(edited.receipt.notices[0].operation, index);
        assert_eq!(
            json!(edited.document.inspect())["resolvedParameters"]["TF"],
            json!({"numerator":[2000.0,1.0,1.0],"denominator":[1.0,1.0,2000.0]})
        );
        let error = apply(
            &edited.document,
            json!([
                {"op":"setVariable", "name":"lead", "value":0},
                {"op":"setVariable", "name":"offset", "value":"3k"}
            ]),
        )
        .unwrap_err();
        assert_eq!(error.operation, Some(1));
        assert_eq!(
            error.path.as_deref(),
            Some("/parts/TF/parameters/denominator")
        );

        let expression = apply(&edited.document, json!([
            {"op":"setParameter", "id":"TF", "key":"expression", "value":"(2*offset)/(s+offset)"}
        ])).unwrap().document;
        assert_eq!(
            json!(expression)["parts"]["TF"]["parameters"],
            json!({"expression":"(2*offset)/(s+offset)"})
        );
    }

    let explicit_state = json!({"op":"setParameter","id":"TF","key":"initialState","value":[1,2]});
    let with_state = apply(&document, json!([explicit_state, numerator, denominator])).unwrap();
    assert!(with_state.receipt.notices.is_empty());
    assert_eq!(
        json!(with_state.document.inspect())["resolvedParameters"]["TF"]["initialState"],
        json!([1.0, 2.0])
    );

    let error = apply(
        &document,
        json!([
            {"op":"setVariable", "name":"order", "value":2}
        ]),
    )
    .unwrap_err();
    assert_eq!(error.reason, Some("domain"));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/TF/parameters/initialState")
    );
    assert_eq!(error.operation, Some(1));
    assert_eq!(document, read(&source).unwrap());
}

#[test]
fn branch_cut_uses_existing_geometry_while_transfer_mode_is_incomplete() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["parts"]["TF"] =
        json!({"type":"transferFunction","parameters":{"expression":"1/(s+1)"}});
    source["layout"]["TF"] = json!({"x":50,"y":50});
    let document = read(&source).unwrap();
    let drawing = litzsim_core::layout::layout(&document).unwrap();
    let segment = drawing
        .segments
        .iter()
        .find(|segment| segment.net_id == "input")
        .unwrap();
    let ops = serde_json::from_value::<Vec<circuit::Operation>>(json!([
        {"op":"setParameter", "id":"TF", "key":"numerator", "value":[2]},
        {"op":"removeBranch", "terminals":segment.terminals, "from":segment.from, "to":segment.to},
        {"op":"setParameter", "id":"TF", "key":"denominator", "value":[1, 2]}
    ]))
    .unwrap();
    let edited = circuit::apply(&document, &document.revision(), &ops).unwrap();
    assert_eq!(
        json!(edited.document.inspect())["resolvedParameters"]["TF"]["numerator"],
        json!([2.0])
    );
    assert!(edited.receipt.nets.contains_key("input"));
}

#[test]
fn cycle_attributes_only_edits_to_variables_on_the_closed_chain() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"a":1, "b":"a+c", "c":1});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("b");
    let document = read(&source).unwrap();
    let ops = serde_json::from_value::<Vec<circuit::Operation>>(json!([
        {"op":"setVariable", "name":"a", "value":"b"},
        {"op":"setVariable", "name":"c", "value":2}
    ]))
    .unwrap();
    let error = circuit::apply(&document, &document.revision(), &ops).unwrap_err();
    assert_eq!(error.reason, Some("cycle"));
    assert_eq!(error.chain.as_deref().unwrap(), ["a", "b", "a"]);
    assert_eq!(error.operation, Some(1));
}
