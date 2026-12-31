use super::document as read;
use litzsim_core::circuit::{Document, Operation, step::*};
use litzsim_core::{solver, waves};
use serde_json::{Value, json};

const BUCK: &str = include_str!("../../../examples/buck-ac-sweep.litzsim");

fn request(kind: Kind) -> Request<'static> {
    let (id, after) = match kind {
        Kind::Reference => ("REF", 2.75),
        Kind::Resistance => ("R1", 5.),
    };
    Request {
        sum: "ERR",
        kind,
        id,
        before: None,
        after,
        channel: "VC_V",
        start_s: 0.04,
        duration_s: 0.04,
        tolerance: 0.02,
    }
}

fn measure(doc: &Document, plan: &Prepared) -> waves::StepMetrics {
    let reopened = Document::from_bytes(&doc.to_bytes()).unwrap();
    assert_eq!(doc, &reopened);
    let wave = solver::simulate(&reopened, || false).unwrap();
    let file = std::env::temp_dir().join(format!("litzsim-step-{}.bin", std::process::id()));
    waves::write(&file, &wave).unwrap();
    let result = waves::step_response(&file, &plan.channel, plan.window).unwrap();
    std::fs::remove_file(file).unwrap();
    let waves::StepResponse::Measured(metrics) = result else {
        panic!("{result:?}")
    };
    assert!(metrics.pre_step_in_band);
    metrics
}

#[test]
fn prepared_buck_matches_the_six_published_step_responses() {
    let doc = Document::from_bytes(BUCK.as_bytes()).unwrap();
    let original = doc.clone();
    let choices = candidates(&doc).unwrap();
    assert_eq!(choices.default_sum.as_deref(), Some("ERR"));
    let path = &choices.loops[0];
    assert_eq!(path.injections, ["INJ"]);
    assert_eq!(path.default_channel.as_deref(), Some("VC_V"));
    assert_eq!(path.default_stimulus().unwrap().after, Some(2.75));
    assert_eq!(path.stimuli[1].after, Some(5.));
    assert_eq!(
        (
            choices.start_s,
            choices.duration_s,
            choices.period_s,
            choices.tolerance
        ),
        (0.04, 0.04, 0.0001, 0.02)
    );
    // Compare at the precision published in the approved #804 table.
    for (kind, rows) in [
        (
            Kind::Reference,
            [
                "0.00 10.18 2.7602 6.85 13.7",
                "0.00 17.99 2.7680 4.95 17.3",
                "0.00 0.00 2.7491 39.95 14.0",
            ],
        ),
        (
            Kind::Resistance,
            [
                "491.54 382.32 2.0085 0.35 3.7",
                "489.11 399.47 2.0109 0.35 3.7",
                "494.58 295.26 2.0054 0.35 3.7",
            ],
        ),
    ] {
        for ((kp, ki), expected) in [
            (0.025, 125.),
            (0.02762198810127444, 140.3630093569532),
            (0.025, 62.5),
        ]
        .into_iter()
        .zip(rows)
        {
            let ops = [("kp", kp), ("ki", ki)].map(|(key, value)| Operation::SetParameter {
                id: "PI".into(),
                key: key.into(),
                value: json!(value),
            });
            let comparison = (ki != 125.).then_some(Comparison {
                block: "PI",
                definition: None,
                ops: &ops,
            });
            let plan = prepare(&doc, &request(kind), comparison).unwrap();
            assert_eq!(
                plan.original.flat_json().unwrap()["parts"]["PI"]["parameters"]["ki"],
                125.
            );
            let m = measure(plan.comparison.as_ref().unwrap_or(&plan.original), &plan);
            let actual = format!(
                "{:.2} {:.2} {:.4} {:.2} {:.1}",
                m.undershoot * 1e3,
                m.overshoot * 1e3,
                m.peak,
                m.peak_s * 1e3,
                m.settled_s.unwrap() * 1e3
            );
            assert_eq!(actual, expected);
        }
    }
    assert_eq!(doc, original);
}

