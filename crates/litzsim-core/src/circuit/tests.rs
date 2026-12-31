use super::*;
use serde_json::json;
use std::fs;
use std::sync::Barrier;

#[path = "../../../../tests/support/save_test.rs"]
mod save_test;

const RC: &[u8] = include_bytes!("../../../../examples/rc.litzsim");
const RLC: &[u8] = include_bytes!("../../../../examples/rlc.litzsim");
const BUCK: &[u8] = include_bytes!("../../../../tests/fixtures/solver/buck.litzsim");
// Automatic editing and migration cases need the original required bends.
const BENT_BUCK: &[u8] = include_bytes!("../../../../tests/fixtures/v19/buck.litzsim");

fn dual_buck() -> Value {
    serde_json::from_slice(include_bytes!(
        "../../../../examples/buck-dual-loop.litzsim"
    ))
    .unwrap()
}

fn averaged(value: &Value) -> Result<crate::average_buck::Copy, Error> {
    crate::average_buck::prepare(
        &Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap(),
    )
}

#[test]
fn average_buck_refuses_nonideal_supply_even_with_regulated_output() {
    let mut source = dual_buck();
    source["variables"]["Rs"] = json!(0.5);
    source["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!("Rs");
    let error = averaged(&source).err().unwrap();
    assert_eq!(error.reason, Some("buckInputResistance"));
    assert_eq!(error.target_id.as_deref(), Some("V1"));
}

#[test]
fn average_buck_warns_about_oscillation_before_a_heavier_load() {
    let mut source = dual_buck();
    source["variables"]["Imax"] = json!(80);
    source["variables"]["Imin"] = json!(0);
    for (kp, load) in [(1., 0.2), (1.2, 0.1)] {
        source["parts"]["PI_I"]["parameters"]["kp"] = json!(kp);
        source["parts"]["LOAD"]["parameters"]["after"] = json!(load);
        let copy = averaged(&source).unwrap();
        let current = &copy.comparison["current"];
        assert!(current["percentOfOriginalEndMean"].as_f64().unwrap() < 2.);
        assert!(current["maxPercent"].as_f64().unwrap() > 2.);
        assert!(current["percentFrom_s"].as_f64().unwrap() < 0.006);
        assert_eq!(copy.warnings.len(), 1);
        assert_eq!(copy.warnings[0]["targetId"], "L1");
    }
}

#[test]
fn average_buck_partial_period_cannot_trigger_a_ripple_warning() {
    let mut source = dual_buck();
    source["variables"]["Imin"] = json!(0);
    source["parts"]["REF"]["parameters"]["slope_per_s"] = json!(250);
    for stop in [0.026, 0.0260001] {
        source["simulation"]["stopTime_s"] = json!(stop);
        let copy = averaged(&source).unwrap();
        let current = &copy.comparison["current"];
        assert!(copy.warnings.is_empty());
        assert!(current["maxPercent"].as_f64().unwrap() <= 2.);
        assert!(current["percentTo_s"].as_f64().unwrap() <= 0.026);
        if stop > 0.026 {
            // The full-run diagnostic still sees the last 0.1 us.
            assert!(current["percentOfOriginalEndMean"].as_f64().unwrap() > 2.);
            assert_eq!(current["to_s"], stop);
        }
    }
}

#[test]
fn average_buck_does_not_mix_the_first_twenty_cycles_with_the_heavier_load() {
    let mut source = dual_buck();
    source["variables"]["Imin"] = json!(0);
    source["variables"]["Imax"] = json!(80);
    let parts = &mut source["parts"];
    parts["REF"] = json!({"type":"constant","parameters":{"value":5}});
    parts["PI_V"]["parameters"]["initialIntegral"] = json!(2);
    parts["PI_I"]["parameters"]["initialIntegral"] = json!(5. / 12.);
    parts["C1"]["parameters"]["initialVoltage_V"] = json!(5);
    // Start at the valley of the 2 A, 5 V operating point.
    parts["L1"]["parameters"]["initialCurrent_A"] =
        json!(2. - 7. * (5. / 12.) * 1e-5 / (2. * 1e-4));
    parts["LOAD"]["parameters"]["stepTime_s"] = json!(0.0002);
    parts["LOAD"]["parameters"]["after"] = json!(0.2);
    let copy = averaged(&source).unwrap();
    let current = &copy.comparison["current"];
    assert_eq!(copy.warnings.len(), 1);
    assert_eq!(copy.warnings[0]["targetId"], "L1");
    assert!(current["percentTo_s"].as_f64().unwrap() <= 0.0002);
    assert!(current["maxPercent"].as_f64().unwrap() > 2.);
    assert!(current["denominator"].as_f64().unwrap() < 2.5);
}

#[test]
fn average_buck_voltage_clock_must_start_the_period() {
    let mut source: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/buck-voltage-loop.litzsim"
    ))
    .unwrap();
    // Keep the PI legal independently of the sampler's phase.
    source["parts"]["PI"]["parameters"]["sampleClock"] =
        json!({"mode":"pwm","pwm":"PWM","position":0});
    source["parts"]["ZOH_V"]["parameters"]["soc"]["phase_deg"] = json!(90);
    let error = averaged(&source).err().unwrap();
    assert_eq!(error.reason, Some("unsupportedBuckControl"));
    assert_eq!(error.target_id.as_deref(), Some("ZOH_V"));
}

#[test]
fn average_buck_pi_clock_must_start_the_period() {
    let mut source = dual_buck();
    source["parts"]["PI_I"]["parameters"]["sampleClock"]["position"] = json!(0.1);
    let error = averaged(&source).err().unwrap();
    assert_eq!(error.reason, Some("unsupportedBuckControl"));
    assert_eq!(error.target_id.as_deref(), Some("PI_I"));
}

#[test]
fn average_buck_rejects_fast_current_loop() {
    let mut source = dual_buck();
    source["parts"]["PI_I"]["parameters"]["kp"] = json!(4);
    let error = averaged(&source).err().unwrap();
    assert_eq!(error.reason, Some("unsupportedBuckControl"));
    assert_eq!(error.target_id.as_deref(), Some("PI_I"));
}

