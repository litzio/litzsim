use litzsim_core::{
    circuit::Document,
    solver::{IntegrationMethod, simulate_for_method},
};

#[test]
fn equivalent_bridge_crest() {
    let doc =
        Document::from_bytes(include_bytes!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    check_crest(&doc, &[]);
}

#[test]
fn reflected_bridge_crest() {
    use serde_json::{Value, json};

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
    check_crest(&doc, &["T1"]);
}

fn check_crest(doc: &Document, extra_ids: &[&str]) {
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
                    failures.push((method, peak));
                }
            }
            Err(error) => {
                eprintln!("{method:?} h=20 us {error}");
                assert_eq!(error.code, "insufficientPrecision", "{error}");
                let has_time = error
                    .message
                    .split_whitespace()
                    .zip(error.message.split_whitespace().skip(1))
                    .any(|(value, unit)| unit.starts_with('s') && value.parse::<f64>().is_ok());
                assert!(has_time, "{error}");
                assert!(
                    ["DAp", "DBp", "DnA", "DnB"]
                        .iter()
                        .any(|id| error.message.contains(id)),
                    "{error}"
                );
                for id in extra_ids {
                    assert!(error.message.contains(id), "{error}");
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
