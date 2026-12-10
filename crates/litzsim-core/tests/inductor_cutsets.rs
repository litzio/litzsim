use litzsim_core::{
    circuit::Document,
    solver::{
        Audit, IntegrationMethod,
        IntegrationMethod::{BackwardEuler, Trapezoidal},
        simulate, simulate_for_method,
    },
    waves::Waveform,
};
use serde_json::{Value, json};

const SERIES: &str = include_str!("cutsets/series-buck.litzsim");
const PARALLEL: &str = include_str!("cutsets/parallel-buck.litzsim");
const CLAMP: &str = include_str!("cutsets/antiparallel-rl.litzsim");
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
// #522 2-라: a halving step that does not contract still passes when its
// error is within 1e-4 of the reference, a hundredth of the 1% product limit.
const SETTLED_RELATIVE_ERROR: f64 = 1e-4;

fn input(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}
fn run(d: &Value, m: IntegrationMethod) -> (Waveform, Audit) {
    let doc = Document::from_bytes(&serde_json::to_vec(d).unwrap()).unwrap();
    let (w, _, _, a) = simulate_for_method(&doc, m, true, |_| false).unwrap();
    (w, a.unwrap())
}
fn run_finite(d: &Value, m: IntegrationMethod) -> Waveform {
    let mut d = d.clone();
    d["simulation"]["integrationMethod"] = json!(m);
    let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
    simulate(&doc, || false).unwrap()
}

fn column(w: &Waveform, name: &str) -> usize {
    w.channels().iter().position(|c| c.name == name).unwrap()
}
fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} versus {b} (tol {tol})");
}
// #522 2-나: a diode blocks when its current is within twice the leakage
// of its voltage, and conducts when its voltage is within twice its Ron drop.
fn blocked(r: &[f64], current: usize, voltage: usize) -> bool {
    r[current].abs() <= 2. * r[voltage].abs() / SWITCH_OFF_OHMS
}
fn conducts(r: &[f64], current: usize, voltage: usize) -> bool {
    r[current] > 0. && r[voltage].abs() <= 2. * r[current].abs() * SWITCH_ON_OHMS
}
fn at(w: &Waveform, t: f64) -> &[f64] {
    w.rows()
        .filter(|r| (r[0] - t).abs() < 1e-15)
        .last()
        .unwrap()
}

#[test]
fn unresolved_mixed_frequency_cut_reports_its_diode() {
    let d = input(include_str!("cutsets/mixed-clamp.litzsim"));
    let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
    for audit in [false, true] {
        let error = simulate_for_method(&doc, Trapezoidal, audit, |_| false).unwrap_err();
        assert_eq!(error.code, "insufficientPrecision");
        assert!(error.message.contains("0 to 1 s (D)"), "{error}");
    }
}

fn independent_tone_buck() -> Value {
    let mut d = input(PARALLEL);
    // Two isolated sinusoidal loads exercise the production mixed-frequency
    // delegation without changing a single row of the buck's electrical block.
    for (id, f) in [("A", 1000), ("B", 3000)] {
        d["parts"][id] = json!({"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":f,"internalResistance_ohm":1}});
        d["nets"]["ground"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{id}.n")));
        d["parts"][format!("R{id}")] = json!({"type":"resistor","parameters":{"resistance_ohm":1}});
        d["nets"][id] = json!([format!("{id}.p"), format!("R{id}.p")]);
        d["nets"]["ground"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("R{id}.n")));
    }
    d
}

#[test]
fn independent_tones_preserve_the_parallel_buck_extinction() {
    let d = independent_tone_buck();
    let plain = run_finite(&input(PARALLEL), Trapezoidal);
    let wave = run_finite(&d, Trapezoidal);

    assert_eq!(wave.channels(), plain.channels());
    assert_eq!(wave.rows().len(), plain.rows().len());
    for (actual, expected) in wave.rows().zip(plain.rows()) {
        close(actual[0], expected[0], 0.5e-12);
        for (&a, &b) in actual[1..].iter().zip(&expected[1..]) {
            close(a, b, 1e-12);
        }
    }
}

#[test]
fn exact_independent_tones_extinction_audit() {
    let (_, audit) = run(&independent_tone_buck(), Trapezoidal);
    assert!(audit.commutation.unresolved_intervals.is_empty());
    assert_eq!(audit.commutation.natural_events, 1);
}

