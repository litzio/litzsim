//! A fixed-mode transfer from storage and source coordinates to instantaneous
//! outputs. Exact elimination is amortized across visits to a mode. It proves
//! rank (including differentiated constraints), without a numerical pivot
//! threshold. Online evaluation encloses each nonzero coefficient and input.
use super::{
    Dynamics, Node, Q, Row, Sample, System, assemble_exact, dot, exact, insert, subtract, zero,
};
use crate::solver::cutsets::bounds::Bound;
use crate::solver::{Device, Kind, audit, switch_sign};
use crate::solver::{SWITCH_EPSILON, Variable, sine_voltage};
use num_traits::{One, ToPrimitive, Zero};
use std::collections::BTreeMap;

mod hull;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::solver) enum Delegate {
    FreeOutput,
    InconsistentState,
    InductorCutset,
    Margin,
    Forbidden,
    Precision,
    Residual,
}

#[derive(Clone, Copy)]
struct Interval {
    lo: f64,
    hi: f64,
}

impl Interval {
    fn point(x: f64) -> Self {
        Self { lo: x, hi: x }
    }

    fn rational(x: &Q) -> Result<Self, Delegate> {
        let f = x
            .to_f64()
            .filter(|v| v.is_finite())
            .ok_or(Delegate::Precision)?;
        Ok(match exact(f).cmp(x) {
            std::cmp::Ordering::Equal => Self::point(f),
            std::cmp::Ordering::Less => Self {
                lo: f,
                hi: f.next_up(),
            },
            std::cmp::Ordering::Greater => Self {
                lo: f.next_down(),
                hi: f,
            },
        })
    }
}

struct Form(Vec<(usize, Interval, Q)>);

impl Form {
    fn new(terms: &[Q]) -> Result<Self, Delegate> {
        terms
            .iter()
            .enumerate()
            .filter(|(_, q)| !q.is_zero())
            .map(|(i, q)| Ok((i, Interval::rational(q)?, q.clone())))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    fn enclosure(&self, state: &[Interval]) -> Result<Interval, Delegate> {
        let mut sum = Interval::point(0.0);
        for &(i, a, _) in &self.0 {
            let b = state[i];
            let products = [a.lo * b.lo, a.hi * b.lo, a.lo * b.hi, a.hi * b.hi];
            if !products.iter().all(|v| v.is_finite()) {
                return Err(Delegate::Precision);
            }
            let lo = products
                .into_iter()
                .fold(f64::INFINITY, f64::min)
                .next_down();
            let hi = products
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max)
                .next_up();
            sum.lo = (sum.lo + lo).next_down();
            sum.hi = (sum.hi + hi).next_up();
        }
        if sum.lo.is_finite() && sum.hi.is_finite() {
            Ok(sum)
        } else {
            Err(Delegate::Precision)
        }
    }
    fn output<'a>(
        &self,
        state: &[Interval],
        exact_state: impl FnOnce() -> &'a Row,
    ) -> Result<f64, Delegate> {
        let bound = self.enclosure(state)?;
        if let Ok(value) = bound.midpoint() {
            return Ok(value);
        }
        // Rank and every rectifier margin are already certified.
        // Resolve cancellation in just this output or derivative.
        let rounded = self.rounded(exact_state())?;
        // Outputs can feed a sensed value, and slopes feed the
        // next departure. Keep ties on the exact search path.
        if rounded.abs() <= SWITCH_EPSILON {
            return Err(Delegate::Margin);
        }
        Ok(rounded)
    }

    fn rounded(&self, coordinates: &[Q]) -> Result<f64, Delegate> {
        let value: Q = self.0.iter().map(|(i, _, q)| q * &coordinates[*i]).sum();
        value
            .to_f64()
            .filter(|v| v.is_finite())
            .ok_or(Delegate::Precision)
    }
}

impl Interval {
    fn midpoint(self) -> Result<f64, Delegate> {
        let width = self.hi - self.lo;
        let value = self.lo + 0.5 * width;
        if !value.is_finite() || width > 128.0 * f64::EPSILON * value.abs().max(1.0) {
            return Err(Delegate::Precision);
        }
        Ok(value)
    }
}

struct Transfer {
    original_rows: Vec<InstantRow>,
    constraints: Vec<Row>,
    values: Vec<Form>,
    slopes: Vec<Form>,
    margins: Vec<Form>,
}

struct InstantRow {
    terms: Vec<(usize, f64)>,
    rhs: f64,
    state: Option<usize>,
}

