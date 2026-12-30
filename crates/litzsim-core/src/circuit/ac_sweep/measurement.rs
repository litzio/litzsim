//! One set of simultaneous measurements supports both the acquisition decision
//! and later, read-only response changes. No waveform is needed for projection.
use super::tuning::{self, feedback};
use super::{Limit, Point, response};
use crate::circuit::{
    Document, phase_shift,
    step::ac_target::{self, Response, Selection},
};
use crate::solver::CommandTrace;
use crate::waves::{FrequencyRatio, Fundamental, Measurement, Recording, held_tone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const RETRY_DB: f64 = 0.2;
pub const RETRY_DEG: f64 = 2.;
pub const RETRY_CYCLES: [usize; 3] = [9, 27, 81];

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    full: Fundamental,
    halves: Option<[Fundamental; 2]>,
    residual_rms: f64,
}

#[derive(Deserialize, Serialize)]
struct Spectrum {
    signals: BTreeMap<String, Component>,
    clipped: Vec<String>,
    sparse: bool,
}

fn error(code: &str, message: &str) -> Value {
    json!({"code":code,"message":message})
}

fn warn(row: &mut Value, code: &str) {
    let warnings = row["warnings"].as_array_mut().unwrap();
    if !warnings.iter().any(|w| w == code) {
        warnings.push(json!(code));
    }
}

/// Acquisition and selection are deliberately separate: one failed ratio
/// must not discard usable measurements of the other channels.
pub struct Analysis<'a> {
    pub channels: Vec<String>,
    limits: &'a [Limit],
    selection: Option<&'a Selection>,
    pair: Response,
    feedback: Option<feedback::Site>,
    cycles: usize,
}

impl<'a> Analysis<'a> {
    pub fn new(
        channels: [String; 2],
        loop_gain: bool,
        limits: &'a [Limit],
        selection: Option<&'a Selection>,
        cycles: usize,
    ) -> Self {
        let mut recorded = selection.map_or_else(
            || channels.to_vec(),
            |s| s.signals.keys().cloned().collect(),
        );
        for limit in limits {
            if !recorded.contains(&limit.channel) {
                recorded.push(limit.channel.clone());
            }
        }
        let [reference, output] = channels;
        let pair = Response {
            kind: if loop_gain { "loopGain" } else { "transfer" },
            output,
            reference,
            loop_gain,
            sign: if loop_gain { -1 } else { 1 },
        };
        Self {
            channels: recorded,
            limits,
            selection,
            pair,
            feedback: None,
            cycles,
        }
    }

    /// Optional observation only. Do not change the selected pair, retries or
    /// published spectrum, even when the extra channel cannot be recorded.
    pub fn observe_feedback(&mut self, doc: &mut Document, injection: &str) -> Option<()> {
        if !self.pair.loop_gain && !self.selection?.responses.iter().any(|p| p.loop_gain) {
            return None;
        }
        let site = tuning::candidates(doc, injection).ok()?.feedback?;
        let channel = site.channel();
        if !self.channels.contains(&channel) {
            let view = crate::circuit::facts::AnalysisView::new(doc).ok()?;
            let mut copy = doc.clone();
            view.origins
                .part_mut(&mut copy.0, &site.sampler)
                .record
                .output = true;
            copy.refresh_projection().ok()?;
            super::validate_recorded_channels(&copy, injection).ok()?;
            *doc = copy;
            self.channels.push(channel);
        }
        self.feedback = Some(site);
        Some(())
    }

