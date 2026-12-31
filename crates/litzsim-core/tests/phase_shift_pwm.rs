use litzsim_core::circuit::step::ac_target::{self, check};
use litzsim_core::circuit::{Document, Operation, apply};
use litzsim_core::solver::simulate;
use litzsim_core::waves::Waveform;
use serde_json::{Value, json};

const GATES: [&str; 12] = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"];

fn timer(phase_deg: f64) -> Document {
    let circuit = json!({
        "version": 19,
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

mod wave;
use wave::column;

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
fn clllc_current_loop_completes_and_tracks_reference() {
    let bytes = include_bytes!("../../../examples/clllc-current-loop.litzsim");
    let doc = Document::from_bytes(bytes).unwrap();
    let wave = simulate(&doc, || false).unwrap();
    let circuit: Value = serde_json::from_slice(bytes).unwrap();
    let stop = circuit["simulation"]["stopTime_s"].as_f64().unwrap();
    let target = doc.evaluated_parameters().resolved_parameters["REF"]["value"]
        .as_f64()
        .unwrap();
    assert_eq!(target, 6.0);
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

/// A block with `legs` legs at 100 kHz and 0.2 µs of dead time. Each phase
/// input gets its own source part.
fn modulator(legs: usize, frequency: Value, phases: &[(&str, Value)], stop_us: f64) -> Document {
    let mut parts = json!({
        "PWM": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
            "deadTime_s": 2e-7, "minFrequency_Hz": 50_000, "maxFrequency_Hz": 200_000,
            "legs": legs
        }},
        "F": frequency
    });
    let mut nets = json!({"frequency": ["F.out", "PWM.frequency"]});
    for (pin, source) in phases {
        let id = format!("P_{pin}");
        nets[pin] = json!([format!("{id}.out"), format!("PWM.{pin}")]);
        parts[id] = source.clone();
    }
    let circuit = json!({
        "version": 36,
        "layout": {},
        "simulation": {"timeStep_s": 1e-6, "stopTime_s": stop_us * 1e-6},
        "parts": parts,
        "nets": nets
    });
    Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap()
}

fn constant(value: f64) -> Value {
    json!({"type": "constant", "parameters": {"value": value}})
}

fn step(time_us: f64, before: f64, after: f64) -> Value {
    json!({"type": "step", "parameters": {
        "stepTime_s": time_us * 1e-6, "before": before, "after": after
    }})
}

/// The high intervals, in µs, of the two gates of a leg that lags the first
/// leg by `phase_deg` in every 10 µs cycle from time zero, with 0.2 µs of
/// dead time, as far as they close before `stop_us`.
fn leg_intervals(phase_deg: f64, stop_us: f64) -> [Vec<(f64, f64)>; 2] {
    let rise = phase_deg.rem_euclid(360.0) / 360.0 * 10.0;
    let mut upper = Vec::new();
    let mut lower = Vec::new();
    // A leg whose rise is in the second half starts the first cycle high.
    let first_fall = if rise >= 5.0 { rise - 5.0 } else { 0.0 };
    upper.push((0.2, first_fall));
    lower.push((first_fall + 0.2, rise));
    let mut at = rise;
    while at < stop_us {
        upper.push((at + 0.2, at + 5.0));
        lower.push((at + 5.2, at + 10.0));
        at += 10.0;
    }
    [upper, lower].map(|intervals| {
        intervals
            .into_iter()
            .filter(|&(start, end)| start < end && end < stop_us)
            .collect()
    })
}

fn check_leg(wave: &Waveform, leg: usize, phase_deg: f64, stop_us: f64) {
    let [upper, lower] = leg_intervals(phase_deg, stop_us);
    check_intervals(wave, &format!("PWM_gate{}", GATES[2 * leg]), &upper);
    check_intervals(wave, &format!("PWM_gate{}", GATES[2 * leg + 1]), &lower);
}

fn check_complementary(wave: &Waveform, legs: usize) {
    for pair in GATES[..2 * legs].chunks_exact(2) {
        let [a, b] = [0, 1].map(|side| column(wave, &format!("PWM_gate{}", pair[side])));
        assert!(wave.rows().all(|row| row[a] + row[b] <= 1.0), "{pair:?}");
    }
}

#[test]
fn the_second_leg_clips_at_180_degrees_and_further_legs_wrap() {
    // Both signs: 200° clips to 180° on `phase`, and reads as -160° on a further leg.
    for (sign, second) in [1.0, -1.0]
        .into_iter()
        .flat_map(|sign| [179.0, 180.0, 200.0].map(|second| (sign, second)))
    {
        let phases = [
            ("phase", constant(sign * second)),
            ("phase3", constant(sign * 200.0)),
            ("phase4", constant(sign * 179.0)),
            ("phase5", constant(sign * 180.0)),
            ("phase6", constant(sign * 181.0)),
        ];
        let stop = 34.0;
        let wave = simulate(&modulator(6, constant(100_000.0), &phases, stop), || false).unwrap();
        check_leg(&wave, 0, 0.0, stop);
        check_leg(&wave, 1, sign * second.min(180.0), stop);
        check_leg(&wave, 2, sign * 200.0, stop);
        check_leg(&wave, 3, sign * 179.0, stop);
        check_leg(&wave, 4, sign * 180.0, stop);
        check_leg(&wave, 5, sign * 181.0, stop);
        check_complementary(&wave, 6);
    }
}

#[test]
fn further_legs_clip_at_360_degrees() {
    for sign in [1.0, -1.0] {
        let phases = [
            ("phase", constant(sign * 90.0)),
            ("phase3", constant(sign * 359.0)),
            ("phase4", constant(sign * 360.0)),
            ("phase5", constant(sign * 400.0)),
        ];
        let stop = 34.0;
        let wave = simulate(&modulator(5, constant(100_000.0), &phases, stop), || false).unwrap();
        check_leg(&wave, 1, sign * 90.0, stop);
        check_leg(&wave, 2, sign * 359.0, stop);
        // A full turn, and anything beyond it, lines the leg up with the first.
        for leg in [0, 3, 4] {
            check_leg(&wave, leg, 0.0, stop);
        }
        check_complementary(&wave, 5);
    }
}

#[test]
fn every_leg_latches_with_the_frequency_at_the_cycle_start() {
    // The two-leg case above, with a third leg whose command is the same
    // angle a full turn away. All three commands change at 3 µs and take
    // effect together at the 10 µs cycle start.
    for phase in [-90.0_f64, 90.0] {
        let turn = phase.signum() * 360.0;
        let phases = [
            ("phase", step(3.0, phase, -phase)),
            ("phase3", step(3.0, phase - turn, turn - phase)),
        ];
        let frequency = step(3.0, 100_000.0, 250_000.0);
        let wave = simulate(&modulator(3, frequency, &phases, 16.0), || false).unwrap();
        check_intervals(&wave, "PWM_gateA", &[(0.2, 5.0), (10.2, 12.5)]);
        check_intervals(&wave, "PWM_gateB", &[(5.2, 10.0), (12.7, 15.0)]);
        let early = [(0.2, 2.5), (7.7, 10.0), (11.45, 13.75)];
        let late = [(2.7, 7.5), (10.2, 11.25)];
        let (upper, lower): (&[_], &[_]) = if phase > 0.0 {
            (&late, &early)
        } else {
            (&early, &late)
        };
        for (upper_gate, lower_gate) in [("PWM_gateC", "PWM_gateD"), ("PWM_gateE", "PWM_gateF")] {
            check_intervals(&wave, upper_gate, upper);
            check_intervals(&wave, lower_gate, lower);
        }
        check_complementary(&wave, 3);
    }
}

#[test]
fn a_request_reversed_during_dead_time_cancels_the_turn_on_of_every_leg() {
    // The legs rise 0.1 µs before the cycle ends, so their turn-on is due
    // 0.1 µs into the next cycle. That cycle latches +90° and requests them
    // low at its start, which leaves no pulse of the upper gate around 10 µs.
    let phases = [
        ("phase", step(5.0, -3.6, 90.0)),
        ("phase3", step(5.0, 356.4, -270.0)),
    ];
    let wave = simulate(&modulator(3, constant(100_000.0), &phases, 21.0), || false).unwrap();
    for (upper, lower) in [("PWM_gateC", "PWM_gateD"), ("PWM_gateE", "PWM_gateF")] {
        check_intervals(&wave, upper, &[(0.2, 4.9), (12.7, 17.5)]);
        check_intervals(&wave, lower, &[(5.1, 9.9), (10.2, 12.5)]);
    }
    check_complementary(&wave, 3);
}

fn stored(document: &Document) -> Value {
    serde_json::from_slice(&document.to_bytes()).unwrap()
}

fn edit(document: &Document, ops: Value) -> Result<Document, litzsim_core::circuit::Error> {
    let ops: Vec<Operation> = serde_json::from_value(ops).unwrap();
    apply(document, &document.revision(), &ops).map(|result| result.document)
}

fn set_legs(document: &Document, legs: Value) -> Result<Document, litzsim_core::circuit::Error> {
    edit(
        document,
        json!([{"op": "setParameter", "id": "PWM", "key": "legs", "value": legs}]),
    )
}

#[test]
fn legs_set_the_terminals_and_a_file_without_them_keeps_two() {
    // The file of the two-leg block: no `legs`, six terminals.
    let two = timer(90.0);
    assert!(
        stored(&two)["parts"]["PWM"]["parameters"]
            .get("legs")
            .is_none()
    );
    let mut wired = stored(&two);
    wired["nets"]["phase"] = json!(["PH.out", "PWM.phase", "PWM.phase3"]);
    let error = Document::from_bytes(wired.to_string().as_bytes()).unwrap_err();
    assert_eq!(error.message, "unknown terminal");
    assert_eq!(error.target_id.as_deref(), Some("PWM.phase3"));

    for legs in [json!(1), json!(7), json!(2.5), json!("3"), Value::Null] {
        let error = set_legs(&two, legs.clone()).unwrap_err();
        assert!(
            error
                .message
                .contains("legs must be an integer from 2 to 6"),
            "{legs}: {}",
            error.message
        );
        let mut invalid = stored(&two);
        invalid["parts"]["PWM"]["parameters"]["legs"] = legs;
        assert!(Document::from_bytes(invalid.to_string().as_bytes()).is_err());
    }

    // Two more legs add a phase input and a gate pair each. The file keeps the count.
    let four = set_legs(&two, json!(4)).unwrap();
    assert_eq!(stored(&four)["parts"]["PWM"]["parameters"]["legs"], 4.0);
    let error = simulate(&four, || false).unwrap_err();
    assert!(error.message.contains("PWM.phase3"), "{}", error.message);
    let four = edit(
        &four,
        json!([
            {"op": "connect", "a": "PH.out", "b": "PWM.phase3"},
            {"op": "connect", "a": "PH.out", "b": "PWM.phase4"}
        ]),
    )
    .unwrap();
    let wave = simulate(&four, || false).unwrap();
    for gate in &GATES[..8] {
        column(&wave, &format!("PWM_gate{gate}"));
    }
    let names = wave.channels().iter().map(|channel| channel.name.as_str());
    assert_eq!(names.filter(|name| name.starts_with("PWM_gate")).count(), 8);

    // A leg goes only after its terminals are free, and two legs leave the file as it was.
    let error = set_legs(&four, json!(3)).unwrap_err();
    assert!(
        error
            .message
            .contains("Disconnect PWM.phase4 before removing this leg"),
        "{}",
        error.message
    );
    let back = edit(
        &four,
        json!([
            {"op": "disconnect", "pin": "PWM.phase3"},
            {"op": "disconnect", "pin": "PWM.phase4"},
            {"op": "setParameter", "id": "PWM", "key": "legs", "value": 2}
        ]),
    )
    .unwrap();
    assert_eq!(stored(&back), stored(&two));
}

#[test]
fn a_v29_file_changes_only_its_version_number() {
    let old = include_str!("../../../tests/fixtures/v29/clllc-current-loop.litzsim");
    let (opened, version) = Document::from_bytes_with_version(old.as_bytes()).unwrap();
    assert_eq!(version, Some(29));
    let mut expected: Value = serde_json::from_str(old).unwrap();
    expected["version"] = json!(37);
    crate::remove_integration_method(&mut expected);
    assert_eq!(stored(&opened), expected);
    let (reopened, version) = Document::from_bytes_with_version(&opened.to_bytes()).unwrap();
    assert_eq!(version, None);
    assert_eq!(reopened, opened);
}

/// A file of the version that added the logic blocks: a full bridge whose four
/// gates each pass an AND with an enable constant.
#[test]
fn a_v30_file_with_logic_blocks_changes_only_its_version_number() {
    let old = include_str!("../../../tests/fixtures/v30/logic-full-bridge.litzsim");
    let (opened, version) = Document::from_bytes_with_version(old.as_bytes()).unwrap();
    assert_eq!(version, Some(30));
    let mut expected: Value = serde_json::from_str(old).unwrap();
    assert_eq!(expected["parts"]["AND4"]["type"], "and");
    assert!(
        expected["parts"]["PSPWM1"]["parameters"]
            .get("legs")
            .is_none()
    );
    expected["version"] = json!(37);
    crate::remove_integration_method(&mut expected);
    assert_eq!(stored(&opened), expected);
    // The two legs still switch the bridge through the ANDs: the load current
    // after the start, 0.66 A at its peak.
    let wave = simulate(&opened, || false).unwrap();
    let current = column(&wave, "L1_A");
    let peak = wave
        .rows()
        .filter(|row| row[0] >= 5e-4)
        .map(|row| row[current].abs())
        .fold(0.0, f64::max);
    assert!((0.6..0.7).contains(&peak), "{peak} A");
}

/// A dual active bridge between two DC sources, switched by one four-leg
/// block without dead time: 13 µH in series, a 1:1 transformer, 120 kHz.
/// `tau1` and `tau2` are the pulse widths of the bridge voltages and `phi` is
/// the angle between their first falling edges, all in radians.
fn dual_active_bridge(v1: f64, v2: f64, tau1: f64, tau2: f64, phi: f64) -> Document {
    let mut parts = json!({
        "V1": {"type": "dc", "parameters": {"voltage_V": v1}, "record": {"current": true}},
        "V2": {"type": "dc", "parameters": {"voltage_V": v2}},
        "G1": {"type": "ground", "parameters": {}},
        "G2": {"type": "ground", "parameters": {}},
        "L": {"type": "inductor", "parameters": {"inductance_H": 13e-6, "initialCurrent_A": 0}},
        "T": {"type": "idealTransformer", "parameters": {"turnsRatio": 1}},
        "F": constant(120_000.0),
        // The second leg ends the primary pulse, the third starts the
        // secondary pulse and the fourth ends it. The last angle passes 180°.
        "P2": constant(tau1.to_degrees()),
        "P3": constant((tau1 + phi - tau2).to_degrees()),
        "P4": constant((tau1 + phi).to_degrees()),
        "PWM": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
            "deadTime_s": 0, "minFrequency_Hz": 50_000, "maxFrequency_Hz": 200_000, "legs": 4
        }}
    });
    let mut nets = json!({
        "p": ["V1.p"], "n": ["V1.n", "G1.ref"], "dcP": ["V2.p"], "dcN": ["V2.n", "G2.ref"],
        "nA": ["L.p"], "pri": ["L.n", "T.p1"], "nB": ["T.n1"], "nC": ["T.p2"], "nD": ["T.n2"],
        "f": ["F.out", "PWM.frequency"], "ph2": ["P2.out", "PWM.phase"],
        "ph3": ["P3.out", "PWM.phase3"], "ph4": ["P4.out", "PWM.phase4"]
    });
    let legs = [
        ("p", "n", "nA"),
        ("p", "n", "nB"),
        ("dcP", "dcN", "nC"),
        ("dcP", "dcN", "nD"),
    ];
    for (leg, (high, low, mid)) in legs.into_iter().enumerate() {
        for (side, (drain, source)) in [(high, mid), (mid, low)].into_iter().enumerate() {
            let gate = GATES[2 * leg + side];
            let id = format!("Q{gate}");
            parts[&id] = json!({"type": "nmos", "parameters": {"onResistance_ohm": 0.001}});
            for (net, pin) in [(drain, "d"), (source, "s")] {
                let terminals = nets[net].as_array_mut().unwrap();
                terminals.push(format!("{id}.{pin}").into());
            }
            nets[format!("g{gate}")] = json!([format!("{id}.g"), format!("PWM.gate{gate}")]);
        }
    }
    let circuit = json!({
        "version": 36, "layout": {},
        "simulation": {"timeStep_s": 2e-8, "stopTime_s": 5e-4},
        "parts": parts, "nets": nets
    });
    Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap()
}

