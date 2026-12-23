//! Work in scene coordinates while editing. A pruned side may temporarily
//! consist of just one terminal. Only complete trees go back into the file.
use super::{
    Axis, Board, Cost, Document, GRID_PITCH, Grid, Jump, Point, Rect, RouteTree, Segment, estimate,
    prepare_board, scene,
};
use crate::circuit::Error;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default)]
pub(crate) struct Wires {
    pub edges: Vec<[Point; 2]>,
    pub pins: BTreeMap<String, Point>,
}

impl From<&RouteTree> for Wires {
    fn from(tree: &RouteTree) -> Self {
        let at = |i: usize| scene(tree.points[i]);
        Self {
            edges: tree.edges.iter().map(|e| e.map(at)).collect(),
            pins: tree.pins.iter().map(|(p, &i)| (p.clone(), at(i))).collect(),
        }
    }
}

impl Wires {
    pub(super) fn points(&self) -> impl Iterator<Item = Point> + '_ {
        self.edges
            .iter()
            .flatten()
            .chain(self.pins.values())
            .copied()
    }

    pub fn finish(
        mut self,
        net: &str,
        pins: &[String],
        positions: &BTreeMap<String, Point>,
    ) -> Result<Option<RouteTree>, Error> {
        self.pins.retain(|p, _| pins.contains(p));
        if self.pins.values().collect::<BTreeSet<_>>().len() < 2 {
            return Ok(None);
        }
        self.prune();
        let points: Vec<_> = self.points().collect::<BTreeSet<_>>().into_iter().collect();
        let index = |p| points.binary_search(&p).unwrap();
        let tree = RouteTree {
            edges: self.edges.iter().map(|e| e.map(index)).collect(),
            pins: self
                .pins
                .into_iter()
                .map(|(id, p)| (id, index(p)))
                .collect(),
            points: points.iter().map(|p| p.map(|v| v / GRID_PITCH)).collect(),
        };
        tree.normalized(net, pins, positions).map(Some)
    }

    pub(crate) fn prune(&mut self) {
        // Repeatedly strip unpinned leaves, including the discarded side
        // of a cut. The file normalizer then splices straight vertices.
        let mut degree = BTreeMap::new();
        for p in self.points() {
            *degree.entry(p).or_insert(0) += 1;
        }
        loop {
            let count = self.edges.len();
            self.edges.retain(|[a, b]| {
                if degree[a] <= 1 || degree[b] <= 1 {
                    *degree.get_mut(a).unwrap() -= 1;
                    *degree.get_mut(b).unwrap() -= 1;
                    false
                } else {
                    true
                }
            });
            if count == self.edges.len() {
                break;
            }
        }
    }

    pub fn stationary(mut self, positions: &BTreeMap<String, Point>) -> Self {
        self.pins.retain(|id, at| *at == scene(positions[id]));
        self.prune();
        self
    }

    pub(super) fn samples(&self, grid: &Grid) -> BTreeSet<Point> {
        let mut set: BTreeSet<_> = self.pins.values().copied().collect();
        for &[a, b] in &self.edges {
            let k = Axis::between(a, b) as usize;
            let coords = if k == 0 { &grid.x } else { &grid.y };
            let bounds = Rect::between(a, b);
            for &v in &coords[coords.partition_point(|&v| v < bounds.min[k])
                ..coords.partition_point(|&v| v <= bounds.max[k])]
            {
                let mut p = a;
                p[k] = v;
                set.insert(p);
            }
        }
        set
    }

    fn attach(&mut self, at: Point) -> bool {
        let Some(i) = self
            .edges
            .iter()
            .position(|&[a, b]| Rect::between(a, b).intersection(Rect::point(at)).is_some())
        else {
            return false;
        };
        let [a, b] = self.edges[i];
        if at != a && at != b {
            self.edges[i] = [a, at];
            self.edges.push([at, b]);
        }
        true
    }

    fn splice(&mut self, other: &Self, path: &[Point]) {
        self.edges.extend_from_slice(&other.edges);
        self.pins.extend(other.pins.clone());
        self.attach(path[0]);
        self.attach(*path.last().unwrap());
        self.edges.extend(path.windows(2).map(|p| [p[0], p[1]]));
    }

    // A single pin is an endpoint, never a T. On a tree only free wire
    // points qualify. Keep ineligible points in avoid so the path cannot
    // pass through a retained segment on its way to a different target.
    fn bridge(
        &mut self,
        other: &Self,
        board: &Board,
        net: &str,
        jumps: &[Jump],
        ends: [Option<Point>; 2],
        via: &[Point],
    ) -> bool {
        let mut starts = self.samples(&board.grid);
        let mut goals = other.samples(&board.grid);
        let mut avoid: BTreeSet<_> = starts.union(&goals).copied().collect();
        let free = |p: &Point| {
            !board.pins.contains_key(p)
                && !board.wires.contains_key(p)
                && !jumps.iter().any(|jump| jump.at == *p)
        };
        if !self.edges.is_empty() {
            starts.retain(free);
        }
        if !other.edges.is_empty() {
            goals.retain(free);
        }
        for (points, at) in [&mut starts, &mut goals].into_iter().zip(ends) {
            if let Some(p) = at {
                *points = BTreeSet::from([p]);
            }
        }
        if !via.is_empty() {
            if !via.iter().all(|&p| avoid.insert(p)) {
                return false;
            }
            let paths = super::direct::through(board, net, &starts, &goals, via, &avoid);
            return self.choose_bridge(other, net, paths);
        }
        if starts.len() > goals.len() {
            std::mem::swap(&mut starts, &mut goals);
        }
        let mut best: Option<Cost> = None;
        let mut paths = Vec::new();
        for start in starts {
            let lead = board.leads.get(&start).and_then(|a| a.first()).copied();
            let mut remaining = goals.clone();
            // search returns the cheapest attachment. Only revisit goals
            // whose unobstructed lower bound can still match that cost.
            loop {
                if let Some(limit) = best {
                    remaining
                        .retain(|&goal| estimate((start, None), lead, goal, [false; 2]) <= limit);
                }
                let Some((cost, path)) =
                    board.search(net, (start, None), None, lead, &remaining, &avoid)
                else {
                    break;
                };
                if best.is_some_and(|b| cost > b) {
                    break;
                }
                if best != Some(cost) {
                    best = Some(cost);
                    paths.clear();
                }
                remaining.remove(path.last().unwrap());
                paths.push(path);
            }
        }
        self.choose_bridge(other, net, paths)
    }

    fn choose_bridge(&mut self, other: &Self, net: &str, paths: Vec<Vec<Point>>) -> bool {
        // Use the same tie break as junction_routes, after splicing away
        // any obsolete collinear junctions. Never compare raw path order.
        if paths.len() == 1 {
            self.splice(other, &paths[0]);
            return true;
        }
        let chosen = paths
            .into_iter()
            .filter_map(|path| {
                let mut candidate = self.clone();
                candidate.splice(other, &path);
                let pins: Vec<_> = candidate.pins.keys().cloned().collect();
                let positions = candidate
                    .pins
                    .iter()
                    .map(|(p, at)| (p.clone(), at.map(|v| v / GRID_PITCH)))
                    .collect();
                let tree = candidate.finish(net, &pins, &positions).ok()??;
                Some((tree.points, tree.edges, path))
            })
            .min();
        if let Some((_, _, path)) = chosen {
            self.splice(other, &path);
            return true;
        }
        false
    }

    pub fn join(
        &mut self,
        other: Self,
        document: &Document,
        net: &str,
        jumps: &[Jump],
        keep_labels: bool,
    ) -> Result<(), Error> {
        let points = self.points().chain(other.points()).collect();
        if board_for(document, points, jumps, &[], keep_labels, |board| {
            self.bridge(&other, board, net, jumps, [None; 2], &[])
        })? {
            return Ok(());
        }
        Err(Error::invalid(
            net,
            format!(
                "Cannot join {net} near {:?} and {:?} (scene)",
                self.pins.values().next().unwrap(),
                other.pins.values().next().unwrap()
            ),
        )
        .in_scene(Rect::point(*other.pins.values().next().unwrap())))
    }

    pub fn join_at(
        &mut self,
        other: Self,
        document: &Document,
        net: &str,
        jumps: &[Jump],
        ends: [Option<Point>; 2],
        via: &[Point],
    ) -> Result<(), Error> {
        let points = self
            .points()
            .chain(other.points())
            .chain(ends.into_iter().flatten())
            .chain(via.iter().copied())
            .collect();
        if board_for(document, points, jumps, &[], false, |board| {
            self.bridge(&other, board, net, jumps, ends, via)
        })? {
            return Ok(());
        }
        let start = ends[0].unwrap_or(*self.pins.values().next().unwrap());
        let end = ends[1].unwrap_or(*other.pins.values().next().unwrap());
        Err(Error::invalid(
            net,
            format!("Cannot join {net} from {start:?} to {end:?} with turns at {via:?} (scene)"),
        )
        .in_scene(Rect::point(end)))
    }

    /// Move each terminal to its position by carrying along the wires that
    /// leave it across the step, up to the next corner. The rest of the tree
    /// keeps its points. Returns false where that would drag a terminal.
    pub fn slide(&mut self, positions: &BTreeMap<String, Point>) -> bool {
        for k in 0..2 {
            // The foremost terminal goes first, out of the way of the others.
            while let Some((step, from)) = self
                .pins
                .iter()
                .map(|(pin, at)| (positions[pin][k] * GRID_PITCH - at[k], *at))
                .filter(|(step, _)| *step != 0)
                .max_by_key(|(step, at)| at[k] * step.signum())
            {
                let mut carried = BTreeSet::from([from]);
                loop {
                    let count = carried.len();
                    for &[a, b] in &self.edges {
                        if a[k] == b[k] && (carried.contains(&a) || carried.contains(&b)) {
                            carried.extend([a, b]);
                        }
                    }
                    if carried.len() == count {
                        break;
                    }
                }
                let moved = |mut at: Point| {
                    if carried.contains(&at) {
                        at[k] += step;
                    }
                    at
                };
                if self.pins.iter().any(|(pin, at)| {
                    carried.contains(at) && moved(*at)[k] != positions[pin][k] * GRID_PITCH
                }) {
                    return false;
                }
                for edge in &mut self.edges {
                    let [a, b] = *edge;
                    *edge = edge.map(moved);
                    // A wire shorter than the step would double back.
                    if (edge[0][k] - edge[1][k]) * (a[k] - b[k]) < 0 {
                        return false;
                    }
                }
                self.edges.retain(|[a, b]| a != b);
                self.pins.values_mut().for_each(|at| *at = moved(*at));
            }
        }
        true
    }

    pub fn relocate(
        &mut self,
        document: &Document,
        net: &str,
        positions: &BTreeMap<String, Point>,
        rerouted: &mut BTreeSet<String>,
        jumps: &[Jump],
        reserved: &[Segment],
    ) -> Result<(), Error> {
        let mut degree = BTreeMap::new();
        for p in self.points() {
            *degree.entry(p).or_insert(0) += 1;
        }
        let terminals: BTreeSet<_> = self.pins.values().copied().collect();
        let mut moved = BTreeMap::new();
        for (pin, p) in &mut self.pins {
            let to = scene(positions[pin]);
            if *p != to {
                moved.insert(pin.clone(), (*p, to));
                *p = to;
            }
        }
        // A lone terminal on a leaf owns the leg up to the first
        // junction/terminal. A terminal leaving a junction owns no wire.
        let mut ends = BTreeMap::new();
        for (pin, &(from, to)) in &moved {
            if degree[&from] == 2 {
                ends.insert(from, (pin, to));
            }
        }
        let mut pending = Vec::new();
        for (pin, &(from, to)) in &moved {
            if !ends.contains_key(&from) {
                pending.push((pin, to, from, vec![]));
                continue;
            }
            let mut leg = vec![from];
            let mut at = from;
            while let Some(i) = self.edges.iter().position(|edge| edge.contains(&at)) {
                let [a, b] = self.edges.swap_remove(i);
                at = if a == at { b } else { a };
                leg.push(at);
                if degree[&at] != 2 || terminals.contains(&at) {
                    break;
                }
            }
            // When both ends moved, process their common leg once.
            if leg.len() == 1 {
                continue;
            }
            let goal = ends.get(&at).map_or(at, |&(_, p)| p);
            pending.push((pin, to, goal, leg));
        }

        board_for(
            document,
            degree.into_keys().collect(),
            jumps,
            reserved,
            false,
            |board| {
                let mut search = Vec::new();
                for (pin, to, goal, mut leg) in pending {
                    // Sliding a terminal along a retained rail needs only a
                    // vertex at its new position, never a second parallel edge.
                    if !jumps.iter().any(|jump| jump.at == to) && self.attach(to) {
                        continue;
                    }
                    if leg.len() >= 2 {
                        let last = leg.len() - 1;
                        // Extending or shortening may consume the first
                        // edge but must never reverse it through a corner.
                        let along = |a: Point, b: Point, p: Point| {
                            let k = Axis::between(a, b) as usize;
                            p[1 - k] == a[1 - k] && (p == b || p[k].cmp(&b[k]) == a[k].cmp(&b[k]))
                        };
                        if along(leg[0], leg[1], to) && along(leg[last], leg[last - 1], goal) {
                            leg[0] = to;
                            leg[last] = goal;
                            leg.dedup();
                            let kept = self.samples(&board.grid);
                            if ends_clear(&leg)
                                && leg.windows(2).all(|w| clear(board, net, w[0], w[1], &kept))
                            {
                                self.edges.extend(leg.windows(2).map(|w| [w[0], w[1]]));
                                continue;
                            }
                        }
                    }
                    search.push((pin, to, goal));
                }
                if search.is_empty() {
                    return Ok(());
                }
                // Remove the detached terminals before sampling the remaining
                // tree. For two pins the opposite terminal is the sole goal.
                for &(pin, _, _) in &search {
                    self.pins.remove(pin);
                }
                self.prune();
                for (pin, to, goal) in search {
                    let branch = Self {
                        pins: BTreeMap::from([(pin.clone(), to)]),
                        edges: vec![],
                    };
                    if self.pins.is_empty() {
                        *self = branch;
                    } else if !self.bridge(&branch, board, net, jumps, [None; 2], &[]) {
                        return Err(Error::invalid(
                            net,
                            format!(
                                "Cannot route {pin} at {to:?} to the remaining tree of {net} (scene)"
                            ),
                        ).in_scene(Rect::point(to)));
                    }
                    rerouted.insert(pin.clone());
                    for &(other, end) in ends.values() {
                        if end == goal {
                            rerouted.insert(other.clone());
                        }
                    }
                }
                Ok(())
            },
        )?
    }
}