    pub fn command_trace(&self, start: f64) -> Option<CommandTrace<'_>> {
        let selection = self.selection?;
        let pin = selection
            .signals
            .values()
            .find_map(|s| s.sample_at.as_deref())?;
        Some(CommandTrace {
            pin,
            inner_pi: selection.inner_pi.as_deref(),
            start,
            samples: Vec::new(),
        })
    }

    pub fn measure(
        &self,
        wave: &Recording,
        tone: crate::solver::AcInjection<'_>,
        window: [f64; 2],
        command: Option<&CommandTrace<'_>>,
        row: &mut Value,
        wave_error: impl Fn(std::io::Error) -> Value,
    ) -> (bool, Result<(), Value>) {
        let [start, end] = window;
        let read = |a, b| {
            wave.measure_with_frequency(&self.channels, a, b, Some(tone.frequency_hz))
                .map_err(&wave_error)
        };
        let capture = || {
            let full = read(start, end)?;
            let halves = if self.cycles.is_multiple_of(2) {
                let mid = start + (end - start) / 2.;
                Some([read(start, mid)?, read(mid, end)?])
            } else {
                None
            };
            let sparse = wave
                .has_sparse_interval(start, end, tone.frequency_hz)
                .map_err(&wave_error)?;
            Spectrum::capture(&full, halves, self.limits, sparse)
        };
        let mut spectrum = match capture() {
            Ok(s) => s,
            Err(e) => return (false, Err(e)),
        };
        let pair = self.selection.map_or(&self.pair, |s| &s.selected);
        // Keep the acquisition site even if the first pair doesn't use the
        // sampled channel. Later projections must distinguish legacy data.
        let sampled = command.and_then(|trace| {
            let s = self.selection?;
            let component = Component::held(trace, tone.frequency_hz, start, end, self.cycles)?;
            for (name, signal) in &s.signals {
                if signal.sample_at.as_deref() == Some(trace.pin) {
                    spectrum.signals.insert(name.clone(), component.clone());
                }
            }
            row["sampleAt"] = json!(trace.pin);
            Some(trace.pin)
        });
        if let Some(site) = &self.feedback {
            let channel = site.channel();
            row["sampledFeedback"] =
                spectrum.feedback(site, &channel, tone.frequency_hz, tone.peak);
            if !self
                .selection
                .is_some_and(|s| s.signals.contains_key(&channel))
            {
                spectrum.signals.remove(&channel);
            }
        }
        let result = spectrum.project(pair, self.selection, sampled, tone.peak, row);
        let Some(selection) = self.selection else {
            return (matches!(result, Ok(true)), result.map(|_| ()));
        };
        row["spectrum"] = json!(spectrum);
        // Custom pairs may be inspected at any point, but never set the wait.
        let retry = selection
            .responses
            .iter()
            .any(|p| spectrum.difference(p).is_some_and(|d| d.unsettled()));
        (retry, result.map(|_| ()))
    }
}

struct Difference {
    gain: f64,
    phase: f64,
}

impl Difference {
    fn unsettled(&self) -> bool {
        self.gain > RETRY_DB || self.phase > RETRY_DEG
    }
}

fn ratio(input: Fundamental, mut output: Fundamental, sign: i8) -> FrequencyRatio {
    if sign == -1 {
        output.re = -output.re;
        output.im = -output.im;
    }
    FrequencyRatio::new(input, output)
}

impl Component {
    fn held(
        trace: &CommandTrace<'_>,
        hz: f64,
        start: f64,
        end: f64,
        cycles: usize,
    ) -> Option<Self> {
        let read = |a, b| held_tone(&trace.samples, hz, a, b);
        let (full, ac_power) = read(start, end)?;
        let halves = if cycles.is_multiple_of(2) {
            let mid = start + (end - start) / 2.;
            Some([read(start, mid)?.0, read(mid, end)?.0])
        } else {
            None
        };
        Some(Self::new(full, halves, ac_power))
    }

    fn new(full: Fundamental, halves: Option<[Fundamental; 2]>, ac_power: f64) -> Self {
        let power = (full.re.powi(2) + full.im.powi(2)) / 2.;
        Self {
            full,
            halves,
            residual_rms: (ac_power - power).max(0.).sqrt(),
        }
    }
}

