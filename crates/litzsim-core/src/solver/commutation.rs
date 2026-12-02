//! Natural exits of a frozen rectifier mode. Trial assembly never runs the
//! active-set iteration or accepts a storage history.
use super::constitutive::assemble_exact;
use super::right_limit::{Row, insert, rectifier_margin as margin};
use super::{Device, Kind, Node, Sample, Variable, same_clock_time, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::f64::consts::TAU;

#[path = "departure.rs"]
mod departure;
pub(super) use departure::departure;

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
    assemble_exact(&mut m, devices, sample, None);
    m
}

// For a positive step from an event, keep the exact accepted storage RHS.
fn rows_from(
    devices: &[Device<'_>],
    n: usize,
    sample: Sample,
    previous: Option<&Root>,
) -> Vec<Row> {
    let mut matrix = rows(devices, n, sample);
    if let Some(root) = previous {
        root.apply_history(devices, sample, &mut matrix);
    }
    matrix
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

// sin(x)/x also supplies the derivatives at zero. Keeping x outside the
// rounded factor preserves the shared first-order term in the storage rows.
fn sinc(x: f64) -> Q {
    q(if x == 0.0 { 1.0 } else { x.sin() / x })
}

impl Root {
    pub(super) fn advanced_source(&self, d: &Device<'_>, h: f64) -> Option<(Q, Q)> {
        let Kind::Sine(_, frequency) = d.kind else {
            return None;
        };
        let (v, c) = self.source(d)?;
        let angle = q(TAU * frequency) * q(h);
        let x = float(&angle);
        let sine = &angle * sinc(x);
        let half = &angle * q(0.5) * sinc(0.5 * x);
        let cosine_delta = -q(2.0) * &half * half;
        Some((
            &v + &v * &cosine_delta + &c * &sine,
            &c + &c * cosine_delta - &v * sine,
        ))
    }
}

// Coefficients, histories and the sum of the anchored source and its
// increment remain rational through elimination. In particular a capacitor
// never differences two rounded absolute voltages.
fn trial_from(
    devices: &[Device<'_>],
    n: usize,
    sample: Sample,
    previous: Option<&Root>,
) -> Option<Row> {
    solve(rows_from(devices, n, sample, previous))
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
fn expand_from(devices: &[Device<'_>], n: usize, previous: Option<&Root>) -> Option<Expansion> {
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
    let mut matrix = rows_from(devices, n, anchor, previous);
    // This expansion separates DC and sine amplitude. The event phase
    // enters exit_after, not the constant solution of the frozen network.
    for d in devices {
        if matches!(d.kind, Kind::Sine(..)) {
            matrix[d.branch()][n] = Q::zero();
        }
    }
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

// The center orders monotone half-periods; the oriented sine orders points
// within one half-period without converting the physical phase to a clock.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SinePosition {
    center: Q,
    oriented: Q,
}

/// Storage-free networks with one frequency repeat the same monotone
/// phase pieces while the topology and resistances stay fixed. Cache only
/// the proven exit-free prefix, never certify or accept the future mode.
#[derive(Default)]
pub(super) struct SinePrefix {
    key: Vec<u64>,
    current: Vec<u64>,
    until: f64,
}
impl SinePrefix {
    pub(super) fn excludes(
        &mut self,
        devices: &[Device<'_>],
        size: usize,
        start: f64,
        end: f64,
        f: f64,
    ) -> bool {
        self.current.clear();
        for d in devices {
            match d.kind {
                Kind::Resistance {
                    ohms,
                    input: Some(_),
                } => self.current.push(ohms.to_bits()),
                Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => self
                    .current
                    .push(u64::from(d.driven) * 2 + u64::from(d.conducting)),
                _ => {}
            }
        }
        if self.key == self.current && start <= self.until {
            return end < self.until;
        }
        self.key.clone_from(&self.current);
        let horizon = start + 1.0 / f;
        if !horizon.is_finite() || horizon <= end {
            self.until = start;
            return false;
        }
        let Some(m) = expand_from(devices, size, None) else {
            self.until = start;
            return false;
        };
        self.until = devices
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some())
            .filter_map(|(i, _)| m.exit_after(devices, i, start, horizon, None).map(|r| r.lo))
            .fold(horizon, f64::min);
        end < self.until
    }
    pub(super) fn frequency(ds: &[Device<'_>]) -> Option<f64> {
        let mut freq = None;
        for d in ds {
            if d.storage().is_some() {
                return None;
            }
            if let Kind::Sine(a, f) = d.kind
                && a != 0.0
                && f > 0.0
                && freq.replace(f).is_some_and(|v| v != f)
            {
                return None;
            }
        }
        freq
    }
}
pub(super) struct Root {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) branches: Vec<usize>,
    pub(super) arrival_changes: Vec<usize>,
    pub(super) left: Row,
    pub(super) endpoint_signs: bool,
    elapsed: Q,
    display_time: f64,
    position: Option<SinePosition>,
    quadratures: Vec<(usize, Q)>,
    pub(super) right: Vec<f64>,
    // Exact shared phase coordinate and its signed cosine at a source event.
    phase: Option<(f64, Q, f64)>,
}

impl Root {
    pub(super) fn apply_history(&self, devices: &[Device<'_>], sample: Sample, matrix: &mut [Row]) {
        let n = matrix.len();
        for d in devices {
            if let Some(storage) = d.storage() {
                let value = self.storage(d).expect("storage coordinate");
                matrix[d.branch()][n] = match storage.variable {
                    Variable::Current if sample.h == 0.0 => -value,
                    Variable::Current => q(storage.scale) / q(sample.h) * value,
                    Variable::Voltage => -value,
                };
            } else if let Some((value, _)) = self.advanced_source(d, sample.h) {
                matrix[d.branch()][n] = -value;
            }
        }
    }
    pub(super) fn left_differs(&self, right: &[f64]) -> bool {
        self.left.iter().zip(right).any(|(a, b)| float(a) != *b)
    }
    pub(super) fn restore_storage(&self, devices: &[Device<'_>], system: &mut super::System) {
        system.exact_endpoints = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| self.storage(d).map(|v| (i, float(&v))))
            .collect();
    }
    pub(super) fn restore_left(&self, devices: &[Device<'_>], system: &mut super::System) {
        system.rhs = self.left.iter().map(float).collect();
        self.restore_storage(devices, system);
    }
    pub(super) fn display(&self, boundary: f64) -> f64 {
        let middle = self.display_time;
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
    pub(super) fn source(&self, d: &Device<'_>) -> Option<(Q, Q)> {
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
                let quadrature = if a == 0.0 || f == 0.0 {
                    q(a)
                } else {
                    self.quadratures
                        .iter()
                        .find(|(k, _)| *k == d.branch())?
                        .1
                        .clone()
                };
                Some((value, quadrature))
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
    after: Option<&SinePosition>,
) -> Option<(f64, f64, SinePosition)> {
    let f = q(frequency);
    let from = q(start) * &f;
    let to = q(end) * &f;
    let offset = if descending { q(0.5) } else { Q::zero() };
    let quarter = q(0.25);
    let mut center = (&from - &offset + &quarter).floor() + &offset;
    if let Some(previous) = after {
        center = center.max((&previous.center - &offset).ceil() + &offset);
    }
    // If the exit of the active monotone piece already passed, the next
    // descending-margin piece contains the first possible exit.
    for middle in [center.clone(), center + Q::one()] {
        let position = SinePosition {
            center: middle.clone(),
            oriented: if descending { -target } else { target.clone() },
        };
        if after.is_some_and(|old| position <= *old) {
            continue;
        }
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
        return Some((lo, hi, position));
    }
    None
}

impl Expansion {
    fn exit_after(
        &self,
        devices: &[Device<'_>],
        j: usize,
        start: f64,
        end: f64,
        previous: Option<&Root>,
    ) -> Option<Root> {
        let d = &devices[j];
        let g = margin(d, &self.gain);
        if g.is_zero() {
            return None;
        }
        let coordinate = -margin(d, &self.base) / &g;
        let (lo, hi, elapsed, phase, position) = match self.coordinate {
            Coordinate::Elapsed => {
                if g.is_positive() || coordinate <= Q::zero() {
                    return None;
                }
                let elapsed =
                    previous.map_or_else(Q::zero, |root| root.elapsed.clone()) + &coordinate;
                let t = q(start) + &elapsed;
                if t > q(end) {
                    return None;
                }
                let near = float(&t);
                let rounded = q(near);
                (
                    if rounded > t { near.next_down() } else { near },
                    if rounded < t { near.next_up() } else { near },
                    elapsed,
                    None,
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
                let (lo, hi, position) = sine_exit(
                    start,
                    end,
                    f,
                    &coordinate,
                    g.is_positive(),
                    previous.and_then(|r| r.position.as_ref()),
                )?;
                let time = (q(lo) + q(hi)) / q(2.0);
                (
                    lo,
                    hi,
                    time - q(start),
                    Some((f, coordinate.clone(), cosine)),
                    Some(position),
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
            endpoint_signs: false,
            branches: Vec::new(),
            arrival_changes: Vec::new(),
            left,
            elapsed,
            phase,
            display_time: lo + (hi - lo) * 0.5,
            position,
            quadratures: Vec::new(),
            right: Vec::new(),
        })
    }
}

/// Binary64 witness interval for an exit or an intersection of exits.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the time loop needs only the outcome")
)]
pub(super) struct Bracket {
    pub(super) lo: f64,
    pub(super) hi: f64,
}

#[derive(Debug)]
#[allow(dead_code, reason = "the time loop needs only the outcome")]
pub(super) enum EventError {
    /// Only overlapping general equalities without a unique shared state.
    Unresolved(Bracket),
    /// The exact mode selector's original physical or numerical diagnostic.
    RightLimit(super::Error),
}

/// Return one display group in physical order. Each root carries its previous
/// mode's left solution, the certified right solve and every physical branch
/// that actually changed. Frozen-mode exits locate the event equality; the
/// exact startup/edge mode selector determines the entire post-event mode.
/// Supply None for a fresh accepted interval. After consuming the group in
/// order, pass the last root as resume, the updated mode and the
/// original interval origin. This excludes all already-consumed exact phases.
/// General exits consume their strict witness bracket; resume evaluates the
/// post-event trial at its upper witness from the event history. General ordering
/// inside that bracket is limited to one uniquely certified shared state.
/// Binary64 display time is never the progress cursor within a group.
/// In a storage-free sine network B selectable branches give at most 2^B
/// frozen modes. Each mode has at most B exits on each monotone half-period.
/// A strictly increasing (half-period, oriented sine) visits each at most once.
/// For DC affine continuations there are M <= 2^B modes. Each admits at most
/// one affine storage velocity: incremental passivity bounds the distance of
/// any two fixed-mode affine solutions, ruling out different linear slopes.
/// With ideal diodes the flow is still contractive in the storage-energy norm.
/// At a change of velocity the speed strictly decreases (compare time-shifted
/// trajectories across the corner). On each of at most M constant-velocity
/// segments each of M modes has at most B isolated affine exits (M*M*B).
/// An uncertified continuation is reported explicitly; no iteration cap
/// substitutes for a phase comparison or decides a physical mode.
pub(super) fn event_sequence(
    devices: &[Device<'_>],
    size: usize,
    start: f64,
    end: f64,
    accepted: &[f64],
    resume: Option<&Root>,
) -> Result<Vec<Root>, EventError> {
    let mut events: Vec<Root> = Vec::new();
    if end <= start || !devices.iter().any(|d| switch_sign(d).is_some()) {
        return Ok(events);
    }
    let mut mode = devices.to_vec();
    let mut window: Option<(f64, f64)> = None;
    loop {
        let previous = events.last().or(resume);
        let model = expand_from(&mode, size, previous);
        let general_start = previous.map_or(start, |r| r.hi);
        if model.is_none() && general_start >= end {
            break;
        }
        let history = previous.map_or_else(Q::zero, |r| r.elapsed.clone());
        let witness = if model.is_none() {
            if let Some(cursor) = previous {
                let h = float(&(q(general_start) - q(start) - &history));
                let bracket = Bracket {
                    lo: cursor.lo,
                    hi: cursor.hi,
                };
                let x = if h > 0.0 {
                    trial_from(
                        &mode,
                        size,
                        Sample {
                            h,
                            ..Sample::step(general_start, start)
                        },
                        previous,
                    )
                    .ok_or(EventError::Unresolved(bracket))?
                } else {
                    cursor.right.iter().copied().map(q).collect()
                };
                if mode
                    .iter()
                    .filter(|d| switch_sign(d).is_some())
                    .any(|d| margin(d, &x).is_negative())
                {
                    // No strict post-transition witness before this violation.
                    if cursor.endpoint_signs
                        && cursor.branches.is_empty()
                        && h > 0.0
                        && general_start <= end
                    {
                        let sample = Sample {
                            h,
                            ..Sample::step(general_start, start)
                        };
                        let next = positive_boundary(
                            &mode,
                            size,
                            sample,
                            Some(cursor),
                            q(general_start) - q(start),
                        )?;
                        return Ok(vec![next]);
                    }
                    return Err(EventError::Unresolved(bracket));
                }
                x
            } else {
                accepted.iter().copied().map(q).collect()
            }
        } else {
            Vec::new()
        };
        // All general margins share the frozen trial at the end of the interval.
        let terminal = if model.is_none() {
            general_trial(&mode, size, start, end, previous)
        } else {
            None
        };
        let mut roots: Vec<_> = mode
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some())
            .filter_map(|(j, _)| {
                let state = match &model {
                    Some(m) => m.exit_after(&mode, j, start, end, previous),
                    None => general_exit(
                        &mode,
                        size,
                        j,
                        start,
                        end,
                        &witness,
                        terminal.as_ref()?,
                        previous,
                    ),
                }?;
                Some((j, state))
            })
            .collect();
        if let Some((lo, hi)) = window {
            roots.retain(|(_, r)| r.lo <= hi && lo <= r.hi);
        }
        let Some(hi) = roots.iter().map(|(_, r)| r.hi).min_by(f64::total_cmp) else {
            break;
        };
        roots.retain(|(_, r)| r.lo <= hi);
        let lo = roots
            .iter()
            .map(|(_, r)| r.lo)
            .max_by(f64::total_cmp)
            .unwrap();
        let clock = *window.get_or_insert((lo, hi));
        roots.sort_by(|(_, a), (_, b)| {
            a.position
                .cmp(&b.position)
                .then_with(|| a.elapsed.cmp(&b.elapsed))
                // Equivalent general equalities may have distinct witnesses.
                // Pick a reproducible bracket even when their states agree.
                .then_with(|| a.hi.total_cmp(&b.hi))
                .then_with(|| b.lo.total_cmp(&a.lo))
        });
        // After committing a physical transition, replay the rest in strict
        // phase order. Re-coalescing the suffix could hide a re-entry of the
        // branch just switched off. Exactly coincident phases remain atomic.
        if model.is_some() {
            let (_, first) = &roots[0];
            let simultaneous = roots
                .iter()
                .take_while(|(_, r)| r.position == first.position && r.elapsed == first.elapsed)
                .count();
            roots.truncate(simultaneous);
        }
        let mut root = select_event(roots, &mode, size, model.is_some(), Bracket { lo, hi })?;
        for &j in &root.branches {
            mode[j].conducting = !mode[j].conducting;
        }
        root.display_time = if model.is_some() {
            clock.0 + (clock.1 - clock.0) * 0.5
        } else {
            root.lo
        };
        events.push(root);
        if model.is_none() {
            break;
        }
    }
    Ok(events)
}

fn select_event(
    mut roots: Vec<(usize, Root)>,
    mode: &[Device<'_>],
    size: usize,
    analytic: bool,
    bracket: Bracket,
) -> Result<Root, EventError> {
    let first = &roots[0].1;
    // General exits with the same strict witnesses and the same left state
    // are one root: every branch is still admissible at lo, and the
    // complementarity step to hi decides together which of them leave.
    // Series diodes of one current path always share it. Different witness
    // intervals have no certified order.
    if !analytic
        && roots
            .iter()
            .any(|(_, r)| r.lo != first.lo || r.hi != first.hi || r.left != first.left)
    {
        return Err(EventError::Unresolved(bracket));
    }
    if mode
        .iter()
        .filter(|d| switch_sign(d).is_some())
        .any(|d| margin(d, &first.left).is_negative())
    {
        return Err(EventError::Unresolved(bracket));
    }
    resolve_mode(roots.swap_remove(0).1, mode, size)
}

/// The lower witness of a general exit may not lie after the accepted clock
/// time: it is the accepted state itself, or a neighbor that a scheduled
/// boundary already represents. Then nothing separates it from that state,
/// and the complementarity step to the upper witness closes the exit.
pub(super) fn close(
    devices: &[Device<'_>],
    size: usize,
    start: f64,
    root: &Root,
    previous: Option<&Root>,
) -> Result<Root, EventError> {
    let history = previous.map_or_else(Q::zero, |r| r.elapsed.clone());
    let elapsed = q(root.hi) - q(start);
    let sample = Sample {
        h: float(&(&elapsed - history)),
        ..Sample::step(root.hi, start)
    };
    positive_boundary(devices, size, sample, previous, elapsed)
}

// A short isolated crossing accepts a new BE endpoint from the lo history,
// or from the accepted state when that is the lower witness.
fn positive_boundary(
    mode: &[Device<'_>],
    size: usize,
    sample: Sample,
    origin: Option<&Root>,
    elapsed: Q,
) -> Result<Root, EventError> {
    use super::{System, audit, mode_search, rectifiers};
    let mut system = System::new(size);
    let groups = rectifiers::groups(mode);
    system.contracted_nodes = groups
        .iter()
        .flat_map(rectifiers::Group::interior_nodes)
        .collect();
    let mut reduced = rectifiers::reduce(mode, &groups);
    let derivatives = mode_search::select(
        &mut reduced,
        &mut system,
        sample,
        &groups,
        &mut audit::Search::new(None, audit::Phase::Trial),
        true,
        0,
        origin,
    )
    .map_err(EventError::RightLimit)?;
    let mut physical = mode.to_vec();
    rectifiers::restore(
        &mut physical,
        &reduced,
        &groups,
        &mut system.rhs,
        &derivatives,
    );
    let mut left = derivatives[0].clone();
    rectifiers::restore_exact(&physical, &reduced, &groups, &mut left);
    let quadratures = mode
        .iter()
        .filter_map(|d| {
            let Kind::Sine(amplitude, frequency) = d.kind else {
                return None;
            };
            let quadrature = origin
                .and_then(|root| root.advanced_source(d, sample.h))
                .map_or_else(
                    || q(amplitude * (TAU * sample.time * frequency).cos()),
                    |(_, c)| c,
                );
            Some((d.branch(), quadrature))
        })
        .collect();
    let root = Root {
        lo: sample.time,
        hi: sample.time,
        display_time: sample.time,
        elapsed,
        left,
        quadratures,
        right: Vec::new(),
        position: None,
        phase: None,
        arrival_changes: physical
            .iter()
            .zip(mode)
            .enumerate()
            .filter_map(|(j, (a, b))| (a.conducting != b.conducting).then_some(j))
            .collect(),
        branches: Vec::new(),
        endpoint_signs: true,
    };
    resolve_mode(root, &physical, size)
}

fn resolve_mode(mut root: Root, mode: &[Device<'_>], size: usize) -> Result<Root, EventError> {
    use super::{System, audit, mode_search, rectifiers};
    let at = if root.endpoint_signs {
        root.lo
    } else {
        root.lo + (root.hi - root.lo) * 0.5
    };
    let sample = Sample::step(at, at);
    let mut system = System::new(size);
    let groups = rectifiers::groups(mode);
    system.contracted_nodes = groups
        .iter()
        .flat_map(rectifiers::Group::interior_nodes)
        .collect();
    let mut reduced = rectifiers::reduce(mode, &groups);
    let derivatives = mode_search::select(
        &mut reduced,
        &mut system,
        sample,
        &groups,
        &mut audit::Search::new(None, audit::Phase::accepted(sample)),
        true,
        0,
        Some(&root),
    )
    .map_err(EventError::RightLimit)?;
    let mut physical = mode.to_vec();
    rectifiers::restore(
        &mut physical,
        &reduced,
        &groups,
        &mut system.rhs,
        &derivatives,
    );
    root.branches = mode
        .iter()
        .zip(physical)
        .enumerate()
        .filter_map(|(j, (old, new))| (old.conducting != new.conducting).then_some(j))
        .collect();
    root.right = system.rhs;
    Ok(root)
}

// Frozen-mode trial at `t`, measured from the resumed event's exact
// coordinate when there is one.
fn general_trial(
    devices: &[Device<'_>],
    n: usize,
    start: f64,
    t: f64,
    previous: Option<&Root>,
) -> Option<Row> {
    let history = previous.map_or_else(Q::zero, |r| r.elapsed.clone());
    let h = float(&(q(t) - q(start) - history));
    trial_from(
        devices,
        n,
        Sample {
            h,
            ..Sample::step(t, start)
        },
        previous,
    )
}

/// The frozen mode still satisfies every rectifier inequality at `t`: no
/// exit happened by then, whichever labels a later selector prefers for
/// branches that are exactly tied or whose potential floats.
pub(super) fn admissible_at(
    devices: &[Device<'_>],
    n: usize,
    start: f64,
    t: f64,
    previous: Option<&Root>,
) -> bool {
    general_trial(devices, n, start, t, previous).is_some_and(|x| {
        devices
            .iter()
            .filter(|d| switch_sign(d).is_some())
            .all(|d| !margin(d, &x).is_negative())
    })
}

// The general circuit uses binary64 source evaluations. Its root is bounded
// by strict positive and negative witnesses. The real-source time error scales
// as source error / margin slope and can exceed 1 ps in a slow beat. The 1 ps
// acceptance limit applies to the specified benchmarks; display the midpoint.
fn general_exit(
    devices: &[Device<'_>],
    n: usize,
    j: usize,
    start: f64,
    end: f64,
    witness: &Row,
    terminal: &Row,
    previous: Option<&Root>,
) -> Option<Root> {
    let d = &devices[j];
    let mut lo = previous.map_or(start, |r| r.hi);
    let mut hi = end;
    let mut a = witness.clone();
    let trial = |t| general_trial(devices, n, start, t, previous);
    let before = margin(d, &a);
    let after = margin(d, terminal);
    if !before.is_positive() || !after.is_negative() {
        return None;
    }
    while lo.next_up() < hi {
        let t = f64::from_bits(lo.to_bits() + (hi.to_bits() - lo.to_bits()) / 2);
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
                    break;
                }
                if sign.is_positive() {
                    lo = probe;
                    a = row;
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
                    break;
                }
                if sign.is_negative() {
                    hi = probe;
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
        } else {
            hi = t;
        }
    }
    let elapsed = q(lo) - q(start);
    let left = a;
    let quadratures = devices
        .iter()
        .filter_map(|d| {
            let Kind::Sine(amplitude, frequency) = d.kind else {
                return None;
            };
            let value = previous
                .and_then(|r| r.advanced_source(d, float(&(&elapsed - &r.elapsed))))
                .map_or_else(|| q(amplitude * (TAU * lo * frequency).cos()), |(_, c)| c);
            Some((d.branch(), value))
        })
        .collect();
    Some(Root {
        lo,
        hi,
        endpoint_signs: true,
        branches: Vec::new(),
        arrival_changes: Vec::new(),
        left,
        elapsed,
        phase: None,
        display_time: lo + (hi - lo) * 0.5,
        position: None,
        quadratures,
        right: Vec::new(),
    })
}
#[cfg(test)]
#[path = "commutation_tests.rs"]
mod tests;
