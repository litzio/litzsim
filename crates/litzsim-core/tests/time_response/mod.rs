//! #842. Compare chronological events, including both limits at a switch.
//! Numerical times and voltages from main 405e4fb are change detectors for
//! this finite-resistance discretization, not proofs of physical accuracy.
use litzsim_core::{circuit::Document, solver::simulate_with_details, waves::Waveform};
use serde_json::{Value, json};

// Channel/event, time in seconds, value after the event.
type Event = (&'static str, f64, f64);

const TIME_FRACTION: f64 = 0.01;

fn compare(
    circuit: &str,
    time_limit: f64,
    value_limit: f64,
    expected: &[Event],
    actual: &[Event],
) -> Result<(), String> {
    for i in 0..expected.len().max(actual.len()) {
        let (a, b) = (expected.get(i), actual.get(i));
        let delta = match (a, b) {
            (Some(&(name, t, v)), Some(&(other, at, value))) => {
                let (dt, dv) = (at - t, value - v);
                if name == other && dt.abs() <= time_limit && dv.abs() <= value_limit {
                    continue;
                }
                format!("dt={dt:e} s, dv={dv:e}")
            }
            _ => "missing or extra event, dt/dv unavailable".into(),
        };
        return Err(format!(
            "{circuit} event #{} (channel, s, value): expected {a:?}, actual {b:?}, {delta}",
            i + 1
        ));
    }
    Ok(())
}

#[test]
fn rejects_one_event_shifted_by_one_step() {
    let h = 100e-9;
    let expected = [("D1 on", 2.7e-6, 1.), ("D1 off", 8e-6, 0.)];
    let mut delayed = expected;
    delayed[1].1 += h;
    let error = compare("boost-dcm", h * TIME_FRACTION, 0., &expected, &delayed).unwrap_err();
    assert!(
        error.contains("event #2") && error.contains("D1 off"),
        "{error}"
    );
}

fn run(mut input: Value, h: f64, stop: f64) -> Waveform {
    // No outputStep_s: retain every grid point and off-grid event.
    input["simulation"] = json!({
        "timeStep_s":h, "stopTime_s":stop, "integrationMethod":"trapezoidal"
    });
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let (wave, _, step) = simulate_with_details(&doc, |_| false).unwrap();
    assert_eq!(step.applied_s, h);
    assert_eq!(wave.rows().next_back().unwrap()[0], stop);
    wave
}

fn column(wave: &Waveform, name: &str) -> usize {
    wave.channels()
        .iter()
        .position(|c| c.name == name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn diode_events(wave: &Waveform, part: &'static str) -> Vec<Event> {
    let [v, i] = ["V", "A"].map(|unit| column(wave, &format!("{part}_{unit}")));
    // Use the junction resistance as in engine_benchmarks. A small negative
    // current at the left limit of extinction is still in the on mode.
    let mut on = false;
    let mut events = Vec::new();
    for r in wave.rows() {
        let next = r[i] != 0. && r[v].abs() <= 2. * 10e-6 * r[i].abs();
        if next != on {
            events.push((part, r[0], f64::from(next)));
            on = next;
        }
    }
    events
}

#[test]
fn half_wave_conduction_intervals() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../../examples/half-wave.litzsim")).unwrap();
    input["parts"]["C"]["parameters"]["initialVoltage_V"] = json!(0.);
    input["parts"]["D"]["record"]["voltage"] = json!(true);
    let h = 20e-6;
    let wave = run(input, h, 60e-3);
    let actual = diode_events(&wave, "D");
    // Rising sine into a discharged capacitor at t=0. Subsequent finite
    // ESR charge/discharge boundaries repeat every 20 ms.
    let expected = [
        ("D", 0., 1.),
        ("D", 0.005238645079, 0.),
        ("D", 0.022431853179, 1.),
        ("D", 0.025238645079, 0.),
        ("D", 0.042431853179, 1.),
        ("D", 0.045238645079, 0.),
    ];
    compare(
        "half-wave D_V/D_A",
        h * TIME_FRACTION,
        0.,
        &expected,
        &actual,
    )
    .unwrap();
}

#[test]
fn boost_dcm_conduction_intervals() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../../examples/boost-dcm.litzsim")).unwrap();
    input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(72.);
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0.);
    input["parts"]["D1"]["record"] = json!({"voltage":true, "current":true});
    let h = 100e-9;
    let wave = run(input, h, 60e-6);
    let actual = diode_events(&wave, "D1");
    // Turn-on follows the 27% PWM falling edge. The capacitor voltage
    // changes each cycle, so freeze the six numerical extinction times.
    let off_us = [
        7.847012327,
        17.547276652,
        27.301982714,
        37.096677865,
        46.921763373,
        56.770580905,
    ];
    let mut expected = Vec::new();
    for (k, off) in off_us.into_iter().enumerate() {
        expected.push(("D1", (k as f64 + 0.27) / 100_000., 1.));
        expected.push(("D1", off * 1e-6, 0.));
    }
    compare(
        "boost-dcm D1_V/D1_A",
        h * TIME_FRACTION,
        0.,
        &expected,
        &actual,
    )
    .unwrap();
}

