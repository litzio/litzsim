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

fn bucks() -> Vec<Value> {
    let mut cases = vec![];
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
        circuit["simulation"]["timeStep_s"] = json!(1e-7);
        cases.push(circuit);
    }

    cases
}

#[test]
fn the_first_tick_closes_the_interval_with_the_initial_pi_output() {
    let mut circuit = bucks().remove(2);
    circuit["parts"]["E"] = constant(1.0);
    circuit["parts"]["K"] = transfer("(s+1)/s", &[0.0]);
    let w = run(&circuit);
    // SM samples the electrical solution before K0's first tick at 5 us.
    assert!((values(&w, "SM_out", 1e-13)[0] - 0.3).abs() < 1e-12);
    let k = column(&w, "K_out");
    let at = |t: f64| {
        w.rows()
            .filter(|r| (r[0] - t).abs() < 1e-14)
            .map(|r| r[k])
            .collect::<Vec<_>>()
    };
    // K = 1 + 1/s. Only the direct term sees the first PI update at the tick.
    let held_area = 0.3 * 5e-6;
    let updated = 0.3 + 0.01 + 100.0 * 1e-5;
    let tick = at(5e-6);
    assert_eq!(tick.len(), 2);
    assert!((tick[0] - (0.3 + held_area)).abs() < 1e-12);
    assert!((tick[1] - (updated + held_area)).abs() < 1e-12);
    assert!((at(6e-6)[0] - (updated + held_area + updated * 1e-6)).abs() < 1e-12);
}

