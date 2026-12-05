//! Interval certificate for one transverse exit of a fixed trapezoidal mode.
use super::multitone::{DrivenInterval, sin_range};
use super::*;
use crate::solver::audit::RootDelegation as Delegation;
use crate::solver::{
    constitutive::Scalar,
    cutsets::{Cuts, bounds::Bound},
    dependent::Reduction,
    reflected_coordinates::Coordinates,
    tie_cut,
};
use std::collections::VecDeque;

#[derive(Default)]
pub(in crate::solver) struct Cache {
    entries: VecDeque<Entry>,
    grid: Bound,
}

struct Entry {
    key: Vec<u64>,
    plan: Option<Plan>,
    seen_once: bool,
}

impl Cache {
    pub(in crate::solver) fn new(step: f64) -> Self {
        // The band is only a cache lookup criterion. The exact width of
        // each candidate must be enclosed by it.
        let radius = step / (1_u64 << 30) as f64;
        Self {
            grid: span((step - radius).next_down(), (step + radius).next_up()),
            ..Self::default()
        }
    }

    fn plan(&mut self, ds: &[Device], n: usize, work: &mut Work) -> Option<&Plan> {
        // Only mode coefficients and companion laws enter the structural key.
        let coefficients = || {
            ds.iter().filter_map(|d| {
                d.mode_coefficient()
                    .or_else(|| d.storage().map(|s| u64::from(s.slope.is_some())))
            })
        };
        if let Some(i) = self
            .entries
            .iter()
            .position(|e| e.key.iter().copied().eq(coefficients()))
        {
            let entry = &mut self.entries[i];
            if entry.seen_once {
                entry.plan = Plan::build(ds, n, work);
                entry.seen_once = false;
            }
            return entry.plan.as_ref();
        }
        if self.entries.len() == 24 {
            self.entries.pop_front();
        }
        let key = coefficients().collect();
        // A continuously commanded coefficient may never repeat. Do not
        // pay for a second elimination on the first visit to such a mode.
        let seen_once = ds
            .iter()
            .any(|d| matches!(d.kind, Kind::Resistance { input: Some(_), .. }));
        let plan = if seen_once {
            None
        } else {
            Plan::build(ds, n, work)
        };
        self.entries.push_back(Entry {
            key,
            plan,
            seen_once,
        });
        self.entries.back()?.plan.as_ref()
    }

    pub(in crate::solver) fn driven_interval(
        &mut self,
        ds: &[Device],
        n: usize,
        sample: Sample,
        origin: Option<&Root>,
        clock: Option<f64>,
        work: &mut Work,
    ) -> Option<DrivenInterval> {
        if !(sample.h > 0. && sample.h.is_finite()) {
            return None;
        }
        let grid = self.grid;
        let plan = self.plan(ds, n, work)?;
        if plan
            .coordinates
            .as_ref()
            .is_some_and(|c| !c.keeps_history(ds, origin))
        {
            return None;
        }
        let length = sample.h.next_up();
        let width = span(0., length);
        // A narrow band around the nominal grid width amortizes the
        // coefficient bounds. Other widths and exact event origins keep
        // using the full transfer certificate.
        if plan.coordinates.is_none()
            && origin.is_none()
            && plan.inputs.len() + 2 * plan.frequencies.len() <= 16
            && grid.lo <= sample.h.next_down()
            && length <= grid.hi
            && let Some(sweep) = plan.grid.get_or_init(|| GridSweep::build(plan, grid))
        {
            let input_count = plan.inputs.len();
            // Small pencils need only their current history and one
            // enclosed phase pair per frequency. Fill those coordinates
            // once without allocating or binding any polynomials.
            let mut coordinates = [Bound::default(); 16];
            let (inputs, phases) = coordinates.split_at_mut(input_count);
            for (out, &input) in inputs.iter_mut().zip(&plan.inputs) {
                *out = input.read(ds);
            }
            for (pair, &f) in phases.chunks_exact_mut(2).zip(&plan.frequencies) {
                let (sine, cosine) =
                    crate::solver::cutsets::bounds::unit_phase(f, sample.interval_start);
                pair.copy_from_slice(&[sine, cosine]);
            }
            let inputs = &coordinates[..input_count];
            // Tight point evaluations are needed only for a certified
            // endpoint contact whose descending margin could leave at a
            // clock boundary. Use absolute phase to avoid adding the
            // start-phase enclosure width to a near-zero terminal value.
            let clock_points = std::cell::OnceCell::new();
            let at_clock = |form: &[Vec<Bound>]| {
                let bounds = clock_points
                    .get_or_init(|| {
                        let clock = clock?;
                        let lower = (clock - 0.75 * crate::solver::CLOCK_EPSILON * clock).next_up();
                        if !(same_clock_time(clock, sample.time)
                            && sample.interval_start < lower
                            && lower < sample.time
                            && (sample.time - lower).next_up() <= ROOT_TIME_TOLERANCE
                            && (lower - sample.interval_start).next_down() >= grid.lo
                            && same_clock_time(lower, clock))
                        {
                            return None;
                        }
                        Some([lower, sample.time].map(|time| {
                            let h = time - sample.interval_start;
                            let h = span(h.next_down(), h.next_up());
                            let x = inputs
                                .iter()
                                .copied()
                                .chain(plan.frequencies.iter().flat_map(|&f| {
                                    let (sin, cos) =
                                        crate::solver::cutsets::bounds::unit_phase(f, time);
                                    [sin, cos]
                                }))
                                .collect::<Vec<_>>();
                            (h, x)
                        }))
                    })
                    .as_ref()?;
                let eval = |(h, x): &(Bound, Vec<Bound>)| {
                    form.iter().rev().fold(Bound::raw(0.), |v, row| {
                        v * *h
                            + row
                                .iter()
                                .zip(x)
                                .fold(Bound::raw(0.), |sum, (&c, &x)| sum + c * x)
                    })
                };
                let before = eval(&bounds[0]);
                let after = eval(&bounds[1]);
                if !before.finite() || !after.finite() {
                    return None;
                }
                if after.lo >= 0. {
                    Some(false)
                } else if before.lo >= 0. && after.hi < 0. {
                    Some(true)
                } else {
                    None
                }
            };
            if let Some(verdict) =
                sweep.certify(plan, &coordinates, clock.map(|_| at_clock), sample.time)
            {
                return Some(verdict);
            }
        }
        let Some(phases) =
            Phases::enclosed(&plan.frequencies, sample.interval_start, length, ds, origin)
        else {
            return None;
        };
        let inputs: Option<Vec<_>> = plan
            .inputs
            .iter()
            .map(|input| {
                if let (Input::State(i), Some(root)) = (input, origin) {
                    return root.storage(&ds[*i]).as_ref().map(enclosing);
                }
                Some(input.read(ds))
            })
            .collect();
        let Some(inputs) = inputs.filter(|inputs| inputs.iter().all(|v| v.finite())) else {
            return None;
        };
        let det = polynomial(&plan.det, width);
        if !(det.finite() && det.lo > 0.) {
            return None;
        }
        // First bound the polynomial over the entire interval. Compute
        // derivative jets only for margins this coarse check cannot prove.
        let phase_bounds: Vec<_> = phases
            .0
            .iter()
            .flat_map(|&(initial, rate)| {
                let radius = initial.iter().fold(Bound::raw(0.), |sum, b| {
                    sum + Bound::raw(b.lo.abs().max(b.hi.abs()))
                });
                let spread = span(-length, length) * rate * radius;
                initial.map(|v| v + spread)
            })
            .collect();
        let mut dc_exit = false;
        let mut keeps = |form: &[Vec<Bound>]| {
            let bound = form.iter().rev().fold(Bound::raw(0.), |acc, row| {
                width * acc
                    + row
                        .iter()
                        .zip(inputs.iter().chain(&phase_bounds))
                        .fold(Bound::raw(0.), |sum, (&a, &b)| sum + a * b)
            });
            if bound.finite() && bound.lo > 0. {
                return true;
            }
            let margin = bind(form, &inputs);
            if margin.keeps(&phases, length) {
                return true;
            }
            if plan.frequencies.is_empty() {
                let rate = margin.jet(&phases, width).0[1];
                let left = margin.jet(&phases, Bound::raw(0.)).0[0];
                let right = margin.jet(&phases, span(sample.h.next_down(), length)).0[0];
                if rate.finite()
                    && left.finite()
                    && right.finite()
                    && rate.hi < 0.
                    && left.lo >= 0.
                    && right.hi < 0.
                {
                    dc_exit = true;
                    return true;
                }
            }
            false
        };
        let exact = std::cell::OnceCell::new();
        let keeps_from_event = |margin: &Transfer| {
            let Some(root) = origin else {
                return false;
            };
            let [_, slope, _] = margin.bind(&inputs).jet(&phases, width).0;
            if !slope.finite() || slope.lo < 0. || (plan.coordinates.is_some() && slope.lo == 0.) {
                return false;
            }
            // An outward interval may lose an exact equality at h=0.
            // Reuse the accepted event coordinates in that coefficient.
            let initial = exact.get_or_init(|| plan.origin_inputs(ds, root));
            initial
                .as_ref()
                .is_some_and(|x| !crate::solver::right_limit::dot(&margin.initial, x).is_negative())
        };
        let ordered = plan
            .margins
            .iter()
            .all(|m| m.zero || keeps(&m.coefficients) || keeps_from_event(m))
            && plan.cuts.iter().all(|(_, form)| keeps(form));
        ordered.then_some(if dc_exit {
            DrivenInterval::ExitBefore {
                lower: sample.interval_start,
                upper: sample.time,
                witness: sample.time,
            }
        } else {
            DrivenInterval::Clear
        })
    }

