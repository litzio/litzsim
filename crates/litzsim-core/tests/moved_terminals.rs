//! v28 files whose comparator outputs and even sum inputs moved (#1036).

use litzsim_core::{
    circuit::{Document, Operation, apply},
    layout::layout,
};
use serde_json::{Value, json};

const MOVED_V28: &str = include_str!("../../../tests/fixtures/v28/moved-terminals.litzsim");

fn open(value: &Value) -> Document {
    Document::from_bytes(value.to_string().as_bytes()).unwrap()
}

fn stored(document: &Document) -> Value {
    serde_json::from_slice(&document.to_bytes()).unwrap()
}

fn issues(sheet: &Value) -> Vec<String> {
    let mut alone = sheet.clone();
    alone["version"] = json!(29);
    alone["simulation"] = json!({"timeStep_s": 1, "stopTime_s": 1});
    let document = open(&alone);
    let drawing = layout(&document).unwrap();
    drawing.issues.iter().map(|i| format!("{i:?}")).collect()
}

fn sheet(version: i32, parts: Value, nets: Value, places: Value, routes: Value) -> Value {
    json!({
        "version": version, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": parts, "nets": nets, "layout": places, "routes": routes,
    })
}

fn comparator() -> Value {
    json!({"type": "comparator", "parameters": {}})
}

fn gain() -> Value {
    json!({"type": "gain", "parameters": {"gain": 1}})
}

fn constant() -> Value {
    json!({"type": "constant", "parameters": {"value": 1}})
}

#[test]
fn v28_wires_reach_the_moved_terminals_on_every_sheet() {
    let (opened, version) = Document::from_bytes_with_version(MOVED_V28.as_bytes()).unwrap();
    assert_eq!(version, Some(28));
    let mut expected: Value = serde_json::from_str(MOVED_V28).unwrap();
    expected["version"] = json!(29);
    // Only the wire ends at the moved terminals change. The label stays on its
    // terminal, and the bend stays straight ahead of the output.
    expected["routes"] = json!({
        "drive": {"points": [[8, 2], [9, 2], [9, 4], [11, 4]],
            "edges": [[0, 1], [1, 2], [2, 3]], "pins": {"CMP1.out": 0, "G1.in": 3}},
        "one": {"points": [[1, 10], [3, 10], [3, 9], [5, 9]],
            "edges": [[0, 1], [1, 2], [2, 3]], "pins": {"K1.out": 0, "SUM1.in2": 3}},
    });
    expected["bends"] = json!({"CMP3.out": {"x": 26, "y": 5}});
    expected["layout"]["L1"]["y"] = json!(12);
    expected["subcircuits"]["Used"]["routes"]["u"]["points"] = json!([
        [1, 0],
        [3, 0],
        [5, 0],
        [3, 1],
        [5, 1],
        [3, 3],
        [5, 3],
        [3, 4],
        [5, 4]
    ]);
    // The unused definition had a terminal and a fixed wire where the outputs
    // now end, so everything beyond them moved one grid unit.
    let spare = &mut expected["subcircuits"]["Spare"];
    for (id, x) in [("G1", 4), ("K1", 2), ("G2", 5)] {
        spare["layout"][id]["x"] = json!(x);
    }
    spare["routes"]["pass"]["points"] = json!([[3, 6], [3, 14], [4, 14]]);
    assert_eq!(stored(&opened), stored(&open(&expected)));

    let now = stored(&opened);
    for sheet in [
        &now,
        &now["subcircuits"]["Used"],
        &now["subcircuits"]["Spare"],
    ] {
        assert_eq!(issues(sheet), [""; 0]);
    }
    let (reopened, version) = Document::from_bytes_with_version(&opened.to_bytes()).unwrap();
    assert_eq!(version, None);
    assert_eq!(reopened, opened);
}

#[test]
fn a_fixed_route_keeps_all_but_its_end_in_every_orientation() {
    for turns in 0..4 {
        for mirrored in [false, true] {
            let turn = |[mut x, mut y]: [i32; 2]| {
                for _ in 0..turns {
                    (x, y) = (-y, x);
                }
                [x, if mirrored { -y } else { y }]
            };
            let place = |at| {
                let [x, y] = turn(at);
                let mut place = json!({"x": x, "y": y, "rotation": 90 * turns});
                if mirrored {
                    place["mirror"] = json!("vertical");
                }
                place
            };
            let build = |version, first| {
                let points = [first, [3, 0], [3, 3], [5, 3]].map(turn);
                sheet(
                    version,
                    json!({"C": comparator(), "G": gain()}),
                    json!({"n": ["C.out", "G.in"]}),
                    json!({"C": place([0, 0]), "G": place([6, 3])}),
                    json!({"n": {"points": points, "edges": [[0, 1], [1, 2], [2, 3]],
                        "pins": {"C.out": 0, "G.in": 3}}}),
                )
            };
            let opened = open(&build(28, [1, 0]));
            assert_eq!(opened, open(&build(29, [2, 0])), "{turns} {mirrored}");
            assert_eq!(issues(&stored(&opened)), [""; 0], "{turns} {mirrored}");
        }
    }
}