#[test]
fn traced_controls_include_inner_and_parallel_blocks_without_ac_prediction_filters() {
    for (name, reference, channel, blocks) in [
        ("buck-voltage-loop", "REF", "VC_V", vec!["PI"]),
        ("buck-analog-pi", "CMD", "VC_V", vec!["PI"]),
        (
            "buck-transfer-function",
            "REF",
            "C1_V",
            vec!["GAIN", "PI", "TF1"],
        ),
        ("buck-s-variables", "CMD", "VC_V", vec!["TF1"]),
        ("digital-pwm-buck", "REF", "VC_V", vec!["PI_V"]),
        ("buck-dual-loop", "REF", "C1_V", vec!["PI_I", "PI_V"]),
    ] {
        let bytes = std::fs::read(format!("../../examples/{name}.litzsim")).unwrap();
        let doc = Document::from_bytes(&bytes).unwrap();
        let list = candidates(&doc).unwrap();
        let [path] = list.loops.as_slice() else {
            panic!("{name}: {list:?}")
        };
        assert_eq!(path.reference, reference);
        if name == "digital-pwm-buck" {
            assert_eq!(path.default_channel, None);
            assert_eq!(
                path.outputs
                    .iter()
                    .map(|o| o.channel.as_str())
                    .collect::<Vec<_>>(),
                ["RLOAD_V", "VC_V", "VS_out"]
            );
        } else {
            assert_eq!(path.default_channel.as_deref(), Some(channel));
        }
        assert_eq!(
            path.compensators
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            blocks
        );
        let s = path.default_stimulus().unwrap();
        if name == "buck-dual-loop" {
            assert_eq!(
                (&*path.sum, &*s.id, s.kind),
                ("ERR_V", "VR1", Kind::Resistance)
            );
            assert!(
                list.excluded
                    .iter()
                    .any(|e| e.target_id.as_deref() == Some("I_REF"))
            );
        }
        let req = Request {
            sum: &path.sum,
            kind: s.kind,
            id: &s.id,
            after: s.after.unwrap(),
            channel,
            ..request(s.kind)
        };
        let plan = prepare(&doc, &req, None).unwrap();
        assert_eq!(
            plan.original.recorded_channel_units().unwrap()[channel],
            plan.unit
        );
        assert_eq!(
            Document::from_bytes(&plan.original.to_bytes()).unwrap(),
            plan.original
        );
    }
}

#[test]
fn conversion_follows_sum_signs_and_sensor_gain_and_preserves_unselected_uses() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    v["variables"]["shared"] = json!(2.5);
    v["parts"]["REF"]["parameters"]["value"] = json!("shared");
    v["parts"]["PI"]["parameters"]["kp"] = json!("shared/100");
    v["parts"]["VS"]["parameters"]["gain"] = json!(-0.5);
    v["parts"]["ERR"]["parameters"]["inputs"] = json!("++");
    let doc = read(&v);
    let mut req = Request {
        start_s: 0.040001,
        duration_s: 0.004001,
        ..request(Kind::Reference)
    };
    let plan = prepare(&doc, &req, None).unwrap();
    let w = plan.window;
    assert_eq!((w.before, w.after, w.band), (5., 5.5, 0.01));
    assert!((w.step_s - 0.0401).abs() < 1e-15 && (w.end_s - 0.0442).abs() < 1e-15);
    assert_eq!(
        plan.original.flat_json().unwrap()["parts"]["PI"]["parameters"]["kp"],
        0.025
    );
    req.channel = "VS_out";
    let plan = prepare(&doc, &req, None).unwrap();
    assert_eq!(
        (
            plan.window.before,
            plan.window.after,
            plan.window.band,
            plan.unit
        ),
        (-2.5, -2.75, 0.005, "1")
    );
    assert!(
        !doc.recorded_channel_units()
            .unwrap()
            .contains_key(req.channel)
    );
    assert!(
        plan.original
            .recorded_channel_units()
            .unwrap()
            .contains_key(req.channel)
    );
    let ops = [Operation::SetVariable {
        name: "shared".into(),
        value: json!(3.),
    }];
    let err = prepare(
        &doc,
        &req,
        Some(Comparison {
            block: "PI",
            definition: None,
            ops: &ops,
        }),
    )
    .unwrap_err();
    assert_eq!(err.target_id.as_deref(), Some("REF"));
    v["parts"]["AUX"] = json!({"type":"gain","parameters":{"gain":1}});
    v["nets"]["reference"]
        .as_array_mut()
        .unwrap()
        .push(json!("AUX.in"));
    let list = candidates(&read(&v)).unwrap();
    assert!(
        list.excluded
            .iter()
            .any(|e| e.target_id.as_deref() == Some("REF"))
    );
    assert!(prepare(&read(&v), &req, None).is_err());
}

#[test]
fn comparison_requires_the_same_applied_step_but_replaces_recording_settings() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    v["variables"]["k"] = json!(1);
    v["parts"]["PI"]["parameters"]["kp"] = json!("k*0.025");
    v["simulation"]["timeStep_s"] = json!("1u");
    let ops = [Operation::SetVariable {
        name: "k".into(),
        value: json!(2),
    }];
    let edit = || Comparison {
        block: "PI",
        definition: None,
        ops: &ops,
    };
    let req = request(Kind::Resistance);
    let compare = |doc: &Document| prepare(doc, &req, Some(edit()));
    let plan = compare(&read(&v)).unwrap();
    let changed = plan.comparison.unwrap().flat_json().unwrap();
    assert_eq!(changed["parts"]["PI"]["parameters"]["kp"], 0.05);

    v["simulation"]["outputStep_s"] = json!("k*2u");
    let plan = compare(&read(&v)).unwrap();
    for copy in [plan.original, plan.comparison.unwrap()] {
        let settings = &json!(copy)["simulation"];
        assert_eq!(settings["stopTime_s"], plan.window.end_s);
        assert!(settings.get("outputStep_s").is_none());
    }

    v["simulation"]["timeStep_s"] = json!("k*1u");
    let doc = read(&v);
    let err = compare(&doc).unwrap_err();
    assert_eq!(err.code, "invalidCircuit");
    assert_eq!(err.reason, Some("comparisonTimeStep"));
    assert_eq!(err.target_id.as_deref(), Some("timeStep_s"));
    let preview = draft(&doc, &candidates(&doc).unwrap().loops[0], edit()).unwrap_err();
    assert_eq!(preview.reason, err.reason);
    assert_eq!(preview.target_id, err.target_id);
}