    pub(in crate::solver) fn clock_departure(
        &mut self,
        ds: &[Device],
        n: usize,
        sample: Sample,
        work: &mut Work,
    ) -> Option<()> {
        if crate::solver::has_transformer(ds) {
            return None;
        }
        let before = clock_departure_left(sample.interval_start, sample.time)?;
        let plan = self.plan(ds, n, work)?;
        if !plan.absolute_phase {
            return None;
        }
        let length = sample.h.next_up();
        let width = span(0., length);
        let det = polynomial(&plan.det, width);
        if !det.finite() || det.lo <= 0. {
            return None;
        }
        let phases = Phases::enclosed(&plan.frequencies, sample.interval_start, length, ds, None)?;
        let inputs: Vec<_> = plan.inputs.iter().map(|input| input.read(ds)).collect();
        let forms = plan
            .margins
            .iter()
            .filter(|m| !m.zero)
            .map(|m| &m.coefficients)
            .chain(plan.cuts.iter().map(|(_, form)| form));
        let mut exit = None;
        for form in forms {
            if bind(form, &inputs).keeps(&phases, length) {
                continue;
            }
            let nonzero = |c: Bound| c.lo != 0. || c.hi != 0.;
            let mut active = (0..form[0].len()).filter(|&i| form.iter().any(|row| nonzero(row[i])));
            let i = active.next()?;
            let k = i.checked_sub(inputs.len())?;
            if active.next().is_some() || exit.is_some_and(|j| j != i) {
                return None;
            }
            let first = form.iter().position(|row| nonzero(row[i]))?;
            let factor = form[first..]
                .iter()
                .rev()
                .fold(Bound::raw(0.), |p, row| p * width + row[i]);
            let f = plan.frequencies[k / 2];
            let turns = (Bound::raw(sample.time) + -Bound::raw(before)) * Bound::raw(f.abs());
            if !factor.finite() || !turns.finite() || turns.hi >= 0.5 {
                return None;
            }
            let phase = |t| {
                let (sin, cos) = crate::solver::cutsets::bounds::unit_phase(f, t);
                [sin, cos][k % 2]
            };
            if (factor * phase(before)).lo > 0. && (factor * phase(sample.time)).hi < 0. {
                exit = Some(i);
            } else {
                return None;
            }
        }
        exit.map(|_| ())
    }

