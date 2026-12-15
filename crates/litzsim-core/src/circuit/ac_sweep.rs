//! Recording settings for independent AC sweep runs. Keep the source and
//! the solver untouched, including the injection block's normal pass-through.
pub mod tuning;
use super::{DIGITAL_PWM_KIND, Document, Error, PHASE_SHIFT_PWM_KIND, part_catalog};
use crate::waves::Channel;
use std::collections::{BTreeMap, BTreeSet};

pub struct Limit {
    pub channel: String,
    pub min: f64,
    pub max: f64,
}

/// Enable the pass-through output for the operating point and the command
/// channels used to detect saturation, including those inside definitions.
pub fn recording(
    source: &Document,
    id: &str,
    channels: &[String; 2],
) -> Result<(Document, Vec<Limit>), Error> {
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
    let mut additional = BTreeSet::from([Channel::part_name(id, "in")]);
    let mut limit = |(name, pin), min, max| {
        record.insert(name);
        let channel = Channel::part_name(name, pin);
        if !parts[name].record.output {
            additional.insert(channel.clone());
        }
        limits.push(Limit { channel, min, max });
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
    if !parts[id].record.output {
        additional.insert(Channel::part_name(id, "out"));
    }
    crate::solver::validate_sweep_channels(numeric, additional)?;
    let instances = source.instance_info();
    let mut doc = source.clone();
    let circuit = &mut doc.0;
    for part in circuit.parts.values_mut().chain(
        circuit
            .subcircuits
            .values_mut()
            .flat_map(|def| def.parts.values_mut()),
    ) {
        part.record = Default::default();
    }
    // Several instances can share one definition. Enable their union here
    // and select individual channels at the waveform writer.
    let mut enable = |name: &str, quantity: &str| {
        let part = match name.rsplit_once('/') {
            Some((instance, local)) => circuit
                .subcircuits
                .get_mut(instances[instance].definition)
                .unwrap()
                .parts
                .get_mut(local)
                .unwrap(),
            None => circuit.parts.get_mut(name).unwrap(),
        };
        match quantity {
            "voltage" => part.record.voltage = true,
            "current" => part.record.current = true,
            "output" => part.record.output = true,
            _ => unreachable!(),
        }
    };
    for name in record {
        enable(name, "output");
    }
    let measurements = part_catalog::recorded_measurements(numeric.circuit());
    for channel in channels {
        if let Some(m) = measurements.get(channel) {
            let part = &parts[&m.part_path];
            // Always-recorded meters and probes have no recording switch.
            if !part.record.is_off() {
                enable(&m.part_path, m.measurement.quantity);
            }
        }
    }
    doc.refresh_projection()?;
    Ok((doc, limits))
}

/// Keep every solver step and switching edge, independent of the file's
/// recording stride. Include guard samples for off-grid window boundaries.
pub fn window(source: &Document, from: f64, to: f64) -> Result<Document, Error> {
    let mut candidate = source.clone();
    let simulation = &mut candidate.0.simulation;
    let step = simulation.time_step_s;
    simulation.output_step_s = None;
    simulation.output_start_s = Some((from - 2. * step).max(0.));
    simulation.stop_time_s = ((to / step).ceil() + 1.) * step;
    simulation.validate()?;
    candidate.refresh_projection()?;
    Ok(candidate)
}

/// One completed point. A missing point separates independent phase traces.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub hz: f64,
    pub gain_db: f64,
    pub phase_deg: f64,
    pub warned: bool,
}

#[derive(serde::Serialize)]
pub struct Crossing {
    #[serde(rename = "frequency_Hz")]
    pub hz: f64,
    #[serde(rename = "gain_dB")]
    pub gain_db: f64,
    pub phase_deg: f64,
    #[serde(rename = "bracket_Hz")]
    pub bracket: [f64; 2],
    pub warned: [bool; 2],
}

