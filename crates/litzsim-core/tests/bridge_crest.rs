use litzsim_core::{
    circuit::{Document, Error},
    solver::{Audit, IntegrationMethod, simulate_for_method},
    waves::Waveform,
};

#[test]
fn equivalent_bridge_crest() {
    let doc =
        Document::from_bytes(include_bytes!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    check_crest(&doc, &[], |doc, method| {
        simulate_for_method(doc, method, true, |_| false)
            .map(|(wave, _, _, audit)| (wave, audit.unwrap()))
    });
}

#[cfg(feature = "reference-comparison")]
#[test]
fn reflected_bridge_crest() {
    use litzsim_core::solver::{IdealTransformer, simulate_with_transformers};
    use serde_json::{Value, json};

    let mut input: Value =
        serde_json::from_str(include_str!("commutation_circuits/bridge-crest.litzsim")).unwrap();
    input["parts"]["L1"]["parameters"]["inductance_H"] = json!(1e-5);
    input["parts"]["L2"] = json!({
        "type": "inductor",
        "parameters": {"inductance_H": 2e-5, "initialCurrent_A": 0}
    });
    input["parts"]["Bat"]["parameters"] = json!({"voltage_V": 5.99, "internalResistance_ohm": 2});
    input["nets"]["g"] = json!(["G.ref", "Drive.n"]);
    input["nets"]["p"] = json!(["L1.n"]);
    input["nets"]["s"] = json!(["L2.p"]);
    input["nets"]["n"] = json!(["Ret.n"]);
    input["nets"]["a"][0] = json!("L2.n");
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let transformer = IdealTransformer {
        id: "T1",
        terminals: ["L1.n", "G.ref", "L2.p", "Ret.n"],
        ratio: 2.0,
    };
    check_crest(&doc, &["T1"], |doc, method| {
        simulate_with_transformers(
            doc,
            method,
            std::slice::from_ref(&transformer),
            true,
            |_| false,
        )
        .map(|(wave, _, _, audit)| (wave, audit.unwrap()))
    });
}

fn check_crest(
    doc: &Document,
    extra_ids: &[&str],
    simulate: impl Fn(&Document, IntegrationMethod) -> Result<(Waveform, Audit), Error>,
) {
    const REFERENCES: [(IntegrationMethod, f64); 2] = [
        (IntegrationMethod::BackwardEuler, 1.366e-3),
        (IntegrationMethod::Trapezoidal, 1.382e-3),
    ];

    let mut failures = Vec::new();
    for (method, reference) in REFERENCES {
        match simulate(doc, method) {
            Ok((wave, audit)) => {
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
