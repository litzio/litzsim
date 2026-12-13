use super::{
    BTreeMap, BTreeSet, Circuit, Document, Error, Operation, Part, Serialize, in_definition,
    is_port, label_name,
};
use crate::circuit::variables::pointer_token;
use crate::layout::{self, RouteTree};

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
            if let Err(e) = check_edit(&before, &view, Some(net)) {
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
    if !after.0.routes.is_empty()
        && let Some(index) = last_edit(&after.0.parts)
    {
        check_edit(before, after, None).map_err(|e| super::operation_failed(e, index))?;
    }
    for (owner, def) in &after.0.subcircuits {
        if !def.routes.is_empty()
            && let Some(index) = last_edit(&def.parts)
        {
            check_edit(&before.scoped(owner)?, &after.scoped(owner)?, None)
                .map_err(|e| super::operation_failed(in_definition(e, owner), index))?;
        }
    }
    Ok(())
}

pub(super) fn check_edit(
    before: &Document,
    after: &Document,
    changed: Option<&str>,
) -> Result<(), Error> {
    let drawing = layout::layout(after).map_err(|e| {
        let net = e.target_id.clone().unwrap_or_default();
        e.at("invalidRoute", path(&net))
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
        return Err(Error::invalid(
            net,
            format!(
                "{}: {} {} and {} {} at {:?}..{:?} (scene)",
                issue.code, a.kind, a.id, b.kind, b.id, issue.area.min, issue.area.max
            ),
        )
        .at(issue.code, location));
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

// Until ordinary edits can transform a tree, never silently detach its pins.
pub(super) fn locked(net: &str) -> Error {
    Error::invalid(
        net,
        format!("Net {net} has a fixed route. Use clearNetRoute first, then retry."),
    )
    .at("fixedRoute", path(net))
}

fn guard(
    routes: &BTreeMap<String, RouteTree>,
    mut touches: impl FnMut(&str, &str) -> bool,
) -> Result<(), Error> {
    for (net, tree) in routes {
        for pin in tree.pins.keys() {
            let (id, _) = pin.split_once('.').expect("validated pin");
            if touches(id, pin) {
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
        guard(&self.routes, |id, _| uses(&self.parts, id))?;
        for (owner, def) in &self.subcircuits {
            guard(&def.routes, |id, _| uses(&def.parts, id))
                .map_err(|e| in_definition(e, owner))?;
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
        guard(&self.routes, |id, _| ids.iter().any(|s| s == id))?;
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
        guard(&self.routes, |part, pin| match op {
            Move { id, .. }
            | Rotate { id }
            | Mirror { id, .. }
            | Delete { id }
            | Rename { id, .. } => part == id,
            SetParameter { id, key, .. } => {
                part == id
                    && (self.parts[id].kind == "label"
                        || matches!(
                            key.as_str(),
                            "inputs" | "iconShape" | "zeroSequence" | "thetaOutput" | "inputCount"
                        ))
            }
            RenameLabelGroup { id, .. } => self.label_text(id).is_ok_and(|name| {
                self.label_text(part)
                    .is_ok_and(|other| label_name(name) == label_name(other))
            }),
            RotateGroup { ids } | MirrorGroup { ids, .. } | CreateSubcircuit { ids, .. } => {
                ids.iter().any(|id| id == part)
            }
            Connect { a, b } => pin == a || pin == b,
            Disconnect { pin: target } => pin == target,
            RemoveBranch { terminals, .. } | InsertInBranch { terminals, .. } => {
                terminals.iter().any(|t| pin == t)
            }
            _ => false,
        })
    }
}