#[test]
fn average_buck_whole_period_when_ripple_is_slower_than_one_millisecond() {
    let mut source: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/buck.litzsim")).unwrap();
    source["variables"]["fsw"] = json!(500);
    source["variables"]["L"] = json!(0.0066);
    source["variables"]["Cout"] = json!(0.0003);
    source["parts"]["L1"]["parameters"]["initialCurrent_A"] =
        json!(2.5 - 7. * 5. / 12. / (2. * 0.0066 * 500.));
    source["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(5);
    source["simulation"] = json!({"timeStep_s":1e-5,"stopTime_s":0.1});
    let result = averaged(&source).unwrap();
    assert!((result.comparison["endWindowStart_s"].as_f64().unwrap() - 0.098).abs() < 1e-12);
}

#[test]
fn average_buck_checks_full_resolution_conduction_and_the_feedback_clock() {
    let mut source = dual_buck();
    let result = averaged(&source).unwrap();
    assert_eq!(result.warnings.len(), 1);
    assert!(
        result.comparison["current"]["maxDifference"]
            .as_f64()
            .unwrap()
            > 0.
    );
    assert_eq!(result.comparison["current"]["from_s"], 0.);
    source["parts"]["ZOH_I"]["parameters"]["soc"] = json!({"mode":"pwm","pwm":"PWM","position":0});
    let error = averaged(&source).err().unwrap();
    assert_eq!(error.reason, Some("buckCurrentSample"));
    assert_eq!(error.target_id.as_deref(), Some("ZOH_I"));

    let mut light: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/buck.litzsim")).unwrap();
    light["variables"]["Rload"] = json!(120);
    light["simulation"]["outputStart_s"] = json!(0.001);
    light["simulation"]["outputStep_s"] = json!(1e-5);
    light["parts"]["L1"]["record"]["current"] = json!(false);
    let error = averaged(&light).err().unwrap();
    assert_eq!(error.reason, Some("buckDiscontinuous"));
    assert!(error.actual.unwrap()["time_s"].as_f64().unwrap() < 0.001);
}

const PFC: &[u8] = include_bytes!("../../../../tests/fixtures/archived-pfc-v1.litzsim");

#[test]
fn simulation_revision_preserves_v31_hashes_across_format_versions() {
    // Hashes recorded by the 0.17.0 CLI for a run and a loop sweep.
    let sweep = include_bytes!("../../../../examples/buck-ac-sweep.litzsim");
    // The hash of this one was recorded by the last v35 build.
    let mut with_model: Value = serde_json::from_slice(RC).unwrap();
    with_model["simulation"]["model"] = json!("mna");
    let with_model = serde_json::to_vec(&with_model).unwrap();
    for (bytes, expected) in [
        (
            with_model.as_slice(),
            "ef121ff7ba552d6f3c121a1c2fdae33d867ff049fdbadb6f2e4aa4e17f1c9a1b",
        ),
        (
            RC,
            "43bdb91a8e583a0d55523e6341c55face397b26d0558df9e262db4da995f24b9",
        ),
        (
            sweep.as_slice(),
            "d4ac3f9f07bf98208b3251344b65cabb6b151869cb10bbf517957b13e613e1f7",
        ),
    ] {
        let mut doc = Document::from_bytes(bytes).unwrap();
        assert_eq!(doc.simulation_revision(), expected);
        // Reading an older file would upgrade it before computing either hash.
        let full = doc.revision();
        doc.0.version = 29;
        assert_ne!(doc.revision(), full);
        assert_eq!(doc.simulation_revision(), expected);
    }
}

#[test]
fn v35_files_drop_only_the_integration_method() {
    // Odd spacing shows that every other byte survives. The
    // subcircuit uses the same name for a variable.
    let file = |version: i32, settings: &str| {
        format!(
            r#"{{ "version":{version}, "subcircuits":{{"Box":{{
  "variables":{{"integrationMethod" : 2}}, "parts":{{"K":{{"type":"constant","parameters":{{"value":"integrationMethod"}}}},
    "o":{{"type":"outputPort","parameters":{{"side":"right"}}}}}},
  "nets":{{"o":["K.out","o.p"]}},"layout":{{"K":{{"x":0,"y":0}},"o":{{"x":4,"y":0}}}} }}}},
 "parts":{{"X1":{{"type":"subcircuit","definition":"Box","parameters":{{}}}}}},"nets":{{}},
 "simulation" : {settings}, "layout":{{"X1":{{"x":0,"y":0}}}} }}"#
        )
    };
    let upgraded = |settings: &str| {
        let source = file(35, settings);
        let (bytes, from) = migration::upgrade(source.as_bytes()).unwrap();
        assert_eq!(from, Some(35));
        String::from_utf8(bytes.into_owned()).unwrap()
    };
    for (before, after) in [
        (
            r#"{"timeStep_s":1e-6 , "stopTime_s":1.0e-3 }"#,
            r#"{"timeStep_s":1e-6 , "stopTime_s":1.0e-3 }"#,
        ),
        (
            r#"{"timeStep_s":1e-6 , "stopTime_s":1.0e-3 , "integrationMethod" : "trapezoidal" }"#,
            r#"{"timeStep_s":1e-6 , "stopTime_s":1.0e-3  }"#,
        ),
        (
            r#"{ "integrationMethod":"backwardEuler" , "timeStep_s":1e-6,"stopTime_s":1.0e-3}"#,
            r#"{  "timeStep_s":1e-6,"stopTime_s":1.0e-3}"#,
        ),
        (
            r#"{"timeStep_s":1e-6,"integrationMethod":"backwardEuler","stopTime_s":1.0e-3}"#,
            r#"{"timeStep_s":1e-6,"stopTime_s":1.0e-3}"#,
        ),
    ] {
        assert_eq!(upgraded(before), file(37, after));
        let old = Document::from_bytes(file(35, before).as_bytes()).unwrap();
        let new = Document::from_bytes(file(37, after).as_bytes()).unwrap();
        assert_eq!(old, new);
        assert_eq!(Document::from_bytes(&old.to_bytes()).unwrap(), old);
    }
    // Alone in the settings, it leaves an object without its required times.
    assert_eq!(
        upgraded(r#"{ "integrationMethod":"trapezoidal" }"#),
        file(37, "{ }")
    );

    let rejected = |version: i32, settings: &str| {
        let error = Document::from_bytes(file(version, settings).as_bytes()).unwrap_err();
        assert_eq!(error.code, "invalidCircuit");
        error.message
    };
    // Every older file goes through v35, so its rules are the same.
    for version in [17, 35] {
        for value in [r#""unknown""#, r#""BackwardEuler""#, "null", "1", "{}"] {
            let settings =
                format!(r#"{{"timeStep_s":1e-6,"stopTime_s":1e-3,"integrationMethod":{value}}}"#);
            let message = rejected(version, &settings);
            assert!(
                message.starts_with("simulation.integrationMethod: "),
                "{message}"
            );
        }
    }
    let twice = r#"{"integrationMethod":"trapezoidal","timeStep_s":1e-6,"stopTime_s":1e-3,"integrationMethod":"trapezoidal"}"#;
    let message = rejected(35, twice);
    assert!(
        message.contains("duplicate field `integrationMethod`"),
        "{message}"
    );
    // Today's files treat it like any other unknown setting.
    let [method, other] = ["integrationMethod", "later"].map(|key| {
        let settings = format!(r#"{{"timeStep_s":1e-6,"stopTime_s":1e-3,"{key}":"trapezoidal"}}"#);
        let message = rejected(36, &settings);
        let (message, _position) = message.rsplit_once(" at line ").unwrap();
        message.replace(key, "KEY")
    });
    assert!(method.contains("unknown field `KEY`"), "{method}");
    assert_eq!(method, other);
}

#[test]
fn simulation_revision_ignores_drawing_edits_but_tracks_run_inputs() {
    let check = |bytes: &[u8], path: &str, value: Value, affects_run: bool| {
        let original = Document::from_bytes(bytes).unwrap();
        let mut file = json!(original);
        let (parent, key) = path.rsplit_once('/').unwrap();
        file.pointer_mut(parent).unwrap()[key] = value;
        let edited = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert_ne!(original.revision(), edited.revision(), "{path}");
        assert_eq!(
            original.simulation_revision() != edited.simulation_revision(),
            affects_run,
            "{path}"
        );
    };
    for (path, value) in [
        ("/layout/R1/x", json!(5)),
        ("/layout/R1/rotation", json!(90)),
        ("/layout/R1/mirror", json!("horizontal")),
        ("/parts/R1/showName", json!(false)),
        ("/bends", json!({"R1.p":{"x":2,"y":0}})),
    ] {
        check(RC, path, value, false);
    }
    check(BUCK, "/routes", json!({}), false);
    for (path, value) in [
        ("/parts/R1/parameters/resistance_ohm", json!(2000)),
        ("/nets/input", json!(["V1.p"])),
        ("/parts/R1/state", json!("disabled")),
        ("/parts/R1/state", json!("bypassed")),
        ("/variables", json!({"gain":2})),
        ("/simulation/stopTime_s", json!(0.01)),
        ("/parts/R1/record", json!({"current":true})),
        (
            "/parts/R2",
            json!({"type":"resistor","parameters":{"resistance_ohm":100}}),
        ),
    ] {
        check(RC, path, value, true);
    }
    let system = include_bytes!("../../../../examples/pfc-cllc-system.litzsim");
    for (path, value) in [
        ("layout/AVG/x", json!(31)),
        ("parts/AVG/showName", json!(false)),
        ("parts/ERR/parameters/iconShape", json!("rectangular")),
        ("parts/bus/parameters/side", json!("right")),
        ("source/file", json!("copy.litzsim")),
    ] {
        check(system, &format!("/subcircuits/CLLC/{path}"), value, false);
    }
    check(system, "/subcircuits/PfcControl/routes", json!({}), false);
    check(
        system,
        "/subcircuits/CLLC/parts/AVG/parameters/expression",
        json!("5000/(s+5000)"),
        true,
    );
}

#[test]
fn show_name_only_omits_block_id_captions() {
    let mut input: Value = serde_json::from_slice(RC).unwrap();
    input["parts"]["NET"] = json!({"type": "label", "parameters": {"text": "INPUT"}});
    input["layout"]["NET"] = json!({"x": -5, "y": -5});
    let from = |value: &Value| Document::from_bytes(&serde_json::to_vec(value).unwrap());
    let original = from(&input).unwrap();
    input["parts"]["R1"]["showName"] = json!(true);
    assert_eq!(from(&input).unwrap(), original);
    input["parts"]["R1"]["showName"] = Value::Null;
    assert_eq!(from(&input).unwrap_err().code, "invalidCircuit");
    input["parts"]["R1"]
        .as_object_mut()
        .unwrap()
        .remove("showName");
    input["parts"]["NET"]["showName"] = json!(false);
    assert_eq!(from(&input).unwrap_err().target_id.as_deref(), Some("NET"));

    let set = |id: &str, show| Operation::SetShowName {
        id: id.into(),
        show,
    };
    let revision = original.revision();
    let error = apply(&original, &revision, &[set("NET", false)]).unwrap_err();
    assert_eq!(error.code, "operationFailed");
    assert_eq!(error.target_id.as_deref(), Some("NET"));
    let hidden = apply(&original, &revision, &[set("R1", false), set("GND", false)])
        .unwrap()
        .document;
    let saved = hidden.to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert_eq!(reopened, hidden);
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(stored["version"], 37);
    assert_eq!(stored["parts"]["R1"]["showName"], false);
    assert_eq!(stored["parts"]["GND"]["showName"], false);
    assert!(stored["parts"]["V1"].get("showName").is_none());
    let layout = crate::layout::layout(&reopened).unwrap();
    let labels: BTreeMap<_, _> = layout
        .labels
        .iter()
        .map(|label| (label.id.as_str(), label.text.as_str()))
        .collect();
    assert!(!labels.contains_key("R1:id"));
    assert!(!labels.contains_key("GND:id"));
    for (id, text) in [
        ("R1:value", "1 kΩ"),
        ("NET:id", "INPUT"),
        ("VC.p:polarity", "+"),
        ("V1:id", "V1"),
    ] {
        assert_eq!(labels[id], text);
    }
    let shown = apply(
        &hidden,
        &hidden.revision(),
        &[set("R1", true), set("GND", true)],
    )
    .unwrap()
    .document;
    assert_eq!(shown.revision(), revision);
}

#[test]
fn show_value_hides_only_value_captions_and_keeps_fixed_routes() {
    let mut input: Value = serde_json::from_slice(BUCK).unwrap();
    let from = |value: &Value| Document::from_bytes(&serde_json::to_vec(value).unwrap());
    let original = from(&input).unwrap();
    input["parts"]["R1"]["showValue"] = json!(true);
    assert_eq!(from(&input).unwrap(), original);
    input["parts"]["R1"]["showValue"] = Value::Null;
    assert_eq!(from(&input).unwrap_err().code, "invalidCircuit");
    input["parts"]["R1"]
        .as_object_mut()
        .unwrap()
        .remove("showValue");
    // A ground has no value label to hide.
    input["parts"]["GND"]["showValue"] = json!(false);
    assert_eq!(from(&input).unwrap_err().target_id.as_deref(), Some("GND"));

    let set = |id: &str, show| Operation::SetShowValue {
        id: id.into(),
        show,
    };
    let revision = original.revision();
    let error = apply(&original, &revision, &[set("GND", false)]).unwrap_err();
    assert_eq!(error.code, "operationFailed");
    assert_eq!(error.target_id.as_deref(), Some("GND"));
    let edited = apply(&original, &revision, &[set("R1", false), set("C1", false)]).unwrap();
    assert!(edited.receipt.route_changes.is_empty());
    let hidden = edited.document;
    assert_eq!(hidden.0.routes, original.0.routes);
    assert_eq!(hidden.simulation_revision(), original.simulation_revision());
    let saved = hidden.to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert_eq!(reopened, hidden);
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(stored["parts"]["R1"]["showValue"], false);
    assert!(stored["parts"]["L1"].get("showValue").is_none());
    assert!(stored["parts"]["R1"].get("showName").is_none());

    let before = crate::layout::layout(&original).unwrap();
    let after = crate::layout::layout(&reopened).unwrap();
    let ids = |layout: &crate::layout::Layout<'_>| {
        layout
            .labels
            .iter()
            .map(|label| label.id.clone())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let removed: Vec<_> = ids(&before).difference(&ids(&after)).cloned().collect();
    assert_eq!(removed, ["C1:value", "R1:value"]);
    assert!(ids(&after).is_subset(&ids(&before)));
    assert!(after.issues.is_empty());
    assert_eq!(after.fixed_net_ids, before.fixed_net_ids);
    let value_labels: BTreeMap<_, _> = after
        .symbols
        .iter()
        .map(|symbol| (symbol.id, symbol.value_label))
        .collect();
    assert!(value_labels["R1"] && !value_labels["GND"] && !value_labels["VC"]);

    let shown = apply(
        &reopened,
        &reopened.revision(),
        &[set("R1", true), set("C1", true)],
    )
    .unwrap();
    assert!(shown.receipt.route_changes.is_empty());
    assert_eq!(shown.document.revision(), revision);
}

#[test]
fn archived_examples_keep_their_data_and_have_canonical_bytes() {
    // Compare against the canonical v1 baseline without v6 simulation metadata.
    for (bytes, before_mirror) in [
        (
            RC,
            "beef73be34c48f491566516f2299bccc649ebff4d200850f6e5dd8f138e6ef79",
        ),
        (
            RLC,
            "8dd84ee9b327a2183e8f9329e20426a3f2c9cd47fe261bbb980f6cf13a883cba",
        ),
        (BUCK, ""),
    ] {
        let original = Document::from_bytes(bytes).unwrap();
        let saved = original.to_bytes();
        let reopened = Document::from_bytes(&saved).unwrap();
        assert_eq!(original, reopened);
        assert_eq!(saved, reopened.to_bytes());
        let version_one =
            std::str::from_utf8(&saved)
                .unwrap()
                .replacen(r#""version": 37"#, r#""version": 1"#, 1);
        if !before_mirror.is_empty() {
            assert_eq!(revision(version_one.as_bytes()), before_mirror);
        }
        assert!(Document::from_bytes(version_one.as_bytes()).is_err());
        let version_two = version_one.replacen(r#""version": 1"#, r#""version": 2"#, 1);
        assert!(Document::from_bytes(version_two.as_bytes()).is_err());
        let version_four = version_one.replacen(r#""version": 1"#, r#""version": 4"#, 1);
        assert_eq!(
            Document::from_bytes(version_four.as_bytes())
                .unwrap_err()
                .target_id
                .as_deref(),
            Some("version")
        );
        let version_three = version_one.replacen(r#""version": 1"#, r#""version": 3"#, 1);
        let error = Document::from_bytes(version_three.as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("version"));
        assert!(error.message.contains("unsupported circuit version: 3"));
        let version_five = version_one.replacen(r#""version": 1"#, r#""version": 5"#, 1);
        let error = Document::from_bytes(version_five.as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("version"));
        assert!(error.message.contains("unsupported circuit version: 5"));
        let version_six = version_one.replacen(r#""version": 1"#, r#""version": 6"#, 1);
        let error = Document::from_bytes(version_six.as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("version"));
        assert!(error.message.contains("unsupported circuit version: 6"));
        let version_seven = version_one.replacen(r#""version": 1"#, r#""version": 7"#, 1);
        let error = Document::from_bytes(version_seven.as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("version"));
        assert!(error.message.contains("unsupported circuit version: 7"));
        let version_eight = version_one.replacen(r#""version": 1"#, r#""version": 8"#, 1);
        let error = Document::from_bytes(version_eight.as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("version"));
        assert!(error.message.contains("unsupported circuit version: 8"));
        let mut source: Value = serde_json::from_slice(bytes).unwrap();
        let mut canonical: Value = serde_json::from_slice(&saved).unwrap();
        normalize_numbers(&mut source);
        normalize_numbers(&mut canonical);
        assert_eq!(source, canonical);
        assert!(reopened.inspect().missing_pins.is_empty());
        let inspection = json!(reopened.inspect());
        assert_eq!(
            inspection["measurements"]["VC"],
            json!({
                "quantity": "voltage", "unit": "V", "fromPin": "p", "toPin": "n", "partPath": "VC"
            })
        );
    }

    let alternative_spelling = std::str::from_utf8(RC)
        .unwrap()
        .replace("0.00001", "1e-5")
        .replace(r#""voltage_V": 5"#, r#""voltage_V": 5e0"#);
    assert_eq!(
        Document::from_bytes(RC).unwrap().revision(),
        Document::from_bytes(alternative_spelling.as_bytes())
            .unwrap()
            .revision()
    );

    let mut settings: Value = serde_json::from_slice(BUCK).unwrap();
    settings["simulation"]["outputStep_s"] = json!(4e-7);
    let with_stride = Document::from_bytes(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(
        json!(with_stride)["simulation"]["outputStep_s"],
        json!(4e-7)
    );
}

#[test]
fn transformer_document_requires_positive_ratio_and_fixed_pins() {
    let mut document: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/ideal-transformer.litzsim"
    ))
    .unwrap();
    let read = |document: &Value| Document::from_bytes(&serde_json::to_vec(document).unwrap());

    for invalid in [json!(0), json!(-1), json!("-1"), Value::Null] {
        document["parts"]["T1"]["parameters"]["turnsRatio"] = invalid;
        let error = read(&document).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("T1"));
        assert!(error.message.contains("turnsRatio"));
    }
    document["parts"]["T1"]["parameters"] = json!({});
    assert!(
        read(&document)
            .unwrap_err()
            .message
            .contains("missing parameter: turnsRatio")
    );
    document["parts"]["T1"]["parameters"] = json!({"turnsRatio": 2, "polarity": -1});
    assert!(
        read(&document)
            .unwrap_err()
            .message
            .contains("unknown parameter: polarity")
    );
    document["parts"]["T1"]["parameters"] = json!({"turnsRatio": 2});
    document["parts"]["T1"]["record"] = json!({"voltage": true});
    assert!(
        read(&document)
            .unwrap_err()
            .message
            .contains("does not support waveform recording")
    );
    document["parts"]["T1"]
        .as_object_mut()
        .unwrap()
        .remove("record");
    document["nets"]["primary"][1] = json!("T1.p");
    assert_eq!(
        read(&document).unwrap_err().target_id.as_deref(),
        Some("T1.p")
    );
}

#[test]
fn omitting_each_new_part_parameter_reads_or_reports_invalid_circuit() {
    for &kind in PART_KINDS {
        let parameters = part_definition(kind).unwrap().new_parameters("P");
        if parameters.is_empty() {
            continue;
        }
        let read = |params: &BTreeMap<String, Value>| {
            let mut file = json!(Document::new());
            let parts = json!({"P":{"type":kind, "parameters":params}});
            if PORT_KINDS.contains(&kind) {
                file["subcircuits"] = json!({"Stage":{"parts":parts, "nets":{}, "layout":{}}});
            } else {
                file["parts"] = parts;
            }
            Document::from_bytes(&serde_json::to_vec(&file).unwrap())
        };
        read(&parameters).unwrap_or_else(|error| panic!("{kind}: {error:?}"));
        for key in parameters.keys() {
            let mut missing = parameters.clone();
            missing.remove(key);
            if let Err(error) = read(&missing) {
                assert_eq!(error.code, "invalidCircuit", "{kind}.{key}: {error:?}");
            }
        }
    }
}

#[test]
fn resistance_defaults_stay_out_of_files_and_remain_editable() {
    let original = Document::from_bytes(RC).unwrap();
    let inspection = json!(original.inspect());
    assert_eq!(
        inspection["document"]["parts"]["C1"]["parameters"]["esr_ohm"],
        json!(1e-6)
    );
    assert_eq!(
        inspection["document"]["parts"]["V1"]["parameters"]["internalResistance_ohm"],
        json!(0.0)
    );
    let mut explicit: Value = serde_json::from_slice(RC).unwrap();
    explicit["parts"]["C1"]["parameters"]["esr_ohm"] = json!(1e-6);
    explicit["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!(0);
    let explicit = Document::from_bytes(&serde_json::to_vec(&explicit).unwrap()).unwrap();
    assert_eq!(explicit.to_bytes(), original.to_bytes());

    let set_esr = |document: &Document, value: f64| {
        apply(
            document,
            &document.revision(),
            &[Operation::SetParameter {
                id: "C1".into(),
                key: "esr_ohm".into(),
                value: value.into(),
            }],
        )
        .unwrap()
        .document
    };
    let ideal = set_esr(&original, 0.0);
    let saved: Value = serde_json::from_slice(&ideal.to_bytes()).unwrap();
    assert_eq!(saved["parts"]["C1"]["parameters"]["esr_ohm"], json!(0.0));
    let reopened = Document::from_bytes(&ideal.to_bytes()).unwrap();
    assert_eq!(set_esr(&reopened, 1e-6).to_bytes(), original.to_bytes());
}

#[test]
fn buck_resistances_are_optional_nonnegative_and_round_trip() {
    let original = Document::from_bytes(BUCK).unwrap();
    for (id, key) in [
        ("L1", "dcr_ohm"),
        ("Q1", "onResistance_ohm"),
        ("Q1", "bodyDiodeForwardVoltage_V"),
        ("D1", "onResistance_ohm"),
        ("D1", "forwardVoltage_V"),
    ] {
        let set = |doc: &Document, value: Value| {
            apply(
                doc,
                &doc.revision(),
                &[Operation::SetParameter {
                    id: id.into(),
                    key: key.into(),
                    value,
                }],
            )
        };
        assert_eq!(original.0.parts[id].parameters[key], json!(0.0));
        for invalid in [json!(-0.01), json!("1/0"), Value::Null] {
            let error = set(&original, invalid).err().unwrap();
            assert_eq!(error.path, Some(format!("/parts/{id}/parameters/{key}")));
        }
        let edited = set(&original, json!(0.05)).unwrap().document;
        let reopened = Document::from_bytes(&edited.to_bytes()).unwrap();
        assert_eq!(reopened.0.parts[id].parameters[key], json!(0.05));
        let reset = set(&reopened, json!(0)).unwrap().document;
        assert_eq!(reset.to_bytes(), original.to_bytes());
    }
}

#[test]
fn mirrors_across_sheet_axes_at_every_rotation_and_restores_on_undo() {
    let original = Document::from_bytes(BENT_BUCK).unwrap();
    let mut rotated = original.clone();
    let id = "Q1".to_owned();
    let rotate = || Operation::Rotate { id: id.clone() };
    let mirror = |axis| Operation::Mirror {
        id: id.clone(),
        axis,
    };
    // Q1 starts at 270° around [8, 2]. D, G and S have asymmetric offsets.
    for expected in [
        [[7, 2], [8, 3], [9, 2]],
        [[8, 1], [7, 2], [8, 3]],
        [[9, 2], [8, 1], [7, 2]],
        [[8, 3], [9, 2], [8, 1]],
    ] {
        let pins = |document: &Document| {
            let position = document.inspect().pin_positions;
            [position["Q1.d"], position["Q1.g"], position["Q1.s"]]
        };
        assert_eq!(pins(&rotated), expected);
        let rev = rotated.revision();
        let next_rotation = apply(&rotated, &rev, &[rotate()]).unwrap().document;
        for (axis, field) in [
            (MirrorAxis::Horizontal, "horizontal"),
            (MirrorAxis::Vertical, "vertical"),
        ] {
            let result = apply(&rotated, &rev, &[mirror(axis)]).unwrap();
            assert_eq!(result.receipt.modified, ["Q1"]);
            assert!(result.receipt.nets.is_empty());
            assert_eq!(json!(result.document)["layout"]["Q1"]["mirror"], field);
            let expected_flip = expected.map(|[x, y]| match axis {
                MirrorAxis::Horizontal => [16 - x, y],
                MirrorAxis::Vertical => [x, 4 - y],
            });
            let reopened = Document::from_bytes(&result.document.to_bytes()).unwrap();
            assert_eq!(reopened, result.document);
            assert_eq!(pins(&reopened), expected_flip);
            let turned = apply(&reopened, &reopened.revision(), &[rotate()])
                .unwrap()
                .document;
            assert_eq!(pins(&turned), expected_flip.map(|[x, y]| [10 - y, x - 6]));
            let undone = undo(&reopened, &result.receipt.after_revision, &rev, &rotated).unwrap();
            assert_eq!(undone.document.to_bytes(), rotated.to_bytes());
            let toggled = apply(&reopened, &reopened.revision(), &[mirror(axis)]).unwrap();
            assert_eq!(toggled.document.to_bytes(), rotated.to_bytes());
        }
        let combined = apply(
            &rotated,
            &rev,
            &[mirror(MirrorAxis::Horizontal), mirror(MirrorAxis::Vertical)],
        )
        .unwrap();
        assert!(
            json!(combined.document)["layout"]["Q1"]
                .get("mirror")
                .is_none()
        );
        assert_eq!(
            pins(&combined.document),
            expected.map(|[x, y]| [16 - x, 4 - y])
        );
        rotated = next_rotation;
    }
}

#[test]
fn group_transforms_move_centers_and_pins_together_without_changing_nets() {
    let mut input: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/buck-dual-loop.litzsim"
    ))
    .unwrap();
    input.as_object_mut().unwrap().remove("routes");
    input["parts"]["NET"] = json!({"type": "label", "parameters": {"text": "SENSE"}});
    // NET and unselected REF use the implicit origin.
    input["layout"].as_object_mut().unwrap().remove("REF");
    input["layout"]["CS"]["x"] = json!(-5);
    input["layout"]["CS"]["y"] = json!(-1);
    input["layout"]["GND"] = json!({"x": 4, "y": 5});
    input["layout"]["VR1"]["x"] = json!(1);
    input["layout"]["VR1"]["y"] = json!(0);
    let sensed = input["nets"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|net| net.as_array().unwrap().contains(&json!("CS.p")))
        .unwrap();
    sensed.as_array_mut().unwrap().push(json!("NET.p"));
    let original = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let original_layout = crate::layout::layout(&original).unwrap();
    let ids = ["VR1", "NET", "GND", "CS"];
    let selected = || ids.map(String::from).to_vec();
    let rotate = || Operation::RotateGroup { ids: selected() };
    let mirror = |axis| Operation::MirrorGroup {
        ids: selected(),
        axis,
    };
    let step = |document: &Document, op| {
        let rev = document.revision();
        let result = apply(document, &rev, &[op]).unwrap();
        assert_eq!(result.receipt.modified, ["CS", "GND", "NET", "VR1"]);
        assert!(result.receipt.nets.is_empty());
        assert!(!result.document.0.layout.contains_key("REF"));
        assert_eq!(
            result.document.inspect().pin_nets,
            original.inspect().pin_nets
        );
        assert_eq!(
            result.document.inspect().resolved_pin_nets,
            original.inspect().resolved_pin_nets
        );
        let reopened = Document::from_bytes(&result.document.to_bytes()).unwrap();
        assert_eq!(reopened, result.document);
        let undone = undo(&reopened, &result.receipt.after_revision, &rev, document).unwrap();
        assert_eq!(undone.document.to_bytes(), document.to_bytes());
        reopened
    };
    use MirrorAxis::{Horizontal, Vertical};
    let rotated = step(&original, rotate());
    let flipped_h = step(&original, mirror(Horizontal));
    let flipped_v = step(&original, mirror(Vertical));
    type GridTransform = fn([i64; 2]) -> [i64; 2];
    // Bounds [-5, -1] through [4, 5] give a center of [-1, 2].
    let transforms: [(&Document, GridTransform); 3] = [
        (&rotated, |[x, y]| [1 - y, x + 3]),
        (&flipped_h, |[x, y]| [-2 - x, y]),
        (&flipped_v, |[x, y]| [x, 4 - y]),
    ];
    for (document, transform) in transforms {
        let layout = crate::layout::layout(document).unwrap();
        let pitch = crate::layout::GRID_PITCH;
        for (before, after) in original_layout.symbols.iter().zip(&layout.symbols) {
            let expected = if ids.contains(&before.id) {
                transform(before.center.map(|c| c / pitch)).map(|c| c * pitch)
            } else {
                before.center
            };
            assert_eq!(after.center, expected, "{}", before.id);
        }
        let pins = document.inspect().pin_positions;
        for (pin, before) in original.inspect().pin_positions {
            let expected = if ids.contains(&pin.split_once('.').unwrap().0) {
                transform(before)
            } else {
                before
            };
            assert_eq!(pins[&pin], expected, "{pin}");
        }
    }
    let half_turn = step(&rotated, rotate());
    let full_turn = step(&step(&half_turn, rotate()), rotate());
    let mixed = step(
        &step(
            &step(&step(&original, rotate()), mirror(Horizontal)),
            rotate(),
        ),
        mirror(Horizontal),
    );
    for (actual, expected) in [
        (step(&flipped_h, mirror(Vertical)), &half_turn),
        (step(&flipped_h, mirror(Horizontal)), &original),
        (step(&flipped_v, mirror(Vertical)), &original),
        (full_turn, &original),
        (mixed, &original),
    ] {
        let actual_layout = crate::layout::layout(&actual).unwrap();
        let expected_layout = crate::layout::layout(expected).unwrap();
        for (before, after) in expected_layout.symbols.iter().zip(&actual_layout.symbols) {
            assert_eq!(before.id, after.id);
            assert_eq!(before.center, after.center, "{}", before.id);
            let pose = |document: &Document| {
                let position = document
                    .0
                    .layout
                    .get(before.id)
                    .copied()
                    .unwrap_or_default();
                [[1, 0], [0, 1]].map(|axis| position.orient(axis))
            };
            assert_eq!(pose(expected), pose(&actual), "{}", before.id);
        }
        assert_eq!(
            expected.inspect().pin_positions,
            actual.inspect().pin_positions
        );
    }
}

#[test]
fn group_transforms_match_single_part_edits_and_reject_unknown_parts_atomically() {
    let original = Document::from_bytes(BUCK).unwrap();
    let rev = original.revision();
    let id = || "Q1".to_owned();
    let rotate = |ids| Operation::RotateGroup { ids };
    let mirror = |ids, axis| Operation::MirrorGroup { ids, axis };
    for (single, group) in [
        (Operation::Rotate { id: id() }, rotate(vec![id(), id()])),
        (
            Operation::Mirror {
                id: id(),
                axis: MirrorAxis::Horizontal,
            },
            mirror(vec![id()], MirrorAxis::Horizontal),
        ),
        (
            Operation::Mirror {
                id: id(),
                axis: MirrorAxis::Vertical,
            },
            mirror(vec![id()], MirrorAxis::Vertical),
        ),
    ] {
        let edit = |op| apply(&original, &rev, &[op]).unwrap().document.to_bytes();
        assert_eq!(edit(group), edit(single));
    }
    let unknown = || vec![id(), "MISSING".to_owned()];
    for op in [rotate(unknown()), mirror(unknown(), MirrorAxis::Horizontal)] {
        let error = apply(&original, &rev, &[op]).unwrap_err();
        assert_eq!(error.code, "operationFailed");
        assert_eq!(error.operation, Some(1));
        assert_eq!(error.target_id.as_deref(), Some("MISSING"));
        assert_eq!(original.revision(), rev);
    }
}

#[test]
fn canonical_orientation_elides_zero_and_folds_double_reflection() {
    let mut input: Value = serde_json::from_slice(BENT_BUCK).unwrap();
    input["layout"]["Q1"]
        .as_object_mut()
        .unwrap()
        .remove("rotation");
    let original = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let revision = original.revision();
    let rotate = || Operation::Rotate { id: "Q1".into() };
    let ops = [rotate(), rotate(), rotate(), rotate()];
    let cycled = apply(&original, &revision, &ops).unwrap();
    assert_eq!(cycled.document.to_bytes(), original.to_bytes());
    assert_eq!(cycled.receipt.after_revision, revision);
    assert!(cycled.receipt.modified.is_empty());

    input["layout"]["Q1"]["rotation"] = json!(0);
    let explicit_zero = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    assert_eq!(explicit_zero.to_bytes(), original.to_bytes());

    for turns in 0..4 {
        input["layout"]["Q1"]["rotation"] = json!(turns * 90);
        input["layout"]["Q1"]["mirror"] = json!("both");
        let mirrored = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let equivalent = apply(&original, &revision, &ops[..(turns + 2) % 4]).unwrap();
        assert_eq!(mirrored.revision(), equivalent.receipt.after_revision);
        assert_eq!(mirrored.to_bytes(), equivalent.document.to_bytes());
    }
}

fn normalize_numbers(value: &mut Value) {
    match value {
        Value::Object(fields) => fields.values_mut().for_each(normalize_numbers),
        Value::Array(items) => items.iter_mut().for_each(normalize_numbers),
        Value::Number(number) => *value = number.as_f64().unwrap().into(),
        _ => {}
    }
}

#[test]
fn rejects_pfc_and_structural_errors_without_silent_data_loss() {
    let error = Document::from_bytes(PFC).unwrap_err();
    assert_eq!(error.code, "invalidCircuit");
    assert!(error.message.contains("unsupported circuit version: 1"));

    let rc = std::str::from_utf8(RC).unwrap();
    for version in [0, 12, 13, 14, 15, 16, 38] {
        let bytes = rc.replacen(r#""version": 37"#, &format!(r#""version": {version}"#), 1);
        let error = Document::from_bytes(bytes.as_bytes()).unwrap_err();
        assert_eq!(error.code, "invalidCircuit");
        assert_eq!(error.target_id.as_deref(), Some("version"));
        assert_eq!(
            error.message,
            format!("unsupported circuit version: {version} (supported: v17–v37)")
        );
    }
    for (old, new, id, reason) in [
        (r#""dc""#, r#""sink""#, Some("V1"), "unsupported part type"),
        (
            r#""voltage_V""#,
            r#""voltage""#,
            Some("V1"),
            "unknown parameter",
        ),
        (
            r#""R1.p""#,
            r#""R1.bad""#,
            Some("R1.bad"),
            "unknown terminal",
        ),
        (
            r#""R1.p""#,
            r#""V1.p""#,
            Some("V1.p"),
            "multiply connected terminal",
        ),
        (
            r#""voltage_V": 5"#,
            r#""voltage_V": 4, "voltage_V": 5"#,
            None,
            "duplicate key",
        ),
    ] {
        let bytes = rc.replacen(old, new, 1);
        let error = Document::from_bytes(bytes.as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), id);
        assert!(error.message.contains(reason), "{error}");
    }
}

#[test]
fn new_parts_take_short_designators_and_skip_used_numbers() {
    let rc = Document::from_bytes(RC).unwrap();
    let add = |kind: &str| Operation::Add {
        definition: None,
        clock_inputs: BTreeMap::new(),
        inputs: None,
        kind: kind.into(),
        grid: None,
    };
    let kinds = [
        "resistor",
        "dc",
        "sine",
        "inductor",
        "capacitor",
        "diode",
        "nmos",
        "timedSwitch",
        "pwm",
        "voltmeter",
        "ammeter",
        "ground",
    ];
    let result = apply(&rc, &rc.revision(), &kinds.map(add)).unwrap();
    // RC already has V1, R1, C1, GND and VC; those IDs stay and numbers are skipped.
    assert_eq!(
        result.receipt.created,
        [
            "AM1", "C2", "D1", "GND1", "L1", "PWM1", "Q1", "R2", "SW1", "V2", "V3", "VM1"
        ]
    );
    assert_eq!(
        result.document.0.parts["SW1"].parameters,
        BTreeMap::from([
            ("initiallyClosed".into(), 0.0.into()),
            ("switchTime_s".into(), 0.001.into()),
        ])
    );
    for id in ["V1", "R1", "C1", "GND", "VC"] {
        assert_eq!(result.document.0.parts[id], rc.0.parts[id]);
    }
    let inserted = apply(
        &rc,
        &rc.revision(),
        &[Operation::InsertInBranch {
            kind: "ammeter".into(),
            terminals: ["R1.n".into(), "C1.p".into()],
            from: [160, 32],
            to: [256, 32],
        }],
    )
    .unwrap();
    assert_eq!(inserted.receipt.created, ["AM1"]);
    // Numbers skip IDs a rename took, in any case.
    for (new_id, created) in [("VM2", "VM1"), ("vm1", "VM2")] {
        let ops = [rename("VC", new_id), add("voltmeter")];
        let renamed = apply(&rc, &rc.revision(), &ops).unwrap();
        assert_eq!(renamed.receipt.created, [created]);
    }
}

#[test]
fn builds_archived_buck_topology_using_only_apply() {
    let buck = Document::from_bytes(BUCK).unwrap();
    let mut names = BTreeMap::new();
    let mut ops = Vec::new();
    for (old_id, part) in &buck.0.parts {
        let pos = buck.0.layout[old_id];
        let new_id = format!("{}1", part.kind.definition().unwrap().id_prefix);
        names.insert(old_id.as_str(), new_id.clone());
        ops.push(Operation::Add {
            definition: None,
            clock_inputs: BTreeMap::new(),
            inputs: None,
            kind: part.kind.to_string(),
            grid: Some([pos.x, pos.y]),
        });
        for _ in 0..pos.rotation.unwrap_or_default() / 90 {
            ops.push(Operation::Rotate { id: new_id.clone() });
        }
        if part.record.output {
            ops.push(Operation::SetRecording {
                id: new_id.clone(),
                quantity: RecordQuantity::Output,
                enabled: true,
            });
        }
        for (key, value) in &part.parameters {
            ops.push(Operation::SetParameter {
                id: new_id.clone(),
                key: key.clone(),
                value: value.clone(),
            });
        }
    }
    let mut expected_nets = Vec::new();
    for pins in buck.0.nets.values() {
        let mut mapped: Vec<_> = pins
            .iter()
            .map(|pin| {
                let (id, name) = pin.split_once('.').unwrap();
                format!("{}.{name}", names[id])
            })
            .collect();
        for pin in &mapped[1..] {
            ops.push(Operation::Connect {
                a: mapped[0].clone(),
                b: pin.clone(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            });
        }
        mapped.sort();
        expected_nets.push(mapped);
    }
    expected_nets.sort();
    let empty = Document::new();
    let result = apply(&empty, &empty.revision(), &ops).unwrap();
    let mut actual: Vec<_> = result.document.0.nets.values().cloned().collect();
    actual.iter_mut().for_each(|pins| pins.sort());
    actual.sort();
    assert_eq!(actual, expected_nets);
    assert_eq!(result.receipt.created.len(), buck.0.parts.len());
    assert!(result.document.inspect().missing_pins.is_empty());
    for (old_id, new_id) in names {
        assert_eq!(result.document.0.parts[&new_id], buck.0.parts[old_id]);
        assert_eq!(result.document.0.layout[&new_id], buck.0.layout[old_id]);
    }
}

#[test]
fn checks_units_on_single_parameter_literals_in_edits_and_file_reads() {
    let document = Document::from_bytes(RC).unwrap();
    let revision = document.revision();
    for (id, key, input, unit, expected) in [
        ("R1", "resistance_ohm", "5V", "V", "ohm"),
        ("C1", "capacitance_F", " + 47kHz ", "Hz", "F"),
        ("C1", "initialVoltage_V", "-47uF", "F", "V"),
    ] {
        let ops = [Operation::SetParameter {
            id: id.into(),
            key: key.into(),
            value: json!(input),
        }];
        let rejected = apply(&document, &revision, &ops).unwrap_err();
        assert_eq!(rejected.reason, Some("domain"));
        assert_eq!(rejected.target_id.as_deref(), Some(id));
        assert_eq!(rejected.operation, Some(1));
        assert_eq!(
            rejected.message,
            format!("{key} expects {expected}, but '{input}' uses {unit}")
        );
        assert_eq!(document.revision(), revision);

        let mut file: Value = serde_json::from_slice(RC).unwrap();
        file["parts"][id]["parameters"][key] = json!(input);
        let read = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap_err();
        assert_eq!(read.message, rejected.message);
        assert_eq!(read.path, rejected.path);
    }

    let mut file: Value = serde_json::from_slice(RC).unwrap();
    file["variables"] = json!({"C_out": "47kHz"});
    for (input, expected) in [
        ("47uF", 47e-6),
        ("47u", 47e-6),
        ("0.047mF", 47e-6),
        ("2*47kHz", 94e3),
        ("(47kHz)", 47e3),
        ("C_out", 47e3),
    ] {
        file["parts"]["C1"]["parameters"]["capacitance_F"] = json!(input);
        let read = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(
            read.numeric().0.parts["C1"].parameters["capacitance_F"],
            expected
        );
    }

    file["variables"]["Hz"] = json!(1);
    file["parts"]["C1"]["parameters"]["capacitance_F"] = json!("47kHz");
    let ambiguous = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap_err();
    assert_eq!(ambiguous.reason, Some("syntax"));
    assert!(ambiguous.message.contains("Ambiguous unit"));
}

#[test]
fn batch_is_atomic_and_receipt_tracks_net_merges_deletes_and_undo() {
    let document = Document::from_bytes(BENT_BUCK).unwrap();
    let revision = document.revision();
    let mut ops = vec![
        Operation::Connect {
            a: "V1.p".into(),
            b: "Q1.s".into(),
            via_grid: None,
            attach_a: None,
            attach_b: None,
        },
        Operation::Disconnect { pin: "Q1.s".into() },
        Operation::Move {
            id: "PWM".into(),
            grid: [6, 4],
        },
        Operation::Delete { id: "Q1".into() },
        Operation::Connect {
            a: "L1.p".into(),
            b: "Q1.bad".into(),
            via_grid: None,
            attach_a: None,
            attach_b: None,
        },
    ];
    let error = apply(&document, &revision, &ops).unwrap_err();
    assert_eq!(error.code, "operationFailed");
    assert_eq!(error.operation, Some(5));
    assert_eq!(error.target_id.as_deref(), Some("Q1.bad"));
    assert_eq!(document, Document::from_bytes(BENT_BUCK).unwrap());
    assert_eq!(
        apply(&document, "old", &[]).unwrap_err().code,
        "revisionConflict"
    );

    ops.pop();
    let edited = apply(&document, &revision, &ops).unwrap();
    assert_eq!(edited.receipt.before_revision, revision);
    assert_eq!(edited.receipt.modified, ["PWM"]);
    assert_eq!(edited.receipt.deleted, ["Q1"]);
    assert_eq!(
        json!(edited.receipt.nets["input"]),
        json!({
            "before": ["V1.p", "Q1.d"], "after": ["V1.p", "D1.k", "L1.p"]
        })
    );
    assert_eq!(
        json!(edited.receipt.nets["sw"]),
        json!({
            "before": ["Q1.s", "D1.k", "L1.p"], "after": null
        })
    );
    assert_eq!(
        json!(edited.receipt.nets["gate"]),
        json!({
            "before": ["PWM.out", "Q1.g"], "after": ["PWM.out"]
        })
    );
    assert!(!edited.document.0.layout.contains_key("Q1"));
    let mut remaining = document.0.bends.clone().unwrap();
    assert!(remaining.remove("Q1.d").is_some());
    assert_eq!(edited.document.0.bends, Some(remaining));

    let disconnected = apply(
        &edited.document,
        &edited.receipt.after_revision,
        &[Operation::Disconnect {
            pin: "PWM.out".into(),
        }],
    )
    .unwrap();
    assert_eq!(disconnected.document.inspect().missing_pins, ["PWM.out"]);
    assert!(Document::from_bytes(&disconnected.document.to_bytes()).is_ok());
    assert_eq!(
        json!(disconnected.receipt.nets["gate"]),
        json!({
            "before": ["PWM.out"], "after": null
        })
    );

    assert_eq!(
        undo(&edited.document, &revision, &revision, &document)
            .unwrap_err()
            .code,
        "revisionConflict"
    );
    let undone = undo(
        &edited.document,
        &edited.receipt.after_revision,
        &revision,
        &document,
    )
    .unwrap();
    assert_eq!(undone.document.to_bytes(), document.to_bytes());
    assert_eq!(undone.receipt.created, ["Q1"]);
    assert_eq!(undone.receipt.after_revision, revision);
    assert_eq!(
        undone.receipt.nets["input"].after,
        edited.receipt.nets["input"].before
    );

    let setting = |key: &str, value: Value| Operation::SetSimulation {
        key: key.into(),
        value,
    };
    let timed = apply(
        &document,
        &revision,
        &[
            setting("stopTime_s", json!(10.0)),
            setting("outputStep_s", json!(1e-3)),
            setting("outputStart_s", json!(8.0)),
        ],
    )
    .unwrap();
    let saved = Document::from_bytes(&timed.document.to_bytes()).unwrap();
    assert_eq!(
        json!(saved)["simulation"],
        json!({ "timeStep_s": 1e-7, "stopTime_s": 10.0, "outputStep_s": 1e-3, "outputStart_s": 8.0 })
    );
    // null removes the optional settings and nothing else.
    let cleared = apply(
        &timed.document,
        &timed.document.revision(),
        &[
            setting("outputStep_s", Value::Null),
            setting("outputStart_s", Value::Null),
        ],
    )
    .unwrap();
    assert_eq!(
        json!(Document::from_bytes(&cleared.document.to_bytes()).unwrap())["simulation"],
        json!({ "timeStep_s": 1e-7, "stopTime_s": 10.0 })
    );
    for (ops, target) in [
        (vec![setting("timeStep_s", json!(0.0))], "timeStep_s"),
        (vec![setting("timeStep_s", Value::Null)], "timeStep_s"),
        (vec![setting("stopTime_s", Value::Null)], "stopTime_s"),
        (vec![setting("outputStep_s", json!(1.5e-7))], "outputStep_s"),
        (
            vec![setting("outputStart_s", json!(-1e-4))],
            "outputStart_s",
        ),
        (
            vec![setting("outputStart_s", json!(document.stop_time_s()))],
            "outputStart_s",
        ),
        (
            vec![setting(
                "outputStart_s",
                json!(document.stop_time_s() * 2.0),
            )],
            "outputStart_s",
        ),
        (vec![setting("model", json!(1.0))], "simulation"),
        (
            vec![setting("integrationMethod", json!("trapezoidal"))],
            "simulation",
        ),
    ] {
        let error = apply(&document, &revision, &ops).unwrap_err();
        assert_eq!(error.code, "operationFailed");
        assert_eq!(error.target_id.as_deref(), Some(target));
    }
}

struct SaveTestDirectory(std::path::PathBuf);

#[test]
fn label_text_changes_connections_while_part_rename_preserves_them() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let original = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<Operation>>(json!([
        {"op":"add","type":"label","grid":[2,-1]},
        {"op":"add","type":"label","grid":[5,7]},
        {"op":"connect","a":"LABEL1.p","b":"V1.p"},
        {"op":"connect","a":"LABEL2.p","b":"V1.n"}
    ]))
    .unwrap();
    let before = apply(&original, &original.revision(), &ops)
        .unwrap()
        .document;
    assert_eq!(before.inspect().label_warnings.len(), 2);
    assert_eq!(
        crate::layout::layout(&before).unwrap().label_counts,
        BTreeMap::from([("LABEL1", 1), ("LABEL2", 1)])
    );
    let set_text = Operation::SetParameter {
        id: "LABEL2".into(),
        key: "text".into(),
        value: " label1 ".into(),
    };
    let joined = apply(&before, &before.revision(), &[set_text]).unwrap();
    assert_eq!(joined.receipt.shorted_sources, ["V1"]);
    assert!(joined.receipt.nets.is_empty());
    assert!(joined.document.inspect().label_warnings.is_empty());
    assert_eq!(
        crate::layout::layout(&joined.document)
            .unwrap()
            .label_counts,
        BTreeMap::from([("LABEL1", 2), ("LABEL2", 2)])
    );
    let rename = Operation::Rename {
        id: "LABEL2".into(),
        new_id: "ReturnFlag".into(),
    };
    let renamed = apply(&joined.document, &joined.document.revision(), &[rename]).unwrap();
    assert!(renamed.receipt.shorted_sources.is_empty());
    assert_eq!(
        renamed.document.0.nets["ground"].last().unwrap(),
        "ReturnFlag.p"
    );
    assert_eq!(
        renamed.document.0.parts["ReturnFlag"].parameters["text"],
        " label1 "
    );

    let folder = SaveTestDirectory::new("net-label");
    let path = folder.0.join("labels.litzsim");
    save(&path, &renamed.document, SaveMode::New).unwrap();
    let opened = open(&path).unwrap();
    assert_eq!(opened.document.to_bytes(), renamed.document.to_bytes());
    let restored = undo(
        &joined.document,
        &joined.document.revision(),
        &before.revision(),
        &before,
    )
    .unwrap();
    assert_eq!(restored.document.to_bytes(), before.to_bytes());
}

#[test]
fn renames_a_normalized_label_group_in_one_undoable_edit() {
    let original = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<Operation>>(json!([
        {"op":"add","type":"label","grid":[2,-1]},
        {"op":"add","type":"label","grid":[5,7]},
        {"op":"add","type":"label","grid":[8,7]},
        {"op":"add","type":"label","grid":[8,10]},
        {"op":"setParameter","id":"LABEL1","key":"text","value":" Üst "},
        {"op":"setParameter","id":"LABEL2","key":"text","value":"üst"},
        {"op":"setParameter","id":"LABEL3","key":"text","value":"ÜST"},
        {"op":"setParameter","id":"LABEL4","key":"text","value":"Return"},
        {"op":"connect","a":"LABEL1.p","b":"V1.p"},
        {"op":"connect","a":"LABEL4.p","b":"V1.n"}
    ]))
    .unwrap();
    let before = apply(&original, &original.revision(), &ops)
        .unwrap()
        .document;
    assert!(!before.label_rename_merges("LABEL1", "üst").unwrap());
    assert!(!before.label_rename_merges("LABEL1", "New").unwrap());
    assert!(before.label_rename_merges("LABEL1", " rETURN ").unwrap());

    let rename = |text: &str| Operation::RenameLabelGroup {
        id: "LABEL1".into(),
        text: text.into(),
    };
    let restyled = apply(&before, &before.revision(), &[rename(" Üst ")]).unwrap();
    assert_eq!(restyled.receipt.modified, ["LABEL2", "LABEL3"]);
    let unchanged = apply(
        &restyled.document,
        &restyled.receipt.after_revision,
        &[rename(" Üst ")],
    )
    .unwrap();
    assert_eq!(
        unchanged.receipt.before_revision,
        unchanged.receipt.after_revision
    );
    assert!(unchanged.receipt.modified.is_empty());
    assert_eq!(unchanged.document.to_bytes(), restyled.document.to_bytes());
    let merged = apply(&before, &before.revision(), &[rename(" rETURN ")]).unwrap();
    assert_eq!(merged.receipt.modified, ["LABEL1", "LABEL2", "LABEL3"]);
    assert_eq!(merged.receipt.shorted_sources, ["V1"]);
    assert_eq!(
        merged.document.0.parts["LABEL4"].parameters["text"],
        "Return"
    );
    let layout = crate::layout::layout(&merged.document).unwrap();
    assert_eq!(
        layout.label_counts,
        BTreeMap::from([("LABEL1", 4), ("LABEL2", 4), ("LABEL3", 4), ("LABEL4", 4),])
    );
    let restored = undo(
        &merged.document,
        &merged.receipt.after_revision,
        &merged.receipt.before_revision,
        &before,
    )
    .unwrap();
    assert_eq!(restored.document.to_bytes(), before.to_bytes());
    let error = apply(&before, &before.revision(), &[rename(" ")]).unwrap_err();
    assert!(error.message.contains("nonempty single line"));
}

#[test]
fn refuses_label_group_merges_that_violate_connection_rules() {
    let original = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<Operation>>(json!([
        {"op":"add","type":"step","grid":[0,0]},
        {"op":"add","type":"step","grid":[0,3]},
        {"op":"add","type":"label","grid":[3,0]},
        {"op":"add","type":"label","grid":[3,3]},
        {"op":"add","type":"label","grid":[3,6]},
        {"op":"add","type":"label","grid":[3,9]},
        {"op":"setParameter","id":"LABEL4","key":"text","value":"label1"},
        {"op":"connect","a":"LABEL1.p","b":"STEP1.out"},
        {"op":"connect","a":"LABEL2.p","b":"STEP2.out"},
        {"op":"connect","a":"LABEL3.p","b":"V1.p"}
    ]))
    .unwrap();
    let before = apply(&original, &original.revision(), &ops)
        .unwrap()
        .document;
    for (text, diagnostic) in [
        ("LABEL2", "multiple outputs"),
        ("LABEL3", "signal and electrical terminals"),
    ] {
        assert!(before.label_rename_merges("LABEL1", text).unwrap());
        let error = apply(
            &before,
            &before.revision(),
            &[Operation::RenameLabelGroup {
                id: "LABEL1".into(),
                text: text.into(),
            }],
        )
        .unwrap_err();
        assert_eq!(error.operation, Some(1));
        assert!(error.message.contains(diagnostic), "{}", error.message);
        assert!(error.message.contains("net labels"));
    }
}

#[test]
fn copies_one_part_with_its_pose_parameters_and_recording() {
    let rc = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<Operation>>(json!([
        {"op":"rotate","id":"R1"},
        {"op":"mirror","id":"R1","axis":"horizontal"},
        {"op":"setParameter","id":"R1","key":"resistance_ohm","value":47},
        {"op":"setRecording","id":"R1","quantity":"current","enabled":true}
    ]))
    .unwrap();
    let before = apply(&rc, &rc.revision(), &ops).unwrap().document;
    let copied = copy(&before, &["R1".into()]).unwrap();
    let fragment = Fragment::from_text(&copied.to_text()).unwrap();
    let result = apply(
        &before,
        &before.revision(),
        &[Operation::Paste {
            fragment,
            grid: None,
            clocks: BTreeMap::new(),
            document_id: None,
        }],
    )
    .unwrap();
    let after = result.document;
    assert_eq!(result.receipt.created, ["R2"]);
    assert_eq!(after.0.parts["R2"], before.0.parts["R1"]);
    assert_eq!(
        after.0.layout["R2"],
        Placement {
            x: 6,
            y: 3,
            ..before.0.layout["R1"]
        }
    );
    assert_eq!(after.0.nets, before.0.nets);
    assert_eq!(after.inspect().pin_nets["R2.p"], None);
    assert_eq!(after.inspect().pin_nets["R2.n"], None);
}

#[test]
fn pastes_only_internal_wiring_and_keeps_label_links_through_save_and_undo() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let rc = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<Operation>>(json!([
        {"op":"add","type":"label","grid":[-2,-1]},
        {"op":"setParameter","id":"LABEL1","key":"text","value":" Out "},
        {"op":"connect","a":"LABEL1.p","b":"R1.n"},
        {"op":"setShowValue","id":"C1","show":false}
    ]))
    .unwrap();
    let before = apply(&rc, &rc.revision(), &ops).unwrap().document;
    let fragment = copy(&before, &["R1".into(), "C1".into(), "LABEL1".into()]).unwrap();
    let edited = apply(
        &before,
        &before.revision(),
        &[Operation::Paste {
            fragment: fragment.clone(),
            grid: Some([4, 1]),
            clocks: BTreeMap::new(),
            document_id: None,
        }],
    )
    .unwrap();
    assert_eq!(edited.receipt.created, ["C2", "LABEL2", "R2"]);
    let after = &edited.document;
    assert_eq!(
        [after.0.layout["LABEL2"].x, after.0.layout["LABEL2"].y],
        [4, 1]
    ); // Overlaps R1.
    assert_eq!([after.0.layout["C2"].x, after.0.layout["C2"].y], [14, 4]);
    assert_eq!(after.0.parts["LABEL2"].parameters["text"], " Out ");
    assert_eq!(after.0.parts["C2"].show_value, Some(false));
    assert_eq!(after.0.parts["R2"].show_value, None);
    let pins = after.inspect().pin_nets;
    assert_eq!(pins["R2.n"], pins["C2.p"]);
    assert_eq!(pins["R2.n"], pins["LABEL2.p"]);
    assert_ne!(pins["R2.n"], pins["VC.p"]);
    assert_eq!(pins["C2.n"], None);
    assert_eq!(pins["R2.p"], None);
    let connections = after.0.connections();
    assert_eq!(connections.net_of("R2.n"), connections.net_of("VC.p"));

    let folder = SaveTestDirectory::new("paste");
    let path = folder.0.join("pasted.litzsim");
    save(&path, after, SaveMode::New).unwrap();
    let reopened = open(&path).unwrap().document;
    assert_eq!(&reopened, after);
    let restored = undo(
        &reopened,
        &edited.receipt.after_revision,
        &edited.receipt.before_revision,
        &before,
    )
    .unwrap();
    assert_eq!(restored.document, before);

    let other = Document::new();
    let pasted = apply(
        &other,
        &other.revision(),
        &[Operation::Paste {
            fragment,
            grid: None,
            clocks: BTreeMap::new(),
            document_id: None,
        }],
    )
    .unwrap();
    assert_eq!(pasted.document.0.parts.len(), 3);
    assert_eq!(pasted.document.0.parts["C1"].show_value, Some(false));
    assert_eq!(pasted.document.0.nets["net1"], ["R1.n", "C1.p", "LABEL1.p"]);
}

#[test]
fn paste_remaps_selected_pwm_references_and_rejects_missing_or_external_pins() {
    let empty = Document::new();
    let ops = serde_json::from_value::<Vec<Operation>>(json!([
        {"op":"add","type":"pwm"},
        {"op":"add","type":"pwm"},
        {"op":"add","type":"sampler"},
        {"op":"setParameter","id":"ZOH1","key":"soc","value":{"mode":"onCenter","pwm":"PWM1"}}
    ]))
    .unwrap();
    let before = apply(&empty, &empty.revision(), &ops).unwrap().document;
    let fragment = copy(&before, &["ZOH1".into(), "PWM1".into()]).unwrap();
    let pasted = apply(
        &before,
        &before.revision(),
        &[Operation::Paste {
            fragment,
            grid: None,
            clocks: BTreeMap::new(),
            document_id: None,
        }],
    )
    .unwrap();
    assert_eq!(
        pasted.document.0.parts["ZOH2"].parameters["soc"]["pwm"],
        "PWM3"
    );

    let without_pwm = copy(&before, &["ZOH1".into(), "PWM2".into()]).unwrap();
    let error = apply(
        &empty,
        &empty.revision(),
        &[Operation::Paste {
            fragment: without_pwm,
            grid: None,
            clocks: BTreeMap::new(),
            document_id: None,
        }],
    )
    .unwrap_err();
    assert_eq!(error.code, "operationFailed");
    assert_eq!(error.operation, Some(1));
    assert_eq!(error.target_id.as_deref(), Some("ZOH1"));

    let rc = Document::from_bytes(RC).unwrap();
    let mut external: Value =
        serde_json::from_str(&copy(&rc, &["R1".into()]).unwrap().to_text()).unwrap();
    external["nets"] = json!([["R1.p", "V1.p"]]);
    let fragment = Fragment::from_text(&external.to_string()).unwrap();
    let error = apply(
        &rc,
        &rc.revision(),
        &[Operation::Paste {
            fragment,
            grid: None,
            clocks: BTreeMap::new(),
            document_id: None,
        }],
    )
    .unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("V1.p"));
}

impl SaveTestDirectory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("litzsim-core-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for SaveTestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn added_voltage_probe_round_trips_with_its_ground_reference() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let original = Document::from_bytes(BUCK).unwrap();
    let edited = apply(
        &original,
        &original.revision(),
        &[
            Operation::Add {
                definition: None,
                clock_inputs: BTreeMap::new(),
                inputs: None,
                kind: "voltageProbe".into(),
                grid: Some([11, 2]),
            },
            Operation::Connect {
                a: "VP1.p".into(),
                b: "Q1.s".into(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            },
        ],
    )
    .unwrap();
    assert_eq!(edited.receipt.created, ["VP1"]);
    let folder = SaveTestDirectory::new("probe");
    let path = folder.0.join("probe.litzsim");
    save(&path, &edited.document, SaveMode::New).unwrap();
    let opened = open(&path).unwrap();
    assert_eq!(opened.document, edited.document);
    assert_eq!(opened.revision, edited.receipt.after_revision);
    let inspection = opened.document.inspect();
    assert_eq!(inspection.pin_nets["VP1.p"], Some("sw"));
    assert_eq!(
        json!(inspection.measurements["VP1"]),
        json!({"quantity": "voltage", "unit": "V", "fromPin": "p", "toPin": null, "partPath": "VP1"})
    );
}

#[test]
fn signal_probe_round_trips_and_follows_the_renamed_channel() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let original = Document::from_bytes(include_bytes!(
        "../../../../examples/control-signals.litzsim"
    ))
    .unwrap();
    let revision = original.revision();
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "add", "type": "voltageProbe", "grid": [2, 9]},
        {"op": "connect", "a": "VP1.p", "b": "RAMP1.out"},
        {"op": "rename", "id": "VP1", "newId": "Command"}
    ]))
    .unwrap();
    let edited = apply(&original, &revision, &ops).unwrap();
    let folder = SaveTestDirectory::new("signal-probe");
    let path = folder.0.join("signal-probe.litzsim");
    save(&path, &edited.document, SaveMode::New).unwrap();
    let opened = open(&path).unwrap();
    assert_eq!(opened.document.to_bytes(), edited.document.to_bytes());
    let inspection = opened.document.inspect();
    assert_eq!(inspection.pin_nets["Command.p"], Some("ramp"));
    assert_eq!(
        json!(inspection.measurements["Command"]),
        json!({"quantity": "output", "unit": "1", "fromPin": "p", "toPin": null, "partPath": "Command"})
    );
    crate::solver::validate_probe_reference(&opened.document).unwrap();
    let wave = crate::solver::simulate(&opened.document, || false).unwrap();
    assert!(
        wave.channels()
            .iter()
            .any(|channel| channel.name == "Command")
    );
    assert!(
        !wave
            .channels()
            .iter()
            .any(|channel| channel.name.starts_with("VP1"))
    );
    let conflict = apply(
        &opened.document,
        &opened.revision,
        &[rename("Command", "RAMP1_out")],
    )
    .unwrap();
    let error = crate::solver::simulate(&conflict.document, || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("RAMP1_out"));
    assert!(
        error
            .message
            .contains("conflicts with an existing waveform channel")
    );

    let restored = undo(&opened.document, &opened.revision, &revision, &original).unwrap();
    assert_eq!(restored.document.to_bytes(), original.to_bytes());
}

#[test]
fn feedback_parts_round_trip_through_save_layout_and_undo() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let original = Document::from_bytes(BENT_BUCK).unwrap();
    let revision = original.revision();
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "add", "type": "integrator", "grid": [-2, 0]},
        {"op": "add", "type": "pi", "grid": [1, 0]},
        {"op": "add", "type": "dutyPwm", "grid": [4, 0]},
        {"op": "delete", "id": "PWM"},
        {"op": "connect", "a": "PWM1.out", "b": "Q1.g"},
        {"op": "connect", "a": "PI1.out", "b": "PWM1.duty"},
        {"op": "connect", "a": "INT1.out", "b": "PI1.in"},
        {"op": "add", "type": "constant"},
        {"op": "connect", "a": "CONST1.out", "b": "INT1.in"},
        {"op": "setParameter", "id": "INT1", "key": "min", "value": -1},
        {"op": "setParameter", "id": "INT1", "key": "max", "value": 1},
        {"op": "setParameter", "id": "INT1", "key": "limitMode", "value": "wrap"},
        {"op": "setParameter", "id": "INT1", "key": "initialValue", "value": 0.25},
        {"op": "setParameter", "id": "PI1", "key": "ki", "value": 125},
        {"op": "setRecording", "id": "PI1", "quantity": "output", "enabled": true},
        {"op": "setParameter", "id": "INT1", "key": "sampleClock", "value": {"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 0}}
    ]))
    .unwrap();
    let edited = apply(&original, &revision, &ops).unwrap();
    assert!(edited.document.inspect().missing_pins.is_empty());
    let folder = SaveTestDirectory::new("feedback-parts");
    let path = folder.0.join("feedback.litzsim");
    save(&path, &edited.document, SaveMode::New).unwrap();
    let opened = open(&path).unwrap();
    assert_eq!(opened.document, edited.document);
    assert_eq!(opened.revision, edited.receipt.after_revision);
    assert_eq!(
        json!(crate::layout::layout(&opened.document).unwrap()),
        json!(crate::layout::layout(&edited.document).unwrap()),
    );
    let restored = undo(&opened.document, &opened.revision, &revision, &original).unwrap();
    assert_eq!(restored.document.to_bytes(), original.to_bytes());
}