#[test]
fn comparison_allows_different_requests_with_the_same_applied_step() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-analog-pi.litzsim")).unwrap();
    v["variables"] = json!({"k":1});
    v["parts"]["PI"]["parameters"]["kp"] = json!("k*0.02");
    v["simulation"]["timeStep_s"] = json!("k*1u");
    let doc = read(&v);
    let changed = draft(
        &doc,
        &candidates(&doc).unwrap().loops[0],
        Comparison {
            block: "PI",
            definition: None,
            ops: &[Operation::SetVariable {
                name: "k".into(),
                value: json!(2),
            }],
        },
    )
    .unwrap();
    let before = solver::integration_step(&doc).unwrap();
    let after = solver::integration_step(&changed).unwrap();
    assert_ne!(before.requested_s, after.requested_s);
    assert_eq!(before.applied_s, after.applied_s);
}

#[test]
fn comparison_accepts_roundoff_from_subdivision_and_expression_evaluation() {
    let analog = include_str!("../../../examples/buck-analog-pi.litzsim");
    for (source, kp, interval) in [
        (analog, "k*0.01", "k/1200000"),
        (BUCK, "k*0.0125", "k/1200000/k"),
    ] {
        let mut v: Value = serde_json::from_str(source).unwrap();
        v["variables"]["k"] = json!(2);
        v["parts"]["PI"]["parameters"]["kp"] = json!(kp);
        v["simulation"]["timeStep_s"] = json!(interval);
        let doc = read(&v);
        let ops = [Operation::SetVariable {
            name: "k".into(),
            value: json!(3),
        }];
        let edit = || Comparison {
            block: "PI",
            definition: None,
            ops: &ops,
        };
        let preview = draft(&doc, &candidates(&doc).unwrap().loops[0], edit()).unwrap();
        let before = solver::integration_step(&doc).unwrap();
        let after = solver::integration_step(&preview).unwrap();
        assert_eq!(before.applied_s.next_up(), after.applied_s);
        let plan = prepare(&doc, &request(Kind::Resistance), Some(edit())).unwrap();
        assert!(plan.comparison.is_some());
    }
}

#[test]
fn comparison_rejects_the_first_step_outside_clock_roundoff() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    let step = 1e-6_f64;
    v["variables"]["k"] = json!(step);
    v["parts"]["PI"]["parameters"]["kp"] = json!("k*25000");
    v["simulation"]["timeStep_s"] = json!("k");
    let doc = read(&v);
    let choices = candidates(&doc).unwrap();
    let compare = |value: f64| {
        draft(
            &doc,
            &choices.loops[0],
            Comparison {
                block: "PI",
                definition: None,
                ops: &[Operation::SetVariable {
                    name: "k".into(),
                    value: json!(value),
                }],
            },
        )
    };
    // At 1 µs the same_clock_time relative bound falls between 8 and 9 ULPs.
    let inside = f64::from_bits(step.to_bits() + 8);
    compare(inside).unwrap();
    let error = compare(inside.next_up()).unwrap_err();
    assert_eq!(error.reason, Some("comparisonTimeStep"));
    assert_eq!(error.target_id.as_deref(), Some("timeStep_s"));
}

