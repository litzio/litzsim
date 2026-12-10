//! Linked subcircuits: flattening, name scope and scoped edits.
use litzsim_core::circuit::{Document, Error, Operation, apply, apply_in};
use litzsim_core::{solver, waves::Waveform};
use serde_json::{Value, json};

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/subcircuits/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn document(source: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(source).unwrap()).unwrap()
}

fn rejected(source: &Value) -> Error {
    Document::from_bytes(&serde_json::to_vec(source).unwrap()).unwrap_err()
}

fn run(document: &Document) -> Waveform {
    solver::simulate(&document.flatten().unwrap(), || false).unwrap()
}

fn ops(batch: Value) -> Vec<Operation> {
    serde_json::from_value(batch).unwrap()
}

fn edit(document: &Document, scope: Option<&str>, batch: Value) -> Result<Document, Error> {
    apply_in(document, &document.revision(), &ops(batch), scope).map(|done| done.document)
}

/// Sorted expanded part and net IDs with `/` written as `_`.
fn expanded_names(document: &Document, field: &str) -> Vec<String> {
    let flat = document.flat_json().unwrap();
    let mut names: Vec<_> = flat[field].as_object().unwrap().keys().cloned().collect();
    names.sort();
    names.iter().map(|name| name.replace('/', "_")).collect()
}

fn names(document: &Document, field: &str) -> Vec<String> {
    let flat = document.flat_json().unwrap();
    let mut names: Vec<_> = flat[field].as_object().unwrap().keys().cloned().collect();
    names.sort();
    names
}

/// The folded circuit runs the flat reference: same channels (path IDs with
/// `/` written as `_`) and bit-identical samples.
fn assert_same_run(folded: &str, flat: &str) {
    let folded = document(&fixture(folded));
    let flat = document(&fixture(flat));
    // Solver order follows the sorted IDs; the byte comparison below only
    // holds when renaming keeps that order.
    for field in ["parts", "nets"] {
        assert_eq!(
            expanded_names(&folded, field),
            names(&flat, field),
            "{field}"
        );
    }
    let (folded, flat) = (run(&folded), run(&flat));
    let channels = |wave: &Waveform| -> Vec<String> {
        wave.channels()
            .iter()
            .map(|c| c.name.replace('/', "_"))
            .collect()
    };
    assert_eq!(channels(&folded), channels(&flat));
    assert_eq!(folded.rows().len(), flat.rows().len());
    for (index, (a, b)) in folded.rows().zip(flat.rows()).enumerate() {
        let bits = |row: &[f64]| row.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(a), bits(b), "row {index}");
    }
}

#[test]
fn pfc_control_in_one_definition_runs_like_the_flat_circuit() {
    assert_same_run("pfc-control.litzsim", "pfc-control-flat.litzsim");
}

#[test]
fn clocked_control_in_one_definition_runs_like_the_flat_circuit() {
    // The sampler's SOC and the PI's ISR follow the digital PWM inside the block.
    assert_same_run(
        "digital-pwm-regulator.litzsim",
        "digital-pwm-regulator-flat.litzsim",
    );
}

#[test]
fn nested_definitions_with_different_gains_run_like_the_flat_circuit() {
    assert_same_run("nested.litzsim", "nested-flat.litzsim");
    let nested = document(&fixture("nested.litzsim"));
    let instances = serde_json::to_value(nested.instance_info()).unwrap();
    assert_eq!(instances["X1"]["variables"]["kb"], json!(4.0));
    assert_eq!(instances["X1/S1"]["variables"]["k"], json!(2.0));
    assert_eq!(instances["X1/S2"]["variables"]["k"], json!(4.0));
    // The editor hints a block's untouched variables with their evaluated defaults.
    let resolved = serde_json::to_value(nested.evaluated_parameters()).unwrap();
    assert_eq!(
        resolved["resolvedParameters"]["X1"],
        json!({"ka": 2.0, "kb": 4.0})
    );
    // A definition body flattens its own blocks with the file's definitions.
    let drive = nested.scoped("Drive").unwrap().flat_json().unwrap();
    assert_eq!(drive["parts"]["S2/G1"]["parameters"]["gain"], json!(3.0));
    assert_eq!(drive["nets"]["m"], json!(["S1/G1.out", "S2/G1.in"]));
}

#[test]
fn saving_and_reopening_keeps_the_bytes() {
    let original = document(&fixture("nested.litzsim"));
    let saved = original.to_bytes();
    assert_eq!(Document::from_bytes(&saved).unwrap().to_bytes(), saved);
    let edited = edit(
        &original,
        Some("Stage"),
        json!([{"op":"setParameter","id":"G1","key":"gain","value":"2*k"}]),
    )
    .unwrap();
    let saved = edited.to_bytes();
    assert_eq!(Document::from_bytes(&saved).unwrap().to_bytes(), saved);
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        stored["subcircuits"]["Stage"]["parts"]["G1"]["parameters"]["gain"],
        "2*k"
    );
}

