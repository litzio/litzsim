use litzsim_core::circuit::Document;
use litzsim_core::solver::{simulate, simulate_with_warnings};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

const PERIOD: f64 = 1e-5;
const DUTY: f64 = 5.0 / 12.0;
const CYCLES: usize = 200;
const EDGE_TOLERANCE: f64 = 1e-12;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn column(wave: &Waveform, channel: &str) -> usize {
    wave.channels()
        .iter()
        .position(|c| c.name == channel)
        .unwrap()
}

fn buck(intervals: u32, comparator: bool, waveform: u32) -> Value {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    value["simulation"] =
        json!({"timeStep_s": PERIOD / f64::from(intervals), "stopTime_s": CYCLES as f64 * PERIOD});
    value["parts"]["V1"]["parameters"]["voltage_V"] = json!(12);
    value["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(2.5);
    value["parts"]["C1"]["parameters"] = json!({
        "capacitance_F": 220e-6, "initialVoltage_V": 5, "esr_ohm": 0
    });
    value["parts"]["L1"]["parameters"] = json!({
        "inductance_H": 100e-6, "initialCurrent_A": 1.85
    });
    value["parts"]["L1"]["record"] = json!({"current": true});
    value["parts"]["CMD"] = json!({"type": "constant", "parameters": {"value": DUTY}});
    if comparator {
        value["parts"].as_object_mut().unwrap().remove("PWM");
        value["layout"].as_object_mut().unwrap().remove("PWM");
        value["parts"]["CMP1"] =
            json!({"type": "comparator", "parameters": {}, "record": {"output": true}});
        value["parts"]["CAR1"] = carrier(waveform, 100_000.0, 0.0);
        value["nets"]["gate"] = json!(["CMP1.out", "Q1.g"]);
        value["nets"]["command"] = json!(["CMD.out", "CMP1.plus"]);
        value["nets"]["carrier"] = json!(["CAR1.out", "CMP1.minus"]);
    } else {
        value["parts"]["PWM"] = json!({
            "type": "dutyPwm", "parameters": {"frequency_Hz": 100_000}, "record": {"output": true}
        });
        value["nets"]["command"] = json!(["CMD.out", "PWM.duty"]);
    }
    value
}

fn carrier(waveform: u32, frequency: f64, phase: f64) -> Value {
    json!({
        "type": "carrier",
        "parameters": {"waveform": waveform, "frequency_Hz": frequency, "amplitude_pp": 1, "offset": 0.5, "phase": phase}
    })
}

fn gate_edges(wave: &Waveform, signal: &str) -> Vec<(f64, f64)> {
    let gate = column(wave, signal);
    let mut edges = Vec::new();
    let mut previous = 0.0;
    let mut time = 0.0;
    for row in wave.rows() {
        if row[0] >= CYCLES as f64 * PERIOD {
            break;
        }
        if row[gate] != previous {
            assert_eq!(
                row[0], time,
                "each transition has both limits, except at zero"
            );
            edges.push((row[0], row[gate]));
        }
        previous = row[gate];
        time = row[0];
    }
    edges
}

// exp(h*A)·state via its convergent power series. Augment [v,i] by
// their time integrals and a constant coordinate for the ON forcing.
fn reference_segment(state: &mut [f64; 5], h: f64, on: bool) {
    let mut term = *state;
    for n in 1..=24 {
        let [v, i, _, _, one] = term;
        let vin = if on { 12.0 * one } else { 0.0 };
        term =
            [(i - v / 2.5) / 220e-6, (vin - v) / 100e-6, v, i, 0.0].map(|x| x * (h / f64::from(n)));
        for (total, next) in state.iter_mut().zip(term) {
            *total += next;
        }
    }
}

fn reference_averages(width: f64) -> Vec<[f64; 2]> {
    let mut state = [5.0, 1.85, 0.0, 0.0, 1.0];
    (0..CYCLES)
        .map(|_| {
            state[2] = 0.0;
            state[3] = 0.0;
            reference_segment(&mut state, width, true);
            assert!(state[1] > 0.0);
            reference_segment(&mut state, PERIOD - width, false);
            assert!(state[1] > 0.0);
            [state[2] / PERIOD, state[3] / PERIOD]
        })
        .collect()
}

fn measured_averages(wave: &Waveform) -> (Vec<[f64; 2]>, f64) {
    let cycles = (wave.rows().last().unwrap()[0] / PERIOD).round() as usize;
    let mut averages = vec![[0.0; 2]; cycles];
    let columns = ["VC_V", "L1_A"].map(|name| column(wave, name));
    let mut rows = wave.rows();
    let mut left = rows.next().unwrap();
    let mut min_current = left[columns[1]];
    for right in rows {
        min_current = min_current.min(right[columns[1]]);
        if right[0] != left[0] {
            let start = ((left[0] / PERIOD) as usize).min(cycles - 1);
            let end = ((right[0] / PERIOD) as usize).min(cycles - 1);
            for (k, average) in averages.iter_mut().enumerate().take(end + 1).skip(start) {
                let a = left[0].max(k as f64 * PERIOD);
                let b = right[0].min((k + 1) as f64 * PERIOD);
                if b <= a {
                    continue;
                }
                let center = (a + (b - a) / 2.0 - left[0]) / (right[0] - left[0]);
                for (integral, column) in average.iter_mut().zip(columns) {
                    let mean = left[column] + center * (right[column] - left[column]);
                    *integral += mean * ((b - a) / PERIOD);
                }
            }
        }
        left = right;
    }
    assert!(min_current > 0.0);
    (averages, min_current)
}

#[test]
fn ccm_buck_matches_quantized_edges_and_independent_pulse_solutions() {
    let mut delays = Vec::new();
    for n in [32, 128, 512] {
        let step = PERIOD / f64::from(n);
        let width = (DUTY * f64::from(n)).ceil() * step;
        let mut averages = Vec::new();
        for (comparator, pulse_width) in [(false, DUTY * PERIOD), (true, width)] {
            let wave = simulate(&document(&buck(n, comparator, 1)), || false).unwrap();
            let edges = gate_edges(&wave, if comparator { "CMP1_out" } else { "PWM_out" });
            assert_eq!(edges.len(), 2 * CYCLES);
            let mut edge_error = 0.0_f64;
            for (k, pair) in edges.chunks_exact(2).enumerate() {
                let start = k as f64 * PERIOD;
                let expected_fall = if comparator {
                    start + width
                } else {
                    (k as f64 + DUTY) * PERIOD
                };
                let rise_error = (pair[0].0 - start).abs();
                let fall_error = (pair[1].0 - expected_fall).abs();
                assert_eq!([pair[0].1, pair[1].1], [1.0, 0.0]);
                edge_error = edge_error.max(rise_error).max(fall_error);
                assert!(rise_error <= EDGE_TOLERANCE && fall_error <= EDGE_TOLERANCE);
                if comparator {
                    let delay = pair[1].0 - (k as f64 + DUTY) * PERIOD;
                    assert!((0.0..=step).contains(&delay));
                    if k == 0 {
                        delays.push(delay);
                    }
                }
            }
            let (observed, min_current) = measured_averages(&wave);
            let reference = reference_averages(pulse_width);
            let mut max_error = [0.0_f64; 2];
            for (actual, expected) in observed.iter().zip(&reference) {
                for axis in 0..2 {
                    let error = (actual[axis] - expected[axis]).abs();
                    max_error[axis] = max_error[axis].max(error);
                    assert!(
                        error <= 0.01,
                        "N={n}, comparator={comparator}, axis {axis}: {error}"
                    );
                }
            }
            println!(
                "N={n}, comparator={comparator}, edge error {edge_error:.4e} s, average errors {max_error:?}, min iL {min_current:.8} A"
            );
            averages.push((observed, reference));
        }
        let [(pwm, ideal), (cmp, quantized)] = averages.as_slice() else {
            unreachable!()
        };
        for k in 0..CYCLES {
            for axis in 0..2 {
                assert!(
                    (cmp[k][axis] - pwm[k][axis]).abs()
                        <= (quantized[k][axis] - ideal[k][axis]).abs() + 0.02
                );
            }
        }
    }
    let ratios: Vec<_> = delays.windows(2).map(|pair| pair[0] / pair[1]).collect();
    println!("First-cycle crossing delays {delays:?} s, reduction ratios {ratios:?}");
    assert!(ratios.iter().all(|ratio| (3.9..=4.1).contains(ratio)));
}

#[test]
fn carrier_phase_polarity_and_comparator_ties_follow_the_formula() {
    for (waveform, phase, expected) in [
        (0, 0.0, [0.0, 0.5, 1.0, 0.5, 0.0]),
        (0, 0.25, [0.5, 1.0, 0.5, 0.0, 0.5]),
        (1, 0.0, [0.0, 0.25, 0.5, 0.75, 0.0]),
        (1, 0.25, [0.25, 0.5, 0.75, 0.0, 0.25]),
    ] {
        for (swapped, threshold) in [
            (false, 0.5),
            (true, 0.5),
            (false, 1.0),
            (false, 1.5),
            (false, 0.0),
        ] {
            let mut value = json!({
                "version": 4, "simulation": {"timeStep_s": 0.25, "stopTime_s": 1.0},
                "parts": {
                    "CAR": carrier(waveform, 1.0, phase),
                    "CMP": {"type": "comparator", "parameters": {}, "record": {"output": true}},
                    "CMD": {"type": "constant", "parameters": {"value": threshold}}
                },
                "nets": {}, "layout": {}
            });
            value["parts"]["CAR"]["record"] = json!({"output": true});
            let [plus, minus] = if swapped {
                ["CAR.out", "CMD.out"]
            } else {
                ["CMD.out", "CAR.out"]
            };
            value["nets"] = json!({"p": [plus, "CMP.plus"], "n": [minus, "CMP.minus"]});
            let wave = simulate(&document(&value), || false).unwrap();
            for (k, level) in expected.into_iter().enumerate() {
                let row = wave
                    .rows()
                    .rev()
                    .find(|row| row[0] == k as f64 / 4.0)
                    .unwrap();
                assert_eq!(row[column(&wave, "CAR_out")], level);
                let on = if swapped {
                    level > threshold
                } else {
                    threshold > level
                };
                assert_eq!(row[column(&wave, "CMP_out")], f64::from(on));
            }
        }
    }
    let mut value = buck(32, true, 0);
    value["parts"]["CMD"]["parameters"]["value"] = json!(0.5);
    let wave = simulate(&document(&value), || false).unwrap();
    let edges = gate_edges(&wave, "CMP1_out");
    assert_eq!(edges.len(), 2 * CYCLES + 1);
    for (k, pair) in edges[1..].chunks_exact(2).enumerate() {
        let start = k as f64 * PERIOD;
        assert_eq!([pair[0].1, pair[1].1], [0.0, 1.0]);
        assert!((pair[0].0 - (start + PERIOD / 4.0)).abs() <= EDGE_TOLERANCE);
        assert!((pair[1].0 - (start + 3.0 * PERIOD / 4.0 + PERIOD / 32.0)).abs() <= EDGE_TOLERANCE);
    }
}

#[test]
fn comparator_applies_both_command_changes_inside_one_carrier_cycle() {
    let mut value = buck(32, true, 1);
    value["simulation"]["stopTime_s"] = json!(PERIOD);
    value["parts"]["CMD"] =
        json!({"type": "sum", "parameters": {"inputs": "++", "iconShape": "round"}});
    value["parts"]["START"] = json!({"type": "step", "parameters": {"before": 0, "after": 2, "stepTime_s": PERIOD / 4.0}});
    value["parts"]["END"] = json!({"type": "step", "parameters": {"before": 0, "after": -2, "stepTime_s": PERIOD / 2.0}});
    value["nets"]["start"] = json!(["START.out", "CMD.in1"]);
    value["nets"]["end"] = json!(["END.out", "CMD.in2"]);
    let wave = simulate(&document(&value), || false).unwrap();
    assert_eq!(
        gate_edges(&wave, "CMP1_out"),
        [(PERIOD / 4.0, 1.0), (PERIOD / 2.0, 0.0)]
    );
}

#[test]
fn comparator_gates_diagnose_each_unsupported_timing_mode_and_missing_driver() {
    let base = buck(32, true, 1);
    for (kind, needle) in [
        ("task", "simulation.controlTask"),
        ("sampler", "ZOH1 (sampler)"),
        ("dutyPwm", "PWM2 (dutyPwm)"),
    ] {
        let mut value = base.clone();
        match kind {
            "task" => {
                value["simulation"]["controlTask"] =
                    json!({"mode": "fixed", "period_s": PERIOD, "phase": 0})
            }
            "sampler" => {
                value["parts"]["ZOH1"] =
                    json!({"type": kind, "parameters": {"soc": {"mode": "task", "position": 0}}})
            }
            "dutyPwm" => {
                value["parts"]["PWM2"] =
                    json!({"type": kind, "parameters": {"frequency_Hz": 100_000}})
            }
            _ => unreachable!(),
        }
        let error = simulate(&document(&value), || false).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("CMP1"));
        assert!(error.message.contains("CMP1") && error.message.contains(needle));
    }
    let mut value = base;
    value["nets"].as_object_mut().unwrap().remove("gate");
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("Q1"));
    assert!(error.message.contains("Q1.g"));
}

