//! Test child of solver::commutation. Checks switching events and restarts.

use super::super::{Control, Document, assemble, signal_probes};
use super::*;
use serde_json::{Value, json};

const BUCK_PERIOD: f64 = 100e-6;
const BRIDGE_PERIOD: f64 = 1e-3;
#[path = "../../tests/commutation_circuits/mod.rs"]
mod commutation_circuits;
use commutation_circuits::{clamp_buck, diode_bridge, offset_rectifier};

// Exits of a confirmed form. The unit tests do not read the cost counters.
fn event_sequence(
    devices: &[Device<'_>],
    size: usize,
    start: f64,
    end: f64,
    resume: Option<&Root>,
) -> Result<Vec<Root>, EventError> {
    super::event_sequence(
        devices,
        size,
        start,
        end,
        resume,
        &mut Default::default(),
        &mut Default::default(),
    )
    .map(|batch| batch.expect("confirmed form"))
}

fn earliest(devices: &[Device<'_>], size: usize, start: f64, end: f64) -> Option<Root> {
    let mut batch = event_sequence(devices, size, start, end, None).unwrap();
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

#[test]
fn transformer_zero_current_clamp_cannot_certify_a_step_across_the_minimum() {
    use super::super::{audit, tie_cut};

    let input = json!({
        "version":16, "layout":{},
        "simulation":{"timeStep_s":1e-6,"stopTime_s":750.5e-6},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "Offset":{"type":"dc","parameters":{"voltage_V":99.9999,"internalResistance_ohm":1.}},
            "Sine":{"type":"sine","parameters":{"amplitude_V":100.,"frequency_Hz":1000.}},
            "Rail":{"type":"dc","parameters":{"voltage_V":-100.}},
            "Load":{"type":"resistor","parameters":{"resistance_ohm":1.}},
            "Upper":{"type":"diode","parameters":{}},
            "Lower":{"type":"diode","parameters":{}},
            "T1":{"type":"idealTransformer","parameters":{"turnsRatio":1.}}
        },
        "nets":{
            "g":["G.ref","Offset.n","Rail.n","Upper.k","T1.n1"],
            "offset":["Offset.p","Sine.n"],
            "primary":["Sine.p","T1.p1"],
            "secondary":["Load.p","Lower.k","Upper.a","T1.p2"],
            "return":["Load.n","T1.n2"],
            "rail":["Rail.p","Lower.a"]
        }
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let connections = doc.circuit().connections();
    let (mut devices, size, _) =
        assemble(&doc, &connections, &signal_probes(&doc, &connections), None).unwrap();
    let upper = devices.iter().position(|d| d.id == "Upper").unwrap();
    devices[upper].conducting = true;
    let (start, end) = (749.5e-6, 750.5e-6);
    for time in [start, end] {
        let frozen = trial_from(&devices, size, Sample::step(time, start), None).unwrap();
        assert!(frozen[devices[upper].branch()].is_zero());
    }
    assert!(matches!(
        tie_cut::Cache::default().certify(&devices, size, Sample::step(end, start)),
        Err(audit::TieCut::Unsupported)
    ));
    assert!(!keeps_multitone_interval(
        &devices,
        size,
        start,
        end,
        None,
        &mut Default::default(),
    ));
    let mut fast = super::super::reflected_coordinates::Cache::default();
    let sample = Sample::step(end, start);
    let mut search = audit::Search::new(None, audit::Phase::Trial);
    assert!(
        fast.step(&devices, sample, size, None, &mut search)
            .is_none()
    );
}

#[test]
fn transformer_tap_with_series_meter_does_not_certify_current_sharing() {
    use super::super::{audit, reflected_coordinates};
    circuit(
        json!({
            "version":16, "layout":{},
            "simulation":{"timeStep_s":1e-6,"stopTime_s":4e-6},
            "parts":{
                "G":{"type":"ground","parameters":{}},
                "A_drive":{"type":"dc","parameters":{"voltage_V":1.,"internalResistance_ohm":1.}},
                "P_drive":{"type":"dc","parameters":{"voltage_V":-2.,"internalResistance_ohm":1.}},
                "Tap":{"type":"ammeter","parameters":{}},
                "Primary":{"type":"ammeter","parameters":{}},
                "Secondary":{"type":"ammeter","parameters":{}},
                "D1":{"type":"diode","parameters":{}},
                "D2":{"type":"diode","parameters":{}},
                "T1":{"type":"idealTransformer","parameters":{"turnsRatio":1.}}
            },
            "nets":{
                "g":["G.ref","A_drive.n","P_drive.n","T1.n1","T1.n2","D1.k","D2.a"],
                "a":["A_drive.p","Tap.p","D2.k"],
                "p":["P_drive.p","Primary.p"],
                "dot1":["Primary.n","T1.p1"],
                "x":["Tap.n","Secondary.p","D1.a"],
                "dot2":["Secondary.n","T1.p2"]
            }
        }),
        |ds, n| {
            let mut cache = reflected_coordinates::Cache::default();
            let mut search = audit::Search::new(None, audit::Phase::Trial);
            for code in 0..4 {
                for d in ds.iter_mut() {
                    match d.id {
                        "D1" => d.conducting = code & 1 != 0,
                        "D2" => d.conducting = code & 2 != 0,
                        _ => {}
                    }
                }
                for sample in [Sample::step(0., 0.), Sample::step(1e-6, 0.)] {
                    assert!(cache.step(ds, sample, n, None, &mut search).is_none());
                }
            }
        },
    );
}

#[test]
fn step_tie_transfer_uses_current_history_and_coefficient_rows() {
    use super::super::{System, right_limit};

    let mut input = diode_bridge();
    input["nets"]["acMinus"] = json!(["V.n", "D2.a", "D3.k"]);
    input["nets"]["dcMinus"]
        .as_array_mut()
        .unwrap()
        .extend([json!("G.ref"), json!("C.n")]);
    input["nets"]["dcPlus"]
        .as_array_mut()
        .unwrap()
        .push(json!("C.p"));
    input["parts"]["C"] = json!({"type": "capacitor", "parameters": {
        "capacitance_F": 1e-4, "initialVoltage_V": 2., "esr_ohm": 0.
    }});
    circuit(input, |devices, n| {
        let tie = devices.iter().position(|d| d.id == "D4").unwrap();
        devices[tie].conducting = true;
        let mut system = System::new(n);
        let mut cache = right_limit::Cache::default();
        let mut last = None;
        for (time, h, state) in [
            (0.00075, 1e-5, 2.),
            (0.0008, 1e-5, 3.),
            (0.0008, 1e-5, 3.),
            (0.0008, 2e-5, 3.),
        ] {
            let cap = devices.iter_mut().find(|d| d.id == "C").unwrap();
            let Kind::Storage(storage) = &mut cap.kind else {
                unreachable!()
            };
            storage.state = state;
            let sample = Sample {
                h,
                ..Sample::step(time, time - h)
            };
            let reference = right_limit::candidate_at(devices, &mut system, sample, true, None);
            let cached =
                right_limit::step_candidate(devices, &mut system, sample, true, &mut cache);
            let (
                right_limit::Candidate::Valid { derivatives: a, .. },
                right_limit::Candidate::Valid { derivatives: b, .. },
            ) = (reference, cached)
            else {
                panic!("the blocked bridge should have an admissible zero-current tie");
            };
            assert!(margin(&devices[tie], &a[0]).is_zero());
            let a: Vec<_> = a.iter().cloned().collect();
            let b: Vec<_> = b.iter().cloned().collect();
            assert_eq!(a, b);
            if let Some((old_h, old_state, old)) = last {
                assert_eq!(a == old, (h, state) == (old_h, old_state));
            }
            last = Some((h, state, a));
        }
    });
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
            Kind::Sine(a, f, _) => v - a * (TAU * f * expected).sin(),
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
            let Kind::Sine(a, f, _) = d.kind else {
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
                    let root = earliest(ds, n, start, BRIDGE_PERIOD).unwrap();
                    assert_eq!(root.branches, [j]);
                    encloses(&root, k, 12000);
                    check(&root, t, ds);
                    start = root.display(BRIDGE_PERIOD);
                    ds[j].conducting = !ds[j].conducting;
                }
            }
            assert!(earliest(ds, n, start, BRIDGE_PERIOD).is_none());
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
        let mut cache = EventCache::default();
        let mut skipped = 0;
        let mut start = 0.0;
        for tick in 1..=286 {
            let end = (tick as f64 * 7e-6).min(0.002);
            let root = earliest(ds, n, start, end);
            if prefix.excludes(ds, n, start, end, 1000.0, &mut cache) {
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
                assert!(earliest(ds, n, at, end).is_none());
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
                let root = earliest(ds, n, start, end);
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
                        event_sequence(ds, n, start, end, Some(&root))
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
fn review_single_sine_encloses_physical_root() {
    let mut input = offset_rectifier(0.6382100965432198);
    input["nets"]["offset"] = json!(["V.p", "S.p"]);
    input["nets"]["input"] = json!(["S.n", "D.a"]);
    circuit(input, |ds, n| {
        ds.iter_mut().find(|d| d.id == "D").unwrap().conducting = true;
        let r = earliest(ds, n, 0., 0.00025).unwrap();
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
                let events = event_sequence(ds, n, start, end, None).unwrap();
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
            let r = earliest(ds, n, start, end).unwrap();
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
fn adjacent_ticks_can_enclose_exits_with_disjoint_blocking_conditions() {
    use super::super::{System, audit, right_limit, solve_sample};
    // 1 V peak, two 10-ohm loads from H to s and from s to L.
    let h = 1.0_f64.next_down();
    let l = h.next_down().next_down();
    let input = json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-8,"stopTime_s":101.0},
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

                let batch = event_sequence(ds, n, start, end, None).unwrap();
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
                    event_sequence(ds, n, start, end, Some(last))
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
            let model = expansion(ds, n).expect("single-sine clamp");
            for &j in &diodes {
                let exit = model.exit(ds, j, start, end);
                assert_eq!(exit.is_some(), ds[j].id == outgoing);
            }
            let batch = event_sequence(ds, n, start, end, None).unwrap();
            let [root] = batch.as_slice() else {
                panic!("one clamp reversal")
            };
            check(root, 0.0005, ds);
            let changes = &root.branches;
            assert_eq!(*changes, diodes);
            for &j in changes {
                ds[j].conducting = !ds[j].conducting;
                assert_eq!(ds[j].conducting, ds[j].id != outgoing);
            }
            // All port voltages and currents vanish at this crossing, including
            // the meter / load in the return arm.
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

#[test]
fn restart_outputs_agree_with_exact_search_at_converter_boundaries() {
    use super::super::right_limit::instant::comparison::run;
    let example = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
    let mut buck = example(include_bytes!("../../../../examples/buck.litzsim"));
    buck["simulation"]["stopTime_s"] = json!(0.02);
    run("buck 20 ms", &buck, true, 2);
    let mut light = example(include_bytes!(
        "../../../../examples/buck-dual-loop.litzsim"
    ));
    light["simulation"]["stopTime_s"] = json!(0.004);
    for k in ["before", "after"] {
        light["parts"]["LOAD"]["parameters"][k] = json!(100);
    }
    run("light buck", &light, true, 0);
    run("bridge", &diode_bridge(), false, 4);
    let clamp: Value =
        serde_json::from_str(include_str!("../../tests/dependent-clamp.litzsim")).unwrap();
    run("clamp", &clamp, true, 10);
    super::super::right_limit::instant::comparison::check_differentiated(&clamp);
    super::super::right_limit::instant::comparison::check_differentiated(&clamp_buck(0.0));
    for (phases, stop) in [(2, 4e-4), (4, 2e-4)] {
        let circuit = commutation_circuits::interleaved_buck(phases, stop);
        let mut text = circuit.to_string();
        for (i, id) in circuit["parts"].as_object().unwrap().keys().enumerate() {
            let name = format!("{}{id}", if i % 2 == 0 { "Z" } else { "A" });
            text = text
                .replace(&format!("\"{id}\":"), &format!("\"{name}\":"))
                .replace(&format!("\"{id}."), &format!("\"{name}."));
        }
        run(
            &format!("renamed {phases} phases"),
            &serde_json::from_str(&text).unwrap(),
            true,
            0,
        );
    }
}

#[test]
fn isolated_inductor_requires_exactly_zero_stored_current() {
    use super::super::right_limit::instant::{Delegate, TrapezoidalInstant};
    circuit(clamp_buck(0.0), |devices, size| {
        let mut solver = TrapezoidalInstant::default();
        for d in devices.iter_mut() {
            d.driven = false;
            d.conducting = false;
        }
        let sample = Sample::step(0.0, 0.0);
        let mut delegations = 0;
        let (idle, reason) = solver
            .solve(devices, size, sample, None, &mut 0, || delegations += 1)
            .unwrap();
        assert_eq!(delegations, 0);
        assert_eq!(reason, None);
        assert_eq!(idle.slopes, [0.0]);
        // Below the tie width but not zero. An open cut cannot retain this
        // initial condition. Exact search must choose its conducting return.
        let inductor = devices.iter_mut().find(|d| d.id == "L1").unwrap();
        let Kind::Storage(ref mut storage) = inductor.kind else {
            unreachable!()
        };
        storage.state = 1e-16;
        let (_, reason) = solver
            .solve(devices, size, sample, None, &mut 0, || delegations += 1)
            .unwrap();
        assert_eq!(delegations, 1);
        assert_eq!(reason, Some(Delegate::InconsistentState));
        assert!(devices.iter().find(|d| d.id == "D1").unwrap().conducting);
    });
}

#[test]
fn instant_tie_recertifies_the_neighbor_when_source_polarity_changes() {
    use crate::solver::{System, audit, mode_search};
    let input = serde_json::from_slice(include_bytes!("../../../../examples/bridge-boost.litzsim"))
        .unwrap();
    circuit(input, |devices, size| {
        for device in &mut *devices {
            device.conducting = matches!(device.id, "D4" | "DB");
        }
        let index = |id| devices.iter().position(|d| d.id == id).unwrap();
        let hint = [index("D1"), index("DB")];
        // Compare corresponding phases away from the boost diode's 100 V
        // clamp at the line peak. The held state and entry labels are equal.
        for (time, conducting) in [(25e-6, ["D1", "D4"]), (10e-3 + 25e-6, ["D2", "D3"])] {
            let sample = Sample::step(time, time);
            let solve = |seed| {
                let mut mode = devices.to_vec();
                let mut search = audit::Search::new(None, audit::Phase::accepted(sample));
                let rows = mode_search::select(
                    &mut mode,
                    &mut System::new(size),
                    sample,
                    &[],
                    &mut search,
                    seed,
                    0,
                    None,
                )
                .unwrap();
                let labels = mode
                    .iter()
                    .filter(|d| d.conducting)
                    .map(|d| d.id)
                    .collect::<Vec<_>>();
                (rows, labels, search.visits())
            };
            let (reference, original_labels, original_visits) = solve(mode_search::Seed::Current);
            let (actual, labels, visits) = solve(mode_search::Seed::Neighbor(&hint));
            assert_eq!(labels, conducting);
            assert_eq!(labels, original_labels);
            assert!(actual.iter().eq(reference.iter()));
            if time == 25e-6 {
                assert!(visits < original_visits);
            }
        }
    });
}

#[test]
fn instant_restart_recertifies_the_previous_exact_mode() {
    use super::super::right_limit::instant::{Delegate, TrapezoidalInstant};
    circuit(clamp_buck(0.125), |devices, size| {
        let mut solver = TrapezoidalInstant::default();
        let sample = Sample::step(0.0, 0.0);
        let index = |id| devices.iter().position(|d| d.id == id).unwrap();
        let (diode, switch, inductor) = (index("D1"), index("Q1"), index("L1"));
        for (driven, reason, voltage) in [
            (false, Delegate::InconsistentState, 0.0),
            (true, Delegate::FreeOutput, 5.0),
        ] {
            for expected in [Some(reason), None] {
                devices[switch].driven = driven;
                devices[switch].conducting = false;
                devices[diode].conducting = driven;
                let (right, delegated) = solver
                    .solve(devices, size, sample, None, &mut 0, || {})
                    .unwrap();
                assert_eq!(delegated, expected);
                assert_eq!(devices[diode].conducting, !driven);
                let branch = &devices[inductor];
                assert_eq!(right.values[branch.branch()], 0.125);
                assert_eq!(branch.voltage(&right.values), voltage - 3.0);
                assert_eq!(
                    right.slopes,
                    [(voltage - 3.0) / branch.storage().unwrap().scale]
                );
            }
        }
        // The same incoming labels can need a different return path.
        devices[switch].driven = false;
        devices[switch].conducting = false;
        devices[diode].conducting = false;
        let Kind::Storage(ref mut storage) = devices[inductor].kind else {
            unreachable!()
        };
        storage.state = -0.125;
        let (_, delegated) = solver
            .solve(devices, size, sample, None, &mut 0, || {})
            .unwrap();
        assert_eq!(delegated, Some(Delegate::InconsistentState));
        assert!(devices[switch].conducting);
        assert!(!devices[diode].conducting);
    });
}

#[test]
fn storage_free_replay_checks_the_commanded_resistance() {
    let mut input = diode_bridge();
    input["parts"]["Bias"] =
        json!({"type":"dc","parameters":{"voltage_V":1,"internalResistance_ohm":0}});
    input["parts"]["Load"] = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
    input["nets"]["acMinus"]
        .as_array_mut()
        .unwrap()
        .extend([json!("Bias.n"), json!("Load.n")]);
    input["nets"]["bias"] = json!(["Bias.p", "Load.p"]);
    circuit(input, |devices, size| {
        let mut cache = EventCache::default();
        let mut work = CommutationWork::default();
        for d in devices.iter_mut() {
            d.conducting = matches!(d.id, "D1" | "D3");
        }
        let source = devices.iter().find(|d| d.id == "Bias").unwrap().branch();
        for ohms in [10., 20., 10.] {
            // Model the frozen output of the existing resistance controller.
            devices.iter_mut().find(|d| d.id == "Load").unwrap().kind = Kind::Resistance {
                ohms,
                input: Some(0),
            };
            let group =
                super::event_sequence(devices, size, 0., 0.00051, None, &mut work, &mut cache)
                    .unwrap()
                    .unwrap();
            let root = &group[0];
            assert_eq!(root.left[source], -Q::one() / q(ohms));
            assert_eq!(root.right[source], -1. / ohms);
        }
    });
}

#[test]
fn rotated_harmonic_exit_encloses_first_crossing() {
    let input = json!({
        "version":16,"layout":{},
        "simulation":{"timeStep_s":0.002,"stopTime_s":0.002},
        "parts":{
            "F":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":50,"phase_deg":90}},
            "H":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":100}},
            "D":{"type":"diode","parameters":{}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "G":{"type":"ground","parameters":{}}
        },
        "nets":{"hi":["F.p","D.a"],"load":["D.k","R.p"],"ref":["G.ref","F.n","H.n"],"return":["H.p","R.n"]}
    });
    circuit(input, |devices, size| {
        let index = devices.iter().position(|d| d.id == "D").unwrap();
        devices[index].conducting = true;
        let root = trapezoidal_event(
            devices,
            size,
            0.,
            0.002,
            None,
            &mut Default::default(),
            &mut Default::default(),
            &mut Default::default(),
            &mut RootCache::new(0.002),
        )
        .unwrap();
        let expected = Q::new(1.into(), 600.into());
        assert!(q(root.lo) <= expected && expected <= q(root.hi));
        assert!(root.hi - root.lo <= 0.25e-12);
        assert_eq!(root.branches, [index]);
    });
}
