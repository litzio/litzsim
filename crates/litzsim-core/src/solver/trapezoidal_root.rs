//! Child of solver::commutation. Localizes trapezoidal commutation roots.
//! A frozen mode has a rational response to DC and to each source excitation
//! as a function of interval length. After multiplying each inductive row by h, every storage row is
//! affine. Cramer's rule bounds each polynomial degree by the storage count.
use super::*;
use crate::solver::right_limit::instant::TrapezoidalInstant;
use crate::solver::right_limit::series::{HomogeneousPoint, integer_coordinates};
use crate::solver::{ROOT_TIME_TOLERANCE, audit, cutsets::winding};
use num_bigint::BigInt;
#[path = "root_certificate.rs"]
mod root_certificate;
pub(in crate::solver) use root_certificate::Cache as RootCache;
#[path = "multitone.rs"]
mod multitone;
pub(in crate::solver) use multitone::PencilCache;
pub(in crate::solver) use multitone::{
    AcceptedRows, DrivenInterval, WitnessBracket, certify_driven_interval,
    keeps_multitone_interval, locked_witnesses,
};

fn value(p: &[Q], x: &Q) -> Q {
    let Some((last, rest)) = p.split_last() else {
        return Q::zero();
    };
    rest.iter().rev().fold(last.clone(), |y, a| y * x + a)
}

fn trim(p: &mut Row) {
    while p.last().is_some_and(Zero::is_zero) {
        p.pop();
    }
}

// Rational interval Horner evaluation for 0 <= lo <= hi.
fn bounds(p: &[Q], lo: &Q, hi: &Q) -> (Q, Q) {
    let Some((last, rest)) = p.split_last() else {
        return (Q::zero(), Q::zero());
    };
    let (mut l, mut u) = (last.clone(), last.clone());
    for a in rest.iter().rev() {
        l = &l * if l.is_negative() { hi } else { lo } + a;
        u = &u * if u.is_negative() { lo } else { hi } + a;
    }
    (l, u)
}

// The reduced pencil has one common coefficient denominator. Delay
// rational reduction until the two Horner endpoints are complete.
struct IntegerPolynomial(Vec<num_bigint::BigInt>, num_bigint::BigInt);

impl IntegerPolynomial {
    fn new(row: &[Q]) -> Self {
        let (coefficients, denominator) =
            crate::solver::right_limit::series::integer_coordinates(row);
        Self(coefficients, denominator)
    }

    fn sign(&self, u: &Q) -> std::cmp::Ordering {
        let Some((last, rest)) = self.0.split_last() else {
            return std::cmp::Ordering::Equal;
        };
        let mut power = num_bigint::BigInt::from(1);
        let numerator = rest.iter().rev().fold(last.clone(), |v, c| {
            power *= u.denom();
            v * u.numer() + c * &power
        });
        numerator.cmp(&num_bigint::BigInt::ZERO)
    }

    fn bounds(&self, left: &Q, right: &Q) -> Bounds {
        let (l, r, denominator) = self.horner(left, right);
        (Q::new(l, denominator.clone()), Q::new(r, denominator))
    }

    fn horner(
        &self,
        left: &Q,
        right: &Q,
    ) -> (num_bigint::BigInt, num_bigint::BigInt, num_bigint::BigInt) {
        use num_bigint::BigInt;
        use num_integer::Integer;
        let Some((last, rest)) = self.0.split_last() else {
            return (BigInt::zero(), BigInt::zero(), BigInt::one());
        };
        let d = left.denom().lcm(right.denom());
        let a = left.numer() * (&d / left.denom());
        let b = right.numer() * (&d / right.denom());
        let mut power = self.1.clone();
        let mut unit = num_bigint::BigInt::from(1);
        let (mut l, mut r) = (last.clone(), last.clone());
        for c in rest.iter().rev() {
            power *= &d;
            unit *= &d;
            let term = c * &unit;
            l = &l * if l.is_negative() { &b } else { &a } + &term;
            r = &r * if r.is_negative() { &a } else { &b } + term;
        }
        (l, r, power)
    }
}

fn remainder(mut p: Row, modulus: &[Q]) -> Row {
    trim(&mut p);
    while p.len() >= modulus.len() {
        let shift = p.len() - modulus.len();
        let scale = p.last().unwrap() / modulus.last().unwrap();
        for (v, c) in p[shift..].iter_mut().zip(modulus) {
            *v -= c * &scale;
        }
        trim(&mut p);
    }
    p
}

/// Reduce every output by the same modulus. Only the high powers need a
/// division; the resulting linear map is shared by the denominator, node
/// voltages, currents, and event margins.
struct EventProjection {
    degree: usize,
    powers: Vec<Vec<BigInt>>,
    denominator: BigInt,
}

impl EventProjection {
    fn new(modulus: &[Q], width: usize) -> Self {
        use crate::solver::right_limit::series::integer_coordinates;
        use num_integer::Integer;

        let degree = modulus.len() - 1;
        let mut powers = Vec::new();
        let mut denominator = BigInt::one();
        // The number of excess powers is bounded by the storage order.
        for power in degree..width {
            let mut monomial = vec![Q::zero(); power + 1];
            monomial[power] = Q::one();
            let (integers, scale) = integer_coordinates(&remainder(monomial, modulus));
            denominator = denominator.lcm(&scale);
            powers.push((integers, scale));
        }
        let powers = powers
            .into_iter()
            .map(|(row, scale)| {
                let gain = &denominator / scale;
                row.into_iter().map(|c| c * &gain).collect()
            })
            .collect();
        Self {
            degree,
            powers,
            denominator,
        }
    }

    fn apply(&self, poly: &[Q]) -> Row {
        use crate::solver::right_limit::series::integer_coordinates;

        if poly.len() <= self.degree {
            let mut row = poly.to_vec();
            trim(&mut row);
            return row;
        }
        let (coefficients, scale) = integer_coordinates(poly);
        let (low, high) = coefficients.split_at(self.degree);
        let mut projected: Vec<_> = low.iter().map(|v| v * &self.denominator).collect();
        for (value, power) in high.iter().zip(&self.powers).filter(|(v, _)| !v.is_zero()) {
            for (sum, c) in projected
                .iter_mut()
                .zip(power)
                .filter(|(_, c)| !c.is_zero())
            {
                *sum += value * c;
            }
        }
        let denominator = scale * &self.denominator;
        let mut row: Row = projected
            .into_iter()
            .map(|v| Q::new(v, denominator.clone()))
            .collect();
        trim(&mut row);
        row
    }
}

struct Response {
    det: Row,
    // Coefficient vectors in increasing powers of elapsed time.
    rows: Vec<Row>,
    sine: Vec<Row>,
}

