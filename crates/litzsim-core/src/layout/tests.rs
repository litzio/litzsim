use super::*;
use crate::circuit::{MirrorAxis, Operation, apply, undo};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn layout(document: &Document) -> Layout<'_> {
    super::layout(document).unwrap()
}

const RC: &[u8] = include_bytes!("../../../../examples/rc.litzsim");
const RLC: &[u8] = include_bytes!("../../../../examples/rlc.litzsim");
const BUCK: &[u8] = include_bytes!("../../../../tests/fixtures/solver/buck.litzsim");

#[test]
fn net_label_tag_keeps_its_terminal_and_rotates_the_text_box() {
    let example = include_bytes!("../../../../examples/control-signals-labels.litzsim");
    let original = Document::from_bytes(example).unwrap();
    let drawing = layout(&original);
    assert_eq!(drawing.pins["STEP_FROM.p"].at, [160, -64]);
    assert_eq!(drawing.pins["STEP_TO.p"].at, [160, 32]);
    assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
    for (net, from, to) in [
        ("step", "STEP1.out", "STEP_FROM.p"),
        ("step_receiver", "STEP_TO.p", "SUM2.in1"),
    ] {
        let segments: Vec<_> = drawing
            .segments
            .iter()
            .filter(|wire| wire.net_id == net)
            .map(|wire| (wire.from, wire.to))
            .collect();
        assert_eq!(segments, [(drawing.pins[from].at, drawing.pins[to].at)]);
    }
    for tag in drawing
        .symbols
        .iter()
        .filter(|symbol| symbol.kind == PartKind::Label)
    {
        let pin = drawing.pins[&format!("{}.p", tag.id)].at;
        for wire in &drawing.segments {
            if let Some(contact) = Rect::between(wire.from, wire.to).intersection(tag.bounds) {
                assert_eq!(contact, Rect::point(pin), "{wire:?}");
            }
        }
    }

    let mut value: Value = serde_json::from_slice(example).unwrap();
    for (rotation, mirror, at, text_rotation, text, width) in [
        // Semibold 16: Step is 35.2 units of glyphs. Hangul is outside the measured font, so
        // each syllable counts one em beside two spaces and an A.
        (0, None, [224, 0], None, "Step", 40),
        (90, None, [192, -32], Some(-90), "긴 라벨 A", 72),
        (180, Some("horizontal"), [224, -64], None, "Step", 40),
        (270, Some("vertical"), [256, -32], Some(-90), "Step", 40),
    ] {
        let mut placement = json!({"x": 7, "y": -1, "rotation": rotation});
        if let Some(mirror) = mirror {
            placement["mirror"] = json!(mirror);
        }
        value["layout"]["STEP_FROM"] = placement;
        value["parts"]["STEP_FROM"]["parameters"]["text"] = json!(text);
        let sample = document(&value);
        let drawing = layout(&sample);
        let tag = drawing
            .symbols
            .iter()
            .find(|symbol| symbol.id == "STEP_FROM")
            .unwrap();
        let caption = drawing
            .labels
            .iter()
            .find(|label| label.part_id == tag.id)
            .unwrap();
        assert_eq!(drawing.pins["STEP_FROM.p"].at, at);
        assert_eq!(caption.rotation, text_rotation);
        assert_eq!(caption.text, text);
        let (length, cross) = if text_rotation.is_some() {
            (1, 0)
        } else {
            (0, 1)
        };
        assert_eq!(
            caption.bounds.max[length] - caption.bounds.min[length],
            width
        );
        assert_eq!(caption.bounds.max[cross] - caption.bounds.min[cross], 22);
        assert_eq!(tag.bounds.max[length] - tag.bounds.min[length], width + 16);
        assert_eq!(tag.bounds.max[cross] - tag.bounds.min[cross], 30);
        assert_eq!(
            tag.bounds.intersection(caption.bounds),
            Some(caption.bounds)
        );
        let [Stroke::Polyline { points, .. }] = tag.strokes.as_slice() else {
            panic!("expected a single tag outline");
        };
        assert_eq!(
            points.as_slice(),
            [
                [0, 17],
                [width as i32 + 8, 17],
                [width as i32 + 16, 32],
                [width as i32 + 8, 47],
                [0, 47],
                [0, 17],
            ]
        );
    }
}

#[test]
fn net_label_tag_is_symmetric_about_its_terminal_in_every_orientation() {
    let example = include_bytes!("../../../../examples/control-signals-labels.litzsim");
    let mut value: Value = serde_json::from_slice(example).unwrap();
    for rotation in [0, 90, 180, 270] {
        for mirror in [None, Some("horizontal"), Some("vertical")] {
            let mut placement = json!({"x": 7, "y": -1, "rotation": rotation});
            if let Some(mirror) = mirror {
                placement["mirror"] = json!(mirror);
            }
            value["layout"]["STEP_FROM"] = placement;
            let sample = document(&value);
            let drawing = layout(&sample);
            let case = format!("rotation {rotation}, mirror {mirror:?}");
            let tag = drawing
                .symbols
                .iter()
                .find(|symbol| symbol.id == "STEP_FROM")
                .unwrap();
            let caption = drawing
                .labels
                .iter()
                .find(|label| label.part_id == tag.id)
                .unwrap();
            let pin = drawing.pins["STEP_FROM.p"].at;
            // The tag runs along one axis from its terminal; the other axis crosses the wire.
            let length = usize::from(caption.rotation.is_some());
            let cross = 1 - length;
            assert_eq!(
                pin[cross] - tag.bounds.min[cross],
                tag.bounds.max[cross] - pin[cross],
                "{case}: outline about the terminal row"
            );
            assert_eq!(
                pin[cross] - caption.bounds.min[cross],
                caption.bounds.max[cross] - pin[cross],
                "{case}: text about the terminal row"
            );
            // The terminal is on the flat end, and the text has the same margin on both
            // sides of the body between the flat end and the shoulder of the point.
            let flat_is_min = pin[length] == tag.bounds.min[length];
            assert!(
                flat_is_min || pin[length] == tag.bounds.max[length],
                "{case}: terminal on the flat end"
            );
            let (near, far) = if flat_is_min {
                (
                    caption.bounds.min[length] - tag.bounds.min[length],
                    tag.bounds.max[length] - 8 - caption.bounds.max[length],
                )
            } else {
                (
                    tag.bounds.max[length] - caption.bounds.max[length],
                    caption.bounds.min[length] - (tag.bounds.min[length] + 8),
                )
            };
            assert_eq!(
                near, far,
                "{case}: text between the flat end and the shoulder"
            );
            // The point of the tag lies on the terminal row as well.
            let [Stroke::Polyline { points, .. }] = tag.strokes.as_slice() else {
                panic!("expected a single tag outline");
            };
            let rows: Vec<_> = points.iter().map(|point| point[1] - 32).collect();
            assert_eq!(rows, [-15, -15, 0, 15, 15, -15], "{case}");
        }
    }
}

/// Before #1035 an open signal output grew an arrow tip that a wire hid again. A signal's
/// direction is now told by the arrowhead at each input alone, so a part draws the same
/// symbol whether its output is wired, open or alone on its net.
#[test]
fn signal_outputs_draw_the_same_symbol_wired_or_open() {
    let original: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/control-signals.litzsim"
    ))
    .unwrap();
    let connected_document = document(&original);
    let connected = layout(&connected_document);
    for (part, net) in [("SUM2", "difference2"), ("GAIN1", "scaled")] {
        let mut circuit = original.clone();
        let output = format!("{part}.out");
        circuit["nets"].as_object_mut().unwrap().remove(net);
        let detached_document = document(&circuit);
        let detached = layout(&detached_document);
        assert_eq!(connected.pins[&output].net_id, Some(net));
        assert_eq!(detached.pins[&output].net_id, None);
        assert_eq!(connected.symbols.len(), detached.symbols.len());
        for (wired, unwired) in connected.symbols.iter().zip(&detached.symbols) {
            assert_eq!(wired.id, unwired.id);
            assert_eq!(wired.bounds, unwired.bounds);
            assert_eq!(
                serde_json::to_value(&wired.strokes).unwrap(),
                serde_json::to_value(&unwired.strokes).unwrap(),
                "{part}: {}",
                wired.id
            );
        }
        // The open output has no head of its own: every head is at an input.
        let open = detached
            .symbols
            .iter()
            .find(|symbol| symbol.id == part)
            .unwrap();
        let heads = open
            .strokes
            .iter()
            .filter(|stroke| matches!(stroke, Stroke::FilledTriangle { .. }))
            .count();
        let inputs = detached
            .pins
            .values()
            .filter(|pin| pin.part_id == part && pin.signal_direction == Some("input"))
            .count();
        assert_eq!(heads, inputs, "{part}");
        assert_eq!(
            serde_json::to_value(
                connected
                    .segments
                    .iter()
                    .filter(|wire| wire.net_id != net)
                    .collect::<Vec<_>>()
            )
            .unwrap(),
            serde_json::to_value(&detached.segments).unwrap(),
        );
        circuit["nets"][net] = json!([output]);
        let singleton_document = document(&circuit);
        let singleton = layout(&singleton_document);
        assert_eq!(singleton.pins[&output].net_id, Some(net));
        assert_eq!(
            serde_json::to_value(&singleton.symbols).unwrap(),
            serde_json::to_value(&connected.symbols).unwrap(),
        );
    }
}

#[test]
fn sum_slots_place_inputs_in_order_on_the_grid() {
    let mut circuit = json!({
        "version": 19, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {"SUM": {"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}}},
        "nets": {}, "layout": {"SUM": {"x": 0, "y": 0}}
    });
    for (inputs, shape, positions) in [
        ("|++", "round", vec![[-32, 0], [0, 32]]),
        ("|+-", "round", vec![[-32, 0], [0, 32]]),
        ("+-", "round", vec![[0, -32], [0, 32]]),
        ("+++", "round", vec![[0, -32], [-32, 0], [0, 32]]),
        ("3", "round", vec![[0, -32], [-32, 0], [0, 32]]),
        // An even number of rectangular slots leaves the output row free.
        ("+-", "rectangular", vec![[-32, -32], [-32, 32]]),
        ("+++", "rectangular", vec![[-32, -32], [-32, 0], [-32, 32]]),
        (
            "++--",
            "rectangular",
            vec![[-32, -64], [-32, -32], [-32, 32], [-32, 64]],
        ),
        (
            "+++---",
            "rectangular",
            vec![
                [-32, -96],
                [-32, -64],
                [-32, -32],
                [-32, 32],
                [-32, 64],
                [-32, 96],
            ],
        ),
        (
            "++|--",
            "rectangular",
            vec![[-32, -64], [-32, -32], [-32, 32], [-32, 64]],
        ),
    ] {
        let parameters = &mut circuit["parts"]["SUM"]["parameters"];
        parameters["inputs"] = json!(inputs);
        parameters["iconShape"] = json!(shape);
        let document = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
        let drawing = layout(&document);
        check_geometry(&document, &drawing);
        assert!(drawing.issues.is_empty(), "{inputs}: {:?}", drawing.issues);
        assert_eq!(drawing.pins.len(), positions.len() + 1);
        assert_eq!(drawing.pins["SUM.out"].at, [32, 0]);
        for (index, at) in positions.into_iter().enumerate() {
            let pin = &drawing.pins[&format!("SUM.in{}", index + 1)];
            assert_eq!(pin.at, at, "{inputs}");
            assert_eq!(pin.signal_direction, Some("input"));
        }
        let round = drawing.symbols[0]
            .strokes
            .iter()
            .any(|stroke| matches!(stroke, Stroke::Circle { .. }));
        assert_eq!(round, shape == "round");
    }
    for inputs in [
        json!(""),
        json!("|||"),
        json!("0"),
        json!("+x"),
        json!("1.5"),
        json!(-3),
        json!(3),
    ] {
        circuit["parts"]["SUM"]["parameters"]["inputs"] = inputs;
        let error = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("SUM"));
        assert!(error.message.starts_with("inputs"));
    }
}

#[test]
fn product_slots_and_operator_marks_follow_the_inputs() {
    let mut circuit = json!({
        "version": 36, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {"MUL": {"type": "multiply", "parameters": {}}},
        "nets": {}, "layout": {"MUL": {"x": 0, "y": 0}}
    });
    for (inputs, shape, positions, divisions) in [
        // Two rectangular inputs keep the output row free, as before v28.
        ("**", "rectangular", vec![[-32, -32], [-32, 32]], 0),
        ("*/", "rectangular", vec![[-32, -32], [-32, 32]], 1),
        (
            "/*/",
            "rectangular",
            vec![[-32, -32], [-32, 0], [-32, 32]],
            2,
        ),
        ("*|/", "rectangular", vec![[-32, -32], [-32, 32]], 1),
        ("|**", "round", vec![[-32, 0], [0, 32]], 0),
        ("|*/", "round", vec![[-32, 0], [0, 32]], 1),
        ("3", "round", vec![[0, -32], [-32, 0], [0, 32]], 0),
    ] {
        circuit["parts"]["MUL"]["parameters"] = json!({"inputs": inputs, "iconShape": shape});
        for rotation in [0, 90, 180, 270] {
            circuit["layout"]["MUL"]["rotation"] = json!(rotation);
            let document = document(&circuit);
            let drawing = layout(&document);
            check_geometry(&document, &drawing);
            assert!(drawing.issues.is_empty(), "{inputs}: {:?}", drawing.issues);
            assert_eq!(drawing.pins.len(), positions.len() + 1);
            if rotation == 0 {
                assert_eq!(drawing.pins["MUL.out"].at, [32, 0]);
                for (index, at) in positions.iter().enumerate() {
                    let pin = &drawing.pins[&format!("MUL.in{}", index + 1)];
                    assert_eq!(pin.at, *at, "{inputs}");
                }
            }
            let strokes = &drawing.symbols[0].strokes;
            let dots: Vec<_> = strokes
                .iter()
                .filter_map(|stroke| match stroke {
                    Stroke::Circle {
                        center,
                        filled: true,
                        ..
                    } => Some(*center),
                    _ => None,
                })
                .collect();
            assert_eq!(dots.len(), 2 * divisions, "{inputs}");
            // One dot stands above the other in every orientation. Strokes are
            // local: a quarter turn draws the local x axis upright.
            let upright = usize::from(rotation % 180 == 0);
            for pair in dots.chunks(2) {
                let gap = [0, 1].map(|axis: usize| (pair[0][axis] - pair[1][axis]).abs());
                assert_eq!(gap[upright], 10, "{inputs} at {rotation}°");
                assert_eq!(gap[1 - upright], 0, "{inputs} at {rotation}°");
            }
            // Only a block that divides marks its inputs; otherwise one × is
            // in the middle.
            let crosses = strokes
                .iter()
                .filter(|stroke| {
                    matches!(stroke, Stroke::Polyline { points, .. } if points.len() == 2
                        && points[0][0] != points[1][0] && points[0][1] != points[1][1])
                })
                .count();
            let multiplied = positions.len() - divisions;
            assert_eq!(crosses, 2 * if divisions == 0 { 1 } else { multiplied });
        }
    }
    for inputs in ["", "|", "0", "*+", "x", "1.5"] {
        circuit["parts"]["MUL"]["parameters"]["inputs"] = json!(inputs);
        let error = Document::from_bytes(circuit.to_string().as_bytes()).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("MUL"));
        assert_eq!(error.reason, Some("inputOperators"));
    }
}

#[test]
fn buck_probe_routes_its_only_terminal_without_overlapping_labels() {
    let document =
        Document::from_bytes(include_bytes!("../../../../examples/buck-probe.litzsim")).unwrap();
    let result = layout(&document);
    check_geometry(&document, &result);
    let pins: Vec<_> = result
        .pins
        .iter()
        .filter(|(_, pin)| pin.part_id == "VP1")
        .collect();
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].0, "VP1.p");
    assert_eq!(pins[0].1.net_id, Some("sw"));
    assert_eq!(pins[0].1.at, [352, 96]);
    let symbol = result
        .symbols
        .iter()
        .find(|symbol| symbol.id == "VP1")
        .unwrap();
    assert_eq!(symbol.meter_mark.as_ref().unwrap().text, "V");
    assert!(
        result
            .labels
            .iter()
            .any(|label| label.part_id == "VP1" && label.text == "VP1")
    );
    assert!(result.issues.is_empty(), "{:?}", result.issues);
}