    pub(super) fn isolate(
        &mut self,
        ds: &[Device],
        n: usize,
        start: f64,
        end: f64,
        origin: Option<&Root>,
        work: &mut Work,
    ) -> Result<Option<Isolated>, Delegation> {
        if origin.is_some()
            || ds.iter().any(|d| {
                d.winding_history.as_ref().is_some_and(|h| {
                    h.slope.is_some() != d.storage().is_some_and(|s| s.slope.is_some())
                })
            })
        {
            return Err(Delegation::History);
        }
        // The reduced transfer certifies an interval. Reconstruct reflected
        // event states and any simultaneous contacts with the exact pencil.
        if crate::solver::has_transformer(ds) {
            return Err(Delegation::Structure);
        }
        let plan = self.plan(ds, n, work).ok_or(Delegation::Structure)?;
        let length = q(end) - q(start);
        let phases = Phases::new(&plan.frequencies, start, &length).ok_or(Delegation::Phase)?;
        let inputs: Vec<_> = plan.inputs.iter().map(|input| input.read(ds)).collect();
        if inputs.iter().any(|b| !b.finite()) {
            return Err(Delegation::Structure);
        }
        let margins: Vec<_> = plan.margins.iter().map(|m| m.bind(&inputs)).collect();
        let length = float(&length);
        let first = margins
            .iter()
            .enumerate()
            .filter_map(|(i, m)| secant(m, &phases, length, work).map(|h| (i, h)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, h)) = first else {
            // A speculative line-zero probe can keep every margin. The same
            // prefix certificate then excludes an exit over the entire probe.
            // A zero-current conducting label can still leave the minimum
            // norm through a cut. Delegate its representative to the pencil.
            let upper = length.next_up();
            let det = polynomial(&plan.det, span(0., upper));
            if det.finite()
                && det.lo > 0.
                && !plan.margins.iter().any(|m| m.zero && ds[m.exit].conducting)
                && margins
                    .iter()
                    .zip(&plan.margins)
                    .all(|(m, transfer)| transfer.zero || m.keeps(&phases, upper))
            {
                return Ok(None);
            }
            return Err(Delegation::Bracket);
        };
        let radius = 0.48 * ROOT_TIME_TOLERANCE;
        let (l, r) = (h - radius, h + radius);
        let m = &margins[i];
        if plan.margins[i].tied && !plan.single_voltage_coordinate {
            return Err(Delegation::Tie);
        }
        if !(0. < l
            && r < length.next_down()
            && m.jet(&phases, Bound::raw(l)).0[0].lo > 0.
            && m.jet(&phases, Bound::raw(r)).0[0].hi < 0.)
        {
            return Err(Delegation::Bracket);
        }
        let start_q = q(start);
        let time = float(&(&start_q + q(h)));
        let lo = enclosing(&(&start_q + q(l))).lo;
        let hi = enclosing(&(&start_q + q(r))).hi;
        if same_clock_time(lo, start)
            || same_clock_time(hi, end)
            || (hi - lo).next_up() > ROOT_TIME_TOLERANCE
        {
            return Err(Delegation::Bracket);
        }
        let interval = span(0., r);
        let denominator = polynomial(&plan.det, interval);
        let derivative = m.jet(&phases, interval).0[1];
        if !(denominator.finite()
            && denominator.lo > 0.
            && derivative.finite()
            && derivative.hi < 0.
            && margins.iter().enumerate().all(|(j, m)| {
                let other = &plan.margins[j];
                other.zero || other.surface == plan.margins[i].surface || m.keeps(&phases, r)
            }))
        {
            return Err(Delegation::Order);
        }
        // A conducting cut can lose its minimum-norm representative while
        // its current stays zero. Prove the cut gradients through the far
        // side of the bracket before accepting an ordinary margin's exit.
        if plan
            .cuts
            .iter()
            .any(|(_, form)| !bind(form, &inputs).keeps(&phases, r))
        {
            return Err(Delegation::Order);
        }
        // In a single-coordinate affine pencil, a zero transfer is a
        // structural identity and a proportional transfer has the same exit.
        // Recovery verifies both equalities before the exact right limit
        // chooses the representative. Keep enclosing controls for other ties.
        if !plan.single_voltage_coordinate && plan.margins.iter().any(|m| m.zero) {
            return Err(Delegation::Tie);
        }
        let exit = plan.margins[i].exit;
        let sample = Sample {
            h,
            ..Sample::step(time, start)
        };
        let (left, tones) = plan
            .recover(ds, n, sample, m, &plan.margins[i], &phases, work)
            .ok_or(Delegation::Recovery)?;
        Ok(Some(Isolated {
            root: Root {
                lo,
                hi,
                display_time: time,
                elapsed: q(h),
                relative_start: Some(start),
                left,
                tones,
                sources: vec![],
                phase: None,
                position: None,
                right: vec![],
                sharing: vec![],
                branches: vec![],
                arrival_changes: vec![],
                slopes: vec![],
                winding_slopes: vec![],
            },
            exit,
            simultaneous: vec![],
            controls: vec![],
            homogeneous: vec![],
            phase_controls: vec![],
        }))
    }
}

pub(super) fn clock_departure_left(start: f64, end: f64) -> Option<f64> {
    let left = (start - 0.75 * crate::solver::CLOCK_EPSILON * start).next_up();
    (left < start && same_clock_time(left, start) && (end - left).next_up() <= ROOT_TIME_TOLERANCE)
        .then_some(left)
}

#[derive(Clone, Copy)]
enum Input {
    State(usize),
    Slope(usize),
    Dc(usize),
}

impl Input {
    fn read(self, ds: &[Device]) -> Bound {
        match self {
            Self::State(i) => ds[i].winding_history.as_ref().map_or_else(
                || Bound::raw(ds[i].storage().unwrap().state),
                |history| enclosing(&history.current),
            ),
            Self::Slope(i) => ds[i]
                .winding_history
                .as_ref()
                .and_then(|h| h.slope.as_ref())
                .map_or_else(
                    || Bound::raw(ds[i].storage().unwrap().slope.unwrap_or(0.)),
                    enclosing,
                ),
            Self::Dc(i) => match ds[i].kind {
                Kind::Dc(v) => Bound::raw(v),
                _ => unreachable!(),
            },
        }
    }

    fn stamp(self, ds: &[Device], sample: Sample) -> (usize, Q) {
        match self {
            Self::Dc(i) => (ds[i].branch(), -Q::one()),
            Self::State(i) | Self::Slope(i) => {
                let mut storage = ds[i].storage().unwrap();
                let state = if matches!(self, Self::State(_)) {
                    Q::one()
                } else {
                    Q::zero()
                };
                storage.slope = storage
                    .slope
                    .map(|_| f64::from(matches!(self, Self::Slope(_))));
                (ds[i].branch(), -storage.exact_history(sample, state))
            }
        }
    }
}

struct Plan {
    grid: std::cell::OnceCell<Option<GridSweep>>,
    absolute_phase: bool,
    reduction: Reduction,
    coordinates: Option<Coordinates>,
    frequencies: Vec<f64>,
    phase_rhs: Vec<Vec<[Q; 2]>>,
    inputs: Vec<Input>,
    det: Vec<Bound>,
    margins: Vec<Transfer>,
    cuts: Vec<(tie_cut::Cut, Vec<Vec<Bound>>)>,
    // One voltage history and one source value, with no differentiated
    // voltage constraints. Recovery checks the rank after imposing the exit
    // equality in place of the source coordinate.
    single_voltage_coordinate: bool,
}

