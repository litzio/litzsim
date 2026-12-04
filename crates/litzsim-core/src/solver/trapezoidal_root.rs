//! A frozen mode has a rational response to DC and to each source excitation
//! as a function of interval length. After multiplying each inductive row by h, every storage row is
//! affine. Cramer's rule bounds each polynomial degree by the storage count.
use super::*;
use crate::solver::right_limit::instant::TrapezoidalInstant;
use crate::solver::{
    ROOT_TIME_TOLERANCE, audit,
    cutsets::{Cuts, winding},
    reduced,
};
#[path = "multitone.rs"]
mod multitone;
pub(in crate::solver) use multitone::PencilCache;
pub(in crate::solver) use multitone::{
    common_endpoint, keeps_multitone_interval, locked_witnesses,
};

fn value(p: &[Q], x: &Q) -> Q {
    p.iter().rev().fold(Q::zero(), |y, a| y * x + a)
}

fn trim(p: &mut Row) {
    while p.last().is_some_and(Zero::is_zero) {
        p.pop();
    }
}

// Rational interval Horner evaluation for 0 <= lo <= hi.
fn bounds(p: &[Q], lo: &Q, hi: &Q) -> (Q, Q) {
    let (mut l, mut u) = (Q::zero(), Q::zero());
    for a in p.iter().rev() {
        l = &l * if l.is_negative() { hi } else { lo } + a;
        u = &u * if u.is_negative() { lo } else { hi } + a;
    }
    (l, u)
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
        multitone::single_response(ds, n, origin, work, cache)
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
    for (j, x) in a.iter().enumerate() {
        for (k, y) in b.iter().enumerate() {
            out[j + k] += x * y;
        }
    }
    out
}

fn sine_cmp(turns: &Q, target: &Q) -> std::cmp::Ordering {
    let t = turns - turns.floor();
    if t <= q(0.25) {
        half_wave_cmp(&t, target)
    } else if t < q(0.75) {
        half_wave_cmp(&(q(0.5) - t), target)
    } else {
        half_wave_cmp(&(t - Q::one()), target)
    }
}

fn sine_bounds(turns: &Q) -> Bounds {
    // A libm estimate only seeds the bounds. The dyadic half-angle
    // comparison verifies both ends against the actual phase.
    let angle = float(&(turns - turns.floor())) * TAU;
    let estimate = q(angle.sin());
    let mut width = q(1e-14);
    loop {
        let (l, r) = (&estimate - &width, &estimate + &width);
        if !sine_cmp(turns, &l).is_lt() && !sine_cmp(turns, &r).is_gt() {
            return (l, r);
        }
        width *= q(2.);
    }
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
            (spread(sine_bounds(&t)), spread(sine_bounds(&(t + q(0.25)))))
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
    let mut b = vec![poly.get(degree).cloned().unwrap_or_default()];
    for j in (0..degree).rev() {
        let d = b.len();
        let c = poly.get(j).cloned().unwrap_or_default();
        let mut next = vec![c; d + 1];
        for (i, v) in b.iter().enumerate() {
            next[i] += v * lo * q((d - i) as f64) / q(d as f64);
            next[i + 1] += v * hi * q((i + 1) as f64) / q(d as f64);
        }
        b = next;
    }
    b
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
    let model = work.timed(|w| Response::interpolate(ds, n, origin, w, cache))?;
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
    controls: Vec<Row>,
    phase_controls: Vec<Vec<(f64, Q, Q)>>,
}

