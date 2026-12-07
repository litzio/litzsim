use super::expression::{self, Expression, Problem};
use super::{Circuit, Error, TRANSFER_FUNCTION_KIND, TransferFunction, part_definition};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const EXPRESSION: &str = "expression";
const COEFFICIENT_KEYS: [&str; 2] = ["numerator", "denominator"];

pub(super) fn parameter_path(id: &str, key: &str) -> String {
    format!(
        "/parts/{}/parameters/{}",
        pointer_token(id),
        pointer_token(key)
    )
}

fn pointer_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

fn variable_error(name: &str, problem: Problem) -> Error {
    Error::new("invalidCircuit", problem.message).at(
        problem.reason,
        format!("/variables/{}", pointer_token(name)),
    )
}

fn parameter_error(id: &str, path: String, problem: Problem) -> Error {
    Error::invalid(id, problem.message).at(problem.reason, path)
}

enum Scalar<'a> {
    Number(f64),
    Expression(Expression<'a>),
}

impl<'a> Scalar<'a> {
    fn read(value: &'a Value) -> Result<Self, Problem> {
        match value {
            Value::Number(number) => Ok(Self::Number(expression::finite(
                number.as_f64().expect("JSON number"),
            )?)),
            Value::String(text) => Ok(Self::Expression(Expression::parse(text, false)?)),
            _ => Err(Problem::syntax("Expected a number or an expression string")),
        }
    }

    fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        match self {
            Self::Number(_) => None,
            Self::Expression(expression) => Some(expression.names()),
        }
        .into_iter()
        .flatten()
    }

    fn evaluate(&self, values: &BTreeMap<&str, f64>) -> Result<f64, Problem> {
        match self {
            Self::Number(number) => Ok(*number),
            Self::Expression(expression) => expression.scalar(values),
        }
    }
}

fn variable_values(source: &BTreeMap<String, Value>) -> Result<BTreeMap<&str, f64>, Error> {
    let definitions = source
        .iter()
        .map(|(name, value)| {
            if !expression::identifier(name) || expression::RESERVED.contains(&name.as_str()) {
                return Err(variable_error(
                    name,
                    Problem::syntax("Invalid or reserved variable name"),
                ));
            }
            let source = Scalar::read(value).map_err(|problem| variable_error(name, problem))?;
            Ok((name.as_str(), source))
        })
        .collect::<Result<BTreeMap<_, _>, Error>>()?;

    let mut values = BTreeMap::new();
    let mut visiting = BTreeSet::new();
    // An explicit DFS stack keeps long dependency chains off the call stack.
    for &root in definitions.keys() {
        if values.contains_key(root) {
            continue;
        }
        let mut stack = vec![(root, definitions[root].names())];
        visiting.insert(root);
        while let Some((name, names)) = stack.last_mut() {
            let name = *name;
            if let Some(dependency) = names.next() {
                if values.contains_key(dependency) {
                    continue;
                }
                let Some(source) = definitions.get(dependency) else {
                    return Err(variable_error(
                        name,
                        Problem {
                            reason: "undefined",
                            message: format!("Undefined variable: {dependency}"),
                        },
                    ));
                };
                if !visiting.insert(dependency) {
                    let mut error = variable_error(
                        name,
                        Problem {
                            reason: "cycle",
                            message: format!("Circular reference to variable: {dependency}"),
                        },
                    );
                    error.chain = Some(
                        stack
                            .iter()
                            .map(|(name, _)| *name)
                            .skip_while(|name| *name != dependency)
                            .chain([dependency])
                            .map(str::to_owned)
                            .collect(),
                    );
                    return Err(error);
                }
                stack.push((dependency, source.names()));
            } else {
                let value = definitions[name]
                    .evaluate(&values)
                    .map_err(|problem| variable_error(name, problem))?;
                values.insert(name, value);
                visiting.remove(name);
                stack.pop();
            }
        }
    }
    Ok(values)
}

