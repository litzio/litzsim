use litzsim_core::{
    circuit::{Document, Operation, apply},
    solver::{Warning, simulate, simulate_with_warnings},
    waves::{self, Waveform},
};
use serde_json::{Value, json};

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn oscillator() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/integrator-oscillator.litzsim"
    ))
    .unwrap()
}

fn samples(wave: &Waveform, channel: &str) -> Vec<(f64, f64)> {
    let column = wave
        .channels()
        .iter()
        .position(|c| c.name == channel)
        .unwrap();
    let mut samples: Vec<(f64, f64)> = Vec::new();
    for row in wave.rows() {
        // Use the right value at a boundary with both limits recorded.
        match samples.last_mut() {
            Some(last) if last.0 == row[0] => last.1 = row[column],
            _ => samples.push((row[0], row[column])),
        }
    }
    samples
}

#[test]
fn oscillator_converges_at_second_order() {
    let mut errors = Vec::new();
    for h in [0.02, 0.01, 0.005] {
        let mut value = oscillator();
        value["simulation"]["timeStep_s"] = json!(h);
        let wave = simulate(&document(&value), || false).unwrap();
        let positions = samples(&wave, "Position_out");
        assert_eq!(positions[0], (0.0, 1.0));
        assert_eq!(positions.last().unwrap().0, 6.28);
        errors.push(
            positions
                .iter()
                .map(|&(t, x)| (x - t.cos()).abs())
                .fold(0.0, f64::max),
        );
    }
    println!("maximum position errors {errors:?}");
    assert!(errors[0] < 4e-4);
    for pair in errors.windows(2) {
        assert!((3.9..4.1).contains(&(pair[0] / pair[1])), "{errors:?}");
    }
}

fn first_order(state: Value) -> Value {
    json!({
        "version": 19, "layout": {},
        "simulation": {"timeStep_s": 0.01, "stopTime_s": 4.0},
        "parts": {
            "Reference": {"type": "constant", "parameters": {"value": 1}},
            "Error": {"type": "sum", "parameters": {"inputs": "+-", "iconShape": "round"}},
            "State": state,
            "TF": {"type": "transferFunction", "parameters": {"expression": "1/(s+1)"}, "record": {"output": true}}
        },
        "nets": {
            "reference": ["Reference.out", "Error.in1", "TF.in"],
            "feedback": ["State.out", "Error.in2"],
            "rate": ["Error.out", "State.in"]
        }
    })
}

#[test]
fn integrator_and_strictly_proper_transfer_feedback_match_first_order_reference() {
    for state in [
        json!({"type": "integrator", "parameters": {"initialValue": 0, "min": -10, "max": 10}, "record": {"output": true}}),
        json!({"type": "transferFunction", "parameters": {"expression": "1/s"}, "record": {"output": true}}),
    ] {
        let wave = simulate(&document(&first_order(state)), || false).unwrap();
        let output = samples(&wave, "State_out");
        let reference = samples(&wave, "TF_out");
        assert_eq!(output.len(), reference.len());
        let error = output
            .iter()
            .zip(reference)
            .map(|(&(t, actual), (t_ref, expected))| {
                assert_eq!(t, t_ref);
                (actual - expected).abs()
            })
            .fold(0.0, f64::max);
        println!("maximum error from the standalone transfer function {error:.9e}");
        assert!(error < 1e-5);
    }
}

#[test]
fn direct_feedthrough_cycles_inside_a_state_component_are_rejected() {
    for direct in [
        json!({"type": "pi", "parameters": {"kp": 1, "ki": 1, "initialIntegral": 0, "min": -10, "max": 10}}),
        json!({"type": "transferFunction", "parameters": {"expression": "(s+2)/(s+1)"}}),
    ] {
        let mut value = first_order(
            json!({"type": "integrator", "parameters": {"initialValue": 0, "min": -10, "max": 10}}),
        );
        value["parts"]["Direct"] = direct;
        value["parts"]["Error"]["parameters"]["inputs"] = json!("+--");
        value["nets"]["rate"] = json!(["Error.out", "State.in", "Direct.in"]);
        value["nets"]["direct"] = json!(["Direct.out", "Error.in3"]);
        let error = simulate(&document(&value), || false).unwrap_err();
        assert_eq!(error.message, "Algebraic loop: Direct, Error");
    }
}

#[test]
fn clocked_and_switching_blocks_in_a_continuous_component_are_rejected() {
    let mut clocked = oscillator();
    clocked["parts"]["Position"]["parameters"]["sampleClock"] =
        json!({"mode": "fixed", "frequency_Hz": 100.0, "phase_deg": 0.0});
    let error = simulate(&document(&clocked), || false).unwrap_err();
    assert!(
        error.message.contains("at Position requires unclocked"),
        "{error:?}"
    );

    let mut switched = oscillator();
    switched["parts"]["Zero"] = json!({"type": "constant", "parameters": {"value": 0}});
    switched["parts"]["Acceleration"] = json!({"type": "comparator", "parameters": {}});
    switched["nets"]["position"] = json!(["Position.out", "Acceleration.plus"]);
    switched["nets"]["threshold"] = json!(["Zero.out", "Acceleration.minus"]);
    let error = simulate(&document(&switched), || false).unwrap_err();
    assert!(
        error
            .message
            .contains("at Acceleration does not support switching"),
        "{error:?}"
    );
}

