//! Accepted control state travels with a branch. Clock indices, pending
//! startup latches and buffers for comparing commands are local to a run.
use super::*;

#[derive(Clone)]
pub(super) struct ControlState<'a> {
    pub graph: Option<Control<'a>>,
    pub clocks: Vec<Clock<'a>>,
    pub phase_shift: Vec<(&'a str, usize, phase_shift_pwm::PhaseShiftPwm)>,
    pub control_time: f64,
    pub unchecked_divisions: Vec<usize>,
    pub division_warnings: Vec<Warning>,
    pub limits: Limits<'a>,
}

pub(super) struct ControlRun<'a, 'run, 'trace> {
    pub state: ControlState<'a>,
    pub command: Option<&'run mut CommandTrace<'trace>>,
    changes: ControlChanges,
    step: f64,
    stop: f64,
    method: IntegrationMethod,
    resistors: Vec<(usize, usize)>,
    sampled: Vec<(&'a str, usize, usize)>,
    pending: Vec<(&'a str, usize, usize)>,
    digital: Vec<usize>,
    pub physical: Vec<bool>,
    pub observing: bool,
    held: Vec<f64>,
    commands: [Vec<f64>; 2],
    /// The command of each phase-shift PWM that starts a cycle at the boundary.
    cycles: Vec<Option<phase_shift_pwm::Command>>,
}

// A new output can require a right-hand row without a restart. Only
// resistance changes and stepped sources mark blocks here. Gate commands
// are checked against the actual drives after the load and natural events.
#[derive(Default)]
pub(super) struct ControlChanges {
    pub control_changed: bool,
    resistors: Vec<usize>,
    sources: Vec<usize>,
}

impl<'a> ControlState<'a> {
    // Before the first electrical solution only independent duties are known.
    // Return the others. Their drives stay open (including inverted gates)
    // until capture.
    fn prepare(
        &mut self,
        sampled: &[(&'a str, usize, usize)],
        end: f64,
        mut latched: impl FnMut(&str, f64),
    ) -> Result<Vec<(&'a str, usize, usize)>, Error> {
        let mut pending = Vec::new();
        let clocks = &mut self.clocks;
        if let Some(c) = &mut self.graph {
            for clock in clocks.iter().filter(|c| c.digital.is_none()) {
                c.set_pwm_output(clock.output, clock.is_high(0.));
            }
            c.prepare_initial(end, clocks)?;
            for &(id, index, output) in sampled {
                if c.initially_known(output) {
                    let duty = c.duty(output);
                    clocks[index].latch_initial(duty);
                    latched(id, duty);
                    c.latch_pwm(id, 0, clocks[index].pulse.frequency, duty);
                    c.set_pwm_output(output, clocks[index].is_high(0.));
                } else {
                    pending.push((id, index, output));
                }
            }
        }
        Ok(pending)
    }
}

impl<'a, 'run, 'trace> ControlRun<'a, 'run, 'trace> {
    pub fn new(
        state: ControlState<'a>,
        command: Option<&'run mut CommandTrace<'trace>>,
        devices: &[Device],
        document: &Document,
        step: f64,
    ) -> Self {
        let clocks = &state.clocks;
        let control = &state.graph;
        let settings = &document.circuit().simulation;
        let resistors = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| match d.kind {
                Kind::Resistance {
                    input: Some(input), ..
                } => Some((i, input)),
                _ => None,
            })
            .collect::<Vec<_>>();
        let sampled = clocks
            .iter()
            .enumerate()
            .filter(|(_, c)| c.sampled.is_some())
            .map(|(i, c)| (c.id, i, c.output))
            .collect::<Vec<_>>();
        let digital = clocks
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.digital.is_some().then_some(i))
            .collect::<Vec<_>>();
        // Clocks that only reach observers are observation events, evaluated
        // from the accepted state without splitting the step.
        let physical = clocks
            .iter()
            .map(|c| {
                control
                    .as_ref()
                    .is_none_or(|control| control.drives_power(c.output))
            })
            .collect::<Vec<_>>();
        let observing = control
            .as_ref()
            .is_some_and(Control::has_observation_events);

        Self {
            state,
            command,
            changes: ControlChanges::default(),
            step,
            stop: settings.stop_time_s,
            method: settings.integration_method,
            resistors,
            sampled,
            pending: Vec::new(),
            digital,
            physical,
            observing,
            held: Vec::new(),
            commands: [Vec::new(), Vec::new()],
            cycles: Vec::new(),
        }
    }

    /// Prepare the first electrical solution and return the controls that it
    /// reads. In them a PI or an integrator on a clock has no output before
    /// its first tick, so its gates, resistances and sources are at zero.
    /// Every later reader finds its initial state in `self.state`.
    pub fn prepare_initial(
        &mut self,
        devices: &mut [Device],
    ) -> Result<Option<Control<'a>>, Error> {
        let end = self.step.min(self.stop);
        let mut first = self.state.clone();
        let pending = first.prepare(&self.sampled, end, |_, _| {})?;
        let mut read = Vec::new();
        if let (Some(c), Some(state)) = (&first.graph, &mut self.state.graph) {
            read = state.read_at_zero(devices.iter().filter_map(|d| match d.kind {
                Kind::SignalSource { input, .. } => Some(input),
                Kind::Resistance { input, .. } => {
                    input.filter(|&input| c.resistance(d.id, input, 0.).is_ok())
                }
                Kind::Nmos(Drive { gate, .. }) => match gate {
                    Gate::Clock(clock) => Some(first.clocks[clock].output),
                    Gate::Comparator { output, .. } => Some(output),
                    Gate::Digital { .. } => None,
                },
                _ => None,
            }));
            state.apply_initial_states();
        }
        let command = &mut self.command;
        self.pending = self.state.prepare(&self.sampled, end, |id, duty| {
            observe_duty(command.as_deref_mut(), id, 0., duty);
        })?;
        if let (Some(c), Some(state)) = (&first.graph, &self.state.graph) {
            update_comparator_gates(devices, c, 0.)?;
            for &(index, input) in &self.resistors {
                if state.initially_known(input) {
                    state.resistance(devices[index].id, input, 0.)?;
                }
            }
            update_resistances(devices, &self.resistors, c, 0., true, |_| {})?;
            hold_unknown_inverted_gates(devices, c, &pending);
            // The update at zero reports the divisions in `state`. Report here
            // what only the first solution read, once for each block.
            let warnings = &mut self.state.division_warnings;
            self.state.unchecked_divisions.retain(|&index| {
                let warning = c
                    .division_warning(index, 0., self.step)
                    .filter(|_| read[index])
                    .filter(|_| state.division_warning(index, 0., self.step).is_none());
                let checked = warning.is_some();
                warnings.extend(warning);
                !checked
            });
        }
        update_drives(devices, &first.clocks, Sample::step(0., 0.), |_| {});
        Ok(first.graph)
    }

    // Read only the accepted left solution. Comparator probes use separate
    // rows. Device writes are limited to gate, resistance and source commands.
    // #902: removing this raised median digital PWM buck CLI cycles by 4.42% with fat LTO.
    #[inline(always)]
    pub fn update(
        &mut self,
        events: &Events,
        grid: f64,
        devices: &mut [Device],
        left: &[f64],
        probe_rows: &mut Rows,
        trial: Option<&Control<'a>>,
    ) -> Result<Option<&ControlChanges>, Error> {
        let state = &mut self.state;
        let Some(c) = &mut state.graph else {
            return Ok(None);
        };
        let limits = &mut state.limits;
        let time = events.time;
        let elapsed = time - state.control_time;
        let clocks = &mut state.clocks;
        let mut control_changed = false;
        self.held.clear();
        self.held.extend_from_slice(c.values());
        let read = read_for_devices(devices, left);
        let mut probe = |c: &Control<'_>, output, start| {
            c.right_comparator_level(output, start, grid, clocks, |at| {
                probe_rows.solve(devices, Sample::step(at, start), self.method, Some(c))?;
                c.probe_comparator(
                    output,
                    start,
                    at,
                    time == 0.,
                    &mut read_for_devices(devices, &probe_rows.x),
                )
            })
        };
        // Every cycle that starts here reads its command before any sample or
        // output of this boundary is published, as the samplers do.
        self.cycles.clear();
        for (_, output, timer) in &state.phase_shift {
            self.cycles.push(if timer.cycle_due(time) {
                Some(c.phase_shift_inputs(*output, time, elapsed, &read)?)
            } else {
                None
            });
        }
        // At zero, finish only the duties waiting on the initial solution.
        // Later boundaries advance the accepted graph exactly once.
        if time == 0. {
            for &(id, _, _) in &self.pending {
                c.preserve_pwm_inputs(id, 0., 0., &read)?;
            }
            c.capture(0., 0., false, &read)?;
            c.finish_initial(clocks, &mut probe, read)?;
            for &(id, index, output) in &self.pending {
                let duty = c.duty(output);
                clocks[index].latch_initial(duty);
                observe_duty(self.command.as_deref_mut(), id, 0., duty);
                c.latch_pwm(id, 0, clocks[index].pulse.frequency, duty);
                c.set_pwm_output(output, clocks[index].is_high(0.));
            }
            release_held_gates(devices);
        } else {
            for &(id, index, _) in &self.sampled {
                if clocks[index].cycle_starts_at(time) {
                    c.preserve_pwm_inputs(id, time, elapsed, &read)?;
                }
            }
            control_changed |= c.capture(time, elapsed, time == self.stop, &read)?;
            control_changed |= c.run_step(
                clocks,
                time,
                elapsed,
                time == self.stop,
                &events.crossings,
                Some(&mut probe),
                trial,
                read,
            )?;
        }
        let mut latched = time == 0.;
        if time == 0. {
            for &(_, _, output) in &self.sampled {
                limits.latch(output, c.duty_command(output), time);
            }
        }
        if time > 0. {
            for &(id, index, output) in &self.sampled {
                let clock = &mut clocks[index];
                let duty = c.duty(output);
                if let Some(cycle) = clock.advance(time, duty).1 {
                    limits.latch(output, c.duty_command(output), time);
                    c.latch_pwm(id, cycle, clock.pulse.frequency, duty);
                    observe_duty(self.command.as_deref_mut(), id, time, duty);
                    latched = true;
                }
            }
        }
        for &index in &self.digital {
            control_changed |= advance_digital(&mut clocks[index], c, time, time == self.stop)?.1;
        }
        for ((id, output, timer), &command) in state.phase_shift.iter_mut().zip(&self.cycles) {
            let at = timer.next_edge();
            if at <= time || same_clock_time(at, time) {
                if let Some((frequency, _)) = command {
                    limits.latch(*output, frequency, time);
                }
                let gates = timer.advance(id, time, command, self.command.as_deref_mut())?;
                let gates = &gates[..timer.gate_count()];
                control_changed |= c.set_phase_shift_outputs(*output, gates, time == self.stop);
            }
        }
        if latched {
            control_changed |=
                c.capture_after_latch(time, time == self.stop, read_for_devices(devices, left))?;
        }
        control_changed |= c.settle_scheduled_logic(time == self.stop);
        if let Some(trace) = &mut self.command
            && let Some(value) = c.take_command_read()
        {
            trace.record(time, value);
        }
        let changes = &mut self.changes;
        changes.control_changed = control_changed;
        changes.resistors.clear();
        changes.sources.clear();
        update_comparator_gates(devices, c, time)?;
        update_resistances(devices, &self.resistors, c, time, false, |i| {
            changes.resistors.push(i)
        })?;
        if time > 0. {
            // All row sets index the same signal sources in device order.
            changes.update_commands(
                devices,
                &probe_rows.sources,
                c,
                &self.held,
                (time, grid),
                &mut self.commands,
            )?;
        }
        if !state.unchecked_divisions.is_empty() {
            state.unchecked_divisions.retain(|&index| {
                if let Some(warning) = c.division_warning(index, time, self.step) {
                    state.division_warnings.push(warning);
                    return false;
                }
                true
            });
        }

        limits.commit(c, time);
        state.control_time = time;
        Ok(Some(changes))
    }
}