#[test]
fn digital_instance_keeps_clock_and_scoped_variable_edit_in_the_second_copy() {
    let source =
        Document::from_bytes(include_bytes!("subcircuits/digital-pwm-regulator.litzsim")).unwrap();
    let list = candidates(&source).unwrap();
    let path = &list.loops[0];
    assert_eq!(path.sum, "X1/ERR");
    let selection = tuning_copy::check(&source, "X1/PI_V").unwrap();
    assert_eq!(selection.sum, path.sum);
    // ZERO SOC samples at t=0. The PI reads that held sample 100 ns later.
    let mut copies = tuning_copy::preview(&source, "X1/PI_V").unwrap();
    let (channel, sample) = copies.record_sampler("VC_V").unwrap().unwrap();
    assert_eq!(channel, "X1/ZOH_V_out");
    assert_eq!(sample.schedule, Some((1e-7, 4e-6)));
    assert_eq!(selection.kp.definition.as_deref(), Some("Regulator"));
    assert_eq!(selection.kp.path, "/variables/kp");
    assert_eq!(selection.ki.path, "/parts/PI_V/parameters/ki");
    assert!(tuning_copy::check(&source, "PI_V").is_err());
    let mut overridden = json!(source);
    overridden["parts"]["X1"]["parameters"] = json!({"kp":0.08,"ki":80});
    let regulator = &mut overridden["subcircuits"]["Regulator"];
    regulator["variables"]["ki"] = json!(80);
    regulator["parts"]["PI_V"]["parameters"]["ki"] = json!("ki");
    assert_eq!(
        tuning_copy::check(&read(&overridden), "X1/PI_V")
            .unwrap()
            .kp
            .path,
        "/parts/X1/parameters/kp"
    );
    overridden["subcircuits"]["Regulator"]["parts"]["REF"]["parameters"]["value"] =
        json!("kp*62.5");
    assert_eq!(
        tuning_copy::check(&read(&overridden), "X1/PI_V")
            .unwrap_err()
            .reason,
        Some("sharedEdit")
    );
    let block = &path.compensators[0];
    assert_eq!(block.id, "X1/PI_V");
    assert!(
        block
            .targets
            .iter()
            .any(|t| t.path == "/variables/kp" && t.definition.as_deref() == Some("Regulator"))
    );
    let ops = [Operation::SetVariable {
        name: "kp".into(),
        value: json!(0.1),
    }];
    let plan = prepare(
        &source,
        &Request {
            sum: &path.sum,
            id: &path.reference,
            channel: "VC_V",
            after: 5.5,
            ..request(Kind::Reference)
        },
        Some(Comparison {
            block: &block.id,
            definition: Some("Regulator"),
            ops: &ops,
        }),
    )
    .unwrap();
    for (doc, kp) in [
        (&plan.original, 0.08),
        (plan.comparison.as_ref().unwrap(), 0.1),
    ] {
        let reopened = Document::from_bytes(&doc.to_bytes()).unwrap();
        let flat = reopened.flat_json().unwrap();
        assert_eq!(flat["parts"]["X1/PI_V"]["parameters"]["kp"], kp);
        assert_eq!(
            flat["parts"]["X1/REF"]["parameters"]["soc"]["pwm"],
            "X1/DPWM1"
        );
    }
}

#[test]
fn parallel_paths_keep_separate_choices_and_prefer_only_a_unique_injection() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    v["parts"]["REF2"] = json!({"type":"constant","parameters":{"value":2.5}});
    v["parts"]["E2"] = v["parts"]["ERR"].clone();
    v["parts"]["G"] = json!({"type":"gain","parameters":{"gain":0.01}});
    v["parts"]["ADD"] = json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
    v["nets"]["voltage_sense"]
        .as_array_mut()
        .unwrap()
        .push(json!("E2.in2"));
    v["nets"]["cmd"] = json!(["REF2.out", "E2.in1"]);
    v["nets"]["alt"] = json!(["E2.out", "G.in"]);
    v["nets"]["g"] = json!(["G.out", "ADD.in1"]);
    v["nets"]["duty"] = json!(["PI.out", "ADD.in2"]);
    v["nets"]["total"] = json!(["ADD.out", "PWM.duty"]);
    let list = candidates(&read(&v)).unwrap();
    let err = tuning_copy::check(&read(&v), "PI").unwrap_err();
    assert_eq!(err.reason, Some("ambiguousLoop"));
    assert_eq!(err.target_id.as_deref(), Some("VS"));
    assert_eq!(list.default_sum.as_deref(), Some("ERR"));
    let [first, second] = list.loops.as_slice() else {
        panic!("{list:?}")
    };
    assert_eq!((&*first.sum, &*second.sum), ("ERR", "E2"));
    for (path, block) in [(first, "PI"), (second, "G")] {
        assert_eq!(
            path.compensators
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            [block]
        );
    }
    v["nets"]["voltage_sense"] = json!(["VS.out", "Tag_vout_1.p"]);
    v["nets"]["injected"]
        .as_array_mut()
        .unwrap()
        .push(json!("E2.in2"));
    assert_eq!(candidates(&read(&v)).unwrap().default_sum, None);
}

#[test]
fn unaligned_pwm_or_invalid_load_never_produces_a_run_copy() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    let doc = read(&v);
    for after in [0., -1., f64::NAN, 10.] {
        assert!(
            prepare(
                &doc,
                &Request {
                    after,
                    ..request(Kind::Resistance)
                },
                None
            )
            .is_err()
        );
    }
    v["simulation"]["timeStep_s"] = json!(3e-7);
    assert_eq!(
        candidates(&read(&v)).unwrap_err().target_id.as_deref(),
        Some("PWM")
    );
    for (bytes, reason) in [
        (
            include_bytes!("../../../examples/clllc-current-loop.litzsim").as_slice(),
            "Variable frequency",
        ),
        (
            include_bytes!("../../../examples/pfc-stage.litzsim").as_slice(),
            "Sinusoidal",
        ),
    ] {
        let error = candidates(&Document::from_bytes(bytes).unwrap()).unwrap_err();
        assert!(error.target_id.is_some() && error.message.contains(reason));
    }
}

