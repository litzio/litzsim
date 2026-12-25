//! A record of what each accepted boundary did, for tests only. The hooks sit
//! where the solver accepts a time, captures a sample, commits a PI state,
//! latches a phase-shift PWM command and drives a switch. Trials, sampler
//! input evaluation and observation events between boundaries leave no entry.
use super::Device;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// One accepted time. Entries keep the order in which they happened.
#[derive(Clone, Debug, Default)]
pub(super) struct Boundary {
    pub time: f64,
    pub on_grid: bool,
    pub control: bool,
    pub captured: Vec<(String, f64)>,
    pub committed: Vec<Commit>,
    pub latched: Vec<Latch>,
    pub switched: Vec<(String, bool)>,
}

/// A PI state advanced once over `interval`. A PI inside a feedback loop of
/// control blocks alone takes another path and is not recorded.
#[derive(Clone, Debug)]
pub(super) struct Commit {
    pub block: String,
    pub interval: f64,
    pub state: f64,
    pub output: f64,
}

/// The command of one phase-shift PWM cycle after its limits. `start` and
/// `next` are the times computed by the block, not the accepted boundary.
#[derive(Clone, Debug)]
pub(super) struct Latch {
    pub pwm: String,
    pub start: f64,
    pub next: f64,
    pub frequency: f64,
    /// Of the second leg.
    pub phase: f64,
}

#[derive(Default)]
struct Trace {
    boundaries: Vec<Boundary>,
    on: BTreeMap<String, bool>,
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

fn record(entry: impl FnOnce(&mut Trace)) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            entry(trace);
        }
    });
}

fn at_last(entry: impl FnOnce(&mut Boundary)) {
    record(|trace| entry(trace.boundaries.last_mut().expect("time zero")));
}

/// Run `work` on this thread and return its boundaries, time zero first.
fn traced<T>(work: impl FnOnce() -> T) -> (T, Vec<Boundary>) {
    let start = Boundary {
        control: true,
        ..Boundary::default()
    };
    TRACE.set(Some(Trace {
        boundaries: vec![start],
        on: BTreeMap::new(),
    }));
    let result = work();
    (result, TRACE.take().expect("trace").boundaries)
}

pub(super) fn accepted(time: f64, on_grid: bool, control: bool) {
    record(|trace| {
        trace.boundaries.push(Boundary {
            time,
            on_grid,
            control,
            ..Boundary::default()
        });
    });
}

pub(super) fn captured(time: f64, block: &str, value: f64) {
    at_last(|boundary| {
        if boundary.time == time {
            boundary.captured.push((block.into(), value));
        }
    });
}

pub(super) fn committed(commit: Commit) {
    at_last(|boundary| boundary.committed.push(commit));
}

pub(super) fn latched(latch: Latch) {
    at_last(|boundary| boundary.latched.push(latch));
}

