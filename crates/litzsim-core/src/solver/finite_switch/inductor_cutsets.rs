//! Holding the currents across an inductor cutset leaves the common voltage
//! of the island free. Replace one redundant KCL row by its time derivative
//! while retaining every held current and all differential voltages.
use super::{
    BTreeMap, Device, Entry, GAMMA, Kind, Node, SWITCH_ON_OHMS, Sample, Variable, Warning,
    assemble, component_root, factor::MatrixBuffer,
};
use std::collections::VecDeque;

pub(super) struct Cutset {
    pub(super) row: usize,
    edges: Vec<(usize, f64)>,
}

pub(super) fn find(devices: &[Device], ground: usize) -> Vec<Cutset> {
    let held = |d: &Device| d.held_current(Sample::step(0., 0.));
    let junction = |d: &Device| matches!(d.kind, Kind::Diode(_) | Kind::Nmos(_));
    if !devices.iter().any(held) || !devices.iter().any(junction) {
        return Vec::new();
    }
    // Keep current sources in the graph. A cut through a commanded source
    // need not have zero total inductor current or zero derivative.
    let mut roots = assemble::node_components(devices.iter().filter(|d| !held(d)), ground);
    let reference = component_root(&mut roots, ground);
    // Only a split between voltage networks can put a junction on a
    // floating common potential. Internal nodes of a series winding have
    // no voltage differences of their own. Keep their existing BE limit.
    // Compare components before and after holding I, independent of ground.
    let mut connected = assemble::node_components(devices, ground);
    let mut junction_root = vec![None; ground + 1];
    for d in devices.iter().filter(|d| junction(d)) {
        let node = d.p.unwrap_or(ground);
        junction_root[component_root(&mut connected, node)] =
            Some(component_root(&mut roots, node));
    }
    let mut split = vec![false; ground + 1];
    for node in 0..=ground {
        let root = component_root(&mut roots, node);
        if root != node {
            let net = component_root(&mut connected, node);
            split[net] |= junction_root[net].is_some_and(|j| j != root);
        }
    }
    let mut cuts = BTreeMap::<usize, Vec<_>>::new();
    for (i, d) in devices.iter().enumerate().filter(|(_, d)| held(d)) {
        let p = component_root(&mut roots, d.p.unwrap_or(ground));
        let n = component_root(&mut roots, d.n.unwrap_or(ground));
        if p != n && split[component_root(&mut connected, p)] {
            for (row, sign) in [(p, 1.), (n, -1.)] {
                if row != reference {
                    cuts.entry(row).or_default().push((i, sign));
                }
            }
        }
    }
    cuts.into_iter()
        .map(|(row, edges)| Cutset { row, edges })
        .collect()
}

impl Cutset {
    pub(super) fn consistent(&self, devices: &[Device]) -> bool {
        let mut sum = 0.;
        let mut magnitude = 0.;
        for &(i, sign) in &self.edges {
            let current = devices[i].storage().unwrap().state;
            sum += sign * current;
            magnitude += current.abs();
        }
        magnitude.is_finite() && sum.abs() <= self.edges.len() as f64 * f64::EPSILON * magnitude
    }

    pub(super) fn stamp(&self, devices: &[Device], matrix: &mut MatrixBuffer) {
        // Sum sign * (Vp - Vn - R * I) / L = 0. Scale by the smallest L.
        let scale = self
            .edges
            .iter()
            .map(|&(i, _)| devices[i].storage().unwrap().scale)
            .fold(f64::INFINITY, f64::min);
        matrix.clear_equation(self.row);
        for &(i, sign) in &self.edges {
            let d = &devices[i];
            let weight = sign * scale / d.storage().unwrap().scale;
            if let Some(p) = d.p {
                matrix.add(self.row, p, weight);
            }
            if let Some(n) = d.n {
                matrix.add(self.row, n, -weight);
            }
            if d.series_resistance != 0. {
                matrix.add(self.row, d.branch(), -weight * d.series_resistance);
            }
        }
    }
}

// The scalar decay of an RL step starts with two BE half steps. A negative
// TR-BDF2 amplification factor can then carry the residual past the final
// value. Warn on a predicted overshoot above 1% of the step, not on the
// measured waveform. Very stiff modes have already decayed during restart.
fn peak_risk(step: f64, tau: f64) -> f64 {
    let x = step / tau;
    let residual = (1. + x / 2.).powi(-2);
    residual * ((1. - GAMMA) * x - 1.) / (1. + GAMMA * x / 2.).powi(2)
}