impl ControlChanges {
    pub fn mark_dirty(&self, blocks: &Blocks, dirty: &mut [bool]) {
        for &i in &self.resistors {
            dirty[blocks.of_device[i]] = true;
        }
        for &i in &self.sources {
            for &block in &blocks.of_command[i] {
                dirty[block] = true;
            }
        }
    }

    /// Apply the commands that a control boundary at `time` computed to the
    /// signal sources. A change made by time functions and by outputs that
    /// change at their own instants (PWM, comparator, sampler, clocked blocks,
    /// and the direct feedthrough of what they drive) steps the source and
    /// restarts the blocks it drives. A change made by sensors and continuous
    /// controller states reaches the source linearly at the next grid time
    /// `end`, whatever happens electrically in between.
    fn update_commands(
        &mut self,
        devices: &mut [Device],
        sources: &[usize],
        control: &Control,
        held: &[f64],
        (time, end): (f64, f64),
        commands: &mut [Vec<f64>; 2],
    ) -> Result<(), Error> {
        if sources.is_empty() {
            return Ok(());
        }
        control.stepped_values(time, held, commands)?;
        let [left, stepped] = commands;
        for &i in sources {
            let Kind::SignalSource {
                input,
                gain,
                ref mut ramp,
                ..
            } = devices[i].kind
            else {
                unreachable!("signal source")
            };
            if stepped[input] != left[input] {
                self.sources.push(i);
            }
            *ramp = CommandRamp {
                remaining: ramp.at(time) + gain * (control.signal_value(input) - stepped[input]),
                start: time,
                end,
            };
        }
        Ok(())
    }
}
