//! Engine-facing fixture boundary. The reference modules use signed physical
//! inductances directly and never serialize a device or import the solver.
use crate::acceptance::assert_window;
use litzsim_core::{
    circuit::{Document, Error},
    solver::{
        IntegrationMethod, simulate, simulate_exact, simulate_for_method, simulate_with_warnings,
    },
    waves::Waveform,
};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
pub enum Fixture {
    Lc(f64),
    LcBe(f64),
    Open,
    ForcedOpen,
    Clamped,
    Series(f64),
    Forward,
    Floating(f64),
    Cllc(IntegrationMethod),
    MissedZvs,
    MissedZvsTurnOn,
}

struct Circuit {
    doc: Value,
}

impl Circuit {
    fn new(h: f64, stop: f64) -> Self {
        let mut circuit = Self {
            doc: json!({"version":16, "layout":{}, "parts":{}, "nets":{},
                "simulation":{"timeStep_s":h,"stopTime_s":stop}}),
        };
        circuit.part("G", "ground", json!({}), &[("ref", "g")]);
        circuit
    }

    fn part(&mut self, id: &str, kind: &str, parameters: Value, pins: &[(&str, &str)]) {
        self.doc["parts"][id] = json!({"type":kind, "parameters":parameters});
        for &(pin, net) in pins {
            let terminals = &mut self.doc["nets"][net];
            if terminals.is_null() {
                *terminals = json!([]);
            }
            terminals
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{id}.{pin}")));
        }
    }

    fn dc(&mut self, id: &str, p: &str, n: &str, v: f64, r: f64) {
        self.part(
            id,
            "dc",
            json!({"voltage_V":v,"internalResistance_ohm":r}),
            &[("p", p), ("n", n)],
        );
    }

    fn sine(&mut self, id: &str, p: &str, n: &str, v: f64, f: f64) {
        self.part(
            id,
            "sine",
            json!({"amplitude_V":v,"frequency_Hz":f}),
            &[("p", p), ("n", n)],
        );
    }

    fn resistance(&mut self, id: &str, p: &str, n: &str, r: f64) {
        self.part(
            id,
            "resistor",
            json!({"resistance_ohm":r}),
            &[("p", p), ("n", n)],
        );
    }

    fn l(&mut self, id: &str, p: &str, n: &str, l: f64, i: f64) {
        self.part(
            id,
            "inductor",
            json!({"inductance_H":l,"initialCurrent_A":i}),
            &[("p", p), ("n", n)],
        );
    }

    fn c(&mut self, id: &str, p: &str, n: &str, c: f64, v: f64, r: f64) {
        self.part(
            id,
            "capacitor",
            json!({"capacitance_F":c,"initialVoltage_V":v,"esr_ohm":r}),
            &[("p", p), ("n", n)],
        );
    }

    fn meter(&mut self, id: &str, kind: &str, p: &str, n: &str) {
        self.part(id, kind, json!({}), &[("p", p), ("n", n)]);
    }

    fn diode(&mut self, id: &str, a: &str, k: &str) {
        self.part(id, "diode", json!({}), &[("a", a), ("k", k)]);
        self.doc["parts"][id]["record"]["current"] = json!(true);
    }

    fn switch(&mut self, id: &str, p: &str, n: &str, at: f64, closed: bool) {
        self.part(
            id,
            "timedSwitch",
            json!({"initiallyClosed":u8::from(closed),"switchTime_s":at}),
            &[("p", p), ("n", n)],
        );
    }

    fn transformer(&mut self, ratio: f64, [p1, n1, p2, n2]: [&str; 4]) {
        self.part(
            "T1",
            "idealTransformer",
            json!({"turnsRatio":ratio}),
            &[("p1", p1), ("n1", n1), ("p2", p2), ("n2", n2)],
        );
    }