#[test]
fn comparator_gate_integrates_only_elapsed_intervals() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    value["simulation"] = json!({"timeStep_s": 10e-6, "stopTime_s": 25e-6});
    value["parts"].as_object_mut().unwrap().remove("PWM");
    value["layout"].as_object_mut().unwrap().remove("PWM");
    value["parts"]["CMD"] = json!({"type": "constant", "parameters": {"value": 10000}});
    value["parts"]["REF"] = json!({"type": "constant", "parameters": {"value": 0.05}});
    value["parts"]["CMP"] =
        json!({"type": "comparator", "parameters": {}, "record": {"output": true}});
    value["nets"]["gate"] = json!(["CMP.out", "Q1.g"]);
    value["nets"]["reference"] = json!(["REF.out", "CMP.minus"]);
    for (id, kind, parameters) in [
        (
            "INT",
            "integrator",
            json!({"initialValue": 0, "min": -1, "max": 1}),
        ),
        (
            "PI",
            "pi",
            json!({"kp": 0, "ki": 1, "initialIntegral": 0, "min": -1, "max": 1}),
        ),
    ] {
        value["parts"][id] =
            json!({"type": kind, "parameters": parameters, "record": {"output": true}});
        value["nets"]["command"] = json!(["CMD.out", format!("{id}.in")]);
        value["nets"]["integrated"] = json!([format!("{id}.out"), "CMP.plus"]);
        let wave = simulate(&document(&value), || false).unwrap();
        let integrated = column(&wave, &format!("{id}_out"));
        let gate = column(&wave, "CMP_out");
        for (time, expected, high) in [(0.0, 0.0, 0.0), (10e-6, 0.1, 1.0), (25e-6, 0.25, 1.0)] {
            let row = wave.rows().rfind(|row| row[0] == time).unwrap();
            assert!((row[integrated] - expected).abs() < 1e-15);
            assert_eq!(row[gate], high);
        }
        let first_end = wave.rows().find(|row| row[0] == 10e-6).unwrap();
        assert_eq!(first_end[column(&wave, "VC_V")], 0.0);
        let frequency = 1.0 / 12e-6;
        value["parts"]["PWM2"] =
            json!({"type": "pwm", "parameters": {"frequency_Hz": frequency, "duty": 0.5}});
        let wave = simulate(&document(&value), || false).unwrap();
        let integrated = column(&wave, &format!("{id}_out"));
        let gate = column(&wave, "CMP_out");
        let edge = wave.rows().rfind(|row| row[0] == 0.5 / frequency).unwrap();
        assert!((edge[integrated] - 0.06).abs() < 1e-15);
        assert_eq!(edge[gate], 1.0);
        let final_row = wave.rows().last().unwrap();
        assert!((final_row[integrated] - 0.25).abs() < 1e-15);
        value["parts"].as_object_mut().unwrap().remove("PWM2");
        value["parts"].as_object_mut().unwrap().remove(id);
    }
}

