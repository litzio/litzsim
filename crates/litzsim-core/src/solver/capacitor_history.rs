//! Coordinates for the stored voltages, chosen on the accepted (left) topology.
//! Independent capacitor voltages integrate current. Each remaining capacitor
//! closes a voltage loop, so its state follows from Kirchhoff's voltage law.
use super::{Device, Error, Kind, sine_voltage};
use num_rational::BigRational;
use num_traits::ToPrimitive;

#[derive(Clone, Copy)]
struct Edge {
    to: usize,
    device: usize,
    forward: bool,
}

struct Dependency {
    capacitor: usize,
    terms: Vec<Edge>,
}

pub(super) struct Constraints {
    ground: usize,
    switches: Vec<(usize, bool)>,
    paths: Vec<Dependency>,
}

impl Constraints {
    pub(super) fn new(devices: &[Device<'_>], ground: usize) -> Self {
        let mut result = Self {
            ground,
            switches: Vec::new(),
            paths: Vec::new(),
        };
        // If even the all-closed graph has no dependent capacitor, no gate
        // transition can introduce one. Ordinary ODE circuits pay no per-step cost.
        if !dependencies(devices, ground, true).is_empty() {
            result.switches = devices
                .iter()
                .enumerate()
                .filter(|(_, d)| {
                    matches!(d.kind, Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_))
                })
                .map(|(i, d)| (i, !d.is_open_switch()))
                .collect();
            result.paths = dependencies(devices, ground, false);
        }
        result
    }

    pub(super) fn commit(
        &mut self,
        devices: &mut [Device<'_>],
        x: &[f64],
        time: f64,
        h: f64,
    ) -> Result<(), Error> {
        let mut changed = false;
        for (i, was_closed) in &mut self.switches {
            let closed = !devices[*i].is_open_switch();
            changed |= closed != *was_closed;
            *was_closed = closed;
        }
        if changed {
            self.paths = dependencies(devices, self.ground, false);
        }
        for (i, device) in devices.iter_mut().enumerate() {
            match &mut device.kind {
                Kind::Inductor(_, current) => *current = x[device.branch.expect("inductor branch")],
                Kind::Capacitor(c, voltage)
                    if self
                        .paths
                        .binary_search_by_key(&i, |p| p.capacitor)
                        .is_err() =>
                {
                    *voltage += (h / *c) * x[device.branch.expect("capacitor branch")];
                    device.exact_voltage = None;
                }
                _ => {}
            }
        }
        for path in &self.paths {
            let term = |edge: &Edge| {
                let voltage = match devices[edge.device].kind {
                    Kind::Dc(v) | Kind::Capacitor(_, v) => v,
                    Kind::Sine(a, f) => sine_voltage(a, f, time),
                    _ => unreachable!("only non-short voltage drops are retained"),
                };
                if edge.forward { voltage } else { -voltage }
            };
            let (voltage, exact) = match path.terms.as_slice() {
                [] => (0.0, None),
                [edge] => (term(edge), None),
                terms => {
                    let sum = terms
                        .iter()
                        .try_fold(BigRational::from_integer(0.into()), |sum, edge| {
                            BigRational::from_float(term(edge)).map(|v| sum + v)
                        });
                    let Some(sum) = sum else {
                        return Err(Error::invalid(
                            devices[path.capacitor].id,
                            format!("Non-finite voltage constraint at {time} s"),
                        ));
                    };
                    let v = sum.to_f64().unwrap_or(f64::NAN);
                    (v, Some(Box::new(sum)))
                }
            };
            let cap = &mut devices[path.capacitor];
            if !voltage.is_finite() {
                return Err(Error::invalid(
                    cap.id,
                    format!("Non-finite voltage constraint at {time} s"),
                ));
            }
            let Kind::Capacitor(_, stored) = &mut cap.kind else {
                unreachable!()
            };
            *stored = voltage;
            cap.exact_voltage = exact;
        }
        Ok(())
    }
}

fn dependencies(devices: &[Device<'_>], ground: usize, all_closed: bool) -> Vec<Dependency> {
    let mut tree = vec![Vec::<Edge>::new(); ground + 1];
    let mut parent: Vec<_> = (0..=ground).collect();
    fn root(parent: &mut [usize], mut n: usize) -> usize {
        while parent[n] != n {
            parent[n] = parent[parent[n]];
            n = parent[n];
        }
        n
    }
    let sources = devices.iter().enumerate().filter(|(_, d)| match d.kind {
        Kind::Dc(_) | Kind::Sine(..) => d.series_resistance == 0.0,
        Kind::Ammeter => true,
        Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => all_closed || !d.is_open_switch(),
        _ => false,
    });
    let capacitors = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| matches!(d.kind, Kind::Capacitor(..)) && d.series_resistance == 0.0);
    let mut result = Vec::new();
    // Independent sources and closed ideal connections get priority. Every
    // capacitor subsequently added to the tree is an independent coordinate.
    for (index, d) in sources.chain(capacitors) {
        let (p, n) = (d.p.unwrap_or(ground), d.n.unwrap_or(ground));
        let (a, b) = (root(&mut parent, p), root(&mut parent, n));
        if a != b {
            parent[a] = b;
            tree[p].push(Edge {
                to: n,
                device: index,
                forward: true,
            });
            tree[n].push(Edge {
                to: p,
                device: index,
                forward: false,
            });
        } else if matches!(d.kind, Kind::Capacitor(..)) {
            let mut via = vec![None; ground + 1];
            let mut stack = vec![p];
            while let Some(i) = stack.pop() {
                if i == n {
                    break;
                }
                for &edge in &tree[i] {
                    if edge.to != p && via[edge.to].is_none() {
                        via[edge.to] = Some((i, edge));
                        stack.push(edge.to);
                    }
                }
            }
            let mut terms = Vec::new();
            let mut i = n;
            while i != p {
                let (previous, edge) = via[i].expect("connected tree nodes have a path");
                if matches!(
                    devices[edge.device].kind,
                    Kind::Dc(_) | Kind::Sine(..) | Kind::Capacitor(..)
                ) {
                    terms.push(edge);
                }
                i = previous;
            }
            result.push(Dependency {
                capacitor: index,
                terms,
            });
        }
    }
    result
}
