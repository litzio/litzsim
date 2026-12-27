//! The current boundary determines the right limit and local restarts.
//! All positive-width solves, including rejected roots, read that state.
//! Only acceptance publishes the endpoint after observation.
use super::*;
use events::Boundary;

pub(super) struct Integration<'a> {
    startup: Option<Box<Startup<'a>>>,
    blocks: Blocks,
    dirty: Vec<bool>,
    modes: Vec<bool>,
    switches: Vec<TimedSwitch>,
    method: IntegrationMethod,
    rows: Rows,
    probe_rows: Rows,
    probe_devices: Vec<Device<'a>>,
    junction_search: JunctionSearch,
    extrema: sine::Extrema,
    trial_control: Option<Control<'a>>,
    reuse_trial: bool,
    differences: Vec<f64>,
    candidates: Vec<ComparatorCandidate>,
    crossings: Vec<ComparatorEdge>,
    observe_rows: Option<Rows>,
}

// The matching solution, history and pending crossings stay in Integration
// through observation. Acceptance consumes this decision and swaps the buffers.
pub(super) struct Endpoint {
    at: f64,
    boundary: Boundary,
    reuse_trial: bool,
}

/// Test the successor at the proposed storage, never on the live devices.
/// Reversals alone can be a sustained commutation. Look for a competing
/// change of mode that would turn the motion of a stored state back on
/// itself. This only requests a tighter bracket, never a switch command.
fn turn_off_risk(
    devices: &[Device],
    advancing: &Rows,
    trial: &mut [Device],
    scratch: &mut Rows,
    sample: Sample,
    control: Option<&Control>,
) -> bool {
    for d in trial.iter_mut() {
        if d.conducting && invalid_margin(d, &advancing.x) {
            d.conducting = false;
        }
    }
    // resolve_modes first solves the trial interruption, then updates all
    // violating junctions together. A positive-width probe or an unsolved
    // combination cannot certify a reversal. Leave those to the ordinary
    // right-limit resolver and the existing bridge protection.
    if !matches!(
        resolve_modes(scratch, trial, sample, advancing.step, control),
        Ok(false)
    ) {
        return false;
    }
    let competing = devices.iter().zip(trial.iter()).any(|(old, next)| {
        let blocked = old.conducting && invalid_margin(old, &advancing.x);
        next.conducting != (old.conducting && !blocked)
    });
    competing
        && advancing.storage_devices.iter().any(|&j| {
            let d = &trial[j];
            let stored = d.storage().expect("storage device");
            let before = stored.slope.expect("advancing trial");
            let after = storage_slope(d, stored, &scratch.x);
            (before < 0. && after > 0.) || (before > 0. && after < 0.)
        })
}

