//! What a PI or an integrator on a clock gives before its first tick.

use litzsim_core::circuit::Document;
use litzsim_core::solver::simulate;
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

mod wave;
use wave::column;

fn run(circuit: &Value) -> Waveform {
    let document = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
    simulate(&document, || false).unwrap()
}

fn circuit(parts: Value, nets: Value, stop_s: f64) -> Value {
    json!({
        "version": 31, "layout": {}, "parts": parts, "nets": nets,
        "simulation": {"timeStep_s": 1e-7, "stopTime_s": stop_s}
    })
}

/// A 100 kHz sampler whose first tick is this part of a cycle after zero.
fn sampler(phase_deg: f64) -> Value {
    json!({"type": "sampler", "record": {"output": true}, "parameters": {
        "soc": {"mode": "fixed", "frequency_Hz": 100_000, "phase_deg": phase_deg}
    }})
}

fn pi(initial: f64, [min, max]: [f64; 2]) -> Value {
    json!({"type": "pi", "record": {"output": true}, "parameters": {
        "kp": 0.01, "ki": 100, "min": min, "max": max, "initialIntegral": initial
    }})
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

/// The channel from its first row on, up to `until`.
fn values(wave: &Waveform, name: &str, until: f64) -> Vec<f64> {
    let column = column(wave, name);
    let rows = wave.rows().take_while(|row| row[0] < until);
    rows.map(|row| row[column]).collect()
}

/// The first tick is at 5 us and integrates one period of the unit input.
#[test]
fn a_duty_pwm_reads_the_initial_state_before_a_late_first_tick() {
    for (block, held, ticked) in [
        (pi(0.3, [0.0, 1.0]), 0.3, 0.3 + 0.01 + 1e-3),
        // An initial state beyond the limits.
        (pi(0.9, [0.0, 0.6]), 0.6, 0.6),
        (pi(-0.5, [0.2, 1.0]), 0.2, 0.2),
        // Zero stays the zero that it was.
        (pi(0.0, [0.0, 1.0]), 0.0, 0.01 + 1e-3),
        (
            json!({"type": "integrator", "record": {"output": true}, "parameters": {
                "min": 0, "max": 0.4, "initialValue": 0.7
            }}),
            0.4,
            0.4,
        ),
        (
            json!({"type": "integrator", "record": {"output": true}, "parameters": {
                "min": 0, "max": 0.5, "initialValue": 0.7, "limitMode": "wrap"
            }}),
            0.2,
            0.2 + 1e-5,
        ),
    ] {
        let wave = run(&circuit(
            json!({
                "E": constant(1.0), "S": sampler(180.0), "K": block,
                "D": {"type": "dutyPwm", "record": {"output": true},
                    "parameters": {"frequency_Hz": 100_000}}
            }),
            json!({"e": ["E.out", "S.in"], "s": ["S.out", "K.in"], "k": ["K.out", "D.duty"]}),
            2e-5,
        ));
        let before = values(&wave, "K_out", 4.95e-6);
        assert!(before.len() > 40);
        for value in before {
            assert!((value - held).abs() < 1e-15, "{value} and {held}");
        }
        let output = column(&wave, "K_out");
        let after = wave.rows().find(|row| row[0] > 5.05e-6).unwrap()[output];
        assert!((after - ticked).abs() < 1e-12, "{after} and {ticked}");
        // The first cycle uses the held duty.
        let gate = column(&wave, "D_out");
        let fall = wave.rows().find(|row| row[gate] == 0.0).unwrap()[0];
        assert!((fall - held * 1e-5).abs() < 1e-12, "{fall} and {held}");
    }
}

fn integrator(initial: f64) -> Value {
    json!({"type": "integrator", "record": {"output": true}, "parameters": {
        "min": 0, "max": 1, "initialValue": initial
    }})
}

/// Connects the output of `K` to `readers`, directly or through an operator
/// `X` whose second input, if it has one, is `B`.
fn connect(circuit: &mut Value, operator: Option<(Value, Option<Value>)>, readers: Value) {
    let Some((operator, second)) = operator else {
        circuit["nets"]["k"] = readers;
        circuit["nets"]["k"]
            .as_array_mut()
            .unwrap()
            .push(json!("K.out"));
        return;
    };
    let input = if second.is_some() { "X.in1" } else { "X.in" };
    circuit["parts"]["X"] = operator;
    circuit["nets"]["k"] = json!(["K.out", input]);
    circuit["nets"]["x"] = readers;
    circuit["nets"]["x"]
        .as_array_mut()
        .unwrap()
        .push(json!("X.out"));
    if let Some(second) = second {
        circuit["parts"]["B"] = second;
        circuit["nets"]["b"] = json!(["B.out", "X.in2"]);
    }
}

fn gain(value: f64) -> Value {
    json!({"type": "gain", "parameters": {"gain": value}})
}

fn sum() -> Value {
    json!({"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}})
}

fn transfer(expression: &str, initial: &[f64]) -> Value {
    json!({"type": "transferFunction", "record": {"output": true}, "parameters": {
        "expression": expression, "initialState": initial
    }})
}

type Operator = (Option<(Value, Option<Value>)>, fn(f64) -> f64);

fn operators() -> [Operator; 6] {
    let limiter = json!({"type": "limiter", "parameters": {"min": 0, "max": 0.2}});
    let multiply = json!({"type": "multiply", "parameters": {
        "inputs": "**", "iconShape": "rectangular"
    }});
    [
        (None, |x| x),
        (Some((gain(1.0), None)), |x| x),
        (Some((gain(2.0), None)), |x| 2.0 * x),
        (Some((sum(), Some(constant(0.1)))), |x| x + 0.1),
        (Some((limiter, None)), |x| x.min(0.2)),
        (Some((multiply, Some(constant(2.0)))), |x| 2.0 * x),
    ]
}

fn assert_close(actual: &[f64], expected: &[f64]) {
    assert!(
        actual.len() == expected.len()
            && actual
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-12),
        "{actual:?} and {expected:?}"
    );
}

/// The first tick is at 5 us. Until then every reader sees the operator
/// applied to the initial state, and so does the first solution, which `M`
/// measures for the first sample of `SM`.
#[test]
fn every_reader_takes_the_initial_state_through_an_operator() {
    for block in [pi(0.3, [0.0, 1.0]), integrator(0.3)] {
        for (operator, apply) in operators() {
            let mut circuit = circuit(
                json!({
                    "GND": {"type": "ground", "parameters": {}},
                    "E": constant(1.0), "S": sampler(180.0), "K": block,
                    "Y": {"type": "signalVoltage", "parameters": {}},
                    "RY": {"type": "resistor", "record": {"current": true},
                        "parameters": {"resistance_ohm": 10}},
                    "M": {"type": "voltageSensor", "parameters": {"gain": 1}},
                    "SM": sampler(0.0), "SX": sampler(0.0),
                    "D": {"type": "dutyPwm", "record": {"output": true},
                        "parameters": {"frequency_Hz": 100_000}},
                    "T": constant(0.25),
                    "C": {"type": "comparator", "record": {"output": true}, "parameters": {}},
                    "V": {"type": "dc", "parameters": {"voltage_V": 1}},
                    "R1": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                    "R": {"type": "variableResistor", "record": {"current": true},
                        "parameters": {}}
                }),
                json!({
                    "gnd": ["GND.ref", "Y.n", "RY.n", "M.n", "V.n", "R.n"],
                    "y": ["Y.p", "RY.p", "M.p"], "m": ["M.out", "SM.in"],
                    "e": ["E.out", "S.in"], "s": ["S.out", "K.in"], "t": ["T.out", "C.minus"],
                    "v": ["V.p", "R1.p"], "r": ["R1.n", "R.p"]
                }),
                1.2e-5,
            );
            let readers = json!(["Y.in", "SX.in", "D.duty", "C.plus", "R.r"]);
            connect(&mut circuit, operator, readers);
            let wave = run(&circuit);
            let first = wave.rows().next().unwrap();
            let gate = column(&wave, "D_out");
            let fall = wave.rows().find(|row| row[gate] == 0.0).unwrap()[0];
            let held = apply(0.3);
            let mut actual = vec![fall * 1e5];
            actual.extend(
                ["SM_out", "SX_out", "C_out", "RY_A", "R_A"].map(|n| first[column(&wave, n)]),
            );
            let above = f64::from(u8::from(held > 0.25));
            assert_close(
                &actual,
                &[held, held, held, above, held / 10.0, 1.0 / (1.0 + held)],
            );
        }
    }
}

/// A transfer function starts from its own initial state and the held input.
/// The PI keeps 0.3, so every row must equal the row with a constant 0.3 in
/// its place, which is calculated before the first solution.
#[test]
fn a_transfer_function_passes_the_initial_state_on() {
    for (function, first) in [
        // Direct feedthrough only, a strictly proper function with and without
        // an initial state, both terms, and a function of a high order.
        (transfer("(s+1000)/(s+1001)", &[0.0]), 0.3),
        (transfer("1000/(s+1000)", &[2e-4]), 0.2),
        (transfer("1000/(s+1000)", &[0.0]), 0.0),
        (transfer("(2*s+1000)/(s+1000)", &[1e-4]), 0.6 - 0.1),
        (transfer("(s^4+1e20)/(s^4+2e20)", &[0.0; 4]), 0.3),
    ] {
        let rows = |held: Value| {
            let mut circuit = circuit(
                json!({
                    "GND": {"type": "ground", "parameters": {}},
                    "E": constant(0.0), "S": sampler(180.0), "K": held, "F": function,
                    "Y": {"type": "signalVoltage", "parameters": {}},
                    "RY": {"type": "resistor", "record": {"current": true},
                        "parameters": {"resistance_ohm": 10}},
                    "M": {"type": "voltageSensor", "record": {"output": true},
                        "parameters": {"gain": 1}},
                    "SM": sampler(0.0)
                }),
                json!({
                    "gnd": ["GND.ref", "Y.n", "RY.n", "M.n"], "e": ["E.out", "S.in"],
                    "y": ["Y.p", "RY.p", "M.p"], "m": ["M.out", "SM.in"], "f": ["F.out", "Y.in"]
                }),
                3e-5,
            );
            connect(&mut circuit, Some((gain(1.0), None)), json!(["F.in"]));
            if circuit["parts"]["K"]["type"] == "pi" {
                circuit["nets"]["s"] = json!(["S.out", "K.in"]);
            }
            let wave = run(&circuit);
            let columns = ["time", "F_out", "RY_A", "M_out", "SM_out"].map(|n| match n {
                "time" => 0,
                name => column(&wave, name),
            });
            let rows = wave.rows().map(|row| columns.map(|c| row[c].to_bits()));
            rows.collect::<Vec<_>>()
        };
        let held = rows(pi(0.3, [0.0, 1.0]));
        assert_close(
            &held[0][1..]
                .iter()
                .map(|&v| f64::from_bits(v))
                .collect::<Vec<_>>(),
            &[first, first / 10.0, first, first],
        );
        assert!(held == rows(constant(0.3)), "{function}");
    }
}

/// `K` drives a source and samples the voltage that it sets. Its first tick
/// is at zero, and the first solution uses its initial state.
#[test]
fn a_signal_source_starts_from_the_initial_state() {
    let first_rows = |block: Value, operator| {
        let mut circuit = circuit(
            json!({
                "Y": {"type": "signalVoltage", "parameters": {}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
                "M": {"type": "voltageSensor", "record": {"output": true},
                    "parameters": {"gain": 1}},
                "S": sampler(0.0), "K": block,
                "GND": {"type": "ground", "parameters": {}}
            }),
            json!({
                "y": ["Y.p", "R.p", "M.p"], "gnd": ["Y.n", "R.n", "M.n", "GND.ref"],
                "m": ["M.out", "S.in"], "s": ["S.out", "K.in"]
            }),
            1.5e-5,
        );
        connect(&mut circuit, operator, json!(["Y.in"]));
        let wave = run(&circuit);
        let first = wave.rows().next().unwrap();
        ["M_out", "S_out", "K_out"].map(|name| first[column(&wave, name)])
    };
    for (block, step) in [(pi(0.3, [0.0, 1.0]), 0.011), (integrator(0.3), 1e-5)] {
        for (operator, apply) in operators() {
            let held = apply(0.3);
            let expected = [held, held, 0.3 + held * step];
            assert_close(&first_rows(block.clone(), operator), &expected);
        }
    }
    assert_close(&first_rows(pi(0.0, [0.0, 1.0]), None), &[0.0; 3]);
    let through = Some((gain(1.0), None));
    assert_close(&first_rows(pi(0.0, [0.0, 1.0]), through), &[0.0; 3]);
    // A zero state is an initial state too, and the sum with it is known.
    let offset = Some((sum(), Some(constant(0.1))));
    assert_close(
        &first_rows(pi(0.0, [0.0, 1.0]), offset),
        &[0.1, 0.1, 0.1 * 0.011],
    );
}

/// Only commands that are known before the first solution drive a source in
/// it. A sampler that is added to the PI holds a known zero until its first
/// sample, at 5 us or at zero itself. A sensor has no value yet.
#[test]
fn the_first_solution_reads_a_sampler_as_zero_but_waits_for_a_sensor() {
    for (sampled_at, expected) in [(Some(180.0), 0.3), (Some(0.0), 0.3), (None, 0.0)] {
        let mut circuit = circuit(
            json!({
                "GND": {"type": "ground", "parameters": {}},
                "E": constant(0.1), "S": sampler(180.0), "K": pi(0.3, [0.0, 1.0]),
                "V": {"type": "dc", "parameters": {"voltage_V": 0.1}},
                "Y": {"type": "signalVoltage", "parameters": {}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
                "M": {"type": "voltageSensor", "parameters": {"gain": 1}},
                "SM": sampler(0.0)
            }),
            json!({
                "gnd": ["GND.ref", "V.n", "Y.n", "R.n", "M.n"], "v": ["V.p"],
                "e": ["E.out", "S.in"], "s": ["S.out", "K.in"],
                "y": ["Y.p", "R.p", "M.p"], "m": ["M.out", "SM.in"]
            }),
            6e-6,
        );
        let second = if let Some(phase_deg) = sampled_at {
            circuit["nets"]["e"]
                .as_array_mut()
                .unwrap()
                .push(json!("B.in"));
            circuit["parts"]["LOAD"] =
                json!({"type": "resistor", "parameters": {"resistance_ohm": 10}});
            circuit["nets"]["v"]
                .as_array_mut()
                .unwrap()
                .push(json!("LOAD.p"));
            circuit["nets"]["gnd"]
                .as_array_mut()
                .unwrap()
                .push(json!("LOAD.n"));
            sampler(phase_deg)
        } else {
            circuit["nets"]["gnd"]
                .as_array_mut()
                .unwrap()
                .push(json!("B.n"));
            circuit["nets"]["v"]
                .as_array_mut()
                .unwrap()
                .push(json!("B.p"));
            json!({"type": "voltageSensor", "parameters": {"gain": 1}})
        };
        connect(&mut circuit, Some((sum(), Some(second))), json!(["Y.in"]));
        let wave = run(&circuit);
        let first = wave.rows().next().unwrap()[column(&wave, "SM_out")];
        assert_close(&[first], &[expected]);
    }
}

/// The sampled voltage of a source sets the duty of a buck. The command is
/// 0.3 from the start, so the first pulse is 3 us and lifts the inductor
/// current at almost 12 V / 33 uH.
#[test]
fn a_held_command_gives_a_buck_its_first_pulse() {
    for block in [pi(0.3, [0.0, 1.0]), integrator(0.3)] {
        let lead = transfer("(s+1000)/(s+1001)", &[0.0]);
        for operator in [None, Some((gain(1.0), None)), Some((lead, None))] {
            let mut circuit: Value =
                serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
            circuit["layout"] = json!({});
            circuit.as_object_mut().unwrap().remove("routes");
            circuit["simulation"]["stopTime_s"] = json!(1e-5);
            let added = json!({
                "PWM": {"type": "dutyPwm", "parameters": {"frequency_Hz": 100_000}},
                "E": constant(0.0), "S": sampler(180.0), "K": block,
                "Y": {"type": "signalVoltage", "parameters": {}},
                "RY": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
                "M": {"type": "voltageSensor", "parameters": {"gain": 1}}, "SM": sampler(0.0)
            });
            let parts = circuit["parts"].as_object_mut().unwrap();
            parts.extend(added.as_object().unwrap().clone());
            let ground = circuit["nets"]["ground"].as_array_mut().unwrap();
            ground.extend(["Y.n", "RY.n", "M.n"].map(Value::from));
            circuit["nets"]["y"] = json!(["Y.p", "RY.p", "M.p"]);
            circuit["nets"]["e"] = json!(["E.out", "S.in"]);
            circuit["nets"]["s"] = json!(["S.out", "K.in"]);
            circuit["nets"]["m"] = json!(["M.out", "SM.in"]);
            circuit["nets"]["duty"] = json!(["SM.out", "PWM.duty"]);
            connect(&mut circuit, operator, json!(["Y.in"]));
            let wave = run(&circuit);
            let current = *values(&wave, "L1_A", 3e-6 + 1e-9).last().unwrap();
            let expected = 12.0 / 33e-6 * 3e-6;
            assert!((current / expected - 1.0).abs() < 5e-3, "{current}");
        }
    }
}

/// The logarithm of a zero state has no value, so the first solution leaves
/// the source at zero. The first tick at zero gives it one. Without a clocked
/// state in its path, a command that waits for a sampler stays at zero too.
#[test]
fn a_command_without_a_known_value_leaves_the_first_solution_at_zero() {
    let logarithm = json!({"type": "mathFunction", "parameters": {
        "inputCount": 1, "expression": "ln(x)"
    }});
    let lead = transfer("(s+1000)/(s+1001)", &[0.0]);
    for (block, function, pin, after) in [
        (pi(0.0, [0.0, 1.0]), logarithm, "F.in1", 0.011_f64.ln()),
        (gain(1.0), lead, "F.in", 1.0),
    ] {
        let wave = run(&circuit(
            json!({
                "GND": {"type": "ground", "parameters": {}},
                "E": constant(1.0), "S": sampler(0.0), "K": block, "F": function,
                "Y": {"type": "signalVoltage", "parameters": {}},
                "RY": {"type": "resistor", "record": {"current": true},
                    "parameters": {"resistance_ohm": 10}},
                "M": {"type": "voltageSensor", "parameters": {"gain": 1}}, "SM": sampler(0.0)
            }),
            json!({
                "gnd": ["GND.ref", "Y.n", "RY.n", "M.n"], "y": ["Y.p", "RY.p", "M.p"],
                "m": ["M.out", "SM.in"], "e": ["E.out", "S.in"], "s": ["S.out", "K.in"],
                "k": ["K.out", pin], "f": ["F.out", "Y.in"]
            }),
            6e-6,
        ));
        let first = wave.rows().next().unwrap();
        let actual = ["SM_out", "RY_A"].map(|name| first[column(&wave, name)]);
        assert_close(&actual, &[0.0, after / 10.0]);
    }
}

#[test]
fn a_variable_resistor_runs_before_a_late_first_tick() {
    let parts = |initial: f64| {
        json!({
            "V": {"type": "dc", "parameters": {"voltage_V": 10}},
            "R": {"type": "variableResistor", "record": {"current": true}, "parameters": {}},
            "GND": {"type": "ground", "parameters": {}},
            "E": constant(0.0), "S": sampler(180.0), "K": pi(initial, [0.0, 20.0])
        })
    };
    let nets = json!({
        "v": ["V.p", "R.p"], "gnd": ["V.n", "R.n", "GND.ref"],
        "e": ["E.out", "S.in"], "s": ["S.out", "K.in"], "k": ["K.out", "R.r"]
    });
    let wave = run(&circuit(parts(10.0), nets.clone(), 2e-5));
    for current in values(&wave, "R_A", 2.1e-5) {
        assert!((current - 1.0).abs() < 1e-12, "{current}");
    }
    let zero = circuit(parts(0.0), nets, 2e-5);
    let document = Document::from_bytes(zero.to_string().as_bytes()).unwrap();
    let error = simulate(&document, || false).unwrap_err();
    assert!(error.message.contains("got 0 "), "{}", error.message);
}

/// The PI runs at the interrupt, 100 ns after the first sample. The digital
/// PWM has its own initial duty and does not read the PI before that.
#[test]
fn a_digital_pwm_keeps_its_first_cycles_and_the_pi_records_its_initial_state() {
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    circuit["simulation"]["stopTime_s"] = json!(2e-5);
    circuit["parts"]["PI_V"]["record"] = json!({"output": true});
    let wave = run(&circuit);
    circuit["parts"]["PI_V"]["parameters"]["initialIntegral"] = json!(0.0);
    let lower = run(&circuit);
    let duty = 5.0 / 12.0;
    for (wave, held) in [(&wave, duty), (&lower, 0.01)] {
        for name in ["DPWM1_shadow", "DPWM1_duty"] {
            assert_eq!(values(wave, name, 9.5e-8)[0], duty, "{name}");
        }
        let first = values(wave, "PI_V_out", 9.5e-8);
        assert!(
            !first.is_empty() && first.iter().all(|&value| value == held),
            "{first:?}"
        );
    }
}

/// The largest current and capacitor voltage of a series R-L-C driven by
/// alternating half cycles of 400 V that start at rest.
fn tank_peaks(half_cycles: &[f64]) -> [f64; 2] {
    const R: f64 = 4.0 + 2.0 * 0.01;
    const L: f64 = 50e-6;
    const C: f64 = 202.642e-9;
    let decay = R / (2.0 * L);
    let speed = (1.0 / (L * C) - decay * decay).sqrt();
    let (mut current, mut voltage, mut source) = (0.0, 0.0, 400.0);
    let mut peaks = [0.0_f64; 2];
    for &length in half_cycles {
        let offset: f64 = voltage - source;
        let slope: f64 = current / C;
        let side = (slope + decay * offset) / speed;
        let at = |t: f64| {
            let (sin, cos) = (speed * t).sin_cos();
            let fade = (-decay * t).exp();
            let wave = fade * (offset * cos + side * sin);
            let turned = fade * speed * (side * cos - offset * sin);
            [C * (turned - decay * wave), source + wave]
        };
        for step in 0..=5_000 {
            let point = at(length * f64::from(step) / 5e3);
            peaks = [0, 1].map(|i| peaks[i].max(point[i].abs()));
        }
        [current, voltage] = at(length);
        source = -source;
    }
    peaks
}

/// A sampled PI sets the frequency of a full bridge on a tank that resonates
/// at 50 kHz, the lowest frequency of the PWM. The first cycle runs at the
/// initial state of the PI, 100 kHz, or at its upper limit.
#[test]
fn the_first_cycle_of_a_resonant_tank_runs_at_the_initial_frequency() {
    for (initial, limited) in [(100e3, 100e3), (130e3, 110e3)] {
        let mut parts = json!({
            "V": {"type": "dc", "parameters": {"voltage_V": 400}},
            "L": {"type": "inductor", "record": {"current": true},
                "parameters": {"inductance_H": 50e-6, "initialCurrent_A": 0}},
            "C": {"type": "capacitor", "record": {"voltage": true},
                "parameters": {"capacitance_F": 202.642e-9, "initialVoltage_V": 0}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 4}},
            "M": {"type": "voltageSensor", "parameters": {"gain": 1}},
            "S": sampler(0.0),
            "K": {"type": "pi", "parameters": {
                "kp": 1, "ki": 1_000, "min": 90e3, "max": 110e3, "initialIntegral": initial
            }},
            "PH": constant(180.0),
            "W": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
                "deadTime_s": 0, "minFrequency_Hz": 50_000, "maxFrequency_Hz": 150_000
            }},
            "GND": {"type": "ground", "parameters": {}}
        });
        let mut nets = json!({
            "bus": ["V.p", "QA.d", "QC.d"], "gnd": ["V.n", "QB.s", "QD.s", "GND.ref"],
            "a": ["QA.s", "QB.d", "L.p"], "b": ["R.n", "QC.s", "QD.d"],
            "l": ["L.n", "C.p", "M.p"], "c": ["C.n", "R.p", "M.n"],
            "m": ["M.out", "S.in"], "s": ["S.out", "K.in"], "k": ["K.out", "W.frequency"],
            "phase": ["PH.out", "W.phase"]
        });
        for gate in ["A", "B", "C", "D"] {
            parts[format!("Q{gate}")] =
                json!({"type": "nmos", "parameters": {"onResistance_ohm": 0.01}});
            nets[format!("gate{gate}")] = json!([format!("W.gate{gate}"), format!("Q{gate}.g")]);
        }
        let mut circuit = circuit(parts, nets, 2.5e-5);
        circuit["simulation"]["timeStep_s"] = json!(1e-8);
        let wave = run(&circuit);
        let gate = column(&wave, "W_gateA");
        let rows: Vec<_> = wave.rows().collect();
        let period = rows
            .windows(2)
            .find(|pair| pair[0][gate] < pair[1][gate])
            .unwrap()[1][0];
        assert!((period - 1.0 / limited).abs() < 1e-12, "{period}");
        let expected = tank_peaks(&[period / 2.0; 2]);
        for (name, expected) in ["L_A", "C_V"].into_iter().zip(expected) {
            let peak = values(&wave, name, period + 1e-9)
                .into_iter()
                .fold(0.0, |a: f64, b| a.max(b.abs()));
            assert!(
                (peak / expected - 1.0).abs() < 1e-4,
                "{name}: {peak} and {expected}"
            );
        }
    }
    let [current, voltage] = tank_peaks(&[5e-6; 2]);
    assert!((current - 41.5542).abs() < 1e-3 && (voltage - 418.168).abs() < 1e-2);
}
