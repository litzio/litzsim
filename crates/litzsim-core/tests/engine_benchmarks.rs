use litzsim_core::solver::{
    IntegrationMethod,
    IntegrationMethod::{BackwardEuler, Trapezoidal},
    simulate_for_method,
};
mod commutation_circuits;
use commutation_circuits::{clamp_buck, diode_bridge, interleaved_buck, offset_rectifier};
use litzsim_core::{
    circuit::Document,
    solver::{Audit, LinearStatus, simulate, simulate_exact, simulate_with_warnings},
    waves::Waveform,
};
use serde_json::{Value, json};
use std::{f64::consts::TAU, time::Instant};

const RLC: &str = include_str!("../../../examples/rlc.litzsim");
const OBSERVED_BUCK: &str = include_str!("observed-buck-short-step.litzsim");
const STORAGE: f64 = 0.001;
const RESONANT_PERIOD: f64 = TAU * STORAGE;
const BUCK_PERIOD: f64 = 100e-6;
const BRIDGE_PERIOD: f64 = 1e-3;
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
// The finite solver brackets each advancing natural root to at most h/1000.
// Comparing two event times allows one bracket width for each.
const NATURAL_TIME_FRACTION: f64 = 2.0 * 1e-3;

#[test]
fn audit_work_counters_for_three_fixed_steps() {
    let circuit = json!({
        "version":16, "layout":{}, "simulation":{"timeStep_s":0.125,"stopTime_s":0.375,"integrationMethod":"backwardEuler"},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":1,"internalResistance_ohm":0}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1},"record":{"current":true}}
        },
        "nets":{"gnd":["G.ref","V.n","R.n"],"supply":["V.p","R.p"]}
    });
    let document = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
    let (_, _, _, audit) = simulate_exact(&document, true, |_| false).unwrap();
    // Startup builds an h=0 factor and delegates certification to the exact
    // mode search. The first positive step builds the fixed-h factor, and
    // the remaining two steps reuse it.
    assert_eq!(
        serde_json::to_value(audit.unwrap().work_counters).unwrap(),
        json!({
            "factorCacheHits": 2,
            "factorMissesFixedH": 1,
            "factorMissesTrialH": 1,
            "triangularSubstitutions": 4,
            "comparatorTrialSolves": 0,
            "naturalRootTrialSolves": 0,
            "exactDelegations": 1,
            "departureExactSolves": 0,
            "rootPencilAssemblies": 0,
            "rootDeterminants": 0,
            "rootRationalBisections": 0,
            "remainderExactSolves": 0,
            "modeCandidateVisits": 6,
            "schurBuilds": 0,
            "schurSolves": 0
        })
    );
}

#[test]
fn direct_parallel_rectifier_trials_keep_mna_substitutions() {
    // Parallel branches are reduced even when there are no interior nodes.
    // A sine-driven comparator forces positive trial steps through that mode.
    let circuit = json!({
        "version":16, "layout":{}, "simulation":{"timeStep_s":1e-5,"stopTime_s":0.004},
        "parts":{
            "V1":{"type":"sine","parameters":{"amplitude_V":5,"frequency_Hz":500}},
            "R1":{"type":"resistor","parameters":{"resistance_ohm":1000}},
            "C1":{"type":"resistor","parameters":{"resistance_ohm":2000}},
            "GND":{"type":"ground","parameters":{}},
            "VC":{"type":"voltmeter","parameters":{}},
            "SEN":{"type":"voltageSensor","parameters":{"gain":1}},
            "REF":{"type":"constant","parameters":{"value":2}},
            "CMP":{"type":"comparator","parameters":{},"record":{"output":true}},
            "Q":{"type":"nmos","parameters":{}},
            "LOAD":{"type":"resistor","parameters":{"resistance_ohm":100}},
            "D1":{"type":"diode","parameters":{}},
            "D2":{"type":"diode","parameters":{}}
        },
        "nets":{
            "input":["V1.p","R1.p","LOAD.p"],
            "output":["R1.n","C1.p","VC.p","SEN.p","D1.k","D2.k"],
            "ground":["GND.ref","V1.n","C1.n","VC.n","SEN.n","Q.s","D1.a","D2.a"],
            "ref":["REF.out","CMP.minus"],"sense":["SEN.out","CMP.plus"],
            "switchload":["LOAD.n","Q.d"],"gate":["CMP.out","Q.g"]
        }
    });
    for (method, substitutions) in [(BackwardEuler, 2120), (Trapezoidal, 2100)] {
        let (_, audit) = measure(method, "parallel rectifier / comparator", &circuit);
        let work = audit.work_counters;
        assert_eq!(work.comparator_trial_solves, 1714, "{method:?}");
        assert_eq!(work.natural_root_trial_solves, 2, "{method:?}");
        assert_eq!(work.triangular_substitutions, substitutions, "{method:?}");
    }
}

#[test]
fn audit_counts_exact_certification_of_a_tied_positive_step() {
    let document = Document::from_bytes(
        br#"{
        "version":16,"layout":{},"simulation":{"timeStep_s":0.000001,"stopTime_s":0.000001,"integrationMethod":"backwardEuler"},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":0,"internalResistance_ohm":0}},
            "D":{"type":"diode","parameters":{},"record":{"current":true}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":100}}
        },
        "nets":{"gnd":["G.ref","V.n","R.n"],"supply":["V.p","D.a"],"load":["D.k","R.p"]}
    }"#,
    )
    .unwrap();
    let (_, _, _, audit) = simulate_exact(&document, true, |_| false).unwrap();
    let audit = audit.unwrap();
    assert_eq!(
        audit
            .mode_search
            .positive_step
            .outcomes
            .get(&litzsim_core::solver::SearchOutcome::UniqueStep),
        Some(&1)
    );
    // One startup search and one inline certification of the positive step.
    assert_eq!(audit.work_counters.exact_delegations, 2);
}

#[test]
fn trapezoidal_startup_certifies_the_instant_current() {
    let input: Value = serde_json::from_str(include_str!("instant-kcl.litzsim")).unwrap();
    let wave = default_wave(Trapezoidal, &input);
    let initial = wave.rows().next().unwrap();
    assert_eq!(initial[0], 0.0);
    let current = channel(&wave, "C_A");
    // The 10 uV cell sits on a 24 V source; binary64 cancellation alone
    // leaves 3.8e-11 relative error. Bound it by one tenth of the product
    // accuracy target of the channel peak.
    close(initial[current], 0.1, 1e-3 * peak(&wave, current));
    close(initial[channel(&wave, "R_A")], initial[current], 1e-12);
}

#[test]
fn trapezoidal_startup_audits_the_instant_current() {
    let document = Document::from_bytes(include_bytes!("instant-kcl.litzsim")).unwrap();
    let (wave, _, _, audit) = simulate_for_method(&document, Trapezoidal, true, |_| false).unwrap();
    let audit = audit.unwrap();
    let maximum = audit.linear_residual.maximum.unwrap();
    assert!(maximum.eta <= 1e-12, "{maximum:?}");
    assert_eq!(audit.linear_residual.unmeasured_rows, 0);
    let initial = wave.rows().next().unwrap();
    assert_eq!(initial[0], 0.0);
    close(initial[channel(&wave, "C_A")], 0.1, 1e-12);
    close(
        initial[channel(&wave, "R_A")],
        initial[channel(&wave, "C_A")],
        1e-12,
    );
    assert_eq!(audit.commutation.work.event_limit.exact_solves, 1);
    let (without_audit, _, _, _) =
        simulate_for_method(&document, Trapezoidal, false, |_| false).unwrap();
    assert_eq!(initial, without_audit.rows().next().unwrap());
}

#[test]
fn short_observation_step_keeps_the_source_voltage() {
    let document = Document::from_bytes(OBSERVED_BUCK.as_bytes()).unwrap();
    let wave = simulate(&document, || false).unwrap();
    let voltage = channel(&wave, "V1_V");
    let observation = wave
        .rows()
        .find(|row| (row[0] - 20.000_000_15e-6).abs() < 1e-18)
        .expect("off-grid sampler observation");
    close(observation[voltage], 12.0, 1e-12);
}

#[test]
fn short_observation_step_audits_the_linear_residual() {
    let document = Document::from_bytes(OBSERVED_BUCK.as_bytes()).unwrap();
    let (_, _, _, audit) = simulate_exact(&document, true, |_| false).unwrap();
    let residual = audit.unwrap().linear_residual;
    assert_eq!(residual.unmeasured_rows, 0);
    assert!(residual.maximum.unwrap().eta <= 1e-12);
}

#[test]
fn linear_audit_includes_only_recorded_observation_solves() {
    let mut fixture: Value = serde_json::from_str(OBSERVED_BUCK).unwrap();
    let full = Document::from_bytes(OBSERVED_BUCK.as_bytes()).unwrap();
    fixture["simulation"]["outputStep_s"] = fixture["simulation"]["timeStep_s"].clone();
    let grid = Document::from_bytes(&serde_json::to_vec(&fixture).unwrap()).unwrap();
    let (_, _, _, full) = simulate_exact(&full, true, |_| false).unwrap();
    let (_, _, _, grid) = simulate_exact(&grid, true, |_| false).unwrap();
    let full = full.unwrap().linear_residual;
    let grid = grid.unwrap().linear_residual;
    assert_eq!(full.unmeasured_rows, 0);
    assert_eq!(grid.unmeasured_rows, 0);
    // Three off-grid sampler observations each contribute eight equations.
    assert_eq!(full.evaluated_rows, grid.evaluated_rows + 3 * 8);

    // A recording-only comparator can add a crossing at an already
    // accepted grid endpoint. Its maximum must survive that late discovery.
    let mut monitored: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    let controller: Value = serde_json::from_str(include_str!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    for part in ["CMD", "CAR1", "CMP1"] {
        monitored["parts"][part] = controller["parts"][part].clone();
    }
    monitored["parts"]["CMD"]["parameters"]["value"] = json!(0.2);
    monitored["parts"]["CAR1"]["parameters"]["frequency_Hz"] = json!(20_000);
    monitored["parts"]["CMP1"]["record"]["output"] = json!(true);
    monitored["nets"]["compare-command"] = json!(["CMD.out", "CMP1.plus"]);
    monitored["nets"]["compare-carrier"] = json!(["CAR1.out", "CMP1.minus"]);
    let monitored = Document::from_bytes(&serde_json::to_vec(&monitored).unwrap()).unwrap();
    for method in [BackwardEuler, Trapezoidal] {
        let (_, _, _, audit) = simulate_for_method(&monitored, method, true, |_| false).unwrap();
        let comparator = audit.unwrap().event_step_residual.unwrap().comparator;
        assert_eq!(comparator.rows.evaluated_rows, 160);
        assert_eq!(comparator.rows.unmeasured_rows, 0);
        assert_eq!(comparator.violations, 0);
        assert!(
            comparator
                .rows
                .maximum
                .expect("measured comparator rows")
                .eta
                <= 1e-12,
            "{method:?}"
        );
    }
}

fn probed_inductive_bridge(source: &str) -> Value {
    let mut probed: Value = serde_json::from_str(source).unwrap();
    probed["parts"]["Probe"] = json!({
        "type": "currentSensor", "parameters": {"gain": 1}, "record": {"output": true}
    });
    let ac = probed["nets"]["acPlus"].as_array_mut().unwrap();
    ac.retain(|pin| pin != "D1.a");
    ac.push(json!("Probe.n"));
    probed["nets"]["probe"] = json!(["Probe.p", "D1.a"]);
    probed
}

#[test]
fn inductive_bridge_reports_the_same_minimum_current_in_sensors_and_waves() {
    let source = include_str!("../../../tests/fixtures/bridge-rl.litzsim");
    let original: Value = serde_json::from_str(source).unwrap();
    let probed = probed_inductive_bridge(source);
    for (method, input) in [(BackwardEuler, &probed), (Trapezoidal, &original)] {
        let wave = default_wave(method, input);
        let plain = default_wave(method, &original);
        assert_eq!(wave.rows().last().unwrap()[0], 0.02);
        let current = channel(&wave, "L_A");
        let diodes = ["D1_A", "D2_A", "D3_A", "D4_A"].map(|name| channel(&wave, name));
        let middle = wave.rows().filter(|row| row[0] == 0.01).last().unwrap();
        assert!(middle[current] > 0.0);
        if method == BackwardEuler {
            close(
                middle[channel(&wave, "Probe_out")],
                -middle[diodes[0]],
                1e-12,
            );
        }
        let diode_peak = diodes
            .into_iter()
            .map(|column| peak(&wave, column))
            .fold(0.0, f64::max);
        for row in wave.rows() {
            let [d1, d2, d3, d4] = diodes.map(|column| row[column]);
            close(d1 + d2, row[current], 1e-12);
            close(d3 + d4, row[current], 1e-12);
            if [d1, d2, d3, d4].iter().all(|&i| i > 0.0) {
                let line = 200.0 * (TAU * 50.0 * row[0]).sin();
                // With all four junctions on, the AC terminals see two
                // 2 Ron paths in parallel behind the 0.5 ohm source. The line
                // current falls short of 200 A sin by line Ron / (0.5 + Ron),
                // and each diode carries half of that shortfall.
                let limit =
                    1e-12 + 2.0 * (line * SWITCH_ON_OHMS / (0.5 + SWITCH_ON_OHMS) / 2.0).abs();
                close(d1, (row[current] + line) / 2.0, limit);
                close(d2, (row[current] - line) / 2.0, limit);
                // At the turn-on instants the junction that just closed
                // differs from its partner by microamperes.
                close(d4, d1, 1e-3 * diode_peak);
                close(d3, d2, 1e-3 * diode_peak);
            }
        }
        let plain_mid = plain.rows().filter(|row| row[0] == 0.01).last().unwrap();
        close(middle[current], plain_mid[channel(&plain, "L_A")], 1e-12);
        // At the line zero the four junctions share the inductor current.
        for column in diodes {
            close(middle[column], middle[current] / 2.0, 1e-12);
        }
    }
}

#[test]
fn inductive_bridge_audits_sensor_and_branch_sharing() {
    let source = include_str!("../../../tests/fixtures/bridge-rl.litzsim");
    let mut probed: Value = serde_json::from_str(source).unwrap();
    probed["parts"]["Probe"] = json!({
        "type": "currentSensor", "parameters": {"gain": 1}, "record": {"output": true}
    });
    let ac = probed["nets"]["acPlus"].as_array_mut().unwrap();
    ac.retain(|pin| pin != "D1.a");
    ac.push(json!("Probe.n"));
    probed["nets"]["probe"] = json!(["Probe.p", "D1.a"]);
    let original = Document::from_bytes(source.as_bytes()).unwrap();
    let probed = Document::from_bytes(&serde_json::to_vec(&probed).unwrap()).unwrap();

    for audit in [false, true] {
        let error = simulate_for_method(&probed, Trapezoidal, audit, |_| false).unwrap_err();
        assert_eq!(error.code, "insufficientPrecision");
        assert!(error.message.contains("D1"), "{error}");
    }
    for (method, doc) in [(BackwardEuler, &probed), (Trapezoidal, &original)] {
        let (wave, _, _, audit) = simulate_for_method(doc, method, true, |_| false).unwrap();
        let audit = audit.unwrap();
        assert_eq!(audit.linear_residual.unmeasured_rows, 0);
        assert!(audit.linear_residual.maximum.as_ref().unwrap().eta <= 1e-12);
        assert_sign_checked(method, "RL bridge with series probe", doc, &wave, &audit);
        let (plain, _, _, _) = simulate_for_method(&original, method, false, |_| false).unwrap();
        assert_eq!(wave.rows().last().unwrap()[0], 0.02);
        let current = channel(&wave, "L_A");
        let diodes = ["D1_A", "D2_A", "D3_A", "D4_A"].map(|name| channel(&wave, name));
        let middle = wave.rows().filter(|row| row[0] == 0.01).last().unwrap();
        assert!(middle[current] > 0.0);
        if method == BackwardEuler {
            close(
                middle[channel(&wave, "Probe_out")],
                -middle[diodes[0]],
                1e-12,
            );
        }
        for row in wave.rows() {
            let [d1, d2, d3, d4] = diodes.map(|column| row[column]);
            close(d1 + d2, row[current], 1e-12);
            close(d3 + d4, row[current], 1e-12);
            if [d1, d2, d3, d4].iter().all(|&i| i > 0.0) {
                let line = 200.0 * (TAU * 50.0 * row[0]).sin();
                close(d1, (row[current] + line) / 2.0, 1e-12);
                close(d4, d1, 1e-12);
                close(d2, (row[current] - line) / 2.0, 1e-12);
                close(d3, d2, 1e-12);
            }
        }
        let plain_mid = plain.rows().filter(|row| row[0] == 0.01).last().unwrap();
        close(middle[current], plain_mid[channel(&plain, "L_A")], 1e-12);
        let share = audit
            .rectifier_sharing
            .iter()
            .find(|share| share.end_s == 0.01)
            .unwrap();
        assert!(share.start_s <= share.end_s);
        assert_eq!(share.branches.len(), 4);
        for (index, branch) in share.branches.iter().enumerate() {
            assert_eq!(branch.part_id, format!("D{}", index + 1));
            close(branch.lower_a.unwrap(), 0.0, 1e-12);
            close(branch.upper_a.unwrap(), middle[current], 1e-12);
            close(branch.representative_a, middle[current] / 2.0, 1e-12);
            close(middle[diodes[index]], branch.representative_a, 1e-12);
        }
    }
}

#[test]
fn trapezoidal_restart_audits_inductive_bridge_sharing_at_startup() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/bridge-rl.litzsim")).unwrap();
    input["simulation"]["stopTime_s"] = json!(1e-5);
    input["parts"]["L"]["parameters"]["initialCurrent_A"] = json!(1.0);
    let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (_, _, _, audit) = simulate_for_method(&document, Trapezoidal, true, |_| false).unwrap();
    let audit = audit.unwrap();
    let startup: Vec<_> = audit
        .rectifier_sharing
        .iter()
        .filter(|share| share.start_s == 0.0 && share.end_s == 0.0)
        .collect();
    // Both the initial solve and the separate slope restart accept the face.
    assert_eq!(startup.len(), 2);
    for share in startup {
        assert_eq!(share.branches.len(), 4);
        for branch in &share.branches {
            assert_eq!(branch.lower_a, Some(0.0));
            assert_eq!(branch.upper_a, Some(1.0));
            assert_eq!(branch.representative_a, 0.5);
        }
    }
}

fn channel(wave: &Waveform, name: &str) -> usize {
    wave.channels().iter().position(|c| c.name == name).unwrap()
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.16e} vs {expected:.16e} (tolerance {tolerance:e})"
    );
}

fn peak(wave: &Waveform, column: usize) -> f64 {
    wave.rows().map(|row| row[column].abs()).fold(0.0, f64::max)
}

