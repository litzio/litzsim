//! Transient modified nodal analysis for the LitzSim circuit document.

mod audit;
mod thread_cpu;
pub use thread_cpu::thread_cycles;
mod commutation;
mod constitutive;
mod control;
mod cutsets;
mod dependent;
mod digital_pwm;
mod factor;
mod mode_search;
mod natural;
mod potential;
mod preview;
mod rectifiers;
mod reduced;
mod reflected_coordinates;
mod right_limit;
mod storage_pencil;
mod tie_cut;
mod transformer;

pub use audit::{
    Audit, Commutation, Energy, LinearResidual, LinearStatus, Maximum, MinimumMargin, ModeSearch,
    Quantity, RectifierSharing, ResidualMaximum, ResidualUnit, RootDelegation, SearchOutcome,
    SearchTotals, SharedBranch, TieCut, UnresolvedInterval, WorkCounters,
};
pub(crate) use control::{InheritedClock, inherited_clocks};
pub use preview::{SourcePreview, source_preview};

use crate::circuit::{
    Connections, Document, Error, Part, PinKind, Record, RecordQuantity, part_definition,
};
use crate::circuit::{DIGITAL_PWM_KIND, TRANSFORMER_KIND, TRANSFORMER_PINS, TURNS_RATIO};
use crate::waves::{Channel, Waveform};
use constitutive::{Impedance, Storage, Variable};
use control::{Control, GateSource};
use serde::{Deserialize, Serialize};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

type Node = Option<usize>; // Ground has no row or column.
const CLOCK_EPSILON: f64 = 8.0 * f64::EPSILON;
/// Width used to localize comparison and general commutation roots, in seconds.
/// A quarter of the 1 ps event-time budget leaves room for rounding.
pub const ROOT_TIME_TOLERANCE: f64 = 0.25e-12;
const SWITCH_EPSILON: f64 = 1e-12;
/// Fraction of the next interval used only to seed the edge topology.
const EDGE_SETTLE: f64 = 1e-6;

// Keep origin probes well below independently scheduled sub-picosecond
// transitions, but away from the vanishing steps of a relative-only search.
const MIN_ROOT_INTERVAL: f64 = 1.0 / (1_u64 << 60) as f64;

fn right_probe_time(start: f64, scale: f64) -> f64 {
    start + MIN_ROOT_INTERVAL.max(2.0 * CLOCK_EPSILON * scale)
}

// #152 R1': inclusive relative comparison, with no absolute floor at zero.
fn within_relative_tie(difference: f64, scale: f64) -> bool {
    difference.abs() <= 1e-12 * scale
}

/// Treat roundoff-separated clock boundaries as one event.
fn same_clock_time(a: f64, b: f64) -> bool {
    let difference = (a - b).abs();
    difference.is_finite() && difference <= CLOCK_EPSILON * a.max(b)
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub code: String,
    pub message: String,
    pub part_ids: Vec<String>,
    #[serde(rename = "timeConstant_s")]
    pub time_constant_s: f64,
    #[serde(rename = "timeStep_s")]
    pub time_step_s: f64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationStep {
    #[serde(rename = "requested_s")]
    pub requested_s: f64,
    #[serde(rename = "applied_s")]
    pub applied_s: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limiting_part_id: Option<String>,
    #[serde(
        rename = "limitingFrequency_Hz",
        skip_serializing_if = "Option::is_none"
    )]
    pub limiting_frequency_hz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl IntegrationStep {
    fn from_control(requested_s: f64, control: Option<&Control<'_>>) -> (Self, u64) {
        let limit = control
            .and_then(Control::step_limit)
            .filter(|&(_, upper, _)| requested_s > upper && !same_clock_time(requested_s, upper));
        let divisions = limit.map_or(1, |(_, upper, _)| (requested_s / upper).ceil() as u64);
        (
            Self {
                requested_s,
                applied_s: requested_s / divisions as f64,
                limiting_part_id: limit.map(|(id, _, _)| id.to_owned()),
                limiting_frequency_hz: limit.map(|(_, _, frequency)| frequency),
                reason: limit.map(|_| {
                    "NMOS comparator carrier requires at least 10 steps per period".into()
                }),
            },
            divisions,
        )
    }
}

pub fn integration_step(document: &Document) -> Result<IntegrationStep, Error> {
    let document = document.numeric();
    let connections = document.circuit().connections();
    let probes = signal_probes(document, &connections);
    let control = Control::compile(document, &connections, &probes)?;
    Ok(
        IntegrationStep::from_control(document.circuit().simulation.time_step_s, control.as_ref())
            .0,
    )
}

/// Inspect simple voltage-source charging paths before a background run.
pub fn warnings(document: &Document) -> Vec<Warning> {
    let document = document.numeric();
    let connections = document.circuit().connections();
    let probes = signal_probes(document, &connections);
    let assembled = Control::compile(document, &connections, &probes).and_then(|control| {
        let step = IntegrationStep::from_control(
            document.circuit().simulation.time_step_s,
            control.as_ref(),
        )
        .0;
        assemble(document, &connections, &probes, control.as_ref())
            .map(|assembled| (assembled, step))
    });
    match assembled {
        Ok(((devices, _, _), step)) => source_paths(&devices, step.applied_s),
        Err(_) => Vec::new(), // The worker reports invalid circuits through the normal error path.
    }
}

/// Solve from the document's initial conditions. The callback returns true to
/// cancel before assembling the next sample. Cancellation returns no waveform.
pub fn simulate(
    document: &Document,
    mut should_stop: impl FnMut() -> bool,
) -> Result<Waveform, Error> {
    simulate_observed(document, |_| should_stop())
}

