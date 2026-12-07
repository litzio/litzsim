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
    assert_eq!(saved["version"], 14);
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
    for unsupported in [0, 1, 12, 15] {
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
