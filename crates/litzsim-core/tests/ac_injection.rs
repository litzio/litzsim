use super::document as read;
use litzsim_core::circuit::ac_sweep::{
    Point, response,
    tuning::{Compensator, candidates, predict},
};
use litzsim_core::circuit::{Document, Operation, apply};
use litzsim_core::solver::{
    AcInjection, injection_reference_hz, simulate, simulate_with_injections,
};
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

mod wave;
use wave::column;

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
            clock_inputs: Default::default(),
            kind: "acInjection".into(),
            inputs: None,
            grid: Some([20, 20]),
        }],
    )
    .unwrap()
    .document;
    let bytes = added.to_bytes();
    let stored: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(stored["version"], 36);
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
        let mut at_sample = Vec::new();
        for row in wave.rows() {
            let expected = AC.peak * (TAU * AC.frequency_hz * (row[0] - AC.start_s).max(0.)).sin();
            assert_eq!(row[input], row[sensor]);
            assert!((row[output] - row[input] - expected).abs() < 1e-13);
            if (row[0] - 0.0002).abs() < 1e-15 {
                at_sample.push(row);
            }
        }
        // The sample is the output just before the switch at the same time.
        let [left, right] = at_sample[..] else {
            panic!("two rows at the sample")
        };
        assert_eq!(right[sampler].to_bits(), left[output].to_bits());
        assert_eq!(read(&inserted).revision(), doc.revision());
    }
}

