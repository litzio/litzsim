use super::*;
mod constraints;
mod integrals;
mod limits;
mod review;

fn run(value: Value) -> (Waveform, Vec<Transition>) {
    run_fixture(value, Fixture::Other)
}

fn run_fixture(value: Value, fixture: Fixture) -> (Waveform, Vec<Transition>) {
    paired(
        &Document::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap(),
        true,
        fixture,
    )
}

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|c| c.name == name)
        .unwrap_or_else(|| panic!("{name}"))
}

#[track_caller]
fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} ±{tolerance}"
    );
}

fn stored(side: &Side, name: &str) -> f64 {
    side.storage.iter().find(|(id, _)| id == name).unwrap().1
}

impl Transition {
    fn branch(&self, id: &str) -> usize {
        self.branches.iter().find(|(name, _)| name == id).unwrap().1
    }
    fn current(&self, id: &str) -> f64 {
        let s = self.parallel.as_ref().unwrap();
        let i = s.x[self.branch(id)];
        eprintln!(
            "{id} t={} i={i} KCL={} KVL={} derivative={} ratio={} loops={} cuts={}",
            self.time, s.kcl, s.kvl, s.differentiated, s.ratio, s.loops, s.cuts
        );
        i
    }
}

#[test]
fn held_capacitors_at_closure() {
    // A 1 ps open interval limits 10 MΩ leakage to < 1e-9 of v0.
    for (top, v) in [(true, 0.), (true, -0.7), (true, 96.), (false, 96.)] {
        for h in [40e-9, 10e-9, 2.5e-9, 0.2e-9] {
            let mut c = json!({"version":36,"layout":{},
                "simulation":{"timeStep_s":h,"stopTime_s":h},
                "parts":{
                    "G":{"type":"ground","parameters":{}},
                    "S":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":1e-12},"record":{"current":true}},
                    "C":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":v}}
                },
                "nets":{"x":["C.p","S.p"],"g":["G.ref","C.n","S.n"]}});
            if top {
                c["parts"]["V"] = json!({"type":"dc","parameters":{"voltage_V":96}});
                c["parts"]["T"] = json!({"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":96.-v}});
                c["nets"] = json!({"x":["C.p","S.p","T.n"],"g":["G.ref","C.n","S.n","V.n"],"u":["V.p","T.p"]});
            }
            if h == 40e-9 {
                // #1164 differentiates a consistent DC loop only at startup.
                let pulse = check_initial(c.clone(), v / 1e-5);
                let (q, heat) = match (top, v) {
                    (_, 0.) => (0., 0.),
                    (_, -0.7) => (-1.4, 0.49),
                    (true, _) => (192., 9216.),
                    (false, _) => (96., 4608.),
                };
                integrals::check_windows(pulse, q, heat, 0.);
            }
            let (wave, events) = run_fixture(c, Fixture::Contact);
            let edge = events.iter().find(|e| e.time == 1e-12).unwrap();
            assert!(edge.integral.is_some());
            let initial = v / 1e-5;
            near(
                edge.current("S"),
                initial,
                1e-9_f64.max(1e-8 * initial.abs()),
            );
            assert_eq!(edge.parallel.as_ref().unwrap().loops, usize::from(top));
            assert_ne!(edge.left.modes, edge.right.modes);
            assert_eq!(edge.left.storage, edge.right.storage);
            near(stored(&edge.left, "C"), v, 1e-9_f64.max(1e-8 * v.abs()));
            let failure = &edge.attempts.last().unwrap().failure;
            assert_eq!(failure.is_some(), top);
            if let Some(reason) = failure {
                assert!(reason.starts_with("singular column"));
            }
            let current = column(&wave, "S_A");
            let i = wave.rows().rfind(|r| r[0] == edge.time).unwrap()[current];
            // At t>0 a DC loop still uses d=h/10000. Without T the
            // zero-width solve succeeds and reads the full initial current.
            let expected = v / (1e-5 + if top { h * 1e-4 / 2e-9 } else { 0. });
            near(i, expected, 1e-9_f64.max(1e-8 * expected.abs()));
            for (side, right) in [(&edge.left, false), (&edge.right, true)] {
                for &k in &side.kcl {
                    near(k, 0., 1e-9_f64.max(i.abs() * 1e-8));
                }
                let residual = side.kvl.iter().find(|(id, _)| id == "C").unwrap().1;
                let change = if top && right {
                    -i * h * 1e-4 / 2e-9
                } else {
                    0.
                };
                near(residual, change, 1e-8 * v.abs().max(1.));
            }
        }
    }
}