#[test]
fn comparator_pi_buck_tracks_five_volts_through_a_ccm_load_step() {
    for intervals in [128, 512] {
        let mut value = buck(intervals, true, 1);
        value["simulation"]["stopTime_s"] = json!(0.03);
        value["parts"]["CMD"]["parameters"]["value"] = json!(5);
        value["parts"]["VS"] = json!({"type": "voltageSensor", "parameters": {"gain": 1}});
        value["parts"]["ERR"] =
            json!({"type": "sum", "parameters": {"inputs": "+-", "iconShape": "round"}});
        value["parts"]["PI"] = json!({"type": "pi", "parameters": {
            "kp": 0.02, "ki": 50, "initialIntegral": DUTY, "min": 0.05, "max": 0.95
        }});
        value["parts"]["R2"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 5}});
        value["parts"]["LOAD"] = json!({"type": "timedSwitch", "parameters": {
            "switchTime_s": 0.01, "initiallyClosed": 0
        }});
        value["nets"]["output"]
            .as_array_mut()
            .unwrap()
            .extend([json!("VS.p"), json!("R2.p")]);
        value["nets"]["ground"]
            .as_array_mut()
            .unwrap()
            .extend([json!("VS.n"), json!("LOAD.n")]);
        value["nets"]["load"] = json!(["R2.n", "LOAD.p"]);
        value["nets"]["command"] = json!(["CMD.out", "ERR.in1"]);
        value["nets"]["feedback"] = json!(["VS.out", "ERR.in2"]);
        value["nets"]["error"] = json!(["ERR.out", "PI.in"]);
        value["nets"]["duty"] = json!(["PI.out", "CMP1.plus"]);
        let start = std::time::Instant::now();
        let wave = simulate(&document(&value), || false).unwrap();
        println!(
            "N={intervals}, in-memory elapsed {:?}, rows {}",
            start.elapsed(),
            wave.rows().len()
        );
        let (averages, min_current) = measured_averages(&wave);
        for (start, end) in [(500, 1000), (2500, 3000)] {
            let window = &averages[start..end];
            let mean = window.iter().map(|a| a[0]).sum::<f64>() / window.len() as f64;
            let max_error = window
                .iter()
                .map(|a| (a[0] - 5.0).abs())
                .fold(0.0, f64::max);
            println!(
                "N={intervals}, cycles {start}..{end}, mean error {:.9} V, max cycle error {max_error:.9} V, min iL {min_current:.9} A",
                (mean - 5.0).abs()
            );
            assert!((mean - 5.0).abs() <= 0.020);
            assert!(max_error <= 0.050);
        }
    }
}

