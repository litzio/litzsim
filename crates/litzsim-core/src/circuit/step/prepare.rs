use super::{Change, ControlLoop, Kind, Output, Stimulus, align, candidates, number};
use crate::circuit::{Circuit, Document, Error, Operation, Part, apply_in, variables};
use crate::waves::StepWindow;
use serde_json::json;

pub struct Request<'a> {
    pub sum: &'a str,
    pub kind: Kind,
    pub id: &'a str,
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
    let choices = candidates(source)?;
    let path = choices
        .loops
        .iter()
        .find(|l| l.sum == request.sum)
        .ok_or_else(|| Error::invalid(request.sum, "Unknown DC loop"))?;
    let stimulus = path
        .stimuli
        .iter()
        .find(|s| s.id == request.id && s.kind == request.kind)
        .ok_or_else(|| Error::invalid(request.id, "Unsupported step on this loop"))?;
    let output = path
        .outputs
        .iter()
        .find(|o| o.channel == request.channel)
        .ok_or_else(|| Error::invalid(request.channel, "Unknown feedback channel"))?;
    let period_s = choices.period_s;
    let step_s = align(request.start_s, period_s)?;
    let end_s = step_s + align(request.duration_s, period_s)?;
    let before = output.before;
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
    if ![request.after, before, after, band, end_s]
        .iter()
        .all(|v| v.is_finite())
        || request.after == stimulus.before
        || band <= 0.
        || (stimulus.kind == Kind::Resistance && request.after <= 0.)
    {
        return Err(Error::invalid(
            request.id,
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
    let make = |doc: &Document| copy(doc, path, stimulus, request.after, output, window);
    let original = make(source)?;
    let comparison = comparison
        .map(|edit| make(&draft(source, path, edit)?))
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
    let block = path
        .compensators
        .iter()
        .find(|c| c.id == edit.block)
        .ok_or_else(|| Error::invalid(edit.block, "Not a compensator on this loop"))?;
    for op in edit.ops {
        let address = match op {
            Operation::SetVariable { name, .. } => variables::variable_path(name),
            Operation::SetParameter { id, key, .. } => variables::parameter_path(id, key),
            _ => {
                return Err(Error::invalid(
                    edit.block,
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
            return Err(Error::invalid(
                edit.block,
                format!("Not an editable value: {address}"),
            ));
        }
    }
    let draft = apply_in(source, &source.revision(), edit.ops, edit.definition)?.document;
    let old = source.flatten()?;
    let new = draft.flatten()?;
    let a = old.numeric().circuit();
    let b = new.numeric().circuit();
    for (id, part) in &a.parts {
        let changed = &b.parts[id];
        if id != edit.block {
            if part != changed || a.math_programs.get(id) != b.math_programs.get(id) {
                return Err(Error::invalid(id, "Comparison changes another part"));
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
                    return Err(Error::invalid(
                        id,
                        "Comparison changes clock, limits or initial state",
                    ));
                }
            }
        }
    }
    if block.kind == "gain" {
        let updated = candidates(&draft)?;
        if !updated.loops.iter().any(|l| {
            l.sum == path.sum
                && l.outputs
                    .iter()
                    .zip(&path.outputs)
                    .all(|(x, y)| x.per_reference == y.per_reference)
        }) {
            return Err(Error::invalid(
                edit.block,
                "Comparison changes the DC target",
            ));
        }
    }
    Ok(draft)
}

fn copy(
    source: &Document,
    path: &ControlLoop,
    stimulus: &Stimulus,
    after: f64,
    output: &Output,
    window: StepWindow,
) -> Result<Document, Error> {
    let mut doc = source.clone();
    let simulation = &mut doc.0.simulation;
    simulation.stop_time_s = window.end_s;
    simulation.output_start_s = None;
    simulation.output_step_s = None;
    let flat = source.flatten()?;
    let reference = &flat.numeric().0.parts[&path.reference];
    if reference.kind == "ramp"
        && window.step_s
            < number(reference, "startTime_s")
                + number(reference, "finalValue") / number(reference, "slope_per_s")
    {
        return Err(Error::invalid(
            &path.reference,
            "Load step precedes end of startup ramp",
        ));
    }
    let instances = source.instance_info();
    if !output.recorded {
        let sensor = match path.sensor.rsplit_once('/') {
            Some((scope, id)) => doc
                .0
                .subcircuits
                .get_mut(instances[scope].definition)
                .unwrap()
                .parts
                .get_mut(id),
            None => doc.0.parts.get_mut(&path.sensor),
        };
        sensor.unwrap().record.output = true;
    }
    let target = match &stimulus.change {
        Change::Replace { source, .. } => source,
        Change::Resistor => &stimulus.id,
    };
    if let Some((scope, id)) = target.rsplit_once('/') {
        let name = instances[scope].definition;
        let mut body = doc.0.body(name)?;
        insert(&mut body, id, stimulus, after, window.step_s);
        doc.0.store_body(name, body);
    } else {
        insert(&mut doc.0, target, stimulus, after, window.step_s);
    }
    doc.refresh_projection()?;
    doc.numeric().0.validate()?;
    let flat = doc.flatten()?;
    crate::solver::integration_step(&flat)?;
    crate::solver::validate_sweep_channels(flat.numeric(), Default::default())?;
    Ok(doc)
}

fn insert(circuit: &mut Circuit, id: &str, stimulus: &Stimulus, after: f64, time: f64) {
    let part = circuit.parts.get_mut(id).unwrap();
    let step = Part {
        kind: "step".into(),
        parameters: [
            ("stepTime_s".into(), time.into()),
            ("before".into(), stimulus.before.into()),
            ("after".into(), after.into()),
        ]
        .into(),
        record: Default::default(),
        definition: None,
        state: None,
        show_name: None,
        block: None,
    };
    let pin = match &stimulus.change {
        Change::Replace { soc: None, .. } => {
            part.kind = step.kind;
            part.parameters.retain(|key, _| key == "sampleClock");
            part.parameters.extend(step.parameters);
            return;
        }
        Change::Replace { soc: Some(pwm), .. } => {
            // An ISR cannot read a step directly. Keep the command on the
            // same ZERO event as the original feedback's ADC sample.
            part.kind = "sampler".into();
            part.parameters = [("soc".into(), json!({"mode":"pwmSoc","pwm":pwm}))].into();
            "in"
        }
        Change::Resistor => {
            part.kind = "variableResistor".into();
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
