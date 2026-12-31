use litzsim_core::{circuit::Document, solver::simulate, waves::Waveform};
mod example_observables;
mod time_response;

#[test]
fn default_kernel_finishes_every_example() {
    example_observables::check();
}

#[test]
fn periodic_event_limit_checks_resolved_grid_before_the_first_step() {
    use serde_json::{Value, json};
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/obc-fast.litzsim")).unwrap();
    input["simulation"]["stopTime_s"] = json!(4e-6);
    input["parts"]["X1"]["parameters"]["f_grid"] = json!(1e30);
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let error = simulate(&doc, || panic!("entered time loop"))
        .err()
        .unwrap();
    assert_eq!(error.code, "invalidCircuit");
    assert_eq!(error.target_id.as_deref(), Some("X1/Grid"));
    assert_eq!(error.reason, Some("periodicEventLimitExceeded"));
    assert_eq!(error.actual.as_ref().unwrap()["events"], 4e24);
    assert_eq!(error.expected, Some(json!(1e9)));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/X1~1Grid/parameters/frequency_Hz")
    );
    for detail in [
        "1e30",
        "4e-6",
        "4e24",
        "Lower the frequency. If you set the stop time, you can also shorten it.",
    ] {
        assert!(error.message.contains(detail), "{}", error.message);
    }
    input["parts"]["X1"]["parameters"]["f_grid"] = json!(2e10);
    assert_eq!(run_value(&input).rows().last().unwrap()[0], 4e-6);
}

#[test]
fn periodic_event_limit_is_inclusive_and_per_clock() {
    use serde_json::{Value, json};
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/control-signals.litzsim")).unwrap();
    input["simulation"]["stopTime_s"] = json!(1);
    for frequency in [999_999_999, 1_000_000_000, 1_000_000_001] {
        for id in ["RAMP1", "STEP1"] {
            input["parts"][id]["parameters"]["sampleClock"]["frequency_Hz"] = json!(frequency);
        }
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let error = simulate(&doc, || true).err().unwrap();
        if frequency <= 1_000_000_000 {
            assert_eq!(error.code, "simulationCanceled");
        } else {
            assert_eq!(
                error.path.as_deref(),
                Some("/parts/RAMP1/parameters/sampleClock/frequency_Hz")
            );
        }
    }
}

#[test]
fn periodic_event_limit_covers_pwm_carrier_and_sampler_origins() {
    use serde_json::{Value, json};
    for (source, id, key) in [
        (
            include_str!("../../../tests/fixtures/solver/buck.litzsim"),
            "PWM",
            "frequency_Hz",
        ),
        (
            include_str!("../../../examples/buck-analog-open-loop.litzsim"),
            "CAR1",
            "frequency_Hz",
        ),
        (
            include_str!("../../../examples/digital-pwm-buck.litzsim"),
            "DPWM1",
            "frequency_Hz",
        ),
        (
            include_str!("../../../examples/buck-voltage-loop.litzsim"),
            "PWM",
            "frequency_Hz",
        ),
        (
            include_str!("../../../examples/buck-voltage-loop.litzsim"),
            "ZOH_V",
            "soc/frequency_Hz",
        ),
    ] {
        let mut input: Value = serde_json::from_str(source).unwrap();
        if id == "ZOH_V" {
            input["parts"][id]["parameters"]["soc"]["frequency_Hz"] = json!(1e15);
        } else {
            input["simulation"]["stopTime_s"] = json!(1e6);
        }
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let error = simulate(&doc, || panic!("entered time loop"))
            .err()
            .unwrap();
        assert_eq!(
            error.path,
            Some(format!("/parts/{id}/parameters/{key}")),
            "{error:?}"
        );
    }
}

#[test]
fn periodic_event_limit_checks_phase_shift_frequency_floor() {
    use serde_json::{Value, json};
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/clllc-current-loop.litzsim")).unwrap();
    input["variables"]["fmin"] = json!(1e20);
    input["variables"]["fmax"] = json!(1e20);
    input["parts"]["PWM"]["parameters"]["deadTime_s"] = json!(0);
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let error = simulate(&doc, || panic!("entered time loop"))
        .err()
        .unwrap();
    assert_eq!(error.reason, Some("periodicEventLimitExceeded"));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/PWM/parameters/minFrequency_Hz")
    );
}

#[test]
fn phase_shift_frequency_ceiling_does_not_predict_cycles() {
    use serde_json::{Value, json};
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/clllc-current-loop.litzsim")).unwrap();
    input["variables"]["fmax"] = json!(1e12);
    input["parts"]["PWM"]["parameters"]["deadTime_s"] = json!(0);
    assert_eq!(
        run_value(&input).rows().last().unwrap()[0],
        input["simulation"]["stopTime_s"].as_f64().unwrap()
    );
}

#[test]
fn periodic_event_limit_distinguishes_observer_corners_from_unused_phase() {
    use serde_json::{Value, json};
    let mut input = json!({
        "version":33,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":4e-6},
        "parts":{
            "V":{"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":1e30},"record":{"voltage":true}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "G":{"type":"ground","parameters":{}}
        },
        "nets":{"hi":["V.p","R.p"],"ref":["G.ref","V.n","R.n"]}
    });
    for mode in ["off", "zeroToTwoPi"] {
        input["parts"]["V"]["parameters"]["thetaOutput"] = json!(mode);
        assert_eq!(run_value(&input).rows().last().unwrap()[0], 4e-6);
    }
    let mut observed: Value =
        serde_json::from_str(include_str!("../../../examples/control-signals.litzsim")).unwrap();
    observed["parts"]["C"] = json!({"type":"carrier","parameters":{"frequency_Hz":1e30,"amplitude_pp":1,"phase_deg":0,"waveform":1,"offset":0}});
    let doc = Document::from_bytes(&serde_json::to_vec(&observed).unwrap()).unwrap();
    let error = simulate(&doc, || panic!("entered time loop"))
        .err()
        .unwrap();
    assert_eq!(error.target_id.as_deref(), Some("C"));
    assert_eq!(error.reason, Some("periodicEventLimitExceeded"));
    assert!(error.message.contains("1.5e30"));
}

