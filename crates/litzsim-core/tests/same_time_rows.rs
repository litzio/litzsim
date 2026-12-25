//! Two rows at one time are the left and right limits of that time (#532).
//! Every signal in the left row is evaluated from the inputs just before the
//! event, and every signal in the right row from the inputs just after it.
//! The expected values below are derived by hand from the block equations.
//! Tests marked `#532` hold the rule that the recorder does not follow yet.
//! `simulate_with_sides` evaluates both sides beside the recorder. The `check_`
//! functions hold one set of expected values for the stored rows and for it.
//!
//! The control circuits run on a 1/4 s grid, so grid times and most values are
//! exact in binary and compare without a tolerance.
use litzsim_core::{
    circuit::{Document, batch::Resistances},
    solver::{
        BranchPoint,
        KeptReason::{self, *},
        SideRow,
        SideSupport::{self, *},
        SideTrace, simulate, simulate_observed, simulate_with_sides, simulate_with_warnings,
    },
    waves::{self, Waveform},
};
use serde_json::{Value, json};

mod wave;
use wave::column;

const GRID: f64 = 0.25;
const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
/// The default kernel narrows a natural switching time to this fraction of
/// the step (`ROOT_STEP_FRACTION` in the finite-switch kernel).
const ROOT_STEP_FRACTION: f64 = 1e-3;

fn document(value: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(value).unwrap()).unwrap()
}

fn block(kind: &str, parameters: Value) -> Value {
    json!({"type": kind, "parameters": parameters, "record": {"output": true}})
}

fn ramp(slope: f64) -> Value {
    block(
        "ramp",
        json!({"startTime_s": 0, "slope_per_s": slope, "finalValue": 100}),
    )
}

fn sum(inputs: &str) -> Value {
    block("sum", json!({"inputs": inputs, "iconShape": "round"}))
}

fn sampler(frequency: f64, phase_deg: f64) -> Value {
    block(
        "sampler",
        json!({"soc": {"mode": "fixed", "frequency_Hz": frequency, "phase_deg": phase_deg}}),
    )
}

fn circuit(parts: Value, nets: Value) -> Value {
    json!({
        "version": 32, "layout": {},
        "simulation": {"timeStep_s": GRID, "stopTime_s": 1.5},
        "parts": parts, "nets": nets
    })
}

fn run(value: &Value) -> Waveform {
    simulate(&document(value), || false).unwrap()
}

/// The left and right value of `name` at `time`. A single row is both.
#[track_caller]
fn sides(wave: &Waveform, time: f64, name: &str) -> [f64; 2] {
    let index = column(wave, name);
    let mut rows = wave.rows().filter(|row| row[0] == time);
    let left = rows.next().unwrap_or_else(|| panic!("no row at {time} s"));
    let right = rows.next_back().unwrap_or(left);
    [left[index], right[index]]
}

#[track_caller]
fn assert_near(actual: [f64; 2], expected: [f64; 2], tolerance: f64) {
    assert!(
        std::iter::zip(actual, expected).all(|(a, e)| (a - e).abs() <= tolerance),
        "left and right are {actual:?}, expected {expected:?} within {tolerance:e}"
    );
}

/// The two sides beside the stored rows of the same run.
struct Observed {
    wave: Waveform,
    trace: SideTrace,
}

/// Evaluate both sides of `value`. This changes nothing of the run itself, and
/// the trace repeats every stored row.
#[track_caller]
fn observe(value: &Value) -> Observed {
    let document = document(value);
    let mut times = [Vec::new(), Vec::new()];
    let (plain, warnings) = simulate_with_warnings(&document, |time| {
        times[0].push(time.to_bits());
        false
    })
    .unwrap();
    let mut trace = SideTrace::default();
    let (wave, same, _) = simulate_with_sides(&document, &mut trace, |time| {
        times[1].push(time.to_bits());
        false
    })
    .unwrap();
    assert!(rows(&plain) == rows(&wave));
    assert_eq!(times[0], times[1]);
    assert_eq!(warnings, same);
    assert_eq!(names(&wave), trace.channels);
    let stored = limits(&wave, &names(&wave));
    assert_eq!(stored.len(), trace.rows.len());
    for ((time, sides), row) in std::iter::zip(&stored, &trace.rows) {
        assert_eq!(time, &row.time);
        assert_eq!(
            sides,
            &row.recorded.each_ref().map(|side| bits(side)),
            "at {time} s"
        );
        for (i, support) in row.support.iter().enumerate() {
            if matches!(support, Kept(_)) {
                assert!((0..2).all(|side| row.values[side][i] == row.recorded[side][i]));
            }
        }
    }
    assert_eq!((trace.replays.mismatched, &trace.failure), (0, &None));
    Observed { wave, trace }
}

fn bits(values: &[f64]) -> Vec<u64> {
    values.iter().map(|value| value.to_bits()).collect()
}

impl Observed {
    #[track_caller]
    fn row(&self, time: f64) -> &SideRow {
        let mut rows = self.trace.rows.iter().filter(|row| row.time == time);
        let row = rows.next().unwrap_or_else(|| panic!("no row at {time} s"));
        assert!(rows.next().is_none(), "one entry holds both sides");
        row
    }

    #[track_caller]
    fn read(&self, time: f64, name: &str) -> ([f64; 2], SideSupport) {
        let channel = self.trace.channels.iter().position(|c| c == name).unwrap();
        let row = self.row(time);
        (
            row.values.each_ref().map(|side| side[channel]),
            row.support[channel],
        )
    }

    /// A reader for the `check_` functions that also requires `support`.
    fn reader(&self, support: SideSupport) -> impl Fn(f64, &str) -> [f64; 2] + '_ {
        move |time, name| {
            let (values, actual) = self.read(time, name);
            assert_eq!(actual, support, "{name} at {time} s");
            values
        }
    }
}

/// `RAMP` is t. `Z` holds 0 and captures the constant 10 at 1 s, and `W`
/// captures -10 at the same time.
fn ramp_and_samples() -> Value {
    circuit(
        json!({
            "RAMP": ramp(1.0),
            "TEN": block("constant", json!({"value": 10})),
            "NEG": block("constant", json!({"value": -10})),
            "Z": sampler(0.5, 180.0), "W": sampler(0.5, 180.0),
            "ONE": sum("++"), "BOTH": sum("+++"),
            "LIM": block("limiter", json!({"min": -100, "max": 0.875}))
        }),
        json!({
            "ramp": ["RAMP.out", "ONE.in1", "BOTH.in1"],
            "ten": ["TEN.out", "Z.in"], "neg": ["NEG.out", "W.in"],
            "z": ["Z.out", "ONE.in2", "BOTH.in2"], "w": ["W.out", "BOTH.in3"],
            "one": ["ONE.out", "LIM.in"]
        }),
    )
}

#[test]
#[ignore = "#532: a ramp gets a second row with its previous grid value (step 2)"]
fn continuous_signal_has_one_value_at_each_time() {
    let wave = run(&circuit(json!({"RAMP": ramp(1.0)}), json!({})));
    check_continuous(wave.rows().map(|row| [row[0], row[1]]).collect());
}

fn check_continuous(time_and_value: Vec<[f64; 2]>) {
    // t is continuous, so every row at time t holds t. No time has an event
    // before the 100 s corner, so no time has two rows.
    for [time, value] in &time_and_value {
        assert_eq!(value, time, "{time_and_value:?}");
    }
    assert!(time_and_value.is_sorted_by(|a, b| a[0] < b[0]));
}

