use litzsim_core::solver::simulate;
use litzsim_core::{circuit::Document, waves::Waveform};
use serde_json::{Value, json};

const L: f64 = 250e-6;
const C: f64 = 470e-6;
const R: f64 = 8.0;
const T: f64 = 100e-6;
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
#[derive(Debug, Clone, Copy)]
enum Circuit {
    Buck,
    Boost,
    Feedback,
    Bridge(f64),
    Sync {
        boost: bool,
        external: bool,
        delay: bool,
    },
    Two,
    Off(f64),
}

fn drive(d: &mut Value, id: &str, gate: &str, phase: f64, inverse: bool, delayed: bool) {
    let car = format!("CAR{id}");
    let cmd = format!("CMD{id}");
    let cmp = format!("CMP{id}");
    d["parts"][&car] = json!({"type":"carrier","parameters":{"frequency_Hz":10000,"waveform":1,"amplitude_pp":1,"offset":0.5,"phase_deg":phase * 360.0}});
    d["parts"][&cmd] = if delayed {
        json!({"type":"step","parameters":{"stepTime_s":1e-5,"before":2,"after":0.4}})
    } else {
        json!({"type":"constant","parameters":{"value":0.4}})
    };
    d["parts"][&cmp] = json!({"type":"comparator","parameters":{},"record":{"output":true}});
    let pins = if inverse {
        ["minus", "plus"]
    } else {
        ["plus", "minus"]
    };
    d["nets"][&car] = json!([format!("{car}.out"), format!("{cmp}.{}", pins[1])]);
    d["nets"][&cmd] = json!([format!("{cmd}.out"), format!("{cmp}.{}", pins[0])]);
    d["nets"][&cmp] = json!([format!("{cmp}.out"), gate]);
}

fn fixture(case: Circuit, nonzero: bool, h: f64) -> Value {
    let mut d: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
    d["layout"] = json!({});
    d.as_object_mut().unwrap().remove("bends");
    d.as_object_mut().unwrap().remove("routes");
    d["simulation"] = json!({"timeStep_s":h,"stopTime_s":500e-6});
    let vc = if nonzero {
        2.0
    } else if let Circuit::Off(v) = case {
        v
    } else {
        0.0
    };
    d["parts"]["V1"]["parameters"] = json!({"voltage_V":10});
    d["parts"]["L1"]["parameters"] =
        json!({"inductance_H":L,"initialCurrent_A":if nonzero{0.2}else{0.0}});
    d["parts"]["L1"]["record"] = json!({"current":true,"voltage":true});
    d["parts"]["C1"]["parameters"] = json!({"capacitance_F":C,"initialVoltage_V":vc,"esr_ohm":0});
    d["parts"]["R1"]["parameters"] = json!({"resistance_ohm":R});
    d["parts"]["PWM"]["parameters"]["duty"] = json!(0.4);
    if !matches!(case, Circuit::Buck | Circuit::Sync { boost: false, .. }) {
        d["nets"] = json!({"input":["V1.p","L1.p"],"sw":["L1.n","Q1.d","D1.a"],
            "output":["D1.k","C1.p","R1.p","VC.p"],"ground":["GND.ref","V1.n","Q1.s","C1.n","R1.n","VC.n"],
            "gate":["PWM.out","Q1.g"]});
    }
    if matches!(case, Circuit::Two | Circuit::Sync { .. }) {
        d["parts"].as_object_mut().unwrap().remove("PWM");
        d["nets"].as_object_mut().unwrap().remove("gate");
        d["parts"]["Q2"] = json!({"type":"nmos","parameters":{}});
    }
    match case {
        Circuit::Feedback => {
            d["parts"]["IL"] = json!({"type":"ammeter","parameters":{}});
            d["nets"]["sw"] = json!(["IL.n", "Q1.d", "D1.a"]);
            d["nets"]["ammeter"] = json!(["L1.n", "IL.p"]);
            d["parts"]["PWM"] = json!({"type":"dutyPwm","parameters":{"frequency_Hz":10000},"record":{"output":true}});
            d["parts"]["VS"] =
                json!({"type":"voltageSensor","parameters":{"gain":1},"record":{"output":true}});
            d["parts"]["CMD"] =
                json!({"type":"step","parameters":{"stepTime_s":0,"before":0,"after":15}});
            d["parts"]["ERR"] =
                json!({"type":"sum","parameters":{"inputs":"|+-","iconShape":"round"}});
            d["parts"]["PI"] = json!({"type":"pi","parameters":{"kp":0.025,"ki":125,"initialIntegral":0,"min":0,"max":0.65},"record":{"output":true}});
            d["nets"]["output"]
                .as_array_mut()
                .unwrap()
                .push(json!("VS.p"));
            d["nets"]["ground"]
                .as_array_mut()
                .unwrap()
                .push(json!("VS.n"));
            d["nets"]["s1"] = json!(["CMD.out", "ERR.in1"]);
            d["nets"]["s2"] = json!(["VS.out", "ERR.in2"]);
            d["nets"]["s3"] = json!(["ERR.out", "PI.in"]);
            d["nets"]["s4"] = json!(["PI.out", "PWM.duty"]);
        }
        Circuit::Bridge(bias) => {
            d["parts"]["V1"] =
                json!({"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":60}});
            d["nets"]["input"] = json!(["L1.p", "DA.k", "DB.k"]);
            let ground = d["nets"]["ground"].as_array_mut().unwrap();
            ground.retain(|pin| pin != "V1.n");
            ground.extend([json!("DC.a"), json!("DD.a")]);
            for id in ["DA", "DB", "DC", "DD"] {
                d["parts"][id] = json!({"type":"diode","parameters":{},"record":{"voltage":true,"current":true}});
            }
            d["nets"]["ac2"] = json!(["DB.a", "DD.k", "V1.n"]);
            d["nets"]["ac1"] = if bias == 0.0 {
                json!(["DA.a", "DC.k", "V1.p"])
            } else {
                d["parts"]["VB"] = json!({"type":"dc","parameters":{"voltage_V":bias}});
                d["nets"]["series"] = json!(["V1.p", "VB.n"]);
                json!(["DA.a", "DC.k", "VB.p"])
            };
        }
        Circuit::Sync {
            external, delay, ..
        } => {
            for ends in d["nets"].as_object_mut().unwrap().values_mut() {
                let pins = ends.as_array_mut().unwrap();
                for (old, new) in [("D1.a", "Q2.s"), ("D1.k", "Q2.d")] {
                    if pins.iter().any(|e| e == old) {
                        pins.push(json!(new));
                        if !external {
                            pins.retain(|e| e != old);
                        }
                    }
                }
            }
            if !external {
                d["parts"].as_object_mut().unwrap().remove("D1");
            }
            drive(&mut d, "A", "Q1.g", 0.5, false, false);
            drive(&mut d, "B", "Q2.g", 0.5, true, delay);
        }
        Circuit::Two => {
            d["parts"]["L2"] = d["parts"]["L1"].clone();
            d["parts"]["L2"]["parameters"]["initialCurrent_A"] =
                json!(if nonzero { 0.1 } else { 0.0 });
            d["parts"]["D2"] = d["parts"]["D1"].clone();
            for (net, pin) in [("input", "L2.p"), ("output", "D2.k"), ("ground", "Q2.s")] {
                d["nets"][net].as_array_mut().unwrap().push(json!(pin));
            }
            d["nets"]["sw2"] = json!(["L2.n", "Q2.d", "D2.a"]);
            drive(&mut d, "A", "Q1.g", 0.0, false, false);
            drive(&mut d, "B", "Q2.g", 0.5, false, false);
        }
        Circuit::Off(_) => {
            d["parts"]["PWM"] = json!({"type":"dutyPwm","parameters":{"frequency_Hz":10000},"record":{"output":true}});
            d["parts"]["CMD"] = json!({"type":"constant","parameters":{"value":0}});
            d["nets"]["command"] = json!(["CMD.out", "PWM.duty"]);
        }
        _ => {}
    }
    d
}

