use super::{
    BTreeMap, BTreeSet, Circuit, Document, Error, Operation, Part, Placement, Serialize,
    in_definition, is_port,
};
use crate::circuit::variables::pointer_token;
use crate::circuit::{PartKind, pin_positions};
use crate::layout::{self, Point, Rect, RouteTree, Segment, Wires};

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
            let positions = pin_positions(&def.parts, &def.layout);
            normalize(&positions, &def.nets, def.bends.as_ref(), &mut def.routes)
                .map_err(|e| in_definition(e, name))?;
        }
        Ok(())
    }

    pub(super) fn normalize_sheet(&mut self) -> Result<(), Error> {
        let positions = pin_positions(&self.parts, &self.layout);
        normalize(
            &positions,
            &self.nets,
            self.bends.as_ref(),
            &mut self.routes,
        )
    }
}

fn normalize(
    positions: &BTreeMap<String, Point>,
    nets: &BTreeMap<String, Vec<String>>,
    bends: Option<&BTreeMap<String, crate::circuit::Point>>,
    routes: &mut BTreeMap<String, RouteTree>,
) -> Result<(), Error> {
    if routes.is_empty() {
        return Ok(());
    }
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
            .normalized(net, pins, positions)
            .map_err(|e| e.at("invalidRoute", path(net)))?;
    }
    Ok(())
}

// v28 -> v29: the comparator's output moved one grid unit away from its center,
// and so did the lower inputs of a rectangular sum with an even number of slots.
//
// Nets name their terminals, so connections and results never depend on this.
// Fixed routes and bends hold grid points, and the longer part can reach into
// its neighbors. A sheet keeps every placement where that leaves it as clean
// as before. Otherwise one grid line is inserted where the part grew.

/// Coordinates at or beyond `at` on `axis` move one grid unit up.
type Line = (usize, i32);

struct Grown {
    id: String,
    /// Direction in which the part grew, on the sheet.
    step: [i32; 2],
    line: Line,
}

impl Grown {
    fn find(sheet: &Circuit) -> Vec<Self> {
        let grown = |(id, part): (&String, &Part)| {
            // The new line lies just after `gap`, along the part's own axis.
            let (local, gap) = match part.input_list() {
                _ if part.kind() == PartKind::Comparator => ([1, 0], 0),
                Some(list) if !list.product && !list.round && list.rows() % 2 == 0 => ([0, 1], -1),
                _ => return None,
            };
            let place = sheet.layout.get(id).copied().unwrap_or_default();
            let step = place.orient(local);
            let axis = usize::from(step[0] == 0);
            let center = [place.x, place.y][axis];
            let line = if step[axis] > 0 {
                center.saturating_add(gap + 1)
            } else {
                center.saturating_sub(gap)
            };
            Some(Self {
                id: id.clone(),
                step,
                line: (axis, line),
            })
        };
        sheet.parts.iter().filter_map(grown).collect()
    }

    /// Where v28 had each terminal of the sheet.
    fn old_positions(sheet: &Circuit, grown: &[Self]) -> BTreeMap<String, Point> {
        let mut positions = pin_positions(&sheet.parts, &sheet.layout);
        for part in grown {
            let place = sheet.layout.get(&part.id).copied().unwrap_or_default();
            let center = [place.x, place.y].map(i64::from);
            let step = part.step.map(i64::from);
            for (pin, _, _) in sheet.parts[&part.id].pins() {
                let at = positions.get_mut(&format!("{}.{pin}", part.id)).unwrap();
                if (0..2).any(|k| (at[k] - center[k]) * step[k] > 0) {
                    *at = [at[0] - step[0], at[1] - step[1]];
                }
            }
        }
        positions
    }
}

/// The sheet of `drawing` with its wires fitted to today's terminals.
fn fit_terminals(
    drawing: &Document,
    grown: &[Grown],
    old: &BTreeMap<String, Point>,
) -> Result<Circuit, Error> {
    // Opening a file has to stay quick, and each try draws the whole sheet. One
    // that needs more tries keeps lines it might do without.
    let mut tries = (2000 / drawing.0.parts.len().max(1)).min(100);
    let mut lines = BTreeSet::new();
    let (mut best, mut problems) = fit(drawing, grown, old, &lines)?;
    // First make room for the parts that grew, then around the parts whose
    // wires are still stuck.
    for around_stuck in [false, true] {
        if problems == (0, 0) {
            break;
        }
        let mut wider = lines.clone();
        if around_stuck {
            for issue in &layout::layout(&best)?.issues {
                for target in &issue.targets {
                    let part = target.id.split('.').next().unwrap_or_default();
                    let pins = format!("{part}.");
                    let ends = || old.iter().filter(|(pin, _)| pin.starts_with(&pins));
                    for axis in 0..2 {
                        let first = ends().map(|(_, at)| at[axis]).min();
                        let after = ends().map(|(_, at)| at[axis] + 1).max();
                        let ends = [first, after].into_iter().flatten();
                        wider.extend(ends.filter_map(|at| Some((axis, i32::try_from(at).ok()?))));
                    }
                }
            }
        } else {
            let placed = |part: &&Grown| drawing.0.layout.contains_key(&part.id);
            wider.extend(grown.iter().filter(placed).map(|part| part.line));
        }
        let (sheet, left) = fit(drawing, grown, old, &wider)?;
        if left >= problems {
            continue;
        }
        // Two parts facing each other may both need room, so start from every
        // line and drop those that solve nothing, many at a time.
        (best, problems) = (sheet, left);
        let mut groups = vec![wider.difference(&lines).copied().collect::<Vec<_>>()];
        lines = wider;
        while let Some(group) = groups.pop() {
            if tries == 0 {
                break;
            }
            tries -= 1;
            let fewer = lines.iter().filter(|line| !group.contains(line));
            let fewer = fewer.copied().collect();
            let (sheet, left) = fit(drawing, grown, old, &fewer)?;
            if left <= problems {
                (best, problems, lines) = (sheet, left, fewer);
            } else if group.len() > 1 {
                let (a, b) = group.split_at(group.len() / 2);
                groups.extend([a.to_vec(), b.to_vec()]);
            }
        }
    }
    Ok(best.0)
}

