//! Coupled-winding comparisons on the default kernel. The circuits are the
//! stage-5 fixtures saved as files.
use crate::acceptance::{assert_window, passes, roundoff};
use crate::reference::{advance, coupled::*};
use crate::stage5::{self, Fixture, run};
use litzsim_core::{
    circuit::Document,
    solver::{
        IntegrationMethod::{BackwardEuler, Trapezoidal},
        simulate_with_warnings,
    },
};
use serde_json::{Value, json};

const CHANNELS: [&str; 4] = ["I1_A", "I2_A", "V1_V", "V2_V"];
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
// #522 2-라: a halving step that does not contract still passes when its
// error is within 1e-4 of the reference, a hundredth of the 1% product limit.
const SETTLED_RELATIVE_ERROR: f64 = 1e-4;

fn source(fixture: Fixture) -> &'static str {
    match fixture {
        Fixture::Lc(m) | Fixture::LcBe(m) => {
            assert!(m == 0. || m.abs() == PAIR.mutual, "{fixture:?}");
            if m > 0. {
                include_str!("coupled_fixtures/lc-aiding.litzsim")
            } else if m < 0. {
                include_str!("coupled_fixtures/lc-opposing.litzsim")
            } else {
                include_str!("coupled_fixtures/lc-uncoupled.litzsim")
            }
        }
        Fixture::Open => include_str!("coupled_fixtures/open.litzsim"),
        Fixture::Series(sign) if sign > 0. => {
            include_str!("coupled_fixtures/series-aiding.litzsim")
        }
        Fixture::Series(_) => include_str!("coupled_fixtures/series-opposing.litzsim"),
        Fixture::Clamped => include_str!("coupled_fixtures/clamped.litzsim"),
        Fixture::ForcedOpen => include_str!("coupled_fixtures/forced-open.litzsim"),
        Fixture::Forward => include_str!("coupled_fixtures/forward.litzsim"),
        _ => unreachable!("{fixture:?}"),
    }
}

fn observe<const N: usize>(
    fixture: Fixture,
    h: f64,
    stop: f64,
    names: [&str; N],
) -> Vec<(f64, [f64; N])> {
    let mut input: Value = serde_json::from_str(source(fixture)).unwrap();
    input["simulation"]["timeStep_s"] = json!(h);
    input["simulation"]["stopTime_s"] = json!(stop);
    input["simulation"]["integrationMethod"] = if matches!(fixture, Fixture::LcBe(_)) {
        json!(BackwardEuler)
    } else {
        json!(Trapezoidal)
    };
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
    assert!(warnings.is_empty(), "{fixture:?}: {warnings:?}");
    assert_window(wave.rows().map(|r| r[0]), stop);
    let cols = names.map(|name| {
        wave.channels()
            .iter()
            .position(|c| c.name == name)
            .unwrap_or_else(|| panic!("{fixture:?}: missing {name}"))
    });
    wave.rows()
        .map(|r| {
            let values = cols.map(|j| r[j]);
            assert!(
                values.iter().all(|v| v.is_finite()),
                "{fixture:?} at {}",
                r[0]
            );
            (r[0], values)
        })
        .collect()
}

// The scheduler reserves the grid coordinate for a command tied at clock
// precision. Match the analytic edge's side before scoring its voltage jump.
fn clock_tie(t: f64, edge: f64) -> bool {
    (t - edge).abs() <= 8. * f64::EPSILON * t.max(edge)
}

fn check<const N: usize>(errors: [[f64; N]; 3], floors: [f64; N], limits: [f64; N]) {
    for j in 0..N {
        let series = errors.map(|row| row[j]);
        assert!(
            passes(series, floors[j], limits[j]),
            "metric {j}: {series:?}, floor {}, limit {}",
            floors[j],
            limits[j]
        );
    }
}

