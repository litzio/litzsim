//! Transient modified nodal analysis for the LitzSim circuit document.

mod assemble;
#[cfg(test)]
mod boundary_trace;
mod thread_cpu;
pub use thread_cpu::thread_cycles;
mod constitutive;
mod control;
pub(crate) use control::injection::load_levels;
pub use control::injection::{AcInjection, injection_reference_hz};
pub(crate) use control::injection::{SweepControl, sweep_control};
mod current_jump;
mod digital_pwm;
mod factor;
mod finite_switch;
mod limits;
mod phase_shift_pwm;
mod preview;
mod resonance;
#[cfg(test)]
mod side_tests;

pub use current_jump::{CurrentJump, CurrentJumpSample};
pub use finite_switch::BranchPoint;
pub use finite_switch::end_state::{EndState, simulate_with_end_state};
pub(crate) use finite_switch::{ac, branch_tick};
pub use limits::{BlockLimits, LimitReport, LimitedQuantity};
pub use preview::{SourcePreview, source_preview};

use crate::CLOCK_EPSILON;
use crate::circuit::{Connections, Document, Error, Part, PartKind, Record, RecordQuantity};
pub(crate) use crate::same_clock_time;
use crate::waves::{Channel, Waveform};
use assemble::assemble;
use constitutive::{Storage, Variable};
use control::Control;
use serde::{Deserialize, Serialize};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

type Node = Option<usize>; // Ground has no row or column.
/// Width used to localize comparison and general commutation roots, in seconds.
/// A quarter of the 1 ps event-time budget leaves room for rounding.
pub const ROOT_TIME_TOLERANCE: f64 = 0.25e-12;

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis: Option<StepBasis>,
    pub message: String,
    pub part_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_jump: Option<Box<CurrentJump>>,
    #[serde(rename = "timeConstant_s", skip_serializing_if = "Option::is_none")]
    pub time_constant_s: Option<f64>,
    #[serde(rename = "frequency_Hz", skip_serializing_if = "Option::is_none")]
    pub frequency_hz: Option<f64>,
    #[serde(rename = "recommendedStep_s", skip_serializing_if = "Option::is_none")]
    pub recommended_step_s: Option<f64>,
    #[serde(rename = "timeStep_s")]
    pub time_step_s: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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
    fn checked_limit(
        requested_s: f64,
        limit: Option<(&str, f64, f64)>,
    ) -> Result<Option<(&str, u64, f64)>, Error> {
        let Some((id, upper, frequency)) = limit else {
            return Ok(None);
        };
        if !upper.is_finite() {
            let mut error = Error::invalid(
                "timeStep_s",
                format!("Cannot represent the carrier step limit for {id} at {frequency:e} Hz."),
            );
            error.path = Some("/simulation/timeStep_s".into());
            return Err(error);
        }
        if requested_s <= upper || same_clock_time(requested_s, upper) {
            return Ok(None);
        }
        let divisions = (requested_s / upper).ceil();
        let applied_s = requested_s / divisions;
        // u64::MAX rounds up to 2^64 in f64, so the upper bound is exclusive.
        if (1.0..u64::MAX as f64).contains(&divisions)
            && applied_s > 0.0
            && (applied_s <= upper || same_clock_time(applied_s, upper))
        {
            return Ok(Some((id, divisions as u64, frequency)));
        }
        let mut error = Error::invalid(
            "timeStep_s",
            format!(
                "Cannot subdivide {requested_s:e} s to meet the {upper:e} s carrier limit for {id}. Reduce the requested time step."
            ),
        );
        error.path = Some("/simulation/timeStep_s".into());
        Err(error)
    }

    fn from_control(requested_s: f64, control: Option<&Control<'_>>) -> (Self, u64) {
        let limit = control.and_then(Control::step_limit);
        let divisions = limit.map_or(1, |(_, divisions, _)| divisions);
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
    integration_step_for(document, &connections)
}