#[test]
fn step_reference_uses_resolved_levels_and_only_the_experiment_edge() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    v["variables"]["lo"] = json!(2.5);
    v["variables"]["hi"] = json!(3.0);
    v["variables"]["edge"] = json!(0.055);
    v["parts"]["REF"] = json!({"type":"step","parameters":{
        "stepTime_s":"edge", "before":"lo", "after":"hi"
    }});
    let source = read(&v);
    let list = candidates(&source).unwrap();
    let s = list.loops[0].default_stimulus().unwrap();
    assert_eq!((s.before, s.after), (2.5, Some(3.)));
    let mut req = request(Kind::Reference);
    req.before = Some(2.25);
    let plan = prepare(&source, &req, None).unwrap();
    assert_eq!((plan.window.before, plan.window.after), (2.25, 2.75));
    let params = json!({"stepTime_s":0.04,"before":2.25,"after":2.75});
    assert_eq!(
        plan.original.flat_json().unwrap()["parts"]["REF"]["parameters"],
        params
    );
    let load = prepare(&source, &request(Kind::Resistance), None).unwrap();
    assert_eq!(
        (load.window.before, load.window.after, load.window.band),
        (3., 3., 0.06)
    );
    let flat = load.original.flat_json().unwrap();
    assert_eq!(flat["parts"]["REF"]["type"], "step");
    assert_eq!(
        flat["parts"]["REF"]["parameters"],
        json!({"stepTime_s":0., "before":3., "after":3.})
    );
    assert_eq!(source, read(&v));

    // Hidden values are display only. The load becomes a variable resistor
    // and the reference a fresh step in the run copy, with the same result.
    let mut hidden = v.clone();
    hidden["parts"]["R1"]["showValue"] = json!(false);
    hidden["parts"]["REF"]["showValue"] = json!(false);
    let shown = read(&hidden);
    for kind in [Kind::Resistance, Kind::Reference] {
        let plain = prepare(&source, &request(kind), None).unwrap();
        let plan = prepare(&shown, &request(kind), None).unwrap();
        assert_eq!(
            plan.original.simulation_revision(),
            plain.original.simulation_revision()
        );
        if kind == Kind::Resistance {
            let flat = plan.original.flat_json().unwrap();
            assert_eq!(flat["parts"]["R1"]["type"], "variableResistor");
            assert!(flat["parts"]["R1"].get("showValue").is_none());
            let run = |doc| solver::simulate(doc, || false).unwrap();
            assert!(run(&plan.original).rows().eq(run(&plain.original).rows()));
        }
    }
    assert_eq!(shown, read(&hidden));
    assert_eq!(
        serde_json::from_slice::<Value>(&shown.to_bytes()).unwrap()["parts"]["R1"]["showValue"],
        false
    );

    v["variables"]["hi"] = json!(2.5);
    let equal = read(&v);
    let mut req = request(Kind::Reference);
    req.after = 2.5;
    assert_eq!(
        prepare(&equal, &req, None).unwrap_err().reason,
        Some("sameLevels")
    );
    req.after = 2.75;
    assert!(prepare(&equal, &req, None).is_ok());

    // Freezing a shared step during a load test would also change the other branch.
    v["parts"]["AUX"] = json!({"type":"gain","parameters":{"gain":1}});
    v["nets"]["reference"]
        .as_array_mut()
        .unwrap()
        .push(json!("AUX.in"));
    let shared = candidates(&read(&v)).unwrap();
    assert!(shared.loops.is_empty());
    assert_eq!(shared.excluded[0].reason, Some("sharedSource"));
}

#[test]
fn load_holds_the_step_value_without_losing_the_inherited_pwm_clock() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    let clock = json!({"mode":"pwm", "pwm":"PWM", "position":0.});
    v["parts"]["REF"] = json!({"type":"step", "record":{"output":true}, "parameters":{
        "stepTime_s":0.055, "before":2.5, "after":3., "sampleClock":clock
    }});
    let source = read(&v);
    let load = prepare(&source, &request(Kind::Resistance), None).unwrap();
    assert_eq!(
        (load.window.before, load.window.after, load.window.band),
        (3., 3., 0.06)
    );
    let wave = solver::simulate(&load.original, || false).unwrap();
    let column = wave
        .channels()
        .iter()
        .position(|c| c.name == "REF_out")
        .unwrap();
    assert_eq!(wave.rows().next().unwrap()[0], 0.);
    assert_eq!(wave.rows().next_back().unwrap()[0], load.window.end_s);
    assert!(wave.rows().all(|row| row[column] == 3.));

    // With no feedback sampler, REF is the only clock that PI can inherit.
    v["parts"]["ZOH_V"] = json!({"type":"gain", "parameters":{"gain":1}});
    let source = read(&v);
    let load = prepare(&source, &request(Kind::Resistance), None).unwrap();
    for doc in [&source, &load.original] {
        let drawing = serde_json::to_value(litzsim_core::layout::layout(doc).unwrap()).unwrap();
        assert_eq!(drawing["inheritedClocks"]["PI"]["state"], "sampled");
        assert_eq!(drawing["inheritedClocks"]["PI"]["clock"], clock);
    }
}