#[test]
fn observed_continuous_signal_has_one_value_at_each_time() {
    let observed = observe(&circuit(json!({"RAMP": ramp(1.0)}), json!({})));
    let mut rows = Vec::new();
    for row in &observed.trace.rows {
        assert!(!row.pair() && !row.kept_pair());
        assert_eq!(row.support, [Evaluated]);
        rows.push([row.time, row.values[0][0]]);
        if row.values[0] != row.values[1] {
            rows.push([row.time, row.values[1][0]]);
        }
    }
    // Every grid time from 0 to 3/2 s is present.
    assert!(
        rows.iter()
            .map(|row| row[0])
            .eq((0..=6).map(|k| k as f64 * GRID))
    );
    check_continuous(rows);
}

#[test]
fn held_outputs_step_at_their_own_event() {
    let mut value = ramp_and_samples();
    // CLOCKED inherits the 2 Hz ticks of SLOW. With kp = ki = 1 and the
    // nominal 1/2 s period: x = 0, 1/2, 1 at 0, 1/2, 1 s, so I = 0, 1/4, 3/4
    // and x + I = 0, 3/4, 7/4. The 3/4 s grid row lies between two ticks.
    value["parts"]["SLOW"] = sampler(2.0, 0.0);
    value["parts"]["CLOCKED"] = block(
        "pi",
        json!({"kp": 1, "ki": 1, "initialIntegral": 0, "min": "-inf", "max": "inf"}),
    );
    value["parts"]["STEP"] = block("step", json!({"stepTime_s": 1, "before": 2, "after": 5}));
    value["nets"]["ramp"]
        .as_array_mut()
        .unwrap()
        .push(json!("SLOW.in"));
    value["nets"]["slow"] = json!(["SLOW.out", "CLOCKED.in"]);
    let wave = run(&value);
    // The captured, computed and scheduled values keep the value before the
    // event in the left row. They are not evaluated again from left inputs.
    assert_eq!(sides(&wave, 1.0, "Z_out"), [0.0, 10.0]);
    assert_eq!(sides(&wave, 1.0, "W_out"), [0.0, -10.0]);
    assert_eq!(sides(&wave, 1.0, "STEP_out"), [2.0, 5.0]);
    assert_eq!(sides(&wave, 1.0, "SLOW_out"), [0.5, 1.0]);
    assert_eq!(sides(&wave, 0.75, "CLOCKED_out"), [0.75, 0.75]);
    assert_eq!(sides(&wave, 1.0, "CLOCKED_out"), [0.75, 1.75]);
}

#[test]
#[ignore = "#532: the left ramp and its sum are the values of the previous boundary (step 2)"]
fn ramp_plus_sample_is_summed_on_each_side() {
    let wave = run(&ramp_and_samples());
    check_ramp_plus_sample(|time, name| sides(&wave, time, name));
}

fn check_ramp_plus_sample(read: impl Fn(f64, &str) -> [f64; 2]) {
    // Left: 1 + 0. Right: 1 + 10.
    assert_eq!(
        ["RAMP_out", "ONE_out"].map(|name| read(1.0, name)),
        [[1.0, 1.0], [1.0, 11.0]]
    );
}

#[test]
#[ignore = "#532: the left sum is the value of the previous boundary (step 2)"]
fn cancelling_samples_leave_their_sum_continuous() {
    let wave = run(&ramp_and_samples());
    check_cancelling_samples(|time, name| sides(&wave, time, name));
}

fn check_cancelling_samples(read: impl Fn(f64, &str) -> [f64; 2]) {
    // Left: 1 + 0 + 0. Right: 1 + 10 - 10. Both samples step, the sum does not.
    assert_eq!(read(1.0, "BOTH_out"), [1.0, 1.0]);
}

#[test]
#[ignore = "#532: the left limiter output is the value of the previous boundary (step 2)"]
fn limiter_hides_a_step_of_its_input() {
    let wave = run(&ramp_and_samples());
    check_limiter(|time, name| sides(&wave, time, name));
}

fn check_limiter(read: impl Fn(f64, &str) -> [f64; 2]) {
    // The input steps from 1 to 11. Both sides lie above the 7/8 limit, which
    // the ramp reached inside the last grid interval.
    assert_eq!(
        ["ONE_out", "LIM_out"].map(|name| read(1.0, name)),
        [[1.0, 11.0], [0.875, 0.875]]
    );
}

#[test]
fn observed_sums_and_limits_follow_the_inputs_of_each_side() {
    let observed = observe(&ramp_and_samples());
    let read = observed.reader(Evaluated);
    check_ramp_plus_sample(&read);
    check_cancelling_samples(&read);
    check_limiter(&read);
    // Only the samples at 1 s step, so no other time needs two rows.
    for row in &observed.trace.rows {
        assert_eq!(row.pair(), row.time == 1.0, "at {} s", row.time);
    }
}

#[test]
#[ignore = "#532: the left sawtooth is the value of the previous boundary (step 2)"]
fn sawtooth_resets_from_its_peak() {
    let wave = run(&sawtooth());
    check_sawtooth(|time, name| sides(&wave, time, name));
}

#[test]
fn observed_sawtooth_resets_from_its_peak() {
    let observed = observe(&sawtooth());
    check_sawtooth(observed.reader(Evaluated));
    assert!(observed.row(1.0).pair() && !observed.row(0.75).pair());
}

fn sawtooth() -> Value {
    circuit(
        json!({
            "SAW": block("carrier", json!({
                "waveform": 1, "frequency_Hz": 1, "amplitude_pp": 1, "offset": 0.5, "phase_deg": 0
            })),
            "TWICE": block("gain", json!({"gain": 2}))
        }),
        json!({"saw": ["SAW.out", "TWICE.in"]}),
    )
}

fn check_sawtooth(read: impl Fn(f64, &str) -> [f64; 2]) {
    // One 1 Hz period from 0 to 1 resets at 1 s. The gain doubles each side.
    assert_eq!(
        ["SAW_out", "TWICE_out"].map(|name| read(1.0, name)),
        [[1.0, 0.0], [2.0, 0.0]]
    );
}

/// u(t) = t + 2·1(t ≥ 1) drives `parts`, so u(1⁻) = 1 and u(1⁺) = 3, and its
/// integral at 1 s is 1/2.
fn ramp_with_step(mut parts: Value) -> Value {
    let mut input = vec![json!("U.out")];
    input.extend(
        parts
            .as_object()
            .unwrap()
            .keys()
            .map(|id| json!(format!("{id}.in"))),
    );
    parts["RAMP"] = ramp(1.0);
    parts["STEP"] = block("step", json!({"stepTime_s": 1, "before": 0, "after": 2}));
    parts["U"] = sum("++");
    circuit(
        parts,
        json!({"ramp": ["RAMP.out", "U.in1"], "step": ["STEP.out", "U.in2"], "u": input}),
    )
}

#[test]
#[ignore = "#532: the left PI output is the value of the previous boundary (step 2)"]
fn pi_steps_by_its_proportional_term_and_saturates() {
    let wave = run(&stepped_pis());
    check_stepped_pis(|time, name| sides(&wave, time, name));
}

fn pi(max: Value) -> Value {
    block(
        "pi",
        json!({"kp": 8, "ki": 1, "initialIntegral": 0, "min": "-inf", "max": max}),
    )
}

fn stepped_pis() -> Value {
    ramp_with_step(json!({
        "FREE": pi(json!("inf")), "ENTERS": pi(json!(10)), "CUT": pi(json!(7))
    }))
}

