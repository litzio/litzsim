//! Interpolation seeds a measurement. Only a measured tone can supply a margin.
use super::super::{
    Direction, GainReference, contribution, crossing_direction, gain_margin, gain_offset,
    phase_level, phase_margin, phase_near,
};
use super::*;
use std::collections::BTreeSet;
use trial::{Request, Session};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Gain,
    Phase,
    Touch,
}
use Kind::*;

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Gain => "gain",
            Phase => "phase",
            Touch => "touch",
        }
    }
    fn residual(self, [g, phase]: [f64; 2], level: f64) -> f64 {
        if self == Phase {
            phase_near(phase, level) - level
        } else {
            gain_offset(g)
        }
    }
    fn margin(self, [g, phase]: [f64; 2], direction: Option<Direction>) -> f64 {
        if self == Phase {
            g.abs()
        } else {
            phase_margin(direction, phase)
        }
    }
    fn uncertainty(self, r: &Reading) -> Option<f64> {
        let i = usize::from(self == Phase);
        let [a, b] = r.window_delta?;
        Some(a[i].max(b[i]).max(r.size_delta?[i]))
    }
}

type Vertex = (f64, [f64; 2]);

fn turn(p: &[Vertex]) -> Option<f64> {
    let [(a, [x, _]), (b, [y, _]), (c, [z, _])] = *p else {
        return None;
    };
    if (x - y) * (z - y) < 0. || x * y <= 0. || y * z <= 0. || x == y && y == z {
        return None;
    }
    let (l, r) = ((a / b).ln(), (c / b).ln());
    let aa = ((x - y) / l - (z - y) / r) / (l - r);
    let bb = (x - y) / l - aa * l;
    let u = -bb / (2. * aa);
    let level = y + u * (bb + u * aa);
    (u > l && u < r && (level.abs() <= 0.2 || level * y <= 0.)).then(|| b * u.exp())
}

/// A cubic with opposite signs at its ends has either one or three roots
/// there. Split at derivative zeros and use it only if the seed is unique.
fn cubic(points: &[Vertex]) -> Option<f64> {
    let lo = points[1].0;
    let mut c = [0.; 4];
    for (i, &(f, [g, _])) in points.iter().enumerate() {
        let x = (f / lo).ln();
        let mut term = [g, 0., 0., 0.];
        for (j, &(other, _)) in points.iter().enumerate() {
            if i == j {
                continue;
            }
            let y = (other / lo).ln();
            for k in (0..4).rev() {
                term[k] = ((if k == 0 { 0. } else { term[k - 1] }) - term[k] * y) / (x - y);
            }
        }
        for k in 0..4 {
            c[k] += term[k]
        }
    }
    let value = |x: f64| c[0] + x * (c[1] + x * (c[2] + x * c[3]));
    let end = (points[2].0 / lo).ln();
    let mut split = vec![0., end];
    let d = c[2] * c[2] - 3. * c[3] * c[1];
    if d >= 0. && c[3] != 0. {
        for t in [-d.sqrt(), d.sqrt()] {
            let x = (t - c[2]) / (3. * c[3]);
            if x > 0. && x < end {
                split.push(x)
            }
        }
    }
    split.sort_by(f64::total_cmp);
    let mut parts = split.windows(2).filter(|p| value(p[0]) * value(p[1]) <= 0.);
    let p = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (mut a, mut b) = (p[0], p[1]);
    for _ in 0..48 {
        let mid = a.midpoint(b);
        if value(a) * value(mid) <= 0. {
            b = mid
        } else {
            a = mid
        }
    }
    Some(lo * a.midpoint(b).exp())
}

#[derive(Clone, Copy)]
struct Hit {
    f: f64,
    residual: f64,
    margin: f64,
    index: usize,
}

struct Candidate {
    id: usize,
    kind: Kind,
    lo: f64,
    hi: f64,
    a: f64,
    b: f64,
    slope: f64,
    next: f64,
    level: f64,
    direction: Option<Direction>,
    priority: f64,
    last: Option<Hit>,
    indices: Vec<usize>,
    range: Option<[f64; 2]>,
    diagnostic: Option<&'static str>,
}

fn fraction(a: f64, b: f64) -> f64 {
    if a == b { 0.5 } else { a / (a - b) }
}

