use super::*;
use crate::circuit::{
    facts::{AnalysisView, Network},
    slot_number,
};
use crate::waves::Waveform;

#[derive(Clone, Serialize, Debug)]
pub struct Load {
    source: String,
    pin: String,
    unit: &'static str,
    values: [f64; 2],
    #[serde(skip)]
    period: f64,
}

fn loads(doc: &Document) -> Result<Vec<Load>, Error> {
    let mut out = vec![];
    for (id, source, values) in solver::load_levels(doc)? {
        let p = &doc.circuit().parts[source].parameters;
        let duty = slot_number(&p["duty"]).unwrap();
        if duty > 0. && duty < 1. {
            out.push(Load {
                pin: format!("{id}.r"),
                source: format!("{source}.out"),
                unit: "Ω",
                period: 1. / slot_number(&p["frequency_Hz"]).unwrap(),
                values,
            });
        }
    }
    Ok(out)
}

pub fn load_candidates(doc: &Document) -> Result<Value, Error> {
    Ok(json!(loads(AnalysisView::new(doc)?.numeric())?))
}

pub fn fix_load(doc: &Document, pin: &str, value: f64) -> Result<Document, Error> {
    let view = AnalysisView::new(doc)?;
    let candidates = loads(view.numeric())?;
    if !candidates
        .iter()
        .any(|l| l.pin == pin && l.values.contains(&value))
    {
        let mut e = Error::new(
            "invalidFixedLoad",
            "Expected a resistance level of this input",
        );
        e.path = Some("/settings/fixedLoad".into());
        return Err(e);
    }
    let mut copy = doc.clone();
    Network::new(&view)?.splice(
        &mut copy,
        pin.strip_suffix(".r").unwrap(),
        "r",
        true,
        Some(value),
    )?;
    Ok(copy)
}

#[derive(Serialize, Default)]
pub struct Operating {
    #[serde(rename = "from_s")]
    pub from: f64,
    #[serde(rename = "to_s")]
    pub to: f64,
    pub mean: f64,
    pub channel: String,
    pub unit: String,
    pub period_s: Option<f64>,
    pub loads: Vec<Load>,
    pub drift: Vec<[f64; 2]>,
}

pub(super) struct Start<'a> {
    pub stream: Stream<'a>,
    pub operating: Operating,
    pub reasons: Vec<&'static str>,
    pub peak: Option<f64>,
    pub mode: Option<Mode>,
    pub taper: bool,
    pub limits: Vec<Value>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Continuous,
    Discontinuous,
    Mixed,
}
pub(super) struct Watch {
    pub limits: Vec<(usize, String, f64, f64)>,
    pub coil: Option<(usize, f64)>,
}

impl Watch {
    pub fn new(w: &Waveform, limits: &[Limit], doc: &Document) -> Result<Self, Error> {
        let find = |name: &str| {
            w.channels()
                .iter()
                .position(|c| c.name == name)
                .ok_or_else(unavailable)
        };
        let limits = limits
            .iter()
            .map(|l| Ok((find(&l.channel)?, l.block_id.clone(), l.min, l.max)))
            .collect::<Result<_, Error>>()?;
        let parts = &doc.circuit().parts;
        let mut coils = parts.iter().filter(|(_, p)| p.kind() == PartKind::Inductor);
        let mut clocks = parts
            .values()
            .filter(|p| matches!(p.kind(), PartKind::DutyPwm | PartKind::Carrier));
        let coil = if let (Some((id, _)), None, Some(p), None) =
            (coils.next(), coils.next(), clocks.next(), clocks.next())
            && parts.values().any(|p| p.kind() == PartKind::Diode)
        {
            Some((
                find(&Channel::part_name(id, "A"))?,
                slot_number(&p.parameters["frequency_Hz"]).unwrap(),
            ))
        } else {
            None
        };
        Ok(Self { limits, coil })
    }

    pub fn inspect(&self, rows: &[&[f64]], dt: f64) -> (Vec<Value>, Option<Mode>) {
        let hit = self
            .limits
            .iter()
            .filter_map(|&(i, ref id, l, h)| {
                let r = rows
                    .iter()
                    .find(|r| r[i] <= l + 1e-10 || r[i] >= h - 1e-10)?;
                Some(json!({"blockId":id,"output":r[i],"min":l,"max":h}))
            })
            .collect();
        let mode = self.coil.and_then(|(col, hz)| {
            let mut on = false;
            let mut off = false;
            let first = (rows.first()?[0] * hz - 1e-8).ceil() as u64;
            let end = ((rows.last()?[0] + dt) * hz + 1e-8).floor() as u64;
            let index = |i: u64| {
                (((i as f64 / hz - rows[0][0]) / dt - 1e-7).ceil() as usize).min(rows.len())
            };
            for i in first..end {
                if rows[index(i)..index(i + 1)]
                    .iter()
                    .filter(|r| r[col].abs() < 1e-5)
                    .take(2)
                    .count()
                    == 2
                {
                    off = true
                } else {
                    on = true
                }
            }
            match (on, off) {
                (true, true) => Some(Mode::Mixed),
                (true, false) => Some(Mode::Continuous),
                (false, true) => Some(Mode::Discontinuous),
                _ => None,
            }
        });
        (hit, mode)
    }
}

