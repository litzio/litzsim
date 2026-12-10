use litzsim_core::{
    circuit::Document,
    solver::{Audit, LinearStatus, simulate, simulate_exact, source_preview},
    waves::Waveform,
};
use serde_json::{Value, json};
use std::f64::consts::{PI, TAU};

const METHODS: [&str; 2] = ["backwardEuler", "trapezoidal"];
const OMEGA: f64 = TAU * 50.0;

fn document(input: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap()
}

fn run_exact(input: &Value, method: &str) -> (Waveform, Audit) {
    let mut input = input.clone();
    input["simulation"]["integrationMethod"] = json!(method);
    let doc = document(&input);
    let (wave, _, _, audit) =
        simulate_exact(&doc, true, |_| false).unwrap_or_else(|e| panic!("{method}: {e:?}"));
    assert_eq!(wave.rows().last().unwrap()[0], doc.stop_time_s());
    let audit = audit.unwrap();
    assert!(matches!(
        audit.linear_residual.status,
        LinearStatus::Measured
    ));
    assert_eq!(audit.linear_residual.unmeasured_rows, 0);
    assert!(audit.linear_residual.maximum.as_ref().unwrap().eta <= 1e-12);
    assert!(audit.commutation.unresolved_intervals.is_empty());
    assert_eq!(audit.commutation.unverified_endpoints, 0);
    (wave, audit)
}

fn run(input: &Value, method: &str) -> Waveform {
    let mut input = input.clone();
    input["simulation"]["integrationMethod"] = json!(method);
    let doc = document(&input);
    let wave = simulate(&doc, || false).unwrap_or_else(|e| panic!("{method}: {e:?}"));
    assert_eq!(wave.rows().last().unwrap()[0], doc.stop_time_s());
    wave
}

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|ch| ch.name == name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.17e} vs {expected:.17e}, tolerance {tolerance:.3e}"
    );
}

fn source(frequency: f64, phase: f64) -> Value {
    json!({"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":frequency,"phase_deg":phase},
           "record":{"voltage":true,"current":true}})
}

#[test]
fn sine_theta_output_wraps_and_drives_park_over_three_cycles() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/three-phase-dq.litzsim")).unwrap();
    input["parts"].as_object_mut().unwrap().remove("THETA");
    input["layout"].as_object_mut().unwrap().remove("THETA");
    input["nets"]["theta"][0] = json!("Va.theta");
    input["parts"]["Va"]["record"]["output"] = json!(true);
    // A binary-exact grid includes the half and full periods exactly.
    input["simulation"]["timeStep_s"] = json!(1.0 / 1024.0);
    input["simulation"]["stopTime_s"] = json!(3.0 / 8.0);
    let mut max_theta_error: f64 = 0.0;
    let mut max_dq_error: f64 = 0.0;
    for method in METHODS {
        for (mode, signed) in [("zeroToTwoPi", false), ("minusPiToPi", true)] {
            input["parts"]["Va"]["parameters"]["thetaOutput"] = json!(mode);
            for phase in [0.0, 90.0, -90.0] {
                for (id, offset) in [("Va", 0.0), ("Vb", -120.0), ("Vc", 120.0)] {
                    let params = &mut input["parts"][id]["parameters"];
                    params["frequency_Hz"] = json!(8.0);
                    params["phase_deg"] = json!(phase + offset);
                }
                let numeric = run(&input, method);
                let mut formulas = input.clone();
                formulas["variables"] = json!({"f": 4.0, "angle": phase});
                formulas["parts"]["Va"]["parameters"]["frequency_Hz"] = json!("2*f");
                formulas["parts"]["Va"]["parameters"]["phase_deg"] = json!("angle");
                let wave = run(&formulas, method);
                let theta = column(&wave, "Va_theta");
                let d = column(&wave, "PARK_d");
                let q = column(&wave, "PARK_q");
                assert_eq!(wave.channels()[theta].unit, "rad");
                assert_eq!(wave.rows().count(), numeric.rows().count());
                for (row, numeric_row) in wave.rows().zip(numeric.rows()) {
                    assert_eq!(row, numeric_row);
                    assert_eq!((1024.0 * row[0]).fract(), 0.0);
                    // Both the grid and these phase offsets are exact fractions of a turn.
                    let turns = 8.0 * row[0] + phase / 360.0;
                    let wrapped = turns.rem_euclid(1.0);
                    let expected = TAU
                        * if signed && wrapped >= 0.5 {
                            wrapped - 1.0
                        } else {
                            wrapped
                        };
                    let range = if signed { -PI..PI } else { 0.0..TAU };
                    assert!(range.contains(&row[theta]));
                    close(row[theta], expected, 1e-12);
                    close(row[d], 100.0, 1e-12);
                    close(row[q], 0.0, 1e-12);
                    max_theta_error = max_theta_error.max((row[theta] - expected).abs());
                    max_dq_error = max_dq_error.max((row[d] - 100.0).abs()).max(row[q].abs());
                    if phase == 0.0 {
                        if row[0] == 0.0 || row[0] == 1.0 / 8.0 {
                            assert_eq!(row[theta], 0.0);
                        } else if row[0] == 1.0 / 16.0 {
                            assert_eq!(row[theta], if signed { -PI } else { PI });
                        }
                    }
                }
            }
        }
    }
    eprintln!("maximum absolute errors: theta={max_theta_error:e} rad, dq={max_dq_error:e} V");
}