impl Candidate {
    fn estimate(&self, i: usize) -> Value {
        json!({"id":format!("c{}",i+1),"kind":self.kind.name(),"direction":self.direction,"status":"estimated",
            "frequency_Hz":self.next,"range_Hz":null,"phaseMargin_deg":(self.kind==Gain).then_some(self.priority),
            "gainMargin_dB":(self.kind==Phase).then_some(self.priority),"pointIds":[],"marginPointId":null,
            "reasons":[],"diagnostic":null})
    }

    fn new(points: &[Vertex], i: usize, kind: Kind) -> Option<Self> {
        let (lo, x) = points[i];
        let (hi, mut y) = points[i + 1];
        y[1] = phase_near(y[1], x[1]);
        let level = phase_level(x[1], y[1]);
        // Keep both grid points on the same local turn. Wrapping them
        // separately around the level would make 0° look like ±180°.
        let (a, b) = if kind == Phase {
            (x[1] - level, y[1] - level)
        } else {
            (gain_offset(x[0]), gain_offset(y[0]))
        };
        if a * b > 0. {
            return None;
        }
        // Count a zero shared by two adjacent brackets just once.
        if a == 0. && i > 0 {
            return None;
        }
        let direction = crossing_direction(
            a,
            b,
            points[i + 2..].iter().map(|p| kind.residual(p.1, level)),
        );
        let slope = (b - a) / (hi / lo).ln();
        let t = fraction(a, b);
        let mut next = lo * (hi / lo).powf(t);
        if kind == Gain
            && slope.abs() < 1.
            && i > 0
            && i + 2 < points.len()
            && let Some(f) = cubic(&points[i - 1..=i + 2])
        {
            next = f
        }
        Some(Self {
            id: 0,
            kind,
            lo,
            hi,
            a,
            b,
            slope,
            next,
            level,
            direction,
            priority: kind.margin(
                [x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t],
                direction,
            ),
            last: None,
            indices: vec![],
            range: None,
            diagnostic: None,
        })
    }

    fn observed(&self, v: [f64; 2]) -> (f64, f64) {
        (
            self.kind.residual(v, self.level),
            self.kind.margin(v, self.direction),
        )
    }

    fn narrow(&mut self, index: usize, f: f64, r: &Reading) -> bool {
        self.indices.push(index);
        let Some(v) = r.values() else {
            self.diagnostic = Some("missingMeasurement");
            return true;
        };
        if self.slope == 0. {
            self.diagnostic = Some("unresolved");
            return true;
        }
        let (residual, margin) = self.observed(v);
        let last = self.last.replace(Hit {
            f,
            residual,
            margin,
            index,
        });
        let (x, y) = last.map(|z| (z.f, z.residual)).unwrap_or_else(|| {
            if (f / self.lo).ln().abs() <= (f / self.hi).ln().abs() {
                (self.lo, self.a)
            } else {
                (self.hi, self.b)
            }
        });
        let delta = (f / x).ln();
        let local = (residual - y) / delta;
        let ratio = local / self.slope;
        let slope = if delta.abs() > 0.0001 && ratio > 0.2 && ratio < 5. {
            local
        } else {
            self.slope
        };
        if self.a * residual > 0. {
            self.lo = f;
            self.a = residual
        } else {
            self.hi = f;
            self.b = residual
        }
        if let Some(old) = last
            && ((residual / slope).abs() < 0.001
                || ((f / old.f - 1.).abs() < 0.001 && (margin - old.margin).abs() < 0.1))
        {
            let radius = self.kind.uncertainty(r).unwrap() / slope.abs();
            if radius > 0.005 {
                if self.kind == Phase {
                    self.diagnostic = Some("uncertain")
                } else {
                    self.range = Some([f * (-radius).exp(), f * radius.exp()])
                }
            }
            return true;
        }
        if self.indices.len() >= 5 {
            self.diagnostic = Some("unresolved");
            return true;
        }
        self.next = f * (-residual / slope).exp();
        if residual != 0. && !(self.lo < self.next && self.next < self.hi) {
            self.next = self.lo * (self.hi / self.lo).powf(fraction(self.a, self.b));
        }
        false
    }
}

