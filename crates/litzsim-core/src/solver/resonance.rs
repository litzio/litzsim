//! Lossless small-signal modes for step guidance only. The transient solver
//! retains its resistances, switch decisions, state and integration grid.
use super::{Device, Kind, Node, Variable, component_root};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

type Port = (Node, Node);

/// In a full-wave bridge close opposite diodes, never all four (which
/// would bypass the output capacitor). Also consider blocked rectifiers.
fn rectifier_states(diodes: &BTreeSet<Port>) -> Option<Vec<Vec<Port>>> {
    let mut states = vec![vec![]];
    for &(a, high) in diodes {
        for &(low, b) in diodes {
            if a != high
                && low != b
                && a != b
                && high != low
                && a != low
                && b != high
                && diodes.contains(&(b, high))
                && diodes.contains(&(low, a))
            {
                states.push(vec![(a, high), (low, b)]);
                if states.len() > MAX_STATES {
                    return None;
                }
            }
        }
    }
    // A separate boost or half-wave diode may share a circuit with a bridge.
    let singles: Vec<_> = diodes
        .iter()
        .filter(|d| !states.iter().flatten().any(|p| p == *d))
        .copied()
        .collect();
    if !singles.is_empty() {
        states.push(singles);
    }
    Some(states)
}

const MAX_STATES: usize = 256;
const MAX_COLUMNS: usize = 128;

fn join(parent: &mut [usize], a: usize, b: usize) {
    let a = component_root(parent, a);
    let b = component_root(parent, b);
    // The ground sentinel is the last node and must remain its own root.
    parent[a.min(b)] = a.max(b);
}

