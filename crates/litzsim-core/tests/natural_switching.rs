//! Natural commutation protections carried over from the exact kernel's unit
//! tests (#522). Each test runs the unit test's circuit as a document on the
//! default kernel and checks the conducting branches and switching times in the
//! waveform.
use litzsim_core::{circuit::Document, solver::simulate_with_warnings, waves::Waveform};
use serde_json::{Value, json};
use std::f64::consts::TAU;

const BRIDGE_PERIOD: f64 = 1e-3;
const BUCK_PERIOD: f64 = 100e-6;
mod commutation_circuits;
use commutation_circuits::{clamp_buck, diode_bridge, offset_rectifier};

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
/// The default kernel narrows a natural switching time to this fraction of
/// the step (`ROOT_STEP_FRACTION` in the finite-switch kernel).
const ROOT_STEP_FRACTION: f64 = 1e-3;

fn run(input: &Value) -> Waveform {
    checked_run(input, None)
}

fn checked_run(input: &Value, coarse_source: Option<&str>) -> Waveform {
    let document = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
    let (wave, warnings) = simulate_with_warnings(&document, |_| false).unwrap();
    if let Some(id) = coarse_source {
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].code, "coarseTimeStep");
        assert_eq!(
            warnings[0].basis,
            Some(litzsim_core::solver::StepBasis::Source)
        );
        assert_eq!(warnings[0].part_ids, [id]);
    } else {
        assert!(warnings.is_empty(), "{warnings:?}");
    }
    assert_eq!(wave.rows().next_back().unwrap()[0], document.stop_time_s());
    wave
}

fn with_step(mut input: Value, step: f64) -> Value {
    input["simulation"]["timeStep_s"] = json!(step);
    input
}

mod wave;
use wave::column;

/// Rule 2-나: conducting when `|V| <= 2 |I| Ron`, blocking when
/// `|I| <= 2 |V| / Roff`. A row that satisfies both or neither is undecided.
fn junction(voltage: f64, current: f64) -> Option<bool> {
    let on = voltage.abs() <= 2. * current.abs() * SWITCH_ON_OHMS;
    let off = current.abs() <= 2. * voltage.abs() / SWITCH_OFF_OHMS;
    (on != off).then_some(on)
}

/// Decided junction state of every row: (time, conducting).
fn states(wave: &Waveform, diode: &str) -> Vec<(f64, bool)> {
    let v = column(wave, &format!("{diode}_V"));
    let i = column(wave, &format!("{diode}_A"));
    wave.rows()
        .filter_map(|row| junction(row[v], row[i]).map(|on| (row[0], on)))
        .collect()
}

/// The initial decided state and each change as (first row time, new state).
fn transitions(wave: &Waveform, diode: &str) -> (bool, Vec<(f64, bool)>) {
    let rows = states(wave, diode);
    let initial = rows.first().expect("a decided row").1;
    let changes = rows
        .windows(2)
        .filter(|pair| pair[0].1 != pair[1].1)
        .map(|pair| pair[1])
        .collect();
    (initial, changes)
}

fn assert_switching(
    wave: &Waveform,
    diode: &str,
    initial: bool,
    expected: &[(f64, bool)],
    limit: f64,
) -> f64 {
    let (first, changes) = transitions(wave, diode);
    assert_eq!(first, initial, "{diode}: initial state");
    assert_eq!(
        changes.iter().map(|c| c.1).collect::<Vec<_>>(),
        expected.iter().map(|c| c.1).collect::<Vec<_>>(),
        "{diode}: {changes:?}"
    );
    let mut worst: f64 = 0.;
    for (&(at, _), &(time, _)) in changes.iter().zip(expected) {
        assert!(
            (at - time).abs() <= limit,
            "{diode}: {at:e} s vs {time:e} s"
        );
        worst = worst.max((at - time).abs());
    }
    worst
}

