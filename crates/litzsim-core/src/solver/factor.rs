//! Fixed and trial MNA factorization caches.
use super::{
    Device, Kind, Sample, audit,
    cutsets::bounds::{Bound, BoundedFactors},
};
use std::collections::BTreeMap;

fn row_scale(coefficients: impl Iterator<Item = f64>) -> f64 {
    let scale = coefficients.map(f64::abs).fold(0.0, f64::max);
    if scale > 0.0 && scale.is_finite() {
        scale
    } else {
        1.0
    }
}

#[derive(Default)]
pub(super) struct Cache {
    fixed: BTreeMap<Vec<u64>, Factors>,
    trial: BTreeMap<Vec<u64>, Factors>,
    bounded_fixed: BTreeMap<Vec<u64>, BoundedFactors>,
    bounded_trial: BTreeMap<Vec<u64>, BoundedFactors>,
    nominal_step: f64,
    key: Vec<u64>,
}

impl Cache {
    pub(super) fn with_step(nominal_step: f64) -> Self {
        Self {
            nominal_step,
            ..Self::default()
        }
    }

    fn key(&mut self, devices: &[Device], sample: Sample) {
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
    }

    pub(super) fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        matrix: &mut [Vec<f64>],
        rhs: &mut [f64],
        search: &mut audit::Search,
    ) -> Result<(), usize> {
        self.key(devices, sample);
        // Classify grid roundoff as fixed, but keep the exact h bits in the
        // key. Families differ only in retention, never in the matrix solved.
        let fixed = sample.is_fixed_h(self.nominal_step);
        let modes = if fixed {
            &mut self.fixed
        } else {
            &mut self.trial
        };
        if let Some(factors) = modes.get(&self.key) {
            search.factor_cache_hit();
            search.triangular_substitution();
            factors.apply(rhs);
            return Ok(());
        }
        search.elimination(sample);
        let factors = Factors::build(matrix)?;
        search.triangular_substitution();
        factors.apply(rhs);
        if modes.len() == 32 {
            modes.clear();
        }
        modes.insert(self.key.clone(), factors);
        Ok(())
    }

    /// Dependent-voltage rows share the fixed/trial key and retention
    /// policy. Their outward-rounded factors stay separate from binary64.
    pub(super) fn solve_bounded(
        &mut self,
        devices: &[Device],
        sample: Sample,
        rows: &[Vec<Bound>],
        search: &mut audit::Search,
    ) -> Result<Vec<Bound>, usize> {
        self.key(devices, sample);
        let modes = if sample.is_fixed_h(self.nominal_step) {
            &mut self.bounded_fixed
        } else {
            &mut self.bounded_trial
        };
        let factors = if let Some(factors) = modes.get(&self.key) {
            search.factor_cache_hit();
            factors
        } else {
            search.elimination(sample);
            let factors = BoundedFactors::build(rows)?;
            if modes.len() == 32 {
                modes.clear();
            }
            modes.entry(self.key.clone()).or_insert(factors)
        };
        search.triangular_substitution();
        factors.apply(rows)
    }
}

pub(super) struct Factors {
    row_scales: Vec<f64>,
    pivots: Vec<usize>,
    lower_columns: Vec<f64>,
    upper_rows: Vec<f64>,
}

impl Factors {
    pub(super) fn build(matrix: &mut [Vec<f64>]) -> Result<Self, usize> {
        let row_scales = matrix
            .iter_mut()
            .map(|row| {
                let scale = row_scale(row.iter().copied());
                for coefficient in row {
                    *coefficient /= scale;
                }
                scale
            })
            .collect();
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
            row_scales,
            pivots,
            lower_columns,
            upper_rows,
        })
    }

    pub(super) fn apply(&self, rhs: &mut [f64]) {
        for (value, scale) in rhs.iter_mut().zip(&self.row_scales) {
            *value /= scale;
        }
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

#[cfg(test)]
mod tests {
    use super::{Cache, Factors, Sample, audit};
    use num_rational::BigRational;
    use num_traits::ToPrimitive;

    #[test]
    fn trial_evictions_keep_the_fixed_grid_factor() {
        let step = 1e-6;
        let mut cache = Cache::with_step(step);
        let mut search = audit::Search::new(None, audit::Phase::Trial);
        let start = 0.123;
        let fixed = Sample::step(start + step, start);
        assert_ne!(fixed.h.to_bits(), step.to_bits());
        let mut solve = |cache: &mut Cache, sample, coefficient| {
            let mut rhs = [8.0];
            cache
                .solve(&[], sample, &mut [vec![coefficient]], &mut rhs, &mut search)
                .unwrap();
            rhs[0]
        };
        assert_eq!(solve(&mut cache, fixed, 2.0), 4.0);
        for i in 1..=40 {
            assert_eq!(
                solve(&mut cache, Sample::step(step / (i + 1) as f64, 0.), 4.0),
                2.0
            );
        }
        // A singular matrix would fail if the cached factor were evicted.
        assert_eq!(solve(&mut cache, fixed, 0.0), 4.0);
    }

    #[test]
    fn scaled_rl_bridge_keeps_the_exact_blocking_margin_sign() {
        // Original MNA rows at the short BE step in #182 with D2/D4 on.
        let impedance = 21_462_288_296.445_6;
        let history = -112_887_940_822.993_09;
        let source = -2.629_913_761_485_418_4;
        let mut matrix = [
            vec![0., 0., 0., 0., 1., 0., 0., -1., 0., 1.],
            vec![0., 0.1, 0., -0.1, 0., 0., 1., 1., 0., 0.],
            vec![0., 0., 0., 0., -1., -1., 0., 0., 1., 0.],
            vec![0., -0.1, 0., 0.1, 0., 0., 0., 0., -1., 0.],
            vec![0., 0., 0., 0., 1., 0., 0., 0., 0., 0.],
            vec![0., 0., -1., 0., 0., 0., 0., 0., 0., 0.],
            vec![0., 0., 0., 0., 0., 0., 1., 0., 0., 0.],
            vec![-1., 1., 0., 0., 0., 0., 0., 0., 0., 0.],
            vec![0., 0., 1., -1., 0., 0., 0., 0., -impedance, 0.],
            vec![1., 0., 0., 0., 0., 0., 0., 0., 0., -0.5],
        ];
        let mut rhs = [0., 0., 0., 0., 0., 0., 0., 0., history, source];
        Factors::build(&mut matrix).unwrap().apply(&mut rhs);

        // KCL gives the same I in R, L and the source. KVL gives
        // -(L/h + R + Rs) I = history + source, and V(D1) = source + Rs I.
        let q = |v| BigRational::from_float(v).unwrap();
        let current = -(q(history) + q(source)) / (q(impedance) + q(0.1).recip() + q(0.5));
        let exact_margin = (-(q(source) + q(0.5) * current)).to_f64().unwrap();
        let margin = rhs[2] - rhs[0];
        assert!((-1.5e-7..-1.3e-7).contains(&exact_margin));
        assert!(
            (margin - exact_margin).abs() <= 1e-12,
            "D1 blocking margin {margin:e} V, exact {exact_margin:e} V"
        );
    }
}