/// Overlaps, then everything else the drawing reports or gave up.
type Problems = (usize, usize);

/// The sheet with `lines` inserted and its wires fitted to the terminals, and
/// the problems in its drawing.
fn fit(
    drawing: &Document,
    grown: &[Grown],
    old: &BTreeMap<String, Point>,
    lines: &BTreeSet<Line>,
) -> Result<(Document, Problems), Error> {
    let moved = |axis: usize, at: i64| {
        let before = |&&(k, line): &&Line| k == axis && i64::from(line) <= at;
        at + lines.iter().filter(before).count() as i64
    };
    let shifted = |at: Point| [moved(0, at[0]), moved(1, at[1])];
    let mut next = drawing.clone();
    let sheet = &mut next.0;
    let is_label = |id: &String| {
        sheet
            .parts
            .get(id)
            .is_some_and(|p| p.kind() == PartKind::Label)
    };
    let (labels, parts): (Vec<_>, Vec<_>) = sheet.layout.keys().cloned().partition(is_label);
    for id in &parts {
        let place = sheet.layout.get_mut(id).unwrap();
        let mut at = shifted([place.x, place.y].map(i64::from));
        // The part itself stays before its own line, or after it when turned.
        if let Some(part) = grown.iter().find(|part| part.id == *id)
            && lines.contains(&part.line)
        {
            let (axis, line) = part.line;
            let center = i64::from([place.x, place.y][axis]);
            at[axis] += i64::from(part.step[axis] < 0) - i64::from(i64::from(line) <= center);
        }
        let [x, y] = at.map(|n| i32::try_from(n).ok());
        let (Some(x), Some(y)) = (x, y) else {
            return Ok((next, (usize::MAX, 0)));
        };
        *place = Placement { x, y, ..*place };
    }
    // A label put right on a part's terminal stays on it.
    let placed = pin_positions(&sheet.parts, &sheet.layout);
    let part_pins = || {
        placed
            .iter()
            .filter(|(pin, _)| !labels.iter().any(|id| **pin == format!("{id}.p")))
    };
    let carried: BTreeMap<_, _> = part_pins().map(|(pin, at)| (old[pin], *at)).collect();
    for id in &labels {
        let from = old[&format!("{id}.p")];
        let to = carried.get(&from).copied().unwrap_or_else(|| shifted(from));
        let place = sheet.layout.get_mut(id).unwrap();
        let [x, y] = [0, 1].map(|k| i64::from([place.x, place.y][k]) + to[k] - from[k]);
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return Ok((next, (usize::MAX, 0)));
        };
        *place = Placement { x, y, ..*place };
    }
    let positions = pin_positions(&sheet.parts, &sheet.layout);
    for (pin, bend) in sheet.bends.iter_mut().flatten() {
        let mut at = shifted([bend.x, bend.y].map(i64::from));
        if let Some(&from) = old.get(pin) {
            // Keep the first leg straight when it leaves across the step.
            let from = shifted(from);
            for k in 0..2 {
                if at[k] == from[k] {
                    at[k] = positions[pin][k];
                }
            }
        }
        let [x, y] = at.map(|n| i32::try_from(n).ok());
        let (Some(x), Some(y)) = (x, y) else {
            return Ok((next, (usize::MAX, 0)));
        };
        (bend.x, bend.y) = (x, y);
    }

    let mut pending = Vec::new();
    for (net, mut tree) in std::mem::take(&mut sheet.routes) {
        tree.points.iter_mut().for_each(|at| *at = shifted(*at));
        let mut wires = Wires::from(&tree);
        if wires.slide(&positions)
            && let Ok(tree) = wires.finish(&net, &sheet.nets[&net], &positions)
        {
            sheet.routes.extend(tree.map(|tree| (net, tree)));
        } else {
            pending.push((net, tree));
        }
    }
    let mut released = 0;
    while let Some((net, tree)) = pending.pop() {
        match reroute_end(&next, &net, &tree, &positions, &pending) {
            Ok(tree) => next.0.routes.extend(tree.map(|tree| (net, tree))),
            // The connection stays. Only the drawn path becomes automatic.
            Err(_) => released += 1,
        }
    }
    let issues = layout::layout(&next)?.issues;
    let overlaps = issues.iter().filter(|i| i.code == "overlap").count();
    Ok((next, (overlaps, issues.len() - overlaps + released)))
}

fn reroute_end(
    sheet: &Document,
    net: &str,
    tree: &RouteTree,
    positions: &BTreeMap<String, Point>,
    waiting: &[(String, RouteTree)],
) -> Result<Option<RouteTree>, Error> {
    // Leave room for the parts of other wires that are still to be placed.
    let reserved: Vec<_> = waiting
        .iter()
        .flat_map(|(net_id, tree)| {
            let edges = Wires::from(tree).stationary(positions).edges;
            edges.into_iter().map(move |[from, to]| Segment {
                from,
                to,
                net_id,
                terminals: ["", ""],
            })
        })
        .collect();
    let mut wires = Wires::from(tree);
    wires.relocate(sheet, net, positions, &mut BTreeSet::new(), &[], &reserved)?;
    wires.finish(net, &sheet.0.nets[net], positions)
}

impl Circuit {
    /// v28 -> v29: fit the top-level sheet and every definition, used or not,
    /// to the terminals that moved. Returns whether a sheet had such a part.
    pub(in crate::circuit) fn fit_moved_terminals(&mut self) -> Result<bool, Error> {
        let mut changed = self.fit_sheet()?;
        let names: Vec<_> = self.subcircuits.keys().cloned().collect();
        for name in names {
            let mut body = self.body(&name)?;
            if body.fit_sheet().map_err(|e| in_definition(e, &name))? {
                self.store_body(&name, body);
                changed = true;
            }
        }
        Ok(changed)
    }