fn check_initial(mut circuit: Value, expected: f64) -> Pulse {
    circuit["parts"]["S"]["parameters"] = json!({"initiallyClosed":1,"switchTime_s":1.});
    let (wave, events) = run_fixture(circuit, Fixture::Contact);
    let initial = &events[0];
    near(
        initial.current("S"),
        expected,
        1e-9_f64.max(1e-8 * expected.abs()),
    );
    assert_eq!(initial.time, 0.);
    assert!(initial.attempts.last().unwrap().failure.is_none());
    near(
        wave.rows().next().unwrap()[column(&wave, "S_A")],
        expected,
        1e-9_f64.max(1e-8 * expected.abs()),
    );
    initial.pulse.unwrap()
}

#[test]
fn initial_feed_and_charge_sharing_currents() {
    // At zero width the inductor holds the 2 A input. Only the initial
    // currents belong here, not the subsequent redistribution or heat.
    let mut c = json!({"version":36,"layout":{},
        "simulation":{"timeStep_s":40e-9,"stopTime_s":40e-9},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "S":{"type":"timedSwitch","record":{"current":true}},
            "C":{"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":2e-9,"initialVoltage_V":2e-5}},
            "L":{"type":"inductor","parameters":{"inductance_H":1e-3,"initialCurrent_A":2}}
        },
        "nets":{"x":["C.p","S.p","L.n"],"g":["G.ref","C.n","S.n","L.p"]}});
    integrals::check_windows(check_initial(c.clone(), 2.), 0., 0., 2.);
    c["parts"].as_object_mut().unwrap().remove("L");
    c["parts"]["C"]["parameters"] = json!({"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":4});
    c["parts"]["T"] = json!({"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":3e-9,"initialVoltage_V":0}});
    c["nets"] = json!({"x":["C.p","S.p"],"y":["T.p","S.n"],"g":["G.ref","C.n","T.n"]});
    integrals::check_windows(check_initial(c, 400_000.), 3., 6., 0.);
}

#[test]
fn obc_switching_rows() {
    // Short base in #1116, not the 61.715345 ms event of the 180 ms run.
    // 설계 문서의 값은 #1165 이전 측정. Vf RMS 12.07984 A, 하드 평균/RMS −113.192/2898.47 A.
    for (case, stop, peak) in [
        ("base", 0.0004, 20.9676),
        ("vf", 0.0004, 357.62915),
        ("hard", 0.0005, -121927.50),
    ] {
        let mut c: Value = serde_json::from_str(include_str!(
            "../../../../../../examples/obc-switch.litzsim"
        ))
        .unwrap();
        c["simulation"]["stopTime_s"] = json!(stop);
        c["simulation"]
            .as_object_mut()
            .unwrap()
            .remove("outputStep_s");
        if case == "vf" {
            let mut count = 0;
            for sub in c["subcircuits"].as_object_mut().unwrap().values_mut() {
                for part in sub["parts"].as_object_mut().unwrap().values_mut() {
                    if part["type"] == "nmos" {
                        part["parameters"]["bodyDiodeForwardVoltage_V"] = json!(0.7);
                        count += 1;
                    }
                }
            }
            assert_eq!(count, 8);
        } else if case == "hard" {
            c["subcircuits"]["CLLC"]["parts"]["PWM"]["parameters"]["deadTime_s"] = json!(20e-9);
        }
        let (wave, events) = run_fixture(c, Fixture::Obc);
        let name = "X2/Dah_A";
        let i = column(&wave, name);
        let row = wave
            .rows()
            .max_by(|a, b| a[i].abs().total_cmp(&b[i].abs()))
            .unwrap();
        let start = if case == "hard" { 0. } else { 0.0002 };
        let stats = wave.measure(&[name.into()], start, stop).unwrap();
        let s = &stats.channels[0];
        eprintln!("{case} {} {} {:?} {:?}", row[0], row[i], s.average, s.rms);
        if case == "hard" {
            near(row[i], peak, 2.);
            near(s.average.unwrap(), -114.0503, 0.01);
            near(s.rms.unwrap(), 2910.0971, 0.1);
        } else {
            near(row[i].abs(), peak, 0.1);
            near(
                s.rms.unwrap(),
                if case == "base" { 8.55874 } else { 12.10848 },
                0.02,
            );
        }
        if case == "base" {
            // Count the natural Dah turn-ons independently of gate edges.
            let dah = events[0]
                .left
                .switches
                .iter()
                .position(|id| id == "X2/QAh")
                .unwrap();
            let e = events
                .iter()
                .find(|e| !e.left.modes[dah].1 && e.right.modes[dah].1)
                .unwrap();
            let left = wave.rows().find(|r| r[0] == e.time).unwrap();
            integrals::obc(e, left, &wave);
            let v = left[column(&wave, "X2/VdsAh_V")];
            eprintln!(
                "base v={v} old={}",
                wave.rows().rfind(|r| r[0] == e.time).unwrap()[i]
            );
            near(
                e.current("X2/Dah"),
                -v / 1e-5,
                1e-9_f64.max(1e-8 * (v / 1e-5).abs()),
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|e| !e.left.modes[dah].1 && e.right.modes[dah].1)
                    .count(),
                40
            );
            near(
                wave.rows().map(|r| r[i]).fold(f64::NEG_INFINITY, f64::max),
                17.13,
                0.1,
            );
            continue;
        }
        let (at, v, j) = if case == "vf" {
            (57.033728e-6, -0.70009371, -9.37060)
        } else {
            (498.595276e-6, 245.10494, -15.30598)
        };
        near(row[0], at, 1e-11);
        let edge = events.iter().find(|e| e.time == row[0]).unwrap();
        let q = edge
            .left
            .switches
            .iter()
            .position(|id| id == "X2/QAh")
            .unwrap();
        assert!(!edge.left.modes[q].0 && edge.right.modes[q].0);
        if case == "vf" {
            assert_eq!(edge.left.switches[q + 1], "X2/QAh");
            assert!(edge.left.modes[q + 1].1);
            // The first candidate still conducts through the body diode.
            assert!(edge.attempts[0].modes[q].0 && edge.attempts[0].modes[q + 1].1);
            assert!(!edge.right.modes[q + 1].1);
        }
        assert_ne!(edge.left.modes, edge.right.modes);
        assert!(edge.attempts.last().unwrap().failure.is_some());
        let left = wave.rows().find(|r| r[0] == edge.time).unwrap();
        if case == "vf" {
            assert_eq!(edge.pulse.unwrap_err(), Unsupported::ChannelAndDiode);
            assert!(edge.integral.is_none());
        } else {
            integrals::obc(edge, left, &wave);
        }
        let u = -left[column(&wave, "X2/VdsAh_V")];
        let expected = if case == "vf" {
            (2. * u - 0.7) / 1e-5
        } else {
            u / 1e-5
        };
        near(
            edge.current("X2/Dah"),
            expected,
            1e-9_f64.max(1e-8 * expected.abs()),
        );
        if case == "vf" {
            assert!(edge.parallel.as_ref().unwrap().modes[q + 1].1);
        }
        near(left[column(&wave, "X2/VdsAh_V")], v, 1e-5);
        near(row[column(&wave, "X2/I1_A")], j, 1e-5);
    }
}

