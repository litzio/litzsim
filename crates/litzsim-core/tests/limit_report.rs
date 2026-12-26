//! When control values are cut at a limit. Expected times follow from the
//! inputs: every step, period and value below is a binary fraction.
use litzsim_core::circuit::Document;
use litzsim_core::solver::{BlockLimits, LimitReport, LimitedQuantity, simulate_with_limits};
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

mod wave;
use wave::column;

const H: f64 = 1.0 / 1024.0;

fn simulate(circuit: &Value) -> (Waveform, LimitReport) {
    let document = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
    let mut limits = None;
    let (wave, ..) = simulate_with_limits(&document, &[], None, &mut limits, |_| false).unwrap();
    (wave, limits.unwrap())
}

/// Blocks wired as `source -> block`, one pair per entry, for 64 steps.
fn sources(pairs: &[(&str, Value, &str, Value)]) -> Value {
    let mut circuit = json!({
        "version": 26, "layout": {}, "parts": {}, "nets": {},
        "simulation": {"timeStep_s": H, "stopTime_s": 64.0 * H}
    });
    for (id, source, pin, block) in pairs {
        circuit["parts"][format!("S{id}")] = source.clone();
        circuit["parts"][*id] = block.clone();
        circuit["nets"][*id] = json!([format!("S{id}.out"), format!("{id}.{pin}")]);
    }
    circuit
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

fn step(at: f64, before: f64, after: f64) -> Value {
    json!({"type": "step", "parameters": {"stepTime_s": at, "before": before, "after": after}})
}

fn block<'a>(report: &'a LimitReport, id: &str) -> &'a BlockLimits {
    let found: Vec<_> = report.blocks.iter().filter(|b| b.part_id == id).collect();
    assert_eq!(found.len(), 1, "{id}: {report:?}");
    found[0]
}

/// Count, first and last time in steps, and the steps above and below.
fn steps(block: &BlockLimits) -> (u64, [f64; 4]) {
    let times = [block.first_s, block.last_s, block.above_s, block.below_s];
    (block.count, times.map(|time| time / H))
}

fn integrator(limit: f64, mode: &str) -> Value {
    json!({"type": "integrator", "parameters":
        {"initialValue": 0, "min": -limit, "max": limit, "limitMode": mode}})
}

#[test]
fn a_refused_increment_at_release_adds_no_time_to_the_output_report() {
    // At t=0 the output is 7/8 + u. At H, Ki=256 adds u/4 on
    // the left and is refused for either u. The right input is zero.
    for u in [1.0, 2.0] {
        for ki in [0, 256] {
            let pi = json!({"type":"pi","parameters":{
                "kp":1,"ki":ki,"initialIntegral":0.875,"min":"-inf","max":2
            }});
            let (_, report) = simulate(&sources(&[("PI", step(H, u, 0.), "in", pi)]));
            if u == 1.0 {
                assert!(report.blocks.is_empty());
            } else {
                assert_eq!(steps(block(&report, "PI")), (1, [0., 1., 1., 0.]));
            }
        }
    }
}

