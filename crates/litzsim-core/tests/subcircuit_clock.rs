//! PWM sample clocks that cross a subcircuit boundary: the runs of two
//! examples split between blocks, and the edits that keep each reference.
use super::document;
use litzsim_core::circuit::{Document, EditResult, Error, Operation, apply_in, copy, undo};
use litzsim_core::{solver, waves::Waveform};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const DUAL: &str = include_str!("../../../examples/buck-dual-loop.litzsim");
const DIGITAL: &str = include_str!("../../../examples/digital-pwm-buck.litzsim");
const DUAL_CONTROL: [&str; 8] = [
    "REF", "ERR_V", "PI_V", "I_REF", "ERR_I", "PI_I", "ZOH_I", "ZOH_V",
];
const DIGITAL_CONTROL: [&str; 4] = ["REF", "ERR", "PI_V", "ZOH_V"];

fn apply(document: &Document, scope: Option<&str>, ops: Value) -> Result<EditResult, Error> {
    let ops: Vec<Operation> = serde_json::from_value(ops).unwrap();
    apply_in(document, &document.revision(), &ops, scope)
}

/// Apply, then save and reopen: every accepted edit has to survive a file.
fn edit(document: &Document, scope: Option<&str>, ops: Value) -> Document {
    let edited = apply(document, scope, ops).unwrap().document;
    let bytes = edited.to_bytes();
    assert_eq!(Document::from_bytes(&bytes).unwrap().to_bytes(), bytes);
    edited
}

fn refused(document: &Document, scope: Option<&str>, ops: Value, reason: &str) -> Error {
    let before = document.to_bytes();
    let error = apply(document, scope, ops).unwrap_err();
    assert_eq!(error.reason, Some(reason), "{error:?}");
    assert_eq!(document.to_bytes(), before);
    error
}

fn fold(document: &Document, ids: &[&str], name: &str) -> Document {
    edit(
        document,
        None,
        json!([{"op":"createSubcircuit","ids":ids,"name":name}]),
    )
}

/// The PWM each part really follows in the circuit the solver runs.
fn followed(document: &Document) -> BTreeMap<String, String> {
    let flat = document.flat_json().unwrap();
    flat["parts"]
        .as_object()
        .unwrap()
        .iter()
        .filter_map(|(id, part)| {
            ["soc", "sampleClock"]
                .iter()
                .find_map(|key| part["parameters"][*key]["pwm"].as_str())
                .map(|pwm| (id.clone(), pwm.to_owned()))
        })
        .collect()
}

fn pairs(items: &[(&str, &str)]) -> BTreeMap<String, String> {
    items
        .iter()
        .map(|(a, b)| ((*a).into(), (*b).into()))
        .collect()
}

/// The example's ID of a part that folding moved or expanding renamed.
fn original_id(id: &str) -> &str {
    let mut id = id;
    while let Some(rest) = id.strip_prefix('X') {
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        id = &rest[1..];
    }
    id
}