fn check_stepped_pis(read: impl Fn(f64, &str) -> [f64; 2]) {
    // kp = 8, ki = 1. The integral is 1/2 on both sides, so the output before
    // the limits is 8·1 + 1/2 = 8.5 and 8·3 + 1/2 = 24.5.
    // The PI integrates with the rectangle rule. For a rising input its error
    // is at most h·ki·(u(1⁺) - u(0)), whichever side of the step it reads.
    let rectangle = GRID * 3.0;
    let free = read(1.0, "FREE_out");
    let enters = read(1.0, "ENTERS_out");
    let cut = read(1.0, "CUT_out");
    println!("FREE {free:?}, ENTERS {enters:?}, CUT {cut:?}");
    // A limit between the two sides cuts the right one. A limit below both
    // sides hides the step.
    assert_eq!([enters[1], cut[1]], [10.0, 7.0]);
    assert_near(free, [8.5, 24.5], rectangle);
    assert_near(enters, [8.5, 10.0], rectangle);
    assert_eq!(cut, [7.0, 7.0]);
}

#[test]
#[ignore = "#532: the left output is the value of the previous boundary (step 2)"]
fn transfer_function_steps_by_its_direct_feedthrough() {
    let wave = run(&ramp_with_step(json!({"TF": lead()})));
    check_stepped_transfer_function(|time, name| sides(&wave, time, name));
}

fn lead() -> Value {
    block(
        "transferFunction",
        json!({"numerator": [4, 1], "denominator": [1, 0]}),
    )
}

fn check_stepped_transfer_function(read: impl Fn(f64, &str) -> [f64; 2]) {
    // (4s + 1)/s = 4 + 1/s. The integral is 1/2 on both sides, so the output
    // is 4·1 + 1/2 = 4.5 and 4·3 + 1/2 = 12.5.
    // The trapezoidal rule is exact for the ramp. Reading u(1⁺) at the end of
    // the last interval adds at most h/2 times the step of 2.
    let trapezoid = GRID / 2.0 * 2.0;
    assert_near(read(1.0, "TF_out"), [4.5, 12.5], trapezoid);
}

#[test]
fn observed_states_share_the_accepted_integral() {
    // The accepted update reads u(1⁺) = 3 over the whole last interval. The PI
    // integral is 1/4·(1/4 + 1/2 + 3/4) = 3/8 before it, and 9/8 after it. The
    // trapezoidal integral is 1/2 plus h/2 times the step of 2, or 3/4. Both
    // sides share it and differ only by kp·2 = 16 or 4·2 = 8.
    let observed = observe(&stepped_pis());
    let read = observed.reader(Pending);
    check_stepped_pis(&read);
    assert_eq!(read(1.0, "FREE_out"), [9.125, 25.125]);
    assert_eq!(read(1.0, "ENTERS_out"), [9.125, 10.0]);
    assert!(observed.row(1.0).pair() && !observed.row(0.75).pair());
    let observed = observe(&ramp_with_step(json!({"TF": lead()})));
    let read = observed.reader(Pending);
    check_stepped_transfer_function(&read);
    assert_eq!(read(1.0, "TF_out"), [4.75, 12.75]);
    assert!(observed.row(1.0).pair() && !observed.row(0.75).pair());
}

#[test]
fn a_later_step_changes_the_accepted_left_state_but_no_sample() {
    // Two circuits share their past and differ only in the step at 1 s. Three
    // choices of the state on the left side of 1 s differ here:
    //   accepted: the integral that the update used, shared by both sides
    //   sampled:  the left inputs on the left, the accepted value on the right
    //   before:   the state from the left inputs, shared by both sides
    // Only `before` keeps the past the same and the integral continuous. It is
    // checked against the samples and is not what the solver accepts, so the
    // accepted values are marked `Pending` and never count as confirmed.
    let circuit = |step: f64| {
        let mut value = ramp_with_step(json!({
            "PI": pi(json!("inf")), "NINE": pi(json!(9)), "TF": lead(),
            "I": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"}))
        }));
        value["parts"]["STEP"]["parameters"]["after"] = json!(step);
        for id in ["PI", "NINE", "TF", "I"] {
            let sample = format!("Z{id}");
            value["parts"][&sample] = sampler(0.5, 180.0);
            value["nets"][format!("out{id}")] =
                json!([format!("{id}.out"), format!("{sample}.in")]);
        }
        observe(&value)
    };
    let [flat, stepped] = [0.0, 2.0].map(circuit);
    // By hand: u(1⁻) = 1 and the integral from the left inputs is 5/8 for the
    // rectangle rule and 1/2 for the trapezoidal rule.
    let before = [8.625, 8.625, 4.5, 0.625];
    let jump = [16.0, 0.375, 8.0, 0.0];
    let accepted = [[9.125, 25.125], [9.0, 9.0], [4.75, 12.75], [1.125, 1.125]];
    for (i, id) in ["PI", "NINE", "TF", "I"].into_iter().enumerate() {
        let sampled = |run: &Observed| run.read(1.0, &format!("Z{id}_out")).0[1];
        assert_eq!([sampled(&flat), sampled(&stepped)], [before[i]; 2], "{id}");
        // Without a step the three choices are one value.
        assert_eq!(
            flat.read(1.0, &format!("{id}_out")),
            ([before[i]; 2], Evaluated)
        );
        let (values, support) = stepped.read(1.0, &format!("{id}_out"));
        assert_eq!((values, support), (accepted[i], Pending), "{id}");
        assert_ne!(values[0], sampled(&stepped), "{id}: a causal left side");
        let stored = sides(&stepped.wave, 1.0, &format!("{id}_out"))[1];
        assert_eq!(values[1], stored, "{id}: the accepted right side");
        // `before` on both sides also steps by the direct path alone.
        let right = before[i] + jump[i];
        println!(
            "{id}: accepted {values:?}, sampled [{}, {stored}], before [{}, {right}]",
            before[i], before[i]
        );
        if id == "I" {
            // The sampled left side would draw a step of h·2 = 1/2 in an
            // integral that has none.
            assert_eq!(stored - before[i], 0.5);
        }
        // The next update starts again from the accepted state.
        let (next, support) = stepped.read(1.25, &format!("{id}_out"));
        assert_eq!((next[0], support), (next[1], Evaluated), "{id}");
    }
}

/// `E` is 16·t volts. `Q` connects it to 1 kΩ until its PWM falls at 1/2 s.
/// `VM` measures the load, `VS` has a gain of 3 and `Z` samples `VS` at 1/2 s.
fn switched_ramp() -> Value {
    circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "RAMP": ramp(1.0),
            "E": {"type": "signalVoltage", "parameters": {"gain": 16}},
            "PWM": block("pwm", json!({"frequency_Hz": 1, "duty": 0.5})),
            "Q": {"type": "nmos", "parameters": {}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "VM": {"type": "voltmeter", "parameters": {}},
            "VS": block("voltageSensor", json!({"gain": 3})),
            "Z": sampler(1.0, 180.0)
        }),
        json!({
            "ground": ["GND.ref", "E.n", "R.n", "VM.n", "VS.n"],
            "command": ["RAMP.out", "E.in"], "input": ["E.p", "Q.d"],
            "load": ["Q.s", "R.p", "VM.p", "VS.p"],
            "gate": ["PWM.out", "Q.g"], "sense": ["VS.out", "Z.in"]
        }),
    )
}

/// The load voltage on each side of the 1/2 s edge. 16·(1/2) = 8 V divides
/// between the switch and the 1 kΩ load.
fn load_at_the_edge() -> [f64; 2] {
    [SWITCH_ON_OHMS, SWITCH_OFF_OHMS].map(|ohms| 8.0 * 1000.0 / (1000.0 + ohms))
}

/// Room for rounding in a solution whose resistances span twelve decades.
const DIVIDER_ROUNDING_V: f64 = 1e-9;

