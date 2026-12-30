use super::*;
use crate::circuit::{
    facts::{AnalysisView, Network},
    slot_number,
};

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
    for (id, source, values) in load_levels(doc)? {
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
    pub mode: Vec<Mode>,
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
    coils: Vec<(usize, f64)>,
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
        let clocks = parts
            .values()
            .filter(|p| {
                matches!(
                    p.kind(),
                    PartKind::DutyPwm | PartKind::Carrier | PartKind::DigitalPwm
                )
            })
            .filter_map(|p| p.parameters.get("frequency_Hz").and_then(slot_number))
            .collect::<Vec<_>>();
        let mut coils = vec![];
        if let Some(&hz) = clocks.first()
            && clocks.iter().all(|&x| x == hz)
            && parts.values().any(|p| p.kind() == PartKind::Diode)
        {
            for (id, p) in parts {
                if p.kind() == PartKind::Inductor {
                    coils.push((find(&Channel::part_name(id, "A"))?, hz));
                }
            }
        }
        Ok(Self { limits, coils })
    }

    pub fn inspect(&self, rows: &[&[f64]], dt: f64) -> (Vec<Value>, Vec<Mode>) {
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
        let mode = self
            .coils
            .iter()
            .filter_map(|&(col, hz)| {
                let mut on = false;
                let mut off = false;
                let first = (rows.first()?[0] * hz - 1e-8).ceil() as u64;
                let end = ((rows.last()?[0] + dt) * hz + 1e-8).floor() as u64;
                let index = |i: u64| rows.partition_point(|r| r[0] * hz < i as f64 - 1e-8);
                for i in first..end {
                    let cycle = &rows[index(i)..index(i + 1)];
                    // Duplicate event rows have zero duration. Require a real
                    // near-zero interval instead of two coincident samples.
                    if cycle
                        .windows(2)
                        .any(|p| p[1][0] > p[0][0] && p.iter().all(|r| r[col].abs() < 1e-5))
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
            })
            .collect();
        (hit, mode)
    }
}

pub(super) fn changes(doc: &Document, stop: f64) -> (f64, Option<(String, f64)>) {
    let mut last = 0_f64;
    let next = doc
        .circuit()
        .parts
        .iter()
        .filter_map(|(id, p)| {
            let num = |key: &str| slot_number(&p.parameters[key]).unwrap();
            let at = match p.kind() {
                PartKind::Step if num("before") != num("after") => num("stepTime_s"),
                PartKind::TimedSwitch => num("switchTime_s"),
                PartKind::Ramp if num("finalValue") != 0. => {
                    let begin = num("startTime_s");
                    let end = begin + num("finalValue") / num("slope_per_s");
                    if begin <= stop && end > stop {
                        return Some((id.clone(), begin));
                    }
                    if begin > stop { begin } else { end }
                }
                _ => return None,
            };
            if at <= stop {
                last = last.max(at);
                None
            } else {
                Some((id.clone(), at))
            }
        })
        .min_by(|x, y| x.1.total_cmp(&y.1));
    (last, next)
}

// Integrate the piecewise linear waveform, retaining both limits at every
// edge. A bin may cut through an integration step. Never count rows as time.
fn moments(rows: &[&[f64]], i: usize, start: f64, end: f64, hann: bool) -> [f64; 2] {
    let a = rows.partition_point(|r| r[0] <= start).saturating_sub(1);
    let b = (rows.partition_point(|r| r[0] < end) + 1).min(rows.len());
    let (mut sum, mut power, mut mass) = (0., 0., 0.);
    for p in rows[a..b].windows(2) {
        let t = p[0][0];
        let lo = t.max(start);
        let hi = p[1][0].min(end);
        if hi <= lo {
            continue;
        }
        let x = p[0][i];
        let slope = (p[1][i] - x) / (p[1][0] - t);
        let (u, v) = (x + slope * (lo - t), x + slope * (hi - t));
        let mut h = hi - lo;
        if hann {
            h *= 1. - (std::f64::consts::PI * (lo + hi - 2. * start) / (end - start)).cos()
        }
        mass += h;
        sum += h * (u + v) * 0.5;
        power += h * (u * u + u * v + v * v) / 3.;
    }
    [sum / mass, (power / mass).sqrt()]
}

// An exponential tail with adjacent increments d and r*d has
// |r*d|*r/(1-r) left. Ignore reversals and increments below the noise
// floor. A persistent ramp cannot be extrapolated as a settled signal.
fn remaining(x: &[f64], scale: f64) -> f64 {
    let [a, b, c, d] = [x[0], x[1], x[2], x[3]];
    let (u, v, w) = (b - a, c - b, d - c);
    if w.abs() < scale * 1e-6 || u * v <= 0. || v * w <= 0. {
        return 0.;
    }
    let r = (w / u).sqrt();
    if r >= 1. {
        return 1.;
    }
    (w.abs() / scale * r / (1. - r)).min(1.)
}

fn span(x: &[f64]) -> f64 {
    x.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - x.iter().copied().fold(f64::INFINITY, f64::min)
}

fn period(history: &[f64], step: f64) -> Option<f64> {
    for k in (0.0005 / step - 1e-8).ceil().max(2.) as usize
        ..=(history.len() / 3).min((0.020 / step + 1e-8) as usize)
    {
        if matches_period(history, k) {
            return Some(k as f64 * step);
        }
    }
    None
}