impl InstantRow {
    fn new(row: &[Q], n: usize) -> Result<Self, Delegate> {
        // An original branch RHS is either constant or a single held
        // coordinate. Elimination has not combined any of these rows.
        let mut state = None;
        for (j, value) in row[n + 1..]
            .iter()
            .enumerate()
            .filter(|(_, q)| !q.is_zero())
        {
            if *value != -Q::one() || state.replace(j + 1).is_some() || !row[n].is_zero() {
                return Err(Delegate::Precision);
            }
        }
        let finite = |q: &Q| {
            q.to_f64()
                .filter(|x| x.is_finite())
                .ok_or(Delegate::Precision)
        };
        Ok(Self {
            terms: row[..n]
                .iter()
                .enumerate()
                .filter(|(_, q)| !q.is_zero())
                .map(|(j, q)| Ok((j, finite(q)?)))
                .collect::<Result<_, _>>()?,
            rhs: -finite(&row[n])?,
            state,
        })
    }

    fn certified(&self, values: &[f64], z: &[Interval]) -> bool {
        let rhs = self.state.map_or(Ok(self.rhs), |j| z[j].midpoint());
        rhs.is_ok_and(|b| audit::certifies_row(b, self.terms.iter().map(|&(j, a)| (a, values[j]))))
    }
}

