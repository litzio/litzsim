use litzsim_core::circuit::{self, Document, Error};
use serde_json::{Value, json};

const RC: &[u8] = include_bytes!("../../../examples/rc.litzsim");

fn edit(document: &Document, ops: Value) -> Result<circuit::EditResult, Error> {
    let ops: Vec<circuit::Operation> = serde_json::from_value(ops).unwrap();
    circuit::apply(document, &document.revision(), &ops)
}

fn blank() -> Value {
    serde_json::to_value(Document::new()).unwrap()
}

fn read(value: &Value) -> Result<Document, Error> {
    Document::from_bytes(&serde_json::to_vec(value).unwrap())
}

fn rejection(value: &Value, reason: &str, path: &str) -> Error {
    let error = read(value).unwrap_err();
    assert_eq!(error.reason, Some(reason), "{error:?}");
    assert_eq!(error.path.as_deref(), Some(path), "{error:?}");
    error
}

#[test]
fn round_trips_sources_and_resolves_both_transfer_modes_after_frequency_change() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"f_c":"1k", "w_c":"2*pi*f_c", "K_p":2, "esr":"1u"});
    source["parts"]["C1"]["parameters"]["esr_ohm"] = json!(" esr ");
    source["parts"]["TF1"] = json!({
        "type":"transferFunction", "parameters":{"expression":"(K_p*w_c)/(s+w_c)", "initialState":[0.125]}
    });
    source["parts"]["TF2"] = json!({
        "type":"transferFunction", "parameters":{"numerator":["K_p*w_c"],"denominator":[1,"w_c"],"initialState":[0.125]}
    });
    let first = read(&source).unwrap();
    source["variables"]["f_c"] = json!("2k");
    let updated = read(&source).unwrap();
    assert_ne!(first.revision(), updated.revision());
    let saved = updated.to_bytes();
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(stored["variables"], source["variables"]);
    assert_eq!(stored["parts"]["C1"]["parameters"]["esr_ohm"], " esr ");
    assert_eq!(
        stored["parts"]["TF1"]["parameters"]["expression"],
        "(K_p*w_c)/(s+w_c)"
    );
    assert_eq!(
        stored["parts"]["TF2"]["parameters"]["denominator"][1],
        "w_c"
    );
    assert_eq!(Document::from_bytes(&saved).unwrap(), updated);

    let close = |actual: f64, expected: f64| {
        assert!(
            (actual - expected).abs() <= expected.abs() * 1e-14,
            "{actual} != {expected}"
        );
    };
    for (document, frequency) in [(&first, 1000.0), (&updated, 2000.0)] {
        let numeric = serde_json::to_value(document.numeric()).unwrap();
        assert!(numeric.get("variables").is_none());
        assert_eq!(numeric["parts"]["C1"]["parameters"]["esr_ohm"], 1e-6);
        let wc = 2.0 * std::f64::consts::PI * frequency;
        let tf1 = &numeric["parts"]["TF1"]["parameters"];
        let tf2 = &numeric["parts"]["TF2"]["parameters"];
        for (key, expected) in [
            ("numerator", vec![2.0 * wc]),
            ("denominator", vec![1.0, wc]),
        ] {
            for (index, expected) in expected.into_iter().enumerate() {
                let a = tf1[key][index].as_f64().unwrap();
                let b = tf2[key][index].as_f64().unwrap();
                close(a, expected);
                close(b, expected);
                close(a, b);
            }
        }
        assert_eq!(tf1["initialState"], tf2["initialState"]);
    }
}

#[test]
fn parses_scalar_precedence_si_boundaries_and_reverse_dependencies() {
    let cases = [
        ("a_result", 10_000.0001),
        ("100u", 0.0001),
        ("10k", 10_000.0),
        ("5m", 0.005),
        ("1.2e-1M", 120_000.0),
        ("m", 7.0),
        ("M", 8.0),
        ("-2^2", -4.0),
        ("2^-2", 0.25),
        ("2^3^2", 512.0),
        ("-2**3^2", -512.0),
        ("2**-2*4", 1.0),
        ("sqrt(.25)+1.", 1.5),
        ("12.5kOhm + 12.5Kohm", 25_000.0),
        ("1u*100uH", 1e-10),
        ("2F + 3V + 4A + 5Hz + 6W", 20.0),
        ("2e-1KHz", 200.0),
    ];
    let mut source = blank();
    source["variables"] =
        json!({"a_result":"b_middle + 100u", "b_middle":"z_value", "z_value":"10k", "m":7, "M":8});
    for (formula, expected) in cases {
        source["parts"]["G"] = json!({"type":"gain", "parameters":{"gain":formula}});
        let document = read(&source).unwrap();
        let numeric = serde_json::to_value(document.numeric()).unwrap();
        assert_eq!(
            numeric["parts"]["G"]["parameters"]["gain"], expected,
            "{formula}"
        );
    }
}

#[test]
fn diagnoses_expression_failures_at_source_paths() {
    let mut source = blank();
    for (formula, reason) in [
        ("10kOhms", "syntax"),
        ("10us", "syntax"),
        ("10KHz2", "syntax"),
        ("2** *3", "syntax"),
        ("2pi", "syntax"),
        ("2 f_c", "syntax"),
        ("1e+", "syntax"),
        ("s+", "syntax"),
        ("tf([], [1,0])", "syntax"),
        ("f_c", "undefined"),
        ("1/0", "nonFinite"),
        ("sqrt(-1)", "nonFinite"),
        ("log(-1)", "nonFinite"),
        ("ln(0)", "nonFinite"),
        ("asin(2)", "nonFinite"),
        ("exp(1000)", "nonFinite"),
        ("max(3, 1/0)", "nonFinite"),
        ("sin", "syntax"),
        ("SIN()", "syntax"),
        ("sin(1, 2)", "syntax"),
        ("atan2(1)", "syntax"),
        ("pow(1, 2, 3)", "syntax"),
        ("max()", "syntax"),
        ("min(1,)", "syntax"),
        ("hypot(1 2)", "syntax"),
        ("1e308*10", "nonFinite"),
        ("(-2)^.5", "nonFinite"),
    ] {
        source["variables"] = json!({"bad":formula});
        rejection(&source, reason, "/variables/bad");
    }
    for (name, escaped) in [
        ("10z", "10z"),
        ("a/b~c", "a~1b~0c"),
        ("pi", "pi"),
        ("sqrt", "sqrt"),
        ("SIN", "SIN"),
        ("ArCcoS", "ArCcoS"),
        ("Log", "Log"),
        ("s", "s"),
    ] {
        source["variables"] = json!({(name):1});
        rejection(&source, "syntax", &format!("/variables/{escaped}"));
    }
    source["variables"] = json!({"f_c":"w_c", "w_c":"f_c"});
    let error = rejection(&source, "cycle", "/variables/w_c");
    assert_eq!(error.chain.unwrap(), ["f_c", "w_c", "f_c"]);
    source["variables"] = json!({"negative":-2});
    for value in [json!(-2), json!("negative")] {
        source["parts"]["R"] = json!({"type":"resistor", "parameters":{"resistance_ohm":value}});
        rejection(&source, "domain", "/parts/R/parameters/resistance_ohm");
    }
    let duplicate = r#"{"version":19,"variables":{"z":1,"z":2},"parts":{},"nets":{},"layout":{},"simulation":{"timeStep_s":1,"stopTime_s":1}}"#;
    assert!(
        Document::from_bytes(duplicate.as_bytes())
            .unwrap_err()
            .message
            .contains("duplicate key: z")
    );
}

/// Offsets are UTF-16 code units of the source text, the indices a JavaScript string uses.
#[test]
fn locates_expression_failures_in_source_text() {
    let detail =
        |reason: &'static str, start, end| circuit::ExpressionDetail { reason, start, end };
    let mut source = blank();
    source["variables"] = json!({"Ki": 50, "Gc": "Ki/s"});
    for (formula, reason, start, end) in [
        ("sqrtt(Ki)", "unknownFunction", 0, 5),
        ("2*pi*(10k + Ki", "unclosedParenthesis", 5, 6),
        ("max(1, [2", "expectedOperand", 7, 8),
        ("(1+2))", "unmatchedParenthesis", 5, 6),
        ("2*pi*10k\n  + 이득 * 3", "invalidCharacter", 13, 15),
        ("😀+1", "invalidCharacter", 0, 2),
        ("2*pi*10k\n  + fsw", "undefinedVariable", 13, 16),
        ("1 +\n Gc + Gc", "cycle", 5, 7),
        ("atan2(1)", "argumentCount", 0, 8),
        ("hypot()", "argumentCount", 0, 7),
        ("10kx", "invalidUnit", 2, 4),
        ("1e+", "invalidNumber", 0, 3),
        ("sin + 1", "expectedCall", 0, 3),
        ("sin(s)", "sNotAllowed", 4, 5),
        ("2 Ki", "expectedOperator", 2, 3),
        ("1 +", "expectedOperand", 3, 3),
        ("tf([1], [1, 1]", "unclosedParenthesis", 2, 3),
        ("tf([1, 1], [1", "unclosedBracket", 11, 12),
        ("sin(Gc)", "sExpressionNotAllowed", 4, 6),
        ("inf", "infinityNotAllowed", 0, 3),
        ("1 + 2*inf", "infinityNotAllowed", 6, 9),
        ("tf([inf], [1, 1])", "infinityNotAllowed", 4, 7),
    ] {
        source["variables"]["Gc"] = json!(if reason == "cycle" { formula } else { "Ki/s" });
        source["variables"]["bad"] = json!(formula);
        let name = if reason == "cycle" { "Gc" } else { "bad" };
        let error = read(&source).unwrap_err();
        assert_eq!(error.path, Some(format!("/variables/{name}")), "{formula}");
        assert_eq!(
            error.expression.as_deref(),
            Some(&detail(reason, start, end)),
            "{formula}: {error:?}"
        );
    }
    source["variables"] = json!({"Gc": "1/s"});
    for (formula, reason, start, end) in [
        ("s*2", "sNotAllowed", 0, 1),
        ("TF([1],[1,1])", "sNotAllowed", 0, 2),
        ("1 + 2*Gc", "sExpressionNotAllowed", 6, 8),
    ] {
        source["parts"]["G"] = json!({"type":"gain", "parameters":{"gain":formula}});
        let error = read(&source).unwrap_err();
        assert_eq!(error.path.as_deref(), Some("/parts/G/parameters/gain"));
        assert_eq!(
            error.expression.as_deref(),
            Some(&detail(reason, start, end)),
            "{formula}"
        );
    }
    // Existing messages, reasons and byte positions stay as they were.
    source["parts"] = json!({});
    source["variables"] = json!({"bad": "2*pi*(10k + 1"});
    let error = read(&source).unwrap_err();
    assert_eq!(
        (error.reason, error.message.as_str()),
        (Some("syntax"), "Expected ')' at byte 14")
    );
}