fn channel(w: &Waveform, id: &str) -> usize {
    w.channels().iter().position(|c| c.name == id).unwrap()
}

// State [i1, i2, vC, sine, cosine, 1]. In each gate interval the
// converter ODE is linear; sum exp(A dt) x without using the MNA solver.
fn advance(case: Circuit, state: [f64; 6], start: f64, end: f64, duty: f64) -> [f64; 6] {
    let phase = (start + end) / (2.0 * T);
    let on = |shift: f64| (phase + shift).fract() < 0.4;
    let primary = match case {
        Circuit::Sync { .. } => on(0.5),
        Circuit::Off(_) => false,
        Circuit::Feedback => phase.fract() < duty,
        _ => on(0.0),
    };
    let b1 = f64::from(!primary);
    let b2 = f64::from(!on(0.5));
    let derivative = |[i, j, v, s, c, one]: [f64; 6]| {
        let vin = if let Circuit::Bridge(bias) = case {
            bias * one + 100.0 * s
        } else {
            10.0 * one
        };
        let (di, dj, ic) = match case {
            Circuit::Off(20.0) => (0.0, 0.0, 0.0),
            Circuit::Buck | Circuit::Sync { boost: false, .. } => {
                ((f64::from(primary) * vin - v) / L, 0.0, i)
            }
            Circuit::Two => ((vin - b1 * v) / L, (vin - b2 * v) / L, b1 * i + b2 * j),
            _ => ((vin - b1 * v) / L, 0.0, b1 * i),
        };
        let omega = std::f64::consts::TAU * 60.0;
        [di, dj, (ic - v / R) / C, omega * c, -omega * s, 0.0]
    };
    let mut result = state;
    let mut term = state;
    for k in 1..=9 {
        term = derivative(term).map(|v| v * (end - start) / f64::from(k));
        for (v, delta) in result.iter_mut().zip(term) {
            *v += delta;
        }
    }
    result
}

#[test]
fn converter_initial_conditions_and_first_five_periods() {
    let mut cases = vec![
        Circuit::Buck,
        Circuit::Boost,
        Circuit::Bridge(0.0),
        Circuit::Bridge(10.0),
        Circuit::Two,
        Circuit::Off(0.0),
        Circuit::Off(20.0),
    ];
    for boost in [false, true] {
        for external in [false, true] {
            for delay in [false, true] {
                cases.push(Circuit::Sync {
                    boost,
                    external,
                    delay,
                });
            }
        }
    }
    for case in cases {
        for nonzero in [false, true] {
            if nonzero && matches!(case, Circuit::Off(20.0)) {
                continue;
            }
            let mut initial: Option<Vec<f64>> = None;
            for h in [100e-9, 50e-9] {
                let input = fixture(case, nonzero, h);
                let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
                let w = simulate(&doc, || false)
                    .unwrap_or_else(|e| panic!("{case:?} nonzero={nonzero}: {e:?}"));
                let row = w.rows().next().unwrap();
                if let Some(expected) = initial.as_ref() {
                    for (&actual, &prior) in row.iter().zip(expected) {
                        assert!(
                            (actual - prior).abs() <= 1e-12 * actual.abs().max(prior.abs()),
                            "{case:?}"
                        );
                    }
                }
                initial = Some(row.to_vec());
                let mut x = [
                    if nonzero { 0.2 } else { 0.0 },
                    if nonzero { 0.1 } else { 0.0 },
                    input["parts"]["C1"]["parameters"]["initialVoltage_V"]
                        .as_f64()
                        .unwrap(),
                    0.0,
                    1.0,
                    1.0,
                ];
                let mut ids = vec![(channel(&w, "L1_A"), 0), (channel(&w, "VC_V"), 2)];
                if matches!(case, Circuit::Two) {
                    ids.push((channel(&w, "L2_A"), 1));
                }
                for &(c, i) in &ids {
                    assert!((row[c] - x[i]).abs() <= 1e-6);
                }
                if let Circuit::Bridge(bias) = case {
                    let next = w.rows().find(|r| r[0] > 0.0).unwrap();
                    let omega = std::f64::consts::TAU * 60.0;
                    // Two conducting bridge diodes in series carry L1 plus leakage.
                    let limit = |r: &[f64]| {
                        let current = r[channel(&w, "L1_A")].abs();
                        let leakage = 2.0 * (bias.abs() + 100.0 * omega * r[0]) / SWITCH_OFF_OHMS;
                        1e-6 + 2.0 * (current + leakage) * (2.0 * SWITCH_ON_OHMS)
                    };
                    for r in [row, next] {
                        let error = (r[channel(&w, "L1_V")] - bias - 100.0 * omega * r[0]).abs();
                        assert!(
                            error <= limit(r),
                            "{case:?} at {}: {error:e} > {:e}",
                            r[0],
                            limit(r)
                        );
                    }
                    for id in ["DA_A", "DD_A"] {
                        assert!(next[channel(&w, id)] > 0.0);
                    }
                    for id in ["DB_V", "DC_V"] {
                        assert!(next[channel(&w, id)] < 0.0);
                    }
                }
                let mut previous = 0.0;
                let mut last_error = [0.0; 3];
                let mut integral = [[0.0; 3]; 5];
                let mut peak = [0.0_f64; 3];
                for row in w.rows() {
                    let dt = row[0] - previous;
                    x = advance(case, x, previous, row[0], 0.4);
                    let cycle = (((row[0] + previous) / (2.0 * T)).floor() as usize).min(4);
                    for &(c, i) in &ids {
                        let error = row[c] - x[i];
                        peak[i] = peak[i].max(error.abs());
                        integral[cycle][i] += 0.5 * (error + last_error[i]) * dt;
                        last_error[i] = error;
                    }
                    previous = row[0];
                }
                let mean = std::array::from_fn::<_, 3, _>(|i| {
                    integral.iter().map(|r| r[i].abs() / T).fold(0.0, f64::max)
                });
                eprintln!("{case:?} nonzero={nonzero} h={h:e} mean={mean:?} peak={peak:?}");
                assert!(
                    mean.iter().all(|v| *v <= 0.010) && peak.iter().all(|v| *v <= 0.020),
                    "{case:?} {nonzero} {mean:?} {peak:?}"
                );
                assert_eq!(previous, 500e-6);
            }
        }
    }
}

