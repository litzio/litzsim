//! Subcircuit definitions stored in the circuit file, their blocks, and the
//! flat circuit the solver runs.

use super::clock_ref::{self, ClockInputInfo, InputIndex};
use super::variables::{VariableValue, VariableValues, parameter_path, variable_values};
use super::{Circuit, Document, Error, FILE_VERSION, PORT_SIDES, Part, PinKind, Placement, Point};
use crate::circuit::PartKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) fn is_port(kind: &super::library::PartType) -> bool {
    kind.known().is_some_and(PartKind::is_port)
}

/// A definition's body has the same fields and rules as the top-level circuit.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Subcircuit {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::present"
    )]
    pub(crate) source: Option<SubcircuitSource>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "super::unique_map"
    )]
    pub(crate) variables: BTreeMap<String, Value>,
    #[serde(deserialize_with = "super::unique_map")]
    pub(crate) parts: BTreeMap<String, Part>,
    #[serde(deserialize_with = "super::unique_map")]
    pub(crate) nets: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "super::unique_map")]
    pub(crate) layout: BTreeMap<String, Placement>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::optional_map"
    )]
    pub(crate) bends: Option<BTreeMap<String, Point>>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "crate::circuit::unique_map"
    )]
    pub(crate) routes: BTreeMap<String, crate::layout::RouteTree>,
}

/// Where an imported definition came from. Not used to simulate.
#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubcircuitSource {
    /// Relative to the folder of this circuit file.
    pub file: String,
    /// The definition's name in that file.
    pub definition: String,
}

/// The definition whose body a circuit holds, and the file's definition table.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Scope {
    pub(crate) name: String,
    pub(crate) definitions: Arc<BTreeMap<String, Subcircuit>>,
}

/// A subcircuit block: a rectangle with the definition's ports on its sides.
#[derive(Debug, PartialEq)]
pub(crate) struct Block {
    pub(crate) pins: Vec<BlockPin>,
    /// Half width and half height of the rectangle in grid units.
    pub(crate) half: [i32; 2],
}

#[derive(Debug, PartialEq)]
pub(crate) struct BlockPin {
    pub(crate) name: String,
    pub(crate) offset: [i32; 2],
    pub(crate) kind: PinKind,
}

/// The block terminal kind of a port part, seen from outside the block.
pub(crate) fn block_pin_kind(port_kind: &super::library::PartType) -> PinKind {
    match port_kind.known() {
        Some(PartKind::InputPort) => PinKind::SignalInput,
        Some(PartKind::OutputPort) => PinKind::SignalOutput,
        _ => PinKind::Electrical,
    }
}

impl Block {
    /// Ports go on their `side`. On the left and right sides they run top to
    /// bottom and on the top and bottom sides left to right, by their place
    /// in the definition. Terminals are two grid units apart.
    pub(super) fn new(name: &str, definition: &Subcircuit) -> Self {
        let mut sides: [Vec<((i32, i32), &str, PinKind)>; 4] = Default::default();
        for (id, part) in &definition.parts {
            if !is_port(&part.kind) {
                continue;
            }
            let side = part
                .parameters
                .get("side")
                .and_then(Value::as_str)
                .and_then(|side| PORT_SIDES.iter().position(|name| *name == side))
                .unwrap_or(0);
            let at = definition.layout.get(id).copied().unwrap_or_default();
            let key = if side < 2 { (at.y, at.x) } else { (at.x, at.y) };
            sides[side].push((key, id, block_pin_kind(&part.kind)));
        }
        for side in &mut sides {
            side.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        }
        let count = |side: usize| sides[side].len() as i32;
        // Leave room for the definition name, drawn about 8 px per character.
        let name_width = (4 * name.chars().count() as i32 - 4 + 31) / 32;
        let half = [
            count(2).max(count(3)).max(name_width).max(1),
            count(0).max(count(1)).max(1),
        ];
        let mut pins = Vec::new();
        for (side, ports) in sides.iter().enumerate() {
            let n = ports.len() as i32;
            for (index, &(_, name, kind)) in ports.iter().enumerate() {
                let along = 2 * index as i32 - (n - 1);
                let offset = match side {
                    0 => [-(half[0] + 1), along],
                    1 => [half[0] + 1, along],
                    2 => [along, -(half[1] + 1)],
                    _ => [along, half[1] + 1],
                };
                pins.push(BlockPin {
                    name: name.to_owned(),
                    offset,
                    kind,
                });
            }
        }
        Self { pins, half }
    }
}

pub(super) fn definition_path(name: &str) -> String {
    format!("/subcircuits/{}", super::variables::pointer_token(name))
}

/// Locate an error found inside a definition body in the file.
pub(super) fn in_definition(mut error: Error, name: &str) -> Error {
    let prefix = definition_path(name);
    // A body has no definitions of its own, so a path under `/subcircuits`
    // already names a place in the file (such as a cycle's definition).
    let relative = |path: &str| !path.starts_with("/subcircuits/");
    error.path = Some(match error.path.take() {
        Some(path) if relative(&path) => format!("{prefix}{path}"),
        Some(path) => path,
        None => prefix.clone(),
    });
    for path in error
        .related_paths
        .iter_mut()
        .chain(&mut error.operation_paths)
        .chain(error.uses.iter_mut())
    {
        if relative(path) {
            path.insert_str(0, &prefix);
        }
    }
    error
}

