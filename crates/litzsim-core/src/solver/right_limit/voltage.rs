//! DC voltage consistency of one candidate mode, before row elimination.
use super::{Device, Kind, Q, Row, Sample, Signed, ToPrimitive, Zero, exact};
use crate::solver::within_relative_tie;

struct Edge {
    device: usize,
    p: usize,
    n: usize,
    voltage: f64,
    // Signed discrepancy relative to a single set of reference node potentials.
    residual: Q,
}

impl Edge {
    fn other(&self, node: usize) -> usize {
        if self.p == node { self.n } else { self.p }
    }
}

pub(super) fn reconcile(
    devices: &[Device<'_>],
    sample: Sample,
    ground: usize,
    n: usize,
    equations: &mut [Row],
) -> Result<(), Vec<usize>> {
    let mut edges: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            Some(Edge {
                device: i,
                p: d.p.unwrap_or(ground),
                n: d.n.unwrap_or(ground),
                voltage: d.ideal_voltage(sample)?,
                residual: Q::zero(),
            })
        })
        .collect();
    // Choose representative equations by electrical data, even within a tie.
    // Identical ranked branches impose exactly the same oriented voltage.
    edges.sort_by(|a, b| {
        let key = |e: &Edge| {
            (
                match devices[e.device].kind {
                    Kind::Capacitor(..) => 2,
                    Kind::Dc(_) | Kind::Sine(..) => 1,
                    _ => 0,
                },
                e.p.min(e.n),
                e.p.max(e.n),
            )
        };
        let oriented = |e: &Edge| if e.p <= e.n { e.voltage } else { -e.voltage };
        key(a)
            .cmp(&key(b))
            .then_with(|| oriented(a).total_cmp(&oriented(b)))
    });
    let mut forest: Vec<_> = (0..=ground).map(|i| (i, Q::zero())).collect();
    let reference = |mut i: usize, forest: &[(usize, Q)]| {
        let mut voltage = Q::zero();
        while forest[i].0 != i {
            voltage += &forest[i].1;
            i = forest[i].0;
        }
        (i, voltage)
    };
    for edge in &mut edges {
        let (p, vp) = reference(edge.p, &forest);
        let (q, vq) = reference(edge.n, &forest);
        let residual = exact(edge.voltage) - (vp - vq);
        if p != q {
            forest[p] = (q, residual);
        } else {
            edge.residual = residual;
        }
    }
    if edges.iter().all(|e| e.residual.is_zero()) {
        return Ok(());
    }

    let mut graph = vec![Vec::new(); ground + 1];
    for (i, e) in edges.iter().enumerate() {
        if e.p == e.n {
            if e.voltage != 0.0 {
                return Err(vec![e.device]);
            }
            continue;
        }
        graph[e.p].push(i);
        graph[e.n].push(i);
    }
    for group in cycle_groups(&graph, &edges) {
        if !consistent(&group, &edges, graph.len()) {
            return Err(group.iter().map(|&i| edges[i].device).collect());
        }
    }
    for e in edges.iter().filter(|e| !e.residual.is_zero()) {
        equations[devices[e.device].branch()][n] += &e.residual;
    }
    Ok(())
}

// Edge blocks of the undirected multigraph. Loops that only meet at a node
// (notably ground) have independent KVL equations and independent diagnostics.
fn cycle_groups(graph: &[Vec<usize>], edges: &[Edge]) -> Vec<Vec<usize>> {
    struct Search<'a> {
        graph: &'a [Vec<usize>],
        edges: &'a [Edge],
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
            for &i in &self.graph[node] {
                if Some(i) == parent_edge {
                    continue;
                }
                let next = self.edges[i].other(node);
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
        graph,
        edges,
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