    fn windings(&mut self, l: [f64; 2], m: f64, initial: [f64; 2]) {
        for (j, (meter, a, b, leak, inner, end)) in [
            ("I1", "P1", "X1", "L1", "T1P", "N1"),
            ("I2", "P2", "X2", "L2", "T2P", "N2"),
        ]
        .into_iter()
        .enumerate()
        {
            self.meter(meter, "ammeter", a, b);
            let n = if m == 0. { end } else { inner };
            self.l(leak, b, n, l[j] - m.abs(), initial[j]);
        }
        self.meter("V1", "voltmeter", "P1", "N1");
        self.meter("V2", "voltmeter", "P2", "N2");
        if m != 0. {
            self.l(
                "Lm",
                "T1P",
                "N1",
                m.abs(),
                initial[0] + m.signum() * initial[1],
            );
            let [p2, n2] = if m.is_sign_positive() {
                ["T2P", "N2"]
            } else {
                ["N2", "T2P"]
            };
            self.transformer(1., ["T1P", "N1", p2, n2]);
        }
    }
}

fn document(fixture: Fixture, h: f64, stop: f64) -> Circuit {
    use crate::reference::{cllc, coupled::*};
    if let Fixture::Cllc(method) = fixture {
        let mut doc: Value =
            serde_json::from_str(include_str!("../../../../examples/reference/cllc.litzsim"))
                .unwrap();
        doc["simulation"]["timeStep_s"] = json!(h);
        doc["simulation"]["stopTime_s"] = json!(stop);
        doc["simulation"]["integrationMethod"] = json!(method);
        return Circuit { doc };
    }
    let mut c = Circuit::new(h, stop);
    match fixture {
        Fixture::Lc(m) | Fixture::LcBe(m) => {
            c.windings([PAIR.l1, PAIR.l2], m, [0.; 2]);
            c.c("C1", "P1", "N1", CAP, 1., 0.);
            c.c("C2", "P2", "N2", CAP, 0., 0.);
            c.doc["nets"]["N1"]
                .as_array_mut()
                .unwrap()
                .push(json!("G.ref"));
            c.doc["nets"].as_object_mut().unwrap().remove("g");
            if m == 0. {
                c.meter("Reference2", "ammeter", "N2", "N1");
            }
        }
        Fixture::Open | Fixture::Clamped | Fixture::ForcedOpen => {
            let initial = if matches!(fixture, Fixture::Open) {
                [0.2, 0.]
            } else {
                [0., -0.2]
            };
            c.windings([PAIR.l1, PAIR.l2], PAIR.mutual, initial);
            c.dc("Drive", "P1", "g", 12., 0.);
            c.meter("Return1", "ammeter", "N1", "g");
            c.meter("Return2", "ammeter", "N2", "g");
            if !matches!(fixture, Fixture::Open) {
                c.switch("S_cut", "P2", "N2", OPEN_EDGE, true);
            }
            if matches!(fixture, Fixture::Clamped) {
                c.dc("Clamp", "rail", "N2", 3., 0.);
                c.diode("D", "P2", "rail");
            }
        }
        Fixture::Series(sign) => {
            c.windings([PAIR.l1, PAIR.l2], PAIR.mutual, [0.2, sign * 0.2]);
            let (join, end) = if sign > 0. {
                ("P2", "N2")
            } else {
                ("N2", "P2")
            };
            c.meter("Join", "ammeter", "N1", join);
            c.meter("Return", "ammeter", end, "g");
            c.dc("Drive", "P1", "g", 12., 0.);
        }
        Fixture::Forward => {
            c.windings([PAIR.l1, PAIR.l2], PAIR.mutual, [0.; 2]);
            c.dc("Pos", "hi", "g", 12., 0.);
            c.dc("Neg", "lo", "g", -12., 0.);
            c.switch("S_pos_on", "hi", "source", 200e-6, false);
            c.switch("S_pos_off", "hi", "source", 100e-6, true);
            c.switch("S_neg_on", "lo", "branch", 100e-6, false);
            c.switch("S_neg_off", "branch", "source", 200e-6, true);
            c.meter("DriveI", "ammeter", "source", "P1");
            c.meter("Return1", "ammeter", "N1", "g");
            c.meter("Return2", "ammeter", "N2", "g");
            c.dc("Clamp", "rail", "N2", 3., 0.);
            c.diode("D", "P2", "rail");
        }
        Fixture::Floating(sign) => {
            c.windings([PAIR.l1, PAIR.l2], PAIR.mutual, [0.; 2]);
            // Measure the return lead. Each pole then has the same weight
            // in the open receiver's minimum-norm common-mode reference.
            c.doc["nets"]["P2"]
                .as_array_mut()
                .unwrap()
                .retain(|p| p != "I2.p");
            c.doc["nets"]["P2"]
                .as_array_mut()
                .unwrap()
                .push(json!("L2.p"));
            c.doc["nets"].as_object_mut().unwrap().remove("X2");
            c.doc["nets"]["T2N"] = json!(["I2.p", "T1.n2"]);
            c.doc["nets"]["N2"]
                .as_array_mut()
                .unwrap()
                .push(json!("I2.n"));
            c.doc["nets"]["N2"]
                .as_array_mut()
                .unwrap()
                .retain(|p| p != "T1.n2");
            c.sine("Drive", "P1", "g", sign * 1000., 1000.);
            c.meter("Return", "ammeter", "N1", "g");
            c.dc("BatteryPlus", "bp", "g", cllc::BUS / 2., 0.);
            c.dc("BatteryMinus", "bn", "g", -cllc::BUS / 2., 0.);
            receiver(&mut c, "P2", "N2");
        }
        Fixture::Cllc(_) => unreachable!(),
        Fixture::MissedZvs | Fixture::MissedZvsTurnOn => {
            missed_fixture(&mut c, matches!(fixture, Fixture::MissedZvsTurnOn))
        }
    }
    c
}

