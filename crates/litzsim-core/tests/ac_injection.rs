use litzsim_core::circuit::ac_sweep::{
    Point, response,
    tuning::{Compensator, candidates, predict},
};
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
    assert_eq!(stored["version"], 23);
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

fn sample(hz: f64, gain_db: f64, phase_deg: f64) -> Option<Point> {
    Some(Point {
        hz,
        gain_db,
        phase_deg,
        warned: false,
    })
}

#[test]
fn tuning_sampled_buck_predicts_all_three_crossings_from_original_rows() {
    // Six rows bracketing the crossings from tuning.py's 28-point sample sweep.
    // Independent complex calculation with h/(1-exp(-jωh)), log-f interpolation.
    let rows = [
        sample(99.76311574844398, 0.4008774832094897, -86.38816851382084),
        sample(111.93605692841697, -0.4853746672049608, -86.07888515807345),
        sample(397.1641173621408, -3.7547949597273877, -98.48956255243641),
        sample(445.6254690668727, -2.317909403667775, -115.17091181720266),
        sample(500., -1.9417328264814193, -148.21054886315503),
        sample(561.0092271509818, -5.211228695170725, 177.09733123618798),
    ];
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    let base = read(&source);
    let list = candidates(&base, "INJ").unwrap();
    assert_eq!(list.eligible.len(), 1);
    assert_eq!(list.eligible[0].id, "PI");
    assert_eq!(list.eligible[0].targets.len(), 2);
    source["parts"]["PI"]["parameters"]["kp"] = json!(0.05);
    let result = predict(&base, &read(&source), "INJ", "PI", rows).unwrap();
    let hits = &result.response.gain_crossings;
    assert_eq!(hits.len(), 3);
    for (hit, hz) in hits.iter().zip([108.83460123, 442.79294160, 514.91013188]) {
        assert!((hit.hz - hz).abs() < 1e-7);
    }
    let summary = result.response.summary;
    assert_eq!(summary.gain_crossover, Some(hits[2].hz));
    assert!((summary.phase_margin.unwrap() - 39.45254631).abs() < 1e-7);
    assert_eq!(summary.gain_status, "none");
    assert!((result.points[4].unwrap().gain_db - 0.7612163431).abs() < 1e-9);
}

#[test]
fn tuning_margins_minimize_signed_values_independently() {
    let points = [
        sample(1., -2., -170.),
        sample(4., -1., 170.),
        sample(16., 7., -170.),
        sample(64., -5., 170.),
    ];
    let result = response(points, true);
    assert_eq!(result.phase_crossings.len(), 3);
    assert_eq!(result.summary.gain_margin, Some(-3.));
    assert!((result.summary.phase_crossover.unwrap() - 8.).abs() < 1e-10);
    assert_eq!(result.summary.phase_margin, Some(-7.5));
    assert_eq!(
        result.summary.gain_crossover,
        Some(result.gain_crossings[0].hz)
    );
    assert_eq!(
        response(points, false).summary.gain_crossover,
        Some(result.gain_crossings[0].hz)
    );
}

#[test]
fn tuning_keeps_gaps_warnings_and_zero_denominator_reasons() {
    let mut doc = split(BUCK, "voltage_sense");
    let base = read(&doc);
    let rows = [
        sample(1., 1., -170.),
        None,
        sample(3., -1., 170.),
        Some(Point {
            hz: 4.,
            gain_db: 1.,
            phase_deg: -170.,
            warned: true,
        }),
        sample(5., -1., 170.),
    ];
    let result = predict(&base, &base, "AC1", "PI", rows).unwrap();
    assert!(result.points[3].unwrap().warned);
    assert_eq!(result.points[1].unwrap_err(), "missingMeasurement");
    assert!(
        result.response.gain_crossings.is_empty() && result.response.phase_crossings.is_empty()
    );
    assert_eq!(result.response.summary.phase_status, "none");
    doc["parts"]["PI"]["parameters"]["kp"] = json!(0.);
    doc["parts"]["PI"]["parameters"]["ki"] = json!(0.);
    let zero = read(&doc);
    let result = predict(
        &zero,
        &base,
        "AC1",
        "PI",
        [rows[0], sample(f64::INFINITY, 0., 0.)],
    )
    .unwrap();
    assert_eq!(result.points[0].unwrap_err(), "noReference");
    assert_eq!(result.points[1].unwrap_err(), "nonFinite");
    assert!(
        predict(&base, &zero, "AC1", "PI", [rows[0]])
            .unwrap()
            .points[0]
            .is_err()
    );
}

