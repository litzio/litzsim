//! DC voltage consistency of one candidate mode, before row elimination.
use super::{Device, Kind, One, Q, Row, Sample, Signed, ToPrimitive, Zero, exact, insert, zero};
use crate::solver::{component_root, within_relative_tie};
use std::collections::{BTreeMap, BTreeSet};

struct Edge {
    device: usize,
    p: usize,
    n: usize,
    voltage: f64,
    exact_voltage: Q,
    // Signed discrepancy relative to a single set of reference node potentials.
    residual: Q,
}

impl Edge {
    fn other(&self, node: usize) -> usize {
        if self.p == node { self.n } else { self.p }
    }
}

// A component stores exact potential differences; its choice of root is a gauge.
struct Potentials(Vec<(usize, Q)>);

impl Potentials {
    fn new(nodes: usize) -> Self {
        Self((0..nodes).map(|i| (i, Q::zero())).collect())
    }

    fn root(&self, mut i: usize) -> (usize, Q) {
        let mut offset = Q::zero();
        while self.0[i].0 != i {
            offset += &self.0[i].1;
            i = self.0[i].0;
        }
        (i, offset)
    }

    // Join independent components, or return the signed loop discrepancy.
    fn impose(&mut self, p: usize, n: usize, voltage: Q) -> Q {
        let (a, vp) = self.root(p);
        let (b, vn) = self.root(n);
        let residual = voltage - vp + vn;
        if a == b {
            return residual;
        }
        self.0[a] = (b, residual);
        Q::zero()
    }

    fn project<'a>(&mut self, edges: impl Iterator<Item = &'a Edge>) {
        // Express the targets in the free offsets left by higher-priority
        // constraints. Reversing a pair negates both ends of its range.
        let mut ranges = BTreeMap::<(usize, usize), (Q, Q)>::new();
        for e in edges {
            let (a, vp) = self.root(e.p);
            let (b, vn) = self.root(e.n);
            if a == b {
                continue;
            }
            let target = e.exact_voltage.clone() - vp + vn;
            let (pair, target) = if a < b {
                ((a, b), target)
            } else {
                ((b, a), -target)
            };
            let (lo, hi) = ranges
                .entry(pair)
                .or_insert_with(|| (target.clone(), target.clone()));
            if target < *lo {
                *lo = target;
            } else if target > *hi {
                *hi = target;
            }
        }
        if ranges.is_empty() {
            return;
        }
        let roots: BTreeSet<_> = ranges.keys().flat_map(|&(a, b)| [a, b]).collect();
        let index: BTreeMap<_, _> = roots
            .into_iter()
            .enumerate()
            .map(|(i, node)| (node, i))
            .collect();
        let count = index.len();

        // One equal-weight target per electrical pair: minimize
        // sum((V_a - V_b - midpoint_ab)^2). These normal equations fix every
        // branch drop uniquely; free common potentials can be set to zero.
        let mut rows = vec![zero(count + 1); count];
        for (&(a, b), (lo, hi)) in &ranges {
            let midpoint = (lo + hi) / Q::from_integer(2.into());
            let (i, j) = (index[&a], index[&b]);
            rows[i][i] += Q::one();
            rows[j][j] += Q::one();
            rows[i][j] -= Q::one();
            rows[j][i] -= Q::one();
            rows[i][count] += &midpoint;
            rows[j][count] -= midpoint;
        }
        let mut basis = vec![None; count + 1];
        for row in rows {
            insert(&mut basis, row);
        }
        let at = |node| {
            basis[index[&node]]
                .as_ref()
                .map_or_else(Q::zero, |r| r[count].clone())
        };
        for &(a, b) in ranges.keys() {
            self.impose(a, b, at(a) - at(b));
        }
    }
}