// #522 2-라: each halving step contracts or stays within its floor.
fn settles<const N: usize>(errors: [[f64; N]; 3], floors: [f64; N], limits: [f64; N]) {
    for j in 0..N {
        let series = errors.map(|row| row[j]);
        assert!(
            series
                .windows(2)
                .all(|w| w[1] <= 0.75 * w[0] || w[1] <= floors[j])
                && series[2] <= limits[j],
            "metric {j}: {series:?}, floor {}, limit {}",
            floors[j],
            limits[j]
        );
    }
}

#[test]
fn coupled_lc_modes_phase_amplitude_and_energy() {
    for be in [false, true] {
        // BE's damping over four slow periods needs a finer mesh for a 1%
        // continuous amplitude comparison: (1 + h²ω²)^(-T/(2h)).
        let h = if be { 1e-6 } else { 40e-6 };
        for mutual in [PAIR.mutual, -PAIR.mutual, 0.] {
            let pair = Windings { mutual, ..PAIR };
            let matrix = lc_matrix(mutual);
            // No mode changes: one reference and one engine interval per mesh step.
            let intervals = (LC_END / (h / 4.)).ceil() as usize;
            let errors = [h, h / 2., h / 4.].map(|step| {
                let fixture = if be {
                    Fixture::LcBe(mutual)
                } else {
                    Fixture::Lc(mutual)
                };
                let rows = observe(fixture, step, LC_END, CHANNELS);
                let mut prev_t = 0.;
                let mut truth = [0., 0., 1., 0., 1.];
                let mut prev = [0., 0., 1., 0.];
                let mut dissipation = 0.;
                let mut errors = [0_f64; 5]; // two (amplitude,phase) pairs; energy balance
                for (t, actual) in rows {
                    truth = advance(&matrix, truth, t - prev_t);
                    let [i1, i2, v1, v2] = actual;
                    for (k, sign) in [1., -1.].into_iter().enumerate() {
                        let w = (CAP * (pair.l1 + sign * mutual)).sqrt().recip();
                        let up = v1 + sign * v2;
                        let uq = (i1 + sign * i2) / (CAP * w);
                        let rp = truth[2] + sign * truth[3];
                        let rq = (truth[0] + sign * truth[1]) / (CAP * w);
                        errors[2 * k] = errors[2 * k].max((up.hypot(uq) - rp.hypot(rq)).abs());
                        let phase = (uq * rp - up * rq).atan2(up * rp + uq * rq);
                        errors[2 * k + 1] = errors[2 * k + 1].max(phase.abs());
                    }
                    if be {
                        // BE's discrete loss includes BOTH the coupled windings and capacitors.
                        dissipation += pair.energy([i1 - prev[0], i2 - prev[1]])
                            + CAP * ((v1 - prev[2]).powi(2) + (v2 - prev[3]).powi(2)) / 2.;
                    }
                    let energy = pair.energy([i1, i2]) + CAP * (v1 * v1 + v2 * v2) / 2.;
                    errors[4] = errors[4].max(((energy + dissipation) / (CAP / 2.) - 1.).abs());
                    if mutual == 0. {
                        assert_eq!([i2, v2], [0., 0.]);
                    }
                    prev_t = t;
                    prev = actual;
                }
                errors
            });
            // #522: the trapezoidal coupled pair's energy deviation falls as
            // h² and is held to the 1e-6 lossless-circuit limit.
            let energy = if be || mutual == 0. { 1e-10 } else { 1e-6 };
            check(
                errors,
                [roundoff(2 * intervals); 5],
                [0.01, 0.01, 0.01, 0.01, energy],
            );
        }
    }
}