fn observe(
    session: &Session,
    targets: &[f64],
    source: &'static str,
    out: &mut ResultSet,
) -> Result<Vec<usize>, Error> {
    let tones = targets
        .iter()
        .map(|&f| {
            if let Some(p) = session.period {
                return ([f], 2. * p);
            }
            let cycles = (0.0015 * f).round_ties_even().max(1.);
            let cycles = if session.start.taper {
                cycles * 2.
            } else {
                cycles
            };
            ([f], cycles / f)
        })
        .collect::<Vec<_>>();
    let requests = tones
        .iter()
        .map(|(hz, w)| Request {
            hz,
            width: *w,
            source,
            band: None,
        })
        .collect::<Vec<_>>();
    let mut indices = vec![];
    for mut sample in session.batch(&requests)? {
        indices.push(out.extra.len());
        sample.id = format!("x{}", out.extra.len() + 1);
        out.extra.push(sample)
    }
    Ok(indices)
}

fn publish(
    out: &mut ResultSet,
    candidate: Option<&Candidate>,
    indices: &[usize],
    hit: Option<Hit>,
    range: Option<[f64; 2]>,
    diagnostic: Option<&str>,
    read: &impl Fn(&Sample) -> Reading,
) {
    let slot = candidate.map(|c| c.id);
    let kind = candidate.map_or(Touch, |c| c.kind);
    let direction = candidate.and_then(|c| c.direction);
    let mut reasons = BTreeSet::new();
    let mut diagnostic = diagnostic;
    for &i in indices {
        let r = read(&out.extra[i]);
        if !r.trustworthy() {
            diagnostic.get_or_insert("unresolved");
        }
        reasons.extend(r.reasons);
    }
    let hit = hit.filter(|_| diagnostic.is_none());
    let status = if hit.is_none() {
        "unchecked"
    } else if range.is_some() {
        "range"
    } else {
        "confirmed"
    };
    let index = slot.unwrap_or(out.crossings.len());
    let mut value = json!({
        "id":format!("c{}",index+1),"kind":kind.name(),"direction":direction,"status":status,
        "diagnostic":diagnostic,"reasons":reasons,"frequency_Hz":hit.filter(|_|range.is_none()).map(|x|x.f),
        "range_Hz":range.filter(|_|hit.is_some()),"phaseMargin_deg":hit.filter(|_|kind==Gain).map(|x|x.margin),
        "gainMargin_dB":hit.filter(|_|kind==Phase).map(|x|x.margin),
        "pointIds":indices.iter().map(|&i|&out.extra[i].id).collect::<Vec<_>>(),
        "marginPointId":hit.map(|h|&out.extra[h.index].id)
    });
    if kind == Phase
        && let Some(h) = hit
    {
        value["gainMarginForDecrease"] = json!(
            read(&out.extra[h.index])
                .gain
                .map(|g| gain_margin(g, false).1)
        );
    }
    if let Some(i) = slot {
        out.crossings[i] = value
    } else {
        out.crossings.push(value)
    }
}

pub(super) fn summary(rows: &[Value], initial: &str) -> Value {
    let mut v = json!({});
    for (kind, prefix, freq, field) in [
        (Gain, "phaseMargin", "gainCrossover_Hz", "phaseMargin_deg"),
        (Phase, "gainMargin", "phaseCrossover_Hz", "gainMargin_dB"),
    ] {
        let mut status = initial;
        let mut best = None;
        if initial == "none" {
            for row in rows
                .iter()
                .filter(|x| x["kind"] == kind.name() || kind == Gain && x["kind"] == "touch")
            {
                if row["status"] == "unchecked" || row["status"] == "estimated" {
                    status = "unchecked";
                    best = None;
                    break;
                }
                let score = |r: &Value| {
                    r[field]
                        .as_f64()
                        .map(|m| if kind == Phase { m.abs() } else { m })
                };
                if best.is_none_or(|b: &Value| score(row) < score(b)) {
                    status = row["status"].as_str().unwrap();
                    best = Some(row)
                }
            }
        }
        v[format!("{prefix}Status")] = json!(status);
        let b = best.unwrap_or(&Value::Null);
        v[format!("{prefix}Id")] = b["id"].clone();
        v[freq] = b["frequency_Hz"].clone();
        if status == "range" {
            v[format!("{}Range_Hz", freq.trim_end_matches("_Hz"))] = b["range_Hz"].clone();
        }
        v[field] = b[field].clone();
        if kind == Phase {
            v["gainMarginForDecrease"] = b["gainMarginForDecrease"].clone();
        }
    }
    v
}

