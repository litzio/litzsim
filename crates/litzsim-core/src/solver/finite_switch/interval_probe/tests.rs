use super::*;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Data {
    edges: Vec<(f64, String)>,
    inspected: Vec<(f64, f64, bool)>,
    peak: f64,
    clock_bits: Vec<u64>,
    reservation: Option<f64>,
}

impl Trace {
    // Fixture notation in order.json: initial right mode, then changes in
    // microseconds. Digits are diode indices, b the second diode in an arm,
    // B the boost diode, Q the driven channel, q the passive body.
    pub(in super::super) fn boundary(
        &mut self,
        events: &Events,
        e: &Electrical,
        control: f64,
        switched: bool,
    ) {
        let time = events.time;
        self.data.clock_bits.extend([
            time.to_bits(),
            events.tick,
            u64::from(events.on_grid),
            control.to_bits(),
            u64::from(events.boundary.closes()),
            u64::from(switched),
        ]);
        self.data
            .clock_bits
            .extend(e.restart_until.iter().map(|t| t.to_bits()));
        if !switched {
            return;
        }
        let devices = &e.devices;
        let mut on = Vec::new();
        for d in devices {
            match d.kind {
                Kind::Nmos(_) if d.driven => on.push("Q"),
                Kind::Nmos(_) if d.conducting => on.push("q"),
                Kind::Diode(_) if d.conducting => on.push(if d.id == "D" {
                    "D"
                } else {
                    d.id.trim_start_matches('D')
                }),
                _ => (),
            }
        }
        on.sort_unstable();
        let mode = if on.is_empty() {
            "-".into()
        } else {
            on.concat()
        };
        if self.data.edges.last().is_none_or(|(_, m)| *m != mode) {
            self.data.edges.push((time * 1e6, mode));
        }
    }
}

impl Data {
    pub(super) fn record(&mut self, r: Record) {
        let c = r.comparison.expect("probe solve");
        assert!(c.through <= r.target);
        for path in c.paths {
            assert!(c.through <= path.valid);
            for (_, lo, hi) in path.brackets {
                if let (Some((t, m)), Some((u, n))) = (lo, hi) {
                    assert!(t < u && m >= MARGIN_FLOOR && n < MARGIN_FLOOR);
                }
            }
        }
        if r.causes[1] && same_clock_time(r.reservation, 250e-6) {
            self.reservation = Some(r.target);
        }
        self.peak = self.peak.max(c.score);
        self.inspected
            .push((r.start, r.endpoint.unwrap_or(r.target), c.suspect));
    }
}

