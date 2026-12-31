//! Fixed PWM, DC step experiments. Select by expanded error sum, stimulus
//! and channel. Only preparing a copy for an inner PI runs the solver.
pub mod ac_target;
mod prepare;
pub mod tuning_copy;
pub use prepare::{Comparison, Prepared, Request, draft, prepare};

use super::ac_sweep::tuning;
use super::facts::reach::{first_signals, reaches};
use super::{
    Document, Error, Part, SampleTiming,
    facts::{AnalysisView, Network, Target, split_id},
    part_catalog,
};
use crate::circuit::PartKind;
use crate::solver::{integration_step_for, same_clock_time};
use crate::waves::Channel;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct Candidates {
    pub pwm: String,
    pub period_s: f64,
    pub start_s: f64,
    pub duration_s: f64,
    pub tolerance: f64,
    pub loops: Vec<ControlLoop>,
    pub default_sum: Option<String>,
    pub excluded: Vec<Error>,
}

#[derive(Debug)]
pub struct ControlLoop {
    pub sum: String,
    pub sensor: String,
    pub reference: String,
    /// A step command is held at its final value throughout a load experiment.
    pub held_reference: Option<f64>,
    pub injections: Vec<String>,
    pub stimuli: Vec<Stimulus>,
    pub outputs: Vec<Output>,
    pub default_channel: Option<String>,
    pub compensators: Vec<Compensator>,
}

#[derive(Debug)]
pub struct Compensator {
    pub id: String,
    pub kind: String,
    pub targets: Vec<Target>,
    pub source: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Reference,
    Resistance,
}

#[derive(Debug)]
pub struct Stimulus {
    pub kind: Kind,
    /// Reference source or load resistor, including instance path.
    pub id: String,
    pub before: f64,
    /// None for a zero reference, which requires an absolute value.
    pub after: Option<f64>,
    change: Change,
}

#[derive(Debug)]
enum Change {
    Replace { source: String, soc: Option<String> },
    Resistor,
}

#[derive(Debug)]
pub struct Output {
    pub channel: String,
    pub unit: &'static str,
    pub recorded: bool,
    pub before: f64,
    /// Convert the source value to the channel's units, including polarity.
    pub per_reference: f64,
}

impl ControlLoop {
    /// A unique reference is preferred. Never pick an arbitrary parallel load.
    pub fn default_stimulus(&self) -> Option<&Stimulus> {
        self.stimuli
            .iter()
            .find(|s| s.kind == Kind::Reference)
            .or_else(|| (self.stimuli.len() == 1).then(|| &self.stimuli[0]))
    }
}

struct Input<'a> {
    source: &'a str,
    scale: f64,
    sampler: Option<&'a str>,
    injection: Option<&'a str>,
}

#[derive(Clone, Copy)]
struct Feedback<'a> {
    reference: &'a str,
    sense: &'a str,
    ratio: f64,
    sampler: Option<&'a str>,
    injection: Option<&'a str>,
}

impl<'a> Network<'a> {
    fn signal(&self, a: &'a str, b: &str) -> bool {
        reaches(&self.links.downstream, a, b, None)
    }