#[test]
fn initial_comparator_feedback_is_read_before_switching_and_only_once() {
    let mut value = buck(32, true, 1);
    value["simulation"]["stopTime_s"] = value["simulation"]["timeStep_s"].clone();
    value["parts"]["CMD"]["parameters"]["value"] = json!(1);
    let independent = simulate(&document(&value), || false).unwrap();
    assert_eq!(
        independent.rows().next().unwrap()[column(&independent, "CMP1_out")],
        1.0
    );
    value["parts"].as_object_mut().unwrap().remove("CAR1");
    value["parts"]["VS"] = json!({
        "type": "voltageSensor", "parameters": {"gain": 1}, "record": {"output": true}
    });
    value["parts"]["VSW"] = json!({"type": "voltmeter", "parameters": {}});
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VS.p"), json!("VSW.p")]);
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VS.n"), json!("VSW.n")]);
    value["nets"]["carrier"] = json!(["VS.out", "CMP1.minus"]);
    let wave = simulate(&document(&value), || false).unwrap();
    let initial = wave.rows().next().unwrap();
    assert_eq!(initial[column(&wave, "VS_out")], 0.0);
    assert_eq!(initial[column(&wave, "CMP1_out")], 1.0);
    assert_eq!(initial[column(&wave, "VSW_V")], 12.0);
    assert_eq!(initial[column(&wave, "L1_A")], 1.85);
    assert_eq!(initial[column(&wave, "VC_V")], 5.0);

    // Only an already-closed gate can provide a path for the initial iL
    // once the freewheel diode is removed.
    value["parts"].as_object_mut().unwrap().remove("D1");
    value["layout"].as_object_mut().unwrap().remove("D1");
    value["nets"]["sw"] = json!(["Q1.s", "L1.p", "VS.p", "VSW.p"]);
    value["nets"]["ground"] = json!(["GND.ref", "V1.n", "C1.n", "R1.n", "VC.n", "VS.n", "VSW.n"]);
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.code, "singularCircuit");
    assert!(
        error.message.contains("L1") && error.message.contains("at 0 s"),
        "{error}"
    );
    value["nets"]["carrier"] = json!(["ZERO.out", "CMP1.minus"]);
    value["parts"]["ZERO"] = json!({"type": "constant", "parameters": {"value": 0}});
    let independent = simulate(&document(&value), || false).unwrap();
    assert_eq!(
        independent.rows().next().unwrap()[column(&independent, "VSW_V")],
        12.0
    );
}

