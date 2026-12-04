//! Interval certificate for one transverse exit of a fixed trapezoidal mode.
use super::multitone::sin_range;
use super::*;
use crate::solver::audit::RootDelegation as Delegation;
use crate::solver::{
    constitutive::Scalar,
    cutsets::{Cuts, bounds::Bound},
    dependent::Reduction,
};
use std::collections::VecDeque;

#[derive(Default)]
pub(in crate::solver) struct Cache(VecDeque<Entry>);

struct Entry {
    key: Vec<u64>,
    sensors: bool,
    plan: Option<Plan>,
    seen_once: bool,
}

impl Cache {
    fn plan(&mut self, ds: &[Device], n: usize, sensors: bool, work: &mut Work) -> Option<&Plan> {
        // The cache belongs to one run. Stamps and ports of that circuit are
        // fixed. The mode coefficients and choice of companion law complete
        // the structure of every exact interpolation row. RHS values do not.
        let key: Vec<_> = ds
            .iter()
            .filter_map(|d| {
                d.mode_coefficient()
                    .or_else(|| d.storage().map(|s| u64::from(s.slope.is_some())))
            })
            .collect();
        if let Some(i) = self
            .0
            .iter()
            .position(|e| e.key == key && e.sensors == sensors)
        {
            let entry = &mut self.0[i];
            if entry.seen_once {
                entry.plan = Plan::build(ds, n, sensors, work);
                entry.seen_once = false;
            }
            return entry.plan.as_ref();
        }
        if self.0.len() == 24 {
            self.0.pop_front();
        }
        // A continuously commanded coefficient may never repeat. Do not
        // pay for a second elimination on the first visit to such a mode.
        let seen_once = ds
            .iter()
            .any(|d| matches!(d.kind, Kind::Resistance { input: Some(_), .. }));
        let plan = if seen_once {
            None
        } else {
            Plan::build(ds, n, sensors, work)
        };
        self.0.push_back(Entry {
            key,
            sensors,
            plan,
            seen_once,
        });
        self.0.back()?.plan.as_ref()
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
        let plan = self.plan(ds, n, false, work).ok_or(Delegation::Structure)?;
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
            let upper = length.next_up();
            let det = polynomial(&plan.det, span(0., upper));
            if det.finite()
                && det.lo > 0.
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
        if plan.margins[i].tied {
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
        // A structural zero cannot precede the exit, but it is still a
        // tied label at the boundary. Preserve the exact path's enclosing
        // control states for selecting that label and its representative.
        if plan.margins.iter().any(|m| m.zero) {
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
            controls: vec![],
            phase_controls: vec![],
        }))
    }
}

/// The same elapsed-time pencil as the natural certificate, bound to one
/// accepted state and checked for fixed topology over the search interval.
pub(in crate::solver) struct ComparatorModel<'a> {
    phases: Phases,
    det: &'a [Bound],
    sensors: Vec<(&'a str, MarginForm)>,
    length: Bound,
    interval_phases: Vec<Jet>,
    interval_det: Jet,
}

impl Cache {
    pub(in crate::solver) fn comparator_model<'p, 'a>(
        &'p mut self,
        ds: &[Device<'a>],
        n: usize,
        start: f64,
        end: f64,
        work: &mut Work,
    ) -> Option<ComparatorModel<'p>>
    where
        'a: 'p,
    {
        if ds.iter().any(|d| d.winding_history.is_some()) {
            return None;
        }
        let plan = self.plan(ds, n, true, work)?;
        let length = (end - start).next_up();
        let phases = Phases::for_comparator(&plan.frequencies, start, length)?;
        let interval = span(0., length);
        let interval_det = Jet::polynomial(&plan.det, interval);
        let det = interval_det.0[0];
        if !(det.finite() && det.lo > 0.) {
            return None;
        }
        let inputs: Vec<_> = plan.inputs.iter().map(|input| input.read(ds)).collect();
        let interval_phases: Vec<_> = phases.jets(interval).collect();
        if !plan.margins.iter().all(|m| {
            let form = m.bind(&inputs);
            let jet = form.jet_with(interval, interval_phases.iter().copied());
            form.keeps_with(&phases, length, jet)
        }) {
            return None;
        }
        Some(ComparatorModel {
            phases,
            det: &plan.det,
            sensors: plan
                .sensors
                .iter()
                .map(|(i, coefficients)| (ds[*i].id, MarginForm::bind(coefficients, &inputs)))
                .collect(),
            length: interval,
            interval_phases,
            interval_det,
        })
    }
}

impl ComparatorModel<'_> {
    pub(in crate::solver) fn restrict(&mut self, lo: f64, hi: f64) {
        self.length = span(lo, hi);
        self.interval_phases.clear();
        self.interval_phases.extend(self.phases.jets(self.length));
        self.interval_det = Jet::polynomial(self.det, self.length);
    }

    fn sensor(&self, id: &str) -> &MarginForm {
        &self.sensors[self
            .sensors
            .binary_search_by_key(&id, |x| x.0)
            .expect("control sensor")]
        .1
    }