/// The time-weighted mean over the last `cycles` cycles of gate A that end
/// before the stop time.
fn cycle_mean(wave: &Waveform, name: &str, cycles: usize) -> f64 {
    let (value, gate) = (column(wave, name), column(wave, "PWM_gateA"));
    let rows: Vec<_> = wave.rows().collect();
    // The right-side row of each rising edge of gate A starts a cycle.
    let starts: Vec<_> = (1..rows.len())
        .filter(|&row| rows[row][gate] == 1.0 && rows[row - 1][gate] == 0.0)
        .collect();
    let (from, to) = (starts[starts.len() - 1 - cycles], starts[starts.len() - 1]);
    let area: f64 = rows[from..=to]
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]) * (pair[0][value] + pair[1][value]) / 2.0)
        .sum();
    area / (rows[to][0] - rows[from][0])
}

#[test]
fn four_legs_set_the_power_of_a_dual_active_bridge() {
    // The mean input current of the lossless bridge at each operating point,
    // from the piecewise-linear inductor current of the three angles.
    for (v1, v2, tau1, tau2, phi, expected_a) in [
        (250.0, 400.0, 2.83, 2.24, 0.54, 22.06),
        (325.27, 370.0, 3.11, 2.81, 0.40, 16.79),
    ] {
        let wave = simulate(&dual_active_bridge(v1, v2, tau1, tau2, phi), || false).unwrap();
        // A source records the current into its positive terminal.
        let input_a = -cycle_mean(&wave, "V1_A", 30);
        assert!(
            (input_a - expected_a).abs() <= 0.005 * expected_a,
            "{v1} V to {v2} V: {input_a} A, expected {expected_a} A"
        );
    }
}