type Attached = BTreeMap<Node, Vec<usize>>;
type Paths = BTreeMap<Node, (Node, usize)>;

// Trace a possible conduction path on each side of a cut, once per entering
// winding. Walk the return side backwards.
fn paths(devices: &[Device], attached: &Attached, start: Node, reverse: bool) -> Paths {
    let mut queue = VecDeque::from([start]);
    let mut paths = Paths::new();
    while let Some(node) = queue.pop_front() {
        for &i in &attached[&node] {
            let d = &devices[i];
            let from_p = node == d.p;
            match d.kind {
                Kind::Resistance { input: None, .. }
                | Kind::Ammeter
                | Kind::Sine(..)
                | Kind::Dc(_) => {}
                Kind::Diode(_) if from_p != reverse => {}
                _ => continue,
            }
            let next = if from_p { d.n } else { d.p };
            if next != start
                && let Entry::Vacant(entry) = paths.entry(next)
            {
                entry.insert((node, i));
                queue.push_back(next);
            }
        }
    }
    paths
}

fn append_path(path: &mut Vec<usize>, paths: &Paths, start: Node, mut end: Node) -> bool {
    while end != start {
        let Some(&(previous, i)) = paths.get(&end) else {
            return false;
        };
        path.push(i);
        end = previous;
    }
    true
}

pub(in crate::solver) fn inrush_warning(
    devices: &[Device],
    size: usize,
    attached: &Attached,
    sources: &BTreeMap<(Node, Node), Vec<usize>>,
    step: f64,
) -> Option<Warning> {
    let cuts = find(devices, size);
    if cuts.is_empty() {
        return None;
    }
    // Only a direct bypass between two distinct path nodes breaks the RL
    // estimate. An ideal voltage source already fixes the voltage across a
    // parallel capacitor. Ground is just another node in both checks.
    let bypasses = devices
        .iter()
        .filter(|d| d.storage().is_some_and(|s| s.variable == Variable::Voltage))
        .map(|d| (d.p.min(d.n), d.p.max(d.n)))
        .filter(|pair| {
            pair.0 != pair.1
                && !sources
                    .get(pair)
                    .is_some_and(|ids| ids.iter().any(|&i| devices[i].series_resistance == 0.))
        })
        .collect::<Vec<_>>();
    let terminals = |(i, sign): (usize, f64)| {
        let d = &devices[i];
        if sign > 0. { (d.p, d.n) } else { (d.n, d.p) }
    };
    let mut worst = 0.01;
    let mut warning = None;
    let mut path = Vec::new();
    for cut in cuts {
        for &a in &cut.edges {
            let (inside, outside) = terminals(a);
            let forward = paths(devices, attached, inside, false);
            let back = paths(devices, attached, outside, true);
            for &b in &cut.edges {
                if a.0 == b.0 {
                    continue;
                }
                let (to, from) = terminals(b);
                path.clear();
                path.extend([a.0, b.0]);
                if !append_path(&mut path, &forward, inside, to)
                    || !append_path(&mut path, &back, outside, from)
                {
                    continue;
                }
                let parts = || path.iter().map(|&i| &devices[i]);
                let on_path = |node| parts().any(|d| d.p == node || d.n == node);
                if !parts().any(|d| matches!(d.kind, Kind::Diode(_)))
                    || !parts().any(|d| matches!(d.kind, Kind::Dc(_) | Kind::Sine(..)))
                    || !parts().any(|d| matches!(d.kind, Kind::Resistance { .. }))
                    || bypasses.iter().any(|&(p, n)| on_path(p) && on_path(n))
                {
                    continue;
                }
                let l = devices[a.0].storage()?.scale + devices[b.0].storage()?.scale;
                let r = parts()
                    .map(|d| match d.kind {
                        Kind::Resistance { ohms, .. } => ohms,
                        Kind::Diode(_) if d.series_resistance == 0. => SWITCH_ON_OHMS,
                        _ => d.series_resistance,
                    })
                    .sum::<f64>();
                let tau = l / r;
                let risk = peak_risk(step, tau);
                if risk > worst {
                    worst = risk;
                    warning = Some(Warning {
                        code: "inrushTimeStep".into(),
                        basis: None,
                        message: "An inductive startup peak may depend on the time step. Check convergence with a smaller step.".into(),
                        part_ids: parts().map(|d| d.id.to_owned()).collect(),
                        current_jump: None,
                        time_constant_s: Some(tau),
                        frequency_hz: None,
                        recommended_step_s: None,
                        time_step_s: step,
                    });
                }
            }
        }
    }
    warning
}