fn assert_same_samples(left: &Waveform, right: &Waveform) {
    assert_eq!(left.channels(), right.channels());
    assert_eq!(left.rows().len(), right.rows().len());
    for (left, right) in left.rows().zip(right.rows()) {
        assert!(
            left.iter()
                .zip(right)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
}

// Every accepted positive endpoint keeps its recorded rectifier margins
// admissible up to binary64 rounding, and a margin inside the tie band was
// confirmed by the exact rows. Observing must not change the samples.
fn assert_sign_checked(
    method: IntegrationMethod,
    label: &str,
    doc: &Document,
    wave: &Waveform,
    audit: &Audit,
) {
    let c = &audit.commutation;
    assert_eq!(c.unverified_endpoints, 0, "{label}");
    for least in [&c.conducting_current, &c.blocking_voltage] {
        assert!(
            least.minimum.as_ref().is_none_or(|m| m.value >= -1e-12),
            "{label}: {least:?}"
        );
    }
    let (plain, _, _, none) = simulate_for_method(doc, method, false, |_| false).unwrap();
    assert!(none.is_none());
    assert_same_samples(wave, &plain);
}

// [internal splits, natural events, changed branches, grid changes,
//  unresolved intervals, same-mode restarts, endpoint-sign events]
fn counts(audit: &Audit) -> [u64; 7] {
    let c = &audit.commutation;
    [
        c.internal_splits,
        c.natural_events,
        c.changed_branches,
        c.grid_changes,
        c.unresolved_intervals.len() as u64,
        c.same_mode_restarts,
        c.endpoint_sign_events,
    ]
}

fn measure(method: IntegrationMethod, label: &str, value: &Value) -> (Waveform, Audit) {
    let doc = Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap();
    let start = Instant::now();
    let (wave, warnings, _, audit) = simulate_for_method(&doc, method, true, |_| false).unwrap();
    let elapsed = start.elapsed();
    assert!(warnings.is_empty(), "{label}: {warnings:?}");
    let audit = audit.unwrap();
    assert_sign_checked(method, label, &doc, &wave, &audit);
    let fields = json!(&audit.energy);
    for field in ["beEndpointResidual", "beNumericalDissipation"] {
        assert_eq!(fields.get(field).is_some(), method == BackwardEuler);
    }
    let energy = &audit.energy;
    println!(
        "{label}: rows={} time={elapsed:?} eta={:?} D={:?} r={:e} BE_residual={:?}",
        wave.rows().len(),
        audit.linear_residual.maximum.as_ref().map(|row| row.eta),
        energy
            .be_numerical_dissipation
            .as_ref()
            .and_then(|q| q.value),
        energy.continuous_residual.value.unwrap(),
        energy.be_endpoint_residual.as_ref().and_then(|q| q.value),
    );
    (wave, audit)
}

fn default_wave(method: IntegrationMethod, input: &Value) -> Waveform {
    let mut input = input.clone();
    input["simulation"]["integrationMethod"] = json!(match method {
        BackwardEuler => "backwardEuler",
        Trapezoidal => "trapezoidal",
    });
    let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (wave, warnings) = simulate_with_warnings(&document, |_| false).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    wave
}

fn resonator(n: u32, resistance: f64) -> Value {
    let mut circuit: Value = serde_json::from_str(RLC).unwrap();
    circuit["simulation"] = json!({
        "timeStep_s": RESONANT_PERIOD / f64::from(n),
        "stopTime_s": 4.0 * RESONANT_PERIOD
    });
    circuit["parts"]["V1"]["parameters"] = json!({"voltage_V": 0, "internalResistance_ohm": 0});
    circuit["parts"]["C1"]["parameters"] =
        json!({"capacitance_F": STORAGE, "initialVoltage_V": 1, "esr_ohm": 0});
    circuit["parts"]["L1"]["record"]["current"] = json!(true);
    if resistance == 0.0 {
        circuit["parts"].as_object_mut().unwrap().remove("R1");
        circuit["layout"].as_object_mut().unwrap().remove("R1");
        circuit["nets"].as_object_mut().unwrap().remove("mid");
        circuit["nets"]["input"] = json!(["V1.p", "L1.p"]);
    } else {
        circuit["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(resistance);
    }
    circuit
}

#[test]
fn equal_width_rlc_steps_share_one_factorization() {
    let mut circuit = resonator(100, 1.0);
    let h = 2f64.powi(-16);
    circuit["simulation"] = json!({"timeStep_s": h, "stopTime_s": 8.0 * h});
    for method in [BackwardEuler, Trapezoidal] {
        let (_, audit) = measure(method, "fixed RLC", &circuit);
        let steps = audit.mode_search.positive_step;
        assert_eq!(steps.solves, 8);
        assert_eq!(steps.f64_eliminations, 1);
        assert_eq!(audit.linear_residual.unmeasured_rows, 0);
    }
}

// Closed-form exp(At) for the underdamped series RLC with A = [[0, 1/C],
// [-1/L, -R/L]]. Apply exp(-alpha*t) * [I*cos(w*t) + (A+alpha*I)*sin(w*t)/w].
fn resonant_state(resistance: f64, time: f64) -> [f64; 2] {
    let alpha = resistance / (2.0 * STORAGE);
    let omega = (1.0 / STORAGE.powi(2) - alpha.powi(2)).sqrt();
    let (sin, cos) = (omega * time).sin_cos();
    let decay = (-alpha * time).exp();
    [
        decay * (cos + alpha * sin / omega),
        -decay * sin / (STORAGE * omega),
    ]
}

#[test]
fn be_audit_matches_the_independent_series_lc_and_rlc_energy() {
    const E0: f64 = 0.0005;
    const EXPECTED_D: f64 = 0.000396602549456214;
    for (n, resistance) in [(20, 0.0), (100, 0.0), (1000, 0.0), (100, 0.01)] {
        let mut circuit = resonator(n, resistance);
        circuit["simulation"]["integrationMethod"] = json!("backwardEuler");
        let (wave, audit) = measure(
            BackwardEuler,
            &format!("resonator R={resistance} N={n}"),
            &circuit,
        );
        let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
        let (unmeasured, warnings, _, audit_off) = simulate_exact(&doc, false, |_| false).unwrap();
        assert!(warnings.is_empty() && audit_off.is_none());
        assert_same_samples(&wave, &unmeasured);
        assert_eq!(wave.rows().len(), (4 * n + 1) as usize);
        assert!(matches!(
            audit.linear_residual.status,
            LinearStatus::Measured
        ));
        assert!(audit.linear_residual.maximum.unwrap().eta <= 1e-12);
        let energy = audit.energy;
        assert!(energy.be_endpoint_residual.unwrap().value.unwrap().abs() / E0 <= 1e-10);
        if n == 100 && resistance == 0.0 {
            close(
                energy.be_numerical_dissipation.unwrap().value.unwrap(),
                EXPECTED_D,
                1e-14,
            );
            close(
                energy.continuous_residual.value.unwrap(),
                -EXPECTED_D,
                1e-14,
            );
        }
    }
}

#[test]
fn backward_euler_resonator_matches_independent_amplitude() {
    for (n, resistance) in [(20, 0.0), (100, 0.0), (1000, 0.0), (100, 0.01)] {
        let wave = default_wave(BackwardEuler, &resonator(n, resistance));
        let last = wave.rows().next_back().unwrap();
        let amplitude = last[channel(&wave, "VC_V")].hypot(last[channel(&wave, "L1_A")]);
        // Independently apply (I - hA)^(-1) to the two physical states.
        let k = RESONANT_PERIOD / f64::from(n) / STORAGE;
        let diagonal = 1.0 + k * resistance;
        let det = diagonal + k * k;
        let (mut v, mut i) = (1.0_f64, 0.0);
        for _ in 0..4 * n {
            (v, i) = ((diagonal * v + k * i) / det, (i - k * v) / det);
        }
        let [exact_v, exact_i] = resonant_state(resistance, last[0]);
        println!(
            "amplitude: measured={amplitude:.12} BE={:.12} continuous={:.12}",
            v.hypot(i),
            exact_v.hypot(exact_i)
        );
        close(amplitude, v.hypot(i), 1e-10);
    }
}

#[test]
fn trapezoidal_resonator_tracks_continuous_amplitude_and_phase() {
    let mut results = Vec::new();
    for resistance in [0.0, 0.01] {
        let wave = default_wave(Trapezoidal, &resonator(100, resistance));
        let v = channel(&wave, "VC_V");
        let i = channel(&wave, "L1_A");
        let (mut amplitude, mut phase, mut energy) = (0.0_f64, 0.0_f64, 0.0_f64);
        let (mut previous, mut accumulated) = (0.0_f64, 0.0_f64);
        assert_eq!(wave.rows().last().unwrap()[0], 4.0 * RESONANT_PERIOD);
        for row in wave.rows() {
            let [vr, ir] = resonant_state(resistance, row[0]);
            amplitude = amplitude.max((row[v].hypot(row[i]) - vr.hypot(ir)).abs());
            energy = energy.max((row[v].powi(2) + row[i].powi(2) - 1.0).abs());
            // L = C, so the common sqrt(L) factor cancels in atan2.
            // Unwrap the phase difference using consecutive samples.
            let wrapped = (-row[i]).atan2(row[v]) - (-ir).atan2(vr);
            accumulated += (wrapped - previous + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
            previous = wrapped;
            phase = phase.max(accumulated.abs());
        }
        println!(
            "R={resistance}: max amplitude error={amplitude:e} phase={phase:e} rad relative energy drift={energy:e}"
        );
        results.push((resistance, amplitude, phase, energy));
    }
    for (resistance, amplitude, phase, energy) in results {
        close(amplitude, 0.0, 0.001);
        close(phase, 0.0, 0.010);
        if resistance == 0.0 {
            close(energy, 0.0, 1e-10);
        }
    }
}

#[test]
fn rectifier_load_matches_absolute_sine_and_reports_mode_delay() {
    let wave = default_wave(BackwardEuler, &diode_bridge());
    let [load, p1, p2, m1, m2] =
        ["R_A", "D1_A", "D3_A", "D2_A", "D4_A"].map(|name| channel(&wave, name));
    let mut positive = true;
    let mut transfers = Vec::new();
    let mut error = 0.0_f64;
    for row in wave.rows() {
        let expected = (TAU * row[0] / BRIDGE_PERIOD).sin().abs() / 10.0;
        error = error.max((row[load] - expected).abs());
        close(row[p1], row[p2], 1e-12);
        close(row[m1], row[m2], 1e-12);
        close(row[p1] + row[m1], row[load], 1e-12);
        // Current can reveal only modes carrying a nonzero load.
        if row[load] > 1e-12 && positive != (row[p1] > 1e-12) {
            positive = !positive;
            transfers.push(row[0]);
        }
    }
    // Each conducting diagonal has two junctions in series. The reverse
    // diagonal also shunts part of the source current away from the load.
    let source_peak = 1.0;
    let load_ohms = 10.0;
    let peak_load_current = source_peak / load_ohms;
    let current_limit =
        2.0 * peak_load_current * SWITCH_ON_OHMS / load_ohms + source_peak / SWITCH_OFF_OHMS;
    println!("bridge load error={error:e} A, limit={current_limit:e} A");
    close(error, 0.0, current_limit);
    assert_eq!(transfers.len(), 3);
    for (index, observed) in transfers.into_iter().enumerate() {
        let delay = observed - (index + 1) as f64 * BRIDGE_PERIOD / 2.0;
        println!(
            "bridge change {}: t={observed:.12e} s delay={delay:e} s",
            index + 1
        );
    }
    println!("bridge max load error={error:e} A");
}

fn paired_times(wave: &Waveform) -> Vec<f64> {
    wave.rows()
        .zip(wave.rows().skip(1))
        .filter_map(|(left, right)| (left[0] == right[0]).then_some(left[0]))
        .collect()
}

#[test]
fn bridge_waveform_reopens_with_commutation_near_a_grid_sample() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/diode-bridge.litzsim")).unwrap();
    input["simulation"]["stopTime_s"] = json!(0.05);
    let path = std::env::temp_dir().join(format!(
        "litzsim-bridge-grid-event-{}.litzwave",
        std::process::id()
    ));
    let h = input["simulation"]["timeStep_s"].as_f64().unwrap();
    let time_limit = NATURAL_TIME_FRACTION * h;
    for method in [BackwardEuler, Trapezoidal] {
        let wave = default_wave(method, &input);
        litzsim_core::waves::write(&path, &wave).unwrap();
        let reopened = litzsim_core::waves::read(&path);
        std::fs::remove_file(&path).unwrap();
        let reopened = reopened.unwrap();
        assert_eq!(reopened.rows().last().unwrap()[0], 0.05);
        let [positive, negative, load] =
            ["D1_A", "D2_A", "R_V"].map(|name| channel(&reopened, name));
        let edge = 0.0455;
        let (before, after) = reopened
            .rows()
            .zip(reopened.rows().skip(1))
            .find(|(left, right)| {
                (right[0] - edge).abs() <= time_limit
                    && left[positive].abs() > left[negative].abs()
                    && right[negative].abs() > right[positive].abs()
                    && right[load] >= 0.0
            })
            .expect("recorded bridge handoff near the 45.5 ms grid sample");
        // This close to a sine zero, the 1 V, 1 kHz source can
        // move by at most its maximum slope times the timing budget.
        let voltage_limit = TAU * 1000.0 * time_limit;
        println!(
            "{method:?}: bridge handoff shift={:e}s, load={:e}/{:e} V",
            (after[0] - edge).abs(),
            before[load],
            after[load]
        );
        close(before[load], 0.0, voltage_limit);
        close(after[load], 0.0, voltage_limit);
    }
}

#[test]
fn bridge_grid_coincident_event_audit() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/diode-bridge.litzsim")).unwrap();
    input["simulation"]["stopTime_s"] = json!(0.05);
    for method in [BackwardEuler, Trapezoidal] {
        let (_, audit) = measure(method, "50 ms grid-coincident bridge", &input);
        assert_eq!(audit.commutation.natural_events, 100);
        assert_eq!(audit.commutation.changed_branches, 400);
    }
}

#[test]
fn rectifier_commutates_at_zeros_including_the_stop() {
    let end: f64 = 2e-3;
    let step = diode_bridge()["simulation"]["timeStep_s"].as_f64().unwrap();
    let time_limit = NATURAL_TIME_FRACTION * step;
    // Within the timing budget the 1 V, 1 kHz source moves by at most its
    // maximum slope times the budget; the 10 ohm load carries that voltage.
    let voltage_limit = TAU * 1000.0 * time_limit;
    let current_limit = voltage_limit / 10.0;
    for stop in [end.next_down(), end, end.next_up()] {
        let mut input = diode_bridge();
        input["simulation"]["stopTime_s"] = json!(stop);
        let wave = default_wave(BackwardEuler, &input);
        let events = paired_times(&wave);
        println!("stop={stop:.18e} s, paired times={events:?}");
        let currents = ["D1_A", "D2_A", "D3_A", "D4_A", "R_A"].map(|name| channel(&wave, name));
        let voltages = ["D1_V", "D2_V", "D3_V", "D4_V"].map(|name| channel(&wave, name));
        let at_zero = |row: &[f64]| {
            for index in currents {
                close(row[index], 0.0, current_limit);
            }
            for index in voltages {
                close(row[index], 0.0, voltage_limit);
            }
        };
        for index in 1..4 {
            let zero = index as f64 * BRIDGE_PERIOD / 2.0;
            let time = events
                .iter()
                .copied()
                .find(|time| (time - zero).abs() <= time_limit)
                .expect("recorded handoff at the line zero");
            for row in wave.rows().filter(|row| row[0] == time) {
                at_zero(row);
            }
        }
        // The last line zero is the stop; the run ends on its left limit.
        let last = wave.rows().next_back().unwrap();
        assert_eq!(last[0].to_bits(), stop.to_bits());
        at_zero(last);
    }
}

#[test]
fn rectifier_commutation_at_the_stop_audit() {
    let end: f64 = 2e-3;
    let runs = [end.next_down(), end, end.next_up()].map(|stop| {
        let mut input = diode_bridge();
        input["simulation"]["stopTime_s"] = json!(stop);
        let (wave, _) = measure(BackwardEuler, "rectifier terminal commutation", &input);
        let events = paired_times(&wave);
        println!("stop={stop:.18e} s, paired times={events:?}");
        (stop, wave, events)
    });
    for (stop, wave, events) in runs {
        assert_eq!(events.len(), 4);
        for (index, time) in events.into_iter().enumerate() {
            close(time, (index + 1) as f64 * BRIDGE_PERIOD / 2.0, 1e-12);
            let currents = ["D1_A", "D2_A", "D3_A", "D4_A", "R_A"].map(|name| channel(&wave, name));
            let voltages = ["D1_V", "D2_V", "D3_V", "D4_V"].map(|name| channel(&wave, name));
            for row in wave.rows().filter(|row| row[0] == time) {
                for index in currents.into_iter().chain(voltages) {
                    close(row[index], 0.0, 1e-12);
                }
            }
        }
        let remaining = wave
            .rows()
            .rev()
            .take(2)
            .map(|row| row[0].to_bits())
            .collect::<Vec<_>>();
        assert_eq!(remaining, [stop.to_bits(); 2]);
    }
}

#[test]
fn rectifier_finds_two_crossings_inside_one_fixed_step() {
    let (wave, _) = measure(
        BackwardEuler,
        "offset sine / two crossings",
        &offset_rectifier(0.5),
    );
    let events = paired_times(&wave);
    println!("two-crossing paired times={events:?}");
    assert_eq!(events.len(), 2);
    assert_eq!(wave.rows().len(), 6);
    let [diode, load, voltage] = ["D_A", "R_A", "D_V"].map(|name| channel(&wave, name));
    for (observed, fraction) in events.into_iter().zip([7.0 / 12.0, 11.0 / 12.0]) {
        close(observed, fraction * BRIDGE_PERIOD, 1e-12);
        for row in wave.rows().filter(|row| row[0] == observed) {
            for j in [diode, load, voltage] {
                close(row[j], 0.0, 1e-12);
            }
        }
    }
}

#[test]
fn rectifier_contact_and_zero_preserve_endpoint_values() {
    let mut zero = offset_rectifier(0.0);
    zero["parts"]["S"] = json!({"type":"dc","parameters":{"voltage_V":0}});
    for (case, current) in [(offset_rectifier(1.0), 0.1), (zero, 0.0)] {
        let wave = default_wave(BackwardEuler, &case);
        let [diode, load, voltage] = ["D_A", "R_A", "D_V"].map(|name| channel(&wave, name));
        // The sine has the same value at both endpoints. In series with
        // the 10-ohm load, the conducting diode adds one forward drop.
        let voltage_limit = 2.0 * current * SWITCH_ON_OHMS;
        let current_limit = voltage_limit / 10.0;
        let mut rows = wave.rows();
        let initial = rows.next().unwrap();
        let last = rows.next_back().unwrap();
        assert_eq!(initial[0], 0.0);
        assert_eq!(last[0], BRIDGE_PERIOD);
        for row in [initial, last] {
            println!(
                "endpoint t={:e}: I_D={:e}, I_R={:e}, V_D={:e}",
                row[0], row[diode], row[load], row[voltage]
            );
            close(row[diode], current, current_limit);
            close(row[load], current, current_limit);
            close(row[voltage], 0.0, voltage_limit);
        }
    }
}

fn double_bridge() -> Value {
    let mut circuit = json!({
        "version":16, "layout":{}, "simulation":{"timeStep_s":1e-6,"stopTime_s":5e-6},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":5,"internalResistance_ohm":0}},
            "CMD":{"type":"constant","parameters":{"value":0}},
            "PWM":{"type":"dutyPwm","parameters":{"frequency_Hz":10000}}
        },
        "nets":{"bus":["V.p"],"gnd":["G.ref","V.n"],"cmd":["CMD.out","PWM.duty"],"gate":["PWM.out"]}
    });
    for winding in ["A", "B"] {
        let inductor = format!("L{winding}");
        circuit["parts"][&inductor] = json!({
            "type":"inductor","parameters":{"inductance_H":0.001,"initialCurrent_A":1},
            "record":{"current":true}
        });
        for (side, pin) in [("left", "p"), ("right", "n")] {
            let high = format!("Q{winding}_{side}_H");
            let low = format!("Q{winding}_{side}_L");
            for id in [&high, &low] {
                circuit["parts"][id] = json!({"type":"nmos","parameters":{}});
                circuit["nets"]["gate"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("{id}.g")));
            }
            for (net, terminal) in [("bus", format!("{high}.d")), ("gnd", format!("{low}.s"))] {
                circuit["nets"][net]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(terminal));
            }
            circuit["nets"][&format!("{winding}_{side}")] = json!([
                format!("{high}.s"),
                format!("{low}.d"),
                format!("{inductor}.{pin}")
            ]);
        }
    }
    circuit
}

#[test]
fn double_bridge_deadtime_matches_inductor_ramps() {
    let wave = default_wave(BackwardEuler, &double_bridge());
    let columns = ["LA_A", "LB_A"].map(|name| channel(&wave, name));
    let mut error = 0.0_f64;
    for row in wave.rows() {
        for column in columns {
            error = error.max((row[column] - (1.0 - 5000.0 * row[0])).abs());
        }
    }
    let end = wave.rows().next_back().unwrap();
    println!(
        "double bridge max error={error:e} A, final i=({}, {}) A",
        end[columns[0]], end[columns[1]]
    );
    assert_eq!(end[0], 5e-6);
    // The freewheel path closes through two body diodes. Integrating
    // their maximum forward drop over the 5 us deadtime bounds delta i.
    let peak_current = 1.0;
    let inductance = 0.001;
    let current_limit = 2.0 * 2.0 * peak_current * SWITCH_ON_OHMS * end[0] / inductance;
    println!("deadtime current error={error:e} A, limit={current_limit:e} A");
    close(error, 0.0, current_limit);
}

fn buck_reference(time: f64, initial: f64) -> f64 {
    let (phase, start) = if time <= BUCK_PERIOD {
        (time, initial)
    } else {
        (time - BUCK_PERIOD, (initial - 0.05).max(0.0))
    };
    if phase <= BUCK_PERIOD / 2.0 {
        start + 2000.0 * phase
    } else {
        (start + 0.1 - 3000.0 * (phase - BUCK_PERIOD / 2.0)).max(0.0)
    }
}

#[test]
fn clamped_buck_commutates_at_analytical_zero_current() {
    let input = clamp_buck(0.0);
    let step = input["simulation"]["timeStep_s"].as_f64().unwrap();
    let time_limit = NATURAL_TIME_FRACTION * step;
    let dc = default_wave(BackwardEuler, &input);
    let cc = default_wave(BackwardEuler, &clamp_buck(0.2));
    let supply = 5.0;
    let clamp = 3.0;
    let l = 1e-3;
    let leak = supply / SWITCH_OFF_OHMS;
    let freewheel_extinctions = |wave: &Waveform| {
        finite_diode_extinctions(wave, "D1")
            .into_iter()
            .filter(|&t| {
                [0.0, BUCK_PERIOD]
                    .into_iter()
                    .any(|cycle| t > cycle + BUCK_PERIOD / 2.0 && t < cycle + BUCK_PERIOD)
            })
            .collect::<Vec<_>>()
    };
    for (wave, initial) in [(&cc, 0.2), (&dc, 0.0)] {
        let i = channel(wave, "L1_A");
        // At most one forward junction is in the inductor's path. Bound
        // accumulated slope error, plus the leakage path during rest.
        let peak = initial + 0.1;
        let limit = 2.0 * (peak * SWITCH_ON_OHMS * 2.0 * BUCK_PERIOD / l + leak);
        let error = wave
            .rows()
            .map(|row| (row[i] - buck_reference(row[0], initial)).abs())
            .fold(0.0, f64::max);
        println!("clamp initial={initial}: slope error={error:e} A, limit={limit:e} A");
        close(error, 0.0, limit);
    }
    assert!(freewheel_extinctions(&cc).is_empty());
    let events = freewheel_extinctions(&dc);
    assert_eq!(events.len(), 2);
    let [li, di, dv, lv] = ["L1_A", "D1_A", "D1_V", "L1_V"].map(|name| channel(&dc, name));
    for (time, root) in events
        .into_iter()
        .zip([1.0 / 12000.0, BUCK_PERIOD + 1.0 / 12000.0])
    {
        close(time, root, time_limit);
        let mut rows = dc.rows().skip_while(|row| row[0] < time);
        let before = rows.next().unwrap();
        let after = rows
            .find(|row| row[0] > time && same_time(row[0], (row[0] / step).round() * step))
            .unwrap();
        assert!(junction_conducts(before[dv], before[di]));
        assert!(junction_blocks(after[dv], after[di]));
        close(before[li], 0.0, 2.0 * leak);
        close(after[li], 0.0, 2.0 * leak);
        close(before[lv] + before[dv], -clamp, 1e-12);
        close(after[lv] + after[dv], -clamp, 1e-12);
        // At the first grid after extinction, the two off junctions
        // form a Thevenin source of 2.5 V in series with Roff/2.
        // BE changes the inductor current by at most the difference
        // between the initial leakage and the equilibrium leakage.
        let equilibrium = (supply / 2.0 - clamp) / (SWITCH_OFF_OHMS / 2.0);
        let settle_limit = 2.0 * l * (leak + equilibrium.abs()) / (after[0] - time);
        println!(
            "clamp extinction shift={:e}s, first-grid deviation={:e} V, limit={settle_limit:e} V",
            (time - root).abs(),
            (after[dv] + clamp).abs()
        );
        close(after[dv], -clamp, settle_limit);
    }
}

#[test]
fn clamped_buck_preserves_dcm_event_at_stop_and_with_sparse_recording() {
    let mut input = clamp_buck(0.0);
    let step = input["simulation"]["timeStep_s"].as_f64().unwrap();
    let leak = 5.0 / SWITCH_OFF_OHMS;
    let full = default_wave(BackwardEuler, &input);
    // The finite junction localizes the first extinction near the root.
    let target = finite_diode_extinctions(&full, "D1")[0];
    close(target, 1.0 / 12000.0, NATURAL_TIME_FRACTION * step);
    let stops = [target.next_down(), target, target.next_up()];
    let trials = stops.map(|stop| {
        input["simulation"]["stopTime_s"] = json!(stop);
        default_wave(BackwardEuler, &input)
    });
    input["simulation"]["stopTime_s"] = json!(target - 2e-12);
    let before = default_wave(BackwardEuler, &input);
    assert_eq!(paired_times(&before), [BUCK_PERIOD / 2.0]);
    for (stop, wave) in stops.into_iter().zip(trials) {
        let events = paired_times(&wave);
        println!("DCM stop={stop:.18e} s, paired times={events:?}");
        // A run that ends at the root finds the same root up to the
        // rounding of its differently split last step.
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], BUCK_PERIOD / 2.0);
        close(events[1], stop, 1e-9 * stop);
        let last = wave.rows().next_back().unwrap();
        assert_eq!(last[0].to_bits(), stop.to_bits());
        // It ends on the blocked side: the inductor keeps the leakage of
        // the open switch. The -3 V clamp settles at the next grid, which
        // clamped_buck_commutates_at_analytical_zero_current checks.
        close(last[channel(&wave, "L1_A")], 0.0, 2.0 * leak);
        assert!(junction_blocks(
            last[channel(&wave, "D1_V")],
            last[channel(&wave, "D1_A")]
        ));
    }

    input = clamp_buck(0.0);
    input["simulation"]["outputStep_s"] = json!(7.0 * 0.37e-6);
    input["parts"]["PWM"]["record"] = json!({"output":false});
    let sparse = default_wave(BackwardEuler, &input);
    let mut full_rows = full.rows().peekable();
    let columns: Vec<_> = sparse
        .channels()
        .iter()
        .map(|c| channel(&full, &c.name))
        .collect();
    for row in sparse.rows() {
        while full_rows.peek().is_some_and(|sample| sample[0] < row[0]) {
            full_rows.next();
        }
        let sample = full_rows.next().expect("missing shared sample");
        for (&column, &value) in columns.iter().zip(row) {
            assert_eq!(sample[column].to_bits(), value.to_bits(), "t={}", row[0]);
        }
    }
}

#[test]
fn clamped_buck_dcm_stop_and_sparse_audit() {
    let mut input = clamp_buck(0.0);
    let (full, full_audit) = measure(BackwardEuler, "clamp DCM / full recording", &input);
    let expected = 1.0 / 12000.0;
    // Use the localized timestamp from the full run. With today's BE engine
    // there is no pair, so use the independent root to report the baseline.
    let first = paired_times(&full)
        .into_iter()
        .find(|time| (*time - expected).abs() <= 1e-12);
    let target = first.unwrap_or(expected);
    let stops = [target.next_down(), target, target.next_up()];
    let trials = stops.map(|stop| {
        input["simulation"]["stopTime_s"] = json!(stop);
        let wave = measure(BackwardEuler, "clamp DCM / stop", &input).0;
        let tail: Vec<_> = wave
            .rows()
            .rev()
            .take_while(|row| row[0] == stop)
            .map(|row| row[channel(&wave, "L1_A")])
            .collect();
        println!("DCM stop={stop:.18e} s, terminal currents={tail:?}");
        (wave, tail)
    });
    input["simulation"]["stopTime_s"] = json!(target - 2e-12);
    let before = measure(BackwardEuler, "clamp DCM / before root", &input).0;
    let before_events = paired_times(&before);
    println!("DCM earlier stop paired times={before_events:?}");

    input = clamp_buck(0.0);
    input["simulation"]["outputStep_s"] = json!(7.0 * 0.37e-6);
    input["parts"]["PWM"]["record"] = json!({"output":false});
    let (sparse, sparse_audit) = measure(BackwardEuler, "clamp DCM / sparse recording", &input);
    println!(
        "DCM sparse final t={:.18e}s",
        sparse.rows().next_back().unwrap()[0]
    );

    assert!(first.is_some(), "missing first extinction pair in full run");
    assert_eq!(
        full_audit.mode_search.boundary.solves,
        sparse_audit.mode_search.boundary.solves
    );
    assert_eq!(
        json!(full_audit.linear_residual),
        json!(sparse_audit.linear_residual)
    );
    assert_eq!(json!(full_audit.energy), json!(sparse_audit.energy));
    assert_eq!(before_events, [BUCK_PERIOD / 2.0]);
    for (stop, (wave, tail)) in stops.into_iter().zip(trials) {
        assert_eq!(paired_times(&wave), [BUCK_PERIOD / 2.0, stop]);
        assert_eq!(
            wave.rows().next_back().unwrap()[0].to_bits(),
            stop.to_bits()
        );
        assert_eq!(tail.len(), 2);
        for i in tail {
            close(i, 0.0, 1e-12);
        }
        let diode_v = channel(&wave, "D1_V");
        close(wave.rows().next_back().unwrap()[diode_v], -3.0, 1e-12);
    }
    let mut full_rows = full.rows().peekable();
    let columns: Vec<_> = sparse
        .channels()
        .iter()
        .map(|c| channel(&full, &c.name))
        .collect();
    for row in sparse.rows() {
        while full_rows.peek().is_some_and(|sample| sample[0] < row[0]) {
            full_rows.next();
        }
        let sample = full_rows.next().expect("missing shared sample");
        for (&column, &value) in columns.iter().zip(row) {
            assert_eq!(sample[column].to_bits(), value.to_bits(), "t={}", row[0]);
        }
    }
}

fn rc_step() -> Value {
    json!({
        "version":16, "layout":{}, "simulation":{"timeStep_s":0.1e-6,"stopTime_s":15e-6},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"dc","parameters":{"voltage_V":1,"internalResistance_ohm":0}},
            "S":{"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":5e-6}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":1},"record":{"current":true}},
            "C":{"type":"capacitor","parameters":{"capacitance_F":1e-6,"initialVoltage_V":0,"esr_ohm":0},"record":{"voltage":true}}
        },
        "nets":{"gnd":["G.ref","V.n","C.n"],"supply":["V.p","S.p"],"edge":["S.n","R.p"],"out":["R.n","C.p"]}
    })
}

#[test]
fn trapezoidal_rc_restarts_without_an_edge_oscillation() {
    let wave = default_wave(Trapezoidal, &rc_step());
    let [v, i] = ["C_V", "R_A"].map(|name| channel(&wave, name));
    let edge = 5e-6;
    let (mut reverse_v, mut reverse_i) = (0.0_f64, 0.0_f64);
    let (mut previous_v, mut previous_i) = (0.0_f64, 1.0_f64);
    let rows = wave
        .rows()
        .filter(|row| row[0] > edge)
        .take(10)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 10);
    for (index, row) in rows.into_iter().enumerate() {
        close(row[0], edge + (index + 1) as f64 * 0.1e-6, 1e-15);
        let current = (-(row[0] - edge) / 1e-6).exp();
        println!(
            "RC t={:e}: error={:e} V / {:e} A",
            row[0],
            row[v] - (1.0 - current),
            row[i] - current
        );
        // The backward Euler restart decays within the window: by the
        // tenth sample the step response holds the original 1 mV, 1 mA.
        if index == 9 {
            close(row[v], 1.0 - current, 0.001);
            close(row[i], current, 0.001);
        }
        reverse_v = reverse_v.max(previous_v - row[v]);
        reverse_i = reverse_i.max(row[i] - previous_i);
        (previous_v, previous_i) = (row[v], row[i]);
    }
    close(reverse_v, 0.0, 1e-12);
    close(reverse_i, 0.0, 1e-12);
}

// Pure trapezoidal restart accuracy. The finite kernel restarts each switch
// edge with backward Euler half steps by design.
#[test]
fn trapezoidal_rc_restart_pure_trapezoidal_accuracy() {
    let (wave, _) = measure(Trapezoidal, "RC timed step", &rc_step());
    let [v, i] = ["C_V", "R_A"].map(|name| channel(&wave, name));
    let edge = 5e-6;
    let (mut max_v, mut max_i, mut reverse_v, mut reverse_i) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let (mut previous_v, mut previous_i) = (0.0_f64, 1.0_f64);
    let rows = wave
        .rows()
        .filter(|row| row[0] > edge)
        .take(10)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 10);
    for (index, row) in rows.into_iter().enumerate() {
        close(row[0], edge + (index + 1) as f64 * 0.1e-6, 1e-15);
        let current = (-(row[0] - edge) / 1e-6).exp();
        max_v = max_v.max((row[v] - (1.0 - current)).abs());
        max_i = max_i.max((row[i] - current).abs());
        reverse_v = reverse_v.max(previous_v - row[v]);
        reverse_i = reverse_i.max(row[i] - previous_i);
        (previous_v, previous_i) = (row[v], row[i]);
    }
    println!(
        "RC first 10 samples: error={max_v:e} V / {max_i:e} A, reversal={reverse_v:e} V / {reverse_i:e} A"
    );
    close(max_v, 0.0, 0.001);
    close(max_i, 0.0, 0.001);
    close(reverse_v, 0.0, 1e-12);
    close(reverse_i, 0.0, 1e-12);
}

