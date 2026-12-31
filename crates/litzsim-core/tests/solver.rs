use litzsim_core::{
    circuit::Document,
    solver::{simulate, simulate_with_warnings, source_preview},
};
use serde_json::{Value, json};
use std::time::Instant;

const RC: &str = include_str!("../../../examples/rc.litzsim");
const RLC: &str = include_str!("../../../examples/rlc.litzsim");
const BUCK: &str = include_str!("../../../tests/fixtures/solver/buck.litzsim");
const CONTROL: &str = include_str!("../../../examples/control-signals.litzsim");
const VOLTAGE_LOOP: &str = include_str!("../../../examples/buck-voltage-loop.litzsim");

// Finite switch and diode resistances of the default kernel.
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
// Forward voltage an open diode may hold before the default kernel turns it on.
const JUNCTION_MARGIN_V: f64 = 1e-10;

fn fixed(frequency: f64, phase_deg: f64) -> Value {
    json!({"mode": "fixed", "frequency_Hz": frequency, "phase_deg": phase_deg})
}

fn document(value: &Value) -> Document {
    // These solver variants edit nets and pin positions directly.
    let mut value = value.clone();
    value.as_object_mut().unwrap().remove("routes");
    Document::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap()
}

fn channel(wave: &litzsim_core::waves::Waveform, name: &str) -> usize {
    wave.channels().iter().position(|c| c.name == name).unwrap()
}

#[test]
fn coarse_step_uses_the_fastest_switching_period_and_all_tied_sources() {
    let warnings = |value: &Value| litzsim_core::solver::warnings(&document(value));
    // Fixed sampling clocks alone are not switching sources.
    assert!(warnings(&serde_json::from_str(CONTROL).unwrap()).is_empty());
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    value["simulation"] = json!({"timeStep_s": 200e-9, "stopTime_s": 20e-6});
    assert!(warnings(&value).is_empty());
    value["simulation"]["timeStep_s"] = json!(201e-9);
    let result = warnings(&value);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].part_ids, ["DPWM1"]);
    assert_eq!(result[0].recommended_step_s, Some(200e-9));
    value["parts"]["LOAD"]["parameters"]["frequency_Hz"] = json!(250000);
    assert_eq!(warnings(&value)[0].part_ids, ["DPWM1", "LOAD"]);

    let mut variable: Value =
        serde_json::from_str(include_str!("../../../examples/clllc-current-loop.litzsim")).unwrap();
    let guidance = litzsim_core::solver::step_guidance(&document(&variable)).unwrap();
    // Each floating leg sees 2 nF to the fixed rails. With the rectifier
    // conducting, use both tank loops and the reflected secondary (n=0.9).
    assert!((guidance.frequency_hz - 1_205_881.296748).abs() < 1e-5);
    assert!(!guidance.coarse);
    variable["simulation"] = json!({"timeStep_s": 400e-9, "stopTime_s": 20e-6});
    let resonant = warnings(&variable);
    assert_eq!(resonant.len(), 1);
    assert_eq!(
        resonant[0].recommended_step_s,
        Some(guidance.recommended_step_s)
    );
    // Isolate the variable PWM ceiling by moving the bridge mode below it.
    for id in ["CAh", "CAl", "CBh", "CBl"] {
        variable["parts"][id]["parameters"]["capacitance_F"] = json!(1e-6);
    }
    let result = warnings(&variable);
    assert_eq!(result[0].part_ids, ["PWM"]);
    assert_eq!(result[0].frequency_hz, Some(150000.0));
    let mut buck: Value = serde_json::from_str(BUCK).unwrap();
    for hz in [1e-310, 1e308] {
        buck["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(hz);
        assert!(litzsim_core::solver::step_guidance(&document(&buck)).is_none());
        assert!(warnings(&buck).is_empty());
    }
}

/// The body diodes of the PFC and CLLC legs would count as rectifiers of their
/// own and leave too many states to search for the resonance.
#[test]
fn step_guidance_ignores_body_diode_forward_voltages() {
    use litzsim_core::solver::step_guidance;
    let mut system: Value =
        serde_json::from_str(include_str!("../../../examples/pfc-cllc-system.litzsim")).unwrap();
    let before = step_guidance(&document(&system)).unwrap();
    let mut count = 0;
    for sheet in system["subcircuits"].as_object_mut().unwrap().values_mut() {
        for part in sheet["parts"].as_object_mut().unwrap().values_mut() {
            if part["type"] == "nmos" {
                part["parameters"]["bodyDiodeForwardVoltage_V"] = json!(0.7);
                count += 1;
            }
        }
    }
    assert_eq!(count, 10);
    let after = step_guidance(&document(&system)).unwrap();
    assert_eq!(after.frequency_hz, before.frequency_hz);
    assert_eq!(after.part_ids, before.part_ids);
}

#[test]
fn source_period_uses_resolved_values_and_only_connected_junctions() {
    use litzsim_core::solver::{StepBasis, step_guidance, warnings};
    let mut c: Value =
        serde_json::from_str(include_str!("../../../examples/half-wave.litzsim")).unwrap();
    c["variables"] = json!({"f": 25, "dt": 400e-6});
    c["parts"]["S"]["parameters"]["frequency_Hz"] = json!("2*f");
    c["simulation"]["timeStep_s"] = json!("dt");
    for (h, expected) in [(399.999e-6, false), (400e-6, true), (400.001e-6, true)] {
        c["variables"]["dt"] = json!(h);
        assert_eq!(!warnings(&document(&c)).is_empty(), expected);
    }
    let g = step_guidance(&document(&c)).unwrap();
    assert_eq!(g.basis, StepBasis::Source);
    assert_eq!(g.apply_step_s, Some(200e-6));
    c["variables"]["dt"] = json!(200e-6);
    assert!(warnings(&document(&c)).is_empty());
    c["variables"]["f"] = json!(50000);
    c["variables"]["dt"] = json!(200e-9);
    assert_eq!(
        step_guidance(&document(&c)).unwrap().recommended_step_s,
        100e-9
    );
    c["variables"]["dt"] = json!(0.001);
    for hz in [0.0, 1e-12] {
        c["parts"]["S"]["parameters"]["frequency_Hz"] = json!(hz);
        assert!(warnings(&document(&c)).is_empty());
    }
    c["parts"]["S"] = json!({"type":"dc","parameters":{"voltage_V":1}});
    assert!(warnings(&document(&c)).is_empty());
    c["parts"]["T"] = json!({"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":1}});
    c["layout"]["T"] = json!({"x":-6,"y":5});
    c["nets"]["mid"] = json!(["T.p", "S.n"]);
    c["nets"]["gnd"] = json!(["G.ref", "T.n", "R.n", "C.n"]);
    c["parts"]["S"] = c["parts"]["T"].clone();
    assert_eq!(step_guidance(&document(&c)).unwrap().part_ids, ["S", "T"]);
    c["parts"]["S"]["parameters"]["frequency_Hz"] = json!(50);
    assert_eq!(step_guidance(&document(&c)).unwrap().part_ids, ["T"]);
    c["nets"]["gnd"].as_array_mut().unwrap().push(json!("S.n"));
    c["nets"]["mid"] = json!(["T.p", "R2.p"]);
    c["nets"]["gnd"].as_array_mut().unwrap().push(json!("R2.n"));
    c["parts"]["R2"] = c["parts"]["R"].clone();
    c["layout"]["R2"] = json!({"x":-9,"y":5});
    assert_eq!(step_guidance(&document(&c)).unwrap().part_ids, ["S"]);
    c["parts"]["D"] = json!({"type":"resistor","parameters":{"resistance_ohm":1000}});
    c["nets"]["source"] = json!(["S.p", "D.p"]);
    c["nets"]["load"] = json!(["D.n", "C.p", "R.p"]);
    assert!(warnings(&document(&c)).is_empty());
}

#[test]
fn source_period_shares_one_limit_with_switching() {
    use litzsim_core::solver::{StepBasis, warnings};
    let mut c: Value = serde_json::from_str(BUCK).unwrap();
    // Only the NMOS body diode remains. Both periods trigger at 8 µs.
    c["parts"].as_object_mut().unwrap().remove("D1");
    c["layout"].as_object_mut().unwrap().remove("D1");
    for pins in c["nets"].as_object_mut().unwrap().values_mut() {
        pins.as_array_mut()
            .unwrap()
            .retain(|p| p != "D1.a" && p != "D1.k");
    }
    c["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(20000);
    c["simulation"]["timeStep_s"] = json!(8e-6);
    for (hz, basis) in [
        (3000, StepBasis::Switching),
        (4000, StepBasis::Switching),
        (7000, StepBasis::Source),
    ] {
        c["parts"]["V1"] = json!({"type":"sine","parameters":{"frequency_Hz":hz,"amplitude_V":5}});
        let w = warnings(&document(&c));
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].basis, Some(basis));
    }
}