/// Point an error inside block `id` at the block's parameters it depends on.
/// Read the definition's formulas, which its numeric body no longer has.
pub(super) fn blame_block<'a>(
    mut error: Error,
    id: &str,
    name: &str,
    definition: &Subcircuit,
    keys: impl Iterator<Item = &'a String>,
) -> Error {
    let scope = definition_path(name);
    let paths = error
        .path
        .iter()
        .chain(&error.related_paths)
        .filter_map(|path| path.strip_prefix(&scope).map(str::to_owned));
    let mut source = Document::new().0;
    source.variables = definition.variables.clone();
    source.parts = definition.parts.clone();
    let references = source.references();
    let inputs = references.dependencies(paths);
    let operands = references.dependencies(
        error
            .operation_paths
            .iter()
            .filter_map(|path| path.strip_prefix(&scope).map(str::to_owned)),
    );
    for key in keys {
        if inputs.contains(key) {
            error = error.related_path(parameter_path(id, key));
        } else if operands.contains(key) {
            error.operation_paths.push(parameter_path(id, key));
        }
    }
    error
}

pub(super) fn state_path(id: &str) -> String {
    format!("/parts/{}/state", super::variables::pointer_token(id))
}

/// Name an error found while expanding a block by the expanded path ID.
fn in_instance(mut error: Error, path: &str) -> Error {
    match &mut error.target_id {
        Some(target) if !target.starts_with(&format!("{path}/")) => {
            *target = format!("{path}/{target}");
        }
        Some(_) => {}
        target @ None => *target = Some(path.to_owned()),
    }
    error
}

impl Circuit {
    /// The file's definitions, also when this circuit is a definition body.
    pub(crate) fn definitions(&self) -> &BTreeMap<String, Subcircuit> {
        self.scope
            .as_ref()
            .map_or(&self.subcircuits, |scope| &scope.definitions)
    }

    pub(crate) fn require_definition(&self, name: &str) -> Result<&Subcircuit, Error> {
        self.definitions().get(name).ok_or_else(|| {
            let known: Vec<_> = self.definitions().keys().map(String::as_str).collect();
            Error::invalid(
                name,
                format!(
                    "unknown subcircuit definition: {name} (defined: {})",
                    if known.is_empty() {
                        "none".into()
                    } else {
                        known.join(", ")
                    }
                ),
            )
        })
    }

    /// A definition's body as a circuit of its own, with its own variables.
    pub(crate) fn body(&self, name: &str) -> Result<Self, Error> {
        let definition = self.require_definition(name)?;
        let definitions = match &self.scope {
            Some(scope) => scope.definitions.clone(),
            None => Arc::new(self.subcircuits.clone()),
        };
        Ok(Self {
            version: FILE_VERSION,
            variables: definition.variables.clone(),
            subcircuits: BTreeMap::new(),
            math_programs: BTreeMap::new(),
            parts: definition.parts.clone(),
            nets: definition.nets.clone(),
            layout: definition.layout.clone(),
            bends: definition.bends.clone(),
            routes: definition.routes.clone(),
            simulation: self.simulation.clone(),
            scope: Some(Arc::new(Scope {
                name: name.into(),
                definitions,
            })),
        })
    }

    /// Store an edited body back in its definition.
    pub(crate) fn store_body(&mut self, name: &str, body: Self) {
        let definition = self.subcircuits.get_mut(name).expect("edited definition");
        definition.variables = body.variables;
        definition.parts = body.parts;
        definition.nets = body.nets;
        definition.layout = body.layout;
        definition.bends = body.bends;
        definition.routes = body.routes;
    }

    /// Attach each block's terminals from its definition. Parts of an unknown
    /// definition keep no terminals, and validation reports the definition.
    pub(crate) fn refresh_blocks(&mut self) {
        let blocks: BTreeMap<String, Arc<Block>> = self
            .definitions()
            .iter()
            .map(|(name, definition)| (name.clone(), Arc::new(Block::new(name, definition))))
            .collect();
        let attach = |parts: &mut BTreeMap<String, Part>| {
            for part in parts.values_mut() {
                if part.kind.known() == Some(PartKind::Subcircuit) {
                    part.block = part
                        .definition
                        .as_ref()
                        .and_then(|name| blocks.get(name))
                        .cloned();
                }
            }
        };
        attach(&mut self.parts);
        for definition in self.subcircuits.values_mut() {
            attach(&mut definition.parts);
        }
    }

    /// The block of definition `name`, for a new block part.
    pub(crate) fn block(&self, name: &str) -> Result<Arc<Block>, Error> {
        Ok(Arc::new(Block::new(name, self.require_definition(name)?)))
    }

    /// The chain of definitions `[from, ..., to]` when `from` uses `to`
    /// directly or through other definitions.
    pub(crate) fn definition_chain(&self, from: &str, to: &str) -> Option<Vec<String>> {
        let definitions = self.definitions();
        let mut stack = vec![vec![from.to_owned()]];
        let mut seen = BTreeSet::new();
        while let Some(chain) = stack.pop() {
            let Some(definition) = definitions.get(chain.last().expect("nonempty chain")) else {
                continue;
            };
            for used in uses(definition) {
                let mut next = chain.clone();
                next.push(used.to_owned());
                if used == to {
                    return Some(next);
                }
                if seen.insert(used) {
                    stack.push(next);
                }
            }
        }
        None
    }