pub(crate) fn integration_step_for<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
) -> Result<IntegrationStep, Error> {
    let probes = connections.signal_probes();
    let control = Control::compile(document, connections, &probes)?;
    Ok(
        IntegrationStep::from_control(document.circuit().simulation.time_step()?, control.as_ref())
            .0,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepBasis {
    Switching,
    Resonance,
    Source,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepGuidance {
    pub basis: StepBasis,
    pub part_ids: Vec<String>,
    #[serde(rename = "frequency_Hz")]
    pub frequency_hz: f64,
    #[serde(rename = "recommendedStep_s")]
    pub recommended_step_s: f64,
    #[serde(rename = "timeStep_s")]
    pub time_step_s: f64,
    pub coarse: bool,
    #[serde(rename = "applyStep_s", skip_serializing_if = "Option::is_none")]
    pub apply_step_s: Option<f64>,
}

/// A partially wired circuit must remain inspectable even when control compilation fails.
pub fn step_guidance(document: &Document) -> Option<StepGuidance> {
    let flat = document.flatten().ok()?;
    let document = flat.numeric();
    let connections = document.circuit().connections();
    let probes = connections.signal_probes();
    let control = Control::compile(document, &connections, &probes).ok()?;
    let requested = document.circuit().simulation.time_step().ok()?;
    let (step, _) = IntegrationStep::from_control(requested, control.as_ref());
    let assembly = assemble(document, &connections, &probes, control.as_ref()).ok();
    let devices = assembly.as_ref().map_or(&[][..], |a| a.devices.as_slice());
    let mut guidance = guidance_for_step(document, control.as_ref(), devices, step.applied_s)?;
    if guidance.coarse {
        guidance.apply_step_s = document
            .circuit()
            .simulation
            .step_at_most(guidance.recommended_step_s);
    }
    Some(guidance)
}

fn switching_step(
    document: &Document,
    control: Option<&Control<'_>>,
    step: f64,
) -> Option<StepGuidance> {
    let mut frequency = 0.0;
    let mut ids = Vec::new();
    for (id, hz) in control?.switching_sources(document) {
        if hz > frequency {
            frequency = hz;
            ids.clear();
        }
        if hz == frequency {
            ids.push(id);
        }
    }
    let period = 1.0 / frequency;
    let recommended = 1.0 / (20.0 * frequency);
    if !period.is_finite() || period <= 0.0 || !recommended.is_finite() || recommended <= 0.0 {
        return None;
    }
    Some(StepGuidance {
        basis: StepBasis::Switching,
        part_ids: ids.into_iter().map(str::to_owned).collect(),
        frequency_hz: frequency,
        recommended_step_s: recommended,
        time_step_s: step,
        coarse: step > recommended && !same_clock_time(step, recommended),
        apply_step_s: None,
    })
}

fn guidance_for_step(
    document: &Document,
    control: Option<&Control<'_>>,
    devices: &[Device<'_>],
    step: f64,
) -> Option<StepGuidance> {
    let other = switching_or_resonance(document, control, devices, step);
    let Some(source) = source_warning_step(devices, step) else {
        return other;
    };
    if other
        .as_ref()
        .is_some_and(|g| g.coarse && g.recommended_step_s <= source.recommended_step_s)
    {
        other
    } else {
        Some(source)
    }
}

// Follow electrical connections, including transformer coupling, but not a
// shared ground, voltage measurement or control signal. An off NMOS can
// conduct through its body diode just like a discrete junction.
fn source_warning_step(devices: &[Device<'_>], step: f64) -> Option<StepGuidance> {
    const WARN_STEPS_PER_PERIOD: f64 = 50.0;
    const RECOMMENDED_STEPS_PER_PERIOD: f64 = 100.0;

    let coarse_frequency = |d: &Device<'_>| match d.kind {
        Kind::Sine(_, f, _) if step >= 1.0 / (WARN_STEPS_PER_PERIOD * f.abs()) => Some(f.abs()),
        _ => None,
    };
    if !devices.iter().any(|d| coarse_frequency(d).is_some()) {
        return None;
    }
    let mut parent: Vec<_> = (0..devices.len()).collect();
    let mut at_node = BTreeMap::new();
    for (i, d) in devices.iter().enumerate() {
        if matches!(d.kind, Kind::Voltmeter) {
            continue;
        }
        let (p2, n2, _) = d.transformer().unwrap_or((None, None, 0.0));
        for node in [d.p, d.n, p2, n2].into_iter().flatten() {
            if let Some(j) = at_node.insert(node, i) {
                let root = component_root(&mut parent, j);
                parent[root] = i;
            }
        }
    }
    let junctions: BTreeSet<_> = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| matches!(d.kind, Kind::Diode(_) | Kind::Nmos(_)))
        .map(|(i, _)| component_root(&mut parent, i))
        .collect();
    let mut frequency_hz = 0.0;
    let mut part_ids = Vec::new();
    for (i, d) in devices.iter().enumerate() {
        let Some(hz) = coarse_frequency(d) else {
            continue;
        };
        if !junctions.contains(&component_root(&mut parent, i)) {
            continue;
        }
        if hz > frequency_hz {
            frequency_hz = hz;
            part_ids.clear();
        }
        if hz == frequency_hz {
            part_ids.push(d.id.to_owned());
        }
    }
    let recommended_step_s = 1.0 / (RECOMMENDED_STEPS_PER_PERIOD * frequency_hz);
    (recommended_step_s.is_finite() && recommended_step_s > 0.0).then_some(StepGuidance {
        basis: StepBasis::Source,
        part_ids,
        frequency_hz,
        recommended_step_s,
        time_step_s: step,
        coarse: true,
        apply_step_s: None,
    })
}

fn switching_or_resonance(
    document: &Document,
    control: Option<&Control<'_>>,
    devices: &[Device<'_>],
    step: f64,
) -> Option<StepGuidance> {
    let switching = switching_step(document, control, step);
    let Some((frequency_hz, part_ids)) =
        resonance::fastest(devices, document.circuit().simulation.stop_time_s)
    else {
        return switching;
    };
    let threshold = 1.0 / (20.0 * frequency_hz);
    let recommended_step_s = threshold / 2.0;
    if !recommended_step_s.is_finite() || recommended_step_s <= 0.0 {
        return switching;
    }
    let coarse = step > threshold && !same_clock_time(step, threshold);
    // Compare recommendations only for triggered warnings. In particular,
    // T/40 < step <= T/20 does not trigger a resonance warning.
    if let Some(ref other) = switching {
        if other.coarse && (!coarse || other.recommended_step_s <= recommended_step_s)
            || !coarse && other.frequency_hz >= frequency_hz
        {
            return switching;
        }
    } else if !coarse && control.is_some_and(|c| c.switching_sources(document).next().is_some()) {
        // An unrepresentable switching period must not produce a safe-looking limit.
        return None;
    }
    Some(StepGuidance {
        basis: StepBasis::Resonance,
        part_ids,
        frequency_hz,
        recommended_step_s,
        time_step_s: step,
        coarse,
        apply_step_s: None,
    })
}

fn coarse_step_warning(
    document: &Document,
    control: Option<&Control<'_>>,
    devices: &[Device<'_>],
    step: f64,
) -> Option<Warning> {
    let guidance = guidance_for_step(document, control, devices, step).filter(|g| g.coarse)?;
    let frequency = guidance.frequency_hz;
    let recommended = guidance.recommended_step_s;
    let basis = match guidance.basis {
        StepBasis::Switching => "switching",
        StepBasis::Resonance => "resonance",
        StepBasis::Source => "source",
    };
    Some(Warning {
        code: "coarseTimeStep".into(),
        basis: Some(guidance.basis),
        message: format!(
            "Time step {step:.4e} s exceeds the recommended {recommended:.4e} s at {frequency} Hz ({basis}). Check convergence with a smaller step."
        ),
        part_ids: guidance.part_ids,
        current_jump: None,
        time_constant_s: None,
        frequency_hz: Some(frequency),
        recommended_step_s: Some(recommended),
        time_step_s: step,
    })
}

/// Inspect charging paths, switching, resonance and source periods before a background run.
pub fn warnings(document: &Document) -> Vec<Warning> {
    let document = document.numeric();
    let connections = document.circuit().connections();
    let probes = connections.signal_probes();
    let result = Control::compile(document, &connections, &probes).and_then(|control| {
        let step = IntegrationStep::from_control(
            document.circuit().simulation.time_step()?,
            control.as_ref(),
        )
        .0;
        let assembled = assemble(document, &connections, &probes, control.as_ref())?;
        let mut warnings = source_paths(&assembled.devices, assembled.size, step.applied_s);
        warnings.extend(coarse_step_warning(
            document,
            control.as_ref(),
            &assembled.devices,
            step.applied_s,
        ));
        Ok(warnings)
    });
    result.unwrap_or_default() // The worker reports invalid circuits through the normal error path.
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
    simulate_with_injections(document, &[], should_stop)
}

/// Run with zero or one AC injection. The circuit and its recording settings stay unchanged.
pub fn simulate_with_injections(
    document: &Document,
    injections: &[AcInjection<'_>],
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep), Error> {
    simulate_with_command(document, injections, None, should_stop)
}

/// Observe only the selected consumer during a direct-injection sweep.
pub struct CommandTrace<'a> {
    pub(crate) pin: &'a str,
    pub(crate) inner_pi: Option<&'a str>,
    pub(crate) start: f64,
    pub(crate) samples: Vec<(f64, f64)>,
}

impl CommandTrace<'_> {
    fn record(&mut self, time: f64, value: f64) {
        // Only the last pre-window hold contributes to the measurement.
        if time <= self.start {
            self.samples.clear();
        }
        self.samples.push((time, value));
    }
}

pub fn simulate_with_command(
    document: &Document,
    injections: &[AcInjection<'_>],
    command: Option<&mut CommandTrace<'_>>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep), Error> {
    simulate_with_limits(document, injections, command, &mut None, should_stop)
}

/// Also report which blocks were cut at a limit. The report is filled when the
/// run completes and when `should_stop` cancels it, but not when it fails.
pub fn simulate_with_limits(
    document: &Document,
    injections: &[AcInjection<'_>],
    command: Option<&mut CommandTrace<'_>>,
    limits: &mut Option<LimitReport>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep), Error> {
    let flat = document.flatten()?;
    let document = flat.numeric();
    let request = match injections {
        [] => None,
        &[request] => {
            control::injection::require_block(document, request.block_id)?;
            Some(request)
        }
        [first, second, ..] => {
            return Err(control::injection::problem(
                first.block_id,
                "invalidInjection",
                format!("only one injection allowed, also got {}", second.block_id),
            ));
        }
    };
    finite_switch::simulate(document, request, command, limits, should_stop)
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

/// Run a digital PWM's load, gate and dead-time events after the control
/// graph's SOC and ISR at this boundary.
fn advance_digital(
    clock: &mut Clock<'_>,
    control: &mut Control<'_>,
    time: f64,
) -> Result<(), Error> {
    let digital = clock.digital.as_mut().expect("digital PWM");
    digital.advance(clock.id, time, control.shadow(clock.output))?;
    control.set_digital_outputs(clock.output, digital.outputs());
    Ok(())
}

fn read_for_devices<'a>(
    devices: &'a [Device<'_>],
    x: &'a [f64],
) -> impl Fn(usize, RecordQuantity) -> f64 + 'a {
    move |index, quantity| devices[index].signal(quantity, x)
}

#[derive(Clone)]
struct ComparatorEdge {
    output: usize,
    high: bool,
    difference: f64,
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
            ..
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

fn release_held_gates(devices: &mut [Device<'_>]) {
    for device in devices {
        if let Kind::Nmos(Drive { held, .. }) = &mut device.kind {
            *held = false;
        }
    }
}

/// Set each variable resistor from its command and report the device index
/// of each one whose resistance changed.
fn update_resistances(
    devices: &mut [Device<'_>],
    resistors: &[(usize, usize)],
    control: &Control<'_>,
    time: f64,
    known_only: bool,
    mut changed: impl FnMut(usize),
) -> Result<(), Error> {
    for &(index, input) in resistors {
        if known_only && !control.initially_known(input) {
            continue;
        }
        let device = &mut devices[index];
        let Kind::Resistance { ohms, .. } = &mut device.kind else {
            unreachable!("variable resistor");
        };
        let next = control.resistance(device.id, input, time)?;
        if next != *ohms {
            changed(index);
        }
        *ohms = next;
    }
    Ok(())
}

fn sensor_device_count(devices: &[Device<'_>]) -> usize {
    devices.partition_point(|d| d.transformer().is_none())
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
        if part.kind() == PartKind::DigitalPwm {
            let settings = crate::circuit::timing::DigitalSettings::read(id, part)?;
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
        let sampled = part.kind() == PartKind::DutyPwm;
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
    Resistance {
        ohms: f64,
        input: Option<usize>,
    },
    Storage(Storage),
    DcCurrent(f64),
    Dc(f64),
    SignalSource {
        input: usize,
        gain: f64,
        voltage: bool,
        ramp: CommandRamp,
    },
    // Binary64 coefficients A and B on a common sine/cosine clock.
    Sine(f64, f64, f64),
    Diode(f64),
    Nmos(Drive),
    TimedSwitch(TimedSwitch),
    Voltmeter,
    Ammeter,
    IdealTransformer {
        p2: Node,
        n2: Node,
        ratio: f64,
    },
}

/// The part of a signal source command change not yet applied. A sampled
/// command reaches the circuit linearly by the end of its control interval,
/// so a new controller value does not step the source.
#[derive(Clone, Copy, Default)]
struct CommandRamp {
    remaining: f64,
    start: f64,
    end: f64,
}

impl CommandRamp {
    fn at(self, time: f64) -> f64 {
        if self.remaining == 0.0 || time >= self.end || same_clock_time(time, self.end) {
            0.0
        } else {
            self.remaining * ((self.end - time) / (self.end - self.start)).min(1.0)
        }
    }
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
    /// Branch of the separate source-to-drain diode device of a body diode
    /// with a forward voltage. This device is then the channel alone.
    body: Option<usize>,
}

#[derive(Clone)]
struct Device<'a> {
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

    /// Branch of the separate diode device of this NMOS.
    fn body_diode(&self) -> Option<usize> {
        match self.kind {
            Kind::Nmos(Drive { body, .. }) => body,
            _ => None,
        }
    }

    fn is_open_switch(&self) -> bool {
        matches!(
            self.kind,
            Kind::Diode(_) | Kind::Nmos(_) | Kind::TimedSwitch(_)
        ) && !self.driven
            && !self.conducting
    }

    // A wire-equivalent equation in this mode. A storage state or a
    // time-varying source merely passing through zero is not a short.
    fn is_ideal_short(&self) -> bool {
        match self.kind {
            Kind::Ammeter => true,
            Kind::Diode(_) | Kind::Nmos(_) | Kind::TimedSwitch(_) => !self.is_open_switch(),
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
            (RecordQuantity::Current, Kind::DcCurrent(i)) => *i,
            (RecordQuantity::Current, Kind::Resistance { ohms, .. }) => self.voltage(x) / ohms,
            (RecordQuantity::Current, _) => {
                let current = x[self.branch()];
                // The diode device counts its current from source to drain.
                self.body_diode().map_or(current, |body| current - x[body])
            }
            (RecordQuantity::Output, _) => unreachable!("control output is evaluated separately"),
        }
    }
}

fn check_channel_names(wave: &Waveform, has_signal_probes: bool) -> Result<(), Error> {
    if has_signal_probes {
        unique_channel_names(wave.channels().iter().map(|c| c.name.as_str()))?;
    }
    Ok(())
}

fn unique_channel_names<'a>(channels: impl IntoIterator<Item = &'a str>) -> Result<(), Error> {
    let mut names = BTreeSet::new();
    for name in channels {
        if !names.insert(name) {
            return Err(Error::invalid(
                name,
                format!("Signal probe {name} conflicts with an existing waveform channel"),
            ));
        }
    }
    Ok(())
}

/// Check the original, flattened recording before a sweep can hide a
/// collision by dropping one of the two signals. No time steps are needed.
pub(crate) fn validate_sweep_channels<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
    additional: BTreeSet<String>,
) -> Result<(), Error> {
    let probes = connections.signal_probes();
    if probes.is_empty() {
        return Ok(());
    }
    validate_recording(document, connections, &probes, additional)
}

/// A prepared step must also compile without probes. A sweep recording
/// only checks for probe collisions, and can still be an incomplete circuit.
pub(crate) fn validate_step_copy(document: &Document) -> Result<(), Error> {
    let nets = document.circuit().connections();
    validate_recording(document, &nets, &nets.signal_probes(), BTreeSet::new())
}

fn validate_recording<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
    probes: &BTreeMap<&'a str, &'a str>,
    additional: BTreeSet<String>,
) -> Result<(), Error> {
    let control = Control::compile(document, connections, probes)?;
    if probes.is_empty() {
        return Ok(());
    }
    let assembly = assemble(document, connections, probes, control.as_ref())?;
    let mut names = vec!["time".to_owned()];
    for device in assembly.devices {
        for quantity in [RecordQuantity::Voltage, RecordQuantity::Current] {
            if device.record.enabled(quantity) {
                names.push(Channel::part_name(device.id, quantity.unit()));
            }
        }
    }
    names.extend(control.iter().flat_map(Control::channels).map(|c| c.name));
    names.extend(additional);
    unique_channel_names(names.iter().map(String::as_str))
}

/// Reject ground-referenced probes before a background run is admitted.
pub fn validate_probe_reference(document: &Document) -> Result<(), Error> {
    let document = document.numeric();
    check_probe_reference(document, &document.circuit().connections().signal_probes())
}

fn check_probe_reference(
    document: &Document,
    signal_probes: &BTreeMap<&str, &str>,
) -> Result<(), Error> {
    let parts = &document.circuit().parts;
    if !parts.values().any(|part| part.kind() == PartKind::Ground)
        && let Some((id, _)) = parts.iter().find(|(id, part)| {
            part.kind() == PartKind::VoltageProbe && !signal_probes.contains_key(id.as_str())
        })
    {
        return Err(Error::invalid(
            id,
            format!("Voltage probe {id} requires a reference ground"),
        ));
    }
    Ok(())
}

/// Follow unbranched series resistors and ideal ammeters on either side of a
/// capacitor, then look for a voltage source across the resulting node pair.
fn source_paths(devices: &[Device<'_>], size: usize, step: f64) -> Vec<Warning> {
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
        if matches!(
            device.kind,
            Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { voltage: true, .. }
        ) {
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
                basis: None,
                message: "Inrush current peak depends on the time step".into(),
                part_ids: path.into_iter().map(str::to_owned).collect(),
                current_jump: None,
                time_constant_s: Some(time_constant),
                frequency_hz: None,
                recommended_step_s: None,
                time_step_s: step,
            });
        }
    }
    warnings.extend(finite_switch::inrush_warning(
        devices, size, &attached, &sources, step,
    ));
    warnings
}

fn checked_series_resistance(id: &str, part: &Part) -> Result<f64, Error> {
    let definition = part.kind().definition();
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
    use PartKind::*;
    Ok(match part.kind() {
        Resistor => Kind::Resistance {
            ohms: positive("resistance_ohm")?,
            input: None,
        },
        Capacitor => Kind::Storage(Storage::new(
            Variable::Voltage,
            positive("capacitance_F")?,
            param("initialVoltage_V"),
        )),
        Inductor => Kind::Storage(Storage::new(
            Variable::Current,
            positive("inductance_H")?,
            param("initialCurrent_A"),
        )),
        DcCurrent => Kind::DcCurrent(param("current_A")),
        Dc => Kind::Dc(param("voltage_V")),
        Sine => {
            let amplitude = param("amplitude_V");
            let frequency = param("frequency_Hz");
            let (a, b) = sine_coefficients(amplitude, param("phase_deg"));
            if (a == 0.0 && b == 0.0) || frequency == 0.0 {
                Kind::Dc(if b == 0.0 { 0.0 } else { b })
            } else {
                Kind::Sine(a, frequency, b)
            }
        }
        Diode => Kind::Diode(param("forwardVoltage_V")),
        TimedSwitch => {
            let closed = param("initiallyClosed");
            if closed != 0.0 && closed != 1.0 {
                return Err(Error::invalid(id, "initiallyClosed must be 0 or 1"));
            }
            let at = param("switchTime_s");
            if at < 0.0 {
                return Err(Error::invalid(id, "switchTime_s must be nonnegative"));
            }
            Kind::TimedSwitch(self::TimedSwitch {
                at,
                initially_closed: closed == 1.0,
            })
        }
        Voltmeter | VoltageProbe | VoltageSensor => Kind::Voltmeter,
        Ammeter | CurrentSensor => Kind::Ammeter,
        SignalVoltage | SignalCurrent | VariableResistor | IdealTransformer | Ground | Nmos
        | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Label | Constant
        | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc
        | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi
        | MathFunction | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
        | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort
        | OutputPort | Subcircuit => {
            return Err(Error::invalid(
                id,
                format!("Unsupported solver device: {}", part.kind().as_str()),
            ));
        }
    })
}

fn update_drives(
    devices: &mut [Device<'_>],
    clocks: &[Clock<'_>],
    sample: Sample,
    mut changed: impl FnMut(usize),
) {
    let interior = sample.interior;
    for (index, device) in devices.iter_mut().enumerate() {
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
        if driven != device.driven {
            changed(index);
        }
        device.driven = driven;
        if driven {
            device.conducting = false;
        }
    }
}

/// One part can hold more than one device. Name each part once.
fn singular_circuit(reason: &str, time: f64, ids: &[impl AsRef<str>]) -> Error {
    let mut seen = BTreeSet::new();
    let parts: Vec<_> = ids
        .iter()
        .map(AsRef::as_ref)
        .filter(|id| seen.insert(*id))
        .collect();
    Error::new(
        "singularCircuit",
        format!("{reason} at {time} s: {}", parts.join(", ")),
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
    let mut error = singular_circuit(reason, time, ids).with_reason("idealVoltageLoop");
    error.related_ids = ids.iter().map(|id| (*id).to_owned()).collect();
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
                && !matches!(device.kind, Kind::DcCurrent(_))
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
        let mut error = singular_circuit(reason, time, ids);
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
                (matches!(device.kind, Kind::DcCurrent(_))
                    || device.is_open_switch()
                    || initial_inductor_current(device))
                    && paths.contains_key(&device.p) != paths.contains_key(&device.n)
            })
            .collect();
        let ids: Vec<_> = boundary.iter().map(|(_, device)| device.id).collect();
        if let Some((_, source)) = boundary
            .iter()
            .find(|(_, d)| matches!(d.kind, Kind::DcCurrent(_)))
        {
            return report(
                "DC current source cutset with no voltage-defined return path",
                source.id,
                &ids,
            );
        }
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
    let mut error = singular_circuit(reason, time, &ids);
    error.target_id = devices
        .iter()
        .find(|d| d.transformer().is_some())
        .map(|d| d.id.into());
    error
}

/// Forward direction and threshold of a passive junction.
fn passive_junction(device: &Device<'_>) -> Option<(f64, f64)> {
    match device.kind {
        Kind::Diode(vf) => Some((1.0, vf)),
        // Body diode without a forward voltage: source to drain.
        Kind::Nmos(Drive { body: None, .. }) if !device.driven => Some((-1.0, 0.0)),
        _ => None,
    }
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
