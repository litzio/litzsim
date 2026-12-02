//! KCL constraints on the oriented winding currents for one accepted topology.
use super::right_limit::{Row, insert};
use super::{Device, Error, Kind, Sample, Variable, component_root};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::sync::Arc;

pub(super) fn winding(d: &Device<'_>) -> bool {
    d.storage().is_some_and(|s| s.variable == Variable::Current)
}

pub(super) struct Cuts {
    pub columns: Vec<usize>,
    pub rows: Vec<Option<Row>>,
    ports: Vec<(usize, usize)>,
}

impl Cuts {
    pub fn build(devices: &[Device<'_>], size: usize) -> Self {
        let mut islands: Vec<_> = (0..=size).collect();
        let mut columns = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            if winding(d) {
                columns.push(i);
            } else if !d.is_open_switch()
                && !matches!(
                    d.kind,
                    Kind::Voltmeter
                        | Kind::Resistance {
                            ohms: f64::INFINITY,
                            ..
                        }
                )
            {
                let p = component_root(&mut islands, d.p.unwrap_or(size));
                let n = component_root(&mut islands, d.n.unwrap_or(size));
                islands[p] = n;
            }
        }
        let mut boundaries = std::collections::BTreeMap::new();
        for (j, &i) in columns.iter().enumerate() {
            let d = &devices[i];
            let p = component_root(&mut islands, d.p.unwrap_or(size));
            let n = component_root(&mut islands, d.n.unwrap_or(size));
            if p != n {
                boundaries
                    .entry(p)
                    .or_insert_with(|| vec![Q::zero(); columns.len()])[j] = Q::one();
                boundaries
                    .entry(n)
                    .or_insert_with(|| vec![Q::zero(); columns.len()])[j] = -Q::one();
            }
        }
        let mut rows = vec![None; columns.len()];
        for row in boundaries.into_values() {
            insert(&mut rows, row);
        }
        // Ideal ammeters preserve voltage across an instrumented winding.
        // Do not contract the resistive and source return paths used for KCL.
        let mut wires: Vec<_> = (0..=size).collect();
        for d in devices.iter().filter(|d| matches!(d.kind, Kind::Ammeter)) {
            let p = component_root(&mut wires, d.p.unwrap_or(size));
            let n = component_root(&mut wires, d.n.unwrap_or(size));
            wires[p] = n;
        }
        let ports = columns
            .iter()
            .map(|&i| {
                (
                    component_root(&mut wires, devices[i].p.unwrap_or(size)),
                    component_root(&mut wires, devices[i].n.unwrap_or(size)),
                )
            })
            .collect();
        Self {
            columns,
            rows,
            ports,
        }
    }

    pub fn adds_constraint(&self, mut previous: Self) -> bool {
        self.rows
            .iter()
            .flatten()
            .any(|r| insert(&mut previous.rows, r.clone()).is_some())
    }
}

fn exact(x: f64) -> Q {
    Q::from_float(x).expect("finite input")
}
fn display(x: &Q) -> Result<f64, Error> {
    x.to_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| Error::new("insufficientPrecision", "Non-finite winding history"))
}

#[derive(Clone)]
pub(super) struct History {
    pub current: Q,
    pub slope: Option<Q>,
}

impl History {
    pub fn rhs(&self, d: &Device, step: Sample, current: &Q) -> Q {
        let l = exact(d.storage().unwrap().scale);
        let h = exact(step.h);
        if let Some(f) = &self.slope {
            -exact(2.) * &l / h * current - l * f
        } else {
            -l / h * current
        }
    }
}

fn parallel(a: (usize, usize), b: (usize, usize)) -> Option<i32> {
    if a == b {
        Some(1)
    } else if a == (b.1, b.0) {
        Some(-1)
    } else {
        None
    }
}

pub(super) fn requires_coordinates(ds: &[Device], size: usize) -> bool {
    if ds.iter().any(|d| d.winding_history.is_some()) {
        return true;
    }
    if ds.iter().filter(|d| winding(d)).nth(1).is_none() {
        return false;
    }
    let cuts = Cuts::build(ds, size);
    cuts.rows
        .iter()
        .flatten()
        .any(|r| r.iter().filter(|c| !c.is_zero()).nth(1).is_some())
        || cuts.ports.iter().enumerate().any(|(j, &port)| {
            cuts.ports[..j]
                .iter()
                .any(|&other| parallel(port, other).is_some())
        })
}