#[test]
fn dual_loop_load_step_peak_and_settling() {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../../examples/buck-dual-loop.litzsim")).unwrap();
    input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(0.);
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0.25);
    for pi in ["PI_I", "PI_V"] {
        input["parts"][pi]["parameters"]["initialIntegral"] = json!(0.);
    }
    let h = 100e-9;
    let wave = run(input, h, 12e-3);
    let v = column(&wave, "C1_V");
    // Same 6 ms load step and 5 V ± 50 mV band as buck_dual_loop,
    // but use instantaneous samples, not switching-period means.
    let mut peak = ("C1_V peak sag", 0., 0.);
    let mut settled = None;
    for r in wave.rows().filter(|r| r[0] >= 6e-3) {
        let sag = 5. - r[v];
        if sag > peak.2 {
            peak = (peak.0, r[0], sag);
        }
        if sag.abs() > 0.050 {
            settled = None;
        } else if settled.is_none() {
            settled = Some(("C1_V settled", r[0], r[v]));
        }
    }
    let expected = [
        ("C1_V peak sag", 0.006122122657, 0.265545518247),
        ("C1_V settled", 0.0067244, 4.950077414246),
    ];
    let mut actual = vec![peak];
    actual.extend(settled);
    compare(
        "buck-dual-loop",
        h * TIME_FRACTION,
        0.001 * expected[0].2,
        &expected,
        &actual,
    )
    .unwrap();
}

#[test]
fn digital_buck_three_complete_cycles() {
    const T: f64 = 4e-6;
    const H: f64 = 20e-9;
    const INITIAL: f64 = 5. / 12.;
    let mut input: Value = serde_json::from_str(include_str!(
        "../../../../examples/digital-pwm-buck.litzsim"
    ))
    .unwrap();
    input["variables"]["Dinit"] = json!("5/12");
    input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(0.);
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0.);
    // Stop one grid point before the fourth SOC.
    let wave = run(input, H, 3. * T - H);
    let names = [
        "DPWM1_socTick",
        "ZOH_V_out",
        "DPWM1_isrTick",
        "DPWM1_shadow",
        "DPWM1_loadTick",
        "DPWM1_duty",
        "DPWM1_gateA",
        "DPWM1_gateB",
    ];
    let cols = names.map(|name| column(&wave, name));
    let mut last = [-1., 0., -1., INITIAL, -1., INITIAL, 0., 0.];
    let mut actual = Vec::new();
    for r in wave.rows() {
        for (i, &col) in cols.iter().enumerate() {
            if r[col] != last[i] {
                actual.push((names[i], r[0], r[col]));
                last[i] = r[col];
            }
        }
    }
    // Hand schedule. Read the left electrical voltage at ZERO independently
    // of the sampler. PRD applies the new duty only to the falling carrier.
    let v = column(&wave, "VC_V");
    let mut integral = INITIAL;
    let mut duty = INITIAL;
    let mut expected = Vec::new();
    for k in 0..3 {
        let n = f64::from(k);
        let zero = n * T;
        let sample = wave
            .rows()
            .find(|r| (r[0] - zero).abs() <= H * TIME_FRACTION)
            .unwrap_or_else(|| panic!("digital-pwm-buck VC_V missing at SOC #{k}, t={zero} s"))[v];
        expected.push(("DPWM1_socTick", zero, n));
        if k == 0 {
            expected.push(("DPWM1_gateA", 20e-9, 1.));
        } else {
            expected.push(("ZOH_V_out", zero, sample));
        }
        let error = 5. - sample;
        integral += 80. * error * T;
        let shadow = 0.08 * error + integral;
        let fall = zero + duty * T / 2.;
        let rise = zero + (1. - shadow / 2.) * T;
        expected.extend([
            ("DPWM1_isrTick", zero + 100e-9, n),
            ("DPWM1_shadow", zero + 100e-9, shadow),
            ("DPWM1_gateA", fall, 0.),
            ("DPWM1_gateB", fall + 20e-9, 1.),
            ("DPWM1_loadTick", zero + T / 2., 2. * n + 1.),
            ("DPWM1_duty", zero + T / 2., shadow),
            ("DPWM1_gateB", rise, 0.),
            ("DPWM1_gateA", rise + 20e-9, 1.),
        ]);
        duty = shadow;
    }
    compare(
        "digital-pwm-buck",
        H * TIME_FRACTION,
        1e-12,
        &expected,
        &actual,
    )
    .unwrap();
}