#[test]
fn bridge_diagonals_alternate_once_per_half_period() {
    // From `bridge_rotates_once_per_half_period_including_terminal_zero`.
    // Every port value of the resistive bridge is proportional to the source,
    // so the finite-resistance roots are the source zeros (rule 2-가).
    let input = diode_bridge();
    let step = 7e-6;
    let limit = 2. * step * ROOT_STEP_FRACTION;
    let wave = run(&input);
    // Every junction blocks at the zero source of t = 0. The rising
    // diagonal turns on at its first root, then the diagonals alternate.
    let rising = [(0., true), (0.5e-3, false), (1e-3, true), (1.5e-3, false)];
    let falling = [(0.5e-3, true), (1e-3, false), (1.5e-3, true)];
    let mut worst: f64 = 0.;
    for (diode, expected) in [
        ("D1", &rising[..]),
        ("D2", &falling),
        ("D3", &rising),
        ("D4", &falling),
    ] {
        worst = worst.max(assert_switching(&wave, diode, false, expected, limit));
    }
    // After the start, one diagonal conducts on every row whose four
    // junctions are decided.
    let ports = ["D1", "D2", "D3", "D4"].map(|id| {
        (
            column(&wave, &format!("{id}_V")),
            column(&wave, &format!("{id}_A")),
        )
    });
    for row in wave.rows().filter(|r| r[0] > limit) {
        let decided = ports.map(|(v, i)| junction(row[v], row[i]));
        if let [Some(d1), Some(d2), Some(d3), Some(d4)] = decided {
            assert!(
                d1 == d3 && d2 == d4 && d1 != d2,
                "diagonal at {:e} s",
                row[0]
            );
        }
    }
    // The stop is the fourth source zero. No row follows it, so only the
    // vanishing currents there are observable.
    let last = wave.rows().next_back().unwrap();
    let leakage = 2. * 1. / SWITCH_OFF_OHMS;
    for diode in ["D1", "D2", "D3", "D4"] {
        assert!(last[column(&wave, &format!("{diode}_A"))].abs() <= leakage);
    }
    eprintln!("bridge: worst switching time error {worst:e} s, limit {limit:e} s");
}

#[test]
fn clamped_buck_extinguishes_only_from_zero_initial_current() {
    // From `clamped_buck_ccm_and_dcm_freewheel_exits`. The output is a 3 V
    // source, so the freewheel current falls as i(t) = i0 - 3 t / L.
    let step = 0.37e-6;
    let inductance = 1e-3;
    let (input_v, output_v) = (5., 3.);
    // Ideal-switch analytical root (rule 2-마).
    let time_limit = step;
    // Idle current: the current left by the root bracket plus the leakage of
    // the two blocked devices that together see at most the input voltage.
    let idle_limit =
        2. * (output_v / inductance * step * ROOT_STEP_FRACTION + input_v / SWITCH_OFF_OHMS);
    let half = BUCK_PERIOD / 2.;
    for initial in [0., 0.2] {
        let wave = run(&clamp_buck(initial));
        let (first, changes) = transitions(&wave, "D1");
        assert!(!first, "D1 blocks while Q1 conducts");
        let extinctions: Vec<_> = changes
            .iter()
            .filter(|&&(at, on)| !on && (at / half - (at / half).round()).abs() * half > step)
            .map(|c| c.0)
            .collect();
        let inductor = column(&wave, "L1_A");
        let (mut worst, mut idle): (f64, f64) = (0., 0.);
        if initial == 0. {
            // On for half a period at (5 - 3) V, then 0.1 A falls at 3 V / L.
            let expected: Vec<_> = (0..2)
                .map(|k| f64::from(k) * BUCK_PERIOD + half + 0.1 * inductance / output_v)
                .collect();
            assert_eq!(extinctions.len(), 2, "{changes:?}");
            for (&at, &time) in extinctions.iter().zip(&expected) {
                assert!((at - time).abs() <= time_limit, "{at:e} vs {time:e}");
                worst = worst.max((at - time).abs());
                // D1 stays blocked and the inductor idles until Q1 turns on.
                let next = ((time / BUCK_PERIOD).floor() + 1.) * BUCK_PERIOD;
                for row in wave.rows().filter(|r| r[0] > at && r[0] < next) {
                    assert!(
                        row[inductor].abs() <= idle_limit,
                        "{:e} A at {:e} s",
                        row[inductor],
                        row[0]
                    );
                    idle = idle.max(row[inductor].abs());
                }
                assert!(
                    states(&wave, "D1")
                        .iter()
                        .filter(|r| r.0 > at && r.0 < next)
                        .all(|r| !r.1)
                );
            }
        } else {
            assert!(extinctions.is_empty(), "{changes:?}");
            // D1 carries the positive inductor current through each freewheel.
            for k in 0..2 {
                let start = f64::from(k) * BUCK_PERIOD + half;
                let end = start + half;
                let rows = states(&wave, "D1");
                let inside: Vec<_> = rows.iter().filter(|r| r.0 > start && r.0 < end).collect();
                assert!(!inside.is_empty() && inside.iter().all(|r| r.1));
            }
            assert!(wave.rows().skip(1).all(|r| r[inductor] > 0.));
        }
        eprintln!(
            "clamp buck i0={initial}: extinctions {extinctions:?}, worst error {worst:e} s, limit {time_limit:e} s, idle current {idle:e} A, limit {idle_limit:e} A"
        );
    }
}

