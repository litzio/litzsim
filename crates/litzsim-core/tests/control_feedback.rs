use litzsim_core::{circuit::Document, solver::simulate, waves::Waveform};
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
    assert_eq!(sensed[0], (0.0, 0.0));
    assert_eq!(voltage[0], (0.0, 1.0));
    // The startup derivative is -1; the first prediction gives x=0.9.
    // At 0.1 s the sensor reads the held 1 V, so the new derivative is -1.9.
    assert_eq!(sensed[1], (0.1, 1.0));
    assert!((x[1].1 - 0.855).abs() < 1e-14, "{x:?}");
    // The source stays continuous at the boundary and reaches the new
    // command at the next grid time, where the sensor reads it.
    assert_eq!(voltage[1], (0.1, 1.0));
    assert_eq!(voltage[2], (0.2, x[1].1));
    assert_eq!(sensed[2].1, x[1].1);
}