#[test]
fn feedback_start_and_continuity() {
    let case = Circuit::Feedback;
    for nonzero in [false, true] {
        let mut before = None;
        for h in [100e-9, 50e-9] {
            let run = |offset: f64| {
                let mut input = fixture(case, nonzero, h);
                input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(offset);
                simulate(
                    &Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap(),
                    || false,
                )
                .unwrap()
            };
            let i0 = if nonzero { 0.2 } else { 0.0 };
            let vc0 = if nonzero { 2.0 } else { 0.0 };
            let wave = run(i0);
            let cols =
                ["IL_A", "VC_V", "VS_out", "PI_out", "PWM_out"].map(|name| channel(&wave, name));
            let first = cols.map(|c| wave.rows().next().unwrap()[c]);
            let mut duty = 0.025 * (15.0 - vc0);
            assert_eq!(first, [i0, vc0, vc0, duty, 1.0]);
            if let Some(old) = before {
                assert_eq!(first, old);
            }
            before = Some(first);
            // Oracle generates its own grid, latch and falling edge. Compare
            // every recorded storage value, including both sides of actual
            // edges, without feeding measured switching times back into control.
            let mut x = [i0, 0.0, vc0, 0.0, 1.0, 1.0];
            let mut integral = 0.0;
            let mut rows = wave.rows().peekable();
            let mut last_error = [0.0; 2];
            let mut last_record = 0.0;
            let mut mean_max = [0.0_f64; 2];
            let ticks = (T / h).round() as usize;
            let mut peak = [0.0_f64; 2];
            for cycle in 0..5 {
                let mut average = [0.0; 2];
                let start = cycle as f64 * T;
                let falling = start + duty * T;
                let mut previous = start;
                for tick in 1..=ticks {
                    let t = (cycle * ticks + tick) as f64 * h;
                    for end in [falling, t] {
                        if end > t || end <= previous {
                            continue;
                        }
                        while rows.peek().is_some_and(|r| {
                            r[0] <= end || (r[0] - end).abs() <= 8.0 * f64::EPSILON * end
                        }) {
                            let r = rows.next().unwrap();
                            let at = advance(case, x, previous, r[0].clamp(previous, end), duty);
                            for (i, c) in cols[..2].iter().enumerate() {
                                let error = r[*c] - at[2 * i];
                                peak[i] = peak[i].max(error.abs());
                                average[i] +=
                                    (error + last_error[i]) * (r[0] - last_record) / (2.0 * T);
                                last_error[i] = error;
                            }
                            last_record = r[0];
                        }
                        x = advance(case, x, previous, end, duty);
                        let error = 15.0 - x[2];
                        let change = 125.0 * error * (end - previous);
                        let trial = 0.025 * error + integral + change;
                        if !(trial > 0.65 && change > 0.0 || trial < 0.0 && change < 0.0) {
                            integral += change;
                        }
                        previous = end;
                    }
                }
                for i in 0..2 {
                    mean_max[i] = mean_max[i].max(average[i].abs());
                }
                assert!(
                    average.iter().all(|v| v.abs() <= 0.010),
                    "{cycle} {average:?}"
                );
                duty = (0.025 * (15.0 - x[2]) + integral).clamp(0.0, 0.65);
            }
            eprintln!("Feedback nonzero={nonzero} h={h:e} mean={mean_max:?} peak={peak:?}");
            assert!(rows.next().is_none());
            assert!(peak.iter().all(|v| *v <= 0.020), "{peak:?}");
            if !nonzero {
                let at = |w: &Waveform| {
                    let r = w.rows().find(|r| (r[0] - 50e-6).abs() < 1e-15).unwrap();
                    [r[cols[0]], r[cols[1]]]
                };
                let base = at(&wave);
                let mut prior = [f64::INFINITY; 2];
                for delta in [1e-3, 1e-4, 1e-5] {
                    let perturbed = at(&run(delta));
                    let diff = [
                        (perturbed[0] - base[0]).abs(),
                        (perturbed[1] - base[1]).abs(),
                    ];
                    assert!(diff[0] <= 1.01 * delta && diff[1] <= 12.5e-6 / C * delta + 1e-9);
                    for i in 0..2 {
                        assert!(diff[i] <= (0.11 * prior[i]).max(1e-9));
                    }
                    prior = diff;
                }
            }
        }
    }
}
#[test]
fn initial_sine_source_sets_the_current_of_an_aligned_capacitor() {
    let input = json!({"version":19,"simulation":{"timeStep_s":1e-6,"stopTime_s":3e-6},"layout":{},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"sine","parameters":{"frequency_Hz":60,"amplitude_V":100}},
        "C":{"type":"capacitor","parameters":{"initialVoltage_V":0,"capacitance_F":1e-6,"esr_ohm":0},"record":{"current":true}}},
        "nets":{"bus":["V.p","C.p"],"ground":["G.ref","V.n","C.n"]}});
    let w = simulate(
        &Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap(),
        || false,
    )
    .unwrap();
    assert!(
        (w.rows().next().unwrap()[channel(&w, "C_A")]
            - 1e-6 * 100.0 * 60.0 * std::f64::consts::TAU)
            .abs()
            < 1e-12
    );
}