pub(super) fn right_rows(w: &Waveform) -> Vec<&[f64]> {
    let mut it = w.rows().peekable();
    let mut v = Vec::with_capacity(it.len());
    while let Some(row) = it.next() {
        if it.peek().is_none_or(|next| next[0] != row[0]) {
            v.push(row)
        }
    }
    v
}

fn mean(rows: &[&[f64]], i: usize) -> f64 {
    rows.iter().map(|r| r[i]).sum::<f64>() / rows.len() as f64
}

// A frequency-controlled bridge need not run at its nominal lower bound.
// Taper the edges so partial switching cycles cannot mimic a slow load.
fn weights(n: usize, variable: bool) -> Vec<f64> {
    (0..n)
        .map(|j| {
            if variable && n > 1 {
                1. - (std::f64::consts::TAU * (j as f64 + 0.5) / n as f64).cos()
            } else {
                1.
            }
        })
        .collect()
}

fn span(x: &[f64]) -> f64 {
    x.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - x.iter().copied().fold(f64::INFINITY, f64::min)
}

fn period(history: &[f64], step: f64) -> Option<f64> {
    for k in (0.0005 / step - 1e-8).ceil().max(2.) as usize
        ..=(history.len() / 3).min((0.020 / step + 1e-8) as usize)
    {
        let b = &history[history.len() - 3 * k..];
        let mut spread = 0_f64;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for i in 0..k {
            let x = [b[i], b[i + k], b[i + 2 * k]];
            let y = x.iter().sum::<f64>() / 3.;
            lo = lo.min(y);
            hi = hi.max(y);
            spread = spread.max(span(&x));
        }
        let avg = b.iter().sum::<f64>() / b.len() as f64;
        if hi - lo > 0.0006 * avg.abs().max(1e-6) && spread < 0.03 * (hi - lo) {
            return Some(k as f64 * step);
        }
    }
    None
}

fn automatic(mean: f64, rms: f64) -> Option<f64> {
    (mean.abs() > 1e-9 && mean.abs() > 0.01 * rms).then_some(0.004 * mean.abs())
}

// Prefer a whole number of PWM periods, also on the observation grid.
// If clocks are incommensurate, use the nearest observation tick.
fn aligned(width: f64, hz: f64, dt: f64) -> usize {
    let n = (width * hz - 1e-9).ceil().max(1.);
    let ticks = |n: f64| n / hz / dt;
    let count = (0..=3)
        .map(|i| ticks(n + i as f64))
        .find(|x| (*x - x.round()).abs() < 1e-7)
        .unwrap_or(ticks(n));
    count.round().max(1.) as usize
}

