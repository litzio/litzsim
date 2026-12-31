mod extrema;
pub(super) use extrema::Probes;
pub(super) mod injection;
pub(super) mod sides;
mod startup;
use super::digital_pwm;
use super::limits::{self, LimitedQuantity, Side};
use super::phase_shift_pwm;
use super::same_clock_time;
use crate::circuit::timing::{
    DigitalSettings, Schedule, TickClock, cut_feedback_inputs, evaluation_order, feedback_clock,
    feedback_components, immediate_inputs, resolve_timing, schedule,
};
use crate::circuit::{
    Document, Error, MAX_TRANSFER_ORDER, PHASE_SHIFT_GATES, Part, PartKind, PinKind,
    RecordQuantity, SampleTiming, ScalarEvaluator, TransferFunction, math_block,
    phase_shift::MAX_LEGS, slot_number, zero_pin_enabled,
};
use crate::waves::Channel;
use injection::{AcInjection, Tone};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy)]
pub(super) enum TransformOutput {
    ClarkeAlpha,
    ClarkeBeta,
    ClarkeZero,
    PhaseA,
    PhaseB,
    PhaseC,
    ParkD { sin_aligned: bool },
    ParkQ { sin_aligned: bool },
    InverseParkAlpha { sin_aligned: bool },
    InverseParkBeta { sin_aligned: bool },
}

impl TransformOutput {
    fn new(part: &Part, pin: &str) -> Self {
        let sin_aligned = part
            .parameters
            .get("alignment")
            .and_then(serde_json::Value::as_str)
            == Some("sin");
        use PartKind::*;
        match (part.kind(), pin) {
            (AbcToAlphaBeta, "alpha") => Self::ClarkeAlpha,
            (AbcToAlphaBeta, "beta") => Self::ClarkeBeta,
            (AbcToAlphaBeta, "zero") => Self::ClarkeZero,
            (AlphaBetaToAbc, "a") => Self::PhaseA,
            (AlphaBetaToAbc, "b") => Self::PhaseB,
            (AlphaBetaToAbc, "c") => Self::PhaseC,
            (AlphaBetaToDq, "d") => Self::ParkD { sin_aligned },
            (AlphaBetaToDq, "q") => Self::ParkQ { sin_aligned },
            (DqToAlphaBeta, "alpha") => Self::InverseParkAlpha { sin_aligned },
            (DqToAlphaBeta, "beta") => Self::InverseParkBeta { sin_aligned },
            _ => unreachable!("transform output pin"),
        }
    }

    fn nonlinear(self) -> bool {
        matches!(
            self,
            Self::ParkD { .. }
                | Self::ParkQ { .. }
                | Self::InverseParkAlpha { .. }
                | Self::InverseParkBeta { .. }
        )
    }