#[test]
fn feedback_and_timed_switch_change_together_using_one_left_limit() {
    let edge = 15e-6_f64;
    let step = 10e-6;
    let mut value = json!({
        "version": 4,
        "simulation": {"timeStep_s": step, "stopTime_s": 30e-6},
        "layout": {},
        "parts": {
            "V5": {"type": "dc", "parameters": {"voltage_V": 5}},
            "V12": {"type": "dc", "parameters": {"voltage_V": 12}},
            "SW": {"type": "timedSwitch", "parameters": {"switchTime_s": edge, "initiallyClosed": 1}},
            "Q": {"type": "nmos", "parameters": {}},
            "L": {"type": "inductor", "parameters": {"inductance_H": 100e-6, "initialCurrent_A": 1}, "record": {"current": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 2.5}},
            "G": {"type": "ground", "parameters": {}},
            "VM": {"type": "voltmeter", "parameters": {}},
            "VS": {"type": "voltageSensor", "parameters": {"gain": 1}, "record": {"output": true}},
            "PI": {"type": "pi", "parameters": {"kp": 1, "ki": 1000, "initialIntegral": 0, "min": -100, "max": 100}, "record": {"output": true}},
            "REF": {"type": "step", "parameters": {"stepTime_s": edge, "before": 6, "after": 4}},
            "CMP": {"type": "comparator", "parameters": {}, "record": {"output": true}}
        },
        "nets": {
            "low": ["V5.p", "SW.p"], "high": ["V12.p", "Q.d"],
            "sw": ["SW.n", "Q.s", "VM.p", "VS.p", "L.p"],
            "load": ["L.n", "R.p"], "g": ["G.ref", "R.n", "V5.n", "V12.n", "VS.n", "VM.n"],
            "fb": ["VS.out", "PI.in"], "command": ["PI.out", "CMP.plus"],
            "reference": ["REF.out", "CMP.minus"], "gate": ["CMP.out", "Q.g"]
        }
    });
    let run = |value: &Value| {
        let (wave, warnings) = simulate_with_warnings(&document(value), |_| false).unwrap();
        assert!(warnings.is_empty());
        wave
    };
    let full = run(&value);
    let [vm, vs, pi, gate, i] =
        ["VM_V", "VS_out", "PI_out", "CMP_out", "L_A"].map(|name| column(&full, name));
    let full_edge: Vec<_> = full.rows().filter(|row| row[0] == edge).collect();
    assert_eq!(full_edge.len(), 2);
    let [left, right] = full_edge[..] else {
        unreachable!()
    };
    assert_eq!([left[vm], right[vm]], [5.0, 12.0]);
    assert_eq!([left[gate], right[gate]], [0.0, 1.0]);
    assert_eq!(right[vs], left[vm]);
    assert!((left[pi] - 5.05).abs() < 1e-12);
    assert!((right[pi] - 5.075).abs() < 1e-12);
    assert_eq!(left[i], right[i]);
    assert!(right[i] > 0.0);
    let next = full.rows().rfind(|row| row[0] == 2.0 * step).unwrap();
    assert_eq!(next[vs], 12.0);
    assert!((next[pi] - 12.135).abs() < 1e-12);
    value["simulation"]["outputStep_s"] = json!(3.0 * step);
    for row in run(&value).rows() {
        assert!(full.rows().any(|other| {
            row.iter()
                .zip(other)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        }));
    }
    for stop in [edge.next_down(), edge, edge.next_up()] {
        value["simulation"]["stopTime_s"] = json!(stop);
        for stride in [None, Some(3.0 * step)] {
            let simulation = value["simulation"].as_object_mut().unwrap();
            if let Some(stride) = stride {
                simulation.insert("outputStep_s".into(), json!(stride));
            } else {
                simulation.remove("outputStep_s");
            }
            let short = run(&value);
            let rows: Vec<_> = short.rows().filter(|row| row[0] == stop).collect();
            assert_eq!(rows.len(), 2);
            for (short, long) in rows.iter().zip(&full_edge) {
                assert!(
                    short[1..]
                        .iter()
                        .zip(&long[1..])
                        .all(|(a, b)| (a - b).abs() < 1e-12)
                );
            }
        }
    }
}

