//! Holding the currents across an inductor cutset leaves the common voltage
//! of the island free. Replace one redundant KCL row by its time derivative
//! while retaining every held current and all differential voltages.
use super::{BTreeMap, Device, Kind, Sample, assemble, component_root, factor::MatrixBuffer};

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
