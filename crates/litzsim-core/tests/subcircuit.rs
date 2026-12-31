//! Linked subcircuits: flattening, name scope and scoped edits.
use super::document;
use litzsim_core::circuit::{Document, Error, Operation, apply, apply_in, copy};
use litzsim_core::{solver, waves::Waveform};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/../litzsim-core/tests/subcircuits/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn rejected(source: &Value) -> Error {
    Document::from_bytes(&serde_json::to_vec(source).unwrap()).unwrap_err()
}

fn run(document: &Document) -> Waveform {
    solver::simulate(document, || false).unwrap()
}

#[test]
fn bypass_short_checks_share_the_common_ground_across_sheets() {
    let mut source = json!({
        "version":19,
        "simulation":{"timeStep_s":1e-5,"stopTime_s":1e-4},
        "parts":{
            "D":{"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":2}},
            "L":{"type":"inductor","parameters":{"inductance_H":1e-3,"initialCurrent_A":0}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "G":{"type":"ground","parameters":{}},
            "G2":{"type":"ground","parameters":{}}
        },
        "nets":{"a":["D.p","L.p","R.p"],"g":["D.n","R.n","G.ref"],"g2":["L.n","G2.ref"]},
        "layout":{}
    });
    for (part, kind) in [
        (source["parts"]["D"].clone(), "capacitor"),
        (
            json!({"type":"dc","parameters":{"voltage_V":5}}),
            "ideal voltage source",
        ),
    ] {
        source["parts"]["D"] = part;
        for folded in [false, true] {
            let mut input = source.clone();
            if folded {
                input["subcircuits"] = json!({"Return":{
                    "parts":{"ref":{"type":"port","parameters":{"side":"left"}},
                             "ground":{"type":"ground","parameters":{}}},
                    "nets":{"low":["ref.p","ground.ref"]},
                    "layout":{}
                }});
                input["parts"]["G2"] =
                    json!({"type":"subcircuit","definition":"Return","parameters":{}});
            }
            let active = document(&input);
            run(&active);
            let bypassed = edit(
                &active,
                None,
                json!([{"op":"setState","id":"L","state":"bypassed"}]),
            )
            .unwrap();
            let error = solver::simulate(&bypassed, || false).unwrap_err();
            assert_eq!(error.reason.as_deref(), Some("bypassShortCircuit"));
            assert_eq!(error.target_id.as_deref(), Some("L"));
            assert_eq!(error.message, format!("Bypassed parts L short {kind} D"));
        }
    }
}

