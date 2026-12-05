//! Voltage loops in a fixed mode. Eliminate the ideal port voltages first,
//! then the capacitor coordinates, with the instantaneous solver's row basis.
//! For every free capacitor the resulting column of N stamps N^T M times
//! the original companions. Each pivot stamps H M^-1 i = g' instead.
//! KVL in the node potentials supplies H u = g without another state update.
//! Specifying N^T M u and H u simultaneously is the implicit recovery with
//! H p = g, N^T M p = 0. No arbitrary particular solution enters history.
use super::constitutive::Scalar;
use super::right_limit::insert;
use super::{Device, Kind, Sample, Variable, component_root};
use num_rational::BigRational as Q;
use num_traits::{One, ToPrimitive, Zero};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Cache {
    possible: Option<bool>,
    modes: BTreeMap<Vec<u64>, Arc<Reduction>>,
}

impl Cache {
    pub fn possible(&mut self, ds: &[Device], n: usize, sample: Sample) -> bool {
        sample.h > 0.
            && *self.possible.get_or_insert_with(|| {
                if !active(ds, sample) {
                    return false;
                }
                let mut closed = ds.to_vec();
                for d in &mut closed {
                    if matches!(d.kind, Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_)) {
                        d.conducting = true;
                    }
                }
                Reduction::build(&closed, n).rank() != 0
            })
    }
    pub fn get(&mut self, ds: &[Device], n: usize, sample: Sample) -> Option<Arc<Reduction>> {
        if !self.possible(ds, n, sample) {
            return None;
        }
        let key = ds
            .iter()
            .filter(|d| matches!(d.kind, Kind::Diode | Kind::TimedSwitch(_) | Kind::Nmos(_)))
            .map(|d| u64::from(d.is_ideal_short()))
            .collect();
        if self.modes.len() >= 32 && !self.modes.contains_key(&key) {
            self.modes.clear();
        }
        let plan = self
            .modes
            .entry(key)
            .or_insert_with(|| Arc::new(Reduction::build(ds, n)));
        (!plan.rows.is_empty()).then(|| plan.clone())
    }
}

pub(super) fn active(ds: &[Device], sample: Sample) -> bool {
    sample.h > 0.
        && ds.iter().any(|d| {
            d.storage().is_some_and(|s| {
                s.variable == Variable::Voltage && s.slope.is_some() && d.series_resistance == 0.
            })
        })
}

#[derive(Default, PartialEq)]
pub(super) struct Reduction {
    rows: Vec<Constraint>,
    // Device indices and coefficients of each nontrivial free column of N.
    independent: Vec<(usize, Vec<(usize, f64)>)>,
}

#[derive(PartialEq)]
struct Constraint {
    pivot: usize,
    caps: Vec<(usize, f64)>,
    sources: Vec<(usize, f64)>,
}

impl Reduction {
    pub fn build(ds: &[Device], n: usize) -> Self {
        let nodes = ds.iter().filter_map(|d| d.branch).min().unwrap_or(n);
        let mut components: Vec<_> = (0..=nodes).collect();
        let mut connect = |d: &Device| {
            let p = component_root(&mut components, d.p.unwrap_or(nodes));
            let n = component_root(&mut components, d.n.unwrap_or(nodes));
            components[p] = n;
            p == n
        };
        let source = |d: &Device| {
            d.series_resistance == 0. && matches!(d.kind, Kind::Dc(_) | Kind::Sine(..))
        };
        let cap = |d: &Device| {
            d.series_resistance == 0.
                && d.storage().is_some_and(|s| s.variable == Variable::Voltage)
        };
        for d in ds.iter().filter(|d| d.is_ideal_short() || source(d)) {
            connect(d);
        }
        if !ds.iter().filter(|d| cap(d)).any(&mut connect) {
            return Self::default();
        }
        let caps: Vec<_> = (0..ds.len()).filter(|&i| cap(&ds[i])).collect();
        let sources: Vec<_> = (0..ds.len()).filter(|&i| source(&ds[i])).collect();
        let width = nodes + caps.len() + sources.len();
        let mut basis = vec![None; width];
        for (i, d) in ds.iter().enumerate() {
            let mut row = vec![Q::zero(); width];
            if let Some(col) = caps.iter().chain(&sources).position(|j| *j == i) {
                row[nodes + col] = -Q::one();
            } else if !d.is_ideal_short() {
                continue;
            }
            if let Some(p) = d.p {
                row[p] += Q::one();
            }
            if let Some(n) = d.n {
                row[n] -= Q::one();
            }
            insert(&mut basis, row);
        }
        let terms = |indices: &[usize], coeffs: &[Q]| -> Vec<_> {
            indices
                .iter()
                .zip(coeffs)
                .filter(|(_, v)| !v.is_zero())
                .map(|(&i, v)| (i, v.to_f64().unwrap()))
                .collect()
        };
        let mut result = Self::default();
        for (k, &i) in caps.iter().enumerate() {
            if let Some(row) = &basis[nodes + k] {
                result.rows.push(Constraint {
                    pivot: i,
                    caps: terms(&caps, &row[nodes..]),
                    sources: terms(&sources, &row[nodes + caps.len()..]),
                });
            } else {
                let mut column = vec![(i, 1.)];
                for (p, &pivot) in caps.iter().enumerate() {
                    if let Some(row) = &basis[nodes + p]
                        && !row[nodes + k].is_zero()
                    {
                        column.push((pivot, -row[nodes + k].to_f64().unwrap()));
                    }
                }
                if column.len() > 1 {
                    result.independent.push((i, column));
                }
            }
        }
        result
    }

