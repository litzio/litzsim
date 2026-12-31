//! Pick a loop by expanded PI ID. The authored scopes survive in both copies
//! so the same edits work in tuning::request, step::prepare and the original.
use super::{
    AnalysisView, ControlLoop, Document, Error, Network, Part, Target, candidates_for,
    first_signals, number, prepare::hold_step, refusal, tuning,
};
use crate::circuit::PartKind;
use crate::circuit::{
    Circuit,
    timing::{self, Update},
};
use crate::{
    solver,
    waves::{self, Channel},
};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Single,
    Inner,
    Outer,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub block_id: String,
    pub role: Role,
    pub pwm: String,
    pub sensor: String,
    pub sum: String,
    /// Original command source, before substituting the inner DC command.
    pub reference: String,
    pub sampler: Option<String>,
    pub sampling: Option<Value>,
    pub injection: String,
    pub reused: bool,
    pub advisory: Option<&'static str>,
    pub kp: Target,
    pub ki: Target,
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub struct OperatingPoint {
    pub from_s: f64,
    pub to_s: f64,
    pub value: f64,
    pub saturated: Vec<String>,
    /// Future steps fixed at their measured levels in both copies.
    pub held: std::collections::BTreeMap<String, f64>,
}

#[derive(Debug)]
pub struct Prepared {
    pub selection: Selection,
    pub operating_point: Option<OperatingPoint>,
    pub sweep: Document,
    pub reference_hz: f64,
    pub step: Document,
    pub control: ControlLoop,
    // None for a PI that inherits a duty-dependent centre conversion.
    sample_schedule: Option<(f64, f64)>,
}

impl Prepared {
    /// Enable only on the step copy. Convert held feedback to the selected
    /// plot units, including polarity and gains before the sampler.
    pub fn record_sampler(
        &mut self,
        channel: &str,
    ) -> Result<Option<(String, waves::StepSample)>, Error> {
        let Some(id) = &self.selection.sampler else {
            return Ok(None);
        };
        let view = AnalysisView::new(&self.step)?;
        let scale = {
            let path = Network::new(&view)?;
            let input = path.input(id, "in", 1.)?;
            let (drive, _) = path.clock()?;
            let feedback = path.feedback(&self.control.sum, drive)?;
            let output = self
                .control
                .outputs
                .iter()
                .find(|o| o.channel == channel)
                .ok_or_else(|| refusal(channel, "unknownChannel", "Unknown feedback channel"))?;
            output.per_reference / feedback.ratio / input.scale
        };
        let mut step = self.step.clone();
        view.origins.part_mut(&mut step.0, id).record.output = true;
        step.refresh_projection()?;
        self.step = step;
        Ok(Some((
            Channel::part_name(id, "out"),
            waves::StepSample {
                scale,
                schedule: self.sample_schedule,
            },
        )))
    }
}

fn ambiguous(id: &str) -> Error {
    refusal(
        id,
        "ambiguousLoop",
        "Expected a unique error sum and feedback branch",
    )
}