/// The dual active bridge of the first operating point above with its bridges
/// exchanged: legs one and two switch the 400 V bridge and legs three and four
/// the primary bridge at `v1`. Each primary gate passes a selector of two ANDs
/// and an OR: with `select` at 1 the upper switch follows the leg's first gate,
/// and at 0 the two gates of the leg change places. Each primary switch is two
/// NMOS source to source on one gate signal, so it blocks either polarity.
fn selected_bridge(v1: f64, select: f64) -> Document {
    let mut parts = json!({
        "V1": {"type": "dc", "parameters": {"voltage_V": v1}, "record": {"current": true}},
        "V2": {"type": "dc", "parameters": {"voltage_V": 400}, "record": {"current": true}},
        "G1": {"type": "ground", "parameters": {}},
        "G2": {"type": "ground", "parameters": {}},
        "L": {"type": "inductor", "parameters": {"inductance_H": 13e-6, "initialCurrent_A": 0}},
        "T": {"type": "idealTransformer", "parameters": {"turnsRatio": 1}},
        "F": constant(120_000.0),
        "P2": constant(128.343),
        "P3": constant(-64.744),
        "P4": constant(97.403),
        "SEL": constant(select),
        "NSEL": {"type": "not", "parameters": {}},
        "PWM": {"type": "phaseShiftPwm", "record": {"output": true}, "parameters": {
            "deadTime_s": 0, "minFrequency_Hz": 50_000, "maxFrequency_Hz": 200_000, "legs": 4
        }}
    });
    let mut nets = json!({
        "p": ["V1.p"], "n": ["V1.n", "G1.ref"], "dcP": ["V2.p"], "dcN": ["V2.n", "G2.ref"],
        "nA": ["L.p"], "pri": ["L.n", "T.p1"], "nB": ["T.n1"], "nC": ["T.p2"], "nD": ["T.n2"],
        "f": ["F.out", "PWM.frequency"], "ph2": ["P2.out", "PWM.phase"],
        "ph3": ["P3.out", "PWM.phase3"], "ph4": ["P4.out", "PWM.phase4"],
        "sel": ["SEL.out", "NSEL.in"], "nsel": ["NSEL.out"]
    });
    let mut join = |net: &str, pin: String| {
        if nets.get(net).is_none() {
            nets[net] = json!([]);
        }
        nets[net].as_array_mut().unwrap().push(pin.into());
    };
    let nmos = || json!({"type": "nmos", "parameters": {"onResistance_ohm": 0.001}});
    // The secondary bridge on the gates of the first two legs.
    for (leg, mid) in ["nC", "nD"].into_iter().enumerate() {
        for (side, (drain, source)) in [("dcP", mid), (mid, "dcN")].into_iter().enumerate() {
            let gate = GATES[2 * leg + side];
            parts[format!("Q{gate}")] = nmos();
            join(drain, format!("Q{gate}.d"));
            join(source, format!("Q{gate}.s"));
            join(&format!("g{gate}"), format!("Q{gate}.g"));
            join(&format!("g{gate}"), format!("PWM.gate{gate}"));
        }
    }
    // The primary bridge on the gates of legs three and four, through the selectors.
    for (leg, mid) in [(2, "nA"), (3, "nB")] {
        let pair = [GATES[2 * leg], GATES[2 * leg + 1]];
        for gate in pair {
            join(&format!("g{gate}"), format!("PWM.gate{gate}"));
        }
        for (side, (outer, inner)) in [("p", mid), (mid, "n")].into_iter().enumerate() {
            // x = (a AND sel) OR (b AND NOT sel) for the upper switch, and y with a and b exchanged.
            let name = format!("{}{}", ["X", "Y"][side], leg + 1);
            let (kept, other) = (pair[side], pair[1 - side]);
            for (and, gate, selector) in [("S", kept, "sel"), ("N", other, "nsel")] {
                let id = format!("{name}{and}");
                parts[&id] = json!({"type": "and", "parameters": {"inputCount": 2}});
                join(&format!("g{gate}"), format!("{id}.in1"));
                join(selector, format!("{id}.in2"));
                join(&format!("{id}_out"), format!("{id}.out"));
            }
            parts[&name] = json!({"type": "or", "parameters": {"inputCount": 2}});
            join(&format!("{name}S_out"), format!("{name}.in1"));
            join(&format!("{name}N_out"), format!("{name}.in2"));
            join(&format!("{name}_out"), format!("{name}.out"));
            // Two NMOS source to source: drains outward, one gate signal.
            for (half, drain) in [("o", outer), ("i", inner)] {
                let id = format!("Q{name}{half}");
                parts[&id] = nmos();
                join(drain, format!("{id}.d"));
                join(&format!("{name}_s"), format!("{id}.s"));
                join(&format!("{name}_out"), format!("{id}.g"));
            }
        }
    }
    let circuit = json!({
        "version": 36, "layout": {},
        "simulation": {"timeStep_s": 2e-8, "stopTime_s": 5e-4},
        "parts": parts, "nets": nets
    });
    Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap()
}