    /// Reject a block of `name` inside the definition this circuit holds when
    /// that definition would contain itself.
    pub(crate) fn check_nesting(&self, name: &str) -> Result<(), Error> {
        let Some(scope) = &self.scope else {
            return Ok(());
        };
        let chain = if name == scope.name {
            Some(vec![scope.name.clone(), name.to_owned()])
        } else {
            self.definition_chain(name, &scope.name).map(|chain| {
                std::iter::once(scope.name.clone())
                    .chain(chain)
                    .collect::<Vec<_>>()
            })
        };
        match chain {
            Some(chain) => Err(cycle_error(chain)),
            None => Ok(()),
        }
    }

    /// Direct references on every sheet, including definitions with no instance in main.
    pub(super) fn block_references(&self) -> impl Iterator<Item = (Option<&str>, &str, &str)> {
        std::iter::once((None, &self.parts))
            .chain(
                self.subcircuits
                    .iter()
                    .map(|(name, body)| (Some(name.as_str()), &body.parts)),
            )
            .flat_map(|(owner, parts)| {
                parts.iter().filter_map(move |(id, part)| {
                    Some((owner, id.as_str(), part.definition.as_deref()?))
                })
            })
    }

    /// Check every definition body and the definitions' nesting.
    /// Drafts can leave clock references across a boundary to a later step.
    pub(super) fn validate_definitions(&self, pending_clocks: bool) -> Result<(), Error> {
        if self.scope.is_some() {
            return Ok(());
        }
        for name in self.subcircuits.keys() {
            if !super::identifier(name) {
                return Err(Error::invalid(name, "invalid subcircuit name")
                    .at("syntax", definition_path(name)));
            }
            if let Some(chain) = self.definition_chain(name, name) {
                return Err(cycle_error(chain));
            }
        }
        for name in self.subcircuits.keys() {
            let body = self.body(name)?;
            let numeric = body
                .resolve()
                .map_err(|error| in_definition(error, name))?
                .map_or(body, |(numeric, _)| numeric);
            if pending_clocks {
                numeric.validate_sheet(false, true)
            } else {
                numeric.validate()
            }
            .map_err(|error| in_definition(error, name))?;
        }
        // A draft's block values may still be formulas. The final batch checks them.
        if !pending_clocks && self.expanded_blocks(false).next().is_some() {
            self.validate_instances(&Arc::new(self.subcircuits.clone()), "")?;
        }
        Ok(())
    }

    /// The drawing also expands inactive blocks. Execution, its instance checks
    /// and clock hints must stop at the same block, including in nested bodies.
    fn expanded_blocks(&self, inactive: bool) -> impl Iterator<Item = (&String, &Part)> {
        self.parts.iter().filter(move |(_, part)| {
            part.kind.known() == Some(PartKind::Subcircuit) && (inactive || part.state.is_none())
        })
    }

    /// Check the bodies a run would expand, whose values can differ from the
    /// definitions' defaults. Open ports are left to the run.
    fn validate_instances(
        &self,
        definitions: &Arc<BTreeMap<String, Subcircuit>>,
        prefix: &str,
    ) -> Result<(), Error> {
        for (id, part) in self.expanded_blocks(false) {
            let path = format!("{prefix}{id}");
            self.instance_body(definitions, id, &path, part)
                .and_then(|body| body.validate_instances(definitions, &format!("{path}/")))
                .map_err(|error| {
                    let name = part.definition.as_deref().expect("validated block");
                    let keys = part.parameters.keys();
                    blame_block(
                        in_definition(error, name),
                        id,
                        name,
                        &definitions[name],
                        keys,
                    )
                    .related_path(state_path(id))
                })?;
        }
        Ok(())
    }

    /// The numeric body of block `id` with the block's values, checked like a
    /// top-level circuit.
    fn instance_body(
        &self,
        definitions: &Arc<BTreeMap<String, Subcircuit>>,
        id: &str,
        path: &str,
        part: &Part,
    ) -> Result<Self, Error> {
        let name = part.definition.as_deref().expect("validated block");
        let definition = &definitions[name];
        let body = Self {
            version: FILE_VERSION,
            variables: instance_variables(id, name, definition, &part.parameters)?,
            subcircuits: BTreeMap::new(),
            math_programs: BTreeMap::new(),
            parts: definition.parts.clone(),
            nets: definition.nets.clone(),
            layout: BTreeMap::new(),
            bends: None,
            routes: BTreeMap::new(),
            simulation: self.simulation.clone(),
            scope: Some(Arc::new(Scope {
                name: name.into(),
                definitions: definitions.clone(),
            })),
        };
        let numeric = body
            .resolve()
            .map(|projection| projection.map_or(body, |(numeric, _)| numeric))
            .and_then(|numeric| numeric.validate().map(|()| numeric));
        numeric.map_err(|error| in_instance(in_definition(error, name), path))
    }

    /// Validate a block's definition and parameter names. Values are numbers
    /// after resolution; while a batch is pending they may still be formulas.
    pub(super) fn validate_instance(
        &self,
        id: &str,
        part: &Part,
        pending: bool,
    ) -> Result<(), Error> {
        let name = part
            .definition
            .as_deref()
            .ok_or_else(|| Error::missing_block_definition(id))?;
        let definition = self.require_definition(name).map_err(|mut error| {
            error.target_id = Some(id.into());
            error.at(
                "undefined",
                format!("/parts/{}/definition", super::variables::pointer_token(id)),
            )
        })?;
        for (key, value) in &part.parameters {
            if !definition.variables.contains_key(key) {
                return Err(unknown_parameter(id, name, definition, key));
            }
            if !(value.is_string() && pending) {
                super::numeric_parameter(id, key, value)?;
            }
        }
        Ok(())
    }

