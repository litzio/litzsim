//! A single instantaneous mode certified on an entire DC event hull.
use super::*;
use crate::solver::constitutive::Scalar;
use crate::solver::right_limit::{
    rectifier_margin, reduce,
    series::{self, Form, HomogeneousPoint},
};
use crate::solver::{
    commutation::Root,
    cutsets::bounds::BoundedFactors,
    reflected_coordinates::{Coordinates, enclosure},
    transformer,
};
use num_bigint::BigInt;
use num_integer::Integer;

#[derive(Default)]
pub(super) struct Cache(BTreeMap<Vec<u64>, Option<Plan>>);

struct Plan {
    original: Vec<Row>,
    projected: series::ProjectedPlan,
    history: Vec<Form>,
    history_scale: BigInt,
    margins: Vec<Form>,
    outputs: Vec<Form>,
}

impl Cache {
    pub(super) fn certify(
        &mut self,
        ds: &[Device],
        n: usize,
        sample: Sample,
        root: &Root,
        controls: &[HomogeneousPoint],
    ) -> Option<Solution> {
        if n > 64 || ds.iter().any(|d| matches!(d.kind, Kind::Sine(..))) {
            return None;
        }
        let nodes = ds.iter().filter_map(|d| d.branch).min()?;
        if !crate::solver::rectifiers::groups(ds).is_empty() {
            return None;
        }
        let key = mode_key(ds);
        if self.0.len() >= 24 && !self.0.contains_key(&key) {
            self.0.clear();
        }
        let plan = self
            .0
            .entry(key)
            .or_insert_with(|| build(ds, n, nodes, sample, root))
            .as_ref()?;
        let initial: Row = std::iter::once(Q::one())
            .chain(ds.iter().filter_map(|d| root.storage(d)))
            .collect();
        let candidates: Vec<_> = ds.iter().filter(|d| switch_sign(d).is_some()).collect();
        let representative = plan.projected.evaluate(&initial)?;
        let orders = candidates
            .iter()
            .map(|d| {
                representative
                    .iter()
                    .take(initial.len())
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
        if audit::ExactRows::new(&plan.original, &initial, n)
            .uncertified_row(&values)
            .is_some()
        {
            return None;
        }
        for point in controls {
            let mut input = point.coordinates.clone();
            input.push(point.weight.clone());
            let state: Vec<_> = plan
                .history
                .iter()
                .map(|f| f.scaled_numerator(&plan.history_scale, &input))
                .collect();
            let weight = &point.weight * &plan.history_scale;
            let mut vertex = plan.projected.vertex(&state, &weight)?;
            for (form, &reference) in plan.outputs.iter().zip(values.iter().chain(&slopes)) {
                let value = vertex.round(form)?;
                if (value - reference).abs()
                    > 128. * f64::EPSILON * value.abs().max(reference.abs()).max(1.)
                {
                    return None;
                }
            }
            // Lower orders are exact equalities at every vertex. The first
            // decisive order uses a strict outward lower bound. These linear
            // tests prove the same statements for every convex combination.
            for order in 0..=orders.iter().copied().max().unwrap_or(0) {
                for (form, &decisive) in plan.margins.iter().zip(&orders) {
                    if (order < decisive && !vertex.is_zero(form))
                        || (order == decisive && vertex.round(form)?.next_down() <= 0.)
                    {
                        return None;
                    }
                }
                if orders.iter().any(|&k| k > order) {
                    vertex.advance();
                }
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

fn build(ds: &[Device], n: usize, nodes: usize, sample: Sample, root: &Root) -> Option<Plan> {
    if !transformer::pure_gauge(ds, nodes) {
        return None;
    }
    let model = Dynamics::at(ds, n, sample, Some(root));
    let mut original = vec![zero(n + model.initial.len()); n];
    assemble_exact(&mut original, ds, sample, Some(&model));
    let roots = transformer::gauge_components(ds, nodes);
    if ds.iter().any(|d| {
        switch_sign(d).is_some()
            && !d.conducting
            && roots[d.p.unwrap_or(nodes)] != roots[d.n.unwrap_or(nodes)]
    }) {
        return None;
    }
    let coordinates = Coordinates::build(ds, n);
    let projection = coordinates.projection(ds, &original, sample)?;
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
    let projected = series::ProjectedPlan::build(&original, outputs, &model.derivative)?;
    let rows = projected.outputs();
    let width = rows.first()?.len();
    let form = |f: &dyn Fn(&Row) -> Q| {
        Form::new(
            &(0..width)
                .map(|j| {
                    let column = rows.iter().map(|r| r[j].clone()).collect();
                    f(&column)
                })
                .collect(),
        )
    };
    let mut unit = zero(n + 1);
    unit[n] = Q::one();
    let mut history = vec![Form::new(&unit)];
    let mut output_forms: Vec<_> = rows.iter().map(Form::new).collect();
    for (d, s) in ds.iter().filter_map(|d| d.storage().map(|s| (d, s))) {
        let mut row = zero(n + 1);
        match s.variable {
            Variable::Current => row[d.branch()] = Q::one(),
            Variable::Voltage => {
                if let Some(p) = d.p {
                    row[p] += Q::one();
                }
                if let Some(n) = d.n {
                    row[n] -= Q::one();
                }
                row[d.branch()] -= Q::raw(d.series_resistance);
            }
        }
        history.push(Form::new(&row));
        output_forms.push(form(&|row| slope(d, s, row)));
    }
    if history.len() != model.initial.len() {
        return None;
    }
    let history_scale = history
        .iter()
        .fold(BigInt::one(), |d, f| d.lcm(f.denominator()));
    let margins = ds
        .iter()
        .filter(|d| switch_sign(d).is_some())
        .map(|d| form(&|row| rectifier_margin(d, row)))
        .collect();
    Some(Plan {
        original,
        projected,
        history,
        history_scale,
        margins,
        outputs: output_forms,
    })
}

fn slope(d: &Device, s: crate::solver::constitutive::Storage, y: &Row) -> Q {
    let nodes = |j: Node| j.map_or_else(Q::zero, |j| y[j].clone());
    let conjugate = match s.variable {
        Variable::Current => nodes(d.p) - nodes(d.n),
        Variable::Voltage => y[d.branch()].clone(),
    };
    conjugate / Q::raw(s.scale)
}

fn round_outputs(ds: &[Device], y: &Row) -> Option<(Vec<f64>, Vec<f64>)> {
    let round = |v: &Q| v.to_f64().filter(|v| v.is_finite());
    let values = y.iter().map(round).collect::<Option<Vec<_>>>()?;
    let slopes = ds
        .iter()
        .filter_map(|d| d.storage().map(|s| (d, s)))
        .map(|(d, s)| round(&slope(d, s, y)))
        .collect::<Option<Vec<_>>>()?;
    Some((values, slopes))
}