#[test]
fn sampler_captures_the_voltage_before_the_switch_opens() {
    let wave = run(&switched_ramp());
    let load = load_at_the_edge();
    assert_eq!(sides(&wave, 0.5, "PWM_out"), [1.0, 0.0]);
    assert_near(sides(&wave, 0.5, "VM_V"), load, DIVIDER_ROUNDING_V);
    // The meter falls to 0.8 mV while the sample keeps three times the
    // voltage before the edge.
    let captured = sides(&wave, 0.5, "Z_out");
    assert_near(captured, [0.0, 3.0 * load[0]], 3.0 * DIVIDER_ROUNDING_V);
    assert_eq!(captured[1], 3.0 * sides(&wave, 0.5, "VM_V")[0]);
}

#[test]
#[ignore = "#532: the left sensor output is the value of the previous boundary (step 2)"]
fn sensor_reads_the_left_electrical_solution_in_the_left_row() {
    let wave = run(&switched_ramp());
    check_left_sensor(|time, name| sides(&wave, time, name));
}

fn check_left_sensor(read: impl Fn(f64, &str) -> [f64; 2]) {
    let left = [read(0.5, "VS_out")[0], 3.0 * read(0.5, "VM_V")[0]];
    assert_near(
        left,
        [3.0 * load_at_the_edge()[0]; 2],
        3.0 * DIVIDER_ROUNDING_V,
    );
}

#[test]
#[ignore = "#532: the right sensor output is the value captured before the edge (step 2)"]
fn sensor_reads_the_right_electrical_solution_in_the_right_row() {
    let wave = run(&switched_ramp());
    check_right_sensor(|time, name| sides(&wave, time, name));
}

fn check_right_sensor(read: impl Fn(f64, &str) -> [f64; 2]) {
    let right = [read(0.5, "VS_out")[1], 3.0 * read(0.5, "VM_V")[1]];
    assert_near(
        right,
        [3.0 * load_at_the_edge()[1]; 2],
        3.0 * DIVIDER_ROUNDING_V,
    );
}

#[test]
fn observed_controls_read_the_sensor_of_each_side() {
    // CONT reads the sensor itself and CLOCK the sample of it. LOOP is the
    // feedback loop y' = PI(VS - y).
    let mut value = switched_ramp();
    let gains = |ki: f64| {
        block(
            "pi",
            json!({"kp": 2, "ki": ki, "initialIntegral": 0, "min": "-inf", "max": "inf"}),
        )
    };
    value["parts"]["CONT"] = gains(1.0);
    value["parts"]["CLOCK"] = gains(0.0);
    value["parts"]["ERR"] = sum("+-");
    value["parts"]["LOOP"] = gains(1.0);
    value["parts"]["Y"] = block(
        "integrator",
        json!({"initialValue": 0, "min": "-inf", "max": "inf"}),
    );
    value["nets"]["sense"] = json!(["VS.out", "Z.in", "CONT.in", "ERR.in1"]);
    value["nets"]["held"] = json!(["Z.out", "CLOCK.in"]);
    value["nets"]["error"] = json!(["ERR.out", "LOOP.in"]);
    value["nets"]["rate"] = json!(["LOOP.out", "Y.in"]);
    value["nets"]["back"] = json!(["Y.out", "ERR.in2"]);
    let observed = observe(&value);
    let read = observed.reader(Evaluated);
    check_left_sensor(&read);
    check_right_sensor(&read);
    assert!(observed.row(0.5).switched && observed.row(0.5).pair());
    // The integral over the two intervals is 1/4·(1/2 + 1) of the left value.
    let [left, right] = load_at_the_edge().map(|volts| 3.0 * volts);
    let integral = GRID * 1.5 * left;
    let expected = [2.0 * left + integral, 2.0 * right + integral];
    assert_near(read(0.5, "CONT_out"), expected, 1e-8);
    // The clocked PI holds what it computed from the sample before the edge.
    assert_near(read(0.5, "CLOCK_out"), [0.0, 2.0 * left], 1e-8);
    // The state of the loop has one value. Its PI steps by kp times the step
    // of the sensor, from the value that the solver accepted.
    let state = read(0.5, "Y_out");
    assert_eq!(state[0], state[1]);
    let inner = read(0.5, "LOOP_out");
    assert_eq!(inner[0], sides(&observed.wave, 0.5, "LOOP_out")[1]);
    assert_near([inner[1] - inner[0]; 2], [2.0 * (right - left); 2], 1e-8);
    assert!(observed.trace.replays.reproduced > 0 && observed.trace.replays.unverified > 0);
}

/// `E` is t - 0.6 volts and drives a diode into 1 kΩ, so the diode turns on at
/// 0.6 s, between the grid times 1/2 and 3/4 s, without a control event.
/// `VS` reads the unrelated source `F` of t volts.
fn natural_turn_on() -> (Waveform, f64) {
    let wave = run(&turn_on_circuit());
    let turn_on = turn_on_time(&wave);
    (wave, turn_on)
}

fn turn_on_circuit() -> Value {
    circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "RAMP": ramp(1.0),
            "LEVEL": block("constant", json!({"value": 0.6})),
            "SHIFT": sum("+-"),
            "E": {"type": "signalVoltage", "parameters": {}},
            "D": {"type": "diode", "parameters": {}, "record": {"current": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "F": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
            "RF": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "VS": block("voltageSensor", json!({"gain": 3})),
            "Z": sampler(2.0, 0.0),
            "ONE": block("constant", json!({"value": 1})),
            "COUNT": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"}))
        }),
        json!({
            "ground": ["GND.ref", "E.n", "R.n", "F.n", "RF.n", "VS.n"],
            "ramp": ["RAMP.out", "SHIFT.in1", "F.in", "Z.in"],
            "level": ["LEVEL.out", "SHIFT.in2"], "shift": ["SHIFT.out", "E.in"],
            "input": ["E.p", "D.a"], "load": ["D.k", "R.p"],
            "free": ["F.p", "RF.p", "VS.p"], "one": ["ONE.out", "COUNT.in"]
        }),
    )
}

fn turn_on_time(wave: &Waveform) -> f64 {
    let turn_on = wave
        .rows()
        .map(|row| row[0])
        .find(|&time| 0.5 < time && time < 0.75)
        .expect("a row at the diode turn-on");
    assert!((turn_on - 0.6).abs() <= 2.0 * GRID * ROOT_STEP_FRACTION);
    turn_on
}

#[test]
fn natural_turn_on_advances_no_control() {
    let (wave, turn_on) = natural_turn_on();
    // Z captured t at 1/2 s and has its next tick at 1 s.
    assert_eq!(sides(&wave, turn_on, "Z_out"), [0.5, 0.5]);
    // The integral of 1 is t. An extra update at the turn-on would show here.
    for time in [0.5, 0.75, 1.0] {
        assert_eq!(sides(&wave, time, "COUNT_out")[1], time);
    }
    // The electrical rows belong to the turn-on itself.
    assert_near(sides(&wave, turn_on, "F_V"), [turn_on; 2], 1e-12);
    // At 3/4 s the diode carries 0.15 V over the load and its own resistance.
    let current = 0.15 / (1000.0 + SWITCH_ON_OHMS);
    assert_near(sides(&wave, 0.75, "D_A"), [current; 2], 1e-12);
}

#[test]
#[ignore = "#532: time sources and sensors keep the previous boundary's values at a natural switching (step 2)"]
fn natural_turn_on_reads_time_sources_and_sensors_at_its_own_time() {
    let (wave, time) = natural_turn_on();
    check_turn_on(time, |time, name| sides(&wave, time, name));
}

