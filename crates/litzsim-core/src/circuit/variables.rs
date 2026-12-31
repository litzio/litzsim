use super::expression::{self, Expression, Problem, Syntax, Term};
use super::library::{NumericSlot, slot_number, slot_value, unlimited};
use super::math_block;
use super::part_catalog::parameter_unit;
use super::subcircuit::{blame_block, in_definition, instance_variables};
use super::{Circuit, Document, Error, Part, PartKind, TransferFunction};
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

/// A number inside a structured parameter.
pub(super) fn field_path(id: &str, key: &str, field: &str) -> String {
    format!("{}/{}", parameter_path(id, key), pointer_token(field))
}

pub(super) fn pointer_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

pub(super) fn variable_path(name: &str) -> String {
    format!("/variables/{}", pointer_token(name))
}

fn variable_error(name: &str, problem: Problem) -> Error {
    Error::new("invalidCircuit", problem.message)
        .at(problem.reason, variable_path(name))
        .with_expression(problem.detail)
}

fn parameter_error(id: &str, path: String, problem: Problem) -> Error {
    Error::invalid(id, problem.message)
        .at(problem.reason, path)
        .with_expression(problem.detail)
}

enum Formula<'a> {
    Number(f64),
    Expression(Expression<'a>),
}

impl<'a> Formula<'a> {
    fn read(value: &'a Value, syntax: Syntax) -> Result<Self, Problem> {
        match value {
            Value::Number(number) => Ok(Self::Number(expression::finite(
                number.as_f64().expect("JSON number"),
            )?)),
            Value::String(text) => Ok(Self::Expression(Expression::parse_with(text, syntax)?)),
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

    fn at_name(&self, problem: Problem, name: &str) -> Problem {
        match self {
            Self::Number(_) => problem,
            Self::Expression(expression) => expression.at_name(problem, name),
        }
    }

    /// A number for `context`, pointing at the s-expression name it refuses.
    fn number<'v>(
        &self,
        values: &BTreeMap<&str, impl Copy + Into<Term<'v>>>,
        context: &str,
    ) -> Result<f64, Problem> {
        self.evaluate(values)?
            .number(context)
            .map_err(|problem| match self {
                Self::Number(_) => problem,
                Self::Expression(expression) => expression.at_s_expression(problem),
            })
    }

    fn evaluate<'v>(
        &self,
        values: &BTreeMap<&str, impl Copy + Into<Term<'v>>>,
    ) -> Result<Term<'a>, Problem> {
        match self {
            Self::Number(number) => Ok(Term::Number(*number)),
            Self::Expression(expression) => expression.value(values),
        }
    }
}

fn validate_variable_name(name: &str) -> Result<(), Error> {
    if name == expression::INFINITY {
        return Err(variable_error(
            name,
            Problem::syntax("inf is a reserved name for an unlimited limit"),
        ));
    }
    if !expression::identifier(name) || expression::reserved(name) {
        return Err(variable_error(
            name,
            Problem::syntax("Invalid or reserved variable name"),
        ));
    }
    Ok(())
}

pub(super) fn variable_values(source: &BTreeMap<String, Value>) -> Result<VariableValues, Error> {
    project_variables(resolve_variables(source)?)
}

fn project_variables(values: BTreeMap<&str, Term<'_>>) -> Result<VariableValues, Error> {
    values
        .into_iter()
        .map(|(name, term)| {
            let value = match term {
                Term::Number(value) => VariableValue::Number { value },
                Term::Transfer { .. } => {
                    let (mut numerator, mut denominator) = term.coefficients();
                    let lead = denominator[0];
                    for coefficient in numerator.iter_mut().chain(&mut denominator) {
                        *coefficient = expression::finite(*coefficient / lead)
                            .map_err(|problem| variable_error(name, problem))?;
                    }
                    VariableValue::Transfer {
                        order: denominator.len() - 1,
                        numerator,
                        denominator,
                    }
                }
            };
            Ok((name.to_owned(), value))
        })
        .collect()
}

/// Points at `dependency` in the definition of `name`.
fn at_name(
    definitions: &BTreeMap<&str, Formula<'_>>,
    name: &str,
    problem: Problem,
    dependency: &str,
) -> Problem {
    match definitions.get(name) {
        Some(formula) => formula.at_name(problem, dependency),
        None => problem,
    }
}