// Follow the selected PI to its own error sum. In a cascade both PIs are
// forward compensators of the outer sum, so membership alone is insufficient.
impl<'a> Network<'a> {
    pub(super) fn error_sum(&self, pi: &'a str) -> Result<&'a str, Error> {
        let sums = first_signals(&self.links.upstream, pi, |id| {
            self.numeric.0.parts[id].kind() == PartKind::Sum
        });
        match sums.as_slice() {
            [sum] => Ok(sum),
            [] => Err(refusal(pi, "missingSum", "Expected a PI error sum")),
            _ => Err(ambiguous(pi)),
        }
    }

    pub(super) fn cascade(
        &self,
        pi: &'a str,
        drive: &'a str,
    ) -> Result<(Role, Option<&'a str>), Error> {
        if !self.signal(pi, drive) {
            return Err(refusal(pi, "outsideLoop", "PI does not drive the PWM"));
        }
        let others: Vec<_> = self
            .numeric
            .0
            .parts
            .iter()
            .filter(|(id, p)| {
                id.as_str() != pi && p.kind() == PartKind::Pi && self.signal(id, drive)
            })
            .map(|(id, _)| id.as_str())
            .collect();
        let (role, outer, inner) = match others.as_slice() {
            [] => return Ok((Role::Single, None)),
            &[other] if self.signal(other, pi) => (Role::Inner, other, pi),
            &[other] if self.signal(pi, other) => (Role::Outer, pi, other),
            _ => return Err(ambiguous(pi)),
        };
        let sum = self.error_sum(inner)?;
        let command = self.feedback(sum, drive)?.reference;
        let mut current = command;
        let mut seen = std::collections::BTreeSet::new();
        while current != outer {
            if !seen.insert(current) {
                return Err(ambiguous(current));
            }
            if !matches!(
                self.numeric.0.parts[current].kind(),
                PartKind::Limiter | PartKind::Gain | PartKind::AcInjection
            ) {
                return Err(ambiguous(current));
            }
            current = self.driver(current, "in")?;
        }
        Ok((role, Some(outer)))
    }

    pub(super) fn check_site(
        &self,
        feedback: &super::Feedback<'a>,
        drive: &'a str,
    ) -> Result<(), Error> {
        let node = feedback.sense;
        let branches = self
            .links
            .downstream
            .get(node)
            .into_iter()
            .flatten()
            .filter(|&&id| id == drive || self.signal(id, drive))
            .count();
        if branches != 1 || self.numeric.0.parts[feedback.reference].kind().is_sensor() {
            return Err(ambiguous(node));
        }
        Ok(())
    }

    // Substitute an output in its own sheet, preserving labels, ports and
    // net IDs. A disconnected outer regulator remains observation-only.
    fn substitute(
        &self,
        doc: &mut Document,
        id: &str,
        value: Option<f64>,
    ) -> Result<String, Error> {
        self.splice(doc, id, "out", false, value)
    }

    // Moving the driver cuts the whole net. Moving an input only cuts that branch.
    pub(in crate::circuit) fn splice(
        &self,
        doc: &mut Document,
        id: &str,
        terminal: &str,
        receiver: bool,
        value: Option<f64>,
    ) -> Result<String, Error> {
        self.check_instance(id)?;
        let insert = |sheet: &mut Circuit, local: &str| -> Result<String, Error> {
            let (kind, prefix) = if value.is_some() {
                (PartKind::Constant, "TuneRef")
            } else {
                (PartKind::AcInjection, "TuneAc")
            };
            let fresh = (1..)
                .map(|n| format!("{prefix}{n}"))
                .find(|s| !sheet.parts.contains_key(s) && !sheet.nets.contains_key(s))
                .unwrap();
            let endpoint = format!("{local}.{terminal}");
            let (net, pin) = sheet
                .nets
                .iter_mut()
                .find_map(|(name, pins)| {
                    pins.iter_mut().find(|p| **p == endpoint).map(|p| (name, p))
                })
                .ok_or_else(|| ambiguous(id))?;
            let (near, far) = if receiver {
                ("in", "out")
            } else {
                ("out", "in")
            };
            *pin = format!("{fresh}.{near}");
            sheet.routes.remove(net);
            if receiver && value.is_some() {
                // Disconnect just this sink. Leave all other users of the
                // resolved signal (including labels) on the original net.
                let old = net.clone();
                let pins = sheet.nets.get_mut(&old).unwrap();
                pins.retain(|x| x != &format!("{fresh}.in"));
                if pins.len() < 2 {
                    sheet.nets.remove(&old);
                }
                sheet.nets.insert(
                    fresh.clone(),
                    vec![endpoint.clone(), format!("{fresh}.out")],
                );
            }
            let mut part = Part {
                kind: kind.into(),
                parameters: Default::default(),
                record: Default::default(),
                definition: None,
                state: None,
                show_name: None,
                show_value: None,
                block: None,
                clock_inputs: Default::default(),
            };
            if let Some(v) = value {
                part.parameters.insert("value".into(), v.into());
            } else {
                sheet
                    .nets
                    .insert(fresh.clone(), vec![endpoint, format!("{fresh}.{far}")]);
            }
            sheet.parts.insert(fresh.clone(), part);
            Ok(fresh)
        };
        let origin = self.origins.locate(id);
        let fresh = origin.edit(&mut doc.0, insert)?;
        let result = if origin.scope.is_empty() {
            fresh
        } else {
            format!("{}/{fresh}", origin.scope)
        };
        doc.refresh_projection()?;
        doc.numeric().0.validate()?;
        Ok(result)
    }
}

pub(super) fn pi_clock(path: &Network<'_>, pi: &str) -> Result<Option<super::SampleTiming>, Error> {
    match timing::sample_update(path.numeric, &path.nets, pi)? {
        Some(Update::Sampled { clock, .. }) => Ok(Some(clock)),
        Some(Update::Conflict { .. }) => Err(refusal(pi, "sourceClock", "Conflicting PI clocks")),
        _ => Ok(None),
    }
}

fn selected(network: &Network<'_>, sum: &str) -> Result<ControlLoop, Error> {
    let list = candidates_for(network, Some(sum))?;
    let path = list.loops.into_iter().find(|l| l.sum == sum);
    if let Some(path) = path
        && !path.stimuli.is_empty()
    {
        return Ok(path);
    }
    Err(list
        .excluded
        .into_iter()
        .find(|e| e.reason != Some("startupRamp"))
        .unwrap_or_else(|| refusal(sum, "unsupportedStimulus", "No usable step stimulus")))
}

/// Structural eligibility for the context menu. Never integrates the circuit.
pub fn check(source: &Document, pi: &str) -> Result<Selection, Error> {
    preview(source, pi).map(|p| p.selection)
}

/// Structural copies for request validation. The inner command is a
/// placeholder until prepare measures the original operating point.
pub fn preview(source: &Document, pi: &str) -> Result<Prepared, Error> {
    build(source, pi, None)
}

/// Only an inner selection needs a run. Check cancellation during that run.
pub fn prepare(
    source: &Document,
    pi: &str,
    mut stop: impl FnMut() -> bool,
) -> Result<Prepared, Error> {
    build(source, pi, Some(&mut stop))
}

fn build(
    source: &Document,
    pi: &str,
    stop: Option<&mut dyn FnMut() -> bool>,
) -> Result<Prepared, Error> {
    build_checked(source, pi, stop).map_err(|mut e| {
        e.target_id.get_or_insert_with(|| pi.into());
        e.reason.get_or_insert("invalidTuningCircuit");
        e
    })
}

fn build_checked(
    source: &Document,
    pi: &str,
    stop: Option<&mut dyn FnMut() -> bool>,
) -> Result<Prepared, Error> {
    let view = AnalysisView::new(source)?;
    let numeric = view.numeric();
    let circuit = &numeric.0;
    let path = Network::new(&view)?;
    let (drive, pwm) = path.clock()?;
    let Some((id, _)) = circuit
        .parts
        .get_key_value(pi)
        .filter(|(_, p)| p.kind() == PartKind::Pi)
    else {
        return Err(refusal(
            pi,
            "inactivePi",
            "Expected an active PI at this instance path",
        ));
    };
    let (role, outer) = path.cascade(id, drive)?;
    let sum = path.error_sum(id)?;
    let feedback = path.feedback(sum, drive)?;
    path.check_site(&feedback, drive)?;
    let existing = feedback.injection.map(str::to_owned);
    let sampler = feedback.sampler.map(str::to_owned);
    let clock_error = |mut e: Error| {
        if let Some(s) = &sampler {
            e.related_ids.push(s.clone());
            e.message = format!("{pi} / {s}: {}", e.message);
        }
        e
    };
    let clock = pi_clock(&path, pi).map_err(&clock_error)?;
    let sample_schedule = if sampler.is_some() {
        let timing = clock.as_ref().ok_or_else(|| {
            clock_error(refusal(
                pi,
                "sampleClock",
                "PI 갱신 시계를 확인할 수 없습니다.",
            ))
        })?;
        if let Some((other, _)) = circuit.parts.iter().find(|(other, part)| {
            part.kind() == PartKind::Sampler && path.signal(sum, other) && path.signal(other, pi)
        }) {
            return Err(clock_error(refusal(
                pi,
                "sampleClock",
                format!(
                    "합산 뒤의 {other}가 오차를 다시 표본화해 PI가 읽은 피드백을 분리할 수 없습니다."
                ),
            )));
        }
        timing::sample_schedule(numeric, timing).map_err(&clock_error)?
    } else {
        None
    };
    let sampling = sampler
        .as_ref()
        .map(|s| circuit.parts[s].parameters["soc"].clone())
        .or_else(|| clock.as_ref().map(|t| serde_json::json!(t)));
    let mut step = source.clone();
    let mut operating_point = None;
    if let (Role::Inner, Some(outer)) = (role, outer) {
        let outer_sum = path.error_sum(outer)?;
        let outer_loop = path.find_loop(outer_sum, drive, pwm, &mut vec![])?;
        operating_point = InnerLoop {
            path: &path,
            pi,
            sum,
            drive,
            pwm,
            outer,
            feedback,
            outer_reference: &outer_loop.reference,
            outer_sensor: &outer_loop.sensor,
        }
        .open(&mut step, clock, clock_error, stop)?
        .1;
    }
    // Step and sweep start identical. Borrow the sweep so a later load
    // adjustment on the step copy cannot invalidate its network.
    let mut sweep = step.clone();
    let opened;
    let initial = if role == Role::Inner {
        opened = AnalysisView::new(&sweep)?;
        &Network::new(&opened)?
    } else {
        &path
    };
    let mut control = selected(initial, sum)?;
    // A load stimulus replaces the old step from t=0. When the inner
    // sensor measures voltage, base that stimulus on the settled load.
    if let Some(op) = &operating_point {
        let mut changed = false;
        for stimulus in &control.stimuli {
            if stimulus.kind == super::Kind::Resistance
                && let super::Change::Replace { source: id, .. } = &stimulus.change
                && circuit.parts[id].kind() == PartKind::Step
                && !op.held.contains_key(id)
                && number(&circuit.parts[id], "before") != number(&circuit.parts[id], "after")
            {
                hold_step(
                    path.origins.part_mut(&mut step.0, id),
                    number(&circuit.parts[id], "after"),
                );
                changed = true;
            }
        }
        if changed {
            step.refresh_projection()?;
            control = selected(&Network::new(&AnalysisView::new(&step)?)?, sum)?;
        }
    }
    let reused = existing.is_some();
    let (injection, candidates) = if let Some(id) = existing {
        let candidates = tuning::candidates_for(initial, &id);
        (id, candidates)
    } else {
        let id = path.substitute(&mut sweep, feedback.sense, None)?;
        let candidates =
            AnalysisView::new(&sweep).and_then(|v| tuning::candidates_for(&Network::new(&v)?, &id));
        (id, candidates)
    };
    let (list, reference_hz) = candidates.map_err(&clock_error)?;
    let mut candidate = list
        .eligible
        .into_iter()
        .find(|c| c.id == pi)
        .ok_or_else(|| {
            let reason = list.excluded.get(pi).copied().unwrap_or("outsideLoop");
            if reason == "fastPi" {
                clock_error(refusal(
                    pi,
                    reason,
                    "PI 갱신이 입력 표본 또는 출력 갱신보다 빠릅니다.",
                ))
            } else {
                refusal(pi, reason, "Not a series PI")
            }
        })?;
    // Holding a future step can erase a shared variable use in the copy.
    // Editing must still be safe on the original document.
    if operating_point
        .as_ref()
        .is_some_and(|op| !op.held.is_empty())
    {
        candidate.targets = path
            .origins
            .targets(id, &circuit.parts[id], tuning::tunable_parameter, false)?
            .0;
    }
    // A literal override has no uses in its parent. Its parameter can
    // still feed several blocks inside the child definition.
    let mut shared_override = false;
    let [kp, ki] = tuning::pi_targets(path.origins, &candidate, |definition, name| {
        shared_override |= source
            .0
            .body(definition)
            .map_or(true, |body| body.references().uses(name).count() > 1);
    })
    .ok_or_else(|| {
        refusal(
            pi,
            "notIndependent",
            "Expected independent PI gains in one scope",
        )
    })?;
    for t in [kp, ki] {
        if shared_override
            || t.uses.len() > 1
            || t.definition
                .as_ref()
                .is_some_and(|name| path.origins.shared(name))
        {
            return Err(refusal(
                pi,
                "sharedEdit",
                "PI edit would affect another block",
            ));
        }
    }
    let selection = Selection {
        block_id: pi.into(),
        role,
        pwm: pwm.into(),
        sensor: feedback.sense.into(),
        sum: sum.into(),
        reference: feedback.reference.into(),
        sampler,
        sampling,
        injection,
        reused,
        advisory: list.advisory,
        kp: kp.clone(),
        ki: ki.clone(),
    };
    Ok(Prepared {
        selection,
        operating_point,
        sweep,
        reference_hz,
        step,
        control,
        sample_schedule,
    })
}

pub(super) struct InnerLoop<'a, 'b> {
    pub path: &'b Network<'a>,
    pub pi: &'a str,
    pub sum: &'a str,
    pub drive: &'a str,
    pub pwm: &'a str,
    pub outer: &'a str,
    pub feedback: super::Feedback<'a>,
    pub outer_reference: &'b str,
    pub outer_sensor: &'b str,
}

impl InnerLoop<'_, '_> {
    pub(super) fn open(
        self,
        step: &mut Document,
        clock: Option<super::SampleTiming>,
        clock_error: impl Fn(Error) -> Error,
        stop: Option<&mut dyn FnMut() -> bool>,
    ) -> Result<(String, Option<OperatingPoint>), Error> {
        let Self {
            path,
            pi,
            sum,
            drive,
            outer,
            feedback,
            ..
        } = self;
        let cmd = feedback.reference;
        path.check_branch(cmd, sum)?;
        // Disconnect first, even during the menu check. A branch before
        // the limiter can still feed the duty command or another actuator.
        let fixed = path.substitute(step, cmd, Some(1.))?;
        {
            let view = AnalysisView::new(step)?;
            let after = Network::new(&view)?;
            if after.signal(outer, drive)
                || after.numeric.0.parts.iter().any(|(id, p)| {
                    disturbance(p) == Disturbance::PowerInput && after.signal(outer, id)
                })
            {
                return Err(refusal(
                    outer,
                    "outerFeedback",
                    "Outer PI still drives the power stage after disconnection",
                ));
            }
            if pi_clock(&after, pi).map_err(&clock_error)? != clock {
                return Err(clock_error(refusal(
                    pi,
                    "sourceClock",
                    "Opening the outer loop changes the PI clock",
                )));
            }
        }
        if let Some(stop) = stop {
            let op = measure(&self, stop)?;
            op.apply(path, step, &fixed)?;
            return Ok((fixed, Some(op)));
        }
        Ok((fixed, None))
    }
}

impl OperatingPoint {
    pub(in crate::circuit) fn apply(
        &self,
        path: &Network<'_>,
        copy: &mut Document,
        fixed: &str,
    ) -> Result<(), Error> {
        path.origins
            .part_mut(&mut copy.0, fixed)
            .parameters
            .insert("value".into(), self.value.into());
        for (id, value) in &self.held {
            if path.numeric.0.require_part(id)?.kind() != PartKind::Step {
                return Err(unsupported(id));
            }
            hold_step(path.origins.part_mut(&mut copy.0, id), *value);
        }
        copy.refresh_projection()
    }
}

#[derive(PartialEq, Eq)]
enum Disturbance {
    PowerInput,
    Ramp,
    Step,
    TimedSwitch,
    None,
}

fn disturbance(part: &Part) -> Disturbance {
    use PartKind::*;
    match part.kind() {
        VariableResistor | SignalVoltage | SignalCurrent => Disturbance::PowerInput,
        TimedSwitch => Disturbance::TimedSwitch,
        Step => Disturbance::Step,
        Ramp => Disturbance::Ramp,
        DcCurrent | Dc | Sine | Resistor | Inductor | Capacitor | IdealTransformer | Ground
        | Diode | Nmos | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator
        | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant
        | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
        | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag
        | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort | OutputPort
        | Subcircuit => Disturbance::None,
    }
}

fn checks_saturation(part: &Part) -> bool {
    use PartKind::*;
    match part.kind() {
        Pi | Type2 | Limiter => true,
        DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
        | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Pwm
        | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
        | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
        | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta | Sampler | Gain | Integrator | MathFunction | TransferFunction
        | LowPassFilter | NotchFilter | PrController | LeadLag | AcInjection | Not | And | Or
        | Xor | Sin | Cos | Port | InputPort | OutputPort | Subcircuit => false,
    }
}

fn unsettled(id: &str) -> Error {
    refusal(
        id,
        "unsettledCommand",
        "Allow 40 stationary PWM cycles after the last change; extend the stop time",
    )
}

fn unsupported(id: &str) -> Error {
    refusal(
        id,
        "varyingOperatingPoint",
        "Cannot hold this time-dependent power input for inner tuning",
    )
}

// Account for scheduled changes independently of the measured drift. In
// particular, a last-cycle load edge can precede the next PI update.
fn conditions<'a>(
    path: &Network<'a>,
    drive: &str,
    startup: &str,
    from: f64,
    to: f64,
) -> Result<(Option<&'a str>, std::collections::BTreeMap<String, f64>), Error> {
    let doc = path.numeric;
    let parts = &doc.0.parts;
    let mut sources = std::collections::BTreeSet::new();
    let mut latest: Option<(f64, &str)> = None;
    let mut held = std::collections::BTreeMap::new();
    for (id, part) in parts {
        let change = disturbance(part);
        if change == Disturbance::PowerInput {
            // Static gains and inactive injections cannot delay an edge.
            let drivers = first_signals(&path.links.upstream, id, |s| {
                !matches!(parts[s].kind(), PartKind::Gain | PartKind::AcInjection)
            });
            for source in drivers {
                match parts[source].kind() {
                    PartKind::Constant => (),
                    PartKind::Step => {
                        sources.insert(source);
                    }
                    _ => return Err(unsupported(source)),
                }
            }
        } else if change == Disturbance::Ramp && id != startup && path.signal(id, drive) {
            return Err(unsupported(id));
        } else if change == Disturbance::TimedSwitch
            || change == Disturbance::Step && path.signal(id, drive)
        {
            sources.insert(id.as_str());
        }
    }
    for id in sources {
        let part = &parts[id];
        let at = if part.kind() == PartKind::TimedSwitch {
            number(part, "switchTime_s")
        } else {
            let before = number(part, "before");
            let after = number(part, "after");
            if before == after {
                continue;
            }
            if let Some(clock) = part.sample_timing(id)? {
                // Use the solver's source-only clock evaluation. A step
                // between ticks changes at the next tick, not its nominal time.
                if !matches!(
                    clock,
                    super::SampleTiming::Pwm { position: 0., .. }
                        | super::SampleTiming::Fixed { phase_deg: 0., .. }
                ) {
                    return Err(unsupported(id));
                }
                solver::source_preview(doc, id)?
                    .points
                    .into_iter()
                    .find(|p| p[1] == after)
                    .map_or(f64::INFINITY, |p| p[0])
            } else {
                number(part, "stepTime_s")
            }
        };
        if at > to && !solver::same_clock_time(at, to) {
            if part.kind() == PartKind::TimedSwitch {
                return Err(unsupported(id));
            }
            path.check_instance(id)?;
            held.insert(id.to_owned(), number(part, "before"));
        } else if at >= from || solver::same_clock_time(at, from) {
            return Err(unsettled(id));
        } else if latest.is_none_or(|(t, _)| at > t) {
            latest = Some((at, id));
        }
    }
    Ok((latest.map(|(_, id)| id), held))
}

