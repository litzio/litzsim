use super::expression::{self, Expression, Problem};
use super::math_block;
use super::part_catalog::parameter_unit;
use super::subcircuit::{in_definition, instance_variables};
use super::{
    Circuit, Document, Error, Part, SUBCIRCUIT_KIND, TRANSFER_FUNCTION_KIND, TransferFunction,
    part_definition,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const EXPRESSION: &str = "expression";
pub(super) const COEFFICIENT_KEYS: [&str; 2] = ["numerator", "denominator"];

/// Keep numeric sources stable through a JavaScript JSON round trip.
pub(super) fn normalize_variable_source(value: &mut Value) {
    if let Some(number) = value.as_f64() {
        const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
        *value = if number.fract() == 0.0 && number.abs() <= MAX_SAFE_INTEGER {
            (number as i64).into()
        } else {
            number.into()
        };
    }
}

pub(super) fn parameter_path(id: &str, key: &str) -> String {
    format!(
        "/parts/{}/parameters/{}",
        pointer_token(id),
        pointer_token(key)
    )
}

pub(super) fn pointer_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

pub(super) fn variable_path(name: &str) -> String {
    format!("/variables/{}", pointer_token(name))
}

fn variable_error(name: &str, problem: Problem) -> Error {
    Error::new("invalidCircuit", problem.message).at(problem.reason, variable_path(name))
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

pub(super) fn variable_values(
    source: &BTreeMap<String, Value>,
) -> Result<BTreeMap<&str, f64>, Error> {
    let definitions = source
        .iter()
        .map(|(name, value)| {
            if !expression::identifier(name) || expression::reserved(name) {
                return Err(variable_error(
                    name,
                    Problem::syntax("Invalid or reserved variable name"),
                ));
            }
            let source = Scalar::read(value).map_err(|problem| variable_error(name, problem))?;
            Ok((name.as_str(), source))
        })
        .collect::<Result<BTreeMap<_, _>, Error>>()?;

    // Unit conflicts depend on all definitions, including those the DFS has not evaluated yet.
    for (&name, scalar) in &definitions {
        if let Scalar::Expression(expression) = scalar {
            expression
                .validate_units(|unit| definitions.contains_key(unit))
                .map_err(|problem| variable_error(name, problem))?;
        }
    }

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

/// True only for fields that can carry an expression.
fn has_formulas(kind: &str, parameters: &BTreeMap<String, Value>) -> bool {
    if kind == math_block::KIND {
        true
    } else if kind == SUBCIRCUIT_KIND {
        // The numeric block lists every definition variable's value.
        true
    } else if kind == TRANSFER_FUNCTION_KIND {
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

    /// Routing reads scalar captions from the current draft. Incomplete
    /// formulas keep their last accepted values until the batch is validated.
    pub(super) fn routing_values<'a>(
        &'a self,
        previous: Option<&'a VariableValues>,
    ) -> BTreeMap<&'a str, f64> {
        variable_values(&self.variables).unwrap_or_else(|_| {
            previous
                .into_iter()
                .flatten()
                .map(|(name, &value)| (name.as_str(), value))
                .collect()
        })
    }

    pub(super) fn resolve_routing_part(
        part: &mut Part,
        previous: Option<&Part>,
        values: &BTreeMap<&str, f64>,
    ) {
        let definition = part_definition(&part.kind).expect("known part");
        if part.kind == TRANSFER_FUNCTION_KIND {
            // Transfer coefficients have no effect on symbol geometry.
            part.parameters = definition
                .arrays
                .iter()
                .filter(|(_, values)| !values.is_empty())
                .map(|&(key, values)| (key.to_owned(), json!(values)))
                .collect();
        } else {
            for &(key, default) in definition.defaults {
                if let Some(value @ Value::String(_)) = part.parameters.get_mut(key) {
                    let resolved = evaluate(value, values).unwrap_or_else(|_| {
                        previous
                            .and_then(|part| part.parameters.get(key))
                            .and_then(Value::as_f64)
                            .unwrap_or(default)
                    });
                    *value = resolved.into();
                }
            }
        }
    }

    pub(super) fn resolve(&self) -> Result<Option<(Self, VariableValues)>, Error> {
        if self.variables.is_empty() && !self.contains_formulas() {
            return Ok(None);
        }
        let values = variable_values(&self.variables)?;
        let mut numeric = self.clone();
        numeric.variables.clear();
        for (id, part) in &mut numeric.parts {
            if part.kind == math_block::KIND {
                let program = math_block::compile(id, &part.parameters, &values)?;
                numeric
                    .math_programs
                    .insert(id.clone(), std::sync::Arc::new(program));
            } else if part.kind == TRANSFER_FUNCTION_KIND {
                resolve_transfer(id, &mut part.parameters, &values)?;
            } else if part.kind == SUBCIRCUIT_KIND {
                // A block's parameters use the variables where the block is placed.
                for (key, parameter) in &mut part.parameters {
                    if parameter.is_string() {
                        *parameter = evaluate(parameter, &values)
                            .map_err(|problem| {
                                parameter_error(id, parameter_path(id, key), problem)
                            })?
                            .into();
                    }
                }
                // Like the defaults of other parts, the numeric block holds
                // every definition variable, computed with the block's values.
                // An unknown definition is reported by validation.
                if let Some((name, definition)) = part
                    .definition
                    .as_deref()
                    .and_then(|name| Some((name, self.definitions().get(name)?)))
                {
                    let sources = instance_variables(definition, &part.parameters);
                    let filled = variable_values(&sources).map_err(|error| {
                        let mut error = in_definition(error, name);
                        error.target_id = Some(id.clone());
                        error
                    })?;
                    part.parameters = filled
                        .into_iter()
                        .map(|(key, value)| (key.to_owned(), value.into()))
                        .collect();
                }
            } else if let Some(definition) = part_definition(&part.kind) {
                for &(key, _) in definition.defaults {
                    if let Some(parameter @ Value::String(_)) = part.parameters.get_mut(key) {
                        let source = parameter.as_str().expect("string parameter");
                        let failure =
                            |problem| parameter_error(id, parameter_path(id, key), problem);
                        let expression = Expression::parse(source, false).map_err(failure)?;
                        let value = expression.scalar(&values).map_err(failure)?;
                        if let Some(expected) = parameter_unit(&part.kind, key).filter(|unit| {
                            expression::is_literal_unit(unit) || matches!(*unit, "s" | "deg")
                        }) && let Some(unit) = expression.literal_unit(source)
                            && !unit.eq_ignore_ascii_case(expected)
                        {
                            return Err(Error::parameter_domain(
                                id,
                                key,
                                format!("{key} expects {expected}, but '{source}' uses {unit}"),
                            ));
                        }
                        *parameter = value.into();
                    }
                }
            }
        }
        Ok(Some((
            numeric,
            values
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        )))
    }
}

pub(super) fn evaluate(value: &Value, values: &BTreeMap<&str, f64>) -> Result<f64, Problem> {
    Scalar::read(value)?.evaluate(values)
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
            for key in COEFFICIENT_KEYS {
                let coefficient_path = parameter_path(id, key);
                if error.path.as_ref() == Some(&coefficient_path) {
                    error.path = Some(path.clone());
                }
                for related in &mut error.related_paths {
                    if *related == coefficient_path
                        || related
                            .strip_prefix(&coefficient_path)
                            .is_some_and(|suffix| suffix.starts_with('/'))
                    {
                        related.clone_from(&path);
                    }
                }
            }
            error
        })?;
    } else {
        for key in COEFFICIENT_KEYS {
            if let Some(items) = parameters.get_mut(key).and_then(Value::as_array_mut) {
                for (index, value) in items.iter_mut().enumerate() {
                    if !value.is_number() {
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

pub(super) type VariableValues = BTreeMap<String, f64>;

/// Direct expression dependencies, keyed by the pointer to the source expression.
#[derive(Default)]
pub(super) struct References(BTreeMap<String, BTreeSet<String>>);

impl References {
    fn insert(&mut self, path: String, source: &Value, allow_s: bool) {
        if let Some(text) = source.as_str()
            && let Ok(expression) = Expression::parse(text, allow_s)
        {
            self.insert_names(path, expression.names());
        }
    }

    fn insert_names<'a>(&mut self, path: String, names: impl Iterator<Item = &'a str>) {
        let names: BTreeSet<_> = names.map(str::to_owned).collect();
        if !names.is_empty() {
            self.0.insert(path, names);
        }
    }

    pub fn uses<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> {
        self.0
            .iter()
            .filter_map(move |(path, names)| names.contains(name).then_some(path.as_str()))
    }

    pub fn part_depends_on(&self, id: &str, changed: &[String]) -> bool {
        if changed.is_empty() {
            return false;
        }
        let prefix = format!("/parts/{}/parameters/", pointer_token(id));
        let paths = self
            .0
            .range(prefix.clone()..)
            .take_while(|(path, _)| path.starts_with(&prefix))
            .map(|(path, _)| path.clone());
        let names = self.dependencies(paths);
        changed.iter().any(|name| names.contains(name))
    }

    /// Follow the definitions needed to evaluate any of the source paths.
    pub fn dependencies(&self, paths: impl IntoIterator<Item = String>) -> BTreeSet<String> {
        let mut pending: Vec<_> = paths.into_iter().collect();
        let mut names = BTreeSet::new();
        while let Some(path) = pending.pop() {
            if let Some(direct) = self.0.get(&path) {
                for name in direct {
                    if names.insert(name.clone()) {
                        pending.push(variable_path(name));
                    }
                }
            }
        }
        names
    }
}

impl Circuit {
    pub(super) fn references(&self) -> References {
        let mut references = References::default();
        for (name, value) in &self.variables {
            references.insert(variable_path(name), value, false);
        }
        for (id, part) in &self.parts {
            if part.kind == math_block::KIND {
                if let Some(text) = part.parameters.get(EXPRESSION).and_then(Value::as_str)
                    && let Ok(expression) = Expression::parse(text, false)
                {
                    references.insert_names(
                        parameter_path(id, EXPRESSION),
                        expression
                            .names()
                            .filter(|name| !math_block::local_name(name)),
                    );
                }
            } else if part.kind == TRANSFER_FUNCTION_KIND {
                if let Some(expression) = part.parameters.get(EXPRESSION) {
                    references.insert(parameter_path(id, EXPRESSION), expression, true);
                }
                for key in COEFFICIENT_KEYS {
                    if let Some(items) = part.parameters.get(key).and_then(Value::as_array) {
                        for (index, value) in items.iter().enumerate() {
                            references.insert(
                                format!("{}/{index}", parameter_path(id, key)),
                                value,
                                false,
                            );
                        }
                    }
                }
            } else if part.kind == SUBCIRCUIT_KIND {
                for (key, value) in &part.parameters {
                    references.insert(parameter_path(id, key), value, false);
                }
            } else if let Some(definition) = part_definition(&part.kind) {
                for &(key, _) in definition.defaults {
                    if let Some(value) = part.parameters.get(key) {
                        references.insert(parameter_path(id, key), value, false);
                    }
                }
            }
        }
        references
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluatedParameters<'a> {
    pub variables: BTreeMap<&'a str, Variable<'a>>,
    pub resolved_parameters: BTreeMap<&'a str, BTreeMap<&'a str, &'a Value>>,
    pub transfer_functions: BTreeMap<&'a str, TransferDisplay<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Variable<'a> {
    pub source: &'a Value,
    pub value: f64,
    pub uses: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct TransferDisplay<'a> {
    pub source: BTreeMap<&'static str, &'a Value>,
    pub syntax: BTreeMap<&'static str, Value>,
    pub numerator: &'a Value,
    pub denominator: &'a Value,
}

impl Document {
    pub fn evaluated_parameters(&self) -> EvaluatedParameters<'_> {
        let references = self.0.references();
        let variables = self
            .1
            .as_ref()
            .into_iter()
            .flat_map(|projection| &projection.variables)
            .map(|(name, &value)| {
                (
                    name.as_str(),
                    Variable {
                        source: &self.0.variables[name],
                        value,
                        uses: references.uses(name).map(str::to_owned).collect(),
                    },
                )
            })
            .collect();

        let mut resolved_parameters = BTreeMap::new();
        let mut transfer_functions = BTreeMap::new();
        for (id, part) in &self.numeric().0.parts {
            let numbers = part
                .parameters
                .iter()
                .filter(|(_, value)| {
                    value.is_number()
                        || value
                            .as_array()
                            .is_some_and(|items| items.iter().all(Value::is_number))
                })
                .map(|(key, value)| (key.as_str(), value))
                .collect::<BTreeMap<_, _>>();
            resolved_parameters.insert(id.as_str(), numbers);

            if part.kind == TRANSFER_FUNCTION_KIND {
                let original = &self.0.parts[id].parameters;
                let source: BTreeMap<_, _> = [EXPRESSION, "numerator", "denominator"]
                    .into_iter()
                    .filter_map(|key| original.get(key).map(|raw| (key, raw)))
                    .collect();
                let syntax = source
                    .iter()
                    .map(|(&key, value)| {
                        let nodes = |value: &Value| {
                            if let Some(text) = value.as_str() {
                                Expression::parse(text, key == EXPRESSION)
                                    .expect("validated expression")
                                    .display_nodes()
                            } else {
                                json!([{"kind": "number", "literal": value.to_string()}])
                            }
                        };
                        let syntax = value.as_array().map_or_else(
                            || nodes(value),
                            |items| Value::Array(items.iter().map(nodes).collect()),
                        );
                        (key, syntax)
                    })
                    .collect();
                transfer_functions.insert(
                    id.as_str(),
                    TransferDisplay {
                        source,
                        syntax,
                        numerator: &part.parameters["numerator"],
                        denominator: &part.parameters["denominator"],
                    },
                );
            }
        }
        EvaluatedParameters {
            variables,
            resolved_parameters,
            transfer_functions,
        }
    }
}