fn check_turn_on(time: f64, read: impl Fn(f64, &str) -> [f64; 2]) {
    // Nothing in the control graph steps, so both rows hold t, t - 0.6 and 3t.
    let values = ["RAMP_out", "SHIFT_out", "VS_out"].map(|name| read(time, name));
    let expected = [time, time - 0.6, 3.0 * time];
    println!("at {time} s: {values:?}");
    for (value, expected) in std::iter::zip(values, expected) {
        assert_near(value, [expected; 2], 1e-12);
    }
}

/// `AREA` integrates t with the rectangle rule and `SQUARE` integrates t² with
/// the trapezoidal rule. Both depend on how an interval is divided.
fn add_uneven_integrals(value: &mut Value) {
    value["parts"]["AREA"] = block(
        "integrator",
        json!({"initialValue": 0, "min": "-inf", "max": "inf"}),
    );
    value["parts"]["POWER"] = block("multiply", json!({"inputs": "**", "iconShape": "round"}));
    value["parts"]["SQUARE"] = block(
        "transferFunction",
        json!({"numerator": [1], "denominator": [1, 0]}),
    );
    let ramp = value["nets"]["ramp"].as_array_mut().unwrap();
    ramp.extend(["AREA.in", "POWER.in1", "POWER.in2"].map(Value::from));
    value["nets"]["power"] = json!(["POWER.out", "SQUARE.in"]);
}

/// The updates at 1/4, 1/2 and 3/4 s give 1/4·(1/4 + 1/2 + 3/4) = 3/8 for t and
/// 1/4·(1/16 + 1/4 + 9/32) = 19/128 for t². One more update at `extra` changes
/// the first by (extra - 1/2)·(3/4 - extra) and the second by an eighth of that.
#[track_caller]
fn assert_no_extra_update(observed: &Observed, extra: f64) {
    let missing = (extra - 0.5) * (0.75 - extra);
    assert!(missing > 0.01, "an extra update would show");
    for (name, value) in [("AREA_out", 0.375), ("SQUARE_out", 0.1484375)] {
        assert_eq!(sides(&observed.wave, 0.75, name)[1], value);
        assert_eq!(observed.read(0.75, name), ([value; 2], Evaluated));
    }
}

#[test]
fn observed_turn_on_advances_no_control() {
    let mut value = turn_on_circuit();
    add_uneven_integrals(&mut value);
    let observed = observe(&value);
    let time = turn_on_time(&observed.wave);
    check_turn_on(time, observed.reader(Evaluated));
    // The states are read at the turn-on from the update at 1/2 s.
    let read = observed.reader(Evaluated);
    let elapsed = time - 0.5;
    assert_eq!(read(time, "COUNT_out"), [0.5 + elapsed; 2]);
    assert_eq!(read(time, "AREA_out"), [0.1875 + time * elapsed; 2]);
    // The junction switched although no recorded output steps by more than the
    // diode current.
    assert!(observed.row(time).switched && observed.row(time).pair());
    assert_no_extra_update(&observed, time);
    assert!(observed.trace.replays.idle > 0);
}

/// `Z` captures the constant 10 and `T` captures t at 5/8 s, halfway between
/// two grid times. Neither drives an electrical part, so the step is not split.
fn observation_between_grid_times() -> Value {
    circuit(
        json!({
            "RAMP": ramp(1.0), "TEN": block("constant", json!({"value": 10})),
            "Z": sampler(0.5, 112.5), "T": sampler(0.5, 112.5), "SUM": sum("++")
        }),
        json!({
            "ramp": ["RAMP.out", "SUM.in1", "T.in"], "ten": ["TEN.out", "Z.in"],
            "z": ["Z.out", "SUM.in2"]
        }),
    )
}

#[test]
fn observation_captures_its_input_at_its_own_time() {
    let wave = run(&observation_between_grid_times());
    assert_eq!(sides(&wave, 0.625, "Z_out"), [0.0, 10.0]);
    assert_eq!(sides(&wave, 0.625, "T_out"), [0.0, 0.625]);
}

#[test]
#[ignore = "#532: the ramp and the left sum keep the previous boundary's values (step 2)"]
fn observation_reads_both_sides_at_its_own_time() {
    let wave = run(&observation_between_grid_times());
    check_observation(|time, name| sides(&wave, time, name));
}

fn check_observation(read: impl Fn(f64, &str) -> [f64; 2]) {
    // Left: 5/8 + 0. Right: 5/8 + 10.
    assert_eq!(
        ["RAMP_out", "SUM_out"].map(|name| read(0.625, name)),
        [[0.625, 0.625], [0.625, 10.625]]
    );
}

#[test]
fn observed_event_between_grid_times_reads_its_own_time() {
    // IN is a PI behind the sample T. TWICE captures t again at 11/16 s.
    let mut value = observation_between_grid_times();
    add_uneven_integrals(&mut value);
    value["parts"]["LAG"] = lead();
    value["nets"]["sample"] = json!(["T.out", "LAG.in"]);
    value["parts"]["AGAIN"] = sampler(0.5, 123.75);
    value["nets"]["ramp"]
        .as_array_mut()
        .unwrap()
        .push(json!("AGAIN.in"));
    let observed = observe(&value);
    let read = observed.reader(Evaluated);
    check_observation(&read);
    assert!(observed.row(0.625).pair() && !observed.row(0.625).switched);
    // The interval starts at the update at 1/2 s for both events.
    assert_eq!(read(0.625, "AREA_out"), [0.1875 + 0.625 * 0.125; 2]);
    assert_eq!(read(0.6875, "AREA_out"), [0.1875 + 0.6875 * 0.1875; 2]);
    assert_no_extra_update(&observed, 0.625);
    // The sample moves the direct path of LAG by 4·5/8. The solver advances its
    // state with the new input over the whole interval, so this is `Pending`.
    // The next event then has no trajectory to continue until the update.
    assert_eq!(observed.read(0.625, "LAG_out"), ([0.0, 2.5], Pending));
    assert_eq!(observed.read(0.6875, "LAG_out").1, Kept(BrokenTrajectory));
    assert_eq!(observed.read(1.0, "LAG_out").1, Evaluated);
}

#[test]
fn a_rejected_integral_leaves_no_trajectory_to_read() {
    // The update at 1/4 s computes 0.9 + 1/4 and cuts the output to 1, but the
    // limit rejects the increment. A sample 0.01 s after 1/2 s then evaluates
    // 0.9 + 0.01. That fall is not a motion of the output.
    let pi = |max: Value| {
        block(
            "pi",
            json!({"kp": 0, "ki": 1, "initialIntegral": 0.9, "min": 0, "max": max}),
        )
    };
    let observed = observe(&circuit(
        json!({
            "ONE": block("constant", json!({"value": 1})),
            "CUT": pi(json!(1)), "FREE": pi(json!("inf")),
            "Z": sampler(0.5, 0.51 * 180.0), "BEHIND": block("gain", json!({"gain": 2}))
        }),
        json!({"one": ["ONE.out", "CUT.in", "FREE.in"], "cut": ["CUT.out", "Z.in", "BEHIND.in"]}),
    ));
    let time = observed
        .trace
        .rows
        .iter()
        .map(|row| row.time)
        .find(|time| *time > 0.5)
        .unwrap();
    assert!((time - 0.51).abs() < 1e-12);
    let captured = observed.read(time, "Z_out").0[1];
    assert!((captured - 0.91).abs() < 1e-12);
    for (name, value) in [("CUT_out", 1.0), ("BEHIND_out", 2.0)] {
        assert_eq!(
            observed.read(time, name),
            ([value; 2], Kept(BrokenTrajectory))
        );
        // The update itself repeats its cut output from the shared integral.
        assert_eq!(observed.read(0.75, name), ([value; 2], Evaluated));
    }
    let (free, support) = observed.read(time, "FREE_out");
    assert_eq!(support, Evaluated);
    assert_near(free, [1.41; 2], 1e-12);
}