#[test]
fn series_inductor_bridge_preserves_blocking_intervals() {
    use serde_json::{Value, json};
    // Before turn-off refinement the 6118 Hz and capacitor cases produced
    // 239931 and 139253 rows. Count both sides even at a coarse step.
    for (hz, expected_rows, times_us) in [
        (6118, 407, &[4.694658, 78.485570, 86.420713][..]),
        (6121, 407, &[4.692357, 78.447810, 86.378356][..]),
        (
            1000,
            19,
            &[
                25.961, 279.234, 624.339, 782.286, 1125.144, 1282.719, 1625.132, 1782.712,
            ][..],
        ),
    ] {
        let cap = hz == 1000;
        let mut input: Value =
            serde_json::from_str(include_str!("../../../examples/diode-bridge.litzsim")).unwrap();
        input["simulation"] = if cap {
            json!({"timeStep_s":0.001,"stopTime_s":0.002})
        } else {
            json!({"timeStep_s":327e-9,"stopTime_s":130.8e-6})
        };
        input["nets"]["acPlus"][0] = json!("L.n");
        input["nets"]["src"] = json!(["V.p", "L.p"]);
        input["layout"]["L"] = json!({"x":2,"y":2});
        if cap {
            input["parts"]["C"] = json!({"type":"capacitor","parameters":{"capacitance_F":10e-6,"esr_ohm":0,"initialVoltage_V":2}});
            input["layout"]["C"] = json!({"x":17,"y":5});
            for (net, pin) in [("dcPlus", "C.p"), ("dcMinus", "C.n")] {
                input["nets"][net].as_array_mut().unwrap().push(json!(pin));
            }
        }
        let parts = &mut input["parts"];
        let (amp, rs, r, l, vf) = if cap {
            (12., 0.5, 100., 20e-6, 0.)
        } else {
            (39., 0., 0.762, 1.115e-6, 3.5)
        };
        parts["V"]["parameters"] =
            json!({"frequency_Hz":hz,"amplitude_V":amp,"internalResistance_ohm":rs});
        parts["R"]["parameters"]["resistance_ohm"] = json!(r);
        parts["L"] = json!({"type":"inductor","parameters":{"inductance_H":l,"initialCurrent_A":0},"record":{"current":true,"voltage":true}});
        for i in 1..=4 {
            let d = &mut parts[format!("D{i}")];
            d["parameters"]["forwardVoltage_V"] = json!(vf);
            d["record"] = json!({"current":true,"voltage":true});
        }
        let wave = run_value(&input);
        assert_eq!(wave.rows().len(), expected_rows, "{hz}");
        let diodes = [1, 2, 3, 4].map(|i| {
            (
                column(&wave, &format!("D{i}_V")),
                column(&wave, &format!("D{i}_A")),
            )
        });
        let mode = |row: &[f64]| {
            diodes.map(|(v, i)| (row[v] - vf - 1e-5 * row[i]).abs() < (row[v] - 1e7 * row[i]).abs())
        };
        let off = [false; 4];
        let pairs = [[true, false, true, false], [false, true, false, true]];
        let il = column(&wave, "L_A");
        let mut edges = 0;
        for (left, right) in wave.rows().zip(wave.rows().skip(1)) {
            if left[0] != right[0] {
                continue;
            }
            let pair = pairs[edges / 2 % 2];
            let expected = if edges % 2 == 0 {
                (off, pair)
            } else {
                (pair, off)
            };
            assert_eq!((mode(left), mode(right)), expected, "{hz} at {}", left[0]);
            assert!((left[il] - right[il]).abs() < 1e-9);
            if hz == 6121 && edges == 1 {
                // Pin the narrow turn-off bracket: a wider one lands late
                // and flips the sign of the current held while blocked.
                assert_eq!(left[0], 7.844781979835206e-5);
            }
            // Independent piecewise solutions in the bridge chatter study.
            // Only require the correct quarter cycle at the 1 ms step.
            let t = left[0] * 1e6;
            if cap {
                assert_eq!((t / 250.).floor(), (times_us[edges] / 250_f64).floor());
            } else {
                assert!((t - times_us[edges]).abs() < 0.001);
            }
            edges += 1;
        }
        assert_eq!(edges, times_us.len());
    }
}