#[test]
fn function_catalog_matches_what_expressions_accept() {
    let catalog = circuit::expression_catalog();
    let mut source = blank();
    for function in catalog["functions"].as_array().unwrap() {
        let name = function["name"].as_str().unwrap();
        let minimum = function["minArguments"].as_u64().unwrap() as usize;
        let s_only = function["contexts"] == json!(["sExpression"]);
        let call = |count: usize| {
            let arguments = if name == "tf" {
                vec!["[1]"; count]
            } else {
                vec!["0.5"; count]
            };
            format!("{name}({})", arguments.join(", "))
        };
        for alias in std::iter::once(name).chain(
            function["aliases"]
                .as_array()
                .unwrap()
                .iter()
                .map(|alias| alias.as_str().unwrap()),
        ) {
            source["variables"] = json!({(alias.to_uppercase()): 1});
            if name != "tf" {
                rejection(
                    &source,
                    "syntax",
                    &format!("/variables/{}", alias.to_uppercase()),
                );
            }
        }
        let mut fits = |count: usize| {
            source["variables"] = json!({"v": call(count).replace("[1]", "[1, 1]")});
            read(&source).map_err(|error| error.expression.map(|detail| detail.reason))
        };
        assert!(fits(minimum).is_ok(), "{name}");
        if minimum > 0 && name != "tf" {
            assert_eq!(
                fits(minimum - 1).unwrap_err(),
                Some("argumentCount"),
                "{name}"
            );
        }
        if let Some(maximum) = function["maxArguments"].as_u64() {
            let expected = if name == "tf" {
                "expectedOperator"
            } else {
                "argumentCount"
            };
            assert_eq!(
                fits(maximum as usize + 1).unwrap_err(),
                Some(expected),
                "{name}"
            );
        }
        source["variables"] = json!({});
        source["parts"]["G"] = json!({"type":"gain", "parameters":{"gain":call(minimum)}});
        assert_eq!(read(&source).is_ok(), !s_only, "{name}");
        source["parts"] = json!({});
    }
    let constants = catalog["constants"].as_array().unwrap();
    for constant in constants {
        let name = constant["name"].as_str().unwrap();
        source["variables"] = json!({(name): 1});
        rejection(&source, "syntax", &format!("/variables/{name}"));
        source["variables"] = json!({});
        source["parts"]["G"] = json!({"type":"gain", "parameters":{"gain":name}});
        let numeric = constant["contexts"]
            .as_array()
            .unwrap()
            .contains(&json!("numeric"));
        assert_eq!(read(&source).is_ok(), numeric, "{name}");
        source["parts"] = json!({});
    }
}

#[test]
fn units_conflict_only_with_exact_variable_names() {
    let mut source = blank();
    for unit in ["Ohm", "ohm", "H", "F", "V", "A", "Hz", "W"] {
        let literal = format!("2{unit}");
        source["parts"]["G"] = json!({"type":"gain", "parameters":{"gain":literal}});
        source["variables"] = json!({});
        assert_eq!(
            read(&source)
                .unwrap()
                .evaluated_parameters()
                .resolved_parameters["G"]["gain"],
            2.0
        );
        source["variables"] = json!({(unit):123});
        let error = rejection(&source, "syntax", "/parts/G/parameters/gain");
        assert!(error.message.contains(&format!("'{literal}'")), "{error:?}");
        assert!(error.message.contains(&format!("'2*{unit}'")), "{error:?}");
        source["parts"]["G"]["parameters"]["gain"] = json!(format!("2*{unit}"));
        assert_eq!(
            read(&source)
                .unwrap()
                .evaluated_parameters()
                .resolved_parameters["G"]["gain"],
            246.0
        );
    }
    source["parts"]["G"]["parameters"]["gain"] = json!("2F");
    source["variables"] = json!({"f":123});
    assert_eq!(
        read(&source)
            .unwrap()
            .evaluated_parameters()
            .resolved_parameters["G"]["gain"],
        2.0
    );
}

#[test]
fn prefixed_units_conflict_with_the_full_suffix_or_unit_name() {
    let mut source = blank();
    source["parts"]["G"] = json!({"type":"gain", "parameters":{}});
    let resolved = |source: &Value| {
        read(source)
            .unwrap()
            .evaluated_parameters()
            .resolved_parameters["G"]["gain"]
            .as_f64()
            .unwrap()
    };
    let path = "/parts/G/parameters/gain";
    for (prefix, unit, expected) in [("m", "H", 0.002), ("k", "Hz", 2000.0), ("u", "F", 2e-6)] {
        let suffix = format!("{prefix}{unit}");
        let literal = format!("2{suffix}");
        source["parts"]["G"]["parameters"]["gain"] = json!(literal);
        source["variables"] = json!({(prefix): 123});
        assert_eq!(resolved(&source), expected);

        source["variables"] = json!({(unit): 123});
        let error = rejection(&source, "syntax", path);
        assert!(
            error.message.contains(&format!("'2{prefix}*{unit}'")),
            "{error:?}"
        );

        source["variables"] = json!({(&suffix): 123});
        let error = rejection(&source, "syntax", path);
        assert!(
            error.message.contains(&format!("'2*{suffix}'")),
            "{error:?}"
        );
        source["variables"][unit] = json!(10);
        let error = rejection(&source, "syntax", path);
        assert!(
            error.message.contains(&format!("'2*{suffix}'")),
            "{error:?}"
        );
        source["parts"]["G"]["parameters"]["gain"] = json!(format!("2*{suffix}"));
        assert_eq!(resolved(&source), 246.0);
    }

    source["variables"] = json!({"m": 123, "k": 123});
    for (literal, expected) in [("2m", 0.002), ("4.7k", 4700.0)] {
        source["parts"]["G"]["parameters"]["gain"] = json!(literal);
        assert_eq!(resolved(&source), expected);
    }
}

#[test]
fn checks_unit_collisions_before_resolving_variables_and_in_transfer_expressions() {
    let mut source = blank();
    source["variables"] = json!({"AF":"max(1, 2F)", "F":"AF"});
    rejection(&source, "syntax", "/variables/AF");
    source["variables"] = json!({"F":"2F"});
    rejection(&source, "syntax", "/variables/F");

    source["variables"] = json!({"Ohm":3});
    source["parts"]["TF"] = json!({"type":"transferFunction","parameters":{
        "numerator":["max(1, 2kOhm)"], "denominator":[1,1]
    }});
    let error = rejection(&source, "syntax", "/parts/TF/parameters/numerator/0");
    assert!(error.message.contains("'2k*Ohm'"), "{error:?}");
    source["parts"]["TF"]["parameters"] = json!({"expression":"1/(s+2kOhm)"});
    rejection(&source, "syntax", "/parts/TF/parameters/expression");
    source["parts"]["TF"]["parameters"] = json!({"expression":"1/(s+2k*Ohm)"});
    let inspected = json!(read(&source).unwrap().inspect());
    assert_eq!(
        inspected["transferFunctions"]["TF"]["denominator"],
        json!([1.0, 6000.0])
    );
}

#[test]
fn evaluates_math_functions_with_case_sensitive_variables() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let mut source = blank();
    for (formula, expected) in [
        ("SIN(pi/2)", 1.0),
        ("cos(pi)", -1.0),
        ("tan(pi/4)", 1.0),
        ("asin(1)", FRAC_PI_2),
        ("ArcSin(-1)", -FRAC_PI_2),
        ("acos(0)", FRAC_PI_2),
        ("arccos(-1)", PI),
        ("atan(1)", FRAC_PI_4),
        ("arctan(-1)", -FRAC_PI_4),
        ("atan2(1,-1)", 3.0 * FRAC_PI_4),
        ("sinh(log(2))", 0.75),
        ("cosh(ln(2))", 1.25),
        ("tanh(ln(2))", 0.6),
        ("pow(-2,3)", -8.0),
        ("pwr(-4,.5)", 2.0),
        ("sqr(-3)", 9.0),
        ("sqrt(25)", 5.0),
        ("hypot(-2,3,6)", 7.0),
        ("hypot(-3)", 3.0),
        ("hypot(3e200,4e200)", 5e200),
        ("exp(1)", std::f64::consts::E),
        ("ln(exp(2))", 2.0),
        ("log(exp(3))", 3.0),
        ("log10(1000)", 3.0),
        ("abs(-2)", 2.0),
        ("sign(2)*100+sign(-2)*10+sign(-0)", 90.0),
        ("ceil(-1.3)+ceil(2)*10", 19.0),
        ("floor(-1.3)+floor(2)*10", 18.0),
        ("min(X,x,7,3)+max(X,x,2,3)", 8.0),
        ("max(min(X),hypot(x,3))", 5.0),
    ] {
        source["variables"] = json!({"X":5, "x":4, "result":formula});
        let document = read(&source).unwrap();
        let variables = document.evaluated_parameters().variables;
        let actual = variables["result"].value.number().unwrap();
        assert!(
            (actual - expected).abs() <= expected.abs() * 1e-14,
            "{formula}: {actual}"
        );
    }
    source["variables"]["result"] = json!(format!("max({}, X)", vec!["x"; 300].join(",")));
    let document = read(&source).unwrap();
    let variables = document.evaluated_parameters().variables;
    assert_eq!(variables["result"].value.number().unwrap(), 5.0);
    assert_eq!(variables["X"].uses, ["/variables/result"]);
    assert_eq!(variables["x"].uses, ["/variables/result"]);
}