    /// Apply a port deletion or rename in definition `name` to the blocks that
    /// use it, everywhere in the file.
    pub(crate) fn update_ports(
        &mut self,
        name: &str,
        deleted: &[String],
        renamed: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        for port in deleted {
            let mut uses = Vec::new();
            for id in connected_blocks(&self.parts, &self.nets, name, port) {
                uses.push(format!("/parts/{}", super::variables::pointer_token(id)));
            }
            for (owner, definition) in &self.subcircuits {
                for id in connected_blocks(&definition.parts, &definition.nets, name, port) {
                    uses.push(format!(
                        "{}/parts/{}",
                        definition_path(owner),
                        super::variables::pointer_token(id)
                    ));
                }
            }
            if !uses.is_empty() {
                let mut error = Error::invalid(
                    port,
                    format!("Port {port} of {name} is connected where the subcircuit is used"),
                )
                .at("inUse", format!("{}/parts/{port}", definition_path(name)));
                error.uses = uses;
                return Err(error);
            }
        }
        let rename_terminals =
            |parts: &BTreeMap<String, Part>,
             nets: &mut BTreeMap<String, Vec<String>>,
             bends: &mut Option<BTreeMap<String, Point>>,
             routes: &mut BTreeMap<String, crate::layout::RouteTree>| {
                for (id, part) in parts {
                    if part.definition.as_deref() != Some(name) {
                        continue;
                    }
                    for port in deleted {
                        if let Some(bends) = bends {
                            bends.remove(&format!("{id}.{port}"));
                        }
                    }
                    let names: BTreeMap<_, _> = renamed
                        .iter()
                        .map(|(old, new)| (format!("{id}.{old}"), format!("{id}.{new}")))
                        .collect();
                    for terminal in nets.values_mut().flatten() {
                        if let Some(new) = names.get(terminal) {
                            terminal.clone_from(new);
                        }
                    }
                    for tree in routes.values_mut() {
                        let moved: Vec<_> = names
                            .iter()
                            .filter_map(|(old, new)| {
                                tree.pins.remove(old).map(|i| (new.clone(), i))
                            })
                            .collect();
                        tree.pins.extend(moved);
                    }
                    if let Some(bends) = bends {
                        let moved: Vec<_> = names
                            .iter()
                            .filter_map(|(old, new)| {
                                bends.remove(old).map(|bend| (new.clone(), bend))
                            })
                            .collect();
                        bends.extend(moved);
                    }
                }
            };
        rename_terminals(
            &self.parts,
            &mut self.nets,
            &mut self.bends,
            &mut self.routes,
        );
        for definition in self.subcircuits.values_mut() {
            rename_terminals(
                &definition.parts,
                &mut definition.nets,
                &mut definition.bends,
                &mut definition.routes,
            );
        }
        Ok(())
    }

    pub(super) fn rename_overrides(
        &mut self,
        name: &str,
        old: &str,
        new: &str,
    ) -> Result<(), Error> {
        // An earlier removal in this batch may have left overrides under the destination key.
        self.check_override_removal(name, new)?;
        let rename = |parts: &mut BTreeMap<String, Part>| {
            for part in parts.values_mut() {
                if part.definition.as_deref() == Some(name)
                    && let Some(source) = part.parameters.remove(old)
                {
                    part.parameters.insert(new.into(), source);
                }
            }
        };
        rename(&mut self.parts);
        for definition in self.subcircuits.values_mut() {
            rename(&mut definition.parts);
        }
        Ok(())
    }

    pub(super) fn check_override_removal(&self, name: &str, variable: &str) -> Result<(), Error> {
        let overrides = |parts: &BTreeMap<String, Part>, prefix: &str| {
            parts
                .iter()
                .filter(|(_, part)| {
                    part.definition.as_deref() == Some(name)
                        && part.parameters.contains_key(variable)
                })
                .map(|(id, _)| format!("{prefix}{}", parameter_path(id, variable)))
                .collect::<Vec<_>>()
        };
        let mut uses = overrides(&self.parts, "");
        for (owner, definition) in &self.subcircuits {
            uses.extend(overrides(&definition.parts, &definition_path(owner)));
        }
        if uses.is_empty() {
            return Ok(());
        }
        let mut error = Error::invalid(variable, format!(
            "Variable {variable} has block overrides; set them to null with setParameter before removing it"
        )).at("inUse", format!("{}{}", definition_path(name), super::variables::variable_path(variable)));
        error.uses = uses;
        Err(error)
    }
}

impl Error {
    pub(crate) fn missing_block_definition(id: &str) -> Self {
        Self::invalid(id, "subcircuit part requires a definition").at(
            "undefined",
            format!("/parts/{}/definition", super::variables::pointer_token(id)),
        )
    }
}

pub(super) fn unknown_parameter(id: &str, name: &str, definition: &Subcircuit, key: &str) -> Error {
    let known: Vec<_> = definition.variables.keys().map(String::as_str).collect();
    Error::invalid(
        id,
        format!(
            "unknown parameter: {key} ({name} variables: {})",
            if known.is_empty() {
                "none".into()
            } else {
                known.join(", ")
            }
        ),
    )
    .at("undefined", parameter_path(id, key))
}

