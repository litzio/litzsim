use super::routes;
use super::{Circuit, Document, Error, LayoutTransform, MirrorAxis, Placement, copy, next_id};
use crate::circuit::connections::label_name;
use crate::circuit::subcircuit::{
    InlineNames, Subcircuit, definition_path, in_definition, inline_for_edit, instance_variables,
    is_port,
};
use crate::circuit::{Mirror, Point, expression::Expression, math_block};
use crate::circuit::{Part, PinKind, SUBCIRCUIT_KIND, identifier, part_definition, variables};
use crate::layout::Wires;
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

    pub(super) fn create_subcircuit(
        &mut self,
        ids: &[String],
        name: &str,
    ) -> Result<BTreeMap<String, String>, Error> {
        if !identifier(name) || self.0.definitions().contains_key(name) {
            let mut error = Error::invalid(name, "Expected an unused subcircuit definition name");
            error.reason = Some("invalidSubcircuitName");
            return Err(error);
        }
        let fragment = copy(self, ids)?;
        let selected = |id: &str| fragment.parts.contains_key(id);
        let inside = |pin: &str| selected(pin.split_once('.').expect("terminal").0);
        let mut clocks = Vec::new();
        for (id, part) in &self.0.parts {
            if selected(id) && is_port(&part.kind) {
                let mut error = Error::invalid(
                    id,
                    "Keep the enclosing definition's ports outside the selection",
                );
                error.reason = Some("enclosingSubcircuitPort");
                return Err(error);
            }
            if let Some(clock) = part.sample_timing(id)?
                && let Some(pwm) = clock.pwm()
            {
                clocks.push((id.as_str(), pwm.to_owned()));
            }
        }
        let mut crossings = clocks
            .iter()
            .filter(|(id, pwm)| selected(id) != selected(pwm));
        if let Some((target, pwm)) = crossings.next() {
            let mut message =
                format!("Clock reference {target} to {pwm} crosses the subcircuit boundary");
            let mut blocked_pwms = BTreeSet::from([pwm.as_str()]);
            for (id, pwm) in crossings {
                message.push_str(&format!(
                    ". Clock reference {id} to {pwm} also crosses the subcircuit boundary"
                ));
                blocked_pwms.insert(pwm);
            }
            let mut error = Error::invalid(target, message);
            error.reason = Some(if selected(target) {
                "subcircuitClockOutside"
            } else {
                "subcircuitClockConsumerOutside"
            });
            // Include consumers on both sides so selecting the entire group
            // does not introduce another crossing at one of these PWMs.
            let mut related = blocked_pwms.clone();
            related.extend(
                clocks
                    .iter()
                    .filter(|(_, pwm)| blocked_pwms.contains(pwm.as_str()))
                    .map(|(id, _)| *id),
            );
            related.remove(pwm.as_str());
            related.remove(*target);
            error.related_ids = std::iter::once(pwm.clone())
                .chain(related.into_iter().map(str::to_owned))
                .collect();
            return Err(error);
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
            if references.uses(&key).next().is_some() {
                let mut source = value.number().ok_or_else(|| Error::invalid(&key,
                    format!("Selection uses s-expression {key}. Define the expression inside the subcircuit"))
                    .at("domain", variables::variable_path(&key)))?.into();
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
        if !self.0.routes.is_empty() {
            // Before adding the port, each half of a label group must
            // already resolve to the file net that will receive it.
            let mut outer = Document::new().0;
            outer.nets = outer_nets;
            outer.parts = self
                .0
                .parts
                .iter()
                .filter(|(id, _)| !selected(id))
                .map(|(id, part)| (id.clone(), part.clone()))
                .collect();
            check_fixed_cuts(&self.0, &connections, &cuts, &inner, &outer)?;
            outer_nets = outer.nets;
        }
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
            selected_names.insert(id.clone(), replacement);
        }
        // With fixed wires, keep new ports outside the selected symbols.
        let anchors = (!inner.routes.is_empty()).then(|| {
            let left = inner.layout.values().map(|at| at.x).min().unwrap();
            let right = inner.layout.values().map(|at| at.x).max().unwrap();
            (
                left,
                right,
                crate::circuit::pin_positions(&inner.parts, &inner.layout),
            )
        });
        let mut occupied = BTreeSet::new();
        for (resolved, cut) in cuts {
            let Some((local, external)) = cut.inner.zip(cut.outer) else {
                continue;
            };
            let local = cut.fixed.unwrap_or(local);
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
            let mut position = inner.layout[at.split_once('.').expect("terminal").0];
            if let Some((left, right, pins)) = &anchors {
                position.x = if side == "left" { *left } else { *right };
                position.y = i32::try_from(pins[at][1]).unwrap_or(position.y);
            }
            // Without fixed wires, ports on the same side can share a row in different columns.
            let x = position
                .x
                .saturating_add(if side == "left" { -4 } else { 4 });
            while !occupied.insert((side, x, position.y)) {
                position.y = position
                    .y
                    .checked_add(2)
                    .ok_or_else(|| Error::invalid(external, "Port outside the grid range"))?;
            }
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
                    x,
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
                .get_mut(cut.fixed.unwrap_or(external))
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
        Ok(selected_names)
    }

    pub(super) fn route_fold(
        &mut self,
        before: &Document,
        name: &str,
        selected_names: &BTreeMap<String, String>,
        yielded: &mut routes::Yielded,
    ) -> Result<(BTreeSet<String>, BTreeSet<String>), Error> {
        let body = self.0.require_definition(name)?;
        let mut ports: Vec<_> = body
            .parts
            .iter()
            .filter(|(_, part)| is_port(&part.kind))
            .map(|(id, part)| {
                (
                    part.parameters["side"] == "right",
                    body.layout[id].y,
                    id.clone(),
                )
            })
            .collect();
        ports.sort();
        // Try moving the ports farther out before changing their order.
        // Swapping neighbors also changes the corresponding block pins.
        let wider = [0, 2, 4].into_iter().map(|offset| (offset, None));
        let swaps = ports
            .windows(2)
            .filter(|p| p[0].0 == p[1].0)
            .map(|p| (2, Some(p)));
        let mut first_error = None;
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
                for (right, _, id) in &ports {
                    let at = def.layout.get_mut(id).unwrap();
                    at.x = at.x.saturating_add(if *right { offset } else { -offset });
                }
                if let Some(pair) = swap {
                    def.layout.get_mut(&pair[0].2).unwrap().y = pair[1].1;
                    def.layout.get_mut(&pair[1].2).unwrap().y = pair[0].1;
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
                        match route(&mut candidate, routes::RouteEdit::Other, &mut trial) {
                            Ok(outside) => {
                                yielded.extend(trial);
                                *self = candidate;
                                return Ok((inside, outside));
                            }
                            Err(e) => (e, &mut outer_error),
                        }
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

#[derive(Default)]
struct Cut<'a> {
    inner: Option<&'a str>,
    outer: Option<&'a str>,
    fixed: Option<&'a str>,
}

fn check_fixed_cuts(
    original: &Circuit,
    before: &crate::circuit::connections::Connections<'_>,
    cuts: &BTreeMap<&str, Cut<'_>>,
    inner: &Circuit,
    outer: &Circuit,
) -> Result<(), Error> {
    let fixed: BTreeSet<_> = original
        .routes
        .keys()
        .filter_map(|net| before.resolved_id(net))
        .collect();
    for (sheet, inside) in [(inner, true), (outer, false)] {
        let after = sheet.connections();
        for (net, pins) in &sheet.nets {
            if pins.is_empty() {
                continue;
            }
            let group = before.resolved_id(net).expect("original file net");
            if !fixed.contains(group) {
                continue;
            }
            let cut = &cuts[group];
            let Some((local, external)) = cut.inner.zip(cut.outer) else {
                continue;
            };
            let anchor = cut.fixed.unwrap_or(if inside { local } else { external });
            if after.resolved_id(net) != after.resolved_id(anchor) {
                let mut error = Error::invalid(net, format!(
                    "Folding net {net} would disconnect {} from label group {group} at port {external}",
                    pins.join(", ")
                )).at("subcircuitLabelSplit", format!("/nets/{}", variables::pointer_token(net)));
                error.related_ids = pins.clone();
                error = before.nets[group].describe_labels(error, false);
                error
                    .message
                    .push_str(". Select the matching labels or parts in the same group together.");
                return Err(error);
            }
        }
    }
    Ok(())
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
        if part.kind == SUBCIRCUIT_KIND {
            // The nested block stays linked. Freeze its explicit overrides
            // only and let its definition continue to supply the defaults.
            part.parameters
                .retain(|key, _| body.parts[id].parameters.contains_key(key));
        } else if part.kind == math_block::KIND {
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

fn prefix_labels(body: &mut Circuit, id: &str, outer: &BTreeMap<String, Part>) {
    let mut used = outer
        .values()
        .filter(|part| part.kind == "label")
        .map(|part| label_name(part.parameters["text"].as_str().expect("validated label")))
        .collect();
    let mut groups = BTreeMap::new();
    for part in body.parts.values_mut().filter(|part| part.kind == "label") {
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

fn expanded_layout(
    id: &str,
    at: Placement,
    body: &Circuit,
    part_names: &BTreeMap<String, String>,
    names: &InlineNames<'_>,
    fixed: bool,
) -> Result<ExpandedLayout, Error> {
    // Generated ports disappear on expansion. Including them in the
    // transform would shift even an untouched, just-folded fixed tree.
    let retained: BTreeMap<_, _> = body
        .layout
        .iter()
        .filter(|(id, _)| part_names.contains_key(*id))
        .map(|(id, at)| (id.clone(), *at))
        .collect();
    let center = if fixed && !retained.is_empty() {
        selection_center(&retained)
    } else if body.layout.is_empty() {
        Placement::default()
    } else {
        selection_center(&body.layout)
    };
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
    fn definitions_mut(&mut self) -> &mut BTreeMap<String, Subcircuit> {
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
        let mut uses = Vec::new();
        let mut collect = |prefix: &str, parts: &BTreeMap<String, Part>| {
            uses.extend(parts.iter().filter_map(|(id, part)| {
                (part.definition.as_deref() == Some(name)).then(|| format!("{prefix}/parts/{id}"))
            }));
        };
        collect("", &self.parts);
        for (owner, definition) in &self.subcircuits {
            collect(&definition_path(owner), &definition.parts);
        }
        if !uses.is_empty() {
            let mut error = Error::invalid(name, format!("Definition {name} is still in use"))
                .at("inUse", definition_path(name));
            error.uses = uses;
            return Err(error);
        }
        self.subcircuits.remove(name);
        Ok(())
    }

    pub(super) fn expand_subcircuit(&mut self, id: &str) -> Result<Vec<Wires>, Error> {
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
        let net_names = expanded_ids(id, self.nets.keys(), body.nets.keys());
        let names = InlineNames::Edit {
            parts: &part_names,
            nets: &net_names,
        };
        prefix_labels(&mut body, id, &self.parts);
        let position = self.layout.get(id).copied().unwrap_or_default();
        let fixed = !body.routes.is_empty()
            || self
                .routes
                .values()
                .any(|t| t.pins.keys().any(|p| p.split_once('.').unwrap().0 == id));
        let (layout, bends, pieces) =
            expanded_layout(id, position, &body, &part_names, &names, fixed)?;
        // The solver stores transient compiled math programs; the edited file
        // now carries its own expression source with the constants written in.
        body.math_programs.clear();
        self.parts.remove(id);
        self.layout.remove(id);
        self.layout.extend(layout);
        if let Some(existing) = &mut self.bends {
            existing.retain(|pin, _| !pin.split_once('.').is_some_and(|(part, _)| part == id));
        }
        if !bends.is_empty() {
            self.bends.get_or_insert_default().extend(bends);
        }
        inline_for_edit(self, id, body, &names)?;
        Ok(pieces)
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