    pub(super) fn fit_sheet(&mut self) -> Result<bool, Error> {
        let grown = Grown::find(self);
        if grown.is_empty() {
            return Ok(false);
        }
        let old = Grown::old_positions(self, &grown);
        normalize(&old, &self.nets, self.bends.as_ref(), &mut self.routes)?;
        let fitted = fit_terminals(&self.drawing(), &grown, &old)?;
        self.layout = fitted.layout;
        self.bends = fitted.bends;
        self.routes = fitted.routes;
        Ok(true)
    }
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
            (None, Some(at)) => layout::junction_routes(&view, net, at).map_err(|e| {
                e.at("junctionGrid", path(net))
                    .in_scene(Rect::point(scene(at)))
            })?,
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
            if let Err(e) = check_edit(&before, &view, RouteEdit::Set(net), false, None, |e, _| e) {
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
    after: &mut Document,
    changed: &[String],
    renamed: Option<&BTreeMap<String, String>>,
    rerouted: &mut BTreeSet<String>,
    nested: &mut BTreeMap<String, BTreeSet<String>>,
    mut yielded: Option<&mut Yielded>,
) -> Result<(), Error> {
    let affected = |sheet: &Circuit, parts: &BTreeMap<String, Part>| {
        parts
            .values()
            .filter_map(|part| part.definition.as_ref())
            .any(|name| {
                changed
                    .iter()
                    .any(|target| name == target || sheet.definition_chain(name, target).is_some())
            })
    };
    let mut repair = |old: &Document, new: &mut Document, pins: &mut BTreeSet<String>| {
        let edit = match (changed, renamed) {
            ([name], Some(names)) => RouteEdit::Ports(name, names),
            _ => RouteEdit::Other,
        };
        route_edit(
            old,
            new,
            edit,
            yielded
                .as_deref_mut()
                .map_or(Routing::Strict, Routing::Yield),
            pins,
            |sheet, pins, skip| relocate(old, sheet, None, pins, skip),
            |e, _| e,
        )
    };
    // Fixed wires can be in the edited body or in one of its users.
    // Include replacements that remove the last fixed tree.
    let top = affected(&after.0, &after.0.parts);
    let owners: Vec<_> = after
        .0
        .subcircuits
        .iter()
        .filter(|(name, def)| changed.contains(name) || affected(&after.0, &def.parts))
        .map(|(name, _)| name.clone())
        .collect();
    let involved = [&before.0, &after.0].iter().any(|sheet| {
        (top && !sheet.routes.is_empty())
            || owners.iter().any(|name| {
                sheet
                    .subcircuits
                    .get(name)
                    .is_some_and(|def| !def.routes.is_empty())
            })
    });
    if !involved {
        return Ok(());
    }
    if top {
        repair(before, after, rerouted)?;
    }
    for owner in owners {
        let mut update = || -> Result<(), Error> {
            let mut new = after.scoped(&owner)?;
            let old = if before.0.subcircuits.contains_key(&owner) {
                before.scoped(&owner)?
            } else {
                Document::new()
            };
            if changed.contains(&owner) {
                // The body already has the edited or imported geometry.
                let edit = if let Some(names) = renamed {
                    RouteEdit::Parts(names)
                } else {
                    new.0.normalize_sheet()?;
                    RouteEdit::Other
                };
                check_edit(&old, &new, edit, renamed.is_some(), None, |e, _| e)?;
            } else {
                repair(&old, &mut new, nested.entry(owner.clone()).or_default())?;
            }
            after.0.subcircuits.get_mut(&owner).unwrap().routes = new.0.routes;
            Ok(())
        };
        update().map_err(|e| in_definition(e, &owner))?;
    }
    Ok(())
}

// Preserve terminal identity through explicit renames and folding.
// A local operation compares one step, while a port edit checks the whole
// batch once against the original definition and each of its users.
#[derive(Clone, Copy)]
pub(super) enum RouteEdit<'a> {
    Other,
    Set(&'a str),
    Rename(&'a str, &'a str),
    Parts(&'a BTreeMap<String, String>),
    Selection(&'a BTreeMap<String, String>),
    Ports(&'a str, &'a BTreeMap<String, String>),
}

impl RouteEdit<'_> {
    fn pin_after(&self, sheet: &Circuit, old: &str) -> Option<String> {
        let (part, pin) = old.split_once('.')?;
        let (part, pin) = match *self {
            Self::Rename(from, to) if part == from => (to, pin),
            Self::Parts(names) => (names.get(part).map_or(part, String::as_str), pin),
            Self::Selection(names) => (names.get(part)?.as_str(), pin),
            Self::Ports(name, names) if sheet.parts[part].definition.as_deref() == Some(name) => {
                (part, names.get(pin).map_or(pin, String::as_str))
            }
            _ => return Some(old.to_owned()),
        };
        Some(format!("{part}.{pin}"))
    }
}

// A singleton file net needs no wire. On a multi-pin net, only a
// component with exactly one terminal counts as an isolated pin.
fn isolated_pins<'a>(sheet: &'a Circuit, groups: &BTreeMap<&str, usize>) -> BTreeSet<&'a str> {
    let mut only_pin = BTreeMap::new();
    for pin in sheet.nets.values().filter(|pins| pins.len() >= 2).flatten() {
        only_pin
            .entry(groups[pin.as_str()])
            .and_modify(|only| *only = None)
            .or_insert(Some(pin.as_str()));
    }
    only_pin.into_values().flatten().collect()
}

