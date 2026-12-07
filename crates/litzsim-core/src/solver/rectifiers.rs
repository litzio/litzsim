use super::{Device, Kind, Node, TimedSwitch};
use std::collections::{BTreeMap, BTreeSet};

struct Path {
    device: usize,
    // Positive branch current (p to n) relative to the sorted endpoint pair.
    direction: f64,
    // Positive meter current relative to positive device current.
    meters: Vec<(usize, f64, Node)>,
}

pub(super) struct Group(Vec<Path>);

fn paths(devices: &[Device<'_>]) -> BTreeMap<(Node, Node), Vec<Path>> {
    let mut incident = BTreeMap::<Node, Vec<usize>>::new();
    for (index, device) in devices.iter().enumerate() {
        if !matches!(device.kind, Kind::Voltmeter) {
            incident.entry(device.p).or_default().push(index);
            incident.entry(device.n).or_default().push(index);
            if let Some((p2, n2, _)) = device.transformer() {
                incident.entry(p2).or_default().push(index);
                incident.entry(n2).or_default().push(index);
            }
        }
    }
    let mut paths = BTreeMap::<(Node, Node), Vec<Path>>::new();
    for (index, device) in devices.iter().enumerate() {
        if !matches!(device.kind, Kind::Nmos(_) | Kind::Diode) {
            continue;
        }
        let mut meters = Vec::new();
        let mut seen = BTreeSet::from([index]);
        let mut endpoint = |mut node: Node, outward: f64| {
            let mut incoming = index;
            loop {
                let neighbors = &incident[&node];
                if neighbors.len() != 2 {
                    break;
                }
                let next = if neighbors[0] == incoming {
                    neighbors[1]
                } else {
                    neighbors[0]
                };
                let meter = &devices[next];
                if !matches!(meter.kind, Kind::Ammeter) || !seen.insert(next) {
                    break;
                }
                let from_p = meter.p == node;
                meters.push((
                    meter.branch(),
                    if from_p { outward } else { -outward },
                    node,
                ));
                node = if from_p { meter.n } else { meter.p };
                incoming = next;
            }
            node
        };
        let p = endpoint(device.p, -1.0);
        let n = endpoint(device.n, 1.0);
        if p != n {
            let (key, direction) = if p < n { ((p, n), 1.0) } else { ((n, p), -1.0) };
            paths.entry(key).or_default().push(Path {
                device: index,
                direction,
                meters,
            });
        }
    }
    paths
}

/// Branches whose variation can be a rectifier current or its series probe.
pub(super) fn current_columns(devices: &[Device<'_>], n: usize) -> (Vec<bool>, Vec<bool>) {
    let mut physical = vec![false; n];
    let mut internal = vec![false; n];
    for path in paths(devices).values().flatten() {
        let device = &devices[path.device];
        if device.series_resistance == 0.0 {
            physical[device.branch()] = true;
            internal[device.branch()] = true;
            for &(branch, _, _) in &path.meters {
                internal[branch] = true;
            }
        }
    }
    (physical, internal)
}

/// Remove the redundant KVL rows of a pure ideal-rectifier circulation
/// in a frozen response. The replacement applies the same squared-current
/// objective, without counting a series probe a second time.
pub(super) fn constrain_circulations(devices: &[Device<'_>], rows: &mut [super::right_limit::Row]) {
    use super::right_limit::{Row, insert};
    use num_rational::BigRational as Q;
    use num_traits::{One, Zero};

    let n = rows.len();
    let (physical, internal) = current_columns(devices, n);
    let mut basis = vec![None; n];
    let nodes = devices.iter().filter_map(|d| d.branch).min().unwrap_or(n);
    let closed = |d: &Device<'_>| {
        d.branch.is_some_and(|j| internal[j])
            && (d.driven || d.conducting || matches!(d.kind, Kind::Ammeter))
    };
    for i in 0..nodes {
        let mut kcl = vec![Q::zero(); n];
        for d in devices.iter().filter(|d| closed(d)) {
            if d.p == Some(i) {
                kcl[d.branch()] += Q::one();
            }
            if d.n == Some(i) {
                kcl[d.branch()] -= Q::one();
            }
        }
        insert(&mut basis, kcl);
    }
    for j in devices.iter().filter(|d| closed(d)).map(Device::branch) {
        if basis[j].is_some() {
            continue;
        }
        // The corresponding combination of original short rows vanishes
        // identically: its coefficients are a circulation of the incidence
        // matrix. Thus the row at j can be replaced independently of h.
        let mut row: Row = basis
            .iter()
            .zip(&physical)
            .map(|(r, &count)| {
                if count {
                    r.as_ref().map_or_else(Q::zero, |r| -&r[j])
                } else {
                    Q::zero()
                }
            })
            .collect();
        if physical[j] {
            row[j] = Q::one();
        }
        row.push(Q::zero());
        rows[j] = row;
    }
}

pub(super) fn groups(devices: &[Device<'_>]) -> Vec<Group> {
    if super::has_transformer(devices) {
        return Vec::new();
    }
    let paths = paths(devices);
    let mut graph = BTreeMap::<Node, Vec<Node>>::new();
    if paths.values().any(|group| group.len() > 1) {
        for &(p, n) in paths.keys() {
            graph.entry(p).or_default().push(n);
            graph.entry(n).or_default().push(p);
        }
    }
    paths
        .into_iter()
        .filter_map(|((p, n), paths)| {
            if paths.len() < 2 {
                return None;
            }
            // The shortcut is valid when the total on this edge cannot
            // circulate through other rectifier paths. In a larger cycle the
            // exact objective must see the individual physical members.
            let mut pending = vec![p];
            let mut seen = BTreeSet::from([p]);
            while let Some(at) = pending.pop() {
                for &next in &graph[&at] {
                    if at == p && next == n {
                        continue;
                    }
                    if next == n {
                        return None;
                    }
                    if seen.insert(next) {
                        pending.push(next);
                    }
                }
            }
            Some(Group(paths))
        })
        .collect()
}

/// The exit functional of rectifier `device` in a fixed mode: its oriented
/// current while it conducts, otherwise its reverse voltage.
///
/// A driven short in the same group holds a blocking member at zero voltage.
/// Its label then follows the group current as `restore` assigns it, and the
/// member enters where that current turns forward through it. Its margin is
/// the group current against its forward direction.
pub(super) fn exit_row(
    devices: &[Device<'_>],
    groups: &[Group],
    device: usize,
    width: usize,
) -> super::right_limit::Row {
    use num_rational::BigRational as Q;
    use num_traits::{One, Zero};
    let d = &devices[device];
    let sign = if super::switch_sign(d) == Some(-1.0) {
        -Q::one()
    } else {
        Q::one()
    };
    let mut row = vec![Q::zero(); width];
    let shorted = (!d.conducting)
        .then(|| {
            groups
                .iter()
                .find(|g| g.contains(device) && g.0.iter().any(|path| devices[path.device].driven))
        })
        .flatten();
    if let Some(group) = shorted {
        let member = group.0.iter().find(|path| path.device == device).unwrap();
        for path in &group.0 {
            row[devices[path.device].branch()] = if member.direction == path.direction {
                -&sign
            } else {
                sign.clone()
            };
        }
    } else if d.conducting {
        row[d.branch()] = sign;
    } else {
        if let Some(p) = d.p {
            row[p] -= &sign;
        }
        if let Some(n) = d.n {
            row[n] += &sign;
        }
    }
    row
}

pub(super) fn reduce<'a>(devices: &[Device<'a>], groups: &[Group]) -> Vec<Device<'a>> {
    let mut reduced = devices.to_vec();
    for group in groups {
        group.reduce(devices, &mut reduced);
    }
    reduced
}

pub(super) fn restore<'a>(
    devices: &mut [Device<'_>],
    reduced: &[Device<'_>],
    groups: &[Group],
    x: &mut [f64],
    derivatives: impl Iterator<Item = &'a super::right_limit::Row> + Clone,
) {
    for (device, solved) in devices.iter_mut().zip(reduced) {
        device.conducting = solved.conducting;
    }
    for group in groups {
        group.restore(devices, reduced, x, derivatives.clone());
    }
}

// Lift the exact representative current to physical branches before storing
// a short positive endpoint as the next event history.
impl Path {
    fn permits(&self, devices: &[Device<'_>], current: f64) -> bool {
        let device = &devices[self.device];
        let local = self.direction * current;
        match device.kind {
            Kind::Nmos(_) => device.driven || local <= 0.0,
            Kind::Diode => local >= 0.0,
            _ => unreachable!(),
        }
    }
}

impl Group {
    pub(super) fn directional(&self, physical: &[Device<'_>]) -> bool {
        self.0.iter().any(|p| !physical[p.device].driven)
    }
    pub(super) fn direction_branch(&self, reduced: &[Device<'_>]) -> Option<usize> {
        let d = &reduced[self.0[0].device];
        (d.driven || d.conducting).then(|| d.branch())
    }
    // An ideal short in the reduced circuit stands for all its physical paths.
    pub(super) fn include_members(&self, conflict: &mut Vec<usize>, devices: &[Device<'_>]) {
        if conflict.contains(&self.0[0].device) {
            for path in &self.0 {
                conflict.push(path.device);
                for &(branch, _, _) in &path.meters {
                    if let Some(i) = devices.iter().position(|d| d.branch == Some(branch)) {
                        conflict.push(i);
                    }
                }
            }
        }
    }
    /// The exact representative current implies the physical labels that
    /// `devices` already carry. Zero current keeps every permitted path.
    pub(super) fn keeps_paths(
        &self,
        devices: &[Device<'_>],
        reduced: &[Device<'_>],
        x: &super::right_limit::Row,
    ) -> bool {
        use num_traits::Signed;
        let first = &self.0[0];
        let representative = &reduced[first.device];
        let total = &x[representative.branch()];
        let mut direction = if total.is_positive() {
            first.direction
        } else if total.is_negative() {
            -first.direction
        } else {
            0.0
        };
        if representative.p != devices[first.device].p {
            direction = -direction;
        }
        self.0.iter().all(|path| {
            let device = &devices[path.device];
            device.conducting
                == (!device.driven
                    && path.permits(devices, direction)
                    && (representative.conducting || representative.driven))
        })
    }
    pub(super) fn contains(&self, device: usize) -> bool {
        self.0.iter().any(|path| path.device == device)
    }
    pub(super) fn interior_nodes(&self) -> impl Iterator<Item = usize> + '_ {
        self.0
            .iter()
            .flat_map(|p| p.meters.iter().filter_map(|m| m.2))
    }
    fn reduce(&self, devices: &[Device<'_>], reduced: &mut [Device<'_>]) {
        // Keep meter equations and the original unknown numbering. Only the
        // representative carries the total current during the electrical solve.
        let permits = |sign| self.0.iter().any(|path| path.permits(devices, sign));
        let short = permits(1.0) && permits(-1.0);
        let representative = &self.0[0];
        for path in &self.0 {
            let device = &mut reduced[path.device];
            device.driven = false;
            device.conducting = false;
            device.kind = Kind::TimedSwitch(TimedSwitch {
                initially_closed: false,
                at: f64::MAX,
            });
        }
        let device = &mut reduced[representative.device];
        if short {
            device.driven = true;
        } else {
            device.kind = Kind::Diode;
            if !permits(representative.direction) {
                std::mem::swap(&mut device.p, &mut device.n);
            }
            device.conducting = self.0.iter().any(|path| devices[path.device].conducting);
        }
    }

    fn restore<'a>(
        &self,
        devices: &mut [Device<'_>],
        reduced: &[Device<'_>],
        x: &mut [f64],
        derivatives: impl Iterator<Item = &'a super::right_limit::Row> + Clone,
    ) {
        let first = &self.0[0];
        let representative = &reduced[first.device];
        let orientation = if representative.p == devices[first.device].p {
            1.0
        } else {
            -1.0
        };
        let total = x[representative.branch()] * first.direction * orientation;
        // At a natural zero crossing the instantaneous current is zero. Its
        // first nonzero exact coefficient chooses the paths on the right;
        // the instantaneous total is still the current distributed to ports.
        use num_traits::{Signed, Zero};
        let direction = derivatives
            .map(|x| &x[representative.branch()])
            .find(|i| !i.is_zero())
            .map_or(total, |i| {
                (if i.is_positive() { 1.0 } else { -1.0 }) * first.direction * orientation
            });
        let count = self
            .0
            .iter()
            .filter(|p| p.permits(devices, direction))
            .count();
        for path in &self.0 {
            let allowed = path.permits(devices, direction);
            let current = if allowed {
                total * path.direction / count as f64
            } else {
                0.0
            };
            let device = &mut devices[path.device];
            device.conducting =
                !device.driven && allowed && (representative.conducting || representative.driven);
            x[device.branch()] = current;
            for &(meter, sign, _) in &path.meters {
                x[meter] = sign * current;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Record, Sample, System, audit, solve_sample};
    use super::*;

    #[test]
    fn cancelling_feeds_choose_the_rising_diode_at_the_opening_edge() {
        use super::super::{Document, assemble, solve_edge};
        let doc = Document::from_bytes(include_bytes!(
            "../../tests/cutsets/cancelling-feeds.litzsim"
        ))
        .unwrap();
        let connections = doc.circuit().connections();
        let (mut devices, size, clocks) =
            assemble(&doc, &connections, &BTreeMap::new(), None).unwrap();
        let mut system = System::new(size);
        let edge = 1.1e-6;
        let mut audit = None;
        solve_sample(
            &mut devices,
            &mut system,
            &clocks,
            Sample::step(edge, 1e-6),
            audit::Phase::PositiveStep,
            &mut audit,
        )
        .unwrap();
        assert!(devices.iter().find(|d| d.id == "D2").unwrap().conducting);
        solve_edge(
            &mut devices,
            &mut system,
            &clocks,
            Sample::step(edge, edge),
            2e-6,
            None,
            &mut audit,
        )
        .unwrap();
        // R1 = 5 R0, V1 = -5 V0; VS cancels V2 at the edge.
        // Only VS has a derivative, positive into the clamp at 1.1 µs.
        for id in ["D1", "D2"] {
            let d = devices.iter().find(|d| d.id == id).unwrap();
            assert_eq!(system.rhs[d.branch()], 0., "{id}");
            assert_eq!(d.conducting, id == "D1", "{id}");
        }
    }

    #[test]
    fn positive_current_split_does_not_depend_on_initial_diode_labels() {
        for names in [["D1", "D2"], ["D2", "D1"]] {
            for labels in [[false, false], [false, true], [true, false], [true, true]] {
                let make = |id, kind, p, n, branch, conducting| Device {
                    winding_history: None,
                    id,
                    kind,
                    p,
                    n,
                    branch,
                    record: Record::default(),
                    series_resistance: 0.0,
                    driven: false,
                    conducting,
                };
                let mut devices = vec![
                    make("V", Kind::Dc(1.0), Some(0), None, Some(2), false),
                    make(
                        "R",
                        Kind::Resistance {
                            ohms: 1.0,
                            input: None,
                        },
                        Some(0),
                        Some(1),
                        None,
                        false,
                    ),
                    make(names[0], Kind::Diode, Some(1), None, Some(3), labels[0]),
                    make(names[1], Kind::Diode, Some(1), None, Some(4), labels[1]),
                ];
                let mut system = System::new(5);
                let step = 1e-7;
                let mut audit = Some(audit::Collector::new(&devices, false, step));
                for sample in [Sample::step(0.0, 0.0), Sample::step(step, 0.0)] {
                    solve_sample(
                        &mut devices,
                        &mut system,
                        &[],
                        sample,
                        audit::Phase::accepted(sample),
                        &mut audit,
                    )
                    .unwrap();
                    audit
                        .as_mut()
                        .unwrap()
                        .commit_sample(&devices, &system.rhs, sample);
                    assert_eq!(system.rhs[3..], [0.5, 0.5]);
                }
                let audit = audit.unwrap().finish();
                // With the restored half-amps the saved reduced KCL rows
                // have a backward error of 1/3.
                assert_eq!(audit.linear_residual.maximum.unwrap().eta, 0.0);
                assert_eq!(audit.mode_search.startup.choices[&1], 1);
                assert_eq!(audit.mode_search.positive_step.choices[&1], 1);
            }
        }
    }
}
