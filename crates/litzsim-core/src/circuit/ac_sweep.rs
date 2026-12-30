//! Sweep recording, operating point, adaptive measurement and saved responses.
pub mod adaptive;
pub mod measurement;
pub mod tuning;
use super::facts::AnalysisView;
use super::{Document, Error, part_catalog};
use crate::circuit::{PartKind, slot_number};
use crate::solver::{
    Warning,
    ac::{Segment, Stream},
    load_levels, validate_sweep_channels,
};
use crate::waves::{Channel, FourierWeights, Waveform};
use std::collections::{BTreeMap, BTreeSet};

pub struct Limit {
    pub block_id: String,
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
    recording_for(source, id, channels, None)
}

pub fn recording_for(
    source: &Document,
    id: &str,
    channels: &[String; 2],
    selection: Option<&super::step::ac_target::Selection>,
) -> Result<(Document, Vec<Limit>), Error> {
    let view = AnalysisView::new(source)?;
    let numeric = view.numeric();
    let parts = &numeric.circuit().parts;
    let nets = numeric.circuit().connections();
    // Number parts in limit order. Recording includes probes as receivers.
    let indices: BTreeMap<_, _> = parts.keys().map(String::as_str).zip(0..).collect();
    let &start = indices
        .get(id)
        .ok_or_else(|| Error::invalid(id, "Missing block"))?;
    let mut inputs = vec![Vec::new(); parts.len()];
    for (output, flow) in nets.driven_signals(numeric.circuit()) {
        let source = indices[output.rsplit_once('.').unwrap().0];
        for pin in flow.inputs.iter().chain(&flow.probes) {
            let input = indices[pin.rsplit_once('.').unwrap().0];
            inputs[input].push(source);
        }
    }
    let path = super::signal_path(start, &inputs, Vec::as_slice);

    let mut limits = Vec::new();
    let mut record = BTreeSet::from([id]);
    let mut additional = BTreeSet::from([Channel::part_name(id, "in")]);
    let mut limit = |(name, pin), min, max| {
        record.insert(name);
        let channel = Channel::part_name(name, pin);
        if !parts[name].record.output {
            additional.insert(channel.clone());
        }
        limits.push(Limit {
            block_id: name.into(),
            channel,
            min,
            max,
        });
    };
    for ((name, part), included) in parts.iter().zip(path) {
        if !included {
            continue;
        }
        let name = name.as_str();
        let value = |key: &str| slot_number(&part.parameters[key]).unwrap();
        let driver = |pin: &str| nets.driver(&format!("{name}.{pin}"))?.rsplit_once('.');
        use PartKind::*;
        match part.kind() {
            Integrator if part.parameters["limitMode"] == "wrap" => {}
            Pi | Limiter | Integrator => limit((name, "out"), value("min"), value("max")),
            DutyPwm | DigitalPwm => {
                if let Some(driver) = driver("duty") {
                    limit(driver, 0., 1.);
                }
            }
            PhaseShiftPwm => {
                if let Some(driver) = driver("frequency") {
                    limit(driver, value("minFrequency_Hz"), value("maxFrequency_Hz"));
                }
            }
            Comparator => {
                for (a, b) in [("plus", "minus"), ("minus", "plus")] {
                    if let (Some((carrier, _)), Some(driver)) = (driver(a), driver(b))
                        && parts[carrier].kind() == Carrier
                    {
                        let p = &parts[carrier].parameters;
                        let center = p["offset"].as_f64().unwrap();
                        let half = p["amplitude_pp"].as_f64().unwrap() / 2.;
                        limit(driver, center - half, center + half);
                    }
                }
            }
            DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
            | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
            | Pwm | Carrier | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor
            | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta
            | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | MathFunction
            | TransferFunction | AcInjection | Not | And | Or | Xor | Sin | Cos | Port
            | InputPort | OutputPort | Subcircuit => {}
        }
    }
    if !parts[id].record.output {
        additional.insert(Channel::part_name(id, "out"));
    }
    validate_sweep_channels(numeric, &nets, additional)?;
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
        let part = view.origins.part_mut(circuit, name);
        match quantity {
            "voltage" => part.record.voltage = true,
            "current" => part.record.current = true,
            "output" => part.record.output = true,
            _ => unreachable!(),
        }
    };
    for (name, part) in parts {
        match part.kind() {
            PartKind::Capacitor => enable(name, "voltage"),
            PartKind::Inductor => enable(name, "current"),
            _ => {}
        }
    }
    for name in record {
        enable(name, "output");
    }
    let measurements = part_catalog::recorded_measurements(numeric.circuit());
    for channel in channels
        .iter()
        .chain(selection.into_iter().flat_map(|s| s.signals.keys()))
    {
        if let Some(m) = measurements.get(channel) {
            let part = &parts[&m.part_path];
            // Always-recorded meters and probes have no recording switch.
            if !part.record.is_off() {
                enable(&m.part_path, m.measurement.quantity);
            }
        }
    }
    if let Some(selection) = selection {
        // Catalog pins are original terminals, including the virtual before/after
        // pair. The injection block itself supplies those two channels.
        for signal in selection.signals.values() {
            let quantity = match signal.kind {
                "before" | "after" => continue,
                "voltage" => "voltage",
                "current" => "current",
                _ => "output",
            };
            if !signal.recorded {
                enable(signal.pin.rsplit_once('.').unwrap().0, quantity);
            }
        }
    }
    doc.refresh_projection()?;
    if selection.is_some() {
        validate_recorded_channels(&doc, id)?;
    }
    Ok((doc, limits))
}