#[test]
fn coincident_natural_and_command_edges_capture_the_electrical_left_limit() {
    for command in ["pwm", "comparator", "switch", "control"] {
        let mut input = json!({
            "version":16,"layout":{},"simulation":{"timeStep_s":0.09375,"stopTime_s":0.625},
            "parts":{
                "G":{"type":"ground","parameters":{}},
                "V":{"type":"dc","parameters":{"voltage_V":1}},
                "L":{"type":"inductor","parameters":{"inductance_H":1,"initialCurrent_A":0.5},"record":{"current":true}},
                "D":{"type":"diode","parameters":{},"record":{"voltage":true}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":10},"record":{"current":true}}
            },
            "nets":{"gnd":["G.ref","V.n","D.a"],"supply":["V.p","L.n","R.p"],"free":["D.k","L.p"],"load":["R.n"]}
        });
        let (load, gnd) = match command {
            "switch" => {
                input["parts"]["SW"] = json!({"type":"timedSwitch","parameters":{"switchTime_s":0.5,"initiallyClosed":0}});
                ("SW.p", "SW.n")
            }
            "control" => {
                input["parts"]["VR"] = json!({"type":"variableResistor","parameters":{}});
                input["parts"]["CMD"] = json!({"type":"step","parameters":{"before":10,"after":5,"stepTime_s":0.5,"sampleClock":{"mode":"fixed","frequency_Hz":2,"phase_deg":0}}});
                input["nets"]["cmd"] = json!(["CMD.out", "VR.r"]);
                ("VR.p", "VR.n")
            }
            _ => {
                input["parts"]["Q"] = json!({"type":"nmos","parameters":{}});
                if command == "pwm" {
                    input["parts"]["P"] =
                        json!({"type":"pwm","parameters":{"frequency_Hz":1,"duty":0.5}});
                    input["nets"]["gate"] = json!(["P.out", "Q.g"]);
                } else {
                    input["parts"]["C"] = json!({"type":"comparator","parameters":{}});
                    input["parts"]["CAR"] = json!({"type":"carrier","parameters":{"waveform":1,"frequency_Hz":1,"amplitude_pp":1,"offset":0.5,"phase_deg":0}});
                    input["parts"]["CMD"] = json!({"type":"constant","parameters":{"value":0.5}});
                    input["nets"]["gate"] = json!(["C.out", "Q.g"]);
                    input["nets"]["car"] = json!(["CAR.out", "C.minus"]);
                    input["nets"]["cmd"] = json!(["CMD.out", "C.plus"]);
                }
                ("Q.d", "Q.s")
            }
        };
        input["nets"]["load"]
            .as_array_mut()
            .unwrap()
            .push(json!(load));
        input["nets"]["gnd"]
            .as_array_mut()
            .unwrap()
            .push(json!(gnd));
        let (plain, _) = measure(BackwardEuler, command, &input);
        input["parts"]["VS"] = json!({"type":"voltageSensor","parameters":{"gain":1}});
        input["parts"]["Z"] = json!({"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":4,"phase_deg":0}},"record":{"output":true}});
        input["nets"]["free"]
            .as_array_mut()
            .unwrap()
            .push(json!("VS.n"));
        input["nets"]["gnd"]
            .as_array_mut()
            .unwrap()
            .push(json!("VS.p"));
        input["nets"]["sense"] = json!(["VS.out", "Z.in"]);
        let (wave, _) = measure(BackwardEuler, command, &input);
        let rows: Vec<_> = wave.rows().filter(|r| same_time(r[0], 0.5)).collect();
        assert_eq!(rows.len(), 2, "{command}");
        let v = channel(&wave, "D_V");
        close(rows[0][v], 0.0, 1e-12);
        close(rows[1][v], -1.0, 1e-12);
        close(rows[1][channel(&wave, "Z_out")], 0.0, 1e-12);
        assert_ne!(
            rows[0][channel(&wave, "R_A")],
            rows[1][channel(&wave, "R_A")],
            "{command}"
        );
        for stop in [0.5_f64.next_down(), 0.5, 0.5_f64.next_up()] {
            input["simulation"]["stopTime_s"] = json!(stop);
            let (short, _) = measure(BackwardEuler, command, &input);
            let terminal: Vec<_> = short.rows().filter(|r| r[0] == stop).collect();
            assert_eq!(terminal.len(), 2, "{command} at {stop}");
            for (actual, full) in terminal.iter().zip(&rows) {
                for name in ["D_V", "L_A", "R_A", "Z_out"] {
                    let j = channel(&short, name);
                    assert_eq!(
                        actual[j].to_bits(),
                        full[j].to_bits(),
                        "{command} stop={stop} {name}"
                    );
                }
            }
            assert!(short.rows().all(|r| r[0] <= stop));
        }
        let common: Vec<_> = plain
            .channels()
            .iter()
            .map(|c| channel(&wave, &c.name))
            .collect();
        let mut observed = wave.rows();
        for r in plain.rows() {
            let s = observed.find(|s| s[0] == r[0]).unwrap();
            for (i, j) in common.iter().enumerate() {
                assert_eq!(
                    r[i].to_bits(),
                    s[*j].to_bits(),
                    "{command} t={} col={i}",
                    r[0]
                );
            }
        }
    }
}
fn same_time(t: f64, edge: f64) -> bool {
    (t - edge).abs() <= 8.0 * f64::EPSILON * edge
}

#[test]
fn general_extinctions_in_one_bracket_share_one_localized_event() {
    // i1/V1 and i2/V2 reach zero one binary64 step apart, far inside the
    // width of one bracket. Neither equality state admits the other branch,
    // but both currents are still positive at the shared lower witness, and
    // the complementarity step to the upper witness blocks both diodes.
    let mut circuit = json!({"version":16,"layout":{},"simulation":{"timeStep_s":0.4,"stopTime_s":0.4},
        "parts":{"G":{"type":"ground","parameters":{}},"S":{"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":1}}},
        "nets":{"ground":["G.ref","S.n"],"s":["S.p"]}});
    for (j, (initial, volts)) in [(1.0, 3.0), (1.0_f64.next_up(), 3.0_f64.next_up())]
        .into_iter()
        .enumerate()
    {
        let (l, d, v) = (format!("L{j}"), format!("D{j}"), format!("V{j}"));
        circuit["parts"][&l] = json!({"type":"inductor","parameters":{"inductance_H":1,"initialCurrent_A":initial},"record":{"current":true}});
        circuit["parts"][&d] = json!({"type":"diode","parameters":{},"record":{"voltage":true}});
        circuit["parts"][&v] = json!({"type":"dc","parameters":{"voltage_V":volts}});
        circuit["nets"]["ground"]
            .as_array_mut()
            .unwrap()
            .extend([json!(format!("{d}.a")), json!(format!("{v}.n"))]);
        circuit["nets"][format!("source{j}")] = json!([format!("{v}.p"), format!("{l}.n")]);
        circuit["nets"][format!("free{j}")] = json!([format!("{d}.k"), format!("{l}.p")]);
    }
    for (second, branches) in [(3.0_f64.next_up(), 2), (2.0, 1)] {
        circuit["parts"]["V1"]["parameters"]["voltage_V"] = json!(second);
        let (wave, audit) = measure(
            BackwardEuler,
            "general extinctions in one bracket",
            &circuit,
        );
        assert_eq!(counts(&audit), [2, 1, branches, 0, 0, 1, 1]);
        let rows: Vec<_> = wave.rows().collect();
        assert_eq!(rows.len(), 5);
        // The witnesses enclose the root within 1 ps: one conducting row,
        // then the blocked left and the certified right of the upper one.
        let (lower, upper) = (rows[1][0], rows[2][0]);
        assert!(lower < 1.0 / 3.0 && 1.0 / 3.0 < upper && upper - lower <= 1e-12);
        assert_eq!(paired_times(&wave), [upper]);
        let [first, shared] = ["L0_A", "L1_A"].map(|name| channel(&wave, name));
        // i0 falls at 3 A/s: no more than 3 pA is left 1 ps before its zero.
        assert!(rows[1][first] > 0.0 && rows[1][first] < 3e-12);
        assert!(rows[1][shared] > 0.0);
        for row in &rows[2..] {
            assert_eq!(row[first], 0.0);
            assert_eq!(row[shared] == 0.0, branches == 2);
        }
        // The right limit of an extinguished leg blocks its whole supply.
        let end = rows[4];
        close(end[channel(&wave, "D0_V")], -3.0, 1e-12);
        if branches == 2 {
            close(end[channel(&wave, "D1_V")], -second, 1e-12);
        }
    }
}

#[test]
fn resting_inductor_survives_an_independent_load_edge() {
    let voltage_loop: Value =
        serde_json::from_str(include_str!("../../../examples/buck-voltage-loop.litzsim")).unwrap();
    for (mut input, edge, ground) in [
        (voltage_loop, 1e-3, "ground"),
        (clamp_buck(0.0), 90e-6, "gnd"),
    ] {
        let ground = if input["nets"][ground].is_array() {
            ground
        } else {
            input["nets"]
                .as_object()
                .unwrap()
                .iter()
                .find(|(_, pins)| pins.as_array().unwrap().contains(&json!("GND.ref")))
                .unwrap()
                .0
                .as_str()
        }
        .to_owned();
        input["parts"]["LOAD"] = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
        input["parts"]["SW1"] = json!({"type":"timedSwitch","parameters":{"switchTime_s":edge,"initiallyClosed":0},"record":{"voltage":true}});
        input["nets"]["input"]
            .as_array_mut()
            .unwrap()
            .push(json!("LOAD.p"));
        input["nets"]["branch"] = json!(["LOAD.n", "SW1.p"]);
        input["nets"][&ground]
            .as_array_mut()
            .unwrap()
            .push(json!("SW1.n"));
        input["parts"]["L1"]["record"] = json!({"current":true});
        if edge == 1e-3 {
            input["simulation"]["stopTime_s"] = json!(1010e-6);
            for pins in input["nets"].as_object_mut().unwrap().values_mut() {
                pins.as_array_mut()
                    .unwrap()
                    .retain(|p| p != "VS.p" && p != "VS.n");
            }
            input["nets"]["branch"]
                .as_array_mut()
                .unwrap()
                .push(json!("VS.p"));
            input["nets"][&ground]
                .as_array_mut()
                .unwrap()
                .push(json!("VS.n"));
        }
        let wave = default_wave(BackwardEuler, &input);
        let rows: Vec<_> = wave.rows().filter(|r| same_time(r[0], edge)).collect();
        // The inactive high-side device can feed at most 5 V/Roff
        // into the resting inductor. The 10-ohm load and the closing
        // switch turn the corresponding currents into the edge drops.
        let supply = 5.0;
        let load_ohms = 10.0;
        let leakage_limit = 2.0 * supply / SWITCH_OFF_OHMS;
        let first = rows.first().unwrap();
        let last = rows.last().unwrap();
        let i = channel(&wave, "L1_A");
        let v = channel(&wave, "SW1_V");
        println!(
            "edge={edge:e}: iL={:e}/{:e}, vSW={:e}/{:e}",
            first[i], last[i], first[v], last[v]
        );
        close(first[i], 0.0, leakage_limit);
        close(last[i], 0.0, leakage_limit);
        close(first[v], supply, leakage_limit * load_ohms);
        close(last[v], 0.0, 2.0 * supply / load_ohms * SWITCH_ON_OHMS);
    }
}

fn ordinary_grid_rectifier() -> Value {
    json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":2e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"frequency_Hz":50,"amplitude_V":325}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":0.00047,"initialVoltage_V":0,"esr_ohm":0}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":100}}},
        "nets":{"gnd":["G.ref","S.n","R.n","C.n"],"source":["S.p","D.a"],"load":["D.k","C.p","R.p"]}})
}

#[test]
fn ordinary_grid_keeps_the_conducting_rectifier_endpoint() {
    let (step, capacitance, load) = (1e-6, 0.00047, 100.0);
    let wave = default_wave(BackwardEuler, &ordinary_grid_rectifier());
    let current = channel(&wave, "D_A");
    let voltage = channel(&wave, "D_V");
    let mut previous = 0.0;
    for (k, expected) in [47.98782778358409_f64, 47.988848011811584, 47.98986429309779]
        .into_iter()
        .enumerate()
    {
        let time = k as f64 * step;
        let r = wave
            .rows()
            .find(|row| row[0].to_bits() == time.to_bits())
            .expect("grid sample");
        if k == 0 {
            // #536: t = 0 행의 커패시터 전류는 0 A로 기록된다
            assert_eq!(r[voltage].to_bits(), 0_f64.to_bits());
            continue;
        }
        // The capacitor follows the source minus the junction drop I Ron.
        // BE turns the change of that drop over one step into C/h times it,
        // and the load sees the drop itself. The capacitor starts at the
        // source voltage, so the first step starts without a drop.
        let limit = 2.0
            * SWITCH_ON_OHMS
            * (capacitance / step * (r[current] - previous).abs() + r[current].abs() / load);
        println!(
            "t={time:e}: D_A error={:e} A, limit={limit:e} A",
            r[current] - expected
        );
        close(r[current], expected, limit);
        assert!(junction_conducts(r[voltage], r[current]));
        previous = r[current];
    }
}

#[test]
fn ordinary_grid_rectifier_endpoint_audit() {
    let input = json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":2e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"frequency_Hz":50,"amplitude_V":325}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":0.00047,"initialVoltage_V":0,"esr_ohm":0}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":100}}},
        "nets":{"gnd":["G.ref","S.n","R.n","C.n"],"source":["S.p","D.a"],"load":["D.k","C.p","R.p"]}});
    let (wave, audit) = measure(BackwardEuler, "uninterrupted rectifier", &input);
    assert_eq!(wave.rows().len(), 3);
    let current = channel(&wave, "D_A");
    let voltage = channel(&wave, "D_V");
    for (k, (r, expected)) in wave
        .rows()
        .zip([47.98782778358409_f64, 47.988848011811584, 47.98986429309779])
        .enumerate()
    {
        assert_eq!(r[0].to_bits(), (k as f64 * 1e-6).to_bits());
        assert_eq!(r[current].to_bits(), expected.to_bits());
        assert_eq!(r[voltage].to_bits(), 0_f64.to_bits());
    }
    assert_eq!(counts(&audit), [0; 7]);
    assert_eq!(audit.commutation.conducting_current.count, 2);
}

// u(t) = 2 sin(1) - sin(t) drives 1 ohm in parallel with 1 F through a diode.
// The conducting BE current u + (u - U0)/t first passes zero at t = 1 s while
// the instantaneous conducting current u + u' = sin(1) - cos(1) is positive.
#[test]
fn same_mode_resume_splits_the_step_without_a_transition() {
    let bias = 2.0 * 1.0_f64.sin();
    let frequency = 1.0 / TAU;
    let input = json!({"version":16,"layout":{},"simulation":{"timeStep_s":1.1,"stopTime_s":1.1},
        "parts":{"G":{"type":"ground","parameters":{}},
        "B":{"type":"dc","parameters":{"voltage_V":bias,"internalResistance_ohm":0}},
        "S":{"type":"sine","parameters":{"frequency_Hz":frequency,"amplitude_V":1}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":1,"initialVoltage_V":bias,"esr_ohm":0}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":1}}},
        "nets":{"gnd":["G.ref","B.n","R.n","C.n"],"mid":["B.p","S.p"],
            "source":["S.n","D.a"],"load":["D.k","C.p","R.p"]}});
    let (wave, audit) = measure(BackwardEuler, "same-mode resume", &input);
    let current = channel(&wave, "D_A");
    let rows: Vec<_> = wave.rows().collect();
    // The start, both sides of the split and the end.
    assert_eq!(rows.len(), 4);
    let lower = rows[1][0];
    assert_eq!(
        rows.iter().map(|r| r[0].to_bits()).collect::<Vec<_>>(),
        [0.0, lower, lower, 1.1].map(f64::to_bits)
    );
    // The split is the last admissible side of the root at 1 s.
    assert!(lower <= 1.0 && 1.0 - lower <= 1e-12);
    // Left: the BE current of the step that ends there, B - s - s/l. It
    // falls at 2 cos(1) - sin(1) = 0.24 A/s, so it is inside the tie band.
    let sample = (TAU * lower * frequency).sin();
    let left = bias - sample - sample / lower;
    assert!((-1e-12..=1e-12).contains(&rows[1][current]));
    close(rows[1][current], left, 1e-12);
    // Right: the instantaneous conducting current u + u' of the same mode.
    close(rows[2][current], bias - sample - lower.cos(), 1e-9);
    close(rows[2][current], 0.301168679, 1e-9);
    let end = bias - 1.1_f64.sin();
    close(
        rows[3][current],
        end + (end - (bias - sample)) / (1.1 - lower),
        1e-9,
    );
    close(rows[3][current], 0.294370857, 1e-9);
    assert_eq!(counts(&audit), [1, 0, 0, 0, 0, 1, 0]);
}

fn half_wave(esr: f64) -> Value {
    json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":10e-3},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"frequency_Hz":50,"amplitude_V":325}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":0.00047,"initialVoltage_V":0,"esr_ohm":esr}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":100}}},
        "nets":{"gnd":["G.ref","S.n","R.n","C.n"],"source":["S.p","D.a"],"load":["D.k","C.p","R.p"]}})
}

#[test]
fn dc_boost_finds_both_exits_inside_a_coarse_step() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/boost-dcm.litzsim")).unwrap();
    for id in ["Q1", "PWM"] {
        input["parts"].as_object_mut().unwrap().remove(id);
        input["layout"].as_object_mut().unwrap().remove(id);
    }
    input["nets"].as_object_mut().unwrap().remove("gate");
    input["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "Q1.d");
    input["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "Q1.s");
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0.1);
    input["parts"]["C1"]["parameters"]["capacitance_F"] = json!(1e-6);
    input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(50.);
    input["parts"]["D1"]["record"] = json!({"voltage":true,"current":true});
    input["simulation"]["stopTime_s"] = json!(50e-6);

    // Coarse-to-fine timing bounds come from the independent RLC and
    // free-discharge companion equations in the #261 verification.
    for (method, tolerances) in [(BackwardEuler, [121., 24.]), (Trapezoidal, [2.85, 2.61])] {
        let mut transitions = |h| {
            input["simulation"]["timeStep_s"] = json!(h);
            let (wave, audit) = measure(method, "DC boost interior exits", &input);
            assert_eq!(audit.commutation.natural_events, 2, "{method:?}, h={h}");
            assert_eq!(audit.commutation.changed_branches, 2);
            assert!(audit.commutation.unresolved_intervals.is_empty());
            assert_eq!(audit.commutation.unverified_endpoints, 0);
            let voltage = wave
                .channels()
                .iter()
                .position(|c| c.name == "D1_V")
                .unwrap();
            let current = wave
                .channels()
                .iter()
                .position(|c| c.name == "D1_A")
                .unwrap();
            let mut rows = wave.rows();
            assert!(rows.next().unwrap()[current] > 0.);
            let off = rows.find(|r| r[voltage] < 0. && r[current] == 0.).unwrap();
            let on = rows.find(|r| r[voltage] == 0.).unwrap();
            assert!(rows.all(|r| r[voltage] == 0. && r[current] >= 0.));
            [off[0], on[0]]
        };
        let fine = transitions(10e-9);
        for h in [5e-6, 50e-6] {
            for ((coarse, fine), ns) in transitions(h).into_iter().zip(fine).zip(tolerances) {
                assert!((coarse - fine).abs() <= ns * 1e-9, "{method:?}, h={h}");
            }
        }
    }
}

// 325 V, 50 Hz half-wave rectifier into 470 uF and 100 ohm at 1 us. From the
// grid state (t_k, U_k) the conducting BE current of a step of length tau is
// v/R + (v - U_k)/(ESR + tau/C) with v = 325 sin(2 pi 50 (t_k + tau)). Its
// zero is the independent discrete root of the first extinction. Near that
// root the rounding of the source samples changes the sign of the margin
// several times; the run must still extinguish once and stay blocked.
fn half_wave_with_capacitor_history(esr: f64) -> Value {
    let mut input = half_wave(esr);
    input["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    input
}

#[test]
fn half_wave_extinction_is_localized_once_without_reconduction() {
    for esr in [0.0, 0.05, 0.1] {
        let input = half_wave_with_capacitor_history(esr);
        let h = input["simulation"]["timeStep_s"].as_f64().unwrap();
        let time_limit = NATURAL_TIME_FRACTION * h;
        let wave = default_wave(BackwardEuler, &input);
        let events = finite_diode_extinctions(&wave, "D");
        assert_eq!(events.len(), 1, "{esr}");
        let time = events[0];
        let [diode, voltage, cap_v, cap_i] =
            ["D_A", "D_V", "C_V", "C_A"].map(|name| channel(&wave, name));
        let prior = wave
            .rows()
            .filter(|row| row[0] < time && same_time(row[0], (row[0] / h).round() * h))
            .last()
            .unwrap();
        let stored = prior[cap_v] - esr * prior[cap_i];
        // For a series Ron, the conducting-current numerator is unchanged
        // at I_D = 0. Use the independently computed zero of that numerator.
        let conducting = |t: f64| {
            let v = 325.0 * (TAU * 50.0 * t).sin();
            v / 100.0 + (v - stored) / (esr + (t - prior[0]) / 0.00047)
        };
        let lo = prior[0] + 1e-9;
        let hi = prior[0] + h;
        assert!(
            conducting(lo) > 0.0 && conducting(hi) < 0.0,
            "ESR={esr}: t={time:e}, prior={:e}, I(lo)={:e}, I(hi)={:e}",
            prior[0],
            conducting(lo),
            conducting(hi)
        );
        let root = exit_time(lo, hi, conducting);
        assert!((5215e-6..5270e-6).contains(&root));
        println!(
            "half wave ESR={esr}: t={time:e}, root delta={:e}s / {time_limit:e}s",
            (time - root).abs()
        );
        close(time, root, time_limit);

        let (left, right) = wave
            .rows()
            .zip(wave.rows().skip(1))
            .find(|(a, b)| {
                b[0] == time
                    && junction_conducts(a[voltage], a[diode])
                    && junction_blocks(b[voltage], b[diode])
            })
            .unwrap();
        assert!(junction_conducts(left[voltage], left[diode]));
        assert!(junction_blocks(right[voltage], right[diode]));
        for row in wave.rows().filter(|row| row[0] > time) {
            assert!(junction_blocks(row[voltage], row[diode]));
            assert!(row[voltage] < 0.0);
        }
        assert_eq!(wave.rows().last().unwrap()[0], 10e-3);
    }
}

#[test]
fn half_wave_extinction_audits_one_branch_without_grid_changes() {
    for esr in [0.0, 0.05, 0.1] {
        let input = half_wave_with_capacitor_history(esr);
        let (_, audit) = measure(BackwardEuler, "half-wave extinction", &input);
        // One extinction of one branch, found without a second search.
        let c = &audit.commutation;
        assert_eq!((c.natural_events, c.changed_branches), (1, 1));
        assert!(c.internal_splits <= 2);
        assert_eq!(c.grid_changes, 0);
        assert!(c.unresolved_intervals.is_empty());
    }
}

fn parallel_lc(step: f64) -> Value {
    json!({"version":16,"layout":{},"simulation":{"timeStep_s":step,"stopTime_s":3.0*step},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"amplitude_V":0.5,"frequency_Hz":2.0/TAU}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":1,"esr_ohm":0,"initialVoltage_V":0}},
        "L":{"type":"inductor","parameters":{"inductance_H":1,"initialCurrent_A":-1},
            "record":{"current":true,"voltage":true}}},
        "nets":{"g":["G.ref","S.n","C.n","L.n"],"s":["S.p","D.a"],"p":["D.k","C.p","L.p"]}})
}

// u = sin(2t)/2 into 1 H parallel 1 F with iL(0) = -1 A. The continuous
// blocking margin is +t^3/2, but the BE blocking margin is -h^3/3: the first
// step conducts (1/h + h) u(h) - 1 = h^2/3. At the first grid point the
// conducting start current iL(h) + u'(h) is negative, so the step departs
// blocked from the same stored state.
#[test]
fn parallel_lc_departs_from_the_grid_in_the_discrete_mode() {
    let mut currents = Vec::new();
    for (step, expected) in [
        (0.1, 3.280121e-3),
        (0.05, 0.830002e-3),
        (0.025, 0.208125e-3),
    ] {
        let (wave, audit) = measure(BackwardEuler, "parallel LC", &parallel_lc(step));
        let [current, inductor, voltage] = ["D_A", "L_A", "L_V"].map(|name| channel(&wave, name));
        let source = |t: f64| 0.5 * (2.0 * t).sin();
        let conducting = (1.0 / step + step) * source(step) - 1.0;
        close(conducting, expected, 1e-9);
        let at: Vec<_> = wave.rows().filter(|r| r[0] == step).collect();
        close(at[0][current], conducting, 1e-9);
        currents.push(at[0][current]);
        let departure = -1.0 + step * source(step) + (2.0 * step).cos();
        assert!(departure < 0.0);
        assert_eq!(at.len(), 2);
        close(at[1][current], 0.0, 1e-9);
        for column in [inductor, voltage] {
            assert_eq!(at[0][column].to_bits(), at[1][column].to_bits());
        }
        assert_eq!(wave.rows().len(), 5);
        assert_eq!(counts(&audit), [0, 0, 0, 1, 0, 0, 0]);
    }
    for pair in currents.windows(2) {
        assert!((0.24..=0.26).contains(&(pair[1] / pair[0])));
    }
}

fn biased_rectifiers(second_loop: bool) -> Value {
    let mut input = json!({"version":16,"layout":{},
        "simulation":{"timeStep_s":0.75*BRIDGE_PERIOD,"stopTime_s":0.75*BRIDGE_PERIOD},
        "parts":{"G":{"type":"ground","parameters":{}}},"nets":{"gnd":["G.ref"]}});
    for (leg, bias) in [0.5_f64, 0.5_f64.next_up()].into_iter().enumerate() {
        let id = |name: &str| format!("{name}{leg}");
        input["parts"][id("S")] =
            json!({"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":1000}});
        input["parts"][id("V")] = json!({"type":"dc","parameters":{"voltage_V":bias}});
        input["parts"][id("R")] = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
        input["parts"][id("D")] =
            json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
        let gnd = input["nets"]["gnd"].as_array_mut().unwrap();
        gnd.extend([
            json!(format!("{}.n", id("V"))),
            json!(format!("{}.n", id("R"))),
        ]);
        input["nets"][id("offset")] = json!([format!("{}.p", id("V")), format!("{}.n", id("S"))]);
        input["nets"][id("input")] = json!([format!("{}.p", id("S")), format!("{}.a", id("D"))]);
        input["nets"][id("load")] = json!([format!("{}.k", id("D")), format!("{}.p", id("R"))]);
    }
    if second_loop {
        input["parts"]["S2"] =
            json!({"type":"sine","parameters":{"amplitude_V":0.25,"frequency_Hz":2000}});
        input["parts"]["R2"] = json!({"type":"resistor","parameters":{"resistance_ohm":10}});
        let gnd = input["nets"]["gnd"].as_array_mut().unwrap();
        gnd.extend([json!("S2.n"), json!("R2.n")]);
        input["nets"]["loop"] = json!(["S2.p", "R2.p"]);
    }
    input
}