#[test]
fn bypass_rejects_new_shorts_across_capacitors_and_ideal_voltage_sources() {
    let mut source = json!({
        "version":19,
        "simulation":{"timeStep_s":1e-5,"stopTime_s":1e-4},
        "parts":{
            "C":{"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":2}},
            "L":{"type":"inductor","parameters":{"inductance_H":1e-3,"initialCurrent_A":0}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "A":{"type":"label","parameters":{"text":"link"}},
            "B":{"type":"label","parameters":{"text":"LINK"}},
            "G":{"type":"ground","parameters":{}}
        },
        "nets":{"a":["C.p","L.p"],"b":["L.n","A.p"],"c":["B.p","R.p"],
                "g":["C.n","R.n","G.ref"]},
        "layout":{}
    });
    for (part, kind) in [
        (source["parts"]["C"].clone(), "capacitor"),
        (
            json!({"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0}}),
            "capacitor",
        ),
        (
            json!({"type":"dc","parameters":{"voltage_V":5}}),
            "ideal voltage source",
        ),
    ] {
        source["parts"]["C"] = part;
        let active = document(&source);
        run(&active);
        let first = edit(
            &active,
            None,
            json!([{"op":"setState","id":"L","state":"bypassed"}]),
        )
        .unwrap();
        run(&first);
        let state = edit(
            &first,
            None,
            json!([{"op":"setState","id":"R","state":"bypassed"}]),
        )
        .unwrap();
        let error = solver::simulate(&state, || false).unwrap_err();
        assert_eq!(error.reason.as_deref(), Some("bypassShortCircuit"));
        assert_eq!(error.target_id.as_deref(), Some("L"));
        assert_eq!(error.related_ids, ["R", "C"]);
        assert_eq!(error.message, format!("Bypassed parts L, R short {kind} C"));
    }
    source["parts"]["C"]["parameters"]["internalResistance_ohm"] = json!(1);
    source["parts"]["L"]["state"] = json!("bypassed");
    source["parts"]["R"]["state"] = json!("bypassed");
    assert!(document(&source).flatten().is_ok());
}

#[test]
fn part_states_run_like_deletion_or_direct_wiring() {
    let mut rlc: Value =
        serde_json::from_str(include_str!("../../../examples/rlc.litzsim")).unwrap();
    rlc["simulation"]["stopTime_s"] = json!(0.0001);
    rlc["parts"]["R1"]["record"] = json!({"current":true});
    rlc["parts"]["L1"]["record"] = json!({"current":true});
    let control = json!({
        "version":19,
        "simulation":{"timeStep_s":1e-5,"stopTime_s":1e-4},
        "parts":{
            "Source":{"type":"step","parameters":{"stepTime_s":5e-5,"before":0,"after":1}},
            "LPF":{"type":"transferFunction","parameters":{"expression":"1000/(s+1000)"},
                "record":{"output":true}},
            "Probe":{"type":"voltageProbe","parameters":{}}
        },
        "nets":{"a":["Source.out","LPF.in"],"b":["LPF.out","Probe.p"]},
        "layout":{}
    });
    for (source, id, state, joined) in [
        (&rlc, "L1", "disabled", None),
        (&rlc, "R1", "bypassed", Some(("input", "mid"))),
        (&rlc, "L1", "bypassed", Some(("mid", "output"))),
        (&control, "LPF", "bypassed", Some(("a", "b"))),
    ] {
        let staged = edit(
            &document(source),
            None,
            json!([{"op":"setState","id":id,"state":state}]),
        )
        .unwrap();
        let mut direct: Value = serde_json::from_slice(
            &edit(&document(source), None, json!([{"op":"delete","id":id}]))
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        if let Some((first, second)) = joined {
            let moved = direct["nets"]
                .as_object_mut()
                .unwrap()
                .remove(second)
                .unwrap();
            direct["nets"][first]
                .as_array_mut()
                .unwrap()
                .extend(moved.as_array().unwrap().iter().cloned());
        }
        assert_same_run(&staged, &document(&direct));
    }
}

#[test]
fn disabled_signal_drivers_are_reported_after_labels_and_subcircuit_ports() {
    let base = document(&json!({
        "version":19,
        "simulation":{"timeStep_s":1e-5,"stopTime_s":1e-4},
        "subcircuits":{"Stage":{
            "parts":{
                "C":{"type":"constant","parameters":{"value":2}},
                "out":{"type":"outputPort","parameters":{"side":"right"}}
            },
            "nets":{"a":["C.out","out.p"]},
            "layout":{}
        }},
        "parts":{
            "X":{"type":"subcircuit","definition":"Stage","parameters":{}},
            "Y":{"type":"subcircuit","definition":"Stage","parameters":{}},
            "A":{"type":"label","parameters":{"text":"signal"}},
            "B":{"type":"label","parameters":{"text":"Signal"}},
            "Probe":{"type":"voltageProbe","parameters":{}}
        },
        "nets":{"a":["X.out","A.p"],"b":["B.p","Probe.p"]},
        "layout":{}
    }));
    // Inspection sorts receivers together. A disabled source reports the
    // first one on the resolved net, even when that is an observer.
    let mut mixed: Value = serde_json::from_slice(&base.to_bytes()).unwrap();
    for id in ["Gain", "Z"] {
        mixed["parts"][id] = json!({"type":"gain","parameters":{"gain":1}});
    }
    mixed["nets"]["b"] = json!(["B.p", "Probe.p", "Z.in", "Gain.in"]);
    let connected = document(&mixed);
    let inspect = connected.inspect();
    let flow = inspect
        .signal_flow()
        .into_iter()
        .find(|f| f.from == "X.out")
        .unwrap();
    assert_eq!(flow.to, ["Gain.in", "Probe.p", "Z.in"]);
    mixed["parts"]["X"]["state"] = json!("disabled");
    let error = document(&mixed).flatten().unwrap_err();
    assert_eq!(error.reason, Some("disabledSignalDriver"));
    assert_eq!(error.related_ids, ["Probe.p"]);

    for (scope, id, target) in [
        (None, "X", "X"),
        (Some("Stage"), "C", "X/C"),
        (Some("Stage"), "out", "X/out"),
    ] {
        let disabled = edit(
            &base,
            scope,
            json!([{"op":"setState","id":id,"state":"disabled"}]),
        )
        .unwrap();
        let error = disabled.flatten().unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some(target));
        assert_eq!(error.reason, Some("disabledSignalDriver"));
        assert_eq!(error.related_ids, ["Probe.p"]);
        assert!(error.message.contains("Probe.p"), "{}", error.message);
    }
    let disabled = edit(
        &base,
        Some("Stage"),
        json!([
            {"op":"setState","id":"C","state":"disabled"}
        ]),
    )
    .unwrap();
    let unused = edit(&disabled, None, json!([{"op":"delete","id":"Probe"}])).unwrap();
    assert!(!names(&unused, "parts").iter().any(|id| id.ends_with("/C")));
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
fn assert_same_run(folded: &Document, flat: &Document) {
    // Solver order follows the sorted IDs; the byte comparison below only
    // holds when renaming keeps that order.
    for field in ["parts", "nets"] {
        assert_eq!(expanded_names(folded, field), names(flat, field), "{field}");
    }
    assert_same_waveforms(folded, flat);
}

// The independent references use direct wires. Account for each tag and
// extra wire explicitly, including the path of the sheet that owns it.
fn assert_labeled_run(folded: &Document, flat: &Document, groups: &[(&str, &str, &str, usize)]) {
    let mut parts = names(flat, "parts");
    let mut nets = names(flat, "nets");
    for &(prefix, label, net, count) in groups {
        for i in 1..=count {
            parts.push(format!("{prefix}Tag_{label}_{i}"));
            if i > 1 {
                nets.push(format!("{prefix}{net}_{i}"));
            }
        }
    }
    parts.sort();
    nets.sort();
    assert_eq!(expanded_names(folded, "parts"), parts);
    assert_eq!(expanded_names(folded, "nets"), nets);
    assert_same_waveforms(folded, flat);
}

fn assert_same_waveforms(folded: &Document, flat: &Document) {
    let inspect = serde_json::to_value(folded.inspect()).unwrap();
    let (folded, flat) = (run(folded), run(flat));
    for channel in folded.channels().iter().filter(|c| c.name.contains('/')) {
        assert_eq!(
            inspect["measurements"][&channel.name]["unit"], channel.unit,
            "{}",
            channel.name
        );
    }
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

const PFC_CONTROL: &[&str] = &[
    "Zero", "Car1", "Cmp1H", "Not1", "Car2", "Cmp2H", "Not2", "Cmp3H", "Not3", "Iref", "Feed",
    "Error1", "PI1", "Duty1", "Error2", "PI2", "Duty2", "Vset", "Verror", "G",
];

fn fold(original: &Value, stop: f64, ids: &[&str], name: &str) -> Document {
    let mut source = original.clone();
    source["simulation"]["stopTime_s"] = json!(stop);
    let folded = edit(
        &document(&source),
        None,
        json!([
            {"op":"createSubcircuit","ids":ids,"name":name}
        ]),
    )
    .unwrap();
    let bytes = folded.to_bytes();
    assert_eq!(Document::from_bytes(&bytes).unwrap().to_bytes(), bytes);
    folded
}

#[test]
fn folding_unrouted_pfc_rails_separates_ports_and_keeps_connections() {
    // Both rails in pfc-dq-switch start at the same voltage sensor.
    let source = json!({
        "version":21, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{
            "Sense":{"type":"voltageSensor","parameters":{"gain":1}},
            "Link":{"type":"capacitor","parameters":{"capacitance_F":0.005,"initialVoltage_V":400}},
            "Ground":{"type":"ground","parameters":{}}
        },
        "nets":{"bus":["Sense.p","Link.p"],"g":["Sense.n","Link.n","Ground.ref"]},
        "layout":{"Sense":{"x":35,"y":9},"Link":{"x":45,"y":9},"Ground":{"x":45,"y":13}}
    });
    let folded = fold(&source, 0.001, &["Sense"], "PFC");
    let reopened = Document::from_bytes(&folded.to_bytes()).unwrap();
    let stored = json!(reopened);
    let body = &stored["subcircuits"]["PFC"];
    for rail in ["bus", "g"] {
        // Link and Ground lie to the right of the sensor.
        assert_eq!(body["parts"][rail]["parameters"]["side"], "right");
        assert_eq!(
            reopened.inspect().pin_nets[&format!("X1.{rail}")],
            Some(rail)
        );
    }
    assert_ne!(body["layout"]["bus"]["y"], body["layout"]["g"]["y"]);

    let flat = reopened.flatten().unwrap();
    let expanded = edit(
        &reopened,
        None,
        json!([{"op":"expandSubcircuit","id":"X1"}]),
    )
    .unwrap();
    for (doc, prefix) in [(flat.as_ref(), "X1/"), (&expanded, "X1_")] {
        let pins = doc.inspect().pin_nets;
        for (rail, pin) in [("bus", "p"), ("g", "n")] {
            assert_eq!(pins[&format!("{prefix}Sense.{pin}")], Some(rail));
            assert_eq!(pins[&format!("Link.{pin}")], Some(rail));
        }
        assert_eq!(pins["Ground.ref"], Some("g"));
    }
}

/// A new port carries its name inside its body, which grows away from the selection
/// with the length of the name. Folding leaves every port clear of the other symbols.
#[test]
fn folded_ports_enclose_their_names_and_stay_clear_of_other_symbols() {
    use litzsim_core::circuit::PartKind;
    let original = serde_json::from_str(include_str!("../../../examples/pfc.litzsim")).unwrap();
    let folded = fold(&original, 0.003, PFC_CONTROL, "Control");
    let sheet = folded.scoped("Control").unwrap();
    let drawing = litzsim_core::layout::layout(&sheet).unwrap();
    let is_port = |kind| {
        matches!(
            kind,
            PartKind::Port | PartKind::InputPort | PartKind::OutputPort
        )
    };
    let ports: Vec<_> = drawing
        .symbols
        .iter()
        .filter(|symbol| is_port(symbol.kind))
        .collect();
    assert!(ports.len() >= 10, "{}", ports.len());
    assert!(ports.iter().any(|port| port.id.len() >= 8));
    for port in &ports {
        let names: Vec<_> = drawing
            .labels
            .iter()
            .filter(|label| label.part_id == port.id)
            .collect();
        let [name] = names.as_slice() else {
            panic!("{}: {names:?}", port.id);
        };
        assert_eq!(name.text, port.id);
        for axis in [0, 1] {
            assert!(
                port.bounds.min[axis] <= name.bounds.min[axis]
                    && name.bounds.max[axis] <= port.bounds.max[axis],
                "{}: name outside the body",
                port.id
            );
        }
        for other in drawing.symbols.iter().filter(|other| other.id != port.id) {
            let apart = [0, 1].into_iter().any(|axis| {
                port.bounds.max[axis] <= other.bounds.min[axis]
                    || other.bounds.max[axis] <= port.bounds.min[axis]
            });
            assert!(apart, "{} overlaps {}", port.id, other.id);
        }
    }
    let on_port = |id: &str| ports.iter().any(|port| port.id == id);
    for issue in &drawing.issues {
        assert!(
            !issue.targets.iter().any(|target| on_port(&target.id)),
            "{issue:?}"
        );
    }
}

#[test]
fn pfc_control_in_one_definition_runs_like_the_flat_circuit() {
    let original = serde_json::from_str(include_str!("../../../examples/pfc.litzsim")).unwrap();
    let stop = 0.003;
    // Labels are sheet-local. Select the control-side tags with their blocks.
    let control_tags = [
        "Tag_vac_2",
        "Tag_vac_3",
        "Tag_vac_4",
        "Tag_vdc_2",
        "Tag_iref_1",
        "Tag_iref_2",
        "Tag_iref_3",
        "Tag_ff_1",
        "Tag_ff_2",
        "Tag_ff_3",
        "Tag_i_l1_2",
        "Tag_i_l2_2",
        "Tag_g1h_1",
        "Tag_g1l_1",
        "Tag_g2h_1",
        "Tag_g2l_1",
        "Tag_g3h_1",
        "Tag_g3h_3",
        "Tag_g3h_4",
        "Tag_g3l_1",
    ];
    let ids = [PFC_CONTROL, &control_tags].concat();
    let folded = fold(&original, stop, &ids, "Control");
    let stored = serde_json::to_value(&folded).unwrap();
    assert_eq!(
        stored["subcircuits"]["Control"]["parts"]["Cmp1H"]["type"],
        "outputPort"
    );
    assert_eq!(
        stored["subcircuits"]["Control"]["parts"]["CS1"]["type"],
        "inputPort"
    );
    let mut flat = fixture("pfc-control-flat.litzsim");
    flat["simulation"]["timeStep_s"] = original["simulation"]["timeStep_s"].clone();
    flat["simulation"]["stopTime_s"] = json!(stop);
    // The example inverts each upper gate and sums the duty in another terminal order.
    for phase in 1..=3 {
        let comparator = format!("X1_Cmp{phase}L_inner");
        let inverter = format!("X1_Not{phase}_inner");
        let parts = flat["parts"].as_object_mut().unwrap();
        parts.remove(&comparator).unwrap();
        parts.insert(
            inverter.clone(),
            json!({"type":"not","parameters":{},"record":{"output":true}}),
        );
        flat["layout"].as_object_mut().unwrap().remove(&comparator);
        let nets = flat["nets"].as_object_mut().unwrap();
        for pins in nets.values_mut() {
            let pins = pins.as_array_mut().unwrap();
            pins.retain(|pin| !pin.as_str().unwrap().starts_with(&comparator));
        }
        let mut lower = nets.remove(&format!("Cmp{phase}L")).unwrap();
        for (pins, terminal) in [
            (&mut lower, "out"),
            (&mut nets[&format!("Cmp{phase}H")], "in"),
        ] {
            let pins = pins.as_array_mut().unwrap();
            pins.push(json!(format!("{inverter}.{terminal}")));
        }
        nets.insert(format!("Not{phase}"), lower);
    }
    for phase in 1..=2 {
        let duty = format!("X1_Duty{phase}");
        flat["parts"][&duty]["parameters"]["inputs"] = json!("+-+");
        for pin in flat["nets"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .flat_map(|pins| pins.as_array_mut().unwrap())
        {
            let swapped = match pin.as_str().unwrap().strip_prefix(&duty) {
                Some(".in2") => "in3",
                Some(".in3") => "in2",
                _ => continue,
            };
            *pin = json!(format!("{duty}.{swapped}"));
        }
    }
    let flat = document(&flat);
    // Keep the independently wired reference. Assert every original ID plus
    // the exact tags and extra wire segments in the labeled drawing.
    let mut parts = names(&flat, "parts");
    parts.extend(control_tags.map(|id| format!("X1_{id}")));
    parts.extend(
        [
            "Tag_vac_1",
            "Tag_vdc_1",
            "Tag_i_l1_1",
            "Tag_i_l2_1",
            "Tag_g1h_2",
            "Tag_g1l_2",
            "Tag_g2h_2",
            "Tag_g2l_2",
            "Tag_g3h_2",
            "Tag_g3l_2",
        ]
        .map(String::from),
    );
    parts.sort();
    assert_eq!(expanded_names(&folded, "parts"), parts);
    let mut nets = names(&flat, "nets");
    nets.extend(
        [
            "X1_Cmp3H_3",
            "X1_Cmp3H_4",
            "X1_feedforward_2",
            "X1_feedforward_3",
            "X1_pol_3",
            "X1_pol_4",
            "X1_reference_2",
            "X1_reference_3",
        ]
        .map(String::from),
    );
    nets.sort();
    assert_eq!(expanded_names(&folded, "nets"), nets);
    assert_same_waveforms(&folded, &flat);
}

#[test]
fn clocked_control_in_one_definition_runs_like_the_flat_circuit() {
    // The sampler's SOC and the PI's ISR follow the digital PWM inside the block.
    let original =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    let folded = fold(
        &original,
        0.0005,
        &["ZOH_V", "REF", "ERR", "PI_V", "DPWM1"],
        "Regulator",
    );
    assert_labeled_run(
        &folded,
        &document(&fixture("digital-pwm-regulator-flat.litzsim")),
        &[
            ("", "gH", "gate_high", 2),
            ("", "gL", "gate_low", 2),
            ("", "load", "load_resistance", 2),
            ("", "vout", "voltage_sense", 2),
        ],
    );
    let folded = edit(
        &folded,
        None,
        json!([{"op":"setSimulation","key":"outputStart_s","value":0.0001}]),
    )
    .unwrap();
    let expanded = edit(&folded, None, json!([{"op":"expandSubcircuit","id":"X1"}])).unwrap();
    let reopened = Document::from_bytes(&expanded.to_bytes()).unwrap();
    let nets = |doc: &Document| {
        let flat = doc.flat_json().unwrap();
        flat["nets"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, pins)| {
                let mut pins: Vec<_> = pins
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|pin| pin.as_str().unwrap().replace('/', "_"))
                    .collect();
                pins.sort();
                (id.replace('/', "_"), pins)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(nets(&folded), nets(&reopened));
    let stored = serde_json::to_value(&reopened).unwrap();
    assert_eq!(stored["version"], 37);
    assert_eq!(stored["simulation"]["outputStart_s"], 0.0001);
    assert!(run(&reopened).rows().next().unwrap()[0] >= 0.0001);
    assert_same_run(&folded, &reopened);
}

#[test]
fn folding_part_of_two_clock_groups_keeps_every_follower() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    source.as_object_mut().unwrap().remove("routes");
    source["parts"]["OtherPWM"] = source["parts"]["PWM"].clone();
    source["parts"]["OtherPI"] = source["parts"]["PI_I"].clone();
    source["parts"]["OtherPI"]["parameters"]["sampleClock"]["pwm"] = json!("OtherPWM");
    let original = document(&source);
    let group = |ids: &[&str]| {
        edit(
            &original,
            None,
            json!([{"op":"createSubcircuit","ids":ids,"name":"Loop"}]),
        )
        .unwrap()
    };
    // One PWM stays outside and the other goes in while its follower stays.
    let stored = json!(group(&["PI_I", "REF", "OtherPWM"]));
    let inner = &stored["subcircuits"]["Loop"]["parts"];
    assert_eq!(inner["PI_I"]["parameters"]["sampleClock"]["pwm"], "@sync");
    assert_eq!(inner["REF"]["parameters"]["sampleClock"]["pwm"], "@sync");
    assert_eq!(stored["parts"]["X1"]["clockInputs"], json!({"sync":"PWM"}));
    let other = &stored["parts"]["OtherPI"]["parameters"]["sampleClock"];
    assert_eq!(other["pwm"], "X1/OtherPWM");
    assert_eq!(stored["parts"]["ZOH_I"]["parameters"]["soc"]["pwm"], "PWM");

    let folded = group(&[
        "OtherPI", "OtherPWM", "LOAD", "PI_I", "PWM", "REF", "ZOH_I", "ZOH_V",
    ]);
    // Both outputs leave leftwards on one row, behind their own symbols.
    // Their ports share the right column on separate rows clear of those.
    let stored = json!(folded);
    let layout = &stored["subcircuits"]["Loop"]["layout"];
    let [current, voltage] = ["current_feedback", "voltage_feedback"].map(|port| &layout[port]);
    assert_eq!(layout["ZOH_I"]["y"], layout["ZOH_V"]["y"]);
    assert_eq!(current["x"], voltage["x"]);
    assert_ne!(current["y"], layout["ZOH_I"]["y"]);
    assert_ne!(current["y"], voltage["y"]);
}

/// Resolved connections as sorted groups of terminals.
fn connections(document: &Document, prefix: &str) -> Vec<Vec<String>> {
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (pin, net) in document.inspect().resolved_pin_nets {
        if let Some(net) = net {
            let pin = pin.trim_start_matches(prefix).to_string();
            groups.entry(net.to_string()).or_default().push(pin);
        }
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.iter_mut().for_each(|pins| pins.sort());
    groups.sort();
    groups
}

#[test]
fn power_stage_folds_keep_both_drawings_clean_with_ports_toward_their_wires() {
    // With the block at the selection's centre and every electrical port on
    // the left, each of these left overlaps or failed wires.
    let buck = include_str!("../../../examples/buck.litzsim");
    let stage: &[&str] = &["Q1", "D1", "L1", "C1"];
    let output = [("input", "left"), ("output", "right"), ("ground", "right")];
    let cases: [(&str, &[&str], &[(&str, &str)]); 5] = [
        (buck, &["C1", "R1"], &[]),
        (buck, stage, &output),
        (
            include_str!("../../../examples/buck-ac-sweep.litzsim"),
            stage,
            &output,
        ),
        (
            include_str!("../../../examples/digital-pwm-buck.litzsim"),
            &["Q1", "Q2"],
            &[("input", "left"), ("sw", "right"), ("ground", "right")],
        ),
        (
            include_str!("../../../examples/pfc.litzsim"),
            &["Q1H", "Q1L", "Q2H", "Q2L", "Q3H", "Q3L"],
            &[
                ("neutral", "left"),
                ("sw1", "left"),
                ("sw2", "left"),
                ("dc", "right"),
                ("ret", "right"),
            ],
        ),
    ];
    for (example, ids, sides) in cases {
        let source: Value = serde_json::from_str(example).unwrap();
        let original = document(&source);
        let stop = 200.0 * source["simulation"]["timeStep_s"].as_f64().unwrap();
        let folded = fold(&source, stop, ids, "Stage");
        let issues = |sheet: &Document| litzsim_core::layout::layout(sheet).unwrap().issues.len();
        assert_eq!(issues(&original), 0);
        assert_eq!(issues(&folded), 0, "{ids:?}");
        assert_eq!(issues(&folded.scoped("Stage").unwrap()), 0, "{ids:?}");
        let body = &json!(folded)["subcircuits"]["Stage"]["parts"];
        for (port, side) in sides {
            assert_eq!(body[port]["parameters"]["side"], *side, "{ids:?} {port}");
        }
        // Expanded in place, the block is the original circuit under new IDs.
        let expanded = edit(&folded, None, json!([{"op":"expandSubcircuit","id":"X1"}])).unwrap();
        assert_eq!(connections(&expanded, "X1_"), connections(&original, ""));
        assert_same_run(&folded, &expanded);
    }
}

/// Fold `ids` and return the circuit with the block expanded again, after
/// checking that both keep every terminal of `original` on its net.
fn fold_keeps_connections(original: &Document, ids: &[&str]) -> [Document; 2] {
    let before = json!(original);
    let folded = edit(
        original,
        None,
        json!([{"op":"createSubcircuit","ids":ids,"name":"Fold"}]),
    )
    .unwrap_or_else(|error| panic!("{ids:?}: {error:?}"));
    let folded = Document::from_bytes(&folded.to_bytes()).unwrap();
    let after = json!(folded);
    let block = after["parts"]
        .as_object()
        .unwrap()
        .keys()
        .find(|id| before["parts"].get(id).is_none())
        .unwrap();
    let expanded = edit(&folded, None, json!([{"op":"expandSubcircuit","id":block}])).unwrap();
    // A selected part whose ID a port took carries a suffix.
    let connected = |sheet: &Document, prefix: &str| {
        let mut groups = connections(sheet, prefix);
        for pins in &mut groups {
            for pin in pins.iter_mut() {
                *pin = pin.replace("_inner.", ".");
            }
            pins.sort();
        }
        groups.sort();
        groups
    };
    let expected = connected(&original.flatten().unwrap(), "");
    let flat = folded.flatten().unwrap();
    assert_eq!(connected(&flat, &format!("{block}/")), expected, "{ids:?}");
    let flat = expanded.flatten().unwrap();
    assert_eq!(connected(&flat, &format!("{block}_")), expected, "{ids:?}");
    [folded, expanded]
}

#[test]
fn folding_pieces_of_a_label_group_joins_them_at_one_port() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/pfc.litzsim")).unwrap();
    let stop = 200.0 * source["simulation"]["timeStep_s"].as_f64().unwrap();
    source["simulation"]["stopTime_s"] = json!(stop);
    let original = document(&source);
    let issues = |sheet: &Document| litzsim_core::layout::layout(sheet).unwrap().issues.len();

    // Only the label iref joins the two reference inputs.
    let ids = ["Error1", "Error2", "PI1", "PI2"];
    let [folded, expanded] = fold_keeps_connections(&original, &ids);
    let body = &json!(folded)["subcircuits"]["Fold"];
    assert_eq!(
        body["nets"]["reference_2"],
        json!(["Error1.in1", "Error2.in1", "reference.p"])
    );
    assert_eq!(issues(&folded), 0);
    assert_eq!(issues(&folded.scoped("Fold").unwrap()), 0);
    assert_same_run(&folded, &expanded);

    // The labels alone move inside, which splits the wires left outside; a
    // net whose driver, one input and one label move; a whole file net.
    for ids in [
        &["Tag_iref_2", "Tag_iref_3"][..],
        &["Iref", "Error2", "Tag_iref_1"],
        &["Error1", "Tag_iref_2", "Error2"],
    ] {
        let [folded, _] = fold_keeps_connections(&original, ids);
        run(&folded);
    }

    // The whole selection is unchanged when no wire can join the pieces.
    let error = edit(
        &original,
        None,
        json!([{"op":"createSubcircuit","ids":["Tag_vac_1","Tag_vac_2","Tag_vac_4"],"name":"Fold"}]),
    )
    .unwrap_err();
    assert_eq!(error.reason, Some("subcircuitLabelSplit"));
    assert!(error.message.contains("vac"), "{}", error.message);
}

#[test]
fn folding_everything_on_a_label_but_the_labels_keeps_each_example_connected() {
    let mut folds = 0;
    for example in [
        "buck-analog-open-loop",
        "buck-analog-pi",
        "buck-dual-loop",
        "buck-transfer-function",
        "clllc-current-loop",
        "control-signals-labels",
        "digital-pwm-buck",
        "interleaved-buck",
        "pfc",
    ] {
        let path = format!(
            "{}/../../examples/{example}.litzsim",
            env!("CARGO_MANIFEST_DIR")
        );
        let original = Document::from_bytes(&std::fs::read(path).unwrap()).unwrap();
        let stored = json!(original);
        for group in connections(&original, "") {
            let (labels, others): (Vec<_>, Vec<_>) = group
                .iter()
                .map(|pin| pin.split_once('.').unwrap().0)
                .partition(|id| stored["parts"][id]["type"] == "label");
            if labels.len() > 1 && others.len() > 1 {
                fold_keeps_connections(&original, &others);
                folds += 1;
            }
        }
    }
    assert!(folds > 20, "{folds}");
}

#[test]
fn a_block_without_terminals_folds_again() {
    // A whole sheet folds into a block without ports, which leaves the next
    // fold no selected terminal to place a port by.
    let source: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    let ids: Vec<_> = source["parts"].as_object().unwrap().keys().collect();
    let whole = edit(
        &document(&source),
        None,
        json!([{"op":"createSubcircuit","ids":ids,"name":"Stage"}]),
    )
    .unwrap();
    let wrapped = edit(
        &whole,
        None,
        json!([{"op":"createSubcircuit","ids":["X1"],"name":"Wrapper"}]),
    )
    .unwrap();
    let saved = json!(wrapped);
    let nested = names(&whole, "parts")
        .into_iter()
        .map(|id| format!("X2/{id}"));
    assert_eq!(names(&wrapped, "parts"), nested.collect::<Vec<_>>());
    assert_eq!(saved["parts"]["X2"]["definition"], "Wrapper");
    assert_eq!(saved["parts"].as_object().unwrap().len(), 1);
    let body = saved["subcircuits"]["Wrapper"]["parts"]
        .as_object()
        .unwrap();
    assert_eq!(body.keys().collect::<Vec<_>>(), ["X1"]);
    assert_eq!(saved["layout"]["X2"], json!(whole)["layout"]["X1"]);
}

#[test]
fn a_fold_in_a_crowded_sheet_puts_the_block_past_its_edge() {
    // Rows of resistors five cells apart leave no room for a block anywhere
    // near the selection, whose centre lies on the resistor between its two.
    let mut source = json!({
        "version":23,
        "simulation":{"timeStep_s":1e-6,"stopTime_s":1e-5},
        "parts":{},"nets":{},"layout":{}
    });
    for y in 0..=10 {
        for x in 0..=10 {
            let id = format!("R{x}_{y}");
            source["parts"][&id] = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
            source["layout"][&id] = json!({"x":5 * x,"y":5 * y});
            if x < 10 {
                source["nets"][format!("n{x}_{y}")] =
                    json!([format!("{id}.n"), format!("R{}_{y}.p", x + 1)]);
            }
        }
    }
    let original = document(&source);
    let issues = |sheet: &Document| litzsim_core::layout::layout(sheet).unwrap().issues.len();
    assert_eq!(issues(&original), 0);
    let folded = edit(
        &original,
        None,
        json!([{"op":"createSubcircuit","ids":["R4_5","R6_5"],"name":"Stage"}]),
    )
    .unwrap();
    assert_eq!(issues(&folded), 0);
    assert_eq!(issues(&folded.scoped("Stage").unwrap()), 0);
    let at = &json!(folded)["layout"]["X1"];
    let inside = |axis: &str| (0..=50).contains(&at[axis].as_i64().unwrap());
    assert!(!(inside("x") && inside("y")), "{at}");
    let expanded = edit(&folded, None, json!([{"op":"expandSubcircuit","id":"X1"}])).unwrap();
    assert_eq!(connections(&expanded, "X1_"), connections(&original, ""));
}

#[test]
fn folding_reports_invalid_names_and_enclosing_ports() {
    let nested = document(&fixture("nested.litzsim"));
    for name in ["1Invalid", "Drive"] {
        let error = edit(
            &nested,
            None,
            json!([{"op":"createSubcircuit","ids":["X1"],"name":name}]),
        )
        .unwrap_err();
        assert_eq!(error.reason, Some("invalidSubcircuitName"));
        assert_eq!(error.target_id.as_deref(), Some(name));
        assert!(error.related_ids.is_empty());
    }
    let error = edit(
        &nested,
        Some("Drive"),
        json!([{"op":"createSubcircuit","ids":["in","S1"],"name":"Inner"}]),
    )
    .unwrap_err();
    assert_eq!(error.reason, Some("enclosingSubcircuitPort"));
    assert_eq!(error.target_id.as_deref(), Some("in"));
    assert!(error.related_ids.is_empty());
}

#[test]
fn nested_definitions_with_different_gains_run_like_the_flat_circuit() {
    let nested = document(&fixture("nested.litzsim"));
    assert_same_run(&nested, &document(&fixture("nested-flat.litzsim")));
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
fn paste_relinks_nested_definitions_before_comparing_and_reuses_the_copy() {
    let mut source = fixture("nested.litzsim");
    for name in ["Drive", "Stage"] {
        source["subcircuits"][name]["source"] = json!({"file":"private.litzsim","definition":name});
    }
    let original = document(&source);
    let ids = source["parts"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let fragment = copy(&original, &ids)
        .unwrap()
        .from_document(Some("a".into()));
    assert!(!fragment.to_text().contains("private.litzsim"));
    let paste = |id| json!([{"op":"paste","fragment":fragment,"documentId":id}]);
    let mut blank = json!(&Document::new());
    blank["simulation"] = source["simulation"].clone();
    let restored = edit(&document(&blank), None, paste("a")).unwrap();
    assert_same_waveforms(&restored, &original);

    // Only the grandchild's gain differs. The unchanged parent must still fork.
    blank["subcircuits"] = source["subcircuits"].clone();
    blank["subcircuits"]["Stage"]["parts"]["G1"]["parameters"]["gain"] = json!("k*3");
    let target = document(&blank);
    let done = apply(&target, &target.revision(), &ops(paste("b"))).unwrap();
    assert_eq!(done.receipt.notices.len(), 3);
    let pasted = Document::from_bytes(&done.document.to_bytes()).unwrap();
    let stored = json!(&pasted);
    assert_eq!(stored["parts"]["X1"]["definition"], "Drive_2");
    assert_eq!(
        stored["subcircuits"]["Drive_2"]["parts"]["S1"]["definition"],
        "Stage_2"
    );
    assert_eq!(stored["variables"]["k_total"], 2);
    assert_same_waveforms(&pasted, &original);
    let again = apply(&pasted, &pasted.revision(), &ops(paste("b"))).unwrap();
    assert!(again.receipt.notices.is_empty());
    assert_eq!(
        json!(&again.document)["parts"]["X2"]["definition"],
        "Drive_2"
    );
    assert_eq!(json!(&again.document)["subcircuits"], stored["subcircuits"]);
    let local = edit(&target, None, paste("a")).unwrap();
    assert_eq!(json!(&local)["subcircuits"], json!(&target)["subcircuits"]);
    let block = copy(&original, &["X1".into()])
        .unwrap()
        .from_document(Some("a".into()));
    for name in ["Drive", "Stage"] {
        let error = edit(
            &original,
            Some(name),
            json!([{"op":"paste","fragment":block,"documentId":"a"}]),
        )
        .unwrap_err();
        assert_eq!(error.reason, Some("cycle"));
    }
}

fn paste_all(source: &Document, same: bool) -> Value {
    let ids = json!(source)["parts"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let fragment = copy(source, &ids)
        .unwrap()
        .from_document(Some("source".into()));
    json!([{"op":"paste","fragment":fragment,"documentId":if same {"source"} else {"other"}}])
}

fn reopen_and_undo(before: &Document, after: &Document) -> Document {
    let saved = after.to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert_eq!(reopened.to_bytes(), saved);
    let undone =
        litzsim_core::circuit::undo(&reopened, &after.revision(), &before.revision(), before)
            .unwrap();
    assert_eq!(undone.document.to_bytes(), before.to_bytes());
    reopened
}

#[test]
fn paste_moved_block_pins_release_only_the_attached_tree_before_parent_comparison() {
    let buck: Value = serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    let load = fold(&buck, 1e-4, &["C1", "R1"], "LoadStage");
    let power = fold(
        &json!(&load),
        1e-4,
        &["X1", "D1", "GND", "V1", "Q1"],
        "Power",
    );
    let mut blank = json!(Document::new());
    blank["simulation"] = json!(&load)["simulation"].clone();
    for (source, same) in [(&load, false), (&power, false), (&power, true)] {
        let mut destination = blank.clone();
        destination["subcircuits"] = json!(&load)["subcircuits"].clone();
        let parts = &mut destination["subcircuits"]["LoadStage"]["parts"];
        if same {
            parts["ground"]["parameters"]["side"] = json!("bottom");
        } else {
            parts["R1"]["parameters"]["resistance_ohm"] = json!(9);
        }
        let before = document(&destination);
        let mut batch = paste_all(source, same);
        // The empty destination assigns the same fresh part and net IDs.
        let reference = edit(&document(&blank), None, batch.clone()).unwrap();
        let done = apply(&before, &before.revision(), &ops(batch.clone())).unwrap();
        let pasted = reopen_and_undo(&before, &done.document);
        assert_eq!(pasted.flat_json().unwrap(), reference.flat_json().unwrap());
        let stored = json!(&pasted);
        let nested = stored["subcircuits"].get("Power").is_some();
        let (sheet, fixed, released) = if nested {
            (&stored["subcircuits"]["Power"], "input", "Power/ground")
        } else {
            (&stored, "net3", "net2")
        };
        assert_eq!(
            sheet["parts"]["X1"]["definition"],
            if same { "LoadStage" } else { "LoadStage_2" }
        );
        assert_eq!(sheet["routes"].as_object().unwrap().len(), 1);
        assert_eq!(
            sheet["routes"][fixed],
            if nested {
                json!(&power)["subcircuits"]["Power"]["routes"]["input"].clone()
            } else {
                json!(&reference)["routes"][fixed].clone()
            }
        );
        assert!(done.receipt.notices.iter().any(|n| n.target_id == released));
        batch[0]["grid"] = json!([100, 100]);
        let again = edit(&pasted, None, batch).unwrap();
        assert_eq!(json!(&again)["subcircuits"], stored["subcircuits"]);
        reopen_and_undo(&pasted, &again);
    }
    // Even with no geometry change, a corrupt internal tree must fail atomically.
    let mut corrupt = paste_all(&power, false);
    corrupt[0]["fragment"]["subcircuits"]["Power"]["routes"]["input"]["pins"]["Q1.d"] = json!(99);
    let original = document(&blank);
    let err = edit(&original, None, corrupt).unwrap_err();
    assert_eq!(err.reason, Some("invalidRoute"));
    assert_eq!(err.path.as_deref(), Some("/subcircuits/Power/routes/input"));
    assert_eq!(original.to_bytes(), document(&blank).to_bytes());
}

#[test]
fn paste_wider_obc_blocks_keep_fixed_routes_connections_and_waveforms() {
    let mut obc: Value = serde_json::from_str(include_str!(
        "../../../examples/obc-single-stage-primitive.litzsim"
    ))
    .unwrap();
    obc["simulation"]["stopTime_s"] = json!(1e-4);
    let mut blank = json!(Document::new());
    blank["simulation"] = obc["simulation"].clone();
    let batch = paste_all(&document(&obc), false);
    let reference = edit(&document(&blank), None, batch.clone()).unwrap();
    for name in ["GateSwap", "GateDrive"] {
        let mut destination = blank.clone();
        destination["subcircuits"] = obc["subcircuits"].clone();
        destination["subcircuits"][name]["variables"]["different"] = json!(42);
        let before = document(&destination);
        let done = apply(&before, &before.revision(), &ops(batch.clone())).unwrap();
        let pasted = reopen_and_undo(&before, &done.document);
        let stored = json!(&pasted);
        assert!(stored["subcircuits"].get(format!("{name}_2")).is_some());
        for field in ["layout", "routes", "nets"] {
            assert_eq!(stored[field], json!(&reference)[field]);
        }
        assert_eq!(pasted.flat_json().unwrap(), reference.flat_json().unwrap());
        assert_same_waveforms(&pasted, &reference);
        let issues = litzsim_core::layout::layout(&pasted).unwrap().issues;
        let failed: Vec<_> = issues.iter().filter(|i| i.code == "routeFailed").collect();
        assert_eq!(failed.len(), 1);
        let pair = &failed[0].targets;
        assert_eq!(stored["nets"]["net7"], json!([pair[1].id, pair[0].id]));
        check_add_with_undrawn_wire(&pasted);
        let notices = json!(done.receipt.notices);
        assert_eq!(
            notices
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["kind"] == "pasteRouteFailed")
                .count(),
            1
        );
        // The label outputs cannot be duplicated. Keep the definitions and
        // remove the first group before pasting the same complete drawing.
        let remove: Vec<_> = done
            .receipt
            .created
            .iter()
            .rev() // Remove obstructing blocks before deleting their neighbours.
            .map(|id| json!({"op":"delete","id":id}))
            .collect();
        let cleared = edit(&pasted, None, json!(remove)).unwrap();
        let again = edit(&cleared, None, batch.clone()).unwrap();
        assert_eq!(json!(&again), stored);
        reopen_and_undo(&cleared, &again);
    }

    // The same drawing inside a new parent must contribute to the notice
    // count even though the outer sheet has no wires of its own.
    let mut wrapped = blank.clone();
    let drawing = json!(&reference);
    wrapped["subcircuits"] = drawing["subcircuits"].clone();
    for key in ["parts", "layout", "routes", "nets", "variables"] {
        wrapped["subcircuits"]["Bridge"][key] = drawing[key].clone();
    }
    wrapped["parts"]["X1"] = json!({"type":"subcircuit","definition":"Bridge","parameters":{}});
    wrapped["layout"]["X1"] = json!({"x":0,"y":0});
    blank["subcircuits"] = drawing["subcircuits"].clone();
    blank["subcircuits"]["GateDrive"]["variables"]["different"] = json!(42);
    let before = document(&blank);
    let batch = ops(paste_all(&document(&wrapped), false));
    let done = apply(&before, &before.revision(), &batch).unwrap();
    let pasted = reopen_and_undo(&before, &done.document);
    let notices = json!(done.receipt.notices);
    assert!(
        notices
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["kind"] == "pasteRouteFailed" && n["targetId"] == "Bridge/X8.b")
    );
    assert_eq!(
        json!(&pasted)["subcircuits"]["Bridge"]["routes"],
        drawing["routes"]
    );
    let again = apply(&pasted, &pasted.revision(), &batch).unwrap();
    assert!(again.receipt.notices.is_empty());
    assert_eq!(
        json!(&again.document)["subcircuits"],
        json!(&pasted)["subcircuits"]
    );
}

fn check_add_with_undrawn_wire(pasted: &Document) {
    let before = json!(pasted);
    let revision = pasted.revision();
    let add = |kind: &str, grid: [i32; 2]| {
        let batch = ops(json!([{"op":"add","type":kind,"grid":grid}]));
        apply(pasted, &revision, &batch)
    };
    // Covering the wire can trade one failed branch for another, too.
    for (grid, reason, net) in [
        ([35, 33], "routeFailed", "net6"),
        ([5, 35], "routeFailed", "net51"),
        ([52, 11], "routeConflict", "net23"),
    ] {
        let error = add("resistor", grid).unwrap_err();
        assert_eq!(error.reason, Some(reason));
        assert_eq!(error.target_id.as_deref(), Some(net));
    }
    for (kind, grid) in [
        ("resistor", [200, 200]),
        ("resistor", [-100, -100]),
        ("resistor", [0, 300]),
        ("ground", [200, 200]),
        ("constant", [300, 0]),
    ] {
        let added = add(kind, grid).unwrap();
        assert_eq!(added.receipt.created.len(), 1);
        let id = &added.receipt.created[0];
        let reopened = reopen_and_undo(pasted, &added.document);
        let mut stored = json!(&reopened);
        let mut take = |field: &str| stored[field].as_object_mut().unwrap().remove(id).unwrap();
        assert_eq!(take("parts")["type"], kind);
        assert_eq!(take("layout"), json!({"x":grid[0],"y":grid[1]}));
        assert_eq!(stored, before);
        let drawing = litzsim_core::layout::layout(&reopened).unwrap();
        let mut failures = drawing.issues.iter().filter(|i| i.code == "routeFailed");
        let [a, b] = &failures.next().unwrap().targets;
        let net = drawing.pins[&a.id].net_id.unwrap();
        assert_eq!(drawing.pins[&b.id].net_id, Some(net));
        assert!(failures.next().is_none());
        if kind == "resistor" && grid == [200, 200] {
            let delete = ops(json!([{"op":"delete","id":id}]));
            let deleted = apply(&reopened, &reopened.revision(), &delete).unwrap();
            let restored = reopen_and_undo(&reopened, &deleted.document);
            assert_eq!(restored.to_bytes(), pasted.to_bytes());

            // With the resistor on the wire, removing it trades one
            // failed branch for another even on the same search grid.
            let moved = edit(
                &reopened,
                None,
                json!([{"op":"move","id":id,"grid":[35,33]}]),
            )
            .unwrap();
            let error = apply(&moved, &moved.revision(), &delete).unwrap_err();
            assert_eq!(error.reason, Some("routeFailed"));
            assert_eq!(error.target_id.as_deref(), Some("net7"));
        }
    }
}

#[test]
fn paste_between_definition_sheets_uses_only_local_variables() {
    let original = document(&fixture("nested.litzsim"));
    let fragment = copy(&original.scoped("Stage").unwrap(), &["G1".into()]).unwrap();
    let pasted = edit(
        &original,
        Some("Drive"),
        json!([{"op":"paste","fragment":fragment}]),
    )
    .unwrap();
    let stored = json!(&pasted);
    assert_eq!(
        stored["subcircuits"]["Drive"]["variables"]["k"],
        stored["subcircuits"]["Stage"]["variables"]["k"]
    );
    assert!(stored["variables"].get("k").is_none());
    assert_eq!(Document::from_bytes(&pasted.to_bytes()).unwrap(), pasted);
}

#[test]
fn export_subcircuit_keeps_local_overrides_separate_from_file_intervals() {
    let mut source = fixture("nested.litzsim");
    source["variables"] = json!({"k_total":2,"unused":99,"ka":0.000005,"dt":"ka*2"});
    source["simulation"]["timeStep_s"] = json!("dt");
    source["simulation"]["outputStep_s"] = json!("dt*2");
    let original = document(&source);
    let inner = original
        .export_subcircuit("Stage", Some("S1"), Some("Drive"))
        .unwrap()
        .document;
    assert_eq!(Document::from_bytes(&inner.to_bytes()).unwrap(), inner);
    let numeric = json!(inner.numeric());
    assert_eq!(numeric["simulation"]["timeStep_s"], 0.00001);
    assert_eq!(numeric["simulation"]["outputStep_s"], 0.00002);
    assert_eq!(numeric["parts"]["X1"]["parameters"]["k"], 2.0);
    assert_eq!(json!(&inner)["parts"]["X1"]["parameters"]["k"], "ka");
    assert_eq!(json!(&inner)["subcircuits"].as_object().unwrap().len(), 1);

    let outer = original
        .export_subcircuit("Drive", Some("X1"), None)
        .unwrap()
        .document;
    let stored = json!(&outer);
    assert_eq!(stored["subcircuits"], json!(&original)["subcircuits"]);
    assert_eq!(stored["simulation"], source["simulation"]);
    assert!(stored["variables"].get("unused").is_none());
    assert_eq!(stored["parts"]["X1"]["parameters"]["kb"], "k_total*2");
    let blank = Document::new();
    assert_eq!(
        json!(blank.first_block_parameters(&outer, "Drive")),
        json!({"kb":4.0})
    );
    assert!(blank.first_block_parameters(&outer, "Stage").is_none());
    // Read the source overrides even when main or nested blocks already exist.
    assert_eq!(
        json!(original.first_block_parameters(&outer, "Drive")),
        json!({"kb":4.0})
    );
    let mut unused = json!(&blank);
    unused["subcircuits"] = stored["subcircuits"].clone();
    let unused = document(&unused);
    assert_eq!(
        json!(unused.first_block_parameters(&outer, "Drive")),
        json!({"kb":4.0})
    );
    assert_eq!(
        json!(unused.first_block_parameters(&inner, "Stage")),
        json!({"k":2.0})
    );
    assert!(blank.first_block_parameters(&original, "Drive").is_none());
    let tile = original
        .export_subcircuit("Drive", None, None)
        .unwrap()
        .document;
    assert_eq!(json!(tile)["parts"]["X1"]["parameters"], json!({}));
    assert!(json!(tile)["variables"].get("k_total").is_none());
}

#[test]
fn imported_pfc_and_cllc_run_like_the_flat_system() {
    let mut system: Value =
        serde_json::from_str(include_str!("../../../examples/pfc-cllc-system.litzsim")).unwrap();
    system["simulation"]["stopTime_s"] = json!(0.001);
    // Independently assemble the flat topology by joining the original stages
    // at dc/ret, starting from the flat PFC control benchmark.
    let pfc = fixture("pfc-control-flat.litzsim");
    let cllc: Value =
        serde_json::from_str(include_str!("../../../examples/clllc-current-loop.litzsim")).unwrap();
    let mut parts = serde_json::Map::new();
    let mut nets = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (source, prefix, removed, outside) in [
        (
            &pfc,
            "X1_",
            &["Load", "Rstep"][..],
            &["Cdc", "Vac", "GND"][..],
        ),
        (&cllc, "X2_", &["Bus", "G"][..], &["Bat"][..]),
    ] {
        let part_id = |id: &str| {
            if outside.contains(&id) {
                id.to_owned()
            } else {
                format!("{prefix}{id}")
            }
        };
        for (id, part) in source["parts"].as_object().unwrap() {
            if !removed.contains(&id.as_str()) {
                parts.insert(part_id(id), part.clone());
            }
        }
        for (id, pins) in source["nets"].as_object().unwrap() {
            let net = match id.as_str() {
                "bus" => "dc".into(),
                "g" => "ret".into(),
                "ac" | "neutral" | "dc" | "ret" | "battery" | "bn" => id.clone(),
                _ => format!("{prefix}{id}"),
            };
            nets.entry(net)
                .or_default()
                .extend(pins.as_array().unwrap().iter().filter_map(|pin| {
                    let (id, terminal) = pin.as_str().unwrap().split_once('.').unwrap();
                    (!removed.contains(&id)).then(|| format!("{}.{terminal}", part_id(id)))
                }));
        }
    }
    nets.retain(|_, pins| !pins.is_empty());
    let flat = document(&json!({
        "version":36, "parts":parts, "nets":nets, "layout":{},
        "variables":cllc["variables"], "simulation":system["simulation"]
    }));
    assert_labeled_run(
        &document(&system),
        &flat,
        &[
            ("X1_", "vac", "pol", 2),
            ("X1_", "vdc", "vlink", 2),
            ("X1_", "iL1", "CS1", 2),
            ("X1_", "iL2", "CS2", 2),
            ("X1_", "g1h", "Cmp1H", 2),
            ("X1_", "g1l", "Cmp1L", 2),
            ("X1_", "g2h", "Cmp2H", 2),
            ("X1_", "g2l", "Cmp2L", 2),
            ("X1_", "g3h", "Cmp3H", 2),
            ("X1_", "g3l", "Cmp3L", 2),
            ("X1_X1_", "ff", "feedforward", 3),
            ("X1_X1_", "iref", "reference", 3),
            ("X1_X1_", "g3h", "Cmp3H", 3),
        ],
    );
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
        "version": 19,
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
    let mut source = labelled();
    let wave = run(&document(&source));
    // A name on the outer sheet can already look like an expanded label.
    source["parts"]["Lt"]["parameters"]["text"] = json!("X1/sig");
    source["parts"]["Lu"]["parameters"]["text"] = json!("X1/sig");
    source["parts"]["X1_G"] = json!({"type":"label","parameters":{"text":"unused"}});
    let original = document(&source);
    let expanded = edit(
        &original,
        None,
        json!([{"op":"expandSubcircuit","id":"X1"}]),
    )
    .unwrap();
    let flat = expanded.flat_json().unwrap();
    assert_eq!(flat["parts"]["X1_G_2"]["parameters"]["gain"], 2.0);
    assert_eq!(flat["parts"]["X1_La"]["parameters"]["text"], "X1/sig_2");
    assert!(wave.rows().eq(run(&expanded).rows()));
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
fn detaching_copies_the_definition_without_coupling_other_runs() {
    let mut source = labelled();
    source["simulation"]["outputStart_s"] = json!(0.001);
    source["subcircuits"]["Amp"]["source"] = json!({"file":"amp.litzsim","definition":"Amp"});
    source["subcircuits"]["Amp"]["parts"]["Spare"] = json!({
        "type":"gain","parameters":{"gain":1},"state":"disabled","record":{"output":true}
    });
    let before = document(&source);
    for name in ["Amp", "bad/name"] {
        let error = edit(
            &before,
            None,
            json!([{"op":"detachSubcircuit","id":"X1","name":name}]),
        )
        .unwrap_err();
        assert_eq!(error.operation, Some(1));
    }
    let detached = edit(
        &before,
        None,
        json!([{"op":"detachSubcircuit","id":"X1","name":"Copy"}]),
    )
    .unwrap();
    assert!(detached.subcircuit_source("Copy").unwrap().is_none());
    assert!(detached.subcircuit_source("Amp").unwrap().is_some());
    let stored: Value = serde_json::from_slice(&detached.to_bytes()).unwrap();
    let original: Value = serde_json::from_slice(&before.to_bytes()).unwrap();
    assert_eq!(stored["version"], 37);
    assert_eq!(stored["simulation"], original["simulation"]);
    let mut copied = original["subcircuits"]["Amp"].clone();
    copied.as_object_mut().unwrap().remove("source");
    assert_eq!(stored["subcircuits"]["Copy"], copied);
    assert_eq!(copied["parts"]["Spare"]["state"], "disabled");
    assert_eq!(copied["parts"]["Spare"]["record"]["output"], true);
    let changed = edit(
        &detached,
        Some("Copy"),
        json!([{"op":"setParameter","id":"G","key":"gain","value":4}]),
    )
    .unwrap();
    let (before, changed) = (run(&before), run(&changed));
    assert_eq!(before.channels(), changed.channels());
    assert_eq!(changed.rows().next().unwrap()[0], 0.001);
    for (before, after) in before.rows().zip(changed.rows()) {
        assert_eq!(before[1], 2.0);
        assert_eq!(after[1], 4.0);
        assert_eq!(before[2].to_bits(), after[2].to_bits());
    }
}

#[test]
fn expanding_an_import_checks_the_references_it_must_rewrite() {
    let stage = json!({
        "parts":{"K":{"type":"constant","parameters":{"value":1}}},
        "nets":{}, "layout":{}
    });
    let doc = document(&json!({
        "version":37, "simulation":{"timeStep_s":0.001,"stopTime_s":0.01},
        "parts":{"X1":{"type":"subcircuit","definition":"Stage","parameters":{}}},
        "nets":{}, "layout":{}, "subcircuits":{"Stage":stage}
    }));
    let import = |body: &Value| {
        json!({
            "op":"importSubcircuit","replace":true,"bundle":{"Stage":body},
            "source":{"file":"stage.litzsim","definition":"Stage"}
        })
    };
    let expand = json!({"op":"expandSubcircuit","id":"X1"});
    let mut missing = stage.clone();
    missing["nets"]["N"] = json!(["K.out", "Missing.in"]);

    // A later import can replace a draft before anything reads its terminals.
    let updated = edit(
        &doc,
        None,
        json!([import(&missing), import(&stage), expand]),
    )
    .unwrap();
    let reopened = Document::from_bytes(&updated.to_bytes()).unwrap();
    assert_eq!(names(&reopened, "parts"), ["X1_K"]);

    let mut terminal = stage.clone();
    terminal["nets"]["N"] = json!(["K.out", "bad"]);
    let mut bend = stage.clone();
    bend["bends"]["bad"] = json!({"x":1,"y":1});
    let mut label = stage.clone();
    label["parts"]["L"] = json!({"type":"label","parameters":{}});
    let mut clock = stage.clone();
    clock["parts"]["S"] = json!({"type":"sampler","parameters":{
        "soc":{"mode":"pwm","pwm":"Missing/PWM","position":0.5}
    }});
    for (body, target) in [
        (missing, "Missing.in"),
        (terminal, "bad"),
        (bend, "bad"),
        (label, "L"),
        (clock, "S"),
    ] {
        let error = edit(&doc, None, json!([import(&body), expand])).unwrap_err();
        assert_eq!(error.code, "operationFailed", "{error:?}");
        assert_eq!(error.operation, Some(2), "{error:?}");
        assert_eq!(error.target_id.as_deref(), Some(target), "{error:?}");
        assert_eq!(
            error.path.as_deref(),
            Some("/subcircuits/Stage"),
            "{error:?}"
        );
    }
}

#[test]
fn editing_an_expanded_draft_needs_the_block_definition_only_when_used() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    source["parts"]["X1"] = json!({"type":"subcircuit","definition":"Stage","parameters":{}});
    source["layout"]["X1"] = json!({"x":30,"y":30});
    source["subcircuits"] = json!({"Stage":{
        "parts":{"K":{"type":"constant","parameters":{"value":1}}}, "nets":{}, "layout":{}
    }});
    let doc = document(&source);
    let import = json!({
        "op":"importSubcircuit","replace":true,
        "source":{"file":"stage.litzsim","definition":"Stage"},
        "bundle":{"Stage":{
            "parts":{"Y":{"type":"subcircuit","parameters":{}}}, "nets":{}, "layout":{}
        }}
    });
    let expand = json!({"op":"expandSubcircuit","id":"X1"});
    let cut = json!({"op":"removeBranch","terminals":["V1.p","R1.p"],"from":[0,32],"to":[96,32]});
    let connect = json!({"op":"connect","a":"R1.p","b":"R1.n"});
    let mut wired = import.clone();
    wired["bundle"]["Stage"]["parts"]["Z"] =
        json!({"type":"subcircuit","definition":"Leaf","parameters":{}});
    wired["bundle"]["Stage"]["nets"] = json!({"n":["Y.P","Z.P"]});
    wired["bundle"]["Stage"]["layout"] = json!({"Y":{"x":0,"y":0},"Z":{"x":8,"y":0}});
    wired["bundle"]["Leaf"] = json!({
        "parts":{"P":{"type":"port","parameters":{"side":"left"}}},
        "nets":{}, "layout":{"P":{"x":0,"y":0}}
    });

    // Dropping the draft before drawing the wire still permits the cut.
    let updated = edit(&doc, None, json!([
        import, expand, {"op":"delete","id":"X1_Y"}, {"op":"removeSubcircuit","name":"Stage"}, cut
    ])).unwrap();
    let reopened = Document::from_bytes(&updated.to_bytes()).unwrap();
    assert_eq!(reopened.inspect().pin_nets["V1.p"], None);

    let check_missing = |document: &Document, draft: &Value, op: &Value| {
        let error = edit(document, None, json!([draft, expand, op])).unwrap_err();
        assert_eq!(error.code, "operationFailed", "{error:?}");
        assert_eq!(error.operation, Some(3), "{error:?}");
        assert_eq!(error.target_id.as_deref(), Some("X1_Y"), "{error:?}");
        assert_eq!(error.reason, Some("undefined"), "{error:?}");
        assert_eq!(
            error.path.as_deref(),
            Some("/parts/X1_Y/definition"),
            "{error:?}"
        );
    };
    for op in [
        json!({"op":"setParameter","id":"X1_Y","key":"k","value":1}),
        cut.clone(),
        json!({"op":"setNetRoute","netId":"output","junctionGrid":[7,1]}),
        json!({"op":"setNetRoute","netId":"input","route":{
            "points":[[0,1],[3,1]],"edges":[[0,1]],"pins":{"V1.p":0,"R1.p":1}
        }}),
    ] {
        check_missing(&doc, &import, &op);
    }
    check_missing(&doc, &wired, &cut);
    check_missing(&doc, &wired, &connect);

    let mut repaired = wired.clone();
    repaired["bundle"]["Stage"]["parts"]["Y"]["definition"] = json!("Leaf");
    edit(&doc, None, json!([wired, repaired, expand, cut])).unwrap();

    // Inferring the PI's clock expands even an unwired block before drawing.
    let buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    source["parts"]["PI"] = buck["parts"]["PI"].clone();
    source["layout"]["PI"] = json!({"x":20,"y":20});
    let with_pi = document(&source);
    check_missing(&with_pi, &import, &cut);

    // Both symbol placement and PI clock inference read the expanded part's state.
    let mut unsupported = import.clone();
    unsupported["bundle"]["Stage"]["parts"]["Y"] =
        json!({"type":"constant","parameters":{"value":1},"state":"bypassed"});
    for sheet in [&doc, &with_pi] {
        let error = edit(sheet, None, json!([unsupported, expand, cut])).unwrap_err();
        assert_eq!(error.code, "operationFailed");
        assert_eq!(error.operation, Some(3));
        assert_eq!(error.target_id.as_deref(), Some("X1_Y"));
        assert_eq!(error.reason, Some("unsupportedBypass"));
        assert_eq!(error.path.as_deref(), Some("/parts/X1_Y/state"));
    }

    let mut fixed = import.clone();
    fixed["bundle"]["Stage"]["parts"]["Y"]["definition"] = json!("Leaf");
    fixed["bundle"]["Leaf"] = source["subcircuits"]["Stage"].clone();
    edit(&with_pi, None, json!([import, fixed, expand, cut])).unwrap();
}

#[test]
fn expanding_keeps_inner_states_and_freezes_math_and_nested_overrides() {
    let mut source = fixture("nested.litzsim");
    source["subcircuits"]["Drive"]["parts"]["V1"]["state"] = json!("disabled");
    source["subcircuits"]["Drive"]["parts"]["Rs"]["state"] = json!("bypassed");
    source["subcircuits"]["Drive"]["variables"]["offset"] = json!(-2.0);
    source["subcircuits"]["Drive"]["parts"]["Math"] = json!({
        "type":"mathFunction","parameters":{"inputCount":1,"expression":"x + offset^2 + 1mV"}
    });
    source["variables"]["offset"] = json!(100);
    source["variables"]["V"] = json!(3);
    source["subcircuits"]["Drive"]["parts"]["S1"]["parameters"] = json!({});
    let expanded = edit(
        &document(&source),
        None,
        json!([{"op":"expandSubcircuit","id":"X1"}]),
    )
    .unwrap();
    let stored = serde_json::to_value(&expanded).unwrap();
    assert_eq!(stored["parts"]["X1_Rs"]["state"], "bypassed");
    assert_eq!(stored["parts"]["X1_Rs"]["record"]["current"], true);
    assert_eq!(stored["parts"]["X1_V1"]["state"], "disabled");
    assert_eq!(
        stored["parts"]["X1_Math"]["parameters"]["expression"],
        "x + (-2e0)^2 + 1e-3"
    );
    assert_eq!(stored["parts"]["X1_S1"]["definition"], "Stage");
    assert_eq!(stored["parts"]["X1_S1"]["parameters"], json!({}));
    assert_eq!(stored["parts"]["X1_S2"]["parameters"]["k"], 4.0);
    assert_eq!(
        Document::from_bytes(&expanded.to_bytes())
            .unwrap()
            .revision(),
        expanded.revision()
    );
}

#[test]
fn folding_a_label_boundary_captures_direct_variable_values() {
    let mut source = labelled();
    source["variables"] = json!({"base":2,"factor":"2*base"});
    source["parts"]["O3"]["parameters"]["gain"] = json!("factor");
    // O3 and Five share only a label, with no drawn net crossing the selection.
    let folded = fold(&source, 0.002, &["Five", "Lt"], "Driver");
    let stored = serde_json::to_value(&folded).unwrap();
    assert_eq!(
        stored["subcircuits"]["Driver"]["parts"]["sig"]["type"],
        "outputPort"
    );
    let folded = edit(
        &folded,
        None,
        json!([{"op":"createSubcircuit","ids":["O3"],"name":"Consumer"}]),
    )
    .unwrap();
    let stored = serde_json::to_value(&folded).unwrap();
    assert_eq!(
        stored["subcircuits"]["Consumer"]["variables"],
        json!({"factor":4})
    );
    let reopened = Document::from_bytes(&folded.to_bytes()).unwrap();
    assert_eq!(reopened.revision(), folded.revision());
    assert_eq!(
        stored["parts"]["X4"]["parameters"],
        json!({"factor":"factor"})
    );
    let changed = edit(
        &folded,
        None,
        json!([{"op":"setVariable","name":"base","value":3}]),
    )
    .unwrap();
    assert_eq!(
        changed.flat_json().unwrap()["parts"]["X4/O3"]["parameters"]["gain"],
        6.0
    );
    let wave = run(&changed);
    let index = wave
        .channels()
        .iter()
        .position(|c| c.name == "X4/O3_out")
        .unwrap();
    assert_eq!(wave.rows().last().unwrap()[index], 30.0);

    // A fold inside an existing definition keeps that definition's interface.
    let nested = edit(
        &folded,
        Some("Amp"),
        json!([
            {"op":"createSubcircuit","ids":["G"],"name":"Core"}
        ]),
    )
    .unwrap();
    let flat = nested.flat_json().unwrap();
    assert_eq!(flat["parts"]["X1/X1/G"]["parameters"]["gain"], 2.0);
    assert_eq!(flat["parts"]["X2/X1/G"]["parameters"]["gain"], 3.0);
}

/// Every channel of `folded`, named without its block path, holds the same
/// bits as the channel of that name in `flat`.
fn assert_same_channels(folded: &Document, flat: &Document) {
    let (folded, flat) = (run(folded), run(flat));
    let local = |wave: &Waveform| -> BTreeMap<String, Vec<u64>> {
        wave.channels()
            .iter()
            .enumerate()
            .map(|(index, channel)| {
                let name = channel.name.rsplit('/').next().unwrap().to_owned();
                (name, wave.rows().map(|row| row[index].to_bits()).collect())
            })
            .collect()
    };
    let (folded, flat) = (local(&folded), local(&flat));
    assert_eq!(folded.len(), flat.len());
    for (name, bits) in &flat {
        assert!(folded[name] == *bits, "{name}");
    }
}

#[test]
fn folding_s_variables_moves_their_text_and_links_numeric_inputs() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/buck-s-variables.litzsim")).unwrap();
    source["simulation"]["stopTime_s"] = json!(0.0005);
    // The text moves as written, and Gol reaches Gc and Gf only through itself.
    source["variables"]["Gc"] = json!("Kp +\n  Ki / s");
    source["variables"]["Gol"] = json!("Gc*Gf");
    source["parts"]["TF1"]["parameters"]["expression"] = json!("Gol");
    let original = document(&source);
    let moved = json!({
        "Gc": "Kp +\n  Ki / s",
        "Gf": "wc/(s + wc)",
        "Gol": "Gc*Gf",
        "Ki": 50,
        "Kp": 0.02,
        "wc": 62831.853071795864
    });
    let links = json!({"Ki":"Ki","Kp":"Kp","wc":"wc"});
    let kp = json!([{"op":"setVariable","name":"Kp","value":0.05}]);
    for ids in [&["ERR", "TF1"][..], &["CMD", "ERR", "TF1", "CAR1", "CMP1"]] {
        let folded = fold(&source, 0.0005, ids, "Ctl");
        let stored = json!(folded);
        assert_eq!(stored["subcircuits"]["Ctl"]["variables"], moved, "{ids:?}");
        assert_eq!(stored["parts"]["X1"]["parameters"], links);
        // Outer variables stay, used or not, as numeric ones already do.
        assert_eq!(stored["variables"], source["variables"]);
        assert_same_channels(&folded, &original);
        // Kp outside still sets the transfer function inside.
        let changed = edit(&folded, None, kp.clone()).unwrap();
        assert_same_channels(&changed, &edit(&original, None, kp.clone()).unwrap());
        // Expanding writes the block's coefficients and runs the same.
        let expanded = edit(&folded, None, json!([{"op":"expandSubcircuit","id":"X1"}])).unwrap();
        assert_same_run(&folded, &expanded);
    }

    // A selected block brings only the numeric values it links. The new
    // definition and the nested one each keep their own Kp.
    let inner = fold(&source, 0.0005, &["ERR", "TF1"], "Ctl");
    let outer = edit(
        &inner,
        None,
        json!([{"op":"createSubcircuit","ids":["CMD","X1","CAR1","CMP1"],"name":"Mod"}]),
    )
    .unwrap();
    let stored = json!(outer);
    assert_eq!(
        stored["subcircuits"]["Mod"]["variables"],
        json!({"Ki":50,"Kp":0.02,"wc":62831.853071795864})
    );
    assert_eq!(stored["parts"]["X2"]["parameters"], links);
    assert_same_channels(&outer, &original);
    let changed = edit(&outer, None, kp.clone()).unwrap();
    assert_same_channels(&changed, &edit(&original, None, kp.clone()).unwrap());

    // Inside a definition, the fold reads that definition's variables.
    let nested = edit(
        &inner,
        Some("Ctl"),
        json!([{"op":"createSubcircuit","ids":["TF1"],"name":"Comp"}]),
    )
    .unwrap();
    let stored = json!(nested);
    assert_eq!(stored["subcircuits"]["Comp"]["variables"], moved);
    assert_eq!(
        stored["subcircuits"]["Ctl"]["parts"]["X1"]["parameters"],
        links
    );
    assert_same_channels(&nested, &original);
    let changed = edit(&nested, None, kp.clone()).unwrap();
    assert_same_channels(&changed, &edit(&original, None, kp).unwrap());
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
    let mut source = fixture("nested.litzsim");
    source["bends"] = json!({"X1.p":{"x":5,"y":6}, "X1.n":{"x":7,"y":8}});
    let nested = document(&source);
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
    let swapped = edit(
        &nested,
        Some("Drive"),
        json!([
            {"op":"rename","id":"p","newId":"Tmp"},
            {"op":"rename","id":"n","newId":"p"},
            {"op":"rename","id":"Tmp","newId":"n"}
        ]),
    )
    .unwrap();
    let stored = serde_json::to_value(&swapped).unwrap();
    assert_eq!(stored["nets"]["load"], json!(["X1.n", "R1.p", "C1.p"]));
    assert_eq!(
        stored["bends"],
        json!({"X1.n":{"x":5,"y":6}, "X1.p":{"x":7,"y":8}})
    );
    // A fixed route on each side of the definition boundary must follow the same rename.
    let mut fixed = fixture("nested.litzsim");
    fixed["routes"] = json!({"ref":{"points":[[1,0],[6,0]],"edges":[[0,1]],
        "pins":{"STEP1.out":0,"X1.in":1}}});
    fixed["subcircuits"]["Drive"]["routes"] = json!({"a":{
        "points":[[1,0],[3,0]],"edges":[[0,1]],"pins":{"in.p":0,"S1.in":1}}});
    let file = document(&fixed);
    let change = apply_in(
        &file,
        &file.revision(),
        &ops(json!([{"op":"rename","id":"in","newId":"command"}])),
        Some("Drive"),
    )
    .unwrap();
    assert_eq!(change.receipt.route_changes.len(), 2);
    let stored = serde_json::to_value(&change.document).unwrap();
    assert_eq!(stored["routes"]["ref"]["pins"]["X1.command"], 1);
    assert_eq!(
        stored["subcircuits"]["Drive"]["routes"]["a"]["pins"]["command.p"],
        0
    );
    assert_eq!(document(&stored).to_bytes(), change.document.to_bytes());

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
fn pass_through_reports_the_open_block_input() {
    let mut source = json!({
        "version":19,
        "subcircuits":{"Pass":{
            "parts":{
                "in":{"type":"inputPort","parameters":{"side":"left"}},
                "out":{"type":"outputPort","parameters":{"side":"right"}}
            },
            "nets":{"pass":["in.p","out.p"]},"layout":{}
        }},
        "parts":{
            "X1":{"type":"subcircuit","definition":"Pass","parameters":{}},
            "Tag":{"type":"label","parameters":{"text":"outer"}},
            "S":{"type":"constant","parameters":{"value":2},"record":{"output":true}}
        },
        "nets":{"wire":["X1.out","Tag.p"]},"layout":{},
        "simulation":{"timeStep_s":0.001,"stopTime_s":0.002}
    });
    let wave = run(&document(&source));
    assert_eq!(wave.channels()[1].name, "S_out");
    assert_eq!(wave.rows().last().unwrap(), [0.002, 2.0]);

    source["parts"]["G"] = json!({"type":"gain","parameters":{"gain":1}});
    source["nets"]["wire"] = json!(["X1.out", "G.in"]);
    let error = solver::simulate(&document(&source), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X1.in"));

    // The input and the consumer are on separate drawn nets on both sheets.
    let pass = &mut source["subcircuits"]["Pass"];
    pass["parts"]["A"] = json!({"type":"label","parameters":{"text":"inner"}});
    pass["parts"]["B"] = pass["parts"]["A"].clone();
    pass["nets"] = json!({"left":["in.p","A.p"],"right":["B.p","out.p"]});
    source["parts"]["Twin"] = source["parts"]["Tag"].clone();
    source["nets"] = json!({"wire":["X1.out","Tag.p"],"consumer":["Twin.p","G.in"]});
    let error = solver::simulate(&document(&source), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X1.in"));

    // Keep the originating port when the floating signal crosses another
    // definition's output before reaching the paired labels.
    source["subcircuits"]["Relay"] = json!({
        "parts":{
            "Inner":{"type":"subcircuit","definition":"Pass","parameters":{}},
            "out":{"type":"outputPort","parameters":{"side":"right"}}
        },
        "nets":{"relay":["Inner.out","out.p"]},"layout":{}
    });
    source["parts"]["X1"]["definition"] = json!("Relay");
    let error = solver::simulate(&document(&source), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X1/Inner.in"));
}

#[test]
fn rename_variable_follows_definition_keys_but_keeps_outer_expressions() {
    let mut source = fixture("nested.litzsim");
    source["variables"]["k"] = json!(4);
    source["subcircuits"]["Drive"]["variables"]["k"] = json!(2);
    source["subcircuits"]["Drive"]["parts"]["S1"]["parameters"]["k"] = json!(" k ");
    source["parts"]["X2"] =
        json!({"type":"subcircuit","definition":"Stage","parameters":{"k":"k + k_total"}});
    let before = document(&source);
    let after = edit(
        &before,
        Some("Stage"),
        json!([
            {"op":"renameVariable","name":"k","newName":"mid"},
            {"op":"renameVariable","name":"mid","newName":"factor"}
        ]),
    )
    .unwrap();
    let stored = json!(&after);
    assert_eq!(
        stored["parts"]["X2"]["parameters"],
        json!({"factor":"k + k_total"})
    );
    let drive = &stored["subcircuits"]["Drive"]["parts"];
    assert_eq!(drive["S1"]["parameters"], json!({"factor":" k "}));
    assert_eq!(drive["S2"]["parameters"], json!({"factor":"kb"}));
    assert_eq!(
        stored["subcircuits"]["Stage"]["parts"]["G1"]["parameters"]["gain"],
        "factor"
    );
    let outer = edit(
        &after,
        None,
        json!([{"op":"renameVariable","name":"k","newName":"factor"}]),
    )
    .unwrap();
    assert_eq!(
        json!(&outer)["parts"]["X2"]["parameters"],
        json!({"factor":"factor + k_total"})
    );
    assert_eq!(json!(&outer)["subcircuits"], stored["subcircuits"]);
    assert_eq!(
        json!(before.instance_info())["X1/S1"]["variables"]["k"],
        json!(outer.instance_info())["X1/S1"]["variables"]["factor"]
    );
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

    let mut source = fixture("nested.litzsim");
    source["subcircuits"]["Stage"]["variables"]["unused"] = json!(2);
    source["subcircuits"]["Drive"]["parts"]["S1"]["parameters"]["unused"] = json!(3);
    let error = edit(
        &document(&source),
        Some("Stage"),
        json!([
            {"op":"removeVariable","name":"unused"}
        ]),
    )
    .unwrap_err();
    assert_eq!(
        error.uses,
        ["/subcircuits/Drive/parts/S1/parameters/unused"]
    );
    assert!(error.message.contains("null"), "{error:?}");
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

#[test]
fn disabled_blocks_keep_inactive_transfer_overrides_until_reenabled() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/v22/rc.litzsim")).unwrap();
    let rc = run(&document(&source));
    source["subcircuits"] = json!({
        "Filter":{"variables":{"tau":0.0001},"nets":{},"layout":{},"parts":{
            "G1":{"type":"transferFunction","parameters":{"expression":"1/(tau*s+1)"}}
        }},
        "Outer":{"variables":{"tau":0.0001},"nets":{},"layout":{},"parts":{
            "S1":{"type":"subcircuit","definition":"Filter","parameters":{"tau":"tau"}}
        }}
    });
    source["parts"]["X1"] = json!({
        "type":"subcircuit","definition":"Outer","state":"disabled","parameters":{"tau":0}
    });
    source["layout"]["X1"] = json!({"x":35,"y":5});
    let saved = document(&source).to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert!(run(&reopened).rows().eq(rc.rows()));
    let enable = json!([{"op":"setState","id":"X1","state":null}]);
    let error = edit(&reopened, None, enable).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X1/S1/G1"));
    assert_eq!(error.reason, Some("domain"));
    assert_eq!(
        error.path.as_deref(),
        Some("/subcircuits/Filter/parts/G1/parameters/expression")
    );
    assert_eq!(reopened.to_bytes(), saved);

    source["parts"]["X1"]
        .as_object_mut()
        .unwrap()
        .remove("state");
    source["subcircuits"]["Outer"]["parts"]["S1"]["state"] = json!("disabled");
    assert!(run(&document(&source)).rows().eq(rc.rows()));
    source["subcircuits"]["Filter"]["variables"]["tau"] = json!(0);
    assert_eq!(rejected(&source).path, error.path);
}

#[test]
fn transfer_variables_follow_each_nested_instance_without_becoming_overrides() {
    let mut source = fixture("nested.litzsim");
    source["variables"]["Gc"] = json!(42);
    let stage = &mut source["subcircuits"]["Stage"];
    stage["variables"]["Gc"] = json!("tf([k],[2,0])");
    stage["parts"]["G1"]["type"] = json!("transferFunction");
    stage["parts"]["G1"]["parameters"] = json!({"expression":"Gc","initialState":[0]});
    let original = document(&source);
    let instances = json!(original.instance_info());
    let flat = original.flat_json().unwrap();
    for (id, gain) in [("X1/S1", 1.0), ("X1/S2", 2.0)] {
        let instance = &instances[id];
        assert!(instance["variables"].get("Gc").is_none());
        assert_eq!(
            instance["transferVariables"]["Gc"]["numerator"],
            json!([gain])
        );
        assert_eq!(
            instance["transferVariables"]["Gc"]["denominator"],
            json!([1.0, 0.0])
        );
        let params = &flat["parts"][format!("{id}/G1")]["parameters"];
        assert_eq!(params["numerator"], json!([2.0 * gain]));
        assert_eq!(params["denominator"], json!([2.0, 0.0]));
    }
    assert_eq!(
        json!(original.subcircuit_info())["Stage"]["variables"]["Gc"]["kind"],
        "transfer"
    );
    run(&original);
    // The default and S1 are first-order, only S2 becomes second-order.
    let op = serde_json::from_value(
        json!({"op":"setVariable","name":"Gc","value":"1/(s+1)^max(1,k-2)"}),
    )
    .unwrap();
    let error = apply_in(&original, &original.revision(), &[op], Some("Stage")).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X1/S2/G1"));
    assert_eq!(error.operation, Some(1));
    assert_eq!(
        error.path.as_deref(),
        Some("/subcircuits/Stage/parts/G1/parameters/initialState")
    );
    // Only the first edit changes the order in S2. The second feeds S1.
    source["subcircuits"]["Stage"]["variables"]["Gc"] = json!("1/(s+1)^max(1,k-3)");
    let error = edit(
        &document(&source),
        None,
        json!([
            {"op":"setParameter","id":"X1","key":"kb","value":5},
            {"op":"setParameter","id":"X1","key":"ka","value":3}
        ]),
    )
    .unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X1/S2/G1"));
    assert_eq!(error.operation, Some(1));
    source["subcircuits"]["Drive"]["parts"]["S1"]["parameters"]["Gc"] = json!(3);
    assert_eq!(
        rejected(&source).path.as_deref(),
        Some("/subcircuits/Drive/parts/S1/parameters/Gc")
    );
}

/// `Drive` uses `Stage` twice. `kb` of X1 reaches only S2.
fn nested_stage(variables: Value, part: Value) -> Value {
    let mut source = fixture("nested.litzsim");
    source["variables"]["k_total"] = json!(1);
    source["parts"]["X1"]["parameters"] = json!({"kb":"k_total"});
    source["subcircuits"]["Drive"]["variables"] = json!({"ka":1,"kb":1});
    source["subcircuits"]["Stage"]["variables"] = variables;
    source["subcircuits"]["Stage"]["parts"]["G1"] = part;
    source
}

#[test]
fn edits_reject_block_values_that_a_run_would_refuse() {
    let clock = |frequency: &str, phase: &str| json!({"soc":{"mode":"fixed","frequency_Hz":frequency,"phase_deg":phase}});
    let transfer = json!({"expression":"1/((k*100u*s+1)*(1m*s+1))","initialState":[0,0]});
    for (kind, parameters, key, value) in [
        ("transferFunction", transfer, "initialState", 0.0),
        (
            "transferFunction",
            json!({"numerator":[1],"denominator":["k",1]}),
            "denominator",
            0.0,
        ),
        ("gain", json!({"gain":"1/k"}), "gain", 0.0),
        ("limiter", json!({"min":"k","max":5}), "min", 9.0),
        (
            "resistor",
            json!({"resistance_ohm":"k"}),
            "resistance_ohm",
            -1.0,
        ),
        ("sampler", clock("1/k", "0"), "soc/frequency_Hz", 0.0),
        ("sampler", clock("1", "k"), "soc/phase_deg", 360.0),
    ] {
        for state in [None, Some("bypassed"), Some("disabled")] {
            let mut part = json!({"type":kind,"parameters":parameters});
            if let Some(state) = state {
                part["state"] = json!(state);
            }
            let mut source = nested_stage(json!({"k":1}), part);
            // The input drives the output directly, so every state leaves a runnable circuit.
            let stage = &mut source["subcircuits"]["Stage"];
            stage["nets"] = json!({"a":["in.p","out.p"]});
            if kind == "resistor" {
                stage["parts"]["GND"] = json!({"type":"ground","parameters":{}});
                stage["nets"]["b"] = json!(["G1.p", "G1.n", "GND.ref"]);
            } else {
                stage["nets"]["a"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("G1.in"));
            }
            let original = document(&source);
            original.flatten().unwrap();
            let error = edit(
                &original,
                None,
                json!([
                    {"op":"setVariable","name":"k_total","value":value},
                    {"op":"setParameter","id":"X1","key":"ka","value":1}
                ]),
            )
            .unwrap_err();
            let case = format!("{kind} {state:?} {error:?}");
            assert_eq!(error.operation, Some(1), "{case}");
            assert_eq!(error.target_id.as_deref(), Some("X1/S2/G1"), "{case}");
            let path = format!("/subcircuits/Stage/parts/G1/parameters/{key}");
            assert_eq!(error.path.as_deref(), Some(path.as_str()), "{case}");
            // A file written with the same value reports the same place.
            source["variables"]["k_total"] = json!(value);
            assert_eq!(rejected(&source).path, error.path, "{case}");
        }
    }
}

#[test]
fn block_variable_errors_name_the_operation() {
    let transfer = json!({"type":"transferFunction","parameters":{"expression":"g/(s+1)"}});
    for formula in ["tf([1],[k,1])", "1/k"] {
        let mut source = nested_stage(json!({"k":1,"g":formula}), transfer.clone());
        source["parts"]["X9"] = json!({"type":"subcircuit","definition":"Stage","parameters":{}});
        for (scope, target, batch) in [
            (
                None,
                "X9",
                json!([{"op":"setParameter","id":"X9","key":"k","value":0},
                       {"op":"setParameter","id":"X1","key":"ka","value":2}]),
            ),
            (
                None,
                "X1/S2",
                json!([{"op":"setVariable","name":"k_total","value":0},
                       {"op":"setParameter","id":"X1","key":"ka","value":2}]),
            ),
            (
                Some("Drive"),
                "S1",
                json!([{"op":"setVariable","name":"ka","value":0},
                       {"op":"setVariable","name":"kb","value":2}]),
            ),
        ] {
            let error = edit(&document(&source), scope, batch).unwrap_err();
            let case = format!("{formula} {target} {error:?}");
            assert_eq!(error.operation, Some(1), "{case}");
            assert_eq!(error.code, "operationFailed", "{case}");
            assert_eq!(error.target_id.as_deref(), Some(target), "{case}");
            assert_eq!(
                error.path.as_deref(),
                Some("/subcircuits/Stage/variables/g"),
                "{case}"
            );
        }
    }
}

#[test]
fn pwm_bound_edits_name_the_operation_even_across_imports() {
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/pfc-cllc-system.litzsim")).unwrap();
    let cllc = &mut source["subcircuits"]["CLLC"];
    cllc["variables"]["delay"] = json!(2e-7);
    cllc["parts"]["PWM"]["parameters"]["deadTime_s"] = json!("delay");
    let doc = document(&source);
    let import = json!({"op":"importSubcircuit","replace":true,
        "bundle":{"PfcControl":source["subcircuits"]["PfcControl"]},
        "source":{"file":"source.litzsim","definition":"PfcControl"}});
    let set =
        |key: &str, value: f64| json!({"op":"setParameter","id":"X2","key":key,"value":value});
    let change = set("fmax", 1e30);
    let frequency = set("fmax", 1e6);
    let delay = set("delay", 6e-7);
    for single in [&frequency, &delay] {
        edit(&doc, None, json!([single])).unwrap();
    }
    for (batch, index, code) in [
        (json!([change]), 1, "invalidCircuit"),
        (json!([import, change]), 2, "operationFailed"),
        (json!([change, import]), 1, "operationFailed"),
        (
            json!([import, change, set("fmin", 100000.0)]),
            2,
            "operationFailed",
        ),
        (json!([delay, frequency]), 2, "operationFailed"),
        (json!([frequency, delay]), 2, "operationFailed"),
        (
            json!([set("delay", -1e-7), frequency]),
            1,
            "operationFailed",
        ),
    ] {
        let error = edit(&doc, None, batch).unwrap_err();
        assert_eq!(error.operation, Some(index), "{error:?}");
        assert_eq!(error.code, code);
        assert_eq!(error.target_id.as_deref(), Some("X2/PWM"));
        assert_eq!(error.reason, Some("domain"));
        assert_eq!(
            error.path.as_deref(),
            Some("/subcircuits/CLLC/parts/PWM/parameters/deadTime_s")
        );
        assert_eq!(
            error.message,
            "Dead time must be nonnegative and shorter than half the shortest period"
        );
    }

    // Keep the PI limits valid so only the PWM rejects the new minimum.
    source["subcircuits"]["CLLC"]["parts"]["PI"]["parameters"]["min"] = json!(90000);
    let batch = json!([import, set("fmin", 160000.0)]);
    let error = edit(&document(&source), None, batch).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("X2/PWM"));
    assert_eq!(error.operation, Some(2), "{error:?}");
}

#[test]
fn block_changes_that_expose_bad_values_name_the_operation() {
    let gain = json!({"type":"gain","parameters":{"gain":"1/k"}});
    let mut source = nested_stage(json!({"k":1}), gain);
    let runnable = document(&source);
    let mut stage = source["subcircuits"]["Stage"].clone();
    stage["variables"]["k"] = json!(2);
    stage["parts"]["G1"]["parameters"]["gain"] = json!("1/(k-1)");
    let error = edit(
        &runnable,
        None,
        json!([
            {"op":"importSubcircuit","replace":true,"bundle":{"Stage":stage},
             "source":{"file":"stage.litzsim","definition":"Stage"}},
            {"op":"setParameter","id":"R1","key":"resistance_ohm","value":2}
        ]),
    )
    .unwrap_err();
    assert_eq!(error.operation, Some(1), "{error:?}");
    assert_eq!(error.target_id.as_deref(), Some("X1/S1/G1"));

    source["subcircuits"]["Drive"]["parts"]["S2"]["state"] = json!("disabled");
    source["variables"]["k_total"] = json!(0);
    let enable = |id| {
        json!([
            {"op":"setState","id":id,"state":null},
            {"op":"setParameter","id":"Rs","key":"resistance_ohm","value":2}
        ])
    };
    let error = edit(&document(&source), Some("Drive"), enable("S2")).unwrap_err();
    assert_eq!(error.operation, Some(1), "{error:?}");
    assert_eq!(error.target_id.as_deref(), Some("X1/S2/G1"));

    let drive = &mut source["subcircuits"]["Drive"]["parts"];
    drive["S2"].as_object_mut().unwrap().remove("state");
    source["parts"]["X1"]["state"] = json!("disabled");
    let mut batch = enable("X1");
    batch[1]["id"] = json!("R1");
    let error = edit(&document(&source), None, batch).unwrap_err();
    assert_eq!(error.operation, Some(1), "{error:?}");
    assert_eq!(error.target_id.as_deref(), Some("X1/S2/G1"));

    let fragment = copy(&runnable, &["X1".into()]).unwrap();
    let batch = json!([
        {"op":"paste","fragment":fragment},
        {"op":"setParameter","id":"R1","key":"resistance_ohm","value":2}
    ]);
    let error = edit(&document(&source), None, batch).unwrap_err();
    assert_eq!(error.operation, Some(1), "{error:?}");
    assert_eq!(error.target_id.as_deref(), Some("X2/S2/G1"));
}