/// The clock hint names the loop exactly when the solver runs it as one.
#[test]
fn clock_hints_report_feedback_only_for_loops_the_solver_runs() {
    let state = |value: &Value, id: &str| {
        let sheet = document(value);
        let drawing = serde_json::to_value(litzsim_core::layout::layout(&sheet).unwrap()).unwrap();
        drawing["inheritedClocks"][id]["state"].clone()
    };
    let integrator =
        json!({"type": "integrator", "parameters": {"initialValue": 0, "min": -10, "max": 10}});
    let pi = json!({"type": "pi", "parameters": {"kp": 1, "ki": 1, "initialIntegral": 0, "min": -10, "max": 10}});
    let clock = json!({"mode": "fixed", "frequency_Hz": 100.0, "phase_deg": 0.0});

    // A PI joins the loop when another block holds its state. "After" only reads the loop.
    let mut running = first_order(integrator.clone());
    running["parts"]["Drive"] = pi.clone();
    running["parts"]["After"] = integrator.clone();
    running["nets"]["rate"] = json!(["Error.out", "Drive.in"]);
    running["nets"]["drive"] = json!(["Drive.out", "State.in"]);
    running["nets"]["feedback"] = json!(["State.out", "Error.in2", "After.in"]);
    simulate(&document(&running), || false).unwrap();
    assert_eq!(state(&running, "State"), "feedback");
    assert_eq!(state(&running, "Drive"), "feedback");
    assert_eq!(state(&running, "After"), "continuous");

    // Inside a definition the loop takes its reference from a port.
    let source = document(&running);
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "createSubcircuit", "ids": ["Error", "Drive", "State"], "name": "Loop"}
    ]))
    .unwrap();
    let folded = apply(&source, &source.revision(), &ops).unwrap().document;
    let body = folded.scoped("Loop").unwrap();
    let drawing = serde_json::to_value(litzsim_core::layout::layout(&body).unwrap()).unwrap();
    for id in ["State", "Drive"] {
        assert_eq!(
            drawing["inheritedClocks"][id],
            json!({"state":"definitionOnly","update":{"state":"feedback"}})
        );
    }

    // A filter stops the port clock but still participates in an outer loop.
    let mut isolated = running.clone();
    isolated["nets"]["reference"] = json!(["Reference.out", "TF.in"]);
    isolated["nets"]["filtered"] = json!(["TF.out", "Error.in1"]);
    let source = document(&isolated);
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "createSubcircuit", "ids": ["TF", "Error", "Drive", "State"], "name": "Filtered"}
    ]))
    .unwrap();
    let folded = apply(&source, &source.revision(), &ops).unwrap().document;
    let body = folded.scoped("Filtered").unwrap();
    let drawing = serde_json::to_value(litzsim_core::layout::layout(&body).unwrap()).unwrap();
    assert_eq!(
        drawing["inheritedClocks"]["State"],
        json!({"state":"definitionOnly","update":{"state":"feedback"}})
    );
    let mut sampled = isolated.clone();
    sampled["parts"]["Error"] = json!({"type":"gain","parameters":{"gain":1}});
    sampled["nets"]["filtered"] = json!(["TF.out", "Error.in"]);
    sampled["nets"].as_object_mut().unwrap().remove("feedback");
    sampled["nets"]["out"] = json!(["State.out", "After.in"]);
    sampled["parts"]["TF"] = json!({"type":"sampler","parameters":{"soc":clock}});
    let source = document(&sampled);
    let folded = apply(&source, &source.revision(), &ops).unwrap().document;
    let body = folded.scoped("Filtered").unwrap();
    let drawing = serde_json::to_value(litzsim_core::layout::layout(&body).unwrap()).unwrap();
    assert_eq!(drawing["inheritedClocks"]["State"]["state"], "sampled");

    let mut held = running.clone();
    held["parts"]["State"] =
        json!({"type": "transferFunction", "parameters": {"expression": "1/(s+1)"}});
    simulate(&document(&held), || false).unwrap();
    assert_eq!(state(&held, "Drive"), "feedback");

    let mut direct = running.clone();
    direct["parts"]["State"] =
        json!({"type": "transferFunction", "parameters": {"expression": "(s+2)/(s+1)"}});
    let mut clocked_input = running.clone();
    clocked_input["parts"]["Reference"] = json!({"type": "step", "parameters": {
        "before": 0, "after": 1, "stepTime_s": 1, "sampleClock": clock
    }});
    let mut clocked_member = running.clone();
    clocked_member["parts"]["State"]["parameters"]["sampleClock"] = clock;
    let mut open = running.clone();
    open["nets"].as_object_mut().unwrap().remove("reference");
    let mut disabled = running.clone();
    disabled["version"] = json!(31);
    disabled["parts"]["State"]["state"] = json!("disabled");
    let mut switching = running.clone();
    switching["parts"]["Error"] = json!({"type": "comparator", "parameters": {}});
    switching["nets"]["reference"] = json!(["Reference.out", "Error.plus", "TF.in"]);
    switching["nets"]["feedback"] = json!(["State.out", "Error.minus", "After.in"]);
    for (name, refused, reason) in [
        ("direct", direct, "Algebraic loop"),
        ("clocked input", clocked_input, "requires unclocked"),
        ("clocked member", clocked_member, "requires unclocked"),
        ("open", open, "Unconnected signal input"),
        ("disabled", disabled, "without a signal driver"),
        ("switching", switching, "does not support switching"),
    ] {
        let error = simulate(&document(&refused), || false).unwrap_err();
        assert!(error.message.contains(reason), "{name}: {error:?}");
        let expected = match name {
            "direct" => json!("algebraicLoop"),
            "clocked input" | "clocked member" => json!("clockedFeedback"),
            "open" => json!("unresolved"),
            "disabled" => json!("inactiveDriver"),
            _ => Value::Null,
        };
        for id in ["Drive", "After"] {
            assert_eq!(state(&refused, id), expected, "{name} {id}");
        }
    }
}

