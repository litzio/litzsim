//! Operating points on a single, immutable source document.
use super::{Document, Error, Operation, check_revision, in_definition};
use crate::circuit::{present, unique_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    version: u32,
    #[serde(default, deserialize_with = "unique_map")]
    simulation: BTreeMap<String, f64>,
    #[serde(deserialize_with = "unique_map")]
    targets: BTreeMap<String, Target>,
    pub cases: Vec<Case>,
    pub measures: Vec<Measure>,
    #[serde(default)]
    pub slopes: Vec<Slope>,
}

#[derive(Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Target {
    SetVariable {
        #[serde(rename = "in", default, deserialize_with = "present")]
        scope: Option<String>,
        name: String,
    },
    SetParameter {
        #[serde(rename = "in", default, deserialize_with = "present")]
        scope: Option<String>,
        id: String,
        key: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Case {
    pub case_id: String,
    #[serde(deserialize_with = "unique_map")]
    pub values: BTreeMap<String, f64>,
}

#[derive(Deserialize)]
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

#[derive(Deserialize)]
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

impl Batch {
    /// Check all list references and spacings before admitting any run.
    pub fn validate(
        &self,
        source: &Document,
        expected: &str,
    ) -> Result<Vec<Difference<'_>>, Error> {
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
        Ok(differences)
    }

    /// Apply the same operations as preview, but resolve and validate only the
    /// final combination of file settings, outer values and definition bodies.
    pub fn candidate(&self, source: &Document, case: &Case) -> Result<(Document, Value), Error> {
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
            for (_, op) in edits {
                if let Operation::SetVariable { name, .. } = op
                    && !body.variables.contains_key(name)
                {
                    return Err(Error::invalid(name, "Unknown variable"));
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
                        .and_then(|p| p.get(key.as_str()))
                        .and_then(|v| v.as_f64()),
                    Operation::SetVariable { name, .. } => {
                        resolved.variables.get(name.as_str()).map(|v| v.value)
                    }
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