/// True only for fields that can carry a v14 expression.
fn has_formulas(kind: &str, parameters: &BTreeMap<String, Value>) -> bool {
    if kind == TRANSFER_FUNCTION_KIND {
        parameters.contains_key(EXPRESSION)
            || COEFFICIENT_KEYS.iter().any(|key| {
                parameters
                    .get(*key)
                    .and_then(Value::as_array)
                    .is_some_and(|items| items.iter().any(Value::is_string))
            })
    } else {
        part_definition(kind).is_some_and(|definition| {
            definition
                .defaults
                .iter()
                .any(|(key, _)| parameters.get(*key).is_some_and(Value::is_string))
        })
    }
}

impl Circuit {
    pub(super) fn contains_formulas(&self) -> bool {
        self.parts
            .values()
            .any(|part| has_formulas(&part.kind, &part.parameters))
    }

    pub(super) fn resolve(&self) -> Result<Option<Self>, Error> {
        if self.variables.is_empty() && !self.contains_formulas() {
            return Ok(None);
        }
        let values = variable_values(&self.variables)?;
        let mut numeric = self.clone();
        numeric.variables.clear();
        for (id, part) in &mut numeric.parts {
            if part.kind == TRANSFER_FUNCTION_KIND {
                resolve_transfer(id, &mut part.parameters, &values)?;
            } else if let Some(definition) = part_definition(&part.kind) {
                for &(key, _) in definition.defaults {
                    if let Some(value @ Value::String(_)) = part.parameters.get_mut(key) {
                        *value = evaluate(value, &values)
                            .map_err(|problem| {
                                parameter_error(id, parameter_path(id, key), problem)
                            })?
                            .into();
                    }
                }
            }
        }
        Ok(Some(numeric))
    }
}

fn evaluate(value: &Value, values: &BTreeMap<&str, f64>) -> Result<f64, Problem> {
    Scalar::read(value)?.evaluate(values)
}

pub(super) fn validate_transfer(
    id: &str,
    parameters: &BTreeMap<String, Value>,
    variables: &BTreeMap<String, Value>,
) -> Result<TransferFunction, Error> {
    if !has_formulas(TRANSFER_FUNCTION_KIND, parameters) {
        return TransferFunction::read(id, parameters);
    }
    let mut numeric = parameters.clone();
    resolve_transfer(id, &mut numeric, &variable_values(variables)?)?;
    TransferFunction::read(id, &numeric)
}

fn resolve_transfer(
    id: &str,
    parameters: &mut BTreeMap<String, Value>,
    values: &BTreeMap<&str, f64>,
) -> Result<(), Error> {
    if let Some(source) = parameters.remove(EXPRESSION) {
        let path = parameter_path(id, EXPRESSION);
        let failure = |problem| parameter_error(id, path.clone(), problem);
        if COEFFICIENT_KEYS
            .iter()
            .any(|key| parameters.contains_key(*key))
        {
            return Err(failure(Problem::domain(
                "Use either expression or numerator and denominator",
            )));
        }
        let text = source
            .as_str()
            .ok_or_else(|| failure(Problem::syntax("Expected an expression string")))?;
        let expression = Expression::parse(text, true).map_err(failure)?;
        let (numerator, denominator) = expression.transfer(values).map_err(failure)?;
        parameters.insert("numerator".into(), json!(numerator));
        parameters.insert("denominator".into(), json!(denominator));
        TransferFunction::read(id, parameters).map_err(|mut error| {
            if COEFFICIENT_KEYS
                .iter()
                .any(|key| error.path.as_deref() == Some(&parameter_path(id, key)))
            {
                error.path = Some(path);
            }
            error
        })?;
    } else {
        for key in COEFFICIENT_KEYS {
            if let Some(items) = parameters.get_mut(key).and_then(Value::as_array_mut) {
                for (index, value) in items.iter_mut().enumerate() {
                    if value.is_string() {
                        *value = evaluate(value, values)
                            .map_err(|problem| {
                                let path = format!("{}/{index}", parameter_path(id, key));
                                parameter_error(id, path, problem)
                            })?
                            .into();
                    }
                }
            }
        }
    }
    Ok(())
}
