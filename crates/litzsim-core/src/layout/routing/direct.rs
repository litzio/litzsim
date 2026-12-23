//! Exact handles on the current drawing. Work on a detached tree so that
//! normal routing sees only the other fixed nets as obstacles.
use super::{
    Axis, Board, Cost, Document, GRID_PITCH, Point, Rect, RouteTree, distance, estimate,
    repair::{Wires, board_for},
};
use crate::circuit::Error;
use std::collections::{BTreeMap, BTreeSet};

impl Wires {
    pub fn drag(&mut self, edge: [Point; 2], delta: i64) -> Result<(), &'static str> {
        let k = 1 - Axis::between(edge[0], edge[1]) as usize;
        let moved = edge.map(|mut p| {
            p[k] += delta;
            p
        });
        let i = self
            .edges
            .iter()
            .position(|e| *e == edge)
            .ok_or("segment no longer present")?;
        self.edges[i] = moved;
        if delta == 0 {
            return Ok(());
        }
        for (p, q) in edge.into_iter().zip(moved) {
            let mut neighbors = self
                .edges
                .iter()
                .enumerate()
                .filter(|(j, e)| *j != i && e.contains(&p))
                .map(|(j, &[a, b])| (j, if a == p { b } else { a }));
            if self.pins.values().any(|&pin| pin == p) || neighbors.clone().nth(1).is_some() {
                // Split only an incident arm covering the entire stub.
                // Normalization removes p if it is now an unpinned straight point.
                if let Some((j, end)) = neighbors
                    .find(|&(_, end)| Rect::between(p, end).intersection(Rect::point(q)).is_some())
                {
                    if q == end {
                        continue;
                    }
                    self.edges[j] = [q, end];
                }
                self.edges.push([p, q]);
            } else if let Some((j, end)) = neighbors.next() {
                if end[k] == p[k] || (q != end && q[k].cmp(&end[k]) != p[k].cmp(&end[k])) {
                    return Err("would reverse an adjacent branch");
                }
                self.edges[j] = [q, end];
            } else {
                return Err("missing adjacent branch");
            }
        }
        self.edges.retain(|[a, b]| a != b);
        Ok(())
    }

    pub fn move_junction(
        mut self,
        document: &Document,
        net: &str,
        at: Point,
        to: Point,
        rerouted: &mut BTreeSet<String>,
    ) -> Result<Option<RouteTree>, Error> {
        // Stop at the next terminal or branch, even if it lies on a
        // straight run. The remaining forest fixes each leg's destination.
        let mut degree = BTreeMap::new();
        for p in self.points() {
            *degree.entry(p).or_insert(0) += 1;
        }
        let mut goals = Vec::new();
        while self.edges.iter().any(|e| e.contains(&at)) {
            let mut p = at;
            loop {
                let i = self.edges.iter().position(|e| e.contains(&p)).unwrap();
                let [a, b] = self.edges.swap_remove(i);
                p = if p == a { b } else { a };
                if degree[&p] != 2 || self.pins.values().any(|&pin| pin == p) {
                    break;
                }
            }
            goals.push(p);
        }
        rerouted.extend(
            self.pins
                .iter()
                .filter(|(_, p)| goals.contains(p))
                .map(|(id, _)| id.clone()),
        );
        let points = self.points().chain([to]).collect();
        board_for(document, points, &[], &[], false, |board| {
            let mut kept = self.samples(&board.grid);
            if kept.contains(&to) || board.pins.contains_key(&to) {
                return None;
            }
            let positions = self
                .pins
                .iter()
                .map(|(id, p)| (id.clone(), p.map(|v| v / GRID_PITCH)))
                .collect();
            let mut search = JunctionSearch {
                board,
                net,
                at: to,
                positions: &positions,
                pins: &document.layout_nets()[net],
                best: None,
            };
            search.visit(&mut self, &mut goals, &mut kept, (0, 0, 0));
            search.best.map(|(_, tree)| tree)
        })
    }
}

// At most four destinations. Try each ordering with distinct departures.
// Keep ties: the normalized points and edges decide between equal costs.
struct JunctionSearch<'a, 'b, 'c> {
    board: &'a Board<'b, 'c>,
    net: &'a str,
    at: Point,
    positions: &'a BTreeMap<String, Point>,
    pins: &'a [String],
    best: Option<(Cost, RouteTree)>,
}

