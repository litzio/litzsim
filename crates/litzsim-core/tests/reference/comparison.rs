use super::reference::cases::{Case, Trace, checked_reference, metrics};
use litzsim_core::{circuit::Document, solver::simulate_with_audit};
use serde_json::{Value, json};
fn circuit(case: Case, h: f64) -> Value {
    let p = case.point();
    let part = |kind: &str, parameters: Value| json!({"type":kind,"parameters":parameters});
    let mut d = json!({"version":5,"layout":{},"parts":{},"nets":{},
        "simulation":{"timeStep_s":h,"stopTime_s":p.period*p.cycles as f64}});
    let parts = &mut d["parts"];
    parts["G"] = part("ground", json!({}));
    parts["L"] = part(
        "inductor",
        json!({"inductance_H":p.l,"initialCurrent_A":p.current}),
    );
    parts["L"]["record"] = json!({"current":true});
    parts["C"] = part(
        "capacitor",
        json!({"capacitance_F":p.c,"initialVoltage_V":p.voltage,"esr_ohm":p.esr}),
    );
    parts["C"]["record"] = json!({"voltage":true});
    parts["R"] = part("resistor", json!({"resistance_ohm":p.r}));
    parts["V"] = if case.ac() {
        part(
            "sine",
            json!({"amplitude_V":p.supply,"frequency_Hz":50,"internalResistance_ohm":p.series}),
        )
    } else {
        part("dc", json!({"voltage_V":p.supply}))
    };
    if !case.rectifier() {
        parts["Q"] = part("nmos", json!({}));
        parts["P"] = part("pwm", json!({"frequency_Hz":1./p.period,"duty":0.5}));
    }
    // Directed device terminals mapped to named electrical nodes.
    let mut nodes = vec![
        ("G.ref", "g"),
        ("C.n", "g"),
        ("R.n", "g"),
        ("C.p", "out"),
        ("R.p", "out"),
    ];
    let mut diode = |id: &str| {
        parts[id] = part("diode", json!({}));
    };
    if matches!(case, Case::Bridge | Case::Pfc) {
        for id in ["A", "B", "F", "H"] {
            diode(id);
        }
        nodes.extend([
            ("V.p", "ac"),
            ("V.n", "other"),
            ("A.a", "ac"),
            ("A.k", "in"),
            ("B.a", "other"),
            ("B.k", "in"),
            ("F.k", "ac"),
            ("F.a", "g"),
            ("H.k", "other"),
            ("H.a", "g"),
        ]);
    } else {
        nodes.extend([("V.n", "g"), ("V.p", "in")]);
    }
    if case == Case::Half {
        diode("D");
        nodes.extend([("D.a", "in"), ("D.k", "sw"), ("L.p", "sw"), ("L.n", "out")]);
    } else if case == Case::Bridge {
        nodes.extend([("L.p", "in"), ("L.n", "out")]);
    } else {
        diode("D");
        nodes.extend([("P.out", "gate"), ("Q.g", "gate")]);
        if case.buck() {
            nodes.extend([
                ("Q.d", "in"),
                ("Q.s", "sw"),
                ("D.a", "g"),
                ("D.k", "sw"),
                ("L.p", "sw"),
                ("L.n", "out"),
            ]);
        } else {
            nodes.extend([
                ("L.p", "in"),
                ("L.n", "sw"),
                ("Q.d", "sw"),
                ("Q.s", "g"),
                ("D.a", "sw"),
                ("D.k", "out"),
            ]);
        }
    }
    let mut nets = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (terminal, node) in nodes {
        nets.entry(node).or_default().push(terminal);
    }
    d["nets"] = json!(nets);
    d
}

fn engine(case: Case, h: f64) -> Trace {
    let bytes = serde_json::to_vec(&circuit(case, h)).unwrap();
    let doc = Document::from_bytes(&bytes).unwrap();
    let (wave, warnings, _, _) = simulate_with_audit(&doc, false, |_| false).unwrap();
    assert!(warnings.is_empty(), "{case:?} {warnings:?}");
    let [i, v] =
        ["L_A", "C_V"].map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
    let samples: Vec<_> = wave.rows().map(|r| [r[0], r[i], r[v]]).collect();
    // A blocked interval has zero inductor current. Use the first
    // nonpositive sample that follows positive conduction.
    let events = samples
        .windows(2)
        .filter(|w| w[0][1] > 0. && w[1][1] <= 0.)
        .map(|w| w[1][0])
        .collect();
    Trace { samples, events }
}

fn compare(case: Case) {
    let p = case.point();
    let reference = checked_reference(case);
    let expected = reference.events.len();
    let truth = metrics(&reference);
    let mut previous = [f64::INFINITY; 5];
    let mut failures = Vec::new();
    for divisor in [1., 2., 4.] {
        let run = engine(case, p.step / divisor);
        assert_eq!(run.events.len(), expected, "{case:?} {:?}", run.events);
        let actual = metrics(&run);
        let mut errors = [0.; 5];
        for j in 0..4 {
            errors[j] = (actual[j] - truth[j]).abs() / truth[j].abs();
        }
        errors[4] = run
            .events
            .iter()
            .zip(&reference.events)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        println!("{case:?} h/{} errors {errors:?}", divisor);
        for j in 0..4 {
            if errors[j] >= previous[j]
                || !errors[j].is_finite()
                || (divisor == 4. && errors[j] > 0.01)
            {
                failures.push((divisor, ["mean", "rms", "peak", "ripple"][j], errors[j]));
            }
        }
        if expected > 0 {
            if errors[4] >= previous[4] || (divisor == 4. && errors[4] > p.step / 4.) {
                failures.push((divisor, "extinction", errors[4]));
            }
        }
        previous = errors;
    }
    assert!(failures.is_empty(), "{case:?} failed {failures:?}");
}
macro_rules! operating_points {
    ($($test:ident => $case:ident),*)=>{$(#[test] fn $test(){compare(Case::$case);})*};
}
operating_points!(buck_ccm=>BuckCcm,buck_dcm=>BuckDcm,boost_dcm=>Boost,half_wave=>Half,bridge=>Bridge,pfc=>Pfc);
