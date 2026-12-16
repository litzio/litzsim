use super::OriginIndex;
use crate::circuit::variables::{COEFFICIENT_KEYS, parameter_path, variable_path};
use crate::circuit::{Error, Part};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// JSON pointer within the top-level circuit or the named definition.
/// An array index selects one coefficient, never the entire polynomial.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Target {
    pub definition: Option<String>,
    pub path: String,
    pub source: Value,
    pub value: f64,
    pub uses: Vec<String>,
}

impl OriginIndex<'_> {
    /// Follow expressions in their defining scope. At an override, stop following
    /// the default and continue at the parent block's parameter instead.
    pub(in crate::circuit) fn targets(
        &self,
        id: &str,
        numeric: &Part,
        select: impl Fn(&str) -> bool,
        // A draft can introduce a reference into a previously literal slot.
        include_referenced_values: bool,
    ) -> Result<(Vec<Target>, BTreeMap<String, Value>), Error> {
        let doc = self.source;
        let mut origin = self.locate(id);
        let original = &self.part(&origin).parameters;
        let mut slots = Vec::new();
        for (key, source) in original {
            if !select(key) {
                continue;
            }
            let path = parameter_path(origin.local, key);
            if COEFFICIENT_KEYS.contains(&key.as_str()) {
                for (i, item) in source.as_array().unwrap().iter().enumerate() {
                    slots.push((
                        format!("{path}/{i}"),
                        item,
                        numeric.parameters[key][i].as_f64(),
                    ));
                }
            } else {
                // An s-expression has no scalar value. Follow its references only.
                slots.push((
                    path,
                    source,
                    numeric.parameters.get(key).and_then(Value::as_f64),
                ));
            }
        }

        let mut targets = Vec::new();
        while !slots.is_empty() {
            let instance = origin.instance;
            let definition = instance.map(|i| i.definition.to_owned());
            let parent = self.locate(origin.scope);
            let overrides = instance.map(|_| &self.part(&parent).parameters);
            let mut body;
            let circuit = if let Some(info) = instance {
                body = doc.0.body(info.definition)?;
                for key in overrides.unwrap().keys() {
                    body.variables
                        .insert(key.clone(), info.variables[key].into());
                }
                &body
            } else {
                &doc.0
            };
            let refs = circuit.references();
            let mut names = BTreeSet::new();
            for (path, source, value) in slots.drain(..) {
                let deps = refs.dependencies([path.clone()]);
                if (include_referenced_values || deps.is_empty())
                    && let Some(value) = value
                {
                    targets.push(Target {
                        definition: definition.clone(),
                        uses: vec![],
                        path,
                        source: source.clone(),
                        value,
                    });
                }
                names.extend(deps);
            }
            for name in names {
                let value = match instance {
                    Some(info) => info.variables.get(&name).copied(),
                    None => doc
                        .1
                        .as_ref()
                        .and_then(|p| p.variables.get(&name)?.number()),
                };
                if let Some(source) = overrides.and_then(|p| p.get(&name)) {
                    slots.push((parameter_path(parent.local, &name), source, value));
                } else if let Some(value) = value {
                    // Include indirect uses such as Kp -> Gc -> TF1.expression.
                    let mut uses = BTreeSet::new();
                    let mut pending = vec![name.as_str()];
                    while let Some(variable) = pending.pop() {
                        for path in refs.uses(variable) {
                            if uses.insert(path)
                                && let Some(next) = path.strip_prefix("/variables/")
                            {
                                pending.push(next);
                            }
                        }
                    }
                    targets.push(Target {
                        definition: definition.clone(),
                        uses: uses.into_iter().map(str::to_owned).collect(),
                        path: variable_path(&name),
                        source: circuit.variables[&name].clone(),
                        value,
                    });
                }
            }
            origin = parent;
        }
        Ok((targets, original.clone()))
    }

    // Resolve a scalar slot or an exact variable reference, following instance
    // overrides towards the root. Never replace an arbitrary subexpression.
    pub(in crate::circuit) fn direct_target<'a>(
        &self,
        id: &str,
        targets: &'a [Target],
        key: &str,
        source: &Value,
        mut visit_override: impl FnMut(&str, &str),
    ) -> Option<&'a Target> {
        let mut origin = self.locate(id);
        let local = origin.local;
        let mut path = if COEFFICIENT_KEYS.contains(&key) {
            format!("{}/0", parameter_path(local, key))
        } else {
            parameter_path(local, key)
        };
        let mut source = source;
        loop {
            let definition = origin.instance.map(|i| i.definition);
            let find = |p: &str| {
                targets
                    .iter()
                    .find(|t| t.definition.as_deref() == definition && t.path == p)
            };
            if let Some(t) = find(&path) {
                return Some(t);
            }
            let name = source.as_str()?.trim();
            if let Some(t) = find(&variable_path(name)) {
                return Some(t);
            }
            let definition = definition?;
            origin = self.locate(origin.scope);
            source = self.part(&origin).parameters.get(name)?;
            visit_override(definition, name);
            path = parameter_path(origin.local, name);
        }
    }
}
