use super::{
    Axis, Board, GRID_PITCH, Issue, JUMP_RADIUS, Jump, Junction, Layout, MAX_EXPANDED, Occupied,
    Point, Rect, Segment, Target, Tree, collect_segments, jump_envelope, scene, straight_axis,
};
use crate::circuit::Error;
use std::collections::{BTreeMap, BTreeSet};

/// Orthogonal tree in grid coordinates. Indices are local to this tree.
/// The document's file net owns the terminals and their positions.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct RouteTree {
    pub points: Vec<Point>,
    pub edges: Vec<[usize; 2]>,
    #[serde(deserialize_with = "crate::circuit::unique_map")]
    pub pins: BTreeMap<String, usize>,
}

impl RouteTree {
    pub(crate) fn normalized(
        &self,
        net: &str,
        terminals: &[String],
        positions: &BTreeMap<String, Point>,
    ) -> Result<Self, Error> {
        let invalid = |message: String| Error::invalid(net, format!("routes.{net}.{message}"));
        let mut seen = BTreeSet::new();
        for (i, &point) in self.points.iter().enumerate() {
            // A search can traverse the grid span once per expansion plus
            // the remaining two-axis estimate. Leave one cell on either side.
            const LIMIT: i64 = i64::MAX / GRID_PITCH / 2 / (MAX_EXPANDED as i64 + 2) - 1;
            if point.iter().any(|&n| !(-LIMIT..=LIMIT).contains(&n)) {
                return Err(invalid(format!(
                    "points[{i}] {point:?} is out of grid range"
                )));
            }
            if !seen.insert(point) {
                return Err(invalid(format!("points[{i}] duplicates {point:?}")));
            }
        }

        let mut pinned = BTreeSet::new();
        for id in terminals {
            let expected = positions[id];
            let Some(&index) = self.pins.get(id) else {
                return Err(invalid(format!("pins missing {id} at {expected:?}")));
            };
            if self.points.get(index) != Some(&expected) {
                return Err(invalid(format!(
                    "pins.{id} must reference {expected:?}, got points[{index}]"
                )));
            }
            pinned.insert(index);
        }
        if let Some(id) = self.pins.keys().find(|id| !terminals.contains(id)) {
            return Err(invalid(format!("pins.{id} is not a terminal of this net")));
        }
        if pinned.len() < 2 {
            return Err(invalid(
                "pins need at least two distinct terminal positions".into(),
            ));
        }

        let mut neighbors = vec![BTreeSet::new(); self.points.len()];
        for (i, &[a, b]) in self.edges.iter().enumerate() {
            let (Some(&p), Some(&q)) = (self.points.get(a), self.points.get(b)) else {
                return Err(invalid(format!(
                    "edges[{i}] [{a}, {b}] references a missing point"
                )));
            };
            let error = |why| invalid(format!("edges[{i}] {p:?} to {q:?} {why}"));
            if a == b {
                return Err(error("has zero length"));
            }
            if p[0] != q[0] && p[1] != q[1] {
                return Err(error("is diagonal"));
            }
            if !neighbors[a].insert(b) {
                return Err(error("is a duplicate"));
            }
            neighbors[b].insert(a);
            let wire = Rect::between(p, q);
            for &[u, v] in &self.edges[..i] {
                let other = Rect::between(self.points[u], self.points[v]);
                if let Some(contact) = wire.intersection(other) {
                    if contact.min != contact.max {
                        return Err(error("overlaps another edge"));
                    }
                    if ![u, v].contains(&a) && ![u, v].contains(&b) {
                        return Err(invalid(format!(
                            "edges[{i}] touches another edge at {:?} without a shared endpoint",
                            contact.min
                        )));
                    }
                }
            }
        }
        let mut visited = vec![false; self.points.len()];
        let mut pending = vec![(0, 0)];
        while let Some((i, parent)) = pending.pop() {
            if visited[i] {
                return Err(invalid(format!(
                    "points[{i}] {:?} lies on a cycle",
                    self.points[i]
                )));
            }
            visited[i] = true;
            pending.extend(
                neighbors[i]
                    .iter()
                    .filter(|&&j| j != parent)
                    .map(|&j| (j, i)),
            );
        }

        // Splice only unpinned straight vertices. The two retained neighbors
        // also stay collinear when several consecutive vertices disappear.
        let mut keep = Vec::new();
        for (i, &p) in self.points.iter().enumerate() {
            if !visited[i] {
                return Err(invalid(format!("points[{i}] {p:?} is disconnected")));
            }
            if !pinned.contains(&i) {
                if neighbors[i].len() == 1 {
                    return Err(invalid(format!(
                        "points[{i}] {p:?} is a leaf without a terminal"
                    )));
                }
                if neighbors[i].len() == 2 {
                    let a = *neighbors[i].first().unwrap();
                    let b = *neighbors[i].last().unwrap();
                    if (0..2).any(|k| self.points[a][k] == self.points[b][k]) {
                        neighbors[a].remove(&i);
                        neighbors[b].remove(&i);
                        neighbors[a].insert(b);
                        neighbors[b].insert(a);
                        continue;
                    }
                }
            }
            keep.push(i);
        }
        keep.sort_unstable_by_key(|&i| {
            let [x, y] = self.points[i];
            (y, x)
        });
        let mut index = vec![0; self.points.len()];
        for (new, &old) in keep.iter().enumerate() {
            index[old] = new;
        }
        let mut edges = Vec::new();
        for &i in &keep {
            for &j in &neighbors[i] {
                if index[i] < index[j] {
                    edges.push([index[i], index[j]]);
                }
            }
        }
        edges.sort_unstable();
        Ok(Self {
            points: keep.iter().map(|&i| self.points[i]).collect(),
            edges,
            pins: self
                .pins
                .iter()
                .map(|(id, &i)| (id.clone(), index[i]))
                .collect(),
        })
    }
}