impl<'a> Integration<'a> {
    pub(super) fn new(
        electrical: &mut Electrical<'a>,
        updates: &mut ControlRun<'a, '_, '_>,
        time: f64,
        step: f64,
        method: IntegrationMethod,
    ) -> Result<Self, Error> {
        let devices = &electrical.devices;
        let size = electrical.x.len();
        let switches = devices
            .iter()
            .filter_map(|d| match d.kind {
                Kind::TimedSwitch(switch) => Some(switch),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut rows = Rows::new(size, step, devices);
        rows.gauges.clone_from(&electrical.gauges);
        let mut probe_rows = Rows::new(size, step, devices);
        probe_rows.gauges.clone_from(&rows.gauges);
        let probe_devices = devices.clone();
        let blocks = Blocks::new(devices, size);
        // Each block integrates with backward Euler until its restart time.
        electrical.restart_until.resize(blocks.count, 0.);
        let dirty = vec![false; blocks.count];
        let mut startup = None;
        let mut start_probe = false;
        if time == 0. {
            updates.prepare_initial(&mut electrical.devices)?;
            start_probe = resolve_modes(
                &mut rows,
                &mut electrical.devices,
                Sample::step(0., 0.),
                step,
                updates.state.graph.as_ref(),
            )?;
            if let Some(c) = updates.state.graph.as_ref() {
                let ids = c.pending_drives();
                let mut conflict = None;
                if start_probe
                    && rows.has_conflict_sources()
                    && probe_rows
                        .solve_instant(
                            &electrical.devices,
                            Sample::step(0., 0.),
                            step * INSTANT_PROBE_FRACTION * STORAGE_PROBE_RATIO,
                            Some(c),
                        )
                        .is_ok()
                {
                    accept_source_conflicts(
                        &mut electrical.devices.clone(),
                        [&rows.x, &probe_rows.x],
                        0.,
                        step,
                        &mut conflict,
                    );
                }
                if !ids.is_empty() || conflict.is_some() {
                    startup = Some(Box::new(Startup {
                        run: updates.replay(),
                        devices: electrical.devices.clone(),
                        ids,
                        conflict: conflict.map(|w| (w, probe_rows.x.clone())),
                    }));
                }
            }
            std::mem::swap(&mut electrical.x, &mut rows.x);
        }
        // Only diodes and MOSFET body diodes can produce a passive margin.
        // Their order is fixed; margin_residual still checks the current drive.
        let junctions: Vec<_> = electrical
            .devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d.kind, Kind::Diode(_) | Kind::Nmos(_)).then_some(i))
            .collect();
        let junction_search = JunctionSearch {
            start_probe,
            bridge: bridge::Bridge::identify(&electrical.devices, &junctions),
            junctions,
            candidates: Vec::new(),
        };
        let trial = updates
            .state
            .graph
            .as_ref()
            .filter(|c| !c.comparator_outputs().is_empty())
            .cloned();
        let differences = vec![0.; trial.as_ref().map_or(0, |c| c.comparator_outputs().len())];

        Ok(Self {
            startup,
            blocks,
            dirty,
            modes: Vec::new(),
            switches,
            method,
            rows,
            probe_rows,
            probe_devices,
            extrema: sine::Extrema::new(
                &electrical.devices,
                step,
                !junction_search.junctions.is_empty(),
            ),
            junction_search,
            trial_control: trial,
            reuse_trial: false,
            differences,
            candidates: Vec::new(),
            crossings: Vec::new(),
            observe_rows: None,
        })
    }

    pub(super) fn update_control(
        &mut self,
        electrical: &mut Electrical<'a>,
        events: &Events,
        grid: f64,
        updates: &mut ControlRun<'a, '_, '_>,
    ) -> Result<(), Error> {
        self.dirty.fill(events.time == 0.);
        if events.boundary.closes()
            && let Some(output) = updates.update(
                events,
                grid,
                &mut electrical.devices,
                &electrical.x,
                &mut self.probe_rows,
                self.trial_control.as_ref().filter(|_| self.reuse_trial),
            )?
        {
            output.mark_dirty(&self.blocks, &mut self.dirty);
        }
        Ok(())
    }

