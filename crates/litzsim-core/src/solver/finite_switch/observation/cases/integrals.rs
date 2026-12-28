use super::*;
use interval::Integral;

#[track_caller]
fn check(got: Integral, q: f64, heat: f64) {
    near(got.charge, q, 1e-18_f64.max(q.abs() * 1e-6));
    near(got.heat, heat, 1e-18_f64.max(heat.abs() * 1e-6));
}

fn split(pulse: Pulse, at: f64, end: f64, whole: Integral) {
    let a = pulse.integrate(0., at);
    let b = pulse.integrate(at, end);
    check(
        Integral {
            charge: a.charge + b.charge,
            heat: a.heat + b.heat,
        },
        whole.charge,
        whole.heat,
    );
}

// Hand values are excess charge in nC and transient-square heat in nJ.
// The fed equilibrium also has ordinary current and Joule heat.
pub(super) fn check_windows(pulse: Pulse, nc: f64, nj: f64, j: f64) {
    let tau = match nc {
        96. => 10e-15,
        3. => 7.5e-15,
        _ => 20e-15,
    };
    near(pulse.tau(), tau, 1e-24);
    for w in [40e-9, 10e-9, 2.5e-9, 0.2e-9, tau / 10.] {
        let fraction = |k: f64| 1. - (-k * w / tau).exp();
        let q = nc * 1e-9 * fraction(1.) + j * w;
        let heat = nj * 1e-9 * fraction(2.) + 1e-5 * j * j * w;
        let integral = pulse.integrate(0., w);
        eprintln!("window {nc} {w:e} {integral:?} vs {q:e} {heat:e}");
        check(integral, q, heat);
        split(pulse, tau.min(w / 2.), w, integral);
    }
}

// Independently step C dU/dt = J - U/R from the left voltage and held L1.
// Explicit midpoint for voltage, trapezoids for signed current and power.
pub(super) fn obc(edge: &Transition, left: &[f64], wave: &Waveform) {
    let p = edge.pulse.unwrap();
    let (w, actual) = edge.integral.unwrap();
    assert!(edge.boundary_width.unwrap() >= w);
    near(w, 4e-13, 1e-24);
    let j = -stored(&edge.left, "X2/L1");
    let mut u = -left[column(wave, "X2/VdsAh_V")];
    let r = 1e-5;
    let c = 2e-9;
    let rate = |u: f64| (j - u / r) / c;
    near(p.voltage_slope(), rate(u), 1e-8 * rate(u).abs());
    let n = 81920;
    let dt = w / n as f64;
    let (mut q, mut heat) = (0., 0.);
    for _ in 0..n {
        let next = u + dt * rate(u + 0.5 * dt * rate(u));
        q += dt * (u + next) / (2. * r);
        heat += dt * (u * u + next * next) / (2. * r);
        u = next;
    }
    eprintln!("OBC {} {p:?} {actual:?} vs {q:e} {heat:e}", edge.time);
    check(actual, q, heat);
    split(p, p.tau(), w, actual);
}

#[test]
fn storage_grid_does_not_change_the_window() {
    let mut c = json!({"version":36,"layout":{},
        "simulation":{"timeStep_s":1e-9,"stopTime_s":12e-9},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "S":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":2e-9},"record":{"current":true}},
            "C":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":96}}
        },
        "nets":{"x":["C.p","S.p"],"g":["G.ref","C.n","S.n"]}});
    let mut rows = vec![];
    let mut reference: Option<Integral> = None;
    for output in [None, Some(2e-9), Some(3e-9)] {
        if let Some(step) = output {
            c["simulation"]["outputStep_s"] = json!(step);
        }
        let (wave, events) = run_fixture(c.clone(), Fixture::Contact);
        assert_eq!(wave.rows().any(|r| r[0] == 2e-9), output != Some(3e-9));
        rows.push(wave.row_count());
        let edge = events.iter().find(|e| e.time == 2e-9).unwrap();
        let (w, got) = edge.integral.unwrap();
        near(w, 2e-13, 1e-24);
        let first = reference.get_or_insert(got);
        check(got, first.charge, first.heat);
        check(got, 96e-9, 4.608e-6);
    }
    assert!(rows[0] > rows[1] && rows[1] > rows[2]);
}