#[test]
fn gates_of_further_legs_drive_a_bridge_through_logic_blocks() {
    // 250 V to 400 V with tau1 2.83, tau2 2.24 and phi 0.54 rad: the first point of
    // `four_legs_set_the_power_of_a_dual_active_bridge`, with the secondary bridge
    // as the reference. The expected mean input current is the same 22.06 A.
    let expected_a = 22.06;
    let mut delivered = Vec::new();
    // Reversing the primary source and exchanging the two gates of each primary
    // leg leaves the bridge voltage, and so the current and the power, as they were.
    for (v1, select) in [(250.0, 1.0), (-250.0, 0.0)] {
        let wave = simulate(&selected_bridge(v1, select), || false).unwrap();
        // A source records the current into its positive terminal.
        let input_a = -cycle_mean(&wave, "V1_A", 30);
        let output_a = cycle_mean(&wave, "V2_A", 30);
        assert!(
            (input_a.abs() - expected_a).abs() <= 0.005 * expected_a,
            "{v1} V: {input_a} A, expected a magnitude of {expected_a} A"
        );
        assert!(v1 * input_a > 0.0, "{v1} V delivers power: {input_a} A");
        assert!(
            output_a > 0.0,
            "{v1} V charges the 400 V source: {output_a} A"
        );
        delivered.push((input_a.abs(), output_a));
    }
    let [(direct_in, direct_out), (swapped_in, swapped_out)] = delivered[..] else {
        unreachable!()
    };
    assert!(
        (direct_in - swapped_in).abs() <= 1e-6 * direct_in,
        "{direct_in} A and {swapped_in} A"
    );
    assert!(
        (direct_out - swapped_out).abs() <= 1e-6 * direct_out,
        "{direct_out} A and {swapped_out} A"
    );
}

