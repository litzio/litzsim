use litzsim_core::{circuit::Document, solver::simulate_with_limits, waves::Waveform};
use serde_json::{Value, json};

fn example(battery: f64) -> Value {
    let mut doc: Value = serde_json::from_str(include_str!(
        "../../../../examples/obc-single-stage.litzsim"
    ))
    .unwrap();
    doc["variables"]["Vbat"] = json!(battery);
    doc
}

fn run(doc: Value) -> Waveform {
    let circuit = Document::from_bytes(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut limits = None;
    let (wave, ..) = simulate_with_limits(&circuit, &[], None, &mut limits, |_| false).unwrap();
    // A cycle average can hide repeated clipping at the line zero crossings.
    let report = limits.unwrap();
    assert!(report.blocks.is_empty(), "{report:?}");
    wave
}

fn constant(value: f64) -> Value {
    json!({"type":"constant","parameters":{"value":value}})
}

// Keep the example's bridge, gate labels and subcircuit boundaries. Replace
// the two filters and the current loop with ideal DC sources and fixed commands.
fn dc(input: f64, battery: f64, phases: Option<[f64; 3]>, expected: f64) {
    let mut doc = example(battery);
    doc["simulation"] = json!({"timeStep_s":2e-8,"stopTime_s":0.001});
    doc["variables"]["Ron"] = json!(0.001);
    doc["layout"] = json!({});
    doc.as_object_mut().unwrap().remove("routes");
    let parts = &mut doc["parts"];
    parts.as_object_mut().unwrap().retain(|id, _| {
        id.starts_with("Tag_")
            || matches!(
                id.as_str(),
                "SaP"
                    | "SaN"
                    | "SbP"
                    | "SbN"
                    | "QcH"
                    | "QcL"
                    | "QdH"
                    | "QdL"
                    | "XswA"
                    | "XswB"
                    | "Ls"
                    | "T1"
                    | "F"
                    | "PSPWM"
                    | "GNDa"
                    | "GNDb"
                    | "Xmod"
            )
    });
    for (id, v) in [("Vin", input), ("Bat", battery)] {
        parts[id] = json!({"type":"dc","parameters":{"voltage_V":v},"record":{"current":true}});
    }
    parts["Select"] = constant(if input > 0.0 { 1.0 } else { 0.0 });
    let nets = &mut doc["nets"];
    nets.as_object_mut().unwrap().retain(|id, _| {
        id.starts_with("gate")
            || id.starts_with("drive")
            || id.starts_with("sw")
            || matches!(id.as_str(), "primary" | "freq")
    });
    for (id, pins) in [
        ("line", "Vin.p SaP.p SbP.p"),
        ("ret", "Vin.n GNDa.ref SaN.n SbN.n"),
        ("bus", "Bat.p QcH.d QdH.d"),
        ("neg", "Bat.n GNDb.ref QcL.s QdL.s"),
        ("a", "SaP.n SaN.p Ls.p"),
        ("b", "SbP.n SbN.p T1.n1"),
        ("c", "QcH.s QcL.d T1.p2"),
        ("d", "QdH.s QdL.d T1.n2"),
        ("pol", "Select.out XswA.sel XswB.sel"),
    ] {
        nets[id] = json!(pins.split_whitespace().collect::<Vec<_>>());
    }
    if phases.is_some() {
        doc["parts"].as_object_mut().unwrap().remove("Xmod");
        doc["subcircuits"]
            .as_object_mut()
            .unwrap()
            .remove("Modulation");
    } else {
        doc["parts"]["Measured"] = constant(input);
        doc["parts"]["Zero"] = constant(0.0);
        doc["nets"]["vac"] = json!(["Measured.out", "Xmod.vac"]);
        doc["nets"]["delta"] = json!(["Zero.out", "Xmod.dphi"]);
    }
    for (i, pin) in ["phase", "phase3", "phase4"].iter().enumerate() {
        let driver = if let Some(values) = phases {
            let id = format!("P{}", i + 2);
            doc["parts"][&id] = constant(values[i]);
            format!("{id}.out")
        } else {
            format!("Xmod.{pin}")
        };
        doc["nets"][pin] = json!([driver, format!("PSPWM.{pin}")]);
    }
    let wave = run(doc);
    // Last 30 periods. Source current is positive into the positive terminal.
    let m = wave
        .measure(&["Vin_A".into(), "Bat_A".into()], 0.00075, 0.001)
        .unwrap();
    close(-m.channels[0].average.unwrap(), expected, 0.005);
    assert!(m.channels[1].average.unwrap() > 0.0);
}

fn close(actual: f64, target: f64, tolerance: f64) {
    assert!(
        (actual / target - 1.0).abs() <= tolerance,
        "{actual} vs {target} ±{tolerance}"
    );
}

#[test]
fn fixed_angles_and_reversed_line() {
    let a = Some([128.343, -64.744, 97.403]);
    dc(250., 400., a, 22.06);
    dc(-250., 400., a, -22.06);
    dc(325.27, 370., Some([161.001, -40.107, 138.083]), 16.79);
}

#[test]
fn both_modulation_regions() {
    dc(200., 400., None, 13.91);
    for v in [400., 370., 470.] {
        dc(325.27, v, None, 22.63);
    }
    dc(-200., 400., None, -13.91);
}

#[test]
fn second_line_cycle() {
    check_line_cycles(example, &[false, true]);
}

#[test]
fn primitive_second_line_cycle() {
    check_line_cycles(
        |battery| {
            let mut doc: Value = serde_json::from_str(include_str!(
                "../../../../examples/obc-single-stage-primitive.litzsim"
            ))
            .unwrap();
            doc["variables"]["Vbat"] = json!(battery);
            doc
        },
        &[true],
    );
}

fn check_line_cycles(circuit: fn(f64) -> Value, modes: &[bool]) {
    for &closed in modes {
        for (battery, link, charge) in [(400., 18.3, 9.11), (370., 18.5, 9.84), (470., 18.6, 7.76)]
        {
            let mut doc = circuit(battery);
            if !closed {
                doc["parts"]["PI"] = constant(0.);
                doc["nets"].as_object_mut().unwrap().remove("signed");
            }
            let wave = run(doc);
            let names = ["Vac_V", "CSg_out", "Ls_A", "Lo_A"].map(String::from);
            let m = wave.measure(&names, 0.02, 0.04).unwrap();
            let [v, i, l, b] = m.channels.as_slice() else {
                panic!("missing channels")
            };
            let column = |name: &str| {
                wave.channels()
                    .iter()
                    .position(|ch| ch.name == name)
                    .unwrap()
            };
            let (vi, ii) = (column("Vac_V"), column("CSg_out"));
            let mut prev = (0.02, 0.);
            let mut energy = 0.;
            for row in wave.rows() {
                let power = row[vi] * row[ii];
                energy += (row[0] - prev.0).max(0.) * (power + prev.1) * 0.5;
                prev = (row[0].max(0.02), power);
            }
            let amps = i.rms.unwrap();
            let pf = energy / 0.02 / v.rms.unwrap() / amps;
            if closed {
                close(amps, 16., 0.01);
                close(i.maximum.unwrap().max(-i.minimum.unwrap()), 22.63, 0.02);
                assert!(pf >= 0.995, "{pf}");
            } else {
                close(amps, 16.06, 0.02);
                assert!(pf >= 0.99, "{pf}");
            }
            close(l.rms.unwrap(), link, 0.03);
            close(b.average.unwrap(), charge, 0.02);
        }
    }
}