    fn value(self, input: impl Fn(usize) -> f64, input_count: usize) -> f64 {
        let root3 = 3.0_f64.sqrt();
        let zero = || if input_count == 3 { input(2) } else { 0.0 };
        match self {
            Self::ClarkeAlpha => (2.0 / 3.0) * (input(0) - 0.5 * input(1) - 0.5 * input(2)),
            Self::ClarkeBeta => (input(1) - input(2)) / root3,
            Self::ClarkeZero => (input(0) + input(1) + input(2)) / 3.0,
            Self::PhaseA => input(0) + zero(),
            Self::PhaseB => -0.5 * input(0) + (root3 / 2.0) * input(1) + zero(),
            Self::PhaseC => -0.5 * input(0) - (root3 / 2.0) * input(1) + zero(),
            // Each output is a normal graph node, including in trial and ISR evaluations.
            output => {
                let (sin, cos) = input(2).sin_cos();
                let (x, y) = (input(0), input(1));
                match output {
                    Self::ParkD { sin_aligned: false } | Self::ParkQ { sin_aligned: true } => {
                        x * cos + y * sin
                    }
                    Self::ParkQ { sin_aligned: false } => -x * sin + y * cos,
                    Self::ParkD { sin_aligned: true } => x * sin - y * cos,
                    Self::InverseParkBeta { sin_aligned: true } => -x * cos + y * sin,
                    Self::InverseParkAlpha { sin_aligned: false } => x * cos - y * sin,
                    Self::InverseParkBeta { sin_aligned: false }
                    | Self::InverseParkAlpha { sin_aligned: true } => x * sin + y * cos,
                    _ => unreachable!("Park output"),
                }
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum Equation {
    /// Quantity, gain and device index bound before the run.
    Sensor(RecordQuantity, f64, usize),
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
    SineTheta {
        frequency: f64,
        // Cycles relative to the reset of the selected output range.
        phase: f64,
        signed: bool,
    },
    Sum(Vec<f64>),
    /// Whether each input divides, in terminal order.
    Product(Vec<bool>),
    MathFunction(Box<ScalarEvaluator>),
    Injection(Box<Tone>),
    Sin,
    Cos,
    Atan2,
    Transform(TransformOutput),
    Gain(f64),
    Limiter {
        min: f64,
        max: f64,
    },
    Integrator {
        wrap: bool,
        candidate: f64,
        state: f64,
        min: f64,
        max: f64,
        limited: Side,
    },
    Pi {
        candidate: f64,
        rejected: bool,
        state: f64,
        kp: f64,
        ki: f64,
        min: f64,
        max: f64,
        limited: Side,
    },
    /// Boxed so the other blocks keep their size.
    TransferFunction(TransferState),
    Pwm,
    DutyPwm {
        duty: f64,
    },
    /// Writes the shadow duty at each ISR. `outputs` is the first block
    /// holding the solver's gate, active duty and event tick outputs.
    DigitalPwm {
        shadow: f64,
        limited: Side,
        outputs: usize,
    },
    PhaseShiftPwm {
        outputs: usize,
    },
    /// A PWM output set by the solver after its boundary events.
    ScheduledOutput,
    Carrier {
        sawtooth: bool,
        frequency: f64,
        amplitude: f64,
        offset: f64,
        phase: f64,
    },
    Comparator,
    Sampler,
    /// 1 for a zero input, otherwise 0. A NOT of a digital PWM gate is set
    /// after that PWM's boundary events, like the gate itself.
    Not {
        digital: bool,
    },
    /// 1 or 0 from the truth of its inputs. Logic that reads a digital or
    /// phase-shift PWM gate is set once all gates of that instant are published.
    Logic {
        operator: LogicOperator,
        scheduled: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) enum LogicOperator {
    And,
    Or,
    /// True when an odd number of inputs is true.
    Xor,
}

impl LogicOperator {
    fn value(self, mut inputs: impl Iterator<Item = f64>) -> f64 {
        // A nonzero input is true, as for NOT.
        let truth = |input: f64| input != 0.0;
        f64::from(match self {
            Self::And => inputs.all(truth),
            Self::Or => inputs.any(truth),
            Self::Xor => inputs.filter(|&input| truth(input)).count() % 2 == 1,
        })
    }
}

impl Equation {
    fn breaks_feedback(&self) -> bool {
        matches!(self, Self::Integrator { .. })
            || matches!(self, Self::TransferFunction(space) if space.feedthrough() == 0.0)
    }

    pub(super) fn from_part(
        document: &Document,
        id: &str,
        part: &Part,
        pin: &str,
    ) -> Result<Self, Error> {
        use PartKind::*;
        let param = |key: &str| slot_number(&part.parameters[key]).expect("validated parameter");
        Ok(match part.kind() {
            Sine => {
                let signed = part.parameters["thetaOutput"].as_str() == Some("minusPiToPi");
                let degrees = param("phase_deg") % 360.0;
                let phase = if signed {
                    degrees - 180.0_f64.copysign(degrees)
                } else if degrees.abs() > 180.0 {
                    degrees - 360.0_f64.copysign(degrees)
                } else {
                    degrees
                };
                Self::SineTheta {
                    frequency: param("frequency_Hz"),
                    phase: phase / 360.0,
                    signed,
                }
            }
            VoltageSensor => Self::Sensor(RecordQuantity::Voltage, param("gain"), usize::MAX),
            CurrentSensor => Self::Sensor(RecordQuantity::Current, param("gain"), usize::MAX),
            Constant => Self::Constant(param("value")),
            Step => {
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
            Ramp => {
                let start = param("startTime_s");
                let slope = param("slope_per_s");
                let final_value = param("finalValue");
                if start < 0.0 {
                    return Err(Error::invalid(id, "startTime_s must be nonnegative"));
                }
                Self::Ramp {
                    start,
                    slope,
                    final_value,
                }
            }
            Sum => Self::Sum(part.input_list().expect("validated sum").signs().collect()),
            Multiply => Self::Product(
                part.input_list()
                    .expect("validated multiply")
                    .operators()
                    .map(|operator| operator == b'/')
                    .collect(),
            ),
            Sin => Self::Sin,
            Cos => Self::Cos,
            Atan2 => Self::Atan2,
            AcInjection => Self::Gain(1.0),
            Gain => Self::Gain(param("gain")),
            Limiter | Integrator | Pi => {
                let (min, max) = (param("min"), param("max"));
                if min > max {
                    let name = match part.kind() {
                        Limiter => "Limiter",
                        Integrator => "Integrator",
                        _ => "PI",
                    };
                    return Err(Error::invalid(
                        id,
                        format!("{name} min must not exceed max"),
                    ));
                }
                match part.kind() {
                    Integrator => {
                        let wrap = part.parameters["limitMode"] == "wrap";
                        Self::Integrator {
                            candidate: param("initialValue"),
                            state: integral_limit(param("initialValue"), min, max, wrap),
                            min,
                            max,
                            wrap,
                            limited: 0,
                        }
                    }
                    Pi => Self::Pi {
                        candidate: param("initialIntegral"),
                        rejected: false,
                        state: param("initialIntegral"),
                        kp: param("kp"),
                        ki: param("ki"),
                        min,
                        max,
                        limited: 0,
                    },
                    _ => Self::Limiter { min, max },
                }
            }
            Pwm => Self::Pwm,
            DutyPwm => Self::DutyPwm { duty: 0.0 },
            PhaseShiftPwm => Self::PhaseShiftPwm { outputs: 0 },
            DigitalPwm => Self::DigitalPwm {
                shadow: DigitalSettings::read(id, part)?.initial_duty,
                limited: 0,
                outputs: usize::MAX,
            },
            Carrier => {
                let waveform = param("waveform");
                let frequency = param("frequency_Hz");
                let amplitude = param("amplitude_pp");
                let phase_deg = param("phase_deg");
                if waveform != 0.0 && waveform != 1.0 {
                    return Err(Error::invalid(
                        id,
                        "waveform must be 0 (triangle) or 1 (rising sawtooth)",
                    ));
                }
                if frequency <= 0.0 || amplitude <= 0.0 || !(0.0..360.0).contains(&phase_deg) {
                    return Err(Error::invalid(
                        id,
                        "Carrier requires positive frequency_Hz and amplitude_pp, and phase_deg in [0, 360)",
                    ));
                }
                Self::Carrier {
                    sawtooth: waveform == 1.0,
                    frequency,
                    amplitude,
                    offset: param("offset"),
                    phase: phase_deg / 360.0,
                }
            }
            Comparator => Self::Comparator,
            Sampler => Self::Sampler,
            Not => Self::Not { digital: false },
            And | Or | Xor => Self::Logic {
                operator: match part.kind() {
                    And => LogicOperator::And,
                    Or => LogicOperator::Or,
                    _ => LogicOperator::Xor,
                },
                scheduled: false,
            },
            Type2 => {
                let (min, max) = (param("min"), param("max"));
                match pin {
                    // Internal slots have the owner's ID but are never terminals or channels.
                    "pi" => Self::Pi {
                        state: 0.,
                        candidate: 0.,
                        rejected: false,
                        limited: 0,
                        kp: param("gain"),
                        ki: param("gain") * (std::f64::consts::TAU * param("zeroFrequency_Hz")),
                        min,
                        max,
                    },
                    "pole" => {
                        let w = std::f64::consts::TAU * param("poleFrequency_Hz");
                        Self::TransferFunction(TransferState::new(
                            &crate::circuit::TransferFunction {
                                a: vec![w],
                                c: vec![w],
                                d: 0.,
                                initial_state: vec![0.0_f64.clamp(min, max) / w],
                            },
                        ))
                    }
                    _ => Self::Limiter { min, max },
                }
            }
            TransferFunction | LowPassFilter | NotchFilter | PrController | LeadLag => {
                Self::TransferFunction(TransferState::new(
                    &crate::circuit::TransferFunction::for_part(id, part)?,
                ))
            }
            MathFunction => {
                let program = document.circuit().math_programs.get(id).ok_or_else(|| {
                    Error::invalid(id, "Math function requires a compiled expression")
                })?;
                Self::MathFunction(Box::new(ScalarEvaluator::new(program.clone())))
            }
            AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta => {
                Self::Transform(TransformOutput::new(part, pin))
            }
            DcCurrent | Dc | SignalVoltage | SignalCurrent | Resistor | VariableResistor
            | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
            | Voltmeter | Ammeter | VoltageProbe | Label | Port | InputPort | OutputPort
            | Subcircuit => {
                unreachable!("control library and equations use the same block types")
            }
        })
    }

    fn is_time_source(&self) -> bool {
        matches!(
            self,
            Self::Constant(_)
                | Self::Step { .. }
                | Self::Ramp { .. }
                | Self::SineTheta { .. }
                | Self::Carrier { .. }
        )
    }

    fn is_combinational(&self) -> bool {
        matches!(
            self,
            Self::Product(_)
                | Self::Injection(_)
                | Self::MathFunction(_)
                | Self::Sin
                | Self::Cos
                | Self::Atan2
                | Self::Transform(_)
                | Self::Sum(_)
                | Self::Gain(_)
                | Self::Limiter { .. }
                | Self::Not { digital: false }
                | Self::Logic {
                    scheduled: false,
                    ..
                }
        )
    }

    fn combinational_value(
        &self,
        id: &str,
        time: f64,
        input: impl Fn(usize) -> f64,
        input_count: usize,
    ) -> Result<f64, Error> {
        Ok(match self {
            Self::Sum(signs) => {
                let mut terms = signs
                    .iter()
                    .enumerate()
                    .map(|(index, sign)| sign * input(index));
                let first = terms.next().expect("sum has at least one input");
                terms.fold(first, |total, term| total + term)
            }
            Self::Product(divides) => {
                let denominator = |index| match input(index) {
                    0.0 => 1e-8,
                    value => value,
                };
                // Apply the operators in order. Collecting the denominators
                // first would change the last bits of the result.
                let first = if divides[0] {
                    1.0 / denominator(0)
                } else {
                    input(0)
                };
                (1..divides.len()).fold(first, |result, index| {
                    if divides[index] {
                        result / denominator(index)
                    } else {
                        result * input(index)
                    }
                })
            }
            Self::MathFunction(expression) => expression
                .evaluate(time, input)
                .map_err(|problem| math_block::runtime_error(id, time, problem))?
                .unwrap_or(0.0),
            Self::Injection(tone) => tone.add(time, input(0)),
            Self::Sin => input(0).sin(),
            Self::Cos => input(0).cos(),
            Self::Atan2 => input(0).atan2(input(1)),
            Self::Transform(output) => output.value(input, input_count),
            Self::Gain(gain) => *gain * input(0),
            Self::Limiter { min, max } => input(0).clamp(*min, *max),
            Self::Not { .. } => not(input(0)),
            Self::Logic { operator, .. } => operator.value((0..input_count).map(input)),
            _ => unreachable!("expected a combinational control block"),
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
            Self::SineTheta {
                frequency,
                phase,
                signed,
            } => {
                let (lower, upper) = theta_bounds(signed);
                if cycle_resets_at(time, frequency, phase) {
                    return lower;
                }
                let value = lower + TAU * (time * frequency + phase).rem_euclid(1.0);
                if value == upper {
                    // A tiny negative remainder can round up to the excluded bound.
                    upper.next_down()
                } else {
                    value
                }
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
    fn next_corner(&self, time: f64) -> f64 {
        let pending = |at| at > time && !same_clock_time(at, time);
        match *self {
            Self::Carrier {
                frequency, phase, ..
            }
            | Self::SineTheta {
                frequency, phase, ..
            } if frequency > 0.0 => {
                let scale = if matches!(
                    *self,
                    Self::Carrier {
                        sawtooth: false,
                        ..
                    }
                ) {
                    2.0
                } else {
                    1.0
                };
                let index = ((time * frequency + phase) * scale).floor() + 1.0;
                let at = |index| (index / scale - phase) / frequency;
                let next = at(index);
                if pending(next) { next } else { at(index + 1.0) }
            }
            Self::Step { at, .. } if pending(at) => at,
            Self::Ramp { start, .. } if pending(start) => start,
            Self::Ramp {
                start,
                slope,
                final_value,
            } if slope != 0.0 && pending(start + final_value / slope) => {
                start + final_value / slope
            }
            _ => f64::INFINITY,
        }
    }

    fn left_value(&self, time: f64) -> f64 {
        self.left_override(time)
            .unwrap_or_else(|| self.source_value(time))
    }

    fn left_override(&self, time: f64) -> Option<f64> {
        match *self {
            Self::Carrier {
                sawtooth: true,
                frequency,
                amplitude,
                offset,
                phase,
            } if cycle_resets_at(time, frequency, phase) => Some(offset + amplitude * 0.5),
            Self::SineTheta {
                frequency,
                phase,
                signed,
            } if cycle_resets_at(time, frequency, phase) => Some(theta_bounds(signed).1),
            Self::Step { at, before, .. } if same_clock_time(at, time) => Some(before),
            _ => None,
        }
    }
}

fn cycle_resets_at(time: f64, frequency: f64, phase: f64) -> bool {
    frequency > 0.0
        && same_clock_time(
            time,
            ((time * frequency + phase).round() - phase) / frequency,
        )
}

fn theta_bounds(signed: bool) -> (f64, f64) {
    if signed { (-PI, PI) } else { (0.0, TAU) }
}

// Keep the original allocation and trial copy size for orders 1–3.
const SMALL_ORDER: usize = 3;
const MAX_STATE_ORDER: usize = 8;
const _: () = assert!(MAX_TRANSFER_ORDER <= MAX_STATE_ORDER);

#[derive(Clone)]
pub(super) enum TransferState {
    Low(Box<StateSpace<SMALL_ORDER>>),
    High(Box<StateSpace<MAX_STATE_ORDER>>),
}

impl TransferState {
    fn new(function: &TransferFunction) -> Self {
        if function.order() <= SMALL_ORDER {
            Self::Low(Box::new(StateSpace::new(function)))
        } else {
            Self::High(Box::new(StateSpace::new(function)))
        }
    }

    fn feedthrough(&self) -> f64 {
        match self {
            Self::Low(space) => space.d,
            Self::High(space) => space.d,
        }
    }

    fn advance(&mut self, u: f64, interval: f64) -> f64 {
        match self {
            Self::Low(space) => space.advance(u, interval),
            Self::High(space) => space.advance(u, interval),
        }
    }

    fn feedback(&mut self, previous: f64, u: f64, interval: f64, predict: bool) -> f64 {
        match self {
            Self::Low(space) => space.feedback(previous, u, interval, predict),
            Self::High(space) => space.feedback(previous, u, interval, predict),
        }
    }

    fn take_evaluated_state(&mut self, evaluated: &Self) {
        match (self, evaluated) {
            (Self::Low(space), Self::Low(value)) => space.take_evaluated_state(value),
            (Self::High(space), Self::High(value)) => space.take_evaluated_state(value),
            _ => unreachable!("trial and accepted blocks have the same order"),
        }
    }
}

/// The controllable canonical realization of a transfer function, advanced
/// with the trapezoidal rule
/// `(I − hA/2)xₖ = (I + hA/2)xₖ₋₁ + (h/2)B(uₖ₋₁ + uₖ)`.
#[derive(Clone)]
pub(super) struct StateSpace<const N: usize> {
    order: usize,
    a: [f64; N],
    c: [f64; N],
    d: f64,
    state: [f64; N],
    /// The input of the previous evaluation, None before the first.
    input: Option<f64>,
    factors: [Option<TransferFactors<N>>; 2],
    next_factor: usize,
}

impl<const N: usize> StateSpace<N> {
    fn new(function: &TransferFunction) -> Self {
        let mut space = Self {
            order: function.order(),
            a: [0.0; N],
            c: [0.0; N],
            d: function.d,
            state: [0.0; N],
            input: None,
            factors: [const { None }; 2],
            next_factor: 0,
        };
        space.a[..space.order].copy_from_slice(&function.a);
        space.c[..space.order].copy_from_slice(&function.c);
        space.state[..space.order].copy_from_slice(&function.initial_state);
        space
    }

    /// Advance over `interval` to the input `u` and return the output.
    fn advance(&mut self, u: f64, interval: f64) -> f64 {
        self.state = self.advanced_state(self.input, u, interval);
        self.input = Some(u);
        self.output(&self.state, u)
    }

    fn feedback(&mut self, previous: f64, u: f64, interval: f64, predict: bool) -> f64 {
        let input = if predict && self.d == 0.0 {
            previous
        } else {
            u
        };
        let state = self.advanced_state(Some(previous), input, interval);
        if !predict {
            self.state = state;
            self.input = Some(input);
        }
        self.output(&state, input)
    }

    fn take_evaluated_state(&mut self, evaluated: &Self) {
        self.state = evaluated.state;
        self.input = evaluated.input;
    }

    fn output(&self, state: &[f64; N], u: f64) -> f64 {
        (0..self.order).map(|j| self.c[j] * state[j]).sum::<f64>() + self.d * u
    }

    fn advanced_state(&mut self, previous: Option<f64>, u: f64, interval: f64) -> [f64; N] {
        let n = self.order;
        if interval > 0.0
            && let Some(previous) = previous
        {
            let half = interval / 2.0;
            // ẋ = Ax + Bu with A's superdiagonal of ones, last row −a and B = eₙ.
            let derivative = |x: &[f64; N], row: usize| {
                if row + 1 < n {
                    x[row + 1]
                } else {
                    -(0..n).map(|j| self.a[j] * x[j]).sum::<f64>()
                }
            };
            let mut rhs = [0.0; N];
            for (row, value) in rhs[..n].iter_mut().enumerate() {
                *value = self.state[row] + half * derivative(&self.state, row);
            }
            rhs[n - 1] += half * (previous + u);
            // For one state there are no row operations or known terms.
            // Keep the same empty sum (including its zero sign) as solve.
            if n == 1 {
                let known = std::iter::empty::<f64>().sum::<f64>();
                rhs[0] = (rhs[0] - known) / (1.0 + half * self.a[0]);
                return rhs;
            }
            // Each block owns its fixed matrix coefficients. A cache hit
            // requires the exact interval bits for this same matrix.
            let bits = interval.to_bits();
            let slot = self
                .factors
                .iter()
                .position(|entry| entry.as_ref().is_some_and(|f| f.interval == bits))
                .unwrap_or_else(|| {
                    let slot = self.next_factor;
                    self.next_factor = (slot + 1) % self.factors.len();
                    self.factors[slot] = Some(TransferFactors::new(&self.a, n, interval));
                    slot
                });
            self.factors[slot].as_ref().unwrap().solve(&mut rhs, n)
        } else {
            self.state
        }
    }
}

#[derive(Clone)]
struct TransferFactors<const N: usize> {
    interval: u64,
    upper: [[f64; N]; N],
    pivots: [usize; N],
    factors: [[f64; N]; N],
}

impl<const N: usize> TransferFactors<N> {
    fn new(a: &[f64; N], n: usize, interval: f64) -> Self {
        let half = interval / 2.0;
        let mut matrix = [[0.0; N]; N];
        for row in 0..n {
            matrix[row][row] = 1.0;
            if row + 1 < n {
                matrix[row][row + 1] = -half;
            } else {
                for (j, a) in a[..n].iter().enumerate() {
                    matrix[row][j] += half * a;
                }
            }
        }
        let mut pivots = [0; N];
        let mut factors = [[0.0; N]; N];
        for column in 0..n {
            let pivot = (column..n)
                .max_by(|&i, &j| matrix[i][column].abs().total_cmp(&matrix[j][column].abs()))
                .expect("nonempty column");
            matrix.swap(column, pivot);
            pivots[column] = pivot;
            for row in column + 1..n {
                let factor = matrix[row][column] / matrix[column][column];
                factors[column][row] = factor;
                for j in column..n {
                    matrix[row][j] -= factor * matrix[column][j];
                }
            }
        }
        Self {
            interval: interval.to_bits(),
            upper: matrix,
            pivots,
            factors,
        }
    }

    fn solve(&self, rhs: &mut [f64; N], n: usize) -> [f64; N] {
        // Replay the original swaps and RHS elimination in column order.
        for column in 0..n {
            rhs.swap(column, self.pivots[column]);
            for row in column + 1..n {
                rhs[row] -= self.factors[column][row] * rhs[column];
            }
        }
        let mut x = [0.0; N];
        for row in (0..n).rev() {
            let known: f64 = (row + 1..n).map(|j| self.upper[row][j] * x[j]).sum();
            x[row] = (rhs[row] - known) / self.upper[row][row];
        }
        x
    }
}

#[derive(Clone)]
enum LocalClock {
    Periodic {
        clock: TickClock,
        tick: u64,
        // Every step reads this time, but only a tick changes it.
        next: f64,
    },
    PwmCenter {
        pwm: String,
        on: bool,
        next: f64,
        period: f64,
    },
}

impl LocalClock {
    fn new(document: &Document, timing: &SampleTiming) -> Result<Self, Error> {
        Ok(match schedule(document, timing)? {
            Schedule::Periodic(clock) => Self::Periodic {
                clock,
                tick: 0,
                next: clock.time(0),
            },
            Schedule::PwmCenter { pwm, on, period } => Self::PwmCenter {
                pwm,
                on,
                period,
                next: f64::INFINITY,
            },
        })
    }

    fn period(&self) -> f64 {
        match self {
            Self::Periodic { clock, .. } => clock.period(),
            Self::PwmCenter { period, .. } => *period,
        }
    }

    fn latch(&mut self, id: &str, cycle: u64, frequency: f64, duty: f64) {
        if let Self::PwmCenter { pwm, on, next, .. } = self
            && pwm == id
        {
            *next = TickClock::center(frequency, *on, duty).time(cycle);
        }
    }

    fn next(&self) -> f64 {
        match *self {
            Self::Periodic { next, .. } | Self::PwmCenter { next, .. } => next,
        }
    }

    fn advance(&mut self) {
        match self {
            Self::Periodic { clock, tick, next } => {
                *tick += 1;
                *next = clock.time(*tick);
            }
            Self::PwmCenter { next, .. } => *next = f64::INFINITY,
        }
    }
}

fn verify_advance(id: &str, clock: &LocalClock, time: f64) -> Result<(), Error> {
    if clock.next() <= time || same_clock_time(clock.next(), time) {
        return Err(Error::invalid(
            id,
            "Consecutive ticks are below clock resolution",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Evaluation {
    Finish,
    Accept,
    Observe,
    Late,
    Trial,
    /// The left limit of inputs captured at an event, from the accepted state.
    Sample,
    /// Complete the left endpoint, skipping paths already evaluated for SOCs.
    Interval {
        sampled: bool,
        after: Option<usize>,
    },
    RightProbe {
        preparing: bool,
        output: usize,
    },
}

fn resistance_error(id: &str, value: f64, time: f64) -> Error {
    let mut error = Error::invalid(
        id,
        format!("{id}.r requires a positive, finite resistance, got {value} Ω at {time} s"),
    )
    .with_reason("invalidResistance")
    .with_range(value, serde_json::json!({"exclusiveMinimum":0}));
    error.related_ids.push(format!("{id}.r"));
    error
}

#[derive(Clone)]
struct Sampler {
    index: usize,
    clock: LocalClock,
    boundary_input: Option<f64>,
    /// The input is a signal evaluated at the SOC, not a sensor or a held output.
    evaluated: bool,
}

/// One pre-event graph shared by phase commands, SOCs and continuous states.
/// Its values hold the inputs and outputs, its equations the proposals and
/// saved states. Cut inputs live in FeedbackBlock because correction replaces
/// their drivers. Clones start without a cached endpoint.
#[derive(Default)]
struct Scratch<'a> {
    lines: Vec<Option<extrema::Line>>,
    control: Option<Box<Control<'a>>>,
    time: Option<(f64, f64)>,
    /// None when both sides share the ordinary update. An error belongs to
    /// the speculative left endpoint, never to an unrelated sample.
    interval: Option<Result<(), Box<Error>>>,
}

impl Clone for Scratch<'_> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl Scratch<'_> {
    /// The input evaluated at `time`, or `held` if it was not evaluated.
    fn value(&self, time: f64, index: usize, held: f64) -> f64 {
        let evaluated = self.time.is_some_and(|(at, _)| at == time);
        debug_assert!(evaluated, "evaluated captured input");
        match &self.control {
            Some(control) if evaluated => control.values[index],
            _ => held,
        }
    }
}

#[derive(Clone)]
struct Block<'a> {
    id: &'a str,
    /// Output name in the recorded channel `<id>_<name>`.
    name: &'static str,
    equation: Equation,
    inputs: Vec<usize>,
    deferred: bool,
    clock: Option<LocalClock>,
    /// Captured or scheduled outside evaluate, even at accepted boundaries.
    held: bool,
    /// Continuous input evaluated while locating comparator edges.
    trial_input: bool,
    /// Accept may reuse a trial result if every input still matches bitwise.
    reusable: bool,
    /// Evaluated for the left limit of a captured input.
    sample_input: bool,
    interval_input: bool,
    /// A held level on the path to an unclocked state.
    interval_switching: bool,
}

impl Block<'_> {
    /// Whether an input captured from this block is a signal evaluated at the
    /// capture time, not a sensor or an output held between events.
    fn evaluated_at_capture(&self) -> bool {
        self.clock.is_none()
            && !matches!(
                self.equation,
                Equation::Sensor(..)
                    | Equation::Sampler
                    | Equation::Comparator
                    | Equation::Pwm
                    | Equation::DutyPwm { .. }
                    | Equation::DigitalPwm { .. }
                    | Equation::ScheduledOutput
                    | Equation::PhaseShiftPwm { .. }
                    | Equation::Not { digital: true }
                    | Equation::Logic {
                        scheduled: true,
                        ..
                    }
            )
    }
}

/// The output of `driver` just before the events at `time`: a sensor from the
/// left electrical solution, a signal from the evaluation in `scratch`, and a
/// held output from `values`.
fn captured_input(
    blocks: &[Block<'_>],
    values: &[f64],
    scratch: &Scratch<'_>,
    driver: usize,
    time: f64,
    sense: &mut dyn FnMut(usize, RecordQuantity) -> f64,
) -> f64 {
    let block = &blocks[driver];
    match block.equation {
        Equation::Sensor(quantity, gain, device) => sense(device, quantity) * gain,
        _ if block.evaluated_at_capture() => scratch.value(time, driver, values[driver]),
        _ => values[driver],
    }
}

impl Block<'_> {
    #[cfg(test)]
    fn trace_commit(&self, interval: f64, output: f64) {
        let state = match &self.equation {
            Equation::Pi { state, .. } | Equation::Integrator { state, .. } => vec![*state],
            Equation::TransferFunction(space) => space.state().to_vec(),
            _ => return,
        };
        super::boundary_trace::committed(super::boundary_trace::Commit {
            block: self.id.into(),
            interval,
            state,
            output,
        });
    }

    /// Commit the left proposal once. Only a changed direct input can
    /// replace its output, even when the PI refused the increment.
    #[cold]
    #[inline(never)]
    fn publish(&mut self, left: &Control<'_>, index: usize, u: f64) -> f64 {
        self.take_evaluated_state(&left.blocks[index]);
        if u == left.values[self.inputs[0]] {
            return left.values[index];
        }
        match &mut self.equation {
            Equation::Pi {
                state,
                kp,
                min,
                max,
                limited,
                ..
            } => {
                let raw = *kp * u + *state;
                *limited = limits::side(raw, *min, *max);
                raw.clamp(*min, *max)
            }
            // Zero elapsed time updates the direct term and input history only.
            Equation::TransferFunction(space) => space.advance(u, 0.0),
            Equation::Integrator { .. } => left.values[index],
            _ => unreachable!("continuous state"),
        }
    }

    fn take_evaluated_state(&mut self, evaluated: &Block<'_>) {
        match (&mut self.equation, &evaluated.equation) {
            (
                Equation::Pi {
                    state,
                    limited,
                    candidate,
                    rejected,
                    ..
                },
                Equation::Pi {
                    state: value,
                    limited: side,
                    candidate: raw,
                    rejected: refused,
                    ..
                },
            ) => {
                *state = *value;
                *limited = *side;
                *candidate = *raw;
                *rejected = *refused;
            }
            (
                Equation::Integrator {
                    state,
                    limited,
                    candidate,
                    ..
                },
                Equation::Integrator {
                    state: value,
                    limited: side,
                    candidate: raw,
                    ..
                },
            ) => {
                *state = *value;
                *limited = *side;
                *candidate = *raw;
            }
            (Equation::TransferFunction(space), Equation::TransferFunction(value)) => {
                space.take_evaluated_state(value);
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
struct FeedbackBlock {
    index: usize,
    previous_input: f64,
    /// A cut state's correction uses the provisional endpoint, which
    /// differs from the input at the corrected state in previous_input.
    correction_input: f64,
    corrected: f64,
}

impl FeedbackBlock {
    fn new(index: usize) -> Self {
        Self {
            index,
            previous_input: 0.0,
            correction_input: 0.0,
            corrected: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum GateSource<'a> {
    Pwm(&'a str),
    /// A comparator or logic block output, applied after each control boundary.
    Signal {
        output: usize,
    },
    PhaseShift {
        pwm: &'a str,
        output: usize,
    },
    Digital {
        pwm: &'a str,
        b: bool,
    },
}

#[derive(Clone)]
struct CommandRead {
    reader: usize,
    source: usize,
    value: Option<f64>,
}

#[derive(Clone)]
pub(super) struct Control<'a> {
    blocks: Vec<Block<'a>>,
    command_read: Option<CommandRead>,
    order: Vec<usize>,
    trial_order: Vec<usize>,
    history_path: Vec<usize>,
    trial_states: Vec<usize>,
    between_ticks: Vec<usize>,
    next_ticks: [f64; 2],
    feedback: Vec<Vec<FeedbackBlock>>,
    values: Vec<f64>,
    recorded: Vec<usize>,
    probes: Vec<(String, usize)>,
    outputs: BTreeMap<&'a str, usize>,
    /// Each switch's gate source and whether a NOT chain inverts it.
    gates: BTreeMap<&'a str, (GateSource<'a>, bool)>,
    power_inputs: BTreeMap<&'a str, (&'static str, usize)>,
    source_path: Vec<usize>,
    resistance_consumers: BTreeMap<usize, &'a str>,
    comparators: Vec<usize>,
    extrema_paths: Vec<Vec<usize>>,
    sine_sensors: Vec<Option<extrema::SineSensor>>,
    physical_sources: Vec<usize>,
    observation_sources: Vec<usize>,
    clocked_blocks: [Vec<usize>; 2],
    discontinuous_sources: Vec<usize>,
    /// Inputs that can give a continuous state different left and right
    /// endpoints. Otherwise the ordinary update also computes the left state.
    interval_corners: Vec<usize>,
    interval_ticks: bool,
    electrical_sensors: bool,
    comparator_paths: BTreeMap<usize, Vec<usize>>,
    comparator_event_paths: BTreeMap<usize, Vec<usize>>,
    /// Sampler input values evaluated before the boundary.
    scratch: Scratch<'a>,
    drives_power: Vec<bool>,
    observer_comparators: bool,
    right_probe_outputs: Vec<usize>,
    initial_probe_scale: f64,
    step_limit: Option<(&'a str, u64, f64)>,
    late_affected: Vec<bool>,
    samplers: Vec<Sampler>,
    captures: Vec<(usize, f64)>,
    /// NOT gates of digital PWM gates, in evaluation order.
    digital_nots: Vec<usize>,
    /// Logic of scheduled gates and the NOT gates behind it, in evaluation order.
    scheduled_logic: Vec<usize>,
}

pub(super) type RightProbe<'a, 'b> =
    dyn FnMut(&Control<'a>, usize, f64) -> Result<bool, Error> + 'b;

impl<'a> Control<'a> {
    pub(super) fn compile(
        document: &'a Document,
        connections: &crate::circuit::Connections<'a>,
        signal_probes: &BTreeMap<&'a str, &'a str>,
    ) -> Result<Option<Self>, Error> {
        Self::compile_graph(document, connections, signal_probes, None)
    }

    pub(super) fn compile_for_run(
        document: &'a Document,
        connections: &crate::circuit::Connections<'a>,
        signal_probes: &BTreeMap<&'a str, &'a str>,
        request: Option<AcInjection<'_>>,
    ) -> Result<Option<Self>, Error> {
        let control = Self::compile_graph(document, connections, signal_probes, request)?;
        if let Some(graph) = &control {
            graph.validate_periodic_events(document, request.is_some())?;
        }
        Ok(control)
    }

    fn compile_graph(
        document: &'a Document,
        connections: &crate::circuit::Connections<'a>,
        signal_probes: &BTreeMap<&'a str, &'a str>,
        request: Option<AcInjection<'_>>,
    ) -> Result<Option<Self>, Error> {
        let circuit = document.circuit();
        let parts: Vec<_> = document.control_parts().collect();
        let indices: BTreeMap<_, _> = parts
            .iter()
            .enumerate()
            .map(|(index, &(id, _))| (id, index))
            .collect();
        // The first transform output occupies the part's slot. Further
        // outputs and the PWM's solver-owned channels follow the part slots.
        let mut primary_pins = vec!["out"; parts.len()];
        let mut extra_outputs = BTreeMap::new();
        let mut extras = Vec::new();
        for (owner, &(id, part)) in parts.iter().enumerate() {
            use PartKind::*;
            let kind = part.kind();
            match kind {
                DigitalPwm | PhaseShiftPwm => {
                    primary_pins[owner] = "shadow";
                    let outputs: &[_] = match part.phase_shift_legs() {
                        Some(legs) => &PHASE_SHIFT_GATES[..2 * legs],
                        None => &digital_pwm::OUTPUTS,
                    };
                    for &name in outputs {
                        extra_outputs.insert(format!("{id}.{name}"), parts.len() + extras.len());
                        extras.push((owner, name));
                    }
                }
                Type2 => extras.extend([(owner, "pi"), (owner, "pole")]),
                Sine => primary_pins[owner] = "theta",
                AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta => {
                    let definition = kind.definition();
                    let mut pins = definition.pins.iter().copied().filter(|&pin| {
                        definition.pin_kind(pin) == PinKind::SignalOutput
                            && (pin != "zero" || zero_pin_enabled(&part.parameters))
                    });
                    primary_pins[owner] = pins.next().expect("transform output");
                    for name in pins {
                        extra_outputs.insert(format!("{id}.{name}"), parts.len() + extras.len());
                        extras.push((owner, name));
                    }
                }
                DcCurrent | Dc | SignalVoltage | SignalCurrent | Resistor | VariableResistor
                | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
                | Pwm | DutyPwm | Carrier | Comparator | Voltmeter | Ammeter | VoltageProbe
                | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp | Multiply
                | Atan2 | Sum | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
                | TransferFunction | LowPassFilter | NotchFilter | PrController | LeadLag
                | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort
                | OutputPort | Subcircuit => {}
            }
        }
        // Scoped input ports are sources on the drawing but have no compiled slot.
        let slot = |output: &str| {
            let (id, _) = output.split_once('.')?;
            extra_outputs
                .get(output)
                .or_else(|| indices.get(id))
                .copied()
        };
        let extra = |slot: usize| slot.checked_sub(parts.len()).map(|i| extras[i]);
        let scheduled_kind = |slot| {
            extra(slot).and_then(|(owner, _)| {
                let kind = parts[owner].1.kind();
                matches!(kind, PartKind::DigitalPwm | PartKind::PhaseShiftPwm).then_some(kind)
            })
        };
        let is_scheduled_output = |slot| scheduled_kind(slot).is_some();
        let output_name = |slot| {
            extra(slot).map_or_else(
                || (parts[slot].0, primary_pins[slot]),
                |(owner, pin)| (parts[owner].0, pin),
            )
        };
        let mut gates = BTreeMap::new();
        let mut gate_inverters = Vec::new();
        let mut power_inputs = BTreeMap::new();
        let mut resistance_consumers = BTreeMap::new();
        let signal_input = |id: &str, pin: &str, expected: &str| {
            let terminal = format!("{id}.{pin}");
            connections.driver(&terminal).and_then(slot).ok_or_else(|| {
                let error = Error::unconnected_signal_input(id, &terminal, expected);
                match connections.net_of(&terminal) {
                    Some(net) => connections.nets[net].describe_labels(error, false),
                    None => error,
                }
            })
        };
        // Every signal behind the logic of a gate must be a switching signal or
        // a constant. The graph order reports a loop among the blocks later.
        let check_gate_logic = |terminal: &str,
                                root: usize,
                                inverters: &[usize]|
         -> Result<(), Error> {
            let mut downstream = BTreeMap::from([(root, None)]);
            let mut pending = vec![root];
            while let Some(reader) = pending.pop() {
                let (id, part) = parts[reader];
                for (pin, _, _) in part
                    .pins()
                    .into_iter()
                    .filter(|(_, _, kind)| *kind == PinKind::SignalInput)
                {
                    let driver = signal_input(id, &pin, "a signal output")?;
                    if is_scheduled_output(driver) {
                        continue;
                    }
                    let (source, output) = output_name(driver);
                    let kind = parts[indices[source]].1.kind();
                    if kind == PartKind::Not || is_logic(kind) {
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            downstream.entry(driver)
                        {
                            entry.insert(Some(reader));
                            pending.push(driver);
                        }
                    } else if !matches!(
                        kind,
                        PartKind::Pwm
                            | PartKind::DutyPwm
                            | PartKind::Comparator
                            | PartKind::Constant
                    ) {
                        let root_id = parts[root].0;
                        let through = if reader == root {
                            String::new()
                        } else {
                            format!(" through {root_id}")
                        };
                        let mut error = Error::invalid(
                            id,
                            format!(
                                "{id} drives {terminal}{through} but reads {source}.{output}: logic \
                                 driving a gate reads only PWM or comparator outputs, digital or \
                                 phase-shift PWM gates, and constants"
                            ),
                        )
                        .with_reason("invalidGateLogicInput");
                        error.related_ids = vec![terminal.to_owned(), format!("{source}.{output}")];
                        let path = std::iter::successors(Some(reader), |i| downstream[i]);
                        error.chain = Some(
                            path.chain(inverters.iter().rev().copied())
                                .map(|i| parts[i].0.to_owned())
                                .collect(),
                        );
                        return Err(error);
                    }
                }
            }
            Ok(())
        };
        for (id, part) in &circuit.parts {
            let power_pin = {
                use PartKind::*;
                match part.kind() {
                    VariableResistor => Some("r"),
                    SignalVoltage | SignalCurrent => Some("in"),
                    Nmos => None,
                    DcCurrent | Dc | Sine | Resistor | Inductor | Capacitor | IdealTransformer
                    | Ground | Diode | TimedSwitch | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm
                    | Carrier | Comparator | Voltmeter | Ammeter | VoltageProbe | Label
                    | VoltageSensor | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2
                    | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta
                    | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
                    | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
                    | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Port
                    | InputPort | OutputPort | Subcircuit => continue,
                }
            };
            if let Some(input) = power_pin {
                let driver = signal_input(id, input, "a signal output")?;
                if let Some(kind) = scheduled_kind(driver) {
                    let (source, pin) = output_name(driver);
                    return Err(gate_consumer_error(
                        id,
                        input,
                        &format!("{source}.{pin}"),
                        kind,
                    ));
                }
                power_inputs.insert(id.as_str(), (input, driver));
                if input == "r" {
                    resistance_consumers.entry(driver).or_insert(id.as_str());
                }
                continue;
            }
            let terminal = format!("{id}.g");
            let mut driver = signal_input(id, "g", "a gate driver")?;
            // A NOT chain switches the gate at its source's own transitions.
            let mut inverters: Vec<usize> = Vec::new();
            while driver < parts.len() && parts[driver].1.kind() == PartKind::Not {
                if let Some(start) = inverters.iter().position(|&i| i == driver) {
                    let ids: Vec<_> = inverters[start..].iter().map(|&i| parts[i].0).collect();
                    return Err(Error::invalid(
                        parts[driver].0,
                        format!("Algebraic loop: {}", ids.join(", ")),
                    ));
                }
                inverters.push(driver);
                driver = signal_input(parts[driver].0, "in", "a signal output")?;
            }
            let source = if driver < parts.len() && is_logic(parts[driver].1.kind()) {
                check_gate_logic(&terminal, driver, &inverters)?;
                GateSource::Signal { output: driver }
            } else if scheduled_kind(driver) == Some(PartKind::PhaseShiftPwm) {
                GateSource::PhaseShift {
                    pwm: output_name(driver).0,
                    output: driver,
                }
            } else if is_scheduled_output(driver) {
                let (pwm, name) = output_name(driver);
                if !matches!(name, "gateA" | "gateB") {
                    unreachable!("only digital PWM gates are signal outputs");
                }
                GateSource::Digital {
                    pwm,
                    b: name == "gateB",
                }
            } else {
                let (source_id, pin) = output_name(driver);
                match parts[indices[source_id]].1.kind() {
                    PartKind::Pwm | PartKind::DutyPwm => GateSource::Pwm(source_id),
                    PartKind::Comparator => GateSource::Signal { output: driver },
                    _ => {
                        let Some(&not) = inverters.last() else {
                            let mut error = Error::invalid(
                                id,
                                format!(
                                    "{terminal} requires a PWM or comparator output, got {source_id}.{pin}"
                                ),
                            )
                            .with_reason("invalidGateDriver");
                            error.related_ids =
                                vec![terminal.to_owned(), format!("{source_id}.{pin}")];
                            return Err(error);
                        };
                        let not = parts[not].0;
                        let mut error = Error::invalid(
                            not,
                            format!(
                                "{not} drives {terminal} but inverts {source_id}.{pin}: a NOT driving \
                                 a gate requires a PWM, comparator or digital PWM gate output"
                            ),
                        )
                        .with_reason("invalidGateInverterInput");
                        error.related_ids = vec![terminal.to_owned(), format!("{source_id}.{pin}")];
                        error.chain = Some(
                            inverters
                                .iter()
                                .rev()
                                .map(|&i| parts[i].0.to_owned())
                                .collect(),
                        );
                        return Err(error);
                    }
                }
            };
            gates.insert(id.as_str(), (source, inverters.len() % 2 == 1));
            gate_inverters.extend(inverters);
        }
        if parts.is_empty() {
            return Ok(None);
        }

        let mut blocks = Vec::new();
        let mut samplers = Vec::new();
        let mut recorded = Vec::new();
        for (owner, &(id, part)) in parts.iter().enumerate() {
            let mut inputs = Vec::new();
            for (pin, _, _) in part
                .pins()
                .into_iter()
                .filter(|(_, _, kind)| *kind == PinKind::SignalInput)
            {
                let driver = signal_input(id, &pin, "a signal output")?;
                if let Some(kind) = scheduled_kind(driver)
                    && part.kind() != PartKind::Not
                    && !is_logic(part.kind())
                {
                    let (source, output) = output_name(driver);
                    return Err(gate_consumer_error(
                        id,
                        &pin,
                        &format!("{source}.{output}"),
                        kind,
                    ));
                }
                inputs.push(driver);
            }
            if part.record.output && part.kind() != PartKind::PhaseShiftPwm {
                recorded.push(blocks.len());
            }
            if part.kind() == PartKind::Sampler {
                samplers.push(Sampler {
                    index: blocks.len(),
                    clock: LocalClock::new(
                        document,
                        &part.sample_timing(id)?.expect("validated SOC"),
                    )?,
                    boundary_input: None,
                    evaluated: false,
                });
            }
            let name = primary_pins[owner];
            let mut equation = Equation::from_part(document, id, part, name)?;
            if let Equation::DigitalPwm { outputs, .. } = &mut equation {
                *outputs = extra_outputs[&format!("{id}.{}", digital_pwm::OUTPUTS[0])];
            } else if let Equation::PhaseShiftPwm { outputs } = &mut equation {
                *outputs = extra_outputs[&format!("{id}.{}", PHASE_SHIFT_GATES[0])];
            }
            blocks.push(Block {
                id,
                name,
                equation,
                inputs,
                deferred: false,
                clock: None,
                held: false,
                trial_input: false,
                reusable: false,
                sample_input: false,
                interval_input: false,
                interval_switching: false,
            });
        }
        let mut probes = Vec::new();
        for &(owner, name) in &extras {
            let (id, part) = parts[owner];
            if name == "pi" && part.record.type2_pi {
                probes.push((Channel::type2_pi(id), blocks.len()));
            }
            if part.record.output && part.kind() != PartKind::Type2 {
                recorded.push(blocks.len());
            }
            let (equation, inputs) = if part.kind() == PartKind::Type2 {
                // Keep the public slot as the last limiter. Every evaluation path
                // sees the same PI -> pole -> limiter graph, even in feedback.
                let inputs = if name == "pi" {
                    let pole = blocks.len() + 1;
                    std::mem::replace(&mut blocks[owner].inputs, vec![pole])
                } else {
                    vec![blocks.len() - 1]
                };
                (Equation::from_part(document, id, part, name)?, inputs)
            } else if matches!(part.kind(), PartKind::DigitalPwm | PartKind::PhaseShiftPwm) {
                (Equation::ScheduledOutput, Vec::new())
            } else {
                (
                    Equation::Transform(TransformOutput::new(part, name)),
                    blocks[owner].inputs.clone(),
                )
            };
            blocks.push(Block {
                id,
                name,
                equation,
                inputs,
                deferred: part.kind() == PartKind::PhaseShiftPwm,
                clock: None,
                held: false,
                trial_input: false,
                reusable: false,
                sample_input: false,
                interval_input: false,
                interval_switching: false,
            });
        }
        if let Some(request) = request {
            let index = indices[request.block_id];
            request.validate(injection::reference(document, &blocks, index)?)?;
            let block = &mut blocks[index];
            block.equation = Equation::Injection(Box::new(Tone::new(request)));
            let input = block.inputs[0];
            if !recorded.contains(&index) {
                recorded.push(index);
            }
            probes.push((Channel::part_name(request.block_id, "in"), input));
        }
        let owner_of = |index| extra(index).map_or(index, |(owner, _)| owner);
        let graph: Vec<_> = blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                // Scheduled gate outputs are set by the solver. Logic keeps all of
                // its inputs, because the others can still order it or close a loop.
                let inputs = if matches!(block.equation, Equation::Not { .. })
                    && block.inputs.iter().copied().any(is_scheduled_output)
                {
                    &[]
                } else {
                    immediate_inputs(parts[owner_of(index)].1, &block.inputs)
                };
                (block.id, inputs)
            })
            .collect();
        let FeedbackOrder {
            blocks: order,
            components: feedback_components,
            component_of: feedback_of,
        } = feedback_order(&graph, &blocks)?;
        // Scheduled gates, NOTs and logic of them drive switch gates, NOTs and logic only.
        let mut digital_nots = Vec::new();
        let mut scheduled_logic: Vec<usize> = Vec::new();
        // The PWM kind behind each block set after the gates are published.
        let mut scheduled_source: BTreeMap<usize, PartKind> = BTreeMap::new();
        for &index in &order {
            let driver = blocks[index].inputs.first().copied();
            if matches!(blocks[index].equation, Equation::Not { .. })
                && driver.is_some_and(|d| is_scheduled_output(d) || digital_nots.contains(&d))
            {
                blocks[index].equation = Equation::Not { digital: true };
                digital_nots.push(index);
            }
            let block = &mut blocks[index];
            let source = match block.equation {
                Equation::Not { .. } | Equation::Logic { .. } => {
                    block.inputs.iter().find_map(|&driver| {
                        scheduled_kind(driver).or_else(|| scheduled_source.get(&driver).copied())
                    })
                }
                _ => None,
            };
            let Some(source) = source else {
                continue;
            };
            scheduled_source.insert(index, source);
            match &mut block.equation {
                Equation::Not { digital: true } => continue,
                Equation::Not { digital } => *digital = true,
                Equation::Logic { scheduled, .. } => *scheduled = true,
                _ => unreachable!("scheduled logic"),
            }
            scheduled_logic.push(index);
        }
        let check_consumer = |id: &str, pin: &str, driver: usize| {
            scheduled_source.get(&driver).map_or(Ok(()), |&kind| {
                let logic = parts[driver].1.kind();
                Err(scheduled_logic_consumer_error(
                    id,
                    pin,
                    blocks[driver].id,
                    logic,
                    kind,
                ))
            })
        };
        for (block, &(id, part)) in blocks.iter().zip(&parts) {
            if matches!(
                block.equation,
                Equation::Not { .. } | Equation::Logic { .. }
            ) {
                continue;
            }
            if part.kind() == PartKind::Type2 {
                // The public slot now reads the pole. Check the actual external pin.
                check_consumer(id, "in", signal_input(id, "in", "a signal output")?)?;
                continue;
            }
            let pins = part
                .pins()
                .into_iter()
                .filter(|(_, _, kind)| *kind == PinKind::SignalInput);
            for ((pin, _, _), &driver) in pins.zip(&block.inputs) {
                check_consumer(id, &pin, driver)?;
            }
        }
        for (&id, &(input, driver)) in &power_inputs {
            check_consumer(id, input, driver)?;
        }
        let mut timings: Vec<Vec<SampleTiming>> = vec![Vec::new(); blocks.len()];
        for &index in &order {
            if let Some(component) = feedback_of[index] {
                let members = &feedback_components[component];
                if index == members[0] {
                    let mut deferred = false;
                    for &member in members {
                        let block = &blocks[member];
                        let part = parts[owner_of(member)].1;
                        let external = block
                            .inputs
                            .iter()
                            .filter(|&&driver| feedback_of[driver] != Some(component));
                        if feedback_clock(
                            member,
                            part.sample_timing(block.id)?.is_some(),
                            external.clone(),
                            &timings,
                        )
                        .is_some()
                        {
                            return Err(Error::invalid(
                                block.id,
                                format!(
                                    "Continuous feedback loop at {} requires unclocked inputs and blocks",
                                    block.id
                                ),
                            ));
                        }
                        deferred |= external.into_iter().any(|&driver| blocks[driver].deferred);
                    }
                    for &member in members {
                        blocks[member].deferred = deferred;
                    }
                }
                continue;
            }
            let block = &blocks[index];
            if matches!(block.equation, Equation::ScheduledOutput) {
                continue;
            }
            let part = parts[owner_of(index)].1;
            let timing = resolve_timing(index, block.id, part, &block.inputs, &mut timings)?;
            let deferred = matches!(
                block.equation,
                Equation::Sensor(..)
                    | Equation::Logic {
                        scheduled: true,
                        ..
                    }
            ) || block.inputs.iter().any(|&driver| blocks[driver].deferred);
            if part.kind() == PartKind::DigitalPwm {
                check_isr_inputs(&blocks, &parts, &indices, index)?;
            }
            if let Some(timing) = timing
                && !matches!(block.equation, Equation::Sampler)
            {
                blocks[index].clock = Some(LocalClock::new(document, &timing)?);
            }
            blocks[index].deferred = deferred;
        }

        // Sampling breaks instantaneous dependence, but both the signal and its
        // clock source can affect the power stage on a later step.
        let mut clock_inputs = vec![None; blocks.len()];
        for (i, (id, part)) in parts.iter().enumerate() {
            clock_inputs[i] = part
                .sample_timing(id)?
                .and_then(|t| t.pwm().map(|pwm| indices[pwm]));
        }
        let include_inputs = |ancestors: &mut [bool], through_clocks: bool| {
            let mut pending: Vec<_> = (0..blocks.len()).filter(|&i| ancestors[i]).collect();
            while let Some(i) = pending.pop() {
                if !through_clocks
                    && (blocks[i].clock.is_some()
                        || matches!(
                            blocks[i].equation,
                            Equation::Sampler | Equation::Pwm | Equation::DutyPwm { .. }
                        ))
                {
                    continue;
                }
                for &driver in blocks[i].inputs.iter().chain(clock_inputs[i].iter()) {
                    if !ancestors[driver] {
                        ancestors[driver] = true;
                        pending.push(driver);
                    }
                }
            }
        };
        let mut drives_power = vec![false; blocks.len()];
        for &inverter in &gate_inverters {
            drives_power[inverter] = true;
        }
        for (source, _) in gates.values() {
            drives_power[match *source {
                GateSource::Signal { output } => output,
                GateSource::Pwm(id)
                | GateSource::Digital { pwm: id, .. }
                | GateSource::PhaseShift { pwm: id, .. } => indices[id],
            }] = true;
        }
        // Digital PWM events are always accepted boundaries, even when no
        // switch uses its gates. Logic of those gates is a power block only
        // where a switch gate reads it, as traced above. Otherwise it is an
        // observer, and what it reads does not split the step.
        for (index, block) in blocks.iter().enumerate() {
            if matches!(
                block.equation,
                Equation::DigitalPwm { .. }
                    | Equation::PhaseShiftPwm { .. }
                    | Equation::ScheduledOutput
            ) {
                drives_power[index] = true;
            }
        }
        for &(_, driver) in power_inputs.values() {
            drives_power[driver] = true;
        }
        include_inputs(&mut drives_power, true);

        // At a trial endpoint, evaluate time sources and stateless operators.
        // Sensors, clocks, comparators and controller states keep their last
        // accepted values until the next control boundary.
        let mut source_path = vec![false; blocks.len()];
        for &(_, driver) in power_inputs.values().filter(|(pin, _)| *pin == "in") {
            source_path[driver] = true;
        }
        for &index in order.iter().rev() {
            if source_path[index] {
                let block = &blocks[index];
                source_path[index] = feedback_of[index].is_none()
                    && block.clock.is_none()
                    && (block.equation.is_time_source() || block.equation.is_combinational());
                if source_path[index] {
                    for &driver in &block.inputs {
                        source_path[driver] = true;
                    }
                }
            }
        }
        let mut gate_inputs = vec![false; blocks.len()];
        for (driver, _) in gates.values() {
            if let GateSource::Signal { output } = *driver {
                gate_inputs[output] = true;
            }
        }
        include_inputs(&mut gate_inputs, false);

        let comparators: Vec<_> = blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                matches!(block.equation, Equation::Comparator).then_some(index)
            })
            .collect();
        // Follow continuous inputs through operators. A held input changes at
        // its own clock, not at every change of the signal being sampled.
        let mut comparator_paths: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &output in &comparators {
            let mut path = vec![false; blocks.len()];
            path[output] = true;
            include_inputs(&mut path, false);
            comparator_paths.insert(
                output,
                path.iter()
                    .enumerate()
                    .filter_map(|(index, &used)| used.then_some(index))
                    .collect(),
            );
        }
        // A SOC and a phase-shift PWM cycle read their signal inputs at the
        // event time. Held outputs keep their value until their own event,
        // which follows the capture.
        let mut sample_inputs = vec![false; blocks.len()];
        for sampler in &mut samplers {
            let driver = blocks[sampler.index].inputs[0];
            sampler.evaluated = blocks[driver].evaluated_at_capture();
            sample_inputs[driver] |= sampler.evaluated;
        }
        for block in &blocks {
            if matches!(block.equation, Equation::PhaseShiftPwm { .. }) {
                for &driver in &block.inputs {
                    sample_inputs[driver] |= blocks[driver].evaluated_at_capture();
                }
            }
        }
        include_inputs(&mut sample_inputs, false);
        let mut interval_inputs: Vec<_> = blocks
            .iter()
            .map(|block| {
                block.clock.is_none()
                    && matches!(
                        block.equation,
                        Equation::Pi { .. }
                            | Equation::Integrator { .. }
                            | Equation::TransferFunction(_)
                    )
            })
            .collect();
        include_inputs(&mut interval_inputs, false);
        let mut interval_ticks = false;
        let mut ancestors = gate_inputs.clone();
        for &index in &comparators {
            ancestors[index] = true;
        }
        include_inputs(&mut ancestors, false);
        let mut step_limit: Option<(&str, f64, f64)> = None;
        let mut search_sources = Vec::new();
        let mut nonlinear_blocks = vec![false; blocks.len()];
        for (index, block) in blocks.iter().enumerate() {
            if !ancestors[index] || block.clock.is_some() {
                continue;
            }
            match block.equation {
                Equation::Carrier { frequency, .. } => {
                    let period = 1.0 / frequency;
                    let bound = if period.is_finite() {
                        period / 10.0
                    } else {
                        // A tenth of a period can still fit when the full period overflows.
                        0.1 / frequency
                    };
                    if gate_inputs[index] && step_limit.is_none_or(|(_, limit, _)| bound < limit) {
                        step_limit = Some((block.id, bound, frequency));
                    }
                    search_sources.push(index);
                }
                Equation::Step { .. } | Equation::Ramp { .. } => search_sources.push(index),
                Equation::SineTheta { frequency, .. } if frequency > 0.0 => {
                    search_sources.push(index);
                }
                Equation::Sensor(..)
                | Equation::Integrator { .. }
                | Equation::Pi { .. }
                | Equation::TransferFunction(_)
                | Equation::Product(_)
                | Equation::MathFunction(_)
                | Equation::Injection(_)
                | Equation::Sin
                | Equation::Cos
                | Equation::Atan2
                | Equation::Limiter { .. } => nonlinear_blocks[index] = true,
                Equation::Transform(output) => nonlinear_blocks[index] = output.nonlinear(),
                _ => {}
            }
        }
        let physical_sources: Vec<_> = blocks
            .iter()
            .enumerate()
            .filter_map(|(i, block)| {
                (source_path[i] && block.equation.is_time_source()
                    || search_sources.binary_search(&i).is_ok()
                        && comparators.iter().any(|output| {
                            drives_power[*output]
                                && comparator_paths[output].binary_search(&i).is_ok()
                        }))
                .then_some(i)
            })
            .collect();
        let source_path = order.iter().copied().filter(|&i| source_path[i]).collect();
        let observation_sources = blocks
            .iter()
            .enumerate()
            .filter_map(|(i, block)| {
                let monitor_input = search_sources.binary_search(&i).is_ok();
                let observed_source = !drives_power[i]
                    && block.clock.is_none()
                    && matches!(
                        block.equation,
                        Equation::Step { .. } | Equation::Ramp { .. } | Equation::Carrier { .. }
                    );
                ((monitor_input || observed_source) && physical_sources.binary_search(&i).is_err())
                    .then_some(i)
            })
            .collect();
        let right_probe_outputs = comparators
            .iter()
            .copied()
            .filter(|output| {
                comparator_paths[output]
                    .iter()
                    .any(|&i| nonlinear_blocks[i] || search_sources.binary_search(&i).is_ok())
            })
            .collect();
        let comparator_event_paths = comparator_paths
            .iter()
            .map(|(&output, path)| {
                let events = path
                    .iter()
                    .copied()
                    .filter(|&i| {
                        matches!(
                            blocks[i].equation,
                            Equation::Comparator
                                | Equation::Step { .. }
                                | Equation::Ramp { .. }
                                | Equation::Carrier { .. }
                                | Equation::SineTheta { .. }
                        )
                    })
                    .collect();
                (output, events)
            })
            .collect();
        // Probes share the driver's held value and recording events without
        // participating in the dependency graph.
        for (&id, net) in signal_probes {
            let net = &connections.nets[net];
            let driver = net.flow.output.and_then(slot).ok_or_else(|| {
                net.describe_labels(
                    Error::unconnected_signal_input(id, &format!("{id}.p"), "a signal output"),
                    false,
                )
            })?;
            probes.push((id.to_owned(), driver));
        }
        let mut values = vec![0.0; blocks.len()];
        for (value, block) in values.iter_mut().zip(&blocks) {
            if let Equation::DigitalPwm { shadow, .. } = block.equation {
                *value = shadow;
            }
        }
        for &index in &digital_nots {
            values[index] = not(values[blocks[index].inputs[0]]);
        }
        let late_affected = vec![false; blocks.len()];
        // Follow direct inputs only. A cut state contributes its fixed
        // output, but its own next input is a separate history target.
        let mut needed = vec![false; blocks.len()];
        for (i, block) in blocks.iter().enumerate() {
            if matches!(block.equation, Equation::TransferFunction(_))
                || (feedback_of[i].is_some() && block.is_state())
            {
                needed[block.inputs[0]] = true;
            }
        }
        let mut history_path = Vec::new();
        for &i in order.iter().rev() {
            let block = &blocks[i];
            if needed[i]
                && block.clock.is_none()
                && !block.equation.breaks_feedback()
                && (block.equation.is_combinational()
                    || block.is_state()
                    || matches!(block.equation, Equation::Sensor(..)))
            {
                history_path.push(i);
                for &input in &block.inputs {
                    needed[input] = true;
                }
            }
        }
        history_path.reverse();
        let mut order: Vec<_> = order
            .into_iter()
            .filter_map(|index| match feedback_of[index] {
                Some(component) => {
                    (index == feedback_components[component][0]).then_some(blocks.len() + component)
                }
                None => Some(index),
            })
            .collect();
        let feedback = feedback_components
            .into_iter()
            .map(|members| members.into_iter().map(FeedbackBlock::new).collect())
            .collect();
        for (i, block) in blocks.iter_mut().enumerate() {
            block.held = matches!(
                block.equation,
                Equation::Sampler
                    | Equation::ScheduledOutput
                    | Equation::PhaseShiftPwm { .. }
                    | Equation::Not { digital: true }
                    | Equation::Logic {
                        scheduled: true,
                        ..
                    }
            );
            // Comparator and clocked outputs stay at their accepted values
            // until the earliest crossing has been located.
            let continuous =
                block.clock.is_none() && !matches!(block.equation, Equation::Comparator);
            block.sample_input = sample_inputs[i] && continuous;
            if interval_inputs[i] {
                interval_ticks |=
                    block.clock.is_some() || matches!(block.equation, Equation::Sampler);
                block.interval_switching = matches!(
                    block.equation,
                    Equation::Comparator | Equation::Pwm | Equation::DutyPwm { .. }
                );
                block.interval_input = continuous;
            }
            block.trial_input = ancestors[i] && continuous;
            block.reusable = block.trial_input
                && (block.equation.is_combinational()
                    || block.equation.is_time_source()
                    || matches!(
                        block.equation,
                        Equation::Sensor(..)
                            | Equation::Integrator { .. }
                            | Equation::Pi { .. }
                            | Equation::TransferFunction(_)
                    ));
        }
        // Held outputs are set outside evaluate. Only signal sources need
        // them in the order, to propagate jumps in stepped_values.
        if !power_inputs.values().any(|(pin, _)| *pin == "in") {
            order.retain(|&i| i >= blocks.len() || !blocks[i].held);
        }
        // Trials have no PWM clocks. Keep feedback markers in place so
        // evaluate still checks each component as a unit.
        let trial_order = order
            .iter()
            .copied()
            .filter(|&i| {
                i >= blocks.len()
                    || (blocks[i].trial_input
                        && !blocks[i].held
                        && !matches!(blocks[i].equation, Equation::Pwm))
            })
            .collect();
        let mut trial_states = Vec::new();
        let mut clocked_blocks = [Vec::new(), Vec::new()];
        let mut discontinuous_sources = Vec::new();
        let mut electrical_sensors = false;
        for (index, block) in blocks.iter().enumerate() {
            if matches!(
                block.equation,
                Equation::Pi { .. } | Equation::Integrator { .. } | Equation::TransferFunction(_)
            ) {
                trial_states.push(index);
            }
            if block.clock.is_some() {
                clocked_blocks[usize::from(drives_power[index])].push(index);
            }
            if matches!(
                block.equation,
                Equation::Step { .. }
                    | Equation::SineTheta { .. }
                    | Equation::Carrier { sawtooth: true, .. }
            ) {
                discontinuous_sources.push(index);
            }
            electrical_sensors |= matches!(block.equation, Equation::Sensor(..));
        }
        // On accepted steps between ticks, unclocked constants already
        // have their initial values. Keep component markers in place.
        let between_ticks = order
            .iter()
            .copied()
            .filter(|&i| {
                i >= blocks.len()
                    || (blocks[i].clock.is_none()
                        && !matches!(blocks[i].equation, Equation::Constant(_)))
            })
            .collect();
        let requested_s = circuit.simulation.time_step()?;
        let mut control = Self {
            interval_corners: discontinuous_sources
                .iter()
                .copied()
                .filter(|&i| interval_inputs[i])
                .collect(),
            interval_ticks,
            sine_sensors: Vec::new(),
            extrema_paths: comparators
                .iter()
                .map(|output| extrema::path(&blocks, &order, &comparator_paths[output]))
                .collect(),
            blocks,
            between_ticks,
            next_ticks: [f64::INFINITY; 2],
            command_read: None,
            order,
            trial_order,
            history_path,
            trial_states,
            feedback,
            values,
            recorded,
            probes,
            outputs: indices,
            gates,
            power_inputs,
            source_path,
            resistance_consumers,
            observer_comparators: comparators.iter().any(|&i| !drives_power[i]),
            drives_power,
            comparators,
            physical_sources,
            observation_sources,
            clocked_blocks,
            discontinuous_sources,
            electrical_sensors,
            comparator_paths,
            comparator_event_paths,
            scratch: Scratch::default(),
            right_probe_outputs,
            initial_probe_scale: requested_s.min(circuit.simulation.stop_time_s),
            step_limit: super::IntegrationStep::checked_limit(requested_s, step_limit)?,
            late_affected,
            captures: Vec::with_capacity(samplers.len()),
            samplers,
            digital_nots,
            scheduled_logic,
        };
        control.refresh_ticks();
        Ok(Some(control))
    }

    fn validate_periodic_events(&self, document: &Document, ac_sweep: bool) -> Result<(), Error> {
        const LIMIT: f64 = 1_000_000_000.0;
        fn display(value: f64) -> String {
            if !value.is_finite() {
                return "above f64 range".into();
            }
            if (1e-4..1e12).contains(&value) {
                return value.to_string();
            }
            let scientific = format!("{value:.11e}");
            let (digits, exponent) = scientific.split_once('e').expect("scientific notation");
            format!(
                "{}e{exponent}",
                digits.trim_end_matches('0').trim_end_matches('.')
            )
        }
        let stop = document.stop_time_s();
        let check = |id: &str, key: &str, frequency: f64| {
            let count = frequency * stop;
            if count <= LIMIT {
                return Ok(());
            }
            let advice = if ac_sweep {
                "Lower the block frequency or raise the minimum sweep frequency."
            } else {
                "Lower the frequency. If you set the stop time, you can also shorten it."
            };
            let message = format!(
                "{id}: estimated periodic events ({}) exceed the limit of {LIMIT} at {} Hz and stop time {} s. {advice}",
                display(count),
                display(frequency),
                display(stop)
            );
            let mut error = match key {
                "soc" | "sampleClock" => Error::field_domain(id, key, "frequency_Hz", message),
                _ => Error::parameter_domain(id, key, message),
            };
            error.actual = Some(serde_json::json!({
                "frequency_Hz": frequency, "stopTime_s": stop, "events": count, "acSweep": ac_sweep
            }));
            error.expected = Some(LIMIT.into());
            Err(error.with_reason("periodicEventLimitExceeded"))
        };
        // Count cycles per origin. Inherited clocks and PWM followers share
        // their source's frequency. Several edges can fall in one cycle.
        for (id, part) in document.control_parts() {
            let kind = part.kind();
            match kind {
                // A phase-shift PWM receives a live frequency command. Its
                // configured maximum does not tell us the number of cycles.
                PartKind::Pwm
                | PartKind::DutyPwm
                | PartKind::DigitalPwm
                | PartKind::PhaseShiftPwm => {
                    let key = if kind == PartKind::PhaseShiftPwm {
                        "minFrequency_Hz"
                    } else {
                        "frequency_Hz"
                    };
                    check(
                        id,
                        key,
                        slot_number(&part.parameters[key]).expect("validated frequency"),
                    )?;
                }
                _ => {
                    if let Some(SampleTiming::Fixed { frequency_hz, .. }) =
                        part.sample_timing(id)?
                    {
                        let key = if kind == PartKind::Sampler {
                            "soc"
                        } else {
                            "sampleClock"
                        };
                        check(id, key, frequency_hz)?;
                    }
                }
            }
        }
        // A sine voltage alone schedules no events. Only check corners
        // actually used by next_event, including observation-only paths.
        for &i in self
            .physical_sources
            .iter()
            .chain(&self.observation_sources)
        {
            let block = &self.blocks[i];
            if let Equation::SineTheta { frequency, .. } | Equation::Carrier { frequency, .. } =
                block.equation
            {
                check(block.id, "frequency_Hz", frequency)?;
            }
        }
        Ok(())
    }

    pub(super) fn drives_power(&self, index: usize) -> bool {
        self.drives_power[index]
    }

    pub(super) fn has_observation_events(&self) -> bool {
        self.observer_comparators
            || !self.observation_sources.is_empty()
            || self.blocks.iter().enumerate().any(|(i, block)| {
                !self.drives_power[i]
                    && (block.clock.is_some()
                        || matches!(
                            block.equation,
                            Equation::Sampler | Equation::DutyPwm { .. } | Equation::Pwm
                        ))
            })
    }

    pub(super) fn has_monitor(&self) -> bool {
        self.observer_comparators
    }

    pub(super) fn bind_sensor_devices(&mut self, devices: &[super::Device<'_>]) {
        for block in &mut self.blocks {
            if let Equation::Sensor(_, _, device) = &mut block.equation {
                *device = devices
                    .binary_search_by_key(&block.id, |device| device.id)
                    .expect("sensor has an electrical device");
            }
        }
        self.sine_sensors = self
            .comparators
            .iter()
            .map(|&output| extrema::SineSensor::bind(&self.blocks, output, devices))
            .collect();
    }

    pub(super) fn has_trial_boundary(&self, time: f64) -> bool {
        self.discontinuous_sources
            .iter()
            .any(|&i| self.blocks[i].equation.left_override(time).is_some())
            || self
                .clocked_blocks
                .iter()
                .flatten()
                .any(|&i| same_clock_time(self.blocks[i].clock.as_ref().unwrap().next(), time))
            || self
                .samplers
                .iter()
                .any(|s| same_clock_time(s.clock.next(), time))
    }

    // Only a latch, a clock advance or an observer commit changes these
    // minima. Preserve the physical/observer split and the original tick bits.
    fn refresh_ticks(&mut self) {
        for (physical, next) in self.next_ticks.iter_mut().enumerate() {
            *next = self.clocked_blocks[physical]
                .iter()
                .map(|&i| self.blocks[i].clock.as_ref().unwrap().next())
                .chain(
                    self.samplers
                        .iter()
                        .filter(|s| usize::from(self.drives_power[s.index]) == physical)
                        .map(|s| s.clock.next()),
                )
                .fold(f64::INFINITY, f64::min);
        }
    }

    fn before_ticks(&self, time: f64) -> bool {
        let next = self.next_ticks[0].min(self.next_ticks[1]);
        time < next && !same_clock_time(time, next)
    }

    pub(super) fn next_event(&self, time: f64, physical: bool) -> f64 {
        let sources = if physical {
            &self.physical_sources
        } else {
            &self.observation_sources
        };
        let corners = sources
            .iter()
            .map(|&index| self.blocks[index].equation.next_corner(time));
        corners.fold(self.next_ticks[usize::from(physical)], f64::min)
    }

    pub(super) fn step_limit(&self) -> Option<(&str, u64, f64)> {
        self.step_limit
    }

    /// Only continuous comparator inputs count as switching carriers.
    pub(super) fn switching_sources<'b>(
        &'b self,
        document: &'b Document,
    ) -> impl Iterator<Item = (&'a str, f64)> + 'b {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(move |(i, block)| {
                let frequency = match block.equation {
                    Equation::Pwm | Equation::DutyPwm { .. } | Equation::DigitalPwm { .. } => {
                        document.circuit().parts[block.id].parameters["frequency_Hz"].as_f64()?
                    }
                    // The command can change at every cycle, including after startup.
                    Equation::PhaseShiftPwm { .. } => {
                        document.circuit().parts[block.id].parameters["maxFrequency_Hz"].as_f64()?
                    }
                    Equation::Carrier { frequency, .. }
                        if self
                            .comparator_event_paths
                            .values()
                            .any(|path| path.binary_search(&i).is_ok()) =>
                    {
                        frequency
                    }
                    _ => return None,
                };
                Some((block.id, frequency))
            })
    }

    pub(super) fn gate(&self, id: &str) -> (GateSource<'a>, bool) {
        self.gates[id]
    }

    pub(super) fn power_input(&self, id: &str) -> usize {
        self.power_inputs[id].1
    }

    pub(super) fn signal_value(&self, index: usize) -> f64 {
        self.values[index]
    }

    pub(super) fn values(&self) -> &[f64] {
        &self.values
    }

    /// An output that changes only at a scheduled or located event: a PWM
    /// level, a comparator or a digital gate. A power input steps with it.
    /// Outputs that change only at their own instants: PWM, comparator,
    /// sampler and clocked block outputs.
    fn is_discrete(&self, index: usize) -> bool {
        let block = &self.blocks[index];
        block.clock.is_some()
            || matches!(
                block.equation,
                Equation::Pwm
                    | Equation::DutyPwm { .. }
                    | Equation::DigitalPwm { .. }
                    | Equation::PhaseShiftPwm { .. }
                    | Equation::ScheduledOutput
                    | Equation::Comparator
                    | Equation::Sampler
                    | Equation::Not { digital: true }
                    | Equation::Logic {
                        scheduled: true,
                        ..
                    }
            )
    }

    /// The left and right values of a boundary at `time`, from the `held`
    /// values before it. Discrete outputs take their new values and time
    /// sources their right values on the right side. Stateless operators
    /// and the direct feedthrough of transfer functions pass on the jump
    /// between the two sides. Sensors, controller states and continuous
    /// feedback loops keep their held values on both sides.
    pub(super) fn stepped_values(
        &self,
        time: f64,
        held: &[f64],
        [left, right]: &mut [Vec<f64>; 2],
    ) -> Result<(), Error> {
        debug_assert!(self.power_inputs.values().any(|(pin, _)| *pin == "in"));
        for side in [&mut *left, &mut *right] {
            side.clear();
            side.extend_from_slice(held);
        }
        // A continuous feedback loop stands for its members in the order
        // and keeps their held values.
        for &i in self.order.iter().filter(|&&i| i < self.blocks.len()) {
            let block = &self.blocks[i];
            if self.is_discrete(i) {
                right[i] = self.values[i];
            } else if block.equation.is_time_source() {
                right[i] = block.equation.source_value(time);
                left[i] = block.equation.left_override(time).unwrap_or(right[i]);
            } else if block.equation.is_combinational() {
                let evaluate = |side: &[f64]| {
                    block.equation.combinational_value(
                        block.id,
                        time,
                        |pin| side[block.inputs[pin]],
                        block.inputs.len(),
                    )
                };
                left[i] = evaluate(left)?;
                right[i] = if block
                    .inputs
                    .iter()
                    .all(|&driver| left[driver].to_bits() == right[driver].to_bits())
                {
                    left[i]
                } else {
                    evaluate(right)?
                };
            } else if let Equation::TransferFunction(space) = &block.equation {
                let input = block.inputs[0];
                right[i] = held[i] + space.feedthrough() * (right[input] - left[input]);
            }
        }
        Ok(())
    }

    // Right derivatives on the same path as source_values. The inputs
    // omitted from source_path are held between accepted control updates.
    #[cfg(test)]
    pub(super) fn source_slope(&self, time: f64, input: usize, values: &[f64]) -> Option<f64> {
        let mut slopes = vec![Some(0.); self.values.len()];
        for &i in &self.source_path {
            let block = &self.blocks[i];
            let slope = |pin: usize| slopes[block.inputs[pin]];
            let value = |pin: usize| values[block.inputs[pin]];
            slopes[i] = match &block.equation {
                Equation::Constant(_) | Equation::Step { .. } => Some(0.),
                Equation::Ramp {
                    start,
                    slope,
                    final_value,
                } => {
                    // Use next_corner's clock. A rounded product can still
                    // fall short of final_value at the end of the ramp.
                    let pending = |at| at > time && !same_clock_time(time, at);
                    Some(
                        if *slope != 0. && !pending(*start) && pending(start + final_value / slope)
                        {
                            *slope
                        } else {
                            0.
                        },
                    )
                }
                Equation::Limiter { min, max } => slope(0).map(|rate| {
                    let x = value(0);
                    // Convert one clock tolerance to input units. At the
                    // boundary retain only motion into the interval.
                    let at = |limit: f64| {
                        (x - limit).abs()
                            <= crate::CLOCK_EPSILON
                                * (x.abs().max(limit.abs()) + time.abs() * rate.abs())
                    };
                    if min == max {
                        0.
                    } else if at(*min) {
                        rate.max(0.)
                    } else if at(*max) {
                        rate.min(0.)
                    } else if x < *min || x > *max {
                        0.
                    } else {
                        rate
                    }
                }),
                Equation::SineTheta { frequency, .. } => Some(std::f64::consts::TAU * frequency),
                Equation::Gain(gain) => slope(0).map(|s| gain * s),
                Equation::MathFunction(expr) => expr.right_slope(time, value, slope),
                Equation::Transform(output) => (|| {
                    let n = block.inputs.len();
                    let rates = (0..n).map(slope).collect::<Option<Vec<_>>>()?;
                    if !output.nonlinear() {
                        return Some(output.value(|p| rates[p], n));
                    }
                    // Park and inverse Park are linear in the first two
                    // inputs. Differentiating sin/cos shifts theta by pi/2.
                    let fixed = output.value(|p| if p == 2 { value(p) } else { rates[p] }, n);
                    let angular = output.value(
                        |p| {
                            if p == 2 {
                                value(p) + std::f64::consts::FRAC_PI_2
                            } else {
                                value(p)
                            }
                        },
                        n,
                    );
                    Some(fixed + angular * rates[2])
                })(),
                Equation::Sin => slope(0).map(|s| value(0).cos() * s),
                Equation::Cos => slope(0).map(|s| -value(0).sin() * s),
                Equation::Product(divides) => divides
                    .iter()
                    .enumerate()
                    .try_fold((1., 0.), |(x, dx), (pin, divide)| {
                        let y = value(pin);
                        let dy = slope(pin)?;
                        if *divide {
                            if y == 0. {
                                return None;
                            }
                            Some((x / y, (dx - (x / y) * dy) / y))
                        } else {
                            Some((x * y, dx * y + x * dy))
                        }
                    })
                    .map(|(_, dx)| dx),
                Equation::Sum(weights) => weights
                    .iter()
                    .enumerate()
                    .map(|(pin, w)| slope(pin).map(|s| w * s))
                    .sum(),
                _ => None,
            };
        }
        slopes[input]
    }

    pub(super) fn source_endpoint(&self, time: f64, values: &mut Vec<f64>) -> Result<(), Error> {
        self.source_values(time, false, &self.values, values)
    }

    /// Evaluate the time sources and stateless operators that feed power
    /// inputs at `time`, on its `right` or left side, from `held` values of
    /// every other block.
    pub(super) fn source_values(
        &self,
        time: f64,
        right: bool,
        held: &[f64],
        values: &mut Vec<f64>,
    ) -> Result<(), Error> {
        values.clear();
        values.extend_from_slice(held);
        for &i in &self.source_path {
            let block = &self.blocks[i];
            values[i] = if !block.equation.is_time_source() {
                block.equation.combinational_value(
                    block.id,
                    time,
                    |pin| values[block.inputs[pin]],
                    block.inputs.len(),
                )?
            } else if right {
                block.equation.source_value(time)
            } else {
                block.equation.left_value(time)
            };
        }
        Ok(())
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
        self.values[index] = f64::from(high);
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

    pub(super) fn watch_command(&mut self, reader: &str, injection: &str) {
        if let Some(&reader) = self.outputs.get(reader) {
            self.command_read = Some(CommandRead {
                reader,
                source: self.output_index(injection),
                value: None,
            });
        }
    }

    pub(super) fn take_command_read(&mut self) -> Option<f64> {
        self.command_read.as_mut()?.value.take()
    }

    pub(super) fn duty(&self, index: usize) -> f64 {
        let Equation::DutyPwm { duty } = self.blocks[index].equation else {
            unreachable!("sampled PWM")
        };
        duty
    }

    pub(super) fn shadow(&self, index: usize) -> f64 {
        let Equation::DigitalPwm { shadow, .. } = self.blocks[index].equation else {
            unreachable!("digital PWM")
        };
        shadow
    }

    /// The frequency and every connected phase, in terminal order, for a cycle
    /// that starts at `time`. Like a sampler, it reads them before the boundary
    /// evaluates the controls accepted `interval` earlier, so this runs before
    /// `capture` publishes samples due at the same time.
    pub(super) fn phase_shift_inputs(
        &mut self,
        index: usize,
        time: f64,
        interval: f64,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<phase_shift_pwm::Command, Error> {
        let evaluated = |&driver: &usize| self.blocks[driver].evaluated_at_capture();
        if self.blocks[index].inputs.iter().any(evaluated) {
            self.sample_inputs(time, interval, &mut sense)?;
        }
        let mut read = |driver| {
            captured_input(
                &self.blocks,
                &self.values,
                &self.scratch,
                driver,
                time,
                &mut sense,
            )
        };
        let inputs = &self.blocks[index].inputs;
        let mut phases = [0.0; MAX_LEGS - 1];
        for (phase, &input) in phases.iter_mut().zip(&inputs[1..]) {
            *phase = read(input);
        }
        Ok((read(inputs[0]), phases))
    }

    pub(super) fn set_phase_shift_outputs(&mut self, index: usize, gates: &[bool]) {
        let Equation::PhaseShiftPwm { outputs } = self.blocks[index].equation else {
            unreachable!("phase-shift PWM")
        };
        self.set_scheduled_outputs(outputs, gates.iter().copied().map(f64::from));
    }

    /// Publish a digital PWM's outputs after its boundary events.
    pub(super) fn set_digital_outputs(
        &mut self,
        index: usize,
        values: [f64; digital_pwm::OUTPUTS.len()],
    ) {
        let Equation::DigitalPwm { outputs, .. } = self.blocks[index].equation else {
            unreachable!("digital PWM")
        };
        self.set_scheduled_outputs(outputs, values);
    }

    fn set_scheduled_outputs(&mut self, outputs: usize, values: impl IntoIterator<Item = f64>) {
        for (offset, value) in values.into_iter().enumerate() {
            self.values[outputs + offset] = value;
        }
        for &index in &self.digital_nots {
            self.values[index] = not(self.values[self.blocks[index].inputs[0]]);
        }
    }

    /// Set the logic of scheduled gates. Several PWMs can publish at one instant,
    /// so this runs once after all of them and no partial level is ever applied.
    /// An observation event publishes no gate, but another input can change there.
    pub(super) fn settle_scheduled_logic(&mut self) {
        for &index in &self.scheduled_logic {
            let block = &self.blocks[index];
            let mut inputs = block.inputs.iter().map(|&driver| self.values[driver]);
            self.values[index] = match block.equation {
                Equation::Logic { operator, .. } => operator.value(inputs),
                _ => not(inputs.next().expect("NOT input")),
            };
        }
    }

    pub(super) fn initially_known(&self, index: usize) -> bool {
        !self.blocks[index].deferred
    }

    /// Keep the boundary's sampler inputs for on/off-center SOCs created
    /// when this PWM latches a new duty at `time`.
    pub(super) fn preserve_pwm_inputs(
        &mut self,
        id: &str,
        time: f64,
        interval: f64,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        let centered = |sampler: &Sampler| matches!(&sampler.clock, LocalClock::PwmCenter { pwm, .. } if pwm == id);
        if self.samplers.iter().any(|s| centered(s) && s.evaluated) {
            self.sample_inputs(time, interval, &mut sense)?;
        }
        for sampler in &mut self.samplers {
            if centered(sampler) {
                let driver = self.blocks[sampler.index].inputs[0];
                if !matches!(self.blocks[driver].equation, Equation::Sensor(..)) {
                    sampler.boundary_input = Some(captured_input(
                        &self.blocks,
                        &self.values,
                        &self.scratch,
                        driver,
                        time,
                        &mut sense,
                    ));
                }
            }
        }
        Ok(())
    }

    /// Move `other`'s sampler input scratch here, so a trial copy reuses it.
    pub(super) fn take_scratch(&mut self, other: &mut Self) {
        self.scratch = std::mem::take(&mut other.scratch);
        // Observation and accepted graphs may have different starting
        // histories even at identical times. Transfer only the allocation.
        self.scratch.time = None;
        self.scratch.interval = None;
    }

    /// Evaluate the signal inputs of samplers and phase-shift PWM cycles at
    /// `time` from the state accepted `interval` earlier: time sources at
    /// their left value, operators and controller states advanced to `time`,
    /// sensors from the left electrical solution. Held outputs keep their
    /// values.
    // One shared instance keeps this rare path out of the step loop.
    #[inline(never)]
    fn sample_inputs(
        &mut self,
        time: f64,
        interval: f64,
        sense: &mut dyn FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        if self.scratch.time == Some((time, interval)) {
            return Ok(());
        }
        self.scratch.time = None;
        self.left_endpoint(time, interval, Evaluation::Sample, sense)?;
        self.scratch.time = Some((time, interval));
        Ok(())
    }

    #[inline(never)]
    fn left_endpoint(
        &mut self,
        time: f64,
        interval: f64,
        evaluation: Evaluation,
        sense: &mut dyn FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        let mut scratch = self
            .scratch
            .control
            .take()
            .unwrap_or_else(|| Box::new(self.clone()));
        if !matches!(evaluation, Evaluation::Interval { sampled: true, .. }) {
            scratch.reset_trial(self);
        }
        let evaluated = scratch.evaluate(time, interval, evaluation, &[], &[], None, None, sense);
        self.scratch.control = Some(scratch);
        evaluated
    }

    pub(super) fn latch_pwm(&mut self, id: &str, cycle: u64, frequency: f64, duty: f64) {
        for clock in self
            .samplers
            .iter_mut()
            .map(|sampler| &mut sampler.clock)
            .chain(
                self.blocks
                    .iter_mut()
                    .filter_map(|block| block.clock.as_mut()),
            )
        {
            clock.latch(id, cycle, frequency, duty);
        }
        self.refresh_ticks();
    }

    /// Capture the SOCs due at `time`, before the boundary evaluates the
    /// controls accepted `interval` earlier.
    pub(super) fn capture(
        &mut self,
        time: f64,
        interval: f64,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        let ticks = !self.before_ticks(time);
        if ticks
            && self
                .samplers
                .iter()
                .any(|s| s.evaluated && same_clock_time(s.clock.next(), time))
        {
            self.sample_inputs(time, interval, &mut sense)?;
        }
        // Phase commands and centered SOCs may already have started this
        // endpoint. Complete it before publishing any new held values.
        let sampled = self.scratch.time == Some((time, interval));
        self.scratch.interval = if interval > 0.0
            && (sampled
                || self.interval_ticks && ticks
                || self
                    .interval_corners
                    .iter()
                    .any(|&i| self.blocks[i].equation.left_override(time).is_some()))
        {
            // Keep errors local until this endpoint is actually published.
            Some(
                self.left_endpoint(
                    time,
                    interval,
                    Evaluation::Interval {
                        sampled,
                        after: None,
                    },
                    &mut sense,
                )
                .map_err(Box::new),
            )
        } else {
            None
        };
        if self.samplers.is_empty() || !ticks {
            return Ok(());
        }
        self.capture_due(time, false, sense)
    }

    /// Capture again after a PWM has latched. Returns whether anything changed
    /// that the update of this boundary has already read.
    pub(super) fn capture_after_latch(
        &mut self,
        time: f64,
        sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        self.late_affected.fill(false);
        self.capture_due(time, true, sense)?;
        self.evaluate(time, 0.0, Evaluation::Late, &[], &[], None, None, |_, _| {
            unreachable!("late evaluation uses already evaluated sensors")
        })
    }

    fn capture_due(
        &mut self,
        time: f64,
        after_latch: bool,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        // Capture simultaneously from the pre-event electrical solution and
        // the signals evaluated at that instant.
        for sampler in &mut self.samplers {
            // Discard the saved input after this boundary even if the SOC is later.
            let boundary_input = if after_latch {
                sampler.boundary_input.take()
            } else {
                None
            };
            if same_clock_time(sampler.clock.next(), time) {
                let driver = self.blocks[sampler.index].inputs[0];
                let value = boundary_input.unwrap_or_else(|| {
                    captured_input(
                        &self.blocks,
                        &self.values,
                        &self.scratch,
                        driver,
                        time,
                        &mut sense,
                    )
                });
                self.captures.push((sampler.index, value));
                sampler.clock.advance();
                verify_advance(self.blocks[sampler.index].id, &sampler.clock, time)?;
                if after_latch {
                    self.late_affected[sampler.index] = true;
                }
            }
        }
        if !self.captures.is_empty() {
            self.refresh_ticks();
        }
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
            self.values[index] = value;
            #[cfg(test)]
            super::boundary_trace::captured(time, block.id, value);
        }
        Ok(())
    }

    pub(super) fn prepare_initial(
        &mut self,
        grid_end: f64,
        clocks: &[super::Clock<'_>],
    ) -> Result<(), Error> {
        // Held blocks may be absent from order. The sampler's pre-capture
        // zero is known even when its sensor input has not been solved.
        for sampler in &self.samplers {
            self.blocks[sampler.index].deferred = false;
            self.values[sampler.index] = 0.;
        }
        // The compiler orders each feedback component with its state
        // inputs cut. No prediction, correction or clock advance at t=0.
        for position in 0..self.order.len() {
            let entry = self.order[position];
            if entry < self.blocks.len() {
                self.prepare_output(entry, grid_end, clocks)?;
            } else {
                let group = entry - self.blocks.len();
                for j in 0..self.feedback[group].len() {
                    self.prepare_output(self.feedback[group][j].index, grid_end, clocks)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn finish_initial(
        &mut self,
        clocks: &[super::Clock<'_>],
        probe: &mut RightProbe<'a, '_>,
        sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        self.evaluate(
            0.0,
            0.0,
            Evaluation::Finish,
            clocks,
            &[],
            Some(probe),
            None,
            sense,
        )
    }

    /// Keep the published PI output, including a limited candidate whose
    /// increment was refused, until a new input exposes the stored integral.
    fn pi_after_switch(&self, index: usize, input: f64) -> f64 {
        let block = &self.blocks[index];
        if input == self.values[block.inputs[0]] {
            return self.values[index];
        }
        let Equation::Pi {
            kp,
            state,
            min,
            max,
            ..
        } = block.equation
        else {
            unreachable!("PI")
        };
        (kp * input + state).clamp(min, max)
    }

    /// Read the settled solution without publishing any outputs.
    pub(super) fn start_interval(
        &mut self,
        time: f64,
        values: &mut Vec<f64>,
        sense: impl Fn(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        if self.feedback.is_empty()
            && self.history_path.is_empty()
            && !self
                .trial_states
                .iter()
                .any(|&i| matches!(self.blocks[i].equation, Equation::TransferFunction(_)))
        {
            return Ok(());
        }
        values.clone_from(&self.values);
        for &i in &self.history_path {
            let block = &self.blocks[i];
            let input = |pin: usize| values[block.inputs[pin]];
            let value = match &block.equation {
                Equation::Sensor(q, gain, device) => sense(*device, *q) * gain,
                Equation::Pi { .. } => self.pi_after_switch(i, input(0)),
                Equation::TransferFunction(space) => space.output_for(input(0)),
                equation => {
                    equation.combinational_value(block.id, time, input, block.inputs.len())?
                }
            };
            if !value.is_finite() {
                return Err(Error::invalid(
                    block.id,
                    format!("Non-finite control output at {time} s"),
                ));
            }
            values[i] = value;
        }
        for &i in &self.trial_states {
            let block = &mut self.blocks[i];
            if let Equation::TransferFunction(space) = &mut block.equation {
                let u = Some(values[block.inputs[0]]);
                match space {
                    TransferState::Low(s) => s.input = u,
                    TransferState::High(s) => s.input = u,
                }
            }
        }
        for member in self.feedback.iter_mut().flatten() {
            member.previous_input = values[self.blocks[member.index].inputs[0]];
        }
        Ok(())
    }

    pub(super) fn run_step(
        &mut self,
        clocks: &[super::Clock<'_>],
        time: f64,
        h: f64,
        crossings: &[super::ComparatorEdge],
        probe: Option<&mut RightProbe<'a, '_>>,
        endpoint: Option<&Self>,
        sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        self.evaluate(
            time,
            h,
            Evaluation::Accept,
            clocks,
            crossings,
            probe,
            endpoint,
            sense,
        )
    }

    pub(super) fn observe(
        &mut self,
        time: f64,
        h: f64,
        crossings: &[super::ComparatorEdge],
        clocks: &[super::Clock<'_>],
        probe: &mut RightProbe<'a, '_>,
        sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        self.evaluate(
            time,
            h,
            Evaluation::Observe,
            clocks,
            crossings,
            Some(probe),
            None,
            sense,
        )
    }

    /// Keep only what an observation event at `time` changed: observer blocks
    /// with their own event there and the observer blocks that read them.
    /// Other held values and all controller states stay at the accepted
    /// boundary, so the event cannot change what another block samples.
    pub(super) fn retain_observation_event(&mut self, trial: &Self, previous: f64, time: f64) {
        let mut affected: Vec<_> = self
            .blocks
            .iter()
            .zip(&trial.blocks)
            .enumerate()
            .map(|(i, (block, updated))| {
                !self.drives_power[i]
                    && match block.equation {
                        Equation::Comparator | Equation::Pwm | Equation::DutyPwm { .. } => {
                            trial.values[i] != self.values[i]
                        }
                        _ if block.clock.is_some() => {
                            block.clock.as_ref().map(LocalClock::next)
                                != updated.clock.as_ref().map(LocalClock::next)
                        }
                        ref source if source.is_time_source() => {
                            same_clock_time(source.next_corner(previous), time)
                        }
                        _ => false,
                    }
            })
            .collect();
        for (sampler, updated) in self.samplers.iter().zip(&trial.samplers) {
            if !self.drives_power[sampler.index] && sampler.clock.next() != updated.clock.next() {
                affected[sampler.index] = true;
            }
        }
        // Power blocks never read observer blocks, so the closure stays
        // inside the observer graph.
        let mut grown = true;
        while grown {
            grown = false;
            for (i, block) in self.blocks.iter().enumerate() {
                if !affected[i] && block.inputs.iter().any(|&driver| affected[driver]) {
                    affected[i] = true;
                    grown = true;
                }
            }
        }
        for (i, block) in self.blocks.iter_mut().enumerate() {
            if affected[i] {
                self.values[i] = trial.values[i];
                if block.clock.is_some() || matches!(block.equation, Equation::DutyPwm { .. }) {
                    block.clone_from(&trial.blocks[i]);
                }
            }
        }
        for (sampler, updated) in self.samplers.iter_mut().zip(&trial.samplers) {
            if affected[sampler.index] {
                sampler.clone_from(updated);
            }
        }
        self.refresh_ticks();
    }

    // Keep the evaluation mode visible at each call site. Trial and sample
    // passes never publish a proposal. Keep the rare commits out of line.
    #[inline(always)]
    fn evaluate(
        &mut self,
        time: f64,
        interval: f64,
        evaluation: Evaluation,
        clocks: &[super::Clock<'_>],
        crossings: &[super::ComparatorEdge],
        mut probe: Option<&mut RightProbe<'a, '_>>,
        endpoint: Option<&Self>,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<(), Error> {
        let trial = matches!(
            evaluation,
            Evaluation::Trial
                | Evaluation::Sample
                | Evaluation::Interval { .. }
                | Evaluation::RightProbe { .. }
        );
        let sample = matches!(evaluation, Evaluation::Sample | Evaluation::Interval { .. });
        let needed = |block: &Block<'_>| match evaluation {
            Evaluation::Interval { sampled, .. } => {
                block.interval_input && !(sampled && block.sample_input)
            }
            _ => block.sample_input,
        };
        let order = if let Evaluation::Interval {
            after: Some(output),
            ..
        } = evaluation
        {
            let pos = self
                .order
                .iter()
                .position(|&i| i == output)
                .expect("switching block in control order");
            &self.order[pos + 1..]
        } else if evaluation == Evaluation::Trial {
            debug_assert!(clocks.is_empty());
            &self.trial_order[..]
        } else if evaluation == Evaluation::Accept && self.before_ticks(time) {
            &self.between_ticks[..]
        } else {
            &self.order[..]
        };
        let publishing = matches!(evaluation, Evaluation::Accept | Evaluation::Observe);
        if publishing
            && matches!(self.scratch.interval, Some(Err(_)))
            && let Some(Err(error)) = self.scratch.interval.take()
        {
            return Err(*error);
        }
        let mut advanced = false;
        for &index in order {
            if index >= self.blocks.len() {
                let component = &mut self.feedback[index - self.blocks.len()];
                let first = component[0].index;
                let deferred = self.blocks[first].deferred;
                if evaluation == Evaluation::Late
                    || trial
                        && !(if sample {
                            needed(&self.blocks[first])
                        } else {
                            self.blocks[first].trial_input
                        })
                    || matches!(
                        evaluation,
                        Evaluation::RightProbe {
                            preparing: true,
                            ..
                        }
                    ) && deferred
                {
                    continue;
                }
                if publishing && self.scratch.interval.is_some() {
                    let left = self.scratch.control.as_deref().unwrap();
                    let group = index - self.blocks.len();
                    component.clone_from(&left.feedback[group]);
                    publish_feedback(component, &mut self.blocks, &mut self.values, left, time)?;
                } else {
                    evaluate_feedback(
                        component,
                        &mut self.blocks,
                        &mut self.values,
                        time,
                        interval,
                    )?;
                }
                #[cfg(test)]
                if evaluation == Evaluation::Accept {
                    for member in &*component {
                        self.blocks[member.index].trace_commit(interval, self.values[member.index]);
                    }
                }
                continue;
            }
            if matches!(evaluation, Evaluation::RightProbe { output, .. } if index == output) {
                break;
            }
            let block = &self.blocks[index];
            let skip = match evaluation {
                Evaluation::Trial => false,
                _ if block.held => true,
                _ if clocks.is_empty() && matches!(block.equation, Equation::Pwm) => true,
                Evaluation::Accept | Evaluation::Finish => false,
                Evaluation::Sample | Evaluation::Interval { .. } => !needed(block),
                Evaluation::RightProbe { preparing, .. } => {
                    !block.trial_input || preparing && block.deferred
                }
                Evaluation::Observe => {
                    self.drives_power[index] && matches!(block.equation, Equation::Comparator)
                }
                Evaluation::Late => {
                    block.clock.is_none()
                        && (!block.equation.is_combinational()
                            || !block
                                .inputs
                                .iter()
                                .any(|&driver| self.late_affected[driver]))
                }
            };
            if skip {
                continue;
            }
            let mut comparator_high = false;
            if matches!(block.equation, Equation::Comparator) {
                let difference = self.difference(index);
                comparator_high = if let Some(edge) = crossings
                    .iter()
                    .find(|edge| edge.output == index && edge.difference == difference)
                {
                    edge.high
                } else {
                    // All control evaluations merged at this clock instant read
                    // the same left electrical solution, including trial sensors.
                    let mut right_difference = difference;
                    let check_coincident = probe.is_some()
                        && time > 0.0
                        && self.comparator_event_paths[&index].iter().any(|&i| {
                            crossings.iter().any(|edge| edge.output == i)
                                || same_clock_time(
                                    time,
                                    self.blocks[i].equation.next_corner(time - interval),
                                )
                        });
                    // A change of slope can place another comparator's root within this
                    // very clock instant even when its inputs are distinguishable here.
                    if check_coincident && difference != 0.0 {
                        let mut last = time + super::CLOCK_EPSILON * time;
                        if !same_clock_time(time, last) {
                            last = last.next_down();
                        }
                        if last > time {
                            right_difference =
                                self.probe_comparator(index, time, last, false, &mut sense)?;
                        }
                    }
                    if right_difference == 0.0
                        && let Some(probe) = &mut probe
                        && self.right_probe_outputs.binary_search(&index).is_ok()
                    {
                        probe(self, index, time)?
                    } else {
                        right_difference > 0.0
                    }
                };
            }
            let block = &mut self.blocks[index];
            let (eval_time, interval) = if let Some(clock) = &mut block.clock {
                let nominal = clock.next();
                if !same_clock_time(nominal, time) {
                    continue;
                }
                clock.advance();
                advanced = true;
                verify_advance(block.id, clock, nominal)?;
                // Clocked blocks are skipped during trials. Read the injected
                // branch before a later evaluation can overwrite its value.
                if let Some(read) = &mut self.command_read
                    && read.reader == index
                {
                    read.value = Some(self.values[read.source]);
                }
                (nominal, clock.period())
            } else {
                (time, interval)
            };
            if evaluation == Evaluation::Late {
                self.late_affected[index] = true;
            }
            let input = |pin: usize| self.values[block.inputs[pin]];
            let pwm_level = |duty| {
                // Clocks and control outputs are compiled in circuit part order.
                let slot = clocks
                    .binary_search_by_key(&index, |clock| clock.output)
                    .expect("compiled PWM");
                f64::from(clocks[slot].right_level(time, duty))
            };
            // A trial holds comparator and PWM outputs. Reuse an evaluated
            // block only after its accepted inputs are known to have the
            // same bits. Clocked blocks and feedback components use their
            // ordinary acceptance path.
            let reusable = endpoint.filter(|trial| {
                block.reusable
                    && block
                        .inputs
                        .iter()
                        .all(|&i| self.values[i].to_bits() == trial.values[i].to_bits())
            });
            let value = if publishing
                && self.scratch.interval.is_some()
                && block.interval_input
                && block.is_state()
            {
                let u = input(0);
                block.publish(self.scratch.control.as_deref().unwrap(), index, u)
            } else if let Some(trial) = reusable {
                block.take_evaluated_state(&trial.blocks[index]);
                trial.values[index]
            } else {
                match &mut block.equation {
                    Equation::Sensor(quantity, gain, device) => sense(*device, *quantity) * *gain,
                    Equation::Constant(_)
                    | Equation::Step { .. }
                    | Equation::Ramp { .. }
                    | Equation::SineTheta { .. }
                    | Equation::Carrier { .. } => {
                        if evaluation == Evaluation::Trial || sample && eval_time > 0.0 {
                            block.equation.left_value(eval_time)
                        } else {
                            block.equation.source_value(eval_time)
                        }
                    }
                    Equation::Integrator {
                        candidate,
                        state,
                        min,
                        max,
                        wrap,
                        limited,
                    } => {
                        if interval > 0.0 {
                            let value = *state + input(0) * interval;
                            *candidate = value;
                            *limited = integral_side(value, *min, *max, *wrap);
                            *state = integral_limit(value, *min, *max, *wrap);
                        }
                        *state
                    }
                    Equation::Pi {
                        candidate,
                        rejected,
                        state,
                        kp,
                        ki,
                        min,
                        max,
                        limited,
                    } => {
                        let error = input(0);
                        let increment = if interval == 0.0 {
                            0.0
                        } else {
                            (*ki * error) * interval
                        };
                        *candidate = *state + increment;
                        let (value, side, refuse) =
                            pi_output(*candidate, *kp * error, increment, *min, *max);
                        *rejected = refuse;
                        if !refuse {
                            *state = *candidate;
                        }
                        *limited = side;
                        value
                    }
                    Equation::TransferFunction(space) => space.advance(input(0), interval),
                    Equation::Comparator => u8::from(comparator_high) as f64,
                    Equation::Pwm => pwm_level(None),
                    Equation::DutyPwm { duty } => {
                        *duty = input(0).clamp(0.0, 1.0);
                        if clocks.is_empty() {
                            continue;
                        }
                        pwm_level(Some(*duty))
                    }
                    Equation::DigitalPwm {
                        shadow, limited, ..
                    } => {
                        *limited = limits::command_side(input(0), 0.0, 1.0);
                        // Every ISR input block rejects a non-finite output.
                        *shadow = input(0).clamp(0.0, 1.0);
                        *shadow
                    }
                    Equation::Sampler
                    | Equation::ScheduledOutput
                    | Equation::PhaseShiftPwm { .. } => {
                        unreachable!("output captured or set before evaluation")
                    }
                    equation => equation.combinational_value(
                        block.id,
                        eval_time,
                        input,
                        block.inputs.len(),
                    )?,
                }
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
            #[cfg(test)]
            if evaluation == Evaluation::Accept {
                block.trace_commit(interval, value);
            }
            if block.interval_switching
                && value != self.values[index]
                && matches!(evaluation, Evaluation::Accept | Evaluation::Observe)
                && interval > 0.0
                && self.scratch.interval.is_none()
            {
                // No tick, corner or earlier level change split the two paths.
                // The prefix already holds the left state. Keep this output
                // held and advance only the remaining blocks on the copy.
                let mut left = self
                    .scratch
                    .control
                    .take()
                    .unwrap_or_else(|| Box::new(self.clone()));
                left.reset_trial(self);
                let read: &mut dyn FnMut(usize, RecordQuantity) -> f64 = &mut sense;
                let result = left.evaluate(
                    time,
                    interval,
                    Evaluation::Interval {
                        sampled: false,
                        after: Some(index),
                    },
                    &[],
                    &[],
                    None,
                    None,
                    read,
                );
                self.scratch.control = Some(left);
                result?;
                self.scratch.interval = Some(Ok(()));
            }
            self.values[index] = value;
        }
        if advanced {
            self.refresh_ticks();
        }
        Ok(())
    }

    pub(super) fn right_probe_time(&self, output: usize, start: f64) -> f64 {
        let scale = if start == 0.0 {
            // Absolute roundoff at the origin needs a scale even for slow
            // carriers whose phase does not move at an attosecond probe.
            self.comparator_paths[&output]
                .iter()
                .map(|&index| self.blocks[index].equation.next_corner(start))
                .fold(self.initial_probe_scale, f64::min)
        } else {
            start
        };
        super::right_probe_time(start, scale)
    }

    // Inspect the outgoing interval from near to far. Stop before another
    // source corner, so its sign cannot decide this boundary's right level.
    pub(super) fn right_comparator_level(
        &self,
        output: usize,
        start: f64,
        grid_end: f64,
        clocks: &[super::Clock<'_>],
        mut difference_at: impl FnMut(f64) -> Result<f64, Error>,
    ) -> Result<bool, Error> {
        let first = self.right_probe_time(output, start);
        let mut limit = grid_end;
        for &i in &self.comparator_paths[&output] {
            let block = &self.blocks[i];
            let next = if let Some(clock) = &block.clock {
                clock.next()
            } else {
                match block.equation {
                    Equation::Sampler => self
                        .samplers
                        .iter()
                        .find(|s| s.index == i)
                        .expect("compiled sampler")
                        .clock
                        .next(),
                    Equation::Pwm | Equation::DutyPwm { .. } => clocks
                        .iter()
                        .find(|clock| clock.output == i)
                        .expect("compiled PWM")
                        .next_edge(start),
                    _ => block.equation.next_corner(start),
                }
            };
            if next > start && !same_clock_time(start, next) && next <= limit {
                // Sample the interior side, before discontinuous sources snap
                // to their new value within clock roundoff.
                limit = next - 2.0 * super::CLOCK_EPSILON * next;
            }
        }
        let mut time = first.min(limit);
        while time > start {
            let difference = difference_at(time)?;
            if difference != 0.0 {
                return Ok(difference > 0.0);
            }
            let next = (start + 4.0 * (time - start)).min(limit);
            if next <= time {
                break;
            }
            time = next;
        }
        Ok(false)
    }

    pub(super) fn probe_comparator(
        &self,
        output: usize,
        start: f64,
        time: f64,
        preparing: bool,
        sense: &mut dyn FnMut(usize, RecordQuantity) -> f64,
    ) -> Result<f64, Error> {
        let mut trial = self.clone();
        trial.evaluate(
            time,
            time - start,
            Evaluation::RightProbe { preparing, output },
            &[],
            &[],
            None,
            None,
            sense,
        )?;
        Ok(trial.difference(output))
    }

    pub(super) fn reset_trial(&mut self, accepted: &Self) {
        self.scratch.time = None;
        self.scratch.interval = None;
        self.values.copy_from_slice(&accepted.values);
        self.feedback.clone_from(&accepted.feedback);
        for &index in &self.trial_states {
            self.blocks[index].take_evaluated_state(&accepted.blocks[index]);
        }
    }

    pub(super) fn block_id(&self, index: usize) -> &'a str {
        self.blocks[index].id
    }

    pub(super) fn comparator_outputs(&self) -> &[usize] {
        &self.comparators
    }

    pub(super) fn has_electrical_sensors(&self) -> bool {
        self.electrical_sensors
    }

    pub(super) fn raw_difference(&self, output: usize) -> f64 {
        let inputs = &self.blocks[output].inputs;
        self.values[inputs[0]] - self.values[inputs[1]]
    }

    pub(super) fn difference(&self, output: usize) -> f64 {
        let inputs = &self.blocks[output].inputs;
        let plus = self.values[inputs[0]];
        let minus = self.values[inputs[1]];
        Self::level_difference(plus, minus)
    }

    fn level_difference(plus: f64, minus: f64) -> f64 {
        let scale = plus.abs().max(minus.abs());
        let difference = plus - minus;
        if super::within_relative_tie(difference, scale) {
            0.0
        } else {
            difference
        }
    }

    pub(super) fn trial_differences(
        &mut self,
        time: f64,
        h: f64,
        sense: impl FnMut(usize, RecordQuantity) -> f64,
        differences: &mut [f64],
    ) -> Result<(), Error> {
        self.evaluate(time, h, Evaluation::Trial, &[], &[], None, None, sense)?;
        for (&output, difference) in self.comparators.iter().zip(differences) {
            *difference = self.difference(output);
        }
        Ok(())
    }

    /// Blocks that cut a value silently. A limiter cuts on purpose.
    pub(super) fn limit_candidates(
        &self,
        document: &Document,
    ) -> impl Iterator<Item = limits::Candidate<'a>> {
        let periods = self.driven_periods(document);
        let blocks = self.blocks.iter().enumerate();
        blocks.filter_map(move |(index, block)| {
            let duty = [0.0, 1.0];
            let (quantity, bounds, latched) = match block.equation {
                Equation::Pi { min, max, .. }
                | Equation::Integrator {
                    min,
                    max,
                    wrap: false,
                    ..
                } => (LimitedQuantity::Output, [min, max], false),
                Equation::DigitalPwm { .. } => (LimitedQuantity::Duty, duty, false),
                Equation::DutyPwm { .. } => (LimitedQuantity::Duty, duty, true),
                Equation::PhaseShiftPwm { .. } => {
                    let part = &document.circuit().parts[block.id];
                    let limit = |key: &str| part.parameters[key].as_f64();
                    let bounds = [limit("minFrequency_Hz")?, limit("maxFrequency_Hz")?];
                    (LimitedQuantity::Frequency, bounds, true)
                }
                _ => return None,
            };
            if bounds == [f64::NEG_INFINITY, f64::INFINITY] {
                return None;
            }
            Some(limits::Candidate {
                index,
                id: block.id,
                quantity,
                bounds,
                latched,
                period: periods[index],
            })
        })
    }

    /// For each block, the slowest period of the switching that its value
    /// drives: its own for a PWM, otherwise that of the PWMs and carrier
    /// comparators it reaches through signals. 0 when it reaches none.
    fn driven_periods(&self, document: &Document) -> Vec<f64> {
        let own = |index: usize| {
            let block = &self.blocks[index];
            let slowest = |key: &str| {
                let part = &document.circuit().parts[block.id];
                part.parameters[key].as_f64().map(f64::recip)
            };
            match block.equation {
                Equation::DutyPwm { .. } | Equation::DigitalPwm { .. } => slowest("frequency_Hz"),
                Equation::PhaseShiftPwm { .. } => slowest("minFrequency_Hz"),
                Equation::Comparator => self
                    .comparator_event_paths
                    .get(&index)?
                    .iter()
                    .filter_map(|&source| match self.blocks[source].equation {
                        Equation::Carrier { frequency, .. } => Some(frequency.recip()),
                        _ => None,
                    })
                    .reduce(f64::max),
                _ => None,
            }
        };
        let own: Vec<_> = (0..self.blocks.len()).map(own).collect();
        let mut periods: Vec<_> = own.iter().map(|period| period.unwrap_or(0.0)).collect();
        // Signals can form loops, so repeat until no period grows.
        let mut changed = true;
        while changed {
            changed = false;
            for (index, block) in self.blocks.iter().enumerate().rev() {
                for &input in &block.inputs {
                    if own[input].is_none() && periods[input] < periods[index] {
                        periods[input] = periods[index];
                        changed = true;
                    }
                }
            }
        }
        periods
    }

    /// The side on which the block's committed value was cut.
    pub(super) fn limited(&self, index: usize) -> Side {
        match self.blocks[index].equation {
            Equation::Pi { limited, .. }
            | Equation::Integrator { limited, .. }
            | Equation::DigitalPwm { limited, .. } => limited,
            _ => unreachable!("block without a held limit"),
        }
    }

    /// The command at the duty input, before it is cut to 0 to 1.
    pub(super) fn duty_command(&self, index: usize) -> f64 {
        self.values[self.blocks[index].inputs[0]]
    }

    pub(super) fn division_candidates(&self) -> Vec<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(i, block)| {
                match &block.equation {
                    Equation::Product(divides) => divides.contains(&true),
                    Equation::MathFunction(_) => true,
                    _ => false,
                }
                .then_some(i)
            })
            .collect()
    }

    /// Only inspect committed values. A zero output alone cannot distinguish
    /// a legitimate zero from an aborted formula.
    pub(super) fn division_warning(
        &self,
        index: usize,
        time: f64,
        step: f64,
    ) -> Option<super::Warning> {
        let block = &self.blocks[index];
        let input = |pin: usize| self.values[block.inputs[pin]];
        let action = match &block.equation {
            Equation::Product(divides)
                if divides
                    .iter()
                    .enumerate()
                    .any(|(pin, &divides)| divides && input(pin) == 0.0) =>
            {
                "used 1e-8 as denominator"
            }
            Equation::MathFunction(expression)
                if self.values[index] == 0.0
                    && matches!(expression.evaluate(time, input), Ok(None)) =>
            {
                "set block output to 0"
            }
            _ => return None,
        };
        Some(super::Warning {
            code: "divisionByZero".into(),
            basis: None,
            message: format!("Division by zero in {} at {time} s: {action}.", block.id),
            part_ids: vec![block.id.into()],
            current_jump: None,
            time_constant_s: None,
            frequency_hz: None,
            recommended_step_s: None,
            time_step_s: step,
        })
    }

    pub(super) fn channels(&self) -> impl Iterator<Item = Channel> + '_ {
        self.recorded
            .iter()
            .map(|&index| {
                let block = &self.blocks[index];
                (Channel::part_name(block.id, block.name), index)
            })
            .chain(self.probes.iter().cloned())
            .map(|(name, index)| Channel {
                name,
                unit: if matches!(
                    self.blocks[index].equation,
                    Equation::Atan2 | Equation::SineTheta { .. }
                ) {
                    "rad"
                } else {
                    RecordQuantity::Output.unit()
                }
                .into(),
            })
    }

    /// The block behind each channel of [`Self::channels`].
    pub(super) fn channel_outputs(&self) -> impl Iterator<Item = usize> + '_ {
        let probes = self.probes.iter().map(|&(_, driver)| driver);
        self.recorded.iter().copied().chain(probes)
    }

    /// What a channel that keeps its former rule shows of `values` at `time`.
    fn recorded_value(&self, values: &[f64], index: usize, time: f64) -> f64 {
        let block = &self.blocks[index];
        match &block.equation {
            // Even on left-limit rows the continuous tone belongs to this
            // timestamp, while its input follows the driver's recording rule.
            Equation::SineTheta { .. } => block.equation.source_value(time),
            Equation::Injection(tone) => {
                tone.add(time, self.recorded_value(values, block.inputs[0], time))
            }
            _ => values[index],
        }
    }
}

fn integral_limit(value: f64, min: f64, max: f64, wrap: bool) -> f64 {
    if !wrap {
        return value.clamp(min, max);
    }
    if !value.is_finite() || (min..max).contains(&value) {
        return value;
    }
    let width = max - min;
    // Measure from the crossed edge to retain small overshoots.
    let edge = if value >= max { max } else { min };
    let delta = value - edge;
    let result = if width.is_infinite() {
        // A finite value can cross this interval at most once.
        if value >= max {
            min + delta
        } else {
            max + delta
        }
    } else if delta.abs() < width {
        if delta < 0.0 {
            max + delta
        } else {
            min + delta
        }
    } else {
        // Reduce separately so a large value cannot swallow the origin.
        let offset = value.rem_euclid(width) - min.rem_euclid(width);
        min + offset.rem_euclid(width)
    };
    // Both rem_euclid and the final addition may round up to the open end.
    if result >= max { min } else { result }
}

fn integral_side(value: f64, min: f64, max: f64, wrap: bool) -> Side {
    if wrap {
        0
    } else {
        limits::side(value, min, max)
    }
}

/// The clipped output, limit side and anti-windup decision. A clipped
/// output alone does not tell whether the integral was rejected.
fn pi_output(
    integral: f64,
    proportional: f64,
    increment: f64,
    min: f64,
    max: f64,
) -> (f64, Side, bool) {
    let output = proportional + integral;
    let rejected = (output > max && increment > 0.0) || (output < min && increment < 0.0);
    (
        output.clamp(min, max),
        limits::side(output, min, max),
        rejected,
    )
}

fn feedback_value(
    block: &mut Block<'_>,
    values: &[f64],
    previous: f64,
    time: f64,
    interval: f64,
    predict: bool,
) -> Result<f64, Error> {
    let input = |pin: usize| values[block.inputs[pin]];
    let u = input(0);
    let value = match &mut block.equation {
        Equation::Integrator {
            candidate,
            state,
            min,
            max,
            wrap,
            limited,
        } => {
            let mut next = *state;
            if interval > 0.0 {
                let increment = if predict {
                    interval * previous
                } else {
                    (interval / 2.0) * (previous + u)
                };
                let value = next + increment;
                if !predict {
                    *candidate = value;
                    *limited = integral_side(value, *min, *max, *wrap);
                }
                next = integral_limit(value, *min, *max, *wrap);
            }
            if !predict {
                *state = next;
            }
            next
        }
        Equation::TransferFunction(space) => space.feedback(previous, u, interval, predict),
        Equation::Pi {
            candidate,
            rejected,
            state,
            kp,
            ki,
            min,
            max,
            limited,
        } => {
            let increment = if interval > 0.0 {
                (interval / 2.0) * (*ki * previous + *ki * u)
            } else {
                0.0
            };
            let next = *state + increment;
            let (value, side, refuse) = pi_output(next, *kp * u, increment, *min, *max);
            if !predict {
                *candidate = next;
                *rejected = refuse;
                if !refuse {
                    *state = next;
                }
                *limited = side;
            }
            value
        }
        equation => equation.combinational_value(block.id, time, input, block.inputs.len())?,
    };
    if !value.is_finite() {
        return Err(Error::invalid(
            block.id,
            format!("Non-finite control output at {time} s"),
        ));
    }
    Ok(value)
}

/// Prediction and simultaneous correction are complete. Keep the cut
/// outputs fixed while the new commands propagate in direct-path order.
#[cold]
#[inline(never)]
fn publish_feedback<'a>(
    members: &mut [FeedbackBlock],
    blocks: &mut [Block<'a>],
    values: &mut [f64],
    left: &Control<'a>,
    time: f64,
) -> Result<(), Error> {
    for member in &*members {
        let index = member.index;
        let block = &mut blocks[index];
        values[index] = if block.equation.breaks_feedback() {
            block.take_evaluated_state(&left.blocks[index]);
            member.corrected
        } else if block.is_state() {
            block.publish(left, index, values[block.inputs[0]])
        } else {
            feedback_value(block, values, member.previous_input, time, 0.0, false)?
        };
        if !values[index].is_finite() {
            return Err(Error::invalid(
                block.id,
                format!("Non-finite control output at {time} s"),
            ));
        }
    }
    for member in members {
        member.previous_input = values[blocks[member.index].inputs[0]];
    }
    Ok(())
}

fn evaluate_feedback(
    members: &mut [FeedbackBlock],
    blocks: &mut [Block<'_>],
    values: &mut [f64],
    time: f64,
    interval: f64,
) -> Result<(), Error> {
    // No state or input history changes during this provisional sweep.
    for member in &mut *members {
        let index = member.index;
        values[index] = feedback_value(
            &mut blocks[index],
            values,
            member.previous_input,
            time,
            interval,
            true,
        )?;
    }
    // All cut states read the same provisional endpoint, even when one
    // state connects straight to another. Publish only after all correct.
    for member in &mut *members {
        let block = &mut blocks[member.index];
        if block.equation.breaks_feedback() {
            member.correction_input = values[block.inputs[0]];
            member.corrected =
                feedback_value(block, values, member.previous_input, time, interval, false)?;
        }
    }
    for member in &*members {
        let index = member.index;
        let block = &mut blocks[index];
        values[index] = if block.equation.breaks_feedback() {
            member.corrected
        } else {
            feedback_value(block, values, member.previous_input, time, interval, false)?
        };
    }
    // Start the next step from inputs evaluated at the corrected state.
    for member in members {
        member.previous_input = values[blocks[member.index].inputs[0]];
    }
    Ok(())
}

/// PLECS Logical Operator NOT: a nonzero input is true.
fn not(input: f64) -> f64 {
    f64::from(input == 0.0)
}

fn scheduled_pwm_name(kind: PartKind) -> &'static str {
    if kind == PartKind::DigitalPwm {
        "digital PWM"
    } else {
        "phase-shift PWM"
    }
}

fn is_logic(kind: PartKind) -> bool {
    matches!(kind, PartKind::And | PartKind::Or | PartKind::Xor)
}

fn scheduled_logic_consumer_error(
    id: &str,
    pin: &str,
    source: &str,
    logic: PartKind,
    kind: PartKind,
) -> Error {
    let name = scheduled_pwm_name(kind);
    let logic = if logic == PartKind::Not {
        "a NOT"
    } else {
        "logic"
    };
    Error::invalid(
        id,
        format!(
            "{id}.{pin} cannot use {source}.out: {logic} of a {name} gate drives NMOS gates only, \
             directly or through NOT and logic blocks"
        ),
    )
}

fn gate_consumer_error(id: &str, pin: &str, source: &str, kind: PartKind) -> Error {
    let name = scheduled_pwm_name(kind);
    Error::invalid(
        id,
        format!(
            "{id}.{pin} cannot use {source}: {name} gates drive NMOS gates only, directly or \
             through NOT and logic blocks"
        ),
    )
}

/// An ISR reads only its own PWM's SOC samples, constants, PIs clocked by
/// the same ISR and operations on them.
fn check_isr_inputs(
    blocks: &[Block<'_>],
    parts: &[(&str, &Part)],
    indices: &BTreeMap<&str, usize>,
    pwm: usize,
) -> Result<(), Error> {
    let id = blocks[pwm].id;
    let mut pending = blocks[pwm].inputs.clone();
    let mut seen = vec![false; blocks.len()];
    while let Some(index) = pending.pop() {
        if std::mem::replace(&mut seen[index], true) {
            continue;
        }
        let source = blocks[index].id;
        let part = parts[indices[source]].1;
        let own = match part.sample_timing(source)? {
            Some(SampleTiming::PwmSoc { pwm }) => {
                pwm == id && matches!(blocks[index].equation, Equation::Sampler)
            }
            Some(SampleTiming::PwmIsr { pwm }) => {
                pwm == id && matches!(blocks[index].equation, Equation::Pi { .. })
            }
            _ => false,
        };
        let follow = match blocks[index].equation {
            Equation::Constant(_) => false,
            Equation::Sampler if own => false,
            Equation::Pi { .. } if own => true,
            Equation::Sum(_)
            | Equation::Gain(_)
            | Equation::Limiter { .. }
            | Equation::Product(_)
            | Equation::MathFunction(_)
            | Equation::Sin
            | Equation::Cos
            | Equation::Atan2
            | Equation::Transform(_)
            | Equation::Not { .. }
            | Equation::Logic { .. } => true,
            _ => {
                return Err(Error::invalid(
                    id,
                    format!(
                        "{id}.duty reads {source}: an ISR input must be a {id} SOC sampler \
                         (soc pwmSoc), a constant, a PI with sampleClock pwmIsr of {id}, \
                         or an operation on them"
                    ),
                ));
            }
        };
        if follow {
            pending.extend(&blocks[index].inputs);
        }
    }
    Ok(())
}

struct FeedbackOrder {
    blocks: Vec<usize>,
    components: Vec<Vec<usize>>,
    component_of: Vec<Option<usize>>,
}

fn feedback_order(
    graph: &[(&str, &[usize])],
    blocks: &[Block<'_>],
) -> Result<FeedbackOrder, Error> {
    // Preserve the original order for circuits without control-graph cycles.
    if let Ok(order) = evaluation_order(graph) {
        return Ok(FeedbackOrder {
            blocks: order,
            components: Vec::new(),
            component_of: vec![None; graph.len()],
        });
    }

    let (components, mut component_of) = feedback_components(graph);
    // Cut only incoming edges within a component at a non-feedthrough state.
    // Running the same cycle check again keeps the diagnostic for every
    // remaining algebraic cycle, even inside a larger component with state.
    let cut_inputs = cut_feedback_inputs(graph, &component_of, |index| {
        blocks[index].equation.breaks_feedback()
    });
    let cut_graph: Vec<_> = graph
        .iter()
        .zip(&cut_inputs)
        .map(|(&(id, _), inputs)| (id, inputs.as_slice()))
        .collect();
    let cut_order = evaluation_order(&cut_graph)?;
    let mut ordered = vec![Vec::new(); components.len()];
    let mut groups = Vec::new();
    for (component, members) in components.iter().enumerate() {
        for &index in members {
            if component_of[index].is_none() {
                ordered[component].push(index);
            }
        }
    }
    for index in cut_order {
        if let Some(component) = component_of[index] {
            let block = &blocks[index];
            if !block.equation.breaks_feedback()
                && !block.equation.is_combinational()
                && !matches!(
                    block.equation,
                    Equation::Pi { .. } | Equation::TransferFunction(_)
                )
            {
                return Err(Error::invalid(
                    block.id,
                    format!(
                        "Continuous feedback loop at {} does not support switching or scheduled blocks",
                        block.id
                    ),
                ));
            }
            ordered[component].push(index);
        }
    }
    let mut order = Vec::with_capacity(graph.len());
    for members in ordered {
        order.extend(&members);
        if component_of[members[0]].is_some() {
            for &member in &members {
                component_of[member] = Some(groups.len());
            }
            groups.push(members);
        }
    }
    Ok(FeedbackOrder {
        blocks: order,
        components: groups,
        component_of,
    })
}

#[cfg(test)]
mod interval_tests;

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn eighth_order_step_matches_repeated_pole_solution() {
        // 1/(s+1)^8, y(t) = 1 - exp(-t) sum_{k=0}^7 t^k/k!
        let mut space = TransferState::new(&TransferFunction {
            a: vec![1., 8., 28., 56., 70., 56., 28., 8.],
            c: vec![1., 0., 0., 0., 0., 0., 0., 0.],
            d: 0.0,
            initial_state: vec![0.0; 8],
        });
        assert_eq!(space.advance(1.0, 0.0), 0.0);
        for i in 1..=10_000 {
            let t = f64::from(i) * 0.001;
            let sum = (1..=7).rev().fold(1.0, |s, k| 1.0 + s * t / f64::from(k));
            let expected = 1.0 - (-t).exp() * sum;
            assert!((space.advance(1.0, 0.001) - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn fourth_order_feedback_and_trial_follow_split_intervals() {
        // Compile the wiring with the same feedthrough paths, then supply
        // internal coefficients without admitting higher orders in files.
        let document = Document::from_bytes(
            br#"{
            "version":22, "layout":{},
            "simulation":{"timeStep_s":0.5,"stopTime_s":0.5},
            "parts":{
                "X":{"type":"transferFunction","parameters":{"expression":"1/s"}},
                "D":{"type":"transferFunction","parameters":{"expression":"(-s-1)/s"}},
                "Y":{"type":"transferFunction","parameters":{"expression":"(s+1)/s"}},
                "U":{"type":"step","parameters":{"stepTime_s":0.125,"before":0,"after":2}},
                "C":{"type":"comparator","parameters":{}},
                "Z":{"type":"sampler","parameters":{"soc":{"mode":"fixed","frequency_Hz":2.6666666666666665,"phase_deg":120}}}
            },
            "nets":{"x":["X.out","D.in","Y.in"],"d":["D.out","X.in"],
                "y":["Y.out","C.plus","Z.in"],"u":["U.out","C.minus"]}
        }"#,
        )
        .unwrap();
        let doc = document.numeric();
        let mut control = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
            .unwrap()
            .unwrap();
        let [x, d, y] = ["X", "D", "Y"].map(|id| control.output_index(id));
        // Keep all four origin poles: s^3/s^4 reads the last state.
        for (index, gain, direct, initial) in [(x, 1., 0., 1.), (d, -1., -1., 0.), (y, 1., 1., 0.)]
        {
            control.blocks[index].equation =
                Equation::TransferFunction(TransferState::new(&TransferFunction {
                    a: vec![0.; 4],
                    c: vec![0., 0., 0., gain],
                    d: direct,
                    initial_state: vec![0., 0., 0., initial],
                }));
        }
        control.prepare_initial(0.5, &[]).unwrap();
        // Only acceptance establishes the feedback history for prediction.
        control.capture(0., 0., |_, _| unreachable!()).unwrap();
        control
            .finish_initial(&[], &mut |_, _, _| unreachable!(), |_, _| unreachable!())
            .unwrap();
        let edge = control.next_event(0., false);
        assert_eq!(edge, 0.125);
        let mut trial = control.clone();
        let sense = |_, _| unreachable!();
        let (mut last, mut position, mut integral) = (0., 1., 0.);
        for time in [edge, 0.5] {
            let h = time - last;
            let rate = -position - integral;
            let predicted = position + h * rate;
            let predicted_rate = -predicted - integral - h * (position + predicted) / 2.;
            let next = position + h * (rate + predicted_rate) / 2.;
            integral += h * (position + next) / 2.;
            position = next;

            trial
                .trial_differences(0.5, 0.5 - last, sense, &mut [0.])
                .unwrap();
            trial.reset_trial(&control);
            trial.trial_differences(time, h, sense, &mut [0.]).unwrap();
            // At both SOCs (0.125 and 0.5), sample the same feedback path
            // as the comparator without advancing its accepted state.
            control.capture(time, h, sense).unwrap();
            let z = control.output_index("Z");
            assert_eq!(control.values[z].to_bits(), trial.values[y].to_bits());
            control
                .run_step(&[], time, h, &[], None, Some(&trial), sense)
                .unwrap();
            // Dyadic intervals and coefficients make these checks exact.
            for state in [&trial, &control] {
                assert_eq!(state.values[x], position);
                assert_eq!(state.values[d], -position - integral);
                assert_eq!(state.values[y], position + integral);
            }
            last = time;
        }
    }
}
#[test]
fn wrap_preserves_the_origin_and_excludes_the_open_endpoint() {
    assert_eq!(integral_limit(-f64::EPSILON, 0., 10., true), 0.);
    assert_eq!(integral_limit(1e30, -1., 1., true), 0.);
    assert_eq!(
        integral_limit(f64::MAX, -f64::MAX, f64::MAX, true),
        -f64::MAX
    );
}
