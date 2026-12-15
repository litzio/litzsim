use litzsim_core::circuit::{Document, Operation, apply};
use litzsim_core::solver::{
    AcInjection, injection_reference_hz, simulate, simulate_with_injections,
};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};
use std::f64::consts::TAU;

const BUCK: &str = include_str!("../../../examples/buck-voltage-loop.litzsim");
const DIGITAL: &str = include_str!("../../../examples/digital-pwm-buck.litzsim");
const AC: AcInjection<'static> = AcInjection {
    block_id: "AC1",
    frequency_hz: 100.0,
    peak: 0.05,
    start_s: 0.0001,
};

fn split(source: &str, net: &str) -> Value {
    let mut doc: Value = serde_json::from_str(source).unwrap();
    doc.as_object_mut().unwrap().remove("routes");
    let sink = doc["nets"][net][1].take();
    doc["nets"][net][1] = json!("AC1.in");
    doc["nets"]["added"] = json!(["AC1.out", sink]);
    doc["parts"]["AC1"] = json!({"type":"acInjection","parameters":{}});
    doc["layout"]["AC1"] = json!({"x":60,"y":60});
    doc
}

fn read(doc: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(doc).unwrap()).unwrap()
}

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels().iter().position(|c| c.name == name).unwrap()
}

#[test]
fn add_save_and_reopen_preserves_only_the_location() {
    let (original, version) =
        Document::from_bytes_with_version(include_bytes!("../../../tests/fixtures/v21/rc.litzsim"))
            .unwrap();
    assert_eq!(version, Some(21));
    let added = apply(
        &original,
        &original.revision(),
        &[Operation::Add {
            definition: None,
            kind: "acInjection".into(),
            grid: Some([20, 20]),
        }],
    )
    .unwrap()
    .document;
    let bytes = added.to_bytes();
    let stored: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(stored["version"], 22);
    assert_eq!(
        stored["parts"]["AC1"],
        json!({"type":"acInjection","parameters":{}})
    );
    assert_eq!(stored["layout"]["AC1"], json!({"x":20,"y":20}));
    assert_eq!(read(&stored).to_bytes(), bytes);
}

#[test]
fn no_injection_preserves_the_sample_and_gate_sequences() {
    for (source, hz) in [(BUCK, 10000.), (DIGITAL, 250000.)] {
        let mut original: Value = serde_json::from_str(source).unwrap();
        let mut inserted = split(source, "voltage_sense");
        for doc in [&mut original, &mut inserted] {
            doc["simulation"]["stopTime_s"] = json!(0.0003);
        }
        let doc = read(&inserted);
        assert_eq!(injection_reference_hz(&doc, "AC1").unwrap(), hz);
        let before = simulate(&read(&original), || false).unwrap();
        let after = simulate(&doc, || false).unwrap();
        assert!(before.rows().eq(after.rows()));
        assert!(after.channels().iter().all(|c| !c.name.starts_with("AC1_")));
    }
}

#[test]
fn tone_at_each_boundary_and_at_the_sample_instant() {
    for source in [BUCK, DIGITAL] {
        let mut inserted = split(source, "voltage_sense");
        inserted["simulation"]["stopTime_s"] = json!(0.0004);
        for id in ["VS", "ZOH_V"] {
            inserted["parts"][id]["record"] = json!({"output":true});
        }
        let doc = read(&inserted);
        let (wave, _, _) = simulate_with_injections(&doc, &[AC], |_| false).unwrap();
        let [input, output, sensor, sampler] =
            ["AC1_in", "AC1_out", "VS_out", "ZOH_V_out"].map(|name| column(&wave, name));
        let mut captured = false;
        for row in wave.rows() {
            let expected = AC.peak * (TAU * AC.frequency_hz * (row[0] - AC.start_s).max(0.)).sin();
            assert_eq!(row[input], row[sensor]);
            assert!((row[output] - row[input] - expected).abs() < 1e-13);
            if (row[0] - 0.0002).abs() < 1e-15 {
                captured = row[sampler] == row[output];
            }
        }
        assert!(captured);
        assert_eq!(read(&inserted).revision(), doc.revision());
    }
}

#[test]
fn rejects_multiple_injections_power_connections_and_unsupported_clocks() {
    let mut buck = split(BUCK, "voltage_sense");
    let reject = |doc: &Value, requests: &[AcInjection], code| {
        let err = simulate_with_injections(&read(doc), requests, |_| false).unwrap_err();
        assert_eq!(err.code, code);
        assert_eq!(err.target_id.as_deref(), Some("AC1"));
    };
    reject(&buck, &[AC, AC], "invalidInjection");
    for frequency_hz in [0., 5000., 5001.] {
        reject(
            &buck,
            &[AcInjection { frequency_hz, ..AC }],
            "frequencyOutOfRange",
        );
    }
    buck["parts"]["ZOH_V"]["parameters"]["soc"]["frequency_Hz"] = json!(5000);
    assert_eq!(injection_reference_hz(&read(&buck), "AC1").unwrap(), 5000.);
    buck["parts"]["ZOH_V"]["parameters"]["soc"]["frequency_Hz"] = json!(7000);
    reject(&buck, &[AC], "unsupportedClock");
    reject(&split(DIGITAL, "duty"), &[AC], "unsupportedClock");
    buck["nets"]["voltage_sense"][0] = json!("V1.p");
    buck["nets"]["input"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "V1.p");
    let err = Document::from_bytes(&serde_json::to_vec(&buck).unwrap()).unwrap_err();
    assert_eq!(err.code, "invalidInjection");
    assert_eq!(err.target_id.as_deref(), Some("AC1"));
}