#[test]
fn comparator_gate_round_trips_as_v5_through_edit_save_and_reopen() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let original = Document::from_bytes(BENT_BUCK).unwrap();
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "delete", "id": "PWM"},
        {"op": "add", "type": "carrier", "grid": [-9, 1]},
        {"op": "add", "type": "constant", "grid": [-9, -3]},
        {"op": "add", "type": "comparator", "grid": [4, 2]},
        {"op": "setParameter", "id": "CONST1", "key": "value", "value": 0.5},
        {"op": "setParameter", "id": "CAR1", "key": "frequency_Hz", "value": 10000},
        {"op": "setParameter", "id": "CAR1", "key": "waveform", "value": 1},
        {"op": "connect", "a": "CAR1.out", "b": "CMP1.minus"},
        {"op": "connect", "a": "CONST1.out", "b": "CMP1.plus"},
        {"op": "connect", "a": "CMP1.out", "b": "Q1.g"},
        {"op": "setRecording", "id": "CMP1", "quantity": "output", "enabled": true}
    ]))
    .unwrap();
    let edited = apply(&original, &original.revision(), &ops)
        .unwrap()
        .document;
    let folder = SaveTestDirectory::new("comparator-gate");
    let path = folder.0.join("buck.litzsim");
    save(&path, &edited, SaveMode::New).unwrap();
    let reopened = open(&path).unwrap().document;
    assert_eq!(reopened, edited);
    let drawing = crate::layout::layout(&reopened).unwrap();
    let gate = &drawing.pins["Q1.g"];
    assert_eq!(gate.signal_direction, Some("input"));
    assert_eq!(gate.net_id, drawing.pins["CMP1.out"].net_id);
    assert_eq!(drawing.pins["CMP1.out"].signal_direction, Some("output"));
    let edited_wave = crate::solver::simulate(&edited, || false).unwrap();
    let reopened_wave = crate::solver::simulate(&reopened, || false).unwrap();
    assert_eq!(reopened_wave.channels(), edited_wave.channels());
    assert!(reopened_wave.rows().eq(edited_wave.rows()));
}

#[test]
fn carrier_and_fixed_clock_use_degrees() {
    let mut file: Value = serde_json::from_slice(RC).unwrap();
    for (kind, key, value, valid) in [
        ("carrier", "phase_deg", 359.0, true),
        ("carrier", "phase_deg", 360.0, false),
        ("carrier", "phase_deg", -1.0, false),
        ("carrier", "phase", 0.5, false),
        ("sampler", "phase_deg", 359.0, true),
        ("sampler", "phase_deg", 360.0, false),
        ("sampler", "phase_deg", -1.0, false),
        ("sampler", "phase", 0.5, false),
    ] {
        let mut phase = json!({});
        phase[key] = json!(value);
        let parameters = if kind == "carrier" {
            phase["waveform"] = json!(0);
            phase["frequency_Hz"] = json!(100_000);
            phase["amplitude_pp"] = json!(1.0);
            phase["offset"] = json!(0.5);
            phase
        } else {
            phase["mode"] = json!("fixed");
            phase["frequency_Hz"] = json!(100_000);
            json!({"soc": phase})
        };
        file["parts"]["TEST"] = json!({"type": kind, "parameters": parameters});
        let result = Document::from_bytes(&serde_json::to_vec(&file).unwrap());
        assert_eq!(result.is_ok(), valid, "{kind} {key}={value}");
    }
}

