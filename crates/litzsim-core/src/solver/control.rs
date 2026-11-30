use super::same_clock_time;
use crate::circuit::{ControlTask, Document, Error, Part, PinKind, RecordQuantity, Soc};
use crate::waves::Channel;
use std::collections::{BTreeMap, VecDeque};

pub(super) enum Equation {
    Sensor(RecordQuantity, f64),
    Constant(f64),
    Step {
        at: f64,
        before: f64,
        after: f64,
    },
    Ramp {
        start: f64,
        slope: f64,
        final_value: f64,
    },
    Sum(Vec<f64>),
    Gain(f64),
    Limiter {
        min: f64,
        max: f64,
    },
    Integrator {
        state: f64,
        min: f64,
        max: f64,
    },
    Pi {
        state: f64,
        kp: f64,
        ki: f64,
        min: f64,
        max: f64,
    },
    Pwm,
    DutyPwm {
        duty: f64,
    },
    Carrier {
        sawtooth: bool,
        frequency: f64,
        amplitude: f64,
        offset: f64,
        phase: f64,
    },
    Comparator,
    Sampler,
}

impl Equation {
    pub(super) fn from_part(id: &str, part: &Part) -> Result<Self, Error> {
        let param = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
        Ok(match part.kind.as_str() {
            "voltageSensor" => Self::Sensor(RecordQuantity::Voltage, param("gain")),
            "currentSensor" => Self::Sensor(RecordQuantity::Current, param("gain")),
            "constant" => Self::Constant(param("value")),
            "step" => {
                let at = param("stepTime_s");
                if at < 0.0 {
                    return Err(Error::invalid(id, "stepTime_s must be nonnegative"));
                }
                Self::Step {
                    at,
                    before: param("before"),
                    after: param("after"),
                }
            }
            "ramp" => {
                let start = param("startTime_s");
                let slope = param("slope_per_s");
                let final_value = param("finalValue");
                if start < 0.0 {
                    return Err(Error::invalid(id, "startTime_s must be nonnegative"));
                }
                if final_value != 0.0 && (slope == 0.0 || slope.signum() != final_value.signum()) {
                    return Err(Error::invalid(
                        id,
                        "Ramp slope must point toward finalValue",
                    ));
                }
                Self::Ramp {
                    start,
                    slope,
                    final_value,
                }
            }
            "sum" => Self::Sum(part.sum().expect("validated sum").signs().collect()),
            "gain" => Self::Gain(param("gain")),
            "limiter" | "integrator" | "pi" => {
                let (min, max) = (param("min"), param("max"));
                if min > max {
                    let name = match part.kind.as_str() {
                        "limiter" => "Limiter",
                        "integrator" => "Integrator",
                        _ => "PI",
                    };
                    return Err(Error::invalid(
                        id,
                        format!("{name} min must not exceed max"),
                    ));
                }
                match part.kind.as_str() {
                    "integrator" => Self::Integrator {
                        state: param("initialValue").clamp(min, max),
                        min,
                        max,
                    },
                    "pi" => Self::Pi {
                        state: param("initialIntegral"),
                        kp: param("kp"),
                        ki: param("ki"),
                        min,
                        max,
                    },
                    _ => Self::Limiter { min, max },
                }
            }
            "pwm" => Self::Pwm,
            "dutyPwm" => Self::DutyPwm { duty: 0.0 },
            "carrier" => {
                let waveform = param("waveform");
                let frequency = param("frequency_Hz");
                let amplitude = param("amplitude_pp");
                let phase = param("phase");
                if waveform != 0.0 && waveform != 1.0 {
                    return Err(Error::invalid(
                        id,
                        "waveform must be 0 (triangle) or 1 (rising sawtooth)",
                    ));
                }
                if frequency <= 0.0 || amplitude <= 0.0 || !(0.0..1.0).contains(&phase) {
                    return Err(Error::invalid(
                        id,
                        "Carrier requires positive frequency_Hz and amplitude_pp, and phase in [0, 1)",
                    ));
                }
                Self::Carrier {
                    sawtooth: waveform == 1.0,
                    frequency,
                    amplitude,
                    offset: param("offset"),
                    phase,
                }
            }
            "comparator" => Self::Comparator,
            "sampler" => Self::Sampler,
            _ => unreachable!("control library and equations use the same block types"),
        })
    }