#[test]
fn tuning_copy_reuses_only_the_injection_immediately_after_the_sensor() {
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    let source = read(&v);
    let plan = tuning_copy::prepare(&source, "PI", || panic!()).unwrap();
    assert!(plan.selection.reused);
    assert_eq!(plan.selection.injection, "INJ");
    assert_eq!(plan.sweep, source);
    assert_eq!(plan.step, source);

    // Leave a different injection after the sampler. It must be passive.
    v["nets"]["voltage_sense"] = json!(["VS.out", "ZOH_V.in"]);
    v["nets"].as_object_mut().unwrap().remove("voltage_sense_2");
    v["nets"]["injected"] = json!(["ZOH_V.out", "INJ.in"]);
    v["nets"]["feedback"] = json!(["INJ.out", "ERR.in2"]);
    v["parts"]["REF"] =
        json!({"type":"step","parameters":{"stepTime_s":0.005,"before":2.5,"after":2.9}});
    let source = read(&v);
    let plan = tuning_copy::prepare(&source, "PI", || panic!()).unwrap();
    assert!(!plan.selection.reused);
    assert_eq!(plan.control.default_stimulus().unwrap().after, Some(2.9));
    assert_eq!(plan.step, source);
    let ac = &plan.selection.injection;
    let flat = plan.sweep.flat_json().unwrap();
    assert_eq!(flat["nets"][ac], json!(["VS.out", format!("{ac}.in")]));
    assert_eq!(
        flat["nets"]["voltage_sense"],
        json!([format!("{ac}.out"), "ZOH_V.in"])
    );
    assert_eq!(flat["parts"]["INJ"]["type"], "acInjection");
    assert_eq!(
        Document::from_bytes(&plan.sweep.to_bytes()).unwrap(),
        plan.sweep
    );
}

#[test]
fn tuning_copy_uses_the_settled_post_limit_command_and_preserves_the_outer_loop() {
    use tuning_copy::{Role, check, prepare};
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    let source = read(&v);
    let original = source.to_bytes();
    let outer = prepare(&source, "PI_V", || panic!()).unwrap();
    assert_eq!(outer.selection.role, Role::Outer);
    assert_eq!(outer.control.sensor, "VS");
    assert_eq!(outer.control.default_stimulus().unwrap().id, "VR1");
    assert_eq!(outer.step, source);
    assert!(outer.operating_point.is_none());
    assert_eq!(check(&source, "PI_I").unwrap().role, Role::Inner);
    let plan = prepare(&source, "PI_I", || false).unwrap();
    assert_eq!(plan.control.sum, "ERR_I");
    assert_eq!(plan.selection.sampling.unwrap()["mode"], "onCenter");
    assert_eq!(plan.selection.advisory, Some("sampledRipple"));
    let op = plan.operating_point.unwrap();
    assert!(op.saturated.is_empty());
    let stimulus = plan.control.default_stimulus().unwrap();
    assert_eq!(stimulus.before, op.value);
    let names = ["L1_A".to_owned(), "C1_V".to_owned()];
    let averages = |doc: &Document| {
        let wave = solver::simulate(doc, || false).unwrap();
        wave.measure(&names, op.from_s, op.to_s)
            .unwrap()
            .channels
            .iter()
            .map(|s| s.average.unwrap())
            .collect::<Vec<_>>()
    };
    let baseline = averages(&source);
    for (a, b) in baseline.iter().zip(averages(&plan.step)) {
        assert!((b / a - 1.).abs() < 0.02);
    }
    assert_eq!(source.to_bytes(), original);

    let mut late = v.clone();
    // Before the window but unsettled, clocked onto its first boundary,
    // inside it, one tick before stop, and at stop itself.
    for time in [0.01159, 0.011599, 0.0118, 0.01199, 0.012] {
        late["parts"]["LOAD"]["parameters"]["stepTime_s"] = json!(time);
        let e = prepare(&read(&late), "PI_I", || false).unwrap_err();
        assert_eq!(e.reason, Some("unsettledCommand"), "{time}");
        assert_eq!(e.target_id.as_deref(), Some("LOAD"));
    }

    let mut early = v.clone();
    early["simulation"]["stopTime_s"] = json!(0.005);
    let early = read(&early);
    let plan = prepare(&early, "PI_I", || false).unwrap();
    assert_eq!(plan.operating_point.unwrap().held["LOAD"], 2.5);
    for doc in [&plan.step, &plan.sweep] {
        let flat = doc.flat_json().unwrap();
        let load = &flat["parts"]["LOAD"]["parameters"];
        assert_eq!(load["sampleClock"]["pwm"], "PWM");
        assert_eq!(load["before"], 2.5);
        assert_eq!(load["after"], 2.5);
    }
    let mut extended = json!(plan.step);
    extended["simulation"]["stopTime_s"] = json!(0.04);
    let wave = solver::simulate(&read(&extended), || false).unwrap();
    let m = wave.measure(&names, 0.0396, 0.04).unwrap();
    for (s, target) in m.channels.iter().zip([2., 5.]) {
        assert!((s.average.unwrap() / target - 1.).abs() < 0.02);
    }

    // The outer PI can still demand 4, but the separate limiter delivers 2.
    v["parts"]["I_REF"]["parameters"]["max"] = json!(2.);
    let limited = prepare(&read(&v), "PI_I", || false).unwrap();
    let op = limited.operating_point.unwrap();
    assert!((op.value - 2.).abs() < 1e-9);
    assert!(op.saturated.iter().any(|id| id == "I_REF"));
    v["parts"]["I_REF"]["parameters"]["min"] = json!("-inf");
    v["parts"]["I_REF"]["parameters"]["max"] = json!("inf");
    let unlimited = prepare(&read(&v), "PI_I", || false).unwrap();
    let op = unlimited.operating_point.unwrap();
    assert!(op.value > 2.1);
    assert!(op.saturated.is_empty());
    v["simulation"]["stopTime_s"] = json!(0.001);
    let short = read(&v);
    assert!(check(&short, "PI_I").is_ok());
    assert_eq!(
        prepare(&short, "PI_I", || false).unwrap_err().reason,
        Some("unsettledCommand")
    );
}

