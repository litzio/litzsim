//! Digital PWM event timetables (#337). Every expected time comes from the
//! hand schedule in docs/spikes/2026-12-06-digital-pwm.md: SOC, ISR
//! completion, shadow load, gate request and turn-on dead time.

use litzsim_core::circuit::{Document, Fragment, Operation, apply, copy};
use litzsim_core::solver::simulate;
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

const EDGE_LIMIT: f64 = 1e-12;
const F: f64 = 250e3;
const T: f64 = 1.0 / F;
const SWITCH_OFF_OHMS: f64 = 10e6;
/// A power-of-two frequency makes every scheduled time exact in binary.
const DYADIC_F: f64 = 262_144.0;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn run(value: &Value) -> Waveform {
    simulate(&document(value), || false).unwrap()
}

mod wave;
use wave::column;

#[derive(Clone, Copy)]
struct Timer {
    frequency: f64,
    soc_prd: bool,
    delay: f64,
    load: &'static str,
    dead: f64,
    initial: f64,
}

impl Timer {
    fn new(frequency: f64) -> Self {
        Self {
            frequency,
            soc_prd: false,
            delay: 0.0,
            load: "zero",
            dead: 0.0,
            initial: 0.0,
        }
    }

    fn parameters(self) -> Value {
        json!({
            "frequency_Hz": self.frequency,
            "socEvent": if self.soc_prd { "prd" } else { "zero" },
            "isrDelay_s": self.delay,
            "shadowLoad": self.load,
            "deadTime_s": self.dead,
            "initialDuty": self.initial
        })
    }
}

/// A half-bridge leg into an inductor returning to half the input voltage,
/// so the inductor current changes sign within each period. The command
/// reaches the duty through a SOC sampler of the same PWM.
fn leg(timer: Timer, command: Value, step: f64, stop: f64) -> Value {
    json!({
        "version": 19,
        "simulation": {"timeStep_s": step, "stopTime_s": stop},
        "layout": {},
        "parts": {
            "V1": {"type": "dc", "parameters": {"voltage_V": 10}},
            "VM": {"type": "dc", "parameters": {"voltage_V": 5}},
            "Q1": {"type": "nmos", "parameters": {}, "record": {"current": true}},
            "Q2": {"type": "nmos", "parameters": {}, "record": {"current": true}},
            "L1": {"type": "inductor", "parameters": {"inductance_H": 1e-5, "initialCurrent_A": 0}, "record": {"current": true}},
            "GND": {"type": "ground", "parameters": {}},
            "CMD": command,
            "ZOH": {"type": "sampler", "parameters": {"soc": {"mode": "pwmSoc", "pwm": "DPWM1"}}, "record": {"output": true}},
            "DPWM1": {"type": "digitalPwm", "parameters": timer.parameters(), "record": {"output": true}}
        },
        "nets": {
            "input": ["V1.p", "Q1.d"],
            "sw": ["Q1.s", "Q2.d", "L1.p"],
            "mid": ["L1.n", "VM.p"],
            "ground": ["GND.ref", "V1.n", "VM.n", "Q2.s"],
            "gate_a": ["DPWM1.gateA", "Q1.g"],
            "gate_b": ["DPWM1.gateB", "Q2.g"],
            "command": ["CMD.out", "ZOH.in"],
            "duty": ["ZOH.out", "DPWM1.duty"]
        }
    })
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

fn step_command(at: f64, before: f64, after: f64) -> Value {
    json!({"type": "step", "parameters": {"stepTime_s": at, "before": before, "after": after}})
}

/// The active duty of each half period. SOC reads the command's left value,
/// the ISR completes at SOC + delay, and an allowed load copies the latest
/// completed value, including one completing at the load itself.
fn active_duties(timer: Timer, command: impl Fn(f64) -> f64, halves: u32) -> Vec<f64> {
    let position = if timer.soc_prd { 0.5 } else { 0.0 };
    let isr = |n: u32| {
        let soc = (f64::from(n) + position) / timer.frequency;
        (soc + timer.delay, command(soc).clamp(0.0, 1.0))
    };
    let (mut shadow, mut active, mut next) = (timer.initial, timer.initial, 0);
    (0..halves)
        .map(|half| {
            let at = f64::from(half) / (2.0 * timer.frequency);
            while isr(next).0 <= at {
                shadow = isr(next).1;
                next += 1;
            }
            let zero = half % 2 == 0;
            if (zero && timer.load != "prd") || (!zero && timer.load != "zero") {
                active = shadow;
            }
            active
        })
        .collect()
}

/// Gate edges `(time, gate, level)` for gate A (0) and B (1). Request A is
/// high from ZERO until `(n + D/2)/f` and from `(n + 1 - D/2)/f`. A request
/// change turns the other gate off at once; the requested gate turns on
/// after the dead time unless the request reverses first or at that time.
fn hand_edges(timer: Timer, duties: &[f64], stop: f64) -> Vec<(f64, usize, f64)> {
    let f = timer.frequency;
    let mut changes: Vec<(f64, bool)> = Vec::new();
    let mut request = None;
    for (half, &duty) in duties.iter().enumerate() {
        let start = half as f64 / (2.0 * f);
        let n = (half / 2) as f64;
        let (level, edge) = if duty <= 0.0 {
            (false, None)
        } else if duty >= 1.0 {
            (true, None)
        } else if half % 2 == 0 {
            (true, Some((n + duty / 2.0) / f))
        } else {
            (false, Some((n + 1.0 - duty / 2.0) / f))
        };
        if request != Some(level) {
            changes.push((start, level));
        }
        request = Some(level);
        if let Some(edge) = edge {
            changes.push((edge, !level));
            request = Some(!level);
        }
    }
    let mut gates = [false; 2];
    let mut edges = Vec::new();
    for (index, &(at, request)) in changes.iter().enumerate() {
        let (on, off) = if request { (0, 1) } else { (1, 0) };
        if gates[off] {
            gates[off] = false;
            edges.push((at, off, 0.0));
        }
        let due = at + timer.dead;
        let reversal = changes.get(index + 1).map_or(f64::INFINITY, |c| c.0);
        if due < reversal {
            gates[on] = true;
            edges.push((due, on, 1.0));
        }
    }
    edges.retain(|edge| edge.0 < stop);
    sorted(edges)
}

fn sorted(mut edges: Vec<(f64, usize, f64)>) -> Vec<(f64, usize, f64)> {
    edges.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap()
            .then(a.2.partial_cmp(&b.2).unwrap())
            .then(a.1.cmp(&b.1))
    });
    edges
}

