use super::*;
use serde_json::json;

// Preparation alone does not commit the filter input or feedback history.
// Start the interval after the same zero-time capture as the solver.
fn start_interval(c: &mut Control<'_>, clocks: &[super::super::Clock<'_>]) {
    for clock in clocks {
        c.set_pwm_output(clock.output, clock.is_high(0.));
    }
    c.prepare_initial(0.25, clocks).unwrap();
    c.capture(0., 0., |_, _| unreachable!()).unwrap();
    c.finish_initial(clocks, &mut |_, _, _| unreachable!(), |_, _| unreachable!())
        .unwrap();
}

#[test]
fn only_the_tick_or_changed_level_splits_a_filter_input() {
    for kind in ["step", "comparator", "pwm", "integrated"] {
        let gate_kind = if kind == "integrated" {
            "comparator"
        } else {
            kind
        };
        let mut circuit = json!({
            "version":33,"layout":{},"simulation":{"timeStep_s":0.25,"stopTime_s":1},
            "parts":{
                "F":{"type":"transferFunction","parameters":{"numerator":[1],"denominator":[1,0]}},
                "G":{"type":gate_kind,"parameters":{}}
            },
            "nets":{"gate":["G.out","F.in"]}
        });
        if kind == "pwm" {
            circuit["parts"]["G"]["parameters"] = json!({"frequency_Hz":1,"duty":0.5});
        } else if kind == "step" {
            // The corner is earlier than the first tick. Only the clock
            // can split this endpoint, without an evaluated SOC input.
            circuit["parts"]["G"]["parameters"] = json!({
                "stepTime_s":0.375,"before":0,"after":1,
                "sampleClock":{"mode":"fixed","frequency_Hz":1,"phase_deg":180}
            });
        } else {
            circuit["parts"]["K"] = json!({"type":"constant","parameters":{"value":0.375}});
            circuit["parts"]["R"] = json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1,"finalValue":1}});
            circuit["nets"]["k"] = json!(["K.out", "G.minus"]);
            circuit["nets"]["r"] = json!(["R.out", "G.plus"]);
            if kind == "integrated" {
                circuit["parts"]["R"] =
                    json!({"type":"integrator","parameters":{"initialValue":0,"min":0,"max":1}});
                circuit["parts"]["ONE"] = json!({"type":"constant","parameters":{"value":1}});
                circuit["nets"]["one"] = json!(["ONE.out", "R.in"]);
            }
        }
        let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
        let doc = doc.numeric();
        let mut c = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
            .unwrap()
            .unwrap();
        let [gate, filter] = ["G", "F"].map(|id| c.output_index(id));
        let clocks = [super::super::Clock {
            id: "G",
            output: gate,
            pulse: super::super::Pulse {
                frequency: 1.,
                duty: 0.5,
            },
            sampled: None,
            digital: None,
        }];
        let clocks = if kind == "pwm" { &clocks[..] } else { &[] };
        start_interval(&mut c, clocks);
        let held = c.values[gate];
        for time in [0.25, 0.5] {
            let sense = |_, _| unreachable!();
            c.capture(time, 0.25, sense).unwrap();
            c.run_step(clocks, time, 0.25, &[], None, None, sense)
                .unwrap();
            if time == 0.25 {
                assert!(c.scratch.interval.is_none(), "{kind}");
            }
        }
        assert_ne!(c.values[gate], held, "{kind}");
        assert!(matches!(c.scratch.interval, Some(Ok(()))), "{kind}");
        let left = c.scratch.control.as_ref().unwrap();
        if kind == "integrated" {
            // The changed level forks after R. Replaying the prefix on
            // the copy would advance it twice and give 3/4 instead of 1/2.
            let ramp = c.output_index("R");
            assert_eq!((left.values[ramp], c.values[ramp]), (0.5, 0.5));
        }
        assert_eq!(left.values[gate], held);
        assert_eq!(left.values[filter], 0.5 * held);
        assert_eq!(c.values[filter], left.values[filter]);
    }
}

