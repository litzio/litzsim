use super::super::{Control, Document, assemble, signal_probes};
use super::*;
use serde_json::{Value, json};

const BUCK_PERIOD: f64 = 100e-6;
const BRIDGE_PERIOD: f64 = 1e-3;
#[path = "../../tests/commutation_circuits/mod.rs"]
mod commutation_circuits;
use commutation_circuits::{clamp_buck, diode_bridge, offset_rectifier};

fn earliest(
    devices: &[Device<'_>],
    size: usize,
    start: f64,
    end: f64,
    accepted: &[f64],
) -> Option<Root> {
    let mut batch = event_sequence(devices, size, start, end, accepted, None).unwrap();
    assert!(
        batch.len() <= 1,
        "this fixture expects at most one physical event per display time"
    );
    batch.pop()
}
fn expansion(devices: &[Device<'_>], n: usize) -> Option<Expansion> {
    expand_from(devices, n, None)
}

impl Expansion {
    fn exit(&self, devices: &[Device<'_>], j: usize, start: f64, end: f64) -> Option<Root> {
        self.exit_after(devices, j, start, end, None)
    }
}

fn circuit(input: Value, run: impl FnOnce(&mut [Device<'_>], usize)) {
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let connections = doc.circuit().connections();
    let probes = signal_probes(&doc, &connections);
    let control = Control::compile(&doc, &connections, &probes).unwrap();
    let (mut devices, n, _) = assemble(&doc, &connections, &probes, control.as_ref()).unwrap();
    run(&mut devices, n);
}

fn check(root: &Root, expected: f64, devices: &[Device<'_>]) {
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
        if let Some((value, quadrature)) = root.source(d) {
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
                    check(&root, t, ds);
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
        let mut prefix = SinePrefix::default();
        let mut skipped = 0;
        let mut start = 0.0;
        for tick in 1..=286 {
            let end = (tick as f64 * 7e-6).min(0.002);
            let root = earliest(ds, n, start, end, &[]);
            if prefix.excludes(ds, n, start, end, 1000.0) {
                assert!(root.is_none());
                skipped += 1;
            }
            if let Some(root) = root {
                count += 1;
                assert_eq!(root.branches.len(), 4);
                encloses(&root, count, 2000);
                check(&root, count as f64 * 0.0005, ds);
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
                    Some(&root),
                )
                else {
                    panic!("final diagonal has no right limit")
                };
                assert_eq!(root.right, values);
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
        assert!(skipped > 250);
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
                let root = earliest(ds, n, start, end, &[]);
                if let Some(root) = root {
                    check(&root, count as f64 * BUCK_PERIOD + 1.0 / 12000.0, ds);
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
                            Some(&root),
                        )
                    else {
                        panic!("DCM extinction must admit idle mode")
                    };
                    assert_eq!(values[ds[l].branch()], 0.0);
                    assert_eq!(root.right, values);
                    assert_eq!(ds[diode].voltage(&values), -3.0);
                    assert!(!ds[fet].driven && !ds[fet].conducting);
                    assert!(
                        event_sequence(ds, n, start, end, &values, Some(&root))
                            .unwrap()
                            .is_empty()
                    );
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
        check(&root, 0.0005, ds);
        assert!(root.branches.is_empty());
        assert!(margin(&ds[j], &root.left).is_positive());
        let next = event_sequence(ds, n, start, end, &root.right, Some(&root)).unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].arrival_changes, [j]);
        assert_eq!(next[0].lo, root.hi);
        ds[j].conducting = false;
        let root = &next[0];
        let at = root.display(end);
        let mut system = super::super::System::new(n);
        assert!(matches!(
            super::super::right_limit::candidate_at(
                ds,
                &mut system,
                Sample::step(at, at),
                false,
                Some(&root)
            ),
            super::super::right_limit::Candidate::Valid { .. }
        ));
    });
}

#[test]
fn general_equalities_share_a_state_and_resume_from_the_strict_witness() {
    let mut input = offset_rectifier(0.0);
    input["parts"]["V"] =
        json!({"type":"sine","parameters":{"amplitude_V":0.25,"frequency_Hz":2000}});
    input["parts"]["D2"] = input["parts"]["D"].clone();
    input["parts"]["R2"] = input["parts"]["R"].clone();
    input["nets"]["input"]
        .as_array_mut()
        .unwrap()
        .push(json!("D2.a"));
    input["nets"]["gnd"]
        .as_array_mut()
        .unwrap()
        .push(json!("R2.n"));
    input["nets"]["load2"] = json!(["D2.k", "R2.p"]);
    let mut reference = None;
    for reverse in [false, true] {
        circuit(input.clone(), |ds, n| {
            if reverse {
                ds.reverse();
            }
            for d in ds.iter_mut().filter(|d| matches!(d.kind, Kind::Diode)) {
                d.conducting = true;
            }
            let start = 0.00025;
            let accepted = solve(rows(ds, n, Sample::step(start, 0.0))).unwrap();
            let values: Vec<_> = accepted.iter().map(float).collect();
            let mut states = Vec::new();
            // Both legs obey one equation. Their exits share the strict
            // witnesses: the lower one is accepted with both margins still
            // positive, and the complementarity step to the upper one
            // switches both branches in one event.
            let mut shared = |ds: &mut [Device<'_>], end: f64, resume: Option<&Root>, x: &[f64]| {
                let split = event_sequence(ds, n, start, end, x, resume).unwrap();
                let [lower] = split.as_slice() else {
                    panic!("one shared lower witness")
                };
                assert!(lower.branches.is_empty() && lower.arrival_changes.is_empty());
                let margins: Vec<_> = ds
                    .iter()
                    .filter(|d| matches!(d.kind, Kind::Diode))
                    .map(|d| margin(d, &lower.left))
                    .collect();
                assert!(margins[0].is_positive() && margins[0] == margins[1]);
                let mut next =
                    event_sequence(ds, n, start, end, &lower.right, Some(lower)).unwrap();
                assert_eq!(next.len(), 1);
                let event = next.remove(0);
                assert_eq!(event.lo, lower.hi);
                assert_eq!(event.arrival_changes.len(), 2);
                assert!(event.branches.is_empty());
                for &j in &event.arrival_changes {
                    assert!(matches!(ds[j].kind, Kind::Diode));
                    ds[j].conducting = !ds[j].conducting;
                }
                states.push((
                    lower.lo.to_bits(),
                    lower.hi.to_bits(),
                    lower.left.clone(),
                    event.left.clone(),
                    event.right.clone(),
                ));
                event
            };
            let off = shared(ds, 0.00075, None, &values);
            assert!(
                event_sequence(ds, n, start, 0.00075, &off.right, Some(&off))
                    .unwrap()
                    .is_empty()
            );
            let on = shared(ds, 0.00125, Some(&off), &off.right);
            assert!(on.lo > off.hi && (on.display(0.00125) - 0.001).abs() <= 1e-12);
            // Device order permutes the unknowns of the stored solutions.
            let ports: Vec<_> = states
                .iter()
                .map(|(lo, hi, lower, left, right)| {
                    let at = |x: &Row| {
                        let mut values: Vec<_> = ["D", "D2", "R", "R2"]
                            .iter()
                            .map(|id| voltage(ds.iter().find(|d| d.id == *id).unwrap(), x))
                            .collect();
                        values.sort();
                        values
                    };
                    let right: Row = right.iter().copied().map(q).collect();
                    (*lo, *hi, at(lower), at(left), at(&right))
                })
                .collect();
            if let Some(previous) = &reference {
                assert_eq!(&ports, previous);
            } else {
                reference = Some(ports);
            }
        });
    }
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
                let sample = Sample::step(t, t);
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
            for d in ds.iter().filter(|d| matches!(d.kind, Kind::Sine(..))) {
                let Kind::Sine(amplitude, freq) = d.kind else {
                    unreachable!()
                };
                let coords = |t: f64| {
                    let theta = TAU * t * freq;
                    (q(amplitude * theta.sin()), q(amplitude * theta.cos()))
                };
                assert_eq!(r.source(d).unwrap(), coords(r.lo));
            }
            assert!(eval(r.lo).is_positive() && eval(r.hi).is_negative());
            assert!(q(r.lo) <= exact && exact <= q(r.hi));
            assert_eq!(r.display(0.0009), r.lo);
        });
    }
}

#[test]
fn review_overlapping_roots_are_one_order_independent_state() {
    assert_overlap(0.5, 0, 0.0, 0.001);
}

#[test]
fn overlapping_events_in_cycle_10000() {
    assert_overlap(0.5, 10000, 10.00051, 10.00070);
}
#[test]
fn overlapping_events_in_cycle_100000() {
    assert_overlap(0.5, 100000, 100.00051, 100.00070);
}
#[test]
fn overlapping_events_at_point_two() {
    assert_overlap(0.2, 0, 0.00051, 0.00070);
}

fn assert_overlap(bias: f64, cycle: u32, start: f64, end: f64) {
    let mut expected = None;
    for swap in [false, true] {
        for reverse in [false, true] {
            let (a, b) = if swap { ("Z", "D") } else { ("D", "Z") };
            let mut input = offset_rectifier(bias.next_up());
            input["parts"]["Z"] = input["parts"]["D"].clone();
            input["parts"]["V2"] = json!({"type":"dc","parameters":{"voltage_V":bias}});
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
                // Check the two proposed representative equalities separately.
                let model = expansion(ds, n).unwrap();
                for (id, both_block) in [(a, true), (b, false)] {
                    let j = ds.iter().position(|d| d.id == id).unwrap();
                    let candidate = model.exit(ds, j, start, end).unwrap();
                    let at = candidate.display(end);
                    let mut blocked = ds.to_vec();
                    for d in blocked.iter_mut().filter(|d| matches!(d.kind, Kind::Diode)) {
                        d.conducting = false;
                    }
                    let right = super::super::right_limit::candidate_at(
                        &blocked,
                        &mut super::super::System::new(n),
                        Sample::step(at, at),
                        false,
                        Some(&candidate),
                    );
                    assert_eq!(
                        matches!(right, super::super::right_limit::Candidate::Valid { .. }),
                        both_block
                    );
                }
                let events = event_sequence(ds, n, start, end, &[], None).unwrap();
                assert_eq!(events.len(), 2);
                let mut snapshots = Vec::new();
                for (r, id) in events.iter().zip([b, a]) {
                    assert_eq!(r.branches.len(), 1);
                    assert_eq!(ds[r.branches[0]].id, id);
                    for d in ds.iter().filter(|d| switch_sign(d).is_some()) {
                        assert!(!margin(d, &r.left).is_negative());
                    }
                    let mut ports = Vec::new();
                    for id in ["V", "S", "R", a, "V2", "S2", "R2", b] {
                        let d = ds.iter().find(|d| d.id == id).unwrap();
                        let v = voltage(d, &r.left);
                        let i = d.branch.map_or_else(|| &v / q(10.), |j| r.left[j].clone());
                        if matches!(d.kind, Kind::Diode) {
                            assert!(
                                float(&i.abs()) <= 1e-12 && float(&v.abs()) <= 1e-12,
                                "cycle={cycle} bias={bias} margin={:e}",
                                float(&i)
                            );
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
                    let at = r.display(end);
                    assert!(matches!(
                        super::super::right_limit::candidate_at(
                            ds,
                            &mut super::super::System::new(n),
                            Sample::step(at, at),
                            false,
                            Some(&r)
                        ),
                        super::super::right_limit::Candidate::Valid { .. }
                    ));
                    snapshots.push((r.lo.to_bits(), r.hi.to_bits(), ports));
                }
                let state = snapshots;
                if let Some(old) = &expected {
                    assert_eq!(&state, old);
                } else {
                    expected = Some(state);
                }
            });
        }
    }
}

#[test]
fn single_sine_event_at_large_times() {
    for cycle in [10000, 100000] {
        let start = (f64::from(cycle) + 0.51) / 1000.0;
        let end = (f64::from(cycle) + 0.70) / 1000.0;
        circuit(offset_rectifier(0.5), |ds, n| {
            let j = ds.iter().position(|d| d.id == "D").unwrap();
            ds[j].conducting = true;
            let r = earliest(ds, n, start, end, &[]).unwrap();
            encloses(&r, 12 * i64::from(cycle) + 7, 12000);
            assert!(margin(&ds[j], &r.left).is_zero());
            let source = ds.iter().find(|d| d.id == "S").unwrap();
            let (v, cos) = r.source(source).unwrap();
            assert_eq!(v, -q(0.5));
            assert!(cos.is_negative());
            ds[j].conducting = false;
            let at = r.display(end);
            assert!(matches!(
                super::super::right_limit::candidate_at(
                    ds,
                    &mut super::super::System::new(n),
                    Sample::step(at, at),
                    false,
                    Some(&r)
                ),
                super::super::right_limit::Candidate::Valid { .. }
            ));
        });
    }
}

#[test]
fn slow_beat_reports_binary64_sign_bracket() {
    use super::super::{System, audit, solve_sample};
    let mut input = offset_rectifier(0.);
    input["parts"]["S"]["parameters"] = json!({"amplitude_V":1,"frequency_Hz":0.1});
    input["parts"]["V"] =
        json!({"type":"sine","parameters":{"amplitude_V":1.0000001,"frequency_Hz":0.1000001}});
    input["nets"]["gnd"] = json!(["G.ref", "V.p", "R.n"]);
    input["nets"]["offset"] = json!(["V.n", "S.n"]);
    let start = 0.6 / 0.1;
    let end = 0.9 / 0.1;
    circuit(input, |ds, n| {
        let mut sys = System::new(n);
        for time in [0.0, start] {
            let step = Sample::step(time, time);
            solve_sample(
                ds,
                &mut sys,
                &[],
                step,
                audit::Phase::accepted(step),
                &mut None,
            )
            .unwrap();
        }
        let r = earliest(ds, n, start, end, &sys.rhs).unwrap();
        let d = ds.iter().find(|d| d.id == "D").unwrap();
        let eval = |at| margin(d, &solve(rows(ds, n, Sample::step(at, start))).unwrap());
        assert!(eval(r.lo).is_positive() && eval(r.hi).is_negative());
        eprintln!(
            "slow beat center error={:.3} ps",
            (r.display(end) - 7.5336142635615535105) * 1e12
        );
    });
}

#[test]
fn adjacent_ticks_can_enclose_exits_with_disjoint_blocking_conditions() {
    use super::super::{System, audit, right_limit, solve_sample};
    // 1 V peak, two 10-ohm loads from H to s and from s to L.
    let h = 1.0_f64.next_down();
    let l = h.next_down().next_down();
    let input = json!({"version":5,"layout":{},"simulation":{"timeStep_s":1e-8,"stopTime_s":101.0},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "S":{"type":"sine","parameters":{"frequency_Hz":1000000,"amplitude_V":1}},
            "H":{"type":"dc","parameters":{"voltage_V":h}},
            "L":{"type":"dc","parameters":{"voltage_V":l}},
            "DH":{"type":"diode","parameters":{}},"DL":{"type":"diode","parameters":{}},
            "RH":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "RL":{"type":"resistor","parameters":{"resistance_ohm":10}}
        },
        "nets":{"g":["G.ref","H.n","L.n","S.n"],"s":["S.p","RH.n","DL.a"],
            "h":["H.p","DH.a"],"l":["L.p","RL.n"],
            "rh":["DH.k","RH.p"],"rl":["DL.k","RL.p"]}});
    let mut reference = None;
    for swap in [false, true] {
        for reverse in [false, true] {
            let mut input = input.clone();
            if swap {
                for net in input["nets"].as_object_mut().unwrap().values_mut() {
                    for pin in net.as_array_mut().unwrap() {
                        let name = pin.as_str().unwrap();
                        if let Some(rest) = name.strip_prefix("DH.") {
                            *pin = json!(format!("DL.{rest}"));
                        } else if let Some(rest) = name.strip_prefix("DL.") {
                            *pin = json!(format!("DH.{rest}"));
                        }
                    }
                }
            }
            circuit(input, |ds, n| {
                if reverse {
                    ds.reverse();
                }
                let start = 100.00000125_f64;
                let end = start.next_up();
                let sample = Sample::step(start, start);
                let mut system = System::new(n);
                solve_sample(
                    ds,
                    &mut system,
                    &[],
                    sample,
                    audit::Phase::accepted(sample),
                    &mut None,
                )
                .unwrap();
                let indices: Vec<_> = ds.iter().map(|d| d.id).collect();
                let j = |id| indices.iter().position(|&name| name == id).unwrap();
                let (dh, dl) = if swap {
                    (j("DL"), j("DH"))
                } else {
                    (j("DH"), j("DL"))
                };
                assert!(ds[dh].conducting && ds[dl].conducting);
                let m = expansion(ds, n).unwrap();
                for (i, other) in [(dh, dl), (dl, dh)] {
                    let root = m.exit(ds, i, start, end).unwrap();
                    assert_eq!((root.lo, root.hi), (start, end));
                    let remaining = margin(&ds[other], &root.left);
                    assert_eq!(remaining, (q(h) - q(l)) / q(10.0));
                    assert!(margin(&ds[i], &root.left).is_zero());
                    let mut blocked = ds.to_vec();
                    blocked[dh].conducting = false;
                    blocked[dl].conducting = false;
                    let at = root.display(end);
                    let candidate = right_limit::candidate_at(
                        &blocked,
                        &mut system,
                        Sample::step(at, at),
                        false,
                        Some(&root),
                    );
                    assert!(matches!(candidate, right_limit::Candidate::Rejected));
                    eprintln!(
                        "{} [{:.17},{:.17}] other margin={:+e} A; both off rejected",
                        ds[i].id,
                        root.lo,
                        root.hi,
                        float(&remaining)
                    );
                }

                // Without the analytic phase ordering the selector must
                // report this incompatible pair unresolved in either order.
                for members in [[dh, dl], [dl, dh]] {
                    let candidates = members
                        .map(|i| (i, m.exit(ds, i, start, end).unwrap()))
                        .into();
                    let Err(EventError::Unresolved(interval)) =
                        select_event(candidates, ds, n, false, Bracket { lo: start, hi: end })
                    else {
                        panic!("unordered incompatible equalities")
                    };
                    assert_eq!((interval.lo, interval.hi), (start, end));
                }
                let batch = event_sequence(ds, n, start, end, &system.rhs, None).unwrap();
                assert_eq!(batch.len(), 3);
                let mut states = Vec::new();
                let expected = [(dh, h, true), (dh, h, false), (dl, l, false)];
                for (root, (branch, level, rising)) in batch.iter().zip(expected) {
                    assert_eq!(root.branches, [branch]);
                    assert_eq!((root.lo, root.hi), (start, end));
                    assert_eq!(root.display(end), end);
                    let (_, sin, cos) = root.phase.as_ref().unwrap();
                    assert_eq!(*sin, q(level));
                    assert_eq!(*cos > 0.0, rising);
                    let mut ports = Vec::new();
                    for x in [&root.left, &root.right.iter().copied().map(q).collect()] {
                        let current = |d: &Device<'_>| x[d.branch()].clone();
                        let src = &ds[j("S")];
                        let ih = current(&ds[dh]);
                        let il = current(&ds[dl]);
                        let rh = voltage(&ds[j("RH")], x);
                        let rl = voltage(&ds[j("RL")], x);
                        for residual in [
                            voltage(src, x) - sin,
                            q(h) - sin - voltage(&ds[dh], x) - &rh,
                            sin - q(l) - voltage(&ds[dl], x) - &rl,
                            &ih - rh / q(10.0),
                            &il - rl / q(10.0),
                            current(src) + &il - &ih,
                            current(&ds[j("H")]) + &ih,
                            current(&ds[j("L")]) - &il,
                        ] {
                            assert!(float(&residual.abs()) <= 1e-12);
                        }
                        ports.push((ih, il, voltage(&ds[dh], x), voltage(&ds[dl], x)));
                    }
                    states.push((root.display(end).to_bits(), level.to_bits(), rising, ports));
                    ds[branch].conducting = !ds[branch].conducting;
                    let at = root.display(end);
                    assert!(matches!(
                        right_limit::candidate_at(
                            ds,
                            &mut system,
                            Sample::step(at, at),
                            false,
                            Some(root)
                        ),
                        right_limit::Candidate::Valid { .. }
                    ));
                }
                let last = batch.last().unwrap();
                assert!(
                    event_sequence(ds, n, start, end, &last.right, Some(last))
                        .unwrap()
                        .is_empty()
                );
                if let Some(old) = &reference {
                    assert_eq!(&states, old);
                } else {
                    reference = Some(states);
                }
            });
        }
    }
}

