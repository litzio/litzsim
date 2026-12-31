use super::routes;
use super::{Circuit, Document, Error, LayoutTransform, MirrorAxis, Placement, copy, next_id};
use crate::circuit::PartKind;
use crate::circuit::clock_ref;
use crate::circuit::connections::label_name;
use crate::circuit::subcircuit::{
    Block, InlineNames, Subcircuit, definition_path, in_definition, inline_for_edit,
    instance_variables, is_port,
};
use crate::circuit::{Mirror, Point, expression::Expression, math_block};
use crate::circuit::{PORT_SIDES, Part, identifier, variables};
use crate::layout::{self, Rect, Wires};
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

#[derive(Debug)]
pub struct SubcircuitExport {
    pub document: Document,
    /// An external PWM was required to place the block.
    pub definition_only: bool,
    pub omitted_parameters: bool,
}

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

    fn export_settings(&self) -> Self {
        let mut target = Document::new();
        target.0.simulation = self.0.simulation.clone();
        let intervals = self
            .0
            .interval_formulas()
            .map(|(key, _)| format!("/simulation/{key}"));
        let needed = self.0.references().dependencies(intervals);
        target.0.variables = self
            .0
            .variables
            .iter()
            .filter(|(key, _)| needed.contains(*key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        target
    }

    fn definition_copy(&self, name: &str) -> Result<Self, Error> {
        let mut target = self.export_settings();
        target.0.subcircuits = self.subcircuit_bundle(name)?.0;
        for body in target.0.subcircuits.values_mut() {
            body.source = None;
        }
        // Also validate the file without a block before it can be published.
        Document::from_bytes(&target.to_bytes())
    }

    /// Build a standalone copy. No history or file metadata from the caller is changed.
    pub fn export_subcircuit(
        &self,
        name: &str,
        block: Option<&str>,
        scope: Option<&str>,
    ) -> Result<SubcircuitExport, Error> {
        let mut target;
        let add = || super::Operation::Add {
            kind: "subcircuit".into(),
            definition: Some(name.into()),
            grid: Some([0, 0]),
            inputs: None,
            clock_inputs: BTreeMap::new(),
        };
        let mut overrides = None;
        let operation = if let Some(id) = block {
            target = self.export_settings();
            let body = scope.map(|name| self.scoped(name)).transpose()?;
            let sheet = body.as_ref().unwrap_or(self);
            let part = sheet.0.require_part(id)?;

            if part.definition.as_deref() != Some(name) {
                return Err(Error::invalid(
                    id,
                    "Expected a block of the selected definition",
                ));
            }
            if !part.parameters.is_empty() {
                overrides = Some(sheet.numeric().0.require_part(id)?.parameters.clone());
            }
            let fragment = copy(sheet, &[id.to_owned()])?;
            // A local name can shadow a file variable in the simulation settings.
            // Keep the block expression intact and rename the file variable and its uses.
            if scope.is_some() {
                for key in fragment.variables.keys() {
                    if target.0.variables.contains_key(key) {
                        let free = (1..)
                            .map(|i| format!("sim_{key}_{i}"))
                            .find(|s| {
                                !target.0.variables.contains_key(s)
                                    && !fragment.variables.contains_key(s)
                            })
                            .expect("finite variable names");
                        target.0.rename_variable(key, &free)?;
                    }
                }
            }
            super::Operation::Paste {
                fragment,
                grid: Some([0, 0]),
                clocks: BTreeMap::new(),
                document_id: None,
            }
        } else {
            target = self.definition_copy(name)?;
            add()
        };
        target.refresh_projection()?;
        match super::apply(&target, &target.revision(), &[operation]) {
            Ok(result) => Ok(SubcircuitExport {
                document: result.document,
                definition_only: false,
                omitted_parameters: false,
            }),
            Err(error)
                if matches!(
                    (block, error.reason),
                    (Some(_), Some("clockPasteTarget")) | (None, Some("missingClockInput"))
                ) =>
            {
                let document = self.definition_copy(name)?;
                // Missing clocks stop an edit before it checks nested instance values.
                // Check the default block that will be placed, and any omitted overrides,
                // without requiring a clock assignment on the temporary top-level block.
                let mut trial = document.0.clone();
                trial.apply(&add())?;
                trial.validate_definitions(false)?;
                let omitted_parameters = overrides.is_some();
                if let Some(values) = overrides {
                    trial
                        .parts
                        .values_mut()
                        .next()
                        .expect("added block")
                        .parameters = values;
                    trial.validate_definitions(false)?;
                }
                Ok(SubcircuitExport {
                    document,
                    definition_only: true,
                    omitted_parameters,
                })
            }
            Err(error) => Err(error),
        }
    }

    /// Only definitions whose existing bodies will actually be replaced.
    pub fn replaced_definitions(&self, bundle: &SubcircuitBundle) -> Result<Vec<String>, Error> {
        let mut changed = Vec::new();
        for (name, body) in &bundle.0 {
            if let Some(existing) = self.0.subcircuits.get(name) {
                let mut incoming = body.clone();
                incoming.prepare_import()?;
                if !existing.matches_import(&incoming) {
                    changed.push(name.clone());
                }
            }
        }
        Ok(changed)
    }

    /// A first placement takes explicit overrides, evaluated in the source file.
    pub fn first_block_parameters(
        &self,
        source: &Document,
        name: &str,
    ) -> Option<BTreeMap<String, serde_json::Value>> {
        if source.0.parts.len() != 1 {
            return None;
        }
        let (id, part) = source.0.parts.first_key_value()?;
        if part.definition.as_deref() != Some(name) || part.parameters.is_empty() {
            return None;
        }
        // The numeric projection also contains defaults. Only the original keys
        // should continue overriding the definition after a future reimport.
        let mut values = source.numeric().0.parts[id].parameters.clone();
        values.retain(|key, _| part.parameters.contains_key(key));
        Some(values)
    }

    pub fn subcircuit_source(&self, name: &str) -> Result<Option<&SubcircuitSource>, Error> {
        Ok(self.0.require_definition(name)?.source.as_ref())
    }

    pub(super) fn create_subcircuit(&mut self, ids: &[String], name: &str) -> Result<Fold, Error> {
        if !identifier(name) || self.0.definitions().contains_key(name) {
            let mut error = Error::invalid(name, "Expected an unused subcircuit definition name");
            error.reason = Some("invalidSubcircuitName");
            return Err(error);
        }
        let fragment = copy(self, ids)?;
        let selected = |id: &str| fragment.parts.contains_key(id);
        let inside = |pin: &str| selected(pin.split_once('.').expect("terminal").0);
        for (id, part) in &self.0.parts {
            if selected(id) && is_port(&part.kind) {
                let mut error = Error::invalid(
                    id,
                    "Keep the enclosing definition's ports outside the selection",
                );
                error.reason = Some("enclosingSubcircuitPort");
                return Err(error);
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
        let clock_inputs = clock_ref::take_outside(&mut inner.parts);
        let references = inner.references();
        let mut outer_variables = BTreeMap::new();
        let defaults = variables::variable_values(&self.0.variables)?;
        let mut pending: Vec<&str> = defaults
            .keys()
            .filter(|key| references.uses(key).next().is_some())
            .map(String::as_str)
            .collect();
        while let Some(key) = pending.pop() {
            if inner.variables.contains_key(key) {
                continue;
            }
            if let Some(value) = defaults[key].number() {
                let mut source = value.into();
                variables::normalize_variable_source(&mut source);
                inner.variables.insert(key.to_owned(), source);
                outer_variables.insert(key.to_owned(), key.into());
            } else {
                // A block cannot override an s-expression. Move its text and
                // the variables it names, so each block recomputes it from
                // the numeric values linked to the variables outside.
                let source = &self.0.variables[key];
                let text = source.as_str().expect("s-expression source");
                let expression = Expression::parse(text, true).expect("validated expression");
                pending.extend(
                    expression
                        .names()
                        .filter(|name| defaults.contains_key(*name)),
                );
                inner.variables.insert(key.to_owned(), source.clone());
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
            // Nets iterate in ID order. Keep the public port name, but land
            // both ends on the first fixed file net that actually crosses.
            if !local.is_empty() && !external.is_empty() && self.0.routes.contains_key(net) {
                cut.fixed.get_or_insert(net);
            }
            if !local.is_empty() {
                cut.inner.get_or_insert(net);
                inner.nets.insert(net.clone(), local);
            }
            if !external.is_empty() {
                cut.outer.get_or_insert(net);
                outer_nets.insert(net.clone(), external);
            }
        }
        // Labels on the other side of the cut may have been all that joined
        // some of these file nets. Join them again before adding the port.
        let mut outer = Document::new().0;
        outer.nets = outer_nets;
        outer.parts = self
            .0
            .parts
            .iter()
            .filter(|(id, _)| !selected(id))
            .map(|(id, part)| (id.clone(), part.clone()))
            .collect();
        outer.bends = self.0.bends.as_ref().map(|bends| {
            bends
                .iter()
                .filter(|(pin, _)| !inside(pin))
                .map(|(pin, bend)| (pin.clone(), bend.clone()))
                .collect()
        });
        let mut joined = Vec::new();
        let mut join = |sheet: &mut _, inside| {
            join_cuts(&self.0, &connections, &cuts, sheet, inside, &mut joined)
        };
        let inner_ends = join(&mut inner, true)?;
        let outer_ends = join(&mut outer, false)?;
        let (mut outer_nets, outer_bends) = (outer.nets, outer.bends);
        // Copy before collision renames so those update the tree keys too.
        for (net, tree) in &self.0.routes {
            if let Some(pins) = inner.nets.get(net) {
                let mut tree = tree.clone();
                tree.pins.retain(|p, _| pins.contains(p));
                inner.routes.insert(net.clone(), tree);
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
        // Only selected parts survive in the body. A new port can reuse
        // a part ID, even one that already had a terminal called p.
        let mut selected_names = BTreeMap::new();
        if !self.0.routes.is_empty() {
            selected_names.extend(ids.iter().map(|id| (id.clone(), id.clone())));
        }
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
            for pin in joined
                .iter_mut()
                .filter(|join| join.inside)
                .flat_map(|join| &mut join.pins)
            {
                if let Some((part, terminal)) = pin.split_once('.')
                    && part == id
                {
                    *pin = format!("{replacement}.{terminal}");
                }
            }
            selected_names.insert(id.clone(), replacement);
        }
        // Keep new ports outside the selected symbols, each on the row or
        // column of the selected terminal nearest to its side.
        let inner_pins = crate::circuit::pin_positions(&inner.parts, &inner.layout);
        let outer_pins = crate::circuit::pin_positions(&self.0.parts, &self.0.layout);
        // A selection without a crossing net gets no port, and one without
        // terminals, such as a block that has none, has no extent to measure.
        let mut extent = None;
        let mut occupied = Vec::new();
        for (resolved, cut) in cuts {
            let Some((_, external)) = cut.inner.zip(cut.outer) else {
                continue;
            };
            let (local, outside) = (inner_ends[resolved], outer_ends[resolved]);
            let extent = extent.get_or_insert_with(|| Extent::of(&inner, &inner_pins));
            let net = &connections.nets[resolved];
            let selected_pins = || inner.nets[local].iter().map(|pin| inner_pins[pin]);
            let (kind, side) = if net.flow.is_signal() {
                if net.flow.output.is_some_and(inside) {
                    (PartKind::OutputPort, 1)
                } else {
                    (PartKind::InputPort, 0)
                }
            } else {
                let targets = outer_nets[outside].iter().map(|pin| outer_pins[pin]);
                (PartKind::Port, extent.facing(targets, selected_pins()))
            };
            let range = || Error::invalid(external, "Port outside the grid range");
            let anchor = inner.nets[local]
                .iter()
                .min_by_key(|pin| {
                    let [x, y] = inner_pins[*pin];
                    match side {
                        0 => (x, y),
                        1 => (-x, y),
                        2 => (y, x),
                        _ => (-y, x),
                    }
                })
                .expect("crossing net has a selected terminal");
            // A wire enters a terminal along its lead, which leaves the
            // symbol through the nearest edge of its box. When the lead runs
            // along the port's side, come in one cell beyond the terminal.
            let pin = inner_pins[anchor];
            let id = anchor.split_once('.').expect("terminal").0;
            let owner = inner.layout[id];
            let drawn = layout::symbol_box(id, &inner.parts[id], owner);
            let gap = |axis: usize| {
                let at = pin[axis] * layout::GRID_PITCH;
                [at - drawn.min[axis], drawn.max[axis] - at]
            };
            let nearest = [0, 1].map(|axis| gap(axis).into_iter().min().expect("two edges"));
            let mut lead = [pin[0] - i64::from(owner.x), pin[1] - i64::from(owner.y)];
            if nearest[0] != nearest[1] {
                let axis = usize::from(nearest[1] < nearest[0]);
                let [before, after] = gap(axis);
                lead[axis] = if before < after { -1 } else { 1 };
                lead[1 - axis] = 0;
            } else if lead[0] != 0 && lead[1] != 0 {
                lead[usize::from(owner.rotation.unwrap_or_default() % 180 == 0)] = 0;
            }
            let axis = usize::from(side < 2);
            let across = extent.clear[side];
            let preferred = pin[axis] + lead[axis].signum();
            // Prefer a place whose straight run to the terminal crosses no
            // other selected symbol and no other net's terminal. Ports on one
            // side stay two cells apart, clear of each other's outline.
            let run = |along: i64| {
                let mut ends = [[along; 2]; 2];
                ends[0][1 - axis] = i64::from(across) + if side % 2 == 0 { 1 } else { -1 };
                ends[1][1 - axis] = pin[1 - axis];
                ends
            };
            let scene = |at: [i64; 2]| at.map(|n| n * layout::GRID_PITCH);
            let clear = |along: i64| {
                let [from, to] = run(along);
                let wire = Rect::between(scene(from), scene(to));
                let grid = Rect::between(from, to);
                extent.boxes.iter().all(|drawn| {
                    wire.intersection(*drawn)
                        .is_none_or(|touch| touch.min == scene(pin) && touch.max == scene(pin))
                }) && inner_pins.iter().all(|(other, at)| {
                    inner.nets[local].contains(other)
                        || grid.intersection(Rect::point(*at)).is_none()
                })
            };
            let free = |along: i64| {
                occupied.iter().all(|&(other, taken): &(usize, i64)| {
                    other != side || (taken - along).abs() >= 2
                })
            };
            let along = [preferred, pin[axis]]
                .into_iter()
                .chain((1..=4).flat_map(|step| [preferred + step, preferred - step]))
                .find(|&along| free(along) && clear(along))
                .or_else(|| {
                    (0..)
                        .map(|step| preferred + 2 * step)
                        .find(|&along| free(along))
                })
                .expect("a free place");
            occupied.push((side, along));
            let along = i32::try_from(along).map_err(|_| range())?;
            let part = Part {
                kind: kind.into(),
                definition: None,
                parameters: BTreeMap::from([("side".into(), PORT_SIDES[side].into())]),
                record: Default::default(),
                show_name: None,
                show_value: None,
                state: None,
                block: None,
                clock_inputs: BTreeMap::new(),
            };
            inner.layout.insert(
                external.to_owned(),
                Placement {
                    x: if side < 2 { across } else { along },
                    y: if side < 2 { along } else { across },
                    // An electrical port's lead points right; turn it inward.
                    rotation: (kind == PartKind::Port)
                        .then_some([0, 180, 90, 270][side])
                        .filter(|&turn| turn != 0),
                    mirror: None,
                },
            );
            inner.parts.insert(external.to_owned(), part);
            inner
                .nets
                .get_mut(local)
                .expect("inner net")
                .push(format!("{external}.p"));
            outer_nets
                .get_mut(outside)
                .expect("outer net")
                .push(format!("{block}.{external}"));
        }
        let definition = Subcircuit {
            source: None,
            variables: inner.variables,
            parts: inner.parts,
            nets: inner.nets,
            layout: inner.layout,
            routes: inner.routes,
            bends: inner.bends.filter(|bends| !bends.is_empty()),
        };
        let circuit = &mut self.0;
        circuit
            .definitions_mut()
            .insert(name.to_owned(), definition);
        let geometry = circuit.block(name)?;
        circuit.parts.retain(|id, _| !selected(id));
        circuit.layout.retain(|id, _| !selected(id));
        circuit.bends = outer_bends;
        circuit.nets = outer_nets;
        // Parts left outside follow a PWM that moved by its path in the block.
        for part in circuit.parts.values_mut() {
            part.change_clock_references(|reference| {
                let head = clock_ref::head(reference).filter(|head| selected(head))?;
                let inner = selected_names.get(head).map_or(head, String::as_str);
                Some(format!(
                    "{block}/{}",
                    clock_ref::with_head(reference, inner)
                ))
            });
        }
        circuit.layout.insert(block.clone(), center);
        circuit.parts.insert(
            block.clone(),
            Part {
                kind: PartKind::Subcircuit.into(),
                definition: Some(name.into()),
                parameters: outer_variables,
                record: Default::default(),
                show_name: None,
                show_value: None,
                state: None,
                block: Some(geometry),
                clock_inputs,
            },
        );
        let (home, spots) = clear_spots(circuit, &block);
        if let Some(at) = spots.first() {
            circuit.layout.insert(block.clone(), *at);
        }
        Ok(Fold {
            selected_names,
            block,
            home,
            spots,
            joined,
        })
    }

    /// Refuse a fold that leaves a joined net's wire undrawn: the connection
    /// would hold only in the file.
    pub(super) fn check_joined(&self, name: &str, fold: Fold) -> Result<(), Error> {
        if fold.joined.is_empty() {
            return Ok(());
        }
        let body = self.scoped(name)?;
        let (inner, outer) = (layout::layout(&body)?, layout::layout(self)?);
        let (inner, outer) = (inner.pin_components(), outer.pin_components());
        for join in fold.joined {
            let (drawn, port) = if join.inside {
                (&inner, format!("{}.p", join.port))
            } else {
                (&outer, format!("{}.{}", fold.block, join.port))
            };
            let mut pins = join.pins.iter().map(String::as_str);
            if pins.any(|pin| drawn[pin] != drawn[port.as_str()]) {
                return Err(join.refusal);
            }
        }
        Ok(())
    }

    /// Without fixed wires nothing has to be rebuilt. Keep the port distance
    /// and the block position whose drawings add the fewest diagnostics, the
    /// earlier candidate first.
    pub(super) fn settle_fold(
        &mut self,
        before: &Document,
        name: &str,
        fold: &Fold,
    ) -> Result<(), Error> {
        let ports = fold_ports(self.0.require_definition(name)?);
        let mut least = None;
        for offset in [0, 2, 4] {
            let mut body = self.0.require_definition(name)?.clone();
            widen(&mut body, &ports, offset);
            let mut candidate = self.clone();
            candidate.0.definitions_mut().insert(name.into(), body);
            let issues = layout::layout(&candidate.scoped(name)?)?.issues.len();
            if least.as_ref().is_none_or(|(fewest, _)| issues < *fewest) {
                least = Some((issues, candidate));
            }
            if issues == 0 {
                break;
            }
        }
        *self = least.expect("at least one port distance").1;
        self.0.refresh_blocks();

        let mut known = None;
        let mut least = None;
        for &spot in fold.home.iter().chain(&fold.spots) {
            self.0.layout.insert(fold.block.clone(), spot);
            let added = added_issues(self, before, &mut known)?;
            if least.is_none_or(|(fewest, _)| added < fewest) {
                least = Some((added, spot));
            }
            if added == 0 {
                break;
            }
        }
        if let Some((_, spot)) = least {
            self.0.layout.insert(fold.block.clone(), spot);
        }
        Ok(())
    }

    pub(super) fn route_fold(
        &mut self,
        before: &Document,
        name: &str,
        fold: &Fold,
        yielded: &mut routes::Yielded,
    ) -> Result<(BTreeSet<String>, BTreeSet<String>), Error> {
        let selected_names = &fold.selected_names;
        let ports = fold_ports(self.0.require_definition(name)?);
        // Try moving the ports farther out before changing their order.
        // Swapping neighbors also changes the corresponding block pins.
        let wider = [0, 2, 4].into_iter().map(|offset| (offset, None));
        let swaps = ports
            .windows(2)
            .filter(|p| p[0].0 == p[1].0)
            .map(|p| (2, Some(p)));
        let mut first_error = None;
        let mut known = None;
        // Only accept automatic failures at the original placement after
        // exhausting all placements with and without fixed wire release.
        use routes::Routing;
        for (allow, fallback) in [(false, false), (true, false), (true, true)] {
            let route = |sheet: &mut Document, edit, log: &mut routes::Yielded| {
                let mut pins = BTreeSet::new();
                routes::route_edit(
                    before,
                    sheet,
                    edit,
                    if fallback {
                        Routing::Yield(log)
                    } else if allow {
                        Routing::Connected(log)
                    } else {
                        Routing::Strict
                    },
                    &mut pins,
                    |sheet, pins, skip| routes::rebuild(sheet, Vec::new(), pins, skip),
                    |e, _| e,
                )?;
                Ok(pins)
            };
            let mut inner_error = None;
            let mut outer_error = None;
            for (offset, swap) in wider.clone().chain(swaps.clone()) {
                if fallback && (offset != 0 || swap.is_some()) {
                    break;
                }
                let mut trial = routes::Yielded::default();
                // Widening only moves inner ports. Once the outside failed,
                // only a change of pin order can produce a different block.
                if swap.is_none() && outer_error.is_some() {
                    continue;
                }
                let mut candidate = self.clone();
                let def = candidate.0.definitions_mut().get_mut(name).unwrap();
                widen(def, &ports, offset);
                if let Some(pair) = swap {
                    for (port, other) in [(&pair[0], &pair[1]), (&pair[1], &pair[0])] {
                        let at = def.layout.get_mut(&port.2).unwrap();
                        *(if port.0 < 2 { &mut at.y } else { &mut at.x }) = other.1;
                    }
                }
                candidate.0.refresh_blocks();
                let mut body = candidate.scoped(name)?;
                let (error, slot) = match route(
                    &mut body,
                    routes::RouteEdit::Selection(selected_names),
                    &mut trial,
                ) {
                    Err(e) => (in_definition(e, name), &mut inner_error),
                    Ok(inside) => {
                        candidate.0.definitions_mut().get_mut(name).unwrap().routes = body.0.routes;
                        // The same ports give the same block, so only its
                        // position is left to try, and only while no fixed
                        // wire has to give way. Each other port order keeps
                        // the nearest position with room.
                        let mut places = Vec::new();
                        if offset == 0 && swap.is_none() && !allow {
                            places.extend(fold.home.iter().chain(&fold.spots));
                        }
                        if places.is_empty() {
                            places.push(candidate.0.layout[&fold.block]);
                        }
                        let several = places.len() > 1;
                        let mut failure = None;
                        let mut routed = None;
                        for spot in places {
                            let mut moved = candidate.clone();
                            moved.0.layout.insert(fold.block.clone(), spot);
                            match route(&mut moved, routes::RouteEdit::Other, &mut trial) {
                                // With other positions left, one whose drawing
                                // gains a diagnostic waits for a clean one.
                                Ok(outside) => {
                                    if several && added_issues(&moved, before, &mut known)? > 0 {
                                        routed.get_or_insert((moved, outside));
                                        continue;
                                    }
                                    routed = Some((moved, outside));
                                    break;
                                }
                                Err(e) => {
                                    let routing =
                                        matches!(e.reason, Some("routeFailed" | "routeConflict"));
                                    failure.get_or_insert(e);
                                    if !routing {
                                        break;
                                    }
                                }
                            }
                        }
                        if let Some((mut moved, outside)) = routed {
                            moved.keep_cut_paths(name, fold, self);
                            yielded.extend(trial);
                            *self = moved;
                            return Ok((inside, outside));
                        }
                        (failure.expect("the preferred position"), &mut outer_error)
                    }
                };
                if !matches!(error.reason, Some("routeFailed" | "routeConflict")) {
                    return Err(error);
                }
                slot.get_or_insert(error);
            }
            // Prefer the blocker left after the inner drawing was repaired.
            first_error.get_or_insert_with(|| {
                outer_error.or(inner_error).expect("at least one candidate")
            });
        }
        Err(first_error.unwrap())
    }
}

impl Document {
    // Probe without automatic release: a blocked restored leg should
    // first get the ordinary branch repair at the block.
    fn can_restore_paths(mut self, pieces: &[Wires]) -> bool {
        let result = routes::rebuild(
            &mut self,
            pieces.to_vec(),
            &mut BTreeSet::new(),
            &BTreeSet::new(),
        );
        result.is_ok() && layout::layout(&self).is_ok_and(|drawing| drawing.issues.is_empty())
    }

    // Use the former outside terminal as the definition port. This leaves
    // the cut path (including its turns) in an ordinary, complete tree.
    // Keep the already routed placement if the tag would obstruct the sheet.
    fn keep_cut_paths(&mut self, name: &str, fold: &Fold, original: &Document) {
        let Ok(mut body) = self.scoped(name) else {
            return;
        };
        let source = original
            .0
            .require_definition(name)
            .expect("folded definition");
        let prefix = format!("{}.", fold.block);
        for (net, partial) in &source.routes {
            let Some(outer) = self.0.routes.get(net) else {
                continue;
            };
            let Some(inner) = body.0.routes.get(net) else {
                continue;
            };
            let Some(port) = outer.pins.keys().find_map(|p| p.strip_prefix(&prefix)) else {
                continue;
            };
            let port = port.to_owned();
            let pin = format!("{port}.p");
            if !inner.pins.contains_key(&pin) || partial.pins.len() + 1 != inner.pins.len() {
                continue;
            }
            let part = &body.0.parts[&port];
            let Some((point, wires)) = cut_path(net, partial, outer, &prefix, &pin) else {
                continue;
            };
            let offset = part.pins()[0].1;
            for rotation in [None, Some(180), Some(90), Some(270)] {
                let mut at = Placement {
                    rotation,
                    ..Default::default()
                };
                let [dx, dy] = at.orient(offset);
                let (Ok(x), Ok(y)) = (
                    i32::try_from(point[0] - i64::from(dx)),
                    i32::try_from(point[1] - i64::from(dy)),
                ) else {
                    continue;
                };
                at.x = x;
                at.y = y;
                let mut trial = body.clone();
                trial.0.layout.insert(port.clone(), at);
                let positions = crate::circuit::pin_positions(&trial.0.parts, &trial.0.layout);
                let Ok(Some(tree)) = wires.clone().finish(net, &trial.0.nets[net], &positions)
                else {
                    continue;
                };
                trial.0.routes.insert(net.clone(), tree);
                if trial.refresh_projection().is_err()
                    || !layout::layout(&trial).is_ok_and(|l| l.issues.is_empty())
                {
                    continue;
                }
                let def = self.0.definitions_mut().get_mut(name).unwrap();
                let mut next = def.clone();
                next.layout = trial.0.layout.clone();
                // Block::new also uses the other coordinate to break ties
                // on a side. The outside routes already reference these pins.
                if Block::new(name, &next) != Block::new(name, def) {
                    continue;
                }
                next.routes = trial.0.routes.clone();
                *def = next;
                body = trial;
                break;
            }
        }
    }
}

// Keep a path only if it and the surviving outside tree exactly reproduce
// the original. A cut through several branches may need more than one port.
fn cut_path(
    net: &str,
    partial: &layout::RouteTree,
    outer: &layout::RouteTree,
    prefix: &str,
    pin: &str,
) -> Option<([i64; 2], Wires)> {
    let mut outside = Wires::from(outer);
    outside.pins.retain(|p, _| !p.starts_with(prefix));
    outside.prune();
    for (other, &j) in &outer.pins {
        if other.starts_with(prefix) {
            continue;
        }
        let point = outer.points[j];
        let Some(k) = partial.points.iter().position(|&p| p == point) else {
            continue;
        };
        let mut path = partial.clone();
        path.pins.insert(pin.to_owned(), k);
        let mut wires = Wires::from(&path);
        wires.prune();
        let mut joined = wires.clone();
        joined.pins.remove(pin);
        joined.pins.extend(outside.pins.clone());
        joined.edges.extend_from_slice(&outside.edges);
        let pins: Vec<_> = joined.pins.keys().cloned().collect();
        let positions = joined
            .pins
            .iter()
            .map(|(p, at)| (p.clone(), at.map(|v| v / layout::GRID_PITCH)))
            .collect();
        if let Ok(Some(tree)) = joined.finish(net, &pins, &positions)
            && tree.points == partial.points
            && tree.edges == partial.edges
        {
            return Some((point, wires));
        }
    }
    None
}

#[test]
fn fixed_cut_path_rejects_a_valid_tree_with_a_changed_outer_leg() {
    // A.p was selected. B.p is still a possible splice, but the outside
    // path from B.p to C.p no longer matches the original straight rail.
    let partial = layout::RouteTree {
        points: vec![[0, 0], [3, 0], [6, 0]],
        edges: vec![[0, 1], [1, 2]],
        pins: BTreeMap::from([("A.p".into(), 0)]),
    };
    let outside = layout::RouteTree {
        points: vec![[2, 0], [3, 0], [3, 2], [6, 2], [6, 0]],
        edges: vec![[0, 1], [1, 2], [2, 3], [3, 4]],
        pins: BTreeMap::from([("X1.rail".into(), 0), ("B.p".into(), 1), ("C.p".into(), 4)]),
    };
    assert!(cut_path("rail", &partial, &outside, "X1.", "rail.p").is_none());
}

/// A definition's ports as (side, place along that side, ID) for trying
/// neighboring swaps. Only Block::new determines actual terminal order.
fn fold_ports(body: &Subcircuit) -> Vec<(usize, i32, String)> {
    let mut ports: Vec<_> = body
        .parts
        .iter()
        .filter(|(_, part)| is_port(&part.kind))
        .map(|(id, part)| {
            let side = PORT_SIDES
                .iter()
                .position(|side| part.parameters["side"] == *side)
                .expect("validated side");
            let at = body.layout[id];
            (side, if side < 2 { at.y } else { at.x }, id.clone())
        })
        .collect();
    ports.sort();
    ports
}

/// Move every port `offset` cells farther out from the body.
fn widen(body: &mut Subcircuit, ports: &[(usize, i32, String)], offset: i32) {
    for (side, _, id) in ports {
        let at = body.layout.get_mut(id).unwrap();
        let across = if *side < 2 { &mut at.x } else { &mut at.y };
        *across = across.saturating_add(if side % 2 == 1 { offset } else { -offset });
    }
}

/// A selection just folded into a block, before its drawings are checked.
#[derive(Default)]
pub(super) struct Fold {
    /// Selected part IDs and their IDs inside the definition, with fixed wires.
    pub(super) selected_names: BTreeMap<String, String>,
    pub(super) block: String,
    /// Where the selection was, while nothing is under the block there but
    /// it lacks room around it.
    pub(super) home: Option<Placement>,
    /// Candidate positions with room around the block, the nearest first.
    pub(super) spots: Vec<Placement>,
    joined: Vec<Join>,
}

/// A file net moved into the net at its label group's port.
struct Join {
    inside: bool,
    port: String,
    /// Its terminals, under their names on that side after the fold.
    pins: Vec<String>,
    /// The error when no wire reaches them.
    refusal: Error,
}

#[derive(Default)]
struct Cut<'a> {
    inner: Option<&'a str>,
    outer: Option<&'a str>,
    fixed: Option<&'a str>,
}

/// Join each cut label group into one net on this side of the cut, as the wire
/// to its single port, and return the file net that takes the port. File nets
/// that labels on this side still join stay apart. Two fixed trees cannot
/// become one without changing a wire the user drew, so those are refused.
fn join_cuts<'a>(
    original: &'a Circuit,
    before: &crate::circuit::connections::Connections<'a>,
    cuts: &BTreeMap<&'a str, Cut<'a>>,
    sheet: &mut Circuit,
    inside: bool,
    joined: &mut Vec<Join>,
) -> Result<BTreeMap<&'a str, &'a str>, Error> {
    // The pieces of each group: file nets that this side already joins.
    let mut groups = BTreeMap::<&str, BTreeMap<String, Vec<&str>>>::new();
    let after = sheet.connections();
    for (net, pins) in &original.nets {
        let Some(piece) = after.resolved_id(net).filter(|_| !pins.is_empty()) else {
            continue;
        };
        let group = before.resolved_id(net).expect("original file net");
        let cut = &cuts[group];
        if cut.inner.is_some() && cut.outer.is_some() {
            let pieces = groups.entry(group).or_default();
            pieces.entry(piece.to_owned()).or_default().push(net);
        }
    }
    let fixed = |net: &str| original.routes.contains_key(net);
    let mut ends = BTreeMap::new();
    for (group, pieces) in groups {
        let cut = &cuts[group];
        let first = if inside { cut.inner } else { cut.outer };
        // Automatic wires can come to a piece that is fixed throughout.
        let whole = pieces
            .values()
            .find(|nets| pieces.len() > 1 && nets.iter().all(|net| fixed(net)));
        let end = cut
            .fixed
            .or(whole.map(|nets| nets[0]))
            .or(first)
            .expect("crossing file net");
        ends.insert(group, end);
        for nets in pieces.values().filter(|nets| !nets.contains(&end)) {
            let automatic = nets.iter().copied().find(|net| !fixed(net));
            let net = automatic.unwrap_or(nets[0]);
            let port = cut.outer.expect("crossing file net");
            let pins = &sheet.nets[net];
            let mut refusal = Error::invalid(
                net,
                format!(
                    "Folding net {net} would disconnect {} from label group {group} at port {port}",
                    pins.join(", ")
                ),
            )
            .at(
                "subcircuitLabelSplit",
                format!("/nets/{}", variables::pointer_token(net)),
            );
            refusal.related_ids = pins.clone();
            refusal = before.nets[group].describe_labels(refusal, false);
            refusal
                .message
                .push_str(". Select the matching labels or parts in the same group together.");
            if automatic.is_none() {
                return Err(refusal);
            }
            let pins = sheet.nets.remove(net).expect("file net on this side");
            joined.push(Join {
                inside,
                port: port.to_owned(),
                pins: pins.clone(),
                refusal,
            });
            // A net has either a fixed tree or bends.
            if fixed(end)
                && let Some(bends) = &mut sheet.bends
            {
                bends.retain(|pin, _| !pins.contains(pin));
            }
            sheet.nets.get_mut(end).expect("end").extend(pins);
        }
    }
    Ok(ends)
}

/// The selection as its new ports see it, in grid units.
struct Extent {
    /// The box around the selected terminals.
    pins: [[i64; 2]; 2],
    /// Where a port on each side clears the selected symbols: the column of
    /// a left or right port and the row of a top or bottom one.
    clear: [i32; 4],
    /// The selected symbols' boxes in scene units.
    boxes: Vec<Rect>,
}

impl Extent {
    /// `pins` holds a terminal: a crossing net has one in the selection.
    fn of(body: &Circuit, pins: &BTreeMap<String, [i64; 2]>) -> Self {
        let span = |axis: usize| {
            let values = pins.values().map(|at| at[axis]);
            [values.clone().min(), values.max()].map(|end| end.expect("a selected terminal"))
        };
        let ([left, right], [top, bottom]) = (span(0), span(1));
        let pitch = layout::GRID_PITCH;
        let mut clear = [i32::MAX, i32::MIN, i32::MAX, i32::MIN];
        let mut boxes = Vec::new();
        for (id, part) in &body.parts {
            let at = body.layout[id];
            let drawn = layout::symbol_box(id, part, at);
            boxes.push(drawn);
            for (side, center) in [(0, at.x), (1, at.x), (2, at.y), (3, at.y)] {
                let axis = side / 2;
                // Four cells from the outermost centre, as a part with unit
                // leads needs, or two cells from a wider symbol's edge.
                clear[side] = if side % 2 == 0 {
                    let edge = drawn.min[axis].div_euclid(pitch) - 2;
                    clear[side].min(center.saturating_sub(4).min(saturate(edge)))
                } else {
                    let edge = -(-drawn.max[axis]).div_euclid(pitch) + 2;
                    clear[side].max(center.saturating_add(4).max(saturate(edge)))
                };
            }
        }
        Self {
            pins: [[left, top], [right, bottom]],
            clear,
            boxes,
        }
    }

    /// The side where most of a crossing net's outside terminals lie. Each
    /// votes for the longer axis of its offset from the selected terminals'
    /// box. Without a majority the port takes the box edge nearest to the
    /// net's selected terminals, so a rail passing by leaves on its own side.
    fn facing(
        &self,
        outside: impl Iterator<Item = [i64; 2]>,
        selected: impl Iterator<Item = [i64; 2]>,
    ) -> usize {
        let [min, max] = self.pins;
        let mut votes = [0usize; 4];
        for at in outside {
            let [dx, dy] = [0, 1].map(|axis| at[axis] - at[axis].clamp(min[axis], max[axis]));
            if dx != 0 || dy != 0 {
                let side = if dx.abs() >= dy.abs() {
                    usize::from(dx > 0)
                } else {
                    2 + usize::from(dy > 0)
                };
                votes[side] += 1;
            }
        }
        let most = votes.into_iter().max().unwrap();
        let leading = |side: usize| votes[side] == most;
        if let [side] = (0..4).filter(|&side| leading(side)).collect::<Vec<_>>()[..] {
            return side;
        }
        // A net that leaves both ways along one axis passes the selection by;
        // its port goes on one of the two sides along that pass.
        let passes = [leading(0) && leading(1), leading(2) && leading(3)];
        let admitted = |side: usize| match passes {
            [true, false] => side >= 2,
            [false, true] => side < 2,
            _ => leading(side),
        };
        let mut depth = [0; 4];
        for at in selected {
            depth[0] += at[0] - min[0];
            depth[1] += max[0] - at[0];
            depth[2] += at[1] - min[1];
            depth[3] += max[1] - at[1];
        }
        (0..4)
            .filter(|&side| admitted(side))
            .min_by_key(|&side| (depth[side], side))
            .expect("a tie has at least two sides")
    }
}

/// How many of a sheet's diagnostics were not there before the fold. `known`
/// keeps the earlier ones once a comparison needed them.
fn added_issues(
    sheet: &Document,
    before: &Document,
    known: &mut Option<Vec<layout::Issue>>,
) -> Result<usize, Error> {
    let issues = layout::layout(sheet)?.issues;
    if issues.is_empty() {
        return Ok(0);
    }
    if known.is_none() {
        *known = Some(layout::layout(before)?.issues);
    }
    let old = known.as_ref().expect("issues before the fold");
    Ok(issues
        .iter()
        .filter(|issue| {
            !old.iter()
                .any(|was| was.code == issue.code && was.targets == issue.targets)
        })
        .count())
}

fn saturate(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// Where a new block can go: positions around its own where its symbol clears
/// the sheet's other symbols and the fixed wires that do not end on it, and
/// where none of its terminals lands on another net's terminal. The nearest
/// with room comes first, then the one with the shortest wires to its
/// terminals, then the nearest ones at least two cells away from every earlier
/// candidate. Its own position is returned apart while it only lacks room.
/// Without either, the candidates are the nearest positions past the sheet.
fn clear_spots(circuit: &Circuit, block: &str) -> (Option<Placement>, Vec<Placement>) {
    const COUNT: usize = 5;
    const REACH: i32 = 24;
    let pitch = layout::GRID_PITCH;
    let scene = |at: [i64; 2]| at.map(|n| n * pitch);
    let part = &circuit.parts[block];
    let origin = circuit.layout[block];
    let home = layout::symbol_box(block, part, origin);
    let boxes: Vec<_> = circuit
        .parts
        .iter()
        .filter(|(id, _)| *id != block)
        .map(|(id, part)| {
            let at = circuit.layout.get(id).copied().unwrap_or_default();
            layout::symbol_box(id, part, at)
        })
        .collect();
    let positions = crate::circuit::pin_positions(&circuit.parts, &circuit.layout);
    let prefix = format!("{block}.");
    // Every other terminal with its net, and each block terminal with its
    // lead direction and the terminals it will be wired to.
    let mut taken = BTreeMap::<_, Vec<_>>::new();
    let mut own = Vec::new();
    let mut loose: BTreeSet<_> = positions.keys().map(String::as_str).collect();
    let [half_width, half_height] = part.block.as_ref().expect("block geometry").half;
    for (net, pins) in &circuit.nets {
        let (mine, others): (Vec<_>, Vec<_>) =
            pins.iter().partition(|pin| pin.starts_with(&prefix));
        let targets: Vec<_> = others.iter().map(|pin| positions[*pin]).collect();
        for pin in pins {
            loose.remove(pin.as_str());
        }
        for at in &targets {
            taken.entry(*at).or_default().push(Some(net));
        }
        for pin in mine {
            let at = positions[pin];
            let [x, y] = [at[0] - i64::from(origin.x), at[1] - i64::from(origin.y)];
            let lead = if x.abs() > half_width.into() {
                [x.signum(), 0]
            } else {
                debug_assert!(y.abs() > half_height.into());
                [0, y.signum()]
            };
            own.push((at, lead, Some(net), targets.clone()));
        }
    }
    for pin in loose {
        if !pin.starts_with(&prefix) {
            taken.entry(positions[pin]).or_default().push(None);
        }
    }
    // The fold has not rebuilt the fixed wires yet. A net left inside has
    // none any more. A net that now ends on the block keeps the rest of its
    // tree, so a new position stays off it, but the block's own position
    // only has to clear the other nets.
    let wires = |own: bool| -> Vec<_> {
        circuit
            .routes
            .iter()
            .filter(|(net, _)| {
                circuit
                    .nets
                    .get(*net)
                    .is_some_and(|pins| own || !pins.iter().any(|pin| pin.starts_with(&prefix)))
            })
            .flat_map(|(_, tree)| {
                tree.edges
                    .iter()
                    .map(|&[a, b]| Rect::between(scene(tree.points[a]), scene(tree.points[b])))
            })
            .collect()
    };
    let (kept, foreign) = (wires(true), wires(false));
    // Half a cell of margin leaves room for the captions around a symbol and
    // a whole cell for the block's own name above it. A side with terminals
    // needs a free cell for each wire to leave, and a left or right side the
    // width of the terminal names drawn beyond it.
    let mut margin = [pitch / 2, pitch / 2, pitch, pitch / 2];
    for (pin, at) in positions.iter().filter(|(pin, _)| pin.starts_with(&prefix)) {
        let [x, y] = [at[0] - i64::from(origin.x), at[1] - i64::from(origin.y)];
        let text = layout::terminal_name_room(&pin[prefix.len()..]);
        let (side, room) = if x.abs() > half_width.into() {
            (usize::from(x > 0), pitch.max(text))
        } else {
            (2 + usize::from(y > 0), pitch)
        };
        margin[side] = margin[side].max(room);
    }
    let moved = |at: [i64; 2], by: [i64; 2]| [at[0] + by[0], at[1] + by[1]];
    let fits = |[dx, dy]: [i32; 2], margin: [i64; 4], wires: &[Rect]| {
        let shift = [i64::from(dx) * pitch, i64::from(dy) * pitch];
        let grown = Rect {
            min: moved(home.min, [shift[0] - margin[0], shift[1] - margin[2]]),
            max: moved(home.max, [shift[0] + margin[1], shift[1] + margin[3]]),
        };
        let body = Rect {
            min: moved(home.min, shift),
            max: moved(home.max, shift),
        };
        boxes.iter().all(|other| grown.overlap(*other).is_none())
            && wires.iter().all(|wire| body.intersection(*wire).is_none())
            && own.iter().all(|(at, _, net, _)| {
                taken
                    .get(&moved(*at, [dx.into(), dy.into()]))
                    .is_none_or(|others| others.iter().all(|other| other == net))
            })
    };
    let mut clear: Vec<_> = (-REACH..=REACH)
        .flat_map(|dy| (-REACH..=REACH).map(move |dx| [dx, dy]))
        .filter(|&spot| fits(spot, margin, &kept))
        .filter(|&[dx, dy]| {
            origin.x.checked_add(dx).is_some() && origin.y.checked_add(dy).is_some()
        })
        .collect();
    clear.sort_by_key(|&[dx, dy]| (dx * dx + dy * dy, dy.abs(), dy, dx));
    let stays = || fits([0, 0], [0; 4], &foreign);
    // A crowded sheet has no room within reach and may not even leave the
    // block's own position free. Only then look past the sheet's edge:
    // straight out each way, one cell beyond every other symbol, kept wire
    // and terminal.
    if clear.is_empty() && !stays() {
        let drawn = boxes.iter().chain(&kept).copied();
        let pins = taken.keys().map(|at| Rect::point(scene(*at)));
        if let Some(sheet) = drawn.chain(pins).reduce(Rect::union) {
            let before = |axis: usize, side: usize| {
                (sheet.min[axis] - home.max[axis] - margin[side]).div_euclid(pitch) - 1
            };
            let after = |axis: usize, side: usize| {
                -(home.min[axis] - margin[side] - sheet.max[axis]).div_euclid(pitch) + 1
            };
            let out = [
                [before(0, 1), 0],
                [after(0, 0), 0],
                [0, before(1, 3)],
                [0, after(1, 2)],
            ];
            clear.extend(
                out.into_iter()
                    .filter_map(|[dx, dy]| Some([i32::try_from(dx).ok()?, i32::try_from(dy).ok()?]))
                    .filter(|&[dx, dy]| {
                        origin.x.checked_add(dx).is_some() && origin.y.checked_add(dy).is_some()
                    })
                    .filter(|&spot| fits(spot, margin, &kept)),
            );
            clear.sort_by_key(|&[dx, dy]| {
                (dx.unsigned_abs().max(dy.unsigned_abs()), dy != 0, dy, dx)
            });
        }
    }
    // A wire leaves along the lead: straight ahead costs its length, a
    // target to the side one turn more, and one behind the block a way
    // around it.
    let wiring = |[dx, dy]: [i32; 2]| -> i64 {
        own.iter()
            .filter_map(|(at, lead, _, targets)| {
                let [x, y] = moved(*at, [dx.into(), dy.into()]);
                targets
                    .iter()
                    .map(|target| {
                        let [across, ahead] = if lead[0] != 0 {
                            [target[1] - y, (target[0] - x) * lead[0]]
                        } else {
                            [target[0] - x, (target[1] - y) * lead[1]]
                        };
                        let turns = if ahead < 0 || (ahead == 0 && across != 0) {
                            6
                        } else {
                            i64::from(across != 0)
                        };
                        across.abs() + ahead.abs() + turns
                    })
                    .min()
            })
            .sum()
    };
    let home = (clear.first() != Some(&[0, 0]) && stays()).then_some(origin);
    let mut chosen: Vec<[i32; 2]> = clear.first().copied().into_iter().collect();
    // `min_by_key` keeps the first of equals, so the nearest of equal wiring.
    chosen.extend(clear.iter().copied().min_by_key(|&spot| wiring(spot)));
    chosen.dedup();
    for &[dx, dy] in &clear {
        if chosen.len() >= COUNT {
            break;
        }
        if chosen
            .iter()
            .all(|&[x, y]| dx.abs_diff(x).max(dy.abs_diff(y)) >= 2)
        {
            chosen.push([dx, dy]);
        }
    }
    let spots = chosen
        .into_iter()
        .map(|[dx, dy]| Placement {
            x: origin.x + dx,
            y: origin.y + dy,
            ..origin
        })
        .collect();
    (home, spots)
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

fn numeric_body(body: Circuit) -> Result<Circuit, Error> {
    let Some((mut numeric, values)) = body.resolve()? else {
        return Ok(body);
    };
    let values = values
        .iter()
        .filter_map(|(key, value)| Some((key.as_str(), value.number()?)))
        .collect();
    for (id, part) in &mut numeric.parts {
        if part.kind.known() == Some(PartKind::Subcircuit) {
            // The nested block stays linked. Freeze its explicit overrides
            // only and let its definition continue to supply the defaults.
            part.parameters
                .retain(|key, _| body.parts[id].parameters.contains_key(key));
        } else if part.kind.known() == Some(PartKind::MathFunction) {
            let (_, source) = math_block::validate_parameters(id, &part.parameters)?;
            let source = Expression::parse(source, false)
                .expect("resolved math expression")
                .with_constants(source, &values);
            part.parameters
                .insert(math_block::EXPRESSION.into(), source.into());
        }
    }
    Ok(numeric)
}

fn expanded_ids<'a>(
    prefix: &str,
    existing: impl Iterator<Item = &'a String>,
    inner: impl Iterator<Item = &'a String>,
) -> BTreeMap<String, String> {
    let mut used: BTreeSet<_> = existing.map(|id| id.to_ascii_lowercase()).collect();
    inner
        .map(|id| {
            let base = format!("{prefix}_{id}");
            let name = available_name(&base, &mut used, str::to_ascii_lowercase);
            (id.clone(), name)
        })
        .collect()
}

fn available_name(base: &str, used: &mut BTreeSet<String>, key: impl Fn(&str) -> String) -> String {
    if used.insert(key(base)) {
        return base.into();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|name| used.insert(key(name)))
        .expect("available name")
}

// An earlier import in this batch can supply a body that has not been
// validated yet. Only require the names expansion will index: later edits
// may still replace the definition or finish a parameter or clock path.
fn check_expansion_references(
    body: &Circuit,
    parts: &BTreeMap<String, String>,
) -> Result<(), Error> {
    for pin in body.nets.values().flatten() {
        if pin
            .split_once('.')
            .is_none_or(|(id, _)| !body.parts.contains_key(id))
        {
            body.require_pin(pin)?;
        }
    }
    for pin in body.bends.iter().flat_map(BTreeMap::keys) {
        if !pin.contains('.') {
            body.require_pin(pin)?;
        }
    }
    for (id, part) in &body.parts {
        if part.kind.known() == Some(PartKind::Label)
            && part
                .parameters
                .get("text")
                .and_then(|v| v.as_str())
                .is_none()
        {
            body.label_text(id)?;
        }
        if is_port(&part.kind) {
            continue;
        }
        for reference in part.clock_references() {
            if let Some(head) = clock_ref::head(reference)
                && !parts.contains_key(head)
            {
                body.validate_part_clock(id, part)?;
                if !part.clock_inputs.is_empty() {
                    body.validate_clock_inputs()?;
                }
                // Raw clock fields can also occur on a part without a clock.
                return Err(
                    Error::invalid(id, format!("Cannot expand clock source {reference}"))
                        .with_reason("clockTargetMissing")
                        .related([reference]),
                );
            }
        }
    }
    Ok(())
}

fn prefix_labels(body: &mut Circuit, id: &str, outer: &BTreeMap<String, Part>) {
    let mut used = outer
        .values()
        .filter(|part| part.kind.known() == Some(PartKind::Label))
        .map(|part| label_name(part.parameters["text"].as_str().expect("validated label")))
        .collect();
    let mut groups = BTreeMap::new();
    for part in body
        .parts
        .values_mut()
        .filter(|part| part.kind.known() == Some(PartKind::Label))
    {
        let text = part.parameters["text"]
            .as_str()
            .expect("validated label")
            .trim();
        let renamed = groups
            .entry(label_name(text))
            .or_insert_with(|| available_name(&format!("{id}/{text}"), &mut used, label_name));
        part.parameters
            .insert("text".into(), renamed.as_str().into());
    }
}

type ExpandedLayout = (
    BTreeMap<String, Placement>,
    BTreeMap<String, Point>,
    Vec<Wires>,
);

// Index in expanded_layout's ordered route pieces, outside net and block pin.
type CutPath = (usize, String, String);

fn fold_placement(
    before: &Document,
    id: &str,
    at: Placement,
    body: &Circuit,
    parts: &BTreeMap<String, String>,
) -> (Placement, Vec<CutPath>) {
    if body.routes.is_empty() || at.rotation.is_some() || at.mirror.is_some() {
        return (at, vec![]);
    }
    let outer = &before.0;
    let mut cuts = Vec::new();
    for (index, tree) in body.routes.values().enumerate() {
        for (pin, &k) in &tree.pins {
            let port = pin.split_once('.').unwrap().0;
            if !is_port(&body.parts[port].kind) {
                continue;
            }
            let terminal = format!("{id}.{port}");
            let Some(net) = outer.net_of(&terminal) else {
                continue;
            };
            let Some(route) = outer.routes.get(net) else {
                continue;
            };
            if route.pins.contains_key(&terminal)
                && route
                    .pins
                    .iter()
                    .any(|(p, &i)| p != &terminal && route.points[i] == tree.points[k])
            {
                cuts.push((index, net.to_owned(), terminal));
            }
        }
    }
    if cuts.is_empty() {
        return (at, vec![]);
    }
    let center = expansion_center(body, parts, true);
    if at == center {
        return (at, cuts);
    }
    // A crowded fold can move the block. Replay placement with the original
    // path as an obstacle. Respect a later move unless the first clean
    // placement and the generated outside wiring both reproduce this sheet.
    // Replay from the pre-edit routing view. The editable circuit can
    // still contain symbolic transfer functions and other expressions.
    let mut probe = before.clone();
    probe.0.layout.insert(id.into(), center);
    for (index, net, _) in &cuts {
        probe.0.routes.insert(
            net.clone(),
            body.routes.values().nth(*index).unwrap().clone(),
        );
    }
    let (home, spots) = clear_spots(&probe.0, id);
    for (_, net, terminal) in &cuts {
        let mut tree = outer.routes[net].clone();
        tree.pins.remove(terminal);
        probe.0.routes.insert(net.clone(), tree);
    }
    for spot in home.iter().chain(&spots) {
        let mut trial = probe.clone();
        trial.0.layout.insert(id.into(), *spot);
        if routes::rebuild(&mut trial, vec![], &mut BTreeSet::new(), &BTreeSet::new()).is_ok()
            && let Ok(drawing) = layout::layout(&trial)
            && drawing.issues.is_empty()
        {
            if *spot == at
                && trial.0.routes == outer.routes
                && !wire_at_original_site(&drawing, outer, id, body, parts)
            {
                return (center, cuts);
            }
            break;
        }
    }
    (at, vec![])
}

// Expansion can silently push an automatic wire aside. Check unrelated
// wires before rerouting. Temporary legs to the block will disappear.
fn wire_at_original_site(
    drawing: &layout::Layout<'_>,
    outer: &Circuit,
    id: &str,
    body: &Circuit,
    parts: &BTreeMap<String, String>,
) -> bool {
    let prefix = format!("{id}.");
    let boxes: Vec<_> = parts
        .keys()
        .map(|part| {
            let at = body.layout.get(part).copied().unwrap_or_default();
            layout::symbol_box(part, &body.parts[part], at)
        })
        .collect();
    drawing.segments.iter().any(|s| {
        let line = Rect::between(s.from, s.to);
        !outer.nets[s.net_id]
            .iter()
            .any(|pin| pin.starts_with(&prefix))
            && boxes
                .iter()
                .any(|bounds| bounds.intersection(line).is_some())
    })
}

fn expansion_center(
    body: &Circuit,
    part_names: &BTreeMap<String, String>,
    fixed: bool,
) -> Placement {
    // Generated ports disappear on expansion. Including them in the
    // transform would shift even an untouched, just-folded fixed tree.
    let retained: BTreeMap<_, _> = body
        .layout
        .iter()
        .filter(|(id, _)| part_names.contains_key(*id))
        .map(|(id, at)| (id.clone(), *at))
        .collect();
    if fixed && !retained.is_empty() {
        selection_center(&retained)
    } else if body.layout.is_empty() {
        Placement::default()
    } else {
        selection_center(&body.layout)
    }
}

fn expanded_layout(
    id: &str,
    at: Placement,
    body: &Circuit,
    part_names: &BTreeMap<String, String>,
    names: &InlineNames<'_>,
    fixed: bool,
) -> Result<ExpandedLayout, Error> {
    let center = expansion_center(body, part_names, fixed);
    let transforms = std::iter::repeat_n(
        LayoutTransform::Rotate,
        (at.rotation.unwrap_or(0) / 90) as usize,
    )
    .chain(match at.mirror {
        Some(Mirror::Horizontal) => Some(LayoutTransform::Mirror(MirrorAxis::Horizontal)),
        Some(Mirror::Vertical) => Some(LayoutTransform::Mirror(MirrorAxis::Vertical)),
        None | Some(Mirror::Both) => None,
    });
    let transform_point = |[x, y]: [i64; 2]| {
        let offset = [x - i64::from(center.x), y - i64::from(center.y)];
        let [x, y] = transforms
            .clone()
            .fold(offset, |offset, transform| transform.offset(offset));
        [i64::from(at.x) + x, i64::from(at.y) + y]
    };
    let relocate = |x: i32, y: i32| {
        let [x, y] = transform_point([x.into(), y.into()]);
        let overflow = |_| Error::invalid(id, "Expanded position is outside the grid range");
        Ok::<_, Error>([
            i32::try_from(x).map_err(overflow)?,
            i32::try_from(y).map_err(overflow)?,
        ])
    };
    let layout = part_names
        .iter()
        .map(|(old, new)| {
            let mut position = body.layout.get(old).copied().unwrap_or_default();
            [position.x, position.y] = relocate(position.x, position.y)?;
            for transform in transforms.clone() {
                transform.orient(&mut position);
            }
            Ok((new.clone(), position))
        })
        .collect::<Result<_, Error>>()?;
    let bends = body
        .bends
        .iter()
        .flatten()
        .filter(|(pin, _)| {
            let (part, _) = pin.split_once('.').expect("validated terminal");
            part_names.contains_key(part)
        })
        .map(|(pin, at)| {
            let [x, y] = relocate(at.x, at.y)?;
            Ok((names.terminal(pin), Point { x, y }))
        })
        .collect::<Result<_, Error>>()?;
    let pieces = body
        .routes
        .values()
        .map(|tree| {
            let mut moved = tree.clone();
            for p in &mut moved.points {
                *p = transform_point(*p);
            }
            moved.pins = moved
                .pins
                .into_iter()
                .filter(|(p, _)| part_names.contains_key(p.split_once('.').unwrap().0))
                .map(|(p, i)| (names.terminal(&p), i))
                .collect();
            Wires::from(&moved)
        })
        .collect();
    Ok((layout, bends, pieces))
}

impl Subcircuit {
    pub(super) fn prepare_import(&mut self) -> Result<(), Error> {
        for value in self.variables.values_mut() {
            variables::normalize_variable_source(value);
        }
        for (id, part) in &mut self.parts {
            if part.kind.definition().is_none() {
                return Err(Error::invalid(
                    id,
                    format!("unsupported part type: {}", part.kind),
                ));
            }
            part.normalize_parameters();
            part.block = None;
        }
        for position in self.layout.values_mut() {
            position.normalize_orientation();
        }
        self.source = None;
        Ok(())
    }

    pub(super) fn matches_import(&self, incoming: &Self) -> bool {
        let mut body = self.clone();
        body.source = None;
        for part in body.parts.values_mut() {
            part.block = None;
        }
        body == *incoming
    }
}

pub(super) fn bundle_names<'a>(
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
                    .filter(|part| part.kind.known() == Some(PartKind::Subcircuit))
                    .filter_map(|part| part.definition.as_deref()),
            );
        }
    }
    Ok(names)
}

