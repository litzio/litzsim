use super::{
    Analysis, AnalysisView, Change, Compensator, ControlLoop, Kind, Output, Stimulus, align,
    number, refusal,
};
use crate::circuit::PartKind;
use crate::circuit::{Circuit, Document, Error, Operation, Part, apply_in, variables};
use crate::solver::{integration_step, same_clock_time, validate_step_copy};
use crate::waves::StepWindow;
use serde_json::json;

pub struct Request<'a> {
    pub sum: &'a str,
    pub kind: Kind,
    pub id: &'a str,
    pub before: Option<f64>,
    pub after: f64,
    pub channel: &'a str,
    pub start_s: f64,
    pub duration_s: f64,
    /// Fraction of the reference change or the maintained target.
    pub tolerance: f64,
}

pub struct Comparison<'a> {
    pub block: &'a str,
    pub definition: Option<&'a str>,
    pub ops: &'a [Operation],
}

#[derive(Debug)]
pub struct Prepared {
    pub original: Document,
    pub comparison: Option<Document>,
    pub channel: String,
    pub unit: &'static str,
    pub window: StepWindow,
}

/// Resolve selections again against this revision. Both runs start at zero.
pub fn prepare(
    source: &Document,
    request: &Request<'_>,
    comparison: Option<Comparison<'_>>,
) -> Result<Prepared, Error> {
    Analysis::new(source)?.prepare(request, comparison)
}

pub(super) fn prepare_for(
    analysis: &Analysis<'_>,
    request: &Request<'_>,
    comparison: Option<Comparison<'_>>,
) -> Result<Prepared, Error> {
    let choices = analysis.choices();
    let path = choices
        .loops
        .iter()
        .find(|l| l.sum == request.sum)
        .ok_or_else(|| refusal(request.sum, "unknownLoop", "Unknown DC loop"))?;
    let stimulus = path
        .stimuli
        .iter()
        .find(|s| s.id == request.id && s.kind == request.kind)
        .ok_or_else(|| {
            refusal(
                request.id,
                "unsupportedStimulus",
                "Unsupported step on this loop",
            )
        })?;
    let output = path
        .outputs
        .iter()
        .find(|o| o.channel == request.channel)
        .ok_or_else(|| {
            refusal(
                request.channel,
                "unknownChannel",
                "Unknown feedback channel",
            )
        })?;
    let period_s = choices.period_s;
    let step_s = align(request.start_s, period_s)?;
    let end_s = step_s + align(request.duration_s, period_s)?;
    if request.before.is_some()
        && (stimulus.kind != Kind::Reference || path.held_reference.is_none())
    {
        return Err(refusal(
            request.id,
            "beforeOverride",
            "Only a step reference accepts a before value",
        ));
    }
    let before = match stimulus.kind {
        Kind::Reference => request.before,
        Kind::Resistance => path.held_reference,
    }
    .map_or(output.before, |v| v * output.per_reference);
    let after = match stimulus.kind {
        Kind::Reference => request.after * output.per_reference,
        Kind::Resistance => before,
    };
    let width = if stimulus.kind == Kind::Reference {
        (after - before).abs()
    } else {
        before.abs()
    };
    let band = width * request.tolerance;
    if request.after == request.before.unwrap_or(stimulus.before) {
        return Err(refusal(
            request.id,
            "sameLevels",
            "The before and after values must differ",
        ));
    }
    if ![request.after, before, after, band, end_s]
        .iter()
        .all(|v| v.is_finite())
        || band <= 0.
        || (stimulus.kind == Kind::Resistance && request.after <= 0.)
    {
        return Err(refusal(
            request.id,
            "invalidChange",
            "Expected a finite change, positive resistance and positive tolerance band",
        ));
    }
    let window = StepWindow {
        step_s,
        end_s,
        period_s,
        before,
        after,
        band,
    };
    let make = |view: &AnalysisView<'_>| copy(view, path, stimulus, request, output, window);
    let original = make(&analysis.view)?;
    let comparison = comparison
        .map(|edit| {
            let (draft, block) = apply_comparison(analysis.source(), path, &edit)?;
            let view = AnalysisView::new(&draft)?;
            check_comparison(&analysis.view, &view, path, block)?;
            make(&view)
        })
        .transpose()?;
    Ok(Prepared {
        original,
        comparison,
        channel: output.channel.clone(),
        unit: output.unit,
        window,
    })
}

