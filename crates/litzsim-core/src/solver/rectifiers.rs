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

pub(super) fn groups(devices: &[Device<'_>]) -> Vec<Group> {
    let mut incident = BTreeMap::<Node, Vec<usize>>::new();
    for (index, device) in devices.iter().enumerate() {
        if !matches!(device.kind, Kind::Voltmeter) {
            incident.entry(device.p).or_default().push(index);
            incident.entry(device.n).or_default().push(index);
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
        .into_values()
        .filter(|paths| paths.len() > 1)
        .map(Group)
        .collect()
}

pub(super) fn reduce<'a>(devices: &[Device<'a>], groups: &[Group]) -> Vec<Device<'a>> {
    let mut reduced = devices.to_vec();
    for group in groups {
        group.reduce(devices, &mut reduced);
    }
    reduced
}

pub(super) fn restore(
    devices: &mut [Device<'_>],
    reduced: &[Device<'_>],
    groups: &[Group],
    x: &mut [f64],
    derivatives: &[super::right_limit::Row],
) {
    for (device, solved) in devices.iter_mut().zip(reduced) {
        device.conducting = solved.conducting;
    }
    for group in groups {
        group.restore(devices, reduced, x, derivatives);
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

    fn restore(
        &self,
        devices: &mut [Device<'_>],
        reduced: &[Device<'_>],
        x: &mut [f64],
        derivatives: &[super::right_limit::Row],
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
            .iter()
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
                let mut audit = Some(audit::Collector::new(&devices, false));
                for sample in [Sample::step(0.0, 0.0), Sample::step(1e-7, 0.0)] {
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