/// Each row acts on the accepted history and the start phase. Endpoint,
/// derivative and curvature enclosures share the same fixed-mode pencil.
struct GridSweep {
    weight: Bound,
    forms: Vec<GridForm>,
}

struct GridForm {
    terms: Vec<(usize, [Bound; 5])>,
    clock_factor: Option<usize>,
}

impl GridSweep {
    fn build(plan: &Plan, grid: Bound) -> Option<Self> {
        // A singular zero-width companion can anchor the phase in the
        // accepted source sample. Keep the general certificate for it.
        if !plan.absolute_phase && !plan.frequencies.is_empty() {
            return None;
        }
        let width = span(0., grid.hi);
        let det = polynomial(&plan.det, width);
        if !(det.finite() && det.lo > 0.) {
            return None;
        }
        let unit = Bound::raw(1.);
        let zero = Bound::raw(0.);
        let rates: Vec<_> = plan
            .frequencies
            .iter()
            .map(|&f| {
                let rate = Bound::raw(f) * span(TAU.next_down(), TAU.next_up());
                let angle = rate * width;
                (angle.finite() && angle.lo.abs().max(angle.hi.abs()) <= 0.1).then_some(rate)
            })
            .collect::<Option<_>>()?;
        let forms = plan
            .margins
            .iter()
            .filter(|m| !m.zero)
            .map(|m| &m.coefficients)
            .chain(plan.cuts.iter().map(|(_, f)| f))
            .map(|form| {
                let column = |j| form.iter().map(|row| row[j]).collect::<Vec<_>>();
                let mut active = (0..form[0].len())
                    .filter(|&j| form.iter().any(|r| r[j].lo != 0. || r[j].hi != 0.));
                // A nonvanishing polynomial times one phase component
                // has exactly the zeros of that component in the clock cell.
                let clock_factor = active.next().filter(|&j| {
                    if j < plan.inputs.len() || active.next().is_some() {
                        return false;
                    }
                    let factor = polynomial(&column(j), grid);
                    factor.finite() && (factor.lo > 0. || factor.hi < 0.)
                });
                let terms = (0..form[0].len())
                    .filter_map(|j| {
                        let at = |h| {
                            if j < plan.inputs.len() {
                                return Jet::polynomial(&column(j), h);
                            }
                            let k = j - plan.inputs.len();
                            let phase = if k % 2 == 0 {
                                [unit, zero]
                            } else {
                                [zero, unit]
                            };
                            let response = Phases(vec![(phase, rates[k / 2])]);
                            let base = plan.inputs.len() + k / 2 * 2;
                            let mut jet = [zero; 3];
                            for (i, phase) in response.jets(h).enumerate() {
                                let term = Jet::polynomial(&column(base + i), h).product(phase);
                                for (a, b) in jet.iter_mut().zip(term.0) {
                                    *a = *a + b;
                                }
                            }
                            Jet(jet)
                        };
                        let [value, slope, curvature] = at(width).0;
                        let row = [form[0][j], at(grid).0[0], slope, curvature, value];
                        (!row.iter().all(|b| b.lo == 0. && b.hi == 0.)).then_some((j, row))
                    })
                    .collect();
                GridForm {
                    terms,
                    clock_factor,
                }
            })
            .collect();
        Some(Self {
            weight: width * width / Bound::raw(8.),
            forms,
        })
    }

    fn certify(
        &self,
        plan: &Plan,
        inputs: &[Bound],
        clock: Option<impl Fn(&[Vec<Bound>]) -> Option<bool>>,
        end: f64,
    ) -> Option<DrivenInterval> {
        let mut crosses = false;
        let mut clock_contact = None;
        let coefficients = plan
            .margins
            .iter()
            .filter(|m| !m.zero)
            .map(|m| &m.coefficients)
            .chain(plan.cuts.iter().map(|(_, form)| form));
        for (form, coefficients) in self.forms.iter().zip(coefficients) {
            let dot = |k| {
                form.terms
                    .iter()
                    .fold(Bound::raw(0.), |sum, &(j, row)| sum + row[k] * inputs[j])
            };
            let mut lower = 0.;
            for &(j, row) in &form.terms {
                let c = row[4];
                let x = inputs[j];
                let product = |a: f64| a.mul_add(if a >= 0. { x.lo } else { x.hi }, lower);
                lower = if x.lo == x.hi {
                    (if x.lo >= 0. { c.lo } else { c.hi }).mul_add(x.lo, lower)
                } else {
                    product(c.lo).min(product(c.hi))
                };
                if !lower.is_finite() || !c.finite() || !x.finite() {
                    lower = f64::NEG_INFINITY;
                    break;
                }
                lower = lower.next_down();
            }
            if lower > 0. {
                continue;
            }
            let left = dot(0);
            let right = dot(1);
            let rate = dot(2);
            if !left.finite() || !right.finite() || !rate.finite() {
                return None;
            }
            if rate.lo >= 0. && left.lo >= 0. || rate.hi <= 0. && right.lo > 0. {
                continue;
            }
            if rate.hi < 0. && left.lo >= 0. {
                if let Some(at_clock) = &clock {
                    if let Some(event) = at_clock(coefficients) {
                        if event {
                            if let Some(previous) = clock_contact
                                && (form.clock_factor.is_none() || previous != form.clock_factor)
                            {
                                return None;
                            }
                            clock_contact = Some(form.clock_factor);
                        }
                        continue;
                    }
                }
                if right.hi < 0. {
                    crosses = true;
                    continue;
                }
            }
            let curvature = dot(3);
            let loss = self.weight * span(0., curvature.hi.max(0.));
            if !curvature.finite()
                || !loss.finite()
                || (left.lo.min(right.lo) - loss.hi).next_down() <= 0.
            {
                return None;
            }
        }
        Some(if crosses {
            DrivenInterval::ExitBefore {
                lower: f64::NEG_INFINITY,
                upper: end,
                witness: end,
            }
        } else if clock_contact.is_some() {
            DrivenInterval::AtClock
        } else {
            DrivenInterval::Clear
        })
    }
}

struct Transfer {
    exit: usize,
    surface: usize,
    tied: bool,
    // An exact zero for every history and phase input of this fixed mode.
    zero: bool,
    // Exact zero-width coefficient for an event history.
    initial: Row,
    // Power of h, then history inputs followed by the phase inputs.
    coefficients: Vec<Vec<Bound>>,
}

impl Transfer {
    fn bind(&self, inputs: &[Bound]) -> MarginForm {
        bind(&self.coefficients, inputs)
    }
}