impl Circuit {
    pub(super) fn definitions_mut(&mut self) -> &mut BTreeMap<String, Subcircuit> {
        match &mut self.scope {
            Some(scope) => Arc::make_mut(&mut Arc::make_mut(scope).definitions),
            None => &mut self.subcircuits,
        }
    }

    fn block_definition_name(&self, id: &str) -> Result<&str, Error> {
        self.require_part(id)?
            .definition
            .as_deref()
            .ok_or_else(|| Error::invalid(id, "Expected a subcircuit block"))
    }

    pub(super) fn detach_subcircuit(&mut self, id: &str, name: &str) -> Result<(), Error> {
        let original = self.block_definition_name(id)?;
        if !identifier(name) || self.definitions().contains_key(name) {
            return Err(Error::invalid(
                name,
                "Expected an unused subcircuit definition name",
            ));
        }
        let mut definition = self.require_definition(original)?.clone();
        definition.source = None;
        self.definitions_mut().insert(name.into(), definition);
        let geometry = self.block(name)?;
        let part = self.parts.get_mut(id).expect("required block");
        part.definition = Some(name.into());
        part.block = Some(geometry);
        Ok(())
    }

    pub(super) fn remove_subcircuit(&mut self, name: &str) -> Result<(), Error> {
        if self.scope.is_some() {
            return Err(Error::invalid(
                name,
                "Remove definitions at the file level without --in",
            ));
        }
        self.require_definition(name)?;
        let uses: Vec<_> = self
            .block_references()
            .filter(|(_, _, target)| *target == name)
            .map(|(owner, id, _)| {
                let prefix = owner.map(definition_path).unwrap_or_default();
                format!("{prefix}/parts/{id}")
            })
            .collect();
        if !uses.is_empty() {
            let mut error = Error::invalid(name, format!("Definition {name} is still in use"))
                .at("inUse", definition_path(name));
            error.uses = uses;
            return Err(error);
        }
        self.subcircuits.remove(name);
        Ok(())
    }