fn candidates(points: &[Vertex]) -> Vec<Candidate> {
    let mut pending = vec![];
    for kind in [Gain, Phase] {
        for i in 0..points.len() - 1 {
            if let Some(c) = Candidate::new(points, i, kind) {
                pending.push(c)
            }
        }
    }
    pending.sort_by(|a, b| a.priority.total_cmp(&b.priority));
    pending
}
fn estimates(points: &[Vertex], offset: usize) -> Vec<Value> {
    candidates(points)
        .iter()
        .enumerate()
        .map(|(i, c)| c.estimate(i + offset))
        .collect()
}
pub(super) fn grid_estimates(out: &ResultSet, s: &Selection) -> Vec<Value> {
    let Some(pair) = s.responses.iter().find(|p| p.loop_gain) else {
        return vec![];
    };
    let v: Option<Vec<_>> = out
        .rows
        .iter()
        .map(|r| Some((r.hz, r.project(s, pair).values()?)))
        .collect();
    v.map_or_else(Vec::new, |points| estimates(&points, 0))
}
pub(super) fn locate(
    session: &Session,
    out: &mut ResultSet,
    notify: &mut impl FnMut(Event),
) -> Result<(), Error> {
    let s = session.plan.selection;
    let Some(pair) = s.responses.iter().find(|x| x.loop_gain) else {
        return Ok(());
    };
    if out.rows.len() < 2 {
        return Ok(());
    }
    let read = |row: &Sample| row.project(s, pair);
    resolve(out, notify, read, |targets, source, out| {
        observe(session, targets, source, out)
    })
}