#[test]
fn sine_theta_wrap_preserves_narrow_buck_pulses() {
    for method in METHODS {
        for (mode, phase, threshold) in [
            ("zeroToTwoPi", -5.4, 0.02 * TAU),
            ("minusPiToPi", 174.6, -PI + 0.02 * TAU),
        ] {
            let expected = [
                (0.15e-6, 1.0),
                (0.35e-6, 0.0),
                (10.15e-6, 1.0),
                (10.35e-6, 0.0),
            ];
            let final_currents = [0.5e-6, 0.05e-6].map(|step| {
                let input = theta_buck(mode, 100_000.0, phase, threshold, step);
                let wave = run(&input, method);
                let gate = column(&wave, "CMP1_out");
                let edges: Vec<_> = wave
                    .rows()
                    .zip(wave.rows().skip(1))
                    .filter_map(|(left, right)| {
                        (left[gate] != right[gate]).then_some((right[0], right[gate]))
                    })
                    .collect();
                assert_eq!(
                    edges.len(),
                    expected.len(),
                    "{method} {mode} at {step}: {edges:?}"
                );
                for ((time, level), (expected_time, expected_level)) in
                    edges.into_iter().zip(expected)
                {
                    close(time, expected_time, 1e-12);
                    assert_eq!(level, expected_level);
                }
                wave.rows().last().unwrap()[column(&wave, "L1_A")]
            });
            // The time integrators need not produce identical currents at different steps.
            close(final_currents[0], final_currents[1], 2e-3);
        }
    }
}

#[test]
fn stationary_sine_theta_preserves_equivalent_phase_and_gate() {
    for method in METHODS {
        for (mode, half_turn) in [("zeroToTwoPi", PI), ("minusPiToPi", -PI)] {
            for (phases, theta) in [
                ([0.0, 3240.0, -360.0], 0.0),
                ([180.0, -180.0, 3420.0], half_turn),
            ] {
                let input = theta_buck(mode, 0.0, phases[0], PI, 0.5e-6);
                let reference = run(&input, method);
                let angle = column(&reference, "CAR1_theta");
                let gate = column(&reference, "CMP1_out");
                assert!(
                    reference
                        .rows()
                        .all(|row| row[angle] == theta && row[gate] == f64::from(theta < PI))
                );
                for phase in phases {
                    let mut input = theta_buck(mode, 0.0, phase, PI, 0.5e-6);
                    let numeric = run(&input, method);
                    input["variables"] = json!({"angle": phase / 2.0});
                    input["parts"]["CAR1"]["parameters"]["phase_deg"] = json!("angle * 2");
                    let formula = run(&input, method);
                    // Compare every row, including recorded theta, gate and inductor current.
                    assert!(
                        numeric.rows().eq(reference.rows()),
                        "{method} {mode} numeric phase {phase}"
                    );
                    assert!(
                        formula.rows().eq(reference.rows()),
                        "{method} {mode} formula phase {phase}"
                    );
                }
            }
        }
    }
}

fn theta_buck(mode: &str, frequency: f64, phase: f64, threshold: f64, step: f64) -> Value {
    let mut input: Value = serde_json::from_str(include_str!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    input["simulation"]["timeStep_s"] = json!(step);
    input["simulation"]["stopTime_s"] = json!(20e-6);
    input["parts"]["CAR1"] = json!({
        "type": "sine",
        "parameters": {"amplitude_V": 1, "frequency_Hz": frequency, "phase_deg": phase, "thetaOutput": mode},
        "record": {"output": true}
    });
    input["parts"]["Rtheta"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 10}});
    input["parts"]["CMD"]["parameters"]["value"] = json!(threshold);
    input["nets"]["carrier"][0] = json!("CAR1.theta");
    input["nets"]["thetaLoad"] = json!(["CAR1.p", "Rtheta.p"]);
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("CAR1.n"), json!("Rtheta.n")]);
    input
}