pub(super) fn driven(devices: &[Device<'_>]) {
    record(|trace| {
        let boundary = trace.boundaries.last_mut().expect("time zero");
        for device in devices {
            let on = trace.on.entry(device.id.into()).or_default();
            if *on != device.driven {
                *on = device.driven;
                boundary.switched.push((device.id.into(), device.driven));
            }
        }
    });
}

mod tests {
    use super::super::phase_shift_pwm::PhaseShiftPwm;
    use super::*;
    use crate::circuit::Document;
    use crate::solver::{same_clock_time, simulate};
    use crate::waves::Waveform;
    use serde_json::{Value, json};

    /// Cycle starts of a list of latched frequencies in whole hertz, as whole
    /// ticks of their least common multiple. No rounding happens before the
    /// final division, which returns the nearest f64.
    struct Schedule {
        ticks: Vec<u64>,
        per_second: u64,
    }

    impl Schedule {
        fn new(frequencies: &[u64]) -> Self {
            fn divisor(a: u64, b: u64) -> u64 {
                if b == 0 { a } else { divisor(b, a % b) }
            }
            let per_second = frequencies
                .iter()
                .fold(1, |all, &f| all / divisor(all, f) * f);
            let mut ticks = vec![0];
            for &f in frequencies {
                ticks.push(ticks.last().unwrap() + per_second / f);
            }
            // Both terms of the division are exact in f64.
            assert!(per_second < 1 << 53 && ticks.last().unwrap() < &(1 << 53));
            Self { ticks, per_second }
        }

        fn start(&self, cycle: usize) -> f64 {
            self.ticks[cycle] as f64 / self.per_second as f64
        }

        /// Whether a start is exactly `numerator / denominator` seconds.
        fn is(&self, cycle: usize, numerator: u64, denominator: u64) -> bool {
            u128::from(self.ticks[cycle]) * u128::from(denominator)
                == u128::from(numerator) * u128::from(self.per_second)
        }
    }

    #[test]
    fn whole_number_schedule_has_the_exact_cycle_starts() {
        let fixed = Schedule::new(&[120_000; 3_600]);
        assert!(fixed.is(1_200, 1, 100) && fixed.is(2_400, 2, 100) && fixed.is(3_600, 3, 100));
        assert_eq!(
            [1_200, 2_400, 3_600].map(|k| fixed.start(k)),
            [0.01, 0.02, 0.03]
        );
        let pair = Schedule::new(&[80_000, 120_000].repeat(960));
        assert!((0..=960).all(|k| pair.is(2 * k, k as u64, 48_000)));
        assert!(pair.is(1, 1, 80_000) && !pair.is(1, 1, 120_000));
    }

    /// Cycle starts the block computes when each cycle latches the next of
    /// `commands`, with limits of 80 and 120 kHz.
    fn block_starts(commands: &[f64]) -> Vec<Latch> {
        let circuit = control_circuit(["F", "H", "P", "PWM"], false);
        let mut timer = PhaseShiftPwm::new(&circuit.circuit().parts["PWM"]);
        let mut commands = commands.iter();
        let ((), boundaries) = traced(|| {
            loop {
                let time = timer.next_edge();
                let command = if timer.cycle_due(time) {
                    let Some(&frequency) = commands.next() else {
                        break;
                    };
                    Some((frequency, Default::default()))
                } else {
                    None
                };
                timer.advance("PWM", time, command, None).unwrap();
            }
        });
        boundaries.into_iter().flat_map(|b| b.latched).collect()
    }

    /// Adding the rounded period again and again moves the starts away from the
    /// exact schedule, mostly past the width that the solver joins as one instant.
    #[test]
    fn block_cycle_starts_drift_from_the_exact_schedule() {
        let alternating = [80_000, 120_000].repeat(1_440);
        let step = [vec![80_000; 800], vec![120_000; 2_400]].concat();
        let ramp = [80, 90, 96, 100, 108, 112, 120]
            .map(|khz| vec![khz * 1_000; 400])
            .concat();
        // Cycle, drift in femtoseconds, and whether it still is the same instant.
        type Checks<'a> = &'a [(usize, f64, bool)];
        let cases: [(&str, Vec<u64>, Checks); 4] = [
            (
                "fixed",
                vec![120_000; 3_600],
                &[
                    (1_200, 0.170, false),
                    (2_400, 0.239, false),
                    (3_600, -0.860, false),
                ],
            ),
            (
                "alternating",
                alternating,
                &[
                    (960, 0.163, false),
                    (1_920, -0.003, true),
                    (2_880, -1.103, false),
                ],
            ),
            ("step", step, &[(800, 0.158, false), (3_200, -0.874, false)]),
            (
                "ramp",
                ramp,
                &[(1_400, 0.142, false), (2_800, 0.961, false)],
            ),
        ];
        for (name, frequencies, checks) in cases {
            let exact = Schedule::new(&frequencies);
            // The ends of the range also arrive as commands beyond the limits.
            let commands: Vec<_> = frequencies
                .iter()
                .map(|&f| match f {
                    80_000 => 0.0,
                    120_000 => 1e6,
                    f => f as f64,
                })
                .collect();
            let latches = block_starts(&commands);
            assert_eq!(latches.len(), frequencies.len(), "{name}");
            assert_eq!(latches[0].start, 0.0);
            assert!(latches.windows(2).all(|pair| pair[0].next == pair[1].start));
            for (latch, &f) in latches.iter().zip(&frequencies) {
                assert_eq!(latch.frequency, f as f64, "{name}");
            }
            for &(cycle, drift_fs, same) in checks {
                let (start, exact) = (latches[cycle - 1].next, exact.start(cycle));
                let drift = (start - exact) * 1e15;
                assert!(
                    (drift - drift_fs).abs() < 1e-3,
                    "{name} {cycle}: {drift} fs"
                );
                assert_eq!(same_clock_time(start, exact), same, "{name} {cycle}");
            }
        }
    }

    const KP: f64 = 0.2;
    const KI: f64 = 500.0;
    const ERROR: f64 = 2.0;

    /// A 50 Hz angle flips the sign of a constant error, as the current loop
    /// of the single-stage charger does at the line zero crossing. The PI sets
    /// the phase of a 120 kHz full bridge. A sampler on the same 120 kHz clock
    /// reads the PI beside the PWM and drives a source of its own.
    /// `ids` names the frequency, sampler, PI and PWM, whose order in the file
    /// follows their names.
    fn control_circuit([f, hold, pi, pwm]: [&str; 4], record: bool) -> Document {
        let mut parts = json!({
            "Vac": {"type": "sine", "parameters": {
                "amplitude_V": 10, "frequency_Hz": 50, "thetaOutput": "zeroToTwoPi"
            }},
            "Rac": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
            "SIN": {"type": "sin", "parameters": {}},
            "ERR": {"type": "constant", "parameters": {"value": ERROR}},
            "SIGN": {"type": "mathFunction", "parameters": {
                "inputCount": 2, "expression": "x1*sign(x2)"
            }},
            "Vh": {"type": "signalVoltage", "parameters": {}},
            "Rh": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
            "Vdc": {"type": "dc", "parameters": {"voltage_V": 10}},
            "Rl": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
            "GND": {"type": "ground", "parameters": {}}
        });
        parts[f] = json!({"type": "constant", "parameters": {"value": 120_000}});
        parts[hold] = json!({"type": "sampler", "parameters": {
            "soc": {"mode": "fixed", "frequency_Hz": 120_000, "phase_deg": 0}
        }});
        parts[pi] = json!({"type": "pi", "parameters": {
            "kp": KP, "ki": KI, "min": -15, "max": 15, "initialIntegral": 3
        }});
        parts[pwm] = json!({"type": "phaseShiftPwm", "parameters": {
            "deadTime_s": 0, "minFrequency_Hz": 80_000, "maxFrequency_Hz": 120_000
        }});
        if record {
            for id in ["SIN", pi, hold, pwm] {
                parts[id]["record"] = json!({"output": true});
            }
            parts["Rl"]["record"] = json!({"voltage": true});
        }
        let mut nets = json!({
            "line": ["Vac.p", "Rac.p"],
            "theta": ["Vac.theta", "SIN.in"],
            "sin": ["SIN.out", "SIGN.in2"],
            "error": ["ERR.out", "SIGN.in1"],
            "signed": ["SIGN.out", format!("{pi}.in")],
            "phase": [format!("{pi}.out"), format!("{pwm}.phase"), format!("{hold}.in")],
            "held": [format!("{hold}.out"), "Vh.in"],
            "heldV": ["Vh.p", "Rh.p"],
            "frequency": [format!("{f}.out"), format!("{pwm}.frequency")],
            "bus": ["Vdc.p", "QA.d", "QC.d"],
            "a": ["QA.s", "QB.d", "Rl.p"],
            "b": ["QC.s", "QD.d", "Rl.n"],
            "gnd": ["GND.ref", "Vac.n", "Rac.n", "Vh.n", "Rh.n", "Vdc.n", "QB.s", "QD.s"]
        });
        for gate in ["A", "B", "C", "D"] {
            parts[format!("Q{gate}")] =
                json!({"type": "nmos", "parameters": {"onResistance_ohm": 0.01}});
            nets[format!("gate{gate}")] =
                json!([format!("{pwm}.gate{gate}"), format!("Q{gate}.g")]);
        }
        let circuit: Value = json!({
            "version": 31,
            "layout": {},
            "simulation": {"timeStep_s": 1e-5, "stopTime_s": 0.0201},
            "parts": parts,
            "nets": nets
        });
        Document::from_bytes(circuit.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn zero_crossing_on_a_cycle_start_splits_into_two_boundaries() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let first = ["F", "H", "P", "PWM"];
        for (ids, record) in [(first, true), (first, false), (["Z", "Y", "X", "A"], true)] {
            let circuit = control_circuit(ids, record);
            let [_, hold, pi, pwm] = ids;
            let plain = simulate(&circuit, || false).unwrap();
            let (wave, boundaries) = traced(|| simulate(&circuit, || false).unwrap());
            let bits = |wave: &Waveform| {
                let rows = wave.rows().flat_map(|row| row.iter().map(|v| v.to_bits()));
                rows.collect::<Vec<_>>()
            };
            assert_eq!(bits(&plain), bits(&wave), "tracing changed the run");

            // Every control boundary advances the PI once, from the last one.
            let mut control_time = 0.0;
            for boundary in boundaries.iter().skip(1).filter(|b| b.control) {
                let [commit] = &boundary.committed[..] else {
                    panic!("{boundary:?}");
                };
                assert_eq!(commit.block, pi);
                assert_eq!(commit.interval, boundary.time - control_time);
                control_time = boundary.time;
            }
            assert_eq!(control_time, 0.0201);

            // The grid and the sampler reach 20 ms first. The cycle start
            // follows 0.239 fs later and evaluates the PI a second time.
            let at = boundaries.iter().position(|b| b.time == 0.02).unwrap();
            let [grid, start] = &boundaries[at..at + 2] else {
                unreachable!()
            };
            assert!(grid.on_grid && !start.on_grid);
            let gap_fs = (start.time - grid.time) * 1e15;
            assert!((gap_fs - 0.239).abs() < 1e-3, "{gap_fs} fs");

            // Only the proportional term moves: the sign of the sine is -1
            // before the crossing, 0 on it and +1 after it.
            let state = grid.committed[0].state;
            assert!(close(start.committed[0].state, state));
            assert!(close(grid.committed[0].output, state));
            assert!(close(start.committed[0].output, state + KP * ERROR));

            // The sampler keeps the value before the crossing, whose interval
            // still integrates the negative error. The PWM takes the one after.
            let before = state - KI * ERROR * grid.committed[0].interval - KP * ERROR;
            let [(sampler, held)] = &grid.captured[..] else {
                panic!("{grid:?}");
            };
            assert!(sampler == hold && close(*held, before), "{held}");
            assert!(grid.latched.is_empty() && start.captured.is_empty());
            let [latch] = &start.latched[..] else {
                panic!("{start:?}");
            };
            assert!(latch.pwm == pwm && latch.start == start.time);
            assert_eq!(latch.phase, start.committed[0].output);

            // The gates carry that difference: the first leg rises with the
            // cycle and the second leg after the latched phase, 18.6 ns later
            // than the held value asks for.
            assert!(start.switched.contains(&("QA".into(), true)));
            let rise = boundaries[at..]
                .iter()
                .find(|b| b.switched.contains(&("QC".into(), true)))
                .unwrap()
                .time;
            let delay = |phase: f64| phase / 360.0 / 120_000.0;
            assert!((rise - 0.02 - delay(latch.phase)).abs() < 1e-15);
            let late_ns = (rise - 0.02 - delay(*held)) * 1e9;
            assert!((late_ns - 18.61).abs() < 0.01, "{late_ns} ns");
        }
    }
}