#[test]
fn comparator_final_switch_rows_match_continuation_and_recording_stride() {
    let mut value = buck(32, true, 1);
    let edge = (DUTY * 32.0).ceil() * (PERIOD / 32.0);
    let longer = edge + PERIOD / 64.0;
    let until = |value: &mut Value, stop| {
        value["simulation"]["stopTime_s"] = json!(stop);
        let (wave, warnings) = simulate_with_warnings(&document(value), |_| false).unwrap();
        assert!(warnings.is_empty());
        wave
    };
    let full = until(&mut value, longer);
    let right = full.rows().filter(|row| row[0] == edge).last().unwrap();
    let gate = column(&full, "CMP1_out");
    let pair = |wave: &Waveform| {
        wave.rows()
            .filter(|row| (row[0] - edge).abs() <= 8.0 * f64::EPSILON * edge)
            .map(<[f64]>::to_vec)
            .collect::<Vec<_>>()
    };
    let continued = pair(&full);
    assert_eq!(continued.len(), 2);
    for stop in [edge.next_down(), edge, edge.next_up()] {
        for stride in [None, Some(3.0 * PERIOD / 32.0)] {
            if let Some(stride) = stride {
                value["simulation"]["outputStep_s"] = json!(stride);
            } else {
                value["simulation"]
                    .as_object_mut()
                    .unwrap()
                    .remove("outputStep_s");
            }
            let short = until(&mut value, stop);
            let rows = pair(&short);
            assert_eq!(rows.len(), 2);
            assert_eq!([rows[0][0], rows[1][0]], [stop; 2]);
            assert_eq!([rows[0][gate], rows[1][gate]], [1.0, 0.0]);
            for (short, long) in rows.iter().zip(&continued) {
                for (actual, expected) in short[1..].iter().zip(&long[1..]) {
                    assert!((actual - expected).abs() < 1e-12);
                }
            }
            assert!(
                short
                    .rows()
                    .filter(|row| row[0] < stop && row[0] != edge)
                    .all(|short| full
                        .rows()
                        .any(|long| std::iter::zip(short, long)
                            .all(|(a, b)| a.to_bits() == b.to_bits())))
            );
        }
    }
    assert_eq!(right[gate], 0.0);
    assert_eq!(full.rows().last().unwrap()[0], longer);
}

