//! What a PI or an integrator on a clock gives before its first tick.

use litzsim_core::circuit::Document;
use litzsim_core::solver::{simulate, simulate_with_warnings};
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

/// The first tick is at 5 us, on the clock of a sampler or on one of the block
/// itself. Until then every reader sees the operator applied to the initial
/// state. Only the first solution, which `M` measures for the first sample of
/// `SM`, does not: a source is at zero if its command waits for a sampler, and
/// otherwise reads the operator applied to zero.
#[test]
fn every_reader_but_the_first_solution_takes_the_initial_state() {
    let cases =
        [pi(0.3, [0.0, 1.0]), integrator(0.3)].map(|block| [(block.clone(), true), (block, false)]);
    for (block, sampled) in cases.into_iter().flatten() {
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
            if !sampled {
                circuit["parts"]["K"]["parameters"]["sampleClock"] =
                    sampler(180.0)["parameters"]["soc"].clone();
                circuit["parts"].as_object_mut().unwrap().remove("S");
                circuit["nets"].as_object_mut().unwrap().remove("s");
                circuit["nets"]["e"] = json!(["E.out", "K.in"]);
            }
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
            let source = if sampled { 0.0 } else { apply(0.0) };
            assert_close(
                &actual,
                &[held, source, held, above, held / 10.0, 1.0 / (1.0 + held)],
            );
        }
    }
}

/// `K` drives a source and samples the voltage that it sets. Its first tick is
/// at zero and reads the first solution, where the source is still at zero.
#[test]
fn a_loop_through_a_source_starts_from_a_source_at_zero() {
    for (block, initial) in [
        (pi(0.3, [0.0, 1.0]), 0.3),
        (integrator(0.3), 0.3),
        (pi(0.0, [0.0, 1.0]), 0.0),
    ] {
        for (operator, _) in operators() {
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
            let actual = ["M_out", "S_out", "K_out"].map(|name| first[column(&wave, name)]);
            assert_close(&actual, &[0.0, 0.0, initial]);
        }
    }
}

