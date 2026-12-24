//! v28 files whose comparator outputs and even sum inputs moved (#1036). They
//! open with the same connections, values and placements. Only a fixed route on
//! a moved terminal becomes automatic.

use litzsim_core::circuit::{Document, Operation, apply};
use serde_json::{Value, json};

const MOVED_V28: &str = include_str!("../../../tests/fixtures/v28/moved-terminals.litzsim");

fn open(value: &Value) -> Document {
    Document::from_bytes(value.to_string().as_bytes()).unwrap()
}

fn stored(document: &Document) -> Value {
    serde_json::from_slice(&document.to_bytes()).unwrap()
}

#[test]
fn v28_files_only_lose_the_fixed_routes_on_moved_terminals() {
    let (opened, version) = Document::from_bytes_with_version(MOVED_V28.as_bytes()).unwrap();
    assert_eq!(version, Some(28));
    let mut expected: Value = serde_json::from_str(MOVED_V28).unwrap();
    expected["version"] = json!(30);
    for (sheet, net) in [("", "one"), ("", "drive"), ("/subcircuits/Used", "u")] {
        let routes = expected.pointer_mut(&format!("{sheet}/routes")).unwrap();
        assert!(routes.as_object_mut().unwrap().remove(net).is_some());
    }
    // The upper input of a sum and the unused definition keep theirs.
    assert!(expected["routes"]["stay"].is_object());
    assert!(expected["subcircuits"]["Spare"]["routes"]["pass"].is_object());
    assert_eq!(stored(&opened), stored(&open(&expected)));

    let (reopened, version) = Document::from_bytes_with_version(&opened.to_bytes()).unwrap();
    assert_eq!(version, None);
    assert_eq!(reopened, opened);
}

#[test]
fn a_current_file_still_needs_routes_that_end_at_the_terminals() {
    let mut wrong: Value = serde_json::from_str(MOVED_V28).unwrap();
    wrong["version"] = json!(30);
    let error = Document::from_bytes(wrong.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.reason, Some("invalidRoute"), "{error:?}");
}

#[test]
fn parts_copied_before_v29_paste_with_their_connections() {
    let target = open(&json!({
        "version": 30, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {}, "nets": {}, "layout": {}
    }));
    let paste = |version| {
        let fragment = json!({
            "format": "litzsim-fragment", "version": version,
            "parts": {
                "C": {"part": {"type": "comparator", "parameters": {}}, "placement": {"x": 0, "y": 0}},
                "G": {"part": {"type": "gain", "parameters": {"gain": 1}}, "placement": {"x": 6, "y": 3}}
            },
            "nets": [["C.out", "G.in"]],
            "routes": {"0": {"points": [[1, 0], [3, 0], [3, 3], [5, 3]],
                "edges": [[0, 1], [1, 2], [2, 3]], "pins": {"C.out": 0, "G.in": 3}}}
        });
        let ops: Vec<Operation> =
            serde_json::from_value(json!([{"op": "paste", "fragment": fragment}])).unwrap();
        apply(&target, &target.revision(), &ops)
    };
    for version in [2, 3, 4] {
        let pasted = stored(&paste(version).unwrap().document);
        let nets: Vec<_> = pasted["nets"].as_object().unwrap().values().collect();
        assert_eq!(nets, [&json!(["CMP1.out", "GAIN1.in"])], "v{version}");
        let x = |id: &str| pasted["layout"][id]["x"].as_i64().unwrap();
        assert_eq!(x("GAIN1") - x("CMP1"), 6);
        assert!(pasted.get("routes").is_none());
    }
    assert!(paste(5).is_err());
}
