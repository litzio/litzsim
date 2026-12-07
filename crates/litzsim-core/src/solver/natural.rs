//! Natural rectifier transitions of one positive interval of the time loop.
//!
//! `plan` chooses the next boundary, `arrive` accepts the electrical state
//! there and `right_limit` commits the outgoing state. An accepted positive
//! endpoint is either the discrete complementarity solution of its interval
//! or the state restored from a localized event. If the interval can contain
//! an unlocalized exit, acceptance also requires a certified next history.
//!
//! A mode whose margins have a confirmed form leaves at the exact root of
//! its event equality (`commutation::event_sequence`). Any other mode is
//! bracketed by binary64 trials of the frozen mode: `lo` still keeps every
//! margin and `hi` violates one. Both are then ordinary boundaries of the
//! timeline. `lo` is accepted like a grid point, and the complementarity
//! step from `lo` to `hi` switches the mode.
use super::commutation::{self, Root, SinePrefix};
use super::{
    Clock, Device, Error, Kind, ROOT_TIME_TOLERANCE, SWITCH_EPSILON, Sample, SearchOutcome, System,
    audit, rectifiers, right_limit, same_clock_time, solve_edge, solve_sample, solve_selected,
    switch_sign, within_relative_tie,
};
use num_traits::Signed;
use std::collections::{BTreeMap, BTreeSet};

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
    /// No binary64 sign: a margin inside the tie band, a parallel path
    /// whose carrier only the exact representative current decides, or rows
    /// without a finite binary64 solution, as around a floating potential.
    Undecided,
    /// A margin beyond the tie band on the forbidden side.
    Violated,
}

/// Sign of the departure mode at a trial time.
enum Side {
    /// Every margin is outside the tie band: the binary64 solve is accepted.
    Strict,
    /// Every margin is admissible, by the exact rows where binary64 ties.
    Admissible,
    Violated,
    Unknown,
}

/// A boundary placed by the endpoint signs of a general margin.
struct Split {
    /// The upper witness, reached by the complementarity step that leaves
    /// the departure mode. Otherwise the lower witness, which keeps it.
    upper: bool,
    /// Strictly inside the scheduled interval.
    internal: bool,
    /// Physical branches switched by the arriving step.
    changed: usize,
}

pub(super) struct Natural<'a> {
    instant_solver: right_limit::instant::TrapezoidalInstant,
    pencil_cache: commutation::PencilCache,
    tie_series: right_limit::Cache,
    use_event_rows_for_linear: bool,
    root_trials: super::reduced::Cache,
    root_models: commutation::RootCache,
    dc_sweep: Option<super::cutsets::bounds::DcSweep>,
    driven_sweep: Option<super::cutsets::bounds::DcSweep>,
    sweep_workspace: super::cutsets::bounds::SweepWorkspace,
    trapezoidal: bool,
    reflected: bool,
    dynamic: bool,
    cache: commutation::EventCache,
    arrival: Arrival,
    events: Vec<Root>,
    /// Exact event state that starts the remainder of an interrupted interval.
    history: Option<Root>,
    accepted_origin: Option<Root>,
    audit_origin: Option<Root>,
    origin: f64,
    proposed: f64,
    prefix: Option<(f64, SinePrefix)>,
    grid_zero_frequency: Option<f64>,
    grid_zero_tones: Vec<f64>,
    multi_source_loop: bool,
    locked_phases: BTreeMap<Vec<u64>, Option<Vec<f64>>>,
    ahead: System,
    scratch: Vec<Device<'a>>,
    departure: Vec<bool>,
    rectifying: bool,
    /// A sine source makes every exact solve depend on its time.
    forced: bool,
    phased: bool,
    /// Inputs of the last confirmed tie, and the same inputs being tested.
    touched: Vec<u64>,
    key: Vec<u64>,
    /// The exact rows admitted the departure mode at the planned endpoint.
    confirmed: bool,
    /// Their certificate, for the solve that accepts that endpoint.
    prepared: Option<right_limit::Prepared>,
    /// The departure mode stays admissible up to the planned endpoint.
    kept: bool,
    /// The boundary being reached is a witness of a general exit.
    split: Option<Split>,
    /// Upper witness that the mode kept at the lower one has yet to reach.
    pending: Option<f64>,
    driven_bracket: Option<commutation::WitnessBracket<'a>>,
    driven_grid_start: Option<Vec<bool>>,
    driven_accepted: Option<commutation::AcceptedRows<'a>>,
    driven_witness: Option<f64>,
    /// Modes found without a confirmed form. Their topology decides it for
    /// every state and resistance but isolated ones, and there the general
    /// bracket still finds the single exit of an affine margin.
    formless: BTreeSet<Vec<u64>>,
    /// Search cost since the last accepted sample.
    work: audit::CommutationWork,
}

/// Counts of one planned departure for the caller's row and audit.
pub(super) struct Plan {
    pub(super) time: f64,
    /// Branches whose discrete departure differs from the accepted mode.
    pub(super) departed: usize,
}

impl<'a> Natural<'a> {
    pub(super) fn share_storage_pencil(&mut self, system: &mut System) {
        self.ahead.storage_pencil = system.storage_pencil.share();
    }

