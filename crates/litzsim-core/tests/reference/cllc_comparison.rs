//! Engine-side observation contracts for the three receiver/dead-time fixtures.
use crate::acceptance::{passes, roundoff};
use crate::reference::cllc::*;
use crate::stage5::{Fixture, run};
use litzsim_core::{
    circuit::Document,
    solver::{IntegrationMethod, simulate_exact, simulate_with_warnings},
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
    let floor = roundoff(1000 + 2 + 52); // finest intervals, rail limits, bisection
    let balance_limit = 10. * floor;
    for sign in [1., -1.] {
        let (root, _, crest) = floating(sign, FLOAT_STOP);
        let mut crest_errors = [0.; 3];
        for (level, h) in [1e-6, 0.5e-6, 0.25e-6].into_iter().enumerate() {
            // Diodes are ordered A->+, B->+, -->A, -->B.
            let mut input: Value = serde_json::from_slice(FLOATING_RECEIVER).unwrap();
            input["parts"]["Drive"]["parameters"]["amplitude_V"] = json!(sign * 1000.);
            let rows = observe_receiver(
                input,
                h,
                FLOAT_STOP,
                ["Vab_V", "DAp_A", "DBp_A", "DnA_A", "DnB_A"],
            );

            let active = if sign > 0. { [0, 3] } else { [1, 2] };
            let inactive = if sign > 0. { [1, 2] } else { [0, 3] };
            let leakage_limit = 2. * BUS / SWITCH_OFF_OHMS;
            // Two conducting diodes on the active diagonal and a 10 A bound
            // on the independent reference's roughly 9 A crest.
            let rail_limit = 2. * 2. * 10. * SWITCH_ON_OHMS;
            let mut onset = None;
            let mut max_leakage: f64 = 0.;
            let mut max_diagonal_difference: f64 = 0.;
            let mut max_rail_drop: f64 = 0.;

            for &(t, [v, a, b, c, d]) in &rows {
                let i = [a, b, c, d];
                for j in inactive {
                    assert!(i[j].abs() <= leakage_limit);
                    max_leakage = max_leakage.max(i[j].abs());
                }
                assert!(active.iter().all(|&j| i[j] >= -leakage_limit));
                max_diagonal_difference =
                    max_diagonal_difference.max((i[active[0]] - i[active[1]]).abs());
                if (v - sign * BUS).abs() <= rail_limit {
                    max_rail_drop = max_rail_drop.max((v - sign * BUS).abs());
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
                    for current in i {
                        assert!(current.abs() <= leakage_limit);
                        max_leakage = max_leakage.max(current.abs());
                    }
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
            let final_current = rows.last().unwrap().1[active[0] + 1];
            assert!(final_current > 0.);
            let time_error = (onset - root).abs();
            let crest_error = (final_current / crest[active[0]] - 1.).abs();
            eprintln!(
                "floating sign={sign} h={h:e}: onset error {time_error:e} s, relative crest error {crest_error:e}, leakage {max_leakage:e} A, rail drop {max_rail_drop:e} V, diagonal difference {max_diagonal_difference:e} A"
            );
            assert!(time_error <= 2. * h * 1e-3);
            assert!(max_diagonal_difference <= balance_limit);
            crest_errors[level] = crest_error;
        }
        assert!(passes(crest_errors, floor, 0.01), "{crest_errors:?}");
    }
}

// These documents are the same fixture inputs produced by stage5's
// Floating(1.) and MissedZvs builders for the exact kernel.
const FLOATING_RECEIVER: &[u8] = include_bytes!("receiver_fixtures/floating-receiver.litzsim");
const MISSED_ZVS: &[u8] = include_bytes!("receiver_fixtures/missed-zvs.litzsim");

#[test]
fn exact_receiver_fixtures_match_stage5_builders() {
    // The fixture files keep the builders' simulation sections, so the exact
    // kernel must give the same waveform bit for bit.
    for (fixture, bytes, sign) in [
        (Fixture::Floating(1.), FLOATING_RECEIVER, 1.),
        (Fixture::Floating(-1.), FLOATING_RECEIVER, -1.),
        (Fixture::MissedZvs, MISSED_ZVS, 1.),
    ] {
        let mut input: Value = serde_json::from_slice(bytes).unwrap();
        if sign < 0. {
            input["parts"]["Drive"]["parameters"]["amplitude_V"] = json!(-1000.);
        }
        let h = input["simulation"]["timeStep_s"].as_f64().unwrap();
        let stop = input["simulation"]["stopTime_s"].as_f64().unwrap();
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let (file, warnings, _, _) = simulate_exact(&doc, false, |_| false).unwrap();
        assert!(warnings.is_empty(), "{fixture:?}: {warnings:?}");
        let built = run(fixture, h, stop).unwrap();
        let names = |w: &litzsim_core::waves::Waveform| {
            w.channels()
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&file), names(&built), "{fixture:?}");
        assert!(
            file.rows().eq(built.rows()),
            "{fixture:?}: fixture file and builder differ"
        );
    }
}

fn observe_receiver<const N: usize>(
    mut input: Value,
    h: f64,
    stop: f64,
    channels: [&str; N],
) -> Vec<(f64, [f64; N])> {
    input["simulation"]["timeStep_s"] = json!(h);
    input["simulation"]["stopTime_s"] = json!(stop);
    input["simulation"]["integrationMethod"] = json!(IntegrationMethod::Trapezoidal);
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    crate::acceptance::assert_window(wave.rows().map(|row| row[0]), stop);
    let columns = channels.map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
    wave.rows()
        .map(|row| {
            let values = columns.map(|c| row[c]);
            assert!(values.iter().all(|v| v.is_finite()), "at {}", row[0]);
            (row[0], values)
        })
        .collect()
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
fn missed_zvs_observed_before_gate() {
    let expected = missed_vds(MISSED_GATE);
    let input: Value = serde_json::from_slice(MISSED_ZVS).unwrap();
    let errors = [10e-9, 5e-9, 2.5e-9].map(|h| {
        let rows = observe_receiver(input.clone(), h, MISSED_GATE, ["VdsUpper_V", "Dupper_A"]);
        let mut max_leakage: f64 = 0.;
        for &(_, [vds, body]) in &rows {
            assert!(vds > 0.);
            assert!(body.abs() <= 2. * vds / SWITCH_OFF_OHMS);
            max_leakage = max_leakage.max(body.abs());
        }
        let actual = rows.last().unwrap().1[0];
        assert!(actual >= 432.);
        let error = (actual / expected - 1.).abs();
        eprintln!(
            "h={h:e}: Vds before gate {actual:e} V, relative error {error:e}, leakage {max_leakage:e} A"
        );
        error
    });
    // #522 2-라: each halving step contracts or stays within 1e-4.
    assert!(
        errors
            .windows(2)
            .all(|w| w[1] <= 0.75 * w[0] || w[1] <= 1e-4)
            && errors[2] <= 0.01,
        "{errors:?}"
    );
}

#[test]
fn exact_missed_zvs_turn_on_reports_voltage_conflict() {
    for h in [10e-9, 5e-9, 2.5e-9] {
        let error = run(Fixture::MissedZvsTurnOn, h, MISSED_GATE + h)
            .err()
            .expect("unclamped turn-on must fail");
        assert_eq!(error.code, "singularCircuit");
        assert!(error.message.contains("Ideal voltage constraint loop"));
        assert!(error.message.contains(&format!("at {MISSED_GATE} s")));
    }
}
