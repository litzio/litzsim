use litzsim_core::{circuit::Document, solver::simulate_with_warnings};
use serde_json::{Value, json};

fn example() -> Value {
    serde_json::from_str(include_str!("../../../examples/divide.litzsim")).unwrap()
}

fn document(source: &Value) -> Document {
    Document::from_bytes(&serde_json::to_vec(source).unwrap()).unwrap()
}

#[test]
fn step_to_zero_changes_the_quotient_and_the_entire_formula_once_per_block() {
    let mut source = example();
    for (id, expression) in [("Ratio", "x1/x2"), ("Offset", "5+x1/x2")] {
        source["parts"][id] = json!({
            "type":"mathFunction", "parameters":{"inputCount":2, "expression":expression},
            "record":{"output":true}
        });
        for (net, pin) in [("numerator", "in1"), ("denominator", "in2")] {
            source["nets"][net]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{id}.{pin}")));
        }
    }
    for (num, expected) in [(1.0, 1e8), (1000.0, 1e11), (0.0, 0.0), (-1.0, -1e8)] {
        source["parts"]["NUM"]["parameters"]["value"] = json!(num);
        let (wave, warnings) = simulate_with_warnings(&document(&source), |_| false).unwrap();
        assert_eq!(warnings.len(), 3);
        for id in ["DIV1", "Ratio", "Offset"] {
            let warning = warnings.iter().find(|w| w.part_ids == [id]).unwrap();
            assert_eq!(warning.code, "divisionByZero");
            assert!(warning.message.contains("at 0.00005 s"), "{warning:?}");
        }
        let cols = ["DIV1_out", "Ratio_out", "Offset_out"]
            .map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
        let right = |time| {
            let row = wave.rows().rev().find(|row| row[0] == time).unwrap();
            cols.map(|index| row[index])
        };
        assert_eq!(right(0.0), [num, num, 5.0 + num]);
        assert_eq!(right(0.00005), [expected, 0.0, 0.0]);
        assert_eq!(right(0.0001), [expected, 0.0, 0.0]);
    }
}

#[test]
fn only_exact_zero_is_replaced_even_at_startup() {
    let mut source = example();
    // Exercise a computed zero at startup as well as literal denominators.
    source["parts"]["ONE"] = json!({"type":"constant","parameters":{"value":1}});
    source["parts"]["STEP"] = source["parts"]["DEN"].clone();
    source["parts"]["STEP"]["parameters"]["after"] = json!(1);
    source["parts"]["DEN"] =
        json!({"type":"sum","parameters":{"iconShape":"rectangular","inputs":"+-"}});
    source["nets"]["one"] = json!(["ONE.out", "DEN.in1"]);
    source["nets"]["step"] = json!(["STEP.out", "DEN.in2"]);
    for den in [None, Some(0.0), Some(1e-9), Some(1e-12), Some(-1e-9)] {
        if let Some(value) = den {
            source["parts"]["DEN"] = json!({"type":"constant","parameters":{"value":value}});
            source["nets"].as_object_mut().unwrap().remove("one");
            source["nets"].as_object_mut().unwrap().remove("step");
        }
        let zero = den.unwrap_or_default() == 0.0;
        let expected = 1.0 / if zero { 1e-8 } else { den.unwrap() };
        let (wave, warnings) = simulate_with_warnings(&document(&source), |_| false).unwrap();
        let output = wave
            .channels()
            .iter()
            .position(|c| c.name == "DIV1_out")
            .unwrap();
        assert_eq!(wave.rows().next().unwrap()[0], 0.0);
        assert!(wave.rows().all(|row| row[output] == expected));
        assert_eq!(warnings.len(), usize::from(zero));
        if zero {
            assert_eq!(warnings[0].part_ids, ["DIV1"]);
            assert!(warnings[0].message.contains("at 0 s"));
        }
    }
    source["parts"]["NUM"]["parameters"]["value"] = json!(1e308);
    let error = simulate_with_warnings(&document(&source), |_| false).unwrap_err();
    assert_eq!(error.target_id.as_deref(), Some("DIV1"));
    assert!(error.message.contains("Non-finite control output at 0 s"));
}