fn initial_wave(input: &Value) -> Waveform {
    let document = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
    simulate(&document, || false).unwrap()
}

#[test]
fn end_state_restarts_an_aligned_buck_with_winding_and_series_resistance() {
    use litzsim_core::solver::simulate_with_end_state;
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    input["simulation"]["outputStep_s"] = json!(50e-9);
    input["parts"]["C1"]["parameters"]["esr_ohm"] = json!(0.2);
    input["parts"]["L1"]["parameters"]["dcr_ohm"] = json!(0.1);
    input["parts"]["C1"]["record"] = json!({"voltage":true, "current":true});
    let continuous = initial_wave(&input);
    input["simulation"]["stopTime_s"] = json!(800e-6);
    let doc = crate::document(&input);
    let ((_, warnings, _), end) = simulate_with_end_state(&doc, &mut None, |_| false).unwrap();
    let edit = end
        .apply(&doc, &doc.revision(), &doc.simulation_revision(), &warnings)
        .unwrap();
    let restarted = simulate(&edit.document, || false).unwrap();
    // Last row at each time is the right limit. Include the very first and
    // last times of the overlap, and do not hide a missing grid point.
    let grid = |wave: &Waveform| {
        let current = channel(wave, "L1_A");
        let voltage = channel(wave, "C1_V");
        let mut points = Vec::new();
        for row in wave.rows() {
            let tick = row[0] / 50e-9;
            assert!((tick - tick.round()).abs() <= 1e-6);
            let i = tick.round() as usize;
            if i == points.len() {
                points.push([0.; 2]);
            }
            assert_eq!(points.len(), i + 1);
            points[i] = [row[current], row[voltage]];
        }
        points
    };
    let (a, b) = (grid(&continuous), grid(&restarted));
    assert_eq!((a.len(), b.len()), (24001, 16001));
    for i in 0..=8000 {
        for j in 0..2 {
            let delta = (a[16000 + i][j] - b[i][j]).abs();
            assert!(delta <= 1e-10, "grid {i}, channel {j}: {delta:e}");
        }
    }
}

#[test]
fn end_state_rejects_a_partial_or_misidentified_set_and_an_unaligned_clock() {
    use litzsim_core::solver::{EndState, simulate_with_end_state};
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    input["simulation"]["stopTime_s"] = json!(20e-6);
    let check = |input: &Value, change: fn(&mut Value), reason, target| {
        let doc = crate::document(input);
        let ((_, warnings, _), end) = simulate_with_end_state(&doc, &mut None, |_| false).unwrap();
        let mut stored = serde_json::to_value(end).unwrap();
        change(&mut stored);
        let candidate: EndState = serde_json::from_value(stored).unwrap();
        let error = candidate
            .apply(&doc, &doc.revision(), &doc.simulation_revision(), &warnings)
            .err()
            .unwrap();
        assert_eq!(error.reason, Some(reason));
        assert_eq!(error.target_id.as_deref(), Some(target));
    };
    check(
        &input,
        |s| {
            let missing = s["storage"].as_array_mut().unwrap().pop().unwrap();
            assert_eq!(missing["partPath"], "L1");
        },
        "missingStorage",
        "L1",
    );
    check(
        &input,
        |s| s["storage"][1] = s["storage"][0].clone(),
        "invalidStorage",
        "C1",
    );
    check(
        &input,
        |s| s["storage"][0]["unit"] = json!("A"),
        "invalidStorage",
        "C1",
    );
    check(
        &input,
        |s| s["storage"][1]["direction"] = json!("n->p"),
        "invalidStorage",
        "L1",
    );
    input["simulation"]["stopTime_s"] = json!(22.5e-6);
    check(&input, |_| {}, "pwmPhase", "PWM");
    input["simulation"]["stopTime_s"] = json!(20e-6);
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!("0*Vin");
    check(&input, |_| {}, "initialExpression", "L1");
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0);
    input.as_object_mut().unwrap().remove("routes");
    input.as_object_mut().unwrap().remove("bends");
    input["parts"]["Cq"] = json!({"type":"capacitor",
        "parameters":{"capacitance_F":1e-9,"initialVoltage_V":0}});
    for (net, pin) in [("input", "Cq.p"), ("sw", "Cq.n")] {
        input["nets"][net].as_array_mut().unwrap().push(json!(pin));
    }
    check(&input, |_| {}, "capacitorLoop", "Cq");
    let closed: Value =
        serde_json::from_str(include_str!("../../../examples/buck-voltage-loop.litzsim")).unwrap();
    check(&closed, |_| {}, "unsupportedPart", "PI");
}

fn phase_capacitor(phase: f64, voltage: f64, meter: bool) -> Value {
    let mut input = json!({"version":36,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":3e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":10,"phase_deg":phase}},
        "C":{"type":"capacitor","parameters":{"initialVoltage_V":voltage,"capacitance_F":1e-6,"esr_ohm":0},"record":{"current":true}}},
        "nets":{"bus":["V.p","C.p"],"ground":["G.ref","V.n","C.n"]}});
    if meter {
        input["parts"]["AM"] = json!({"type":"ammeter","parameters":{}});
        input["nets"]["source"] = json!(["V.p", "AM.p"]);
        input["nets"]["bus"] = json!(["AM.n", "C.p"]);
    }
    input
}