#[test]
fn sample_shares_the_left_proposal_before_the_step_is_published() {
    let circuit = json!({
        "version":33, "layout":{},
        "simulation":{"timeStep_s":0.25,"stopTime_s":1.5},
        "parts":{
            "R":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1,"finalValue":100}},
            "S":{"type":"step","parameters":{"stepTime_s":1,"before":0,"after":2}},
            "U":{"type":"sum","parameters":{"inputs":"++","iconShape":"round"}},
            "PI":{"type":"pi","parameters":{"kp":8,"ki":1,"initialIntegral":0,"min":"-inf","max":9}},
            "TF":{"type":"transferFunction","parameters":{"numerator":[4,1],"denominator":[1,0]}},
            "Z":{"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":0.5,"phase_deg":180}}}
        },
        "nets":{"r":["R.out","U.in1"],"s":["S.out","U.in2"],
            "u":["U.out","PI.in","TF.in"],"pi":["PI.out","Z.in"]}
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
    let doc = doc.numeric();
    let mut c = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
        .unwrap()
        .unwrap();
    let [u, pi, tf, z] = ["U", "PI", "TF", "Z"].map(|id| c.output_index(id));
    let sense = |_, _| unreachable!();
    start_interval(&mut c, &[]);
    for time in [0.25, 0.5, 0.75] {
        c.capture(time, 0.25, sense).unwrap();
        c.run_step(&[], time, 0.25, &[], None, None, sense).unwrap();
    }
    c.capture(1., 0.25, sense).unwrap();
    assert!(matches!(c.scratch.interval, Some(Ok(()))));
    let left = c.scratch.control.as_ref().unwrap();
    assert_eq!(left.values[u], 1.);
    assert_eq!(left.values[pi], 8.625);
    assert_eq!(c.values[z], left.values[pi]);
    // TF has no sampler. Its trapezoid still closes at u = 1.
    assert_eq!(left.values[tf], 4.5);
    let Equation::Pi {
        candidate,
        state,
        rejected,
        ..
    } = left.blocks[pi].equation
    else {
        panic!()
    };
    assert_eq!((candidate, state, rejected), (0.625, 0.625, false));
    // The right direct terms see 3, with the same left integral.
    c.run_step(&[], 1., 0.25, &[], None, None, sense).unwrap();
    assert_eq!((c.values[pi], c.values[tf]), (9., 12.5));
    assert!(matches!(
        c.blocks[pi].equation,
        Equation::Pi {
            rejected: false,
            limited: 1,
            state: 0.625,
            ..
        }
    ));
    assert_eq!(c.scratch.control.as_ref().unwrap().values[pi], 8.625);

    // Observation copies can use the allocation at the same time but
    // cannot inherit validity across a change of starting history.
    let mut trial = c.clone();
    trial.take_scratch(&mut c);
    assert!(trial.scratch.time.is_none() && trial.scratch.interval.is_none());
    trial
        .sample_inputs(1., 0.25, &mut |_, _| unreachable!())
        .unwrap();
    trial.capture(1., 0.25, sense).unwrap();
    assert!(trial.scratch.interval.is_some());
    trial.reset_trial(&c);
    assert!(trial.scratch.time.is_none() && trial.scratch.interval.is_none());
}