const ANALOG_H: f64 = 500e-9;
const STOP: f64 = 40e-6;

fn analog_buck() -> Value {
    let mut input: Value =
        serde_json::from_str(include_str!("../../../../examples/buck-analog-pi.litzsim")).unwrap();
    input["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(5.);
    input["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(1.85);
    input["parts"]["PI"]["parameters"]["initialIntegral"] = json!(5. / 12.);
    input
}

#[test]
fn comparator_trials_commit_pi_once() {
    let wave = run(analog_buck(), ANALOG_H, STOP);
    let [v, pi, gate] = ["VC_V", "PI_out", "CMP1_out"].map(|name| column(&wave, name));
    // In CCM each falling comparator edge rejects the full endpoint and
    // probes the electrical feedback again. Integrate once per accepted
    // boundary (right limit), including the shortened intervals.
    let mut rows = wave.rows().peekable();
    let mut previous = 0.;
    let mut integral = 5. / 12.;
    let mut falls = 0;
    let mut high = false;
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    while let Some(r) = rows.next() {
        if rows.peek().is_some_and(|next| next[0] == r[0]) {
            continue;
        }
        let tick = r[0] / ANALOG_H;
        if high && r[gate] == 0. && (tick - tick.round()).abs() > TIME_FRACTION {
            falls += 1;
        }
        high = r[gate] == 1.;
        let error = 5. - r[v];
        integral += 50. * error * (r[0] - previous);
        expected.push(("PI_out", r[0], integral + 0.02 * error));
        actual.push(("PI_out", r[0], r[pi]));
        previous = r[0];
    }
    compare("buck-analog-pi", 0., 1e-12, &expected, &actual).unwrap();
    assert_eq!(falls, 4, "buck-analog-pi CMP1_out off-grid falling edges");
}

fn power_trace(wave: &Waveform, sampled: bool) -> Vec<Event> {
    let channels = ["L1_A", "VC_V", "CMP1_out", "PI_out"].map(|name| (name, column(wave, name)));
    let mut trace = Vec::new();
    for r in wave.rows() {
        // Only the observer's own quarter-microsecond offsets may add rows.
        let cycle = r[0] * 1e6 - 0.25;
        if sampled && (cycle - cycle.round()).abs() < 1e-10 {
            continue;
        }
        trace.extend(channels.map(|(name, i)| (name, r[0], r[i])));
    }
    trace
}

#[test]
fn observation_only_samples_preserve_power_stage() {
    let mut input = analog_buck();
    let base = run(input.clone(), ANALOG_H, STOP);
    let expected = power_trace(&base, false);
    input["parts"]["D1"]["record"] = json!({"current":true,"voltage":true});
    let probes = run(input.clone(), ANALOG_H, STOP);
    compare(
        "buck-analog-pi + D1 probes",
        0.,
        0.,
        &expected,
        &power_trace(&probes, false),
    )
    .unwrap();

    input["parts"]["OBS"] = json!({"type":"sampler","parameters":{"soc":{
        "mode":"fixed","frequency_Hz":1000000,"phase_deg":90
    }},"record":{"output":true}});
    input["nets"]["feedback"]
        .as_array_mut()
        .unwrap()
        .push(json!("OBS.in"));
    let watched = run(input, ANALOG_H, STOP);
    let obs = column(&watched, "OBS_out");
    assert!(
        watched.rows().any(|r| r[0] == 0.25e-6 && r[obs] > 4.),
        "buck-analog-pi OBS_out missing first voltage sample at 0.25 us"
    );
    compare(
        "buck-analog-pi + OBS",
        0.,
        0.,
        &expected,
        &power_trace(&watched, true),
    )
    .unwrap();
}
