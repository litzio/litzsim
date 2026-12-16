use crate::circuit::variables::{COEFFICIENT_KEYS, EXPRESSION, parameter_path, variable_path};
use crate::circuit::{Document, Error, InstanceInfo, Part};
use serde_json::Value;
use std::collections::BTreeMap;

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

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// Follow expressions in their defining scope. At an override, stop following
/// the default and continue at the parent block's parameter instead.
pub(in crate::circuit) fn collect(
    doc: &Document,
    instances: &BTreeMap<String, InstanceInfo<'_>>,
    id: &str,
    numeric: &Part,
) -> Result<(Vec<Target>, BTreeMap<String, Value>), Error> {
    collect_values(doc, instances, id, numeric, false)
}

pub(super) fn collect_values(
    doc: &Document,
    instances: &BTreeMap<String, InstanceInfo<'_>>,
    id: &str,
    numeric: &Part,
    // A draft can introduce a reference into a previously literal slot.
    include_referenced_values: bool,
) -> Result<(Vec<Target>, BTreeMap<String, Value>), Error> {
    let (mut scope, local) = split(id);
    let parts = |scope: &str| match instances.get(scope) {
        Some(info) => &doc.0.definitions()[info.definition].parts,
        None => &doc.0.parts,
    };
    let original = &parts(scope)[local].parameters;
    let mut slots = Vec::new();
    for (key, source) in original {
        let path = parameter_path(local, key);
        match key.as_str() {
            "kp" | "ki" | "gain" => slots.push((path, source, numeric.parameters[key].as_f64())),
            k if COEFFICIENT_KEYS.contains(&k) => {
                for (i, item) in source.as_array().unwrap().iter().enumerate() {
                    slots.push((
                        format!("{path}/{i}"),
                        item,
                        numeric.parameters[key][i].as_f64(),
                    ));
                }
            }
            // Only referenced numeric variables can be edited inside an s-expression.
            EXPRESSION => slots.push((path, source, None)),
            _ => {}
        }
    }

    let mut targets = Vec::new();
    while !slots.is_empty() {
        let instance = instances.get(scope);
        let definition = instance.map(|i| i.definition.to_owned());
        let (parent, block) = split(scope);
        let overrides = instance.map(|_| &parts(parent)[block].parameters);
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
        let mut names = std::collections::BTreeSet::new();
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
                slots.push((parameter_path(block, &name), source, value));
            } else if let Some(value) = value {
                // Include indirect uses such as Kp -> Gc -> TF1.expression.
                let mut uses = std::collections::BTreeSet::new();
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
        scope = parent;
    }
    Ok((targets, original.clone()))
}