/// Observed gate edges before `stop`. Asserts that the gates never overlap.
fn observed_edges(wave: &Waveform, stop: f64) -> Vec<(f64, usize, f64)> {
    let gates = [column(wave, "DPWM1_gateA"), column(wave, "DPWM1_gateB")];
    let mut levels = [0.0; 2];
    let mut edges = Vec::new();
    for row in wave.rows() {
        assert!(
            row[gates[0]] == 0.0 || row[gates[1]] == 0.0,
            "gate overlap at {}",
            row[0]
        );
        if row[0] >= stop {
            break;
        }
        for gate in 0..2 {
            if row[gates[gate]] != levels[gate] {
                levels[gate] = row[gates[gate]];
                edges.push((row[0], gate, levels[gate]));
            }
        }
    }
    sorted(edges)
}

fn assert_edges(observed: &[(f64, usize, f64)], expected: &[(f64, usize, f64)]) {
    assert_eq!(
        observed.iter().map(|e| (e.1, e.2)).collect::<Vec<_>>(),
        expected.iter().map(|e| (e.1, e.2)).collect::<Vec<_>>(),
        "edge order\nobserved {observed:?}\nexpected {expected:?}"
    );
    for (a, b) in observed.iter().zip(expected) {
        assert!((a.0 - b.0).abs() <= EDGE_LIMIT, "{a:?} vs {b:?}");
    }
}

/// The first time a channel takes `value`, and the row there.
fn first_at(wave: &Waveform, name: &str, value: f64) -> (f64, Vec<f64>) {
    let index = column(wave, name);
    let row = wave
        .rows()
        .find(|row| row[index] == value)
        .unwrap_or_else(|| panic!("{name} never reaches {value}"));
    (row[0], row.to_vec())
}

fn check_schedule(timer: Timer, command: Value, left: impl Fn(f64) -> f64, stop: f64) -> Waveform {
    let wave = run(&leg(timer, command, 1e-7, stop));
    let halves = (stop * 2.0 * timer.frequency).ceil() as u32 + 1;
    let expected = hand_edges(timer, &active_duties(timer, left, halves), stop);
    assert_edges(&observed_edges(&wave, stop), &expected);
    wave
}

// The design's example: T = 4 µs, SOC at ZERO. The 8 µs SOC command applies
// at 8 µs without delay, at 12 µs with a 100 ns ISR delay and ZERO load, and
// at 10 µs when both ZERO and PRD load.
#[test]
fn design_example_applies_the_command_at_the_documented_load() {
    let left = |t: f64| if t > 6e-6 { 0.25 } else { 0.5 };
    for (delay, load, applied, half) in [
        (0.0, "zero", 8e-6, 4.0),
        (1e-7, "zero", 12e-6, 6.0),
        (1e-7, "both", 10e-6, 5.0),
    ] {
        let timer = Timer {
            delay,
            load,
            dead: 1e-7,
            initial: 0.5,
            ..Timer::new(F)
        };
        let wave = check_schedule(timer, step_command(6e-6, 0.5, 0.25), left, 20e-6);
        let (time, row) = first_at(&wave, "DPWM1_duty", 0.25);
        assert!(
            (time - applied).abs() <= EDGE_LIMIT,
            "{load} {delay}: {time}"
        );
        assert_eq!(row[column(&wave, "DPWM1_loadTick")], half);
        let (isr, row) = first_at(&wave, "DPWM1_shadow", 0.25);
        assert!((isr - (8e-6 + delay)).abs() <= EDGE_LIMIT);
        assert_eq!(row[column(&wave, "DPWM1_isrTick")], 2.0);
        assert_eq!(row[column(&wave, "DPWM1_socTick")], 2.0);
    }
}

// ISR completion just before, at and just after a PRD load. Completion at
// the load applies there; completion after it waits for the next PRD.
#[test]
fn isr_before_at_and_after_a_load() {
    let period = 1.0 / DYADIC_F;
    let tiny = 2f64.powi(-30);
    let left = move |t: f64| if t > 1.5 * period { 0.25 } else { 0.5 };
    for (delay, applied) in [
        (period / 2.0 - tiny, 2.5 * period),
        (period / 2.0, 2.5 * period),
        (period / 2.0 + tiny, 3.5 * period),
    ] {
        let timer = Timer {
            delay,
            load: "prd",
            dead: 2f64.powi(-25),
            initial: 0.5,
            ..Timer::new(DYADIC_F)
        };
        let wave = check_schedule(
            timer,
            step_command(1.5 * period, 0.5, 0.25),
            left,
            5.0 * period,
        );
        let (time, _) = first_at(&wave, "DPWM1_duty", 0.25);
        assert_eq!(time, applied, "delay {delay}");
    }
}

// Every SOC event and load setting, with the ISR between the SOC and the
// next half-period boundary.
#[test]
fn each_soc_event_and_load_setting_applies_at_its_boundary() {
    for (soc_prd, load, step_at, applied) in [
        (false, "zero", 1.5 * T, 3.0 * T),
        (false, "prd", 1.5 * T, 2.5 * T),
        (false, "both", 1.5 * T, 2.5 * T),
        (true, "zero", 2.0 * T, 3.0 * T),
        (true, "prd", 2.0 * T, 3.5 * T),
        (true, "both", 2.0 * T, 3.0 * T),
    ] {
        let timer = Timer {
            soc_prd,
            delay: T / 4.0,
            load,
            dead: 5e-8,
            initial: 0.6,
            ..Timer::new(F)
        };
        let left = move |t: f64| if t > step_at { 0.3 } else { 0.6 };
        let wave = check_schedule(timer, step_command(step_at, 0.6, 0.3), left, 6.0 * T);
        let (time, _) = first_at(&wave, "DPWM1_duty", 0.3);
        assert!(
            (time - applied).abs() <= EDGE_LIMIT,
            "{soc_prd} {load}: {time}"
        );
    }
}