#[test]
fn only_values_that_were_cut_are_counted() {
    let duty = json!({"type": "dutyPwm", "parameters": {"frequency_Hz": 64}});
    let (_, report) = simulate(&sources(&[
        // One per step: 16 at step 16 equals the limit and step 17 is cut.
        ("I", constant(1024.0), "in", integrator(16.0, "clamp")),
        ("Wrap", constant(1024.0), "in", integrator(16.0, "wrap")),
        // Falls again from step 25, long before the end.
        (
            "Back",
            step(24.5 * H, 1024.0, -512.0),
            "in",
            integrator(16.0, "clamp"),
        ),
        (
            "PI",
            step(8.0 * H, 3.0, -5.0),
            "in",
            json!({"type": "pi", "parameters":
                {"kp": 1, "ki": 0, "initialIntegral": 0, "min": -4, "max": 3}}),
        ),
        (
            "Limiter",
            constant(9.0),
            "in",
            json!({"type": "limiter", "parameters": {"min": -1, "max": 1}}),
        ),
        ("Full", constant(1.0), "duty", duty.clone()),
        // Roundoff of a scaled command is not a cut.
        (
            "Round",
            constant(1.0 + 4.0 * f64::EPSILON),
            "duty",
            duty.clone(),
        ),
        // Read when the cycle at step 32 starts, not at the change.
        ("Late", step(20.0 * H, 0.5, 1.5), "duty", duty.clone()),
        ("Low", step(20.0 * H, -0.5, 0.5), "duty", duty),
        // Computed at each interrupt, two steps after the period starts.
        (
            "Digital",
            constant(1.5),
            "duty",
            json!({"type": "digitalPwm", "parameters": {
                "frequency_Hz": 64, "initialDuty": 0.5, "deadTime_s": H / 64.0,
                "isrDelay_s": 2.0 * H, "socEvent": "zero", "shadowLoad": "prd"
            }}),
        ),
    ]));
    assert_eq!(report.end_s, 64.0 * H);
    let ids: Vec<_> = report.blocks.iter().map(|b| b.part_id.as_str()).collect();
    assert_eq!(ids, ["Back", "Digital", "I", "PI", "Late", "Low"]);
    assert_eq!(steps(block(&report, "I")), (1, [17.0, 64.0, 47.0, 0.0]));
    assert_eq!(steps(block(&report, "Late")), (1, [32.0, 64.0, 32.0, 0.0]));
    assert_eq!(steps(block(&report, "Low")), (1, [0.0, 32.0, 0.0, 32.0]));
    assert_eq!(steps(block(&report, "PI")), (1, [8.0, 64.0, 0.0, 56.0]));
    assert_eq!(
        steps(block(&report, "Digital")),
        (1, [2.0, 64.0, 62.0, 0.0])
    );
    let back = block(&report, "Back");
    assert_eq!((back.count, back.first_s / H), (1, 17.0));
    assert!((24.0..=25.0).contains(&(back.last_s / H)), "{back:?}");
    assert!(back.until_end.is_none());

    let late = block(&report, "Late");
    assert_eq!(late.quantity, LimitedQuantity::Duty);
    assert_eq!((late.min, late.max), (Some(0.0), Some(1.0)));
    assert_eq!(late.until_end.unwrap().from_s, 32.0 * H);
    assert_eq!(late.timeline_percent.len(), 48);
    assert!(late.timeline_percent[..24].iter().all(|&share| share == 0));
    assert!(
        late.timeline_percent[24..]
            .iter()
            .all(|&share| share == 100)
    );
}

#[test]
fn an_unlimited_side_is_left_out_of_the_report() {
    let pi = json!({"type": "pi", "parameters":
        {"kp": 1, "ki": 0, "initialIntegral": 0, "min": "-inf", "max": 2}});
    let (_, report) = simulate(&sources(&[("PI", constant(3.0), "in", pi)]));
    let block = block(&report, "PI");
    assert_eq!((block.min, block.max), (None, Some(2.0)));
}

/// `PI` drives a PWM of period 16 steps and follows a pulse train of the same
/// period that ends at `until`. The run lasts 64 periods.
fn pulses(until: f64) -> BlockLimits {
    let mut circuit = sources(&[(
        "PI",
        json!({"type": "sum", "parameters": {"iconShape": "rectangular", "inputs": "++"}}),
        "in",
        json!({"type": "pi", "parameters":
            {"kp": 1, "ki": 0, "initialIntegral": 0, "min": -1, "max": 1.5}}),
    )]);
    circuit["simulation"]["stopTime_s"] = json!(1024.0 * H);
    circuit["parts"]["P"] =
        json!({"type": "pwm", "parameters": {"frequency_Hz": 64, "duty": 0.25}});
    circuit["parts"]["E"] = step(until, 1.0, 0.0);
    circuit["parts"]["Q"] = json!({"type": "dutyPwm", "parameters": {"frequency_Hz": 64}});
    circuit["nets"]["pulse"] = json!(["P.out", "SPI.in1"]);
    circuit["nets"]["enable"] = json!(["E.out", "SPI.in2"]);
    circuit["nets"]["duty"] = json!(["PI.out", "Q.duty"]);
    block(&simulate(&circuit).1, "PI").clone()
}