// With exact turn-offs these circuits block for a few ps between opposite
// arms. The search for the next turn-on must reach its voltage limit in any
// wiring, not only in a four-diode bridge fed directly by an inductor.
#[test]
fn rectifiers_reverse_through_a_brief_blocking_interval() {
    use serde_json::json;

    let bridge = [("a", "out"), ("ret", "a"), ("g", "out"), ("ret", "g")];
    let transformer = json!({"type":"idealTransformer","parameters":{"turnsRatio":1}});
    // Sine frequency, amplitude and phase, L, load, Vf, step and stop time.
    for (name, [f, v, phase, l, load, vf, h, stop], arms, copies, extra, nets) in [
        (
            "parallel diodes",
            [20e3, 52., 0., 96e-9, 0.88, 0.17, 800e-9, 112.5e-6],
            &bridge[..],
            &["", "b"][..],
            json!({}),
            json!({"g":["G.ref","V.n"],"s":["V.p","L.p"],"a":["L.n"],"out":["R.p"],"ret":["R.n"]}),
        ),
        (
            "centre tap",
            [47e3, 34., 0., 106e-9, 0.73, 0.7, 150e-9, 48e-6],
            &[("x", "out"), ("y", "out")],
            &[""],
            json!({"T":transformer,"U":transformer}),
            json!({"g":["G.ref","V.n","T.n1","U.p1"],"s":["V.p","L.p"],"a":["L.n","T.p1","U.n1"],
                "x":["T.p2"],"y":["U.p2"],"out":["R.p"],"ret":["R.n","T.n2","U.n2"]}),
        ),
        (
            "series resistor",
            [9.2e3, 91., 64., 3.2e-6, 24., 0.17, 1.4e-6, 540e-6],
            &bridge,
            &[""],
            json!({"X":{"type":"resistor","parameters":{"resistance_ohm":1.6e-3}}}),
            json!({"g":["G.ref","V.n"],"s":["V.p","L.p"],"m":["L.n","X.p"],"a":["X.n"],"out":["R.p"],"ret":["R.n"]}),
        ),
    ] {
        let mut input = json!({"version":36,"layout":{},"parts":extra,"nets":nets,
            "simulation":{"timeStep_s":h,"stopTime_s":stop}});
        let parts = &mut input["parts"];
        parts["G"] = json!({"type":"ground","parameters":{}});
        parts["V"] = json!({"type":"sine","parameters":{"amplitude_V":v,"frequency_Hz":f,"phase_deg":phase,"internalResistance_ohm":0}});
        parts["L"] =
            json!({"type":"inductor","parameters":{"inductance_H":l,"initialCurrent_A":0}});
        parts["R"] = json!({"type":"resistor","parameters":{"resistance_ohm":load},"record":{"voltage":true}});
        for (arm, (anode, cathode)) in arms.iter().enumerate() {
            for copy in copies {
                let id = format!("D{arm}{copy}");
                input["parts"][&id] = json!({"type":"diode","parameters":{"forwardVoltage_V":vf},"record":{"voltage":true,"current":true}});
                for (net, pin) in [(anode, "a"), (cathode, "k")] {
                    let pins = input["nets"][net].as_array_mut().unwrap();
                    pins.push(json!(format!("{id}.{pin}")));
                }
            }
        }

        let [(order, rms), (fine_order, fine_rms)] = [1., 32.].map(|divide| {
            input["simulation"]["timeStep_s"] = json!(h / divide);
            let wave = run_value(&input);
            assert_eq!(wave.last_time(), Some(stop), "{name}");
            // Conducting arms in order. Changes within h/1000 count as one.
            let mode = |row: &[f64]| -> Vec<bool> {
                let on = |id: String| {
                    let [v, i] = ["V", "A"].map(|unit| row[column(&wave, &format!("{id}_{unit}"))]);
                    (v - vf - 1e-5 * i).abs() < (v - 1e7 * i).abs()
                };
                (0..arms.len())
                    .map(|arm| copies.iter().any(|copy| on(format!("D{arm}{copy}"))))
                    .collect()
            };
            let mut edges: Vec<(f64, [Vec<bool>; 2])> = Vec::new();
            for (left, right) in wave.rows().zip(wave.rows().skip(1)) {
                if left[0] != right[0] || left[0] == 0. {
                    continue;
                }
                match edges.last_mut() {
                    Some((time, [_, to])) if left[0] - *time < h * 1e-3 => {
                        (*time, *to) = (left[0], mode(right));
                    }
                    _ => edges.push((left[0], [mode(left), mode(right)])),
                }
            }
            let order: Vec<_> = edges.into_iter().map(|(_, change)| change).collect();
            (order, measures(&wave, "R_V")[1])
        });
        assert!(order.len() > 3, "{name}: {order:?}");
        assert_eq!(order, fine_order, "{name}");
        // The release criterion accepts 1% against PSIM.
        assert!(
            (rms / fine_rms - 1.).abs() < 0.01,
            "{name}: {rms}, {fine_rms} V"
        );
    }
}

// Holding the three inductor currents leaves the common voltage of the
// rectifier undetermined. Neither a spurious common voltage nor a change in
// the stored currents may decide which junction crosses first.
fn three_phase_rectifier(
    [f, v, l, load, h, stop]: [f64; 6],
    series: Option<[f64; 3]>,
    drops: [f64; 6],
) -> serde_json::Value {
    use serde_json::json;
    let mut input = json!({
        "version":37, "layout":{}, "simulation":{"stopTime_s":stop,"timeStep_s":h},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":load},"record":{"voltage":true}}
        },
        "nets":{"g":["G.ref","V0.n","V1.n","V2.n"],"out":["R.p","D0.k","D2.k","D4.k"],
                "ret":["R.n","D1.a","D3.a","D5.a"]}
    });
    for (k, phase) in [0, 240, 120].into_iter().enumerate() {
        input["parts"][format!("V{k}")] = json!({"type":"sine","parameters":{
            "amplitude_V":v,"frequency_Hz":f,"phase_deg":phase,"internalResistance_ohm":0}});
        input["parts"][format!("L{k}")] = json!({"type":"inductor","parameters":{
            "inductance_H":l,"initialCurrent_A":0},"record":{"voltage":true}});
        input["nets"][format!("s{k}")] = json!([format!("V{k}.p"), format!("L{k}.p")]);
        let pin = if let Some(r) = series {
            input["parts"][format!("X{k}")] =
                json!({"type":"resistor","parameters":{"resistance_ohm":r[k]}});
            input["nets"][format!("l{k}")] = json!([format!("L{k}.n"), format!("X{k}.p")]);
            format!("X{k}.n")
        } else {
            format!("L{k}.n")
        };
        input["nets"][format!("a{k}")] =
            json!([pin, format!("D{}.a", 2 * k), format!("D{}.k", 2 * k + 1)]);
    }
    for (i, vf) in drops.into_iter().enumerate() {
        input["parts"][format!("D{i}")] = json!({"type":"diode",
            "parameters":{"forwardVoltage_V":vf},"record":{"voltage":true,"current":true}});
    }
    input
}