/// Whatever already stood at the new terminal, nothing else touches it now.
#[test]
fn parts_and_wires_at_the_new_terminal_make_room() {
    let sum = json!({"type": "sum", "parameters": {"inputs": "+-", "iconShape": "rectangular"}});
    for (name, parts, nets, places, routes, moved) in [
        (
            "an open terminal of another part",
            json!({"C": comparator(), "G": gain()}),
            json!({}),
            json!({"C": {"x": 0, "y": 0}, "G": {"x": 3, "y": 0}}),
            json!({}),
            vec![("G", [4, 0])],
        ),
        (
            "the terminal it is connected to",
            json!({"C": comparator(), "G": gain()}),
            json!({"n": ["C.out", "G.in"]}),
            json!({"C": {"x": 0, "y": 0}, "G": {"x": 2, "y": 0}}),
            json!({}),
            vec![("G", [3, 0])],
        ),
        (
            "two comparators facing each other",
            json!({"C": comparator(), "D": comparator()}),
            json!({}),
            json!({"C": {"x": 0, "y": 0}, "D": {"x": 3, "y": 0, "mirror": "horizontal"}}),
            json!({}),
            vec![("D", [5, 0])],
        ),
        (
            // The output now ends between the two parts, and its wire took the
            // only way out of the gain.
            "a wire that no longer fits between the parts",
            json!({"C0": comparator(), "G1": gain()}),
            json!({"n0": ["C0.out", "G1.in"], "n1": ["G1.out", "C0.minus"]}),
            json!({"C0": {"x": 3, "y": 4, "rotation": 90}, "G1": {"x": 6, "y": 4}}),
            json!({}),
            vec![("G1", [7, 4])],
        ),
        (
            "a part below a sum",
            json!({"S": sum, "G": gain()}),
            json!({}),
            json!({"S": {"x": 0, "y": 0}, "G": {"x": 0, "y": 1}}),
            json!({}),
            vec![("G", [0, 2])],
        ),
        (
            "a fixed wire of another net",
            json!({"C": comparator(), "K": constant(), "G": gain()}),
            json!({"n": ["K.out", "G.in"]}),
            json!({"C": {"x": 0, "y": 0}, "K": {"x": 1, "y": -4}, "G": {"x": 4, "y": 4}}),
            json!({"n": {"points": [[2, -4], [2, 4], [3, 4]], "edges": [[0, 1], [1, 2]],
                "pins": {"K.out": 0, "G.in": 2}}}),
            vec![("K", [2, -4]), ("G", [5, 4])],
        ),
    ] {
        let old = sheet(28, parts, nets, places, routes);
        let now = stored(&open(&old));
        assert_eq!(issues(&now), [""; 0], "{name}");
        assert_eq!(now["nets"], old["nets"], "{name}");
        for (id, place) in old["layout"].as_object().unwrap() {
            let to = moved.iter().find(|(moved, _)| moved == id);
            let [x, y] = to.map_or(
                [&place["x"], &place["y"]].map(|n| n.as_i64().unwrap()),
                |m| m.1,
            );
            assert_eq!(now["layout"][id]["x"], x, "{name}: {id}");
            assert_eq!(now["layout"][id]["y"], y, "{name}: {id}");
        }
    }
}

#[test]
fn a_route_that_missed_the_v28_terminal_is_still_refused() {
    let fixture: Value = serde_json::from_str(MOVED_V28).unwrap();
    let mut wrong = fixture.clone();
    // This is where v29 has the terminal.
    wrong["routes"]["drive"]["points"][0] = json!([8, 2]);
    let error = Document::from_bytes(wrong.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.reason, Some("invalidRoute"), "{error:?}");
    // A current file with the old terminal is refused as well.
    let mut wrong = fixture;
    wrong["version"] = json!(29);
    let error = Document::from_bytes(wrong.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.reason, Some("invalidRoute"), "{error:?}");
}

#[test]
fn parts_copied_before_v29_paste_with_wires_at_the_terminals() {
    let target = open(&sheet(
        29,
        json!({"K": constant(), "G": gain()}),
        json!({"n": ["K.out", "G.in"]}),
        json!({"K": {"x": 0, "y": 0}, "G": {"x": 6, "y": 0}}),
        json!({}),
    ));
    let fragment = |version, first| {
        json!({
            "format": "litzsim-fragment", "version": version,
            "parts": {
                "C": {"part": comparator(), "placement": {"x": 0, "y": 0}},
                "G": {"part": gain(), "placement": {"x": 6, "y": 3}}
            },
            "nets": [["C.out", "G.in"]],
            "routes": {"0": {"points": [first, [3, 0], [3, 3], [5, 3]],
                "edges": [[0, 1], [1, 2], [2, 3]], "pins": {"C.out": 0, "G.in": 3}}}
        })
    };
    let paste = |fragment: Value| {
        let ops: Vec<Operation> =
            serde_json::from_value(json!([{"op": "paste", "fragment": fragment, "grid": [0, 10]}]))
                .unwrap();
        apply(&target, &target.revision(), &ops)
    };
    for version in [2, 3, 4] {
        let old = paste(fragment(version, [1, 0])).unwrap().document;
        let new = paste(fragment(5, [2, 0])).unwrap().document;
        assert_eq!(stored(&old), stored(&new), "v{version}");
        assert_eq!(issues(&stored(&old)), [""; 0]);
    }
    assert!(paste(fragment(4, [2, 0])).is_err());
    assert!(paste(fragment(5, [1, 0])).is_err());
}
