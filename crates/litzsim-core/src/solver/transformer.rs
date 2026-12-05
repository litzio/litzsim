//! Voltage constraints in the exact two-port circuit.
use super::constitutive::{Impedance, Scalar};
use super::right_limit::{Row, dot, insert};
use super::{Device, Node, Sample, component_root, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{One, Zero};

fn port(row: &mut Row, p: Node, n: Node, scale: &Q) {
    if let Some(p) = p {
        row[p] += scale;
    }
    if let Some(n) = n {
        row[n] -= scale;
    }
}

fn weighted_port(device: &Device, nodes: usize) -> Option<Row> {
    let (p2, n2, ratio) = device.transformer()?;
    let mut row = vec![Q::zero(); nodes];
    port(&mut row, device.p, device.n, &Q::one());
    port(&mut row, p2, n2, &-Q::raw(ratio));
    Some(row)
}

/// Complete the pencil only along common-mode translations that preserve
/// both individual winding drops. Their KCL sum is redundant at every h.
pub(super) fn fix_pencil_gauges(ds: &[Device], matrix: &mut [Row]) {
    let nodes = ds
        .iter()
        .filter_map(|d| d.branch)
        .min()
        .unwrap_or(matrix.len());
    let roots = gauge_components(ds, nodes);
    for (i, row) in matrix[..nodes].iter_mut().enumerate() {
        if roots[i] != roots[nodes] {
            for (j, coefficient) in row[..nodes].iter_mut().enumerate() {
                if roots[i] == roots[j] {
                    *coefficient += Q::one();
                }
            }
        }
    }
}

pub(super) fn gauge_components(ds: &[Device], nodes: usize) -> Vec<usize> {
    components(ds, nodes, true)
}

/// A sufficient structural proof for strict right-limit labels. If ordinary
/// passive paths already fix both transformer drops, the remaining voltage
/// directions are exactly the common translations fixed by the gauge rows.
pub(super) fn pure_gauge(ds: &[Device], nodes: usize) -> bool {
    let passive = components(ds, nodes, false);
    let same = |p: Node, n: Node| passive[p.unwrap_or(nodes)] == passive[n.unwrap_or(nodes)];
    ds.iter().all(|d| {
        d.transformer()
            .is_none_or(|(p2, n2, _)| same(d.p, d.n) && same(p2, n2))
    })
}

fn components(ds: &[Device], nodes: usize, include_transformer: bool) -> Vec<usize> {
    let sample = Sample::step(1.0, 0.0);
    let mut components: Vec<_> = (0..=nodes).collect();
    let mut join = |p: Node, n: Node| {
        let a = component_root(&mut components, p.unwrap_or(nodes));
        let b = component_root(&mut components, n.unwrap_or(nodes));
        components[a] = b;
    };
    for d in ds {
        if let Some((p2, n2, _)) = d.transformer() {
            if include_transformer {
                join(d.p, d.n);
                join(p2, n2);
            }
        } else if d.step_impedance(sample) != Impedance::Open {
            join(d.p, d.n);
        }
    }
    (0..=nodes)
        .map(|j| component_root(&mut components, j))
        .collect()
}

/// Compare the rank increment of the transformer rows with and without held
/// capacitors. Ordinary dependent voltage rows remain the existing reduction's
/// responsibility. A new dependence through a transformer needs a weighted
/// capacitor reduction, which the current differentiated KVL does not supply.
pub(super) fn voltage_conflict(ds: &[Device], nodes: usize, sample: Sample) -> Option<Vec<usize>> {
    let mut ideal = vec![None; nodes];
    let mut held = Vec::new();
    for (i, d) in ds.iter().enumerate() {
        if d.ideal_voltage(sample).is_none() {
            continue;
        }
        let mut row = vec![Q::zero(); nodes];
        port(&mut row, d.p, d.n, &Q::one());
        if d.held_voltage(sample).is_some() {
            held.push((i, row));
        } else {
            insert(&mut ideal, row);
        }
    }
    let mut augmented = ideal.clone();
    for (_, row) in &held {
        insert(&mut augmented, row.clone());
    }
    for (i, d) in ds.iter().enumerate() {
        if let Some(row) = weighted_port(d, nodes) {
            let independent = insert(&mut ideal, row.clone()).is_some();
            if insert(&mut augmented, row).is_none() {
                let mut ids = vec![i];
                ids.extend(ds.iter().enumerate().filter_map(|(j, d)| {
                    (j != i && (d.ideal_voltage(sample).is_some() || d.transformer().is_some()))
                        .then_some(j)
                }));
                if !independent {
                    ids.retain(|&j| ds[j].held_voltage(sample).is_none());
                }
                return Some(ids);
            }
        }
    }
    None
}

/// Inspect the voltage nullspace after releasing tied closed rectifiers.
/// All finite passive branches preserve their voltage differences in a
/// translation of the same mode and state trajectory.
pub(super) fn potential(
    ds: &[Device],
    x: &super::right_limit::Series,
    nodes: usize,
) -> super::potential::Potential {
    use super::potential::Potential;
    let mut basis = vec![None; nodes];
    for d in ds {
        let row = if let Some(row) = weighted_port(d, nodes) {
            row
        } else {
            if d.is_open_switch() || (d.step_impedance(Sample::step(1.0, 0.0)) == Impedance::Open) {
                continue;
            }
            let mut row = vec![Q::zero(); nodes];
            port(&mut row, d.p, d.n, &Q::one());
            if switch_sign(d).is_some() && x.zero_column(d.branch()) {
                continue;
            }
            row
        };
        insert(&mut basis, row);
    }
    let mut unique = true;
    for j in (0..nodes).filter(|&j| basis[j].is_none()) {
        unique = false;
        let mut direction: Row = basis
            .iter()
            .map(|r| r.as_ref().map_or_else(Q::zero, |r| -&r[j]))
            .collect();
        direction[j] = Q::one();
        for d in ds {
            let Some((p2, n2, _)) = d.transformer() else {
                continue;
            };
            let at = |node: Node| node.map_or_else(Q::zero, |k| direction[k].clone());
            if at(d.p) != at(d.n) || at(p2) != at(n2) {
                return Potential::Unbounded(j);
            }
        }
        if !x.all_zero(|r| dot(&direction, &r[..nodes]).is_zero()) {
            // A binding zero-current clamp could make this direction
            // infeasible. Delegate when the unconstrained representative
            // cannot certify the minimum.
            return Potential::Delegated;
        }
    }
    Potential::Minimum { unique }
}
