use litzsim_core::{
    circuit::Document,
    solver::{IntegrationMethod, simulate_for_method},
};
use serde_json::{Value, json};

#[test]
fn equivalent_bridge_crest() {
    let doc =
        Document::from_bytes(include_bytes!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    check_crest(&doc);
}

#[test]
fn reflected_bridge_crest() {
    let mut input: Value =
        serde_json::from_str(include_str!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    input["parts"]["L1"]["parameters"]["inductance_H"] = json!(1e-5);
    input["parts"]["L2"] = json!({
        "type": "inductor",
        "parameters": {"inductance_H": 2e-5, "initialCurrent_A": 0}
    });
    input["parts"]["Bat"]["parameters"] = json!({"voltage_V": 5.99, "internalResistance_ohm": 2});
    input["parts"]["T1"] = json!({
        "type": "idealTransformer",
        "parameters": {"turnsRatio": 2}
    });
    input["nets"]["g"] = json!(["G.ref", "Drive.n", "T1.n1"]);
    input["nets"]["p"] = json!(["L1.n", "T1.p1"]);
    input["nets"]["s"] = json!(["L2.p", "T1.p2"]);
    input["nets"]["n"] = json!(["Ret.n", "T1.n2"]);
    input["nets"]["a"][0] = json!("L2.n");
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    check_crest(&doc);
}

#[test]
fn coarse_battery_bridge_certifies_the_first_crest() {
    check_coarse_battery_bridge(280e-6);
}

#[test]
fn coarse_battery_bridge_certifies_the_first_crest_over_nearly_a_period() {
    check_coarse_battery_bridge(980e-6);
}

fn check_coarse_battery_bridge(step: f64) {
    let mut input: Value =
        serde_json::from_str(include_str!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    input["simulation"]["timeStep_s"] = json!(step);
    input["simulation"]["stopTime_s"] = json!(step);
    let onset = (11.98_f64 / 12.).asin() / (std::f64::consts::TAU * 1000.);
    check_event_or_diagnostic(&input, onset, step > 0.5e-3);
}

#[test]
fn harmonic_battery_bridge_certifies_extinction() {
    let mut input: Value =
        serde_json::from_str(include_str!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    input["parts"]["Bat"]["parameters"]["voltage_V"] = json!(12.48);
    input["parts"]["Harmonic"] = json!({
        "type": "sine",
        "parameters": {"amplitude_V":0.5,"frequency_Hz":5000}
    });
    input["nets"]["g"] = json!(["G.ref", "Ret.n", "Harmonic.n"]);
    input["nets"]["harmonic"] = json!(["Drive.n", "Harmonic.p"]);
    check_event_or_diagnostic(&input, 243.563364215e-6, false);
}

fn check_event_or_diagnostic(input: &Value, onset: f64, both_half_cycles: bool) {
    let doc = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
    ] {
        match simulate_for_method(&doc, method, true, |_| false) {
            Ok((wave, _, _, audit)) => {
                let c = audit.unwrap().commutation;
                let current = wave
                    .channels()
                    .iter()
                    .position(|c| c.name == "L1_A")
                    .unwrap();
                eprintln!(
                    "{method:?}, stop={}: {} natural events",
                    input["simulation"]["stopTime_s"], c.natural_events
                );
                assert!(
                    c.natural_events >= 2
                        && c.unresolved_intervals.is_empty()
                        && wave.rows().any(|r| (r[0] - onset).abs() <= 0.5e-12)
                        && wave.rows().any(|r| r[0] > onset && r[current] > 0.)
                        && (!both_half_cycles
                            || (c.natural_events >= 4
                                && wave.rows().any(|r| r[0] > 0.5e-3 && r[current] < 0.)))
                        && wave.rows().last().unwrap()[current] == 0.,
                    "{method:?}, stop={}: events={}, unresolved={:?}",
                    input["simulation"]["stopTime_s"],
                    c.natural_events,
                    c.unresolved_intervals,
                );
            }
            Err(error) => {
                eprintln!(
                    "{method:?}, stop={}: {error}",
                    input["simulation"]["stopTime_s"]
                );
                assert_eq!(error.code, "insufficientPrecision", "{method:?}: {error}");
                assert!(
                    ["DAp", "DBp", "DnA", "DnB"]
                        .iter()
                        .any(|id| error.message.contains(id))
                );
            }
        }
    }
}

fn check_crest(doc: &Document) {
    const REFERENCES: [(IntegrationMethod, f64); 2] = [
        (IntegrationMethod::BackwardEuler, 1.366e-3),
        (IntegrationMethod::Trapezoidal, 1.382e-3),
    ];

    let mut failures = Vec::new();
    for (method, reference) in REFERENCES {
        match simulate_for_method(doc, method, true, |_| false) {
            Ok((wave, _, _, audit)) => {
                let audit = audit.unwrap();
                let current = wave
                    .channels()
                    .iter()
                    .position(|c| c.name == "L1_A")
                    .unwrap();
                let peak = wave.rows().map(|r| r[current]).fold(0.0_f64, f64::max);
                let onset = (11.98_f64 / 12.0).asin() / (std::f64::consts::TAU * 1000.0);
                let onset_row = wave.rows().find(|r| (r[0] - onset).abs() <= 0.5e-12);
                let last = wave.rows().last().unwrap();
                let commutation = audit.commutation;
                eprintln!(
                    "{method:?} h=20 us peak={peak} A events={} onset={:?} unresolved={:?}",
                    commutation.natural_events,
                    onset_row.map(|r| r[0]),
                    commutation.unresolved_intervals,
                );
                if !(0.5 * reference..=2.0 * reference).contains(&peak)
                    || commutation.natural_events < 2
                    || onset_row.is_none()
                    || last[current] != 0.
                    || !commutation.unresolved_intervals.is_empty()
                {
                    failures.push((method, format!("peak={peak} A")));
                }
            }
            Err(error) => {
                failures.push((method, error.to_string()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