    pub(super) fn right_limit(
        &mut self,
        electrical: &mut Electrical,
        events: &Events,
        grid: f64,
        stop: f64,
        updates: &ControlRun,
        changes: Option<&BTreeMap<String, f64>>,
    ) -> Result<(Interval, bool), Error> {
        let time = events.time;
        let boundary = events.boundary;
        let controls = &updates.state;
        let Electrical {
            devices,
            x: left,
            restart_until,
            source_warning,
            ..
        } = electrical;
        let Self {
            blocks,
            dirty,
            rows,
            probe_rows,
            modes,
            switches,
            ..
        } = self;
        let step = rows.step;
        if let Some(values) = changes {
            for (i, d) in devices.iter_mut().enumerate() {
                if let Kind::Resistance { ohms, input: None } = &mut d.kind
                    && let Some(&next) = values.get(d.id)
                    && *ohms != next
                {
                    *ohms = next;
                    dirty[blocks.of_device[i]] = true;
                }
            }
            // A right-comparator probe above may already have factored the
            // old load. Fixed resistances are absent from the cache key.
            *probe_rows = Rows::new(left.len(), step, devices);
            probe_rows.gauges.clone_from(&rows.gauges);
        }
        if let Some(i) = boundary.natural() {
            devices[i].conducting ^= true;
            dirty[blocks.of_device[i]] = true;
        }
        let interval = Interval::new(
            grid,
            stop,
            next_discontinuity(
                time,
                &controls.clocks,
                &updates.physical,
                switches,
                controls.graph.as_ref(),
            ),
            &controls.phase_shift,
        );
        if boundary.updates_drives() {
            let right = interval.right_sample(time);
            update_drives(
                devices,
                &controls.clocks,
                Sample {
                    interior: right,
                    ..Sample::step(time, time)
                },
                |i| dirty[blocks.of_device[i]] = true,
            );
            #[cfg(test)]
            boundary_trace::driven(devices);
        }
        let switching = dirty.contains(&true);
        if switching {
            // A control boundary has committed its right-side values. A
            // natural edge inside that interval still uses the endpoint
            // inputs from the advancing solve.
            let sample = Sample {
                interval_start: if boundary.closes() {
                    time
                } else {
                    controls.control_time
                },
                ..Sample::step(time, time)
            };
            // The instantaneous solve gives the right limit and the modes
            // of the blocks with a discontinuity. The others continue from
            // their left limits, so their states and slopes stay as they are.
            let fallback = loop {
                if time > 0. {
                    rows.pin(blocks, dirty, left);
                }
                modes.clear();
                modes.extend(devices.iter().map(|d| d.conducting));
                let fallback = resolve_modes(rows, devices, sample, step, controls.graph.as_ref())?;
                let mut grown = false;
                for (i, (d, &was)) in devices.iter().zip(modes.iter()).enumerate() {
                    let block = blocks.of_device[i];
                    if d.conducting != was && !dirty[block] {
                        dirty[block] = true;
                        grown = true;
                    }
                }
                if !grown {
                    break fallback;
                }
            };
            self.junction_search.start_probe = fallback;
            if fallback && rows.has_conflict_sources() {
                probe_rows.pinned.clone_from(&rows.pinned);
                probe_rows.pin_values.clone_from(&rows.pin_values);
                if probe_rows
                    .solve_instant(
                        devices,
                        sample,
                        step * INSTANT_PROBE_FRACTION * STORAGE_PROBE_RATIO,
                        controls.graph.as_ref(),
                    )
                    .is_ok()
                {
                    accept_source_conflicts(
                        devices,
                        [&rows.x, &probe_rows.x],
                        time,
                        step,
                        source_warning,
                    );
                }
                probe_rows.unpin();
            }
            rows.unpin();
            if let Some(startup) = self.startup.take() {
                startup.diagnose(
                    updates,
                    events,
                    grid,
                    devices,
                    left,
                    rows,
                    blocks,
                    source_warning,
                    &mut electrical.startup_warnings,
                );
            }
            std::mem::swap(left, &mut rows.x);
            for (until, _) in restart_until
                .iter_mut()
                .zip(dirty.iter())
                .filter(|(_, d)| **d)
            {
                *until = time + step;
            }
        }

        Ok((interval, switching))
    }

    pub(super) fn prepare_interval(
        &self,
        electrical: &mut Electrical,
        time: f64,
        interval: &Interval,
    ) -> Result<f64, Error> {
        let target = interval.target(time, self.method, &electrical.restart_until)?;
        // Grid or control boundaries may split a restart into smaller
        // intervals.
        for (d, &block) in electrical.devices.iter_mut().zip(&self.blocks.of_device) {
            if let Kind::Storage(storage) = &mut d.kind {
                let until = electrical.restart_until[block];
                storage.restart = time < until && !same_clock_time(time, until);
            }
        }
        Ok(target)
    }