    pub fn contains(&self, i: usize) -> bool {
        self.rows
            .iter()
            .any(|r| r.caps.iter().any(|&(j, _)| i == j))
    }
    pub fn fixes_storage(&self, ds: &[Device]) -> bool {
        !self.rows.is_empty()
            && self.rows.len() == ds.iter().filter(|d| d.storage().is_some()).count()
    }
    pub fn rank(&self) -> usize {
        self.rows.len()
    }

    /// Coordinates determined by ideal voltage rows alone. Leave coupled
    /// or independent charge histories to the ordinary storage solve.
    pub fn source_locked_coordinates(
        &self,
        source: impl Fn(usize) -> Option<Q>,
    ) -> Option<Vec<(usize, Q)>> {
        self.rows
            .iter()
            .filter_map(|row| {
                let &[(i, coefficient)] = row.caps.as_slice() else {
                    return None;
                };
                Some(
                    row.sources
                        .iter()
                        .map(|&(j, gain)| Some(Q::raw(gain) * source(j)?))
                        .sum::<Option<Q>>()
                        .map(|value| (i, -value / Q::raw(coefficient))),
                )
            })
            .collect()
    }

    pub fn conflict(
        &self,
        ds: &[Device],
        time: f64,
        origin: Option<&super::commutation::Root>,
    ) -> Option<Vec<usize>> {
        self.rows
            .iter()
            .find(|row| {
                let storage: Q = row
                    .caps
                    .iter()
                    .map(|&(i, c)| {
                        let v = origin
                            .and_then(|r| r.storage(&ds[i]))
                            .unwrap_or_else(|| Q::raw(ds[i].storage().unwrap().state));
                        Q::raw(c) * v
                    })
                    .sum();
                let sources: Q = row
                    .sources
                    .iter()
                    .map(|&(i, c)| {
                        let v = origin
                            .and_then(|r| r.source(&ds[i]))
                            .map(|(s, _)| s)
                            .unwrap_or_else(|| {
                                Q::raw(ds[i].ideal_voltage(Sample::step(time, time)).unwrap())
                            });
                        Q::raw(c) * v
                    })
                    .sum();
                !(storage + sources).is_zero()
            })
            .map(|r| r.caps.iter().chain(&r.sources).map(|&(i, _)| i).collect())
    }

    pub fn driven(&self, ds: &[Device]) -> bool {
        self.rows.iter().any(|r| {
            r.sources
                .iter()
                .any(|&(i, _)| matches!(ds[i].kind, Kind::Sine(a,f) if a!=0. && f!=0.))
        })
    }

    /// The DC mode's differentiated KVL has zero source derivative.
    /// Keep both the recorded charge and its prior derivative on that mode.
    pub(super) fn keeps_dc_history(
        &self,
        ds: &[Device],
        time: f64,
        origin: Option<&super::commutation::Root>,
    ) -> bool {
        self.conflict(ds, time, origin).is_none()
            && self.rows.iter().all(|row| {
                row.caps
                    .iter()
                    .map(|&(i, c)| Some(Q::raw(c) * Q::from_float(ds[i].storage()?.slope?)?))
                    .sum::<Option<Q>>()
                    .is_some_and(|sum| sum.is_zero())
            })
    }