#[test]
fn offset_sine_switches_only_across_the_threshold() {
    // From `offset_sine_exits_in_both_directions_but_contact_and_zero_do_not`.
    // The unit test searched one source period at once. A step that long
    // holds both crossings (rule 4-가), so the document uses 1/100 period.
    let step = BRIDGE_PERIOD / 100.;
    // The diode current is (offset + sine) / (R + Ron) while it conducts and
    // zero exactly when offset + sine is zero (rule 2-가).
    let limit = 2. * step * ROOT_STEP_FRACTION;
    let crossing = with_step(offset_rectifier(0.5), step);
    let worst = assert_switching(
        &run(&crossing),
        "D",
        true,
        &[(7. / 12000., false), (11. / 12000., true)],
        limit,
    );
    // Touching zero at 3/4 period does not switch.
    let contact = run(&with_step(offset_rectifier(1.), step));
    let (initial, changes) = transitions(&contact, "D");
    assert!(initial && changes.is_empty(), "{changes:?}");
    // An identically zero source leaves every port at zero.
    let mut zero = with_step(offset_rectifier(0.), step);
    zero["parts"]["S"] = json!({"type":"dc","parameters":{"voltage_V":0}});
    let zero = run(&zero);
    let (v, i) = (column(&zero, "D_V"), column(&zero, "D_A"));
    assert!(zero.rows().all(|row| row[v] == 0. && row[i] == 0.));
    eprintln!("offset sine: worst switching time error {worst:e} s, limit {limit:e} s");
}

#[test]
fn reversed_offset_sine_turns_off_at_its_first_root() {
    // From `review_single_sine_encloses_physical_root`: the input is
    // bias - sine, so the conducting diode turns off at asin(bias) / omega.
    let bias = 0.6382100965432198;
    let step = BRIDGE_PERIOD / 100.;
    let limit = 2. * step * ROOT_STEP_FRACTION;
    let mut input = with_step(offset_rectifier(bias), step);
    input["nets"]["offset"] = json!(["V.p", "S.p"]);
    input["nets"]["input"] = json!(["S.n", "D.a"]);
    let root = bias.asin() / (TAU * 1000.);
    let worst = assert_switching(
        &run(&input),
        "D",
        true,
        &[(root, false), (BRIDGE_PERIOD / 2. - root, true)],
        limit,
    );
    eprintln!(
        "reversed offset sine: first root {root:e} s, worst error {worst:e} s, limit {limit:e} s"
    );
}