// Check both the authored address and the effective edit in every expanded
// instance. A variable may feed the reference, a clock or another controller.
pub fn draft(
    source: &Document,
    path: &ControlLoop,
    edit: Comparison<'_>,
) -> Result<Document, Error> {
    let (draft, block) = apply_comparison(source, path, &edit)?;
    check_comparison(
        &AnalysisView::new(source)?,
        &AnalysisView::new(&draft)?,
        path,
        block,
    )?;
    Ok(draft)
}

fn apply_comparison<'a>(
    source: &Document,
    path: &'a ControlLoop,
    edit: &Comparison<'_>,
) -> Result<(Document, &'a Compensator), Error> {
    let block = path
        .compensators
        .iter()
        .find(|c| c.id == edit.block)
        .ok_or_else(|| {
            refusal(
                edit.block,
                "unknownCompensator",
                "Not a compensator on this loop",
            )
        })?;
    for op in edit.ops {
        let address = match op {
            Operation::SetVariable { name, .. } => variables::variable_path(name),
            Operation::SetParameter { id, key, .. } => variables::parameter_path(id, key),
            _ => {
                return Err(refusal(
                    edit.block,
                    "compensatorEdit",
                    "Expected a compensator value edit",
                ));
            }
        };
        if !block.targets.iter().any(|t| {
            t.definition.as_deref() == edit.definition
                && (t.path == address
                    || t.path
                        .strip_prefix(&address)
                        .is_some_and(|suffix| suffix.starts_with('/')))
        }) {
            return Err(refusal(
                edit.block,
                "compensatorValue",
                format!("Not an editable value: {address}"),
            ));
        }
    }
    Ok((
        apply_in(source, &source.revision(), edit.ops, edit.definition)?.document,
        block,
    ))
}

fn check_comparison(
    old: &AnalysisView<'_>,
    new: &AnalysisView<'_>,
    path: &ControlLoop,
    block: &Compensator,
) -> Result<(), Error> {
    let a = old.numeric().circuit();
    let b = new.numeric().circuit();
    for (id, part) in &a.parts {
        let changed = &b.parts[id];
        if id != &block.id {
            if part != changed || a.math_programs.get(id) != b.math_programs.get(id) {
                return Err(refusal(
                    id,
                    "comparisonPart",
                    "Comparison changes another part",
                ));
            }
        } else {
            for key in [
                "sampleClock",
                "min",
                "max",
                "initialIntegral",
                "initialState",
            ] {
                if part.parameters.get(key) != changed.parameters.get(key) {
                    return Err(refusal(
                        id,
                        "comparisonState",
                        "Comparison changes clock, limits or initial state",
                    ));
                }
            }
        }
    }
    let before = integration_step(old.numeric())?.applied_s;
    let after = integration_step(new.numeric())?.applied_s;
    if !same_clock_time(before, after) {
        return Err(refusal(
            "timeStep_s",
            "comparisonTimeStep",
            format!("Comparison changes the applied time step from {before} s to {after} s"),
        ));
    }
    if a.parts[&block.id].kind() == PartKind::Gain {
        let updated = super::candidates_for(&super::Network::new(new)?, None)?;
        if !updated.loops.iter().any(|l| {
            l.sum == path.sum
                && l.outputs
                    .iter()
                    .zip(&path.outputs)
                    .all(|(x, y)| x.per_reference == y.per_reference)
        }) {
            return Err(refusal(
                &block.id,
                "comparisonTarget",
                "Comparison changes the DC target",
            ));
        }
    }
    Ok(())
}