#[test]
fn pwm_clock_references_follow_rename_and_survive_save_and_undo() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let bytes = include_bytes!("../../../../examples/buck-dual-loop.litzsim");
    let original = Document::from_bytes(bytes).unwrap();
    let delete = |id: &str| Operation::Delete { id: id.into() };
    let renamed = apply(&original, &original.revision(), &[rename("PWM", "Carrier")])
        .unwrap()
        .document;
    let path = SaveTestDirectory::new("soc-reference");
    let file = path.0.join("soc.litzsim");
    save(&file, &renamed, SaveMode::New).unwrap();
    let reopened = open(&file).unwrap().document;
    assert_eq!(renamed.to_bytes(), reopened.to_bytes());
    let data = json!(reopened);
    assert_eq!(data["parts"]["VR1"]["type"], "variableResistor");
    assert_eq!(data["parts"]["VR1"]["parameters"], json!({}));
    assert_eq!(data["nets"]["load_command"], json!(["LOAD.out", "VR1.r"]));
    assert_eq!(
        data["parts"]["PI_I"]["parameters"]["sampleClock"]["pwm"],
        "Carrier"
    );
    assert_eq!(
        data["parts"]["ZOH_I"]["parameters"]["soc"]["pwm"],
        "Carrier"
    );

    let refused = apply(&reopened, &reopened.revision(), &[delete("Carrier")]).unwrap_err();
    assert!(refused.message.contains("LOAD"));
    let without_clocks = apply(
        &reopened,
        &reopened.revision(),
        &["LOAD", "PI_I", "REF"].map(|id| Operation::SetParameter {
            id: id.into(),
            key: "sampleClock".into(),
            value: Value::Null,
        }),
    )
    .unwrap()
    .document;
    let refused = apply(
        &without_clocks,
        &without_clocks.revision(),
        &[delete("Carrier")],
    )
    .unwrap_err();
    assert!(refused.message.contains("ZOH_I"));

    let restored = undo(
        &reopened,
        &reopened.revision(),
        &original.revision(),
        &original,
    )
    .unwrap();
    assert_eq!(restored.document.to_bytes(), original.to_bytes());
}

#[test]
fn save_guards_raw_bytes_and_serializes_competing_writers() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let folder = SaveTestDirectory::new("save");
    let directory = &folder.0;
    let path = directory.join("test.litzsim");
    let document = Document::from_bytes(RC).unwrap();
    let initial = save(&path, &document, SaveMode::New).unwrap();
    let only_circuit = || {
        let names: Vec<_> = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["test.litzsim"]);
    };
    only_circuit();
    assert_eq!(initial, open(&path).unwrap().disk_revision);
    assert_eq!(
        save(&path, &Document::new(), SaveMode::New)
            .unwrap_err()
            .code,
        "fileExists"
    );
    only_circuit();
    assert_eq!(fs::read(&path).unwrap(), document.to_bytes());

    // Another writer can create the destination after the New preflight.
    // Exercise the publication itself, bypassing the early fileExists check.
    {
        let staged = StagedFile::write(&path, |_| Ok(())).unwrap();
        let err = super::file::publish_new(&staged.0, &path).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), document.to_bytes());
    }
    only_circuit();

    // Similar canonical content, different raw bytes.
    fs::write(&path, RC).unwrap();
    let current = open(&path).unwrap();
    assert_eq!(initial, current.revision);
    assert_ne!(initial, current.disk_revision);
    let error = save(
        &path,
        &document,
        SaveMode::Replace {
            expected_disk_revision: &initial,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "diskRevisionConflict");
    assert_eq!(error.expected, Some(json!(initial)));
    assert_eq!(error.actual, Some(json!(current.disk_revision)));
    assert_eq!(fs::read(&path).unwrap(), RC);

    let barrier = Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let write = |grid| {
            let result = apply(
                &document,
                &initial,
                &[Operation::Move {
                    id: "V1".into(),
                    grid,
                }],
            )
            .unwrap();
            barrier.wait();
            save(
                &path,
                &result.document,
                SaveMode::Replace {
                    expected_disk_revision: &current.disk_revision,
                },
            )
        };
        let one = scope.spawn(move || write([1, 1]));
        let two = scope.spawn(move || write([2, 2]));
        [one.join().unwrap(), two.join().unwrap()]
    });
    let actual = open(&path).unwrap().disk_revision;
    assert_eq!(
        results
            .iter()
            .filter_map(|result| result.as_ref().ok())
            .collect::<Vec<_>>(),
        [&actual],
        "{results:?}"
    );
    let error = results
        .iter()
        .find_map(|result| result.as_ref().err())
        .unwrap();
    assert_eq!(error.code, "diskRevisionConflict", "{results:?}");
    assert_eq!(error.actual, Some(json!(actual)), "{results:?}");
    only_circuit();

    let missing = save(
        &directory.join("missing.litzsim"),
        &document,
        SaveMode::Replace {
            expected_disk_revision: &actual,
        },
    )
    .unwrap_err();
    assert_eq!(missing.code, "diskRevisionConflict");
    assert_eq!(missing.actual, Some(serde_json::Value::Null));
}

#[cfg(windows)]
#[test]
fn replacement_succeeds_after_a_reader_releases_its_handle() {
    use super::file::replace_file;
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    let folder = SaveTestDirectory::new("released-reader");
    let path = folder.0.join("circuit.litzsim");
    fs::write(&path, RC).unwrap();
    let current = open(&path).unwrap();
    let mut reader = Some(
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)
            .unwrap(),
    );
    let replacement = Document::new().to_bytes();
    let staged =
        StagedFile::write(&path, |file| std::io::Write::write_all(file, &replacement)).unwrap();
    let started = std::time::Instant::now();
    replace_file(
        &staged.0,
        &path,
        &SaveMode::Replace {
            expected_disk_revision: &current.disk_revision,
        },
        |from, to| {
            let result = fs::rename(from, to);
            if let Some(held) = reader.take() {
                let error = result.as_ref().unwrap_err();
                assert!(matches!(error.raw_os_error(), Some(5 | 32)), "{error}");
                drop(held);
            }
            result
        },
    )
    .unwrap();
    assert!(reader.is_none());
    assert!(started.elapsed() >= REPLACE_RETRY_DELAYS[0]);
    assert_eq!(fs::read(&path).unwrap(), replacement);
    assert!(!staged.0.exists());
}

#[test]
fn an_unreadable_snapshot_leaves_the_file_unchanged() {
    let folder = SaveTestDirectory::new("unreadable-snapshot");
    let path = folder.0.join("circuit.litzsim");
    fs::write(&path, RC).unwrap();
    let divide = include_str!("../../../../tests/fixtures/v27/divide.litzsim");
    for snapshot in [
        divide.replacen("DIV1.den", "DIV1.b", 1),
        divide.replacen("\"version\": 27", "\"version\": 37", 1),
    ] {
        let error = save_snapshot(&path, snapshot.as_bytes(), &revision(RC)).unwrap_err();
        assert_eq!(error.code, "invalidCircuit");
        assert_eq!(fs::read(&path).unwrap(), RC);
    }
}

#[cfg(windows)]
#[test]
fn windows_replacement_checks_for_changes_before_retrying() {
    use super::file::replace_file;
    use std::io;

    let folder = SaveTestDirectory::new("changed-during-retry");
    let path = folder.0.join("circuit.litzsim");
    fs::write(&path, RC).unwrap();
    let current = open(&path).unwrap();
    let mode = SaveMode::Replace {
        expected_disk_revision: &current.disk_revision,
    };
    let staged = StagedFile::write(&path, |_| Ok(())).unwrap();
    let mut attempts = 0;
    let unsupported = replace_file(&staged.0, &path, &mode, |_, _| {
        attempts += 1;
        Err(io::Error::from_raw_os_error(2))
    })
    .unwrap_err();
    assert_eq!(unsupported.code, "ioError");
    assert_eq!(attempts, 1);

    let conflict = replace_file(&staged.0, &path, &mode, |_, _| {
        attempts += 1;
        fs::write(&path, RLC).unwrap();
        Err(io::Error::from_raw_os_error(32))
    })
    .unwrap_err();
    assert_eq!(conflict.code, "diskRevisionConflict");
    assert_eq!(conflict.actual, Some(json!(revision(RLC))));
    assert_eq!(attempts, 2);
    assert_eq!(fs::read(&path).unwrap(), RLC);
}

#[cfg(windows)]
#[test]
fn competing_save_reports_the_winners_revision_after_path_sharing_errors() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    use super::file::save_with_canonicalize;
    use std::io;

    let folder = SaveTestDirectory::new("path-sharing");
    let path = folder.0.join("circuit.litzsim");
    let original = Document::from_bytes(RC).unwrap();
    fs::write(&path, RC).unwrap();
    let expected = open(&path).unwrap().disk_revision;
    let mode = || SaveMode::Replace {
        expected_disk_revision: &expected,
    };
    let winner = Document::new();
    let mut lookups = 0;
    let mut winner_revision = None;
    let conflict = save_with_canonicalize(&path, &original, mode(), |requested| {
        assert_eq!(requested, path);
        lookups += 1;
        match lookups {
            1 => {
                winner_revision = Some(save(&path, &winner, mode()).unwrap());
                Err(io::Error::from_raw_os_error(5))
            }
            2 => Err(io::Error::from_raw_os_error(32)),
            _ => requested.canonicalize(),
        }
    })
    .unwrap_err();
    assert_eq!(conflict.code, "diskRevisionConflict", "{conflict:?}");
    assert_eq!(conflict.actual, Some(json!(winner_revision.unwrap())));
    assert_eq!(lookups, 3);
    assert_eq!(fs::read(&path).unwrap(), winner.to_bytes());
}

#[cfg(windows)]
#[test]
fn windows_save_discards_the_ntfs_deleted_path_of_a_replaced_file() {
    use super::file::save_path;
    use std::path::{Path, PathBuf};

    let requested = Path::new(r"C:\circuits\example.litzsim");
    let mut lookups = [
        PathBuf::from(r"\\?\C:\$Extend\$Deleted\001A-Replaced"),
        PathBuf::from(r"\\?\C:\circuits\example.litzsim"),
    ]
    .into_iter();
    let destination = save_path(requested, |path| {
        assert_eq!(path, requested);
        Ok(lookups.next().expect("expected two lookups"))
    })
    .unwrap();
    assert_eq!(destination, Path::new(r"\\?\C:\circuits\example.litzsim"));
    assert!(lookups.next().is_none());
}

#[test]
fn receipt_reports_voltage_sources_newly_shorted_by_the_edit() {
    let rc = Document::from_bytes(RC).unwrap();
    let connect = |a: &str, b: &str| Operation::Connect {
        a: a.into(),
        b: b.into(),
        via_grid: None,
        attach_a: None,
        attach_b: None,
    };
    // Review repro: R1.p (input) to V1.n (ground) merges both V1 terminals.
    let shorted = apply(&rc, &rc.revision(), &[connect("R1.p", "V1.n")]).unwrap();
    assert_eq!(shorted.receipt.shorted_sources, ["V1"]);
    assert_eq!(json!(shorted.receipt)["shortedSources"], json!(["V1"]));
    // Merging input with output leaves V1 across input and ground.
    let merged = apply(&rc, &rc.revision(), &[connect("R1.p", "C1.p")]).unwrap();
    assert!(merged.receipt.shorted_sources.is_empty());
    // An existing short is not reported again by an unrelated edit, nor on undo's way back.
    let later = apply(
        &shorted.document,
        &shorted.receipt.after_revision,
        &[Operation::Rotate { id: "R1".into() }],
    )
    .unwrap();
    assert!(later.receipt.shorted_sources.is_empty());
    let renamed = apply(
        &shorted.document,
        &shorted.receipt.after_revision,
        &[rename("V1", "Vin")],
    )
    .unwrap();
    assert!(renamed.receipt.shorted_sources.is_empty());
    let undone = undo(
        &shorted.document,
        &shorted.receipt.after_revision,
        &rc.revision(),
        &rc,
    )
    .unwrap();
    assert!(undone.receipt.shorted_sources.is_empty());
    // The PWM defines a signal output, so adding it cannot short an electrical source.
    let pwm = apply(
        &rc,
        &rc.revision(),
        &[Operation::Add {
            definition: None,
            clock_inputs: BTreeMap::new(),
            inputs: None,
            kind: "pwm".into(),
            grid: None,
        }],
    )
    .unwrap();
    assert!(pwm.receipt.shorted_sources.is_empty());
}

fn rename(id: &str, new_id: &str) -> Operation {
    Operation::Rename {
        id: id.into(),
        new_id: new_id.into(),
    }
}

#[test]
fn rename_updates_every_reference_round_trips_and_names_the_channel() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let buck = Document::from_bytes(BENT_BUCK).unwrap();
    let revision = buck.revision();
    // Q1 has a net terminal, a placement and a bend; VC is the output voltmeter.
    let edited = apply(
        &buck,
        &revision,
        &[rename("Q1", "Q_high"), rename("VC", "Vout")],
    )
    .unwrap();
    let receipt = &edited.receipt;
    assert_eq!(
        json!(receipt)["renamed"],
        json!({"Q1": "Q_high", "VC": "Vout"})
    );
    assert!(receipt.created.is_empty() && receipt.deleted.is_empty());
    assert!(receipt.modified.is_empty() && receipt.shorted_sources.is_empty());
    assert_eq!(
        json!(receipt.nets["output"]),
        json!({
            "before": ["L1.n", "C1.p", "R1.p", "VC.p"], "after": ["L1.n", "C1.p", "R1.p", "Vout.p"]
        })
    );
    // The same file with every reference rewritten by hand.
    let expected = String::from_utf8(BENT_BUCK.to_vec())
        .unwrap()
        .replace("\"Q1", "\"Q_high")
        .replace("\"VC", "\"Vout");
    assert_eq!(
        edited.document,
        Document::from_bytes(expected.as_bytes()).unwrap()
    );
    assert_eq!(edited.document.layout_bend("Q_high.d"), Some([0, 2]));

    let drawn = crate::layout::layout(&edited.document).unwrap();
    assert!(drawn.labels.iter().any(|label| label.text == "Vout"));
    assert!(
        drawn
            .labels
            .iter()
            .all(|label| label.part_id != "VC" && label.text != "VC")
    );
    assert!(drawn.pins.contains_key("Q_high.d") && !drawn.pins.contains_key("Q1.d"));

    let folder = SaveTestDirectory::new("rename");
    let path = folder.0.join("renamed.litzsim");
    save(&path, &edited.document, SaveMode::New).unwrap();
    let opened = open(&path).unwrap();
    assert_eq!(opened.document, edited.document);
    assert_eq!(opened.revision, receipt.after_revision);

    let undone = undo(&opened.document, &opened.revision, &revision, &buck).unwrap();
    assert_eq!(undone.document.to_bytes(), buck.to_bytes());
    // Undo compares snapshots only, so the old IDs come back as created parts.
    assert!(undone.receipt.renamed.is_empty());
    assert_eq!(undone.receipt.created, ["Q1", "VC"]);
    assert_eq!(undone.receipt.deleted, ["Q_high", "Vout"]);

    // Runs name the channel after the new ID; the samples are the same circuit's.
    let channel = |wave: &crate::waves::Waveform, name: &str| {
        wave.channels().iter().position(|c| c.name == name)
    };
    let original = crate::solver::simulate(&buck, || false).unwrap();
    let renamed = crate::solver::simulate(&edited.document, || false).unwrap();
    let (before, after) = (
        channel(&original, "VC_V").unwrap(),
        channel(&renamed, "Vout_V").unwrap(),
    );
    assert_eq!(channel(&renamed, "VC_V"), None);
    assert_eq!(renamed.rows().count(), original.rows().count());
    assert!(
        original
            .rows()
            .zip(renamed.rows())
            .all(|(old, new)| old[before].to_bits() == new[after].to_bits())
    );
}

#[test]
fn receipt_distinguishes_new_parts_from_surviving_parts_with_reused_ids() {
    let buck = Document::from_bytes(BUCK).unwrap();
    let revision = buck.revision();
    let add_resistor = || Operation::Add {
        definition: None,
        clock_inputs: BTreeMap::new(),
        inputs: None,
        kind: "resistor".into(),
        grid: None,
    };
    let delete = |id: &str| Operation::Delete { id: id.into() };

    let replaced = apply(&buck, &revision, &[delete("R1"), add_resistor()]).unwrap();
    assert_eq!(replaced.receipt.created, ["R1"]);
    assert_eq!(replaced.receipt.deleted, ["R1"]);
    assert!(replaced.receipt.modified.is_empty());
    assert!(replaced.receipt.renamed.is_empty());

    let edited = apply(
        &buck,
        &revision,
        &[
            rename("R1", "R2"),
            delete("R2"),
            add_resistor(),
            rename("R1", "R2"),
            rename("VC", "Vout"),
            Operation::Move {
                id: "Vout".into(),
                grid: [30, 5],
            },
        ],
    )
    .unwrap();
    assert_eq!(edited.receipt.created, ["R2"]);
    assert_eq!(edited.receipt.deleted, ["R1"]);
    assert_eq!(edited.receipt.modified, ["Vout"]);
    assert_eq!(json!(edited.receipt.renamed), json!({"VC": "Vout"}));
}

#[test]
fn rename_rejects_invalid_or_taken_ids_without_changing_the_document() {
    let buck = Document::from_bytes(BUCK).unwrap();
    let revision = buck.revision();
    let long = "V".repeat(33);
    for (new_id, reason) in [
        ("R1", "already in use: R1"),
        ("r1", "already in use: R1"),
        ("gnd", "already in use: GND"),
        ("VC", "same as the current ID"),
        ("", "empty"),
        ("1out", "invalid new ID"),
        ("_out", "invalid new ID"),
        ("V-out", "invalid new ID"),
        ("Vout.p", "invalid new ID"),
        ("출력", "invalid new ID"),
        (long.as_str(), "longer than 32"),
    ] {
        let ops = [Operation::Rotate { id: "R1".into() }, rename("VC", new_id)];
        let error = apply(&buck, &revision, &ops).unwrap_err();
        assert_eq!(error.code, "operationFailed");
        assert_eq!(error.operation, Some(2));
        assert_eq!(error.target_id.as_deref(), Some("VC"), "{new_id}");
        assert!(error.message.contains(reason), "{new_id}: {error}");
    }
    assert_eq!(buck, Document::from_bytes(BUCK).unwrap());
    let missing = apply(&buck, &revision, &[rename("VM9", "Vout")]).unwrap_err();
    assert_eq!(missing.target_id.as_deref(), Some("VM9"));

    // A part may change only its own case, use a 32-character ID, and pass a name along.
    let chained = apply(
        &buck,
        &revision,
        &[
            rename("VC", "vc"),
            rename("R1", "tmp"),
            rename("C1", "R1"),
            rename("tmp", &"C".repeat(32)),
            rename("D1", "D2"),
            rename("D2", "D1"),
        ],
    )
    .unwrap();
    assert_eq!(
        json!(chained.receipt.renamed),
        json!({"C1": "R1", "R1": "C".repeat(32), "VC": "vc"})
    );
    assert!(chained.receipt.created.is_empty() && chained.receipt.deleted.is_empty());
    // Its parameters moved with the capacitor, so the new R1 is not a modification.
    assert!(chained.receipt.modified.is_empty());
}

#[test]
fn transfer_function_arrays_edit_save_and_reopen() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let blank = Document::new();
    let added = apply(
        &blank,
        &blank.revision(),
        &[Operation::Add {
            definition: None,
            clock_inputs: BTreeMap::new(),
            inputs: None,
            kind: "transferFunction".into(),
            grid: Some([0, 0]),
        }],
    )
    .unwrap()
    .document;
    assert_eq!(
        json!(added.0.parts["TF1"].parameters),
        json!({"expression": "1/(100u*s+1)"})
    );
    let drawing = json!(crate::layout::layout(&added).unwrap());
    assert_eq!(
        drawing["symbols"][0]["arrays"],
        json!(["numerator", "denominator", "initialState"])
    );
    assert_eq!(drawing["symbols"][0]["meterMark"]["text"], "TF");
    let set = |key: &str, value: Value| Operation::SetParameter {
        id: "TF1".into(),
        key: key.into(),
        value,
    };
    // The editor sends the typed text; files and the CLI use arrays.
    let edited = apply(
        &added,
        &added.revision(),
        &[
            set("numerator", json!("1, 0")),
            set("denominator", json!([1, 0, 98696.044])),
            set("initialState", json!(" 0.5\t-2 ")),
        ],
    )
    .unwrap();
    assert!(edited.receipt.notices.is_empty());
    assert!(json!(edited.receipt).get("notices").is_none());
    let document = edited.document;
    assert_eq!(
        json!(document.0.parts["TF1"].parameters),
        json!({"numerator": [1.0, 0.0], "denominator": [1.0, 0.0, 98696.044], "initialState": [0.5, -2.0]})
    );
    // A denominator of another order clears the old initial state and says so.
    let reordered = apply(
        &document,
        &document.revision(),
        &[set("denominator", json!("1e-4 1"))],
    )
    .unwrap();
    assert!(
        !reordered.document.0.parts["TF1"]
            .parameters
            .contains_key("initialState")
    );
    assert_eq!(
        json!(reordered.receipt)["notices"],
        json!([{"targetId": "TF1", "operation": 1, "message":
            "initialState cleared: it had 2 values and the denominator now has order 1"}])
    );
    let same_order = apply(
        &document,
        &document.revision(),
        &[set("denominator", json!([2, 0, 1]))],
    )
    .unwrap();
    assert!(same_order.receipt.notices.is_empty());
    assert_eq!(
        same_order.document.0.parts["TF1"].parameters["initialState"],
        json!([0.5, -2.0])
    );
    let cleared = apply(
        &document,
        &document.revision(),
        &[set("initialState", Value::Null)],
    )
    .unwrap()
    .document;
    assert!(
        !cleared.0.parts["TF1"]
            .parameters
            .contains_key("initialState")
    );

    for (key, value, message) in [
        ("denominator", json!("2"), "use a gain for a constant"),
        (
            "denominator",
            json!([0, 1]),
            "leading coefficient must be nonzero",
        ),
        (
            "denominator",
            json!("1 2 3 4 5 6 7 8 9 10"),
            "order 9 exceeds 8",
        ),
        (
            "denominator",
            json!(""),
            "must have at least one coefficient",
        ),
        (
            "numerator",
            json!("1 2 3 4"),
            "numerator order 3 exceeds denominator order 2",
        ),
        (
            "numerator",
            Value::Null,
            "must have at least one coefficient",
        ),
        (
            "numerator",
            json!("1, x"),
            "finite numbers separated by spaces or commas",
        ),
        (
            "numerator",
            json!("1 inf"),
            "finite numbers separated by spaces or commas",
        ),
        ("numerator", json!(1), "must be an array of finite numbers"),
        (
            "initialState",
            json!([1]),
            "initialState must have 2 values",
        ),
        ("gain", json!(1), "unknown parameter: gain"),
    ] {
        let error = apply(&document, &document.revision(), &[set(key, value)]).unwrap_err();
        assert_eq!(error.code, "operationFailed");
        assert_eq!(error.target_id.as_deref(), Some("TF1"));
        assert!(error.message.contains(message), "{key}: {}", error.message);
    }

    let folder = SaveTestDirectory::new("transfer-function");
    let path = folder.0.join("tf.litzsim");
    save(&path, &document, SaveMode::New).unwrap();
    let reopened = open(&path).unwrap();
    assert_eq!(reopened.document, document);
    assert_eq!(reopened.document.to_bytes(), document.to_bytes());
    let stored: Value = serde_json::from_slice(&document.to_bytes()).unwrap();
    assert_eq!(stored["version"], 37);
    assert_eq!(
        stored["parts"]["TF1"]["parameters"]["denominator"],
        json!([1.0, 0.0, 98696.044])
    );
    let inspected = json!(reopened.document.inspect());
    assert_eq!(
        inspected["document"]["parts"]["TF1"]["parameters"]["initialState"],
        json!([0.5, -2.0])
    );
    // The file is checked by the same rules.
    for (key, value) in [
        ("initialState", json!([0.5])),
        ("numerator", json!([1, "2pi"])),
        ("denominator", json!(1)),
    ] {
        let mut file = stored.clone();
        file["parts"]["TF1"]["parameters"][key] = value;
        let error = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("TF1"), "{key}");
    }
    let schema = json!(operation_schema());
    assert!(
        schema["examples"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|batch| batch.as_array().unwrap())
            .any(|op| op["key"] == "denominator" && op["value"].is_array())
    );
}

#[test]
fn sine_phase_defaults_survive_save_and_edit() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let folder = SaveTestDirectory::new("sine-phase");
    let path = folder.0.join("sine.litzsim");
    fs::write(
        &path,
        br#"{
        "version":19, "layout":{"V":{"x":0,"y":0}},
        "simulation":{"timeStep_s":0.001,"stopTime_s":0.01},
        "parts":{"V":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":50}}},
        "nets":{}
    }"#,
    )
    .unwrap();
    let original = open(&path).unwrap();
    assert_eq!(
        original.document.0.parts["V"].parameters["phase_deg"],
        json!(0.0)
    );
    save(
        &path,
        &original.document,
        SaveMode::Replace {
            expected_disk_revision: &original.disk_revision,
        },
    )
    .unwrap();
    let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored["version"], 37);
    assert!(
        stored["parts"]["V"]["parameters"]
            .get("phase_deg")
            .is_none()
    );
    let reopened = open(&path).unwrap();
    assert_eq!(reopened.document, original.document);
    assert_eq!(reopened.revision, original.revision);
    let set = |value| {
        serde_json::from_value::<Operation>(
            json!({"op":"setParameter", "id":"V", "key":"phase_deg", "value":value}),
        )
        .unwrap()
    };
    let edited = apply(&reopened.document, &reopened.revision, &[set(json!(-120.))])
        .unwrap()
        .document;
    save(
        &path,
        &edited,
        SaveMode::Replace {
            expected_disk_revision: &reopened.disk_revision,
        },
    )
    .unwrap();
    let reopened = open(&path).unwrap();
    assert_eq!(reopened.document, edited);
    assert_eq!(
        reopened.document.0.parts["V"].parameters["phase_deg"],
        json!(-120.0)
    );
    let error = apply(&reopened.document, &reopened.revision, &[set(json!("2pi"))]).unwrap_err();
    assert_eq!(error.operation, Some(1));
    assert_eq!(error.reason, Some("syntax"));
    assert_eq!(error.path.as_deref(), Some("/parts/V/parameters/phase_deg"));
}