impl Transfer {
    fn build(devices: &[Device<'_>], n: usize) -> Result<Self, Delegate> {
        let sample = Sample::step(0.0, 0.0);
        let dynamics = Dynamics::at(devices, n, sample, None);
        let width = n + dynamics.initial.len();
        let mut equations = vec![zero(width); n];
        assemble_exact(&mut equations, devices, sample, Some(&dynamics));
        let original_rows = equations
            .iter()
            .map(|row| InstantRow::new(row, n))
            .collect::<Result<_, _>>()?;
        let mut basis = vec![None; width];
        for row in equations {
            insert(&mut basis, row);
        }
        let constraints: Vec<_> = basis[n..]
            .iter()
            .flatten()
            .map(|r| r[n..].to_vec())
            .collect();
        // A constraint coupling multiple held currents belongs to the
        // existing exact mode search (#193, #194), including at zero current.
        let mut currents = Vec::new();
        let mut coordinate = 1;
        for device in devices {
            if let Some(storage) = device.storage() {
                if storage.variable == Variable::Current {
                    currents.push(coordinate);
                }
                coordinate += 1;
            } else if matches!(device.kind, Kind::Sine(..)) {
                coordinate += 2;
            }
        }
        if constraints.iter().any(|row| {
            currents
                .iter()
                .filter(|&&i| !row[i].is_zero())
                .take(2)
                .count()
                == 2
        }) {
            return Err(Delegate::InductorCutset);
        }
        // Each pure state row w*z = 0 is an exact combination of KCL
        // and branch laws. Keeping its derivative zero closes the isolated
        // inductor cut or the capacitor voltage loop. Full pivot coverage
        // below excludes free translations and ideal circulating currents.
        for row in &constraints {
            let mut derivative = zero(width);
            for (c, f) in row.iter().zip(&dynamics.derivative) {
                if !c.is_zero() {
                    subtract(&mut derivative, f, &-c);
                }
            }
            // A higher-order state constraint belongs to exact mode search.
            if insert(&mut basis, derivative).is_some_and(|j| j >= n) {
                return Err(Delegate::FreeOutput);
            }
        }
        let outputs = basis[..n]
            .iter()
            .map(|r| {
                r.as_ref()
                    .map(|r| r[n..].iter().map(|v| -v).collect::<Row>())
                    .ok_or(Delegate::FreeOutput)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut margins = Vec::new();
        let mut slopes = Vec::new();
        let mut state = 1;
        for d in devices {
            if let Some(sign) = switch_sign(d) {
                let mut row = zero(width - n);
                if d.conducting {
                    row.clone_from(&outputs[d.branch()]);
                } else {
                    if let Some(j) = d.n {
                        row.clone_from(&outputs[j]);
                    }
                    if let Some(j) = d.p {
                        subtract(&mut row, &outputs[j], &Q::one());
                    }
                }
                if sign < 0.0 {
                    for c in &mut row {
                        *c = -c.clone();
                    }
                }
                margins.push(Form::new(&row)?);
            }
            if d.storage().is_some() {
                let derivative = &dynamics.derivative[state];
                let mut row = derivative[n..].to_vec();
                for (k, c) in derivative[..n]
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !c.is_zero())
                {
                    subtract(&mut row, &outputs[k], &-c);
                }
                slopes.push(Form::new(&row)?);
                state += 1;
            } else if matches!(d.kind, Kind::Sine(..)) {
                state += 2;
            }
        }
        Ok(Self {
            original_rows,
            constraints,
            margins,
            slopes,
            values: outputs
                .iter()
                .map(|r| Form::new(r))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The exact rank proof and original rows are shared with the restart
/// transfer. Only unconstrained storage and isolated zero coordinates have
/// the same independent update under both discrete companion laws.
pub(in crate::solver) struct TrialTransfer {
    pub(in crate::solver) outputs: Vec<TrialForm>,
    pub(in crate::solver) slopes: Vec<TrialForm>,
    pub(in crate::solver) fixed_zero: Vec<usize>,
    pub(in crate::solver) slope_bounds: Vec<Vec<(usize, Bound)>>,
    pub(in crate::solver) margin_bounds: Vec<Vec<(usize, Bound)>>,
    original_rows: Vec<InstantRow>,
}

pub(in crate::solver) type TrialForm = Vec<(usize, f64)>;

impl TrialTransfer {
    pub(in crate::solver) fn build(devices: &[Device], size: usize) -> Option<Self> {
        let transfer = Transfer::build(devices, size).ok()?;
        let fixed_zero = transfer
            .constraints
            .iter()
            .map(|row| {
                let mut terms = row.iter().enumerate().filter(|(_, c)| !c.is_zero());
                let (j, _) = terms.next()?;
                (j != 0 && terms.next().is_none()).then_some(j)
            })
            .collect::<Option<Vec<_>>>()?;
        let float_forms = |forms: &[Form]| {
            forms
                .iter()
                .map(|form| {
                    form.0
                        .iter()
                        .map(|(j, _, q)| Some((*j, q.to_f64().filter(|v| v.is_normal())?)))
                        .collect::<Option<_>>()
                })
                .collect::<Option<_>>()
        };
        let bounds = |forms: &[Form]| {
            forms
                .iter()
                .map(|f| {
                    f.0.iter()
                        .map(|(j, b, q)| {
                            (
                                *j,
                                Bound {
                                    value: q.to_f64().unwrap(),
                                    lo: b.lo,
                                    hi: b.hi,
                                },
                            )
                        })
                        .collect()
                })
                .collect()
        };
        Some(Self {
            outputs: float_forms(&transfer.values)?,
            slopes: float_forms(&transfer.slopes)?,
            slope_bounds: bounds(&transfer.slopes),
            margin_bounds: bounds(&transfer.margins),
            fixed_zero,
            original_rows: transfer.original_rows,
        })
    }

    pub(in crate::solver) fn certifies(&self, values: &[f64], coordinates: &[f64]) -> bool {
        self.original_rows.iter().all(|row| {
            audit::certifies_row(
                row.state.map_or(row.rhs, |j| coordinates[j]),
                row.terms.iter().map(|&(j, a)| (a, values[j])),
            )
        })
    }
}

/// Belongs to one assembled physical circuit. Labels and adjustable resistance
/// are the only mutable coefficients. Storage values are always supplied anew.
#[derive(Default)]
pub(in crate::solver) struct TrapezoidalInstant {
    modes: BTreeMap<Vec<u64>, CachedMode>,
    pub(in crate::solver) series: super::Cache,
    reflected_coordinates: crate::solver::reflected_coordinates::Cache,
    hull_modes: hull::Cache,
}

struct CachedMode {
    transfer: Result<Transfer, Delegate>,
    // Index of the one rectifier whose label exact search changed.
    neighbor: Option<usize>,
    // Label flips from the last certified exact search for this entry mode.
    exact_neighbor: Vec<usize>,
}

fn mode_key(devices: &[Device<'_>]) -> Vec<u64> {
    devices
        .iter()
        .filter_map(Device::mode_coefficient)
        .collect()
}

pub(in crate::solver) struct Solution {
    pub(in crate::solver) values: Vec<f64>,
    pub(in crate::solver) slopes: Vec<f64>,
    pub(in crate::solver) winding_slopes: Row,
    pub(in crate::solver) sharing: Vec<super::sharing::Range>,
}

impl TrapezoidalInstant {
    pub(in crate::solver) fn restart_hull(
        &mut self,
        devices: &[Device<'_>],
        n: usize,
        sample: Sample,
        root: &crate::solver::commutation::Root,
        controls: &[super::series::HomogeneousPoint],
        work: &mut crate::solver::audit::Work,
    ) -> Option<Solution> {
        work.timed(|w| {
            w.mode_candidate_visits += 1;
            self.hull_modes.certify(devices, n, sample, root, controls)
        })
    }

    pub(in crate::solver) fn restart(
        &mut self,
        devices: &mut [Device<'_>],
        n: usize,
        sample: Sample,
        event: Option<&crate::solver::commutation::Root>,
        work: &mut crate::solver::audit::Work,
    ) -> Result<Solution, crate::solver::Error> {
        work.timed(|w| {
            w.f64_solves += 1;
            let (out, delegated) = self.solve(
                devices,
                n,
                sample,
                event,
                &mut w.mode_candidate_visits,
                || {
                    w.exact_delegations += 1;
                },
            )?;
            w.exact_solves += u64::from(delegated.is_some());
            #[cfg(test)]
            if delegated.is_none() {
                let key = mode_key(devices);
                if self.modes.get(&key).is_some_and(|mode| {
                    mode.transfer
                        .as_ref()
                        .is_ok_and(|p| !p.constraints.is_empty())
                }) {
                    comparison::strict_differentiated();
                }
            }
            Ok(out)
        })
    }

    fn candidate(
        &mut self,
        devices: &[Device<'_>],
        n: usize,
        sample: Sample,
        event: Option<&crate::solver::commutation::Root>,
        changed_label: bool,
    ) -> Result<Solution, Delegate> {
        if crate::solver::has_transformer(devices)
            || crate::solver::cutsets::requires_coordinates(devices, n)
        {
            return Err(Delegate::InductorCutset);
        }
        let time = sample.time;
        let key = mode_key(devices);
        let mut z = vec![Interval::point(1.0)];
        for d in devices {
            match d.kind {
                Kind::Storage(s) => {
                    if !s.state.is_finite() {
                        return Err(Delegate::Precision);
                    }
                    z.push(if let Some(root) = event {
                        Interval::rational(&root.storage(d).unwrap())?
                    } else {
                        Interval::point(s.state)
                    });
                }
                Kind::Sine(a, f) => {
                    let phase = std::f64::consts::TAU * time * f;
                    if !phase.is_finite() || !(std::f64::consts::TAU * f).is_finite() {
                        return Err(Delegate::Precision);
                    }
                    if let Some(root) = event {
                        let (s, c) = root.source(d).unwrap();
                        z.extend([Interval::rational(&s)?, Interval::rational(&c)?]);
                    } else {
                        z.extend([
                            Interval::point(sine_voltage(a, f, time)),
                            Interval::point(a * phase.cos()),
                        ]);
                    }
                }
                _ => {}
            }
        }
        if self.modes.len() >= 16 && !self.modes.contains_key(&key) {
            self.modes.clear();
        }
        let plan = self
            .modes
            .entry(key)
            .or_insert_with(|| CachedMode {
                transfer: Transfer::build(devices, n),
                neighbor: None,
                exact_neighbor: Vec::new(),
            })
            .transfer
            .as_ref()
            .map_err(|e| *e)?;
        if changed_label && !plan.constraints.is_empty() {
            // For a different label require full rank before differentiation.
            // Strict complementarity and the passive difference-power identity
            // then force any other admissible output to satisfy these same rows.
            return Err(Delegate::FreeOutput);
        }
        // Check omitted equalities exactly. A nearly consistent voltage loop
        // needs the existing exact reconciliation, never a residual tolerance.
        // In a cut with zero held current every term vanishes independently.
        // A nontrivial sum (e.g. two clamped voltages) needs exact equality.
        let needs_sum = plan.constraints.iter().any(|row| {
            row.iter()
                .zip(&z)
                .any(|(c, x)| !c.is_zero() && (x.lo != 0.0 || x.hi != 0.0))
        });
        let coordinates = std::cell::OnceCell::new();
        let exact_state = || {
            coordinates.get_or_init(|| {
                if event.is_some() {
                    Dynamics::at(devices, n, Sample::step(time, time), event).initial
                } else {
                    z.iter().map(|v| exact(v.lo)).collect()
                }
            })
        };
        if needs_sum
            && plan
                .constraints
                .iter()
                .any(|r| !dot(r, exact_state()).is_zero())
        {
            return Err(Delegate::InconsistentState);
        }
        // With strictly complementary branches passivity fixes their labels
        // on the right. Full rank of the closed equations then fixes y and f.
        for m in &plan.margins {
            let bound = m.enclosure(&z)?;
            bound.midpoint()?;
            if bound.hi < -SWITCH_EPSILON {
                return Err(Delegate::Forbidden);
            }
            if bound.lo <= SWITCH_EPSILON {
                return Err(Delegate::Margin);
            }
        }
        let evaluate = |forms: &[Form]| {
            forms
                .iter()
                .map(|form| {
                    if changed_label {
                        // Match the exact path's single rounding of the newly
                        // selected mode, including the derivatives used as history.
                        form.rounded(exact_state())
                    } else {
                        form.output(&z, exact_state)
                    }
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let values = evaluate(&plan.values)?;
        let certified = if changed_label {
            audit::ExactRows::instant(devices, n, sample, event)
                .uncertified_row(&values)
                .is_none()
        } else {
            plan.original_rows
                .iter()
                .all(|row| row.certified(&values, &z))
        };
        if !certified {
            return Err(Delegate::Residual);
        }
        Ok(Solution {
            values,
            slopes: evaluate(&plan.slopes)?,
            winding_slopes: Vec::new(),
            sharing: Vec::new(),
        })
    }

    /// Try the boundary planner's labels first. An alternate previously
    /// selected by exact search is only a proposal and must be certified again.
    pub(in crate::solver) fn solve(
        &mut self,
        devices: &mut [Device<'_>],
        n: usize,
        sample: Sample,
        event: Option<&crate::solver::commutation::Root>,
        visits: &mut u64,
        delegating: impl FnOnce(),
    ) -> Result<(Solution, Option<Delegate>), crate::solver::Error> {
        assert_eq!(sample.h, 0.0);
        *visits += 1;
        if crate::solver::has_transformer(devices) {
            let mut search = audit::Search::new(None, audit::Phase::Trial);
            if let Some(step) =
                self.reflected_coordinates
                    .step(devices, sample, n, event, &mut search)
                && audit::ExactRows::instant(devices, n, sample, event)
                    .uncertified_row(&step.values)
                    .is_none()
            {
                #[cfg(test)]
                comparison::check_reflected_step(devices, n, sample, event, &step);
                return Ok((
                    Solution {
                        values: step.values,
                        slopes: step.slopes,
                        winding_slopes: step.winding_slopes,
                        sharing: Vec::new(),
                    },
                    None,
                ));
            }
        }
        match self.candidate(devices, n, sample, event, false) {
            Ok(solution) => Ok((solution, None)),
            Err(reason) => {
                let key = (event.is_none()
                    && matches!(reason, Delegate::FreeOutput | Delegate::InconsistentState))
                .then(|| mode_key(devices));
                if let Some(index) = key.as_ref().and_then(|key| self.modes.get(key)?.neighbor) {
                    devices[index].conducting = !devices[index].conducting;
                    *visits += 1;
                    if let Ok(solution) = self.candidate(devices, n, sample, event, true) {
                        return Ok((solution, None));
                    }
                    devices[index].conducting = !devices[index].conducting;
                }
                let previous = key
                    .as_ref()
                    .map(|_| devices.iter().map(|d| d.conducting).collect::<Vec<_>>());
                delegating();
                // Event controls often enter with the same incompatible seed.
                // The exact search rechecks the cached labels and still
                // enumerates the remaining ties in canonical order.
                let tie_key =
                    (event.is_some() || reason == Delegate::Margin).then(|| mode_key(devices));
                let tie_mode = tie_key.as_ref().and_then(|key| self.modes.get_mut(key));
                let tie_entry = tie_mode
                    .as_ref()
                    .map(|_| devices.iter().map(|d| d.conducting).collect::<Vec<_>>());
                let hint = tie_mode
                    .as_ref()
                    .map_or(&[][..], |mode| &mode.exact_neighbor);
                let solution = exact_solution(
                    devices,
                    n,
                    sample,
                    event,
                    visits,
                    hint,
                    Some(&mut self.series),
                )?;
                if let Some(row) = audit::ExactRows::instant(devices, n, sample, event)
                    .uncertified_row(&solution.values)
                {
                    let mut parts: Vec<_> = devices
                        .iter()
                        .filter(|d| d.branch == Some(row) || d.p == Some(row) || d.n == Some(row))
                        .map(|d| d.id)
                        .collect();
                    if parts.is_empty() {
                        parts.extend(devices.iter().map(|d| d.id));
                    }
                    let mut error = crate::solver::Error::new(
                        "insufficientPrecision",
                        format!(
                            "Unable to certify instantaneous row {row} at {} s: {}",
                            sample.time,
                            parts.join(", ")
                        ),
                    );
                    error.target_id = parts.first().map(|id| (*id).into());
                    return Err(error);
                }
                if let Some((mode, entry)) = tie_mode.zip(tie_entry) {
                    mode.exact_neighbor.clear();
                    mode.exact_neighbor
                        .extend(devices.iter().zip(entry).enumerate().filter_map(
                            |(i, (d, was_closed))| {
                                (switch_sign(d).is_some() && d.conducting != was_closed)
                                    .then_some(i)
                            },
                        ));
                }
                if let Some((key, previous)) = key.zip(previous)
                    && let Some(mode) = self.modes.get_mut(&key)
                    && crate::solver::rectifiers::groups(devices).is_empty()
                {
                    let mut changes = devices.iter().zip(previous).enumerate().filter_map(
                        |(i, (d, was_closed))| {
                            (switch_sign(d).is_some() && d.conducting != was_closed).then_some(i)
                        },
                    );
                    mode.neighbor = changes.next().filter(|_| changes.next().is_none());
                }
                Ok((solution, Some(reason)))
            }
        }
    }
}

pub(in crate::solver) fn exact_solution(
    devices: &mut [Device<'_>],
    n: usize,
    sample: Sample,
    event: Option<&crate::solver::commutation::Root>,
    visits: &mut u64,
    hint: &[usize],
    cache: Option<&mut super::Cache>,
) -> Result<Solution, crate::solver::Error> {
    use crate::solver::{audit, mode_search, rectifiers};
    let groups = rectifiers::groups(devices);
    let mut reduced = rectifiers::reduce(devices, &groups);
    let mut system = System::new(n);
    let mut cache = cache;
    system.instant_series = cache.as_deref_mut().map(std::mem::take);
    system.contracted_nodes = groups
        .iter()
        .flat_map(rectifiers::Group::interior_nodes)
        .collect();
    let mut search = audit::Search::new(None, audit::Phase::accepted(sample));
    let series = mode_search::select(
        &mut reduced,
        &mut system,
        sample,
        &groups,
        &mut search,
        if hint.is_empty() || !groups.is_empty() {
            mode_search::Seed::Current
        } else {
            mode_search::Seed::Neighbor(hint)
        },
        0,
        event,
    );
    *visits += search.visits();
    if let Some(cache) = cache {
        *cache = system.instant_series.take().unwrap();
    }
    let series = series?;
    let y = &series[0];
    let mut slopes = Vec::new();
    for d in devices.iter() {
        if let Some(s) = d.storage() {
            let conjugate = match s.variable {
                Variable::Current => {
                    let v = |node: Node| node.map_or_else(Q::zero, |j| y[j].clone());
                    v(d.p) - v(d.n)
                }
                Variable::Voltage => y[d.branch()].clone(),
            };
            let value = (conjugate / exact(s.scale))
                .to_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| {
                    crate::solver::Error::new(
                        "insufficientPrecision",
                        "Non-finite storage derivative",
                    )
                })?;
            slopes.push(value);
        }
    }
    rectifiers::restore(devices, &reduced, &groups, &mut system.rhs, series.iter());
    Ok(Solution {
        winding_slopes: if crate::solver::cutsets::requires_coordinates(devices, n) {
            crate::solver::cutsets::Cuts::build(devices, n).slopes(devices, y)?
        } else {
            vec![]
        },
        values: system.rhs,
        slopes,
        sharing: system.sharing,
    })
}

#[cfg(test)]
pub(in crate::solver) mod comparison {
    use super::{Delegate, Device, Sample, TrapezoidalInstant, exact_solution};
    use std::collections::BTreeMap;

    use std::{
        cell::RefCell,
        time::{Duration, Instant},
    };

    #[derive(Default)]
    struct Comparison {
        solver: TrapezoidalInstant,
        counts: BTreeMap<Option<Delegate>, usize>,
        elapsed: Duration,
        reference: Duration,
        max_scaled_difference: f64,
    }
    thread_local! {static ACTIVE:RefCell<Option<Comparison>>=const {RefCell::new(None)};}

    thread_local! {
        static REFLECTED_STEPS: std::cell::Cell<Option<[usize; 2]>> = const {
            std::cell::Cell::new(None)
        };
    }

    pub(in crate::solver) fn check_reflected_step(
        ds: &[Device<'_>],
        n: usize,
        sample: Sample,
        event: Option<&crate::solver::commutation::Root>,
        step: &crate::solver::reflected_coordinates::Step,
    ) {
        use crate::solver::{System, cutsets};
        use num_traits::ToPrimitive;
        let Some(mut counts) = REFLECTED_STEPS.get() else {
            return;
        };
        let mut system = System::new(n);
        let super::super::Candidate::Valid {
            values,
            derivatives,
            rows,
            ..
        } = super::super::candidate_at(ds, &mut system, sample, true, event)
        else {
            panic!(
                "exact candidate rejected a fast acceptance at {}",
                sample.time
            );
        };
        for (&a, &b) in step.values.iter().zip(&values) {
            assert!(
                (a - b).abs() <= 128. * f64::EPSILON * b.abs().max(1.),
                "{a} vs {b}"
            );
        }
        assert!(rows.unwrap().uncertified_row(&step.values).is_none());
        if sample.h > 0. {
            use num_traits::{Signed, Zero};
            if let cutsets::Endpoint::Discrete(solution) = &step.windings {
                let cuts = cutsets::Cuts::build(ds, n);
                for &i in &cuts.columns {
                    let branch = ds[i].branch();
                    assert_eq!(solution[branch], derivatives[0][branch]);
                }
                assert_eq!(
                    cuts.slopes(ds, solution).unwrap(),
                    cuts.slopes(ds, &derivatives[0]).unwrap()
                );
                counts[1] += 1;
                REFLECTED_STEPS.set(Some(counts));
                return;
            }
            let cutsets::Endpoint::Coordinates { states, .. } = &step.windings else {
                panic!("reflected step must return winding coordinates");
            };
            let exact = &derivatives[0];
            let at = |node: Option<usize>| node.map_or_else(super::Q::zero, |j| exact[j].clone());
            let tolerance = super::Q::from_float(1e-12).unwrap();
            for (i, history) in states {
                let d = &ds[*i];
                let current = &exact[d.branch()];
                assert!((&history.current - current).abs() <= &tolerance * current.abs());
                if let Some(slope) = &history.slope {
                    let expected = (at(d.p) - at(d.n))
                        / super::Q::from_float(d.storage().unwrap().scale).unwrap();
                    assert!((slope - &expected).abs() <= &tolerance * expected.abs());
                }
            }
        }
        if sample.h == 0. {
            let exact_slopes = cutsets::Cuts::build(ds, n)
                .slopes(ds, &derivatives[0])
                .unwrap();
            for (a, b) in step.winding_slopes.iter().zip(exact_slopes) {
                let (a, b) = (a.to_f64().unwrap(), b.to_f64().unwrap());
                assert!(
                    (a - b).abs() <= 128. * f64::EPSILON * b.abs().max(1.),
                    "{a} vs {b}"
                );
            }
        }
        counts[usize::from(sample.h > 0.)] += 1;
        REFLECTED_STEPS.set(Some(counts));
    }

    #[test]
    fn reflected_cut_and_gauge_agree_with_original_rows() {
        use crate::solver::{IntegrationMethod, simulate_kernel};
        let mut input: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../tests/commutation_circuits/cllc-esr.litzsim"
        ))
        .unwrap();
        input["simulation"]["timeStep_s"] = serde_json::json!(20e-9);
        // The first step loses the dependent slope if node potentials are
        // rounded separately before applying the differentiated cut.
        input["simulation"]["stopTime_s"] = serde_json::json!(20e-9);
        let first =
            crate::circuit::Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        let (_, _, _, audit) =
            simulate_kernel(&first, IntegrationMethod::Trapezoidal, true, |_| false).unwrap();
        assert!(
            audit
                .unwrap()
                .mode_search
                .positive_step
                .exact_search_width
                .is_empty()
        );

        input["simulation"]["stopTime_s"] = serde_json::json!(230e-9);
        let doc =
            crate::circuit::Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        REFLECTED_STEPS.set(Some([0; 2]));
        let result = simulate_kernel(&doc, IntegrationMethod::Trapezoidal, true, |_| false);
        let counts = REFLECTED_STEPS.take().unwrap();
        result.unwrap();
        assert!(counts.iter().all(|&n| n > 0), "{counts:?}");
    }

    #[test]
    fn wide_output_uses_original_coordinates_and_delegates_a_tie() {
        use super::{Form, Interval, Q};
        use num_traits::One;

        // These event coordinates round to the same binary64 value.
        // Their scaled difference is exactly 1/3, 0, or -1/3.
        let scale = Q::from_integer((1_i64 << 54).into());
        let coefficient = &scale / Q::from_integer(3.into());
        let form = Form::new(&[coefficient.clone(), -coefficient]).unwrap();
        for (offset, expected) in [
            (1, Ok(1.0 / 3.0)),
            (0, Err(Delegate::Margin)),
            (-1, Ok(-1.0 / 3.0)),
        ] {
            let state = vec![Q::one() + Q::from_integer(offset.into()) / &scale, Q::one()];
            let bounds: Vec<_> = state
                .iter()
                .map(|x| Interval::rational(x).unwrap())
                .collect();
            assert_eq!(
                form.enclosure(&bounds).unwrap().midpoint(),
                Err(Delegate::Precision)
            );
            assert_eq!(form.output(&bounds, || &state), expected);
        }
    }

    thread_local! {static DIFFERENTIATED:std::cell::Cell<usize>=const {std::cell::Cell::new(0)};}
    pub(super) fn strict_differentiated() {
        DIFFERENTIATED.set(DIFFERENTIATED.get() + 1);
    }
    pub(in crate::solver) fn check_differentiated(input: &serde_json::Value) {
        use crate::solver::{IntegrationMethod, simulate_kernel};
        let doc =
            crate::circuit::Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
        DIFFERENTIATED.set(0);
        simulate_kernel(&doc, IntegrationMethod::Trapezoidal, false, |_| false).unwrap();
        assert!(
            DIFFERENTIATED.take() > 0,
            "no strict restart using a differentiated constraint"
        );
    }

    pub(in crate::solver) fn observe_edge(
        ds: &[Device<'_>],
        n: usize,
        clocks: &[crate::solver::Clock<'_>],
        sample: Sample,
        event: Option<&crate::solver::commutation::Root>,
    ) {
        if ACTIVE.with_borrow(|c| c.is_some()) {
            let mut updated = ds.to_vec();
            crate::solver::update_drives(&mut updated, clocks, sample);
            observe(&updated, n, sample, event);
        }
    }

    pub(in crate::solver) fn observe(
        ds: &[Device<'_>],
        n: usize,
        sample: Sample,
        event: Option<&crate::solver::commutation::Root>,
    ) {
        ACTIVE.with_borrow_mut(|active| {
            let Some(c) = active else { return };
            let mut actual_mode = ds.to_vec();
            let mut reference_mode = ds.to_vec();
            let start = Instant::now();
            let (a, reason) = c
                .solver
                .solve(&mut actual_mode, n, sample, event, &mut 0, || {})
                .unwrap();
            c.elapsed += start.elapsed();
            let start = Instant::now();
            let b =
                exact_solution(&mut reference_mode, n, sample, event, &mut 0, &[], None).unwrap();
            c.reference += start.elapsed();
            *c.counts.entry(reason).or_default() += 1;
            assert!(
                actual_mode
                    .iter()
                    .zip(reference_mode)
                    .all(|(a, b)| a.conducting == b.conducting)
            );
            assert_eq!(a.values.len(), b.values.len());
            assert_eq!(a.slopes.len(), b.slopes.len());
            for (x, y) in a
                .values
                .iter()
                .chain(&a.slopes)
                .zip(b.values.iter().chain(&b.slopes))
            {
                c.max_scaled_difference = c
                    .max_scaled_difference
                    .max((x - y).abs() / y.abs().max(1.0));
                assert!(
                    (x - y).abs() <= 128.0 * f64::EPSILON * y.abs().max(1.0),
                    "{x} vs {y} at {}",
                    sample.time
                );
            }
        });
    }

    pub(in crate::solver) fn run(
        label: &str,
        input: &serde_json::Value,
        expect_strict: bool,
        max_delegated: usize,
    ) {
        let mut input = input.clone();
        // The delegation budgets below were established for backward Euler.
        input["simulation"]["integrationMethod"] = serde_json::json!("backwardEuler");
        let doc =
            crate::circuit::Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
        ACTIVE.set(Some(Comparison::default()));
        crate::solver::simulate_with_audit(&doc, false, |_| false).unwrap();
        let c = ACTIVE.take().unwrap();
        assert!(!c.counts.is_empty());
        assert_eq!(c.counts.contains_key(&None), expect_strict, "{label}");
        let delegated: usize = c
            .counts
            .iter()
            .filter_map(|(reason, count)| reason.map(|_| count))
            .sum();
        assert!(
            delegated <= max_delegated,
            "{label}: {delegated} exact delegations exceed {max_delegated}: {:?}",
            c.counts
        );
        eprintln!(
            "{label}: {:?}, instant {:?}, reference {:?}, max scaled difference {:e}",
            c.counts, c.elapsed, c.reference, c.max_scaled_difference
        );
    }
}