/// The blocks of `definition` whose terminal `port` is on a net.
fn connected_blocks<'a>(
    parts: &'a BTreeMap<String, Part>,
    nets: &BTreeMap<String, Vec<String>>,
    definition: &str,
    port: &str,
) -> Vec<&'a str> {
    parts
        .iter()
        .filter(|(_, part)| part.definition.as_deref() == Some(definition))
        .filter(|(id, _)| {
            let terminal = format!("{id}.{port}");
            nets.values().flatten().any(|pin| *pin == terminal)
        })
        .map(|(id, _)| id.as_str())
        .collect()
}

fn uses(definition: &Subcircuit) -> impl Iterator<Item = &str> {
    definition
        .parts
        .values()
        .filter_map(|part| part.definition.as_deref())
}

fn cycle_error(chain: Vec<String>) -> Error {
    let first = chain[0].clone();
    let mut error = Error::invalid(
        &first,
        format!("Subcircuit definition uses itself: {}", chain.join(" -> ")),
    )
    .at("cycle", definition_path(&first));
    error.chain = Some(chain);
    error
}

/// The values of a definition's variables for one block: the block's
/// parameters replace the defaults, and the definition's formulas use them.
pub(super) fn instance_variables(
    id: &str,
    name: &str,
    definition: &Subcircuit,
    overrides: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, Error> {
    if !overrides.is_empty() {
        let defaults =
            variable_values(&definition.variables).map_err(|error| in_definition(error, name))?;
        for key in overrides.keys() {
            if matches!(defaults.get(key), Some(VariableValue::Transfer { .. })) {
                return Err(Error::invalid(
                    id,
                    format!(
                        "Cannot override s-expression {key}. Override its numeric inputs instead"
                    ),
                )
                .at("domain", parameter_path(id, key)));
            }
        }
    }
    let mut variables = definition.variables.clone();
    for (key, value) in overrides {
        variables.insert(key.clone(), value.clone());
    }
    Ok(variables)
}

impl Document {
    /// The body of definition `name` as a document of its own. Its revision is
    /// not the file revision.
    pub fn scoped(&self, name: &str) -> Result<Self, Error> {
        let mut document = Self(self.0.body(name)?, None);
        // A definition preview uses the root grid even if a local variable shadows its name.
        document.0.simulation = self.numeric().0.simulation.clone();
        document.refresh_projection()?;
        Ok(document)
    }

    /// The circuit the solver runs. Each block is replaced by its definition's
    /// parts with path IDs such as `X1/L1`; inner nets are `X1/net`, and a net
    /// joined through a port keeps the outer net ID. Apply part states to
    /// the expanded graph before handing it to the solver.
    pub fn flatten(&self) -> Result<Cow<'_, Self>, Error> {
        self.expanded(Expansion::Run, &mut ClockInputs::default())
    }

    /// Every drawn part, active or not, even while wiring is incomplete.
    pub(crate) fn flatten_for_layout(&self) -> Result<Cow<'_, Self>, Error> {
        self.expanded(Expansion::Drawing, &mut ClockInputs::default())
    }

    /// The parts and connections `flatten` would run. Clock hints read them while
    /// wiring is incomplete, so a missing driver stays an open input.
    pub(super) fn flatten_for_clocks<'a>(
        &'a self,
        inputs: &mut ClockInputs,
    ) -> Result<Cow<'a, Self>, Error> {
        self.expanded(Expansion::Clocks, inputs)
    }

    fn expanded<'a>(
        &'a self,
        expansion: Expansion,
        inputs: &mut ClockInputs,
    ) -> Result<Cow<'a, Self>, Error> {
        let numeric = self.numeric();
        let scoped = numeric.0.scope.is_some();
        if !numeric.0.parts.values().any(|part| {
            part.kind.known() == Some(PartKind::Subcircuit)
                || expansion != Expansion::Drawing && part.state.is_some()
        }) {
            return Ok(Cow::Borrowed(self));
        }
        let mut circuit = numeric.0.clone();
        // A definition body (`--in`) reads the file's definitions from its scope.
        let definitions = match circuit.scope.take() {
            Some(scope) => scope.definitions.clone(),
            None => Arc::new(std::mem::take(&mut circuit.subcircuits)),
        };
        let mut open_inputs = expand(&mut circuit, &definitions, "", expansion)?;
        if expansion != Expansion::Drawing {
            let inactive = (expansion == Expansion::Clocks).then_some(&mut inputs.inactive);
            super::part_state::apply(&mut circuit, &mut open_inputs, inactive)?;
        }
        if expansion == Expansion::Run {
            // A block's values can differ from its definition's defaults, so
            // check the PWM each consumer really follows. A definition body on
            // its own leaves its clock inputs open.
            for (id, part) in &circuit.parts {
                let open = scoped && part.clock_references().any(|r| r.starts_with('@'));
                if !open {
                    circuit.validate_part_clock(id, part)?;
                }
            }
            check_open_signal_inputs(&circuit, open_inputs)?;
        } else if expansion == Expansion::Clocks {
            let connections = circuit.connections();
            for (net, pin) in open_inputs {
                if let Some(net) = connections.resolved_id(&net) {
                    inputs.ports.entry(net.to_owned()).or_insert(pin);
                }
            }
        }
        circuit.layout.clear();
        circuit.bends = None;
        circuit.routes.clear();
        Ok(Cow::Owned(Self(circuit, None)))
    }

    /// The parts and nets of the flattened circuit, as the solver receives them.
    pub fn flat_json(&self) -> Result<Value, Error> {
        let flat = self.flatten()?;
        let circuit = &flat.numeric().0;
        Ok(serde_json::json!({ "parts": circuit.parts, "nets": circuit.nets }))
    }

    /// Ports, variables, uses and source of each definition.
    pub fn subcircuit_info(&self) -> BTreeMap<&str, SubcircuitInfo<'_>> {
        let instances = self.instance_info();
        let referenced: BTreeSet<_> = self.0.block_references().map(|(_, _, name)| name).collect();
        let mut inputs = InputIndex::new(&self.0.subcircuits);
        self.0
            .subcircuits
            .iter()
            .map(|(name, definition)| {
                let mut defaults = variable_values(&definition.variables);
                let ports = definition
                    .parts
                    .iter()
                    .filter(|(_, part)| is_port(&part.kind))
                    .map(|(id, part)| PortInfo {
                        name: id,
                        kind: part.kind.as_str(),
                        side: part.parameters.get("side").and_then(Value::as_str),
                    })
                    .collect();
                let variables = definition
                    .variables
                    .iter()
                    .map(|(key, source)| {
                        let value = defaults.as_mut().ok().and_then(|values| values.remove(key));
                        let syntax = value.as_ref().and_then(|v| v.syntax(source));
                        (
                            key.as_str(),
                            VariableInfo {
                                source,
                                value,
                                syntax,
                            },
                        )
                    })
                    .collect();
                let info = SubcircuitInfo {
                    ports,
                    clock_inputs: inputs
                        .of(name)
                        .iter()
                        .map(|(input, need)| (input.clone(), need.clone().into_info()))
                        .collect(),
                    variables,
                    has_blocks: referenced.contains(name.as_str()),
                    used_by: instances
                        .iter()
                        .filter(|(_, instance)| instance.definition == name)
                        .map(|(path, _)| path.clone())
                        .collect(),
                    source: definition.source.as_ref(),
                    error: defaults.err().map(|error| in_definition(error, name)),
                };
                (name.as_str(), info)
            })
            .collect()
    }

    /// Every block by path ID, with its definition and variable values.
    pub fn instance_info(&self) -> BTreeMap<String, InstanceInfo<'_>> {
        let mut instances = BTreeMap::new();
        let values = self
            .1
            .as_ref()
            .map(|projection| {
                projection
                    .variables
                    .iter()
                    .filter_map(|(name, value)| Some((name.as_str(), value.number()?)))
                    .collect()
            })
            .unwrap_or_default();
        collect_instances(
            &self.0.parts,
            self.0.definitions(),
            &values,
            &BTreeMap::new(),
            "",
            &mut instances,
        );
        instances
    }
}