/// The example with every ID written as the split circuit's path, but `-` for
/// `/`. Both sort the same way, so the solver numbers both circuits alike.
fn relabelled(source: &Value, split: &Document) -> Document {
    let flat = split.flat_json().unwrap();
    let mut circuit = source.clone();
    let names: BTreeMap<_, _> = flat["parts"]
        .as_object()
        .unwrap()
        .keys()
        .map(|path| (original_id(path).to_owned(), path.replace('/', "-")))
        .collect();
    let parts = std::mem::take(circuit["parts"].as_object_mut().unwrap());
    assert_eq!(names.len(), parts.len());
    circuit["parts"] = parts
        .into_iter()
        .map(|(id, mut part)| {
            for key in ["soc", "sampleClock"] {
                if let Some(pwm) = part["parameters"][key]["pwm"].as_str() {
                    part["parameters"][key]["pwm"] = names[pwm].clone().into();
                } else if part["parameters"][key].is_null() {
                    part["parameters"].as_object_mut().unwrap().remove(key);
                }
            }
            (names[&id].clone(), part)
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    // Folding can join a terminal to another wire of the same label, so take
    // the split circuit's wires and check them against the example's below.
    circuit["nets"] = flat["nets"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, pins)| {
            let pins: Vec<_> = pins
                .as_array()
                .unwrap()
                .iter()
                .map(|pin| pin.as_str().unwrap().replace('/', "-"))
                .collect();
            (id.replace('/', "-"), json!(pins))
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    circuit["layout"] = json!({});
    circuit.as_object_mut().unwrap().remove("routes");
    let circuit = document(&circuit);
    assert_eq!(connected(&circuit), connected(&document(source)));
    circuit
}

/// The groups of connected terminals, by the example's part IDs. A label pair
/// only joins two wires, so leave the tags themselves out.
fn connected(document: &Document) -> BTreeSet<BTreeSet<String>> {
    let mut groups = BTreeMap::<_, BTreeSet<String>>::new();
    for (pin, net) in document.inspect().resolved_pin_nets {
        let pin = pin.replace('-', "/");
        let pin = original_id(&pin);
        if let Some(net) = net
            && !pin.starts_with("Tag_")
        {
            groups.entry(net.to_owned()).or_default().insert(pin.into());
        }
    }
    groups.into_values().collect()
}

struct Run {
    names: Vec<String>,
    wave: Waveform,
}

fn run(document: &Document) -> Run {
    let wave = solver::simulate(document, || false).unwrap();
    let names = wave
        .channels()
        .iter()
        .map(|channel| original_id(&channel.name.replace('-', "/")).to_owned())
        .collect();
    Run { names, wave }
}

fn column(run: &Run, index: usize) -> impl Iterator<Item = f64> + '_ {
    run.wave.rows().map(move |row| row[index])
}

/// Same rows, times, gates and sampling instants as the example, and
/// continuous values within the limit the design record fixed beforehand.
fn assert_same_as_example(split: &Run, example: &Run, exact: &[&str], case: &str) {
    let time = |run: &Run| -> Vec<u64> { run.wave.rows().map(|row| row[0].to_bits()).collect() };
    assert!(time(split) == time(example), "{case}: row times differ");
    let sorted = |run: &Run| run.names.iter().cloned().collect::<BTreeSet<_>>();
    assert_eq!(sorted(split), sorted(example), "{case}");
    for (at, name) in example.names.iter().enumerate() {
        let index = split.names.iter().position(|other| other == name).unwrap();
        let expected: Vec<_> = column(example, at).collect();
        let actual: Vec<_> = column(split, index).collect();
        let peak = expected.iter().fold(0.0f64, |peak, v| peak.max(v.abs()));
        let limit = f64::max(1e-9, peak * 1e-9);
        let error = expected
            .iter()
            .zip(&actual)
            .map(|(a, b)| (a - b).abs())
            .fold(
                0.0,
                |worst: f64, e| if e.is_nan() { f64::NAN } else { worst.max(e) },
            );
        assert!(error <= limit, "{case}: {name} differs by {error:e}");
        if exact.iter().any(|id| name.starts_with(id)) {
            assert_eq!(error, 0.0, "{case}: gate {name}");
        }
    }
}

fn assert_same_bytes(split: &Run, flat: &Run, case: &str) {
    assert_eq!(split.names, flat.names, "{case}");
    assert_eq!(split.wave.rows().len(), flat.wave.rows().len(), "{case}");
    for (row, (a, b)) in split.wave.rows().zip(flat.wave.rows()).enumerate() {
        let same = a
            .iter()
            .map(|v| v.to_bits())
            .eq(b.iter().map(|v| v.to_bits()));
        assert!(same, "{case}: row {row}");
    }
}

/// Split one example every way the design record lists, at one PWM frequency.
fn compare_splits(text: &str, control: &[&str], pwm: &str, load: Option<&str>, scale: f64) {
    let mut source: Value = serde_json::from_str(text).unwrap();
    let frequency = &mut source["parts"][pwm]["parameters"]["frequency_Hz"];
    *frequency = (frequency.as_f64().unwrap() * scale).into();
    for id in control {
        source["parts"][*id]["record"]["output"] = true.into();
    }
    let original = document(&source);
    let clocks = followed(&original);
    let example = run(&original);
    let stop = source["simulation"]["stopTime_s"].as_f64().unwrap();
    assert!((example.wave.last_time().unwrap() - stop).abs() <= stop * 1e-12);

    let controller = fold(&original, control, "Controller");
    let modulator = fold(&original, &[pwm], "Modulator");
    let both = fold(&controller, &[pwm], "Modulator");
    let reversed = fold(&modulator, control, "Controller");
    let expand = |document: &Document, id: &str| {
        edit(document, None, json!([{"op":"expandSubcircuit","id":id}]))
    };
    let mut cases = vec![
        ("controller", controller),
        ("PWM", modulator),
        ("expanded", expand(&expand(&both, "X1"), "X2")),
        ("expanded, PWM first", expand(&expand(&both, "X2"), "X1")),
        ("controller, then PWM", both),
        ("PWM, then controller", reversed),
    ];
    if load.is_some() {
        let ids: Vec<_> = control.iter().copied().chain([pwm]).collect();
        cases.push(("load outside", fold(&original, &ids, "Regulator")));
    }
    let compare = |name: &str, split: Document| {
        let case = format!("{pwm} x{scale}, {name}");
        let mapped = followed(&split)
            .iter()
            .map(|(id, pwm)| (original_id(id).to_owned(), original_id(pwm).to_owned()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(mapped, clocks, "{case}");
        let split_run = run(&split);
        assert_same_as_example(&split_run, &example, &[pwm, "Q"], &case);
        // A held output changes only when its clock ticks.
        for id in clocks.keys().filter(|id| control.contains(&id.as_str())) {
            let ticks = |run: &Run| -> Vec<usize> {
                let index = run
                    .names
                    .iter()
                    .position(|name| name == &format!("{id}_out"));
                let held: Vec<_> = column(run, index.unwrap()).collect();
                (1..held.len())
                    .filter(|&i| held[i] != held[i - 1])
                    .collect()
            };
            assert!(
                ticks(&split_run) == ticks(&example),
                "{case}: ticks of {id}"
            );
        }
        assert_same_bytes(&split_run, &run(&relabelled(&source, &split)), &case);
    };
    std::thread::scope(|scope| {
        for (name, split) in cases {
            scope.spawn(move || compare(name, split));
        }
    });
}

#[test]
fn subcircuit_splits_of_the_dual_loop_buck_run_like_the_example() {
    for scale in [1.0, 0.8] {
        compare_splits(DUAL, &DUAL_CONTROL, "PWM", Some("LOAD"), scale);
    }
}

#[test]
fn subcircuit_splits_of_the_digital_buck_run_like_the_example() {
    for scale in [1.0, 0.8] {
        compare_splits(DIGITAL, &DIGITAL_CONTROL, "DPWM1", None, scale);
    }
}

/// Two controllers and two PWMs without a power stage: SA follows PA, SB
/// follows PB, and the ramp input shows each sampling instant in the output.
fn pair_of_loops() -> Value {
    let sampler = |pwm: &str| {
        json!({"type":"sampler","parameters":{"soc":{"mode":"onCenter","pwm":pwm}},
               "record":{"output":true}})
    };
    let pwm = |hz: f64| json!({"type":"pwm","parameters":{"frequency_Hz":hz,"duty":0.4}});
    json!({
        "version":27,
        "simulation":{"timeStep_s":1e-6,"stopTime_s":1e-3},
        "parts":{
            "R":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1,"finalValue":1}},
            "SA":sampler("PA"), "SB":sampler("PB"),
            "PA":pwm(1e4), "PB":pwm(3e4)
        },
        "nets":{"r":["R.out","SA.in","SB.in"]},
        "layout":{"R":{"x":0,"y":0},"SA":{"x":8,"y":0},"SB":{"x":8,"y":8},
                  "PA":{"x":0,"y":16},"PB":{"x":8,"y":16}}
    })
}

fn sampled(document: &Document, name: &str) -> Vec<u64> {
    let wave = solver::simulate(document, || false).unwrap();
    let index = wave.channels().iter().position(|c| c.name == name);
    let index = index.unwrap_or_else(|| panic!("no channel {name}"));
    wave.rows().map(|row| row[index].to_bits()).collect()
}

/// One definition `Hold` on two blocks: X1 follows PA and X2 follows PB.
fn shared_hold() -> Document {
    let folded = fold(&document(&pair_of_loops()), &["SA"], "Hold");
    edit(
        &folded,
        None,
        json!([
            {"op":"delete","id":"SB"},
            {"op":"add","type":"subcircuit","definition":"Hold","clockInputs":{"sync":"PB"},"grid":[8,8]},
            {"op":"connect","a":"R.out","b":"X2.r"}
        ]),
    )
}

#[test]
fn subcircuit_uses_of_one_definition_follow_their_own_pwm() {
    let flat = document(&pair_of_loops());
    let shared = shared_hold();
    let expected = [sampled(&flat, "SA_out"), sampled(&flat, "SB_out")];
    assert_ne!(expected[0], expected[1]);
    let clocks = [("X1/SA", "PA"), ("X2/SA", "PB")];
    assert_eq!(followed(&shared), pairs(&clocks));
    assert_eq!(sampled(&shared, "X1/SA_out"), expected[0]);
    assert_eq!(sampled(&shared, "X2/SA_out"), expected[1]);

    // Two levels: the outer blocks pass their own input down, and both PWMs
    // sit in blocks of their own.
    let nested = edit(
        &shared,
        None,
        json!([
            {"op":"createSubcircuit","ids":["X1"],"name":"Outer"},
            {"op":"createSubcircuit","ids":["PA"],"name":"ClockA"},
            {"op":"createSubcircuit","ids":["PB"],"name":"ClockB"}
        ]),
    );
    let stored = serde_json::to_value(&nested).unwrap();
    let clocks = followed(&nested);
    assert_eq!(clocks.len(), 2);
    let outer = clocks.keys().find(|id| id.ends_with("/X1/SA")).unwrap();
    let block = outer.split('/').next().unwrap();
    assert_eq!(
        stored["subcircuits"]["Outer"]["parts"]["X1"]["clockInputs"],
        json!({"sync":"@sync"})
    );
    let source = stored["parts"][block]["clockInputs"]["sync"]
        .as_str()
        .unwrap();
    assert!(source.ends_with("/PA"));
    assert_eq!(clocks[outer], source);
    assert_eq!(sampled(&nested, &format!("{outer}_out")), expected[0]);
    assert_eq!(sampled(&nested, "X2/SA_out"), expected[1]);
    let info = serde_json::to_value(nested.inspect()).unwrap();
    assert_eq!(
        info["subcircuits"]["Outer"]["clockInputs"],
        json!({"sync":{"type":"pwm","consumers":["X1"]}})
    );
    assert_eq!(
        info["instances"][format!("{block}/X1")]["clockInputs"],
        json!({"sync":source})
    );

    // Expanding one level hands the block's own PWM to what it contained.
    let expanded = edit(&nested, None, json!([{"op":"expandSubcircuit","id":block}]));
    assert_eq!(expanded.inspect().document.to_bytes(), expanded.to_bytes());
    let clocks = followed(&expanded);
    let inner = clocks.keys().find(|id| *id != "X2/SA").unwrap();
    assert_eq!(clocks[inner], source);
    // Expanding a block whose PWM others follow gives them its new ID.
    let holder = source.split('/').next().unwrap();
    let expanded = edit(
        &expanded,
        None,
        json!([{"op":"expandSubcircuit","id":holder}]),
    );
    assert_eq!(followed(&expanded)[inner], format!("{holder}_PA"));
    assert_eq!(sampled(&expanded, &format!("{inner}_out")), expected[0]);
}

#[test]
fn subcircuit_blocks_that_follow_a_pwm_inside_themselves_can_be_expanded() {
    let flat = document(&pair_of_loops());
    let expected = sampled(&flat, "SA_out");
    // The block takes its own PWM as the input, from its sheet or one below.
    let held = fold(&flat, &["SA"], "Hold");
    for (nested, own, after) in [(false, "X1/PA", "X1_PA"), (true, "X1/X1/PA", "X1_X1/PA")] {
        let mut source = serde_json::to_value(&held).unwrap();
        let clock = source["parts"].as_object_mut().unwrap().remove("PA");
        source["layout"].as_object_mut().unwrap().remove("PA");
        if nested {
            source["subcircuits"]["Clock"] = json!({"parts":{"PA":clock}, "nets":{}, "layout":{}});
            source["subcircuits"]["Hold"]["parts"]["X1"] =
                json!({"type":"subcircuit","definition":"Clock","parameters":{}});
        } else {
            source["subcircuits"]["Hold"]["parts"]["PA"] = clock.into();
        }
        source["parts"]["X1"]["clockInputs"] = json!({"sync":own});
        let folded = document(&source);
        assert_eq!(followed(&folded)["X1/SA"], own);
        let expanded = edit(&folded, None, json!([{"op":"expandSubcircuit","id":"X1"}]));
        assert_eq!(followed(&expanded)["X1_SA"], after);
        assert_eq!(sampled(&expanded, "X1_SA_out"), expected);
    }
}

#[test]
fn subcircuit_renames_keep_every_clock_reference() {
    let shared = edit(
        &shared_hold(),
        None,
        json!([{"op":"createSubcircuit","ids":["PA"],"name":"Clock"}]),
    );
    assert_eq!(
        followed(&shared),
        pairs(&[("X1/SA", "X3/PA"), ("X2/SA", "PB")])
    );
    // The PWM inside its definition, the block above it, and the input.
    let renamed = edit(
        &shared,
        Some("Clock"),
        json!([{"op":"rename","id":"PA","newId":"Carrier"}]),
    );
    assert_eq!(followed(&renamed)["X1/SA"], "X3/Carrier");
    let renamed = edit(
        &renamed,
        None,
        json!([{"op":"rename","id":"X3","newId":"Clk"}]),
    );
    assert_eq!(followed(&renamed)["X1/SA"], "Clk/Carrier");
    let renamed = edit(
        &renamed,
        Some("Hold"),
        json!([{"op":"renameClockInput","name":"sync","newName":"adc"}]),
    );
    let stored = serde_json::to_value(&renamed).unwrap();
    assert_eq!(
        stored["subcircuits"]["Hold"]["parts"]["SA"]["parameters"]["soc"]["pwm"],
        "@adc"
    );
    assert_eq!(
        stored["parts"]["X1"]["clockInputs"],
        json!({"adc":"Clk/Carrier"})
    );
    assert_eq!(stored["parts"]["X2"]["clockInputs"], json!({"adc":"PB"}));
    for (scope, name, new, reason) in [
        (None, "adc", "b", "clockInputOutsideDefinition"),
        (Some("Hold"), "sync", "b", "unknownClockInput"),
        (Some("Hold"), "adc", "a/b", "clockInputName"),
    ] {
        let op = json!([{"op":"renameClockInput","name":name,"newName":new}]);
        refused(&renamed, scope, op, reason);
    }

    // Folding inside a definition moves the PWM one level further down.
    let folded = edit(
        &renamed,
        Some("Clock"),
        json!([
            {"op":"createSubcircuit","ids":["Carrier"],"name":"Deep"},
            {"op":"rename","id":"X1","newId":"Core"}
        ]),
    );
    assert_eq!(followed(&folded)["X1/SA"], "Clk/Core/Carrier");
    assert_eq!(sampled(&folded, "X1/SA_out"), sampled(&shared, "X1/SA_out"));
}

#[test]
fn subcircuit_clock_inputs_appear_and_disappear_with_their_consumers() {
    let shared = shared_hold();
    let consumer = |pwm: &str| json!({"op":"setParameter","id":"SA","key":"soc","value":{"mode":"onCenter","pwm":pwm}});
    // A new input needs a PWM on every block, or nothing changes.
    let error = refused(
        &shared,
        Some("Hold"),
        json!([consumer("@fast")]),
        "missingClockInput",
    );
    assert_eq!(error.operation, Some(1));
    assert_eq!(error.related_ids, ["SA"]);
    assert_eq!(error.uses, ["/parts/X1", "/parts/X2"]);
    assert_eq!(
        serde_json::to_value(&error).unwrap()["validClockTargets"],
        json!(["PA", "PB"])
    );
    let assign = |blocks: Value| json!({"op":"assignClockInput","input":"fast","blocks":blocks});
    let one = json!([consumer("@fast"), assign(json!({"/parts/X1":"PB"}))]);
    let error = refused(&shared, Some("Hold"), one, "missingClockInput");
    assert_eq!(error.uses, ["/parts/X2"]);
    let moved = edit(
        &shared,
        Some("Hold"),
        json!([
            consumer("@fast"),
            assign(json!({"/parts/X1":"PB","/parts/X2":"PA"}))
        ]),
    );
    assert_eq!(followed(&moved), pairs(&[("X1/SA", "PB"), ("X2/SA", "PA")]));
    // The old input lost its last consumer, so no block keeps it.
    let stored = serde_json::to_value(&moved).unwrap();
    assert_eq!(stored["parts"]["X1"]["clockInputs"], json!({"fast":"PB"}));

    // The same through an enclosing definition.
    let nested = edit(
        &shared,
        None,
        json!([{"op":"createSubcircuit","ids":["X1"],"name":"Outer"}]),
    );
    let fixed = json!({"op":"setParameter","id":"SA","key":"soc",
                       "value":{"mode":"fixed","frequency_Hz":1e4,"phase_deg":0}});
    let free = edit(&nested, Some("Hold"), json!([fixed]));
    let text = String::from_utf8(free.to_bytes()).unwrap();
    assert!(
        !text.contains("clockInputs") && !text.contains("@sync"),
        "{text}"
    );
    let error = refused(
        &nested,
        Some("Hold"),
        json!([consumer("@fast")]),
        "missingClockInput",
    );
    assert_eq!(error.uses, ["/parts/X2", "/subcircuits/Outer/parts/X1"]);
}

#[test]
fn subcircuit_clock_targets_are_checked_before_an_edit_is_kept() {
    let shared = edit(
        &shared_hold(),
        None,
        json!([{"op":"createSubcircuit","ids":["PA"],"name":"Clock"}]),
    );
    let digital = edit(
        &shared,
        None,
        json!([{"op":"add","type":"digitalPwm","grid":[20,20]}]),
    );
    let set =
        |input: &str, pwm: Value| json!([{"op":"setClockInput","id":"X1","input":input,"pwm":pwm}]);
    for (document, ops, reason) in [
        (&shared, set("sync", json!("X3/None")), "clockTargetMissing"),
        (&shared, set("sync", json!("X3")), "clockTargetKind"),
        (&digital, set("sync", json!("DPWM1")), "clockTargetKind"),
        (
            &shared,
            set("sync", json!("@sync")),
            "clockInputOutsideDefinition",
        ),
        (&shared, set("other", json!("PB")), "unknownClockInput"),
        (&shared, set("sync", Value::Null), "missingClockInput"),
        (
            &shared,
            json!([{"op":"add","type":"subcircuit","definition":"Hold"}]),
            "missingClockInput",
        ),
        (&shared, json!([{"op":"delete","id":"X3"}]), "clockInUse"),
        (&shared, json!([{"op":"delete","id":"PB"}]), "clockInUse"),
    ] {
        let error = refused(document, None, ops, reason);
        assert_eq!(error.operation, Some(1), "{error:?}");
    }
    let delete = json!([{"op":"delete","id":"PA"}]);
    let error = refused(&shared, Some("Clock"), delete, "clockInUse");
    assert_eq!(
        (error.operation, error.uses),
        (Some(1), vec!["/parts/X1".into()])
    );
    assert!(error.message.contains("PWM is referenced by X1"));
    // A follower deleted later in the same batch does not hold its PWM.
    let gone = json!([{"op":"delete","id":"X3"},{"op":"delete","id":"X1"}]);
    assert_eq!(
        followed(&edit(&shared, None, gone)),
        pairs(&[("X2/SA", "PB")])
    );

    // The target is the ID the deletion used, also after a rename or a fold
    // earlier in the batch.
    for (first, deleted) in [
        (json!({"op":"rename","id":"PA","newId":"P2"}), "P2"),
        (
            json!({"op":"createSubcircuit","ids":["PA"],"name":"Inner"}),
            "X1",
        ),
    ] {
        let ops = json!([first, {"op":"delete","id":deleted}]);
        let error = refused(&shared, Some("Clock"), ops, "clockInUse");
        assert_eq!(error.target_id.as_deref(), Some(deleted));
        assert_eq!(
            (error.operation, error.uses),
            (Some(2), vec!["/parts/X1".into()])
        );
    }

    // One input cannot be both kinds of PWM.
    let mixed = json!([
        {"op":"add","type":"sampler","grid":[30,30]},
        {"op":"setParameter","id":"ZOH1","key":"soc","value":{"mode":"pwmSoc","pwm":"@sync"}}
    ]);
    let error = refused(&shared, Some("Hold"), mixed, "clockInputKind");
    assert_eq!(error.operation, Some(2));

    // Files are held to the same rules.
    let mut source = serde_json::to_value(&shared).unwrap();
    source["parts"]["X1"]["clockInputs"] = json!({"sync":"X3/PX"});
    let error = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap_err();
    assert_eq!(error.reason, Some("clockTargetMissing"));
    assert_eq!(error.target_id.as_deref(), Some("X1"));
    assert_eq!(error.path.as_deref(), Some("/parts/X1/clockInputs/sync"));

    // A malformed input name is reported as such, not as an input to supply.
    let outer = edit(
        &shared,
        None,
        json!([{"op":"createSubcircuit","ids":["X1"],"name":"Outer"}]),
    );
    let mut source = serde_json::to_value(&outer).unwrap();
    for name in ["@", "@sync/x", "@1bad"] {
        source["subcircuits"]["Outer"]["parts"]["X1"]["clockInputs"] = json!({"sync":name});
        let error = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap_err();
        assert_eq!(error.reason, Some("clockInputName"), "{error:?}");
        assert_eq!(error.target_id.as_deref(), Some("X1"));
        assert_eq!(error.related_ids, [name]);
        assert_eq!(
            error.path.as_deref(),
            Some("/subcircuits/Outer/parts/X1/clockInputs/sync")
        );
    }
    source["subcircuits"]["Outer"]["parts"]["X1"]["clockInputs"] = json!({"sync":"@sync"});
    source["subcircuits"]["Hold"]["parts"]["SA"]["parameters"]["soc"]["pwm"] = json!("@");
    let error = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap_err();
    assert_eq!(error.reason, Some("clockInputName"), "{error:?}");
    assert_eq!(error.target_id.as_deref(), Some("SA"));

    // A disabled block takes its PWM away from active followers only.
    let disabled = edit(
        &shared,
        None,
        json!([{"op":"setState","id":"X3","state":"disabled"}]),
    );
    let error = disabled.flatten().unwrap_err();
    assert_eq!(error.reason, Some("disabledSampleClock"));
    assert_eq!(error.target_id.as_deref(), Some("X3"));
    assert_eq!(error.related_ids, ["X1/SA"]);
    let both = json!([{"op":"setState","id":"X1","state":"disabled"}]);
    assert!(edit(&disabled, None, both).flatten().is_ok());
}

#[test]
fn subcircuit_clocks_of_older_files_stay_on_their_own_sheet() {
    let folded = fold(&document(&pair_of_loops()), &["SA", "PA"], "Loop");
    let current = folded.to_bytes();
    let mut stored = serde_json::to_value(&folded).unwrap();
    for version in 23..=26 {
        stored["version"] = json!(version);
        assert_eq!(document(&stored).to_bytes(), current);
    }
}

#[test]
fn subcircuit_clock_changes_are_listed_between_runs() {
    let shared = shared_hold();
    let set = json!([{"op":"setClockInput","id":"X1","input":"sync","pwm":"PB"}]);
    let changed = edit(&shared, None, set);
    assert_ne!(changed.simulation_revision(), shared.simulation_revision());
    let changes = changed.run_inputs().changes_since(&shared.run_inputs());
    assert_eq!(
        serde_json::to_value(changes).unwrap(),
        json!([{"kind":"clockInput","id":"X1","name":"sync","from":"PA","to":"PB"}])
    );
}

#[test]
fn subcircuit_clock_frequency_follows_each_blocks_values() {
    let mut source = pair_of_loops();
    source["variables"] = json!({"fsw":1e4});
    source["parts"]["PA"]["parameters"]["frequency_Hz"] = json!("fsw");
    let folded = fold(&document(&source), &["PA"], "Clock");
    assert_eq!(followed(&folded)["SA"], "X1/PA");
    let example = sampled(&document(&source), "SA_out");
    assert_eq!(sampled(&folded, "SA_out"), example);
    let set = |value: f64| {
        edit(
            &folded,
            None,
            json!([{"op":"setParameter","id":"X1","key":"fsw","value":value}]),
        )
    };
    source["variables"]["fsw"] = json!(2e4);
    assert_eq!(
        sampled(&set(2e4), "SA_out"),
        sampled(&document(&source), "SA_out")
    );
}

#[test]
fn subcircuit_clock_copies_only_keep_a_pwm_they_can_name() {
    let shared = shared_hold();
    let paste = |target: &Document, scope: Option<&str>, fragment: &Value, more: Value| {
        let mut op = json!({"op":"paste","fragment":fragment});
        op.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        // Folding calls the ramp R_inner beside the port r.
        let copied = fragment["parts"].as_object().unwrap().len();
        let (source, new) = match (scope, copied) {
            (Some(_), _) => ("R_inner.out", "X1.r"),
            (None, 1) => ("R.out", "X3.r"),
            (None, _) => ("R.out", "X4.r"),
        };
        let ops = json!([op, {"op":"connect","a":source,"b":new}]);
        (target.clone(), scope.map(str::to_owned), ops)
    };
    let fragment = |ids: &[&str], document_id: &str| {
        let ids: Vec<_> = ids.iter().map(|id| (*id).to_owned()).collect();
        let copied = copy(&shared, &ids).unwrap();
        let copied = copied.from_document(Some(document_id.to_owned()));
        serde_json::from_str::<Value>(&copied.to_text()).unwrap()
    };
    let block = fragment(&["X1"], "a");

    // The same sheet keeps following the PWM outside the selection.
    let (target, _, ops) = paste(&shared, None, &block, json!({"documentId":"a"}));
    assert_eq!(followed(&edit(&target, None, ops))["X3/SA"], "PA");
    // A PWM copied along is followed at its new ID, also inside a block.
    let clocked = edit(
        &shared,
        None,
        json!([{"op":"createSubcircuit","ids":["PA"],"name":"Clock"}]),
    );
    let ids = ["X1".to_owned(), "X3".to_owned()];
    let both = serde_json::from_str(&copy(&clocked, &ids).unwrap().to_text()).unwrap();
    let (target, _, ops) = paste(&clocked, None, &both, json!({"documentId":"b"}));
    assert_eq!(followed(&edit(&target, None, ops))["X4/SA"], "X5/PA");

    // Another file and another sheet have to name the PWM, even when one of
    // the same name exists there.
    let (target, _, ops) = paste(&shared, None, &block, json!({"documentId":"b"}));
    let error = refused(&target, None, ops, "clockPasteTarget");
    assert_eq!(
        (error.operation, error.related_ids),
        (Some(1), vec!["PA".into()])
    );
    let named = json!({"documentId":"b","clocks":{"PA":"PB"}});
    let (target, _, ops) = paste(&shared, None, &block, named);
    assert_eq!(followed(&edit(&target, None, ops))["X3/SA"], "PB");
    let other = edit(
        &shared,
        None,
        json!([{"op":"createSubcircuit","ids":["R","X2","PB"],"name":"Other"}]),
    );
    let (target, scope, ops) = paste(&other, Some("Other"), &block, json!({"documentId":"a"}));
    refused(&target, scope.as_deref(), ops, "clockPasteTarget");
    let named = json!({"documentId":"a","clocks":{"PA":"PB"}});
    let (target, scope, ops) = paste(&other, Some("Other"), &block, named);
    let pasted = edit(&target, scope.as_deref(), ops);
    assert_eq!(followed(&pasted)["X3/X1/SA"], "X3/PB");
}

#[test]
fn subcircuit_export_does_not_hide_invalid_instances_behind_a_missing_pwm() {
    let mut file = json!(
        shared_hold()
            .export_subcircuit("Hold", None, None)
            .unwrap()
            .document
    );
    file["subcircuits"]["Load"] = json!({
        "variables":{"Rx":1},
        "parts":{"R1":{"type":"resistor","parameters":{"resistance_ohm":"Rx"}}},
        "nets":{}, "layout":{}
    });
    file["subcircuits"]["Hold"]["parts"]["X1"] =
        json!({"type":"subcircuit","definition":"Load","parameters":{"Rx":-1}});
    let unused = document(&file);
    let info = unused.subcircuit_info();
    assert!(!info["Hold"].has_blocks);
    assert!(info["Load"].has_blocks && info["Load"].used_by.is_empty());
    let error = unused.export_subcircuit("Hold", None, None).unwrap_err();
    assert_eq!(error.reason, Some("domain"));
    assert_eq!(
        error.path.as_deref(),
        Some("/subcircuits/Load/parts/R1/parameters/resistance_ohm")
    );
}

#[test]
fn subcircuit_import_detach_and_undo_keep_or_refuse_clock_contracts() {
    let shared = edit(
        &shared_hold(),
        None,
        json!([{"op":"createSubcircuit","ids":["PA"],"name":"Clock"}]),
    );
    for block in [None, Some("X1")] {
        let saved = shared.export_subcircuit("Hold", block, None).unwrap();
        assert!(saved.definition_only && !saved.omitted_parameters);
        let reopened = Document::from_bytes(&saved.document.to_bytes()).unwrap();
        assert_eq!(json!(&reopened)["parts"], json!({}));
        assert_eq!(
            json!(&reopened)["subcircuits"]["Hold"],
            json!(&shared)["subcircuits"]["Hold"]
        );
        assert!(
            Document::new()
                .first_block_parameters(&reopened, "Hold")
                .is_none()
        );
    }
    assert!(shared.export_subcircuit("Clock", Some("X1"), None).is_err());
    // A child with a clock input still fits when its PWM is inside the exported parent.
    let nested = fold(&shared, &["X1", "X3"], "Complete");
    let saved = nested.export_subcircuit("Complete", None, None).unwrap();
    assert!(!saved.definition_only);
    assert_eq!(
        json!(saved.document)["parts"]["X1"]["definition"],
        "Complete"
    );
    let import = |bundle: Value, name: &str| {
        json!({"op":"importSubcircuit","bundle":bundle,"replace":true,
               "source":{"file":"other.litzsim","definition":name}})
    };
    let bundle = |document: &Document, name: &str| {
        serde_json::to_value(document.subcircuit_bundle(name).unwrap()).unwrap()
    };
    // Other gains or values leave the contract alone.
    let faster = json!([{"op":"setParameter","id":"PA","key":"frequency_Hz","value":2e4}]);
    let changed = bundle(&edit(&shared, Some("Clock"), faster), "Clock");
    let replaced = edit(&shared, None, json!([import(changed, "Clock")]));
    assert_eq!(followed(&replaced), followed(&shared));
    // A renamed PWM or a renamed input no longer fits the blocks here.
    let renamed = edit(
        &shared,
        Some("Clock"),
        json!([{"op":"rename","id":"PA","newId":"Carrier"}]),
    );
    let ops = json!([import(bundle(&renamed, "Clock"), "Clock")]);
    let error = refused(&shared, None, ops, "clockTargetMissing");
    assert_eq!(error.operation, Some(1));
    let renamed = edit(
        &shared,
        Some("Hold"),
        json!([{"op":"renameClockInput","name":"sync","newName":"adc"}]),
    );
    let ops = json!([import(bundle(&renamed, "Hold"), "Hold")]);
    let error = refused(&shared, None, ops.clone(), "missingClockInput");
    assert_eq!((error.operation, error.uses.len()), (Some(1), 2));
    // Naming the PWMs in the same batch resolves it.
    let mut ops = ops.as_array().unwrap().clone();
    ops.push(json!({"op":"assignClockInput","input":"adc","blocks":{"/parts/X1":"X3/PA","/parts/X2":"PB"}}));
    for id in ["X1", "X2"] {
        ops.push(json!({"op":"setClockInput","id":id,"input":"sync","pwm":null}));
    }
    assert_eq!(
        followed(&edit(&shared, None, ops.into())),
        followed(&shared)
    );

    let detach = json!([{"op":"detachSubcircuit","id":"X3","name":"Own"},
                        {"op":"detachSubcircuit","id":"X1","name":"OwnHold"}]);
    let detached = apply(&shared, None, detach).unwrap();
    assert_eq!(followed(&detached.document), followed(&shared));
    // Only the copy's own followers move with a later rename.
    let own = edit(
        &detached.document,
        Some("Own"),
        json!([{"op":"rename","id":"PA","newId":"P"}]),
    );
    assert_eq!(followed(&own)["X1/SA"], "X3/P");
    let receipt = &detached.receipt;
    let restored = undo(
        &detached.document,
        &receipt.after_revision,
        &receipt.before_revision,
        &shared,
    );
    assert_eq!(restored.unwrap().document.to_bytes(), shared.to_bytes());
}