#[test]
fn jumps_at_unlocated_times_add_no_event() {
    // Four outputs jump between the grid times 3/4 and 1 s: theta wraps at
    // 1 - 72/360 = 0.8 s, and at 7/8 s the integral of 1 wraps, the angle of
    // (-1, t - 7/8) goes from -π to π and sign(t - 7/8) goes from -1 to 1. The
    // solver does not search for these times. This test keeps that
    // approximation, and does not fix the values at 1 s.
    let wave = run(&unlocated_jumps());
    assert!(wave.rows().all(|row| row[0] <= 0.75 || row[0] >= 1.0));
    let turn = std::f64::consts::TAU;
    let [theta, integral, angle] =
        ["V_theta", "I_out", "ANGLE_out"].map(|name| column(&wave, name));
    for row in wave.rows() {
        assert!((0.0..turn).contains(&row[theta]));
        assert!((0.0..0.875).contains(&row[integral]));
        assert!((-turn / 2.0..=turn / 2.0).contains(&row[angle]));
    }
    // Each output did jump: the first two fall and the others rise.
    let change = |name| sides(&wave, 1.25, name)[1] - sides(&wave, 0.5, name)[1];
    assert!(change("V_theta") < 0.0 && change("I_out") < 0.0);
    assert!(change("ANGLE_out") > turn / 2.0);
    assert_eq!(change("SIGN_out"), 2.0);
}

fn unlocated_jumps() -> Value {
    circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "V": {"type": "sine", "parameters": {
                "amplitude_V": 1, "frequency_Hz": 1, "phase_deg": 72, "thetaOutput": "zeroToTwoPi"
            }, "record": {"output": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "ONE": block("constant", json!({"value": 1})),
            "I": block("integrator", json!({
                "initialValue": 0, "min": 0, "max": 0.875, "limitMode": "wrap"
            })),
            "RAMP": ramp(1.0), "LEVEL": block("constant", json!({"value": 0.875})),
            "Y": sum("+-"), "X": block("constant", json!({"value": -1})),
            "ANGLE": block("atan2", json!({})),
            "SIGN": block("mathFunction", json!({"inputCount": 1, "expression": "sign(x1)"}))
        }),
        json!({
            "ground": ["GND.ref", "V.n", "R.n"], "supply": ["V.p", "R.p"],
            "one": ["ONE.out", "I.in"], "ramp": ["RAMP.out", "Y.in1"],
            "level": ["LEVEL.out", "Y.in2"], "y": ["Y.out", "ANGLE.y", "SIGN.in1"], "x": ["X.out", "ANGLE.x"]
        }),
    )
}

#[test]
fn observed_unlocated_jumps_keep_their_recorded_values() {
    // MIX = sign(t - 7/8) + t is recorded as [-1 + 3/4, 1 + 1] at 1 s. Reading t
    // again on the left would give 0. NEXT integrates the wrapped integral and
    // SEEN samples MIX.
    let mut value = unlocated_jumps();
    value["parts"]["MIX"] = sum("++");
    value["parts"]["NEXT"] = block(
        "integrator",
        json!({"initialValue": 0, "min": "-inf", "max": "inf"}),
    );
    value["parts"]["SEEN"] = sampler(1.0, 0.0);
    value["parts"]["AFTER"] = sum("++");
    value["parts"]["PROBE"] = json!({"type": "voltageProbe", "parameters": {}});
    value["nets"]["sign"] = json!(["SIGN.out", "MIX.in1"]);
    let ramp = value["nets"]["ramp"].as_array_mut().unwrap();
    ramp.extend(["MIX.in2", "AFTER.in1"].map(Value::from));
    value["nets"]["integral"] = json!(["I.out", "NEXT.in"]);
    value["nets"]["mix"] = json!(["MIX.out", "SEEN.in", "PROBE.p"]);
    value["nets"]["seen"] = json!(["SEEN.out", "AFTER.in2"]);
    let jump: SideSupport = Kept(KeptReason::UnlocatedJump);
    let observed = observe(&value);
    for (name, support) in [
        // Theta wraps at 0.8 s and the integral at 7/8 s. Both are certain
        // again at the next stored time.
        ("V_theta", [Evaluated, jump, Evaluated]),
        ("I_out", [Evaluated, jump, Evaluated]),
        // No later time removes the jump from what NEXT has integrated.
        ("NEXT_out", [Evaluated, jump, jump]),
        // The solver does not search for the branches of these blocks at all.
        ("ANGLE_out", [jump; 3]),
        ("SIGN_out", [jump; 3]),
        ("MIX_out", [jump; 3]),
        ("PROBE", [jump; 3]),
        // The mark ends at a value that the solver really published.
        ("SEEN_out", [Evaluated; 3]),
        ("AFTER_out", [Evaluated; 3]),
    ] {
        assert_eq!(
            [0.75, 1.0, 1.25].map(|time| observed.read(time, name).1),
            support,
            "{name}"
        );
    }
    assert_eq!(observed.read(1.0, "MIX_out").0, [-0.25, 2.0]);
    let row = observed.row(0.75);
    assert!(row.kept_pair() && !row.pair());
    // A jump in a part of the run that is not stored still marks the state.
    value["simulation"]["outputStart_s"] = json!(1.25);
    let late = observe(&value);
    assert_eq!(late.trace.rows[0].time, 1.25);
    assert_eq!(late.read(1.25, "NEXT_out").1, jump);
}

/// The angle of a sine, its half and its integral.
fn angle(frequency: f64, phase: f64, range: &str) -> Observed {
    observe(&circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "V": {"type": "sine", "parameters": {
                "amplitude_V": 1, "frequency_Hz": frequency, "phase_deg": phase,
                "thetaOutput": range
            }, "record": {"output": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "HALF": block("gain", json!({"gain": 0.5})),
            "AREA": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"}))
        }),
        json!({
            "ground": ["GND.ref", "V.n", "R.n"], "supply": ["V.p", "R.p"],
            "theta": ["V.theta", "HALF.in", "AREA.in"]
        }),
    ))
}

#[test]
fn observed_angle_steps_where_a_boundary_meets_its_reset() {
    let half = std::f64::consts::PI;
    for (range, reset, expected) in [
        ("zeroToTwoPi", 1.0, [2.0 * half, 0.0]),
        ("minusPiToPi", 0.5, [half, -half]),
    ] {
        let observed = angle(1.0, 0.0, range);
        let read = observed.reader(Evaluated);
        assert_eq!(read(reset, "V_theta"), expected);
        assert_eq!(read(reset, "HALF_out"), expected.map(|angle| angle / 2.0));
        assert!(observed.row(reset).pair() && !observed.row(reset + GRID).pair());
        // The waveform keeps the lower bound on both sides, as before.
        assert_eq!(sides(&observed.wave, reset, "V_theta"), [expected[1]; 2]);
    }
}

