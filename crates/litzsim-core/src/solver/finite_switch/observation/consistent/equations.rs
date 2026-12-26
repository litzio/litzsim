//! Rank tests use only port incidence (including transformer ratios).
//! Never choose the rank from a resistance, capacitance or probe width.
use super::*;

#[derive(Clone, Default)]
struct Row {
    terms: Vec<(usize, f64)>,
    rhs: f64,
}

#[test]
fn residual_scales_with_both_sides_of_each_equation() {
    let row = Row {
        terms: vec![(0, 1.), (1, -1.)],
        rhs: 0.,
    };
    let check = |x: &[f64]| row.check(x, &mut 0., &mut 0.);
    assert!(check(&[1., 1. + 1.5e-8]).is_ok());
    assert!(check(&[0., 1e-9]).is_ok());
    assert_eq!(check(&[1., 1. + 3e-8]), Err(Failure::Residual));
    assert_eq!(check(&[0., 2e-9]), Err(Failure::Residual));
}

impl Row {
    fn add(&mut self, index: Node, coefficient: f64) {
        if let Some(i) = index {
            self.terms.push((i, coefficient));
        }
    }
    fn combine(&mut self, other: &Self, scale: f64) {
        self.terms
            .extend(other.terms.iter().map(|&(i, a)| (i, scale * a)));
        self.rhs += scale * other.rhs;
    }
    fn value(&self, x: &[f64]) -> f64 {
        self.terms.iter().map(|&(i, a)| x[i] * a).sum::<f64>() - self.rhs
    }
    fn check(&self, x: &[f64], max: &mut f64, ratio: &mut f64) -> Result<(), Failure> {
        let error = self.value(x).abs();
        let scale = self.rhs.abs()
            + self
                .terms
                .iter()
                .map(|&(i, a)| (x[i] * a).abs())
                .sum::<f64>();
        if !error.is_finite() || !scale.is_finite() {
            return Err(Failure::NonFinite);
        }
        *max = max.max(error);
        *ratio = ratio.max(error / (1e-9_f64.max(1e-8 * scale)));
        if *ratio > 1. {
            return Err(Failure::Residual);
        }
        Ok(())
    }
}

// A basis row is a port with a unit pivot and the same linear
// combination of the original ports. A dependent port returns its loop.
struct Basis(Vec<Option<(Vec<f64>, Row)>>);
impl Basis {
    fn insert(&mut self, port: &Row, branch: Node) -> Option<Row> {
        let mut v = vec![0.; self.0.len()];
        for &(i, a) in &port.terms {
            v[i] += a;
        }
        let mut combination = Row::default();
        combination.add(branch, 1.);
        for i in 0..v.len() {
            let a = v[i];
            if a == 0. {
                continue;
            }
            if let Some((row, prior)) = &self.0[i] {
                for j in i..v.len() {
                    v[j] -= a * row[j];
                }
                combination.combine(prior, -a);
            } else {
                for x in &mut v {
                    *x /= a;
                }
                for (_, x) in &mut combination.terms {
                    *x /= a;
                }
                self.0[i] = Some((v, combination));
                return None;
            }
        }
        Some(combination)
    }

    // A free node voltage is a cut direction orthogonal to every
    // non-current-held port. Its KCL involves only held currents.
    fn cut(&self, free: usize) -> Vec<f64> {
        let mut v = vec![0.; self.0.len()];
        v[free] = 1.;
        for (i, row) in self.0.iter().enumerate().rev() {
            if let Some((a, _)) = row {
                v[i] = -a[i + 1..]
                    .iter()
                    .zip(&v[i + 1..])
                    .map(|(a, b)| a * b)
                    .sum::<f64>();
            }
        }
        v
    }
}

pub(super) struct System {
    nodes: usize,
    original: Vec<Row>,
    rate: Vec<Row>,
    replacements: Vec<(usize, Row)>,
    gauges: Vec<usize>,
    held_current: Vec<usize>,
    sources: Vec<usize>,
}