    // Only scratch is writable here. A rejected trial cannot advance the
    // accepted controller, devices, solution or event queue.
    pub(super) fn trial(
        &mut self,
        electrical: &Electrical<'a>,
        updates: &ControlRun<'a, '_, '_>,
        time: f64,
        interval: &Interval,
        target: f64,
    ) -> Result<Endpoint, Error> {
        let Electrical {
            devices,
            x: left,
            restart_until,
            ..
        } = electrical;
        let controls = &updates.state;
        let Self {
            rows,
            probe_rows,
            probe_devices,
            junction_search,
            trial_control: trial,
            differences,
            candidates,
            crossings,
            ..
        } = self;
        let method = self.method;
        let step = rows.step;
        let mut right_margin = |rows: &Rows, at, i: usize, verify: bool| {
            let sample = normalized_sample(Sample::step(at, time), step);
            probe_devices.clone_from_slice(devices);
            rows.commit(probe_devices);
            let control = controls.graph.as_ref();
            // An unsolvable old mode cannot veto a transition. The
            // resolver still checks the proposed mode after the edge.
            let held = instant(probe_rows, probe_devices, sample, step, control);
            let margin = held.as_ref().map_or(f64::NEG_INFINITY, |_| {
                margin_residual(&probe_devices[i], &probe_rows.x).expect("passive junction")
            });
            let risk = verify
                && margin < 0.
                && matches!(held, Ok(false))
                && invalid_margin(&devices[i], &rows.x)
                && turn_off_risk(devices, rows, probe_devices, probe_rows, sample, control);
            Ok(RightCheck { margin, risk })
        };
        // Probe in time order from the same accepted history. A crest is
        // never itself a control, storage, restart or recording boundary.
        let mut cursor = time;
        let mut solved_at;
        let crossing = loop {
            let end = self.extrema.next(cursor, target);
            rows.solve(
                devices,
                Sample::step(end, time),
                method,
                controls.graph.as_ref(),
            )?;
            solved_at = Some(end.to_bits());
            let found = crossing(
                junction_search,
                rows,
                devices,
                left,
                time,
                end,
                method,
                controls.graph.as_ref(),
                &mut solved_at,
                &mut right_margin,
            )?;
            if found.is_some() || end == target {
                break found;
            }
            cursor = end;
        };
        let mut at = crossing.map_or(target, |(at, _)| at);
        if crossing.is_some() {
            rows.solve_trial(
                devices,
                Sample::step(at, time),
                method,
                controls.graph.as_ref(),
                &mut solved_at,
            )?;
        }
        let prior_endpoint = at;
        crossings.clear();
        if let (Some(c), Some(trial)) = (&controls.graph, trial.as_mut()) {
            at = comparator_edges(
                c,
                trial,
                controls.control_time,
                devices,
                rows,
                left,
                time,
                time,
                at,
                method,
                true,
                crossings,
                differences,
                candidates,
                &mut solved_at,
            )?;
        }
        if at != prior_endpoint
            || !crossings.is_empty()
                && controls
                    .graph
                    .as_ref()
                    .is_some_and(Control::has_electrical_sensors)
        {
            rows.solve_trial(
                devices,
                Sample::step(at, time),
                method,
                controls.graph.as_ref(),
                &mut solved_at,
            )?;
        }
        let next = interval.boundary(at, crossing, crossings);
        // Only an untouched endpoint trial can serve the next acceptance.
        // Exclude discontinuous time sources, samplers, local clocks, PWM
        // and switch events, and intervals with any active local restart.
        let reuse_trial = trial.is_some()
            && next.closes()
            && !updates.observing
            && at == prior_endpoint
            && crossing.is_none()
            && crossings.is_empty()
            // A candidate overwrites the endpoint trial even if its extremum never crosses.
            && candidates.is_empty()
            && interval.before_reservation(at)
            && !restart_until
                .iter()
                .any(|&until| time < until && !same_clock_time(time, until))
            && controls
                .graph
                .as_ref()
                .is_some_and(|c| !c.has_trial_boundary(at));

        Ok(Endpoint {
            at,
            boundary: next,
            reuse_trial,
        })
    }