#[test]
fn coupled_cutsets_preserve_winding_currents_and_diagnose_missing_return() {
    let stop = 100e-6;
    for fixture in [
        Fixture::Open,
        Fixture::Series(1.),
        Fixture::Series(-1.),
        Fixture::Clamped,
    ] {
        let errors = [1e-6, 0.5e-6, 0.25e-6].map(|step| {
            let rows = observe(fixture, step, stop, CHANNELS);
            let peak = [0, 1].map(|j| rows.iter().map(|r| r.1[j].abs()).fold(0., f64::max));
            let mut errors = [0_f64; 4];
            let mut saw_clamp_jump = false;
            for (idx, &(t, actual)) in rows.iter().enumerate() {
                let right = rows.get(idx + 1).is_none_or(|r| r.0 != t);
                let truth = match fixture {
                    Fixture::Series(sign) => series_at(t, sign),
                    Fixture::Open => open_at(t),
                    Fixture::Clamped => {
                        if clock_tie(t, OPEN_EDGE) && !right {
                            let after = rows[idx + 1].1;
                            // #522 5-가: the opening row moves each winding
                            // current by at most 1e-3 of its peak.
                            for j in 0..2 {
                                assert!(
                                    (after[j] - actual[j]).abs() <= 1e-3 * peak[j],
                                    "h=0 current jump {actual:?} {after:?}"
                                );
                            }
                            // The closed switch, then the clamp diode, carries i2.
                            saw_clamp_jump = actual[3].abs()
                                <= 2. * actual[1].abs() * SWITCH_ON_OHMS
                                && (after[3] - 3.).abs() <= 2. * after[1].abs() * SWITCH_ON_OHMS;
                        }
                        switched_cut_at(
                            if clock_tie(t, OPEN_EDGE) {
                                OPEN_EDGE
                            } else {
                                t
                            },
                            right,
                            true,
                        )
                        .unwrap()
                    }
                    _ => unreachable!(),
                };
                for j in 0..4 {
                    // Normalize current to 1 A and port voltage to 12 V.
                    let scale = if j < 2 { 1. } else { 12. };
                    errors[j] = errors[j].max((actual[j] - truth[j]).abs() / scale);
                }
            }
            if matches!(fixture, Fixture::Clamped) {
                assert!(
                    saw_clamp_jump,
                    "h={step}, edge rows {:?}",
                    rows.iter()
                        .filter(|r| (r.0 - OPEN_EDGE).abs() < 1e-12)
                        .collect::<Vec<_>>()
                );
            }
            errors
        });
        settles(errors, [SETTLED_RELATIVE_ERROR; 4], [0.01; 4]);
    }

    for h in [1e-6, 0.5e-6, 0.25e-6] {
        // This circuit carries current up to the commanded opening.
        let last_closed = OPEN_EDGE - h / 2.;
        let before = observe(Fixture::ForcedOpen, h, last_closed, CHANNELS);
        let expected = switched_cut_at(last_closed, false, false).unwrap();
        let (_, actual) = before.last().unwrap();
        for j in 0..2 {
            assert!((actual[j] - expected[j]).abs() < 0.01);
        }
    }
}

#[test]
fn exact_coupled_cut_diagnoses_missing_return() {
    let stop = 100e-6;
    for h in [1e-6, 0.5e-6, 0.25e-6] {
        // Establish that this circuit actually carries current up to the
        // commanded opening; an unrelated startup diagnosis must fail.
        let last_closed = OPEN_EDGE - h / 2.;
        let before = stage5::observe(Fixture::ForcedOpen, h, last_closed, CHANNELS);
        let expected = switched_cut_at(last_closed, false, false).unwrap();
        let (_, actual) = before.last().unwrap();
        for j in 0..2 {
            assert!((actual[j] - expected[j]).abs() < 0.01);
        }
        let error = run(Fixture::ForcedOpen, h, stop)
            .err()
            .expect("no return for nonzero i2");
        assert_eq!(error.code, "singularCircuit", "{error}");
        let evidence = error.to_string();
        assert!(
            evidence.contains("T1") && evidence.contains("S_cut") && evidence.contains("p2"),
            "{evidence}"
        );
    }
}

