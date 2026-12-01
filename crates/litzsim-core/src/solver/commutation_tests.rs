use super::super::{Control, Document, assemble, signal_probes};
use super::*;
use serde_json::{Value, json};

const BUCK_PERIOD: f64 = 100e-6;
const BRIDGE_PERIOD: f64 = 1e-3;
#[path = "../../tests/commutation_circuits/mod.rs"]
mod commutation_circuits;
use commutation_circuits::{clamp_buck, diode_bridge, offset_rectifier};

fn circuit(input: Value, run: impl FnOnce(&mut [Device<'_>], usize)) {
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let connections = doc.circuit().connections();
    let probes = signal_probes(&doc, &connections);
    let control = Control::compile(&doc, &connections, &probes).unwrap();
    let (mut devices, n, _) = assemble(&doc, &connections, &probes, control.as_ref()).unwrap();
    run(&mut devices, n);
}

fn check(root: &Root, expected: f64, devices: &[Device<'_>], start: f64) {
    let time = root.display(expected + 1.0);
    let width = (root.hi - root.lo) / (root.hi.next_up() - root.hi);
    assert!(width <= 4.0 && root.lo <= root.hi);
    assert!((time - expected).abs() <= 1e-12);
    // Independently reconstruct every physical port equation and each KCL.
    let x = &root.left;
    let mut kcl = vec![0.0; x.len()];
    let mut kvl: f64 = 0.0;
    let mut current_residual: f64 = 0.0;
    for (j, d) in devices.iter().enumerate() {
        let v = float(&voltage(d, x));
        let i = match d.kind {
            Kind::Voltmeter => continue,
            Kind::Resistance { ohms, .. } => v / ohms,
            _ => float(&x[d.branch()]),
        };
        if let Some(p) = d.p {
            kcl[p] += i;
        }
        if let Some(n) = d.n {
            kcl[n] -= i;
        }
        let error = match d.kind {
            Kind::Dc(value) => v - value,
            Kind::Sine(a, f) => v - a * (TAU * f * expected).sin(),
            Kind::Resistance { ohms, .. } => v - i * ohms,
            Kind::Storage(s) => {
                let stored = float(&root.storage(d).unwrap());
                current_residual = current_residual
                    .max((stored - i).abs())
                    .max((stored - s.state - float(&root.elapsed) * v / s.scale).abs());
                0.0
            }
            _ if d.is_open_switch() => {
                current_residual = current_residual.max(i.abs());
                0.0
            }
            _ => v,
        };
        kvl = kvl.max(error.abs());
        if root.branches.contains(&j) {
            assert!(margin(d, x).is_zero());
        }
        if let Some((value, quadrature)) = root.source(d, start) {
            let Kind::Sine(a, f) = d.kind else {
                unreachable!()
            };
            assert!((float(&value) - a * (TAU * f * expected).sin()).abs() <= 1e-12);
            assert!(
                (float(&quadrature) * TAU * f - a * TAU * f * (TAU * f * expected).cos()).abs()
                    <= 1e-8
            );
        }
    }
    let kcl = kcl.into_iter().map(f64::abs).fold(0.0, f64::max);
    eprintln!(
        "t={time:e} error={:e}s width={width}ULP KCL={kcl:e}A KVL={kvl:e}V state={current_residual:e}A tied={}",
        (time - expected).abs(),
        root.branches.len()
    );
    assert!(kcl <= 1e-12 && kvl <= 1e-12 && current_residual <= 1e-12);
}

fn encloses(root: &Root, numerator: i64, denominator: i64) {
    let exact = Q::new(numerator.into(), denominator.into());
    assert!(q(root.lo) <= exact && exact <= q(root.hi));
}

#[test]
fn offset_sine_exits_in_both_directions_but_contact_and_zero_do_not() {
    for dc in [0.5, 1.0, 0.0] {
        let mut input = offset_rectifier(dc);
        if dc == 0.0 {
            input["parts"]["S"] = json!({"type":"dc","parameters":{"voltage_V":0}});
        }
        circuit(input, |ds, n| {
            let j = ds.iter().position(|d| d.id == "D").unwrap();
            ds[j].conducting = true;
            let mut start = 0.0;
            if dc == 0.5 {
                for k in [7, 11] {
                    let t = k as f64 / 12000.0;
                    let root = earliest(ds, n, start, BRIDGE_PERIOD, &[]).unwrap();
                    assert_eq!(root.branches, [j]);
                    encloses(&root, k, 12000);
                    check(&root, t, ds, start);
                    start = root.display(BRIDGE_PERIOD);
                    ds[j].conducting = !ds[j].conducting;
                }
            }
            assert!(earliest(ds, n, start, BRIDGE_PERIOD, &[]).is_none());
        });
    }
}

#[test]
fn bridge_rotates_once_per_half_period_including_terminal_zero() {
    circuit(diode_bridge(), |ds, n| {
        for d in ds.iter_mut() {
            d.conducting = matches!(d.id, "D1" | "D3");
        }
        let mut count = 0;
        let mut start = 0.0;
        for tick in 1..=286 {
            let end = (tick as f64 * 7e-6).min(0.002);
            if let Some(root) = earliest(ds, n, start, end, &[]) {
                count += 1;
                assert_eq!(root.branches.len(), 4);
                encloses(&root, count, 2000);
                check(&root, count as f64 * 0.0005, ds, start);
                for &j in &root.branches {
                    ds[j].conducting = !ds[j].conducting;
                }
                let at = root.display(end);
                let mut system = super::super::System::new(n);
                let super::super::right_limit::Candidate::Valid {
                    values,
                    derivatives,
                    ..
                } = super::super::right_limit::candidate_at(
                    ds,
                    &mut system,
                    Sample::step(at, at),
                    false,
                    Some((&root, start)),
                )
                else {
                    panic!("final diagonal has no right limit")
                };
                for d in ds.iter().filter(|d| matches!(d.kind, Kind::Diode)) {
                    assert_eq!(values[d.branch()], 0.0);
                    let expected = if d.conducting {
                        TAU * 1000.0 / 10.0
                    } else {
                        0.0
                    };
                    assert!((float(&derivatives[1][d.branch()]) - expected).abs() <= 1e-8);
                }
                assert!(earliest(ds, n, at, end, &[]).is_none());
            }
            start = end;
        }
        assert_eq!(count, 4);
        for d in &*ds {
            assert_eq!(d.conducting, matches!(d.id, "D1" | "D3"));
        }
    });
}

#[test]
fn clamped_buck_ccm_and_dcm_freewheel_exits() {
    for initial in [0.0, 0.2] {
        circuit(clamp_buck(initial), |ds, n| {
            let l = ds.iter().position(|d| d.id == "L1").unwrap();
            let diode = ds.iter().position(|d| d.id == "D1").unwrap();
            let fet = ds.iter().position(|d| d.id == "Q1").unwrap();
            let mut current = initial;
            let mut count = 0;
            let mut start = 0.0;
            // The fixture's unchanged grid, split at the scheduled PWM edges.
            let mut ends: Vec<f64> = (1..=540).map(|k| k as f64 * 0.37e-6).collect();
            ends.extend([50e-6, 100e-6, 150e-6, 200e-6]);
            ends.sort_by(f64::total_cmp);
            for end in ends {
                let on = start < 50e-6 || (100e-6..150e-6).contains(&start);
                ds[fet].driven = on;
                ds[diode].conducting = !on && current > 0.0;
                let Kind::Storage(ref mut s) = ds[l].kind else {
                    unreachable!()
                };
                s.state = current;
                if let Some(root) = earliest(ds, n, start, end, &[]) {
                    check(&root, count as f64 * BUCK_PERIOD + 1.0 / 12000.0, ds, start);
                    assert_eq!(root.branches, [diode]);
                    assert!(root.storage(&ds[l]).unwrap().is_zero());
                    let at = root.display(end);
                    ds[diode].conducting = false;
                    let mut system = super::super::System::new(n);
                    let super::super::right_limit::Candidate::Valid { values, .. } =
                        super::super::right_limit::candidate_at(
                            ds,
                            &mut system,
                            Sample::step(at, at),
                            false,
                            Some((&root, start)),
                        )
                    else {
                        panic!("DCM extinction must admit idle mode")
                    };
                    assert_eq!(values[ds[l].branch()], 0.0);
                    assert_eq!(ds[diode].voltage(&values), -3.0);
                    count += 1;
                    current = 0.0;
                } else {
                    let x = solve(rows(ds, n, Sample::step(end, start))).unwrap();
                    current = float(&x[ds[l].branch()]);
                }
                start = end;
            }
            assert_eq!(count, if initial == 0.0 { 2 } else { 0 });
        });
    }
}

#[test]
fn mixed_frequencies_isolate_a_single_strict_endpoint_exit() {
    let mut input = offset_rectifier(0.0);
    input["parts"]["V"] =
        json!({"type":"sine","parameters":{"amplitude_V":0.25,"frequency_Hz":2000}});
    circuit(input, |ds, n| {
        let j = ds.iter().position(|d| d.id == "D").unwrap();
        ds[j].conducting = true;
        assert!(expansion(ds, n).is_none());
        let start = 0.00025;
        let end = 0.00075;
        let accepted = solve(rows(ds, n, Sample::step(start, 0.0))).unwrap();
        let accepted: Vec<_> = accepted.iter().map(float).collect();
        // sin(theta)*(1+0.5*cos(theta)) has precisely one exit here.
        let root = earliest(ds, n, start, end, &accepted).unwrap();
        check(&root, 0.0005, ds, start);
        assert_eq!(root.branches, [j]);
        ds[j].conducting = false;
        let at = root.display(end);
        let mut system = super::super::System::new(n);
        assert!(matches!(
            super::super::right_limit::candidate_at(
                ds,
                &mut system,
                Sample::step(at, at),
                false,
                Some((&root, start))
            ),
            super::super::right_limit::Candidate::Valid { .. }
        ));
    });
}
