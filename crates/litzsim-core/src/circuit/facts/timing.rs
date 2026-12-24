//! Static timing of a numeric circuit. Sample updates and switching rates
//! are separate: a carrier can limit a sweep without clocking its consumers.
use crate::circuit::PartKind;
use crate::circuit::{Connections, Document, Error, Part, PinKind, SampleTiming};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

// With no local timing, Pass and Explicit forward input clocks. Inherit
// also uses the input clock for its own update. Samplers break dependencies.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClockRole {
    Pass,
    Inherit,
    Explicit,
    Sampler,
    DigitalPwm,
    CommandLatch,
    Stop,
}

fn clock_role(part: &Part) -> ClockRole {
    use PartKind::*;
    match part.kind.known() {
        Some(Pi | Integrator) => ClockRole::Inherit,
        Some(Step | Ramp) => ClockRole::Explicit,
        Some(Sampler) => ClockRole::Sampler,
        Some(DigitalPwm) => ClockRole::DigitalPwm,
        Some(DutyPwm | PhaseShiftPwm) => ClockRole::CommandLatch,
        Some(Pwm | Comparator | TransferFunction) => ClockRole::Stop,
        Some(
            Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor | Inductor
            | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Carrier
            | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant
            | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
            | DqToAlphaBeta | Gain | Limiter | MathFunction | AcInjection | Not | And | Or | Xor
            | Sin | Cos | Port | InputPort | OutputPort | Subcircuit,
        )
        | None => ClockRole::Pass,
    }
}

pub(in crate::circuit) fn supports_sample_clock(part: &Part) -> bool {
    matches!(clock_role(part), ClockRole::Inherit | ClockRole::Explicit)
}

pub(in crate::circuit) fn latches_command(part: &Part) -> bool {
    matches!(
        clock_role(part),
        ClockRole::CommandLatch | ClockRole::DigitalPwm
    )
}

fn inherits_clock(part: &Part) -> bool {
    clock_role(part) == ClockRole::Inherit
}

fn local_timing(id: &str, part: &Part) -> Result<Option<SampleTiming>, Error> {
    if clock_role(part) == ClockRole::DigitalPwm {
        // The shadow duty is written at ISR completion, independently of shadow load.
        Ok(Some(SampleTiming::PwmIsr { pwm: id.to_owned() }))
    } else {
        part.sample_timing(id)
    }
}

/// Signal clocks propagate through combinational blocks. Samplers and explicit
/// clocks replace them. PWM, comparator and continuous transfer function
/// outputs carry no sample clock.
pub(crate) fn resolve_timing(
    index: usize,
    id: &str,
    part: &Part,
    inputs: &[usize],
    timings: &mut [Vec<SampleTiming>],
) -> Result<Option<SampleTiming>, Error> {
    if let Some(timing) = local_timing(id, part)? {
        // Digital PWM gates carry no sample clock.
        if clock_role(part) != ClockRole::DigitalPwm {
            timings[index].push(timing.clone());
        }
        return Ok(Some(timing));
    }
    if matches!(clock_role(part), ClockRole::Stop | ClockRole::CommandLatch) {
        return Ok(None);
    }
    let mut inherited = Vec::new();
    for driver in inputs.iter().filter_map(|&driver| timings.get(driver)) {
        for timing in driver {
            if !inherited.contains(timing) {
                inherited.push(timing.clone());
            }
        }
    }
    let timing = if inherits_clock(part) {
        match inherited.as_slice() {
            [] => Ok(None),
            [timing] => Ok(Some(timing.clone())),
            _ => Err(Error::invalid(
                id,
                format!(
                    "Conflicting input clocks: {}; set sampleClock on this block",
                    describe_clocks(&inherited),
                ),
            )),
        }
    } else {
        Ok(None)
    };
    timings[index] = inherited;
    timing
}

fn describe_clocks(clocks: &[SampleTiming]) -> String {
    clocks
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" / ")
}

#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(crate) enum Update {
    Continuous,
    Sampled {
        clock: SampleTiming,
        description: String,
    },
    Conflict {
        clocks: Vec<SampleTiming>,
        description: String,
    },
}

/// Local sampling only. Use switching_rate for PWM latches and carriers.
/// A cycle can leave a branch unresolved (None) even on a numeric sheet.
pub(crate) fn sample_update<'a>(
    doc: &'a Document,
    connections: &Connections<'a>,
    id: &str,
) -> Result<Option<Update>, Error> {
    let part = &doc.circuit().parts[id];
    if inherits_clock(part) && !part.parameters.contains_key("sampleClock") {
        return Ok(inherited_clocks(doc, connections)?.remove(id));
    }
    Ok(Some(match local_timing(id, part)? {
        Some(clock) => Update::sampled(clock),
        None => Update::Continuous,
    }))
}