/// Part states and open paths outside the loop count as they do in a run.
#[test]
fn clock_hints_follow_part_states_and_the_paths_into_the_loop() {
    let clocks = |value: &Value| {
        let sheet = document(value);
        let drawing = serde_json::to_value(litzsim_core::layout::layout(&sheet).unwrap()).unwrap();
        drawing["inheritedClocks"].clone()
    };
    let refusal = |value: &Value| simulate(&document(value), || false).unwrap_err().message;

    let mut pll: Value =
        serde_json::from_str(include_str!("../../../examples/sogi-pll.litzsim")).unwrap();
    pll["simulation"]["stopTime_s"] = json!(1e-4);
    assert_eq!(clocks(&pll)["V1"]["state"], "feedback");
    let mut disabled = pll.clone();
    disabled["parts"]["U"]["state"] = json!("disabled");
    assert_eq!(
        refusal(&disabled),
        "Disabled part U leaves ERR.in1 without a signal driver"
    );
    assert_eq!(
        clocks(&disabled)["V1"],
        json!({"state":"inactiveDriver","driver":"U","pin":"ERR.in1"})
    );
    let mut open = pll;
    open["parts"]["Open"] = json!({"type": "gain", "parameters": {"gain": 1}});
    open["nets"]["v"] = json!(["Open.out", "ERR.in1"]);
    assert!(refusal(&open).contains("Unconnected signal input Open.in"));
    assert_eq!(
        clocks(&open)["V1"],
        json!({"state":"unresolved","pin":"Open.in"})
    );

    // The run joins a bypassed integrator through. The other one still holds the loop.
    let mut passed = oscillator();
    passed["parts"]["Velocity"]["state"] = json!("bypassed");
    let wave = simulate(&document(&passed), || false).unwrap();
    assert!(wave.channels().iter().all(|c| c.name != "Velocity_out"));
    assert_eq!(clocks(&passed), json!({"Position": {"state": "feedback"}}));
    passed["parts"]["Position"]["state"] = json!("bypassed");
    assert!(refusal(&passed).contains("Algebraic loop"));
    assert_eq!(clocks(&passed), Value::Null);

    // A transfer function stops the sampler's clock on its way into the loop,
    // but not an open input or a missing PWM behind that sampler.
    let mut filtered = first_order(
        json!({"type": "integrator", "parameters": {"initialValue": 0, "min": -10, "max": 10}}),
    );
    filtered["version"] = json!(31);
    filtered["parts"]["Clock"] =
        json!({"type": "pwm", "parameters": {"frequency_Hz": 10, "duty": 0.5}});
    filtered["parts"]["Hold"] = json!({"type": "sampler", "parameters": {
        "soc": {"mode": "pwm", "pwm": "Clock", "position": 0}
    }});
    filtered["nets"]["reference"] = json!(["Reference.out", "Hold.in"]);
    filtered["nets"]["held"] = json!(["Hold.out", "TF.in"]);
    filtered["nets"]["filtered"] = json!(["TF.out", "Error.in1"]);
    simulate(&document(&filtered), || false).unwrap();
    assert_eq!(clocks(&filtered)["State"]["state"], "feedback");
    for (id, reason) in [
        ("Reference", "Disabled part Reference leaves Hold.in"),
        ("Clock", "Disabled part Clock provides the sample clock"),
    ] {
        let mut broken = filtered.clone();
        broken["parts"][id]["state"] = json!("disabled");
        assert!(refusal(&broken).contains(reason), "{id}");
        if id == "Reference" {
            assert_eq!(
                clocks(&broken)["State"],
                json!({"state":"inactiveDriver","driver":"Reference","pin":"Hold.in"})
            );
        } else {
            assert_eq!(clocks(&broken), Value::Null, "{id}");
        }
    }
    // Without the filter the clock reaches the loop.
    let mut clocked = filtered.clone();
    clocked["parts"]["TF"]["state"] = json!("bypassed");
    assert!(refusal(&clocked).contains("requires unclocked"));
    assert_eq!(
        clocks(&clocked)["State"],
        json!({"state":"clockedFeedback","blocks":["Error","State"],"source":"Hold"})
    );
    // A bypassed sampler passes no clock on.
    clocked["parts"]["Hold"]["state"] = json!("bypassed");
    simulate(&document(&clocked), || false).unwrap();
    assert_eq!(clocks(&clocked)["State"]["state"], "feedback");

    // The same sampler ahead of an integrator outside any loop.
    let mut direct = clocked;
    direct["nets"]["feedback"] = json!(["Reference.out", "Error.in2", "Hold.in"]);
    direct["nets"].as_object_mut().unwrap().remove("reference");
    assert_eq!(clocks(&direct)["State"]["state"], "continuous");
    direct["parts"]["Hold"]
        .as_object_mut()
        .unwrap()
        .remove("state");
    assert_eq!(clocks(&direct)["State"]["state"], "sampled");

    let mut missing = direct.clone();
    missing["parts"]["Reference"]["state"] = json!("disabled");
    assert_eq!(clocks(&missing)["State"]["state"], "inactiveDriver");

    // A disabled instance remains closed for execution. Bypasses join nets
    // before the diagnostic chooses the driver and its consumer.
    let mut chain = json!({
        "version":34,"layout":{},"simulation":{"timeStep_s":0.001,"stopTime_s":0.02},
        "parts":{"R":{"type":"constant","parameters":{"value":2}},
            "K":{"type":"gain","parameters":{"gain":2}},
            "I":{"type":"integrator","parameters":{"initialValue":0,"min":-10,"max":10},"record":{"output":true}}},
        "nets":{"u":["R.out","K.in"],"y":["K.out","I.in"]}
    });
    let source = document(&chain);
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op":"createSubcircuit","ids":["K"],"name":"Inner"},
        {"op":"createSubcircuit","ids":["X1"],"name":"Outer"}
    ]))
    .unwrap();
    let folded = apply(&source, &source.revision(), &ops).unwrap().document;
    let mut nested: Value = serde_json::from_slice(&folded.to_bytes()).unwrap();
    let check_driver = |value: &Value, driver: &str| {
        let error = simulate(&document(value), || false).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some(driver));
        let hints = clocks(value);
        assert_eq!(hints["I"]["driver"], driver);
        assert_eq!(hints["I"]["pin"], error.related_ids[0]);
    };
    let outer = nested["parts"]
        .as_object()
        .unwrap()
        .keys()
        .find(|key| key.starts_with('X'))
        .unwrap()
        .clone();
    nested["subcircuits"]["Outer"]["parts"]["X1"]["state"] = json!("disabled");
    check_driver(&nested, &format!("{outer}/X1"));
    nested["parts"][&outer]["state"] = json!("disabled");
    check_driver(&nested, &outer);
    chain["parts"]["K"]["state"] = json!("bypassed");
    chain["parts"]["R"]["state"] = json!("disabled");
    check_driver(&chain, "R");
    chain["parts"]["R"].as_object_mut().unwrap().remove("state");
    simulate(&document(&chain), || false).unwrap();
    chain["nets"].as_object_mut().unwrap().remove("u");
    check_driver(&chain, "K");
    assert_eq!(clocks(&chain)["I"]["bypassed"], true);

    let mut two = direct.clone();
    for id in ["A", "B"] {
        two["parts"][id] = json!({"type":"gain","parameters":{"gain":1}});
    }
    two["nets"]["feedback"] = json!(["A.out", "Error.in2"]);
    two["nets"]["reference"] = json!(["B.out", "Hold.in"]);
    assert!(refusal(&two).contains("Unconnected signal input A.in"));
    assert_eq!(clocks(&two)["State"]["pin"], "A.in");

    // Even a known sampler clock cannot supply the missing second input.
    direct["nets"]["feedback"] = json!(["Reference.out", "Hold.in"]);
    assert!(refusal(&direct).contains("Unconnected signal input Error.in2"));
    assert_eq!(
        clocks(&direct)["State"],
        json!({"state": "unresolved", "pin": "Error.in2"})
    );
    direct["nets"]["feedback"] = json!(["Reference.out", "Error.in2"]);
    assert_eq!(
        clocks(&direct)["State"],
        json!({"state": "unresolved", "pin": "Hold.in"})
    );
}

