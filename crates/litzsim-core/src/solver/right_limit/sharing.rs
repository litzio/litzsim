//! Exact minimum physical rectifier current on a feasible fixed-mode face.
use super::{Q, Row, dot, insert, limits, zero};
use crate::solver::{Device, rectifiers};
use num_traits::{Signed, Zero};

#[derive(Clone)]
pub(in crate::solver) struct Range {
    pub branch: usize,
    pub low: Option<Q>,
    pub high: Option<Q>,
}

impl Range {
    pub(in crate::solver) fn contains_zero(&self, sign: f64) -> bool {
        let closest = if sign > 0.0 { &self.low } else { &self.high };
        closest.as_ref().is_none_or(Zero::is_zero)
    }
}

pub(super) fn translate(series: &mut [Row], direction: &Row, amounts: Row) {
    for (x, amount) in series.iter_mut().zip(amounts) {
        if !amount.is_zero() {
            for (v, component) in x.iter_mut().zip(direction) {
                *v += component * &amount;
            }
        }
    }
}

// Change one free coordinate to the value of the requested output before
// projecting. Feasible directions can be fewer than the equality nullspace.
fn output_limits(
    series: &[Row],
    directions: &[Row],
    bounds: &[Row],
    column: usize,
) -> Option<(Option<Row>, Option<Row>)> {
    let mut form: Row = directions.iter().map(|v| v[column].clone()).collect();
    let Some(j) = form.iter().position(|v| !v.is_zero()) else {
        let value: Row = series.iter().map(|x| x[column].clone()).collect();
        return Some((Some(value.clone()), Some(value)));
    };
    let k = directions.len();
    let pivot = form[j].clone();
    form.extend(series.iter().map(|x| x[column].clone()));
    let transformed: Vec<Row> = bounds
        .iter()
        .map(|row| {
            let factor = &row[j] / &pivot;
            let mut result: Row = row
                .iter()
                .zip(&form)
                .map(|(a, b)| a - &factor * b)
                .collect();
            result[j] = factor;
            result
        })
        .collect();
    limits(&transformed, k, j).ok()
}

pub(super) fn representative(
    devices: &[Device<'_>],
    series: &[Row],
    directions: &[Row],
    bounds: &[Row],
) -> Option<(Vec<Row>, Vec<Range>)> {
    let (physical, internal) = rectifiers::current_columns(devices, series[0].len());
    let mut ranges = Vec::new();
    for (column, (&physical, &internal)) in physical.iter().zip(&internal).enumerate() {
        if !directions.iter().any(|v| !v[column].is_zero()) {
            continue;
        }
        let (low, high) = output_limits(series, directions, bounds, column)?;
        if low == high && low.is_some() {
            continue;
        }
        if !internal {
            return None;
        }
        if physical {
            ranges.push(Range {
                branch: column,
                low: low.map(|r| r[0].clone()),
                high: high.map(|r| r[0].clone()),
            });
        }
    }

    let k = directions.len();
    let orders = series.len();
    let current = |x: &Row| -> Row {
        x.iter()
            .zip(&physical)
            .filter_map(|(v, &keep)| keep.then(|| v.clone()))
            .collect()
    };
    let projected: Vec<_> = directions.iter().map(current).collect();
    let offsets: Vec<_> = series.iter().map(current).collect();
    // Each feasible minimizer has a certificate on an independent subset of
    // its active inequalities. Include the unconstrained system first.
    let mut active = vec![false; bounds.len()];
    loop {
        let face: Vec<_> = bounds
            .iter()
            .zip(&active)
            .filter_map(|(row, &on)| on.then_some(row))
            .collect();
        let variables = k + face.len();
        let mut basis = vec![None; variables + orders];
        for (j, v) in projected.iter().enumerate() {
            let row = projected
                .iter()
                .map(|w| dot(v, w))
                .chain(face.iter().map(|row| -&row[j]))
                .chain(offsets.iter().map(|w| dot(v, w)))
                .collect();
            insert(&mut basis, row);
        }
        for row in face {
            let mut equality = zero(variables + orders);
            equality[..k].clone_from_slice(&row[..k]);
            equality[variables..].clone_from_slice(&row[k..]);
            insert(&mut basis, equality);
        }
        if basis[..variables].iter().all(Option::is_some)
            && basis[variables..].iter().all(Option::is_none)
        {
            let values: Vec<Row> = basis[..variables]
                .iter()
                .map(|row| {
                    row.as_ref().unwrap()[variables..]
                        .iter()
                        .map(|v| -v)
                        .collect()
                })
                .collect();
            let nonnegative = |series: &Row| {
                series
                    .iter()
                    .find(|v| !v.is_zero())
                    .is_none_or(Signed::is_positive)
            };
            if values[k..].iter().all(nonnegative)
                && bounds.iter().all(|row| {
                    let margins = (0..orders)
                        .map(|order| {
                            &row[k + order]
                                + row[..k]
                                    .iter()
                                    .zip(&values)
                                    .map(|(factor, a)| factor * &a[order])
                                    .sum::<Q>()
                        })
                        .collect();
                    nonnegative(&margins)
                })
            {
                let mut x = series.to_vec();
                for (direction, amount) in directions.iter().zip(values) {
                    translate(&mut x, direction, amount);
                }
                return Some((x, ranges));
            }
        }
        let bit = active.iter().position(|v| !v)?;
        active[..bit].fill(false);
        active[bit] = true;
    }
}