impl JunctionSearch<'_, '_, '_> {
    fn visit(
        &mut self,
        wires: &mut Wires,
        goals: &mut Vec<Point>,
        avoid: &mut BTreeSet<Point>,
        cost: Cost,
    ) {
        if goals.is_empty() {
            if let Ok(Some(tree)) = wires.clone().finish(self.net, self.pins, self.positions)
                && self.best.as_ref().is_none_or(|(c, t)| {
                    (cost, &tree.points, &tree.edges) < (*c, &t.points, &t.edges)
                })
            {
                self.best = Some((cost, tree));
            }
            return;
        }
        for i in 0..goals.len() {
            let goal = goals.remove(i);
            // Even without obstacles or lead penalties the other legs must
            // reach their destinations. Include that lower bound before A*.
            let rest = goals.iter().fold(cost, |(b, t, d), &other| {
                let (bends, turns, length) = estimate((self.at, None), None, other, [false; 2]);
                (b + bends, t + turns, d + length)
            });
            for first in self.board.grid.neighbors(self.at) {
                if first != goal && avoid.contains(&first) {
                    continue;
                }
                if let Some((limit, _)) = &self.best {
                    let axis = Axis::between(self.at, first);
                    let (b, t, d) = estimate((first, Some(axis)), None, goal, [false; 2]);
                    let length = rest.2 + distance(self.at, first) + d;
                    if (rest.0 + b, rest.1 + t, length) > *limit {
                        continue;
                    }
                }
                let Some((leg, path)) = self.board.search(
                    self.net,
                    (self.at, Some(first)),
                    None,
                    None,
                    &BTreeSet::from([goal]),
                    avoid,
                ) else {
                    continue;
                };
                let next = (cost.0 + leg.0, cost.1 + leg.1, cost.2 + leg.2);
                if self.best.as_ref().is_some_and(|(c, _)| next > *c) {
                    continue;
                }
                let len = wires.edges.len();
                wires.edges.extend(path.windows(2).map(|w| [w[0], w[1]]));
                let interior = &path[1..path.len() - 1];
                avoid.extend(interior);
                self.visit(wires, goals, avoid, next);
                for p in interior {
                    avoid.remove(p);
                }
                wires.edges.truncate(len);
            }
            goals.insert(i, goal);
        }
    }
}

// Work outwards from the first requested corner. Each departure must
// turn from the incoming axis. Reserve all future corners and both trees
// so an earlier leg cannot pass through any of them.
pub(super) fn through(
    board: &Board,
    net: &str,
    starts: &BTreeSet<Point>,
    goals: &BTreeSet<Point>,
    via: &[Point],
    avoid: &BTreeSet<Point>,
) -> Vec<Vec<Point>> {
    let depart = |p: Point, axis: Axis, targets: &BTreeSet<Point>, blocked: &BTreeSet<Point>| {
        board
            .grid
            .neighbors(p)
            .filter(|&q| Axis::between(p, q) == axis)
            .filter_map(|q| board.search(net, (p, Some(q)), None, None, targets, blocked))
            .min()
    };
    let candidates: Vec<_> = [Axis::Horizontal, Axis::Vertical]
        .into_iter()
        .filter_map(|axis| {
            let mut blocked = avoid.clone();
            let (mut cost, mut path) = depart(via[0], axis, starts, &blocked)?;
            path.reverse();
            blocked.extend(&path);
            for (i, &p) in via.iter().enumerate() {
                let axis = match Axis::between(path[path.len() - 2], p) {
                    Axis::Horizontal => Axis::Vertical,
                    Axis::Vertical => Axis::Horizontal,
                };
                let next = via.get(i + 1).map(|&q| BTreeSet::from([q]));
                let (leg, points) = depart(p, axis, next.as_ref().unwrap_or(goals), &blocked)?;
                cost = (cost.0 + leg.0, cost.1 + leg.1, cost.2 + leg.2);
                blocked.extend(&points);
                path.extend(points.into_iter().skip(1));
            }
            Some((cost, path))
        })
        .collect();
    let best = candidates.iter().map(|(cost, _)| *cost).min();
    candidates
        .into_iter()
        .filter(|(cost, _)| Some(*cost) == best)
        .map(|(_, path)| path)
        .collect()
}