    pub(super) fn new(
        devices: &[Device<'a>],
        size: usize,
        trapezoidal: bool,
        step: f64,
        audit_enabled: bool,
    ) -> Self {
        let dynamic = devices.iter().any(|d| d.storage().is_some());
        let forced = devices.iter().any(|d| matches!(d.kind, Kind::Sine(..)));
        let phased = commutation::phased(devices);
        let frequency = commutation::single_frequency(devices);
        let multi_source_loop = trapezoidal
            && dynamic
            && frequency.is_none()
            && forced
            && super::dependent::Cache::default().possible(devices, size, Sample::step(1., 0.));
        Self {
            trapezoidal,
            reflected: super::has_transformer(devices),
            dynamic,
            instant_solver: Default::default(),
            pencil_cache: Default::default(),
            tie_series: Default::default(),
            use_event_rows_for_linear: false,
            root_trials: Default::default(),
            root_models: commutation::RootCache::new(step),
            dc_sweep: (dynamic && !forced)
                .then(|| super::cutsets::bounds::DcSweep::new(devices, step, trapezoidal)),
            driven_sweep: forced
                .then(|| super::cutsets::bounds::DcSweep::new(devices, step, trapezoidal)),
            sweep_workspace: Default::default(),
            cache: commutation::EventCache::new(trapezoidal),
            arrival: Arrival::Complementarity,
            events: Vec::new(),
            history: None,
            accepted_origin: None,
            audit_origin: None,
            origin: 0.0,
            proposed: 0.0,
            prefix: frequency
                .filter(|_| !dynamic)
                .map(|f| (f, SinePrefix::default())),
            grid_zero_frequency: frequency.filter(|_| trapezoidal && dynamic),
            grid_zero_tones: if !phased && trapezoidal && dynamic && forced && frequency.is_none() {
                devices
                    .iter()
                    .filter_map(|d| match d.kind {
                        Kind::Sine(a, f, _) if a != 0. && f != 0. => Some(f),
                        _ => None,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            multi_source_loop,
            locked_phases: Default::default(),
            ahead: System::with_step(size, step),
            scratch: devices.to_vec(),
            departure: Vec::new(),
            rectifying: devices
                .iter()
                .any(|d| matches!(d.kind, Kind::Diode | Kind::Nmos(_))),
            forced,
            phased,
            touched: Vec::new(),
            key: Vec::new(),
            confirmed: false,
            prepared: None,
            kept: false,
            split: None,
            pending: None,
            driven_bracket: None,
            driven_grid_start: None,
            driven_accepted: None,
            driven_witness: None,
            formless: BTreeSet::new(),
            work: audit::CommutationWork::new(
                audit_enabled
                    .then(super::thread_cycles)
                    .flatten()
                    .map(|_| 0),
            ),
        }
    }

    /// Handoff after the caller certifies and records the left storage.
    /// Evaluate the right mode at zero width and install only its outputs
    /// and slopes. A restart alone does not localize a natural event.
    pub(super) fn restart_from_accepted_storage(
        &mut self,
        devices: &mut [Device<'a>],
        system: &mut System,
        sample: Sample,
        event: Option<&Root>,
        audit: &mut Option<audit::Collector>,
    ) -> Result<(), Error> {
        let solution = self.instant_solver.restart(
            devices,
            system.rhs.len(),
            sample,
            event,
            &mut self.work.event_limit,
        )?;
        Self::set_slopes(devices, &solution.slopes);
        super::cutsets::restart(devices, &solution.winding_slopes);
        system.rhs = solution.values;
        if let Some(a) = audit {
            a.observe_sharing(devices, sample, &solution.sharing, &system.rhs);
        }
        Ok(())
    }

    fn set_slopes(devices: &mut [Device<'a>], slopes: &[f64]) {
        let mut slopes = slopes.iter();
        for d in devices {
            if let Kind::Storage(s) = &mut d.kind {
                s.slope = Some(
                    *slopes
                        .next()
                        .expect("each store has an instantaneous slope"),
                );
            }
        }
        debug_assert!(slopes.next().is_none());
    }

    /// A continuous right limit supplies one common history to all discrete
    /// candidates. Keep its derivative even if a tied label changes at h=0+.
    pub(super) fn depart_instant(
        &mut self,
        devices: &mut [Device<'a>],
        system: &mut System,
        time: f64,
        audit: &mut Option<audit::Collector>,
    ) -> Result<bool, Error> {
        if !self.trapezoidal || !self.dynamic || strict(devices, &system.rhs) {
            return Ok(false);
        }
        let before = system
            .voltage_modes
            .get(devices, system.rhs.len(), Sample::step(1., 0.));
        let changed = commutation::departure(
            devices,
            system,
            time,
            self.events.last(),
            false,
            &mut self.work.departure,
            &mut self.instant_solver.series,
        );
        if changed
            && before
                != system
                    .voltage_modes
                    .get(devices, system.rhs.len(), Sample::step(1., 0.))
        {
            let origin = self.events.last().cloned();
            self.restart_from_accepted_storage(
                devices,
                system,
                Sample::step(time, time),
                origin.as_ref(),
                audit,
            )?;
        }
        Ok(changed)
    }

    pub(super) fn trap_event(&self) -> Option<&Root> {
        (self.trapezoidal && matches!(self.arrival, Arrival::Events))
            .then(|| self.events.last())
            .flatten()
    }

    pub(super) fn finish_audit(&self, mut collector: audit::Collector) -> audit::Audit {
        // The final right limit can do work after the last call to arrive.
        self.work.count_solver_work(&mut collector.work_counters);
        collector.finish()
    }

    /// This boundary has its own right-limit solve: a localized event or a
    /// witness of a general exit.
    pub(super) fn at_event(&self) -> bool {
        matches!(self.arrival, Arrival::Events) || self.split.is_some()
    }

    pub(super) fn arrival_sample(&self, sample: Sample) -> Sample {
        match self.arrival {
            Arrival::Events => self.events[0].relative_arrival(sample),
            Arrival::Complementarity | Arrival::Presolved => self
                .history
                .as_ref()
                .map_or(sample, |root| root.relative_remainder(sample)),
        }
    }

    /// Accept the electrical left state of the boundary chosen by `plan`.
    pub(super) fn arrive(
        &mut self,
        devices: &mut [Device<'a>],
        system: &mut System,
        clocks: &[Clock<'_>],
        sample: Sample,
        comparator: bool,
        audit: &mut Option<audit::Collector>,
    ) -> Result<(), Error> {
        self.accepted_origin = None;
        self.driven_accepted = (!self.trapezoidal
            && self.driven_sweep.is_some()
            && self.split.is_some()
            && sample.h > 0.0)
            .then(|| commutation::AcceptedRows {
                start: sample.interval_start,
                devices: devices.to_vec(),
            });
        self.departure.clear();
        self.departure.extend(devices.iter().map(|d| d.conducting));
        if let Some(a) = audit {
            a.retain_event_rows(comparator || self.split.is_some());
            a.commutation.work.absorb(&mut self.work);
        }
        match self.arrival {
            Arrival::Events => {
                let first = &self.events[0];
                for &index in &first.arrival_changes {
                    devices[index].conducting = !devices[index].conducting;
                }
                first.restore_left(devices, system);
                if let Some(a) = audit {
                    let history = self.audit_origin.take();
                    a.observe_localized_arrival(
                        devices,
                        sample,
                        &self.events,
                        history.as_ref(),
                        self.trapezoidal && self.dynamic,
                        &system.rhs,
                        comparator,
                        self.use_event_rows_for_linear,
                    );
                    if !self.use_event_rows_for_linear {
                        a.observe_instant(
                            devices,
                            &system.rhs,
                            Some(first),
                            Sample::step(sample.time, sample.time),
                        );
                    }
                    for e in &self.events {
                        a.event(e, sample.time != self.proposed);
                    }
                }
            }
            Arrival::Presolved => {
                std::mem::swap(&mut system.rhs, &mut self.ahead.rhs);
                system.winding_solution = self.ahead.winding_solution.take();
                system.exact_endpoints = std::mem::take(&mut self.ahead.exact_endpoints);
                if let Some(root) = self.history.take() {
                    system.sharing.clear();
                    system.exact = false;
                    self.accepted_origin = Some(root);
                }
            }
            Arrival::Complementarity => {
                let history = self.history.take();
                match history.as_ref() {
                    Some(root) => self.work.remainder.timed(|work| {
                        let before = audit.as_ref().map(|a| a.exact_candidate_solves);
                        system.remainder_rows = self.ahead.remainder_rows.take();
                        let result = solve_selected(
                            devices,
                            system,
                            clocks,
                            sample,
                            Some(root),
                            audit::Phase::accepted(sample),
                            audit,
                        );
                        system.remainder_rows = None;
                        if let Some((a, before)) = audit.as_ref().zip(before) {
                            work.selected_exact_solves += a.exact_candidate_solves - before;
                        }
                        result
                    })?,
                    None => {
                        system.confirmed = std::mem::take(&mut self.confirmed);
                        system.prepared = self.prepared.take();
                        let started = std::time::Instant::now();
                        let short = self.split.as_ref().is_some_and(|s| s.upper);
                        let cycles = short
                            .then(|| self.work.short_interval.start_cycles())
                            .flatten();
                        solve_sample(
                            devices,
                            system,
                            clocks,
                            sample,
                            audit::Phase::accepted(sample),
                            audit,
                        )?;
                        if short {
                            self.work.short_interval.add_cycles(cycles, 0);
                            self.work.short_interval.calls += 1;
                            self.work.short_interval.time_s += started.elapsed().as_secs_f64();
                        }
                    }
                }
                let changed = devices
                    .iter()
                    .zip(&self.departure)
                    .filter(|(d, on)| d.conducting != **on)
                    .count();
                if let Some(split) = &mut self.split {
                    // The witnesses localized this change within their width.
                    split.changed = changed;
                } else if sample.h > 0.0 && changed != 0 && !self.kept {
                    return Err(interval_error(devices, sample.interval_start, sample.time));
                }
                self.accepted_origin = history;
            }
        }
        if let Some(accepted) = &mut self.driven_accepted {
            for (before, after) in accepted.devices.iter_mut().zip(devices.iter()) {
                before.conducting = after.conducting;
            }
        }
        if !matches!(self.arrival, Arrival::Events)
            && sample.h > 0.
            && let Some(a) = audit
        {
            a.observe_event_endpoint(
                comparator,
                self.split.as_ref().map(|split| split.upper),
                system.rhs.len(),
            );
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
        left: Option<commutation::CommandHistory>,
        audit: &mut Option<audit::Collector>,
    ) -> Result<bool, Error> {
        let limit = Sample {
            time,
            h: 0.0,
            interior: (time + next) / 2.0,
            interval_start: time,
        };
        let events = if matches!(self.arrival, Arrival::Events) {
            self.events.as_slice()
        } else {
            &[]
        };
        let mut visible = switching
            || events.iter().any(|e| !e.branches.is_empty())
            || events
                .first()
                .zip(events.last())
                .is_some_and(|(first, last)| first.left_differs(&last.right));
        if self.trapezoidal && switching {
            super::update_drives(devices, clocks, limit);
            let anchor = match events.last() {
                Some(e) => Some(e.clone()),
                None => match left {
                    Some(left) => left.anchor(
                        devices,
                        system.rhs.len(),
                        self.accepted_origin.as_ref(),
                        &mut self.work.event_limit,
                    )?,
                    None => None,
                },
            };
            self.restart_from_accepted_storage(devices, system, limit, anchor.as_ref(), audit)?;
            if let Some(a) = audit {
                a.observe_instant(devices, &system.rhs, anchor.as_ref(), limit);
            }
        } else if let Some(split) = self.split.take() {
            // A witness of a general exit is an ordinary boundary with its
            // own right limit. Without a command its accepted mode already
            // is the candidate that a commanded edge seeds by a short step.
            self.scratch.clone_from_slice(devices);
            self.ahead.rhs.clone_from(&system.rhs);
            let started = std::time::Instant::now();
            let cycles = self.work.event_limit.start_cycles();
            let solved = if switching {
                solve_edge(devices, system, clocks, limit, next, None, audit)
            } else {
                #[cfg(test)]
                right_limit::instant::comparison::observe(devices, system.rhs.len(), limit, None);
                system.seeded = true;
                solve_sample(
                    devices,
                    system,
                    clocks,
                    limit,
                    audit::Phase::Boundary,
                    audit,
                )
            };
            self.work.event_limit.calls += 1;
            self.work.event_limit.add_cycles(cycles, 0);
            self.work.event_limit.time_s += started.elapsed().as_secs_f64();
            let mut changed = split.changed;
            match solved {
                Ok(()) => {
                    let switched = devices
                        .iter()
                        .zip(&self.scratch)
                        .filter(|(d, left)| d.conducting != left.conducting)
                        .count();
                    // Where binary64 rows solve the right limit, the stored
                    // state determines every unknown: the left values obey
                    // the same equations and the two sides are one row.
                    visible |=
                        switched != 0 || (system.exact && differs(&self.ahead.rhs, &system.rhs));
                    if !switching {
                        changed += switched;
                    }
                }
                Err(error) if switching => return Err(error),
                Err(_) => return Err(interval_error(devices, time, time)),
            }
            if changed != 0 {
                self.pending = None;
            }
            if let Some(a) = audit {
                a.split(split.internal, changed);
            }
        } else if switching {
            solve_edge(devices, system, clocks, limit, next, events.last(), audit)?;
        } else if let Some(last) = events.last() {
            for e in events {
                #[cfg(test)]
                right_limit::instant::comparison::observe(
                    devices,
                    system.rhs.len(),
                    limit,
                    Some(e),
                );
                for &j in &e.branches {
                    devices[j].conducting = !devices[j].conducting;
                }
            }
            system.rhs.clone_from(&last.right);
            last.restore_storage(devices, system);
            if self.trapezoidal {
                Self::set_slopes(devices, &last.slopes);
                super::cutsets::restart(devices, &last.winding_slopes);
            }
            if let Some(a) = audit {
                a.observe_instant(devices, &system.rhs, Some(last), limit);
                a.observe_sharing(devices, limit, &last.sharing, &system.rhs);
            }
        } else {
            return Ok(false);
        }
        system.accept_storage(devices, limit)?;
        if self.depart_instant(devices, system, time, audit)? {
            visible = true;
            if let Some(a) = audit {
                a.observe_instant(devices, &system.rhs, self.trap_event(), limit);
            }
        }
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
    ) -> Result<Plan, Error> {
        let driven_witness = self.driven_witness.take().filter(|_| !switching);
        let (next, end) = driven_witness
            .filter(|&t| time < t && t < next)
            .map_or((next, end), |t| (t, t));
        let continuing = matches!(self.arrival, Arrival::Events);
        let pencil = self.dynamic
            && (self.trapezoidal
                || self.reflected
                || driven_witness.is_some()
                || continuing && self.driven_sweep.is_some())
            || continuing && self.events.last().is_some_and(Root::has_phase_history);
        let resumed = continuing && !switching && !pencil;
        let origin = if pencil && continuing {
            self.events.pop()
        } else {
            None
        };
        self.audit_origin = if audit.is_some() {
            origin.clone()
        } else {
            None
        };
        let witness = self.pending.take().filter(|_| !switching);
        self.driven_bracket = self
            .driven_bracket
            .take()
            .filter(|bracket| !switching && bracket.lo == time);
        self.driven_grid_start = (!switching
            && (!instant || self.driven_accepted.is_some())
            && time > 0.0
            && !self.trapezoidal)
            .then(Vec::new);
        if !resumed {
            self.origin = time;
            self.events.clear();
        }
        self.arrival = Arrival::Complementarity;
        self.confirmed = false;
        self.prepared = None;
        self.ahead.remainder_rows = None;
        self.kept = false;
        self.proposed = next;
        self.use_event_rows_for_linear = false;
        let mut plan = Plan {
            time: next,
            departed: 0,
        };
        if !self.rectifying {
            return Ok(plan);
        }
        let size = system.rhs.len();
        let mut interval_certified = false;
        if self.interior(
            devices,
            system,
            time,
            next,
            end,
            origin.as_ref(),
            &mut plan,
            &mut interval_certified,
            audit,
        )? {
            return Ok(plan);
        }
        if let Some(root) = origin {
            let sample = root.relative_remainder(Sample::step(next, time));
            if self.dc_sweep.is_some()
                && self.dc_interior(
                    devices,
                    system,
                    time,
                    next,
                    end,
                    Some(&root),
                    None,
                    &mut plan,
                    audit,
                )?
            {
                return Ok(plan);
            }
            let fast = self.ahead.remainder_rows.is_none()
                && self.work.remainder.timed(|work| {
                    let mut search =
                        audit::Search::new(audit.as_mut(), audit::Phase::accepted(sample));
                    let fast = if super::has_transformer(devices) {
                        // A clear DC prefix above covers the remainder.
                        self.dc_sweep.is_some()
                            && next <= end
                            && self.ahead.try_reflected_step(
                                devices,
                                sample,
                                Some(&root),
                                false,
                                &mut search,
                            )
                    } else {
                        self.ahead
                            .try_event_step(devices, sample, Some(&root), &mut search)
                    };
                    if !fast {
                        search.discard();
                    }
                    work.f64_solves += u64::from(fast);
                    fast
                });
            if fast {
                self.arrival = Arrival::Presolved;
            }
            let kept = fast
                || commutation::keeps_remainder(
                    devices,
                    size,
                    sample,
                    &root,
                    &mut self.work.remainder,
                    Some(&mut self.ahead.remainder_rows),
                ) == Some(true);
            if !kept
                && (!self.forced
                    || system
                        .voltage_modes
                        .get(devices, size, Sample::step(next, time))
                        .is_some()
                    || root.has_phase_history())
                && self.isolate(devices, size, time, next, end, Some(&root), &mut plan)
            {
                return Ok(plan);
            }
            if (kept || driven_witness.is_some())
                && !interval_certified
                && self.driven_sweep.is_some()
                && let verdict = self.driven_interval(devices, system, time, end, Some(&root), None)
                && verdict != Some(commutation::DrivenInterval::Clear)
            {
                let end = match verdict {
                    Some(commutation::DrivenInterval::ExitBefore { upper, .. }) => upper,
                    _ => end,
                };
                self.arrival = Arrival::Complementarity;
                if self.isolate(devices, size, time, next, end, Some(&root), &mut plan) {
                    return Ok(plan);
                }
                return Err(interval_error(devices, time, next));
            }
            if !kept {
                return Err(interval_error(devices, time, next));
            }
            self.kept = true;
            self.history = Some(root);
            return Ok(plan);
        }
        if resumed {
            // An event's right limit is exact. Only its ties need the
            // discrete expansion before the remainder departs.
            if !strict(devices, &system.rhs) {
                commutation::departure(
                    devices,
                    system,
                    time,
                    self.events.last(),
                    false,
                    &mut self.work.departure,
                    &mut self.instant_solver.series,
                );
            }
            let resume = self.events.last();
            let found = commutation::event_sequence(
                devices,
                size,
                self.origin,
                end,
                resume,
                &mut self.work,
                &mut self.cache,
            );
            match found {
                Ok(Some(batch)) if !batch.is_empty() => {
                    plan.time = batch[0].display(next);
                    if audit.is_some() {
                        self.audit_origin = self.events.last().cloned();
                    }
                    self.events = batch;
                    self.arrival = Arrival::Events;
                    return Ok(plan);
                }
                // The mode entered by the event has no confirmed form. Its
                // exits are those of an ordinary interval from that state.
                Ok(None) => {
                    self.origin = time;
                    self.events.clear();
                }
                other => {
                    // No further event: the remainder is one complementarity
                    // solve from the exact state of the last one. A failed
                    // event certificate leaves the transition undetermined.
                    let root = self.events.pop().unwrap();
                    self.events.clear();
                    if self.driven_sweep.is_some() && (self.dynamic || other.is_err()) {
                        if self.certify_driven_remainder(
                            devices,
                            system,
                            time,
                            next,
                            end,
                            Some(&root),
                            &mut plan,
                        )? {
                            return Ok(plan);
                        }
                    } else if other.is_err() {
                        return Err(interval_error(devices, time, next));
                    }
                    self.kept = commutation::admissible_at(
                        devices,
                        size,
                        self.origin,
                        next,
                        Some(&root),
                        &mut self.work.remainder,
                    ) == Some(true);
                    self.history = Some(root);
                    return Ok(plan);
                }
            }
        }
        // At a grid-coincident line zero a rounded voltage can have
        // either sign. Look through the clock tie for a certified exit
        // before the ordinary frozen endpoint can keep the old labels.
        if let Some(upper) = self
            .grid_zero_frequency
            .into_iter()
            .chain(self.grid_zero_tones.iter().copied())
            .filter_map(|f| commutation::line_zero_bound(time, next, f))
            .max_by(f64::total_cmp)
            && self.isolate(devices, size, time, next, upper, None, &mut plan)
        {
            return Ok(plan);
        }
        if let Some(hi) = witness
            && time < hi
            && hi <= next
            && matches!(self.side(devices, size, time, hi, audit), Side::Violated)
        {
            // The mode kept at the lower witness leaves by the upper one in
            // its new history as well: the step between them switches it.
            plan.time = hi;
            self.split = Some(Split {
                upper: true,
                internal: hi != next,
                changed: 0,
            });
            return Ok(plan);
        }
        // Otherwise that trial is discarded and the interval proceeds as usual.
        let mut decided = false;
        let mut held;
        loop {
            held = None;
            let clear = self
                .prefix
                .as_mut()
                .is_none_or(|(f, p)| p.excludes(devices, size, time, end, *f, &mut self.cache));
            if clear {
                // A root inside the stop tie leaves the stop itself
                // admissible. Only the exact coordinate of a confirmed form
                // can lie in that tie.
                let tie = end != next
                    && !self.formless.contains(mode_key(devices, &mut self.key))
                    && match self.frozen(devices, Sample::step(end, time), false, audit) {
                        Frozen::Strict => false,
                        // A zero margin can persist through the stop tie. Prove
                        // the whole interval before using the usual endpoint
                        // checks: a genuine exit can still lie after next.
                        Frozen::Undecided if self.trapezoidal && self.dynamic => {
                            !commutation::keeps_multitone_interval(
                                devices,
                                size,
                                time,
                                end,
                                None,
                                &mut self.work.root_search,
                            )
                        }
                        _ => true,
                    };
                if !tie {
                    let sample = Sample::step(next, time);
                    let proof = (self.reflected
                        && self.trapezoidal
                        && self.dc_sweep.is_some()
                        && end == next
                        && self.ahead.storage_pencil.nominal(sample)
                        && self
                            .ahead
                            .rectifiers
                            .as_ref()
                            .map_or_else(|| rectifiers::groups(devices).is_empty(), Vec::is_empty))
                    .then(|| self.ahead.storage_pencil.plan(devices, sample, size))
                    .flatten();
                    let (prefix, step) =
                        proof.map_or((None, None), |(prefix, step)| (Some(prefix), step));
                    // A strictly admissible start and a negative witness use
                    // the same pencil. The root solver still proves the
                    // prefix and the new right limit before accepting an exit.
                    if prefix == Some(super::storage_pencil::Prefix::Exit)
                        && self.isolate_reduced(devices, size, time, next, &mut plan)
                    {
                        return Ok(plan);
                    }
                    let outcome = if let Some(step) = step {
                        self.ahead.rectifiers.get_or_insert_with(Vec::new);
                        let mut search =
                            audit::Search::new(audit.as_mut(), audit::Phase::PositiveStep);
                        search.choices(devices);
                        search.f64_iteration();
                        self.ahead
                            .accept_reflected_step(devices, sample, None, step, &mut search);
                        Frozen::Strict
                    } else {
                        self.frozen_with_storage(devices, sample, true, prefix.is_none(), audit)
                    };
                    let contact = matches!(outcome, Frozen::Undecided)
                        && self.touches(devices, &system.rhs, sample, audit.is_some());
                    if contact || matches!(outcome, Frozen::Strict | Frozen::Recompute) {
                        if !interval_certified
                            && self.prefix.is_none()
                            && self.driven_sweep.is_some()
                            && let verdict = self.driven_interval(
                                devices,
                                system,
                                time,
                                end,
                                None,
                                contact.then_some(next),
                            )
                            && !matches!(
                                verdict,
                                Some(
                                    commutation::DrivenInterval::Clear
                                        | commutation::DrivenInterval::AtClock
                                )
                            )
                        {
                            let end = match verdict {
                                Some(commutation::DrivenInterval::ExitBefore { upper, .. }) => {
                                    upper
                                }
                                _ => end,
                            };
                            if !self.isolate(devices, size, time, next, end, None, &mut plan) {
                                return Err(interval_error(devices, time, next));
                            }
                            if !same_clock_time(plan.time, next)
                                || !same_clock_time(self.events[0].lo, next)
                                || !same_clock_time(self.events[0].hi, next)
                            {
                                self.prepared = None;
                                if let Some(commutation::DrivenInterval::ExitBefore {
                                    witness, ..
                                }) = verdict
                                    && self.dynamic
                                    && plan.time < witness
                                    && witness < next
                                {
                                    self.driven_witness = Some(witness);
                                }
                                return Ok(plan);
                            }
                            // The certified first exit is at the existing
                            // clock boundary. Keep its endpoint representation.
                            self.events.clear();
                            self.arrival = Arrival::Complementarity;
                            self.use_event_rows_for_linear = false;
                            plan.time = next;
                        }
                        if matches!(outcome, Frozen::Strict) {
                            self.arrival = Arrival::Presolved;
                        }
                        self.confirmed = contact;
                        self.kept = contact;
                        if self.dc_sweep.is_some() {
                            self.dc_interior(
                                devices, system, time, next, end, None, prefix, &mut plan, audit,
                            )?;
                        }
                        return Ok(plan);
                    }
                    held = Some(outcome);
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
            if self.trapezoidal && !instant {
                self.scratch.clone_from_slice(devices);
                self.ahead.rhs.clone_from(&system.rhs);
            }
            let settled = strict(devices, &system.rhs);
            let work = &mut self.work.departure;
            if !commutation::departure(
                devices,
                system,
                time,
                None,
                settled,
                work,
                &mut self.instant_solver.series,
            ) {
                break;
            }
            if self.trapezoidal && !instant {
                // Recompute one common continuous history at the accepted
                // storage, then judge every discrete candidate with it.
                let at = Sample::step(time, time);
                if self
                    .restart_from_accepted_storage(devices, system, at, None, audit)
                    .is_err()
                {
                    devices.clone_from_slice(&self.scratch);
                    system.rhs.clone_from(&self.ahead.rhs);
                    return Err(interval_error(devices, time, time));
                }
                commutation::departure(
                    devices,
                    system,
                    time,
                    None,
                    false,
                    &mut self.work.departure,
                    &mut self.instant_solver.series,
                );
            }
            plan.departed = devices
                .iter()
                .zip(&before)
                .filter(|(d, on)| d.conducting != **on)
                .count();
            if plan.departed > 0
                && let Some(labels) = &mut self.driven_grid_start
            {
                *labels = before;
            }
            // A change of departure labels changes the frozen equations as well.
            interval_certified = false;
            if self.interior(
                devices,
                system,
                time,
                next,
                end,
                None,
                &mut plan,
                &mut interval_certified,
                audit,
            )? {
                return Ok(plan);
            }
        }
        if pencil {
            let end = if self.driven_sweep.is_some()
                && let Some(commutation::DrivenInterval::ExitBefore { upper, .. }) =
                    self.driven_interval(devices, system, time, end, None, None)
            {
                upper
            } else {
                end
            };
            if self.isolate(devices, size, time, next, end, None, &mut plan) {
                return Ok(plan);
            }
            return Err(interval_error(devices, time, next));
        }
        if !self.formless.contains(mode_key(devices, &mut self.key)) {
            let found = commutation::event_sequence(
                devices,
                size,
                self.origin,
                end,
                None,
                &mut self.work,
                &mut self.cache,
            );
            match found {
                Ok(Some(batch)) if !batch.is_empty() => {
                    plan.time = batch[0].display(next);
                    self.events = batch;
                    self.arrival = Arrival::Events;
                    return Ok(plan);
                }
                Ok(Some(_)) => {
                    if !interval_certified
                        && self.dynamic
                        && self.driven_sweep.is_some()
                        && self.certify_driven_remainder(
                            devices, system, time, next, end, None, &mut plan,
                        )?
                    {
                        return Ok(plan);
                    }
                    self.kept = commutation::admissible_at(
                        devices,
                        size,
                        self.origin,
                        next,
                        None,
                        &mut self.work.remainder,
                    ) == Some(true);
                    return Ok(plan);
                }
                Ok(None) => {
                    mode_key(devices, &mut self.key);
                    self.formless.insert(self.key.clone());
                    // The stop tie was observed for a form that does not exist.
                    held = None;
                }
                Err(_) => {
                    if self.driven_sweep.is_some() {
                        if self.certify_driven_remainder(
                            devices, system, time, next, end, None, &mut plan,
                        )? {
                            return Ok(plan);
                        }
                        self.kept = true;
                        return Ok(plan);
                    }
                    return Err(interval_error(devices, time, next));
                }
            }
        }
        if self.trapezoidal {
            // An uncertified mixed-source exit, even without storage, is
            // never committed by stepping from one bracket witness to another.
            if self.driven_sweep.is_some() {
                if self
                    .certify_driven_remainder(devices, system, time, next, end, None, &mut plan)?
                {
                    return Ok(plan);
                }
                self.kept = true;
                return Ok(plan);
            }
            return Err(interval_error(devices, time, next));
        }
        let dc_certified = self.dc_sweep.is_some();
        if dc_certified
            && self.dc_interior(
                devices, system, time, next, end, None, None, &mut plan, audit,
            )?
        {
            return Ok(plan);
        }
        let started = std::time::Instant::now();
        let cycles = self.work.root_search.start_cycles();
        self.work.root_search.calls += 1;
        self.bracket(devices, system, time, next, held, &mut plan, audit);
        self.work.root_search.add_cycles(cycles, 0);
        self.work.root_search.time_s += started.elapsed().as_secs_f64();
        if !interval_certified
            && self.driven_sweep.is_some()
            && self.certify_driven_remainder(devices, system, time, next, end, None, &mut plan)?
        {
            return Ok(plan);
        }
        if dc_certified && self.split.is_some() {
            return Err(interval_error(devices, time, next));
        }
        Ok(plan)
    }

    /// A proposed endpoint does not rule out an excursion before it.
    /// For a certified first exit, isolate using its upper witness.
    fn certify_driven_remainder(
        &mut self,
        devices: &[Device<'a>],
        system: &mut System,
        time: f64,
        next: f64,
        end: f64,
        origin: Option<&Root>,
        plan: &mut Plan,
    ) -> Result<bool, Error> {
        if self.split.as_ref().is_some_and(|split| split.upper)
            && (plan.time - time).next_up() <= ROOT_TIME_TOLERANCE
        {
            // Only the accepted sliver needs a proof when the bracket's
            // lower side is the starting clock.
            self.work.root_search.interval_checks += 1;
            if origin.is_none()
                && self
                    .root_models
                    .clock_departure(
                        devices,
                        system.rhs.len(),
                        Sample::step(plan.time, time),
                        &mut self.work.root_search,
                    )
                    .is_some()
            {
                self.work.root_search.interval_fast_clears += 1;
                return Ok(false);
            }
            self.work.root_search.interval_exact_delegations += 1;
            if let Some(commutation::DrivenInterval::ExitBefore { .. }) =
                commutation::certify_driven_interval(
                    devices,
                    system.rhs.len(),
                    time,
                    plan.time,
                    origin,
                    None,
                    None,
                    None,
                    true,
                    &mut self.work.root_search,
                    Some(&mut self.pencil_cache),
                )
            {
                return Ok(false);
            }
        }
        let clock = self.split.as_ref().and_then(|split| {
            let hi = if split.upper {
                plan.time
            } else {
                self.pending?
            };
            same_clock_time(hi, next).then_some(next)
        });
        let (upper, witness) = match self.driven_interval(devices, system, time, end, origin, clock)
        {
            Some(commutation::DrivenInterval::Clear) if self.split.is_none() => return Ok(false),
            Some(commutation::DrivenInterval::AtClock) if clock.is_some() => return Ok(false),
            Some(commutation::DrivenInterval::ExitBefore {
                lower,
                upper,
                witness,
            }) => {
                if let Some(split) = &self.split {
                    let (lo, hi) = if split.upper {
                        (time, plan.time)
                    } else {
                        (plan.time, self.pending.unwrap())
                    };
                    // The prefix is proved up to the ordered cell. Within
                    // the cell the existing sign bracket locates its exit.
                    if lo >= lower && lo <= upper && (hi <= upper || same_clock_time(hi, upper)) {
                        return Ok(false);
                    }
                }
                (upper, Some(witness))
            }
            _ => (end, None),
        };
        if !self.isolate(devices, system.rhs.len(), time, next, upper, origin, plan) {
            return Err(interval_error(devices, time, next));
        }
        self.pending = None;
        self.split = None;
        self.driven_bracket = None;
        self.prepared = None;
        if let Some(witness) = witness
            && self.dynamic
            && plan.time < witness
            && witness < next
        {
            self.driven_witness = Some(witness);
        }
        Ok(true)
    }

    fn driven_interval(
        &mut self,
        devices: &[Device<'a>],
        system: &mut System,
        time: f64,
        end: f64,
        origin: Option<&Root>,
        clock: Option<f64>,
    ) -> Option<commutation::DrivenInterval> {
        let sample = Sample::step(end, time);
        let sample = origin.map_or(sample, |root| root.relative_remainder(sample));
        self.work.root_search.interval_checks += 1;
        if self
            .driven_sweep
            .as_mut()
            .unwrap()
            .keeps(devices, system, sample, origin)
        {
            self.work.root_search.interval_fast_clears += 1;
            return Some(commutation::DrivenInterval::Clear);
        }
        if let Some(verdict) = self.root_models.driven_interval(
            devices,
            system.rhs.len(),
            sample,
            origin,
            clock,
            &mut self.work.root_search,
        ) {
            if matches!(
                verdict,
                commutation::DrivenInterval::Clear | commutation::DrivenInterval::AtClock
            ) {
                self.work.root_search.interval_fast_clears += 1;
            } else {
                self.work.root_search.interval_exact_delegations += 1;
            }
            return Some(verdict);
        }
        let verdict = commutation::certify_driven_interval(
            devices,
            system.rhs.len(),
            time,
            end,
            origin,
            self.driven_bracket.as_ref(),
            self.driven_grid_start.as_deref(),
            self.driven_accepted.as_ref(),
            false,
            &mut self.work.root_search,
            Some(&mut self.pencil_cache),
        );
        if verdict != Some(commutation::DrivenInterval::Clear) {
            self.work.root_search.interval_exact_delegations += 1;
        }
        verdict
    }

    /// An admissible DC endpoint may follow a complete forbidden excursion.
    /// The bounds use the same frozen equations and histories as the trials.
    fn dc_interior(
        &mut self,
        ds: &[Device<'a>],
        system: &mut System,
        time: f64,
        next: f64,
        end: f64,
        origin: Option<&Root>,
        prefix: Option<super::storage_pencil::Prefix>,
        plan: &mut Plan,
        audit: &mut Option<audit::Collector>,
    ) -> Result<bool, Error> {
        let size = system.rhs.len();
        let sample = Sample::step(end, time);
        let swept = origin.map_or(sample, |root| root.relative_remainder(sample));
        if prefix == Some(super::storage_pencil::Prefix::Clear)
            || prefix.is_none()
                && self.reflected
                && self.trapezoidal
                && system.storage_pencil.keeps(ds, size, swept, origin)
        {
            return Ok(false);
        }
        if self
            .dc_sweep
            .as_mut()
            .unwrap()
            .keeps(ds, system, swept, origin)
            || !ds.iter().any(|d| switch_sign(d).is_some())
        {
            return Ok(false);
        }
        if origin.is_none()
            && self
                .root_trials
                .keeps_dc_interval(ds, size, sample.h, &mut self.work.root_search)
        {
            return Ok(false);
        }
        let sample = swept;
        let reduction = system.voltage_modes.get(ds, size, sample);
        let cuts = system.singletons.branches(ds, size);
        if super::cutsets::bounds::strict_over_step(
            ds,
            size,
            sample,
            reduction.as_deref(),
            origin,
            Some(cuts),
            &mut self.sweep_workspace,
        ) {
            return Ok(false);
        }
        let cached = if (!self.trapezoidal && origin.is_none()) || super::has_transformer(ds) {
            self.root_models.driven_interval(
                ds,
                size,
                sample,
                origin,
                None,
                &mut self.work.root_search,
            )
        } else {
            None
        };
        let prefix = match cached {
            Some(commutation::DrivenInterval::Clear) => Some(None),
            Some(commutation::DrivenInterval::ExitBefore { upper, .. }) => Some(Some(upper)),
            _ => commutation::dc_prefix(
                ds,
                size,
                time,
                end,
                origin,
                &mut self.work.root_search,
                &mut self.pencil_cache,
            ),
        };
        let upper = match prefix {
            Some(None) => return Ok(false),
            Some(Some(upper)) => Some(upper),
            None => None,
        };
        self.arrival = Arrival::Complementarity;
        self.confirmed = false;
        self.prepared = None;
        self.kept = false;
        if let Some(upper) = upper {
            if self.trapezoidal || self.reflected {
                if self.isolate(ds, size, time, next, upper, origin, plan) {
                    return Ok(true);
                }
            } else {
                self.bracket(ds, system, time, upper.min(next), None, plan, audit);
                if let Some(split) = &mut self.split {
                    split.internal = plan.time != next;
                    return Ok(true);
                }
            }
        }
        Err(interval_error(ds, time, next))
    }

    /// A strict endpoint may follow a complete forbidden excursion. Certify
    /// the entire trial-length interval before returning an unsplit plan.
    fn interior(
        &mut self,
        devices: &[Device<'a>],
        system: &mut System,
        time: f64,
        next: f64,
        end: f64,
        origin: Option<&Root>,
        plan: &mut Plan,
        certified: &mut bool,
        audit: &mut Option<audit::Collector>,
    ) -> Result<bool, Error> {
        let size = system.rhs.len();
        let sample = Sample::step(end, time);
        let sample = origin.map_or(sample, |root| root.relative_remainder(sample));
        if self.phased {
            match self.driven_interval(devices, system, time, end, origin, Some(next)) {
                Some(commutation::DrivenInterval::Clear | commutation::DrivenInterval::AtClock) => {
                    *certified = true;
                    return Ok(false);
                }
                verdict => {
                    let upper = match verdict {
                        Some(commutation::DrivenInterval::ExitBefore { upper, .. }) => upper,
                        _ => end,
                    };
                    if self.isolate(devices, size, time, next, upper, origin, plan) {
                        return Ok(true);
                    }
                    return Err(interval_error(devices, time, next));
                }
            }
        }
        if self.grid_zero_frequency.is_none() && !self.multi_source_loop {
            return Ok(false);
        }
        let reduction = system.voltage_modes.get(devices, size, sample);
        let single = self.grid_zero_frequency.filter(|_| reduction.is_some());
        // Endpoint signs alone cannot exclude an excursion of a driven loop.
        // Use ordinary interval rows first. The witnesses or exact pencil
        // below are needed only when that whole-interval proof is inconclusive.
        if single.is_none() && !self.multi_source_loop {
            return Ok(false);
        }
        if super::cutsets::bounds::strict_over_step(
            devices,
            size,
            sample,
            reduction.as_deref(),
            origin,
            None,
            &mut self.sweep_workspace,
        ) {
            *certified = true;
            return Ok(false);
        }
        if self.multi_source_loop {
            let clear = commutation::keeps_multitone_interval(
                devices,
                size,
                time,
                end,
                origin,
                &mut self.work.root_search,
            );
            if !clear {
                if self.isolate(devices, size, time, next, end, origin, plan) {
                    return Ok(true);
                }
                return Err(interval_error(devices, time, next));
            }
            *certified = true;
        }
        if let Some(f) = single {
            let key: Vec<_> = devices
                .iter()
                .filter_map(Device::mode_coefficient)
                .collect();
            if self.locked_phases.len() >= 32 && !self.locked_phases.contains_key(&key) {
                self.locked_phases.clear();
            }
            let phases = self.locked_phases.entry(key).or_insert_with(|| {
                commutation::locked_witnesses(devices, size, f, &mut self.work.root_search)
            });
            let Some(phases) = phases else {
                return Err(interval_error(devices, time, next));
            };
            let mut witnesses: Vec<_> = phases
                .iter()
                .map(|&phase| ((time * f - phase).floor() + 1. + phase) / f)
                .filter(|&t| t > time && t <= end)
                .collect();
            witnesses.sort_by(f64::total_cmp);
            for upper in witnesses {
                let trial = Sample::step(upper, time);
                let permitted = if let Some(root) = origin {
                    commutation::keeps_remainder(
                        devices,
                        size,
                        trial,
                        root,
                        &mut self.work.remainder,
                        (upper == next).then_some(&mut self.ahead.remainder_rows),
                    ) == Some(true)
                } else {
                    matches!(self.frozen(devices, trial, false, audit), Frozen::Strict)
                };
                if permitted {
                    continue;
                }
                if !self.isolate(devices, size, time, next, upper, origin, plan) {
                    return Err(interval_error(devices, time, next));
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn isolate(
        &mut self,
        devices: &[Device<'a>],
        size: usize,
        time: f64,
        next: f64,
        end: f64,
        origin: Option<&Root>,
        plan: &mut Plan,
    ) -> bool {
        // An earlier witness from chronological subdivision can precede
        // recovery at the original endpoint. Keep that exact path.
        if self.trapezoidal
            && self.reflected
            && origin.is_none()
            && end == next
            && self.isolate_reduced(devices, size, time, next, plan)
        {
            return true;
        }
        let Some(root) = commutation::trapezoidal_event(
            devices,
            size,
            time,
            end,
            origin,
            &mut self.instant_solver,
            &mut self.work,
            &mut self.pencil_cache,
            &mut self.root_models,
        ) else {
            return false;
        };
        self.arrive_at_root(devices, time, next, origin, root, plan)
    }

    fn isolate_reduced(
        &mut self,
        devices: &[Device<'a>],
        size: usize,
        time: f64,
        next: f64,
        plan: &mut Plan,
    ) -> bool {
        let Some(root) = commutation::reduced_transformer_event(
            devices,
            size,
            time,
            next,
            &mut self.instant_solver,
            &mut self.work,
            &mut self.ahead.storage_pencil,
        ) else {
            return false;
        };
        self.arrive_at_root(devices, time, next, None, root, plan)
    }

    fn arrive_at_root(
        &mut self,
        devices: &[Device<'a>],
        time: f64,
        next: f64,
        origin: Option<&Root>,
        root: Root,
        plan: &mut Plan,
    ) -> bool {
        let at = root.display(next);
        if at <= time {
            return false;
        }
        plan.time = at;
        self.use_event_rows_for_linear =
            origin.is_none() && devices.iter().all(|d| !matches!(d.kind, Kind::Sine(..)));
        self.events = vec![root];
        self.arrival = Arrival::Events;
        true
    }

    /// Bracket the first exit of a departure mode without a confirmed form
    /// by the signs of its frozen trials, down to `ROOT_TIME_TOLERANCE`.
    /// Its lower witness becomes the next boundary; the upper one waits in
    /// `pending`. `held` is the outcome already observed at `next`.
    fn bracket(
        &mut self,
        devices: &[Device<'a>],
        system: &System,
        time: f64,
        next: f64,
        held: Option<Frozen>,
        plan: &mut Plan,
        audit: &mut Option<audit::Collector>,
    ) {
        let size = system.rhs.len();
        let sample = Sample::step(next, time);
        let outcome = held.unwrap_or_else(|| self.frozen(devices, sample, true, audit));
        let side = match outcome {
            Frozen::Strict => {
                self.arrival = Arrival::Presolved;
                return;
            }
            Frozen::Recompute => return,
            Frozen::Undecided if self.touches(devices, &system.rhs, sample, audit.is_some()) => {
                self.confirmed = true;
                self.kept = true;
                return;
            }
            Frozen::Undecided => self.exact_side(devices, size, time, next),
            Frozen::Violated => Side::Violated,
        };
        match side {
            Side::Violated => {}
            // No exit by the endpoint signs. A margin that only reaches zero
            // at the end is a contact: the endpoint is still solved as a
            // complementarity problem.
            Side::Strict | Side::Admissible => {
                self.kept = true;
                return;
            }
            Side::Unknown => return,
        }
        let (mut lo, mut hi) = (time, next);
        let mut presolved = false;
        while hi - lo > ROOT_TIME_TOLERANCE {
            let t = lo + (hi - lo) / 2.0;
            if t <= lo || t >= hi {
                break;
            }
            match self.side(devices, size, time, t, audit) {
                Side::Strict => (lo, presolved) = (t, true),
                Side::Admissible => (lo, presolved) = (t, false),
                Side::Violated => hi = t,
                // Without a sign there is no bracket: the interval is one
                // complementarity solve, reported if its mode changes.
                Side::Unknown => return,
            }
        }
        // A boundary must be a distinct clock time.
        let hi = if same_clock_time(hi, next) { next } else { hi };
        if lo > time && !same_clock_time(lo, time) && !same_clock_time(lo, next) {
            plan.time = lo;
            self.pending = Some(hi);
            if self.driven_sweep.is_some() {
                self.driven_bracket = Some(commutation::WitnessBracket {
                    start: time,
                    lo,
                    hi,
                    departure: devices.to_vec(),
                });
            }
            self.split = Some(Split {
                upper: false,
                internal: true,
                changed: 0,
            });
            if let Some(a) = audit {
                a.retain_event_rows(true);
            }
            if presolved
                && matches!(
                    self.frozen(devices, Sample::step(lo, time), true, audit),
                    Frozen::Strict
                )
            {
                self.arrival = Arrival::Presolved;
            } else {
                self.kept = true;
            }
        } else if !same_clock_time(hi, time) {
            // Nothing separates the lower witness from the accepted state or
            // from the scheduled boundary. The step to the upper one closes
            // the exit.
            plan.time = hi;
            self.split = Some(Split {
                upper: true,
                internal: hi != next,
                changed: 0,
            });
        }
        // Otherwise the exit is closer than the clock resolves: the whole
        // interval is one complementarity solve, reported by `arrive`.
    }

    /// Sign of the departure mode kept from `time` to `t`. A binary64 margin
    /// outside the tie band is a sign; otherwise the exact rows decide.
    fn side(
        &mut self,
        devices: &[Device<'a>],
        size: usize,
        time: f64,
        t: f64,
        audit: &mut Option<audit::Collector>,
    ) -> Side {
        let outcome = self.frozen(devices, Sample::step(t, time), false, audit);
        self.work.root_search.f64_solves += 1;
        if self.ahead.exact {
            self.work.root_search.exact_solves += 1;
        }
        match outcome {
            Frozen::Strict => Side::Strict,
            Frozen::Recompute => Side::Admissible,
            Frozen::Violated => Side::Violated,
            Frozen::Undecided => self.exact_side(devices, size, time, t),
        }
    }

    fn exact_side(&mut self, devices: &[Device<'a>], size: usize, time: f64, t: f64) -> Side {
        let work = &mut self.work.root_search;
        match commutation::admissible_at(devices, size, time, t, None, work) {
            Some(true) => Side::Admissible,
            Some(false) => Side::Violated,
            None => Side::Unknown,
        }
    }

    /// The departure mode ends inside the tie band without leaving it: the
    /// exact rows admit every margin, and a margin that is exactly zero at
    /// the end had no strictly positive start. A contact or an identically
    /// zero margin is not an exit; the endpoint is still solved and
    /// confirmed as a complementarity problem. `observe` keeps the exact
    /// rows that the audit of the accepting solve reads.
    fn touches(
        &mut self,
        devices: &[Device<'a>],
        start: &[f64],
        sample: Sample,
        observe: bool,
    ) -> bool {
        if self.reflected
            && devices
                .iter()
                .any(|d| d.conducting && switch_sign(d).is_some())
        {
            // The ordinary tie cache certifies only an endpoint. The pencil
            // must also account for a conducting zero-current clamp.
            return false;
        }
        // The verdict is a function of these inputs alone. A circuit resting
        // at a tie repeats them at every step.
        self.key.clear();
        self.key.push(u64::from(self.trapezoidal));
        self.key.push(sample.h.to_bits());
        if self.forced {
            self.key.push(sample.time.to_bits());
        }
        for d in devices {
            match d.kind {
                Kind::Storage(s) => {
                    self.key.push(s.state.to_bits());
                    self.key.extend(s.slope.map(f64::to_bits));
                }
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
        if self.key == self.touched && devices.iter().all(|d| d.winding_history.is_none()) {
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
        let started = std::time::Instant::now();
        let cycles = self.work.tie_check.start_cycles();
        self.work.tie_check.calls += 1;
        let structural = if groups.is_empty()
            && !super::cutsets::requires_coordinates(mode, self.ahead.rhs.len())
            && self
                .ahead
                .voltage_modes
                .get(mode, self.ahead.rhs.len(), sample)
                .is_none()
        {
            self.ahead
                .tie_cuts
                .certify(mode, self.ahead.rhs.len(), sample)
                .and_then(|proof| {
                    proof
                        .cuts()
                        .iter()
                        .all(|&i| margin(&mode[i], start).is_some_and(|m| m <= SWITCH_EPSILON))
                        .then_some(())
                        .ok_or(audit::TieCut::Margin)
                })
        } else {
            Err(audit::TieCut::Unsupported)
        };
        if observe {
            let reason = structural
                .as_ref()
                .map_or_else(|&reason| reason, |()| audit::TieCut::Certified);
            *self.work.tie_cut.entry(reason).or_default() += 1;
        }
        if structural.is_ok() {
            self.work.tie_check.add_cycles(cycles, 0);
            self.work.tie_check.time_s += started.elapsed().as_secs_f64();
            self.ahead.rectifiers = Some(groups);
            return true;
        }
        self.work.tie_check.exact_solves += 1;
        let candidate = right_limit::step_candidate(
            mode,
            &mut self.ahead,
            sample,
            observe,
            &mut self.tie_series,
        );
        let touches = match &candidate {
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
        self.work.tie_check.add_cycles(cycles, 0);
        self.work.tie_check.time_s += started.elapsed().as_secs_f64();
        if touches {
            // The accepting solve certifies this same mode first.
            self.prepared = Some(right_limit::Prepared {
                sample: right_limit::Prepared::key(sample),
                labels: mode
                    .iter()
                    .filter(|d| switch_sign(d).is_some())
                    .map(|d| d.conducting)
                    .collect(),
                candidate,
            });
            std::mem::swap(&mut self.touched, &mut self.key);
        }
        self.ahead.rectifiers = Some(groups);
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
        self.frozen_with_storage(devices, sample, accept, true, audit)
    }

    fn frozen_with_storage(
        &mut self,
        devices: &[Device<'a>],
        sample: Sample,
        accept: bool,
        allow_storage: bool,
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
        system.winding_solution = None;
        system.exact_endpoints.clear();
        if groups.is_empty()
            && super::has_transformer(mode)
            && system.try_reflected_step(mode, sample, None, allow_storage, &mut search)
        {
            system.rectifiers = Some(groups);
            return Frozen::Strict;
        }
        let coupled = super::cutsets::requires_coordinates(devices, system.rhs.len());
        search.choices(mode);
        search.f64_iteration();
        let solve = system.solve_mode(
            mode,
            sample,
            coupled,
            !accept && groups.is_empty(),
            &mut search,
        );
        if !coupled
            && let Ok(Some(x)) = &solve
            && super::cutsets::bounds::violated(mode, x)
        {
            search.discard();
            system.rectifiers = Some(groups);
            return Frozen::Violated;
        }
        if coupled && let Ok(Some(x)) = &solve {
            system.winding_solution = system.recover_strict(mode, &groups, sample, x);
        }
        let voltage_certified = match &solve {
            Ok(Some(x)) if !coupled => super::cutsets::bounds::strict(
                mode,
                groups.iter().filter_map(|g| g.direction_branch(mode)),
                x,
                0.,
            ),
            Err(_) => system
                .voltage_modes
                .get(mode, system.rhs.len(), sample)
                .is_none(),
            _ => true,
        };
        let mut result = if solve.is_err() || system.rhs.iter().any(|v| !v.is_finite()) {
            Frozen::Undecided
        } else if let Some(least) = least_margin(mode, &system.rhs).filter(|m| *m <= SWITCH_EPSILON)
        {
            if least < -SWITCH_EPSILON {
                Frozen::Violated
            } else {
                Frozen::Undecided
            }
        } else if mode
            .iter()
            .any(|d| d.needs_exact_endpoint(sample, &system.rhs))
        {
            Frozen::Recompute
        } else {
            Frozen::Strict
        };
        system.exact = super::has_transformer(devices)
            || (coupled && system.winding_solution.is_none())
            || !voltage_certified
            || (accept
                && matches!(result, Frozen::Strict)
                && system.uncertified_row(&mut search).is_some());
        if system.exact {
            search.exact_start();
            search.exact_visit();
            let candidate = right_limit::candidate_at(
                mode,
                system,
                sample,
                accept && search.observes_rows(),
                None,
            );
            search.discard();
            let outcome = match &candidate {
                right_limit::Candidate::Valid {
                    derivatives,
                    values,
                    ..
                } if mode.iter().all(|d| {
                    switch_sign(d).is_none()
                        || right_limit::rectifier_margin(d, &derivatives[0]).is_positive()
                }) && groups
                    .iter()
                    .all(|g| g.keeps_paths(devices, mode, &derivatives[0])) =>
                {
                    if accept {
                        self.prepared = Some(right_limit::Prepared {
                            sample: right_limit::Prepared::key(sample),
                            labels: mode
                                .iter()
                                .filter(|d| switch_sign(d).is_some())
                                .map(|d| d.conducting)
                                .collect(),
                            candidate,
                        });
                        Frozen::Recompute
                    } else {
                        system.rhs.clone_from(values);
                        Frozen::Strict
                    }
                }
                right_limit::Candidate::Rejected => Frozen::Violated,
                _ => Frozen::Undecided,
            };
            system.rectifiers = Some(groups);
            return outcome;
        }
        if matches!(result, Frozen::Strict) {
            search.ties(0);
            search.outcome(SearchOutcome::StrictMargins);
            search.accept_f64(mode, sample, system, false);
        }
        if let (Frozen::Strict, Some(reduced)) = (&result, &reduced) {
            // The reduced short hides which parallel path carries the current.
            self.scratch.clone_from_slice(devices);
            rectifiers::restore(
                &mut self.scratch,
                reduced,
                &groups,
                &mut system.rhs,
                std::iter::empty(),
            );
            let kept = devices.iter().zip(&self.scratch).all(|(d, s)| {
                d.conducting == s.conducting
                    && switch_sign(s).is_none_or(|sign| {
                        !s.conducting || sign * system.rhs[s.branch()] > SWITCH_EPSILON
                    })
            });
            if !kept {
                // The exact representative current decides the paths.
                result = Frozen::Undecided;
            }
        }
        system.rectifiers = Some(groups);
        if !matches!(result, Frozen::Strict) {
            search.discard();
        }
        result
    }
}

/// The structure that decides whether a frozen mode has a confirmed form:
/// its switch states and which commanded resistances are open.
fn interval_error(devices: &[Device<'_>], start: f64, end: f64) -> Error {
    let ids = devices
        .iter()
        .filter(|d| switch_sign(d).is_some() || d.transformer().is_some())
        .map(|d| d.id)
        .collect::<Vec<_>>();
    Error::new(
        "insufficientPrecision",
        format!(
            "Unable to certify the rectifier mode over {start} to {end} s ({})",
            ids.join(", ")
        ),
    )
}

fn mode_key<'k>(devices: &[Device<'_>], key: &'k mut Vec<u64>) -> &'k Vec<u64> {
    key.clear();
    for d in devices {
        match d.kind {
            Kind::Resistance {
                ohms,
                input: Some(_),
            } => key.push(u64::from(ohms.is_finite())),
            Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => {
                key.push(u64::from(d.driven) * 2 + u64::from(d.conducting));
            }
            _ => {}
        }
    }
    key
}

/// The exact right limit of a boundary differs from its binary64 left values
/// beyond the tie band and the relative resolution of one solve.
fn differs(left: &[f64], right: &[f64]) -> bool {
    left.iter().zip(right).any(|(a, b)| {
        let difference = (a - b).abs();
        difference > SWITCH_EPSILON && !within_relative_tie(difference, a.abs().max(b.abs()))
    })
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
