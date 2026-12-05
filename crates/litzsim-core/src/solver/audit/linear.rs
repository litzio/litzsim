use super::{Device, ExactRows, Kind, Q, Row, Sample};
use num_traits::{One, Signed, ToPrimitive, Zero};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinearResidual {
    pub status: LinearStatus,
    pub evaluated_rows: u64,
    pub unmeasured_rows: u64,
    pub maximum: Option<ResidualMaximum>,
    pub max_raw_ratio: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinearStatus {
    Measured,
    Unmeasured,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResidualMaximum {
    pub eta: f64,
    pub time_s: f64,
    pub row_index: usize,
    pub part_ids: Vec<String>,
    pub residual: f64,
    pub residual_unit: ResidualUnit,
    pub raw_ratio: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ResidualUnit {
    A,
    V,
}

#[derive(Clone, Default)]
struct RowTotals {
    maximum: Option<ResidualMaximum>,
    max_raw: f64,
    evaluated: u64,
    unmeasured: u64,
    violations: u64,
}

#[derive(Default)]
pub(super) struct Linear {
    committed: RowTotals,
    pending: RowTotals,
    pub(super) retain_pending_max: bool,
}

#[derive(Clone, Default)]
pub(in crate::solver) struct FloatRows {
    ends: Vec<usize>,
    terms: Vec<(usize, f64)>,
    rhs: Vec<f64>,
}

impl FloatRows {
    pub(in crate::solver) fn from_exact(rows: &[Row]) -> Option<Self> {
        let n = rows.len();
        let mut result = Self::default();
        for row in rows {
            for (j, c) in row[..n].iter().enumerate().filter(|(_, c)| !c.is_zero()) {
                result.terms.push((j, c.to_f64()?));
            }
            result.ends.push(result.terms.len());
            result.rhs.push(-row[n].to_f64()?);
        }
        Some(result)
    }

    pub(in crate::solver) fn set_rhs(&mut self, row: usize, rhs: f64) {
        self.rhs[row] = rhs;
    }

    pub(in crate::solver) fn snapshot(&mut self, matrix: &[Vec<f64>], rhs: &[f64]) {
        self.ends.clear();
        self.terms.clear();
        self.rhs.clear();
        self.rhs.extend_from_slice(rhs);
        for row in matrix {
            self.terms
                .extend(row.iter().copied().enumerate().filter(|&(_, a)| a != 0.0));
            self.ends.push(self.terms.len());
        }
    }

    fn readings(&self, x: &[f64]) -> impl Iterator<Item = (Option<usize>, Option<Reading>)> {
        let mut start = 0;
        self.ends.iter().zip(&self.rhs).map(move |(&end, &b)| {
            let terms = &self.terms[start..end];
            start = end;
            let pairs = terms.iter().map(|&(col, a)| (a, x[col]));
            (terms.first().map(|term| term.0), measure(b, pairs))
        })
    }

    pub(in crate::solver) fn uncertified_row(&self, x: &[f64]) -> Option<usize> {
        self.readings(x)
            .position(|(_, reading)| !certified(reading))
    }
}

impl Linear {
    pub(super) fn begin(&mut self) {
        self.pending = RowTotals::default();
    }

    pub(super) fn replace_pending(&mut self, observation: Self) {
        self.pending = observation.pending;
    }

    pub(super) fn copy_pending_to(&self, destination: &mut Self, expected_rows: usize) {
        let mut totals = self.pending.clone();
        if totals.evaluated == 0 && totals.unmeasured == 0 {
            totals.unmeasured = expected_rows as u64;
        }
        destination.merge(totals);
    }

    pub(super) fn commit(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        self.merge(pending);
    }

    fn merge(&mut self, pending: RowTotals) {
        self.committed.violations += pending.violations;
        self.committed.evaluated += pending.evaluated;
        self.committed.unmeasured += pending.unmeasured;
        self.committed.max_raw = self.committed.max_raw.max(pending.max_raw);
        if let Some(maximum) = pending.maximum
            && self
                .committed
                .maximum
                .as_ref()
                .is_none_or(|prior| maximum.eta > prior.eta)
        {
            self.committed.maximum = Some(maximum);
        }
    }

    // Observations are written while the next physical sample may be pending.
    // Commit their rows without replacing that sample or advancing energy.
    pub(super) fn record(&mut self, observation: bool, measure: impl FnOnce(&mut Self)) {
        if observation {
            let pending = std::mem::take(&mut self.pending);
            measure(self);
            self.commit();
            self.pending = pending;
        } else {
            measure(self);
        }
    }

    pub(super) fn f64(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        rows: &FloatRows,
        x: &[f64],
    ) {
        for (index, (first_term, reading)) in rows.readings(x).enumerate() {
            self.observe(index, devices, sample, first_term, reading);
        }
    }

    pub(super) fn exact(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        rows: Option<super::ExactRows>,
        x: &[f64],
    ) {
        let Some(rows) = rows else {
            self.pending.unmeasured += x.len() as u64;
            return;
        };
        let Some(x) = rational_values(x) else {
            self.pending.unmeasured += x.len() as u64;
            return;
        };
        for (index, (first_term, reading)) in exact_readings(&rows, &x).enumerate() {
            self.observe(index, devices, sample, first_term, reading);
        }
    }

    fn observe(
        &mut self,
        row_index: usize,
        devices: &[Device<'_>],
        sample: Sample,
        first_term: Option<usize>,
        reading: Option<Reading>,
    ) {
        let Some(reading) = reading else {
            self.pending.unmeasured += 1;
            return;
        };
        self.pending.evaluated += 1;
        self.pending.violations += u64::from(reading.eta > ETA_LIMIT);
        self.pending.max_raw = self.pending.max_raw.max(reading.raw);
        if self
            .pending
            .maximum
            .as_ref()
            .or(self
                .committed
                .maximum
                .as_ref()
                .filter(|_| !self.retain_pending_max))
            .is_some_and(|max| max.eta >= reading.eta)
        {
            return;
        }
        let (residual_unit, part_ids) =
            if let Some(d) = devices.iter().find(|d| d.branch == Some(row_index)) {
                // A positive-step C row containing only branch currents is
                // the differentiated constraint, normalized to amperes.
                let differentiated = d.storage().is_some_and(|s| {
                    s.variable == crate::solver::Variable::Voltage && s.slope.is_some()
                }) && sample.h > 0.
                    && first_term
                        .zip(devices.iter().filter_map(|d| d.branch).min())
                        .is_some_and(|(column, nodes)| column >= nodes);
                let unit = if d.is_open_switch() || d.held_current(sample) || differentiated {
                    ResidualUnit::A
                } else {
                    ResidualUnit::V
                };
                (unit, vec![d.id.into()])
            } else if let Some(d) = devices
                .iter()
                .find(|d| d.transformer().is_some() && d.branch().checked_add(1) == Some(row_index))
            {
                (ResidualUnit::A, vec![d.id.into()])
            } else {
                let part_ids = devices
                    .iter()
                    .filter(|d| {
                        ((d.p != d.n && (d.p == Some(row_index) || d.n == Some(row_index)))
                            || d.transformer().is_some_and(|(p, n, _)| {
                                p != n && (p == Some(row_index) || n == Some(row_index))
                            }))
                            && !matches!(
                                d.kind,
                                Kind::Voltmeter
                                    | Kind::Resistance {
                                        ohms: f64::INFINITY,
                                        ..
                                    }
                            )
                    })
                    .map(|d| d.id.into())
                    .collect();
                (ResidualUnit::A, part_ids)
            };
        self.pending.maximum = Some(ResidualMaximum {
            eta: reading.eta,
            time_s: sample.time,
            row_index,
            part_ids,
            residual: reading.residual,
            residual_unit,
            raw_ratio: reading.raw,
        });
    }

    pub(super) fn finish_event(self) -> super::EventRows {
        let violations = self.committed.violations;
        let maximum = self.committed.maximum.clone();
        let mut rows = self.finish();
        rows.maximum = maximum;
        super::EventRows { violations, rows }
    }

    pub(super) fn finish(self) -> LinearResidual {
        let totals = self.committed;
        let measured = totals.evaluated != 0 && totals.unmeasured == 0;
        LinearResidual {
            status: if measured {
                LinearStatus::Measured
            } else {
                LinearStatus::Unmeasured
            },
            evaluated_rows: totals.evaluated,
            unmeasured_rows: totals.unmeasured,
            maximum: if measured { totals.maximum } else { None },
            max_raw_ratio: measured.then_some(totals.max_raw),
        }
    }
}

#[derive(Default)]
struct Reading {
    residual: f64,
    eta: f64,
    raw: f64,
}

fn exact_measure(b: &Q, terms: impl Iterator<Item = Q>) -> Option<Reading> {
    let mut residual = -b;
    let mut scale = b.abs();
    for term in terms {
        scale += term.abs();
        residual += term;
    }
    if residual.is_zero() {
        return Some(Reading::default());
    }
    let absolute = residual.abs();
    // Round the unreduced quotient directly from its exact integer operands.
    let raw = Q::new_raw(
        absolute.numer() * scale.denom(),
        absolute.denom() * scale.numer(),
    )
    .to_f64()?;
    let eta = if scale.numer() >= scale.denom() {
        raw
    } else {
        absolute.to_f64()?
    };
    let residual = residual.to_f64()?;
    residual
        .is_finite()
        .then_some(Reading { residual, eta, raw })
}

fn measure(b: f64, pairs: impl Iterator<Item = (f64, f64)> + Clone) -> Option<Reading> {
    let mut ax = 0.0;
    let mut scale = b.abs();
    for (a, x) in pairs.clone() {
        let term = a * x;
        ax += term;
        scale += term.abs();
    }
    if scale.is_normal() {
        let residual = ax - b;
        return residual.is_finite().then_some(Reading {
            residual,
            eta: residual.abs() / scale.max(1.0),
            raw: residual.abs() / scale,
        });
    }
    // Check for structural zeros before falling back for underflow or overflow.
    if scale == 0.0 && !pairs.clone().any(|(a, x)| a != 0.0 && x != 0.0) {
        return Some(Reading::default());
    }
    let b = Q::from_float(b)?;
    let terms = pairs
        .map(|(a, x)| Some(Q::from_float(a)? * Q::from_float(x)?))
        .collect::<Option<Row>>()?;
    exact_measure(&b, terms.into_iter())
}

const ETA_LIMIT: f64 = 1e-12;

fn certified(reading: Option<Reading>) -> bool {
    reading.is_some_and(|r| r.eta <= ETA_LIMIT)
}

pub(in crate::solver) fn certifies_row(
    b: f64,
    pairs: impl Iterator<Item = (f64, f64)> + Clone,
) -> bool {
    certified(measure(b, pairs))
}

fn rational_values(x: &[f64]) -> Option<Row> {
    x.iter().map(|&v| Q::from_float(v)).collect()
}

fn exact_readings<'a>(
    rows: &'a ExactRows,
    x: &'a Row,
) -> impl Iterator<Item = (Option<usize>, Option<Reading>)> + 'a {
    rows.matrix.iter().zip(&rows.rhs).map(move |(row, b)| {
        let pairs = row
            .iter()
            .zip(x)
            .filter(|(a, x)| !a.is_zero() && !x.is_zero());
        (
            row.iter().position(|c| !c.is_zero()),
            exact_measure(
                b,
                pairs.map(|(a, x)| {
                    if a.denom().is_one() && a.numer().magnitude().is_one() {
                        if a.is_negative() { -x } else { x.clone() }
                    } else {
                        a * x
                    }
                }),
            ),
        )
    })
}

pub(super) fn uncertified_exact_row(rows: &ExactRows, x: &[f64]) -> Option<usize> {
    let Some(x) = rational_values(x) else {
        return Some(0);
    };
    exact_readings(rows, &x).position(|(_, reading)| !certified(reading))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_scale_keeps_the_small_voltage_equation_visible() {
        let single = |a, b, x| measure(b, [(a, x)].into_iter()).unwrap();
        assert!((single(2.0, 1.0, 0.6).eta - 1.0 / 11.0).abs() <= 1e-15);
        let large = (1_u64 << 48) as f64;
        for (x, expected) in [([1.0, 2.0], 1.0 / 3.0), ([1.0, 1.0], 0.0)] {
            let eta = single(large, large, x[0])
                .eta
                .max(single(1.0, 1.0, x[1]).eta);
            assert!((eta - expected).abs() <= 1e-15);
        }
        let tiny = single(1.0, 0.0, 1e-16);
        assert_eq!(tiny.eta, 1e-16);
        assert_eq!(tiny.raw, 1.0);
        assert_eq!(single(0.0, 0.0, 0.6).eta, 0.0);
        assert_eq!(single(f64::MIN_POSITIVE, 0.0, f64::MIN_POSITIVE).raw, 1.0);
        assert_eq!(single(f64::MAX, f64::MAX, 2.0).eta, 1.0 / 3.0);
        assert!(measure(0.0, [(f64::INFINITY, 0.0)].into_iter()).is_none());

        let q = |numer: i64, denom: i64| Q::new(numer.into(), denom.into());
        let large_scale = exact_measure(&q(1, 3), [q(-1, 6), q(2, 3)].into_iter()).unwrap();
        assert_eq!(large_scale.residual, 1.0 / 6.0);
        assert_eq!(large_scale.raw, 1.0 / 7.0);
        assert_eq!(large_scale.eta, large_scale.raw);
        let small_scale = exact_measure(&q(1, 8), [q(1, 16)].into_iter()).unwrap();
        assert_eq!(small_scale.residual, -1.0 / 16.0);
        assert_eq!(small_scale.raw, 1.0 / 3.0);
        assert_eq!(small_scale.eta, 1.0 / 16.0);
    }
}