#[test]
fn comparator_right_limit_diagnoses_final_and_unrecorded_shorts() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/rc-load-step.litzsim")).unwrap();
    value["parts"].as_object_mut().unwrap().remove("R2");
    value["layout"].as_object_mut().unwrap().remove("R2");
    value["nets"].as_object_mut().unwrap().remove("branch");
    let edge = 755e-6_f64;
    value["simulation"]["timeStep_s"] = json!(edge / 151.0);
    value["parts"]["SW1"] = json!({"type": "nmos", "parameters": {}});
    value["parts"]["REF"] =
        json!({"type": "step", "parameters": {"stepTime_s": edge, "before": 10, "after": -1}});
    value["parts"]["VS"] = json!({"type": "voltageSensor", "parameters": {"gain": 1}});
    value["parts"]["CMP1"] =
        json!({"type": "comparator", "parameters": {}, "record": {"output": true}});
    value["nets"]["ground"] = json!(["V1.n", "C1.n", "GND.ref", "SW1.s", "VS.n"]);
    value["nets"]["output"] = json!(["R1.n", "C1.p", "SW1.d", "VS.p"]);
    value["nets"]["gate"] = json!(["CMP1.out", "SW1.g"]);
    value["nets"]["plus"] = json!(["VS.out", "CMP1.plus"]);
    value["nets"]["minus"] = json!(["REF.out", "CMP1.minus"]);
    for stop in [edge.next_down(), edge, edge.next_up(), edge + 20e-6] {
        value["simulation"]["stopTime_s"] = json!(stop);
        let mut first = None;
        for stride in [None, Some(4.0 * edge / 151.0)] {
            if let Some(stride) = stride {
                value["simulation"]["outputStep_s"] = json!(stride);
            } else {
                value["simulation"]
                    .as_object_mut()
                    .unwrap()
                    .remove("outputStep_s");
            }
            let error = simulate(&document(&value), || false).unwrap_err();
            assert_eq!(error.code, "singularCircuit");
            assert!(error.message.contains("Ideal voltage constraint loop"));
            assert!(error.message.contains("SW1") && error.message.contains("C1"));
            let at = if stop <= edge.next_up() {
                stop
            } else {
                151.0 * (edge / 151.0)
            };
            assert!(error.message.contains(&format!("at {at} s")), "{error}");
            let error = json!(error);
            assert_eq!(&error, first.get_or_insert_with(|| error.clone()));
        }
    }
}