#[test]
fn exposes_constant_math_in_both_transfer_forms() {
    let mut source = blank();
    source["variables"] = json!({"w_c":"2KHz"});
    source["parts"]["TF"] = json!({
        "type":"transferFunction", "parameters":{"expression":"SIN(pi/2)*s/(s+w_c)"}
    });
    let document = read(&source).unwrap();
    let inspect = json!(document.inspect());
    let transfer = &inspect["transferFunctions"]["TF"];
    assert_eq!(transfer["numerator"], json!([1.0, 0.0]));
    assert_eq!(transfer["denominator"], json!([1.0, 2000.0]));
    assert_eq!(
        transfer["syntax"]["expression"][3],
        json!({"kind":"call", "name":"SIN", "arguments":[2]})
    );

    source["parts"]["TF"]["parameters"] = json!({
        "numerator":["pwr(-3, 2)**2"], "denominator":[1,"max(w_c, sqrt(4)*10Hz)"]
    });
    let document = read(&source).unwrap();
    let inspect = json!(document.inspect());
    let transfer = &inspect["transferFunctions"]["TF"];
    assert_eq!(transfer["numerator"], json!([81.0]));
    assert_eq!(transfer["denominator"], json!([1.0, 2000.0]));
    source["parts"]["TF"]["parameters"]["numerator"][0] = json!("asin(2)");
    rejection(&source, "nonFinite", "/parts/TF/parameters/numerator/0");
    for formula in [
        "sin(s)/(s+1)",
        "min(1, s**0)/(s+1)",
        "max(1, cos(0), s)/(s+1)",
    ] {
        source["parts"]["TF"]["parameters"] = json!({"expression":formula});
        let error = rejection(&source, "domain", "/parts/TF/parameters/expression");
        assert!(
            error.message.contains("arguments cannot contain s"),
            "{error:?}"
        );
    }
}

#[test]
fn validates_transfer_polynomials_and_reports_original_fields() {
    let mut source = blank();
    source["variables"] = json!({"zero":0});
    let path = "/parts/TF/parameters";
    for (parameters, reason, field) in [
        (
            json!({"expression":"1/(zero*s+s^0)"}),
            "domain",
            "expression",
        ),
        (
            json!({"expression":"1/(s^2-s^2+1)"}),
            "domain",
            "expression",
        ),
        (json!({"expression":"s^2/(s+1)"}), "domain", "expression"),
        (json!({"expression":"1/(s^9+1)"}), "domain", "expression"),
        (json!({"expression":"1/(s^-9+1)"}), "domain", "expression"),
        (
            json!({"expression":"(1/s^8)/(s+1)"}),
            "domain",
            "expression",
        ),
        (
            json!({"expression":"sqrt(s)/(s+1)"}),
            "domain",
            "expression",
        ),
        (json!({"expression":"s+1"}), "domain", "expression"),
        (
            json!({"expression":"tf([1],[0,1])"}),
            "domain",
            "expression",
        ),
        (
            json!({"expression":"1/(s+1)","numerator":[1]}),
            "domain",
            "expression",
        ),
        (
            json!({"expression":"1/(s+1)","initialState":["zero"]}),
            "domain",
            "initialState",
        ),
        (json!({"numerator":[1]}), "domain", "denominator"),
        (
            json!({"numerator":[1],"denominator":["zero",1]}),
            "domain",
            "denominator",
        ),
        (
            json!({"numerator":["1/zero"],"denominator":[1,1]}),
            "nonFinite",
            "numerator/0",
        ),
        (
            json!({"numerator":["missing"],"denominator":[1,1]}),
            "undefined",
            "numerator/0",
        ),
    ] {
        source["parts"]["TF"] = json!({"type":"transferFunction","parameters":parameters});
        rejection(&source, reason, &format!("{path}/{field}"));
    }
    for (expression, numerator, order) in [
        ("1/(s^2-s^2+s)", vec![1.0], 1),
        ("1/(s^4+1)", vec![1.0], 4),
        ("1/(s^-1+1)", vec![1.0, 0.0], 1),
        ("(1/s)/(s+1)", vec![1.0], 2),
        ("tf([1],[1,0])", vec![1.0], 1),
        ("(s/3+1)/(s+1)", vec![1.0 / 3.0, 1.0], 1),
        ("1/(s+1)^8", vec![1.0], 8),
    ] {
        source["parts"]["TF"]["parameters"] = json!({"expression":expression});
        let document = read(&source).unwrap();
        let resolved = json!(document.evaluated_parameters());
        let tf = &resolved["transferFunctions"]["TF"];
        assert_eq!(tf["numerator"], json!(numerator));
        assert_eq!(tf["order"], order);
    }
    source["parts"]["TF"]["parameters"] = json!({
        "expression": "(2*(s+1)/sqrt(4))/((s+1)^3)"
    });
    let document = read(&source).unwrap();
    let numeric = serde_json::to_value(document.numeric()).unwrap();
    assert_eq!(
        numeric.pointer(&format!("{path}/numerator")).unwrap(),
        &json!([1.0, 1.0])
    );
    assert_eq!(
        numeric.pointer(&format!("{path}/denominator")).unwrap(),
        &json!([1.0, 3.0, 3.0, 1.0])
    );
}

#[test]
fn resolves_source_preview_and_pwm_clock_settings_through_core_entry_points() {
    use litzsim_core::{layout, solver};
    let mut source = blank();
    source["variables"] = json!({"rate":"10k"});
    source["parts"]["PWM"] = json!({
        "type":"pwm", "parameters":{"frequency_Hz":"rate","duty":0.25}
    });
    source["parts"]["ZOH"] = json!({
        "type":"sampler", "parameters":{"soc":{"mode":"pwm","pwm":"PWM","position":0.5}}
    });
    let document = read(&source).unwrap();
    assert_eq!(
        serde_json::to_value(solver::source_preview(&document, "PWM").unwrap()).unwrap(),
        serde_json::to_value(solver::source_preview(document.numeric(), "PWM").unwrap()).unwrap()
    );
    let schematic = serde_json::to_value(layout::layout(&document).unwrap()).unwrap();
    assert_eq!(schematic["revision"], document.revision());
    assert!(
        schematic["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|symbol| {
                symbol["id"] == "ZOH"
                    && symbol["clock"]["modes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|mode| mode["mode"] == "pwm" && mode["references"] == json!(["PWM"]))
            })
    );
}

#[test]
fn rename_then_remove_branch_uses_the_current_formula_circuit_layout() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("1k");
    let document = read(&source).unwrap();
    let operations: Vec<circuit::Operation> = serde_json::from_value(json!([
        {"op":"rename","id":"VC","newId":"VMOUT"},
        {"op":"removeBranch","terminals":["V1.p","R1.p"],"from":[0,32],"to":[96,32]}
    ]))
    .unwrap();

    let edited = circuit::apply(&document, &document.revision(), &operations).unwrap();
    let inspected = edited.document.inspect();
    assert!(!inspected.pin_nets.contains_key("VC.p"));
    assert_eq!(inspected.pin_nets["VMOUT.p"], Some("output"));
    assert_eq!(inspected.pin_nets["V1.p"], None);
    assert_eq!(inspected.pin_nets["R1.p"], None);
    let saved: Value = serde_json::from_slice(&edited.document.to_bytes()).unwrap();
    assert_eq!(saved["parts"]["R1"]["parameters"]["resistance_ohm"], "1k");
}

#[test]
fn batch_attributes_a_parameter_failure_to_its_own_edit() {
    let document = Document::from_bytes(RC).unwrap();
    let ops = serde_json::from_value::<Vec<circuit::Operation>>(json!([
        {"op":"setParameter", "id":"C1", "key":"capacitance_F", "value":"-1u"},
        {"op":"setParameter", "id":"C1", "key":"initialVoltage_V", "value":2}
    ]))
    .unwrap();
    let error = circuit::apply(&document, &document.revision(), &ops).unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/C1/parameters/capacitance_F")
    );
    assert_eq!(error.operation, Some(1));
}