fn bridge_mode(wave: &Waveform, drops: [f64; 6]) -> impl Fn(&[f64]) -> [bool; 6] {
    let diodes =
        [0, 1, 2, 3, 4, 5].map(|i| ["V", "A"].map(|unit| column(wave, &format!("D{i}_{unit}"))));
    move |row: &[f64]| {
        std::array::from_fn::<_, 6, _>(|i| {
            let [u, a] = diodes[i];
            (row[u] - drops[i] - 1e-5 * row[a]).abs() < (row[u] - 1e7 * row[a]).abs()
        })
    }
}

#[test]
fn three_phase_bridge_finds_both_edges_of_each_overlap_without_inductors() {
    use serde_json::json;
    let drops = [0.866; 6];
    let mut input = three_phase_rectifier([1000., 1., 1e-6, 1., 19e-6, 1e-3], None, drops);
    for k in 0..3 {
        input["parts"]
            .as_object_mut()
            .unwrap()
            .remove(&format!("L{k}"));
        input["nets"]
            .as_object_mut()
            .unwrap()
            .remove(&format!("s{k}"));
        input["nets"][format!("a{k}")][0] = json!(format!("V{k}.p"));
    }
    let [fine, coarse] = [1e-6, 19e-6].map(|step| {
        input["simulation"]["timeStep_s"] = json!(step);
        let wave = run_value(&input);
        let mode = bridge_mode(&wave, drops);
        wave.rows()
            .zip(wave.rows().skip(1))
            .filter(|(l, r)| l[0] == r[0])
            .map(|(l, r)| (l[0], mode(l), mode(r)))
            .collect::<Vec<_>>()
    });
    assert_eq!(fine.len(), 12);
    assert_eq!(coarse.len(), fine.len());
    for ((t, before, after), (u, left, right)) in fine.into_iter().zip(coarse) {
        assert_eq!((before, after), (left, right));
        assert!((t - u).abs() <= 19e-9, "{t} vs {u}");
    }
}

fn check_three_phase_rectifier(
    values: [f64; 6],
    series: Option<[f64; 3]>,
    drops: [f64; 6],
) -> Vec<([bool; 6], [bool; 6])> {
    use serde_json::json;
    let [_, v, _, _, h, stop] = values;
    let mut input = three_phase_rectifier(values, series, drops);
    let [(order, rms), (fine_order, fine_rms)] = [h, h / 32.].map(|step| {
        input["simulation"]["timeStep_s"] = json!(step);
        let wave = run_value(&input);
        assert_eq!(wave.last_time(), Some(stop));
        let initial = wave.rows().next().unwrap();
        // Equal L and zero initial currents imply sum(V_L) = L d(sum I)/dt = 0.
        let sum: f64 = (0..3)
            .map(|k| initial[column(&wave, &format!("L{k}_V"))])
            .sum();
        assert!(sum.abs() <= 1e-9, "initial inductor voltage sum {sum} V");
        for k in 0..3 {
            assert!(measures(&wave, &format!("L{k}_V"))[2] < 4. * v);
        }
        let mode = bridge_mode(&wave, drops);
        assert_eq!(mode(initial), [false; 6]);
        let mut order = Vec::new();
        for (left, right) in wave.rows().zip(wave.rows().skip(1)) {
            if left[0] == right[0] && left[0] > 0. {
                order.push((mode(left), mode(right)));
            }
        }
        (order, measures(&wave, "R_V")[1])
    });
    assert!(order.len() >= 12);
    assert_eq!(order, fine_order);
    assert!((rms / fine_rms - 1.).abs() < 0.01, "{rms}, {fine_rms} V");
    order
}

#[test]
fn three_phase_rectifier_warns_about_the_unresolved_startup_peak() {
    use litzsim_core::solver::warnings;
    use serde_json::json;
    let mut input = three_phase_rectifier(
        [5000., 220., 2.2e-6, 22., 1e-6, 240e-6],
        Some([0.013064, 0.010933, 0.001091]),
        [0.7; 6],
    );
    for (id, part) in input["parts"].as_object_mut().unwrap() {
        if id != "R" {
            part.as_object_mut().unwrap().remove("record");
        }
    }
    check_startup_peak(input.clone());

    let cap = json!({"type":"capacitor","parameters":{
        "capacitance_F":1e-8,"initialVoltage_V":0,"esr_ohm":0}});
    let mut aux = input.clone();
    aux["parts"]["U"] = json!({"type":"dc","parameters":{"voltage_V":12}});
    aux["parts"]["Rf"] = json!({"type":"resistor","parameters":{"resistance_ohm":1000}});
    aux["parts"]["Cf"] = cap.clone();
    aux["nets"]["aux"] = json!(["U.p", "Rf.p"]);
    aux["nets"]["filter"] = json!(["Rf.n", "Cf.p"]);
    aux["nets"]["g"] = json!(["G.ref", "V0.n", "V1.n", "V2.n", "U.n", "Cf.n"]);
    check_startup_peak(aux.clone());

    let mut moved = aux.clone();
    moved["nets"]["g"].as_array_mut().unwrap().remove(0);
    moved["nets"]["ret"]
        .as_array_mut()
        .unwrap()
        .push(json!("G.ref"));
    check_startup_peak(moved);

    aux["parts"].as_object_mut().unwrap().remove("U");
    aux["nets"].as_object_mut().unwrap().remove("aux");
    aux["nets"]["g"] = json!(["G.ref", "V0.n", "V1.n", "V2.n", "Cf.n"]);
    aux["nets"]["s0"]
        .as_array_mut()
        .unwrap()
        .push(json!("Rf.p"));
    check_startup_peak(aux);

    // A capacitor across an ideal source cannot bypass the load.
    let warned = |v: &serde_json::Value| {
        let doc = Document::from_bytes(&serde_json::to_vec(v).unwrap()).unwrap();
        warnings(&doc).iter().any(|w| w.code == "inrushTimeStep")
    };
    for k in 0..3 {
        input["parts"][format!("C{k}")] = cap.clone();
        input["nets"][format!("s{k}")]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("C{k}.n")));
        input["nets"]["g"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("C{k}.p")));
    }
    assert!(warned(&input));
    input["parts"]["Co"] = cap;
    input["nets"]["out"]
        .as_array_mut()
        .unwrap()
        .push(json!("Co.p"));
    input["nets"]["ret"]
        .as_array_mut()
        .unwrap()
        .push(json!("Co.n"));
    assert!(!warned(&input));
}