impl System {
    pub(super) fn new(
        devices: &[Device],
        size: usize,
        gauges: &[usize],
        commands: &[(usize, Command)],
    ) -> Result<Self, Failure> {
        let nodes = devices
            .iter()
            .filter_map(|d| d.branch)
            .min()
            .unwrap_or(size);
        let mut voltage = Basis(vec![None; nodes]);
        let mut connected = Basis(vec![None; nodes]);
        let mut system = Self {
            nodes,
            original: vec![Row::default(); size],
            rate: vec![Row::default(); size],
            replacements: vec![],
            gauges: gauges.to_vec(),
            held_current: vec![],
            sources: commands.iter().map(|(k, _)| *k).collect(),
        };
        for &i in gauges {
            let mut gauge = Row::default();
            gauge.add(Some(i), 1.);
            connected.insert(&gauge, None);
        }
        let mut loops = vec![];
        for d in devices {
            if matches!(d.kind, Kind::Voltmeter) {
                continue;
            }
            let mut port = Row::default();
            port.add(d.p, 1.);
            port.add(d.n, -1.);
            if let Some((p, n, ratio)) = d.transformer() {
                port.add(p, -ratio);
                port.add(n, ratio);
                // The combined port substitutes is = -n ip into KCL.
                // Recover the second current in its original MNA slot.
                let k = d.branch();
                system.original[k + 1].add(Some(k + 1), 1.);
                system.original[k + 1].add(Some(k), ratio);
            }
            if let Kind::Resistance { ohms, .. } = d.kind {
                for &(i, a) in &port.terms {
                    system.original[i].combine(&port, a / ohms);
                }
                connected.insert(&port, None);
                continue;
            }
            let k = d.branch();
            for &(i, a) in &port.terms {
                system.original[i].add(Some(k), a);
            }
            let mut row = port.clone();
            let mut resistance = d.series_resistance;
            let mut current = false;
            let rate = &mut system.rate[k];
            match d.kind {
                Kind::Storage(s) => {
                    current = s.variable == Variable::Current;
                    row.rhs = s.state;
                    if current {
                        rate.combine(&port, 1. / s.scale);
                        rate.add(Some(k), -resistance / s.scale);
                    } else {
                        rate.add(Some(k), 1. / s.scale);
                    }
                }
                Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { .. } => {
                    let cmd = commands
                        .iter()
                        .find(|(i, _)| *i == k)
                        .ok_or(Failure::UnsupportedCommand)?
                        .1;
                    row.rhs = cmd.value;
                    rate.rhs = -cmd.slope;
                    current = matches!(d.kind, Kind::SignalSource { voltage: false, .. });
                    if matches!(d.kind, Kind::SignalSource { .. }) {
                        resistance = 0.;
                    }
                }
                Kind::Nmos(_) | Kind::TimedSwitch(_) | Kind::Diode(_) => {
                    if d.is_open_switch() {
                        resistance = SWITCH_OFF_OHMS;
                    } else {
                        if resistance == 0. {
                            resistance = SWITCH_ON_OHMS;
                        }
                        if let Kind::Diode(vf) = d.kind {
                            row.rhs = vf;
                        }
                    }
                }
                Kind::IdealTransformer { .. } | Kind::Ammeter => {}
                Kind::Resistance { .. } | Kind::Voltmeter => unreachable!(),
            }
            if current {
                row.terms.clear();
                row.add(Some(k), 1.);
                system.held_current.push(k);
            } else {
                connected.insert(&port, None);
                if resistance != 0. {
                    row.add(Some(k), -resistance);
                } else if let Some(combination) = voltage.insert(&port, Some(k)) {
                    loops.push((k, combination));
                }
            }
            system.original[k] = row;
        }
        for (k, combination) in loops {
            system.replace(k, combination)?;
        }
        for i in 0..nodes {
            if connected.0[i].is_some() {
                continue;
            }
            let cut = connected.cut(i);
            let mut combination = Row::default();
            for (j, a) in cut.into_iter().enumerate() {
                if a == 0. {
                    continue;
                }
                for &(k, b) in &system.original[j].terms {
                    if system.held_current.contains(&k) {
                        combination.add(Some(k), a * b);
                    }
                }
            }
            system.replace(i, combination)?;
        }
        Ok(system)
    }

