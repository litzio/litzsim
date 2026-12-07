//! Natural exits of a frozen rectifier mode. Trial assembly never runs the
//! active-set iteration or accepts a storage history.
use super::audit::{CommutationWork, Work};
use super::constitutive::assemble_exact;
use super::right_limit::{Row, insert, rectifier_margin as margin};
use super::{Device, Kind, Node, Sample, Variable, same_clock_time, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::f64::consts::TAU;

#[path = "departure.rs"]
mod departure;
#[path = "trapezoidal_root.rs"]
mod trapezoidal_root;
pub(super) use departure::departure;
pub(super) use trapezoidal_root::{
    AcceptedRows, DrivenInterval, PencilCache, RootCache, WitnessBracket, certify_driven_interval,
    dc_prefix, keeps_multitone_interval, locked_witnesses, reduced_transformer_event,
    trapezoidal_event,
};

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
    super::dependent::exact(devices, &mut matrix, sample, previous);
    matrix
}

fn solve(m: Vec<Row>) -> Option<Row> {
    frozen_values(eliminate(m))
}

#[cfg(test)]
pub(super) fn dc_test_values(devices: &[Device], n: usize, sample: Sample) -> Option<Row> {
    let mut original = rows_from(devices, n, sample, None);
    super::transformer::fix_pencil_gauges(devices, &mut original);
    solve(original)
}

fn eliminate(m: Vec<Row>) -> Vec<Option<Row>> {
    let width = m.len() + 1;
    super::right_limit::reduce(m, width)
}