// Read the actual command after limiting. A cycle mean of the sensor is
// not the command when current is sampled at the start of the period.
fn measure(
    inner: &InnerLoop<'_, '_>,
    stop: &mut dyn FnMut() -> bool,
) -> Result<OperatingPoint, Error> {
    let InnerLoop {
        path,
        drive,
        pwm,
        feedback,
        outer_reference,
        outer_sensor,
        ..
    } = *inner;
    let numeric = path.numeric;
    let command = feedback.reference;
    let period = timing::fixed_period(&numeric.0.parts[pwm]);
    let to_s = numeric.stop_time_s();
    let from_s = to_s - 40. * period;
    if from_s < 0. {
        return Err(unsettled(command));
    }
    let (last_change, held) = conditions(path, drive, outer_reference, from_s, to_s)?;
    let invalid = |id: &str| unsettled(last_change.unwrap_or(id));
    let startup = &numeric.0.parts[outer_reference];
    if startup.kind() == PartKind::Ramp
        && from_s
            < number(startup, "startTime_s")
                + number(startup, "finalValue") / number(startup, "slope_per_s")
    {
        return Err(unsettled(outer_reference));
    }
    let mut doc = numeric.clone();
    let sim = &mut doc.0.simulation;
    sim.output_step_s = None;
    sim.output_start_s = Some((from_s - 2. * sim.time_step()?).max(0.));
    let mut ids = vec![command, feedback.sense, outer_sensor];
    for (id, part) in &path.numeric.0.parts {
        if checks_saturation(part) && id != command && path.signal(id, drive) {
            ids.push(id.as_str());
        }
    }
    let mut names: Vec<_> = ids
        .iter()
        .map(|&id| Channel::part_name(id, "out"))
        .collect();
    let mut internal = Vec::new();
    for &id in &ids {
        let part = doc.0.parts.get_mut(id).unwrap();
        part.record.output = true;
        if part.kind() == PartKind::Type2 {
            part.record.type2_pi = true;
            names.push(Channel::type2_pi(id));
            internal.push(id);
        }
    }
    solver::validate_sweep_channels(&doc, &doc.circuit().connections(), Default::default())?;
    let wave = waves::record_only(&names, || solver::simulate(&doc, stop))?;
    let stats = |a, b| {
        wave.measure(&names, a, b)
            .map_err(|e| refusal(command, "invalidTuningCircuit", e.to_string()))
    };
    let mid = (from_s + to_s) / 2.;
    let early = stats(from_s, mid)?;
    let late = stats(mid, to_s)?;
    let whole = stats(from_s, to_s)?;
    let cmd = &whole.channels[0];
    let value = cmd.average.ok_or_else(|| invalid(command))?;
    if cmd.maximum.unwrap() - cmd.minimum.unwrap() > 0.01 * value.abs() {
        return Err(invalid(command));
    }
    for (i, &id) in ids.iter().enumerate().take(3).skip(1) {
        let a = early.channels[i].average.ok_or_else(|| invalid(id))?;
        let b = late.channels[i].average.ok_or_else(|| invalid(id))?;
        if (a - b).abs() > 0.01 * b.abs() {
            return Err(invalid(id));
        }
    }
    let mut saturated = Vec::new();
    for (id, stats) in ids.into_iter().chain(internal).zip(&whole.channels) {
        let part = &numeric.0.parts[id];
        if !checks_saturation(part) {
            continue;
        }
        if (stats.minimum.unwrap() <= number(part, "min")
            || stats.maximum.unwrap() >= number(part, "max"))
            && !saturated.iter().any(|seen| seen == id)
        {
            saturated.push(id.into());
        }
    }
    Ok(OperatingPoint {
        from_s,
        to_s,
        value,
        saturated,
        held,
    })
}