#[test]
fn rounded_sine_initial_voltage_is_consistent_with_or_without_an_ammeter() {
    for (phase, voltage) in [
        (30., 5.),
        (45., 5. * std::f64::consts::SQRT_2),
        (60., 5. * 3_f64.sqrt()),
    ] {
        for meter in [false, true] {
            let wave = initial_wave(&phase_capacitor(phase, voltage, meter));
            let row = wave.rows().next().unwrap();
            let expected = 1e-6 * 10. * std::f64::consts::TAU * 1000. * phase.to_radians().cos();
            assert!((row[channel(&wave, "C_A")] - expected).abs() < 1e-9);
            if meter {
                assert!((row[channel(&wave, "AM_A")] - expected).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn truncated_sine_initial_voltage_still_uses_the_conflict_probe() {
    let expected = 1e-6 * (5. * std::f64::consts::SQRT_2 - 7.071) / (1e-6 * 1e-4);
    for meter in [false, true] {
        let wave = initial_wave(&phase_capacitor(45., 7.071, meter));
        let row = wave.rows().next().unwrap();
        assert!((row[channel(&wave, "C_A")] - expected).abs() < 1e-9);
    }
}

#[test]
fn rectifier_right_currents_follow_the_source_between_grid_points() {
    for (frequency, step, stop, initial, expected_pairs) in [
        (60., 1e-6, 85e-3, 0., 11),
        (1000., 3e-6, 10.2e-3, 0., 21),
        (1000., 0.7e-6, 5.1e-3, 0., 11),
        // A conflicting startup must not supply cached factors to a later aligned loop.
        (1000., 1e-6, 510e-6, 1., 2),
    ] {
        let mut input = phase_capacitor(0., initial, true);
        input["simulation"] = json!({"timeStep_s":step,"stopTime_s":stop});
        input["parts"]["V"]["parameters"]["frequency_Hz"] = json!(frequency);
        input["parts"]["V"]["record"] = json!({"current":true});
        input["parts"]["D"] = json!({"type":"diode","parameters":{}});
        input["parts"]["R"] = json!({"type":"resistor","parameters":{"resistance_ohm":100},"record":{"current":true}});
        input["nets"]["bus"] = json!(["AM.n", "C.p", "D.a"]);
        input["nets"]["load"] = json!(["D.k", "R.p"]);
        input["nets"]["ground"] = json!(["G.ref", "V.n", "C.n", "R.n"]);
        let wave = initial_wave(&input);
        let [c, v, r, m] = ["C_A", "V_A", "R_A", "AM_A"].map(|name| channel(&wave, name));
        if initial != 0. {
            assert!((wave.rows().next().unwrap()[c] + 10_000.).abs() < 1e-9);
        }
        let omega = std::f64::consts::TAU * frequency;
        let mut pairs = 0;
        for (left, right) in wave.rows().zip(wave.rows().skip(1)) {
            if right[0] > 0. && left[0] == right[0] {
                pairs += 1;
                let cap = 1e-6 * 10. * omega * (omega * right[0]).cos();
                let input = cap + right[r];
                assert!(
                    (right[c] - cap).abs() < 1e-9
                        && (right[v] + input).abs() < 1e-9
                        && (right[m] - input).abs() < 1e-9,
                    "{frequency} Hz, {step} s: {right:?}"
                );
            }
        }
        assert_eq!(pairs, expected_pairs);
    }
}

#[test]
fn diode_turn_off_does_not_reuse_the_startup_current_equation() {
    let mut input = phase_capacitor(0., 0., true);
    input["simulation"]["stopTime_s"] = json!(510e-6);
    input["parts"]["D"] = json!({"type":"diode","parameters":{}});
    input["parts"]["R"] = json!({"type":"resistor","parameters":{"resistance_ohm":100}});
    input["parts"]["B"] = json!({"type":"dc","parameters":{"voltage_V":5}});
    input["nets"]["bus"] = json!(["AM.n", "C.p", "D.a"]);
    input["nets"]["load"] = json!(["D.k", "R.p"]);
    input["nets"]["bias"] = json!(["R.n", "B.p"]);
    input["nets"]["ground"] = json!(["G.ref", "V.n", "C.n", "B.n"]);
    let wave = initial_wave(&input);
    // At 150 degrees the diode returns to the startup mode. Reusing its
    // startup matrix would read the 5 V voltage RHS as a current in amps.
    let off = 150. / 360. / 1000.;
    let mut rows = wave.rows().peekable();
    let right = loop {
        let left = rows.next().expect("missing turn-off pair");
        if (left[0] - off).abs() < 1e-6 && rows.peek().is_some_and(|r| r[0] == left[0]) {
            break rows.next().unwrap();
        }
    };
    let peak = 1e-6 * 10. * std::f64::consts::TAU * 1000.;
    assert!(right[channel(&wave, "C_A")].abs() <= peak + 1e-6);
    let expected = peak * (std::f64::consts::TAU * 1000. * right[0]).cos();
    assert!((right[channel(&wave, "C_A")] - expected).abs() < 1e-9);
}

#[test]
fn series_capacitors_share_the_initial_current_with_opposite_meter_directions() {
    let mut input = json!({"version":36,"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-5},"layout":{},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":10},"record":{"current":true}},
        "C1":{"type":"capacitor","parameters":{"initialVoltage_V":0,"capacitance_F":1e-6,"esr_ohm":0},"record":{"current":true}},
        "C2":{"type":"capacitor","parameters":{"initialVoltage_V":0,"capacitance_F":2e-6,"esr_ohm":0},"record":{"current":true}}},
        "nets":{"bus":["V.p","C1.p"],"mid":["C1.n","C2.n"],"ground":["G.ref","V.n","C2.p"]}});
    let wave = initial_wave(&input);
    let row = wave.rows().next().unwrap();
    let current = 10. * std::f64::consts::TAU * 1000. / (1. / 1e-6 + 1. / 2e-6);
    for (name, sign) in [("C1_A", 1.), ("C2_A", -1.), ("V_A", -1.)] {
        assert!((row[channel(&wave, name)] - sign * current).abs() < 1e-9);
    }

    // Two independent loops share C1. The two 2 µF branches in parallel
    // make 4 µF in series with 1 µF, and split the current equally.
    input["parts"]["C3"] = input["parts"]["C2"].clone();
    input["nets"]["mid"]
        .as_array_mut()
        .unwrap()
        .push(json!("C3.n"));
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("C3.p"));
    let wave = initial_wave(&input);
    let row = wave.rows().next().unwrap();
    let current = 10. * std::f64::consts::TAU * 1000. / (1. / 1e-6 + 1. / 4e-6);
    for (name, fraction) in [("C1_A", 1.), ("C2_A", -0.5), ("C3_A", -0.5), ("V_A", -1.)] {
        assert!((row[channel(&wave, name)] - fraction * current).abs() < 1e-9);
    }
}

#[test]
fn conflicting_dc_start_keeps_the_probe_and_restart_currents() {
    let input = json!({"version":36,"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-5},"layout":{},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"dc","parameters":{"voltage_V":5}},
        "C":{"type":"capacitor","parameters":{"initialVoltage_V":0,"capacitance_F":1e-6,"esr_ohm":0},"record":{"current":true}}},
        "nets":{"bus":["V.p","C.p"],"ground":["G.ref","V.n","C.n"]}});
    let wave = initial_wave(&input);
    let current = channel(&wave, "C_A");
    // The probe sees the entire jump. The first BE half step charges C,
    // so the recorded end of the second half step already sees zero.
    let peak = 1e-6 * 5. / (1e-6 * 1e-4);
    assert_eq!(wave.rows().count(), 11);
    for (i, row) in wave.rows().enumerate() {
        assert!((row[0] - i as f64 * 1e-6).abs() < 1e-15);
        let expected = if i == 0 { peak } else { 0. };
        assert!((row[current] - expected).abs() <= 1e-9_f64.max(expected * 1e-12));
    }
}