pub(super) fn resolve_variables(
    source: &BTreeMap<String, Value>,
) -> Result<BTreeMap<&str, Term<'_>>, Error> {
    let definitions = source
        .iter()
        .map(|(name, value)| {
            validate_variable_name(name)?;
            let source = Formula::read(value, Syntax::Rational)
                .map_err(|problem| variable_error(name, problem))?;
            Ok((name.as_str(), source))
        })
        .collect::<Result<BTreeMap<_, _>, Error>>()?;

    // Unit conflicts depend on all definitions, including those the DFS has not evaluated yet.
    for (&name, formula) in &definitions {
        if let Formula::Expression(expression) = formula {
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
                    let problem = Problem::undefined("variable", dependency);
                    return Err(variable_error(
                        name,
                        at_name(&definitions, name, problem, dependency),
                    ));
                };
                if !visiting.insert(dependency) {
                    let problem = Problem::new(
                        "cycle",
                        format!("Circular reference to variable: {dependency}"),
                    );
                    let problem = at_name(&definitions, name, problem, dependency);
                    let mut error = variable_error(name, problem);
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
fn has_formulas(kind: &super::library::PartType, parameters: &BTreeMap<String, Value>) -> bool {
    if kind.known() == Some(PartKind::MathFunction) {
        true
    } else if kind.known() == Some(PartKind::Subcircuit) {
        // The numeric block lists every definition variable's value.
        true
    } else if kind.known() == Some(PartKind::TransferFunction) {
        parameters.contains_key(EXPRESSION)
            || COEFFICIENT_KEYS.iter().any(|key| {
                parameters
                    .get(*key)
                    .and_then(Value::as_array)
                    .is_some_and(|items| items.iter().any(Value::is_string))
            })
    } else {
        kind.definition().is_some_and(|definition| {
            definition
                .numeric_slots()
                .any(|slot| slot.get(parameters).is_some_and(Value::is_string))
        })
    }
}

impl Circuit {
    pub(super) fn interval_formulas(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("timeStep_s", Some(&self.simulation.time_step_s)),
            ("outputStep_s", self.simulation.output_step_s.as_ref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| match value {
            Some(super::Interval::Formula(text)) if self.scope.is_none() => {
                Some((key, text.as_str()))
            }
            _ => None,
        })
    }

    pub(super) fn contains_formulas(&self) -> bool {
        self.interval_formulas().next().is_some()
            || self
                .parts
                .values()
                .any(|part| has_formulas(&part.kind, &part.parameters))
    }

    /// Routing reads scalar captions from the current draft. Incomplete
    /// formulas keep their last accepted values until the batch is validated.
    pub(super) fn routing_values<'a>(
        &'a self,
        previous: Option<&'a VariableValues>,
    ) -> BTreeMap<&'a str, f64> {
        match resolve_variables(&self.variables) {
            Ok(values) => values
                .into_iter()
                .filter_map(|(name, term)| match term {
                    Term::Number(value) => Some((name, value)),
                    Term::Transfer { .. } => None,
                })
                .collect(),
            Err(_) => previous
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| Some((name.as_str(), value.number()?)))
                .collect(),
        }
    }

    pub(super) fn resolve_routing_part(
        part: &mut Part,
        previous: Option<&Part>,
        values: &BTreeMap<&str, f64>,
    ) {
        let definition = part.kind.definition().expect("known part");
        if part.kind.known() == Some(PartKind::TransferFunction) {
            // Transfer coefficients have no effect on symbol geometry.
            part.parameters = definition
                .arrays
                .iter()
                .filter(|(_, values)| !values.is_empty())
                .map(|&(key, values)| (key.to_owned(), json!(values)))
                .collect();
        } else {
            for slot in definition.numeric_slots() {
                if let Some(value @ Value::String(_)) = slot.get_mut(&mut part.parameters)
                    && unlimited(definition.kind, slot.name(), value).is_none()
                {
                    let resolved = evaluate(value, values).unwrap_or_else(|_| {
                        previous
                            .and_then(|part| slot.get(&part.parameters))
                            .and_then(slot_number)
                            .unwrap_or(slot.default)
                    });
                    *value = slot_value(resolved);
                }
            }
        }
    }

    pub(super) fn resolve(&self) -> Result<Option<(Self, VariableValues)>, Error> {
        if self.variables.is_empty() && !self.contains_formulas() {
            return Ok(None);
        }
        let values = resolve_variables(&self.variables)?;
        let numeric = self.resolve_parts(&values)?;
        Ok(Some((numeric, project_variables(values)?)))
    }

    fn resolve_parts(&self, values: &BTreeMap<&str, Term<'_>>) -> Result<Self, Error> {
        let mut numeric = self.clone();
        numeric.variables.clear();
        for (key, text) in self.interval_formulas() {
            let seconds = Expression::parse(text, false)
                .and_then(|expression| {
                    if expression.has_unit() {
                        return Err(Problem::syntax(
                            "Use SI prefixes without units for simulation intervals",
                        ));
                    }
                    Formula::Expression(expression).number(values, "Simulation interval")
                })
                .map_err(|problem| parameter_error(key, format!("/simulation/{key}"), problem))?;
            numeric
                .simulation
                .set_interval(key, super::Interval::Seconds(seconds));
        }
        for (id, part) in &mut numeric.parts {
            if part.kind.known() == Some(PartKind::MathFunction) {
                let program = math_block::compile(id, &part.parameters, values)?;
                numeric
                    .math_programs
                    .insert(id.clone(), std::sync::Arc::new(program));
            } else if part.kind.known() == Some(PartKind::TransferFunction) {
                resolve_transfer(id, &mut part.parameters, values)?;
            } else if part.kind.known() == Some(PartKind::Subcircuit) {
                // A block's parameters use the variables where the block is placed.
                for (key, parameter) in &mut part.parameters {
                    if parameter.is_string() {
                        *parameter = evaluate(parameter, values)
                            .map_err(|problem| {
                                parameter_error(id, parameter_path(id, key), problem)
                            })?
                            .into();
                    }
                }
                // Like the defaults of other parts, the numeric block holds
                // every numeric definition variable, computed with the block's values.
                // An unknown definition is reported by validation.
                if let Some((name, definition)) = part
                    .definition
                    .as_deref()
                    .and_then(|name| Some((name, self.definitions().get(name)?)))
                {
                    let sources = instance_variables(id, name, definition, &part.parameters)?;
                    let filled = variable_values(&sources).map_err(|error| {
                        let mut error = in_definition(error, name);
                        error.target_id = Some(id.clone());
                        blame_block(error, id, name, definition, sources.keys())
                    })?;
                    part.parameters = filled
                        .into_iter()
                        .filter_map(|(key, value)| Some((key, value.number()?.into())))
                        .collect();
                }
            } else if let Some(definition) = part.kind.definition() {
                for slot in definition.numeric_slots() {
                    let key = slot.name();
                    // Terminals follow from the leg count. Validation rejects a formula.
                    if key == super::phase_shift::LEGS {
                        continue;
                    }
                    if let Some(parameter @ Value::String(_)) = slot.get_mut(&mut part.parameters) {
                        if let Some(text) = unlimited(definition.kind, key, parameter) {
                            *parameter = text.into();
                            continue;
                        }
                        let source = parameter.as_str().expect("string parameter");
                        let failure = |problem| parameter_error(id, slot.path(id), problem);
                        let expression = Expression::parse(source, false).map_err(failure)?;
                        let value = expression.scalar(values).map_err(failure)?;
                        if let Some(expected) =
                            parameter_unit(definition.kind, key).filter(|unit| {
                                expression::is_literal_unit(unit) || matches!(*unit, "s" | "deg")
                            })
                            && let Some(unit) = expression.literal_unit(source)
                            && !unit.eq_ignore_ascii_case(expected)
                        {
                            return Err(Error::invalid(
                                id,
                                format!("{key} expects {expected}, but '{source}' uses {unit}"),
                            )
                            .at("domain", slot.path(id)));
                        }
                        *parameter = value.into();
                    }
                }
            }
        }
        Ok(numeric)
    }
}