    fn driver(&self, id: &str, pin: &str) -> Result<&'a str, Error> {
        let terminal = format!("{id}.{pin}");
        self.nets
            .driver(&terminal)
            .map(|p| p.rsplit_once('.').unwrap().0)
            .ok_or_else(|| Error::unconnected_signal_input(id, &terminal, "a signal output"))
    }

    // Identify the switching clock at the gate, not unrelated PWM signal
    // sources such as the periodic load command in digital-pwm-buck.
    fn clock(&self) -> Result<(&'a str, &'a str), Error> {
        let parts = &self.numeric.0.parts;
        // Variable PWM takes precedence over line ripple, irrespective of part order.
        let mut sine = None;
        for (id, part) in parts {
            use PartKind::*;
            match part.kind() {
                PhaseShiftPwm => return Err(refusal(id, "variablePwm", "Variable frequency PWM")),
                Sine => {
                    sine.get_or_insert(id);
                }
                DcCurrent | Dc | SignalVoltage | SignalCurrent | Resistor | VariableResistor
                | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
                | Pwm | DutyPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
                | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
                | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
                | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
                | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
                | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort
                | OutputPort | Subcircuit => {}
            }
        }
        if let Some(id) = sine {
            return Err(refusal(
                id,
                "sinusoidalSource",
                "Sinusoidal source: line-cycle ripple needs a separate window",
            ));
        }
        let mut drives: Vec<_> = parts
            .iter()
            .filter(|(_, p)| p.kind() == PartKind::Nmos)
            .flat_map(|(gate, _)| {
                first_signals(&self.links.upstream, gate, |id| {
                    matches!(
                        parts[id].kind(),
                        PartKind::DutyPwm | PartKind::DigitalPwm | PartKind::Comparator
                    )
                })
            })
            .collect();
        drives.sort_unstable();
        drives.dedup();
        let &[drive] = drives.as_slice() else {
            return Err(refusal(
                drives.first().unwrap_or(&"PWM"),
                "feedbackPwm",
                "Expected one fixed feedback PWM driving the power stage",
            ));
        };
        if parts[drive].kind() != PartKind::Comparator {
            return Ok((drive, drive));
        }
        let carriers = first_signals(&self.links.upstream, drive, |id| {
            parts[id].kind() == PartKind::Carrier
        });
        let &[clock] = carriers.as_slice() else {
            return Err(refusal(
                drive,
                "comparatorCarrier",
                "Expected one comparator carrier",
            ));
        };
        if parts[clock].parameters["phase_deg"].as_f64() != Some(0.) {
            return Err(refusal(
                clock,
                "carrierPhase",
                "Expected zero carrier phase",
            ));
        }
        Ok((drive, clock))
    }

    // Only transparent signal paths with a known DC scale can establish
    // targets. In particular the inner command of a cascade is not a source.
    fn input(&self, sum: &str, pin: &str, scale: f64) -> Result<Input<'a>, Error> {
        self.trace_input(sum, pin, scale, false)
    }

    fn trace_input(
        &self,
        sum: &str,
        pin: &str,
        mut scale: f64,
        filters: bool,
    ) -> Result<Input<'a>, Error> {
        let mut sampler = None;
        let mut injection = None;
        let mut id = self.driver(sum, pin)?;
        let mut visited = BTreeSet::new();
        while visited.insert(id) {
            let part = &self.numeric.0.parts[id];
            use PartKind::*;
            match part.kind() {
                Gain => scale *= number(part, "gain"),
                // Walking upstream, keep the hold closest to the error sum.
                Sampler => {
                    sampler.get_or_insert(id);
                }
                AcInjection => (),
                TransferFunction | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag
                    if filters =>
                {
                    ()
                }
                DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor
                | VariableResistor | Inductor | Capacitor | IdealTransformer | Ground | Diode
                | Nmos | TimedSwitch | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier
                | Comparator | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor
                | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2 | Sum
                | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Limiter
                | Integrator | Pi | MathFunction | TransferFunction | LowPassFilter
                | NotchFilter | PrController | Type2 | LeadLag | Not | And | Or | Xor | Sin
                | Cos | Port | InputPort | OutputPort | Subcircuit => {
                    return Ok(Input {
                        source: id,
                        scale,
                        sampler,
                        injection,
                    });
                }
            }
            // Only a block immediately downstream of the source can be reused.
            injection = (part.kind() == PartKind::AcInjection).then_some(id);
            id = self.driver(id, "in")?;
        }
        Err(refusal(id, "cyclicInput", "Cyclic error input"))
    }

    fn check_instance(&self, id: &str) -> Result<(), Error> {
        if let Some(info) = self.origins.locate(id).instance
            && self.origins.shared(info.definition)
        {
            return Err(refusal(
                id,
                "sharedDefinition",
                "Shared definition: detach the instance first",
            ));
        }
        Ok(())
    }

    // Follow the entire command branch up to the chosen input: even
    // an unshared constant may feed a gain whose output fans out.
    fn check_branch(&self, id: &str, sink: &str) -> Result<(), Error> {
        self.check_instance(id)?;
        let mut current = id;
        while current != sink {
            let Some([next]) = self.links.downstream.get(current).map(Vec::as_slice) else {
                return Err(refusal(
                    current,
                    "sharedSource",
                    "Shared source: cannot replace every branch",
                ));
            };
            current = next;
        }
        Ok(())
    }

    fn replace(&self, id: &str, sink: &str, pwm: &str, digital: bool) -> Result<Change, Error> {
        self.check_branch(id, sink)?;
        let source = &self.numeric.0.parts[id];
        match source.sample_timing(id)? {
            None => (),
            Some(SampleTiming::Pwm {
                pwm: clock,
                position: 0.,
            }) if clock == pwm => (),
            _ => {
                return Err(refusal(
                    id,
                    "sourceClock",
                    "Source clock does not match PWM start",
                ));
            }
        }
        let soc = if digital {
            let clock = self.origins.clock_reference(split_id(id).0, pwm);
            if clock.is_none() || self.numeric.0.parts[pwm].parameters["socEvent"] != "zero" {
                return Err(refusal(
                    id,
                    "digitalSoc",
                    "Digital reference requires a ZERO SOC its own sheet can follow",
                ));
            }
            clock
        } else {
            None
        };
        Ok(Change::Replace {
            source: id.into(),
            soc,
        })
    }

    fn feedback(&self, sum: &str, drive: &'a str) -> Result<Feedback<'a>, Error> {
        self.trace_feedback(sum, drive, false)
    }

    fn trace_feedback(
        &self,
        sum: &str,
        drive: &'a str,
        filters: bool,
    ) -> Result<Feedback<'a>, Error> {
        let parts = &self.numeric.0.parts;
        let signs: Vec<_> = parts[sum].input_list().unwrap().signs().collect();
        let &[a, b] = signs.as_slice() else {
            return Err(refusal(sum, "errorInputs", "Expected two error inputs"));
        };
        let mut r = self.trace_input(sum, "in1", a, filters)?;
        let mut f = self.trace_input(sum, "in2", b, filters)?;
        let sensor = |id: &str| parts[id].kind().is_sensor();
        if sensor(r.source) {
            std::mem::swap(&mut r, &mut f);
        }
        let sense = f.source;
        if !sensor(sense) || !reaches(&self.links.edges, drive, sense, None) {
            return Err(refusal(
                sum,
                "feedbackSensor",
                "No feedback sensor on the switched stage",
            ));
        }
        Ok(Feedback {
            reference: r.source,
            sense,
            ratio: -r.scale / f.scale,
            sampler: f.sampler,
            injection: f.injection,
        })
    }

    fn find_loop(
        &self,
        sum: &'a str,
        drive: &'a str,
        clock: &str,
        excluded: &mut Vec<Error>,
    ) -> Result<ControlLoop, Error> {
        let parts = &self.numeric.0.parts;
        let Feedback {
            reference,
            sense,
            ratio,
            ..
        } = self.feedback(sum, drive)?;
        let source = &parts[reference];
        let held_reference = (source.kind() == PartKind::Step).then(|| number(source, "after"));
        let value = match source.kind() {
            PartKind::Step => number(source, "before"),
            PartKind::Constant => number(source, "value"),
            PartKind::Ramp => number(source, "finalValue"),
            _ => {
                return Err(refusal(
                    reference,
                    "unsupportedReference",
                    "Expected a constant, step or startup ramp reference",
                ));
            }
        };
        let gain = number(&parts[sense], "gain");
        if [value, held_reference.unwrap_or(value)]
            .iter()
            .any(|v| !(v * ratio).is_finite() || !(v * (ratio / gain)).is_finite())
            || [gain, ratio, ratio / gain]
                .iter()
                .any(|v| !v.is_finite() || *v == 0.)
        {
            return Err(refusal(
                sum,
                "feedbackScale",
                "Unknown or zero feedback scale",
            ));
        }
        let mut stimuli = Vec::new();
        if source.kind() == PartKind::Ramp {
            excluded.push(refusal(
                reference,
                "startupRamp",
                "Startup ramp preserved; no reference step",
            ));
            if number(source, "slope_per_s") * value <= 0. {
                return Err(refusal(
                    reference,
                    "rampTarget",
                    "Ramp cannot reach DC target",
                ));
            }
        } else {
            match self.replace(
                reference,
                sum,
                clock,
                parts[clock].kind() == PartKind::DigitalPwm,
            ) {
                Ok(change) => stimuli.push(Stimulus {
                    kind: Kind::Reference,
                    id: reference.into(),
                    before: value,
                    after: held_reference.or_else(|| {
                        (value != 0. && (value * 1.1).is_finite()).then_some(value * 1.1)
                    }),
                    change,
                }),
                // A load experiment also needs to replace a step source.
                Err(e) if held_reference.is_some() => return Err(e),
                Err(e) => excluded.push(e),
            }
        }
        let mut path = ControlLoop {
            sum: sum.into(),
            sensor: sense.into(),
            reference: reference.into(),
            held_reference,
            injections: Vec::new(),
            stimuli,
            outputs: Vec::new(),
            default_channel: None,
            compensators: Vec::new(),
        };
        self.measurements(&mut path, clock, value, ratio, gain, excluded)?;
        for (id, part) in parts {
            if part.kind() != PartKind::AcInjection && !tuning::is_compensator(part.kind()) {
                continue;
            }
            let forward = self.signal(sum, id) && self.signal(id, drive);
            let input =
                self.signal(id, sum) && (self.signal(sense, id) || self.signal(reference, id));
            if !forward && !input {
                continue;
            }
            if part.kind() == PartKind::AcInjection {
                path.injections.push(id.clone());
                continue;
            }
            let (targets, source) =
                self.origins
                    .targets(id, part, tuning::tunable_parameter, false)?;
            path.compensators.push(Compensator {
                id: id.clone(),
                kind: part.kind.to_string(),
                targets,
                source,
            });
        }
        Ok(path)
    }

    fn measurements(
        &self,
        path: &mut ControlLoop,
        clock: &str,
        value: f64,
        ratio: f64,
        gain: f64,
        excluded: &mut Vec<Error>,
    ) -> Result<(), Error> {
        let parts = &self.numeric.0.parts;
        let sense = path.sensor.as_str();
        let outputs = &mut path.outputs;
        let stimuli = &mut path.stimuli;
        let mut preferred = Vec::new();
        let mut has_load = false;
        if parts[sense].kind() == PartKind::VoltageSensor {
            let node = |id: &str, pin: &str| {
                self.nets
                    .net_of(&format!("{id}.{pin}"))
                    .map(|n| self.nodes.of_resolved_net(n))
            };
            let [p, n] = self.nodes.terminals(&self.nets, sense).ok_or_else(|| {
                refusal(
                    sense,
                    "sensorTerminals",
                    "Missing or shorted voltage sensor terminals",
                )
            })?;
            for (channel, m) in part_catalog::recorded_measurements(self.numeric.circuit()) {
                let measure = m.measurement;
                if measure.quantity != "voltage" {
                    continue;
                }
                let pair = (
                    node(&m.part_path, measure.from_pin),
                    measure
                        .to_pin
                        .map_or(Some(None), |pin| node(&m.part_path, pin)),
                );
                let sign = if pair == (Some(p), Some(n)) {
                    1.
                } else if pair == (Some(n), Some(p)) {
                    -1.
                } else {
                    continue;
                };
                if sign > 0. {
                    preferred.push(channel.clone());
                }
                let per_reference = sign * ratio / gain;
                outputs.push(Output {
                    channel,
                    unit: measure.unit,
                    recorded: true,
                    before: value * per_reference,
                    per_reference,
                });
            }
            for (id, part) in parts {
                if !matches!(part.kind(), PartKind::Resistor | PartKind::VariableResistor) {
                    continue;
                }
                let pair = self.nodes.terminals(&self.nets, id);
                if pair != Some([p, n]) && pair != Some([n, p]) {
                    continue;
                }
                has_load = true;
                if path.held_reference.unwrap_or(value) == 0. {
                    excluded.push(refusal(
                        id,
                        "zeroTarget",
                        "Zero maintained target has no relative tolerance band",
                    ));
                    continue;
                }
                match self.load(id, part, clock) {
                    Ok(load) => stimuli.push(load),
                    Err(e) => excluded.push(e),
                }
            }
        }
        if !has_load {
            excluded.push(refusal(
                sense,
                "missingLoad",
                "No supported resistor across feedback terminals",
            ));
        }
        // Recording a shared definition would also enable every sibling.
        if !parts[sense].record.output
            && let Err(error) = self.check_instance(sense)
        {
            if outputs.is_empty() {
                return Err(error);
            }
            excluded.push(error);
            if let [only] = preferred.as_slice() {
                path.default_channel = Some(only.clone());
            }
            return Ok(());
        }
        let channel = Channel::part_name(sense, "out");
        path.default_channel = match preferred.as_slice() {
            [] => Some(channel.clone()),
            [only] => Some(only.clone()),
            _ => None,
        };
        outputs.push(Output {
            channel,
            unit: "1",
            recorded: parts[sense].record.output,
            before: value * ratio,
            per_reference: ratio,
        });
        Ok(())
    }

    fn load(&self, id: &str, part: &Part, pwm: &str) -> Result<Stimulus, Error> {
        let (before, change) = if part.kind() == PartKind::Resistor {
            self.check_instance(id)?;
            (number(part, "resistance_ohm"), Change::Resistor)
        } else {
            let source = self.driver(id, "r")?;
            let input = &self.numeric.0.parts[source];
            let value = match input.kind() {
                PartKind::Step => number(input, "before"),
                PartKind::Constant => number(input, "value"),
                _ => {
                    return Err(refusal(
                        id,
                        "loadSource",
                        "Variable load requires a constant or single step",
                    ));
                }
            };
            (value, self.replace(source, id, pwm, false)?)
        };
        if before <= 0. {
            return Err(refusal(id, "resistance", "Expected positive resistance"));
        }
        Ok(Stimulus {
            kind: Kind::Resistance,
            id: id.into(),
            before,
            after: Some(before / 2.),
            change,
        })
    }
}