#[test]
fn forward_rectifier_extinction_reconduction_and_winding_waveforms() {
    let truth = Forward::new();
    // The diode blocks the 3 V clamp plus the reflected 6 V.
    let leakage = 2. * 9. / SWITCH_OFF_OHMS;
    let steps = [1e-6, 0.5e-6, 0.25e-6];
    let errors = steps.map(|h| {
        let rows = observe(
            Fixture::Forward,
            h,
            250e-6,
            ["I1_A", "I2_A", "V1_V", "V2_V", "D_A"],
        );
        let mut errors = [0_f64; 4]; // winding currents in A, peak in A, extinction in s
        let mut blocked = false;
        let mut events = Vec::new();
        let mut peak = 0_f64;
        let current_peak = [0, 1].map(|j| rows.iter().map(|r| r.1[j].abs()).fold(0., f64::max));
        for (idx, &(t, [i1, i2, v1, v2, diode])) in rows.iter().enumerate() {
            let right = rows.get(idx + 1).is_none_or(|r| r.0 != t);
            if !right {
                let next = rows[idx + 1].1;
                // #522 5-가: within 1e-3 of each winding current's peak.
                assert!(
                    (next[0] - i1).abs() <= 1e-3 * current_peak[0]
                        && (next[1] - i2).abs() <= 1e-3 * current_peak[1],
                    "discontinuous winding current at {t}"
                );
            }
            let command = [100e-6, 200e-6]
                .into_iter()
                .find(|&edge| clock_tie(t, edge))
                .unwrap_or(t);
            let reference = truth.at(command, right);
            errors[0] = errors[0].max((i1 - reference[0]).abs());
            errors[1] = errors[1].max((i2 - reference[1]).abs());
            assert!(
                diode >= -leakage && (diode + i2).abs() <= 1e-12,
                "diode KCL at {t}"
            );
            // At most two closed switches carry the winding current and the
            // leakage of two open switches blocking 24 V.
            let drive = 2. * 2. * SWITCH_ON_OHMS * (i1.abs() + 2. * 24. / SWITCH_OFF_OHMS);
            assert!(
                (v1 - reference[2]).abs() <= drive,
                "h={h}: {t}, right={right}, obtained {v1}, expected {}",
                reference[2]
            );
            // #522 2-나: the diode blocks when its current is leakage and
            // conducts when its voltage is the on-resistance drop.
            let diode_voltage = v2 - 3.;
            let off = diode.abs() <= 2. * diode_voltage.abs() / SWITCH_OFF_OHMS;
            assert!(
                off || diode_voltage.abs() <= 2. * diode.abs() * SWITCH_ON_OHMS,
                "h={h}: diode neither blocks nor conducts at {t}: {v2} V, {diode} A"
            );
            // A transition row settles by the next grid row.
            let grid = ((t / h) - (t / h).round()).abs() <= 1e-6;
            let settled = grid && (idx == 0 || rows[idx - 1].0 != t);
            if off && settled {
                // #522 5-가: within 1e-3 of the reflected 6 V.
                assert!((v2 + 6.).abs() <= 1e-3 * 6., "h={h}: {v2} V at {t}");
            }
            if blocked != off {
                events.push((t, off));
                blocked = off;
            }
            peak = peak.max(diode);
        }
        assert_eq!(events.len(), 2, "extinction then one restart: {events:?}");
        assert!(events[0].1 && !events[1].1);
        // #522 2-마: the restart is within one step of the ideal 200 µs edge.
        assert!((events[1].0 - 200e-6).abs() <= h, "{events:?}");
        // The 100 µs pulse edge must be recorded; its left/right peak is 0.4 A.
        assert!(rows.iter().any(|row| clock_tie(row.0, 100e-6)));
        errors[2] = (peak - 0.4).abs();
        errors[3] = (events[0].0 - truth.extinction).abs();
        errors
    });
    let floor = SETTLED_RELATIVE_ERROR;
    settles(
        errors.map(|row| [row[0], row[1], row[2]]),
        [1.4 * floor, 0.4 * floor, 0.4 * floor],
        [0.014, 0.004, 0.004],
    );
    // #522 2-마: the extinction is within one step of the ideal reference.
    for (level, h) in steps.into_iter().enumerate() {
        assert!(errors[level][3] <= h, "extinction errors {errors:?}");
    }
}