pub(super) fn evaluate<'v>(
    value: &Value,
    values: &BTreeMap<&str, impl Copy + Into<Term<'v>>>,
) -> Result<f64, Problem> {
    Formula::read(value, Syntax::Scalar)?.number(values, "Numeric parameter")
}

fn resolve_transfer(
    id: &str,
    parameters: &mut BTreeMap<String, Value>,
    values: &BTreeMap<&str, Term<'_>>,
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
                        *value = Formula::read(value, Syntax::Scalar)
                            .and_then(|formula| formula.number(values, key))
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

pub(super) type VariableValues = BTreeMap<String, VariableValue>;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VariableValue {
    Number {
        value: f64,
    },
    Transfer {
        numerator: Vec<f64>,
        denominator: Vec<f64>,
        order: usize,
    },
}

impl VariableValue {
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number { value } => Some(*value),
            Self::Transfer { .. } => None,
        }
    }

    pub(super) fn syntax(&self, source: &Value) -> Option<Value> {
        matches!(self, Self::Transfer { .. }).then(|| {
            Expression::parse(source.as_str().expect("transfer source"), true)
                .expect("validated expression")
                .display_nodes()
        })
    }
}

/// Direct expression dependencies, keyed by the pointer to the source expression.
#[derive(Default)]
pub(super) struct References(BTreeMap<String, BTreeSet<String>>);