pub(super) fn warm<'a>(
    doc: &'a Document,
    plan: &'a Plan<'a>,
    limits: &[Limit],
    stop: &Stop,
    notify: &mut impl FnMut(Event),
) -> Result<(Start<'a>, Watch), Error> {
    let dt = plan.dt;
    let s = plan.selection;
    let reader = s
        .signals
        .values()
        .find_map(|x| x.sample_at.as_deref())
        .or(s.modulator.as_deref())
        .map(|p| (p, s.inner_pi.as_deref()))
        .or_else(|| {
            plan.feedback
                .as_ref()
                .map(|site| (site.sampler.as_str(), None))
        });
    let mut stream = Stream::new(doc, &s.injection, plan.bands[0].hz[0], reader)?;
    let before = Channel::part_name(&s.injection, "in");
    let output = if s.selected.loop_gain {
        s.responses
            .iter()
            .find(|x| x.kind == "plant")
            .map_or(&before, |x| &x.output)
    } else {
        &s.selected.output
    };
    let candidates = loads(doc)?;
    let quarter = aligned(0.0005, plan.reference, dt);
    let width = 4 * quarter;
    let bin = aligned(0.0001, plan.reference, dt);
    let variable = doc
        .circuit()
        .parts
        .values()
        .any(|p| p.kind() == PartKind::PhaseShiftPwm);
    let history_weight = weights(bin, variable);
    let drift_weight = weights(quarter, variable);
    let trace_bin = (0.0001 / dt).round().max(1.) as usize;
    let mut trace = vec![];
    let mut history = vec![];
    let mut drift: Vec<[f64; 2]> = vec![];
    let mut history_sum = 0.;
    let mut trace_sum = 0.;
    let mut count = 0;
    let mut last = false;
    // A slow external clock can leave a flat plateau before its first edge.
    let line = doc
        .circuit()
        .parts
        .values()
        .filter(|p| p.kind() == PartKind::Sine)
        .filter_map(|p| slot_number(&p.parameters["frequency_Hz"]))
        .map(f64::recip);
    let external: Vec<_> = candidates.iter().map(|x| x.period).chain(line).collect();
    let outside = external.iter().any(|t| !(0.0005..=0.020).contains(t));
    let min_observe = external.iter().copied().fold(0., f64::max);
    let cap = (plan.cap / dt + 1e-7).floor() as usize;
    loop {
        let next = (count + if count == 0 { 2 * width } else { width }).min(cap);
        let (new, segment) = stream.run(next as f64 * dt, stop)?;
        stream = new;
        let t = stream.time();
        let w = &segment.wave;
        let col = |name: &str| w.channels().iter().position(|c| c.name == name);
        let input = col(&before).ok_or_else(unavailable)?;
        let y = col(output).ok_or_else(unavailable)?;
        let vc = col("VC_V").unwrap_or(input);
        let unit = w.channels()[y].unit.clone();
        let mut rows = right_rows(w);
        if plan.edge_rows {
            rows.retain(|r| crate::same_clock_time(r[0], (r[0] / dt).round() * dt))
        }
        if rows.len() != next - count {
            return Err(unavailable());
        }
        for r in &rows {
            count += 1;
            history_sum += r[vc] * history_weight[(count - 1) % bin];
            trace_sum += r[y];
            if count % bin == 0 {
                history.push(history_sum / bin as f64);
                history_sum = 0.
            }
            if count % trace_bin == 0 && trace.len() < 600 {
                trace.push([
                    (count as f64 - 0.5 * trace_bin as f64) * dt,
                    trace_sum / trace_bin as f64,
                ]);
                trace_sum = 0.;
            }
        }
        notify(Event::Startup {
            time: t,
            channel: output,
            unit: &unit,
            samples: &trace,
        });
        let tail = &rows[rows.len().saturating_sub(width)..];
        let delta = [input, if s.selected.loop_gain { input } else { y }, vc]
            .into_iter()
            .map(|i| {
                let means: Vec<_> = tail
                    .chunks(quarter)
                    .map(|r| {
                        r.iter()
                            .zip(&drift_weight)
                            .map(|(x, w)| x[i] * w)
                            .sum::<f64>()
                            / r.len() as f64
                    })
                    .collect();
                span(&means) / mean(tail, i).abs().max(1e-6)
            })
            .fold(0., f64::max);
        drift.push([t, delta]);
        let ok = delta < 0.0006 && tail.len() == width;
        let stable = ok && last && t >= min_observe && !outside;
        last = ok;
        let periodic = if stable || outside {
            None
        } else {
            period(&history, bin as f64 * dt)
        };
        if !stable && periodic.is_none() && count + width <= cap {
            continue;
        }
        let mut reasons = vec![];
        if periodic.is_some() {
            reasons.push("periodic")
        } else if !stable {
            reasons.push("unsettled")
        }
        let watch = Watch::new(w, limits, doc)?;
        let (hit, mode) = watch.inspect(tail, dt);
        if !hit.is_empty() {
            reasons.push("limit")
        }
        let dc = mean(tail, input);
        let peak = plan.peak.or_else(|| {
            automatic(
                dc,
                (tail.iter().map(|r| r[input].powi(2)).sum::<f64>() / tail.len() as f64).sqrt(),
            )
        });
        let loads = candidates
            .into_iter()
            .filter(|l| periodic.is_some_and(|p| (l.period - p).abs() < dt))
            .collect();
        let operating = Operating {
            from: tail[0][0],
            to: t,
            channel: output.clone(),
            unit,
            mean: mean(tail, y),
            period_s: periodic,
            loads,
            drift,
        };
        return Ok((
            Start {
                stream,
                operating,
                reasons,
                peak,
                mode,
                // A moving carrier leaves different fractions of a cycle in
                // the two signs. Taper if the injection sees switching ripple.
                taper: variable && tail.iter().any(|r| (r[input] - dc).abs() > 0.01 * dc.abs()),
                limits: hit,
            },
            watch,
        ));
    }
}

#[test]
fn reject_small_dc_and_ripple_dominated_automatic_peak() {
    assert_eq!(automatic(-1e-9, 1e-9), None);
    assert_eq!(automatic(0.01, 1.), None);
    assert_eq!(automatic(-0.5, 1.), Some(0.002));
}

#[test]
fn load_choice_rewires_only_the_resistor_on_a_copy() {
    let source = Document::from_bytes(include_bytes!(
        "../../../../../../examples/digital-pwm-buck.litzsim"
    ))
    .unwrap();
    for value in [5., 2.5] {
        let fixed = fix_load(&source, "RLOAD.r", value).unwrap();
        let flat = fixed.flatten().unwrap();
        let d = flat.numeric();
        let nets = d.circuit().connections();
        let id = nets.driver("RLOAD.r").unwrap().rsplit_once('.').unwrap().0;
        assert_eq!(d.circuit().parts[id].parameters["value"], value);
        assert_eq!(nets.driver("R_SUM.in1"), Some("LOAD.out"));
        assert!(loads(d).unwrap().is_empty());
    }
    assert_eq!(
        fix_load(&source, "RLOAD.r", 3.75).unwrap_err().code,
        "invalidFixedLoad"
    );
    assert_eq!(
        source.numeric().circuit().connections().driver("RLOAD.r"),
        Some("R_SUM.out")
    );
}