/// The voltage of a source, sampled at zero, sets the duty of a buck. The
/// command waits for the sampler `S`, so the first duty is zero whatever is
/// between them: a clocked PI, an operator, a transfer function or an offset.
#[test]
fn a_buck_has_no_first_pulse_from_a_command_that_waits_for_a_sampler() {
    let lead = || transfer("(s+1000)/(s+1001)", &[0.0]);
    let clocked = || pi(0.3, [0.0, 1.0]);
    let proportional = |initial| {
        json!({"type": "pi", "parameters": {
            "kp": 1, "ki": 0, "min": 0, "max": 1, "initialIntegral": initial
        }})
    };
    let offset = || Some((sum(), Some(constant(0.1))));
    for (block, second, operator) in [
        (clocked(), None, None),
        (clocked(), None, Some((gain(1.0), None))),
        (clocked(), Some(lead()), Some((gain(1.0), None))),
        (clocked(), Some(lead()), Some((proportional(0.0), None))),
        (gain(1.0), None, offset()),
        (proportional(0.0), None, offset()),
    ] {
        let mut circuit: Value =
            serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
        circuit["layout"] = json!({});
        circuit.as_object_mut().unwrap().remove("routes");
        circuit["simulation"]["stopTime_s"] = json!(1e-5);
        let added = json!({
            "PWM": {"type": "dutyPwm", "parameters": {"frequency_Hz": 100_000}},
            "E": constant(0.0), "S": sampler(180.0),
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
        circuit["nets"]["m"] = json!(["M.out", "SM.in"]);
        circuit["nets"]["duty"] = json!(["SM.out", "PWM.duty"]);
        if let Some(second) = second {
            circuit["parts"]["K0"] = block;
            circuit["parts"]["K"] = second;
            circuit["nets"]["s"] = json!(["S.out", "K0.in"]);
            circuit["nets"]["k0"] = json!(["K0.out", "K.in"]);
        } else {
            circuit["parts"]["K"] = block;
            circuit["nets"]["s"] = json!(["S.out", "K.in"]);
        }
        connect(&mut circuit, operator, json!(["Y.in"]));
        let wave = run(&circuit);
        assert_eq!(wave.rows().next().unwrap()[column(&wave, "SM_out")], 0.0);
        let current = *values(&wave, "L1_A", 3e-6 + 1e-9).last().unwrap();
        assert!(current.abs() < 1e-5, "{current}");
    }
}

/// A load that draws 5 W from 10 V behind 1 ohm divides by the voltage that it
/// samples at zero. The first solution comes before the sample, so it has no
/// load current, whether a constant or a clocked PI sets the power.
#[test]
fn a_constant_power_load_starts_without_a_command() {
    let hold = json!({"type": "pi", "parameters": {
        "kp": 0, "ki": 0, "min": 0, "max": 10, "initialIntegral": 5
    }});
    for (power, capacitor) in [
        (None, false),
        (None, true),
        (Some(&hold), false),
        (Some(&hold), true),
    ] {
        let mut circuit = circuit(
            json!({
                "GND": {"type": "ground", "parameters": {}},
                "V": {"type": "dc", "parameters": {"voltage_V": 10}},
                "R": {"type": "resistor", "record": {"current": true},
                    "parameters": {"resistance_ohm": 1}},
                "M": {"type": "voltageSensor", "parameters": {"gain": 1}}, "SM": sampler(0.0),
                "B": constant(5.0),
                "X": {"type": "multiply", "parameters": {
                    "inputs": "*/", "iconShape": "rectangular"
                }},
                "Y": {"type": "signalCurrent", "parameters": {}}
            }),
            json!({
                "v": ["V.p", "R.p"], "o": ["R.n", "M.p", "Y.p"],
                "gnd": ["GND.ref", "V.n", "M.n", "Y.n"], "m": ["M.out", "SM.in"],
                "s": ["SM.out", "X.in2"], "b": ["B.out", "X.in1"], "x": ["X.out", "Y.in"]
            }),
            5e-6,
        );
        if let Some(hold) = power {
            circuit["parts"]["K"] = hold.clone();
            circuit["parts"]["S"] = sampler(0.0);
            circuit["nets"]["b"] = json!(["B.out", "S.in"]);
            circuit["nets"]["i"] = json!(["S.out", "K.in"]);
            circuit["nets"]["k"] = json!(["K.out", "X.in1"]);
        }
        if capacitor {
            circuit["parts"]["C"] = json!({"type": "capacitor", "parameters": {
                "capacitance_F": 1e-5, "initialVoltage_V": 10
            }});
            circuit["nets"]["o"]
                .as_array_mut()
                .unwrap()
                .push(json!("C.p"));
            circuit["nets"]["gnd"]
                .as_array_mut()
                .unwrap()
                .push(json!("C.n"));
        }
        let wave = run(&circuit);
        let first = wave.rows().next().unwrap()[column(&wave, "SM_out")];
        assert!((first - 10.0).abs() < 1e-6, "{first}");
        let current = *values(&wave, "R_A", 3e-6 + 1e-9).last().unwrap();
        // The load draws 5 W / 10 V, and the capacitor delays the line current.
        let share = if capacitor {
            1.0 - (-0.3_f64).exp()
        } else {
            1.0
        };
        assert!((current / (0.5 * share) - 1.0).abs() < 1e-2, "{current}");
    }
}

/// `X` divides 5 by a held 10. Its clock ticks at 5 us, so the first solution
/// still divides by zero. That is reported once if the solution read `X`, even
/// though every later reader and the record of `X` see 0.5.
#[test]
fn a_division_by_zero_in_the_first_solution_is_reported() {
    let late = |mut block: Value| {
        block["parameters"]["sampleClock"] = sampler(180.0)["parameters"]["soc"].clone();
        block
    };
    let hold = |initial: f64| {
        json!({"type": "pi", "parameters": {
            "kp": 0, "ki": 0, "min": 0, "max": 20, "initialIntegral": initial
        }})
    };
    let integrator = json!({"type": "integrator", "parameters": {
        "min": 0, "max": 20, "initialValue": 10
    }});
    let divide = json!({"type": "multiply", "record": {"output": true}, "parameters": {
        "inputs": "*/", "iconShape": "rectangular"
    }});
    let formula = json!({"type": "mathFunction", "record": {"output": true}, "parameters": {
        "inputCount": 2, "expression": "x1/x2"
    }});
    let source = json!({"Y": {"type": "signalCurrent", "parameters": {}}});
    let direct = json!({"x": ["X.out", "Y.in"]});
    let gate = |name: &str, block: Value, second: Option<Value>| {
        let mut parts = json!({"Q": {"type": "nmos", "parameters": {"onResistance_ohm": 1}}});
        parts["W"] = block;
        let mut nets = json!({"x": ["X.out", name], "w": ["W.out", "Q.g"]});
        if let Some(second) = second {
            parts["T"] = second;
            nets["t"] = json!(["T.out", "W.minus"]);
        }
        (parts, nets)
    };
    let through = |block: Value| {
        let mut parts = source.clone();
        parts["Z"] = block;
        (
            parts,
            json!({"x": ["X.out", "Z.in"], "z": ["Z.out", "Y.in"]}),
        )
    };
    let (duty, duty_nets) = gate(
        "W.duty",
        json!({"type": "dutyPwm", "parameters": {"frequency_Hz": 100_000}}),
        None,
    );
    let (compare, compare_nets) = gate(
        "W.plus",
        json!({"type": "comparator", "parameters": {}}),
        Some(constant(1.0)),
    );
    let (slow, slow_nets) = through(late(hold(0.0)));
    let (state, state_nets) = through(transfer("1000/(s+1000)", &[1e-2]));
    let huge = 10.0 - 5e8;
    for (name, held, divider, sampled, parts, nets, first, reports) in [
        (
            "a PI",
            late(hold(10.0)),
            &divide,
            false,
            &source,
            &direct,
            huge,
            1,
        ),
        (
            "an integrator",
            late(integrator.clone()),
            &divide,
            false,
            &source,
            &direct,
            huge,
            1,
        ),
        (
            "a formula",
            late(hold(10.0)),
            &formula,
            false,
            &source,
            &direct,
            10.0,
            1,
        ),
        // The denominator is zero after the first solution too.
        (
            "a zero state",
            late(hold(0.0)),
            &divide,
            false,
            &source,
            &direct,
            huge,
            1,
        ),
        // The command waits for a sampler, so the source is at zero.
        (
            "a sampler",
            hold(10.0),
            &divide,
            true,
            &source,
            &direct,
            10.0,
            0,
        ),
        // The first solution reads the state of `Z` and not `X`.
        (
            "a later clock",
            late(hold(10.0)),
            &divide,
            false,
            &slow,
            &slow_nets,
            10.0,
            0,
        ),
        (
            "a state",
            late(hold(10.0)),
            &divide,
            false,
            &state,
            &state_nets,
            0.0,
            0,
        ),
        (
            "a duty",
            late(hold(10.0)),
            &divide,
            false,
            &duty,
            &duty_nets,
            5.0,
            1,
        ),
        (
            "a comparator",
            late(hold(10.0)),
            &divide,
            false,
            &compare,
            &compare_nets,
            5.0,
            1,
        ),
        (
            "a resistance",
            late(hold(10.0)),
            &divide,
            false,
            &json!({"R": {"type": "variableResistor", "parameters": {}}}),
            &json!({"x": ["X.out", "R.r"]}),
            10.0,
            1,
        ),
        (
            "only the record",
            late(hold(10.0)),
            &divide,
            false,
            &json!({}),
            &json!({}),
            10.0,
            0,
        ),
    ] {
        let mut circuit = circuit(
            json!({
                "GND": {"type": "ground", "parameters": {}},
                "V": {"type": "dc", "parameters": {"voltage_V": 10}},
                "RS": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "M": {"type": "voltageSensor", "parameters": {"gain": 1}}, "SM": sampler(0.0),
                "E": constant(0.0), "B": constant(5.0), "K": held, "X": divider
            }),
            json!({
                "v": ["V.p", "RS.p"], "m": ["M.out", "SM.in"],
                "b": ["B.out", "X.in1"], "k": ["K.out", "X.in2"], "e": ["E.out", "K.in"]
            }),
            2e-6,
        );
        if sampled {
            circuit["parts"]["S"] = sampler(180.0);
            circuit["nets"]["e"] = json!(["E.out", "S.in"]);
            circuit["nets"]["s"] = json!(["S.out", "K.in"]);
        }
        let all = circuit["parts"].as_object_mut().unwrap();
        all.extend(parts.as_object().unwrap().clone());
        let (mut node, mut ground) = (vec!["RS.n", "M.p"], vec!["GND.ref", "V.n", "M.n"]);
        for (part, pins) in [
            ("Y", ["Y.p", "Y.n"]),
            ("Q", ["Q.d", "Q.s"]),
            ("R", ["R.p", "R.n"]),
        ] {
            if all.contains_key(part) {
                node.push(pins[0]);
                ground.push(pins[1]);
            }
        }
        let all = circuit["nets"].as_object_mut().unwrap();
        all.extend(nets.as_object().unwrap().clone());
        all.insert("node".into(), json!(node));
        all.insert("gnd".into(), json!(ground));
        let document = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
        let (wave, warnings) = simulate_with_warnings(&document, |_| false).unwrap();
        let sample = wave.rows().next().unwrap()[column(&wave, "SM_out")];
        assert!((sample - first).abs() < 1e-6, "{name}: {sample}");
        assert_eq!(warnings.len(), reports, "{name}: {warnings:?}");
        for warning in warnings {
            assert_eq!(warning.code, "divisionByZero");
            assert_eq!(warning.part_ids, ["X"]);
            assert!(warning.message.contains(" at 0 s"), "{}", warning.message);
        }
    }
}

/// `K` drives a source on an ideal storage element. Before its first tick the
/// first solution has the source at zero against the stored state, and the
/// sample of it depends on the time step. That is reported once, even though
/// the source and the element agree from the first row on.
#[test]
fn a_storage_conflict_in_the_first_solution_is_reported() {
    let first = "The first electrical solution at 0 s conflicts";
    let changed = "changed discontinuously at 0 s";
    // The probe is 1e-4 of the time step: 10 uF * 10 V / 1e-11 s.
    for (current, phase, held, stored, sensed, sample, report) in [
        (false, 180.0, 10.0, 10.0, true, -1e7, Some(first)),
        (true, 180.0, 10.0, 10.0, true, -1e7, Some(first)),
        // The first tick at zero is calculated before the first solution.
        (false, 0.0, 10.0, 10.0, true, 0.0, None),
        (true, 0.0, 10.0, 10.0, true, 0.0, None),
        // The state changes after the first solution too.
        (false, 180.0, 10.0, 5.0, true, -5e6, Some(changed)),
        (true, 180.0, 10.0, 5.0, true, -5e6, Some(changed)),
        (false, 180.0, 0.0, 10.0, true, -1e7, Some(changed)),
        // No sensor reads a value that depends on the time step.
        (false, 180.0, 10.0, 10.0, false, 0.0, None),
    ] {
        for step in [1e-7, 5e-8] {
            let mut circuit = circuit(
                json!({
                    "GND": {"type": "ground", "parameters": {}}, "E": constant(0.0),
                    "K": {"type": "pi", "parameters": {
                        "kp": 0, "ki": 0, "min": 0, "max": 20, "initialIntegral": held,
                        "sampleClock": sampler(phase)["parameters"]["soc"]
                    }}
                }),
                json!({"e": ["E.out", "K.in"], "k": ["K.out", "Y.in"]}),
                1.2e-5,
            );
            circuit["simulation"]["timeStep_s"] = json!(step);
            let parts = &mut circuit["parts"];
            let state = if current {
                parts["Y"] = json!({"type": "signalCurrent", "parameters": {}});
                parts["ST"] = json!({"type": "inductor", "record": {"current": true},
                    "parameters": {"inductance_H": 1e-5, "initialCurrent_A": stored}});
                circuit["nets"]["node"] = json!(["Y.n", "ST.p"]);
                circuit["nets"]["gnd"] = json!(["GND.ref", "Y.p", "ST.n"]);
                "ST_A"
            } else {
                parts["Y"] = json!({"type": "signalVoltage", "parameters": {}});
                parts["ST"] = json!({"type": "capacitor", "record": {"voltage": true},
                    "parameters": {"capacitance_F": 1e-5, "esr_ohm": 0, "initialVoltage_V": stored}});
                circuit["nets"]["node"] = json!(["Y.p", "ST.p"]);
                circuit["nets"]["gnd"] = json!(["GND.ref", "Y.n", "ST.n"]);
                "ST_V"
            };
            let kind = if current {
                "voltageSensor"
            } else {
                "currentSensor"
            };
            if sensed {
                circuit["parts"]["M"] = json!({"type": kind, "parameters": {"gain": 1}});
                circuit["parts"]["SM"] = sampler(0.0);
                circuit["nets"]["m"] = json!(["M.out", "SM.in"]);
                if current {
                    circuit["nets"]["node"] = json!(["Y.n", "ST.p", "M.p"]);
                    circuit["nets"]["gnd"] = json!(["GND.ref", "Y.p", "ST.n", "M.n"]);
                } else {
                    circuit["nets"]["node"] = json!(["Y.p", "M.p"]);
                    circuit["nets"]["cap"] = json!(["M.n", "ST.p"]);
                }
            } else {
                // This sensor reads the source, whatever the time step is.
                circuit["parts"]["M"] = json!({"type": "voltageSensor", "parameters": {"gain": 1}});
                circuit["parts"]["SM"] = sampler(0.0);
                circuit["nets"]["m"] = json!(["M.out", "SM.in"]);
                circuit["nets"]["node"] = json!(["Y.p", "ST.p", "M.p"]);
                circuit["nets"]["gnd"] = json!(["GND.ref", "Y.n", "ST.n", "M.n"]);
            }
            let name = format!("{current} {phase} {held} {stored} {sensed} {step}");
            let document = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
            let (wave, warnings) = simulate_with_warnings(&document, |_| false).unwrap();
            let value = wave.rows().next().unwrap()[column(&wave, "SM_out")];
            let expected = sample * 1e-7 / step;
            let error = (value - expected).abs();
            assert!(error <= 1e-6 * expected.abs().max(1.0), "{name}: {value}");
            let kept = values(&wave, state, 4.9e-6);
            assert!(
                kept.iter().all(|v| (v - held).abs() < 1e-6),
                "{name}: {kept:?}"
            );
            assert_eq!(
                warnings.len(),
                usize::from(report.is_some()),
                "{name}: {warnings:?}"
            );
            if let Some(message) = report {
                assert_eq!(warnings[0].code, "sourceStorageConflict");
                assert_eq!(warnings[0].part_ids, ["ST"]);
                assert!(
                    warnings[0].message.contains(message),
                    "{name}: {warnings:?}"
                );
            }
        }
    }
}

/// The logarithm of a zero state has no value. The first solution does not ask
/// for it, and the first tick at zero gives it one.
#[test]
fn a_function_without_a_value_at_zero_runs_from_the_first_tick() {
    let wave = run(&circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "E": constant(1.0), "S": sampler(0.0), "K": pi(0.0, [0.0, 1.0]),
            "F": {"type": "mathFunction", "parameters": {"inputCount": 1, "expression": "ln(x)"}},
            "Y": {"type": "signalVoltage", "parameters": {}},
            "RY": {"type": "resistor", "record": {"current": true},
                "parameters": {"resistance_ohm": 10}}
        }),
        json!({
            "gnd": ["GND.ref", "Y.n", "RY.n"], "y": ["Y.p", "RY.p"],
            "e": ["E.out", "S.in"], "s": ["S.out", "K.in"],
            "k": ["K.out", "F.in1"], "f": ["F.out", "Y.in"]
        }),
        6e-6,
    ));
    let first = wave.rows().next().unwrap()[column(&wave, "RY_A")];
    assert_close(&[first], &[0.011_f64.ln() / 10.0]);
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