// The detached leg is absent from the board. Only its two ends can
// change, and only neighboring segments may share a single endpoint.
fn ends_clear(leg: &[Point]) -> bool {
    if leg.len() < 3 {
        return true;
    }
    [0, leg.len() - 2].into_iter().all(|i| {
        let end = Rect::between(leg[i], leg[i + 1]);
        leg.windows(2).enumerate().all(|(j, pair)| {
            i == j
                || end
                    .intersection(Rect::between(pair[0], pair[1]))
                    .is_none_or(|hit| i.abs_diff(j) == 1 && hit == Rect::point(leg[i.max(j)]))
        })
    })
}

fn clear(board: &Board, net: &str, a: Point, b: Point, kept: &BTreeSet<Point>) -> bool {
    let axis = Axis::between(a, b);
    let k = axis as usize;
    let coords = if k == 0 { &board.grid.x } else { &board.grid.y };
    let bounds = Rect::between(a, b);
    board.allows_edge(a, b, axis)
        && coords
            .iter()
            .filter(|&&n| bounds.min[k] <= n && n <= bounds.max[k])
            .all(|&n| {
                let mut p = a;
                p[k] = n;
                let end = p == a || p == b;
                (end || !kept.contains(&p))
                    && board.allows_node(net, p, end)
                    && board
                        .wires
                        .get(&p)
                        .is_none_or(|w| !end && w.crossable.is_some_and(|other| other != axis))
            })
}

// Only already valid fixed trees go through prepare. Additional rows and
// columns keep old corners and junctions available after a pin moves.
pub(super) fn board_for<T>(
    document: &Document,
    points: Vec<Point>,
    jumps: &[Jump],
    reserved: &[Segment],
    keep_labels: bool,
    f: impl FnOnce(&Board) -> T,
) -> Result<T, Error> {
    let fixed = &document.circuit().routes;
    let (mut layout, mut obstacles, _) = super::super::prepare(document, fixed)?;
    layout
        .segments
        .extend(reserved.iter().map(|s| Segment { ..*s }));
    if !keep_labels {
        obstacles.retain(|o| o.symbol.is_some());
    }
    let (mut board, _) = prepare_board(
        document,
        &obstacles,
        &layout.pins,
        &layout.symbols,
        &layout.segments,
        &mut layout.issues,
        fixed,
        points.into_iter().chain(jumps.iter().map(|jump| jump.at)),
    );
    board.reserve_fixed(&layout.segments, &mut layout.jumps, &mut layout.issues);
    board.crossing_cost = super::CROSSING_COST;
    Ok(f(&board))
}