// Compare within each resulting net, so an intentional cut can separate
// pins and a merge can change net IDs without losing terminal identity.
fn disconnected<'a>(
    pins: &'a [String],
    previous: &BTreeMap<String, (usize, Option<usize>)>,
    current: &BTreeMap<&str, usize>,
    newly_isolated: &BTreeSet<&str>,
    root: Option<&'a str>,
) -> Option<(&'a str, &'a str)> {
    // One representative per protected group is sufficient.
    // Prefer the drawn tree's root when naming the affected connection.
    let mut first = BTreeMap::new();
    if let Some(pin) = root
        && let Some(&group) = previous.get(pin)
    {
        first.insert(group, pin);
    }
    for pin in pins.iter().map(String::as_str) {
        let group = current[pin];
        if let Some(&old) = previous.get(pin) {
            let peer = *first.entry(old).or_insert(pin);
            if current[peer] != group {
                return Some((pin, peer));
            }
        }
    }
    // Prefer reporting a lost pair above. Even without a former peer,
    // the edit can have left a terminal isolated for the first time.
    let pin = pins.iter().find(|p| newly_isolated.contains(p.as_str()))?;
    let peer = pins.iter().find(|p| *p != pin)?;
    Some((pin, peer))
}

pub(super) enum Routing<'a> {
    Strict,
    // Prefer a fully connected fold, even if it needs a different port order.
    Connected(&'a mut Yielded),
    Yield(&'a mut Yielded),
}

// Retry only the drawing. Membership, pin order and label cuts were decided
// before this step and must never depend on which wire was released.
pub(super) fn route_edit(
    before: &Document,
    after: &mut Document,
    edit: RouteEdit,
    routing: Routing,
    rerouted: &mut BTreeSet<String>,
    repair: impl Fn(&mut Document, &mut BTreeSet<String>, &BTreeSet<String>) -> Result<(), Error>,
    failure: impl Fn(Error, Option<&str>) -> Error,
) -> Result<(), Error> {
    let allow_auto_failure = matches!(routing, Routing::Yield(_));
    let attempt = |sheet: &mut Document,
                   pins: &mut BTreeSet<String>,
                   skip: &mut BTreeSet<String>,
                   allow: bool| {
        if let Err(e) = repair(sheet, pins, skip) {
            if allow
                && e.reason == Some("routeFailed")
                && let Some(id) = &e.target_id
            {
                skip.insert(id.clone());
            }
            return Err(failure(e, None));
        }
        for id in skip.iter() {
            sheet.0.routes.remove(id);
        }
        check_edit(
            before,
            sheet,
            edit,
            allow_auto_failure,
            allow.then_some(skip),
            &failure,
        )
    };
    let mut omitted = BTreeSet::new();
    let (Routing::Connected(log) | Routing::Yield(log)) = routing else {
        return attempt(after, rerouted, &mut omitted, false);
    };
    let original = after.0.routes.clone();
    let bends = after.0.bends.clone();
    let reset = |sheet: &mut Document| {
        sheet.0.routes.clone_from(&original);
        sheet.0.bends.clone_from(&bends);
    };
    let mut pins = BTreeSet::new();
    let mut first_error = None;
    loop {
        let count = omitted.len();
        let Err(error) = attempt(after, &mut pins, &mut omitted, true) else {
            break;
        };
        if omitted.len() == count {
            return Err(first_error.unwrap_or(error));
        }
        first_error.get_or_insert(error);
        reset(after);
        pins.clear();
    }
    // A later collision can explain an earlier repair failure. Restore
    // every tree that can now be repaired without losing another one.
    if omitted.len() > 1 {
        for net in omitted.clone() {
            omitted.remove(&net);
            let mut trial = after.clone();
            let mut restored = BTreeSet::new();
            reset(&mut trial);
            if attempt(&mut trial, &mut restored, &mut omitted, false).is_ok() {
                *after = trial;
                pins = restored;
            } else {
                omitted.insert(net);
            }
        }
    }
    for net in omitted {
        log.record(&after.0, &net);
    }
    rerouted.extend(pins);
    Ok(())
}

fn check_edit(
    before: &Document,
    after: &Document,
    edit: RouteEdit,
    allow_auto_failure: bool,
    omit: Option<&mut BTreeSet<String>>,
    failure: impl Fn(Error, Option<&str>) -> Error,
) -> Result<(), Error> {
    let drawing = layout::layout(after).map_err(|e| {
        let net = e.target_id.clone().unwrap_or_default();
        failure(e.at("invalidRoute", path(&net)), None)
    })?;
    if allow_auto_failure && after.0.routes.is_empty() {
        return Ok(());
    }
    let changed = match edit {
        RouteEdit::Set(net) => Some(net),
        _ => None,
    };
    let current = drawing.pin_components();
    let mut conflicts = drawing
        .issues
        .iter()
        .filter(|i| i.code == "routeConflict")
        .peekable();
    let mut split = after
        .0
        .nets
        .iter()
        .filter(|(_, pins)| {
            pins.windows(2)
                .any(|p| current[p[0].as_str()] != current[p[1].as_str()])
        })
        .peekable();
    // Only a split or a collision needs the previous layout.
    if conflicts.peek().is_none() && split.peek().is_none() {
        return Ok(());
    }
    let old = layout::layout(before)?;
    for issue in conflicts {
        let newly_fixed =
            changed.is_some_and(|net| issue.targets.iter().any(|t| t.kind == "net" && t.id == net));
        if !newly_fixed
            && old
                .issues
                .iter()
                .any(|i| i.code == issue.code && i.targets == issue.targets && i.area == issue.area)
        {
            continue;
        }
        let [a, b] = &issue.targets;
        if let Some(skip) = omit {
            // When two fixed wires collide prefer the one that moved, not
            // whichever ID came first in the drawing.
            let moved = b.kind == "net"
                && after.0.routes.contains_key(&b.id)
                && before.0.routes.get(&a.id) == after.0.routes.get(&a.id)
                && before.0.routes.get(&b.id) != after.0.routes.get(&b.id);
            skip.insert(if moved { b.id.clone() } else { a.id.clone() });
        }
        let net = changed.unwrap_or(&a.id);
        let block = match b.kind {
            "pin" => drawing.pins.get(&b.id).map(|p| p.part_id),
            "symbol" => Some(b.id.as_str()),
            _ => None,
        };
        let mut error = Error::invalid(
            net,
            format!(
                "{}: {} {} and {} {} at {:?}..{:?} (scene). Use clearNetRoute on the fixed net, then retry.",
                issue.code, a.kind, a.id, b.kind, b.id, issue.area.min, issue.area.max
            ),
        ).at(issue.code, path(net)).in_scene(issue.area);
        error.related_ids = after.0.nets[net].clone();
        return Err(failure(error, block));
    }
    // For a soft edit protect pairs connected both before the edit and
    // in the same placement with no fixed wires. A new terminal must also
    // have a peer if automatic routing can give it one.
    let automatic = allow_auto_failure
        .then(|| layout::layout_with_routes(after, &BTreeMap::new()))
        .transpose()?;
    let auto_groups = automatic.as_ref().map(|drawing| drawing.pin_components());
    let old_groups = old.pin_components();
    let mut allowed_isolated: BTreeSet<_> = isolated_pins(&before.0, &old_groups)
        .into_iter()
        .filter_map(|id| edit.pin_after(&before.0, id))
        .collect();
    if let Some(groups) = &auto_groups {
        allowed_isolated.extend(
            isolated_pins(&after.0, groups)
                .into_iter()
                .map(str::to_owned),
        );
    }
    let new_isolations = |groups: &BTreeMap<&str, usize>| {
        let mut isolated = isolated_pins(&after.0, groups);
        isolated.retain(|p| !allowed_isolated.contains(*p));
        isolated
    };
    let newly_isolated = new_isolations(&current);
    let previous = old_groups
        .into_iter()
        .filter_map(|(id, group)| {
            let pin = edit.pin_after(&before.0, id)?;
            let auto = auto_groups
                .as_ref()
                .and_then(|groups| groups.get(pin.as_str()))
                .copied();
            Some((pin, (group, auto)))
        })
        .collect();
    for (net, pins) in split {
        let root = drawing
            .segments
            .iter()
            .find(|s| s.net_id == net)
            .map(|s| s.terminals[0]);
        let Some((a, b)) = disconnected(pins, &previous, &current, &newly_isolated, root) else {
            continue;
        };
        // A split names the victim. Only release a wire if omitting it
        // repairs this net under the same component and isolation rules.
        if let Some(skip) = omit {
            let reconnects = |routes: &_| -> Result<bool, Error> {
                let trial = layout::layout_with_routes(after, routes)?;
                let groups = trial.pin_components();
                let isolated = new_isolations(&groups);
                Ok(disconnected(pins, &previous, &groups, &isolated, None).is_none())
            };
            let mut routes = after.0.routes.clone();
            let prior = skip.len();
            for id in after.0.routes.keys() {
                let tree = routes.remove(id).unwrap();
                if reconnects(&routes)? {
                    skip.insert(id.clone());
                    break;
                }
                routes.insert(id.clone(), tree);
            }
            // Several wires may block different exits. Try freeing them
            // together, then restore every unnecessary release in route_edit.
            if skip.len() == prior
                && routes.len() > 1
                && (allow_auto_failure || reconnects(&BTreeMap::new())?)
            {
                skip.extend(routes.into_keys());
            }
        }
        let (target, location, advice) = match changed {
            Some(id) => (
                id,
                path(id),
                "Use clearNetRoute on the fixed net, then retry.",
            ),
            None => (
                net.as_str(),
                net_path(net),
                "Move the part or port clear of required bends and other wires.",
            ),
        };
        let mut error = Error::invalid(target, format!(
            "routeFailed: pin {a} at {:?} and pin {b} at {:?} (scene) are disconnected on net {net}. {advice}",
            drawing.pins[a].at, drawing.pins[b].at
        )).at("routeFailed", location).in_scene(Rect::point(drawing.pins[b].at));
        error.related_ids = vec![a.to_owned(), b.to_owned()];
        return Err(failure(error, Some(drawing.pins[b].part_id)));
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub yielded: bool,
}

// Track the destination sheet and net, including new IDs after a split or fold.
// Manual clears and undo use the same state diff but never produce this marker.
#[derive(Default)]
pub(super) struct Yielded(BTreeSet<(Option<String>, String)>);

impl Yielded {
    fn record(&mut self, sheet: &Circuit, net: &str) {
        self.0
            .insert((sheet.scope.as_ref().map(|s| s.name.clone()), net.to_owned()));
    }

    pub fn forget(&mut self, sheet: &Circuit, net: &str) {
        self.0
            .remove(&(sheet.scope.as_ref().map(|s| s.name.clone()), net.to_owned()));
    }

    pub fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    pub fn report(self, changes: &mut Vec<RouteChange>, before: &Circuit, after: &Circuit) {
        for (scope, net_id) in self.0 {
            let status = |sheet: &Circuit| match &scope {
                _ if sheet.scope.as_ref().map(|s| &s.name) == scope.as_ref() => {
                    state(sheet, &net_id)
                }
                None => "absent",
                Some(name) => sheet
                    .body(name)
                    .map_or("absent", |body| state(&body, &net_id)),
            };
            if status(after) != "auto" {
                continue;
            }
            if let Some(change) = changes
                .iter_mut()
                .find(|c| c.scope == scope && c.net_id == net_id)
            {
                change.yielded = true;
            } else {
                changes.push(RouteChange {
                    before: status(before),
                    after: "auto",
                    scope,
                    net_id,
                    rerouted_pins: vec![],
                    yielded: true,
                });
            }
        }
    }
}

pub(super) fn record_pins(
    changes: &mut [RouteChange],
    sheet: &Circuit,
    local: &BTreeSet<String>,
    nested: &BTreeMap<String, BTreeSet<String>>,
) {
    for change in changes {
        let (routes, pins) = match &change.scope {
            Some(name) if sheet.scope.is_none() => {
                let Some((definition, pins)) = sheet.subcircuits.get(name).zip(nested.get(name))
                else {
                    continue;
                };
                (&definition.routes, pins)
            }
            _ => (&sheet.routes, local),
        };
        if let Some(tree) = routes.get(&change.net_id) {
            change.rerouted_pins = tree
                .pins
                .keys()
                .filter(|p| pins.contains(*p))
                .cloned()
                .collect();
        }
    }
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
                yielded: false,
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
    for (a, b, from, to) in [
        (before, after, "fixed", "absent"),
        (after, before, "absent", "fixed"),
    ] {
        for (name, def) in &a.subcircuits {
            if !b.subcircuits.contains_key(name) {
                changes.extend(def.routes.keys().map(|net| RouteChange {
                    scope: Some(name.clone()),
                    net_id: net.clone(),
                    before: from,
                    after: to,
                    rerouted_pins: vec![],
                    yielded: false,
                }));
            }
        }
    }
    changes
}

impl Circuit {
    pub(super) fn edits_ports(&self, op: &Operation) -> bool {
        let port = |id: &String| self.parts.get(id).is_some_and(|p| is_port(&p.kind));
        match op {
            Operation::Add { kind, .. } => PartKind::parse(kind).is_some_and(PartKind::is_port),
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
    omitted: &BTreeSet<String>,
) -> Result<(), Error> {
    use Operation::*;
    match op {
        Connect {
            a,
            b,
            via_grid,
            attach_a,
            attach_b,
        } => join(
            before,
            after,
            [a, b],
            via_grid.as_deref(),
            [attach_a.as_deref(), attach_b.as_deref()],
            rerouted,
        ),
        MoveJunction { net_id, .. } | DragSegment { net_id, .. } => {
            direct(before, after, net_id, op, rerouted)
        }
        Disconnect { .. } | Delete { .. } | RemoveBranch { .. } | InsertInBranch { .. } => {
            let positions = pin_positions(&after.0.parts, &after.0.layout);
            for (old, tree) in &before.0.routes {
                if before.0.nets.get(old) == after.0.nets.get(old) {
                    continue;
                }
                after.0.routes.remove(old);
                for (net, pins) in &after.0.nets {
                    if omitted.contains(net) || !pins.iter().any(|p| tree.pins.contains_key(p)) {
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
                    if let Some(tree) = wires
                        .finish(net, pins, &positions)
                        .map_err(|e| failed(e, net))?
                    {
                        after.0.routes.insert(net.clone(), tree);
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
        | DetachSubcircuit { .. }
        | SetParameter { .. } => relocate(before, after, Some(op), rerouted, omitted),
        _ => Ok(()),
    }
}

// The cut and terminal order stay the same for every candidate. Only the
// position of the new part and the two wire ends depend on the placement.
pub(super) fn place_insert(
    before: &Document,
    after: &mut Document,
    op: &Operation,
    id: &str,
    yielded: &mut Yielded,
) -> Result<(), Error> {
    let Operation::InsertInBranch { from, to, .. } = op else {
        unreachable!()
    };
    let check = |sheet: &mut Document| {
        adapt(before, sheet, op, &mut BTreeSet::new(), &BTreeSet::new())?;
        check_edit(before, sheet, RouteEdit::Other, false, None, |e, _| e)
    };
    match check(after) {
        Err(e) if matches!(e.reason, Some("routeConflict" | "routeFailed")) => (),
        result => return result,
    };

    let axis = usize::from(from[0] == to[0]);
    let low = from[axis].min(to[axis]) / layout::GRID_PITCH;
    let high = from[axis].max(to[axis]) / layout::GRID_PITCH;
    let center = after.0.layout[id];
    let kind = after.0.parts[id].kind.known().expect("inserted part");
    let mid = i64::from(if axis == 0 { center.x } else { center.y });
    // The original midpoint rounds up, so try the lower coordinate first
    // at each distance. Both pins must fit inside the selected segment.
    for offset in 1..=(high - low) / 2 {
        for at in [mid - offset, mid + offset] {
            if at <= low || at >= high {
                continue;
            }
            let Ok(at) = i32::try_from(at) else { continue };
            let mut placement = center;
            if axis == 0 {
                placement.x = at;
            } else {
                placement.y = at;
            }
            if layout::series_part_overlap(before, kind, placement, [*from, *to]).is_some() {
                continue;
            }
            after.0.routes.clone_from(&before.0.routes);
            *after.0.layout.get_mut(id).unwrap() = placement;
            if check(after).is_ok() {
                return Ok(());
            }
        }
    }
    // All fixed placements failed. Retry the original split at the midpoint.
    *after.0.layout.get_mut(id).unwrap() = center;
    after.0.routes.clone_from(&before.0.routes);
    route_edit(
        before,
        after,
        RouteEdit::Other,
        Routing::Yield(yielded),
        &mut BTreeSet::new(),
        |sheet, pins, skip| adapt(before, sheet, op, pins, skip),
        |e, _| e,
    )
}

fn relocate(
    before: &Document,
    after: &mut Document,
    op: Option<&Operation>,
    rerouted: &mut BTreeSet<String>,
    omitted: &BTreeSet<String>,
) -> Result<(), Error> {
    use Operation::*;
    let positions = pin_positions(&after.0.parts, &after.0.layout);
    let mut partial = Vec::new();
    // Port renames have already updated the keys on the old geometry.
    let renamed = op.is_none().then(|| after.0.routes.clone());
    for (net, tree) in renamed.as_ref().unwrap_or(&before.0.routes) {
        if omitted.contains(net) {
            after.0.routes.remove(net);
            continue;
        }
        let all_selected = |ids: &[String]| {
            tree.pins
                .keys()
                .all(|p| ids.iter().any(|id| id == p.split_once('.').unwrap().0))
        };
        let transform = match op {
            Some(RotateGroup { ids }) if all_selected(ids) => Some(super::LayoutTransform::Rotate),
            Some(MirrorGroup { ids, axis }) if all_selected(ids) => {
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
        if (transform.is_some() || matches!(op, Some(Move { .. })))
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
            wires.edges.contains(&[seg.from, seg.to]) || wires.edges.contains(&[seg.to, seg.from])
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

fn scene(grid: [i32; 2]) -> Point {
    grid.map(|n| i64::from(n) * layout::GRID_PITCH)
}

fn rejected(net: &str, message: impl std::fmt::Display) -> Error {
    Error::invalid(
        net,
        format!("{message}. Check layout and select a clear segment or a different grid point."),
    )
    .at("routeFailed", path(net))
}

fn select(drawing: &layout::Layout, net: &str, s: &super::SegmentSelector) -> Result<usize, Error> {
    let error = |why: &str| {
        rejected(
            net,
            format!("{why} on {net} at {:?}..{:?} (scene)", s.from, s.to),
        )
        .in_scene(Rect::between(s.from, s.to))
    };
    let i = drawing
        .select_segment(&s.terminals, s.from, s.to)
        .map_err(|e| {
            let mut result = error(&e.message);
            if e.scene_area.is_some() {
                result.scene_area = e.scene_area;
            }
            result
        })?;
    if drawing.segments[i].net_id != net || s.net_id.as_deref().is_some_and(|id| id != net) {
        return Err(error("Segment belongs to another net"));
    }
    Ok(i)
}

fn direct(
    before: &Document,
    after: &mut Document,
    net: &str,
    op: &Operation,
    rerouted: &mut BTreeSet<String>,
) -> Result<(), Error> {
    after.0.clear_route(net).map_err(|mut error| {
        let (location, area) = match op {
            Operation::MoveJunction { at_grid, to_grid, .. } => (
                format!("{at_grid:?} to {to_grid:?} (grid)"),
                Rect::point(scene(*at_grid)),
            ),
            Operation::DragSegment { segment, .. } => (
                format!("{:?}..{:?} (scene)", segment.from, segment.to),
                Rect::between(segment.from, segment.to),
            ),
            _ => unreachable!(),
        };
        error = error.in_scene(area);
        error.message.push_str(&format!(" for the edit at {location}."));
        error.with_hint("Query layout again in the current scope and reselect the net and the junction or segment.")
    })?;
    let drawing = layout::layout(before)?;
    let mut wires = drawing
        .net_wires(net, &before.0.nets[net])
        .map_err(|e| e.at("routeFailed", path(net)))?;
    let tree = match op {
        Operation::DragSegment {
            segment,
            delta_grid,
            ..
        } => {
            select(&drawing, net, segment)?;
            let positions = pin_positions(&after.0.parts, &after.0.layout);
            let mut candidate = [segment.from, segment.to];
            let axis = usize::from(segment.from[1] == segment.to[1]);
            for point in &mut candidate {
                point[axis] += i64::from(*delta_grid) * layout::GRID_PITCH;
            }
            let fail = |why: &str| {
                rejected(
                    net,
                    format!(
                        "Cannot drag {:?}..{:?} (scene) by {delta_grid} grid units: {why}",
                        segment.from, segment.to
                    ),
                )
                .in_scene(Rect::between(candidate[0], candidate[1]))
            };
            wires
                .drag(
                    [segment.from, segment.to],
                    i64::from(*delta_grid) * layout::GRID_PITCH,
                )
                .map_err(fail)?;
            wires
                .finish(net, &after.0.nets[net], &positions)
                .map_err(|e| fail(&e.message))?
                .ok_or_else(|| fail("no wire remains"))?
        }
        Operation::MoveJunction {
            at_grid, to_grid, ..
        } => {
            let at = scene(*at_grid);
            let fail = |why: &str| {
                rejected(
                    net,
                    format!("Cannot move junction {at_grid:?} to {to_grid:?} (grid): {why}"),
                )
                .in_scene(Rect::point(scene(*to_grid)))
            };
            if !drawing
                .junctions
                .iter()
                .any(|j| j.net_id == net && j.at == at)
                || wires.pins.values().any(|&p| p == at)
            {
                return Err(fail("expected a current junction without terminals"));
            }
            if let Some(issue) = drawing.issues.iter().find(|i| {
                i.code == "routeConflict"
                    && i.targets.iter().any(|t| t.kind == "net" && t.id == net)
            }) {
                return Err(fail(&format!(
                    "resolve conflict at {:?}..{:?} (scene) first",
                    issue.area.min, issue.area.max
                ))
                .in_scene(issue.area));
            }
            wires
                .move_junction(after, net, at, scene(*to_grid), rerouted)?
                .ok_or_else(|| {
                    fail("no disjoint paths to the neighboring junctions and terminals")
                })?
        }
        _ => unreachable!(),
    };
    after.0.routes.insert(net.into(), tree);
    Ok(())
}

fn join(
    before: &Document,
    after: &mut Document,
    [a, b]: [&str; 2],
    via: Option<&[[i32; 2]]>,
    attachments: [Option<&super::Attachment>; 2],
    rerouted: &mut BTreeSet<String>,
) -> Result<(), Error> {
    let old = &before.0;
    let sides = [a, b].map(|pin| old.net_of(pin));
    let explicit = via.is_some() || attachments.iter().any(Option::is_some);
    if a == b || sides[0].is_some() && sides[0] == sides[1] {
        if !explicit {
            return Ok(());
        }
        let drawing = layout::layout(before)?;
        let target = sides[0].unwrap_or(a);
        return Err(Error::invalid(target,format!(
            "{a} at {:?} and {b} at {:?} (scene) are already connected. Use moveJunction or dragSegment on the existing wire.",
            drawing.pins[a].at,drawing.pins[b].at
        )).at("routeFailed",path(target)).in_scene(Rect::point(drawing.pins[b].at)));
    }
    let fixed = sides
        .into_iter()
        .flatten()
        .find(|id| old.routes.contains_key(*id));
    if !explicit && fixed.is_none() {
        return Ok(());
    }
    let net = after.0.net_of(a).unwrap().to_owned();
    let fixed = fixed.unwrap_or(&net);
    let drawing = layout::layout(before)?;
    let mut ends = [None, None];
    for (i, item) in attachments.into_iter().enumerate() {
        let Some(item) = item else { continue };
        let s = &item.segment;
        let pin = [a, b][i];
        let point = scene(item.grid);
        let id = sides[i].ok_or_else(|| {
            rejected(
                pin,
                format!(
                    "Unconnected terminal {pin} has no segment at {:?} (grid)",
                    item.grid
                ),
            )
            .in_scene(Rect::point(point))
        })?;
        let index = select(&drawing, id, s)?;
        if !drawing.can_attach(&drawing.segments[index], point) {
            return Err(rejected(
                id,
                format!(
                    "Attachment of {pin} at {:?} (grid) is outside the segment or on a jump",
                    item.grid
                ),
            )
            .in_scene(Rect::point(point)));
        }
        ends[i] = Some(point);
    }
    if let Some(jump) = drawing.jumps.iter().find(|j| {
        sides.contains(&Some(j.horizontal_net_id)) && sides.contains(&Some(j.vertical_net_id))
    }) {
        if explicit {
            return Err(rejected(
                &net,
                format!(
                    "Cannot join {} and {} across their jump at {:?} (scene). Move the crossing first",
                    jump.horizontal_net_id, jump.vertical_net_id, jump.at
                ),
            ).in_scene(Rect::point(jump.at)));
        }
        let targets = if sides
            .into_iter()
            .flatten()
            .all(|net| old.routes.contains_key(net))
        {
            format!(
                "both {} and {}",
                jump.horizontal_net_id, jump.vertical_net_id
            )
        } else {
            fixed.to_owned()
        };
        return Err(Error::invalid(fixed, format!(
            "Cannot join net {} and net {} across their jump at {:?} (scene). Avoid the crossing or use clearNetRoute on {targets} before connecting to allow automatic routing.",
            jump.horizontal_net_id, jump.vertical_net_id, jump.at
        )).at("routeFailed", path(fixed)).in_scene(Rect::point(jump.at)));
    }
    let side = |pin: &str, id: Option<&str>| -> Result<Wires, Error> {
        if let Some(id) = id {
            if let Some(tree) = old.routes.get(id) {
                return Ok(Wires::from(tree));
            }
            drawing
                .net_wires(id, &old.nets[id])
                .map_err(|e| e.at("routeFailed", path(id)))
        } else {
            let mut wires = Wires::default();
            wires.pins.insert(pin.into(), drawing.pins[pin].at);
            Ok(wires)
        }
    };
    let mut wires = side(a, sides[0])?;
    let other = side(b, sides[1])?;
    for id in sides.into_iter().flatten() {
        after.0.routes.remove(id);
    }
    after.0.clear_route(&net)?;
    if explicit {
        let via: Vec<_> = via.unwrap_or_default().iter().copied().map(scene).collect();
        wires
            .join_at(other, after, &net, &drawing.jumps, ends, &via)
            .map_err(|e| {
                let mut result = rejected(&net, e.message);
                result.scene_area = e.scene_area;
                result
            })?;
    } else {
        wires
            .join(other, after, &net, &drawing.jumps, false)
            .map_err(|e| failed(e, fixed))?;
    }
    let positions = pin_positions(&after.0.parts, &after.0.layout);
    if let Some(t) = wires
        .finish(&net, &after.0.nets[&net], &positions)
        .map_err(|e| failed(e, fixed))?
    {
        after.0.routes.insert(net, t);
        for (pin, id) in [(a, sides[0]), (b, sides[1])] {
            if id.is_none() || explicit && id.is_some_and(|n| old.nets[n].len() == 1) {
                rerouted.insert(pin.into());
            }
        }
    } else if explicit {
        return Err(rejected(
            &net,
            format!("No distinct terminal positions for {a} and {b}"),
        ));
    }
    Ok(())
}

// The circuit edit has already decided the file nets. Group the surviving
// trees by a real terminal, never by a port, a label, or an old net ID.
pub(super) fn rebuild(
    sheet: &mut Document,
    mut pieces: Vec<Wires>,
    rerouted: &mut BTreeSet<String>,
    omitted: &BTreeSet<String>,
) -> Result<(), Error> {
    let positions = pin_positions(&sheet.0.parts, &sheet.0.layout);
    for tree in std::mem::take(&mut sheet.0.routes).values() {
        pieces.push(Wires::from(tree));
    }
    let mut groups = BTreeMap::<String, Vec<Wires>>::new();
    for mut piece in pieces {
        piece.pins.retain(|p, _| positions.contains_key(p));
        let Some(pin) = piece.pins.keys().next() else {
            continue;
        };
        let net = sheet.0.net_of(pin).expect("retained terminal").to_owned();
        piece.prune();
        groups.entry(net).or_default().push(piece);
    }
    // Install intact trees first so the bridges respect them. Keep a
    // single terminal until all new ports and other pieces have joined.
    let mut pending = Vec::new();
    for (net, mut pieces) in groups {
        if omitted.contains(&net) {
            sheet.0.clear_route(&net)?;
            continue;
        }
        let pins = &sheet.0.nets[&net];
        let wires = pieces.remove(0);
        for pin in pins {
            if !wires.pins.contains_key(pin) && !pieces.iter().any(|w| w.pins.contains_key(pin)) {
                let at = positions[pin].map(|n| n * layout::GRID_PITCH);
                pieces.push(Wires {
                    edges: vec![],
                    pins: BTreeMap::from([(pin.clone(), at)]),
                });
                rerouted.insert(pin.clone());
            }
        }
        if !pieces.is_empty() {
            sheet.0.clear_route(&net)?;
            pending.push((net, wires, pieces));
        } else if let Some(tree) = wires
            .finish(&net, pins, &positions)
            .map_err(|e| failed(e, &net))?
        {
            sheet.0.routes.insert(net, tree);
        }
    }
    // Account for the labels of the newly placed block and its ports.
    for (net, mut wires, pieces) in pending {
        for other in pieces {
            wires.join(other, sheet, &net, &[], true).map_err(|mut e| {
                e.related_ids = sheet.0.nets[&net].clone();
                failed(e, &net)
            })?;
        }
        if let Some(tree) = wires
            .finish(&net, &sheet.0.nets[&net], &positions)
            .map_err(|e| failed(e, &net))?
        {
            sheet.0.routes.insert(net, tree);
        }
    }
    Ok(())
}
