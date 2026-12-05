//! A single instantaneous mode certified on an entire DC event hull.
use super::*;
use crate::solver::constitutive::Scalar;
use crate::solver::right_limit::{rectifier_margin, reduce, series};
use crate::solver::{
    commutation::Root,
    cutsets::bounds::BoundedFactors,
    reflected_coordinates::{Coordinates, enclosure},
    transformer,
};

#[derive(Default)]
pub(super) struct Cache(BTreeMap<Vec<u64>, Option<series::ProjectedPlan>>);

impl Cache {
    pub(super) fn certify(
        &mut self,
        ds: &[Device],
        n: usize,
        sample: Sample,
        root: &Root,
        controls: &[Row],
    ) -> Option<Solution> {
        if n > 64 || ds.iter().any(|d| matches!(d.kind, Kind::Sine(..))) {
            return None;
        }
        let nodes = ds.iter().filter_map(|d| d.branch).min()?;
        if !crate::solver::rectifiers::groups(ds).is_empty() {
            return None;
        }
        let model = Dynamics::at(ds, n, sample, Some(root));
        let mut original = vec![zero(n + model.initial.len()); n];
        assemble_exact(&mut original, ds, sample, Some(&model));
        let key = mode_key(ds);
        if self.0.len() >= 24 && !self.0.contains_key(&key) {
            self.0.clear();
        }
        let plan = self
            .0
            .entry(key)
            .or_insert_with(|| build(ds, n, nodes, sample, &model, &original))
            .as_ref()?;
        let candidates: Vec<_> = ds.iter().filter(|d| switch_sign(d).is_some()).collect();
        let representative = plan.evaluate(&model.initial)?;
        let orders = candidates
            .iter()
            .map(|d| {
                representative
                    .iter()
                    .take(model.initial.len())
                    .map(|row| rectifier_margin(d, row))
                    .enumerate()
                    .find(|(_, m)| !m.is_zero())
                    .and_then(|(k, m)| (enclosure(&m)?.lo > 0.).then_some(k))
            })
            .collect::<Option<Vec<_>>>()?;
        // Strict complementarity to some derivative order excludes other
        // labels by passivity. The potential nullspace used to find the
        // canonical representative therefore has the same pure gauges
        // proved when the transfer was built.
        let y = representative.first()?;
        let (values, slopes) = round_outputs(ds, y)?;
        if audit::ExactRows::new(&original, &model.initial, n)
            .uncertified_row(&values)
            .is_some()
        {
            return None;
        }
        let mut vertex = root.clone();
        for left in controls {
            vertex.left.clone_from(left);
            let state = Dynamics::at(ds, n, sample, Some(&vertex)).initial;
            let series = plan.evaluate(&state)?;
            // Lower orders are exact equalities at every vertex. The first
            // decisive order uses a strict outward lower bound. These linear
            // tests prove the same statements for every convex combination.
            for (d, &k) in candidates.iter().zip(&orders) {
                for i in 0..k {
                    if series
                        .get(i)
                        .is_some_and(|y| !rectifier_margin(d, y).is_zero())
                    {
                        return None;
                    }
                }
                if enclosure(&rectifier_margin(d, series.get(k)?))?.lo <= 0. {
                    return None;
                }
            }
            let (v, s) = round_outputs(ds, series.first()?)?;
            if !v
                .iter()
                .chain(&s)
                .zip(values.iter().chain(&slopes))
                .all(|(&a, &b)| (a - b).abs() <= 128. * f64::EPSILON * a.abs().max(b.abs()).max(1.))
            {
                return None;
            }
        }
        let winding_slopes = if crate::solver::cutsets::requires_coordinates(ds, n) {
            crate::solver::cutsets::Cuts::build(ds, n)
                .slopes(ds, y)
                .ok()?
        } else {
            Vec::new()
        };
        Some(Solution {
            values,
            slopes,
            winding_slopes,
            sharing: Vec::new(),
        })
    }
}

fn build(
    ds: &[Device],
    n: usize,
    nodes: usize,
    sample: Sample,
    model: &Dynamics,
    original: &[Row],
) -> Option<series::ProjectedPlan> {
    if !transformer::pure_gauge(ds, nodes) {
        return None;
    }
    let roots = transformer::gauge_components(ds, nodes);
    if ds.iter().any(|d| {
        switch_sign(d).is_some()
            && !d.conducting
            && roots[d.p.unwrap_or(nodes)] != roots[d.n.unwrap_or(nodes)]
    }) {
        return None;
    }
    let coordinates = Coordinates::build(ds, n);
    let projection = coordinates.projection(ds, original, sample)?;
    let d = model.initial.len();
    let enclosed = projection
        .square
        .iter()
        .map(|row| row.iter().map(enclosure).collect::<Option<Vec<_>>>())
        .collect::<Option<Vec<_>>>()?;
    BoundedFactors::certified(&enclosed).ok()?;
    let system = projection
        .square
        .into_iter()
        .zip(projection.rows)
        .map(|(mut row, i)| {
            if projection.differentiated.contains(&i) {
                row.resize(n + d, Q::zero());
            } else {
                row.extend_from_slice(&original[i][n..]);
            }
            row
        })
        .collect();
    let outputs = reduce(system, n + d)
        .into_iter()
        .take(n)
        .map(|row| Some(row?[n..].iter().map(|x| -x).collect()))
        .collect::<Option<Vec<_>>>()?;
    series::ProjectedPlan::build(original, outputs, &model.derivative)
}

fn round_outputs(ds: &[Device], y: &[Q]) -> Option<(Vec<f64>, Vec<f64>)> {
    let round = |v: &Q| v.to_f64().filter(|v| v.is_finite());
    let nodes = |j: Node| j.map_or_else(Q::zero, |j| y[j].clone());
    let values = y.iter().map(round).collect::<Option<Vec<_>>>()?;
    let slopes = ds
        .iter()
        .filter_map(|d| d.storage().map(|s| (d, s)))
        .map(|(d, s)| {
            let conjugate = match s.variable {
                Variable::Current => nodes(d.p) - nodes(d.n),
                Variable::Voltage => y[d.branch()].clone(),
            };
            round(&(conjugate / Q::raw(s.scale)))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((values, slopes))
}