fn collect_instances<'a>(
    parts: &'a BTreeMap<String, Part>,
    definitions: &'a BTreeMap<String, Subcircuit>,
    scope: &BTreeMap<&str, f64>,
    clocks: &BTreeMap<String, String>,
    prefix: &str,
    instances: &mut BTreeMap<String, InstanceInfo<'a>>,
) {
    for (id, part) in parts {
        let (Some(name), true) = (
            part.definition.as_deref(),
            part.kind.known() == Some(PartKind::Subcircuit),
        ) else {
            continue;
        };
        let path = format!("{prefix}{id}");
        let Some(definition) = definitions.get(name) else {
            continue;
        };
        let evaluated = part
            .parameters
            .iter()
            .map(|(key, value)| {
                super::variables::evaluate(value, scope)
                    .map(|number| (key.clone(), Value::from(number)))
                    .map_err(|problem| {
                        Error::invalid(&path, problem.message)
                            .at(problem.reason, parameter_path(id, key))
                            .with_expression(problem.detail)
                    })
            })
            .collect::<Result<BTreeMap<_, _>, Error>>()
            .and_then(|overrides| {
                let sources = instance_variables(id, name, definition, &overrides)?;
                variable_values(&sources)
            });
        let mut variables = BTreeMap::new();
        let mut transfer_variables = VariableValues::new();
        let error = match evaluated {
            Ok(values) => {
                for (name, value) in values {
                    if let Some(number) = value.number() {
                        variables.insert(name, number);
                    } else {
                        transfer_variables.insert(name, value);
                    }
                }
                None
            }
            Err(error) => Some(in_instance(error, &path)),
        };
        // An input of the enclosing block already names its PWM from the top.
        let clock_inputs: BTreeMap<_, _> = part
            .clock_inputs
            .iter()
            .map(|(input, reference)| {
                let pwm = match clock_ref::input_name(reference) {
                    Some(outer) => clocks.get(outer).unwrap_or(reference).clone(),
                    None => format!("{prefix}{reference}"),
                };
                (input.clone(), pwm)
            })
            .collect();
        let inner: BTreeMap<&str, f64> = variables
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect();
        if error.is_none() {
            collect_instances(
                &definition.parts,
                definitions,
                &inner,
                &clock_inputs,
                &format!("{path}/"),
                instances,
            );
        }
        instances.insert(
            path,
            InstanceInfo {
                definition: name,
                clock_inputs,
                variables,
                transfer_variables,
                error,
            },
        );
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubcircuitInfo<'a> {
    /// Each port is a terminal of the block, named by the port's part ID.
    pub ports: Vec<PortInfo<'a>>,
    /// PWMs every block of this definition has to name in `clockInputs`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub clock_inputs: BTreeMap<String, ClockInputInfo>,
    /// Variable sources and their default values.
    pub variables: BTreeMap<&'a str, VariableInfo<'a>>,
    /// Also true for a reference inside a definition not placed in main.
    pub has_blocks: bool,
    /// Path IDs of the blocks that use this definition.
    pub used_by: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a SubcircuitSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Error>,
}

#[derive(Debug, Serialize)]
pub struct PortInfo<'a> {
    pub name: &'a str,
    #[serde(rename = "type")]
    pub kind: &'a str,
    pub side: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct VariableInfo<'a> {
    pub source: &'a Value,
    #[serde(flatten)]
    pub value: Option<VariableValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub syntax: Option<Value>,
}