fn bind(coefficients: &[Vec<Bound>], inputs: &[Bound]) -> MarginForm {
    let mut form = vec![vec![]; 1 + coefficients[0].len() - inputs.len()];
    for row in coefficients {
        let dc = inputs
            .iter()
            .zip(row)
            .fold(Bound::raw(0.), |s, (&v, &c)| s + v * c);
        for (p, coefficient) in form
            .iter_mut()
            .zip(std::iter::once(dc).chain(row[inputs.len()..].iter().copied()))
        {
            p.push(coefficient);
        }
    }
    MarginForm(form)
}

fn exit_row(d: &Device, width: usize) -> Row {
    let mut row = vec![Q::zero(); width];
    if d.conducting {
        row[d.branch()] = q(switch_sign(d).unwrap());
    } else {
        let sign = q(switch_sign(d).unwrap());
        if let Some(p) = d.p {
            row[p] -= &sign;
        }
        if let Some(n) = d.n {
            row[n] += &sign;
        }
    }
    row
}

impl Plan {
    fn origin_inputs(&self, ds: &[Device], root: &Root) -> Option<Row> {
        let mut inputs: Row = self
            .inputs
            .iter()
            .map(|input| match *input {
                Input::State(i) => root.storage(&ds[i]),
                _ => {
                    let b = input.read(ds);
                    // Winding derivatives can have a wider enclosure than
                    // a single binary64 value. Delegate that exact history.
                    if let Input::Slope(i) = *input
                        && let Some(slope) =
                            ds[i].winding_history.as_ref().and_then(|h| h.slope.clone())
                        && self.coordinates.is_some()
                    {
                        Some(slope)
                    } else {
                        (b.lo == b.hi).then(|| q(b.value))
                    }
                }
            })
            .collect::<Option<_>>()?;
        for &frequency in &self.frequencies {
            let d = ds
                .iter()
                .find(|d| matches!(d.kind, Kind::Sine(a,f) if a!=0. && f==frequency))?;
            let Kind::Sine(a, _) = d.kind else {
                unreachable!()
            };
            let (v, c) = root.source(d)?;
            inputs.extend([v / q(a), c / q(a)]);
        }
        Some(inputs)
    }

