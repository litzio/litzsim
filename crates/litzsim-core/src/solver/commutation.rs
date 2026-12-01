//! Natural exits of a frozen rectifier mode. Trial assembly never runs the
//! active-set iteration or accepts a storage history.
use super::constitutive::{Dynamics, assemble_exact};
use super::right_limit::{Row, insert, rectifier_margin as margin};
use super::{Device, Kind, Node, Sample, Variable, same_clock_time, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::f64::consts::TAU;

fn q(v: f64) -> Q {
    Q::from_float(v).expect("finite circuit data")
}
fn float(v: &Q) -> f64 {
    v.to_f64().expect("rational to binary64")
}
fn voltage(d: &Device<'_>, x: &Row) -> Q {
    let at = |n: Node| n.map_or_else(Q::zero, |j| x[j].clone());
    at(d.p) - at(d.n)
}
pub(super) fn next_probe(left: f64, right: f64, before: f64, after: f64) -> f64 {
    let fraction = before / (before - after);
    if (0.125..=0.875).contains(&fraction) {
        left + (right - left) * fraction
    } else {
        left + (right - left) * 0.5
    }
}

fn rows(devices: &[Device<'_>], n: usize, sample: Sample) -> Vec<Row> {
    let mut m = vec![vec![Q::zero(); n + 1]; n];
    assemble_exact(&mut m, devices, sample, &Dynamics::new(devices, n, sample));
    m
}

fn solve(m: Vec<Row>) -> Option<Row> {
    let n = m.len();
    let mut basis = vec![None; n + 1];
    for row in m {
        insert(&mut basis, row);
    }
    if basis[n].is_some() {
        return None;
    }
    // Fix free translations/circulations at the minimum-norm representative.
    // The null directions come from the frozen equality rows; do not reject
    // a trial simply because one of its diode inequalities has become false.
    let mut gauges = Vec::new();
    for j in 0..n {
        if basis[j].is_none() {
            let mut direction = vec![Q::zero(); n + 1];
            direction[j] = Q::one();
            for (i, row) in basis[..n].iter().enumerate() {
                if let Some(row) = row {
                    direction[i] = -&row[j];
                }
            }
            gauges.push(direction);
        }
    }
    for row in gauges {
        insert(&mut basis, row);
    }
    basis[..n]
        .iter()
        .map(|r| r.as_ref().map(|r| -&r[n]))
        .collect()
}

enum Coordinate {
    Elapsed,
    Sine(f64),
}
struct Expansion {
    coordinate: Coordinate,
    base: Row,
    gain: Row,
}

// Keep the fixed matrix and split its RHS into independent excitations.
// For storage, multiply each inductive BE row by h. The resulting pencil
// is linear in h. An affine solution is certified by substitution: its
// quadratic coefficient must vanish in every storage row.
fn expansion(devices: &[Device<'_>], n: usize) -> Option<Expansion> {
    let mut frequency = None;
    for d in devices {
        if let Kind::Sine(a, f) = d.kind
            && a != 0.0
            && f != 0.0
        {
            if frequency.replace(f).is_some_and(|old| old != f) {
                return None;
            }
        }
    }
    let anchor = Sample {
        time: 0.0,
        ..Sample::step(1.0, 0.0)
    };
    let mut matrix = rows(devices, n, anchor);
    let mut base = solve(matrix.clone())?;
    for row in &mut matrix {
        row[n] = Q::zero();
    }
    for d in devices {
        if let Some(s) = d.storage() {
            if frequency.is_some() {
                return None;
            }
            matrix[d.branch()][n] = match s.variable {
                Variable::Current => voltage(d, &base),
                Variable::Voltage => -&base[d.branch()] / q(s.scale),
            };
        } else if let Kind::Sine(a, f) = d.kind
            && f != 0.0
        {
            matrix[d.branch()][n] = -q(a);
        }
    }
    let gain = solve(matrix)?;
    let coordinate = if let Some(f) = frequency {
        Coordinate::Sine(f)
    } else {
        for d in devices {
            if let Some(s) = d.storage() {
                let certified = match s.variable {
                    Variable::Current => voltage(d, &gain).is_zero(),
                    Variable::Voltage => gain[d.branch()].is_zero(),
                };
                if !certified {
                    return None;
                }
            }
        }
        for (v, g) in base.iter_mut().zip(&gain) {
            *v -= g;
        }
        Coordinate::Elapsed
    };
    Some(Expansion {
        coordinate,
        base,
        gain,
    })
}

pub(super) struct Root {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) branches: Vec<usize>,
    pub(super) left: Row,
    elapsed: Q,
    // Exact shared phase coordinate and its signed cosine at a source event.
    phase: Option<(f64, Q, f64)>,
}

impl Root {
    pub(super) fn display(&self, boundary: f64) -> f64 {
        let middle = self.lo + (self.hi - self.lo) * 0.5;
        if same_clock_time(middle, boundary) {
            boundary
        } else {
            middle
        }
    }
    pub(super) fn storage(&self, d: &Device<'_>) -> Option<Q> {
        let s = d.storage()?;
        Some(match s.variable {
            Variable::Current => self.left[d.branch()].clone(),
            Variable::Voltage => {
                voltage(d, &self.left) - q(d.series_resistance) * &self.left[d.branch()]
            }
        })
    }
    pub(super) fn source(&self, d: &Device<'_>, start: f64) -> Option<(Q, Q)> {
        let Kind::Sine(a, f) = d.kind else {
            return None;
        };
        match &self.phase {
            Some((freq, s, c)) if *freq == f => Some((q(a) * s, q(a) * q(*c))),
            _ => {
                // The one shared interpolation coordinate of a general exit
                // already carries the source RHS in its frozen port row.
                let value =
                    voltage(d, &self.left) - q(d.series_resistance) * &self.left[d.branch()];
                let cycles = (q(start) + &self.elapsed) * q(f);
                let phase = float(&(&cycles - cycles.round())) * TAU;
                Some((value, q(a) * q(phase.cos())))
            }
        }
    }
}

// Compare sin(2*pi*u) to a rational coefficient at a single trial time.
// Binary64 times and frequencies give dyadic turns. Halve the angle from
// a known quadrant using cos(x/2) = +/-sqrt((1+cos(x))/2). Outward integer
// square roots bound the scalar value, including cancellation near zero.
// Only this isolated single-frequency root uses higher precision.
fn half_wave_cmp(u: &Q, target: &Q) -> std::cmp::Ordering {
    use num_bigint::BigInt;
    if target.is_zero() {
        return u.cmp(target);
    }
    // sin(2*pi*u) = cos(pi*(1/2-2*u)), with the latter argument in [0,1].
    let half = q(0.5);
    let mut angle = &half - u * q(2.0);
    let mut negative = Vec::new();
    while !angle.is_zero() && !angle.is_one() && angle != half {
        negative.push(angle > half);
        angle = if angle > half {
            Q::one() - angle
        } else {
            angle
        } * q(2.0);
    }
    let mut bits = 80;
    loop {
        let scale: BigInt = BigInt::one() << bits;
        let mut low = if angle == half {
            BigInt::zero()
        } else if angle.is_one() {
            -&scale
        } else {
            scale.clone()
        };
        let mut high = low.clone();
        for &negate in negative.iter().rev() {
            let radicand = |value: &BigInt| ((&scale + value) * &scale) >> 1usize;
            low = radicand(&low).sqrt();
            let upper = radicand(&high);
            high = upper.sqrt();
            if &high * &high != upper {
                high += 1;
            }
            if negate {
                (low, high) = (-high, -low);
            }
        }
        let target_scaled = target.numer() * &scale;
        let lower = (&low * target.denom()).cmp(&target_scaled);
        let upper = (&high * target.denom()).cmp(&target_scaled);
        if lower.is_gt() || low == high {
            return lower;
        }
        if upper.is_lt() {
            return upper;
        }
        bits *= 2;
    }
}

fn sine_exit(
    start: f64,
    end: f64,
    frequency: f64,
    target: &Q,
    descending: bool,
) -> Option<(f64, f64)> {
    let f = q(frequency);
    let from = q(start) * &f;
    let to = q(end) * &f;
    let offset = if descending { q(0.5) } else { Q::zero() };
    let quarter = q(0.25);
    let center = (&from - &offset + &quarter).floor() + offset;
    // If the exit of the active monotone piece already passed, the next
    // descending-margin piece contains the first possible exit.
    for middle in [center.clone(), center + Q::one()] {
        let left = from.clone().max(&middle - &quarter);
        let right = to.clone().min(&middle + &quarter);
        if left >= right {
            continue;
        }
        let crossing = if descending { -target } else { target.clone() };
        let residual = |cycles: &Q| half_wave_cmp(&(cycles - &middle), &crossing).reverse();
        if !residual(&left).is_gt() || residual(&right).is_gt() {
            continue;
        }
        let t0 = &left / &f;
        let t1 = &right / &f;
        let mut lo = float(&t0);
        let mut hi = float(&t1);
        if q(lo) > t0 {
            lo = lo.next_down();
        }
        if q(hi) < t1 {
            hi = hi.next_up();
        }
        while lo.next_up() < hi {
            let t = (lo + (hi - lo) * 0.5).clamp(lo.next_up(), hi.next_down());
            if residual(&(q(t) * &f)).is_gt() {
                lo = t;
            } else {
                hi = t;
            }
        }
        return Some((lo, hi));
    }
    None
}

impl Expansion {
    fn exit(&self, devices: &[Device<'_>], j: usize, start: f64, end: f64) -> Option<Root> {
        let d = &devices[j];
        let g = margin(d, &self.gain);
        if g.is_zero() {
            return None;
        }
        let coordinate = -margin(d, &self.base) / &g;
        let (lo, hi, elapsed, phase) = match self.coordinate {
            Coordinate::Elapsed => {
                if g.is_positive() || coordinate <= Q::zero() {
                    return None;
                }
                let t = q(start) + &coordinate;
                if t > q(end) {
                    return None;
                }
                let near = float(&t);
                let rounded = q(near);
                (
                    if rounded > t { near.next_down() } else { near },
                    if rounded < t { near.next_up() } else { near },
                    coordinate.clone(),
                    None,
                )
            }
            Coordinate::Sine(f) => {
                // Each monotone half-period has at most one exit. Choose
                // the half with g*cos < 0; equality at an extremum is a touch.
                if coordinate.abs() >= Q::one() {
                    return None;
                }
                let cosine = float(&(Q::one() - &coordinate * &coordinate))
                    .sqrt()
                    .copysign(if g.is_positive() { -1.0 } else { 1.0 });
                let (lo, hi) = sine_exit(start, end, f, &coordinate, g.is_positive())?;
                let time = (q(lo) + q(hi)) / q(2.0);
                (
                    lo,
                    hi,
                    time - q(start),
                    Some((f, coordinate.clone(), cosine)),
                )
            }
        };
        let left = self
            .base
            .iter()
            .zip(&self.gain)
            .map(|(b, g)| b + g * &coordinate)
            .collect();
        Some(Root {
            lo,
            hi,
            branches: vec![j],
            left,
            elapsed,
            phase,
        })
    }
}

pub(super) fn earliest(
    devices: &[Device<'_>],
    size: usize,
    start: f64,
    end: f64,
    accepted: &[f64],
) -> Option<Root> {
    if end <= start || !devices.iter().any(|d| switch_sign(d).is_some()) {
        return None;
    }
    let model = expansion(devices, size);
    let mut candidates: Vec<_> = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| switch_sign(d).is_some())
        .filter_map(|(j, _)| match &model {
            Some(m) => m.exit(devices, j, start, end),
            None => general_exit(devices, size, j, start, end, accepted),
        })
        .collect();
    // All candidates containing the earliest upper endpoint share a time.
    // A chain of pairwise overlaps need not have a common intersection.
    let hi = candidates.iter().map(|r| r.hi).min_by(f64::total_cmp)?;
    candidates.retain(|r| r.lo <= hi);
    let mut event = candidates.pop()?;
    let common_state = candidates
        .iter()
        .all(|r| r.left == event.left && r.elapsed == event.elapsed && r.phase == event.phase);
    event.hi = hi;
    for r in candidates {
        event.lo = event.lo.max(r.lo);
        event.branches.extend(r.branches);
    }
    event.branches.sort_unstable();
    if !common_state {
        // Distinct equalities in one clock interval: keep actual margins at
        // the common upper endpoint. The right-limit solve certifies the mode.
        event.elapsed = q(hi) - q(start);
        event.left = solve(rows(devices, size, Sample::step(hi, start)))?;
        event.phase = None;
    }
    Some(event)
}

fn general_exit(
    devices: &[Device<'_>],
    n: usize,
    j: usize,
    start: f64,
    end: f64,
    accepted: &[f64],
) -> Option<Root> {
    let d = &devices[j];
    let mut lo = start;
    let mut hi = end;
    let mut a: Row = accepted.iter().copied().map(q).collect();
    let trial = |t| solve(rows(devices, n, Sample::step(t, start)));
    let mut b = trial(end)?;
    let mut before = margin(d, &a);
    let mut after = margin(d, &b);
    if !before.is_positive() || !after.is_negative() {
        return None;
    }
    while lo.next_up() < hi {
        let t =
            next_probe(lo, hi, float(&before), float(&after)).clamp(lo.next_up(), hi.next_down());
        let x = trial(t)?;
        let m = margin(d, &x);
        if m.is_zero() {
            // A zero-valued trial is not a signed witness. Narrow both
            // sides independently and preserve strict + and - endpoints.
            // Binary64 evaluation plateaus can exceed the 4-ULP width for
            // a sign-resolved simple root. Report their observed width.
            let mut zero_left = t;
            let mut zero_right = t;
            while lo.next_up() < zero_left {
                let probe = f64::from_bits(lo.to_bits() + (zero_left.to_bits() - lo.to_bits()) / 2);
                let row = trial(probe)?;
                let sign = margin(d, &row);
                if sign.is_negative() {
                    hi = probe;
                    b = row;
                    after = sign;
                    break;
                }
                if sign.is_positive() {
                    lo = probe;
                    a = row;
                    before = sign;
                } else {
                    zero_left = probe;
                }
            }
            if hi < t {
                continue;
            }
            while zero_right.next_up() < hi {
                let probe = f64::from_bits(
                    zero_right.to_bits() + (hi.to_bits() - zero_right.to_bits()) / 2,
                );
                let row = trial(probe)?;
                let sign = margin(d, &row);
                if sign.is_positive() {
                    lo = probe;
                    a = row;
                    before = sign;
                    break;
                }
                if sign.is_negative() {
                    hi = probe;
                    b = row;
                    after = sign;
                } else {
                    zero_right = probe;
                }
            }
            if lo > t {
                continue;
            }
            break;
        }
        if m.is_positive() {
            lo = t;
            a = x;
            before = m;
        } else {
            hi = t;
            b = x;
            after = m;
        }
    }
    // Solve margin=0 between the two strict signed witnesses. Using the same fraction
    // for all unknowns preserves KCL and all linear fixed-topology constraints.
    let weight = &before / (&before - &after);
    let elapsed = q(lo) - q(start) + (q(hi) - q(lo)) * &weight;
    let mut left: Row = a
        .iter()
        .zip(b)
        .map(|(l, r)| l + (r - l) * &weight)
        .collect();
    // Restore unrelated histories and excitations at the same sub-ULP time.
    // Superposition checks dependency against the actual event row. Only
    // residuals in its null space can be corrected independently.
    let sample = Sample {
        time: float(&(q(start) + &elapsed)),
        h: float(&elapsed),
        ..Sample::step(hi, start)
    };
    let matrix = rows(devices, n, sample);
    let mut corrections = std::collections::BTreeMap::<(bool, u64), Row>::new();
    for device in devices {
        let key = match device.kind {
            Kind::Sine(_, f) => (true, f.to_bits()),
            Kind::Storage(_) => (false, device.branch() as u64),
            _ => continue,
        };
        let k = device.branch();
        let row = &matrix[k];
        let mut residual = super::right_limit::dot(&row[..n], &left) + &row[n];
        if let Kind::Sine(amplitude, frequency) = device.kind {
            let cycles = (q(start) + &elapsed) * q(frequency);
            let phase = TAU * float(&(&cycles - cycles.round()));
            residual = voltage(device, &left)
                - q(device.series_resistance) * &left[k]
                - q(amplitude) * q(phase.sin());
        }
        if !residual.is_zero() {
            corrections.entry(key).or_insert_with(|| vec![Q::zero(); n])[k] = residual;
        }
    }
    for correction in corrections.into_values() {
        let mut equations = matrix.clone();
        for (row, value) in equations.iter_mut().zip(correction) {
            row[n] = value;
        }
        let response = solve(equations)?;
        if margin(d, &response).is_zero() {
            for (v, delta) in left.iter_mut().zip(response) {
                *v += delta;
            }
        }
    }
    Some(Root {
        lo,
        hi,
        branches: vec![j],
        left,
        elapsed,
        phase: None,
    })
}
#[cfg(test)]
#[path = "commutation_tests.rs"]
mod tests;
