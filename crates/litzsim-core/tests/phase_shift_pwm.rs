use litzsim_core::circuit::Document;
use litzsim_core::solver::{simulate, simulate_exact};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

fn timer(phase_deg: f64) -> Document {
    let circuit = json!({
        "version": 16,
        "layout": {},
        "simulation": {"timeStep_s": 1e-6, "stopTime_s": 16e-6},
        "parts": {
            "PWM": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
                "deadTime_s": 2e-7, "minFrequency_Hz": 50_000, "maxFrequency_Hz": 200_000
            }},
            "F": {"type": "step", "parameters": {
                "stepTime_s": 3e-6, "before": 100_000, "after": 250_000
            }},
            "PH": {"type": "step", "parameters": {
                "stepTime_s": 3e-6, "before": phase_deg, "after": -phase_deg
            }}
        },
        "nets": {"frequency": ["F.out", "PWM.frequency"], "phase": ["PH.out", "PWM.phase"]}
    });
    Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap()
}

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|ch| ch.name == name)
        .unwrap()
}

fn high_intervals(wave: &Waveform, name: &str) -> Vec<(f64, f64)> {
    let gate = column(wave, name);
    let mut start = None;
    let mut intervals = Vec::new();
    for row in wave.rows() {
        if row[gate] == 1.0 {
            start.get_or_insert(row[0]);
        } else if let Some(at) = start.take() {
            intervals.push((at, row[0]));
        }
    }
    intervals
}

fn check_intervals(wave: &Waveform, name: &str, expected_us: &[(f64, f64)]) {
    let intervals = high_intervals(wave, name);
    assert_eq!(intervals.len(), expected_us.len(), "{name}: {intervals:?}");
    for ((start, end), &(expected_start, expected_end)) in intervals.into_iter().zip(expected_us) {
        assert!(
            (start * 1e6 - expected_start).abs() < 1e-6,
            "{name}: {start}"
        );
        assert!((end * 1e6 - expected_end).abs() < 1e-3, "{name}: {end}");
    }
}

#[test]
fn cycle_latches_frequency_and_signed_phase_and_inserts_dead_time() {
    for phase in [-90.0, 90.0] {
        let wave = simulate(&timer(phase), || false).unwrap();
        check_intervals(&wave, "PWM_gateA", &[(0.2, 5.0), (10.2, 12.5)]);
        check_intervals(&wave, "PWM_gateB", &[(5.2, 10.0), (12.7, 15.0)]);
        let early = [(0.2, 2.5), (7.7, 10.0), (11.45, 13.75)];
        let late = [(2.7, 7.5), (10.2, 11.25)];
        let (c, d): (&[_], &[_]) = if phase > 0.0 {
            (&late, &early)
        } else {
            (&early, &late)
        };
        check_intervals(&wave, "PWM_gateC", c);
        check_intervals(&wave, "PWM_gateD", d);
        for (a, b) in [("PWM_gateA", "PWM_gateB"), ("PWM_gateC", "PWM_gateD")] {
            let (a, b) = (column(&wave, a), column(&wave, b));
            assert!(wave.rows().all(|row| row[a] + row[b] <= 1.0));
        }
    }
}

#[test]
fn exact_kernel_rejects_phase_shift_pwm() {
    let result = simulate_exact(&timer(0.0), false, |_| false);
    let Err(error) = result else {
        panic!("exact kernel accepted phaseShiftPwm")
    };
    assert!(
        error
            .to_string()
            .contains("only by the default (finite) kernel")
    );
}

#[test]
fn clllc_current_loop_completes_and_tracks_reference() {
    let bytes = include_bytes!("../../../examples/clllc-current-loop.litzsim");
    let doc = Document::from_bytes(bytes).unwrap();
    let wave = simulate(&doc, || false).unwrap();
    let circuit: Value = serde_json::from_slice(bytes).unwrap();
    let stop = circuit["simulation"]["stopTime_s"].as_f64().unwrap();
    let target = circuit["parts"]["REF"]["parameters"]["value"]
        .as_f64()
        .unwrap();
    let current = column(&wave, "CS_out");
    let frequency = column(&wave, "PI_out");
    let rows: Vec<_> = wave.rows().collect();
    assert_eq!(rows.last().unwrap()[0], stop);
    let mut duration = 0.0;
    let mut charge = 0.0;
    for pair in rows.windows(2).filter(|p| p[0][0] >= stop * 0.9) {
        let h = pair[1][0] - pair[0][0];
        duration += h;
        charge += h * (pair[0][current] + pair[1][current]) / 2.0;
    }
    assert!((charge / duration - target).abs() <= 0.01 * target);
    assert!((rows.last().unwrap()[frequency] - rows[0][frequency]).abs() > 100.0);
}