impl References {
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

    pub(super) fn for_parts<'a>(&self, ids: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
        self.dependencies(ids.flat_map(|id| {
            let prefix = format!("/parts/{}/parameters/", pointer_token(id));
            self.0
                .range(prefix.clone()..)
                .take_while(move |(path, _)| path.starts_with(&prefix))
                .map(|(path, _)| path.clone())
        }))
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

/// The source slots shared by dependency reporting and edits in one scope.
/// A block's values belong here, but its keys belong to its definition.
enum Source<T> {
    Interval(&'static str),
    Variable(T),
    Parameter(T, T),
    Numeric(T, NumericSlot),
    Coefficient(T, T, usize),
}

impl Source<&str> {
    fn path(&self) -> String {
        match *self {
            Self::Interval(key) => format!("/simulation/{key}"),
            Self::Variable(name) => variable_path(name),
            Self::Parameter(id, key) => parameter_path(id, key),
            Self::Numeric(id, slot) => slot.path(id),
            Self::Coefficient(id, key, index) => format!("{}/{index}", parameter_path(id, key)),
        }
    }

    fn owned(self) -> Source<String> {
        match self {
            Self::Interval(key) => Source::Interval(key),
            Self::Variable(name) => Source::Variable(name.into()),
            Self::Parameter(id, key) => Source::Parameter(id.into(), key.into()),
            Self::Numeric(id, slot) => Source::Numeric(id.into(), slot),
            Self::Coefficient(id, key, i) => Source::Coefficient(id.into(), key.into(), i),
        }
    }
}

impl Source<String> {
    fn replace(self, circuit: &mut Circuit, text: String) {
        match self {
            Self::Interval(key) => circuit
                .simulation
                .set_interval(key, super::Interval::Formula(text)),
            Self::Variable(name) => {
                circuit.variables.insert(name, text.into());
            }
            Self::Parameter(id, key) => {
                circuit
                    .parts
                    .get_mut(&id)
                    .unwrap()
                    .parameters
                    .insert(key, text.into());
            }
            Self::Numeric(id, slot) => {
                let part = circuit.parts.get_mut(&id);
                let value = part.and_then(|part| slot.get_mut(&mut part.parameters));
                *value.expect("the place this text was read from") = text.into();
            }
            Self::Coefficient(id, key, index) => {
                circuit
                    .parts
                    .get_mut(&id)
                    .unwrap()
                    .parameters
                    .get_mut(&key)
                    .unwrap()[index] = text.into();
            }
        }
    }
}

impl Circuit {
    fn expressions<'a>(
        &'a self,
        mut visit: impl FnMut(Source<&'a str>, &'a str, Expression<'a>, bool),
    ) {
        for (key, text) in self.interval_formulas() {
            if let Ok(expression) = Expression::parse(text, false) {
                visit(Source::Interval(key), text, expression, false);
            }
        }
        // Incomplete drafts are diagnosed by final batch validation.
        let mut read = |slot, value: &'a Value, allow_s, math| {
            if let Some(text) = value.as_str()
                && let Ok(expression) = Expression::parse(text, allow_s)
            {
                visit(slot, text, expression, math);
            }
        };
        for (name, value) in &self.variables {
            read(Source::Variable(name), value, true, false);
        }
        for (id, part) in &self.parts {
            let math = part.kind.known() == Some(PartKind::MathFunction);
            let transfer = part.kind.known() == Some(PartKind::TransferFunction);
            if math || transfer {
                if let Some(value) = part.parameters.get(EXPRESSION) {
                    read(Source::Parameter(id, EXPRESSION), value, transfer, math);
                }
                if transfer {
                    for key in COEFFICIENT_KEYS {
                        if let Some(items) = part.parameters.get(key).and_then(Value::as_array) {
                            for (index, value) in items.iter().enumerate() {
                                read(Source::Coefficient(id, key, index), value, false, false);
                            }
                        }
                    }
                }
            } else if part.kind.known() == Some(PartKind::Subcircuit) {
                for (key, value) in &part.parameters {
                    read(Source::Parameter(id, key), value, false, false);
                }
            } else if let Some(definition) = part.kind.definition() {
                for slot in definition.numeric_slots() {
                    if let Some(value) = slot.get(&part.parameters) {
                        read(Source::Numeric(id, slot), value, false, false);
                    }
                }
            }
        }
    }