// Two rectifier legs biased by 0.5 V and the next binary64 leave conduction
// at sin = -bias: two analytic phases inside one binary64 interval.
#[test]
fn overlapping_phases_are_accepted_in_order_at_one_display_time() {
    let (wave, audit) = measure(
        BackwardEuler,
        "overlapping phases",
        &biased_rectifiers(false),
    );
    let pairs = paired_times(&wave);
    assert_eq!(pairs.len(), 1);
    close(pairs[0], 7.0 / 12.0 * BRIDGE_PERIOD, 1e-12);
    assert_eq!(wave.rows().len(), 4);
    let rows: Vec<_> = wave.rows().filter(|r| r[0] == pairs[0]).collect();
    for leg in 0..2 {
        let [current, voltage] =
            [format!("D{leg}_A"), format!("D{leg}_V")].map(|name| channel(&wave, &name));
        // First left: both still conduct. Final right: both block.
        assert!(rows[0][current] >= 0.0 && rows[0][current] <= 1e-12);
        assert_eq!(rows[0][voltage], 0.0);
        assert_eq!(rows[1][current], 0.0);
        assert!((-1e-12..=0.0).contains(&rows[1][voltage]));
    }
    assert_eq!(counts(&audit), [2, 2, 2, 0, 0, 0, 0]);
}

// An independent 2 kHz loop makes both margins general. Their roots are one
// part in 1e16 apart, far inside one bracket: the lower witness keeps both
// legs conducting and the step to the upper one blocks both in one event.
// Their order inside the bracket is not resolved.
#[test]
fn general_exits_inside_one_bracket_are_one_localized_event() {
    let (wave, audit) = measure(BackwardEuler, "general overlap", &biased_rectifiers(true));
    let rows: Vec<_> = wave.rows().collect();
    assert_eq!(rows.len(), 4);
    let root = 7.0 / 12.0 * BRIDGE_PERIOD;
    let (lower, upper) = (rows[1], rows[2]);
    assert!(lower[0] < root && root < upper[0] && upper[0] - lower[0] <= 1e-12);
    assert!(paired_times(&wave).is_empty());
    let end = rows[3];
    assert_eq!(end[0], 0.75 * BRIDGE_PERIOD);
    for (leg, bias) in [0.5_f64, 0.5_f64.next_up()].into_iter().enumerate() {
        let [current, voltage] =
            [format!("D{leg}_A"), format!("D{leg}_V")].map(|name| channel(&wave, &name));
        // The currents fall at 544 A/s: under 0.6 nA is left 1 ps early.
        assert!(lower[current] > 0.0 && lower[current] < 6e-10);
        assert_eq!(lower[voltage], 0.0);
        assert_eq!(upper[current], 0.0);
        assert!((-1e-8..0.0).contains(&upper[voltage]));
        assert_eq!(end[current], 0.0);
        close(end[voltage], bias - 1.0, 1e-12);
    }
    let c = &audit.commutation;
    assert_eq!((c.natural_events, c.changed_branches), (1, 2));
    assert!(c.unresolved_intervals.is_empty());
}

// Each terminal tie is one localized event of the display time, whichever
// neighbor of the root the stop names.
#[test]
fn stop_ties_count_each_event_once() {
    let end: f64 = 2e-3;
    for stop in [end.next_down(), end, end.next_up()] {
        let mut input = diode_bridge();
        input["simulation"]["stopTime_s"] = json!(stop);
        let (wave, audit) = measure(BackwardEuler, "bridge / stop tie", &input);
        assert_eq!(paired_times(&wave).len(), 4);
        // Three zeros inside the run split it; the fourth is the stop itself.
        assert_eq!(counts(&audit), [3, 4, 16, 0, 0, 0, 0]);
    }
    let mut input = clamp_buck(0.0);
    let (full, _) = measure(BackwardEuler, "clamp DCM / reference", &input);
    let first = paired_times(&full)
        .into_iter()
        .find(|t| (*t - 1.0 / 12000.0).abs() <= 1e-12)
        .unwrap();
    for stop in [first.next_down(), first, first.next_up()] {
        input["simulation"]["stopTime_s"] = json!(stop);
        let (_, audit) = measure(BackwardEuler, "clamp DCM / stop tie", &input);
        assert_eq!(counts(&audit), [0, 1, 1, 0, 0, 0, 0]);
    }
}

fn renamed(input: &Value, names: &[(&str, &str)]) -> Value {
    let mut text = serde_json::to_string(input).unwrap();
    for (old, new) in names {
        text = text
            .replace(&format!("\"{old}\":"), &format!("\"{new}\":"))
            .replace(&format!("\"{old}."), &format!("\"{new}."));
    }
    serde_json::from_str(&text).unwrap()
}

// Renaming reorders the unknowns. Scheduled times keep their bits, and each
// natural event keeps its branches, count and (to 1e-12) its time.
#[test]
fn renamed_clamp_buck_keeps_scheduled_times_and_natural_events() {
    let input = clamp_buck(0.0);
    let changed = renamed(&input, &[("D1", "Zd"), ("L1", "Al"), ("Q1", "Mq")]);
    let wave = default_wave(BackwardEuler, &input);
    let other = default_wave(BackwardEuler, &changed);
    let h = input["simulation"]["timeStep_s"].as_f64().unwrap();
    let time_limit = NATURAL_TIME_FRACTION * h;
    let events = finite_diode_extinctions(&wave, "D1");
    let other_events = finite_diode_extinctions(&other, "Zd");
    let expected = [1.0 / 12000.0, BUCK_PERIOD + 1.0 / 12000.0];
    assert_eq!(events.len(), expected.len());
    assert_eq!(other_events.len(), expected.len());
    for ((actual, renamed), expected) in events.into_iter().zip(other_events).zip(expected) {
        println!(
            "clamp extinction error={:e}s, rename shift={:e}s",
            (actual - expected).abs(),
            (actual - renamed).abs()
        );
        close(actual, expected, time_limit);
        close(actual, renamed, time_limit);
    }
    let columns = [("D1_A", "Zd_A"), ("D1_V", "Zd_V"), ("L1_A", "Al_A")]
        .map(|(a, b)| (channel(&wave, a), channel(&other, b)));
    let rows: Vec<_> = wave.rows().collect();
    let others: Vec<_> = other.rows().collect();
    let same = |a: &&[f64], b: &&[f64]| a[0] == b[0];
    let mut groups = others.chunk_by(same);
    for limits in rows.chunk_by(same) {
        let corresponding = groups.next().unwrap();
        let t = limits[0][0];
        if expected.iter().any(|root| (t - root).abs() <= time_limit) {
            close(t, corresponding[0][0], time_limit);
        } else {
            close(t, corresponding[0][0], 1e-12 * t);
        }
        for (a, b) in [
            (limits[0], corresponding[0]),
            (*limits.last().unwrap(), *corresponding.last().unwrap()),
        ] {
            for (i, j) in columns {
                close(a[i], b[j], 1e-9);
            }
        }
    }
    assert!(groups.next().is_none());
    assert_eq!(rows.last().unwrap()[0], 2.0 * BUCK_PERIOD);
}

#[test]
fn renamed_clamp_buck_audits_scheduled_times_and_natural_events() {
    let input = clamp_buck(0.0);
    let (_, audit) = measure(BackwardEuler, "clamp DCM / original", &input);
    let (_, renamed_audit) = measure(
        BackwardEuler,
        "clamp DCM / renamed",
        &renamed(&input, &[("D1", "Zd"), ("L1", "Al"), ("Q1", "Mq")]),
    );
    assert_eq!(counts(&audit), [2, 2, 2, 0, 0, 0, 0]);
    assert_eq!(counts(&audit), counts(&renamed_audit));
}

// examples/buck.litzsim: x = (iL, Uc), v = R (Uc + ESR iL)/(R + ESR),
// x' = ((Vs - v)/L, (iL - v/R)/C) with Vs = 5 V until 50 us and 0 afterwards.
// One BE step is (I - hA)^-1 (x + hb). In the freewheel step that contains
// the root, the partial-step current numerator i + tau (A12 U - A22 i)
// vanishes at the discrete extinction.
fn buck_discrete_root(step: f64) -> f64 {
    let (l, c, esr, r, vs) = (1e-3, 1e-6, 1e-6, 1000.0, 5.0);
    let a = [
        [-r * esr / ((r + esr) * l), -r / ((r + esr) * l)],
        [r / ((r + esr) * c), -1.0 / ((r + esr) * c)],
    ];
    let m = [
        [1.0 - step * a[0][0], -step * a[0][1]],
        [-step * a[1][0], 1.0 - step * a[1][1]],
    ];
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    let on = (50e-6 / step).round() as u64;
    let mut x = [0.0_f64; 2];
    for k in 1.. {
        let b = if k <= on { vs / l } else { 0.0 };
        let rhs = [x[0] + step * b, x[1]];
        let next = [
            (m[1][1] * rhs[0] - m[0][1] * rhs[1]) / det,
            (m[0][0] * rhs[1] - m[1][0] * rhs[0]) / det,
        ];
        if k > on && next[0] < 0.0 {
            let tau = -x[0] / (a[0][1] * x[1] - a[1][1] * x[0]);
            return (k - 1) as f64 * step + tau;
        }
        x = next;
    }
    unreachable!()
}

#[test]
fn buck_first_extinction_is_the_discrete_root_and_converges() {
    const CONTINUOUS: f64 = 75.288014577e-6;
    let (supply, inductance) = (5.0, 1e-3);
    let leak = supply / SWITCH_OFF_OHMS;
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    for part in ["D1", "Q1", "L1"] {
        input["parts"][part]["record"] = json!({"voltage":true,"current":true});
    }
    let mut errors = Vec::new();
    for (step, recorded) in [
        (100e-9, 75.251559454900e-6),
        (50e-9, 75.269746032848e-6),
        (25e-9, 75.278870075038e-6),
    ] {
        input["simulation"] = json!({"timeStep_s":step,"stopTime_s":80e-6});
        let wave = default_wave(BackwardEuler, &input);
        let root = buck_discrete_root(step);
        close(root, recorded, 1e-17);
        let [diode, diode_v, inductor, mos_v, output] =
            ["D1_A", "D1_V", "L1_A", "Q1_V", "VC_V"].map(|name| channel(&wave, name));
        let rows: Vec<_> = wave.rows().collect();
        let index = rows
            .windows(2)
            .position(|pair| {
                junction_conducts(pair[0][diode_v], pair[0][diode])
                    && !junction_conducts(pair[1][diode_v], pair[1][diode])
            })
            .expect("first freewheel extinction")
            + 1;
        let (lower, upper) = (rows[index - 1], rows[index]);
        // The open switch leaks the 5 V input into the switch node, so the
        // junction current reaches zero while the inductor still carries
        // that leakage. At the freewheel slope Vout / L that moves the root
        // by leak L / Vout.
        let shift = leak * inductance / lower[output];
        let limit = 2.0 * shift + NATURAL_TIME_FRACTION * step;
        println!(
            "h={step:e}: root shift={:e}s, limit={limit:e}s",
            upper[0] - root
        );
        close(upper[0], root, limit);
        close(lower[inductor], lower[diode], 2.0 * leak);
        assert!(junction_blocks(upper[diode_v], upper[diode]));
        // The body diode then holds the node at the input. Its own turn-on
        // follows the extinction, so check the first grid sample after it.
        let right = rows[index..]
            .iter()
            .find(|row| {
                row[0] > upper[0] && ((row[0] / step).round() * step - row[0]).abs() <= 1e-15
            })
            .unwrap();
        close(right[diode_v], -5.0, 1e-9);
        close(right[mos_v], 0.0, 1e-9);
        errors.push((upper[0] - CONTINUOUS).abs());
    }
    for pair in errors.windows(2) {
        assert!(pair[1] <= 0.6 * pair[0], "{errors:?}");
    }
}

#[test]
fn buck_first_extinction_witness_audit() {
    const CONTINUOUS: f64 = 75.288014577e-6;
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    for part in ["D1", "Q1", "L1"] {
        input["parts"][part]["record"] = json!({"voltage":true,"current":true});
    }
    let mut errors = Vec::new();
    for (step, recorded) in [
        (100e-9, 75.251559454900e-6),
        (50e-9, 75.269746032848e-6),
        (25e-9, 75.278870075038e-6),
    ] {
        input["simulation"] = json!({"timeStep_s":step,"stopTime_s":80e-6});
        let (wave, audit) = measure(BackwardEuler, "buck first extinction", &input);
        let root = buck_discrete_root(step);
        close(root, recorded, 1e-17);
        let [diode, diode_v, inductor, mos_v, output] =
            ["D1_A", "D1_V", "L1_A", "Q1_V", "VC_V"].map(|name| channel(&wave, name));
        let grid = |t: f64| ((t / step).round() * step - t).abs() <= 1e-15;
        let inner: Vec<_> = wave.rows().filter(|r| !grid(r[0])).collect();
        // The lower witness still conducts a positive inductor current.
        let lower = inner[0];
        assert!(lower[diode] > 0.0 && lower[inductor] == lower[diode]);
        assert_eq!(lower[diode_v], 0.0);
        let upper = inner[1][0];
        let blocked = &inner[1..];
        assert!(blocked.iter().all(|r| r[0] == upper && r[diode] == 0.0));
        // The witnesses enclose the independent discrete root within 1 ps.
        assert!(lower[0] < root && root < upper && upper - lower[0] <= 1e-12);
        // From the lower state the short complementarity step opens the
        // inductor unless that lifts the switch node above the 5 V input.
        let node = blocked[0][output] - 1e-3 * lower[inductor] / (upper - lower[0]);
        assert!(node > 0.0 && (node - 5.0).abs() > 1e-6);
        if node < 5.0 {
            assert_eq!(blocked.len(), 2);
            close(blocked[0][diode_v], -node, 1e-9);
            close(blocked[0][mos_v], 5.0 - node, 1e-9);
            assert_eq!(blocked[0][inductor], 0.0);
        } else {
            assert_eq!(blocked.len(), 1);
            let current = lower[inductor] - (lower[output] - 5.0) * (upper - lower[0]) / 1e-3;
            close(blocked[0][inductor] / current, 1.0, 1e-6);
        }
        // The right limit holds the node at the input through the body diode.
        let right = blocked.last().unwrap();
        close(right[diode_v], -5.0, 1e-9);
        close(right[mos_v], 0.0, 1e-9);
        assert_eq!(counts(&audit), [2, 1, 2, 0, 0, 1, 1]);
        errors.push((lower[0] - CONTINUOUS).abs());
    }
    for pair in errors.windows(2) {
        assert!(pair[1] <= 0.6 * pair[0], "{errors:?}");
    }
}

// Every runnable example accepts only sign-checked endpoints and never
// quantizes a transition to the end of a step.
#[test]
fn examples_accept_only_localized_or_sign_checked_endpoints() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let catalog: Vec<Value> =
        serde_json::from_str(include_str!("../../../examples/catalog.json")).unwrap();
    let mut bundled: std::collections::BTreeSet<_> = catalog
        .iter()
        .map(|entry| entry["file"].as_str().unwrap())
        .collect();
    assert_eq!(bundled.len(), catalog.len());
    let mut ran = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "litzsim") {
            continue;
        }
        let label = path.file_name().unwrap().to_str().unwrap();
        let in_catalog = bundled.remove(label);
        let parsed = Document::from_bytes(&std::fs::read(&path).unwrap());
        let doc = parsed.unwrap_or_else(|error| panic!("{label}: {error:?}"));
        if in_catalog {
            let issues = litzsim_core::layout::layout(&doc).unwrap().issues;
            assert!(issues.is_empty(), "{label}: {issues:?}");
        }
        // These examples use finite-only devices and run in the finite-switch tests.
        if matches!(
            label,
            "clllc-current-loop.litzsim" | "square-wave-rc.litzsim" | "math-function.litzsim"
        ) {
            continue;
        }
        for method in [BackwardEuler, Trapezoidal] {
            let (wave, _, _, audit) = simulate_for_method(&doc, method, true, |_| false).unwrap();
            let audit = audit.unwrap();
            assert_sign_checked(method, label, &doc, &wave, &audit);
            assert!(audit.commutation.unresolved_intervals.is_empty(), "{label}");
            close(wave.rows().last().unwrap()[0], doc.stop_time_s(), 1e-15);
        }
        ran += 1;
    }
    assert_eq!(ran, 28);
    assert!(bundled.is_empty(), "missing catalog files: {bundled:?}");
}

fn extinctions(wave: &Waveform, name: &str) -> Vec<f64> {
    let current = channel(wave, name);
    let rows: Vec<_> = wave.rows().collect();
    rows.windows(2)
        .filter(|pair| pair[0][current] > 0.0 && pair[1][current] == 0.0)
        .map(|pair| pair[1][0])
        .collect()
}

#[test]
fn series_diodes_share_one_localized_extinction() {
    let mut single = half_wave(0.0);
    single["simulation"]["stopTime_s"] = json!(7e-3);
    let step = single["simulation"]["timeStep_s"].as_f64().unwrap();
    let reference = default_wave(BackwardEuler, &single);
    let expected = finite_diode_extinctions(&reference, "D");
    assert_eq!(expected.len(), 1);

    let mut series = single.clone();
    series["parts"]["E"] =
        json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
    series["nets"]["load"] = json!(["E.k", "C.p", "R.p"]);
    series["nets"]["link"] = json!(["D.k", "E.a"]);
    for names in [&[][..], &[("D", "Zd")], &[("E", "A0"), ("C", "Zc")]] {
        let wave = default_wave(BackwardEuler, &renamed(&series, names));
        let id = |old: &str| {
            names
                .iter()
                .find(|(from, _)| *from == old)
                .map_or(old.to_owned(), |(_, new)| (*new).to_owned())
        };
        let found = finite_diode_extinctions(&wave, &id("D"));
        assert_eq!(found.len(), 1, "{names:?}");
        // Blocking one diode opens the path; the other then carries only
        // the leakage of the first. Which one blocks first follows the
        // unknown order, so the path opens at the earlier extinction.
        let opening = found[0].min(finite_diode_extinctions(&wave, &id("E"))[0]);
        // The added junction's finite resistance moves the extinction of
        // the series path, together with the discretization: one step.
        // Different circuits shift each transition differently, so their
        // times agree within one step h, not the 2 h 1e-3 root bracket.
        println!(
            "{names:?}: series opening shift={:e}s",
            opening - expected[0]
        );
        close(opening, expected[0], step);
    }
}

#[test]
fn series_diodes_extinction_audit() {
    let mut single = half_wave(0.0);
    single["simulation"]["stopTime_s"] = json!(7e-3);
    let (reference, reference_audit) = measure(BackwardEuler, "half-wave / one diode", &single);
    let expected = extinctions(&reference, "D_A");
    assert_eq!(expected.len(), 1);
    assert_eq!(counts(&reference_audit), [1, 1, 1, 0, 0, 0, 1]);

    let mut series = single.clone();
    series["parts"]["E"] =
        json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
    series["nets"]["load"] = json!(["E.k", "C.p", "R.p"]);
    series["nets"]["link"] = json!(["D.k", "E.a"]);
    for names in [&[][..], &[("D", "Zd")], &[("E", "A0"), ("C", "Zc")]] {
        let input = renamed(&series, names);
        let (wave, audit) = measure(BackwardEuler, "half-wave / two series diodes", &input);
        let diode = names
            .iter()
            .find(|(old, _)| *old == "D")
            .map_or("D", |(_, new)| new);
        let found = extinctions(&wave, &format!("{diode}_A"));
        assert_eq!(found.len(), 1, "{names:?}");
        assert!((found[0] - expected[0]).abs() <= 1e-12 * expected[0]);
        // One event opens the path and nothing is quantized to the grid.
        // Blocking one diode suffices; the other stays tied at zero current.
        assert_eq!(counts(&audit), [1, 1, 1, 0, 0, 0, 1], "{names:?}");
        assert_eq!(wave.rows().len(), reference.rows().len());
    }
}

fn capacitor_bridge() -> Value {
    json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-5,"stopTime_s":0.04},
        "parts":{"GND":{"type":"ground","parameters":{}},
        "VAC":{"type":"sine","parameters":{"amplitude_V":325.0,"frequency_Hz":50}},
        "RL":{"type":"resistor","parameters":{"resistance_ohm":0.5}},
        "D1":{"type":"diode","parameters":{},"record":{"voltage":true,"current":true}},
        "D2":{"type":"diode","parameters":{},"record":{"voltage":true,"current":true}},
        "D3":{"type":"diode","parameters":{}},
        "D4":{"type":"diode","parameters":{},"record":{"voltage":true,"current":true}},
        "CB":{"type":"capacitor","parameters":{"capacitance_F":0.00047,"initialVoltage_V":0,"esr_ohm":0}},
        "RLOAD":{"type":"resistor","parameters":{"resistance_ohm":100.0}},
        "IAC":{"type":"ammeter","parameters":{}}},
        "nets":{"a0":["VAC.p","RL.p"],"a2":["RL.n","IAC.p"],"acl":["IAC.n","D1.a","D3.k"],
            "acn":["VAC.n","D2.a","D4.k"],"pos":["D1.k","D2.k","CB.p","RLOAD.p"],
            "neg":["D3.a","D4.a","CB.n","RLOAD.n","GND.ref"]}})
}

#[test]
fn coarse_capacitor_bridge_certifies_the_charging_pulse() {
    let mut input = capacitor_bridge();
    input["parts"]["VAC"]["parameters"] = json!({"amplitude_V":12,"frequency_Hz":1000});
    input["parts"]["CB"]["parameters"]["initialVoltage_V"] = json!(11.98);
    input["simulation"] = json!({"timeStep_s":280e-6,"stopTime_s":280e-6});
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();

    for method in [BackwardEuler, Trapezoidal] {
        match simulate_for_method(&doc, method, true, |_| false) {
            Ok((wave, _, _, audit)) => {
                let c = audit.unwrap().commutation;
                let current = channel(&wave, "IAC_A");
                eprintln!("{method:?}: {} natural events", c.natural_events);
                assert!(
                    c.natural_events >= 2
                        && c.unresolved_intervals.is_empty()
                        && wave.rows().any(|r| r[current] > 0.)
                        && wave.rows().last().unwrap()[current] == 0.,
                    "{method:?}: no certified pulse, events={}, unresolved={:?}",
                    c.natural_events,
                    c.unresolved_intervals,
                );
            }
            Err(error) => {
                eprintln!("{method:?}: {error}");
                assert_eq!(error.code, "insufficientPrecision", "{method:?}: {error}");
                assert!(
                    ["D1", "D2", "D3", "D4"]
                        .iter()
                        .any(|id| error.message.contains(id))
                );
            }
        }
    }
}

fn capacitor_bridge_off_grid_fixture() -> Value {
    let mut input = capacitor_bridge();
    input["simulation"] = json!({"timeStep_s":13e-6,"stopTime_s":31e-3});
    input["parts"]["CB"]["record"] = json!({"voltage":true});
    input
}

#[test]
fn trapezoidal_finishes_capacitor_bridge_off_grid() {
    assert_trapezoidal_voltage_observables(capacitor_bridge_off_grid_fixture(), "CB_V");
}

#[test]
fn trapezoidal_finishes_capacitor_bridge_off_grid_audit() {
    assert_trapezoidal_stop_with_tied_rectifiers(
        capacitor_bridge_off_grid_fixture(),
        "CB_V",
        Some(8),
    );
}

fn series_diode_half_wave(stop: f64) -> Value {
    let mut input = half_wave(0.);
    input["simulation"]["stopTime_s"] = json!(stop);
    input["parts"]["E"] =
        json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
    input["nets"]["load"] = json!(["E.k", "C.p", "R.p"]);
    input["nets"]["link"] = json!(["D.k", "E.a"]);
    input["parts"]["C"]["record"] = json!({"voltage":true});
    input
}

#[test]
fn trapezoidal_finishes_series_diode_half_wave() {
    assert_trapezoidal_voltage_observables(series_diode_half_wave(7e-3), "C_V");
}

#[test]
fn trapezoidal_finishes_series_diode_half_wave_audit() {
    assert_trapezoidal_stop_with_tied_rectifiers(series_diode_half_wave(7e-3), "C_V", Some(1));
}

fn bridge_with_a_series_diode_fixture() -> Value {
    let mut input = capacitor_bridge();
    input["simulation"] = json!({"timeStep_s":13e-6,"stopTime_s":31e-3});
    input["parts"]["E"] = json!({"type":"diode","parameters":{}});
    input["nets"]["pos"][0] = json!("E.k");
    input["nets"]["link"] = json!(["D1.k", "E.a"]);
    input["parts"]["CB"]["record"] = json!({"voltage":true});
    input
}

#[test]
fn trapezoidal_finishes_bridge_with_a_series_diode() {
    assert_trapezoidal_voltage_observables(bridge_with_a_series_diode_fixture(), "CB_V");
}

#[test]
fn trapezoidal_finishes_bridge_with_a_series_diode_audit() {
    assert_trapezoidal_stop_with_tied_rectifiers(
        bridge_with_a_series_diode_fixture(),
        "CB_V",
        None,
    );
}

fn series_diode_stops_at_line_zero() -> [(f64, Option<u64>); 5] {
    let zero = 10e-3_f64;
    [
        (zero - 2e-12, Some(1)),
        (zero.next_down(), None),
        (zero, Some(2)),
        (zero.next_up(), Some(2)),
        (zero + 2e-12, Some(2)),
    ]
}

#[test]
fn trapezoidal_finishes_series_diode_half_wave_after_line_zero() {
    for (stop, _) in series_diode_stops_at_line_zero() {
        let wave = default_wave(Trapezoidal, &series_diode_half_wave(stop));
        let last = wave.rows().last().unwrap();
        assert_eq!(last[0], stop);
        assert!(last[channel(&wave, "D_V")] <= 0.);
    }
}