impl Update {
    fn sampled(clock: SampleTiming) -> Self {
        Self::Sampled {
            description: clock.to_string(),
            clock,
        }
    }
}

/// Best-effort inspection of an editable sheet. Open inputs contribute no
/// clock. Cyclic branches are left unresolved while other branches can be read.
pub(crate) fn inherited_clocks<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
) -> Result<BTreeMap<&'a str, Update>, Error> {
    if !document
        .control_parts()
        .any(|(_, part)| inherits_clock(part) && !part.parameters.contains_key("sampleClock"))
    {
        return Ok(BTreeMap::new());
    }
    match document.flatten_for_layout()? {
        std::borrow::Cow::Borrowed(_) => inherited_clocks_on_sheet(document, connections),
        std::borrow::Cow::Owned(flat) => {
            let connections = flat.circuit().connections();
            let clocks = inherited_clocks_on_sheet(&flat, &connections)?;
            let visible = &document.circuit().parts;
            Ok(clocks
                .into_iter()
                .filter_map(|(id, clock)| {
                    visible
                        .get_key_value(id)
                        .map(|(id, _)| (id.as_str(), clock))
                })
                .collect())
        }
    }
}

fn inherited_clocks_on_sheet<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
) -> Result<BTreeMap<&'a str, Update>, Error> {
    let parts: Vec<_> = document.control_parts().collect();
    let indices: BTreeMap<_, _> = parts
        .iter()
        .enumerate()
        .map(|(index, (id, _))| (*id, index))
        .collect();
    let inputs: Vec<Vec<_>> = parts
        .iter()
        .map(|&(id, part)| {
            part.pins()
                .into_iter()
                .filter(|(_, _, kind)| *kind == PinKind::SignalInput)
                .filter_map(|(pin, _, _)| {
                    let output = connections.driver(&format!("{id}.{pin}"))?;
                    let (source, _) = output.split_once('.')?;
                    indices.get(source).copied()
                })
                .collect()
        })
        .collect();
    let graph: Vec<_> = parts
        .iter()
        .zip(&inputs)
        .map(|(&(id, part), inputs)| (id, immediate_inputs(part, inputs)))
        .collect();
    let mut timings = vec![Vec::new(); parts.len()];
    let mut result = BTreeMap::new();
    for index in evaluation_order(&graph, false)? {
        let (id, part) = parts[index];
        let timing = resolve_timing(index, id, part, &inputs[index], &mut timings);
        if !inherits_clock(part) || part.parameters.contains_key("sampleClock") {
            continue;
        }
        let inherited = match timing {
            Ok(Some(clock)) => Update::sampled(clock),
            Ok(None) => Update::Continuous,
            Err(_) => Update::Conflict {
                clocks: timings[index].clone(),
                description: describe_clocks(&timings[index]),
            },
        };
        result.insert(id, inherited);
    }
    Ok(result)
}

pub(crate) fn immediate_inputs<'a>(part: &Part, inputs: &'a [usize]) -> &'a [usize] {
    if clock_role(part) == ClockRole::Sampler {
        &[]
    } else {
        inputs
    }
}

/// The compiler needs a complete order. An editable sheet can still show
/// clocks on branches independent of an unresolved cycle.
pub(crate) fn evaluation_order(
    graph: &[(&str, &[usize])],
    require_acyclic: bool,
) -> Result<Vec<usize>, Error> {
    let mut remaining: Vec<_> = graph.iter().map(|(_, inputs)| inputs.len()).collect();
    let mut consumers = vec![Vec::new(); graph.len()];
    let mut ready = VecDeque::new();
    for (index, &(_, inputs)) in graph.iter().enumerate() {
        if inputs.is_empty() {
            ready.push_back(index);
        }
        for &driver in inputs {
            consumers[driver].push(index);
        }
    }
    let mut order = Vec::with_capacity(graph.len());
    while let Some(index) = ready.pop_front() {
        order.push(index);
        for &consumer in &consumers[index] {
            remaining[consumer] -= 1;
            if remaining[consumer] == 0 {
                ready.push_back(consumer);
            }
        }
    }
    if require_acyclic && let Some(mut index) = remaining.iter().position(|&count| count > 0) {
        // Walk the remaining dependencies until a block repeats. Report the
        // cycle itself even when the first blocked node is downstream of it.
        let mut path = Vec::new();
        let mut seen = BTreeMap::new();
        loop {
            if let Some(start) = seen.insert(index, path.len()) {
                let ids: Vec<_> = path[start..].iter().map(|&i: &usize| graph[i].0).collect();
                return Err(Error::invalid(
                    graph[index].0,
                    format!("Algebraic loop: {}", ids.join(", ")),
                ));
            }
            path.push(index);
            index = *graph[index]
                .1
                .iter()
                .find(|&&driver| remaining[driver] > 0)
                .expect("unresolved dependency");
        }
    }
    Ok(order)
}