    pub(super) fn references(&self) -> References {
        let mut references = References::default();
        self.expressions(|slot, _, expression, math| {
            references.insert_names(
                slot.path(),
                expression
                    .names()
                    .filter(|name| !math || !math_block::local_name(name)),
            );
        });
        references
    }

    pub(super) fn rename_variable(&mut self, name: &str, new_name: &str) -> Result<(), Error> {
        if !self.variables.contains_key(name) {
            return Err(
                Error::invalid(name, "Unknown variable").at("undefined", variable_path(name))
            );
        }
        if self.variables.contains_key(new_name) {
            return Err(variable_error(
                new_name,
                Problem::syntax("Variable name already exists"),
            ));
        }
        validate_variable_name(new_name)?;

        let mut replacements = Vec::new();
        let mut conflict = None;
        self.expressions(|slot, text, expression, math| {
            if conflict.is_some() {
                return;
            }
            // A new definition can also shadow a local or a unit in an unrelated expression.
            if let Err(problem) = expression.validate_units(|unit| unit == new_name) {
                conflict = Some(
                    Error::invalid(new_name, problem.message)
                        .at(problem.reason, slot.path())
                        .with_expression(problem.detail),
                );
            } else if math
                && math_block::local_name(new_name)
                && expression
                    .names()
                    .any(|token| token == name || token == new_name)
            {
                conflict = Some(
                    Error::invalid(new_name, "Ambiguous math function name")
                        .at("syntax", slot.path()),
                );
            } else if !(math && math_block::local_name(name))
                && let Some(updated) = expression.renamed(text, name, new_name)
            {
                replacements.push((slot.owned(), updated));
            }
        });
        if let Some(error) = conflict {
            return Err(error);
        }
        for (slot, text) in replacements {
            slot.replace(self, text);
        }
        let source = self.variables.remove(name).expect("checked variable");
        self.variables.insert(new_name.into(), source);
        Ok(())
    }