impl Response {
    fn interpolate(
        ds: &[Device<'_>],
        n: usize,
        origin: Option<&Root>,
        work: &mut Work,
        cache: &mut PencilCache,
    ) -> Option<Self> {
        multitone::single_response(ds, n, origin, work, cache, false)
    }
}

type Bounds = (Q, Q);

fn product((a, b): Bounds, (c, d): Bounds) -> Bounds {
    let v = [&a * &c, &a * &d, &b * &c, &b * &d];
    (
        v.iter().min().unwrap().clone(),
        v.into_iter().max().unwrap(),
    )
}

fn convolution(a: &Row, b: &Row) -> Row {
    if a.is_empty() || b.is_empty() {
        return vec![];
    }
    let mut out = vec![Q::zero(); a.len() + b.len() - 1];
    for (j, x) in a.iter().enumerate().filter(|(_, x)| !x.is_zero()) {
        for (k, y) in b.iter().enumerate().filter(|(_, y)| !y.is_zero()) {
            out[j + k] += x * y;
        }
    }
    out
}

// Fixed-point enclosure of sin(2*pi*u) for a folded turn in [-1/4, 1/4].
// The half-angle comparison resolves signs inside this enclosure.
fn sine_enclosure(u: &Q) -> Bounds {
    use num_bigint::BigInt;
    use std::sync::LazyLock;
    const BITS: usize = 128;
    // Floor(2*pi*2^128).
    static TAU_SCALED: LazyLock<BigInt> =
        LazyLock::new(|| BigInt::parse_bytes(b"6487ED5110B4611A62633145C06E0E689", 16).unwrap());
    let scale = BigInt::one() << BITS;
    let t = u.abs();
    let cosine = t > q(0.125);
    let t = if cosine { q(0.25) - t } else { t };
    let x = t.numer() * &*TAU_SCALED / t.denom();
    let x2 = (&x * &x) >> BITS;
    let mut term = if cosine { scale.clone() } else { x };
    let mut sum = term.clone();
    for k in 1..=20 {
        let degree = if cosine { 2 * k } else { 2 * k + 1 };
        term = ((term * &x2) >> BITS) / (degree * (degree - 1));
        if k % 2 == 1 {
            sum -= &term;
        } else {
            sum += &term;
        }
    }
    // Argument error is <2 units. Truncating x^2 costs <1 unit,
    // so each Taylor term has error <2 units by the recurrence
    // (x^2 < 0.64 and the divisor is at least 2). The alternating
    // remainder at x <= pi/4 is <1 unit after degree 40/41.
    if u.is_negative() {
        sum = -sum;
    }
    (Q::new(&sum - 64, scale.clone()), Q::new(sum + 64, scale))
}

fn fold_turn(turns: &Q) -> Q {
    let t = turns - turns.floor();
    if t <= q(0.25) {
        t
    } else if t < q(0.75) {
        q(0.5) - t
    } else {
        t - Q::one()
    }
}

#[cfg(test)]
#[test]
fn fixed_point_phase_encloses_half_angle_reference() {
    for u in [
        0.,
        1e-20,
        0.125_f64.next_down(),
        0.125,
        0.125_f64.next_up(),
        0.25_f64.next_down(),
        0.25,
    ] {
        for u in [q(u), q(-u)] {
            let (lo, hi) = sine_enclosure(&u);
            // Near zero, the last square root magnifies the reference
            // interval. Use enough precision for the small-angle case.
            let (a, b, scale) = half_wave_interval(&u, 256);
            assert!(
                lo <= Q::new(a, scale.clone()) && Q::new(b, scale) <= hi,
                "{u}"
            );
        }
    }
}

fn sine_cmp(turns: &Q, target: &Q) -> std::cmp::Ordering {
    let u = fold_turn(turns);
    if !target.is_zero() {
        let (lo, hi) = sine_enclosure(&u);
        if lo > *target {
            return std::cmp::Ordering::Greater;
        }
        if hi < *target {
            return std::cmp::Ordering::Less;
        }
    }
    half_wave_cmp(&u, target)
}

struct Phase {
    f: Q,
    start: Q,
    sine: Bounds,
    rate: Bounds,
    anchor: Option<(Q, Q)>,
}

impl Phase {
    fn new(f: f64, start: f64, h: &Q, anchor: Option<(Q, Q)>) -> Self {
        let (f, start) = (q(f), q(start));
        let t = &start * &f;
        let radius_bound = anchor
            .as_ref()
            .map_or_else(Q::one, |(s, c)| s.abs() + c.abs());
        let reach = q(7.) * &f * h * radius_bound;
        // |sin'|, |cos'| <= 2*pi*f. Use rational bounds on 2*pi.
        let spread = |(a, b): Bounds| (a - &reach, b + &reach);
        let (sine, cosine) = if let Some((s, c)) = &anchor {
            (
                spread((s.clone(), s.clone())),
                spread((c.clone(), c.clone())),
            )
        } else {
            (
                spread(sine_enclosure(&fold_turn(&t))),
                spread(sine_enclosure(&fold_turn(&(t + q(0.25))))),
            )
        };
        let rate = product(cosine, (q(6.28) * &f, q(6.29) * &f));
        Self {
            f,
            start,
            sine,
            rate,
            anchor,
        }
    }

    fn rotated_bounds(s: &Q, c: &Q, elapsed: &Q, bits: usize) -> Bounds {
        // Rotate the accepted source and quadrature without differencing
        // two independently rounded absolute phases.
        let component = |turns: Q, bits| {
            let t = &turns - turns.floor();
            let u = if t <= q(0.25) {
                t
            } else if t < q(0.75) {
                q(0.5) - t
            } else {
                t - Q::one()
            };
            let (l, r, scale) = half_wave_interval(&u, bits);
            (Q::new(l, scale.clone()), Q::new(r, scale))
        };
        let (a, b) = product((s.clone(), s.clone()), component(elapsed + q(0.25), bits));
        let (d, e) = product((c.clone(), c.clone()), component(elapsed.clone(), bits));
        (a + d, b + e)
    }

    fn compare(&self, h: &Q, target: &Q) -> Option<std::cmp::Ordering> {
        let Some((s, c)) = &self.anchor else {
            return Some(sine_cmp(&((&self.start + h) * &self.f), target));
        };
        let elapsed = h * &self.f;
        for bits in [80, 160, 320, 640, 1280] {
            let (l, r) = Self::rotated_bounds(s, c, &elapsed, bits);
            if l == r || l > *target {
                return Some(l.cmp(target));
            }
            if r < *target {
                return Some(std::cmp::Ordering::Less);
            }
        }
        None
    }
}

struct Margin {
    dc: Row,
    gain: Row,
}

fn derivative(p: &Row) -> Row {
    p.iter()
        .enumerate()
        .skip(1)
        .map(|(i, c)| c * q(i as f64))
        .collect()
}

impl Margin {
    /// Propose the same dyadic cell that the initial bisections would reach.
    /// The chord only locates a cell. Once the caller has proved a single
    /// exit, exact opposite signs certify the cell without moving the root.
    fn trial_cell(&self, lo: &Q, hi: &Q, phase: &Phase, depth: u32) -> Option<(Q, Q)> {
        let estimate = |h: &Q| {
            let (lower, upper) = match &phase.anchor {
                Some((s, c)) => Phase::rotated_bounds(s, c, &(h * &phase.f), 112),
                None => sine_enclosure(&fold_turn(&((&phase.start + h) * &phase.f))),
            };
            value(&self.dc, h) + value(&self.gain, h) * (lower + upper) / q(2.)
        };
        let (a, b) = (estimate(lo), estimate(hi));
        if !(a.is_positive() && b.is_negative()) {
            return None;
        }
        let count = q(f64::from(1_u32 << depth));
        let cell = (&a * &count / (&a - b)).floor();
        let width = (hi - lo) / count;
        let lower = lo + cell * &width;
        let upper = &lower + width;
        (self.sign(&lower, Some(phase))?.is_gt() && self.sign(&upper, Some(phase))?.is_lt())
            .then_some((lower, upper))
    }