#[test]
fn sine_theta_output_edits_keep_wiring_until_disconnected_and_round_trip() {
    if !save_test::run_in_isolated_process() {
        return;
    }
    let folder = SaveTestDirectory::new("sine-theta");
    let path = folder.0.join("three-phase-dq.litzsim");
    // Start with the independent angle ramp and a hidden source pin.
    let mut fixture: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/three-phase-dq.litzsim"
    ))
    .unwrap();
    fixture["parts"]["Va"]["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("thetaOutput");
    // A hand-edited file can hide the output while leaving its wire in place.
    let error = Document::from_bytes(&serde_json::to_vec(&fixture).unwrap()).unwrap_err();
    assert_eq!(error.code, "invalidCircuit");
    assert_eq!(error.target_id.as_deref(), Some("Va.theta"));
    for detail in ["Va.theta", "thetaOutput", "zeroToTwoPi", "minusPiToPi"] {
        assert!(error.message.contains(detail), "{}", error.message);
    }
    fixture["layout"]["Va"]
        .as_object_mut()
        .unwrap()
        .remove("mirror");
    fixture["parts"]["THETA"] = json!({
        "type": "ramp",
        "parameters": {"finalValue": std::f64::consts::TAU, "slope_per_s": 314.1592653589793, "startTime_s": 0}
    });
    fixture["layout"]["THETA"] = json!({"x":20, "y":15, "rotation":270});
    fixture["nets"]["theta"][0] = json!("THETA.out");
    fs::write(&path, serde_json::to_vec(&fixture).unwrap()).unwrap();
    let original = open(&path).unwrap();
    assert_eq!(
        original.document.0.parts["Va"].parameters["thetaOutput"],
        "off"
    );
    assert!(
        !crate::layout::layout(&original.document)
            .unwrap()
            .pins
            .contains_key("Va.theta")
    );
    let mode = |value| Operation::SetParameter {
        id: "Va".into(),
        key: "thetaOutput".into(),
        value: json!(value),
    };
    let enabled = apply(
        &original.document,
        &original.revision,
        &[
            mode("zeroToTwoPi"),
            Operation::Disconnect {
                pin: "THETA.out".into(),
            },
            Operation::Connect {
                a: "Va.theta".into(),
                b: "PARK.theta".into(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            },
        ],
    )
    .unwrap();
    let connect = crate::layout::layout(&enabled.document).unwrap();
    assert_eq!(connect.pins["Va.theta"].signal_direction, Some("output"));
    let va = original.document.0.layout["Va"];
    let pitch = crate::layout::GRID_PITCH;
    assert_eq!(
        connect.pins["Va.theta"].at,
        [(i64::from(va.x) + 1) * pitch, i64::from(va.y) * pitch]
    );
    let net = connect.pins["Va.theta"].net_id.unwrap();
    assert_eq!(connect.pins["PARK.theta"].net_id, Some(net));
    let error = apply(
        &enabled.document,
        &enabled.document.revision(),
        &[mode("off")],
    )
    .unwrap_err();
    assert!(error.message.contains("Disconnect Va.theta"));
    let signed = apply(
        &enabled.document,
        &enabled.document.revision(),
        &[mode("minusPiToPi")],
    )
    .unwrap()
    .document;
    assert_eq!(signed.0.nets, enabled.document.0.nets);
    assert_eq!(signed.0.bends, enabled.document.0.bends);
    save(
        &path,
        &signed,
        SaveMode::Replace {
            expected_disk_revision: &original.disk_revision,
        },
    )
    .unwrap();
    let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored["version"], 37);
    assert_eq!(
        stored["parts"]["Va"]["parameters"]["thetaOutput"],
        "minusPiToPi"
    );
    let reopened = open(&path).unwrap();
    assert_eq!(reopened.document, signed);
    let hidden = apply(
        &reopened.document,
        &reopened.revision,
        &[
            Operation::Disconnect {
                pin: "Va.theta".into(),
            },
            mode("off"),
        ],
    )
    .unwrap()
    .document;
    save(
        &path,
        &hidden,
        SaveMode::Replace {
            expected_disk_revision: &reopened.disk_revision,
        },
    )
    .unwrap();
    let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(
        stored["parts"]["Va"]["parameters"]
            .get("thetaOutput")
            .is_none()
    );
    let reopened = open(&path).unwrap();
    assert_eq!(reopened.document, hidden);
    assert!(
        !crate::layout::layout(&reopened.document)
            .unwrap()
            .pins
            .contains_key("Va.theta")
    );
}

fn route_fixture() -> Value {
    let mut file = json!({
        "version":21,"simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{},"nets":{"a":["l.ref","r.ref"],"b":["m.ref","t.ref"]},"layout":{}
    });
    for (id, x, y) in [
        ("l", -1, 1),
        ("r", 1, 1),
        ("m", 0, 1),
        ("t", 0, -5),
        ("free", 8, 1),
    ] {
        file["parts"][id] = json!({"type":"ground","parameters":{},"showName":false});
        file["layout"][id] = json!({"x":x,"y":y});
    }
    file
}

#[test]
fn fixed_route_rejects_a_newly_trapped_branch_but_preserves_prior_failures() {
    let mut file = route_fixture();
    let read = |v: &Value| Document::from_bytes(&serde_json::to_vec(v).unwrap()).unwrap();
    let before = read(&file);
    let blocked = json!({"points":[[-1,0],[-1,-2],[0,-2],[0,-1],[1,-1],[1,0]],"edges":[[0,1],[1,2],[2,3],[3,4],[4,5]],"pins":{"l.ref":0,"r.ref":5}});
    let through_pin = json!({"points":[[-1,0],[1,0]],"edges":[[0,1]],"pins":{"l.ref":0,"r.ref":1}});
    for (route, reason) in [(&blocked, "routeFailed"), (&through_pin, "routeConflict")] {
        let ops: Vec<Operation> =
            serde_json::from_value(json!([{"op":"setNetRoute","netId":"a","route":route}]))
                .unwrap();
        let e = apply(&before, &before.revision(), &ops).unwrap_err();
        assert_eq!(e.code, "operationFailed");
        assert_eq!(e.operation, Some(1));
        assert_eq!(e.target_id.as_deref(), Some("a"));
        assert_eq!(e.reason, Some(reason));
        assert!(e.message.contains("m.ref") && e.message.contains("[0, 0]"));
        file["routes"] = json!({"a":route});
        let opened = read(&file);
        let drawing = crate::layout::layout(&opened).unwrap();
        assert!(drawing.issues.iter().any(|issue| issue.code == reason));
        let moved = apply(
            &opened,
            &opened.revision(),
            &[Operation::Move {
                id: "free".into(),
                grid: [9, 1],
            }],
        )
        .unwrap();
        assert_eq!(moved.document.0.routes, opened.0.routes);
    }
}

#[test]
fn port_edit_can_trap_an_automatic_branch_without_touching_the_fixed_wire() {
    let mut file = route_fixture();
    file["layout"]["l"] = json!({"x":0,"y":-5,"rotation":180});
    file["layout"]["t"]["x"] = json!(-1);
    file["routes"] = json!({"a":{"points":[[0,-4],[0,-1],[1,-1],[1,0]],
        "edges":[[0,1],[1,2],[2,3]],"pins":{"l.ref":0,"r.ref":3}}});
    file["subcircuits"] = json!({"A":{"parts":{"P":{"type":"port","parameters":{"side":"left"}}},
        "nets":{},"layout":{"P":{"x":0,"y":0}}}});
    file["parts"]["X1"] =
        json!({"type":"subcircuit","definition":"A","parameters":{},"showName":false});
    file["layout"]["X1"] = json!({"x":-3,"y":0});
    let before = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(crate::layout::layout(&before).unwrap().issues.is_empty());

    // The right port closes the last exit from m.ref at (-1, 0).
    let op = Operation::SetParameter {
        id: "P".into(),
        key: "side".into(),
        value: json!("right"),
    };
    let edited = apply_in(&before, &before.revision(), &[op], Some("A")).unwrap();
    assert_eq!(edited.document.0.nets, before.0.nets);
    assert!(
        crate::layout::layout(&edited.document)
            .unwrap()
            .issues
            .is_empty()
    );
    let changes = &edited.receipt.route_changes;
    assert_eq!(changes.len(), 1);
    assert!(changes[0].yielded && changes[0].scope.is_none());
    assert_eq!(changes[0].net_id, "a");
}

#[test]
fn port_edit_frees_both_ends_of_the_same_automatic_net() {
    let mut file = json!({
        "version":21,"simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{},"layout":{},"nets":{"b":[]},"routes":{},
        "subcircuits":{"A":{"parts":{"P":{"type":"port","parameters":{"side":"left"}}},
            "layout":{"P":{"x":0,"y":0}},"nets":{}}}
    });
    let add_end = |file: &mut Value, k: i32| {
        let x = k * 12;
        for (part, dx, y) in [("l", 0, -5), ("r", 1, 1), ("m", 0, 1), ("X", -3, 0)] {
            if k == 2 && part == "X" {
                continue;
            }
            let id = format!("{part}{k}");
            file["parts"][&id] = match part {
                "r" => json!({"type":"ground","parameters":{}}),
                "X" => json!({"type":"subcircuit","definition":"A","parameters":{}}),
                _ => json!({"type":"capacitor","parameters":{
                    "capacitance_F":1e-6,"initialVoltage_V":0
                }}),
            };
            file["parts"][&id]["showName"] = json!(false);
            file["layout"][&id] = json!({"x":x+dx,"y":y});
            if part == "l" {
                file["layout"][&id]["rotation"] = json!(180);
            }
        }
        let (u, v) = (format!("l{k}.p"), format!("r{k}.ref"));
        file["nets"][format!("a{k}")] = json!([u, v]);
        file["routes"][format!("a{k}")] = json!({
            "points":[[x,-4],[x,-1],[x+1,-1],[x+1,0]],
            "edges":[[0,1],[1,2],[2,3]],"pins":{(u):0,(v):3}
        });
        file["nets"]["b"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("m{k}.p")));
    };
    add_end(&mut file, 0);
    add_end(&mut file, 1);
    // First reproduce the two blocked ends. Then put another fixed wire
    // beside a third pin with a clear exit: it must survive restoration.
    for count in 2..=4 {
        if count == 3 {
            add_end(&mut file, 2);
        } else if count == 4 {
            // X3.P lands on m3.p. Even without fixed wires this fourth
            // pin cannot join b, but a0 and a1 still block the others.
            file["parts"]["X3"] = file["parts"]["X0"].clone();
            file["parts"]["m3"] = file["parts"]["m0"].clone();
            file["layout"]["X3"] = json!({"x":34,"y":0});
            file["layout"]["m3"] = json!({"x":36,"y":1});
            file["nets"]["b"]
                .as_array_mut()
                .unwrap()
                .push(json!("m3.p"));
        }
        let before = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(crate::layout::layout(&before).unwrap().issues.is_empty());
        let op = Operation::SetParameter {
            id: "P".into(),
            key: "side".into(),
            value: json!("right"),
        };
        let edited = apply_in(&before, &before.revision(), &[op], Some("A")).unwrap();
        assert_eq!(edited.document.0.nets, before.0.nets);
        let drawing = crate::layout::layout(&edited.document).unwrap();
        if count == 4 {
            let groups = drawing.pin_components();
            assert_eq!(groups["m0.p"], groups["m1.p"]);
            assert_eq!(groups["m0.p"], groups["m2.p"]);
            assert_ne!(groups["m0.p"], groups["m3.p"]);
            let auto =
                crate::layout::layout_with_routes(&edited.document, &BTreeMap::new()).unwrap();
            assert_eq!(json!(drawing.issues), json!(auto.issues));
        } else {
            assert!(drawing.issues.is_empty());
        }
        assert_eq!(edited.document.0.routes.len(), usize::from(count >= 3));
        if count >= 3 {
            assert_eq!(edited.document.0.routes["a2"], before.0.routes["a2"]);
        }
        let receipt = &edited.receipt;
        assert_eq!(receipt.route_changes.len(), 2);
        for (change, net) in receipt.route_changes.iter().zip(["a0", "a1"]) {
            assert_eq!(change.net_id, net);
            assert!(change.yielded && change.scope.is_none());
            assert_eq!((change.before, change.after), ("fixed", "auto"));
        }
        let restored = undo(
            &edited.document,
            &receipt.after_revision,
            &receipt.before_revision,
            &before,
        )
        .unwrap();
        assert_eq!(restored.document.to_bytes(), before.to_bytes());
    }
}

#[test]
fn fixed_route_scope_preserves_old_bends_and_guards_edits() {
    let mut body = route_fixture();
    body["nets"].as_object_mut().unwrap().remove("b");
    body["layout"]["m"]["y"] = json!(4);
    body["bends"] = json!({"l.ref":{"x":-1,"y":-1},"free.ref":{"x":8,"y":-1}});
    let mut file = route_fixture();
    for key in ["version", "simulation"] {
        body.as_object_mut().unwrap().remove(key);
    }
    file["subcircuits"] = json!({"Stage":body});
    let read = |v: &Value| Document::from_bytes(&serde_json::to_vec(v).unwrap());
    for version in 17..=26 {
        file["version"] = json!(version);
        let doc = read(&file).unwrap();
        let saved: Value = serde_json::from_slice(&doc.to_bytes()).unwrap();
        assert_eq!(saved["subcircuits"]["Stage"]["bends"], body["bends"]);
        assert!(saved["subcircuits"]["Stage"].get("routes").is_none());
    }
    let doc = read(&file).unwrap();
    let edit = |d: &Document, op: Value| {
        apply_in(
            d,
            &d.revision(),
            &[serde_json::from_value(op).unwrap()],
            Some("Stage"),
        )
    };
    let route =
        json!({"points":[[1,0],[0,0],[-1,0]],"edges":[[0,1],[1,2]],"pins":{"l.ref":2,"r.ref":0}});
    let fixed = edit(&doc, json!({"op":"setNetRoute","netId":"a","route":route})).unwrap();
    assert!(fixed.receipt.nets.is_empty());
    let change = &fixed.receipt.route_changes[0];
    assert_eq!(change.scope.as_deref(), Some("Stage"));
    assert_eq!(change.before, "bends");
    let fixed = fixed.document;
    let saved = fixed.to_bytes();
    let mut stored: Value = serde_json::from_slice(&saved).unwrap();
    let stage = &mut stored["subcircuits"]["Stage"];
    assert_eq!(stage["bends"], json!({"free.ref":{"x":8,"y":-1}}));
    assert_eq!(stage["routes"]["a"]["points"], json!([[-1, 0], [1, 0]]));
    stage["routes"]["a"] = route;
    assert_eq!(read(&stored).unwrap().to_bytes(), saved);
    stored["subcircuits"]["Stage"]["bends"] = body["bends"].clone();
    let error = read(&stored).unwrap_err();
    assert_eq!(error.path.as_deref(), Some("/subcircuits/Stage/routes/a"));
    assert_eq!(error.related_paths, ["/subcircuits/Stage/bends/l.ref"]);
    let scope = fixed.scoped("Stage").unwrap();
    let single = copy(&scope, &["l".into()]).unwrap();
    assert!(
        serde_json::to_value(single)
            .unwrap()
            .get("routes")
            .is_none()
    );
    for op in [
        json!({"op":"rotate","id":"l"}),
        json!({"op":"mirror","id":"l","axis":"vertical"}),
        json!({"op":"rotateGroup","ids":["free","r"]}),
        json!({"op":"rename","id":"l","newId":"left"}),
        json!({"op":"delete","id":"r"}),
        json!({"op":"disconnect","pin":"r.ref"}),
        json!({"op":"connect","a":"free.ref","b":"l.ref"}),
        json!({"op":"removeBranch","terminals":["l.ref","r.ref"],"from":[-32,0],"to":[32,0]}),
        json!({"op":"insertInBranch","type":"ammeter","terminals":["l.ref","r.ref"],"from":[-32,0],"to":[32,0]}),
    ] {
        let result = edit(&fixed, op.clone()).unwrap_or_else(|e| panic!("{op}: {e:?}"));
        let saved = result.document.to_bytes();
        assert_eq!(Document::from_bytes(&saved).unwrap().to_bytes(), saved);
        let stage = &result.document.0.subcircuits["Stage"];
        match op["op"].as_str().unwrap() {
            "disconnect" => {
                assert_eq!(stage.nets["a"], ["l.ref"]);
                assert!(stage.routes.is_empty());
            }
            "delete" => assert!(stage.routes.is_empty()),
            "removeBranch" => {
                assert!(!stage.nets.contains_key("a"));
                assert!(stage.routes.is_empty());
            }
            "rename" => assert!(stage.routes["a"].pins.contains_key("left.ref")),
            "connect" => {
                assert!(stage.routes["a"].pins.contains_key("free.ref"));
                assert!(!stage.bends.as_ref().unwrap().contains_key("free.ref"));
            }
            "insertInBranch" => assert_eq!(stage.nets["a"], ["l.ref", "AM1.p"]),
            _ => assert_eq!(stage.routes["a"].pins.len(), 2),
        }
    }
    let nested = edit(
        &fixed,
        json!({"op":"createSubcircuit","name":"Nested","ids":["l","r"]}),
    )
    .unwrap()
    .document;
    assert_eq!(nested.0.subcircuits["Nested"].routes, scope.0.routes);
    assert!(nested.0.subcircuits["Stage"].routes.is_empty());
    assert_eq!(
        Document::from_bytes(&nested.to_bytes()).unwrap().to_bytes(),
        nested.to_bytes()
    );
    let restored = undo(&fixed, &fixed.revision(), &doc.revision(), &doc).unwrap();
    assert_eq!(restored.document.to_bytes(), doc.to_bytes());
    assert_eq!(restored.receipt.route_changes[0].after, "bends");
    let cleared = edit(&fixed, json!({"op":"clearNetRoute","netId":"a"})).unwrap();
    assert_eq!(cleared.receipt.route_changes[0].after, "auto");
    assert_eq!(cleared.document.0.subcircuits["Stage"].bends, scope.0.bends);
}

fn route_batch(d: &Document, ops: Value) -> EditResult {
    let ops: Vec<Operation> = serde_json::from_value(ops).unwrap();
    let result = apply(d, &d.revision(), &ops).unwrap();
    let bytes = result.document.to_bytes();
    assert_eq!(Document::from_bytes(&bytes).unwrap().to_bytes(), bytes);
    assert!(
        crate::layout::layout(&result.document)
            .unwrap()
            .issues
            .is_empty()
    );
    result
}

fn fixed_buck() -> Document {
    let d = Document::from_bytes(BENT_BUCK).unwrap();
    route_batch(
        &d,
        json!([{"op":"setNetRoute","netId":"ground","route":{
            "points":[[0,5],[12,5],[18,5],[21,5],[25,5],[0,6],[12,6],[18,6],[21,6],[25,6]],
            "edges":[[0,5],[1,6],[2,7],[3,8],[4,9],[5,6],[6,7],[7,8],[8,9]],
            "pins":{"V1.n":0,"D1.a":1,"C1.n":2,"R1.n":3,"VC.n":4,"GND.ref":6}
        }}]),
    )
    .document
}

#[test]
fn fixed_route_reroutes_only_when_stretching_would_hit_the_same_leg() {
    let mut file = json!({
        "version":21,"simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{},"layout":{},"nets":{"a":["A.n","B.p","C.p"]},
        "routes":{"a":{
            "points":[[0,0],[3,0],[3,-4],[-3,-4],[-3,3],[-9,3],[3,3]],
            "edges":[[0,1],[1,2],[2,3],[3,4],[4,5],[4,6]],
            "pins":{"A.n":0,"B.p":5,"C.p":6}
        }}
    });
    for (id, x, y) in [("A", 0, -1), ("B", -9, 4), ("C", 3, 4)] {
        file["parts"][id] =
            json!({"type":"resistor","parameters":{"resistance_ohm":10},"showName":false});
        file["layout"][id] = json!({"x":x,"y":y,"rotation":90});
    }
    let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    let short = route_batch(&d, json!([{"op":"move","id":"A","grid":[-2,-1]}]));
    assert!(short.receipt.route_changes[0].rerouted_pins.is_empty());
    let mut expected = d.0.routes["a"].clone();
    expected.points[expected.pins["A.n"]] = [-2, 0];
    assert_eq!(short.document.0.routes["a"], expected);

    let direct = json!({"op":"move","id":"A","grid":[-5,-1]});
    for ops in [
        json!([direct]),
        json!([{"op":"move","id":"A","grid":[-5,-2]}, direct]),
    ] {
        let result = route_batch(&d, ops);
        assert_eq!(result.receipt.route_changes[0].rerouted_pins, ["A.n"]);
        let tree = &result.document.0.routes["a"];
        assert_eq!(tree.points, [[-5, 0], [-9, 3], [-5, 3], [3, 3]]);
        assert_eq!(tree.edges, [[0, 2], [1, 2], [2, 3]]);
    }

    // Without C, the entire bent path to B is a single leg.
    let two = route_batch(&d, json!([{"op":"delete","id":"C"}])).document;
    let result = route_batch(&two, json!([direct]));
    assert_eq!(result.receipt.route_changes[0].rerouted_pins, ["A.n"]);
    let tree = &result.document.0.routes["a"];
    assert_eq!(tree.points.len(), 3);
    assert_eq!(tree.points[tree.pins["A.n"]], [-5, 0]);
    assert_eq!(tree.points[tree.pins["B.p"]], [-9, 3]);
}

#[test]
fn fixed_buck_moves_yield_only_blocking_routes_and_undo_together() {
    let buck = Document::from_bytes(BUCK).unwrap();
    let moved = route_batch(&buck, json!([{"op":"move","id":"PWM","grid":[4,0]}])).document;
    for (doc, ops, names) in [
        (
            &buck,
            json!([{"op":"move","id":"C1","grid":[18,6]}]),
            vec!["ground"],
        ),
        (
            &moved,
            json!([
                {"op":"move","id":"C1","grid":[18,3]},
                {"op":"move","id":"C1","grid":[18,6]},
                {"op":"move","id":"PWM","grid":[4,2]}
            ]),
            vec!["ground", "input"],
        ),
    ] {
        let edited = route_batch(doc, ops);
        let receipt = &edited.receipt;
        assert!(receipt.nets.is_empty());
        assert_eq!(edited.document.0.nets, doc.0.nets);
        assert_eq!(receipt.route_changes.len(), names.len());
        for (change, name) in receipt.route_changes.iter().zip(&names) {
            assert!(change.yielded && change.scope.is_none());
            assert_eq!(change.net_id, *name);
            assert_eq!((change.before, change.after), ("fixed", "auto"));
            assert!(change.rerouted_pins.is_empty());
        }
        let reopened = Document::from_bytes(&edited.document.to_bytes()).unwrap();
        assert_eq!(reopened, edited.document);
        let drawing = crate::layout::layout(&reopened).unwrap();
        assert!(drawing.issues.is_empty());
        assert_eq!(drawing.fixed_net_ids.len(), 2 - names.len());
        if names.len() == 1 {
            assert_eq!(reopened.0.routes["input"], doc.0.routes["input"]);
        }
        let restored = undo(
            &reopened,
            &receipt.after_revision,
            &receipt.before_revision,
            doc,
        )
        .unwrap();
        assert_eq!(restored.document.to_bytes(), doc.to_bytes());
        assert!(restored.receipt.route_changes.iter().all(|c| !c.yielded));
    }
    let mixed = route_batch(
        &moved,
        json!([
            {"op":"clearNetRoute","netId":"input"},
            {"op":"move","id":"C1","grid":[18,6]},
            {"op":"move","id":"PWM","grid":[4,2]}
        ]),
    );
    assert_eq!(mixed.receipt.route_changes.len(), 2);
    for c in mixed.receipt.route_changes {
        assert_eq!(c.yielded, c.net_id == "ground");
    }
    let d = fixed_buck();
    let moves = |x, y| {
        serde_json::from_value::<Vec<Operation>>(json!([
            {"op":"move","id":"C1","grid":[18,3]},
            {"op":"move","id":"C1","grid":[x,y]},
            {"op":"move","id":"PWM","grid":[4,4]}
        ]))
        .unwrap()
    };
    let shifted = apply(&d, &d.revision(), &moves(15, 6)).unwrap();
    assert!(shifted.receipt.route_changes[0].yielded);
    assert_eq!(shifted.receipt.route_changes[0].net_id, "ground");
    // Ground must yield even when automatic routing still fails.
    for (x, y, pin, at) in [(15, 1, "C1.n", [480, 64]), (21, 6, "C1.p", [672, 160])] {
        let edited = apply(&d, &d.revision(), &moves(x, y)).unwrap();
        assert_eq!(edited.document.0.nets, d.0.nets);
        let changes = &edited.receipt.route_changes;
        assert_eq!(changes.len(), 1);
        assert!(changes[0].yielded && changes[0].net_id == "ground");
        let drawing = crate::layout::layout(&edited.document).unwrap();
        assert_eq!(drawing.pins[pin].at, at);
        assert!(drawing.issues.iter().any(|issue| {
            issue.code == "routeFailed" && issue.targets.iter().any(|t| t.id == pin)
        }));
        assert!(
            drawing
                .issues
                .iter()
                .all(|issue| issue.code != "routeConflict")
        );
        let restored = undo(
            &edited.document,
            &edited.receipt.after_revision,
            &d.revision(),
            &d,
        )
        .unwrap();
        assert_eq!(restored.document.to_bytes(), d.to_bytes());
    }
}