#[test]
fn rename_variable_preserves_expression_tokens_values_and_history() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"Kp":2, "Kp2":"  sqrt(Kp) + Kp * (2.0e-3kHz) "});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(" Kp + Kp2 ");
    source["parts"]["TF1"] =
        json!({"type":"transferFunction","parameters":{"expression":"Kp/(s + Kp2)"}});
    source["parts"]["TF2"] = json!({"type":"transferFunction","parameters":{"numerator":["Kp"],"denominator":[1," Kp "]}});
    source["parts"]["M1"] =
        json!({"type":"mathFunction","parameters":{"inputCount":1,"expression":"sin(t) + x1*Kp"}});
    let before = read(&source).unwrap();
    let ops: Vec<circuit::Operation> = serde_json::from_value(json!([
        {"op":"renameVariable","name":"Kp","newName":"gain"}
    ]))
    .unwrap();
    let result = circuit::apply(&before, &before.revision(), &ops).unwrap();
    let after = &result.document;
    let stored = json!(after);
    assert_eq!(
        stored["variables"],
        json!({"gain":2,"Kp2":"  sqrt(gain) + gain * (2.0e-3kHz) "})
    );
    assert_eq!(
        stored["parts"]["R1"]["parameters"]["resistance_ohm"],
        " gain + Kp2 "
    );
    assert_eq!(
        stored["parts"]["TF1"]["parameters"]["expression"],
        "gain/(s + Kp2)"
    );
    assert_eq!(stored["parts"]["TF2"]["parameters"]["numerator"][0], "gain");
    assert_eq!(
        stored["parts"]["TF2"]["parameters"]["denominator"][1],
        " gain "
    );
    assert_eq!(
        stored["parts"]["M1"]["parameters"]["expression"],
        "sin(t) + x1*gain"
    );
    assert_eq!(
        json!(before.inspect())["resolvedParameters"],
        json!(after.inspect())["resolvedParameters"]
    );
    assert_eq!(result.receipt.modified, ["M1", "R1", "TF1", "TF2"]);
    assert_eq!(result.receipt.affected_parts, result.receipt.modified);
    assert_eq!(result.receipt.changed_variables, ["Kp", "Kp2", "gain"]);
    let capture = circuit::Operation::RenameVariable {
        name: "gain".into(),
        new_name: "x".into(),
    };
    let error = circuit::apply(after, &after.revision(), &[capture]).unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/M1/parameters/expression")
    );
    let undo = circuit::undo(after, &after.revision(), &before.revision(), &before).unwrap();
    assert_eq!(undo.document, before);
    assert_eq!(
        circuit::redo(&undo.document, &before.revision(), &after.revision(), after)
            .unwrap()
            .document,
        *after
    );
}

#[test]
fn rename_variable_rejects_capture_at_the_responsible_operation() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"other":"2mH"});
    source["parts"]["M1"] =
        json!({"type":"mathFunction","parameters":{"inputCount":1,"expression":"x1+t"}});
    let before = read(&source).unwrap();
    let apply = |from: &str, to: &str, value: &str| {
        let ops: Vec<circuit::Operation> = serde_json::from_value(json!([
            {"op":"setVariable","name":"k","value":2},
            {"op":"renameVariable","name":from,"newName":to},
            {"op":"setParameter","id":"R1","key":"resistance_ohm","value":value}
        ]))
        .unwrap();
        circuit::apply(&before, &before.revision(), &ops)
    };
    for name in [
        "other", "k", "pi", "s", "SQRT", "1x", "", "x1", "t", "H", "mH",
    ] {
        let error = apply("k", name, "new").unwrap_err();
        assert_eq!(error.operation, Some(2), "{error:?}");
        let expected = match name {
            "x1" | "t" => "/parts/M1/parameters/expression".into(),
            "H" | "mH" => "/variables/other".into(),
            _ => format!("/variables/{name}"),
        };
        assert_eq!(error.path, Some(expected));
    }
    assert_eq!(
        apply("missing", "new", "new").unwrap_err().operation,
        Some(2)
    );
    let invalid: Vec<circuit::Operation> = serde_json::from_value(json!([
        {"op":"setVariable","name":"k","value":"missing"},
        {"op":"renameVariable","name":"k","newName":"new"}
    ]))
    .unwrap();
    assert_eq!(
        circuit::apply(&before, &before.revision(), &invalid)
            .unwrap_err()
            .operation,
        Some(1)
    );
    assert_eq!(apply("k", "new", "-new").unwrap_err().operation, Some(3));
    assert_eq!(apply("k", "new", "new").unwrap().receipt.modified, ["R1"]);
    assert_eq!(before, read(&source).unwrap());
}

#[test]
fn batch_validates_variable_drafts_and_attributes_indirect_failures() {
    let document = Document::from_bytes(RC).unwrap();
    let apply = |document: &Document, ops: Value| {
        let ops = serde_json::from_value::<Vec<circuit::Operation>>(ops).unwrap();
        circuit::apply(document, &document.revision(), &ops)
    };
    let edited = apply(
        &document,
        json!([
            {"op":"setVariable", "name":"cap", "value":"base + base/2"},
            {"op":"setParameter", "id":"C1", "key":"capacitance_F", "value":"cap"},
            {"op":"setVariable", "name":"base", "value":"unit"},
            {"op":"setVariable", "name":"unit", "value":"2u"}
        ]),
    )
    .unwrap()
    .document;
    assert_eq!(json!(edited.inspect())["variables"]["cap"]["value"], 3e-6);
    assert_eq!(
        json!(edited.inspect())["variables"]["base"]["uses"],
        json!(["/variables/cap"])
    );

    let error = apply(
        &edited,
        json!([
            {"op":"setVariable", "name":"unit", "value":"-2u"},
            {"op":"setParameter", "id":"C1", "key":"initialVoltage_V", "value":2}
        ]),
    )
    .unwrap_err();
    assert_eq!(error.operation, Some(1));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/C1/parameters/capacitance_F")
    );
    assert_eq!(error.reason, Some("domain"));

    let changed = apply(
        &edited,
        json!([
            {"op":"setVariable", "name":"unit", "value":"0.002m"}
        ]),
    )
    .unwrap();
    assert_ne!(
        changed.receipt.after_revision,
        changed.receipt.before_revision
    );
    assert_eq!(changed.receipt.changed_variables, ["unit"]);
    assert_eq!(changed.receipt.affected_parts, ["C1"]);
    assert!(changed.receipt.modified.is_empty());

    for (draft, reason) in [
        ("10kUnknown", "syntax"),
        ("missing", "undefined"),
        ("1/0", "nonFinite"),
        ("cap", "cycle"),
    ] {
        let error = apply(
            &edited,
            json!([{"op":"setVariable", "name":"unit", "value":draft}]),
        )
        .unwrap_err();
        assert_eq!(error.reason, Some(reason), "{error:?}");
        assert_eq!(error.operation, Some(1));
        if reason == "cycle" {
            assert_eq!(error.chain.unwrap(), ["base", "unit", "cap", "base"]);
        }
    }
    let error = apply(
        &document,
        json!([
            {"op":"setParameter", "id":"R1", "key":"resistance_ohm", "value":"-1k"}
        ]),
    )
    .unwrap_err();
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/R1/parameters/resistance_ohm")
    );
    assert_eq!(error.reason, Some("domain"));
}

#[test]
fn transfer_edits_validate_the_complete_mode_and_keep_initial_state_diagnostics() {
    let mut source = blank();
    source["variables"] = json!({"order":1,"lead":1,"offset":"2k"});
    source["parts"]["TF"] = json!({
        "type":"transferFunction",
        "parameters":{"expression":"1/(s^order+offset)", "initialState":[0.25]}
    });
    let document = read(&source).unwrap();
    let apply = |document: &Document, ops: Value| {
        let ops = serde_json::from_value::<Vec<circuit::Operation>>(ops).unwrap();
        circuit::apply(document, &document.revision(), &ops)
    };
    let numerator =
        json!({"op":"setParameter", "id":"TF", "key":"numerator", "value":["offset",1,1]});
    let denominator =
        json!({"op":"setParameter", "id":"TF", "key":"denominator", "value":["lead", 1, "offset"]});
    for (operations, missing) in [
        (json!([numerator]), "denominator"),
        (json!([denominator]), "numerator"),
    ] {
        let incomplete = apply(&document, operations).unwrap_err();
        assert_eq!(incomplete.operation, Some(1));
        assert_eq!(
            incomplete.path.unwrap(),
            format!("/parts/TF/parameters/{missing}")
        );
    }

    for (operations, index) in [
        (json!([numerator, denominator]), 2),
        (json!([denominator, numerator]), 1),
    ] {
        let edited = apply(&document, operations).unwrap();
        assert_eq!(edited.receipt.notices[0].operation, index);
        assert_eq!(
            json!(edited.document.inspect())["resolvedParameters"]["TF"],
            json!({"numerator":[2000.0,1.0,1.0],"denominator":[1.0,1.0,2000.0]})
        );
        let error = apply(
            &edited.document,
            json!([
                {"op":"setVariable", "name":"lead", "value":0},
                {"op":"setVariable", "name":"offset", "value":"3k"}
            ]),
        )
        .unwrap_err();
        assert_eq!(error.operation, Some(1));
        assert_eq!(
            error.path.as_deref(),
            Some("/parts/TF/parameters/denominator")
        );

        let expression = apply(&edited.document, json!([
            {"op":"setParameter", "id":"TF", "key":"expression", "value":"(2*offset)/(s+offset)"}
        ])).unwrap().document;
        assert_eq!(
            json!(expression)["parts"]["TF"]["parameters"],
            json!({"expression":"(2*offset)/(s+offset)"})
        );
    }

    let explicit_state = json!({"op":"setParameter","id":"TF","key":"initialState","value":[1,2]});
    let with_state = apply(&document, json!([explicit_state, numerator, denominator])).unwrap();
    assert!(with_state.receipt.notices.is_empty());
    assert_eq!(
        json!(with_state.document.inspect())["resolvedParameters"]["TF"]["initialState"],
        json!([1.0, 2.0])
    );

    let error = apply(
        &document,
        json!([
            {"op":"setVariable", "name":"order", "value":2}
        ]),
    )
    .unwrap_err();
    assert_eq!(error.reason, Some("domain"));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/TF/parameters/initialState")
    );
    assert_eq!(error.operation, Some(1));
    assert_eq!(document, read(&source).unwrap());
}

