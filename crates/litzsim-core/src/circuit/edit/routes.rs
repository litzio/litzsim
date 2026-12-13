use super::{
    BTreeMap, BTreeSet, Circuit, Document, Error, Operation, Part, Serialize, in_definition,
    is_port,
};
use crate::circuit::variables::pointer_token;
use crate::layout::{self, Point, RouteTree, Wires};

fn net_path(net: &str) -> String {
    format!("/nets/{}", pointer_token(net))
}

fn path(net: &str) -> String {
    format!("/routes/{}", pointer_token(net))
}

impl Circuit {
    pub(in crate::circuit) fn normalize_routes(&mut self) -> Result<(), Error> {
        self.normalize_sheet()?;
        for (name, def) in &mut self.subcircuits {
            normalize(
                &def.parts,
                &def.layout,
                &def.nets,
                def.bends.as_ref(),
                &mut def.routes,
            )
            .map_err(|e| in_definition(e, name))?;
        }
        Ok(())
    }

    fn normalize_sheet(&mut self) -> Result<(), Error> {
        normalize(
            &self.parts,
            &self.layout,
            &self.nets,
            self.bends.as_ref(),
            &mut self.routes,
        )
    }
}

fn normalize(
    parts: &BTreeMap<String, Part>,
    placements: &BTreeMap<String, super::Placement>,
    nets: &BTreeMap<String, Vec<String>>,
    bends: Option<&BTreeMap<String, crate::circuit::Point>>,
    routes: &mut BTreeMap<String, RouteTree>,
) -> Result<(), Error> {
    if routes.is_empty() {
        return Ok(());
    }
    let positions = crate::circuit::pin_positions(parts, placements);
    for (net, tree) in routes {
        let pins = nets.get(net).ok_or_else(|| missing(net, path(net)))?;
        if let Some(pin) = pins
            .iter()
            .find(|pin| bends.is_some_and(|b| b.contains_key(*pin)))
        {
            return Err(
                Error::invalid(net, format!("routes.{net} conflicts with bends.{pin}"))
                    .at("routeWithBends", path(net))
                    .related_path(format!("/bends/{}", pointer_token(pin))),
            );
        }
        *tree = tree
            .normalized(net, pins, &positions)
            .map_err(|e| e.at("invalidRoute", path(net)))?;
    }
    Ok(())
}

impl Circuit {
    pub(super) fn clear_route(&mut self, net: &str) -> Result<(), Error> {
        let pins = self
            .nets
            .get(net)
            .ok_or_else(|| missing(net, net_path(net)))?;
        self.routes.remove(net);
        if let Some(bends) = &mut self.bends {
            bends.retain(|pin, _| !pins.contains(pin));
        }
        Ok(())
    }

    pub(super) fn set_route(
        &mut self,
        mut view: Document,
        net: &str,
        route: Option<&RouteTree>,
        junction: Option<[i32; 2]>,
    ) -> Result<(), Error> {
        let before = view.clone();
        view.0.clear_route(net)?;
        let candidates = match (route, junction) {
            (Some(tree), None) => vec![tree.clone()],
            (None, Some(at)) => layout::junction_routes(&view, net, at)
                .map_err(|e| e.at("junctionGrid", path(net)))?,
            _ => {
                return Err(
                    Error::invalid(net, "Expected exactly one of route and junctionGrid")
                        .at("invalidRoute", path(net)),
                );
            }
        };

        let mut failure = None;
        for tree in candidates {
            view.0.routes.insert(net.into(), tree);
            view.0.normalize_sheet()?;
            if let Err(e) = check_edit(&before, &view, Some(net), |e, _| e) {
                failure.get_or_insert(e);
                continue;
            }
            self.bends = view.0.bends;
            self.routes = view.0.routes;
            return Ok(());
        }
        Err(failure.expect("nonempty candidates"))
    }
}

fn missing(net: &str, location: String) -> Error {
    Error::invalid(net, format!("No file net {net} in this scope")).at("unknownNet", location)
}