fn refusal(target: &str, reason: &'static str, message: impl Into<String>) -> Error {
    let mut error = Error::invalid(target, message);
    error.reason = Some(reason);
    error
}

fn number(part: &Part, key: &str) -> f64 {
    super::slot_number(&part.parameters[key]).expect("validated numeric part")
}

fn align(time: f64, period: f64) -> Result<f64, Error> {
    let count = time / period;
    if !time.is_finite() || time <= 0. || count > i32::MAX as f64 {
        return Err(refusal(
            "time",
            "stepWindow",
            "Expected positive, resolvable PWM window",
        ));
    }
    let nearest = count.round() * period;
    Ok(if same_clock_time(time, nearest) {
        nearest
    } else {
        count.ceil() * period
    })
}

/// A single injected path takes precedence. Multiple equally suitable
/// choices have no default, and are selected explicitly by sum ID.
pub fn candidates(source: &Document) -> Result<Candidates, Error> {
    Ok(Analysis::new(source)?.choices)
}

/// Keep the loop choices tied to the unchanged source used for comparisons.
pub struct Analysis<'a> {
    view: AnalysisView<'a>,
    choices: Candidates,
}

impl<'a> Analysis<'a> {
    pub fn new(source: &'a Document) -> Result<Self, Error> {
        let view = AnalysisView::new(source)?;
        let choices = candidates_for(&Network::new(&view)?, None)?;
        Ok(Self { view, choices })
    }