#[test]
fn formula_failure_in_the_prediction_reports_the_block_and_time() {
    let mut value = json!({
        "version": 19, "layout": {},
        "simulation": {"timeStep_s": 1, "stopTime_s": 2},
        "parts": {
            "Rate": {"type": "mathFunction", "parameters": {"inputCount": 1, "expression": "1/x-2"}},
            "State": {"type": "integrator", "parameters": {"initialValue": 1, "min": -10, "max": 10}, "record": {"output": true}}
        },
        "nets": {"state": ["State.out", "Rate.in1"], "rate": ["Rate.out", "State.in"]}
    });
    // Only the predictor divides by zero. Its zero rate corrects the state to 0.5.
    let (wave, warnings) =
        litzsim_core::solver::simulate_with_warnings(&document(&value), |_| false).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(
        samples(&wave, "State_out"),
        [(0.0, 1.0), (1.0, 0.5), (2.0, 0.5)]
    );

    value["parts"]["Rate"]["parameters"]["expression"] = json!("sqrt(x-1)-1");
    let error = simulate(&document(&value), || false).unwrap_err();
    assert!(
        error.message.contains("Rate") && error.message.contains("at 1 s"),
        "{error:?}"
    );
    assert!(error.message.contains("sqrt is undefined"), "{error:?}");
}