    /// Evaluate observation events in `(time, end]` from the accepted storage at
    /// `time`. Each event solves the electrical trial and the cloned controller at
    /// its own instant, then keeps only what that event changed. Observer
    /// comparator crossings are found the same way. Events at a closing control
    /// boundary are left to that boundary, with their comparator edges.
    pub(super) fn observe_interval(
        &mut self,
        electrical: &Electrical<'a>,
        updates: &mut ControlRun<'a, '_, '_>,
        time: f64,
        endpoint: &Endpoint,
        recorder: &mut Recorder<'a>,
    ) -> Result<(), Error> {
        let controls = &mut updates.state;
        let Some(control) = &mut controls.graph else {
            return Ok(());
        };
        let devices = &electrical.devices;
        let clocks = &mut controls.clocks;
        let limits_reached = &mut controls.limits;
        let control_time = controls.control_time;
        let physical = &updates.physical;
        let mut command = updates.command.as_deref_mut();
        let end = endpoint.at;
        let closes = endpoint.boundary.closes();
        let method = self.method;
        let left = &electrical.x;
        let endpoint_x = &self.rows.x;
        let mut search = self.trial_control.as_mut();
        let differences = &mut self.differences;
        let candidates = &mut self.candidates;
        let endpoint_edges = &mut self.crossings;
        let probe_rows = &mut self.probe_rows;
        let rows = self.observe_rows.get_or_insert_with(|| {
            let mut scratch = Rows::new(left.len(), self.rows.step, devices);
            scratch.gauges.clone_from(&electrical.gauges);
            scratch
        });
        let monitor = control.has_monitor();
        let mut cursor = time;
        let mut cursor_x = left.to_vec();
        let mut edges = Vec::new();
        loop {
            let event = clocks
                .iter()
                .zip(physical)
                .filter(|(_, physical)| !**physical)
                .map(|(clock, _)| clock.next_edge(cursor))
                .fold(control.next_event(cursor, false), f64::min);
            let due = event < end || same_clock_time(event, end);
            if !due && !monitor {
                return Ok(());
            }
            let mut next = if due && !same_clock_time(event, end) {
                event
            } else {
                end
            };
            if next <= cursor {
                return Err(
                    Error::new("simulationFailed", "Observation below clock resolution").with_hint(
                        "Check the sample frequencies and offsets on recorded control paths.",
                    ),
                );
            }
            // Copying the trial endpoint does not install its stage history.
            // Observer updates can also change the input between iterations.
            let mut solved_at = None;
            if next == end {
                rows.x.copy_from_slice(endpoint_x);
            } else {
                rows.solve_trial(
                    devices,
                    Sample::step(next, time),
                    method,
                    Some(control),
                    &mut solved_at,
                )?;
            }
            edges.clear();
            if monitor {
                let search = search.as_deref_mut().expect("observer comparator search");
                let found = comparator_edges(
                    control,
                    search,
                    control_time,
                    devices,
                    rows,
                    &cursor_x,
                    time,
                    cursor,
                    next,
                    method,
                    false,
                    &mut edges,
                    differences,
                    candidates,
                    &mut solved_at,
                )?;
                if edges.is_empty() && !due {
                    return Ok(());
                }
                if found != next || !edges.is_empty() && control.has_electrical_sensors() {
                    next = found;
                    rows.solve_trial(
                        devices,
                        Sample::step(next, time),
                        method,
                        Some(control),
                        &mut solved_at,
                    )?;
                }
            }
            let last = same_clock_time(next, end);
            if last && closes {
                endpoint_edges.append(&mut edges);
                return Ok(());
            }
            let stored = recorder.stores_between(next);
            let read = read_for_devices(devices, &rows.x);
            let at = Reading {
                devices,
                x: &rows.x,
                control: Some(&*control),
                time: next,
            };
            recorder.before(at, control_time, false, stored);
            let mut trial = control.clone();
            trial.take_scratch(control);
            for (clock, &physical) in clocks.iter().zip(physical) {
                if !physical && clock.sampled.is_some() && clock.cycle_starts_at(next) {
                    trial.preserve_pwm_inputs(clock.id, next, next - control_time, &read)?;
                }
            }
            trial.capture(next, next - control_time, &read)?;
            let mut probe = |c: &Control<'_>, output, at| {
                c.right_comparator_level(output, at, end, clocks, |t| {
                    probe_rows.solve(devices, Sample::step(t, time), method, Some(c))?;
                    c.probe_comparator(
                        output,
                        at,
                        t,
                        false,
                        &mut read_for_devices(devices, &probe_rows.x),
                    )
                })
            };
            trial.observe(next, next - control_time, &edges, clocks, &mut probe, &read)?;
            let mut latched = false;
            for (clock, &physical) in clocks.iter_mut().zip(physical) {
                if physical || clock.sampled.is_none() {
                    continue;
                }
                let duty = trial.duty(clock.output);
                let (_, cycle) = clock.advance(next, duty);
                if let Some(cycle) = cycle {
                    limits_reached.latch(clock.output, trial.duty_command(clock.output), next);
                    trial.latch_pwm(clock.id, cycle, clock.pulse.frequency, duty);
                    observe_duty(command.as_deref_mut(), clock.id, next, duty);
                    latched = true;
                }
            }
            if latched {
                trial.capture_after_latch(next, &read)?;
            }
            trial.settle_scheduled_logic();
            // Only the event's own observer outputs carry forward, and the row
            // shows those. Other controls stay at their accepted values, so a
            // continuous signal does not step back at the next boundary.
            control.take_scratch(&mut trial);
            control.retain_observation_event(&trial, cursor, next);
            controls
                .chatter
                .update(control, next, rows.step, &recorder.wave);
            limits_reached.commit(control, next);
            let at = Reading {
                devices,
                x: &rows.x,
                control: Some(&*control),
                time: next,
            };
            recorder.after(at, Changes::default(), stored)?;
            if last {
                return Ok(());
            }
            cursor = next;
            cursor_x.copy_from_slice(&rows.x);
        }
    }

    pub(super) fn accept(
        &mut self,
        electrical: &mut Electrical,
        events: &mut Events,
        grid: f64,
        endpoint: Endpoint,
    ) {
        self.junction_search.start_probe = false;
        self.rows.commit(&mut electrical.devices);
        std::mem::swap(&mut electrical.x, &mut self.rows.x);
        std::mem::swap(&mut events.crossings, &mut self.crossings);
        events.accept(endpoint.at, grid, endpoint.boundary);
        self.reuse_trial = endpoint.reuse_trial;
    }
}