fn resolve(
    out: &mut ResultSet,
    notify: &mut impl FnMut(Event),
    read: impl Fn(&Sample) -> Reading,
    mut measure: impl FnMut(&[f64], &'static str, &mut ResultSet) -> Result<Vec<usize>, Error>,
) -> Result<(), Error> {
    let mut points = vec![];
    let mut clean = true;
    for row in &out.rows {
        let r = read(row);
        let Some(v) = r.values() else { return Ok(()) };
        clean &= r.trustworthy();
        points.push((row.hz, v));
    }
    let turns = points.windows(3).filter_map(turn).collect::<Vec<_>>();
    if !turns.is_empty() {
        out.crossings = estimates(&points, 0);
        notify(Event::Crossings(out));
        out.crossings.clear();
    }
    for group in turns.chunks(2) {
        for index in measure(group, "turn", out)? {
            let row = &out.extra[index];
            let r = read(row);
            if let Some(v) = r.values()
                && v[0] != 0.
                && !points.iter().any(|x| x.0 == row.hz)
            {
                points.push((row.hz, v))
            }
            if r.gain
                .is_none_or(|x| x.abs() <= Gain.uncertainty(&r).unwrap_or(0.).max(0.001))
            {
                publish(
                    out,
                    None,
                    &[index],
                    None,
                    None,
                    Some("possibleTouch"),
                    &read,
                );
            }
        }
        let n = out.crossings.len();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.crossings.extend(estimates(&points, n));
        notify(Event::Crossings(out));
        out.crossings.truncate(n);
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut pending = candidates(&points);
    for c in &mut pending {
        c.id = out.crossings.len();
        out.crossings.push(c.estimate(c.id));
    }
    out.remaining = Some(pending.len());
    notify(Event::Crossings(out));
    while !pending.is_empty() {
        let targets = pending.iter().take(2).map(|c| c.next).collect::<Vec<_>>();
        let mut index = 0;
        for i in measure(&targets, "cross", out)? {
            let row = &out.extra[i];
            if !pending[index].narrow(i, row.hz, &read(row)) {
                index += 1;
                continue;
            }
            let mut c = pending.remove(index);
            if let Some(ends) = c.range {
                if ends[0] < points[0].0 || ends[1] > points.last().unwrap().0 {
                    c.diagnostic = Some("uncertain")
                } else {
                    for j in measure(&ends, "range", out)? {
                        c.indices.push(j);
                        let row = &out.extra[j];
                        if let Some(v) = read(row).values() {
                            let (residual, margin) = c.observed(v);
                            if margin < c.last.unwrap().margin {
                                c.last = Some(Hit {
                                    f: row.hz,
                                    residual,
                                    margin,
                                    index: j,
                                })
                            }
                        } else {
                            c.diagnostic = Some("missingMeasurement")
                        }
                    }
                }
            }
            publish(
                out,
                Some(&c),
                &c.indices,
                c.last,
                c.range,
                c.diagnostic,
                &read,
            );
        }
        out.remaining = Some(pending.len());
        notify(Event::Crossings(out));
    }
    // For a settled measurement the loop itself is the reference.
    // Otherwise decide the sign only after both directions are known.
    if out
        .reasons
        .iter()
        .any(|r| matches!(*r, "periodic" | "limit"))
    {
        let count = out
            .crossings
            .iter()
            .filter(|c| c["kind"] == "phase" && c["gainMarginForDecrease"] == true)
            .map(|c| contribution(Direction::from_value(&c["direction"]), 1.))
            .sum();
        if GainReference::Unverified.negative(count) {
            for c in &mut out.crossings {
                if let Some(m) = c["gainMargin_dB"].as_f64() {
                    c["gainMargin_dB"] = json!(-m.abs());
                    c["gainMarginForDecrease"] = json!(false);
                }
            }
        }
    }
    if clean {
        out.summary = summary(&out.crossings, "none")
    }
    Ok(())
}

#[test]
fn no_double_count_at_a_measured_zero_or_a_phase_wrap() {
    let points = [(1., [1., -1.]), (2., [0., 1.]), (3., [-1., 2.])];
    assert!(Candidate::new(&points, 0, Gain).is_some());
    assert!(Candidate::new(&points, 1, Gain).is_none());
    assert!(Candidate::new(&points, 0, Phase).is_none());
    let turn_at = turn(&[(1., [1., 0.]), (2., [0.01, 0.]), (4., [1., 0.])]).unwrap();
    assert!((turn_at - 2.).abs() < 1e-10);
}

#[test]
fn follow_up_measurements_determine_range_minimum_and_unresolved_touch() {
    let sample = |hz, gain, phase| Sample {
        hz,
        reading: Reading {
            gain: Some(gain),
            phase: Some(phase),
            size_delta: Some([0.02, 0.]),
            window_delta: Some([[0.; 2]; 2]),
            ..Default::default()
        },
        ..Default::default()
    };
    for touch in [false, true] {
        let mut out = ResultSet {
            rows: if touch {
                vec![
                    sample(1., -1., -120.),
                    sample(2., -0.01, -120.),
                    sample(4., -1., -120.),
                ]
            } else {
                vec![sample(1., 1., -120.), sample(4., -1., -120.)]
            },
            ..Default::default()
        };
        resolve(
            &mut out,
            &mut |_| {},
            |x| x.reading.clone(),
            |targets, source, out| {
                let n = out.extra.len();
                for &f in targets {
                    let mut row = sample(
                        f,
                        0.,
                        if source == "range" && f > 2. {
                            -125.
                        } else {
                            -120.
                        },
                    );
                    row.id = format!("x{}", out.extra.len() + 1);
                    out.extra.push(row)
                }
                Ok((n..out.extra.len()).collect())
            },
        )
        .unwrap();
        let c = &out.crossings[0];
        if touch {
            assert_eq!(c["diagnostic"], "possibleTouch");
            assert_eq!(out.summary["phaseMarginStatus"], "unchecked");
            assert!(out.summary["phaseMargin_deg"].is_null());
        } else {
            assert_eq!(out.summary["phaseMarginStatus"], "range");
            assert_eq!(out.summary["phaseMargin_deg"], 55.);
            assert_eq!(c["marginPointId"], "x4");
            assert_eq!(
                out.summary["gainCrossoverRange_Hz"],
                json!([out.extra[2].hz, out.extra[3].hz])
            );
            assert!(out.summary["gainCrossover_Hz"].is_null());
        }
    }
}

#[test]
fn measured_and_interpolated_margins_share_crossing_direction() {
    use super::super::{Point, response};
    // Log-linear traces give the same crossings by interpolation and
    // direct verification. Only wrapped phases reach the sweep.
    for (trace, pm, gm) in [
        (&[(1., -181.), (-1., -181.)][..], Some(-1.), None),
        (&[(1., -160.), (-1., -240.)], Some(-20.), Some(0.5)),
        (&[(-1., 20.), (1., 30.), (-1., -130.)], Some(130.), None),
        // The first of two falling crossings is nearer to 0 dB.
        (
            &[
                (1., -100.),
                (2., -260.),
                (3., -420.),
                (4., -500.),
                (5., -580.),
            ],
            None,
            Some(1.5),
        ),
        (&[(1., 80.), (2., 170.), (3., 190.)], None, Some(2.5)),
        (
            &[(-1., 80.), (1., 100.), (2., 200.), (-2., 260.)],
            Some(50.),
            Some(1.8),
        ),
        (&[(0., 179.), (1., 179.)], Some(1.), None),
        (&[(-1., 179.), (0., 179.), (-1., 179.)], Some(-1.), None),
        (
            &[(1., -190.), (2., -170.), (-2., -150.)],
            Some(20.),
            Some(1.5),
        ),
        (
            &[(1., -170.), (-1., -190.), (2., -160.)],
            Some(0.),
            Some(0.),
        ),
    ] {
        let sample = |hz, gain, phase: f64| Sample {
            hz,
            reading: Reading {
                gain: Some(gain),
                phase: Some(180. - (180. - phase).rem_euclid(360.)),
                size_delta: Some([0.; 2]),
                window_delta: Some([[0.; 2]; 2]),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut out = ResultSet {
            rows: trace
                .iter()
                .enumerate()
                .map(|(j, &(g, p))| sample(4f64.powi(j as i32), g, p))
                .collect(),
            ..Default::default()
        };
        let mut expected = response(
            out.rows.iter().map(|row| {
                Some(Point {
                    hz: row.hz,
                    gain_db: row.reading.gain.unwrap(),
                    phase_deg: row.reading.phase.unwrap(),
                    warned: false,
                })
            }),
            true,
        );
        expected.compare_gain(GainReference::Settled(expected.count()));
        assert_eq!(expected.summary.phase_margin, pm);
        assert_eq!(expected.summary.gain_margin, gm);
        resolve(
            &mut out,
            &mut |_| {},
            |row| row.reading.clone(),
            |targets, _, out| {
                let start = out.extra.len();
                for &f in targets {
                    let t = f.log2() / 2.;
                    let i = (t as usize).min(trace.len() - 2);
                    let (a, x) = trace[i];
                    let (b, y) = trace[i + 1];
                    let u = t - i as f64;
                    out.extra.push(sample(f, a + (b - a) * u, x + (y - x) * u));
                }
                Ok((start..out.extra.len()).collect())
            },
        )
        .unwrap();
        assert_eq!(
            out.crossings.len(),
            expected.gain_crossings.len() + expected.phase_crossings.len()
        );
        let summary = json!(expected.summary);
        if gm == Some(1.8) {
            assert_eq!(summary["gainMarginForDecrease"], true);
        }
        assert_eq!(
            out.summary["gainMarginForDecrease"],
            summary["gainMarginForDecrease"]
        );
        for (kind, hits) in [
            ("gain", expected.gain_crossings),
            ("phase", expected.phase_crossings),
        ] {
            for hit in hits {
                let row = out
                    .crossings
                    .iter()
                    .find(|c| {
                        c["kind"] == kind
                            && c["frequency_Hz"]
                                .as_f64()
                                .is_some_and(|hz| (hz - hit.hz).abs() < 1e-8)
                    })
                    .unwrap();
                assert_eq!(row["direction"], json!(hit.direction));
            }
        }
        for key in [
            "phaseMargin_deg",
            "gainMargin_dB",
            "gainCrossover_Hz",
            "phaseCrossover_Hz",
        ] {
            if let Some(x) = summary[key].as_f64() {
                assert!(
                    (out.summary[key].as_f64().unwrap() - x).abs() < 1e-9,
                    "{trace:?} {key}"
                );
            } else {
                assert!(out.summary[key].is_null());
            }
        }
    }
}