#[test]
fn pwm_edge_splits_the_continuous_state_step() {
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/square-wave-rc.litzsim")).unwrap();
    let oscillator = oscillator();
    for field in ["parts", "nets", "layout"] {
        circuit[field]
            .as_object_mut()
            .unwrap()
            .extend(oscillator[field].as_object().unwrap().clone());
    }
    circuit["parts"]["PWM1"]["parameters"]["frequency_Hz"] = json!(10);
    circuit["parts"]["PWM1"]["parameters"]["duty"] = json!(0.25);
    circuit["simulation"] = json!({"timeStep_s": 0.02, "stopTime_s": 0.04});
    let wave = simulate(&document(&circuit), || false).unwrap();
    let positions = samples(&wave, "Position_out");
    let velocities = samples(&wave, "Velocity_out");
    let (mut x, mut v, mut last) = (1.0, 0.0, 0.0);
    assert_eq!(positions.len(), 4);
    for ((time, position), (_, velocity)) in positions.into_iter().zip(velocities) {
        let h = time - last;
        (x, v) = (x + h * (v - h * x / 2.0), v - h * (x + h * v / 2.0));
        assert!((position - x).abs() < 1e-14 && (velocity - v).abs() < 1e-14);
        last = time;
    }
}

#[test]
fn signal_voltage_and_sensor_use_the_left_electrical_solution() {
    let value = json!({
        "version": 19, "layout": {},
        "simulation": {"timeStep_s": 0.1, "stopTime_s": 0.2},
        "parts": {
            "State": {"type": "integrator", "parameters": {"initialValue": 1, "min": -10, "max": 10}, "record": {"output": true}},
            "Rate": {"type": "sum", "parameters": {"inputs": "--", "iconShape": "round"}},
            "Drive": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
            "Sensor": {"type": "voltageSensor", "parameters": {"gain": 1}, "record": {"output": true}},
            "Ground": {"type": "ground", "parameters": {}},
            "Load": {"type": "resistor", "parameters": {"resistance_ohm": 1}}
        },
        "nets": {
            "u": ["State.out", "Rate.in1", "Drive.in"],
            "rate": ["Rate.out", "State.in"],
            "measured": ["Sensor.out", "Rate.in2"],
            "top": ["Drive.p", "Sensor.p", "Load.p"],
            "bottom": ["Drive.n", "Sensor.n", "Load.n", "Ground.ref"]
        }
    });
    let wave = simulate(&document(&value), || false).unwrap();
    let x = samples(&wave, "State_out");
    let sensed = samples(&wave, "Sensor_out");
    let voltage = samples(&wave, "Drive_V");
    // The integrator drives 1 V even before the first sensor read.
    // At zero, x' = -x - sensed = -2, so the predictor gives 0.8.
    assert_eq!(sensed[0], (0.0, 1.0));
    assert_eq!(voltage[0], (0.0, 1.0));
    // With 1 V still held, the predicted derivative is -0.8 - 1.
    // The trapezoidal correction gives 1 + 0.1 * (-2 - 1.8) / 2.
    assert_eq!(sensed[1], (0.1, 1.0));
    assert!((x[1].1 - 0.81).abs() < 1e-14, "{x:?}");
    // The source stays continuous at the boundary and reaches the new
    // command at the next grid time, where the sensor reads it.
    assert_eq!(voltage[1], (0.1, 1.0));
    assert_eq!(voltage[2], (0.2, x[1].1));
    assert_eq!(sensed[2].1, x[1].1);
}
#[test]
fn wrapping_integrator_handles_both_edges_and_clocked_steps() {
    let clock = json!({"mode":"fixed","frequency_Hz":4,"phase_deg":0});
    let mut file = json!({
        "version":27, "layout":{}, "simulation":{"timeStep_s":0.125,"stopTime_s":0.5},
        "parts":{
            "X":{"type":"constant","parameters":{"value":18}},
            "I":{"type":"integrator","parameters":{"initialValue":-5.5,"min":-1,"max":1,"limitMode":"wrap"},"record":{"output":true}}
        }, "nets":{"x":["X.out","I.in"]}
    });
    let output = |file: &Value| samples(&simulate(&document(file), || false).unwrap(), "I_out");
    assert_eq!(
        output(&file),
        [
            (0., 0.5),
            (0.125, 0.75),
            (0.25, -1.),
            (0.375, -0.75),
            (0.5, -0.5)
        ]
    );
    file["parts"]["I"]["parameters"]["sampleClock"] = clock;
    file["parts"]["X"]["parameters"]["value"] = json!(-18);
    assert_eq!(
        output(&file),
        [
            (0., 0.),
            (0.125, 0.),
            (0.25, -0.5),
            (0.375, -0.5),
            (0.5, -1.)
        ]
    );
    for max in [-1., -2.] {
        file["parts"]["I"]["parameters"]["max"] = json!(max);
        let err = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap_err();
        assert!(err.message.contains("min < max"));
    }
}