/// Definition `Amp` joins its two `sig` labels inside each block only.
fn labelled() -> Value {
    json!({
        "version": 17,
        "subcircuits": {"Amp": {
            "variables": {"k": 1},
            "parts": {
                "in": {"type":"inputPort","parameters":{"side":"left"}},
                "G": {"type":"gain","parameters":{"gain":"k"}},
                "La": {"type":"label","parameters":{"text":"sig"}},
                "Lb": {"type":"label","parameters":{"text":"sig"}},
                "out": {"type":"outputPort","parameters":{"side":"right"}}
            },
            "nets": {"a": ["in.p","G.in"], "b": ["G.out","La.p"], "c": ["Lb.p","out.p"]},
            "layout": {"in":{"x":0,"y":0},"G":{"x":4,"y":0},"La":{"x":8,"y":0},
                "Lb":{"x":12,"y":0},"out":{"x":16,"y":0}}
        }},
        "parts": {
            "One": {"type":"constant","parameters":{"value":1}},
            "Ten": {"type":"constant","parameters":{"value":10}},
            "Five": {"type":"constant","parameters":{"value":5}},
            "X1": {"type":"subcircuit","definition":"Amp","parameters":{"k":2}},
            "X2": {"type":"subcircuit","definition":"Amp","parameters":{"k":3}},
            "Lt": {"type":"label","parameters":{"text":"sig"}},
            "Lu": {"type":"label","parameters":{"text":"sig"}},
            "O1": {"type":"gain","parameters":{"gain":1},"record":{"output":true}},
            "O2": {"type":"gain","parameters":{"gain":1},"record":{"output":true}},
            "O3": {"type":"gain","parameters":{"gain":1},"record":{"output":true}}
        },
        "nets": {
            "one": ["One.out","X1.in"], "ten": ["Ten.out","X2.in"],
            "x1": ["X1.out","O1.in"], "x2": ["X2.out","O2.in"],
            "five": ["Five.out","Lt.p"], "sig": ["Lu.p","O3.in"]
        },
        "layout": {"One":{"x":0,"y":0},"Ten":{"x":0,"y":8},"Five":{"x":0,"y":16},
            "X1":{"x":6,"y":0},"X2":{"x":6,"y":8},"Lt":{"x":4,"y":16},"Lu":{"x":10,"y":16},
            "O1":{"x":14,"y":0},"O2":{"x":14,"y":8},"O3":{"x":14,"y":16}},
        "simulation": {"timeStep_s": 0.001, "stopTime_s": 0.002}
    })
}

#[test]
fn labels_join_only_inside_one_block() {
    let wave = run(&document(&labelled()));
    let last = wave.rows().last().unwrap().to_vec();
    let value = |name: &str| {
        let index = wave.channels().iter().position(|c| c.name == name).unwrap();
        last[index]
    };
    // Shared labels would join X1/G, X2/G and Five onto one net with three drivers.
    assert_eq!(value("O1_out"), 2.0);
    assert_eq!(value("O2_out"), 30.0);
    assert_eq!(value("O3_out"), 5.0);
}

#[test]
fn definitions_see_only_their_own_variables() {
    let mut source = fixture("nested.litzsim");
    source["subcircuits"]["Stage"]["parts"]["G1"]["parameters"]["gain"] = json!("k_total");
    let error = rejected(&source);
    assert!(error.message.contains("k_total"), "{error:?}");
    assert_eq!(
        error.path.as_deref(),
        Some("/subcircuits/Stage/parts/G1/parameters/gain")
    );
    // An instance parameter is evaluated where the block is placed.
    let nested = document(&fixture("nested.litzsim"));
    let error = edit(
        &nested,
        None,
        json!([{"op":"setParameter","id":"X1","key":"kb","value":"ka"}]),
    )
    .unwrap_err();
    assert!(error.message.contains("ka"), "{error:?}");
}

#[test]
fn cyclic_definitions_are_rejected() {
    let mut source = fixture("nested.litzsim");
    source["subcircuits"]["Stage"]["parts"]["Back"] =
        json!({"type":"subcircuit","definition":"Drive","parameters":{}});
    source["subcircuits"]["Stage"]["layout"]["Back"] = json!({"x": 4, "y": 6});
    let error = rejected(&source);
    assert_eq!(error.reason, Some("cycle"));
    assert_eq!(
        error.chain,
        Some(vec!["Drive".into(), "Stage".into(), "Drive".into()])
    );
    let nested = document(&fixture("nested.litzsim"));
    for (scope, definition) in [("Stage", "Stage"), ("Stage", "Drive")] {
        let error = edit(
            &nested,
            Some(scope),
            json!([{"op":"add","type":"subcircuit","definition":definition,"grid":[0, 8]}]),
        )
        .unwrap_err();
        assert_eq!(error.reason, Some("cycle"), "{scope} {definition}");
        assert_eq!(error.path.as_deref(), Some("/subcircuits/Stage"));
    }
}