// A port can move an unconnected pin or resize the block onto a fixed
// wire even when none of the instance's pins belong to the fixed tree.
pub(super) fn check_instances(
    before: &Document,
    after: &Document,
    changed: &BTreeMap<String, usize>,
) -> Result<(), Error> {
    if changed.is_empty() {
        return Ok(());
    }
    // Check each affected drawing once, even for shared or nested imports.
    let last_edit = |parts: &BTreeMap<String, Part>| {
        changed
            .iter()
            .filter_map(|(name, &index)| {
                parts
                    .values()
                    .filter_map(|part| part.definition.as_deref())
                    .any(|used| used == name || after.0.definition_chain(used, name).is_some())
                    .then_some(index)
            })
            .max()
    };
    let check = |old: &Document, new: &Document, fallback| {
        check_edit(old, new, None, |error, block| {
            let index = block
                .and_then(|id| new.0.parts.get(id))
                .and_then(|p| p.definition.as_ref())
                .and_then(|name| changed.get(name))
                .copied()
                .unwrap_or(fallback);
            super::operation_failed(error, index)
        })
    };
    if !after.0.routes.is_empty()
        && let Some(index) = last_edit(&after.0.parts)
    {
        check(before, after, index)?;
    }
    for (owner, def) in &after.0.subcircuits {
        if !def.routes.is_empty()
            && let Some(index) = last_edit(&def.parts)
        {
            check(&before.scoped(owner)?, &after.scoped(owner)?, index)
                .map_err(|e| in_definition(e, owner))?;
        }
    }
    Ok(())
}