#[test]
fn trapezoidal_series_diode_line_zero_audit() {
    for (stop, events) in series_diode_stops_at_line_zero() {
        let input = series_diode_half_wave(stop);
        let (_, audit) = measure(Trapezoidal, "series diode line zero", &input);
        if let Some(events) = events {
            assert_eq!(audit.commutation.natural_events, events);
        }
        assert!(audit.commutation.unresolved_intervals.is_empty());
        assert_eq!(audit.commutation.unverified_endpoints, 0);
        assert_eq!(audit.linear_residual.unmeasured_rows, 0);
        assert!(audit.linear_residual.maximum.unwrap().eta <= 1e-12);
        let event_rows = audit.event_step_residual.unwrap().natural;
        assert_eq!(event_rows.rows.unmeasured_rows, 0);
        assert_eq!(event_rows.violations, 0);
        assert_eq!(audit.max_capacitor_voltage_jump.unwrap().value, 0.);
    }
}

fn harmonic_half_wave_after_line_zero_fixture() -> Value {
    let mut input = series_diode_half_wave(10e-3);
    input["simulation"]["timeStep_s"] = json!(20e-6);
    add_third_harmonic(&mut input);
    input
}

#[test]
fn trapezoidal_finishes_harmonic_half_wave_after_line_zero() {
    assert_trapezoidal_voltage_observables(harmonic_half_wave_after_line_zero_fixture(), "C_V");
}

#[test]
fn trapezoidal_finishes_harmonic_half_wave_after_line_zero_audit() {
    assert_trapezoidal_stop_with_tied_rectifiers(
        harmonic_half_wave_after_line_zero_fixture(),
        "C_V",
        Some(2),
    );
}

fn assert_trapezoidal_stop_with_tied_rectifiers(input: Value, voltage: &str, events: Option<u64>) {
    let end = input["simulation"]["stopTime_s"].as_f64().unwrap();
    let (wave, audit) = measure(Trapezoidal, voltage, &input);
    assert_eq!(wave.rows().last().unwrap()[0], end);
    if let Some(events) = events {
        assert_eq!(audit.commutation.natural_events, events);
    }
    assert!(audit.commutation.unresolved_intervals.is_empty());
    assert_eq!(audit.linear_residual.unmeasured_rows, 0);
    assert!(audit.linear_residual.maximum.unwrap().eta <= 1e-12);
    let event_rows = audit.event_step_residual.unwrap().natural;
    assert_eq!(event_rows.rows.unmeasured_rows, 0);
    assert_eq!(event_rows.violations, 0);
    assert_eq!(audit.max_capacitor_voltage_jump.unwrap().value, 0.);
}

fn assert_trapezoidal_voltage_observables(mut input: Value, voltage: &str) {
    let end = input["simulation"]["stopTime_s"].as_f64().unwrap();
    let wave = default_wave(Trapezoidal, &input);
    assert_eq!(wave.rows().last().unwrap()[0], end);

    let step = input["simulation"]["timeStep_s"].as_f64().unwrap();
    input["simulation"]["timeStep_s"] = json!(step / 4.);
    let reference = default_wave(BackwardEuler, &input);
    let channel = [voltage.to_owned()];
    let statistics = |wave: &Waveform| {
        let measurement = wave.measure(&channel, 0., end).unwrap();
        let s = &measurement.channels[0];
        [s.average.unwrap(), s.rms.unwrap(), s.maximum.unwrap()]
    };
    let actual = statistics(&wave);
    let expected = statistics(&reference);
    println!("{voltage}: average/RMS/peak {actual:?}, BE h/4 {expected:?}");
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!((actual - expected).abs() <= 0.01 * expected.abs());
    }
}

// Capacitor-input full bridge over two line cycles: each half cycle one
// diagonal pair turns off together. Every extinction is localized.
#[test]
fn capacitor_input_bridge_localizes_each_diagonal_extinction() {
    let bridge = capacitor_bridge();
    let step = bridge["simulation"]["timeStep_s"].as_f64().unwrap();
    let mut reference: Option<Vec<f64>> = None;
    for names in [
        &[][..],
        &[("D1", "Zd1"), ("D4", "A4")],
        &[("CB", "Zc"), ("D2", "Aa2")],
    ] {
        let wave = default_wave(BackwardEuler, &renamed(&bridge, names));
        let id = |old: &str| {
            names
                .iter()
                .find(|(from, _)| *from == old)
                .map_or(old.to_owned(), |(_, new)| (*new).to_owned())
        };
        // D1 and D4 carry the positive half cycles, D2 (and D3) the negative.
        let first = finite_diode_extinctions(&wave, &id("D1"));
        let second = finite_diode_extinctions(&wave, &id("D4"));
        let negative = finite_diode_extinctions(&wave, &id("D2"));
        assert_eq!(
            (first.len(), second.len(), negative.len()),
            (2, 2, 2),
            "{names:?}"
        );
        // Each junction's finite resistance moves its own extinction, so
        // the two diodes of a diagonal turn off within one step h.
        for (a, b) in first.iter().zip(&second) {
            println!("{names:?}: diagonal spread={:e}s", (a - b).abs());
            close(*a, *b, step);
        }
        // Which diode of a diagonal blocks first follows the unknown order,
        // so the renamed runs compare each diagonal's earlier and later
        // extinction within the 2 h 1e-3 root bracket.
        let times: Vec<_> = first
            .iter()
            .zip(&second)
            .flat_map(|(a, b)| [a.min(*b), a.max(*b)])
            .chain(negative)
            .collect();
        if let Some(expected) = &reference {
            for (a, b) in times.iter().zip(expected) {
                println!("{names:?}: rename shift={:e}s", a - b);
                close(*a, *b, 2.0 * step * 1e-3);
            }
        } else {
            reference = Some(times);
        }
    }
}

#[test]
fn capacitor_input_bridge_diagonal_extinction_audit() {
    let bridge = capacitor_bridge();
    let mut reference = None;
    for names in [
        &[][..],
        &[("D1", "Zd1"), ("D4", "A4")],
        &[("CB", "Zc"), ("D2", "Aa2")],
    ] {
        let (wave, audit) = measure(
            BackwardEuler,
            "capacitor-input bridge",
            &renamed(&bridge, names),
        );
        let id = |old: &str| {
            names
                .iter()
                .find(|(from, _)| *from == old)
                .map_or(old.to_owned(), |(_, new)| (*new).to_owned())
        };
        // D1 and D4 carry the positive half cycles, D2 (and D3) the negative.
        let positive = extinctions(&wave, &format!("{}_A", id("D1")));
        let negative = extinctions(&wave, &format!("{}_A", id("D2")));
        assert_eq!((positive.len(), negative.len()), (2, 2), "{names:?}");
        assert_eq!(positive, extinctions(&wave, &format!("{}_A", id("D4"))));
        let c = &audit.commutation;
        assert!(c.unresolved_intervals.is_empty(), "{names:?}: {c:?}");
        assert_eq!(c.grid_changes, 0);
        // Four turn-offs, three turn-ons after the start, and at each of the
        // four zero crossings, the last one at the stop, the blocked AC side
        // changes the diode that ties its floating potential.
        assert_eq!(c.natural_events, 11, "{names:?}");
        let times: Vec<_> = positive.iter().chain(&negative).copied().collect();
        if let Some(expected) = &reference {
            for (a, b) in times.iter().zip::<&Vec<f64>>(expected) {
                assert!((a - b).abs() <= 1e-12 * a);
            }
        } else {
            reference = Some(times);
        }
    }
}

fn bridge_boost() -> Value {
    json!({"version":16,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-3},
        "parts":{"GND":{"type":"ground","parameters":{}},
        "VAC":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":50}},
        "D1":{"type":"diode","parameters":{}},"D2":{"type":"diode","parameters":{}},
        "D3":{"type":"diode","parameters":{}},"D4":{"type":"diode","parameters":{}},
        "LB":{"type":"inductor","parameters":{"inductance_H":0.001,"initialCurrent_A":0},
            "record":{"current":true}},
        "QB":{"type":"nmos","parameters":{}},
        "DB":{"type":"diode","parameters":{},"record":{"voltage":true,"current":true}},
        "CO":{"type":"capacitor","parameters":{"capacitance_F":0.0001,"initialVoltage_V":100,"esr_ohm":0}},
        "RO":{"type":"resistor","parameters":{"resistance_ohm":200.0}},
        "PWM":{"type":"pwm","parameters":{"frequency_Hz":20000.0,"duty":0.5}}},
        "nets":{"acl":["VAC.p","D1.a","D3.k"],"acn":["VAC.n","D2.a","D4.k"],
            "rp":["D1.k","D2.k","LB.p"],"sw":["LB.n","QB.d","DB.a"],
            "out":["DB.k","CO.p","RO.p"],
            "neg":["D3.a","D4.a","QB.s","CO.n","RO.n","GND.ref"],"gate":["PWM.out","QB.g"]}})
}

// Bridge and boost stage in DCM: the boost diode and the conducting bridge
// diagonal carry the inductor current in series and extinguish together in
// every PWM period.
fn junction_conducts(voltage: f64, current: f64) -> bool {
    current != 0.0 && voltage.abs() <= 2.0 * current.abs() * SWITCH_ON_OHMS
}

fn junction_blocks(voltage: f64, current: f64) -> bool {
    current.abs() <= 2.0 * voltage.abs() / SWITCH_OFF_OHMS
}

fn finite_diode_extinctions(wave: &Waveform, part: &str) -> Vec<f64> {
    let current = channel(wave, &format!("{part}_A"));
    let voltage = channel(wave, &format!("{part}_V"));
    // The conducting-side current can already be slightly negative at
    // extinction. Distinguish the sides by the junction's resistance.
    let conducts = |row: &[f64]| {
        row[current] != 0.0 && row[voltage].abs() <= 2.0 * SWITCH_ON_OHMS * row[current].abs()
    };
    wave.rows()
        .zip(wave.rows().skip(1))
        .filter(|(left, right)| conducts(left) && !conducts(right))
        .map(|(_, right)| right[0])
        .collect()
}

#[test]
fn bridge_boost_dcm_localizes_the_extinction_of_every_period() {
    let stage = bridge_boost();
    let mut reference: Option<Vec<f64>> = None;
    for names in [
        &[][..],
        &[("DB", "Zb"), ("D1", "A1")],
        &[("LB", "A0"), ("D4", "Zz")],
    ] {
        let wave = default_wave(BackwardEuler, &renamed(&stage, names));
        let diode = names
            .iter()
            .find(|(old, _)| *old == "DB")
            .map_or("DB", |(_, new)| new);
        let found = finite_diode_extinctions(&wave, diode);
        // 20 periods of 50 us, each ending discontinuous.
        assert_eq!(found.len(), 20, "{names:?}");
        for (period, time) in found.iter().enumerate() {
            let start = period as f64 * 50e-6;
            assert!(*time > start + 25e-6 && *time < start + 50e-6);
        }
        if let Some(expected) = &reference {
            for (a, b) in found.iter().zip(expected) {
                assert!((a - b).abs() <= 1e-12 * a);
            }
        } else {
            reference = Some(found);
        }
    }
}

#[test]
fn bridge_boost_dcm_audits_each_extinction() {
    let stage = bridge_boost();
    for names in [
        &[][..],
        &[("DB", "Zb"), ("D1", "A1")],
        &[("LB", "A0"), ("D4", "Zz")],
    ] {
        let (_, audit) = measure(BackwardEuler, "bridge + boost DCM", &renamed(&stage, names));
        let c = &audit.commutation;
        assert!(c.unresolved_intervals.is_empty(), "{names:?}: {c:?}");
        assert_eq!(c.natural_events, 20, "{names:?}");
    }
}

// u = sin(theta) (1 + cos(theta)/2) from a 1 kHz and a 2 kHz source in series
// has no confirmed form. On a 0.3 ms grid it leaves conduction once, at
// 0.5 ms, where it falls at pi kV/s.
fn two_tone_rectifier(legs: usize, stop: f64) -> Value {
    let mut input = offset_rectifier(0.0);
    input["simulation"] = json!({"timeStep_s":0.3e-3,"stopTime_s":stop});
    input["parts"]["V"] =
        json!({"type":"sine","parameters":{"amplitude_V":0.25,"frequency_Hz":2000}});
    if legs == 2 {
        input["parts"]["D2"] = input["parts"]["D"].clone();
        input["parts"]["R2"] = input["parts"]["R"].clone();
        input["nets"]["input"]
            .as_array_mut()
            .unwrap()
            .push(json!("D2.a"));
        input["nets"]["gnd"]
            .as_array_mut()
            .unwrap()
            .push(json!("R2.n"));
        input["nets"]["load2"] = json!(["D2.k", "R2.p"]);
    }
    input
}

fn two_tone(t: f64) -> f64 {
    (TAU * 1000.0 * t).sin() + 0.25 * (TAU * 2000.0 * t).sin()
}

#[test]
fn general_margin_exit_is_bracketed_within_the_time_tolerance() {
    let (wave, audit) = measure(
        BackwardEuler,
        "two-tone rectifier",
        &two_tone_rectifier(1, 0.9e-3),
    );
    let [current, voltage] = ["D_A", "D_V"].map(|name| channel(&wave, name));
    let rows: Vec<_> = wave.rows().collect();
    // Start, grid, the two witnesses, and two more grid rows.
    assert_eq!(rows.len(), 6);
    close(rows[1][current], two_tone(0.3e-3) / 10.0, 1e-12);
    let (lower, upper) = (rows[2], rows[3]);
    assert!(lower[0] < 0.5e-3 && 0.5e-3 < upper[0] && upper[0] - lower[0] <= 1e-12);
    // 314 A/s: at most 0.32 nA and 3.2 nV are left 1 ps from the root.
    assert!(lower[current] > 0.0 && lower[current] < 3.2e-10);
    assert_eq!(lower[voltage], 0.0);
    assert_eq!(upper[current], 0.0);
    assert!((-3.2e-9..0.0).contains(&upper[voltage]));
    for row in &rows[4..] {
        assert_eq!(row[current], 0.0);
        close(row[voltage], two_tone(row[0]), 1e-12);
    }
    let c = &audit.commutation;
    assert_eq!((c.natural_events, c.changed_branches), (1, 1));
    assert!(c.unresolved_intervals.is_empty());
}

// Two legs obeying one equation leave together and return together, and the
// order of the unknowns does not move the witnesses.
#[test]
fn general_margins_of_one_equation_switch_in_one_event() {
    let input = two_tone_rectifier(2, 1.2e-3);
    let mut reference: Option<Vec<u64>> = None;
    for names in [&[][..], &[("D", "Zd"), ("R2", "A2")], &[("D2", "A0")]] {
        let (wave, audit) = measure(
            BackwardEuler,
            "two-tone rectifier / two legs",
            &renamed(&input, names),
        );
        let id = |old: &str| {
            names
                .iter()
                .find(|(from, _)| *from == old)
                .map_or(old.to_owned(), |(_, new)| (*new).to_owned())
        };
        let legs = ["D", "D2"].map(|leg| {
            [format!("{}_A", id(leg)), format!("{}_V", id(leg))].map(|name| channel(&wave, &name))
        });
        let rows: Vec<_> = wave.rows().collect();
        assert_eq!(rows.len(), 9, "{names:?}");
        // Off around 0.5 ms and on again around 1 ms.
        for (pair, root) in [(&rows[2..4], 0.5e-3), (&rows[6..8], 1e-3)] {
            assert!(pair[0][0] < root && root < pair[1][0] && pair[1][0] - pair[0][0] <= 1e-12);
        }
        for [current, voltage] in legs {
            assert!(rows[2][current] > 0.0 && rows[2][current] < 3.2e-10);
            assert_eq!(rows[3][current], 0.0);
            assert!(rows[3][voltage] < 0.0);
            assert_eq!(rows[6][current], 0.0);
            assert!(rows[6][voltage] < 0.0 && rows[6][voltage] > -6.4e-9);
            assert!(rows[7][current] > 0.0 && rows[7][current] < 6.4e-10);
            close(rows[8][current], two_tone(1.2e-3) / 10.0, 1e-12);
        }
        let c = &audit.commutation;
        assert_eq!((c.natural_events, c.changed_branches), (2, 4), "{names:?}");
        assert!(c.unresolved_intervals.is_empty());
        let times: Vec<_> = rows.iter().map(|r| r[0].to_bits()).collect();
        if let Some(expected) = &reference {
            assert_eq!(&times, expected, "{names:?}");
        } else {
            reference = Some(times);
        }
    }
}

// sin(2 pi 1000 t) - sin(2 pi f t) with f just above 1 kHz conducts between
// 0.5/(1000 + f) and 1.5/(1000 + f). Near both roots the two binary64
// samples round to the same value: the margin is a plateau of exact zeros
// whose width grows as the beat slows down. A zero keeps the mode, so the
// transition is placed where the samples first differ in sign, and it is
// still one localized event.
#[test]
fn rounded_source_plateau_still_yields_one_localized_exit() {
    for (frequency, tolerance) in [(1000.000001, 1e-11), (1000.001, 1e-12)] {
        let mut input = offset_rectifier(0.0);
        input["simulation"] = json!({"timeStep_s":0.0006,"stopTime_s":0.0009});
        input["parts"]["V"] =
            json!({"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":frequency}});
        input["nets"]["gnd"] = json!(["G.ref", "V.p", "R.n"]);
        input["nets"]["offset"] = json!(["V.n", "S.n"]);
        let (wave, audit) = measure(BackwardEuler, "rounded-source plateau", &input);
        let [current, voltage] = ["D_A", "D_V"].map(|name| channel(&wave, name));
        let rows: Vec<_> = wave.rows().collect();
        // One turn-on in the first step, one extinction in the second.
        let within = |from: f64, to: f64| -> Vec<&[f64]> {
            rows.iter()
                .copied()
                .filter(|r| r[0] > from && r[0] < to)
                .collect()
        };
        for (group, root) in [
            (within(0.0, 0.0006), 0.5 / (1000.0 + frequency)),
            (within(0.0006, 0.0009), 1.5 / (1000.0 + frequency)),
        ] {
            assert_eq!(group.len(), 2, "f={frequency}");
            for row in group {
                close(row[0], root, tolerance);
                assert!(row[current] >= 0.0 && row[current] <= 1e-12);
                assert!(row[voltage] <= 0.0 && row[voltage] >= -1e-12);
            }
        }
        let conducting = rows.iter().find(|r| r[0] == 0.0006).unwrap();
        assert!(conducting[current] > 0.0 && conducting[voltage] == 0.0);
        let end = rows.last().unwrap();
        assert!(end[current] == 0.0 && end[voltage] < 0.0);
        let c = &audit.commutation;
        assert_eq!(
            (c.natural_events, c.changed_branches),
            (2, 2),
            "f={frequency}"
        );
        assert!(c.unresolved_intervals.is_empty());
    }
}

// A 0.1 Hz source against one of 0.1000001 Hz and a 1e-7 larger amplitude:
// the conducting current falls at only 3e-8 A/s through its zero, so the
// tie band alone spans tens of microseconds and the rounding of the samples
// tens of picoseconds. The exact rows still bracket one extinction there.
#[test]
fn slow_beat_extinction_is_localized_by_the_exact_rows() {
    let mut input = offset_rectifier(0.0);
    input["simulation"] = json!({"timeStep_s":3.0,"stopTime_s":9.0});
    input["parts"]["S"]["parameters"] = json!({"amplitude_V":1,"frequency_Hz":0.1});
    input["parts"]["V"] =
        json!({"type":"sine","parameters":{"amplitude_V":1.0000001,"frequency_Hz":0.1000001}});
    input["nets"]["gnd"] = json!(["G.ref", "V.p", "R.n"]);
    input["nets"]["offset"] = json!(["V.n", "S.n"]);
    let (wave, audit) = measure(BackwardEuler, "slow beat", &input);
    let [current, voltage] = ["D_A", "D_V"].map(|name| channel(&wave, name));
    let rows: Vec<_> = wave.rows().collect();
    let at = |t: f64| rows.iter().find(|r| r[0] == t).unwrap();
    assert!(at(6.0)[current] > 0.0 && at(9.0)[current] == 0.0 && at(9.0)[voltage] < 0.0);
    let inner: Vec<_> = rows.iter().filter(|r| r[0] > 6.0 && r[0] < 9.0).collect();
    assert!(!inner.is_empty() && inner.len() <= 3);
    for row in &inner {
        // Reference root of the real-valued sources, to 20 digits.
        close(row[0], 7.533_614_263_561_553_5, 1e-10);
        assert!(row[current] >= 0.0 && row[current] <= 1e-12);
    }
    let c = &audit.commutation;
    // The turn-on before 3 s and this extinction.
    assert_eq!((c.natural_events, c.changed_branches), (2, 2));
    assert!(c.unresolved_intervals.is_empty());
}

// An antiparallel clamp behind 10 ohm hands the current from D to E at the
// zero of its 1 kHz source. An independent 2 kHz loop removes the confirmed
// form, and the reversal is still one event of both diodes.
#[test]
fn general_clamp_reversal_switches_both_diodes_in_one_event() {
    let mut input = offset_rectifier(0.0);
    input["simulation"] = json!({"timeStep_s":0.3e-3,"stopTime_s":0.9e-3});
    input["parts"]["E"] = input["parts"]["D"].clone();
    input["parts"]["S2"] =
        json!({"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":2000}});
    input["parts"]["R2"] = input["parts"]["R"].clone();
    input["nets"] = json!({"gnd":["G.ref","V.n","D.k","E.a","S2.n","R2.n"],"offset":["V.p","S.n"],
        "supply":["S.p","R.p"],"load":["R.n","D.a","E.k"],"independent":["S2.p","R2.p"]});
    let mut reference: Option<Vec<u64>> = None;
    for names in [&[][..], &[("D", "Zd")], &[("E", "A0"), ("R", "Zr")]] {
        let (wave, audit) = measure(
            BackwardEuler,
            "general clamp reversal",
            &renamed(&input, names),
        );
        let id = |old: &str| {
            names
                .iter()
                .find(|(from, _)| *from == old)
                .map_or(old.to_owned(), |(_, new)| (*new).to_owned())
        };
        let [forward, reverse] = ["D", "E"].map(|d| channel(&wave, &format!("{}_A", id(d))));
        let rows: Vec<_> = wave.rows().filter(|r| r[0] >= 0.3e-3).collect();
        assert_eq!(rows.len(), 5, "{names:?}");
        let source = |t: f64| (TAU * 1000.0 * t).sin() / 10.0;
        close(rows[0][forward], source(0.3e-3), 1e-12);
        assert_eq!(rows[0][reverse], 0.0);
        let (lower, upper) = (rows[1], rows[2]);
        assert!(lower[0] < 0.5e-3 && 0.5e-3 < upper[0] && upper[0] - lower[0] <= 1e-12);
        // 628 A/s on either side of the zero.
        assert!(lower[forward] > 0.0 && lower[forward] < 6.3e-10 && lower[reverse] == 0.0);
        assert!(upper[reverse] > 0.0 && upper[reverse] < 6.3e-10 && upper[forward] == 0.0);
        for row in &rows[3..] {
            assert_eq!(row[forward], 0.0);
            close(row[reverse], -source(row[0]), 1e-12);
        }
        let c = &audit.commutation;
        assert!(c.unresolved_intervals.is_empty(), "{names:?}");
        let times: Vec<_> = rows.iter().map(|r| r[0].to_bits()).collect();
        if let Some(expected) = &reference {
            assert_eq!(&times, expected, "{names:?}");
        } else {
            reference = Some(times);
        }
    }
}

// Two series diodes that both block leave their midpoint floating, so the
// binary64 rows of that mode are singular. The exact rows keep the pair
// blocked through the rest and bracket its return to conduction.
fn half_wave_with_one_and_two_diodes_at_reconduction() -> (Value, Value) {
    let mut series = half_wave(0.0);
    series["simulation"] = json!({"timeStep_s":1e-5,"stopTime_s":0.025});
    series["parts"]["E"] =
        json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
    series["nets"]["load"] = json!(["E.k", "C.p", "R.p"]);
    series["nets"]["link"] = json!(["D.k", "E.a"]);
    let mut single = half_wave(0.0);
    single["simulation"] = series["simulation"].clone();
    (single, series)
}

#[test]
fn blocked_series_diodes_localize_their_return_to_conduction() {
    let (single, series) = half_wave_with_one_and_two_diodes_at_reconduction();
    let h = single["simulation"]["timeStep_s"].as_f64().unwrap();
    let turn_on = |wave: &Waveform, part: &str| {
        let current = channel(wave, &format!("{part}_A"));
        let voltage = channel(wave, &format!("{part}_V"));
        wave.rows()
            .zip(wave.rows().skip(1))
            .filter(|(before, after)| {
                before[0] > 0.01
                    && junction_blocks(before[voltage], before[current])
                    && junction_conducts(after[voltage], after[current])
            })
            .map(|(_, after)| after[0])
            .collect::<Vec<_>>()
    };
    let reference = default_wave(BackwardEuler, &single);
    let expected = turn_on(&reference, "D");
    assert_eq!(expected.len(), 1);
    assert!(expected[0] > 0.022 && expected[0] < 0.023);
    for names in [&[][..], &[("D", "Zd"), ("E", "A0")]] {
        let wave = default_wave(BackwardEuler, &renamed(&series, names));
        let diode = names
            .iter()
            .find(|(old, _)| *old == "D")
            .map_or("D", |(_, new)| new);
        let found = turn_on(&wave, diode);
        assert_eq!(found.len(), 1, "{names:?}");
        println!(
            "single/series reconduction shift={:e}s",
            (found[0] - expected[0]).abs()
        );
        close(found[0], expected[0], NATURAL_TIME_FRACTION * h);
    }
}

#[test]
fn blocked_series_diodes_audit_the_return_to_conduction() {
    let (single, series) = half_wave_with_one_and_two_diodes_at_reconduction();
    let (_, reference_audit) = measure(BackwardEuler, "half-wave / return", &single);
    assert!(reference_audit.commutation.unresolved_intervals.is_empty());
    for names in [&[][..], &[("D", "Zd"), ("E", "A0")]] {
        let (_, audit) = measure(
            BackwardEuler,
            "series diodes / return",
            &renamed(&series, names),
        );
        let c = &audit.commutation;
        assert!(c.unresolved_intervals.is_empty(), "{names:?}: {c:?}");
        assert_eq!(c.grid_changes, 0);
    }
}

