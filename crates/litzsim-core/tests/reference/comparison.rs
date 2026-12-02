use super::reference::cases::{Case, Trace, checked_reference, relative_floor, waveform_errors};
use litzsim_core::{
    circuit::Document,
    solver::{
        IntegrationMethod,
        IntegrationMethod::{BackwardEuler, Trapezoidal},
        simulate_for_method,
    },
};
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

fn engine(method: IntegrationMethod, case: Case, h: f64) -> Trace {
    let bytes = serde_json::to_vec(&circuit(case, h)).unwrap();
    let doc = Document::from_bytes(&bytes).unwrap();
    let (wave, warnings, _, _) = simulate_for_method(&doc, method, false, |_| false).unwrap();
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

fn assert_observation_window(run: &Trace, stop: f64) {
    assert_eq!(
        run.samples.first().map(|row| row[0]),
        Some(0.),
        "observation start"
    );
    assert_eq!(
        run.samples.last().map(|row| row[0]),
        Some(stop),
        "observation end"
    );
    assert!(
        run.samples.windows(2).all(|rows| rows[0][0] <= rows[1][0]),
        "observation times must be nondecreasing"
    );
}

#[test]
#[should_panic(expected = "observation end")]
fn truncated_half_wave_fails_even_after_extinction() {
    let case = Case::Half;
    let p = case.point();
    let mut run = engine(BackwardEuler, case, p.step);
    run.samples.retain(|row| row[0] <= 0.010);
    assert_eq!(run.samples.last().unwrap()[0], 0.010);
    assert_eq!(run.events.len(), 1);
    assert!(run.events[0] < 0.010);
    assert_observation_window(&run, p.period * p.cycles as f64);
}

fn compare(method: IntegrationMethod, case: Case) {
    let p = case.point();
    let reference = checked_reference(case);
    let expected = reference.events.len();
    let relative_floor = relative_floor(case, &reference);
    let mut history = [[0.; 5]; 3];
    for (level, divisor) in [1., 2., 4.].into_iter().enumerate() {
        let run = engine(method, case, p.step / divisor);
        assert_observation_window(&run, p.period * p.cycles as f64);
        assert_eq!(run.events.len(), expected, "{case:?} {:?}", run.events);
        let mut errors = [0.; 5];
        errors[..4].copy_from_slice(&waveform_errors(case, &run));
        errors[4] = run
            .events
            .iter()
            .zip(&reference.events)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        println!("{method:?} {case:?} h/{} errors {errors:?}", divisor);
        history[level] = errors;
    }

    let mut failures = Vec::new();
    for (j, name) in ["mean", "rms", "peak", "ripple", "extinction"]
        .into_iter()
        .enumerate()
    {
        // The waveform errors are relative. Event errors are in seconds.
        let (floor, finest_limit) = if j == 4 {
            let Some(&last_event) = reference.events.last() else {
                continue;
            };
            (last_event * relative_floor, p.step / 4.)
        } else {
            (relative_floor, 0.01)
        };
        let errors = history.map(|row| row[j]);
        let contracts = errors.windows(2).all(|pair| pair[1] <= 0.75 * pair[0]);
        let at_floor = errors.iter().all(|&error| error <= floor);
        if !errors.iter().all(|x| x.is_finite())
            || errors[2] > finest_limit
            || !(contracts || at_floor)
        {
            failures.push((name, errors, floor, finest_limit));
        }
    }
    assert!(failures.is_empty(), "{case:?} failed {failures:?}");
}
macro_rules! operating_points {
    ($($test:ident => $case:ident),*)=>{$(#[test] fn $test(){compare(BackwardEuler,Case::$case); compare(Trapezoidal,Case::$case);})*};
}
operating_points!(buck_ccm=>BuckCcm,buck_dcm=>BuckDcm,boost_dcm=>Boost,half_wave=>Half,bridge=>Bridge,pfc=>Pfc);
