//! Pick a loop by expanded PI ID. The authored scopes survive in both copies
//! so the same edits work in tuning::request, step::prepare and the original.
use super::{
    AC_INJECTION_KIND, Circuit, ControlLoop, Document, Error, Part, Path, Target, candidates,
    first_signals, number, refusal, tuning,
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

#[derive(Debug, Serialize)]
pub struct OperatingPoint {
    pub from_s: f64,
    pub to_s: f64,
    pub value: f64,
    pub saturated: Vec<String>,
}

#[derive(Debug)]
pub struct Prepared {
    pub selection: Selection,
    pub operating_point: Option<OperatingPoint>,
    pub sweep: Document,
    pub step: Document,
    pub control: ControlLoop,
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
impl<'a> Path<'a> {
    fn error_sum(&self, pi: &'a str) -> Result<&'a str, Error> {
        let sums = first_signals(&self.links.upstream, pi, |id| {
            self.circuit.parts[id].kind == "sum"
        });
        match sums.as_slice() {
            [sum] => Ok(sum),
            [] => Err(refusal(pi, "missingSum", "Expected a PI error sum")),
            _ => Err(ambiguous(pi)),
        }
    }

    fn cascade(&self, pi: &'a str, drive: &'a str) -> Result<(Role, Option<&'a str>), Error> {
        if !self.signal(pi, drive) {
            return Err(refusal(pi, "outsideLoop", "PI does not drive the PWM"));
        }
        let others: Vec<_> = self
            .circuit
            .parts
            .iter()
            .filter(|(id, p)| id.as_str() != pi && p.kind == "pi" && self.signal(id, drive))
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
                self.circuit.parts[current].kind.as_str(),
                "limiter" | "gain" | AC_INJECTION_KIND
            ) {
                return Err(ambiguous(current));
            }
            current = self.driver(current, "in")?;
        }
        Ok((role, Some(outer)))
    }

    fn check_site(&self, feedback: &super::Feedback<'a>, drive: &'a str) -> Result<(), Error> {
        let node = feedback.sense;
        let branches = self
            .links
            .downstream
            .get(node)
            .into_iter()
            .flatten()
            .filter(|&&id| id == drive || self.signal(id, drive))
            .count();
        if branches != 1
            || matches!(
                self.circuit.parts[feedback.reference].kind.as_str(),
                "currentSensor" | "voltageSensor"
            )
        {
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
        self.check_instance(id)?;
        let insert = |sheet: &mut Circuit, local: &str| -> Result<String, Error> {
            let (kind, prefix) = if value.is_some() {
                ("constant", "TuneRef")
            } else {
                (AC_INJECTION_KIND, "TuneAc")
            };
            let fresh = (1..)
                .map(|n| format!("{prefix}{n}"))
                .find(|s| !sheet.parts.contains_key(s) && !sheet.nets.contains_key(s))
                .unwrap();
            let out = format!("{local}.out");
            let (net, pin) = sheet
                .nets
                .iter_mut()
                .find_map(|(name, pins)| pins.iter_mut().find(|p| **p == out).map(|p| (name, p)))
                .ok_or_else(|| ambiguous(id))?;
            *pin = format!("{fresh}.out");
            sheet.routes.remove(net);
            let mut part = Part {
                kind: kind.into(),
                parameters: Default::default(),
                record: Default::default(),
                definition: None,
                state: None,
                show_name: None,
                block: None,
            };
            if let Some(v) = value {
                part.parameters.insert("value".into(), v.into());
            } else {
                sheet
                    .nets
                    .insert(fresh.clone(), vec![out, format!("{fresh}.in")]);
            }
            sheet.parts.insert(fresh.clone(), part);
            Ok(fresh)
        };
        let result = if let Some((scope, local)) = id.rsplit_once('/') {
            let name = self.instances[scope].definition;
            let mut body = doc.0.body(name)?;
            let fresh = insert(&mut body, local)?;
            doc.0.store_body(name, body);
            format!("{scope}/{fresh}")
        } else {
            insert(&mut doc.0, id)?
        };
        doc.refresh_projection()?;
        doc.numeric().0.validate()?;
        Ok(result)
    }
}

fn pi_clock(doc: &Document, pi: &str) -> Result<Option<super::SampleTiming>, Error> {
    let part = &doc.0.parts[pi];
    if let Some(timing) = part.sample_timing(pi)? {
        return Ok(Some(timing));
    }
    match solver::inherited_clocks(doc, &doc.0.connections())?.remove(pi) {
        Some(solver::InheritedClock::Sampled { clock, .. }) => Ok(Some(clock)),
        Some(solver::InheritedClock::Conflict { .. }) => {
            Err(refusal(pi, "sourceClock", "Conflicting PI clocks"))
        }
        _ => Ok(None),
    }
}

fn selected(doc: &Document, sum: &str) -> Result<ControlLoop, Error> {
    let list = candidates(doc)?;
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
    build(source, pi, None).map(|p| p.selection)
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
    let flat = source.flatten()?;
    let numeric = flat.numeric();
    let circuit = &numeric.0;
    let path = Path::new(source, circuit)?;
    let (drive, pwm) = path.clock()?;
    let Some((id, _)) = circuit
        .parts
        .get_key_value(pi)
        .filter(|(_, p)| p.kind == "pi")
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
    let clock = pi_clock(numeric, pi)?;
    let sampling = sampler
        .as_ref()
        .map(|s| circuit.parts[s].parameters["soc"].clone())
        .or_else(|| clock.as_ref().map(|t| serde_json::json!(t)));
    let mut step = source.clone();
    let mut operating_point = None;
    if let (Role::Inner, Some(outer)) = (role, outer) {
        let outer_sum = path.error_sum(outer)?;
        let outer_loop = path.find_loop(source, outer_sum, drive, pwm, &mut vec![])?;
        let cmd = feedback.reference;
        path.check_branch(cmd, sum)?;
        // A nominal value tests connectivity and clocks only. It is never
        // returned as a stimulus, nor used for measurement or a run.
        if let Some(stop) = stop {
            operating_point = Some(measure(
                numeric,
                &path,
                drive,
                pwm,
                &feedback,
                &outer_loop,
                stop,
            )?);
        }
        path.substitute(
            &mut step,
            cmd,
            Some(operating_point.as_ref().map_or(1., |op| op.value)),
        )?;
        if pi_clock(step.flatten()?.numeric(), pi)? != clock {
            return Err(refusal(
                pi,
                "sourceClock",
                "Opening the outer loop changes the PI clock",
            ));
        }
    }
    let control = selected(&step, sum)?;
    let mut sweep = step.clone();
    let reused = existing.is_some();
    let injection = match existing {
        Some(id) => id,
        None => path.substitute(&mut sweep, feedback.sense, None)?,
    };
    let list = tuning::candidates(&sweep, &injection)?;
    let candidate = list.eligible.iter().find(|c| c.id == pi).ok_or_else(|| {
        refusal(
            pi,
            list.excluded.get(pi).copied().unwrap_or("outsideLoop"),
            "Not a series PI",
        )
    })?;
    // A literal override has no uses in its parent. Its parameter can
    // still feed several blocks inside the child definition.
    let mut shared_override = false;
    let [kp, ki] = tuning::pi_targets(source, candidate, |definition, name| {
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
            || t.definition.as_ref().is_some_and(|name| {
                path.instances
                    .values()
                    .filter(|i| i.definition == name)
                    .count()
                    > 1
            })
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
        step,
        control,
    })
}

// Read the actual command after limiting. A cycle mean of the sensor is
// not the command when current is sampled at the start of the period.
fn measure(
    numeric: &Document,
    path: &Path<'_>,
    drive: &str,
    pwm: &str,
    feedback: &super::Feedback<'_>,
    outer: &ControlLoop,
    stop: &mut dyn FnMut() -> bool,
) -> Result<OperatingPoint, Error> {
    let command = feedback.reference;
    let period = 1. / number(&numeric.0.parts[pwm], "frequency_Hz");
    let to_s = numeric.stop_time_s();
    let from_s = to_s - 40. * period;
    let invalid = |id: &str| {
        refusal(
            id,
            "unsettledCommand",
            "Expected a stationary command and feedback over the final 40 PWM cycles",
        )
    };
    if from_s < 0. {
        return Err(invalid(command));
    }
    let startup = &numeric.0.parts[&outer.reference];
    if startup.kind == "ramp"
        && from_s
            < number(startup, "startTime_s")
                + number(startup, "finalValue") / number(startup, "slope_per_s")
    {
        return Err(invalid(&outer.reference));
    }
    let mut doc = numeric.clone();
    let sim = &mut doc.0.simulation;
    sim.output_step_s = None;
    sim.output_start_s = Some((from_s - 2. * sim.time_step_s).max(0.));
    let mut ids = vec![command, feedback.sense, outer.sensor.as_str()];
    for (id, part) in &path.circuit.parts {
        if matches!(part.kind.as_str(), "pi" | "limiter") && id != command && path.signal(id, drive)
        {
            ids.push(id.as_str());
        }
    }
    let names: Vec<_> = ids
        .iter()
        .map(|&id| Channel::part_name(id, "out"))
        .collect();
    for &id in &ids {
        doc.0.parts.get_mut(id).unwrap().record.output = true;
    }
    solver::validate_sweep_channels(&doc, Default::default())?;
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
    for (id, stats) in ids.into_iter().zip(&whole.channels) {
        let part = &numeric.0.parts[id];
        if !matches!(part.kind.as_str(), "pi" | "limiter") {
            continue;
        }
        if stats.minimum.unwrap() <= number(part, "min")
            || stats.maximum.unwrap() >= number(part, "max")
        {
            saturated.push(id.into());
        }
    }
    Ok(OperatingPoint {
        from_s,
        to_s,
        value,
        saturated,
    })
}