#[test]
fn boost_extinction_and_output_charge() {
    for (h, delay_ps, nc, ma, amps) in [
        (40e-9, 0.000625014, 0.257354, -0.543517, 3.69205),
        (10e-9, 0.000625014, 0.257362, -0.543534, 3.698405),
        (2.5e-9, 0.000625014, 0.257363, -0.543536, 3.704442),
    ] {
        let mut c: Value =
            serde_json::from_str(include_str!("../../../../../../examples/boost-dcm.litzsim"))
                .unwrap();
        c.as_object_mut().unwrap().remove("routes");
        c["simulation"] = json!({"timeStep_s":h,"stopTime_s":200e-6});
        c["variables"]["D"] = json!(0.5);
        c["variables"]["Rload"] = json!(50);
        c["variables"]["L"] = json!(1e-4);
        c["variables"]["Vinit"] = json!(96);
        c["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1);
        c["parts"]["Cs"] = json!({"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-9,"initialVoltage_V":0}});
        for id in ["Cs", "C1", "Q1", "D1"] {
            c["parts"][id]["record"] = json!({"current":true,"voltage":true});
        }
        for (net, pin) in [("ground", "Cs.n"), ("sw", "Cs.p")] {
            c["nets"][net].as_array_mut().unwrap().push(json!(pin));
        }
        let (wave, events) = run_fixture(c, Fixture::Boost);
        let k = events
            .iter()
            .position(|e| (e.time - 10e-6).abs() < 1e-18)
            .unwrap();
        let (on, off) = (&events[k], &events[k + 1]);
        assert_eq!(on.pulse.unwrap_err(), Unsupported::MultipleModes);
        assert!(on.integral.is_none());
        let delay = (off.time - on.time) * 1e12;
        let charge = (stored(&on.right, "C1") - stored(&off.left, "C1")) * 1e4;
        let diode = wave.rows().find(|r| r[0] == off.time).unwrap()[column(&wave, "D1_A")] * 1e-6;
        let later = events
            .iter()
            .find(|e| (e.time - 150e-6).abs() < 1e-18)
            .unwrap();
        let l = stored(&later.left, "L1");
        eprintln!("boost {h} {delay} {charge} {diode} {l}");
        near(delay, delay_ps, 1e-6);
        near(charge, nc, 0.001);
        near(diode, ma, 0.001);
        near(l, amps, 1e-5);
        let d = off.left.switches.iter().position(|id| id == "D1").unwrap();
        assert!(on.right.modes[d].1 && off.left.modes[d].1 && !off.right.modes[d].1);
        assert!(on.attempts.last().unwrap().failure.is_none());
    }
}
