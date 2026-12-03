#![cfg(feature = "kernel-comparison")]
use litzsim_core::{
    circuit::Document,
    solver::{
        IntegrationMethod::{BackwardEuler, Trapezoidal},
        simulate_for_method,
    },
};
const CIRCUIT: &[u8] = include_bytes!("../../../examples/pfc.litzsim");
fn grid_voltage(us: usize) -> f64 {
    240.0 * 2.0_f64.sqrt() * (std::f64::consts::TAU * 50.0 * us as f64 * 1e-6).sin()
}

fn span(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

#[test]
fn current_control() {
    let doc = Document::from_bytes(CIRCUIT).unwrap();
    for method in [BackwardEuler, Trapezoidal] {
        let (wave, warnings, _, audit) =
            simulate_for_method(&doc, method, true, |_| false).unwrap();
        assert!(warnings.is_empty());
        let comm = audit.unwrap().commutation;
        assert_eq!(comm.natural_events, 0);
        assert!(comm.unresolved_intervals.is_empty());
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
        for (us, row) in rows.iter().enumerate() {
            let negative = (10000..20000).contains(&us);
            assert_eq!(row[gates[2][0]], f64::from(negative), "at {us} us");
            assert_eq!(row[gates[2][1]], f64::from(!negative));
            assert!(row[slow[usize::from(negative)]].abs() < 1e-7);
        }
        let link = col("Cdc_V");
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