#[test]
fn branch_cut_uses_existing_geometry_while_transfer_mode_is_incomplete() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["parts"]["TF"] =
        json!({"type":"transferFunction","parameters":{"expression":"1/(s+1)"}});
    source["layout"]["TF"] = json!({"x":50,"y":50});
    let document = read(&source).unwrap();
    let drawing = litzsim_core::layout::layout(&document).unwrap();
    let segment = drawing
        .segments
        .iter()
        .find(|segment| segment.net_id == "input")
        .unwrap();
    let ops = serde_json::from_value::<Vec<circuit::Operation>>(json!([
        {"op":"setParameter", "id":"TF", "key":"numerator", "value":[2]},
        {"op":"removeBranch", "terminals":segment.terminals, "from":segment.from, "to":segment.to},
        {"op":"setParameter", "id":"TF", "key":"denominator", "value":[1, 2]}
    ]))
    .unwrap();
    let edited = circuit::apply(&document, &document.revision(), &ops).unwrap();
    assert_eq!(
        json!(edited.document.inspect())["resolvedParameters"]["TF"]["numerator"],
        json!([2.0])
    );
    assert!(edited.receipt.nets.contains_key("input"));
}

#[test]
fn cycle_attributes_only_edits_to_variables_on_the_closed_chain() {
    let mut source: Value = serde_json::from_slice(RC).unwrap();
    source["variables"] = json!({"a":1, "b":"a+c", "c":1});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("b");
    let document = read(&source).unwrap();
    let ops = serde_json::from_value::<Vec<circuit::Operation>>(json!([
        {"op":"setVariable", "name":"a", "value":"b"},
        {"op":"setVariable", "name":"c", "value":2}
    ]))
    .unwrap();
    let error = circuit::apply(&document, &document.revision(), &ops).unwrap_err();
    assert_eq!(error.reason, Some("cycle"));
    assert_eq!(error.chain.as_deref().unwrap(), ["a", "b", "a"]);
    assert_eq!(error.operation, Some(1));
}

fn controller(kind: &str, min: Value, max: Value) -> Value {
    let mut parameters = json!({"min":min, "max":max});
    let own = match kind {
        "pi" => json!({"kp":2, "ki":5, "initialIntegral":0}),
        "integrator" => json!({"initialValue":0}),
        _ => json!({}),
    };
    let own = own.as_object().unwrap().clone();
    parameters.as_object_mut().unwrap().extend(own);
    json!({"type":kind, "parameters":parameters})
}

#[test]
fn unlimited_limits_stay_text_through_every_document_operation() {
    let apply = |document: &Document, ops: Value| {
        let ops = serde_json::from_value::<Vec<circuit::Operation>>(ops).unwrap();
        circuit::apply(document, &document.revision(), &ops)
            .unwrap()
            .document
    };
    let limits = |parameters: &Value| [parameters["min"].clone(), parameters["max"].clone()];
    let unlimited = [json!("-inf"), json!("inf")];
    let added = apply(
        &Document::new(),
        json!([
            {"op":"add", "type":"pi"}, {"op":"add", "type":"integrator"},
            {"op":"add", "type":"limiter"}
        ]),
    );
    let inspected = json!(added.inspect());
    for source in ["document", "resolvedParameters"] {
        let parameters = |id: &str| match source {
            "document" => inspected["document"]["parts"][id]["parameters"].clone(),
            _ => inspected[source][id].clone(),
        };
        assert_eq!(limits(&parameters("PI1")), unlimited, "{source}");
        assert_eq!(limits(&parameters("INT1")), unlimited, "{source}");
        assert_eq!(
            limits(&parameters("LIM1")),
            [json!(0.0), json!(1.0)],
            "{source}"
        );
    }

    // Spaces around the text do not reach the file.
    let edited = apply(
        &added,
        json!([
            {"op":"setParameter", "id":"LIM1", "key":"max", "value":" inf "},
            {"op":"setParameter", "id":"PI1", "key":"min", "value":-2}
        ]),
    );
    let stored: Value = serde_json::from_slice(&edited.to_bytes()).unwrap();
    assert_eq!(
        limits(&stored["parts"]["LIM1"]["parameters"]),
        [json!(0.0), json!("inf")]
    );
    assert_eq!(
        limits(&stored["parts"]["PI1"]["parameters"]),
        [json!(-2.0), json!("inf")]
    );
    let reopened = read(&stored).unwrap();
    assert_eq!(reopened, edited);
    let undone = circuit::undo(&reopened, &reopened.revision(), &added.revision(), &added).unwrap();
    assert_eq!(undone.document.to_bytes(), added.to_bytes());

    let fragment = circuit::copy(&edited, &["LIM1".into(), "INT1".into()]).unwrap();
    let pasted = apply(&edited, json!([{"op":"paste", "fragment":fragment}]));
    let folded = apply(
        &pasted,
        json!([{"op":"createSubcircuit", "ids":["PI1", "LIM2"], "name":"Loop"}]),
    );
    let stored: Value = serde_json::from_slice(&folded.to_bytes()).unwrap();
    assert_eq!(
        limits(&stored["parts"]["INT2"]["parameters"]),
        unlimited,
        "{stored}"
    );
    let inner = &stored["subcircuits"]["Loop"]["parts"];
    assert_eq!(
        limits(&inner["PI1"]["parameters"]),
        [json!(-2.0), json!("inf")]
    );
    assert_eq!(
        limits(&inner["LIM2"]["parameters"]),
        [json!(0.0), json!("inf")]
    );
    let block = stored["parts"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, part)| part["type"] == "subcircuit")
        .unwrap()
        .0;
    let expanded = apply(
        &read(&stored).unwrap(),
        json!([{"op":"expandSubcircuit", "id":block}]),
    );
    let stored: Value = serde_json::from_slice(&expanded.to_bytes()).unwrap();
    let unlimited_tops = stored["parts"]
        .as_object()
        .unwrap()
        .values()
        .filter(|part| part["parameters"]["max"] == "inf")
        .count();
    assert_eq!(unlimited_tops, 5);
}

#[test]
fn infinity_is_rejected_outside_a_limit_of_its_own_sign() {
    let mut source = blank();
    source["variables"] = json!({"top": 3});
    for kind in ["pi", "limiter", "integrator"] {
        for (min, max) in [
            (json!("-inf"), json!("inf")),
            (json!(-1), json!("inf")),
            (json!("-inf"), json!("top")),
        ] {
            source["parts"] = json!({"P": controller(kind, min, max)});
            read(&source).unwrap();
        }
        for (min, max, key, start) in [
            (json!("inf"), json!("inf"), "min", 0),
            (json!("-inf"), json!("-inf"), "max", 1),
            (json!(0), json!("2*inf"), "max", 2),
            (json!(0), json!("inf + top"), "max", 0),
            (json!("-(inf)"), json!(1), "min", 2),
        ] {
            source["parts"] = json!({"P": controller(kind, min, max)});
            let error = rejection(&source, "domain", &format!("/parts/P/parameters/{key}"));
            let detail = error.expression.as_deref().unwrap();
            assert_eq!(
                (detail.reason, detail.start, detail.end),
                ("infinityNotAllowed", start, start + 3)
            );
            assert_eq!(error.target_id.as_deref(), Some("P"));
            assert!(
                error
                    .message
                    .contains("inf alone as max or -inf alone as min")
            );
        }
    }
    // Other spellings are ordinary names, so an existing variable keeps working.
    for (text, start) in [("Inf", 0), ("-INF", 1), ("infinity", 0)] {
        source["parts"] = json!({"P": controller("limiter", json!(text), json!(1))});
        let error = rejection(&source, "undefined", "/parts/P/parameters/min");
        let detail = error.expression.as_deref().unwrap();
        assert_eq!((detail.reason, detail.start), ("infinitySpelling", start));
        assert!(
            error.message.contains("-inf alone as min"),
            "{}",
            error.message
        );
    }
    source["variables"]["Inf"] = json!(-2);
    source["parts"] = json!({"P": controller("limiter", json!("Inf"), json!(1))});
    read(&source).unwrap();
    for (part, key) in [
        (
            json!({"type":"resistor", "parameters":{"resistance_ohm":"inf"}}),
            "resistance_ohm",
        ),
        (
            json!({"type":"pi", "parameters":{"kp":1, "ki":"inf", "initialIntegral":0, "min":0, "max":1}}),
            "ki",
        ),
        (
            json!({"type":"mathFunction", "parameters":{"inputCount":1, "expression":"min(x1, inf)"}}),
            "expression",
        ),
        (
            json!({"type":"transferFunction", "parameters":{"expression":"inf/(s+1)"}}),
            "expression",
        ),
    ] {
        source["parts"] = json!({"P": part});
        let error = rejection(&source, "domain", &format!("/parts/P/parameters/{key}"));
        assert_eq!(
            error.expression.unwrap().reason,
            "infinityNotAllowed",
            "{key}"
        );
    }

    // A wrapping range is finite. The error names every limit to set first.
    for (min, max, key, first) in [
        (
            json!("-inf"),
            json!("inf"),
            "min",
            "set min and max to numbers first",
        ),
        (json!(0), json!("inf"), "max", "set max to a number first"),
    ] {
        source["parts"] = json!({"P": controller("integrator", min, max)});
        let document = read(&source).unwrap();
        let ops: Vec<circuit::Operation> = serde_json::from_value(json!([
            {"op":"setParameter", "id":"P", "key":"initialValue", "value":0.5},
            {"op":"setParameter", "id":"P", "key":"limitMode", "value":"wrap"}
        ]))
        .unwrap();
        let error = circuit::apply(&document, &document.revision(), &ops).unwrap_err();
        assert_eq!(error.operation, Some(2));
        assert_eq!(error.path, Some(format!("/parts/P/parameters/{key}")));
        assert!(error.message.ends_with(first), "{}", error.message);
        assert_eq!(error.expression.unwrap().reason, "finiteLimitRequired");
    }
}

