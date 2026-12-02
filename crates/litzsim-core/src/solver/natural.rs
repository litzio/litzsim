//! Natural rectifier transitions of one positive interval of the time loop.
//!
//! `plan` chooses the next boundary, `arrive` accepts the electrical state
//! there and `right_limit` commits the outgoing state. An accepted positive
//! endpoint is either the discrete complementarity solution of its interval
//! or the state restored from a localized event. Nothing here ends a run
//! except the diagnostics of those two solves.
use super::commutation::{self, Root, SinePrefix};
use super::{
    Clock, Device, Error, Kind, SWITCH_EPSILON, Sample, SearchOutcome, System, audit, constitutive,
    rectifiers, right_limit, solve_edge, solve_sample, solve_selected, switch_sign,
};
use num_traits::Signed;

/// How the state at the next boundary is obtained.
enum Arrival {
    /// Solve the complementarity problem of the whole interval.
    Complementarity,
    /// The departure mode kept strictly admissible margins. Its binary64
    /// solve, held in `ahead`, already is the complementarity solution.
    Presolved,
    /// Localized events sharing one display time.
    Events,
}

enum Frozen {
    Strict,
    /// Admissible, but a capacitor endpoint needs the exact update.
    Recompute,
    /// No violated margin, but one inside the tie band.
    Tied,
    /// A violated margin, a changed parallel path or singular rows.
    Violated,
}

pub(super) struct Natural<'a> {
    arrival: Arrival,
    events: Vec<Root>,
    /// Exact event state that starts the remainder of an interrupted interval.
    history: Option<Root>,
    /// The search could not order or certify a transition in this interval.
    unresolved: bool,
    origin: f64,
    proposed: f64,
    prefix: Option<(f64, SinePrefix)>,
    ahead: System,
    scratch: Vec<Device<'a>>,
    departure: Vec<bool>,
    rectifying: bool,
    /// A sine source makes every exact solve depend on its time.
    forced: bool,
    /// Inputs of the last confirmed tie, and the same inputs being tested.
    touched: Vec<u64>,
    key: Vec<u64>,
    /// The exact rows admitted the departure mode at the planned endpoint.
    confirmed: bool,
    /// The departure mode stays admissible up to the planned endpoint.
    kept: bool,
}

/// Counts of one planned departure for the caller's row and audit.
pub(super) struct Plan {
    pub(super) time: f64,
    /// Branches whose discrete departure differs from the accepted mode.
    pub(super) departed: usize,
}