    fn build(ds: &[Device], n: usize, work: &mut Work) -> Option<Self> {
        let frequencies = frequencies(ds);
        let reduction = Reduction::build(ds, n);
        let sample = Sample::step(1., 0.);
        let differentiated = crate::solver::dependent::active(ds, sample);
        let coordinates = crate::solver::has_transformer(ds).then(|| Coordinates::build(ds, n));
        if coordinates.is_some() && (differentiated || !frequencies.is_empty()) {
            return None;
        }
        let selected = match &coordinates {
            Some(c) => Some(c.projection(ds, &rows(ds, n, sample), sample)?),
            None => None,
        };
        let mut inputs = Vec::new();
        let mut windings = Vec::new();
        let mut storage = 0;
        let mut exits = Vec::new();
        for (i, d) in ds.iter().enumerate() {
            if let Some(s) = d.storage() {
                storage += 1;
                inputs.push(Input::State(i));
                if s.slope.is_some() {
                    inputs.push(Input::Slope(i));
                }
                if winding(d) {
                    windings.push(d.branch());
                }
            } else if matches!(d.kind, Kind::Dc(_)) {
                inputs.push(Input::Dc(i));
            }
            if switch_sign(d).is_some() {
                exits.push(i);
            }
        }
        // Bound one-time and retained work for large or high-order modes.
        let order = storage
            - if differentiated { reduction.rank() } else { 0 }
            - coordinates.as_ref().map_or(0, Coordinates::rank);
        let dimension = selected.as_ref().map_or(n, |p| p.columns.len());
        if n > 64
            || (coordinates.is_some() && dimension > 43)
            || order > if coordinates.is_some() { 8 } else { 6 }
            || exits.is_empty()
            || (frequencies.is_empty() && windings.is_empty())
        {
            return None;
        }
        let count = order + 1;
        let width = inputs.len() + 2 * frequencies.len();
        let phase_rhs: Vec<_> = frequencies
            .iter()
            .map(|&f| phase_rows(ds, n, &reduction, differentiated, f))
            .collect();
        let mut det = vec![Q::zero(); count];
        // Include every conducting cut for the interval check. Keeping cuts
        // even when a blocking inequality forbids translation is conservative.
        let cuts = if coordinates.is_some() {
            Vec::new()
        } else {
            tie_cut::positive_step_cuts(ds, |i| ds[i].conducting)?
        };
        let mut exits_rows: Vec<_> = exits.iter().map(|&i| exit_row(&ds[i], n)).collect();
        for cut in &cuts {
            let mut row = vec![Q::zero(); n];
            cut.stamp_gradient(&mut row);
            exits_rows.push(row);
        }
        let mut forms = vec![vec![vec![Q::zero(); width]; count]; exits_rows.len()];
        for k in 1..=count {
            let sample = Sample::step(k as f64, 0.);
            let mut matrix = if let Some(c) = &coordinates {
                c.normalized_pencil(ds, sample, n, q(k as f64))
            } else {
                rows(ds, n, sample)
            };
            for row in &mut matrix {
                row[n] = Q::zero();
                row.resize(n + 1 + width, Q::zero());
            }
            for (j, input) in inputs.iter().enumerate() {
                if coordinates.is_some() {
                    match *input {
                        Input::State(i) if winding(&ds[i]) => {
                            if let Some(p) = ds[i].p {
                                matrix[p][n + 1 + j] = Q::one();
                            }
                            if let Some(q) = ds[i].n {
                                matrix[q][n + 1 + j] = -Q::one();
                            }
                            continue;
                        }
                        Input::Slope(i) if winding(&ds[i]) => {
                            matrix[ds[i].branch()][n + 1 + j] = q(ds[i].storage()?.scale);
                            continue;
                        }
                        _ => {}
                    }
                }
                let (row, c) = input.stamp(ds, sample);
                matrix[row][n + 1 + j] = c;
            }
            if differentiated {
                reduction.apply(ds, &mut matrix, |_| Q::zero(), -1.);
            }
            for (j, phase) in phase_rhs.iter().enumerate() {
                for (row, [sine, quadrature]) in matrix.iter_mut().zip(phase) {
                    row[n + 1 + inputs.len() + 2 * j] = sine.clone();
                    row[n + 2 + inputs.len() + 2 * j] = quadrature.clone();
                }
            }
            if let Some(p) = &selected {
                matrix = p
                    .rows
                    .iter()
                    .map(|&i| {
                        p.columns
                            .iter()
                            .copied()
                            .chain(n..=n + width)
                            .map(|j| matrix[i][j].clone())
                            .collect()
                    })
                    .collect();
            } else {
                for &i in &windings {
                    for c in &mut matrix[i] {
                        *c *= q(k as f64);
                    }
                }
            }
            work.pencil_assemblies += 1;
            work.determinants += 1;
            let determinant =
                departure::determinant(matrix.iter().map(|r| r[..=dimension].to_vec()).collect());
            if determinant.is_zero() {
                return None;
            }
            let weights: Row = departure::basis(k, count)
                .into_iter()
                .map(|w| w * &determinant)
                .collect();
            for (c, w) in det.iter_mut().zip(&weights) {
                *c += w;
            }
            // Solve the transposed equations for margin functionals only.
            // Multiplying each functional by the symbolic RHS gives every
            // input's margin numerator at this interpolation point.
            let mut basis = vec![None; dimension + exits_rows.len()];
            work.exact_solves += 1;
            for j in 0..dimension {
                let physical = selected.as_ref().map_or(j, |p| p.columns[j]);
                let row = matrix
                    .iter()
                    .map(|r| r[j].clone())
                    .chain(exits_rows.iter().map(|r| -&r[physical]))
                    .collect();
                if insert(&mut basis, row)? >= dimension {
                    return None;
                }
            }
            for (j, form) in forms.iter_mut().enumerate() {
                for c in 0..width {
                    let transfer: Q = basis[..dimension]
                        .iter()
                        .zip(&matrix)
                        .filter_map(|(t, row)| {
                            let t = &t.as_ref()?[dimension + j];
                            (!t.is_zero() && !row[dimension + 1 + c].is_zero())
                                .then(|| t * &row[dimension + 1 + c])
                        })
                        .sum();
                    for (row, weight) in form.iter_mut().zip(&weights) {
                        row[c] += &transfer * weight;
                    }
                }
            }
        }
        let rank = det.iter().position(|v| !v.is_zero())?;
        if rank != 0 && !frequencies.is_empty() && !Reduction::sine_loop(ds, n) {
            // The exact single-tone path can anchor a singular zero-length
            // pencil at the accepted source rather than at absolute phase.
            return None;
        }
        let sign = det[rank].signum();
        let det: Vec<_> = det[rank..]
            .iter()
            .map(|v| enclosing(&(v * &sign)))
            .collect();
        let mut surfaces = Vec::new();
        let cuts: Vec<_> = cuts
            .into_iter()
            .zip(forms.split_off(exits.len()))
            .filter(|(_, form)| form.iter().flatten().any(|v| !v.is_zero()))
            .map(|(cut, form)| {
                let coefficients: Vec<Vec<_>> = form
                    .iter()
                    .map(|row| row.iter().map(|c| enclosing(&(c * &sign))).collect())
                    .collect();
                (cut, coefficients)
            })
            .collect();
        let mut margins: Vec<_> = exits
            .into_iter()
            .zip(forms)
            .map(|(exit, form)| {
                let zero = form.iter().flatten().all(Zero::is_zero);
                let degree = form
                    .iter()
                    .position(|r| r.iter().any(|v| !v.is_zero()))
                    .unwrap_or(count - 1);
                // Series rectifiers can have exactly the same oriented
                // current. Compare their full transfer forms before
                // rounding, including all independent RHS columns.
                let divisor = form[degree..]
                    .iter()
                    .flatten()
                    .find(|c| !c.is_zero())
                    .map_or_else(Q::one, Signed::abs);
                let canonical: Vec<Row> = form[degree..]
                    .iter()
                    .map(|r| r.iter().map(|c| c * &sign / &divisor).collect())
                    .collect();
                let coefficients = canonical
                    .iter()
                    .map(|r| r.iter().map(enclosing).collect())
                    .collect();
                let initial = canonical[0].clone();
                let surface = surfaces
                    .iter()
                    .position(|form| form == &canonical)
                    .unwrap_or_else(|| {
                        let i = surfaces.len();
                        surfaces.push(canonical);
                        i
                    });
                Transfer {
                    exit,
                    surface,
                    tied: false,
                    zero,
                    initial,
                    coefficients,
                }
            })
            .collect();
        if coordinates.is_some() && margins.iter().any(|m| m.zero) {
            return None;
        }
        for i in 0..margins.len() {
            if margins
                .iter()
                .enumerate()
                .any(|(j, m)| i != j && m.surface == margins[i].surface)
            {
                // A shared current may leave several rectifier labels tied.
                // Opening a winding cut fixes the common storage current by
                // KCL. Without that constraint, let exact isolation certify
                // the tied labels across its enclosing control states.
                let exit = margins[i].exit;
                margins[i].tied = !ds[exit].conducting || windings.is_empty() || {
                    let mut opened = ds.to_vec();
                    opened[exit].conducting = false;
                    !Cuts::build(&opened, n).adds_constraint(Cuts::build(ds, n))
                };
            }
        }
        if det
            .iter()
            .chain(margins.iter().flat_map(|m| m.coefficients.iter().flatten()))
            .chain(cuts.iter().flat_map(|(_, form)| form.iter().flatten()))
            .any(|b| !b.finite())
        {
            return None;
        }
        let single_voltage_coordinate =
            storage == 1 && windings.is_empty() && reduction.rank() == 0 && frequencies.len() == 1;
        Some(Self {
            grid: Default::default(),
            absolute_phase: rank == 0,
            single_voltage_coordinate,
            reduction,
            coordinates,
            frequencies,
            phase_rhs,
            inputs,
            det,
            margins,
            cuts,
        })
    }