pub(super) fn fastest(devices: &[Device<'_>], stop: f64) -> Option<(f64, Vec<String>)> {
    let mut storage: Vec<_> = devices
        .iter()
        .filter_map(|d| Some((d, d.storage()?)))
        .collect();
    storage.sort_by_key(|(_, s)| s.variable == Variable::Current);
    let nc = storage.partition_point(|(_, s)| s.variable == Variable::Voltage);
    if nc == 0 || nc == storage.len() {
        return None;
    }
    let terminals = |d: &Device| {
        [d.p, d.n]
            .into_iter()
            .chain(d.transformer().into_iter().flat_map(|(p, n, _)| [p, n]))
    };
    let nodes = devices.iter().flat_map(terminals).flatten().max()? + 1;
    // The freshly assembled switches are open. Collapse permanent shorts
    // before counting branches or identifying shared rectifier terminals.
    let mut wires: Vec<_> = (0..=nodes).collect();
    for d in devices.iter().filter(|d| d.is_ideal_short()) {
        join(&mut wires, d.p.unwrap_or(nodes), d.n.unwrap_or(nodes));
    }
    // Source clamps and series losses affect modes, not physical connectivity.
    let mut fixed = wires.clone();
    let mut representative = |p: Node| {
        let i = component_root(&mut wires, p.unwrap_or(nodes));
        (i != nodes).then_some(i)
    };
    // A closed channel already covers the states of its own body diode.
    let bodies: BTreeSet<_> = devices.iter().filter_map(Device::body_diode).collect();
    let branches = devices.iter().filter(|d| {
        !d.is_ideal_short()
            && !matches!(d.kind, Kind::Voltmeter)
            && d.branch.is_none_or(|branch| !bodies.contains(&branch))
    });
    let mut degree = BTreeMap::new();
    for pin in branches.clone().flat_map(terminals) {
        *degree.entry(representative(pin)).or_insert(0) += 1;
    }
    let mut diodes = BTreeSet::new();
    let mut switches = Vec::new();
    let mut transformers = Vec::new();
    let mut timed = Vec::new();
    for d in branches {
        let port = (representative(d.p), representative(d.n));
        match d.kind {
            Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { voltage: true, .. } => {
                join(&mut fixed, d.p.unwrap_or(nodes), d.n.unwrap_or(nodes))
            }
            // Ignore shunt loads, retain the path through series losses.
            Kind::Resistance { input: None, .. }
                if degree[&port.0] == 2 || degree[&port.1] == 2 =>
            {
                join(&mut fixed, d.p.unwrap_or(nodes), d.n.unwrap_or(nodes))
            }
            Kind::IdealTransformer { p2, n2, ratio } => transformers.push((port, (p2, n2), ratio)),
            Kind::Diode(_) => {
                diodes.insert(port);
            }
            Kind::Nmos(_) => switches.push(port),
            Kind::TimedSwitch(ref sw) => timed.push((port, sw)),
            _ => {}
        }
    }

    // With the source voltage fixed, either clamp of a bridge leg fixes
    // the same incremental voltage. Include one and two free legs (Coss).
    let mut root = |p: Node| component_root(&mut fixed, p.unwrap_or(nodes));
    let switches: BTreeSet<_> = switches
        .into_iter()
        .map(|(p, n)| {
            let (a, b) = (root(p), root(n));
            (a.min(b), a.max(b))
        })
        .filter(|(a, b)| a != b)
        .collect();
    let mut clamps = vec![vec![]];
    if !switches.is_empty() {
        if switches.len() > 1 {
            clamps.extend(switches.iter().map(|&port| vec![port]));
        }
        clamps.push(switches.into_iter().collect());
    }
    let mut times = vec![0.0];
    times.extend(
        timed
            .iter()
            .map(|(_, s)| s.at)
            .filter(|&t| t > 0.0 && t < stop),
    );
    times.sort_by(f64::total_cmp);
    times.dedup();
    if diodes.len() > MAX_STATES {
        return None;
    }
    let rectifiers = rectifier_states(&diodes)?;
    // Limit work on each inspect by the reduced problem size, not by
    // the number of probes, control blocks or series ammeters.
    if storage.len() + transformers.len() > MAX_COLUMNS
        || times.len() * clamps.len() * rectifiers.len() > MAX_STATES
    {
        return None;
    }
    let scales: Vec<_> = storage.iter().map(|(_, s)| s.scale).collect();
    let mut best = None;
    for time in times {
        let mut base = fixed.clone();
        for &((a, b), sw) in &timed {
            if sw.closed(time) {
                join(&mut base, a.unwrap_or(nodes), b.unwrap_or(nodes));
            }
        }
        for clamp in &clamps {
            for rectifier in &rectifiers {
                let mut parent = base.clone();
                for &(a, b) in clamp {
                    join(&mut parent, a, b);
                }
                for &(a, b) in rectifier {
                    join(&mut parent, a.unwrap_or(nodes), b.unwrap_or(nodes));
                }
                let mut rows = BTreeMap::new();
                let width = storage.len() + transformers.len();
                let mut stamp = |j: usize, (p, n): Port, scale: f64| {
                    for (node, x) in [(p, scale), (n, -scale)] {
                        let k = component_root(&mut parent, node.unwrap_or(nodes));
                        if k != nodes {
                            rows.entry(k).or_insert_with(|| vec![0.0; width])[j] += x;
                        }
                    }
                };
                for (j, &(port, secondary, ratio)) in transformers.iter().enumerate() {
                    stamp(j, port, 1.0);
                    stamp(j, secondary, -ratio);
                }
                for (j, (d, _)) in storage.iter().enumerate() {
                    stamp(transformers.len() + j, (d.p, d.n), 1.0);
                }
                let Some((hz, mode)) = dominant(rows.into_values().collect(), nc, &scales) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(previous, _)| hz > *previous) {
                    let ids = storage
                        .iter()
                        .zip(mode)
                        .filter(|(_, x)| x.abs() > 1e-9)
                        .map(|((d, _), _)| d.id.to_owned())
                        .collect();
                    best = Some((hz, ids));
                }
            }
        }
    }
    best
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn subtract(a: &mut [f64], b: &[f64], factor: f64) {
    for (x, y) in a.iter_mut().zip(b) {
        *x -= factor * y;
    }
}

/// Each row is a variation of one node potential, expressed as branch
/// voltages. Eliminate voltage constraints first, then separate independent
/// capacitor voltages from variations that only change inductor voltages.
fn dominant(mut rows: Vec<Vec<f64>>, nc: usize, scales: &[f64]) -> Option<(f64, Vec<f64>)> {
    let fixed = rows.first()?.len() - scales.len();
    let mut rank = 0;
    let mut start = 0;
    for j in 0..fixed + nc {
        if j == fixed {
            start = rank;
        }
        let Some(pivot) =
            (rank..rows.len()).max_by(|&i, &k| rows[i][j].abs().total_cmp(&rows[k][j].abs()))
        else {
            if j < fixed {
                return None;
            }
            break;
        };
        if rows[pivot][j].abs() < 1e-12 {
            continue;
        }
        rows.swap(rank, pivot);
        let (head, tail) = rows.split_at_mut(rank + 1);
        let b = &head[rank];
        for a in tail {
            let ratio = a[j] / b[j];
            if ratio != 0.0 {
                subtract(&mut a[j..], &b[j..], ratio);
            }
        }
        rank += 1;
    }
    if start == rank {
        return None;
    }
    // In energy coordinates the eigenproblem is ||vL / sqrt(L)||²
    // versus ||sqrt(C) vC||². Project away the massless nodes (KCL)
    // before normalizing the capacitive basis.
    let mut constraints = Vec::<Vec<f64>>::new();
    let mut modes = Vec::<Vec<f64>>::new();
    for i in (start..rows.len()).rev() {
        let mut row = rows[i][fixed..].to_vec();
        for (j, (x, s)) in row.iter_mut().zip(scales).enumerate() {
            *x *= if j < nc { s.sqrt() } else { 1.0 / s.sqrt() };
        }
        let l = &mut row[nc..];
        let norm = dot(l, l).sqrt();
        for b in &constraints {
            let factor = dot(l, b);
            subtract(l, b, factor);
        }
        let residual = dot(l, l).sqrt();
        if residual <= 1e-12 * norm {
            l.fill(0.0);
        }
        if i >= rank {
            if residual > 1e-12 * norm {
                constraints.push(l.iter().map(|v| v / residual).collect());
            }
            continue;
        }
        for b in &modes {
            let factor = dot(&row[..nc], &b[..nc]);
            subtract(&mut row, b, factor);
        }
        let length = dot(&row[..nc], &row[..nc]).sqrt();
        for x in &mut row {
            *x /= length;
        }
        modes.push(row);
    }
    // One-sided Jacobi SVD. Rotate the capacitor coordinates too, so the
    // reported part IDs belong to the selected mode, not the entire circuit.
    for _ in 0..32 {
        let mut changed = false;
        for i in 1..modes.len() {
            let (before, after) = modes.split_at_mut(i);
            let a = &mut after[0];
            for b in before {
                let aa = dot(&a[nc..], &a[nc..]);
                let bb = dot(&b[nc..], &b[nc..]);
                let ab = dot(&a[nc..], &b[nc..]);
                if ab.abs() <= 1e-14 * aa.max(bb) {
                    continue;
                }
                changed = true;
                let (s, c) = (0.5 * (2.0 * ab).atan2(aa - bb)).sin_cos();
                for (x, y) in a.iter_mut().zip(b) {
                    (*x, *y) = (c * *x + s * *y, c * *y - s * *x);
                }
            }
        }
        if !changed {
            let omega = |a: &Vec<f64>| dot(&a[nc..], &a[nc..]).sqrt();
            let mut mode = modes
                .into_iter()
                .max_by(|a, b| omega(a).total_cmp(&omega(b)))?;
            let w = omega(&mode);
            if !w.is_finite() || w <= 0.0 {
                return None;
            }
            for x in &mut mode[nc..] {
                *x /= w;
            }
            return Some((w / TAU, mode));
        }
    }
    None
}
