//! Row-scaled MNA factorization.

use std::ops::{BitAnd, BitOr, BitOrAssign, BitXor, BitXorAssign, Not, Shl, Shr, Sub};

fn row_scale(coefficients: impl Iterator<Item = f64>) -> f64 {
    let scale = coefficients.map(f64::abs).fold(0.0, f64::max);
    if scale > 0.0 && scale.is_finite() {
        scale
    } else {
        1.0
    }
}

const MASK_WIDTH: usize = u64::BITS as usize;

const WIDE_MASK_WIDTH: usize = u128::BITS as usize;

// Specialize the same elimination loop for both widths. Small matrices keep
// single-word arithmetic, including the inner bit scans.
trait Mask:
    Copy
    + Default
    + PartialEq
    + BitAnd<Output = Self>
    + BitOr<Output = Self>
    + BitOrAssign
    + BitXor<Output = Self>
    + BitXorAssign
    + Not<Output = Self>
    + Shl<usize, Output = Self>
    + Shr<usize, Output = Self>
    + Sub<Output = Self>
{
    const ONE: Self;
    const MAX: Self;
    fn trailing_zeros(self) -> u32;
}

impl Mask for u64 {
    const ONE: Self = 1;
    const MAX: Self = u64::MAX;
    fn trailing_zeros(self) -> u32 {
        self.trailing_zeros()
    }
}

impl Mask for u128 {
    const ONE: Self = 1;
    const MAX: Self = u128::MAX;
    fn trailing_zeros(self) -> u32 {
        self.trailing_zeros()
    }
}

fn indices<M: Mask>(mut mask: M) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == M::default() {
            return None;
        }
        let index = mask.trailing_zeros() as usize;
        mask = mask & (mask - M::ONE);
        Some(index)
    })
}

enum Touched {
    Narrow(Vec<u64>),
    Wide(Vec<u128>),
    Dense,
}

fn clear_row<M: Mask>(row: &mut [f64], mask: &mut M) {
    for j in indices(std::mem::take(mask)) {
        row[j] = 0.;
    }
}

pub(super) struct MatrixBuffer {
    rows: Vec<Vec<f64>>,
    // Includes every cell written since clear, even after cancellation to +0.
    // The masks move with their rows. Matrices wider than a mask use dense rows.
    touched: Touched,
}

impl MatrixBuffer {
    pub(super) fn new(size: usize) -> Self {
        Self {
            rows: vec![vec![0.; size]; size],
            touched: if size <= MASK_WIDTH {
                Touched::Narrow(vec![0; size])
            } else if size <= WIDE_MASK_WIDTH {
                Touched::Wide(vec![0; size])
            } else {
                Touched::Dense
            },
        }
    }

    pub(super) fn add(&mut self, i: usize, j: usize, value: f64) {
        self.rows[i][j] += value;
        match &mut self.touched {
            Touched::Narrow(masks) => masks[i] |= 1 << j,
            Touched::Wide(masks) => masks[i] |= 1 << j,
            Touched::Dense => {}
        }
    }

    pub(super) fn set_gauge(&mut self, i: usize) {
        let row = &mut self.rows[i];
        match &mut self.touched {
            Touched::Narrow(masks) => {
                clear_row(row, &mut masks[i]);
                masks[i] = 1 << i;
            }
            Touched::Wide(masks) => {
                clear_row(row, &mut masks[i]);
                masks[i] = 1 << i;
            }
            Touched::Dense => row.fill(0.),
        }
        row[i] = 1.;
    }