#[test]
fn initial_capacitor_current_reaches_the_first_sample_and_pwm_latch() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck-voltage-loop.litzsim")).unwrap();
    input.as_object_mut().unwrap().remove("routes");
    input["simulation"]["stopTime_s"] = json!(1e-6);
    input["parts"]["VS"] = json!({"type":"currentSensor","parameters":{"gain":40}});
    input["parts"]["VX"] =
        json!({"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":10}});
    input["parts"]["CX"] = json!({"type":"capacitor","parameters":{"initialVoltage_V":0,"capacitance_F":1e-6,"esr_ohm":0},"record":{"current":true}});
    for net in input["nets"].as_object_mut().unwrap().values_mut() {
        let pins = net.as_array_mut().unwrap();
        pins.retain(|pin| pin != "VS.p" && pin != "VS.n");
        if pins.contains(&json!("V1.n")) {
            pins.extend([json!("VX.n"), json!("CX.n")]);
        }
    }
    input["nets"]["aux"] = json!(["VX.p", "VS.p"]);
    input["nets"]["cap"] = json!(["VS.n", "CX.p"]);
    let wave = initial_wave(&input);
    let row = wave.rows().next().unwrap();
    let current = 1e-6 * 10. * std::f64::consts::TAU * 1000.;
    let error = 2.5 - 40. * current;
    assert!((row[channel(&wave, "CX_A")] - current).abs() < 1e-9);
    assert!((row[channel(&wave, "ERR_out")] - error).abs() < 1e-9);
    // Negative error and zero integral clamp the duty to its lower limit.
    assert_eq!(row[channel(&wave, "PI_out")], 0.);
    assert_eq!(row[channel(&wave, "PWM_out")], 0.);
}

#[test]
fn bidirectional_parallel_groups_keep_voltage_and_direction_at_edges() {
    for anti_parallel in [false, true] {
        for supply in [-1.0_f64, 0.0, 1.0] {
            let mut input = json!({"version":19,"simulation":{"timeStep_s":1e-7,"stopTime_s":1e-5},"layout":{},
            "parts":{"G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":supply}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1}},
            "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}}},
            "nets":{"supply":["V.p","R.p"],"sw":["R.n","D.a"],"ground":["G.ref","V.n","D.k"]}});
            let (name, upper, lower) = if anti_parallel {
                input["parts"]["B"] =
                    json!({"type":"diode","parameters":{},"record":{"current":true}});
                ("B_A", "B.k", "B.a")
            } else {
                input["parts"]["Q"] =
                    json!({"type":"nmos","parameters":{},"record":{"current":true}});
                input["parts"]["P"] = json!({"type":"pwm","parameters":{"frequency_Hz":100000,"duty":0.5},"record":{"output":true}});
                input["nets"]["gate"] = json!(["P.out", "Q.g"]);
                ("Q_A", "Q.s", "Q.d")
            };
            input["nets"]["sw"]
                .as_array_mut()
                .unwrap()
                .push(json!(upper));
            input["nets"]["ground"]
                .as_array_mut()
                .unwrap()
                .push(json!(lower));
            let w = simulate(
                &Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap(),
                || false,
            )
            .unwrap();
            for row in w.rows() {
                let driven = !anti_parallel && row[channel(&w, "P_out")] == 1.0;
                let diode = row[channel(&w, "D_A")];
                let other = row[channel(&w, name)];
                let voltage = row[channel(&w, "D_V")];
                let load = input["parts"]["R"]["parameters"]["resistance_ohm"]
                    .as_f64()
                    .unwrap();
                let ideal_current = supply / load;
                let on_drop = 2.0 * ideal_current.abs() * SWITCH_ON_OHMS;
                let leakage = 2.0 * supply.abs() / SWITCH_OFF_OHMS;
                let (expected, limits) = if anti_parallel {
                    (
                        [0.0, ideal_current.max(0.0), (-ideal_current).max(0.0)],
                        [on_drop, on_drop / load + leakage, on_drop / load + leakage],
                    )
                } else if supply >= 0.0 {
                    (
                        [0.0, ideal_current / 2.0, -ideal_current / 2.0],
                        [on_drop, on_drop / load + leakage, on_drop / load + leakage],
                    )
                } else if driven {
                    (
                        [0.0, 0.0, -ideal_current],
                        [on_drop, leakage, on_drop / load + leakage],
                    )
                } else {
                    ([supply, 0.0, 0.0], [2.0 * leakage * load, leakage, leakage])
                };
                for ((actual, expected), limit) in [voltage, diode, other]
                    .into_iter()
                    .zip(expected)
                    .zip(limits)
                {
                    let error = (actual - expected).abs();
                    assert!(
                        error <= limit,
                        "anti_parallel={anti_parallel}, supply={supply}, driven={driven}: {actual:e} vs {expected:e}, error {error:e} > {limit:e}"
                    );
                }
            }
        }
    }
}