    // Differentiate the dependent voltage sum or current balance once.
    // Retain its original equation for an independent check after solving.
    fn replace(&mut self, index: usize, combination: Row) -> Result<(), Failure> {
        let cut = index < self.nodes;
        let mut sum = 0.;
        let mut magnitude = 0.;
        let mut derivative = Row::default();
        let mut source = false;
        for (k, a) in combination.terms {
            source |= self.sources.contains(&k);
            let term = a * self.original[k].rhs;
            sum += term;
            magnitude += term.abs();
            derivative.combine(&self.rate[k], a);
        }
        if sum.abs() > 1e-9_f64.max(magnitude * 1e-8) {
            if source && !derivative.terms.is_empty() {
                return Err(if cut {
                    Failure::ForcedCurrentJump
                } else {
                    Failure::ForcedVoltageJump
                });
            }
            return Err(if cut {
                Failure::CurrentConflict
            } else {
                Failure::VoltageConflict
            });
        }
        if derivative.terms.is_empty() {
            if derivative.rhs != 0. {
                return Err(if cut {
                    Failure::CurrentConflict
                } else {
                    Failure::VoltageConflict
                });
            }
            return Err(if cut {
                Failure::FloatingVoltage
            } else {
                Failure::CirculatingCurrent
            });
        }
        self.replacements.push((index, derivative));
        Ok(())
    }

    pub(super) fn solve(&self, modes: Vec<(bool, bool)>) -> Result<(Solution, Vec<f64>), Failure> {
        let n = self.original.len();
        let mut a = factor::MatrixBuffer::new(n);
        let mut rhs = vec![0.; n];
        let mut cuts = 0;
        for (i, row) in self.original.iter().enumerate() {
            let row =
                if let Some((_, replacement)) = self.replacements.iter().find(|(k, _)| *k == i) {
                    cuts += usize::from(i < self.nodes);
                    replacement
                } else {
                    row
                };
            for &(j, v) in &row.terms {
                a.add(i, j, v);
            }
            rhs[i] = row.rhs;
        }
        for &i in &self.gauges {
            a.set_gauge(i);
        }
        let mut factors = factor::Factors::default();
        factors.build(&mut a).map_err(|_| Failure::Singular)?;
        let mut x = vec![0.; n];
        if !factors.apply(&rhs, &mut x) {
            return Err(Failure::NonFinite);
        }
        let mut s = Solution {
            x,
            modes,
            kcl: 0.,
            kvl: 0.,
            differentiated: 0.,
            ratio: 0.,
            cuts,
            loops: self.replacements.len() - cuts,
        };
        for (i, row) in self.original.iter().enumerate() {
            let peak = if i < self.nodes || self.held_current.contains(&i) {
                &mut s.kcl
            } else {
                &mut s.kvl
            };
            row.check(&s.x, peak, &mut s.ratio)?;
            rhs[i] = self.rate[i].value(&s.x);
        }
        for (i, row) in &self.replacements {
            row.check(&s.x, &mut s.differentiated, &mut s.ratio)?;
            // The homogeneous choice for the free derivatives can change
            // loop currents and cut potentials, never a finite switch port.
            rhs[*i] = 0.;
        }
        let mut slope = vec![0.; n];
        if !factors.apply(&rhs, &mut slope) {
            return Err(Failure::NonFinite);
        }
        Ok((s, slope))
    }
}