#[test]
fn offset_sine_switches_every_period_at_large_times() {
    // From `single_sine_event_at_large_times`. The run reaches the unit
    // test's window after `cycle` periods at 1/10 period per step, the
    // coarsest step outside rule 4-가.
    let step = BRIDGE_PERIOD / 10.;
    let limit = 2. * step * ROOT_STEP_FRACTION;
    for cycle in [10000_u32, 100000] {
        let mut input = with_step(offset_rectifier(0.5), step);
        input["simulation"]["stopTime_s"] = json!((f64::from(cycle) + 0.70) / 1000.);
        let started = std::time::Instant::now();
        let wave = checked_run(&input, Some("S"));
        let elapsed = started.elapsed();
        let expected: Vec<_> = (0..=cycle)
            .flat_map(|k| {
                let k = f64::from(k);
                [
                    ((12. * k + 7.) / 12000., false),
                    ((12. * k + 11.) / 12000., true),
                ]
            })
            .take(2 * cycle as usize + 1)
            .collect();
        let worst = assert_switching(&wave, "D", true, &expected, limit);
        eprintln!(
            "cycle {cycle}: {} switchings, worst error {worst:e} s, limit {limit:e} s, {elapsed:?}",
            expected.len()
        );
    }
}

#[test]
fn rotated_harmonic_rectifier_turns_off_at_the_first_crossing() {
    // From `rotated_harmonic_exit_encloses_first_crossing`:
    // 100 cos(wt) - 100 sin(2wt) first vanishes at sin(wt) = 1/2, t = 1/600 s.
    let input = json!({
        "version":19,"layout":{},
        "simulation":{"timeStep_s":1e-4,"stopTime_s":0.002},
        "parts":{
            "F":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":50,"phase_deg":90}},
            "H":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":100}},
            "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "G":{"type":"ground","parameters":{}}
        },
        "nets":{"hi":["F.p","D.a"],"load":["D.k","R.p"],"ref":["G.ref","F.n","H.n"],"return":["H.p","R.n"]}
    });
    // The unit test's 2 ms window is 1/5 of the harmonic period (rule 4-가);
    // the document steps at 1/100 of it.
    let limit = 2. * 1e-4 * ROOT_STEP_FRACTION;
    let worst = assert_switching(&run(&input), "D", true, &[(1. / 600., false)], limit);
    eprintln!("rotated harmonic: worst error {worst:e} s, limit {limit:e} s");
}

#[derive(Clone, Copy, Debug)]
enum Clamp {
    Direct,
    ReturnResistor,
    ReturnMeter,
    ParallelReturn,
}