fn frequencies(ds: &[Device]) -> Vec<f64> {
    let mut frequencies = Vec::new();
    for d in ds {
        if let Kind::Sine(a, f) = d.kind
            && a != 0.
            && f != 0.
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
    if frequencies.len() > 1
        || (!frequencies.is_empty() && crate::solver::dependent::Reduction::sine_loop(ds, n))
    {
        return multitone::event(ds, n, start, end, origin, work, frequencies);
    }
    let frequency = frequencies.first().copied();
    let end = q(end) - q(start);

    let model = Response::interpolate(ds, n, origin, work, cache)?;
    let rank = model.det.iter().position(|x| !x.is_zero())?;
    if !bounds(&model.det[rank..], &Q::zero(), &end).0.is_positive() {
        return None;
    }
    let phase = if let Some(f) = frequency {
        // A singular zero-length pencil can enforce the stored voltage
        // against the source. Its increment must start at the accepted
        // binary64 source value and its quadrature.
        let mut anchor = None;
        if rank > 0 {
            for d in ds {
                if let Kind::Sine(a, w) = d.kind
                    && a != 0.
                    && w == f
                {
                    let pair = (
                        q(super::super::sine_voltage(a, f, start)) / q(a),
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
    let mut margins = Vec::new();
    let mut first = None;
    let mut first_h = f64::INFINITY;
    for (j, d) in ds
        .iter()
        .enumerate()
        .filter(|(_, d)| switch_sign(d).is_some())
    {
        let mut m = Margin {
            dc: model.rows.iter().map(|r| margin(d, r)).collect(),
            gain: model.sine.iter().map(|r| margin(d, r)).collect(),
        };
        while m.dc.first().is_some_and(Zero::is_zero) && m.gain[0].is_zero() {
            m.dc.remove(0);
            m.gain.remove(0);
        }
        trim(&mut m.dc);
        trim(&mut m.gain);
        if m.exit(&end, phase.as_ref())? {
            let (mut l, mut r) = (0., float(&end));
            let dc: Vec<_> = m.dc.iter().map(float).collect();
            let g: Vec<_> = m.gain.iter().map(float).collect();
            for _ in 0..60 {
                let h = (l + r) * 0.5;
                let ev = |v: &[f64]| v.iter().rev().fold(0., |y, a| y * h + a);
                let v = ev(&dc) + ev(&g) * frequency.map_or(0., |f| (TAU * (start + h) * f).sin());
                if v > 0. { l = h } else { r = h }
            }
            if r < first_h {
                first_h = r;
                first = Some((margins.len(), j));
            }
        }
        margins.push(m);
    }
    let (index, branch) = first?;
    let m = &margins[index];
    let source_root = !m.gain.is_empty();
    if !source_root && phase.is_some() {
        return None;
    }
    // At an AC exit the branch equality fixes the shared source coordinate
    // sin = -dc/gain. At a DC exit use arithmetic modulo the exit polynomial.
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
        .map(|v| project(v.dc.clone(), v.gain.clone()))
        .collect();
    let (mut l, mut r) = (Q::zero(), end.clone());
    // Narrow from the approximation only after confirming both signs.
    let h = q(first_h);
    let width = &end * q(1e-9);
    let a = (&h - &width).max(l.clone());
    let b = (&h + &width).min(r.clone());
    if m.sign(&a, phase.as_ref())?.is_gt() && !m.sign(&b, phase.as_ref())?.is_gt() {
        l = a;
        r = b;
    }
    for step in 0..160 {
        work.rational_bisections += 1;
        let mid = (&l + &r) / q(2.);
        match m.sign(&mid, phase.as_ref())? {
            std::cmp::Ordering::Greater => l = mid.clone(),
            std::cmp::Ordering::Less => r = mid.clone(),
            std::cmp::Ordering::Equal => {
                l = mid.clone();
                r = mid.clone();
            }
        }
        if step < 24 && l != r {
            continue;
        }
        let (dl, dr) = bounds(&det, &l, &r);
        if dl.is_zero() || dl.signum() != dr.signum() {
            continue;
        }
        // The row time and all quantities below must round from the same
        // isolated root, including an exit coincident with a reserved edge.
        if float(&(q(start) + &l)) != float(&(q(start) + &r)) {
            continue;
        }
        let denom = value(&det, &mid);
        if admissible.iter().any(|p| {
            let (a, b) = bounds(p, &l, &r);
            if denom.is_positive() {
                a.is_negative()
            } else {
                b.is_positive()
            }
        }) {
            continue;
        }
        let rounds = |p: &Row| {
            let (a, b) = bounds(p, &l, &r);
            let v = [&a / &dl, &a / &dr, &b / &dl, &b / &dr];
            let f = float(&v[0]);
            f.is_finite() && v.iter().all(|x| float(x) == f)
        };
        if !rounded.iter().all(rounds) {
            continue;
        }
        let left: Row = outputs.iter().map(|p| value(p, &mid) / &denom).collect();
        if left.iter().any(|v| !float(v).is_finite()) {
            return None;
        }
        let t = q(start) + &mid;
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
        let (a, b) = (q(start) + &l, q(start) + &r);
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
            elapsed: mid,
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
        if l != r && !rounded.is_empty() {
            let degree = outputs.iter().map(Vec::len).chain([det.len()]).max()? - 1;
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
        return Some(Isolated {
            root,
            exit: branch,
            controls,
            phase_controls: vec![],
        });
    }
    None
}

// Restore the exact event equality in the original mode at one certified
// elapsed time. The displaced winding equation is still an acceptance row.
fn relative_cut(
    ds: &[Device<'_>],
    n: usize,
    start: f64,
    end: f64,
    trials: &mut reduced::Cache,
    work: &mut Work,
) -> Option<Isolated> {
    if ds.iter().any(|d| matches!(d.kind, Kind::Sine(..))) {
        return None;
    }
    let mut windings = ds.iter().filter(|d| winding(d));
    let winding = windings.next()?;
    if windings.next().is_some() {
        return None;
    }
    let (exit, h, l, r) = trials.crossing(ds, n, start, end, work)?;
    let mut opened = ds.to_vec();
    opened[exit].conducting = false;
    if !Cuts::build(&opened, n).adds_constraint(Cuts::build(ds, n)) {
        return None;
    }
    let start_q = q(start);
    let tau = q(h);
    let time = float(&(&start_q + &tau));
    if same_clock_time(time, start) || same_clock_time(time, end) {
        return None;
    }
    let (lo, hi) = (
        float(&(&start_q + q(l))).next_down(),
        float(&(&start_q + q(r))).next_up(),
    );
    if same_clock_time(hi, end) || (hi - lo).next_up() > ROOT_TIME_TOLERANCE {
        return None;
    }
    let sample = Sample {
        h,
        ..Sample::step(time, start)
    };
    let mut original = rows(ds, n, sample);
    let certificate = audit::ExactRows::new(&original, &[Q::one()], n);
    original[winding.branch()].fill(Q::zero());
    original[winding.branch()][ds[exit].branch()] = Q::one();
    work.exact_solves += 1;
    let left = solve(original)?;
    let values: Vec<_> = left.iter().map(float).collect();
    if !margin(&ds[exit], &left).is_zero()
        || ds
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some())
            .any(|(i, d)| i != exit && !margin(d, &left).is_positive())
        || certificate.uncertified_row(&values).is_some()
    {
        return None;
    }
    Some(Isolated {
        root: Root {
            lo,
            hi,
            display_time: time,
            elapsed: tau,
            relative_start: Some(start),
            left,
            sources: vec![],
            phase: None,
            position: None,
            tones: vec![],
            right: vec![],
            sharing: vec![],
            branches: vec![],
            arrival_changes: vec![],
            slopes: vec![],
            winding_slopes: vec![],
        },
        exit,
        controls: vec![],
        phase_controls: vec![],
    })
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
    trials: &mut reduced::Cache,
) -> Option<Root> {
    if origin.is_none() {
        let before = work.root_search.exact_solves;
        let isolated = work
            .root_search
            .timed(|w| relative_cut(ds, n, start, end, trials, w));
        work.root_reconstructions += work.root_search.exact_solves - before;
        if let Some(isolated) = isolated
            && let Some(root) = certify_restart(ds, n, solver, work, isolated)
        {
            work.reduced_roots += 1;
            return Some(root);
        }
    }
    let isolated = work
        .root_search
        .timed(|w| event(ds, n, start, end, origin, w, cache))?;
    certify_restart(ds, n, solver, work, isolated)
}

fn certify_restart(
    ds: &[Device<'_>],
    n: usize,
    solver: &mut TrapezoidalInstant,
    work: &mut CommutationWork,
    isolated: Isolated,
) -> Option<Root> {
    let Isolated {
        mut root,
        exit,
        controls,
        phase_controls,
    } = isolated;
    let mut mode = ds.to_vec();
    mode[exit].conducting = !mode[exit].conducting;
    // The projected rows preserve the event equality at every control
    // state and at the representative. Keep those coordinates together
    // through the right limit and remainder. Rounding the source and
    // storage separately can turn exact contact into a strict margin.
    let at = root.display_time;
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
            .enumerate()
            .any(|(i, (r, l))| (r.conducting != l.conducting) != (i == exit))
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
    for (index, left) in controls.into_iter().enumerate() {
        let mut vertex = root.clone();
        vertex.left = left;
        if let Some(tones) = phase_controls.get(index) {
            vertex.tones.clone_from(tones);
        }
        if let Some((f, sine, _)) = &mut vertex.phase {
            let source = ds
                .iter()
                .find(|d| matches!(d.kind, Kind::Sine(a,w) if a!=0. && w==*f))?;
            let Kind::Sine(amplitude, _) = source.kind else {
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
    root.branches = ds
        .iter()
        .zip(&mode)
        .enumerate()
        .filter_map(|(i, (l, r))| (l.conducting != r.conducting).then_some(i))
        .collect();
    root.right = solution.values;
    root.sharing = solution.sharing;
    root.slopes = solution.slopes;
    root.winding_slopes = solution.winding_slopes;
    Some(root)
}