impl Cuts {
    // Keep both the cut equalities and circulating flux differences. The right
    // sides come from the certified interval (including its history). A newly
    // formed cut can have a nonzero discrete left derivative.
    fn coordinates(&self, ds: &[Device], values: Row) -> Result<Row, Error> {
        let n = values.len();
        let mut basis = vec![None; n + 1];
        let mut add = |mut r: Row| {
            let value = super::right_limit::dot(&r, &values);
            r.push(-value);
            insert(&mut basis, r);
        };
        for row in self.rows.iter().flatten() {
            add(row.clone());
        }
        for (j, &i) in self.columns.iter().enumerate() {
            let d = &ds[i];
            for (k, &other) in self.columns[..j].iter().enumerate() {
                let b = &ds[other];
                if let Some(sign) = parallel(self.ports[j], self.ports[k]) {
                    let mut row = vec![Q::zero(); n];
                    row[j] = exact(d.storage().unwrap().scale);
                    row[k] = -exact(sign as f64 * b.storage().unwrap().scale);
                    add(row);
                    break;
                }
            }
        }
        let mut out = vec![Q::zero(); n];
        for j in 0..n {
            if basis[j].is_none() {
                out[j] = exact(display(&values[j])?);
            }
        }
        for (j, row) in basis[..n].iter().enumerate() {
            if let Some(row) = row {
                out[j] = -&row[n] - super::right_limit::dot(&row[..n], &out);
            }
        }
        // Rounding an independent coordinate can cancel a much smaller
        // dependent current. Retain the certified row when reconstruction
        // would change any branch sign or its correctly rounded observation.
        for (reconstructed, solved) in out.iter().zip(&values) {
            if reconstructed.signum() != solved.signum()
                || display(reconstructed)? != display(solved)?
            {
                return Ok(values);
            }
        }
        Ok(out)
    }
    pub fn slopes(&self, ds: &[Device], x: &Row) -> Result<Row, Error> {
        let at = |node: super::Node| node.map_or_else(Q::zero, |i| x[i].clone());
        self.coordinates(
            ds,
            self.columns
                .iter()
                .map(|&i| {
                    let d = &ds[i];
                    (at(d.p) - at(d.n)) / exact(d.storage().unwrap().scale)
                })
                .collect(),
        )
    }
}

pub(super) enum Endpoint {
    Discrete(Row),
    Event(Row),
}

pub(super) fn accept(ds: &mut [Device], rhs: &mut [f64], endpoint: Endpoint) -> Result<(), Error> {
    let cuts = Cuts::build(ds, rhs.len());
    let x = match &endpoint {
        Endpoint::Discrete(x) | Endpoint::Event(x) => x,
    };
    let currents = cuts
        .columns
        .iter()
        .map(|&i| x[ds[i].branch()].clone())
        .collect();
    // The event equality can impose an additional cut that does not yet
    // belong to the arrival mode. Preserve its certified representative
    // through the zero-width handoff and the first positive remainder.
    let currents = match endpoint {
        Endpoint::Event(_) => currents,
        Endpoint::Discrete(_) => cuts.coordinates(ds, currents)?,
    };
    let slopes = if cuts
        .columns
        .iter()
        .any(|&i| ds[i].storage().unwrap().slope.is_some())
    {
        Some(cuts.slopes(ds, x)?)
    } else {
        None
    };
    for (j, (&i, current)) in cuts.columns.iter().zip(currents).enumerate() {
        rhs[ds[i].branch()] = display(&current)?;
        ds[i].winding_history = Some(Arc::new(History {
            current,
            slope: slopes.as_ref().map(|v| v[j].clone()),
        }));
    }
    Ok(())
}

pub(super) fn restart(ds: &mut [Device], slopes: &Row) {
    let mut values = slopes.iter();
    for d in ds.iter_mut().filter(|d| winding(d)) {
        let Some(slope) = values.next() else {
            break;
        };
        let current = d
            .winding_history
            .as_ref()
            .map_or_else(|| exact(d.storage().unwrap().state), |h| h.current.clone());
        d.winding_history = Some(Arc::new(History {
            current,
            slope: Some(slope.clone()),
        }));
    }
}

#[derive(Default)]
pub(super) struct SingletonCuts {
    paths: Vec<bool>,
    branches: Vec<usize>,
}