#[test]
fn integrator_strokes_stay_upright_in_every_orientation() {
    for rotation in [0, 90, 180, 270] {
        for mirror in [None, Some("horizontal"), Some("vertical")] {
            let draw = |mut part: Value, state: Option<&str>| {
                let mut placement = json!({"x": 3, "y": 2, "rotation": rotation});
                if let Some(mirror) = mirror {
                    placement["mirror"] = json!(mirror);
                }
                if let Some(state) = state {
                    part["state"] = json!(state);
                }
                let sample = document(&json!({
                    "version": 27, "parts": {"I": part},
                    "nets": {}, "layout": {"I": placement},
                    "simulation": {"timeStep_s": 0.001, "stopTime_s": 1}
                }));
                serde_json::to_value(&layout(&sample).symbols[0]).unwrap()
            };
            let integrator = |mode: &str, state: Option<&str>| {
                draw(
                    json!({"type": "integrator", "parameters":
                        {"initialValue": 0, "min": 0, "max": 1, "limitMode": mode}}),
                    state,
                )
            };
            let case = format!("rotation {rotation}, mirror {mirror:?}");
            let block = draw(
                json!({"type": "pi", "parameters":
                    {"kp": 1, "ki": 1, "min": 0, "max": 1, "initialIntegral": 0}}),
                None,
            );
            // The strokes that the plain block lacks, turned as the screen does: rotate, then
            // mirror on the sheet axes.
            let shown = |symbol: &Value| -> Vec<Vec<[f64; 2]>> {
                assert_eq!(symbol["bounds"], block["bounds"], "{case}");
                assert_eq!(symbol.get("meterMark"), None, "{case}");
                let plain = block["strokes"].as_array().unwrap();
                let added = symbol["strokes"].as_array().unwrap().iter();
                added
                    .filter(|stroke| !plain.contains(stroke))
                    .map(|stroke| {
                        let points = stroke["points"].as_array().unwrap().iter();
                        points
                            .map(|point| {
                                let [x, y] = [0, 1].map(|axis| point[axis].as_f64().unwrap());
                                let [x, y] = match rotation {
                                    0 => [x, y],
                                    90 => [-y, x],
                                    180 => [-x, -y],
                                    _ => [y, -x],
                                };
                                match mirror {
                                    Some("horizontal") => [-x, y],
                                    Some(_) => [x, -y],
                                    None => [x, y],
                                }
                            })
                            .collect()
                    })
                    .collect()
            };
            let (clamp, wrap) = (integrator("clamp", None), integrator("wrap", None));
            let sign = shown(&clamp);
            assert_eq!(sign.len(), 3, "{case}");
            assert_eq!(sign[0][0], [5.5, -9.5], "{case}: top of the ∫");
            assert_eq!(sign[2][3], [-5.5, 9.5], "{case}: bottom of the ∫");
            let mut waves = shown(&wrap);
            let teeth = waves.pop().unwrap();
            assert_eq!(waves, sign, "{case}");
            assert_eq!(
                teeth,
                [
                    [-13.0, -2.0],
                    [-9.0, -5.0],
                    [-9.0, 5.0],
                    [9.0, -5.0],
                    [9.0, 5.0],
                    [13.0, 2.0]
                ],
                "{case}"
            );
            // Only the ∫ moves off a vertical through line.
            let shift = if rotation % 180 == 0 { 0.0 } else { -7.0 };
            let mut moved = shown(&integrator("wrap", Some("bypassed")));
            assert_eq!(moved.pop().unwrap(), teeth, "{case}: bypassed");
            for (moved, stroke) in moved.iter().flatten().zip(sign.iter().flatten()) {
                assert_eq!(*moved, [stroke[0] + shift, stroke[1]], "{case}: bypassed");
            }
            // Only the sawtooth is thinner than the usual line.
            let widths = |symbol: &Value| -> Vec<Value> {
                let strokes = symbol["strokes"].as_array().unwrap().iter();
                strokes
                    .filter_map(|stroke| stroke.get("width").cloned())
                    .collect()
            };
            assert_eq!(
                (widths(&clamp), widths(&wrap)),
                (vec![], vec![json!(1)]),
                "{case}"
            );
        }
    }
}

/// docs/design-rules.md: the rules every library symbol has to keep.
#[test]
fn every_library_symbol_keeps_the_design_rules() {
    let blank = document(&json!({
        "version": 19, "parts": {}, "nets": {}, "layout": {},
        "simulation": {"timeStep_s": 0.001, "stopTime_s": 1}
    }));
    let (control, switches) = symbols::library_kinds();
    let electrical = [
        "dcCurrent",
        "dc",
        "sine",
        "ground",
        "resistor",
        "variableResistor",
        "inductor",
        "idealTransformer",
        "capacitor",
        "diode",
        "nmos",
        "pwm",
        "ammeter",
        "voltmeter",
        "voltageProbe",
    ];
    for kind in electrical.into_iter().chain(control).chain(switches) {
        let add = Operation::Add {
            definition: None,
            clock_inputs: Default::default(),
            inputs: None,
            kind: kind.into(),
            grid: Some([0, 0]),
        };
        let placed = apply(&blank, &blank.revision(), &[add]).unwrap().document;
        let result = layout(&placed);
        let symbol = &result.symbols[0];
        assert!(result.issues.is_empty(), "{kind}: {:?}", result.issues);
        // The body stays inside the 3 x 3 grid cells around its center.
        let Rect { min, max } = symbol.bounds;
        let park = matches!(
            symbol.kind,
            PartKind::AlphaBetaToDq | PartKind::DqToAlphaBeta
        );
        let phase_pwm = symbol.kind == PartKind::PhaseShiftPwm;
        // Four separate gate rows on the right need two more grid positions.
        let vertical_limit = if phase_pwm { 2 * GRID_PITCH + 10 } else { 48 };
        let bottom = if park {
            assert_eq!(max[1], 2 * GRID_PITCH, "{kind}: theta lead extent");
            let Stroke::Polyline { points, .. } = &symbol.strokes[0] else {
                panic!("{kind}: expected rectangular body");
            };
            i64::from(points.iter().map(|point| point[1]).max().unwrap())
        } else {
            max[1]
        };
        // The comparator's triangle and the logic gates of its size need one more
        // grid unit on the right.
        let output = if matches!(
            symbol.kind,
            PartKind::Comparator | PartKind::And | PartKind::Or | PartKind::Xor
        ) {
            2 * GRID_PITCH
        } else {
            GRID_PITCH
        };
        assert!(
            min[0] >= -48
                && min[1] >= -vertical_limit
                && max[0] <= output.max(48)
                && bottom <= vertical_limit,
            "{kind}: {:?}",
            symbol.bounds
        );
        let pins: Vec<_> = result.pins.values().collect();
        for (id, pin) in &result.pins {
            let [x, y] = pin.at;
            // Terminals are grid points one pitch from the center, on the symbol's edge.
            assert!(
                x % GRID_PITCH == 0 && y % GRID_PITCH == 0,
                "{kind}: {:?}",
                pin.at
            );
            if park && id.ends_with(".theta") {
                assert_eq!(pin.at, [0, 2 * GRID_PITCH], "{kind}: theta");
            } else if phase_pwm {
                assert_eq!(x.abs(), GRID_PITCH, "{kind}: {:?}", pin.at);
                assert!((GRID_PITCH..=2 * GRID_PITCH).contains(&y.abs()));
            } else if id.ends_with(".out") && x == output {
                assert_eq!(y, 0, "{kind}: output row");
            } else {
                assert_eq!(x.abs().max(y.abs()), GRID_PITCH, "{kind}: {:?}", pin.at);
            }
            assert!(
                x == min[0] || x == max[0] || y == min[1] || y == max[1],
                "{kind}"
            );
            // A lead ends at its terminal, so a wire continues it without a bend.
            let [dx, dy] = lead_direction(symbol, pin.at);
            let tip = [pin.at[0] as i32, pin.at[1] as i32];
            let back = [tip[0] - dx.signum() as i32, tip[1] - dy.signum() as i32];
            assert!(
                symbol.strokes.iter().any(|stroke| matches!(stroke,
                Stroke::Polyline { points, .. } if points.windows(2).any(|edge| {
                    let on = |at: [i32; 2]| {
                        let [a, b] = [edge[0], edge[1]];
                        (b[0] - a[0]) * (at[1] - a[1]) == (b[1] - a[1]) * (at[0] - a[0])
                            && at[0] >= a[0].min(b[0]) && at[0] <= a[0].max(b[0])
                            && at[1] >= a[1].min(b[1]) && at[1] <= a[1].max(b[1])
                    };
                    on(tip) && on(back)
                }))),
                "{kind}: no lead ends at {:?}",
                pin.at
            );
            // Signals flow left to right; a control terminal of a power part sits across its body.
            let power = pins.iter().any(|pin| pin.signal_direction.is_none());
            match pin.signal_direction {
                Some("input") if !power => {
                    assert!(x < 0 || y != 0, "{kind}: input at {:?}", pin.at)
                }
                Some("output") if !power => assert_eq!(x, output, "{kind}: output"),
                _ => {}
            }
        }
        // Two terminals never share a grid point.
        for (i, a) in pins.iter().enumerate() {
            for b in &pins[i + 1..] {
                assert_ne!(a.at, b.at, "{kind}");
            }
        }
    }
}

/// A logic block of two inputs can take the place of a comparator. More inputs
/// extend its back by whole rows and keep the margin beyond the outer terminals.
#[test]
fn logic_blocks_have_the_size_of_a_comparator() {
    let bounds = |kind: &str, parameters: Value| {
        let placement = json!({"x": 0, "y": 0});
        let sample = library_sample("P", kind, json!({"parameters": parameters}), &placement);
        layout(&sample).symbols[0].bounds
    };
    let comparator = bounds("comparator", json!({}));
    for kind in ["and", "or", "xor"] {
        for (count, row) in (2..=8).zip([1, 1, 2, 2, 3, 3, 4]) {
            let gate = bounds(kind, json!({"inputCount": count}));
            let extra = (row - 1) * GRID_PITCH;
            let expected = Rect {
                min: [comparator.min[0], comparator.min[1] - extra],
                max: [comparator.max[0], comparator.max[1] + extra],
            };
            assert_eq!(gate, expected, "{kind} with {count} inputs");
        }
    }
}

