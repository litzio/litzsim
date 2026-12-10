use litzsim_core::solver::simulate;
mod common;

use common::exact_wave;
use litzsim_core::{circuit::Document, solver::simulate_exact, waves::Waveform};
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
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    d["layout"] = json!({});
    d.as_object_mut().unwrap().remove("bends");
    d["simulation"] =
        json!({"integrationMethod":"backwardEuler","timeStep_s":h,"stopTime_s":500e-6});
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
fn diode_bounded_voltmeter_uses_the_nearest_feasible_potential() {
    for (low, high, expected) in [(1.0, 5.0, 1.0), (-5.0, -1.0, -1.0), (-1.0, 5.0, 0.0)] {
        let value = json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-7,"stopTime_s":2e-7},
            "parts":{"G":{"type":"ground","parameters":{}},"LOW":{"type":"dc","parameters":{"voltage_V":low}},
                "HIGH":{"type":"dc","parameters":{"voltage_V":high}},
                "DA":{"type":"diode","parameters":{}},"DB":{"type":"diode","parameters":{}},
                "VM":{"type":"voltmeter","parameters":{}}},
            "nets":{"ground":["G.ref","LOW.n","HIGH.n","VM.n"],"low":["LOW.p","DA.a"],
                "meter":["DA.k","DB.a","VM.p"],"high":["DB.k","HIGH.p"]}});
        let w = exact_wave(
            &Document::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap(),
            || false,
        )
        .unwrap();
        for row in w.rows() {
            assert_eq!(row[channel(&w, "VM_V")], expected);
        }
    }
}
#[test]
#[ignore = "#536: the initial current of the source-connected capacitor is zero"]
fn initial_sine_source_sets_the_current_of_an_aligned_capacitor() {
    let input = json!({"version":16,"simulation":{"timeStep_s":1e-6,"stopTime_s":3e-6},"layout":{},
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

#[test]
fn bidirectional_parallel_groups_keep_voltage_and_direction_at_edges() {
    for anti_parallel in [false, true] {
        for supply in [-1.0_f64, 0.0, 1.0] {
            let mut input = json!({"version":16,"simulation":{"timeStep_s":1e-7,"stopTime_s":1e-5},"layout":{},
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
        let mut input = json!({"version":16,"simulation":{"timeStep_s":1e-7,"stopTime_s":1e-6},"layout":{},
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
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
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
#[ignore = "#536: source-connected capacitor current depends on the switching history"]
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
fn sine_capacitor_rejects_an_initial_voltage_mismatch() {
    for frequency in [9500, 10000] {
        let mut input = buck_with_sine_capacitor(frequency);
        input["parts"]["CX"]["parameters"]["initialVoltage_V"] = json!(1e-18);
        let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(exact_wave(&document, || false).is_err());
    }
}

#[test]
fn signed_source_loop_preserves_capacitor_voltage_across_pwm_edges() {
    let mut d: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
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

#[test]
fn new_voltage_constraint_rejects_a_real_charge_mismatch_at_the_edge() {
    let d = json!({"version":16,"layout":{},"simulation":{"integrationMethod":"backwardEuler","timeStep_s":1e-7,"stopTime_s":1e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
          "C":{"type":"capacitor","parameters":{"capacitance_F":1e-4,"initialVoltage_V":1e-18,"esr_ohm":0}},
          "SW":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":1e-6}}},
        "nets":{"v":["C.p","SW.p"],"g":["G.ref","C.n","SW.n"]}});
    let error = exact_wave(
        &Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap(),
        || false,
    )
    .unwrap_err();
    assert_eq!(error.code, "singularCircuit");
    assert!(
        error.message.contains("at 0.000001 s")
            && error.message.contains("SW")
            && error.message.contains("C")
    );
}

fn voltage_tie_fixture(a: f64, series: bool, reconnect: f64, step: f64, capacitance: f64) -> Value {
    let mut d = json!({"version":16,"layout":{},"simulation":{"integrationMethod":"backwardEuler","timeStep_s":step,"stopTime_s":500e-6},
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
        // a*(omega*n*h)^2/2 below the peak. BE carries the n-th earlier
        // value with weight (1-q)*q^n, where q is bounded by retained.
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
                // shift upper-bounds the BE sum of its leakage into C.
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

#[test]
fn exact_voltage_mismatch_reports_the_switched_capacitor_path() {
    for amplitude in [0.2, 0.25] {
        for reconnect in [250e-6, 350e-6] {
            let input = voltage_tie_fixture(amplitude, false, reconnect, 1e-7, 1e-4);
            let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
            let error = exact_wave(&doc, || false).unwrap_err();
            assert_eq!(error.code, "singularCircuit");
            let (_, ids) = error
                .message
                .split_once(&format!("at {reconnect} s: "))
                .unwrap();
            let ids: Vec<_> = ids.split(", ").collect();
            assert!(
                ["B", "C", "SB"].iter().all(|id| ids.contains(id)),
                "{ids:?}"
            );
        }
    }
}

#[test]
fn relative_voltage_tie_includes_its_boundary_and_commits_one_voltage() {
    for source in [1e12, -1e12] {
        for difference in [1.0, 1.25] {
            let stored = source - difference * f64::signum(source);
            let d = json!({"version":16,"layout":{},"simulation":{"integrationMethod":"backwardEuler","timeStep_s":1e-7,"stopTime_s":1e-6},
                "parts":{"G":{"type":"ground","parameters":{}},
                    "V":{"type":"dc","parameters":{"voltage_V":source}},
                    "C":{"type":"capacitor","parameters":{"capacitance_F":1e-4,"initialVoltage_V":stored,"esr_ohm":0},"record":{"voltage":true,"current":true}}},
                "nets":{"v":["V.p","C.p"],"g":["G.ref","V.n","C.n"]}});
            let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
            let result = exact_wave(&doc, || false);
            if difference > 1.0 {
                assert_eq!(result.unwrap_err().code, "singularCircuit");
            } else {
                let w = result.unwrap();
                for row in w.rows() {
                    assert_eq!(
                        row[channel(&w, "C_A")],
                        0.0,
                        "a tie must not create a charging pulse"
                    );
                    assert_eq!(row[channel(&w, "C_V")], source);
                }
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
fn voltage_groups_are_invariant_under_all_capacitor_id_permutations() {
    let mut failures = Vec::new();
    for (triangle, offset, acceptable) in [
        (false, 3e-10, false),
        (true, 1e-10, true),
        (false, 1e-10, true),
        (true, 6e-10, false),
    ] {
        for switched in [false, true] {
            for sign in [1.0, -1.0] {
                let mut representative = None;
                for names in CAPACITOR_IDS {
                    let mut d = json!({"version":16,"layout":{},"simulation":{"integrationMethod":"backwardEuler","timeStep_s":1e-7,"stopTime_s":1e-6},
                        "parts":{"G":{"type":"ground","parameters":{}}},"nets":{"g":["G.ref"]}});
                    let voltages = if triangle {
                        [400.0, 1.0, 401.0 + offset]
                    } else {
                        [400.0, 400.0 + offset, 400.0 - offset]
                    };
                    let mut connect = |net: &str, pin: String| {
                        d["nets"]
                            .as_object_mut()
                            .unwrap()
                            .entry(net)
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .unwrap()
                            .push(json!(pin));
                    };
                    let bus = if switched {
                        ["lo", "mid", "hi"]
                    } else {
                        ["lo"; 3]
                    };
                    let ends = if triangle {
                        [
                            ("lo", "g"),
                            (if switched { "mid" } else { "hi" }, "lo"),
                            ("hi", "g"),
                        ]
                    } else {
                        bus.map(|net| (net, "g"))
                    };
                    for (id, (p, n)) in names.into_iter().zip(ends) {
                        connect(p, format!("{id}.p"));
                        connect(n, format!("{id}.n"));
                    }
                    let links = if switched && triangle {
                        vec![("S", "mid", "hi")]
                    } else if switched {
                        vec![("S", "lo", "mid"), ("T", "mid", "hi")]
                    } else {
                        vec![]
                    };
                    for &(id, p, n) in &links {
                        connect(p, format!("{id}.p"));
                        connect(n, format!("{id}.n"));
                    }
                    for &(id, _, _) in &links {
                        d["parts"][id] = json!({"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":5e-7}});
                    }
                    for (id, v) in names.into_iter().zip(voltages) {
                        d["parts"][id] = json!({"type":"capacitor","parameters":{"capacitance_F":1e-4,"esr_ohm":0,"initialVoltage_V":sign*v},"record":{"voltage":true}});
                    }
                    let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
                    let result = exact_wave(&doc, || false);
                    let passed = match &result {
                        Ok(w) => {
                            let event = if switched { 5e-7 } else { 0.0 };
                            let row = w.rows().filter(|r| r[0] == event).last().unwrap();
                            let values = names.map(|id| row[channel(w, &format!("{id}_V"))]);
                            // For a triangle, the minimum squared correction splits
                            // its signed KVL residual equally between the three drops.
                            let delta = (voltages[2] - 400.0 - 1.0) / 3.0;
                            let expected = if triangle {
                                [400.0 + delta, 1.0 + delta, voltages[2] - delta]
                            } else {
                                [400.0; 3]
                            };
                            // The recorded drops subtract two rounded node voltages.
                            let matches_projection =
                                values.iter().zip(expected).all(|(v, expected)| {
                                    (v - sign * expected).abs()
                                        <= 2.0 * (401.0_f64.next_up() - 401.0)
                                });
                            let reference = representative.get_or_insert(values);
                            acceptable
                                && w.rows().last().unwrap()[0] == 1e-6
                                && matches_projection
                                && *reference == values
                                && (triangle || values.iter().all(|&v| v == values[0]))
                        }
                        Err(e) => {
                            let at = if switched { "0.0000005" } else { "0" };
                            let ids =
                                e.message
                                    .split_once(&format!(" at {at} s: "))
                                    .map(|(_, s)| {
                                        s.split(", ").collect::<std::collections::BTreeSet<_>>()
                                    });
                            let expected =
                                names.into_iter().chain(links.iter().map(|l| l.0)).collect();
                            !acceptable && e.code == "singularCircuit" && ids == Some(expected)
                        }
                    };
                    if !passed {
                        failures.push(format!("triangle={triangle}, offset={offset}, switched={switched}, sign={sign}, {names:?}: {:?}",result.err().map(|e|e.message)));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn voltage_conflict_reports_the_conducting_diode_path() {
    for (offset, parallel) in [(2e-10, false), (6e-10, false), (6e-10, true)] {
        let mut d = json!({"version":16,"layout":{},"simulation":{"integrationMethod":"backwardEuler","timeStep_s":1e-7,"stopTime_s":1e-6},
            "parts":{"G":{"type":"ground","parameters":{}},"V":{"type":"dc","parameters":{"voltage_V":400}},
            "D":{"type":"diode","parameters":{}},"R":{"type":"resistor","parameters":{"resistance_ohm":400}},
            "C":{"type":"capacitor","parameters":{"capacitance_F":1e-4,"esr_ohm":0,"initialVoltage_V":400.0-offset}}},
            "nets":{"g":["G.ref","R.n","V.n","C.n"],"v":["V.p","D.a"],"out":["D.k","R.p","C.p"]}});
        let mut expected = vec!["C", "D", "V"];
        if parallel {
            d["parts"]["D2"] = json!({"type":"diode","parameters":{}});
            d["parts"]["S"] = json!({"type":"currentSensor","parameters":{"gain":1}});
            d["nets"]["v"].as_array_mut().unwrap().push(json!("D2.a"));
            d["nets"]["mid"] = json!(["D2.k", "S.p"]);
            d["nets"]["out"].as_array_mut().unwrap().push(json!("S.n"));
            expected.extend(["D2", "S"]);
        }
        // A separate, consistent loop shares ground only.
        d["parts"]["Vaux"] = json!({"type":"dc","parameters":{"voltage_V":1}});
        d["parts"]["Caux"] = json!({"type":"capacitor","parameters":{"capacitance_F":1e-4,"esr_ohm":0,"initialVoltage_V":1}});
        d["nets"]["aux"] = json!(["Vaux.p", "Caux.p"]);
        d["nets"]["g"]
            .as_array_mut()
            .unwrap()
            .extend([json!("Vaux.n"), json!("Caux.n")]);
        let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
        let result = exact_wave(&doc, || false);
        if offset < 4e-10 {
            result.unwrap();
            let (_, _, _, audit) = simulate_exact(&doc, true, |_| false).unwrap();
            let audit = audit.unwrap();
            assert!(audit.mode_search.startup.exact_certifications > 0);
            // The unreconciled capacitor RHS differs by 2e-10 V.
            assert!(audit.linear_residual.maximum.unwrap().eta < 1e-15);
            let jump = audit.max_capacitor_voltage_jump.unwrap();
            assert_eq!(jump.part_ids, ["C"]);
            assert_eq!(jump.time_s, 0.0);
            assert!(jump.value > 1e-10);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, "singularCircuit", "{}", error.message);
            let (_, ids) = error.message.split_once(" at 0 s: ").unwrap();
            assert_eq!(
                ids.split(", ").collect::<std::collections::BTreeSet<_>>(),
                expected.into_iter().collect()
            );
        }
    }
}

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
                    let mut d = json!({"version":16,"layout":{},"parts":{"G":{"type":"ground","parameters":{}},"V":{"type":"dc","parameters":{"voltage_V":sign}},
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
                        d["simulation"] = json!({"integrationMethod":"backwardEuler","timeStep_s":1e-7,"stopTime_s":stop});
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

// Two 400 V buses share only the reference for their capacitor pairs.
fn return_wiring(kind: &str, returns: &[&[&str]], spread: f64) -> Value {
    let mut d = json!({"version":16,"layout":{},"simulation":{"integrationMethod":"backwardEuler","timeStep_s":1e-7,"stopTime_s":1e-6},
        "parts":{"G":{"type":"ground","parameters":{}}},"nets":{"g":["G.ref"],"h1":["A.p","B.p"],"h2":["C.p","D.p"]}});
    for (id, v) in [
        ("A", 400.0),
        ("B", 400.0 + spread),
        ("C", 400.0),
        ("D", 400.0 - 3e-10),
    ] {
        d["parts"][id] = json!({"type":"capacitor","parameters":{"initialVoltage_V":v,"capacitance_F":1e-4,"esr_ohm":0},"record":{"voltage":true}});
        let net = returns
            .iter()
            .position(|pins| pins.contains(&id))
            .map_or_else(|| "g".to_owned(), |i| format!("return{i}"));
        let taps = d["nets"]
            .as_object_mut()
            .unwrap()
            .entry(&net)
            .or_insert_with(|| json!([]));
        taps.as_array_mut().unwrap().push(json!(format!("{id}.n")));
        // The same two bias resistors are present in every forward-diode wiring.
        if kind == "diode" && matches!(id, "B" | "D") {
            let bias = format!("V{id}");
            let r = format!("R{id}");
            taps.as_array_mut().unwrap().push(json!(format!("{r}.n")));
            d["parts"][&bias] =
                json!({"type":"dc","parameters":{"voltage_V":if id=="B" {-2} else {1}}});
            d["parts"][&r] = json!({"type":"resistor","parameters":{"resistance_ohm":1}});
            d["nets"][&bias] = json!([format!("{bias}.p"), format!("{r}.p")]);
            d["nets"]["g"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{bias}.n")));
        }
    }
    for (i, pins) in returns.iter().enumerate() {
        let id = format!("Z{i}");
        let net = format!("return{i}");
        let (mut from, mut to) = match kind {
            "diode" | "antiparallel" => ("a", "k"),
            "nmos" => ("d", "s"),
            _ => ("p", "n"),
        };
        // B's open return is below ground; D's is above. Bias the
        // diode in its forward direction and observe its positive current.
        if !pins.contains(&"B") {
            std::mem::swap(&mut from, &mut to);
        }
        let parameters = match kind {
            "timedSwitch" => json!({"initiallyClosed":1,"switchTime_s":1.0}),
            "dc" => json!({"voltage_V":0}),
            "sine" => json!({"amplitude_V":0,"frequency_Hz":1000}),
            _ => json!({}),
        };
        let part_type = if kind == "antiparallel" {
            "diode"
        } else {
            kind
        };
        d["parts"][&id] = json!({"type":part_type,"parameters":parameters});
        if kind == "antiparallel" {
            let reverse = format!("{id}rev");
            d["parts"][&reverse] = json!({"type":"diode","parameters":{}});
            d["nets"][&net]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{reverse}.{from}")));
            d["nets"]["g"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{reverse}.{to}")));
        }
        if kind == "diode" {
            d["parts"][&id]["record"] = json!({"current":true});
        }
        d["nets"][&net]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{id}.{to}")));
        d["nets"]["g"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{id}.{from}")));
        if kind == "nmos" {
            d["parts"]["PWM"] =
                json!({"type":"pwm","parameters":{"frequency_Hz":10000,"duty":0.5}});
            let gate = d["nets"]
                .as_object_mut()
                .unwrap()
                .entry("gate")
                .or_insert_with(|| json!(["PWM.out"]));
            gate.as_array_mut().unwrap().push(json!(format!("{id}.g")));
        }
    }
    d
}

#[test]
fn ideal_shorts_preserve_the_direct_return_voltage_groups() {
    let shared: &[&[&str]] = &[&["B", "D"]];
    let single: &[&[&str]] = &[&["B"]];
    let separate: &[&[&str]] = &[&["B"], &["D"]];
    let mut failures = Vec::new();
    for kind in [
        "ammeter",
        "timedSwitch",
        "diode",
        "nmos",
        "antiparallel",
        "dc",
        "sine",
    ] {
        for returns in [&[][..], shared, single, separate] {
            for spread in [3e-10, 6e-10] {
                let d = return_wiring(kind, returns, spread);
                let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
                let result = exact_wave(&doc, || false);
                let passed = match &result {
                    Ok(w) if spread < 4e-10 => {
                        let expected = [
                            (400.0 + (400.0 + spread)) * 0.5,
                            (400.0 + (400.0 - 3e-10)) * 0.5,
                        ];
                        w.rows().last().unwrap()[0] == 1e-6
                            && w.rows().all(|row| {
                                ["A_V", "B_V", "C_V", "D_V"]
                                    .iter()
                                    .enumerate()
                                    .all(|(i, id)| row[channel(w, id)] == expected[i / 2])
                                    && (kind != "diode"
                                        || (0..returns.len()).all(|i| {
                                            (row[channel(w, &format!("Z{i}_A"))]
                                                - if returns[i] == ["B"] { 2.0 } else { 1.0 })
                                            .abs()
                                                < 1e-9
                                        }))
                            })
                    }
                    Err(e) if spread > 4e-10 => {
                        let ids = e.message.split_once(" at 0 s: ").map(|(_, ids)| {
                            ids.split(", ").collect::<std::collections::BTreeSet<_>>()
                        });
                        let mut expected = std::collections::BTreeSet::from(["A", "B"]);
                        if !returns.is_empty() {
                            expected.insert("Z0");
                        }
                        if kind == "antiparallel" && !returns.is_empty() {
                            expected.insert("Z0rev");
                        }
                        e.code == "singularCircuit"
                            && ids.is_some_and(|ids| {
                                if kind == "diode" {
                                    // A forward-diode circuit may reject both its open and closed candidates.
                                    ids.contains("A") && ids.contains("B")
                                } else {
                                    ids == expected
                                }
                            })
                    }
                    _ => false,
                };
                if !passed {
                    failures.push(format!(
                        "{kind}, {returns:?}, spread={spread}: {:?}",
                        result.err()
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