/// v25 let a variable be called `inf`. Its value still drives every use after
/// the name became the unlimited limit.
#[test]
fn upgrading_renames_a_variable_called_inf_in_each_scope() {
    let mut old = blank();
    old["version"] = json!(25);
    old["variables"] = json!({"inf":4, "inf_1":7, "twice":"2*inf"});
    old["parts"] = json!({
        "P": controller("pi", json!("-inf"), json!("inf")),
        "M": {"type":"mathFunction", "parameters":{"inputCount":1, "expression":"x1*inf"}},
        "X": {"type":"subcircuit", "definition":"D", "parameters":{"inf":"inf + 1"}},
        "Y": {"type":"subcircuit", "definition":"D", "parameters":{}}
    });
    old["subcircuits"] = json!({"D": {
        "variables":{"inf":"3"},
        "parts":{"L": controller("limiter", json!(0), json!("inf"))},
        "nets":{}, "layout":{}
    }});
    let bytes = serde_json::to_vec(&old).unwrap();
    let (document, upgraded_from) = Document::from_bytes_with_version(&bytes).unwrap();
    assert_eq!(upgraded_from, Some(25));
    let stored: Value = serde_json::from_slice(&document.to_bytes()).unwrap();
    assert_eq!(
        stored["variables"],
        json!({"inf_1":7, "inf_2":4, "twice":"2*inf_2"})
    );
    assert_eq!(stored["parts"]["P"]["parameters"]["min"], "-inf_2");
    assert_eq!(stored["parts"]["P"]["parameters"]["max"], "inf_2");
    assert_eq!(stored["parts"]["M"]["parameters"]["expression"], "x1*inf_2");
    assert_eq!(
        stored["parts"]["X"]["parameters"],
        json!({"inf_1":"inf_2 + 1"})
    );
    let definition = &stored["subcircuits"]["D"];
    assert_eq!(definition["variables"], json!({"inf_1":"3"}));
    assert_eq!(definition["parts"]["L"]["parameters"]["max"], "inf_1");
    let flat = document.flat_json().unwrap();
    assert_eq!(flat["parts"]["P"]["parameters"]["min"], -4.0);
    assert_eq!(flat["parts"]["P"]["parameters"]["max"], 4.0);
    assert_eq!(flat["parts"]["X/L"]["parameters"]["max"], 5.0);
    assert_eq!(flat["parts"]["Y/L"]["parameters"]["max"], 3.0);
    assert_eq!(read(&stored).unwrap(), document);

    // From v26 on the name is taken.
    old["version"] = json!(26);
    rejection(&old, "syntax", "/variables/inf");
}

/// Samplers of a ramp that equals the time, so each held value is the instant
/// it was sampled. `Z` runs beside two blocks of one definition.
fn sampled_ramp(frequency: Value, phase: Value) -> Value {
    let hold = |frequency: Value, phase: Value| {
        json!({"type":"sampler","record":{"output":true},
            "parameters":{"soc":{"mode":"fixed","frequency_Hz":frequency,"phase_deg":phase}}})
    };
    let mut source = blank();
    source["simulation"] = json!({"timeStep_s":7e-6,"stopTime_s":5e-4});
    source["variables"] = json!({"fsw":"10kHz","lead":90});
    source["subcircuits"] = json!({"Hold":{
        "variables":{"rate":1000,"shift":0},
        "parts":{
            "in":{"type":"inputPort","parameters":{"side":"left"}},
            "Z":hold(json!("rate"), json!("shift/2"))
        },
        "nets":{"r":["in.p","Z.in"]},
        "layout":{"in":{"x":0,"y":0},"Z":{"x":4,"y":0}}
    }});
    source["parts"] = json!({
        "R":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":1,"finalValue":1}},
        "Z":hold(frequency, phase),
        "X1":{"type":"subcircuit","definition":"Hold","parameters":{"rate":"fsw","shift":"2*lead"}},
        "X2":{"type":"subcircuit","definition":"Hold","parameters":{"rate":"2*fsw"}}
    });
    source["nets"] = json!({"r":["R.out","Z.in","X1.in","X2.in"]});
    source
}

/// The distinct values each sampler holds after its initial zero.
fn sampled_at(document: &Document, channel: &str) -> Vec<f64> {
    let wave = litzsim_core::solver::simulate(document, || false).unwrap();
    let index = wave.channels().iter().position(|c| c.name == channel);
    let index = index.unwrap_or_else(|| panic!("no channel {channel}"));
    let mut held: Vec<f64> = wave.rows().map(|row| row[index]).collect();
    held.dedup();
    held.retain(|value| *value != 0.0);
    held
}

fn assert_ticks(document: &Document, channel: &str, frequency: f64, phase_deg: f64) {
    let held = sampled_at(document, channel);
    let ticks: Vec<f64> = (0..)
        .map(|n| (f64::from(n) + phase_deg / 360.0) / frequency)
        .skip_while(|time| *time == 0.0)
        // The run ends at 0.5 ms. A sample exactly there is not compared.
        .take_while(|time| *time < 5e-4 - 1e-9)
        .collect();
    assert!(held.len() >= ticks.len(), "{channel}: {held:?}");
    for (held, tick) in held.iter().zip(&ticks) {
        assert!((held - tick).abs() < 1e-12, "{channel}: {held} != {tick}");
    }
}

#[test]
fn sampler_clock_expressions_sample_when_their_numbers_do() {
    let document = read(&sampled_ramp(json!("fsw"), json!("lead"))).unwrap();
    let numbers = read(&sampled_ramp(json!(10_000), json!(90))).unwrap();
    let rows = |document: &Document| {
        let wave = litzsim_core::solver::simulate(document, || false).unwrap();
        wave.rows()
            .map(|row| row.iter().map(|value| value.to_bits()).collect())
            .collect::<Vec<Vec<u64>>>()
    };
    assert_eq!(rows(&document), rows(&numbers));
    let check = |document: &Document, fsw: f64, lead: f64| {
        assert_ticks(document, "Z_out", fsw, lead);
        assert_ticks(document, "X1/Z_out", fsw, lead);
        assert_ticks(document, "X2/Z_out", 2.0 * fsw, 0.0);
    };
    check(&document, 1e4, 90.0);

    // One variable moves the sampler and the block it is passed to.
    let ops: Vec<circuit::Operation> = serde_json::from_value(json!([
        {"op":"setVariable","name":"fsw","value":"8k"},
        {"op":"setVariable","name":"lead","value":"360/8"}
    ]))
    .unwrap();
    let changed = circuit::apply(&document, &document.revision(), &ops).unwrap();
    check(&changed.document, 8e3, 45.0);
    assert_ne!(
        changed.document.simulation_revision(),
        document.simulation_revision()
    );

    let bytes = changed.document.to_bytes();
    let stored: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        stored["parts"]["Z"]["parameters"]["soc"],
        json!({"mode":"fixed","frequency_Hz":"fsw","phase_deg":"lead"})
    );
    let reopened = Document::from_bytes(&bytes).unwrap();
    assert_eq!(reopened, changed.document);
    assert_eq!(reopened.to_bytes(), bytes);
    check(&reopened, 8e3, 45.0);
}