#[test]
fn ports_are_the_block_terminals() {
    let nested = document(&fixture("nested.litzsim"));
    // A port still wired at a block cannot be deleted.
    let error = edit(&nested, Some("Stage"), json!([{"op":"delete","id":"out"}])).unwrap_err();
    assert_eq!(error.reason, Some("inUse"));
    assert_eq!(
        error.uses,
        ["/subcircuits/Drive/parts/S1", "/subcircuits/Drive/parts/S2"]
    );
    // Renaming a port renames the terminal at every block.
    let renamed = edit(
        &nested,
        Some("Drive"),
        json!([{"op":"rename","id":"p","newId":"plus"}]),
    )
    .unwrap();
    let stored: Value = serde_json::from_slice(&renamed.to_bytes()).unwrap();
    assert_eq!(stored["nets"]["load"], json!(["X1.plus", "R1.p", "C1.p"]));
    // A port no block wires can be deleted.
    let disconnected = edit(&nested, None, json!([{"op":"disconnect","pin":"X1.n"}])).unwrap();
    let deleted = edit(
        &disconnected,
        Some("Drive"),
        json!([{"op":"delete","id":"n"}]),
    )
    .unwrap();
    let stored: Value = serde_json::from_slice(&deleted.to_bytes()).unwrap();
    assert!(stored["subcircuits"]["Drive"]["parts"].get("n").is_none());
    // An electrical port left open is an unconnected pin when the circuit runs.
    let error = disconnected.flatten().unwrap_err();
    assert!(error.message.contains("X1.n"), "{error:?}");
}

#[test]
fn blocks_are_added_and_parameters_return_to_the_default() {
    let nested = document(&fixture("nested.litzsim"));
    let added = apply(
        &nested,
        &nested.revision(),
        &ops(json!([
            {"op":"add","type":"subcircuit","definition":"Stage","grid":[0, 20]},
            {"op":"setParameter","id":"X2","key":"k","value":5},
            {"op":"setParameter","id":"X1","key":"kb","value":null}
        ])),
    )
    .unwrap();
    assert_eq!(added.receipt.created, ["X2"]);
    let stored: Value = serde_json::from_slice(&added.document.to_bytes()).unwrap();
    assert_eq!(
        stored["parts"]["X2"],
        json!({"type":"subcircuit","definition":"Stage","parameters":{"k":5.0}})
    );
    assert_eq!(stored["parts"]["X1"]["parameters"], json!({}));
    let instances = serde_json::to_value(added.document.instance_info()).unwrap();
    assert_eq!(instances["X1/S2"]["variables"]["k"], json!(3.0));
    let error = edit(
        &nested,
        None,
        json!([{"op":"setParameter","id":"X1","key":"gain","value":1}]),
    )
    .unwrap_err();
    assert!(error.message.contains("gain"), "{error:?}");
    let error = edit(
        &nested,
        None,
        json!([{"op":"add","type":"subcircuit","definition":"Missing","grid":[0, 20]}]),
    )
    .unwrap_err();
    assert!(error.message.contains("Missing"), "{error:?}");
}

#[test]
fn block_terminal_names_sit_at_their_terminals() {
    for name in ["nested.litzsim", "pfc-control.litzsim"] {
        let document = document(&fixture(name));
        let drawing =
            serde_json::to_value(litzsim_core::layout::layout(&document).unwrap()).unwrap();
        // A name pushed off its lead clearance lands at a block corner.
        assert_eq!(drawing["issues"], json!([]), "{name}");
        let pins = drawing["pins"].as_object().unwrap();
        let block_pins: Vec<_> = pins
            .iter()
            .filter(|(id, _)| id.starts_with("X1."))
            .collect();
        let labels: Vec<_> = drawing["labels"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|label| label["kind"] == "terminal" && label["partId"] == "X1")
            .collect();
        assert_eq!(labels.len(), block_pins.len(), "{name}");
        for label in labels {
            let bounds = &label["bounds"];
            let center = [0, 1].map(|axis| {
                (bounds["min"][axis].as_i64().unwrap() + bounds["max"][axis].as_i64().unwrap()) / 2
            });
            let distance = |pin: &Value| {
                let at = [0, 1].map(|axis| pin["at"][axis].as_i64().unwrap());
                (at[0] - center[0]).abs() + (at[1] - center[1]).abs()
            };
            let own = distance(&pins[label["terminalId"].as_str().unwrap()]);
            assert!(own <= 40, "{name} {label}");
            for (id, pin) in &block_pins {
                assert!(own <= distance(pin), "{name} {label} nearer {id}");
            }
        }
    }
}