// Replay capture once with the right-side sensor readings of affected
// electrical blocks. Neither the replay nor the shorter storage probe
// advances the accepted clocks or replaces the stored electrical state.
struct Startup<'a> {
    run: ControlRun<'a, 'static, 'static>,
    devices: Vec<Device<'a>>,
    ids: Vec<String>,
    conflict: Option<(Warning, Vec<f64>)>,
}
impl Startup<'_> {
    fn diagnose(
        mut self,
        actual: &ControlRun,
        events: &Events,
        grid: f64,
        devices: &[Device],
        left: &[f64],
        rows: &Rows,
        blocks: &Blocks,
        source: &mut Option<Warning>,
        warnings: &mut Vec<Warning>,
    ) {
        let compare = |x: &[f64], mask: Option<Vec<bool>>| {
            let mut trial = self.run.replay();
            let storage = mask.is_none();
            trial.original = mask.map(|m| (m, left.to_vec()));
            let mut copy = self.devices.clone();
            let mut probe = Rows::new(left.len(), rows.step, &copy);
            probe.gauges.clone_from(&rows.gauges);
            if trial
                .update(events, grid, &mut copy, x, &mut probe, None)
                .is_err()
            {
                return None;
            }
            let mut changed = actual
                .state
                .graph
                .as_ref()
                .unwrap()
                .capture_changes(trial.state.graph.as_ref().unwrap(), storage);
            changed.extend(actual.cycle_changes(&trial, storage));
            Some(changed)
        };
        if let Some((mut w, x)) = self.conflict.take()
            && compare(&x, None).is_none_or(|v| !v.is_empty())
        {
            let message = "At 0 s the first sample depends on the probe width. Match the initial storage state to the source.";
            if let Some(jump) = source
                && jump.part_ids == w.part_ids
            {
                jump.message.push(' ');
                jump.message.push_str(message);
            } else {
                w.code = "firstSampleConflict".into();
                w.message = message.into();
                warnings.push(w);
            }
        }
        let mut affected = vec![false; blocks.count];
        // An ideal voltage source fixes its terminals, so the partition
        // assigns a meter across those nodes a separate block.
        let mut driven_nodes = BTreeSet::new();
        let mut ids = Vec::new();
        for (i, d) in devices.iter().enumerate() {
            if self.ids.iter().any(|id| id == d.id)
                && (!matches!(d.kind, Kind::Nmos(_)) || d.driven != self.devices[i].driven)
            {
                affected[blocks.of_device[i]] = true;
                if matches!(d.kind, Kind::SignalSource { voltage: true, .. }) {
                    driven_nodes.extend([d.p, d.n].into_iter().flatten());
                    for &b in &blocks.of_command[i] {
                        affected[b] = true;
                    }
                }
                ids.push(d.id.to_owned());
            }
        }
        if ids.is_empty() {
            return;
        }
        let mask = devices
            .iter()
            .zip(&blocks.of_device)
            .map(|(d, &b)| {
                affected[b]
                    || [d.p, d.n]
                        .into_iter()
                        .flatten()
                        .any(|n| driven_nodes.contains(&n))
            })
            .collect();
        let detail = match compare(&rows.x, Some(mask)) {
            Some(changed) if changed.is_empty() => return,
            Some(changed) => {
                ids.extend(changed);
                "The first capture or control decision changes with the right-side sensor values."
            }
            None => "The first capture could not be verified with the right-side sensor values.",
        };
        ids.sort();
        ids.dedup();
        warnings.push(Warning {
            code: "temporaryDrive".into(),
            basis: None,
            message: format!(
                "Temporary zero or open drive at 0 s. {detail} Check {}. Set an initial command or delay sampling.",
                ids.join(", ")
            ),
            part_ids: ids,
            time_constant_s: None,
            frequency_hz: None,
            recommended_step_s: None,
            time_step_s: rows.step,
        });
    }
}
