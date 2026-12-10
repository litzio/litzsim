#![cfg(feature = "kernel-comparison")]
use litzsim_core::{
    circuit::Document,
    solver::{
        IntegrationMethod::{BackwardEuler, Trapezoidal},
        simulate_for_method, simulate_with_warnings,
    },
};
const SWITCH_OFF_OHMS: f64 = 10e6;
const CIRCUIT: &[u8] = include_bytes!("../../../tests/fixtures/pfc-current-control.litzsim");
fn grid_voltage(us: usize) -> f64 {
    240.0 * 2.0_f64.sqrt() * (std::f64::consts::TAU * 50.0 * us as f64 * 1e-6).sin()
}

fn span(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

#[test]
fn exact_current_control_audit() {
    let doc = Document::from_bytes(CIRCUIT).unwrap();
    for method in [BackwardEuler, Trapezoidal] {
        let (_, warnings, _, audit) = simulate_for_method(&doc, method, true, |_| false).unwrap();
        assert!(warnings.is_empty());
        let comm = audit.unwrap().commutation;
        assert_eq!(comm.natural_events, 0);
        assert!(comm.unresolved_intervals.is_empty());
    }
}

#[test]
fn current_control() {
    let mut data: serde_json::Value = serde_json::from_slice(CIRCUIT).unwrap();
    for method in [BackwardEuler, Trapezoidal] {
        data["simulation"]["integrationMethod"] = serde_json::json!(method);
        let doc = Document::from_bytes(&serde_json::to_vec(&data).unwrap()).unwrap();
        let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
        assert!(warnings.is_empty());
        let col = |name: &str| wave.channels().iter().position(|c| c.name == name).unwrap();
        let phase = [col("L1_A"), col("L2_A")];
        let slow = [col("Q3H_A"), col("Q3L_A")];
        let gates =
            ["1", "2", "3"].map(|leg| ["H", "L"].map(|side| col(&format!("Cmp{leg}{side}_out"))));
        // Both limits must obey KCL and exclude shoot-through. Keep the right limit per grid point.
        let mut rows = Vec::new();
        for row in wave.rows() {
            for [h, l] in gates {
                assert!(row[h] + row[l] <= 1.0);
            }
            let total = row[phase[0]] + row[phase[1]];
            assert!((total + row[slow[1]] - row[slow[0]]).abs() < 1e-6);
            let us = (row[0] * 1e6).round() as usize;
            assert!((us as f64 * 1e-6 - row[0]).abs() < 1e-14);
            if us == rows.len() {
                rows.push(row)
            } else {
                assert_eq!(us + 1, rows.len());
                rows[us] = row;
            }
        }
        assert_eq!(rows.len(), 21001);
        let link = col("Cdc_V");
        for (us, row) in rows.iter().enumerate() {
            let negative = (10000..20000).contains(&us);
            assert_eq!(row[gates[2][0]], f64::from(negative), "at {us} us");
            // #522 6-나: the default kernel starts the lower slow-leg
            // comparator at 0 and agrees from the first grid step on.
            if us > 0 {
                assert_eq!(row[gates[2][1]], f64::from(!negative), "at {us} us");
            }
            // #522 2: the open slow-leg switch leaks the link voltage.
            assert!(
                row[slow[usize::from(negative)]].abs() <= 2. * row[link].abs() / SWITCH_OFF_OHMS
            );
        }
        let bus = span(rows.iter().map(|r| r[link]));
        // Twice-line-frequency energy amplitude P/(2 omega) gives roughly 22.5 V ripple amplitude.
        assert!(bus.0 > 370.0 && bus.1 < 430.0);
        let errors = phase.map(|i| {
            let mut squared = 0.0;
            let mut count = 0;
            for start in (1008..20000).step_by(16) {
                let mean_error = (0..=16)
                    .map(|offset| {
                        let us = start + offset;
                        let weight = if offset == 0 || offset == 16 {
                            0.5
                        } else {
                            1.0
                        };
                        weight * (rows[us][i] - 0.1 * grid_voltage(us))
                    })
                    .sum::<f64>()
                    / 16.0;
                squared += mean_error.powi(2);
                count += 1;
            }
            (squared / f64::from(count)).sqrt()
        });
        assert!(errors.iter().all(|e| *e < 2.0));
        let mut vi = 0.0;
        let mut ii = 0.0;
        let mut vv = 0.0;
        for (us, r) in rows[..=20000].iter().enumerate() {
            let i = r[phase[0]] + r[phase[1]];
            let v = grid_voltage(us);
            let w = if us == 0 || us == 20000 { 0.5 } else { 1.0 };
            vi += w * v * i;
            ii += w * i * i;
            vv += w * v * v;
        }
        let pf = vi / (ii * vv).sqrt();
        assert!(pf > 0.99);
        // Near |vg|=Vdc/2, equal and opposite phase ripple should nearly vanish at the input.
        let ripple = [(1., 0.), (0., 1.), (1., 1.)].map(|(a, b)| {
            let (lo, hi) = span(
                rows[1856..=1872]
                    .iter()
                    .map(|r| a * r[phase[0]] + b * r[phase[1]]),
            );
            hi - lo
        });
        assert!(ripple[2] < 0.25 * ripple[0].min(ripple[1]));
        println!("{method:?} PF={pf:.6} RMSE={errors:?} bus={bus:?} ripple={ripple:?}");
        for us in [9999, 10000, 10001, 19999, 20000, 20001] {
            let r = rows[us];
            println!(
                "{us} us: link {:.4}, grid current {:.4}, upper {:.4}, lower {:.4}",
                r[link],
                r[phase[0]] + r[phase[1]],
                r[slow[0]],
                r[slow[1]]
            );
        }
    }
}
#[test]
#[ignore = "nine alternating release timing pairs"]
fn wall_time() {
    benchmark(true);
}

#[test]
#[ignore = "nine alternating release timing pairs with audit disabled"]
fn wall_time_without_audit() {
    benchmark(false);
}

fn benchmark(audit_enabled: bool) {
    use std::time::Instant;
    let doc = Document::from_bytes(CIRCUIT).unwrap();
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..9 {
        for (i, method) in [BackwardEuler, Trapezoidal].into_iter().enumerate() {
            let start = Instant::now();
            let run = simulate_for_method(&doc, method, audit_enabled, |_| false).unwrap();
            times[i].push(start.elapsed().as_secs_f64());
            drop(run);
        }
    }
    for (method, mut values) in [BackwardEuler, Trapezoidal].into_iter().zip(times) {
        values.sort_by(f64::total_cmp);
        println!("{method:?}: median {:.4} s ({values:?})", values[4]);
    }
}

#[test]
#[ignore = "repeat the grid refinement comparison in release mode"]
fn grid_refinement() {
    let mut data: serde_json::Value = serde_json::from_slice(CIRCUIT).unwrap();
    for h in [1e-6, 0.5e-6, 0.25e-6] {
        data["simulation"]["timeStep_s"] = h.into();
        let doc = Document::from_bytes(&serde_json::to_vec(&data).unwrap()).unwrap();
        for method in [BackwardEuler, Trapezoidal] {
            let (wave, _, _, audit) = simulate_for_method(&doc, method, true, |_| false).unwrap();
            let bus = wave
                .channels()
                .iter()
                .position(|c| c.name == "Cdc_V")
                .unwrap();
            let range = span(wave.rows().map(|r| r[bus]));
            let at_cycle = wave.rows().find(|r| (r[0] - 0.02).abs() < 1e-14).unwrap()[bus];
            assert_eq!(audit.unwrap().commutation.natural_events, 0);
            println!("{method:?} h={h} bus={range:?} at 20 ms={at_cycle}");
        }
    }
}

const VOLTAGE_LOOP: &[u8] = include_bytes!("../../../examples/pfc.litzsim");

fn check_voltage_response(
    wave: &litzsim_core::waves::Waveform,
    method: litzsim_core::solver::IntegrationMethod,
    h: f64,
) {
    let col = |name: &str| wave.channels().iter().position(|c| c.name == name).unwrap();
    let [link, g, i1, i2, reference] = ["Cdc_V", "G_out", "L1_A", "L2_A", "Iref_out"].map(col);
    let mut rows = Vec::new();
    for row in wave.rows() {
        let us = (row[0] * 1e6).round() as usize;
        assert!((us as f64 * 1e-6 - row[0]).abs() < 1e-14);
        if us == rows.len() {
            rows.push(row);
        } else {
            assert_eq!(us + 1, rows.len());
            rows[us] = row;
        }
    }
    // Trailing line-cycle mean; settling requires all subsequent means to stay in band.
    let step = 40000;
    let cycle = 20000;
    let end = rows.len() - 1;
    assert_eq!(end, 140_000);
    let mut integral = vec![0.0; end + 1];
    for us in 1..=end {
        integral[us] = integral[us - 1] + 0.5 * (rows[us - 1][link] + rows[us][link]);
    }
    let mean = |us: usize| (integral[us] - integral[us - cycle]) / cycle as f64;
    let last_out = (step..=end).rfind(|&us| (mean(us) - 400.).abs() > 4.);
    let settling = last_out.map_or(0, |us| us + 1 - step);
    for (label, last) in [("half", step), ("full", end)] {
        let first = last - cycle;
        let (mut vi, mut vv, mut ii) = (0., 0., 0.);
        let mut mse = [0.; 2];
        for us in first..=last {
            let w = if us == first || us == last { 0.5 } else { 1. };
            let v = grid_voltage(us);
            let i = rows[us][i1] + rows[us][i2];
            vi += w * v * i;
            vv += w * v * v;
            ii += w * i * i;
            assert!((rows[us][reference] - rows[us][g] * v).abs() < 1e-8);
        }
        for start in (first..last).step_by(16) {
            for (phase, c) in [i1, i2].into_iter().enumerate() {
                let avg = (0..=16)
                    .map(|k| {
                        let us = start + k;
                        let w = if k == 0 || k == 16 { 0.5 } else { 1. };
                        w * (rows[us][c] - rows[us][g] * grid_voltage(us))
                    })
                    .sum::<f64>()
                    / 16.;
                mse[phase] += avg * avg;
            }
        }
        let rmse = mse.map(|s| (s / (cycle / 16) as f64).sqrt());
        let pf = vi / (vv * ii).sqrt();
        let peak = rows[first..=last]
            .iter()
            .map(|r| (r[link] - 400.).abs())
            .fold(0., f64::max);
        let transient = rows[step..]
            .iter()
            .map(|r| (r[link] - 400.).abs())
            .fold(0., f64::max);
        println!(
            "{method:?} {h} {label} mean={} peak={peak} PF={pf} RMSE={rmse:?} post_peak={transient} settling_us={settling}",
            mean(last)
        );
        assert!((mean(last) - 400.).abs() <= 4. && pf >= 0.99);
    }
}

fn voltage_response(h: f64, repetitions: usize) {
    let mut data: serde_json::Value = serde_json::from_slice(VOLTAGE_LOOP).unwrap();
    data["simulation"]["timeStep_s"] = h.into();
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..repetitions {
        for (idx, method) in [BackwardEuler, Trapezoidal].into_iter().enumerate() {
            data["simulation"]["integrationMethod"] = serde_json::json!(method);
            let doc = Document::from_bytes(&serde_json::to_vec(&data).unwrap()).unwrap();
            let start = std::time::Instant::now();
            let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
            times[idx].push(start.elapsed().as_secs_f64());
            assert!(warnings.is_empty());
            check_voltage_response(&wave, method, h);
        }
    }
    for (method, mut samples) in [BackwardEuler, Trapezoidal].into_iter().zip(times) {
        samples.sort_by(f64::total_cmp);
        println!("{method:?} median={} s", samples[repetitions / 2]);
    }
}

#[test]
fn voltage_loop() {
    voltage_response(1e-6, 1);
}

#[test]
#[ignore = "three alternating pairs and half-step comparison"]
fn voltage_loop_benchmark() {
    voltage_response(1e-6, 3);
    voltage_response(0.5e-6, 1);
}
