use super::{Circuit, Document, Error, Fragment, Notice, Part, routes, subcircuit::bundle_names};
use crate::circuit::{
    Block, VariableValue, expression::Expression, parameter_unit, subcircuit::Subcircuit, variables,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DependencyNotice {
    PasteVariable {
        created: bool,
        value: VariableValue,
        #[serde(skip_serializing_if = "Option::is_none")]
        copied_value: Option<VariableValue>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    PasteRoute {},
    PasteRouteFailed {
        peer: String,
    },
    PasteDefinition {
        copied_name: String,
    },
}

// Compare the copied terminals to the actual destination (including a
// definition edited since copy). A wider body can obstruct a wire even
// when its own terminals did not move.
#[derive(Default)]
pub(super) struct PasteRoutes {
    pub changed: bool,
    moved: BTreeSet<String>,
}

impl PasteRoutes {
    pub fn compare<'a>(
        circuit: &Circuit,
        fragment: &Fragment,
        names: &BTreeMap<String, String>,
        parts: impl Iterator<Item = (&'a String, &'a Part)>,
    ) -> Result<Self, Error> {
        let mut result = Self::default();
        for (id, part) in parts {
            let Some(name) = &part.definition else {
                continue;
            };
            let Some(target) = names.get(name) else {
                continue;
            };
            let Some(body) = fragment.subcircuits.get(name) else {
                continue;
            };
            let old = Block::new(name, body);
            let new = circuit.block(target)?;
            let moved = old.pins.len() != new.pins.len()
                || old
                    .pins
                    .iter()
                    .zip(&new.pins)
                    .any(|(a, b)| a.name != b.name || a.offset != b.offset);
            result.changed |= moved || old.half != new.half;
            if moved {
                result.moved.insert(id.clone());
            }
        }
        Ok(result)
    }

    pub fn touches(&self, pins: &[String]) -> bool {
        pins.iter().any(|pin| {
            pin.split_once('.')
                .is_some_and(|(id, _)| self.moved.contains(id))
        })
    }
}

pub(super) fn automatic(operation: usize, target_id: String) -> Notice {
    Notice {
        operation,
        message: format!("Block geometry changed. {target_id} uses automatic routing."),
        target_id,
        dependency: Some(DependencyNotice::PasteRoute {}),
    }
}

impl Fragment {
    pub(super) fn same_document(&self, id: Option<&str>) -> bool {
        id.is_some() && self.origin.as_ref().and_then(|o| o.document_id.as_deref()) == id
    }

    fn roots(&self) -> impl Iterator<Item = &str> {
        self.parts
            .values()
            .filter_map(|entry| entry.part.definition.as_deref())
    }

    pub(super) fn collect_dependencies(&mut self, circuit: &Circuit) -> Result<(), Error> {
        let names = circuit.references().for_parts(self.parts.keys());
        self.variables = circuit
            .variables
            .iter()
            .filter(|(name, _)| names.contains(*name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let definitions = circuit.definitions();
        let mut copied = BTreeMap::new();
        for root in self.roots() {
            if copied.contains_key(root) {
                continue;
            }
            for name in bundle_names(definitions, root)? {
                let mut body = definitions[name].clone();
                body.source = None;
                copied.insert(name.to_owned(), body);
            }
        }
        self.subcircuits = copied;
        Ok(())
    }

    // A compound expression does not imply a unit for each of its operands.
    fn variable_unit(&self, name: &str) -> Option<String> {
        if let Some(text) = self.variables.get(name)?.as_str()
            && let Some(unit) = Expression::parse(text, true).ok()?.literal_unit(text)
        {
            return Some(unit.to_owned());
        }
        let mut units = BTreeSet::new();
        for entry in self.parts.values() {
            let part = &entry.part;
            if part.definition.is_some() {
                continue;
            }
            for (key, value) in &part.parameters {
                if value.as_str().is_some_and(|s| s.trim() == name)
                    && let Some(unit) = parameter_unit(part.kind.known()?, key)
                    && !matches!(unit, "1" | "signal")
                {
                    units.insert(unit);
                }
            }
        }
        (units.len() == 1).then(|| units.first().expect("one unit").to_string())
    }
}

impl Circuit {
    pub(super) fn paste_dependencies(
        &mut self,
        fragment: &Fragment,
        id: Option<&str>,
        operation: usize,
        notices: &mut Vec<Notice>,
    ) -> Result<BTreeMap<String, String>, Error> {
        if !fragment.variables.is_empty() {
            self.paste_variables(fragment, operation, notices)?;
        }
        let mut names = BTreeMap::new();
        if fragment.subcircuits.is_empty() {
            return Ok(names);
        }
        let same = fragment.same_document(id);
        // Postorder: compare each parent only after rewriting all its children.
        // An existing local definition ends the walk, even if it has since changed.
        let mut stack: Vec<_> = fragment.roots().map(|name| (name, false)).collect();
        let mut visiting = BTreeSet::new();
        while let Some((name, ready)) = stack.pop() {
            if names.contains_key(name) {
                continue;
            }
            if same && self.definitions().contains_key(name) {
                names.insert(name.to_owned(), name.to_owned());
                continue;
            }
            let body = fragment
                .subcircuits
                .get(name)
                .ok_or_else(|| Error::invalid(name, "Missing definition in fragment"))?;
            if !ready {
                if !visiting.insert(name) {
                    return Err(Error::invalid(name, "Cyclic subcircuit bundle")
                        .at("cycle", crate::circuit::subcircuit::definition_path(name)));
                }
                stack.push((name, true));
                stack.extend(
                    body.parts
                        .values()
                        .filter_map(|p| p.definition.as_deref())
                        .map(|child| (child, false)),
                );
                continue;
            }
            visiting.remove(name);
            let mut incoming = body.clone();
            incoming.prepare_import()?;
            let routes = PasteRoutes::compare(self, fragment, &names, incoming.parts.iter())?;
            for part in incoming.parts.values_mut() {
                if let Some(child) = &mut part.definition {
                    child.clone_from(&names[child.as_str()]);
                }
            }
            // Finalize the route trees before comparing the parent with
            // previous imports. Never change a definition already in use.
            let mut changes = Vec::new();
            if routes.changed {
                incoming.routes.retain(|net, _| {
                    if incoming
                        .nets
                        .get(net)
                        .is_some_and(|pins| routes.touches(pins))
                    {
                        changes.push(automatic(operation, net.clone()));
                        return false;
                    }
                    true
                });
                let mut draft = Document::new();
                draft.0.subcircuits = self.definitions().clone();
                draft
                    .0
                    .subcircuits
                    .insert(name.to_owned(), incoming.clone());
                let mut sheet = Document(draft.0.body(name)?, None);
                sheet.refresh_projection()?;
                sheet.numeric().0.validate_batch_state(true)?;
                sheet
                    .0
                    .normalize_sheet()
                    .map_err(|e| super::in_definition(e, name))?;
                changes.extend(
                    routes::route_paste(&Document::new(), &mut sheet, operation)
                        .map_err(|e| super::in_definition(e, name))?,
                );
                incoming.routes = sheet.0.routes;
            }
            let target = self.paste_name(name, &incoming, fragment);
            if !self.definitions().contains_key(&target) {
                self.definitions_mut().insert(target.clone(), incoming);
                for mut change in changes {
                    change.target_id = format!("{target}/{}", change.target_id);
                    notices.push(change);
                }
                notices.push(Notice {
                    operation,
                    target_id: target.clone(),
                    message: format!("Imported subcircuit {name} as {target}"),
                    dependency: Some(DependencyNotice::PasteDefinition {
                        copied_name: name.to_owned(),
                    }),
                });
            }
            names.insert(name.to_owned(), target);
        }
        Ok(names)
    }

    fn paste_name(&self, name: &str, incoming: &Subcircuit, fragment: &Fragment) -> String {
        let definitions = self.definitions();
        if definitions
            .get(name)
            .is_none_or(|body| body.matches_import(incoming))
        {
            return name.to_owned();
        }
        // Look beyond gaps left by deleted definitions before allocating a suffix.
        let prefix = format!("{name}_");
        let existing = definitions
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .filter_map(|(key, body)| {
                let suffix = key.strip_prefix(&prefix)?.parse::<usize>().ok()?;
                (suffix >= 2
                    && !fragment.subcircuits.contains_key(key)
                    && body.matches_import(incoming))
                .then_some((suffix, key))
            })
            .min();
        if let Some((_, key)) = existing {
            return key.clone();
        }
        (2..)
            .map(|i| format!("{prefix}{i}"))
            .find(|key| !definitions.contains_key(key) && !fragment.subcircuits.contains_key(key))
            .expect("finite set of definitions")
    }

    fn paste_variables(
        &mut self,
        fragment: &Fragment,
        operation: usize,
        notices: &mut Vec<Notice>,
    ) -> Result<(), Error> {
        let copied = variables::variable_values(&fragment.variables)?;
        // Follow only formulas we will actually install. A local value can
        // replace a whole expression, including its old private dependencies.
        let mut missing = Document::new().0;
        missing.parts = fragment
            .parts
            .iter()
            .map(|(id, entry)| (id.clone(), entry.part.clone()))
            .collect();
        missing.variables = fragment.variables.clone();
        missing
            .variables
            .retain(|name, _| !self.variables.contains_key(name));
        let needed = missing.references().for_parts(missing.parts.keys());
        for (name, value) in &mut missing.variables {
            if needed.contains(name) {
                variables::normalize_variable_source(value);
                self.variables.insert(name.clone(), value.clone());
            }
        }
        let values = variables::variable_values(&self.variables)?;
        for name in needed {
            let Some(before) = copied.get(&name) else {
                continue;
            };
            let value = &values[&name];
            let created = missing.variables.contains_key(&name);
            if !created && before == value {
                continue;
            }
            let action = if created { "Created" } else { "Using local" };
            let unit = fragment.variable_unit(&name);
            let describe = |v: &VariableValue| match v {
                VariableValue::Number { value } => {
                    format!("{value} {}", unit.as_deref().unwrap_or(""))
                        .trim_end()
                        .to_owned()
                }
                VariableValue::Transfer {
                    numerator,
                    denominator,
                    ..
                } => format!("{numerator:?}/{denominator:?}"),
            };
            let mut message = format!("{action} variable {name} = {}", describe(value));
            if before != value {
                message.push_str(&format!(" (copied: {})", describe(before)));
            }
            notices.push(Notice {
                operation,
                target_id: name,
                message,
                dependency: Some(DependencyNotice::PasteVariable {
                    created,
                    value: value.clone(),
                    copied_value: (before != value).then(|| before.clone()),
                    unit,
                }),
            });
        }
        Ok(())
    }
}
