//! Follow one binary64 elimination with outward-rounded bounds. The central
//! values are the MNA solution; the bounds also include the rounding of the
//! previous independent winding coordinates in the companion history.
use super::super::{
    Device, Node, Sample, System, Variable, audit, commutation::Root, constitutive, switch_sign,
};
use constitutive::{Matrix, Scalar};
use num_rational::BigRational;
use num_traits::{ToPrimitive, Zero};
use std::ops::{Add, Div, Mul, Neg};

mod dc;
pub(in crate::solver) use dc::DcSweep;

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
    pub(in crate::solver) fn finite(self) -> bool {
        self.value.is_finite() && self.lo.is_finite() && self.hi.is_finite()
    }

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

    /// Check the rounding cell around `base + increment` without rounding
    /// away the interval width by adding `base` to both endpoints.
    fn round_from(self, base: f64) -> Option<f64> {
        let value = base + self.value;
        let error = self + -(Self::raw(value) + -Self::raw(base));
        let lower = (value.next_down() - value) * 0.5;
        let upper = (value.next_up() - value) * 0.5;
        (lower.is_finite() && upper.is_finite() && lower < error.lo && error.hi < upper)
            .then_some(value)
    }
}

/// Preserve one rounding of the accepted capacitor charge from the exact
/// event. Only the input coordinate's discarded part is recovered from the
/// root. The increment and its rounding cell use binary64 intervals.
pub(in crate::solver) fn remainder_voltages(
    ds: &[Device<'_>],
    sample: Sample,
    root: &Root,
    solution: &[Bound],
) -> Option<Vec<(usize, f64)>> {
    ds.iter()
        .enumerate()
        .filter_map(|(i, device)| {
            let storage = device
                .storage()
                .filter(|s| s.variable == Variable::Voltage)?;
            Some((i, device, storage))
        })
        .map(|(i, device, storage)| {
            let rounded = storage.state;
            let remainder = root.storage(device)? - BigRational::from_float(rounded)?;
            let offset = Bound::enclosing(remainder.to_f64()?);
            let half_step = Bound::raw(sample.h) / Bound::raw(2.0);
            let velocity =
                Bound::raw(storage.slope?) + solution[device.branch()] / Bound::raw(storage.scale);
            (offset + half_step * velocity)
                .round_from(rounded)
                .map(|v| (i, v))
        })
        .collect()
}

#[cfg(test)]
#[test]
fn rounding_an_event_increment_requires_one_rounding_cell() {
    let base = 1.0;
    let inc = f64::EPSILON;
    assert_eq!(Bound::enclosing(inc * 0.125).round_from(base), Some(base));
    assert_eq!(Bound::enclosing(inc * 0.5).round_from(base), None);
    assert_eq!(Bound::enclosing(-inc * 0.25).round_from(base), None);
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

#[derive(Default)]
pub(in crate::solver) struct SweepWorkspace {
    rows: Vec<Vec<Bound>>,
    solution: Vec<Bound>,
}

// Enclose the mathematical phase.
// fma reduces the dyadic turn modulo a quarter in one rounding. Taylor
// through x^17 (sin) and x^16 (cos) on |x| <= 0.8 has remainder < 2e-17.
// On this interval the absolute terms sum to < 2.3. The recurrence,
// summation, reduced argument and rounded 2*pi cost < 64 eps in total.
pub(in crate::solver) fn unit_phase(f: f64, t: f64) -> (Bound, Bound) {
    use std::f64::consts::TAU;
    if t == 0. || f == 0. {
        return (Bound::raw(0.), Bound::raw(1.));
    }
    let quarters = (4. * (f * t)).round();
    let x = TAU * f.mul_add(t, -0.25 * quarters);
    let enclose = |value: f64, radius: f64| Bound {
        value,
        lo: (value - radius).next_down(),
        hi: (value + radius).next_up(),
    };
    if quarters.abs() >= 2f64.powi(52) || x.abs() > 0.8 {
        return (enclose(0., 1.), enclose(0., 1.));
    }
    let (mut s, mut c) = (x, 1.);
    let (mut st, mut ct) = (s, c);
    for k in 1..=8 {
        st *= -x * x / f64::from((2 * k) * (2 * k + 1));
        ct *= -x * x / f64::from((2 * k) * (2 * k - 1));
        s += st;
        c += ct;
    }
    let sr = 64. * f64::EPSILON * x.abs() + 8. * f64::from_bits(1);
    let cr = 64. * f64::EPSILON;
    let (s, c, es, ec) = match (quarters as i64).rem_euclid(4) {
        0 => (s, c, sr, cr),
        1 => (c, -s, cr, sr),
        2 => (-s, -c, sr, cr),
        _ => (-c, s, cr, sr),
    };
    (enclose(s, es), enclose(c, ec))
}

/// Include the original floating source stamp as well as its mathematical value.
pub(in crate::solver) fn phase(a: f64, f: f64, t: f64) -> (Bound, Bound) {
    let (sine, cosine) = unit_phase(f, t);
    let (sample, quadrature) = (std::f64::consts::TAU * t * f).sin_cos();
    let include = |mut phase: Bound, value| {
        phase.value = value;
        let mut b = Bound::raw(a) * phase;
        b.lo = b.lo.min(b.value);
        b.hi = b.hi.max(b.value);
        b
    };
    (include(sine, sample), include(cosine, quadrature))
}

fn source_phase(a: f64, f: f64, b: f64, time: f64) -> (Bound, Bound) {
    if b == 0. {
        return phase(a, f, time);
    }
    let (s, c) = phase(1., f, time);
    let (a, b) = (Bound::raw(a), Bound::raw(b));
    (a * s + b * c, a * c + -(b * s))
}

fn source_radius(a: f64, b: f64) -> Bound {
    if b == 0. {
        Bound::raw(a.abs())
    } else {
        Bound::raw(a.abs()) + Bound::raw(b.abs())
    }
}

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
    reduction: Option<&super::super::dependent::Reduction>,
    event_history: bool,
    capture_rows: bool,
    search: &mut audit::Search,
) -> Result<Vec<Bound>, usize> {
    let n = system.rhs.len();
    let mut matrix = Equations(vec![vec![Bound::default(); n + 1]; n]);
    for d in ds {
        constitutive::assemble(&mut matrix, d, sample);
        if event_history && let Some(storage) = d.storage() {
            matrix.rhs(
                d.branch(),
                storage.history(sample, Bound::enclosing(storage.state)),
            );
        }
        if reduction.is_some()
            && let super::super::Kind::Sine(a, f, b) = d.kind
        {
            matrix.rhs(d.branch(), source_phase(a, f, b, sample.time).0);
        }
    }
    if let Some(plan) = reduction {
        plan.apply(
            ds,
            &mut matrix.0,
            |i| match ds[i].kind {
                super::super::Kind::Sine(a, f, b) => {
                    Bound::raw(std::f64::consts::TAU * f) * source_phase(a, f, b, sample.time).1
                }
                _ => Bound::raw(0.),
            },
            1.,
        );
    }
    if capture_rows {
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
        } else if event_history {
            (
                Bound::enclosing(storage.state),
                storage.slope.map(Bound::raw),
            )
        } else {
            (Bound::raw(storage.state), storage.slope.map(Bound::raw))
        };
        let forcing = slope.map_or_else(Bound::default, |f| -(Bound::raw(storage.scale) * f));
        if capture_rows {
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
    if capture_rows {
        system.original_rows.snapshot(&system.matrix, &system.rhs);
    }
    let mut x = if reduction.is_some() {
        system
            .factors
            .solve_bounded(ds, sample, &matrix.0, search)?
    } else {
        eliminate(matrix, || search.triangular_substitution())?
    };
    for (k, offset) in offsets {
        x[k] = x[k] + offset;
    }
    for (i, value) in x.iter().enumerate() {
        if !value.value.is_finite() || !value.lo.is_finite() || !value.hi.is_finite() {
            return Err(i);
        }
        system.rhs[i] = value.value;
    }
    if let Some(plan) = reduction {
        for (i, d) in ds.iter().enumerate().filter(|(i, _)| plan.contains(*i)) {
            let drop = Bound::voltage(d, &x);
            if !super::super::within_relative_tie(drop.hi - drop.lo, drop.value.abs()) {
                return Err(ds[i].branch());
            }
        }
    }
    Ok(x)
}

#[inline]
fn forward<const CERTIFY: bool>(rows: &mut [Vec<Bound>]) -> Result<(), usize> {
    factorize::<CERTIFY>(rows, |_| {}, |_, _, _| {})
}

#[inline]
fn factorize<const CERTIFY: bool>(
    rows: &mut [Vec<Bound>],
    mut swapped: impl FnMut(usize),
    mut eliminated: impl FnMut(usize, usize, Bound),
) -> Result<(), usize> {
    let n = rows.len();
    for k in 0..n {
        let pivot = (k..n)
            .max_by(|&a, &b| {
                rows[a][k]
                    .value
                    .abs()
                    .total_cmp(&rows[b][k].value.abs())
                    .then(b.cmp(&a))
            })
            .unwrap();
        rows.swap(pivot, k);
        swapped(pivot);
        let (done, rest) = rows.split_at_mut(k + 1);
        let upper = &done[k];
        if upper[k].crosses_zero() || CERTIFY && !upper[k].finite() {
            return Err(k);
        }
        for (i, row) in rest.iter_mut().enumerate() {
            if row[k].zero() {
                continue;
            }
            let factor = row[k] / upper[k];
            eliminated(k, k + 1 + i, factor);
            if CERTIFY && !factor.finite() {
                return Err(k);
            }
            for (v, c) in row[k + 1..].iter_mut().zip(&upper[k + 1..]) {
                *v = *v + -(factor * *c);
                if CERTIFY && !v.finite() {
                    return Err(k);
                }
            }
        }
    }
    Ok(())
}

#[inline]
fn substitute<const CERTIFY: bool>(rows: &[Vec<Bound>], rhs: usize) -> Result<Vec<Bound>, usize> {
    let mut x = vec![Bound::default(); rows.len()];
    substitute_into::<CERTIFY>(rows, |i| rows[i][rhs], &mut x)?;
    Ok(x)
}

#[inline]
fn substitute_into<const CERTIFY: bool>(
    rows: &[Vec<Bound>],
    rhs: impl Fn(usize) -> Bound,
    x: &mut [Bound],
) -> Result<(), usize> {
    let n = rows.len();
    for (i, row) in rows.iter().enumerate().rev() {
        let mut b = rhs(i);
        for (c, v) in row[i + 1..n].iter().zip(&x[i + 1..]) {
            b = b + -(*c * *v);
            if CERTIFY && !b.finite() {
                return Err(i);
            }
        }
        x[i] = b / row[i];
        if !(x[i].lo <= x[i].value && x[i].value <= x[i].hi) || !x[i].finite() {
            return Err(i);
        }
    }
    Ok(())
}

fn eliminate(mut matrix: Equations, substituting: impl FnOnce()) -> Result<Vec<Bound>, usize> {
    forward::<false>(&mut matrix.0)?;
    substituting();
    substitute::<false>(&matrix.0, matrix.0.len())
}

pub(in crate::solver) struct BoundedFactors {
    upper: Vec<Vec<Bound>>,
    pivots: Vec<usize>,
    lower: Vec<Vec<(usize, Bound)>>,
}

impl BoundedFactors {
    pub(in crate::solver) fn build(rows: &[Vec<Bound>]) -> Result<Self, usize> {
        Self::factorized::<false>(rows)
    }

    pub(in crate::solver) fn certified(rows: &[Vec<Bound>]) -> Result<Self, usize> {
        Self::factorized::<true>(rows)
    }

    fn factorized<const CERTIFY: bool>(rows: &[Vec<Bound>]) -> Result<Self, usize> {
        let n = rows.len();
        let mut upper: Vec<_> = rows.iter().map(|r| r[..n].to_vec()).collect();
        let mut pivots = Vec::with_capacity(n);
        let mut lower = vec![vec![]; n];
        factorize::<CERTIFY>(
            &mut upper,
            |pivot| pivots.push(pivot),
            |column, row, factor| lower[column].push((row, factor)),
        )?;
        Ok(Self {
            upper,
            pivots,
            lower,
        })
    }

    pub(in crate::solver) fn apply(&self, rows: &[Vec<Bound>]) -> Result<Vec<Bound>, usize> {
        let n = rows.len();
        self.apply_rhs(rows.iter().map(|row| row[n]).collect())
    }

    pub(in crate::solver) fn apply_rhs(&self, mut rhs: Vec<Bound>) -> Result<Vec<Bound>, usize> {
        let n = rhs.len();
        for (k, (&pivot, updates)) in self.pivots.iter().zip(&self.lower).enumerate() {
            rhs.swap(k, pivot);
            let value = rhs[k];
            for &(i, factor) in updates {
                rhs[i] = rhs[i] + -(factor * value);
            }
        }
        let mut x = vec![Bound::default(); n];
        substitute_into::<false>(&self.upper, |i| rhs[i], &mut x)?;
        Ok(x)
    }
}

pub(in crate::solver) fn solve_enclosed(matrix: Vec<Vec<Bound>>) -> Option<Vec<Bound>> {
    eliminate(Equations(matrix), || {}).ok()
}

// Normalize the storage row over h in [0, H]. Return the RHS multipliers
// for the accepted storage and its slope, respectively.
fn sweep_storage(
    matrix: &mut Equations,
    d: &Device<'_>,
    s: constitutive::Storage,
    step: Bound,
    cut: bool,
) -> (Bound, Bound) {
    let raw = Bound::raw;
    let k = d.branch();
    if s.variable == Variable::Voltage {
        matrix.0[k][k] = -(raw(d.series_resistance) + step / raw(s.scale));
    } else if cut {
        // KCL fixes this current to zero. Cancel h from the companion
        // equation so its voltage stays defined at h=0.
        matrix.0[k][k] = raw(0.);
        return (raw(0.), -raw(s.scale));
    } else {
        let v = step / raw(s.scale);
        matrix.0[k].fill(raw(0.));
        matrix.add(Some(k), d.p, -v);
        matrix.add(Some(k), d.n, v);
        matrix.0[k][k] = raw(1.);
    }
    (raw(1.), step)
}

// Enclose the same frozen trapezoidal equations for every partial step from
// the accepted history. In the limit h -> 0 the normalized inductor row
// holds current. The capacitor rows still include the differentiated KVL.
pub(in crate::solver) fn strict_over_step(
    ds: &[Device],
    n: usize,
    sample: Sample,
    plan: Option<&super::super::dependent::Reduction>,
    origin: Option<&super::super::commutation::Root>,
    dc_cuts: Option<&[usize]>,
    workspace: &mut SweepWorkspace,
) -> bool {
    // Keep the dense storage across trials. A failed solve can leave
    // overwritten entries and a permuted row order, so refill every slot.
    let mut matrix = Equations(std::mem::take(&mut workspace.rows));
    matrix.0.resize_with(n, || vec![Bound::default(); n + 1]);
    for row in &mut matrix.0 {
        row.resize(n + 1, Bound::default());
        row.fill(Bound::default());
    }
    let assembled = assemble_sweep(&mut matrix, ds, sample, plan, origin, dc_cuts);
    workspace.solution.resize(n, Bound::default());
    let safe = assembled
        && forward::<false>(&mut matrix.0).is_ok()
        && substitute_into::<false>(&matrix.0, |i| matrix.0[i][n], &mut workspace.solution).is_ok()
        && strict(ds, std::iter::empty(), &workspace.solution, 0.);
    workspace.rows = matrix.0;
    safe
}

fn assemble_sweep(
    matrix: &mut Equations,
    ds: &[Device],
    sample: Sample,
    plan: Option<&super::super::dependent::Reduction>,
    origin: Option<&Root>,
    dc_cuts: Option<&[usize]>,
) -> bool {
    let raw = Bound::raw;
    // Bound the exact difference of the two binary64 clock coordinates.
    let h = Bound {
        value: sample.h,
        lo: 0.,
        hi: sample.h.next_up(),
    };
    let half = h * raw(0.5);
    let enclosing = |q: &BigRational| {
        if dc_cuts.is_some() && q.is_zero() {
            Some(raw(0.))
        } else {
            q.to_f64().filter(|v| v.is_finite()).map(Bound::enclosing)
        }
    };
    let swept_phase = |d: &Device| -> Option<(Bound, Bound)> {
        let super::super::Kind::Sine(a, f, b) = d.kind else {
            return None;
        };
        let (s, c, radius, direction) = match origin {
            Some(root) => {
                let (s, c) = root.source(d)?;
                let (s, c) = (enclosing(&s)?, enclosing(&c)?);
                let radius = raw(s.lo.abs().max(s.hi.abs())) + raw(c.lo.abs().max(c.hi.abs()));
                (s, c, radius, 1.)
            }
            None => {
                let (s, c) = source_phase(a, f, b, sample.time);
                (s, c, source_radius(a, b), -1.)
            }
        };
        // From an event propagate the common quadratures forward. On a
        // grid interval enclose backwards from the terminal source sample.
        let angle_width = raw(std::f64::consts::TAU.next_up()) * raw(f.abs()) * h;
        let spread = angle_width * radius;
        let widen = |v: Bound| Bound {
            value: v.value,
            lo: (v.lo - spread.hi).next_down(),
            hi: (v.hi + spread.hi).next_up(),
        };
        let delta = raw(direction * f.signum()) * angle_width;
        Some((s + delta * widen(c), c + -(delta * widen(s))))
    };
    for d in ds {
        constitutive::assemble(matrix, d, sample);
        if matches!(d.kind, super::super::Kind::Sine(..)) {
            let Some((v, _)) = swept_phase(d) else {
                return false;
            };
            matrix.rhs(d.branch(), v);
        }
        if let Some(s) = d.storage() {
            let k = d.branch();
            let (initial, slope) = if let Some(history) = &d.winding_history {
                if dc_cuts.is_none() {
                    return false;
                }
                let slope = history.slope.as_ref().map(enclosing);
                if matches!(slope, Some(None)) {
                    return false;
                }
                (enclosing(&history.current), slope.flatten())
            } else {
                (Some(raw(s.state)), s.slope.map(raw))
            };
            let state = origin.map_or(initial, |r| r.storage(d).as_ref().and_then(enclosing));
            let Some(state) = state else { return false };
            if dc_cuts.is_none() && slope.is_none() {
                return false;
            }
            let step = if slope.is_some() { half } else { h };
            let slope = slope.unwrap_or_default();
            let cut = s.variable == Variable::Current
                && state.zero()
                && dc_cuts.is_some_and(|cuts| cuts.contains(&k));
            let (state_gain, slope_gain) = sweep_storage(matrix, d, s, step, cut);
            matrix.rhs(k, state_gain * state + slope_gain * slope);
        }
    }
    if let Some(plan) = plan {
        plan.apply(
            ds,
            &mut matrix.0,
            |i| match ds[i].kind {
                super::super::Kind::Sine(_, f, _) => {
                    raw(std::f64::consts::TAU * f) * swept_phase(&ds[i]).unwrap().1
                }
                _ => raw(0.),
            },
            1.,
        );
    }
    true
}

pub(in crate::solver) fn violated(ds: &[Device], x: &[Bound]) -> bool {
    ds.iter().any(|d| {
        switch_sign(d).is_some_and(|sign| {
            let m = if d.conducting {
                x[d.branch()]
            } else {
                -Bound::voltage(d, x)
            };
            (if sign > 0. { m.hi } else { -m.lo }) < -super::super::SWITCH_EPSILON
        })
    })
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