#[test]
fn clamp_reversal_turns_over_at_the_zero_for_every_return_path() {
    // From `clamp_reversal_single_sine`, `clamp_reversal_resistive_return`,
    // `clamp_reversal_series_current_meter` and
    // `clamp_reversal_parallel_return_diodes`. The unit tests stepped a
    // quarter period (rule 4-가); the document uses 1/100 period.
    let step = BRIDGE_PERIOD / 100.;
    let limit = 2. * step * ROOT_STEP_FRACTION;
    let load = 10.;
    for kind in [
        Clamp::Direct,
        Clamp::ReturnResistor,
        Clamp::ReturnMeter,
        Clamp::ParallelReturn,
    ] {
        let mut input = offset_rectifier(0.);
        input["simulation"] = json!({"timeStep_s":step,"stopTime_s":0.00075});
        input["parts"]["E"] = input["parts"]["D"].clone();
        input["nets"] = json!({"gnd":["G.ref","V.n","D.k","E.a"],"offset":["V.p","S.n"],
            "supply":["S.p","R.p"],"load":["R.n","D.a","E.k"]});
        match kind {
            Clamp::ReturnResistor | Clamp::ReturnMeter => {
                input["parts"]["P"] = if matches!(kind, Clamp::ReturnMeter) {
                    json!({"type":"ammeter","parameters":{}})
                } else {
                    input["parts"]["R"].clone()
                };
                input["nets"]["gnd"] = json!(["G.ref", "V.n", "D.k", "P.p"]);
                input["nets"]["return"] = json!(["P.n", "E.a"]);
            }
            Clamp::ParallelReturn => {
                input["parts"]["F"] = input["parts"]["E"].clone();
                input["nets"]["gnd"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("F.a"));
                input["nets"]["load"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("F.k"));
            }
            Clamp::Direct => {}
        }
        // Current of each incoming diode at the -1 V crest (0.75 ms).
        let crest = match kind {
            Clamp::Direct | Clamp::ReturnMeter => 0.1,
            Clamp::ReturnResistor | Clamp::ParallelReturn => 0.05,
        };
        let current_limit = 2. * (crest * SWITCH_ON_OHMS / load + 1. / SWITCH_OFF_OHMS);
        for swap in [false, true] {
            let (outgoing, incoming) = if swap { ("E", "D") } else { ("D", "E") };
            let mut input = input.clone();
            if swap {
                for pins in input["nets"].as_object_mut().unwrap().values_mut() {
                    for pin in pins.as_array_mut().unwrap() {
                        let (part, terminal) = pin.as_str().unwrap().split_once('.').unwrap();
                        if part == "D" || part == "E" {
                            let part = if part == "D" { outgoing } else { incoming };
                            *pin = json!(format!("{part}.{terminal}"));
                        }
                    }
                }
            }
            let wave = run(&input);
            let mut incoming_diodes = vec![incoming];
            if matches!(kind, Clamp::ParallelReturn) {
                incoming_diodes.push("F");
            }
            // Both junctions block at the zero source of t = 0; the outgoing
            // one turns on at its first root.
            let mut worst = assert_switching(
                &wave,
                outgoing,
                false,
                &[(0., true), (0.5e-3, false)],
                limit,
            );
            for &diode in &incoming_diodes {
                worst = worst.max(assert_switching(
                    &wave,
                    diode,
                    false,
                    &[(0.5e-3, true)],
                    limit,
                ));
            }
            let last = wave.rows().next_back().unwrap();
            let current = |id: &str| last[column(&wave, &format!("{id}_A"))];
            assert!(current(outgoing).abs() <= current_limit);
            for &diode in &incoming_diodes {
                assert!(
                    (current(diode) - crest).abs() <= current_limit,
                    "{kind:?} {diode}"
                );
            }
            if matches!(kind, Clamp::ReturnMeter) {
                assert!((current("P") - crest).abs() <= current_limit);
            }
            eprintln!(
                "{kind:?} swap={swap}: worst switching error {worst:e} s, limit {limit:e} s, crest error {:e} A, limit {current_limit:e} A",
                incoming_diodes
                    .iter()
                    .map(|d| (current(d) - crest).abs())
                    .fold(0., f64::max)
            );
        }
    }
}

#[test]
fn zero_start_bridge_conducts_on_the_rising_diagonal() {
    // From `zero_crossing_bridge_requires_second_order_forward_current`. The
    // sine starts at zero and the boost switch shorts the inductor, so the
    // first value and slope of every diode current are zero at t = 0.
    let diode = || json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
    let input = json!({
        "version":19,"layout":{},
        "simulation":{"timeStep_s":1e-5,"stopTime_s":4e-3},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":60}},
            "DA":diode(),"DB":diode(),"DC":diode(),"DD":diode(),
            "L":{"type":"inductor","parameters":{"inductance_H":250e-6,"initialCurrent_A":0},
                "record":{"current":true}},
            "Q":{"type":"timedSwitch","parameters":{"initiallyClosed":1,"switchTime_s":1}},
            "D":{"type":"diode","parameters":{}},
            "C":{"type":"capacitor","parameters":{"capacitance_F":470e-6,"initialVoltage_V":0}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":8}}
        },
        "nets":{
            "acp":["V.p","DA.a","DC.k"],
            "acm":["V.n","DB.a","DD.k"],
            "rect":["DA.k","DB.k","L.p"],
            "sw":["L.n","Q.p","D.a"],
            "out":["D.k","C.p","R.p"],
            "g":["G.ref","DC.a","DD.a","Q.n","C.n","R.n"]
        }
    });
    let wave = run(&input);
    // A junction that starts blocked at the zero source may turn on at its
    // first root (rule 2-가). DB and DC never conduct in the first quarter.
    let limit = 2. * 1e-5 * ROOT_STEP_FRACTION;
    for id in ["DA", "DD"] {
        let (initial, _) = transitions(&wave, id);
        let expected = if initial { vec![] } else { vec![(0., true)] };
        assert_switching(&wave, id, initial, &expected, limit);
    }
    for id in ["DB", "DC"] {
        assert_switching(&wave, id, false, &[], limit);
    }
    // DA and DD carry the inductor current. The blocked DB and DC leak at
    // most 100 V / Roff each.
    let leakage = 2. * 2. * 100. / SWITCH_OFF_OHMS;
    let inductor = column(&wave, "L_A");
    let mut worst: f64 = 0.;
    for row in wave.rows().filter(|r| r[0] > limit) {
        let i_l = row[inductor];
        assert!(i_l > 0.);
        for id in ["DA", "DD"] {
            let error = (row[column(&wave, &format!("{id}_A"))] - i_l).abs();
            assert!(error <= leakage, "{id} at {:e} s", row[0]);
            worst = worst.max(error);
        }
    }
    eprintln!(
        "zero-start bridge: worst diagonal/inductor difference {worst:e} A, limit {leakage:e} A"
    );
}

