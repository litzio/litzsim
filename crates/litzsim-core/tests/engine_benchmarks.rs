use litzsim_core::circuit::{
    IntegrationMethod,
    IntegrationMethod::{BackwardEuler, Trapezoidal},
};
mod commutation_circuits;
use commutation_circuits::{clamp_buck, diode_bridge, interleaved_buck, offset_rectifier};
use litzsim_core::{
    circuit::Document,
    solver::{simulate, simulate_with_warnings},
    waves::Waveform,
};
use serde_json::{Value, json};
use std::f64::consts::TAU;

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

fn channel(wave: &Waveform, name: &str) -> usize {
    wave.channels().iter().position(|c| c.name == name).unwrap()
}

#[track_caller]
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.16e} vs {expected:.16e} (tolerance {tolerance:e})"
    );
}

fn peak(wave: &Waveform, column: usize) -> f64 {
    wave.rows().map(|row| row[column].abs()).fold(0.0, f64::max)
}

fn default_wave(method: IntegrationMethod, input: &Value) -> Waveform {
    checked_wave(method, input, None)
}

fn checked_wave(method: IntegrationMethod, input: &Value, coarse_source: Option<&str>) -> Waveform {
    checked_sources_wave(method, input, coarse_source.as_slice())
}

fn checked_sources_wave(
    method: IntegrationMethod,
    input: &Value,
    coarse_sources: &[&str],
) -> Waveform {
    let mut input = input.clone();
    input["simulation"]["integrationMethod"] = json!(match method {
        BackwardEuler => "backwardEuler",
        Trapezoidal => "trapezoidal",
    });
    let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (wave, warnings) = simulate_with_warnings(&document, |_| false).unwrap();
    if !coarse_sources.is_empty() {
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].code, "coarseTimeStep");
        assert_eq!(
            warnings[0].basis,
            Some(litzsim_core::solver::StepBasis::Source)
        );
        assert_eq!(warnings[0].part_ids, coarse_sources);
    } else {
        assert!(warnings.is_empty(), "{warnings:?}");
    }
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
        let n = 100;
        let wave = default_wave(Trapezoidal, &resonator(n, resistance));
        let v = channel(&wave, "VC_V");
        let i = channel(&wave, "L1_A");
        // Independently step x' = A x with M = hA = k [[0, 1], [-1, -R]]:
        // t = 0 restarts with two backward Euler halves, then TR-BDF2
        // (gamma = 2 - sqrt 2) whose two stages share I - (gamma/2) M.
        let h = RESONANT_PERIOD / f64::from(n);
        let k = h / STORAGE;
        let solve = |w: f64, (v, i): (f64, f64)| {
            let diagonal = 1.0 + w * k * resistance;
            let det = diagonal + (w * k).powi(2);
            ((diagonal * v + w * k * i) / det, (i - w * k * v) / det)
        };
        let apply = |w: f64, (v, i): (f64, f64)| (v + w * k * i, i - w * k * (v + resistance * i));
        let gamma = 2.0 - 2.0_f64.sqrt();
        let (stage, start) = (
            1.0 / (gamma * (2.0 - gamma)),
            (1.0 - gamma).powi(2) / (gamma * (2.0 - gamma)),
        );
        let mut discrete = vec![solve(0.5, solve(0.5, (1.0, 0.0)))];
        for _ in 1..4 * n {
            let x = *discrete.last().unwrap();
            let middle = solve(gamma / 2.0, apply(gamma / 2.0, x));
            let history = (
                stage * middle.0 - start * x.0,
                stage * middle.1 - start * x.1,
            );
            discrete.push(solve(gamma / 2.0, history));
        }
        let (mut amplitude, mut phase, mut energy) = (0.0_f64, 0.0_f64, 0.0_f64);
        let (mut previous, mut accumulated) = (0.0_f64, 0.0_f64);
        assert_eq!(wave.rows().last().unwrap()[0], 4.0 * RESONANT_PERIOD);
        for row in wave.rows() {
            let step = (row[0] / h).round() as usize;
            if step > 0 {
                let (dv, di) = discrete[step - 1];
                close(row[v], dv, 1e-9);
                close(row[i], di, 1e-9);
            }
            let [vr, ir] = resonant_state(resistance, row[0]);
            amplitude = amplitude.max((row[v].hypot(row[i]) - vr.hypot(ir)).abs());
            // TR-BDF2 is L-stable: it may lose energy but never gains it.
            energy = energy.max(row[v].powi(2) + row[i].powi(2) - 1.0);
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
    for (_, amplitude, phase, energy) in results {
        // 100 steps a period over 4 periods: TR-BDF2 damps by about 0.1 %.
        close(amplitude, 0.0, 0.002);
        close(phase, 0.0, 0.010);
        assert!(energy <= 1e-12, "energy gain {energy:e}");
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
    let mut input: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/solver/diode-bridge.litzsim"
    ))
    .unwrap();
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
fn rectifier_contact_and_zero_preserve_endpoint_values() {
    let mut zero = offset_rectifier(0.0);
    zero["parts"]["S"] = json!({"type":"dc","parameters":{"voltage_V":0}});
    for (case, current, source) in [(offset_rectifier(1.0), 0.1, Some("S")), (zero, 0.0, None)] {
        let wave = checked_wave(BackwardEuler, &case, source);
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
        "version":19, "layout":{}, "simulation":{"timeStep_s":1e-6,"stopTime_s":5e-6},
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

fn rc_step() -> Value {
    json!({
        "version":19, "layout":{}, "simulation":{"timeStep_s":0.1e-6,"stopTime_s":15e-6},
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

fn same_time(t: f64, edge: f64) -> bool {
    (t - edge).abs() <= 8.0 * f64::EPSILON * edge
}

#[test]
fn resting_inductor_survives_an_independent_load_edge() {
    let voltage_loop: Value =
        serde_json::from_str(include_str!("../../../examples/buck-voltage-loop.litzsim")).unwrap();
    for (mut input, edge, ground) in [
        (voltage_loop, 1e-3, "ground"),
        (clamp_buck(0.0), 90e-6, "gnd"),
    ] {
        input.as_object_mut().unwrap().remove("routes");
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
    json!({"version":19,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":2e-6},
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

fn half_wave(esr: f64) -> Value {
    json!({"version":19,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":10e-3},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"frequency_Hz":50,"amplitude_V":325}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":0.00047,"initialVoltage_V":0,"esr_ohm":esr}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":100}}},
        "nets":{"gnd":["G.ref","S.n","R.n","C.n"],"source":["S.p","D.a"],"load":["D.k","C.p","R.p"]}})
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

fn parallel_lc(step: f64) -> Value {
    json!({"version":19,"layout":{},"simulation":{"timeStep_s":step,"stopTime_s":3.0*step},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"amplitude_V":0.5,"frequency_Hz":2.0/TAU}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":1,"esr_ohm":0,"initialVoltage_V":0}},
        "L":{"type":"inductor","parameters":{"inductance_H":1,"initialCurrent_A":-1},
            "record":{"current":true,"voltage":true}}},
        "nets":{"g":["G.ref","S.n","C.n","L.n"],"s":["S.p","D.a"],"p":["D.k","C.p","L.p"]}})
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

// tests/fixtures/solver/buck.litzsim: x = (iL, Uc), v = R (Uc + ESR iL)/(R + ESR),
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
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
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
fn series_diodes_share_one_localized_extinction() {
    let mut single = half_wave(0.0);
    single["simulation"]["stopTime_s"] = json!(7e-3);
    let step = single["simulation"]["timeStep_s"].as_f64().unwrap();
    let reference = default_wave(BackwardEuler, &single);
    // Each node voltage is rounded by half an ulp at 325 V or less, so
    // their difference is uncertain by one ulp.
    let rounding = 325_f64.next_up() - 325.0;
    let extinctions = |wave: &Waveform, id: &str| resolved_diode_extinctions(wave, id, rounding);
    let expected = extinctions(&reference, "D");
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
        let found = extinctions(&wave, &id("D"));
        assert_eq!(found.len(), 1, "{names:?}");
        // Blocking one diode opens the path; the other then carries only
        // the leakage of the first. Which one blocks first follows the
        // unknown order, so the path opens at the earlier extinction.
        let opening = found[0].min(extinctions(&wave, &id("E"))[0]);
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

fn capacitor_bridge() -> Value {
    json!({"version":19,"layout":{},"simulation":{"timeStep_s":1e-5,"stopTime_s":0.04},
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

fn bridge_boost() -> Value {
    json!({"version":19,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-3},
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
    resolved_diode_extinctions(wave, part, 0.0)
}

// `rounding` is the error of the junction voltage as a difference of two
// recorded node voltages. Near extinction it can exceed the Ron drop.
fn resolved_diode_extinctions(wave: &Waveform, part: &str, rounding: f64) -> Vec<f64> {
    let current = channel(wave, &format!("{part}_A"));
    let voltage = channel(wave, &format!("{part}_V"));
    let rows: Vec<_> = wave
        .rows()
        .map(|row| [row[0], row[voltage], row[current]])
        .collect();
    junction_extinctions(&rows, rounding)
}

// Rows of time, voltage and current.
fn junction_extinctions(rows: &[[f64; 3]], rounding: f64) -> Vec<f64> {
    // The conducting-side current can already be slightly negative at
    // extinction. Distinguish the sides by the junction's resistance. A
    // voltage within the rounding fits both, so rule out leakage as well.
    let conducts = |&[_, v, i]: &[f64; 3]| {
        !junction_blocks(v, i) && v.abs() <= rounding.max(2.0 * SWITCH_ON_OHMS * i.abs())
    };
    rows.windows(2)
        .filter(|r| conducts(&r[0]) && !conducts(&r[1]))
        .map(|r| r[1][0])
        .collect()
}

#[test]
fn extinction_reader_separates_leakage_from_a_tiny_conducting_current() {
    // Half-wave extinction near 325 V: both sides read one ulp or less.
    // A 1.5 nA reconduction then ends before the next 1 us grid row.
    let ulp = 325_f64.next_up() - 325.0;
    let blocked = [-ulp, -6.7763e-21];
    let rows = [
        [5215.0, 5e-6, 0.5],
        [5215.5, ulp, 1.58e-9],
        [5215.5, blocked[0], blocked[1]],
        [5215.6, blocked[0], blocked[1]],
        [5215.6, 1.5e-14, 1.5e-9],
        [5215.7, 1.5e-14, 1.5e-9],
        [5215.7, -1e-8, -1e-15],
        [5216.0, -0.01, -1e-9],
    ];
    assert_eq!(junction_extinctions(&rows, ulp), [5215.5, 5215.7]);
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

#[test]
fn trapezoidal_parallel_lc_departs_blocked() {
    for h in [0.1, 0.05, 0.025] {
        // The source period is pi seconds. Only 0.1 s reaches T/50.
        let wave = checked_wave(Trapezoidal, &parallel_lc(h), (h == 0.1).then_some("S"));
        let [i, v] = ["D_A", "D_V"].map(|c| channel(&wave, c));
        let first = wave.rows().find(|r| r[0] == h).unwrap();
        // t = 0 restarts the circuit with two backward Euler halves of
        // v' = -i, i' = v from v = 0, i = -1.
        let k = h / 2.0;
        let euler = |(v, i): (f64, f64)| {
            let v = (v - k * i) / (1.0 + k * k);
            (v, i + k * v)
        };
        let reverse = euler(euler((0.0, -1.0))).0 - 0.5 * (2.0 * h).sin();
        // Each half sees the parallel impedance of the 1 F capacitor and
        // 1 H inductor, with zero initial leakage.
        let parallel_ohms = (1.0 / k + k).recip();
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
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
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
                // Both the solver and this test round the sine's phase (two
                // products and TAU: 1.5 eps) and its value (1.5 eps). Near
                // extinction that exceeds the Ron drop.
                let rounding = 3.0 * f64::EPSILON * (r[0] * slope(r[0]).abs() + source(r[0]).abs());
                let limit = rounding.max(2.0 * r[di].abs() * SWITCH_ON_OHMS);
                close(r[u], source(r[0]), limit);
                // At the reconduction instant the capacitor still carries
                // its discharge current; the junction takes over within
                // C Ron. Check the charge current from the first grid on.
                if rows[k - 1][0] == r[0] {
                    continue;
                }
                charge_error = charge_error.max((r[i] - 0.00047 * slope(r[0])).abs());
            } else {
                // The capacitor current is rebuilt from its BDF2 history,
                // so allow a few rounding units beside the leakage.
                let rounding = 4.0 * f64::EPSILON * r[i].abs();
                close(
                    r[i],
                    -r[u] / 100.,
                    2.0 * r[dv].abs() / SWITCH_OFF_OHMS + rounding,
                );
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
            let mut input: Value = serde_json::from_str(include_str!(
                "../../../tests/fixtures/solver/synchronous-buck.litzsim"
            ))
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

// At a coarse step the extinction time can have large integration error.
// Count changes of resistance across the two limits, not repeated timestamps.
fn diode_edges(wave: &Waveform, id: &str, vf: f64) -> Vec<(f64, bool)> {
    let i = channel(wave, &format!("{id}_A"));
    let v = channel(wave, &format!("{id}_V"));
    let on = |r: &[f64]| {
        (r[v] - vf - SWITCH_ON_OHMS * r[i]).abs() < (r[v] - SWITCH_OFF_OHMS * r[i]).abs()
    };
    wave.rows()
        .zip(wave.rows().skip(1))
        .filter(|(a, b)| a[0] == b[0] && on(a) != on(b))
        .map(|(_, b)| (b[0], on(b)))
        .collect()
}

fn series_rectifier() -> Value {
    let mut input = offset_rectifier(0.);
    input["version"] = json!(35);
    input["parts"]["V"] = input["parts"]["S"].clone();
    input["parts"]["V"]["parameters"]["phase_deg"] = json!(90);
    input["parts"]["R"]["parameters"]["resistance_ohm"] = json!(1);
    input["parts"]["D"]["parameters"]["forwardVoltage_V"] = json!(1.3);
    input
}

#[test]
fn sine_extrema_find_the_pulse_between_individual_crests() {
    let input = series_rectifier();
    // sin(wt) + cos(wt) = sqrt(2) cos(w(t - 125 us)).
    let half_width = (1.3 / 2_f64.sqrt()).acos() / (TAU * 1000.);
    for method in [BackwardEuler, Trapezoidal] {
        let edges = diode_edges(&checked_sources_wave(method, &input, &["S", "V"]), "D", 1.3);
        let [(on, true), (off, false)] = edges.as_slice() else {
            panic!("{method:?}: {edges:?}")
        };
        close(*on, 125e-6 - half_width, 10e-9);
        close(*off, 125e-6 + half_width, 10e-9);
    }
}

#[test]
fn sine_extrema_keep_the_same_pulse_with_voltage_measurements() {
    let input = series_rectifier();
    let expected = diode_edges(
        &checked_sources_wave(BackwardEuler, &input, &["S", "V"]),
        "D",
        1.3,
    );
    assert_eq!(expected.len(), 2);
    for kind in ["voltmeter", "voltageProbe", "voltageSensor"] {
        let mut measured = input.clone();
        let parameters = if kind == "voltageSensor" {
            json!({"gain":1})
        } else {
            json!({})
        };
        measured["parts"]["M"] = json!({"type":kind,"parameters":parameters});
        measured["nets"]["offset"] = json!(["V.p", "S.n", "M.p"]);
        if kind != "voltageProbe" {
            measured["nets"]["gnd"] = json!(["G.ref", "V.n", "R.n", "M.n"]);
        }
        let actual = diode_edges(
            &checked_sources_wave(BackwardEuler, &measured, &["S", "V"]),
            "D",
            1.3,
        );
        assert_eq!(actual, expected, "{kind}");
    }
}

#[test]
fn sine_extrema_rejected_series_probes_preserve_storage_bits() {
    let mut input = series_rectifier();
    input["simulation"] = json!({"timeStep_s":0.0004,"stopTime_s":0.002});
    input["parts"]["D"]["parameters"]["forwardVoltage_V"] = json!(3);
    input["parts"]["C"] = half_wave_with_capacitor_history(0.)["parts"]["C"].clone();
    input["parts"]["C"]["parameters"]["initialVoltage_V"] = json!(1);
    input["nets"]["load"] = json!(["D.k", "R.p", "C.p"]);
    input["parts"]["VM"] = json!({"type":"voltmeter","parameters":{}});
    input["nets"]["offset"] = json!(["V.p", "S.n", "VM.p"]);
    input["nets"]["gnd"] = json!(["G.ref", "V.n", "R.n", "C.n", "VM.n"]);
    // A zero-current branch breaks the chain without loading the midpoint.
    let mut tapped = input.clone();
    tapped["parts"]["I"] = json!({"type":"dcCurrent","parameters":{"current_A":0}});
    tapped["nets"]["offset"] = json!(["V.p", "S.n", "VM.p", "I.p"]);
    tapped["nets"]["gnd"] = json!(["G.ref", "V.n", "R.n", "C.n", "VM.n", "I.n"]);
    for method in [BackwardEuler, Trapezoidal] {
        let bits = |circuit| {
            let wave = checked_sources_wave(method, circuit, &["S", "V"]);
            assert!(diode_edges(&wave, "D", 3.).is_empty());
            let columns =
                ["C_V", "C_A", "D_V", "D_A", "R_A", "VM_V"].map(|name| channel(&wave, name));
            wave.rows()
                .map(|r| (r[0].to_bits(), columns.map(|i| r[i].to_bits())))
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(&input), bits(&tapped));
    }
}

#[test]
fn sine_extrema_find_each_charging_pulse() {
    let mut input = half_wave(0.);
    input["parts"]["C"]["parameters"] =
        json!({"capacitance_F":1e-5,"initialVoltage_V":2,"esr_ohm":0});
    for method in [Trapezoidal, BackwardEuler] {
        for periods in [1, 10] {
            let frequency = 1000. * periods as f64;
            input["parts"]["S"]["parameters"] = json!({"frequency_Hz":frequency,"amplitude_V":10});
            for step in [1e-3, 0.25 / frequency] {
                input["simulation"] = json!({"stopTime_s":1e-3,"timeStep_s":step});
                let edges = diode_edges(&checked_wave(method, &input, Some("S")), "D", 0.);
                assert_eq!(edges.len(), 2 * periods, "{method:?} {step}: {edges:?}");
                for (k, pair) in edges.chunks_exact(2).enumerate() {
                    let [(start, true), (end, false)] = pair else {
                        panic!("{edges:?}")
                    };
                    assert!(
                        k as f64 / frequency < *start
                            && start < end
                            && *end < (k + 1) as f64 / frequency,
                        "{edges:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn sine_extrema_find_shifted_crest_and_negative_trough() {
    let mut shifted = offset_rectifier(0.);
    shifted["parts"]["S"]["parameters"] =
        json!({"frequency_Hz":50,"amplitude_V":1,"phase_deg":357.75});
    shifted["parts"]["R"]["parameters"]["resistance_ohm"] = json!(1);
    shifted["parts"]["D"]["parameters"]["forwardVoltage_V"] = json!(0.9995);
    for method in [Trapezoidal, BackwardEuler] {
        for step in [1e-3, 0.5e-3] {
            shifted["simulation"] = json!({"timeStep_s":step,"stopTime_s":0.02});
            let edges = diode_edges(&checked_wave(method, &shifted, Some("S")), "D", 0.9995);
            assert!(
                matches!(edges.as_slice(),[(a,true),(b,false)] if *a<0.005125 && *b>0.005125),
                "{edges:?}"
            );
        }
        let edges = diode_edges(
            &checked_wave(method, &offset_rectifier(0.5), Some("S")),
            "D",
            0.,
        );
        assert!(
            matches!(edges.as_slice(),[(a,false),(b,true)] if *a<0.00075 && *b>0.00075),
            "{edges:?}"
        );
    }
}

#[test]
fn sine_extrema_find_bridge_charge_and_locked_half_wave_extinction() {
    let mut bridge = capacitor_bridge();
    bridge["parts"]["VAC"]["parameters"] = json!({"frequency_Hz":1000,"amplitude_V":12});
    bridge["parts"]["CB"]["parameters"]["initialVoltage_V"] = json!(11.98);
    bridge["simulation"] = json!({"timeStep_s":280e-6,"stopTime_s":280e-6});
    let mut locked = half_wave(0.);
    locked["simulation"] = json!({"timeStep_s":0.02,"stopTime_s":0.02});
    for method in [Trapezoidal, BackwardEuler] {
        let edges = diode_edges(&checked_wave(method, &bridge, Some("VAC")), "D1", 0.);
        assert!(
            matches!(edges.as_slice(),[(a,true),(b,false)] if a<b),
            "{edges:?}"
        );
        let edges = diode_edges(&checked_wave(method, &locked, Some("S")), "D", 0.);
        // At zero bias the finite diode starts blocked. The rising source
        // first turns it on. Check the one internal extinction separately.
        assert!(matches!(edges.first(), Some((t, true)) if *t < 0.005));
        let exits: Vec<_> = edges.iter().filter(|(_, on)| !on).collect();
        assert!(
            matches!(exits.as_slice(), [(a, false)] if *a > 0.005 && *a < 0.02),
            "{edges:?}"
        );
    }
}

#[test]
fn sine_extrema_bound_probes_without_rejecting_electrical_sources() {
    let mut input = offset_rectifier(2.);
    input["parts"]["S"]["parameters"]["frequency_Hz"] = json!(1e30);
    let wave = checked_wave(BackwardEuler, &input, Some("S"));
    assert_eq!(wave.rows().last().unwrap()[0], BRIDGE_PERIOD);
    assert_eq!(wave.rows().count(), 2);
}