#[test]
fn unsampled_edge_keeps_rejected_integral_and_provisional_feedback_input() {
    let circuit = json!({
        "version":33, "layout":{},
        "simulation":{"timeStep_s":0.25,"stopTime_s":0.5},
        "parts":{
            "U":{"type":"step","parameters":{"stepTime_s":0.25,"before":1,"after":0}},
            "V":{"type":"step","parameters":{"stepTime_s":0.5,"before":0,"after":1}},
            "SUM":{"type":"sum","parameters":{"inputs":"++","iconShape":"round"}},
            "PI":{"type":"pi","parameters":{"kp":1,"ki":1,"initialIntegral":0.9,"min":"-inf","max":2}},
            "E":{"type":"sum","parameters":{"inputs":"+-","iconShape":"round"}},
            "X":{"type":"integrator","parameters":{"initialValue":0,"min":"-inf","max":"inf"}}
        },
        "nets":{"u":["U.out","SUM.in1"],"v":["V.out","SUM.in2"],
            "sum":["SUM.out","PI.in","E.in1"],"e":["E.out","X.in"],"x":["X.out","E.in2"]}
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
    let doc = doc.numeric();
    let mut c = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
        .unwrap()
        .unwrap();
    let [pi, x] = ["PI", "X"].map(|id| c.output_index(id));
    start_interval(&mut c, &[]);
    c.capture(0.25, 0.25, |_, _| unreachable!()).unwrap();
    assert!(matches!(c.scratch.interval, Some(Ok(()))));
    let left = c.scratch.control.as_ref().unwrap();
    let Equation::Pi {
        candidate,
        state,
        rejected,
        ..
    } = left.blocks[pi].equation
    else {
        panic!()
    };
    assert_eq!(
        (candidate, state, rejected, left.values[pi]),
        (1.15, 0.9, true, 2.)
    );
    // x' = 1 - x: predict 1/4, then correct to (1 + 3/4)/8.
    let cut = left.feedback[0].iter().find(|m| m.index == x).unwrap();
    assert_eq!(cut.correction_input, 0.75);
    assert_eq!(left.values[x], 0.21875);
    assert_eq!(cut.previous_input, 0.78125);
    assert_eq!(c.values[x], 0.);

    // The corrected 7/32 sees zero on the right, so its next slope is -7/32.
    c.run_step(&[], 0.25, 0.25, &[], None, None, |_, _| unreachable!())
        .unwrap();
    assert!(matches!(
        c.blocks[pi].equation,
        Equation::Pi {
            rejected: true,
            limited: 0,
            state: 0.9,
            ..
        }
    ));
    assert_eq!(c.values[pi], 0.9);
    assert_eq!(c.values[x], 7. / 32.);
    let cut = c.feedback[0].iter().find(|m| m.index == x).unwrap();
    assert_eq!(
        (cut.correction_input, cut.previous_input),
        (0.75, -7. / 32.)
    );
    c.capture(0.5, 0.25, |_, _| unreachable!()).unwrap();
    let left = c.scratch.control.as_ref().unwrap();
    // Predict 21/128, correct to 7/32 - (7/32 + 21/128)/8.
    assert_eq!(left.values[x], 175. / 1024.);
}

#[test]
fn a_left_only_domain_error_is_reported_when_publishing() {
    let circuit = json!({
        "version":33, "layout":{},
        "simulation":{"timeStep_s":0.25,"stopTime_s":0.5},
        "parts":{
            "U":{"type":"step","parameters":{"stepTime_s":0.25,"before":0,"after":1}},
            "F":{"type":"mathFunction","parameters":{"inputCount":1,"expression":"sqrt(x-t)"}},
            "I":{"type":"integrator","parameters":{"initialValue":0,"min":"-inf","max":"inf"}},
            "Z":{"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":2,"phase_deg":180}}}
        },
        "nets":{"u":["U.out","F.in1","Z.in"],"f":["F.out","I.in"]}
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
    let doc = doc.numeric();
    let mut c = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
        .unwrap()
        .unwrap();
    c.prepare_initial(0.25, &[]).unwrap();
    let sense = |_, _| unreachable!();
    c.capture(0.25, 0.25, sense).unwrap();
    assert!(matches!(c.scratch.interval, Some(Err(_))));
    assert_eq!(c.values[c.output_index("Z")], 0.);
    let error = c
        .run_step(&[], 0.25, 0.25, &[], None, None, sense)
        .unwrap_err();
    assert!(
        error
            .message
            .contains("Math function F at 0.25 s: sqrt is undefined"),
        "{error:?}"
    );
}