fn balanced_three_phase_cases(check: impl Fn(&Value, &str, [char; 3], f64)) {
    let example: Value =
        serde_json::from_str(include_str!("../../../examples/three-phase-dq.litzsim")).unwrap();
    for method in METHODS {
        for phases in [['a', 'b', 'c'], ['c', 'a', 'b']] {
            for resistance in [0.0_f64, 1.] {
                let mut input = example.clone();
                for (id, ch) in ['a', 'b', 'c'].into_iter().zip(phases) {
                    let source = format!("V{id}");
                    input["parts"][&source] = example["parts"][format!("V{ch}")].clone();
                    input["parts"][&source]["parameters"]["internalResistance_ohm"] =
                        json!(resistance);
                }
                // Keep the electrical phases in the original order at the Clarke inputs.
                for (id, ch) in ['a', 'b', 'c'].into_iter().zip(phases) {
                    input["nets"][ch.to_string()][0] = json!(format!("U{id}.out"));
                }
                check(&input, method, phases, resistance);
            }
        }
    }
}

#[test]
fn balanced_three_phase_voltage_current_and_energy() {
    balanced_three_phase_cases(|input, method, phases, resistance| {
        let wave = run(input, method);
        let channels = ['a', 'b', 'c'].map(|id| {
            let mapped = phases.iter().position(|ch| *ch == id).unwrap();
            let part = ['a', 'b', 'c'][mapped];
            (
                column(&wave, &format!("V{part}_V")),
                column(&wave, &format!("R{part}_A")),
            )
        });
        let terminal_power = 150000. / (10. + resistance).powi(2);
        for row in wave.rows() {
            let angles = [0., -TAU / 3., TAU / 3.].map(|offset| OMEGA * row[0] + offset);
            let expected = angles.map(|theta| (1000. / (10. + resistance)) * theta.sin());
            let actual = channels.map(|(v, _)| row[v]);
            for i in 0..3 {
                let j = (i + 1) % 3;
                close(actual[i], expected[i], 1e-9);
                close(row[channels[i].1], expected[i] / 10., 1e-10);
                close(actual[i] - actual[j], expected[i] - expected[j], 1e-9);
            }
            close(actual.iter().sum(), 0., 1e-9);
            let park = |basis: fn(f64) -> f64| {
                (2. / 3.)
                    * actual
                        .iter()
                        .zip(angles)
                        .map(|(v, theta)| v * basis(theta))
                        .sum::<f64>()
            };
            let d = 1000. / (10. + resistance);
            close(park(f64::sin), d, 1e-9);
            close(park(f64::cos), 0., 1e-9);
            close(row[column(&wave, "PARK_d")], d, 1e-9);
            close(row[column(&wave, "PARK_q")], 0., 1e-9);
            close(
                channels.iter().map(|&(v, i)| row[v] * row[i]).sum(),
                terminal_power,
                1e-9 * terminal_power,
            );
        }
        let first = wave.rows().next().unwrap();
        let crest = 500. * 3.0_f64.sqrt() / (10. + resistance);
        for (expected, (v, _)) in [0., -crest, crest].into_iter().zip(channels) {
            close(first[v], expected, 1e-9);
        }
    });
}

#[test]
fn exact_balanced_three_phase_energy_audit() {
    balanced_three_phase_cases(|input, method, _, resistance| {
        let (_, audit) = run_exact(input, method);
        let internal_power = 15000. * resistance / (10. + resistance).powi(2);
        let terminal_power = 150000. / (10. + resistance).powi(2);
        let work = terminal_power * 0.02;
        close(
            audit.energy.supplied_work.value.unwrap(),
            work + internal_power * 0.02,
            1e-8,
        );
        close(audit.energy.resistor_loss.value.unwrap(), work, 1e-8);
        let internal_work = internal_power * 0.02;
        close(
            audit.energy.source_internal_loss.value.unwrap(),
            internal_work,
            1e-9 * internal_work,
        );
    });
}

fn parallel(load: Value) -> Value {
    json!({
        "version":16,"layout":{},
        "simulation":{"timeStep_s":0.00002,"stopTime_s":0.0001},
        "parts":{"V":source(50.,0.),"X":load,"G":{"type":"ground","parameters":{}}},
        "nets":{"hi":["V.p","X.p"],"lo":["G.ref","V.n","X.n"]}
    })
}