fn check_buck(mut circuit: Value, sample: f64, width_us: f64, warnings: usize) {
    circuit["parts"]["PWM"]["record"] = json!({"output":true});
    let d = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
    let (w, a) = simulate_with_warnings(&d, |_| false).unwrap();
    assert_eq!(a.len(), warnings, "{a:?}");
    let sm = values(&w, "SM_out", 1e-13)[0];
    assert!((sm - sample).abs() < 1e-5, "SM {sm} expected {sample}");
    if width_us == 3. && sample == 0.3 {
        let current = *values(&w, "L1_A", 3.001e-6).last().unwrap();
        assert!((current - 1.088690).abs() < 1e-6);
    }
    let pwm = column(&w, "PWM_out");
    let width = w.rows().find(|r| r[pwm] == 0.).map_or(10., |r| r[0] * 1e6);
    assert!(
        (width - width_us).abs() < 1e-6,
        "width {width} expected {width_us}"
    );
}
#[test]
fn initial_command_reaches_the_buck_through_unity_paths() {
    for (i, c) in bucks().into_iter().enumerate() {
        let v = if i < 4 { 0.3 } else { 0.1 };
        check_buck(c, v, 10. * v, 0);
    }
}
#[test]
fn expression_and_state_limits_set_the_first_pulse() {
    let base = &bucks()[0];
    for (i, expr) in [
        "0.2*cos(x)",
        "max(x,0.3)",
        "min(1+x,0.4)",
        "0.5/(1+x)",
        "0.6*exp(x)",
        "0.7+x*x",
        "0.8-2*x",
        "0.9+sin(x)",
    ]
    .iter()
    .enumerate()
    {
        let mut c = base.clone();
        c["parts"]["K"] =
            json!({"type":"mathFunction","parameters":{"expression":expr,"inputCount":1}});
        c["nets"]["s"][1] = json!("K.in1");
        let width = (i + 2) as f64;
        check_buck(c, width / 10., width, 0);
    }
    for (initial, min, max, mode, v) in [
        (0.3, 0., 1., "clamp", 0.3),
        (2., 0., 1., "clamp", 1.),
        (0., 0.1, 0.3, "wrap", 0.2),
    ] {
        let mut c = base.clone();
        c["parts"]["K"] =
            json!({"type":"integrator","parameters":{"initialValue":initial,"min":min,"max":max}});
        if mode == "wrap" {
            c["parts"]["K"]["parameters"]["limitMode"] = json!(mode);
        }
        check_buck(c, v, v * 10., 0);
    }
    let mut c = base.clone();
    c["parts"]["K"] = pi(2., [0., 1.]);
    check_buck(c, 1., 10., 0);
    for id in ["R1", "RY"] {
        let mut c = base.clone();
        c["parts"]["K"] = pi(10., [0., 20.]);
        c["parts"][id] = json!({"type":"variableResistor","parameters":{}});
        c["nets"]["k"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{id}.r")));
        check_buck(c, 10., 10., 0);
    }
}

#[test]
fn exact_zero_removes_a_sensor_dependency_but_a_small_gain_does_not() {
    for (expr, gate, expected, width, count) in [
        ("x1+0*x2", false, 0.3, 3., 0),
        ("x1+1e-12*x2", false, 0., 0., 1),
        ("x1*(x2/12)", false, 0., 0., 1),
        ("x1", true, 12., 3., 0),
        ("x1+1e-12*x2", true, 6., 3.00000025, 1),
    ] {
        let mut c = bucks().remove(0);
        c["parts"]["N"] = c["parts"]["M"].clone();
        c["nets"]["input"]
            .as_array_mut()
            .unwrap()
            .push(json!("N.p"));
        c["nets"]["ground"]
            .as_array_mut()
            .unwrap()
            .push(json!("N.n"));
        c["parts"]["A"] =
            json!({"type":"mathFunction","parameters":{"expression":expr,"inputCount":2}});
        c["nets"]["k"] = json!(["K.out", "A.in1"]);
        c["nets"]["u"] = json!(["N.out", "A.in2"]);
        c["nets"]["a"] = json!(["A.out", "Y.in"]);
        if gate {
            c["nets"]["a"] = json!(["A.out", "PWM.plus"]);
            c["nets"]["e"] = json!(["E.out", "S.in", "Y.in"]);
            c["nets"]["y"] = json!(["Y.p", "RY.p"]);
            c["nets"]["sw"].as_array_mut().unwrap().push(json!("M.p"));
            c["nets"]["duty"] = json!(["SM.out"]);
            c["parts"]["PWM"] = json!({"type":"comparator","parameters":{}});
            c["parts"]["T"] = json!({"type":"carrier","parameters":{"frequency_Hz":100000,"amplitude_pp":1,"phase_deg":0,"waveform":1,"offset":0.5}});
            c["nets"]["t"] = json!(["T.out", "PWM.minus"]);
        }
        check_buck(c, expected, width, count);
    }
}

#[test]
fn branch_before_and_after_first_tick_preserves_every_row() {
    use litzsim_core::{circuit::batch::Resistances, solver::BranchPoint};
    let mut c = bucks().remove(0);
    c["parts"]["E"] = constant(1.);
    let d = Document::from_bytes(&serde_json::to_vec(&c).unwrap()).unwrap();
    let wave = run(&c);
    for t in [4.9e-6, 5.1e-6] {
        let branch = BranchPoint::solve(&d, t, |_| false).unwrap();
        let (resumed, ..) = branch
            .resume(&Resistances::default(), &mut None, |_| false)
            .unwrap();
        assert!(resumed.rows().eq(wave.rows()), "at {t}");
    }
    for id in ["K", "SM", "S"] {
        c["parts"][id].as_object_mut().unwrap().remove("record");
    }
    let off = run(&c);
    let electrical = |w: &Waveform| {
        let i = column(w, "L1_A");
        let mut rows = Vec::new();
        for r in w.rows() {
            if rows.last().is_some_and(|p: &(f64, f64)| p.0 == r[0]) {
                rows.pop();
            }
            rows.push((r[0], r[i]));
        }
        rows
    };
    assert_eq!(electrical(&wave), electrical(&off));
}

#[test]
fn load_capture_and_division_have_independent_warnings() {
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
            1e-5,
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
        let d = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
        let (w, a) = simulate_with_warnings(&d, |_| false).unwrap();
        assert_eq!(values(&w, "SM_out", 1e-13)[0], 10.);
        let current = *values(&w, "R_A", 3.001e-6).last().unwrap();
        assert!((current - if capacitor { 0.129582354 } else { 0.5 }).abs() < 1e-9);
        if capacitor {
            assert!(a.is_empty());
        } else {
            assert_eq!(a.len(), 1);
            assert_eq!(a[0].code, "temporaryDrive");
            assert!(a[0].part_ids.iter().any(|id| id == "Y"));
            assert!((values(&w, "SM_out", 11e-6).last().unwrap() - 9.5).abs() < 1e-9);
        }
        if !capacitor && power.is_none() {
            let mut delayed = circuit.clone();
            delayed["parts"]["SM"] = sampler(180.);
            let d = Document::from_bytes(&serde_json::to_vec(&delayed).unwrap()).unwrap();
            let (w, a) = simulate_with_warnings(&d, |_| false).unwrap();
            assert_eq!(values(&w, "SM_out", 3.01e-6)[0], 0.);
            assert_eq!(a.len(), 1);
            assert_eq!(a[0].code, "divisionByZero");
            let mut zero = circuit.clone();
            zero["parts"]["Z"] = constant(0.);
            zero["nets"]["s"] = json!(["Z.out", "X.in2"]);
            zero["nets"]["sm"] = json!(["SM.out"]);
            let d = Document::from_bytes(&serde_json::to_vec(&zero).unwrap()).unwrap();
            let (w, a) = simulate_with_warnings(&d, |_| false).unwrap();
            assert_eq!(values(&w, "SM_out", 1e-13)[0], 10.);
            assert_eq!(a.len(), 2);
            assert_eq!(a[0].code, "temporaryDrive");
            assert_eq!(a[1].code, "divisionByZero");
            for initial in [0., 10.] {
                circuit["parts"]["Z"] = pi(initial, [0., 20.]);
                let params = &mut circuit["parts"]["Z"]["parameters"];
                params["sampleClock"] = sampler(180.)["parameters"]["soc"].clone();
                params["kp"] = json!(0);
                params["ki"] = json!(0);
                circuit["nets"]["b"] = json!(["B.out", "X.in1", "Z.in"]);
                circuit["nets"]["s"] = json!(["Z.out", "X.in2"]);
                circuit["nets"]["sm"] = json!(["SM.out"]);
                let d = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
                let (w, a) = simulate_with_warnings(&d, |_| false).unwrap();
                assert_eq!(
                    values(&w, "SM_out", 1e-13)[0],
                    if initial == 0. { 10. } else { 9.5 }
                );
                if initial == 0. {
                    assert_eq!(a.len(), 2);
                    assert_eq!(a[1].code, "divisionByZero");
                    assert_eq!(a[1].part_ids, ["X"]);
                } else {
                    assert!(a.is_empty());
                }
            }
        }
    }
}
#[test]
fn first_sample_and_accepted_storage_jumps_are_distinct() {
    for h in [1e-7, 5e-8] {
        for case in 0..5 {
            let initial = if case == 3 { 5. } else { 10. };
            let gain = if case == 1 { 0 } else { 1 };
            let mut c = circuit(
                json!({
                "GND":{"type":"ground","parameters":{}},
                "E":constant(10.),"K":sampler(0.),"SM":sampler(0.),
                "Y":{"type":"signalVoltage","parameters":{}},
                "M":{"type":"currentSensor","parameters":{"gain":gain}},
                "C":{"type":"capacitor","parameters":{"initialVoltage_V":initial,"capacitance_F":1e-5,"esr_ohm":0}}
                }),
                json!({"g":["GND.ref","C.n","Y.n"],"e":["E.out","K.in"],"k":["K.out","Y.in"],"y":["Y.p","M.p"],"c":["M.n","C.p"],"m":["M.out","SM.in"],"sm":["SM.out"]}),
                12e-6,
            );
            c["simulation"]["timeStep_s"] = json!(h);
            let step = |before, after| json!({"type":"step","parameters":{"before":before,"after":after,"stepTime_s":5e-6}});
            match case {
                0 | 1 => {
                    c["parts"]["T"] = step(0, 5);
                    c["parts"]["V2"] = c["parts"]["Y"].clone();
                    c["parts"]["C2"] = c["parts"]["C"].clone();
                    c["parts"]["C2"]["parameters"]["initialVoltage_V"] = json!(0);
                    c["parts"]["C2"]["record"] = json!({"current":true});
                    c["nets"]["g"] = json!(["GND.ref", "C.n", "Y.n", "C2.n", "V2.n"]);
                    c["nets"]["t"] = json!(["T.out", "V2.in"]);
                    c["nets"]["c2"] = json!(["C2.p", "V2.p"]);
                }
                2 | 3 => {
                    c["parts"]["K"] = pi(10., [0., 20.]);
                    let params = &mut c["parts"]["K"]["parameters"];
                    params["kp"] = json!(0);
                    params["ki"] = json!(0);
                    params["sampleClock"] = sampler(180.)["parameters"]["soc"].clone();
                }
                _ => c["parts"]["E"] = step(10, 15),
            }
            let d = Document::from_bytes(&serde_json::to_vec(&c).unwrap()).unwrap();
            let (w, a) = simulate_with_warnings(&d, |_| false).unwrap();
            let expected = [-10., 0., 0., 5., -10.][case] * 1e-5 / (h * 1e-4);
            assert!((values(&w, "SM_out", 1e-13)[0] - expected).abs() < 1e-6);
            assert_eq!(a.len(), [3, 2, 0, 1, 2][case], "{case}: {a:?}");
            let first_sample = case == 0 || case == 4;
            if first_sample {
                assert_eq!(a[0].code, "firstSampleConflict");
                assert_eq!(a[0].part_ids, ["C"]);
                assert!(a[0].message.starts_with("At 0 s "));
            }
            let edge = (5e-6 / h).round() * h;
            if case != 2 {
                let jump = &a[usize::from(first_sample)];
                assert_eq!(jump.code, "sourceStorageConflict");
                assert_eq!(jump.part_ids, [if case < 2 { "C2" } else { "C" }]);
                let at = [edge, edge, 0., 0., 2. * edge][case];
                assert!(jump.message.contains(&format!("at {at} s.")));
                assert_eq!(jump.message.contains("first sample"), case == 3);
                assert!(jump.current_jump.is_none());
            }
            if case < 2 {
                // The same 5 V step across C2 also leaves a recorded current pair.
                let i = column(&w, "C2_A");
                let mut rows = w.rows().skip_while(|row| row[0] < edge);
                let left = rows.next().unwrap();
                let right = rows.next().unwrap();
                let next = rows.next().unwrap();
                assert_eq!((left[0], right[0]), (edge, edge));
                // C ΔV / (h × 10⁻⁴) for 10 µF and 5 V.
                assert_eq!((left[i], right[i]), (0., 0.5 / h));
                let current = a.last().unwrap();
                assert_eq!(current.code, "currentJump");
                assert_eq!(current.part_ids, ["C2"]);
                let record = current.current_jump.as_ref().unwrap();
                assert_eq!(record.count, 1);
                assert_eq!(record.first, record.peak);
                assert_eq!(record.first.time_s, edge);
                assert_eq!(record.first.left_a, left[i]);
                assert_eq!(record.first.right_a, right[i]);
                assert_eq!(record.first.next_interval_s, Some(next[0] - edge));
            }
        }
    }
}
#[test]
fn first_capture_precedes_the_pi_tick_and_feedback() {
    let cases = bucks();
    for (initial, output) in [(0.3, 0.311), (0., 0.011)] {
        let mut c = cases[0].clone();
        c["parts"]["E"] = constant(1.);
        c["parts"]["K"] = pi(initial, [0., 1.]);
        c["parts"]["K"]["parameters"]["sampleClock"] = sampler(0.)["parameters"]["soc"].clone();
        c["nets"]["e"] = json!(["E.out", "S.in", "K.in"]);
        c["nets"]["s"] = json!(["S.out"]);
        assert!((values(&run(&c), "K_out", 1e-13)[0] - output).abs() < 1e-12);
        check_buck(c, initial, 10. * initial, 0);
    }
    for mut c in cases[..2].iter().cloned() {
        c["nets"]["duty"] = json!(["SM.out", "PWM.duty", "K.in"]);
        c["nets"]["s"] = json!(["S.out"]);
        assert!((values(&run(&c), "K_out", 1e-13)[0] - 0.3033).abs() < 1e-12);
        check_buck(c, 0.3, 3., 0);
    }
    for x in [cases[3]["parts"]["X"].clone(), sampler(180.)] {
        let mut c = cases[1].clone();
        c["parts"]["X"] = x;
        c["parts"]["X"]["record"] = json!({"output":true});
        let w = run(&c);
        assert_eq!(*values(&w, "X_out", 5.01e-6).last().unwrap(), 0.3);
        check_buck(c, 0., 0., 0);
    }
    for k in [cases[3]["parts"]["X"].clone(), gain(1.)] {
        let mut c = cases[1].clone();
        c["parts"]["K"] = k;
        c["parts"]["X"] = transfer("1000/(s+1000)", &[0.0002]);
        check_buck(c, 0.2, 2., 0);
    }
}

