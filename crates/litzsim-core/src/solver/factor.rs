//! Row-scaled MNA factorization.

fn row_scale(coefficients: impl Iterator<Item = f64>) -> f64 {
    let scale = coefficients.map(f64::abs).fold(0.0, f64::max);
    if scale > 0.0 && scale.is_finite() {
        scale
    } else {
        1.0
    }
}

const MASK_WIDTH: usize = u64::BITS as usize;

fn indices(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let index = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(index)
    })
}

pub(super) struct MatrixBuffer {
    rows: Vec<Vec<f64>>,
    // Includes every cell written since clear, even after cancellation to +0.
    // The masks move with their rows. Matrices wider than a mask use dense rows.
    touched: Vec<u64>,
}

impl MatrixBuffer {
    pub(super) fn new(size: usize) -> Self {
        Self {
            rows: vec![vec![0.; size]; size],
            touched: if size <= MASK_WIDTH {
                vec![0; size]
            } else {
                Vec::new()
            },
        }
    }

    pub(super) fn add(&mut self, i: usize, j: usize, value: f64) {
        self.rows[i][j] += value;
        if !self.touched.is_empty() {
            self.touched[i] |= 1 << j;
        }
    }

    pub(super) fn set_gauge(&mut self, i: usize) {
        let row = &mut self.rows[i];
        if self.touched.is_empty() {
            row.fill(0.);
        } else {
            for j in indices(self.touched[i]) {
                row[j] = 0.;
            }
            self.touched[i] = 1 << i;
        }
        row[i] = 1.;
    }

    pub(super) fn clear(&mut self) {
        if self.touched.is_empty() {
            for row in &mut self.rows {
                row.fill(0.);
            }
        } else {
            for (row, mask) in self.rows.iter_mut().zip(&mut self.touched) {
                for j in indices(std::mem::take(mask)) {
                    row[j] = 0.;
                }
            }
        }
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
    pub(super) fn build(&mut self, matrix: &mut MatrixBuffer) -> Result<(), usize> {
        self.row_scales.clear();
        self.pivots.clear();
        self.diagonal.clear();
        self.lower.clear();
        self.upper.clear();

        if !matrix.touched.is_empty() {
            return self.build_masked(matrix);
        }

        let n = matrix.rows.len();
        // Scaled finite entries start at |a| <= 1, pivoting bounds each
        // multiplier by 1, and each column can at most double |a|. Keep all
        // cells if that bound permits overflow or a scaled cell is -0 or NaN/Inf.
        self.skip_zeros = n <= f64::MAX_EXP as usize;
        for row in &mut matrix.rows {
            let scale = row_scale(row.iter().copied());
            self.row_scales.push(scale);
            for coefficient in row {
                *coefficient /= scale;
                self.skip_zeros &=
                    coefficient.is_finite() && coefficient.to_bits() != (-0.0f64).to_bits();
            }
        }

        self.eliminate_dense(&mut matrix.rows)
    }

    fn build_masked(&mut self, matrix: &mut MatrixBuffer) -> Result<(), usize> {
        let mut columns = [0; MASK_WIDTH];
        self.skip_zeros = true;
        for (i, (row, &mask)) in matrix.rows.iter_mut().zip(&matrix.touched).enumerate() {
            let scale = row_scale(indices(mask).map(|j| row[j]));
            self.row_scales.push(scale);
            for j in indices(mask) {
                row[j] /= scale;
                self.skip_zeros &= row[j].is_finite() && row[j].to_bits() != (-0.0f64).to_bits();
                columns[j] |= 1 << i;
            }
        }
        if !self.skip_zeros {
            // Scaling has already run. Dense elimination can write any cell,
            // including -0 or NaN from a zero product, so clear them all later.
            matrix
                .touched
                .fill(u64::MAX >> (MASK_WIDTH - matrix.rows.len()));
            return self.eliminate_dense(&mut matrix.rows);
        }

        // The finite growth bound holds for at most MASK_WIDTH columns.
        // As in dense elimination, visit pivot candidates and entries in
        // increasing index order. Untouched cells are always positive zero.
        let rows = &mut matrix.rows;
        let touched = &mut matrix.touched;
        for k in 0..rows.len() {
            let after_k = (u64::MAX << k) << 1;
            let mut pivot = k;
            let mut largest = rows[k][k].abs();
            for i in indices(columns[k] & after_k) {
                let candidate = rows[i][k].abs();
                if candidate > largest {
                    largest = candidate;
                    pivot = i;
                }
            }
            if largest == 0. {
                return Err(k);
            }
            self.pivots.push(pivot);
            if pivot != k {
                let swapped = (1 << k) | (1 << pivot);
                // Earlier columns are no longer used.
                for j in indices((touched[k] ^ touched[pivot]) & (u64::MAX << k)) {
                    columns[j] ^= swapped;
                }
                rows.swap(k, pivot);
                touched.swap(k, pivot);
            }

            let (head, tail) = rows.split_at_mut(k + 1);
            let upper = &head[k];
            let diagonal = upper[k];
            self.diagonal.push(diagonal);
            let mut upper_mask = 0;
            for j in indices(touched[k] & after_k) {
                let coefficient = upper[j];
                if coefficient != 0. {
                    self.upper.values.push((j, coefficient));
                    upper_mask |= 1 << j;
                }
            }
            self.upper.finish_group();

            let upper = self.upper.group(k);
            for i in indices(columns[k] & after_k) {
                let row = &mut tail[i - k - 1];
                if row[k] == 0. {
                    continue;
                }
                let factor = row[k] / diagonal;
                self.lower.values.push((i, factor));
                for j in indices(upper_mask & !touched[i]) {
                    columns[j] |= 1 << i;
                }
                touched[i] |= upper_mask;
                for &(j, coefficient) in upper {
                    row[j] -= factor * coefficient;
                }
            }
            self.lower.finish_group();
        }
        Ok(())
    }

    fn eliminate_dense(&mut self, matrix: &mut [Vec<f64>]) -> Result<(), usize> {
        let n = matrix.len();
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
            self.solve::<true, false>(rhs);
        } else {
            self.solve::<false, false>(rhs);
            // A non-finite intermediate survives to the result. Repeat with
            // the omitted terms so 0 * Inf and 0 * NaN still propagate.
            if rhs.iter().all(|value| value.is_finite()) {
                return true;
            }
            if self.skip_zeros {
                for ((value, &input), scale) in rhs.iter_mut().zip(input).zip(&self.row_scales) {
                    *value = input / scale;
                }
                self.solve::<true, false>(rhs);
            }
            return false;
        }
        rhs.iter().all(|value| value.is_finite())
    }

