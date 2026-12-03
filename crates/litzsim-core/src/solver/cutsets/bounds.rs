//! Follow one binary64 elimination with outward-rounded bounds. The central
//! values are the MNA solution; the bounds also include the rounding of the
//! previous independent winding coordinates in the companion history.
use super::super::{Device, Node, Sample, System, audit, constitutive, rectifiers, switch_sign};
use constitutive::{Matrix, Scalar};
use std::ops::{Add, Div, Mul, Neg};

#[derive(Clone, Copy, Default)]
pub(in crate::solver) struct Bound {
    pub value: f64,
    pub lo: f64,
    pub hi: f64,
}

impl Scalar for Bound {
    fn raw(value: f64) -> Self {
        Self {
            value,
            lo: value,
            hi: value,
        }
    }
}

impl Bound {
    fn enclosing(value: f64) -> Self {
        Self {
            value,
            lo: value.next_down(),
            hi: value.next_up(),
        }
    }
    fn zero(self) -> bool {
        self.lo == 0.0 && self.hi == 0.0
    }
    fn crosses_zero(self) -> bool {
        self.lo <= 0.0 && self.hi >= 0.0
    }
    pub fn voltage(d: &Device, x: &[Self]) -> Self {
        let at = |n: Node| n.map_or(Self::raw(0.), |i| x[i]);
        at(d.p) + -at(d.n)
    }
}

impl Add for Bound {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        if self.zero() {
            return b;
        }
        if b.zero() {
            return self;
        }
        Self {
            value: self.value + b.value,
            lo: (self.lo + b.lo).next_down(),
            hi: (self.hi + b.hi).next_up(),
        }
    }
}
impl Neg for Bound {
    type Output = Self;
    fn neg(self) -> Self {
        Self {
            value: -self.value,
            lo: -self.hi,
            hi: -self.lo,
        }
    }
}
impl Mul for Bound {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        if self.zero() || b.zero() {
            return Self::raw(0.);
        }
        let p = [
            self.lo * b.lo,
            self.lo * b.hi,
            self.hi * b.lo,
            self.hi * b.hi,
        ];
        Self {
            value: self.value * b.value,
            lo: p.into_iter().fold(f64::INFINITY, f64::min).next_down(),
            hi: p.into_iter().fold(f64::NEG_INFINITY, f64::max).next_up(),
        }
    }
}
impl Div for Bound {
    type Output = Self;
    fn div(self, b: Self) -> Self {
        if b.crosses_zero() {
            return Self {
                value: self.value / b.value,
                lo: f64::NEG_INFINITY,
                hi: f64::INFINITY,
            };
        }
        let mut result = self
            * Self {
                value: 1. / b.value,
                lo: (1. / b.hi).next_down(),
                hi: (1. / b.lo).next_up(),
            };
        result.value = self.value / b.value;
        result
    }
}

struct Equations(Vec<Vec<Bound>>);
impl Matrix for Equations {
    type Value = Bound;
    fn add(&mut self, i: Node, j: Node, v: Bound) {
        if let (Some(i), Some(j)) = (i, j) {
            self.0[i][j] = self.0[i][j] + v;
        }
    }
    fn rhs(&mut self, k: usize, v: Bound) {
        *self.0[k].last_mut().unwrap() = v;
    }
}

pub(in crate::solver) fn solve(
    system: &mut System,
    ds: &[Device],
    sample: Sample,
    search: &mut audit::Search,
) -> Result<Vec<Bound>, usize> {
    let n = system.rhs.len();
    let mut matrix = Equations(vec![vec![Bound::default(); n + 1]; n]);
    for d in ds {
        constitutive::assemble(&mut matrix, d, sample);
        if let Some(history) = &d.winding_history {
            let storage = d.storage().unwrap();
            let l = Bound::raw(storage.scale);
            let h = Bound::raw(sample.h);
            let current = Bound::enclosing(storage.state);
            let rhs = if let Some(f) = &history.slope {
                let slope = super::display(f).map_err(|_| d.branch())?;
                -(Bound::raw(2.) * l / h) * current + -(l * Bound::enclosing(slope))
            } else {
                -(l / h) * current
            };
            matrix.rhs(d.branch(), rhs);
        }
    }
    if search.observes_rows() {
        for (i, row) in matrix.0.iter().enumerate() {
            for (out, c) in system.matrix[i].iter_mut().zip(row) {
                *out = c.value;
            }
            system.rhs[i] = row[n].value;
        }
        search.snapshot(system);
    }
    for k in 0..n {
        let pivot = (k..n)
            .max_by(|&a, &b| {
                matrix.0[a][k]
                    .value
                    .abs()
                    .total_cmp(&matrix.0[b][k].value.abs())
                    .then(b.cmp(&a))
            })
            .unwrap();
        matrix.0.swap(pivot, k);
        let (done, rest) = matrix.0.split_at_mut(k + 1);
        let upper = &done[k];
        if upper[k].crosses_zero() {
            return Err(k);
        }
        for row in rest {
            if row[k].zero() {
                continue;
            }
            let factor = row[k] / upper[k];
            for (v, c) in row[k + 1..].iter_mut().zip(&upper[k + 1..]) {
                *v = *v + -(factor * *c);
            }
        }
    }
    let mut x = vec![Bound::default(); n];
    for (i, row) in matrix.0.iter().enumerate().rev() {
        let mut b = row[n];
        for (c, v) in row[i + 1..n].iter().zip(&x[i + 1..]) {
            b = b + -(*c * *v);
        }
        x[i] = b / row[i];
        if ![x[i].lo, x[i].value, x[i].hi]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err(i);
        }
        system.rhs[i] = x[i].value;
    }
    Ok(x)
}

pub(in crate::solver) fn strict(ds: &[Device], groups: &[rectifiers::Group], x: &[Bound]) -> bool {
    ds.iter().all(|d| {
        switch_sign(d).is_none_or(|sign| {
            let m = if d.conducting {
                x[d.branch()]
            } else {
                -Bound::voltage(d, x)
            };
            (if sign > 0. { m.lo } else { -m.hi }) > super::super::SWITCH_EPSILON
        })
    }) && groups
        .iter()
        .filter_map(|g| g.direction_branch(ds))
        .all(|k| !x[k].crosses_zero())
}