fn check_startup_peak(mut input: serde_json::Value) {
    use litzsim_core::solver::{simulate_with_warnings, warnings};
    use serde_json::json;
    let [peak, fine] = [1e-6, 1e-6 / 32.].map(|h| {
        input["simulation"]["timeStep_s"] = json!(h);
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let (wave, actual) = simulate_with_warnings(&doc, |_| false).unwrap();
        assert_eq!(warnings(&doc), actual);
        if h == 1e-6 {
            assert_eq!(actual.len(), 1);
            let warning = &actual[0];
            assert_eq!(warning.code, "inrushTimeStep");
            assert!(warning.part_ids.iter().any(|id| id == "R"));
            let tau = warning.time_constant_s.unwrap();
            assert!((1.99e-7..2e-7).contains(&tau));
            assert_eq!(warning.time_step_s, h);
        } else {
            assert!(actual.is_empty());
        }
        measures(&wave, "R_V")[2]
    });
    assert!(peak > 1.01 * fine);
}

#[test]
fn three_phase_rectifier_starts_with_unequal_series_resistances() {
    check_three_phase_rectifier(
        [6450., 29.8, 0.85e-6, 22., 3.06e-6, 349e-6],
        Some([4.32e-3, 2.43e-3, 42.7e-3]),
        [1., 1.07, 0.899, 0.307, 1.06, 0.991],
    );
}

#[test]
fn three_phase_rectifier_keeps_the_forward_crossing_at_held_current() {
    let order = check_three_phase_rectifier(
        [21e3, 38., 6.2e-6, 2.1, 1e-6, 110e-6],
        None,
        [0.26, 0.29, 0.23, 1.2, 0.53, 0.26],
    );
    // Both grids can miss this entire pulse before their first stage.
    assert!(
        order
            .iter()
            .take_while(|(_, on)| !on[0])
            .any(|(_, on)| on[1] && on[3] && on[4])
    );
}

#[test]
fn default_kernel_switches_all_sixteen_bridge_junctions() {
    use serde_json::{Value, json};

    let bridge: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/solver/diode-bridge.litzsim"
    ))
    .unwrap();
    let mut input = json!({
        "version": bridge["version"],
        "simulation": bridge["simulation"],
        "layout": {},
        "parts": {"G": bridge["parts"]["G"]},
        "nets": {},
    });
    // Four rectifier bridges share the AC return. Alternate the source
    // polarity so both conducting diagonals are exercised across the set.
    let mut ground = vec![json!("G.ref")];
    for leg in 0..4 {
        let part_id = |id: &str| format!("B{leg}_{id}");
        for (id, part) in bridge["parts"].as_object().unwrap() {
            if id != "G" {
                input["parts"][part_id(id)] = part.clone();
            }
        }
        for id in ["D1", "D2", "D3", "D4"] {
            input["parts"][part_id(id)]["record"] = json!({"current": true});
        }
        for (net, endpoints) in bridge["nets"].as_object().unwrap() {
            let endpoints = endpoints.as_array().unwrap().iter().filter_map(|endpoint| {
                let (id, pin) = endpoint.as_str().unwrap().split_once('.').unwrap();
                if id == "G" {
                    return None;
                }
                let pin = match (leg % 2, id, pin) {
                    (1, "V", "p") => "n",
                    (1, "V", "n") => "p",
                    _ => pin,
                };
                Some(json!(format!("{}.{pin}", part_id(id))))
            });
            if net == "acMinus" {
                ground.extend(endpoints);
            } else {
                input["nets"][part_id(net)] = Value::Array(endpoints.collect());
            }
        }
    }
    input["nets"]["ground"] = Value::Array(ground);
    let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let wave = simulate(&document, || false).unwrap();
    assert_eq!(wave.rows().next_back().unwrap()[0], document.stop_time_s());
    assert!(wave.rows().flatten().all(|value| value.is_finite()));
    for leg in 0..4 {
        let peak = measures(&wave, &format!("B{leg}_R_V"))[2];
        assert!((0.99..=1.).contains(&peak), "bridge {leg}: {peak} V");
        for diode in 1..=4 {
            let peak = measures(&wave, &format!("B{leg}_D{diode}_A"))[2];
            assert!((0.099..=0.1).contains(&peak), "bridge {leg}: {peak} A");
        }
    }
}