impl<'a> Natural<'a> {
    pub(super) fn new(devices: &[Device<'a>], size: usize) -> Self {
        Self {
            arrival: Arrival::Complementarity,
            events: Vec::new(),
            history: None,
            unresolved: false,
            origin: 0.0,
            proposed: 0.0,
            prefix: SinePrefix::frequency(devices).map(|f| (f, SinePrefix::default())),
            ahead: System::new(size),
            scratch: devices.to_vec(),
            departure: Vec::new(),
            rectifying: devices
                .iter()
                .any(|d| matches!(d.kind, Kind::Diode | Kind::Nmos(_))),
            forced: devices
                .iter()
                .any(|d| matches!(d.kind, Kind::Sine(a, f) if a != 0.0 && f != 0.0)),
            touched: Vec::new(),
            key: Vec::new(),
            confirmed: false,
            kept: false,
        }
    }

    /// A localized event owns this boundary and its two sides.
    pub(super) fn at_event(&self) -> bool {
        matches!(self.arrival, Arrival::Events)
    }

    /// Accept the electrical left state of the boundary chosen by `plan`.
    pub(super) fn arrive(
        &mut self,
        devices: &mut [Device<'a>],
        system: &mut System,
        clocks: &[Clock<'_>],
        sample: Sample,
        audit: &mut Option<audit::Collector>,
    ) -> Result<(), Error> {
        self.departure.clear();
        self.departure.extend(devices.iter().map(|d| d.conducting));
        match self.arrival {
            Arrival::Events => {
                let first = &self.events[0];
                for &index in &first.arrival_changes {
                    devices[index].conducting = !devices[index].conducting;
                }
                first.restore_left(devices, system);
                if let Some(a) = audit {
                    a.observe_event(
                        devices,
                        &system.rhs,
                        first,
                        Sample::step(sample.time, sample.time),
                    );
                    for e in &self.events {
                        a.event(e, sample.time != self.proposed);
                    }
                }
            }
            Arrival::Presolved => std::mem::swap(&mut system.rhs, &mut self.ahead.rhs),
            Arrival::Complementarity => {
                match self.history.take() {
                    Some(root) => {
                        solve_selected(devices, system, clocks, sample, Some(&root), audit)?
                    }
                    None => {
                        system.confirmed = std::mem::take(&mut self.confirmed);
                        solve_sample(
                            devices,
                            system,
                            clocks,
                            sample,
                            audit::Phase::accepted(sample),
                            audit,
                        )?
                    }
                }
                // Without a localized event a changed endpoint mode quantizes
                // the transition to this boundary: report the interval. While
                // the departure mode is still admissible there, the selector
                // only relabeled exactly tied or floating branches.
                let changed = devices
                    .iter()
                    .zip(&self.departure)
                    .filter(|(d, on)| d.conducting != **on)
                    .count();
                if sample.h > 0.0
                    && (self.unresolved || (changed != 0 && !self.kept))
                    && let Some(a) = audit
                {
                    a.unresolved(sample.interval_start, sample.time, changed);
                }
            }
        }
        Ok(())
    }

    /// Commit the outgoing state once, including coincident natural and
    /// commanded edges. Returns whether the two sides must both be recorded.
    pub(super) fn right_limit(
        &mut self,
        devices: &mut [Device<'a>],
        system: &mut System,
        clocks: &[Clock<'_>],
        time: f64,
        next: f64,
        switching: bool,
        audit: &mut Option<audit::Collector>,
    ) -> Result<bool, Error> {
        let limit = Sample {
            time,
            h: 0.0,
            interior: (time + next) / 2.0,
            interval_start: time,
        };
        let events = if self.at_event() {
            self.events.as_slice()
        } else {
            &[]
        };
        let visible = switching
            || events.iter().any(|e| !e.branches.is_empty())
            || events
                .first()
                .zip(events.last())
                .is_some_and(|(first, last)| first.left_differs(&last.right));
        if switching {
            solve_edge(devices, system, clocks, limit, next, events.last(), audit)?;
        } else if let Some(last) = events.last() {
            for e in events {
                for &j in &e.branches {
                    devices[j].conducting = !devices[j].conducting;
                }
            }
            system.rhs.clone_from(&last.right);
            last.restore_storage(devices, system);
            if let Some(a) = audit {
                a.observe_event(devices, &system.rhs, last, limit);
            }
        } else {
            return Ok(false);
        }
        system.accept_storage(devices, limit);
        if let Some(a) = audit {
            a.commit_sample(devices, &system.rhs, limit);
        }
        Ok(visible)
    }

    /// Choose the boundary after `time` no later than `next`. `end` extends
    /// the observation of the departure mode over a stop-time clock tie.
    /// `instant` tells that `system` holds a right-limit solve rather than
    /// the previous positive endpoint.
    pub(super) fn plan(
        &mut self,
        devices: &mut [Device<'a>],
        system: &mut System,
        time: f64,
        next: f64,
        end: f64,
        switching: bool,
        instant: bool,
        audit: &mut Option<audit::Collector>,
    ) -> Plan {
        let resumed = self.at_event() && !switching;
        if !resumed {
            self.origin = time;
            self.events.clear();
        }
        self.arrival = Arrival::Complementarity;
        self.confirmed = false;
        self.kept = false;
        self.proposed = next;
        self.unresolved = false;
        let mut plan = Plan {
            time: next,
            departed: 0,
        };
        if !self.rectifying {
            return plan;
        }
        let size = system.rhs.len();
        if resumed {
            // An event's right limit is exact. Only its ties need the
            // discrete expansion before the remainder departs.
            if !strict(devices, &system.rhs) {
                commutation::departure(devices, system, time, self.events.last());
            }
        } else {
            let mut decided = false;
            loop {
                let clear = self
                    .prefix
                    .as_mut()
                    .is_none_or(|(f, p)| p.excludes(devices, size, time, end, *f));
                if clear {
                    // A root inside the stop tie leaves the stop itself admissible.
                    let tie = end != next
                        && !matches!(
                            self.frozen(devices, Sample::step(end, time), false, audit),
                            Frozen::Strict
                        );
                    let sample = Sample::step(next, time);
                    match self.frozen(devices, sample, true, audit) {
                        Frozen::Strict if !tie => {
                            self.arrival = Arrival::Presolved;
                            return plan;
                        }
                        Frozen::Recompute if !tie => return plan,
                        Frozen::Tied if !tie && self.touches(devices, &system.rhs, sample) => {
                            self.confirmed = true;
                            self.kept = true;
                            return plan;
                        }
                        _ => {}
                    }
                }
                // The departure mode does not survive the interval. It is the
                // discrete departure if its start margins are strict in the
                // start constraints; a positive endpoint equals those only
                // when the constraints determine every unknown.
                if decided
                    || (strict(devices, &system.rhs)
                        && (instant || system.unique_step(devices, &[], Sample::step(time, time))))
                {
                    break;
                }
                decided = true;
                let before: Vec<_> = devices.iter().map(|d| d.conducting).collect();
                if !commutation::departure(devices, system, time, None) {
                    break;
                }
                plan.departed = devices
                    .iter()
                    .zip(before)
                    .filter(|(d, on)| d.conducting != *on)
                    .count();
            }
        }
        let resume = if resumed { self.events.last() } else { None };
        let found =
            commutation::event_sequence(devices, size, self.origin, end, &system.rhs, resume);
        self.kept = matches!(&found, Ok(batch) if batch.is_empty())
            && commutation::admissible_at(devices, size, self.origin, next, resume);
        // A general exit must consume a strictly later binary64 time. When
        // its lower witness does not, the step to its upper witness may.
        let found = match found {
            Ok(batch)
                if batch
                    .first()
                    .is_some_and(|r| r.endpoint_signs && r.display(next) <= time) =>
            {
                commutation::close(devices, size, self.origin, &batch[0], resume)
                    .map(|root| vec![root])
            }
            found => found,
        };
        match found {
            Ok(batch)
                if batch
                    .first()
                    .is_some_and(|r| !r.endpoint_signs || r.display(next) > time) =>
            {
                plan.time = batch[0].display(next);
                self.events = batch;
                self.arrival = Arrival::Events;
            }
            other => {
                // No certified event: the whole interval is one complementarity
                // solve from the last accepted state. An unordered overlap, a
                // bracket without progress or a failed event certificate
                // leaves the transition time undetermined.
                self.unresolved = !matches!(&other, Ok(batch) if batch.is_empty());
                self.history = if resumed { self.events.pop() } else { None };
                self.events.clear();
            }
        }
        plan
    }

    /// The departure mode ends inside the tie band without leaving it: the
    /// exact rows admit every margin, and a margin that is exactly zero at
    /// the end had no strictly positive start. A contact or an identically
    /// zero margin is not an exit; the endpoint is still solved and
    /// confirmed as a complementarity problem.
    fn touches(&mut self, devices: &[Device<'a>], start: &[f64], sample: Sample) -> bool {
        // The verdict is a function of these inputs alone. A circuit resting
        // at a tie repeats them at every step.
        self.key.clear();
        self.key.push(sample.h.to_bits());
        if self.forced {
            self.key.push(sample.time.to_bits());
        }
        for d in devices {
            match d.kind {
                Kind::Storage(s) => self.key.push(s.state.to_bits()),
                Kind::Resistance {
                    ohms,
                    input: Some(_),
                } => self.key.push(ohms.to_bits()),
                Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => self.key.push(
                    u64::from(d.driven) * 4
                        + u64::from(d.conducting) * 2
                        + u64::from(margin(d, start).is_some_and(|m| m <= SWITCH_EPSILON)),
                ),
                _ => {}
            }
        }
        if self.key == self.touched {
            return true;
        }
        let groups = self
            .ahead
            .rectifiers
            .take()
            .expect("frozen solve built the groups");
        let reduced = (!groups.is_empty()).then(|| rectifiers::reduce(devices, &groups));
        let mode = reduced.as_deref().unwrap_or(devices);
        let grouped = |j| groups.iter().any(|g| g.contains(j));
        let touches = match right_limit::candidate_at(mode, &mut self.ahead, sample, false, None) {
            right_limit::Candidate::Valid { derivatives, .. } => {
                groups
                    .iter()
                    .all(|g| g.keeps_paths(devices, mode, &derivatives[0]))
                    && mode.iter().enumerate().all(|(j, d)| {
                        switch_sign(d).is_none() || {
                            let exact = right_limit::rectifier_margin(d, &derivatives[0]);
                            exact.is_positive()
                                || (!grouped(j)
                                    && margin(&devices[j], start)
                                        .is_some_and(|m| m <= SWITCH_EPSILON))
                        }
                    })
            }
            _ => false,
        };
        self.ahead.rectifiers = Some(groups);
        if touches {
            std::mem::swap(&mut self.touched, &mut self.key);
        }
        touches
    }

    /// Binary64 solve that keeps the departure mode. Only strictly signed
    /// margins of every physical rectifier certify the endpoint.
    fn frozen(
        &mut self,
        devices: &[Device<'a>],
        sample: Sample,
        accept: bool,
        audit: &mut Option<audit::Collector>,
    ) -> Frozen {
        let phase = if accept {
            audit::Phase::PositiveStep
        } else {
            audit::Phase::Trial
        };
        let mut search = audit::Search::new(audit.as_mut(), phase);
        let system = &mut self.ahead;
        let groups = system.rectifiers.take().unwrap_or_else(|| {
            let groups = rectifiers::groups(devices);
            system.contracted_nodes = groups
                .iter()
                .flat_map(rectifiers::Group::interior_nodes)
                .collect();
            groups
        });
        let reduced = (!groups.is_empty()).then(|| rectifiers::reduce(devices, &groups));
        let mode = reduced.as_deref().unwrap_or(devices);
        search.choices(mode);
        search.f64_iteration();
        system.clear();
        for device in mode {
            constitutive::assemble_float(system, device, sample);
        }
        search.snapshot(system);
        search.elimination();
        let mut result = if system.solve().is_err() || system.rhs.iter().any(|v| !v.is_finite()) {
            Frozen::Violated
        } else if let Some(least) = least_margin(mode, &system.rhs).filter(|m| *m <= SWITCH_EPSILON)
        {
            if least < -SWITCH_EPSILON {
                Frozen::Violated
            } else {
                Frozen::Tied
            }
        } else if mode
            .iter()
            .any(|d| d.needs_exact_endpoint(sample, &system.rhs))
        {
            Frozen::Recompute
        } else {
            search.ties(0);
            search.outcome(SearchOutcome::StrictMargins);
            search.accept_f64(mode, sample, &system.rhs, false);
            Frozen::Strict
        };
        if let (Frozen::Strict, Some(reduced)) = (&result, &reduced) {
            // The reduced short hides which parallel path carries the current.
            self.scratch.clone_from_slice(devices);
            rectifiers::restore(&mut self.scratch, reduced, &groups, &mut system.rhs, &[]);
            let kept = devices.iter().zip(&self.scratch).all(|(d, s)| {
                d.conducting == s.conducting
                    && switch_sign(s).is_none_or(|sign| {
                        !s.conducting || sign * system.rhs[s.branch()] > SWITCH_EPSILON
                    })
            });
            if !kept {
                // The exact representative current decides the paths.
                result = Frozen::Tied;
            }
        }
        system.rectifiers = Some(groups);
        if !matches!(result, Frozen::Strict) {
            search.discard();
        }
        result
    }
}

/// Oriented conducting current or blocking reverse voltage of a rectifier.
fn margin(d: &Device<'_>, x: &[f64]) -> Option<f64> {
    let sign = switch_sign(d)?;
    Some(
        sign * if d.conducting {
            x[d.branch()]
        } else {
            -d.voltage(x)
        },
    )
}

fn least_margin(devices: &[Device<'_>], x: &[f64]) -> Option<f64> {
    devices
        .iter()
        .filter_map(|d| margin(d, x))
        .min_by(f64::total_cmp)
}

/// Every rectifier margin of this mode is outside the tie band.
fn strict(devices: &[Device<'_>], x: &[f64]) -> bool {
    least_margin(devices, x).is_none_or(|m| m > SWITCH_EPSILON)
}