fn receiver(c: &mut Circuit, a: &str, b: &str) {
    c.diode("DAp", a, "bp");
    c.diode("DBp", b, "bp");
    c.diode("DnA", "bn", a);
    c.diode("DnB", "bn", b);
    c.meter("Vab", "voltmeter", a, b);
}

fn mosfet(c: &mut Circuit, label: &str, d: &str, s: &str, gate: &str, oss: f64, initial: f64) {
    let branch = format!("q{label}");
    c.part(
        &format!("Q{label}"),
        "nmos",
        json!({}),
        &[("d", d), ("s", &branch), ("g", gate)],
    );
    let body = format!("D{}", label.to_ascii_lowercase());
    c.meter(&body, "ammeter", s, &branch);
    c.meter(&format!("Vds{label}"), "voltmeter", d, s);
    c.c(&format!("C{label}"), d, s, oss, initial, 0.);
}

fn missed_fixture(c: &mut Circuit, turn_on: bool) {
    c.windings([10e-3; 2], 5e-3, [0.1, 0.]);
    c.dc("Bus", "bus", "g", 482., 0.);
    c.meter("Return", "ammeter", "P1", "g");
    c.meter("Leg", "ammeter", "N1", "leg");
    c.c("Clower", "leg", "g", 100e-12, 0., 0.);
    c.part(
        "Command",
        "step",
        json!({"before":0.,"after":1.,"stepTime_s":if turn_on {
        crate::reference::cllc::MISSED_GATE
    } else {1.}}),
        &[("out", "command")],
    );
    c.part(
        "Threshold",
        "constant",
        json!({"value":0.5}),
        &[("out", "threshold")],
    );
    c.part(
        "Cmp",
        "comparator",
        json!({}),
        &[("plus", "command"), ("minus", "threshold"), ("out", "gate")],
    );
    mosfet(c, "Upper", "bus", "leg", "gate", 100e-12, 482.);
}

