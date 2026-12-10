//! Engine-side observation contracts for the three receiver/dead-time fixtures.
use crate::acceptance::{passes, roundoff};
use crate::reference::cllc::*;
use crate::stage5::{Fixture, observe, run};
use litzsim_core::{
    circuit::Document,
    solver::{IntegrationMethod, simulate_with_warnings},
};
use serde_json::{Value, json};

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
const TANK_CHANNELS: [&str; 10] = [
    "I1_A", "Ibat_A", "VdsAh_V", "VdsAl_V", "VdsBh_V", "VdsBl_V", "Dah_A", "Dal_A", "Dbh_A",
    "Dbl_A",
];

#[test]
fn floating_receiver_first_diagonal() {
    for sign in [1., -1.] {
        let floor = roundoff(1000 + 2 + 52); // finest intervals, rail limits, bisection
        let errors = [1e-6, 0.5e-6, 0.25e-6].map(|h| {
            // Diodes are ordered A->+, B->+, -->A, -->B.
            let rows = observe(
                Fixture::Floating(sign),
                h,
                FLOAT_STOP,
                ["Vab_V", "DAp_A", "DBp_A", "DnA_A", "DnB_A"],
            );

            let active = if sign > 0. { [0, 3] } else { [1, 2] };
            let inactive = if sign > 0. { [1, 2] } else { [0, 3] };
            let mut onset = None;

            for &(t, [v, a, b, c, d]) in &rows {
                let i = [a, b, c, d];
                assert_eq!([i[inactive[0]], i[inactive[1]]], [0.; 2]);
                assert!(i[active[0]] >= 0. && i[active[1]] >= 0.);
                assert!((i[active[0]] - i[active[1]]).abs() <= 10. * floor);
                if (v - sign * BUS).abs() <= BUS * floor {
                    // Record the FIRST point on the differential rail. A first
                    // positive diode-current sample can occur a grid step later.
                    let first = *onset.get_or_insert(t);
                    assert!(
                        t == first || (i[active[0]] > 0. && i[active[1]] > 0.),
                        "rail contact with a blocked diagonal"
                    );
                } else {
                    assert!(
                        onset.is_none() && v.abs() < BUS,
                        "invalid floating bridge voltage"
                    );
                    assert_eq!(i, [0.; 4]);
                }
            }
            let onset = onset.expect("first diagonal");
            // This smooth source has no scheduled edges before conduction.
            // An extra left/right event there would be a false commutation,
            // even if the external currents stayed zero on both sides.
            for pair in rows.windows(2) {
                if pair[1].0 > 0. && pair[1].0 < onset {
                    assert!(pair[1].0 > pair[0].0, "event before the first diagonal");
                }
            }
            let (root, _, crest) = floating(sign, FLOAT_STOP);
            let final_current = rows.last().unwrap().1[active[0] + 1];
            assert!(final_current > 0.);
            [
                (onset - root).abs(),
                (final_current / crest[active[0]] - 1.).abs(),
            ]
        });
        assert!(passes(errors.map(|x| x[0]), floor * FLOAT_STOP, 0.25e-6));
        assert!(passes(errors.map(|x| x[1]), floor, 0.01));
    }
}

fn observe_settled_cllc(h: f64) -> Vec<(f64, [f64; 10])> {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../../examples/reference/cllc.litzsim")).unwrap();
    input["simulation"]["timeStep_s"] = json!(h);
    input["simulation"]["stopTime_s"] = json!(STOP);
    input["simulation"]["integrationMethod"] = json!(IntegrationMethod::Trapezoidal);
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    crate::acceptance::assert_window(wave.rows().map(|row| row[0]), STOP);
    let columns =
        TANK_CHANNELS.map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
    wave.rows()
        .map(|row| {
            let values = columns.map(|column| row[column]);
            assert!(values.iter().all(|v| v.is_finite()), "at {}", row[0]);
            (row[0], values)
        })
        .collect()
}