#[test]
fn original_bucks_converge_without_false_clamps() {
    for m in [BackwardEuler, Trapezoidal] {
        for (case, reference) in [(SERIES, 2.61976737), (PARALLEL, 5.727422366e-6)] {
            let mut previous = f64::INFINITY;
            let mut previous_voltage = f64::INFINITY;
            for h in [200e-9, 100e-9, 50e-9] {
                let mut d = input(case);
                d["simulation"]["timeStep_s"] = json!(h);
                let w = run_finite(&d, m);
                let v = column(&w, "D1_V");
                let u = column(&w, "C1_V");
                let diode = column(&w, "D1_A");
                let (j, k) = (column(&w, "L1_A"), column(&w, "L2_A"));
                let (error, voltage_error) = if case == SERIES {
                    close(w.rows().last().unwrap()[0], 50e-6, 1e-16);
                    let edge = at(&w, 2.7e-6);
                    close(edge[j], edge[k], 1e-14);
                    // #522 2: the open switch leaks its 48 V into the winding,
                    // and the conducting diode drops its current across Ron.
                    close(edge[j], edge[diode], 2. * 48. / SWITCH_OFF_OHMS);
                    close(edge[v], 0., 2. * edge[diode].abs() * SWITCH_ON_OHMS);
                    ((edge[j] - reference).abs(), (edge[u] - 22.30465196).abs())
                } else {
                    let idle = w
                        .rows()
                        .find(|r| r[0] > 2.7e-6 && blocked(r, diode, v))
                        .unwrap()[0];
                    // #522 5-가: within 1e-3 of the capacitor voltage peak.
                    let peak = w.rows().map(|r| r[u].abs()).fold(0., f64::max);
                    for r in w.rows().filter(|r| r[0] > idle) {
                        close(-r[v], r[u], 1e-3 * peak);
                    }
                    (
                        (idle - reference).abs(),
                        (at(&w, idle)[u] - 23.2296066).abs(),
                    )
                };
                assert!(error <= previous * 0.75, "{m:?} {h} {error} {previous}");
                assert!(voltage_error <= 0.75 * previous_voltage || voltage_error < 1e-7);
                previous_voltage = voltage_error;
                previous = error;
            }
        }
    }
}

#[test]
fn exact_original_bucks_commutation_audit() {
    for m in [BackwardEuler, Trapezoidal] {
        for case in [SERIES, PARALLEL] {
            for h in [200e-9, 100e-9, 50e-9] {
                let mut d = input(case);
                d["simulation"]["timeStep_s"] = json!(h);
                let (_, a) = run(&d, m);
                let c = a.commutation;
                assert!(c.unresolved_intervals.is_empty());
                assert_eq!(c.unverified_endpoints, 0);
                if case == PARALLEL {
                    assert_eq!(c.natural_events, 1);
                }
            }
        }
    }
}

#[test]
fn antiparallel_clamp_starts_in_the_first_nonzero_direction() {
    use std::f64::consts::TAU;
    for m in [BackwardEuler, Trapezoidal] {
        for reverse in [false, true] {
            let mut previous = f64::INFINITY;
            for h in [1e-6, 0.5e-6, 0.25e-6] {
                let mut d = input(CLAMP);
                if reverse {
                    d["nets"]["ref"][1] = json!("S.p");
                    d["nets"]["ac"][0] = json!("S.n");
                }
                d["simulation"]["timeStep_s"] = json!(h);
                let w = run_finite(&d, m);
                let (forward, backward) = if reverse { ("D2", "D1") } else { ("D1", "D2") };
                let (j, k) = (
                    column(&w, &format!("{forward}_A")),
                    column(&w, &format!("{backward}_A")),
                );
                let (vj, vk) = (
                    column(&w, &format!("{forward}_V")),
                    column(&w, &format!("{backward}_V")),
                );
                let (mut i, mut t, mut last) = (0., 0., 0.);
                for r in w.rows().skip(1) {
                    let dt = r[0] - t;
                    let u = |time: f64| 24. * (TAU * 10000. * time).sin();
                    i = match m {
                        BackwardEuler => (220e-6 * i + dt * u(r[0])) / (220e-6 + 8. * dt),
                        Trapezoidal => {
                            ((220e-6 - 4. * dt) * i + 0.5 * dt * (u(t) + u(r[0])))
                                / (220e-6 + 4. * dt)
                        }
                    };
                    // #522 4-나: the default kernel solves the step after the
                    // first conduction with backward Euler, so only BE rows
                    // follow the closed recursion. The conducting diode adds
                    // Ron to the 8 Ω loop driven by at most 24 V.
                    if m == BackwardEuler {
                        close(r[j], i, 2. * (24. / 8.) * SWITCH_ON_OHMS / 8.);
                    }
                    // #522 2: the blocked diode leaks its voltage.
                    close(r[k], 0., 2. * r[vk].abs() / SWITCH_OFF_OHMS);
                    assert!(r[j] > 0.);
                    (t, last) = (r[0], r[j]);
                }
                // Closed-form convolution of the RL impulse response and sine.
                let rate = 8. / 220e-6;
                let omega = TAU * 10000.;
                let exact = 24. / 220e-6
                    * (rate * (omega * t).sin() - omega * (omega * t).cos()
                        + omega * (-rate * t).exp())
                    / (rate * rate + omega * omega);
                // The last waveform row, not the recursion, meets the closed
                // form, so both integration methods check the waveform.
                if h == 0.25e-6 {
                    close(last, exact, 0.01 * exact);
                }
                d["simulation"]["stopTime_s"] = json!(182e-6);
                let w = run_finite(&d, m);
                let mut crossings = vec![];
                let mut first = true;
                let mut zero = None;
                for r in w.rows() {
                    // #522 2-나: a reversal starts when the other diode
                    // conducts; both block at the zero-current row.
                    if if first {
                        conducts(r, k, vk)
                    } else {
                        conducts(r, j, vj)
                    } {
                        crossings.push(zero.unwrap_or(r[0]));
                        first = !first;
                    }
                    zero = (blocked(r, j, vj) && blocked(r, k, vk)).then_some(r[0]);
                }
                assert_eq!(crossings.len(), 3);
                let error = crossings
                    .iter()
                    .zip([67.8206574e-6, 116.4504750e-6, 166.6821440e-6])
                    .map(|(x, y)| (x - y).abs())
                    .fold(0., f64::max);
                assert!(
                    error <= 0.75 * previous || error < 1e-12,
                    "{m:?} h={h} {error} prior={previous}"
                );
                previous = error;
            }
        }
    }
}

