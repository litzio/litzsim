//! Row-scaled MNA factorization.

fn row_scale(coefficients: impl Iterator<Item = f64>) -> f64 {
    let scale = coefficients.map(f64::abs).fold(0.0, f64::max);
    if scale > 0.0 && scale.is_finite() {
        scale
    } else {
        1.0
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
    use super::Factors;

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