#[test]
fn observed_angle_of_a_negative_frequency_keeps_its_recorded_values() {
    // The angle falls and jumps from 0 up to 2π. The solver computes no reset
    // time for it: 1 s with phase 0, and 0.2 s and 1.2 s with phase 72 degrees.
    let jump: SideSupport = Kept(KeptReason::UnlocatedJump);
    for phase in [0.0, 72.0] {
        let observed = angle(-1.0, phase, "zeroToTwoPi");
        assert_eq!(observed.trace.rows.len(), 7);
        for row in &observed.trace.rows {
            for name in ["V_theta", "HALF_out", "AREA_out"] {
                let support = observed.read(row.time, name).1;
                assert_eq!(support, jump, "{name} at {} s, phase {phase}", row.time);
            }
        }
    }
    // Without a frequency the angle never moves.
    let still = angle(0.0, 72.0, "zeroToTwoPi");
    let read = still.reader(Evaluated);
    for row in &still.trace.rows {
        assert_eq!(read(row.time, "V_theta"), [std::f64::consts::TAU * 0.2; 2]);
        assert!(!row.pair());
    }
}

#[test]
fn observed_transfer_function_passes_on_a_sample_taken_after_its_update() {
    // With duty 0 the on-center sample falls on the start of each PWM cycle, so
    // it is taken after the latch at 1 s. The update of TF has already read the
    // old sample 0, and the recorder keeps that output.
    let observed = observe(&circuit(
        json!({
            "RAMP": ramp(1.0), "ZERO": block("constant", json!({"value": 0})),
            "PWM": block("dutyPwm", json!({"frequency_Hz": 1})),
            "Z": block("sampler", json!({"soc": {"mode": "onCenter", "pwm": "PWM"}})),
            "TF": lead()
        }),
        json!({
            "ramp": ["RAMP.out", "Z.in"], "zero": ["ZERO.out", "PWM.duty"],
            "z": ["Z.out", "TF.in"]
        }),
    ));
    assert_eq!(observed.read(1.0, "Z_out"), ([0.0, 1.0], Evaluated));
    assert_eq!(sides(&observed.wave, 1.0, "TF_out"), [0.0, 0.0]);
    assert_eq!(observed.read(1.0, "TF_out"), ([0.0, 4.0], Evaluated));
    assert_eq!(observed.trace.replays.reproduced, 6);
}

const STEP: f64 = 5e-7;

/// A closed-loop buck in discontinuous conduction. The 10 kHz sampler ticks
/// off the grid, a sampled PI sets the duty and the diode turns off by itself.
/// `OBS`, `MIX` and `SEEN` only observe the output.
fn regulator() -> Value {
    json!({
        "version": 32, "layout": {},
        "simulation": {"timeStep_s": STEP, "stopTime_s": 4000.0 * STEP},
        "parts": {
            "GND": {"type": "ground", "parameters": {}},
            "V1": {"type": "dc", "parameters": {"voltage_V": 5}},
            "Q1": {"type": "nmos", "parameters": {}, "record": {"current": true}},
            "D1": {"type": "diode", "parameters": {}, "record": {"current": true, "voltage": true}},
            "L1": {"type": "inductor", "parameters": {"inductance_H": 1e-3, "initialCurrent_A": 0},
                   "record": {"current": true}},
            "C1": {"type": "capacitor", "parameters": {"capacitance_F": 1e-5, "initialVoltage_V": 0}},
            "R1": {"type": "resistor", "parameters": {"resistance_ohm": 200}},
            "VC": {"type": "voltmeter", "parameters": {}},
            "VS": block("voltageSensor", json!({"gain": 1})),
            "ZOH": sampler(10e3, 37.0),
            "REF": block("constant", json!({"value": 2.5})),
            "ERR": sum("+-"),
            "PI": block("pi", json!({"kp": 0.025, "ki": 125, "initialIntegral": 0, "min": 0, "max": 1})),
            "PWM": block("dutyPwm", json!({"frequency_Hz": 10e3})),
            "RAMP": ramp(1000.0),
            "OBS": sampler(30e3, 100.0),
            "MIX": sum("++"),
            "LEVEL": block("constant", json!({"value": 1.25})),
            "SEEN": block("comparator", json!({}))
        },
        "nets": {
            "input": ["V1.p", "Q1.d"], "sw": ["Q1.s", "D1.k", "L1.p"],
            "output": ["L1.n", "C1.p", "R1.p", "VC.p", "VS.p"],
            "ground": ["GND.ref", "V1.n", "D1.a", "C1.n", "R1.n", "VC.n", "VS.n"],
            "sense": ["VS.out", "ZOH.in", "OBS.in", "SEEN.plus"],
            "feedback": ["ZOH.out", "ERR.in2"], "reference": ["REF.out", "ERR.in1"],
            "error": ["ERR.out", "PI.in"], "duty": ["PI.out", "PWM.duty"],
            "gate": ["PWM.out", "Q1.g"], "level": ["LEVEL.out", "SEEN.minus"],
            "ramp": ["RAMP.out", "MIX.in1"], "observed": ["OBS.out", "MIX.in2"]
        }
    })
}

/// The waveform and the time of every accepted boundary.
fn traced(value: &Value) -> (Waveform, Vec<f64>) {
    let mut times = Vec::new();
    let wave = simulate_observed(&document(value), |time| {
        times.push(time);
        false
    })
    .unwrap();
    (wave, times)
}

type Sides = (f64, [Vec<u64>; 2]);

/// The bits of the left and right values at each time, for the channels of
/// `names`. A single row is both sides, so an extra row without a change in
/// these channels compares equal.
fn limits(wave: &Waveform, names: &[String]) -> Vec<Sides> {
    let columns: Vec<_> = names.iter().map(|name| column(wave, name)).collect();
    let mut limits: Vec<Sides> = Vec::new();
    for row in wave.rows() {
        let bits: Vec<_> = columns.iter().map(|&i| row[i].to_bits()).collect();
        match limits.last_mut() {
            Some((time, [_, right])) if *time == row[0] => *right = bits,
            _ => limits.push((row[0], [bits.clone(), bits])),
        }
    }
    limits
}

fn names(wave: &Waveform) -> Vec<String> {
    wave.channels()[1..]
        .iter()
        .map(|channel| channel.name.clone())
        .collect()
}

fn rows(wave: &Waveform) -> Vec<Vec<u64>> {
    wave.rows()
        .map(|row| row.iter().map(|value| value.to_bits()).collect())
        .collect()
}

#[track_caller]
fn assert_limits(actual: &[Sides], expected: &[Sides]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in std::iter::zip(actual, expected) {
        assert_eq!(actual, expected, "at {} and {} s", actual.0, expected.0);
    }
}

/// Every time of `part` has the same two sides in `full`. `part` has a row at
/// each accepted time that has one in `full`. A restart expiry has none, and
/// whether an observation between accepted times adds a row is left free.
#[track_caller]
fn assert_contained(part: &[Sides], full: &[Sides], accepted: &[f64]) {
    let mut part = part.iter().peekable();
    for expected in full {
        let is_accepted = accepted
            .binary_search_by(|time| time.total_cmp(&expected.0))
            .is_ok();
        if let Some(actual) = part.next_if(|(time, _)| *time == expected.0) {
            assert_eq!(actual, expected, "at {} s", expected.0);
        } else {
            assert!(!is_accepted, "no row at the accepted {} s", expected.0);
        }
    }
    assert_eq!(part.next(), None, "a time without a row in the full record");
}

fn is_grid(time: f64) -> bool {
    (time - (time / STEP).round() * STEP).abs() <= 1e-9 * STEP
}