pub(super) fn reconcile(
    devices: &[Device<'_>],
    sample: Sample,
    ground: usize,
    n: usize,
    equations: &mut [Row],
    event_voltage: impl Fn(&Device<'_>) -> Option<Q>,
) -> Result<(), Vec<usize>> {
    // Only the voltage-constraint graph is contracted. Original MNA branches
    // still determine meter currents, diode directions and right derivatives.
    let mut components: Vec<_> = (0..=ground).collect();
    let mut shorts = Vec::new();
    let mut edges = Vec::new();
    for (i, d) in devices.iter().enumerate() {
        let (p, n) = (d.p.unwrap_or(ground), d.n.unwrap_or(ground));
        if d.is_ideal_short() {
            let a = component_root(&mut components, p);
            let b = component_root(&mut components, n);
            components[a] = b;
            shorts.push(i);
        } else if let Some(exact_voltage) =
            event_voltage(d).or_else(|| d.ideal_voltage(sample).map(exact))
        {
            edges.push(Edge {
                device: i,
                p,
                n,
                voltage: exact_voltage.to_f64().unwrap(),
                exact_voltage,
                residual: Q::zero(),
            });
        }
    }
    for e in &mut edges {
        e.p = component_root(&mut components, e.p);
        e.n = component_root(&mut components, e.n);
    }
    // This arbitrary forest is used only to certify the cycle residuals.
    let mut forest = Potentials::new(ground + 1);
    for e in &mut edges {
        e.residual = forest.impose(e.p, e.n, e.exact_voltage.clone());
    }
    if edges.iter().all(|e| e.residual.is_zero()) {
        return Ok(());
    }

    if let Some(e) = edges
        .iter()
        .find(|e| e.p == e.n && !e.exact_voltage.is_zero())
    {
        return Err(physical_conflict(vec![e.device], &shorts, devices, ground));
    }
    let nodes = ground + 1;
    for group in cycle_groups(nodes, edges.iter().map(|e| (e.p, e.n))) {
        if group.iter().all(|&i| edges[i].residual.is_zero()) {
            continue;
        }
        if !consistent(&group, &edges, nodes) {
            let members = group.iter().map(|&i| edges[i].device).collect();
            return Err(physical_conflict(members, &shorts, devices, ground));
        }
        let members = || group.iter().map(|&i| &edges[i]);
        let mut canonical = Potentials::new(nodes);
        canonical.project(
            members().filter(|e| matches!(devices[e.device].kind, Kind::Dc(_) | Kind::Sine(..))),
        );
        canonical.project(members().filter(|e| {
            devices[e.device]
                .storage()
                .is_some_and(|s| s.variable == crate::solver::Variable::Voltage)
        }));
        for e in members() {
            let (_, vp) = canonical.root(e.p);
            let (_, vn) = canonical.root(e.n);
            equations[devices[e.device].branch()][n] += e.exact_voltage.clone() - (vp - vn);
        }
    }
    Ok(())
}

// Lift a rejected group to its physical branches. Only shorts on a loop
// with a rejected voltage belong to the witness. Dangling short paths and
// other voltage groups sharing this reference must not appear in the error.
fn physical_conflict(
    mut members: Vec<usize>,
    shorts: &[usize],
    devices: &[Device<'_>],
    ground: usize,
) -> Vec<usize> {
    if shorts.is_empty() {
        return members;
    }
    let voltages = members.len();
    let physical = members.iter().chain(shorts).map(|&i| {
        let d = &devices[i];
        (d.p.unwrap_or(ground), d.n.unwrap_or(ground))
    });
    for block in cycle_groups(ground + 1, physical) {
        if block.iter().any(|&i| i < voltages) {
            members.extend(
                block
                    .into_iter()
                    .filter(|&i| i >= voltages)
                    .map(|i| shorts[i - voltages]),
            );
        }
    }
    members
}

// Edge blocks of the undirected multigraph. Loops that only meet at a node
// (notably ground) have independent KVL equations and independent diagnostics.
pub(in crate::solver) fn cycle_groups(
    nodes: usize,
    endpoints: impl Iterator<Item = (usize, usize)>,
) -> Vec<Vec<usize>> {
    let mut graph = vec![Vec::new(); nodes];
    for (i, (p, n)) in endpoints.enumerate() {
        if p != n {
            graph[p].push((i, n));
            graph[n].push((i, p));
        }
    }
    struct Search<'a> {
        graph: &'a [Vec<(usize, usize)>],
        seen: Vec<usize>,
        clock: usize,
        stack: Vec<usize>,
        groups: Vec<Vec<usize>>,
    }
    impl Search<'_> {
        fn visit(&mut self, node: usize, parent_edge: Option<usize>) -> usize {
            self.clock += 1;
            self.seen[node] = self.clock;
            let mut low = self.clock;
            for &(i, next) in &self.graph[node] {
                if Some(i) == parent_edge {
                    continue;
                }
                if self.seen[next] == 0 {
                    let start = self.stack.len();
                    self.stack.push(i);
                    let child = self.visit(next, Some(i));
                    low = low.min(child);
                    if child >= self.seen[node] {
                        let block = self.stack.split_off(start);
                        if block.len() > 1 {
                            self.groups.push(block);
                        }
                    }
                } else if self.seen[next] < self.seen[node] {
                    self.stack.push(i);
                    low = low.min(self.seen[next]);
                }
            }
            low
        }
    }
    let mut search = Search {
        graph: &graph,
        seen: vec![0; graph.len()],
        clock: 0,
        stack: Vec::new(),
        groups: Vec::new(),
    };
    for i in 0..graph.len() {
        if search.seen[i] == 0 {
            search.visit(i, None);
        }
    }
    search.groups
}

fn consistent(group: &[usize], edges: &[Edge], nodes: usize) -> bool {
    let first = &edges[group[0]];
    if group.iter().all(|&i| {
        let e = &edges[i];
        (e.p == first.p && e.n == first.n) || (e.n == first.p && e.p == first.n)
    }) {
        let (mut low, mut high) = (first.voltage, first.voltage);
        for &i in group {
            let e = &edges[i];
            let value = if e.p == first.p {
                e.voltage
            } else {
                -e.voltage
            };
            low = low.min(value);
            high = high.max(value);
        }
        return within_relative_tie(high - low, low.abs().max(high.abs()));
    }
    // Node potentials telescope around every simple cycle, so its signed KVL
    // residual equals the signed sum of its edge discrepancies. The sum of
    // their magnitudes certifies whole families of cycles without enumeration.
    let bound: Q = group.iter().map(|&i| edges[i].residual.abs()).sum();
    let bound = bound.to_f64().unwrap_or(f64::INFINITY);
    let mut adjacency = vec![Vec::new(); nodes];
    for &i in group {
        adjacency[edges[i].p].push(i);
        adjacency[edges[i].n].push(i);
    }
    struct Paths<'a> {
        edges: &'a [Edge],
        adjacency: &'a [Vec<usize>],
        seen: Vec<bool>,
        bound: f64,
    }
    impl Paths<'_> {
        fn valid(&mut self, node: usize, chord: usize, residual: &Q, scale: f64) -> bool {
            if within_relative_tie(self.bound, scale) {
                return true;
            }
            if node == self.edges[chord].p {
                return within_relative_tie(residual.to_f64().unwrap_or(f64::INFINITY), scale);
            }
            self.seen[node] = true;
            for &i in &self.adjacency[node] {
                let e = &self.edges[i];
                let next = e.other(node);
                if i == chord || self.seen[next] {
                    continue;
                }
                let sum = if node == e.p {
                    residual + &e.residual
                } else {
                    residual - &e.residual
                };
                if !self.valid(next, chord, &sum, scale.max(e.voltage.abs())) {
                    return false;
                }
            }
            self.seen[node] = false;
            true
        }
    }
    let mut paths = Paths {
        edges,
        adjacency: &adjacency,
        seen: vec![false; nodes],
        bound,
    };
    group.iter().all(|&i| {
        let e = &edges[i];
        e.residual.is_zero() || paths.valid(e.n, i, &e.residual, e.voltage.abs())
    })
}