#[test]
fn folding_and_expanding_buck_reports_the_destination_of_each_yield() {
    let d = Document::from_bytes(BUCK).unwrap();
    let folded = route_batch(
        &d,
        json!([
            {"op":"setShowValue","id":"C1","show":false},
            {"op":"createSubcircuit","ids":["C1","R1"],"name":"Block"}
        ]),
    );
    let block = &folded.document.0.subcircuits["Block"];
    assert_eq!(block.parts["C1"].show_value, Some(false));
    assert_eq!(block.parts["R1"].show_value, None);
    // Between C1 and R1 the block would sit on the ground rail. It goes to
    // the nearest place with room instead, so no fixed tree has to yield.
    let changes = &folded.receipt.route_changes;
    assert_eq!(changes.len(), 2);
    assert!(changes[0].scope.is_none() && !changes[0].yielded);
    assert_eq!((changes[0].before, changes[0].after), ("fixed", "fixed"));
    assert_eq!(changes[1].scope.as_deref(), Some("Block"));
    assert!(!changes[1].yielded);
    assert!(
        folded.document.0.subcircuits["Block"]
            .routes
            .contains_key("ground")
    );

    // With an automatic destination only the incoming tree yields.
    let moved = route_batch(
        &folded.document,
        json!([
            {"op":"move","id":"X1","grid":[12,0]},
            {"op":"clearNetRoute","netId":"ground"}
        ]),
    );
    let expanded = route_batch(
        &moved.document,
        json!([{"op":"expandSubcircuit","id":"X1"}]),
    );
    let changes = &expanded.receipt.route_changes;
    assert_eq!(changes.len(), 1);
    assert!(changes[0].yielded && changes[0].scope.is_none());
    assert_eq!(changes[0].net_id, "ground");
    assert_eq!((changes[0].before, changes[0].after), ("auto", "auto"));
    assert_eq!(
        expanded.document.0.nets["ground"],
        ["GND.ref", "V1.n", "D1.a", "VC.n", "X1_C1.n", "X1_R1.n"]
    );
    assert_eq!(expanded.document.0.routes["input"], d.0.routes["input"]);
    assert_eq!(expanded.document.0.parts["X1_C1"].show_value, Some(false));
    assert_eq!(expanded.document.0.parts["X1_R1"].show_value, None);
}

#[test]
fn moving_q3l_retries_the_other_rail_after_the_obstruction_yields() {
    let d = Document::from_bytes(include_bytes!("../../../../examples/pfc.litzsim")).unwrap();
    for (y, released) in [(12, "neutral"), (19, "ret")] {
        let movement = json!({"op":"move","id":"Q3L","grid":[34,y]});
        let edited = route_batch(&d, json!([movement]));
        let expected = route_batch(
            &d,
            json!([{"op":"clearNetRoute","netId":released}, movement]),
        );
        assert_eq!(edited.document.to_bytes(), expected.document.to_bytes());
        let changes = edited
            .receipt
            .route_changes
            .iter()
            .filter(|c| c.yielded)
            .map(|c| c.net_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(changes, [released]);
    }
}

#[test]
fn fixed_buck_preserves_rail_and_only_searches_the_moved_leg() {
    let d = fixed_buck();
    let up = route_batch(&d, json!([{"op":"move","id":"C1","grid":[18,3]}]));
    assert!(up.receipt.route_changes[0].rerouted_pins.is_empty());
    let tree = &up.document.0.routes["ground"];
    assert_eq!(tree.points[tree.pins["C1.n"]], [18, 4]);
    assert_eq!(tree.edges.len(), 9);
    for op in [
        json!({"op":"move","id":"C1","grid":[17,4]}),
        json!({"op":"rotate","id":"C1"}),
        json!({"op":"mirror","id":"C1","axis":"vertical"}),
    ] {
        let edited = route_batch(&d, json!([op]));
        assert_eq!(edited.receipt.route_changes[0].rerouted_pins, ["C1.n"]);
        assert_eq!(edited.document.inspect().pin_nets, d.inspect().pin_nets);
        let tree = &edited.document.0.routes["ground"];
        // The horizontal rail is unchanged even when the T slides.
        let edges: Vec<_> = tree
            .edges
            .iter()
            .map(|edge| edge.map(|i| tree.points[i]))
            .collect();
        let rail: Vec<_> = edges
            .iter()
            .filter(|[a, b]| a[1] == 6 && b[1] == 6)
            .collect();
        assert_eq!(rail.first().unwrap()[0], [0, 6]);
        assert_eq!(rail.last().unwrap()[1], [25, 6]);
        assert!(rail.windows(2).all(|pair| pair[0][1] == pair[1][0]));
        if op["op"] == "move" {
            assert_eq!(tree.points[tree.pins["C1.n"]], [17, 5]);
            assert!(edges.contains(&[[17, 5], [17, 6]]), "{edges:?}");
            assert_eq!(
                edges.iter().filter(|edge| edge.contains(&[17, 6])).count(),
                3
            );
            assert!(!tree.points.contains(&[18, 6]));
            assert_eq!(tree.edges.len(), 9);
        }
    }
    let slide = route_batch(&d, json!([{"op":"move","id":"GND","grid":[11,7]}]));
    let tree = &slide.document.0.routes["ground"];
    assert_eq!(tree.points[tree.pins["GND.ref"]], [11, 6]);
    assert_eq!(tree.edges.len(), 10);
    assert!(slide.receipt.route_changes[0].rerouted_pins.is_empty());
    let group = route_batch(
        &d,
        json!([
            {"op":"move","id":"C1","grid":[18,6]},
            {"op":"move","id":"C1","grid":[17,4]},
            {"op":"move","id":"R1","grid":[22,4]},
            {"op":"rename","id":"C1","newId":"Cap"}
        ]),
    );
    assert_eq!(
        group.receipt.route_changes[0].rerouted_pins,
        ["Cap.n", "R1.n"]
    );
    assert_eq!(group.document.inspect().pin_nets["Cap.n"], Some("ground"));
    let points = &group.document.0.routes["ground"].points;
    assert!(points.contains(&[17, 6]) && points.contains(&[22, 6]));
    let deleted = route_batch(&group.document, json!([{"op":"delete","id":"Cap"}]));
    assert!(
        !deleted.document.0.routes["ground"]
            .points
            .contains(&[17, 6])
    );

    let ids: Vec<_> = d.0.parts.keys().collect();
    let rotated = route_batch(&d, json!([{"op":"rotateGroup","ids":ids}]));
    let tree = &rotated.document.0.routes["ground"];
    let [x, y] = tree.points[tree.pins["V1.n"]];
    assert!(tree.points.contains(&[x - 1, y + 18]));
    assert!(rotated.receipt.route_changes[0].rerouted_pins.is_empty());
    let mirrored = route_batch(
        &d,
        json!([{"op":"mirrorGroup","axis":"horizontal","ids":ids}]),
    );
    let tree = &mirrored.document.0.routes["ground"];
    let [x, y] = tree.points[tree.pins["V1.n"]];
    assert!(tree.points.contains(&[x - 18, y + 1]));
}

#[test]
fn direct_edits_preserve_the_other_junction_and_require_current_handles() {
    let mut file = route_fixture();
    for (id, x, y) in [("l", -5, 1), ("r", 5, 1), ("m", -5, 7), ("t", 5, 7)] {
        file["layout"][id] = json!({"x":x,"y":y});
    }
    let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    let layout = crate::layout::layout(&d).unwrap();
    let [a, b] = &layout.segments[..] else {
        panic!("expected two automatic rails")
    };
    let shifted = route_batch(
        &d,
        json!([{
            "op":"dragSegment","netId":"a","segment":a,"deltaGrid":-1
        }]),
    );
    assert_eq!(shifted.receipt.route_changes[0].before, "auto");
    assert_eq!(
        shifted.document.0.routes["a"].points,
        [[-5, -1], [5, -1], [-5, 0], [5, 0]]
    );
    assert!(!shifted.document.0.routes.contains_key("b"));
    let join = json!({"op":"connect","a":"l.ref","b":"m.ref",
        "attachA":{"segment":a,"grid":[-2,0]},"attachB":{"segment":b,"grid":[2,6]},
        "viaGrid":[[-2,3],[2,3]]});
    let joined = route_batch(&d, json!([join])).document;
    assert_eq!(joined.0.nets.len(), 1);
    let tree = &joined.0.routes["a"];
    assert_eq!(
        tree.points,
        [
            [-5, 0],
            [-2, 0],
            [5, 0],
            [-2, 3],
            [2, 3],
            [-5, 6],
            [2, 6],
            [5, 6]
        ]
    );
    assert_eq!(
        tree.edges,
        [[0, 1], [1, 2], [1, 3], [3, 4], [4, 6], [5, 6], [6, 7]]
    );

    // The join absorbed b. Old handles must identify what to reselect.
    for (op, location) in [
        (
            json!({"op":"moveJunction","netId":"b","atGrid":[2,6],"toGrid":[3,6]}),
            "[2, 6]",
        ),
        (
            json!({"op":"dragSegment","netId":"b","segment":b,"deltaGrid":1}),
            "[-160, 192]..[160, 192]",
        ),
    ] {
        let ops: Vec<Operation> = serde_json::from_value(json!([join, op])).unwrap();
        let e = apply(&d, &d.revision(), &ops).unwrap_err();
        assert_eq!(e.operation, Some(2));
        assert_eq!(e.reason, Some("unknownNet"));
        assert_eq!(e.path.as_deref(), Some("/nets/b"));
        assert_eq!(e.target_id.as_deref(), Some("b"));
        assert!(e.message.contains(location), "{}", e.message);
        assert!(
            e.hint
                .is_some_and(|h| h.contains("layout") && h.contains("current scope"))
        );
    }

    let drawing = crate::layout::layout(&joined).unwrap();
    let leg = drawing
        .segments
        .iter()
        .find(|s| s.from == [64, 96] && s.to == [64, 192])
        .unwrap();
    let slide = |delta| json!({"op":"dragSegment","netId":"a","segment":leg,"deltaGrid":delta});
    let slid = route_batch(&joined, json!([slide(1)]));
    let mut expected = tree.clone();
    expected.points[4] = [3, 3];
    expected.points[6] = [3, 6];
    assert_eq!(slid.document.0.routes["a"], expected);
    assert!(slid.receipt.nets.is_empty());
    // At the rail end the existing edge already spans the whole stub.
    let end = route_batch(&joined, json!([slide(3)]));
    assert_eq!(
        end.document.0.routes["a"].points[4..],
        [[5, 3], [-5, 6], [5, 6]]
    );

    let handle = drawing
        .segments
        .iter()
        .find(|s| s.from == [-64, 96])
        .unwrap();
    let drag = json!({"op":"dragSegment","netId":"a","segment":handle,"deltaGrid":1});
    let dragged = route_batch(&joined, json!([drag]));
    assert!(dragged.receipt.nets.is_empty());
    assert_eq!(
        dragged.document.0.routes["a"].points[3..5],
        [[-2, 4], [2, 4]]
    );
    let movement = json!({"op":"moveJunction","netId":"a","atGrid":[-2,0],"toGrid":[-1,0]});
    let moved = route_batch(&joined, json!([movement]));
    assert_eq!(
        moved.receipt.route_changes[0].rerouted_pins,
        ["l.ref", "r.ref"]
    );
    let moved_layout = crate::layout::layout(&moved.document).unwrap();
    for (from, to) in [
        ([-160, 0], [-32, 0]),
        ([-32, 0], [160, 0]),
        ([-160, 192], [64, 192]),
        ([64, 192], [160, 192]),
    ] {
        assert!(
            moved_layout
                .segments
                .iter()
                .any(|s| [s.from, s.to] == [from, to] || [s.to, s.from] == [from, to])
        );
    }
    let reject = |doc: &Document, ops: Value| {
        let ops: Vec<Operation> = serde_json::from_value(ops).unwrap();
        let e = apply(doc, &doc.revision(), &ops).unwrap_err();
        assert_eq!(e.operation, Some(ops.len()));
        assert_eq!(e.reason, Some("routeFailed"));
    };
    reject(&joined, json!([drag, drag]));
    reject(&joined, json!([slide(4)]));
    reject(&joined, json!([join]));
    let mut reversed = drag;
    reversed["deltaGrid"] = json!(4);
    reject(&joined, json!([reversed]));
    let mut merged = movement;
    merged["toGrid"] = json!([2, 6]);
    reject(&joined, json!([merged]));
    let mut invalid = join.clone();
    invalid["attachA"] = join["attachB"].clone();
    reject(&d, json!([invalid]));
    invalid = join.clone();
    invalid["attachB"]["grid"] = json!([2, 7]);
    reject(&d, json!([invalid]));
    invalid = join;
    invalid["viaGrid"] = json!([[-2, 3], [-2, 3]]);
    reject(&d, json!([invalid]));
}

#[test]
fn fixed_route_connect_skips_pins_and_jumps_and_breaks_ties_by_normalized_tree() {
    for jump in [false, true] {
        let mut file = route_fixture();
        file["layout"]["l"]["x"] = json!(-5);
        file["layout"]["r"]["x"] = json!(5);
        file["layout"]["free"] = json!({"x":0,"y":-6,"rotation":180});
        if jump {
            file["layout"]["m"]["y"] = json!(3);
            file["layout"]["t"] = json!({"x":0,"y":-3,"rotation":180});
            file["routes"] = json!({"a":{"points":[[-5,0],[5,0]],"edges":[[0,1]],
                "pins":{"l.ref":0,"r.ref":1}}});
        } else {
            file["parts"].as_object_mut().unwrap().remove("t");
            file["layout"].as_object_mut().unwrap().remove("t");
            file["nets"] = json!({"a":["l.ref","m.ref","r.ref"]});
            file["routes"] = json!({"a":{"points":[[-5,0],[0,0],[5,0]],"edges":[[0,1],[1,2]],
                "pins":{"l.ref":0,"m.ref":1,"r.ref":2}}});
        }
        let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
        let edited = route_batch(&d, json!([{"op":"connect","a":"l.ref","b":"free.ref"}])).document;
        // The first rightward search step and the leftward one cost the
        // same. The normalized point list for the left branch sorts first.
        let tree = &edited.0.routes["a"];
        assert_eq!(tree.points[0], [-1, -5]);
        assert!(tree.points.contains(&[-1, 0]));
        if jump {
            let layout = crate::layout::layout(&d).unwrap();
            let edge = layout.segments.iter().find(|s| s.net_id == "a").unwrap();
            let ops: Vec<Operation> = serde_json::from_value(json!([{
                "op":"connect","a":"free.ref","b":"l.ref","attachB":{"segment":edge,"grid":[0,0]}
            }]))
            .unwrap();
            let e = apply(&d, &d.revision(), &ops).unwrap_err();
            assert!(e.message.contains("jump") && e.message.contains("[0, 0]"));
            file["routes"]["b"] = json!({"points":[[0,-2],[0,2]],"edges":[[0,1]],
                "pins":{"t.ref":0,"m.ref":1}});
            let fixed = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
            let ops: Vec<Operation> = serde_json::from_value(json!([
                {"op":"connect","a":"t.ref","b":"l.ref"}
            ]))
            .unwrap();
            for crossing in [&d, &fixed] {
                let error = apply(crossing, &crossing.revision(), &ops).unwrap_err();
                assert_eq!(error.reason, Some("routeFailed"));
                assert!(error.message.contains("net a") && error.message.contains("net b"));
                assert!(error.message.contains("[0, 0]"));
                assert!(error.message.contains("clearNetRoute"));
                assert_eq!(
                    error.message.contains("both a and b"),
                    crossing.0.routes.len() == 2
                );
            }
            assert_eq!(crate::layout::layout(&edited).unwrap().jumps[0].at, [0, 0]);
            assert!(!tree.points.contains(&[0, 0]));
        }
    }
}

#[test]
fn series_insertion_finds_the_nearest_clear_position_without_moving_fixed_wires() {
    for (bytes, scope) in [
        (
            include_bytes!("../../../../examples/pfc.litzsim").as_slice(),
            None,
        ),
        (
            include_bytes!("../../../../examples/pfc-stage.litzsim"),
            Some("PFC"),
        ),
        (
            include_bytes!("../../../../examples/pfc-cllc-system.litzsim"),
            Some("PFC"),
        ),
    ] {
        let d = Document::from_bytes(bytes).unwrap();
        let sheet = |doc: &Document| match scope {
            Some(name) => doc.scoped(name).unwrap(),
            None => doc.clone(),
        };
        let before = sheet(&d);
        for kind in ["ammeter", "currentSensor", "resistor"] {
            let op = Operation::InsertInBranch {
                kind: kind.into(),
                terminals: ["Q2H.s".into(), "Q2L.d".into()],
                from: [864, 288],
                to: [864, 448],
            };
            let edited = apply_in(&d, &d.revision(), &[op], scope).unwrap();
            let id = &edited.receipt.created[0];
            let after = sheet(&edited.document);
            assert_eq!(after.0.routes["neutral"], before.0.routes["neutral"]);
            assert_eq!(after.0.layout[id].y, 11);
            let drawing = crate::layout::layout(&after).unwrap();
            assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
            for (pin, terminal, y) in [("p", "Q2H.s", 320), ("n", "Q2L.d", 384)] {
                let p = &drawing.pins[format!("{id}.{pin}").as_str()];
                assert_eq!(p.at, [864, y]);
                assert_eq!(p.net_id, drawing.pins[terminal].net_id);
            }
            assert_eq!(drawing.pins["Q2H.s"].net_id, Some("sw2"));
            assert!(drawing.pins["Q2L.d"].net_id.is_some());
            assert_ne!(drawing.pins["Q2L.d"].net_id, Some("sw2"));
            if kind != "resistor" {
                let inspect = after.inspect();
                let direction = inspect.measurements[id].measurement;
                assert_eq!((direction.from_pin, direction.to_pin), ("p", Some("n")));
            }
        }
    }

    // At x=10 the body hits gnd. At x=9 and 11 a pin hits it instead.
    let d = Document::from_bytes(include_bytes!(
        "../../../../tests/fixtures/solver/interleaved-buck.litzsim"
    ))
    .unwrap();
    let after = route_batch(
        &d,
        json!([{
            "op":"insertInBranch","type":"ammeter","terminals":["Q1.s","D1.k"],
            "from":[224,288],"to":[416,288]
        }]),
    )
    .document;
    assert_eq!(after.0.layout["AM1"].x, 8);
    assert_eq!(after.0.routes["gnd"], d.0.routes["gnd"]);
    assert!(crate::layout::layout(&after).unwrap().issues.is_empty());
}

#[test]
fn fixed_buck_cuts_keep_file_ids_and_meter_polarity() {
    let d = fixed_buck();
    // A one-grid stub has no other interior position. Only the conflicting half yields.
    let short = Operation::InsertInBranch {
        kind: "ammeter".into(),
        terminals: ["V1.n".into(), "R1.n".into()],
        from: [672, 192],
        to: [672, 160],
    };
    let short = apply(&d, &d.revision(), &[short]).unwrap();
    let change = &short.receipt.route_changes[0];
    assert!(change.yielded);
    assert_eq!(change.net_id, "ground");
    let inspected = short.document.inspect();
    assert_eq!(inspected.pin_nets["AM1.p"], Some("ground"));
    assert_eq!(inspected.pin_nets["AM1.n"], inspected.pin_nets["R1.n"]);
    assert_ne!(inspected.pin_nets["AM1.n"], Some("ground"));
    let cut =
        json!({"op":"removeBranch","terminals":["V1.n","C1.n"],"from":[384,192],"to":[576,192]});
    for (kind, id) in [("ammeter", "AM1"), ("currentSensor", "CS1")] {
        let mut insert = cut.clone();
        insert["op"] = json!("insertInBranch");
        insert["type"] = json!(kind);
        let metered = route_batch(&d, json!([insert])).document;
        let m = metered.inspect();
        let direction = m.measurements[id].measurement;
        assert_eq!((direction.from_pin, direction.to_pin), ("p", Some("n")));
        for (pin, x, net) in [("p", 14, "ground"), ("n", 16, "net1")] {
            let p = format!("{id}.{pin}");
            assert_eq!(m.pin_nets[&p], Some(net));
            assert_eq!(m.pin_positions[&p], [x, 6]);
            assert!(metered.0.routes[net].pins.contains_key(&p));
        }
        assert_eq!(m.pin_nets["V1.n"], Some("ground"));
        assert_eq!(m.pin_nets["C1.n"], Some("net1"));
        if kind == "currentSensor" {
            assert_eq!(m.pin_nets["CS1.out"], None);
        }
        let trimmed = route_batch(
            &metered,
            json!([
                {"op":"removeBranch","terminals":["C1.n","R1.n"],"from":[576,192],"to":[672,192]},
                {"op":"removeBranch","terminals":["C1.n","VC.n"],"from":[672,192],"to":[800,192]}
            ]),
        )
        .document;
        let m = trimmed.inspect();
        assert_eq!(m.pin_nets[&format!("{id}.p")], Some("ground"));
        assert_eq!(m.pin_nets[&format!("{id}.n")], Some("net1"));
        assert_eq!(m.pin_nets["C1.n"], Some("net1"));
        assert_eq!((m.pin_nets["R1.n"], m.pin_nets["VC.n"]), (None, None));
        let direction = m.measurements[id].measurement;
        assert_eq!((direction.from_pin, direction.to_pin), ("p", Some("n")));
    }
    let split = route_batch(
        &d,
        json!([
            cut,
            {"op":"removeBranch","terminals":["V1.n","R1.n"],"from":[576,192],"to":[672,192]}
        ]),
    )
    .document;
    assert_eq!(split.0.nets["ground"], ["GND.ref", "V1.n", "D1.a"]);
    assert_eq!(split.0.nets["net1"], ["R1.n", "VC.n"]);
    assert_eq!(split.inspect().pin_nets["C1.n"], None);
    assert_eq!(split.0.routes.len(), 2);
    for clear in [false, true] {
        let mut ops = vec![];
        if clear {
            ops.push(json!({"op":"clearNetRoute","netId":"net1"}));
        }
        ops.push(json!({"op":"connect","a":"R1.n","b":"V1.n"}));
        let joined = route_batch(&split, json!(ops)).document;
        assert_eq!(joined.0.routes.len(), 1);
        assert_eq!(joined.0.routes["net1"].pins.len(), 5);
        assert!(!joined.0.nets.contains_key("ground"));
    }
    let labeled = route_batch(
        &d,
        json!([cut,
            {"op":"add","type":"label","grid":[7,9]},
            {"op":"add","type":"label","grid":[21,9]},
            {"op":"connect","a":"LABEL1.p","b":"V1.n"},
            {"op":"connect","a":"LABEL2.p","b":"R1.n"}
        ]),
    )
    .document;
    let joined = route_batch(
        &labeled,
        json!([
            {"op":"setParameter","id":"LABEL2","key":"text","value":"LABEL1"},
            {"op":"renameLabelGroup","id":"LABEL1","text":"Return"}
        ]),
    )
    .document;
    assert_eq!(joined.0.routes, labeled.0.routes);
    let m = joined.inspect();
    assert_eq!(m.pin_nets["LABEL1.p"], Some("ground"));
    assert_eq!(m.pin_nets["LABEL2.p"], Some("net1"));
    assert_eq!(m.resolved_pin_nets["V1.n"], m.resolved_pin_nets["R1.n"]);
}

#[test]
fn fixed_route_connects_not_to_synchronous_gate() {
    let d = Document::from_bytes(include_bytes!(
        "../../../../tests/fixtures/solver/synchronous-buck.litzsim"
    ))
    .unwrap();
    let mut ops = operation_schema()["examples"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ops| ops[0]["type"] == "not")
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    ops.insert(
        0,
        json!({"op":"setNetRoute","netId":"gate","route":{
            "points":[[10,12],[15,12]],"edges":[[0,1]],"pins":{"PWM.out":0,"Q1.g":1}
        }}),
    );
    let edited = route_batch(&d, json!(ops)).document;
    let pins = edited.inspect().pin_nets;
    assert_eq!(pins["Q1.g"], Some("gate"));
    assert!(edited.0.routes["gate"].pins.contains_key("NOT1.in"));
    assert_eq!(pins["NOT1.out"], pins["Q2.g"]);
    assert_ne!(pins["NOT1.out"], pins["NOT1.in"]);
}

#[test]
fn fixed_fragment_uses_local_indices_and_only_keeps_whole_trees() {
    let d = fixed_buck();
    let fragment = |ids: &[&str]| {
        let selection: Vec<_> = ids.iter().map(|s| s.to_string()).collect();
        serde_json::to_value(copy(&d, &selection).unwrap()).unwrap()
    };
    let paste = |f: &Value| route_batch(&d, json!([{"op":"paste","fragment":f,"grid":[30,10]}]));
    let mut full = fragment(&["C1", "V1", "D1", "GND", "VC", "R1"]);
    assert_eq!(full["version"], 6);
    let pasted = paste(&full);
    let net = &pasted.receipt.route_changes[0].net_id;
    let tree = &pasted.document.0.routes[net];
    assert_eq!(tree.edges, d.0.routes["ground"].edges);
    assert_eq!(tree.points[0][0], 30);
    assert!(
        tree.pins
            .keys()
            .all(|p| !d.0.routes["ground"].pins.contains_key(p))
    );
    let mut invalid = full.clone();
    let key = full["routes"].as_object().unwrap().keys().next().unwrap();
    invalid["routes"][key]["pins"]["outside.n"] = json!(0);
    let ops = serde_json::from_value::<Vec<Operation>>(json!([{"op":"paste","fragment":invalid}]))
        .unwrap();
    assert_eq!(
        apply(&d, &d.revision(), &ops)
            .unwrap_err()
            .target_id
            .as_deref(),
        Some("outside.n")
    );
    let partial = paste(&fragment(&["C1", "R1"]));
    assert_eq!(partial.document.0.routes, d.0.routes);
    assert_eq!(partial.receipt.notices.len(), 1);
    assert!(
        partial
            .document
            .0
            .nets
            .contains_key(&partial.receipt.notices[0].target_id)
    );
    full["version"] = json!(1);
    full.as_object_mut().unwrap().remove("routes");
    let legacy = paste(&full);
    assert_eq!(legacy.document.0.routes, d.0.routes);
    assert_eq!(legacy.document.0.nets, pasted.document.0.nets);
}

fn failed_pair(d: &Document) -> [String; 2] {
    let drawing = crate::layout::layout(d).unwrap();
    let [issue] = drawing.issues.as_slice() else {
        panic!("{:?}", drawing.issues)
    };
    assert_eq!(issue.code, "routeFailed");
    issue.targets.each_ref().map(|t| t.id.clone())
}

#[test]
fn fixed_prior_failure_survives_a_change_of_routing_root() {
    let mut rc: Value = serde_json::from_slice(RC).unwrap();
    rc["bends"] = json!({"V1.p":{"x":0,"y":2},"R1.p":{"x":2,"y":0}});
    let d = Document::from_bytes(&serde_json::to_vec(&rc).unwrap()).unwrap();
    let output = json!({"op":"setNetRoute","netId":"output","route":{
        "points":[[5,1],[8,1],[12,1]],"edges":[[0,1],[1,2]],"pins":{"R1.n":0,"C1.p":1,"VC.p":2}
    }});
    let fixed = apply(
        &d,
        &d.revision(),
        &[serde_json::from_value(output.clone()).unwrap()],
    )
    .unwrap()
    .document;
    assert_eq!(failed_pair(&fixed), ["R1.p", "V1.p"]);
    let movement = json!({"op":"move","id":"R1","grid":[4,0]});
    for op in [
        movement.clone(),
        json!({"op":"rotate","id":"R1"}),
        json!({"op":"rotateGroup","ids":["R1"]}),
    ] {
        let result = apply(
            &fixed,
            &fixed.revision(),
            &[serde_json::from_value(op).unwrap()],
        )
        .unwrap();
        assert_eq!(failed_pair(&result.document), ["V1.p", "R1.p"]);
    }
    let clear = json!({"op":"clearNetRoute","netId":"input"});
    let repaired = route_batch(&d, json!([output, movement, clear]));
    assert_eq!(
        repaired.document,
        route_batch(&d, json!([output, clear, movement])).document
    );
}

fn buck_gate() -> Value {
    json!({"op":"setNetRoute","netId":"gate","route":{
        "points":[[8,3],[5,4],[8,4]],"edges":[[0,2],[1,2]],"pins":{"PWM.out":1,"Q1.g":0}
    }})
}

#[test]
fn fixed_prior_failure_follows_only_explicit_part_renames() {
    let buck = Document::from_bytes(BENT_BUCK).unwrap();
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op":"move","id":"V1","grid":[0,2]},buck_gate(), rename("V1","V2")
    ]))
    .unwrap();
    let fixed = apply(&buck, &buck.revision(), &ops[..2]).unwrap().document;
    assert_eq!(failed_pair(&fixed), ["Q1.d", "V1.p"]);
    // The partial automatic drawing cannot be frozen by a direct edit.
    let direct: Operation = serde_json::from_value(json!({
        "op":"moveJunction","netId":"input","atGrid":[0,2],"toGrid":[1,2]
    }))
    .unwrap();
    let error = apply(&fixed, &fixed.revision(), &[direct]).unwrap_err();
    assert_eq!(error.reason, Some("routeFailed"));
    assert!(
        error
            .message
            .contains("Incomplete automatic branch input Q1.d")
    );
    assert!(error.message.contains("setNetRoute"));
    let renamed = apply(&buck, &buck.revision(), &ops).unwrap().document;
    assert_eq!(failed_pair(&renamed), ["Q1.d", "V2.p"]);
    assert_eq!(
        renamed,
        apply(&fixed, &fixed.revision(), &ops[2..])
            .unwrap()
            .document
    );

    // A new, isolated V2.p must be rejected without an explicit rename.
    // Changing only the file net ID preserves all terminal components.
    let d = with_parent(&fixed);
    let replace = |sheet: &Document| {
        let op = serde_json::from_value(json!({
            "op":"importSubcircuit","replace":true,"bundle":with_parent(sheet).0.subcircuits,
            "source":{"file":"stage.litzsim","definition":"Parent"}
        }))
        .unwrap();
        apply(&d, &d.revision(), &[op])
    };
    let error = replace(&renamed).unwrap_err();
    assert_eq!(error.reason, Some("routeFailed"));
    assert_eq!(error.target_id.as_deref(), Some("input"));
    assert!(error.message.contains("V2.p"));
    let mut new_net = fixed.clone();
    let pins = new_net.0.nets.remove("input").unwrap();
    new_net.0.nets.insert("other".into(), pins);
    let imported = replace(&new_net)
        .unwrap()
        .document
        .scoped("Parent")
        .unwrap();
    assert_eq!(imported.0.nets, new_net.0.nets);
    assert_eq!(failed_pair(&imported), failed_pair(&fixed));
}