// Check the union of recorded outputs after enabling a definition shared by
// several instances. INJ.in is virtual and is not listed as a recorded output.
fn validate_recorded_channels(doc: &Document, id: &str) -> Result<(), Error> {
    let flat = doc.flatten()?;
    let numeric = flat.numeric();
    validate_sweep_channels(
        numeric,
        &numeric.circuit().connections(),
        [Channel::part_name(id, "in")].into(),
    )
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

// Compare linear magnitudes by ratio. Allow 16 f64 rounding steps for
// scaling, projecting and reconstructing the compensator, then converting
// back to dB. Only the zero-crossing test uses this tolerance.
fn gain_offset(db: f64) -> f64 {
    let tolerance_db = 20. * (16. * f64::EPSILON).ln_1p() / std::f64::consts::LN_10;
    if db.abs() <= tolerance_db { 0. } else { db }
}

// A verification tone must stay on the same turn as its grid bracket.
fn phase_near(phase: f64, anchor: f64) -> f64 {
    phase + 360. * ((anchor - phase) / 360.).round()
}

fn loop_phase(phase: f64, previous: Option<f64>) -> f64 {
    match previous {
        Some(anchor) => phase_near(phase, anchor),
        // Start each continuous loop trace on (-270, 90]. This includes
        // both a small phase lead and a delayed double integrator.
        None => phase - 360. * ((phase - 90.) / 360.).ceil(),
    }
}

fn phase_margin(phase: f64) -> f64 {
    phase + 180.
}

// Adjacent unwrapped samples span at most half a turn. At most one
// negative-real-axis crossing can therefore lie in their bracket.
fn phase_level(a: f64, b: f64) -> f64 {
    phase_near(-180., a.midpoint(b))
}

/// Transfer ratios keep the first measured phase. Loop margins use the
/// continuous phase and restart after every gap.
pub fn response(points: impl IntoIterator<Item = Option<Point>>, loop_gain: bool) -> Response {
    let mut phases = Vec::new();
    let mut gain_crossings = Vec::new();
    let mut phase_crossings = Vec::new();
    let mut previous: Option<Point> = None;
    for point in points {
        let Some(mut b) = point else {
            previous = None;
            phases.push(None);
            continue;
        };
        let anchor = previous.map(|p| p.phase_deg);
        b.phase_deg = if loop_gain {
            loop_phase(b.phase_deg, anchor)
        } else {
            phase_near(b.phase_deg, anchor.unwrap_or(b.phase_deg))
        };
        let a = previous.unwrap_or(b);
        phases.push(Some(b.phase_deg));
        if let Some(mut hit) = crossing(a, b, gain_offset(a.gain_db), gain_offset(b.gain_db)) {
            hit.gain_db = 0.;
            gain_crossings.push(hit);
        }
        if loop_gain
            && let level = phase_level(a.phase_deg, b.phase_deg)
            && let Some(mut hit) = crossing(a, b, a.phase_deg - level, b.phase_deg - level)
        {
            hit.phase_deg = level;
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
        phase_margin: gain
            .filter(|_| loop_gain)
            .map(|c| phase_margin(c.phase_deg)),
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