/// Transformer leads run along the edge of the symbol, so a wire between two
/// terminals on that edge has to go around instead of over them.
#[test]
fn wires_never_run_over_transformer_leads() {
    let mut circuit = json!({
        "version": 36, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
        "parts": {"T": {"type": "idealTransformer", "parameters": {"turnsRatio": 2}}},
        "nets": {}, "layout": {}
    });
    let pins = PartKind::IdealTransformer.definition().pins;
    for (i, a) in pins.iter().enumerate() {
        for b in &pins[i + 1..] {
            circuit["nets"] = json!({"n": [format!("T.{a}"), format!("T.{b}")]});
            for rotation in [0, 90, 180, 270] {
                for mirror in [None, Some("horizontal"), Some("vertical")] {
                    let mut place = json!({"x": 0, "y": 0, "rotation": rotation});
                    if let Some(mirror) = mirror {
                        place["mirror"] = json!(mirror);
                    }
                    circuit["layout"]["T"] = place;
                    let document = document(&circuit);
                    let drawing = layout(&document);
                    let case = format!("{a}-{b} {rotation} {mirror:?}");
                    assert!(drawing.issues.is_empty(), "{case}: {:?}", drawing.issues);
                    assert!(!drawing.segments.is_empty(), "{case}");
                    let symbol = &drawing.symbols[0];
                    for pin in drawing.pins.values() {
                        let toward = lead_direction(symbol, pin.at);
                        let inner = [0, 1].map(|k| pin.at[k] - toward[k].signum());
                        for segment in &drawing.segments {
                            let wire = Rect::between(segment.from, segment.to);
                            let over = wire.intersection(Rect::point(inner));
                            assert!(over.is_none(), "{case}: {:?}", pin.at);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn transform_leads_and_labels_follow_all_orientations() {
    for (kind, id, pins) in [
        (
            "abcToAlphaBeta",
            "ABC",
            &[
                ("a", [-1, -1], "a"),
                ("b", [-1, 0], "b"),
                ("c", [-1, 1], "c"),
                ("alpha", [1, -1], "α"),
                ("beta", [1, 1], "β"),
                ("zero", [1, 0], "0"),
            ][..],
        ),
        (
            "alphaBetaToAbc",
            "ABC",
            &[
                ("alpha", [-1, -1], "α"),
                ("beta", [-1, 1], "β"),
                ("zero", [-1, 0], "0"),
                ("a", [1, -1], "a"),
                ("b", [1, 0], "b"),
                ("c", [1, 1], "c"),
            ][..],
        ),
        (
            "alphaBetaToDq",
            "PARK",
            &[
                ("alpha", [-1, -1], "α"),
                ("beta", [-1, 1], "β"),
                ("theta", [0, 2], "θ"),
                ("d", [1, -1], "d"),
                ("q", [1, 1], "q"),
            ][..],
        ),
        (
            "dqToAlphaBeta",
            "PARK",
            &[
                ("d", [-1, -1], "d"),
                ("q", [-1, 1], "q"),
                ("theta", [0, 2], "θ"),
                ("alpha", [1, -1], "α"),
                ("beta", [1, 1], "β"),
            ][..],
        ),
    ] {
        for rotation in [0, 90, 180, 270] {
            for mirror in [None, Some("horizontal"), Some("vertical")] {
                let parameters = if id == "ABC" {
                    json!({"zeroSequence":"on"})
                } else {
                    json!({})
                };
                let mut position = json!({"x": 0, "y": 0, "rotation": rotation});
                if let Some(mirror) = mirror {
                    position["mirror"] = json!(mirror);
                }
                let placed = document(&json!({
                    "version": 19, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
                    "parts": {id: {"type":kind, "parameters":parameters}}, "nets": {},
                    "layout": {id: position}
                }));
                let result = layout(&placed);
                assert!(
                    result.issues.is_empty(),
                    "{kind} {rotation} {mirror:?}: {:?}",
                    result.issues
                );
                assert_eq!(result.pins.len(), pins.len());
                for &(pin, [x, y], mark) in pins {
                    let terminal = format!("{id}.{pin}");
                    let (x, y) = match rotation {
                        0 => (x, y),
                        90 => (-y, x),
                        180 => (-x, -y),
                        270 => (y, -x),
                        _ => unreachable!(),
                    };
                    let at = [
                        if mirror == Some("horizontal") { -x } else { x },
                        if mirror == Some("vertical") { -y } else { y },
                    ]
                    .map(|n| n * GRID_PITCH);
                    assert_eq!(
                        result.pins[&terminal].at, at,
                        "{terminal} {rotation} {mirror:?}"
                    );
                    let label = result
                        .labels
                        .iter()
                        .find(|label| label.terminal_id.as_ref() == Some(&terminal))
                        .unwrap();
                    assert_eq!(label.text, mark);
                }
            }
        }
    }
}

#[test]
fn angle_unit_stays_beside_the_input_lead_in_every_orientation() {
    for kind in ["sin", "cos"] {
        for rotation in [0, 90, 180, 270] {
            for mirror in [None, Some("horizontal"), Some("vertical")] {
                let mut position = json!({"x": 0, "y": 0, "rotation": rotation});
                if let Some(mirror) = mirror {
                    position["mirror"] = json!(mirror);
                }
                // A long name shares the drawing with the unit.
                let placed = document(&json!({
                    "version": 19, "simulation": {"timeStep_s": 1, "stopTime_s": 1},
                    "parts": {"GRID_ANGLE": {"type": kind, "parameters": {}}}, "nets": {},
                    "layout": {"GRID_ANGLE": position}
                }));
                let result = layout(&placed);
                let case = format!("{kind} {rotation} {mirror:?}");
                assert!(result.issues.is_empty(), "{case}: {:?}", result.issues);
                let label = result
                    .labels
                    .iter()
                    .find(|label| label.terminal_id.as_deref() == Some("GRID_ANGLE.in"))
                    .unwrap();
                assert_eq!(label.text, "rad");
                let Rect { min, max } = label.bounds;
                let tip = result.pins["GRID_ANGLE.in"].at;
                let along = usize::from(tip[0] == 0);
                let across = 1 - along;
                // Beside the lead, on the input's side, and clear of its row.
                assert!(
                    min[across] > 0 || max[across] < 0,
                    "{case}: {min:?} {max:?}"
                );
                let center = (min[along] + max[along]) / 2;
                assert_eq!(center.signum(), tip[along].signum(), "{case}");
                // A wire two grid positions from the center keeps its half-pitch room.
                assert!(
                    min.iter().chain(&max).all(|edge| edge.abs() <= 48),
                    "{case}: {min:?} {max:?}"
                );
            }
        }
    }
}

#[test]
fn symbols_list_the_clock_modes_and_references_validation_accepts() {
    let example = include_bytes!("../../../../examples/digital-pwm-buck.litzsim");
    let sheet = document(&serde_json::from_slice(example).unwrap());
    let result = layout(&sheet);
    let clock = |id: &str| {
        let symbol = result
            .symbols
            .iter()
            .find(|symbol| symbol.id == id)
            .unwrap();
        serde_json::to_value(&symbol.clock).unwrap()
    };
    // LOAD is a carrier PWM and DPWM1 a digital one; each mode lists only its kind.
    assert_eq!(
        clock("ZOH_V"),
        json!({"key": "soc", "required": true, "modes": [
            {"mode": "fixed"},
            {"mode": "pwm", "references": ["LOAD"]},
            {"mode": "onCenter", "references": ["LOAD"]},
            {"mode": "offCenter", "references": ["LOAD"]},
            {"mode": "pwmSoc", "references": ["DPWM1"]}
        ]})
    );
    assert_eq!(
        clock("PI_V"),
        json!({"key": "sampleClock", "required": false, "modes": [
            {"mode": "fixed"},
            {"mode": "pwm", "references": ["LOAD"]},
            {"mode": "pwmIsr", "references": ["DPWM1"]}
        ]})
    );
    assert_eq!(clock("DPWM1"), Value::Null);

    // Every listed choice passes validation, and the unlisted ones do not.
    for (id, key) in [("ZOH_V", "soc"), ("PI_V", "sampleClock")] {
        let listed = clock(id)["modes"].clone();
        for mode in ["fixed", "pwm", "onCenter", "offCenter", "pwmSoc", "pwmIsr"] {
            for reference in ["LOAD", "DPWM1"] {
                let value = match mode {
                    "fixed" => json!({"mode": mode, "frequency_Hz": 1000.0, "phase_deg": 0.0}),
                    "pwm" => json!({"mode": mode, "pwm": reference, "position": 0.0}),
                    _ => json!({"mode": mode, "pwm": reference}),
                };
                let allowed = listed.as_array().unwrap().iter().any(|entry| {
                    entry["mode"] == mode
                        && entry["references"]
                            .as_array()
                            .is_none_or(|parts| parts.contains(&json!(reference)))
                });
                let edit = Operation::SetParameter {
                    id: id.into(),
                    key: key.into(),
                    value,
                };
                let accepted = apply(&sheet, &sheet.revision(), &[edit]).is_ok();
                assert_eq!(accepted, allowed, "{id} {mode} {reference}");
            }
        }
    }

    // Without a PWM on the sheet no mode that needs one is offered.
    let add = Operation::Add {
        definition: None,
        clock_inputs: Default::default(),
        inputs: None,
        kind: "sampler".into(),
        grid: Some([0, 0]),
    };
    let rc = document(&serde_json::from_slice(RC).unwrap());
    let sampled = apply(&rc, &rc.revision(), &[add]).unwrap().document;
    let symbols = layout(&sampled).symbols;
    let sampler = symbols
        .iter()
        .find(|symbol| symbol.kind == PartKind::Sampler);
    assert_eq!(
        serde_json::to_value(&sampler.unwrap().clock).unwrap()["modes"],
        json!([{"mode": "fixed"}])
    );
}

#[test]
fn a_wire_leaves_and_meets_terminals_along_their_leads() {
    // A shunt capacitor one row below a series resistor: both corners cost one
    // turn and the same length, but only one continues the capacitor's lead.
    let fixture = json!({
        "version": 19,
        "parts": {
            "R1": {"type":"resistor","parameters":{"resistance_ohm":1}},
            "C1": {"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}},
            "C2": {"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}}
        },
        "nets": {"out": ["R1.n", "C1.p", "C2.p"]},
        "layout": {"R1":{"x":0,"y":0},"C1":{"x":3,"y":2},"C2":{"x":6,"y":2}},
        "simulation": {"timeStep_s":0.001,"stopTime_s":1}
    });
    let document = document(&fixture);
    let result = layout(&document);
    assert!(result.issues.is_empty(), "{:?}", result.issues);
    check_geometry(&document, &result);
    let mut wires: Vec<_> = result
        .segments
        .iter()
        .map(|wire| Rect::between(wire.from, wire.to))
        .map(|wire| [wire.min, wire.max])
        .collect();
    wires.sort_unstable();
    // The rail runs on the resistor's row and each capacitor drops straight from it.
    assert_eq!(
        wires,
        [
            [[32, 0], [96, 0]],
            [[96, 0], [96, 32]],
            [[96, 0], [192, 0]],
            [[192, 0], [192, 32]],
        ]
    );
}

#[test]
fn a_power_rail_keeps_one_row_beside_the_parts_that_hang_from_it() {
    let wires = |parts: Value, places: Value, terminals: Value| {
        let fixture = json!({
            "version": 36, "simulation": {"timeStep_s": 0.001, "stopTime_s": 1},
            "parts": parts, "nets": {"return": terminals}, "layout": places
        });
        let document = document(&fixture);
        let result = layout(&document);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        check_geometry(&document, &result);
        let mut wires: Vec<_> = result
            .segments
            .iter()
            .map(|wire| Rect::between(wire.from, wire.to))
            .map(|wire| [wire.min, wire.max])
            .collect();
        wires.sort_unstable();
        wires
    };
    let capacitor =
        json!({"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}});
    let hanging = json!({
        "C1": capacitor, "C2": capacitor,
        "R1": {"type":"resistor","parameters":{"resistance_ohm":1}}
    });
    let terminals = json!(["C1.n", "C2.n", "R1.p"]);
    // Two shunt capacitors end one row above a series resistor. The rail
    // stays on the resistor's row instead of first joining the capacitors.
    assert_eq!(
        wires(
            hanging.clone(),
            json!({"C1":{"x":3,"y":2},"C2":{"x":6,"y":2},"R1":{"x":9,"y":4}}),
            terminals.clone()
        ),
        [
            [[96, 96], [96, 128]],
            [[96, 128], [192, 128]],
            [[192, 96], [192, 128]],
            [[192, 128], [256, 128]],
        ]
    );
    // Moving one capacitor up a row leaves the rail where it was.
    assert_eq!(
        wires(
            hanging,
            json!({"C1":{"x":3,"y":2},"C2":{"x":6,"y":1},"R1":{"x":9,"y":4}}),
            terminals
        ),
        [
            [[96, 96], [96, 128]],
            [[96, 128], [192, 128]],
            [[192, 64], [192, 128]],
            [[192, 128], [256, 128]],
        ]
    );
    // A ground below the source: the rail takes the row between them
    // rather than leaving the capacitor sideways from the source's tip.
    assert_eq!(
        wires(
            json!({
                "V1": {"type":"dc","parameters":{"voltage_V":1}},
                "C1": capacitor,
                "GND": {"type":"ground","parameters":{}}
            }),
            json!({"V1":{"x":0,"y":2},"C1":{"x":5,"y":2},"GND":{"x":0,"y":6}}),
            json!(["V1.n", "C1.n", "GND.ref"])
        ),
        [
            [[0, 96], [0, 128]],
            [[0, 128], [0, 160]],
            [[0, 128], [160, 128]],
            [[160, 96], [160, 128]],
        ]
    );
}

#[test]
fn a_rail_never_costs_a_net_that_the_narrower_passes_connect() {
    let connects = |parts: &[&str], nets: Value, places: Value| {
        let parts: serde_json::Map<_, _> = parts
            .iter()
            .map(|&id| {
                let part = if id.starts_with('C') {
                    json!({"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}})
                } else {
                    json!({"type":"resistor","parameters":{"resistance_ohm":1}})
                };
                (id.to_owned(), part)
            })
            .collect();
        let document = document(&json!({
            "version": 36, "simulation": {"timeStep_s": 0.001, "stopTime_s": 1},
            "parts": parts, "nets": nets, "layout": places
        }));
        let result = layout(&document);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        check_geometry(&document, &result);
    };
    // The row above C8 is the only way out for its lower terminal. The
    // rail of the first net stays off it.
    connects(
        &["C6", "C7", "C8", "C9"],
        json!({
            "A": ["C6.p", "C7.p", "C8.p", "C9.p"],
            "B": ["C6.n", "C7.n", "C8.n", "C9.n"]
        }),
        json!({
            "C6": {"x":0,"y":4}, "C7": {"x":3,"y":3,"rotation":90},
            "C8": {"x":6,"y":4,"rotation":180}, "C9": {"x":8,"y":3}
        }),
    );
    // The rail of the three-terminal net N0 closes off N3, and so does
    // drawing every net in sheet order. Only the rails every net compares
    // connect all three, so that drawing is compared as well.
    connects(
        &["R0", "C1", "C2", "C3", "C4", "C6", "R7"],
        json!({
            "N0": ["R0.n", "C2.n", "C6.p"],
            "N1": ["R0.p", "C3.n", "C4.p", "C3.p"],
            "N3": ["C2.p", "R7.p"]
        }),
        json!({
            "R0": {"x":6,"y":7}, "C1": {"x":6,"y":5}, "C2": {"x":1,"y":0},
            "C3": {"x":9,"y":0,"rotation":270}, "C4": {"x":10,"y":3,"rotation":180},
            "C6": {"x":4,"y":6,"rotation":180}, "R7": {"x":13,"y":4}
        }),
    );
}

#[test]
fn a_long_power_net_grows_no_extra_rail_candidate() {
    let candidates = |count: i64| {
        let capacitor =
            json!({"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}});
        let mut parts = json!({"R": {"type":"resistor","parameters":{"resistance_ohm":1}}});
        let mut places = json!({"R": {"x": 3 * count, "y": 4}});
        let mut terminals = vec![json!("R.p")];
        for i in 1..count {
            parts[format!("C{i}")] = capacitor.clone();
            places[format!("C{i}")] = json!({"x": 3 * i, "y": -i});
            terminals.push(json!(format!("C{i}.n")));
        }
        let document = document(&json!({
            "version": 36, "simulation": {"timeStep_s": 0.001, "stopTime_s": 1},
            "parts": parts, "nets": {"return": terminals}, "layout": places
        }));
        routing::RAIL_CANDIDATES.set(0);
        let result = layout(&document);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert_eq!(result.segments.len() as i64, 2 * (count - 1));
        routing::RAIL_CANDIDATES.get()
    };
    // A staircase of capacitors down to a series resistor shares no row or
    // column. Growing its rail order would search toward every point of a
    // long rail; only the three-terminal net compares one.
    assert_eq!([3, 16, 32].map(candidates), [1, 0, 0]);
}

#[test]
fn a_terminal_boxed_in_by_parts_fails_without_searching() {
    let searched = |parts: &[&str]| {
        let part = |id: &&str| {
            let part = if id.starts_with('C') {
                json!({"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}})
            } else {
                json!({"type":"resistor","parameters":{"resistance_ohm":1}})
            };
            (id.to_string(), part)
        };
        let places = json!({
            "CZ": {"x":0,"y":3}, "CU": {"x":0,"y":0}, "RL": {"x":-2,"y":2},
            "RR": {"x":2,"y":2}, "CF": {"x":6,"y":3}
        });
        let document = document(&json!({
            "version": 36, "simulation": {"timeStep_s": 0.001, "stopTime_s": 1},
            "parts": parts.iter().map(part).collect::<serde_json::Map<_, _>>(),
            "nets": {"Z": ["CZ.p", "CF.p"]},
            "layout": parts.iter().map(|id| (id.to_string(), places[id].clone()))
                .collect::<serde_json::Map<_, _>>()
        }));
        let result = layout(&document);
        (result.issues.len(), routing::EXPANDED.get())
    };
    // A capacitor above and a resistor on either side leave no way onto
    // the upper terminal of CZ. No redraw can connect it, so none searches.
    assert_eq!(searched(&["CZ", "CU", "RL", "RR", "CF"]), (1, 0));
    let (issues, expanded) = searched(&["CZ", "CU", "RL", "CF"]);
    assert_eq!(issues, 0);
    assert!(expanded > 0);
}

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn contains(segment: &Segment<'_>, point: Point) -> bool {
    Rect::between(segment.from, segment.to)
        .intersection(Rect::point(point))
        .is_some()
}

fn connected(
    layout: &Layout<'_>,
    net: &str,
    start: Point,
    excluded: Option<usize>,
) -> BTreeSet<Point> {
    let mut reached = BTreeSet::new();
    let mut pending = vec![start];
    while let Some(at) = pending.pop() {
        if !reached.insert(at) {
            continue;
        }
        for (index, wire) in layout
            .segments
            .iter()
            .enumerate()
            .filter(|(_, wire)| wire.net_id == net)
        {
            if Some(index) != excluded {
                if wire.from == at {
                    pending.push(wire.to);
                }
                if wire.to == at {
                    pending.push(wire.from);
                }
            }
        }
    }
    reached
}

fn check_geometry(document: &Document, result: &Layout<'_>) {
    let inspection = document.inspect();
    for (id, pin) in &result.pins {
        assert_eq!(pin.at, scene(inspection.pin_positions[id]));
        assert_eq!(pin.net_id, inspection.pin_nets[id]);
    }
    for (net, ids) in document.layout_nets() {
        if let Some(root) = ids.first() {
            let reached = connected(result, net, result.pins[root].at, None);
            for pin in ids {
                assert!(reached.contains(&result.pins[pin].at), "{net}: {pin}");
            }
        }
    }

    let mut crossings = BTreeSet::new();
    for (i, wire) in result.segments.iter().enumerate() {
        assert_ne!(wire.from, wire.to);
        let horizontal = wire.from[1] == wire.to[1];
        assert!(horizontal || wire.from[0] == wire.to[0]);
        for coord in wire.from.into_iter().chain(wire.to) {
            assert_eq!(coord % GRID_PITCH, 0);
        }
        let [upstream, downstream] = wire.terminals;
        assert_eq!(result.pins[upstream].net_id, Some(wire.net_id));
        assert_eq!(result.pins[downstream].net_id, Some(wire.net_id));
        let from_side = connected(result, wire.net_id, wire.from, Some(i));
        assert!(from_side.contains(&result.pins[upstream].at));
        assert!(!from_side.contains(&result.pins[downstream].at));

        let rect = Rect::between(wire.from, wire.to);
        for label in &result.labels {
            assert!(
                rect.intersection(label.bounds).is_none(),
                "{wire:?} hits {label:?}"
            );
            let metrics = label.metrics;
            // The box is as wide as the glyphs of its text, to the next even unit.
            let glyphs = text::width(&label.text, metrics.font_size, metrics.font_weight);
            let room = label.bounds.max[0] - label.bounds.min[0] - 2 * metrics.padding;
            assert!(
                room % 2 == 0 && glyphs <= room as f64 && room as f64 - glyphs < 2.0,
                "{label:?}: {glyphs}"
            );
            assert_eq!(
                label.bounds.max[1] - label.bounds.min[1],
                metrics.line_height + 2 * metrics.padding
            );
        }
        for symbol in &result.symbols {
            if let Some(contact) = rect.intersection(symbol.bounds) {
                // Terminal faces and wire endpoints can meet along the boundary.
                let normal = if horizontal { 1 } else { 0 };
                let terminal_endpoint = contact.min == contact.max
                    && [wire.from, wire.to].contains(&contact.min)
                    && result
                        .pins
                        .values()
                        .any(|pin| pin.part_id == symbol.id && pin.at == contact.min);
                assert!(
                    terminal_endpoint
                        || contact.min[normal] == symbol.bounds.min[normal]
                        || contact.min[normal] == symbol.bounds.max[normal],
                    "{wire:?} enters {symbol:?}"
                );
            }
        }
        for other in &result.segments[i + 1..] {
            if wire.net_id == other.net_id {
                continue;
            }
            let Some(crossing) = rect.intersection(Rect::between(other.from, other.to)) else {
                continue;
            };
            assert_eq!(crossing.min, crossing.max);
            let at = crossing.min;
            assert_ne!(horizontal, other.from[1] == other.to[1]);
            for run in [wire, other] {
                assert_ne!(at, run.from);
                assert_ne!(at, run.to);
            }
            let nets = if horizontal {
                (wire.net_id, other.net_id)
            } else {
                (other.net_id, wire.net_id)
            };
            assert!(crossings.insert((at, nets.0, nets.1)));
        }
    }
    let jumps: BTreeSet<_> = result
        .jumps
        .iter()
        .map(|jump| {
            assert_eq!(jump.radius, JUMP_RADIUS);
            let arc = Rect::between(
                add(jump.at, [-jump.radius, -jump.radius]),
                add(jump.at, [jump.radius, 0]),
            );
            assert!(
                result
                    .symbols
                    .iter()
                    .all(|symbol| arc.intersection(symbol.bounds).is_none())
            );
            assert!(
                result
                    .labels
                    .iter()
                    .all(|label| arc.intersection(label.bounds).is_none())
            );
            (jump.at, jump.horizontal_net_id, jump.vertical_net_id)
        })
        .collect();
    assert_eq!(jumps.len(), result.jumps.len());
    assert_eq!(crossings, jumps);

    for junction in &result.junctions {
        let wires: Vec<_> = result
            .segments
            .iter()
            .filter(|wire| contains(wire, junction.at))
            .collect();
        assert!(wires.iter().all(|wire| wire.net_id == junction.net_id));
        let terminals = result
            .pins
            .values()
            .filter(|pin| pin.at == junction.at && pin.net_id == Some(junction.net_id))
            .count();
        assert!(wires.len() + terminals >= 3);
    }
}

#[test]
fn examples_are_connected_clear_and_deterministic() {
    for bytes in [
        RC,
        RLC,
        BUCK,
        include_bytes!("../../../../examples/buck-analog-open-loop.litzsim"),
        include_bytes!("../../../../examples/buck-analog-pi.litzsim"),
        include_bytes!("../../../../examples/pfc.litzsim"),
        include_bytes!("../../../../examples/digital-pwm-buck.litzsim"),
        include_bytes!("../../../../examples/clllc-current-loop.litzsim"),
        include_bytes!("../../../../examples/trig-control.litzsim"),
        include_bytes!("../../../../examples/clarke-park.litzsim"),
        include_bytes!("../../../../examples/three-phase-dq.litzsim"),
    ] {
        let document = Document::from_bytes(bytes).unwrap();
        let result = layout(&document);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        check_geometry(&document, &result);
        for net in ["alpha", "beta", "alpha_restored", "beta_restored"] {
            if let Some(pins) = document.layout_nets().get(net) {
                let [from, to] = [result.pins[&pins[0]].at, result.pins[&pins[1]].at];
                assert_eq!(from[1], to[1], "{net}: terminals must share a row");
                let mut wires = result.segments.iter().filter(|wire| wire.net_id == net);
                let wire = wires.next().unwrap();
                assert_eq!(Rect::between(wire.from, wire.to), Rect::between(from, to));
                assert!(wires.next().is_none(), "{net}: expected a single wire");
            }
        }
        for terminal in ["PARK.theta", "IPARK.theta"] {
            if let Some(pin) = result.pins.get(terminal) {
                let [x, y] = pin.at;
                assert!(
                    result.segments.iter().any(|wire| {
                        Some(wire.net_id) == pin.net_id
                            && [wire.from, wire.to].contains(&pin.at)
                            && wire.from[0] == x
                            && wire.to[0] == x
                            && wire.from[1].max(wire.to[1]) > y
                    }),
                    "{terminal}: expected a wire extending down from the lead"
                );
            }
        }
        assert_eq!(
            serde_json::to_vec(&result).unwrap(),
            serde_json::to_vec(&layout(&document)).unwrap()
        );
    }
    let buck = Document::from_bytes(BUCK).unwrap();
    let result = layout(&buck);
    assert!(result.fixed_net_ids.contains(&"input"));
    let bend = scene([0, 2]);
    assert!(
        result
            .segments
            .iter()
            .filter(|segment| segment.net_id == "input")
            .filter(|segment| segment.from == bend || segment.to == bend)
            .count()
            == 2
    );
}

#[test]
fn automatic_tee_taps_a_horizontal_bridge_leg_between_the_switches() {
    // The inductor comes first in sheet order. Attaching the left switch
    // first used to take the branch all the way to its source terminal.
    let doc = document(&json!({
        "version":21, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{
            "H":{"type":"nmos","parameters":{}},
            "L":{"type":"nmos","parameters":{}},
            "L1":{"type":"inductor","parameters":{"inductance_H":0.0004,"initialCurrent_A":0}}
        },
        "nets":{"sw":["H.s","L.d","L1.n"]},
        "layout":{
            "H":{"x":0,"y":0,"rotation":270},
            "L":{"x":10,"y":0,"rotation":270},
            "L1":{"x":7,"y":-5,"rotation":180}
        }
    }));
    let drawing = layout(&doc);
    assert!(drawing.issues.is_empty());
    check_geometry(&doc, &drawing);
    assert_eq!(drawing.quality.bend_count, 0);
    assert_eq!(drawing.junctions[0].at, scene([6, 0]));
}

#[test]
fn automatic_tees_keep_the_pfc_stems_straight() {
    let mut power: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/pfc.litzsim")).unwrap();
    let legs = [("sw1", "L1.n"), ("sw2", "L2.n")];
    for (net, _) in legs {
        power["routes"].as_object_mut().unwrap().remove(net);
    }
    // Pairs of comparators that share both inputs, as in the control of a PFC stage.
    let mut control = json!({
        "version":36, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{
            "Vac":{"type":"label","parameters":{"text":"vac"}},
            "Zero":{"type":"constant","parameters":{"value":0}}
        },
        "layout":{"Vac":{"x":32,"y":23,"mirror":"horizontal"},"Zero":{"x":38,"y":24}},
        "nets":{
            "pol":["Cmp3H.minus","Cmp3L.plus","Vac.p"],
            "zero":["Zero.out","Cmp3H.plus","Cmp3L.minus"]
        }
    });
    for (phase, y) in [(1, 33), (2, 42), (3, 24)] {
        for (side, row) in [("H", y - 2), ("L", y + 2)] {
            let id = format!("Cmp{phase}{side}");
            control["parts"][&id] = json!({"type":"comparator","parameters":{}});
            control["layout"][&id] = json!({"x":43,"y":row});
            if phase == 3 {
                control["layout"][&id]["mirror"] = json!("vertical");
            }
        }
        if phase == 3 {
            continue;
        }
        let [duty, carrier] = [format!("Duty{phase}"), format!("Car{phase}")];
        control["parts"][&duty] =
            json!({"type":"sum","parameters":{"inputs":"++-","iconShape":"round"}});
        control["parts"][&carrier] = json!({"type":"carrier","parameters":{
            "amplitude_pp":1,"frequency_Hz":62500,"offset":0.5,"phase_deg":0,"waveform":1}});
        control["layout"][&duty] = json!({"x":25,"y":y});
        control["layout"][&carrier] = json!({"x":38,"y":y});
        let [high, low] = ["H", "L"].map(|side| format!("Cmp{phase}{side}"));
        control["nets"][&duty] = json!([
            format!("{duty}.out"),
            format!("{high}.plus"),
            format!("{low}.minus")
        ]);
        control["nets"][&carrier] = json!([
            format!("{carrier}.out"),
            format!("{high}.minus"),
            format!("{low}.plus")
        ]);
    }
    let gates = [
        ("Duty1", "Duty1.out"),
        ("Duty2", "Duty2.out"),
        ("Car1", "Car1.out"),
        ("Car2", "Car2.out"),
        ("pol", "Vac.p"),
        ("zero", "Zero.out"),
    ];
    for (fixture, stems, count) in [(control, &gates[..], 5), (power, &legs, 3)] {
        let doc = document(&fixture);
        let drawing = layout(&doc);
        assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
        check_geometry(&doc, &drawing);
        for &(net, stem) in stems {
            let tee = drawing.junctions.iter().find(|j| j.net_id == net).unwrap();
            let pin = drawing.pins[stem].at;
            assert_eq!(pin[1], tee.at[1], "{net}");
            let wires: Vec<_> = drawing
                .segments
                .iter()
                .filter(|s| s.net_id == net)
                .collect();
            assert!(
                wires
                    .iter()
                    .any(|s| Rect::between(s.from, s.to) == Rect::between(pin, tee.at))
            );
            assert_eq!(wires.len(), count, "{net}");
        }
    }
}

#[test]
fn automatic_routes_keep_signal_crossings_and_rail_turns_down() {
    // The saved waypoints in these examples would hide routing regressions.
    let automatic = |bytes: &[u8]| {
        let mut fixture: Value = serde_json::from_slice(bytes).unwrap();
        fixture.as_object_mut().unwrap().remove("bends");
        fixture.as_object_mut().unwrap().remove("routes");
        let doc = document(&fixture);
        let result = layout(&doc);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        check_geometry(&doc, &result);
        assert!(result.jumps.iter().all(|jump| {
            !result.signal_nets.contains(jump.horizontal_net_id)
                && !result.signal_nets.contains(jump.vertical_net_id)
        }));
        (result.jumps.len(), result.quality.bend_count)
    };
    let pfc = automatic(include_bytes!("../../../../examples/pfc.litzsim"));
    assert!(pfc.0 <= 3, "{pfc:?}");
    let dq = automatic(include_bytes!(
        "../../../../examples/three-phase-dq.litzsim"
    ));
    assert_eq!(dq.0, 0);
    let clllc = automatic(include_bytes!(
        "../../../../examples/clllc-current-loop.litzsim"
    ));
    assert!(clllc.1 <= 14, "{clllc:?}");
    let buck = automatic(BUCK);
    assert!(buck.1 <= 5, "{buck:?}");
}

#[test]
fn moving_a_bridge_switch_keeps_its_branch_available_for_a_meter() {
    let mut fixture: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/clllc-current-loop.litzsim"
    ))
    .unwrap();
    fixture.as_object_mut().unwrap().remove("bends");
    fixture.as_object_mut().unwrap().remove("routes");
    let doc = document(&fixture);
    for (id, x, net, pins, column) in [
        ("QAh", 13, "qAh", ["QAh.s", "Dah.n"], 11),
        ("QBh", 23, "qBh", ["QBh.s", "Dbh.n"], 25),
    ] {
        let moved = apply(
            &doc,
            &doc.revision(),
            &[Operation::Move {
                id: id.into(),
                grid: [x, -2],
            }],
        )
        .unwrap()
        .document;
        let drawing = layout(&moved);
        assert!(drawing.issues.is_empty(), "{id}: {:?}", drawing.issues);
        assert_eq!(
            drawing.segments.iter().filter(|s| s.net_id == net).count(),
            3
        );
        check_geometry(&moved, &drawing);
        let insert = Operation::InsertInBranch {
            kind: "ammeter".into(),
            terminals: pins.map(str::to_owned),
            from: scene([column, -1]),
            to: scene([column, 4]),
        };
        let metered = apply(&moved, &moved.revision(), &[insert])
            .unwrap()
            .document;
        let result = layout(&metered);
        assert!(result.issues.is_empty(), "{id}: {:?}", result.issues);
        check_geometry(&metered, &result);
        assert_eq!(result.pins[pins[0]].net_id, result.pins["AM1.p"].net_id);
        assert_eq!(result.pins[pins[1]].net_id, result.pins["AM1.n"].net_id);
        assert_ne!(result.pins["AM1.p"].net_id, result.pins["AM1.n"].net_id);
    }
}

#[test]
fn terminal_permutations_preserve_buck_geometry() {
    let mut fixture: Value = serde_json::from_slice(BUCK).unwrap();
    let expected = document(&fixture);
    let geometry = |doc: &Document| {
        let mut drawing = json!(layout(doc));
        drawing.as_object_mut().unwrap().remove("revision");
        drawing
    };
    let baseline = geometry(&expected);
    for step in 1..=6 {
        for terminals in fixture["nets"].as_object_mut().unwrap().values_mut() {
            let terminals = terminals.as_array_mut().unwrap();
            let len = terminals.len();
            terminals.rotate_left(step % len);
            if step % 2 == 0 {
                terminals.reverse();
            }
        }
        let actual = geometry(&document(&fixture));
        for (field, expected) in baseline.as_object().unwrap() {
            assert_eq!(&actual[field], expected, "{field}, step {step}");
        }
    }
}

#[test]
fn compact_buck_value_stays_beside_its_inductor() {
    let mut fixture: Value = serde_json::from_slice(BUCK).unwrap();
    fixture.as_object_mut().unwrap().remove("routes");
    fixture["layout"]["L1"] = json!({"x":10,"y":5});
    fixture["layout"]["D1"] = json!({"x":9,"y":6});
    let doc = document(&fixture);
    let drawing = layout(&doc);
    let owner = drawing.symbols.iter().find(|s| s.id == "L1").unwrap();
    let value = drawing.labels.iter().find(|l| l.id == "L1:value").unwrap();
    let nearby = Rect::between(
        add(owner.bounds.min, [-16; 2]),
        add(owner.bounds.max, [16; 2]),
    );
    assert!(
        nearby.intersection(value.bounds).is_some(),
        "{:?}",
        value.bounds
    );
    assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
    let gate = drawing
        .labels
        .iter()
        .find(|label| label.id == "Q1.g:terminal")
        .unwrap();
    let at = drawing.pins["Q1.g"].at;
    let distance = (0..2)
        .map(|axis| ((gate.bounds.min[axis] + gate.bounds.max[axis]) / 2 - at[axis]).abs())
        .sum::<i64>();
    assert!(distance < GRID_PITCH, "{:?}", gate.bounds);
}

#[test]
fn example_voltmeters_take_manhattan_paths_to_their_rails() {
    for (name, bytes) in [("rc", RC), ("rlc", RLC), ("buck", BUCK)] {
        let doc = Document::from_bytes(bytes).unwrap();
        let drawing = layout(&doc);
        for id in ["VC.p", "VC.n"] {
            let pin = &drawing.pins[id];
            let mut previous = None;
            let mut at = pin.at;
            let mut length = 0;
            let mut turns = 0;
            let mut previous_axis = None;
            loop {
                let next = drawing
                    .segments
                    .iter()
                    .filter(|wire| Some(wire.net_id) == pin.net_id)
                    .filter_map(|wire| {
                        if wire.from == at {
                            Some(wire.to)
                        } else if wire.to == at {
                            Some(wire.from)
                        } else {
                            None
                        }
                    })
                    .find(|next| Some(*next) != previous)
                    .unwrap_or_else(|| panic!("{name} {id}: disconnected at {at:?}"));
                let axis = usize::from(next[0] == at[0]);
                turns += usize::from(previous_axis.is_some_and(|prior| prior != axis));
                length += (next[axis] - at[axis]).abs();
                previous_axis = Some(axis);
                previous = Some(at);
                at = next;
                let at_rail = drawing
                    .junctions
                    .iter()
                    .any(|j| j.at == at && Some(j.net_id) == pin.net_id)
                    || drawing
                        .pins
                        .values()
                        .any(|p| p.at == at && p.net_id == pin.net_id);
                if at_rail {
                    break;
                }
            }
            let manhattan = (at[0] - pin.at[0]).abs() + (at[1] - pin.at[1]).abs();
            assert_eq!(length, manhattan, "{name} {id} to {at:?}: {turns} turns");
            assert!(turns <= 1, "{name} {id} to {at:?}: {turns} turns");
        }
    }
}

fn fixed_path(points: &[Point], a: &str, b: &str) -> RouteTree {
    RouteTree {
        points: points.to_vec(),
        edges: (1..points.len()).map(|i| [i - 1, i]).collect(),
        pins: BTreeMap::from([(a.into(), 0), (b.into(), points.len() - 1)]),
    }
}

#[test]
fn fixed_duty_tree_has_canonical_indices_and_directed_branches() {
    let mut file: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/pfc-stage.litzsim")).unwrap();
    let sheet = &mut file["subcircuits"]["PfcControl"];
    sheet["routes"].as_object_mut().unwrap().remove("Duty1");
    sheet["bends"] = json!({"Cmp1H_inner.plus":{"x":34,"y":30},"Duty1.out":{"x":34,"y":33}});
    let duty = RouteTree {
        points: vec![[34, 30], [42, 30], [26, 33], [34, 33], [34, 36], [42, 36]],
        edges: vec![[0, 1], [0, 3], [2, 3], [3, 4], [4, 5]],
        pins: BTreeMap::from([
            ("Cmp1H_inner.plus".into(), 1),
            ("Cmp1L_inner.minus".into(), 5),
            ("Duty1.out".into(), 2),
        ]),
    };
    let shuffled = RouteTree {
        points: vec![
            [34, 33],
            [42, 36],
            [38, 30],
            [26, 33],
            [34, 36],
            [34, 30],
            [42, 30],
            [40, 30],
        ],
        edges: vec![[1, 4], [0, 4], [7, 6], [5, 0], [0, 3], [7, 2], [2, 5]],
        pins: BTreeMap::from([
            ("Duty1.out".into(), 3),
            ("Cmp1L_inner.minus".into(), 1),
            ("Cmp1H_inner.plus".into(), 6),
        ]),
    };
    for tree in [duty.clone(), shuffled] {
        let doc = document(&file).scoped("PfcControl").unwrap();
        assert_eq!(
            tree.normalized(
                "Duty1",
                &doc.layout_nets()["Duty1"],
                &doc.inspect().pin_positions
            )
            .unwrap(),
            duty
        );
        let mut routes: BTreeMap<String, RouteTree> =
            serde_json::from_value(file["subcircuits"]["PfcControl"]["routes"].clone()).unwrap();
        routes.insert("Duty1".into(), tree);
        let drawing = layout_with_routes(&doc, &routes).unwrap();
        assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
        check_geometry(&doc, &drawing);
        let wires: Vec<_> = drawing
            .segments
            .iter()
            .filter(|s| s.net_id == "Duty1")
            .map(|s| (s.from, s.to, s.terminals))
            .collect();
        let branch = |a, b, id| (scene(a), scene(b), ["Cmp1H_inner.plus", id]);
        assert_eq!(
            wires,
            [
                branch([42, 30], [34, 30], "Cmp1L_inner.minus"),
                branch([34, 30], [34, 33], "Cmp1L_inner.minus"),
                branch([34, 33], [26, 33], "Duty1.out"),
                branch([34, 33], [34, 36], "Cmp1L_inner.minus"),
                branch([34, 36], [42, 36], "Cmp1L_inner.minus"),
            ]
        );
        let junctions: Vec<_> = drawing
            .junctions
            .iter()
            .filter(|j| j.net_id == "Duty1")
            .map(|j| j.at)
            .collect();
        assert_eq!(junctions, [scene([34, 33])]);
        let sheet = &mut file["subcircuits"]["PfcControl"];
        sheet["nets"]["Duty1"].as_array_mut().unwrap().reverse();
        for id in ["Cmp1H_inner.plus", "Duty1.out"] {
            sheet["bends"].as_object_mut().unwrap().remove(id);
        }
    }
}

#[test]
fn fixed_tree_rejects_bad_references_topology_and_implicit_contacts() {
    let path = |points: &[Point]| fixed_path(points, "a", "b");
    let original = path(&[[0, 0], [4, 0]]);
    let pins = ["a".to_string(), "b".to_string()];
    let positions = BTreeMap::from([(pins[0].clone(), [0, 0]), (pins[1].clone(), [4, 0])]);
    let reject = |tree: RouteTree, why: &str| {
        let error = tree.normalized("rail", &pins, &positions).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("rail"));
        assert!(
            error.message.starts_with("routes.rail.") && error.message.contains(why),
            "{}",
            error.message
        );
    };
    for (edge, reason) in [
        ([1, 0], "duplicate"),
        ([1, 1], "zero length"),
        ([0, 2], "missing point"),
    ] {
        let mut tree = original.clone();
        tree.edges.push(edge);
        reject(tree, reason);
    }
    let mut cycle = path(&[[0, 0], [0, 2], [4, 2], [4, 0]]);
    cycle.edges.push([3, 0]);
    reject(cycle, "cycle");
    let mut missing = original.clone();
    missing.pins.remove("b");
    reject(missing, "missing b at [4, 0]");
    let mut extra = original.clone();
    extra.pins.insert("c".into(), 0);
    reject(extra, "pins.c");
    let mut invalid = original.clone();
    invalid.pins.insert("a".into(), 9);
    reject(invalid, "points[9]");
    let mut leaf = original.clone();
    leaf.points.push([0, 2]);
    reject(leaf.clone(), "disconnected");
    leaf.edges.push([0, 2]);
    reject(leaf, "leaf");
    reject(path(&[[0, 0], [5, 0]]), "must reference [4, 0]");
    reject(path(&[[0, 0], [0, 0], [4, 0]]), "duplicates");
    reject(path(&[[0, 0], [2, 2], [4, 0]]), "diagonal");
    reject(path(&[[0, 0], [6, 0], [4, 0]]), "overlaps");
    reject(
        path(&[[0, 0], [6, 0], [6, 2], [2, 2], [2, 0], [4, 0]]),
        "touches",
    );
    reject(
        path(&[[0, 0], [6, 0], [6, 2], [2, 2], [2, -2], [4, -2], [4, 0]]),
        "touches",
    );
    reject(path(&[[0, 0], [i64::MAX, 0], [4, 0]]), "out of grid range");
    let mut shared = path(&[[0, 0], [2, 0], [4, 0]]);
    shared.pins.extend([("c".into(), 1), ("d".into(), 1)]);
    let mut positions = positions;
    positions.extend([("c".into(), [2, 0]), ("d".into(), [2, 0])]);
    let ids = positions.keys().cloned().collect::<Vec<_>>();
    assert_eq!(shared.normalized("rail", &ids, &positions).unwrap(), shared);
}

#[test]
fn fixed_wires_displace_labels_but_report_symbols_and_required_bends() {
    let doc = Document::from_bytes(RC).unwrap();
    let input =
        |points: &[Point]| BTreeMap::from([("input".into(), fixed_path(points, "V1.p", "R1.p"))]);
    let around = input(&[[0, 1], [1, 1], [1, 2], [2, 2], [2, 1], [3, 1]]);
    let drawing = layout_with_routes(&doc, &around).unwrap();
    assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
    check_geometry(&doc, &drawing);
    let caption = |drawing: &Layout| {
        drawing
            .labels
            .iter()
            .find(|l| l.id == "V1:id")
            .unwrap()
            .bounds
    };
    assert_ne!(caption(&layout(&doc)), caption(&drawing));
    let through = input(&[[0, 1], [0, 2], [3, 2], [3, 1]]);
    let blocked = layout_with_routes(&doc, &through).unwrap();
    let conflict = blocked
        .issues
        .iter()
        .find(|issue| issue.code == "routeConflict")
        .unwrap();
    assert_eq!(
        conflict.targets.each_ref().map(|t| t.id.as_str()),
        ["input", "V1"]
    );
    assert_eq!(conflict.area, Rect::between(scene([0, 1]), scene([0, 2])));
    let mut file: Value = serde_json::from_slice(RC).unwrap();
    file["bends"] = json!({"R1.n":{"x":1,"y":1}});
    let doc = document(&file);
    let blocked = layout_with_routes(&doc, &around).unwrap();
    let conflict = blocked
        .issues
        .iter()
        .find(|issue| issue.code == "routeConflict")
        .unwrap();
    assert_eq!(
        conflict.targets.each_ref().map(|t| t.id.as_str()),
        ["input", "output"]
    );
    assert_eq!(conflict.area, Rect::point(scene([1, 1])));
    assert!(
        blocked
            .issues
            .iter()
            .any(|issue| issue.code == "routeFailed")
    );
}

#[test]
fn crossing_has_one_horizontal_jump_and_continuous_vertical_run_in_both_net_orders() {
    for (horizontal, vertical) in [("a", "b"), ("b", "a")] {
        let mut fixture = json!({
            "version": 19,
            "parts": {
                "left": {"type":"ground","parameters":{}},
                "right": {"type":"ground","parameters":{}},
                "top": {"type":"dc","parameters":{"voltage_V":5}},
                "bottom": {"type":"dc","parameters":{"voltage_V":5}}
            },
            "nets": {},
            "layout": {"left":{"x":-4,"y":1},"right":{"x":4,"y":1},
                       "top":{"x":0,"y":-4},"bottom":{"x":0,"y":4}},
            "simulation": {"timeStep_s":0.001,"stopTime_s":1}
        });
        fixture["nets"][horizontal] = json!(["left.ref", "right.ref"]);
        fixture["nets"][vertical] = json!(["top.n", "bottom.p"]);
        let document = document(&fixture);
        let result = layout(&document);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        check_geometry(&document, &result);
        assert_eq!(result.jumps.len(), 1);
        assert_eq!(result.quality.crossing_count, result.jumps.len());
        assert_eq!(result.quality.bend_count, 0);
        assert_eq!(result.quality.wire_length_grid, 14);
        assert_eq!(result.quality.net_label_count, 0);
        assert_eq!(result.quality.overlap_count, 0);
        assert_eq!(result.quality.wire_through_symbol_count, 0);
        let first = &result.quality.label_candidates[0];
        assert_eq!(
            (first.net_id, first.crossing_count, first.wire_length_grid),
            (horizontal, 1, 8)
        );
        let jump = &result.jumps[0];
        assert_eq!(jump.at, [0, 0]);
        assert_eq!(jump.horizontal_net_id, horizontal);
        assert_eq!(jump.vertical_net_id, vertical);
        assert!(result.segments.iter().any(|wire| {
            wire.net_id == vertical && wire.from == [0, -96] && wire.to == [0, 96]
        }));
        assert!(result.junctions.is_empty());

        let h = fixed_path(&[[-4, 0], [4, 0]], "left.ref", "right.ref");
        let v = fixed_path(&[[0, -3], [0, 3]], "top.n", "bottom.p");
        let mut both = BTreeMap::from([
            (horizontal.to_owned(), h.clone()),
            (vertical.to_owned(), v.clone()),
        ]);
        for routes in [
            both.clone(),
            BTreeMap::from([(horizontal.to_owned(), h.clone())]),
            BTreeMap::from([(vertical.to_owned(), v)]),
        ] {
            let drawing = layout_with_routes(&document, &routes).unwrap();
            assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
            check_geometry(&document, &drawing);
            assert_eq!(json!(drawing.jumps), json!(result.jumps));
        }

        // A third run blocks the jump even when the first two alone fit.
        let mut triple = fixture.clone();
        for (id, x) in [("west", -2), ("east", 2)] {
            triple["parts"][id] = json!({"type":"ground","parameters":{}});
            triple["layout"][id] = json!({"x":x,"y":1});
        }
        triple["nets"]["c"] = json!(["west.ref", "east.ref"]);
        let doc = self::document(&triple);
        let mut three = both.clone();
        three.insert(
            "c".into(),
            fixed_path(&[[-2, 0], [2, 0]], "west.ref", "east.ref"),
        );
        let drawing = layout_with_routes(&doc, &three).unwrap();
        assert!(drawing.jumps.is_empty());
        assert_eq!(
            drawing
                .issues
                .iter()
                .filter(|issue| issue.code == "routeConflict"
                    && issue.area == Rect::point([0, 0])
                    && issue.targets.iter().all(|target| target.kind == "net"))
                .count(),
            3
        );

        // The horizontal run turns onto the auto net's former column.
        // With both fixed the contact must be reported; when free it detours.
        let corner = fixed_path(
            &[[-4, 0], [0, 0], [0, 1], [3, 1], [3, 0], [4, 0]],
            "left.ref",
            "right.ref",
        );
        both.insert(horizontal.into(), corner.clone());
        let collision = layout_with_routes(&document, &both).unwrap();
        assert!(collision.jumps.is_empty());
        assert!(
            collision
                .issues
                .iter()
                .any(|issue| issue.code == "routeConflict"
                    && issue.area == Rect::point([0, 0])
                    && issue.targets.each_ref().map(|t| (t.kind, t.id.as_str()))
                        == [("net", "a"), ("net", "b")])
        );
        let detour =
            layout_with_routes(&document, &BTreeMap::from([(horizontal.into(), corner)])).unwrap();
        assert!(detour.issues.is_empty(), "{:?}", detour.issues);
        check_geometry(&document, &detour);
        assert!(
            detour
                .segments
                .iter()
                .filter(|s| s.net_id == vertical)
                .all(|s| !contains(s, [0, 0]))
        );

        // A terminal or a junction on the other wire is not a jump.
        for endpoint in [true, false] {
            let mut contact = fixture.clone();
            contact["parts"]["mid"] = json!({"type":"ground","parameters":{}});
            contact["layout"]["mid"] = json!({"x":0,"y":1});
            let mut wire = fixed_path(&[[-4, 0], [0, 0]], "left.ref", "mid.ref");
            contact["nets"][horizontal] = json!(["left.ref", "mid.ref"]);
            if !endpoint {
                contact["nets"][horizontal] = json!(["left.ref", "mid.ref", "right.ref"]);
                wire.points.push([4, 0]);
                wire.edges.push([1, 2]);
                wire.pins.insert("right.ref".into(), 2);
            }
            both.insert(horizontal.into(), wire);
            let doc = self::document(&contact);
            let drawing = layout_with_routes(&doc, &both).unwrap();
            assert!(drawing.jumps.is_empty());
            assert!(
                drawing
                    .issues
                    .iter()
                    .any(|issue| issue.code == "routeConflict"
                        && issue.area == Rect::point([0, 0])
                        && issue.targets.each_ref().map(|t| t.id.as_str()) == ["a", "b"])
            );
            assert_eq!(drawing.junctions.len(), usize::from(!endpoint));
        }

        let mut labeled_fixture = fixture.clone();
        for (id, y) in [("labelTop", -3), ("labelBottom", 1)] {
            labeled_fixture["parts"][id] = json!({"type":"label","parameters":{"text":"Link"}});
            labeled_fixture["layout"][id] = json!({"x":0,"y":y});
        }
        labeled_fixture["nets"][vertical] = json!(["top.n", "labelTop.p"]);
        labeled_fixture["nets"]["labeledBottom"] = json!(["labelBottom.p", "bottom.p"]);
        let doc = self::document(&labeled_fixture);
        let labeled = layout(&doc);
        check_geometry(&doc, &labeled);
        assert!(labeled.issues.is_empty(), "{:?}", labeled.issues);
        assert_eq!(labeled.quality.crossing_count, labeled.jumps.len());
        assert_eq!(labeled.quality.crossing_count, 0);
        assert_eq!(labeled.quality.net_label_count, 2);
        // Both one-row connections detour one column to reach the flat
        // face of the tag, giving two three-grid paths with two bends each.
        assert_eq!(labeled.quality.wire_length_grid, 8 + 2 * 3);
        assert_eq!(labeled.quality.bend_count, 4);

        fixture["nets"] = json!({"tree": ["left.ref", "right.ref", "top.n"]});
        let doc = self::document(&fixture);
        let tee = layout(&doc);
        check_geometry(&doc, &tee);
        assert!(tee.issues.is_empty());
        assert!(tee.jumps.is_empty());
        assert_eq!(tee.junctions.len(), 1);
        assert_eq!(tee.junctions[0].at, [0, 0]);
        assert_eq!(tee.junctions[0].net_id, "tree");
        assert_eq!(
            tee.segments
                .iter()
                .filter(|wire| [wire.from, wire.to].contains(&[0, 0]))
                .count(),
            3
        );
    }

    let mut buck: Value = serde_json::from_slice(BUCK).unwrap();
    buck["bends"]["Q1.g"] = json!({"x":5,"y":-1});
    let doc = document(&buck);
    let result = layout(&doc);
    assert!(result.issues.is_empty(), "{:?}", result.issues);
    check_geometry(&doc, &result);
    assert!(
        result
            .jumps
            .iter()
            .any(|jump| { jump.horizontal_net_id == "input" && jump.vertical_net_id == "gate" })
    );
}

#[test]
fn move_rotate_and_mirror_update_overlap_regions_and_undo_restores_layout() {
    let original = Document::from_bytes(include_bytes!(
        "../../../../tests/fixtures/v19/buck.litzsim"
    ))
    .unwrap();
    let mut current = original.clone();
    let operations = [
        Operation::Move {
            id: "Q1".into(),
            grid: [4, 3],
        },
        Operation::Rotate { id: "Q1".into() },
        Operation::Mirror {
            id: "Q1".into(),
            axis: MirrorAxis::Vertical,
        },
    ];
    for op in operations {
        let before = layout(&current);
        let applied = apply(&current, &before.revision, &[op]).unwrap();
        let after = layout(&applied.document);
        assert_eq!(after.revision, applied.receipt.after_revision);
        assert_ne!(json!(before.issues), json!(after.issues));
        assert!(after.issues.iter().any(|issue| {
            issue.code == "overlap"
                && issue.targets.iter().all(|target| target.kind == "symbol")
                && issue.targets.iter().any(|target| target.id == "Q1")
                && issue.targets.iter().any(|target| target.id == "PWM")
                && issue.area.min != issue.area.max
        }));
        let undone = undo(
            &applied.document,
            &after.revision,
            &before.revision,
            &current,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_vec(&layout(&undone.document)).unwrap(),
            serde_json::to_vec(&before).unwrap()
        );
        current = applied.document;
    }
}

#[test]
fn bend_on_first_terminal_is_required_and_blocked_waypoints_are_reported() {
    let mut fixture: Value = serde_json::from_slice(RC).unwrap();
    fixture["bends"] = json!({ "V1.p": {"x": -3, "y": -2} });
    let with_bend = document(&fixture);
    let drawing = layout(&with_bend);
    check_geometry(&with_bend, &drawing);
    let bend = scene([-3, -2]);
    assert!(
        drawing
            .segments
            .iter()
            .any(|wire| wire.net_id == "input" && wire.to == bend)
    );

    fixture["bends"]["V1.p"] = json!({ "x": 0, "y": 2 });
    let blocked = document(&fixture);
    let drawing = layout(&blocked);
    assert!(!drawing.segments.iter().any(|wire| wire.net_id == "input"));
    assert!(drawing.issues.iter().any(|issue| {
        issue.code == "routeFailed"
            && issue.targets.iter().any(|target| target.id == "V1.p")
            && issue.targets.iter().any(|target| target.id == "R1.p")
            && issue
                .area
                .intersection(Rect::point(scene([0, 2])))
                .is_some()
    }));
}

#[test]
fn coincident_terminal_with_an_unmet_bend_does_not_create_a_cycle() {
    let mut fixture: Value = serde_json::from_slice(RC).unwrap();
    fixture["parts"]["G2"] = fixture["parts"]["GND"].clone();
    fixture["layout"]["G2"] = fixture["layout"]["GND"].clone();
    fixture["nets"]["ground"] = json!(["V1.n", "GND.ref", "G2.ref"]);
    fixture["bends"] = json!({"G2.ref":{"x":2,"y":5}});
    let doc = document(&fixture);
    let result = layout(&doc);
    assert!(
        result
            .issues
            .iter()
            .any(|issue| { issue.code == "routeFailed" && issue.targets[0].id == "G2.ref" })
    );
    check_geometry(&doc, &result);
}

#[test]
fn ground_id_labels_share_text_and_width_without_losing_part_identity() {
    let mut fixture = json!(Document::new());
    for (id, x, rotation) in [("G", 0, 0), ("GND2", 5, 90), ("ReferenceGround", 10, 180)] {
        fixture["parts"][id] = json!({"type":"ground","parameters":{}});
        fixture["layout"][id] = json!({"x":x,"y":0,"rotation":rotation});
    }
    let doc = document(&fixture);
    let result = layout(&doc);
    for id in ["G", "GND2", "ReferenceGround"] {
        let label = result
            .labels
            .iter()
            .find(|label| label.id == format!("{id}:id"))
            .unwrap();
        assert_eq!(label.part_id, id);
        assert!(matches!(label.kind, LabelKind::Id));
        assert_eq!(label.text, "GND");
        // GND in semibold 16 is 34.1 units of glyphs, whatever the part is called.
        assert_eq!(label.bounds.max[0] - label.bounds.min[0], 40);
        assert_eq!(result.pins[&format!("{id}.ref")].part_id, id);
    }
}

#[test]
fn reports_label_overlap_when_all_nearby_positions_are_occupied() {
    let mut fixture = json!(Document::new());
    for index in 0..10 {
        let id = format!("ground{}{}", "_".repeat(50), index);
        fixture["parts"][id] = json!({"type":"ground","parameters":{}});
    }
    let doc = document(&fixture);
    let result = layout(&doc);
    assert!(result.issues.iter().any(|issue| {
        issue.code == "overlap"
            && issue.targets.iter().all(|target| target.kind == "label")
            && issue.targets[0].id != issue.targets[1].id
            && {
                let bounds = |id: &str| {
                    result
                        .labels
                        .iter()
                        .find(|label| label.id == id)
                        .unwrap()
                        .bounds
                };
                bounds(&issue.targets[0].id).intersection(bounds(&issue.targets[1].id))
                    == Some(issue.area)
            }
    }));
}

/// A voltage sensor has a terminal on three sides and its polarity marks on the fourth.
/// Before #1035 the name stood past the tip of the output lead, where the output wire
/// leaves. It now takes the corner past the upper lead on the side away from the marks,
/// and the free side where the marks were when the part is disabled.
#[test]
fn voltage_sensor_name_keeps_clear_of_its_leads_and_polarity_marks() {
    let mut fixture = json!({
        "version": 23, "nets": {}, "layout": {"A":{"x":2,"y":3}},
        "simulation": {"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts": {"A":{"type":"voltageSensor","parameters":{"gain":1.0}}}
    });
    for disabled in [false, true] {
        if disabled {
            fixture["parts"]["A"]["state"] = json!("disabled");
        }
        let doc = document(&fixture);
        let result = layout(&doc);
        let symbol = &result.symbols[0];
        let body = symbol.bounds;
        let name = result
            .labels
            .iter()
            .find(|label| matches!(label.kind, LabelKind::Id))
            .unwrap();
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        let marks: Vec<_> = result
            .labels
            .iter()
            .filter(|label| matches!(label.kind, LabelKind::Polarity))
            .collect();
        if disabled {
            // Left of the body, level with it, where the polarity marks stood.
            assert!(marks.is_empty());
            assert!(name.bounds.max[0] < body.min[0]);
            assert!(name.bounds.min[1] >= body.min[1] && name.bounds.max[1] <= body.max[1]);
        } else {
            // Above the body and right of the upper lead, so no wire leaves through it.
            assert_eq!(marks.len(), 2);
            assert!(name.bounds.max[1] < body.min[1]);
            assert!(name.bounds.min[0] > symbol.center[0]);
            assert!(marks.iter().all(|mark| mark.bounds.max[0] < body.min[0]));
        }
        // Clear of the path of a wire that leaves any terminal along its lead.
        for pin in result.pins.values() {
            let [dx, dy] = lead_direction(symbol, pin.at);
            let path = Rect::between(pin.at, add(pin.at, [dx * 4, dy * 4]));
            assert_eq!(name.bounds.intersection(path), None, "{:?}", pin.at);
        }
    }
}

#[test]
fn measurement_marks_follow_terminal_identity_after_rotation_and_mirror() {
    let mut fixture: Value = serde_json::from_slice(RC).unwrap();
    fixture["parts"]["IA"] = json!({"type":"ammeter","parameters":{}});
    fixture["layout"]["IA"] = json!({"x":24,"y":2});
    for rotation in [0, 90, 180, 270] {
        for mirror in ["horizontal", "vertical"] {
            for id in ["VC", "IA"] {
                fixture["layout"][id]["rotation"] = json!(rotation);
                fixture["layout"][id]["mirror"] = json!(mirror);
            }
            let doc = document(&fixture);
            let result = layout(&doc);
            assert!(result.issues.is_empty(), "{:?}", result.issues);
            let arrow = result
                .symbols
                .iter()
                .find(|symbol| symbol.id == "IA")
                .unwrap()
                .current_arrow
                .as_ref()
                .unwrap();
            let from = result.pins["IA.p"].at;
            let to = result.pins["IA.n"].at;
            for axis in [0, 1] {
                assert_eq!(
                    (arrow.to[axis] - arrow.from[axis]).signum(),
                    (to[axis] - from[axis]).signum()
                );
            }
            for (id, other, text) in [("VC.p", "VC.n", "+"), ("VC.n", "VC.p", "−")] {
                let mark = result
                    .labels
                    .iter()
                    .find(|label| label.terminal_id.as_deref() == Some(id))
                    .unwrap();
                assert_eq!(mark.text, text);
                let at = [0, 1].map(|axis| (mark.bounds.min[axis] + mark.bounds.max[axis]) / 2);
                let distance = |pin: &str| {
                    (0..2)
                        .map(|axis| (at[axis] - result.pins[pin].at[axis]).abs())
                        .sum::<i64>()
                };
                assert!(distance(id) < distance(other));
            }
        }
    }
}

#[test]
fn insert_in_branch_cuts_the_chosen_segment_and_faces_the_first_pin_toward_from() {
    let rc = Document::from_bytes(RC).unwrap();
    let revision = rc.revision();
    let insert = |terminals: [&str; 2], from, to| Operation::InsertInBranch {
        kind: "ammeter".into(),
        terminals: terminals.map(str::to_owned),
        from,
        to,
    };
    // Both ground segments report [V1.n, C1.n]; only the endpoints distinguish
    // cutting GND.ref off with the capacitor side from leaving it on the root side.
    let ground = |result: &Layout<'_>| {
        result
            .segments
            .iter()
            .filter(|segment| segment.terminals == ["V1.n", "C1.n"])
            .map(|segment| (segment.from, segment.to))
            .collect::<Vec<_>>()
    };
    let cuts = ground(&layout(&rc));
    assert_eq!(cuts, [([0, 96], [128, 96]), ([128, 96], [256, 96])]);
    for ((from, to), near, far) in [
        (cuts[0], vec!["V1.n"], vec!["C1.n", "GND.ref", "VC.n"]),
        (cuts[1], vec!["GND.ref", "V1.n"], vec!["C1.n", "VC.n"]),
    ] {
        let edited = apply(&rc, &revision, &[insert(["V1.n", "C1.n"], from, to)]).unwrap();
        assert_eq!(edited.receipt.created, ["AM1"]);
        let nets = edited.document.layout_nets();
        let sorted = |pins: &[String]| pins.iter().cloned().collect::<BTreeSet<_>>();
        let expected = |mut pins: Vec<&str>, pin| {
            pins.push(pin);
            pins.into_iter().map(str::to_owned).collect::<BTreeSet<_>>()
        };
        assert_eq!(sorted(&nets["ground"]), expected(near, "AM1.p"));
        assert_eq!(sorted(&nets["net1"]), expected(far, "AM1.n"));
        let pins = edited.document.inspect().pin_positions;
        let distance = |pin: &str, [x, y]: Point| {
            let [px, py] = scene(pins[pin]);
            (px - x).abs() + (py - y).abs()
        };
        assert!(distance("AM1.p", from) < distance("AM1.n", from));
        let redrawn = layout(&edited.document);
        assert!(
            !redrawn
                .issues
                .iter()
                .any(|issue| issue.code == "routeFailed"),
            "{:?}",
            redrawn.issues
        );
        check_geometry(&edited.document, &redrawn);
        let undone = undo(
            &edited.document,
            &edited.receipt.after_revision,
            &revision,
            &rc,
        )
        .unwrap();
        assert_eq!(undone.document.to_bytes(), rc.to_bytes());
    }

    // The inserted meter reads the charging current from R1.n toward C1.p.
    let charging = apply(
        &rc,
        &revision,
        &[insert(["R1.n", "C1.p"], [160, 32], [256, 32])],
    )
    .unwrap()
    .document;
    let wave = crate::solver::simulate(&charging, || false).unwrap();
    let column = |name: &str| {
        wave.channels()
            .iter()
            .position(|channel| channel.name == name)
            .unwrap()
    };
    let (current, voltage) = (column("AM1_A"), column("VC_V"));
    let mut checked = 0;
    for row in wave.rows() {
        assert!((row[current] - (5.0 - row[voltage]) / 1000.0).abs() < 1e-12);
        checked += usize::from(row[current] > 1e-3);
    }
    assert!(checked > 0);

    let sensor = apply(
        &rc,
        &revision,
        &[Operation::InsertInBranch {
            kind: "currentSensor".into(),
            terminals: ["R1.n".into(), "C1.p".into()],
            from: [160, 32],
            to: [256, 32],
        }],
    )
    .unwrap();
    assert_eq!(sensor.receipt.created, ["CS1"]);
    let drawn = layout(&sensor.document);
    for (ammeter, current_sensor) in [("AM1.p", "CS1.p"), ("AM1.n", "CS1.n")] {
        assert_eq!(
            charging.inspect().pin_nets[ammeter],
            drawn.pins[current_sensor].net_id
        );
    }
    assert_eq!(drawn.pins["CS1.out"].net_id, None);
    assert_eq!(drawn.pins["CS1.out"].signal_direction, Some("output"));

    // A stale segment, a reversed pair or a non two-terminal part changes nothing.
    for (op, target) in [
        (insert(["V1.n", "C1.n"], [128, 96], [384, 96]), "C1.n"),
        (insert(["C1.n", "V1.n"], [128, 96], [256, 96]), "V1.n"),
        (
            Operation::InsertInBranch {
                kind: "nmos".into(),
                terminals: ["R1.n".into(), "C1.p".into()],
                from: [160, 32],
                to: [256, 32],
            },
            "nmos",
        ),
    ] {
        let error =
            apply(&rc, &revision, &[Operation::Rotate { id: "R1".into() }, op]).unwrap_err();
        assert_eq!(
            (error.code, error.operation, error.target_id.as_deref()),
            ("operationFailed", Some(2), Some(target))
        );
        if target == "nmos" {
            assert_eq!(error.message, "expected a two-terminal part");
        }
    }
}

#[test]
fn remove_branch_disconnects_singletons_and_splits_a_t_junction() {
    let doc = Document::from_bytes(RC).unwrap();
    let revision = doc.revision();
    let drawn = layout(&doc);
    let cut = |segment: &Segment<'_>| Operation::RemoveBranch {
        terminals: segment.terminals.map(str::to_owned),
        from: segment.from,
        to: segment.to,
    };
    let input = drawn
        .segments
        .iter()
        .find(|segment| segment.net_id == "input")
        .unwrap();
    let ground = |from, to| {
        drawn
            .segments
            .iter()
            .find(|segment| segment.net_id == "ground" && segment.from == from && segment.to == to)
            .unwrap()
    };
    let root = ground([0, 96], [128, 96]);
    let right = ground([128, 96], [256, 96]);

    let edited = apply(&doc, &revision, &[cut(input), cut(right)]).unwrap();
    let pins = layout(&edited.document).pins;
    assert_eq!(pins["V1.p"].net_id, None);
    assert_eq!(pins["R1.p"].net_id, None);
    let nets = edited.document.layout_nets();
    assert_eq!(nets["ground"], ["GND.ref", "V1.n"]);
    assert_eq!(nets["net1"], ["C1.n", "VC.n"]);
    assert_eq!(nets["output"], doc.layout_nets()["output"]);
    assert_eq!(edited.receipt.nets.len(), 3);
    assert_eq!(edited.receipt.nets["input"].after, None);
    assert_eq!(
        edited.receipt.nets["ground"].after.as_ref(),
        Some(&nets["ground"])
    );
    assert_eq!(edited.receipt.nets["net1"].before, None);
    let undone = undo(
        &edited.document,
        &edited.receipt.after_revision,
        &revision,
        &doc,
    )
    .unwrap();
    assert_eq!(undone.document.to_bytes(), doc.to_bytes());

    // Two cuts on the same T must use the same drawing. The first removes the
    // original net, so after rerouting the second cut could no longer match.
    let mixed = apply(
        &doc,
        &revision,
        &[cut(root), cut(right), Operation::Delete { id: "R1".into() }],
    )
    .unwrap();
    let nets = mixed.document.layout_nets();
    assert!(!nets.contains_key("ground"));
    assert_eq!(nets["net1"], ["C1.n", "VC.n"]);
    assert_eq!(layout(&mixed.document).pins["V1.n"].net_id, None);
    assert_eq!(mixed.receipt.deleted, ["R1"]);
    assert_eq!(
        undo(
            &mixed.document,
            &mixed.receipt.after_revision,
            &revision,
            &doc
        )
        .unwrap()
        .document
        .to_bytes(),
        doc.to_bytes()
    );

    let invalid = Operation::RemoveBranch {
        terminals: right.terminals.map(str::to_owned),
        from: right.from,
        to: [384, 96],
    };
    let bytes = doc.to_bytes();
    let error = apply(&doc, &revision, &[cut(root), invalid]).unwrap_err();
    assert_eq!((error.code, error.operation), ("operationFailed", Some(2)));
    assert_eq!(doc.to_bytes(), bytes);
}

#[test]
fn insert_in_branch_leaves_unrouted_terminals_on_the_original_net() {
    // Review repro: G2 shares GND's position but its unmet bend fails to route.
    let mut fixture: Value = serde_json::from_slice(RC).unwrap();
    fixture["parts"]["G2"] = fixture["parts"]["GND"].clone();
    fixture["layout"]["G2"] = fixture["layout"]["GND"].clone();
    fixture["nets"]["ground"] = json!(["V1.n", "GND.ref", "G2.ref"]);
    fixture["bends"] = json!({"G2.ref":{"x":2,"y":5}});
    let doc = document(&fixture);
    let drawn = layout(&doc);
    assert!(
        drawn
            .issues
            .iter()
            .any(|issue| { issue.code == "routeFailed" && issue.targets[0].id == "G2.ref" })
    );
    let edited = apply(
        &doc,
        &doc.revision(),
        &[Operation::InsertInBranch {
            kind: "ammeter".into(),
            terminals: ["V1.n".into(), "GND.ref".into()],
            from: [0, 96],
            to: [0, 160],
        }],
    )
    .unwrap();
    let nets = edited.document.layout_nets();
    assert_eq!(nets["ground"], ["V1.n", "G2.ref", "AM1.p"]);
    assert_eq!(nets["net1"], ["AM1.n", "GND.ref"]);

    let removed = apply(
        &doc,
        &doc.revision(),
        &[Operation::RemoveBranch {
            terminals: ["V1.n".into(), "GND.ref".into()],
            from: [0, 96],
            to: [0, 160],
        }],
    )
    .unwrap();
    assert_eq!(removed.document.layout_nets()["ground"], ["V1.n", "G2.ref"]);
    assert_eq!(layout(&removed.document).pins["GND.ref"].net_id, None);
}

#[test]
fn insert_in_branch_rejects_an_ammeter_that_would_overlap_a_symbol() {
    let doc = document(&json!({
        "version": 19,
        "simulation": { "timeStep_s": 1e-6, "stopTime_s": 0.001 },
        "parts": {
            "R1": {"type":"resistor","parameters":{"resistance_ohm":1}},
            "R2": {"type":"resistor","parameters":{"resistance_ohm":1}}
        },
        "layout": {"R1":{"x":0,"y":0}, "R2":{"x":3,"y":0}},
        "nets": {"link":["R1.n","R2.p"]}
    }));
    let drawing = layout(&doc);
    let [segment] = drawing.segments.as_slice() else {
        panic!("expected one routed segment");
    };
    assert_eq!(segment.from[0].abs_diff(segment.to[0]), GRID_PITCH as u64);
    let error = apply(
        &doc,
        &drawing.revision,
        &[Operation::InsertInBranch {
            kind: "ammeter".into(),
            terminals: segment.terminals.map(str::to_owned),
            from: segment.from,
            to: segment.to,
        }],
    )
    .unwrap_err();
    assert_eq!(error.code, "operationFailed");
    assert!(error.message.contains("ammeter would overlap"));
}

#[test]
fn gain_mark_follows_the_input_side_of_the_triangle() {
    let mut fixture = json!({
        "version": 27, "parts": {"K": {"type":"gain", "parameters":{"gain":-0.0025}}},
        "nets": {}, "simulation": {"timeStep_s": 0.001, "stopTime_s": 1}
    });
    for rotation in [0, 90, 180, 270] {
        for mirror in [None, Some("horizontal"), Some("vertical")] {
            let mut placement = json!({"x":2, "y":3, "rotation":rotation});
            if let Some(axis) = mirror {
                placement["mirror"] = json!(axis);
            }
            fixture["layout"] = json!({"K":placement});
            let doc = document(&fixture);
            let drawing = layout(&doc);
            assert!(drawing.issues.is_empty(), "{:?}", drawing.issues);
            let symbol = &drawing.symbols[0];
            let Stroke::Polyline { points, .. } = &symbol.strokes[0] else {
                panic!("expected gain triangle");
            };
            assert_eq!(
                points.as_slice(),
                // As wide as the 40-unit body of every block (#1035); 44 before.
                &[[-20, -22], [20, 0], [-20, 22], [-20, -22]]
            );
            let mark = symbol.meter_mark.as_ref().unwrap();
            assert_eq!(mark.text, "K");
            let input = drawing.pins["K.in"].at;
            for (axis, center) in symbol.center.into_iter().enumerate() {
                assert_eq!(mark.at[axis], center + (input[axis] - center) / 4);
            }
        }
    }
}

#[test]
fn constant_value_labels_format_dimensionless_values() {
    let mut fixture: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/control-signals.litzsim"
    ))
    .unwrap();
    fixture["variables"] = json!({"command": 5});
    for (value, expected) in [
        (json!(0.0), "0"),
        (json!(-0.0), "0"),
        (json!(1.0), "1"),
        (json!(-2.5), "-2.5"),
        (json!(0.005), "0.005"),
        (json!(0.0025), "0.0025"),
        (json!(0.001234), "0.001234"),
        (json!(0.0123456), "0.01235"),
        (json!(0.123456), "0.1235"),
        (json!(12.3456), "12.35"),
        (json!(123.456), "123.5"),
        (json!(1234.5), "1234"),
        (json!(1234.6), "1235"),
        (json!(9999.9), "10000"),
        (json!(-0.001), "-0.001"),
        (json!(1200.0), "1200"),
        (json!(0.0005), "5e-4"),
        (json!(-0.000125), "-1.25e-4"),
        (json!(10000.0), "1e4"),
        (json!(-12000.0), "-1.2e4"),
        (json!("command / 2"), "2.5"),
    ] {
        fixture["parts"]["CONST1"]["parameters"]["value"] = value.clone();
        fixture["parts"]["GAIN1"]["parameters"]["gain"] = value.clone();
        let doc = document(&fixture);
        let drawing = layout(&doc);
        for id in ["CONST1", "GAIN1"] {
            let label = drawing
                .labels
                .iter()
                .find(|label| label.part_id == id && matches!(label.kind, LabelKind::Value))
                .expect("block has a value label");
            assert_eq!(label.text, expected, "{id} value {value}");
        }
    }
}

fn value_label<'a>(drawing: &'a Layout<'_>, id: &str) -> Option<&'a str> {
    drawing
        .labels
        .iter()
        .find(|label| label.part_id == id && matches!(label.kind, LabelKind::Value))
        .map(|label| label.text.as_str())
}

#[test]
fn unit_value_labels_use_si_prefixes_and_four_significant_digits() {
    let mut fixture: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/boost-dcm.litzsim")).unwrap();
    for (id, key, value, expected) in [
        ("C1", "capacitance_F", json!(2.2e-9), "2.2 nF"),
        ("C1", "capacitance_F", json!(4.7e-9), "4.7 nF"),
        ("C1", "capacitance_F", json!(470e-12), "470 pF"),
        ("C1", "capacitance_F", json!(22e-9), "22 nF"),
        ("C1", "capacitance_F", json!(1e-15), "1e-15 F"),
        ("R1", "resistance_ohm", json!(999.96e3), "1 MΩ"),
        ("R1", "resistance_ohm", json!(12345.6), "12.35 kΩ"),
        ("R1", "resistance_ohm", json!(1.5e12), "1.5e12 Ω"),
        ("V1", "voltage_V", json!(-0.0022), "-2.2 mV"),
        ("V1", "voltage_V", json!(-999.96), "-1 kV"),
        ("V1", "voltage_V", json!(0.0), "0 V"),
    ] {
        let mut fixture = fixture.clone();
        fixture["parts"][id]["parameters"][key] = value.clone();
        let doc = document(&fixture);
        assert_eq!(
            value_label(&layout(&doc), id),
            Some(expected),
            "{id} {value}"
        );
    }
    fixture["parts"]["Q1"]["parameters"]["onResistance_ohm"] = json!(0.01);
    fixture["parts"]["D1"]["parameters"] =
        json!({"forwardVoltage_V": 0.7, "onResistance_ohm": 0.05});
    let doc = document(&fixture);
    let drawing = layout(&doc);
    assert_eq!(value_label(&drawing, "Q1"), Some("10 mΩ"));
    assert_eq!(value_label(&drawing, "D1"), Some("700 mV 50 mΩ"));
}

#[test]
fn control_value_labels_show_each_blocks_distinguishing_values() {
    let fixture: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/buck-dual-loop.litzsim"
    ))
    .unwrap();
    let doc = document(&fixture);
    let drawing = layout(&doc);
    for (id, expected) in [
        // Limits that use variables show the calculated values.
        ("I_REF", Some("[0.25, 4]")),
        ("PI_I", Some("0.262+823/s")),
        ("LOAD", Some("2.5→1.667 @6 ms")),
        ("REF", Some("2500/s")),
        ("ZOH_V", Some("PWM @0")),
        ("ZOH_I", Some("PWM on-center")),
        // A unit gain and a signal-controlled resistor carry no value.
        ("VS", None),
        ("CS", None),
        ("VR1", None),
        ("D1", None),
        ("Q1", None),
    ] {
        assert_eq!(value_label(&drawing, id), expected, "{id}");
    }

    let mut fixture: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/buck-transfer-function.litzsim"
    ))
    .unwrap();
    let doc = document(&fixture);
    // The stored first-order lead-lag needs more than one short line.
    assert_eq!(value_label(&layout(&doc), "TF1"), None);
    let parts = &mut fixture["parts"];
    parts["TF1"]["parameters"] = json!({"expression": "1/(100u*s+1)"});
    parts["VS"]["parameters"]["gain"] = json!(0.5);
    parts["PI"]["parameters"]["ki"] = json!(-20);
    parts["CAR"]["parameters"]["phase_deg"] = json!(180);
    let doc = document(&fixture);
    let drawing = layout(&doc);
    for (id, expected) in [
        ("TF1", "1/(1e-4·s+1)"),
        ("VS", "0.5"),
        ("PI", "1-20/s"),
        ("CAR", "100 kHz 180°"),
        ("LIM", "[0.1, 0.9]"),
    ] {
        assert_eq!(value_label(&drawing, id), Some(expected), "{id}");
    }
}

/// The four turns and the two mirrors of a part at the origin.
fn orientations() -> Vec<Value> {
    let mut placements = Vec::new();
    for rotation in [0, 90, 180, 270] {
        for mirror in [None, Some("horizontal"), Some("vertical")] {
            let mut placement = json!({"x": 0, "y": 0, "rotation": rotation});
            if let Some(axis) = mirror {
                placement["mirror"] = json!(axis);
            }
            placements.push(placement);
        }
    }
    placements
}

/// One library part alone on its sheet. A port lives in a definition, so its sheet is
/// that definition.
fn library_sample(id: &str, kind: &str, mut part: Value, placement: &Value) -> Document {
    part["type"] = json!(kind);
    let mut file = json!(Document::new());
    let parts = json!({ id: part });
    let layout = json!({ id: placement });
    if matches!(kind, "port" | "inputPort" | "outputPort") {
        file["subcircuits"] = json!({"Stage": {"parts": parts, "nets": {}, "layout": layout}});
        document(&file).scoped("Stage").unwrap()
    } else {
        file["parts"] = parts;
        file["layout"] = layout;
        document(&file)
    }
}

#[test]
fn sensor_blocks_point_to_their_output_in_every_orientation() {
    for (sensor, meter, letter) in [
        ("voltageSensor", "voltmeter", "V"),
        ("currentSensor", "ammeter", "I"),
    ] {
        for placement in orientations() {
            let sample = |kind| {
                library_sample(
                    "P",
                    kind,
                    json!({"parameters": default_parameters(kind)}),
                    &placement,
                )
            };
            let instrument = sample(meter);
            let device = sample(sensor);
            let drawing = layout(&device);
            let symbol = &drawing.symbols[0];
            assert!(matches!(
                layout(&instrument).symbols[0].strokes[0],
                Stroke::Circle { radius: 20, .. }
            ));
            assert!(matches!(
                &symbol.strokes[0],
                Stroke::Polyline { points, .. }
                    if points == &[[-20, -20], [20, -20], [20, 20], [-20, 20], [-20, -20]]
            ));
            assert_eq!(symbol.meter_mark.as_ref().unwrap().text, letter);
            let part = device.layout_parts().next().unwrap();
            let [x, y] = drawing.pins["P.out"].at.map(|n| n / GRID_PITCH);
            let head = [
                [23 * x - 4 * y, 23 * y + 4 * x],
                [28 * x, 28 * y],
                [23 * x + 4 * y, 23 * y - 4 * x],
            ];
            assert!(
                symbol.strokes.iter().any(|stroke| {
                    let Stroke::Polyline { points, .. } = stroke else {
                        return false;
                    };
                    let sheet = points
                        .iter()
                        .map(|&p| part.placement.orient(p).map(i64::from));
                    sheet.clone().eq(head) || sheet.rev().eq(head)
                }),
                "{sensor} {placement}"
            );
        }
    }
}

fn default_parameters(kind: &str) -> Value {
    json!(crate::circuit::part_info(kind).unwrap())["defaultParameters"].clone()
}

/// Every kind of the library with its default parameters, then the variants that draw
/// other signs and leads: rectangular sums, divisions, more inputs and an angle output.
fn library_samples() -> Vec<(&'static str, Value)> {
    let mut samples: Vec<_> = crate::circuit::PART_KINDS
        .iter()
        .filter(|kind| **kind != "subcircuit")
        .map(|&kind| (kind, default_parameters(kind)))
        .collect();
    let mut sine = default_parameters("sine");
    sine["thetaOutput"] = json!("zeroToTwoPi");
    samples.extend([
        (
            "sum",
            json!({"inputs": "++|--", "iconShape": "rectangular"}),
        ),
        ("sum", json!({"inputs": "+-", "iconShape": "rectangular"})),
        ("sum", json!({"inputs": "+-+", "iconShape": "round"})),
        (
            "multiply",
            json!({"inputs": "*/", "iconShape": "rectangular"}),
        ),
        ("multiply", json!({"inputs": "|*/", "iconShape": "round"})),
        (
            "mathFunction",
            json!({"expression": "x1+x2+x3", "inputCount": 3}),
        ),
        ("and", json!({"inputCount": 3})),
        ("or", json!({"inputCount": 8})),
        ("xor", json!({"inputCount": 5})),
        ("sine", sine),
    ]);
    for legs in [3, 6] {
        let mut modulator = default_parameters("phaseShiftPwm");
        modulator["legs"] = json!(legs);
        samples.push(("phaseShiftPwm", modulator));
    }
    samples
}

/// A leg adds two gate rows below and its phase on the first of them. The terminals
/// of the other legs stay, so two legs keep the terminals of the files before v31
/// and a wired block can take another leg.
#[test]
fn a_phase_shift_pwm_grows_downward_by_a_leg() {
    let unturned = json!({"x": 0, "y": 0});
    for legs in 2..=6_i64 {
        let mut parameters = default_parameters("phaseShiftPwm");
        parameters["legs"] = json!(legs);
        let sample = library_sample(
            "P",
            "phaseShiftPwm",
            json!({"parameters": parameters}),
            &unturned,
        );
        let drawing = layout(&sample);
        assert!(drawing.issues.is_empty(), "{legs}: {:?}", drawing.issues);
        let column = |pins: &[&str], x: i64, rows: Vec<i64>| {
            assert_eq!(pins.len(), rows.len(), "{legs}");
            for (pin, y) in pins.iter().zip(rows) {
                assert_eq!(
                    drawing.pins[&format!("P.{pin}")].at,
                    [x, y],
                    "{legs}: {pin}"
                );
            }
        };
        let commands = ["frequency", "phase", "phase3", "phase4", "phase5", "phase6"];
        let rows = |rows: &[i64]| rows.iter().map(|row| row * GRID_PITCH).collect();
        column(
            &commands[..legs as usize],
            -GRID_PITCH,
            rows(&[-1, 1, 3, 5, 7, 9][..legs as usize]),
        );
        let gates = crate::circuit::PHASE_SHIFT_GATES;
        column(
            &gates[..2 * legs as usize],
            GRID_PITCH,
            rows(&[-2, -1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10][..2 * legs as usize]),
        );
        assert_eq!(drawing.pins.len() as i64, 3 * legs);
        // The body holds every row and each terminal has its name inside it.
        let Rect { min, max } = drawing.symbols[0].bounds;
        assert_eq!([min[0], max[0]], [-GRID_PITCH, GRID_PITCH], "{legs}");
        let bottom = (2 * legs - 2) * GRID_PITCH + 10;
        assert_eq!([min[1], max[1]], [-2 * GRID_PITCH - 10, bottom], "{legs}");
        let names: BTreeSet<_> = drawing.labels.iter().map(|label| &*label.text).collect();
        let expected = ["f", "φ", "φ3", "φ4", "φ5", "φ6"][..legs as usize]
            .iter()
            .copied()
            .chain(gates[..2 * legs as usize].iter().map(|gate| &gate[4..]));
        for name in expected {
            assert!(names.contains(name), "{legs}: {name} in {names:?}");
        }
    }
}

/// Terminals are what wires and files refer to, so a change of a symbol must not move
/// them. v29 moved only the output of the comparator.
#[test]
fn terminals_stay_on_their_grid_points_in_every_orientation() {
    let table: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/layout/terminal-offsets.json"
    ))
    .unwrap();
    let kinds = crate::circuit::PART_KINDS;
    assert_eq!(table.as_object().unwrap().len(), kinds.len() - 1);
    for &kind in kinds.iter().filter(|kind| **kind != "subcircuit") {
        for placement in orientations() {
            let sample = library_sample(
                "P",
                kind,
                json!({"parameters": default_parameters(kind)}),
                &placement,
            );
            let turn = sample.layout_parts().next().unwrap().placement;
            let expected: BTreeMap<String, Point> = table[kind]
                .as_object()
                .unwrap_or_else(|| panic!("{kind}: no recorded terminals"))
                .iter()
                .map(|(pin, at)| {
                    let local = [0, 1].map(|axis| at[axis].as_i64().unwrap() as i32);
                    (format!("P.{pin}"), turn.orient(local).map(i64::from))
                })
                .collect();
            let drawn: BTreeMap<String, Point> = layout(&sample)
                .pins
                .iter()
                .map(|(id, pin)| (id.clone(), pin.at))
                .collect();
            assert_eq!(drawn, expected, "{kind} {placement}");
        }
    }
}

/// A polyline as offsets from its first point, read from its lower end.
fn shape(mut points: Vec<[i32; 2]>) -> Vec<[i32; 2]> {
    if points.last() < points.first() {
        points.reverse();
    }
    let [x, y] = points[0];
    points.iter().map(|at| [at[0] - x, at[1] - y]).collect()
}

/// The marks of a symbol that read like text, as they stand on the sheet however the
/// part is placed. Every kind is listed, so a new part has to say what it draws.
fn upright_marks(part: &crate::circuit::LayoutPart<'_>) -> Vec<Vec<[i32; 2]>> {
    use PartKind::*;
    let bar = vec![[0, 0], [8, 0]];
    let post = vec![[0, 0], [0, 8]];
    let quarter = part.placement.rotation.unwrap_or_default() % 180 != 0;
    match part.kind {
        // A + over a −, each beside its own terminal.
        Comparator | SignalVoltage => vec![bar.clone(), post, bar],
        Sum | Multiply => {
            let list = part.input_list.as_ref().expect("input list");
            let mut marks = Vec::new();
            if !list.round && !list.product {
                marks.push(shape(vec![[6, -8], [-6, -8], [1, 0], [-6, 8], [6, 8]]));
            }
            for operator in list.operators() {
                match operator {
                    b'+' => marks.extend([bar.clone(), post.clone()]),
                    // The bar of a − and of a ÷.
                    b'-' | b'/' => marks.push(bar.clone()),
                    // A × looks the same after every turn.
                    _ => {}
                }
            }
            marks
        }
        Pwm | DutyPwm => {
            // The flats shorten where the body is narrower across a quarter turn.
            let end = if quarter { 11 } else { 13 };
            vec![shape(vec![
                [-end, 6],
                [-7, 6],
                [-7, -6],
                [7, -6],
                [7, 6],
                [end, 6],
            ])]
        }
        PhaseShiftPwm => vec![
            shape(vec![
                [-13, -6],
                [-8, -6],
                [-8, -16],
                [4, -16],
                [4, -6],
                [13, -6],
            ]),
            shape(vec![
                [-13, 16],
                [-4, 16],
                [-4, 6],
                [8, 6],
                [8, 16],
                [13, 16],
            ]),
        ],
        DigitalPwm => vec![
            shape(vec![[-6, 6], [-3, 6], [-3, -6], [3, -6], [3, 6], [6, 6]]),
            shape(vec![[-6, -6], [-4, -6], [-4, 6], [4, 6], [4, -6], [6, -6]]),
        ],
        // The ∫ is drawn with curves: `integrator_strokes_stay_upright_in_every_orientation`.
        Integrator => vec![],
        // The picture of a device or of a waveform turns with the part it draws, and the
        // letters of the other blocks are text, which the next test checks.
        DcCurrent | Dc | Sine | SignalCurrent | Resistor | VariableResistor | Inductor
        | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Carrier
        | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant
        | Step | Ramp | Sampler | Limiter | Not | And | Or | Xor | Port | InputPort
        | OutputPort | Subcircuit | Gain | Pi | LowPassFilter | NotchFilter | PrController
        | Type2 | LeadLag | TransferFunction | AcInjection | MathFunction | Sin | Cos | Atan2
        | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta => {
            vec![]
        }
    }
}

#[test]
fn letters_and_signs_stand_upright_in_every_orientation() {
    for (kind, parameters) in library_samples() {
        for placement in orientations() {
            let case = format!("{kind} {parameters} {placement}");
            let sample = library_sample("P", kind, json!({"parameters": parameters}), &placement);
            let drawing = layout(&sample);
            let part = sample.layout_parts().next().unwrap();
            // Text is level. Only the name inside a net label or a port follows a body
            // that a quarter turn stands on its end, and then reads upward.
            let tag = matches!(
                part.kind,
                PartKind::Label | PartKind::Port | PartKind::InputPort | PartKind::OutputPort
            );
            let quarter = part.placement.orient([1, 0])[0] == 0;
            for label in &drawing.labels {
                assert_eq!(
                    label.rotation,
                    (tag && quarter).then_some(-90),
                    "{case}: {}",
                    label.text
                );
            }
            // Each sign is drawn once, as it stands on an unturned part.
            let drawn: Vec<_> = drawing.symbols[0]
                .strokes
                .iter()
                .filter_map(|stroke| match stroke {
                    Stroke::Polyline { points, .. } => Some(shape(
                        points.iter().map(|&at| part.placement.orient(at)).collect(),
                    )),
                    _ => None,
                })
                .collect();
            let expected = upright_marks(&part);
            for mark in &expected {
                let count =
                    |shapes: &[Vec<[i32; 2]>]| shapes.iter().filter(|shape| *shape == mark).count();
                assert_eq!(count(&drawn), count(&expected), "{case}: {mark:?}");
            }
        }
    }
}

/// The filled heads that lie on the lead between a terminal and `end`, as sets of corners.
fn heads_on(symbol: &Symbol<'_>, tip: [i32; 2], end: [i32; 2]) -> Vec<BTreeSet<[i32; 2]>> {
    let reach = Rect::between(tip.map(i64::from), end.map(i64::from));
    let reach = Rect::between(add(reach.min, [-2; 2]), add(reach.max, [2; 2]));
    symbol
        .strokes
        .iter()
        .filter_map(|stroke| match stroke {
            Stroke::FilledTriangle { points } => Some(points),
            _ => None,
        })
        .filter(|points| {
            points
                .iter()
                .all(|at| reach.intersection(Rect::point(at.map(i64::from))).is_some())
        })
        .map(|points| points.iter().copied().collect())
        .collect()
}

/// A signal's direction is drawn once: a head where the lead of each input meets the
/// body, pointing into it, and nothing on an output. `symbol` is unturned.
fn check_arrowheads(drawing: &Layout<'_>, symbol: &Symbol<'_>, case: &str) {
    assert_eq!((symbol.rotation, symbol.mirror), (0, None), "{case}");
    for (id, pin) in drawing
        .pins
        .iter()
        .filter(|(_, pin)| pin.part_id == symbol.id)
    {
        let Some(direction) = pin.signal_direction else {
            continue;
        };
        let tip = [0, 1].map(|axis| (pin.at[axis] - symbol.center[axis]) as i32);
        let lead = symbol
            .strokes
            .iter()
            .find_map(|stroke| match stroke {
                Stroke::Polyline { points, .. } if points.len() == 2 && points.contains(&tip) => {
                    points.iter().copied().find(|at| *at != tip)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{case}: {id} has no straight lead"));
        // The wiper of a variable resistor stops short of the zigzag, past its lead.
        let end = if symbol.kind == PartKind::VariableResistor {
            [0, -13]
        } else {
            lead
        };
        let heads = heads_on(symbol, tip, end);
        // The gate keeps the standard transistor symbol.
        if direction == "output" || symbol.kind == PartKind::Nmos {
            assert!(heads.is_empty(), "{case}: {id} {heads:?}");
            continue;
        }
        let along = [0, 1].map(|axis| (end[axis] - tip[axis]).signum());
        let across = [along[1], along[0]];
        let at = |back: i32, side: i32| {
            [0, 1].map(|axis| end[axis] - along[axis] * back + across[axis] * side)
        };
        // Seven long and seven wide once the two-unit line is drawn around it.
        let head = BTreeSet::from([at(2, 0), at(6, 2), at(6, -2)]);
        assert_eq!(heads, [head], "{case}: {id}");
    }
}

#[test]
fn each_signal_input_has_one_arrowhead_and_no_output_has_one() {
    let unturned = json!({"x": 0, "y": 0});
    for (kind, parameters) in library_samples() {
        let sample = library_sample("P", kind, json!({"parameters": parameters}), &unturned);
        let drawing = layout(&sample);
        let case = format!("{kind} {parameters}");
        check_arrowheads(&drawing, &drawing.symbols[0], &case);
        // Turning a part turns its heads with the leads and adds none.
        let heads = |drawing: &Layout<'_>| {
            let strokes = drawing.symbols[0].strokes.iter();
            strokes
                .filter(|stroke| matches!(stroke, Stroke::FilledTriangle { .. }))
                .count()
        };
        for placement in orientations() {
            let turned = library_sample("P", kind, json!({"parameters": parameters}), &placement);
            assert_eq!(
                heads(&layout(&turned)),
                heads(&drawing),
                "{case} {placement}"
            );
        }
    }
    // A subcircuit block draws the same heads on the terminals of its definition.
    let system: Value = serde_json::from_slice(include_bytes!(
        "../../../../examples/pfc-cllc-system.litzsim"
    ))
    .unwrap();
    let stage = document(&system).scoped("PFC").unwrap();
    let drawing = layout(&stage);
    let block = drawing
        .symbols
        .iter()
        .find(|symbol| symbol.id == "X1")
        .unwrap();
    let directions: BTreeSet<_> = drawing
        .pins
        .values()
        .filter(|pin| pin.part_id == "X1")
        .filter_map(|pin| pin.signal_direction)
        .collect();
    assert_eq!(directions, BTreeSet::from(["input", "output"]));
    check_arrowheads(&drawing, block, "PFC/X1");
}

/// A port carries its name inside its body like a net label, so the body grows with the
/// name, away from the terminal. The name is the symbol: `showName` does not hide it.
#[test]
fn a_port_body_encloses_its_name_in_every_orientation() {
    for kind in ["port", "inputPort", "outputPort"] {
        for name in ["P", "Vbus_sense_filtered_2"] {
            for placement in orientations() {
                let case = format!("{kind} {name} {placement}");
                let part = json!({"parameters": default_parameters(kind), "showName": false});
                let sample = library_sample(name, kind, part, &placement);
                let drawing = layout(&sample);
                assert!(drawing.issues.is_empty(), "{case}: {:?}", drawing.issues);
                let symbol = &drawing.symbols[0];
                let [label] = drawing.labels.as_slice() else {
                    panic!("{case}: {:?}", drawing.labels);
                };
                assert!(matches!(label.kind, LabelKind::Id), "{case}");
                assert_eq!(label.text, name, "{case}");
                assert_eq!(symbol.meter_mark.as_ref().map(|mark| &mark.text), None);
                // The tinted outline is the body: 26 high, with a four-unit margin at each end of the text.
                let turn = sample.layout_parts().next().unwrap().placement;
                let bodies: Vec<_> = symbol
                    .strokes
                    .iter()
                    .filter_map(|stroke| match stroke {
                        Stroke::Polyline {
                            points, tint: true, ..
                        } => Some(points),
                        _ => None,
                    })
                    .collect();
                let [outline] = bodies.as_slice() else {
                    panic!("{case}: one tinted body");
                };
                assert_eq!(outline.first(), outline.last(), "{case}: closed");
                let body = outline
                    .iter()
                    .map(|&at| Rect::point(turn.orient(at).map(i64::from)))
                    .reduce(Rect::union)
                    .unwrap();
                let along = usize::from(label.rotation.is_some());
                assert_eq!(body.max[1 - along] - body.min[1 - along], 26, "{case}");
                // Pointed ends take eight units each beyond the text and its margin.
                let text = label.bounds.max[along] - label.bounds.min[along];
                let points = if kind == "port" { 16 } else { 8 };
                assert_eq!(
                    body.max[along] - body.min[along],
                    text + 8 + points,
                    "{case}"
                );
                assert_eq!(
                    body.intersection(label.bounds),
                    Some(label.bounds),
                    "{case}"
                );
                // The text box is 22 high, so two units remain above and below it.
                for (axis, room) in [(along, 4), (1 - along, 2)] {
                    assert!(label.bounds.min[axis] - body.min[axis] >= room, "{case}");
                    assert!(body.max[axis] - label.bounds.max[axis] >= room, "{case}");
                }
                // The terminal stays one grid pitch from the center, 12 units off the body.
                let pin = drawing.pins[&format!("{name}.p")].at;
                assert_eq!(pin[0].abs() + pin[1].abs(), GRID_PITCH, "{case}");
                let gap =
                    [0, 1].map(|axis| (body.min[axis] - pin[axis]).max(pin[axis] - body.max[axis]));
                assert_eq!(gap[along], 12, "{case}");
                // Edits that keep symbols apart see the same box as the drawing.
                let part = sample.layout_parts().next().unwrap();
                let edited = symbols::ink_bounds(
                    part.kind,
                    part.placement,
                    None,
                    None,
                    tag_text(part.kind, part.id, part.parameters),
                    false,
                    None,
                )
                .reduce(Rect::union)
                .unwrap();
                assert_eq!(edited, symbol.bounds, "{case}");
            }
        }
    }
}

#[test]
fn findings_name_the_terminals_and_measure_of_each_kind() {
    let mut file: Value =
        serde_json::from_slice(include_bytes!("../../../../examples/obc-fast.litzsim")).unwrap();
    let sheet = &mut file["subcircuits"]["CLLC"];
    // Pin the bus rail to a step: the port's row, then the row of the parts.
    sheet["routes"]["net1"] = json!({
        "points": [[1, 2], [6, 2], [6, 4], [6, 5], [14, 4], [14, 5]],
        "edges": [[0, 1], [1, 2], [2, 3], [2, 4], [4, 5]],
        "pins": {"bus.p": 0, "LinkSense.p": 3, "Input.p": 5}
    });
    let place = &mut sheet["layout"];
    place["bus"]["y"] = json!(2);
    place["TagCS"]["x"] = json!(44);
    place["Tagfb"]["x"] = json!(1);
    place["Tagfb"].as_object_mut().unwrap().remove("mirror");
    place["DeltaHz"]["y"] = json!(12);
    place["Tagfreq"]["y"] = json!(11);
    let sheet = document(&file).scoped("CLLC").unwrap();
    assert_eq!(
        json!(layout(&sheet).quality.findings),
        json!([
            {"code":"jog","netId":"DeltaHzDrive","pins":["DeltaHz.out","FreqPath.in"],"offsetGrid":1},
            {"code":"railStep","netId":"net1","pins":["bus.p","Input.p"],"offsetGrid":2},
            {"code":"farApart","netId":"net21","pins":["CS.out","TagCS.p"],"lengthGrid":12},
            {"code":"labelDetour","netId":"net24","pins":["Tagfb.p","AVG.in"],"bendCount":4},
        ])
    );
}

/// Every drawing the plugin ships follows the placement rules.
#[test]
fn examples_follow_the_placement_rules() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_none_or(|extension| extension != "litzsim")
        {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let file = Document::from_bytes(&bytes).unwrap();
        let definitions = file.circuit().subcircuits.keys();
        let sheets = std::iter::once((name.to_owned(), None))
            .chain(definitions.map(|id| (format!("{name}/{id}"), Some(id))));
        for (sheet, id) in sheets {
            let scoped = id.map(|id| file.scoped(id).unwrap());
            let findings = layout(scoped.as_ref().unwrap_or(&file)).quality.findings;
            if !findings.is_empty() {
                found.push(format!("{sheet} {}: {}", findings.len(), json!(findings)));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
