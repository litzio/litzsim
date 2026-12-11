use super::{Circuit, Document, Error, Placement, copy, next_id};
use crate::circuit::subcircuit::{Subcircuit, is_port};
use crate::circuit::{Part, PinKind, SUBCIRCUIT_KIND, identifier, part_definition, variables};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

pub use crate::circuit::subcircuit::SubcircuitSource;

/// The imported definition and the complete set of definitions it uses.
#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(transparent)]
pub struct SubcircuitBundle(
    #[serde(deserialize_with = "crate::circuit::unique_map")] BTreeMap<String, Subcircuit>,
);

impl Document {
    pub fn subcircuit_bundle(&self, name: &str) -> Result<SubcircuitBundle, Error> {
        let definitions = self.0.definitions();
        let names = bundle_names(definitions, name)?;
        Ok(SubcircuitBundle(
            names
                .into_iter()
                .map(|name| (name.to_owned(), definitions[name].clone()))
                .collect(),
        ))
    }

    pub fn subcircuit_source(&self, name: &str) -> Result<Option<&SubcircuitSource>, Error> {
        Ok(self.0.require_definition(name)?.source.as_ref())
    }

    pub(super) fn create_subcircuit(&mut self, ids: &[String], name: &str) -> Result<(), Error> {
        if !identifier(name) || self.0.definitions().contains_key(name) {
            return Err(Error::invalid(
                name,
                "Expected an unused subcircuit definition name",
            ));
        }
        let fragment = copy(self, ids)?;
        let selected = |id: &str| fragment.parts.contains_key(id);
        let inside = |pin: &str| selected(pin.split_once('.').expect("terminal").0);
        for (id, part) in &self.0.parts {
            if selected(id) && is_port(&part.kind) {
                return Err(Error::invalid(
                    id,
                    "Keep the enclosing definition's ports outside the selection",
                ));
            }
            if let Some(clock) = part.sample_timing(id)?
                && let Some(pwm) = clock.pwm()
                && selected(id) != selected(pwm)
            {
                return Err(Error::invalid(
                    id,
                    format!("Clock reference {id} to {pwm} crosses the subcircuit boundary"),
                ));
            }
        }
        // A batch may contain preceding edits. Check the drawn graph before
        // resolving its label groups.
        self.0.validate_batch_state(true)?;
        let connections = self.0.connections();
        let mut inner = Document::new().0;
        inner.parts = fragment
            .parts
            .iter()
            .map(|(id, entry)| (id.clone(), entry.part.clone()))
            .collect();
        inner.layout = fragment
            .parts
            .iter()
            .map(|(id, entry)| (id.clone(), entry.placement))
            .collect();
        let references = inner.references();
        let mut outer_variables = BTreeMap::new();
        let defaults = variables::variable_values(&self.0.variables)?;
        for (key, value) in defaults {
            if references.uses(key).next().is_some() {
                let mut source = value.into();
                variables::normalize_variable_source(&mut source);
                inner.variables.insert(key.to_owned(), source);
                outer_variables.insert(key.to_owned(), key.into());
            }
        }
        inner.bends = self.0.bends.as_ref().map(|bends| {
            bends
                .iter()
                .filter(|(pin, _)| inside(pin))
                .map(|(pin, bend)| (pin.clone(), bend.clone()))
                .collect()
        });
        let block = next_id("X", &self.0.parts);
        let center = selection_center(&inner.layout);
        let mut outer_nets = BTreeMap::new();
        let mut cuts = BTreeMap::<_, Cut>::new();
        for (net, pins) in &self.0.nets {
            let Some(first) = pins.first() else {
                outer_nets.insert(net.clone(), Vec::new());
                continue;
            };
            let resolved = connections.net_of(first).expect("connected terminal");
            let cut = cuts.entry(resolved).or_default();
            let (local, external): (Vec<_>, Vec<_>) =
                pins.iter().cloned().partition(|pin| inside(pin));
            if !local.is_empty() {
                cut.inner.get_or_insert(net);
                inner.nets.insert(net.clone(), local);
            }
            if !external.is_empty() {
                cut.outer.get_or_insert(net);
                outer_nets.insert(net.clone(), external);
            }
        }
        let reserved: BTreeSet<_> = cuts
            .values()
            .filter_map(|cut| {
                cut.inner
                    .zip(cut.outer)
                    .map(|(_, name)| name.to_ascii_lowercase())
            })
            .collect();
        // Ports use the outer net ID. Move colliding body IDs out of that
        // namespace using the ordinary reference-preserving rename.
        for id in fragment
            .parts
            .keys()
            .filter(|id| reserved.contains(&id.to_ascii_lowercase()))
        {
            let replacement = (1..)
                .map(|index| {
                    let suffix = if index == 1 {
                        "_inner".to_owned()
                    } else {
                        format!("_inner{index}")
                    };
                    let stem = id
                        .split('-')
                        .next()
                        .filter(|stem| stem.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
                        .unwrap_or("Part");
                    format!(
                        "{}{suffix}",
                        &stem[..stem.len().min(super::MAX_PART_ID_LENGTH - suffix.len())]
                    )
                })
                .find(|candidate| {
                    !reserved.contains(&candidate.to_ascii_lowercase())
                        && !inner
                            .parts
                            .keys()
                            .any(|used| used.eq_ignore_ascii_case(candidate))
                })
                .expect("available part ID");
            inner.rename(id, &replacement)?;
        }
        for (resolved, cut) in cuts {
            let Some((local, external)) = cut.inner.zip(cut.outer) else {
                continue;
            };
            let net = &connections.nets[resolved];
            let (kind, side) = if net.signal {
                let local_driver = net.terminals.iter().any(|pin| {
                    inside(pin)
                        && self
                            .0
                            .require_pin(pin)
                            .is_ok_and(|kind| kind == PinKind::SignalOutput)
                });
                if local_driver {
                    ("outputPort", "right")
                } else {
                    ("inputPort", "left")
                }
            } else {
                ("port", "left")
            };
            let at = &inner.nets[local][0];
            let position = inner.layout[at.split_once('.').expect("terminal").0];
            let part = Part {
                kind: kind.into(),
                definition: None,
                parameters: BTreeMap::from([("side".into(), side.into())]),
                record: Default::default(),
                show_name: None,
                state: None,
                block: None,
            };
            inner.layout.insert(
                external.to_owned(),
                Placement {
                    x: position
                        .x
                        .saturating_add(if side == "left" { -4 } else { 4 }),
                    y: position.y,
                    ..Default::default()
                },
            );
            inner.parts.insert(external.to_owned(), part);
            inner
                .nets
                .get_mut(local)
                .expect("inner net")
                .push(format!("{external}.p"));
            outer_nets
                .get_mut(external)
                .expect("outer net")
                .push(format!("{block}.{external}"));
        }
        let definition = Subcircuit {
            source: None,
            variables: inner.variables,
            parts: inner.parts,
            nets: inner.nets,
            layout: inner.layout,
            bends: inner.bends.filter(|bends| !bends.is_empty()),
        };
        let circuit = &mut self.0;
        match &mut circuit.scope {
            Some(scope) => Arc::make_mut(&mut Arc::make_mut(scope).definitions),
            None => &mut circuit.subcircuits,
        }
        .insert(name.to_owned(), definition);
        let geometry = circuit.block(name)?;
        circuit.parts.retain(|id, _| !selected(id));
        circuit.layout.retain(|id, _| !selected(id));
        if let Some(bends) = &mut circuit.bends {
            bends.retain(|pin, _| !inside(pin));
        }
        circuit.nets = outer_nets;
        circuit.layout.insert(block.clone(), center);
        circuit.parts.insert(
            block,
            Part {
                kind: SUBCIRCUIT_KIND.into(),
                definition: Some(name.into()),
                parameters: outer_variables,
                record: Default::default(),
                show_name: None,
                state: None,
                block: Some(geometry),
            },
        );
        Ok(())
    }
}

#[derive(Default)]
struct Cut<'a> {
    inner: Option<&'a str>,
    outer: Option<&'a str>,
}

