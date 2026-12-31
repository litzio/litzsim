use super::document;
use litzsim_core::circuit::Document;
use litzsim_core::solver::{
    ROOT_TIME_TOLERANCE, simulate, simulate_with_details, simulate_with_warnings,
};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

const PERIOD: f64 = 1e-5;
const DUTY: f64 = 5.0 / 12.0;
const CYCLES: usize = 200;
const EDGE_TOLERANCE: f64 = 1e-12;
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;

mod wave;
use wave::column;

fn buck(intervals: u32, comparator: bool, waveform: u32) -> Value {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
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
        "parameters": {"waveform": waveform, "frequency_Hz": frequency, "amplitude_pp": 1, "offset": 0.5, "phase_deg": phase * 360.0}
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
fn ccm_buck_matches_analytic_edges_and_independent_pulse_solutions() {
    let pulse_width = DUTY * PERIOD;
    let reference = reference_averages(pulse_width);
    for n in [10, 32, 128, 512] {
        for comparator in [false, true] {
            let wave = simulate(&document(&buck(n, comparator, 1)), || false).unwrap();
            let edges = gate_edges(&wave, if comparator { "CMP1_out" } else { "PWM_out" });
            assert_eq!(edges.len(), 2 * CYCLES);
            for (k, pair) in edges.chunks_exact(2).enumerate() {
                let start = k as f64 * PERIOD;
                assert_eq!([pair[0].1, pair[1].1], [1.0, 0.0]);
                assert!((pair[0].0 - start).abs() <= EDGE_TOLERANCE);
                assert!((pair[1].0 - (start + pulse_width)).abs() <= EDGE_TOLERANCE);
            }
            let (observed, min_current) = measured_averages(&wave);
            for (actual, expected) in observed.iter().zip(&reference) {
                for axis in 0..2 {
                    assert!(
                        (actual[axis] - expected[axis]).abs() <= 0.01,
                        "N={n}, comparator={comparator}, axis {axis}: {actual:?} vs {expected:?}"
                    );
                }
            }
            assert!(min_current > 0.0);
        }
    }
}

fn short_comparator_buck() -> Document {
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    value["simulation"] = json!({"timeStep_s": 1e-6, "stopTime_s": 5e-6});
    document(&value)
}

#[test]
fn comparator_root_stops_within_the_event_time_budget() {
    let document = short_comparator_buck();
    let wave = simulate(&document, || false).unwrap();
    let edges = gate_edges(&wave, "CMP1_out");
    let &[(0.0, 1.0), (fall, 0.0)] = edges.as_slice() else {
        panic!("expected one pulse: {edges:?}");
    };
    let error = (fall - DUTY * PERIOD).abs();
    assert!(error <= EDGE_TOLERANCE, "edge error {error:e} s");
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
                "version": 19, "simulation": {"timeStep_s": 0.25, "stopTime_s": 1.0},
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
                // At a tie compare the open interval on the right. This
                // also checks that a tangent touch does not add a pulse.
                let position = (k as f64 / 4.0 + phase + 1e-9).fract();
                let right = if waveform == 1 {
                    position
                } else {
                    1.0 - (2.0 * position - 1.0).abs()
                };
                let on = if swapped {
                    right > threshold
                } else {
                    threshold > right
                };
                assert_eq!(
                    row[column(&wave, "CMP_out")],
                    f64::from(on),
                    "waveform={waveform}, phase={phase}, swapped={swapped}, threshold={threshold}, tick={k}"
                );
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
        assert!((pair[1].0 - (start + 3.0 * PERIOD / 4.0)).abs() <= EDGE_TOLERANCE);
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
fn sampler_and_gate_observe_the_correct_sides_of_close_comparator_edges() {
    for (waveform, command, crossing, high_before) in
        [(1, 0.425, 4.25e-6, 1.0), (0, 0.99, 5.05e-6, 0.0)]
    {
        let mut value = buck(10, true, waveform);
        value["simulation"]["stopTime_s"] = json!(9e-6);
        value["parts"]["CMD"]["parameters"]["value"] = json!(command);
        let alone = gate_edges(&simulate(&document(&value), || false).unwrap(), "CMP1_out");
        for delay in [0.0, 0.3e-12] {
            let mut value = value.clone();
            value["parts"]["ZOH"] = json!({
                "type":"sampler", "parameters":{"soc":{"mode":"fixed","phase_deg":180,"frequency_Hz":0.5/(crossing+delay)}},
                "record":{"output":true}
            });
            value["parts"]["GAIN"] =
                json!({"type":"gain","parameters":{"gain":1},"record":{"output":true}});
            value["nets"]["gate"]
                .as_array_mut()
                .unwrap()
                .extend([json!("ZOH.in"), json!("GAIN.in")]);
            let wave = simulate(&document(&value), || false).unwrap();
            let [cmp, zoh, gain] =
                ["CMP1_out", "ZOH_out", "GAIN_out"].map(|name| column(&wave, name));
            let edges = gate_edges(&wave, "CMP1_out");
            let edge = edges
                .iter()
                .find(|(time, level)| {
                    (*time - crossing).abs() < 1e-12 && *level == 1.0 - high_before
                })
                .unwrap()
                .0;
            assert!((edge - crossing).abs() < 1e-12);
            // The recording-only SOC does not move the edge, even within
            // the root tolerance of the crossing.
            assert_eq!(gate_edges(&wave, "CMP1_out"), alone);
            let at_soc = crossing + delay;
            let row = wave
                .rows()
                .rfind(|row| (row[0] - at_soc).abs() <= 8.0 * f64::EPSILON * at_soc)
                .unwrap();
            assert_eq!(
                row[zoh],
                if delay == 0.0 {
                    high_before
                } else {
                    1.0 - high_before
                }
            );
            // An SOC at the crossing reads the left level before the edge.
            assert_eq!(
                row[cmp],
                if delay == 0.0 {
                    high_before
                } else {
                    1.0 - high_before
                }
            );
            assert_eq!(row[gain], row[cmp]);
            assert_eq!(edge < row[0], delay != 0.0);
        }
    }
}

#[test]
fn mixed_gates_keep_independent_edge_times_and_output_grid() {
    let step = 1e-6;
    let mut value = buck(10, true, 1);
    value.as_object_mut().unwrap().remove("routes");
    value["simulation"]["timeStep_s"] = json!(step);
    value["simulation"]["stopTime_s"] = json!(13e-6);
    value["parts"]["CMD"]["parameters"]["value"] = json!(0.425);
    let digital = buck(10, false, 1);
    for id in ["Q1", "D1", "L1", "C1", "R1", "PWM", "CMD"] {
        value["parts"][format!("DIG_{id}")] = digital["parts"][id].clone();
    }
    value["parts"]["DIG_CMD"]["parameters"]["value"] = json!(0.25);
    for (name, pins) in digital["nets"].as_object().unwrap() {
        let mapped: Vec<_> = pins
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|pin| {
                let pin = pin.as_str().unwrap();
                let (id, _) = pin.split_once('.').unwrap();
                if id == "V1" || id == "GND" || id == "VC" {
                    None
                } else {
                    Some(format!("DIG_{pin}"))
                }
            })
            .collect();
        if name == "ground" || name == "input" {
            value["nets"][name]
                .as_array_mut()
                .unwrap()
                .extend(mapped.into_iter().map(Value::from));
        } else {
            value["nets"][format!("dig_{name}")] = json!(mapped);
        }
    }
    value["parts"]["ZOH"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":0.5/4.5e-6,"phase_deg":180}}});
    value["nets"]["gate"]
        .as_array_mut()
        .unwrap()
        .push(json!("ZOH.in"));
    let (wave, _, details) = simulate_with_details(&document(&value), |_| false).unwrap();
    assert_eq!(details.applied_s, step);
    for (id, time) in [("CMP1_out", 4.25e-6), ("DIG_PWM_out", 2.5e-6)] {
        assert!((gate_edges(&wave, id)[1].0 - time).abs() <= EDGE_TOLERANCE);
    }
    value["simulation"]["timeStep_s"] = json!(2.5e-6);
    let (dense, warnings, details) = simulate_with_details(&document(&value), |_| false).unwrap();
    assert_eq!(details.requested_s, 2.5e-6);
    assert_eq!(details.applied_s, 2.5e-6 / 3.0);
    assert_eq!(details.limiting_part_id.as_deref(), Some("CAR1"));
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, "coarseTimeStep");
    assert_eq!(warnings[0].part_ids, ["CAR1", "DIG_PWM"]);
    assert_eq!(warnings[0].time_step_s, details.applied_s);
    value["simulation"]["outputStep_s"] = json!(5e-6);
    let (sparse, _, _) = simulate_with_details(&document(&value), |_| false).unwrap();
    assert!(
        sparse.rows().eq(dense
            .rows()
            .filter(|row| [0., 5e-6, 10e-6, 13e-6].contains(&row[0])))
    );
    let mut digital = buck(10, false, 1);
    digital["simulation"]["timeStep_s"] = json!(2.5e-6);
    digital["parts"]["PWM"]["type"] = json!("pwm");
    digital["parts"]["PWM"]["parameters"]["duty"] = json!(0.5);
    digital["parts"].as_object_mut().unwrap().remove("CMD");
    digital["nets"].as_object_mut().unwrap().remove("command");
    digital["parts"]["ZOH"] = value["parts"]["ZOH"].clone();
    digital["nets"]["gate"]
        .as_array_mut()
        .unwrap()
        .push(json!("ZOH.in"));
    let (_, _, details) = simulate_with_details(&document(&digital), |_| false).unwrap();
    assert_eq!(details.applied_s, details.requested_s);
}

#[test]
fn carrier_divisions_preserve_the_wave_just_below_two_to_the_64() {
    let mut value = buck(10, true, 1);
    value["parts"]["CAR1"] = carrier(1, 1.0, 0.0);
    value["simulation"] = json!({"timeStep_s": 0.1, "stopTime_s": 1});
    let reference = simulate(&document(&value), || false).unwrap();

    let boundary = 0.1 * 2_f64.powi(64);
    value["simulation"]["timeStep_s"] = json!(boundary.next_down());
    let (wave, _, step) = simulate_with_details(&document(&value), |_| false).unwrap();
    assert_eq!(step.applied_s, 0.1);
    assert_eq!(step.limiting_part_id.as_deref(), Some("CAR1"));
    assert_eq!(wave.last_time(), Some(1.0));
    assert_eq!(wave.channels(), reference.channels());
    assert!(
        wave.rows()
            .flatten()
            .map(|x| x.to_bits())
            .eq(reference.rows().flatten().map(|x| x.to_bits()))
    );
}

#[test]
fn carrier_divisions_bound_the_step_even_when_the_period_overflows() {
    let mut value = buck(10, true, 1);
    // A resistive load keeps the electrical solve independent of the huge step.
    for id in ["C1", "L1", "D1"] {
        value["parts"].as_object_mut().unwrap().remove(id);
        value["layout"].as_object_mut().unwrap().remove(id);
    }
    value.as_object_mut().unwrap().remove("routes");
    value["nets"].as_object_mut().unwrap().remove("sw");
    value["nets"]["ground"] = json!(["GND.ref", "V1.n", "R1.n", "VC.n"]);
    value["nets"]["output"] = json!(["Q1.s", "R1.p", "VC.p"]);
    value["parts"]["CAR1"] = carrier(1, 5e-309, 0.0);
    value["simulation"] = json!({"timeStep_s": 8e307, "stopTime_s": 8e307});
    let doc = document(&value);
    let query = litzsim_core::solver::integration_step(&doc).unwrap();
    let (wave, _, step) = simulate_with_details(&doc, |_| false).unwrap();
    assert_eq!((query.applied_s, step.applied_s), (2e307, 2e307));
    assert!(
        wave.rows()
            .map(|row| row[0])
            .eq([0.0, 2e307, 4e307, 6e307, 8e307])
    );
}

#[test]
fn carrier_divisions_reject_counts_outside_u64_before_stepping() {
    let mut value = buck(10, true, 1);
    value["parts"]["CAR1"] = carrier(1, 1.0, 0.0);
    for requested in [0.1 * 2_f64.powi(64), 1e20, f64::MAX] {
        value["simulation"] = json!({"timeStep_s": requested, "stopTime_s": 1});
        let doc = document(&value);
        let run = simulate(&doc, || panic!("entered time loop")).unwrap_err();
        let query = litzsim_core::solver::integration_step(&doc).unwrap_err();
        for error in [run, query] {
            assert_eq!(error.code, "invalidCircuit");
            assert_eq!(error.target_id.as_deref(), Some("timeStep_s"));
            assert_eq!(error.path.as_deref(), Some("/simulation/timeStep_s"));
        }
    }
}

#[test]
fn carrier_divisions_reject_an_unrepresentable_tenth_period() {
    let mut value = buck(10, true, 1);
    value["parts"]["CAR1"] = carrier(1, 5e-310, 0.0);
    let doc = document(&value);
    let query = litzsim_core::solver::integration_step(&doc);
    let run = simulate(&doc, || true);
    for error in [query.unwrap_err(), run.unwrap_err()] {
        assert_eq!(error.code, "invalidCircuit");
        assert_eq!(error.target_id.as_deref(), Some("timeStep_s"));
        assert_eq!(error.path.as_deref(), Some("/simulation/timeStep_s"));
    }
}

fn reversed_sawtooth() -> Value {
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    value["nets"]["carrier"] = json!(["CAR1.out", "CMP1.plus"]);
    value["nets"]["command"] = json!(["CMD.out", "CMP1.minus"]);
    value["parts"]["CMD"]["parameters"]["value"] = json!(0);
    value
}

#[test]
fn reversed_sawtooth_at_zero_has_no_reset_notch() {
    let mut value = reversed_sawtooth();
    value["simulation"]["stopTime_s"] = json!(30e-6);
    let mut results = Vec::new();
    for step in [1e-6, 0.5e-6] {
        value["simulation"]["timeStep_s"] = json!(step);
        let wave = simulate(&document(&value), || false).unwrap();
        let gate = column(&wave, "CMP1_out");
        let mut duty = [0.0; 3];
        for (left, right) in wave.rows().zip(wave.rows().skip(1)) {
            for (cycle, on) in duty.iter_mut().enumerate() {
                let start = cycle as f64 * PERIOD;
                let end = (cycle + 1) as f64 * PERIOD;
                *on += left[gate] * (right[0].min(end) - left[0].max(start)).max(0.0) / PERIOD;
            }
        }
        assert!(wave.rows().all(|row| row[gate] == 1.0));
        results.push(duty);
    }
    assert!(
        results
            .iter()
            .flatten()
            .all(|duty| (duty - 1.0).abs() <= 1e-12),
        "{results:?}"
    );
}

fn assert_reversed_sawtooth_stays_off(frequency: f64, input: f64, steps: [f64; 2]) {
    let mut value = reversed_sawtooth();
    value["parts"]["CAR1"]["parameters"]["frequency_Hz"] = json!(frequency);
    value["parts"]["CMD"]["type"] = json!("integrator");
    value["parts"]["CMD"]["parameters"] = json!({"initialValue":0,"min":0,"max":1});
    value["parts"]["K"] = json!({"type":"constant","parameters":{"value":input}});
    value["nets"]["slope"] = json!(["K.out", "CMD.in"]);
    let period = 1.0 / frequency;
    value["simulation"]["stopTime_s"] = json!(3.0 * period);
    let failures: Vec<_> = steps
        .into_iter()
        .filter_map(|step| {
            value["simulation"]["timeStep_s"] = json!(step);
            match simulate(&document(&value), || false) {
                Ok(wave) => {
                    let gate = column(&wave, "CMP1_out");
                    let duty = wave
                        .rows()
                        .zip(wave.rows().skip(1))
                        .map(|(left, right)| left[gate] * (right[0].min(period) - left[0]).max(0.0))
                        .sum::<f64>()
                        / period;
                    (!wave.rows().all(|row| row[gate] == 0.0))
                        .then(|| format!("{step} s: first-cycle duty {duty}"))
                }
                Err(error) => Some(format!("{step} s: {error}")),
            }
        })
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn reversed_sawtooth_with_equal_integrator_slope_stays_off() {
    assert_reversed_sawtooth_stays_off(131072.0, 131072.0, [1.0 / 2097152.0, 1.0 / 4194304.0]);
}

#[test]
fn reversed_sawtooth_with_faster_integrator_stays_off() {
    assert_reversed_sawtooth_stays_off(100000.0, 200000.0, [1e-6, 0.5e-6]);
}

#[test]
fn roots_at_interval_start_apply_the_right_gate_without_an_extra_step() {
    let mut failures = Vec::new();
    for start in [0.0, PERIOD] {
        for step in [1e-6, 0.5e-6] {
            for (cause, expected) in [
                ("reset normal", 0.0),
                ("reset reverse", 1.0),
                ("ramp", 1.0),
                ("integrator", 1.0),
                // A threshold of 200000·h delays the crossing by 2h:
                // the integrator now starts at zero and gains 100000/s on the carrier.
                ("offset integrator", 1.0 - 2.0 * step / PERIOD),
                ("equal constants", 0.0),
            ] {
                let mut value = reversed_sawtooth();
                if cause != "reset reverse" {
                    value["nets"]["carrier"] = json!(["CAR1.out", "CMP1.minus"]);
                    value["nets"]["command"] = json!(["CMD.out", "CMP1.plus"]);
                }
                match cause {
                    "ramp" => {
                        value["parts"]["CAR1"] =
                            json!({"type":"constant","parameters":{"value":0}});
                        value["parts"]["CMD"] = json!({"type":"ramp","parameters":{"startTime_s":start,"slope_per_s":1000,"finalValue":1}});
                    }
                    "integrator" | "offset integrator" => {
                        if cause == "offset integrator" && start == 0.0 {
                            continue;
                        }
                        value["parts"]["CMD"] = json!({"type":"integrator","parameters":{"initialValue":0,"min":0,"max":1}});
                        value["parts"]["K"] = json!({"type":"step","parameters":{"stepTime_s":start,"before":0,"after":200000}});
                        value["nets"]["slope"] = json!(["K.out", "CMD.in"]);
                        if cause == "offset integrator" {
                            value["parts"]["CMD"]["parameters"]["max"] = json!(2.0);
                            let tick = (start / step).round();
                            let elapsed = tick * step - (tick - 1.0) * step;
                            value["parts"]["REF"] = json!({"type":"step","parameters":{"stepTime_s":start,"before":0,"after":200000.0*elapsed}});
                            value["parts"]["SUM"] = json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
                            value["nets"]["carrier"] = json!(["CAR1.out", "SUM.in1"]);
                            value["nets"]["threshold"] = json!(["REF.out", "SUM.in2"]);
                            value["nets"]["comparison"] = json!(["SUM.out", "CMP1.minus"]);
                        }
                    }
                    "equal constants" => {
                        value["parts"]["CAR1"] =
                            json!({"type":"constant","parameters":{"value":0}});
                    }
                    _ => {}
                }
                value["simulation"] = json!({"timeStep_s":step,"stopTime_s":3.0*PERIOD});
                // Make the first period remain off so the positive-start case
                // actually transitions at the second carrier reset.
                if cause == "reset reverse" && start > 0.0 {
                    value["parts"]["CMD"] = json!({"type":"step","parameters":{"stepTime_s":start,"before":1,"after":0}});
                }
                match simulate(&document(&value), || false) {
                    Ok(wave) => {
                        let gate = column(&wave, "CMP1_out");
                        let duty = wave
                            .rows()
                            .zip(wave.rows().skip(1))
                            .map(|(a, b)| {
                                a[gate] * (b[0].min(start + PERIOD) - a[0].max(start)).max(0.0)
                                    / PERIOD
                            })
                            .sum::<f64>();
                        let extra_boundary = wave
                            .rows()
                            .any(|row| row[0] > start && row[0] < start + 1e-15);
                        if (duty - expected).abs() > 1e-12 || extra_boundary {
                            failures.push(format!(
                                "{cause} {start:e} {step:e}: duty {duty}, expected {expected}, extra boundary {extra_boundary}"
                            ));
                        }
                    }
                    Err(error) => failures.push(format!("{cause} {start:e} {step:e}: {error}")),
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn resolved_roots_near_interval_start_remain_separate() {
    for start in [0.0, PERIOD] {
        for step in [1e-6, 0.5e-6] {
            for (reference, delay) in [(3e-10, 0.3e-12), (1e-9, 1e-12)] {
                let mut value = buck(10, true, 1);
                value["simulation"] = json!({"timeStep_s":step,"stopTime_s":3.0*PERIOD});
                value["parts"]["CAR1"] =
                    json!({"type":"constant","parameters":{"value":reference}});
                value["parts"]["CMD"] = json!({"type":"ramp","parameters":{"startTime_s":start,"slope_per_s":1000,"finalValue":1}});
                for offset in [0.0_f64, 400.0, -400.0] {
                    let mut value = value.clone();
                    let mut timing_resolution = 1e-16;
                    if offset != 0.0 {
                        value["parts"]["DC"] =
                            json!({"type":"constant","parameters":{"value":offset}});
                        value["parts"]["SUM"] =
                            json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
                        value["nets"]["command"] = json!(["CMD.out", "SUM.in1"]);
                        value["nets"]["bias"] = json!(["DC.out", "SUM.in2"]);
                        value["nets"]["plus"] = json!(["SUM.out", "CMP1.plus"]);
                        value["parts"]["CAR1"]["parameters"]["value"] = json!(offset + reference);
                        timing_resolution += (offset + reference).abs() * 1e-12 / 1000.0;
                    }
                    let soc = start + 0.15e-12;
                    value["parts"]["Z"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":1.0/PERIOD,"phase_deg":360.0 * 0.15e-12/PERIOD}},"record":{"output":true}});
                    value["nets"]["gate"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("Z.in"));
                    let wave = simulate(&document(&value), || false).unwrap();
                    let [(at, high)] = gate_edges(&wave, "CMP1_out")[..] else {
                        panic!("expected one rising edge")
                    };
                    let z = column(&wave, "Z_out");
                    let sample = wave
                        .rows()
                        .filter(|r| (r[0] - soc).abs() < 1e-19)
                        .last()
                        .unwrap();
                    assert_eq!(sample[z], f64::from(at < soc));
                    assert_eq!(high, 1.0);
                    assert!(
                        (at > start || reference <= (offset + reference).abs() * 1e-12)
                            && (at - start - delay).abs() < ROOT_TIME_TOLERANCE + timing_resolution,
                        "{at:e} vs {:e}",
                        start + delay
                    );
                }
            }
        }
    }
}

fn window_comparator(value: &mut Value, top: f64) {
    value["parts"]["TOP"] = json!({"type":"constant","parameters":{"value":top}});
    value["parts"]["LOW"] = json!({"type":"comparator","parameters":{}});
    value["parts"]["HIGH"] = json!({"type":"comparator","parameters":{}});
    value["parts"]["SUM"] = json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
    value["parts"]["REF"] = json!({"type":"constant","parameters":{"value":1.5}});
    value["nets"]["command"] = json!(["CMD.out", "LOW.plus", "HIGH.minus"]);
    value["nets"]["carrier"] = json!(["CAR1.out", "LOW.minus"]);
    value["nets"]["top"] = json!(["TOP.out", "HIGH.plus"]);
    value["nets"]["lower"] = json!(["LOW.out", "SUM.in1"]);
    value["nets"]["upper"] = json!(["HIGH.out", "SUM.in2"]);
    value["nets"]["both"] = json!(["SUM.out", "CMP1.plus"]);
    value["nets"]["threshold"] = json!(["REF.out", "CMP1.minus"]);
}

#[test]
fn window_comparator_follows_both_threshold_crossings() {
    let mut value = buck(10, true, 1);
    value["parts"]["CMD"] =
        json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1000,"finalValue":1}});
    value["parts"]["CAR1"] = json!({"type":"constant","parameters":{"value":0}});
    window_comparator(&mut value, 0.02);
    let mut rises = Vec::new();
    for step in [1e-6, 0.5e-6] {
        value["simulation"] = json!({"timeStep_s":step,"stopTime_s":30e-6});
        let wave = simulate(&document(&value), || false).unwrap();
        let edges = gate_edges(&wave, "CMP1_out");
        assert_eq!(edges.len(), 2);
        assert_eq!([edges[0].1, edges[1].1], [1.0, 0.0]);
        assert!((edges[1].0 - 20e-6).abs() <= EDGE_TOLERANCE);
        rises.push(edges[0].0);
    }
    assert_eq!(rises, [0.0, 0.0]);
}

#[test]
fn coincident_comparators_propagate_once_and_soc_reads_the_left_value() {
    let mut value = buck(10, true, 1);
    value["simulation"]["stopTime_s"] = json!(9e-6);
    value["parts"]["CMD"] =
        json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1000,"finalValue":1}});
    value["parts"]["CAR1"] = json!({"type":"constant","parameters":{"value":0.00425}});
    window_comparator(&mut value, 0.00425);
    value["parts"].as_object_mut().unwrap().remove("TOP");
    value["nets"].as_object_mut().unwrap().remove("top");
    value["nets"]["command"] = json!(["CMD.out", "LOW.plus", "HIGH.plus"]);
    value["nets"]["carrier"] = json!(["CAR1.out", "LOW.minus", "HIGH.minus"]);
    for id in ["LOW", "HIGH"] {
        value["parts"][id]["record"]["output"] = json!(true);
    }
    value["parts"]["ZOH"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":0.5/4.25e-6,"phase_deg":180}},"record":{"output":true}});
    value["nets"]["lower"]
        .as_array_mut()
        .unwrap()
        .push(json!("ZOH.in"));
    let wave = simulate(&document(&value), || false).unwrap();
    let columns = ["LOW_out", "HIGH_out", "CMP1_out", "ZOH_out"].map(|name| column(&wave, name));
    // The recording-only SOC at the tie reads the left value and does not
    // move the edge. All three comparators change at that one edge.
    let soc = wave.rows().rfind(|row| row[0] == 4.25e-6).unwrap();
    assert_eq!(columns.map(|i| soc[i]), [0., 0., 0., 0.]);
    let edges = gate_edges(&wave, "CMP1_out");
    assert_eq!(edges.len(), 1);
    let edge = edges[0].0;
    assert!(
        edge > 4.25e-6 && edge - 4.25e-6 < ROOT_TIME_TOLERANCE,
        "{edges:?}"
    );
    let around: Vec<_> = wave.rows().filter(|row| row[0] == edge).collect();
    assert_eq!(around.len(), 2);
    assert_eq!(columns.map(|i| around[0][i]), [0., 0., 0., 0.]);
    assert_eq!(columns.map(|i| around[1][i]), [1., 1., 1., 0.]);

    value["nets"]["command"] = json!(["CMD.out", "HIGH.plus"]);
    value["nets"]["gate"]
        .as_array_mut()
        .unwrap()
        .push(json!("LOW.plus"));
    let error = simulate(&document(&value), || false).unwrap_err();
    assert!(
        error.message.contains("Algebraic loop")
            && error.message.contains("CMP1")
            && error.message.contains("LOW")
    );
}

#[test]
fn recorded_only_comparator_splits_steps_at_narrow_pulse_edges() {
    let mut value = json!({
        "version":19, "simulation":{"timeStep_s":2.5e-6,"stopTime_s":9e-6},"layout":{},
        "parts":{
            "CAR":carrier(0,100000.0,0.0),
            "CMD":{"type":"constant","parameters":{"value":0.99}},
            "CMP":{"type":"comparator","parameters":{},"record":{"output":true}}
        },
        "nets":{"plus":["CAR.out","CMP.plus"],"minus":["CMD.out","CMP.minus"]}
    });
    let (wave, _, step) = simulate_with_details(&document(&value), |_| false).unwrap();
    assert_eq!(step.applied_s, 2.5e-6);
    let edges = gate_edges(&wave, "CMP_out");
    assert_eq!(edges.len(), 2);
    assert_eq!([edges[0].1, edges[1].1], [1., 0.]);
    assert!((edges[0].0 - 4.95e-6).abs() <= EDGE_TOLERANCE);
    assert!((edges[1].0 - 5.05e-6).abs() <= EDGE_TOLERANCE);

    // Start inside the pulse, so the later off-grid observation still has
    // the high left limit carried from the omitted rising edge.
    value["simulation"]["outputStart_s"] = json!(5.0e-6);
    let tail = simulate(&document(&value), || false).unwrap();
    let bits = |row: &[f64]| row.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
    assert!(
        tail.rows()
            .map(bits)
            .eq(wave.rows().filter(|row| row[0] >= 5.0e-6).map(bits))
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ComparatorWiring {
    Direct,
    Window,
    Chain,
    GainSum,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ComparatorInput {
    Saw,
    ReverseSaw,
    Triangle,
    Ramp,
    Integrator,
}

fn reference_fixture(
    wiring: ComparatorWiring,
    input: ComparatorInput,
    start: f64,
    step: f64,
    threshold: f64,
) -> Value {
    let reverse = input == ComparatorInput::ReverseSaw;
    let mut value = buck(10, true, 1);
    value["simulation"] = json!({"timeStep_s":step,"stopTime_s":3.0*PERIOD});
    value["parts"]["CMD"] = match input {
        ComparatorInput::Saw | ComparatorInput::ReverseSaw => carrier(1, 100000.0, 0.0),
        ComparatorInput::Triangle => carrier(0, 100000.0, 0.0),
        ComparatorInput::Ramp => {
            json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":50013,"finalValue":1}})
        }
        ComparatorInput::Integrator => {
            value["parts"]["RATE"] = json!({"type":"constant","parameters":{"value":50013}});
            value["nets"]["rate"] = json!(["RATE.out", "CMD.in"]);
            json!({"type":"integrator","parameters":{"initialValue":0,"min":0,"max":1}})
        }
    };
    value["parts"]["CAR1"] = json!({"type":"step","parameters":{"stepTime_s":start,"before":if reverse {-1.0} else {2.0},"after":threshold}});
    let [signal_pin, threshold_pin] = if reverse {
        ["minus", "plus"]
    } else {
        ["plus", "minus"]
    };
    match wiring {
        ComparatorWiring::Window => {
            window_comparator(
                &mut value,
                if reverse {
                    threshold - 0.2
                } else {
                    threshold + 0.2
                },
            );
            if reverse {
                value["nets"]["command"] = json!(["CMD.out", "LOW.minus", "HIGH.plus"]);
                value["nets"]["carrier"] = json!(["CAR1.out", "LOW.plus"]);
                value["nets"]["top"] = json!(["TOP.out", "HIGH.minus"]);
            }
        }
        ComparatorWiring::Direct => {
            value["nets"]["command"] = json!(["CMD.out", format!("CMP1.{signal_pin}")]);
            value["nets"]["carrier"] = json!(["CAR1.out", format!("CMP1.{threshold_pin}")]);
        }
        ComparatorWiring::Chain | ComparatorWiring::GainSum => {
            value["parts"]["LOW"] = json!({"type":"comparator","parameters":{}});
            value["parts"]["REF"] = json!({"type":"constant","parameters":{"value":0.5}});
            value["nets"]["command"] = json!(["CMD.out", format!("LOW.{signal_pin}")]);
            value["nets"]["carrier"] = json!(["CAR1.out", format!("LOW.{threshold_pin}")]);
            value["nets"]["threshold"] = json!(["REF.out", "CMP1.minus"]);
            value["nets"]["lower"] = json!(["LOW.out", "CMP1.plus"]);
            if wiring == ComparatorWiring::GainSum {
                value["parts"]["GAIN"] = json!({"type":"gain","parameters":{"gain":2}});
                value["parts"]["SUM"] =
                    json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
                value["parts"]["OFFSET"] = json!({"type":"constant","parameters":{"value":0.25}});
                value["nets"]["lower"] = json!(["LOW.out", "GAIN.in"]);
                value["nets"]["scaled"] = json!(["GAIN.out", "SUM.in1"]);
                value["nets"]["offset"] = json!(["OFFSET.out", "SUM.in2"]);
                value["nets"]["both"] = json!(["SUM.out", "CMP1.plus"]);
            }
        }
    }
    value
}

const REFERENCE_STEP: f64 = 1e-9;
const REFERENCE_CYCLE_TICKS: u32 = 10_000;

fn reference_transitions(
    wiring: ComparatorWiring,
    input: ComparatorInput,
    start: f64,
    threshold: f64,
) -> Vec<(f64, f64)> {
    let mut previous = false;
    let mut edges = Vec::new();
    for tick in 0..3 * REFERENCE_CYCLE_TICKS {
        // The reference samples the middle of each 1 ns cell, using the
        // independent command formula and Boolean wiring truth table.
        let time = (f64::from(tick) + 0.5) * REFERENCE_STEP;
        let phase =
            (f64::from(tick % REFERENCE_CYCLE_TICKS) + 0.5) / f64::from(REFERENCE_CYCLE_TICKS);
        let x = match input {
            ComparatorInput::Saw | ComparatorInput::ReverseSaw => phase,
            ComparatorInput::Triangle => 1.0 - (2.0 * phase - 1.0).abs(),
            ComparatorInput::Ramp | ComparatorInput::Integrator => (time * 50013.0).min(1.0),
        };
        let window = wiring == ComparatorWiring::Window;
        let high = time >= start
            && if input == ComparatorInput::ReverseSaw {
                x < threshold && (!window || x > threshold - 0.2)
            } else {
                x > threshold && (!window || x < threshold + 0.2)
            };
        if high != previous {
            edges.push((f64::from(tick) * REFERENCE_STEP, f64::from(high)));
            previous = high;
        }
    }
    edges
}

fn cycle_duty(edges: &[(f64, f64)], start: f64, end: f64) -> f64 {
    edges
        .iter()
        .zip(edges.iter().skip(1).map(|edge| edge.0).chain([end]))
        .map(|(&(time, high), next)| high * (end.min(next) - start.max(time)).max(0.0) / PERIOD)
        .sum()
}

#[test]
fn comparator_wirings_match_independent_one_ns_reference() {
    let stopwatch = std::time::Instant::now();
    let tolerance = REFERENCE_STEP + EDGE_TOLERANCE;
    let stop = 3.0 * PERIOD;
    let mut maxima = [0.0_f64; 2];
    let mut cases = 0;
    for wiring in [
        ComparatorWiring::Direct,
        ComparatorWiring::Window,
        ComparatorWiring::Chain,
        ComparatorWiring::GainSum,
    ] {
        for input in [
            ComparatorInput::Saw,
            ComparatorInput::ReverseSaw,
            ComparatorInput::Triangle,
            ComparatorInput::Ramp,
            ComparatorInput::Integrator,
        ] {
            for start in [0.0, PERIOD] {
                for threshold in [0.250037, 0.425037, 0.750037] {
                    let expected = reference_transitions(wiring, input, start, threshold);
                    for step in [1e-6, 0.5e-6] {
                        let label = format!(
                            "{wiring:?} {input:?} start={start:e} step={step:e} threshold={threshold}"
                        );
                        let value = reference_fixture(wiring, input, start, step, threshold);
                        let wave = simulate(&document(&value), || false)
                            .unwrap_or_else(|error| panic!("{label}: {error}"));
                        let actual: Vec<_> = gate_edges(&wave, "CMP1_out")
                            .into_iter()
                            .filter(|edge| edge.0 < stop)
                            .collect();
                        assert_eq!(
                            actual.len(),
                            expected.len(),
                            "{label}: {actual:?} vs {expected:?}"
                        );
                        for (&(time, high), &(reference, level)) in actual.iter().zip(&expected) {
                            assert_eq!(high, level, "{label}");
                            let error = (time - reference).abs();
                            maxima[0] = maxima[0].max(error);
                            assert!(error <= tolerance, "{label}: {time:e} vs {reference:e}");
                        }
                        for cycle in 0..3 {
                            let a = f64::from(cycle) * PERIOD;
                            let b = a + PERIOD;
                            let transitions = expected
                                .iter()
                                .filter(|&&(t, _)| {
                                    t > 0.0 && t + tolerance >= a && t - tolerance <= b
                                })
                                .count();
                            let error =
                                (cycle_duty(&actual, a, b) - cycle_duty(&expected, a, b)).abs();
                            maxima[1] = maxima[1].max(error);
                            assert!(
                                error <= transitions as f64 * tolerance / PERIOD + 1e-12,
                                "{label}, cycle {cycle}: duty error {error:e}"
                            );
                        }
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 240);
    println!(
        "{cases} comparator cases in {:?}, max edge error {:.4e} s, max duty error {:.4e}",
        stopwatch.elapsed(),
        maxima[0],
        maxima[1]
    );
}

#[derive(Clone, Copy, Debug)]
enum Boundary {
    Reset,
    Integrator,
    Touch,
    Start,
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SignalPath {
    SharedSum,
    GainAndSum,
    UnitPi,
    SplitReference,
    CarrierOffset,
}

fn insert_series(value: &mut Value, net: &str, id: &str, block: Value) {
    let pins = value["nets"][net].as_array_mut().unwrap();
    let output = pins
        .iter_mut()
        .find(|p| p.as_str().unwrap().ends_with(".out"))
        .unwrap();
    let driver = output.clone();
    *output = json!(format!("{id}.out"));
    value["parts"][id] = block;
    value["nets"][format!("{id}_input")] = json!([driver, format!("{id}.in")]);
}

fn unit_pi() -> Value {
    json!({"type":"pi","parameters":{"kp":1,"ki":0,"initialIntegral":0,"min":-1000,"max":1000}})
}

fn check_boundary(
    boundary: Boundary,
    start: f64,
    wiring: ComparatorWiring,
    step: f64,
    observe: bool,
    offset: f64,
    path: SignalPath,
) {
    let mut value = reference_fixture(wiring, ComparatorInput::Saw, start, step, 0.0);
    let constant = |x: f64| json!({"type":"constant","parameters":{"value":x}});
    let slope = 100013.0;
    let target = 0.425037;
    let ramp = json!({"type":"ramp","parameters":{"startTime_s":start,"slope_per_s":slope,"finalValue":target}});
    // CMD > CAR1 drives either the gate itself or its upstream comparator.
    let (plus, minus, expected) = match boundary {
        Boundary::Reset => (carrier(1, 100000.0, 0.0), constant(0.0), vec![(0.0, 1.0)]),
        Boundary::Integrator => {
            value["parts"]["RATE"] = constant(200000.0);
            value["nets"]["rate"] = json!(["RATE.out", "CAR1.in"]);
            (
                carrier(1, 100000.0, 0.0),
                json!({"type":"integrator","parameters":{"initialValue":0,"min":0,"max":1}}),
                vec![],
            )
        }
        Boundary::Touch => {
            let mut ripple = carrier(0, 100000.0, 0.0);
            ripple["parameters"]["offset"] = json!(0.0);
            ripple["parameters"]["amplitude_pp"] = json!(0.125);
            (constant(0.0625), ripple, vec![(0.0, 1.0)])
        }
        Boundary::Start => (ramp, constant(0.0), vec![(start, 1.0)]),
        Boundary::Hold => (
            constant(target),
            ramp,
            vec![(0.0, 1.0), (start + target / slope, 0.0)],
        ),
    };
    value["parts"]["CMD"] = plus;
    value["parts"]["CAR1"] = minus;
    value["parts"]["BIAS"] = constant(offset);
    value["nets"]["bias"] = json!(["BIAS.out", "SHIFT_P.in2", "SHIFT_M.in2"]);
    for (net, source, sum) in [
        ("command", "CMD", "SHIFT_P"),
        ("carrier", "CAR1", "SHIFT_M"),
    ] {
        value["parts"][sum] =
            json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
        let pins = value["nets"][net].as_array_mut().unwrap();
        let driver = pins
            .iter_mut()
            .find(|pin| **pin == format!("{source}.out"))
            .unwrap();
        *driver = json!(format!("{sum}.out"));
        value["nets"][format!("raw_{net}")] =
            json!([format!("{source}.out"), format!("{sum}.in1")]);
    }
    if wiring == ComparatorWiring::Window {
        value["parts"]["TOP"] = constant(offset + 2.0);
    }
    match path {
        SignalPath::SharedSum => {}
        SignalPath::UnitPi => insert_series(&mut value, "carrier", "BUF", unit_pi()),
        SignalPath::GainAndSum | SignalPath::SplitReference => {
            let x = offset / 4.0;
            value["parts"]["X"] = constant(x);
            value["parts"]["Y"] = constant(3.0 * x);
            value["parts"]["S"] =
                json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
            value["nets"]["x"] = json!(["X.out", "S.in1"]);
            value["nets"]["y"] = json!(["Y.out", "S.in2"]);
            value["nets"]["s"] = json!(["S.out", "SHIFT_M.in2"]);
            if path == SignalPath::GainAndSum {
                value["parts"]["G"] = json!({"type":"gain","parameters":{"gain":4}});
                value["nets"]["x"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("G.in"));
                value["nets"]["bias"] = json!(["G.out", "SHIFT_P.in2"]);
            } else {
                value["nets"]["bias"] = json!(["BIAS.out", "SHIFT_P.in2"]);
            }
        }
        SignalPath::CarrierOffset => {
            // Two synchronous carriers with identical ripple produce the
            // requested DC shift using their offset parameters.
            for (id, bias) in [("C_BIAS", offset), ("C_ZERO", 0.0)] {
                let mut part = carrier(0, 100000.0, 0.0);
                part["parameters"]["offset"] = json!(bias);
                value["parts"][id] = part;
            }
            value["parts"]["BIAS"] =
                json!({"type":"sum","parameters":{"inputs":"+-","iconShape":"round"}});
            value["nets"]["biased"] = json!(["C_BIAS.out", "BIAS.in1"]);
            value["nets"]["unbiased"] = json!(["C_ZERO.out", "BIAS.in2"]);
        }
    }
    if observe {
        value["parts"]["Z"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":1.0/4.35e-6,"phase_deg":0}},"record":{"output":true}});
        value["nets"]["gate"]
            .as_array_mut()
            .unwrap()
            .push(json!("Z.in"));
    }
    let label = format!(
        "{boundary:?} {wiring:?} start={start:e} step={step:e} ZOH={observe} offset={offset} path={path:?}"
    );
    let wave = simulate(&document(&value), || false).unwrap_or_else(|err| panic!("{label}: {err}"));
    let actual = gate_edges(&wave, "CMP1_out");
    assert_eq!(
        actual.len(),
        expected.len(),
        "{label}: {actual:?} vs {expected:?}"
    );
    for (&(t, high), &(r, level)) in actual.iter().zip(&expected) {
        assert_eq!(high, level, "{label}");
        assert!((t - r).abs() <= EDGE_TOLERANCE, "{label}: {t:e} vs {r:e}");
    }
    if observe {
        let zoh = column(&wave, "Z_out");
        for tick in 1..=6 {
            let time = f64::from(tick) * 4.35e-6;
            let sample = wave
                .rows()
                .filter(|row| (row[0] - time).abs() < 1e-16)
                .last()
                .unwrap();
            let left = expected
                .iter()
                .rev()
                .find(|&&(edge, _)| edge < time)
                .map_or(0.0, |edge| edge.1);
            assert_eq!(sample[zoh], left, "{label}: sample at {time:e}");
        }
    }
    for n in 0..3 {
        let a = f64::from(n) * PERIOD;
        let b = a + PERIOD;
        let count = expected
            .iter()
            .filter(|&&(t, _)| t > 0.0 && t >= a - EDGE_TOLERANCE && t <= b + EDGE_TOLERANCE)
            .count();
        assert!(
            (cycle_duty(&actual, a, b) - cycle_duty(&expected, a, b)).abs()
                <= count as f64 * EDGE_TOLERANCE / PERIOD + 1e-12,
            "{label}"
        );
    }
}

fn check_boundary_matrix(boundary: Boundary) {
    let starts: &[f64] = match boundary {
        Boundary::Start | Boundary::Hold => &[0.0, PERIOD],
        _ => &[0.0],
    };
    for wiring in [
        ComparatorWiring::Direct,
        ComparatorWiring::Window,
        ComparatorWiring::Chain,
    ] {
        for &start in starts {
            for step in [1e-6, 0.5e-6] {
                for observe in [false, true] {
                    for offset in [0.0, 400.0, -400.0] {
                        for path in [
                            SignalPath::SharedSum,
                            SignalPath::GainAndSum,
                            SignalPath::UnitPi,
                            SignalPath::SplitReference,
                            SignalPath::CarrierOffset,
                        ] {
                            check_boundary(boundary, start, wiring, step, observe, offset, path);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn boundary_reset() {
    check_boundary_matrix(Boundary::Reset);
}

#[test]
fn boundary_integrator() {
    check_boundary_matrix(Boundary::Integrator);
}

#[test]
fn triangle_peak_samples_are_invariant_to_carrier_offset() {
    for offset in [0.0, 400.0, -400.0] {
        for step in [1e-6, 0.5e-6] {
            for observe in [false, true] {
                let mut value = buck(10, true, 0);
                value["simulation"] = json!({"timeStep_s":step, "stopTime_s":3.0*PERIOD});
                value["parts"]["CAR1"]["parameters"]["amplitude_pp"] = json!(0.125);
                value["parts"]["CAR1"]["parameters"]["offset"] = json!(offset);
                value["parts"]["CMD"]["parameters"]["value"] = json!(offset + 0.0625);
                if observe {
                    value["parts"]["Z"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":100000,"phase_deg":180}},"record":{"output":true}});
                    value["nets"]["gate"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("Z.in"));
                }
                for pi in [false, true] {
                    let mut value = value.clone();
                    if pi {
                        insert_series(&mut value, "carrier", "BUF", unit_pi());
                    }
                    let wave = simulate(&document(&value), || false).unwrap();
                    assert_eq!(
                        gate_edges(&wave, "CMP1_out"),
                        [(0.0, 1.0)],
                        "offset={offset}, step={step}, ZOH={observe}"
                    );
                    if observe {
                        let z = column(&wave, "Z_out");
                        for peak in [0.5, 1.5, 2.5] {
                            let sample = wave
                                .rows()
                                .filter(|r| (r[0] - peak * PERIOD).abs() < 1e-20)
                                .last()
                                .unwrap();
                            assert_eq!(sample[z], 1.0, "peak={peak}, offset={offset}, step={step}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn ramp_with_equivalent_bias_paths_turns_off_at_its_target() {
    for step in [1e-6, 0.5e-6] {
        for soc in [None, Some(4.25e-6), Some(4.35e-6)] {
            let mut v = buck(10, true, 1);
            v["simulation"] = json!({"timeStep_s":step,"stopTime_s":3.0*PERIOD});
            v["parts"]["CMD"]["parameters"]["value"] = json!(0.425);
            v["parts"]["CAR1"] = json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":100000,"finalValue":0.425}});
            for (id, x) in [("X", 133.4), ("Y", 266.8)] {
                v["parts"][id] = json!({"type":"constant","parameters":{"value":x}});
            }
            v["parts"]["G"] = json!({"type":"gain","parameters":{"gain":3}});
            for id in ["S", "P", "M"] {
                v["parts"][id] =
                    json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
            }
            for (name, pins) in [
                ("x", vec!["X.out", "G.in", "S.in1"]),
                ("y", vec!["Y.out", "S.in2"]),
                ("g", vec!["G.out", "P.in2"]),
                ("s", vec!["S.out", "M.in2"]),
                ("r", vec!["CAR1.out", "M.in1"]),
                ("c", vec!["CMD.out", "P.in1"]),
                ("command", vec!["P.out", "CMP1.plus"]),
                ("carrier", vec!["M.out", "CMP1.minus"]),
            ] {
                v["nets"][name] = json!(pins);
            }
            if let Some(time) = soc {
                v["parts"]["Z"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":0.5/time,"phase_deg":180}},"record":{"output":true}});
                v["nets"]["gate"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("Z.in"));
            }
            let wave = simulate(&document(&v), || false).unwrap();
            let edges = gate_edges(&wave, "CMP1_out");
            assert_eq!(edges.len(), 2, "{edges:?}");
            assert_eq!(edges[0], (0.0, 1.0));
            assert_eq!(edges[1].1, 0.0);
            assert!((edges[1].0 - 4.25e-6).abs() < 1e-16);
            if let Some(time) = soc {
                let z = column(&wave, "Z_out");
                let sample = wave
                    .rows()
                    .filter(|r| (r[0] - time).abs() < 1e-20)
                    .last()
                    .unwrap();
                assert_eq!(sample[z], f64::from(time == 4.25e-6));
            }
        }
    }
}

#[test]
fn accumulated_roundoff_is_a_tie_for_both_reference_paths() {
    for cells in [true, false] {
        let mut v = buck(10, true, 1);
        v["simulation"]["stopTime_s"] = json!(3.0 * PERIOD);
        let parts = &mut v["parts"];
        let sum =
            |signs: &str| json!({"type":"sum","parameters":{"inputs":signs,"iconShape":"round"}});
        if cells {
            parts["X"] = json!({"type":"constant","parameters":{"value":3.65}});
            parts["CMD"] = sum(&"+".repeat(32));
            parts["CAR1"] = json!({"type":"gain","parameters":{"gain":32}});
            let mut pins = vec!["X.out".to_string(), "CAR1.in".to_string()];
            pins.extend((1..=32).map(|n| format!("CMD.in{n}")));
            v["nets"]["x"] = json!(pins);
        } else {
            parts["CAR1"] = json!({"type":"constant","parameters":{"value":0.425}});
            parts["B"] = json!({"type":"constant","parameters":{"value":400}});
            parts["ADD"] = sum("++");
            parts["SUB"] = sum("+-");
            parts["G"] = json!({"type":"gain","parameters":{"gain":2}});
            parts["CMD"] = unit_pi();
            parts["CMD"]["parameters"]["kp"] = json!(0.5);
            v["nets"]["carrier"]
                .as_array_mut()
                .unwrap()
                .push(json!("ADD.in1"));
            for (name, pins) in [
                ("b", vec!["B.out", "ADD.in2", "SUB.in2"]),
                ("add", vec!["ADD.out", "SUB.in1"]),
                ("sub", vec!["SUB.out", "G.in"]),
                ("g", vec!["G.out", "CMD.in"]),
            ] {
                v["nets"][name] = json!(pins);
            }
        }
        let wave = simulate(&document(&v), || false).unwrap();
        assert!(gate_edges(&wave, "CMP1_out").is_empty(), "cells={cells}");
    }
}

#[test]
fn slow_peak_contact_keeps_the_pwm_latch_on() {
    for bias in [0.0, 400.0, -400.0] {
        for step in [100e-6, 50e-6] {
            let mut v = buck(10, true, 0);
            v["simulation"] = json!({"timeStep_s":step,"stopTime_s":0.03});
            v["parts"]["CAR1"]["parameters"] = json!({"frequency_Hz":100,"waveform":0,"amplitude_pp":0.015625,"offset":bias,"phase_deg":180});
            v["parts"]["CMD"]["parameters"]["value"] = json!(bias + 0.0078125);
            v["parts"]["PWM"] = json!({"type":"dutyPwm","parameters":{"frequency_Hz":100},"record":{"output":true}});
            v["nets"]["gate"] = json!(["PWM.out", "Q1.g"]);
            v["nets"]["duty"] = json!(["CMP1.out", "PWM.duty"]);
            let wave = simulate(&document(&v), || false).unwrap();
            for name in ["PWM_out", "CMP1_out"] {
                let col = column(&wave, name);
                assert!(wave.rows().all(|r| r[col] == 1.0), "{bias} {step} {name}");
            }
        }
    }
}

pub(super) fn assert_common_trace_bits(base: &Waveform, observed: &Waveform) {
    let cols: Vec<_> = base
        .channels()
        .iter()
        .map(|c| column(observed, &c.name))
        .collect();
    let mut rows = observed.rows().peekable();
    let mut expected = base.rows().peekable();
    while let Some(first) = expected.peek() {
        let time = first[0];
        while rows.peek().is_some_and(|r| r[0] < time) {
            rows.next();
        }
        let mut actual = Vec::new();
        while rows.peek().is_some_and(|r| r[0] == time) {
            let row = rows.next().unwrap();
            actual.push(cols.iter().map(|&i| row[i].to_bits()).collect::<Vec<_>>());
        }
        let mut reference = Vec::new();
        while expected.peek().is_some_and(|r| r[0] == time) {
            reference.push(
                expected
                    .next()
                    .unwrap()
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
            );
        }
        // An observer changing alone can add a second row at the same instant.
        reference.dedup();
        actual.dedup();
        assert_eq!(actual, reference, "common channels at {time:e}");
    }
}

#[test]
fn observation_soc_preserves_sampled_ramp_and_step_integral_bits() {
    for sample in [true, false] {
        let threshold = if sample { 0.25 } else { 0.75 };
        let zoh = |phase| json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":100000,"phase_deg":phase * 360.0}},"record":{"output":true}});
        let mut v = json!({
            "version":19,"simulation":{"timeStep_s":1e-5,"stopTime_s":if sample {15e-6} else {11e-6}},"layout":{},
            "parts":{"V":{"type":"dc","parameters":{"voltage_V":12}},"G":{"type":"ground","parameters":{}},
            "Q":{"type":"nmos","parameters":{}},"R":{"type":"resistor","parameters":{"resistance_ohm":2.5}},
            "VM":{"type":"voltmeter","parameters":{}},"C":{"type":"comparator","parameters":{},"record":{"output":true}},
            "REF":{"type":"constant","parameters":{"value":threshold}}},
            "nets":{"input":["V.p","Q.d"],"load":["Q.s","R.p","VM.p"],"gnd":["V.n","G.ref","R.n","VM.n"],
            "gate":["C.out","Q.g"],"src":["SRC.out","OUT.in"],"plus":["OUT.out","C.plus"],"reference":["REF.out","C.minus"]}
        });
        v["parts"]["SRC"] = if sample {
            json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":100000,"finalValue":4}})
        } else {
            json!({"type":"step","parameters":{"stepTime_s":1e-5,"before":0,"after":100000}})
        };
        v["parts"]["OUT"] = if sample {
            zoh(0.0)
        } else {
            json!({"type":"integrator","parameters":{"initialValue":0,"min":0,"max":10}})
        };
        for id in ["SRC", "OUT"] {
            v["parts"][id]["record"] = json!({"output":true});
        }
        let base = simulate(&document(&v), || false).unwrap();
        v["parts"]["OBS"] = zoh(0.5);
        v["nets"]["reference"]
            .as_array_mut()
            .unwrap()
            .push(json!("OBS.in"));
        let watch = simulate(&document(&v), || false).unwrap();
        assert_common_trace_bits(&base, &watch);
        if sample {
            // OUT reads the ramp at its 10 µs SOC. OBS's 5 µs row keeps the
            // accepted ramp value, so the recorded ramp never steps back.
            let at = |name| watch.rows().rfind(|r| r[0] == 1e-5).unwrap()[column(&watch, name)];
            assert_eq!(at("OUT_out"), 1.0);
            let src = column(&watch, "SRC_out");
            let ramp: Vec<_> = watch.rows().map(|r| r[src]).collect();
            assert!(ramp.is_sorted(), "{ramp:?}");
        }
        let obs = column(&watch, "OBS_out");
        assert_eq!(
            watch.rows().rfind(|r| r[0] == 5e-6).unwrap()[obs],
            threshold
        );
        // The ramp sample is 1. The step starts at 10 µs, so only
        // 1 µs contributes to the final integral: 100000 × 1e-6 = 0.1.
        let last = watch.rows().last().unwrap();
        if !sample {
            assert!((last[column(&watch, "OUT_out")] - 0.1).abs() < 1e-15);
        }
        assert_eq!(
            last[column(&watch, "C_out")],
            if sample { 1.0 } else { 0.0 }
        );
        let resistance = if sample {
            SWITCH_ON_OHMS
        } else {
            SWITCH_OFF_OHMS
        };
        let load = 12.0 * 2.5 / (2.5 + resistance);
        let measured = last[column(&watch, "VM_V")];
        assert!((measured - load).abs() <= 1e-12 * load, "{measured} V");
        if sample {
            // SRC drives the loop through a held input. Adding a comparator
            // directly to SRC must not promote its off-grid corner to a loop tick.
            v["parts"]["SRC"]["parameters"]["startTime_s"] = json!(2e-6);
            let base = simulate(&document(&v), || false).unwrap();
            v["parts"]["WATCH"] = v["parts"]["C"].clone();
            v["nets"]["src"]
                .as_array_mut()
                .unwrap()
                .push(json!("WATCH.plus"));
            v["nets"]["reference"]
                .as_array_mut()
                .unwrap()
                .push(json!("WATCH.minus"));
            let watch = simulate(&document(&v), || false).unwrap();
            assert_common_trace_bits(&base, &watch);
            let edges = gate_edges(&watch, "WATCH_out");
            assert_eq!(edges.len(), 1);
            assert_eq!(edges[0].1, 1.0);
            // The ramp crosses mid-slope. The default kernel resolves a
            // signal-only root to ROOT_TIME_TOLERANCE.
            assert!(
                (edges[0].0 - 4.5e-6).abs() < ROOT_TIME_TOLERANCE,
                "{edges:?}"
            );
        }
    }
}

#[test]
fn observation_soc_keeps_two_power_sampler_clocks() {
    // A and B sample one ramp on different clocks and each switch a load.
    // B's SOC is an accepted boundary. The recording-only OBS is not.
    let zoh = |frequency: f64, phase: f64| json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":frequency,"phase_deg":phase}},"record":{"output":true}});
    let mut v = json!({
        "version":19,"simulation":{"timeStep_s":1e-5,"stopTime_s":40e-6},"layout":{},
        "parts":{"V":{"type":"dc","parameters":{"voltage_V":12}},"G":{"type":"ground","parameters":{}},
        "SRC":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":100000,"finalValue":4},"record":{"output":true}},
        "A":zoh(100000.0, 0.0),"B":zoh(40000.0, 90.0),
        "REFA":{"type":"constant","parameters":{"value":0.75}},
        "REFB":{"type":"constant","parameters":{"value":0.4}},
        "CA":{"type":"comparator","parameters":{},"record":{"output":true}},
        "CB":{"type":"comparator","parameters":{},"record":{"output":true}},
        "QA":{"type":"nmos","parameters":{}},"QB":{"type":"nmos","parameters":{}},
        "RA":{"type":"resistor","parameters":{"resistance_ohm":2.5}},
        "RB":{"type":"resistor","parameters":{"resistance_ohm":2.5}},
        "VA":{"type":"voltmeter","parameters":{}},"VB":{"type":"voltmeter","parameters":{}}},
        "nets":{"input":["V.p","QA.d","QB.d"],"gnd":["V.n","G.ref","RA.n","RB.n","VA.n","VB.n"],
        "loadA":["QA.s","RA.p","VA.p"],"loadB":["QB.s","RB.p","VB.p"],
        "src":["SRC.out","A.in","B.in"],"a":["A.out","CA.plus"],"b":["B.out","CB.plus"],
        "refA":["REFA.out","CA.minus"],"refB":["REFB.out","CB.minus"],
        "gateA":["CA.out","QA.g"],"gateB":["CB.out","QB.g"]}
    });
    let base = simulate(&document(&v), || false).unwrap();
    v["parts"]["OBS"] = zoh(100000.0, 180.0);
    v["nets"]["refA"]
        .as_array_mut()
        .unwrap()
        .push(json!("OBS.in"));
    let watch = simulate(&document(&v), || false).unwrap();
    assert_common_trace_bits(&base, &watch);
    // Each SOC reads the ramp at its own sample time: A reads 1.0 at
    // 10 µs, and B reads 0.625 at 6.25 µs.
    for (gate, at) in [("CA_out", 10e-6), ("CB_out", 6.25e-6)] {
        let edges = gate_edges(&watch, gate);
        assert_eq!(edges.len(), 1, "{gate}: {edges:?}");
        assert_eq!(edges[0].1, 1.0);
        assert!((edges[0].0 - at).abs() < 1e-16, "{gate}: {edges:?}");
    }
    // B's SOC splits the step before A's 10 µs and 30 µs samples. A still
    // reads the ramp at its own SOC, as it does without B.
    let a_samples = |wave: &Waveform| {
        [10e-6, 20e-6, 30e-6, 40e-6].map(|at| {
            wave.rows().rfind(|r| (r[0] - at).abs() < 1e-18).unwrap()[column(wave, "A_out")]
        })
    };
    for id in ["B", "REFB", "CB", "QB", "RB", "VB"] {
        v["parts"].as_object_mut().unwrap().remove(id);
    }
    for net in ["loadB", "b", "refB", "gateB"] {
        v["nets"].as_object_mut().unwrap().remove(net);
    }
    for (net, pins) in [
        ("input", json!(["V.p", "QA.d"])),
        ("gnd", json!(["V.n", "G.ref", "RA.n", "VA.n"])),
        ("src", json!(["SRC.out", "A.in"])),
    ] {
        v["nets"][net] = pins;
    }
    let alone = simulate(&document(&v), || false).unwrap();
    // The clock rounds 30 µs, so the sample is the ramp to within roundoff.
    for (sample, ramp) in a_samples(&watch).into_iter().zip([1.0, 2.0, 3.0, 4.0]) {
        assert!(
            (sample - ramp).abs() <= 4.0 * f64::EPSILON * ramp,
            "{sample}"
        );
    }
    assert_eq!(a_samples(&alone), a_samples(&watch));
}

#[test]
fn observation_sources_update_downstream_before_the_next_soc() {
    let block = |kind: &str, parameters: Value| json!({"type":kind,"parameters":parameters,"record":{"output":true}});
    let sampler = |phase| {
        block(
            "sampler",
            json!({"soc":{"mode":"fixed","frequency_Hz":100000,"phase_deg":phase * 360.0}}),
        )
    };
    for (kind, expected) in [
        ("pwm", 0.0),
        ("dutyPwm", 0.0),
        ("step", 1.0),
        ("ramp", 0.75),
        ("comparator", 1.0),
        ("carrier", 0.25),
    ] {
        let mut v: Value =
            serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
        v["parts"]["SRC"] = match kind {
            "pwm" => block(kind, json!({"frequency_Hz":100000,"duty":0.3})),
            "dutyPwm" => {
                v["parts"]["D"] = block("constant", json!({"value":0.3}));
                v["nets"]["duty"] = json!(["D.out", "SRC.duty"]);
                block(kind, json!({"frequency_Hz":100000}))
            }
            "step" => block(kind, json!({"stepTime_s":3e-6,"before":0,"after":1})),
            "ramp" => block(
                kind,
                json!({"startTime_s":0,"slope_per_s":250000,"finalValue":0.75}),
            ),
            "comparator" => {
                v["parts"]["RAMP"] = block(
                    "ramp",
                    json!({"startTime_s":0,"slope_per_s":250000,"finalValue":2}),
                );
                v["parts"]["REF"] = block("constant", json!({"value":0.75}));
                v["nets"]["plus"] = json!(["RAMP.out", "SRC.plus"]);
                v["nets"]["minus"] = json!(["REF.out", "SRC.minus"]);
                block(kind, json!({}))
            }
            "carrier" => carrier(1, 100000.0, 0.7),
            _ => unreachable!(),
        };
        v["parts"]["GAIN"] = block("gain", json!({"gain":2}));
        v["parts"]["SUM"] = block("sum", json!({"inputs":"++","iconShape":"round"}));
        v["parts"]["BIAS"] = block("constant", json!({"value":0.25}));
        v["parts"]["LIM"] = block("limiter", json!({"min":0.125,"max":0.875}));
        v["nets"]["raw"] = json!(["SRC.out", "GAIN.in", "SUM.in1", "LIM.in", "DIRECT.in"]);
        v["nets"]["bias"] = json!(["BIAS.out", "SUM.in2"]);
        // The sawtooth resets at 3 µs and rises 0.1 per µs. Sample it at
        // 5.5 µs, between grid ticks of either step.
        let phase = if kind == "carrier" { 0.55 } else { 0.5 };
        for (z, driver) in [
            ("DIRECT", "SRC"),
            ("SCALED", "GAIN"),
            ("ADDED", "SUM"),
            ("LIMITED", "LIM"),
        ] {
            v["parts"][z] = sampler(phase);
            if z != "DIRECT" {
                v["nets"][z] = json!([format!("{driver}.out"), format!("{z}.in")]);
            }
        }
        if matches!(kind, "pwm" | "dutyPwm") {
            for (z, net) in [("EDGE_RAW", "raw"), ("EDGE_GAIN", "SCALED")] {
                v["parts"][z] = sampler(0.3);
                v["nets"][net]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("{z}.in")));
            }
        }
        let mut reference = None;
        for (step, extra) in [(1e-6, false), (10e-6, false), (10e-6, true)] {
            let mut v = v.clone();
            v["simulation"] = json!({"timeStep_s":step,"stopTime_s":20e-6});
            if extra {
                v["parts"]["EXTRA"] = sampler(0.4);
                v["nets"]["raw"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("EXTRA.in"));
            }
            let wave = simulate(&document(&v), || false).unwrap();
            let right_at = |at: f64, before: f64| {
                let first = wave.rows().find(|r| r[0] >= at - 1e-18).unwrap()[0];
                assert!(
                    first < before,
                    "{kind}: no right-limit sample before {before:e}"
                );
                wave.rows().rfind(|r| r[0] == first).unwrap()
            };
            let at_soc = phase / 100000.0;
            let sampled = right_at(at_soc, at_soc + 1e-5 - 1e-18);
            let samples = ["DIRECT_out", "SCALED_out", "ADDED_out", "LIMITED_out"]
                .map(|name| sampled[column(&wave, name)]);
            let levels = [
                expected,
                2.0 * expected,
                expected + 0.25,
                f64::clamp(expected, 0.125, 0.875),
            ];
            assert_eq!(samples, levels, "{kind} {step} {extra}");
            assert_eq!(reference.get_or_insert(samples), &samples);
            let edge = right_at(3e-6, at_soc + 1e-18);
            if matches!(kind, "pwm" | "dutyPwm") {
                assert_eq!(edge[column(&wave, "EDGE_RAW_out")], 1.0);
                assert_eq!(edge[column(&wave, "EDGE_GAIN_out")], 2.0);
            }
            // The sawtooth's own reset is the event at 3 µs.
            let reset = if kind == "carrier" { 0.0 } else { expected };
            assert_eq!(
                edge[column(&wave, "GAIN_out")],
                2.0 * reset,
                "{kind} right gain"
            );
        }
    }
}

fn rc_observation_fixture() -> (Value, Value) {
    let mut v: Value = serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    v["simulation"] = json!({"timeStep_s":1e-5,"stopTime_s":15e-6});
    for (id, part) in [
        (
            "VS",
            json!({"type":"voltageSensor","parameters":{"gain":1}}),
        ),
        (
            "H",
            json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":50000,"phase_deg":180}},"record":{"output":true}}),
        ),
        (
            "REF",
            json!({"type":"constant","parameters":{"value":0.04956}}),
        ),
        (
            "C",
            json!({"type":"comparator","parameters":{},"record":{"output":true}}),
        ),
        ("Q", json!({"type":"nmos","parameters":{}})),
        (
            "LOAD",
            json!({"type":"resistor","parameters":{"resistance_ohm":1000}}),
        ),
    ] {
        v["parts"][id] = part;
    }
    for (net, pins) in [
        ("output", vec!["VS.p"]),
        ("ground", vec!["VS.n", "LOAD.n"]),
        ("input", vec!["Q.d"]),
    ] {
        v["nets"][net]
            .as_array_mut()
            .unwrap()
            .extend(pins.into_iter().map(|p| json!(p)));
    }
    for (net, pins) in [
        ("load", ["Q.s", "LOAD.p"]),
        ("gate", ["C.out", "Q.g"]),
        ("sense", ["VS.out", "H.in"]),
        ("held", ["H.out", "C.plus"]),
        ("reference", ["REF.out", "C.minus"]),
    ] {
        v["nets"][net] = json!(pins);
    }
    let base = v.clone();
    v["parts"]["OBS"] = v["parts"]["H"].clone();
    v["parts"]["OBS"]["parameters"]["soc"] =
        json!({"mode": "fixed", "frequency_Hz": 100000, "phase_deg": 180});
    v["nets"]["sense"]
        .as_array_mut()
        .unwrap()
        .push(json!("OBS.in"));
    (base, v)
}

#[test]
fn rc_observation_reads_the_trial_voltage_without_committing_the_half_step() {
    let (base, mut v) = rc_observation_fixture();
    let base = simulate(&document(&base), || false).unwrap();
    let watch = simulate(&document(&v), || false).unwrap();
    assert_common_trace_bits(&base, &watch);
    v["simulation"]["timeStep_s"] = json!(5e-6);
    let split = simulate(&document(&v), || false).unwrap();
    let trial = watch.rows().rfind(|r| r[0] == 5e-6).unwrap();
    let measured = split.rows().rfind(|r| r[0] == 5e-6).unwrap();
    assert_eq!(
        trial[column(&watch, "OBS_out")].to_bits(),
        measured[column(&split, "VC_V")].to_bits()
    );
}

#[test]
fn monitor_corner_does_not_delay_the_gate_or_change_its_sample() {
    let end = 4.25e-6;
    let mut baseline = None;
    for delta in [None, Some(0.02e-12), Some(0.3e-12)] {
        let mut v = buck(10, true, 1);
        v["simulation"]["stopTime_s"] = json!(PERIOD);
        v["parts"]["CMD"]["parameters"]["value"] = json!(0.425);
        v["parts"]["CAR1"] = json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":100000,"finalValue":0.425}});
        v["parts"]["Z"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":0.5/(end+0.01e-12),"phase_deg":180}},"record":{"output":true}});
        v["nets"]["gate"]
            .as_array_mut()
            .unwrap()
            .push(json!("Z.in"));
        if let Some(delta) = delta {
            v["parts"]["S"] =
                json!({"type":"step","parameters":{"stepTime_s":end+delta,"before":0,"after":1}});
            v["parts"]["OBS"] =
                json!({"type":"comparator","parameters":{},"record":{"output":true}});
            v["nets"]["obs"] = json!(["S.out", "OBS.plus"]);
            v["nets"]["command"]
                .as_array_mut()
                .unwrap()
                .push(json!("OBS.minus"));
        }
        let wave = simulate(&document(&v), || false).unwrap();
        let edges = gate_edges(&wave, "CMP1_out");
        assert_eq!(edges.len(), 2);
        assert_eq!([edges[0].1, edges[1].1], [1.0, 0.0]);
        assert!((edges[1].0 - end).abs() < 1e-16, "{delta:?}: {edges:?}");
        let z = column(&wave, "Z_out");
        assert!(wave.rows().all(|r| r[z] == 0.0));
        if let Some(base) = &baseline {
            assert_common_trace_bits(base, &wave);
            let at = end + delta.unwrap();
            let monitor = column(&wave, "OBS_out");
            assert_eq!(
                wave.rows().rfind(|r| (r[0] - at).abs() < 1e-20).unwrap()[monitor],
                1.0
            );
        } else {
            baseline = Some(wave);
        }
    }
}

#[test]
fn pulse_inside_relative_band_can_disappear() {
    for offset in [0.0, 400.0, -400.0] {
        let mut v = buck(10, true, 1);
        v["simulation"]["stopTime_s"] = json!(PERIOD);
        v["parts"]["CMD"] = json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
        v["parts"]["CAR1"] = json!({"type":"constant","parameters":{"value":offset}});
        for (id, t, a, b) in [
            ("A", 2e-6, offset, offset + 3e-10),
            ("B", 6e-6, 0.0, -3e-10),
        ] {
            v["parts"][id] =
                json!({"type":"step","parameters":{"stepTime_s":t,"before":a,"after":b}});
        }
        v["nets"]["a"] = json!(["A.out", "CMD.in1"]);
        v["nets"]["b"] = json!(["B.out", "CMD.in2"]);
        let wave = simulate(&document(&v), || false).unwrap();
        let edges = gate_edges(&wave, "CMP1_out");
        if offset == 0.0 {
            assert_eq!(edges.len(), 2);
            assert_eq!([edges[0].1, edges[1].1], [1.0, 0.0]);
            assert!((edges[0].0 - 2e-6).abs() < 1e-16 && (edges[1].0 - 6e-6).abs() < 1e-16);
        } else {
            assert!(edges.is_empty(), "{offset}: {edges:?}");
        }
    }
}

#[test]
fn comparator_tie_band_scales_with_the_inputs() {
    for base in [0.0_f64, 0.425, 400.0, -400.0] {
        for delta in [
            0.0,
            base.abs() * 0.5e-12,
            base.abs() * 2e-12,
            f64::from_bits(1),
        ] {
            let level = base + delta;
            let mut v = buck(10, true, 1);
            v["simulation"]["stopTime_s"] = json!(PERIOD);
            v["parts"]["CMD"]["parameters"]["value"] = json!(level);
            v["parts"]["CAR1"] = json!({"type":"constant","parameters":{"value":base}});
            let wave = simulate(&document(&v), || false).unwrap();
            let gate = column(&wave, "CMP1_out");
            assert!(
                wave.rows()
                    .all(|r| r[gate]
                        == f64::from(level - base > 1e-12 * level.abs().max(base.abs()))),
                "base={base}, delta={delta}"
            );
        }
    }
}

#[test]
fn window_merges_only_clock_coincident_opposite_edges() {
    for width in [PERIOD.next_up() - PERIOD, 0.3e-12, 1e-12] {
        let mut value = buck(10, true, 1);
        value["simulation"] = json!({"timeStep_s":1e-6,"stopTime_s":3.0*PERIOD});
        value["parts"]["CMD"] = json!({"type":"ramp","parameters":{"startTime_s":PERIOD,"slope_per_s":1000,"finalValue":1}});
        value["parts"]["CAR1"] = json!({"type":"constant","parameters":{"value":0}});
        window_comparator(&mut value, width * 1000.0);
        let wave = simulate(&document(&value), || false).unwrap();
        let edges = gate_edges(&wave, "CMP1_out");
        if width == PERIOD.next_up() - PERIOD {
            assert!(edges.is_empty(), "{edges:?}");
        } else {
            assert_eq!(edges.len(), 2);
            assert_eq!([edges[0].1, edges[1].1], [1.0, 0.0]);
            let timing_resolution = 1e-16;
            assert!((edges[0].0 - PERIOD).abs() < ROOT_TIME_TOLERANCE + timing_resolution);
            assert!((edges[1].0 - PERIOD - width).abs() < ROOT_TIME_TOLERANCE + timing_resolution);
        }
    }
}

#[test]
fn boundary_touch() {
    check_boundary_matrix(Boundary::Touch);
}

#[test]
fn boundary_start() {
    check_boundary_matrix(Boundary::Start);
}

#[test]
fn boundary_hold() {
    check_boundary_matrix(Boundary::Hold);
}

#[test]
fn ramp_and_triangle_cross_within_a_step() {
    let mut value = buck(10, true, 1);
    value["simulation"]["stopTime_s"] = json!(9e-6);
    value["parts"]["CMD"] = json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
    value["parts"]["OFFSET"] = json!({"type":"constant","parameters":{"value":0.2}});
    value["parts"]["RAMP"] =
        json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":20000,"finalValue":1}});
    value["nets"]["offset"] = json!(["OFFSET.out", "CMD.in1"]);
    value["nets"]["ramp"] = json!(["RAMP.out", "CMD.in2"]);
    let wave = simulate(&document(&value), || false).unwrap();
    assert!((gate_edges(&wave, "CMP1_out")[1].0 - 2.5e-6).abs() <= EDGE_TOLERANCE);
    let mut value = buck(10, true, 0);
    value["simulation"]["stopTime_s"] = json!(9e-6);
    for duty in [0.99, 1.0] {
        value["parts"]["CMD"]["parameters"]["value"] = json!(duty);
        let wave = simulate(&document(&value), || false).unwrap();
        let edges = gate_edges(&wave, "CMP1_out");
        if duty == 1.0 {
            assert_eq!(edges, [(0.0, 1.0)]);
        } else {
            assert_eq!(edges.len(), 3);
            assert!((edges[1].0 - 4.95e-6).abs() <= EDGE_TOLERANCE);
            assert!((edges[2].0 - 5.05e-6).abs() <= EDGE_TOLERANCE);
        }
    }
}

#[test]
fn comparator_gate_reports_missing_driver() {
    let mut value = buck(32, true, 1);
    value["nets"].as_object_mut().unwrap().remove("gate");
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("Q1"));
    assert!(error.message.contains("Q1.g"));
}

#[test]
fn comparator_gate_integrates_only_elapsed_intervals() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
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
        let rise = gate_edges(&wave, "CMP_out")[0].0;
        assert!((rise - 5e-6).abs() <= EDGE_TOLERANCE);
        let supply = value["parts"]["V1"]["parameters"]["voltage_V"]
            .as_f64()
            .unwrap();
        let capacitance = value["parts"]["C1"]["parameters"]["capacitance_F"]
            .as_f64()
            .unwrap();
        // Charge delivered during the OFF interval by the switch leakage.
        let limit = 2.0 * (supply / SWITCH_OFF_OHMS) * rise / capacitance;
        let at_rise = wave.rows().find(|row| row[0] == rise).unwrap()[column(&wave, "VC_V")];
        assert!(at_rise.abs() <= limit, "{at_rise:e} > {limit:e}");
        assert!(first_end[column(&wave, "VC_V")] > 0.0);
        let frequency = 1.0 / 12e-6;
        value["parts"]["PWM2"] =
            json!({"type": "pwm", "parameters": {"frequency_Hz": frequency, "duty": 0.5}});
        let wave = simulate(&document(&value), || false).unwrap();
        let integrated = column(&wave, &format!("{id}_out"));
        let gate = column(&wave, "CMP_out");
        // The unused PWM2 edge at 6 µs is an observation event. Its row shows
        // the integral up to 6 µs, 0.01 per µs. It is no update: the gate still
        // rises at the same time, and the integral has its values at 10 and 25 µs.
        assert_eq!(gate_edges(&wave, "CMP_out")[0].0, rise);
        for (time, expected) in [
            (rise, 1e4 * rise),
            (0.5 / frequency, 0.06),
            (10e-6, 0.1),
            (25e-6, 0.25),
        ] {
            let row = wave.rows().rfind(|row| row[0] == time).unwrap();
            assert!((row[integrated] - expected).abs() < 1e-15);
            assert_eq!(row[gate], 1.0);
        }
        value["parts"].as_object_mut().unwrap().remove("PWM2");
        value["parts"].as_object_mut().unwrap().remove(id);
    }
}

#[test]
fn comparator_pi_buck_tracks_five_volts_through_a_ccm_load_step() {
    let example = include_bytes!("../../../examples/buck-analog-pi.litzsim");
    let mut input: Value = serde_json::from_slice(example).unwrap();
    // Keep the original CCM operating point for both time steps.
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1.85);
    assert_eq!(input["simulation"]["timeStep_s"], json!(PERIOD / 128.0));
    for intervals in [128, 512] {
        input["simulation"]["timeStep_s"] = json!(PERIOD / f64::from(intervals));
        let circuit = document(&input);
        let start = std::time::Instant::now();
        let wave = simulate(&circuit, || false).unwrap();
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

fn initial_comparator_feedback_fixture() -> (Value, Value) {
    let mut value = buck(32, true, 1);
    value.as_object_mut().unwrap().remove("routes");
    value["simulation"]["stopTime_s"] = value["simulation"]["timeStep_s"].clone();
    value["parts"]["CMD"]["parameters"]["value"] = json!(1);
    let independent = value.clone();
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
    (independent, value)
}

#[test]
fn initial_comparator_feedback_is_read_before_switching_and_only_once() {
    let (independent, value) = initial_comparator_feedback_fixture();
    let independent = simulate(&document(&independent), || false).unwrap();
    assert_eq!(
        independent.rows().next().unwrap()[column(&independent, "CMP1_out")],
        1.0
    );
    let wave = simulate(&document(&value), || false).unwrap();
    let initial = wave.rows().next().unwrap();
    // The startup read sees the freewheel diode at 0 V and turns the MOSFET
    // on. The row shows the right limit with the driven MOSFET, where the sensor
    // reads the supply. A second read there would turn the comparator off. The
    // MOSFET carries the inductor current.
    let current = value["parts"]["L1"]["parameters"]["initialCurrent_A"]
        .as_f64()
        .unwrap();
    let supply = value["parts"]["V1"]["parameters"]["voltage_V"]
        .as_f64()
        .unwrap();
    let limit = 2.0 * (current + supply / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS;
    assert_eq!(initial[column(&wave, "CMP1_out")], 1.0);
    assert!(
        (initial[column(&wave, "VSW_V")] - supply).abs() <= limit,
        "{initial:?}"
    );
    assert_eq!(
        initial[column(&wave, "VS_out")],
        initial[column(&wave, "VSW_V")]
    );
    assert_eq!(initial[column(&wave, "L1_A")], 1.85);
    assert_eq!(initial[column(&wave, "VC_V")], 5.0);
}

#[test]
fn feedback_and_timed_switch_change_together_using_one_left_limit() {
    let edge = 15e-6_f64;
    let step = 10e-6;
    let mut value = json!({
        "version": 19,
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
    let left = full_edge.first().unwrap();
    let right = full_edge.last().unwrap();
    // One conducting branch supplies the inductor and the blocking branch leakage.
    let leak = (12.0 - 5.0) / SWITCH_OFF_OHMS;
    let drop = |current: f64| 2.0 * (current.abs() + leak) * SWITCH_ON_OHMS;
    let edge_limit = drop(left[i]);
    assert!((left[vm] - 5.0).abs() <= edge_limit, "{left:?}");
    assert!((right[vm] - 12.0).abs() <= edge_limit, "{right:?}");
    assert_eq!([left[gate], right[gate]], [0.0, 1.0]);
    // The integral is 1000·5·15 µs = 0.075 on both sides. The output adds the
    // sensor of each side, while the update has read 5 V alone. A sensor error e
    // adds e directly and at most 1000·e·15 µs through the integral. The former
    // left row showed the update at 10 µs, whose integral covered 10 µs only.
    let pi_limit = edge_limit * (1.0 + 1000.0 * edge);
    for (row, sensed) in [(left, 5.0), (right, 12.0)] {
        assert_eq!(row[vs], row[vm]);
        assert!((row[pi] - (sensed + 0.075)).abs() <= pi_limit);
    }
    assert_eq!(left[i], right[i]);
    assert!(right[i] > 0.0);
    let next = full.rows().rfind(|row| row[0] == 2.0 * step).unwrap();
    let next_limit = drop(next[i]);
    assert!((next[vs] - 12.0).abs() <= next_limit);
    assert!((next[pi] - 12.135).abs() <= next_limit * (1.0 + 1000.0 * 2.0 * step));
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
            for (short, long) in [(rows.first().unwrap(), left), (rows.last().unwrap(), right)] {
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
    fn falling_limits(wave: &Waveform, gate: usize, edge: f64) -> [&[f64]; 2] {
        let (left, right) = wave
            .rows()
            .zip(wave.rows().skip(1))
            .find(|(left, right)| {
                left[gate] == 1.0 && right[gate] == 0.0 && (right[0] - edge).abs() <= EDGE_TOLERANCE
            })
            .expect("falling comparator edge near the requested stop");
        assert!((left[0] - edge).abs() <= EDGE_TOLERANCE);
        [left, right]
    }

    let mut value = buck(32, true, 1);
    let edge = DUTY * PERIOD;
    let longer = edge + PERIOD / 64.0;
    let until = |value: &mut Value, stop| {
        value["simulation"]["stopTime_s"] = json!(stop);
        let (wave, warnings) = simulate_with_warnings(&document(value), |_| false).unwrap();
        assert!(warnings.is_empty());
        wave
    };
    let full = until(&mut value, longer);
    let gate = column(&full, "CMP1_out");
    let continued = falling_limits(&full, gate, edge);
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs());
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
            assert_eq!(short.rows().last().unwrap()[0], stop);
            let limits = falling_limits(&short, gate, edge);
            for (actual, expected) in limits.into_iter().zip(continued) {
                for (a, b) in actual[1..].iter().zip(&expected[1..]) {
                    assert!(
                        close(*a, *b),
                        "stop {stop:e}, stride {stride:?}: {a:e} vs {b:e}"
                    );
                }
            }
            assert!(
                short
                    .rows()
                    .take_while(|row| row[0] < limits[0][0])
                    .all(|short| full
                        .rows()
                        .any(|long| std::iter::zip(short, long).all(|(a, b)| close(*a, *b))))
            );
        }
    }
    assert_eq!(full.rows().last().unwrap()[0], longer);
}

#[test]
fn sine_voltage_sensor_finds_both_edges_around_the_crest() {
    // Crest at 137.5 us. Reversing both the leads and gain preserves the pulse.
    for (p, n, gain) in [("U.p", "U.n", 1), ("U.n", "U.p", -1)] {
        let case = json!({
            "version":36, "simulation":{"timeStep_s":25e-6,"stopTime_s":1e-3}, "layout":{},
            "parts":{
                "S":{"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":1000,"phase_deg":40.5}},
                "U":{"type":"voltageSensor","parameters":{"gain":gain}},
                "B":{"type":"constant","parameters":{"value":(0.01 * std::f64::consts::PI).cos()}},
                "Cmp":{"type":"comparator","parameters":{},"record":{"output":true}},
                "V":{"type":"dc","parameters":{"voltage_V":10}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
                "Q":{"type":"nmos","parameters":{},"record":{"current":true}},
                "G":{"type":"ground","parameters":{}}
            },
            "nets":{
                "sense":["S.p",p], "plus":["U.out","Cmp.plus"], "minus":["B.out","Cmp.minus"],
                "gate":["Cmp.out","Q.g"], "supply":["V.p","R.p"], "load":["R.n","Q.d"],
                "gnd":["G.ref","V.n","Q.s","S.n",n]
            }
        });
        super::pulse_edges(
            case,
            "Cmp_out",
            [25e-6, 100e-6],
            Some("Q_A"),
            [(132.5e-6, 1.), (142.5e-6, 0.)],
        );
    }
}

fn product_case() -> serde_json::Value {
    json!({
        "version":36, "simulation":{"timeStep_s":10e-6,"stopTime_s":60e-6}, "layout":{},
        "parts":{
            "X":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":20000,"finalValue":1}},
            "One":{"type":"constant","parameters":{"value":1}},
            "Complement":{"type":"sum","parameters":{"inputs":"+-","iconShape":"round"}},
            "Product":{"type":"multiply","parameters":{"inputs":"**","iconShape":"rectangular"}},
            "Threshold":{"type":"constant","parameters":{"value":0.2475}},
            "Cmp":{"type":"comparator","parameters":{},"record":{"output":true}},
            "V":{"type":"dc","parameters":{"voltage_V":10}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "Q":{"type":"nmos","parameters":{},"record":{"current":true}},
            "GND":{"type":"ground","parameters":{}}
        },
        "nets":{
            "x":["X.out","Complement.in2","Product.in1"], "one":["One.out","Complement.in1"],
            "complement":["Complement.out","Product.in2"], "product":["Product.out","Cmp.plus"],
            "threshold":["Threshold.out","Cmp.minus"], "gate":["Cmp.out","Q.g"],
            "supply":["V.p","R.p"], "load":["R.n","Q.d"], "return":["Q.s","GND.ref","V.n"]
        }
    })
}

#[test]
fn product_crosses_comparator_threshold_twice_inside_one_step() {
    super::pulse_edges(
        product_case(),
        "Cmp_out",
        [1e-6, 10e-6],
        Some("Q_A"),
        [(22.5e-6, 1.), (27.5e-6, 0.)],
    );
    // x(1-x) - (0.1155 + 0.32x) = -(x-0.33)(x-0.35).
    let mut moving = product_case();
    moving["parts"]["Threshold"]["parameters"]["value"] = json!(0.1155);
    moving["parts"]["Shift"] =
        json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
    moving["parts"]["Slope"] = json!({"type":"gain","parameters":{"gain":0.32}});
    moving["nets"]["x"]
        .as_array_mut()
        .unwrap()
        .push(json!("Slope.in"));
    moving["nets"]["threshold"] = json!(["Threshold.out", "Shift.in1"]);
    moving["nets"]["rise"] = json!(["Slope.out", "Shift.in2"]);
    moving["nets"]["moving"] = json!(["Shift.out", "Cmp.minus"]);
    super::pulse_edges(
        moving,
        "Cmp_out",
        [1e-6, 10e-6],
        Some("Q_A"),
        [(16.5e-6, 1.), (17.5e-6, 0.)],
    );
}

#[test]
#[ignore = "Ideal-switch current assertion awaits separate model approval"]
fn product_ideal_switch_current_matches_logic_level() {
    let circuit = product_case();
    let (wave, warnings, step) = simulate_with_details(&document(&circuit), |_| false).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(step.applied_s, 10e-6);
    let edges = gate_edges(&wave, "Cmp_out");
    // x(1-x) = 0.2475 at x = 0.45 and 0.55 on the 50 us ramp.
    assert_eq!(edges.len(), 2, "{edges:?}");
    for ((time, level), (expected, gate)) in edges.into_iter().zip([(22.5e-6, 1.), (27.5e-6, 0.)]) {
        assert!((time - expected).abs() <= EDGE_TOLERANCE);
        assert_eq!(level, gate);
    }
    let gate = column(&wave, "Cmp_out");
    let current = column(&wave, "Q_A");
    for row in wave.rows() {
        assert!((row[current] - row[gate]).abs() < 1e-9, "at {} s", row[0]);
    }
}