pub(in crate::layout) fn draw_fixed<'a>(
    net: &'a str,
    terminals: &'a [String],
    route: &RouteTree,
    layout: &mut Layout<'a>,
) -> usize {
    let mut tree = Tree::new();
    for &[a, b] in &route.edges {
        let [p, q] = [a, b].map(|i| scene(route.points[i]));
        tree.entry(p).or_default().push(q);
        tree.entry(q).or_default().push(p);
    }
    let mut attached: BTreeMap<Point, Vec<&str>> = BTreeMap::new();
    for id in terminals {
        attached.entry(layout.pins[id].at).or_default().push(id);
    }
    let root = terminals
        .iter()
        .min_by_key(|id| (route.pins[*id], *id))
        .unwrap();
    let mut turns = 0;
    for (&point, neighbors) in &mut tree {
        // Canonical edges visit neighbors in (y,x) order. collect_segments
        // pushes them onto a stack, so push the last child first.
        neighbors.reverse();
        if neighbors.len() + attached.get(&point).map_or(0, Vec::len) >= 3 {
            layout.junctions.push(Junction {
                at: point,
                net_id: net,
            });
        }
        if neighbors.len() == 2 && straight_axis(point, neighbors).is_none() {
            turns += 1;
        }
    }
    collect_segments(
        &tree,
        &attached,
        &BTreeSet::new(),
        layout.pins[root].at,
        root,
        net,
        &mut layout.segments,
    );
    turns
}

pub(in crate::layout) fn label_clearance(segments: &[Segment]) -> Vec<Rect> {
    let mut reserved = Vec::new();
    for (i, wire) in segments.iter().enumerate() {
        let bounds = Rect::between(wire.from, wire.to);
        reserved.push(bounds);
        for other in &segments[..i] {
            if wire.net_id != other.net_id
                && let Some(area) = bounds.intersection(Rect::between(other.from, other.to))
                && area.min == area.max
                && ![wire.from, wire.to, other.from, other.to].contains(&area.min)
            {
                reserved.push(jump_envelope(area.min));
            }
        }
    }
    reserved
}

impl<'a> Board<'a, '_> {
    pub(super) fn reserve_fixed(
        &mut self,
        segments: &[Segment<'a>],
        jumps: &mut Vec<Jump<'a>>,
        issues: &mut Vec<Issue>,
    ) {
        let mut conflict = |net, target, area| {
            issues.push(Issue {
                code: "routeConflict",
                targets: [Target::new("net", net), target],
                area,
            })
        };
        // Sample all fixed wires on the same sparse grid as automatic paths.
        // Endpoints include every turn, branch and attached terminal.
        let mut contacts: BTreeMap<Point, BTreeMap<&str, Option<Axis>>> = BTreeMap::new();
        for wire in segments {
            let axis = Axis::between(wire.from, wire.to);
            let bounds = Rect::between(wire.from, wire.to);
            for obstacle in self.obstacles {
                if let Some(area) = bounds.intersection(obstacle.bounds)
                    && !self.allows_contact(bounds, axis, obstacle, area)
                {
                    conflict(wire.net_id, obstacle.target.clone(), area);
                }
            }
            let along = axis as usize;
            let coords = if axis == Axis::Horizontal {
                &self.grid.x
            } else {
                &self.grid.y
            };
            let start = coords.partition_point(|&n| n < bounds.min[along]);
            let end = coords.partition_point(|&n| n <= bounds.max[along]);
            for &n in &coords[start..end] {
                let mut at = wire.from;
                at[along] = n;
                let inside = at != wire.from && at != wire.to;
                contacts
                    .entry(at)
                    .or_default()
                    .insert(wire.net_id, inside.then_some(axis));
            }
        }
        for (at, runs) in contacts {
            let area = Rect::point(at);
            let mut clear = self.jump_fits(at);
            for &net in runs.keys() {
                if let Some(pins) = self.pins.get(&at) {
                    for &(id, pin) in pins {
                        if pin.net_id != Some(net) {
                            clear = false;
                            conflict(net, Target::new("pin", id), area);
                        }
                    }
                }
                if let Some(bends) = self.bends.get(&at) {
                    for other in bends {
                        clear = false;
                        conflict(net, Target::new("net", other), area);
                    }
                }
            }
            let (&net, &axis) = runs.first_key_value().unwrap();
            let crossable = if runs.len() == 1 && clear { axis } else { None };
            self.wires.insert(at, Occupied { net, crossable });
            if runs.len() == 2 && clear {
                let (&other, &other_axis) = runs.last_key_value().unwrap();
                if let (Some(a), Some(b)) = (axis, other_axis)
                    && a != b
                {
                    let (horizontal_net_id, vertical_net_id) = if a == Axis::Horizontal {
                        (net, other)
                    } else {
                        (other, net)
                    };
                    jumps.push(Jump {
                        at,
                        radius: JUMP_RADIUS,
                        horizontal_net_id,
                        vertical_net_id,
                    });
                    continue;
                }
            }
            for (i, &first) in runs.keys().enumerate() {
                for second in runs.keys().skip(i + 1) {
                    conflict(first, Target::new("net", second), area);
                }
            }
        }
    }
}
