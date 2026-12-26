//! A record of what each accepted boundary did, for tests only. The hooks sit
//! where the solver accepts a time, captures a sample, commits a controller state,
//! latches a phase-shift PWM command and drives a switch. Trials, sampler
//! input evaluation and observation events between boundaries leave no entry.
use super::Device;
use super::control::sides::KeptReason;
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

/// The state of a PI, an integrator or a transfer function advanced once over
/// `interval`, alone or as a member of a feedback loop.
#[derive(Clone, Debug)]
pub(super) struct Commit {
    pub block: String,
    pub interval: f64,
    pub state: Vec<f64>,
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

/// What the evaluation of both sides of the recorded outputs did (#532). In this
/// trace every boundary is evaluated and compared with a repeated update.
#[derive(Clone, Debug, Default)]
pub(super) struct Sides {
    /// Why each output of a stored time keeps its former values.
    pub kept: BTreeMap<(u64, usize), Option<KeptReason>>,
    /// States whose repeated update gives the accepted bits.
    pub reproduced: u64,
    /// States whose repeated update does not.
    pub mismatched: u64,
    /// States whose update input the loop does not show.
    pub unverified: u64,
}

thread_local! {
    static SIDES: RefCell<Option<(bool, Sides)>> = const { RefCell::new(None) };
}

/// Run `work` and return the reasons that it has recorded. With `exhaustive`,
/// evaluate both sides also where nothing steps, and check the updates.
pub(super) fn with_sides<T>(exhaustive: bool, work: impl FnOnce() -> T) -> (T, Sides) {
    SIDES.set(Some((exhaustive, Sides::default())));
    let result = work();
    (result, SIDES.take().expect("trace").1)
}

pub(super) fn exhaustive() -> bool {
    SIDES.with_borrow(|sides| matches!(sides, Some((true, _))))
}

pub(super) fn kept(time: f64, output: usize, reason: Option<KeptReason>) {
    SIDES.with_borrow_mut(|sides| {
        if let Some((_, sides)) = sides {
            sides.kept.insert((time.to_bits(), output), reason);
        }
    });
}

/// `None` if the update used an input that the loop does not show.
pub(super) fn repeated(reproduced: Option<bool>) {
    SIDES.with_borrow_mut(|sides| {
        if let Some((_, sides)) = sides {
            *match reproduced {
                Some(true) => &mut sides.reproduced,
                Some(false) => &mut sides.mismatched,
                None => &mut sides.unverified,
            } += 1;
        }
    });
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
    use super::super::phase_shift_pwm::{CycleClock, PhaseShiftPwm};
    use super::*;
    use crate::circuit::Document;
    use crate::circuit::batch::Resistances;
    use crate::solver::{BranchPoint, same_clock_time, simulate};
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
        let circuit = document(&control_circuit(NAMES, false));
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

    /// The starts stay within the width that the solver joins as one instant,
    /// at a constant frequency and when every cycle latches another one.
    #[test]
    fn block_cycle_starts_follow_the_exact_schedule() {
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
                &[(1_200, 0.0, true), (2_400, 0.0, true), (3_600, 0.003, true)],
            ),
            (
                "alternating",
                alternating,
                &[(960, 0.0, true), (1_920, 0.0, true), (2_880, 0.003, true)],
            ),
            ("step", step, &[(800, 0.0, true), (3_200, 0.0, true)]),
            ("ramp", ramp, &[(1_400, 0.0, true), (2_800, 0.0, true)]),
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
            for (cycle, latch) in latches.iter().enumerate() {
                assert!(
                    same_clock_time(latch.start, exact.start(cycle)),
                    "{name} {cycle}"
                );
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

    #[test]
    fn two_million_changing_cycles_keep_the_exact_schedule() {
        let mut clock = CycleClock::new();
        // Pairs of an 80 and a 120 kHz cycle, up to 20.8 s.
        for pair in 1..=1_000_000_u64 {
            clock.advance(80_000.0);
            let start = clock.advance(120_000.0);
            assert!(same_clock_time(start, pair as f64 / 48_000.0), "{pair}");
        }
    }

    /// The elapsed time of the long run is far above the origin it adds to.
    #[test]
    fn a_long_run_after_one_cycle_keeps_the_rounding_error() {
        const RUN: usize = 1_000_000;
        let exact = Schedule::new(&[&[120_000][..], &vec![85_000; RUN], &[100_300]].concat());
        let mut clock = CycleClock::new();
        assert_eq!(clock.advance(120_000.0), exact.start(1));
        for _ in 1..RUN {
            clock.advance(85_000.0);
        }
        // The nearest f64 to the sum of the rounded products is one step off.
        let origin = clock.advance(85_000.0);
        assert_eq!(origin, exact.start(RUN + 1).next_up());
        assert_eq!(clock.advance(100_300.0), exact.start(RUN + 2));
    }

    const KP: f64 = 0.2;
    const KI: f64 = 500.0;
    const ERROR: f64 = 2.0;
    const NAMES: [&str; 4] = ["F", "H", "P", "PWM"];

    fn document(circuit: &Value) -> Document {
        Document::from_bytes(circuit.to_string().as_bytes()).unwrap()
    }

    fn bits(wave: &Waveform) -> Vec<u64> {
        let rows = wave.rows().flat_map(|row| row.iter().map(|v| v.to_bits()));
        rows.collect()
    }

    /// A 50 Hz angle flips the sign of a constant error, as the current loop
    /// of the single-stage charger does at the line zero crossing. The PI sets
    /// the phase of a 120 kHz full bridge. A sampler on the same 120 kHz clock
    /// reads the PI beside the PWM and drives a source of its own.
    /// `ids` names the frequency, sampler, PI and PWM, whose order in the file
    /// follows their names.
    fn control_circuit([f, hold, pi, pwm]: [&str; 4], record: bool) -> Value {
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
        json!({
            "version": 33,
            "layout": {},
            "simulation": {"timeStep_s": 1e-5, "stopTime_s": 0.0201},
            "parts": parts,
            "nets": nets
        })
    }

    /// Time as a whole number of 2^-90 s, exact for the times used here.
    fn ticks(seconds: f64) -> i128 {
        (seconds * 2_f64.powi(90)) as i128
    }

    fn seconds(ticks: i128) -> f64 {
        ticks as f64 / 2_f64.powi(90)
    }

    /// One period in ticks, from the whole number that the f64 frequency is at
    /// a scale of 2^36, so that only the last tick is rounded.
    fn period(frequency: f64) -> i128 {
        let scaled = frequency * 2_f64.powi(36);
        assert!(scaled.fract() == 0.0 && scaled < 2_f64.powi(53));
        (1_i128 << 126) / scaled as i128
    }

    /// The commands a source gives and the same curve for the hand calculation.
    type Command = (&'static str, Value, fn(f64) -> f64);

    fn frequency_commands() -> [Command; 4] {
        [
            (
                "fixed",
                json!({"type": "constant", "parameters": {"value": 120_000}}),
                |_| 120e3,
            ),
            // The commands pass the limits of the block on both sides.
            (
                "step",
                json!({"type": "step", "parameters": {
                    "stepTime_s": 0.0050031, "before": 60_000, "after": 250_000
                }}),
                |t| if t < 0.0050031 { 60e3 } else { 250e3 },
            ),
            (
                "ramp",
                json!({"type": "ramp", "parameters": {
                    "startTime_s": 0, "slope_per_s": 8e6, "finalValue": 160_000
                }}),
                |t| 8e6 * t,
            ),
            // Alternates every cycle and changes between the cycle starts.
            (
                "alternating",
                json!({"type": "mathFunction", "parameters": {
                    "inputCount": 1, "expression": "100000+x1*sign(sin(2*pi*48000*t+pi/3))"
                }}),
                |t| {
                    let turns = (t * 48_000.0 + 1.0 / 6.0).fract();
                    if turns < 0.5 { 120e3 } else { 80e3 }
                },
            ),
        ]
    }

    /// The circuit with another frequency source, a constant phase and a dead
    /// time.
    fn commanded(source: &Value, phase_deg: f64, dead_time: f64) -> Value {
        let mut circuit = control_circuit(NAMES, true);
        let parts = &mut circuit["parts"];
        parts["P"] = json!({"type": "constant", "parameters": {"value": phase_deg}});
        parts["PWM"]["parameters"]["deadTime_s"] = json!(dead_time);
        parts["F"] = source.clone();
        if source["type"] == "mathFunction" {
            parts["SWING"] = json!({"type": "constant", "parameters": {"value": 20_000}});
            circuit["nets"]["swing"] = json!(["SWING.out", "F.in1"]);
        }
        circuit["nets"]["signed"] = json!(["SIGN.out"]);
        circuit
    }

    #[test]
    fn cycles_and_switch_edges_follow_a_whole_number_calculation() {
        let commands = frequency_commands();
        for (command, phase, dead_time) in [
            (0, 180.0, 2e-7),
            (0, -180.0, 0.0),
            (1, 72.5, 0.0),
            (1, -180.0, 2e-7),
            (2, 72.5, 0.0),
            (2, -100.0, 2e-7),
            (3, 180.0, 0.0),
            (3, -100.0, 2e-7),
        ] {
            let (name, source, curve) = &commands[command];
            let name = format!("{name} {phase} {dead_time}");
            let mut circuit = commanded(source, phase, dead_time);
            let stop = 0.0200213;
            circuit["simulation"]["stopTime_s"] = json!(stop);
            let circuit = document(&circuit);
            let ((), boundaries) = traced(|| {
                simulate(&circuit, || false).unwrap();
            });

            let latches: Vec<_> = boundaries.iter().flat_map(|b| &b.latched).collect();
            // Requests of the two legs, each a time in ticks and the level.
            let mut requests = [vec![(0, true)], vec![(0, phase < 0.0)]];
            let mut start = 0;
            let mut cycle = 0;
            while seconds(start) < stop {
                let latch = latches[cycle];
                let frequency = curve(seconds(start)).clamp(80e3, 120e3);
                assert!(
                    (latch.frequency - frequency).abs() <= 1e-10 * frequency,
                    "{name} {cycle}"
                );
                assert!(
                    same_clock_time(latch.start, seconds(start)),
                    "{name} {cycle}: {} fs",
                    seconds(ticks(latch.start) - start) * 1e15
                );
                let length = period(frequency);
                let at = |degrees: f64| start + (length as f64 * (degrees / 360.0)) as i128;
                let mut request = |leg: usize, at, high| {
                    let list: &mut Vec<(i128, bool)> = &mut requests[leg];
                    // A later request at the same time wins.
                    list.retain(|&(other, _)| other != at);
                    list.push((at, high));
                };
                if cycle > 0 {
                    request(0, start, true);
                }
                request(0, at(180.0), false);
                if phase < 0.0 {
                    request(1, at(180.0 + phase), false);
                    request(1, at(360.0 + phase), true);
                } else {
                    request(1, at(phase), true);
                    request(1, at(180.0 + phase), false);
                }
                start += length;
                cycle += 1;
            }
            assert_eq!(latches.len(), cycle, "{name}");

            for (leg, pair) in [["QA", "QB"], ["QC", "QD"]].into_iter().enumerate() {
                for (id, level) in pair.into_iter().zip([true, false]) {
                    let mut expected: Vec<_> = requests[leg]
                        .iter()
                        .map(|&(at, high)| {
                            let on = high == level;
                            (seconds(at) + if on { dead_time } else { 0.0 }, on)
                        })
                        .filter(|&(at, _)| at < stop)
                        .collect();
                    // Every gate starts off.
                    if !expected[0].1 {
                        expected.remove(0);
                    }
                    let actual: Vec<_> = boundaries
                        .iter()
                        .flat_map(|b| b.switched.iter().map(move |(id, on)| (b.time, id, *on)))
                        .filter(|(_, switch, _)| *switch == id)
                        .map(|(time, _, on)| (time, on))
                        .collect();
                    assert_eq!(actual.len(), expected.len(), "{name} {id}");
                    for (&(at, on), (expected, level)) in actual.iter().zip(expected) {
                        assert!(
                            on == level && (at - expected).abs() <= 1e-12,
                            "{name} {id}: {at} and {expected}"
                        );
                    }
                }
            }
            // Edges on a grid time, a sample or a cycle start join it.
            for pair in boundaries.windows(2) {
                assert!(pair[1].time - pair[0].time > 1e-12, "{name}: {pair:?}");
            }
        }
    }

    #[test]
    fn a_branch_resumes_the_cycle_schedule() {
        let commands = frequency_commands();
        // After a step, inside a run of equal cycles, and between two changes.
        for (name, source, _) in [&commands[1], &commands[3]] {
            let circuit = document(&commanded(source, 72.5, 0.0));
            let (whole, all) = traced(|| simulate(&circuit, || false).unwrap());
            let until = 0.01237;
            let branch = BranchPoint::solve(&circuit, until, |_| false).unwrap();
            let (resumed, rest) = traced(|| {
                branch
                    .resume(&Resistances(BTreeMap::new()), &mut None, |_| false)
                    .unwrap()
            });
            let starts = |boundaries: &[Boundary]| {
                let latches = boundaries.iter().flat_map(|b| &b.latched);
                latches
                    .map(|latch| latch.start)
                    .filter(|&start| start > until)
                    .collect::<Vec<_>>()
            };
            assert!(starts(&rest).len() > 700);
            assert_eq!(starts(&rest), starts(&all), "{name}");
            assert_eq!(bits(&resumed.0), bits(&whole), "{name}");
        }
    }

    /// The branch leaves at 10 us, before the first tick of the PI at 15 us.
    #[test]
    fn a_branch_keeps_the_initial_output_of_a_clocked_pi() {
        let circuit = shared_phase(
            json!({
                "K": {"type": "sampler", "parameters": {
                    "soc": {"mode": "fixed", "frequency_Hz": 50_000, "phase_deg": 270}
                }},
                "P": {"type": "pi", "record": {"output": true}, "parameters": {
                    "kp": KP, "ki": KI, "min": -100, "max": 100, "initialIntegral": 90
                }}
            }),
            json!({"error": ["K.in"], "sample": ["K.out", "P.in"]}),
        );
        let (whole, all) = traced(|| simulate(&circuit, || false).unwrap());
        assert!(all[0].latched.iter().all(|latch| latch.phase == 90.0));
        let first = whole.rows().next().unwrap();
        assert_eq!(first[1], 90.0);
        let branch = BranchPoint::solve(&circuit, 1e-5, |_| false).unwrap();
        let resumed = branch
            .resume(&Resistances(BTreeMap::new()), &mut None, |_| false)
            .unwrap();
        assert_eq!(bits(&resumed.0), bits(&whole));
    }

    #[test]
    fn zero_crossing_on_a_cycle_start_is_one_boundary() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        for (ids, record) in [(NAMES, true), (NAMES, false), (["Z", "Y", "X", "A"], true)] {
            let circuit = document(&control_circuit(ids, record));
            let [_, hold, pi, pwm] = ids;
            let plain = simulate(&circuit, || false).unwrap();
            let (wave, boundaries) = traced(|| simulate(&circuit, || false).unwrap());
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

            // No other boundary splits either.
            for pair in boundaries.windows(2) {
                assert!(pair[1].time - pair[0].time > 1e-12, "{pair:?}");
            }

            // The grid, the sampler and the cycle start meet at 20 ms, and the
            // PI is evaluated once, with the sine at zero.
            let at = boundaries.iter().position(|b| b.time == 0.02).unwrap();
            let boundary = &boundaries[at];
            assert!(boundary.on_grid);
            let (state, output) = (boundary.committed[0].state[0], boundary.committed[0].output);
            assert!(close(output, state));

            // The sampler and the PWM of the same boundary both keep the value
            // before the crossing, whose interval still integrates the negative
            // error.
            let before = state - KI * ERROR * boundary.committed[0].interval - KP * ERROR;
            let [(sampler, held)] = &boundary.captured[..] else {
                panic!("{boundary:?}");
            };
            assert!(sampler == hold && close(*held, before), "{held}");
            let [latch] = &boundary.latched[..] else {
                panic!("{boundary:?}");
            };
            assert!(latch.pwm == pwm && latch.start == 0.02);
            assert!(latch.phase == *held && close(output - latch.phase, 0.404_106_288_6));

            // The gates follow it: the first leg rises with the cycle and the
            // second leg after the held phase.
            assert!(boundary.switched.contains(&("QA".into(), true)));
            let rise = boundaries[at..]
                .iter()
                .find(|b| b.switched.contains(&("QC".into(), true)))
                .unwrap()
                .time;
            let delay = |phase: f64| phase / 360.0 / 120_000.0;
            assert!((rise - 0.02 - delay(*held)).abs() < 1e-15);
        }
    }

    /// The circuit with the phase driven by `parts`, whose output is `P.out`,
    /// and two more PWMs on the same phase at 120 and 60 kHz.
    fn shared_phase(parts: Value, nets: Value) -> Document {
        let mut circuit = control_circuit(NAMES, false);
        circuit["parts"].as_object_mut().unwrap().remove("P");
        circuit["nets"]["signed"] = json!(["SIGN.out"]);
        for (id, part) in parts.as_object().unwrap() {
            circuit["parts"][id] = part.clone();
        }
        for (id, pins) in nets.as_object().unwrap() {
            let net = &mut circuit["nets"][id];
            if net.is_null() {
                *net = json!([]);
            }
            let net = net.as_array_mut().unwrap();
            net.extend(pins.as_array().unwrap().iter().cloned());
        }
        // They come before and after every other block of the file.
        circuit["parts"]["A1"] = circuit["parts"]["PWM"].clone();
        circuit["parts"]["Z1"] = circuit["parts"]["PWM"].clone();
        circuit["parts"]["Z1"]["parameters"]["minFrequency_Hz"] = json!(50_000);
        circuit["parts"]["HALF"] = json!({"type": "constant", "parameters": {"value": 60_000}});
        circuit["nets"]["half"] = json!(["HALF.out", "Z1.frequency"]);
        for (net, pin) in [
            ("frequency", "A1.frequency"),
            ("phase", "A1.phase"),
            ("phase", "Z1.phase"),
        ] {
            circuit["nets"][net]
                .as_array_mut()
                .unwrap()
                .push(json!(pin));
        }
        document(&circuit)
    }

    /// Every cycle takes the value that a sampler takes at the same time, from
    /// time zero to the stop time, whatever drives the input and however many
    /// PWMs start there. `expected` gives the value of cycle k, from its time.
    #[test]
    fn cycles_latch_what_a_sampler_takes_at_the_same_time() {
        const CYCLES: usize = 2_412;
        const RATE: f64 = 120e3;
        let sampler = json!({"type": "sampler", "parameters": {
            "soc": {"mode": "fixed", "frequency_Hz": RATE, "phase_deg": 0}
        }});
        let ramp = json!({"type": "ramp", "parameters": {
            "startTime_s": 0, "slope_per_s": 1_000, "finalValue": 100
        }});
        let sine = |t: f64| (100.0 * std::f64::consts::PI * t).sin();
        type Case<'a> = (&'a str, Value, Value, &'a dyn Fn(usize, f64) -> f64);
        let cases: [Case; 13] = [
            (
                "sensor",
                json!({"P": {"type": "voltageSensor", "parameters": {"gain": 3}}}),
                json!({"line": ["P.p"], "gnd": ["P.n"]}),
                &|_, t| 30.0 * sine(t),
            ),
            (
                "signal after a sensor",
                json!({
                    "S": {"type": "voltageSensor", "parameters": {"gain": 1}},
                    "P": {"type": "gain", "parameters": {"gain": 3}}
                }),
                json!({"line": ["S.p"], "gnd": ["S.n"], "sensed": ["S.out", "P.in"]}),
                &|_, t| 30.0 * sine(t),
            ),
            ("ramp", json!({"P": ramp}), json!({}), &|_, t| 1e3 * t),
            // The step is on cycle 1200. That cycle keeps the value before it.
            (
                "step",
                json!({"P": {"type": "step", "parameters": {
                    "stepTime_s": 0.01, "before": 10, "after": 40
                }}}),
                json!({}),
                &|k, _| if k <= 1_200 { 10.0 } else { 40.0 },
            ),
            // The comparator turns on cycles 1200 and 2400, which keep the value
            // before it.
            (
                "comparator",
                json!({
                    "C": {"type": "comparator", "parameters": {}},
                    "ZERO": {"type": "constant", "parameters": {"value": 0}},
                    "P": {"type": "gain", "parameters": {"gain": 30}}
                }),
                json!({"sin": ["C.plus"], "zero": ["ZERO.out", "C.minus"], "level": ["C.out", "P.in"]}),
                &|k, _| {
                    if k <= 1_200 || k > 2_400 { 30.0 } else { 0.0 }
                },
            ),
            // It waits for the initial solution when it depends on a sensor.
            (
                "comparator after a sensor",
                json!({
                    "S": {"type": "voltageSensor", "parameters": {"gain": 1}},
                    "C": {"type": "comparator", "parameters": {}},
                    "ZERO": {"type": "constant", "parameters": {"value": 0}},
                    "P": {"type": "gain", "parameters": {"gain": 30}}
                }),
                json!({
                    "bus": ["S.p"], "gnd": ["S.n"], "sensed": ["S.out", "C.plus"],
                    "zero": ["ZERO.out", "C.minus"], "level": ["C.out", "P.in"]
                }),
                &|k, _| if k == 0 { 0.0 } else { 30.0 },
            ),
            // A sampler already in the path delays the phase by one cycle, and
            // the first cycle has the zero from before any sample.
            (
                "sampler",
                json!({"R": ramp, "P": sampler}),
                json!({"ramp": ["R.out", "P.in"]}),
                &|k, _| {
                    if k == 0 {
                        0.0
                    } else {
                        1e3 * (k - 1) as f64 / RATE
                    }
                },
            ),
            // An earlier sampling time reaches the same cycle.
            (
                "earlier sampler",
                json!({"R": ramp, "P": {"type": "sampler", "parameters": {
                    "soc": {"mode": "fixed", "frequency_Hz": RATE, "phase_deg": 270}
                }}}),
                json!({"ramp": ["R.out", "P.in"]}),
                &|k, _| {
                    if k == 0 {
                        0.0
                    } else {
                        1e3 * (k as f64 - 0.25) / RATE
                    }
                },
            ),
            // A PI on the clock of its sampler also delays it by one cycle. The
            // first cycle has its initial state, and its first tick already
            // integrates one period.
            (
                "clocked PI",
                json!({"K": sampler, "P": {"type": "pi", "parameters": {
                    "kp": KP, "ki": KI, "min": -100, "max": 100, "initialIntegral": 3
                }}}),
                json!({"error": ["K.in"], "sample": ["K.out", "P.in"]}),
                &|k, _| {
                    if k == 0 {
                        3.0
                    } else {
                        3.0 + ERROR * (KP + KI * k as f64 / RATE)
                    }
                },
            ),
            (
                "clocked PI beyond its limit",
                json!({"K": sampler, "P": {"type": "pi", "parameters": {
                    "kp": KP, "ki": KI, "min": -100, "max": 90, "initialIntegral": 120
                }}}),
                json!({"error": ["K.in"], "sample": ["K.out", "P.in"]}),
                &|_, _| 90.0,
            ),
            (
                "clocked PI behind a gain",
                json!({"K": sampler, "P": {"type": "gain", "parameters": {"gain": 2}},
                    "I": {"type": "pi", "parameters": {
                        "kp": KP, "ki": 0, "min": -100, "max": 100, "initialIntegral": 3
                }}}),
                json!({"error": ["K.in"], "k": ["K.out", "I.in"], "sample": ["I.out", "P.in"]}),
                &|k, _| if k == 0 { 6.0 } else { 6.0 + 2.0 * ERROR * KP },
            ),
            // Without a sampler or a sensor the PI is calculated before the
            // initial solution, so the first cycle already has its first tick.
            (
                "clocked PI on a command",
                json!({"P": {"type": "pi", "parameters": {
                    "kp": KP, "ki": KI, "min": -100, "max": 100, "initialIntegral": 3,
                    "sampleClock": {"mode": "fixed", "frequency_Hz": RATE, "phase_deg": 0}
                }}}),
                json!({"error": ["P.in"]}),
                &|k, _| 3.0 + ERROR * (KP + KI * k.max(1) as f64 / RATE),
            ),
            (
                "clocked integrator",
                json!({"K": sampler, "P": {"type": "integrator", "parameters": {
                    "min": -100, "max": 100, "initialValue": -60
                }}}),
                json!({"error": ["K.in"], "sample": ["K.out", "P.in"]}),
                &|k, _| -60.0 + ERROR * k as f64 / RATE,
            ),
        ];
        for (name, parts, nets, expected) in cases {
            let circuit = shared_phase(parts, nets);
            let ((), boundaries) = traced(|| {
                simulate(&circuit, || false).unwrap();
            });
            let mut cycle = 0;
            for boundary in &boundaries {
                let mut blocks: Vec<_> = boundary.committed.iter().map(|c| &c.block).collect();
                blocks.dedup();
                assert_eq!(
                    blocks.len(),
                    boundary.committed.len(),
                    "{name}: {boundary:?}"
                );
                let held = boundary.captured.iter().find(|(id, _)| id == "H");
                let Some(&(_, held)) = held else {
                    assert!(boundary.latched.is_empty(), "{name}: {boundary:?}");
                    continue;
                };
                let expected = expected(cycle, boundary.time);
                assert!(
                    (held - expected).abs() <= 1e-10 * expected.abs().max(1.0),
                    "{name} {cycle}: {held} and {expected}"
                );
                let latches: Vec<_> = boundary
                    .latched
                    .iter()
                    .map(|l| (&l.pwm[..], l.phase))
                    .collect();
                let all = [("A1", held), ("PWM", held), ("Z1", held)];
                assert_eq!(latches, all[..3 - cycle % 2], "{name} {cycle}");
                cycle += 1;
            }
            // The last cycle starts at the stop time.
            assert_eq!(cycle, CYCLES + 1, "{name}");
        }
    }

    /// Evaluating both sides of every time (#532) repeats the run: the same
    /// accepted times, samples, latches and gates, and one commit of each state.
    #[test]
    fn observing_both_sides_adds_no_commit() {
        let limits =
            |max: f64| json!({"kp": 8, "ki": 1, "initialIntegral": 0, "min": -100, "max": max});
        // u = t + 2·1(t ≥ 1) drives the states. The diode turns on at 0.6 s and
        // W samples P at 5/8 s, both between the grid times.
        let circuit = document(&json!({
            "version": 33, "layout": {}, "simulation": {"timeStep_s": 0.25, "stopTime_s": 1.5},
            "parts": {
                "GND": {"type": "ground", "parameters": {}},
                "RAMP": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 1, "finalValue": 100}},
                "STEP": {"type": "step", "parameters": {"stepTime_s": 1, "before": 0, "after": 2}},
                "U": {"type": "sum", "parameters": {"inputs": "++", "iconShape": "round"}, "record": {"output": true}},
                "P": {"type": "pi", "parameters": limits(100.0), "record": {"output": true}},
                "P9": {"type": "pi", "parameters": limits(9.0), "record": {"output": true}},
                "TF": {"type": "transferFunction", "parameters": {"numerator": [4, 1], "denominator": [1, 0]}, "record": {"output": true}},
                "ERR": {"type": "sum", "parameters": {"inputs": "+-", "iconShape": "round"}},
                "LP": {"type": "pi", "parameters": limits(100.0)},
                "Y": {"type": "integrator", "parameters": {"initialValue": 0, "min": -100, "max": 100}, "record": {"output": true}},
                "Z": {"type": "sampler", "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 0.5, "phase_deg": 180}}},
                "W": {"type": "sampler", "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 0.5, "phase_deg": 112.5}}, "record": {"output": true}},
                "LEVEL": {"type": "constant", "parameters": {"value": 0.6}},
                "SHIFT": {"type": "sum", "parameters": {"inputs": "+-", "iconShape": "round"}},
                "E": {"type": "signalVoltage", "parameters": {}},
                "D": {"type": "diode", "parameters": {}, "record": {"current": true}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}}
            },
            "nets": {
                "ground": ["GND.ref", "E.n", "R.n"], "ramp": ["RAMP.out", "U.in1", "SHIFT.in1"],
                "step": ["STEP.out", "U.in2"], "u": ["U.out", "P.in", "P9.in", "TF.in", "ERR.in1"],
                "p": ["P.out", "Z.in", "W.in"], "error": ["ERR.out", "LP.in"],
                "rate": ["LP.out", "Y.in"], "back": ["Y.out", "ERR.in2"],
                "level": ["LEVEL.out", "SHIFT.in2"], "shift": ["SHIFT.out", "E.in"],
                "input": ["E.p", "D.a"], "load": ["D.k", "R.p"]
            }
        }));
        let (plain, expected) = traced(|| simulate(&circuit, || false).unwrap());
        let ((wave, boundaries), sides) =
            with_sides(true, || traced(|| simulate(&circuit, || false).unwrap()));
        assert_eq!(bits(&plain), bits(&wave));
        // Debug prints every f64 so that it reads back to the same bits.
        assert_eq!(format!("{expected:?}"), format!("{boundaries:?}"));

        let mut commits = 0;
        let mut control_time = 0.0;
        for boundary in boundaries.iter().filter(|b| b.time > 0.0) {
            let blocks: Vec<_> = boundary
                .committed
                .iter()
                .map(|c| c.block.as_str())
                .collect();
            if !boundary.control {
                assert!(blocks.is_empty(), "{boundary:?}");
                continue;
            }
            let mut sorted = blocks.clone();
            sorted.sort_unstable();
            assert_eq!(
                sorted,
                ["LP", "P", "P9", "TF", "Y"],
                "at {} s",
                boundary.time
            );
            assert!(
                boundary
                    .committed
                    .iter()
                    .all(|c| c.interval == boundary.time - control_time)
            );
            control_time = boundary.time;
            commits += 1;
        }
        // The six grid steps, and nothing for the diode or the sample at 5/8 s.
        assert_eq!(commits, 6);
        assert!(
            boundaries
                .iter()
                .any(|b| !b.control && b.switched.is_empty() && b.time < 0.75)
        );
        assert!(wave.rows().any(|row| row[0] == 0.625));
        let at = boundaries.iter().find(|b| b.time == 1.0).unwrap();
        assert!(matches!(&at.captured[..], [(id, value)] if id == "Z" && *value == 8.625));
        // P9 is cut on both sides and keeps the integral before the step.
        let cut = at.committed.iter().find(|c| c.block == "P9").unwrap();
        assert_eq!((&cut.state[..], cut.output), (&[0.375][..], 9.0));
        // Y and TF as a cut or an open state: only Y hides its update input.
        assert_eq!(sides.mismatched, 0);
        assert_eq!((sides.reproduced, sides.unverified), (4 * 6, 6));
    }
}
