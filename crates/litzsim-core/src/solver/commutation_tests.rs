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
                    // In this frozen freewheel interval i(h)=i0-3h/L.
                    let exact = q(start) + q(current) * q(0.001) / q(3.0);
                    assert!(q(root.lo) <= exact && exact <= q(root.hi));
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

#[test]
fn review_single_sine_encloses_physical_root() {
    let mut input = offset_rectifier(0.6382100965432198);
    input["nets"]["offset"] = json!(["V.p", "S.p"]);
    input["nets"]["input"] = json!(["S.n", "D.a"]);
    circuit(input, |ds, n| {
        ds.iter_mut().find(|d| d.id == "D").unwrap().conducting = true;
        let r = earliest(ds, n, 0., 0.00025, &[]).unwrap();
        // Consecutive floats surrounding asin(exact bias)/(2*pi*1000).
        assert!(
            r.lo.to_bits() <= 0x3f1ce0e062bc8d69 && r.hi.to_bits() >= 0x3f1ce0e062bc8d6a,
            "bracket {:x}..{:x}",
            r.lo.to_bits(),
            r.hi.to_bits()
        );
        assert!(r.hi.to_bits() - r.lo.to_bits() <= 4);
    });
}

#[test]
fn review_general_plateau_retains_strict_signs() {
    use super::super::{System, audit, solve_sample};
    for f in [1000.000001, 1000.001] {
        let mut input = offset_rectifier(0.);
        input["simulation"] = json!({"timeStep_s":0.0006,"stopTime_s":0.0009});
        input["parts"]["V"] =
            json!({"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":f}});
        input["nets"]["gnd"] = json!(["G.ref", "V.p", "R.n"]);
        input["nets"]["offset"] = json!(["V.n", "S.n"]);
        circuit(input, |ds, n| {
            let mut sys = System::new(n);
            for t in [0., 0.0006] {
                let sample = Sample::step(t, 0.);
                solve_sample(
                    ds,
                    &mut sys,
                    &[],
                    sample,
                    audit::Phase::accepted(sample),
                    &mut None,
                )
                .unwrap();
            }
            let j = ds.iter().position(|d| d.id == "D").unwrap();
            assert!(ds[j].conducting);
            let r = earliest(ds, n, 0.0006, 0.0009, &sys.rhs).unwrap();
            let exact = q(1.5) / (q(1000.) + q(f));
            let eval = |t| {
                margin(
                    &ds[j],
                    &solve(rows(ds, n, Sample::step(t, 0.0006))).unwrap(),
                )
            };
            eprintln!(
                "f={f} range={:.18e}..{:.18e} width={} ULP error={:e}s",
                r.lo,
                r.hi,
                r.hi.to_bits() - r.lo.to_bits(),
                r.display(0.0009) - float(&exact)
            );
            assert!(eval(r.lo).is_positive() && eval(r.hi).is_negative());
            assert!(q(r.lo) <= exact && exact <= q(r.hi));
            assert!((r.display(0.0009) - float(&exact)).abs() <= 1e-12);
        });
    }
}

#[test]
fn review_overlapping_roots_are_one_order_independent_state() {
    let mut expected = None;
    for swap in [false, true] {
        for reverse in [false, true] {
            let (a, b) = if swap { ("Z", "D") } else { ("D", "Z") };
            let mut input = offset_rectifier(0.5000000000000001);
            input["parts"]["Z"] = input["parts"]["D"].clone();
            input["parts"]["V2"] = json!({"type":"dc","parameters":{"voltage_V":0.5}});
            input["parts"]["S2"] = input["parts"]["S"].clone();
            input["parts"]["R2"] = input["parts"]["R"].clone();
            input["nets"] = json!({"gnd":["G.ref","V.n","R.n","V2.n","R2.n"],"offset":["V.p","S.n"],"input":["S.p",format!("{a}.a")],"load":[format!("{a}.k"),"R.p"],"off2":["V2.p","S2.n"],"in2":["S2.p",format!("{b}.a")],"load2":[format!("{b}.k"),"R2.p"]});
            circuit(input, |ds, n| {
                if reverse {
                    ds.reverse();
                }
                for d in ds.iter_mut().filter(|d| matches!(d.kind, Kind::Diode)) {
                    d.conducting = true;
                }
                let r = earliest(ds, n, 0., 0.001, &[]).unwrap();
                let mut ids: Vec<_> = r.branches.iter().map(|&j| ds[j].id).collect();
                ids.sort();
                assert_eq!(ids, ["D", "Z"]);
                let mut ports = Vec::new();
                for id in ["V", "S", "R", a, "V2", "S2", "R2", b] {
                    let d = ds.iter().find(|d| d.id == id).unwrap();
                    let v = voltage(d, &r.left);
                    let i = d.branch.map_or_else(|| &v / q(10.), |j| r.left[j].clone());
                    if matches!(d.kind, Kind::Diode) {
                        assert!(float(&i.abs()) <= 1e-12 && float(&v.abs()) <= 1e-12);
                    }
                    ports.push((v, i));
                }
                for leg in ports.chunks_exact(4) {
                    let [(dc, _), (ac, _), (load, ir), (vd, id)] = leg else {
                        unreachable!()
                    };
                    assert!(
                        float(&(dc + ac - load - vd).abs()) <= 1e-12
                            && float(&(ir - id).abs()) <= 1e-12
                    );
                }
                let residual = ports[3].1.abs().max(ports[7].1.abs());
                eprintln!(
                    "overlap {:x}..{:x} max_margin={:e}A",
                    r.lo.to_bits(),
                    r.hi.to_bits(),
                    float(&residual)
                );
                for &j in &r.branches {
                    ds[j].conducting = false;
                }
                let at = r.display(0.001);
                assert!(matches!(
                    super::super::right_limit::candidate_at(
                        ds,
                        &mut super::super::System::new(n),
                        Sample::step(at, at),
                        false,
                        Some((&r, 0.0))
                    ),
                    super::super::right_limit::Candidate::Valid { .. }
                ));
                let state = (r.lo.to_bits(), r.hi.to_bits(), ports);
                if let Some(old) = &expected {
                    assert_eq!(&state, old);
                } else {
                    expected = Some(state);
                }
            });
        }
    }
}