fn matches_period(history: &[f64], k: usize) -> bool {
    if k > history.len() / 3 {
        return false;
    }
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
    hi - lo > 0.0006 * avg.abs().max(1e-6) && spread < 0.03 * (hi - lo)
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
    let mut clocks = s
        .signals
        .values()
        .filter_map(|x| x.sample_at.as_deref())
        .chain(s.modulator.as_deref());
    let pin = clocks.next();
    if clocks.any(|other| Some(other) != pin) {
        return Err(unavailable());
    }
    let reader = pin.map(|p| (p, s.inner_pi.as_deref())).or_else(|| {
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
    let mut trace = vec![];
    let mut history = Vec::<Vec<f64>>::new();
    let mut drift = vec![];
    let mut count = 0;
    let mut last = false;
    let line = doc
        .circuit()
        .parts
        .values()
        .filter(|p| p.kind() == PartKind::Sine)
        .filter_map(|p| slot_number(&p.parameters["frequency_Hz"]))
        .map(f64::recip);
    let external: Vec<_> = candidates.iter().map(|l| l.period).chain(line).collect();
    let known = external.iter().copied().reduce(f64::max);
    let cap = (plan.cap / dt - 1e-7).ceil() as usize;
    let step = bin as f64 * dt;
    let step = known
        .filter(|&p| p >= 2. * step)
        .map_or(step, |p| p / (p / step).round());
    let mut boundary = Vec::<Vec<f64>>::new();
    let mut bins = 0;
    loop {
        let mut next = count + if count == 0 { 2 * width } else { width };
        if next + width > cap {
            next = cap;
        }
        let t = next as f64 * dt;
        plan.check_change(t)?;
        let (new, segment) = stream.run(t, stop)?;
        stream = new;
        let w = &segment.wave;
        let col = |name: &str| {
            w.channels()
                .iter()
                .position(|c| c.name == name)
                .ok_or_else(unavailable)
        };
        let input = col(&before)?;
        let y = col(output)?;
        let mut monitored = vec![input, y, col(&s.selected.reference)?];
        for (id, p) in &doc.circuit().parts {
            if p.kind() == PartKind::Capacitor {
                monitored.push(col(&Channel::part_name(id, "V"))?);
            }
        }
        monitored.sort_unstable();
        monitored.dedup();
        if history.is_empty() {
            history.resize_with(monitored.len(), Vec::new)
        }
        let unit = w.channels()[y].unit.clone();
        let rows = boundary
            .iter()
            .map(Vec::as_slice)
            .chain(w.rows())
            .collect::<Vec<_>>();
        let end = rows.last().ok_or_else(unavailable)?[0];
        let start = end - width as f64 * dt;
        let tail = &rows[rows.partition_point(|r| r[0] < start)..];
        let mut delta = 0_f64;
        let mut rest = 0_f64;
        for (&i, h) in monitored.iter().zip(&mut history) {
            let [avg, rms] = moments(&rows, i, start, end, variable);
            let scale = avg.abs().max(rms).max(1e-6);
            let means = [0, 1, 2, 3].map(|j| {
                let a = start + (j * quarter) as f64 * dt;
                moments(&rows, i, a, a + quarter as f64 * dt, variable)[0]
            });
            delta = delta.max(span(&means) / scale);
            rest = rest.max(remaining(&means, scale));
            for k in bins..(end / step + 1e-8).floor() as usize {
                let a = k as f64 * step;
                h.push(moments(&rows, i, a, a + step, variable)[0]);
            }
        }
        let idx = monitored.iter().position(|&i| i == y).unwrap();
        for (j, &v) in history[idx]
            .iter()
            .enumerate()
            .skip(bins)
            .take(600 - trace.len())
        {
            trace.push([(j as f64 + 0.5) * step, v])
        }
        bins = history[idx].len();
        notify(Event::Startup {
            time: t,
            channel: output,
            unit: &unit,
            samples: &trace,
        });
        drift.push([t, delta]);
        let ok = start + dt * 1.01 >= plan.last_change && delta < 0.0006 && rest < 0.01;
        let stable = ok && last;
        last = ok;
        count = next;
        let ready = t >= plan.stop_time || crate::same_clock_time(t, plan.stop_time);
        let periodic = if ready && !stable && start >= plan.last_change {
            if let Some(p) = known {
                let k = (p / step).round() as usize;
                if k >= 2 && history.iter().any(|h| matches_period(h, k)) {
                    Some(p)
                } else {
                    None
                }
            } else {
                history
                    .iter()
                    .filter_map(|h| period(h, step))
                    .max_by(f64::total_cmp)
            }
        } else {
            None
        };
        if count < cap && (!ready || (!stable && periodic.is_none())) {
            let first = rows
                .partition_point(|r| r[0] < bins as f64 * step)
                .saturating_sub(1);
            boundary = rows[first..].iter().map(|r| r.to_vec()).collect();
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
        let [dc, rms] = moments(&rows, input, start, end, false);
        let peak = plan.peak.or_else(|| automatic(dc, rms));
        let loads = candidates
            .into_iter()
            .filter(|l| periodic.is_some_and(|p| (l.period - p).abs() < dt))
            .collect();
        let operating = Operating {
            from: tail[0][0],
            to: t,
            channel: output.clone(),
            unit,
            mean: moments(&rows, y, start, end, false)[0],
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