#[test]
fn settled_charge_and_both_clamps_through_every_turn_on() {
    let truth = settled();
    let floor = roundoff(8000 + 4 * 8 + 4096); // finest steps, event side rows, reference grid
    let compare = |h| {
        let rows = observe_settled_cllc(h);
        // Each Vds is clamped by one body diode. The independent 18.68 A
        // peak bounds the leg current to 20 A. The bus bounds off leakage.
        let contact_limit = 2. * 20. * SWITCH_ON_OHMS;
        let leakage_limit = 2. * BUS / SWITCH_OFF_OHMS;
        let mut max_contact_drop: f64 = 0.;

        let mut zvs_error = 0_f64;
        for (k, &contact) in truth.clamp_starts.iter().enumerate() {
            let start = k as f64 * HALF;
            let gate = start + DEAD;
            let edge_eps = 8. * f64::EPSILON * STOP;
            // First of the two coincident event rows is the left limit.
            let end = rows
                .iter()
                .position(|r| (r.0 - gate).abs() <= edge_eps)
                .expect("left gate observation");
            assert!(
                rows.get(end + 1)
                    .is_some_and(|right| right.0 == rows[end].0),
                "missing right gate row; cannot identify gate minus"
            );
            let targets = if k % 2 == 0 { [1, 2] } else { [0, 3] };
            for leg in targets {
                let clamped = |row: &[f64; 10]| {
                    row[2 + leg].abs() <= contact_limit && row[6 + leg] > leakage_limit
                };
                assert!(
                    clamped(&rows[end].1),
                    "target body diode must conduct at gate minus"
                );
                max_contact_drop = max_contact_drop.max(rows[end].1[2 + leg].abs());
                let first = rows[..=end]
                    .iter()
                    .rev()
                    .take_while(|r| r.0 >= start && clamped(&r.1))
                    .last()
                    .unwrap()
                    .0;
                zvs_error = zvs_error.max((first - contact).abs());
            }
        }
        let first = rows
            .iter()
            .position(|r| (r.0 - 2. * HALF).abs() <= 8. * f64::EPSILON * STOP)
            .expect("full period start");
        let actual: Vec<_> = rows[first..]
            .iter()
            .map(|&(t, x)| (t, [x[0], x[1]]))
            .collect();
        let matched: Vec<_> = actual
            .iter()
            .map(|&(t, _)| {
                let [ip, is, _] = truth.at(t);
                (t, [ip, is.abs()])
            })
            .collect();
        eprintln!("h={h:e}: max gate-minus diode drop {max_contact_drop:e} V");
        let [peak, rms, p] = metrics(&actual);
        let [ref_peak, ref_rms, ref_p] = metrics(&matched);
        assert!(p > 0., "battery must absorb power");
        [
            (peak / ref_peak - 1.).abs(),
            (rms / ref_rms - 1.).abs(),
            (p - ref_p).abs(),
            zvs_error,
        ]
    };
    let errors = std::thread::scope(|scope| {
        [10e-9, 5e-9, 2.5e-9]
            .map(|h| scope.spawn(move || compare(h)))
            .map(|trial| trial.join().unwrap())
    });

    let p_ref = 3641.181494887;
    let limits = [0.10, 0.05, BUS * (0.03 * p_ref / BUS).max(0.2), 2.5e-9];
    for (j, scale) in [1., 1., p_ref, STOP].into_iter().enumerate() {
        let sequence = errors.map(|x| x[j]);
        assert!(
            passes(sequence, floor * scale, limits[j]),
            "metric {j}: {sequence:?}"
        );
    }
}

#[test]
fn exact_settled_cllc_storage_and_receiver_audit() {
    // Include the first gate release at 5 us in the same storage audit.
    let stop = HALF + 10e-9;
    let wave = run(Fixture::Cllc(IntegrationMethod::BackwardEuler), 10e-9, stop).unwrap();
    crate::acceptance::assert_window(wave.rows().map(|row| row[0]), stop);
    std::thread::scope(|scope| {
        let trials = [10e-9, 5e-9, 2.5e-9].map(|h| {
            scope
                .spawn(move || run(Fixture::Cllc(IntegrationMethod::Trapezoidal), h, STOP).unwrap())
        });
        for trial in trials {
            let wave = trial.join().unwrap();
            crate::acceptance::assert_window(wave.rows().map(|row| row[0]), STOP);
        }
    });
}

#[test]
fn missed_zvs_observed_before_gate_then_voltage_conflict() {
    let expected = missed_vds(MISSED_GATE);
    let floor = roundoff(40 + 1); // finest intervals and one reference exponential
    let errors = [10e-9, 5e-9, 2.5e-9].map(|h| {
        let rows = observe(
            Fixture::MissedZvs,
            h,
            MISSED_GATE,
            ["VdsUpper_V", "Dupper_A"],
        );

        for &(_, [vds, body]) in &rows {
            assert!(vds > 0.);
            assert_eq!(body, 0.);
        }
        let actual = rows.last().unwrap().1[0];
        assert!(actual >= 432.);
        let error = run(Fixture::MissedZvsTurnOn, h, MISSED_GATE + h)
            .err()
            .expect("unclamped turn-on must fail");
        assert_eq!(error.code, "singularCircuit");
        assert!(error.message.contains("Ideal voltage constraint loop"));
        assert!(error.message.contains(&format!("at {MISSED_GATE} s")));
        (actual / expected - 1.).abs()
    });
    assert!(passes(errors, floor, 0.01), "{errors:?}");
}