#[test]
fn only_the_captured_expression_has_to_be_defined() {
    for expr in [
        "x", "-x", "2*x", "x*x", "sin(x)", "x/(1+x)", "x+0.1", "0.1-x", "ln(x)",
    ] {
        let mut c = bucks().remove(0);
        c["parts"]["K"] =
            json!({"type":"mathFunction","parameters":{"expression":expr,"inputCount":1}});
        c["nets"]["s"][1] = json!("K.in1");
        if expr == "ln(x)" {
            let d = Document::from_bytes(&serde_json::to_vec(&c).unwrap()).unwrap();
            let e = simulate(&d, || false).unwrap_err();
            assert!(e.message.contains("K at 0 s"));
            c["parts"]["S"] = sampler(0.);
            c["parts"]["E"] = constant(1.);
        }
        let expected = if expr.contains("0.1") { 0.1 } else { 0. };
        check_buck(c, expected, expected * 10., 0);
    }
}

#[test]
fn fixed_and_computed_duty_and_comparator_start_the_same_way() {
    for mode in 0..4 {
        let mut c = bucks().remove(0);
        c["nets"]["y"] = json!(["Y.p", "RY.p"]);
        c["nets"]["sw"].as_array_mut().unwrap().push(json!("M.p"));
        c["nets"]["duty"] = json!(["SM.out"]);
        match mode {
            0 => {
                c["parts"]["PWM"] =
                    json!({"type":"pwm","parameters":{"frequency_Hz":100000,"duty":0.3}})
            }
            1 | 3 => {
                c["parts"]["B"] = constant(if mode == 1 { 0.3 } else { 0. });
                c["nets"]["b"] = json!(["B.out", "PWM.duty"]);
            }
            _ => {
                c["parts"]["B"] = constant(0.3);
                c["nets"]["b"] = json!(["B.out", "PWM.plus"]);
                c["parts"]["PWM"] = json!({"type":"comparator","parameters":{}});
                c["parts"]["T"] = json!({"type":"carrier","parameters":{"frequency_Hz":100000,"amplitude_pp":1,"phase_deg":0,"waveform":1,"offset":0.5}});
                c["nets"]["t"] = json!(["T.out", "PWM.minus"]);
            }
        }
        if mode == 3 {
            check_buck(c, 6., 0., 0);
        } else {
            check_buck(c, 12., 3., 0);
        }
    }
}

