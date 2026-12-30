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
    pub chatter: Chatter,
    pub limits: Limits<'a>,
}

pub(super) struct ControlRun<'a, 'run, 'trace> {
    pub state: ControlState<'a>,
    pub command: Option<&'run mut CommandTrace<'trace>>,
    changes: ControlChanges,
    step: f64,
    stop: f64,
    resistors: Vec<(usize, usize)>,
    sampled: Vec<(&'a str, usize, usize)>,
    pending: Vec<(&'a str, usize, usize)>,
    digital: Vec<usize>,
    pub physical: Vec<bool>,
    pub observing: bool,
    /// The control outputs before the last update.
    pub held: Vec<f64>,
    pub(super) original: Option<(Vec<bool>, Vec<f64>)>,
    commands: [Vec<f64>; 2],
    /// The command of each phase-shift PWM that starts a cycle at the boundary.
    cycles: Vec<Option<phase_shift_pwm::Command>>,
}

// Only resistance changes and stepped sources mark blocks here. Gate commands
// are checked against the actual drives after the load and natural events.
#[derive(Default)]
pub(super) struct ControlChanges {
    resistors: Vec<usize>,
    sources: Vec<usize>,
    latched: bool,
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
            resistors,
            sampled,
            pending: Vec::new(),
            digital,
            physical,
            observing,
            held: Vec::new(),
            original: None,
            commands: [Vec::new(), Vec::new()],
            cycles: Vec::new(),
        }
    }

    pub(super) fn replay(&self) -> ControlRun<'a, 'static, 'static> {
        ControlRun {
            state: self.state.clone(),
            command: None,
            changes: Default::default(),
            step: self.step,
            stop: self.stop,
            resistors: self.resistors.clone(),
            sampled: self.sampled.clone(),
            pending: self.pending.clone(),
            digital: self.digital.clone(),
            physical: self.physical.clone(),
            observing: self.observing,
            held: vec![],
            original: None,
            commands: Default::default(),
            cycles: vec![],
        }
    }

    pub(super) fn cycle_changes(&self, other: &ControlRun, storage: bool) -> Vec<String> {
        self.state
            .phase_shift
            .iter()
            .zip(self.cycles.iter().zip(&other.cycles))
            .filter(|(_, (a, b))| match (a, b) {
                (Some((f, x)), Some((g, y))) => {
                    std::iter::once((f, g))
                        .chain(x.iter().zip(y))
                        .any(|(a, b)| {
                            let scale = a.abs().max(b.abs());
                            (a - b).abs()
                                > if storage {
                                    64. * f64::EPSILON * scale.max(1.)
                                } else {
                                    1e-9_f64.max(scale * 1e-6)
                                }
                        })
                }
                _ => a != b,
            })
            .map(|((id, _, _), _)| id.to_string())
            .collect()
    }

    pub fn start_interval(&mut self, electrical: &Electrical, switched: bool) -> Result<(), Error> {
        if (switched || self.changes.latched)
            && let Some(c) = &mut self.state.graph
        {
            c.start_interval(
                self.state.control_time,
                &mut self.commands[0],
                read_for_devices(&electrical.devices, &electrical.x),
            )?;
        }
        Ok(())
    }

    // Use every duty determined by the initial states.
    // Keep the other drives open (including inverted gates) until capture.
    pub fn prepare_initial(&mut self, devices: &mut [Device]) -> Result<(), Error> {
        let clocks = &mut self.state.clocks.clone();
        if let Some(c) = &mut self.state.graph {
            for clock in clocks.iter().filter(|c| c.digital.is_none()) {
                c.set_pwm_output(clock.output, clock.is_high(0.));
            }
            c.prepare_initial(self.step.min(self.stop), clocks)?;
            update_comparator_gates(devices, c, 0.)?;
            for &(id, index, output) in &self.sampled {
                if c.initially_known(output) {
                    let duty = c.duty(output);
                    clocks[index].latch_initial(duty);
                    c.set_pwm_output(output, clocks[index].is_high(0.));
                } else {
                    self.pending.push((id, index, output));
                }
            }
            update_resistances(devices, &self.resistors, c, 0., true, |_| {})?;
            hold_unknown_inverted_gates(devices, c, &self.pending);
        }
        update_drives(devices, clocks, Sample::step(0., 0.), |_| {});

        // The first solve used temporary clocks. Latch every real clock
        // once, after the zero-time capture.
        self.pending.clone_from(&self.sampled);
        Ok(())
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
        self.held.clear();
        self.held.extend_from_slice(c.values());
        let original = &self.original;
        let read = |i: usize, q| {
            let solution = match original {
                Some((affected, first)) if !affected[i] => first.as_slice(),
                _ => left,
            };
            devices[i].signal(q, solution)
        };
        let mut probe = |c: &Control<'_>, output, start| {
            c.right_comparator_level(output, start, grid, clocks, |at| {
                probe_rows.solve(devices, Sample::step(at, start), Some(c))?;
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
        // At zero, latch the duties after capture.
        // Later boundaries advance the accepted graph exactly once.
        if time == 0. {
            for &(id, _, _) in &self.pending {
                c.preserve_pwm_inputs(id, 0., 0., &read)?;
            }
            c.capture(0., 0., &read)?;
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
            c.capture(time, elapsed, &read)?;
            c.run_step(
                clocks,
                time,
                elapsed,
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
            advance_digital(&mut clocks[index], c, time)?;
        }
        for ((id, output, timer), &command) in state.phase_shift.iter_mut().zip(&self.cycles) {
            let at = timer.next_edge();
            if at <= time || same_clock_time(at, time) {
                if let Some((frequency, _)) = command {
                    limits.latch(*output, frequency, time);
                }
                let gates = timer.advance(id, time, command, self.command.as_deref_mut())?;
                let gates = &gates[..timer.gate_count()];
                c.set_phase_shift_outputs(*output, gates);
            }
        }
        if latched {
            c.capture_after_latch(time, read_for_devices(devices, left))?;
        }
        c.settle_scheduled_logic();
        if let Some(trace) = &mut self.command {
            observe_command(trace, c, clocks, &self.digital, time);
        }
        let changes = &mut self.changes;
        changes.latched = latched;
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

// Keep command capture out of the timer loop. Digital PWM active duty
// changes only on load and is still valid after scheduled gates settle.
#[inline(never)]
fn observe_command(
    trace: &mut CommandTrace<'_>,
    control: &mut Control<'_>,
    clocks: &[Clock<'_>],
    digital: &[usize],
    time: f64,
) {
    // A bare block ID is the optional feedback sampler, after the
    // simultaneous capture. Equal values extend the current hold.
    if !trace.pin.contains('.') {
        let value = control.signal_value(control.output_index(trace.pin));
        if trace.samples.last().is_none_or(|x| x.1 != value) {
            trace.record(time, value)
        }
    } else if let Some(value) = control.take_command_read() {
        trace.record(time, value);
    } else if let Some(id) = trace.pin.strip_suffix(".duty")
        && let Some(&index) = digital.iter().find(|&&i| clocks[i].id == id)
    {
        let active = clocks[index].digital.as_ref().unwrap().outputs()[2];
        if trace.samples.last().is_none_or(|x| x.1 != active) {
            trace.record(time, active);
        }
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