#[test]
fn unrelated_switch_cuts_the_discharge_before_the_next_grid() {
    // Stretch tau to 1 ns so that the independent event lies well inside
    // the transient and is resolvable by the product clock.
    let c = json!({"version":36,"layout":{},
        "simulation":{"timeStep_s":1e-9,"stopTime_s":4e-9},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "S":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":2e-9},"record":{"current":true}},
            "C":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-4,"initialVoltage_V":96}},
            "B":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":2.375e-9}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1}},
            "V":{"type":"dc","parameters":{"voltage_V":1}}
        },
        "nets":{"x":["C.p","S.p"],"y":["B.p","R.n"],"u":["R.p","V.p"],"g":["G.ref","C.n","S.n","B.n","V.n"]}});
    let (_, events) = run_fixture(c, Fixture::Contact);
    let edge = events.iter().find(|e| e.time == 2e-9).unwrap();
    let pulse = edge.pulse.unwrap();
    let (cut, first) = edge.integral.unwrap();
    assert_eq!(edge.boundary_width, Some(cut));
    near(cut, 0.375e-9, 1e-23);
    let second = pulse.integrate(cut, 1e-9);
    let whole = pulse.integrate(0., 1e-9);
    check(
        Integral {
            charge: first.charge + second.charge,
            heat: first.heat + second.heat,
        },
        whole.charge,
        whole.heat,
    );
}

#[test]
fn a_ramp_corner_cannot_be_assumed_to_be_a_switch_event() {
    // The ramp ends inside the first grid interval. Its start slope alone
    // cannot justify integrating the contact as a constant-input mode.
    let c = json!({"version":36,"layout":{},
        "simulation":{"timeStep_s":1e-6,"stopTime_s":2e-6},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "S":{"type":"timedSwitch","parameters":{"initiallyClosed":1,"switchTime_s":1.0},"record":{"current":true}},
            "C":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":1}},
            "I":{"type":"signalCurrent","parameters":{}},
            "U":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":2e6,"finalValue":1}}
        },
        "nets":{"x":["C.p","S.p","I.n"],"g":["G.ref","C.n","S.n","I.p"],"u":["U.out","I.in"]}});
    let (_, events) = run_fixture(c, Fixture::Contact);
    let edge = &events[0];
    assert_eq!(
        edge.pulse.unwrap_err(),
        Unsupported::UntrackedSourceBoundary
    );
    assert!(edge.integral.is_none());
}

// Non-grounded return. Observe RI, whose current is fixed by the source
// branch. Never use the homogeneous completion for a loop-current derivative.
pub(super) fn transformer(edge: &Transition, ratio: f64) {
    let s = edge.parallel.as_ref().unwrap();
    let source = edge.branch("V");
    let initial = -s.x[source];
    let steady = 100. / (10.01 + 10. * ratio * ratio);
    let tau = (initial - steady) / s.slope[source];
    let w = edge.boundary_width.unwrap().min(10e-9);
    let got = Integral::exponential(steady, initial - steady, tau, 10., w);

    // Independent secondary-side Thevenin reduction. At t=0 both C
    // voltages vanish. The secondary sees 10 ohms in parallel with
    // 10.01/r² and the primary capacitance reflected by r².
    let r2 = ratio * ratio;
    let expected_tau = 1e-9 * (1. + r2) / (0.1 + r2 / 10.01);
    near(tau, expected_tau, 1e-8 * expected_tau);
    let dv = s.equations.branch_rate(edge.branch("CS"), &s.x);
    near(
        dv,
        100. * ratio / (10.01 * 1e-9 * (1. + r2)),
        1e-8 * dv.abs(),
    );
    let dt = w / 4096.;
    let (mut q, mut heat) = (0., 0.);
    for k in 0..4096 {
        let t = (k as f64 + 0.5) * dt;
        let secondary = 10. * ratio * steady * (1. - (-t / expected_tau).exp());
        let i = (100. - ratio * secondary) / 10.01;
        q += i * dt;
        heat += 10. * i * i * dt;
    }
    eprintln!("RI ratio={ratio} w={w:e} tau={tau:e} {got:?} vs {q:e} {heat:e}");
    check(got, q, heat);
}