    fn recover(
        &self,
        ds: &[Device],
        n: usize,
        sample: Sample,
        margin_form: &MarginForm,
        transfer: &Transfer,
        phases: &Phases,
        work: &mut Work,
    ) -> Option<(Row, Vec<(f64, Q, Q)>)> {
        let exit = transfer.exit;
        let mut original = rows(ds, n, sample);
        for d in ds.iter().filter(|d| matches!(d.kind, Kind::Sine(..))) {
            original[d.branch()][n] = Q::zero();
        }
        let differentiated = crate::solver::dependent::active(ds, sample);
        if differentiated {
            self.reduction.apply(ds, &mut original, |_| Q::zero(), -1.);
        }
        let mut tones = Vec::new();
        let left = if self.frequencies.is_empty() {
            // The most sensitive winding RHS supplies the pivot. Prefer
            // replacing the equation whose removal best conditions the
            // imposed current/voltage equality.
            let row = self
                .inputs
                .iter()
                .enumerate()
                .filter_map(|(j, i)| {
                    let Input::State(i) = *i else { return None };
                    let d = &ds[i];
                    let s = d.storage()?;
                    if s.variable != Variable::Current {
                        return None;
                    }
                    let gain = transfer
                        .coefficients
                        .iter()
                        .rev()
                        .fold(0_f64, |v, r| v.mul_add(sample.h, r[j].value));
                    Some((d.branch(), (gain / s.scale).abs()))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))?
                .0;
            let mut matrix = original.clone();
            matrix[row] = exit_row(&ds[exit], n + 1);
            work.exact_solves += 1;
            solve_unique(matrix)?
        } else {
            let time = q(sample.interval_start);
            let h = q(sample.h);
            let coordinates: Vec<_> = self
                .frequencies
                .iter()
                .flat_map(|&f| {
                    let turns = (&time + &h) * q(f);
                    [turns.clone(), turns + q(0.25)].map(|t| {
                        let (lo, hi) = sin_range(&t, 112);
                        (&lo + &hi) / q(2.)
                    })
                })
                .collect();
            let pivot = margin_form.0[1..]
                .iter()
                .enumerate()
                .filter_map(|(k, p)| {
                    let b = polynomial(p, Bound::raw(sample.h));
                    (b.lo > 0. || b.hi < 0.).then_some((k, b.value.abs()))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))?
                .0;
            let mut matrix = original.clone();
            for (i, row) in matrix.iter_mut().enumerate() {
                let mut rhs = row.pop()?;
                for (k, c) in coordinates.iter().enumerate().filter(|&(k, _)| k != pivot) {
                    rhs += &self.phase_rhs[k / 2][i][k % 2] * c;
                }
                row.push(self.phase_rhs[pivot / 2][i][pivot % 2].clone());
                row.push(rhs);
            }
            matrix.push(exit_row(&ds[exit], n + 2));
            work.exact_solves += 1;
            let mut left = solve_unique(matrix)?;
            let mut coordinates = coordinates;
            coordinates[pivot] = left.pop()?;
            let true_phase: Vec<_> = phases.jets(Bound::raw(sample.h)).map(|j| j.0[0]).collect();
            // The true phase and the recovered phase must both satisfy the
            // original rows to the same normalized residual tolerance.
            let values: Vec<_> = left.iter().map(float).collect();
            if !original.iter().enumerate().all(|(i, row)| {
                let rhs = true_phase
                    .iter()
                    .enumerate()
                    .fold(enclosing(&row[n]), |rhs, (k, &p)| {
                        rhs + enclosing(&self.phase_rhs[k / 2][i][k % 2]) * p
                    });
                certifies(row, &values, rhs)
            }) {
                return None;
            }
            for (j, &f) in self.frequencies.iter().enumerate() {
                let s = coordinates[2 * j].clone();
                let c = coordinates[2 * j + 1].clone();
                for (row, [a, b]) in original.iter_mut().zip(&self.phase_rhs[j]) {
                    row[n] += a * &s + b * &c;
                }
                tones.push((f, s, c));
            }
            left
        };
        let values: Vec<_> = left.iter().map(float).collect();
        if !values.iter().all(|v| v.is_finite())
            || !margin(&ds[exit], &left).is_zero()
            || self
                .cuts
                .iter()
                .any(|(cut, _)| cut.gradient(|i| &left[i]).is_negative())
            || self.margins.iter().any(|m| {
                let g = margin(&ds[m.exit], &left);
                if m.zero || m.surface == transfer.surface {
                    !g.is_zero()
                } else {
                    !g.is_positive()
                }
            })
            || audit::ExactRows::new(&original, &[Q::one()], n)
                .uncertified_row(&values)
                .is_some()
        {
            return None;
        }
        Some((left, tones))
    }
}

fn solve_unique(matrix: Vec<Row>) -> Option<Row> {
    let n = matrix.len();
    let mut basis = vec![None; n + 1];
    for row in matrix {
        if insert(&mut basis, row)? >= n {
            return None;
        }
    }
    basis
        .into_iter()
        .take(n)
        .map(|row| Some(-row?[n].clone()))
        .collect()
}

fn certifies(row: &[Q], values: &[f64], rhs: Bound) -> bool {
    let mut residual = rhs;
    let mut scale = if rhs.lo > 0. {
        rhs.lo
    } else {
        (-rhs.hi).max(0.)
    };
    for (c, &x) in row.iter().zip(values).filter(|(c, _)| !c.is_zero()) {
        if !x.is_finite() {
            return false;
        }
        let term = enclosing(c) * Bound::raw(x);
        residual = residual + term;
        let magnitude = term.lo.max(-term.hi).max(0.);
        scale = (scale + magnitude).next_down();
    }
    residual.finite()
        && scale.is_finite()
        && residual.lo.abs().max(residual.hi.abs()) <= (1e-12 * scale.max(1.)).next_down()
}

fn phase_rows(
    ds: &[Device],
    n: usize,
    reduction: &Reduction,
    differentiated: bool,
    frequency: f64,
) -> Vec<[Q; 2]> {
    let mut rhs = vec![[Q::zero(), Q::zero()]; n];
    for d in ds {
        if let Kind::Sine(a, f) = d.kind
            && f == frequency
        {
            rhs[d.branch()][0] = -q(a);
        }
    }
    if differentiated && reduction.rank() != 0 {
        let mut matrix = vec![vec![Q::zero(); n + 1]; n];
        reduction.forcing(
            ds,
            &mut matrix,
            |i| match ds[i].kind {
                Kind::Sine(a, f) if f == frequency => q(a) * q(TAU * f),
                _ => Q::zero(),
            },
            -1.,
        );
        for (out, mut row) in rhs.iter_mut().zip(matrix) {
            out[1] = row.pop().unwrap();
        }
    }
    rhs
}

fn enclosing(x: &Q) -> Bound {
    let value = float(x);
    if !value.is_finite() {
        return span(f64::NEG_INFINITY, f64::INFINITY);
    }
    let rounded = q(value);
    Bound {
        value,
        lo: if rounded > *x {
            value.next_down()
        } else {
            value
        },
        hi: if rounded < *x { value.next_up() } else { value },
    }
}

fn span(lo: f64, hi: f64) -> Bound {
    Bound {
        value: lo + (hi - lo) * 0.5,
        lo,
        hi,
    }
}

struct Phases(Vec<([Bound; 2], Bound)>);