fn circuit(name: &str, h: f64) -> Value {
    let mut doc = match name {
        "half" => json!({
            "version":36,"layout":{},
            "parts":{
                "G":{"type":"ground","parameters":{}},
                "A":{"type":"sine","parameters":{"amplitude_V":325,"frequency_Hz":50,"phase_deg":0,"internalResistance_ohm":0}},
                "D":{"type":"diode","parameters":{"forwardVoltage_V":0},"record":{"current":true}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":100}},
                "C":{"type":"capacitor","parameters":{"capacitance_F":470e-6,"esr_ohm":0,"initialVoltage_V":0},"record":{"voltage":true}}
            },
            "nets":{"g":["G.ref","A.n","R.n","C.n"],"a":["A.p","D.a"],"r":["D.k","R.p","C.p"]},
            "simulation":{"stopTime_s":0.02}
        }),
        "direct" | "meter" | "r" | "tx" | "asym" | "series" => bridge(name),
        _ => {
            let (l, phase, duty) = match name {
                "original" => (2.4e-6, 298, 0.43),
                "one" => (1e-6, 298, 0.43),
                "late" => (1.5e-6, 319, 0.55),
                "early" => (0.5e-6, 298, 0.31),
                "low" => (0.5e-6, 267, 0.55),
                "high" => (1.5e-6, 267, 0.31),
                _ => panic!("{name}"),
            };
            let mut v: Value = serde_json::from_str(include_str!(
                "../../../../../../examples/bridge-boost.litzsim"
            ))
            .unwrap();
            v["parts"]["LB"]["parameters"]["inductance_H"] = json!(l);
            v["parts"]["VAC"]["parameters"] =
                json!({"amplitude_V":100,"frequency_Hz":10000,"phase_deg":phase});
            v["parts"]["PWM"]["parameters"]["duty"] = json!(duty);
            for id in ["D1", "D2", "D3", "D4", "DB", "QB"] {
                v["parts"][id]["record"] = json!({"voltage":true,"current":true});
            }
            v["simulation"]["stopTime_s"] = json!(if name == "original" { 360e-6 } else { 100e-6 });
            v
        }
    };
    doc["simulation"]["timeStep_s"] = json!(h);
    doc
}

fn bridge(name: &str) -> Value {
    let series = name == "series";
    let mut v = json!({
        "version":36,"layout":{},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"sine","parameters":{"amplitude_V":39,"frequency_Hz":6118,"phase_deg":0,"internalResistance_ohm":0}},
            "L":{"type":"inductor","parameters":{"inductance_H":1.115e-6,"initialCurrent_A":0}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":0.762}}
        },
        "nets":{"g":["G.ref","V.n","D2.a","D3.k"],"v":["V.p","L.p"],"a":["L.n","D1.a","D4.k"],
            "plus":["R.p","D1.k","D2.k"],"minus":["R.n","D3.a","D4.a"]},
        "simulation":{"stopTime_s":130.8e-6}
    });
    if name != "direct" {
        v["nets"]["l"] = json!(["L.n", "X.p"]);
        v["nets"]["a"][0] = json!("X.n");
        v["parts"]["X"] = match name {
            "tx" => {
                v["nets"]["g"] = json!(["G.ref", "V.n", "X.n1"]);
                v["nets"]["b"] = json!(["X.n2", "D2.a", "D3.k"]);
                v["nets"]["l"][1] = json!("X.p1");
                v["nets"]["a"][0] = json!("X.p2");
                json!({"type":"idealTransformer","parameters":{"turnsRatio":1}})
            }
            "meter" => json!({"type":"ammeter","parameters":{}}),
            _ => {
                json!({"type":"resistor","parameters":{"resistance_ohm":if series{0.028}else{0.001}}})
            }
        };
    }
    if series {
        v["parts"]["V"]["parameters"]["amplitude_V"] = json!(47.58);
        v["parts"]["V"]["parameters"]["frequency_Hz"] = json!(2384);
        v["parts"]["L"]["parameters"]["inductance_H"] = json!(1.968e-6);
        v["parts"]["L"]["record"] = json!({"voltage":true,"current":true});
        v["parts"]["R"]["parameters"]["resistance_ohm"] = json!(6.24);
        v["simulation"]["stopTime_s"] = json!(210e-6);
    }
    for (j, vf) in [0.695, 0.72, 0.925, 0.375].into_iter().enumerate() {
        let id = format!("D{}", j + 1);
        let drop = if series {
            vf
        } else if name == "asym" && j == 2 {
            3.51
        } else {
            3.5
        };
        let diode = json!({"type":"diode","parameters":{"forwardVoltage_V":drop},"record":{"current":true,"voltage":true}});
        if series {
            for net in v["nets"].as_object_mut().unwrap().values_mut() {
                for pin in net.as_array_mut().unwrap() {
                    if *pin == format!("{id}.k") {
                        *pin = json!(format!("{id}b.k"));
                    }
                }
            }
            v["nets"][format!("m{id}")] = json!([format!("{id}.k"), format!("{id}b.a")]);
            v["parts"][format!("{id}b")] = diode.clone();
        }
        v["parts"][id] = diode;
    }
    v
}

fn run(v: &Value, trace: Option<&mut Trace>, until: f64) -> Result<ResultWave, Error> {
    let doc = Document::from_bytes(&serde_json::to_vec(v).unwrap()).unwrap();
    let state = initial(doc.numeric(), None).unwrap();
    advance(state, None, None, None, &mut None, |t| t >= until, trace).map(finish)
}