#[test]
fn tuning_copy_checks_type2_pi_only_in_the_operating_window() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    // Add switching ripple before the PI. At 0.46 the pole hides every
    // contact. At 0.50 the PI clips only before the final 40 periods.
    v["parts"]["AC"] = json!({"type":"mathFunction","parameters":{
        "expression":"x+0.06*sin(2*pi*100000*t)","inputCount":1}});
    v["parts"]["T"] = json!({"type":"type2","parameters":{
        "gain":1,"zeroFrequency_Hz":0.01,"poleFrequency_Hz":40000,"min":0,"max":0.46}});
    v["nets"]["duty"] = json!(["PI_I.out", "AC.in1"]);
    v["nets"]["ripple"] = json!(["AC.out", "T.in"]);
    v["nets"]["post"] = json!(["T.out", "PWM.duty"]);
    for (max, expected) in [(0.46, vec!["T"]), (0.50, vec![])] {
        v["parts"]["T"]["parameters"]["max"] = json!(max);
        let plan = tuning_copy::prepare(&read(&v), "PI_I", || false).unwrap();
        assert_eq!(plan.operating_point.unwrap().saturated, expected);
    }
}

#[test]
fn tuning_copy_never_falls_back_to_another_pi() {
    for (name, id, reason) in [
        ("clllc-current-loop", "PI", "variablePwm"),
        ("pfc", "PI1", "sinusoidalSource"),
        ("pfc-dq-switch", "X1/Ud", "sinusoidalSource"),
        ("interleaved-buck", "PI", "feedbackPwm"),
    ] {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../examples/{name}.litzsim"));
        let source = Document::from_bytes(&std::fs::read(file).unwrap()).unwrap();
        let err = tuning_copy::check(&source, id).unwrap_err();
        assert_eq!(err.reason, Some(reason), "{name}");
        assert!(err.target_id.is_some());
    }
    let mut v: Value = serde_json::from_str(BUCK).unwrap();
    v["parts"]["Observer"] = v["parts"]["PI"].clone();
    v["nets"]["error"]
        .as_array_mut()
        .unwrap()
        .push(json!("Observer.in"));
    for reason in ["outsideLoop", "inactivePi"] {
        let e = tuning_copy::check(&read(&v), "Observer").unwrap_err();
        assert_eq!(e.reason, Some(reason));
        assert_eq!(e.target_id.as_deref(), Some("Observer"));
        v["parts"]["Observer"]["state"] = json!("disabled");
    }
    v["variables"]["common"] = json!(0.025);
    for id in ["Observer", "PI"] {
        v["parts"][id]["parameters"]["kp"] = json!("common");
    }
    assert_eq!(
        tuning_copy::check(&read(&v), "PI").unwrap_err().reason,
        Some("sharedEdit")
    );
}