fn with_parent(d: &Document) -> Document {
    let mut body: Value = serde_json::from_slice(&d.to_bytes()).unwrap();
    let file = json!({
        "version":body.as_object_mut().unwrap().remove("version"),
        "simulation":body.as_object_mut().unwrap().remove("simulation"),
        "parts":{}, "nets":{}, "layout":{}, "subcircuits":{"Parent":body}
    });
    Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap()
}

#[test]
fn fixed_singleton_nets_cannot_merge_into_an_isolated_buck_input() {
    let buck = Document::from_bytes(BENT_BUCK).unwrap();
    let mut ops: Vec<Operation> = serde_json::from_value(json!([
        buck_gate(),
        {"op":"disconnect","pin":"V1.p"},
        {"op":"move","id":"V1","grid":[0,2]},
        {"op":"disconnect","pin":"VC.p"},
        {"op":"connect","a":"V1.p","b":"VC.p"},
        {"op":"disconnect","pin":"VC.p"},
        {"op":"connect","a":"Q1.d","b":"V1.p"}
    ]))
    .unwrap();
    let e = apply(&buck, &buck.revision(), &ops).unwrap_err();
    assert_eq!(e.operation, Some(7));
    assert_eq!(e.reason, Some("routeFailed"));
    assert!(e.message.contains("Q1.d") && e.message.contains("V1.p"));

    // V1 covers Q1.d's required bend. Keeping the meter connected leaves
    // a drawn V1.p–VC.p pair, but Q1.d still becomes isolated.
    let metered = apply(&buck, &buck.revision(), &ops[..5]).unwrap().document;
    let single = apply(&metered, &metered.revision(), &ops[5..6])
        .unwrap()
        .document;
    assert_eq!(single.0.nets["net1"], ["V1.p"]);
    let reverse = Operation::Connect {
        a: "V1.p".into(),
        b: "Q1.d".into(),
        via_grid: None,
        attach_a: None,
        attach_b: None,
    };
    for ready in [&single, &metered] {
        assert_eq!(ready.0.nets["input"], ["Q1.d"]);
        let parent = with_parent(ready);
        for (d, scope) in [(ready, None), (&parent, Some("Parent"))] {
            for (op, net) in [(&ops[6], "input"), (&reverse, "net1")] {
                let e = apply_in(d, &d.revision(), std::slice::from_ref(op), scope).unwrap_err();
                assert_eq!(e.reason, Some("routeFailed"));
                assert_eq!(e.target_id.as_deref(), Some(net));
                assert!(e.message.contains("Q1.d"));
            }
        }

        // Replacement has no connect operation to identify the new net.
        let mut merged = ready.clone();
        let pins = merged.0.nets.remove("net1").unwrap();
        merged.0.nets.get_mut("input").unwrap().extend(pins);
        let replace = serde_json::from_value(json!({
            "op":"importSubcircuit","replace":true,"bundle":with_parent(&merged).0.subcircuits,
            "source":{"file":"power.litzsim","definition":"Parent"}
        }))
        .unwrap();
        let e = apply(&parent, &parent.revision(), &[replace]).unwrap_err();
        assert_eq!(e.reason, Some("routeFailed"));
        assert_eq!(e.path.as_deref(), Some("/subcircuits/Parent/nets/input"));
        assert!(e.message.contains("Q1.d"));
    }

    ops.insert(6, Operation::Disconnect { pin: "Q1.d".into() });
    let e = apply(&buck, &buck.revision(), &ops).unwrap_err();
    assert_eq!(e.operation, Some(8));
    assert_eq!(e.reason, Some("routeFailed"));
    ops.remove(6);
    ops[2] = Operation::Move {
        id: "V1".into(),
        grid: [-2, 2],
    };
    let joined = apply(&buck, &buck.revision(), &ops).unwrap().document;
    let drawing = crate::layout::layout(&joined).unwrap();
    assert!(drawing.issues.is_empty());
    let groups = drawing.pin_components();
    assert_eq!(groups["Q1.d"], groups["V1.p"]);
}

#[test]
fn fixed_components_allow_automatic_rc_failure_only_for_movement() {
    let mut rc: Value = serde_json::from_slice(RC).unwrap();
    rc["bends"] = json!({"R1.n":{"x":4,"y":3},"C1.p":{"x":4,"y":1},"VC.p":{"x":10,"y":1}});
    let top = Document::from_bytes(&serde_json::to_vec(&rc).unwrap()).unwrap();
    let nested = with_parent(&top);
    let fix = json!({"op":"setNetRoute","netId":"input","route":{
        "points":[[0,1],[3,1]],"edges":[[0,1]],"pins":{"V1.p":0,"R1.p":1}
    }});
    let movement = json!({"op":"move","id":"R1","grid":[4,3]});
    for (d, scope) in [(&top, None), (&nested, Some("Parent"))] {
        for (batch, pin) in [
            (json!([fix, movement]), "R1.n"),
            (json!([fix, movement, rename("R1", "R2")]), "R2.n"),
            (
                json!([fix,rename("R1","R2"),{"op":"move","id":"R2","grid":[4,3]}]),
                "R2.n",
            ),
            (json!([fix,{"op":"move","id":"R1","grid":[4,2]}]), "R1.n"),
        ] {
            let ops: Vec<Operation> = serde_json::from_value(batch).unwrap();
            let edited = apply_in(d, &d.revision(), &ops, scope).unwrap();
            assert!(edited.receipt.route_changes.iter().all(|c| !c.yielded));
            let result = &edited.document;
            let view = scope.map(|name| result.scoped(name).unwrap());
            let sheet = view.as_ref().unwrap_or(result);
            assert!(sheet.0.routes.contains_key("input"));
            let drawing = crate::layout::layout(sheet).unwrap();
            let groups = drawing.pin_components();
            assert_ne!(groups[pin], groups["VC.p"]);
            assert!(
                drawing
                    .issues
                    .iter()
                    .any(|issue| { issue.code == "routeFailed" && issue.targets[0].id == pin })
            );
            let auto = crate::layout::layout_with_routes(sheet, &BTreeMap::new()).unwrap();
            assert_eq!(json!(drawing.issues), json!(auto.issues));
        }
    }

    // Replacing Parent has no move operation. Verify the actual branches
    // in the two independently opened drawings before testing replacement.
    let fixed = apply(
        &top,
        &top.revision(),
        &[serde_json::from_value(fix).unwrap()],
    )
    .unwrap()
    .document;
    rc["layout"]["R1"]["y"] = json!(3);
    rc["routes"] = json!({"input":{"points":[[0,1],[3,1],[3,3]],"edges":[[0,1],[1,2]],"pins":{"V1.p":0,"R1.p":2}}});
    let moved = Document::from_bytes(&serde_json::to_vec(&rc).unwrap()).unwrap();
    for (d, missing, connected) in [(&fixed, "C1.p", "R1.n"), (&moved, "R1.n", "C1.p")] {
        assert_eq!(failed_pair(d), [missing, connected]);
        let drawing = crate::layout::layout(d).unwrap();
        let touches = |p: &str| {
            drawing
                .segments
                .iter()
                .any(|s| s.net_id == "output" && [s.from, s.to].contains(&drawing.pins[p].at))
        };
        assert!(touches(connected) && touches("VC.p") && !touches(missing));
    }
    let d = with_parent(&fixed);
    let op = serde_json::from_value(json!({"op":"importSubcircuit","replace":true,
        "source":{"file":"rc.litzsim","definition":"Parent"},
        "bundle":with_parent(&moved).0.subcircuits}))
    .unwrap();
    let e = apply(&d, &d.revision(), &[op]).unwrap_err();
    assert_eq!(e.reason, Some("routeFailed"));
    assert_eq!(e.path.as_deref(), Some("/subcircuits/Parent/nets/output"));
    assert!(e.message.contains("R1.n") && e.message.contains("VC.p"));
}

#[test]
fn fixed_components_distinguish_a_new_root_from_an_isolated_terminal() {
    let mut rc: Value = serde_json::from_slice(RC).unwrap();
    rc["parts"]["VM2"] = rc["parts"]["VC"].clone();
    rc["layout"]["VM2"] = json!({"x":6,"y":4});
    rc["layout"]["R1"]["y"] = json!(0);
    rc["routes"] = json!({"output":{"points":[[5,0],[5,1],[8,1],[12,1]],
        "edges":[[0,1],[1,2],[2,3]],"pins":{"R1.n":0,"C1.p":2,"VC.p":3}}});
    let connect = Operation::Connect {
        a: "R1.p".into(),
        b: "VM2.p".into(),
        via_grid: None,
        attach_a: None,
        attach_b: None,
    };
    let movement = Operation::Move {
        id: "VM2".into(),
        grid: [6, -3],
    };
    for bend_y in [0, -2] {
        rc["bends"] = json!({"V1.p":{"x":0,"y":2},"R1.p":{"x":2,"y":0},"VM2.p":{"x":6,"y":bend_y}});
        let d = Document::from_bytes(&serde_json::to_vec(&rc).unwrap()).unwrap();
        // VM2 need only reach R1. V1 was already isolated.
        let edit = |d: &Document, op: &Operation| apply(d, &d.revision(), std::slice::from_ref(op));
        let joined = edit(&d, &connect).unwrap().document;
        assert_eq!(failed_pair(&joined), ["V1.p", "R1.p"]);
        let moved = edit(&joined, &movement);
        let added = edit(&edit(&d, &movement).unwrap().document, &connect);
        if bend_y == 0 {
            let moved = moved.unwrap().document;
            assert_eq!(moved, added.unwrap().document);
            assert_eq!(failed_pair(&moved), ["V1.p", "VM2.p"]);
            for sheet in [&joined, &moved] {
                let drawing = crate::layout::layout(sheet).unwrap();
                let groups = drawing.pin_components();
                assert_eq!(groups["R1.p"], groups["VM2.p"]);
                assert_ne!(groups["R1.p"], groups["V1.p"]);
            }
        } else {
            let moved = moved.unwrap().document;
            assert_eq!(moved.0.routes, joined.0.routes);
            assert_eq!(moved.0.nets, joined.0.nets);
            let drawing = crate::layout::layout(&moved).unwrap();
            let groups = drawing.pin_components();
            assert_ne!(groups["VM2.p"], groups["R1.p"]);
            assert_ne!(groups["VM2.p"], groups["V1.p"]);
            let error = added.unwrap_err();
            assert_eq!(error.reason, Some("routeFailed"));
            assert!(error.message.contains("VM2.p"));
        }
    }
}

#[test]
fn fixed_port_rename_tracks_the_failed_pair_in_every_user() {
    let mut file: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/pfc-stage.litzsim")).unwrap();
    file["bends"] = json!({"Vac.p":{"x":-12,"y":-2}});
    file["routes"] = json!({"neutral":{"points":[[-12,-1],[-5,-1]],"edges":[[0,1]],"pins":{"Vac.n":0,"X2.neutral":1}}});
    file["subcircuits"]["Parent"] = json!({"parts":file["parts"],"nets":file["nets"],"layout":file["layout"],
        "bends":file["bends"],"routes":file["routes"]});
    let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    assert_eq!(failed_pair(&d), ["Vac.p", "X2.ac"]);
    let updated = apply_in(&d, &d.revision(), &[rename("ac", "Line")], Some("PFC"))
        .unwrap()
        .document;
    for user in [&updated, &updated.scoped("Parent").unwrap()] {
        assert_eq!(failed_pair(user), ["Vac.p", "X2.Line"]);
        assert_eq!(user.0.routes, d.0.routes);
    }
}

#[test]
fn fixed_gate_fold_keeps_the_input_bend_and_both_switch_branches() {
    let top = Document::from_bytes(BENT_BUCK).unwrap();
    let nested = with_parent(&top);
    let gate = buck_gate();
    for (original, scope) in [(&top, None), (&nested, Some("Parent"))] {
        let edit = |d: &Document, ops: &[Operation]| {
            apply_in(d, &d.revision(), ops, scope).unwrap().document
        };
        let sheet = |d: &Document| scope.map_or_else(|| d.clone(), |s| d.scoped(s).unwrap());
        // Where the selection was, this block would cover D1 and GND and
        // close the outer branches. It moves aside and keeps gate.
        let blocked: Vec<Operation> = serde_json::from_value(json!([
            gate, {"op":"createSubcircuit","ids":["Q1","PWM","C1"],"name":"Power"}
        ]))
        .unwrap();
        let fixed = edit(original, &[serde_json::from_value(gate.clone()).unwrap()]);
        let folded = edit(original, &blocked);
        assert_eq!(
            folded.scoped("Power").unwrap().0.routes["gate"],
            sheet(&fixed).0.routes["gate"]
        );
        let outer = sheet(&folded);
        assert_ne!(
            outer.0.layout["X1"],
            Placement {
                x: 11,
                y: 3,
                ..Default::default()
            }
        );
        for drawn in [&outer, &folded.scoped("Power").unwrap()] {
            assert!(crate::layout::layout(drawn).unwrap().issues.is_empty());
        }

        for ids in [["Q1", "D1", "L1", "PWM"], ["V1", "C1", "Q1", "PWM"]] {
            let ops: Vec<Operation> = serde_json::from_value(json!([
                gate, {"op":"createSubcircuit","ids":ids,"name":"Power"}
            ]))
            .unwrap();
            let folded = edit(&fixed, &ops[1..]);
            assert_eq!(folded.to_bytes(), edit(original, &ops).to_bytes());
            let body = folded.scoped("Power").unwrap();
            assert_eq!(body.0.routes["gate"], sheet(&fixed).0.routes["gate"]);
            let outer = sheet(&folded);
            let inside = crate::layout::layout(&body).unwrap();
            let outside = crate::layout::layout(&outer).unwrap();
            assert!(inside.issues.is_empty() && outside.issues.is_empty());
            let sw = if ids.contains(&"D1") {
                // The original Q1.d bend is mandatory even after folding.
                assert!(body.0.layout["input"].x < 0);
                assert!(inside.segments.iter().any(|s| s.net_id == "input"
                    && [s.from, s.to].contains(&[0, 2 * crate::layout::GRID_PITCH])));
                if scope.is_none() {
                    // Reintroduce the blocked bend by moving the port or
                    // replacing the definition without its last fixed tree.
                    let movement = Operation::Move {
                        id: "input".into(),
                        grid: [0, 2],
                    };
                    let mut definition =
                        serde_json::to_value(&folded.0.subcircuits["Power"]).unwrap();
                    definition["layout"]["input"]["x"] = json!(0);
                    definition.as_object_mut().unwrap().remove("routes");
                    let replace = serde_json::from_value(json!({
                        "op":"importSubcircuit","replace":true,"bundle":{"Power":definition},
                        "source":{"file":"power.litzsim","definition":"Power"}
                    }))
                    .unwrap();
                    let moved = apply_in(&folded, &folded.revision(), &[movement], Some("Power"))
                        .unwrap()
                        .document
                        .scoped("Power")
                        .unwrap();
                    assert_eq!(moved.0.routes, body.0.routes);
                    assert_eq!(moved.0.nets, body.0.nets);
                    assert_eq!(failed_pair(&moved), ["Q1.d", "input.p"]);
                    let e = apply(&folded, &folded.revision(), &[replace]).unwrap_err();
                    assert_eq!(e.reason, Some("routeFailed"));
                    assert_eq!(e.path.as_deref(), Some("/subcircuits/Power/nets/input"));
                    assert!(e.message.contains("input.p") && e.message.contains("Q1.d"));
                }
                &inside
            } else {
                &outside
            };
            assert!(sw.junctions.iter().any(|j| j.net_id == "sw"));
            for (pin, terminal) in &sw.pins {
                if terminal.net_id == Some("sw") {
                    assert!(
                        sw.segments
                            .iter()
                            .any(|s| s.net_id == "sw" && [s.from, s.to].contains(&terminal.at)),
                        "{pin}"
                    );
                }
            }
        }
    }
}