fn fixed_frequency(part: &Part) -> f64 {
    part.parameters["frequency_Hz"]
        .as_f64()
        .expect("validated parameter")
}

// Step and tuning select a fixed driver and keep their own grid and phase checks.
pub(crate) fn fixed_period(part: &Part) -> f64 {
    Rate::Fixed(fixed_frequency(part)).longest_period()
}

/// Switching frequency, or the lower bound when a new period is latched
/// from the frequency command each cycle.
pub(crate) enum Rate {
    Fixed(f64),
    Variable { min_hz: f64 },
}

impl Rate {
    pub(crate) fn longest_period(self) -> f64 {
        1.0 / match self {
            Self::Fixed(hz) => hz,
            Self::Variable { min_hz } => min_hz,
        }
    }
}

pub(crate) fn switching_rate(id: &str, part: &Part) -> Result<Option<Rate>, Error> {
    use PartKind::*;
    Ok(match part.kind() {
        Pwm | DutyPwm | DigitalPwm | Carrier => Some(Rate::Fixed(pwm_frequency(id, part)?)),
        PhaseShiftPwm => {
            let params = &part.parameters;
            let min_hz = params["minFrequency_Hz"].as_f64().unwrap();
            Some(if params["maxFrequency_Hz"].as_f64() == Some(min_hz) {
                Rate::Fixed(min_hz)
            } else {
                Rate::Variable { min_hz }
            })
        }
        Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor | Inductor
        | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Comparator
        | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant
        | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc
        | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi
        | MathFunction | TransferFunction | AcInjection | Not | And | Or | Xor | Sin | Cos
        | Port | InputPort | OutputPort | Subcircuit => None,
    })
}