// Compare both sides of each recorded transition after renaming the
// two-phase DCM circuit. A phase must not extinguish repeatedly while
// its rectifiers are blocking.
#[test]
fn renamed_interleaved_buck_extinguishes_each_phase_once_per_period() {
    let input = interleaved_buck(2, 1.2e-4);
    let wave = default_wave(BackwardEuler, &input);
    let other = default_wave(
        BackwardEuler,
        &renamed(&input, &[("D0", "Zd"), ("L1", "Aa")]),
    );
    let columns = [
        ("D0_A", "Zd_A"),
        ("D1_A", "D1_A"),
        ("L0_A", "L0_A"),
        ("L1_A", "Aa_A"),
    ]
    .map(|(a, b)| (channel(&wave, a), channel(&other, b)));
    let original: Vec<_> = wave.rows().collect();
    let renamed: Vec<_> = other.rows().collect();
    let same_time = |a: &&[f64], b: &&[f64]| a[0] == b[0];
    let mut matches = renamed.chunk_by(same_time);
    for limits in original.chunk_by(same_time) {
        let corresponding = matches.next().unwrap();
        let time = limits[0][0];
        close(time, corresponding[0][0], 1e-12 * time);
        for (a, b) in [
            (limits[0], corresponding[0]),
            (*limits.last().unwrap(), *corresponding.last().unwrap()),
        ] {
            for (i, j) in columns {
                close(a[i], b[j], 1e-9);
            }
        }
    }
    assert!(matches.next().is_none());

    // Exclude turn-offs at scheduled gate turn-ons. The second gate
    // is shifted by half a carrier period.
    let period = 10e-6;
    let mut total = 0;
    let leakage_limit = 2.0 * 12.0 / SWITCH_OFF_OHMS;
    for (part, offset) in [("D0", 0.0), ("D1", period / 2.0)] {
        let mut per_period = [0; 12];
        for time in finite_diode_extinctions(&wave, part) {
            let cycle = (time - offset) / period;
            if (cycle - cycle.round()).abs() > 1e-12 {
                per_period[cycle.floor() as usize] += 1;
                total += 1;
            }
        }
        assert!(
            per_period.iter().all(|&events| events <= 1),
            "{part}: {per_period:?}"
        );
        let diode = channel(&wave, &format!("{part}_A"));
        let worst_reverse = original.iter().map(|row| -row[diode]).fold(0.0, f64::max);
        println!(
            "{part}: reverse current={worst_reverse:e} A, limit={leakage_limit:e} A, extinctions={per_period:?}"
        );
        assert!(worst_reverse <= leakage_limit);
    }
    assert!((10..=24).contains(&total), "{total}");
}

#[test]
fn renamed_interleaved_buck_audit_counts() {
    let input = interleaved_buck(2, 1.2e-4);
    let (_, audit) = measure(BackwardEuler, "interleaved DCM / original", &input);
    let (_, renamed_audit) = measure(
        BackwardEuler,
        "interleaved DCM / renamed",
        &renamed(&input, &[("D0", "Zd"), ("L1", "Aa")]),
    );
    let c = &audit.commutation;
    assert!(c.unresolved_intervals.is_empty());
    assert_eq!(c.natural_events, c.changed_branches);
    assert_eq!(counts(&audit), counts(&renamed_audit));
    // Twelve periods of 10 us and two phases: no phase extinguishes more than
    // once in a period, and the first periods still conduct continuously.
    assert!((10..=24).contains(&c.natural_events), "{c:?}");
}

fn interleaved_renames(input: &Value, phases: u32) -> Vec<Vec<(String, String)>> {
    let mut ids: Vec<_> = input["parts"].as_object().unwrap().keys().collect();
    ids.sort();
    let all: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let prefix = if i % 2 == 0 { "Z" } else { "A" };
            (id.as_str(), format!("{prefix}{id}"))
        })
        .collect();
    let mut variants = vec![
        all.into_iter()
            .map(|(id, name)| (id.to_owned(), name))
            .collect(),
    ];
    if phases == 2 {
        variants.push(vec![("C".to_owned(), "OUT_C".to_owned())]);
    }
    variants
}

#[test]
fn interleaved_dcm_progress_and_waveform_survive_full_renaming() {
    for (phases, stop) in [(2, 4e-4), (4, 2e-4)] {
        let input = interleaved_buck(phases, stop);
        let wave = default_wave(BackwardEuler, &input);
        let original: Vec<_> = wave.rows().collect();
        for names in interleaved_renames(&input, phases) {
            let names: Vec<_> = names
                .iter()
                .map(|(from, to)| (from.as_str(), to.as_str()))
                .collect();
            let other = default_wave(BackwardEuler, &renamed(&input, &names));
            let rows: Vec<_> = other.rows().collect();
            let columns: Vec<_> = wave.channels()[1..]
                .iter()
                .map(|c| {
                    let (id, unit) = c.name.rsplit_once('_').unwrap();
                    let name = names
                        .iter()
                        .find(|(old, _)| *old == id)
                        .map_or(id, |pair| pair.1);
                    (channel(&other, &format!("{name}_{unit}")), unit)
                })
                .collect();
            let same_time = |a: &&[f64], b: &&[f64]| a[0] == b[0];
            let mut groups = rows.chunk_by(same_time);
            let mut previous = 0.0;
            for left in original.chunk_by(same_time) {
                let right = groups.next().unwrap();
                let t = left[0][0];
                close(t, right[0][0], 1e-12 * t);
                // A witness may record both limits on only one run. Compare
                // both sides with the single sample there.
                for k in 0..left.len().max(right.len()) {
                    let a = left[k.min(left.len() - 1)];
                    let b = right[k.min(right.len() - 1)];
                    for (i, &(j, unit)) in columns.iter().enumerate() {
                        // BE inductor voltage is L * delta I / h. Allow the
                        // existing 1 nA current tolerance at both endpoints.
                        let tol = if unit == "V" && t > previous {
                            1e-9 + 2e-9 * 1e-5 / (t - previous)
                        } else {
                            1e-9
                        };
                        close(a[i + 1], b[j], tol);
                    }
                }
                previous = t;
            }
            assert!(groups.next().is_none());
            assert_eq!(previous, stop);
        }
    }
}

// Cancel the exact solve if chattering prevents progress.
#[test]
fn interleaved_dcm_progress_and_audit_survive_full_renaming() {
    let run = |input: &Value| {
        let doc = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
        let start = Instant::now();
        let (_, warnings, _, audit) = simulate_for_method(&doc, BackwardEuler, true, |_| {
            start.elapsed().as_secs() >= 120
        })
        .unwrap();
        assert!(warnings.is_empty());
        audit.unwrap()
    };
    for (phases, stop, events) in [(2, 4e-4, 69), (4, 2e-4, 65)] {
        let input = interleaved_buck(phases, stop);
        let audit = run(&input);
        assert_eq!(audit.commutation.natural_events, events);
        assert_eq!(audit.commutation.changed_branches, events);
        assert!(audit.commutation.unresolved_intervals.is_empty());
        for names in interleaved_renames(&input, phases) {
            let names: Vec<_> = names
                .iter()
                .map(|(from, to)| (from.as_str(), to.as_str()))
                .collect();
            let other_audit = run(&renamed(&input, &names));
            assert_eq!(counts(&audit), counts(&other_audit));
        }
    }
}

// The cost of an extinction without a confirmed form, in solves rather than
// wall time: the bracket runs on binary64 trials, exact arithmetic enters
// only where a margin ties, and each extinction pays for one exact
// certificate of the instantaneous solution that follows it.
#[test]
fn general_root_search_stays_in_binary64_and_certifies_each_extinction_once() {
    let input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    let (_, audit) = measure(BackwardEuler, "buck example / cost", &input);
    let c = &audit.commutation;
    let events = c.natural_events;
    assert_eq!(events, 10);
    let work = &c.work;
    // Halving 100 ns down to 0.25 ps takes 19 trials; one more tests the
    // upper witness from the lower one.
    assert!(work.root_search.f64_solves <= 25 * events, "{work:?}");
    assert!(work.root_search.exact_solves <= events, "{work:?}");
    assert_eq!(work.departure.calls, 0, "{work:?}");
    assert_eq!(work.remainder.calls, 0, "{work:?}");
    assert_eq!(work.tie_check.calls, 0, "{work:?}");
    // The two witnesses of each extinction have a right limit; only the
    // upper one, where the inductor rests at zero current, needs exact rows.
    assert_eq!(work.event_limit.calls, 2 * events);
    let rows = audit.event_step_residual.unwrap();
    for stage in [rows.natural, rows.short_endpoint] {
        assert_eq!(stage.violations, 0);
        assert_eq!(stage.rows.unmeasured_rows, 0);
        assert!(stage.rows.evaluated_rows >= events);
        assert!(stage.rows.maximum.unwrap().eta <= 1e-12);
    }
    let search = &audit.mode_search;
    assert_eq!(search.positive_step.exact_certifications, 0);
    assert_eq!(search.trial.exact_certifications, 0);
    assert!(
        search.boundary.exact_certifications <= events + 2,
        "{:?}",
        search.boundary
    );
}
#[test]
fn trapezoidal_parallel_lc_departs_blocked() {
    for h in [0.1, 0.05, 0.025] {
        let wave = default_wave(Trapezoidal, &parallel_lc(h));
        let [i, v] = ["D_A", "D_V"].map(|c| channel(&wave, c));
        let first = wave.rows().find(|r| r[0] == h).unwrap();
        let reverse = h / (1.0 + h * h / 4.0) - 0.5 * (2.0 * h).sin();
        // The first trapezoidal step sees the parallel impedance of
        // the 1 F capacitor and 1 H inductor, with zero initial leakage.
        let parallel_ohms = (2.0 / h + h / 2.0).recip();
        let leakage_limit = 2.0 * reverse / SWITCH_OFF_OHMS;
        let voltage_limit = leakage_limit * parallel_ohms;
        println!(
            "reverse error={:e} V / {voltage_limit:e} V, leakage={:e} A / {leakage_limit:e} A",
            (-first[v] - reverse).abs(),
            first[i].abs()
        );
        close(first[i], 0.0, leakage_limit);
        close(-first[v], reverse, voltage_limit);
        println!("parallel LC h={h} reverse={} i={}", -first[v], first[i]);
    }
}

