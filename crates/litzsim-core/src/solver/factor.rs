//! Row-scaled MNA factorization.

fn row_scale(coefficients: impl Iterator<Item = f64>) -> f64 {
    let scale = coefficients.map(f64::abs).fold(0.0, f64::max);
    if scale > 0.0 && scale.is_finite() {
        scale
    } else {
        1.0
    }
}

#[derive(Default)]
pub(super) struct Factors {
    row_scales: Vec<f64>,
    pivots: Vec<usize>,
    diagonal: Vec<f64>,
    lower: Entries,
    upper: Entries,
    skip_zeros: bool,
}

#[derive(Default)]
struct Entries {
    offsets: Vec<usize>,
    values: Vec<(usize, f64)>,
}

impl Entries {
    fn clear(&mut self) {
        self.offsets.clear();
        self.offsets.push(0);
        self.values.clear();
    }

    fn finish_group(&mut self) {
        self.offsets.push(self.values.len());
    }

    fn group(&self, index: usize) -> &[(usize, f64)] {
        &self.values[self.offsets[index]..self.offsets[index + 1]]
    }
}

impl Factors {
    pub(super) fn build(&mut self, matrix: &mut [Vec<f64>]) -> Result<(), usize> {
        self.row_scales.clear();
        self.pivots.clear();
        self.diagonal.clear();
        self.lower.clear();
        self.upper.clear();

        let n = matrix.len();
        // Scaled finite entries start at |a| <= 1, pivoting bounds each
        // multiplier by 1, and each column can at most double |a|. Keep all
        // cells if that bound permits overflow or a scaled cell is -0 or NaN/Inf.
        self.skip_zeros = n <= f64::MAX_EXP as usize;
        for row in matrix.iter_mut() {
            let scale = row_scale(row.iter().copied());
            self.row_scales.push(scale);
            for coefficient in row {
                *coefficient /= scale;
                self.skip_zeros &=
                    coefficient.is_finite() && coefficient.to_bits() != (-0.0f64).to_bits();
            }
        }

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
            self.pivots.push(pivot);
            matrix.swap(k, pivot);
            let (head, tail) = matrix.split_at_mut(k + 1);
            let upper = &head[k];
            let diagonal = upper[k];
            self.diagonal.push(diagonal);
            for (j, &coefficient) in upper.iter().enumerate().skip(k + 1) {
                if !self.skip_zeros || coefficient != 0. {
                    self.upper.values.push((j, coefficient));
                }
            }
            self.upper.finish_group();

            // A finite zero product can only change the sign of a -0 cell.
            // Here scaled cells never start at -0, and subtracting binary64
            // values cannot create -0 from a nonzero cell or from +0.
            let upper = self.upper.group(k);
            for (i, row) in tail.iter_mut().enumerate() {
                if self.skip_zeros && row[k] == 0. {
                    continue;
                }
                let factor = row[k] / diagonal;
                self.lower.values.push((k + 1 + i, factor));
                for &(j, coefficient) in upper {
                    row[j] -= factor * coefficient;
                }
            }
            self.lower.finish_group();
        }
        Ok(())
    }

    pub(super) fn apply(&self, input: &[f64], rhs: &mut [f64]) -> bool {
        let mut has_negative_zero = false;
        for ((value, &input), scale) in rhs.iter_mut().zip(input).zip(&self.row_scales) {
            *value = input / scale;
            has_negative_zero |= value.to_bits() == (-0.0f64).to_bits();
        }
        if self.skip_zeros && has_negative_zero {
            self.solve::<true>(rhs);
        } else {
            self.solve::<false>(rhs);
            // A non-finite intermediate survives to the result. Repeat with
            // the omitted terms so 0 * Inf and 0 * NaN still propagate.
            if rhs.iter().all(|value| value.is_finite()) {
                return true;
            }
            if self.skip_zeros {
                for ((value, &input), scale) in rhs.iter_mut().zip(input).zip(&self.row_scales) {
                    *value = input / scale;
                }
                self.solve::<true>(rhs);
            }
            return false;
        }
        rhs.iter().all(|value| value.is_finite())
    }

    fn solve<const RESTORE_ZEROS: bool>(&self, rhs: &mut [f64]) {
        for (k, &pivot) in self.pivots.iter().enumerate() {
            rhs.swap(k, pivot);
            let value = rhs[k];
            let column = self.lower.group(k);
            if RESTORE_ZEROS {
                let zero = 0.0f64.copysign(self.diagonal[k]);
                let mut entries = column.iter().copied().peekable();
                for (i, target) in rhs.iter_mut().enumerate().skip(k + 1) {
                    *target -= coefficient_at(&mut entries, i, zero) * value;
                }
            } else {
                for &(i, factor) in column {
                    rhs[i] -= factor * value;
                }
            }
        }
        for i in (0..rhs.len()).rev() {
            let mut value = rhs[i];
            let row = self.upper.group(i);
            if RESTORE_ZEROS {
                let mut entries = row.iter().copied().peekable();
                for (j, &solved) in rhs.iter().enumerate().skip(i + 1) {
                    value -= coefficient_at(&mut entries, j, 0.) * solved;
                }
            } else {
                for &(j, coefficient) in row {
                    value -= coefficient * rhs[j];
                }
            }
            rhs[i] = value / self.diagonal[i];
        }
    }
}

fn coefficient_at(
    entries: &mut std::iter::Peekable<impl Iterator<Item = (usize, f64)>>,
    index: usize,
    zero: f64,
) -> f64 {
    entries
        .next_if(|&(i, _)| i == index)
        .map_or(zero, |(_, coefficient)| coefficient)
}

#[cfg(test)]
mod tests {
    use super::Factors;

    #[test]
    fn zero_terms_preserve_signed_zero_and_nonfinite_propagation() {
        let mut factors = Factors::default();
        let mut rhs = [0.; 2];
        factors.build(&mut [vec![1., 0.], vec![0., 1.]]).unwrap();

        for input in [[-1., -0.], [-0., -1.]] {
            assert!(factors.apply(&input, &mut rhs));
            let expected = if input[0] == 0. { [0., -1.] } else { [-1., 0.] };
            assert_eq!(rhs.map(f64::to_bits), expected.map(f64::to_bits));
        }

        factors.build(&mut [vec![1., -0.], vec![0., 1.]]).unwrap();
        assert!(factors.apply(&[-0., 1.], &mut rhs));
        assert_eq!(rhs.map(f64::to_bits), [0., 1.].map(f64::to_bits));

        factors.build(&mut [vec![1., 0.], vec![0., 0.5]]).unwrap();
        assert!(!factors.apply(&[1., f64::MAX], &mut rhs));
        assert!(rhs[0].is_nan());
        assert_eq!(rhs[1], f64::INFINITY);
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
        let input = [0., 0., 0., 0., 0., 0., 0., 0., history, source];
        let mut rhs = [0.; 10];
        let mut factors = Factors::default();
        factors.build(&mut matrix).unwrap();
        assert!(factors.apply(&input, &mut rhs));

        // KCL gives the same I in R, L and the source. KVL gives
        // -(L/h + R + Rs) I = history + source, and V(D1) = source + Rs I.
        // Evaluated in rational arithmetic on the binary64 inputs above:
        // I = -(history + source) / (impedance + 1/0.1 + 0.5), then rounded.
        let exact_margin = -1.417_093_855_523_454_6e-7;
        let margin = rhs[2] - rhs[0];
        assert!(
            (margin - exact_margin).abs() <= 1e-12,
            "D1 blocking margin {margin:e} V, exact {exact_margin:e} V"
        );
    }
}
