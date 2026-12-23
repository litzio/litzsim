//! The multiply block with one operator per input (#1024).

use litzsim_core::{
    circuit::{Document, Fragment, Operation, apply, copy, step::tuning_copy},
    layout::layout,
    solver::simulate_with_warnings,
};
use serde_json::{Value, json};

const PRODUCTS_V27: &str = include_str!("../../../tests/fixtures/v27/products.litzsim");

fn read(value: &Value) -> Document {
    Document::from_bytes(value.to_string().as_bytes()).unwrap()
}

fn stored(document: &Document) -> Value {
    serde_json::from_slice(&document.to_bytes()).unwrap()
}

fn operations(value: Value) -> Vec<Operation> {
    serde_json::from_value(value).unwrap()
}

/// One product block fed by a constant per input.
fn product(inputs: &str, shape: &str, values: &[f64]) -> Value {
    let mut value = json!({
        "version": 29, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {"P": {"type": "multiply", "record": {"output": true},
            "parameters": {"inputs": inputs, "iconShape": shape}}},
        "nets": {}, "layout": {}
    });
    for (index, sample) in values.iter().enumerate() {
        let source = format!("C{}", index + 1);
        value["parts"][&source] = json!({"type": "constant", "parameters": {"value": sample}});
        value["nets"][&source] = json!([format!("{source}.out"), format!("P.in{}", index + 1)]);
    }
    value
}

fn output(value: &Value) -> (f64, usize) {
    let (wave, warnings) = simulate_with_warnings(&read(value), |_| false).unwrap();
    let column = wave
        .channels()
        .iter()
        .position(|channel| channel.name == "P_out")
        .unwrap();
    assert!(warnings.iter().all(|w| w.code == "divisionByZero"));
    (wave.rows().next().unwrap()[column], warnings.len())
}

#[test]
fn operators_apply_in_input_order_with_the_zero_denominator_rule() {
    for (inputs, values, expected, warnings) in [
        ("**", vec![3.0, 4.0], 12.0, 0),
        ("*/", vec![3.0, 4.0], 0.75, 0),
        ("/*", vec![4.0, 3.0], 0.75, 0),
        ("**/", vec![2.0, 9.0, 4.0], 4.5, 0),
        ("*/*", vec![2.0, 4.0, 9.0], 4.5, 0),
        ("//", vec![4.0, 2.0], 0.125, 0),
        ("|*|/", vec![3.0, 4.0], 0.75, 0),
        ("*", vec![-7.0], -7.0, 0),
        ("/", vec![-8.0], -0.125, 0),
        ("3", vec![2.0, 3.0, 4.0], 24.0, 0),
        // The result is not the quotient of two collected products:
        // 1e200 * 1e200 would overflow before the division.
        ("*/*", vec![1e200, 1e200, 1e200], 1e200, 0),
        ("*/", vec![1.0, 1e-300], 1.0 / 1e-300, 0),
        ("*/", vec![1.0, 0.0], 1e8, 1),
        ("*/", vec![1.0, -0.0], 1e8, 1),
        ("*/", vec![0.0, 0.0], 0.0, 1),
        // One warning for the block, one replacement for each denominator.
        ("*//", vec![3.0, 0.0, 0.0], 3.0 / 1e-8 / 1e-8, 1),
        ("/*", vec![0.0, 5.0], 1.0 / 1e-8 * 5.0, 1),
        // A zero factor is not a zero denominator.
        ("**/", vec![0.0, 5.0, 2.0], 0.0, 0),
    ] {
        for shape in ["round", "rectangular"] {
            assert_eq!(
                output(&product(inputs, shape, &values)),
                (expected, warnings),
                "{inputs} {values:?} {shape}"
            );
        }
    }
}

#[test]
fn output_fed_back_to_a_denominator_is_an_algebraic_loop() {
    let mut value = product("*/", "rectangular", &[1.0]);
    value["nets"]["loop"] = json!(["P.out", "P.in2"]);
    let error = simulate_with_warnings(&read(&value), |_| false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("P"));
}