fn frozen_values(mut basis: Vec<Option<Row>>) -> Option<Row> {
    let n = basis.len() - 1;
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

/// The planner's eliminated original rows. Selection can reuse them only
/// when no rectifier reduction or voltage reconciliation changed the rows.
pub(super) struct RemainderRows {
    sample: (u64, u64),
    kept: Option<bool>,
    rows: Vec<Row>,
    basis: Vec<Option<Row>>,
}

impl RemainderRows {
    pub(super) fn into_basis(self, rows: &[Row]) -> Option<Vec<Option<Row>>> {
        (self.rows == rows).then_some(self.basis)
    }
}

// sin(x)/x also supplies the derivatives at zero. Keeping x outside the
// rounded factor preserves the shared first-order term in the storage rows.
fn sinc(x: f64) -> Q {
    q(if x == 0.0 { 1.0 } else { x.sin() / x })
}

impl Root {
    pub(super) fn has_phase_history(&self) -> bool {
        !self.tones.is_empty()
    }
    pub(super) fn advanced_source(&self, d: &Device<'_>, h: f64) -> Option<(Q, Q)> {
        let Kind::Sine(_, frequency, _) = d.kind else {
            return None;
        };
        let (v, c) = self.source(d)?;
        Some(advance_pair(v, c, frequency, h))
    }
}

fn advance_pair(v: Q, c: Q, frequency: f64, h: f64) -> (Q, Q) {
    let angle = q(TAU * frequency) * q(h);
    let x = float(&angle);
    let sine = &angle * sinc(x);
    let half = &angle * q(0.5) * sinc(0.5 * x);
    let cosine_delta = -q(2.0) * &half * half;
    (
        &v + &v * &cosine_delta + &c * &sine,
        &c + &c * cosine_delta - &v * sine,
    )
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
    if phased(devices) {
        return None;
    }
    let mut frequency = None;
    for d in devices {
        if let Kind::Sine(a, f, _) = d.kind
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
        } else if let Kind::Sine(a, f, _) = d.kind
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
        cache: &mut EventCache,
    ) -> bool {
        self.current.clear();
        self.current
            .extend(devices.iter().filter_map(Device::mode_coefficient));
        if self.key == self.current && start <= self.until {
            return end < self.until;
        }
        self.key.clone_from(&self.current);
        let horizon = start + 1.0 / f;
        if !horizon.is_finite() || horizon <= end {
            self.until = start;
            return false;
        }
        let Some(m) = cache.expansion(devices, size, &self.key, None) else {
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
}

pub(super) fn phased(ds: &[Device<'_>]) -> bool {
    ds.iter()
        .any(|d| matches!(d.kind, Kind::Sine(_, _, b) if b != 0.))
}

pub(super) fn single_frequency(ds: &[Device<'_>]) -> Option<f64> {
    if phased(ds) {
        return None;
    }
    let mut freq = None;
    for d in ds {
        if let Kind::Sine(a, f, _) = d.kind
            && a != 0.0
            && f != 0.0
            && freq.replace(f).is_some_and(|v| v != f)
        {
            return None;
        }
    }
    // The single-tone clock advances in positive turns. Establish that
    // every active source shares one frequency before choosing that clock.
    freq.filter(|&f| f > 0.0)
}
/// Replay a positive left interval only when rounding its capacitor voltages
/// separately has lost an equality required by the instantaneous solve.
pub(super) struct CommandHistory<'a> {
    devices: Vec<Device<'a>>,
    sample: Sample,
    plan: std::sync::Arc<super::dependent::Reduction>,
}

impl<'a> CommandHistory<'a> {
    pub(super) fn new(
        devices: &[Device<'a>],
        sample: Sample,
        plan: std::sync::Arc<super::dependent::Reduction>,
    ) -> Self {
        Self {
            devices: devices.to_vec(),
            sample,
            plan,
        }
    }
    pub(super) fn anchor(
        self,
        held: &[Device],
        n: usize,
        origin: Option<&Root>,
        work: &mut Work,
    ) -> Result<Option<Root>, super::Error> {
        let time = self.sample.time;
        if self.plan.conflict(held, time, None).is_none() && origin.is_none() {
            return Ok(None);
        }
        work.timed(|w| {
            w.exact_solves += 1;
            let left = trial_from(&self.devices, n, self.sample, origin).ok_or_else(|| {
                super::Error::new(
                    "insufficientPrecision",
                    "Unable to restore capacitor charge at the commanded edge",
                )
            })?;
            let sources = self
                .devices
                .iter()
                .filter_map(|d| {
                    let Kind::Sine(a, f, b) = d.kind else {
                        return None;
                    };
                    let (v, c) = origin
                        .and_then(|r| r.advanced_source(d, self.sample.h))
                        .unwrap_or_else(|| {
                            let (v, c) = super::sine_pair(a, f, b, time);
                            (q(v), q(c))
                        });
                    Some((d.branch(), v, c))
                })
                .collect();
            let mut tones = Vec::new();
            if phased(&self.devices) {
                for f in trapezoidal_root::frequencies(&self.devices) {
                    let pair = if let Some(root) = origin {
                        root.clock(f, &self.devices, true)
                            .map(|(s, c)| advance_pair(s, c, f, self.sample.h))
                    } else {
                        let angle = TAU * time * f;
                        Some((q(angle.sin()), q(angle.cos())))
                    };
                    if let Some((s, c)) = pair {
                        tones.push((f, s, c));
                    }
                }
            }
            Ok(Some(Root {
                lo: time,
                hi: time,
                display_time: time,
                elapsed: q(self.sample.h),
                relative_start: None,
                left,
                sources,
                tones,
                phase: None,
                position: None,
                branches: vec![],
                arrival_changes: vec![],
                right: vec![],
                sharing: vec![],
                slopes: vec![],
                winding_slopes: vec![],
            }))
        })
    }
}

#[derive(Clone)]
pub(super) struct Root {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) branches: Vec<usize>,
    pub(super) arrival_changes: Vec<usize>,
    pub(super) left: Row,
    elapsed: Q,
    pub(super) relative_start: Option<f64>,
    display_time: f64,
    position: Option<SinePosition>,
    pub(super) right: Vec<f64>,
    pub(super) sharing: Vec<super::right_limit::sharing::Range>,
    pub(super) slopes: Vec<f64>,
    pub(super) winding_slopes: Row,
    // Exact shared phase coordinate and its signed cosine at a source event.
    phase: Option<(f64, Q, f64)>,
    // At a dependent-storage crossing the event equality can constrain a
    // linear combination of source values and quadratures.
    tones: Vec<(f64, Q, Q)>,
    // At a command the source coordinates come from the accepted left rows.
    sources: Vec<(usize, Q, Q)>,
}

impl Root {
    pub(super) fn elapsed_since(&self, origin: Option<&Self>) -> f64 {
        origin.map_or_else(
            || float(&self.elapsed),
            |r| float(&(&self.elapsed - &r.elapsed)),
        )
    }

    pub(super) fn relative_arrival(&self, sample: Sample) -> Sample {
        self.relative_start.map_or(sample, |_| Sample {
            h: float(&self.elapsed),
            ..sample
        })
    }

    pub(super) fn relative_remainder(&self, sample: Sample) -> Sample {
        self.relative_start
            .filter(|_| sample.h > 0.)
            .map_or(sample, |start| Sample {
                h: float(&(q(sample.time) - q(start) - &self.elapsed)),
                ..sample
            })
    }

    pub(super) fn event_rows(
        &self,
        devices: &[Device<'_>],
        sample: Sample,
        origin: Option<&Self>,
    ) -> super::audit::ExactRows {
        let n = self.left.len();
        let mut matrix = rows(devices, n, sample);
        if let Some(origin) = origin {
            origin.apply_history(devices, sample, &mut matrix);
        }
        for d in devices {
            if let Some((source, _)) = self.source(d) {
                matrix[d.branch()][n] = -source;
            }
        }
        if super::dependent::active(devices, sample) {
            super::dependent::Reduction::build(devices, n).apply(
                devices,
                &mut matrix,
                |i| match devices[i].kind {
                    Kind::Sine(_, f, _) => self
                        .source(&devices[i])
                        .map_or_else(Q::zero, |(_, c)| q(TAU * f) * c),
                    _ => Q::zero(),
                },
                -1.,
            );
        }
        super::audit::ExactRows::new(&matrix, &[Q::one()], n)
    }

    pub(super) fn apply_history(&self, devices: &[Device<'_>], sample: Sample, matrix: &mut [Row]) {
        let n = matrix.len();
        for d in devices {
            if let Some(storage) = d.storage() {
                let value = self.storage(d).expect("storage coordinate");
                matrix[d.branch()][n] = -match &d.winding_history {
                    Some(history) => history.rhs(d, sample, &value),
                    None => storage.exact_history(sample, value),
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
        if !self.winding_slopes.is_empty()
            || super::cutsets::requires_coordinates(devices, system.rhs.len())
        {
            system.winding_solution = Some(super::cutsets::Endpoint::Event(self.left.clone()));
        }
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
    // Command anchors keep accepted branch values. A fast certificate may
    // use a shared clock only when it reproduces every such anchor exactly.
    pub(super) fn clock(&self, f: f64, ds: &[Device], check_all: bool) -> Option<(Q, Q)> {
        if !phased(ds) {
            let mut reference = None;
            for d in ds {
                if let Kind::Sine(a, w, _) = d.kind
                    && w == f
                    && a != 0.
                {
                    let (v, c) = self.source(d)?;
                    let candidate = (v / q(a), c / q(a));
                    if !check_all {
                        return Some(candidate);
                    }
                    if reference.as_ref().is_some_and(|p| p != &candidate) {
                        return None;
                    }
                    reference = Some(candidate);
                }
            }
            return reference;
        }
        let pair = self
            .tones
            .iter()
            .find(|(w, _, _)| *w == f)
            .map(|(_, s, c)| (s.clone(), c.clone()))
            .or_else(|| {
                self.phase
                    .as_ref()
                    .filter(|(w, _, _)| *w == f)
                    .map(|(_, s, c)| (s.clone(), q(*c)))
            });
        let (s, c) = pair?;
        ds.iter()
            .all(|d| {
                if let Kind::Sine(a, w, b) = d.kind
                    && w == f
                    && let Some((_, v, quadrature)) =
                        self.sources.iter().find(|(j, _, _)| *j == d.branch())
                {
                    project_sine(a, b, &s, &c) == (v.clone(), quadrature.clone())
                } else {
                    true
                }
            })
            .then_some((s, c))
    }

    pub(super) fn source(&self, d: &Device<'_>) -> Option<(Q, Q)> {
        let Kind::Sine(a, f, b) = d.kind else {
            return None;
        };
        if let Some((_, v, c)) = self.sources.iter().find(|(j, _, _)| *j == d.branch()) {
            return Some((v.clone(), c.clone()));
        }
        if let Some((_, sine, cosine)) = self.tones.iter().find(|(w, _, _)| *w == f) {
            return Some(project_sine(a, b, sine, cosine));
        }
        match &self.phase {
            Some((freq, s, c)) if *freq == f => Some(project_sine(a, b, s, &q(*c))),
            _ => {
                // Only a constant source reaches an event without a phase.
                let value =
                    voltage(d, &self.left) - q(d.series_resistance) * &self.left[d.branch()];
                Some((value, q(a)))
            }
        }
    }
}

fn project_sine(a: f64, b: f64, s: &Q, c: &Q) -> (Q, Q) {
    let a = q(a);
    if b == 0. {
        (&a * s, &a * c)
    } else {
        let b = q(b);
        (&a * s + &b * c, &a * c - &b * s)
    }
}

// Compare sin(2*pi*u) to a rational coefficient at a single trial time.
// Binary64 times and frequencies give dyadic turns. Halve the angle from
// a known quadrant using cos(x/2) = +/-sqrt((1+cos(x))/2). Outward integer
// square roots bound the scalar value, including cancellation near zero.
// Only this isolated single-frequency root uses higher precision.
fn half_wave_interval(
    u: &Q,
    bits: usize,
) -> (num_bigint::BigInt, num_bigint::BigInt, num_bigint::BigInt) {
    use num_bigint::BigInt;
    // A dyadic turn only needs doubling, reflection and comparison.
    // Work over the fixed denominator to retain the exact half-angle sequence.
    let half = u.denom();
    let one = half << 1usize;
    let mut angle = half - (u.numer() << 2usize);
    let mut negative = Vec::new();
    while !angle.is_zero() && angle != one && angle != *half {
        let reflected = angle > *half;
        negative.push(reflected);
        if reflected {
            angle = &one - angle;
        }
        angle <<= 1usize;
    }
    let scale: BigInt = BigInt::one() << bits;
    let mut low = if angle == *half {
        BigInt::zero()
    } else if angle == one {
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
    (low, high, scale)
}

fn half_wave_cmp(u: &Q, target: &Q) -> std::cmp::Ordering {
    if target.is_zero() {
        return u.cmp(target);
    }
    // sin(2*pi*u) = cos(pi*(1/2-2*u)), with the latter argument in [0,1].
    let mut bits = 80;
    loop {
        let (low, high, scale) = half_wave_interval(u, bits);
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
        if crossing.is_zero() {
            // sin is strictly increasing on this piece. Its zero is middle
            // exactly. The bisection keeps the last strictly earlier float
            // and the first float at or after the crossing.
            let t = &middle / &f;
            let rounded = float(&t);
            let hi = if q(rounded) < t {
                rounded.next_up()
            } else {
                rounded
            };
            return Some((hi.next_down(), hi, position));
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

// A returned bound encloses the physical half-turn up to its first
// representable upper time. A rounded grid endpoint alone does not
// identify the side of the zero. The full mode still has to certify an exit.
pub(super) fn line_zero_bound(start: f64, end: f64, frequency: f64) -> Option<f64> {
    let half_turn = (end * frequency * 2.).round();
    let estimate = half_turn / (2. * frequency);
    if !estimate.is_finite() || !same_clock_time(estimate, end) || estimate <= start {
        return None;
    }
    let t = q(half_turn) / (q(2.) * q(frequency));
    let nearest = float(&t);
    if !same_clock_time(nearest, end) {
        return None;
    }
    let upper = if q(nearest) < t {
        nearest.next_up()
    } else {
        nearest
    };
    let (_, hi, _) = sine_exit(
        start,
        upper,
        frequency,
        &Q::zero(),
        half_turn.rem_euclid(2.) == 1.,
        None,
    )?;
    Some(hi)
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
            branches: Vec::new(),
            arrival_changes: Vec::new(),
            left,
            elapsed,
            relative_start: None,
            sources: vec![],
            phase,
            tones: vec![],
            display_time: lo + (hi - lo) * 0.5,
            position,
            right: Vec::new(),
            sharing: vec![],
            slopes: Vec::new(),
            winding_slopes: vec![],
        })
    }
}

#[derive(Debug)]
#[allow(dead_code, reason = "the time loop needs only the outcome")]
pub(super) enum EventError {
    /// The restored left state violates another rectifier inequality.
    Unresolved,
    /// The exact mode selector's original physical or numerical diagnostic.
    RightLimit(super::Error),
}

/// Owned by one simulation. Wiring, device order and source parameters are
/// immutable for that lifetime. Controlled resistances and switch commands
/// can change, so both are part of the coefficient key.
#[derive(Default)]
pub(super) struct EventCache {
    instant: Option<super::right_limit::instant::TrapezoidalInstant>,
    expansions: std::collections::BTreeMap<Vec<u64>, Expansion>,
    limits: std::collections::BTreeMap<(Vec<u64>, Vec<(Q, Q)>), (Vec<usize>, Vec<f64>)>,
}

impl EventCache {
    pub(super) fn new(trapezoidal: bool) -> Self {
        Self {
            instant: trapezoidal.then(Default::default),
            ..Self::default()
        }
    }

    // In the absence of storage, expand_from clears all sine RHS entries
    // before solving. Neither the interval length nor an earlier event's
    // source phase enters these DC and amplitude transfer coefficients.
    fn expansion(
        &mut self,
        devices: &[Device<'_>],
        size: usize,
        key: &[u64],
        work: Option<&mut Work>,
    ) -> Option<&Expansion> {
        if !self.expansions.contains_key(key) {
            if let Some(w) = work {
                w.exact_solves += 2;
            }
            let model = expand_from(devices, size, None)?;
            if self.expansions.len() >= 16 {
                self.expansions.clear();
            }
            self.expansions.insert(key.to_vec(), model);
        }
        self.expansions.get(key)
    }
}

/// Return one display group of the exits of a confirmed form in physical
/// order, or `None` when the departure mode has no such form: its margins
/// are then neither affine in time nor a single sine, and the caller
/// brackets their first exit by strict endpoint signs instead.
/// Each root carries its previous mode's left solution, the certified right
/// solve and every physical branch that actually changed. Frozen-mode exits
/// locate the event equality; the exact startup/edge mode selector
/// determines the entire post-event mode.
/// Supply None for a fresh accepted interval. After consuming the group in
/// order, pass the last root as resume, the updated mode and the
/// original interval origin. This excludes all already-consumed exact phases.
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
    resume: Option<&Root>,
    work: &mut CommutationWork,
    cache: &mut EventCache,
) -> Result<Option<Vec<Root>>, EventError> {
    let started = std::time::Instant::now();
    let nested = work.event_limit.time_s;
    let nested_cycles = work.event_limit.thread_cycles.unwrap_or_default();
    let start_cycles = work.root_search.start_cycles();
    let result = search_events(devices, size, start, end, resume, work, cache);
    work.root_search.add_cycles(
        start_cycles,
        work.event_limit.thread_cycles.unwrap_or_default() - nested_cycles,
    );
    work.root_search.calls += 1;
    work.root_search.time_s += started.elapsed().as_secs_f64() - (work.event_limit.time_s - nested);
    result
}

fn search_events(
    devices: &[Device<'_>],
    size: usize,
    start: f64,
    end: f64,
    resume: Option<&Root>,
    work: &mut CommutationWork,
    cache: &mut EventCache,
) -> Result<Option<Vec<Root>>, EventError> {
    let mut events: Vec<Root> = Vec::new();
    if end <= start || !devices.iter().any(|d| switch_sign(d).is_some()) {
        return Ok(Some(events));
    }
    let mut mode = devices.to_vec();
    let mut window: Option<(f64, f64)> = None;
    loop {
        let previous = events.last().or(resume);
        let key = (!mode.iter().any(|d| d.storage().is_some())).then(|| {
            mode.iter()
                .filter_map(Device::mode_coefficient)
                .collect::<Vec<_>>()
        });
        let local;
        let model = if let Some(k) = &key {
            cache.expansion(&mode, size, k, Some(&mut work.root_search))
        } else {
            work.root_search.exact_solves += 2;
            local = expand_from(&mode, size, previous);
            local.as_ref()
        };
        let Some(model) = model else {
            if events.is_empty() {
                return Ok(None);
            }
            // The mode entered by these events has no form. They are
            // consumed first; the next interval starts from their state.
            break;
        };
        let mut roots: Vec<_> = mode
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some())
            .filter_map(|(j, _)| Some((j, model.exit_after(&mode, j, start, end, previous)?)))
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
        });
        // After committing a physical transition, replay the rest in strict
        // phase order. Re-coalescing the suffix could hide a re-entry of the
        // branch just switched off. Exactly coincident phases remain atomic.
        let (_, first) = &roots[0];
        let simultaneous = roots
            .iter()
            .take_while(|(_, r)| r.position == first.position && r.elapsed == first.elapsed)
            .count();
        roots.truncate(simultaneous);
        let mut root = select_event(roots, &mode, size, &mut work.event_limit, cache, key)?;
        for &j in &root.branches {
            mode[j].conducting = !mode[j].conducting;
        }
        root.display_time = clock.0 + (clock.1 - clock.0) * 0.5;
        events.push(root);
    }
    Ok(Some(events))
}

fn select_event(
    mut roots: Vec<(usize, Root)>,
    mode: &[Device<'_>],
    size: usize,
    work: &mut Work,
    cache: &mut EventCache,
    key: Option<Vec<u64>>,
) -> Result<Root, EventError> {
    let first = &roots[0].1;
    if mode
        .iter()
        .filter(|d| switch_sign(d).is_some())
        .any(|d| margin(d, &first.left).is_negative())
    {
        return Err(EventError::Unresolved);
    }
    resolve_mode(roots.swap_remove(0).1, mode, size, work, cache, key)
}

fn resolve_mode(
    mut root: Root,
    mode: &[Device<'_>],
    size: usize,
    work: &mut Work,
    cache: &mut EventCache,
    key: Option<Vec<u64>>,
) -> Result<Root, EventError> {
    work.timed(|work| {
        // A repeat must have exactly the same excitations AND quadratures.
        // The bracket and the physical progress cursor always come from the
        // current event search. Never replay a prior time or a failed solve.
        let at = root.lo + (root.hi - root.lo) * 0.5;
        let key = key
            .filter(|_| {
                mode.iter().all(|d| match d.kind {
                    Kind::Sine(_, f, _) => (TAU * at * f).is_finite(),
                    _ => true,
                })
            })
            .map(|k| (k, mode.iter().filter_map(|d| root.source(d)).collect()));
        if let Some((branches, right)) = key.as_ref().and_then(|k| cache.limits.get(k)) {
            root.branches.clone_from(branches);
            root.right.clone_from(right);
            return Ok(root);
        }
        let root = if let Some(solver) = &mut cache.instant {
            let mut physical = mode.to_vec();
            let (out, _) = solver
                .solve(
                    &mut physical,
                    size,
                    Sample::step(at, at),
                    Some(&root),
                    &mut work.mode_candidate_visits,
                    || {
                        work.exact_delegations += 1;
                    },
                )
                .map_err(EventError::RightLimit)?;
            root.branches = physical
                .iter()
                .zip(mode)
                .enumerate()
                .filter_map(|(i, (r, l))| (r.conducting != l.conducting).then_some(i))
                .collect();
            root.right = out.values;
            root.sharing = out.sharing;
            root.slopes = out.slopes;
            root.winding_slopes = out.winding_slopes;
            root
        } else {
            work.exact_delegations += 1;
            certify_right(root, mode, size, work)?
        };
        if let Some(k) = key.filter(|_| root.sharing.is_empty()) {
            if cache.limits.len() >= 16 {
                cache.limits.clear();
            }
            cache
                .limits
                .insert(k, (root.branches.clone(), root.right.clone()));
        }
        Ok(root)
    })
}

fn certify_right(
    mut root: Root,
    mode: &[Device<'_>],
    size: usize,
    work: &mut Work,
) -> Result<Root, EventError> {
    use super::{System, audit, mode_search, rectifiers};
    let at = root.lo + (root.hi - root.lo) * 0.5;
    let sample = Sample::step(at, at);
    let mut system = System::new(size);
    let groups = rectifiers::groups(mode);
    system.contracted_nodes = groups
        .iter()
        .flat_map(rectifiers::Group::interior_nodes)
        .collect();
    let mut reduced = rectifiers::reduce(mode, &groups);
    let mut search = audit::Search::new(None, audit::Phase::accepted(sample));
    let derivatives = mode_search::select(
        &mut reduced,
        &mut system,
        sample,
        &groups,
        &mut search,
        mode_search::Seed::Current,
        0,
        Some(&root),
    );
    work.mode_candidate_visits += search.visits();
    let derivatives = derivatives.map_err(EventError::RightLimit)?;
    let mut physical = mode.to_vec();
    rectifiers::restore(
        &mut physical,
        &reduced,
        &groups,
        &mut system.rhs,
        derivatives.iter(),
    );
    root.branches = mode
        .iter()
        .zip(physical)
        .enumerate()
        .filter_map(|(j, (old, new))| (old.conducting != new.conducting).then_some(j))
        .collect();
    root.right = system.rhs;
    root.sharing = system.sharing;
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
    work: &mut Work,
) -> Option<Row> {
    work.exact_solves += 1;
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

pub(super) fn keeps_remainder(
    devices: &[Device<'_>],
    size: usize,
    sample: Sample,
    root: &Root,
    work: &mut Work,
    saved: Option<&mut Option<RemainderRows>>,
) -> Option<bool> {
    let key = super::right_limit::Prepared::key(sample);
    if let Some(rows) = saved.as_deref().and_then(Option::as_ref)
        && rows.sample == key
    {
        return rows.kept;
    }
    work.timed(|w| {
        w.exact_solves += 1;
        let kept = |x: Row| {
            devices
                .iter()
                .filter(|d| switch_sign(d).is_some())
                .all(|d| {
                    let value = margin(d, &x);
                    !value.is_negative()
                        && !(super::has_transformer(devices) && d.conducting && value.is_zero())
                })
        };
        if let Some(saved) = saved {
            let rows = rows_from(devices, size, sample, Some(root));
            let basis = eliminate(rows.clone());
            let kept = frozen_values(basis.clone()).map(kept);
            *saved = Some(RemainderRows {
                sample: key,
                kept,
                rows,
                basis,
            });
            kept
        } else {
            trial_from(devices, size, sample, Some(root)).map(kept)
        }
    })
}

/// Exact sign of the frozen mode at `t`: whether every rectifier inequality
/// still holds there. The step uses the accepted binary64 histories and
/// source samples of the interval, or the exact coordinates of `previous`.
/// `None` when the frozen rows have no solution.
pub(super) fn admissible_at(
    devices: &[Device<'_>],
    n: usize,
    start: f64,
    t: f64,
    previous: Option<&Root>,
    work: &mut Work,
) -> Option<bool> {
    let x = general_trial(devices, n, start, t, previous, work)?;
    Some(
        devices
            .iter()
            .filter(|d| switch_sign(d).is_some())
            .all(|d| !margin(d, &x).is_negative()),
    )
}
#[cfg(test)]
#[path = "commutation_tests.rs"]
mod tests;