    /// Only the listed rows can contain values other than positive zero.
    /// Row scales are positive, so scaling the other rows leaves +0 unchanged.
    pub(super) fn apply_sparse(&self, input: &[f64], rows: &[usize], rhs: &mut [f64]) -> bool {
        rhs.fill(0.);
        let mut has_negative_zero = false;
        for &i in rows {
            let input = input[i];
            let scale = self.row_scales[i];
            let value = if scale == 1. { input } else { input / scale };
            rhs[i] = value;
            has_negative_zero |= value.to_bits() == (-0.0f64).to_bits();
        }
        if self.skip_zeros && has_negative_zero {
            return self.apply(input, rhs);
        }
        self.solve::<false, true>(rhs);
        if rhs.iter().all(|value| value.is_finite()) {
            return true;
        }
        // Use the normal fallback to restore the omitted zero terms.
        self.apply(input, rhs)
    }

    fn solve<const RESTORE_ZEROS: bool, const UNIT_DIAGONAL: bool>(&self, rhs: &mut [f64]) {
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
            let diagonal = self.diagonal[i];
            // Division by either unit preserves the magnitude, even for zero.
            rhs[i] = if UNIT_DIAGONAL && diagonal == 1. {
                value
            } else if UNIT_DIAGONAL && diagonal == -1. {
                -value
            } else {
                value / diagonal
            };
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
    use super::{Factors, MatrixBuffer};

    fn stamp(buffer: &mut MatrixBuffer, rows: &[Vec<f64>]) {
        for (i, row) in rows.iter().enumerate() {
            for (j, &coefficient) in row.iter().enumerate() {
                if coefficient.to_bits() != 0 {
                    buffer.add(i, j, coefficient);
                    // Also allow explicit signed zeros as test inputs.
                    buffer.rows[i][j] = coefficient;
                }
            }
        }
    }

    fn factor_rows(rows: &[Vec<f64>]) -> Factors {
        let mut matrix = MatrixBuffer::new(rows.len());
        stamp(&mut matrix, rows);
        let mut factors = Factors::default();
        factors.build(&mut matrix).unwrap();
        factors
    }

    #[test]
    fn zero_terms_preserve_signed_zero_and_nonfinite_propagation() {
        let mut rhs = [0.; 2];
        let factors = factor_rows(&[vec![1., 0.], vec![0., 1.]]);

        for input in [[-1., -0.], [-0., -1.]] {
            assert!(factors.apply(&input, &mut rhs));
            let expected = if input[0] == 0. { [0., -1.] } else { [-1., 0.] };
            assert_eq!(rhs.map(f64::to_bits), expected.map(f64::to_bits));
        }

        let factors = factor_rows(&[vec![1., 0., 0.], vec![0., 1., 0.], vec![0., 0., 1.]]);
        let mut sparse_rhs = [f64::NAN; 3];
        assert!(factors.apply_sparse(&[0., -1., -0.], &[1, 2], &mut sparse_rhs));
        assert_eq!(
            sparse_rhs.map(f64::to_bits),
            [0., -1., 0.].map(f64::to_bits)
        );

        let factors = factor_rows(&[vec![-1., 0.], vec![0., 2.]]);
        assert!(factors.apply_sparse(&[0., 1.], &[1], &mut rhs));
        assert_eq!(rhs.map(f64::to_bits), [-0., 0.5].map(f64::to_bits));

        let factors = factor_rows(&[vec![1., -0.], vec![0., 1.]]);
        assert!(factors.apply(&[-0., 1.], &mut rhs));
        assert_eq!(rhs.map(f64::to_bits), [0., 1.].map(f64::to_bits));

        let factors = factor_rows(&[vec![1., 0.], vec![0., 0.5]]);
        assert!(!factors.apply(&[1., f64::MAX], &mut rhs));
        assert!(rhs[0].is_nan());
        assert_eq!(rhs[1], f64::INFINITY);
        assert!(!factors.apply_sparse(&[0., f64::MAX], &[1], &mut rhs));
        assert!(rhs[0].is_nan());
        assert_eq!(rhs[1], f64::INFINITY);
    }

    #[test]
    fn reused_matrix_matches_dense_factorization() {
        let mut seed = 608u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for n in [2, 8, 19, 44, 64, 65] {
            let mut matrix = MatrixBuffer::new(n);
            let mut dense = MatrixBuffer::new(n);
            dense.touched.clear();
            let mut factors = Factors::default();
            let mut reference = Factors::default();
            for trial in 0..24 {
                let mut rows = vec![vec![0.; n]; n];
                for (i, row) in rows.iter_mut().enumerate() {
                    row[(i + trial) % n] = 1.;
                    for _ in 0..3 {
                        row[next() as usize % n] = (next() % 9) as f64 - 4.;
                    }
                }
                match trial % 6 {
                    0 => rows[n - 1].fill(0.),
                    1 => rows[0][0] = f64::NAN,
                    2 => {
                        rows[0][0] = f64::MAX;
                        rows[0][1] = -f64::from_bits(1);
                    }
                    _ => {}
                }
                for buffer in [&mut matrix, &mut dense] {
                    buffer.clear();
                    stamp(buffer, &rows);
                    // Cancel a stamped cell and replace a stamped gauge row.
                    buffer.add(1, 0, 4.);
                    buffer.add(1, 0, -4.);
                    if trial % 6 == 3 {
                        buffer.set_gauge(n - 1);
                    }
                }
                let result = factors.build(&mut matrix);
                assert_eq!(result, reference.build(&mut dense), "n={n}, trial={trial}");
                assert_eq!(factors.pivots, reference.pivots, "n={n}, trial={trial}");
                if result.is_ok() {
                    let mut input: Vec<_> = (0..n).map(|_| (next() % 41) as f64 - 20.).collect();
                    let mut actual = vec![0.; n];
                    let mut expected = vec![0.; n];
                    for first in [input[0], -0., f64::INFINITY] {
                        input[0] = first;
                        let finite = factors.apply(&input, &mut actual);
                        assert_eq!(finite, reference.apply(&input, &mut expected));
                        if finite {
                            assert!(
                                actual
                                    .iter()
                                    .map(|v| v.to_bits())
                                    .eq(expected.iter().map(|v| v.to_bits())),
                                "n={n}, trial={trial}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scaled_rl_bridge_keeps_the_exact_blocking_margin_sign() {
        // Original MNA rows at the short BE step in #182 with D2/D4 on.
        let impedance = 21_462_288_296.445_6;
        let history = -112_887_940_822.993_09;
        let source = -2.629_913_761_485_418_4;
        let matrix = [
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
        let factors = factor_rows(&matrix);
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