/// The tone belongs to the time of its row, and adds nothing at its start.
#[test]
fn a_tone_adds_to_the_input_that_its_row_shows() {
    let mut inserted = split(BUCK, "voltage_sense");
    inserted["simulation"]["stopTime_s"] = json!(0.0004);
    inserted["parts"]["ZOH_V"]["record"] = json!({"output":true});
    let mut unlocated = inserted.clone();
    // Nothing locates this jump, so the input keeps the values of the former rule.
    unlocated["parts"]["JUMP"] = json!({"type":"mathFunction",
        "parameters":{"inputCount":1,"expression":"x1 + sign(x1 - 0.1)"}});
    unlocated["layout"]["JUMP"] = json!({"x":70,"y":60});
    let nets = &mut unlocated["nets"];
    let source = nets["voltage_sense"][0].take();
    nets["voltage_sense"][0] = json!("JUMP.out");
    nets["sensed"] = json!([source, "JUMP.in1"]);

    let request = AcInjection {
        start_s: 0.0002,
        ..AC
    };
    for (doc, kept) in [(inserted, &[][..]), (unlocated, &["AC1_in", "AC1_out"])] {
        let (wave, _, _) = simulate_with_injections(&read(&doc), &[request], |_| false).unwrap();
        let names = wave.kept_channels().unwrap();
        assert!(kept.iter().all(|name| names.contains(name)), "{names:?}");
        assert_eq!(names.is_empty(), kept.is_empty(), "{names:?}");
        let [input, output, sampler] =
            ["AC1_in", "AC1_out", "ZOH_V_out"].map(|name| column(&wave, name));
        for row in wave.rows() {
            let phase = TAU * request.frequency_hz * (row[0] - request.start_s);
            let tone = if phase > 0. {
                AC.peak * phase.sin()
            } else {
                0.
            };
            assert_eq!(row[output].to_bits(), (row[input] + tone).to_bits());
        }
        let start = wave
            .rows()
            .filter(|row| (row[0] - request.start_s).abs() < 1e-15);
        let [left, right] = start.collect::<Vec<_>>()[..] else {
            panic!("two rows at the sample")
        };
        if kept.is_empty() {
            assert_eq!(right[sampler].to_bits(), left[output].to_bits());
        }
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
    simulate_with_injections(
        &read(&buck),
        &[AcInjection {
            frequency_hz: 5000_f64.next_down(),
            ..AC
        }],
        |_| false,
    )
    .unwrap();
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

fn limits(doc: &Document, id: &str) -> Vec<(String, f64, f64)> {
    litzsim_core::circuit::ac_sweep::recording(doc, id, &Default::default())
        .unwrap()
        .1
        .into_iter()
        .map(|l| (l.channel, l.min, l.max))
        .collect()
}

#[test]
fn recording_preserves_both_pi_and_duty_limits_and_stops_at_shared_inputs() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    assert_eq!(
        limits(&read(&v), "INJ"),
        [("PI_out".into(), 0., 1.), ("PI_out".into(), 0., 1.)]
    );
    let mut unlimited = v.clone();
    unlimited["parts"]["PI"]["parameters"]["max"] = json!("inf");
    assert_eq!(
        limits(&read(&unlimited), "INJ")[0],
        ("PI_out".into(), 0., f64::INFINITY)
    );
    // A wrapped angle is not saturated, but the PWM still has its own limits.
    let mut angle = v.clone();
    angle["parts"]["PI"] =
        json!({"type":"integrator","parameters":{"initialValue":0,"min":-1,"max":1}});
    assert_eq!(
        limits(&read(&angle), "INJ"),
        [("PI_out".into(), -1., 1.), ("PI_out".into(), 0., 1.)]
    );
    angle["parts"]["PI"]["parameters"]["limitMode"] = json!("wrap");
    assert_eq!(limits(&read(&angle), "INJ"), [("PI_out".into(), 0., 1.)]);

    // The other PWM shares the PI output, not the downstream path of INJ.
    v.as_object_mut().unwrap().remove("routes");
    v["parts"]["OTHER"] = json!({"type":"dutyPwm","parameters":{"frequency_Hz":7000}});
    v["nets"]["duty"] = json!(["PI.out", "INJ.in", "OTHER.duty"]);
    v["nets"]["injected"] = json!(["INJ.out", "PWM.duty"]);
    v["nets"]["voltage_sense"] = json!(["VS.out", "ZOH_V.in"]);
    v["nets"].as_object_mut().unwrap().remove("voltage_sense_2");
    let source = read(&v);
    assert_eq!(injection_reference_hz(&source, "INJ").unwrap(), 10000.);
    assert_eq!(
        limits(&source, "INJ"),
        [("PI_out".into(), 0., 1.), ("INJ_out".into(), 0., 1.)]
    );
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
    assert_eq!(limits(&read(&plant), "AC1"), [("AC1_out".into(), 0., 1.)]);
    let mut clllc = split(
        include_str!("../../../examples/clllc-current-loop.litzsim"),
        "freq",
    );
    assert_eq!(
        injection_reference_hz(&read(&clllc), "AC1").unwrap(),
        90000.
    );
    assert_eq!(
        limits(&read(&clllc), "AC1"),
        [
            ("PI_out".into(), 90000., 150000.),
            ("AC1_out".into(), 90000., 150000.)
        ]
    );
    clllc["parts"]["PI"]["parameters"]["sampleClock"] =
        json!({"mode":"fixed","frequency_Hz":90000,"phase_deg":0});
    let error = injection_reference_hz(&read(&clllc), "AC1").unwrap_err();
    assert_eq!(error.code, "unsupportedClock");
    assert!(
        error
            .message
            .contains("independent fixed and variable clocks")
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
    // The same rounded plateau counts once for transfer and loop gain.
    let near = [
        point(10., 1., -90.),
        point(20., -f64::EPSILON, -91.),
        point(30., f64::EPSILON, -92.),
        point(40., -1., -93.),
    ];
    for loop_gain in [false, true] {
        let trace = response(near, loop_gain);
        assert_eq!(trace.gain_crossings.len(), 1);
        assert_eq!(trace.gain_crossings[0].hz, 20.);
    }
    assert_eq!(result.phase_crossings.len(), 2);
    let hit = &result.gain_crossings[0];
    assert_eq!(hit.bracket, [10., 100.]);
    assert_eq!(hit.warned, [false, true]);
    assert_eq!(result.phase_crossings[1].warned, [true, false]);
    assert!((result.summary.gain_crossover.unwrap() - 10_f64.powf(1.75)).abs() < 1e-10);
    assert!((result.summary.phase_crossover.unwrap() - 100000_f64.sqrt()).abs() < 1e-10);
    assert_eq!(result.summary.phase_margin, Some(-10.));
    assert_eq!(result.summary.gain_margin, Some(0.));
    assert!(result.summary.warned);
    let transfer = response(points, false);
    assert_eq!(transfer.phases[4], Some(158.));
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
fn ac_sweep_preserves_the_negative_margin_of_an_unstable_three_pole_loop() {
    // L(s) = K / (1 + s)^3. The complex closed-loop poles have real
    // part cbrt(K)/2 - 1. Choose K for a falling 0 dB hit at -200 deg.
    let wc = (200_f64 / 3.).to_radians().tan();
    let k = wc.hypot(1.).powi(3);
    assert!(k.cbrt() / 2. - 1. > 0.);
    let points = [1., 3_f64.sqrt(), wc, 4.].map(|w| {
        let gain = 20. * (k / w.hypot(1.).powi(3)).log10();
        let phase = -3. * w.atan().to_degrees();
        sample(
            w / std::f64::consts::TAU,
            gain,
            if phase <= -180. { phase + 360. } else { phase },
        )
    });
    let result = response(points, true);
    assert_eq!(result.gain_crossings.len(), 1);
    assert!((result.summary.phase_margin.unwrap() + 20.).abs() < 1e-10);
    assert!(result.summary.gain_margin.unwrap() < 0.);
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
    assert_eq!(list.advisory, None);
    assert_eq!(list.eligible.len(), 1);
    assert_eq!(list.eligible[0].id, "PI");
    assert_eq!(list.eligible[0].targets.len(), 2);
    source["parts"]["PI"]["parameters"]["kp"] = json!(0.05);
    let draft = read(&source);
    let result = predict(&base, &draft, "INJ", "PI", rows).unwrap();
    // Isolate the gain change of the direct Kp edit, then put its predicted
    // single sample just inside and just outside the relative tolerance.
    let single = |db| predict(&base, &draft, "INJ", "PI", [sample(120., db, -90.)]).unwrap();
    let change = single(0.).points[0].unwrap().gain_db;
    let limit = 20. * (1. + 16. * f64::EPSILON).log10();
    for sign in [-1., 1.] {
        let hit = single(-change + sign * 0.99 * limit);
        assert_eq!(hit.response.summary.gain_crossover, Some(120.));
        assert_eq!(hit.response.gain_crossings[0].bracket, [120., 120.]);
        let miss = single(-change + sign * 1.01 * limit);
        assert!(miss.points[0].unwrap().gain_db * sign > limit);
        assert!(miss.response.gain_crossings.is_empty());
        assert!(miss.response.summary.phase_margin.is_none());
    }
    assert_eq!(result.advisory, None);
    let hits = &result.response.gain_crossings;
    assert_eq!(hits.len(), 3);
    for (hit, hz) in hits.iter().zip([108.83460123, 442.79294160, 514.91013188]) {
        assert!((hit.hz - hz).abs() < 1e-7);
    }
    let summary = result.response.summary;
    assert_eq!(summary.gain_crossover, Some(hits[2].hz));
    assert!((summary.phase_margin.unwrap() - 39.45254631).abs() < 1e-7);
    // Inverting the interpolated plant for kp=0.05, ki=125 gives the
    // following target at the first crossing. The third one is limiting.
    use litzsim_core::circuit::ac_sweep::tuning::{Goal, Preview, request};
    let goal = Goal {
        hz: 108.81851011558024,
        margin: Some(101.24981267170503),
    };
    let preview = request(
        &base,
        &base,
        &base.revision(),
        "INJ",
        &rows,
        Some(("PI", Preview::Goal(goal))),
    )
    .unwrap();
    assert_eq!(preview["goalCrossing"], 1);
    assert_eq!(preview["gainCrossings"].as_array().unwrap().len(), 3);
    assert!((preview["summary"]["phaseMargin_deg"].as_f64().unwrap() - 39.45254631).abs() < 1e-7);
    assert!(
        preview["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("belowTargetPhaseMargin"))
    );
    assert_eq!(summary.gain_status, "none");
    assert!((result.points[4].unwrap().gain_db - 0.7612163431).abs() < 1e-9);
}

#[test]
fn tuning_counts_against_the_measured_loop_even_if_the_last_crossing_disappears() {
    // A rising intersection to the left of -1 can be required for stability.
    let measured = response([sample(1., 6., -190.), sample(2., 6., -170.)], true);
    let mut lower = response([sample(1., -2., -190.), sample(2., -2., -170.)], true);
    assert!(lower.compare_to_measured(&measured));
    assert_eq!(lower.summary.gain_margin, Some(-2.));
    assert_eq!(lower.summary.gain_margin_for_decrease, Some(false));
    let mut none = response([sample(1., 6., -160.), sample(2., -1., -170.)], true);
    assert!(none.compare_to_measured(&measured));
    assert!(none.summary.gain_margin.is_none());
    assert!(none.summary.phase_margin.unwrap() > 0.);
}

#[test]
fn tuning_opposite_phase_crossings_cancel_before_selecting_the_nearest() {
    let points = [
        sample(1., -2., -170.),
        sample(4., -1., 170.),
        sample(16., 7., -170.),
        sample(64., -5., 170.),
    ];
    let result = response(points, true);
    assert_eq!(result.phase_crossings.len(), 3);
    assert_eq!(result.summary.gain_margin, Some(1.));
    assert_eq!(result.summary.gain_margin_for_decrease, Some(true));
    assert!((result.summary.phase_crossover.unwrap() - 32.).abs() < 1e-10);
    assert!((result.summary.phase_margin.unwrap() + 10. / 6.).abs() < 1e-10);
    assert_eq!(
        result.summary.gain_crossover,
        Some(result.gain_crossings[1].hz)
    );
    assert_eq!(
        response(points, false).summary.gain_crossover,
        Some(result.gain_crossings[0].hz)
    );
    let mut only_phase = [sample(1., -1., -170.), sample(2., -2., 170.)];
    only_phase[0].as_mut().unwrap().warned = true;
    let result = response(only_phase, true);
    assert!(result.summary.phase_margin.is_none());
    assert!(result.summary.warned);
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
            gain_db: -1.,
            phase_deg: 170.,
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
    assert!(!result.response.summary.warned);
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
fn tuning_unchanged_preview_preserves_the_worst_warned_crossing() {
    // Buck Kp=0.05, 20 ms warmup, 5 ms minimum settling. Only 501 Hz
    // carries weakResponse. Keep the five rows bracketing all three hits.
    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["PI"]["parameters"]["kp"] = json!(0.05);
    let base = read(&doc);
    let mut rows = [
        sample(100., 0.6061190214, -79.51957012),
        sample(125.892541179, -1.01191997, -77.31710013),
        sample(398.107170553, -1.547795157, -83.54967069),
        sample(501.187233627, 0.844119579, -134.87995941),
        sample(600., -4.548965899, -177.58623829),
    ];
    rows[3].as_mut().unwrap().warned = true;
    let measured = response(rows, true);
    let result = predict(&base, &base, "AC1", "PI", rows).unwrap();
    assert!(result.points[3].unwrap().warned);
    assert_eq!(json!(measured.summary), json!(result.response.summary));
    assert_eq!(result.response.phases, measured.phases);
    assert_eq!(result.response.gain_crossings.len(), 3);
    assert_eq!(result.response.gain_crossings[2].warned, [true, false]);
    assert!(measured.summary.warned);
    assert!((measured.summary.gain_crossover.unwrap() - 515.5041).abs() < 0.0001);
    assert!((measured.summary.phase_margin.unwrap() - 38.4357).abs() < 0.0001);
    rows[3].as_mut().unwrap().warned = false;
    rows[0].as_mut().unwrap().warned = true;
    assert!(!response(rows, true).summary.warned);
}

fn assert_excluded(doc: &Value, id: &str, reason: &str) {
    let base = read(doc);
    let list = candidates(&base, "AC1").unwrap();
    assert_eq!(list.excluded[id], reason);
    let reply = litzsim_core::circuit::ac_sweep::tuning::request(
        &base,
        &base,
        &base.revision(),
        "AC1",
        &[],
        None,
    )
    .unwrap();
    let excluded = reply["excluded"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["blockId"] == id)
        .unwrap();
    assert_eq!(excluded["reason"], reason);
    assert!(excluded["message"].as_str().unwrap().contains("측정"));
    assert!(list.eligible.iter().all(|c| c.id != id));
    let err = predict(&base, &base, "AC1", id, []).err().unwrap();
    assert_eq!(err.target_id.as_deref(), Some(id));
    assert_eq!(err.reason, Some(reason));
}

fn comparator_buck() -> Value {
    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["PWM"] = json!({"type":"comparator","parameters":{}});
    doc["parts"]["CAR"] = json!({"type":"carrier","parameters":{
        "frequency_Hz":10000,"amplitude_pp":1,"offset":0.5,"phase_deg":0,"waveform":1}});
    doc["nets"]["duty"] = json!(["PI.out", "PWM.plus"]);
    doc["nets"]["carrier"] = json!(["CAR.out", "PWM.minus"]);
    doc
}

fn normalize_carrier(doc: &mut Value) {
    doc["parts"]["CAR"]["parameters"]["amplitude_pp"] = json!(2);
    doc["parts"]["CAR"]["parameters"]["offset"] = json!(1);
    doc["parts"]["NORM"] = json!({"type":"gain","parameters":{"gain":0.5}});
    doc["nets"]["carrier"] = json!(["CAR.out", "NORM.in"]);
    doc["nets"]["normalized"] = json!(["NORM.out", "PWM.minus"]);
}

#[test]
fn tuning_rejects_all_candidates_for_injection_after_a_hold() {
    for net in ["feedback", "duty"] {
        let doc = split(BUCK, net);
        assert_excluded(&doc, "PI", "injectionAfterSampler");
    }

    let dual = split(
        include_str!("../../../examples/buck-dual-loop.litzsim"),
        "voltage_feedback",
    );
    for id in ["PI_V", "PI_I"] {
        assert_excluded(&dual, id, "injectionAfterSampler");
    }
}

#[test]
fn tuning_ignores_holds_on_reference_and_observation_branches() {
    let mut doc = split(
        include_str!("../../../examples/buck-s-variables.litzsim"),
        "duty",
    );
    let sampler = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":100000,"phase_deg":0}}});
    doc["parts"]["REF_H"] = sampler.clone();
    doc["parts"]["OBS"] = sampler;
    doc["nets"]["command"] = json!(["CMD.out", "REF_H.in"]);
    doc["nets"]["held"] = json!(["REF_H.out", "ERR.in1"]);
    doc["nets"]["duty"] = json!(["TF1.out", "AC1.in", "OBS.in"]);
    assert_eq!(
        candidates(&read(&doc), "AC1").unwrap().eligible[0].id,
        "TF1"
    );
    // The upstream hold sets the limit. Fanning back out to OBS would
    // wrongly reject the sweep for asynchronous clocks.
    doc["parts"]["REF_H"]["parameters"]["soc"]["frequency_Hz"] = json!(50000);
    doc["parts"]["OBS"]["parameters"]["soc"]["frequency_Hz"] = json!(7000);
    assert_eq!(injection_reference_hz(&read(&doc), "AC1").unwrap(), 50000.);
}

#[test]
fn tuning_rejects_continuous_compensators_in_sampled_loops() {
    let mut doc = comparator_buck();
    doc["variables"]["wc"] = json!("2*pi*1k");
    doc["parts"]["PI"] =
        json!({"type":"transferFunction","parameters":{"expression":"(0.05+125/s)*wc/(s+wc)"}});
    assert_excluded(&doc, "PI", "sampledLoop");

    doc["parts"]["PI"]["parameters"]["expression"] = json!("0.05+125/s");
    doc["parts"]["TF"] = json!({"type":"transferFunction","parameters":{"expression":"wc/(s+wc)"}});
    doc["nets"]["filter"] = json!(["PI.out", "TF.in"]);
    doc["nets"]["duty"] = json!(["TF.out", "PWM.plus"]);
    for id in ["PI", "TF"] {
        assert_excluded(&doc, id, "sampledLoop");
    }
    normalize_carrier(&mut doc);
    for id in ["PI", "TF"] {
        assert_excluded(&doc, id, "sampledLoop");
    }
    doc["parts"]["CAR"] = json!({"type":"constant","parameters":{"value":1}});
    assert_excluded(&doc, "TF", "sampledLoop");

    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["TF"] =
        json!({"type":"transferFunction","parameters":{"expression":"1000/(s+1000)"}});
    doc["nets"]["duty"] = json!(["PI.out", "TF.in"]);
    doc["nets"]["filter"] = json!(["TF.out", "PWM.duty"]);
    assert_excluded(&doc, "TF", "sampledLoop");
    assert_eq!(candidates(&read(&doc), "AC1").unwrap().eligible[0].id, "PI");

    let mut chain = doc.clone();
    chain["parts"]["PI"] =
        json!({"type":"transferFunction","parameters":{"expression":"0.05+125/s"}});
    chain["parts"]["G"] = json!({"type":"gain","parameters":{"gain":1}});
    chain["parts"]["SUM"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    chain["parts"]["LIM"] = json!({"type":"limiter","parameters":{"min":0,"max":1}});
    chain["nets"]["duty"] = json!(["PI.out", "G.in"]);
    chain["nets"]["scaled"] = json!(["G.out", "SUM.in1"]);
    chain["nets"]["reference"] = json!(["REF.out", "ERR.in1", "SUM.in2"]);
    chain["nets"]["sum"] = json!(["SUM.out", "LIM.in"]);
    chain["nets"]["limited"] = json!(["LIM.out", "TF.in"]);
    for id in ["PI", "TF"] {
        assert_excluded(&chain, id, "sampledLoop");
    }
    assert_eq!(
        candidates(&read(&chain), "AC1").unwrap().eligible[0].id,
        "G"
    );
    // A PI following a continuous filter does not inherit the sampler clock.
    chain["parts"]["TF"] = doc["parts"]["PI"].clone();
    assert_excluded(&chain, "TF", "sampledLoop");
    assert_excluded(&chain, "PI", "sampledLoop");

    let filter = doc["parts"]["TF"].take();
    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["VS"]["type"] = json!("currentSensor");
    doc["nets"]["ground"] = json!(["GND.ref", "V1.n", "D1.a", "C1.n", "R1.n", "VC.n"]);
    doc["nets"]["sense"] = json!(["L1.n", "VS.p"]);
    doc["nets"]["output"] = json!(["VS.n", "C1.p", "R1.p", "VC.p"]);
    let current = read(&doc);
    let list = candidates(&current, "AC1").unwrap();
    assert_eq!(list.eligible[0].id, "PI");
    assert_eq!(list.advisory, Some("sampledRipple"));
    let rows = [sample(800., 1., -130.), sample(950., -1., -140.)];
    let preview = predict(&current, &current, "AC1", "PI", rows).unwrap();
    assert_eq!(preview.advisory, list.advisory);
    assert!(preview.response.summary.phase_margin.is_some());
    assert!(!preview.response.summary.warned);

    // A filter ahead of the injection still shares the sampled current loop.
    doc["parts"]["TF"] = filter;
    doc["nets"]["voltage_sense"] = json!(["VS.out", "TF.in"]);
    doc["nets"]["filter"] = json!(["TF.out", "AC1.in"]);
    assert_excluded(&doc, "TF", "sampledLoop");
    let list = candidates(&read(&doc), "AC1").unwrap();
    assert_eq!(list.eligible[0].id, "PI");
    assert_eq!(list.advisory, Some("sampledRipple"));

    // An explicit PI clock alone is also a hold, even without a sampler.
    doc["parts"].as_object_mut().unwrap().remove("ZOH_V");
    doc["layout"].as_object_mut().unwrap().remove("ZOH_V");
    doc["nets"].as_object_mut().unwrap().remove("feedback");
    doc["nets"]
        .as_object_mut()
        .unwrap()
        .remove("voltage_sense_2");
    doc["nets"]["added"] = json!(["AC1.out", "ERR.in2"]);
    doc["parts"]["PI"]["parameters"]["sampleClock"] =
        json!({"mode":"fixed","frequency_Hz":10000,"phase_deg":0});
    assert_excluded(&doc, "TF", "sampledLoop");
}

#[test]
fn tuning_checks_sampled_voltage_across_active_capacitors() {
    let check = |doc: &Value, expected| {
        let base = read(doc);
        let list = candidates(&base, "AC1").unwrap();
        assert_eq!(list.eligible[0].id, "PI");
        assert_eq!(list.advisory, expected);
        let preview = predict(&base, &base, "AC1", "PI", [sample(100., 1., -90.)]).unwrap();
        assert_eq!(preview.advisory, expected);
        use litzsim_core::circuit::ac_sweep::tuning::{Preview, request};
        let reply = request(
            &base,
            &base,
            &base.revision(),
            "AC1",
            &[sample(100., 1., -90.)],
            Some((
                "PI",
                Preview::Edit {
                    scope: None,
                    ops: vec![Operation::SetParameter {
                        id: "PI".into(),
                        key: "kp".into(),
                        value: json!(0.05),
                    }],
                },
            )),
        )
        .unwrap();
        assert_eq!(reply["advisory"], json!(expected));
        assert_eq!(
            reply["advisoryMessage"]
                .as_str()
                .is_some_and(|s| s.contains("다시 측정")),
            expected.is_some()
        );
        assert_eq!(reply["summary"]["warned"], false);
        assert!(!preview.response.summary.warned);
    };
    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["RS"] = json!({"type":"resistor","parameters":{"resistance_ohm":0.01}});
    doc["parts"]["VS"]["parameters"]["gain"] = json!(100);
    doc["nets"]["ground"] = json!(["GND.ref", "V1.n", "D1.a", "C1.n", "R1.n", "VC.n"]);
    doc["nets"]["sense"] = json!(["L1.n", "RS.p", "VS.p"]);
    doc["nets"]["output"] = json!(["RS.n", "VS.n", "C1.p", "R1.p", "VC.p"]);
    check(&doc, Some("sampledRipple"));

    // Read across the series combination of RS and C1, then short RS.
    doc["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.n"));
    doc["nets"]["sense"] = json!(["L1.n", "RS.p", "VS.p", "R1.p", "VC.p"]);
    doc["nets"]["output"] = json!(["RS.n", "C1.p"]);
    check(&doc, Some("sampledRipple"));
    doc["parts"]["RS"]["state"] = json!("bypassed");
    check(&doc, None);
    let mut mixed = doc.clone();
    mixed["parts"]["SW_V"] = json!({"type":"voltageSensor","parameters":{"gain":1}});
    mixed["parts"]["SUM"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    mixed["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("SW_V.p"));
    mixed["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("SW_V.n"));
    mixed["nets"]["voltage_sense"] = json!(["VS.out", "SUM.in1"]);
    mixed["nets"]["switch_sense"] = json!(["SW_V.out", "SUM.in2"]);
    mixed["nets"]["sum"] = json!(["SUM.out", "AC1.in"]);
    check(&mixed, Some("sampledRipple"));

    doc["parts"]["C1"]["state"] = json!("disabled");
    check(&doc, Some("sampledRipple"));
}

#[test]
fn tuning_uses_slowest_carrier_for_sampled_pi() {
    let mut doc = comparator_buck();
    normalize_carrier(&mut doc);
    assert_eq!(candidates(&read(&doc), "AC1").unwrap().eligible[0].id, "PI");
    doc["parts"]["ZOH_V"]["parameters"]["soc"]["frequency_Hz"] = json!(20000);
    assert_excluded(&doc, "PI", "fastPi");

    doc["parts"]["OTHER"] = doc["parts"]["CAR"].clone();
    doc["parts"]["SUM"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    doc["parts"]["LIM"] = json!({"type":"limiter","parameters":{"min":0,"max":1}});
    doc["nets"]["normalized"] = json!(["NORM.out", "SUM.in1"]);
    doc["nets"]["other"] = json!(["OTHER.out", "SUM.in2"]);
    doc["nets"]["sum"] = json!(["SUM.out", "LIM.in"]);
    doc["nets"]["limited"] = json!(["LIM.out", "PWM.minus"]);
    for (car, other) in [(10000, 20000), (20000, 10000)] {
        doc["parts"]["CAR"]["parameters"]["frequency_Hz"] = json!(car);
        doc["parts"]["OTHER"]["parameters"]["frequency_Hz"] = json!(other);
        assert_excluded(&doc, "PI", "fastPi");
        assert_eq!(
            limits(&read(&doc), "AC1"),
            [("LIM_out".into(), 0., 1.), ("PI_out".into(), 0., 1.)]
        );
    }
    doc["parts"]["CAR"]["parameters"]["frequency_Hz"] = json!(20000);
    doc["parts"]["OTHER"] = json!({"type":"constant","parameters":{"value":0}});
    assert_eq!(candidates(&read(&doc), "AC1").unwrap().eligible[0].id, "PI");
    doc["parts"]["CAR"] = json!({"type":"constant","parameters":{"value":1}});
    assert_excluded(&doc, "PI", "unknownCarrier");
}

#[test]
fn tuning_rejects_pi_faster_than_either_adjacent_clock() {
    let mut doc = split(BUCK, "voltage_sense");
    doc["parts"]["PI"]["parameters"]["sampleClock"] =
        json!({"mode":"fixed","frequency_Hz":20000,"phase_deg":0});
    for (sample, latch) in [(10000, 10000), (10000, 20000), (20000, 10000)] {
        doc["parts"]["ZOH_V"]["parameters"]["soc"]["frequency_Hz"] = json!(sample);
        doc["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(latch);
        assert_excluded(&doc, "PI", "fastPi");

        let mut filtered = doc.clone();
        filtered["parts"]["TF"] =
            json!({"type":"transferFunction","parameters":{"expression":"1000/(s+1000)"}});
        filtered["parts"]["INT"] =
            json!({"type":"integrator","parameters":{"initialValue":0,"min":-10,"max":10}});
        filtered["nets"]["error"] = json!(["ERR.out", "TF.in"]);
        filtered["nets"]["filtered"] = json!(["TF.out", "PI.in"]);
        filtered["nets"]["duty"] = json!(["PI.out", "INT.in"]);
        filtered["nets"]["integrated"] = json!(["INT.out", "PWM.duty"]);
        if sample == 20000 {
            // INT inherits the PI clock, so the slower latch is beyond it.
            assert_eq!(
                candidates(&read(&filtered), "AC1").unwrap().eligible[0].id,
                "PI"
            );
        }
        // Break inheritance so the search must pass the continuous integrator.
        filtered["parts"]["LP"] = filtered["parts"]["TF"].clone();
        filtered["nets"]["duty"] = json!(["PI.out", "LP.in"]);
        filtered["nets"]["continuous"] = json!(["LP.out", "INT.in"]);
        assert_excluded(&filtered, "PI", "fastPi");
    }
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
    assert_eq!(list.advisory, None);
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
    assert_eq!(list.advisory, None);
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
    let outer = read(&split(dual, "voltage_sample"));
    let list = candidates(&outer, "AC1").unwrap();
    assert_eq!(list.advisory, None);
    assert_eq!(
        predict(&outer, &outer, "AC1", "PI_V", []).unwrap().advisory,
        None
    );
    assert_eq!(list.eligible.len(), 1);
    assert_eq!(list.eligible[0].id, "PI_V");
    assert_eq!(list.excluded["PI_I"], "feedback");
    assert!(predict(&outer, &outer, "AC1", "PI_I", []).is_err());
    let inner = read(&split(dual, "current_sample"));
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
fn tuning_center_sampled_current_pi_keeps_ripple_advice_and_solves_goals() {
    use litzsim_core::circuit::ac_sweep::tuning::{Goal, Preview, request};
    let dual = include_str!("../../../examples/buck-dual-loop.litzsim");
    // Opening only the outer loop leaves the duty-dependent SOC in place.
    let mut single = split(dual, "current_sample");
    single["parts"]["I_REF"] = json!({"type":"constant","parameters":{"value":2}});
    single["nets"]
        .as_object_mut()
        .unwrap()
        .remove("current_command");
    for (mode, gain, phase) in [
        ("onCenter", 2.75198989, -113.25505779),
        ("offCenter", 2.76592033, -105.81999881),
    ] {
        single["parts"]["ZOH_I"]["parameters"]["soc"]["mode"] = json!(mode);
        let base = read(&single);
        let list = candidates(&base, "AC1").unwrap();
        assert_eq!(list.eligible.len(), 1);
        assert_eq!(list.eligible[0].id, "PI_I");
        assert_eq!(list.advisory, Some("sampledRipple"));
        // Measured at 4 kHz after 12 ms warmup, 40 mA peak.
        let goal = Goal {
            hz: 4000.,
            margin: Some(60.),
        };
        let reply = request(
            &base,
            &base,
            &base.revision(),
            "AC1",
            &[sample(4000., gain, phase)],
            Some(("PI_I", Preview::Goal(goal))),
        )
        .unwrap();
        assert_eq!(reply["advisory"], "sampledRipple");
        assert_eq!(reply["ops"].as_array().unwrap().len(), 2);
        assert!(reply["rows"][0]["gain_dB"].as_f64().unwrap().abs() < 1e-10);
        assert!((reply["rows"][0]["phase_deg"].as_f64().unwrap() + 120.).abs() < 1e-10);
    }

    // At onCenter the 0..2 sawtooth contributes D even with AC1 cut.
    single["parts"]["ZOH_I"]["parameters"]["soc"]["mode"] = json!("onCenter");
    single["parts"]["MIX"] =
        json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    single["parts"]["CAR"] = json!({"type":"carrier","parameters":{
        "frequency_Hz":100000,"waveform":1,"amplitude_pp":2,"offset":1,"phase_deg":0}});
    single["nets"]["added"] = json!(["AC1.out", "MIX.in1"]);
    single["nets"]["carrier"] = json!(["CAR.out", "MIX.in2"]);
    single["nets"]["mixed"] = json!(["MIX.out", "Tag_iL_1.p"]);
    assert_excluded(&single, "PI_I", "feedback");

    // A merge can be upstream of a single-input filter.
    single["parts"]["LP"] =
        json!({"type":"transferFunction","parameters":{"expression":"10000/(s+10000)"}});
    single["nets"]["mixed"] = json!(["MIX.out", "LP.in"]);
    single["nets"]["filtered"] = json!(["LP.out", "Tag_iL_1.p"]);
    assert_excluded(&single, "PI_I", "feedback");
    single["parts"]["CAR"] = json!({"type":"constant","parameters":{"value":0.2}});
    let list = candidates(&read(&single), "AC1").unwrap();
    assert!(list.eligible.iter().any(|c| c.id == "PI_I"));

    // A center clock alone doesn't establish a measured current return.
    let mut voltage = split(BUCK, "voltage_sense");
    voltage["parts"]["ZOH_V"]["parameters"]["soc"] = json!({"mode":"onCenter","pwm":"PWM"});
    assert_excluded(&voltage, "PI", "feedback");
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
    use litzsim_core::circuit::ac_sweep::tuning::{Goal, Preview, request};
    let solve = |source: &Value| {
        let base = read(source);
        request(
            &base,
            &base,
            &base.revision(),
            "AC1",
            &[sample(100., -20. * 2f64.log10(), -90.)],
            Some((
                "TF1",
                Preview::Goal(Goal {
                    hz: 100.,
                    margin: None,
                }),
            )),
        )
    };
    assert_eq!(solve(&doc).unwrap_err()["reason"], "noScale");
    let mut scaled = doc.clone();
    scaled["variables"]["K"] = json!(3);
    scaled["variables"]["Gc"] = json!("K*(Kp+Ki/s)");
    let result = solve(&scaled).unwrap();
    assert_eq!(result["ops"][0]["name"], "K");
    assert!((result["ops"][0]["value"].as_f64().unwrap() - 6.).abs() < 1e-10);
    scaled["parts"]["TF1"]["parameters"] = json!({"numerator":[2],"denominator":[1,1]});
    let result = solve(&scaled).unwrap();
    assert_eq!(result["ops"][0]["key"], "numerator");
    assert!((result["ops"][0]["value"][0].as_f64().unwrap() - 4.).abs() < 1e-10);
    let paths: Vec<_> = tf.targets.iter().map(|t| t.path.as_str()).collect();
    assert_eq!(paths, ["/variables/Ki", "/variables/Kp", "/variables/wc"]);
    assert!(
        tf.targets[2]
            .uses
            .iter()
            .any(|path| path == "/parts/TF1/parameters/expression")
    );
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
    let error = check(&base, &target(json!({"pin":"X/G.out"}))).unwrap_err();
    assert_eq!(error.reason, Some("sharedDefinition"));
    assert_eq!(error.target_id.as_deref(), Some("X/G"));
    assert_eq!(
        error.message,
        "Shared definition: detach the instance first"
    );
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
    assert_eq!(t.uses, ["/parts/X/parameters/K"]);
    assert_eq!(t.path, "/variables/outer");
    assert_eq!(t.value, -4.);
    let result = predict(&base, &draft, "AC1", "X/G", [sample(100., 0., 30.)]).unwrap();
    let p = result.points[0].unwrap();
    assert!((p.gain_db - 6.020599913).abs() < 1e-8 && (p.phase_deg + 150.).abs() < 1e-10);
}

#[test]
fn tuning_map_spans_octaves_and_keeps_two_unavailable_goals() {
    use litzsim_core::circuit::ac_sweep::tuning::map_grid;
    let doc =
        Document::from_bytes(include_bytes!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    let grid = |rows: &[Option<Point>]| map_grid(&doc, "INJ", "PI", rows, vec![], vec![]).unwrap();
    // 316.05 Hz is the original crossing. The top two margins at 630 Hz
    // would need negative Ki. Keep the wide grid and use rounded goals.
    let mut points = [
        sample(100., 5., -155.),
        sample(200., 3., -155.),
        sample(316.05, 0., -155.),
        sample(400., -2., -155.),
        sample(500., -3., -155.),
        sample(632.1, -4., -175.),
        sample(1000., -6., -175.),
    ];
    let standard = vec![45., 60., 75.];
    assert_eq!(grid(&points), (vec![160., 320., 630.], standard.clone()));
    // A third hole moves the centre, not the requested standard margins.
    points[5].as_mut().unwrap().phase_deg = -185.;
    assert_eq!(grid(&points), (vec![130., 250., 500.], standard.clone()));
    points[5].as_mut().unwrap().warned = true;
    let (hz, _) = grid(&points);
    assert!(hz.iter().all(|&f| f <= 500. || f == 1000.));
    assert_eq!(hz.len(), 3);
    let rows = [sample(100., -1., -155.), sample(1000., -5., -145.)];
    assert_eq!(grid(&rows), (vec![100., 200., 400.], standard.clone()));
    let rows = [
        sample(100., 5., -155.),
        sample(1000., 1., -145.),
        sample(2000., 0., -130.),
    ];
    assert_eq!(grid(&rows), (vec![250., 500., 1000.], standard));
}

#[test]
fn tuning_pi_range_and_goal_use_sample_clock_and_uninterrupted_measurements() {
    use litzsim_core::circuit::ac_sweep::tuning::{Goal, Preview, request};
    let doc =
        Document::from_bytes(include_bytes!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    // 11 ohm buck, with and without neighbors on either side of the design sample.
    let samples = [
        sample(50., 6., -90.),
        sample(100., 0.38600851950276294, -86.04818587485069),
        sample(200., -6., -90.),
    ];
    for points in [&samples[1..], &samples[..2], &samples[..]] {
        for margin in [
            90_f64.next_down(),
            90.,
            90_f64.next_up(),
            90.000000001,
            90.000001,
            99.,
        ] {
            let goal = Goal {
                hz: 100.,
                margin: Some(margin),
            };
            let r = request(
                &doc,
                &doc,
                &doc.revision(),
                "INJ",
                points,
                Some(("PI", Preview::Goal(goal))),
            )
            .unwrap();
            assert_eq!(r["goalCrossing"], 1);
            assert_eq!(r["gainCrossings"].as_array().unwrap().len(), 1);
            assert_eq!(r["summary"]["gainCrossover_Hz"], 100.);
            assert!((r["summary"]["phaseMargin_deg"].as_f64().unwrap() - margin).abs() < 1e-10);
        }
    }
    let run = |rows: &[Option<Point>], margin| {
        request(
            &doc,
            &doc,
            &doc.revision(),
            "INJ",
            rows,
            Some(("PI", Preview::Goal(Goal { hz: 120., margin }))),
        )
    };
    // Neighbors from the 28-point measurement. Independent reference from
    // tools/verify/ac-sweep/tuning.py using the complex exponential.
    let mut rows = [
        sample(111.93605692841697, -0.4853746672049475, -86.07888515807363),
        sample(125.594321575479, -1.342126691770642, -85.72648069011869),
        sample(397.1641173621408, -3.7547949597273877, -98.48956255243641),
        sample(445.6254690668727, -2.317909403667775, -115.17091181720266),
        sample(500., -1.9417328264814193, -148.21054886315503),
        sample(561.0092271509818, -5.211228695170725, 177.09733123618798),
    ];
    let range = run(&rows, None).unwrap();
    assert!(range.get("ops").is_none());
    let bounds = &range["phaseMarginRange_deg"];
    let lo = bounds["min"].as_f64().unwrap();
    let hi = bounds["max"].as_f64().unwrap();
    assert!((hi - lo - (90. - 180. * 120. / 10000.)).abs() < 1e-10);
    for m in [lo, lo + 1e-7, hi - 1e-7, hi] {
        let r = run(&rows, Some(m)).unwrap();
        for op in r["ops"].as_array().unwrap() {
            assert!(op["value"].as_f64().unwrap() >= 0.);
        }
    }
    for m in [lo - 1e-7, hi + 1e-7, 75.] {
        let e = run(&rows, Some(m)).unwrap_err();
        assert_eq!(e["phaseMarginRange_deg"], *bounds);
        assert!(e.get("ops").is_none());
    }
    let r = run(&rows, Some(94.)).unwrap();
    // A preceding phase lead can put the same design point one full turn
    // higher on the plot. It must still admit the same PI coefficients.
    let mut lead = vec![sample(50., 6., 95.), sample(80., 3., 170.)];
    lead.extend(rows);
    let shifted = run(&lead, Some(94.)).unwrap();
    for i in [0, 1] {
        let coefficient = |v: &serde_json::Value| v["ops"][i]["value"].as_f64().unwrap();
        assert!((coefficient(&shifted) - coefficient(&r)).abs() < 1e-10);
    }
    assert!((r["ops"][0]["value"].as_f64().unwrap() - 0.02762199).abs() < 1e-7);
    assert!((r["ops"][1]["value"].as_f64().unwrap() - 140.363).abs() < 0.001);
    assert!(
        r["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("lowGainMargin"))
    );
    assert_eq!(r["warningMessages"].as_array().unwrap().len(), 1);
    let kp = r["draftTargets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["path"] == "/parts/PI/parameters/kp")
        .unwrap();
    assert_eq!(kp["value"], r["ops"][0]["value"]);
    let margin = r["summary"]["phaseMargin_deg"].as_f64().unwrap();
    assert!((93.999..94.).contains(&margin));
    assert!(
        !r["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("belowTargetPhaseMargin"))
    );
    let multiple = run(&rows, Some(100.)).unwrap();
    assert!(multiple["gainCrossings"].as_array().unwrap().len() > 1);
    assert!(
        multiple["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("belowTargetPhaseMargin"))
    );
    // No 0 dB crossing. Anchor on the closest clean gain, and never
    // offer a default PI which the independent preview would reject.
    let grid = |rows: &[Option<Point>]| {
        litzsim_core::circuit::ac_sweep::tuning::map_grid(&doc, "INJ", "PI", rows, vec![], vec![])
            .unwrap()
    };
    let (hz, margins) = grid(&rows);
    assert_eq!(hz.len() * margins.len(), 9);
    assert_eq!(hz[0], rows[0].unwrap().hz);
    for &f in &hz {
        for &m in &margins {
            let goal = Goal {
                hz: f,
                margin: Some(m),
            };
            let r = request(
                &doc,
                &doc,
                &doc.revision(),
                "INJ",
                &rows,
                Some(("PI", Preview::Goal(goal))),
            )
            .unwrap();
            assert_eq!(r["ops"].as_array().unwrap().len(), 2);
        }
    }
    rows[1].as_mut().unwrap().warned = true;
    assert!(!grid(&rows).0.contains(&rows[1].unwrap().hz));
    assert_eq!(
        run(&rows, Some(94.)).unwrap_err()["reason"],
        "unmeasuredGoal"
    );
    rows[1] = None;
    assert_eq!(
        run(&rows, Some(94.)).unwrap_err()["reason"],
        "unmeasuredGoal"
    );
}

use litzsim_core::circuit::step::ac_target::{Request, check, prepare};

fn target(options: Value) -> Request {
    serde_json::from_value(options).unwrap()
}

#[test]
fn ac_target_follows_the_drawn_wires_in_response_order() {
    let dual = include_str!("../../../examples/buck-dual-loop.litzsim");
    let single = include_str!("../../../examples/buck-ac-sweep.litzsim");
    for (source, id, expected) in [
        (
            dual,
            "PI_I",
            [
                "Tag_iL_2.p>ZOH_I.in ZOH_I.out>ERR_I.in2 ERR_I.out>PI_I.in PI_I.out>PWM.duty PWM.out>Tag_gate_1.p Tag_gate_2.p>Q1.g Q1.s>L1.p L1.n>CS.p CS.out>Tag_iL_1.p",
                "PI_I.out>PWM.duty PWM.out>Tag_gate_1.p Tag_gate_2.p>Q1.g Q1.s>L1.p L1.n>CS.p CS.out>Tag_iL_1.p",
                "ERR_I.out>PI_I.in PI_I.out>PWM.duty",
            ],
        ),
        (
            dual,
            "PI_V",
            [
                "Tag_vout_2.p>ZOH_V.in ZOH_V.out>ERR_V.in2 ERR_V.out>PI_V.in PI_V.out>I_REF.in I_REF.out>ERR_I.in1 ERR_I.out>PI_I.in PI_I.out>PWM.duty PWM.out>Tag_gate_1.p Tag_gate_2.p>Q1.g Q1.s>L1.p L1.n>CS.p CS.n>VS.p VS.out>Tag_vout_1.p",
                "I_REF.out>ERR_I.in1 ERR_I.out>PI_I.in PI_I.out>PWM.duty PWM.out>Tag_gate_1.p Tag_gate_2.p>Q1.g Q1.s>L1.p L1.n>CS.p CS.n>C1.p",
                "ERR_V.out>PI_V.in PI_V.out>I_REF.in I_REF.out>ERR_I.in1",
            ],
        ),
        (
            single,
            "PI",
            [
                "INJ.out>ZOH_V.in ZOH_V.out>ERR.in2 ERR.out>PI.in PI.out>PWM.duty PWM.out>Tag_gate_1.p Tag_gate_2.p>Q1.g Q1.s>L1.p L1.n>VS.p VS.out>Tag_vout_1.p Tag_vout_2.p>INJ.in",
                "PI.out>PWM.duty PWM.out>Tag_gate_1.p Tag_gate_2.p>Q1.g Q1.s>L1.p L1.n>VC.p",
                "ERR.out>PI.in PI.out>PWM.duty",
            ],
        ),
    ] {
        let doc = Document::from_bytes(source.as_bytes()).unwrap();
        let selection = check(&doc, &target(json!({"blockId":id}))).unwrap();
        for (kind, want) in ["loopGain", "plant", "compensator"]
            .into_iter()
            .zip(expected)
        {
            let path = &selection.paths[kind];
            let actual = path
                .segments
                .iter()
                .map(|p| p.join(">"))
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(actual, want, "{id} {kind}");
            assert!(path.complete);
        }
    }
}

#[test]
fn ac_target_paths_use_connected_pins_in_examples() {
    let mut pending = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")];
    while let Some(file) = pending.pop() {
        if file.is_dir() {
            pending.extend(file.read_dir().unwrap().map(|item| item.unwrap().path()));
            continue;
        }
        if !file.extension().is_some_and(|ext| ext == "litzsim") {
            continue;
        }
        let doc = Document::from_bytes(&std::fs::read(&file).unwrap()).unwrap();
        let flat = doc.flatten().unwrap();
        let pins = flat.inspect();
        for (id, p) in doc.flat_json().unwrap()["parts"].as_object().unwrap() {
            let req = match p["type"].as_str() {
                Some("pi") => target(json!({"blockId":id})),
                Some("acInjection") => target(json!({"pin":format!("{id}.out")})),
                _ => continue,
            };
            let Ok(selection) = check(&doc, &req) else {
                continue;
            };
            for (kind, path) in selection.paths {
                for [a, b] in &path.segments {
                    assert!(pins.pin_nets[a].is_some());
                    assert_eq!(pins.pin_nets[a], pins.pin_nets[b], "{file:?} {id} {kind}");
                }
                for pair in path.segments.windows(2) {
                    let (a, b) = (&pair[0][1], &pair[1][0]);
                    assert!(
                        a.rsplit_once('.').unwrap().0 == b.rsplit_once('.').unwrap().0
                            || pins.resolved_pin_nets[a] == pins.resolved_pin_nets[b],
                        "{file:?} {id} {kind} {a} {b}"
                    );
                }
            }
        }
    }
}

#[test]
fn ac_target_stops_at_the_modulator_when_several_switches_follow() {
    for (source, id, drive) in [
        (DIGITAL, "PI_V", "DPWM1.duty"),
        (
            include_str!("../../../examples/cllc-stage.litzsim"),
            "X1/PI",
            "X1/PWM.frequency",
        ),
        (
            include_str!("../../../examples/clllc-current-loop.litzsim"),
            "PI",
            "PWM.frequency",
        ),
    ] {
        let doc = Document::from_bytes(source.as_bytes()).unwrap();
        let s = check(&doc, &target(json!({"blockId":id}))).unwrap();
        for kind in ["loopGain", "plant"] {
            let path = &s.paths[kind];
            assert!(!path.complete);
            assert_eq!(path.segments.last().unwrap()[1], drive);
        }
        assert!(s.paths["compensator"].complete);
    }
}

#[test]
fn ac_target_resolves_physical_pairs_and_enables_disabled_channels_only_in_copy() {
    let original = include_str!("../../../examples/buck-ac-sweep.litzsim");
    let mut v: Value =
        serde_json::from_str(&original.replace("PI", "Controller").replace("INJ", "Break"))
            .unwrap();
    v["layout"]["Controller"]["x"] = json!(47);
    for id in ["Controller", "ERR", "L1"] {
        v["parts"][id].as_object_mut().unwrap().remove("record");
    }
    let doc = read(&v);
    let revision = doc.revision();
    let req = target(json!({"blockId":"Controller","output":"L1_A","reference":"Controller_out"}));
    let plan = prepare(&doc, &req, || panic!()).unwrap();
    let s = &plan.selection;
    assert_eq!(s.site.reused.as_deref(), Some("Break"));
    assert_eq!(s.recommended_max_hz, 1000.);
    assert_eq!(s.default_response, "loopGain");
    assert_eq!(s.responses[0].sign, -1);
    assert!(s.responses[0].loop_gain);
    assert_eq!(s.responses[1].output, "VC_V");
    assert_eq!(s.responses[1].reference, "Controller_out");
    assert_eq!(s.signals["Controller_out"].kind, "duty");
    assert_eq!(s.responses[2].reference, "ERR_out");
    assert_eq!(s.selected.kind, "custom");
    assert!(!s.paths.contains_key("custom"));
    assert_eq!(s.paths["loopGain"].segments[0], ["Break.out", "ZOH_V.in"]);
    for name in ["L1_A", "Controller_out", "ERR_out"] {
        assert!(!s.signals[name].recorded);
        assert!(
            plan.sweep
                .recorded_channel_units()
                .unwrap()
                .contains_key(name)
        );
    }
    assert_eq!(doc.revision(), revision);
    let mut direct = target(
        json!({"blockId":"Controller","injectAt":"PWM.duty","reference":"Controller_out","output":"L1_A"}),
    );
    let err = check(&doc, &direct).unwrap_err();
    assert_eq!(err.reason, Some("injectionBetween"));
    direct.reference = Some(err.expected.unwrap().as_str().unwrap().into());
    let s = check(&doc, &direct).unwrap();
    assert_eq!(
        s.signals[&s.selected.reference].sample_at.as_deref(),
        Some("PWM.duty")
    );
    assert_eq!(s.default_response, "plant");
}

#[test]
fn ac_target_checks_both_sides_of_label_and_holds_only_the_inner_command() {
    let doc =
        Document::from_bytes(include_bytes!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    let inner = check(&doc, &target(json!({"blockId":"PI_I"}))).unwrap();
    assert_eq!(inner.signals[&inner.selected.output].pin, "CS.out");
    assert_eq!(inner.signals[&inner.selected.reference].pin, "ZOH_I.in");
    assert_eq!(inner.responses[1].output, "CS_out");
    let via_label = check(&doc, &target(json!({"net":"current_sample_2"}))).unwrap();
    assert_eq!(via_label.block_id.as_deref(), Some("PI_I"));
    assert!(via_label.held_command.is_some());
    let held = inner.held_command.unwrap();
    assert_eq!(held.from, "I_REF.out");
    assert_eq!(held.to, ["ERR_I.in1"]);
    let outer = check(&doc, &target(json!({"blockId":"PI_V"}))).unwrap();
    assert!(outer.held_command.is_none());
    assert_eq!(outer.responses[1].output, "C1_V");
    assert_eq!(outer.responses[1].reference, "I_REF_out");
    assert_eq!(outer.signals["I_REF_out"].unit, "A");
    assert_eq!(outer.recommended_max_hz, 10000.);
}

#[test]
fn ac_target_uses_the_command_carrier_and_variable_frequency_lower_bound() {
    let open = Document::from_bytes(include_bytes!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    let mut req = target(json!({"net":"command"}));
    let s = check(&open, &req).unwrap();
    assert_eq!(s.default_response, "output");
    assert_eq!(s.selected.output, "VC_V");
    assert_eq!(s.signals[&s.selected.reference].pin, "CMP1.plus");
    req.reference = Some("CMD_out".into());
    assert_eq!(
        check(&open, &req).unwrap_err().reason,
        Some("injectionBetween")
    );
    assert_eq!(
        check(&open, &target(json!({"net":"sw"})))
            .unwrap_err()
            .reason,
        Some("notSignal")
    );
    let doc = Document::from_bytes(include_bytes!(
        "../../../examples/clllc-current-loop.litzsim"
    ))
    .unwrap();
    let s = check(&doc, &target(json!({"blockId":"PI"}))).unwrap();
    assert_eq!(s.site.to, ["AVG.in"]);
    assert_eq!(s.recommended_max_hz, 9000.);
    assert_eq!(s.signals["PI_out"].unit, "Hz");
    assert_eq!(s.signals["PH_out"].unit, "deg");
    assert_eq!(s.signals["ERR_out"].unit, "A");
}

#[test]
fn ac_target_distinguishes_a_branch_from_the_whole_net_and_rejects_isr() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    v["parts"]["ADD"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    v["nets"]["error"] = json!(["ERR.out", "PI.in", "ADD.in1"]);
    v["nets"]["pi"] = json!(["PI.out", "ADD.in2"]);
    v["nets"]["duty"] = json!(["ADD.out", "PWM.duty"]);
    let doc = read(&v);
    assert_eq!(
        check(&doc, &target(json!({"blockId":"PI"})))
            .unwrap_err()
            .reason,
        Some("bypass")
    );
    for (pin, n) in [("PI.in", 1), ("ERR.out", 2)] {
        let plan = prepare(
            &doc,
            &target(json!({"pin":pin,"output":"VC_V"})),
            || panic!(),
        )
        .unwrap();
        let s = plan.selection;
        assert_eq!(s.default_response, "custom");
        assert_eq!(s.site.to.len(), n);
        let inspection = plan.sweep.inspect();
        let flows = inspection.signal_flow();
        assert_eq!(
            flows
                .iter()
                .find(|f| f.from == format!("{}.out", s.injection))
                .unwrap()
                .to
                .len(),
            n
        );
    }
    let doc = Document::from_bytes(DIGITAL.as_bytes()).unwrap();
    let err = check(&doc, &target(json!({"pin":"DPWM1.duty"}))).unwrap_err();
    assert_eq!(err.reason, Some("unsupportedClock"));
    let sub =
        Document::from_bytes(include_bytes!("subcircuits/digital-pwm-regulator.litzsim")).unwrap();
    let plan = prepare(&sub, &target(json!({"blockId":"X1/PI_V"})), || panic!()).unwrap();
    assert!(
        plan.sweep
            .recorded_channel_units()
            .unwrap()
            .contains_key("X1/PI_V_out")
    );
}

#[test]
fn ac_target_keeps_loop_gain_but_does_not_name_a_mixed_command() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-analog-pi.litzsim")).unwrap();
    v["routes"].as_object_mut().unwrap().remove("output");
    v["parts"]["CS"] = json!({"type":"currentSensor","parameters":{"gain":0.04}});
    v["parts"]["MIX"] = json!({"type":"sum","parameters":{"inputs":"|+-","iconShape":"round"}});
    v["nets"]["output"][0] = json!("CS.n");
    v["nets"]["coil"] = json!(["L1.n", "CS.p"]);
    v["nets"]["sense"] = json!(["CS.out", "MIX.in2"]);
    v["nets"]["duty"] = json!(["PI.out", "MIX.in1"]);
    v["nets"]["mixed"] = json!(["MIX.out", "CMP1.plus"]);
    let doc = read(&v);
    let s = check(&doc, &target(json!({"blockId":"PI"}))).unwrap();
    assert!(s.selected.loop_gain);
    assert_eq!(s.responses.len(), 1);
    assert_eq!(serde_json::to_value(s).unwrap()["feedbackMerge"], "MIX");
    let req = target(json!({"blockId":"PI","output":"MIX_out","reference":"ERR_out"}));
    let plan = prepare(&doc, &req, || panic!()).unwrap();
    assert_eq!(plan.selection.selected.kind, "custom");
    assert!(
        plan.sweep
            .recorded_channel_units()
            .unwrap()
            .contains_key("MIX_out")
    );
}

#[test]
fn ac_target_splits_only_the_selected_consumer_of_an_existing_injection() {
    let mut v = split(
        include_str!("../../../examples/interleaved-buck.litzsim"),
        "cmd",
    );
    v["nets"]["cmd"] = json!(["CMD.out", "AC1.in"]);
    v["nets"]["added"] = json!(["AC1.out", "K0.plus", "K1.plus"]);
    let req = target(json!({"pin":"K0.plus","output":"C_V"}));
    let plan = prepare(&read(&v), &req, || panic!()).unwrap();
    let s = plan.selection;
    assert_eq!(s.sites["AC1.out"].reused.as_deref(), Some("AC1"));
    assert!(s.site.reused.is_none());
    assert_eq!(s.site.from, "AC1.out");
    assert_eq!(s.site.to, ["K0.plus"]);
    let inspection = plan.sweep.inspect();
    let flows = inspection.signal_flow();
    let receivers = |id: &str| {
        &flows
            .iter()
            .find(|f| f.from == format!("{id}.out"))
            .unwrap()
            .to
    };
    assert_eq!(receivers(&s.injection), &["K0.plus"]);
    assert!(receivers("AC1").contains(&"K1.plus"));
}

#[test]
fn ac_target_resolves_signal_probes_on_both_sides_of_the_cut() {
    let mut v = split(
        include_str!("../../../examples/buck-analog-pi.litzsim"),
        "duty",
    );
    for (id, net) in [("PRE", "duty"), ("POST", "added")] {
        v["parts"][id] = json!({"type":"voltageProbe","parameters":{}});
        v["nets"][net]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{id}.p")));
    }
    let doc = read(&v);
    for (y, u) in [("VC_V", "PRE"), ("POST", "PI_out")] {
        let req = target(json!({"pin":"CMP1.plus","output":y,"reference":u}));
        let err = check(&doc, &req).unwrap_err();
        assert_eq!(err.reason, Some("injectionBetween"));
        assert_eq!(err.expected, Some(json!("AC1_out")));
    }
    let req = target(json!({"pin":"CMP1.plus","output":"VC_V","reference":"POST"}));
    assert_eq!(check(&doc, &req).unwrap().injection, "AC1");
}

#[test]
fn ac_target_reuses_feedback_injection_without_moving_probe() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    v["parts"]["PROBE"] = json!({"type":"voltageProbe","parameters":{}});
    v["nets"]["voltage_sense"] = json!(["VS.out", "Tag_vout_1.p", "PROBE.p"]);
    let req = target(json!({"blockId":"PI","output":"PROBE"}));
    let plan = prepare(&read(&v), &req, || panic!()).unwrap();
    assert_eq!(plan.selection.site.reused.as_deref(), Some("INJ"));
    assert_eq!(plan.selection.selected.reference, "INJ_out");
    assert_eq!(
        serde_json::to_value(plan.sweep).unwrap()["nets"]["voltage_sense"],
        v["nets"]["voltage_sense"]
    );
    // The probe reads VS.out. Walking back through VS.p would invent a
    // path to the voltmeter around the cut at INJ.
    let req = target(json!({"blockId":"PI","output":"VC_V","reference":"PROBE"}));
    let err = check(&read(&v), &req).unwrap_err();
    assert_eq!(err.reason, Some("injectionBetween"));
    assert_eq!(err.target_id.as_deref(), Some("VS"));
    assert_eq!(err.expected, Some(json!("INJ_out")));
}