// Independent freewheel equations of examples/buck, x=(iL,uC).
// vout = R/(R+ESR) (uC+ESR*iL). Solve the two-state trapezoidal
// equation directly from the preceding grid, without device stamps.
fn buck_freewheel_extinction(i: f64, vout: f64, h: f64) -> (f64, f64) {
    let (r, esr, l, c) = (1000., 1e-6, 1e-3, 1e-6);
    let u = vout - esr * (i - vout / r);
    let gain = r / (r + esr);
    let (a, b, c1, d) = (-gain * esr / l, -gain / l, gain / c, -1. / ((r + esr) * c));
    let state = |tau: f64| {
        let k = tau * 0.5;
        let x = i + k * (a * i + b * u);
        let y = u + k * (c1 * i + d * u);
        let det = (1. - k * a) * (1. - k * d) - k * k * b * c1;
        (
            ((1. - k * d) * x + k * b * y) / det,
            (k * c1 * x + (1. - k * a) * y) / det,
        )
    };
    assert!(i > 0. && state(h).0 <= 0.);
    let (mut lo, mut hi) = (0., h);
    for _ in 0..64 {
        let middle = 0.5 * (lo + hi);
        if state(middle).0 > 0. {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    (hi, gain * state(hi).1)
}

#[test]
fn trapezoidal_buck_extinctions_restart_at_fixed_storage() {
    let (supply, inductance, load, capacitance, step) = (5.0, 1e-3, 1000.0, 1e-6, 100e-9);
    let leak = supply / SWITCH_OFF_OHMS;
    let time_limit = NATURAL_TIME_FRACTION * step;
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    for part in ["D1", "Q1", "L1"] {
        input["parts"][part]["record"] = json!({"current":true,"voltage":true});
    }
    input["simulation"]["stopTime_s"] = json!(455e-6);
    let wave = default_wave(Trapezoidal, &input);
    let [di, dv, li, lv, mi, mv, vo] =
        ["D1_A", "D1_V", "L1_A", "L1_V", "Q1_A", "Q1_V", "VC_V"].map(|s| channel(&wave, s));
    let output_peak = peak(&wave, vo);
    let rows: Vec<_> = wave.rows().collect();
    let mut rest = false;
    let mut body = false;
    for index in 1..rows.len() - 1 {
        let (l, r, after) = (rows[index - 1], rows[index], rows[index + 1]);
        if !junction_conducts(l[dv], l[di]) || junction_conducts(r[dv], r[di]) {
            continue;
        }
        println!(
            "diode extinction {} us, output {} V, right vSW {}",
            l[0] * 1e6,
            r[vo],
            -r[dv]
        );
        let prior = *rows[..index - 1]
            .iter()
            .rev()
            .find(|row| row[0] < l[0])
            .unwrap();
        let (tau, reference_v) = buck_freewheel_extinction(prior[li], prior[vo], step);
        close(l[0], prior[0] + tau, time_limit);
        // The open switch leaks into the node, so the junction current
        // reaches zero while the inductor still carries that leakage. At
        // the freewheel slope Vout / L that delays the root by leak L / Vout,
        // and the output, discharging at Vout / (R C), by leak L / (R C).
        close(
            l[vo],
            reference_v,
            2.0 * leak * inductance / (load * capacitance),
        );
        close(l[li], 0.0, 2.0 * leak);
        close(r[li], 0.0, 2.0 * leak);
        // The junction voltages settle by the first grid after the event.
        let grid = *rows[index..]
            .iter()
            .find(|row| row[0] > r[0] && ((row[0] / step).round() * step - row[0]).abs() <= 1e-15)
            .unwrap();
        if r[vo] > 5.0 {
            assert!(junction_conducts(grid[mv], grid[mi]));
            assert!(r[lv] < 0. && after[li] < 0.);
            body = true;
        } else if (450e-6..455e-6).contains(&r[0]) {
            close(r[0], 454.185540e-6, time_limit);
            close(r[vo], 4.880788, 1e-3 * output_peak);
            // Up to that grid, BE moves the inductor current from one
            // leakage to the opposite one; L di/dt is the node's remaining
            // distance from the output.
            let settle = 2.0 * inductance * 2.0 * leak / (grid[0] - r[0]);
            close(-grid[dv], grid[vo], settle);
            close(grid[lv], 0., settle);
            assert!(
                rows.iter()
                    .filter(|x| x[0] >= r[0])
                    .all(|x| x[li].abs() <= 2.0 * leak)
            );
            rest = true;
        }
    }
    assert!(rest && body);
}

#[test]
fn trapezoidal_buck_extinctions_restart_audit() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    for part in ["D1", "Q1", "L1"] {
        input["parts"][part]["record"] = json!({"current":true,"voltage":true});
    }
    input["simulation"]["stopTime_s"] = json!(455e-6);
    let (wave, audit) = measure(Trapezoidal, "buck extinction", &input);
    let rows = audit.event_step_residual.as_ref().unwrap();
    assert_eq!(rows.natural.violations, 0);
    assert_eq!(rows.natural.rows.unmeasured_rows, 0);
    assert!(rows.natural.rows.evaluated_rows > 0);
    assert!(rows.natural.rows.maximum.as_ref().unwrap().eta <= 1e-12);
    assert!(audit.commutation.reduced_roots > 0);
    let [di, dv, li, lv, mv, vo] =
        ["D1_A", "D1_V", "L1_A", "L1_V", "Q1_V", "VC_V"].map(|s| channel(&wave, s));
    println!("unresolved {:?}", audit.commutation.unresolved_intervals);
    let rows: Vec<_> = wave.rows().collect();
    let mut rest = false;
    let mut body = false;
    for (index, w) in rows.windows(3).enumerate() {
        let (l, r, after) = (w[0], w[1], w[2]);
        if l[0] != r[0] || l[dv] != 0.0 || l[di] != 0.0 || r[dv] >= 0.0 {
            continue;
        }
        println!(
            "diode extinction {} us, output {} V, right vSW {}",
            l[0] * 1e6,
            r[vo],
            -r[dv]
        );
        let prior = rows[index - 1];
        let (tau, reference_v) = buck_freewheel_extinction(prior[li], prior[vo], 100e-9);
        close(l[0], prior[0] + tau, 1e-12);
        close(l[vo], reference_v, 1e-9);
        close(l[li], 0.0, 0.0);
        close(r[li], 0.0, 0.0);
        if r[vo] > 5.0 {
            close(r[mv], 0.0, 1e-12);
            assert!(r[lv] < 0. && after[li] < 0.);
            body = true;
        } else if (450e-6..455e-6).contains(&r[0]) {
            close(r[0], 454.185540e-6, 1e-12);
            close(r[vo], 4.880788, 1e-6);
            close(-r[dv], r[vo], 1e-12);
            close(r[lv], 0., 1e-12);
            assert!(rows.iter().filter(|x| x[0] >= r[0]).all(|x| x[li] == 0.));
            rest = true;
        }
    }
    assert!(rest && body);
    assert!(audit.commutation.unresolved_intervals.is_empty());
}
#[test]
fn trapezoidal_interleaved_restarts_survive_full_renaming() {
    for (phases, stop) in [(2, 4e-4), (4, 2e-4)] {
        let input = interleaved_buck(phases, stop);
        let labels: Vec<_> = input["parts"]
            .as_object()
            .unwrap()
            .keys()
            .enumerate()
            .map(|(j, s)| {
                (
                    s.as_str(),
                    format!("{}{s}", if j % 2 == 0 { "Z" } else { "A" }),
                )
            })
            .collect();
        let names: Vec<_> = labels.iter().map(|(a, b)| (*a, b.as_str())).collect();
        let a = default_wave(Trapezoidal, &input);
        let b = default_wave(Trapezoidal, &renamed(&input, &names));
        let ids: Vec<_> = a.channels()[1..]
            .iter()
            .map(|c| {
                let (id, unit) = c.name.rsplit_once('_').unwrap();
                let renamed = names.iter().find(|(s, _)| *s == id).unwrap().1;
                channel(&b, &format!("{renamed}_{unit}"))
            })
            .collect();
        // Renaming reorders the unknowns, so rounding differs. Bound each
        // channel by one tenth of the product accuracy target of its peak.
        let limits: Vec<_> = (1..a.channels().len())
            .map(|column| 1e-3 * peak(&a, column))
            .collect();
        let (mut dt, mut dy) = (0f64, 0f64);
        let source: Vec<_> = a.rows().collect();
        let renamed: Vec<_> = b.rows().collect();
        let same_time = |a: &&[f64], b: &&[f64]| a[0] == b[0];
        let mut groups = renamed.chunk_by(same_time);
        for x in source.chunk_by(same_time) {
            let y = groups.next().expect("missing recorded boundary");
            dt = dt.max((x[0][0] - y[0][0]).abs());
            for (left, right) in [(x[0], y[0]), (*x.last().unwrap(), *y.last().unwrap())] {
                for (i, &j) in ids.iter().enumerate() {
                    let delta = (left[i + 1] - right[j]).abs();
                    dy = dy.max(delta / limits[i]);
                    close(left[i + 1], right[j], limits[i]);
                }
            }
        }
        assert!(groups.next().is_none());
        println!("interleaved {phases} phases time delta={dt:e} max channel delta/limit={dy:e}");
        assert_eq!(a.rows().last().unwrap()[0], stop);
        assert!(dt <= 1e-12, "{dt:e}");
    }
}

#[test]
fn trapezoidal_interleaved_restarts_audit_full_renaming() {
    for (phases, stop) in [(2, 4e-4), (4, 2e-4)] {
        let input = interleaved_buck(phases, stop);
        let labels: Vec<_> = input["parts"]
            .as_object()
            .unwrap()
            .keys()
            .enumerate()
            .map(|(j, s)| {
                (
                    s.as_str(),
                    format!("{}{s}", if j % 2 == 0 { "Z" } else { "A" }),
                )
            })
            .collect();
        let names: Vec<_> = labels.iter().map(|(a, b)| (*a, b.as_str())).collect();
        let (a, aa) = measure(Trapezoidal, "interleaved", &input);
        let (b, ba) = measure(Trapezoidal, "renamed interleaved", &renamed(&input, &names));
        assert!(
            aa.commutation.unresolved_intervals.is_empty(),
            "{:?}",
            aa.commutation.unresolved_intervals
        );
        assert!(ba.commutation.unresolved_intervals.is_empty());
        assert_eq!(aa.commutation.natural_events, ba.commutation.natural_events);
        if phases == 2 {
            assert!(aa.commutation.reduced_roots > 0);
            assert!(ba.commutation.reduced_roots > 0);
        }
        let ids: Vec<_> = a.channels()[1..]
            .iter()
            .map(|c| {
                let (id, unit) = c.name.rsplit_once('_').unwrap();
                let renamed = names.iter().find(|(s, _)| *s == id).unwrap().1;
                channel(&b, &format!("{renamed}_{unit}"))
            })
            .collect();
        let (mut dt, mut dy) = (0f64, 0f64);
        let source: Vec<_> = a.rows().collect();
        let renamed: Vec<_> = b.rows().collect();
        let same_time = |a: &&[f64], b: &&[f64]| a[0] == b[0];
        let mut groups = renamed.chunk_by(same_time);
        for x in source.chunk_by(same_time) {
            let y = groups.next().expect("missing recorded boundary");
            dt = dt.max((x[0][0] - y[0][0]).abs());
            for (left, right) in [(x[0], y[0]), (*x.last().unwrap(), *y.last().unwrap())] {
                for (i, &j) in ids.iter().enumerate() {
                    dy = dy.max((left[i + 1] - right[j]).abs());
                }
            }
        }
        assert!(groups.next().is_none());
        println!(
            "interleaved {phases} phases events={} time delta={dt:e} max channel delta={dy:e}",
            aa.commutation.natural_events
        );
        assert_eq!(a.rows().last().unwrap()[0], stop);
        assert!(dt <= 1e-12 && dy <= 1e-9, "{dt:e}, {dy:e}");
    }
}

fn add_third_harmonic(input: &mut Value) {
    input["parts"]["H"] =
        json!({"type":"sine","parameters":{"frequency_Hz":150,"amplitude_V":3.25}});
    input["nets"]["source"] = json!(["S.p", "H.n"]);
    input["nets"]["line"] = json!(["H.p", "D.a"]);
}

// Closed form on each side: v/R + C v' during conduction, exponential
// discharge from the last crest until the rising line catches the capacitor.
#[test]
fn half_wave_charge_and_extinctions_match_the_continuous_reference() {
    for harmonic in [false, true] {
        let mut input = half_wave(0.);
        let step = input["simulation"]["timeStep_s"].as_f64().unwrap();
        let time_limit = NATURAL_TIME_FRACTION * step;
        let stop = if harmonic { 0.025 } else { 0.2 };
        input["simulation"]["stopTime_s"] = json!(stop);
        input["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
        if harmonic {
            add_third_harmonic(&mut input);
        }
        let wave = default_wave(Trapezoidal, &input);
        let [u, i, di, dv] = ["C_V", "C_A", "D_A", "D_V"].map(|s| channel(&wave, s));
        let source = |t: f64| {
            325. * (TAU * 50. * t).sin()
                + if harmonic {
                    3.25 * (TAU * 150. * t).sin()
                } else {
                    0.
                }
        };
        let slope = |t: f64| {
            325. * TAU * 50. * (TAU * 50. * t).cos()
                + if harmonic {
                    3.25 * TAU * 150. * (TAU * 150. * t).cos()
                } else {
                    0.
                }
        };
        let root = |mut a: f64, mut b: f64, fun: &dyn Fn(f64) -> f64| {
            for _ in 0..60 {
                let t = (a + b) / 2.;
                if fun(t) > 0. { a = t } else { b = t }
            }
            (a + b) / 2.
        };
        let off = root(0.005, 0.006, &|t| source(t) / 100. + 0.00047 * slope(t));
        let discharge = |t: f64| source(off) * (-(t - off) / 0.047).exp();
        let on = root(0.020, 0.025, &|t| discharge(t) - source(t));
        if harmonic {
            close(off, 0.005233990793, 0.5e-12);
            close(on, 0.022371236061, 0.5e-12);
        }
        let rows: Vec<_> = wave.rows().collect();
        let conducts = |row: &[f64]| junction_conducts(row[dv], row[di]);
        // Junction state changes after the start-up turn-on at t = 0.
        let events: Vec<f64> = rows
            .windows(2)
            .filter(|r| r[1][0] > time_limit && conducts(r[0]) != conducts(r[1]))
            .map(|r| r[1][0])
            .collect();
        assert_eq!(events.len(), if harmonic { 2 } else { 19 });
        let (current_peak, voltage_peak) = (peak(&wave, di), peak(&wave, dv));
        for r in rows
            .windows(2)
            .filter(|r| r[0][0] == r[1][0] && r[0][0] > time_limit)
        {
            close(r[0][u], r[1][u], 1e-12);
            close(r[0][dv], 0., 1e-3 * voltage_peak);
            close(r[0][di], 0., 1e-3 * current_peak);
        }
        for (k, &t) in events.iter().enumerate() {
            let reference = (k / 2) as f64 * 0.020 + if k % 2 == 0 { off } else { on };
            // The finite junctions and the discretization move the event
            // against the ideal continuous solution by up to one step.
            close(t, reference, step);
        }
        if harmonic {
            let mut sparse = renamed(&input, &[("C", "ZC"), ("H", "AA"), ("D", "ZD")]);
            sparse["simulation"]["outputStep_s"] = json!(10e-6);
            let other = default_wave(Trapezoidal, &sparse);
            let cols = ["ZC_V", "ZC_A", "ZD_A", "ZD_V"].map(|name| channel(&other, name));
            let mut cursor = 0;
            for p in other.rows() {
                while rows[cursor][0] + 1e-15 < p[0] {
                    cursor += 1;
                }
                // Sparse recording can keep only the right side of a boundary.
                let end = rows[cursor..].partition_point(|r| r[0] <= p[0] + 1e-15);
                assert!(rows[cursor..cursor + end].iter().any(|r| {
                    [u, i, di, dv]
                        .into_iter()
                        .zip(cols)
                        .all(|(a, b)| (r[a] - p[b]).abs() <= 1e-9 * r[a].abs().max(p[b].abs()))
                }));
            }
        } else {
            let be = default_wave(BackwardEuler, &input);
            let j = channel(&be, "D_A");
            let v = channel(&be, "C_V");
            let be_voltage = channel(&be, "D_V");
            let be_events = be
                .rows()
                .zip(be.rows().skip(1))
                .filter(|(a, b)| {
                    b[0] > time_limit
                        && junction_conducts(a[be_voltage], a[j])
                            != junction_conducts(b[be_voltage], b[j])
                })
                .count();
            assert_eq!(be_events, 19);
            let physical = |t: f64| {
                let elapsed = (t - off).rem_euclid(0.020);
                if t < off || elapsed >= on - off {
                    (source(t), source(t) / 100. + 0.00047 * slope(t))
                } else {
                    (discharge(off + elapsed), 0.)
                }
            };
            // Compare integral observables, including the effect of BE's
            // discrete extinction on the following capacitor discharge.
            let metrics = |points: &[(f64, f64, f64)]| {
                let mut mean = 0.;
                let mut rms = 0.;
                let mut peak = 0f64;
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for r in points.windows(2) {
                    let h = r[1].0 - r[0].0;
                    mean += h * 0.5 * (r[0].2 + r[1].2);
                    rms += h * 0.5 * (r[0].2.powi(2) + r[1].2.powi(2));
                    peak = peak.max(r[0].2);
                    if r[1].0 >= stop - 0.020 {
                        lo = lo.min(r[1].1);
                        hi = hi.max(r[1].1);
                    }
                }
                [mean / stop, (rms / stop).sqrt(), peak, hi - lo]
            };
            let reference: Vec<_> = (0..=200000)
                .map(|k| {
                    let t = k as f64 * 1e-6;
                    let (v, i) = physical(t);
                    (t, v, i)
                })
                .collect();
            for (actual, truth) in
                metrics(&be.rows().map(|r| (r[0], r[v], r[j])).collect::<Vec<_>>())
                    .into_iter()
                    .zip(metrics(&reference))
            {
                close(actual, truth, 0.01 * truth);
            }
        }
        // The reverse junction leaks at most the source amplitude plus the
        // stored voltage through Roff into the capacitor for one period.
        let discharge_limit = 2.0 * (2.0 * 325.0 / SWITCH_OFF_OHMS) * 0.020 / 0.00047;
        let (mut charge_error, mut discharge_error) = (0f64, 0f64);
        for (k, r) in rows.iter().enumerate() {
            if r[0] <= time_limit {
                // #536: t = 0 행의 커패시터 전류는 0 A로 기록된다. The
                // start-up turn-on is localized within the event budget.
                close(r[u], source(r[0]), slope(0.0) * time_limit);
                continue;
            }
            if conducts(r) {
                close(r[u], source(r[0]), 2.0 * r[di].abs() * SWITCH_ON_OHMS);
                // At the reconduction instant the capacitor still carries
                // its discharge current; the junction takes over within
                // C Ron. Check the charge current from the first grid on.
                if rows[k - 1][0] == r[0] {
                    continue;
                }
                charge_error = charge_error.max((r[i] - 0.00047 * slope(r[0])).abs());
            } else {
                close(r[i], -r[u] / 100., 2.0 * r[dv].abs() / SWITCH_OFF_OHMS);
                let since = (r[0] - off + 1e-12).rem_euclid(0.020) - 1e-12;
                discharge_error = discharge_error.max((r[u] - discharge(off + since)).abs());
            }
        }
        println!(
            "harmonic={harmonic}: charge current error={charge_error:e} A, discharge error={discharge_error:e} V (limit {discharge_limit:e} V)"
        );
        close(discharge_error, 0.0, discharge_limit);
        close(charge_error, 0.0, 1e-3 * peak(&wave, i));
    }
}

#[test]
fn half_wave_charge_and_extinctions_audit() {
    for harmonic in [false, true] {
        let mut input = half_wave(0.);
        let stop = if harmonic { 0.025 } else { 0.2 };
        input["simulation"]["stopTime_s"] = json!(stop);
        input["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
        if harmonic {
            add_third_harmonic(&mut input);
        }
        let (wave, audit) = measure(Trapezoidal, "half-wave charge", &input);
        let c = &audit.commutation;
        assert!(
            c.unresolved_intervals.is_empty(),
            "{:?}",
            c.unresolved_intervals
        );
        assert_eq!(c.natural_events, if harmonic { 2 } else { 19 });
        if !harmonic {
            // The differentiated KVL row is fixed during each conducting
            // segment. Only distinct binary64 grid widths need factors.
            assert!(audit.work_counters.factor_misses_fixed_h < 128);
        }
        let [u, i, di, dv] = ["C_V", "C_A", "D_A", "D_V"].map(|s| channel(&wave, s));
        let source = |t: f64| {
            325. * (TAU * 50. * t).sin()
                + if harmonic {
                    3.25 * (TAU * 150. * t).sin()
                } else {
                    0.
                }
        };
        let slope = |t: f64| {
            325. * TAU * 50. * (TAU * 50. * t).cos()
                + if harmonic {
                    3.25 * TAU * 150. * (TAU * 150. * t).cos()
                } else {
                    0.
                }
        };
        let root = |mut a: f64, mut b: f64, fun: &dyn Fn(f64) -> f64| {
            for _ in 0..60 {
                let t = (a + b) / 2.;
                if fun(t) > 0. { a = t } else { b = t }
            }
            (a + b) / 2.
        };
        let off = root(0.005, 0.006, &|t| source(t) / 100. + 0.00047 * slope(t));
        let discharge = |t: f64| source(off) * (-(t - off) / 0.047).exp();
        let on = root(0.020, 0.025, &|t| discharge(t) - source(t));
        if harmonic {
            close(off, 0.005233990793, 0.5e-12);
            close(on, 0.022371236061, 0.5e-12);
        }
        let rows: Vec<_> = wave.rows().collect();
        let mut events = vec![];
        let energy = &audit.energy;
        let quadrature = |power: &dyn Fn(&[f64]) -> f64| {
            rows.windows(2)
                .map(|pair| (pair[1][0] - pair[0][0]) * 0.5 * (power(pair[0]) + power(pair[1])))
                .sum::<f64>()
        };
        let stored = 0.5 * 0.00047 * rows.last().unwrap()[u].powi(2);
        let work = quadrature(&|r| source(r[0]) * r[di]);
        let loss = quadrature(&|r| r[u].powi(2) / 100.);
        close(energy.stored_energy_change.value.unwrap(), stored, 1e-10);
        close(energy.supplied_work.value.unwrap(), work, 1e-10);
        close(
            energy.continuous_residual.value.unwrap(),
            stored + loss - work,
            2e-10,
        );
        for r in rows.windows(2).filter(|r| r[0][0] == r[1][0]) {
            close(r[0][u], r[1][u], 1e-12);
            close(r[0][dv], 0., 1e-13);
            close(r[0][di], 0., 1e-13);
            events.push(r[0][0]);
        }
        assert_eq!(events.len(), c.natural_events as usize, "{events:?}");
        for (k, &t) in events.iter().enumerate() {
            let reference = (k / 2) as f64 * 0.020 + if k % 2 == 0 { off } else { on };
            // h=1 us gives a sub-ps trapezoidal RC discharge timing error.
            close(t, reference, 1e-12);
        }
        if harmonic {
            let mut sparse = renamed(&input, &[("C", "ZC"), ("H", "AA"), ("D", "ZD")]);
            sparse["simulation"]["outputStep_s"] = json!(10e-6);
            let (other, stats) = measure(Trapezoidal, "harmonic half-wave / sparse", &sparse);
            assert_eq!(stats.commutation.natural_events, c.natural_events);
            assert!(stats.commutation.unresolved_intervals.is_empty());
            let cols = ["ZC_V", "ZC_A", "ZD_A", "ZD_V"].map(|name| channel(&other, name));
            let mut cursor = 0;
            for p in other.rows() {
                while rows[cursor][0] + 1e-15 < p[0] {
                    cursor += 1;
                }
                // Sparse recording can keep only the right side of a boundary.
                let end = rows[cursor..].partition_point(|r| r[0] <= p[0] + 1e-15);
                assert!(rows[cursor..cursor + end].iter().any(|r| {
                    [u, i, di, dv]
                        .into_iter()
                        .zip(cols)
                        .all(|(a, b)| (r[a] - p[b]).abs() < 5e-11)
                }));
            }
        } else {
            let (be, be_audit) = measure(BackwardEuler, "half-wave / BE reference", &input);
            assert_eq!(be_audit.commutation.natural_events, 19);
            assert!(be_audit.commutation.unresolved_intervals.is_empty());
            let j = channel(&be, "D_A");
            let v = channel(&be, "C_V");
            let physical = |t: f64| {
                let elapsed = (t - off).rem_euclid(0.020);
                if t < off || elapsed >= on - off {
                    (source(t), source(t) / 100. + 0.00047 * slope(t))
                } else {
                    (discharge(off + elapsed), 0.)
                }
            };
            // Compare integral observables, including the effect of BE's
            // discrete extinction on the following capacitor discharge.
            let metrics = |points: &[(f64, f64, f64)]| {
                let mut mean = 0.;
                let mut rms = 0.;
                let mut peak = 0f64;
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for r in points.windows(2) {
                    let h = r[1].0 - r[0].0;
                    mean += h * 0.5 * (r[0].2 + r[1].2);
                    rms += h * 0.5 * (r[0].2.powi(2) + r[1].2.powi(2));
                    peak = peak.max(r[0].2);
                    if r[1].0 >= stop - 0.020 {
                        lo = lo.min(r[1].1);
                        hi = hi.max(r[1].1);
                    }
                }
                [mean / stop, (rms / stop).sqrt(), peak, hi - lo]
            };
            let reference: Vec<_> = (0..=200000)
                .map(|k| {
                    let t = k as f64 * 1e-6;
                    let (v, i) = physical(t);
                    (t, v, i)
                })
                .collect();
            for (actual, truth) in
                metrics(&be.rows().map(|r| (r[0], r[v], r[j])).collect::<Vec<_>>())
                    .into_iter()
                    .zip(metrics(&reference))
            {
                close(actual, truth, 0.01 * truth);
            }
        }
        for r in rows {
            if r[di] > 0. {
                close(r[u], source(r[0]), 3e-11);
                close(r[i], 0.00047 * slope(r[0]), 3e-11);
            } else {
                close(r[i], -r[u] / 100., 2e-12);
                let since = (r[0] - off + 1e-12).rem_euclid(0.020) - 1e-12;
                close(r[u], discharge(off + since), 1e-8);
            }
        }
    }
}

#[test]
fn series_and_parallel_capacitors_keep_individual_charges() {
    for series in [true, false] {
        let mut input = half_wave(0.);
        input["simulation"] = json!({"timeStep_s":0.0001,"stopTime_s":0.025});
        input["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
        input["parts"]["C"]["parameters"]["capacitance_F"] =
            json!(if series { 0.00094 } else { 0.00017 });
        input["parts"]["B"] = input["parts"]["C"].clone();
        if series {
            input["nets"]["gnd"] = json!(["G.ref", "S.n", "R.n", "B.n"]);
            input["nets"]["mid"] = json!(["C.n", "B.p"]);
        } else {
            input["parts"]["B"]["parameters"]["capacitance_F"] = json!(0.00030);
            input["nets"]["gnd"]
                .as_array_mut()
                .unwrap()
                .push(json!("B.n"));
            input["nets"]["load"]
                .as_array_mut()
                .unwrap()
                .push(json!("B.p"));
        }
        for names in [&[][..], &[("C", "A"), ("B", "Z")][..]] {
            let (wave, audit) = measure(Trapezoidal, "split capacitor", &renamed(&input, names));
            let [c, b] = if names.is_empty() {
                ["C", "B"]
            } else {
                ["A", "Z"]
            };
            let [u1, u2, i1, i2] = [
                format!("{c}_V"),
                format!("{b}_V"),
                format!("{c}_A"),
                format!("{b}_A"),
            ]
            .map(|s| channel(&wave, &s));
            assert!(audit.commutation.unresolved_intervals.is_empty());
            assert_eq!(audit.commutation.natural_events, 2);
            let diode = channel(&wave, "D_A");
            for r in wave.rows() {
                let v = 325. * (TAU * 50. * r[0]).sin();
                let rate = if r[diode] > 0. {
                    close(r[u1], if series { v / 2. } else { v }, 2e-12);
                    325. * TAU * 50. * (TAU * 50. * r[0]).cos()
                } else {
                    -(if series { 2. * r[u1] } else { r[u1] }) / 0.047
                };
                close(r[u2], r[u1], 2e-12);
                close(r[i1], rate * if series { 0.00047 } else { 0.00017 }, 2e-12);
                close(r[i2], rate * if series { 0.00047 } else { 0.00030 }, 2e-12);
            }
        }
    }
}

#[test]
fn capacitor_bridge_certifies_the_grid_coincident_line_zeros() {
    let mut input = capacitor_bridge();
    input["simulation"]["stopTime_s"] = json!(0.2);
    input["parts"]["D3"]["record"] = json!({"voltage":true,"current":true});
    input["parts"]["CB"]["record"] = json!({"voltage":true,"current":true});
    let wave = default_wave(Trapezoidal, &input);
    let rows: Vec<_> = wave.rows().collect();
    let vc = channel(&wave, "CB_V");
    // Full-wave rectification leaves a scalar Lipschitz ODE, including
    // across rail commutations. RK4 below uses only the independent equation.
    let rate = |t: f64, u: f64| {
        ((325. * (TAU * 50. * t).sin().abs() - u).max(0.) / 0.5 - u / 100.) / 0.00047
    };
    let mut u = 0.;
    let mut worst = 0f64;
    for pair in rows.windows(2) {
        let h = (pair[1][0] - pair[0][0]) / 32.;
        for j in 0..32 {
            let t = pair[0][0] + f64::from(j) * h;
            let k1 = rate(t, u);
            let k2 = rate(t + h / 2., u + h * k1 / 2.);
            let k3 = rate(t + h / 2., u + h * k2 / 2.);
            let k4 = rate(t + h, u + h * k3);
            u += h * (k1 + 2. * k2 + 2. * k3 + k4) / 6.;
        }
        worst = worst.max((u - pair[1][vc]).abs());
    }
    let limit = 1e-3 * peak(&wave, vc);
    println!("bridge capacitor maximum error {worst} V, limit {limit} V");
    assert!(worst < limit, "bridge capacitor maximum error {worst} V");
    let [v3, v4] = ["D3_V", "D4_V"].map(|name| channel(&wave, name));
    for k in 1..=20 {
        let zero = k as f64 / 100.;
        let at = rows
            .iter()
            .position(|r| (r[0] - zero).abs() < 1e-12)
            .unwrap();
        let direction = if k % 2 == 0 { 1. } else { -1. };
        assert!((rows[at - 1][v4] - rows[at - 1][v3]) * direction < 0.);
        let mut next = at;
        while next < rows.len() && (rows[next][0] - zero).abs() < 1e-12 {
            next += 1;
        }
        if k < 20 {
            assert!((rows[next][v4] - rows[next][v3]) * direction > 0.);
        }
    }
}

#[test]
fn capacitor_bridge_grid_coincident_line_zeros_audit() {
    let mut input = capacitor_bridge();
    input["simulation"]["stopTime_s"] = json!(0.2);
    input["parts"]["D3"]["record"] = json!({"voltage":true,"current":true});
    input["parts"]["CB"]["record"] = json!({"voltage":true,"current":true});
    let (wave, audit) = measure(Trapezoidal, "capacitor bridge grid zeros", &input);
    use litzsim_core::solver::TieCut;
    // The structural path must run in both stages. Conservation and the
    // recorded rail swap below still hold when event steps are delegated.
    assert!(audit.mode_search.positive_step.tie_cut[&TieCut::Certified] > 15_000);
    assert!(audit.commutation.work.tie_cut[&TieCut::Certified] > 15_000);
    assert!(audit.mode_search.positive_step.tie_cut[&TieCut::EventHistory] > 0);
    let c = audit.commutation;
    assert!(c.unresolved_intervals.is_empty());
    // 20 extinctions, 19 subsequent charging pulses, and 20 half-turns
    // (the last half-turn is the stop boundary).
    assert_eq!(c.natural_events, 59);
    // The 39 charging onsets and extinctions use the reduced interval
    // certificate followed by exact restart. The 20 grid-coincident line
    // crossings still require exact isolation at the plan boundary.
    assert_eq!(c.reduced_roots, 39);
    assert_eq!(c.work.root_delegations.values().sum::<u64>(), 20);
    assert!(audit.work_counters.root_rational_bisections <= 100);
    let rows: Vec<_> = wave.rows().collect();
    let vc = channel(&wave, "CB_V");
    // Full-wave rectification leaves a scalar Lipschitz ODE, including
    // across rail commutations. RK4 below uses only the independent equation.
    let rate = |t: f64, u: f64| {
        ((325. * (TAU * 50. * t).sin().abs() - u).max(0.) / 0.5 - u / 100.) / 0.00047
    };
    let mut u = 0.;
    let mut worst = 0f64;
    for pair in rows.windows(2) {
        let h = (pair[1][0] - pair[0][0]) / 32.;
        for j in 0..32 {
            let t = pair[0][0] + f64::from(j) * h;
            let k1 = rate(t, u);
            let k2 = rate(t + h / 2., u + h * k1 / 2.);
            let k3 = rate(t + h / 2., u + h * k2 / 2.);
            let k4 = rate(t + h, u + h * k3);
            u += h * (k1 + 2. * k2 + 2. * k3 + k4) / 6.;
        }
        worst = worst.max((u - pair[1][vc]).abs());
    }
    assert!(worst < 0.01, "bridge capacitor maximum error {worst} V");
    let [v3, v4, i3, i4] = ["D3_V", "D4_V", "D3_A", "D4_A"].map(|name| channel(&wave, name));
    for k in 1..=20 {
        let zero = k as f64 / 100.;
        let at = rows
            .iter()
            .position(|r| (r[0] - zero).abs() < 1e-12)
            .unwrap();
        let direction = if k % 2 == 0 { 1. } else { -1. };
        assert!((rows[at - 1][v4] - rows[at - 1][v3]) * direction < 0.);
        let mut next = at;
        while next < rows.len() && (rows[next][0] - zero).abs() < 1e-12 {
            let r = rows[next];
            assert_eq!((r[v3], r[v4], r[i3], r[i4]), (0., 0., 0., 0.));
            next += 1;
        }
        if k < 20 {
            assert!((rows[next][v4] - rows[next][v3]) * direction > 0.);
        }
    }
}

#[test]
fn voltage_clamp_keeps_rail_charge_and_releases_into_the_rc_load() {
    let d: Value = serde_json::from_str(include_str!("dependent-clamp.litzsim")).unwrap();
    let (capacitance, series, amplitude, frequency) = (1e-7, 100., 5., 1000.);
    let w = default_wave(Trapezoidal, &d);
    let [u, i, up, down, up_v, down_v] =
        ["C_V", "C_A", "D_A", "E_A", "D_V", "E_V"].map(|s| channel(&w, s));
    let rows: Vec<_> = w.rows().collect();
    // While clamped the capacitor sits at the rail plus the junction drop,
    // so it carries C Ron dI/dt with the junction current slope at most
    // that of the 5 V, 1 kHz source over 100 ohm.
    let clamped_limit = 2.0 * capacitance * SWITCH_ON_OHMS * amplitude * TAU * frequency / series;
    let mut onsets = 0;
    for (k, r) in rows.iter().enumerate() {
        let upper = junction_conducts(r[up_v], r[up]);
        let lower = junction_conducts(r[down_v], r[down]);
        if upper || lower {
            let current = if upper { r[up] } else { r[down] };
            close(
                r[u],
                if upper { 2. } else { -2. },
                2.0 * current.abs() * SWITCH_ON_OHMS,
            );
            // At the turn-on instant the capacitor still carries its
            // approach current, which the junction takes over within
            // C Ron. Check the clamp from the first grid sample on.
            if k > 0 && rows[k - 1][0] == r[0] {
                onsets += 1;
                continue;
            }
            close(r[i], 0., clamped_limit);
        } else {
            close(
                r[i],
                (amplitude * (TAU * frequency * r[0]).sin() - r[u]) / series - r[u] / 10000.,
                2.0 * (r[up_v].abs() + r[down_v].abs()) / SWITCH_OFF_OHMS,
            );
        }
    }
    println!("clamp onsets={onsets}, clamped limit={clamped_limit:e} A");
    assert_eq!(onsets, 10);
    for sides in rows.windows(2).filter(|s| s[0][0] == s[1][0]) {
        close(sides[0][u], sides[1][u], 1e-14);
    }
}

#[test]
fn voltage_clamp_rail_charge_audit() {
    let d: Value = serde_json::from_str(include_str!("dependent-clamp.litzsim")).unwrap();
    let (w, a) = measure(Trapezoidal, "voltage clamp", &d);
    let c = &a.commutation;
    println!("clamp counts {:?}", counts(&a));
    assert!(
        c.unresolved_intervals.is_empty(),
        "{:?}",
        c.unresolved_intervals
    );
    assert_eq!(c.natural_events, 20);
    assert_eq!(c.reduced_roots, c.natural_events);
    let [u, i, up, down] = ["C_V", "C_A", "D_A", "E_A"].map(|s| channel(&w, s));
    let rows: Vec<_> = w.rows().collect();
    for r in &rows {
        if r[up] > 0. || r[down] > 0. {
            close(r[u], if r[up] > 0. { 2. } else { -2. }, 1e-14);
            close(r[i], 0., 1e-15);
        } else {
            close(
                r[i],
                (5. * (TAU * 1000. * r[0]).sin() - r[u]) / 100. - r[u] / 10000.,
                1e-14,
            );
        }
    }
    for sides in rows.windows(2).filter(|s| s[0][0] == s[1][0]) {
        close(sides[0][u], sides[1][u], 1e-14);
    }
}

#[test]
fn polynomial_closure_preserves_charge_and_next_history_with_independent_tones() {
    // The diode contact depends on elapsed time alone; the two independent
    // AC loads cannot determine a shared source phase from that equality.
    let mut d = json!({"version":16,"layout":{},"simulation":{"timeStep_s":0.75,"stopTime_s":1.5},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"dc","parameters":{"voltage_V":3,"internalResistance_ohm":0}},
        "K":{"type":"dc","parameters":{"voltage_V":1,"internalResistance_ohm":0}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":1}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":1,"initialVoltage_V":0,"esr_ohm":0},"record":{"voltage":true,"current":true}},
        "D":{"type":"diode","parameters":{},"record":{"voltage":true,"current":true}}},
        "nets":{"g":["G.ref","C.n","V.n","K.n"],"feed":["V.p","R.p"],"v":["R.n","D.a","C.p"],"k":["D.k","K.p"]}});
    for (id, f) in [("A", 1.), ("B", 2.)] {
        d["parts"][id] = json!({"type":"sine","parameters":{"frequency_Hz":f,"amplitude_V":1,"internalResistance_ohm":1}});
        let load = format!("R{id}");
        d["parts"][&load] = json!({"type":"resistor","parameters":{"resistance_ohm":1}});
        d["nets"][id] = json!([format!("{id}.p"), format!("{load}.p")]);
        for name in [id, &load] {
            d["nets"]["g"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{name}.n")));
        }
    }
    let (wave, audit) = measure(Trapezoidal, "voltage clamp with independent tones", &d);
    assert_eq!(audit.commutation.natural_events, 1);
    assert!(audit.commutation.unresolved_intervals.is_empty());
    // u(h) = 3h/(1+h/2) from the accepted 3 A initial derivative.
    let [u, i, j] = ["C_V", "C_A", "D_A"].map(|name| channel(&wave, name));
    let sides: Vec<_> = wave
        .rows()
        .filter(|r| (r[0] - 0.4).abs() <= 0.5e-12)
        .collect();
    assert_eq!(sides.len(), 2);
    assert_eq!(sides[0][u], 1.);
    assert_eq!(sides[0][i], 2.);
    assert_eq!(sides[0][j], 0.);
    for r in wave.rows().skip(2) {
        assert_eq!(r[u], 1.);
        assert_eq!(r[i], 0.);
        assert_eq!(r[j], 2.);
    }
    // Now the second charge is coupled to the first through a resistor.
    // The enclosure alone no longer fixes the independent RC trajectory.
    d["parts"]["E"] = d["parts"]["C"].clone();
    d["parts"]["F"] = d["parts"]["R"].clone();
    d["nets"]["v"].as_array_mut().unwrap().push(json!("F.p"));
    d["nets"]["e"] = json!(["F.n", "E.p"]);
    d["nets"]["g"].as_array_mut().unwrap().push(json!("E.n"));
    let (wave, audit) = measure(
        Trapezoidal,
        "coupled voltage clamp with independent tones",
        &d,
    );
    assert_eq!(audit.commutation.natural_events, 1);
    assert!(audit.commutation.unresolved_intervals.is_empty());
    // Before contact, trapezoidal gives v = h*u/(2+h) and
    // u = h*(6-2*u+v)/2. At u=1 the positive root solves 5*h²+6*h-4=0.
    let h = (116_f64.sqrt() - 6.) / 10.;
    let held = h / (2. + h);
    let [u, v, i, j] = ["C_V", "E_V", "C_A", "D_A"].map(|name| channel(&wave, name));
    let sides: Vec<_> = wave
        .rows()
        .filter(|r| (r[0] - h).abs() <= 0.5e-12)
        .collect();
    assert_eq!(sides.len(), 2);
    for r in &sides {
        assert_eq!(r[u], 1.);
        close(r[v], held, 1e-12);
    }
    close(sides[0][i], 1. + held, 1e-12);
    assert_eq!(sides[1][i], 0.);
    close(sides[1][j], 1. + held, 1e-12);
    let decay = |dt| (1. - dt / 2.) / (1. + dt / 2.);
    let last = wave.rows().last().unwrap();
    assert_eq!(last[0], 1.5);
    assert_eq!(last[u], 1.);
    close(
        last[v],
        1. + (held - 1.) * decay(0.75 - h) * decay(0.75),
        1e-12,
    );
}

#[test]
fn strict_driven_charge_steps_require_no_exact_mode_certification() {
    let mut d = half_wave(0.);
    d["simulation"]["stopTime_s"] = json!(0.001);
    let (_, audit) = measure(Trapezoidal, "strict conducting half-wave", &d);
    let search = &audit.mode_search;
    assert_eq!(search.positive_step.f64_iterations, 1000);
    assert!(audit.work_counters.triangular_substitutions >= 1000);
    assert!(search.positive_step.f64_eliminations <= 32);
    assert!(audit.work_counters.factor_cache_hits >= 1000 - 32);
    assert_eq!(search.positive_step.exact_certifications, 0);
    assert_eq!(search.trial.exact_certifications, 0);
}

#[test]
fn a_full_period_harmonic_step_cannot_silently_keep_conducting() {
    let mut input = half_wave(0.);
    add_third_harmonic(&mut input);
    input["simulation"] = json!({"timeStep_s":0.020,"stopTime_s":0.020});
    input["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    for audit in [true, false] {
        match simulate_for_method(&doc, Trapezoidal, audit, |_| false) {
            Err(e) => assert_eq!(e.code, "insufficientPrecision"),
            Ok((w, _, _, a)) => {
                // v_s/R + C v_s' is negative at 7 ms. Charge can only
                // discharge through R after the first extinction.
                let r = w.rows().last().unwrap();
                assert!((r[channel(&w, "C_V")] - 233.807).abs() < 0.01);
                assert_eq!(r[channel(&w, "D_A")], 0.);
                if let Some(a) = a {
                    assert!(
                        a.commutation.natural_events > 0
                            || !a.commutation.unresolved_intervals.is_empty()
                    );
                }
            }
        }
    }
}

fn signed_tone_half_wave_fixture() -> Value {
    let mut input = half_wave(0.);
    add_third_harmonic(&mut input);
    input["simulation"]["stopTime_s"] = json!(0.025);
    input["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    input
}

fn equivalent_tones(input: &Value, reversed: &[&str]) -> Value {
    let mut equivalent = input.clone();
    for &source in reversed {
        let parameters = &mut equivalent["parts"][source]["parameters"];
        for key in ["amplitude_V", "frequency_Hz"] {
            parameters[key] = json!(-parameters[key].as_f64().unwrap());
        }
    }
    equivalent
}

#[test]
fn equivalent_signed_tones_preserve_the_wave() {
    let input = signed_tone_half_wave_fixture();
    let reference = default_wave(Trapezoidal, &input);
    let recorded: Vec<_> = reference.rows().collect();
    let scales: Vec<_> = (0..reference.channels().len())
        .map(|i| recorded.iter().map(|row| row[i].abs()).fold(0.0, f64::max))
        .collect();
    let same_time = |a: &&[f64], b: &&[f64]| a[0] == b[0];
    for reversed in [&["S", "H"][..], &["S"][..]] {
        let wave = default_wave(Trapezoidal, &equivalent_tones(&input, reversed));
        assert_eq!(wave.channels(), reference.channels());
        let rows: Vec<_> = wave.rows().collect();
        let mut groups = rows.chunk_by(same_time);
        for expected in recorded.chunk_by(same_time) {
            let actual = groups.next().unwrap();
            close(actual[0][0], expected[0][0], 1e-12 * expected[0][0]);
            for (a, b) in [
                (actual[0], expected[0]),
                (*actual.last().unwrap(), *expected.last().unwrap()),
            ] {
                for ((a, b), scale) in a.iter().zip(b).zip(&scales).skip(1) {
                    let magnitude = if *b == 0.0 { *scale } else { b.abs() };
                    close(*a, *b, 1e-12 * magnitude);
                }
            }
        }
        assert!(groups.next().is_none());
        assert_eq!(rows.last().unwrap()[0], 0.025);
    }
}

#[test]
fn equivalent_signed_tones_preserve_the_wave_and_the_coarse_step_diagnostic() {
    let input = signed_tone_half_wave_fixture();
    let (_, audit) = measure(Trapezoidal, "harmonic half-wave", &input);
    assert_eq!(audit.commutation.natural_events, 2);
    assert!(audit.commutation.unresolved_intervals.is_empty());

    for reversed in [&[][..], &["S", "H"][..], &["S"][..]] {
        let mut equivalent = equivalent_tones(&input, reversed);
        if !reversed.is_empty() {
            let (_, audit) = measure(Trapezoidal, "reversed harmonic source", &equivalent);
            assert_eq!(audit.commutation.natural_events, 2);
            assert!(audit.commutation.unresolved_intervals.is_empty());
        }
        equivalent["simulation"] = json!({"timeStep_s":0.020,"stopTime_s":0.020});
        let doc = Document::from_bytes(&serde_json::to_vec(&equivalent).unwrap()).unwrap();
        for audit in [true, false] {
            let result = simulate_for_method(&doc, Trapezoidal, audit, |_| false);
            assert_eq!(result.unwrap_err().code, "insufficientPrecision");
        }
    }
}

fn variable_load_half_wave() -> Value {
    let mut d = half_wave(0.);
    d["simulation"]["stopTime_s"] = json!(0.001);
    d["parts"]["R"] = json!({"type":"variableResistor","parameters":{}});
    d["parts"]["carrier"] = json!({"type":"carrier","parameters":{"waveform":1,"frequency_Hz":50,"amplitude_pp":20,"offset":100,"phase_deg":0}});
    d["nets"]["command"] = json!(["carrier.out", "R.r"]);
    d["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    d
}

#[test]
fn a_strict_variable_load_uses_no_exact_root_solves() {
    let d = variable_load_half_wave();
    let time_limit = NATURAL_TIME_FRACTION * d["simulation"]["timeStep_s"].as_f64().unwrap();
    let w = default_wave(Trapezoidal, &d);
    let [v, i, j] = ["C_V", "C_A", "D_A"].map(|s| channel(&w, s));
    let current_limit = 1e-3 * peak(&w, i);
    let mut worst = 0f64;
    for r in w.rows() {
        let phase = TAU * 50. * r[0];
        if r[0] <= time_limit {
            // #536: t = 0 행의 커패시터 전류는 0 A로 기록된다. The
            // start-up turn-on is localized within the event budget.
            close(r[v], 325. * phase.sin(), 325. * TAU * 50. * time_limit);
            continue;
        }
        close(r[v], 325. * phase.sin(), 2.0 * r[j].abs() * SWITCH_ON_OHMS);
        let expected = 0.00047 * 325. * TAU * 50. * phase.cos();
        worst = worst.max((r[i] - expected).abs());
        close(r[i], expected, current_limit);
        assert!(r[j] > 46.);
    }
    println!("variable load: capacitor current error={worst:e} A, limit={current_limit:e} A");
}

#[test]
fn a_strict_variable_load_audits_exact_root_solves() {
    let mut d = half_wave(0.);
    d["simulation"]["stopTime_s"] = json!(0.001);
    d["parts"]["R"] = json!({"type":"variableResistor","parameters":{}});
    d["parts"]["carrier"] = json!({"type":"carrier","parameters":{"waveform":1,"frequency_Hz":50,"amplitude_pp":20,"offset":100,"phase_deg":0}});
    d["nets"]["command"] = json!(["carrier.out", "R.r"]);
    d["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    let (w, a) = measure(Trapezoidal, "variable-load conducting half-wave", &d);
    assert_eq!(a.commutation.natural_events, 0);
    assert!(a.commutation.unresolved_intervals.is_empty());
    assert_eq!(a.commutation.work.root_search.exact_solves, 0);
    assert_eq!(a.mode_search.positive_step.exact_certifications, 0);
    let [v, i, j] = ["C_V", "C_A", "D_A"].map(|s| channel(&w, s));
    for r in w.rows() {
        let phase = TAU * 50. * r[0];
        close(r[v], 325. * phase.sin(), 1e-12);
        close(r[i], 0.00047 * 325. * TAU * 50. * phase.cos(), 1e-12);
        assert!(r[j] > 46.);
    }
}

#[test]
fn command_cannot_join_unequal_held_voltages() {
    let mut d = rc_step();
    d["parts"].as_object_mut().unwrap().remove("R");
    d["nets"].as_object_mut().unwrap().remove("edge");
    d["nets"]["out"] = json!(["S.n", "C.p"]);
    // With the switch open there is no path to change the stored charge.
    for v in [1., 1f64.next_up()] {
        d["parts"]["C"]["parameters"]["initialVoltage_V"] = json!(v);
        let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
        let run = simulate_for_method(&doc, Trapezoidal, true, |_| false);
        if v == 1. {
            let w = run.unwrap().0;
            assert!(w.rows().all(|r| r[channel(&w, "C_V")] == 1.));
        } else {
            let e = run.unwrap_err();
            assert!(e.message.to_lowercase().contains("voltage"), "{e:?}");
        }
    }
}

fn harmonic_half_wave_with_load_edge() -> Value {
    let mut d = half_wave(0.);
    d["simulation"]["stopTime_s"] = json!(0.00073);
    d["parts"]["T"] = json!({"type":"sine","parameters":{"amplitude_V":3.25,"frequency_Hz":150,"internalResistance_ohm":0}});
    d["nets"]["gnd"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "S.n");
    d["nets"]["gnd"].as_array_mut().unwrap().push(json!("T.n"));
    d["nets"]["mid"] = json!(["T.p", "S.n"]);
    d["parts"]["K"] =
        json!({"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":0.0007135}});
    d["parts"]["X"] = d["parts"]["R"].clone();
    d["nets"]["gnd"].as_array_mut().unwrap().push(json!("K.n"));
    d["nets"]["load"].as_array_mut().unwrap().push(json!("X.p"));
    d["nets"]["edge"] = json!(["X.n", "K.p"]);
    d["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    d
}

#[test]
fn an_independent_command_preserves_the_driven_harmonic_charge() {
    let d = harmonic_half_wave_with_load_edge();
    let time_limit = NATURAL_TIME_FRACTION * d["simulation"]["timeStep_s"].as_f64().unwrap();
    let w = default_wave(Trapezoidal, &d);
    let [u, i, j] = ["C_V", "C_A", "D_A"].map(|s| channel(&w, s));
    let current_limit = 1e-3 * peak(&w, i);
    let rows: Vec<_> = w.rows().collect();
    let mut worst = 0f64;
    for (k, r) in rows.iter().enumerate() {
        let t = TAU * 50. * r[0];
        let voltage = 325. * t.sin() + 3.25 * (3. * t).sin();
        if r[0] <= time_limit {
            // #536: t = 0 행의 커패시터 전류는 0 A로 기록된다. The
            // start-up turn-on is localized within the event budget.
            close(r[u], voltage, (325. + 9.75) * TAU * 50. * time_limit);
            continue;
        }
        close(r[u], voltage, 2.0 * r[j].abs() * SWITCH_ON_OHMS);
        // At the load edge the junction current cannot jump, so the
        // capacitor supplies the new load for C Ron. Check the charge
        // current from the first grid sample after the edge.
        if k > 0 && rows[k - 1][0] == r[0] {
            continue;
        }
        let expected = 0.00047 * TAU * 50. * (325. * t.cos() + 9.75 * (3. * t).cos());
        worst = worst.max((r[i] - expected).abs());
        close(r[i], expected, current_limit);
    }
    println!("load edge: capacitor current error={worst:e} A, limit={current_limit:e} A");
}

#[test]
fn an_independent_command_driven_harmonic_charge_audit() {
    let mut d = half_wave(0.);
    d["simulation"]["stopTime_s"] = json!(0.00073);
    d["parts"]["T"] = json!({"type":"sine","parameters":{"amplitude_V":3.25,"frequency_Hz":150,"internalResistance_ohm":0}});
    d["nets"]["gnd"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "S.n");
    d["nets"]["gnd"].as_array_mut().unwrap().push(json!("T.n"));
    d["nets"]["mid"] = json!(["T.p", "S.n"]);
    d["parts"]["K"] =
        json!({"type":"timedSwitch","parameters":{"initiallyClosed":0,"switchTime_s":0.0007135}});
    d["parts"]["X"] = d["parts"]["R"].clone();
    d["nets"]["gnd"].as_array_mut().unwrap().push(json!("K.n"));
    d["nets"]["load"].as_array_mut().unwrap().push(json!("X.p"));
    d["nets"]["edge"] = json!(["X.n", "K.p"]);
    d["parts"]["C"]["record"] = json!({"voltage":true,"current":true});
    let (w, a) = measure(Trapezoidal, "harmonic charge across load edge", &d);
    let [u, i] = ["C_V", "C_A"].map(|s| channel(&w, s));
    assert_eq!(a.commutation.natural_events, 0);
    assert!(a.commutation.unresolved_intervals.is_empty());
    for r in w.rows() {
        let t = TAU * 50. * r[0];
        close(r[u], 325. * t.sin() + 3.25 * (3. * t).sin(), 1e-12);
        close(
            r[i],
            0.00047 * TAU * 50. * (325. * t.cos() + 9.75 * (3. * t).cos()),
            1e-11,
        );
    }
}

#[test]
fn unequal_parallel_capacitors_keep_the_initial_state_diagnostic() {
    let mut d = half_wave(0.);
    d["parts"]["C"]["parameters"]["initialVoltage_V"] = json!(1.);
    d["parts"]["B"] = d["parts"]["C"].clone();
    d["parts"]["B"]["parameters"]["initialVoltage_V"] = json!(1f64.next_up());
    d["nets"]["load"].as_array_mut().unwrap().push(json!("B.p"));
    d["nets"]["gnd"].as_array_mut().unwrap().push(json!("B.n"));
    let doc = Document::from_bytes(&serde_json::to_vec(&d).unwrap()).unwrap();
    let e = simulate_for_method(&doc, Trapezoidal, false, |_| false).unwrap_err();
    assert!(
        e.message.contains("voltage") || e.message.contains("Voltage"),
        "{e:?}"
    );
}

#[test]
fn a_locked_sinusoid_extinguishes_inside_a_full_period_step() {
    let mut d = half_wave(0.);
    d["simulation"] = json!({"timeStep_s":0.020,"stopTime_s":0.020});
    let (w, a) = measure(Trapezoidal, "coarse source-locked half wave", &d);
    assert!(a.commutation.unresolved_intervals.is_empty());
    assert_eq!(a.commutation.natural_events, 1);
    let event = w.rows().find(|r| r[0] > 0.).unwrap();
    close(event[0], 0.005215248291738566, 1e-12);
}

fn exit_time(start: f64, end: f64, margin: impl Fn(f64) -> f64) -> f64 {
    assert!(margin(start) >= 0.0 && margin(end) < 0.0);
    let (mut lo, mut hi) = (start, end);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if margin(mid) >= 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

#[test]
fn half_wave_with_esr_preserves_the_natural_boundary() {
    let (r, esr, c) = (100.0, 0.05, 470e-6);
    let omega = TAU * 50.0;
    let source = |t: f64| 325.0 * (omega * t).sin();
    let k = 1.0 / (esr * c);
    let particular = |t: f64| {
        325.0 * k * (k * (omega * t).sin() - omega * (omega * t).cos()) / (k * k + omega * omega)
    };
    for h in [20e-6, 10e-6] {
        let mut input: Value =
            serde_json::from_str(include_str!("../../../examples/half-wave.litzsim")).unwrap();
        input["simulation"]["timeStep_s"] = json!(h);
        input["parts"]["C"]["record"]["current"] = json!(true);
        input["parts"]["D"]["record"]["voltage"] = json!(true);
        let (wave, audit) = measure(Trapezoidal, "half-wave with ESR", &input);
        assert!(
            audit.commutation.unresolved_intervals.is_empty(),
            "{:?}",
            audit.commutation.unresolved_intervals
        );
        assert_eq!(audit.commutation.natural_events, 5);
        let [cv, ci, dv, di] = ["C_V", "C_A", "D_V", "D_A"].map(|s| channel(&wave, s));
        let u = |row: &[f64]| row[cv] - esr * row[ci];
        let rows: Vec<_> = wave.rows().collect();
        let pairs: Vec<_> = rows
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[0][0] == pair[1][0] && pair[0][0] > 0.0)
            .collect();
        assert_eq!(pairs.len(), 5);
        let (mut start, mut u_start) = (0.0, 0.0);
        for (j, &(index, pair)) in pairs.iter().enumerate() {
            let on = j % 2 == 0;
            let continuous = |t: f64| {
                if on {
                    particular(t) + (u_start - particular(start)) * (-k * (t - start)).exp()
                } else {
                    u_start * (-(t - start) / ((r + esr) * c)).exp()
                }
            };
            let cycle = (j / 2) as f64 * 0.02;
            let t_ref = if on {
                exit_time(cycle + 0.005, cycle + 0.006, |t| {
                    source(t) / r + (source(t) - continuous(t)) / esr
                })
            } else {
                exit_time(cycle + 0.02, cycle + 0.025, |t| {
                    r * continuous(t) / (r + esr) - source(t)
                })
            };
            let [left, right] = [pair[0], pair[1]];
            let [before, after] = [rows[index - 1], rows[index + 2]];
            let t = left[0];
            assert!(before[0] < t_ref && t_ref < after[0]);
            let discrete = |t: f64| {
                let g = (t - before[0]) / (2.0 * c);
                if on {
                    source(t) / r + (source(t) - u(before) - g * before[ci]) / (esr + g)
                } else {
                    r * u(before) * (r + esr - g) / ((r + esr) * (r + esr + g)) - source(t)
                }
            };
            close(t, exit_time(before[0], after[0], discrete), 1e-12);
            // The exact contact has zero diode current and voltage on both
            // sides. The next interval must use the outgoing capacitor slope.
            for row in [left, right] {
                close(row[di], 0.0, 1e-12);
                close(row[dv], 0.0, 1e-12);
            }
            close(u(left), u(right), 1e-12);
            close(right[ci], -right[cv] / r, 1e-12);
            close(
                u(after) - u(right),
                (after[0] - t) / (2.0 * c) * (right[ci] + after[ci]),
                1e-12,
            );
            let new_u = continuous(t_ref);
            for row in [before, left, right, after] {
                let time = row[0];
                let stored = if time <= t_ref {
                    continuous(time)
                } else if on {
                    new_u * (-(time - t_ref) / ((r + esr) * c)).exp()
                } else {
                    particular(time) + (new_u - particular(t_ref)) * (-k * (time - t_ref)).exp()
                };
                let conducts = if time <= t_ref { on } else { !on };
                let output = if conducts {
                    source(time)
                } else {
                    stored * r / (r + esr)
                };
                close(u(row), stored, 0.01 * 325.0);
                close(row[cv], output, 0.01 * 325.0);
                close(
                    row[di],
                    if conducts {
                        (output - stored) / esr + output / r
                    } else {
                        0.0
                    },
                    0.01 * omega * 325.0 * c,
                );
            }
            if on {
                assert!(before[di] > 0.0 && after[dv] < 0.0);
                assert_eq!(after[di], 0.0);
            } else {
                assert!(before[dv] < 0.0 && after[di] > 0.0);
            }
            (start, u_start) = (t_ref, new_u);
        }
    }
}

#[test]
fn synchronous_buck_diode_handoff_preserves_the_inductor_and_capacitor() {
    let (l, c) = (1.4985507246376809e-5, 10e-6);
    // The open high-side switch leaks the 48 V input into the switch node.
    let leak = 48.0 / SWITCH_OFF_OHMS;
    for (resistance, initial_voltage, expected_events) in [(120.0, 22.0, 2), (240.0, 0.0, 1)] {
        let alpha = 1.0 / (2.0 * resistance * c);
        let omega = (1.0_f64 / (l * c) - alpha * alpha).sqrt();
        // Closed-form output voltage and its derivative for a clamped node.
        let advance = |[i, v]: [f64; 2], drive: f64, dt: f64| {
            let a = v - drive;
            let b = ((i - v / resistance) / c + alpha * a) / omega;
            let (sin, cos) = (omega * dt).sin_cos();
            let decay = (-alpha * dt).exp();
            let offset = a * cos + b * sin;
            let out = drive + decay * offset;
            let slope = decay * (omega * (b * cos - a * sin) - alpha * offset);
            [c * slope + out / resistance, out]
        };
        for h in [100e-9, 50e-9] {
            let mut input: Value =
                serde_json::from_str(include_str!("../../../examples/synchronous-buck.litzsim"))
                    .unwrap();
            input["simulation"]["timeStep_s"] = json!(h);
            input["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(resistance);
            input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(initial_voltage);
            input["parts"]["D1"]["record"] = json!({"current":true,"voltage":true});
            input["parts"]["Q2"]["record"] = json!({"current":true});
            let wave = default_wave(Trapezoidal, &input);
            let [il, vc, id, vd, iq, gate] =
                ["L1_A", "VC_V", "D1_A", "D1_V", "Q2_A", "CMP1_out"].map(|s| channel(&wave, s));
            let rows: Vec<_> = wave.rows().collect();
            let mut state = [0.0, initial_voltage];
            let mut checked = 0;
            for cycle in 0..6 {
                let start = (cycle as f64 * 10.0 + 3.0) * 1e-6;
                let end = start + 7e-6;
                let edge = advance(state, 48.0, 2.7e-6);
                let dead_time_clamp = if edge[0] > 0.0 { 0.0 } else { 48.0 };
                state = advance(edge, dead_time_clamp, 0.3e-6);
                assert!(edge[0] * state[0] > 0.0);
                let continuous = |t: f64| advance(state, 0.0, t - start);
                let finish = continuous(end);
                if state[0] > 0.0 && finish[0] < 0.0 {
                    let t_ref = exit_time(start, end, |t| continuous(t)[0]);
                    let mut extinctions = (1..rows.len()).filter(|&k| {
                        (rows[k][0] - t_ref).abs() < h
                            && junction_conducts(rows[k - 1][vd], rows[k - 1][id])
                            && !junction_conducts(rows[k][vd], rows[k][id])
                    });
                    let index = extinctions.next().expect("one localized D1 extinction");
                    assert!(extinctions.next().is_none());
                    let (left, right) = (rows[index - 1], rows[index]);
                    let before = *rows[..index - 1]
                        .iter()
                        .rev()
                        .find(|row| row[0] < left[0])
                        .unwrap();
                    let after = *rows[index..].iter().find(|row| row[0] > right[0]).unwrap();
                    let discrete = |t: f64| {
                        let a = (t - before[0]) / (2.0 * l);
                        let b = (t - before[0]) / (2.0 * c);
                        let [i, v] = [before[il], before[vc]];
                        let out = (v + b * (2.0 * i - v / resistance - a * v))
                            / (1.0 + b * (1.0 / resistance + a));
                        i - a * (v + out)
                    };
                    close(
                        left[0],
                        exit_time(before[0], after[0], discrete),
                        NATURAL_TIME_FRACTION * h,
                    );
                    // With D1 and Q2 at zero current the inductor carries
                    // only the leakage of the open high-side switch.
                    close(left[il], 0.0, 2.0 * leak);
                    assert_eq!(right[il], left[il]);
                    close(right[vc], left[vc], 1e-12 * left[vc].abs());
                    assert!(before[id] > 0.0 && before[il] > 0.0 && after[il] < 0.0);
                    assert!(junction_blocks(after[vd], after[id]));
                    for row in [before, left, right, after] {
                        assert_eq!(row[gate], 1.0);
                        assert!(row[vd].abs() <= 2.0 * row[il].abs() * SWITCH_ON_OHMS);
                        close(row[il], row[id] - row[iq], 2.0 * leak);
                        let [i, v] = continuous(row[0]);
                        close(row[il], i, 0.01 * 48.0 * 2.7e-6 / l);
                        close(row[vc], v, 0.01 * 48.0);
                    }
                    checked += 1;
                }
                state = finish;
            }
            assert_eq!(checked, expected_events);
        }
    }
}

// Pure trapezoidal first step after the handoff. The finite kernel restarts
// each junction change with backward Euler half steps by design.
#[test]
fn synchronous_buck_diode_handoff_trapezoidal_restart() {
    let (l, c) = (1.4985507246376809e-5, 10e-6);
    for (resistance, initial_voltage, expected_events) in [(120.0, 22.0, 2), (240.0, 0.0, 1)] {
        let alpha = 1.0 / (2.0 * resistance * c);
        let omega = (1.0_f64 / (l * c) - alpha * alpha).sqrt();
        // Closed-form output voltage and its derivative for a clamped node.
        let advance = |[i, v]: [f64; 2], drive: f64, dt: f64| {
            let a = v - drive;
            let b = ((i - v / resistance) / c + alpha * a) / omega;
            let (sin, cos) = (omega * dt).sin_cos();
            let decay = (-alpha * dt).exp();
            let offset = a * cos + b * sin;
            let out = drive + decay * offset;
            let slope = decay * (omega * (b * cos - a * sin) - alpha * offset);
            [c * slope + out / resistance, out]
        };
        for h in [100e-9, 50e-9] {
            let mut input: Value =
                serde_json::from_str(include_str!("../../../examples/synchronous-buck.litzsim"))
                    .unwrap();
            input["simulation"]["timeStep_s"] = json!(h);
            input["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(resistance);
            input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(initial_voltage);
            input["parts"]["D1"]["record"] = json!({"current":true,"voltage":true});
            input["parts"]["Q2"]["record"] = json!({"current":true});
            let (wave, audit) = measure(Trapezoidal, "synchronous buck handoff", &input);
            assert!(audit.commutation.unresolved_intervals.is_empty());
            assert_eq!(audit.commutation.natural_events, expected_events);
            let [il, vc, id, vd, iq, gate] =
                ["L1_A", "VC_V", "D1_A", "D1_V", "Q2_A", "CMP1_out"].map(|s| channel(&wave, s));
            let rows: Vec<_> = wave.rows().collect();
            let mut state = [0.0, initial_voltage];
            let mut checked = 0;
            for cycle in 0..6 {
                let start = (cycle as f64 * 10.0 + 3.0) * 1e-6;
                let end = start + 7e-6;
                let edge = advance(state, 48.0, 2.7e-6);
                let dead_time_clamp = if edge[0] > 0.0 { 0.0 } else { 48.0 };
                state = advance(edge, dead_time_clamp, 0.3e-6);
                assert!(edge[0] * state[0] > 0.0);
                let continuous = |t: f64| advance(state, 0.0, t - start);
                let finish = continuous(end);
                if state[0] > 0.0 && finish[0] < 0.0 {
                    let t_ref = exit_time(start, end, |t| continuous(t)[0]);
                    let mut pairs = rows.windows(2).enumerate().filter(|(_, pair)| {
                        pair[0][0] == pair[1][0] && (pair[0][0] - t_ref).abs() < h
                    });
                    let (index, pair) = pairs.next().expect("one localized D1 extinction");
                    assert!(pairs.next().is_none());
                    let [before, left, right, after] =
                        [rows[index - 1], pair[0], pair[1], rows[index + 2]];
                    let discrete = |t: f64| {
                        let a = (t - before[0]) / (2.0 * l);
                        let b = (t - before[0]) / (2.0 * c);
                        let [i, v] = [before[il], before[vc]];
                        let out = (v + b * (2.0 * i - v / resistance - a * v))
                            / (1.0 + b * (1.0 / resistance + a));
                        i - a * (v + out)
                    };
                    close(left[0], exit_time(before[0], after[0], discrete), 1e-12);
                    assert_eq!(left[il], 0.0);
                    assert_eq!(right[il], left[il]);
                    assert_eq!(right[vc], left[vc]);
                    assert!(before[id] > 0.0 && before[il] > 0.0 && after[il] < 0.0);
                    assert_eq!(after[id], 0.0);
                    for row in [before, left, right, after] {
                        assert_eq!(row[gate], 1.0);
                        assert_eq!(row[vd], 0.0);
                        close(row[il], row[id] - row[iq], 1e-12);
                        let [i, v] = continuous(row[0]);
                        close(row[il], i, 0.01 * 48.0 * 2.7e-6 / l);
                        close(row[vc], v, 0.01 * 48.0);
                    }
                    let dt = after[0] - right[0];
                    close(after[il], -dt / (2.0 * l) * (right[vc] + after[vc]), 1e-12);
                    close(
                        after[vc] - right[vc],
                        dt / (2.0 * c) * (after[il] - (right[vc] + after[vc]) / resistance),
                        1e-12,
                    );
                    checked += 1;
                }
                state = finish;
            }
            assert_eq!(checked, expected_events);
        }
    }
}