    fn sign(&self, h: &Q, phase: Option<&Phase>) -> Option<std::cmp::Ordering> {
        let dc = value(&self.dc, h);
        let gain = value(&self.gain, h);
        let Some(phase) = phase.filter(|_| !gain.is_zero()) else {
            return Some(dc.cmp(&Q::zero()));
        };
        let order = phase.compare(h, &(-dc / &gain))?;
        Some(if gain.is_positive() {
            order
        } else {
            order.reverse()
        })
    }

    // At most one downward crossing in this step, and every other
    // rectifier must remain admissible up to the selected crossing.
    fn exit(&self, end: &Q, phase: Option<&Phase>) -> Option<bool> {
        let z = Q::zero();
        let (mut low, _) = bounds(&self.dc, &z, end);
        let (mut dl, mut dr) = bounds(&derivative(&self.dc), &z, end);
        if let Some(ph) = phase {
            low += product(bounds(&self.gain, &z, end), ph.sine.clone()).0;
            let (a, b) = product(bounds(&derivative(&self.gain), &z, end), ph.sine.clone());
            let (c, d) = product(bounds(&self.gain, &z, end), ph.rate.clone());
            dl += a + c;
            dr += b + d;
        }
        if low > z {
            return Some(false);
        }
        if self.sign(&z, phase)?.is_lt() {
            return None;
        }
        if dl >= z {
            return Some(false);
        }
        if dr >= z {
            // A strictly concave margin that starts admissible can leave
            // at most once, even when its derivative starts positive.
            let mut upper = bounds(&derivative(&derivative(&self.dc)), &z, end).1;
            if let Some(ph) = phase {
                upper += product(
                    bounds(&derivative(&derivative(&self.gain)), &z, end),
                    ph.sine.clone(),
                )
                .1;
                upper +=
                    q(2.) * product(bounds(&derivative(&self.gain), &z, end), ph.rate.clone()).1;
                let omega2 = product(
                    (q(-6.29) * &ph.f, q(-6.28) * &ph.f),
                    (q(6.28) * &ph.f, q(6.29) * &ph.f),
                );
                upper += product(
                    bounds(&self.gain, &z, end),
                    product(omega2, ph.sine.clone()),
                )
                .1;
            }
            if upper >= z {
                return None;
            }
        }
        Some(!self.sign(end, phase)?.is_gt())
    }
}

// Homogeneous Bernstein coordinates enclose the state at an algebraic
// root without rounding away correlations such as KCL across a cut. On
// [lo, hi] each polynomial is a convex combination of its coefficients.
fn bernstein(poly: &[Q], degree: usize, lo: &Q, hi: &Q) -> Row {
    let (coefficients, denominator) = integer_coordinates(&poly[..poly.len().min(degree + 1)]);
    let (ends, endpoint_denominator) = integer_coordinates(&[lo.clone(), hi.clone()]);
    let (b, scale) = bernstein_integers(coefficients, degree, &ends, &endpoint_denominator);
    let denominator = denominator * scale;
    b.into_iter()
        .map(|value| Q::new(value, denominator.clone()))
        .collect()
}

fn bernstein_integers(
    mut coefficients: Vec<BigInt>,
    degree: usize,
    ends: &[BigInt],
    endpoint_denominator: &BigInt,
) -> (Vec<BigInt>, BigInt) {
    coefficients.resize(degree + 1, BigInt::zero());
    let mut scale = BigInt::one();
    let mut b = vec![coefficients.pop().unwrap()];
    for j in (0..degree).rev() {
        let d = b.len();
        // At order d the common denominator is the input denominator
        // times endpoint_denominator^d * d!. The two products of each
        // Horner stage are therefore integral at this scale.
        scale *= endpoint_denominator * d;
        let c = &coefficients[j] * &scale;
        let mut next = vec![c; d + 1];
        for (i, v) in b.iter().enumerate() {
            next[i] += v * &ends[0] * (d - i);
            next[i + 1] += v * &ends[1] * (i + 1);
        }
        b = next;
    }
    (b, scale)
}

fn homogeneous_controls(
    det: &Row,
    outputs: &[Row],
    degree: usize,
    lo: &Q,
    hi: &Q,
    positive: bool,
) -> Option<Vec<HomogeneousPoint>> {
    // The polynomial denominator and the Bernstein scale cancel in every
    // column, leaving one integer weight for each vertex.
    let coefficients = det
        .iter()
        .chain(outputs.iter().flatten())
        .cloned()
        .collect::<Row>();
    let (integers, _) = integer_coordinates(&coefficients);
    let (ends, scale) = integer_coordinates(&[lo.clone(), hi.clone()]);
    let mut start = det.len();
    let weights = bernstein_integers(integers[..start].to_vec(), degree, &ends, &scale).0;
    if weights
        .iter()
        .any(|w| w.is_zero() || w.is_positive() != positive)
    {
        return None;
    }
    let mut vertices: Vec<_> = weights
        .into_iter()
        .map(|weight| HomogeneousPoint {
            weight: if positive { weight } else { -weight },
            coordinates: Vec::with_capacity(outputs.len()),
        })
        .collect();
    for row in outputs {
        let values = bernstein_integers(
            integers[start..start + row.len()].to_vec(),
            degree,
            &ends,
            &scale,
        )
        .0;
        start += row.len();
        for (vertex, value) in vertices.iter_mut().zip(values) {
            vertex
                .coordinates
                .push(if positive { value } else { -value });
        }
    }
    Some(vertices)
}

// Search the first admissible-to-forbidden cell in time order. Bernstein
// coefficients enclose the polynomial and their differences enclose its
// derivative, even when a whole-step Horner bound loses cancellations.
fn dc_exit_cell(poly: &[Q], end: &Q, work: &mut Work) -> Option<Option<(Q, Q)>> {
    let mut pending = vec![(Q::zero(), end.clone())];
    while let Some((lo, hi)) = pending.pop() {
        let b = bernstein(poly, poly.len().saturating_sub(1), &lo, &hi);
        if b.iter().all(|c| !c.is_negative()) {
            continue;
        }
        if b[0].is_negative() {
            return None;
        }
        if b.last()?.is_negative() && b.windows(2).all(|w| w[0] > w[1]) {
            return Some(Some((lo, hi)));
        }
        if &hi - &lo <= q(ROOT_TIME_TOLERANCE) {
            return None;
        }
        work.interval_subdivisions += 1;
        let mid = (&lo + &hi) / q(2.);
        pending.push((mid.clone(), hi));
        pending.push((lo, mid));
    }
    Some(None)
}

/// Certify a DC trial interval, or give an upper witness for its first exit.
/// The prefix before the witness box is admissible. Inside that box every
/// margin is either nonnegative or strictly decreasing, so a sign bracket
/// cannot skip an earlier forbidden excursion.
pub(in crate::solver) fn dc_prefix(
    ds: &[Device<'_>],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    work: &mut Work,
    cache: &mut PencilCache,
) -> Option<Option<f64>> {
    let model = work.timed(|w| {
        if crate::solver::has_transformer(ds) {
            multitone::single_response(ds, n, origin, w, cache, true)
        } else {
            Response::interpolate(ds, n, origin, w, cache)
        }
    })?;
    if crate::solver::has_transformer(ds)
        && ds.iter().any(|d| {
            d.conducting
                && switch_sign(d).is_some()
                && model.rows.iter().all(|r| margin(d, r).is_zero())
        })
    {
        return None;
    }
    let width = |t| q(t) - q(start);
    let det = &model.det[model.det.iter().position(|v| !v.is_zero())?..];
    let margins: Vec<Row> = ds
        .iter()
        .filter(|d| switch_sign(d).is_some())
        .filter_map(|d| {
            let mut p: Row = model.rows.iter().map(|r| margin(d, r)).collect();
            trim(&mut p);
            // h^k is strictly positive for positive trial lengths.
            let first = p.iter().position(|v| !v.is_zero()).unwrap_or(p.len());
            p.drain(..first);
            if p.iter().all(|c| !c.is_negative()) {
                return None;
            }
            // A nonnegative quadratic can touch zero at a nondyadic
            // length. Certify it directly so subdivision does not stall.
            if let [c, b, a] = &p[..]
                && a.is_positive()
                && q(4.) * a * c >= b * b
            {
                return None;
            }
            Some(p)
        })
        .collect();
    let mut pending = vec![(start, end)];
    while let Some((l, r)) = pending.pop() {
        let (lo, hi) = (width(l), width(r));
        let coefficients = |p: &[Q]| bernstein(p, p.len().saturating_sub(1), &lo, &hi);
        if coefficients(det).iter().all(Signed::is_positive) {
            let mut exit = false;
            let mut ordered = true;
            for p in &margins {
                let b = coefficients(p);
                if b.iter().all(|c| !c.is_negative()) {
                    continue;
                }
                if b[0].is_negative()
                    || !b.last()?.is_negative()
                    || !b.windows(2).all(|w| w[0] > w[1])
                {
                    ordered = false;
                    break;
                }
                exit = true;
            }
            if ordered {
                if exit {
                    return Some(Some(r));
                }
                continue;
            }
        }
        let mid = l + (r - l) * 0.5;
        if r - l <= ROOT_TIME_TOLERANCE || !(l < mid && mid < r) {
            return None;
        }
        pending.push((mid, r));
        pending.push((l, mid));
    }
    Some(None)
}

struct Isolated {
    root: Root,
    exit: usize,
    simultaneous: Vec<usize>,
    controls: Vec<Row>,
    homogeneous: Vec<HomogeneousPoint>,
    phase_controls: Vec<Vec<(f64, Q, Q)>>,
}

pub(super) fn frequencies(ds: &[Device]) -> Vec<f64> {
    let mut frequencies = Vec::new();
    for d in ds {
        if let Kind::Sine(_, f, _) = d.kind
            && !frequencies.contains(&f)
        {
            frequencies.push(f);
        }
    }
    frequencies
}

fn event(
    ds: &[Device<'_>],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    work: &mut Work,
    cache: &mut PencilCache,
) -> Option<Isolated> {
    let frequencies = frequencies(ds);
    if super::phased(ds)
        || frequencies.len() > 1
        || (!frequencies.is_empty() && crate::solver::dependent::Reduction::sine_loop(ds, n))
    {
        return multitone::event(ds, n, start, end, origin, work, frequencies);
    }
    let model = Response::interpolate(ds, n, origin, work, cache)?;
    recover_event(
        ds,
        n,
        start,
        end,
        frequencies.first().copied(),
        model,
        None,
        work,
    )
}

fn recover_event(
    ds: &[Device<'_>],
    n: usize,
    start: f64,
    end: f64,
    frequency: Option<f64>,
    model: Response,
    reduced_scale: Option<f64>,
    work: &mut Work,
) -> Option<Isolated> {
    let scale = q(reduced_scale.unwrap_or(1.));
    let end = (q(end) - q(start)) / &scale;
    let rank = model.det.iter().position(|x| !x.is_zero())?;
    let denominator_positive = if reduced_scale.is_some() {
        let p = model
            .det
            .iter()
            .map(super::super::reflected_coordinates::enclosure)
            .collect::<Option<Vec<_>>>()?;
        super::super::storage_pencil::positive(&p, float(&end).next_up())
    } else {
        bounds(&model.det[rank..], &Q::zero(), &end).0.is_positive()
    };
    if !denominator_positive {
        return None;
    }
    let phase = if let Some(f) = frequency {
        // A singular zero-length pencil can enforce the stored voltage
        // against the source. Its increment must start at the accepted
        // binary64 source value and its quadrature.
        let mut anchor = None;
        if rank > 0 {
            for d in ds {
                if let Kind::Sine(a, w, _) = d.kind
                    && a != 0.
                    && w == f
                {
                    let pair = (
                        q(super::super::sine_voltage(a, f, 0., start)) / q(a),
                        q(a * (TAU * start * f).cos()) / q(a),
                    );
                    if anchor.as_ref().is_some_and(|previous| previous != &pair) {
                        return None;
                    }
                    anchor = Some(pair);
                }
            }
        }
        Some(Phase::new(f, start, &end, anchor))
    } else {
        None
    };
    let form = |f: &dyn Fn(&Row) -> Q| Margin {
        dc: model.rows.iter().map(f).collect(),
        gain: model.sine.iter().map(f).collect(),
    };
    let groups = crate::solver::rectifiers::groups(ds);
    let mut margins: Vec<_> = ds
        .iter()
        .enumerate()
        .filter(|(_, d)| switch_sign(d).is_some())
        .map(|(j, _)| {
            let row = crate::solver::rectifiers::exit_row(ds, &groups, j, n);
            (j, form(&|r| crate::solver::right_limit::dot(&row, r)))
        })
        .collect();
    let cuts = crate::solver::tie_cut::positive_step_cuts(ds, |i| {
        margins
            .iter()
            .any(|(j, m)| *j == i && m.dc.iter().chain(&m.gain).all(Zero::is_zero))
    })?;
    margins.extend(
        cuts.iter()
            .map(|cut| (cut.branch, form(&|r| cut.gradient(|i| &r[i])))),
    );
    let (index, branch, lower, common_upper, first_h, exiting) = if let Some(scale) = reduced_scale
    {
        isolate_reduced(&mut margins, &end, scale)?
    } else {
        let mut first = None;
        let mut first_h = f64::INFINITY;
        let mut exiting = Vec::new();
        let mut common_upper = end.clone();
        for (index, (j, m)) in margins.iter_mut().enumerate() {
            while m.dc.first().is_some_and(Zero::is_zero) && m.gain[0].is_zero() {
                m.dc.remove(0);
                m.gain.remove(0);
            }
            trim(&mut m.dc);
            trim(&mut m.gain);
            let cell = match m.exit(&end, phase.as_ref()) {
                Some(true) => Some((Q::zero(), end.clone())),
                Some(false) => None,
                None if phase.is_none() => dc_exit_cell(&m.dc, &end, work)?,
                None => return None,
            };
            if let Some((lower, upper)) = cell {
                exiting.push(index);
                common_upper = common_upper.min(upper.clone());
                let (mut l, mut r) = (float(&lower), float(&upper));
                let dc: Vec<_> = m.dc.iter().map(float).collect();
                let g: Vec<_> = m.gain.iter().map(float).collect();
                for _ in 0..60 {
                    let h = (l + r) * 0.5;
                    let ev = |v: &[f64]| v.iter().rev().fold(0., |y, a| y * h + a);
                    let v =
                        ev(&dc) + ev(&g) * frequency.map_or(0., |f| (TAU * (start + h) * f).sin());
                    if v > 0. { l = h } else { r = h }
                }
                if r < first_h {
                    first_h = r;
                    first = Some((index, *j, lower));
                }
            }
        }
        let (index, branch, lower) = first?;
        (index, branch, lower, common_upper, first_h, exiting)
    };
    #[cfg(test)]
    if reduced_scale.is_some() {
        shadow::bracket(start, &scale, &lower, &common_upper);
    }
    let m = &margins[index].1;
    let source_root = !m.gain.is_empty();
    if !source_root && phase.is_some() {
        return None;
    }
    // At an AC exit the branch equality fixes the shared source coordinate
    // sin = -dc/gain. At a DC exit use arithmetic modulo the exit polynomial.
    let projection =
        reduced_scale.map(|_| EventProjection::new(&m.dc, model.det.len().max(model.rows.len())));
    let project = |a: Row, b: Row| {
        if source_root {
            let mut out = convolution(&a, &m.gain);
            let sub = convolution(&b, &m.dc);
            out.resize(out.len().max(sub.len()), Q::zero());
            for (x, y) in out.iter_mut().zip(sub) {
                *x -= y;
            }
            trim(&mut out);
            out
        } else if let Some(plan) = &projection {
            plan.apply(&a)
        } else {
            remainder(a, &m.dc)
        }
    };
    let det = project(model.det.clone(), vec![]);
    let outputs: Vec<_> = (0..n)
        .map(|i| {
            project(
                model.rows.iter().map(|r| r[i].clone()).collect(),
                model.sine.iter().map(|r| r[i].clone()).collect(),
            )
        })
        .collect();
    // Round the internal ESR voltage once as well as every node/branch.
    let node = |r: &Row, n: Node| n.map_or_else(Q::zero, |i| r[i].clone());
    let mut rounded = outputs.clone();
    for d in ds.iter().filter(|d| {
        d.storage().is_some_and(|s| s.variable == Variable::Voltage)
            || matches!(d.kind, Kind::Sine(..))
    }) {
        let cap = |r: &Row| node(r, d.p) - node(r, d.n) - q(d.series_resistance) * &r[d.branch()];
        rounded.push(project(
            model.rows.iter().map(cap).collect(),
            model.sine.iter().map(cap).collect(),
        ));
    }
    // A ratio constant on the event polynomial is exact before converting to
    // binary64, including a value exactly halfway between two binary64s.
    let k = det.iter().position(|c| !c.is_zero())?;
    rounded.retain(|p| {
        let c = p.get(k).cloned().unwrap_or_default() / &det[k];
        (0..p.len().max(det.len())).any(|i| {
            p.get(i).cloned().unwrap_or_default() != &c * det.get(i).cloned().unwrap_or_default()
        })
    });
    let admissible: Vec<_> = margins
        .iter()
        .map(|(_, v)| project(v.dc.clone(), v.gain.clone()))
        .collect();
    // Each exit cell proves its own prefix and strict descent. Keep the
    // selected root inside their common upper bound so the sign test below
    // cannot see a later recovery of any competing margin.
    if lower >= common_upper
        || (common_upper < end && m.sign(&common_upper, phase.as_ref())?.is_gt())
    {
        return None;
    }
    let (mut l, mut r) = (lower, common_upper);
    // Narrow from the approximation only after confirming both signs.
    let h = q(first_h);
    let width = &end * q(1e-9);
    let a = (&h - &width).max(l.clone());
    let b = (&h + &width).min(r.clone());
    const MIN_BISECTIONS_BEFORE_ROUNDING: u32 = 24;
    let mut skipped = 0;
    if m.sign(&a, phase.as_ref())?.is_gt() && !m.sign(&b, phase.as_ref())?.is_gt() {
        l = a;
        r = b;
        if let Some((a, b)) = phase
            .as_ref()
            .and_then(|phase| m.trial_cell(&l, &r, phase, MIN_BISECTIONS_BEFORE_ROUNDING))
        {
            l = a;
            r = b;
            skipped = MIN_BISECTIONS_BEFORE_ROUNDING;
        }
    }
    let integer_polynomial = reduced_scale.map(|_| IntegerPolynomial::new(&m.dc));
    let integer_det = reduced_scale.map(|_| IntegerPolynomial::new(&det));
    let integer_rounded = reduced_scale.map(|_| {
        rounded
            .iter()
            .map(|p| IntegerPolynomial::new(p))
            .collect::<Vec<_>>()
    });
    let sign = |u: &Q| {
        integer_polynomial
            .as_ref()
            .map_or_else(|| m.sign(u, phase.as_ref()), |p| Some(p.sign(u)))
    };
    for step in skipped..160 {
        work.rational_bisections += 1;
        let mid = (&l + &r) / q(2.);
        match sign(&mid)? {
            std::cmp::Ordering::Greater => l = mid.clone(),
            std::cmp::Ordering::Less => r = mid.clone(),
            std::cmp::Ordering::Equal => {
                l = mid.clone();
                r = mid.clone();
            }
        }
        // State rounding cells can be much narrower than the time cell.
        // On the reduced path cheaply refine signs before testing all rows.
        let check_rounding = if reduced_scale.is_some() {
            step >= 48 && step % 4 == 0
        } else {
            step >= MIN_BISECTIONS_BEFORE_ROUNDING
        };
        if !check_rounding && l != r {
            continue;
        }
        let denominator_bounds = integer_det.as_ref().map(|p| p.horner(&l, &r));
        let (dl, dr) = denominator_bounds.as_ref().map_or_else(
            || bounds(&det, &l, &r),
            |(a, b, d)| {
                (
                    Q::new_raw(a.clone(), d.clone()),
                    Q::new_raw(b.clone(), d.clone()),
                )
            },
        );
        if dl.is_zero() || dl.signum() != dr.signum() {
            continue;
        }
        // The row time and all quantities below must round from the same
        // isolated root, including an exit coincident with a reserved edge.
        if float(&(q(start) + &l * &scale)) != float(&(q(start) + &r * &scale)) {
            continue;
        }
        let point = |p: &Row| {
            if reduced_scale.is_some() {
                IntegerPolynomial::new(p).bounds(&mid, &mid).0
            } else {
                value(p, &mid)
            }
        };
        let denom = point(&det);
        if reduced_scale.is_none()
            && admissible.iter().any(|p| {
                let (a, b) = bounds(p, &l, &r);
                if denom.is_positive() {
                    a.is_negative()
                } else {
                    b.is_positive()
                }
            })
        {
            continue;
        }
        let rounds = |(a, b): Bounds| {
            let v = [&a / &dl, &a / &dr, &b / &dl, &b / &dr];
            let f = float(&v[0]);
            f.is_finite() && v.iter().all(|x| float(x) == f)
        };
        let rounded_state = if let Some((polys, (a, b, d))) =
            integer_rounded.as_ref().zip(denominator_bounds.as_ref())
        {
            // Convert the exact corner ratios directly. Both integer Horner
            // intervals have positive denominators and neither corner
            // division needs a reduced fraction for binary64 rounding.
            polys.iter().all(|p| {
                let (lo, hi, scale) = p.horner(&l, &r);
                let quotients = [lo * d, hi * d];
                let divisors = [a * &scale, b * scale];
                let round = |v: &num_bigint::BigInt, w: &num_bigint::BigInt| {
                    if w.is_negative() {
                        float(&Q::new_raw(-v, -w))
                    } else {
                        float(&Q::new_raw(v.clone(), w.clone()))
                    }
                };
                let f = round(&quotients[0], &divisors[0]);
                f.is_finite()
                    && round(&quotients[0], &divisors[1]) == f
                    && round(&quotients[1], &divisors[0]) == f
                    && round(&quotients[1], &divisors[1]) == f
            })
        } else {
            rounded.iter().all(|p| rounds(bounds(p, &l, &r)))
        };
        if !rounded_state {
            continue;
        }
        let left: Row = outputs.iter().map(|p| point(p) / &denom).collect();
        if left.iter().any(|v| !float(v).is_finite()) {
            return None;
        }
        let t = q(start) + &mid * &scale;
        let phase = if let Some(f) = frequency {
            let sin = -value(&m.dc, &mid) / value(&m.gain, &mid);
            // The sign of the quadrature must be constant on the bracket.
            // Quarter-turns separate its two signs; avoid libm at an extremum.
            let quadrant = |h: &Q| ((q(start) + h) * q(f) * q(2.) + q(0.5)).floor();
            let half = quadrant(&l);
            if half != quadrant(&r) {
                continue;
            }
            let odd = if let Some((s, c)) = &phase.as_ref()?.anchor {
                let (low, high) = Phase::rotated_bounds(c, &-s, &(&mid * q(f)), 80);
                let spread = q(7.) * q(f) * (&r - &l) * (s.abs() + c.abs());
                if low > spread {
                    false
                } else if high < -spread {
                    true
                } else {
                    continue;
                }
            } else {
                !(&half / q(2.)).is_integer()
            };
            let radius2 = phase
                .as_ref()?
                .anchor
                .as_ref()
                .map_or_else(Q::one, |(s, c)| s * s + c * c);
            let cosine_squared = &radius2 - &sin * &sin;
            let mut c = cosine_squared.to_f64()?.sqrt();
            if !c.is_finite() {
                continue;
            }
            // Rounding the square before the sqrt can miss by one ULP.
            // Choose the candidate with exact squared rounding boundaries.
            let midpoint = |a: f64, b: f64| (q(a) + q(b)) / q(2.);
            let lower = midpoint(c, c.next_down());
            let upper = midpoint(c, c.next_up());
            if c != 0. && cosine_squared < &lower * &lower {
                c = c.next_down()
            } else if cosine_squared > &upper * &upper {
                c = c.next_up()
            }
            let (gl, gr) = bounds(&m.gain, &l, &r);
            if gl.is_zero() || gl.signum() != gr.signum() {
                continue;
            }
            let (a, b) = bounds(&m.dc, &l, &r);
            let ratios = [-&a / &gl, -&a / &gr, -&b / &gl, -&b / &gr];
            let lower = ratios.iter().min()?.clone();
            let upper = ratios.into_iter().max()?;
            let max_s = lower.abs().max(upper.abs());
            let min_s = if lower.signum() == upper.signum() {
                lower.abs().min(upper.abs())
            } else {
                Q::zero()
            };
            let lower_mid = (q(c) + q(c.next_down())) / q(2.);
            let upper_mid = (q(c) + q(c.next_up())) / q(2.);
            if (c != 0. && &radius2 - &max_s * &max_s <= &lower_mid * &lower_mid)
                || &radius2 - &min_s * &min_s >= &upper_mid * &upper_mid
            {
                continue;
            }
            Some((f, sin, if odd { -c } else { c }))
        } else {
            None
        };
        let (a, b) = (q(start) + &l * &scale, q(start) + &r * &scale);
        let (mut lo, mut hi) = (float(&a), float(&b));
        if q(lo) > a {
            lo = lo.next_down()
        }
        if q(hi) < b {
            hi = hi.next_up()
        }
        let root = Root {
            lo,
            hi,
            display_time: float(&t),
            elapsed: mid * &scale,
            relative_start: None,
            sources: vec![],
            left,
            branches: vec![],
            arrival_changes: vec![],
            phase,
            position: None,
            tones: vec![],
            right: vec![],
            sharing: vec![],
            slopes: vec![],
            winding_slopes: vec![],
        };
        let mut controls = Vec::new();
        let mut homogeneous = Vec::new();
        if l != r && !rounded.is_empty() {
            let degree = outputs.iter().map(Vec::len).chain([det.len()]).max()? - 1;
            if reduced_scale.is_some() {
                let Some(vertices) =
                    homogeneous_controls(&det, &outputs, degree, &l, &r, denom.is_positive())
                else {
                    continue;
                };
                homogeneous = vertices;
            } else {
                let weights = bernstein(&det, degree, &l, &r);
                if weights.iter().any(|w| w.signum() != denom.signum()) {
                    continue;
                }
                let homogeneous: Vec<_> = outputs
                    .iter()
                    .map(|p| bernstein(p, degree, &l, &r))
                    .collect();
                for (i, w) in weights.iter().enumerate() {
                    let state: Row = homogeneous.iter().map(|b| &b[i] / w).collect();
                    if state != root.left && controls.last() != Some(&state) {
                        controls.push(state);
                    }
                }
            }
        }
        return Some(Isolated {
            root,
            exit: branch,
            // In DC, a zero polynomial remainder proves equality at
            // the same root, including at every Bernstein control state.
            simultaneous: exiting
                .into_iter()
                .filter(|&i| frequency.is_none() && i != index && admissible[i].is_empty())
                .map(|i| margins[i].0)
                .collect(),
            controls,
            homogeneous,
            phase_controls: vec![],
        });
    }
    None
}

// The secant proposes a cell. A derivative enclosure proves transverse
// descent in the cell after a certified prefix. Every margin must stay positive
// through the bracket or be proved to vanish at exactly the same root.
fn isolate_reduced(
    margins: &mut [(usize, Margin)],
    end: &Q,
    scale: f64,
) -> Option<(usize, usize, Q, Q, f64, Vec<usize>)> {
    use crate::solver::{
        constitutive::Scalar, cutsets::bounds::Bound, reflected_coordinates::enclosure,
        storage_pencil::positive,
    };
    let enclose = |p: &[Q]| p.iter().map(enclosure).collect::<Option<Vec<_>>>();
    let end_box = enclosure(end)?;
    let eval = |p: &[Bound], u: Bound| p.iter().rev().fold(Bound::default(), |v, &c| v * u + c);
    let descending = |p: &Row, lo, hi| {
        let Some(d) = enclose(&derivative(p)) else {
            return false;
        };
        let bound = eval(&d, Bound { value: hi, lo, hi });
        bound.finite() && bound.hi < 0.
    };
    let mut polys = Vec::new();
    let mut first = None;
    for (i, (_, m)) in margins.iter_mut().enumerate() {
        trim(&mut m.dc);
        let k = m.dc.iter().position(|c| !c.is_zero())?;
        m.dc.drain(..k);
        let p = enclose(&m.dc)?;
        let terminal = eval(&p, end_box);
        if terminal.finite() && terminal.hi < 0. && p[0].lo > 0. {
            let (mut lo, mut hi) = (0., end_box.lo);
            let (mut a, mut b) = (p[0].value, terminal.value);
            for _ in 0..48 {
                let t = super::next_probe(lo, hi, a, b);
                if t <= lo || t >= hi {
                    break;
                }
                let y = eval(&p, Bound::raw(t)).value;
                if y > 0. {
                    (lo, a) = (t, y);
                } else {
                    (hi, b) = (t, y);
                }
                if (hi - lo) * scale < ROOT_TIME_TOLERANCE / 8. {
                    break;
                }
            }
            let h = lo + (hi - lo) * 0.5;
            if first.is_none_or(|(_, prior)| h < prior) {
                first = Some((i, h));
            }
        }
        polys.push(p);
    }
    let (i, h) = first?;
    let radius = ROOT_TIME_TOLERANCE / (4. * scale);
    let (a, b) = (h - radius, h + radius);
    let signs = |p: &[Bound]| {
        let before = eval(p, Bound::raw(a));
        let after = eval(p, Bound::raw(b));
        before.finite() && after.finite() && before.lo > 0. && after.hi < 0.
    };
    if !(a > 0.
        && b < end_box.lo
        && (Bound::raw(b) + -Bound::raw(a)).hi * scale <= ROOT_TIME_TOLERANCE
        && signs(&polys[i])
        && positive(&polys[i], a)
        && descending(&margins[i].1.dc, a, b))
    {
        return None;
    }
    let mut simultaneous = vec![i];
    for (j, p) in polys.iter().enumerate().filter(|(j, _)| *j != i) {
        if positive(p, b) {
            continue;
        }
        if !(signs(p)
            && positive(p, a)
            && descending(&margins[j].1.dc, a, b)
            && remainder(margins[j].1.dc.clone(), &margins[i].1.dc).is_empty())
        {
            return None;
        }
        simultaneous.push(j);
    }
    Some((i, margins[i].0, q(a), q(b), h, simultaneous))
}

pub(in crate::solver) fn reduced_transformer_event(
    ds: &[Device<'_>],
    n: usize,
    start: f64,
    end: f64,
    solver: &mut TrapezoidalInstant,
    work: &mut CommutationWork,
    storage: &mut crate::solver::storage_pencil::Cache,
) -> Option<Root> {
    let isolated = work.root_search.timed(|w| {
        let (scale, det, rows) = storage.root_response(ds, n, Sample::step(end, start))?;
        let model = Response {
            det,
            rows,
            sine: Vec::new(),
        };
        let root = recover_event(ds, n, start, end, None, model, Some(scale), w)?;
        (!same_clock_time(root.root.lo, start) && !same_clock_time(root.root.hi, end))
            .then_some(root)
    })?;
    work.root_reconstructions += 1;
    let root = certify_restart(ds, n, solver, work, isolated, true)?;
    #[cfg(test)]
    shadow::compare(ds, n, start, end, &root);
    work.reduced_roots += 1;
    Some(root)
}

pub(in crate::solver) fn trapezoidal_event(
    ds: &[Device<'_>],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    solver: &mut TrapezoidalInstant,
    work: &mut CommutationWork,
    cache: &mut PencilCache,
    trials: &mut RootCache,
) -> Option<Root> {
    let attempt = work
        .root_search
        .timed(|w| trials.isolate(ds, n, start, end, origin, w));
    let reason = match attempt {
        Ok(None) => return None,
        Ok(Some(isolated)) => {
            work.root_reconstructions += 1;
            if let Some(root) = certify_restart(ds, n, solver, work, isolated, false) {
                work.reduced_roots += 1;
                return Some(root);
            }
            audit::RootDelegation::Restart
        }
        Err(reason) => {
            work.root_reconstructions += u64::from(reason == audit::RootDelegation::Recovery);
            reason
        }
    };
    *work.root_delegations.entry(reason).or_default() += 1;
    let isolated = work
        .root_search
        .timed(|w| event(ds, n, start, end, origin, w, cache))?;
    certify_restart(ds, n, solver, work, isolated, false)
}

fn certify_restart(
    ds: &[Device<'_>],
    n: usize,
    solver: &mut TrapezoidalInstant,
    work: &mut CommutationWork,
    isolated: Isolated,
    allow_hull: bool,
) -> Option<Root> {
    let Isolated {
        root,
        exit,
        simultaneous,
        controls,
        homogeneous,
        phase_controls,
    } = isolated;
    let mut mode = ds.to_vec();
    mode[exit].conducting = !mode[exit].conducting;
    for &branch in &simultaneous {
        mode[branch].conducting = !mode[branch].conducting;
    }
    // The projected rows preserve the event equality at every control
    // state and at the representative. Keep those coordinates together
    // through the right limit and remainder. Rounding the source and
    // storage separately can turn exact contact into a strict margin.
    let at = root.display_time;
    if !simultaneous.is_empty() {
        // A simultaneous exit can also release other voltage constraints.
        // Use a short frozen trial to suggest labels, then certify the
        // representative and all controls at h=0 with the usual solver.
        let mut probe = mode.clone();
        let sample = Sample {
            h: ROOT_TIME_TOLERANCE,
            ..Sample::step(at, at)
        };
        for _ in 0..4 {
            let Some(values) = trial_from(&probe, n, sample, Some(&root)) else {
                break;
            };
            let mut changed = false;
            for d in probe.iter_mut().filter(|d| switch_sign(d).is_some()) {
                if margin(d, &values).is_negative() {
                    d.conducting = !d.conducting;
                    changed = true;
                }
            }
            if !changed {
                mode = probe;
                break;
            }
        }
    }
    if allow_hull
        && super::super::has_transformer(ds)
        && root.phase.is_none()
        && root.tones.is_empty()
        && phase_controls.is_empty()
        && root.relative_start.is_none()
        && let Some(solution) = solver.restart_hull(
            &mode,
            n,
            Sample::step(at, at),
            &root,
            &homogeneous,
            &mut work.event_limit,
        )
    {
        #[cfg(test)]
        shadow::compare_controls(&mode, n, &root, &homogeneous, &solution);
        return Some(finish_restart(root, ds, &mode, solution));
    }
    let solution = solver
        .restart(
            &mut mode,
            n,
            Sample::step(at, at),
            Some(&root),
            &mut work.event_limit,
        )
        .ok()?;
    if root.relative_start.is_some()
        && mode
            .iter()
            .zip(ds)
            .filter(|(r, l)| r.conducting != l.conducting)
            .count()
            != 1
    {
        return None;
    }
    if root.relative_start.is_some()
        && mode
            .iter()
            .zip(ds)
            .any(|(r, l)| r.conducting != l.conducting && !margin(l, &root.left).is_zero())
    {
        return None;
    }
    // For a fixed label set the instantaneous equalities and derivative
    // sequence are linear in the initial coordinates. Feasibility (including
    // a first nonzero margin in that sequence) is convex. Certify the same
    // labels on the enclosing control states before using the representative
    // to evaluate the right limit. A change of sign goes to the unresolved
    // interval procedure rather than treating a rational midpoint as a root.
    let within_roundoff =
        |a: f64, b: f64| (a - b).abs() <= 128. * f64::EPSILON * a.abs().max(b.abs()).max(1.);
    let mut controls = controls;
    for point in homogeneous {
        let left = point.into_row();
        if left != root.left && controls.last() != Some(&left) {
            controls.push(left);
        }
    }
    for (index, left) in controls.into_iter().enumerate() {
        let mut vertex = root.clone();
        vertex.left = left;
        if let Some(tones) = phase_controls.get(index) {
            vertex.tones.clone_from(tones);
        }
        if let Some((f, sine, _)) = &mut vertex.phase {
            let source = ds
                .iter()
                .find(|d| matches!(d.kind, Kind::Sine(a, w, _) if a!=0. && w==*f))?;
            let Kind::Sine(amplitude, _, _) = source.kind else {
                unreachable!()
            };
            *sine = (voltage(source, &vertex.left)
                - q(source.series_resistance) * &vertex.left[source.branch()])
                / q(amplitude);
        }
        let mut candidate = mode.clone();
        let limit = solver
            .restart(
                &mut candidate,
                n,
                Sample::step(at, at),
                Some(&vertex),
                &mut work.event_limit,
            )
            .ok()?;
        if candidate
            .iter()
            .zip(&mode)
            .any(|(a, b)| a.conducting != b.conducting)
            || !limit
                .values
                .iter()
                .chain(&limit.slopes)
                .zip(solution.values.iter().chain(&solution.slopes))
                .all(|(&a, &b)| within_roundoff(a, b))
        {
            return None;
        }
    }
    Some(finish_restart(root, ds, &mode, solution))
}

fn finish_restart(
    mut root: Root,
    ds: &[Device],
    mode: &[Device],
    solution: crate::solver::right_limit::instant::Solution,
) -> Root {
    root.branches = ds
        .iter()
        .zip(mode)
        .enumerate()
        .filter_map(|(i, (l, r))| (l.conducting != r.conducting).then_some(i))
        .collect();
    root.right = solution.values;
    root.sharing = solution.sharing;
    root.slopes = solution.slopes;
    root.winding_slopes = solution.winding_slopes;
    root
}

#[cfg(test)]
mod shadow {
    use super::*;
    use crate::{
        circuit::Document,
        solver::{IntegrationMethod, simulate_for_method},
    };
    use std::cell::Cell;

    thread_local! {
        static BRACKET: Cell<Option<(Q, Q)>> = const { Cell::new(None) };
        static COMPARED: Cell<Option<u64>> = const { Cell::new(None) };
        static HULL: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn bracket(start: f64, scale: &Q, lower: &Q, upper: &Q) {
        if COMPARED.get().is_some() {
            BRACKET.set(Some((q(start) + scale * lower, q(start) + scale * upper)));
        }
    }

    pub(super) fn compare_controls(
        ds: &[Device],
        n: usize,
        root: &Root,
        controls: &[HomogeneousPoint],
        solution: &crate::solver::right_limit::instant::Solution,
    ) {
        if COMPARED.get().is_none() {
            return;
        }
        HULL.set(HULL.get() + 1);
        let mut cache = crate::solver::right_limit::Cache::default();
        let sample = Sample::step(root.display_time, root.display_time);
        let mut mode = ds.to_vec();
        let mut vertex = root.clone();
        for p in controls {
            vertex.left = p
                .coordinates
                .iter()
                .map(|v| Q::new(v.clone(), p.weight.clone()))
                .collect();
            mode.clone_from_slice(ds);
            let limit = crate::solver::right_limit::instant::exact_solution(
                &mut mode,
                n,
                sample,
                Some(&vertex),
                &mut 0,
                &[],
                Some(&mut cache),
            )
            .expect("exact restart at the same Bernstein control point");
            assert!(
                mode.iter()
                    .zip(ds)
                    .all(|(a, b)| a.conducting == b.conducting)
            );
            assert!(limit.sharing.is_empty());
            assert!(
                limit
                    .values
                    .iter()
                    .chain(&limit.slopes)
                    .zip(solution.values.iter().chain(&solution.slopes))
                    .all(|(&a, &b)| (a - b).abs()
                        <= 128. * f64::EPSILON * a.abs().max(b.abs()).max(1.))
            );
        }
    }

    pub(super) fn compare(ds: &[Device], n: usize, start: f64, end: f64, reduced: &Root) {
        let Some(count) = COMPARED.get() else { return };
        let (lo, hi) = BRACKET.take().unwrap();
        let mut work = CommutationWork::default();
        let exact = event(
            ds,
            n,
            start,
            end,
            None,
            &mut work.root_search,
            &mut PencilCache::default(),
        )
        .expect("exact first exit from the same left history");
        let exact = certify_restart(
            ds,
            n,
            &mut TrapezoidalInstant::default(),
            &mut work,
            exact,
            false,
        )
        .expect("exact restart including all Bernstein controls");
        assert!(lo <= q(exact.lo) && q(exact.hi) <= hi);
        assert!(&hi - &lo <= q(ROOT_TIME_TOLERANCE));
        assert!((reduced.elapsed_since(None) - exact.elapsed_since(None)).abs() <= 0.5e-12);
        assert_eq!(reduced.branches, exact.branches);
        COMPARED.set(Some(count + 1));
    }

    #[test]
    fn esr_first_brackets_and_right_modes_match_exact_shadow() {
        let mut input: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../../docs/reviews/plecs/cllc-esr.litzsim"
        ))
        .unwrap();
        input["simulation"]["timeStep_s"] = serde_json::json!(20e-9);
        input["simulation"]["stopTime_s"] = serde_json::json!(20e-6);
        let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        COMPARED.set(Some(0));
        let (_, _, _, audit) =
            simulate_for_method(&doc, IntegrationMethod::Trapezoidal, true, |_| false).unwrap();
        assert_eq!(COMPARED.take(), Some(8));
        assert_eq!(HULL.take(), 8);
        let audit = audit.unwrap().commutation;
        assert_eq!(audit.natural_events, 8);
        assert_eq!(audit.reduced_roots, 8);
        assert!(audit.work.root_delegations.is_empty());
        assert_eq!(audit.work.root_search.exact_solves, 0);
    }
}
