//! KCL constraints on the oriented winding currents for one accepted topology.
pub(super) mod bounds;
use super::right_limit::{Row, insert};
use super::{Device, Error, Kind, Sample, Variable, component_root};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::sync::Arc;

pub(super) fn winding(d: &Device<'_>) -> bool {
    d.storage().is_some_and(|s| s.variable == Variable::Current)
}

#[derive(Clone)]
pub(super) struct Cuts {
    pub columns: Vec<usize>,
    pub rows: Vec<Option<Row>>,
    ports: Vec<(usize, usize)>,
}

impl Cuts {
    pub fn build(devices: &[Device<'_>], size: usize) -> Self {
        let mut islands: Vec<_> = (0..=size).collect();
        let mut columns = Vec::new();
        let mut transformers = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            if winding(d) {
                columns.push(i);
            } else if let Some(port) = d.transformer() {
                transformers.push((d, port));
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
        let offset = transformers.len();
        let width = offset + columns.len();
        for (j, (d, (p2, n2, ratio))) in transformers.into_iter().enumerate() {
            for (node, coefficient) in [(d.p, 1.0), (d.n, -1.0), (p2, -ratio), (n2, ratio)] {
                let root = component_root(&mut islands, node.unwrap_or(size));
                boundaries
                    .entry(root)
                    .or_insert_with(|| vec![Q::zero(); width])[j] += exact(coefficient);
            }
        }
        for (j, &i) in columns.iter().enumerate() {
            let d = &devices[i];
            let p = component_root(&mut islands, d.p.unwrap_or(size));
            let n = component_root(&mut islands, d.n.unwrap_or(size));
            if p != n {
                boundaries
                    .entry(p)
                    .or_insert_with(|| vec![Q::zero(); width])[offset + j] = Q::one();
                boundaries
                    .entry(n)
                    .or_insert_with(|| vec![Q::zero(); width])[offset + j] = -Q::one();
            }
        }
        let mut rows = vec![None; width];
        for row in boundaries.into_values() {
            insert(&mut rows, row);
        }
        let rows = rows
            .into_iter()
            .skip(offset)
            .map(|row| row.map(|r| r.into_iter().skip(offset).collect()))
            .collect();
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
    if ds.iter().filter(|d| winding(d)).nth(1).is_none() && !super::has_transformer(ds) {
        return false;
    }
    Cuts::build(ds, size).coupled()
}

pub(super) fn initialize(ds: &mut [Device], size: usize) -> Result<(), Error> {
    let mut available = ds.to_vec();
    for d in &mut available {
        if super::switch_sign(d).is_some() {
            d.conducting = true;
        }
    }
    let cuts = Cuts::build(&available, size);
    let input: Row = cuts
        .columns
        .iter()
        .map(|&i| exact(ds[i].storage().unwrap().state))
        .collect();
    if cuts
        .rows
        .iter()
        .flatten()
        .all(|r| super::right_limit::dot(r, &input).is_zero())
    {
        return Ok(());
    }
    // Keep earlier external winding currents independent first. Try another
    // coordinate choice when the reconstructed display value would change.
    fn restore(input: &Row, basis: Vec<Option<Row>>, j: usize) -> Option<Row> {
        if j == input.len() {
            let result: Row = basis
                .iter()
                .take(input.len())
                .map(|r| r.as_ref().map(|r| -&r[input.len()]))
                .collect::<Option<_>>()?;
            return result
                .iter()
                .zip(input)
                .all(|(a, b)| a.to_f64() == b.to_f64())
                .then_some(result);
        }
        let mut anchored = basis.clone();
        let mut row = vec![Q::zero(); input.len() + 1];
        row[j] = Q::one();
        row[input.len()] = -&input[j];
        if insert(&mut anchored, row).is_some_and(|pivot| pivot < input.len())
            && let Some(values) = restore(input, anchored, j + 1)
        {
            return Some(values);
        }
        restore(input, basis, j + 1)
    }
    let mut basis = cuts.rows.clone();
    basis.push(None);
    for r in basis.iter_mut().flatten() {
        r.push(Q::zero());
    }
    let Some(values) = restore(&input, basis, 0) else {
        return Err(super::transformer_error(
            ds,
            0.0,
            "Incompatible held inductor currents in reflected cutset",
        ));
    };
    for (&i, current) in cuts.columns.iter().zip(values) {
        ds[i].winding_history = Some(Arc::new(History {
            current,
            slope: None,
        }));
    }
    Ok(())
}

impl Cuts {
    fn coupled(&self) -> bool {
        self.rows
            .iter()
            .flatten()
            .any(|r| r.iter().filter(|c| !c.is_zero()).nth(1).is_some())
            || self.ports.iter().enumerate().any(|(j, &port)| {
                self.ports[..j]
                    .iter()
                    .any(|&other| parallel(port, other).is_some())
            })
    }
}

impl Cuts {
    // Keep both the cut equalities and circulating flux differences. The right
    // sides come from the certified interval (including its history). A newly
    // formed cut can have a nonzero discrete left derivative.
    pub(super) fn coordinate_constraints(&self, ds: &[Device], mut visit: impl FnMut(Row)) {
        let n = self.columns.len();
        for row in self.rows.iter().flatten() {
            visit(row.clone());
        }
        for (j, &i) in self.columns.iter().enumerate() {
            let d = &ds[i];
            for (k, &other) in self.columns[..j].iter().enumerate() {
                let b = &ds[other];
                if let Some(sign) = parallel(self.ports[j], self.ports[k]) {
                    let mut row = vec![Q::zero(); n];
                    row[j] = exact(d.storage().unwrap().scale);
                    row[k] = -exact(sign as f64 * b.storage().unwrap().scale);
                    visit(row);
                    break;
                }
            }
        }
    }

    pub(super) fn coordinates(&self, ds: &[Device], values: Row) -> Result<Row, Error> {
        let n = values.len();
        let mut basis = vec![None; n + 1];
        self.coordinate_constraints(ds, |mut row| {
            let value = super::right_limit::dot(&row, &values);
            row.push(-value);
            insert(&mut basis, row);
        });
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
    Coordinates {
        states: Vec<(usize, History)>,
        retain_history: bool,
    },
}

/// Each port contributes its oriented total current to B. Free totals come
/// from the bounded solve; dependent totals are determined by the cut rows.
/// Within a port, equal flux increments preserve every circulating flux.
pub(super) fn recover(ds: &[Device], x: &[bounds::Bound]) -> Option<Endpoint> {
    if super::has_transformer(ds) {
        return None;
    }
    use super::constitutive::Scalar;
    use super::right_limit::dot;
    let cuts = Cuts::build(ds, x.len());
    let mut ports: Vec<Vec<(usize, i32)>> = Vec::new();
    for (j, &port) in cuts.ports.iter().enumerate() {
        if let Some((group, sign)) = ports.iter_mut().find_map(|g| {
            let direction = parallel(port, cuts.ports[g[0].0])?;
            Some((g, direction))
        }) {
            group.push((j, sign));
        } else {
            ports.push(vec![(j, 1)]);
        }
    }
    let mut basis = vec![None; ports.len()];
    for row in cuts.rows.iter().flatten() {
        insert(
            &mut basis,
            ports.iter().map(|g| row[g[0].0].clone()).collect(),
        );
    }
    let mut history = Vec::new();
    for slope in [false, true] {
        let mut old = Vec::new();
        let mut solved = Vec::new();
        for &i in &cuts.columns {
            let d = &ds[i];
            let s = d.storage()?;
            if slope && s.slope.is_none() {
                break;
            }
            let prior = d.winding_history.as_deref();
            let value = if slope {
                prior
                    .and_then(|h| h.slope.as_ref())
                    .cloned()
                    .unwrap_or_else(|| exact(s.slope.unwrap()))
            } else {
                prior.map_or_else(|| exact(s.state), |h| h.current.clone())
            };
            old.push(value);
            solved.push(if slope {
                bounds::Bound::voltage(d, x) / bounds::Bound::raw(s.scale)
            } else {
                x[d.branch()]
            });
        }
        if old.is_empty() {
            break;
        }
        // A newly formed cut may only hold on the right of a restart.
        if cuts.rows.iter().flatten().any(|r| !dot(r, &old).is_zero()) {
            return None;
        }
        let mut totals = vec![Q::zero(); ports.len()];
        for (k, group) in ports.iter().enumerate() {
            if basis[k].is_none() {
                let total = group
                    .iter()
                    .fold(bounds::Bound::raw(0.), |sum, &(j, sign)| {
                        sum + if sign > 0 { solved[j] } else { -solved[j] }
                    });
                if !super::within_relative_tie(total.hi - total.lo, total.value.abs()) {
                    return None;
                }
                totals[k] = Q::from_float(total.value)?;
            }
        }
        for (k, row) in basis.iter().enumerate() {
            if let Some(r) = row {
                totals[k] = -dot(r, &totals);
            }
        }
        for (k, (group, total)) in ports.iter().zip(totals).enumerate() {
            // Slopes share the instantaneous voltage, hence their flux
            // differences are zero regardless of the preceding topology.
            let old_total: Q = if slope {
                Q::zero()
            } else {
                group
                    .iter()
                    .map(|&(j, s)| if s > 0 { old[j].clone() } else { -&old[j] })
                    .sum()
            };
            let gains: Row = group
                .iter()
                .map(|&(j, _)| exact(ds[cuts.columns[j]].storage().unwrap().scale).recip())
                .collect();
            if slope {
                // The previous trapezoidal half-step also contributes flux.
                let flux0 = &old[group[0].0] / &gains[0];
                if group.iter().zip(&gains).skip(1).any(|(&(j, sign), gain)| {
                    old[j] != (if sign > 0 { flux0.clone() } else { -&flux0 }) * gain
                }) {
                    return None;
                }
            }
            let flux = (total - old_total) / gains.iter().sum::<Q>();
            for (&(j, sign), gain) in group.iter().zip(gains) {
                let delta = gain * &flux;
                let mut value = if sign > 0 { delta } else { -delta };
                if !slope {
                    value += &old[j];
                }
                let v = display(&value).ok()?;
                let b = solved[j];
                if v < b.lo.next_down()
                    || v > b.hi.next_up()
                    || (value.is_zero()
                        && !(b.lo == 0. && b.hi == 0.)
                        && !basis[k]
                            .as_ref()
                            .is_some_and(|r| r.iter().filter(|c| !c.is_zero()).count() == 1))
                    || (!value.is_zero()
                        && (b.lo <= 0. && b.hi >= 0.
                            || !super::within_relative_tie(b.hi - b.lo, v.abs())))
                {
                    return None;
                }
                if slope {
                    let (_, h): &mut (usize, History) =
                        history.iter_mut().find(|(i, _)| *i == cuts.columns[j])?;
                    h.slope = Some(value);
                } else {
                    history.push((
                        cuts.columns[j],
                        History {
                            current: value,
                            slope: None,
                        },
                    ));
                }
            }
        }
    }
    Some(Endpoint::Coordinates {
        states: history,
        retain_history: cuts.coupled(),
    })
}

pub(super) fn accept(ds: &mut [Device], rhs: &mut [f64], endpoint: Endpoint) -> Result<(), Error> {
    if let Endpoint::Coordinates {
        states,
        retain_history,
    } = endpoint
    {
        for (i, state) in states {
            rhs[ds[i].branch()] = display(&state.current)?;
            ds[i].winding_history = retain_history.then(|| Arc::new(state));
        }
        return Ok(());
    }
    let cuts = Cuts::build(ds, rhs.len());
    let x = match &endpoint {
        Endpoint::Discrete(x) | Endpoint::Event(x) => x,
        Endpoint::Coordinates { .. } => unreachable!(),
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
        Endpoint::Coordinates { .. } => unreachable!(),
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
        for &branch in self.branches(ds, rhs.len()) {
            if rhs[branch] != 0. {
                rhs[branch] = 0.;
            }
        }
    }

    pub(super) fn branches(&mut self, ds: &[Device], size: usize) -> &[usize] {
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
            let cuts = Cuts::build(ds, size);
            for (j, row) in cuts.rows.iter().enumerate() {
                if row
                    .as_ref()
                    .is_some_and(|r| r.iter().filter(|v| !v.is_zero()).count() == 1)
                {
                    self.branches.push(ds[cuts.columns[j]].branch());
                }
            }
        }
        &self.branches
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
    if cuts.columns.len() < 2 && !super::has_transformer(ds) {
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
        if super::has_transformer(ds) {
            return Some(super::transformer_error(
                ds,
                time,
                "Incompatible held inductor currents in reflected cutset",
            ));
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