#[derive(Clone, Copy)]
enum Clamp {
    Direct,
    Mixed,
    ReturnResistor,
    ReturnMeter,
    ParallelReturn,
}

fn check_clamp_reversal(kind: Clamp) {
    use super::super::{System, audit, solve_sample};
    let mut input = offset_rectifier(0.0);
    input["simulation"] = json!({"timeStep_s":0.00025,"stopTime_s":0.00075});
    input["parts"]["E"] = input["parts"]["D"].clone();
    input["nets"] = json!({"gnd":["G.ref","V.n","D.k","E.a"],"offset":["V.p","S.n"],
        "supply":["S.p","R.p"],"load":["R.n","D.a","E.k"]});
    match kind {
        Clamp::Mixed => {
            input["parts"]["S2"] =
                json!({"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":2000}});
            input["parts"]["R2"] = input["parts"]["R"].clone();
            input["nets"]["gnd"]
                .as_array_mut()
                .unwrap()
                .extend([json!("S2.n"), json!("R2.n")]);
            input["nets"]["independent"] = json!(["S2.p", "R2.p"]);
        }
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
    let mut reference = None;
    for (swap, reverse) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut input = input.clone();
        let (outgoing, incoming) = if swap { ("E", "D") } else { ("D", "E") };
        if swap {
            for pins in input["nets"].as_object_mut().unwrap().values_mut() {
                for pin in pins.as_array_mut().unwrap() {
                    let (part, terminal) = pin.as_str().unwrap().split_once('.').unwrap();
                    if part == "D" || part == "E" {
                        *pin = json!(format!(
                            "{}.{}",
                            if part == "D" { outgoing } else { incoming },
                            terminal
                        ));
                    }
                }
            }
        }
        circuit(input, |ds, n| {
            if reverse {
                ds.reverse();
            }
            let mut sys = System::new(n);
            let start = 0.00025;
            let end = 0.00075;
            for time in [0.0, start] {
                let s = Sample::step(time, 0.0);
                solve_sample(ds, &mut sys, &[], s, audit::Phase::accepted(s), &mut None).unwrap();
            }
            let diodes: Vec<_> = ds
                .iter()
                .enumerate()
                .filter_map(|(i, d)| matches!(d.kind, Kind::Diode).then_some(i))
                .collect();
            for &j in &diodes {
                assert_eq!(ds[j].conducting, ds[j].id == outgoing);
            }
            let initial = sys.rhs.iter().copied().map(q).collect();
            let model = expansion(ds, n);
            assert_eq!(model.is_none(), matches!(kind, Clamp::Mixed));
            for &j in &diodes {
                let exit = match &model {
                    Some(m) => m.exit(ds, j, start, end),
                    None => general_trial(ds, n, start, end, None)
                        .and_then(|t| general_exit(ds, n, j, start, end, &initial, &t, None)),
                };
                assert_eq!(exit.is_some(), ds[j].id == outgoing);
            }
            let batch = event_sequence(ds, n, start, end, &sys.rhs, None).unwrap();
            let [root] = batch.as_slice() else {
                panic!("one clamp reversal")
            };
            check(root, 0.0005, ds);
            let continuation;
            let root = if matches!(kind, Clamp::Mixed) {
                assert!(root.branches.is_empty());
                continuation = event_sequence(ds, n, start, end, &root.right, Some(root)).unwrap();
                assert_eq!(continuation.len(), 1);
                assert_eq!(continuation[0].arrival_changes, diodes);
                &continuation[0]
            } else {
                root
            };
            let changes = if matches!(kind, Clamp::Mixed) {
                &root.arrival_changes
            } else {
                &root.branches
            };
            assert_eq!(*changes, diodes);
            for &j in changes {
                ds[j].conducting = !ds[j].conducting;
                assert_eq!(ds[j].conducting, ds[j].id != outgoing);
            }
            // All port voltages and currents vanish at this crossing, including
            // the independent 2 kHz loop and the meter / load in the return arm.
            assert!(root.right.iter().all(|x| x.abs() <= 1e-12));
            if !matches!(kind, Clamp::ParallelReturn) {
                // Fix the returned physical labels and independently certify
                // the positive current derivative of the previously locked E.
                let at = root.display(end);
                let super::super::right_limit::Candidate::Valid {
                    values,
                    derivatives,
                    ..
                } = super::super::right_limit::candidate_at(
                    ds,
                    &mut sys,
                    Sample::step(at, at),
                    false,
                    Some(root),
                )
                else {
                    panic!("returned labels do not certify")
                };
                assert_eq!(values, root.right);
                let e = ds.iter().find(|d| d.id == incoming).unwrap();
                let ohms = if matches!(kind, Clamp::ReturnResistor) {
                    20.0
                } else {
                    10.0
                };
                assert!((float(&derivatives[1][e.branch()]) - TAU * 1000.0 / ohms).abs() <= 1e-8);
            }
            let right = root.right.iter().copied().map(q).collect();
            let mut ports = Vec::new();
            for d in ds.iter() {
                let role = if d.id == outgoing {
                    "D"
                } else if d.id == incoming {
                    "E"
                } else {
                    d.id
                };
                let port = |row: &Row| (voltage(d, row), d.branch.map(|i| row[i].clone()));
                ports.push((role.to_owned(), port(&root.left), port(&right)));
            }
            ports.sort_by(|a, b| a.0.cmp(&b.0));
            let state = (root.lo.to_bits(), root.hi.to_bits(), ports);
            if let Some(prior) = &reference {
                assert_eq!(&state, prior);
            } else {
                reference = Some(state);
            }
            let x = solve(rows(ds, n, Sample::step(end, start))).unwrap();
            for &j in &diodes {
                let expected = match (ds[j].id, kind) {
                    (id, _) if id == outgoing => 0.0,
                    (_, Clamp::ReturnResistor | Clamp::ParallelReturn) => 0.05,
                    _ => 0.1,
                };
                assert!((float(&x[ds[j].branch()]) - expected).abs() <= 1e-12);
            }
        });
    }
}

#[test]
fn clamp_reversal_single_sine() {
    check_clamp_reversal(Clamp::Direct);
}
#[test]
fn clamp_reversal_general() {
    check_clamp_reversal(Clamp::Mixed);
}
#[test]
fn clamp_reversal_resistive_return() {
    check_clamp_reversal(Clamp::ReturnResistor);
}
#[test]
fn clamp_reversal_series_current_meter() {
    check_clamp_reversal(Clamp::ReturnMeter);
}
#[test]
fn clamp_reversal_parallel_return_diodes() {
    check_clamp_reversal(Clamp::ParallelReturn);
}