#[test]
fn tuning_copy_checks_the_opened_graph_and_only_the_selected_sum() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    v["parts"]["LOAD"] = json!({"type":"gain","parameters":{"gain":1}});
    v["parts"]["DC"] = json!({"type":"constant","parameters":{"value":2.5}});
    v["nets"]["dc"] = json!(["DC.out", "LOAD.in"]);
    let e = tuning_copy::check(&read(&v), "PI_V").unwrap_err();
    assert_eq!(e.reason, Some("loadSource"));
    assert_eq!(e.target_id.as_deref(), Some("VR1"));

    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    v["parts"]["REF"] = json!({"type":"constant","parameters":{"value":5}});
    v["parts"]["FF"] = json!({"type":"gain","parameters":{"gain":0.05}});
    v["parts"]["ADD"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    v["nets"]["current_command"] = json!(["PI_V.out", "I_REF.in", "FF.in"]);
    v["nets"]["duty"] = json!(["PI_I.out", "ADD.in1"]);
    v["nets"]["ff"] = json!(["FF.out", "ADD.in2"]);
    v["nets"]["add"] = json!(["ADD.out", "PWM.duty"]);
    for (id, key, value) in [
        ("LOAD", "before", 5. / 3.),
        ("LOAD", "after", 5. / 3.),
        ("C1", "initialVoltage_V", 5.),
        ("L1", "initialCurrent_A", 2.85425),
        ("PI_V", "initialIntegral", 3.),
        ("PI_I", "initialIntegral", 0.2666666666666667),
    ] {
        v["parts"][id]["parameters"][key] = json!(value);
    }
    let doc = read(&v);
    for err in [
        tuning_copy::check(&doc, "PI_I").unwrap_err(),
        tuning_copy::prepare(&doc, "PI_I", || panic!("must reject before simulation")).unwrap_err(),
    ] {
        assert_eq!(err.reason, Some("outerFeedback"));
        assert_eq!(err.target_id.as_deref(), Some("PI_V"));
    }
}

#[test]
fn tuning_copy_holds_supply_and_current_steps_with_the_measured_load() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    v["parts"]["V1"] = json!({"type":"signalVoltage","parameters":{}});
    v["parts"]["Sink"] = json!({"type":"signalCurrent","parameters":{}});
    v["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("Sink.n"));
    v["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("Sink.p"));
    for (id, pin, before, after) in [
        ("Supply", "V1.in", 12., 10.),
        ("Demand", "Sink.in", 0., 0.5),
    ] {
        v["parts"][id] =
            json!({"type":"step","parameters":{"stepTime_s":0.02,"before":before,"after":after}});
        v["nets"][id] = json!([format!("{id}.out"), pin]);
    }
    let plan = tuning_copy::prepare(&read(&v), "PI_I", || false).unwrap();
    for (id, expected) in [("Supply", 12.), ("Demand", 0.)] {
        for copy in [&plan.step, &plan.sweep] {
            let flat = copy.flat_json().unwrap();
            assert_eq!(flat["parts"][id]["parameters"]["after"], expected);
        }
        let mut late = v.clone();
        late["parts"][id]["parameters"]["stepTime_s"] = json!(0.01199);
        let e = tuning_copy::prepare(&read(&late), "PI_I", || false).unwrap_err();
        assert_eq!(e.reason, Some("unsettledCommand"));
        assert_eq!(e.target_id.as_deref(), Some(id));
    }
}

#[test]
fn tuning_copy_bases_an_inner_voltage_load_stimulus_on_the_operating_load() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    v.as_object_mut().unwrap().remove("routes");
    v["parts"]["REF"] = json!({"type":"constant","parameters":{"value":5}});
    v["parts"]["VS2"] = v["parts"]["VS"].clone();
    v["nets"]["current_sample"][0] = json!("VS2.out");
    v["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS2.p"));
    v["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS2.n"));
    v["parts"]["ZOH_I"] = v["parts"]["ZOH_V"].clone();
    v["parts"]["PI_V"]["parameters"] = json!({"kp":0,"ki":0,"initialIntegral":5,"min":0,"max":10});
    v["parts"]["I_REF"]["parameters"] = json!({"min":0,"max":10});
    v["parts"]["PI_I"]["parameters"] = json!({"kp":0.025,"ki":125,"initialIntegral":5./12.,"min":0,"max":0.9,"sampleClock":{"mode":"pwm","pwm":"PWM","position":0}});
    v["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(5.);
    v["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1.85425);
    for (end, before) in [(0.005, 2.5), (0.04, 5. / 3.)] {
        v["simulation"]["stopTime_s"] = json!(end);
        let plan = tuning_copy::prepare(&read(&v), "PI_I", || false).unwrap();
        let load = plan.control.stimuli.iter().find(|s| s.id == "VR1").unwrap();
        assert_eq!((load.before, load.after), (before, Some(before / 2.)));
        let run = prepare(
            &plan.step,
            &Request {
                sum: "ERR_I",
                id: "VR1",
                channel: "C1_V",
                after: before / 2.,
                ..request(Kind::Resistance)
            },
            None,
        )
        .unwrap();
        let flat = run.original.flat_json().unwrap();
        let actual = &flat["parts"]["LOAD"]["parameters"];
        assert_eq!(actual["before"], before);
        assert_eq!(actual["after"], before / 2.);
    }
}