#[test]
fn comparator_carrier_and_variable_pwm_lower_limit() {
    let plant = split(
        include_str!("../../../examples/buck-analog-open-loop.litzsim"),
        "command",
    );
    assert_eq!(
        injection_reference_hz(&read(&plant), "AC1").unwrap(),
        100000.
    );
    let clllc = split(
        include_str!("../../../examples/clllc-current-loop.litzsim"),
        "freq",
    );
    assert_eq!(
        injection_reference_hz(&read(&clllc), "AC1").unwrap(),
        90000.
    );
}

#[test]
fn selects_one_instance_and_preserves_voltage_source_polarity() {
    let mut doc: Value = serde_json::from_str(include_str!("subcircuits/nested.litzsim")).unwrap();
    doc["subcircuits"]["Stage"]["parts"]["G1"] =
        json!({"type":"acInjection","parameters":{},"record":{"output":true}});
    doc["subcircuits"]["Drive"]["parts"]["V1"]["record"] = json!({"voltage":true});
    let id = "X1/S2/G1";
    assert_eq!(
        injection_reference_hz(&read(&doc), id).unwrap_err().code,
        "unsupportedClock"
    );
    doc["parts"]["STEP1"]["parameters"]["sampleClock"] =
        json!({"mode":"fixed","frequency_Hz":10000,"phase_deg":0});
    let doc = read(&doc);
    let ordinary = simulate(&doc, || false).unwrap();
    assert!(!ordinary.channels().iter().any(|c| c.name.ends_with("_in")));
    let (wave, _, _) =
        simulate_with_injections(&doc, &[AcInjection { block_id: id, ..AC }], |_| false).unwrap();
    let [first, input, output, voltage] =
        ["X1/S1/G1_out", "X1/S2/G1_in", "X1/S2/G1_out", "X1/V1_V"].map(|name| column(&wave, name));
    let row = wave.rows().last().unwrap();
    assert_eq!(row[first], 1.);
    assert_eq!(row[input], row[first]);
    assert!(row[output] > 1.);
    assert!((row[voltage] - row[output]).abs() < 1e-12);

    // One shared definition enables both G1 outputs. The sweep must keep
    // only the selected instance and the explicitly recorded voltage.
    let selected = [format!("{id}_out"), "X1/V1_V".into()];
    let (copy, _) = litzsim_core::circuit::ac_sweep::recording(&doc, id, &selected).unwrap();
    let (filtered, _, _) = litzsim_core::waves::record_only(&selected, || {
        simulate_with_injections(&copy, &[AcInjection { block_id: id, ..AC }], |_| false)
    })
    .unwrap();
    assert_eq!(filtered.channels().len(), 3);
    for name in &selected {
        let (a, b) = (column(&wave, name), column(&filtered, name));
        assert!(wave.rows().map(|r| r[a]).eq(filtered.rows().map(|r| r[b])));
    }
}

#[test]
fn ac_sweep_crossings_use_continuous_phase_and_only_adjacent_completed_points() {
    use litzsim_core::circuit::ac_sweep::{Point, response};
    let point = |hz, gain_db, phase_deg| {
        Some(Point {
            hz,
            gain_db,
            phase_deg,
            warned: hz == 100.,
        })
    };
    let points = [
        point(10., 3., -160.),
        point(100., -1., 160.),
        point(1000., 1., -160.),
        None,
        point(2000., -1., 158.),
        point(3000., 0., 170.),
        point(4000., 0., 175.),
    ];
    let result = response(points, true);
    assert_eq!(
        result.phases,
        [
            Some(-160.),
            Some(-200.),
            Some(-160.),
            None,
            Some(158.),
            Some(170.),
            Some(175.)
        ]
    );
    assert_eq!(result.gain_crossings.len(), 3);
    assert_eq!(result.gain_crossings[2].hz, 3000.);
    assert_eq!(result.phase_crossings.len(), 2);
    let hit = &result.gain_crossings[0];
    assert_eq!(hit.bracket, [10., 100.]);
    assert_eq!(hit.warned, [false, true]);
    assert_eq!(result.phase_crossings[1].warned, [true, false]);
    assert!((result.summary.gain_crossover.unwrap() - 10_f64.powf(1.75)).abs() < 1e-10);
    assert!((result.summary.phase_crossover.unwrap() - 1000_f64.sqrt()).abs() < 1e-10);
    assert_eq!(result.summary.phase_margin, Some(-10.));
    assert_eq!(result.summary.gain_margin, Some(-1.));
    let transfer = response(points, false);
    assert_eq!(transfer.gain_crossings.len(), 3);
    assert!(transfer.phase_crossings.is_empty());
    assert!(transfer.summary.phase_margin.is_none() && transfer.summary.gain_margin.is_none());
}