    pub(in crate::solver) fn estimate(&self, id: &str, h: f64) -> f64 {
        self.sensor(id).estimate(&self.phases, h) / estimate_polynomial(self.det, h)
    }

    pub(in crate::solver) fn enclose(&self, id: &str) -> Curve {
        let [v, d, _] = self
            .sensor(id)
            .jet_with(self.length, self.interval_phases.iter().copied())
            .0;
        let [den, den_d, _] = self.interval_det.0;
        let value = v / den;
        Curve(value, (d + -(value * den_d)) / den)
    }
}

/// Value and elapsed-time derivative over one interval.
#[derive(Clone, Copy)]
pub(in crate::solver) struct Curve(pub Bound, pub Bound);

impl Curve {
    pub(in crate::solver) fn constant(v: f64) -> Self {
        Self(Bound::raw(v), Bound::raw(0.))
    }

    pub(in crate::solver) fn clamp(self, lo: f64, hi: f64) -> Self {
        let Self(v, d) = self;
        let value = span(v.lo.clamp(lo, hi), v.hi.clamp(lo, hi));
        let slope = if v.hi <= lo || v.lo >= hi {
            Bound::raw(0.)
        } else if v.lo < lo || v.hi > hi {
            span(0_f64.min(d.lo), 0_f64.max(d.hi))
        } else {
            d
        };
        Self(value, slope)
    }
}

impl std::ops::Add for Curve {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0, self.1 + rhs.1)
    }
}

impl std::ops::Mul for Curve {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self(self.0 * rhs.0, self.1 * rhs.0 + self.0 * rhs.1)
    }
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
    reduction: Reduction,
    frequencies: Vec<f64>,
    phase_rhs: Vec<Vec<[Q; 2]>>,
    inputs: Vec<Input>,
    det: Vec<Bound>,
    margins: Vec<Transfer>,
    sensors: Vec<(usize, Vec<Vec<Bound>>)>,
}

struct Transfer {
    exit: usize,
    surface: usize,
    tied: bool,
    // An exact zero for every history and phase input of this fixed mode.
    zero: bool,
    // Power of h, then history inputs followed by the phase inputs.
    coefficients: Vec<Vec<Bound>>,
}

impl Transfer {
    fn bind(&self, inputs: &[Bound]) -> MarginForm {
        MarginForm::bind(&self.coefficients, inputs)
    }
}

