//! Follow one binary64 elimination with outward-rounded bounds. The central
//! values are the MNA solution; the bounds also include the rounding of the
//! previous independent winding coordinates in the companion history.
use super::super::{Device, Node, Sample, System, audit, constitutive, switch_sign};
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
    fn signed_unit(self) -> bool {
        self.lo == self.hi && self.value.abs() == 1.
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
        // TwoSum gives the sign of the discarded part, including exact
        // cancellation. Widen only on the side where rounding lost it.
        let sum = |a: f64, b: f64, upper: bool| {
            let s = a + b;
            let bb = s - a;
            let tail = (a - (s - bb)) + (b - bb);
            if upper && (!tail.is_finite() || tail > 0.) {
                s.next_up()
            } else if !upper && (!tail.is_finite() || tail < 0.) {
                s.next_down()
            } else {
                s
            }
        };
        Self {
            value: self.value + b.value,
            lo: sum(self.lo, b.lo, false),
            hi: sum(self.hi, b.hi, true),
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
        if self.signed_unit() {
            return if self.value > 0. { b } else { -b };
        }
        if b.signed_unit() {
            return if b.value > 0. { self } else { -self };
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
        if self.zero() {
            return self;
        }
        if b.signed_unit() {
            return if b.value > 0. { self } else { -self };
        }
        let q = [
            self.lo / b.lo,
            self.lo / b.hi,
            self.hi / b.lo,
            self.hi / b.hi,
        ];
        Self {
            value: self.value / b.value,
            lo: q.into_iter().fold(f64::INFINITY, f64::min).next_down(),
            hi: q.into_iter().fold(f64::NEG_INFINITY, f64::max).next_up(),
        }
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
    }
    if search.observes_rows() {
        for (i, row) in matrix.0.iter().enumerate() {
            for (out, c) in system.matrix[i].iter_mut().zip(row) {
                *out = c.value;
            }
            system.rhs[i] = row[n].value;
        }
    }
    // Change unknowns to i - i0 in each winding column. The two Z*i0
    // terms cancel algebraically, so their enclosure widths do not pollute
    // the voltage (and thus the trapezoidal end slope) at small h.
    let mut offsets = Vec::new();
    for d in ds.iter().filter(|d| sample.h > 0. && super::winding(d)) {
        let k = d.branch();
        let storage = d.storage().unwrap();
        let (current, slope) = if let Some(history) = &d.winding_history {
            let slope = history
                .slope
                .as_ref()
                .map(|f| super::display(f).map(Bound::enclosing))
                .transpose()
                .map_err(|_| k)?;
            (Bound::enclosing(storage.state), slope)
        } else {
            (Bound::raw(storage.state), storage.slope.map(Bound::raw))
        };
        let forcing = slope.map_or_else(Bound::default, |f| -(Bound::raw(storage.scale) * f));
        if search.observes_rows() {
            system.rhs[k] = matrix.0[k][k].value * current.value + forcing.value;
        }
        matrix.rhs(k, forcing);
        if let Some(p) = d.p {
            matrix.0[p][n] = matrix.0[p][n] + -current;
        }
        if let Some(q) = d.n {
            matrix.0[q][n] = matrix.0[q][n] + current;
        }
        offsets.push((k, current));
    }
    search.snapshot(system);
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
        if !(x[i].lo <= x[i].value && x[i].value <= x[i].hi)
            || ![x[i].lo, x[i].value, x[i].hi]
                .into_iter()
                .all(f64::is_finite)
        {
            return Err(i);
        }
    }
    for (k, offset) in offsets {
        x[k] = x[k] + offset;
    }
    for (i, value) in x.iter().enumerate() {
        if !value.value.is_finite() || !value.lo.is_finite() || !value.hi.is_finite() {
            return Err(i);
        }
        system.rhs[i] = value.value;
    }
    Ok(x)
}

pub(in crate::solver) fn strict(
    ds: &[Device],
    mut directions: impl Iterator<Item = usize>,
    x: &[Bound],
    direction_margin: f64,
) -> bool {
    ds.iter().all(|d| {
        switch_sign(d).is_none_or(|sign| {
            let m = if d.conducting {
                x[d.branch()]
            } else {
                -Bound::voltage(d, x)
            };
            (if sign > 0. { m.lo } else { -m.hi }) > super::super::SWITCH_EPSILON
        })
    }) && directions.all(|k| x[k].hi < -direction_margin || x[k].lo > direction_margin)
}