#[test]
fn correction_uses_wrapped_prediction_but_starts_from_accepted_state() {
    // x' = 1.5 - 4x. Euler predicts 1.5 -> 0.5, so the second slope
    // is -0.5 and the corrected value from zero is 0.5 without wrapping.
    let mut file = first_order(
        json!({"type":"integrator","parameters":{"initialValue":0,"min":0,"max":1,"limitMode":"wrap"},"record":{"output":true}}),
    );
    file["simulation"] = json!({"timeStep_s":1,"stopTime_s":1});
    file["parts"]["Reference"]["parameters"]["value"] = json!(1.5);
    file["parts"]["Gain"] = json!({"type":"gain","parameters":{"gain":4}});
    file["nets"]["feedback"] = json!(["State.out", "Gain.in"]);
    file["nets"]["scaled"] = json!(["Gain.out", "Error.in2"]);
    let wave = simulate(&document(&file), || false).unwrap();
    assert_eq!(samples(&wave, "State_out"), [(0., 0.), (1., 0.5)]);
}

#[test]
fn pll_angle_and_periodic_outputs_match_unbounded_phase() {
    let mut file: Value =
        serde_json::from_str(include_str!("../../../examples/sogi-pll.litzsim")).unwrap();
    for id in ["SINB", "COSB"] {
        file["parts"][id]["record"] = json!({"output":true});
    }
    file["parts"]["Park"] =
        json!({"type":"alphaBetaToDq","parameters":{"alignment":"cos"},"record":{"output":true}});
    for (net, pin) in [("al", "alpha"), ("be", "beta"), ("th", "theta")] {
        file["nets"][net]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("Park.{pin}")));
    }
    let wrapped = simulate(&document(&file), || false).unwrap();
    file["parts"]["TH"]["parameters"] = json!({"initialValue":0,"min":-1e9,"max":1e9});
    let reference = simulate(&document(&file), || false).unwrap();
    for name in ["TH_out", "SINB_out", "COSB_out", "Park_d", "Park_q"] {
        let actual = samples(&wrapped, name);
        let expected = samples(&reference, name);
        assert_eq!(actual.len(), expected.len());
        let mut peak: f64 = 0.;
        for ((t, a), (u, b)) in actual.into_iter().zip(expected) {
            assert_eq!(t, u);
            let err = if name == "TH_out" {
                let tau = std::f64::consts::TAU;
                assert!((0.0..tau).contains(&a));
                let delta = (a - b).rem_euclid(tau);
                delta.min(tau - delta)
            } else {
                (a - b).abs()
            };
            peak = peak.max(err);
        }
        println!("{name}: {peak:e}");
        assert!(peak < 1e-8);
    }
}