#[test]
fn duty_and_comparator_can_drive_a_source_before_capture() {
    for duty in [false, true] {
        let mut c = bucks().remove(0);
        if duty {
            c["parts"]["A"] = c["parts"]["PWM"].clone();
            c["nets"]["k"] = json!(["K.out", "A.duty"]);
        } else {
            c["parts"]["A"] = json!({"type":"comparator","parameters":{}});
            c["parts"]["B"] = constant(0.2);
            c["nets"]["k"] = json!(["K.out", "A.plus"]);
            c["nets"]["b"] = json!(["B.out", "A.minus"]);
        }
        c["parts"]["G"] = gain(0.3);
        c["nets"]["a"] = json!(["A.out", "G.in"]);
        c["nets"]["g"] = json!(["G.out", "Y.in"]);
        c["parts"]["Y"]["record"] = json!({"voltage":true});
        let y = values(&run(&c), "Y_V", 4e-6);
        assert_eq!(y[0], 0.3);
        assert_eq!(*y.last().unwrap(), if duty { 0. } else { 0.3 });
        check_buck(c, 0.3, 3., 0);
    }
    let mut c = bucks().remove(0);
    c["nets"]["duty"] = json!(["SM.out"]);
    c["nets"]["k"] = json!(["K.out", "Y.in", "PWM.duty"]);
    check_buck(c, 0.3, 3., 0);
}