#[test]
fn cancelling_feeds_open_on_the_rising_diode() {
    // From `cancelling_feeds_choose_the_rising_diode_at_the_opening_edge`.
    // At the 1.1 µs opening every feed cancels; only the sine still rises,
    // driving current into D1. Before the edge the -12 V bias holds D2 on.
    let mut input: Value =
        serde_json::from_str(include_str!("cutsets/cancelling-feeds.litzsim")).unwrap();
    for id in ["D1", "D2"] {
        input["parts"][id]["record"] = json!({"current":true,"voltage":true});
    }
    let wave = checked_run(&input, Some("VS"));
    let edge = 1.1e-6;
    // The finite-resistance take-over follows the edge (rule 2-가).
    let limit = 2. * 1e-6 * ROOT_STEP_FRACTION;
    let worst = assert_switching(&wave, "D1", false, &[(edge, true)], limit).max(assert_switching(
        &wave,
        "D2",
        true,
        &[(edge, false)],
        limit,
    ));
    eprintln!("cancelling feeds: worst take-over delay {worst:e} s, limit {limit:e} s");
}

#[test]
fn parallel_diodes_split_a_positive_current_equally() {
    // From `positive_current_split_does_not_depend_on_initial_diode_labels`.
    // A document has no initial diode labels; both name orders are run.
    let resistance = 1.;
    // One conducting diode drops 0.5 A x Ron; that voltage across R lowers
    // the total current, half of it in each diode.
    let limit = 2. * (0.5 * SWITCH_ON_OHMS) / (2. * resistance);
    let mut runs = Vec::new();
    for names in [["D1", "D2"], ["D2", "D1"]] {
        let diode = json!({"type":"diode","parameters":{},"record":{"current":true}});
        let mut input = json!({
            "version":19,"layout":{},
            "simulation":{"timeStep_s":1e-7,"stopTime_s":1e-7},
            "parts":{
                "G":{"type":"ground","parameters":{}},
                "V":{"type":"dc","parameters":{"voltage_V":1}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":resistance}}
            },
            "nets":{"in":["V.p","R.p"],"x":["R.n",format!("{}.a", names[0]),format!("{}.a", names[1])],
                "g":["G.ref","V.n",format!("{}.k", names[0]),format!("{}.k", names[1])]}
        });
        for name in names {
            input["parts"][name] = diode.clone();
        }
        let wave = run(&input);
        let currents: Vec<[f64; 2]> = wave
            .rows()
            .map(|row| ["D1", "D2"].map(|id| row[column(&wave, &format!("{id}_A"))]))
            .collect();
        for pair in &currents {
            for current in pair {
                assert!((current - 0.5).abs() <= limit, "{names:?}: {current} A");
            }
        }
        runs.push(currents);
    }
    assert_eq!(runs[0], runs[1]);
    let worst = runs[0]
        .iter()
        .flatten()
        .map(|i| (i - 0.5).abs())
        .fold(0., f64::max);
    eprintln!("parallel split: worst error {worst:e} A, limit {limit:e} A");
}