impl MarginForm {
    fn bind(coefficients: &[Vec<Bound>], inputs: &[Bound]) -> Self {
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
        Self(form)
    }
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
    fn build(ds: &[Device], n: usize, with_sensors: bool, work: &mut Work) -> Option<Self> {
        let frequencies = frequencies(ds);
        let reduction = Reduction::build(ds, n);
        let sample = Sample::step(1., 0.);
        let differentiated = crate::solver::dependent::active(ds, sample);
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
        let order = storage - if differentiated { reduction.rank() } else { 0 };
        if n > 64
            || order > 6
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
        let mut functionals: Vec<_> = exits.iter().map(|&i| exit_row(&ds[i], n)).collect();
        let mut sensor_indices = Vec::new();
        if with_sensors {
            for (i, d) in ds.iter().enumerate() {
                let mut row = vec![Q::zero(); n];
                match d.kind {
                    Kind::Voltmeter => {
                        if let Some(p) = d.p {
                            row[p] += Q::one();
                        }
                        if let Some(n) = d.n {
                            row[n] -= Q::one();
                        }
                    }
                    Kind::Ammeter => row[d.branch()] = Q::one(),
                    _ => continue,
                }
                sensor_indices.push(i);
                functionals.push(row);
            }
        }
        let mut forms = vec![vec![vec![Q::zero(); width]; count]; functionals.len()];
        for k in 1..=count {
            let sample = Sample::step(k as f64, 0.);
            let mut matrix = rows(ds, n, sample);
            for row in &mut matrix {
                row[n] = Q::zero();
                row.resize(n + 1 + width, Q::zero());
            }
            for (j, input) in inputs.iter().enumerate() {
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
            for &i in &windings {
                for c in &mut matrix[i] {
                    *c *= q(k as f64);
                }
            }
            work.pencil_assemblies += 1;
            work.determinants += 1;
            let determinant =
                departure::determinant(matrix.iter().map(|r| r[..=n].to_vec()).collect());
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
            // Solve the transposed equations for the requested functionals.
            // Multiplying each functional by the symbolic RHS gives every
            // input's margin numerator at this interpolation point.
            let mut basis = vec![None; n + functionals.len()];
            work.exact_solves += 1;
            for j in 0..n {
                let row = matrix
                    .iter()
                    .map(|r| r[j].clone())
                    .chain(functionals.iter().map(|r| -&r[j]))
                    .collect();
                if insert(&mut basis, row)? >= n {
                    return None;
                }
            }
            for (j, form) in forms.iter_mut().enumerate() {
                for c in 0..width {
                    let transfer: Q = basis[..n]
                        .iter()
                        .zip(&matrix)
                        .filter_map(|(t, row)| {
                            let t = &t.as_ref()?[n + j];
                            (!t.is_zero() && !row[n + 1 + c].is_zero()).then(|| t * &row[n + 1 + c])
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
        let sensors = sensor_indices
            .into_iter()
            .zip(forms.drain(exits.len()..))
            .map(|(i, form)| {
                // Unlike a sign-only margin, a sensor keeps its physical scale.
                // Cancel only the time factor shared with the determinant.
                if form[..rank].iter().flatten().any(|q| !q.is_zero()) {
                    return None;
                }
                let coefficients = form[rank..]
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|c| enclosing(&(c * &sign)))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                coefficients
                    .iter()
                    .flatten()
                    .all(|b| b.finite())
                    .then_some((i, coefficients))
            })
            .collect::<Option<_>>()?;
        let mut surfaces = Vec::new();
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
                    coefficients,
                }
            })
            .collect();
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
            .any(|b| !b.finite())
        {
            return None;
        }
        Some(Self {
            reduction,
            frequencies,
            phase_rhs,
            inputs,
            det,
            margins,
            sensors,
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
            || self.margins.iter().any(|m| {
                let g = margin(&ds[m.exit], &left);
                if m.surface == transfer.surface {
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
    // An outward binary64 phase anchor is sufficient for the interval safety
    // check. The existing exact anchor remains for natural-root recovery.
    fn for_comparator(frequencies: &[f64], start: f64, length: f64) -> Option<Self> {
        let tau = span(TAU.next_down(), TAU.next_up());
        let mut phases = Vec::with_capacity(frequencies.len());
        for &f in frequencies {
            let w = Bound::raw(f) * tau;
            if !(w.hi * length < 0.1) {
                return None;
            }
            let turns = Bound::raw(start) * Bound::raw(f);
            let quarter = (turns.value * 4.).round();
            if !(quarter.abs() < (1_u64 << 50) as f64) {
                return None;
            }
            let x = (turns + Bound::raw(-0.25 * quarter)) * tau;
            if !(x.lo >= -0.8 && x.hi <= 0.8) {
                return None;
            }
            let square = x * x;
            let series = |offset: usize, degree: usize| {
                let mut term = Bound::raw(1.);
                let mut total = term;
                for k in 1..=degree {
                    let power = 2 * k + offset;
                    term = -(term * square) / Bound::raw((power * (power - 1)) as f64);
                    total = total + term;
                }
                total
            };
            // For |x| <= 0.8 the first omitted terms x^17/17! and
            // x^18/18! bound the errors of the two alternating series.
            let tail = span(-1e-16, 1e-16);
            let sine = x * series(1, 7) + tail;
            let cosine = series(0, 8) + tail;
            let pair = match (quarter as i64).rem_euclid(4) {
                0 => [sine, cosine],
                1 => [cosine, -sine],
                2 => [-sine, -cosine],
                _ => [-cosine, sine],
            };
            phases.push((pair, w));
        }
        Some(Self(phases))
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
                let (lo, hi) = sin_range(&t, 112);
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

fn estimate_polynomial(p: &[Bound], h: f64) -> f64 {
    p.iter().rev().fold(0_f64, |v, a| v.mul_add(h, a.value))
}

struct MarginForm(Vec<Vec<Bound>>);

impl MarginForm {
    fn jet(&self, phases: &Phases, h: Bound) -> Jet {
        self.jet_with(h, phases.jets(h))
    }

    fn jet_with(&self, h: Bound, phases: impl Iterator<Item = Jet>) -> Jet {
        let mut total = Jet::polynomial(&self.0[0], h).0;
        for (p, phase) in self.0[1..].iter().zip(phases) {
            for (v, term) in total.iter_mut().zip(Jet::polynomial(p, h).product(phase).0) {
                *v = *v + term;
            }
        }
        Jet(total)
    }

    fn estimate(&self, phase: &Phases, h: f64) -> f64 {
        let eval = |p: &[Bound]| estimate_polynomial(p, h);
        self.0[1..]
            .iter()
            .zip(phase.estimates(h))
            .fold(eval(&self.0[0]), |v, (p, x)| eval(p).mul_add(x, v))
    }

    fn keeps(&self, phase: &Phases, end: f64) -> bool {
        self.keeps_with(phase, end, self.jet(phase, span(0., end)))
    }

    fn keeps_with(
        &self,
        phase: &Phases,
        end: f64,
        Jet([range, derivative, curvature]): Jet,
    ) -> bool {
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

#[cfg(test)]
#[test]
fn comparator_phase_encloses_exact_quadratures_across_quarter_turns() {
    for cycle in [0., 1., 7., 100_000.] {
        for quarter in [0., 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875] {
            let start: f64 = (cycle + quarter) / 50.;
            for time in [start.next_down(), start, start.next_up()] {
                let actual = Phases::for_comparator(&[50.], time, 1e-6).unwrap();
                let turns = q(time) * q(50.);
                for (i, bound) in actual.0[0].0.into_iter().enumerate() {
                    let (lo, hi) = sin_range(&(&turns + q(i as f64 * 0.25)), 112);
                    assert!(q(bound.lo) <= lo && q(bound.hi) >= hi, "{time} {i}");
                }
            }
        }
    }
}