#[derive(Debug, Serialize)]
pub struct InstanceInfo<'a> {
    pub definition: &'a str,
    /// The PWM each clock input follows, by path ID from the top level.
    #[serde(rename = "clockInputs", skip_serializing_if = "BTreeMap::is_empty")]
    pub clock_inputs: BTreeMap<String, String>,
    #[serde(rename = "transferVariables")]
    pub transfer_variables: VariableValues,
    /// Numeric variables of the definition for this block.
    pub variables: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Error>,
}

/// A drawn net and the full path of one open signal port it includes.
type OpenSignalInputs = BTreeMap<String, String>;

/// Open ports and inactive signal drivers keyed by resolved net.
#[derive(Default)]
pub(super) struct ClockInputs {
    pub ports: OpenSignalInputs,
    pub inactive: BTreeMap<String, (String, bool)>,
}

/// How far blocks and part states are resolved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expansion {
    /// Active parts only. Refuse open ports and missing drivers.
    Run,
    /// Active parts only, with unfinished wiring left open.
    Clocks,
    /// Every drawn part, including inactive ones.
    Drawing,
}

/// Replace every block of `circuit` by its definition's body. `outer` is the
/// path of the circuit's own block, empty at the top level.
fn expand(
    circuit: &mut Circuit,
    definitions: &Arc<BTreeMap<String, Subcircuit>>,
    outer: &str,
    expansion: Expansion,
) -> Result<OpenSignalInputs, Error> {
    let mut open_inputs = BTreeMap::new();
    let instances: Vec<_> = circuit
        .expanded_blocks(expansion == Expansion::Drawing)
        .map(|(id, _)| id.clone())
        .collect();
    for id in instances {
        let part = circuit.parts.remove(&id).expect("block part");
        circuit.layout.remove(&id);
        let path = format!("{outer}{id}");
        let mut body = circuit.instance_body(definitions, &id, &path, &part)?;
        let body_inputs = expand(&mut body, definitions, &format!("{path}/"), expansion)?;
        inline(
            circuit,
            &id,
            &InlineNames::Solver {
                prefix: format!("{id}/"),
                path: &path,
                clocks: &part.clock_inputs,
            },
            body,
            &mut open_inputs,
            body_inputs,
            expansion,
        )?;
    }
    Ok(open_inputs)
}

/// A floating port matters only if the final net feeds a consumer. Resolve
/// labels after every block has been inlined, when no proxy port can be
/// mistaken for a consumer or an alternate driver.
fn check_open_signal_inputs(circuit: &Circuit, open_inputs: OpenSignalInputs) -> Result<(), Error> {
    let connections = circuit.connections();
    for (net, port) in open_inputs {
        let Some(net) = connections.resolved_net(&net) else {
            continue;
        };
        if net.undriven_receiver().is_some() {
            return Err(Error::unconnected_signal_input(
                &port,
                &port,
                "a signal output",
            ));
        }
    }
    Ok(())
}

pub(super) enum InlineNames<'a> {
    Solver {
        prefix: String,
        path: &'a str,
        clocks: &'a BTreeMap<String, String>,
    },
    Edit {
        parts: &'a BTreeMap<String, String>,
        nets: &'a BTreeMap<String, String>,
        clocks: &'a BTreeMap<String, String>,
    },
}

impl InlineNames<'_> {
    fn part(&self, id: &str) -> String {
        match self {
            Self::Solver { prefix, .. } => format!("{prefix}{id}"),
            Self::Edit { parts, .. } => parts[id].clone(),
        }
    }

    fn net(&self, id: &str) -> String {
        match self {
            Self::Solver { prefix, .. } => format!("{prefix}{id}"),
            Self::Edit { nets, .. } => nets[id].clone(),
        }
    }

    /// A clock reference of the body, as the sheet around the block sees it.
    fn clock(&self, reference: &str) -> String {
        let (Self::Solver { clocks, .. } | Self::Edit { clocks, .. }) = self;
        match clock_ref::head(reference) {
            Some(id) => clock_ref::with_head(reference, &self.part(id)),
            None => clock_ref::input_name(reference)
                .and_then(|input| clocks.get(input))
                .map_or(reference, String::as_str)
                .to_owned(),
        }
    }

    pub(super) fn terminal(&self, terminal: &str) -> String {
        match self {
            Self::Solver { prefix, .. } => format!("{prefix}{terminal}"),
            Self::Edit { parts, .. } => {
                let (id, pin) = terminal.split_once('.').expect("validated terminal");
                format!("{}.{pin}", parts[id])
            }
        }
    }
}