#[test]
fn bridge_stop_and_recording_stride_preserve_the_electrical_solution() {
    let end = 500e-6_f64;
    let run = |stop: f64, sparse: bool| {
        let mut input = fixture(Circuit::Bridge(0.0), false, 100e-9);
        input["simulation"]["stopTime_s"] = json!(stop);
        if sparse {
            input["simulation"]["outputStep_s"] = json!(1e-6);
        }
        simulate(
            &Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap(),
            || false,
        )
        .unwrap()
    };
    let reference = run(end, false);
    let last = reference.rows().last().unwrap();
    for stop in [end.next_down(), end, end.next_up()] {
        for sparse in [false, true] {
            let w = run(stop, sparse);
            let mut full = reference.rows().peekable();
            for row in w.rows() {
                if row[0] == stop {
                    continue;
                }
                while full.peek().is_some_and(|r| r[0] < row[0]) {
                    full.next();
                }
                let expected = full.next().unwrap();
                assert_eq!(row, expected);
            }
            let actual = w.rows().last().unwrap();
            assert_eq!(actual[0], stop);
            for (&a, &b) in actual[1..].iter().zip(&last[1..]) {
                assert!((a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0));
            }
        }
    }
}

#[test]
fn review_sensor_ground_is_a_voltage_reference_on_either_net() {
    for ground in ["b", "mid"] {
        let mut input = json!({"version":19,"simulation":{"timeStep_s":1e-7,"stopTime_s":1e-6},"layout":{},
            "parts":{"G":{"type":"ground","parameters":{}},"V":{"type":"dc","parameters":{"voltage_V":1}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":1}},
                "D1":{"type":"diode","parameters":{},"record":{"current":true}},
                "D2":{"type":"diode","parameters":{},"record":{"current":true}},
                "S":{"type":"currentSensor","parameters":{"gain":1},"record":{"output":true}}},
            "nets":{"v":["V.p","R.p"],"a":["R.n","D1.a","D2.a"],"mid":["D1.k","S.p"],"b":["D2.k","S.n","V.n"]}});
        input["nets"][ground]
            .as_array_mut()
            .unwrap()
            .push(json!("G.ref"));
        let w = simulate(
            &Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap(),
            || false,
        )
        .unwrap();
        // Two equal diode branches share the current through the 1-ohm load.
        let load = input["parts"]["R"]["parameters"]["resistance_ohm"]
            .as_f64()
            .unwrap();
        let per_diode = 1.0 / (2.0 * load);
        let limit = per_diode * SWITCH_ON_OHMS / (2.0 * load);
        for row in w.rows() {
            for id in ["D1_A", "D2_A", "S_out"] {
                assert!(
                    (row[channel(&w, id)] - per_diode).abs() <= limit,
                    "{ground} {id}: {row:?}"
                );
            }
        }
    }
}

fn buck_with_sine_capacitor(frequency: u32) -> Value {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
    input.as_object_mut().unwrap().remove("routes");
    input["simulation"] = json!({"timeStep_s":1e-7,"stopTime_s":500e-6});
    input["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(frequency);
    input["parts"]["VX"] =
        json!({"type":"sine","parameters":{"amplitude_V":10,"frequency_Hz":1000}});
    input["parts"]["CX"] = json!({"type":"capacitor","parameters":{"capacitance_F":1e-4,"initialVoltage_V":0,"esr_ohm":0},"record":{"current":true,"voltage":true}});
    input["nets"]["aux"] = json!(["VX.p", "CX.p"]);
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VX.n"), json!("CX.n")]);
    input
}

#[test]
fn review_sine_capacitor_history_is_independent_of_buck_edges() {
    for frequency in [9500, 10000] {
        let input = buck_with_sine_capacitor(frequency);
        let run = |input: &Value| {
            simulate(
                &Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap(),
                || false,
            )
        };
        let w = run(&input).unwrap();
        let omega = std::f64::consts::TAU * 1000.0;
        for row in w.rows() {
            let phase = omega * row[0];
            assert!((row[channel(&w, "CX_V")] - 10.0 * phase.sin()).abs() < 1e-12);
            // A backward-Euler interval reports its secant current, bounded
            // by half the maximum second derivative times the interval.
            assert!(
                (row[channel(&w, "CX_A")] - 1e-3 * omega * phase.cos()).abs()
                    <= 0.5e-3 * omega * omega * 1e-7 + 1e-8
            );
        }
        let last = w.rows().last().unwrap();
        assert_eq!(last[0], 500e-6);
        assert!((last[channel(&w, "CX_A")] + 1e-3 * omega).abs() < 1e-6);
    }
}

#[test]
fn signed_source_loop_preserves_capacitor_voltage_across_pwm_edges() {
    let mut d: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
    d.as_object_mut().unwrap().remove("routes");
    d["simulation"] = json!({"timeStep_s":1e-7,"stopTime_s":5e-4});
    d["parts"]["VX"] = json!({"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":10}});
    d["parts"]["VB"] = json!({"type":"dc","parameters":{"voltage_V":2}});
    d["parts"]["CX"] = json!({"type":"capacitor","parameters":{"capacitance_F":1e-4,"initialVoltage_V":-2,"esr_ohm":0},"record":{"voltage":true}});
    d["nets"]["junction"] = json!(["VX.p", "VB.p"]);
    d["nets"]["aux"] = json!(["VB.n", "CX.p"]);
    d["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VX.n"), json!("CX.n")]);
    let w = simulate(
        &Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap(),
        || false,
    )
    .unwrap();
    for row in w.rows() {
        assert!(
            (row[channel(&w, "CX_V")]
                - (10.0 * (std::f64::consts::TAU * 1000.0 * row[0]).sin() - 2.0))
                .abs()
                < 1e-12
        );
    }
}

fn voltage_tie_fixture(a: f64, series: bool, reconnect: f64, step: f64, capacitance: f64) -> Value {
    let mut d = json!({"version":19,"layout":{},"simulation":{"timeStep_s":step,"stopTime_s":500e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
          "V":{"type":"dc","parameters":{"voltage_V":1}},
          "A":{"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":a}},
          "B":{"type":"dc","parameters":{"voltage_V":if series {a} else {1.0}}},
          "C":{"type":"capacitor","parameters":{"capacitance_F":capacitance,"initialVoltage_V":1,"esr_ohm":0},"record":{"voltage":true,"current":true}},
          "SA":{"type":"timedSwitch","parameters":{"initiallyClosed":1,"switchTime_s":250e-6}},
          "SB":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":reconnect}}},
        "nets":{"g":["G.ref","V.n","C.n"],"dc":["V.p","A.n"],"a":["A.p","SA.p"],"b":["B.p","SB.p"],"c":["SA.n","SB.n","C.p"]}});
    d["nets"][if series { "dc" } else { "g" }]
        .as_array_mut()
        .unwrap()
        .push(json!("B.n"));
    d
}