pub fn run(fixture: Fixture, h: f64, stop: f64) -> Result<Waveform, Error> {
    let mut c = document(fixture, h, stop);
    if matches!(fixture, Fixture::LcBe(_)) {
        c.doc["simulation"]["integrationMethod"] = json!("backwardEuler");
    }
    let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
    let audit = matches!(fixture, Fixture::Cllc(_));
    let mut progress = 0.;
    let (wave, warnings, _, report) = simulate_exact(&doc, audit, |at| {
        if audit && at >= progress {
            eprintln!("{fixture:?} h={h}: reached {at} s");
            progress += 1e-6;
        }
        false
    })?;
    if audit {
        assert_audit(report.as_ref().expect("CLLC audit"));
    }
    if let Some(report) =
        report.filter(|_| matches!(fixture, Fixture::Cllc(IntegrationMethod::Trapezoidal)))
    {
        assert_eq!(report.commutation.natural_events, 8);
        let column = wave
            .channels()
            .iter()
            .position(|c| c.name == "Vab_V")
            .unwrap();
        let mut previous = None;
        let mut reversals = Vec::new();
        for row in wave.rows() {
            let sign = row[column].signum();
            if let Some((at, prior)) = previous
                && sign != prior
            {
                assert_eq!(at, row[0], "receiver reversal needs both boundary sides");
                reversals.push((at, sign));
            }
            previous = Some((row[0], sign));
        }
        assert_eq!(reversals.len(), 4);
        for (half, &(at, sign)) in reversals.iter().enumerate() {
            let start = half as f64 * crate::reference::cllc::HALF;
            assert!(at >= start && at < start + crate::reference::cllc::DEAD);
            assert_eq!(sign, if half % 2 == 0 { -1.0 } else { 1.0 });
        }
        eprintln!(
            "{fixture:?} h={h}: {} transitions, eta {:?}",
            report.commutation.natural_events,
            report.linear_residual.maximum.as_ref().map(|r| r.eta)
        );
    }
    assert!(warnings.is_empty(), "{fixture:?}: {warnings:?}");
    Ok(wave)
}

pub fn observe<const N: usize>(
    fixture: Fixture,
    h: f64,
    stop: f64,
    names: [&str; N],
) -> Vec<(f64, [f64; N])> {
    let wave = run(fixture, h, stop).unwrap();
    assert_window(wave.rows().map(|r| r[0]), stop);
    let cols = names.map(|name| {
        wave.channels()
            .iter()
            .position(|c| c.name == name)
            .unwrap_or_else(|| panic!("{fixture:?}: missing {name}"))
    });
    wave.rows()
        .map(|r| {
            let values = cols.map(|j| r[j]);
            assert!(
                values.iter().all(|v| v.is_finite()),
                "{fixture:?} at {}",
                r[0]
            );
            (r[0], values)
        })
        .collect()
}

#[test]
fn default_cllc_receiver_reverses_in_each_dead_time() {
    // The receiver check of `run` for the trapezoidal CLLC, on the default
    // kernel: the differential receiver voltage changes sign once inside
    // each of the four dead times, alternating from the start.
    use crate::reference::cllc::{DEAD, HALF, STOP};
    for h in [10e-9, 5e-9, 2.5e-9] {
        let c = document(Fixture::Cllc(IntegrationMethod::Trapezoidal), h, STOP);
        let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
        let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
        assert!(warnings.is_empty(), "h={h}: {warnings:?}");
        crate::acceptance::assert_window(wave.rows().map(|row| row[0]), STOP);
        let column = wave
            .channels()
            .iter()
            .position(|c| c.name == "Vab_V")
            .unwrap();
        let mut previous = None;
        let mut reversals = Vec::new();
        for row in wave.rows() {
            let sign = row[column].signum();
            if previous.is_some_and(|prior| sign != prior) {
                reversals.push((row[0], sign));
            }
            previous = Some(sign);
        }
        assert_eq!(reversals.len(), 4, "h={h}: {reversals:?}");
        for (half, &(at, sign)) in reversals.iter().enumerate() {
            let start = half as f64 * HALF;
            assert!(at >= start && at < start + DEAD, "h={h}: {at:e} s");
            assert_eq!(sign, if half % 2 == 0 { -1.0 } else { 1.0 });
        }
        eprintln!("CLLC receiver h={h}: reversals {reversals:?}");
    }
}

