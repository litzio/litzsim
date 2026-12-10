use litzsim_core::{
    circuit::{self, Document},
    solver::{simulate, simulate_exact},
    waves::Waveform,
};
use std::path::Path;

fn check_examples(directory: &Path) -> usize {
    let mut count = 0;
    for entry in directory.read_dir().unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            count += check_examples(&path);
        } else if path.extension().is_some_and(|ext| ext == "litzsim") {
            let document = circuit::open(&path).unwrap().document;
            let wave = simulate(&document, || false)
                .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()));
            assert_eq!(
                wave.rows().next_back().unwrap()[0],
                document.stop_time_s(),
                "{}",
                path.display(),
            );
            count += 1;
        }
    }
    count
}

#[test]
fn default_kernel_finishes_every_example() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    assert!(check_examples(&examples) >= 28);
}

#[test]
fn default_kernel_switches_all_sixteen_bridge_junctions() {
    use serde_json::{Value, json};

    let bridge: Value =
        serde_json::from_str(include_str!("../../../examples/diode-bridge.litzsim")).unwrap();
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
fn default_kernel_matches_exact_observables() {
    for (input, channels) in [
        (
            include_bytes!("../../../examples/clamp-buck.litzsim").as_slice(),
            ["VC_V", "L1_A"],
        ),
        (
            include_bytes!("../../../examples/boost-dcm.litzsim").as_slice(),
            ["VC_V", "L1_A"],
        ),
        (
            include_bytes!("../../../examples/synchronous-buck.litzsim").as_slice(),
            ["VC_V", "L1_A"],
        ),
    ] {
        let document = Document::from_bytes(input).unwrap();
        let actual = simulate(&document, || false).unwrap();
        let (reference, _, _, _) = simulate_exact(&document, false, |_| false).unwrap();
        for channel in channels {
            let expected = measures(&reference, channel);
            for (index, got) in measures(&actual, channel).into_iter().enumerate() {
                let scale = expected[index].abs().max(0.01 * expected[2]);
                let tolerance = if index == 3 { 0.05 } else { 0.01 };
                assert!(
                    (got - expected[index]).abs() <= tolerance * scale,
                    "{channel} metric {index}: {got} vs {}",
                    expected[index],
                );
            }
        }
    }
}

#[test]
fn default_kernel_uses_backward_euler_for_every_rc_step() {
    let mut input: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    input["simulation"]["integrationMethod"] = "backwardEuler".into();
    input["parts"]["C1"]["parameters"]["esr_ohm"] = 0.into();
    let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let wave = simulate(&document, || false).unwrap();
    let mut voltage = 0.;
    for row in wave.rows().skip(1) {
        // 10 us / (1 kΩ × 1 µF) = 0.01.
        voltage = (voltage + 0.01 * 5.) / 1.01;
        assert!((row[1] - voltage).abs() < 1e-11);
    }
}

#[test]
fn merged_grid_rows_use_their_own_time() {
    use serde_json::{Value, json};
    use std::f64::consts::TAU;

    let step = 100e-9;
    let frequency = 123456.;
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/boost-dcm.litzsim")).unwrap();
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
            "timeStep_s": step, "stopTime_s": stop, "integrationMethod": "trapezoidal",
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