#[test]
fn source_phase_initial_conditions_preview_and_round_trip() {
    let resistor = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
    let mut input = parallel(resistor);
    for method in METHODS {
        input["parts"]["V"].as_object_mut().unwrap().insert(
            "parameters".into(),
            json!({"amplitude_V":100,"frequency_Hz":50}),
        );
        let original = document(&input);
        let stored: Value = serde_json::from_slice(&original.to_bytes()).unwrap();
        assert_eq!(stored["version"], 16);
        assert!(
            stored["parts"]["V"]["parameters"]
                .get("phase_deg")
                .is_none()
        );
        let expected = run(&input, method);
        for phase in [0., 360., -360., 90., -90., 180.] {
            input["parts"]["V"]["parameters"]["phase_deg"] = json!(phase);
            let doc = document(&input);
            let reopened = Document::from_bytes(&doc.to_bytes()).unwrap();
            let preview = source_preview(&reopened, "V").unwrap();
            let first = match phase {
                90. => 100.,
                -90. => -100.,
                _ => 0.,
            };
            assert_eq!(preview.points[0], [0., first]);
            let wave = run(&input, method);
            assert_eq!(wave.rows().next().unwrap()[column(&wave, "V_V")], first);
            if phase % 360. == 0. {
                assert!(
                    wave.rows()
                        .zip(expected.rows())
                        .all(|(a, b)| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()))
                );
            }
            assert_eq!(doc.to_bytes(), reopened.to_bytes());
        }
        input["parts"]["V"] = source(0., 90.);
        input["parts"]["V"]["parameters"]["internalResistance_ohm"] = json!(1.);
        let doc = document(&input);
        assert_eq!(
            source_preview(&doc, "V").unwrap().points,
            [[0., 100.], [0.0001, 100.]]
        );
        let wave = run(&input, method);
        for row in wave.rows() {
            close(row[column(&wave, "V_V")], 1000. / 11., 1e-9);
        }
        input["parts"]["V"]["parameters"]["amplitude_V"] = json!(0.);
        let wave = run(&input, method);
        assert!(wave.rows().all(|row| row[column(&wave, "V_V")] == 0.));
    }
}

fn aligned_sine_capacitor(phase: f64) -> (Value, f64) {
    let cap = json!({"type":"capacitor","parameters":{"capacitance_F":1e-4,"initialVoltage_V":100,"esr_ohm":0},"record":{"current":true}});
    let mut input = parallel(cap);
    input["parts"]["V"] = source(50., phase);
    let voltage = source_preview(&document(&input), "V").unwrap().points[0][1];
    close(voltage, 100. * phase.to_radians().sin(), 1e-9);
    input["parts"]["X"]["parameters"]["initialVoltage_V"] = json!(voltage);
    (input, voltage)
}

#[test]
#[ignore = "#536: a capacitor directly on a voltage source starts at zero current"]
fn sine_phase_sets_the_initial_current_of_a_direct_capacitor() {
    for method in METHODS {
        for phase in [90., 30.] {
            let (input, _) = aligned_sine_capacitor(phase);
            let wave = run(&input, method);
            let current = wave.rows().next().unwrap()[column(&wave, "X_A")];
            if phase == 90. {
                assert_eq!(current, 0.);
            } else {
                close(
                    current,
                    1e-4 * 100. * OMEGA * phase.to_radians().cos(),
                    1e-9 * (0.01 * OMEGA),
                );
            }
        }
    }
}

#[test]
fn exact_phase_source_rejects_inconsistent_capacitor_initial_voltage() {
    for method in METHODS {
        for phase in [90., 30.] {
            let (mut input, voltage) = aligned_sine_capacitor(phase);
            run_exact(&input, method);
            input["parts"]["X"]["parameters"]["initialVoltage_V"] = json!(voltage + 1.);
            input["simulation"]["integrationMethod"] = json!(method);
            let error = simulate_exact(&document(&input), true, |_| false).unwrap_err();
            assert_eq!(error.code, "singularCircuit");
            assert!(
                error.message.contains("Ideal voltage constraint loop"),
                "{error:?}"
            );
        }
    }
}