#[test]
fn recording_choices_keep_the_solution_samples_and_gate_times() {
    // Recording only selects what is stored of one computation, so all
    // comparisons here are exact.
    let full = regulator();
    let (all, accepted) = traced(&full);
    // The run holds what the comparison is about: samples and gate edges off
    // the grid, and the diode turning off with its current.
    let diode = column(&all, "D1_A");
    let zero_current = all
        .rows()
        .zip(all.rows().skip(1))
        .filter(|(a, b)| a[diode] > 1e-6 && b[diode].abs() <= 1e-6 && b[0] > a[0])
        .count();
    assert!(zero_current > 5, "{zero_current} diode turn-offs");
    assert!(accepted.iter().filter(|&&time| !is_grid(time)).count() > 40);

    // Compare the electrical channels and the PWM output without the other
    // recorded outputs, and then without the observing blocks themselves.
    let mut quiet = full.clone();
    for (id, part) in quiet["parts"].as_object_mut().unwrap() {
        if id != "PWM" && part["record"]["output"] == json!(true) {
            part.as_object_mut().unwrap().remove("record");
        }
    }
    let mut unobserved = quiet.clone();
    for id in ["OBS", "MIX", "SEEN", "RAMP", "LEVEL"] {
        unobserved["parts"].as_object_mut().unwrap().remove(id);
    }
    let nets = unobserved["nets"].as_object_mut().unwrap();
    for net in ["level", "ramp", "observed"] {
        nets.remove(net);
    }
    nets["sense"] = json!(["VS.out", "ZOH.in"]);
    for variant in [&quiet, &unobserved] {
        let (wave, times) = traced(variant);
        assert_eq!(times, accepted);
        let shared = names(&wave);
        assert_contained(&limits(&wave, &shared), &limits(&all, &shared), &accepted);
    }

    // The sampled value, the controller and the gate are the same when only
    // they are stored.
    let selected = ["ZOH_out", "PI_out", "PWM_out"].map(String::from);
    let (chosen, times) = waves::record_only(&selected, || traced(&full));
    assert_eq!(times, accepted);
    assert_eq!(names(&chosen).len(), selected.len());
    assert_contained(
        &limits(&chosen, &selected),
        &limits(&all, &selected),
        &accepted,
    );

    let channels = names(&all);
    let everything = limits(&all, &channels);
    // A coarse output grid stores the same two sides at its own times.
    let mut coarse = full.clone();
    let output = 8.0 * STEP;
    coarse["simulation"]["outputStep_s"] = json!(output);
    let (coarse, times) = traced(&coarse);
    assert_eq!(times, accepted);
    let stored: Vec<_> = everything
        .iter()
        .filter(|(time, _)| (time - (time / output).round() * output).abs() <= 1e-9 * STEP)
        .cloned()
        .collect();
    assert_limits(&limits(&coarse, &channels), &stored);

    // A later start drops the rows before it, on and off the grid.
    for start in [2000.0 * STEP, 2000.3 * STEP] {
        let mut late = full.clone();
        late["simulation"]["outputStart_s"] = json!(start);
        let (late, times) = traced(&late);
        assert_eq!(times, accepted);
        let stored: Vec<_> = everything
            .iter()
            .filter(|(time, _)| *time >= start)
            .cloned()
            .collect();
        assert_limits(&limits(&late, &channels), &stored);
    }
}

#[test]
fn observing_a_regulator_changes_nothing_of_its_run() {
    // `observe` compares the runs. Every sampled output of the loop is exact,
    // and what the sensor feeds is evaluated on each side.
    let observed = observe(&regulator());
    let rows = &observed.trace.rows;
    assert!(
        rows.iter()
            .all(|row| row.support.iter().all(|s| *s == Evaluated))
    );
    assert!(rows.iter().any(|row| row.switched && !is_grid(row.time)));
    let mix = column(&observed.wave, "MIX_out") - 1;
    let ramp = column(&observed.wave, "RAMP_out") - 1;
    let held = column(&observed.wave, "OBS_out") - 1;
    let sensor = column(&observed.wave, "VS_out") - 1;
    let meter = column(&observed.wave, "VC_V") - 1;
    for row in rows {
        for side in &row.values {
            assert_eq!(side[ramp], 1000.0 * row.time);
            assert_eq!(side[mix], side[ramp] + side[held]);
            assert_eq!(side[sensor], side[meter]);
        }
    }
}

#[test]
fn earlier_stop_keeps_the_solution_up_to_the_stop() {
    let full = regulator();
    let (all, accepted) = traced(&full);
    let channels = names(&all);
    let everything = limits(&all, &channels);
    // A stop on the grid ends the same step, so the stop itself is exact too.
    // A stop inside a step solves a shorter last step, whose end is another
    // discrete solution. Only the times up to that step's start are exact.
    let last = 3000.0 * STEP;
    for stop in [last, 3000.5 * STEP] {
        let mut short = full.clone();
        short["simulation"]["stopTime_s"] = json!(stop);
        let (short, times) = traced(&short);
        assert_eq!(times.last(), Some(&stop));
        let before = |time: &f64| *time <= last;
        assert!(
            times
                .iter()
                .filter(|t| before(t))
                .eq(accepted.iter().filter(|t| before(t)))
        );
        let [short, long] = [&limits(&short, &channels), &everything].map(|limits| {
            limits
                .iter()
                .filter(|(time, _)| before(time))
                .cloned()
                .collect::<Vec<_>>()
        });
        assert_limits(&short, &long);
    }
}

#[test]
fn resumed_branch_repeats_the_whole_run() {
    let document = document(&regulator());
    let mut accepted = Vec::new();
    let all = simulate_observed(&document, |time| {
        accepted.push(time);
        false
    })
    .unwrap();
    // 2000 steps end on a PWM period start. 2461 end between two edges.
    for tick in [2000.0, 2461.0] {
        let until = tick * STEP;
        let mut times = Vec::new();
        let branch = BranchPoint::solve(&document, until, |time| {
            times.push(time);
            false
        })
        .unwrap();
        assert_eq!(times.last(), Some(&until));
        let (resumed, ..) = branch
            .resume(&Resistances::default(), &mut None, |time| {
                times.push(time);
                false
            })
            .unwrap();
        // The branch time is reported by both parts.
        times.dedup();
        assert_eq!(times, accepted);
        // Without a changed resistance the resumed run takes the same steps
        // from the same state, so every stored row is identical.
        assert!(rows(&resumed) == rows(&all), "branch at {until} s");
    }
}

#[test]
fn partial_publishing_keeps_the_rows() {
    let document = document(&regulator());
    let mut accepted = Vec::new();
    let all = simulate_observed(&document, |time| {
        accepted.push(time);
        false
    })
    .unwrap();
    let file = std::env::temp_dir().join(format!("litzsim-same-time-{}", std::process::id()));

    // Publishing at every boundary changes neither the boundaries nor a row.
    let mut times = Vec::new();
    let (wave, error) = waves::stream_staged(&file, |handle| {
        let mut published = false;
        let wave = simulate_observed(&document, |time| {
            times.push(time);
            published |= handle.written_time().is_some();
            handle.request_flush();
            false
        });
        assert!(published, "rows reach the file during the run");
        wave
    });
    assert!(error.is_none());
    waves::finish_staged(&file, &mut wave.unwrap()).unwrap();
    let published = waves::read(&file);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(times, accepted);
    assert!(rows(&published.unwrap()) == rows(&all));

    // A canceled run keeps complete pairs up to the last published time.
    let half = document.stop_time_s() / 2.0;
    let (written, _) = waves::stream_staged(&file, |handle| {
        let canceled = simulate_observed(&document, |time| {
            handle.request_flush();
            time > half
        });
        assert_eq!(canceled.unwrap_err().code, "simulationCanceled");
        handle.written_time().unwrap()
    });
    waves::finish_staged_until(&file, written).unwrap();
    let kept = waves::read(&file);
    std::fs::remove_file(&file).unwrap();
    assert!(written > half - 10.0 * STEP);
    let mut expected = rows(&all);
    expected.retain(|row| f64::from_bits(row[0]) <= written);
    assert!(rows(&kept.unwrap()) == expected);
}