    pub(super) fn clear(&mut self) {
        match &mut self.touched {
            Touched::Narrow(masks) => {
                for (row, mask) in self.rows.iter_mut().zip(masks) {
                    clear_row(row, mask);
                }
            }
            Touched::Wide(masks) => {
                for (row, mask) in self.rows.iter_mut().zip(masks) {
                    clear_row(row, mask);
                }
            }
            Touched::Dense => {
                for row in &mut self.rows {
                    row.fill(0.);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Factors {
    row_scales: Vec<f64>,
    // Traverse lower columns forward and upper rows backward. Store the
    // cut for each split beside the pivot or diagonal used at that step.
    pivots: Vec<(usize, usize)>, // pivot row, lower column length
    diagonal: Vec<(f64, usize)>, // diagonal, upper row start
    lower: Vec<(usize, f64)>,
    upper: Vec<(usize, f64)>,
    skip_zeros: bool,
}

impl Factors {
    pub(super) fn build(&mut self, matrix: &mut MatrixBuffer) -> Result<(), usize> {
        self.row_scales.clear();
        self.pivots.clear();
        self.diagonal.clear();
        self.lower.clear();
        self.upper.clear();

        match &mut matrix.touched {
            Touched::Narrow(masks) => {
                return self.build_masked(&mut matrix.rows, masks, &mut [0; MASK_WIDTH]);
            }
            Touched::Wide(masks) => {
                return self.build_masked(&mut matrix.rows, masks, &mut [0; WIDE_MASK_WIDTH]);
            }
            Touched::Dense => {}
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

    fn build_masked<M: Mask>(
        &mut self,
        rows: &mut [Vec<f64>],
        touched: &mut [M],
        columns: &mut [M],
    ) -> Result<(), usize> {
        self.skip_zeros = true;
        for (i, (row, &mask)) in rows.iter_mut().zip(touched.iter()).enumerate() {
            // Build the column masks while finding the scale. Finite unit-scale
            // rows need no second pass. Keep the dense fallback for -0 (also
            // from underflow during scaling) and non-finite coefficients.
            let scale = row_scale(indices(mask).map(|j| {
                columns[j] |= M::ONE << i;
                let value = row[j];
                self.skip_zeros &= value.is_finite() && value.to_bits() != (-0.0f64).to_bits();
                value
            }));
            self.row_scales.push(scale);
            if scale != 1. || !self.skip_zeros {
                for j in indices(mask) {
                    row[j] /= scale;
                    self.skip_zeros &= row[j].to_bits() != (-0.0f64).to_bits();
                }
            }
        }
        if !self.skip_zeros {
            // Scaling has already run. Dense elimination can write any cell,
            // including -0 or NaN from a zero product, so clear them all later.
            touched.fill(M::MAX >> (columns.len() - rows.len()));
            return self.eliminate_dense(rows);
        }

        // The finite growth bound holds for both mask widths.
        // As in dense elimination, visit pivot candidates and entries in
        // increasing index order. Untouched cells are always positive zero.
        for k in 0..rows.len() {
            let after_k = (M::MAX << k) << 1;
            let mut pivot = k;
            let mut largest = rows[k][k].abs();
            // Collect the actual elimination rows during the pivot scan.
            // A touched entry can already have cancelled to zero.
            let mut below = columns[k] & after_k;
            for i in indices(below) {
                let candidate = rows[i][k].abs();
                if candidate == 0. {
                    below ^= M::ONE << i;
                }
                if candidate > largest {
                    largest = candidate;
                    pivot = i;
                }
            }
            if largest == 0. {
                return Err(k);
            }
            if pivot != k {
                if rows[k][k] == 0. {
                    below ^= M::ONE << pivot;
                }
                let swapped = (M::ONE << k) | (M::ONE << pivot);
                // Earlier columns are no longer used.
                for j in indices((touched[k] ^ touched[pivot]) & (M::MAX << k)) {
                    columns[j] ^= swapped;
                }
                rows.swap(k, pivot);
                touched.swap(k, pivot);
            }

            let (head, tail) = rows.split_at_mut(k + 1);
            let upper = &head[k];
            let diagonal = upper[k];
            let upper_start = self.upper.len();
            self.diagonal.push((diagonal, upper_start));
            let mut upper_mask = M::default();
            for j in indices(touched[k] & after_k) {
                let coefficient = upper[j];
                if coefficient != 0. {
                    self.upper.push((j, coefficient));
                    // All rows below with a nonzero multiplier input will
                    // write this column. Mark the whole set in one operation.
                    columns[j] |= below;
                    upper_mask |= M::ONE << j;
                }
            }
            let lower_start = self.lower.len();

            let upper = &self.upper[upper_start..];
            for i in indices(below) {
                let row = &mut tail[i - k - 1];
                let factor = row[k] / diagonal;
                self.lower.push((i, factor));
                touched[i] |= upper_mask;
                for &(j, coefficient) in upper {
                    row[j] -= factor * coefficient;
                }
            }
            self.pivots.push((pivot, self.lower.len() - lower_start));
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
            matrix.swap(k, pivot);
            let (head, tail) = matrix.split_at_mut(k + 1);
            let upper = &head[k];
            let diagonal = upper[k];
            let upper_start = self.upper.len();
            self.diagonal.push((diagonal, upper_start));
            for (j, &coefficient) in upper.iter().enumerate().skip(k + 1) {
                if !self.skip_zeros || coefficient != 0. {
                    self.upper.push((j, coefficient));
                }
            }
            let lower_start = self.lower.len();

            // A finite zero product can only change the sign of a -0 cell.
            // Here scaled cells never start at -0, and subtracting binary64
            // values cannot create -0 from a nonzero cell or from +0.
            let upper = &self.upper[upper_start..];
            for (i, row) in tail.iter_mut().enumerate() {
                if self.skip_zeros && row[k] == 0. {
                    continue;
                }
                let factor = row[k] / diagonal;
                self.lower.push((k + 1 + i, factor));
                for &(j, coefficient) in upper {
                    row[j] -= factor * coefficient;
                }
            }
            self.pivots.push((pivot, self.lower.len() - lower_start));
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
            if all_finite(rhs) {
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
        all_finite(rhs)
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
        if all_finite(rhs) {
            return true;
        }
        // Use the normal fallback to restore the omitted zero terms.
        self.apply(input, rhs)
    }

    fn solve<const RESTORE_ZEROS: bool, const UNIT_DIAGONAL: bool>(&self, rhs: &mut [f64]) {
        let mut lower = self.lower.as_slice();
        for (k, &(pivot, len)) in self.pivots.iter().enumerate() {
            rhs.swap(k, pivot);
            let value = rhs[k];
            let (column, rest) = lower.split_at(len);
            lower = rest;
            if RESTORE_ZEROS {
                let zero = 0.0f64.copysign(self.diagonal[k].0);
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
        let mut upper = self.upper.as_slice();
        for (i, &(diagonal, start)) in self.diagonal.iter().enumerate().rev() {
            let mut value = rhs[i];
            let (rest, row) = upper.split_at(start);
            upper = rest;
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

fn all_finite(values: &[f64]) -> bool {
    // Avoid the early exit of all() so the compiler can vectorize the checks.
    values.iter().fold(true, |ok, value| ok & value.is_finite())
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
    use super::{Factors, MatrixBuffer, Touched};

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
        for n in [2, 8, 19, 44, 64, 65, 67, 128, 129] {
            let mut matrix = MatrixBuffer::new(n);
            let mut dense = MatrixBuffer::new(n);
            dense.touched = Touched::Dense;
            if (65..=128).contains(&n) {
                assert!(matches!(matrix.touched, Touched::Wide(_)));
            }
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
