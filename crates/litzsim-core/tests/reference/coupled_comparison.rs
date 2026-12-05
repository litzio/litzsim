//! Comparisons to enable once the stage-5 circuit adapter is available.
use crate::acceptance::{passes, roundoff};
use crate::reference::{advance, coupled::*};
use crate::stage5::{Fixture, observe, run};

const CHANNELS: [&str; 4] = ["I1_A", "I2_A", "V1_V", "V2_V"];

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
            check(
                errors,
                [roundoff(2 * intervals); 5],
                [0.01, 0.01, 0.01, 0.01, 1e-10],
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
        let intervals = if matches!(fixture, Fixture::Clamped) {
            2
        } else {
            1
        };
        let budget = (stop / 0.25e-6_f64).ceil() as usize + intervals;
        let errors = [1e-6, 0.5e-6, 0.25e-6].map(|step| {
            let rows = observe(fixture, step, stop, CHANNELS);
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
                            assert_eq!(&actual[..2], &after[..2], "h=0 current jump");
                            saw_clamp_jump = actual[3] == 0. && after[3] == 3.;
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
        check(errors, [roundoff(budget); 4], [0.01; 4]);
    }

    for h in [1e-6, 0.5e-6, 0.25e-6] {
        // Establish that this circuit actually carries current up to the
        // commanded opening; an unrelated startup diagnosis must fail.
        let last_closed = OPEN_EDGE - h / 2.;
        let before = observe(Fixture::ForcedOpen, h, last_closed, CHANNELS);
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
    let budget = (250e-6 / 0.25e-6_f64).ceil() as usize + 4;
    let errors = [1e-6, 0.5e-6, 0.25e-6].map(|h| {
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
        for (idx, &(t, [i1, i2, v1, v2, diode])) in rows.iter().enumerate() {
            let right = rows.get(idx + 1).is_none_or(|r| r.0 != t);
            if !right {
                let next = rows[idx + 1].1;
                assert!(
                    (next[0] - i1).abs() <= 2e-13 && (next[1] - i2).abs() <= 2e-13,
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
                diode >= 0. && (diode + i2).abs() <= 1e-12,
                "diode KCL at {t}"
            );
            assert!(
                (v1 - reference[2]).abs() <= 1e-12,
                "h={h}: {t}, right={right}, obtained {v1}, expected {}",
                reference[2]
            );
            let off = v2 < 0.;
            if off {
                assert_eq!(diode, 0.);
                assert!((v2 + 6.).abs() <= 1e-12);
            } else {
                assert!((v2 - 3.).abs() <= 1e-12);
            }
            if blocked != off {
                events.push((t, off));
                blocked = off;
            }
            peak = peak.max(diode);
        }
        assert_eq!(events.len(), 2, "extinction then one restart: {events:?}");
        assert!(events[0].1 && !events[1].1);
        assert!((events[1].0 - 200e-6).abs() <= 1e-15);
        // The 100 µs pulse edge must be recorded; its left/right peak is 0.4 A.
        assert!(rows.iter().any(|row| clock_tie(row.0, 100e-6)));
        errors[2] = (peak - 0.4).abs();
        errors[3] = (events[0].0 - truth.extinction).abs();
        errors
    });
    let g = roundoff(budget);
    check(
        errors,
        [1.4 * g, 0.4 * g, 0.4 * g, truth.extinction * g],
        [0.014, 0.004, 0.004, 0.25e-6],
    );
}
