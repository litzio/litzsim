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

// In cycles measured from a descending zero, sin(theta) = -sin(2*pi*u).
// The rising half-period uses the opposite sign. Reduce phase before
// conversion to binary64, especially near a zero many periods from t=0.
fn half_wave(u: &Q) -> Q {
    let edge = q(0.25);
    if u.abs() <= q(0.125) {
        return q((TAU * float(u)).sin());
    }
    // 1 - cos(delta) must retain the distance from an extremum.
    let half_sine = q((std::f64::consts::PI * float(&(edge - u.abs()))).sin());
    let magnitude = Q::one() - q(2.0) * &half_sine * &half_sine;
    if u.is_negative() {
        -magnitude
    } else {
        magnitude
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
        let residual = |cycles: &Q| {
            let sin = half_wave(&(cycles - &middle));
            if descending {
                -sin - target
            } else {
                target - sin
            }
        };
        if !residual(&left).is_positive() || residual(&right).is_positive() {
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
            if residual(&(q(t) * &f)).is_positive() {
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
    let mut first: Option<Root> = None;
    for (j, d) in devices
        .iter()
        .enumerate()
        .filter(|(_, d)| switch_sign(d).is_some())
    {
        let candidate = match &model {
            Some(m) => m.exit(devices, j, start, end),
            None => general_exit(devices, size, j, start, end, accepted),
        };
        if let Some(root) = candidate {
            match &mut first {
                Some(old)
                    if old.lo <= root.hi && root.lo <= old.hi && margin(d, &old.left).is_zero() =>
                {
                    old.branches.push(j)
                }
                Some(old) if old.lo <= root.lo => (),
                _ => first = Some(root),
            }
        }
    }
    first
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
            // An earlier touch can coexist with the one strict exit.
            // Keep the bracket on the side containing the sign change.
            let outgoing = trial(t.next_up())?;
            let right_margin = margin(d, &outgoing);
            if right_margin.is_positive() {
                lo = t.next_up();
                a = outgoing;
                before = right_margin;
                continue;
            }
            let incoming = if t.next_down() <= lo {
                a.clone()
            } else {
                trial(t.next_down())?
            };
            let left_margin = margin(d, &incoming);
            if left_margin.is_negative() {
                hi = t.next_down();
                b = incoming;
                after = left_margin;
                continue;
            }
            return Some(Root {
                lo: t,
                hi: t,
                branches: vec![j],
                left: x,
                elapsed: q(t) - q(start),
                phase: None,
            });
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
    // Solve margin=0 between adjacent trial states. Using the same fraction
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