#[test]
fn sampler_clock_expressions_report_one_value_everywhere() {
    let mut source = sampled_ramp(json!("fsw"), json!("lead"));
    source["parts"]["PI"] = json!({"type":"pi","parameters":
        {"kp":1,"ki":1,"initialIntegral":0,"min":"-inf","max":"inf"}});
    source["nets"]["z"] = json!(["Z.out", "PI.in"]);
    let document = read(&source).unwrap();
    let inspected = json!(document.inspect());
    let soc = json!({"mode":"fixed","frequency_Hz":10_000.0,"phase_deg":90.0});
    assert_eq!(inspected["resolvedParameters"]["Z"], json!({"soc":soc}));
    assert_eq!(
        inspected["variables"]["fsw"]["uses"],
        json!([
            "/parts/X1/parameters/rate",
            "/parts/X2/parameters/rate",
            "/parts/Z/parameters/soc/frequency_Hz"
        ])
    );
    // The PI shows the clock it inherits, and the sheet the evaluated caption.
    let layout = json!(litzsim_core::layout::layout(&document).unwrap());
    assert_eq!(layout["inheritedClocks"]["PI"]["clock"], soc);
    let mut numbers = source.clone();
    numbers["parts"]["Z"]["parameters"]["soc"] = soc.clone();
    let numbers = json!(litzsim_core::layout::layout(&read(&numbers).unwrap()).unwrap());
    let caption = |layout: &Value| {
        let symbols = layout["symbols"].as_array().unwrap();
        symbols.iter().find(|s| s["id"] == "Z").unwrap().clone()
    };
    assert_eq!(caption(&layout), caption(&numbers));

    // The variable can be defined later in the batch, and renamed.
    // Editing one sweep target must preserve the other source, including its expression.
    let frequency = json!({"op":"setParameter","id":"Z","key":"soc.frequency_Hz","value":"fsw/2"});
    let changed = edit(&document, json!([frequency])).unwrap().document;
    assert_eq!(
        json!(changed)["parts"]["Z"]["parameters"]["soc"],
        json!({"mode":"fixed","frequency_Hz":"fsw/2","phase_deg":"lead"})
    );
    let phase = json!({"op":"setParameter","id":"Z","key":"soc.phase_deg","value":"4*lead"});
    let error = edit(&document, json!([phase, frequency])).unwrap_err();
    assert_eq!(error.operation, Some(1));
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/Z/parameters/soc/phase_deg")
    );

    let set = |frequency: &str, phase: &str| {
        json!({"op":"setParameter","id":"Z","key":"soc",
            "value":{"mode":"fixed","frequency_Hz":frequency,"phase_deg":phase}})
    };
    let edited = edit(
        &document,
        json!([set("slow", "lead/3"), {"op":"setVariable","name":"slow","value":"fsw/2"},
            {"op":"renameVariable","name":"lead","newName":"angle"}]),
    )
    .unwrap()
    .document;
    let stored = json!(edited);
    assert_eq!(
        stored["parts"]["Z"]["parameters"]["soc"],
        json!({"mode":"fixed","frequency_Hz":"slow","phase_deg":"angle/3"})
    );
    assert_ticks(&edited, "Z_out", 5e3, 30.0);
    let error = edit(&document, json!([{"op":"removeVariable","name":"lead"}])).unwrap_err();
    assert!(
        error
            .uses
            .contains(&"/parts/Z/parameters/soc/phase_deg".into()),
        "{error:?}"
    );
    // A refused value names its field and the operation that brought it.
    let error = edit(
        &document,
        json!([{"op":"setVariable","name":"other","value":1}, set("fsw", "4*lead")]),
    )
    .unwrap_err();
    assert_eq!(error.reason, Some("domain"), "{error:?}");
    assert_eq!(
        error.path.as_deref(),
        Some("/parts/Z/parameters/soc/phase_deg")
    );
    assert_eq!(error.operation, Some(2));
    let error = edit(
        &document,
        json!([{"op":"setVariable","name":"fsw","value":0}]),
    )
    .unwrap_err();
    assert_eq!(error.operation, Some(1), "{error:?}");
}

#[test]
fn sampler_clock_rejects_values_at_their_field() {
    let field = |name: &str| format!("/parts/Z/parameters/soc/{name}");
    for (value, reason) in [
        (json!("0*fsw"), "domain"),
        (json!("-fsw"), "domain"),
        (json!(0), "domain"),
        (json!("10V"), "domain"),
        (json!("missing"), "undefined"),
        (json!("fsw/0"), "nonFinite"),
        (json!("1/s"), "syntax"),
        (json!("fsw+"), "syntax"),
    ] {
        rejection(
            &sampled_ramp(value, json!(0)),
            reason,
            &field("frequency_Hz"),
        );
    }
    for (value, reason) in [
        (json!("4*lead"), "domain"),
        (json!("-lead"), "domain"),
        (json!(360), "domain"),
        (json!("missing"), "undefined"),
    ] {
        rejection(
            &sampled_ramp(json!("fsw"), value),
            reason,
            &field("phase_deg"),
        );
    }

    // Other clock numbers still take numbers only.
    let mut source = sampled_ramp(json!("fsw"), json!("lead"));
    source["parts"]["P"] = json!({"type":"pwm","parameters":{"frequency_Hz":"fsw","duty":0.5}});
    source["parts"]["Z"]["parameters"]["soc"] =
        json!({"mode":"pwm","pwm":"P","position":"lead/360"});
    assert!(read(&source).unwrap_err().message.contains("Invalid soc"));
    let mut source = sampled_ramp(json!("fsw"), json!("lead"));
    source["parts"]["R"]["parameters"]["sampleClock"] =
        json!({"mode":"fixed","frequency_Hz":"fsw","phase_deg":0});
    assert!(
        read(&source)
            .unwrap_err()
            .message
            .contains("Invalid sampleClock")
    );
}

#[test]
fn simulation_intervals_keep_sources_and_validate_the_final_grid() {
    let mut raw = blank();
    raw["simulation"]["timeStep_s"] = json!("160n");
    let constant = read(&raw).unwrap();
    assert_eq!(
        json!(constant.inspect())["resolvedSimulation"]["timeStep_s"],
        1.6e-7
    );
    let doc = edit(
        &constant,
        json!([
            {"op":"setSimulation","key":"timeStep_s","value":" 1/(100*fsw) "},
            {"op":"setSimulation","key":"outputStep_s","value":"1/(20*fsw)"},
            {"op":"setVariable","name":"fsw","value":"62.5kHz"}
        ]),
    )
    .unwrap()
    .document;
    let reopened = Document::from_bytes(&doc.to_bytes()).unwrap();
    assert_eq!(json!(reopened)["simulation"]["timeStep_s"], " 1/(100*fsw) ");
    assert_eq!(json!(reopened)["simulation"]["outputStep_s"], "1/(20*fsw)");
    assert_eq!(
        json!(reopened.inspect())["resolvedSimulation"]["outputStep_s"],
        8e-7
    );
    let removed = edit(&reopened, json!([{"op":"removeVariable","name":"fsw"}])).unwrap_err();
    for key in ["timeStep_s", "outputStep_s"] {
        assert!(removed.uses.contains(&format!("/simulation/{key}")));
    }
    let renamed = edit(
        &reopened,
        json!([{"op":"renameVariable","name":"fsw","newName":"freq"}]),
    )
    .unwrap()
    .document;
    assert_eq!(json!(renamed)["simulation"]["timeStep_s"], " 1/(100*freq) ");
    assert_eq!(json!(renamed)["simulation"]["outputStep_s"], "1/(20*freq)");
    for expr in [
        "unknown",
        "0*fsw",
        "-1/fsw",
        "1e308*10",
        "s+1",
        "160ns",
        "1kHz",
        "1/(2*1kHz)",
    ] {
        let mut invalid = json!(doc);
        invalid["simulation"]["timeStep_s"] = json!(expr);
        assert_eq!(
            read(&invalid).unwrap_err().path.as_deref(),
            Some("/simulation/timeStep_s"),
            "{expr}"
        );
    }
    let mut invalid = json!(doc);
    invalid["simulation"]["outputStep_s"] = json!("1/(21*fsw)");
    rejection(&invalid, "invalidOutputStep", "/simulation/outputStep_s");
}

