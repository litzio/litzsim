//! Recording settings for independent AC sweep runs. Keep the source and
//! the solver untouched, including the injection block's normal pass-through.
use super::{
    DIGITAL_PWM_KIND, Document, Error, Operation, PHASE_SHIFT_PWM_KIND, RecordQuantity, apply,
    apply_in,
};
use crate::waves::Channel;
use std::collections::{BTreeMap, BTreeSet};

pub struct Limit {
    pub channel: String,
    pub min: f64,
    pub max: f64,
}

/// Enable the pass-through output for the operating point and the command
/// channels used to detect saturation, including those inside definitions.
pub fn recording(source: &Document, id: &str) -> Result<(Document, Vec<Limit>), Error> {
    let flat = source.flatten()?;
    let numeric = flat.numeric();
    let parts = &numeric.circuit().parts;
    let inspect = numeric.inspect();
    let mut drivers = BTreeMap::new();
    let mut consumers = BTreeMap::<_, Vec<_>>::new();
    let mut upstream = BTreeMap::<_, Vec<_>>::new();
    for flow in inspect.signal_flow() {
        let output = flow.from.rsplit_once('.').unwrap();
        for pin in flow.to {
            let input = pin.rsplit_once('.').unwrap();
            drivers.insert(input, output);
            upstream.entry(input.0).or_default().push(output.0);
            consumers.entry(output.0).or_default().push(input.0);
        }
    }
    // Follow fan-out only downstream of the injection. Include upstream
    // limits (e.g. PI -> injection -> PWM) without following sibling paths.
    let mut path = BTreeSet::new();
    let mut pending = vec![id];
    while let Some(name) = pending.pop() {
        if path.insert(name)
            && let Some(next) = consumers.get(name)
        {
            pending.extend(next);
        }
    }
    pending.extend(&path);
    while let Some(name) = pending.pop() {
        if let Some(inputs) = upstream.get(name) {
            pending.extend(inputs.iter().copied().filter(|input| path.insert(input)));
        }
    }

    let mut limits = Vec::new();
    let mut record = BTreeSet::from([id]);
    let mut limit = |(name, pin), min, max| {
        record.insert(name);
        limits.push(Limit {
            channel: Channel::part_name(name, pin),
            min,
            max,
        });
    };
    for name in path {
        let part = parts
            .get(name)
            .ok_or_else(|| Error::invalid(name, "Missing block"))?;
        let value = |key: &str| part.parameters[key].as_f64().unwrap();
        match part.kind.as_str() {
            "pi" | "limiter" | "integrator" => limit((name, "out"), value("min"), value("max")),
            "dutyPwm" | DIGITAL_PWM_KIND => {
                if let Some(&driver) = drivers.get(&(name, "duty")) {
                    limit(driver, 0., 1.);
                }
            }
            PHASE_SHIFT_PWM_KIND => {
                if let Some(&driver) = drivers.get(&(name, "frequency")) {
                    limit(driver, value("minFrequency_Hz"), value("maxFrequency_Hz"));
                }
            }
            "comparator" => {
                for (a, b) in [("plus", "minus"), ("minus", "plus")] {
                    if let (Some(&(carrier, _)), Some(&driver)) =
                        (drivers.get(&(name, a)), drivers.get(&(name, b)))
                        && parts[carrier].kind == "carrier"
                    {
                        let p = &parts[carrier].parameters;
                        let center = p["offset"].as_f64().unwrap();
                        let half = p["amplitude_pp"].as_f64().unwrap() / 2.;
                        limit(driver, center - half, center + half);
                    }
                }
            }
            _ => {}
        }
    }
    let instances = source.instance_info();
    let mut scopes = BTreeMap::<_, Vec<_>>::new();
    for name in record {
        if parts[name].record.output {
            continue;
        }
        let (scope, local) = match name.rsplit_once('/') {
            Some((instance, local)) => (Some(instances[instance].definition), local),
            None => (None, name),
        };
        scopes
            .entry(scope)
            .or_default()
            .push(Operation::SetRecording {
                id: local.into(),
                quantity: RecordQuantity::Output,
                enabled: true,
            });
    }
    let mut doc = source.clone();
    for (scope, ops) in scopes {
        doc = apply_in(&doc, &doc.revision(), &ops, scope)?.document;
    }
    Ok((doc, limits))
}

/// Preserve the recording cadence and add guard samples
/// for interpolation at both ends, including off-grid window boundaries.
pub fn window(source: &Document, from: f64, to: f64) -> Result<Document, Error> {
    let simulation = &source.circuit().simulation;
    let step = simulation.time_step_s;
    let guard = simulation.output_step_s.unwrap_or(step);
    let setting = |key: &str, value: f64| Operation::SetSimulation {
        key: key.into(),
        value: value.into(),
    };
    let ops = [
        // Each operation validates the intermediate simulation interval.
        setting("outputStart_s", 0.),
        setting("stopTime_s", ((to / step).ceil() + 1.) * step),
        setting("outputStart_s", (from - 2. * guard).max(0.)),
    ];
    Ok(apply(source, &source.revision(), &ops)?.document)
}