impl SingletonCuts {
    pub fn settle(&mut self, ds: &[Device], rhs: &mut [f64]) {
        if !ds.iter().any(|d| winding(d) && rhs[d.branch()] != 0.) {
            return;
        }
        let carries = |d: &Device| {
            !d.is_open_switch()
                && !matches!(
                    d.kind,
                    Kind::Resistance {
                        ohms: f64::INFINITY,
                        ..
                    } | Kind::Voltmeter
                )
        };
        if self.paths.len() != ds.len() || !self.paths.iter().copied().eq(ds.iter().map(carries)) {
            self.paths.clear();
            self.paths.extend(ds.iter().map(carries));
            self.branches.clear();
            let cuts = Cuts::build(ds, rhs.len());
            for (j, row) in cuts.rows.iter().enumerate() {
                if row
                    .as_ref()
                    .is_some_and(|r| r.iter().filter(|v| !v.is_zero()).count() == 1)
                {
                    self.branches.push(ds[cuts.columns[j]].branch());
                }
            }
        }
        for &branch in &self.branches {
            if rhs[branch] != 0. {
                rhs[branch] = 0.;
            }
        }
    }
}

// Even making every rectifying path available cannot repair a nonzero
// boundary sum here. A command-only switch retains its requested state.
pub(super) fn incompatible_currents(
    ds: &[Device],
    size: usize,
    time: f64,
    event: Option<&super::commutation::Root>,
) -> Option<Error> {
    let mut available = ds.to_vec();
    for d in &mut available {
        if super::switch_sign(d).is_some() {
            d.conducting = true;
        }
    }
    let cuts = Cuts::build(&available, size);
    if cuts.columns.len() < 2 {
        return None;
    }
    let currents: Row = cuts
        .columns
        .iter()
        .map(|&i| {
            if let Some(current) = event.and_then(|root| root.storage(&ds[i])) {
                return current;
            }
            ds[i].winding_history.as_ref().map_or_else(
                || exact(ds[i].storage().unwrap().state),
                |h| h.current.clone(),
            )
        })
        .collect();
    for row in cuts.rows.iter().flatten() {
        let sum = super::right_limit::dot(row, &currents);
        if sum.is_zero() {
            continue;
        }
        let ids: Vec<_> = row
            .iter()
            .zip(&cuts.columns)
            .filter(|(c, _)| !c.is_zero())
            .map(|(_, &i)| ds[i].id)
            .collect();
        let mut e = Error::new(
            "singularCircuit",
            format!(
                "Incompatible held inductor currents at {time} s: {} (oriented cut current {sum} A)",
                ids.join(", ")
            ),
        );
        e.target_id = Some(ids[0].to_owned());
        return Some(e);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::{Record, Storage};
    #[test]
    fn three_branch_sum_survives_exact_history_assembly() {
        let mut ds = Vec::new();
        for (j, id) in ["A", "B", "C"].into_iter().enumerate() {
            let d = Device {
                id,
                p: Some(0),
                n: Some(j + 1),
                branch: Some(j + 4),
                record: Record::default(),
                series_resistance: 0.,
                driven: false,
                conducting: false,
                winding_history: None,
                kind: Kind::Storage(Storage {
                    variable: Variable::Current,
                    state: 0.,
                    slope: Some(0.),
                    scale: 1.,
                }),
            };
            ds.push(d.clone());
            ds.push(Device {
                p: d.n,
                n: None,
                branch: None,
                kind: Kind::Resistance {
                    ohms: 1.,
                    input: None,
                },
                ..d
            });
        }
        let one = Q::one();
        let free = [&one / exact(3.), &one / exact(10.)];
        let values = [-&free[0] - &free[1], free[0].clone(), free[1].clone()];
        assert!(
            !values
                .iter()
                .map(|x| exact(display(x).unwrap()))
                .sum::<Q>()
                .is_zero()
        );
        let mut x = vec![Q::zero(); 7];
        for (j, v) in values.into_iter().enumerate() {
            x[j + 4] = v.clone();
            x[j + 1] = -v;
        }
        accept(&mut ds, &mut [0.; 7], Endpoint::Discrete(x)).unwrap();
        let model = super::super::constitutive::Dynamics::at(&ds, 7, Sample::step(1., 1.), None);
        assert!(model.initial[1..].iter().cloned().sum::<Q>().is_zero());
        let slopes = ds
            .iter()
            .filter_map(|d| d.winding_history.as_ref().and_then(|h| h.slope.clone()));
        assert!(slopes.sum::<Q>().is_zero());
        let mut rows = vec![vec![Q::zero(); 8]; 7];
        super::super::constitutive::assemble_exact(&mut rows, &ds, Sample::step(2., 1.), None);
        assert!(rows[4..].iter().map(|r| r[7].clone()).sum::<Q>().is_zero());
    }
}