pub(super) fn check_edit(
    before: &Document,
    after: &Document,
    changed: Option<&str>,
    failure: impl Fn(Error, Option<&str>) -> Error,
) -> Result<(), Error> {
    let drawing = layout::layout(after).map_err(|e| {
        let net = e.target_id.clone().unwrap_or_default();
        failure(e.at("invalidRoute", path(&net)), None)
    })?;
    let mut old = None;
    let mut automatic = None;
    for issue in drawing
        .issues
        .iter()
        .filter(|i| matches!(i.code, "routeConflict" | "routeFailed"))
    {
        if old.is_none() {
            old = Some(layout::layout(before)?)
        }
        let direct = issue.code == "routeConflict";
        if !(direct
            && changed
                .is_some_and(|net| issue.targets.iter().any(|t| t.kind == "net" && t.id == net)))
            && old.as_ref().unwrap().issues.iter().any(|i| {
                i.code == issue.code
                    && i.targets == issue.targets
                    && (!direct || i.area == issue.area)
            })
        {
            continue;
        }
        // An ordinary edit can also fail without the fixed wires. Keep
        // that existing automatic-mode behavior for unrelated nets.
        if !direct && changed.is_none() {
            if automatic.is_none() {
                automatic = Some(layout::layout_with_routes(after, &BTreeMap::new())?);
            }
            if automatic
                .as_ref()
                .unwrap()
                .issues
                .iter()
                .any(|i| i.code == issue.code && i.targets == issue.targets)
            {
                continue;
            }
        }
        let [a, b] = &issue.targets;
        let (net, location) = if let Some(id) = changed {
            (id, path(id))
        } else if direct {
            (a.id.as_str(), path(&a.id))
        } else {
            // A failed automatic branch has a file net but no routes entry.
            let id = drawing.pins[&a.id].net_id.unwrap();
            (id, net_path(id))
        };
        let block = match b.kind {
            "pin" => drawing.pins.get(&b.id).map(|p| p.part_id),
            "symbol" => Some(b.id.as_str()),
            _ => None,
        };
        let error = Error::invalid(
            net,
            format!(
                "{}: {} {} and {} {} at {:?}..{:?} (scene). Use clearNetRoute on the fixed net, then retry.",
                issue.code, a.kind, a.id, b.kind, b.id, issue.area.min, issue.area.max
            ),
        )
        .at(issue.code, location);
        return Err(failure(error, block));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteChange {
    pub scope: Option<String>,
    pub net_id: String,
    pub before: &'static str,
    pub after: &'static str,
    pub rerouted_pins: Vec<String>,
}

fn state(c: &Circuit, net: &str) -> &'static str {
    if c.routes.contains_key(net) {
        "fixed"
    } else if let Some(pins) = c.nets.get(net) {
        if c.bends
            .as_ref()
            .is_some_and(|b| pins.iter().any(|p| b.contains_key(p)))
        {
            "bends"
        } else {
            "auto"
        }
    } else {
        "absent"
    }
}

pub(super) fn changes(before: &Circuit, after: &Circuit) -> Vec<RouteChange> {
    let mut changes = Vec::new();
    for id in before
        .nets
        .keys()
        .chain(after.nets.keys())
        .collect::<BTreeSet<_>>()
    {
        let a = state(before, id);
        let b = state(after, id);
        if before.routes.get(id) != after.routes.get(id) || a != b && [a, b].contains(&"bends") {
            changes.push(RouteChange {
                scope: after.scope.as_ref().map(|s| s.name.clone()),
                net_id: id.clone(),
                before: a,
                after: b,
                rerouted_pins: vec![],
            });
        }
    }
    for (name, def) in &after.subcircuits {
        if let Some(old) = before.subcircuits.get(name)
            && (old.routes != def.routes || old.bends != def.bends)
        {
            changes.extend(self::changes(
                &before.body(name).unwrap(),
                &after.body(name).unwrap(),
            ));
        }
    }
    changes
}

// Protect tree ownership across clipboard and subcircuit boundaries.
pub(super) fn locked(net: &str) -> Error {
    Error::invalid(
        net,
        format!("Net {net} has a fixed route. Use clearNetRoute first, then retry."),
    )
    .at("fixedRoute", path(net))
}

fn guard(
    routes: &BTreeMap<String, RouteTree>,
    mut touches: impl FnMut(&str) -> bool,
) -> Result<(), Error> {
    for (net, tree) in routes {
        for pin in tree.pins.keys() {
            let (id, _) = pin.split_once('.').expect("validated pin");
            if touches(id) {
                return Err(locked(net));
            }
        }
    }
    Ok(())
}

impl Circuit {
    pub(super) fn guard_definition(&self, name: &str) -> Result<(), Error> {
        if let Some(def) = self.definitions().get(name)
            && let Some(net) = def.routes.keys().next()
        {
            return Err(in_definition(locked(net), name));
        }
        Ok(())
    }

    pub(super) fn guard_instances(&self, name: &str) -> Result<(), Error> {
        let uses = |parts: &BTreeMap<String, Part>, id: &str| {
            parts[id].definition.as_deref() == Some(name)
        };
        guard(&self.routes, |id| uses(&self.parts, id))?;
        for (owner, def) in &self.subcircuits {
            guard(&def.routes, |id| uses(&def.parts, id)).map_err(|e| in_definition(e, owner))?;
        }
        Ok(())
    }

    pub(super) fn edits_ports(&self, op: &Operation) -> bool {
        let port = |id: &String| self.parts.get(id).is_some_and(|p| is_port(&p.kind));
        match op {
            Operation::Add { kind, .. } => is_port(kind),
            Operation::Paste { fragment, .. } => fragment
                .parts
                .values()
                .any(|entry| is_port(&entry.part.kind)),
            Operation::Move { id, .. }
            | Operation::Rename { id, .. }
            | Operation::Delete { id }
            | Operation::SetParameter { id, .. } => port(id),
            Operation::RotateGroup { ids } | Operation::MirrorGroup { ids, .. } => {
                ids.iter().any(port)
            }
            _ => false,
        }
    }

    pub(super) fn guard_selection(&self, ids: &[String]) -> Result<(), Error> {
        guard(&self.routes, |id| ids.iter().any(|s| s == id))?;
        for id in ids {
            if let Some(name) = self.parts.get(id).and_then(|p| p.definition.as_deref()) {
                self.guard_definition(name)?;
            }
        }
        Ok(())
    }

    pub(super) fn guard_routes(&self, op: &Operation) -> Result<(), Error> {
        use Operation::*;
        match op {
            CreateSubcircuit { ids, .. } => {
                guard(&self.routes, |part| ids.iter().any(|id| id == part))?
            }
            RemoveSubcircuit { name } => return self.guard_definition(name),
            DetachSubcircuit { id, .. } | ExpandSubcircuit { id } => {
                return self.guard_selection(std::slice::from_ref(id));
            }
            Paste { fragment, .. } => {
                for entry in fragment.parts.values() {
                    if let Some(name) = entry.part.definition.as_deref() {
                        self.guard_definition(name)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn failed(mut error: Error, net: &str) -> Error {
    error
        .message
        .push_str(&format!(". Use clearNetRoute on {net}, then retry."));
    error.at("routeFailed", path(net))
}

// Membership has already been decided by the normal circuit operations.
// Never infer it from geometric contact or resolved label names.
pub(super) fn adapt(
    before: &Document,
    after: &mut Document,
    op: &Operation,
    rerouted: &mut BTreeSet<String>,
) -> Result<(), Error> {
    use Operation::*;
    match op {
        Connect { a, b } => join(before, after, a, b, rerouted),
        Disconnect { .. } | Delete { .. } | RemoveBranch { .. } | InsertInBranch { .. } => {
            let positions = crate::circuit::pin_positions(&after.0.parts, &after.0.layout);
            for (old, tree) in &before.0.routes {
                if before.0.nets.get(old) == after.0.nets.get(old) {
                    continue;
                }
                after.0.routes.remove(old);
                for (net, pins) in &after.0.nets {
                    if !pins.iter().any(|p| tree.pins.contains_key(p)) {
                        continue;
                    }
                    let mut wires = Wires::from(tree);
                    if let InsertInBranch { from, to, .. } = op {
                        let new = pins.iter().find(|p| !tree.pins.contains_key(*p)).unwrap();
                        let end = positions[new].map(|n| n * layout::GRID_PITCH);
                        let start = if net == old { *from } else { *to };
                        wires
                            .edges
                            .retain(|e| !(e.contains(from) && e.contains(to)));
                        if start != end {
                            wires.edges.push([start, end]);
                        }
                        wires.pins.insert(new.clone(), end);
                    }
                    if let Some(t) = wires
                        .finish(net, pins, &positions)
                        .map_err(|e| failed(e, old))?
                    {
                        after.0.routes.insert(net.clone(), t);
                    }
                }
            }
            Ok(())
        }
        Move { .. }
        | Rotate { .. }
        | Mirror { .. }
        | RotateGroup { .. }
        | MirrorGroup { .. }
        | SetParameter { .. } => {
            let positions = crate::circuit::pin_positions(&after.0.parts, &after.0.layout);
            let mut partial = Vec::new();
            for (net, tree) in &before.0.routes {
                let all_selected = |ids: &[String]| {
                    tree.pins
                        .keys()
                        .all(|p| ids.iter().any(|id| id == p.split_once('.').unwrap().0))
                };
                let transform = match op {
                    RotateGroup { ids } if all_selected(ids) => {
                        Some(super::LayoutTransform::Rotate)
                    }
                    MirrorGroup { ids, axis } if all_selected(ids) => {
                        Some(super::LayoutTransform::Mirror(*axis))
                    }
                    _ => None,
                };
                if transform.is_none()
                    && tree
                        .pins
                        .iter()
                        .all(|(p, &i)| positions[p] == tree.points[i])
                {
                    continue;
                }
                after.0.routes.remove(net);
                // The same rigid transform as the placements, expressed
                // relative to one pin to reuse the group's rounded center.
                let (pin, &index) = tree.pins.first_key_value().unwrap();
                let map = |p: Point| {
                    let offset = [0, 1].map(|k| p[k] - tree.points[index][k]);
                    let delta = transform.map_or(offset, |t| t.offset(offset));
                    [0, 1].map(|k| positions[pin][k] + delta[k])
                };
                if (transform.is_some() || matches!(op, Move { .. }))
                    && tree
                        .pins
                        .iter()
                        .all(|(p, &i)| map(tree.points[i]) == positions[p])
                {
                    let mut moved = tree.clone();
                    moved.points.iter_mut().for_each(|p| *p = map(*p));
                    let moved = moved
                        .normalized(net, &after.0.nets[net], &positions)
                        .map_err(|e| failed(e, net))?;
                    after.0.routes.insert(net.clone(), moved);
                } else {
                    partial.push((net, tree));
                }
            }
            if partial.is_empty() {
                return Ok(());
            }
            let mut drawing = layout::layout(before)?;
            // Other partially moved nets are temporarily absent from after.
            // Reserve the wires between their stationary pins until rebuilt.
            let stationary: BTreeMap<_, _> = partial
                .iter()
                .skip(1)
                .map(|&(id, tree)| (id.as_str(), Wires::from(tree).stationary(&positions)))
                .collect();
            drawing.segments.retain(|seg| {
                stationary.get(seg.net_id).is_some_and(|wires| {
                    wires.edges.contains(&[seg.from, seg.to])
                        || wires.edges.contains(&[seg.to, seg.from])
                })
            });
            for (net, tree) in partial {
                drawing.segments.retain(|seg| seg.net_id != net);
                let mut wires = Wires::from(tree);
                wires
                    .relocate(
                        after,
                        net,
                        &positions,
                        rerouted,
                        &drawing.jumps,
                        &drawing.segments,
                    )
                    .map_err(|e| failed(e, net))?;
                if let Some(t) = wires
                    .finish(net, &after.0.nets[net], &positions)
                    .map_err(|e| failed(e, net))?
                {
                    after.0.routes.insert(net.clone(), t);
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn join(
    before: &Document,
    after: &mut Document,
    a: &str,
    b: &str,
    rerouted: &mut BTreeSet<String>,
) -> Result<(), Error> {
    let old = &before.0;
    let sides = [a, b].map(|pin| old.net_of(pin));
    if sides[0] == sides[1] {
        return Ok(());
    }
    let Some(fixed) = sides
        .into_iter()
        .flatten()
        .find(|id| old.routes.contains_key(*id))
    else {
        return Ok(());
    };
    let net = after.0.net_of(a).unwrap().to_owned();
    let drawing = layout::layout(before)?;
    if let Some(jump) = drawing.jumps.iter().find(|j| {
        sides.contains(&Some(j.horizontal_net_id)) && sides.contains(&Some(j.vertical_net_id))
    }) {
        return Err(failed(
            Error::invalid(
                fixed,
                format!(
                    "Cannot join net {} and net {} across their jump at {:?} (scene)",
                    jump.horizontal_net_id, jump.vertical_net_id, jump.at
                ),
            ),
            fixed,
        ));
    }
    let side = |pin: &str, id: Option<&str>| -> Result<Wires, Error> {
        let mut wires = Wires::default();
        if let Some(id) = id {
            if let Some(tree) = old.routes.get(id) {
                return Ok(Wires::from(tree));
            }
            for p in &old.nets[id] {
                let at = drawing.pins[p].at;
                if drawing
                    .issues
                    .iter()
                    .any(|i| i.code == "routeFailed" && i.targets[0].id == *p)
                {
                    return Err(failed(
                        Error::invalid(
                            fixed,
                            format!("Incomplete automatic branch {id} {p} at {at:?} (scene)"),
                        ),
                        fixed,
                    ));
                }
                wires.pins.insert(p.clone(), at);
            }
            wires.edges.extend(
                drawing
                    .segments
                    .iter()
                    .filter(|s| s.net_id == id)
                    .map(|s| [s.from, s.to]),
            );
        } else {
            wires.pins.insert(pin.into(), drawing.pins[pin].at);
        }
        Ok(wires)
    };
    let mut wires = side(a, sides[0])?;
    let other = side(b, sides[1])?;
    for id in sides.into_iter().flatten() {
        after.0.routes.remove(id);
    }
    after.0.clear_route(&net)?;
    wires
        .join(other, after, &net, &drawing.jumps)
        .map_err(|e| failed(e, fixed))?;
    let positions = crate::circuit::pin_positions(&after.0.parts, &after.0.layout);
    if let Some(t) = wires
        .finish(&net, &after.0.nets[&net], &positions)
        .map_err(|e| failed(e, fixed))?
    {
        after.0.routes.insert(net, t);
        for (pin, id) in [(a, sides[0]), (b, sides[1])] {
            if id.is_none() {
                rerouted.insert(pin.into());
            }
        }
    }
    Ok(())
}
