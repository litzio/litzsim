//! Binary64 elimination for ordinary (unbounded, unreduced-coordinate) MNA rows.
use super::{Device, Kind, Sample, audit};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Cache {
    modes: BTreeMap<Vec<u64>, Factors>,
    key: Vec<u64>,
}

impl Cache {
    pub(super) fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        matrix: &mut [Vec<f64>],
        rhs: &mut [f64],
        search: &mut audit::Search,
    ) -> Result<(), usize> {
        // One System owns one circuit. Stamp the effective devices after
        // rectifier contraction, including the representative's orientation.
        // Storage history only changes A when its companion law changes.
        self.key.clear();
        self.key.push(sample.h.to_bits());
        for d in devices {
            if let Some(bits) = d.mode_coefficient() {
                self.key.push(bits);
                if matches!(d.kind, Kind::Diode | Kind::TimedSwitch(_) | Kind::Nmos(_)) {
                    self.key.push(d.p.unwrap_or(usize::MAX) as u64);
                    self.key.push(d.n.unwrap_or(usize::MAX) as u64);
                }
            } else if let Some(storage) = d.storage() {
                self.key.push(u64::from(storage.slope.is_some()));
            }
        }
        if let Some(factors) = self.modes.get(&self.key) {
            factors.apply(rhs);
            return Ok(());
        }
        search.elimination();
        let factors = Factors::build(matrix)?;
        factors.apply(rhs);
        if self.modes.len() == 32 {
            self.modes.clear();
        }
        self.modes.insert(self.key.clone(), factors);
        Ok(())
    }
}

struct Factors {
    pivots: Vec<usize>,
    lower_columns: Vec<f64>,
    upper_rows: Vec<f64>,
}

impl Factors {
    fn build(matrix: &mut [Vec<f64>]) -> Result<Self, usize> {
        let n = matrix.len();
        let mut pivots = Vec::with_capacity(n);
        let mut lower_columns = Vec::new();
        let mut upper_rows = Vec::new();
        for k in 0..n {
            let mut pivot = k;
            for i in k + 1..n {
                if matrix[i][k].abs() > matrix[pivot][k].abs() {
                    pivot = i;
                }
            }
            if matrix[pivot][k] == 0.0 {
                return Err(k);
            }
            pivots.push(pivot);
            matrix.swap(k, pivot);
            let (head, tail) = matrix.split_at_mut(k + 1);
            let upper = &head[k];
            upper_rows.extend_from_slice(&upper[k..]);
            for row in tail {
                let factor = row[k] / upper[k];
                lower_columns.push(factor);
                for (value, coefficient) in row[k + 1..].iter_mut().zip(&upper[k + 1..]) {
                    *value -= factor * coefficient;
                }
            }
        }
        Ok(Self {
            pivots,
            lower_columns,
            upper_rows,
        })
    }

    fn apply(&self, rhs: &mut [f64]) {
        let mut lower = self.lower_columns.as_slice();
        for (k, &pivot) in self.pivots.iter().enumerate() {
            rhs.swap(k, pivot);
            let (head, tail) = rhs.split_at_mut(k + 1);
            let (column, rest) = lower.split_at(tail.len());
            for (value, factor) in tail.iter_mut().zip(column) {
                *value -= factor * head[k];
            }
            lower = rest;
        }
        let mut upper = self.upper_rows.as_slice();
        for i in (0..rhs.len()).rev() {
            let (rest, row) = upper.split_at(upper.len() - (rhs.len() - i));
            for (j, coefficient) in row[1..].iter().enumerate() {
                rhs[i] -= coefficient * rhs[i + 1 + j];
            }
            rhs[i] /= row[0];
            upper = rest;
        }
    }
}