#[test]
fn cuts_repeated_each_period_last_to_the_end_unless_they_stop_two_periods_earlier() {
    // Cut for 4 of every 16 steps. The run stops 12 steps after a release.
    let block = pulses(2.0);
    assert_eq!(steps(&block), (64, [0.0, 1012.0, 256.0, 0.0]));
    let run = block.until_end.unwrap();
    assert_eq!((run.from_s, run.count), (0.0, 64));
    // The last release at step 980 leaves 44 steps, more than two periods.
    let block = pulses(984.0 * H);
    assert_eq!(steps(&block), (62, [0.0, 980.0, 248.0, 0.0]));
    assert!(block.until_end.is_none());
}

/// A block is judged by the switching it drives, not by the slowest PWM of
/// the circuit, and slow switching does not stretch a short cut to the end.
#[test]
fn slow_switching_does_not_make_a_short_cut_last_to_the_end() {
    let pwm =
        |frequency: f64| json!({"type": "dutyPwm", "parameters": {"frequency_Hz": frequency}});
    let pi = json!({"type": "pi", "parameters":
        {"kp": 1, "ki": 0, "initialIntegral": 0, "min": 0, "max": 0.75}});
    // The fast PWM has 16 steps per period and the slow one 256, a quarter of the run.
    let mut circuit = sources(&[
        ("Fast", step(968.0 * H, 1.0, 0.5), "in", pi.clone()),
        ("Slow", step(968.0 * H, 1.0, 0.5), "in", pi),
        // Read at step 512 and released at step 768, one period before the end.
        ("SlowPwm", step(600.0 * H, 1.5, 0.5), "duty", pwm(4.0)),
    ]);
    circuit["simulation"]["stopTime_s"] = json!(1024.0 * H);
    circuit["parts"]["FastLoad"] = pwm(64.0);
    circuit["parts"]["SlowLoad"] = pwm(4.0);
    circuit["nets"]["fast"] = json!(["Fast.out", "FastLoad.duty"]);
    circuit["nets"]["slow"] = json!(["Slow.out", "SlowLoad.duty"]);
    let (_, report) = simulate(&circuit);
    // 56 steps before the end: over two fast periods and over 5% of the run.
    for id in ["Fast", "Slow"] {
        let block = block(&report, id);
        assert_eq!(steps(block), (1, [0.0, 968.0, 968.0, 0.0]), "{id}");
        assert!(block.until_end.is_none(), "{id}: {block:?}");
    }
    let slow = block(&report, "SlowPwm");
    assert_eq!(steps(slow), (1, [0.0, 768.0, 768.0, 0.0]));
    assert!(slow.until_end.is_none(), "{slow:?}");
}

/// The 200 Hz PWM of this example only switches the load.
#[test]
fn a_load_pwm_does_not_make_a_startup_cut_last_to_the_end() {
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    assert_eq!(
        circuit["parts"]["LOAD"]["parameters"]["frequency_Hz"],
        200.0
    );
    circuit["parts"]["PI_V"]["parameters"]["max"] = json!(0.6);
    let (_, report) = simulate(&circuit);
    let block = block(&report, "PI_V");
    assert_eq!(block.count, 1);
    assert!(block.last_s < 1e-4 && report.end_s == 0.01, "{block:?}");
    assert!(block.until_end.is_none(), "{block:?}");
}