fn measures(wave: &Waveform, name: &str) -> [f64; 4] {
    let column = wave.channels().iter().position(|c| c.name == name).unwrap();
    let mut rows = wave.rows();
    let first = rows.next().unwrap();
    let (mut previous, mut time) = (first[column], first[0]);
    let (mut min, mut max) = (previous, previous);
    let (mut integral, mut squares) = (0., 0.);
    for row in rows {
        let value = row[column];
        let h = row[0] - time;
        integral += h * (previous + value) / 2.;
        squares += h * (previous * previous + previous * value + value * value) / 3.;
        min = min.min(value);
        max = max.max(value);
        (previous, time) = (value, row[0]);
    }
    let duration = time - first[0];
    [
        integral / duration,
        (squares / duration).sqrt(),
        max.abs().max(min.abs()),
        max - min,
    ]
}

#[test]
fn merged_grid_rows_use_their_own_time() {
    use serde_json::{Value, json};
    use std::f64::consts::TAU;

    let step = 100e-9;
    let frequency = 123456.;
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/boost-dcm.litzsim")).unwrap();
    input.as_object_mut().unwrap().remove("routes");
    input["parts"]["V_SINE"] = json!({
        "type": "sine",
        "parameters": {
            "amplitude_V": 1, "frequency_Hz": frequency, "phase_deg": 0,
            "internalResistance_ohm": 0,
        },
        "record": {"voltage": true},
    });
    input["parts"]["R_SINE"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 1}});
    input["nets"]["sine"] = json!(["V_SINE.p", "R_SINE.p"]);
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("V_SINE.n"), json!("R_SINE.n")]);

    // Issue #516 observed a merged row at grid tick 371 in the 120 us run.
    let grid: f64 = 371. * step;
    for (stop, stride) in [
        (120e-6, None),
        (120e-6, Some(2.)),
        (120e-6, Some(5.)),
        (grid.next_down(), None),
        (grid, None),
        (grid.next_up(), None),
    ] {
        input["simulation"] = json!({
            "timeStep_s": step, "stopTime_s": stop,
        });
        if let Some(stride) = stride {
            input["simulation"]["outputStep_s"] = json!(step * stride);
        }
        let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let wave = simulate(&document, || false).unwrap();
        assert_eq!(wave.rows().next_back().unwrap()[0], stop);
        let column = wave
            .channels()
            .iter()
            .position(|c| c.name == "V_SINE_V")
            .unwrap();
        for row in wave.rows() {
            let expected = (TAU * frequency * row[0]).sin();
            assert!(
                (row[column] - expected).abs() <= 1e-8,
                "stop={stop}, stride={stride:?}, t={}: {} V vs {expected} V",
                row[0],
                row[column],
            );
        }
    }
}