/// Continuous prediction and correction, clocked updates and anti-windup.
#[test]
fn unlimited_limits_run_exactly_like_limits_out_of_reach() {
    let clock = json!({"mode":"fixed","frequency_Hz":100,"phase_deg":0});
    for clocked in [false, true] {
        let mut file = first_order(json!({
            "type":"integrator","parameters":{"initialValue":0},"record":{"output":true}
        }));
        file["parts"]["Drive"] = json!({
            "type":"pi","parameters":{"kp":0.5,"ki":3,"initialIntegral":0.1},"record":{"output":true}
        });
        file["parts"]["Limit"] = json!({"type":"limiter","parameters":{},"record":{"output":true}});
        file["nets"]["reference"] = json!(["Reference.out", "Drive.in"]);
        file["nets"]["drive"] = json!(["Drive.out", "Limit.in"]);
        file["nets"]["limited"] = json!(["Limit.out", "Error.in1", "TF.in"]);
        if clocked {
            // A continuous loop takes no clocked input, so the integrator runs open.
            file["parts"]["Drive"]["parameters"]["sampleClock"] = clock.clone();
            file["parts"].as_object_mut().unwrap().remove("Error");
            let nets = file["nets"].as_object_mut().unwrap();
            nets.remove("feedback");
            nets.remove("rate");
            nets.insert("limited".into(), json!(["Limit.out", "State.in", "TF.in"]));
        }
        let mut run = |min: Value, max: Value| {
            for id in ["State", "Drive", "Limit"] {
                file["parts"][id]["parameters"]["min"] = min.clone();
                file["parts"][id]["parameters"]["max"] = max.clone();
            }
            simulate(&document(&file), || false).unwrap()
        };
        let mut check = |unlimited: [Value; 2], distant: [Value; 2]| {
            let [min, max] = unlimited;
            let actual = run(min, max);
            let [min, max] = distant;
            let expected = run(min, max);
            assert_eq!(actual.rows().len(), expected.rows().len());
            for (a, b) in actual.rows().zip(expected.rows()) {
                assert!(a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()));
            }
            assert!(actual.rows().flatten().all(|value| value.is_finite()));
        };
        check([json!("-inf"), json!("inf")], [json!(-1e9), json!(1e9)]);
        // The other side still limits: the ramping PI stops at 0.8.
        check([json!("-inf"), json!(0.8)], [json!(-1e9), json!(0.8)]);
    }
}

fn chatter(value: &Value) -> (Waveform, Vec<Warning>) {
    let (wave, mut warnings) = simulate_with_warnings(&document(value), |_| false).unwrap();
    warnings.retain(|w| w.code == "comparatorChatter");
    (wave, warnings)
}

fn bang_bang_buck() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/comparator-chatter.litzsim"
    ))
    .unwrap()
}

/// The current reaches the 5 A reference at 6.93 us. The stop time leaves more
/// than 5,000 edges in each of two steps. (#987)
#[test]
fn comparator_feedback_without_hysteresis_warns_once_with_the_block_path() {
    let mut flat = bang_bang_buck();
    flat["simulation"]["stopTime_s"] = json!(7.1e-6);
    let mut nested = flat.clone();
    let parts = nested["parts"].as_object_mut().unwrap();
    let comparator = parts.remove("CMP").unwrap();
    parts.insert(
        "X1".into(),
        json!({"type": "subcircuit", "definition": "Trip", "parameters": {}}),
    );
    nested["layout"].as_object_mut().unwrap().remove("CMP");
    nested["nets"]["feedback"] = json!(["CS.out", "X1.minus"]);
    nested["nets"]["reference"] = json!(["REF.out", "X1.plus"]);
    nested["nets"]["gate"] = json!(["X1.out", "Q1.g"]);
    nested["subcircuits"]["Trip"] = json!({
        "parts": {
            "plus": {"type": "inputPort", "parameters": {"side": "left"}},
            "minus": {"type": "inputPort", "parameters": {"side": "left"}},
            "CMP": comparator,
            "out": {"type": "outputPort", "parameters": {"side": "right"}}
        },
        "nets": {"a": ["plus.p", "CMP.plus"], "b": ["minus.p", "CMP.minus"], "c": ["CMP.out", "out.p"]},
        "layout": {"plus": {"x": 0, "y": 0}, "minus": {"x": 0, "y": 4},
            "CMP": {"x": 4, "y": 1}, "out": {"x": 10, "y": 1}}
    });
    for (circuit, id) in [(&flat, "CMP"), (&nested, "X1/CMP")] {
        let (wave, warnings) = chatter(circuit);
        let output = samples(&wave, &format!("{id}_out"));
        for step in [6e-6..7e-6, 7e-6..7.1e-6] {
            let edges = output
                .windows(2)
                .filter(|pair| step.contains(&pair[1].0) && pair[0].1 != pair[1].1)
                .count();
            assert!(edges > 5_000, "{id}: {edges} edges in {step:?}");
        }
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].part_ids, [id]);
        assert!(warnings[0].message.starts_with(&format!(
            "Comparator {id} switched 5000 times within one time step at 6.9"
        )));
    }
}

