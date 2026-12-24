//! Engine-facing fixture boundary. The reference modules use signed physical
//! inductances directly and never serialize a device or import the solver.
use crate::reference_solver::acceptance::assert_window;
use litzsim_core::{
    circuit::{Document, IntegrationMethod},
    solver::{simulate, simulate_with_warnings},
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
}

struct Circuit {
    doc: Value,
}

impl Circuit {
    fn new(h: f64, stop: f64) -> Self {
        let mut circuit = Self {
            doc: json!({"version":19, "layout":{}, "parts":{}, "nets":{},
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
}

fn cllc_document(method: IntegrationMethod, h: f64, stop: f64) -> Circuit {
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../../examples/reference/cllc.litzsim")).unwrap();
    doc["simulation"]["timeStep_s"] = json!(h);
    doc["simulation"]["stopTime_s"] = json!(stop);
    doc["simulation"]["integrationMethod"] = json!(method);
    Circuit { doc }
}

#[test]
fn default_cllc_receiver_reverses_in_each_dead_time() {
    // The receiver check of `run` for the trapezoidal CLLC, on the default
    // kernel: the differential receiver voltage changes sign once inside
    // each of the four dead times, alternating from the start.
    use crate::reference_solver::reference::cllc::{DEAD, HALF, STOP};
    for h in [10e-9, 5e-9, 2.5e-9] {
        let c = cllc_document(IntegrationMethod::Trapezoidal, h, STOP);
        let doc = Document::from_bytes(&serde_json::to_vec(&c.doc).unwrap()).unwrap();
        let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
        assert!(warnings.is_empty(), "h={h}: {warnings:?}");
        crate::reference_solver::acceptance::assert_window(wave.rows().map(|row| row[0]), STOP);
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

const METHODS: [IntegrationMethod; 2] = [
    IntegrationMethod::BackwardEuler,
    IntegrationMethod::Trapezoidal,
];

fn load_and_meter(c: &mut Circuit) {
    c.meter("I1", "ammeter", "source", "dot1");
    c.meter("I2", "ammeter", "load", "dot2");
    c.meter("V1", "voltmeter", "dot1", "g");
    c.meter("V2", "voltmeter", "dot2", "g");
    c.resistance("R", "load", "g", 2.0);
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
    use crate::reference_solver::acceptance::{passes, roundoff};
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