#[test]
fn fixed_fold_keeps_block_terminals_when_two_ports_land_on_one_row() {
    let resistor = json!({"type":"resistor","parameters":{"resistance_ohm":1000}});
    let capacitor =
        json!({"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}});
    let file = json!({
        "version":FILE_VERSION,"simulation":{"timeStep_s":1e-5,"stopTime_s":0.005},
        "parts":{"RX":resistor,"RY":resistor,"CA":capacitor,"CB":capacitor},
        "nets":{"aa":["CA.p","RX.p"],"bb":["CB.p","RY.p"]},
        "layout":{"RX":{"x":4,"y":0},"RY":{"x":4,"y":4},"CA":{"x":-4,"y":3},"CB":{"x":-8,"y":3}},
        "routes":{
            "aa":{"points":[[-4,2],[-4,0],[3,0]],"edges":[[0,1],[1,2]],"pins":{"CA.p":0,"RX.p":2}},
            "bb":{"points":[[-8,2],[-10,2],[-10,6],[1,6],[1,4],[3,4]],
                  "edges":[[0,1],[1,2],[2,3],[3,4],[4,5]],"pins":{"CB.p":0,"RY.p":5}}
        }
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    let folded = route_batch(
        &doc,
        json!([{"op":"createSubcircuit","name":"P","ids":["RX","RY"]}]),
    )
    .document;
    let body = folded.scoped("P").unwrap();
    assert!(crate::layout::layout(&body).unwrap().issues.is_empty());
    let pins = pin_positions(&folded.0.parts, &folded.0.layout);
    assert!(pins["X1.aa"][1] < pins["X1.bb"][1]);
    route_batch(&folded, json!([{"op":"expandSubcircuit","id":"X1"}]));
}

fn expand_fixed_rc(points: Value, ids: &[&str], edits: Value) -> Document {
    let last = points.as_array().unwrap().len() - 1;
    let edges: Vec<_> = (0..last).map(|i| [i, i + 1]).collect();
    let mut ops = json!([
        {"op":"setNetRoute","netId":"input","route":{"points":points,"edges":edges,"pins":{"V1.p":0,"R1.p":last}}},
        {"op":"createSubcircuit","ids":ids,"name":"Power"}
    ]);
    ops.as_array_mut()
        .unwrap()
        .extend(edits.as_array().unwrap().iter().cloned());
    ops.as_array_mut()
        .unwrap()
        .push(json!({"op":"expandSubcircuit","id":"X1"}));
    route_batch(&Document::from_bytes(RC).unwrap(), ops).document
}

#[test]
fn fixed_expand_respects_moved_block_when_old_site_is_occupied() {
    let doc = expand_fixed_rc(
        json!([[0, 1], [3, 1]]),
        &["R1"],
        json!([
            {"op":"move","id":"X1","grid":[4,-2]},
            {"op":"add","type":"resistor","grid":[4,1]}
        ]),
    );
    let at = doc.0.layout["X1_R1"];
    assert_eq!([at.x, at.y], [4, -2]);
    assert!(doc.0.routes.contains_key("input"));
}

#[test]
fn fixed_expand_checks_the_vacated_site_and_cut_path() {
    let points = json!([[0, 1], [0, -2], [3, -2], [3, 1]]);
    let doc = expand_fixed_rc(
        points.clone(),
        &["V1", "VC"],
        json!([{"op":"add","type":"resistor","grid":[0,2]}]),
    );
    let at = doc.0.layout["X1_V1"];
    assert_eq!([at.x, at.y], [2, 6]);
    for id in ["V1", "R1"] {
        let doc = expand_fixed_rc(
            points.clone(),
            &[id],
            json!([{"op":"add","type":"capacitor","grid":[1,-2]}]),
        );
        assert_eq!(doc.0.routes["input"].points, [[0, 1], [3, 1]]);
    }
}

#[test]
fn fixed_expand_does_not_displace_an_unrelated_wire_at_the_old_site() {
    let doc = expand_fixed_rc(
        json!([[0, 1], [0, -2], [3, -2], [3, 1]]),
        &["V1", "VC"],
        json!([
            {"op":"add","type":"capacitor","grid":[-4,3]},
            {"op":"add","type":"capacitor","grid":[1,3]},
            {"op":"connect","a":"C2.p","b":"C3.p"}
        ]),
    );
    let at = doc.0.layout["X1_V1"];
    assert_eq!([at.x, at.y], [2, 6]);
    let drawing = crate::layout::layout(&doc).unwrap();
    assert!(
        drawing
            .segments
            .iter()
            .any(|s| s.terminals.contains(&"C2.p") && s.from == [-128, 64] && s.to == [32, 64])
    );
}

#[test]
fn fixed_expand_keeps_the_automatic_step_net_connected() {
    let doc = Document::from_bytes(include_bytes!(
        "../../../../examples/control-signals-labels.litzsim"
    ))
    .unwrap();
    let ops = json!([
        {"op":"setNetRoute","netId":"constant","route":{"points":[[1,4],[2,4]],"edges":[[0,1]],"pins":{"CONST1.out":0,"SUM1.in1":1}}},
        {"op":"setNetRoute","netId":"difference1","route":{"points":[[7,2],[7,4],[4,4]],"edges":[[0,1],[1,2]],"pins":{"SUM2.in2":0,"SUM1.out":2}}},
        {"op":"setNetRoute","netId":"scaled","route":{"points":[[11,1],[12,1]],"edges":[[0,1]],"pins":{"GAIN1.out":0,"LIM1.in":1}}},
        {"op":"createSubcircuit","name":"Power","ids":["CONST1","RAMP1","SUM1","STEP1","STEP_TO"]},
        {"op":"expandSubcircuit","id":"X1"}
    ]);
    let expanded = route_batch(&doc, ops).document;
    assert!(expanded.0.routes.contains_key("difference1"));
}

fn check_fixed_roundtrip(doc: &Document, net: &str, ids: &[&str]) -> Document {
    let folded = route_batch(
        doc,
        json!([{"op":"createSubcircuit","name":"Power","ids":ids}]),
    )
    .document;
    let folded = Document::from_bytes(&folded.to_bytes()).unwrap();
    let body = folded.scoped("Power").unwrap();
    assert!(
        crate::layout::layout(&body).unwrap().issues.is_empty(),
        "{ids:?}"
    );
    let expanded = route_batch(&folded, json!([{"op":"expandSubcircuit","id":"X1"}])).document;
    let mut expected = doc.0.routes[net].clone();
    expected.pins = expected
        .pins
        .into_iter()
        .map(|(pin, index)| {
            let part = pin.split_once('.').unwrap().0;
            let name = if ids.contains(&part) {
                format!("X1_{pin}")
            } else {
                pin
            };
            (name, index)
        })
        .collect();
    let pin = expected.pins.keys().next().unwrap();
    let actual = expanded
        .0
        .routes
        .values()
        .find(|tree| tree.pins.contains_key(pin));
    assert_eq!(actual, Some(&expected), "{ids:?}");
    folded
}

#[test]
fn fixed_expand_replays_placement_with_an_external_transfer_expression() {
    let buck = Document::from_bytes(include_bytes!(
        "../../../../examples/buck-s-variables.litzsim"
    ))
    .unwrap();
    let folded = route_batch(
        &buck,
        json!([
            {"op":"setNetRoute","netId":"carrier","route":{
                "points":[[13,15],[14,15]],"edges":[[0,1]],"pins":{"CAR1.out":0,"CMP1.minus":1}
            }},
            {"op":"createSubcircuit","name":"P","ids":["CAR1"]}
        ]),
    )
    .document;
    // Placement replay is only needed when folding displaced the block.
    assert_ne!(folded.0.layout["X1"], buck.0.layout["CAR1"]);
    let expanded = route_batch(&folded, json!([{"op":"expandSubcircuit","id":"X1"}])).document;
    assert_eq!(expanded.0.layout["X1_CAR1"], buck.0.layout["CAR1"]);
    assert_eq!(expanded.0.routes["carrier"].points, [[13, 15], [14, 15]]);
    assert_eq!(
        expanded.0.parts["TF1"].parameters,
        buck.0.parts["TF1"].parameters
    );
}

#[test]
fn fixed_roundtrip_rc() {
    let rc = Document::from_bytes(RC).unwrap();
    let doc = route_batch(
        &rc,
        json!([{"op":"setNetRoute","netId":"input","route":{
        "points":[[0,1],[0,-2],[3,-2],[3,1]],"edges":[[0,1],[1,2],[2,3]],"pins":{"V1.p":0,"R1.p":3}
        }}]),
    )
    .document;
    // Both ends inside, both outside, and either orientation of the cut.
    let parts = ["V1", "R1", "GND", "C1", "VC"];
    for mask in 1..(1 << parts.len()) {
        let ids: Vec<_> = parts
            .iter()
            .enumerate()
            .filter_map(|(i, &id)| (mask & (1 << i) != 0).then_some(id))
            .collect();
        let folded = check_fixed_roundtrip(&doc, "input", &ids);
        if ids == ["V1"] {
            let moved = route_batch(
                &folded,
                json!([{"op":"move","id":"X1","grid":[-8,2]},{"op":"expandSubcircuit","id":"X1"}]),
            )
            .document;
            assert_eq!(moved.0.layout["X1_V1"].x, -8);

            let ops:Vec<Operation>=serde_json::from_value(json!([{"op":"setNetRoute","netId":"input","route":{
                "points":[[0,1],[0,-4],[3,-4],[3,1]],"edges":[[0,1],[1,2],[2,3]],"pins":{"V1.p":0,"input.p":3}
            }}])).unwrap();
            let edited = apply_in(&folded, &folded.revision(), &ops, Some("Power"))
                .unwrap()
                .document;
            let expanded =
                route_batch(&edited, json!([{"op":"expandSubcircuit","id":"X1"}])).document;
            assert_eq!(
                expanded.0.routes["input"].points,
                [[0, -4], [3, -4], [0, 1], [3, 1]]
            );
        }
    }
}

#[test]
fn fixed_roundtrip_pfc() {
    let stage =
        Document::from_bytes(include_bytes!("../../../../examples/pfc-stage.litzsim")).unwrap();
    for points in [
        json!([[-1, -3], [5, -3], [11, -3]]),
        json!([[-1, -3], [0, -3], [0, -5], [5, -5], [5, -3], [11, -3]]),
        json!([[-1, -3], [5, -3], [5, -5], [11, -5], [11, -3]]),
    ] {
        let last = points.as_array().unwrap().len() - 1;
        let edges: Vec<_> = (0..last).map(|i| [i, i + 1]).collect();
        let cdc = points
            .as_array()
            .unwrap()
            .iter()
            .position(|p| *p == json!([5, -3]))
            .unwrap();
        let doc = route_batch(
            &stage,
            json!([{"op":"setNetRoute","netId":"dc","route":{
                "points":points,"edges":edges,"pins":{"X2.dc":0,"Cdc.p":cdc,"Load.p":last}
            }}]),
        )
        .document;
        check_fixed_roundtrip(&doc, "dc", &["Vac", "X2"]);
    }
}

#[test]
fn fixed_pfc_rail_and_automatic_neutral_reach_the_new_ports() {
    let stage =
        Document::from_bytes(include_bytes!("../../../../examples/pfc-stage.litzsim")).unwrap();
    let folded = route_batch(
        &stage,
        json!([
            {"op":"setNetRoute","netId":"ac","route":{
                "points":[[-12,-3],[-5,-3]],"edges":[[0,1]],"pins":{"Vac.p":0,"X2.ac":1}}},
            {"op":"setNetRoute","netId":"ret","route":{
                "points":[[-1,-1],[5,-1],[5,3],[11,-1]],"edges":[[0,1],[1,2],[1,3]],
                "pins":{"Cdc.n":1,"Load.n":3,"GND.ref":2,"X2.ret":0}}},
            {"op":"createSubcircuit","name":"Power","ids":["X2"]}
        ]),
    )
    .document;
    let rail = &folded.0.routes["ret"];
    assert!(rail.pins.contains_key("X1.ret"));
    let outer = crate::layout::layout(&folded).unwrap();
    assert!(
        outer
            .junctions
            .iter()
            .any(|j| j.net_id == "ret" && j.at == outer.pins["Cdc.n"].at)
    );
    let body = folded.scoped("Power").unwrap();
    let inner = crate::layout::layout(&body).unwrap();
    assert!(inner.issues.is_empty());
    for pin in ["neutral.p", "X2.neutral"] {
        assert!(
            inner
                .segments
                .iter()
                .any(|s| s.net_id == "neutral" && [s.from, s.to].contains(&inner.pins[pin].at))
        );
    }
}

#[test]
fn fixed_pwm_fold_preserves_the_crossing_file_net_and_resolved_connections() {
    let mut file: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/digital-pwm-buck.litzsim"
    ))
    .unwrap();
    file["routes"] = json!({
        "feedback":{"points":[[4,14],[4,16],[7,16]],"edges":[[0,1],[1,2]],"pins":{"ERR.in2":0,"ZOH_V.out":2}},
        "gate_high":{"points":[[13,12],[15,12]],"edges":[[0,1]],"pins":{"DPWM1.gateA":0,"Tag_gH_1.p":1}},
        "gate_low":{"points":[[13,14],[15,14]],"edges":[[0,1]],"pins":{"DPWM1.gateB":0,"Tag_gL_1.p":1}},
        "voltage_sense_2":{"points":[[9,16],[11,16]],"edges":[[0,1]],"pins":{"ZOH_V.in":0,"Tag_vout_2.p":1}}
    });
    let original = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    let folded = route_batch(
        &original,
        json!([{
            "op":"createSubcircuit", "name":"Control",
            "ids":["ZOH_V","REF","ERR","PI_V","DPWM1"]
        }]),
    )
    .document;
    let body = folded.scoped("Control").unwrap();
    assert!(crate::layout::layout(&body).unwrap().issues.is_empty());
    assert_eq!(body.0.routes["feedback"], original.0.routes["feedback"]);
    assert_eq!(
        folded.inspect().pin_nets["X1.voltage_sense"],
        Some("voltage_sense_2")
    );
    assert_eq!(
        body.inspect().pin_nets["voltage_sense.p"],
        Some("voltage_sense_2")
    );
    let flat = folded.flatten().unwrap();
    assert!(flat.0.routes.is_empty());
    let expanded = route_batch(&folded, json!([{"op":"expandSubcircuit","id":"X1"}])).document;
    for (doc, prefix) in [(flat.as_ref(), "X1/"), (&expanded, "X1_")] {
        let resolved: BTreeMap<_, _> = doc
            .inspect()
            .resolved_pin_nets
            .into_iter()
            .map(|(pin, net)| {
                (
                    pin.trim_start_matches(prefix).to_string(),
                    net.map(|n| n.trim_start_matches(prefix)),
                )
            })
            .collect();
        assert_eq!(resolved, original.inspect().resolved_pin_nets);
    }
    for (net, tree) in original.0.routes {
        let after = &expanded.0.routes[if net == "feedback" {
            "X1_feedback"
        } else {
            &net
        }];
        assert_eq!(after.points, tree.points);
        assert_eq!(after.edges, tree.edges);
    }
}

#[test]
fn imported_port_changes_repair_every_sheet_and_keep_the_incoming_tree() {
    let mut file: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/pfc-cllc-system.litzsim"
    ))
    .unwrap();
    file["routes"] = json!({
        "ac":{"points":[[-19,-2],[-12,-2]],"edges":[[0,1]],"pins":{"Vac.p":0,"X1.ac":1}},
        "neutral":{"points":[[-19,0],[-12,0]],"edges":[[0,1]],"pins":{"Vac.n":0,"X1.neutral":1}}
    });
    file["subcircuits"]["Parent"] = json!({"parts":file["parts"],"nets":file["nets"],"layout":file["layout"],"routes":file["routes"]});
    let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    let mut pfc = file["subcircuits"]["PFC"].clone();
    pfc["parts"]["ac"]["parameters"]["side"] = json!("top");
    pfc["parts"]["L1"]["showValue"] = json!(false);
    pfc["routes"] =
        json!({"CS1branch":{"points":[[13,5],[15,5]],"edges":[[0,1]],"pins":{"CS1.n":0,"L1.p":1}}});
    let imported = route_batch(
        &d,
        json!([{
            "op":"importSubcircuit", "replace":true,
            "bundle":{"PFC":pfc,"PfcControl":file["subcircuits"]["PfcControl"]},
            "source":{"file":"stage.litzsim","definition":"PFC"}
        }]),
    )
    .document;
    assert_eq!(imported.0.routes, imported.0.subcircuits["Parent"].routes);
    assert_ne!(imported.0.routes, d.0.routes);
    assert_eq!(
        imported.0.subcircuits["PFC"].parts["L1"].show_value,
        Some(false)
    );
    assert!(
        imported.0.subcircuits["PFC"]
            .routes
            .contains_key("CS1branch")
    );
    let op =
        serde_json::from_value(json!({"op":"setParameter","id":"ac","key":"side","value":"left"}))
            .unwrap();
    let edited = apply_in(&imported, &imported.revision(), &[op], Some("PFC"))
        .unwrap()
        .document;
    assert_eq!(edited.0.routes, edited.0.subcircuits["Parent"].routes);
    assert_ne!(edited.0.routes, imported.0.routes);
    Document::from_bytes(&edited.to_bytes()).unwrap();
}

#[test]
fn fixed_label_group_refuses_to_strand_a_second_crossing() {
    let mut file = json!({
        "version":21, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "nets":{"b":["bg.ref","bl.p"],"a":["ag.ref","al.p"]}
    });
    for (net, y) in [("b", 10), ("a", 0)] {
        let (ground, label) = (format!("{net}g"), format!("{net}l"));
        file["parts"][&ground] = json!({"type":"ground","parameters":{},"showName":false});
        file["parts"][&label] = json!({"type":"label","parameters":{"text":"common"}});
        file["layout"][&ground] = json!({"x":0,"y":y+1});
        file["layout"][&label] = json!({"x":12,"y":y-1});
        file["routes"][net] = json!({"points":[[0,y],[12,y]],"edges":[[0,1]],
            "pins":{format!("{net}g.ref"):0,format!("{net}l.p"):1}});
    }
    let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
    for ids in [["ag", "bg"], ["al", "bl"]] {
        let ops = serde_json::from_value::<Vec<Operation>>(json!([{
            "op":"createSubcircuit","name":"Fold","ids":ids
        }]))
        .unwrap();
        let e = apply(&d, &d.revision(), &ops).unwrap_err();
        assert_eq!(e.reason, Some("subcircuitLabelSplit"));
        assert_eq!(e.target_id.as_deref(), Some("b"));
        assert_eq!(e.related_ids, ["bg.ref"]);
        assert!(e.message.contains("common") && e.message.contains("Select"));
    }

    // With one of the two left automatic, its wire comes to the fixed one.
    for (kept, freed) in [("a", "b"), ("b", "a")] {
        for bent in [false, true] {
            let mut file = file.clone();
            file["routes"].as_object_mut().unwrap().remove(freed);
            if bent {
                file["bends"][format!("{freed}g.ref")] = json!({"x":4,"y":5});
            }
            let d = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
            for ids in [["ag", "bg"], ["al", "bl"]] {
                let folded = route_batch(
                    &d,
                    json!([{"op":"createSubcircuit","name":"Fold","ids":ids}]),
                )
                .document;
                let body = folded.scoped("Fold").unwrap();
                let side = if ids[0] == "ag" { &body } else { &folded };
                assert_eq!(side.0.nets.len(), 1);
                assert!(side.0.routes.contains_key(kept));
                assert_eq!(folded.flatten().unwrap().0.connections().nets.len(), 1);
                Document::from_bytes(&folded.to_bytes()).unwrap();
                let expanded =
                    route_batch(&folded, json!([{"op":"expandSubcircuit","id":"X1"}])).document;
                assert_eq!(expanded.0.connections().nets.len(), 1);
            }
        }
    }
}

#[test]
fn ac_target_only_ground_in_common_does_not_join_power_stages() {
    use facts::reach::{links, reaches};
    let mut v: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/buck-ac-sweep.litzsim"))
            .unwrap();
    v.as_object_mut().unwrap().remove("routes");
    v["parts"]["OtherV"] = v["parts"]["V1"].clone();
    v["parts"]["OtherR"] = v["parts"]["R1"].clone();
    v["nets"]["other"] = json!(["OtherV.p", "OtherR.p"]);
    v["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("OtherV.n"), json!("OtherR.n")]);
    let source = Document::from_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
    let circuit = source.numeric().circuit();
    let nets = circuit.connections();
    let graph = links(circuit, &nets, &nets.electrical_nodes(circuit)).unwrap();
    let reachable = |start, cut| {
        circuit
            .parts
            .keys()
            .map(String::as_str)
            .filter(|id| reaches(&graph.edges, start, id, cut))
            .collect::<Vec<_>>()
    };
    assert_eq!(reachable("OtherV", None), ["OtherR", "OtherV"]);
    assert_eq!(reachable("INJ", Some("PWM")), ["ERR", "PI", "ZOH_V"]);
    assert!(reaches(&graph.edges, "INJ", "INJ", None));
    assert!(!reaches(&graph.edges, "INJ", "OtherV", None));
}

#[test]
fn subcircuit_layout_keeps_open_ports_and_states_until_execution() {
    let mut v = json!({
        "version":23, "layout":{}, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "subcircuits":{"Stage":{"layout":{},"parts":{
            "i":{"type":"inputPort","parameters":{"side":"left"}},
            "G":{"type":"gain","parameters":{"gain":2}},
            "B":{"type":"gain","parameters":{"gain":3},"state":"bypassed"},
            "Off":{"type":"constant","parameters":{"value":0},"state":"disabled"}
        },"nets":{"a":["i.p","B.in"],"b":["B.out","G.in"]}}},
        "parts":{"X":{"type":"subcircuit","definition":"Stage","parameters":{}},
                 "C":{"type":"constant","parameters":{"value":1}}},"nets":{}
    });
    let read = |v: &Value| Document::from_bytes(&serde_json::to_vec(v).unwrap()).unwrap();
    let open = read(&v);
    let drawing = open.flatten_for_layout().unwrap();
    assert!(drawing.0.parts.contains_key("X/Off"));
    assert!(drawing.0.parts.contains_key("X/B"));
    // The bypass check runs before the open input check.
    let error = open.flatten().unwrap_err();
    assert_eq!(error.reason, Some("bypassedSignalDriver"));
    assert_eq!(error.target_id.as_deref(), Some("X/B"));
    v["nets"]["input"] = json!(["C.out", "X.i"]);
    let source = read(&v);
    let flat = source.flatten().unwrap();
    assert_eq!(
        flat.0.parts.keys().map(String::as_str).collect::<Vec<_>>(),
        ["C", "X/G"]
    );
    assert_eq!(
        flat.inspect()
            .signal_flow()
            .into_iter()
            .find(|f| f.from == "C.out")
            .unwrap()
            .to,
        ["X/G.in"]
    );
    let reopened = Document::from_bytes(&source.to_bytes()).unwrap();
    assert_eq!(source.revision(), reopened.revision());
    assert_eq!(source.simulation_revision(), reopened.simulation_revision());
}

#[test]
fn run_changes_name_values_and_structure_but_not_the_drawing() {
    let source = json!({
        "version":25, "variables":{"Imax":8, "Gc":"1/(s+1)"},
        "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "subcircuits":{"Stage":{"variables":{"Rload":2},"parts":{
            "p":{"type":"port","parameters":{"side":"left"}},
            "R1":{"type":"resistor","parameters":{"resistance_ohm":"Rload"}}
        },"nets":{"a":["p.p","R1.p"]},"layout":{"R1":{"x":4,"y":0}}}},
        "parts":{
            "X":{"type":"subcircuit","definition":"Stage","parameters":{}},
            "V1":{"type":"dc","parameters":{"voltage_V":5}},
            "R2":{"type":"resistor","parameters":{"resistance_ohm":"Imax"}},
            "GND":{"type":"ground","parameters":{}}
        },
        "nets":{"in":["V1.p","X.p","R2.p"],"gnd":["GND.ref","V1.n","R2.n"]},
        "layout":{"V1":{"x":0,"y":0}}
    });
    let inputs = |v: &Value| {
        let document = Document::from_bytes(&serde_json::to_vec(v).unwrap()).unwrap();
        (document.run_inputs(), document.simulation_revision())
    };
    let (old, old_revision) = inputs(&source);
    let check = |edit: &dyn Fn(&mut Value), expected: Value| {
        let mut edited = source.clone();
        edit(&mut edited);
        let (new, revision) = inputs(&edited);
        let changes = json!(new.changes_since(&old));
        assert_eq!(changes, expected);
        // The header's "circuit changed" notice and this list must agree.
        assert_eq!(revision == old_revision, changes == json!([]));
    };
    check(
        &|v| {
            v["layout"]["V1"] = json!({"x": 20, "y": 8, "rotation": 90});
            v["subcircuits"]["Stage"]["layout"]["R1"]["x"] = json!(12);
            v["subcircuits"]["Stage"]["parts"]["p"]["parameters"]["side"] = json!("right");
            v["parts"]["V1"]["showName"] = json!(false);
            v["parts"]["V1"]["parameters"]["voltage_V"] = json!(5.0);
            v["nets"]["in"] = json!(["R2.p", "X.p", "V1.p"]);
        },
        json!([]),
    );
    check(
        &|v| {
            v["simulation"]["stopTime_s"] = json!(0.002);
            v["variables"]["Imax"] = json!("2*5");
            v["parts"]["V1"]["parameters"]["voltage_V"] = json!(12);
            v["parts"]["X"]["parameters"]["Rload"] = json!(4);
            v["parts"]["R2"]["state"] = json!("disabled");
            v["parts"]["R2"]["record"] = json!({"current": true});
            v["subcircuits"]["Stage"]["variables"]["Rload"] = json!(3);
        },
        json!([
            {"kind":"variable","name":"Imax","from":8,"to":"2*5"},
            {"kind":"state","id":"R2","to":"disabled"},
            {"kind":"recording","id":"R2","from":{},"to":{"current":true}},
            {"kind":"parameter","id":"V1","key":"voltage_V","from":5.0,"to":12.0},
            {"kind":"blockVariable","id":"X","name":"Rload","to":4.0},
            {"kind":"variable","in":"Stage","name":"Rload","from":2,"to":3},
            {"kind":"simulation","key":"stopTime_s","from":0.001,"to":0.002},
        ]),
    );
    check(
        &|v| {
            v["parts"]["R3"] = json!({"type":"resistor","parameters":{"resistance_ohm":1}});
            v["parts"].as_object_mut().unwrap().remove("R2");
            v["nets"] = json!({"in":["V1.p","X.p","R3.p"],"gnd":["GND.ref","V1.n","R3.n"]});
            v["subcircuits"]["Unused"] = json!({"parts":{},"nets":{},"layout":{}});
        },
        json!([
            {"kind":"partRemoved","id":"R2","from":"resistor"},
            {"kind":"partAdded","id":"R3","to":"resistor"},
            {"kind":"wiring"},
            {"kind":"definitionAdded","name":"Unused"},
        ]),
    );
    check(
        &|v| {
            let pins = v["nets"].as_object_mut().unwrap().remove("in").unwrap();
            v["nets"]["bus"] = pins;
        },
        json!([{"kind":"netIds"}]),
    );
    // The format before unlimited limits: only the limit itself differs.
    let mut v25: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/buck-dual-loop.litzsim"
    ))
    .unwrap();
    v25["version"] = json!(25);
    v25["parts"]["PI_V"]["parameters"]["max"] = json!(1);
    let mut v26 = v25.clone();
    v26["version"] = json!(26);
    assert_eq!(
        json!(inputs(&v26).0.changes_since(&inputs(&v25).0)),
        json!([])
    );
    v26["parts"]["PI_V"]["parameters"]["max"] = json!("inf");
    v26["parts"]["PI_V"]["parameters"]["min"] = json!("-inf");
    assert_eq!(
        json!(inputs(&v26).0.changes_since(&inputs(&v25).0)),
        json!([
            {"kind":"parameter","id":"PI_V","key":"max","from":1.0,"to":"inf"},
            {"kind":"parameter","id":"PI_V","key":"min","from":"Imin","to":"-inf"},
        ])
    );
}

#[test]
fn draft_intervals_belong_only_to_the_root() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"fsw":1000});
    source["simulation"]["timeStep_s"] = json!("1/(100*fsw)");
    source["simulation"]["outputStep_s"] = json!("1/(20*fsw)");
    source["subcircuits"] =
        json!({"Stage":{"parts":{},"nets":{},"layout":{},"variables":{"fsw":0}}});
    let doc = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap();
    // The raw body is used for dependency tracking before a scoped view exists.
    let body = doc.0.body("Stage").unwrap();
    assert_eq!(body.references().uses("fsw").count(), 0);
    assert_eq!(doc.0.references().uses("fsw").count(), 2);
    assert_eq!(
        doc.0.simulation.time_step().unwrap_err().path.as_deref(),
        Some("/simulation/timeStep_s")
    );
    assert_eq!(
        doc.0.simulation.output_step().unwrap_err().path.as_deref(),
        Some("/simulation/outputStep_s")
    );
    doc.0.validate_batch_state(true).unwrap();
    doc.numeric().0.validate().unwrap();
}
#[test]
fn dc_current_requires_a_finite_value_and_preserves_expressions() {
    let mut c: Value = serde_json::from_slice(RC).unwrap();
    c["parts"]["V1"] = json!({"type":"dcCurrent","parameters":{}});
    let read = |v: &Value| Document::from_bytes(v.to_string().as_bytes());
    assert!(read(&c).unwrap_err().message.contains("current_A"));
    for bad in [
        json!(false),
        json!("NaN"),
        json!("inf"),
        json!("-inf"),
        json!("1e999"),
    ] {
        c["parts"]["V1"]["parameters"]["current_A"] = bad;
        assert!(read(&c).is_err());
    }
    c["variables"] = json!({"bias":-2});
    c["parts"]["V1"]["parameters"]["current_A"] = json!("bias/2");
    let doc = read(&c).unwrap();
    let reopened = Document::from_bytes(&doc.to_bytes()).unwrap();
    assert_eq!(doc.revision(), reopened.revision());
    let saved: Value = serde_json::from_slice(&reopened.to_bytes()).unwrap();
    assert_eq!(saved["parts"]["V1"]["parameters"]["current_A"], "bias/2");
}