#[test]
fn step_and_ramp_hold_zero_until_their_first_scheduled_tick() {
    for phase in [0., 180.] {
        let clock = sampler(phase)["parameters"]["soc"].clone();
        for (kind, mut parameters) in [
            (
                "step",
                json!({"stepTime_s":0.00002,"before":0.3,"after":0.7}),
            ),
            (
                "ramp",
                json!({"startTime_s":0,"slope_per_s":100000,"finalValue":1}),
            ),
        ] {
            let mut c = bucks().remove(0);
            parameters["sampleClock"] = clock.clone();
            c["parts"]["K"] = json!({"type":kind,"parameters":parameters,"record":{"output":true}});
            c["nets"]["s"] = json!(["S.out"]);
            let w = run(&c);
            let initial = if phase == 0. && kind == "step" {
                0.3
            } else {
                0.
            };
            assert_eq!(values(&w, "SM_out", 1e-13)[0], initial, "{kind} {phase}");
            let held = values(&w, "K_out", 4.99e-6);
            assert!(!held.is_empty() && held.iter().all(|&x| x == initial));
            // A ramp starts at zero for either phase. Only the delayed
            // clock reads the ramp at 5 us, halfway through the rise.
            let at_five = if phase == 0. {
                initial
            } else if kind == "step" {
                0.3
            } else {
                0.5
            };
            let actual = *values(&w, "K_out", 5.01e-6).last().unwrap();
            assert!((actual - at_five).abs() < 1e-12, "{kind} {phase}: {actual}");
        }
    }
}