fn two_sources(
    frequency: f64,
    other_frequency: f64,
    other_phase: f64,
    step: f64,
    stop: f64,
) -> Value {
    json!({
        "version":16,"layout":{},
        "simulation":{"timeStep_s":step,"stopTime_s":stop},
        "parts":{
            "V":source(frequency,90.), "U":source(other_frequency,other_phase),
            "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "G":{"type":"ground","parameters":{}}
        },
        "nets":{"hi":["V.p","D.a"],"load":["D.k","R.p"],"ref":["G.ref","V.n","U.n"],"return":["U.p","R.n"]}
    })
}

#[test]
fn phase_driven_diode_localizes_hidden_and_harmonic_exits() {
    for method in METHODS {
        for (frequency, phase, stop, expected) in [
            (50., -90., 0.018, vec![PI / 2., 3. * PI / 2.]),
            (
                100.,
                0.,
                0.018,
                vec![PI / 6., PI / 2., 5. * PI / 6., 3. * PI / 2.],
            ),
        ] {
            let input = two_sources(50., frequency, phase, stop, stop);
            let (wave, audit) = run_exact(&input, method);
            assert_eq!(audit.commutation.natural_events as usize, expected.len());
            assert_eq!(audit.commutation.changed_branches as usize, expected.len());
            let mut internal: Vec<_> = wave
                .rows()
                .map(|row| row[0])
                .filter(|t| *t > 0. && *t < stop)
                .collect();
            internal.dedup();
            assert_eq!(internal.len(), expected.len(), "{method}: {internal:?}");
            for (time, angle) in internal.into_iter().zip(expected) {
                close(time, angle / OMEGA, 1e-12);
            }
            for row in wave.rows() {
                let delta = 100.
                    * ((OMEGA * row[0]).cos()
                        - (TAU * frequency * row[0] + phase.to_radians()).sin());
                close(row[column(&wave, "D_A")], delta.max(0.) / 10., 1e-10);
                close(row[column(&wave, "D_V")], delta.min(0.), 1e-9);
            }
        }
    }
}

fn grid_aligned_exit(steps_per_period: u32) -> Value {
    let frequency = 64.;
    let period = 1. / frequency;
    two_sources(
        frequency,
        frequency,
        -90.,
        period / f64::from(steps_per_period),
        period / 2.,
    )
}

#[test]
fn exact_grid_aligned_exit_audit() {
    for method in METHODS {
        for steps in [32, 1024] {
            let (_, audit) = run_exact(&grid_aligned_exit(steps), method);
            assert_eq!(audit.commutation.natural_events, 1);
            assert_eq!(audit.commutation.changed_branches, 1);
            assert_eq!(audit.commutation.internal_splits, 0);
            assert_eq!(audit.commutation.grid_changes, 0);
        }
    }
}

fn check_grid_aligned_exit(method: &str, steps_per_period: u32) {
    const SWITCH_ON_OHMS: f64 = 10e-6;
    const SWITCH_OFF_OHMS: f64 = 10e6;
    let frequency = 64.;
    let crossing = 0.25 / frequency;
    let wave = run(&grid_aligned_exit(steps_per_period), method);
    let current = column(&wave, "D_A");
    assert!(wave.rows().any(|row| row[0] == crossing));
    // The opposed 100 V sources drive one diode in series with 10 Ω.
    let peak_voltage = 200.;
    let load_ohms = 10.;
    let on_limit = 2. * (peak_voltage / load_ohms) * SWITCH_ON_OHMS / load_ohms;
    let off_limit = 2. * peak_voltage / SWITCH_OFF_OHMS;
    let (mut on_error, mut off_current) = (0.0_f64, 0.0_f64);
    for row in wave.rows() {
        if row[0] < crossing {
            let ideal = 20. * (TAU * frequency * row[0]).cos();
            on_error = on_error.max((row[current] - ideal).abs());
        } else {
            off_current = off_current.max(row[current].abs());
        }
    }
    eprintln!(
        "{method} {steps_per_period}: on error {on_error:e} A, off current {off_current:e} A"
    );
    close(on_error, 0., on_limit);
    close(off_current, 0., off_limit);
}

#[test]
fn grid_aligned_exit_backward_euler_fine() {
    check_grid_aligned_exit("backwardEuler", 1024);
}

#[test]
fn grid_aligned_exit_trapezoidal_fine() {
    check_grid_aligned_exit("trapezoidal", 1024);
}

#[test]
fn grid_aligned_exit_backward_euler_coarse() {
    check_grid_aligned_exit("backwardEuler", 32);
}

#[test]
fn grid_aligned_exit_trapezoidal_coarse() {
    check_grid_aligned_exit("trapezoidal", 32);
}

