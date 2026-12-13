//! Work in scene coordinates while editing. A pruned side may temporarily
//! consist of just one terminal. Only complete trees go back into the file.
use super::{
    Axis, Board, Document, GRID_PITCH, Grid, Point, Rect, RouteTree, prepare_board, scene,
};
use crate::circuit::Error;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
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
    fn points(&self) -> impl Iterator<Item = Point> + '_ {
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

    fn samples(&self, grid: &Grid) -> BTreeSet<Point> {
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

    // Join two complete sides exactly once, allowing attachment inside
    // an edge. Sample only the normal router's sparse grid.
    pub fn join(&mut self, mut other: Self, document: &Document, net: &str) -> Result<(), Error> {
        let points = self.points().chain(other.points()).collect();
        let path = board_for(document, points, |board| {
            let mut starts = self.samples(&board.grid);
            let mut goals = other.samples(&board.grid);
            if starts.len() > goals.len() {
                std::mem::swap(&mut starts, &mut goals);
            }
            let avoid = starts.union(&goals).copied().collect();
            starts
                .iter()
                .filter_map(|&p| {
                    let lead = board.leads.get(&p).and_then(|a| a.first()).copied();
                    board.search(net, (p, None), None, lead, &goals, &avoid)
                })
                .min()
                .map(|(_, path)| path)
        })?
        .ok_or_else(|| {
            Error::invalid(
                net,
                format!(
                    "Cannot join {net} near {:?} and {:?} (scene)",
                    self.pins.values().next().unwrap(),
                    other.pins.values().next().unwrap()
                ),
            )
        })?;
        for at in [path[0], *path.last().unwrap()] {
            self.attach(at);
            other.attach(at);
        }
        self.edges.extend(other.edges);
        self.edges.extend(path.windows(2).map(|p| [p[0], p[1]]));
        self.pins.extend(other.pins);
        Ok(())
    }

    pub fn relocate(
        &mut self,
        document: &Document,
        net: &str,
        positions: &BTreeMap<String, Point>,
        rerouted: &mut BTreeSet<String>,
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

        board_for(document, degree.into_keys().collect(), |board| {
            let mut search = Vec::new();
            for (pin, to, goal, mut leg) in pending {
                // Sliding a terminal along a retained rail needs only a
                // vertex at its new position, never a second parallel edge.
                if self.attach(to) {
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
                        if leg.windows(2).all(|w| clear(board, net, w[0], w[1], &kept)) {
                            self.edges.extend(leg.windows(2).map(|w| [w[0], w[1]]));
                            continue;
                        }
                    }
                }
                search.push((pin, to, goal));
            }
            for (pin, to, goal) in search {
                let avoid = self.samples(&board.grid);
                let lead = board.leads.get(&to).and_then(|a| a.first()).copied();
                let path = board
                    .path(net, to, None, lead, &BTreeSet::from([goal]), &avoid)
                    .ok_or_else(|| {
                        Error::invalid(
                            net,
                            format!("Cannot route {pin} on {net} from {to:?} to {goal:?} (scene)"),
                        )
                    })?;
                self.edges.extend(path.windows(2).map(|w| [w[0], w[1]]));
                rerouted.insert(pin.clone());
                for &(other, end) in ends.values() {
                    if end == goal {
                        rerouted.insert(other.clone());
                    }
                }
            }
            Ok(())
        })?
    }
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
fn board_for<T>(
    document: &Document,
    points: Vec<Point>,
    f: impl FnOnce(&Board) -> T,
) -> Result<T, Error> {
    let fixed = &document.circuit().routes;
    let (mut layout, mut obstacles, _) = super::super::prepare(document, fixed)?;
    obstacles.retain(|o| o.symbol.is_some());
    let (mut board, _) = prepare_board(
        document,
        &obstacles,
        &layout.pins,
        &layout.symbols,
        &layout.segments,
        &mut layout.issues,
        fixed,
        points,
    );
    board.reserve_fixed(&layout.segments, &mut layout.jumps, &mut layout.issues);
    board.crossing_cost = super::CROSSING_COST;
    Ok(f(&board))
}