pub(super) fn hold_step(part: &mut Part, value: f64) {
    // Keep the clock, including inheritance by downstream control blocks.
    part.parameters.insert("stepTime_s".into(), 0.0.into());
    part.parameters.insert("before".into(), value.into());
    part.parameters.insert("after".into(), value.into());
}

fn copy(
    view: &AnalysisView<'_>,
    path: &ControlLoop,
    stimulus: &Stimulus,
    request: &Request<'_>,
    output: &Output,
    window: StepWindow,
) -> Result<Document, Error> {
    let mut doc = view.origins.source.clone();
    let simulation = &mut doc.0.simulation;
    simulation.stop_time_s = window.end_s;
    simulation.output_start_s = None;
    simulation.output_step_s = None;
    let reference = &view.numeric().0.parts[&path.reference];
    if reference.kind() == PartKind::Ramp
        && window.step_s
            < number(reference, "startTime_s")
                + number(reference, "finalValue") / number(reference, "slope_per_s")
    {
        return Err(refusal(
            &path.reference,
            "rampTime",
            "Load step precedes end of startup ramp",
        ));
    }
    let origins = &view.origins;
    if !output.recorded {
        origins.part_mut(&mut doc.0, &path.sensor).record.output = true;
    }
    if stimulus.kind == Kind::Resistance
        && let Some(value) = path.held_reference
    {
        hold_step(origins.part_mut(&mut doc.0, &path.reference), value);
    }
    let target = match &stimulus.change {
        Change::Replace { source, .. } => source,
        Change::Resistor => &stimulus.id,
    };
    origins.locate(target).edit(&mut doc.0, |sheet, id| {
        insert(sheet, id, stimulus, request, window.step_s);
        Ok(())
    })?;
    doc.refresh_projection()?;
    doc.numeric().0.validate()?;
    let flat = doc.flatten()?;
    validate_step_copy(flat.numeric())?;
    Ok(doc)
}

fn insert(circuit: &mut Circuit, id: &str, stimulus: &Stimulus, request: &Request<'_>, time: f64) {
    let part = circuit.parts.get_mut(id).unwrap();
    let step = Part {
        kind: PartKind::Step.into(),
        parameters: [
            ("stepTime_s".into(), time.into()),
            (
                "before".into(),
                request.before.unwrap_or(stimulus.before).into(),
            ),
            ("after".into(), request.after.into()),
        ]
        .into(),
        record: Default::default(),
        definition: None,
        state: None,
        show_name: None,
        show_value: None,
        block: None,
        clock_inputs: Default::default(),
    };
    let pin = match &stimulus.change {
        Change::Replace { soc: None, .. } => {
            part.change_kind(PartKind::Step);
            part.parameters.retain(|key, _| key == "sampleClock");
            part.parameters.extend(step.parameters);
            return;
        }
        Change::Replace { soc: Some(pwm), .. } => {
            // An ISR cannot read a step directly. Keep the command on the
            // same ZERO event as the original feedback's ADC sample.
            part.change_kind(PartKind::Sampler);
            part.parameters = [("soc".into(), json!({"mode":"pwmSoc","pwm":pwm}))].into();
            "in"
        }
        Change::Resistor => {
            part.change_kind(PartKind::VariableResistor);
            part.parameters.clear();
            "r"
        }
    };
    let fresh = (1..)
        .map(|i| format!("Step{i}"))
        .find(|name| !circuit.parts.contains_key(name) && !circuit.nets.contains_key(name))
        .unwrap();
    circuit.nets.insert(
        fresh.clone(),
        vec![format!("{fresh}.out"), format!("{id}.{pin}")],
    );
    circuit.parts.insert(fresh, step);
}