#[test]
fn boost_dcm_damps_across_observation_samples() {
    use serde_json::{Value, json};

    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/boost-dcm.litzsim")).unwrap();
    input.as_object_mut().unwrap().remove("routes");
    input["simulation"] = json!({"timeStep_s": 90. * 1e-9, "stopTime_s": 0.002});
    input["parts"]["VSW"] = json!({"type": "voltmeter", "parameters": {}});
    input["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push("VSW.p".into());
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push("VSW.n".into());

    let blocked_ripple = |input: &Value| -> f64 {
        let document = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
        let wave = simulate(&document, || false).unwrap();
        let column = wave
            .channels()
            .iter()
            .position(|c| c.name == "VSW_V")
            .unwrap();
        let output = wave
            .channels()
            .iter()
            .position(|c| c.name == "VC_V")
            .unwrap();
        let gate = wave
            .channels()
            .iter()
            .position(|c| c.name == "PWM_out")
            .unwrap();
        // The new step history can shift the turn-off into this window.
        // Compare the blocking tail, where the diode is reverse biased.
        let blocked = wave.rows().filter(|row| {
            (685e-6..690e-6).contains(&row[0])
                && row[gate] == 0.
                && (0. ..row[output] - 1.).contains(&row[column])
        });
        let (min, max, count) = blocked.fold(
            (f64::INFINITY, f64::NEG_INFINITY, 0),
            |(min, max, count), row| (min.min(row[column]), max.max(row[column]), count + 1),
        );
        assert!(count >= 50);
        max - min
    };
    let without = blocked_ripple(&input);
    input["parts"]["VS_RO"] = json!({"type": "voltageSensor", "parameters": {"gain": 1}});
    input["parts"]["S_RO"] = json!({
        "type": "sampler",
        "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 1e6, "phase_deg": 0}},
        "record": {"output": true},
    });
    input["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push("VS_RO.p".into());
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push("VS_RO.n".into());
    input["nets"]["ro"] = json!(["VS_RO.out", "S_RO.in"]);
    let with = blocked_ripple(&input);
    assert!(
        with.max(without) < 1e-3 && (with - without).abs() < 1e-4,
        "blocked ripple with sampler: {with} Vpp, without: {without} Vpp",
    );
}

// Review circuits of the TR-BDF2 restart (#605).

fn run_value(input: &serde_json::Value) -> Waveform {
    let document = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
    simulate(&document, || false).unwrap()
}

mod wave;
use wave::column;

/// The left and right rows at `time`.
fn sides(wave: &Waveform, time: f64, name: &str) -> (f64, f64) {
    let c = column(wave, name);
    let rows: Vec<_> = wave
        .rows()
        .filter(|row| (row[0] - time).abs() < 1e-12)
        .map(|row| row[c])
        .collect();
    (rows[0], *rows.last().unwrap())
}

#[test]
fn a_command_step_restarts_the_load_across_either_transformer_winding() {
    use serde_json::json;
    // A 1 V step drives one winding of a 1:1 ideal transformer between a
    // signal source and a 0 V rail. The other winding feeds 100 µF with
    // 10 mΩ, so the right limit at the step carries 100 A.
    let waves = ["1", "2"].map(|side| {
        let other = if side == "1" { "2" } else { "1" };
        run_value(&json!({
            "version": 19, "layout": {},
            "simulation": {"timeStep_s": 5e-5, "stopTime_s": 3e-4},
            "parts": {
                "G": {"type": "ground", "parameters": {}},
                "ST": {"type": "step", "parameters": {"stepTime_s": 1e-4, "before": 0, "after": 1}},
                "VS": {"type": "signalVoltage", "parameters": {}},
                "Z": {"type": "dc", "parameters": {"voltage_V": 0}},
                "T": {"type": "idealTransformer", "parameters": {"turnsRatio": 1}},
                "C": {"type": "capacitor", "parameters":
                    {"capacitance_F": 1e-4, "esr_ohm": 0.01, "initialVoltage_V": 0},
                    "record": {"current": true}}
            },
            "nets": {
                "cmd": ["ST.out", "VS.in"],
                "drive": ["VS.p", format!("T.p{side}")],
                "rail": ["Z.p", format!("T.n{side}")],
                "load": [format!("T.p{other}"), "C.p"],
                "g": ["G.ref", "VS.n", "Z.n", format!("T.n{other}"), "C.n"]
            }
        }))
    });
    for wave in &waves {
        let (left, right) = sides(wave, 1e-4, "C_A");
        assert_eq!(left, 0.0);
        assert!((right - 100.0).abs() < 1e-9, "{right}");
    }
    let [a, b] = waves.map(|wave| wave.rows().map(|row| row.to_vec()).collect::<Vec<_>>());
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(&b) {
        assert!(
            (a[1] - b[1]).abs() <= 1e-12 * a[1].abs().max(1.0),
            "{a:?} {b:?}"
        );
    }
}

#[test]
fn a_junction_that_conducts_inside_a_restart_step_is_found() {
    use serde_json::json;
    // The switch closes at 50 µs. The 63° sine is 9.877 V at both 50 and
    // 100 µs but 10 V in between, above the 9.95 V capacitor.
    let input = |h: f64| {
        json!({
            "version": 19, "layout": {},
            "simulation": {"timeStep_s": h, "stopTime_s": 2e-4},
            "parts": {
                "G": {"type": "ground", "parameters": {}},
                "V": {"type": "sine", "parameters": {"amplitude_V": 10, "frequency_Hz": 1000, "phase_deg": 63}},
                "S": {"type": "timedSwitch", "parameters": {"switchTime_s": 5e-5, "initiallyClosed": 0}},
                "D": {"type": "diode", "parameters": {}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 0.05}},
                "C": {"type": "capacitor", "parameters":
                    {"capacitance_F": 1e-3, "esr_ohm": 0, "initialVoltage_V": 9.95},
                    "record": {"voltage": true}}
            },
            "nets": {"a": ["V.p", "S.p"], "b": ["S.n", "D.a"], "c": ["D.k", "R.p"],
                     "d": ["R.n", "C.p"], "g": ["G.ref", "V.n", "C.n"]}
        })
    };
    let coarse = sides(&run_value(&input(5e-5)), 1.5e-4, "C_V").1;
    let fine = sides(&run_value(&input(1e-7)), 1.5e-4, "C_V").1;
    // The fine grid charges to 9.966016 V (PSIM 2026.1: 9.965997 V).
    assert!((fine - 9.966016).abs() < 1e-6, "{fine}");
    // 50 µs steps resolve the conduction from its two edges.
    assert!(coarse > 9.961 && coarse < fine, "{coarse}");
}

fn sampled_command(transfer: Option<([f64; 2], [f64; 2])>) -> Waveform {
    use serde_json::json;
    let mut input = json!({
        "version": 19, "layout": {},
        "simulation": {"timeStep_s": 1e-5, "stopTime_s": 2e-4},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "RA": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 50000, "finalValue": 1e9}},
            "ZOH": {"type": "sampler", "parameters":
                {"soc": {"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 0}}},
            "VS": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}, "record": {"current": true}}
        },
        "nets": {"r": ["RA.out", "ZOH.in"], "cmd": ["ZOH.out", "VS.in"],
                 "p": ["VS.p", "R.p"], "g": ["G.ref", "VS.n", "R.n"]}
    });
    if let Some((numerator, denominator)) = transfer {
        input["parts"]["TF"] = json!({"type": "transferFunction",
            "parameters": {"numerator": numerator, "denominator": denominator},
            "record": {"output": true}});
        input["nets"]["cmd"] = json!(["TF.out", "VS.in"]);
        input["nets"]["z"] = json!(["ZOH.out", "TF.in"]);
    }
    run_value(&input)
}

#[test]
fn a_sampled_command_reaches_the_source_at_the_sample_instant() {
    // PSIM 2026.1 applies a ZOH output to the source at its sample instant:
    // 5 V and 5 A at 100 µs for a 50 kV/s ramp sampled at 10 kHz.
    let wave = sampled_command(None);
    assert_eq!(sides(&wave, 1e-4, "R_A"), (0.0, 5.0));
    // A unit transfer function passes the step on at the same instant.
    let wave = sampled_command(Some(([1., 1.], [1., 1.])));
    assert_eq!(sides(&wave, 1e-4, "R_A"), (0.0, 5.0));
    // (1 + 100 µs s)/(1 + 200 µs s): the direct feedthrough 0.5 steps at
    // the sample; the state follows by the next grid time.
    let wave = sampled_command(Some(([1e-4, 1.], [2e-4, 1.])));
    let (left, right) = sides(&wave, 1e-4, "VS_V");
    assert_eq!(left, 0.0);
    assert!((right - 2.5).abs() < 1e-12, "{right}");
    let output = sides(&wave, 1e-4, "TF_out").1;
    assert_eq!(sides(&wave, 1.1e-4, "VS_V").0, output);
}

