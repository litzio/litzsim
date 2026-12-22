use super::Error;
use super::expression::{Expression, Problem, ScalarProgram, ScalarSlot, Term};
use super::variables::parameter_path;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) const INPUT_COUNT: &str = "inputCount";
pub(super) const EXPRESSION: &str = "expression";
const MAX_INPUTS: usize = 10;

pub(super) fn input_count(id: &str, value: Option<&Value>) -> Result<usize, Error> {
    let count = value
        .and_then(Value::as_f64)
        .filter(|&count| (1.0..=MAX_INPUTS as f64).contains(&count) && count.fract() == 0.0);
    count.map(|count| count as usize).ok_or_else(|| {
        Error::invalid(
            id,
            format!("inputCount must be an integer from 1 to {MAX_INPUTS}"),
        )
        .at("domain", parameter_path(id, INPUT_COUNT))
    })
}

pub(crate) fn input_offsets(count: usize) -> impl Iterator<Item = [i32; 2]> + Clone {
    let half = (count / 2) as i32;
    (0..count as i32).map(move |index| {
        let y = index - half;
        [-1, y + i32::from(count.is_multiple_of(2) && y >= 0)]
    })
}

/// x and x1… are local to a math block, even when a name is outside its input count.
pub(super) fn local_name(name: &str) -> bool {
    matches!(name, "t" | "x") || input_number(name).is_some()
}

fn input_number(name: &str) -> Option<usize> {
    let digits = name.strip_prefix('x')?;
    if !matches!(digits.as_bytes().first(), Some(b'1'..=b'9'))
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some(digits.parse().unwrap_or(usize::MAX))
}

pub(super) fn validate_parameters<'a>(
    id: &str,
    parameters: &'a BTreeMap<String, Value>,
) -> Result<(usize, &'a str), Error> {
    if let Some(key) = parameters
        .keys()
        .find(|key| key.as_str() != INPUT_COUNT && key.as_str() != EXPRESSION)
    {
        return Err(Error::invalid(id, format!("unknown parameter: {key}")));
    }
    let count = input_count(id, parameters.get(INPUT_COUNT))?;
    let source = parameters
        .get(EXPRESSION)
        .and_then(Value::as_str)
        .filter(|text| !text.contains(['\r', '\n']))
        .ok_or_else(|| {
            expression_error(id, Problem::syntax("Expected a single-line expression"))
        })?;
    Ok((count, source))
}

fn expression_error(id: &str, problem: Problem) -> Error {
    Error::invalid(id, problem.message)
        .at(problem.reason, parameter_path(id, EXPRESSION))
        .with_expression(problem.detail)
}

pub(crate) fn runtime_error(id: &str, time: f64, mut problem: Problem) -> Error {
    problem.message = format!("Math function {id} at {time} s: {}", problem.message);
    expression_error(id, problem)
}

pub(super) fn compile(
    id: &str,
    parameters: &BTreeMap<String, Value>,
    variables: &BTreeMap<&str, Term<'_>>,
) -> Result<ScalarProgram, Error> {
    let (count, source) = validate_parameters(id, parameters)?;
    let failure = |problem| expression_error(id, problem);
    let expression = Expression::parse(source, false).map_err(failure)?;
    expression
        .validate_units(|unit| variables.contains_key(unit))
        .map_err(failure)?;
    expression
        .bind(|name| {
            let variable = variables.get(name);
            if variable.is_some() && local_name(name) {
                return Err(Problem::syntax(format!(
                    "Ambiguous math function name: {name} is also a circuit variable"
                )));
            }
            if let Some(&value) = variable {
                return Ok(ScalarSlot::Constant(
                    value.referenced(name)?.number("Math function block")?,
                ));
            }
            match name {
                "t" => Ok(ScalarSlot::Time),
                "x" if count == 1 => Ok(ScalarSlot::Input(0)),
                _ => input_number(name)
                    .filter(|&number| number <= count)
                    .map(|number| ScalarSlot::Input(number - 1))
                    .ok_or_else(|| {
                        Problem::new(
                            "undefined",
                            if name == "T" {
                                "Undefined name: T. Use lowercase t for simulation time.".into()
                            } else {
                                format!("Undefined name: {name}")
                            },
                        )
                    }),
            }
        })
        .map_err(failure)
}