#[test]
fn transformer_tap_current_sharing() {
    for instrument_secondary in [false, true] {
        let mut c = Circuit::new(1e-6, 4e-6);
        c.dc("A_drive", "a", "g", 1.0, 1.0);
        c.dc("P_drive", "p", "g", -2.0, 1.0);
        c.meter("Tap", "ammeter", "a", "x");
        c.meter("Primary", "ammeter", "p", "dot1");
        if instrument_secondary {
            c.meter("Secondary", "ammeter", "x", "dot2");
        }
        c.meter("PrimaryV", "voltmeter", "dot1", "g");
        c.meter(
            "SecondaryV",
            "voltmeter",
            if instrument_secondary { "dot2" } else { "x" },
            "g",
        );
        c.diode("D1", "x", "g");
        c.diode("D2", "g", "a");
        let p2 = if instrument_secondary { "dot2" } else { "x" };
        c.transformer(1.0, ["dot1", "g", p2, "g"]);
        let document = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
        for method in METHODS {
            let result = simulate_for_method(&document, method, true, |_| false);
            let error = result.err().expect("tap must produce no waveform");
            assert_eq!(error.code, "nonUniqueCircuit");
            assert_eq!(error.target_id.as_deref(), Some("T1"));
            assert!(error.message.contains("at 0 s"), "{error}");
            for id in ["T1", "Tap", "D1", "D2"] {
                assert!(error.message.contains(id), "{error}");
            }
        }
    }
}

const METHODS: [IntegrationMethod; 2] = [
    IntegrationMethod::BackwardEuler,
    IntegrationMethod::Trapezoidal,
];

fn assert_audit(a: &litzsim_core::solver::Audit) {
    assert_eq!(a.linear_residual.unmeasured_rows, 0);
    assert!(a.linear_residual.maximum.as_ref().unwrap().eta <= 1e-12);
    if let Some(event) = &a.event_step_residual {
        for rows in [&event.natural, &event.comparator, &event.short_endpoint] {
            assert_eq!(rows.violations, 0);
            assert_eq!(rows.rows.unmeasured_rows, 0);
            assert!(rows.rows.maximum.as_ref().is_none_or(|r| r.eta <= 1e-12));
        }
    }
    assert!(
        a.commutation.unresolved_intervals.is_empty(),
        "{:?}",
        a.commutation.unresolved_intervals
    );
    assert_eq!(a.commutation.unverified_endpoints, 0);
    for margin in [
        &a.commutation.conducting_current,
        &a.commutation.blocking_voltage,
    ] {
        assert!(
            margin.minimum.as_ref().is_none_or(|m| m.value >= 0.),
            "{margin:?}"
        );
    }
    for jump in [&a.max_inductor_current_jump, &a.max_capacitor_voltage_jump] {
        assert!(jump.as_ref().is_none_or(|m| m.value == 0.), "{jump:?}");
    }
}

fn load_and_meter(c: &mut Circuit) {
    c.meter("I1", "ammeter", "source", "dot1");
    c.meter("I2", "ammeter", "load", "dot2");
    c.meter("V1", "voltmeter", "dot1", "g");
    c.meter("V2", "voltmeter", "dot2", "g");
    c.resistance("R", "load", "g", 2.0);
}

fn meters(c: &Circuit, method: IntegrationMethod) -> (Waveform, litzsim_core::solver::Audit) {
    let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
    let (wave, _, _, audit) = simulate_for_method(&doc, method, true, |_| false).unwrap();
    (wave, audit.unwrap())
}

fn power(v1: f64, i1: f64, v2: f64, i2: f64) {
    let (p1, p2) = (v1 * i1, v2 * i2);
    assert!(
        (p1 + p2).abs() <= 16. * f64::EPSILON * (p1.abs() + p2.abs()),
        "{p1}, {p2}"
    );
}

fn ratio_fixture(reverse: bool) -> Circuit {
    let mut c = Circuit::new(1e-6, 4e-6);
    load_and_meter(&mut c);
    c.dc("Drive", "source", "g", 12., 1.);
    let [p2, n2] = if reverse {
        ["g", "dot2"]
    } else {
        ["dot2", "g"]
    };
    c.transformer(1.5, ["dot1", "g", p2, n2]);
    c
}