#[test]
fn fine_event_order_and_times() {
    let references: BTreeMap<String, Vec<(f64, String)>> =
        serde_json::from_str(include_str!("order.json")).unwrap();
    for (name, expected) in references {
        let h = match name.as_str() {
            "half" => 1e-6,
            "series" => 7.8125e-9,
            "direct" | "meter" | "r" | "tx" | "asym" => 3.27e-9,
            _ => 3.125e-9,
        };
        let mut t = Trace {
            enabled: false,
            data: Data::default(),
        };
        run(&circuit(&name, h), Some(&mut t), f64::INFINITY).unwrap();
        assert_eq!(
            t.data.edges.len(),
            expected.len(),
            "{name}: {:?}",
            t.data.edges
        );
        for ((time, mode), (at, on)) in t.data.edges.iter().zip(expected) {
            assert_eq!(mode, &on, "{name} at {time} us");
            assert!((time - at).abs() < 1e-6, "{name} {time} vs {at} us");
        }
    }
}

#[test]
fn turn_off_overshoot_does_not_reverse_the_rectifier() {
    // With turn-offs located only to h/1000 the reversed inductor current
    // through Roff stopped "one" and 60 us (forwardRootResidual), dropped
    // events at 250 ns, and also put 388 V across a junction at 890 ns.
    let references: BTreeMap<String, Vec<(f64, String)>> =
        serde_json::from_str(include_str!("order.json")).unwrap();
    let mut failures = Vec::new();
    for (name, h) in [
        ("one", 370e-9),
        ("original", 250e-9),
        ("original", 890e-9),
        ("original", 60e-6), // #1240
    ] {
        let input = circuit(name, h);
        let mut t = Trace {
            enabled: false,
            data: Data::default(),
        };
        let (wave, warnings, _) = match run(&input, Some(&mut t), f64::INFINITY) {
            Ok(result) => result,
            Err(error) => {
                failures.push(format!("{name} h={h}: {}", error.message));
                continue;
            }
        };
        assert_eq!(wave.last_time(), input["simulation"]["stopTime_s"].as_f64());

        let coarse = h > 1e-6;
        assert_eq!(warnings.iter().any(|w| w.code == "coarseTimeStep"), coarse);
        let modes = |edges: &[(f64, String)]| {
            let mut modes: Vec<_> = edges.iter().map(|(_, mode)| mode.clone()).collect();
            if coarse {
                // 60 us steps over the two short blocking intervals. The
                // order of the remaining conducting modes must still hold.
                modes.retain(|mode| mode != "-");
                modes.dedup();
            }
            modes
        };
        if modes(&t.data.edges) != modes(&references[name]) {
            failures.push(format!("{name} h={h}: order {:?}", t.data.edges));
        }

        // Vf is zero, so a blocking junction sees at most the source peak or
        // the output. Two 0.25 V turn-on budgets and the on-state drops
        // (three 10 uohm junctions below 1 kA) stay within 1 V.
        let column = |name: &str| wave.channels().iter().position(|c| c.name == name).unwrap();
        let junctions = ["D1_V", "D2_V", "D3_V", "D4_V", "DB_V", "QB_V"].map(column);
        let output = column("CO_V");
        let excess = wave
            .rows()
            .flat_map(|row| junctions.map(|i| row[i].abs() - row[output].max(100.)))
            .fold(f64::NEG_INFINITY, f64::max);
        if excess > 1. {
            failures.push(format!("{name} h={h}: junction {excess} V above its bound"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn local_evidence_at_counterexamples() {
    // Inspect the interval containing the fine event, not any early flag.
    // Do not spend the rest of the test replaying 120,000 chatter edges.
    for (name, h, us) in [
        ("original", 50e-6, 39.752798),
        ("original", 60e-6, 39.752798),
        ("original", 70e-6, 39.752798),
        ("one", 370e-9, 78.648411),
        ("late", 730e-9, 46.044456),
        ("early", 100e-9, 22.148863),
        ("half", 0.02, 5215.253),
        ("half", 0.01, 5215.253),
        ("direct", 327e-9, 78.48557),
        ("meter", 327e-9, 78.48557),
        ("r", 327e-9, 78.483678),
        ("tx", 327e-9, 78.48557),
        ("asym", 327e-9, 78.476886),
        ("series", 1e-6, 205.495892),
    ] {
        let mut t = Trace {
            enabled: true,
            data: Data::default(),
        };
        let at = us * 1e-6;
        let outcome = run(&circuit(name, h), Some(&mut t), at);
        assert_eq!(outcome.err().unwrap().code, "simulationCanceled", "{name}");
        let &(start, end, flag) = t.data.inspected.last().unwrap();
        assert!(start < at && end >= at, "{name}");
        // These controls have the fine turn-off order. An earlier turn-on
        // flag must not count as a local turn-off hit.
        let expected = !matches!(name, "direct" | "meter" | "r" | "tx");
        assert_eq!(flag, expected, "{name} h={h}: {start}..{end}");
    }
}

#[test]
fn experimental_split_regressions() {
    // 2.5 ns internal end just before PWM, and three extra single-diode
    // modes seen with BOTH 5 and 2.5 ns caps. No such caps are applied here.
    // Extra D1 before D1+D4 (us), in order below:
    // 329.304554 / 329.304669, 44.676196 / 44.676303, 35.022818 / 35.022879.
    for (name, h, us, allow_early_residual) in [
        ("original", 120e-9, 250., false),
        ("original", 1420e-9, 329.304783, true),
        ("low", 370e-9, 44.676408, false),
        ("high", 730e-9, 35.02294, true),
    ] {
        let mut t = Trace {
            enabled: true,
            data: Data::default(),
        };
        let outcome = run(&circuit(name, h), Some(&mut t), f64::INFINITY);
        let at = us * 1e-6;
        let here = t
            .data
            .inspected
            .iter()
            .find(|&&(s, e, _)| s < at && at <= e);
        if h == 120e-9 {
            assert!(same_clock_time(0.000249999999999999734, 250e-6));
            assert_eq!(t.data.reservation, Some(250e-6));
        }
        match here {
            Some(&(_, _, flag)) => assert!(!flag, "{name}: previously missed, review new evidence"),
            None if allow_early_residual => {
                let error = outcome
                    .err()
                    .expect("missing interval without a solver error");
                assert_eq!(error.code, "simulationFailed", "{name}");
                assert_eq!(error.reason, Some("forwardRootResidual"), "{name}");
                assert!(t.data.inspected.last().unwrap().1 < at, "{name}");
            }
            None => panic!("{name} h={h}: did not reach {us} us"),
        }
    }
}

#[test]
fn two_half_steps_use_the_midpoint_history() {
    let mut rc: Value =
        serde_json::from_str(include_str!("../../../../../../examples/rc.litzsim")).unwrap();
    rc["parts"]["C1"]["parameters"]["esr_ohm"] = json!(0.);
    rc["simulation"] = json!({"timeStep_s":0.001,"stopTime_s":0.001});
    let mut trace = Trace {
        enabled: true,
        data: Data::default(),
    };
    run(&rc, Some(&mut trace), f64::INFINITY).unwrap();
    // h=RC. The start restarts with two BE stages per step. A whole step
    // leaves (2/3)^2 of the initial voltage gap, two half steps (4/5)^4.
    // Neither creates a junction.
    let whole = 5e-6 * (1. - (2_f64 / 3.).powi(2));
    let split = 5e-6 * (1. - (4_f64 / 5.).powi(4));
    let expected = (split - whole) / (1e-12 + 1e-3 * split);
    assert!((trace.data.peak - expected).abs() < 1e-9);
    assert_eq!(trace.data.inspected, [(0., 0.001, false)]);
}

#[test]
fn probe_preserves_wave_file_and_run_metadata() {
    for v in [
        circuit("half", 0.02),
        circuit("original", 120e-9),
        serde_json::from_str(include_str!(
            "../../../../../../examples/buck-dual-loop.litzsim"
        ))
        .unwrap(),
    ] {
        let mut baseline = Trace {
            enabled: false,
            data: Data::default(),
        };
        let mut trace = Trace {
            enabled: true,
            data: Data::default(),
        };
        let (off, w, i) = run(&v, Some(&mut baseline), f64::INFINITY).unwrap();
        let (on, w2, i2) = run(&v, Some(&mut trace), f64::INFINITY).unwrap();
        assert_eq!(json!([w, i]), json!([w2, i2]));
        assert_eq!(baseline.data.edges, trace.data.edges);
        assert!(baseline.data.clock_bits == trace.data.clock_bits);
        assert!(baseline.data.inspected.is_empty() && trace.data.peak > 0.);
        let bytes = |wave: &Waveform| {
            let path =
                std::env::temp_dir().join(format!("interval-{}.litzwave", std::process::id()));
            crate::waves::write(&path, wave).unwrap();
            let b = std::fs::read(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            b
        };
        assert!(bytes(&off) == bytes(&on));
    }
}