#[derive(serde::Serialize)]
pub struct Margins {
    #[serde(rename = "gainCrossover_Hz")]
    pub gain_crossover: Option<f64>,
    #[serde(rename = "phaseCrossover_Hz")]
    pub phase_crossover: Option<f64>,
    #[serde(rename = "phaseMargin_deg")]
    pub phase_margin: Option<f64>,
    #[serde(rename = "gainMargin_dB")]
    pub gain_margin: Option<f64>,
    #[serde(rename = "phaseMarginStatus")]
    pub phase_status: &'static str,
    #[serde(rename = "gainMarginStatus")]
    pub gain_status: &'static str,
    /// At least one selected crossing has a warning on either endpoint.
    pub warned: bool,
}

pub struct Response {
    pub phases: Vec<Option<f64>>,
    pub gain_crossings: Vec<Crossing>,
    pub phase_crossings: Vec<Crossing>,
    pub summary: Margins,
}

/// Interpolate in log frequency. Count an exact hit (or plateau) just once,
/// at its first sample. A hit at the start of a trace needs no other sample.
fn crossing(a: Point, b: Point, x: f64, y: f64) -> Option<Crossing> {
    let t = if y == 0. && (x != 0. || a.hz == b.hz) {
        1.
    } else if x * y < 0. {
        x / (x - y)
    } else {
        return None;
    };
    let lerp = |left: f64, right: f64| left + t * (right - left);
    Some(Crossing {
        hz: if t == 1. {
            b.hz
        } else {
            lerp(a.hz.ln(), b.hz.ln()).exp()
        },
        gain_db: lerp(a.gain_db, b.gain_db),
        phase_deg: lerp(a.phase_deg, b.phase_deg),
        bracket: [a.hz, b.hz],
        warned: [a.warned, b.warned],
    })
}

/// Each contiguous segment starts on the measured (-180, 180] branch.
pub fn response(points: impl IntoIterator<Item = Option<Point>>, loop_gain: bool) -> Response {
    let mut phases = Vec::new();
    let mut gain_crossings = Vec::new();
    let mut phase_crossings = Vec::new();
    let mut previous = None;
    for point in points {
        let Some(mut b) = point else {
            previous = None;
            phases.push(None);
            continue;
        };
        let a = previous.unwrap_or(b);
        b.phase_deg += 360. * ((a.phase_deg - b.phase_deg) / 360.).round();
        phases.push(Some(b.phase_deg));
        if let Some(mut hit) = crossing(a, b, a.gain_db, b.gain_db) {
            hit.gain_db = 0.;
            gain_crossings.push(hit);
        }
        if loop_gain && let Some(mut hit) = crossing(a, b, a.phase_deg + 180., b.phase_deg + 180.) {
            hit.phase_deg = -180.;
            phase_crossings.push(hit);
        }
        previous = Some(b);
    }
    // The two signed minima can occur at unrelated frequencies. A transfer
    // ratio has no phase margin, so keep its first 0 dB crossing.
    let gain = if loop_gain {
        gain_crossings
            .iter()
            .min_by(|a, b| a.phase_deg.total_cmp(&b.phase_deg))
    } else {
        gain_crossings.first()
    };
    let phase = phase_crossings
        .iter()
        .min_by(|a, b| (-a.gain_db).total_cmp(&-b.gain_db));
    let status = |found| {
        if !loop_gain {
            "notApplicable"
        } else if found {
            "available"
        } else {
            "none"
        }
    };
    let summary = Margins {
        gain_crossover: gain.map(|c| c.hz),
        phase_crossover: phase.map(|c| c.hz),
        phase_margin: gain.filter(|_| loop_gain).map(|c| 180. + c.phase_deg),
        gain_margin: phase.map(|c| -c.gain_db),
        phase_status: status(gain.is_some()),
        gain_status: status(phase.is_some()),
        warned: gain
            .into_iter()
            .chain(phase)
            .any(|c| c.warned.contains(&true)),
    };
    Response {
        phases,
        gain_crossings,
        phase_crossings,
        summary,
    }
}