fn selection_center(layout: &BTreeMap<String, Placement>) -> Placement {
    let middle = |axis: fn(&Placement) -> i32| {
        let positions = layout.values().map(axis);
        i32::midpoint(positions.clone().min().unwrap(), positions.max().unwrap())
    };
    Placement {
        x: middle(|at| at.x),
        y: middle(|at| at.y),
        ..Default::default()
    }
}

fn bundle_names<'a>(
    definitions: &'a BTreeMap<String, Subcircuit>,
    root: &'a str,
) -> Result<BTreeSet<&'a str>, Error> {
    let mut pending = vec![root];
    let mut names = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if names.insert(name) {
            let definition = definitions.get(name).ok_or_else(|| {
                Error::invalid(
                    name,
                    format!("Import requires definition {name} in the bundle"),
                )
            })?;
            pending.extend(
                definition
                    .parts
                    .values()
                    .filter(|part| part.kind == SUBCIRCUIT_KIND)
                    .filter_map(|part| part.definition.as_deref()),
            );
        }
    }
    Ok(names)
}

impl Circuit {
    pub(super) fn import_subcircuit(
        &mut self,
        bundle: &SubcircuitBundle,
        source: &SubcircuitSource,
        replace: bool,
    ) -> Result<(), Error> {
        if self.scope.is_some() {
            return Err(Error::invalid(
                &source.definition,
                "Import definitions at the file level without --in",
            ));
        }
        let path = Path::new(&source.file);
        if source.file.is_empty()
            || path.has_root()
            || matches!(
                path.components().next(),
                Some(std::path::Component::Prefix(_))
            )
        {
            return Err(Error::invalid(
                &source.definition,
                "The source file must be a relative path",
            ));
        }
        let names = bundle_names(&bundle.0, &source.definition)?;
        if names.len() != bundle.0.len() {
            return Err(Error::invalid(
                &source.definition,
                "The bundle contains unrelated definitions",
            ));
        }
        let old_source = self
            .subcircuits
            .get(&source.definition)
            .and_then(|definition| definition.source.as_ref())
            .map(|source| source.file.clone());
        let mut imports = BTreeMap::new();
        for name in names {
            let mut incoming = bundle.0[name].clone();
            for value in incoming.variables.values_mut() {
                variables::normalize_variable_source(value);
            }
            for (id, part) in &mut incoming.parts {
                if part_definition(&part.kind).is_none() {
                    return Err(Error::invalid(
                        id,
                        format!("unsupported part type: {}", part.kind),
                    ));
                }
                part.normalize_parameters();
                part.block = None;
            }
            for position in incoming.layout.values_mut() {
                position.normalize_orientation();
            }
            incoming.source = None;
            if let Some(existing) = self.subcircuits.get(name) {
                let mut body = existing.clone();
                body.source = None;
                for part in body.parts.values_mut() {
                    part.block = None;
                }
                if body == incoming {
                    let shared_source = existing
                        .source
                        .as_ref()
                        .is_some_and(|existing| Some(&existing.file) == old_source.as_ref());
                    if replace && (name == source.definition || shared_source) {
                        self.subcircuits
                            .get_mut(name)
                            .expect("existing definition")
                            .source = Some(SubcircuitSource {
                            file: source.file.clone(),
                            definition: name.to_owned(),
                        });
                    }
                    continue;
                }
                if !replace {
                    return Err(Error::invalid(
                        name,
                        format!(
                            "Definition {name} already exists with different content; use replace to update it"
                        ),
                    ));
                }
                let removed: Vec<_> = existing
                    .parts
                    .iter()
                    .filter(|(id, part)| {
                        is_port(&part.kind)
                            && !incoming
                                .parts
                                .get(*id)
                                .is_some_and(|part| is_port(&part.kind))
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                self.update_ports(name, &removed, &BTreeMap::new())?;
            }
            incoming.source = Some(SubcircuitSource {
                file: source.file.clone(),
                definition: name.to_owned(),
            });
            imports.insert(name.to_owned(), incoming);
        }
        self.subcircuits.extend(imports);
        self.refresh_blocks();
        Ok(())
    }
}