impl Phases {
    fn enclosed(
        frequencies: &[f64],
        time: f64,
        length: f64,
        ds: &[Device],
        origin: Option<&Root>,
    ) -> Option<Self> {
        frequencies
            .iter()
            .map(|&f| {
                let w = Bound::raw(f) * span(TAU.next_down(), TAU.next_up());
                let advance = w * Bound::raw(length);
                if !advance.finite() || advance.hi.abs().max(advance.lo.abs()) > 0.1 {
                    return None;
                }
                let (s, c) = if let Some(root) = origin {
                    let mut pair = None;
                    for d in ds {
                        if let Kind::Sine(a, frequency) = d.kind
                            && a != 0.
                            && frequency == f
                        {
                            let (v, c) = root.source(d)?;
                            let candidate = (v / q(a), c / q(a));
                            if pair.as_ref().is_some_and(|p| *p != candidate) {
                                return None;
                            }
                            pair = Some(candidate);
                        }
                    }
                    let (s, c) = pair?;
                    (enclosing(&s), enclosing(&c))
                } else {
                    crate::solver::cutsets::bounds::phase(1., f, time)
                };
                Some(([s, c], w))
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }

    fn new(frequencies: &[f64], time: f64, length: &Q) -> Option<Self> {
        let mut phases = Vec::new();
        for &f in frequencies {
            let turns = q(time) * q(f);
            let w = Bound::raw(f) * span(TAU.next_down(), TAU.next_up());
            let advance = w * enclosing(length);
            if !advance.finite() || advance.hi.abs().max(advance.lo.abs()) > 0.1 {
                return None;
            }
            let pair = [turns.clone(), turns + q(0.25)].map(|t| {
                let (lo, hi) = sine_enclosure(&fold_turn(&t));
                span(enclosing(&lo).lo, enclosing(&hi).hi)
            });
            phases.push((pair, w));
        }
        Some(Self(phases))
    }

    fn jets(&self, h: Bound) -> impl Iterator<Item = Jet> + '_ {
        self.0.iter().flat_map(move |&([s0, c0], w)| {
            let a = h * w;
            let a2 = a * a;
            let one = Bound::raw(1.);
            // The next Taylor coefficient bounds the alternating remainder
            // for |a| <= 0.1. Keep the two small increments separate.
            let sinc = one
                + a2 * (-one / Bound::raw(6.)
                    + a2 * (one / Bound::raw(120.)
                        + a2 * (-one / Bound::raw(5040.)
                            + a2 * (one / Bound::raw(362880.)
                                + a2 * (-one / Bound::raw(39916800.)
                                    + a2 * span(-1.7e-10, 1.7e-10))))));
            let dc = a2
                * (-one / Bound::raw(2.)
                    + a2 * (one / Bound::raw(24.)
                        + a2 * (-one / Bound::raw(720.)
                            + a2 * (one / Bound::raw(40320.)
                                + a2 * (-one / Bound::raw(3628800.)
                                    + a2 * span(-2.1e-9, 2.1e-9))))));
            let sine = s0 + (c0 * (a * sinc) + s0 * dc);
            let cosine = c0 + (-s0 * (a * sinc) + c0 * dc);
            [
                Jet([sine, w * cosine, -(w * w * sine)]),
                Jet([cosine, -(w * sine), -(w * w * cosine)]),
            ]
        })
    }

    fn estimates(&self, h: f64) -> impl Iterator<Item = f64> + '_ {
        self.0.iter().flat_map(move |&([s0, c0], w)| {
            let (s, c) = (h * w.value).sin_cos();
            [s0.value * c + c0.value * s, c0.value * c - s0.value * s]
        })
    }
}

#[derive(Clone, Copy)]
struct Jet([Bound; 3]);

impl Jet {
    fn polynomial(p: &[Bound], h: Bound) -> Self {
        let (mut v, mut d, mut dd) = (Bound::raw(0.), Bound::raw(0.), Bound::raw(0.));
        for &c in p.iter().rev() {
            dd = h * dd + Bound::raw(2.) * d;
            d = h * d + v;
            v = h * v + c;
        }
        Self([v, d, dd])
    }

    fn product(self, other: Self) -> Self {
        let [a, da, dda] = self.0;
        let [b, db, ddb] = other.0;
        Self([
            a * b,
            da * b + a * db,
            dda * b + Bound::raw(2.) * da * db + a * ddb,
        ])
    }
}

fn polynomial(p: &[Bound], h: Bound) -> Bound {
    p.iter().rev().fold(Bound::raw(0.), |v, &c| v * h + c)
}

struct MarginForm(Vec<Vec<Bound>>);

impl MarginForm {
    fn jet(&self, phases: &Phases, h: Bound) -> Jet {
        let mut total = Jet::polynomial(&self.0[0], h).0;
        for (p, phase) in self.0[1..].iter().zip(phases.jets(h)) {
            for (v, term) in total.iter_mut().zip(Jet::polynomial(p, h).product(phase).0) {
                *v = *v + term;
            }
        }
        Jet(total)
    }

    fn estimate(&self, phase: &Phases, h: f64) -> f64 {
        let eval = |p: &[Bound]| p.iter().rev().fold(0_f64, |v, a| v.mul_add(h, a.value));
        self.0[1..]
            .iter()
            .zip(phase.estimates(h))
            .fold(eval(&self.0[0]), |v, (p, x)| eval(p).mul_add(x, v))
    }

    fn keeps(&self, phase: &Phases, end: f64) -> bool {
        let [range, derivative, curvature] = self.jet(phase, span(0., end)).0;
        if !range.finite() || !derivative.finite() || !curvature.finite() {
            return false;
        }
        if range.lo > 0. {
            return true;
        }
        let [initial, initial_rate, _] = self.jet(phase, Bound::raw(0.)).0;
        let terminal = self.jet(phase, Bound::raw(end)).0[0];
        (initial.lo >= 0. && (derivative.lo > 0. || (curvature.lo > 0. && initial_rate.lo >= 0.)))
            || (derivative.hi <= 0. && terminal.lo > 0.)
    }
}

fn secant(margin: &MarginForm, phase: &Phases, end: f64, work: &mut Work) -> Option<f64> {
    let (mut lo, mut hi) = (0., end);
    let mut evaluate = |h| {
        work.f64_solves += 1;
        margin.estimate(phase, h)
    };
    let (mut a, mut b) = (evaluate(lo), evaluate(hi));
    if !(a > 0. && b < 0.) {
        return None;
    }
    for _ in 0..64 {
        let x = lo + (hi - lo) * (a / (a - b));
        if !(lo < x && x < hi) {
            break;
        }
        let y = evaluate(x);
        if y == 0. {
            return Some(x);
        }
        if y > 0. {
            (lo, a) = (x, y);
        } else {
            (hi, b) = (x, y);
        }
    }
    Some(if a < -b { lo } else { hi })
}