/// Report the simulated time reached before each step and check for cancellation.
pub fn simulate_observed(
    document: &Document,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<Waveform, Error> {
    simulate_with_warnings(document, should_stop).map(|(wave, _)| wave)
}

pub fn simulate_with_warnings(
    document: &Document,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>), Error> {
    simulate_with_details(document, should_stop).map(|(wave, warnings, _)| (wave, warnings))
}

pub fn simulate_with_details(
    document: &Document,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep), Error> {
    simulate_with_audit(document, false, should_stop)
        .map(|(wave, warnings, step, _)| (wave, warnings, step))
}

pub fn simulate_with_audit(
    document: &Document,
    audit_enabled: bool,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep, Option<Audit>), Error> {
    simulate_kernel(
        document.numeric(),
        document.circuit().simulation.integration_method,
        audit_enabled,
        should_stop,
    )
}

#[cfg(not(feature = "kernel-comparison"))]
use crate::circuit::IntegrationMethod;
#[cfg(feature = "kernel-comparison")]
pub use crate::circuit::IntegrationMethod;

/// Internal comparison harness. The CLI and document loader use simulate_with_audit.
#[cfg(feature = "kernel-comparison")]
pub fn simulate_for_method(
    document: &Document,
    method: IntegrationMethod,
    audit_enabled: bool,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep, Option<Audit>), Error> {
    simulate_kernel(document.numeric(), method, audit_enabled, should_stop)
}

fn simulate_kernel(
    document: &Document,
    method: IntegrationMethod,
    audit_enabled: bool,
    mut should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep, Option<Audit>), Error> {
    let connections = document.circuit().connections();
    let signal_probes = signal_probes(document, &connections);
    let mut control = Control::compile(document, &connections, &signal_probes)?;
    let (mut devices, size, mut clocks) =
        assemble(document, &connections, &signal_probes, control.as_ref())?;
    let sensor_devices = sensor_device_count(&devices);
    let trapezoidal = method == IntegrationMethod::Trapezoidal;
    if trapezoidal {
        for d in &mut devices {
            if let Kind::Storage(s) = &mut d.kind {
                s.slope = Some(0.0);
            }
        }
    }
    let settings = &document.circuit().simulation;
    let (integration_step, divisions) =
        IntegrationStep::from_control(settings.time_step_s, control.as_ref());
    let step = integration_step.applied_s;
    let mut system = System::with_step(size, step);
    let mut audit = audit_enabled.then(|| audit::Collector::new(&devices, trapezoidal, step));
    let warnings = source_paths(&devices, step);
    let stop = settings.stop_time_s;
    let stride = settings
        .output_step_s
        .map(|output| ((output / settings.time_step_s).round() as u64).saturating_mul(divisions));
    let grid_time = |tick: u64| {
        if tick % divisions == 0 {
            (tick / divisions) as f64 * settings.time_step_s
        } else {
            tick as f64 * step
        }
    };
    let probes: Vec<_> = devices
        .iter()
        .enumerate()
        .flat_map(|(index, device)| {
            [RecordQuantity::Voltage, RecordQuantity::Current]
                .into_iter()
                .filter(move |&quantity| device.record.enabled(quantity))
                .map(move |quantity| (index, quantity))
        })
        .collect();
    let timed_switches: Vec<_> = devices
        .iter()
        .filter_map(|device| match device.kind {
            Kind::TimedSwitch(switch) => Some(switch),
            _ => None,
        })
        .collect();
    let variable_resistors: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(index, device)| match device.kind {
            Kind::Resistance {
                input: Some(input), ..
            } => Some((index, input)),
            _ => None,
        })
        .collect();
    let sampled_clocks: Vec<_> = clocks
        .iter()
        .enumerate()
        .filter(|(_, clock)| clock.sampled.is_some())
        .map(|(index, clock)| (clock.id, index, clock.output))
        .collect();
    let physical_clock = |clock: &Clock| {
        control
            .as_ref()
            .expect("PWM control")
            .drives_power(clock.output)
    };
    let physical_clocks: Vec<_> = clocks.iter().map(physical_clock).collect();
    let digital_clocks: Vec<_> = clocks
        .iter()
        .enumerate()
        .filter_map(|(index, clock)| clock.digital.is_some().then_some(index))
        .collect();
    let has_observations = control
        .as_ref()
        .is_some_and(Control::has_observation_events);
    let has_monitor = control.as_ref().is_some_and(Control::has_monitor);
    let active_control = control.as_ref().is_some_and(Control::active);
    let electrical_channels = probes.iter().map(|&(index, quantity)| {
        let unit = quantity.unit();
        Channel {
            name: format!("{}_{unit}", devices[index].id),
            unit: unit.into(),
        }
    });
    let mut wave =
        Waveform::new(electrical_channels.chain(control.iter().flat_map(Control::channels)));
    if !signal_probes.is_empty() {
        let mut names = BTreeSet::new();
        for channel in wave.channels() {
            if !names.insert(&channel.name) {
                return Err(Error::invalid(
                    &channel.name,
                    format!(
                        "Signal probe {} conflicts with an existing waveform channel",
                        channel.name
                    ),
                ));
            }
        }
    }

    // At zero, commands independent of electrical measurements and samplers
    // can set their gates before the initial electrical solve.
    let mut initial_pending = Vec::new();
    if let Some(control) = &mut control {
        for clock in clocks.iter().filter(|clock| clock.digital.is_none()) {
            control.set_pwm_output(clock.output, clock.is_high(0.0));
        }
        control.prepare_initial(grid_time(1).min(stop), &clocks)?;
        update_comparator_gates(&mut devices, control, 0.0)?;
        for &(id, clock, input) in &sampled_clocks {
            if control.initially_known(input) {
                let duty = control.duty(input);
                clocks[clock].latch_initial(duty);
                control.latch_pwm(id, 0, clocks[clock].pulse.frequency, duty);
                control.set_pwm_output(input, clocks[clock].is_high(0.0));
            } else {
                initial_pending.push((id, clock, input));
            }
        }
        update_resistances(&mut devices, &variable_resistors, control, 0.0, true)?;
        hold_unknown_inverted_gates(&mut devices, control, &initial_pending);
    }

    let (mut tick, mut time, mut previous) = (0_u64, 0.0, 0.0);
    let mut crossings = Vec::new();
    let mut search = control
        .as_ref()
        .filter(|control| !control.comparator_outputs().is_empty())
        .map(|control| EdgeSearch::new(control, &devices, size, step));
    let mut natural = natural::Natural::new(&devices, size, trapezoidal, step, audit.is_some());
    if has_transformer(&devices) {
        if trapezoidal {
            natural.share_storage_pencil(&mut system);
        }
        update_drives(&mut devices, &clocks, Sample::step(0.0, 0.0));
        cutsets::initialize(&mut devices, size)?;
    }
    loop {
        if should_stop(previous) {
            return Err(Error::new("simulationCanceled", "Simulation canceled"));
        }
        // Use the interval's interior state. At an edge the sample is the
        // left limit, and the next interval uses the newly switched state.
        let sample = natural.arrival_sample(Sample::step(time, previous));
        let h = sample.h;
        let phase = audit::Phase::accepted(sample);
        natural.arrive(
            &mut devices,
            &mut system,
            &clocks,
            sample,
            !crossings.is_empty(),
            &mut audit,
        )?;
        let event_origin = control.as_ref().and_then(|_| natural.trap_event()).cloned();
        let from = IntervalStart {
            time,
            event: event_origin.as_ref(),
        };
        if time == 0.0 && trapezoidal {
            system.accept_storage(&mut devices, sample)?;
            natural.restart_from_accepted_storage(
                &mut devices,
                &mut system,
                sample,
                None,
                &mut audit,
            )?;
            if let Some(a) = &mut audit {
                a.observe_instant(&devices, &system.rhs, None, sample);
            }
        }
        if time == 0.0
            && let Some(control) = &mut control
        {
            let read =
                |id: &str, quantity| sense(&devices[..sensor_devices], &system.rhs, id, quantity);
            for &(id, _, _) in &initial_pending {
                control.preserve_pwm_inputs(id);
            }
            control.capture(time, false, read)?;
            control.finish_initial(
                &clocks,
                &mut |control, output, start| {
                    probe_right_gate(
                        control,
                        &devices,
                        &clocks,
                        size,
                        output,
                        from,
                        start,
                        grid_time(1).min(stop),
                        &mut audit,
                    )
                },
                read,
            )?;
            let mut changed = false;
            for &(id, clock, input) in &initial_pending {
                let duty = control.duty(input);
                changed |= clocks[clock].latch_initial(duty) && physical_clocks[clock];
                control.latch_pwm(id, 0, clocks[clock].pulse.frequency, duty);
            }
            for clock in clocks.iter().filter(|clock| clock.digital.is_none()) {
                control.set_pwm_output(clock.output, clock.is_high(0.0));
            }
            // Both gates are off in the initial solution. The events at zero
            // apply the first load and the first turn-on after the dead time.
            for &index in &digital_clocks {
                changed |= advance_digital(&mut clocks[index], control, time, false)?.0;
            }
            changed |= update_comparator_gates(&mut devices, control, time)?;
            changed |= release_held_gates(&mut devices);
            changed |= update_resistances(&mut devices, &variable_resistors, control, time, false)?;
            control.capture_after_latch(time, false, read_for_devices(&devices, &system.rhs))?;
            if changed {
                for device in &mut devices {
                    device.driven = false;
                    device.conducting = false;
                }
                solve_sample(
                    &mut devices,
                    &mut system,
                    &clocks,
                    sample,
                    phase,
                    &mut audit,
                )?;
                if trapezoidal {
                    system.accept_storage(&mut devices, sample)?;
                    natural.restart_from_accepted_storage(
                        &mut devices,
                        &mut system,
                        sample,
                        None,
                        &mut audit,
                    )?;
                    if let Some(a) = &mut audit {
                        a.observe_instant(&devices, &system.rhs, None, sample);
                    }
                }
            }
        }
        let timed_edge = time != 0.0
            && timed_switches
                .iter()
                .any(|switch| same_clock_time(switch.at, time));
        // Keep the certified left mode and its incoming history available until
        // the controller has decided whether there is a physical command.
        let command_history = if trapezoidal
            && (timed_edge || active_control || !clocks.is_empty())
            && natural.trap_event().is_none()
        {
            system
                .voltage_modes
                .get(&devices, size, sample)
                .map(|plan| commutation::CommandHistory::new(&devices, sample, plan))
        } else {
            None
        };
        system.accept_storage(&mut devices, sample)?;
        if time == 0.
            && natural.depart_instant(&mut devices, &mut system, time, &mut audit)?
            && let Some(a) = &mut audit
        {
            a.observe_instant(&devices, &system.rhs, None, sample);
        }
        let x = &system.rhs;
        if let Some(audit) = &mut audit {
            audit.commit_sample(&devices, x, sample);
        }
        // An endpoint can represent the grid tick a few ULPs to either side.
        let on_grid = same_clock_time(time, grid_time(tick));
        let event = natural.at_event();
        let record = stride.is_none_or(|stride| on_grid && tick % stride == 0) || time == stop;
        // A control tick uses the electrical left limit. Record the held
        // outputs first, except at zero where there is no previous value.
        if record && time != 0.0 {
            push_row(&mut wave, &devices, &probes, control.as_ref(), time, x)?;
        }
        let at_stop = time == stop;
        let mut control_changed = false;
        let mut sampled_switching = false;
        let mut comparator_switching = false;
        let mut resistance_changed = false;
        if time != 0.0
            && let Some(control) = &mut control
        {
            let read = |id: &str, quantity| sense(&devices[..sensor_devices], x, id, quantity);
            for &(id, index, _) in &sampled_clocks {
                if clocks[index].cycle_starts_at(time) {
                    control.preserve_pwm_inputs(id);
                }
            }
            control_changed |= control.capture(time, at_stop, read)?;
            let grid_end = grid_time(tick + u64::from(on_grid));
            let probe_end = if at_stop {
                grid_end
            } else {
                grid_end.min(stop)
            };
            let mut probe = |control: &Control<'_>, output, start| {
                probe_right_gate(
                    control, &devices, &clocks, size, output, from, start, probe_end, &mut audit,
                )
            };
            control_changed |= control.run_step(
                &clocks,
                time,
                h,
                at_stop,
                &crossings,
                Some(&mut probe),
                read,
            )?;
            let mut latched = false;
            for &(id, index, input) in &sampled_clocks {
                let clock = &mut clocks[index];
                let duty = control.duty(input);
                let (switched, new_cycle) = clock.advance(time, duty);
                sampled_switching |= physical_clocks[index] && switched;
                if let Some(cycle) = new_cycle {
                    control.latch_pwm(id, cycle, clock.pulse.frequency, duty);
                    latched = true;
                }
            }
            for &index in &digital_clocks {
                let (switched, recorded) =
                    advance_digital(&mut clocks[index], control, time, at_stop)?;
                sampled_switching |= switched;
                control_changed |= recorded;
            }
            let pending_resistances =
                read_resistances(control, &devices, &variable_resistors, time)?;
            comparator_switching = update_comparator_gates(&mut devices, control, time)?;
            if latched {
                // A newly latched zero-duty center still samples the electrical left limit.
                control_changed |=
                    control.capture_after_latch(time, at_stop, read_for_devices(&devices, x))?;
            }
            resistance_changed =
                apply_resistances(&mut devices, &variable_resistors, pending_resistances);
        }
        if record && time == 0.0 {
            push_row(&mut wave, &devices, &probes, control.as_ref(), time, x)?;
        }
        let fixed_edge_at_stop = at_stop
            && clocks
                .iter()
                .zip(&physical_clocks)
                .any(|(clock, physical)| {
                    if !physical {
                        return false;
                    }
                    clock.sampled.is_none()
                        && clock.digital.is_none()
                        && same_clock_time(clock.next_edge(previous), time)
                });
        if at_stop && !event && !active_control && !timed_edge && !fixed_edge_at_stop {
            return Ok((
                wave,
                warnings,
                integration_step,
                audit.map(|collector| natural.finish_audit(collector)),
            ));
        }
        if on_grid {
            tick += 1;
        }
        // At stop, use the following interval to solve the right limit
        // and diagnose any switch transition.
        let grid = grid_time(tick);
        let boundary = if at_stop { grid } else { stop.min(grid) };
        let reserved = next_discontinuity(
            time,
            &clocks,
            &physical_clocks,
            &timed_switches,
            control.as_ref(),
        );
        let edge = boundary.min(reserved);
        // Merge clocks separated only by floating-point roundoff.
        let next = if same_clock_time(boundary, edge) {
            boundary
        } else {
            edge
        };
        let next = if !at_stop && same_clock_time(stop, next) {
            stop
        } else {
            next
        };
        if next <= time {
            return Err(
                Error::new("simulationFailed", "Time step below clock resolution")
                    .with_hint("Increase the integration step or reduce the stop time."),
            );
        }
        // Solve the right limit at a switch edge even off the recording grid:
        // incompatible switch states must be diagnosed before integrating
        // past the edge. Its certified mode starts the next positive interval.
        let right = (time + next) / 2.0;
        let switching = timed_edge
            || comparator_switching
            || sampled_switching
            || resistance_changed
            || clocks
                .iter()
                .zip(&physical_clocks)
                .any(|(clock, &physical)| physical && clock.fixed_switches(sample.interior, right));
        let changed = natural.right_limit(
            &mut devices,
            &mut system,
            &clocks,
            time,
            next,
            switching,
            command_history,
            &mut audit,
        )?;
        let record_right = if changed {
            event || !at_stop || timed_edge || active_control
        } else {
            time != 0.0 && control_changed
        };
        // Without a right-limit solve the departure of the next interval may
        // still replace the electrical right side. Keep one right row.
        let instant = time == 0.0 || switching || event;
        if record && record_right && (instant || at_stop) {
            push_row(
                &mut wave,
                &devices,
                &probes,
                control.as_ref(),
                time,
                &system.rhs,
            )?;
        }
        if at_stop {
            return Ok((
                wave,
                warnings,
                integration_step,
                audit.map(|collector| natural.finish_audit(collector)),
            ));
        }
        crossings.clear();
        let probe_end = |at| {
            if same_clock_time(at, boundary) {
                grid_time(tick + 1)
            } else {
                boundary
            }
        };
        let next = if let (Some(search), Some(control)) = (&mut search, &control) {
            search.find(
                control,
                &devices,
                &clocks,
                from,
                time,
                next,
                true,
                probe_end,
                &mut crossings,
                &mut audit,
            )?
        } else {
            next
        };
        // Observe the departure mode up to the last time tied with the stop.
        let end = if next == stop {
            let mut end = stop;
            while same_clock_time(stop, end.next_up()) {
                end = end.next_up();
            }
            end.min(reserved)
        } else {
            next
        };
        if let Some(a) = &mut audit {
            // A recording-only crossing can be added to this endpoint after
            // the planner has already observed its accepted rows.
            a.retain_event_rows(!crossings.is_empty() || has_monitor);
        }
        let plan = natural.plan(
            &mut devices,
            &mut system,
            time,
            next,
            end,
            switching,
            instant,
            &mut audit,
        )?;
        if !instant {
            // The accepted endpoint and a different discrete departure share
            // the stored state but not the mode: record both sides of the grid.
            if plan.departed != 0
                && let Some(audit) = &mut audit
            {
                audit.grid_change(plan.departed, &devices, &system.rhs);
            }
            if record && (record_right || plan.departed != 0) {
                push_row(
                    &mut wave,
                    &devices,
                    &probes,
                    control.as_ref(),
                    time,
                    &system.rhs,
                )?;
            }
        }
        if let Some(a) = &mut audit {
            a.start_interval(&devices, &system.rhs);
        }
        if plan.time < next {
            crossings.clear();
        }
        let next = plan.time;
        if has_observations && let Some(control) = &mut control {
            record_observations(
                control,
                &devices,
                &mut clocks,
                &physical_clocks,
                size,
                from,
                next,
                probe_end,
                search.as_mut(),
                &mut crossings,
                &probes,
                stride.is_none(),
                &mut should_stop,
                &mut wave,
                &mut audit,
            )?;
        }
        previous = time;
        time = next;
    }
}