// For this fixture only, the source is a direct piecewise-linear ramp.
// Higher source derivatives vanish inside each segment. The capacitor
// current follows C*V', while the series path has no free loop tangent.
fn driven_segment(edge: &Transition) -> (Integral, f64) {
    let s = edge.parallel.as_ref().unwrap();
    let w = edge.boundary_width.unwrap();
    assert!(s.modes[0].0);
    let k = edge.branch("Q");
    let path = Integral::affine(s.x[k], s.slope[k], 10. + SWITCH_ON_OHMS, w);
    let rate = s.equations.branch_rate(edge.branch("V"), &s.x);
    near(s.x[edge.branch("C")], 1e-4 * rate, 1e-9);
    (path, w * s.x[edge.branch("C")])
}

pub(super) fn plateau(edge: &Transition, h: f64) {
    let (got, capacitor_charge) = driven_segment(edge);
    let w = edge.boundary_width.unwrap();
    near(w, h.min(1e-6), 1e-17);
    let q = 48. * w / 10.00001;
    eprintln!("plateau h={h:e} w={w:e} {got:?} cap={capacitor_charge:e}");
    check(got, q, 48. * q);
    near(capacitor_charge, 0., 1e-18);
}

#[test]
fn ramp_corner_clips_the_window_even_without_a_gate_edge() {
    let mut circuit = review::driven(1e-6);
    circuit["simulation"]["stopTime_s"] = json!(2e-6);
    circuit["parts"]["U"]["parameters"]["finalValue"] = json!(0.005);
    let (_, events) = run(circuit);
    let start = &events[0];
    let (got, capacitor_charge) = driven_segment(start);
    near(start.boundary_width.unwrap(), 0.5e-6, 1e-18);
    assert!(!events.iter().any(|e| same_clock_time(e.time, 0.5e-6)));
    let q = 0.005 * 0.5e-6 / (2. * 10.00001);
    check(got, q, 0.005_f64.powi(2) * 0.5e-6 / (3. * 10.00001));
    near(capacitor_charge, 1e-4 * 0.005, 1e-18);
}

#[test]
fn uncertain_rank_leaves_no_interval_at_closure() {
    // Capacitor A and transformer B constrain the same two nodes in the
    // voltage basis. Rows (1,-1) and (1,-r) nearly coincide. R keeps
    // the product circuit grounded even when the rank check declines.
    // The independent RC would otherwise yield a nonzero integral.
    for r in [2., 1. + 1e-13] {
        let c = json!({"version":36,"layout":{},
            "simulation":{"timeStep_s":1e-9,"stopTime_s":3e-9},
            "parts":{
                "G":{"type":"ground","parameters":{}},
                "A":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":0}},
                "B":{"type":"idealTransformer","parameters":{"turnsRatio":r}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
                "S":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":1e-9},"record":{"current":true}},
                "C":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":96}}
            },
            "nets":{"a":["A.p","B.p1","R.p"],"b":["A.n","B.p2"],
                "x":["C.p","S.p"],"g":["G.ref","C.n","S.n","R.n","B.n1","B.n2"]}});
        let (_, events) = run_fixture(c, Fixture::Contact);
        let edge = events.iter().find(|e| e.time == 1e-9).unwrap();
        assert!(edge.boundary_width.unwrap() > 0.);
        if r == 2. {
            check(edge.integral.unwrap().1, 96e-9, 4.608e-6);
        } else {
            let reason = consistent::Failure::UncertainRank;
            assert_eq!(edge.parallel.as_ref().unwrap_err(), &reason);
            assert_eq!(edge.pulse.unwrap_err(), Unsupported::Initialization(reason));
            assert!(edge.integral.is_none());
        }
    }
}