    pub(super) fn expand_subcircuit(
        &mut self,
        id: &str,
        before: &Document,
        routing_view: impl FnOnce(&Document) -> Document,
    ) -> Result<Vec<Wires>, Error> {
        if self.scope.is_some() {
            return Err(Error::invalid(
                id,
                "Expand at the file level without --in. Nested overrides can depend on the enclosing block's variables",
            ));
        }
        let name = self.block_definition_name(id)?;
        let definition = self.require_definition(name)?;
        let block = &self.parts[id];
        if block.state.is_some()
            || definition
                .parts
                .values()
                .any(|part| is_port(&part.kind) && part.state.is_some())
        {
            return Err(Error::invalid(
                id,
                "Restore the block and its ports to normal state before expanding",
            ));
        }

        let values = variables::resolve_variables(&self.variables)?;
        let overrides = block
            .parameters
            .iter()
            .map(|(key, source)| {
                variables::evaluate(source, &values)
                    .map(|value| (key.clone(), value.into()))
                    .map_err(|problem| {
                        Error::invalid(id, problem.message)
                            .at(problem.reason, variables::parameter_path(id, key))
                            .with_expression(problem.detail)
                    })
            })
            .collect::<Result<_, _>>()?;
        self.validate_instance(id, block, true)?;
        let mut body = self.body(name)?;
        body.variables = instance_variables(id, name, definition, &overrides)?;
        body.refresh_blocks();
        let mut body = numeric_body(body).map_err(|error| in_definition(error, name))?;

        let part_names = expanded_ids(
            id,
            self.parts.keys(),
            body.parts
                .iter()
                .filter(|(_, part)| !is_port(&part.kind))
                .map(|(id, _)| id),
        );
        check_expansion_references(&body, &part_names)
            .map_err(|error| in_definition(error, name))?;
        let net_names = expanded_ids(id, self.nets.keys(), body.nets.keys());
        // A replacement earlier in this batch may have removed a clock source.
        // Resolve only paths this expansion must rewrite, before moving any parts.
        let prefix = format!("{id}/");
        let mut released = BTreeMap::new();
        for (user, part) in &self.parts {
            for reference in part.clock_references() {
                let Some(below) = reference.strip_prefix(&prefix) else {
                    continue;
                };
                let new = clock_ref::head(below)
                    .and_then(|head| part_names.get(head))
                    .ok_or_else(|| {
                        Error::invalid(
                            user,
                            format!("Cannot expand {id}: missing clock source {reference}"),
                        )
                        .with_reason("clockTargetMissing")
                        .related([reference])
                    })?;
                released.insert(reference.to_owned(), clock_ref::with_head(below, new));
            }
        }
        let released = |reference: &str| released.get(reference).cloned();
        // The block itself can be one of them.
        let mut clock_inputs = block.clock_inputs.clone();
        for reference in clock_inputs.values_mut() {
            if let Some(new) = released(reference) {
                *reference = new;
            }
        }
        let names = InlineNames::Edit {
            parts: &part_names,
            nets: &net_names,
            clocks: &clock_inputs,
        };
        prefix_labels(&mut body, id, &self.parts);
        let position = self.layout.get(id).copied().unwrap_or_default();
        let fixed = !body.routes.is_empty()
            || self
                .routes
                .values()
                .any(|t| t.pins.keys().any(|p| p.split_once('.').unwrap().0 == id));
        let (restored, cuts) = fold_placement(before, id, position, &body, &part_names);
        // The solver stores transient compiled math programs; the edited file
        // now carries its own expression source with the constants written in.
        body.math_programs.clear();
        let place = |sheet: &mut Circuit,
                     body: Circuit,
                     (layout, bends, pieces): ExpandedLayout| {
            sheet.parts.remove(id);
            sheet.layout.remove(id);
            sheet.layout.extend(layout);
            for part in sheet.parts.values_mut() {
                part.change_clock_references(released);
            }
            if let Some(existing) = &mut sheet.bends {
                existing.retain(|pin, _| !pin.split_once('.').is_some_and(|(part, _)| part == id));
            }
            if !bends.is_empty() {
                sheet.bends.get_or_insert_default().extend(bends);
            }
            inline_for_edit(sheet, id, body, &names)?;
            Ok::<_, Error>(pieces)
        };
        // Replaying a fold can also match a user move. Try the complete
        // expanded drawing before committing either the position or the splice.
        if !cuts.is_empty()
            && let Ok(layout) = expanded_layout(id, restored, &body, &part_names, &names, fixed)
        {
            let mut trial = Document(self.clone(), None);
            if let Ok(mut pieces) = place(&mut trial.0, body.clone(), layout)
                && trial.0.splice_cuts(&mut pieces, cuts)
                && routing_view(&trial).can_restore_paths(&pieces)
            {
                *self = trial.0;
                return Ok(pieces);
            }
        }
        let layout = expanded_layout(id, position, &body, &part_names, &names, fixed)?;
        place(self, body, layout)
    }