impl Spectrum {
    fn capture(
        full: &Measurement,
        halves: Option<[Measurement; 2]>,
        limits: &[Limit],
        sparse: bool,
    ) -> Result<Self, Value> {
        let mut signals = BTreeMap::new();
        let mut clipped = vec![];
        let tone = |window: &Measurement, i: usize| {
            window.channels[i].fundamental.flatten().ok_or_else(|| {
                error(
                    "incompleteWindow",
                    "Recording does not cover the measurement window",
                )
            })
        };
        for (i, stats) in full.channels.iter().enumerate() {
            let component = tone(full, i)?;
            let halves = match &halves {
                Some([a, b]) => Some([tone(a, i)?, tone(b, i)?]),
                None => None,
            };
            // Whole cycles make DC, sine and cosine orthogonal.
            let ac_power = stats.rms.unwrap().powi(2) - stats.average.unwrap().powi(2);
            signals.insert(
                stats.name.to_owned(),
                Component::new(component, halves, ac_power),
            );
            // A shared PI output and PWM command may have different bounds.
            if limits.iter().any(|limit| {
                limit.channel == stats.name
                    && (stats.minimum.is_some_and(|x| x <= limit.min)
                        || stats.maximum.is_some_and(|x| x >= limit.max))
            }) {
                clipped.push(stats.name.to_owned());
            }
        }
        Ok(Self {
            signals,
            clipped,
            sparse,
        })
    }

    fn feedback(&self, site: &feedback::Site, channel: &str, hz: f64, peak: f64) -> Value {
        let mut saved = json!(site);
        let mut loop_row = json!({"warnings":[]});
        let mut held = json!({"warnings":[]});
        let mut pair = Response {
            kind: "loopGain",
            output: site.output.clone(),
            reference: site.reference.clone(),
            loop_gain: true,
            sign: -1,
        };
        let valid = self.project(&pair, None, None, peak, &mut loop_row).is_ok();
        pair.output = channel.to_owned();
        pair.sign = 1;
        pair.loop_gain = false;
        let measured = self.project(&pair, None, None, peak, &mut held).is_ok();
        let mut reason = feedback::invalid(&loop_row, hz, site.period)
            .or_else(|| feedback::invalid(&held, hz, site.period));
        if !valid || !measured {
            reason = Some("missingMeasurement")
        }
        // Undo the zero-order hold H=exp(-jh) sin(h)/h at the injection tone.
        if let (Some(db), Some(deg)) = (held["gain_dB"].as_f64(), held["phase_deg"].as_f64()) {
            let h = std::f64::consts::PI * hz * site.period;
            let mag = 10f64.powf(db / 20.) * h / h.sin();
            let (sin, cos) = (deg.to_radians() + h).sin_cos();
            saved["q"] = json!(Fundamental {
                re: mag * cos,
                im: mag * sin
            });
            if let Some(d) = self.difference(&pair) {
                let scale = 10f64.powf(d.gain / 20.);
                let (s, c) = d.phase.to_radians().sin_cos();
                let delta = mag * (scale * c - 1.).hypot(scale * s);
                saved["halfWindowDelta"] = json!(delta);
                if !delta.is_finite() || !mag.is_finite() {
                    reason = Some("nonFinite")
                }
            } else if reason.is_none() {
                reason = Some("missingHalfWindow")
            }
        }
        saved["valid"] = json!(reason.is_none());
        saved["reason"] = json!(reason);
        saved
    }

    fn difference(&self, pair: &Response) -> Option<Difference> {
        let [ua, ub] = self.signals.get(&pair.reference)?.halves?;
        let [ya, yb] = self.signals.get(&pair.output)?.halves?;
        let a = ratio(ua, ya, pair.sign);
        let b = ratio(ub, yb, pair.sign);
        Some(Difference {
            gain: (a.gain_db? - b.gain_db?).abs(),
            phase: ((a.phase_deg? - b.phase_deg? + 180.).rem_euclid(360.) - 180.).abs(),
        })
    }