// Duty 1 holds A on and duty 0 holds B on; the change at a load moves the
// request at the boundary and the other gate waits for the dead time.
#[test]
fn zero_and_full_duty_hold_one_gate() {
    for (before, after) in [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.0, 0.0)] {
        let timer = Timer {
            dead: 1e-7,
            initial: before,
            ..Timer::new(F)
        };
        let left = move |t: f64| if t > 1.5 * T { after } else { before };
        let wave = check_schedule(timer, step_command(1.5 * T, before, after), left, 4.0 * T);
        let edges = observed_edges(&wave, 4.0 * T);
        let gate = |duty: f64| usize::from(duty == 0.0);
        let mut expected = vec![(1e-7, gate(before), 1.0)];
        if before != after {
            expected.push((2.0 * T, gate(before), 0.0));
            expected.push((2.0 * T + 1e-7, gate(after), 1.0));
        }
        assert_edges(&edges, &expected);
    }
}

// A pulse as long as the dead time: the turn-on falls due exactly when the
// request reverses, so it is cancelled. A pulse 2^-30 s longer turns on.
#[test]
fn turn_on_due_at_the_reversal_is_cancelled() {
    let period = 1.0 / DYADIC_F;
    let duty = 2f64.powi(-7);
    for (dead, a_pulses) in [(duty * period, 0), (duty * period - 2f64.powi(-30), 3)] {
        let timer = Timer {
            dead,
            initial: duty,
            ..Timer::new(DYADIC_F)
        };
        let wave = check_schedule(timer, constant(duty), |_| duty, 4.0 * period);
        let edges = observed_edges(&wave, 4.0 * period);
        let rises = edges.iter().filter(|e| e.1 == 0 && e.2 == 1.0).count();
        assert_eq!(rises, a_pulses, "dead {dead}");
    }
}