    fn splice_cuts(&mut self, pieces: &mut [Wires], cuts: Vec<CutPath>) -> bool {
        // Drop only the temporary outer leg. The definition already reaches
        // the original terminal, so no search or change of junction is needed.
        let positions = crate::circuit::pin_positions(&self.parts, &self.layout);
        for (index, out, terminal) in cuts {
            let Some(tree) = self.routes.get(&out) else {
                return false;
            };
            let mut outer = Wires::from(tree);
            outer.pins.remove(&terminal);
            outer.prune();
            let piece = &mut pieces[index];
            let mut joined = piece.clone();
            joined.edges.extend(outer.edges);
            joined.pins.extend(outer.pins);
            if let Some(pins) = self.nets.get(&out)
                && let Ok(Some(tree)) = joined.finish(&out, pins, &positions)
            {
                *piece = Wires::from(&tree);
                self.routes.remove(&out);
            } else {
                return false;
            }
        }
        true
    }

    pub(super) fn import_subcircuit(
        &mut self,
        bundle: &SubcircuitBundle,
        source: &SubcircuitSource,
        replace: bool,
    ) -> Result<Vec<String>, Error> {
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
        let mut changed = Vec::new();
        for name in names {
            let mut incoming = bundle.0[name].clone();
            incoming.prepare_import()?;
            if let Some(existing) = self.subcircuits.get(name) {
                if existing.matches_import(&incoming) {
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
            changed.push(name.to_owned());
            incoming.source = Some(SubcircuitSource {
                file: source.file.clone(),
                definition: name.to_owned(),
            });
            imports.insert(name.to_owned(), incoming);
        }
        self.subcircuits.extend(imports);
        self.refresh_blocks();
        Ok(changed)
    }
}