fn sampled_bridge() -> Value {
    circuit(
        json!({
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":12}},
            "H":{"type":"nmos","parameters":{},"record":{"voltage":true}},
            "L":{"type":"nmos","parameters":{}},
            "M":{"type":"voltageSensor","parameters":{"gain":1}},
            "S":sampler(0.),
            "N":{"type":"not","parameters":{}}
        }),
        json!({
            "bus":["V.p","H.d"], "ground":["G.ref","V.n","L.s","M.n"],
            "node":["H.s","L.d","M.p"], "sense":["M.out","S.in"],
            "low":["N.out","L.g"]
        }),
        1e-6,
    )
}

// A load that stays at zero throughout the run must not change startup.
fn compare_startup(mut c: Value, expected: f64, quiet: bool) {
    let observe = |v: &Value| {
        let d = Document::from_bytes(v.to_string().as_bytes()).unwrap();
        let (w, warnings) = simulate_with_warnings(&d, |_| false).unwrap();
        let first = w.rows().next().unwrap().to_vec();
        let sample = first[column(&w, "S_out")];
        (first, sample, serde_json::to_value(warnings).unwrap())
    };
    let plain = observe(&c);
    c["parts"]["I"] = json!({"type":"signalCurrent","parameters":{"gain":1}});
    c["parts"]["ST"] =
        json!({"type":"step","parameters":{"stepTime_s":0.001,"before":0,"after":1}});
    c["nets"]["load"] = json!(["ST.out", "I.in"]);
    c["nets"]["bus"].as_array_mut().unwrap().push(json!("I.p"));
    c["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("I.n"));
    assert_eq!(plain, observe(&c));
    assert!((plain.1 - expected).abs() < 1e-9, "{plain:?}");
    if quiet {
        assert_eq!(plain.2, json!([]));
    }
}

#[test]
fn sampler_zero_drives_the_bridge_before_capture_with_or_without_a_source() {
    let mut c = sampled_bridge();
    c["parts"]["K"] =
        json!({"type":"mathFunction","parameters":{"expression":"0.3+0.02*x","inputCount":1}});
    c["parts"]["P"] = json!({"type":"dutyPwm","parameters":{"frequency_Hz":100000}});
    c["nets"]["sample"] = json!(["S.out", "K.in1"]);
    c["nets"]["command"] = json!(["K.out", "P.duty"]);
    c["nets"]["high"] = json!(["P.out", "H.g", "N.in"]);
    // Before capture K = 0.3, so the high switch conducts.
    compare_startup(c, 12., true);
}

#[test]
fn inverted_scheduled_gates_stay_open_before_capture_with_or_without_a_source() {
    for digital in [false, true] {
        let mut c = sampled_bridge();
        if digital {
            c["parts"]["P"] = json!({"type":"digitalPwm","parameters":{
                "frequency_Hz":100000,"socEvent":"zero","isrDelay_s":0,
                "shadowLoad":"zero","deadTime_s":0,"initialDuty":0.3}});
            c["parts"]["D"] = constant(0.3);
            c["nets"]["duty"] = json!(["D.out", "P.duty"]);
        } else {
            c["parts"]["P"] = json!({"type":"phaseShiftPwm","parameters":{
                "minFrequency_Hz":50000,"maxFrequency_Hz":150000,"deadTime_s":0}});
            c["parts"]["F"] = constant(100000.);
            c["parts"]["A"] = constant(180.);
            c["nets"]["freq"] = json!(["F.out", "P.frequency"]);
            c["nets"]["phase"] = json!(["A.out", "P.phase"]);
        }
        c["nets"]["high"] = json!(["P.gateA", "H.g", "N.in"]);
        // Equal off resistances divide the bus in half.
        compare_startup(c.clone(), 6., false);
        c["parts"]["Or"] = json!({"type":"or","parameters":{"inputCount":2}});
        c["parts"]["Zero"] = constant(0.);
        c["nets"]["high"] = json!(["P.gateA", "H.g", "Or.in1"]);
        c["nets"]["zero"] = json!(["Zero.out", "Or.in2"]);
        c["nets"]["logic"] = json!(["Or.out", "N.in"]);
        compare_startup(c, 6., false);
    }
}
