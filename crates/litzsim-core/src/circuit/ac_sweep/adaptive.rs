//! A single operating point feeds both coherent bands and the individual
//! verification tones. The caller owns publication, persistence and stopping.
mod crossings;
mod grid;
mod point;
mod spectrum;
mod startup;
mod trial;
use super::{
    Channel, FourierWeights, Limit, Segment, Stream, Warning, Waveform, load_levels, recording_for,
};
use crate::circuit::{
    Document, Error, Interval, PartKind,
    step::ac_target::{Prepared, Response, Selection},
};
pub use grid::{Band, bands};
pub use point::{Reading, Sample};
use serde::Serialize;
use serde_json::{Value, json};
pub use spectrum::Spectrum;
pub use startup::{Operating, fix_load, load_candidates};
mod saved;
pub use saved::{metadata, select};
use startup::{Start, Watch};

type Stop<'a> = dyn Fn() -> bool + Sync + 'a;

pub struct Settings {
    pub from: f64,
    pub to: f64,
    pub points: usize,
    pub peak: Option<f64>,
    pub jobs: usize,
    pub measure_periodic: bool,
}

pub enum Event<'a> {
    Startup {
        time: f64,
        channel: &'a str,
        unit: &'a str,
        samples: &'a [[f64; 2]],
    },
    Operating(&'a ResultSet),
    High(&'a ResultSet),
    Curve(&'a ResultSet),
    Crossings(&'a ResultSet),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultSet {
    pub operating: Operating,
    pub base_peak: Option<f64>,
    pub reasons: Vec<&'static str>,
    pub limits: Vec<Value>,
    pub rows: Vec<Sample>,
    pub extra: Vec<Sample>,
    pub crossings: Vec<Value>,
    pub summary: Value,
    pub remaining: Option<usize>,
}

use super::tuning::feedback::Site;
struct Plan<'a> {
    feedback: Option<Site>,
    edge_rows: bool,
    selection: &'a Selection,
    reference: f64,
    bands: Vec<Band>,
    cap: f64,
    peak: Option<f64>,
    step: f64,
    dt: f64,
    jobs: usize,
}

fn unavailable() -> Error {
    Error::new(
        "responseUnavailable",
        "AC observation does not cover the requested channels and window",
    )
}
fn check(stop: &Stop) -> Result<(), Error> {
    if stop() {
        Err(Error::new("simulationCanceled", "AC sweep canceled"))
    } else {
        Ok(())
    }
}

pub fn pending_summary(loop_gain: bool) -> Value {
    crossings::summary(
        &[],
        if loop_gain {
            "unchecked"
        } else {
            "notApplicable"
        },
    )
}

pub fn grid_for(p: &Prepared, s: &Settings) -> Result<Vec<Band>, Error> {
    let step = p.sweep.numeric().circuit().simulation.time_step()?;
    let dt = step * (1e-7 / step).round_ties_even().max(1.);
    bands(s.from, s.to, s.points, p.reference_hz, dt)
}

pub fn measure(
    prepared: &Prepared,
    settings: &Settings,
    stop: &Stop,
    mut notify: impl FnMut(Event),
) -> Result<ResultSet, Error> {
    check(stop)?;
    for (bad, field) in [
        (settings.jobs == 0, "jobs"),
        (
            settings.peak.is_some_and(|p| !p.is_finite() || p <= 0.),
            "peak",
        ),
    ] {
        if bad {
            let mut e = Error::new("invalidRequest", "Expected a positive finite sweep setting");
            e.path = Some(format!("/settings/{field}"));
            return Err(e);
        }
    }
    let s = &prepared.selection;
    let channels = [s.selected.reference.clone(), s.selected.output.clone()];
    let (mut doc, limits) = recording_for(&prepared.sweep, &s.injection, &channels, Some(s))?;
    let step = doc.numeric().circuit().simulation.time_step()?;
    let dt = step * (1e-7 / step).round_ties_even().max(1.);
    let reference = prepared.reference_hz;
    let bands = bands(settings.from, settings.to, settings.points, reference, dt)?;
    let cap = doc.stop_time_s().max(0.060);
    let longest = bands.iter().map(|b| b.window_s).fold(0.04, f64::max);
    let sim = &mut doc.0.simulation;
    sim.output_start_s = None;
    // A phase edge can move less than one observation tick. Keep both
    // sides of these switching events instead of quantizing pulse width.
    let edge_rows = s.signals.values().any(|x| {
        x.sample_at
            .as_deref()
            .and_then(|pin| pin.rsplit_once('.'))
            .is_some_and(|(_, input)| crate::circuit::phase_shift::PHASES.contains(&input))
    });
    sim.output_step_s = (!edge_rows).then_some(Interval::Seconds(dt));
    // Include the final complete pair even when its end exceeds the retry budget.
    sim.stop_time_s = cap + 0.25 + 8. * longest;
    doc.refresh_projection()?;
    let flat = doc.flatten()?;
    let doc = flat.numeric();
    let feedback = if s.responses.iter().any(|p| p.loop_gain)
        && !s.signals.values().any(|x| x.sample_at.is_some())
    {
        super::tuning::candidates(&prepared.sweep, &s.injection)
            .ok()
            .and_then(|v| v.feedback)
    } else {
        None
    };
    let plan = Plan {
        feedback,
        edge_rows,
        selection: s,
        reference,
        bands,
        cap,
        peak: settings.peak,
        dt,
        step,
        jobs: settings.jobs,
    };
    let (mut start, watch) = startup::warm(doc, &plan, &limits, stop, &mut notify)?;
    let period = start.operating.period_s;
    let blocked = start
        .reasons
        .iter()
        .any(|x| *x != "periodic" || !settings.measure_periodic);
    let mut out = ResultSet {
        operating: std::mem::take(&mut start.operating),
        base_peak: start.peak,
        reasons: start.reasons.clone(),
        limits: std::mem::take(&mut start.limits),
        rows: vec![],
        extra: vec![],
        crossings: vec![],
        summary: crossings::summary(
            &[],
            if s.responses.iter().any(|r| r.loop_gain) {
                "unchecked"
            } else {
                "notApplicable"
            },
        ),
        remaining: None,
    };
    notify(Event::Operating(&out));
    if blocked {
        return Ok(out);
    }
    let Some(peak) = start.peak else {
        let mut e = Error::new(
            "peakRequired",
            "The mean input is too small for automatic excitation",
        );
        e.path = Some("/settings/peak".into());
        return Err(e);
    };
    let session = trial::Session {
        start,
        watch,
        plan: &plan,
        period,
        peak,
        stop,
    };
    for band in &plan.bands {
        // Keep the smaller and larger modulation lines in separate
        // branches. A single group can mix a large high-frequency tone
        // into its weaker neighbours. Two groups can run concurrently.
        let periodic = period.is_some();
        let split = session.start.taper && band.band == "high";
        let size = if periodic { 2 } else { band.hz.len() };
        for group in band.hz.chunks(size) {
            let lines = group.chunks(if periodic {
                1
            } else if split {
                group.len().div_ceil(2)
            } else {
                group.len()
            });
            let requests = lines
                .map(|hz| trial::Request {
                    hz,
                    // Hann couples adjacent bins. Leave one empty bin
                    // between tones and next to DC.
                    width: band.window_s * if session.start.taper { 2. } else { 1. },
                    band: Some(band.band),
                    source: "grid",
                })
                .collect::<Vec<_>>();
            let samples = session.batch(&requests)?;
            for mut row in samples {
                row.id = format!("g{}", out.rows.len() + 1);
                out.rows.push(row);
            }
            out.rows.sort_by(|a, b| a.hz.total_cmp(&b.hz));
            if out.rows.len() == settings.points && settings.points > 1 {
                out.crossings = crossings::grid_estimates(&out, s);
            }
            notify(if band.band == "high" && settings.points > 1 {
                Event::High(&out)
            } else {
                Event::Curve(&out)
            });
        }
    }
    out.crossings.clear();
    crossings::locate(&session, &mut out, &mut notify)?;
    Ok(out)
}