#[test]
fn a_continuous_command_through_a_unit_transfer_function_does_not_step() {
    use serde_json::json;
    // A 10 kV/s ramp drives 100 µF with 10 mΩ (τ = 1 µs), h = 10 µs, so
    // the capacitor carries 1 A. A unit transfer function in the command
    // path adds no step at the grid boundaries. Its state reaches the
    // source one grid later, so the rows agree once the start has settled.
    let wave = |transfer: bool| {
        let mut input = json!({
            "version": 19, "layout": {},
            "simulation": {"timeStep_s": 1e-5, "stopTime_s": 2e-4},
            "parts": {
                "G": {"type": "ground", "parameters": {}},
                "RA": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 10000, "finalValue": 1e9}},
                "VS": {"type": "signalVoltage", "parameters": {}},
                "C": {"type": "capacitor", "parameters":
                    {"capacitance_F": 1e-4, "esr_ohm": 0.01, "initialVoltage_V": 0},
                    "record": {"current": true}}
            },
            "nets": {"cmd": ["RA.out", "VS.in"], "p": ["VS.p", "C.p"], "g": ["G.ref", "VS.n", "C.n"]}
        });
        if transfer {
            input["parts"]["TF"] = json!({"type": "transferFunction",
                "parameters": {"numerator": [2e-4, 1.], "denominator": [2e-4, 1.]}});
            input["nets"]["cmd"] = json!(["TF.out", "VS.in"]);
            input["nets"]["r"] = json!(["RA.out", "TF.in"]);
        }
        run_value(&input)
    };
    let [bare, unit] = [false, true].map(wave);
    for wave in [&bare, &unit] {
        let (left, right) = sides(wave, 1e-4, "C_A");
        assert!(
            (left - 1.0).abs() < 1e-6 && (right - 1.0).abs() < 1e-6,
            "{left} {right}"
        );
    }
    let [a, b] = [&bare, &unit].map(|wave| wave.rows().map(|row| row.to_vec()).collect::<Vec<_>>());
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(&b).filter(|(a, _)| a[0] >= 1e-4) {
        assert_eq!(a[0], b[0]);
        assert!((a[1] - b[1]).abs() < 1e-5, "{a:?} {b:?}");
    }
}

#[test]
fn a_restart_ends_one_step_after_an_off_grid_step() {
    use serde_json::json;
    // A 1 V step at 120 µs drives 100 µF with 0.1 Ω (τ = 10 µs), h = 50 µs.
    let wave = run_value(&json!({
        "version": 19, "layout": {},
        "simulation": {"timeStep_s": 5e-5, "stopTime_s": 3e-4},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "ST": {"type": "step", "parameters": {"stepTime_s": 1.2e-4, "before": 0, "after": 1}},
            "VS": {"type": "signalVoltage", "parameters": {}},
            "C": {"type": "capacitor", "parameters":
                {"capacitance_F": 1e-4, "esr_ohm": 0.1, "initialVoltage_V": 0},
                "record": {"current": true}}
        },
        "nets": {"cmd": ["ST.out", "VS.in"], "p": ["VS.p", "C.p"], "g": ["G.ref", "VS.n", "C.n"]}
    }));
    // Backward Euler halves over 120–150 and 150–170 µs, then TR-BDF2 over
    // 170–200 µs, applied to the error e = v - 1 with i = -e / R.
    let tau = 1e-5;
    let euler = |e: f64, k: f64| e / (1.0 + k / tau);
    let mut e = -1.0;
    for k in [15e-6, 15e-6, 10e-6, 10e-6] {
        e = euler(e, k);
    }
    let a = 1.0 - 0.5_f64.sqrt();
    let z = -30e-6 / tau;
    e *= (1.0 + (1.0 - 2.0 * a) * z) / (1.0 - a * z).powi(2);
    let current = sides(&wave, 2e-4, "C_A").1;
    assert!(
        (current + e / 0.1).abs() < 1e-12,
        "{current} vs {}",
        -e / 0.1
    );
}

#[test]
fn time_step_limit_checks_the_full_grid_before_recording() {
    use serde_json::{Value, json};
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    let limit = 2_f64.powi(-53);
    for (step, record, rejected) in [
        (1e-9, false, false),
        (limit.next_up(), false, false),
        (limit, false, false),
        (limit.next_down(), false, true),
        (limit, true, false),
        (limit.next_down(), true, true),
        (1e-30, true, true),
        (1e-310, false, true),
    ] {
        input["simulation"] = json!({"stopTime_s":1, "timeStep_s":step});
        if record {
            input["simulation"]["outputStart_s"] = json!(0.999);
            input["simulation"]["outputStep_s"] = json!(step * 8.);
        }
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let error = simulate(&doc, || true).err().unwrap();
        if rejected {
            assert_eq!(error.reason, Some("timeStepLimitExceeded"), "{step:e}");
            assert_eq!(error.path.as_deref(), Some("/simulation/timeStep_s"));
            assert_eq!(error.actual.as_ref().unwrap()["stopTime_s"], 1.0);
            assert_eq!(error.expected, Some(json!(1_u64 << 53)));
        } else {
            assert_eq!(error.code, "simulationCanceled", "{step:e}");
        }
    }

    input["variables"] = json!({"fsw": 1e300});
    input["simulation"] = json!({"stopTime_s":0.005, "timeStep_s":"1/(100*fsw)"});
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let error = simulate(&doc, || panic!("entered time loop"))
        .err()
        .unwrap();
    assert_eq!(error.reason, Some("timeStepLimitExceeded"));
    assert_eq!(error.actual.as_ref().unwrap()["applied_s"], 1e-302);
}