    pub fn choices(&self) -> &Candidates {
        &self.choices
    }

    pub fn source(&self) -> &Document {
        self.view.origins.source
    }

    pub fn prepare(
        &self,
        request: &Request<'_>,
        comparison: Option<Comparison<'_>>,
    ) -> Result<Prepared, Error> {
        prepare::prepare_for(self, request, comparison)
    }
}

// Restrict diagnostics as well as successful loops when the caller selected a PI.
fn candidates_for(path: &Network<'_>, sum: Option<&str>) -> Result<Candidates, Error> {
    let circuit = path.numeric.circuit();
    let (drive, pwm) = path.clock()?;
    let period_s = super::timing::fixed_period(&circuit.parts[pwm]);
    let step = integration_step_for(path.numeric, &path.nets)?.applied_s;
    if period_s <= 0. || !same_clock_time(period_s, (period_s / step).round() * step) {
        return Err(refusal(
            pwm,
            "pwmGrid",
            "PWM period must align with the applied integration grid",
        ));
    }
    let start_s = align(circuit.simulation.stop_time_s.max(0.04), period_s)?;
    let mut loops = Vec::new();
    let mut excluded = Vec::new();
    for (id, part) in &circuit.parts {
        if sum.is_none_or(|s| s == id) && part.kind() == PartKind::Sum && path.signal(id, drive) {
            match path.find_loop(id, drive, pwm, &mut excluded) {
                Ok(found) => loops.push(found),
                Err(e) => excluded.push(e),
            }
        }
    }
    if loops.is_empty() && excluded.is_empty() {
        excluded.push(refusal(drive, "missingSum", "No DC error sum"));
    }
    loops.sort_by_key(|l| l.injections.is_empty());
    let mut usable = loops.iter().filter(|l| !l.stimuli.is_empty());
    let default_sum = usable
        .next()
        .filter(|first| {
            usable
                .next()
                .is_none_or(|next| !first.injections.is_empty() && next.injections.is_empty())
        })
        .map(|l| l.sum.clone());
    Ok(Candidates {
        pwm: pwm.into(),
        period_s,
        start_s,
        duration_s: start_s,
        tolerance: 0.02,
        loops,
        default_sum,
        excluded,
    })
}