#[test]
fn coarse_step_distinguishes_resonance_threshold_from_recommendation() {
    use litzsim_core::solver::{StepBasis, step_guidance, warnings};
    let mut rlc: Value = serde_json::from_str(RLC).unwrap();
    let period = std::f64::consts::TAU * 1e-3;
    rlc["simulation"]["timeStep_s"] = json!(period / 20.0);
    assert!(!step_guidance(&document(&rlc)).unwrap().coarse);
    assert!(warnings(&document(&rlc)).is_empty());
    rlc["simulation"] = json!({"timeStep_s": 400e-6, "outputStep_s": 800e-6, "stopTime_s": 0.005});
    let circuit = document(&rlc);
    let g = step_guidance(&circuit).unwrap();
    assert!(g.coarse);
    assert_eq!(g.basis, StepBasis::Resonance);
    assert_eq!(g.part_ids, ["C1", "L1"]);
    assert!((g.recommended_step_s - period / 40.0).abs() < 1e-18);
    assert_eq!(g.apply_step_s, Some(800e-6 / 6.0));
    let (_, actual) = simulate_with_warnings(&circuit, |_| false).unwrap();
    assert_eq!(actual.len(), 1);
    assert_eq!(actual[0].code, "coarseTimeStep");
    assert_eq!(actual[0].basis, Some(g.basis));
    assert_eq!(actual[0].recommended_step_s, Some(g.recommended_step_s));

    // Put C directly across the source and close L through R. No LC mode.
    rlc["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(5);
    rlc["nets"]["input"] = json!(["V1.p", "R1.p", "C1.p", "VC.p"]);
    rlc["nets"]["ground"] = json!(["GND.ref", "V1.n", "C1.n", "VC.n", "L1.n"]);
    rlc["nets"].as_object_mut().unwrap().remove("output");
    let isolated = document(&rlc);
    assert!(step_guidance(&isolated).is_none());
    assert!(
        simulate_with_warnings(&isolated, |_| false)
            .unwrap()
            .1
            .iter()
            .all(|w| w.code != "coarseTimeStep")
    );
}

#[test]
fn coarse_step_picks_the_smaller_triggered_recommendation() {
    use litzsim_core::solver::{StepBasis, step_guidance};
    let mut buck: Value = serde_json::from_str(BUCK).unwrap();
    // 5.033 kHz resonance, 9 kHz PWM. Only PWM triggers at 8 us.
    buck["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(9000);
    buck["simulation"]["timeStep_s"] = json!(8e-6);
    let read = |v: &Value| step_guidance(&document(v)).unwrap();
    assert!(read(&buck).coarse);
    assert_eq!(read(&buck).basis, StepBasis::Switching);
    buck["simulation"]["timeStep_s"] = json!(12e-6);
    let g = read(&buck);
    assert!(g.coarse);
    assert_eq!(g.basis, StepBasis::Resonance);
    assert!((g.recommended_step_s - std::f64::consts::TAU * 1e-9_f64.sqrt() / 40.0).abs() < 1e-18);
    buck["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(12000);
    let g = read(&buck);
    assert!(g.coarse);
    assert_eq!(g.basis, StepBasis::Switching);
    assert_eq!(g.recommended_step_s, 1.0 / 240000.0);
}

fn check_metered_resonance(mut value: Value, net: &str, pin: &str) {
    use litzsim_core::solver::{StepBasis, step_guidance};
    let before = step_guidance(&document(&value)).unwrap();
    assert_eq!(before.basis, StepBasis::Resonance);
    assert!(before.coarse);

    value["parts"]["AM1"] = json!({"type": "ammeter", "parameters": {}});
    let pins = value["nets"][net].as_array_mut().unwrap();
    *pins.iter_mut().find(|p| **p == pin).unwrap() = json!("AM1.p");
    value["nets"]["meter"] = json!(["AM1.n", pin]);
    let after = step_guidance(&document(&value)).unwrap();
    assert_eq!(json!(after), json!(before));
}

#[test]
fn coarse_step_keeps_buck_shunt_load_with_ammeter() {
    let mut buck: Value = serde_json::from_str(BUCK).unwrap();
    buck["parts"]["L1"]["parameters"]["inductance_H"] = json!(47e-6);
    buck["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(100);
    buck["simulation"]["timeStep_s"] = json!(2.5e-6);
    buck["simulation"]["outputStep_s"] = json!(2.5e-6);
    check_metered_resonance(buck, "output", "R1.p");
}

#[test]
fn coarse_step_keeps_bridge_diagonals_with_ammeter() {
    let mut bridge: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/solver/diode-bridge.litzsim"
    ))
    .unwrap();
    bridge["simulation"]["timeStep_s"] = json!(20e-6);
    bridge["simulation"]["outputStep_s"] = json!(20e-6);
    let parts = &mut bridge["parts"];
    parts["V"]["parameters"]["amplitude_V"] = json!(24);
    parts["R"]["parameters"]["resistance_ohm"] = json!(100);
    parts["L"] = json!({
        "type": "inductor", "parameters": {"inductance_H": 100e-6, "initialCurrent_A": 0}
    });
    parts["C"] = json!({
        "type": "capacitor", "parameters": {"capacitance_F": 10e-6, "initialVoltage_V": 0}
    });
    let nets = &mut bridge["nets"];
    nets["input"] = json!(["V.p", "L.p"]);
    nets["acPlus"] = json!(["L.n", "D1.a", "D4.k"]);
    nets["dcPlus"].as_array_mut().unwrap().push(json!("C.p"));
    nets["dcMinus"].as_array_mut().unwrap().push(json!("C.n"));
    check_metered_resonance(bridge, "dcPlus", "D1.k");
}

#[test]
fn transformer_keeps_two_component_history_without_a_winding_cut() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/ideal-transformer.litzsim")).unwrap();
    let h = 2_f64.powi(-20);
    input["parts"]["L1"] = json!({
        "type": "inductor", "parameters": {"inductance_H": h, "initialCurrent_A": 0}
    });
    input["nets"]["secondary"]
        .as_array_mut()
        .unwrap()
        .push(json!("R1.p"));
    input["nets"]["load"] = json!(["AM1.n", "L1.p"]);
    input["nets"]["return"]
        .as_array_mut()
        .unwrap()
        .push(json!("L1.n"));
    input["simulation"] = json!({
        "timeStep_s": h, "stopTime_s": 5.0 * h
    });
    let wave = simulate(&document(&input), || false).unwrap();
    let row = wave.rows().find(|row| row[0] == 4.0 * h).unwrap();

    // The secondary is 8 V in series with 2/9 ohm. With h == L the
    // winding voltage 8 - 2i/9 decays by z = -2/9 per step. t = 0
    // restarts with two backward Euler halves; the next three steps are
    // TR-BDF2, whose first stage needs the slope as well as the current.
    let z: f64 = -2.0 / 9.0;
    let a = 1.0 - 0.5_f64.sqrt();
    let tr_bdf2 = (1.0 + (1.0 - 2.0 * a) * z) / (1.0 - a * z).powi(2);
    let expected = 8.0 * (1.0 - z / 2.0).powi(-2) * tr_bdf2.powi(3);
    assert!((row[channel(&wave, "VM1_V")] - expected).abs() <= 1e-12 * expected);
}

fn controlled_rc(command: Value) -> Value {
    let mut circuit: Value = serde_json::from_str(RC).unwrap();
    circuit["parts"]["R1"] = json!({
        "type": "variableResistor", "parameters": {},
        "record": {"voltage": true, "current": true}
    });
    circuit["parts"]["CMD"] = command;
    circuit["nets"]["command"] = json!(["CMD.out", "R1.r"]);
    circuit["layout"]["CMD"] = json!({"x": 4, "y": 5});
    circuit
}

#[test]
fn constant_resistance_matches_the_fixed_resistor_bits() {
    let mut fixed: Value = serde_json::from_str(RC).unwrap();
    fixed["parts"]["R1"]["record"] = json!({"voltage": true, "current": true});
    let variable = controlled_rc(json!({"type": "constant", "parameters": {"value": 1000}}));
    assert_wave_bits(&fixed, &variable);

    // The initial sensor read needs a solve with the load open. Its result
    // must set the resistance before the initial current is recorded.
    let mut measured = variable;
    measured["parts"]["CMD"] = json!({"type": "voltageSensor", "parameters": {"gain": 200}});
    measured["nets"]["input"]
        .as_array_mut()
        .unwrap()
        .push(json!("CMD.p"));
    measured["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("CMD.n"));
    assert_wave_bits(&fixed, &measured);
}

#[test]
fn recording_includes_the_rounded_start_tick() {
    let mut circuit = json!({
        "version": 33,
        "parts": {"X": {"type": "constant", "parameters": {"value": 1}, "record": {"output": true}}},
        "nets": {}, "layout": {"X": {"x": 0, "y": 0}},
        "simulation": {"timeStep_s": 125e-9, "stopTime_s": 5e-6, "outputStep_s": 625e-9}
    });
    // Five ticks round just below the decimal start. Keep the original
    // grid times, including the exact stop, without shifting the stride.
    for (start, first) in [(625e-9, 1), (650e-9, 2)] {
        circuit["simulation"]["outputStart_s"] = json!(start);
        let wave = simulate(&document(&circuit), || false).unwrap();
        assert!(
            wave.rows()
                .map(|row| row[0])
                .eq((first..8).map(|i| f64::from(i * 5) * 125e-9).chain([5e-6]))
        );
    }
}

#[test]
fn variable_resistance_uses_control_ticks_and_solves_both_limits() {
    let dt = 1.0 / 1024.0;
    let edge = 2.0 * dt;
    let mut circuit = controlled_rc(json!({
        "type": "step", "parameters": {"stepTime_s": 1.5 * dt, "before": 1000, "after": 500, "sampleClock": fixed(1.0/dt, 0.0)}
    }));
    // With ESR the external capacitor voltage can jump as the current changes.
    circuit["parts"]["C1"]["parameters"]["esr_ohm"] = json!(0);
    circuit["simulation"] = json!({"timeStep_s": dt, "stopTime_s": 4.0 * dt});
    let full = simulate(&document(&circuit), || false).unwrap();
    assert_eq!(
        full.rows().map(|row| row[0]).collect::<Vec<_>>(),
        [0.0, dt, edge, edge, 3.0 * dt, 4.0 * dt]
    );
    let v = channel(&full, "R1_V");
    let i = channel(&full, "R1_A");
    let rows: Vec<_> = full.rows().filter(|row| row[0] == edge).collect();
    assert!((rows[0][v] - rows[1][v]).abs() < 1e-12);
    assert_eq!(rows[0][i], rows[0][v] / 1000.0);
    assert_eq!(rows[1][i], rows[1][v] / 500.0);

    circuit["simulation"]["outputStep_s"] = json!(3.0 * dt);
    let sparse = simulate(&document(&circuit), || false).unwrap();
    assert!(
        sparse
            .rows()
            .eq(full.rows().filter(|row| row[0] != dt && row[0] != edge))
    );
    // Cut the dense trace at a discontinuity and the sparse trace both on
    // and off its zero-based grid. The tail can consist of only the stop row.
    for (stride, from, reference) in [
        (None, edge, &full),
        (Some(3.0 * dt), 2.5 * dt, &sparse),
        (Some(3.0 * dt), 3.0 * dt, &sparse),
        (Some(3.0 * dt), 3.5 * dt, &sparse),
    ] {
        let mut tail = circuit.clone();
        if stride.is_none() {
            tail["simulation"]
                .as_object_mut()
                .unwrap()
                .remove("outputStep_s");
        }
        tail["simulation"]["outputStart_s"] = json!(from);
        let wave = simulate(&document(&tail), || false).unwrap();
        let bits = |row: &[f64]| row.iter().map(|value| value.to_bits()).collect::<Vec<_>>();
        assert!(
            wave.rows()
                .map(bits)
                .eq(reference.rows().filter(|row| row[0] >= from).map(bits)),
            "stride {stride:?}, start {from}"
        );
    }
    for stop in [edge.next_down(), edge, edge.next_up()] {
        circuit["simulation"]["stopTime_s"] = json!(stop);
        let short = simulate(&document(&circuit), || false).unwrap();
        let final_rows: Vec<_> = short.rows().filter(|row| row[0] == stop).collect();
        assert_eq!(final_rows.len(), 2);
        for (short, full) in final_rows.into_iter().zip(&rows) {
            assert!((short[v] - full[v]).abs() < 1e-12);
            assert!((short[i] - full[i]).abs() < 1e-12);
        }
    }
}

#[test]
fn invalid_resistance_reports_the_consumer_and_evaluation_time() {
    let dt: f64 = 1.0 / 1024.0;
    let edge = 2.0 * dt;
    let mut circuit = controlled_rc(json!({
        "type": "step", "parameters": {"stepTime_s": 1.5 * dt, "before": 1, "after": 1}
    }));
    circuit["parts"]["GAIN"] = json!({"type": "gain", "parameters": {"gain": 1e308}});
    circuit["nets"]["command"] = json!(["GAIN.out", "R1.r"]);
    circuit["nets"]["pre_gain"] = json!(["CMD.out", "GAIN.in"]);
    circuit["layout"]["GAIN"] = json!({"x": 5, "y": 5});
    for (after, diagnostic) in [(0.0, "0"), (-1.0, "-"), (2.0, "inf")] {
        circuit["parts"]["CMD"]["parameters"]["after"] = json!(after);
        for stop in [edge.next_down(), edge, edge.next_up(), 4.0 * dt] {
            for output_step in [dt, 3.0 * dt] {
                circuit["simulation"] =
                    json!({"timeStep_s": dt, "stopTime_s": stop, "outputStep_s": output_step});
                let error = simulate(&document(&circuit), || false).unwrap_err();
                assert_eq!(error.target_id.as_deref(), Some("R1"));
                assert!(
                    error
                        .message
                        .starts_with("R1.r requires a positive, finite resistance")
                );
                assert!(error.message.contains(&format!("got {diagnostic}")));
                let at = if (stop - edge).abs() <= 8.0 * f64::EPSILON * edge {
                    stop
                } else {
                    edge
                };
                assert!(error.message.ends_with(&format!("at {at} s")), "{error}");
            }
        }
    }
    circuit["parts"]["CMD"]["parameters"]["before"] = json!(0);
    let error = simulate(&document(&circuit), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("R1"));
    assert!(error.message.ends_with("at 0 s"));
}

#[test]
fn local_integrators_use_nominal_intervals_and_dependency_order() {
    for [slow, fast] in [["A", "Z"], ["Z", "A"]] {
        let mut value = json!({
            "version": 19, "layout": {},
            "simulation": {"timeStep_s": 3e-6, "stopTime_s": 110e-6},
            "parts": {
                "ONE": {"type": "constant", "parameters": {"value": 1}},
                "G1": {"type": "gain", "parameters": {"gain": 10000}},
                "G2": {"type": "gain", "parameters": {"gain": 10000}}
            },
            "nets": {
                "one": ["ONE.out", "G1.in"],
                "scaled": ["G1.out", format!("{slow}.in")],
                "slow": [format!("{slow}.out"), "G2.in"],
                "scaled_slow": ["G2.out", format!("{fast}.in")]
            }
        });
        for (id, frequency) in [(slow, 10000), (fast, 100000)] {
            value["parts"][id] = json!({
                "type": "integrator", "record": {"output": true},
                "parameters": {"initialValue": 0, "min": -10, "max": 10,
                    "sampleClock": {"mode":"fixed", "frequency_Hz": frequency, "phase_deg":0}}
            });
        }
        let wave = simulate(&document(&value), || false).unwrap();
        for (us, a, b) in [
            (0., 1., 0.1),
            (90., 1., 1.),
            (100., 2., 1.2),
            (110., 2., 1.4),
        ] {
            let row = wave
                .rows()
                .rfind(|row| (row[0] - us * 1e-6).abs() < 1e-12)
                .unwrap();
            assert!((row[channel(&wave, &format!("{slow}_out"))] - a).abs() < 1e-12);
            assert!((row[channel(&wave, &format!("{fast}_out"))] - b).abs() < 1e-12);
        }
    }
}

#[test]
fn simultaneous_zohs_capture_previous_values_and_inherited_clocks_conflict() {
    for (upstream, downstream) in [("A", "Z"), ("Z", "A")] {
        let mut value = json!({
            "version":19, "layout":{},
            "simulation":{"timeStep_s":3e-6,"stopTime_s":20e-6},
            "parts":{"ONE":{"type":"constant","parameters":{"value":1}}},
            "nets":{
                "one":["ONE.out",format!("{upstream}.in")],
                "held":[format!("{upstream}.out"),format!("{downstream}.in")]
            }
        });
        for zoh in [upstream, downstream] {
            value["parts"][zoh] = json!({
                "type":"sampler","parameters":{"soc":fixed(100000.0,0.0)},"record":{"output":true}
            });
        }
        let wave = simulate(&document(&value), || false).unwrap();
        let columns = [upstream, downstream].map(|id| channel(&wave, &format!("{id}_out")));
        for (time, expected) in [(0.0, [1.0_f64, 0.0_f64]), (10e-6, [1.0, 1.0])] {
            let row = wave
                .rows()
                .rfind(|row| (row[0] - time).abs() < 1e-12)
                .unwrap();
            assert_eq!(
                columns.map(|col| row[col].to_bits()),
                expected.map(f64::to_bits)
            );
        }
        value["parts"][downstream]["parameters"]["soc"] = fixed(10000.0, 0.0);
        value["parts"]["SUM"] =
            json!({"type":"sum","parameters":{"inputs":"++","iconShape":"round"}});
        value["parts"]["INT"] = json!({"type":"integrator","parameters":{"initialValue":2,"min":0,"max":10},"record":{"output":true}});
        value["nets"]["held"]
            .as_array_mut()
            .unwrap()
            .push(json!("SUM.in1"));
        value["nets"]["held2"] = json!([format!("{downstream}.out"), "SUM.in2"]);
        value["nets"]["sum"] = json!(["SUM.out", "INT.in"]);
        let error = simulate(&document(&value), || false).unwrap_err();
        assert_eq!(error.target_id.as_deref(), Some("INT"));
        assert_eq!(
            error.message,
            "Conflicting input clocks: fixed 100 kHz phase 0° / fixed 10 kHz phase 0°; set sampleClock on this block"
        );
        value["parts"]["INT"]["parameters"]["sampleClock"] = fixed(50000.0, 180.0);
        let stop = 1.0 / 100000.0_f64;
        for end in [stop.next_down(), stop, stop.next_up()] {
            value["simulation"]["stopTime_s"] = json!(end);
            value["simulation"]["outputStep_s"] = json!(6e-6);
            let wave = simulate(&document(&value), || false).unwrap();
            let col = channel(&wave, "INT_out");
            // The integrator holds its initial value until the first tick.
            assert!(
                wave.rows()
                    .filter(|row| row[0] < end)
                    .all(|row| row[col] == 2.0)
            );
            assert_eq!(
                wave.rows()
                    .filter(|row| row[0] == end)
                    .map(|row| row[col])
                    .collect::<Vec<_>>(),
                // The first tick integrates over the nominal 50 kHz period.
                [2.0, 2.0 + 1.0 / 50000.0]
            );
        }
    }
}

fn assert_wave_bits(wired: &Value, linked: &Value) {
    let expected = simulate(&document(wired), || false).unwrap();
    let actual = simulate(&document(linked), || false).unwrap();
    assert_eq!(json!(expected.channels()), json!(actual.channels()));
    assert_eq!(expected.rows().len(), actual.rows().len());
    for (expected, actual) in expected.rows().zip(actual.rows()) {
        assert!(
            expected
                .iter()
                .zip(actual)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
}

#[test]
fn labels_match_wired_power_nodes_including_reference_ground() {
    let mut wired: Value = serde_json::from_str(RC).unwrap();
    wired["parts"]["VP"] = json!({"type":"voltageProbe","parameters":{}});
    wired["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("VP.p"));
    let mut linked = wired.clone();
    for (id, text) in [
        ("A", "OUT"),
        ("B", "out"),
        ("C", "REF"),
        ("D", "ref"),
        ("E", "Unused"),
        ("F", "unused"),
        ("G", "Detached"),
    ] {
        linked["parts"][id] = json!({"type":"label","parameters":{"text":text}});
    }
    linked["nets"]["output"] = json!(["R1.n", "C1.p", "A.p"]);
    linked["nets"]["remote_output"] = json!(["VC.p", "VP.p", "B.p"]);
    linked["nets"]["ground"] = json!(["GND.ref", "C.p"]);
    linked["nets"]["remote_ground"] = json!(["V1.n", "C1.n", "VC.n", "D.p"]);
    linked["nets"]["label_only"] = json!(["E.p", "F.p"]);
    assert_wave_bits(&wired, &linked);
    let circuit = document(&linked);
    let warning = &circuit.inspect().label_warnings[0];
    assert_eq!(
        (warning.code, warning.part_id, warning.text),
        ("unpairedLabel", "G", "Detached")
    );
}

#[test]
fn labels_match_wired_control_through_a_label_only_bridge_and_probe() {
    let mut wired: Value = serde_json::from_str(CONTROL).unwrap();
    let mut linked: Value = serde_json::from_str(include_str!(
        "../../../examples/control-signals-labels.litzsim"
    ))
    .unwrap();
    for circuit in [&mut wired, &mut linked] {
        circuit["parts"]["VP"] = json!({"type":"voltageProbe","parameters":{}});
    }
    wired["nets"]["step"]
        .as_array_mut()
        .unwrap()
        .push(json!("VP.p"));
    for (id, text) in [
        ("BRIDGE_A", "Step"),
        ("BRIDGE_B", "Remote"),
        ("REMOTE", "remote"),
    ] {
        linked["parts"][id] = json!({"type":"label","parameters":{"text":text}});
    }
    linked["nets"]["bridge"] = json!(["BRIDGE_A.p", "BRIDGE_B.p"]);
    linked["nets"]["monitor"] = json!(["REMOTE.p", "VP.p"]);
    let circuit = document(&linked);
    let layout = litzsim_core::layout::layout(&circuit).unwrap();
    assert_eq!(
        circuit.inspect().measurements["VP"].measurement.quantity,
        "output"
    );
    assert!(
        layout.signal_nets.is_superset(
            &["bridge", "monitor", "step", "step_receiver"]
                .into_iter()
                .collect()
        )
    );
    assert_wave_bits(&wired, &linked);
}

#[test]
fn invalid_label_connections_report_label_ids_and_text() {
    let mut linked: Value = serde_json::from_str(include_str!(
        "../../../examples/control-signals-labels.litzsim"
    ))
    .unwrap();
    linked["parts"]["GND"] = json!({"type":"ground","parameters":{}});
    let invalid_document =
        |value: &Value| Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap_err();
    linked["nets"]["step_receiver"] = json!(["STEP_TO.p", "GND.ref"]);
    let mixed = invalid_document(&linked);
    assert!(mixed.message.contains("signal and electrical"));
    assert!(mixed.message.contains(r#""Step" (STEP_FROM)"#));
    for target in ["STEP_FROM", "STEP_TO", "Step"] {
        assert!(mixed.message.contains(target));
    }
    linked["nets"].as_object_mut().unwrap().remove("ramp");
    linked["nets"]["step_receiver"] = json!(["STEP_TO.p", "RAMP1.out"]);
    let drivers = invalid_document(&linked);
    assert!(drivers.message.contains("multiple outputs"));
    for target in ["STEP_FROM", "STEP_TO", "Step"] {
        assert!(drivers.message.contains(target));
    }
}

#[test]
fn labels_match_wired_direct_sensor_feedback() {
    let mut linked: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    let sampler = linked["nets"]["voltage_feedback"][0]
        .as_str()
        .unwrap()
        .split_once('.')
        .unwrap()
        .0
        .to_owned();
    linked["parts"].as_object_mut().unwrap().remove(&sampler);
    linked["layout"].as_object_mut().unwrap().remove(&sampler);
    // Bypass the sampler, keeping the example's vout labels on the direct feedback.
    linked["nets"]
        .as_object_mut()
        .unwrap()
        .remove("voltage_sample_2");
    linked["nets"]["voltage_feedback"] = json!(["Tag_vout_2.p", "ERR_V.in2"]);
    let mut wired = linked.clone();
    wired["nets"]
        .as_object_mut()
        .unwrap()
        .remove("voltage_sample");
    wired["nets"]["voltage_feedback"] = json!(["VS.out", "ERR_V.in2"]);
    for id in ["Tag_vout_1", "Tag_vout_2"] {
        wired["parts"].as_object_mut().unwrap().remove(id);
        wired["layout"].as_object_mut().unwrap().remove(id);
    }
    assert_wave_bits(&wired, &linked);
}

#[test]
fn direct_voltage_sensor_reads_the_solution_of_its_row_on_and_off_grid() {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    let edge = 50e-6;
    value["parts"]["VS"] = json!({"type": "voltageSensor", "parameters": {"gain": 3}});
    value["parts"]["VM"] = json!({"type": "voltmeter", "parameters": {}});
    value["parts"]["CTRL"] =
        json!({"type": "gain", "parameters": {"gain": 2}, "record": {"output": true}});
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VS.p"), json!("VM.p")]);
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VS.n"), json!("VM.n")]);
    value["nets"]["sense"] = json!(["VS.out", "CTRL.in"]);

    // The inductor current at the edge is at most 5 V * 50 us / 1 mH. The
    // conducting switch or diode carries it plus the other one's leakage.
    let limit = 2.0 * (5.0 * edge / 1e-3 + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS;
    for explicit in [false, true] {
        let step = edge / if explicit { 3.5 } else { 4.0 };
        value["simulation"] = json!({"timeStep_s": step, "stopTime_s": edge * 1.5});
        let wave = simulate(&document(&value), || false).unwrap();
        let [measured, control] = ["VM_V", "CTRL_out"].map(|name| channel(&wave, name));
        let pair: Vec<_> = wave.rows().filter(|row| row[0] == edge).collect();
        let pair = [pair[0], pair[pair.len() - 1]];
        assert!((pair[0][measured] - 5.0).abs() <= limit);
        assert!(pair[1][measured].abs() <= limit);
        // 6·5 V before the edge and 6·0 V after it.
        for row in wave.rows() {
            assert_eq!(row[control], 2.0 * (3.0 * row[measured]));
        }
    }
}

// An ideal output clamp keeps the inductor slopes constant in the CCM fixture.
fn clamped_buck() -> Value {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    value["layout"] = json!({});
    value["bends"] = json!({});
    value["simulation"] = json!({
        "timeStep_s": 5e-6, "stopTime_s": 2e-4
    });
    let parts = value["parts"].as_object_mut().unwrap();
    for id in ["C1", "R1", "VC"] {
        parts.remove(id);
    }
    parts.get_mut("L1").unwrap()["parameters"]["initialCurrent_A"] = json!(1);
    parts.insert(
        "LOAD".into(),
        json!({"type": "dc", "parameters": {"voltage_V": 2.5}}),
    );
    parts.insert(
        "CS".into(),
        json!({"type": "currentSensor", "parameters": {"gain": 1}}),
    );
    value["nets"]["output"] = json!(["LOAD.p", "CS.n"]);
    value["nets"]["inductor"] = json!(["CS.p", "L1.n"]);
    value["nets"]["ground"] = json!(["GND.ref", "V1.n", "D1.a", "LOAD.n"]);
    value["nets"]["sense"] = json!(["CS.out", "ZOH.in"]);
    value["parts"]["ZOH"] = json!({
        "type": "sampler", "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 0}},
        "record": {"output": true}
    });
    value
}

#[test]
fn inductor_dcr_matches_rl_transient_and_external_resistor() {
    let mut value = json!({
        "version":20, "layout":{}, "simulation":{"timeStep_s":1e-7,"stopTime_s":0.002},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":10}},
            "L":{"type":"inductor","parameters":{"inductance_H":0.001,"initialCurrent_A":0,"dcr_ohm":1},"record":{"current":true}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":9},"record":{"voltage":true}}
        },
        "nets":{"input":["V.p","L.p"],"out":["L.n","R.p"],"gnd":["G.ref","V.n","R.n"]}
    });
    let internal = simulate(&document(&value), || false).unwrap();
    value["parts"]["L"]["parameters"]["dcr_ohm"] = json!(0);
    value["parts"]["Rs"] = json!({"type":"resistor","parameters":{"resistance_ohm":1}});
    value["nets"]["input"] = json!(["V.p", "Rs.p"]);
    value["nets"]["series"] = json!(["Rs.n", "L.p"]);
    let external = simulate(&document(&value), || false).unwrap();
    let i = channel(&internal, "L_A");
    let v = channel(&internal, "R_V");
    assert_eq!(internal.rows().count(), external.rows().count());
    // I_inf = 10 V / (9 + 1) Ω, tau = 1 mH / 10 Ω.
    for (a, b) in internal.rows().zip(external.rows()) {
        assert_eq!(a[0], b[0]);
        assert!((a[i] - (1. - (-a[0] / 1e-4).exp())).abs() < 1e-6, "{a:?}");
        for col in [i, v] {
            assert!(
                (a[col] - b[col]).abs() <= 1e-9 * b[col].abs(),
                "{a:?} {b:?}"
            );
        }
    }
    assert!((internal.rows().next_back().unwrap()[i] - 1.).abs() < 3e-9);
}

#[test]
fn diode_turns_on_at_forward_voltage_and_drops_vf_plus_ri() {
    let circuit = document(&json!({
        "version":20, "layout":{}, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.00075},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"sine","parameters":{"amplitude_V":2,"frequency_Hz":1000}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1}},
            "D":{"type":"diode","parameters":{"forwardVoltage_V":0.7,"onResistance_ohm":0.05},
                 "record":{"voltage":true,"current":true}}
        },
        "nets":{"src":["V.p","R.p"],"a":["R.n","D.a"],"g":["D.k","V.n","G.ref"]}
    }));
    let wave = simulate(&circuit, || false).unwrap();
    let v = channel(&wave, "D_V");
    let i = channel(&wave, "D_A");
    // The open diode and 1 ohm feed form a divider. The first off-grid
    // row is the crossing, located to within 1/1000 of the step.
    let threshold = (0.7 + JUNCTION_MARGIN_V) * (1. + 1. / SWITCH_OFF_OHMS);
    let expected = (threshold / 2.).asin() / (std::f64::consts::TAU * 1000.);
    let edge = wave
        .rows()
        .find(|r| (r[0] * 1e6 - (r[0] * 1e6).round()).abs() > 1e-6)
        .unwrap();
    assert!((edge[0] - expected).abs() <= 1e-9, "{edge:?}");
    let peak = wave.rows().find(|r| (r[0] - 250e-6).abs() < 1e-15).unwrap();
    assert!((peak[i] - (2. - 0.7) / 1.05).abs() < 1e-10);
    assert!((peak[v] - 0.7 - 0.05 * peak[i]).abs() < 1e-10);
    let reverse = wave.rows().next_back().unwrap();
    assert!((reverse[i] + 2. / (SWITCH_OFF_OHMS + 1.)).abs() < 1e-14);
}

#[test]
fn buck_on_resistance_matches_series_resistors_during_conduction() {
    let mut value = clamped_buck();
    for id in ["Q1", "D1"] {
        value["parts"][id]["parameters"]["onResistance_ohm"] = json!(0.05);
        value["parts"][id]["record"] = json!({"voltage":true,"current":true});
    }
    let internal = simulate(&document(&value), || false).unwrap();
    for (id, resistor) in [("Q1", "Rq"), ("D1", "Rd")] {
        value["parts"][id]["parameters"] = json!({});
        value["parts"][resistor] = json!({"type":"resistor","parameters":{"resistance_ohm":0.05},"record":{"voltage":true}});
    }
    value["nets"]["input"] = json!(["V1.p", "Rq.p"]);
    value["nets"]["drain"] = json!(["Rq.n", "Q1.d"]);
    value["nets"]["ground"] = json!(["GND.ref", "V1.n", "Rd.p", "LOAD.n"]);
    value["nets"]["anode"] = json!(["Rd.n", "D1.a"]);
    let external = simulate(&document(&value), || false).unwrap();
    assert_eq!(internal.rows().count(), external.rows().count());
    for (id, resistor) in [("Q1", "Rq_V"), ("D1", "Rd_V")] {
        let [i, v] = ["A", "V"].map(|unit| channel(&internal, &format!("{id}_{unit}")));
        let [ie, ve] = ["A", "V"].map(|unit| channel(&external, &format!("{id}_{unit}")));
        let r = channel(&external, resistor);
        let mut conducting = 0;
        for (a, b) in internal.rows().zip(external.rows()) {
            assert_eq!(a[0], b[0]);
            if a[i] < 0.5 {
                assert!((a[i] - a[v] / SWITCH_OFF_OHMS).abs() < 1e-12);
                continue;
            }
            conducting += 1;
            assert!((a[v] - 0.05 * a[i]).abs() < 1e-12);
            // Extra 10 µΩ at <= 1.125 A over 200 µs across 1 mH.
            let delta_i = SWITCH_ON_OHMS * 1.125 * 2e-4 / 1e-3;
            assert!((a[i] - b[ie]).abs() <= delta_i);
            assert!((a[v] - (b[ve] + b[r])).abs() <= 1.125 * SWITCH_ON_OHMS + 0.05 * delta_i);
        }
        assert!(conducting > 0);
    }
}

#[test]
fn buck_soc_matches_the_analytic_ccm_valley_mean_and_peak() {
    let mut value = clamped_buck();
    const PERIOD: f64 = 1e-4;
    const DUTY: f64 = 0.5;
    const SLOPE: f64 = 2.5 / 0.001;
    const PEAK: f64 = 1.0 + SLOPE * PERIOD * DUTY;
    for (soc, position, expected) in [
        (
            json!({"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 0}),
            0.0,
            1.0,
        ),
        (
            json!({"mode": "onCenter", "pwm": "PWM"}),
            DUTY / 2.0,
            1.0 + SLOPE * PERIOD * DUTY / 2.0,
        ),
        (
            json!({"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 179.64}),
            0.499,
            1.0 + SLOPE * PERIOD * 0.499,
        ),
        (
            json!({"mode": "offCenter", "pwm": "PWM"}),
            (1.0 + DUTY) / 2.0,
            1.0 + SLOPE * PERIOD * DUTY / 2.0,
        ),
    ] {
        value["parts"]["ZOH"]["parameters"]["soc"] = soc;
        let wave = simulate(&document(&value), || false).unwrap();
        let col = channel(&wave, "ZOH_out");
        let at = PERIOD * (1.0 + position);
        let row = wave
            .rows()
            .filter(|r| (r[0] - at).abs() <= 4.0 * f64::EPSILON * at)
            .last()
            .expect("SOC split the step");
        // The switch or diode drop removes up to (I + 5 V / Roff) * Ron from
        // the inductor voltage. The current stays at or below its first peak.
        let limit = 2.0 * (PEAK + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS * at / 0.001;
        assert!(
            (row[col] - expected).abs() <= limit,
            "position {position}: {} A vs {expected} A",
            row[col]
        );
    }

    value["parts"]["DIRECT"] =
        json!({"type": "gain", "parameters": {"gain": 1}, "record": {"output": true}});
    value["nets"]["sense"] = json!(["CS.out", "ZOH.in", "DIRECT.in"]);
    let wave = simulate(&document(&value), || false).unwrap();
    let direct = channel(&wave, "DIRECT_out");
    // The SOC remains at the off midpoint, independent of the direct input.
    let first_tick = wave.rows().rfind(|row| row[0] == PERIOD).unwrap();
    let limit = 2.0 * (PEAK + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS * PERIOD / 0.001;
    assert!((first_tick[direct] - 1.0).abs() <= limit);
}

#[test]
fn pwm_midpoint_uses_latched_duty_through_zero_and_full_intervals() {
    let mut value = clamped_buck();
    value["parts"]["PWM"] = json!({
        "type": "dutyPwm", "parameters": {"frequency_Hz": 10_000}
    });
    value["parts"]["STEP"] = json!({
        "type": "step", "parameters": {"stepTime_s": 0.00015, "before": 0.5, "after": 1, "sampleClock": {"mode":"pwm","pwm":"PWM","position":0.5}},
        "record": {"output": true}
    });
    value["nets"]["duty"] = json!(["STEP.out", "PWM.duty"]);
    for (mode, events) in [
        (
            "onCenter",
            [(0.0, 1.0), (0.000125, 0.8125), (0.00025, 0.875)],
        ),
        (
            "offCenter",
            [(0.00005, 0.875), (0.000175, 0.8125), (0.0003, 1.0)],
        ),
    ] {
        value["parts"]["ZOH"]["parameters"]["soc"] = json!({"mode": mode, "pwm": "PWM"});
        for (event, expected) in events {
            let event: f64 = event;
            let mut check = |stop: f64, sparse: bool| {
                value["simulation"]["stopTime_s"] = json!(stop);
                if sparse {
                    value["simulation"]["outputStep_s"] = json!(15e-6);
                } else {
                    value["simulation"]
                        .as_object_mut()
                        .unwrap()
                        .remove("outputStep_s");
                }
                value["parts"]["STEP"]["record"]["output"] = json!(!sparse);
                let (wave, warnings) =
                    simulate_with_warnings(&document(&value), |_| false).unwrap();
                assert!(warnings.is_empty());
                let col = channel(&wave, "ZOH_out");
                let row = wave.rows().last().unwrap();
                assert_eq!(row[0], stop);
                // Duty 0, 0.5 and 1 keep the current between 0.75 A and its
                // 1 A start. The switch or diode drop removes up to
                // (I + 5 V / Roff) * Ron from the inductor voltage.
                let limit = 2.0 * (1.0 + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS * stop / 0.001;
                assert!(
                    (row[col] - expected).abs() <= limit,
                    "{mode} {stop:?}: {} A vs {expected} A",
                    row[col]
                );
                row[col]
            };
            if event == 0.0 {
                // At the first positive stop the zero-duty on interval has already captured.
                check(1e-6, false);
            } else {
                for stop in [event.next_down(), event, event.next_up()] {
                    let dense = check(stop, false);
                    assert_eq!(check(stop, true), dense);
                }
            }
        }
    }

    // The continuously evaluated current sensor can overflow before the
    // final SOC. Recording settings must preserve the first diagnostic.
    value["parts"]["ZOH"]["parameters"]["soc"] = json!({"mode": "onCenter", "pwm": "PWM"});
    value["parts"]["CS"]["parameters"]["gain"] = json!(1.7e308);
    let boundary = 3.5 / 10_000.0_f64;
    let mut first = None;
    for stop in [boundary.next_down(), boundary, boundary.next_up()] {
        value["simulation"]["stopTime_s"] = json!(stop);
        for record in [true, false] {
            value["parts"]["ZOH"]["record"]["output"] = json!(record);
            value["simulation"]["outputStep_s"] = json!(if record { 5e-6 } else { 15e-6 });
            let error = simulate(&document(&value), || false).unwrap_err();
            assert_eq!(error.target_id.as_deref(), Some("CS"));
            assert!(error.message.starts_with("Non-finite control output"));
            assert_eq!(
                *first.get_or_insert_with(|| error.message.clone()),
                error.message
            );
        }
    }
}

#[test]
fn pwm_boundary_soc_reads_left_limits_when_the_task_changes_duty() {
    let boundary = 1e-4_f64;
    for (mode, before, gate_left) in [("onCenter", 0.5, 0.0), ("offCenter", 1.0, 1.0)] {
        let mut value: Value = serde_json::from_str(BUCK).unwrap();
        value["simulation"] = json!({
            "timeStep_s": 5e-6, "stopTime_s": boundary
        });
        value["parts"]["PWM"] = json!({
            "type": "dutyPwm", "parameters": {"frequency_Hz": 10_000}
        });
        value["parts"]["CMD"] = json!({
            "type": "step", "parameters": {"stepTime_s": boundary, "before": before, "after": 0, "sampleClock": {"mode":"pwm","pwm":"PWM","position":0}}
        });
        let midpoint = json!({"mode": mode, "pwm": "PWM"});
        for (name, soc) in [
            ("S0", json!({"mode": "pwm", "pwm": "PWM", "position": 0})),
            ("ZOH", midpoint.clone()),
            ("GATE_SAMPLE", midpoint),
        ] {
            value["parts"][name] = json!({
                "type": "sampler", "parameters": {"soc": soc}, "record": {"output": true}
            });
        }
        value["nets"]["duty"] = json!(["CMD.out", "PWM.duty", "S0.in", "ZOH.in"]);
        value["parts"]["PWM"]["record"] = json!({"output": true});
        value["nets"]["gate"]
            .as_array_mut()
            .unwrap()
            .push(json!("GATE_SAMPLE.in"));

        let mut every_step = value.clone();
        every_step["parts"]["CMD"]["parameters"]
            .as_object_mut()
            .unwrap()
            .remove("sampleClock");
        for circuit in [&mut value, &mut every_step] {
            for stop in [boundary.next_down(), boundary, boundary.next_up()] {
                circuit["simulation"]["stopTime_s"] = json!(stop);
                for output_step in [5e-6, 15e-6] {
                    circuit["simulation"]["outputStep_s"] = json!(output_step);
                    for record in [true, false] {
                        circuit["parts"]["CMD"]["record"]["output"] = json!(record);
                        let (wave, warnings) =
                            simulate_with_warnings(&document(circuit), |_| false).unwrap();
                        assert!(warnings.is_empty());
                        let row = wave.rows().last().unwrap();
                        let read = |name| row[channel(&wave, name)];
                        assert_eq!(row[0], stop);
                        if record {
                            assert_eq!(read("CMD_out"), 0.0);
                        }
                        assert_eq!(read("S0_out"), before);
                        assert_eq!(read("ZOH_out"), before, "{mode} at {stop:?}");
                        assert_eq!(read("GATE_SAMPLE_out"), gate_left);
                        assert_eq!(read("PWM_out"), 0.0);
                    }
                }
            }
        }
    }
}

#[test]
fn source_preview_holds_zero_until_the_phased_clock() {
    let mut value = clamped_buck();
    value["parts"]["REF"] =
        json!({"type": "step", "parameters": {"before": 2, "after": 2, "stepTime_s": 0}});
    value["parts"]["PWM"] = json!({
        "type": "dutyPwm", "parameters": {"frequency_Hz": 10_000}
    });
    value["nets"]["command"] = json!(["REF.out", "PWM.duty"]);
    for task in [
        fixed(10000.0, 180.0),
        json!({"mode": "pwm", "pwm": "PWM", "position": 0.5}),
    ] {
        value["parts"]["REF"]["parameters"]["sampleClock"] = task;
        let preview = source_preview(&document(&value), "REF").unwrap();
        assert_eq!(preview.points, [[0.0, 0.0], [0.00005, 2.0], [0.0002, 2.0]]);
    }
}

#[test]
fn sum_uses_numbered_inputs_in_list_order() {
    for (inputs, values, expected) in [
        ("+-", vec![7.0, 2.0], 5.0),
        ("|+-", vec![2.0, 7.0], -5.0),
        ("++|--", vec![8.0, 4.0, 3.0, 2.0], 7.0),
        ("3", vec![1e16, -1e16, 1.0], 1.0),
        ("--+", vec![1e16, -1.0, 1e16], 0.0),
        ("-", vec![7.0], -7.0),
    ] {
        let mut value = json!({
            "version": 19,
            "simulation": {"stopTime_s": 1, "timeStep_s": 1},
            "parts": {"SUM": {"type": "sum", "parameters": {
                "inputs": inputs, "iconShape": "round"
            }, "record": {"output": true}}},
            "nets": {},
            "layout": {}
        });
        for (index, sample) in values.into_iter().enumerate() {
            let number = index + 1;
            let source = format!("SRC{number}");
            value["parts"][&source] = json!({"type": "constant", "parameters": {"value": sample}});
            value["nets"][format!("net{number}")] =
                json!([format!("{source}.out"), format!("SUM.in{number}")]);
        }
        let wave = simulate(&document(&value), || false).unwrap();
        assert_eq!(
            wave.rows().next().unwrap()[channel(&wave, "SUM_out")],
            expected,
            "{inputs}"
        );
    }
}

#[test]
fn control_blocks_sample_in_dependency_order_and_hold_between_ticks() {
    let wave = simulate(&Document::from_bytes(CONTROL.as_bytes()).unwrap(), || false).unwrap();
    let columns = ["CONST1", "RAMP1", "STEP1", "SUM1", "SUM2", "GAIN1", "LIM1"].map(|id| {
        let col = channel(&wave, &format!("{id}_out"));
        assert_eq!(wave.channels()[col].unit, "1");
        col
    });
    // Sum1 = 2 - ramp, Sum2 = step - Sum1. Gain = -2 * Sum2.
    let expected = [
        [2.0, 0.0, 1.0, 2.0, -1.0, 2.0, 1.25],
        [2.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.25],
        [2.0, 2.5, -1.0, -0.5, -0.5, 1.0, 1.0],
        [2.0, 3.0, -1.0, -1.0, 0.0, 0.0, 0.25],
    ];
    // Ts = 3/8 s, h = 1/4 s. Two ticks split steps, two land on the grid.
    // A step command at 5/8 s changes only at 3/4 s, the following tick.
    let schedule = [
        (0.0, 0),
        (0.25, 0),
        (0.375, 0),
        (0.375, 1),
        (0.5, 1),
        (0.75, 1),
        (0.75, 2),
        (1.0, 2),
        (1.125, 2),
        (1.125, 3),
        (1.25, 3),
        (1.5, 3),
    ];
    assert_eq!(wave.rows().len(), schedule.len());
    for (row, (time, values)) in wave.rows().zip(schedule) {
        assert_eq!(row[0], time);
        assert_eq!(columns.map(|c| row[c]), expected[values], "at {time} s");
    }
    let measured = wave.measure(&["LIM1_out".into()], 0.3, 0.45).unwrap();
    assert!((measured.channels[0].average.unwrap() - 0.75).abs() <= 1e-12);

    let mut decimated: Value = serde_json::from_str(CONTROL).unwrap();
    decimated["simulation"]["outputStep_s"] = json!(0.5);
    decimated["parts"]["RAMP1"]["parameters"]["finalValue"] = json!(6);
    let wave = simulate(&document(&decimated), || false).unwrap();
    let ramp = channel(&wave, "RAMP1_out");
    let samples: Vec<_> = wave.rows().map(|row| (row[0], row[ramp])).collect();
    // Off-grid ticks still update the held value. At stop the ramp changes
    // from (1.125 - 0.125)*4 to (1.5 - 0.125)*4, so both limits are recorded.
    assert_eq!(
        samples,
        [(0.0, 0.0), (0.5, 1.0), (1.0, 2.5), (1.5, 4.0), (1.5, 5.5)]
    );

    let mut decimal: Value = serde_json::from_str(CONTROL).unwrap();
    decimal["parts"]["STEP1"]["parameters"]["sampleClock"] = fixed(1.0 / 0.3, 0.0);
    decimal["simulation"]["stopTime_s"] = json!(1.0);
    decimal["parts"]["STEP1"]["parameters"]["stepTime_s"] = json!(0.9);
    let wave = simulate(&document(&decimal), || false).unwrap();
    let step = channel(&wave, "STEP1_out");
    assert_eq!(wave.rows().last().unwrap()[step], -1.0);
}

#[test]
fn source_preview_uses_the_recorded_control_ticks_and_step_clock_tolerance() {
    let mut circuit: Value = serde_json::from_str(CONTROL).unwrap();
    for at in [0.75_f64.next_down(), 0.75, 0.75_f64.next_up()] {
        circuit["parts"]["STEP1"]["parameters"]["stepTime_s"] = json!(at);
        let doc = document(&circuit);
        let wave = simulate(&doc, || false).unwrap();
        for id in ["CONST1", "STEP1", "RAMP1"] {
            let preview = source_preview(&doc, id).unwrap();
            let column = channel(&wave, &format!("{id}_out"));
            assert!(preview.hold_samples);
            for [time, value] in preview.points {
                let row = wave.rows().rfind(|row| row[0] == time).unwrap();
                assert_eq!(value, row[column], "{id} at {time}");
            }
        }
        let step = source_preview(&doc, "STEP1").unwrap();
        assert_eq!(step.points, [[0.0, 1.0], [0.75, -1.0], [1.5, -1.0]]);
        assert_eq!(step.events[0].time, at);
    }
    let ramp = source_preview(&document(&circuit), "RAMP1").unwrap();
    assert_eq!(ramp.events[0].time, 0.875);

    // A sample one ULP on either side of stop is evaluated at its own clock
    // time, but its new held value becomes visible at the recorded stop time.
    let sample = 0.75_f64;
    for stop in [sample.next_down(), sample, sample.next_up()] {
        circuit["simulation"]["stopTime_s"] = json!(stop);
        let doc = document(&circuit);
        let wave = simulate(&doc, || false).unwrap();
        for id in ["STEP1", "RAMP1"] {
            let preview = source_preview(&doc, id).unwrap();
            let column = channel(&wave, &format!("{id}_out"));
            let last = preview.points.len() - 1;
            let mut recorded = wave.rows().rev();
            let right = recorded.next().unwrap();
            let left = recorded.next().unwrap();
            assert_eq!(preview.points[last], [stop, right[column]]);
            assert_eq!(preview.points[last - 1][1], left[column]);
            assert_eq!(left[0], stop);
        }
    }

    circuit["simulation"]["stopTime_s"] = json!(1.5);
    circuit["parts"]["RAMP1"]["parameters"]["sampleClock"] = fixed(4096.0, 0.0);
    assert_decimated_ramp_preview_matches_wave(&document(&circuit));
}

#[test]
fn source_preview_decimates_ramp_at_the_default_control_ticks() {
    let mut circuit: Value = serde_json::from_str(CONTROL).unwrap();
    circuit["simulation"]["timeStep_s"] = json!(1.0 / 4096.0);
    circuit["parts"]["RAMP1"]["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("sampleClock");
    assert_decimated_ramp_preview_matches_wave(&document(&circuit));
}

fn assert_decimated_ramp_preview_matches_wave(doc: &Document) {
    let wave = simulate(doc, || false).unwrap();
    let column = channel(&wave, "RAMP1_out");
    let ramp = source_preview(doc, "RAMP1").unwrap();
    assert!(ramp.decimated);
    assert_eq!(ramp.points.len(), 256);
    assert_eq!(ramp.points[1][0], 0.125 + 1.0 / 4096.0);
    assert_eq!(ramp.points[254], [0.875, 3.0]);
    for [time, value] in ramp.points {
        let row = wave.rows().rfind(|row| row[0] == time).unwrap();
        assert_eq!(value, row[column], "ramp at {time}");
    }
}

#[test]
fn source_preview_matches_ideal_source_records_and_preserves_pwm_edges() {
    let mut circuit = json!({
        "version": 19,
        "simulation": { "timeStep_s": 0.03125, "stopTime_s": 0.6875 },
        "parts": {
            "V": { "type": "dc", "parameters": { "voltage_V": 2 }, "record": {"voltage": true} },
            "G": { "type": "ground", "parameters": {} },
            "M": { "type": "voltmeter", "parameters": {} }
        },
        "nets": { "p": ["V.p", "M.p"], "n": ["V.n", "G.ref", "M.n"] },
        "layout": {}
    });
    let doc = document(&circuit);
    let wave = simulate(&doc, || false).unwrap();
    let column = channel(&wave, "V_V");
    let dc = source_preview(&doc, "V").unwrap();
    assert_eq!(
        dc.points,
        [
            [0.0, wave.rows().next().unwrap()[column]],
            [0.6875, wave.rows().last().unwrap()[column]]
        ]
    );

    circuit["parts"]["V"] = json!({"type": "sine", "parameters": {
        "amplitude_V": 2, "frequency_Hz": 4
    }, "record": {"voltage": true}});
    let doc = document(&circuit);
    let wave = simulate(&doc, || false).unwrap();
    let sine = source_preview(&doc, "V").unwrap();
    assert_eq!(sine.points.len(), 256);
    assert_eq!(sine.points[0], [0.0, wave.rows().next().unwrap()[column]]);
    assert_eq!(
        sine.points[255],
        [0.6875, wave.rows().last().unwrap()[column]]
    );
    circuit["simulation"]["stopTime_s"] = json!(1);
    assert_eq!(
        source_preview(&document(&circuit), "V").unwrap().points[255][0],
        0.75
    );

    circuit["parts"]["V"] = json!({"type": "pwm", "record": {"output": true}, "parameters": {
        "duty": 0.5, "frequency_Hz": 4
    }});
    circuit["nets"] = json!({});
    circuit["parts"].as_object_mut().unwrap().remove("M");
    circuit["parts"].as_object_mut().unwrap().remove("G");
    circuit["simulation"]["stopTime_s"] = json!(0.6875);
    let doc = document(&circuit);
    let wave = simulate(&doc, || false).unwrap();
    let column = channel(&wave, "V_out");
    let pwm = source_preview(&doc, "V").unwrap();
    assert_eq!(pwm.points.last().unwrap()[0], 0.6875);
    for edge in [0.125, 0.25, 0.375, 0.5, 0.625] {
        let plotted: Vec<_> = pwm
            .points
            .iter()
            .filter(|point| point[0] == edge)
            .map(|point| point[1])
            .collect();
        let recorded: Vec<_> = wave
            .rows()
            .filter(|row| row[0] == edge)
            .map(|row| row[column])
            .collect();
        assert_eq!(plotted.len(), 2);
        assert_eq!(plotted, recorded);
    }
    circuit["simulation"]["stopTime_s"] = json!(1);
    assert_eq!(
        source_preview(&document(&circuit), "V")
            .unwrap()
            .points
            .last()
            .unwrap()[0],
        0.75
    );
}

#[test]
fn source_preview_keeps_both_pwm_values_when_falling_edge_rounds_to_stop() {
    let circuit = json!({
        "version": 19,
        "simulation": {
            "timeStep_s": 0.000001, "stopTime_s": 0.000011
        },
        "parts": {
            "V": {"type": "pwm", "record": {"output": true}, "parameters": {"frequency_Hz": 50000, "duty": 0.55}},
            "K": {"type": "constant", "parameters": {"value": 1}, "record": {"output": true}}
        },
        "nets": {},
        "layout": {}
    });
    let doc = document(&circuit);
    let stop = doc.stop_time_s();
    assert_eq!(0.55 / 50_000.0, stop.next_up());
    let wave = simulate(&doc, || false).unwrap();
    let meter = channel(&wave, "V_out");
    let recorded: Vec<_> = wave
        .rows()
        .rev()
        .take(2)
        .map(|row| [row[0], row[meter]])
        .collect();
    assert_eq!(recorded, [[stop, 0.0], [stop, 1.0]]);

    let preview = source_preview(&doc, "V").unwrap();
    let plotted: Vec<_> = preview.points.iter().rev().take(2).copied().collect();
    assert_eq!(plotted, recorded);
}

#[test]
fn rejects_invalid_source_parameters_before_preview_and_simulation() {
    for (example, id, parameter, value, message) in [
        (
            CONTROL,
            "RAMP1",
            "startTime_s",
            -1.0,
            "startTime_s must be nonnegative",
        ),
        (
            CONTROL,
            "STEP1",
            "stepTime_s",
            -1.0,
            "stepTime_s must be nonnegative",
        ),
        (BUCK, "PWM", "duty", 1.0, "PWM duty must be in (0, 1)"),
        (
            LOAD_STEP,
            "SW1",
            "switchTime_s",
            -1.0,
            "switchTime_s must be nonnegative",
        ),
        (
            RC,
            "V1",
            "internalResistance_ohm",
            -1.0,
            "internalResistance_ohm must be nonnegative",
        ),
    ] {
        let mut circuit: Value = serde_json::from_str(example).unwrap();
        circuit["parts"][id]["parameters"][parameter] = json!(value);
        let rejected = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap_err();
        assert_eq!(rejected.message, message);
        assert_eq!(rejected.reason, Some("domain"));
        assert_eq!(
            rejected.path.unwrap(),
            format!("/parts/{id}/parameters/{parameter}")
        );
    }
}

#[test]
fn rejects_numeric_and_formula_ramp_direction_during_document_validation() {
    let mut circuit: Value = serde_json::from_str(CONTROL).unwrap();
    for input in [json!(-1.0), json!("-1")] {
        circuit["parts"]["RAMP1"]["parameters"]["slope_per_s"] = input;
        let rejected = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap_err();
        assert_eq!(rejected.message, "Ramp slope must point toward finalValue");
        assert_eq!(rejected.reason, Some("domain"));
        assert_eq!(
            rejected.path.as_deref(),
            Some("/parts/RAMP1/parameters/slope_per_s")
        );
    }
}

#[test]
fn signal_probe_records_the_drivers_bits_with_or_without_output_recording() {
    // RAMP1 changes at the final sample. GAIN1 produces a negative zero on
    // earlier samples, which a floating-point equality check would miss.
    for stop in [1.5_f64.next_down(), 1.5, 1.5_f64.next_up()] {
        for stride in [None, Some(0.5)] {
            let mut value: Value = serde_json::from_str(CONTROL).unwrap();
            value["simulation"]["stopTime_s"] = json!(stop);
            if let Some(stride) = stride {
                value["simulation"]["outputStep_s"] = json!(stride);
            }
            value["parts"]["RAMP1"]["parameters"]["finalValue"] = json!(6);
            let (original, original_warnings) =
                simulate_with_warnings(&document(&value), |_| false).unwrap();
            for (probe, net) in [("Ramp", "ramp"), ("Gain", "scaled"), ("Limit", "limit")] {
                value["parts"][probe] = json!({"type": "voltageProbe", "parameters": {}});
                if net == "limit" {
                    value["nets"][net] = json!(["LIM1.out"]);
                }
                // Probe first exercises net classification independent of terminal order.
                value["nets"][net]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, json!(format!("{probe}.p")));
            }
            for record_output in [true, false] {
                for driver in ["RAMP1", "GAIN1", "LIM1"] {
                    value["parts"][driver]["record"]["output"] = json!(record_output);
                }
                let (wave, warnings) =
                    simulate_with_warnings(&document(&value), |_| false).unwrap();
                assert_eq!(json!(warnings), json!(original_warnings));
                assert_eq!(wave.rows().len(), original.rows().len());
                assert_eq!(
                    wave.rows()
                        .rev()
                        .take(2)
                        .map(|row| row[0])
                        .collect::<Vec<_>>(),
                    [stop; 2],
                );
                let mut columns = original
                    .channels()
                    .iter()
                    .enumerate()
                    .filter_map(|(from, column)| {
                        wave.channels()
                            .iter()
                            .position(|c| c.name == column.name)
                            .map(|to| (from, to))
                    })
                    .collect::<Vec<_>>();
                for (probe, driver) in [
                    ("Ramp", "RAMP1_out"),
                    ("Gain", "GAIN1_out"),
                    ("Limit", "LIM1_out"),
                ] {
                    let index = channel(&wave, probe);
                    assert_eq!(wave.channels()[index].unit, "1");
                    assert_eq!(
                        wave.channels().iter().any(|c| c.name == driver),
                        record_output
                    );
                    columns.push((channel(&original, driver), index));
                }
                assert_eq!(columns.len(), wave.channels().len());
                for (expected, actual) in original.rows().zip(wave.rows()) {
                    for &(from, to) in &columns {
                        assert_eq!(actual[to].to_bits(), expected[from].to_bits());
                    }
                }
            }
        }
    }
}

#[test]
fn sensors_match_the_meters_on_both_sides_of_pwm_edges() {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    value["simulation"]["stopTime_s"] = json!(160e-6);
    for (id, kind, gain) in [("VS1", "voltageSensor", 3.0), ("CS1", "currentSensor", 2.0)] {
        value["parts"][id] = json!({
            "type": kind, "parameters": {"gain": gain}, "record": {"output": true}
        });
    }
    value["parts"]["VG"] = json!({"type": "voltmeter", "parameters": {}});
    value["parts"]["AM1"] = json!({"type": "ammeter", "parameters": {}});
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .extend([json!("VS1.n"), json!("VG.n")]);
    let pins = value["nets"]["sw"].as_array_mut().unwrap();
    *pins.iter_mut().find(|pin| **pin == "L1.p").unwrap() = json!("AM1.p");
    pins.extend([json!("VS1.p"), json!("VG.p")]);
    value["nets"]["meter"] = json!(["AM1.n", "CS1.n"]);
    value["nets"]["coil"] = json!(["CS1.p", "L1.p"]);

    // At the 50 us edge the inductor current is at most 5 V * 50 us / 1 mH.
    // The conducting switch or diode carries it plus the other one's leakage.
    let limit = 2.0 * (5.0 * 50e-6 / 1e-3 + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS;
    let wave = simulate(&document(&value), || false).unwrap();
    let [vg, am, vs, cs] = ["VG_V", "AM1_A", "VS1_out", "CS1_out"].map(|name| channel(&wave, name));
    // Every row, also at a natural diode event between grid times, holds the
    // sensors of its own solution, and no time has a third row.
    let mut times = 0;
    let mut rows_of_time = 0;
    let mut previous = f64::NAN;
    for row in wave.rows() {
        assert_eq!(row[vs].to_bits(), (3.0 * row[vg]).to_bits());
        assert!((row[cs] + 2.0 * row[am]).abs() <= 1e-12);
        rows_of_time = if row[0] == previous {
            rows_of_time + 1
        } else {
            times += 1;
            1
        };
        assert!(rows_of_time <= 2, "{} s", row[0]);
        previous = row[0];
    }
    assert!(times > 1600);
    let edge: Vec<_> = wave
        .rows()
        .filter(|row| (row[0] - 50e-6).abs() < 1e-18)
        .collect();
    let [left, right] = edge[..] else {
        panic!("two rows at the edge")
    };
    // 3·5 V before the edge and 3·0 V after it.
    assert!((left[vs] - 15.0).abs() <= 3.0 * limit);
    assert!(right[vs].abs() <= 3.0 * limit);
    assert!(left[cs] < 0.0 && right[cs] < 0.0);
}

#[test]
fn off_grid_soc_reads_direct_sensor_and_gain_at_the_sample_time() {
    let mut value: Value = serde_json::from_str(RC).unwrap();
    let sample = 15e-6_f64;
    value["simulation"]["stopTime_s"] = json!(25e-6);
    value["parts"]["VS"] =
        json!({"type":"voltageSensor","parameters":{"gain":3},"record":{"output":true}});
    value["parts"]["GAIN"] =
        json!({"type":"gain","parameters":{"gain":2},"record":{"output":true}});
    for id in ["DIRECT", "SCALED"] {
        value["parts"][id] = json!({"type":"sampler","parameters":{"soc":fixed(0.5/sample,180.0)},"record":{"output":true}});
    }
    value["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.p"));
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.n"));
    value["nets"]["sensor"] = json!(["VS.out", "DIRECT.in", "GAIN.in"]);
    value["nets"]["gain"] = json!(["GAIN.out", "SCALED.in"]);
    let wave = simulate(&document(&value), || false).unwrap();
    let rows: Vec<_> = wave
        .rows()
        .filter(|row| (row[0] - sample).abs() < 1e-18)
        .collect();
    let [left, right] = rows[..] else {
        panic!("expected both SOC limits")
    };
    let [v, sensor, gain, direct, scaled] =
        ["VC_V", "VS_out", "GAIN_out", "DIRECT_out", "SCALED_out"].map(|name| channel(&wave, name));
    // Both SOCs read the sensor at 15 µs, directly or through the gain.
    assert_eq!(right[direct].to_bits(), (left[v] * 3.0).to_bits());
    assert_eq!(right[scaled].to_bits(), (right[direct] * 2.0).to_bits());
    // Nothing switches, so the sensor and the gain have the same values at
    // 15 µs in both rows. Only the samples step there, from their initial zero.
    for row in [left, right] {
        assert_eq!(row[sensor].to_bits(), (row[v] * 3.0).to_bits());
        assert_eq!(row[gain].to_bits(), (row[sensor] * 2.0).to_bits());
    }
    assert_eq!(left[v].to_bits(), right[v].to_bits());
    assert_eq!([left[direct], left[scaled]], [0.0, 0.0]);
    assert!(right[scaled] > 0.0);
}

#[test]
fn final_control_change_at_pwm_edge_matches_the_rows_of_a_longer_run() {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    let edge = 50e-6;
    value["simulation"]["timeStep_s"] = json!(3e-7);
    value["parts"]["PWM"]["record"] = json!({"output": true});

    let at_edge = |value: &mut Value, short| {
        value["simulation"]["stopTime_s"] = json!(if short { edge } else { 51e-6 });
        let wave = simulate(&document(value), || false).unwrap();
        let rows: Vec<_> = wave.rows().filter(|row| row[0] == edge).collect();
        [rows[0].to_vec(), rows[rows.len() - 1].to_vec()]
    };
    // The inductor current at the edge is at most 5 V * 50 us / 1 mH. The
    // conducting switch carries it plus the open diode's leakage.
    let limit = 2.0 * (5.0 * edge / 1e-3 + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS;

    value["parts"]["VS"] = json!({
        "type": "voltageSensor", "parameters": {"gain": 2}, "record": {"output": true}
    });
    value["parts"]["S"] = json!({
        "type": "step", "parameters": {"stepTime_s": edge, "before": 0, "after": 1, "sampleClock": fixed(1.0/edge,0.0)},
        "record": {"output": true}
    });
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.p"));
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.n"));
    let continued = at_edge(&mut value, false);
    // PWM_out drops as the step changes. VS_out is twice the switching node
    // voltage of each side: 5 V before the edge and 0 V after it.
    assert_eq!(continued[0][2..4], [1.0, 0.0]);
    assert_eq!(continued[1][2..4], [0.0, 1.0]);
    for (row, sensed) in continued.iter().zip([10.0, 0.0]) {
        assert!((row[4] - sensed).abs() <= 2.0 * limit);
    }
    assert_eq!(at_edge(&mut value, true), continued);
}

#[test]
fn final_pwm_control_rows_at_70_us() {
    check_pwm_control_stop(50_000.0, 2.5e-6, 70e-6, 70e-6, 70e-6);
}

#[test]
fn final_pwm_control_rows_at_50_us_on_the_default_grid() {
    check_pwm_control_stop(10_000.0, 1e-7, 50e-6, 50e-6, 50e-6);
}

#[test]
fn final_pwm_control_rows_match_with_one_ulp_clock_offsets() {
    let adjacent = |t: f64| [t.next_down(), t, t.next_up()];
    for (frequency, cycle) in [
        (10_000.0, 0.0),
        (20_000.0, 1.0),
        (40_000.0, 2.0),
        (50_000.0, 3.0),
    ] {
        let edge = (cycle + 0.5) / frequency;
        for ticks in [7.0, 28.0, 500.0] {
            for step in adjacent(edge / ticks) {
                let grid = ticks * step;
                for sample in adjacent(edge) {
                    for boundary in [grid, edge, sample] {
                        for stop in adjacent(boundary) {
                            check_pwm_control_stop(frequency, step, edge, sample, stop);
                        }
                    }
                }
            }
        }
    }
}

fn check_pwm_control_stop(frequency: f64, step: f64, edge: f64, sample: f64, stop: f64) {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    value["simulation"]["timeStep_s"] = json!(step);
    value["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(frequency);
    value["parts"]["ZOH"] = json!({
        "type": "sampler", "parameters": {"soc": fixed(0.5/sample, 180.0)},
        "record": {"output": true}
    });

    value["parts"]["S"] = json!({
        "type": "step", "parameters": {"stepTime_s": sample, "before": 0, "after": 1, "sampleClock": fixed(1.0/sample,0.0)},
        "record": {"output": true}
    });
    value["parts"]["VP1"] = json!({"type": "voltageProbe", "parameters": {}});
    value["nets"]["command"] = json!(["VP1.p", "S.out"]);
    value["nets"]["gate"]
        .as_array_mut()
        .unwrap()
        .push(json!("ZOH.in"));
    let context = format!(
        "frequency={frequency}, step={step:?}, edge={edge:?}, Ts={sample:?}, stop={stop:?}"
    );
    let simulate_until = |stop, value: &mut Value| {
        value["simulation"]["stopTime_s"] = json!(stop);
        simulate(&document(value), || false).unwrap_or_else(|error| panic!("{context}: {error}"))
    };
    let short = simulate_until(stop, &mut value);
    let long = simulate_until(edge + 1e-6, &mut value);
    // The short run labels the merged rows with stop; the long run uses the
    // nearby grid or clock boundary. Compare times within roundoff.
    let time_tolerance = 8.0 * f64::EPSILON * edge;
    let at_edge = |wave: &litzsim_core::waves::Waveform| {
        wave.rows()
            .filter(|row| (row[0] - edge).abs() <= time_tolerance)
            .map(<[f64]>::to_vec)
            .collect::<Vec<_>>()
    };
    let final_rows = at_edge(&short);
    let continued = at_edge(&long);
    assert_eq!(final_rows.len(), 2, "{context}: short");
    assert_eq!(continued.len(), 2, "{context}: long");
    assert_eq!(
        short
            .rows()
            .rev()
            .take(2)
            .map(|row| row[0])
            .collect::<Vec<_>>(),
        [stop; 2],
        "{context}"
    );
    assert_eq!(continued[0][2..], [1.0, 0.0, 0.0, 0.0], "{context}");
    assert_eq!(continued[1][2..], [0.0, 1.0, 1.0, 1.0], "{context}");
    for wave in [&short, &long] {
        let (driver, probe) = (channel(wave, "S_out"), channel(wave, "VP1"));
        assert!(
            wave.rows()
                .all(|row| row[driver].to_bits() == row[probe].to_bits()),
            "{context}"
        );
    }
    for (final_row, continued_row) in final_rows.iter().zip(&continued) {
        assert!(
            (final_row[0] - continued_row[0]).abs() <= time_tolerance,
            "{context}"
        );
        // Moving the solve time by one ULP may round the capacitor voltage differently.
        assert!(
            (final_row[1] - continued_row[1]).abs() <= 1e-12,
            "{context}"
        );
        assert_eq!(final_row[2..], continued_row[2..], "{context}");
    }
}

#[test]
fn control_execution_reports_the_cycle_and_driverless_inputs() {
    let mut value: Value = serde_json::from_str(CONTROL).unwrap();
    value["nets"]["constant"] = json!(["GAIN1.out", "SUM1.in1", "LIM1.in"]);
    value["nets"].as_object_mut().unwrap().remove("scaled");
    value["nets"]["ramp"] = json!(["RAMP1.out", "SUM1.in2", "SUM2.in1"]);
    value["nets"].as_object_mut().unwrap().remove("step");
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("GAIN1"));
    assert_eq!(error.message, "Algebraic loop: GAIN1, SUM2, SUM1");
    value["parts"]["VP1"] = json!({"type": "voltageProbe", "parameters": {}});
    value["nets"]["observed"] = json!(["VP1.p", "LIM1.out"]);
    let probed_error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(json!(probed_error), json!(error));

    value["nets"]["constant"] = json!(["SUM1.in1", "LIM1.in"]);
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("LIM1"));
    assert!(error.message.contains("Unconnected signal input LIM1.in"));
    value["nets"]["constant"] = json!(["VP1.p", "SUM1.in1", "LIM1.in"]);
    value["nets"].as_object_mut().unwrap().remove("observed");
    let probed_error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(json!(probed_error), json!(error));
    value["parts"].as_object_mut().unwrap().remove("VP1");
    value["nets"]["constant"] = json!(["CONST1.out", "SUM1.in1"]);
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("LIM1"));
    assert!(error.message.contains("Unconnected signal input LIM1.in"));
}

const LOAD_STEP: &str = include_str!("../../../examples/rc-load-step.litzsim");

#[test]
fn current_jump_uses_only_recorded_pairs_including_the_final_one() {
    let mut circuit: Value = serde_json::from_str(LOAD_STEP).unwrap();
    // Close SW1 directly across the charged capacitor, between output ticks.
    circuit["parts"].as_object_mut().unwrap().remove("R2");
    circuit["layout"].as_object_mut().unwrap().remove("R2");
    circuit["nets"].as_object_mut().unwrap().remove("branch");
    circuit["nets"]["output"] = json!(["R1.n", "C1.p", "SW1.p"]);
    circuit["parts"]["C1"]["record"]["current"] = json!(true);
    let edge = 755e-6;
    let run = |value: &Value| simulate_with_warnings(&document(value), |_| false).unwrap();
    let (wave, warnings) = run(&circuit);
    assert_eq!(warnings.len(), 2);
    let mut rows = wave.rows().skip_while(|row| row[0] < edge);
    let left = rows.next().unwrap();
    let right = rows.next().unwrap();
    let next = rows.next().unwrap();
    assert_eq!((left[0], right[0]), (edge, edge));
    for id in ["SW1", "C1"] {
        let column = channel(&wave, &format!("{id}_A"));
        let w = warnings.iter().find(|w| w.part_ids == [id]).unwrap();
        assert_eq!(w.code, "currentJump");
        let jump = w.current_jump.as_ref().unwrap();
        assert_eq!(jump.count, 1);
        assert_eq!(jump.first, jump.peak);
        assert_eq!(jump.first.time_s, edge);
        assert_eq!(jump.first.left_a, left[column]);
        assert_eq!(jump.first.right_a, right[column]);
        assert_eq!(jump.first.next_interval_s, Some(next[0] - edge));
    }
    let voltage_only = litzsim_core::waves::record_only(&["C1_V".into()], || run(&circuit));
    assert!(voltage_only.1.is_empty());
    circuit["simulation"]["outputStep_s"] = json!(20e-6);
    assert!(run(&circuit).1.is_empty());
    circuit["simulation"]["stopTime_s"] = json!(edge);
    let (_, final_warnings) = run(&circuit);
    assert_eq!(final_warnings.len(), 2);
    for w in final_warnings {
        let jump = w.current_jump.unwrap();
        assert_eq!(jump.first.time_s, edge);
        assert_eq!(jump.first.next_interval_s, None);
    }
}

#[test]
fn timed_switch_closes_a_parallel_rc_load_off_grid() {
    let mut circuit: Value = serde_json::from_str(LOAD_STEP).unwrap();
    let edge = 755e-6;
    let before = |time: f64| 5.0 * (1.0 - (-time / 1e-3).exp());
    let after = |time: f64| 2.5 + (before(edge) - 2.5) * (-(time - edge) / 5e-4).exp();
    // The capacitor stays below the 5 V source. R2 is 1 kOhm.
    let closed_voltage = 2.0 * (5.0 / 1000.0) * SWITCH_ON_OHMS;
    let closed_current = 2.0 * 5.0 * SWITCH_ON_OHMS / (1000.0 * 1000.0);
    let open_current = 2.0 * 5.0 / SWITCH_OFF_OHMS;
    let open_voltage = open_current * 1000.0;
    let wave = simulate(&document(&circuit), || false).unwrap();
    let (v, sw_v, sw_i) = (
        channel(&wave, "C1_V"),
        channel(&wave, "SW1_V"),
        channel(&wave, "SW1_A"),
    );
    let at_edge: Vec<_> = wave.rows().filter(|row| row[0] == edge).collect();
    let at_edge = [at_edge[0], at_edge[at_edge.len() - 1]];
    assert!((at_edge[0][v] - at_edge[1][v]).abs() <= 1e-12 * at_edge[0][v].abs());
    let preview = source_preview(&document(&circuit), "SW1").unwrap();
    assert_eq!(preview.events[0].time, edge);
    let recorded = at_edge.iter().map(|row| {
        if row[sw_v].abs() <= 2.0 * row[sw_i].abs() * SWITCH_ON_OHMS {
            1.0
        } else {
            0.0
        }
    });
    assert!(
        preview
            .points
            .iter()
            .filter(|point| point[0] == edge)
            .map(|point| point[1])
            .eq(recorded)
    );
    let mut closed = false;
    for row in wave.rows() {
        let expected = if closed {
            after(row[0])
        } else {
            before(row[0])
        };
        // h/tau <= 0.004 on either segment. Allow 8 mV for the integration
        // error, including the carried edge error.
        assert!((row[v] - expected).abs() < 8e-3, "{row:?}");
        if closed {
            assert!(row[sw_v].abs() <= closed_voltage, "{row:?}");
            assert!(
                (row[sw_i] - row[v] / 1000.0).abs() <= closed_current,
                "{row:?}"
            );
        } else {
            assert!(row[sw_i].abs() <= open_current, "{row:?}");
            assert!((row[sw_v] - row[v]).abs() <= open_voltage, "{row:?}");
        }
        closed |= row[0] == edge;
    }
    circuit["simulation"]["outputStep_s"] = json!(20e-6);
    let sparse = simulate(&document(&circuit), || false).unwrap();
    let full_grid = wave.rows().filter(|row| row[0] != edge).step_by(10);
    assert!(sparse.rows().eq(full_grid));
    circuit["simulation"]["stopTime_s"] = json!(edge);
    let short = simulate(&document(&circuit), || false).unwrap();
    let short_edge: Vec<_> = short.rows().filter(|row| row[0] == edge).collect();
    assert_eq!(short_edge[0], at_edge[0]);
    assert_eq!(short_edge[short_edge.len() - 1], at_edge[1]);
}

#[test]
fn timed_switch_opens_a_parallel_rl_load_off_grid() {
    let mut circuit: Value = serde_json::from_str(LOAD_STEP).unwrap();
    circuit["parts"]["R1"] = json!({
        "type": "inductor", "parameters": {"inductance_H": 0.001, "initialCurrent_A": 0.5},
        "record": {"current": true}
    });
    circuit["parts"]["C1"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 1}});
    circuit["parts"]["R2"]["parameters"]["resistance_ohm"] = json!(1);
    circuit["parts"]["SW1"]["parameters"]["initiallyClosed"] = json!(1);
    let edge = 755e-6;
    let before = |time: f64| 10.0 + (0.5 - 10.0) * (-time / 2e-3).exp();
    let after = |time: f64| 5.0 + (before(edge) - 5.0) * (-(time - edge) / 1e-3).exp();
    // The inductor current stays below 5 V / 0.5 Ohm. Each load resistor is 1 Ohm.
    let peak = 10.0;
    // The closed switch carries half of it. Its resistance shifts I/4 * Ron
    // from the switch branch to the 1 Ohm load.
    let closed_voltage = 2.0 * (peak / 2.0) * SWITCH_ON_OHMS;
    let closed_share = 2.0 * peak * SWITCH_ON_OHMS / 4.0;
    // The open switch leaks V / Roff with V <= I * 1 Ohm. The leakage drops
    // across R2 and reduces the 1 Ohm load voltage by the same amount.
    let open_current = 2.0 * peak * 1.0 / SWITCH_OFF_OHMS;
    let open_voltage = 2.0 * (2.0 * peak * 1.0 / SWITCH_OFF_OHMS);
    let wave = simulate(&document(&circuit), || false).unwrap();
    let (i, sw_v, sw_i) = (
        channel(&wave, "R1_A"),
        channel(&wave, "SW1_V"),
        channel(&wave, "SW1_A"),
    );
    let at_edge: Vec<_> = wave.rows().filter(|row| row[0] == edge).collect();
    let at_edge = [at_edge[0], at_edge[at_edge.len() - 1]];
    assert_eq!(at_edge[0][i], at_edge[1][i]);
    let mut open = false;
    for row in wave.rows() {
        let expected = if open { after(row[0]) } else { before(row[0]) };
        // h/tau <= 0.002: allow 5 mA including error carried across the edge.
        assert!((row[i] - expected).abs() < 5e-3, "{row:?}");
        if open {
            assert!(row[sw_i].abs() <= open_current, "{row:?}");
            assert!((row[sw_v] - row[i]).abs() <= open_voltage, "{row:?}");
        } else {
            assert!(row[sw_v].abs() <= closed_voltage, "{row:?}");
            assert!((row[sw_i] - row[i] / 2.0).abs() <= closed_share, "{row:?}");
        }
        open |= row[0] == edge;
    }
}

#[test]
fn timed_switch_and_control_share_final_rows_with_one_ulp_clock_offsets() {
    let adjacent = |time: f64| [time.next_down(), time, time.next_up()];
    let mut circuit: Value = serde_json::from_str(LOAD_STEP).unwrap();
    let edge = 750e-6;
    circuit["parts"]["S"] = json!({
        "type": "step", "parameters": {"stepTime_s": edge, "before": 0, "after": 1, "sampleClock": fixed(1.0/edge,0.0)},
        "record": {"output": true}
    });
    // The capacitor stays below the 5 V source. R2 is 1 kOhm.
    let open_current = 2.0 * 5.0 / SWITCH_OFF_OHMS;
    let closed_voltage = 2.0 * (5.0 / 1000.0) * SWITCH_ON_OHMS;
    let conducting =
        |voltage: f64, current: f64| voltage.abs() <= 2.0 * current.abs() * SWITCH_ON_OHMS;
    for step in [edge / 7.0, edge / 500.0].into_iter().flat_map(adjacent) {
        circuit["simulation"]["timeStep_s"] = json!(step);
        for at in adjacent(edge) {
            circuit["parts"]["SW1"]["parameters"]["switchTime_s"] = json!(at);
            for sample in adjacent(edge) {
                circuit["parts"]["S"]["parameters"]["sampleClock"] = fixed(1.0 / sample, 0.0);
                circuit["simulation"]["stopTime_s"] = json!(0.001);
                let long = simulate(&document(&circuit), || false).unwrap();
                let continued: Vec<_> = long
                    .rows()
                    .filter(|row| (row[0] - edge).abs() <= 8.0 * f64::EPSILON * edge)
                    .collect();
                let continued = [continued[0], continued[continued.len() - 1]];
                for stop in adjacent(edge) {
                    circuit["simulation"]["stopTime_s"] = json!(stop);
                    let short_doc = document(&circuit);
                    let short = simulate(&short_doc, || false).unwrap();
                    let final_rows: Vec<_> = short.rows().filter(|row| row[0] == stop).collect();
                    let final_rows = [final_rows[0], final_rows[final_rows.len() - 1]];
                    assert_eq!(short.rows().last().unwrap()[0], stop);
                    let (v, sw_v, sw_i, out) = (
                        channel(&short, "C1_V"),
                        channel(&short, "SW1_V"),
                        channel(&short, "SW1_A"),
                        channel(&short, "S_out"),
                    );
                    assert_eq!(final_rows[0][out], 0.0);
                    assert_eq!(final_rows[1][out], 1.0);
                    assert!(final_rows[0][sw_i].abs() <= open_current);
                    assert!(final_rows[0][sw_v] > 2.0);
                    assert!(final_rows[1][sw_v].abs() <= closed_voltage);
                    assert!(final_rows[1][sw_i] > 2e-3);
                    let preview = source_preview(&short_doc, "SW1").unwrap();
                    let states: Vec<_> = final_rows
                        .iter()
                        .map(|row| [row[0], f64::from(conducting(row[sw_v], row[sw_i]))])
                        .collect();
                    assert_eq!(&preview.points[preview.points.len() - 2..], states);
                    assert_eq!(preview.events[0].time, stop);
                    for (short, long) in final_rows.into_iter().zip(continued) {
                        for index in [v, sw_v, sw_i] {
                            assert!((short[index] - long[index]).abs() <= 1e-12);
                        }
                        assert_eq!(short[out], long[out]);
                    }
                }
            }
        }
    }
}

#[test]
fn integrator_and_pi_update_at_each_tick_and_saturate_without_winding_up() {
    let value = json!({
        "version": 19,
        "layout": {},
        "simulation": {"timeStep_s": 0.25, "stopTime_s": 1.5},
        "parts": {
            "S": {"type": "step", "parameters": {"before": 2, "after": -1, "stepTime_s": 0.75, "sampleClock": fixed(4.0,0.0)}},
            "R": {"type": "step", "parameters": {"before": 0, "after": 2, "stepTime_s": 1.5, "sampleClock": fixed(4.0,0.0)}},
            "E": {"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}},
            "I": {"type": "integrator", "parameters": {"initialValue": 0.25, "min": -0.25, "max": 1}, "record": {"output": true}},
            "PI": {"type": "pi", "parameters": {"kp": 0.25, "ki": 1, "initialIntegral": 0.25, "min": -0.5, "max": 1}, "record": {"output": true}},
            "GP": {"type": "gain", "parameters": {"gain": 0.17}},
            "GI": {"type": "gain", "parameters": {"gain": 0.3}},
            "II": {"type": "integrator", "parameters": {"initialValue": 0.125, "min": -1, "max": 1}},
            "SUM": {"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}, "record": {"output": true}},
            "UNCLAMPED": {"type": "pi", "parameters": {"kp": 0.17, "ki": 0.3, "initialIntegral": 0.125, "min": -1, "max": 1}, "record": {"output": true}},
            "NEG": {"type": "constant", "parameters": {"value": -1}},
            "UNWIND": {"type": "pi", "parameters": {"kp": 0, "ki": 1, "initialIntegral": 2, "min": 0, "max": 1, "sampleClock": fixed(4.0,0.0)}, "record": {"output": true}}
        },
        "nets": {
            "step": ["S.out", "E.in1"], "reverse": ["R.out", "E.in2"],
            "error": ["E.out", "I.in", "PI.in", "GP.in", "GI.in", "UNCLAMPED.in"],
            "p": ["GP.out", "SUM.in1"], "di": ["GI.out", "II.in"], "i": ["II.out", "SUM.in2"],
            "negative": ["NEG.out", "UNWIND.in"]
        }
    });
    let wave = simulate(&document(&value), || false).unwrap();
    let [i, pi, sum, unclamped, unwind] =
        ["I_out", "PI_out", "SUM_out", "UNCLAMPED_out", "UNWIND_out"]
            .map(|name| channel(&wave, name));
    for row in wave.rows() {
        assert_eq!(
            row[sum].to_bits(),
            row[unclamped].to_bits(),
            "at {} s",
            row[0]
        );
    }
    // At the top rail the PI integral stays at 0.25 for three ticks. At
    // the bottom rail it stays at -0.25 on the sixth tick. Reversing the
    // input releases either rail immediately. The standalone integral clamps its state.
    let expected = [
        [0.75, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.75, -0.25, 1.0],
        [0.5, -0.5, 0.75],
        [0.25, -0.5, 0.5],
        [0.5, 0.25, 0.25],
    ];
    for (tick, expected) in expected.into_iter().enumerate() {
        let row = wave
            .rows()
            .rev()
            .find(|row| row[0] == tick as f64 * 0.25)
            .unwrap();
        assert_eq!([row[i], row[pi], row[unwind]], expected, "tick {tick}");
    }
}

fn buck_with_duty_input(command: Value) -> Value {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    value["parts"]["PWM"] = json!({"type": "dutyPwm", "parameters": {"frequency_Hz": 10000}});
    value["parts"]["COMMAND"] = command;
    value["parts"]["PWM"]["record"] = json!({"output": true});
    value["nets"]["duty"] = json!(["COMMAND.out", "PWM.duty"]);
    value
}

#[test]
fn constant_duty_input_matches_fixed_pwm_bit_for_bit() {
    for (frequency, duty, ts) in [
        (10_000.0, 0.5, 50e-6),
        (50_000.0, 0.3, 13e-6),
        (37_000.0, 0.8, 17e-6),
        (100_000.0, 0.374, 10e-6),
    ] {
        let mut value = buck_with_duty_input(
            json!({"type": "step", "parameters": {"before": duty, "after": duty, "stepTime_s": 0, "sampleClock": fixed(1.0/ts,0.0)}}),
        );
        value["parts"]["PWM"]["parameters"]["frequency_Hz"] = json!(frequency);
        let sampled = simulate(&document(&value), || false).unwrap();
        if frequency == 100_000.0 {
            let gate = channel(&sampled, "PWM_out");
            let edge_levels: Vec<_> = sampled
                .rows()
                .filter(|row| row[0] == 3.74e-6)
                .map(|row| row[gate])
                .collect();
            assert_eq!(
                edge_levels,
                [1.0, 0.0],
                "the first falling edge splits the 0.1 µs grid"
            );
        }
        value["parts"]["PWM"]["type"] = json!("pwm");
        value["parts"]["PWM"]["parameters"]["duty"] = json!(duty);
        value["nets"].as_object_mut().unwrap().remove("duty");
        let fixed = simulate(&document(&value), || false).unwrap();
        assert_eq!(sampled.channels(), fixed.channels());
        assert_eq!(sampled.rows().len(), fixed.rows().len());
        for (sampled, fixed) in sampled.rows().zip(fixed.rows()) {
            assert!(
                sampled
                    .iter()
                    .zip(fixed)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "{frequency} Hz, duty {duty}: {sampled:?} != {fixed:?}"
            );
        }
    }
}

#[test]
fn coincident_carrier_uses_pi_output_from_left_limit_gate_measurement() {
    let mut value = buck_with_duty_input(json!({
        "type": "pi", "parameters": {"kp": 1, "ki": 0, "initialIntegral": 0, "min": 0, "max": 1},
        "record": {"output": true}
    }));
    value["simulation"] = json!({"timeStep_s": 3e-7, "stopTime_s": 210e-6});
    value["parts"]["REF"] = json!({"type": "constant", "parameters": {"value": 1}});
    value["parts"]["ERROR"] =
        json!({"type": "sum", "parameters": {"inputs": "|+-", "iconShape": "round"}});
    value["nets"]["reference"] = json!(["REF.out", "ERROR.in1"]);
    value["parts"]["SAMPLE"] = json!({"type": "sampler", "parameters": {"soc": {"mode": "fixed", "frequency_Hz": 10000, "phase_deg": 0}}, "record": {"output": true}});
    value["nets"]["gate"]
        .as_array_mut()
        .unwrap()
        .push(json!("SAMPLE.in"));
    value["nets"]["sensed"] = json!(["SAMPLE.out", "ERROR.in2"]);
    value["nets"]["error"] = json!(["ERROR.out", "COMMAND.in"]);

    let wave = simulate(&document(&value), || false).unwrap();
    let columns = ["PWM_out", "SAMPLE_out", "COMMAND_out"].map(|name| channel(&wave, name));
    let at = |time| {
        wave.rows()
            .filter(|row| row[0] == time)
            .map(|row| columns.map(|column| row[column]))
            .collect::<Vec<_>>()
    };
    assert_eq!(at(0.0), [[1.0, 0.0, 1.0]]);
    assert_eq!(at(100e-6), [[1.0, 0.0, 1.0], [0.0, 1.0, 0.0]]);
    assert_eq!(at(200e-6), [[0.0, 1.0, 0.0], [1.0, 0.0, 1.0]]);
}

#[test]
fn duty_pwm_holds_until_carrier_start_and_clamps_without_extra_gate_edges() {
    let mut value = buck_with_duty_input(
        json!({"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}}),
    );
    value["simulation"] = json!({
        "timeStep_s": 3e-6, "stopTime_s": 470e-6
    });
    value["parts"]["A"] = json!({"type": "step", "parameters": {"before": 0.25, "after": 1.5, "stepTime_s": 70e-6, "sampleClock": fixed(1.0/70e-6,0.0)}});
    value["parts"]["B"] = json!({"type": "step", "parameters": {"before": 0, "after": -2, "stepTime_s": 210e-6, "sampleClock": fixed(1.0/70e-6,0.0)}});
    value["parts"]["C"] = json!({"type": "step", "parameters": {"before": 0, "after": 1, "stepTime_s": 350e-6, "sampleClock": fixed(1.0/70e-6,0.0)}});
    value["parts"]["OFFSET"] =
        json!({"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}});
    value["nets"]["a"] = json!(["A.out", "COMMAND.in1"]);
    value["nets"]["b"] = json!(["B.out", "OFFSET.in1"]);
    value["nets"]["c"] = json!(["C.out", "OFFSET.in2"]);
    value["nets"]["offset"] = json!(["OFFSET.out", "COMMAND.in2"]);

    let wave = simulate(&document(&value), || false).unwrap();
    let gate = channel(&wave, "PWM_out");
    let mut previous = wave.rows().next().unwrap();
    assert_eq!(previous[gate], 1.0);
    let mut edges = Vec::new();
    for row in wave.rows().skip(1) {
        if previous[gate] != row[gate] {
            assert_eq!(previous[0], row[0]);
            edges.push((row[0], row[gate]));
        }
        previous = row;
    }
    let expected = [
        (25e-6, 0.0),
        (100e-6, 1.0),
        (300e-6, 0.0),
        (400e-6, 1.0),
        (450e-6, 0.0),
    ];
    assert_eq!(edges.len(), expected.len());
    for ((time, gate), (edge, level)) in edges.into_iter().zip(expected) {
        assert!((time - edge).abs() <= 1e-18);
        assert_eq!(gate, level);
    }
    value["nets"].as_object_mut().unwrap().remove("duty");
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("PWM"));
    assert!(error.message.contains("Unconnected signal input PWM.duty"));
}

#[test]
fn duty_pwm_uses_coincident_samples_at_carrier_start_and_handles_final_edges() {
    let adjacent = |t: f64| [t.next_down(), t, t.next_up()];
    for (edge, before, after, gate_levels) in [
        (50e-6, 0.5, 1.0, [1.0, 0.0]),
        (100e-6, 0.0, 0.5, [0.0, 1.0]),
        (100e-6, 1.0, 0.0, [1.0, 0.0]),
    ] {
        for step in adjacent(edge / 28.0) {
            for sample in adjacent(edge) {
                for stop in adjacent(edge) {
                    let mut value = buck_with_duty_input(json!({
                        "type": "step", "parameters": {"before": before, "after": after, "stepTime_s": sample, "sampleClock": fixed(1.0/sample,0.0)},
                        "record": {"output": true}
                    }));
                    value["simulation"] = json!({"timeStep_s": step, "stopTime_s": stop});
                    let short = simulate(&document(&value), || false).unwrap();
                    value["simulation"]["stopTime_s"] = json!(edge + 1e-6);
                    let long = simulate(&document(&value), || false).unwrap();
                    let gate = channel(&short, "PWM_out");
                    let command = channel(&short, "COMMAND_out");
                    let pairs = |wave: &litzsim_core::waves::Waveform| {
                        wave.rows()
                            .filter(|row| (row[0] - edge).abs() <= 8.0 * f64::EPSILON * edge)
                            .map(|row| (row[0], row[gate], row[command]))
                            .collect::<Vec<_>>()
                    };
                    let short_rows = pairs(&short);
                    let long_rows = pairs(&long);
                    let expected = [(gate_levels[0], before), (gate_levels[1], after)];
                    assert_eq!(
                        short_rows.iter().map(|&(t, _, _)| t).collect::<Vec<_>>(),
                        [stop; 2]
                    );
                    for rows in [short_rows, long_rows] {
                        assert_eq!(
                            rows.into_iter().map(|(_, g, d)| (g, d)).collect::<Vec<_>>(),
                            expected
                        );
                    }
                    value["parts"]["COMMAND"]["record"]["output"] = json!(false);
                    value["simulation"]["stopTime_s"] = json!(stop);
                    let unrecorded = simulate(&document(&value), || false).unwrap();
                    let gate = channel(&unrecorded, "PWM_out");
                    let final_gate: Vec<_> = unrecorded
                        .rows()
                        .filter(|row| row[0] == stop)
                        .map(|row| row[gate])
                        .collect();
                    assert_eq!(
                        final_gate, gate_levels,
                        "unrecorded command, edge {edge}, stop {stop}"
                    );
                }
            }
        }
    }
}

fn switching_node_feedback() -> Value {
    let mut value: Value = serde_json::from_str(VOLTAGE_LOOP).unwrap();
    value["parts"]["VS"]["record"]["output"] = json!(true);
    value["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "VS.p");
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.p"));
    value
}

#[test]
fn switching_node_feedback_starts_identically_after_diode_rename() {
    use litzsim_core::circuit::{Operation, apply};

    let mut value = switching_node_feedback();
    let original = document(&value);
    let rename: Operation =
        serde_json::from_value(json!({"op": "rename", "id": "D1", "newId": "Z1"})).unwrap();
    let renamed = apply(&original, &original.revision(), &[rename])
        .unwrap()
        .document;
    let observed = |doc| {
        let wave = simulate(doc, || false).unwrap();
        let first = wave.rows().next().unwrap();
        let at_first_carrier = wave
            .rows()
            .find(|row| (row[0] - 100e-6).abs() < 1e-18)
            .unwrap();
        [
            first[channel(&wave, "VS_out")],
            first[channel(&wave, "PI_out")],
            at_first_carrier[channel(&wave, "VC_V")],
        ]
    };
    let same = |a: [f64; 3], b: [f64; 3]| {
        a.iter()
            .zip(b)
            .all(|(a, b)| (a - b).abs() <= 1e-12 * b.abs())
    };
    let before = observed(&original);
    let after = observed(&renamed);
    assert!(same(before, after), "{before:?} vs {after:?}");

    value["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0.2);
    let original = document(&value);
    let rename: Operation =
        serde_json::from_value(json!({"op": "rename", "id": "D1", "newId": "Z1"})).unwrap();
    let renamed = apply(&original, &original.revision(), &[rename])
        .unwrap()
        .document;
    assert!(same(observed(&original), observed(&renamed)));

    // Adding an identical return path preserves the gate and power-stage signals.
    value["parts"]["D2"] = json!({"type": "diode", "parameters": {}});
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("D2.a"));
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("D2.k"));
    // The second diode halves the Ron of the path that carries the initial
    // 0.2 A. The PI reads the sensor with the gain 0.09375 / 2.5 of its
    // first output. In the first period the inductor current stays below
    // 0.2 A + 5 V * 100 us / 1 mH, and the drop change acts on it for at
    // most 100 us through 1 mH and 100 uF. The duty change moves the
    // 5 V on-time by up to the duty limit times the period.
    let (period, inductance, capacitance) = (100e-6, 1e-3, 100e-6);
    let sensor = 2.0 * 0.2 * SWITCH_ON_OHMS / 2.0;
    let duty = 0.09375 / 2.5 * sensor;
    let drop = (0.2 + 5.0 * period / inductance) * SWITCH_ON_OHMS / 2.0;
    let output = 2.0 * drop * period * period / (2.0 * inductance * capacitance)
        + duty * period * 5.0 / inductance * period / capacitance;
    let parallel = document(&value);
    let parallel = observed(&parallel);
    let single = observed(&original);
    for (index, limit) in [sensor, duty, output].into_iter().enumerate() {
        assert!(
            (parallel[index] - single[index]).abs() <= limit,
            "{parallel:?} vs {single:?}"
        );
    }
}

#[test]
fn boost_startup_matches_the_first_five_cycle_averages() {
    const PERIOD: f64 = 100e-6;
    const DUTY: f64 = 0.4;
    const INPUT: f64 = 10.0;
    const L: f64 = 250e-6;
    const C: f64 = 470e-6;
    const R: f64 = 8.0;

    // Exact piecewise solution for an ideal boost while iL stays nonnegative.
    // Return the next state and the integrals of current and voltage.
    let on = |[i, v]: [f64; 2], dt: f64| {
        let next = [i + INPUT * dt / L, v * (-dt / (R * C)).exp()];
        (next, [(i + next[0]) * dt / 2.0, R * C * (v - next[1])])
    };
    let off = |[i, v]: [f64; 2], dt: f64| {
        // Homogeneous underdamped response around (INPUT/R, INPUT).
        let alpha = 1.0 / (2.0 * R * C);
        let omega = (1.0 / (L * C) - alpha * alpha).sqrt();
        let (sin, cos) = (omega * dt).sin_cos();
        let decay = (-alpha * dt).exp();
        let di = i - INPUT / R;
        let dv = v - INPUT;
        let next = [
            INPUT / R + decay * (di * cos + (alpha * di - dv / L) * sin / omega),
            INPUT + decay * (dv * cos + (di / C - alpha * dv) * sin / omega),
        ];
        // Integrate L di/dt = INPUT - v and C dv/dt = i - v/R.
        let volt_seconds = INPUT * dt - L * (next[0] - i);
        (next, [C * (next[1] - v) + volt_seconds / R, volt_seconds])
    };

    for first_cycle_off in [false, true] {
        let value = boost_startup(first_cycle_off);
        let doc = document(&value);
        let start = Instant::now();
        let wave = simulate(&doc, || false).unwrap();
        let elapsed = start.elapsed();
        let first = wave.rows().next().unwrap();
        for name in ["IL_A", "D1_A", "C1_V"] {
            assert_eq!(first[channel(&wave, name)], 0.0, "{name}");
        }
        assert_eq!(first[channel(&wave, "L1_V")], INPUT);
        let channels = ["IL_A".into(), "C1_V".into()];
        let mut state = [0.0, 0.0];
        for cycle in 0..5 {
            let on_time = if first_cycle_off && cycle == 0 {
                0.0
            } else {
                DUTY * PERIOD
            };
            let (at_edge, integral_on) = on(state, on_time);
            let (next, integral_off) = off(at_edge, PERIOD - on_time);
            // For these five cycles v < Vin, so diode current grows throughout each off interval.
            assert!(at_edge[1] < INPUT && next[1] < INPUT && next[0] >= at_edge[0]);
            state = next;
            let measured = wave
                .measure(
                    &channels,
                    f64::from(cycle) * PERIOD,
                    f64::from(cycle + 1) * PERIOD,
                )
                .unwrap();
            for (index, result) in measured.channels.iter().enumerate() {
                let expected = (integral_on[index] + integral_off[index]) / PERIOD;
                let error = (result.average.unwrap() - expected).abs();
                eprintln!(
                    "boost first_cycle_off={first_cycle_off} cycle={cycle} channel={index} error={error:.8e}"
                );
                assert!(error <= 0.010);
            }
        }
        eprintln!("boost first_cycle_off={first_cycle_off} solve={elapsed:?}");

        if first_cycle_off {
            let mut previous_delta = [f64::INFINITY; 2];
            for initial in [1e-3, 0.25e-3] {
                let mut perturbed = value.clone();
                perturbed["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(initial);
                let other = simulate(&document(&perturbed), || false).unwrap();
                let columns = channels.each_ref().map(|name| channel(&wave, name));
                let mut delta = [0.0_f64; 2];
                // Compare the rows recorded at the same times in both runs.
                let mut others = other.rows().peekable();
                for zero in wave.rows() {
                    while others.next_if(|row| row[0] < zero[0]).is_some() {}
                    let Some(nonzero) = others.next_if(|row| row[0] == zero[0]) else {
                        continue;
                    };
                    for (index, column) in columns.into_iter().enumerate() {
                        delta[index] = delta[index].max((zero[column] - nonzero[column]).abs());
                    }
                }
                assert!(delta[0] <= 1.1e-3 && delta[1] <= 1e-3, "{delta:?}");
                for (change, previous) in delta.into_iter().zip(previous_delta) {
                    assert!(change <= previous * 0.26, "{delta:?}");
                }
                eprintln!("boost iL(0)={initial} max differences={delta:?}");
                previous_delta = delta;
            }
        }
    }
}

fn boost_startup(first_cycle_off: bool) -> Value {
    let mut value = json!({
        "version": 19,
        "simulation": {"timeStep_s": 1e-7, "stopTime_s": 5e-4},
        "parts": {
            "V1": {"type":"dc","parameters":{"voltage_V":10}},
            "L1": {"type":"inductor","parameters":{"inductance_H":250e-6,"initialCurrent_A":0},"record":{"voltage":true}},
            "IL": {"type":"ammeter","parameters":{}},
            "Q1": {"type":"nmos","parameters":{}},
            "D1": {"type":"diode","parameters":{},"record":{"current":true}},
            "C1": {"type":"capacitor","parameters":{"capacitance_F":470e-6,"initialVoltage_V":0,"esr_ohm":0},"record":{"voltage":true}},
            "R1": {"type":"resistor","parameters":{"resistance_ohm":8}},
            "G": {"type":"ground","parameters":{}},
            "PWM": {"type":"pwm","parameters":{"frequency_Hz":10000,"duty":0.4},"record":{"output":true}}
        },
        "nets": {
            "input":["V1.p","L1.p"],
            "current":["L1.n","IL.p"],
            "sw":["IL.n","Q1.d","D1.a"],
            "output":["D1.k","C1.p","R1.p"],
            "ground":["G.ref","V1.n","Q1.s","C1.n","R1.n"],
            "gate":["PWM.out","Q1.g"]
        },
        "layout": {}
    });
    if first_cycle_off {
        value["parts"]["PWM"]["type"] = json!("dutyPwm");
        value["parts"]["PWM"]["parameters"] = json!({"frequency_Hz":10000});
        value["parts"]["CMD"] = json!({
            "type":"step","parameters":{"stepTime_s":50e-6,"before":0,"after":0.4}
        });
        value["nets"]["command"] = json!(["CMD.out", "PWM.duty"]);
    }
    value
}

#[test]
fn boost_voltage_feedback_starts_from_zero_current_and_voltage() {
    let mut value = boost_startup(true);
    value["parts"]["C1"]["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("esr_ohm");
    value["parts"]["CMD"]["parameters"] = json!({"stepTime_s":0,"before":0,"after":15});
    value["parts"]["VS"] = json!({"type":"voltageSensor","parameters":{"gain":1}});
    value["parts"]["ERR"] = json!({"type":"sum","parameters":{"inputs":"|+-","iconShape":"round"}});
    value["parts"]["PI"] = json!({
        "type":"pi","parameters":{"kp":0.025,"ki":125,"initialIntegral":0,"min":0,"max":0.65},
        "record":{"output":true}
    });
    value["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.p"));
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VS.n"));
    value["nets"]["command"] = json!(["CMD.out", "ERR.in1"]);
    value["nets"]["feedback"] = json!(["VS.out", "ERR.in2"]);
    value["nets"]["error"] = json!(["ERR.out", "PI.in"]);
    value["nets"]["duty"] = json!(["PI.out", "PWM.duty"]);

    let doc = document(&value);
    let start = Instant::now();
    let wave = simulate(&doc, || false).unwrap();
    eprintln!("boost feedback solve={:?}", start.elapsed());
    let first = wave.rows().next().unwrap();
    let current = channel(&wave, "IL_A");
    let voltage = channel(&wave, "C1_V");
    let gate = channel(&wave, "PWM_out");
    assert_eq!(first[current], 0.0);
    assert_eq!(first[voltage], 0.0);
    assert_eq!(first[gate], 1.0);
    assert_eq!(first[channel(&wave, "PI_out")], 0.375);
    assert!(
        wave.rows()
            .any(|row| row[gate] == 0.0 && row[voltage] > 0.0)
    );
}

#[test]
fn boost_startup_shares_parallel_return_current() {
    let mut value = boost_startup(true);
    value["parts"]["D2"] = value["parts"]["D1"].clone();
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("D2.a"));
    value["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("D2.k"));
    // The output stays below the 10 V input in these five cycles. The open
    // switch leaks that voltage over Roff from the inductor current.
    let leakage = 2.0 * 10.0 / SWITCH_OFF_OHMS;
    // An open diode turns on only above JUNCTION_MARGIN_V. The second diode
    // joins once the first one's drop reaches it.
    let sharing = 2.0 * JUNCTION_MARGIN_V / SWITCH_ON_OHMS;
    let wave = simulate(&document(&value), || false).unwrap();
    for row in wave.rows() {
        let [first, second, inductor, gate] =
            ["D1_A", "D2_A", "IL_A", "PWM_out"].map(|id| row[channel(&wave, id)]);
        assert!((first - second).abs() <= sharing, "{row:?}");
        if gate == 0.0 {
            assert!((first + second - inductor).abs() <= leakage, "{row:?}");
        }
    }
}

#[test]
fn series_current_sensors_preserve_parallel_diode_sharing() {
    let mut circuit = json!({
        "version":19, "simulation":{"timeStep_s":1e-7,"stopTime_s":5e-7},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":1},"record":{"current":true}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1}},
            "D1":{"type":"diode","parameters":{},"record":{"current":true}},
            "D2":{"type":"diode","parameters":{},"record":{"current":true}}
        },
        "nets":{"supply":["V.p","R.p"],"a":["R.n","D1.a","D2.a"],
                "ref":["G.ref","V.n","D1.k","D2.k"]}, "layout":{}
    });
    for count in 0..=2 {
        if count > 0 {
            let id = format!("S{count}");
            let pin = format!("D{count}.a");
            circuit["parts"][&id] = json!({"type":"currentSensor","parameters":{"gain":1},
                                            "record":{"output":true}});
            let a = circuit["nets"]["a"].as_array_mut().unwrap();
            *a.iter_mut().find(|end| end.as_str() == Some(&pin)).unwrap() =
                json!(format!("{id}.p"));
            circuit["nets"][format!("x{count}")] = json!([format!("{id}.n"), pin]);
        }
        // Two conducting diodes in parallel add Ron / 2 to the 1 Ohm path
        // from the 1 V source. Each diode carries half of the reduction.
        let total = 2.0 * 1.0 * (SWITCH_ON_OHMS / 2.0) / 1.0;
        let share = total / 2.0;
        let wave = simulate(&document(&circuit), || false).unwrap();
        for row in wave.rows() {
            assert!((row[channel(&wave, "V_A")] + 1.0).abs() <= total);
            for id in ["D1_A", "D2_A"] {
                assert!((row[channel(&wave, id)] - 0.5).abs() <= share);
            }
            for number in 1..=count {
                assert!((row[channel(&wave, &format!("S{number}_out"))] - 0.5).abs() <= share);
            }
        }
    }
}
#[test]
fn voltage_feedback_buck_reaches_reference_in_ten_milliseconds() {
    let wave = simulate(
        &Document::from_bytes(VOLTAGE_LOOP.as_bytes()).unwrap(),
        || false,
    )
    .unwrap();
    let initial = wave.rows().next().unwrap();
    assert_eq!(initial[channel(&wave, "VC_V")], 0.0);
    assert_eq!(initial[channel(&wave, "ERR_out")], 2.5);
    assert_eq!(initial[channel(&wave, "PI_out")], 0.09375);
    let stats = wave.measure(&["VC_V".into()], 8e-3, 10e-3).unwrap();
    let average = stats.channels[0].average.unwrap();
    assert!(
        (average - 2.5).abs() <= 0.025,
        "average output = {average} V"
    );
}

fn feedback_buck_load_step() -> Value {
    let mut circuit: Value = serde_json::from_str(VOLTAGE_LOOP).unwrap();
    circuit["simulation"]["stopTime_s"] = json!(1.1e-3);
    circuit["parts"]["C1"]["parameters"]["esr_ohm"] = json!(0);
    circuit["parts"]["R2"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 10}});
    circuit["parts"]["PWM"]["record"] = json!({"output": true});
    circuit["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("R2.p"));
    circuit["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("SW1.n"));
    circuit["nets"]["branch"] = json!(["R2.n", "SW1.p"]);
    circuit
}

fn feedback_buck_load_switch(circuit: &mut Value, at: f64) {
    circuit["parts"]["SW1"] = json!({
        "type": "timedSwitch", "parameters": {"initiallyClosed": 0, "switchTime_s": at},
        "record": {"voltage": true, "current": true}
    });
}

#[test]
fn feedback_buck_load_step_shares_the_carrier_sample() {
    let edge = 1e-3_f64;
    let mut circuit = feedback_buck_load_step();
    let at_edge = |row: &[f64]| (row[0] - edge).abs() <= 8.0 * f64::EPSILON * edge;
    // The output stays below the 5 V input. The open switch leaks it over
    // Roff. The closed switch adds Ron to the 10 Ohm load.
    let open_current = 2.0 * 5.0 / SWITCH_OFF_OHMS;
    let closed_current = 2.0 * 5.0 * SWITCH_ON_OHMS / (10.0 * 10.0);
    let mut exact_pair: Option<Vec<Vec<f64>>> = None;
    for at in [edge, edge.next_down(), edge.next_up()] {
        feedback_buck_load_switch(&mut circuit, at);
        let full = simulate(&document(&circuit), || false).unwrap();
        let pair: Vec<_> = full.rows().filter(|row| at_edge(row)).collect();
        let pair = [pair[0], pair[pair.len() - 1]];
        assert_eq!(pair[0][0], pair[1][0]);
        let (v, gate, load, err, duty) = (
            channel(&full, "VC_V"),
            channel(&full, "PWM_out"),
            channel(&full, "SW1_A"),
            channel(&full, "ERR_out"),
            channel(&full, "PI_out"),
        );
        assert_eq!([pair[0][gate], pair[1][gate]], [0.0, 1.0]);
        assert!((pair[1][v] - pair[0][v]).abs() < 1e-12);
        assert!(pair[0][load].abs() <= open_current);
        assert!(pair[1][load] > 0.0);
        assert!((pair[1][load] - pair[0][v] / 10.0).abs() <= closed_current);
        assert!((pair[1][err] - (2.5 - pair[0][v])).abs() < 1e-12);
        assert_ne!(pair[0][duty], pair[1][duty]);
        let owned: Vec<_> = pair.iter().map(|row| row.to_vec()).collect();
        assert_eq!(&owned, exact_pair.get_or_insert_with(|| owned.clone()));

        for (stride, records_edge) in [(None, true), (Some(4e-6), true), (Some(3.5e-6), false)] {
            let mut configured = circuit.clone();
            if let Some(stride) = stride {
                configured["simulation"]["outputStep_s"] = json!(stride);
            }
            let sparse = simulate(&document(&configured), || false).unwrap();
            let saved: Vec<_> = sparse.rows().filter(|row| at_edge(row)).collect();
            if records_edge {
                assert_eq!(saved[0], pair[0]);
                assert_eq!(saved[saved.len() - 1], pair[1]);
            } else {
                assert!(saved.is_empty());
            }
            let mut full_rows = full.rows();
            for row in sparse.rows() {
                assert!(
                    full_rows.any(|full| full == row),
                    "saved row differs: {row:?}"
                );
            }
        }
    }
}

#[test]
fn buck_records_only_the_installed_meters_by_default() {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    value["parts"]["PWM"]
        .as_object_mut()
        .unwrap()
        .remove("record");
    value["parts"]["AM1"] = json!({"type": "ammeter", "parameters": {}});
    let pins = value["nets"]["sw"].as_array_mut().unwrap();
    *pins.iter_mut().find(|pin| **pin == "L1.p").unwrap() = json!("AM1.p");
    value["nets"]["meter"] = json!(["AM1.n", "L1.p"]);
    let wave = simulate(&document(&value), || false).unwrap();
    let channels: Vec<_> = wave.channels().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(channels, ["time", "AM1_A", "VC_V"]);
}

#[test]
fn optional_signals_match_meters_in_terminal_direction_at_each_row() {
    let buck: Value = serde_json::from_str(BUCK).unwrap();
    let mut sine: Value = serde_json::from_str(RC).unwrap();
    sine["parts"]["V1"] = json!({"type": "sine", "parameters": {
        "amplitude_V": 5.0, "frequency_Hz": 50.0, "internalResistance_ohm": 0.5
    }});
    let cases = [
        (&buck, "V1", "p", "n", "input", "ground"),
        (&buck, "R1", "p", "n", "output", "ground"),
        (&buck, "C1", "p", "n", "output", "ground"),
        (&buck, "L1", "p", "n", "sw", "output"),
        (&buck, "D1", "a", "k", "ground", "sw"),
        (&buck, "Q1", "d", "s", "input", "sw"),
        (&sine, "V1", "p", "n", "input", "ground"),
    ];
    for (example, id, p, n, from, to) in cases {
        let mut value = example.clone();
        value["parts"][id]["record"] = json!({"voltage": true, "current": true});
        value["parts"]["AM1"] = json!({"type": "ammeter", "parameters": {}});
        value["parts"]["VM1"] = json!({"type": "voltmeter", "parameters": {}});
        let first = format!("{id}.{p}");
        let pins = value["nets"][from].as_array_mut().unwrap();
        *pins.iter_mut().find(|pin| **pin == first).unwrap() = json!("AM1.p");
        value["nets"][to]
            .as_array_mut()
            .unwrap()
            .push(json!("VM1.n"));
        value["nets"]["meter"] = json!(["AM1.n", first, "VM1.p"]);
        assert!(
            value["nets"][to]
                .as_array()
                .unwrap()
                .contains(&json!(format!("{id}.{n}")))
        );
        let wave = simulate(&document(&value), || false).unwrap();
        let [voltage, current, vm, am] = [
            format!("{id}_V"),
            format!("{id}_A"),
            "VM1_V".into(),
            "AM1_A".into(),
        ]
        .map(|name| channel(&wave, &name));
        let mut nonzero = [false; 2];
        for row in wave.rows() {
            assert_eq!(
                row[voltage].to_bits(),
                row[vm].to_bits(),
                "{id} at {}",
                row[0]
            );
            // A series meter adds MNA rows. Allow roundoff in the current
            // from the separate branch equation (or Ohm's law for a resistor).
            assert!(
                (row[current] - row[am]).abs() <= 1e-12,
                "{id} at {}: {} vs {}",
                row[0],
                row[current],
                row[am]
            );
            nonzero[0] |= row[voltage].abs() > 1e-12;
            nonzero[1] |= row[current].abs() > 1e-12;
        }
        assert_eq!(nonzero, [true, true], "both quantities exercised for {id}");
    }
}

#[test]
fn buck_probe_matches_a_two_pin_voltmeter_without_changing_existing_samples() {
    let original = simulate(&Document::from_bytes(BUCK.as_bytes()).unwrap(), || false).unwrap();
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/buck-probe.litzsim")).unwrap();
    value["parts"]["VM1"] = json!({"type": "voltmeter", "parameters": {}});
    value["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("VM1.p"));
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("VM1.n"));
    let measured = simulate(&document(&value), || false).unwrap();
    let columns: Vec<_> = original
        .channels()
        .iter()
        .map(|c| channel(&measured, &c.name))
        .collect();
    let probe = channel(&measured, "VP1_V");
    let meter = channel(&measured, "VM1_V");
    assert_eq!(measured.channels()[probe].unit, "V");
    assert_eq!(measured.rows().count(), original.rows().count());
    for (before, after) in original.rows().zip(measured.rows()) {
        assert_eq!(after[probe].to_bits(), after[meter].to_bits());
        assert!(
            columns
                .iter()
                .enumerate()
                .all(|(index, &column)| before[index].to_bits() == after[column].to_bits())
        );
    }
}

#[test]
fn rejects_a_loop_of_ideal_voltage_sources() {
    let value = json!({
        "version": 19,
        "layout": {},
        "simulation": {"timeStep_s": 1e-6, "stopTime_s": 1e-5},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "Vin": {"type": "dc", "parameters": {"voltage_V": 5}},
            "Vdrop": {"type": "dc", "parameters": {"voltage_V": 2}},
            "Vout": {"type": "dc", "parameters": {"voltage_V": 3}}
        },
        "nets": {
            "input": ["Vin.p", "Vdrop.p"],
            "output": ["Vdrop.n", "Vout.p"],
            "gnd": ["G.ref", "Vin.n", "Vout.n"]
        }
    });
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.code, "singularCircuit", "{error:?}");
    assert_eq!(
        error.message,
        "Ideal voltage constraint loop at 0 s: Vout, Vin, Vdrop"
    );
    assert_eq!(error.target_id.as_deref(), Some("Vout"));
    assert_eq!(
        error.hint,
        Some("Check the listed connections and add series resistance to break the ideal loop.")
    );
}

/// An NMOS with a body diode forward voltage is two devices of one part.
/// Two transformers in parallel on both sides leave their currents undefined.
#[test]
fn singular_circuit_messages_name_each_part_once() {
    let value = json!({
        "version": 36, "layout": {}, "simulation": {"timeStep_s": 1e-6, "stopTime_s": 1e-6},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "Q": {"type": "nmos", "parameters": {"bodyDiodeForwardVoltage_V": 0.7}},
            "ON": {"type": "constant", "parameters": {"value": 1}},
            "HALF": {"type": "constant", "parameters": {"value": 0.5}},
            "CMP": {"type": "comparator", "parameters": {}},
            "V": {"type": "dc", "parameters": {"voltage_V": 5}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "T1": {"type": "idealTransformer", "parameters": {"turnsRatio": 1}},
            "T2": {"type": "idealTransformer", "parameters": {"turnsRatio": 1}}
        },
        "nets": {
            "gnd": ["G.ref", "V.n", "Q.s", "T1.n1", "T1.n2", "T2.n1", "T2.n2"],
            "in": ["V.p", "R.p"], "primary": ["R.n", "T1.p1", "T2.p1"],
            "secondary": ["T1.p2", "T2.p2", "Q.d"],
            "plus": ["ON.out", "CMP.plus"], "minus": ["HALF.out", "CMP.minus"],
            "gate": ["CMP.out", "Q.g"]
        }
    });
    let error = simulate(&document(&value), || false).unwrap_err();
    assert_eq!(error.code, "singularCircuit", "{error:?}");
    assert_eq!(
        error.message,
        "Singular or inconsistent ideal transformer circuit at 0 s: \
         Q, R, V, T1 (p1/n1, p2/n2), T2 (p1/n1, p2/n2)"
    );
}

#[test]
fn rc_and_rlc_converge_to_the_step_response() {
    for (name, example) in [("RC", RC), ("RLC", RLC)] {
        let mut value: Value = serde_json::from_str(example).unwrap();
        let mut previous = f64::INFINITY;
        for h in [10e-6, 5e-6, 2.5e-6] {
            value["simulation"]["timeStep_s"] = json!(h);
            let circuit = document(&value);
            let start = Instant::now();
            let wave = simulate(&circuit, || false).unwrap();
            let elapsed = start.elapsed();
            let vc = channel(&wave, "VC_V");
            // At t=0 the ideal capacitor voltage is zero. The terminal
            // voltage includes the ESR drop from the RC divider; the RLC
            // inductor instead holds the initial series current at zero.
            let initial_terminal = if name == "RC" {
                5.0 * 1e-6 / (1000.0 + 1e-6)
            } else {
                0.0
            };
            assert!((wave.rows().next().unwrap()[vc] - initial_terminal).abs() <= 1e-14);
            assert_eq!(wave.rows().last().unwrap()[0], 5e-3);
            let wd = 750_000.0_f64.sqrt();
            let error = wave
                .rows()
                .map(|row| {
                    let t = row[0];
                    let reference = if name == "RC" {
                        5.0 * (1.0 - (-1000.0 * t).exp())
                    } else {
                        5.0 * (1.0
                            - (-500.0 * t).exp() * ((wd * t).cos() + 500.0 / wd * (wd * t).sin()))
                    };
                    (row[vc] - reference).abs()
                })
                .fold(0.0, f64::max);
            println!(
                "{name} h={h:e}s max_error={:.6}mV solve={elapsed:?}",
                error * 1000.0
            );
            // The error is largest at the start, where two BE half steps
            // miss h^2 |v''(0)| / 4 and |v''(0)| is 5e6 V/s^2 in both circuits.
            assert!(
                error <= 5e6 * h * h / 4.0 && error <= 0.26 * previous,
                "{error} after {previous}"
            );
            previous = error;
        }
    }
}

fn inrush(step: f64, initial: f64) -> Value {
    json!({
        "version": 19,
        "layout": {},
        "simulation": {"timeStep_s": step, "stopTime_s": 5e-6},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "V": {"type": "dc", "parameters": {"voltage_V": 5}},
            "C": {"type": "capacitor", "parameters": {"capacitance_F": 1e-6, "initialVoltage_V": initial}},
            "I": {"type": "ammeter", "parameters": {}}
        },
        "nets": {
            "ground": ["G.ref", "V.n", "C.n"],
            "supply": ["V.p", "I.p"],
            "input": ["I.n", "C.p"]
        }
    })
}

#[test]
fn inrush_current_converges_and_charges_the_capacitor() {
    let mut previous = None;
    for step in [10e-9, 5e-9, 2.5e-9] {
        let mut value = inrush(step, 0.0);
        value["parts"]["C"]["parameters"]["esr_ohm"] = json!(1.0);
        let start = Instant::now();
        let (wave, warnings) = simulate_with_warnings(&document(&value), |_| false).unwrap();
        let elapsed = start.elapsed();
        assert!(warnings.is_empty());
        let i = channel(&wave, "I_A");
        assert_eq!(wave.rows().next().unwrap()[i], 5.0);
        let (mut error, mut charge, mut time) = (0.0_f64, 0.0, 0.0);
        let mut last = 5.0;
        for row in wave.rows() {
            let reference = 5.0 * (-row[0] / 1e-6).exp();
            error = error.max((row[i] - reference).abs());
            charge += 0.5 * (row[i] + last) * (row[0] - time);
            last = row[i];
            time = row[0];
        }
        if let Some(coarser) = previous {
            assert!(
                (0.24..=0.26).contains(&(error / coarser)),
                "{error} after {coarser}"
            );
        }
        let full_charge = 5e-6;
        let reference_charge = full_charge * (1.0 - (-5.0_f64).exp());
        assert!((charge - reference_charge).abs() <= 2e-4 * full_charge);
        assert!((charge - full_charge).abs() <= 0.01 * full_charge);
        println!("inrush h={step:e}s max_error={error:e}A charge={charge:e}C elapsed={elapsed:?}");
        previous = Some(error);
    }
}

#[test]
fn aligned_ideal_dc_initializes_parallel_capacitors_at_zero_current() {
    let mut value = inrush(1e-6, 5.0);
    value["parts"]["C"]["parameters"]["esr_ohm"] = json!(0.0);
    // A second capacitor, directly connected with reversed terminal polarity.
    value["parts"]["C2"] = value["parts"]["C"].clone();
    value["parts"]["C2"]["parameters"]["initialVoltage_V"] = json!(-5.0);
    value["nets"]["supply"]
        .as_array_mut()
        .unwrap()
        .push(json!("C2.n"));
    value["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("C2.p"));
    let (wave, warnings) = simulate_with_warnings(&document(&value), |_| false).unwrap();
    assert!(warnings.is_empty());
    let i = channel(&wave, "I_A");
    assert!(wave.rows().all(|row| row[i] == 0.0));
}

#[test]
fn source_internal_resistance_applies_to_dc_and_sine() {
    let mut value = inrush(1e-6, 0.0);
    value["parts"]["C"]["parameters"]["esr_ohm"] = json!(0.0);
    value["parts"]["V"]["parameters"]["internalResistance_ohm"] = json!(2.0);
    let wave = simulate(&document(&value), || false).unwrap();
    let i = channel(&wave, "I_A");
    assert_eq!(wave.rows().next().unwrap()[i], 2.5);
    // The start takes two BE half steps of h/2 = 0.25 RC. Each divides the
    // charging current by 1.25.
    assert!((wave.rows().nth(1).unwrap()[i] - 2.5 / 1.25_f64.powi(2)).abs() < 1e-12);

    value["parts"]["V"] = json!({"type": "sine", "parameters": {
        "amplitude_V": 5, "frequency_Hz": 250_000, "internalResistance_ohm": 2
    }});
    let wave = simulate(&document(&value), || false).unwrap();
    assert_eq!(wave.rows().next().unwrap()[i], 0.0);
    // The same two half steps, at an eighth and a quarter of the period.
    let capacitor = [5.0 * std::f64::consts::FRAC_1_SQRT_2, 5.0]
        .iter()
        .fold(0.0, |v, source| (v + 0.25 * source) / 1.25);
    assert!((wave.rows().nth(1).unwrap()[i] - (5.0 - capacitor) / 2.0).abs() < 1e-12);
}

fn stiff_buck(initial: f64) -> Value {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    value["parts"]["C1"] = json!({"type": "dc", "parameters": {"voltage_V": 3}});
    value["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(initial);
    value["simulation"] = json!({"timeStep_s": 0.37e-6, "stopTime_s": 100e-6});
    value
}

fn record_buck_currents(value: &mut Value) {
    for id in ["L1", "D1"] {
        value["parts"][id]["record"] = json!({"current": true});
    }
}

#[test]
fn buck_load_step_and_pwm_falling_edge_share_one_pair_of_rows() {
    let edge = 50e-6;
    let mut circuit = stiff_buck(0.2);
    record_buck_currents(&mut circuit);
    let load_step: Value = serde_json::from_str(LOAD_STEP).unwrap();
    circuit["parts"]["R2"] = load_step["parts"]["R2"].clone();
    circuit["parts"]["SW1"] = load_step["parts"]["SW1"].clone();
    circuit["parts"]["SW1"]["parameters"]["switchTime_s"] = json!(edge);
    circuit["nets"]["branch"] = load_step["nets"]["branch"].clone();
    circuit["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("R2.p"));
    circuit["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("SW1.n"));
    circuit["simulation"]["stopTime_s"] = json!(edge);
    // The open switch or diode leaks at most the 5 V input over Roff.
    let leakage = 2.0 * 5.0 / SWITCH_OFF_OHMS;
    // The load switch sees the 3 V output through R2 = 1 kOhm.
    let open_load_current = 2.0 * 3.0 / SWITCH_OFF_OHMS;
    let open_load_voltage = open_load_current * 1000.0;
    let closed_load_voltage = 2.0 * (3.0 / 1000.0) * SWITCH_ON_OHMS;
    let closed_load_current = 2.0 * 3.0 * SWITCH_ON_OHMS / (1000.0 * 1000.0);
    let wave = simulate(&document(&circuit), || false).unwrap();
    let at_edge: Vec<_> = wave.rows().filter(|row| row[0] == edge).collect();
    let at_edge = [at_edge[0], at_edge[at_edge.len() - 1]];
    let (il, diode, sw_v, sw_i) = (
        channel(&wave, "L1_A"),
        channel(&wave, "D1_A"),
        channel(&wave, "SW1_V"),
        channel(&wave, "SW1_A"),
    );
    // With the output clamped at 3 V, the first high interval adds
    // (5 V - 3 V) * 50 us / 1 mH = 0.1 A to the initial 0.2 A.
    // The conducting switch removes up to (0.3 A + leakage) * Ron from the
    // 1 mH inductor voltage for 50 us.
    let current = 2.0 * (0.3 + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS * edge / 1e-3;
    for row in &at_edge {
        assert!((row[il] - 0.3).abs() <= current, "{row:?}");
    }
    assert!(at_edge[0][diode].abs() <= leakage);
    assert!((at_edge[1][diode] - 0.3).abs() <= current + leakage);
    for (row, voltage, current, voltage_limit, current_limit) in [
        (at_edge[0], 3.0, 0.0, open_load_voltage, open_load_current),
        (
            at_edge[1],
            0.0,
            0.003,
            closed_load_voltage,
            closed_load_current,
        ),
    ] {
        assert!((row[sw_v] - voltage).abs() <= voltage_limit, "{row:?}");
        assert!((row[sw_i] - current).abs() <= current_limit, "{row:?}");
    }
}

#[test]
fn buck_matches_ccm_and_dcm_through_two_pwm_periods() {
    const PERIOD: f64 = 100e-6;
    const FALLING: f64 = PERIOD / 2.0;
    const STEP: f64 = 0.37e-6;
    // The open switch or diode leaks at most the 5 V input over Roff.
    let leakage = 2.0 * 5.0 / SWITCH_OFF_OHMS;
    // The conducting switch or diode removes up to (0.3 A + leakage) * Ron
    // from the 1 mH inductor voltage over two periods. Its current falls
    // at 3000 A/s, and the extinction is located within STEP * 1e-3.
    let current_error = 2.0 * (0.3 + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS * 2.0 * PERIOD / 1e-3
        + leakage
        + 3000.0 * 2.0 * STEP * 1e-3;
    let extinction = 2.0 * STEP * 1e-3;
    for (initial, reference_peak) in [(0.2, 0.30), (0.0, 0.10)] {
        let mut value = stiff_buck(initial);
        record_buck_currents(&mut value);
        for cycles in [1, 2] {
            value["simulation"]["stopTime_s"] = json!(cycles as f64 * PERIOD);
            let circuit = document(&value);
            let start = Instant::now();
            let wave = simulate(&circuit, || false).unwrap();
            let elapsed = start.elapsed();
            let il = channel(&wave, "L1_A");
            let diode = channel(&wave, "D1_A");
            let mut peak = 0.0_f64;
            let mut zero = None;
            let mut maximum_error = 0.0_f64;
            let mut saw_falling_edge = false;
            let mut saw_rising_edge = false;
            let mut previous = f64::NAN;
            for row in wave.rows() {
                let t = row[0];
                // A second row at an edge time is its right limit: the switch
                // state of the next interval with the same inductor current.
                let right = t == previous;
                previous = t;
                let (phase, start) = if t <= PERIOD {
                    (t, initial)
                } else {
                    (t - PERIOD, (initial - 0.05).max(0.0))
                };
                let reference = if phase <= FALLING {
                    start + 2000.0 * phase
                } else {
                    (start + 0.1 - 3000.0 * (phase - FALLING)).max(0.0)
                };
                maximum_error = maximum_error.max((row[il] - reference).abs());
                assert!(row[diode] >= -leakage, "reverse diode current at {t}");
                let at = |edge: f64| (phase - edge).abs() <= 1e-12;
                if phase > 0.0 && phase <= FALLING && !(right && at(FALLING)) {
                    assert!(
                        row[diode].abs() <= leakage,
                        "diode current during PWM high at {t}"
                    );
                }
                if right && at(FALLING) {
                    assert!(
                        (row[diode] - row[il]).abs() <= leakage,
                        "diode takes the current at {t}"
                    );
                }
                if right && (at(0.0) || at(PERIOD)) {
                    assert!(
                        row[diode].abs() <= leakage,
                        "diode current after turn-on at {t}"
                    );
                }
                if t <= PERIOD {
                    peak = peak.max(row[il]);
                    // The open diode carries only leakage after extinction.
                    if t > FALLING && row[diode].abs() <= leakage && zero.is_none() {
                        zero = Some(t);
                    }
                }
                saw_falling_edge |= t == FALLING;
                saw_rising_edge |= t == PERIOD;
            }
            assert!(saw_falling_edge && saw_rising_edge, "PWM edges absent");
            assert!(maximum_error <= current_error, "buck error {maximum_error}");
            let peak_error =
                2.0 * (reference_peak + 5.0 / SWITCH_OFF_OHMS) * SWITCH_ON_OHMS * FALLING / 1e-3;
            assert!((peak - reference_peak).abs() <= peak_error, "peak {peak}");
            if initial == 0.0 {
                assert!((zero.unwrap() - (FALLING + 0.1 / 3000.0)).abs() <= extinction);
            }
            println!(
                "buck {initial}A cycles={cycles} max_error={maximum_error:e}A peak={peak:.8}A zero={zero:?}s solve={elapsed:?}"
            );
        }
    }
}

#[test]
fn output_stride_preserves_grid_samples_and_the_off_grid_stop() {
    let mut value = stiff_buck(0.2);
    let step = 0.37e-6;
    let end = 100e-6;
    let all = simulate(&document(&value), || false).unwrap();
    for every in [1, 10] {
        value["simulation"]["outputStep_s"] = json!(step * every as f64);
        let sparse = simulate(&document(&value), || false).unwrap();
        let mut original = all.rows();
        for (index, row) in sparse.rows().enumerate() {
            let expected = f64::min(step * (index * every) as f64, end);
            assert_eq!(row[0], expected);
            assert_eq!(row, original.find(|sample| sample[0] == expected).unwrap());
        }
        assert_eq!(sparse.rows().last().unwrap()[0], end);
    }
}

#[test]
fn nmos_body_diode_conducts_source_to_drain_while_gate_is_low() {
    let value = json!({
        "version": 19,
        "layout": {},
        "simulation": {"timeStep_s": 0.37e-6, "stopTime_s": 100e-6},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "Vin": {"type": "dc", "parameters": {"voltage_V": 5}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
            "Q1": {"type": "nmos", "parameters": {}, "record": {"current": true}},
            "CMP1": {"type": "comparator", "parameters": {}, "record": {"output": true}},
            "SET": {"type": "step", "parameters": {"before": 1, "after": 0, "stepTime_s": 50e-6}},
            "ZERO": {"type": "constant", "parameters": {"value": 0}}
        },
        "nets": {
            "gnd": ["G.ref", "Vin.n", "Q1.d"],
            "input": ["Vin.p", "R.p"],
            "source": ["R.n", "Q1.s"],
            "gate": ["CMP1.out", "Q1.g"],
            "plus": ["SET.out", "CMP1.plus"],
            "minus": ["ZERO.out", "CMP1.minus"]
        }
    });
    // The channel or body diode adds Ron to the 10 Ohm path from 5 V.
    let limit = 2.0 * 0.5 * SWITCH_ON_OHMS / 10.0;
    let wave = simulate(&document(&value), || false).unwrap();
    let current = channel(&wave, "Q1_A");
    let gate = channel(&wave, "CMP1_out");
    assert_eq!(wave.rows().next().unwrap()[gate], 1.0);
    assert_eq!(wave.rows().last().unwrap()[gate], 0.0);
    assert!(wave.rows().all(|row| (row[current] + 0.5).abs() <= limit));
}

/// One NMOS with a 10 mOhm channel and a 0.7 V body diode of the same
/// resistance, fed by `source` through 1 Ohm. Positive volts drive the drain.
fn body_diode_circuit(source: Value, gate: f64) -> Value {
    json!({
        "version": 36, "layout": {}, "simulation": {"timeStep_s": 1e-6, "stopTime_s": 1e-6},
        "parts": {
            "G": {"type": "ground", "parameters": {}},
            "V": source,
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "Q": {"type": "nmos",
                  "parameters": {"onResistance_ohm": 0.01, "bodyDiodeForwardVoltage_V": 0.7},
                  "record": {"voltage": true, "current": true}},
            "CMP": {"type": "comparator", "parameters": {}},
            "ON": {"type": "constant", "parameters": {"value": gate}},
            "HALF": {"type": "constant", "parameters": {"value": 0.5}}
        },
        "nets": {
            "gnd": ["G.ref", "V.n", "Q.s"], "in": ["V.p", "R.p"], "drain": ["R.n", "Q.d"],
            "gate": ["CMP.out", "Q.g"], "plus": ["ON.out", "CMP.plus"],
            "minus": ["HALF.out", "CMP.minus"]
        }
    })
}

#[test]
fn nmos_with_a_body_diode_forward_voltage_matches_the_static_circuit_equations() {
    const RON: f64 = 0.01;
    const VF: f64 = 0.7;
    let open = 1. / SWITCH_OFF_OHMS;
    for (gate, volts, channel_on, diode_on) in [
        (1., 10., true, false),
        // 0.1 V in the channel stays below the diode threshold.
        (1., -10., true, false),
        // 0.99 V in the channel alone would exceed it, so both conduct.
        (1., -100., true, true),
        (0., 10., false, false),
        (0., -0.5, false, false),
        (0., -10., false, true),
    ] {
        let source = json!({"type": "dc", "parameters": {"voltage_V": volts}});
        let wave = simulate(&document(&body_diode_circuit(source, gate)), || false).unwrap();
        let row = wave.rows().next_back().unwrap();
        // KCL at the drain: (Vs - v) / 1 = gc * v + gd * (v + Vf).
        let gc = if channel_on { 1. / RON } else { open };
        let (gd, vf) = if diode_on { (1. / RON, VF) } else { (open, 0.) };
        let v = (volts - gd * vf) / (1. + gc + gd);
        let i = volts - v;
        let [got_v, got_i] = ["Q_V", "Q_A"].map(|name| row[channel(&wave, name)]);
        assert!(
            (got_v - v).abs() <= 1e-9 * v.abs(),
            "{gate} {volts}: {got_v} {v}"
        );
        // An open branch leaves a small difference of two terminal voltages.
        let limit = (1e-9 * i.abs()).max(1e-14);
        assert!((got_i - i).abs() <= limit, "{gate} {volts}: {got_i} {i}");
    }
}

#[test]
fn an_off_channel_in_parallel_does_not_hide_the_body_diode_pulse() {
    let phase = |angle: i32| {
        json!({"type":"sine","parameters":{
        "amplitude_V":1,"frequency_Hz":1000,"phase_deg":angle,"internalResistance_ohm":0}})
    };
    let mut input = body_diode_circuit(phase(-120), 0.);
    input["parts"]["A"] = phase(0);
    input["parts"]["Q"]["parameters"]["bodyDiodeForwardVoltage_V"] = json!(1.732);
    input["nets"]["gnd"] = json!(["G.ref", "V.n", "A.n"]);
    input["nets"]["source"] = json!(["A.p", "Q.s"]);
    input["simulation"] = json!({"timeStep_s":19e-6,"stopTime_s":1e-3});
    let wave = simulate(&document(&input), || false).unwrap();
    let edges: Vec<_> = wave
        .rows()
        .zip(wave.rows().skip(1))
        .filter(|(l, r)| l[0] == r[0])
        .map(|(l, _)| l[0])
        .collect();
    // At turn-on the 1 ohm load sees both off-state leakages.
    let half_width = |v: f64| (v / 3_f64.sqrt()).acos() / (std::f64::consts::TAU * 1000.);
    let peak = 1e-3 / 6.;
    assert_eq!(edges.len(), 2);
    assert!((edges[0] - (peak - half_width(1.732 * (1. + 2. / SWITCH_OFF_OHMS)))).abs() <= 19e-9);
    assert!((edges[1] - (peak + half_width(1.732 * (1. + 1. / SWITCH_OFF_OHMS)))).abs() <= 19e-9);
}

/// A sine through 1 Ohm drives the closed channel across Vf / Ron = 70 A.
#[test]
fn reverse_current_is_shared_with_the_body_diode_only_above_its_threshold() {
    let source = json!({"type": "sine",
        "parameters": {"amplitude_V": 100, "frequency_Hz": 1000, "phase_deg": 180}});
    let mut value = body_diode_circuit(source, 1.);
    value["simulation"]["stopTime_s"] = json!(1e-3);
    let wave = simulate(&document(&value), || false).unwrap();
    let [v, i] = ["Q_V", "Q_A"].map(|name| channel(&wave, name));
    // The channel alone reaches 0.7 V at a source of 0.7 * 1.01 / 0.01 V.
    let threshold = 0.7 * (1. + 0.01) / 0.01;
    let on = (threshold / 100_f64).asin() / (std::f64::consts::TAU * 1000.);
    let off = 5e-4 - on;
    let (mut alone, mut shared) = (0, 0);
    for row in wave.rows() {
        // The first junction search ends within 1/1000 of the step.
        if (row[0] - on).abs() <= 1e-9 || (row[0] - off).abs() <= 1e-9 {
            continue;
        }
        let drop = if row[0] > on && row[0] < off {
            shared += 1;
            // Half the resistance, with half the threshold.
            0.5 * (0.01 * row[i] - 0.7)
        } else {
            alone += 1;
            0.01 * row[i]
        };
        // The open diode carries at most 1 V / 10 MOhm past the channel.
        assert!((row[v] - drop).abs() <= 1e-8, "{row:?} {drop}");
    }
    assert!(alone > 700 && shared > 200, "{alone} {shared}");
    // Both transitions split a step.
    let edges: Vec<_> = wave
        .rows()
        .map(|r| r[0])
        .filter(|t| (t * 1e6 - (t * 1e6).round()).abs() > 1e-4)
        .collect();
    for at in [on, off] {
        assert!(edges.iter().any(|t| (t - at).abs() <= 1e-9), "{edges:?}");
    }
}

/// Draw the body diode of each NMOS as a part. Two NMOS with their sources
/// joined block both ways, so together they are a channel without a diode.
fn draw_body_diodes(value: &mut Value, ids: [&str; 2]) {
    for id in ids {
        let ron = value["parts"][id]["parameters"]["onResistance_ohm"].clone();
        let vf = value["parts"][id]["parameters"]["bodyDiodeForwardVoltage_V"].clone();
        let half = json!({"onResistance_ohm": ron.as_f64().unwrap() / 2.});
        let (other, diode) = (format!("{id}s"), format!("{id}d"));
        value["parts"][id] = json!({"type": "nmos", "parameters": half});
        value["parts"][&other] = json!({"type": "nmos", "parameters": half});
        value["parts"][&diode] = json!({"type": "diode",
            "parameters": {"onResistance_ohm": ron, "forwardVoltage_V": vf}});
        let mut middle = Value::Null;
        for pins in value["nets"].as_object_mut().unwrap().values_mut() {
            let pins = pins.as_array_mut().unwrap();
            for index in 0..pins.len() {
                let pin = pins[index].as_str().unwrap().to_owned();
                if pin == format!("{id}.g") {
                    pins.push(json!(format!("{other}.g")));
                } else if pin == format!("{id}.s") {
                    // The second NMOS faces the first: its drain is the source terminal.
                    pins[index] = json!(format!("{other}.d"));
                    pins.push(json!(format!("{diode}.a")));
                    middle = json!([pin, format!("{other}.s")]);
                } else if pin == format!("{id}.d") {
                    pins.push(json!(format!("{diode}.k")));
                }
            }
        }
        value["nets"][format!("{id}_middle")] = middle;
    }
    value["layout"] = json!({});
}

#[test]
fn a_synchronous_buck_with_body_diode_drops_matches_diodes_drawn_as_parts() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../examples/synchronous-buck.litzsim")).unwrap();
    value["variables"]["Vsd"] = json!("0.5+0.2");
    for id in ["Q1", "Q2"] {
        value["parts"][id]["parameters"] =
            json!({"onResistance_ohm": 0.01, "bodyDiodeForwardVoltage_V": "Vsd"});
    }
    let inside = simulate(&document(&value), || false).unwrap();
    for id in ["Q1", "Q2"] {
        value["parts"][id]["parameters"]["bodyDiodeForwardVoltage_V"] = json!(0.7);
    }
    draw_body_diodes(&mut value, ["Q1", "Q2"]);
    let drawn = simulate(&document(&value), || false).unwrap();
    for name in ["L1_A", "VC_V"] {
        let [a, b] = [&inside, &drawn].map(|wave| {
            let column = channel(wave, name);
            let rows: Vec<_> = wave.rows().collect();
            let mut sums = [0.; 2];
            for pair in rows.windows(2) {
                let (h, x, y) = (pair[1][0] - pair[0][0], pair[0][column], pair[1][column]);
                sums[0] += h * (x + y) / 2.;
                sums[1] += h * (x * x + x * y + y * y) / 3.;
            }
            [sums[0] / 5e-5, (sums[1] / 5e-5).sqrt()]
        });
        for (a, b) in a.iter().zip(b) {
            assert!((a - b).abs() <= 1e-5 * b.abs(), "{name}: {a} {b}");
        }
    }
}

#[test]
fn stops_between_samples_and_rejects_an_unsupported_gate_driver_before_sampling() {
    let rc = Document::from_bytes(RC.as_bytes()).unwrap();
    let mut calls = 0;
    let canceled = simulate(&rc, || {
        calls += 1;
        calls == 3
    })
    .unwrap_err();
    assert_eq!(canceled.code, "simulationCanceled");
    assert_eq!(calls, 3);

    let mut buck = stiff_buck(0.0);
    buck["parts"]["PWM"] = json!({"type": "constant", "parameters": {"value": 0.5}});
    let error = simulate(&document(&buck), || {
        panic!("unsupported circuit entered sample loop")
    })
    .unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("Q1"));
    assert!(error.message.contains("PWM"));
}

/// The joined rows must preserve the gate's 1-to-0 step at the first falling edge.
#[test]
fn switching_edges_are_recorded_on_both_sides_and_measured_as_discontinuities() {
    let mut value: Value = serde_json::from_str(BUCK).unwrap();
    record_buck_currents(&mut value);
    value["parts"]["PWM"]["record"] = json!({"output": true});
    // The open switch leaks at most the 5 V input over Roff.
    let leakage = 2.0 * 5.0 / SWITCH_OFF_OHMS;
    let wave = simulate(&document(&value), || false).unwrap();
    let rows: Vec<_> = wave.rows().collect();
    let [vg, vc, il, diode] = ["PWM_out", "VC_V", "L1_A", "D1_A"].map(|name| channel(&wave, name));
    let channels: Vec<String> = ["PWM_out", "VC_V", "L1_A"].map(String::from).to_vec();

    // The first falling edge has a left (gate high) and a right (gate low) row.
    let left = (0..rows.len() - 1)
        .find(|&r| rows[r][0] == rows[r + 1][0])
        .unwrap();
    let (te, right) = (rows[left][0], left + 1);
    assert!((te - 50e-6).abs() < 1e-18);
    assert_eq!((rows[left][vg], rows[right][vg]), (1.0, 0.0));
    assert!((rows[right][diode] - rows[right][il]).abs() <= leakage);
    for column in [vc, il] {
        assert_eq!(rows[left][column], rows[right][column], "continuous signal");
    }

    // 50.02–50.08 µs lies after the edge: the gate is 0 V throughout.
    let after = wave.measure(&channels, 50.02e-6, 50.08e-6).unwrap();
    let gate = &after.channels[0];
    for stat in [gate.average, gate.rms, gate.minimum, gate.maximum] {
        assert!(stat.unwrap().abs() <= 1e-12, "{stat:?}");
    }
    assert_eq!(gate.from.row, right);

    // Across the edge the gate is high for the fraction (te−a)/(b−a).
    let (a, b) = (49.95e-6, 50.05e-6);
    let across = wave.measure(&channels, a, b).unwrap();
    let gate = &across.channels[0];
    let high = (te - a) / (b - a);
    assert!((gate.average.unwrap() - high).abs() <= 1e-9);
    assert!((gate.rms.unwrap() - high.sqrt()).abs() <= 1e-9);
    assert_eq!((gate.minimum, gate.maximum), (Some(0.0), Some(1.0)));
    // A cursor exactly on the edge reads the left limit.
    assert_eq!(
        wave.measure(&channels, te, te).unwrap().channels[0]
            .from
            .row,
        left
    );

    // Continuous signals: the same straight-line statistics as without the
    // right-limit row, computed here from the rows with that row removed.
    let joined: Vec<_> = (0..rows.len()).filter(|&r| r != right).collect();
    for (index, column) in [(1, vc), (2, il)] {
        let at = |t: f64| {
            let k = joined.iter().position(|&r| rows[r][0] > t).unwrap();
            let (p, q) = (rows[joined[k - 1]], rows[joined[k]]);
            p[column] + (q[column] - p[column]) * (t - p[0]) / (q[0] - p[0])
        };
        let mut knots = vec![(a, at(a))];
        knots.extend(
            joined
                .iter()
                .filter(|&&r| rows[r][0] > a && rows[r][0] < b)
                .map(|&r| (rows[r][0], rows[r][column])),
        );
        knots.push((b, at(b)));
        let (mut area, mut square) = (0.0, 0.0);
        for pair in knots.windows(2) {
            let (h, p, q) = (pair[1].0 - pair[0].0, pair[0].1, pair[1].1);
            area += h * (p + q) / 2.0;
            square += h * (p * p + p * q + q * q) / 3.0;
        }
        let stats = &across.channels[index];
        let scale = rows.iter().map(|row| row[column].abs()).fold(0.0, f64::max);
        assert!((stats.average.unwrap() - area / (b - a)).abs() <= 1e-12 * scale);
        assert!((stats.rms.unwrap() - (square / (b - a)).sqrt()).abs() <= 1e-12 * scale);
    }
}
