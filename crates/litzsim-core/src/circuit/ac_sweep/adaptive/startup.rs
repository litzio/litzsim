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

fn sources(doc: &Document) -> Result<(Vec<Load>, Vec<f64>), Error> {
    let mut periods = vec![];
    let mut out = vec![];
    for (id, source, values) in load_levels(doc)? {
        let p = &doc.circuit().parts[source].parameters;
        let duty = slot_number(&p["duty"]).unwrap();
        if duty > 0. && duty < 1. {
            let period = 1. / slot_number(&p["frequency_Hz"]).unwrap();
            periods.push(period);
            // Current and voltage drives also impose an external period,
            // but only resistances have a fixed-load edit.
            if doc.circuit().parts[id].kind() != PartKind::VariableResistor {
                continue;
            }
            out.push(Load {
                pin: format!("{id}.r"),
                source: format!("{source}.out"),
                unit: "Ω",
                period,
                values,
            });
        }
    }
    Ok((out, periods))
}

fn loads(doc: &Document) -> Result<Vec<Load>, Error> {
    Ok(sources(doc)?.0)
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
    #[serde(rename = "periodicAvailable", skip_serializing_if = "Option::is_none")]
    pub periodic_available: Option<bool>,
    pub loads: Vec<Load>,
    pub drift: Vec<[f64; 2]>,
    #[serde(rename = "projectedDrift", skip_serializing_if = "Option::is_none")]
    pub projected_drift: Option<f64>,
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
}

// Complete a carrier cycle only once. Carry the partial cycle and the
// preceding observation across chunks, including coincident event rows.
#[derive(Default)]
struct Coil {
    cycle: u64,
    previous: Option<(f64, bool)>,
    off: bool,
    mode: Option<Mode>,
}
impl Coil {
    fn close(&mut self) {
        let next = if self.off {
            Mode::Discontinuous
        } else {
            Mode::Continuous
        };
        self.mode = Some(if self.mode.is_some_and(|m| m != next) {
            Mode::Mixed
        } else {
            next
        });
        self.off = false;
        self.previous = None;
        self.cycle += 1;
    }
}