#[test]
fn tuning_uses_compiled_fixed_pwm_and_isr_periods() {
    let mut doc = split(BUCK, "voltage_sense");
    for (clock, h) in [
        (
            json!({"mode":"fixed","frequency_Hz":5000,"phase_deg":0}),
            0.0002,
        ),
        (json!({"mode":"pwm","pwm":"PWM","position":0}), 0.0001),
    ] {
        doc["parts"]["PI"]["parameters"]["sampleClock"] = clock;
        let list = candidates(&read(&doc), "AC1").unwrap();
        let z = list.eligible[0].block.at(0.25 / h).unwrap();
        // z = j: 1/(1+j) = (1-j)/2.
        assert!(
            (z.re - 0.025 - 125. * h / 2.).abs() < 1e-12 && (z.im + 125. * h / 2.).abs() < 1e-12
        );
    }
    let digital = read(&split(DIGITAL, "voltage_sense"));
    let list = candidates(&digital, "AC1").unwrap();
    let pi = list.eligible.iter().find(|c| c.id == "PI_V").unwrap();
    let z = pi.block.at(62500.).unwrap();
    assert!((z.re - 0.08016).abs() < 1e-12 && (z.im + 0.00016).abs() < 1e-12);
}

#[test]
fn tuning_series_candidates_resolve_labels_and_reject_both_kinds_of_bypass() {
    let clllc = read(&split(
        include_str!("../../../examples/clllc-current-loop.litzsim"),
        "freq",
    ));
    let list = candidates(&clllc, "AC1").unwrap();
    assert_eq!(
        list.eligible
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["AVG", "PI"]
    );
    let z = list.eligible[0].block.at(10000. / TAU).unwrap();
    assert!((z.re - 0.5).abs() < 1e-12 && (z.im + 0.5).abs() < 1e-12);
    assert!(matches!(
        list.eligible[1].block,
        Compensator::Pi { period_s: None, .. }
    ));
    let dual = include_str!("../../../examples/buck-dual-loop.litzsim");
    let outer = read(&split(dual, "voltage_feedback"));
    let list = candidates(&outer, "AC1").unwrap();
    assert_eq!(list.eligible.len(), 1);
    assert_eq!(list.eligible[0].id, "PI_V");
    assert_eq!(list.excluded["PI_I"], "feedback");
    assert!(predict(&outer, &outer, "AC1", "PI_I", []).is_err());
    let inner = read(&split(dual, "current_feedback"));
    let list = candidates(&inner, "AC1").unwrap();
    assert!(list.eligible.is_empty());
    assert_eq!(list.excluded["PI_I"], "feedback");
    assert_eq!(list.excluded["PI_V"], "bypass");
    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["ADD"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    doc["nets"]["error"] = json!(["ERR.out", "PI.in", "ADD.in1"]);
    doc["nets"]["pi"] = json!(["PI.out", "ADD.in2"]);
    doc["nets"]["duty"] = json!(["ADD.out", "PWM.duty"]);
    doc["parts"]["REF_GAIN"] = json!({"type":"gain","parameters":{"gain":1}});
    doc["nets"]["reference"] = json!(["REF.out", "REF_GAIN.in"]);
    doc["nets"]["command"] = json!(["REF_GAIN.out", "ERR.in1"]);
    let branch = read(&doc);
    let list = candidates(&branch, "AC1").unwrap();
    assert_eq!(list.excluded["REF_GAIN"], "outsideLoop");
    assert!(predict(&branch, &branch, "AC1", "PI", []).is_err());
    assert_eq!(list.excluded["PI"], "bypass");
}

#[test]
fn tuning_traces_rational_variables_coefficients_and_shared_values() {
    let mut doc = split(
        include_str!("../../../examples/buck-s-variables.litzsim"),
        "duty",
    );
    let list = candidates(&read(&doc), "AC1").unwrap();
    let tf = &list.eligible[0];
    assert_eq!(tf.source["expression"], "Gc*Gf");
    let paths: Vec<_> = tf.targets.iter().map(|t| t.path.as_str()).collect();
    assert_eq!(paths, ["/variables/Ki", "/variables/Kp", "/variables/wc"]);
    assert_eq!(tf.targets[2].source, "2*pi*10k");
    assert!((tf.targets[2].value - TAU * 10000.).abs() < 1e-9);
    doc["parts"]["TF1"]["parameters"] = json!({"numerator":[-2,"Ki"],"denominator":[2,4]});
    let list = candidates(&read(&doc), "AC1").unwrap();
    let tf = &list.eligible[0];
    assert!(
        tf.targets
            .iter()
            .any(|t| t.path == "/parts/TF1/parameters/numerator/0" && t.value == -2.)
    );
    let z = tf.block.at(2. / TAU).unwrap();
    // (50 - 4j)/(4 + 4j)
    assert!((z.re - 5.75).abs() < 1e-12 && (z.im + 6.75).abs() < 1e-12);

    let mut doc = split(BUCK, "voltage_sense");
    doc["variables"] = json!({"K":0.025,"R":"400*K"});
    doc["parts"]["PI"]["parameters"]["kp"] = json!("K");
    doc["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("R");
    let base = read(&doc);
    doc["variables"]["K"] = json!(0.05);
    let err = predict(&base, &read(&doc), "AC1", "PI", []).err().unwrap();
    assert_eq!(err.related_ids, ["R1"]);
    doc["variables"]["R"] = json!("200*K");
    assert!(predict(&base, &read(&doc), "AC1", "PI", []).is_ok());
}

#[test]
fn tuning_shared_definition_and_instance_override_are_distinct_edits() {
    let mut doc = split(BUCK, "voltage_sense");
    doc["subcircuits"] = json!({"Stage":{
        "variables":{"K":2,"A":"K/2"},
        "parts":{"i":{"type":"inputPort","parameters":{"side":"left"}},
                 "G":{"type":"gain","parameters":{"gain":"A"}},
                 "o":{"type":"outputPort","parameters":{"side":"right"}}},
        "nets":{"a":["i.p","G.in"],"b":["G.out","o.p"]},"layout":{}
    }});
    for id in ["X", "Y"] {
        doc["parts"][id] = json!({"type":"subcircuit","definition":"Stage","parameters":{}});
    }
    doc["nets"]["duty"] = json!(["PI.out", "X.i"]);
    doc["nets"]["link"] = json!(["X.o", "Y.i"]);
    doc["nets"]["drive"] = json!(["Y.o", "PWM.duty"]);
    let base = read(&doc);
    let list = candidates(&base, "AC1").unwrap();
    assert_eq!(
        list.eligible
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["PI", "X/G", "Y/G"]
    );
    assert!(
        list.eligible[1]
            .targets
            .iter()
            .all(|t| t.definition.as_deref() == Some("Stage"))
    );
    doc["subcircuits"]["Stage"]["variables"]["K"] = json!(4);
    assert_eq!(
        predict(&base, &read(&doc), "AC1", "X/G", [])
            .err()
            .unwrap()
            .related_ids,
        ["Y/G"]
    );
    doc["subcircuits"]["Stage"]["variables"]["K"] = json!(2);
    doc["parts"]["X"]["parameters"]["K"] = json!("2*2");
    let list = candidates(&read(&doc), "AC1").unwrap();
    assert!(
        list.eligible[1]
            .targets
            .iter()
            .any(|t| t.definition.is_none()
                && t.path == "/parts/X/parameters/K"
                && t.source == "2*2"
                && t.value == 4.)
    );
    doc["variables"] = json!({"outer":-4});
    doc["parts"]["X"]["parameters"]["K"] = json!("outer");
    let draft = read(&doc);
    let list = candidates(&draft, "AC1").unwrap();
    let t = list.eligible[1]
        .targets
        .iter()
        .find(|t| t.definition.is_none())
        .unwrap();
    assert_eq!(t.path, "/variables/outer");
    assert_eq!(t.value, -4.);
    let result = predict(&base, &draft, "AC1", "X/G", [sample(100., 0., 30.)]).unwrap();
    let p = result.points[0].unwrap();
    assert!((p.gain_db - 6.020599913).abs() < 1e-8 && (p.phase_deg + 150.).abs() < 1e-10);
}