    // In the union of possible rectifier labels, a redundant ideal-source
    // row may eliminate a sine coordinate from the reduced basis. Inspect
    // edge blocks to include it if any voltage loop can bind it to charge.
    pub fn sine_loop(ds: &[Device], n: usize) -> bool {
        let ground = ds.iter().filter_map(|d| d.branch).min().unwrap_or(n);
        let at = Sample::step(0., 0.);
        let ports: Vec<_> = ds
            .iter()
            .filter(|d| d.ideal_voltage(at).is_some() || super::switch_sign(d).is_some())
            .collect();
        super::right_limit::cycle_groups(
            ground + 1,
            ports
                .iter()
                .map(|d| (d.p.unwrap_or(ground), d.n.unwrap_or(ground))),
        )
        .iter()
        .any(|group| {
            group
                .iter()
                .any(|&i| matches!(ports[i].kind,Kind::Sine(a,f) if a!=0. && f!=0.))
                && group.iter().any(|&i| ports[i].held_voltage(at).is_some())
        })
    }

    // Rows may carry a positive RHS (binary64 and its enclosure) or a
    // homogeneous negative RHS (exact elimination). Independent rows keep
    // that convention. Only the differentiated source needs an explicit sign.
    pub fn apply<S: Scalar>(
        &self,
        ds: &[Device],
        matrix: &mut [Vec<S>],
        derivative: impl Fn(usize) -> S,
        rhs_sign: f64,
    ) {
        if self.rows.is_empty() {
            return;
        }
        let width = matrix[0].len();
        for (free, terms) in &self.independent {
            let mut row = vec![S::raw(0.); width];
            for &(i, v) in terms {
                // Normalize the charge equation to volts at the free port.
                let c = S::raw(v) * capacitance_ratio::<S>(ds, i, *free);
                for (out, x) in row.iter_mut().zip(&matrix[ds[i].branch()]) {
                    *out = out.clone() + c.clone() * x.clone();
                }
            }
            matrix[ds[*free].branch()] = row;
        }
        for r in &self.rows {
            let row = &mut matrix[ds[r.pivot].branch()];
            row.fill(S::raw(0.));
            for &(i, v) in &r.caps {
                // The differentiated KVL row has units of amperes.
                row[ds[i].branch()] = S::raw(v) * capacitance_ratio::<S>(ds, r.pivot, i);
            }
        }
        self.forcing(ds, matrix, derivative, rhs_sign);
    }

    pub fn forcing<S: Scalar>(
        &self,
        ds: &[Device],
        matrix: &mut [Vec<S>],
        derivative: impl Fn(usize) -> S,
        rhs_sign: f64,
    ) {
        let n = matrix.len();
        for r in &self.rows {
            matrix[ds[r.pivot].branch()][n] = r.sources.iter().fold(S::raw(0.), |sum, &(i, v)| {
                sum + S::raw(-rhs_sign * v)
                    * S::raw(ds[r.pivot].storage().unwrap().scale)
                    * derivative(i)
            });
        }
    }
}

fn capacitance_ratio<S: Scalar>(ds: &[Device], a: usize, b: usize) -> S {
    let a = ds[a].storage().unwrap().scale;
    let b = ds[b].storage().unwrap().scale;
    if a == b {
        S::raw(1.)
    } else {
        S::raw(a) / S::raw(b)
    }
}

pub(super) fn derivative<S: Scalar>(d: &Device, time: f64) -> S {
    match d.kind {
        Kind::Sine(a, f) => {
            S::raw(std::f64::consts::TAU * f) * S::raw(a * (std::f64::consts::TAU * time * f).cos())
        }
        _ => S::raw(0.),
    }
}

pub(super) fn exact(
    ds: &[Device],
    rows: &mut [Vec<Q>],
    sample: Sample,
    root: Option<&super::commutation::Root>,
) {
    if active(ds, sample) {
        Reduction::build(ds, rows.len()).apply(
            ds,
            rows,
            |i| {
                if let Kind::Sine(_, f) = ds[i].kind
                    && let Some((_, quadrature)) =
                        root.and_then(|e| e.advanced_source(&ds[i], sample.h))
                {
                    Q::raw(std::f64::consts::TAU * f) * quadrature
                } else {
                    derivative(&ds[i], sample.time)
                }
            },
            -1.,
        );
    }
}