    pub(super) fn source_value(&self, time: f64) -> f64 {
        match *self {
            Self::Constant(value) => value,
            Self::Step { at, before, after } => {
                if at > time && !same_clock_time(at, time) {
                    before
                } else {
                    after
                }
            }
            Self::Ramp {
                start,
                slope,
                final_value,
            } => {
                ((time - start).max(0.0) * slope).clamp(final_value.min(0.0), final_value.max(0.0))
            }
            Self::Carrier {
                sawtooth,
                frequency,
                amplitude,
                offset,
                phase,
            } => {
                let cycles = time * frequency + phase;
                // Snap roundoff-separated reset times and the exact quarter
                // points used by the triangle, including its midpoint ties.
                let scale = if sawtooth { 1.0 } else { 4.0 };
                let nearest = (cycles * scale).round() / scale;
                let position = if same_clock_time(time, (nearest - phase) / frequency) {
                    nearest.fract()
                } else {
                    cycles.fract()
                };
                let shape = if sawtooth {
                    position
                } else {
                    1.0 - 2.0 * (position - 0.5).abs()
                };
                offset + amplitude * (shape - 0.5)
            }
            _ => unreachable!("expected an independent control source"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct TickClock {
    period: f64,
    frequency: Option<f64>,
    pub(super) position: f64,
}

impl TickClock {
    fn fixed(period: f64, position: f64) -> Self {
        Self {
            period,
            frequency: None,
            position,
        }
    }

    fn pwm(frequency: f64, position: f64) -> Self {
        Self {
            period: 1.0 / frequency,
            frequency: Some(frequency),
            position,
        }
    }

    fn at_position(self, position: f64) -> Self {
        Self { position, ..self }
    }

    pub(super) fn time(self, tick: u64) -> f64 {
        let cycle = tick as f64 + self.position;
        self.frequency
            .map_or_else(|| cycle * self.period, |frequency| cycle / frequency)
    }

    pub(super) fn period(self) -> f64 {
        self.period
    }
}

fn pwm_frequency(document: &Document, id: &str) -> Result<f64, Error> {
    let frequency = document.circuit().parts[id].parameters["frequency_Hz"]
        .as_f64()
        .expect("validated parameter");
    if frequency <= 0.0 || !(1.0 / frequency).is_finite() {
        return Err(Error::invalid(
            id,
            "PWM frequency must have a positive, finite period",
        ));
    }
    Ok(frequency)
}

pub(super) fn task_clock(document: &Document) -> Result<TickClock, Error> {
    let simulation = &document.circuit().simulation;
    Ok(match &simulation.control_task {
        Some(ControlTask::Fixed { period_s, phase }) => TickClock::fixed(*period_s, *phase),
        Some(ControlTask::Pwm { pwm, position }) => {
            TickClock::pwm(pwm_frequency(document, pwm)?, *position)
        }
        None => TickClock::fixed(simulation.time_step_s, 0.0),
    })
}

enum SampleClock {
    Periodic { clock: TickClock, tick: u64 },
    PwmCenter { pwm: String, on: bool, next: f64 },
}

impl SampleClock {
    fn new(document: &Document, task: TickClock, soc: Soc) -> Result<Self, Error> {
        let (pwm, on) = match soc {
            Soc::Task { position } => {
                return Ok(Self::Periodic {
                    clock: task.at_position(position),
                    tick: 0,
                });
            }
            Soc::OnCenter { pwm } => (pwm, true),
            Soc::OffCenter { pwm } => (pwm, false),
        };
        let part = &document.circuit().parts[&pwm];
        if part.kind == "dutyPwm" {
            Ok(Self::PwmCenter {
                pwm,
                on,
                next: f64::INFINITY,
            })
        } else {
            let duty = part.parameters["duty"]
                .as_f64()
                .expect("validated parameter");
            Ok(Self::Periodic {
                clock: TickClock::pwm(pwm_frequency(document, &pwm)?, midpoint(on, duty)),
                tick: 0,
            })
        }
    }

    fn next(&self) -> f64 {
        match *self {
            Self::Periodic { clock, tick } => clock.time(tick),
            Self::PwmCenter { next, .. } => next,
        }
    }

    fn advance(&mut self) {
        match self {
            Self::Periodic { tick, .. } => *tick += 1,
            Self::PwmCenter { next, .. } => *next = f64::INFINITY,
        }
    }
}

fn midpoint(on: bool, duty: f64) -> f64 {
    if on { duty / 2.0 } else { (1.0 + duty) / 2.0 }
}

fn resistance_error(id: &str, value: f64, time: f64) -> Error {
    Error::invalid(
        id,
        format!("{id}.r requires a positive, finite resistance, got {value} Ω at {time} s"),
    )
}

struct Sampler {
    index: usize,
    clock: SampleClock,
    boundary_input: Option<f64>,
}

struct Block<'a> {
    id: &'a str,
    equation: Equation,
    inputs: Vec<usize>,
    deferred: bool,
    observed: bool,
}

#[derive(Clone, Copy)]
pub(super) enum GateSource<'a> {
    Pwm(&'a str),
    Comparator { id: &'a str, output: usize },
}

pub(super) struct Control<'a> {
    blocks: Vec<Block<'a>>,
    order: Vec<usize>,
    values: Vec<f64>,
    recorded: Vec<usize>,
    probes: Vec<(&'a str, usize)>,
    outputs: BTreeMap<&'a str, usize>,
    gates: BTreeMap<&'a str, GateSource<'a>>,
    resistance_inputs: BTreeMap<&'a str, usize>,
    resistance_consumers: BTreeMap<usize, &'a str>,
    step_control: bool,
    task_control: bool,
    clock: TickClock,
    tick: u64,
    samplers: Vec<Sampler>,
    captures: Vec<(usize, f64)>,
}

impl<'a> Control<'a> {
    pub(super) fn compile(
        document: &'a Document,
        connections: &crate::circuit::Connections<'a>,
        signal_probes: &BTreeMap<&'a str, &'a str>,
    ) -> Result<Option<Self>, Error> {
        let circuit = document.circuit();
        let parts: Vec<_> = document.control_parts().collect();
        let indices: BTreeMap<_, _> = parts
            .iter()
            .enumerate()
            .map(|(index, &(id, _))| (id, index))
            .collect();
        let mut drivers = BTreeMap::new();
        for (&id, net) in connections.nets.iter().filter(|(_, net)| net.signal) {
            for terminal in &net.terminals {
                if circuit.require_pin(terminal)? == PinKind::SignalOutput {
                    let (part, _) = terminal.split_once('.').expect("validated terminal");
                    drivers.insert(id, indices[part]);
                }
            }
        }
        let mut gates = BTreeMap::new();
        let mut resistance_inputs = BTreeMap::new();
        let mut resistance_consumers = BTreeMap::new();
        let signal_input = |id: &str, pin: &str, expected: &str| {
            let terminal = format!("{id}.{pin}");
            let net = connections.net_of(&terminal);
            net.and_then(|net| drivers.get(net))
                .copied()
                .ok_or_else(|| {
                    let error = Error::invalid(
                        id,
                        format!("Unconnected signal input {terminal}: expected {expected}"),
                    );
                    match net {
                        Some(net) => connections.nets[net].describe_labels(error, false),
                        None => error,
                    }
                })
        };
        for (id, part) in &circuit.parts {
            if part.kind == "variableResistor" {
                let driver = signal_input(id, "r", "a signal output")?;
                resistance_inputs.insert(id.as_str(), driver);
                resistance_consumers.entry(driver).or_insert(id.as_str());
                continue;
            }
            if part.kind != "nmos" {
                continue;
            }
            let terminal = format!("{id}.g");
            let driver = signal_input(id, "g", "a gate driver")?;
            let (source_id, source) = parts[driver];
            let source = match source.kind.as_str() {
                "pwm" | "dutyPwm" => GateSource::Pwm(source_id),
                "comparator" => GateSource::Comparator {
                    id: source_id,
                    output: driver,
                },
                _ => {
                    return Err(Error::invalid(
                        id,
                        format!(
                            "{terminal} requires a PWM or comparator output, got {source_id}.out"
                        ),
                    ));
                }
            };
            gates.insert(id.as_str(), source);
        }
        if parts.is_empty() {
            return Ok(None);
        }

        let comparator_ids: Vec<_> = gates
            .values()
            .filter_map(|driver| match *driver {
                GateSource::Comparator { id, .. } => Some(id),
                GateSource::Pwm(_) => None,
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let step_control = !comparator_ids.is_empty();
        if step_control {
            let mut conflicts: Vec<_> = parts
                .iter()
                .filter(|(_, part)| matches!(part.kind.as_str(), "sampler" | "dutyPwm"))
                .map(|(id, part)| format!("{id} ({})", part.kind))
                .collect();
            if circuit.simulation.control_task.is_some() {
                conflicts.push("simulation.controlTask".into());
            }
            if !conflicts.is_empty() {
                return Err(Error::invalid(
                    comparator_ids[0],
                    format!(
                        "Comparator gate drivers {} cannot share a circuit with {}",
                        comparator_ids.join(", "),
                        conflicts.join(", ")
                    ),
                ));
            }
        }
        let task_control = !step_control
            && (!resistance_inputs.is_empty() || parts.iter().any(|(_, part)| part.kind != "pwm"));
        let clock = task_clock(document)?;
        let mut blocks = Vec::new();
        let mut samplers = Vec::new();
        let mut recorded = Vec::new();
        for &(id, part) in &parts {
            let mut inputs = Vec::new();
            for (pin, _, _) in part
                .pins()
                .into_iter()
                .filter(|(_, _, kind)| *kind == PinKind::SignalInput)
            {
                inputs.push(signal_input(id, &pin, "a signal output")?);
            }
            if part.record.output {
                recorded.push(blocks.len());
            }
            if part.kind == "sampler" {
                samplers.push(Sampler {
                    index: blocks.len(),
                    clock: SampleClock::new(document, clock, Soc::read(id, &part.parameters)?)?,
                    boundary_input: None,
                });
            }
            blocks.push(Block {
                id,
                equation: Equation::from_part(id, part)?,
                inputs,
                deferred: false,
                observed: part.record.output,
            });
        }
        let order = evaluation_order(&blocks)?;
        for &index in &order {
            let block = &blocks[index];
            blocks[index].deferred =
                matches!(block.equation, Equation::Sensor(..) | Equation::Sampler)
                    || block.inputs.iter().any(|&driver| blocks[driver].deferred);
        }
        // Probes share the driver's held value and recording events without
        // participating in the dependency graph.
        let probes = signal_probes
            .iter()
            .map(|(&id, net)| {
                let &driver = drivers.get(net).ok_or_else(|| {
                    connections.nets[net].describe_labels(
                        Error::invalid(
                            id,
                            format!("Unconnected signal input {id}.p: expected a signal output"),
                        ),
                        false,
                    )
                })?;
                blocks[driver].observed = true;
                Ok((id, driver))
            })
            .collect::<Result<_, Error>>()?;
        let values = vec![0.0; blocks.len()];
        Ok(Some(Self {
            blocks,
            order,
            values,
            recorded,
            probes,
            outputs: indices,
            gates,
            resistance_inputs,
            resistance_consumers,
            step_control,
            task_control,
            clock,
            tick: 0,
            captures: Vec::with_capacity(samplers.len()),
            samplers,
        }))
    }

    pub(super) fn next_task(&self) -> f64 {
        self.clock.time(self.tick)
    }

    pub(super) fn next_event(&self) -> f64 {
        let task = if self.task_control {
            self.next_task()
        } else {
            f64::INFINITY
        };
        self.samplers
            .iter()
            .fold(task, |next, sampler| next.min(sampler.clock.next()))
    }

    pub(super) fn due(&self, time: f64) -> bool {
        self.task_control && same_clock_time(self.next_task(), time)
    }

    pub(super) fn active(&self) -> bool {
        self.task_control || self.step_control
    }

    pub(super) fn step_control(&self) -> bool {
        self.step_control
    }

    pub(super) fn gate(&self, id: &str) -> GateSource<'a> {
        self.gates[id]
    }

    pub(super) fn resistance_input(&self, id: &str) -> usize {
        self.resistance_inputs[id]
    }

    pub(super) fn resistance(&self, id: &str, index: usize, time: f64) -> Result<f64, Error> {
        let value = self.values[index];
        if value.is_finite() && value > 0.0 {
            Ok(value)
        } else {
            Err(resistance_error(id, value, time))
        }
    }

    pub(super) fn output_index(&self, id: &str) -> usize {
        self.outputs[id]
    }

    pub(super) fn set_pwm_output(&mut self, index: usize, high: bool) {
        self.values[index] = u8::from(high) as f64;
    }

    pub(super) fn gate_high(&self, id: &str, index: usize, time: f64) -> Result<bool, Error> {
        match self.values[index] {
            0.0 => Ok(false),
            1.0 => Ok(true),
            value => Err(Error::invalid(
                id,
                format!(
                    "{id}.g requires 0 or 1, got {value} from {}.out at {time} s",
                    self.blocks[index].id
                ),
            )),
        }
    }

    pub(super) fn duty(&self, index: usize) -> f64 {
        let Equation::DutyPwm { duty } = self.blocks[index].equation else {
            unreachable!("sampled PWM")
        };
        duty
    }

    pub(super) fn initially_known(&self, index: usize) -> bool {
        (self.step_control || self.due(0.0)) && !self.blocks[index].deferred
    }

    pub(super) fn preserve_pwm_inputs(&mut self, id: &str) {
        for sampler in &mut self.samplers {
            if matches!(&sampler.clock, SampleClock::PwmCenter { pwm, .. } if pwm == id) {
                let driver = self.blocks[sampler.index].inputs[0];
                if !matches!(self.blocks[driver].equation, Equation::Sensor(..)) {
                    sampler.boundary_input = Some(self.values[driver]);
                }
            }
        }
    }

    pub(super) fn latch_pwm(&mut self, id: &str, cycle: u64, frequency: f64, duty: f64) {
        for sampler in &mut self.samplers {
            if let SampleClock::PwmCenter { pwm, on, next } = &mut sampler.clock
                && pwm == id
            {
                *next = TickClock::pwm(frequency, midpoint(*on, duty)).time(cycle);
            }
        }
    }

    pub(super) fn capture(
        &mut self,
        time: f64,
        include_unrecorded_changes: bool,
        sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<bool, Error> {
        self.capture_due(time, include_unrecorded_changes, false, sense)
    }

    pub(super) fn capture_after_latch(
        &mut self,
        time: f64,
        include_unrecorded_changes: bool,
        sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<bool, Error> {
        self.capture_due(time, include_unrecorded_changes, true, sense)
    }

    fn capture_due(
        &mut self,
        time: f64,
        include_unrecorded_changes: bool,
        after_latch: bool,
        mut sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<bool, Error> {
        // Capture simultaneously from the pre-event electrical and held signal values.
        for sampler in &mut self.samplers {
            // Discard the saved input after this boundary even if the SOC is later.
            let boundary_input = if after_latch {
                sampler.boundary_input.take()
            } else {
                None
            };
            if same_clock_time(sampler.clock.next(), time) {
                let driver = self.blocks[sampler.index].inputs[0];
                let source = &self.blocks[driver];
                let value = match source.equation {
                    Equation::Sensor(quantity, gain) => sense(source.id, quantity) * gain,
                    _ => boundary_input.unwrap_or(self.values[driver]),
                };
                self.captures.push((sampler.index, value));
                sampler.clock.advance();
            }
        }
        let mut changed = false;
        for (index, value) in self.captures.drain(..) {
            let block = &self.blocks[index];
            if !value.is_finite() {
                if let Some(id) = self.resistance_consumers.get(&index) {
                    return Err(resistance_error(id, value, time));
                }
                return Err(Error::invalid(
                    block.id,
                    format!("Non-finite sampler output at {time} s"),
                ));
            }
            changed |=
                value != self.values[index] && (include_unrecorded_changes || block.observed);
            self.values[index] = value;
        }
        Ok(changed)
    }

    /// Evaluate commands that do not need the initial electrical solve.
    pub(super) fn prepare_initial(&mut self) -> Result<(), Error> {
        let interval = if self.step_control {
            0.0
        } else {
            self.clock.period()
        };
        self.evaluate(0.0, interval, Some(false), false, |_, _| {
            unreachable!("sensor-independent block")
        })?;
        Ok(())
    }

    pub(super) fn finish_initial(
        &mut self,
        sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        if self.step_control {
            self.evaluate(0.0, 0.0, Some(true), false, sense)?;
        } else if self.due(0.0) {
            self.run_task(true, false, sense)?;
        }
        Ok(())
    }

    /// Evaluate direct dependencies in order, then hold all values until the next tick.
    pub(super) fn run_task(
        &mut self,
        initial_prepared: bool,
        include_unrecorded_changes: bool,
        sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<bool, Error> {
        let changed = self.evaluate(
            self.next_task(),
            self.clock.period(),
            initial_prepared.then_some(true),
            include_unrecorded_changes,
            sense,
        )?;
        self.tick += 1;
        Ok(changed)
    }

    pub(super) fn run_step(
        &mut self,
        time: f64,
        h: f64,
        include_unrecorded_changes: bool,
        sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<bool, Error> {
        self.evaluate(time, h, None, include_unrecorded_changes, sense)
    }

    fn evaluate(
        &mut self,
        time: f64,
        interval: f64,
        deferred: Option<bool>,
        include_unrecorded_changes: bool,
        mut sense: impl FnMut(&str, RecordQuantity) -> f64,
    ) -> Result<bool, Error> {
        let mut changed = false;
        for &index in &self.order {
            let block = &mut self.blocks[index];
            if matches!(block.equation, Equation::Sampler | Equation::Pwm)
                || deferred.is_some_and(|required| block.deferred != required)
            {
                continue;
            }
            let input = |pin: usize| self.values[block.inputs[pin]];
            let value = match &mut block.equation {
                Equation::Sensor(quantity, gain) => sense(block.id, *quantity) * *gain,
                Equation::Constant(_)
                | Equation::Step { .. }
                | Equation::Ramp { .. }
                | Equation::Carrier { .. } => block.equation.source_value(time),
                Equation::Sum(signs) => {
                    let mut terms = signs
                        .iter()
                        .enumerate()
                        .map(|(index, sign)| sign * input(index));
                    // Starting with the first signed term preserves the old sum's
                    // arithmetic, including a possible negative zero.
                    let first = terms.next().expect("sum has at least one input");
                    terms.fold(first, |total, term| total + term)
                }
                Equation::Gain(gain) => *gain * input(0),
                Equation::Limiter { min, max } => input(0).clamp(*min, *max),
                Equation::Integrator { state, min, max } => {
                    if interval > 0.0 {
                        *state = (*state + input(0) * interval).clamp(*min, *max);
                    }
                    *state
                }
                Equation::Pi {
                    state,
                    kp,
                    ki,
                    min,
                    max,
                } => {
                    let error = input(0);
                    let increment = if interval == 0.0 {
                        0.0
                    } else {
                        (*ki * error) * interval
                    };
                    let integral = *state + increment;
                    let output = *kp * error + integral;
                    if !((output > *max && increment > 0.0) || (output < *min && increment < 0.0)) {
                        *state = integral;
                    }
                    output.clamp(*min, *max)
                }
                Equation::Comparator => u8::from(input(0) > input(1)) as f64,
                Equation::DutyPwm { duty } => {
                    let next = input(0).clamp(0.0, 1.0);
                    changed |= include_unrecorded_changes && next != *duty;
                    *duty = next;
                    continue;
                }
                Equation::Sampler | Equation::Pwm => unreachable!("outputs updated separately"),
            };
            if !value.is_finite() {
                if let Some(id) = self.resistance_consumers.get(&index) {
                    return Err(resistance_error(id, value, time));
                }
                return Err(Error::invalid(
                    block.id,
                    format!("Non-finite control output at {time} s"),
                ));
            }
            if value != self.values[index] && (include_unrecorded_changes || block.observed) {
                changed = true;
            }
            self.values[index] = value;
        }
        Ok(changed)
    }

    pub(super) fn channels(&self) -> impl Iterator<Item = Channel> + '_ {
        self.recorded
            .iter()
            .map(|&index| format!("{}_out", self.blocks[index].id))
            .chain(self.probes.iter().map(|&(id, _)| id.into()))
            .map(|name| Channel {
                name,
                unit: RecordQuantity::Output.unit().into(),
            })
    }

    pub(super) fn recorded_values(&self) -> impl Iterator<Item = f64> + Clone + '_ {
        self.recorded
            .iter()
            .copied()
            .chain(self.probes.iter().map(|&(_, driver)| driver))
            .map(|index| self.values[index])
    }
}

fn task_inputs<'a>(block: &'a Block<'_>) -> &'a [usize] {
    if matches!(block.equation, Equation::Sampler) {
        &[]
    } else {
        &block.inputs
    }
}

fn evaluation_order(blocks: &[Block<'_>]) -> Result<Vec<usize>, Error> {
    let mut remaining: Vec<_> = blocks
        .iter()
        .map(|block| task_inputs(block).len())
        .collect();
    let mut consumers = vec![Vec::new(); blocks.len()];
    let mut ready = VecDeque::new();
    for (index, block) in blocks.iter().enumerate() {
        if task_inputs(block).is_empty() {
            ready.push_back(index);
        }
        for &driver in task_inputs(block) {
            consumers[driver].push(index);
        }
    }
    let mut order = Vec::with_capacity(blocks.len());
    while let Some(index) = ready.pop_front() {
        order.push(index);
        for &consumer in &consumers[index] {
            remaining[consumer] -= 1;
            if remaining[consumer] == 0 {
                ready.push_back(consumer);
            }
        }
    }
    if let Some(mut index) = remaining.iter().position(|&count| count > 0) {
        // Walk the remaining dependencies until a block repeats. Report the
        // cycle itself even when the first blocked node is downstream of it.
        let mut path = Vec::new();
        let mut seen = BTreeMap::new();
        loop {
            if let Some(start) = seen.insert(index, path.len()) {
                let ids: Vec<_> = path[start..]
                    .iter()
                    .map(|&i: &usize| blocks[i].id)
                    .collect();
                return Err(Error::invalid(
                    blocks[index].id,
                    format!("Algebraic loop: {}", ids.join(", ")),
                ));
            }
            path.push(index);
            index = *task_inputs(&blocks[index])
                .iter()
                .find(|&&driver| remaining[driver] > 0)
                .expect("unresolved dependency");
        }
    }
    Ok(order)
}