// A comparator flips at the SOC. The sampler reads its left value, so the
// duty follows one period later.
#[test]
fn soc_coincident_with_a_comparator_reads_the_left_value() {
    let period = 4.25e-6;
    let timer = Timer {
        dead: 1e-7,
        ..Timer::new(1.0 / period)
    };
    let mut value = leg(
        timer,
        json!({"type": "comparator", "parameters": {}, "record": {"output": true}}),
        2.5e-7,
        3.0 * period,
    );
    value["parts"]["RAMP"] = json!({"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 1000, "finalValue": 1}});
    value["parts"]["LEVEL"] = constant(0.00425);
    value["nets"]["ramp"] = json!(["RAMP.out", "CMD.plus"]);
    value["nets"]["level"] = json!(["LEVEL.out", "CMD.minus"]);
    let wave = run(&value);
    let columns = ["CMD_out", "ZOH_out", "DPWM1_duty"].map(|name| column(&wave, name));
    let at_soc: Vec<_> = wave
        .rows()
        .filter(|row| (row[0] - period).abs() < 1e-16)
        .map(|row| columns.map(|i| row[i]))
        .collect();
    assert_eq!(at_soc, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
    let (time, _) = first_at(&wave, "DPWM1_duty", 1.0);
    assert!((time - 2.0 * period).abs() <= EDGE_LIMIT);
    let expected = vec![
        (1e-7, 1, 1.0),
        (2.0 * period, 1, 0.0),
        (2.0 * period + 1e-7, 0, 1.0),
    ];
    assert_edges(&observed_edges(&wave, 3.0 * period), &expected);
}

// The stop time on a scheduled event records its left and right rows, the
// same as a longer run at that time.
#[test]
fn final_boundary_records_both_limits() {
    let timer = Timer {
        dead: 1e-7,
        initial: 0.5,
        ..Timer::new(F)
    };
    let duty_step = step_command(1.5 * T, 0.5, 0.25);
    let long = run(&leg(timer, duty_step.clone(), 1e-7, 4.0 * T));
    // The 0.25 duty loads at 2 T, A falls at 2.125 T and B turns on 100 ns later.
    for stop in [2.0 * T, 2.125 * T, 2.125 * T + 1e-7] {
        for stop in [stop.next_down(), stop, stop.next_up()] {
            let short = run(&leg(timer, duty_step.clone(), 1e-7, stop));
            let control: Vec<_> = short
                .channels()
                .iter()
                .enumerate()
                .filter(|(_, c)| c.name.starts_with("DPWM1") || c.name == "ZOH_out")
                .map(|(i, _)| i)
                .collect();
            let pick = |row: &[f64]| control.iter().map(|&i| row[i]).collect::<Vec<_>>();
            let mut tail: Vec<_> = short.rows().rev().take(2).collect();
            tail.reverse();
            assert!(tail.iter().all(|row| row[0] == stop), "stop {stop}");
            let reference: Vec<_> = long
                .rows()
                .filter(|row| (row[0] - stop).abs() <= 8.0 * f64::EPSILON * stop)
                .collect();
            assert_eq!(reference.len(), 2, "stop {stop}");
            assert_ne!(pick(reference[0]), pick(reference[1]), "stop {stop}");
            for (a, b) in tail.iter().zip(&reference) {
                assert_eq!(pick(a), pick(b), "stop {stop}");
            }
        }
    }
}

// During dead time the body diode of the switch opposite the current
// carries it: Q2 for positive inductor current, Q1 for negative.
#[test]
fn dead_time_conducts_through_the_body_diode_in_the_current_direction() {
    let timer = Timer {
        dead: 2e-7,
        initial: 0.5,
        ..Timer::new(F)
    };
    let mut value = leg(timer, constant(0.5), 5e-8, 10.0 * T);
    let bus = value["parts"]["V1"]["parameters"]["voltage_V"]
        .as_f64()
        .unwrap();
    // The opposite MOSFET blocks about the bus voltage. Allow twice its leakage.
    // A forward voltage adds a second blocking path to each MOSFET.
    for (vf, paths) in [(0.0, 1.0), (0.7, 2.0)] {
        let leakage = 2.0 * paths * bus / SWITCH_OFF_OHMS;
        for id in ["Q1", "Q2"] {
            value["parts"][id]["record"] = json!({"voltage": true, "current": true});
            if vf > 0.0 {
                value["parts"][id]["parameters"] =
                    json!({"onResistance_ohm": 0.05, "bodyDiodeForwardVoltage_V": vf});
            }
        }
        let wave = run(&value);
        let [a, b, q1, q2, il, v1, v2] = [
            "DPWM1_gateA",
            "DPWM1_gateB",
            "Q1_A",
            "Q2_A",
            "L1_A",
            "Q1_V",
            "Q2_V",
        ]
        .map(|name| column(&wave, name));
        let (mut positive, mut negative) = (0, 0);
        for row in wave.rows().filter(|row| row[0] > 0.0) {
            assert!(row[a] == 0.0 || row[b] == 0.0);
            if row[a] != 0.0 || row[b] != 0.0 {
                continue;
            }
            // The conducting switch drops Vf and the on-resistance.
            let drop = vf + 0.05 * row[il].abs();
            if row[il] > 1e-3 {
                positive += 1;
                assert!((row[q2] + row[il]).abs() <= leakage, "{row:?}");
                assert!(row[q1].abs() <= leakage, "{row:?}");
                assert!(
                    vf == 0.0 || (row[v2] + drop).abs() <= leakage,
                    "{row:?} {drop}"
                );
            } else if row[il] < -1e-3 {
                negative += 1;
                assert!((row[q1] - row[il]).abs() <= leakage, "{row:?}");
                assert!(row[q2].abs() <= leakage, "{row:?}");
                assert!(
                    vf == 0.0 || (row[v1] + drop).abs() <= leakage,
                    "{row:?} {drop}"
                );
            }
        }
        assert!(positive >= 20 && negative >= 20, "{positive} {negative}");
    }
}

fn digital_buck(stop: f64, output_step: Option<f64>) -> Value {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    value["simulation"] = json!({"timeStep_s": 2e-8, "stopTime_s": stop});
    if let Some(step) = output_step {
        value["simulation"]["outputStep_s"] = json!(step);
    }
    value
}

// Recording on a coarser grid keeps the same events: each stored row equals
// the full run's row at that time, and a diagnostic is unchanged.
#[test]
fn recording_interval_keeps_events_and_diagnostics() {
    let stop = 60e-6;
    let full = run(&digital_buck(stop, None));
    let rows: Vec<_> = full.rows().collect();
    for output in [2e-8, 2e-7, 1e-6] {
        let coarse = run(&digital_buck(stop, Some(output)));
        assert_eq!(coarse.channels(), full.channels());
        let mut cursor = 0;
        for row in coarse.rows() {
            while (rows[cursor][0] - row[0]).abs() > 8.0 * f64::EPSILON * row[0] {
                cursor += 1;
            }
            assert_eq!(
                row[1..],
                rows[cursor][1..],
                "outputStep {output} at {}",
                row[0]
            );
            cursor += 1;
        }
        assert_eq!(coarse.rows().last(), full.rows().last());
    }
    let errors: Vec<_> = [None, Some(2e-7), Some(1e-6)]
        .map(|output| {
            let mut value = digital_buck(stop, output);
            value["parts"]["DPWM1"]["parameters"]["deadTime_s"] = json!(1e-25);
            simulate(&document(&value), || false).unwrap_err().message
        })
        .into();
    assert!(
        errors[0].contains("deadTime_s is below clock resolution"),
        "{}",
        errors[0]
    );
    assert!(errors.iter().all(|error| *error == errors[0]), "{errors:?}");
}

#[test]
fn closed_loop_follows_soc_isr_load_order() {
    // The example's first ISR at 0.1 µs computes the PI from the 0 V SOC
    // sample; the PRD load at 2 µs applies it and A falls at
    // (1 - D/2) T after the dead time of the first turn-on.
    let wave = run(&digital_buck(8e-6, None));
    let kp = 0.08;
    let ki = 80.0;
    let integral = 5.0 / 12.0 + (ki * 5.0) * T;
    let first = (kp * 5.0 + integral).clamp(0.01, 0.99);
    let (isr, row) = first_at(&wave, "DPWM1_shadow", first);
    assert!((isr - 1e-7).abs() <= EDGE_LIMIT);
    assert_eq!(row[column(&wave, "ZOH_V_out")], 0.0);
    let (load, row) = first_at(&wave, "DPWM1_duty", first);
    assert!((load - T / 2.0).abs() <= EDGE_LIMIT);
    assert_eq!(row[column(&wave, "DPWM1_loadTick")], 1.0);
    let edges = observed_edges(&wave, 4.0 * T);
    let rise = (1.0 - first / 2.0) * T;
    assert_edges(
        &edges[..4],
        &[
            (2e-8, 0, 1.0),
            ((5.0 / 24.0) * T, 0, 0.0),
            ((5.0 / 24.0) * T + 2e-8, 1, 1.0),
            (rise, 1, 0.0),
        ],
    );
}

fn diagnostic(value: &Value) -> (Option<String>, String) {
    let error = match Document::from_bytes(&serde_json::to_vec(value).unwrap()) {
        Err(error) => error,
        Ok(document) => simulate(&document, || false).unwrap_err(),
    };
    (error.target_id, error.message)
}

#[test]
fn diagnostics_name_the_part_and_rule() {
    let base = leg(Timer::new(F), constant(0.5), 1e-7, 2.0 * T);
    let with = |path: &[&str], new: Value| {
        let mut value = base.clone();
        let mut slot = &mut value;
        for key in path {
            slot = &mut slot[*key];
        }
        *slot = new;
        value
    };
    let parameter = |key: &str, new: Value| with(&["parts", "DPWM1", "parameters", key], new);
    let mut mismatches = Vec::new();
    for (value, target, message) in [
        (
            parameter("frequency_Hz", json!(0)),
            "DPWM1",
            "must have a positive, finite PWM frequency",
        ),
        (
            parameter("isrDelay_s", json!(T)),
            "DPWM1",
            "isrDelay_s must be in",
        ),
        (
            parameter("isrDelay_s", json!(-1e-9)),
            "DPWM1",
            "isrDelay_s must be in",
        ),
        (
            parameter("deadTime_s", json!(T / 2.0)),
            "DPWM1",
            "deadTime_s must be in",
        ),
        (
            parameter("initialDuty", json!(1.5)),
            "DPWM1",
            "initialDuty must be in [0, 1]",
        ),
        (
            parameter("socEvent", json!("mid")),
            "DPWM1",
            "socEvent must be one of zero, prd",
        ),
        (
            parameter("shadowLoad", json!(0)),
            "DPWM1",
            "shadowLoad must be one of zero, prd, both",
        ),
        (
            parameter("isrDelay_s", json!(1e-25)),
            "DPWM1",
            "isrDelay_s is below clock resolution",
        ),
        (
            parameter("deadTime_s", json!(1e-25)),
            "DPWM1",
            "deadTime_s is below clock resolution",
        ),
        (
            with(
                &["parts", "ZOH", "parameters", "soc"],
                json!({"mode": "pwmIsr", "pwm": "DPWM1"}),
            ),
            "ZOH",
            "soc requires fixed, pwm, onCenter, offCenter or pwmSoc mode",
        ),
        (
            with(
                &["parts", "CMD"],
                json!({"type": "step", "parameters": {"sampleClock": {"mode": "pwmIsr", "pwm": "DPWM1"}}}),
            ),
            "CMD",
            "pwmIsr sampleClock requires a PI",
        ),
        (
            with(
                &["parts", "ZOH", "parameters", "soc"],
                json!({"mode": "pwmSoc", "pwm": "V1"}),
            ),
            "ZOH",
            "V1 must identify a digital PWM",
        ),
        (
            with(
                &["parts", "ZOH", "parameters", "soc"],
                json!({"mode": "fixed", "frequency_Hz": F, "phase_deg": 0}),
            ),
            "DPWM1",
            "DPWM1.duty reads ZOH: an ISR input must be a DPWM1 SOC sampler (soc pwmSoc), a constant",
        ),
    ] {
        let (id, text) = diagnostic(&value);
        if id.as_deref() != Some(target) || !text.contains(message) {
            mismatches.push(format!("{target}: {message} <- {id:?}: {text}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");

    // An ISR reads a comparator, a non-finite duty, and a gate driving a
    // control input or a variable resistor are each diagnosed.
    let mut value = base.clone();
    value["parts"]["CMD"] = json!({"type": "comparator", "parameters": {}});
    value["parts"]["LEVEL"] = constant(0.5);
    value["nets"]["duty"] = json!(["CMD.out", "DPWM1.duty"]);
    value["nets"]["command"] = json!(["LEVEL.out", "CMD.plus", "CMD.minus", "ZOH.in"]);
    let (id, text) = diagnostic(&value);
    assert_eq!(id.as_deref(), Some("DPWM1"));
    assert!(
        text.starts_with("DPWM1.duty reads CMD: an ISR input"),
        "{text}"
    );

    let mut value = base.clone();
    value["parts"]["BIG"] = json!({"type": "gain", "parameters": {"gain": 10}});
    value["parts"]["CMD"] = constant(1e308);
    value["nets"]["duty"] = json!(["ZOH.out", "BIG.in"]);
    value["nets"]["scaled"] = json!(["BIG.out", "DPWM1.duty"]);
    let (id, text) = diagnostic(&value);
    assert_eq!(id.as_deref(), Some("BIG"));
    assert!(text.contains("Non-finite control output at 0 s"), "{text}");

    let mut value = base.clone();
    value["parts"]["G"] = json!({"type": "gain", "parameters": {"gain": 1}});
    value["nets"]["gate_b"] = json!(["DPWM1.gateB", "Q2.g", "G.in"]);
    let (id, text) = diagnostic(&value);
    assert_eq!(id.as_deref(), Some("G"));
    assert!(
        text.contains("G.in cannot use DPWM1.gateB: digital PWM gates drive NMOS gates only"),
        "{text}"
    );

    let mut value = base;
    value["parts"]["VR"] = json!({"type": "variableResistor", "parameters": {}});
    value["nets"]["gate_b"] = json!(["DPWM1.gateB", "Q2.g", "VR.r"]);
    value["nets"]["mid"] = json!(["L1.n", "VM.p", "VR.p"]);
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VR.n"));
    let (id, text) = diagnostic(&value);
    assert_eq!(id.as_deref(), Some("VR"));
    assert!(text.contains("VR.r cannot use DPWM1.gateB"), "{text}");
}

fn parameters_of(document: &Document, id: &str) -> Value {
    serde_json::from_slice::<Value>(&document.to_bytes()).unwrap()["parts"][id]["parameters"]
        .clone()
}

#[test]
fn edits_add_set_rename_copy_and_delete_keep_pwm_references() {
    let source = document(&leg(Timer::new(F), constant(0.5), 1e-7, 2.0 * T));
    let ops: Vec<Operation> = serde_json::from_value(json!([
        {"op": "add", "type": "digitalPwm", "grid": [10, 10]},
        {"op": "setParameter", "id": "DPWM2", "key": "shadowLoad", "value": "both"},
        {"op": "add", "type": "pi", "grid": [14, 10]},
        {"op": "setParameter", "id": "PI1", "key": "sampleClock", "value": {"mode": "pwmIsr", "pwm": "DPWM2"}}
    ]))
    .unwrap();
    let added = apply(&source, &source.revision(), &ops).unwrap().document;
    let parameters = parameters_of(&added, "DPWM2");
    assert_eq!(parameters.as_object().unwrap().len(), 6);
    for (key, value) in [
        ("frequency_Hz", 100000.0),
        ("isrDelay_s", 0.0),
        ("deadTime_s", 0.0),
        ("initialDuty", 0.0),
    ] {
        assert_eq!(parameters[key].as_f64(), Some(value), "{key}");
    }
    assert_eq!(
        (
            parameters["socEvent"].as_str(),
            parameters["shadowLoad"].as_str()
        ),
        (Some("zero"), Some("both"))
    );
    let reopened = Document::from_bytes(&added.to_bytes()).unwrap();
    assert_eq!(reopened.to_bytes(), added.to_bytes());

    for (op, message) in [
        (
            json!({"op": "setParameter", "id": "DPWM2", "key": "shadowLoad", "value": "late"}),
            "shadowLoad must be one of zero, prd, both",
        ),
        (
            json!({"op": "setParameter", "id": "ZOH", "key": "soc", "value": {"mode": "pwmSoc", "pwm": "Q1"}}),
            "Q1 must identify a digital PWM",
        ),
        (
            json!({"op": "delete", "id": "DPWM1"}),
            "PWM is referenced by ZOH",
        ),
    ] {
        let op: Operation = serde_json::from_value(op).unwrap();
        let error = apply(&added, &added.revision(), &[op]).unwrap_err();
        assert!(error.message.contains(message), "{}", error.message);
    }

    let op: Operation =
        serde_json::from_value(json!({"op": "rename", "id": "DPWM2", "newId": "ISR"})).unwrap();
    let renamed = apply(&added, &added.revision(), &[op]).unwrap().document;
    assert_eq!(parameters_of(&renamed, "PI1")["sampleClock"]["pwm"], "ISR");

    // A copied sampler keeps its reference to a PWM outside the fragment;
    // a copied PWM and sampler pair points at the new PWM.
    for (ids, pwm) in [(vec!["ZOH"], "DPWM1"), (vec!["ZOH", "DPWM1"], "DPWM3")] {
        let ids: Vec<String> = ids.into_iter().map(Into::into).collect();
        let copied = copy(&added, &ids).unwrap();
        let copied = copied.from_document(Some("leg".into()));
        let fragment = Fragment::from_text(&copied.to_text()).unwrap();
        let pasted = apply(
            &added,
            &added.revision(),
            &[Operation::Paste {
                fragment,
                grid: None,
                clocks: Default::default(),
                document_id: Some("leg".into()),
            }],
        )
        .unwrap();
        let sampler = pasted
            .receipt
            .created
            .iter()
            .find(|id| id.starts_with("ZOH"))
            .unwrap();
        assert_eq!(parameters_of(&pasted.document, sampler)["soc"]["pwm"], pwm);
    }

    let op: Operation = serde_json::from_value(json!({"op": "delete", "id": "PI1"})).unwrap();
    let freed = apply(&added, &added.revision(), &[op]).unwrap().document;
    let op: Operation = serde_json::from_value(json!({"op": "delete", "id": "DPWM2"})).unwrap();
    assert!(apply(&freed, &freed.revision(), &[op]).is_ok());
}

#[test]
fn isr_pi_drives_duty_through_all_three_trig_blocks() {
    let timer = Timer {
        delay: T / 8.0,
        load: "prd",
        initial: 0.25,
        ..Timer::new(F)
    };
    let mut circuit = leg(timer, constant(1.0), T / 10.0, T);
    circuit["parts"]["PI"] = json!({
        "type": "pi",
        "parameters": {"kp": 1, "ki": 0, "initialIntegral": 0, "min": 0, "max": 1,
                       "sampleClock": {"mode": "pwmIsr", "pwm": "DPWM1"}}
    });
    circuit["parts"]["X"] = constant(1.0);
    for (id, kind) in [("ANGLE", "atan2"), ("COS", "cos"), ("SIN", "sin")] {
        circuit["parts"][id] = json!({"type": kind, "parameters": {}, "record": {"output": true}});
    }
    for (net, pins) in [
        ("sample", ["ZOH.out", "PI.in"]),
        ("y", ["PI.out", "ANGLE.y"]),
        ("x", ["X.out", "ANGLE.x"]),
        ("angle", ["ANGLE.out", "COS.in"]),
        ("cosine", ["COS.out", "SIN.in"]),
        ("duty", ["SIN.out", "DPWM1.duty"]),
    ] {
        circuit["nets"][net] = json!(pins);
    }
    let wave = run(&circuit);
    let [angle, cos, sin, shadow, duty, isr] = [
        "ANGLE_out",
        "COS_out",
        "SIN_out",
        "DPWM1_shadow",
        "DPWM1_duty",
        "DPWM1_isrTick",
    ]
    .map(|name| column(&wave, name));
    // SOC captures 1. The same ISR computes atan2(1,1) = pi/4,
    // cos(pi/4) = 1/sqrt(2), and sin(1/sqrt(2)) before PRD loads duty.
    let expected = std::f64::consts::FRAC_1_SQRT_2.sin();
    let first = wave
        .rows()
        .find(|row| (row[shadow] - expected).abs() <= 1e-14)
        .unwrap();
    assert!((first[0] - timer.delay).abs() <= EDGE_LIMIT);
    assert_eq!(first[isr], 0.0);
    assert_eq!(first[duty], timer.initial);
    assert!((first[angle] - std::f64::consts::FRAC_PI_4).abs() <= 1e-14);
    assert!((first[cos] - std::f64::consts::FRAC_1_SQRT_2).abs() <= 1e-14);
    assert!((first[sin] - expected).abs() <= 1e-14);
    let loaded = wave
        .rows()
        .find(|row| (row[duty] - expected).abs() <= 1e-14)
        .unwrap();
    assert!((loaded[0] - T / 2.0).abs() <= EDGE_LIMIT);
}

#[test]
fn example_saves_and_reopens_identically() {
    let bytes = include_bytes!("../../../examples/digital-pwm-buck.litzsim");
    let document = Document::from_bytes(bytes).unwrap();
    let saved = document.to_bytes();
    let reopened = Document::from_bytes(&saved).unwrap();
    assert_eq!(reopened, document);
    assert_eq!(reopened.to_bytes(), saved);
    let mut older: Value = serde_json::from_slice(&saved).unwrap();
    older["version"] = json!(11);
    let error = Document::from_bytes(&serde_json::to_vec(&older).unwrap()).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("version"));
    assert!(error.message.contains("unsupported circuit version: 11"));
}

// An ISR one ulp before the next SOC cannot be ordered before that SOC, so
// it would read the next sample and apply it a period early. Both methods
// reject it with the PWM ID; 32 ulp is resolved and loads one period later.
#[test]
fn isr_at_the_next_soc_within_resolution_is_diagnosed() {
    let period = 1.0 / DYADIC_F;
    let ulp = period - period.next_down();
    for method in ["trapezoidal", "backwardEuler"] {
        let circuit = |delay: f64| {
            let timer = Timer {
                delay,
                dead: period / 16.0,
                ..Timer::new(DYADIC_F)
            };
            let mut value = leg(
                timer,
                step_command(period / 4.0, 0.0, 1.0),
                period / 32.0,
                3.0 * period,
            );
            value["simulation"]["integrationMethod"] = json!(method);
            value
        };
        let (id, text) = diagnostic(&circuit(period.next_down()));
        assert_eq!(id.as_deref(), Some("DPWM1"), "{method}: {text}");
        assert!(
            text.contains("ISR 0") && text.contains("SOC 1"),
            "{method}: {text}"
        );

        let wave = run(&circuit(period - 64.0 * ulp));
        let (load, row) = first_at(&wave, "DPWM1_duty", 1.0);
        assert_eq!(load, 2.0 * period, "{method}");
        assert_eq!(row[column(&wave, "DPWM1_loadTick")], 4.0);
        let (on, _) = first_at(&wave, "DPWM1_gateA", 1.0);
        assert!(
            (on - (2.0 * period + period / 16.0)).abs() <= EDGE_LIMIT,
            "{method}: {on}"
        );
    }
}

// A grid point or the stop time between ISR k and SOC k+1 can merge both
// into one accepted boundary although their nominal times are resolved.
// The boundary then spans more than one clock resolution and is diagnosed
// before any load or gate (rule 1); otherwise ISR k would read the sample of
// SOC k+1. An ISR later than a load beyond resolution but merged with it by
// the grid would hand the load a later value, and is diagnosed the same way.
#[test]
fn events_processed_out_of_nominal_order_are_diagnosed() {
    let period = 1.0 / DYADIC_F;
    let u = period.next_up() - period;
    let half = period / 2.0;
    let v = half.next_up() - half;
    let zero = |delay: f64, step: f64, stop: f64| {
        let timer = Timer {
            delay,
            dead: period / 16.0,
            ..Timer::new(DYADIC_F)
        };
        leg(timer, step_command(period / 4.0, 0.0, 1.0), step, stop)
    };
    let prd = {
        let timer = Timer {
            soc_prd: true,
            delay: period - 16.0 * u,
            load: "prd",
            dead: period / 16.0,
            ..Timer::new(DYADIC_F)
        };
        leg(
            timer,
            step_command(0.75 * period, 0.0, 1.0),
            (1.5 * period - 8.0 * u) / 64.0,
            2.0 * period,
        )
    };
    let late_isr = {
        let timer = Timer {
            delay: half + 12.0 * v,
            load: "prd",
            dead: period / 16.0,
            ..Timer::new(DYADIC_F)
        };
        leg(timer, constant(0.5), (half + 6.0 * v) / 16.0, 2.0 * period)
    };
    let mut mismatches = Vec::new();
    for method in ["trapezoidal", "backwardEuler"] {
        for (case, mut value, first, second) in [
            (
                "grid",
                zero(period - 12.0 * u, (period - 6.0 * u) / 32.0, 1.5 * period),
                "SOC 1",
                "ISR 0",
            ),
            (
                "stop",
                zero(period - 12.0 * u, period / 32.0, period - 6.0 * u),
                "SOC 1",
                "ISR 0",
            ),
            ("prd", prd.clone(), "SOC 1", "ISR 0"),
            ("load", late_isr.clone(), "ISR 0", "load 1"),
        ] {
            value["simulation"]["integrationMethod"] = json!(method);
            let outcome = match simulate(&document(&value), || false) {
                Ok(_) => "completed without a diagnostic".to_string(),
                Err(error)
                    if error.target_id.as_deref() == Some("DPWM1")
                        && error.message.contains(first)
                        && error.message.contains(second) =>
                {
                    continue;
                }
                Err(error) => error.message,
            };
            mismatches.push(format!("{method} {case}: {outcome}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

// An ISR one ulp before or after a PRD load ties with it within clock
// resolution, so the kind order (ISR before load) applies it at that PRD.
#[test]
fn isr_tied_with_a_load_within_resolution_loads_there() {
    let period = 1.0 / DYADIC_F;
    let half = period / 2.0;
    for method in ["trapezoidal", "backwardEuler"] {
        for delay in [half.next_down(), half.next_up()] {
            let timer = Timer {
                delay,
                load: "prd",
                dead: period / 16.0,
                initial: 0.25,
                ..Timer::new(DYADIC_F)
            };
            let mut value = leg(timer, constant(0.5), period / 32.0, 2.0 * period);
            value["simulation"]["integrationMethod"] = json!(method);
            let wave = run(&value);
            let (load, row) = first_at(&wave, "DPWM1_duty", 0.5);
            assert_eq!(load, half, "{method} {delay}");
            assert_eq!(
                row[column(&wave, "DPWM1_loadTick")],
                1.0,
                "{method} {delay}"
            );
            assert_eq!(row[column(&wave, "DPWM1_isrTick")], 0.0, "{method} {delay}");
        }
    }
}

// At 250 kHz an ISR delay of T/2 computes within a few ulp of each PRD, on
// either side. Every period loads the sample of its own SOC at that PRD.
#[test]
fn isr_at_half_period_loads_at_every_prd() {
    let periods = 2_500;
    for method in ["trapezoidal", "backwardEuler"] {
        let timer = Timer {
            delay: T / 2.0,
            load: "prd",
            dead: 20e-9,
            ..Timer::new(F)
        };
        let command = json!({"type": "ramp", "parameters": {"startTime_s": 0.0, "slope_per_s": 50.0, "finalValue": 1.0}});
        let mut value = leg(timer, command, 1e-7, f64::from(periods) * T);
        value["simulation"]["integrationMethod"] = json!(method);
        let wave = run(&value);
        let [load, isr, duty, sample] =
            ["DPWM1_loadTick", "DPWM1_isrTick", "DPWM1_duty", "ZOH_out"]
                .map(|name| column(&wave, name));
        let mut previous = -1.0;
        let mut loads = 0;
        let mut last_duty = -1.0;
        for row in wave.rows() {
            if row[load] == previous {
                continue;
            }
            previous = row[load];
            let half = row[load];
            assert_eq!(half, f64::from(2 * loads + 1), "{method} at {}", row[0]);
            let expected = half / 2.0 * T;
            assert!(
                (row[0] - expected).abs() <= EDGE_LIMIT,
                "{method} load {half} at {}",
                row[0]
            );
            assert_eq!(row[isr], (half - 1.0) / 2.0, "{method} load {half}");
            assert_eq!(row[duty], row[sample], "{method} load {half}");
            assert!(row[duty] > last_duty, "{method} load {half}");
            last_duty = row[duty];
            loads += 1;
        }
        assert_eq!(loads, periods, "{method}");
    }
}

// A request edge scheduled 12 ulp before a PRD load is outside resolution,
// but a grid point or the stop time between them merges both into one
// accepted boundary. Replacing the pending edge with the loaded duty would
// drop the turn-off, so the boundary is diagnosed (rule 1). Separated, A
// turns off at the edge and back on a dead time after the load. A PRD
// boundary without a load replaces the edge the same way.
#[test]
fn request_edge_merged_with_a_later_load_is_diagnosed() {
    let period = 1.0 / DYADIC_F;
    let half = period / 2.0;
    let v = half.next_up() - half;
    let circuit = |method: &str, load: &'static str, step: f64, stop: f64| {
        let timer = Timer {
            delay: period / 4.0,
            load,
            dead: period / 16.0,
            initial: 1.0 - 12.0 * f64::EPSILON,
            ..Timer::new(DYADIC_F)
        };
        let mut value = leg(timer, constant(1.0), step, stop);
        value["simulation"]["integrationMethod"] = json!(method);
        value
    };
    let mut mismatches = Vec::new();
    for method in ["trapezoidal", "backwardEuler"] {
        for (case, load, step, stop, boundary) in [
            (
                "grid",
                "prd",
                (half - 6.0 * v) / 16.0,
                0.75 * period,
                "load 1",
            ),
            ("stop", "prd", period / 32.0, half - 6.0 * v, "load 1"),
            (
                "no load",
                "zero",
                (half - 6.0 * v) / 16.0,
                0.75 * period,
                "PWM half 1",
            ),
        ] {
            let value = circuit(method, load, step, stop);
            let outcome = match simulate(&document(&value), || false) {
                Ok(_) => "completed without a diagnostic".to_string(),
                Err(error)
                    if error.target_id.as_deref() == Some("DPWM1")
                        && error.message.contains("gate request")
                        && error.message.contains(boundary) =>
                {
                    continue;
                }
                Err(error) => error.message,
            };
            mismatches.push(format!("{method} {case}: {outcome}"));
        }
        let stop = 0.75 * period;
        let wave = run(&circuit(method, "prd", period / 32.0, stop));
        assert_edges(
            &observed_edges(&wave, stop),
            &[
                (period / 16.0, 0, 1.0),
                (half - 12.0 * v, 0, 0.0),
                (half + period / 16.0, 0, 1.0),
            ],
        );
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

// Clock ties are not transitive: a turn-off request at H−6v, the PRD load at
// H and ISR 0 at H+6v each tie with their neighbour, but the set spans 12v,
// beyond resolution, and the load would drop the turn-off. The boundary is
// diagnosed with its earliest and latest events, also when the run stops at
// H. A grid point at H−9v separates the turn-off, which then takes effect.
#[test]
fn boundary_spanning_more_than_resolution_is_diagnosed() {
    let period = 1.0 / DYADIC_F;
    let half = period / 2.0;
    let v = half.next_up() - half;
    let circuit = |method: &str, step: f64, stop: f64| {
        let timer = Timer {
            delay: half + 6.0 * v,
            load: "prd",
            dead: period / 16.0,
            initial: 1.0 - 6.0 * f64::EPSILON,
            ..Timer::new(DYADIC_F)
        };
        let mut value = leg(timer, constant(1.0), step, stop);
        value["simulation"]["integrationMethod"] = json!(method);
        value
    };
    let mut mismatches = Vec::new();
    for method in ["trapezoidal", "backwardEuler"] {
        for (case, stop) in [("3T/4", 0.75 * period), ("H", half)] {
            let value = circuit(method, period / 32.0, stop);
            let outcome = match simulate(&document(&value), || false) {
                Ok(_) => "completed without a diagnostic".to_string(),
                Err(error)
                    if error.target_id.as_deref() == Some("DPWM1")
                        && error.message.contains("gate request 0")
                        && error.message.contains("ISR 0") =>
                {
                    continue;
                }
                Err(error) => error.message,
            };
            mismatches.push(format!("{method} stop {case}: {outcome}"));
        }
        let stop = 0.75 * period;
        let wave = run(&circuit(method, (half - 9.0 * v) / 16.0, stop));
        assert_edges(
            &observed_edges(&wave, stop),
            &[
                (period / 16.0, 0, 1.0),
                (half - 6.0 * v, 0, 0.0),
                (half + period / 16.0, 0, 1.0),
            ],
        );
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

// At 250 kHz, duty 0.01 and 20 ns dead time, the A turn-on after each PRD
// request lands on ZERO within an ulp in many periods. The whole run follows
// the hand schedule without a diagnostic.
#[test]
fn turn_on_within_an_ulp_of_zero_follows_the_schedule() {
    let (duty, dead, periods) = (0.01, 20e-9, 2_500);
    let near_zero = (0..periods)
        .filter(|&n| {
            let zero = f64::from(n + 1) / F;
            let on = (f64::from(n) + 1.0 - duty / 2.0) / F + dead;
            on != zero && (on - zero).abs() <= zero - zero.next_down()
        })
        .count();
    assert!(near_zero > 0);
    let stop = f64::from(periods) * T;
    for method in ["trapezoidal", "backwardEuler"] {
        let timer = Timer {
            dead,
            ..Timer::new(F)
        };
        let mut value = leg(timer, constant(duty), 1e-7, stop);
        value["simulation"]["integrationMethod"] = json!(method);
        let wave = run(&value);
        let halves = 2 * periods + 1;
        let expected = hand_edges(timer, &active_duties(timer, |_| duty, halves), stop);
        assert_edges(&observed_edges(&wave, stop), &expected);
    }
}

#[test]
fn isr_reads_secondary_park_output_from_its_soc_sample() {
    let timer = Timer::new(DYADIC_F);
    let period = 1.0 / timer.frequency;
    let mut value = leg(
        timer,
        step_command(period / 2.0, 0.25, 0.75),
        period / 8.0,
        2.0 * period,
    );
    value["parts"]["ZERO"] = constant(0.0);
    value["parts"]["IPARK"] = json!({
        "type": "dqToAlphaBeta", "parameters": {"alignment": "cos"}, "record": {"output": true}
    });
    value["nets"]["duty"] = json!(["IPARK.beta", "DPWM1.duty"]);
    value["nets"]["q"] = json!(["ZOH.out", "IPARK.q"]);
    value["nets"]["zero"] = json!(["ZERO.out", "IPARK.d", "IPARK.theta"]);
    let wave = run(&value);
    let active = column(&wave, "DPWM1_duty");
    let beta = column(&wave, "IPARK_beta");
    for (time, expected) in [(0.0, 0.25), (period, 0.75)] {
        let row = wave.rows().filter(|row| row[0] == time).last().unwrap();
        assert_eq!(row[active], expected, "at {time}");
        assert_eq!(row[beta], expected, "at {time}");
    }

    // Even through a secondary output, a raw continuous command is not an ISR input.
    value["nets"]["command"] = json!(["CMD.out", "ZOH.in", "IPARK.q"]);
    value["nets"].as_object_mut().unwrap().remove("q");
    let error = simulate(&document(&value), || false)
        .err()
        .expect("invalid ISR path");
    assert!(
        error.to_string().contains("DPWM1.duty reads CMD"),
        "{error}"
    );
}
