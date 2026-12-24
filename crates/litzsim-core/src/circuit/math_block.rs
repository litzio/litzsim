use super::expression::{Expression, Problem, ScalarProgram, ScalarSlot, Term};
use super::variables::parameter_path;
use super::{Error, PartKind};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

pub(super) const INPUT_COUNT: &str = "inputCount";
pub(super) const EXPRESSION: &str = "expression";

/// The allowed `inputCount` of the blocks that number their inputs with it.
pub(super) fn input_range(kind: PartKind) -> Option<RangeInclusive<usize>> {
    match kind {
        PartKind::MathFunction => Some(1..=10),
        PartKind::And | PartKind::Or | PartKind::Xor => Some(2..=8),
        _ => None,
    }
}

pub(super) fn input_count(kind: PartKind, id: &str, value: Option<&Value>) -> Result<usize, Error> {
    let range = input_range(kind).expect("a block with inputCount");
    let count = value
        .and_then(Value::as_f64)
        .filter(|count| count.fract() == 0.0 && *count >= 0.0)
        .map(|count| count as usize)
        .filter(|count| range.contains(count));
    count.ok_or_else(|| {
        Error::invalid(
            id,
            format!(
                "inputCount must be an integer from {} to {}",
                range.start(),
                range.end()
            ),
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

/// A logic block has no parameter other than its number of inputs.
pub(super) fn validate_logic(
    kind: PartKind,
    id: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<(), Error> {
    if let Some(key) = parameters.keys().find(|key| key.as_str() != INPUT_COUNT) {
        return Err(Error::invalid(id, format!("unknown parameter: {key}")));
    }
    input_count(kind, id, parameters.get(INPUT_COUNT)).map(drop)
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
    let count = input_count(PartKind::MathFunction, id, parameters.get(INPUT_COUNT))?;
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
                        let mut problem = Problem::undefined("name", name);
                        if name == "T" {
                            problem.message += ". Use lowercase t for simulation time.";
                        }
                        problem
                    }),
            }
        })
        .map_err(failure)
}