fn target(options: Value) -> ac_target::Request {
    serde_json::from_value(options).unwrap()
}

#[test]
fn ac_sweep_offers_every_phase_input_of_the_leg_count() {
    let phases = ["phase", "phase3", "phase4", "phase5", "phase6"];
    for legs in [2, 3, 6] {
        let mut circuit = serde_json::to_value(timer(90.0)).unwrap();
        circuit["parts"]["PWM"]["parameters"]["legs"] = json!(legs);
        for pin in &phases[1..legs - 1] {
            circuit["parts"][format!("C_{pin}")] = constant(30.0);
            circuit["nets"][pin] = json!([format!("C_{pin}.out"), format!("PWM.{pin}")]);
        }
        let doc = Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap();
        for (leg, pin) in phases.iter().enumerate() {
            let terminal = format!("PWM.{pin}");
            let found = check(&doc, &target(json!({"pin": terminal})));
            if leg + 2 > legs {
                assert_eq!(
                    found.unwrap_err().reason,
                    Some("notSignal"),
                    "{legs}: {pin}"
                );
                continue;
            }
            let found = found.unwrap();
            assert_eq!(found.site.to, [terminal.as_str()]);
            let command = &found.signals[&format!("{}_out", found.injection)];
            assert_eq!(command.unit, "deg", "{legs}: {pin}");
            assert_eq!(command.sample_at.as_deref(), Some(terminal.as_str()));
            let offered = found.signals.values().filter(|s| s.kind == "phase");
            assert_eq!(offered.count(), legs - 1);
        }
    }
}