#[test]
fn exact_antiparallel_clamp_audit_and_trapezoidal_rows() {
    use std::f64::consts::TAU;
    for m in [BackwardEuler, Trapezoidal] {
        for reverse in [false, true] {
            for h in [1e-6, 0.5e-6, 0.25e-6] {
                let mut d = input(CLAMP);
                if reverse {
                    d["nets"]["ref"][1] = json!("S.p");
                    d["nets"]["ac"][0] = json!("S.n");
                }
                d["simulation"]["timeStep_s"] = json!(h);
                let (w, a) = run(&d, m);
                assert_eq!(a.commutation.natural_events, 0);
                assert_eq!(a.commutation.changed_branches, 0);
                let (j, k) = (
                    column(&w, if reverse { "D2_A" } else { "D1_A" }),
                    column(&w, if reverse { "D1_A" } else { "D2_A" }),
                );
                let (mut i, mut t) = (0., 0.);
                for r in w.rows().skip(1) {
                    let dt = r[0] - t;
                    let u = |time: f64| 24. * (TAU * 10000. * time).sin();
                    i = match m {
                        BackwardEuler => (220e-6 * i + dt * u(r[0])) / (220e-6 + 8. * dt),
                        Trapezoidal => {
                            ((220e-6 - 4. * dt) * i + 0.5 * dt * (u(t) + u(r[0])))
                                / (220e-6 + 4. * dt)
                        }
                    };
                    close(r[j], i, 1e-12);
                    close(r[k], 0., 1e-14);
                    t = r[0];
                }
                d["simulation"]["stopTime_s"] = json!(182e-6);
                let (_, a) = run(&d, m);
                assert_eq!(a.commutation.natural_events, 3);
            }
        }
    }
}