/// Expand for editing, where an unfinished circuit may have open ports.
pub(super) fn inline_for_edit(
    circuit: &mut Circuit,
    id: &str,
    body: Circuit,
    names: &InlineNames<'_>,
) -> Result<(), Error> {
    inline(
        circuit,
        id,
        names,
        body,
        &mut BTreeMap::new(),
        BTreeMap::new(),
        Expansion::Drawing,
    )
}

/// Put an expanded body in place of block `id`, joining its port nets to the
/// block's nets.
fn inline(
    circuit: &mut Circuit,
    id: &str,
    names: &InlineNames<'_>,
    body: Circuit,
    open_inputs: &mut OpenSignalInputs,
    mut body_inputs: OpenSignalInputs,
    expansion: Expansion,
) -> Result<(), Error> {
    let drawing = expansion == Expansion::Drawing;
    let path = match names {
        InlineNames::Solver { path, .. } => *path,
        InlineNames::Edit { .. } => id,
    };
    let block = format!("{id}.");
    let mut outer = BTreeMap::new();
    for (net, pins) in &mut circuit.nets {
        pins.retain(|terminal| match terminal.strip_prefix(&block) {
            Some(port) => {
                outer.insert(port.to_owned(), net.clone());
                false
            }
            None => true,
        });
    }
    let ports: BTreeMap<_, _> = body
        .parts
        .iter()
        .filter(|(_, part)| {
            is_port(&part.kind)
                && (drawing
                    || part.state.is_none()
                    || part.kind.known() != Some(PartKind::InputPort))
        })
        .map(|(id, part)| (id.clone(), part.kind.known() == Some(PartKind::InputPort)))
        .collect();
    let unconnected: Vec<_> = body
        .parts
        .iter()
        .filter(|(port, part)| {
            !drawing
                && part.kind.known() == Some(PartKind::Port)
                && part.state.is_none()
                && !outer.contains_key(*port)
        })
        .map(|(port, _)| port.clone())
        .collect();
    if expansion == Expansion::Run
        && let Some(first) = unconnected.first()
    {
        let first = format!("{path}.{first}");
        let unconnected: Vec<_> = unconnected
            .iter()
            .map(|port| format!("{path}.{port}"))
            .collect();
        let mut error = Error::invalid(
            &first,
            format!("Unconnected pins: {}", unconnected.join(", ")),
        );
        error.reason = Some("unconnectedTerminal");
        error.related_ids = unconnected;
        return Err(error);
    }
    for (part_id, mut part) in body.parts {
        if is_port(&part.kind) {
            if drawing || part.state.is_none() {
                continue;
            }
            match part.kind.known() {
                // Retain a disabled driver on the side it used to drive until
                // the final graph can identify any remaining consumers.
                Some(PartKind::InputPort) => {}
                Some(PartKind::OutputPort) => {
                    let Some(net) = outer.remove(&part_id) else {
                        continue;
                    };
                    part.change_kind(PartKind::InputPort);
                    circuit
                        .nets
                        .get_mut(&net)
                        .expect("port net")
                        .push(format!("{}.p", names.part(&part_id)));
                }
                _ => {
                    outer.remove(&part_id);
                    continue;
                }
            }
        }
        part.change_clock_references(|reference| Some(names.clock(reference)));
        circuit.parts.insert(names.part(&part_id), part);
    }
    for (part_id, program) in body.math_programs {
        circuit.math_programs.insert(names.part(&part_id), program);
    }
    // Outer nets joined through one inner net become one net with the first ID.
    let mut merged = BTreeMap::<String, String>::new();
    let resolve = |merged: &BTreeMap<String, String>, mut net: String| {
        while let Some(next) = merged.get(&net) {
            net.clone_from(next);
        }
        net
    };
    for (net, pins) in body.nets {
        // A run refuses the open port. Leave the terminals behind it open too.
        if pins.iter().any(|pin| {
            pin.split_once('.')
                .is_some_and(|(part, _)| unconnected.iter().any(|port| port == part))
        }) {
            continue;
        }
        let mut open = body_inputs.remove(&net);
        let mut targets = BTreeSet::new();
        let mut terminals = Vec::new();
        for pin in &pins {
            let (part, _) = pin.split_once('.').expect("validated terminal");
            match ports.get(part) {
                Some(&input) => {
                    if let Some(outer_net) = outer.get(part) {
                        targets.insert(resolve(&merged, outer_net.clone()));
                    } else if !drawing && input {
                        open.get_or_insert_with(|| format!("{path}.{part}"));
                    }
                }
                None => terminals.push(names.terminal(pin)),
            }
        }
        if targets.is_empty() && terminals.is_empty() {
            continue;
        }
        let target = targets.pop_first().unwrap_or_else(|| names.net(&net));
        if let Some(port) = open {
            open_inputs.entry(target.clone()).or_insert(port);
        }
        for other in targets {
            let moved = circuit.nets.remove(&other).unwrap_or_default();
            circuit
                .nets
                .entry(target.clone())
                .or_default()
                .extend(moved);
            if let Some(port) = open_inputs.remove(&other) {
                open_inputs.entry(target.clone()).or_insert(port);
            }
            merged.insert(other, target.clone());
        }
        circuit.nets.entry(target).or_default().extend(terminals);
    }
    circuit.nets.retain(|net, pins| {
        !pins.is_empty()
            || (matches!(names, InlineNames::Edit { .. }) && !outer.values().any(|id| id == net))
    });
    Ok(())
}