/// A comparator that only follows another one changes with it and has no
/// crossing of its own, both on the gate path and where it is only recorded.
#[test]
fn comparators_that_follow_a_chattering_one_also_warn_once() {
    let mut follower = bang_bang_buck();
    follower["simulation"]["stopTime_s"] = json!(7.1e-6);
    let comparator = json!({"type": "comparator", "parameters": {}, "record": {"output": true}});
    follower["parts"]["BUF"] = comparator.clone();
    follower["parts"]["MID"] = json!({"type": "constant", "parameters": {"value": 0.5}});
    follower["nets"]["gate"] = json!(["CMP.out", "BUF.plus"]);
    follower["nets"]["half"] = json!(["MID.out", "BUF.minus"]);
    follower["nets"]["drive"] = json!(["BUF.out", "Q1.g"]);

    let mut recorded = follower.clone();
    recorded["parts"]["MON"] = comparator;
    recorded["nets"]["feedback"] = json!(["CS.out", "CMP.minus", "MON.minus"]);
    recorded["nets"]["reference"] = json!(["REF.out", "CMP.plus", "MON.plus"]);
    recorded["nets"]["gate"] = json!(["CMP.out", "Q1.g"]);
    recorded["nets"]["monitor"] = json!(["MON.out", "BUF.plus"]);
    recorded["nets"].as_object_mut().unwrap().remove("drive");

    for (circuit, driver, ids) in [
        (&follower, "CMP_out", &["BUF", "CMP"][..]),
        (&recorded, "MON_out", &["BUF", "CMP", "MON"]),
    ] {
        let (wave, warnings) = chatter(circuit);
        assert!(samples(&wave, "BUF_out") == samples(&wave, driver));
        let mut warned: Vec<_> = warnings.iter().flat_map(|w| &w.part_ids).collect();
        warned.sort();
        assert_eq!(warned, ids);

        // The holder of a streamed waveform hears each of them once.
        let file = std::env::temp_dir().join(format!("litzsim-notices-{}", std::process::id()));
        let document = document(circuit);
        let (notices, error) = waves::stream_staged(&file, |handle: &waves::StreamHandle| {
            simulate_with_warnings(&document, |_| false).unwrap();
            handle.take_notices()
        });
        assert!(error.is_none());
        // The file exists only if the rows filled a batch.
        let _ = std::fs::remove_file(&file);
        assert_eq!(notices.len(), ids.len());
    }
}

/// Fast switching that the user asked for, with steps much longer than the
/// switching period: a Schmitt trigger and a recorded comparator PWM.
#[test]
fn comparators_faster_than_the_time_step_do_not_warn() {
    let mut hysteretic = bang_bang_buck();
    hysteretic["simulation"] = json!({"timeStep_s": 50e-6, "stopTime_s": 200e-6});
    // The output level moves the 5 A reference by +-0.05 A.
    hysteretic["parts"]["Level"] = json!({"type": "signalVoltage", "parameters": {"gain": 1}});
    hysteretic["parts"]["Bleed"] =
        json!({"type": "resistor", "parameters": {"resistance_ohm": 1000}});
    hysteretic["parts"]["Band"] = json!({"type": "voltageSensor", "parameters": {"gain": 0.1}});
    hysteretic["parts"]["REF"]["parameters"]["value"] = json!(4.95);
    hysteretic["parts"]["Trip"] =
        json!({"type": "sum", "parameters": {"inputs": "++", "iconShape": "round"}});
    let nets = &mut hysteretic["nets"];
    nets["reference"] = json!(["REF.out", "Trip.in1"]);
    nets["band"] = json!(["Band.out", "Trip.in2"]);
    nets["trip"] = json!(["Trip.out", "CMP.plus"]);
    nets["gate"] = json!(["CMP.out", "Q1.g", "Level.in"]);
    nets["level"] = json!(["Level.p", "Bleed.p", "Band.p"]);
    let ground = nets["ground"].as_array_mut().unwrap();
    ground.extend(["Level.n", "Bleed.n", "Band.n"].map(|pin| json!(pin)));

    let mut recorded = bang_bang_buck();
    recorded["simulation"] = json!({"timeStep_s": 50e-6, "stopTime_s": 200e-6});
    recorded["parts"]["Carrier"] = json!({"type": "carrier", "parameters": {
        "amplitude_pp": 10, "offset": 5, "frequency_Hz": 1e6, "phase_deg": 0, "waveform": 1}});
    recorded["parts"]["PWM"] =
        json!({"type": "pwm", "parameters": {"duty": 0.5, "frequency_Hz": 100e3}});
    recorded["nets"]["feedback"] = json!(["Carrier.out", "CMP.minus"]);
    recorded["nets"]["gate"] = json!(["PWM.out", "Q1.g"]);

    // Edges of each circuit after the current has settled.
    for (circuit, expected) in [(&hysteretic, 700..750), (&recorded, 299..302)] {
        let (wave, warnings) = chatter(circuit);
        let output = samples(&wave, "CMP_out");
        let edges = output
            .windows(2)
            .filter(|pair| pair[1].0 > 50e-6 && pair[0].1 != pair[1].1)
            .count();
        assert!(expected.contains(&edges), "{edges} edges");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}