#[test]
fn voltage_tie_survives_switching_and_an_unloaded_hold() {
    let step = 1e-7;
    let capacitance = 1e-4;
    let open_at = 250e-6;
    let omega = 1000.0 * std::f64::consts::TAU;
    let tau = SWITCH_ON_OHMS * capacitance;
    let retained = tau / (tau + step);
    let on_steps = (open_at / step) as i32;
    // Roundoff at zero current uses the largest ideal sinusoidal current
    // in the fixture matrix as the channel scale.
    let current_roundoff = 1e-12 * capacitance * 0.25 * omega;
    for (amplitude, series) in [(1e-18, true), (1e-18, false), (0.2, true), (0.25, true)] {
        let peak = 1.0 + amplitude;
        // At the sine crest the earlier driving voltages are at most
        // a*(omega*n*h)^2/2 below the peak. A BE step would carry the
        // n-th earlier value with weight (1-q)*q^n, where q is bounded by
        // retained. That first-order lag bounds the second-order step's.
        let crest_lag = 0.5 * amplitude * (omega * step).powi(2) * retained * (1.0 + retained)
            / (1.0 - retained).powi(2)
            + amplitude * retained.powi(on_steps);
        for reconnect in [250e-6, 350e-6] {
            let input = voltage_tie_fixture(amplitude, series, reconnect, step, capacitance);
            let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
            let wave = simulate(&doc, || false).unwrap();
            let [voltage, current] = ["C_V", "C_A"].map(|name| channel(&wave, name));
            let last = wave.rows().last().unwrap();
            let expected = if series { peak } else { 1.0 };
            let case = format!("amplitude={amplitude}, series={series}, reconnect={reconnect}");
            assert_eq!(last[0], 500e-6);
            assert!(
                (last[voltage] - expected).abs() <= 1e-12,
                "{case}: {last:?}"
            );
            let mut holding = wave
                .rows()
                .filter(|row| open_at < row[0] && row[0] < reconnect)
                .peekable();
            if reconnect > open_at {
                assert!(holding.peek().is_some(), "{case}: missing hold samples");
            }
            for row in holding {
                let elapsed = row[0] - open_at;
                // Only SA's source moves away from the crest. A one-step
                // shift upper-bounds the integral of its leakage into C.
                let source_deficit = 0.5 * amplitude * (omega * elapsed).powi(2);
                let drift = amplitude * omega.powi(2) * (elapsed + step).powi(3)
                    / (6.0 * SWITCH_OFF_OHMS * capacitance);
                let voltage_limit = crest_lag + drift + 2e-12;
                let current_limit =
                    (source_deficit + 2.0 * voltage_limit) / SWITCH_OFF_OHMS + current_roundoff;
                let voltage_error = (row[voltage] - peak).abs();
                assert!(
                    voltage_error <= voltage_limit && row[current].abs() <= current_limit,
                    "{case}: {row:?}, voltage error {voltage_error:e}, limits {voltage_limit:e} V / {current_limit:e} A"
                );
            }
        }
    }
}

const CAPACITOR_IDS: [[&str; 3]; 6] = [
    ["A", "B", "C"],
    ["A", "C", "B"],
    ["B", "A", "C"],
    ["B", "C", "A"],
    ["C", "A", "B"],
    ["C", "B", "A"],
];

#[test]
fn canonical_parallel_voltage_survives_a_renamed_net_and_the_next_switch() {
    let mut failures = Vec::new();
    for names in CAPACITOR_IDS {
        let [a, b, c] = names;
        for common in ["v", "a"] {
            for sign in [1.0, -1.0] {
                for reverse_b in [false, true] {
                    let pair = sign * (400.0 + 400.0000000003) / 2.0;
                    let third = sign * 399.9999999998;
                    let (bp, bn, orient) = if reverse_b {
                        ("n", "p", -1.0)
                    } else {
                        ("p", "n", 1.0)
                    };
                    let mut d = json!({"version":19,"layout":{},"parts":{"G":{"type":"ground","parameters":{}},"V":{"type":"dc","parameters":{"voltage_V":sign}},
                      "S":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":5e-7}}},
                      "nets":{"g":["G.ref","V.n"],"u":[format!("{a}.p"),format!("{b}.{bp}"),"S.p"],"x":[format!("{c}.p"),"S.n"]}});
                    d["nets"][common] = json!([
                        "V.p",
                        format!("{a}.n"),
                        format!("{b}.{bn}"),
                        format!("{c}.n")
                    ]);
                    for (id, v) in [
                        (a, sign * 400.0),
                        (b, orient * sign * 400.0000000003),
                        (c, third),
                    ] {
                        d["parts"][id] = json!({"type":"capacitor","parameters":{"capacitance_F":1e-4,"esr_ohm":0,"initialVoltage_V":v},"record":{"voltage":true}});
                    }
                    for stop in [4e-7, 1e-6] {
                        d["simulation"] = json!({"timeStep_s":1e-7,"stopTime_s":stop});
                        let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
                        let expected = if stop < 5e-7 {
                            pair
                        } else {
                            (pair + third) * 0.5
                        };
                        let result = simulate(&doc, || false);
                        let actual = result.map(|w| {
                            let row = w.rows().last().unwrap();
                            assert_eq!(row[0], stop);
                            [
                                row[channel(&w, &format!("{a}_V"))],
                                orient * row[channel(&w, &format!("{b}_V"))],
                                row[channel(&w, &format!("{c}_V"))],
                            ]
                        });
                        let wanted = [
                            expected,
                            expected,
                            if stop < 5e-7 { third } else { expected },
                        ];
                        if !actual.as_ref().is_ok_and(|values| {
                            values
                                .iter()
                                .zip(wanted)
                                .all(|(a, b)| (a - b).abs() <= 1e-12 * b.abs())
                        }) {
                            failures.push(format!("{names:?}, {common}, {sign}, reverse={reverse_b}, stop={stop}: {actual:?}, expected {wanted:?}"));
                        }
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches; first: {:?}",
        failures.len(),
        failures.first()
    );
}