#[test]
fn transformer_ratio_polarity_and_power() {
    for method in METHODS {
        for reverse in [false, true] {
            let mut c = ratio_fixture(reverse);
            c.doc["simulation"]["integrationMethod"] = json!(method);
            let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
            let wave = simulate(&doc, || false).unwrap();
            for row in wave.rows() {
                let [_, i1, i2, v1, v2] = row else {
                    unreachable!()
                };
                let sign = if reverse { -1. } else { 1. };
                assert!((i1 - 12. / 5.5).abs() <= 1e-14);
                assert!((i2 + sign * 1.5 * i1).abs() <= 1e-14);
                assert!((v1 - sign * 1.5 * v2).abs() <= 1e-14);
                power(*v1, *i1, *v2, *i2);
            }
        }
    }
}

#[test]
fn exact_transformer_ratio_audit() {
    for method in METHODS {
        for reverse in [false, true] {
            let (_, audit) = meters(&ratio_fixture(reverse), method);
            assert_audit(&audit);
        }
    }
}

fn reflected_rl_fixture(h: f64, stop: f64, edge: f64) -> Circuit {
    let mut c = Circuit::new(h, stop);
    c.dc("Pos", "pos", "g", 12., 0.);
    c.dc("Neg", "neg", "g", -12., 0.);
    c.switch("Spos", "pos", "source", edge, true);
    c.switch("Sneg", "neg", "source", edge, false);
    c.l("L1", "source", "dot1", 10e-6, 0.25);
    c.l("L2", "diode", "dot2", 20e-6, -0.375);
    c.doc["parts"]["L1"]["record"]["current"] = json!(true);
    c.doc["parts"]["L2"]["record"]["current"] = json!(true);
    c.meter("V1", "voltmeter", "dot1", "g");
    c.meter("V2", "voltmeter", "dot2", "g");
    c.diode("D", "diode", "load");
    c.resistance("R", "load", "g", 2.);
    c.transformer(1.5, ["dot1", "g", "dot2", "g"]);
    c
}

#[test]
fn reflected_rl_converges() {
    use crate::acceptance::{passes, roundoff};
    let edge = 10e-6;
    let stop = 50e-6;
    let tau = 55e-6 / 4.5;
    let a = 12. / 4.5;
    let charging = |t: f64| a + (0.25 - a) * (-t / tau).exp();
    let ie = charging(edge);
    let extinction = edge + tau * (ie / a).ln_1p();
    for method in METHODS {
        let errors = [1e-6, 0.5e-6, 0.25e-6].map(|h| {
            let mut c = reflected_rl_fixture(h, stop, edge);
            c.doc["simulation"]["integrationMethod"] = json!(method);
            let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
            let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_window(wave.rows().map(|r| r[0]), stop);
            let mut errors = [0_f64; 2];
            let mut zero = None;
            for row in wave.rows() {
                let &[t, d, j1, j2, v1, v2] = row else {
                    unreachable!()
                };
                let expected = if t <= edge {
                    charging(t)
                } else {
                    (-a + (ie + a) * (-(t - edge) / tau).exp()).max(0.)
                };
                errors[0] = errors[0].max((j1 - expected).abs());
                errors[1] = errors[1].max((-j2 / 1.5 - expected).abs());
                assert!((d + j2).abs() <= 1e-12 * (1.5 * a));
                let (p1, p2) = (v1 * j1, v2 * j2);
                assert!(
                    (p1 + p2).abs() <= 1e-12 * (p1.abs() + p2.abs()),
                    "{p1:e}, {p2:e}"
                );
                if d <= 0. {
                    zero.get_or_insert(t);
                }
            }
            [errors[0], errors[1], (zero.unwrap() - extinction).abs()]
        });
        eprintln!("{method:?} reflected RL {errors:?}");
        for (j, (scale, limit)) in [(1., 0.01), (1., 0.01), (stop, 0.25e-6)]
            .into_iter()
            .enumerate()
        {
            assert!(passes(errors.map(|v| v[j]), roundoff(205) * scale, limit));
        }
    }
}