fn phase_driven_rl(step: f64, inductance: f64) -> Value {
    let mut input = two_sources(50., 50., 0., step, 0.024);
    input["parts"].as_object_mut().unwrap().remove("U");
    input["parts"]["L"] = json!({"type":"inductor","parameters":{
        "inductance_H":inductance,"initialCurrent_A":0},"record":{"current":true}});
    input["nets"]["return"] = json!(["R.n", "L.p"]);
    input["nets"]["ref"] = json!(["G.ref", "V.n", "L.n"]);
    input
}

#[test]
fn exact_phase_driven_rl_extinction_audit() {
    for method in METHODS {
        for step in [20e-6, 10e-6] {
            let (_, audit) = run_exact(&phase_driven_rl(step, 0.01), method);
            assert_eq!(audit.commutation.natural_events, 2);
            assert_eq!(audit.commutation.changed_branches, 2);
        }
    }
}

#[test]
fn phase_driven_rl_extinction_matches_discrete_rows_and_continuous_current() {
    const SWITCH_OFF_OHMS: f64 = 10e6;
    let voltage = |t: f64| 100. * (OMEGA * t).cos();
    let resistance = 10.;
    let inductance = 0.01;
    let rate = resistance / inductance;
    let continuous = |time: f64, start: f64| {
        let particular = |t: f64| {
            let angle = OMEGA * t;
            (100. / inductance) * (rate * angle.cos() + OMEGA * angle.sin())
                / (rate * rate + OMEGA * OMEGA)
        };
        (particular(time) - particular(start) * (-rate * (time - start)).exp()).max(0.)
    };
    for method in METHODS {
        let mut errors = Vec::new();
        for step in [20e-6, 10e-6] {
            let wave = run(&phase_driven_rl(step, inductance), method);
            let channel = column(&wave, "L_A");
            let diode_voltage = column(&wave, "D_V");
            // #522 2-나: the series diode blocks when the loop current is
            // within twice the leakage of its voltage.
            let leakage = |row: &[f64]| 2. * row[diode_voltage].abs() / SWITCH_OFF_OHMS;
            let rows: Vec<_> = wave.rows().collect();
            let exit = rows
                .windows(2)
                .position(|pair| {
                    pair[0][channel] > leakage(pair[0]) && pair[1][channel] <= leakage(pair[1])
                })
                .unwrap()
                + 1;
            let actual = rows[exit][0];
            // The discrete root starts from the last row before the exit.
            let base = rows[..exit]
                .iter()
                .rev()
                .find(|row| row[0] < actual)
                .unwrap();
            let t0 = base[0];
            let i0 = base[channel];
            let numerator = |t: f64| {
                if method == "backwardEuler" {
                    i0 + (t - t0) / inductance * voltage(t)
                } else {
                    i0 + (t - t0) / (2. * inductance) * (voltage(t0) - resistance * i0 + voltage(t))
                }
            };
            let (mut lo, mut hi) = (t0, t0 + step);
            assert!(numerator(lo) > 0. && numerator(hi) < 0.);
            for _ in 0..53 {
                let mid = (lo + hi) / 2.;
                if numerator(mid) > 0. {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            // #522 2-가: the extinction search narrows to h × 1e-3.
            close(actual, (lo + hi) / 2., 2. * step * 1e-3);
            let restart = 3. * PI / (2. * OMEGA);
            let mut squared_error = 0.;
            let mut squared_reference = 0.;
            let mut peak: f64 = 0.;
            let mut peak_reference: f64 = 0.;
            for row in &rows {
                let (t, i) = (row[0], row[channel]);
                let reference = if t <= restart {
                    continuous(t, 0.)
                } else {
                    continuous(t, restart)
                };
                squared_error += (i - reference).powi(2);
                squared_reference += reference.powi(2);
                peak = peak.max(i);
                peak_reference = peak_reference.max(reference);
                // #522 2: the diode blocks at most the 100 V amplitude.
                assert!(i >= -2. * 100. / SWITCH_OFF_OHMS, "{method} {t}: {i}");
                if actual < t && t < restart {
                    assert!(i.abs() <= leakage(row), "{method} {t}: {i}");
                }
            }
            let rms = (squared_error / squared_reference).sqrt();
            assert!(rms <= 0.01, "{method} relative RMS error {rms}");
            close(peak, peak_reference, 0.01 * peak_reference);
            errors.push(rms);
        }
        assert!(errors[1] < errors[0], "{method}: {errors:?}");
    }
}
