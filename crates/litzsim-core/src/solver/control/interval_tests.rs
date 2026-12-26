use super::*;
use serde_json::json;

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
    c.prepare_initial(0.25, &[]).unwrap();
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
    // Stage 2 keeps the existing published result separate.
    c.run_step(&[], 1., 0.25, &[], None, None, sense).unwrap();
    assert_eq!((c.values[pi], c.values[tf]), (9., 12.75));
    assert_eq!(c.scratch.control.as_ref().unwrap().values[pi], 8.625);
}

#[test]
fn unsampled_edge_keeps_rejected_integral_and_provisional_feedback_input() {
    let circuit = json!({
        "version":33, "layout":{},
        "simulation":{"timeStep_s":0.25,"stopTime_s":0.5},
        "parts":{
            "U":{"type":"step","parameters":{"stepTime_s":0.25,"before":1,"after":0}},
            "PI":{"type":"pi","parameters":{"kp":1,"ki":1,"initialIntegral":0.9,"min":"-inf","max":2}},
            "E":{"type":"sum","parameters":{"inputs":"+-","iconShape":"round"}},
            "X":{"type":"integrator","parameters":{"initialValue":0,"min":"-inf","max":"inf"}}
        },
        "nets":{"u":["U.out","PI.in","E.in1"],"e":["E.out","X.in"],"x":["X.out","E.in2"]}
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
    let doc = doc.numeric();
    let mut c = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
        .unwrap()
        .unwrap();
    let [pi, x] = ["PI", "X"].map(|id| c.output_index(id));
    c.prepare_initial(0.25, &[]).unwrap();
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
}

#[test]
fn a_domain_error_only_on_the_unpublished_path_stays_with_the_proposal() {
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
    c.run_step(&[], 0.25, 0.25, &[], None, None, sense).unwrap();
    assert_eq!(c.values[c.output_index("I")], 0.25 * 0.75_f64.sqrt());
}