    fn project(
        &self,
        pair: &Response,
        selection: Option<&Selection>,
        sampled: Option<&str>,
        peak: f64,
        row: &mut Value,
    ) -> Result<bool, Value> {
        let get = |name: &str| self.signals.get(name).ok_or_else(unavailable);
        let u = get(&pair.reference)?;
        let y = get(&pair.output)?;
        let amp = |x: Fundamental| x.re.hypot(x.im);
        let input = amp(u.full);
        let output = amp(y.full);
        row["referenceAmplitude"] = json!(input);
        row["responseAmplitude"] = json!(output);
        if !self.clipped.is_empty() {
            warn(row, "clipped");
        }
        if let Some(s) = selection {
            if self.sparse {
                warn(row, "sparseSamples");
            }
            // The injection peak is meaningful only on its own two terminals.
            // Other denominators can have entirely different units and scaling.
            let reference = &s.signals[&pair.reference];
            if input == 0.
                || u.halves
                    .is_some_and(|h| h.into_iter().any(|x| amp(x) == 0.))
                || (matches!(reference.kind, "before" | "after") && input < 0.001 * peak)
            {
                warn(row, "weakReference");
            }
            for (name, signal) in [(&pair.reference, u), (&pair.output, y)] {
                let info = &s.signals[name];
                if let Some(pin) = &info.sample_at {
                    row["sampleAt"] = json!(pin);
                    if sampled != Some(pin.as_str()) {
                        warn(row, "continuousCommand");
                    }
                }
                if matches!(info.kind, "frequency" | "phase")
                    || info
                        .sample_at
                        .as_deref()
                        .and_then(|pin| pin.rsplit_once('.'))
                        .is_some_and(|(_, pin)| phase_shift::is_input(pin))
                {
                    let rms = amp(signal.full) / std::f64::consts::SQRT_2;
                    if signal.residual_rms > 0. && rms > 0. {
                        let db = 20. * (rms.log10() - signal.residual_rms.log10());
                        row["commandSnr_dB"][name] = json!(db);
                        if db < 13. {
                            warn(row, "weakCommand");
                        }
                    } else if rms == 0. {
                        warn(row, "weakCommand");
                    }
                }
            }
        }
        let r = ratio(u.full, y.full, pair.sign);
        if r.status != "completed" {
            if r.status == "noResponse" {
                warn(row, "weakResponse");
            }
            return Err(error(r.status, "Cannot form a frequency ratio"));
        }
        let mut weak = self.sparse || (pair.loop_gain && output < 0.001 * peak);
        let diff = self.difference(pair);
        let unsettled = diff.as_ref().is_some_and(Difference::unsettled);
        if let Some(d) = diff {
            row["halfWindowDifference"] = json!({"gain_dB":d.gain,"phase_deg":d.phase});
            if selection.is_some() && unsettled {
                warn(row, "unsettled");
            }
            weak |= d.gain > 1. || d.phase > 5.;
        } else if u.halves.is_some() {
            weak = true;
        }
        if weak {
            warn(row, "weakResponse");
        }
        row["gain_dB"] = json!(r.gain_db);
        row["phase_deg"] = json!(r.phase_deg);
        Ok(unsettled)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub output: String,
    pub reference: String,
    pub sign: Option<i8>,
}

fn unavailable() -> Value {
    error(
        "responseUnavailable",
        "저장된 신호별 기본파가 없습니다. 대상을 선택해 AC 스윕을 다시 실행하세요.",
    )
}

pub fn select(table: &mut Value, pair: Pair) -> Result<(), Value> {
    if table["schemaVersion"] == 2 {
        return super::adaptive::select(table, pair);
    }
    let mut request: ac_target::Request =
        serde_json::from_value(table["target"].clone()).map_err(|_| unavailable())?;
    request.output = Some(pair.output);
    request.reference = Some(pair.reference);
    let source = Document::from_bytes(table["measuredDocument"].to_string().as_bytes())
        .map_err(|e| json!(e))?;
    // Reapply the same cut/probe rules against the original working document.
    // check never measures an inner-loop operating point.
    let mut selection = ac_target::check(&source, &request).map_err(|e| json!(e))?;
    let selected = &mut selection.selected;
    if let Some(sign) = pair.sign {
        if !matches!(sign, -1 | 1) {
            return Err(error("invalidRequest", "Expected sign -1 or 1"));
        }
        if sign != selected.sign {
            selected.sign = sign;
            selected.loop_gain = false;
            selected.kind = "custom";
        }
    }
    if table["selection"]["injection"] != selection.injection
        || table["baseRevision"] != source.revision()
    {
        return Err(unavailable());
    }
    table["selection"]["selected"] = json!(selected);
    table["selection"]["signals"] = json!(selection.signals);
    table["settings"]["mode"] = json!(if selected.loop_gain {
        "loop"
    } else {
        "transfer"
    });
    table["settings"]["input"] = json!(selected.reference);
    table["settings"]["output"] = json!(selected.output);
    table["settings"]["sign"] = json!(selected.sign);
    let peak = table["peak"].as_f64();
    let rows = table["rows"].as_array_mut().ok_or_else(unavailable)?;
    for row in rows.iter_mut() {
        if row.get("spectrum").is_none() {
            if row["status"] == "completed" {
                return Err(unavailable());
            }
            continue;
        }
        let spectrum: Spectrum =
            serde_json::from_value(row["spectrum"].take()).map_err(|_| unavailable())?;
        // Legacy rows only set sampleAt together with continuousCommand.
        let sampled = row["sampleAt"]
            .as_str()
            .filter(|_| {
                !row["warnings"]
                    .as_array()
                    .is_some_and(|w| w.iter().any(|v| v == "continuousCommand"))
            })
            .map(str::to_owned);
        let fields = row.as_object_mut().ok_or_else(unavailable)?;
        for key in [
            "spectrum",
            "error",
            "halfWindowDifference",
            "commandSnr_dB",
            "sampleAt",
        ] {
            fields.remove(key);
        }
        row["gain_dB"] = Value::Null;
        row["phase_deg"] = Value::Null;
        row["warnings"]
            .as_array_mut()
            .ok_or_else(unavailable)?
            .retain(|w| w == "aboveRecommendedBand");
        match spectrum.project(
            &selection.selected,
            Some(&selection),
            sampled.as_deref(),
            peak.ok_or_else(unavailable)?,
            row,
        ) {
            Ok(_) => row["status"] = json!("completed"),
            Err(e) => {
                row["status"] = json!("failed");
                row["error"] = e;
            }
        }
    }
    let ok = rows.iter().all(|r| r["status"] == "completed");
    if matches!(table["state"].as_str(), Some("failed" | "completed")) {
        table["ok"] = json!(ok);
        table["state"] = json!(if ok { "completed" } else { "failed" });
    }
    summarize(table);
    Ok(())
}

pub fn measured_point(r: &Value) -> Option<Point> {
    if r["status"] != "completed" {
        return None;
    }
    Some(Point {
        hz: r["frequency_Hz"].as_f64()?,
        gain_db: r["gain_dB"].as_f64()?,
        phase_deg: r["phase_deg"].as_f64()?,
        warned: ["warnings", "solverWarnings", "reasons"]
            .iter()
            .any(|key| r[*key].as_array().is_some_and(|a| !a.is_empty())),
    })
}

pub fn summarize(table: &mut Value) {
    let loop_gain = table["settings"]["mode"] == "loop";
    let rows = table["rows"].as_array_mut().unwrap();
    let result = response(rows.iter().map(measured_point), loop_gain);
    for (row, phase) in rows.iter_mut().zip(result.phases) {
        row["unwrappedPhase_deg"] = json!(phase);
    }
    table["gainCrossings"] = json!(result.gain_crossings);
    table["phaseCrossings"] = json!(result.phase_crossings);
    table["summary"] = json!(result.summary);
}