// Each converter uses the same 15 µH terminal inductance. The current
// coordinate is total port current (parallel) or winding current (series).
fn converter(boost: bool, parallel: bool, initial: f64, weights: &[f64]) -> Value {
    let mut d = input(PARALLEL);
    d["simulation"]["stopTime_s"] = json!(10e-6);
    let parts = d["parts"].as_object_mut().unwrap();
    parts.remove("L1");
    parts.remove("L2");
    let (p, n) = if boost {
        ("input", "sw")
    } else {
        ("sw", "output")
    };
    d["nets"]["sw"] = if boost {
        json!(["Q1.d", "D1.a"])
    } else {
        json!(["Q1.s", "D1.k"])
    };
    d["nets"]["output"] = if boost {
        json!(["C1.p", "R1.p", "VC.p", "D1.k"])
    } else {
        json!(["C1.p", "R1.p", "VC.p"])
    };
    if boost {
        d["nets"]["input"] = json!(["V1.p"]);
        d["nets"]["ground"] = json!(["GND.ref", "V1.n", "Q1.s", "C1.n", "R1.n", "VC.n"]);
        d["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(72.);
    }
    for (j, &w) in weights.iter().enumerate() {
        let l = if parallel {
            15e-6 * w * weights.iter().map(|w| 1. / w).sum::<f64>()
        } else {
            15e-6 * w / weights.iter().sum::<f64>()
        };
        let id = format!("L{}", j + 1);
        let a = if parallel || j == 0 {
            p.to_string()
        } else {
            format!("mid{j}")
        };
        let b = if parallel || j + 1 == weights.len() {
            n.to_string()
        } else {
            format!("mid{}", j + 1)
        };
        for (net, pin) in [(a, "p"), (b, "n")] {
            if d["nets"].get(&net).is_none() {
                d["nets"][&net] = json!([]);
            }
            d["nets"][&net]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{id}.{pin}")));
        }
        d["parts"][id] = json!({"type":"inductor","parameters":{"inductance_H":l,"initialCurrent_A":if parallel{initial*15e-6/l}else{initial}},"record":{"voltage":true,"current":true}});
    }
    d
}

#[test]
fn strict_ccm_winding_steps_need_one_elimination_and_no_exact_candidate() {
    for method in [BackwardEuler, Trapezoidal] {
        for boost in [false, true] {
            for parallel in [false, true] {
                let (_, audit) = run(&converter(boost, parallel, 10., &[1., 2.]), method);
                let steps = &audit.mode_search.positive_step;
                assert_eq!(steps.f64_eliminations, steps.solves);
                assert_eq!(steps.exact_certifications + steps.exact_cache_reuses, 0);
                assert_eq!(audit.mode_search.trial.exact_certifications, 0);
            }
        }
    }
}

#[test]
fn synchronous_buck_delegates_only_tied_command_edges() {
    let mut d = converter(false, false, 0., &[1.]);
    d["simulation"]["stopTime_s"] = json!(500e-6);
    d["parts"]["L1"]["parameters"]["inductance_H"] = json!(1. / (1. / 22e-6 + 1. / 47e-6));
    d["parts"]["Q2"] = d["parts"]["Q1"].clone();
    d["parts"]["CAR1"] = json!({"type":"carrier","parameters":{"waveform":1,"frequency_Hz":100000,"amplitude_pp":1,"offset":0.5,"phase_deg":0}});
    d["parts"]["CMD"] = json!({"type":"constant","parameters":{"value":0.30}});
    d["parts"]["CMP1"] = json!({"type":"comparator","parameters":{},"record":{"output":true}});
    d["nets"]["sw"].as_array_mut().unwrap().push(json!("Q2.d"));
    d["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("Q2.s"));
    d["nets"]["carrier"] = json!(["CAR1.out", "CMP1.plus"]);
    d["nets"]["threshold"] = json!(["CMD.out", "CMP1.minus"]);
    d["nets"]["lowgate"] = json!(["CMP1.out", "Q2.g"]);
    let (_, audit) = run(&d, BackwardEuler);
    let edges = &audit.mode_search.boundary;
    assert!(edges.solves > 200);
    assert!(edges.exact_certifications <= 4);
}

#[test]
fn split_buck_and_boost_match_the_equivalent_winding() {
    for m in [BackwardEuler, Trapezoidal] {
        for boost in [false, true] {
            for initial in [0., 10.] {
                let reference = run_finite(&converter(boost, false, initial, &[1.]), m);
                for parallel in [false, true] {
                    for n in 2..=4 {
                        for weights in [&[1., 1., 1., 1.][..n], &[1., 2., 5., 10.][..n]] {
                            let d = converter(boost, parallel, initial, weights);
                            let w = run_finite(&d, m);
                            let labels = ["C1_V", "D1_A", "D1_V"];
                            let pairs = labels.map(|s| (column(&w, s), column(&reference, s)));
                            let j = column(&reference, "L1_A");
                            let coils: Vec<_> = (1..=n)
                                .map(|i| {
                                    let id = format!("L{i}");
                                    (
                                        column(&w, &format!("{id}_A")),
                                        d["parts"][id]["parameters"]["inductance_H"]
                                            .as_f64()
                                            .unwrap(),
                                    )
                                })
                                .collect();
                            if initial == 0. {
                                let v = column(&w, "C1_V");
                                let diode = column(&w, "D1_V");
                                let idle_margin = |r: &[f64]| {
                                    if boost {
                                        r[diode] + r[v] - 48.
                                    } else {
                                        -r[diode] - r[v]
                                    }
                                };
                                let current = column(&w, "D1_A");
                                let idle = w
                                    .rows()
                                    .find(|r| r[0] > 2.7e-6 && blocked(r, current, diode))
                                    .unwrap()[0];
                                // #522 5-가: within 1e-3 of the capacitor voltage peak.
                                let peak = w.rows().map(|r| r[v].abs()).fold(0., f64::max);
                                for row in w.rows().filter(|r| r[0] > idle && r[0] < 10e-6) {
                                    close(idle_margin(row), 0., 1e-3 * peak);
                                }
                            }
                            // #522 5-가: a series split starts its windings
                            // h × 1e-4 into the first step, so its currents
                            // and capacitor voltage are held to 1e-3 of each
                            // reference channel's peak. The diode voltage
                            // still meets the original 4e-6.
                            let diode_voltage = pairs[2].1;
                            let limit = |l: usize| {
                                if parallel || l == diode_voltage {
                                    4e-6
                                } else {
                                    1e-3 * reference.rows().map(|r| r[l].abs()).fold(0., f64::max)
                                }
                            };
                            for tick in 0..=100 {
                                let t = tick as f64 * 1e-7;
                                let (r, b) = (at(&w, t), at(&reference, t));
                                // A BE bracket is at most 1 ps wide; even at
                                // 48 V / 15 µH its current uncertainty is 3.2 µA.
                                for (k, l) in pairs {
                                    close(r[k], b[l], limit(l));
                                }
                                let total = if parallel {
                                    coils.iter().map(|(k, _)| r[*k]).sum()
                                } else {
                                    r[coils[0].0]
                                };
                                close(total, b[j], limit(j));
                                for &(k, l) in &coils {
                                    if parallel {
                                        close(l * r[k], coils[0].1 * r[coils[0].0], 1e-15);
                                    } else {
                                        close(r[k], total, 1e-13);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn exact_split_windings_commutation_audit() {
    for m in [BackwardEuler, Trapezoidal] {
        for boost in [false, true] {
            for initial in [0., 10.] {
                let (_, ra) = run(&converter(boost, false, initial, &[1.]), m);
                let expected = if initial == 0. { 1 } else { 0 };
                assert_eq!(ra.commutation.natural_events, expected);
                for parallel in [false, true] {
                    for n in 2..=4 {
                        for weights in [&[1., 1., 1., 1.][..n], &[1., 2., 5., 10.][..n]] {
                            let (_, a) = run(&converter(boost, parallel, initial, weights), m);
                            assert_eq!(
                                a.commutation.natural_events, expected,
                                "{m:?} boost={boost} parallel={parallel} {weights:?}"
                            );
                            assert!(a.commutation.unresolved_intervals.is_empty());
                        }
                    }
                }
            }
        }
    }
}

fn parallel_circulation_buck(reverse: bool) -> Value {
    let mut d = input(PARALLEL);
    d["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1.);
    d["parts"]["L2"]["parameters"]["initialCurrent_A"] = json!(if reverse { 1. } else { -1. });
    if reverse {
        for (net, pin) in [("sw", "n"), ("output", "p")] {
            let pins = d["nets"][net].as_array_mut().unwrap();
            let p = pins
                .iter_mut()
                .find(|p| p.as_str().unwrap().starts_with("L2."))
                .unwrap();
            *p = json!(format!("L2.{pin}"));
        }
    }
    d
}

#[test]
fn parallel_circulation_survives_extinction_and_pin_reversal() {
    for m in [BackwardEuler, Trapezoidal] {
        for reverse in [false, true] {
            let d = parallel_circulation_buck(reverse);
            let w = run_finite(&d, m);

            // The high-side channel, its body diode and the freewheel diode
            // can each leak across at most the 48 V bus.
            let leakage = 3. * 48. / SWITCH_OFF_OHMS;
            let current_limit = 2. * leakage;
            // The preserved flux difference fixes the circulating energy.
            // Leakage adds 1/2 L_eq I^2 to the total winding energy.
            let energy_limit = 2. * 0.5 * (22e-6 * 47. / 69.) * leakage.powi(2) + 1e-17;
            let mut max_current = 0.0_f64;
            let mut max_energy = 0.0_f64;
            for r in w.rows() {
                let i = r[column(&w, "L1_A")];
                let j = r[column(&w, "L2_A")] * if reverse { -1. } else { 1. };
                close(22e-6 * i - 47e-6 * j, 69e-6, 1e-17);
                if r[0] > 6e-6 {
                    max_current = max_current.max((i - 1.).abs()).max((j + 1.).abs());
                    max_energy =
                        max_energy.max((0.5 * (22e-6 * i * i + 47e-6 * j * j) - 34.5e-6).abs());
                }
            }
            eprintln!("{m:?} reverse={reverse}: error {max_current:e} A, {max_energy:e} J");
            close(max_current, 0., current_limit);
            close(max_energy, 0., energy_limit);
        }
    }
}

#[test]
fn exact_parallel_circulation_extinction_audit() {
    for m in [BackwardEuler, Trapezoidal] {
        for reverse in [false, true] {
            let (_, audit) = run(&parallel_circulation_buck(reverse), m);
            assert_eq!(audit.commutation.natural_events, 1);
            assert!(audit.commutation.unresolved_intervals.is_empty());
        }
    }
}

// Exponential of the conducting buck's 2x2 continuous state matrix.
// Shift by the DC equilibrium and use (A + alpha I)^2 = -omega^2 I.
fn continuous(x: [f64; 2], u: f64, dt: f64, l: f64) -> [f64; 2] {
    let (c, r) = (1e-5, 120.);
    let alpha = 0.5 / (r * c);
    let omega = (1. / (l * c) - alpha * alpha).sqrt();
    let [i, v] = [x[0] - u / r, x[1] - u];
    let (sine, cosine) = (omega * dt).sin_cos();
    let decay = (-alpha * dt).exp();
    [
        u / r + decay * (cosine * i + sine / omega * (alpha * i - v / l)),
        u + decay * (cosine * v + sine / omega * (i / c - alpha * v)),
    ]
}

fn discrete_buck(x: [f64; 2], u: f64, h: f64, l: f64, theta: f64) -> [f64; 2] {
    let (c, r) = (1e-5, 120.);
    let k = theta * h;
    let a = x[0] + h * (u - (1. - theta) * x[1]) / l;
    let b = x[1] + (h - k) * (x[0] - x[1] / r) / c;
    let diagonal = 1. + k / (r * c);
    let determinant = diagonal + k * k / (l * c);
    [
        (diagonal * a - k / l * b) / determinant,
        (k / c * a + b) / determinant,
    ]
}

fn zero_time(mut lo: f64, mut hi: f64, current: impl Fn(f64) -> f64) -> f64 {
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if current(mid) > 0. {
            lo = mid
        } else {
            hi = mid
        }
    }
    0.5 * (lo + hi)
}

// Common observation times include the gate edge, where the boost
// current reaches its peak under both discretizations.
fn metrics(ticks: usize, sample: impl Fn(f64) -> [f64; 2]) -> [f64; 4] {
    let mut times: Vec<_> = (0..=ticks).map(|i| i as f64 * 200e-9).collect();
    times.push(2.7e-6);
    times.sort_by(f64::total_cmp);
    let mut mean = 0.;
    let mut square = 0.;
    let [mut last, mut low] = sample(0.);
    let mut high = low;
    let mut peak = last;
    let mut prev = 0.;
    for t in times {
        let [i, v] = sample(t);
        let dt = t - prev;
        mean += dt * (last + i) / 2.;
        square += dt * (last * last + last * i + i * i) / 3.;
        peak = peak.max(i);
        low = low.min(v);
        high = high.max(v);
        last = i;
        prev = t;
    }
    [mean / prev, (square / prev).sqrt(), peak, high - low]
}

#[test]
fn buck_extinction_matches_same_history_discrete_root_and_continuous_waveform() {
    for source in [SERIES, PARALLEL] {
        let l = if source == SERIES {
            26.7e-6
        } else {
            22e-6 * 47. / 69.
        };
        let edge = continuous([0., 22.], 48., 2.7e-6, l);
        let off = zero_time(0., 6e-6, |h| continuous(edge, 0., h, l)[0]);
        let extinct = 2.7e-6 + off;
        let v_idle = continuous(edge, 0., off, l)[1];
        let reference = |t: f64| {
            if t <= 2.7e-6 {
                continuous([0., 22.], 48., t, l)
            } else if t < extinct {
                continuous(edge, 0., t - 2.7e-6, l)
            } else {
                [0., v_idle * (-(t - extinct) / (120. * 1e-5)).exp()]
            }
        };
        for m in [BackwardEuler, Trapezoidal] {
            let mut previous = [f64::INFINITY; 4];
            for h in [200e-9, 100e-9, 50e-9] {
                let mut d = input(source);
                d["simulation"] = json!({"timeStep_s":h,"stopTime_s":9e-6});
                let w = run_finite(&d, m);
                let (j, k, v, sw, diode) = (
                    column(&w, "L1_A"),
                    column(&w, "L2_A"),
                    column(&w, "C1_V"),
                    column(&w, "D1_V"),
                    column(&w, "D1_A"),
                );
                let theta = if m == BackwardEuler { 1. } else { 0.5 };
                let total = |r: &[f64]| if source == SERIES { r[j] } else { r[j] + r[k] };
                let idle = w
                    .rows()
                    .find(|r| r[0] > 2.7e-6 && blocked(r, diode, sw))
                    .unwrap();
                let start = (idle[0] / h).floor() * h;
                let base = at(&w, start);
                let root = zero_time(0., h, |dt| {
                    discrete_buck([total(base), base[v]], 0., dt, l, theta)[0]
                });
                // #522 2-가: the extinction search narrows to h × 1e-3.
                close(idle[0], start + root, 2. * h * 1e-3);
                assert!((idle[0] - extinct).abs() < h);
                let numerical = metrics(45, |t| {
                    let r = at(&w, t);
                    [total(r), r[v]]
                });
                let target = metrics(45, reference);
                for q in 0..4 {
                    let err = (numerical[q] - target[q]).abs();
                    // #522 2-라: or within 1e-4 of the reference. 5-가: the
                    // parallel trapezoidal ripple stalls near 1.7e-4.
                    let settled = if q == 3 { 1e-3 } else { SETTLED_RELATIVE_ERROR };
                    assert!(
                        err <= 0.75 * previous[q] || err <= settled * target[q].abs(),
                        "{m:?} h={h} metric={q} err={err} prior={}",
                        previous[q]
                    );
                    if h == 50e-9 {
                        assert!(err <= 0.01 * target[q].abs());
                    }
                    previous[q] = err;
                }
            }
        }
    }
}

#[test]
fn incompatible_series_start_and_commanded_opening_report_held_current() {
    for m in [BackwardEuler, Trapezoidal] {
        let mut d = input(SERIES);
        d["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1.);
        let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
        let e = simulate_for_method(&doc, m, false, |_| false).unwrap_err();
        assert!(
            e.message.contains("L1") && e.message.contains("L2") && e.message.contains("current"),
            "{e:?}"
        );
        d["parts"].as_object_mut().unwrap().remove("D1");
        d["parts"].as_object_mut().unwrap().remove("PWM");
        d["parts"]["Q1"] =
            json!({"type":"timedSwitch","parameters":{"initiallyClosed":1,"switchTime_s":2.7e-6}});
        d["nets"].as_object_mut().unwrap().remove("gate");
        d["nets"]["input"] = json!(["V1.p", "Q1.p"]);
        d["nets"]["sw"] = json!(["Q1.n", "L1.p"]);
        d["nets"]["ground"] = json!(["GND.ref", "V1.n", "C1.n", "R1.n", "VC.n"]);
        d["parts"]["L2"]["parameters"]["initialCurrent_A"] = json!(1.);
        let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
        let e = simulate_for_method(&doc, m, false, |_| false).unwrap_err();
        assert!(
            e.message.contains("current") && e.message.contains("L"),
            "{e:?}"
        );
    }
}

fn clamp_with_negative_initial_current() -> Value {
    let mut d = input(CLAMP);
    d["parts"]["L"]["parameters"]["initialCurrent_A"] = json!(-0.001);
    d["simulation"]["stopTime_s"] = json!(1e-6);
    d
}

#[test]
fn real_crossing_in_first_positive_interval_is_counted() {
    for m in [BackwardEuler, Trapezoidal] {
        let (_, audit) = run(&clamp_with_negative_initial_current(), m);
        assert_eq!(audit.commutation.natural_events, 1);
        assert!(audit.commutation.unresolved_intervals.is_empty());
    }
}

#[test]
fn real_crossing_in_first_positive_interval_changes_diode() {
    for m in [BackwardEuler, Trapezoidal] {
        let d = clamp_with_negative_initial_current();
        let w = run_finite(&d, m);

        let (pos, neg) = (column(&w, "D1_A"), column(&w, "D2_A"));
        close(w.rows().next().unwrap()[neg], 0.001, 1e-14);
        assert!(w.rows().last().unwrap()[pos] > 0.);
    }
}

fn idle_circulation_buck() -> Value {
    let mut d = input(PARALLEL);
    d["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1.);
    d["parts"]["L2"]["parameters"]["initialCurrent_A"] = json!(-1.);
    d["parts"].as_object_mut().unwrap().remove("PWM");
    d["parts"]["Q1"] =
        json!({"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":1e-3}});
    d["nets"].as_object_mut().unwrap().remove("gate");
    d["nets"]["input"] = json!(["V1.p", "Q1.p"]);
    d["nets"]["sw"] = json!(["Q1.n", "D1.k", "L1.p", "L2.p"]);
    d
}

#[test]
fn idle_circulation_is_independent_of_recording() {
    for m in [BackwardEuler, Trapezoidal] {
        let mut d = idle_circulation_buck();
        let w = run_finite(&d, m);

        let j = column(&w, "L1_A");
        let k = column(&w, "L2_A");
        // The open timed switch and freewheel diode are the two leakage paths.
        let limit = 2. * 2. * 48. / SWITCH_OFF_OHMS;
        let mut max_current = 0.0_f64;
        for r in w.rows() {
            max_current = max_current.max((r[j] - 1.).abs()).max((r[k] + 1.).abs());
        }
        eprintln!("{m:?} idle maximum current error {max_current:e} A");
        close(max_current, 0., limit);
        d["simulation"]["outputStep_s"] = json!(1e-6);
        d["parts"]["L1"]["record"]["voltage"] = json!(false);
        let sparse = run_finite(&d, m);
        for r in sparse.rows() {
            let dense = at(&w, r[0]);
            for (i, col) in sparse.channels().iter().enumerate() {
                assert_eq!(r[i].to_bits(), dense[column(&w, &col.name)].to_bits());
            }
        }
    }
}

#[test]
fn exact_idle_circulation_is_independent_of_audit() {
    for m in [BackwardEuler, Trapezoidal] {
        let d = idle_circulation_buck();
        let (w, a) = run(&d, m);
        assert_eq!(a.commutation.natural_events, 0);
        let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
        let (plain, _, _, _) = simulate_for_method(&doc, m, false, |_| false).unwrap();
        assert_eq!(w.rows().len(), plain.rows().len());
        for (a, b) in w.rows().zip(plain.rows()) {
            assert!(a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
    }
}

#[test]
fn endpoint_energy_audit_matches_port_quadrature() {
    for source in [SERIES, PARALLEL, CLAMP] {
        let mut d = input(source);
        let supply = if source == CLAMP { "S" } else { "V1" };
        d["parts"][supply]["record"] = json!({"current":true,"voltage":true});
        for m in [BackwardEuler, Trapezoidal] {
            let (w, a) = run(&d, m);
            let stores: Vec<_> = d["parts"]
                .as_object()
                .unwrap()
                .iter()
                .filter_map(|(id, p)| match p["type"].as_str()? {
                    "inductor" => Some((
                        p["parameters"]["inductance_H"].as_f64()?,
                        column(&w, &format!("{id}_A")),
                    )),
                    "capacitor" => Some((
                        p["parameters"]["capacitance_F"].as_f64()?,
                        column(&w, &format!("{id}_V")),
                    )),
                    _ => None,
                })
                .collect();
            let sv = column(&w, &format!("{supply}_V"));
            let si = column(&w, &format!("{supply}_A"));
            let power = |r: &[f64]| {
                let load = if source == CLAMP {
                    8. * r[column(&w, "L_A")].powi(2)
                } else {
                    r[column(&w, "C1_V")].powi(2) / 120.
                };
                -r[sv] * r[si] - load
            };
            let (mut d_energy, mut dissipation, mut endpoint, mut integral) = (0., 0., 0., 0.);
            let mut left = w.rows().next().unwrap();
            for right in w.rows().skip(1) {
                let h = right[0] - left[0];
                if h > 0. {
                    for &(k, j) in &stores {
                        d_energy += k * (right[j] - left[j]) * (right[j] + left[j]) / 2.;
                        dissipation += k * (right[j] - left[j]).powi(2) / 2.;
                    }
                    endpoint += h * power(right);
                    integral += h * (power(left) + power(right)) / 2.;
                }
                left = right;
            }
            close(
                a.energy.stored_energy_change.value.unwrap(),
                d_energy,
                1e-15,
            );
            close(
                a.energy.continuous_residual.value.unwrap(),
                d_energy - integral,
                1e-15,
            );
            if m == BackwardEuler {
                close(
                    a.energy.be_numerical_dissipation.unwrap().value.unwrap(),
                    dissipation,
                    1e-15,
                );
                close(
                    a.energy.be_endpoint_residual.unwrap().value.unwrap(),
                    d_energy - endpoint + dissipation,
                    1e-15,
                );
            }
        }
    }
}

#[test]
fn exact_boost_waveform_commutation_audit() {
    for initial in [0., 10.] {
        for m in [BackwardEuler, Trapezoidal] {
            for h in [100e-9, 50e-9, 25e-9] {
                let mut d = converter(true, true, initial, &[1., 2., 5.]);
                d["simulation"]["timeStep_s"] = json!(h);
                let (_, a) = run(&d, m);
                assert!(a.commutation.unresolved_intervals.is_empty());
            }
        }
    }
}

#[test]
fn boost_waveform_metrics_converge_to_continuous_segments() {
    for initial in [0., 10.] {
        let c = 1e-5;
        let r = 120.;
        let l = 15e-6;
        let on = |t: f64| [initial + 48. * t / l, 72. * (-t / (r * c)).exp()];
        let edge = on(2.7e-6);
        let idle = if initial == 0. {
            zero_time(0., 7.3e-6, |t| continuous(edge, 48., t, l)[0])
        } else {
            f64::INFINITY
        };
        let target = |t: f64| {
            let off = t - 2.7e-6;
            if off <= 0. {
                on(t)
            } else if off <= idle {
                continuous(edge, 48., off, l)
            } else {
                [
                    0.,
                    continuous(edge, 48., idle, l)[1] * (-(off - idle) / (r * c)).exp(),
                ]
            }
        };
        let reference = metrics(50, target);
        for m in [BackwardEuler, Trapezoidal] {
            let mut previous = [f64::INFINITY; 4];
            for h in [100e-9, 50e-9, 25e-9] {
                let mut d = converter(true, true, initial, &[1., 2., 5.]);
                d["simulation"]["timeStep_s"] = json!(h);
                let w = run_finite(&d, m);
                let coils = ["L1_A", "L2_A", "L3_A"].map(|k| column(&w, k));
                let v = column(&w, "C1_V");
                if initial == 0. {
                    let (diode, current) = (column(&w, "D1_V"), column(&w, "D1_A"));
                    let end = w
                        .rows()
                        .find(|r| r[0] > 2.7e-6 && blocked(r, current, diode))
                        .unwrap()[0];
                    let start = (end / h).floor() * h;
                    let base = at(&w, start);
                    let x = [coils.iter().map(|&j| base[j]).sum(), base[v]];
                    let theta = if m == BackwardEuler { 1. } else { 0.5 };
                    let root = zero_time(0., h, |dt| discrete_buck(x, 48., dt, l, theta)[0]);
                    // #522 2-가: the extinction search narrows to h × 1e-3.
                    close(end, start + root, 2. * h * 1e-3);
                    close(end, 2.7e-6 + idle, h);
                }
                let measured = metrics(50, |t| {
                    let r = at(&w, t);
                    [coils.iter().map(|&i| r[i]).sum(), r[v]]
                });
                for q in 0..4 {
                    let err = (measured[q] - reference[q]).abs();
                    // #522 2-라: or within 1e-4 of the reference.
                    assert!(
                        err <= 0.75 * previous[q] || err <= SETTLED_RELATIVE_ERROR * reference[q],
                        "{m:?} {initial} h={h} metric={q} err={err} previous={}",
                        previous[q]
                    );
                    if h == 25e-9 {
                        assert!(
                            err <= 0.01 * reference[q],
                            "{m:?} initial={initial}, h={h}, metric={q}, error={err}, reference={}",
                            reference[q]
                        );
                    }
                    previous[q] = err;
                }
            }
        }
    }
}

fn instrumented_parallel_winding_cases() -> [(Value, [&'static str; 3]); 2] {
    let mut d = input(PARALLEL);
    d["parts"]["M"] = json!({"type":"ammeter","parameters":{}});
    d["nets"]["sw"] = json!(["Q1.s", "D1.k", "L1.p", "M.p"]);
    d["nets"]["meter"] = json!(["M.n", "L2.p"]);
    let renamed = input(
        &d.to_string()
            .replace("L1", "ZZ")
            .replace("L2", "AA")
            .replace("D1", "YD"),
    );
    [
        (d, ["L1_A", "L2_A", "D1_V"]),
        (renamed, ["ZZ_A", "AA_A", "YD_V"]),
    ]
}

#[test]
fn instrumented_parallel_winding_keeps_circulating_flux_through_renaming() {
    let cases = instrumented_parallel_winding_cases();
    for m in [BackwardEuler, Trapezoidal] {
        for (doc, names) in &cases {
            let w = run_finite(doc, m);

            let [i, j, v] = names.map(|n| column(&w, n));
            // In idle, the winding voltage is L_eq dI_leak/dt. The
            // off paths see the output slope bounded by Vmax / (Rload C).
            let limit = 2. * (22e-6 * 47. / 69.) * (3. / SWITCH_OFF_OHMS) * 48. / (120. * 1e-5);
            let mut margin: f64 = 0.;
            for r in w.rows() {
                close(22e-6 * r[i], 47e-6 * r[j], 1e-16);
                if r[0] > 5.8e-6 {
                    margin = margin.max((r[v] + r[column(&w, "C1_V")]).abs());
                }
            }
            eprintln!("{m:?} {names:?}: idle voltage margin {margin:e} V");
            close(margin, 0., limit);
        }
    }
}

#[test]
fn exact_instrumented_parallel_winding_extinction_audit() {
    let cases = instrumented_parallel_winding_cases();
    for m in [BackwardEuler, Trapezoidal] {
        for (doc, _) in &cases {
            let (_, audit) = run(doc, m);
            assert_eq!(audit.commutation.natural_events, 1);
            assert!(audit.commutation.unresolved_intervals.is_empty());
        }
    }
}