#[test]
fn exact_reflected_rl_audit_certifies_one_natural_event() {
    for method in METHODS {
        for h in [1e-6, 0.5e-6, 0.25e-6] {
            let c = reflected_rl_fixture(h, 50e-6, 10e-6);
            let (_, audit) = meters(&c, method);
            assert_audit(&audit);
            assert_eq!(audit.commutation.natural_events, 1);
        }
    }
}

#[test]
fn transformer_rejects_unsupported_connections() {
    for method in METHODS {
        for case in [
            "parallel source",
            "double open",
            "double open after edge",
            "voltage loop",
            "held current cut",
            "held capacitor loop",
        ] {
            let mut c = Circuit::new(1e-6, 5e-6);
            c.meter("V1", "voltmeter", "dot1", "g");
            c.meter("V2", "voltmeter", "dot2", "g");
            c.transformer(1.5, ["dot1", "g", "dot2", "g"]);
            let ids = match case {
                "parallel source" => {
                    c.dc("Ideal", "g", "dot1", 0., 0.);
                    c.resistance("Load", "dot2", "g", 2.);
                    ["Ideal", "p1/n1"]
                }
                "double open" => {
                    c.switch("S1", "dot1", "g", 10e-6, false);
                    c.switch("S2", "dot2", "g", 10e-6, false);
                    ["S1", "S2"]
                }
                "double open after edge" => {
                    c.dc("Drive", "source", "g", 12., 1.);
                    c.resistance("Load", "load", "g", 2.);
                    c.switch("S1", "source", "dot1", 2e-6, true);
                    c.switch("S2", "load", "dot2", 2e-6, true);
                    ["S1", "S2"]
                }
                "voltage loop" => {
                    c.meter("Join", "ammeter", "dot1", "dot2");
                    c.switch("Clamp", "dot2", "g", 10e-6, true);
                    ["Join", "Clamp"]
                }
                "held current cut" => {
                    c.l("L1", "g", "dot1", 10e-6, 0.25);
                    c.l("L2", "g", "dot2", 20e-6, 0.125);
                    ["L1", "L2"]
                }
                "held capacitor loop" => {
                    c.c("C1", "dot1", "g", 1e-6, 1.5, 0.);
                    c.c("C2", "dot2", "g", 1e-6, 1., 0.);
                    ["C1", "C2"]
                }
                _ => unreachable!(),
            };
            let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
            let error = simulate_for_method(&doc, method, true, |_| false)
                .err()
                .expect(case);
            let message = error.to_string();
            assert!(message.contains("T1"), "{case}: {error}");
            if case == "double open after edge" {
                assert!(message.contains("at 0.000002 s"), "{error}");
            }
            for id in ids {
                assert!(message.contains(id), "{case}: {error}");
            }
        }
    }
}

#[test]
fn zero_current_clamp_delegates_the_interval() {
    for method in METHODS {
        let mut c = Circuit::new(1e-6, 750.5e-6);
        c.dc("Offset", "offset", "g", 99.9999, 1.);
        c.sine("Sine", "primary", "offset", 100., 1000.);
        c.resistance("Load", "secondary", "return", 1.);
        c.dc("Rail", "low", "g", -100., 0.);
        c.diode("Upper", "secondary", "g");
        c.diode("Lower", "low", "secondary");
        c.meter("P2", "voltmeter", "secondary", "g");
        c.transformer(1., ["primary", "g", "secondary", "return"]);
        let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
        let result = simulate_for_method(&doc, method, true, |_| false);
        match result {
            Ok((wave, _, _, audit)) => {
                let col = wave
                    .channels()
                    .iter()
                    .position(|ch| ch.name == "P2_V")
                    .unwrap();
                let audit = audit.unwrap();
                if audit.commutation.unresolved_intervals.is_empty() {
                    let at_min = wave
                        .rows()
                        .find(|row| (row[0] - 750e-6).abs() < 1e-16)
                        .unwrap();
                    assert!((at_min[col] + 25e-6).abs() < 1e-12);
                    assert_eq!(audit.commutation.natural_events, 2);
                }
            }
            Err(error) => {
                let message = error.to_string();
                for evidence in ["T1", "Upper", "Lower", " s"] {
                    assert!(message.contains(evidence), "{error}");
                }
            }
        }
    }
}