#[test]
fn sweep_resolves_intervals_per_case_and_checks_before_start() {
    let mut raw: Value = serde_json::from_slice(RC).unwrap();
    raw["variables"] = json!({"fsw":62500,"period":"1/fsw"});
    raw["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("fsw");
    raw["simulation"]["timeStep_s"] = json!("period/100");
    raw["simulation"]["outputStep_s"] = json!("period/20");
    let doc = read(&raw).unwrap();
    let mut list = json!({"version":1,"targets":{"f":{"op":"setVariable","name":"fsw"}},
    "cases":[{"caseId":"low","values":{"f":55000}},{"caseId":"high","values":{"f":80000}}],
    "measures":[{"id":"v","channel":"C1_v","stat":"average","from_s":0,"to_s":0.001}]});
    let batch = |v: &Value| serde_json::from_value::<circuit::batch::Batch>(v.clone()).unwrap();
    let sweep = batch(&list);
    sweep.validate(&doc, &doc.revision()).unwrap();
    for (case, f) in sweep.cases.iter().zip([55000., 80000.]) {
        let (candidate, _) = sweep.candidate(&doc, case).unwrap();
        let sim = &json!(candidate.inspect())["resolvedSimulation"];
        assert_eq!(sim["timeStep_s"], (1. / f) / 100.);
        assert_eq!(sim["outputStep_s"], (1. / f) / 20.);
    }
    list["commonUntil_s"] = json!(0.000016);
    let error = batch(&list).validate(&doc, &doc.revision()).err().unwrap();
    assert!(error.message.contains("commonUntil_s"), "{error:?}");
    // plugin/rules.js가 이 문장을 찾는다.
    assert_eq!(
        error.message,
        "fsw drives a simulation interval; commonUntil_s cannot be used"
    );
    list.as_object_mut().unwrap().remove("commonUntil_s");
    list["cases"][1]["values"]["f"] = json!(-1.);
    let error = batch(&list).validate(&doc, &doc.revision()).err().unwrap();
    assert!(error.message.contains("high"));
    assert_eq!(error.path.as_deref(), Some("/simulation/timeStep_s"));
    list["cases"][1]["values"]["f"] = json!(0.);
    let error = batch(&list).validate(&doc, &doc.revision()).err().unwrap();
    assert!(error.message.contains("high"));
    assert_eq!(error.path.as_deref(), Some("/variables/period"));
}

#[test]
fn interval_type_errors_have_paths_on_read_and_edit() {
    let doc = Document::new();
    for key in ["timeStep_s", "outputStep_s"] {
        for value in [json!(true), json!([]), Value::Null] {
            let mut raw = json!(doc);
            raw["simulation"][key] = value.clone();
            let edited = edit(
                &doc,
                json!([{"op":"setSimulation","key":key,"value":value}]),
            );
            if key == "outputStep_s" && value.is_null() {
                assert_eq!(read(&raw).unwrap().to_bytes(), doc.to_bytes());
                assert_eq!(edited.unwrap().document.to_bytes(), doc.to_bytes());
                continue;
            }
            for error in [read(&raw).unwrap_err(), edited.unwrap_err()] {
                assert_eq!(error.path, Some(format!("/simulation/{key}")));
                assert!(error.message.contains("number of seconds"), "{error:?}");
            }
        }
    }
}

#[test]
fn every_operation_handles_interval_formulas_at_root_and_in_definitions() {
    use std::collections::BTreeSet;
    let mut raw: Value = serde_json::from_slice(RC).unwrap();
    raw["variables"] = json!({"fsw":1000});
    raw["simulation"]["timeStep_s"] = json!("1/(100*fsw)");
    raw["simulation"]["outputStep_s"] = json!("1/(20*fsw)");
    // Using the shadowing local fsw for either top-level expression would divide by zero.
    raw["subcircuits"] = json!({"Stage":{"parts":raw["parts"],"nets":raw["nets"],"layout":raw["layout"],"variables":{"fsw":0}}});
    let doc = read(&raw).unwrap();
    let mut numeric = raw.clone();
    numeric["simulation"]["timeStep_s"] = json!(1e-5);
    numeric["simulation"]["outputStep_s"] = json!(5e-5);
    let reference = read(&numeric).unwrap();
    let fragment = circuit::copy(&doc, &["R1".into()]).unwrap();
    let ops = json!([
        {"op":"add","type":"resistor","grid":[12,2]},
        {"op":"paste","fragment":fragment,"grid":[10,10]},
        {"op":"setClockInput","id":"R1","input":"sync","pwm":null},
        {"op":"assignClockInput","input":"sync","blocks":{"/parts/R1":"PWM"}},
        {"op":"renameClockInput","name":"sync","newName":"adc"},
        {"op":"createSubcircuit","ids":["R1","C1"],"name":"Filter"},
        {"op":"detachSubcircuit","id":"R1","name":"Copy"},
        {"op":"expandSubcircuit","id":"R1"},
        {"op":"removeSubcircuit","name":"Stage"},
        {"op":"importSubcircuit","bundle":{"Other":raw["subcircuits"]["Stage"]},"source":{"file":"source.litzsim","definition":"Other"}},
        {"op":"move","id":"R1","grid":[10,10]},
        {"op":"rotate","id":"R1"},
        {"op":"rotateGroup","ids":["R1","C1"]},
        {"op":"mirror","id":"R1","axis":"horizontal"},
        {"op":"mirrorGroup","ids":["R1","C1"],"axis":"horizontal"},
        {"op":"setParameter","id":"R1","key":"resistance_ohm","value":50},
        {"op":"renameLabelGroup","id":"R1","text":"group"},
        {"op":"setVariable","name":"fsw","value":500},
        {"op":"renameVariable","name":"fsw","newName":"frequency"},
        {"op":"removeVariable","name":"fsw"},
        {"op":"setRecording","id":"R1","quantity":"current","enabled":true},
        {"op":"setState","id":"R1","state":"disabled"},
        {"op":"setShowName","id":"R1","show":false},
        {"op":"setShowValue","id":"R1","show":false},
        {"op":"setSimulation","key":"outputStep_s","value":null},
        {"op":"setNetRoute","netId":"output","junctionGrid":[5,3]},
        {"op":"clearNetRoute","netId":"output"},
        {"op":"moveJunction","netId":"output","atGrid":[5,3],"toGrid":[6,3]},
        {"op":"dragSegment","netId":"input","segment":{"from":[0,32],"to":[96,32],"terminals":["V1.p","R1.p"]},"deltaGrid":1},
        {"op":"connect","a":"V1.p","b":"R1.p"},
        {"op":"disconnect","pin":"R1.p"},
        {"op":"delete","id":"R1"},
        {"op":"rename","id":"R1","newId":"R2"},
        {"op":"removeBranch","terminals":["V1.p","R1.p"],"from":[0,32],"to":[96,32]},
        {"op":"insertInBranch","type":"ammeter","terminals":["V1.p","R1.p"],"from":[0,32],"to":[96,32]}
    ]);
    let schema = circuit::operation_schema();
    let variants = schema["$defs"]["Operation"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["properties"]["op"]["const"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    let mut covered = BTreeSet::new();
    for item in ops.as_array().unwrap() {
        let name = item["op"].as_str().unwrap();
        covered.insert(name);
        let op: circuit::Operation = serde_json::from_value(item.clone()).unwrap();
        for scope in [None, Some("Stage")] {
            let apply = |d: &Document| {
                circuit::apply_in(d, &d.revision(), std::slice::from_ref(&op), scope)
            };
            let result = apply(&doc);
            if scope.is_none() && name == "removeVariable" {
                assert_eq!(result.unwrap_err().reason, Some("inUse"));
                continue;
            }
            // Some operations are deliberately illegal in one scope or on this part.
            let status = |r: &Result<circuit::EditResult, Error>| {
                r.as_ref().err().map(|e| (e.code, e.reason))
            };
            assert_eq!(
                status(&result),
                status(&apply(&reference)),
                "{scope:?} {name}"
            );
            if name == "paste" || (scope.is_none() && name == "createSubcircuit") {
                result.as_ref().unwrap();
            }
            if scope.is_some()
                && matches!(name, "renameVariable" | "removeVariable" | "setVariable")
            {
                let edited = result.unwrap().document;
                assert_eq!(json!(edited)["simulation"], json!(doc)["simulation"]);
                assert_eq!(
                    json!(edited.inspect())["resolvedSimulation"],
                    json!(reference)["simulation"]
                );
            }
        }
    }
    assert_eq!(covered, variants);
    let error = edit(
        &doc,
        json!([
            {"op":"add","type":"voltageProbe","grid":[12,2]},
            {"op":"setRecording","id":"VP1","quantity":"current","enabled":true}
        ]),
    )
    .unwrap_err();
    assert!(
        error
            .message
            .contains("part does not support waveform recording"),
        "{error:?}"
    );
}

#[test]
fn replace_routed_definition_keeps_constant_interval_formulas() {
    let mut source: Value =
        serde_json::from_slice(include_bytes!("../../../examples/pfc-stage.litzsim")).unwrap();
    source["simulation"]["timeStep_s"] = json!("500n");
    source["simulation"]["outputStep_s"] = json!("1u");
    let origin = json!({"file":"controls.litzsim","definition":"PfcControl"});
    let mut replacement = source["subcircuits"]["PfcControl"].clone();
    assert!(!replacement["routes"].as_object().unwrap().is_empty());
    replacement["variables"]["extra"] = json!(1);
    source["subcircuits"]["PfcControl"]["source"] = origin.clone();
    let doc = read(&source).unwrap();
    let updated=edit(&doc,json!([{"op":"importSubcircuit","bundle":{"PfcControl":replacement},"source":origin,"replace":true}])).unwrap().document;
    assert_eq!(json!(updated)["simulation"], json!(doc)["simulation"]);
    assert_eq!(
        json!(updated)["subcircuits"]["PfcControl"]["variables"]["extra"].as_f64(),
        Some(1.)
    );
}

#[test]
fn paste_keeps_formulas_and_reports_evaluated_changes_and_legacy_errors() {
    let mut data: Value = serde_json::from_slice(RC).unwrap();
    data["variables"] = json!({"base":"1m","scale":2,"Rload":"base * scale","unused":99});
    data["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("Rload");
    let source = read(&data).unwrap();
    let fragment = json!(circuit::copy(&source, &["R1".into()]).unwrap());
    assert!(fragment["variables"].get("unused").is_none());
    let mut target = blank();
    target["variables"] = json!({"base":0.001,"scale":3});
    let paste = |target: &Value, f: &Value| {
        edit(&read(target).unwrap(), json!([{"op":"paste","fragment":f}]))
    };
    let done = paste(&target, &fragment).unwrap();
    assert_eq!(
        json!(&done.document)["variables"],
        json!({"base":0.001,"scale":3,"Rload":"base * scale"})
    );
    let n = json!(&done.receipt.notices);
    assert_eq!(n.as_array().unwrap().len(), 2);
    assert_eq!(n[0]["targetId"], "Rload");
    assert_eq!(n[0]["created"], true);
    assert_eq!(n[0]["value"]["value"], 0.003);
    assert_eq!(n[0]["copiedValue"]["value"], 0.002);
    assert_eq!(n[1]["targetId"], "scale");
    assert_eq!(n[1]["created"], false);
    target["variables"] = json!({"Rload":"1/(s+1)"});
    assert!(paste(&target, &fragment).is_err());
    let mut old = fragment.clone();
    old["version"] = json!(5);
    old.as_object_mut().unwrap().remove("variables");
    assert_eq!(paste(&blank(), &old).unwrap_err().reason, Some("undefined"));
    assert!(paste(&data, &old).unwrap().receipt.notices.is_empty());
}

#[test]
fn paste_compares_normalized_transfer_coefficients() {
    let mut data = blank();
    data["variables"] = json!({"Filter":"1/(s+1)"});
    data["parts"]["TF1"] = json!({"type":"transferFunction","parameters":{"expression":"Filter"}});
    data["layout"]["TF1"] = json!({"x":0,"y":0});
    let fragment = circuit::copy(&read(&data).unwrap(), &["TF1".into()]).unwrap();
    let mut target = blank();
    let mut notices = |expression: &str| {
        target["variables"] = json!({"Filter":expression});
        edit(
            &read(&target).unwrap(),
            json!([{"op":"paste","fragment":fragment}]),
        )
        .unwrap()
        .receipt
        .notices
    };
    assert!(notices("2/(2*s+2)").is_empty());
    assert_eq!(notices("2/(s+1)").len(), 1);
}