fn next_discontinuity(
    time: f64,
    clocks: &[Clock<'_>],
    physical: &[bool],
    switches: &[TimedSwitch],
    control: Option<&Control<'_>>,
) -> f64 {
    clocks
        .iter()
        .zip(physical)
        .filter(|(_, p)| **p)
        .map(|(c, _)| c.next_edge(time))
        .chain(switches.iter().filter(|s| s.pending(time)).map(|s| s.at))
        .chain(control.map(|c| c.next_event(time, true)))
        .fold(f64::INFINITY, f64::min)
}

#[derive(Clone, Copy)]
struct IntervalStart<'e> {
    time: f64,
    event: Option<&'e commutation::Root>,
}

impl IntervalStart<'_> {
    fn trial(
        self,
        devices: &mut [Device<'_>],
        system: &mut System,
        clocks: &[Clock<'_>],
        time: f64,
        audit: &mut Option<audit::Collector>,
    ) -> Result<(), Error> {
        self.solve(devices, system, clocks, time, audit::Phase::Trial, audit)
    }

    fn solve(
        self,
        devices: &mut [Device<'_>],
        system: &mut System,
        clocks: &[Clock<'_>],
        time: f64,
        phase: audit::Phase,
        audit: &mut Option<audit::Collector>,
    ) -> Result<(), Error> {
        let sample = Sample::step(time, self.time);
        if let Some(root) = self.event {
            let sample = root.relative_remainder(sample);
            update_drives(devices, clocks, sample);
            let mut search = audit::Search::new(audit.as_mut(), phase);
            if system.try_event_step(devices, sample, None, &mut search) {
                return Ok(());
            }
            search.discard();
            drop(search);
            solve_selected(devices, system, clocks, sample, Some(root), phase, audit)
        } else {
            solve_sample(devices, system, clocks, sample, phase, audit)
        }
    }
}

fn solve_selected(
    devices: &mut [Device<'_>],
    system: &mut System,
    clocks: &[Clock<'_>],
    limit: Sample,
    event: Option<&commutation::Root>,
    phase: audit::Phase,
    audit: &mut Option<audit::Collector>,
) -> Result<(), Error> {
    update_drives(devices, clocks, limit);
    let groups = rectifiers::groups(devices);
    let mut reduced = rectifiers::reduce(devices, &groups);
    system.exact_endpoints.clear();
    system.winding_solution = None;
    let mut search = audit::Search::new(audit.as_mut(), phase);
    if event.is_some()
        && groups.is_empty()
        && has_transformer(devices)
        && system.try_reflected_step(devices, limit, event, false, &mut search)
    {
        return Ok(());
    }
    let derivatives = mode_search::select(
        &mut reduced,
        system,
        limit,
        &groups,
        &mut search,
        mode_search::Seed::Current,
        0,
        event,
    )?;
    rectifiers::restore(
        devices,
        &reduced,
        &groups,
        &mut system.rhs,
        derivatives.iter(),
    );
    Ok(())
}

fn solve_edge(
    devices: &mut [Device<'_>],
    system: &mut System,
    clocks: &[Clock<'_>],
    limit: Sample,
    next: f64,
    event: Option<&commutation::Root>,
    audit: &mut Option<audit::Collector>,
) -> Result<(), Error> {
    let time = limit.time;
    if event.is_some() {
        // A coincident natural event supplies the exact storage and source
        // coordinates of the commanded right limit.
        #[cfg(test)]
        right_limit::instant::comparison::observe_edge(
            devices,
            system.rhs.len(),
            clocks,
            limit,
            event,
        );
        return solve_selected(
            devices,
            system,
            clocks,
            limit,
            event,
            audit::Phase::accepted(limit),
            audit,
        );
    }
    let switches: Vec<_> = devices.iter().map(|d| (d.driven, d.conducting)).collect();
    // Seed the right-limit topology as in existing edge recordings.
    // Only switch labels survive. The h=0 solve independently checks
    // the actual storage constraints even if the trial was singular.
    let trial = Sample {
        h: (next - time) * EDGE_SETTLE,
        ..limit
    };
    if solve_sample(devices, system, clocks, trial, audit::Phase::Trial, audit).is_err() {
        for (d, &(driven, conducting)) in devices.iter_mut().zip(&switches) {
            d.driven = driven;
            d.conducting = conducting;
        }
    } else {
        system.seeded = true;
    }
    #[cfg(test)]
    right_limit::instant::comparison::observe_edge(devices, system.rhs.len(), clocks, limit, None);
    solve_sample(
        devices,
        system,
        clocks,
        limit,
        audit::Phase::Boundary,
        audit,
    )?;
    Ok(())
}

// Advance observation clocks inside a physical step. Every electrical trial
// starts from the same accepted device histories, including after another SOC.
fn record_observations<'a>(
    control: &mut Control<'a>,
    devices: &[Device<'a>],
    clocks: &mut [Clock<'a>],
    physical_clocks: &[bool],
    size: usize,
    from: IntervalStart,
    end: f64,
    grid_end: impl Fn(f64) -> f64,
    mut search: Option<&mut EdgeSearch<'a>>,
    endpoint_edges: &mut Vec<ComparatorEdge>,
    probes: &[(usize, RecordQuantity)],
    record: bool,
    should_stop: &mut impl FnMut(f64) -> bool,
    wave: &mut Waveform,
    audit: &mut Option<audit::Collector>,
) -> Result<(), Error> {
    let start = from.time;
    let mut cursor = start;
    let mut edges = Vec::new();
    loop {
        let mut next = control.next_event(cursor, false).min(end);
        for (clock, &physical) in clocks.iter().zip(physical_clocks) {
            if !physical {
                next = next.min(clock.next_edge(cursor));
            }
        }
        edges.clear();
        if control.has_monitor() {
            next = search.as_deref_mut().expect("monitor search").find(
                control, devices, clocks, from, cursor, next, false, &grid_end, &mut edges, audit,
            )?;
        }
        if same_clock_time(next, end) {
            endpoint_edges.extend(edges);
            return Ok(());
        }
        if next <= cursor {
            return Err(
                Error::new("simulationFailed", "Observation below clock resolution").with_hint(
                    "Check the sample frequencies and offsets on recorded control paths.",
                ),
            );
        }
        if should_stop(start) {
            return Err(Error::new("simulationCanceled", "Simulation canceled"));
        }
        let mut trial = control.clone();
        let mut trial_devices = devices.to_vec();
        let mut system = System::new(size);
        let phase = if record {
            audit::Phase::Observation
        } else {
            audit::Phase::Trial
        };
        from.solve(&mut trial_devices, &mut system, clocks, next, phase, audit)?;
        let read = read_for_devices(&trial_devices, &system.rhs);
        if record {
            push_row(
                wave,
                &trial_devices,
                probes,
                Some(control),
                next,
                &system.rhs,
            )?;
        }
        for (clock, &physical) in clocks.iter().zip(physical_clocks) {
            if !physical && clock.sampled.is_some() && clock.cycle_starts_at(next) {
                trial.preserve_pwm_inputs(clock.id);
            }
        }
        let mut changed = trial.capture(next, false, &read)?;
        let mut probe = |control: &Control<'_>, output, at| {
            probe_right_gate(
                control,
                devices,
                clocks,
                size,
                output,
                from,
                at,
                grid_end(at),
                audit,
            )
        };
        changed |= trial.observe(next, next - start, &edges, clocks, &mut probe, &read)?;
        let mut latched = false;
        for (clock, &physical) in clocks.iter_mut().zip(physical_clocks) {
            if physical {
                continue;
            }
            if clock.sampled.is_some() {
                let duty = trial.duty(clock.output);
                let (switched, cycle) = clock.advance(next, duty);
                changed |= switched;
                if let Some(cycle) = cycle {
                    trial.latch_pwm(clock.id, cycle, clock.pulse.frequency, duty);
                    latched = true;
                }
            }
        }
        if latched {
            changed |= trial.capture_after_latch(next, false, &read)?;
        }
        if changed && record {
            push_row(
                wave,
                &trial_devices,
                probes,
                Some(&trial),
                next,
                &system.rhs,
            )?;
        }
        control.retain_observations(&trial);
        cursor = next;
    }
}

/// Run a digital PWM's load, gate and dead-time events after the control
/// graph's SOC and ISR at this boundary. Returns whether a gate changed and
/// whether a recorded output changed.
fn advance_digital(
    clock: &mut Clock<'_>,
    control: &mut Control<'_>,
    time: f64,
    include_unrecorded_changes: bool,
) -> Result<(bool, bool), Error> {
    let digital = clock.digital.as_mut().expect("digital PWM");
    let switched = digital.advance(clock.id, time, control.shadow(clock.output))?;
    let recorded =
        control.set_digital_outputs(clock.output, digital.outputs(), include_unrecorded_changes);
    Ok((switched, recorded))
}

fn read_for_devices<'a>(
    devices: &'a [Device<'_>],
    x: &'a [f64],
) -> impl Fn(&str, RecordQuantity) -> f64 + 'a {
    let devices = &devices[..sensor_device_count(devices)];
    move |id, quantity| sense(devices, x, id, quantity)
}

fn read_resistances(
    control: &Control<'_>,
    devices: &[Device<'_>],
    resistors: &[(usize, usize)],
    time: f64,
) -> Result<Vec<f64>, Error> {
    resistors
        .iter()
        .map(|&(index, input)| control.resistance(devices[index].id, input, time))
        .collect()
}

fn apply_resistances(
    devices: &mut [Device<'_>],
    resistors: &[(usize, usize)],
    values: Vec<f64>,
) -> bool {
    let mut changed = false;
    for (&(index, _), value) in resistors.iter().zip(values) {
        let Kind::Resistance { ohms, .. } = &mut devices[index].kind else {
            unreachable!("variable resistor");
        };
        changed |= value != *ohms;
        *ohms = value;
    }
    changed
}

fn probe_right_gate(
    control: &Control<'_>,
    devices: &[Device<'_>],
    clocks: &[Clock<'_>],
    size: usize,
    output: usize,
    accepted: IntervalStart,
    start: f64,
    grid_end: f64,
    audit: &mut Option<audit::Collector>,
) -> Result<bool, Error> {
    let mut trial_devices = devices.to_vec();
    let mut trial_system = System::new(size);
    let difference_at = |time| {
        trial_devices.clone_from_slice(devices);
        if let Some(audit) = audit.as_mut() {
            audit.work_counters.comparator_trial_solves += 1;
        }
        accepted.trial(&mut trial_devices, &mut trial_system, clocks, time, audit)?;
        control.probe_comparator(
            output,
            start,
            time,
            false,
            &mut read_for_devices(&trial_devices, &trial_system.rhs),
        )
    };
    control.right_comparator_level(output, start, grid_end, clocks, difference_at)
}

struct ComparatorEdge {
    output: usize,
    high: bool,
    difference: f64,
}

const NONLINEAR_SUBDIVISIONS: usize = 4;

struct EdgeSearch<'a> {
    control: Control<'a>,
    has_electrical_sensors: bool,
    sensor_devices: usize,
    devices: Vec<Device<'a>>,
    system: System,
    differences: Vec<f64>,
    subdivision_differences: [Vec<f64>; NONLINEAR_SUBDIVISIONS],
}

impl<'a> EdgeSearch<'a> {
    fn new(control: &Control<'a>, devices: &[Device<'a>], size: usize, step: f64) -> Self {
        Self {
            control: control.clone(),
            has_electrical_sensors: control.has_electrical_sensors(),
            sensor_devices: sensor_device_count(devices),
            devices: devices.to_vec(),
            system: System {
                comparator_trial: true,
                ..System::with_step(size, step)
            },
            subdivision_differences: Default::default(),
            differences: vec![0.0; control.comparator_outputs().len()],
        }
    }

    fn evaluate(
        &mut self,
        control: &Control<'a>,
        devices: &[Device<'a>],
        clocks: &[Clock<'_>],
        start: IntervalStart,
        time: f64,
        audit: &mut Option<audit::Collector>,
    ) -> Result<(), Error> {
        self.control.reset_trial(control);
        if !self.has_electrical_sensors {
            // An independent command can be located without imposing a
            // trial endpoint beyond an unprocessed physical commutation.
            return self.control.trial_differences(
                time,
                time - start.time,
                |_, _| unreachable!("no electrical sensor"),
                &mut self.differences,
            );
        }
        self.devices.clone_from_slice(devices);
        if let Some(audit) = audit.as_mut() {
            audit.work_counters.comparator_trial_solves += 1;
        }
        start.trial(&mut self.devices, &mut self.system, clocks, time, audit)?;
        self.control.trial_differences(
            time,
            time - start.time,
            |id, quantity| {
                sense(
                    &self.devices[..self.sensor_devices],
                    &self.system.rhs,
                    id,
                    quantity,
                )
            },
            &mut self.differences,
        )
    }

    fn find(
        &mut self,
        control: &Control<'a>,
        devices: &[Device<'a>],
        clocks: &[Clock<'_>],
        accepted: IntervalStart,
        start: f64,
        end: f64,
        physical: bool,
        grid_end: impl Fn(f64) -> f64,
        crossings: &mut Vec<ComparatorEdge>,
        audit: &mut Option<audit::Collector>,
    ) -> Result<f64, Error> {
        // All comparators see the same accepted circuit and control state in this
        // search. Each subdivision endpoint already yields every comparator's
        // difference. Start a fresh set when the interval or state changes.
        for differences in &mut self.subdivision_differences {
            differences.clear();
        }
        let mut earliest = end;
        for (index, &output) in control.comparator_outputs().iter().enumerate() {
            if control.drives_power(output) != physical {
                continue;
            }
            let divisions = if control.nonlinear_search(output) {
                NONLINEAR_SUBDIVISIONS
            } else {
                1
            };
            let high = control.gate_high("comparator", output, start)?;
            let old_side = |d: f64| if high { d } else { -d };
            let right_high = |search: &mut Self, at, audit: &mut _| -> Result<bool, Error> {
                control.right_comparator_level(output, at, grid_end(at), clocks, |time| {
                    search.evaluate(control, devices, clocks, accepted, time, audit)?;
                    Ok(search.differences[index])
                })
            };
            let mut left = start;
            let mut before = old_side(control.difference(output)).max(0.0);
            for part in 1..=divisions {
                let mut right = if part == divisions {
                    end
                } else {
                    start + (end - start) * part as f64 / divisions as f64
                };
                if same_clock_time(right, left) {
                    continue;
                }
                let slot = part * NONLINEAR_SUBDIVISIONS / divisions - 1;
                let difference = if self.subdivision_differences[slot].is_empty() {
                    self.evaluate(control, devices, clocks, accepted, right, audit)?;
                    if index + 1 < self.differences.len() {
                        self.subdivision_differences[slot].clone_from(&self.differences);
                    }
                    self.differences[index]
                } else {
                    self.subdivision_differences[slot][index]
                };
                let mut after = old_side(difference);
                // A near-zero endpoint can round to either side of a corner.
                // Classify its outgoing interval with the same strict comparison
                // and probe time as an accepted boundary.
                let near_root = before > after
                    && after >= 0.0
                    && after <= (before - after) * (CLOCK_EPSILON * right / (right - left));
                let tied_endpoint = after == 0.0;
                let unchanged = if near_root {
                    right_high(self, right, audit)? == high
                } else {
                    after >= 0.0
                };
                if unchanged {
                    left = right;
                    before = after;
                    continue;
                }
                after = after.min(0.0);
                let mut candidate = left + (right - left) * (before / (before - after));
                let first_probe = if start == 0.0 {
                    control.right_probe_time(output, start)
                } else {
                    start + MIN_ROOT_INTERVAL
                };
                while !same_clock_time(left, right) && right > first_probe {
                    // Keep resolving brackets that touch either interval boundary.
                    if right - left <= ROOT_TIME_TOLERANCE
                        && !same_clock_time(left, start)
                        && !same_clock_time(right, end)
                    {
                        break;
                    }
                    if candidate <= left || candidate >= right {
                        candidate = left + (right - left) * 0.5;
                        if candidate <= left || candidate >= right {
                            break;
                        }
                    }
                    candidate = candidate.max(first_probe);
                    self.evaluate(control, devices, clocks, accepted, candidate, audit)?;
                    // The band decides whether an edge exists. Locate a confirmed
                    // edge at pin equality so a coincident SOC reads the left gate.
                    let difference = old_side(self.control.raw_difference(output));
                    let previous_side = if difference == 0.0 {
                        // When both round to equality, keep the scheduled endpoint
                        // (e.g. a ramp reaching its target) as the edge.
                        tied_endpoint || right_high(self, candidate, audit)? == high
                    } else {
                        difference > 0.0
                    };
                    if previous_side {
                        left = candidate;
                        before = difference;
                    } else {
                        right = candidate;
                        after = difference;
                    }
                    // Secant locates linear edges directly. Bisection guarantees
                    // progress if roundoff stalls the interpolation.
                    candidate = commutation::next_probe(left, right, before, after);
                }
                // Resume from the accepted right state. At the origin the relative
                // clock tolerance vanishes, so use its first safe trial time.
                if !same_clock_time(start, right) && !(start == 0.0 && right <= first_probe) {
                    let edge = if same_clock_time(right, end) {
                        end
                    } else {
                        right
                    };
                    self.evaluate(control, devices, clocks, accepted, edge, audit)?;
                    save_comparator_edge(
                        &mut earliest,
                        crossings,
                        edge,
                        ComparatorEdge {
                            output,
                            high: !high,
                            difference: self.differences[index],
                        },
                    );
                }
                break;
            }
        }
        if crossings.len() > 1 {
            // Coincident candidates may have been localized to neighboring
            // floats. Match every transition against the chosen boundary.
            self.evaluate(control, devices, clocks, accepted, earliest, audit)?;
            for edge in crossings {
                let index = control
                    .comparator_outputs()
                    .binary_search(&edge.output)
                    .expect("scheduled comparator");
                edge.difference = self.differences[index];
            }
        }
        Ok(earliest)
    }
}

fn save_comparator_edge(
    earliest: &mut f64,
    crossings: &mut Vec<ComparatorEdge>,
    time: f64,
    edge: ComparatorEdge,
) {
    if time < *earliest && !same_clock_time(time, *earliest) {
        *earliest = time;
        crossings.clear();
    }
    if same_clock_time(time, *earliest) {
        crossings.push(edge);
    }
}

fn update_comparator_gates(
    devices: &mut [Device<'_>],
    control: &Control<'_>,
    time: f64,
) -> Result<bool, Error> {
    let mut switched = false;
    for device in devices {
        if let Kind::Nmos(Drive {
            gate: Gate::Comparator { output, high },
            ..
        }) = &mut device.kind
        {
            let next = control.gate_high(device.id, *output, time)?;
            switched |= next != *high;
            *high = next;
        }
    }
    Ok(switched)
}

/// The initial electrical solve keeps a gate open while its command waits
/// for that solve: a sensor-dependent comparator or duty, and every digital
/// PWM gate (both gates off at zero). An inverted drive of such a gate is
/// open too; the events at zero release it with the gate itself.
fn hold_unknown_inverted_gates(
    devices: &mut [Device<'_>],
    control: &Control<'_>,
    pending: &[(&str, usize, usize)],
) {
    for device in devices {
        if let Kind::Nmos(Drive {
            gate,
            inverted: true,
            held,
        }) = &mut device.kind
        {
            *held = match *gate {
                Gate::Clock(clock) => pending.iter().any(|&(_, index, _)| index == clock),
                Gate::Comparator { output, .. } => !control.initially_known(output),
                Gate::Digital { .. } => true,
            };
        }
    }
}

fn release_held_gates(devices: &mut [Device<'_>]) -> bool {
    let mut released = false;
    for device in devices {
        if let Kind::Nmos(Drive { held, .. }) = &mut device.kind {
            released |= std::mem::take(held);
        }
    }
    released
}

fn update_resistances(
    devices: &mut [Device<'_>],
    resistors: &[(usize, usize)],
    control: &Control<'_>,
    time: f64,
    known_only: bool,
) -> Result<bool, Error> {
    let mut changed = false;
    for &(index, input) in resistors {
        if known_only && !control.initially_known(input) {
            continue;
        }
        let device = &mut devices[index];
        let Kind::Resistance { ohms, .. } = &mut device.kind else {
            unreachable!("variable resistor");
        };
        let next = control.resistance(device.id, input, time)?;
        changed |= next != *ohms;
        *ohms = next;
    }
    Ok(changed)
}

fn sensor_device_count(devices: &[Device<'_>]) -> usize {
    devices.partition_point(|d| d.transformer().is_none())
}

fn sense(devices: &[Device<'_>], x: &[f64], id: &str, quantity: RecordQuantity) -> f64 {
    let index = devices
        .binary_search_by_key(&id, |device| device.id)
        .expect("sensor has an electrical device");
    devices[index].signal(quantity, x)
}

fn push_row(
    wave: &mut Waveform,
    devices: &[Device<'_>],
    probes: &[(usize, RecordQuantity)],
    control: Option<&Control<'_>>,
    time: f64,
    x: &[f64],
) -> Result<(), Error> {
    let signals = probes
        .iter()
        .map(|&(index, quantity)| devices[index].signal(quantity, x))
        .chain(
            control
                .into_iter()
                .flat_map(|control| control.recorded_values(time)),
        );
    if signals.clone().any(|value| !value.is_finite()) {
        return Err(Error::new("simulationFailed", "Non-finite waveform value"));
    }
    wave.push(time, signals);
    Ok(())
}

/// One circuit solve. `h` is the step from the previous sample: zero at the
/// start and for the right limit at a switch edge, where inductors hold their
/// current and capacitors their voltage. PWM states are those at `interior`.
/// Time-controlled switches take the state after events at `interval_start`.
#[derive(Clone, Copy)]
struct Sample {
    time: f64,
    h: f64,
    interior: f64,
    interval_start: f64,
}

impl Sample {
    fn is_fixed_h(self, nominal_step: f64) -> bool {
        self.h > 0.0 && same_clock_time(self.time, self.interval_start + nominal_step)
    }

    fn step(time: f64, previous: f64) -> Self {
        let h = time - previous;
        Self {
            time,
            h,
            interior: time - h / 2.0,
            interval_start: previous,
        }
    }
}

#[derive(Clone, Copy)]
struct Pulse {
    frequency: f64,
    duty: f64,
}

impl Pulse {
    fn is_high(self, time: f64) -> bool {
        (time * self.frequency).fract() < self.duty
    }

    fn next_edge(self, time: f64) -> f64 {
        let cycles = time * self.frequency;
        let cycle = cycles.floor();
        let falling = (cycle + self.duty) / self.frequency;
        let rising = (cycle + 1.0) / self.frequency;
        if falling > time && !same_clock_time(time, falling) {
            falling
        } else if rising > time && !same_clock_time(time, rising) {
            rising
        } else {
            (cycle + 1.0 + self.duty) / self.frequency
        }
    }
}

#[derive(Clone, Copy)]
struct TimedSwitch {
    at: f64,
    initially_closed: bool,
}

impl TimedSwitch {
    fn pending(self, time: f64) -> bool {
        self.at > time && !same_clock_time(self.at, time)
    }

    fn closed(self, interval_start: f64) -> bool {
        self.initially_closed ^ !self.pending(interval_start)
    }
}

#[derive(Clone)]
struct Clock<'a> {
    id: &'a str,
    output: usize,
    pulse: Pulse,
    sampled: Option<SampledDuty>,
    digital: Option<digital_pwm::DigitalPwm>,
}

#[derive(Clone)]
struct SampledDuty {
    next_cycle: u64,
    falling: f64,
    high: bool,
}

impl<'a> Clock<'a> {
    fn from_part(id: &'a str, part: &Part, output: usize) -> Result<Self, Error> {
        let param = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
        if part.kind == DIGITAL_PWM_KIND {
            let settings = digital_pwm::Settings::read(id, part)?;
            return Ok(Self {
                id,
                output,
                pulse: Pulse {
                    frequency: settings.frequency,
                    duty: 0.0,
                },
                sampled: None,
                digital: Some(digital_pwm::DigitalPwm::new(settings)),
            });
        }
        let frequency = param("frequency_Hz");
        if frequency <= 0.0 {
            return Err(Error::invalid(id, "frequency_Hz must be positive"));
        }
        let sampled = part.kind == "dutyPwm";
        let duty = if sampled { 0.0 } else { param("duty") };
        if !sampled && !(0.0 < duty && duty < 1.0) {
            return Err(Error::invalid(id, "PWM duty must be in (0, 1)"));
        }
        Ok(Self {
            id,
            output,
            pulse: Pulse { frequency, duty },
            sampled: sampled.then_some(SampledDuty {
                next_cycle: 1,
                falling: f64::INFINITY,
                high: false,
            }),
            digital: None,
        })
    }

    fn next_edge(&self, time: f64) -> f64 {
        if let Some(digital) = &self.digital {
            return digital.next_edge();
        }
        self.sampled.as_ref().map_or_else(
            || self.pulse.next_edge(time),
            |sampled| {
                sampled
                    .falling
                    .min(sampled.next_cycle as f64 / self.pulse.frequency)
            },
        )
    }

    fn is_high(&self, interior: f64) -> bool {
        self.sampled
            .as_ref()
            .map_or_else(|| self.pulse.is_high(interior), |duty| duty.high)
    }

    // Publish the outgoing level in signal dependency order. The real latch
    // advances after evaluation, when its duty and all left SOCs are known.
    fn right_level(&self, time: f64, duty: Option<f64>) -> bool {
        if let Some(duty) = duty {
            let mut preview = self.clone();
            if time == 0.0 {
                preview.latch_initial(duty);
            } else {
                preview.advance(time, duty);
            }
            preview.is_high(time)
        } else {
            let edge = self.pulse.next_edge(time);
            self.pulse.is_high(if edge.is_finite() {
                time.midpoint(edge)
            } else {
                time
            })
        }
    }

    fn fixed_switches(&self, left: f64, right: f64) -> bool {
        self.sampled.is_none()
            && self.digital.is_none()
            && self.pulse.is_high(left) != self.pulse.is_high(right)
    }

    fn latch_initial(&mut self, duty: f64) -> bool {
        self.sampled
            .as_mut()
            .expect("sampled PWM")
            .latch(0.0, self.pulse.frequency, duty)
    }

    fn cycle_starts_at(&self, time: f64) -> bool {
        let cycle = self.sampled.as_ref().expect("sampled PWM").next_cycle;
        same_clock_time(time, cycle as f64 / self.pulse.frequency)
    }

    fn advance(&mut self, time: f64, duty: f64) -> (bool, Option<u64>) {
        let cycle_starts = self.cycle_starts_at(time);
        let sampled = self.sampled.as_mut().expect("sampled PWM");
        let cycle = sampled.next_cycle;
        if cycle_starts {
            sampled.next_cycle += 1;
            return (
                sampled.latch(cycle as f64, self.pulse.frequency, duty),
                Some(cycle),
            );
        }
        if same_clock_time(time, sampled.falling) {
            sampled.falling = f64::INFINITY;
            sampled.high = false;
            return (true, None);
        }
        (false, None)
    }
}

impl SampledDuty {
    fn latch(&mut self, cycle: f64, frequency: f64, duty: f64) -> bool {
        let was_high = self.high;
        self.high = duty > 0.0;
        self.falling = f64::INFINITY;
        if duty > 0.0 && duty < 1.0 {
            let falling = (cycle + duty) / frequency;
            if same_clock_time(falling, cycle / frequency) {
                self.high = false;
            } else {
                self.falling = falling;
            }
        }
        was_high != self.high
    }
}

#[derive(Clone)]
enum Kind {
    Resistance { ohms: f64, input: Option<usize> },
    Storage(Storage),
    Dc(f64),
    // Binary64 coefficients A and B on a common sine/cosine clock.
    Sine(f64, f64, f64),
    Diode,
    Nmos(Drive),
    TimedSwitch(TimedSwitch),
    Voltmeter,
    Ammeter,
    IdealTransformer { p2: Node, n2: Node, ratio: f64 },
}

#[derive(Clone, Copy)]
enum Gate {
    Clock(usize),
    Comparator { output: usize, high: bool },
    Digital { clock: usize, b: bool },
}

/// An NMOS gate drive. `inverted` drives the switch with the opposite level
/// of `gate` at the same event. `held` keeps an inverted drive open while
/// its source gate is open by the initial rule at zero.
#[derive(Clone, Copy)]
struct Drive {
    gate: Gate,
    inverted: bool,
    held: bool,
}

#[derive(Clone)]
struct Device<'a> {
    winding_history: Option<std::sync::Arc<cutsets::History>>,
    id: &'a str,
    kind: Kind,
    p: Node,
    n: Node,
    branch: Option<usize>,
    record: Record,
    series_resistance: f64,
    driven: bool,
    conducting: bool,
}

impl Device<'_> {
    fn transformer(&self) -> Option<(Node, Node, f64)> {
        match self.kind {
            Kind::IdealTransformer { p2, n2, ratio } => Some((p2, n2, ratio)),
            _ => None,
        }
    }

    fn branch(&self) -> usize {
        self.branch.expect("device has a branch equation")
    }

    fn is_open_switch(&self) -> bool {
        matches!(
            self.kind,
            Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_)
        ) && !self.driven
            && !self.conducting
    }

    // A wire-equivalent equation in this mode. A storage state or a
    // time-varying source merely passing through zero is not a short.
    fn is_ideal_short(&self) -> bool {
        match self.kind {
            Kind::Ammeter => true,
            Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => !self.is_open_switch(),
            Kind::Dc(0.0) => self.series_resistance == 0.0,
            _ => false,
        }
    }

    fn ideal_voltage(&self, sample: Sample) -> Option<f64> {
        match self.kind {
            _ if self.is_ideal_short() => Some(0.0),
            Kind::Dc(v) if self.series_resistance == 0.0 => Some(v),
            Kind::Sine(a, f, b) if self.series_resistance == 0.0 => {
                Some(sine_voltage(a, f, b, sample.time))
            }
            _ => self.held_voltage(sample),
        }
    }

    fn voltage(&self, x: &[f64]) -> f64 {
        node(x, self.p) - node(x, self.n)
    }

    fn signal(&self, quantity: RecordQuantity, x: &[f64]) -> f64 {
        match (quantity, &self.kind) {
            (RecordQuantity::Voltage, _) => self.voltage(x),
            (RecordQuantity::Current, Kind::Resistance { ohms, .. }) => self.voltage(x) / ohms,
            (RecordQuantity::Current, _) => x[self.branch()],
            (RecordQuantity::Output, _) => unreachable!("control output is evaluated separately"),
        }
    }
}

fn signal_probes<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
) -> BTreeMap<&'a str, &'a str> {
    let circuit = document.circuit();
    connections
        .nets
        .iter()
        .filter(|(_, net)| net.signal)
        .flat_map(|(&net_id, net)| {
            net.terminals.iter().filter_map(move |terminal| {
                let id = terminal.strip_suffix(".p")?;
                (circuit.parts[id].kind == "voltageProbe").then_some((id, net_id))
            })
        })
        .collect()
}

/// Reject ground-referenced probes before a background run is admitted.
pub fn validate_probe_reference(document: &Document) -> Result<(), Error> {
    let document = document.numeric();
    check_probe_reference(
        document,
        &signal_probes(document, &document.circuit().connections()),
    )
}

fn check_probe_reference(
    document: &Document,
    signal_probes: &BTreeMap<&str, &str>,
) -> Result<(), Error> {
    let parts = &document.circuit().parts;
    if !parts.values().any(|part| part.kind == "ground")
        && let Some((id, _)) = parts.iter().find(|(id, part)| {
            part.kind == "voltageProbe" && !signal_probes.contains_key(id.as_str())
        })
    {
        return Err(Error::invalid(
            id,
            format!("Voltage probe {id} requires a reference ground"),
        ));
    }
    Ok(())
}

fn assemble<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
    signal_probes: &BTreeMap<&str, &str>,
    control: Option<&Control<'a>>,
) -> Result<(Vec<Device<'a>>, usize, Vec<Clock<'a>>), Error> {
    check_probe_reference(document, signal_probes)?;
    let circuit = document.circuit();
    let mut missing: Vec<_> = circuit
        .parts
        .iter()
        .flat_map(|(id, part)| {
            part.pins().into_iter().filter_map(move |(pin, _, kind)| {
                if kind.is_signal() || kind == PinKind::NetLabel {
                    return None;
                }
                let terminal = format!("{id}.{pin}");
                connections.net_of(&terminal).is_none().then_some(terminal)
            })
        })
        .collect();
    missing.sort_unstable();
    if let Some(first) = missing.first() {
        return Err(Error::invalid(
            first,
            format!("Unconnected pins: {}", missing.join(", ")),
        ));
    }
    let pin_net = |id, pin| {
        connections
            .net_of(&format!("{id}.{pin}"))
            .expect("connected terminal")
    };
    let grounds: BTreeSet<_> = circuit
        .parts
        .iter()
        .filter(|(_, part)| part.kind == "ground")
        .map(|(id, _)| pin_net(id.as_str(), "ref"))
        .collect();
    let mut modeled_parts = circuit
        .parts
        .iter()
        .filter(|(_, part)| part.kind != "label")
        .peekable();
    let signal_only = modeled_parts.peek().is_some()
        && modeled_parts.all(|(id, part)| {
            let definition = part_definition(&part.kind).expect("validated part");
            signal_probes.contains_key(id.as_str())
                || definition.is_control() && definition.measurement.is_none()
        });
    if grounds.is_empty() && !signal_only {
        return Err(Error::invalid("ground", "Missing reference ground"));
    }

    let mut size = 0;
    let nodes: BTreeMap<_, _> = connections
        .nets
        .iter()
        .filter(|(_, net)| !net.terminals.is_empty() && !net.signal)
        .map(|(&net, _)| (net, (!grounds.contains(net)).then(|| take_index(&mut size))))
        .collect();
    let pin_node = |id, pin| nodes[pin_net(id, pin)];
    let mut devices = Vec::new();
    let mut clocks = Vec::new();
    let mut clock_indices = BTreeMap::new();
    for (id, part) in &circuit.parts {
        if matches!(part.kind.as_str(), "pwm" | "dutyPwm" | DIGITAL_PWM_KIND) {
            let output = control.expect("PWM is a control block").output_index(id);
            clock_indices.insert(id.as_str(), clocks.len());
            clocks.push(Clock::from_part(id, part, output)?);
        }
    }
    for (id, part) in &circuit.parts {
        if matches!(part.kind.as_str(), "ground" | "label" | TRANSFORMER_KIND)
            || signal_probes.contains_key(id.as_str())
        {
            continue;
        }
        let definition = part_definition(&part.kind).expect("validated part");
        let is_control = definition.is_control();
        if is_control && definition.measurement.is_none() {
            continue;
        }
        let series_resistance = checked_series_resistance(id, part)?;
        let kind = if part.kind == "nmos" {
            let (source, inverted) = control.expect("NMOS has a control output").gate(id);
            let gate = match source {
                GateSource::Pwm(id) => Gate::Clock(clock_indices[id]),
                GateSource::Digital { pwm, b } => Gate::Digital {
                    clock: clock_indices[pwm],
                    b,
                },
                GateSource::Comparator { output, .. } => Gate::Comparator {
                    output,
                    high: false,
                },
            };
            Kind::Nmos(Drive {
                gate,
                inverted,
                held: false,
            })
        } else if part.kind == "variableResistor" {
            Kind::Resistance {
                // Sensor-dependent commands start open for the initial sensor read.
                ohms: f64::INFINITY,
                input: Some(
                    control
                        .expect("resistor has a control output")
                        .resistance_input(id),
                ),
            }
        } else {
            device_kind(id, part)?
        };
        let (p, n) = match definition.measurement {
            Some(probe) => (probe.from_pin, probe.to_pin),
            None => {
                let [p, n] = definition
                    .recording_pins
                    .unwrap_or_else(|| [definition.pins[0], definition.pins[1]]);
                (p, Some(n))
            }
        };
        let branch = (!matches!(kind, Kind::Resistance { .. } | Kind::Voltmeter))
            .then(|| take_index(&mut size));
        let always_recorded = definition.always_recorded();
        let record = Record {
            voltage: part.record.voltage || always_recorded == Some(RecordQuantity::Voltage),
            current: part.record.current || always_recorded == Some(RecordQuantity::Current),
            ..Default::default()
        };
        devices.push(Device {
            winding_history: None,
            id,
            kind,
            p: pin_node(id.as_str(), p),
            n: n.and_then(|pin| pin_node(id.as_str(), pin)),
            branch,
            record,
            series_resistance,
            driven: false,
            conducting: false,
        });
    }
    // Preserve branch order and keep two-ports after the single-port devices.
    for (id, part) in &circuit.parts {
        if part.kind != TRANSFORMER_KIND {
            continue;
        }
        let [p, n, p2, n2] = TRANSFORMER_PINS.map(|pin| pin_node(id.as_str(), pin));
        let ratio = part.parameters[TURNS_RATIO]
            .as_f64()
            .expect("validated ratio");
        for (pin, a, b) in [("p1/n1", p, n), ("p2/n2", p2, n2)] {
            if let Some(source) = devices.iter().find(|d| {
                matches!(d.kind, Kind::Dc(_) | Kind::Sine(..))
                    && d.series_resistance == 0.0
                    && ((d.p, d.n) == (a, b) || (d.p, d.n) == (b, a))
            }) {
                return Err(Error::invalid(
                    id,
                    format!(
                        "{} {pin}: ideal voltage source {} is directly in parallel",
                        id, source.id
                    ),
                ));
            }
        }
        let branch = size;
        size += 2;
        devices.push(Device {
            id,
            kind: Kind::IdealTransformer { p2, n2, ratio },
            p,
            n,
            branch: Some(branch),
            winding_history: None,
            record: Record::default(),
            series_resistance: 0.0,
            driven: false,
            conducting: false,
        });
    }
    Ok((devices, size, clocks))
}

/// Follow unbranched series resistors and ideal ammeters on either side of a
/// capacitor, then look for a voltage source across the resulting node pair.
fn source_paths(devices: &[Device<'_>], step: f64) -> Vec<Warning> {
    let mut attached = BTreeMap::<Node, Vec<usize>>::new();
    let mut sources = BTreeMap::<(Node, Node), Vec<usize>>::new();
    for (index, device) in devices.iter().enumerate() {
        if matches!(device.kind, Kind::Voltmeter) {
            continue;
        }
        attached.entry(device.p).or_default().push(index);
        attached.entry(device.n).or_default().push(index);
        if let Some((p, n, _)) = device.transformer() {
            attached.entry(p).or_default().push(index);
            attached.entry(n).or_default().push(index);
        }
        if matches!(device.kind, Kind::Dc(_) | Kind::Sine(..)) {
            let pair = (device.p.min(device.n), device.p.max(device.n));
            sources.entry(pair).or_default().push(index);
        }
    }
    let mut warnings = Vec::new();
    for index in 0..devices.len() {
        let cap = &devices[index];
        let Some(Storage {
            scale: capacitance, ..
        }) = cap.storage().filter(|s| s.variable == Variable::Voltage)
        else {
            continue;
        };
        let mut resistance = cap.series_resistance;
        let mut path = vec![cap.id];
        let mut trace = |mut node, mut previous| {
            while let [a, b] = attached[&node].as_slice() {
                let next = if *a == previous { *b } else { *a };
                let device = &devices[next];
                match device.kind {
                    Kind::Resistance { ohms, input: None } => resistance += ohms,
                    Kind::Ammeter => {}
                    _ => break,
                }
                path.push(device.id);
                node = if node == device.p { device.n } else { device.p };
                previous = next;
            }
            node
        };
        let p = trace(cap.p, index);
        let n = trace(cap.n, index);
        if p == n {
            continue;
        }
        let Some([source]) = sources.get(&(p.min(n), p.max(n))).map(Vec::as_slice) else {
            continue;
        };
        let source = &devices[*source];
        resistance += source.series_resistance;
        let time_constant = resistance * capacitance;
        if resistance > 0.0 && time_constant < step / 10.0 {
            path.push(source.id);
            warnings.push(Warning {
                code: "inrushTimeStep".into(),
                message: "Inrush current peak depends on the time step".into(),
                part_ids: path.into_iter().map(str::to_owned).collect(),
                time_constant_s: time_constant,
                time_step_s: step,
            });
        }
    }
    warnings
}

fn take_index(size: &mut usize) -> usize {
    let index = *size;
    *size += 1;
    index
}

fn checked_series_resistance(id: &str, part: &Part) -> Result<f64, Error> {
    let definition = part_definition(&part.kind).expect("validated part");
    let Some((key, _)) = definition.series_resistance() else {
        return Ok(0.0);
    };
    let value = part.parameters[key].as_f64().expect("validated parameter");
    if value < 0.0 {
        return Err(Error::invalid(id, format!("{key} must be nonnegative")));
    }
    Ok(value)
}

fn sine_voltage(a: f64, frequency: f64, b: f64, time: f64) -> f64 {
    let phase = std::f64::consts::TAU * time * frequency;
    let sine = a * phase.sin();
    if b == 0.0 {
        sine
    } else {
        sine + b * phase.cos()
    }
}

fn sine_pair(a: f64, frequency: f64, b: f64, time: f64) -> (f64, f64) {
    let phase = std::f64::consts::TAU * time * frequency;
    if b == 0.0 {
        (a * phase.sin(), a * phase.cos())
    } else {
        let (s, c) = (phase.sin(), phase.cos());
        (a * s + b * c, a * c - b * s)
    }
}

fn sine_coefficients(amplitude: f64, degrees: f64) -> (f64, f64) {
    let signed = degrees % 360.0;
    if signed == 0.0 {
        return (amplitude, 0.0);
    }
    let angle = signed.abs();
    let (angle, sine_sign) = if angle > 180.0 {
        (360.0 - angle, -1.0)
    } else {
        (angle, 1.0)
    };
    let (angle, cosine_sign) = if angle > 90.0 {
        (180.0 - angle, -1.0)
    } else {
        (angle, 1.0)
    };
    let (sine, cosine) = if angle == 0.0 {
        (0.0, 1.0)
    } else if angle == 90.0 {
        (1.0, 0.0)
    } else if angle > 45.0 {
        let (s, c) = (90.0 - angle).to_radians().sin_cos();
        (c, s)
    } else {
        angle.to_radians().sin_cos()
    };
    (
        amplitude * (cosine_sign * cosine),
        amplitude * (signed.signum() * sine_sign * sine),
    )
}

fn device_kind(id: &str, part: &Part) -> Result<Kind, Error> {
    let param = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
    let positive = |key| {
        let value = param(key);
        if value > 0.0 {
            Ok(value)
        } else {
            Err(Error::invalid(id, format!("{key} must be positive")))
        }
    };
    Ok(match part.kind.as_str() {
        "resistor" => Kind::Resistance {
            ohms: positive("resistance_ohm")?,
            input: None,
        },
        "capacitor" => Kind::Storage(Storage::new(
            Variable::Voltage,
            positive("capacitance_F")?,
            param("initialVoltage_V"),
        )),
        "inductor" => Kind::Storage(Storage::new(
            Variable::Current,
            positive("inductance_H")?,
            param("initialCurrent_A"),
        )),
        "dc" => Kind::Dc(param("voltage_V")),
        "sine" => {
            let amplitude = param("amplitude_V");
            let frequency = param("frequency_Hz");
            let (a, b) = sine_coefficients(amplitude, param("phase_deg"));
            if (a == 0.0 && b == 0.0) || frequency == 0.0 {
                Kind::Dc(if b == 0.0 { 0.0 } else { b })
            } else {
                Kind::Sine(a, frequency, b)
            }
        }
        "diode" => Kind::Diode,
        "timedSwitch" => {
            let closed = param("initiallyClosed");
            if closed != 0.0 && closed != 1.0 {
                return Err(Error::invalid(id, "initiallyClosed must be 0 or 1"));
            }
            let at = param("switchTime_s");
            if at < 0.0 {
                return Err(Error::invalid(id, "switchTime_s must be nonnegative"));
            }
            Kind::TimedSwitch(TimedSwitch {
                at,
                initially_closed: closed == 1.0,
            })
        }
        "voltmeter" | "voltageProbe" | "voltageSensor" => Kind::Voltmeter,
        "ammeter" | "currentSensor" => Kind::Ammeter,
        kind => {
            return Err(Error::invalid(
                id,
                format!("Unsupported solver device: {kind}"),
            ));
        }
    })
}

fn update_drives(devices: &mut [Device<'_>], clocks: &[Clock<'_>], sample: Sample) -> bool {
    let interior = sample.interior;
    let mut turned_on = false;
    for device in devices.iter_mut() {
        let driven = match device.kind {
            Kind::Nmos(Drive { held: true, .. }) => false,
            Kind::Nmos(Drive { gate, inverted, .. }) => {
                let high = match gate {
                    Gate::Clock(clock) => clocks[clock].is_high(interior),
                    Gate::Digital { clock, b } => {
                        clocks[clock].digital.as_ref().expect("digital PWM").gate(b)
                    }
                    Gate::Comparator { high, .. } => high,
                };
                high != inverted
            }
            Kind::TimedSwitch(switch) => switch.closed(sample.interval_start),
            _ => continue,
        };
        turned_on |= driven && !device.driven;
        device.driven = driven;
        if driven {
            device.conducting = false;
        }
    }
    turned_on
}

fn solve_sample(
    devices: &mut [Device<'_>],
    system: &mut System,
    clocks: &[Clock<'_>],
    sample: Sample,
    phase: audit::Phase,
    audit: &mut Option<audit::Collector>,
) -> Result<(), Error> {
    let mut search = audit::Search::new(audit.as_mut(), phase);
    let turned_on = update_drives(devices, clocks, sample);
    let groups = system.rectifiers.take().unwrap_or_else(|| {
        let groups = rectifiers::groups(devices);
        system.contracted_nodes = groups
            .iter()
            .flat_map(rectifiers::Group::interior_nodes)
            .collect();
        groups
    });
    let result = if groups.is_empty() {
        solve_fixed(
            devices,
            system,
            sample,
            turned_on,
            &groups,
            None,
            &mut search,
        )
        .map(drop)
    } else {
        let mut reduced = rectifiers::reduce(devices, &groups);
        solve_fixed(
            &mut reduced,
            system,
            sample,
            turned_on,
            &groups,
            Some(devices),
            &mut search,
        )
        .map(|series| {
            rectifiers::restore(devices, &reduced, &groups, &mut system.rhs, series.iter());
        })
    };
    system.rectifiers = Some(groups);
    result
}

fn solve_fixed(
    devices: &mut [Device<'_>],
    system: &mut System,
    sample: Sample,
    turned_on: bool,
    rectifiers: &[rectifiers::Group],
    physical: Option<&[Device<'_>]>,
    search: &mut audit::Search<'_>,
) -> Result<right_limit::Series, Error> {
    // Endpoint coordinates belong to one solve, including when the exact
    // search follows a positive trial at the same gate edge.
    system.exact_endpoints.clear();
    system.winding_solution = None;
    if has_transformer(devices) {
        if !turned_on
            && system.prepared.is_none()
            && system.try_reflected_step(devices, sample, None, rectifiers.is_empty(), search)
        {
            return Ok(right_limit::Series::default());
        }
        return mode_search::select(
            devices,
            system,
            sample,
            rectifiers,
            search,
            mode_search::Seed::Current,
            0,
            None,
        );
    }
    search.choices(devices);
    let confirmed = std::mem::take(&mut system.confirmed);
    let seeded = std::mem::take(&mut system.seeded);
    system.exact = false;
    let coupled = cutsets::requires_coordinates(devices, system.rhs.len());
    if coupled
        && system.prepared.as_ref().is_some_and(|p| {
            p.sample == right_limit::Prepared::key(sample)
                && p.labels.iter().copied().eq(devices
                    .iter()
                    .filter(|d| switch_sign(d).is_some())
                    .map(|d| d.conducting))
        })
    {
        return mode_search::select(
            devices,
            system,
            sample,
            rectifiers,
            search,
            mode_search::Seed::Current,
            0,
            None,
        );
    }
    let mut failed_column = 0;
    let mut mna_candidate = false;
    for iteration in 0..=32 {
        search.f64_iteration();
        let coupled = if iteration == 0 {
            coupled
        } else {
            cutsets::requires_coordinates(devices, system.rhs.len())
        };
        let directional = || {
            rectifiers
                .iter()
                .filter(|g| physical.is_some_and(|ds| g.directional(ds)))
        };
        let certify_direction = !coupled
            && sample.time > 0.
            && sample.h == 0.
            && directional().any(|g| g.direction_branch(devices).is_some());
        let bounds = match system.solve_mode(
            devices,
            sample,
            (coupled && sample.h > 0.) || certify_direction,
            system.comparator_trial && rectifiers.is_empty(),
            search,
        ) {
            Ok(bounds) => bounds,
            Err(column) => {
                failed_column = column;
                if turned_on && iteration == 0 && devices.iter().any(|d| d.conducting) {
                    for d in devices.iter_mut() {
                        d.conducting = false;
                    }
                    continue;
                }
                // Singular binary64 rows leave the labels untouched. Seeded or
                // certified by the planner, they are still the first candidate
                // of the exact search.
                mna_candidate =
                    (seeded || system.prepared.is_some() || sample.time > 0.) && iteration == 0;
                break;
            }
        };
        if system.rhs.iter().any(|v| !v.is_finite()) {
            search.outcome(SearchOutcome::NonFiniteSolution);
            return Err(Error::new(
                "simulationFailed",
                format!("Non-finite circuit solution at {} s", sample.time),
            ));
        }
        if devices
            .iter_mut()
            .any(|device| update_switch(device, &system.rhs))
        {
            continue;
        }
        // If the BE state update loses its relative resolution to cancellation,
        // use the existing exact candidate before rounding the new voltage.
        if devices
            .iter()
            .any(|d| d.needs_exact_endpoint(sample, &system.rhs))
        {
            mna_candidate = true;
            break;
        }
        if coupled {
            system.winding_solution = bounds
                .as_deref()
                .and_then(|x| system.recover_strict(devices, rectifiers, sample, x));
            if system.winding_solution.is_none() {
                mna_candidate = true;
                break;
            }
        }
        let ties: Vec<_> = devices
            .iter()
            .enumerate()
            .filter_map(|(index, device)| {
                let sign = switch_sign(device)?;
                let margin = if device.conducting {
                    system.rhs[device.branch()]
                } else {
                    -device.voltage(&system.rhs)
                };
                (sign * margin <= SWITCH_EPSILON).then_some(index)
            })
            .collect();
        search.ties(ties.len());
        let direction_proven = !certify_direction
            || bounds.as_deref().is_some_and(|x| {
                cutsets::bounds::strict(
                    devices,
                    directional().filter_map(|g| g.direction_branch(devices)),
                    x,
                    SWITCH_EPSILON,
                ) && system.unique_step(devices, &[], sample)
            });
        let voltage = system
            .voltage_modes
            .get(devices, system.rhs.len(), sample)
            .is_some();
        let voltage_proven = !voltage
            || bounds.as_ref().is_some_and(|x| {
                cutsets::bounds::strict(
                    devices,
                    rectifiers
                        .iter()
                        .filter_map(|g| g.direction_branch(devices)),
                    x,
                    0.,
                )
            });
        if sample.time != 0.0 && ties.is_empty() && direction_proven && voltage_proven {
            if let Some(row) = system.uncertified_row(search) {
                failed_column = row;
                mna_candidate = true;
                break;
            }
            search.outcome(SearchOutcome::StrictMargins);
            search.accept_f64(devices, sample, system, false);
            return Ok(right_limit::Series::default());
        }
        // Inside the tie band a binary64 sign is only a candidate. Passivity
        // fixes the recorded values; the exact rows of this mode must still
        // admit every tied margin before the positive endpoint is accepted.
        if sample.time != 0.0
            && sample.h > 0.0
            && !voltage
            && system.unique_step(devices, &ties, sample)
            && ties.iter().all(|&index| {
                let dev = &devices[index];
                switch_sign(dev).unwrap()
                    * if dev.conducting {
                        system.rhs[dev.branch()]
                    } else {
                        -dev.voltage(&system.rhs)
                    }
                    >= 0.0
            })
            && ((confirmed && iteration == 0) || {
                search.exact_delegation();
                matches!(
                    right_limit::candidate_at(devices, system, sample, false, None),
                    right_limit::Candidate::Valid { .. }
                )
            })
        {
            if let Some(row) = system.uncertified_row(search) {
                failed_column = row;
                mna_candidate = true;
                break;
            }
            search.outcome(SearchOutcome::UniqueStep);
            search.accept_f64(devices, sample, system, true);
            return Ok(right_limit::Series::default());
        }
        mna_candidate = true;
        break;
    }
    if mna_candidate
        && sample.h > 0.
        && search.is_positive_step()
        && rectifiers.is_empty()
        && !cutsets::requires_coordinates(devices, system.rhs.len())
        && system
            .voltage_modes
            .get(devices, system.rhs.len(), sample)
            .is_none()
    {
        let result = system.tie_cuts.certify(devices, system.rhs.len(), sample);
        let reason = match result {
            Ok(certificate) => {
                let ties = certificate.cuts().len();
                if let Some((values, endpoints)) = certificate.round() {
                    let rows = search
                        .observes_rows()
                        .then(|| audit::ExactRows::instant(devices, values.len(), sample, None));
                    system.prepared = None;
                    system.rhs = values;
                    system.exact_endpoints = endpoints;
                    system.winding_solution = None;
                    system.exact = true;
                    system.sharing.clear();
                    search.accept_tie_cut(devices, sample, rows, &system.rhs, ties);
                    return Ok(right_limit::Series::default());
                }
                audit::TieCut::Unsupported
            }
            Err(reason) => reason,
        };
        search.tie_cut(reason);
    }
    mode_search::select(
        devices,
        system,
        sample,
        rectifiers,
        search,
        if mna_candidate {
            mode_search::Seed::Current
        } else {
            mode_search::Seed::None
        },
        failed_column,
        None,
    )
}

fn voltage_loop_error(devices: &[Device<'_>], ids: &[&str], time: f64) -> Error {
    let members = || devices.iter().filter(|d| ids.contains(&d.id));
    let source_capacitor = members()
        .any(|d| d.storage().is_some_and(|s| s.variable == Variable::Voltage))
        && members().any(|d| matches!(d.kind, Kind::Dc(_) | Kind::Sine(..)));
    let reason = if source_capacitor {
        "Ideal voltage constraint loop (add capacitor ESR or source internal resistance)"
    } else {
        "Ideal voltage constraint loop"
    };
    let mut error = Error::new(
        "singularCircuit",
        format!("{reason} at {time} s: {}", ids.join(", ")),
    );
    error.target_id = Some(ids[0].into());
    if source_capacitor {
        error
    } else {
        error.with_hint(
            "Check the listed connections and add series resistance to break the ideal loop.",
        )
    }
}

fn diagnose_constraint(devices: &[Device<'_>], column: usize, sample: Sample) -> Error {
    if has_transformer(devices) {
        return transformer_error(
            devices,
            sample.time,
            "Singular or inconsistent ideal transformer circuit",
        );
    }
    let time = sample.time;
    let failed_branch = devices.iter().find(|device| device.branch == Some(column));
    let initial_inductor_current = |device: &Device<'_>| device.held_current(sample);
    // For a branch column, look for a second path of ideal voltage constraints.
    // For a node column, find all nodes whose voltages are coupled to it.
    let mut connections = BTreeMap::<Node, Vec<(Node, &str)>>::new();
    for device in devices {
        let connects = if failed_branch.is_some() {
            device.branch != Some(column) && device.ideal_voltage(sample).is_some()
        } else {
            !device.is_open_switch()
                && !initial_inductor_current(device)
                && !matches!(
                    device.kind,
                    Kind::Voltmeter
                        | Kind::Resistance {
                            ohms: f64::INFINITY,
                            ..
                        }
                )
        };
        if !connects {
            continue;
        }
        connections
            .entry(device.p)
            .or_default()
            .push((device.n, device.id));
        connections
            .entry(device.n)
            .or_default()
            .push((device.p, device.id));
    }
    let start = failed_branch.map_or(Some(column), |device| device.p);
    let mut paths = BTreeMap::from([(start, None)]);
    let mut pending = vec![start];
    while let Some(node) = pending.pop() {
        for &(next, id) in connections.get(&node).into_iter().flatten() {
            if let Entry::Vacant(entry) = paths.entry(next) {
                entry.insert(Some((node, id)));
                pending.push(next);
            }
        }
    }

    let report = |reason: &str, target: &str, ids: &[&str]| {
        let mut error = Error::new(
            "singularCircuit",
            format!("{reason} at {time} s: {}", ids.join(", ")),
        );
        error.target_id = Some(target.into());
        error
    };
    if let Some(device) = failed_branch {
        if device.ideal_voltage(sample).is_some() && paths.contains_key(&device.n) {
            let mut ids = vec![device.id];
            let mut node = device.n;
            while let Some((previous, id)) = paths[&node] {
                ids.push(id);
                node = previous;
            }
            return voltage_loop_error(devices, &ids, time);
        }
    } else if !paths.contains_key(&None) {
        let boundary: Vec<_> = devices
            .iter()
            .enumerate()
            .filter(|(_, device)| {
                (device.is_open_switch() || initial_inductor_current(device))
                    && paths.contains_key(&device.p) != paths.contains_key(&device.n)
            })
            .collect();
        let ids: Vec<_> = boundary.iter().map(|(_, device)| device.id).collect();
        let mut inductors = boundary
            .iter()
            .map(|(_, device)| *device)
            .filter(|device| initial_inductor_current(device));
        if let Some(inductor) = inductors.next() {
            return report(
                "Initial inductor current cutset with no voltage-defined return path",
                inductor.id,
                &ids,
            );
        }
        if let Some(id) = ids.first() {
            return report(
                "Floating node or island isolated by open switches",
                id,
                &ids,
            );
        }
        let ids: Vec<_> = devices
            .iter()
            .filter(|device| paths.contains_key(&device.p) || paths.contains_key(&device.n))
            .map(|device| device.id)
            .collect();
        if let Some(id) = ids.first() {
            return report("Floating node or island with no ground reference", id, &ids);
        }
    }

    let mut error = Error::new(
        "simulationFailed",
        format!("Circuit matrix has a zero pivot at {time} s"),
    );
    error.target_id = failed_branch.map(|device| device.id.into());
    error
}

fn has_transformer(devices: &[Device<'_>]) -> bool {
    // Assembly appends all two-ports after the other devices.
    devices.last().is_some_and(|d| d.transformer().is_some())
}

fn transformer_error(devices: &[Device<'_>], time: f64, reason: &str) -> Error {
    let ids: Vec<_> = devices
        .iter()
        .map(|d| {
            if d.transformer().is_some() {
                format!("{} (p1/n1, p2/n2)", d.id)
            } else {
                d.id.to_owned()
            }
        })
        .collect();
    let mut error = Error::new(
        "singularCircuit",
        format!("{reason} at {time} s: {}", ids.join(", ")),
    );
    error.target_id = devices
        .iter()
        .find(|d| d.transformer().is_some())
        .map(|d| d.id.into());
    error
}

fn switch_sign(device: &Device<'_>) -> Option<f64> {
    match device.kind {
        Kind::Diode => Some(1.0),
        Kind::Nmos(_) if !device.driven => Some(-1.0), // Body diode: source to drain.
        _ => None,
    }
}

fn update_switch(device: &mut Device<'_>, x: &[f64]) -> bool {
    let Some(sign) = switch_sign(device) else {
        return false;
    };
    let conducts = if device.conducting {
        sign * x[device.branch()] >= -SWITCH_EPSILON
    } else {
        sign * (node(x, device.p) - node(x, device.n)) > SWITCH_EPSILON
    };
    let changed = conducts != device.conducting;
    device.conducting = conducts;
    changed
}

fn component_root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn node(x: &[f64], index: Node) -> f64 {
    index.map_or(0.0, |index| x[index])
}

struct System {
    comparator_trial: bool,
    trial_modes: reduced::Cache,
    factors: factor::Cache,
    voltage_modes: dependent::Cache,
    tie_cuts: tie_cut::Cache,
    sharing: Vec<right_limit::sharing::Range>,
    exact_endpoints: Vec<(usize, f64)>,
    winding_solution: Option<cutsets::Endpoint>,
    singletons: cutsets::SingletonCuts,
    contracted_nodes: Vec<usize>,
    uniqueness: BTreeMap<Vec<Impedance>, bool>,
    rectifiers: Option<Vec<rectifiers::Group>>,
    /// The planner's exact rows admitted the current mode of the next solve.
    confirmed: bool,
    /// The labels of the next solve are the mode of a short step that just
    /// left its boundary.
    seeded: bool,
    /// Exact candidate that the planner already computed for the next solve.
    prepared: Option<right_limit::Prepared>,
    instant_series: Option<right_limit::Cache>,
    reflected_steps: right_limit::Cache,
    reflected_coordinates: reflected_coordinates::Cache,
    storage_pencil: storage_pencil::Cache,
    remainder_rows: Option<commutation::RemainderRows>,
    /// The last accepted solve took its values from the exact rows.
    exact: bool,
    matrix: Vec<Vec<f64>>,
    rhs: Vec<f64>,
    original_rows: audit::FloatRows,
}

impl System {
    fn try_reflected_step(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        origin: Option<&commutation::Root>,
        allow_storage: bool,
        search: &mut audit::Search<'_>,
    ) -> bool {
        if sample.h <= 0. {
            return false;
        }
        search.choices(devices);
        search.f64_iteration();
        let size = self.rhs.len();
        let reduced = if allow_storage && origin.is_none() && self.storage_pencil.nominal(sample) {
            self.storage_pencil.step(devices, sample, size)
        } else {
            None
        };
        let Some(step) = reduced.or_else(|| {
            self.reflected_coordinates
                .step(devices, sample, size, origin, search)
        }) else {
            return false;
        };
        self.accept_reflected_step(devices, sample, origin, step, search);
        true
    }

    fn accept_reflected_step(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        _origin: Option<&commutation::Root>,
        step: reflected_coordinates::Step,
        search: &mut audit::Search<'_>,
    ) {
        #[cfg(test)]
        right_limit::instant::comparison::check_reflected_step(
            devices,
            self.rhs.len(),
            sample,
            _origin,
            &step,
        );
        self.rhs = step.values;
        self.winding_solution = Some(step.windings);
        self.exact_endpoints = step.storage;
        self.original_rows = step.rows;
        self.sharing.clear();
        self.exact = false;
        search.ties(0);
        search.outcome(SearchOutcome::StrictMargins);
        search.accept_f64(devices, sample, self, false);
    }

    fn solve_mode(
        &mut self,
        devices: &[Device],
        sample: Sample,
        bounded: bool,
        reduced_trial: bool,
        search: &mut audit::Search,
    ) -> Result<Option<Vec<cutsets::bounds::Bound>>, usize> {
        let reduction = self.voltage_modes.get(devices, self.rhs.len(), sample);
        let capture_rows = search.records_rows();
        if bounded || reduction.is_some() {
            if reduction.is_none() {
                search.elimination(sample);
            }
            cutsets::bounds::solve(
                self,
                devices,
                sample,
                reduction.as_deref(),
                false,
                capture_rows,
                search,
            )
            .map(Some)
        } else if reduced_trial
            && !capture_rows
            && sample.h > 0.
            && self
                .trial_modes
                .solve(devices, sample, &mut self.rhs, search)
        {
            Ok(None)
        } else {
            self.clear();
            for d in devices {
                constitutive::assemble_float(self, d, sample);
            }
            if capture_rows {
                self.original_rows.snapshot(&self.matrix, &self.rhs);
            }
            self.factors
                .solve(devices, sample, &mut self.matrix, &mut self.rhs, search)
                .map(|()| None)
        }
    }

    /// The accepted binary64 histories enclose the original event storage to
    /// within one rounding. Require the same strict mode throughout that box.
    fn try_event_step(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        commit_event: Option<&commutation::Root>,
        search: &mut audit::Search<'_>,
    ) -> bool {
        let size = self.rhs.len();
        if sample.h <= 0.0
            || has_transformer(devices)
            || devices.iter().any(|d| matches!(d.kind, Kind::Sine(..)))
            || self.voltage_modes.get(devices, size, sample).is_some()
            || cutsets::requires_coordinates(devices, size)
            || !self
                .rectifiers
                .get_or_insert_with(|| rectifiers::groups(devices))
                .is_empty()
        {
            return false;
        }
        self.exact_endpoints.clear();
        self.winding_solution = None;
        self.exact = false;
        self.sharing.clear();
        search.choices(devices);
        search.f64_iteration();
        search.elimination(sample);
        let Ok(bounds) = cutsets::bounds::solve(
            self,
            devices,
            sample,
            None,
            true,
            search.records_rows(),
            search,
        ) else {
            return false;
        };
        if !cutsets::bounds::strict(devices, std::iter::empty(), &bounds, 0.) {
            return false;
        }
        let enclosed_trial = self.comparator_trial
            && self
                .trial_modes
                .solve(devices, sample, &mut self.rhs, search)
            && self
                .rhs
                .iter()
                .zip(&bounds)
                .all(|(&v, b)| b.lo <= v && v <= b.hi);
        if !enclosed_trial {
            for (v, b) in self.rhs.iter_mut().zip(&bounds) {
                *v = b.value;
            }
        }
        if devices
            .iter()
            .any(|d| d.needs_exact_endpoint(sample, &self.rhs))
            || self.uncertified_row(search).is_some()
        {
            return false;
        }
        if let Some(root) = commit_event {
            let Some(endpoints) =
                cutsets::bounds::remainder_voltages(devices, sample, root, &bounds)
            else {
                return false;
            };
            self.exact_endpoints = endpoints;
        }
        search.ties(0);
        search.outcome(SearchOutcome::StrictMargins);
        search.accept_f64(devices, sample, self, false);
        true
    }

    fn uncertified_row(&self, search: &mut audit::Search) -> Option<usize> {
        if !search.records_rows() {
            return None;
        }
        let row = self.original_rows.uncertified_row(&self.rhs)?;
        search.residual_delegation();
        Some(row)
    }

    fn recover_strict(
        &mut self,
        devices: &[Device],
        groups: &[rectifiers::Group],
        sample: Sample,
        x: &[cutsets::bounds::Bound],
    ) -> Option<cutsets::Endpoint> {
        (cutsets::bounds::strict(
            devices,
            groups.iter().filter_map(|g| g.direction_branch(devices)),
            x,
            0.,
        ) && self.unique_step(devices, &[], sample))
        .then(|| cutsets::recover(devices, x))
        .flatten()
    }
    fn new(size: usize) -> Self {
        Self {
            comparator_trial: false,
            trial_modes: Default::default(),
            factors: Default::default(),
            voltage_modes: Default::default(),
            sharing: Vec::new(),
            exact_endpoints: Vec::new(),
            winding_solution: None,
            singletons: Default::default(),
            contracted_nodes: Vec::new(),
            uniqueness: BTreeMap::new(),
            rectifiers: None,
            confirmed: false,
            seeded: false,
            prepared: None,
            tie_cuts: Default::default(),
            instant_series: None,
            reflected_steps: Default::default(),
            reflected_coordinates: Default::default(),
            storage_pencil: Default::default(),
            remainder_rows: None,
            exact: false,
            matrix: vec![vec![0.0; size]; size],
            rhs: vec![0.0; size],
            original_rows: Default::default(),
        }
    }

    fn with_step(size: usize, step: f64) -> Self {
        Self {
            factors: factor::Cache::with_step(step),
            storage_pencil: storage_pencil::Cache::new(step),
            ..Self::new(size)
        }
    }

    /// Once the stored history is fixed, BE companions have positive
    /// incremental resistance. Passivity fixes their voltage and current
    /// in every solution. With tied diodes removed, every potential must
    /// still be anchored; with them inserted no ideal loop may carry
    /// a free circulation. Both conditions depend only on topology.
    fn unique_step(&mut self, devices: &[Device<'_>], ties: &[usize], sample: Sample) -> bool {
        if has_transformer(devices) {
            return false;
        }
        let key: Vec<_> = devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                if ties.binary_search(&i).is_ok() {
                    Impedance::Tied
                } else {
                    d.step_impedance(sample)
                }
            })
            .collect();
        if let Some(proof) = self.uniqueness.get(&key) {
            return *proof;
        }
        let nodes = devices
            .iter()
            .filter_map(|d| d.branch)
            .min()
            .unwrap_or(self.rhs.len());
        let mut anchors: Vec<_> = (0..=nodes).collect();
        let mut ideal = anchors.clone();
        let mut unique = true;
        for (d, &kind) in devices.iter().zip(&key) {
            let (p, n) = (d.p.unwrap_or(nodes), d.n.unwrap_or(nodes));
            if matches!(kind, Impedance::Positive | Impedance::Ideal) {
                let a = component_root(&mut anchors, p);
                let b = component_root(&mut anchors, n);
                anchors[a] = b;
            }
            if matches!(kind, Impedance::Ideal | Impedance::Tied) {
                let a = component_root(&mut ideal, p);
                let b = component_root(&mut ideal, n);
                if a == b {
                    unique = false;
                    break;
                }
                ideal[a] = b;
            }
        }
        unique &= (0..nodes)
            .all(|i| component_root(&mut anchors, i) == component_root(&mut anchors, nodes));
        self.uniqueness.insert(key, unique);
        unique
    }

    fn clear(&mut self) {
        for row in &mut self.matrix {
            row.fill(0.0);
        }
        self.rhs.fill(0.0);
    }

    fn add(&mut self, row: Node, column: Node, value: f64) {
        if let (Some(row), Some(column)) = (row, column) {
            self.matrix[row][column] += value;
        }
    }
}