impl SampleTiming {
    /// Keep the original Hz value for comparisons at the injection boundary.
    pub(crate) fn frequency(&self, doc: &Document) -> Result<f64, Error> {
        match self {
            Self::Fixed { frequency_hz, .. } => Ok(*frequency_hz),
            _ => {
                let pwm = self.pwm().unwrap();
                pwm_frequency(pwm, clock_part(doc, pwm)?)
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DigitalSettings {
    pub(crate) frequency: f64,
    /// SOC position in the period: 0 for ZERO, 1/2 for PRD.
    soc_position: f64,
    pub(crate) isr_delay: f64,
    pub(crate) load_zero: bool,
    pub(crate) load_prd: bool,
    pub(crate) dead_time: f64,
    pub(crate) initial_duty: f64,
}

impl DigitalSettings {
    pub(crate) fn soc_time(self, period: u64) -> f64 {
        TickClock::digital(self, false).time(period)
    }

    pub(crate) fn isr_time(self, period: u64) -> f64 {
        TickClock::digital(self, true).time(period)
    }

    pub(crate) fn read(id: &str, part: &Part) -> Result<Self, Error> {
        let number = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
        let text = |key: &str| part.parameters[key].as_str().expect("validated parameter");
        let frequency = pwm_frequency(id, part)?;
        let period = 1.0 / frequency;
        let isr_delay = number("isrDelay_s");
        if !(0.0..period).contains(&isr_delay) {
            return Err(Error::invalid(
                id,
                format!("isrDelay_s must be in [0, {period} s), got {isr_delay} s"),
            ));
        }
        let dead_time = number("deadTime_s");
        if !(0.0..period / 2.0).contains(&dead_time) {
            return Err(Error::invalid(
                id,
                format!(
                    "deadTime_s must be in [0, {} s), got {dead_time} s",
                    period / 2.0
                ),
            ));
        }
        let initial_duty = number("initialDuty");
        if !(0.0..=1.0).contains(&initial_duty) {
            return Err(Error::invalid(id, "initialDuty must be in [0, 1]"));
        }
        let load = text("shadowLoad");
        Ok(Self {
            frequency,
            soc_position: if text("socEvent") == "prd" { 0.5 } else { 0.0 },
            isr_delay,
            load_zero: load != "prd",
            load_prd: load != "zero",
            dead_time,
            initial_duty,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TickClock {
    period: f64,
    frequency: Option<f64>,
    pub(crate) position: f64,
    /// A delay after each PWM tick, as for a digital PWM's ISR.
    delay: f64,
}

impl TickClock {
    pub(crate) fn fixed(period: f64, position: f64) -> Self {
        Self {
            period,
            frequency: None,
            position,
            delay: 0.0,
        }
    }

    fn pwm(frequency: f64, position: f64) -> Self {
        Self {
            period: 1.0 / frequency,
            frequency: Some(frequency),
            position,
            delay: 0.0,
        }
    }

    pub(crate) fn center(frequency: f64, on: bool, duty: f64) -> Self {
        Self::pwm(frequency, if on { duty / 2.0 } else { (1.0 + duty) / 2.0 })
    }

    fn digital(settings: DigitalSettings, isr: bool) -> Self {
        Self {
            delay: if isr { settings.isr_delay } else { 0.0 },
            ..Self::pwm(settings.frequency, settings.soc_position)
        }
    }

    // Preserve the two clock origins' rounding: multiply fixed intervals,
    // divide PWM cycles by the original frequency, then add any ISR delay.
    pub(crate) fn time(self, tick: u64) -> f64 {
        let cycle = tick as f64 + self.position;
        let time = self
            .frequency
            .map_or_else(|| cycle * self.period, |frequency| cycle / frequency);
        if self.delay == 0.0 {
            time
        } else {
            time + self.delay
        }
    }

    pub(crate) fn period(self) -> f64 {
        self.period
    }
}

/// The PWM of a flat circuit. A definition on its own does not say which PWM
/// its clock inputs follow, so its timing cannot be computed.
fn clock_part<'a>(document: &'a Document, pwm: &str) -> Result<&'a Part, Error> {
    document.circuit().parts.get(pwm).ok_or_else(|| {
        let mut error = Error::invalid(
            pwm,
            format!("{pwm} has no PWM here; open the block that sets this clock input"),
        );
        error.reason = Some("clockInputUnresolved");
        error
    })
}

fn pwm_frequency(id: &str, part: &Part) -> Result<f64, Error> {
    let frequency = fixed_frequency(part);
    if frequency <= 0.0 || !(1.0 / frequency).is_finite() {
        return Err(Error::invalid(
            id,
            "PWM frequency must have a positive, finite period",
        ));
    }
    Ok(frequency)
}

pub(crate) fn periodic_clock(
    document: &Document,
    timing: &SampleTiming,
) -> Result<TickClock, Error> {
    Ok(match timing {
        SampleTiming::Fixed {
            frequency_hz,
            phase_deg,
        } => TickClock::fixed(1.0 / frequency_hz, phase_deg / 360.0),
        SampleTiming::Pwm { position, .. } => {
            TickClock::pwm(timing.frequency(document)?, *position)
        }
        SampleTiming::PwmSoc { pwm } | SampleTiming::PwmIsr { pwm } => TickClock::digital(
            DigitalSettings::read(pwm, clock_part(document, pwm)?)?,
            matches!(timing, SampleTiming::PwmIsr { .. }),
        ),
        _ => unreachable!("center timing uses the current duty"),
    })
}

pub(crate) enum Schedule {
    Periodic(TickClock),
    PwmCenter { pwm: String, on: bool, period: f64 },
}

pub(crate) fn schedule(document: &Document, timing: &SampleTiming) -> Result<Schedule, Error> {
    let (pwm, on) = match timing {
        SampleTiming::OnCenter { pwm } => (pwm, true),
        SampleTiming::OffCenter { pwm } => (pwm, false),
        _ => return periodic_clock(document, timing).map(Schedule::Periodic),
    };
    let part = clock_part(document, pwm)?;
    let frequency = pwm_frequency(pwm, part)?;
    if part.kind() == PartKind::DutyPwm {
        Ok(Schedule::PwmCenter {
            pwm: pwm.clone(),
            on,
            period: 1.0 / frequency,
        })
    } else {
        let duty = part.parameters["duty"]
            .as_f64()
            .expect("validated parameter");
        Ok(Schedule::Periodic(TickClock::center(frequency, on, duty)))
    }
}

/// PI analysis excludes both midpoint modes, even for a constant duty.
/// Periodic ticks start at their phase plus any digital ISR delay.
pub(crate) fn sample_schedule(
    doc: &Document,
    timing: &SampleTiming,
) -> Result<Option<(f64, f64)>, Error> {
    if matches!(
        timing,
        SampleTiming::OnCenter { .. } | SampleTiming::OffCenter { .. }
    ) {
        return Ok(None);
    }
    let clock = periodic_clock(doc, timing)?;
    Ok(Some((clock.time(0), clock.period())))
}