#[derive(Default)]
pub(super) struct Scan {
    hits: Vec<Option<Value>>,
    coils: Vec<Coil>,
    end: Option<f64>,
}
impl Scan {
    pub fn push<'a>(&mut self, watch: &Watch, rows: impl Iterator<Item = &'a [f64]> + Clone) {
        self.hits.resize_with(watch.limits.len(), || None);
        self.coils.resize_with(watch.coils.len(), Coil::default);
        for (hit, &(i, ref id, l, h)) in self.hits.iter_mut().zip(&watch.limits) {
            if hit.is_none()
                && let Some(r) = rows
                    .clone()
                    .find(|r| r[i] <= l + 1e-10 || r[i] >= h - 1e-10)
            {
                *hit = Some(json!({"blockId":id,"output":r[i],"min":l,"max":h}));
            }
        }
        let initial = self.end.is_none();
        for (c, &(col, hz)) in self.coils.iter_mut().zip(&watch.coils) {
            let mut first = initial;
            for r in rows.clone() {
                let t = r[0];
                if first {
                    c.cycle = (t * hz - 1e-8).ceil() as u64;
                    first = false;
                }
                while t * hz >= (c.cycle + 1) as f64 - 1e-8 {
                    c.close();
                }
                if t * hz >= c.cycle as f64 - 1e-8 {
                    let zero = r[col].abs() < 1e-5;
                    c.off |= zero && c.previous.is_some_and(|(prev, z)| z && t > prev);
                    c.previous = Some((t, zero));
                }
                self.end = Some(t);
            }
        }
    }

    pub fn finish(mut self, watch: &Watch, dt: f64) -> (Vec<Value>, Vec<Mode>) {
        let mode = self
            .coils
            .iter_mut()
            .zip(&watch.coils)
            .filter_map(|(c, &(_, hz))| {
                let end = ((self.end? + dt) * hz + 1e-8).floor() as u64;
                while c.cycle < end {
                    c.close();
                }
                c.mode
            })
            .collect();
        (self.hits.into_iter().flatten().collect(), mode)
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
#[derive(Clone, Copy, Default)]
struct Moments {
    sum: f64,
    power: f64,
    mass: f64,
}
impl Moments {
    fn add(&mut self, rows: &[&[f64]], i: usize, start: f64, end: f64, hann: bool) {
        if rows[0][0] >= end || rows.last().unwrap()[0] <= start {
            return;
        }
        let a = rows.partition_point(|r| r[0] <= start).saturating_sub(1);
        let b = (rows.partition_point(|r| r[0] < end) + 1).min(rows.len());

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
            self.mass += h;
            self.sum += h * (u + v) * 0.5;
            self.power += h * (u * u + u * v + v * v) / 3.;
        }
    }
    fn read(&self) -> [f64; 2] {
        [self.sum / self.mass, (self.power / self.mass).sqrt()]
    }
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

// A steady charging slope must persist across four complete windows.
// A single nearly-linear quarter of a slow exponential is not enough.
fn constant_slope(trend: &[f64], scale: f64, width: f64) -> Option<f64> {
    if trend.len() != 5 {
        return None;
    }
    let mean = (trend[4] - trend[0]) / 4.;
    (mean != 0.
        && trend
            .windows(2)
            .all(|w| (w[1] - w[0] - mean).abs() <= 0.002 * mean.abs()))
    .then_some(mean.abs() / scale / width)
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
    let (candidates, drives) = sources(doc)?;
    let quarter = aligned(0.0005, plan.reference, dt);
    let width = 4 * quarter;
    let bin = aligned(0.0001, plan.reference, dt);
    let variable = doc
        .circuit()
        .parts
        .values()
        .any(|p| p.kind() == PartKind::PhaseShiftPwm);
    // A second free-running rail can leave half a switching cycle in a
    // rectangular statistic. Taper the statistics, not the injection.
    let hann = variable
        || doc.circuit().parts.iter().any(|(id, p)| {
            matches!(
                p.kind(),
                PartKind::Pwm | PartKind::DutyPwm | PartKind::DigitalPwm | PartKind::Carrier
            ) && p
                .parameters
                .get("frequency_Hz")
                .and_then(slot_number)
                .is_some_and(|f| {
                    let ratio = f / plan.reference;
                    (p.kind() != PartKind::Pwm
                        || f > 2000.
                        || doc.circuit().nets.values().any(|net| {
                            net.iter().any(|pin| pin.ends_with(".g"))
                                && net
                                    .iter()
                                    .any(|pin| pin.strip_suffix(".out") == Some(id.as_str()))
                        }))
                        && (ratio - ratio.round()).abs() > 1e-8
                })
        });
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
    let pulsed = drives.iter().any(|&p| p >= 0.0005);
    let external: Vec<_> = drives
        .into_iter()
        .chain(line)
        .filter(|&p| p >= 0.0005)
        .collect();
    let known = external.iter().copied().reduce(f64::max);
    // Out-of-range forcing cannot be measured on a verified cycle.
    // For shorter periods require a complete observation, even when
    // the last several bins all happen to lie on a flat part of a pulse.
    let outside = known.is_some_and(|p| {
        p > MAX_PERIOD
            || external.iter().any(|&q| {
                let n = p / q;
                (n - n.round()).abs() > 1e-8
            })
    });
    let horizon = 0.012 + 2. * plan.bands.iter().map(|b| b.window_s).fold(0.002, f64::max);
    let mut trends = Vec::<Vec<f64>>::new();
    let cap = (plan.cap / dt - 1e-7).ceil() as usize;
    let step = bin as f64 * dt;
    let step = known
        .filter(|&p| p >= 2. * step)
        .map_or(step, |p| p / (p / step).round());
    let mut boundary = Vec::<Vec<f64>>::new();
    let mut bins = 0;
    let mut discarded = 0;
    let mut partial = Vec::<Moments>::new();
    let mut watch = None;
    let mut monitored = vec![];
    let (mut input, mut y) = (0, 0);
    let mut unit = String::new();
    loop {
        let mut next = count + if count == 0 { 2 * width } else { width };
        if next + width > cap {
            next = cap;
        }
        let t = next as f64 * dt;
        plan.check_change(t)?;
        // Evaluate at the final complete observation tick. The same
        // intervals enter the sums in the same order for any chunk size.
        let end = (next - 1) as f64 * dt;
        let start = end - width as f64 * dt;
        let mut scan = Scan::default();
        let mut stats = Vec::<[Moments; 5]>::new();
        let mut dc = Moments::default();
        let mut mean = Moments::default();
        let mut extrema = [f64::INFINITY, f64::NEG_INFINITY];
        let mut first = None;
        let mut tick = count;
        while tick < next {
            tick = (tick + CHUNK_TICKS).min(next);
            let (new, segment) = stream.run(tick as f64 * dt, stop)?;
            stream = new;
            let w = &segment.wave;
            if watch.is_none() {
                watch = Some(Watch::new(w, limits, doc)?);
                let col = |name: &str| {
                    w.channels()
                        .iter()
                        .position(|c| c.name == name)
                        .ok_or_else(unavailable)
                };
                input = col(&before)?;
                y = col(output)?;
                monitored = vec![input, y, col(&s.selected.reference)?];
                for (id, p) in &doc.circuit().parts {
                    if p.kind() == PartKind::Capacitor {
                        monitored.push(col(&Channel::part_name(id, "V"))?);
                    }
                }
                monitored.sort_unstable();
                monitored.dedup();
                history.resize_with(monitored.len(), Vec::new);
                partial.resize_with(monitored.len(), Moments::default);
                unit = w.channels()[y].unit.clone();
            }
            let rows = boundary
                .iter()
                .map(Vec::as_slice)
                .chain(w.rows())
                .collect::<Vec<_>>();
            let through = rows.last().ok_or_else(unavailable)?[0];
            stats.resize_with(monitored.len(), Default::default);
            for (j, &i) in monitored.iter().enumerate() {
                let stat = &mut stats[j];
                stat[0].add(&rows, i, start, end, hann);
                for (k, v) in stat[1..].iter_mut().enumerate() {
                    let a = start + (k * quarter) as f64 * dt;
                    v.add(&rows, i, a, a + quarter as f64 * dt, hann);
                }
                let h = &mut history[j];
                loop {
                    let a = (discarded + h.len()) as f64 * step;
                    if a >= through {
                        break;
                    }
                    partial[j].add(&rows, i, a, a + step, hann);
                    if (discarded + h.len() + 1) as f64 * step > through
                        && !crate::same_clock_time((discarded + h.len() + 1) as f64 * step, through)
                    {
                        break;
                    }
                    h.push(std::mem::take(&mut partial[j]).read()[0]);
                }
            }
            let tail = &rows[rows.partition_point(|r| r[0] < start)..];
            if let Some(r) = tail.first() {
                first.get_or_insert(r[0]);
            }
            scan.push(
                watch.as_ref().unwrap(),
                tail.iter().copied().skip(usize::from(
                    tick > count + CHUNK_TICKS && tail.len() == rows.len(),
                )),
            );
            dc.add(&rows, input, start, end, false);
            mean.add(&rows, y, start, end, false);
            if variable {
                for r in tail {
                    extrema[0] = extrema[0].min(r[input]);
                    extrema[1] = extrema[1].max(r[input]);
                }
            }
            boundary = vec![rows.last().unwrap().to_vec()];
        }
        let mut delta = 0_f64;
        let mut rest = 0_f64;
        let mut projection = 0_f64;
        let mut raw_delta = 0_f64;
        trends.resize_with(monitored.len(), Vec::new);
        for (stat, trend) in stats.iter().zip(&mut trends) {
            let [avg, rms] = stat[0].read();
            let scale = avg.abs().max(rms).max(1e-6);
            let means = [1, 2, 3, 4].map(|j| stat[j].read()[0]);
            trend.push(avg);
            if trend.len() > 5 {
                trend.remove(0);
            }
            let change = span(&means) / scale;
            raw_delta = raw_delta.max(change);
            let tail = remaining(&means, scale);
            if (change >= 0.0006 || tail >= 0.01)
                && let Some(slope) = constant_slope(trend, scale, width as f64 * dt)
            {
                projection = projection.max(slope * horizon);
            } else {
                delta = delta.max(change);
                rest = rest.max(tail);
            }
        }
        let idx = monitored.iter().position(|&i| i == y).unwrap();
        for (j, &v) in history[idx]
            .iter()
            .enumerate()
            .skip(bins)
            .take(600 - trace.len())
        {
            trace.push([((discarded + j) as f64 + 0.5) * step, v])
        }
        // Keep only the last three searchable periods. The first 600
        // output bins for publication have their own bounded buffer.
        let keep = 3 * (MAX_PERIOD / step).ceil() as usize;
        let drop = history[idx].len().saturating_sub(keep);
        if drop > 0 {
            for h in &mut history {
                h.drain(..drop);
            }
            discarded += drop;
        }
        bins = history[idx].len();
        notify(Event::Startup {
            time: t,
            channel: output,
            unit: &unit,
            samples: &trace,
        });
        drift.push([t, raw_delta]);
        let ok = start + dt * 1.01 >= plan.last_change
            && delta < 0.0006
            && rest < 0.01
            && projection < 0.01;
        let stable = ok
            && last
            && !outside
            && !pulsed
            && known.is_none_or(|p| {
                let k = (p / step).round() as usize;
                end >= plan.last_change + p
                    && (k < 2
                        || history.iter().all(|h| {
                            if h.len() < k {
                                return false;
                            }
                            let cycle = &h[h.len() - k..];
                            span(cycle)
                                <= 0.0006 * (cycle.iter().sum::<f64>() / k as f64).abs().max(1e-6)
                        }))
            });
        last = ok;
        count = next;
        let ready = t >= plan.stop_time || crate::same_clock_time(t, plan.stop_time);
        let periodic = if outside {
            known
        } else if ready && !stable && start >= plan.last_change {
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
            continue;
        }
        // A known pulse is never DC. Without three matching cycles
        // expose the period and fixed choices, but do not allow forcing.
        let available = periodic.is_some() && !outside;
        let periodic = periodic.or_else(|| known.filter(|_| pulsed));
        let mut reasons = vec![];
        if periodic.is_some() {
            reasons.push("periodic")
        } else if !stable {
            reasons.push("unsettled")
        }
        let watch = watch.ok_or_else(unavailable)?;
        let (mut hit, mode) = scan.finish(&watch, dt);
        if !hit.is_empty() {
            let mut seen = std::collections::BTreeSet::new();
            hit.retain(|h| {
                let id = h["blockId"].as_str().unwrap();
                doc.circuit().parts[id].kind() != PartKind::Type2 || seen.insert(id.to_owned())
            });
            reasons.push("limit")
        }
        let [dc, rms] = dc.read();
        let peak = plan.peak.or_else(|| automatic(dc, rms));
        let loads = candidates
            .into_iter()
            .filter(|l| periodic.is_some_and(|p| (l.period - p).abs() < dt))
            .collect();
        let operating = Operating {
            from: first.ok_or_else(unavailable)?,
            to: t,
            channel: output.clone(),
            unit,
            mean: mean.read()[0],
            period_s: periodic,
            periodic_available: periodic.map(|_| available),
            loads,
            drift,
            projected_drift: (projection > 0.).then_some(projection),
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
                taper: variable && extrema.iter().any(|r| (r - dc).abs() > 0.01 * dc.abs()),
                limits: hit,
            },
            watch,
        ));
    }
}

#[test]
fn a_ramp_requires_four_consistent_changes() {
    assert!(constant_slope(&[1., 2., 3., 4.], 5., 0.002).is_none());
    assert!(constant_slope(&[1., 2., 2.99, 3.97, 4.94], 5., 0.002).is_none());
    assert_eq!(constant_slope(&[1., 2., 3., 4., 5.], 5., 0.002), Some(100.));
}

#[test]
fn scan_carries_zero_interval_and_limit_across_chunk_boundary() {
    let watch = Watch {
        limits: vec![(2, "PI".into(), 0., 1.)],
        coils: vec![(1, 1.)],
    };
    let rows = [
        [0., 1., 0.5],
        [0.25, 0., 0.5],
        [0.5, 0., 1.],
        [0.75, 1., 0.5],
    ];
    for split in 0..=rows.len() {
        let mut scan = Scan::default();
        for part in [&rows[..split], &rows[split..]] {
            scan.push(&watch, part.iter().map(|r| r.as_slice()));
        }
        let (hits, modes) = scan.finish(&watch, 0.25);
        assert_eq!(hits[0]["blockId"], "PI");
        assert!(modes == [Mode::Discontinuous]);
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