#[test]
fn an_earlier_cut_does_not_move_the_start_of_the_final_run() {
    // One cut at the start, then every value from step 48 on.
    let mut circuit = sources(&[(
        "D",
        json!({"type": "sum", "parameters": {"iconShape": "rectangular", "inputs": "++"}}),
        "duty",
        json!({"type": "dutyPwm", "parameters": {"frequency_Hz": 256}}),
    )]);
    circuit["parts"]["A"] = step(4.0 * H, 2.0, 0.5);
    circuit["parts"]["B"] = step(48.0 * H, 0.0, 1.0);
    circuit["nets"]["a"] = json!(["A.out", "SD.in1"]);
    circuit["nets"]["b"] = json!(["B.out", "SD.in2"]);
    let (_, report) = simulate(&circuit);
    let block = block(&report, "D");
    assert_eq!(steps(block), (2, [0.0, 64.0, 20.0, 0.0]));
    let run = block.until_end.unwrap();
    assert_eq!((run.from_s / H, run.count), (48.0, 1));
}

#[test]
fn a_phase_shift_pwm_reports_its_frequency_and_a_canceled_run_keeps_its_report() {
    let mut circuit = sources(&[(
        "PWM",
        step(8.0 * H, 128.0, 512.0),
        "frequency",
        json!({"type": "phaseShiftPwm", "parameters":
            {"deadTime_s": H / 64.0, "minFrequency_Hz": 64, "maxFrequency_Hz": 256}}),
    )]);
    circuit["parts"]["PH"] = constant(90.0);
    circuit["nets"]["phase"] = json!(["PH.out", "PWM.phase"]);
    // The cycle on the step keeps the frequency before it, so the limit is
    // reached one 128 Hz cycle later.
    let (_, report) = simulate(&circuit);
    let full = block(&report, "PWM");
    assert_eq!(full.quantity, LimitedQuantity::Frequency);
    assert_eq!((full.min, full.max), (Some(64.0), Some(256.0)));
    assert_eq!(steps(full), (1, [16.0, 64.0, 48.0, 0.0]));

    let document = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
    let mut limits = None;
    let result = simulate_with_limits(&document, &[], None, &mut limits, |time| time >= 32.0 * H);
    assert_eq!(result.unwrap_err().code, "simulationCanceled");
    let limits = limits.unwrap();
    assert_eq!(limits.end_s, 32.0 * H);
    assert_eq!(steps(block(&limits, "PWM")), (1, [16.0, 32.0, 16.0, 0.0]));
}

/// Switching edges, comparator roots and rejected trials split the steps here.
/// The recorded output of the PI is an independent measure of the cut time.
#[test]
fn retried_steps_are_counted_once() {
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/buck-analog-pi.litzsim")).unwrap();
    circuit["simulation"]["stopTime_s"] = json!(0.002);
    circuit["parts"]["PI"]["parameters"]["max"] = json!(0.4166);
    circuit["parts"]["PI"]["record"] = json!({"output": true});
    let (wave, report) = simulate(&circuit);
    let output = column(&wave, "PI_out");
    let carrier = circuit["parts"]["CAR1"]["parameters"]["frequency_Hz"].as_f64();
    let pause = 2.0 / carrier.unwrap();
    let (mut held, mut count, mut previous) = (0.0, 0, None::<(f64, bool)>);
    let (mut run, mut released) = (0.0, 0.0);
    for row in wave.rows() {
        let cut = row[output] == 0.4166;
        if let Some((time, true)) = previous {
            held += row[0] - time;
        }
        if cut && !previous.is_some_and(|(_, cut)| cut) {
            count += 1;
            if row[0] - released > pause {
                run = row[0];
            }
        }
        if !cut && previous.is_some_and(|(_, cut)| cut) {
            released = row[0];
        }
        previous = Some((row[0], cut));
    }
    let block = block(&report, "PI");
    assert!(count > 10, "the limit must be reached repeatedly: {count}");
    assert_eq!(block.count, count);
    assert!(
        (block.above_s - held).abs() < 1e-12,
        "{} {held}",
        block.above_s
    );
    assert_eq!(block.below_s, 0.0);
    // The PI drives a comparator, so two carrier periods bound a pause.
    assert_eq!(block.until_end.unwrap().from_s, run);
}
