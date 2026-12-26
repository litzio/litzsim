//! Operating points on a single, immutable source document.
use super::{Circuit, Document, Error, Operation, check_revision, in_definition, parameter_path};
use crate::circuit::PartKind;
use crate::circuit::{present, unique_map, variables};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    version: u32,
    #[serde(rename = "commonUntil_s", default, deserialize_with = "present")]
    common_until: Option<f64>,
    #[serde(default, deserialize_with = "unique_map")]
    simulation: BTreeMap<String, f64>,
    #[serde(deserialize_with = "unique_map")]
    targets: BTreeMap<String, Target>,
    pub cases: Vec<Case>,
    pub measures: Vec<Measure>,
    #[serde(default)]
    pub slopes: Vec<Slope>,
}

#[derive(Deserialize, Serialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Target {
    SetVariable {
        #[serde(
            rename = "in",
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        scope: Option<String>,
        name: String,
    },
    SetParameter {
        #[serde(
            rename = "in",
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        scope: Option<String>,
        id: String,
        key: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Case {
    pub case_id: String,
    #[serde(deserialize_with = "unique_map")]
    pub values: BTreeMap<String, f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Measure {
    pub id: String,
    pub channel: String,
    pub stat: Stat,
    #[serde(rename = "from_s")]
    pub from: f64,
    #[serde(rename = "to_s")]
    pub to: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stat {
    Average,
    Rms,
    Minimum,
    Maximum,
    Ripple,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Slope {
    pub measure: String,
    pub axis: String,
    center: String,
    minus: String,
    plus: String,
}

pub struct Difference<'a> {
    pub slope: &'a Slope,
    pub center: usize,
    pub minus: usize,
    pub plus: usize,
    pub span: f64,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new("invalidRequest", message)
}

fn invalid_id(id: &str) -> bool {
    id.trim().is_empty() || id.contains(char::is_control)
}

pub struct Plan<'a> {
    pub differences: Vec<Difference<'a>>,
    pub common: Option<Common>,
}

#[derive(Default)]
pub struct Resistances(pub(crate) BTreeMap<String, f64>);

pub struct Common {
    pub document: Document,
    pub until: f64,
    before: BTreeMap<String, f64>,
}

const OHMS: &str = "resistance_ohm";

// Check uses, not just differences. A no-op or a compensating expression
// must not hide a second use in a clock, controller or storage element.
fn resistor_variable(body: &Circuit, name: &str) -> Result<bool, Error> {
    let refs = body.references();
    if refs
        .dependencies([
            "/simulation/timeStep_s".into(),
            "/simulation/outputStep_s".into(),
        ])
        .contains(name)
    {
        return Err(invalid(format!(
            "{name} drives a simulation interval; commonUntil_s cannot be used"
        )));
    }
    let mut used = false;
    let changed = [name.to_owned()];
    for (id, part) in &body.parts {
        if !refs.part_depends_on(id, &changed) {
            continue;
        }
        if let Some(definition) = &part.definition {
            let child = body.body(definition)?;
            for key in part.parameters.keys() {
                if refs.dependencies([parameter_path(id, key)]).contains(name) {
                    used |= resistor_variable(&child, key)?;
                }
            }
        } else if part.kind.known() == Some(PartKind::Resistor)
            && refs.dependencies([parameter_path(id, OHMS)]).contains(name)
        {
            used = true;
        } else {
            return Err(invalid(format!(
                "{name} drives {id}; only resistor.resistance_ohm can branch"
            )));
        }
    }
    Ok(used)
}

impl Common {
    /// Compare the expanded numeric circuits, including all definition instances.
    pub fn resistances(&self, candidate: &Document) -> Result<Resistances, Error> {
        let mut normalized = candidate.numeric().0.clone();
        let mut values = BTreeMap::new();
        for (id, part) in &mut normalized.parts {
            if part.kind.known() == Some(PartKind::Resistor)
                && let Some(base) = self.document.0.parts.get(id)
                && base.kind.known() == Some(PartKind::Resistor)
            {
                let next = part.parameters[OHMS]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v > 0.)
                    .ok_or_else(|| invalid(format!("{id}: expected positive finite resistance")))?;
                values.insert(id.clone(), next);
                part.parameters
                    .insert(OHMS.into(), base.parameters[OHMS].clone());
            }
        }
        if normalized != self.document.0 {
            return Err(invalid(
                "Only resistor.resistance_ohm may differ after expansion",
            ));
        }
        Ok(Resistances(values))
    }
}

impl Batch {
    /// Check all list references and spacings before admitting any run.
    pub fn validate(&self, source: &Document, expected: &str) -> Result<Plan<'_>, Error> {
        check_revision(source, expected)?;
        if self.version != 1 {
            return Err(invalid("Unsupported batch version (expected 1)"));
        }
        if self.targets.is_empty() || self.cases.is_empty() || self.measures.is_empty() {
            return Err(invalid("Expected nonempty targets, cases and measures"));
        }
        for key in self.simulation.keys() {
            if !matches!(key.as_str(), "stopTime_s" | "timeStep_s" | "outputStep_s") {
                return Err(invalid(format!("Unknown simulation setting: {key}")));
            }
        }
        let mut addresses = BTreeSet::new();
        for (axis, target) in &self.targets {
            if invalid_id(axis) || !addresses.insert(target) {
                return Err(invalid(format!(
                    "Invalid axis or duplicate address: {axis}"
                )));
            }
        }
        let mut cases = BTreeMap::new();
        for (index, case) in self.cases.iter().enumerate() {
            let id = &case.case_id;
            if invalid_id(id) || cases.insert(id, index).is_some() {
                return Err(invalid(format!("Invalid or duplicate caseId: {id}")));
            }
            if case.values.keys().ne(self.targets.keys()) {
                return Err(invalid(format!("{id}: expected one value per target")));
            }
        }
        // A variable can invalidate the recording grid at a later point.
        // Report that point before any run starts. Other errors remain per-row.
        if source.0.interval_formulas().next().is_some() {
            let (base, _) = self.settings(source)?;
            let paths = base
                .0
                .interval_formulas()
                .map(|(key, _)| format!("/simulation/{key}"));
            let variables = base.0.references().dependencies(paths);
            for case in &self.cases {
                if let Err(mut error) = self.candidate(source, case)
                    && error.path.as_deref().is_some_and(|p| {
                        matches!(p, "/simulation/timeStep_s" | "/simulation/outputStep_s")
                            || p.strip_prefix("/variables/")
                                .is_some_and(|name| variables.contains(name))
                    })
                {
                    error.message = format!("{}: {}", case.case_id, error.message);
                    return Err(error);
                }
            }
        }
        let mut measures = BTreeSet::new();
        for m in &self.measures {
            if invalid_id(&m.id) || m.channel.trim().is_empty() || !measures.insert(&m.id) {
                return Err(invalid(format!("Invalid or duplicate measure: {}", m.id)));
            }
        }
        let mut columns = BTreeSet::new();
        let mut differences = Vec::new();
        for slope in &self.slopes {
            let axis = &slope.axis;
            if !measures.contains(&slope.measure)
                || !self.targets.contains_key(axis)
                || !columns.insert((&slope.center, &slope.measure, axis))
            {
                return Err(invalid(format!(
                    "Unknown or duplicate slope: {}",
                    json!(slope)
                )));
            }
            let find = |id: &String| {
                cases
                    .get(id)
                    .copied()
                    .ok_or_else(|| invalid(format!("Unknown caseId: {id}")))
            };
            let center = find(&slope.center)?;
            let minus = find(&slope.minus)?;
            let plus = find(&slope.plus)?;
            let c = &self.cases[center].values;
            let lo = &self.cases[minus].values;
            let hi = &self.cases[plus].values;
            let left = c[axis] - lo[axis];
            let right = hi[axis] - c[axis];
            let span = hi[axis] - lo[axis];
            // Permit roundoff in decimal inputs, never a zero or reversed step.
            if !span.is_finite()
                || left <= 0.0
                || right <= 0.0
                || (left - right).abs() > 1e-10 * span
                || c.iter()
                    .any(|(k, v)| k != axis && (lo[k] != *v || hi[k] != *v))
            {
                return Err(invalid(format!(
                    "Expected symmetric neighbors on {axis} only: {}",
                    json!(slope)
                )));
            }
            differences.push(Difference {
                slope,
                center,
                minus,
                plus,
                span,
            });
        }
        let common = self
            .common_until
            .map(|until| self.common(source, until))
            .transpose()?;
        Ok(Plan {
            differences,
            common,
        })
    }

    fn settings(&self, source: &Document) -> Result<(Document, Vec<Value>), Error> {
        let mut next = source.clone();
        let mut operations = Vec::new();
        for (key, value) in &self.simulation {
            let op = Operation::SetSimulation {
                key: key.clone(),
                value: json!(value),
            };
            next.0.apply(&op)?;
            operations.push(json!(op));
        }
        Ok((next, operations))
    }

    fn common(&self, source: &Document, until: f64) -> Result<Common, Error> {
        let (mut base, _) = self.settings(source)?;
        base.refresh_projection()?;
        base.numeric().0.validate()?;
        let document = base.flatten()?.numeric().clone();
        let integration = crate::solver::integration_step(&document)?;
        crate::solver::branch_tick(until, document.stop_time_s(), &integration)?;
        let mut before = BTreeMap::new();
        for (axis, target) in &self.targets {
            let (Target::SetParameter { scope, .. } | Target::SetVariable { scope, .. }) = target;
            let scoped = scope.as_deref().map(|name| base.scoped(name)).transpose()?;
            let body = scoped.as_ref().unwrap_or(&base);
            let value = match target {
                Target::SetParameter { id, key, .. } if key == OHMS => body
                    .numeric()
                    .0
                    .parts
                    .get(id)
                    .filter(|part| part.kind.known() == Some(PartKind::Resistor))
                    .and_then(|part| part.parameters[key].as_f64()),
                Target::SetVariable { name, .. } if resistor_variable(&body.0, name)? => body
                    .evaluated_parameters()
                    .variables
                    .get(name.as_str())
                    .and_then(|v| v.value.number()),
                _ => None,
            };
            let value = value.ok_or_else(|| invalid(format!(
                "{axis}: commonUntil_s requires resistor.resistance_ohm or an existing variable used only there"
            )))?;
            before.insert(axis.clone(), value);
        }
        Ok(Common {
            document,
            until,
            before,
        })
    }

    pub fn branch_record(&self, common: &Common, case: &Case, record: &mut Value) {
        record["commonUntil_s"] = json!(common.until);
        record["before"] = json!(common.before);
        record["replay"] = json!({
            "version": self.version, "simulation": self.simulation, "commonUntil_s": common.until,
            "targets": self.targets, "cases": [case], "measures": self.measures
        });
    }

    /// Apply the same operations as preview, but resolve and validate only the
    /// final combination of file settings, outer values and definition bodies.
    pub fn candidate(&self, source: &Document, case: &Case) -> Result<(Document, Value), Error> {
        let (mut next, mut operations) = self.settings(source)?;
        let mut groups = BTreeMap::new();
        for (axis, target) in &self.targets {
            let value = json!(
                case.values
                    .get(axis)
                    .ok_or_else(|| invalid(format!("Missing {axis}")))?
            );
            let (scope, op) = match target {
                Target::SetParameter { scope, id, key } => (
                    scope,
                    Operation::SetParameter {
                        id: id.clone(),
                        key: key.clone(),
                        value,
                    },
                ),
                Target::SetVariable { scope, name } => (
                    scope,
                    Operation::SetVariable {
                        name: name.clone(),
                        value,
                    },
                ),
            };
            groups
                .entry(scope.as_deref())
                .or_insert_with(Vec::new)
                .push((axis, op));
        }
        for (&scope, edits) in &groups {
            let mut scoped = scope.map(|name| next.0.body(name)).transpose()?;
            let body = scoped.as_mut().unwrap_or(&mut next.0);
            // Check the original kind before any assignment can erase an expression.
            let original = variables::variable_values(&body.variables)?;
            for (_, op) in edits {
                if let Operation::SetVariable { name, .. } = op {
                    let value = original
                        .get(name)
                        .ok_or_else(|| Error::invalid(name, "Unknown variable"))?;
                    if value.number().is_none() {
                        let error = Error::invalid(
                            name,
                            format!(
                                "Batch target {name} is an s-expression. Select a numeric variable"
                            ),
                        )
                        .at("domain", variables::variable_path(name));
                        return Err(match scope {
                            Some(name) => in_definition(error, name),
                            None => error,
                        });
                    }
                }
                body.apply(op).map_err(|e| match scope {
                    Some(name) => in_definition(e, name),
                    None => e,
                })?;
                let mut record = json!(op);
                if let Some(name) = scope {
                    record["in"] = json!(name);
                }
                operations.push(record);
            }
            if let (Some(name), Some(body)) = (scope, scoped) {
                next.0.store_body(name, body);
            }
        }
        next.refresh_projection()?;
        next.numeric().0.validate()?;
        let mut applied = BTreeMap::new();
        for (scope, edits) in groups {
            let scoped = scope.map(|name| next.scoped(name)).transpose()?;
            let resolved = scoped.as_ref().unwrap_or(&next).evaluated_parameters();
            for (axis, op) in edits {
                let value = match op {
                    Operation::SetParameter { id, key, .. } => resolved
                        .resolved_parameters
                        .get(id.as_str())
                        .and_then(|p| match super::sampler_field(&key) {
                            Some(slot) => p.get(slot.key)?.get(slot.name()),
                            None => p.get(key.as_str()).copied(),
                        })
                        .and_then(|v| v.as_f64()),
                    Operation::SetVariable { name, .. } => resolved
                        .variables
                        .get(name.as_str())
                        .and_then(|v| v.value.number()),
                    _ => unreachable!("only numeric edits are grouped"),
                };
                applied.insert(
                    axis,
                    value.ok_or_else(|| invalid(format!("Expected a numeric target: {axis}")))?,
                );
            }
        }
        Ok((
            next,
            json!({"baseRevision":source.revision(),"caseId":case.case_id,
            "operations":operations,"applied":applied}),
        ))
    }
}