/// The dual active bridge above with a PI that holds its input current by adding
/// one angle to the phase inputs named in `moved`.
fn current_loop(moved: &[&str]) -> Document {
    let mut circuit =
        serde_json::to_value(dual_active_bridge(250.0, 400.0, 2.83, 2.24, 0.54)).unwrap();
    let parts = &mut circuit["parts"];
    parts["CS"] = json!({"type": "currentSensor", "parameters": {"gain": 1}});
    parts["REF"] = constant(22.0);
    parts["ERR"] = json!({"type": "sum", "parameters": {"inputs": "|+-", "iconShape": "round"}});
    parts["PI"] = json!({"type": "pi", "parameters": {
        "kp": 0.2, "ki": 2000, "min": -20, "max": 20, "initialIntegral": 0
    }});
    let nets = &mut circuit["nets"];
    let mut bus = nets["p"].take();
    bus.as_array_mut().unwrap().retain(|pin| pin != "V1.p");
    bus.as_array_mut().unwrap().push("CS.n".into());
    nets["p"] = bus;
    nets["source"] = json!(["V1.p", "CS.p"]);
    nets["sense"] = json!(["CS.out", "ERR.in2"]);
    nets["reference"] = json!(["REF.out", "ERR.in1"]);
    nets["error"] = json!(["ERR.out", "PI.in"]);
    nets["shift"] = json!(["PI.out"]);
    for pin in moved {
        let leg = if *pin == "phase" { "2" } else { &pin[5..] };
        let sum = format!("S{leg}");
        circuit["parts"][&sum] =
            json!({"type": "sum", "parameters": {"inputs": "|++", "iconShape": "round"}});
        let nets = &mut circuit["nets"];
        nets[format!("ph{leg}")] = json!([format!("{sum}.out"), format!("PWM.{pin}")]);
        nets[format!("base{leg}")] = json!([format!("P{leg}.out"), format!("{sum}.in1")]);
        let shift = nets["shift"].as_array_mut().unwrap();
        shift.push(format!("{sum}.in2").into());
    }
    Document::from_bytes(&serde_json::to_vec(&circuit).unwrap()).unwrap()
}

#[test]
fn ac_sweep_names_a_further_phase_only_when_the_pi_has_no_earlier_command() {
    let pick = |moved: &[&str]| check(&current_loop(moved), &target(json!({"blockId": "PI"})));
    let plant = |moved: &[&str]| {
        let found = pick(moved).unwrap();
        assert_eq!(found.default_response, "loopGain");
        let plant = found.responses.iter().find(|r| r.kind == "plant").unwrap();
        assert_eq!(found.signals[&plant.reference].kind, "phase");
        plant.reference.clone()
    };
    assert_eq!(plant(&["phase3"]), "S3_out");
    // A block that already names the second leg keeps it when another leg moves too.
    assert_eq!(plant(&["phase", "phase3"]), "S2_out");
    let refused = pick(&["phase3", "phase4"]).unwrap_err();
    assert_eq!(refused.reason, Some("ambiguousCommand"));
}