    /// Until v25 `inf` was an ordinary name. Rename such a variable, in every
    /// scope of the file, so each expression keeps its value under v26.
    pub(super) fn rename_infinity_variables(&mut self) -> Result<(), Error> {
        let free = |variables: &BTreeMap<String, Value>| {
            (1..)
                .map(|index| format!("{}_{index}", expression::INFINITY))
                .find(|name| !variables.contains_key(name))
                .expect("unbounded names")
        };
        if self.variables.contains_key(expression::INFINITY) {
            let name = free(&self.variables);
            self.rename_variable(expression::INFINITY, &name)?;
        }
        let definitions: Vec<_> = self
            .subcircuits
            .iter()
            .filter(|(_, definition)| definition.variables.contains_key(expression::INFINITY))
            .map(|(name, _)| name.clone())
            .collect();
        for definition in definitions {
            let mut body = self.body(&definition)?;
            let name = free(&body.variables);
            body.rename_variable(expression::INFINITY, &name)
                .map_err(|error| in_definition(error, &definition))?;
            self.store_body(&definition, body);
            self.rename_overrides(&definition, expression::INFINITY, &name)?;
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluatedParameters<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved_simulation: Option<&'a super::Simulation>,
    pub variables: BTreeMap<&'a str, Variable<'a>>,
    pub resolved_parameters: BTreeMap<&'a str, BTreeMap<&'a str, &'a Value>>,
    pub transfer_functions: BTreeMap<&'a str, TransferDisplay<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Variable<'a> {
    pub source: &'a Value,
    #[serde(flatten)]
    pub value: &'a VariableValue,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub syntax: Option<Value>,
    pub uses: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferDisplay<'a> {
    pub source: BTreeMap<&'static str, &'a Value>,
    pub syntax: BTreeMap<&'static str, Value>,
    pub numerator: std::borrow::Cow<'a, Value>,
    pub denominator: std::borrow::Cow<'a, Value>,
    pub order: usize,
    pub direct_feedthrough: bool,
}

impl Document {
    pub fn evaluated_parameters(&self) -> EvaluatedParameters<'_> {
        let references = self.0.references();
        let variables = self
            .1
            .as_ref()
            .into_iter()
            .flat_map(|projection| &projection.variables)
            .map(|(name, value)| {
                (
                    name.as_str(),
                    Variable {
                        source: &self.0.variables[name],
                        value,
                        syntax: value.syntax(&self.0.variables[name]),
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
                .filter(|(key, value)| {
                    value.is_number()
                        || unlimited(part.kind(), key, value).is_some()
                        || value
                            .as_array()
                            .is_some_and(|items| items.iter().all(Value::is_number))
                        || part
                            .kind()
                            .definition()
                            .fields
                            .iter()
                            .any(|(owner, field, _)| {
                                owner == key && value.get(field).is_some_and(Value::is_number)
                            })
                })
                .map(|(key, value)| (key.as_str(), value))
                .collect::<BTreeMap<_, _>>();
            resolved_parameters.insert(id.as_str(), numbers);
            if part.kind().is_filter() {
                let ratio = super::transfer::Filter::read(id, part).expect("validated filter");
                let transfer = ratio.function;
                let original = &self.0.parts.get(id).expect("projected part").parameters;
                transfer_functions.insert(
                    id.as_str(),
                    TransferDisplay {
                        order: transfer.order(),
                        direct_feedthrough: transfer.d != 0.,
                        source: part
                            .kind()
                            .definition()
                            .defaults
                            .iter()
                            .map(|&(key, _)| {
                                (key, original.get(key).expect("required filter field"))
                            })
                            .collect(),
                        syntax: BTreeMap::new(),
                        numerator: std::borrow::Cow::Owned(ratio.numerator),
                        denominator: std::borrow::Cow::Owned(ratio.denominator),
                    },
                );
            }

            if part.kind.known() == Some(PartKind::TransferFunction) {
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
                let transfer =
                    TransferFunction::read(id, &part.parameters).expect("validated transfer");
                transfer_functions.insert(
                    id.as_str(),
                    TransferDisplay {
                        order: transfer.order(),
                        direct_feedthrough: transfer.d != 0.0,
                        source,
                        syntax,
                        numerator: std::borrow::Cow::Borrowed(&part.parameters["numerator"]),
                        denominator: std::borrow::Cow::Borrowed(&part.parameters["denominator"]),
                    },
                );
            }
        }
        EvaluatedParameters {
            resolved_simulation: self
                .0
                .scope
                .is_none()
                .then_some(&self.numeric().0.simulation),
            variables,
            resolved_parameters,
            transfer_functions,
        }
    }
}

#[cfg(test)]
mod s_variables {
    use super::*;

    #[test]
    fn resolves_rational_expressions_in_dependency_order() {
        let source = serde_json::from_value(json!({
            "Alias":"Gol", "Gol":"Gc*Gf", "Gc":"Kp + Ki/s", "Gf":"wc/(s + wc)",
            "Kp":0.05, "Ki":200, "wc":"2*pi*2k",
            "tf":"sqrt(4)", "FromArray":"tf([Kp, max(Ki, tf)], [1, 0])",
            "Closed":"Gc/(1+Gc)", "Inverse":"-(s+1)**(-tf)",
            "A":"Gc*Gc", "B":"A*A", "C":"B*B",
            "Tf":0, "Off":"1/(Tf*s+1)", "Small":"1/(1e-100*s+1)",
            "Reduced":"1/(s^2-s^2+s)", "Squared":"(1/(1e-200*s+1))^2",
            "F":"tf([0,100],[1,100])", "H":"(s+10)^8/(s+12)^7", "Y":"F*H",
            "Filter":"10000^2/(s+10000)^2", "Six":"Filter^3",
            "Constant":"s^0", "Zero":"s-s", "Gain":"tf([1],[2])"
        }))
        .unwrap();
        let values = resolve_variables(&source).unwrap();
        let wc = 2.0 * std::f64::consts::PI * 2000.0;
        assert_eq!(values["wc"].number("").unwrap().to_bits(), wc.to_bits());
        assert_eq!(values["tf"].number("").unwrap(), 2.0);
        // PI = (Kp*s+Ki)/s. Feedback keeps the extra factor s on both sides.
        // Six = 10^24/(s+10^4)^6, using the binomial coefficients directly.
        for (name, n, d) in [
            ("Gc", vec![0.05, 200.], vec![1., 0.]),
            ("FromArray", vec![0.05, 200.], vec![1., 0.]),
            ("Gf", vec![wc], vec![1., wc]),
            ("Gol", vec![0.05 * wc, 200. * wc], vec![1., wc, 0.]),
            ("Alias", vec![0.05 * wc, 200. * wc], vec![1., wc, 0.]),
            ("Closed", vec![0.05, 200., 0.], vec![1.05, 200., 0.]),
            ("Inverse", vec![-1.], vec![1., 2., 1.]),
            (
                "Six",
                vec![1e24],
                vec![1., 6e4, 15e8, 20e12, 15e16, 6e20, 1e24],
            ),
            ("Off", vec![1.], vec![1.]),
            ("Small", vec![1.], vec![1e-100, 1.]),
            ("Reduced", vec![1.], vec![1., 0.]),
            ("Squared", vec![1.], vec![2e-200, 1.]),
            ("F", vec![100.], vec![1., 100.]),
            // Binomial expansion of 100(s+10)^8 / ((s+100)(s+12)^7).
            (
                "Y",
                vec![100., 8000., 280000., 5600000., 7e7, 56e7, 28e8, 8e9, 1e10],
                vec![
                    1.,
                    184.,
                    11424.,
                    362880.,
                    6773760.,
                    77801472.,
                    543449088.,
                    2126020608.,
                    3583180800.,
                ],
            ),
            ("Constant", vec![1.], vec![1.]),
            ("Zero", vec![0.], vec![1.]),
            ("Gain", vec![1.], vec![2.]),
        ] {
            assert!(matches!(values[name], Term::Transfer { .. }), "{name}");
            let (numerator, denominator) = values[name].coefficients();
            for (actual, expected) in [(numerator, n), (denominator, d)] {
                assert_eq!(actual.len(), expected.len(), "{name}");
                for (a, e) in actual.into_iter().zip(expected) {
                    assert!((a - e).abs() <= 1e-12 * e.abs(), "{name}: {a} != {e}");
                }
            }
        }
        assert_eq!(
            values["C"].coefficients().1,
            [1., 0., 0., 0., 0., 0., 0., 0., 0.]
        );
        let expression = Expression::parse("Gc*Gf", true).unwrap();
        assert_eq!(
            expression.transfer(&values).unwrap(),
            values["Alias"].coefficients()
        );

        let source = serde_json::from_value(json!({
            "Kp":0, "Ki":200, "C":"Kp+Ki/s", "T":"500/(s+500)",
            "Named":"T/C", "Inline":"T/(Kp+Ki/s)", "Reciprocal":"T*C^-1"
        }))
        .unwrap();
        let values = resolve_variables(&source).unwrap();
        // T / (200/s) = 500s / (200s + 100000).
        for name in ["Named", "Inline", "Reciprocal"] {
            assert_eq!(
                values[name].coefficients(),
                (vec![500., 0.], vec![200., 100000.]),
                "{name}"
            );
        }
    }

    #[test]
    fn rejects_invalid_s_variables_at_the_original_definition() {
        for (text, reason, message) in [
            (
                "sin(Alias+1)",
                "domain",
                "sin cannot use s-expression Alias",
            ),
            ("pow(Gc,2)", "domain", "pow cannot use s-expression Gc"),
            ("sin(s)", "domain", "sin arguments cannot contain s"),
            ("tf([1,Gc],[1,0])", "domain", "numerator coefficient 2"),
            ("tf([1],[0,1])", "domain", "leading coefficient"),
            ("tf([1,0],[1])", "domain", "numerator order"),
            ("tf([],[1])", "syntax", "Expected"),
            ("tf([missing],[1,0])", "undefined", "missing"),
            ("2mH/s", "syntax", "Ambiguous unit"),
            ("1/(0*s+0)", "nonFinite", "Division by zero"),
            ("tf([1],[1e-200])^2", "nonFinite", "Division by zero"),
            ("1/(s-s)", "nonFinite", "Division by zero"),
            ("(s-s)^-1", "nonFinite", "Division by zero"),
            ("s^0.5", "domain", "integer"),
            ("s^Alias", "domain", "Alias"),
            ("s*1e308*1e308", "nonFinite", "non-finite"),
            // Either expansion would overflow first without the degree preflight.
            ("(1e308*s)^9", "domain", "order exceeds 8"),
            ("(1e308/s^8)*(1e308/s)", "domain", "order exceeds 8"),
            ("Gc^8*Gc", "domain", "order exceeds 8"),
            ("Gc^8+Gc", "domain", "order exceeds 8"),
            ("tf([1],[1,0,0,0,0,0,0,0,0,0])", "domain", "order exceeds 8"),
        ] {
            let source = serde_json::from_value(json!({
                "Alias":"Gc","Gc":"1+1/s","H":2,"Unused":text
            }))
            .unwrap();
            let error = resolve_variables(&source).unwrap_err();
            assert_eq!(error.path.as_deref(), Some("/variables/Unused"), "{text}");
            assert_eq!(error.reason, Some(reason), "{text}");
            assert!(error.message.contains(message), "{text}: {error:?}");
        }
        let source = serde_json::from_value(json!({"A":"tf([B],[1,0])","B":"A*s"})).unwrap();
        let error = resolve_variables(&source).unwrap_err();
        assert_eq!(error.path.as_deref(), Some("/variables/B"));
        assert_eq!(error.reason, Some("cycle"));
        assert_eq!(error.chain.unwrap(), ["A", "B", "A"]);
    }

    #[test]
    fn rejects_transfer_names_in_scalar_slots() {
        let mut circuit = Document::new().0;
        circuit.variables = serde_json::from_value(json!({"Gc":"1+1/s"})).unwrap();
        let values = resolve_variables(&circuit.variables).unwrap();
        for (kind, parameters, field, context) in [
            (
                "resistor",
                json!({"resistance_ohm":"2*Gc"}),
                "resistance_ohm",
                "Numeric parameter",
            ),
            (
                "mathFunction",
                json!({"inputCount":1,"expression":"x*Gc"}),
                "expression",
                "Math function block",
            ),
            (
                "transferFunction",
                json!({"numerator":[1,"Gc"],"denominator":[1,0]}),
                "numerator/1",
                "numerator",
            ),
        ] {
            circuit.parts.insert(
                "P".into(),
                serde_json::from_value(json!({"type":kind,"parameters":parameters})).unwrap(),
            );
            let error = circuit.resolve_parts(&values).unwrap_err();
            assert_eq!(error.path.unwrap(), format!("/parts/P/parameters/{field}"));
            assert_eq!(error.reason, Some("domain"));
            assert!(
                error.message.contains(context) && error.message.contains("Gc"),
                "{}",
                error.message
            );
        }
    }
}