#[test]
fn v27_multiply_and_divide_open_as_one_block_on_every_sheet() {
    let (opened, version) = Document::from_bytes_with_version(PRODUCTS_V27.as_bytes()).unwrap();
    assert_eq!(version, Some(27));
    // Write every reference out: top level, both used definitions, the unused
    // one, required bends and the pins of a fixed route.
    let mut expected = PRODUCTS_V27.replacen(r#""version": 27"#, r#""version": 29"#, 1);
    for (old, new, count) in [
        (
            r#""type": "multiply", "parameters": {}"#,
            r#""type": "multiply", "parameters": {"inputs": "**", "iconShape": "rectangular"}"#,
            3,
        ),
        (
            r#""type": "divide", "parameters": {}"#,
            r#""type": "multiply", "parameters": {"inputs": "*/", "iconShape": "rectangular"}"#,
            3,
        ),
        (r#""MUL1.a""#, r#""MUL1.in1""#, 2),
        (r#""MUL1.b""#, r#""MUL1.in2""#, 2),
        (r#""DIV1.num""#, r#""DIV1.in1""#, 2),
        (r#""DIV1.den""#, r#""DIV1.in2""#, 1),
        (r#""Square.a""#, r#""Square.in1""#, 1),
        (r#""Square.b""#, r#""Square.in2""#, 1),
        (r#""DIV.num""#, r#""DIV.in1""#, 3),
        (r#""DIV.den""#, r#""DIV.in2""#, 3),
        (r#""MUL.a""#, r#""MUL.in1""#, 1),
        (r#""MUL.b""#, r#""MUL.in2""#, 1),
    ] {
        assert_eq!(expected.matches(old).count(), count, "{old}");
        expected = expected.replace(old, new);
    }
    let expected = Document::from_bytes(expected.as_bytes()).unwrap();
    assert_eq!(stored(&opened), stored(&expected));
    assert_eq!(opened, expected);

    let (reopened, version) = Document::from_bytes_with_version(&opened.to_bytes()).unwrap();
    assert_eq!(version, None);
    assert_eq!(reopened, opened);

    // Where 0.14.0 drew the terminals, with one part rotated and one mirrored.
    let drawing = layout(&opened).unwrap();
    assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
    for (pin, at) in [
        ("MUL1.in1", [9, 3]),
        ("MUL1.in2", [7, 3]),
        ("MUL1.out", [8, 5]),
        ("DIV1.in1", [9, 13]),
        ("DIV1.in2", [9, 15]),
        ("DIV1.out", [7, 14]),
    ] {
        assert_eq!(drawing.pins[pin].at, at.map(|cell| cell * 32), "{pin}");
    }
}

#[test]
fn conversion_never_turns_an_invalid_file_into_a_valid_one() {
    for (old, new, target, message) in [
        // Today's terminal names did not exist in v27.
        (
            r#""MUL1.a", "DIV1"#,
            r#""MUL1.in1", "DIV1"#,
            "MUL1.in1",
            "unknown terminal",
        ),
        (
            r#""MUL1.b", "DIV1.num""#,
            r#""DIV1.num", "DIV1.num""#,
            "DIV1.in1",
            "multiply connected",
        ),
        (
            r#""type": "divide", "parameters": {}, "record""#,
            r#""type": "divide", "parameters": {"inputs": "*/"}, "record""#,
            "DIV",
            "unknown parameter: inputs",
        ),
    ] {
        assert!(PRODUCTS_V27.contains(old), "{old}");
        let error =
            Document::from_bytes(PRODUCTS_V27.replacen(old, new, 1).as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some(target), "{error}");
        assert!(error.message.contains(message), "{error}");
    }

    // The old names are gone from the current format.
    let mut current = product("*/", "rectangular", &[1.0, 2.0]);
    current["nets"]["C2"] = json!(["C2.out", "P.den"]);
    let error = Document::from_bytes(current.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("P.den"));
    current["parts"]["P"] = json!({"type": "divide", "parameters": {}});
    let error = Document::from_bytes(current.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("P"));
    assert!(error.message.contains("unsupported part type"), "{error}");
}

#[test]
fn shape_changes_the_drawing_but_not_the_simulation() {
    let [round, rectangular] =
        ["round", "rectangular"].map(|shape| read(&product("|**", shape, &[2.0, 3.0])));
    assert_eq!(
        round.simulation_revision(),
        rectangular.simulation_revision()
    );
    assert_ne!(round.revision(), rectangular.revision());
    let divided = read(&product("|*/", "round", &[2.0, 3.0]));
    assert_ne!(round.simulation_revision(), divided.simulation_revision());
}

#[test]
fn fragments_copied_before_v28_paste_with_todays_names() {
    let target = read(&json!({
        "version": 29, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {}, "nets": {}, "layout": {}
    }));
    // Copied by 0.14.0: C1 feeds both inputs of DIV1 through a fixed route.
    let old = json!({
        "format": "litzsim-fragment", "version": 2,
        "parts": {
            "C1": {"part": {"type": "constant", "parameters": {"value": 2}}, "placement": {"x": 0, "y": 0}},
            "DIV1": {"part": {"type": "divide", "parameters": {}}, "placement": {"x": 5, "y": 1}},
            "MUL1": {"part": {"type": "multiply", "parameters": {}}, "placement": {"x": 10, "y": 2}}
        },
        "nets": [["C1.out", "DIV1.num", "DIV1.den"], ["DIV1.out", "MUL1.a", "MUL1.b"]],
        "routes": {"0": {"points": [[1, 0], [3, 0], [4, 0], [3, 2], [4, 2]],
            "edges": [[0, 1], [1, 2], [1, 3], [3, 4]],
            "pins": {"C1.out": 0, "DIV1.num": 2, "DIV1.den": 4}}}
    });
    let paste = |fragment: &Value| {
        let ops = operations(json!([{"op": "paste", "fragment": fragment}]));
        apply(&target, &target.revision(), &ops)
    };
    let pasted = paste(&old).unwrap().document;
    let value = stored(&pasted);
    for (id, inputs) in [("MUL1", "*/"), ("MUL2", "**")] {
        assert_eq!(
            value["parts"][id],
            json!({"type": "multiply", "parameters": {"inputs": inputs, "iconShape": "rectangular"}})
        );
        let nets = pasted.inspect().pin_nets;
        assert!(nets.contains_key(format!("{id}.in1").as_str()));
        assert!(nets.contains_key(format!("{id}.in2").as_str()));
    }
    let route = value["routes"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(
        route["pins"],
        json!({"CONST1.out": 0, "MUL1.in1": 2, "MUL1.in2": 4})
    );

    // Today's copy round-trips, and a current fragment may not hold the old type.
    let ids = ["CONST1", "MUL1", "MUL2"].map(String::from);
    let fragment = copy(&pasted, &ids).unwrap();
    assert_eq!(
        Fragment::from_text(&fragment.to_text()).unwrap().to_text(),
        fragment.to_text()
    );
    let again = paste(&serde_json::to_value(&fragment).unwrap()).unwrap();
    assert_eq!(stored(&again.document)["nets"], value["nets"]);
    let mut current = old;
    for version in [4, 5] {
        current["version"] = json!(version);
        assert!(paste(&current).is_err());
    }
}

#[test]
fn adding_a_block_takes_its_first_operators() {
    let blank = read(&json!({
        "version": 29, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {}, "nets": {}, "layout": {}
    }));
    let add = |op: Value| apply(&blank, &blank.revision(), &operations(json!([op])));
    for (op, inputs) in [
        (json!({"op": "add", "type": "multiply"}), "**"),
        (
            json!({"op": "add", "type": "multiply", "inputs": "*/"}),
            "*/",
        ),
    ] {
        let added = add(op).unwrap();
        assert_eq!(added.receipt.created, ["MUL1"]);
        assert_eq!(
            stored(&added.document)["parts"]["MUL1"]["parameters"],
            json!({"inputs": inputs, "iconShape": "rectangular"})
        );
    }
    let invalid = add(json!({"op": "add", "type": "multiply", "inputs": "*+"})).unwrap_err();
    assert_eq!(invalid.reason, Some("inputOperators"));
    assert!(add(json!({"op": "add", "type": "sum", "inputs": "+-"})).is_err());
}

#[test]
fn removing_an_input_needs_it_disconnected_first() {
    let three = read(&product("**/", "rectangular", &[2.0, 3.0, 4.0]));
    let edit = |ops: Value| apply(&three, &three.revision(), &operations(ops));
    let shrink = json!({"op": "setParameter", "id": "P", "key": "inputs", "value": "*/"});
    let refused = edit(json!([shrink])).unwrap_err();
    assert_eq!(refused.target_id.as_deref(), Some("P"));
    assert!(refused.message.contains("P.in3"), "{refused}");
    let shrunk = edit(json!([{"op": "disconnect", "pin": "P.in3"}, shrink])).unwrap();
    assert_eq!(output(&stored(&shrunk.document)).0, 2.0 / 3.0);
}

/// The tuning copy follows sums and gains. A product is neither, also when it
/// carries the same `inputs` setting as a two-input error sum.
#[test]
fn tuning_refuses_a_product_between_the_sensor_and_the_error() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    value.as_object_mut().unwrap().remove("routes");
    tuning_copy::check(&read(&value), "PI_I").unwrap();
    for inputs in ["**", "*/"] {
        let block = json!({"type": "multiply",
            "parameters": {"inputs": inputs, "iconShape": "round"}});
        let mut feedback = value.clone();
        feedback["parts"]["P"] = block.clone();
        feedback["parts"]["ONE"] = json!({"type": "constant", "parameters": {"value": 1}});
        feedback["nets"]["current_feedback"] = json!(["ZOH_I.out", "P.in1"]);
        feedback["nets"]["one"] = json!(["ONE.out", "P.in2"]);
        feedback["nets"]["scaled"] = json!(["P.out", "ERR_I.in2"]);
        let mut error = value.clone();
        error["parts"]["ERR_I"] = block;
        for circuit in [feedback, error] {
            let refused = tuning_copy::check(&read(&circuit), "PI_I").unwrap_err();
            println!("{inputs}: {:?} {:?}", refused.reason, refused.target_id);
            assert!(refused.reason.is_some(), "{refused}");
        }
    }
}
