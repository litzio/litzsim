use super::*;
use std::collections::BTreeMap;
use std::f64::consts::TAU;

pub type Z = [f64; 2];
pub type Lines = BTreeMap<String, [Z; 4]>;

#[derive(Default, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spectrum {
    pub spectrum: Lines,
    pub held_spectrum: Lines,
    pub residual_rms: BTreeMap<String, f64>,
}

pub(super) struct Window<'a> {
    pub hz: &'a [f64],
    pub from: f64,
    pub width: f64,
    pub hann: bool,
    pub dt: f64,
}

fn segment(f: f64, t: f64, h: f64, a: f64, b: f64, w: &Window) -> Z {
    let mut z = FourierWeights::segment(f, t, h, a, b);
    if w.hann {
        for side in [f - 1. / w.width, f + 1. / w.width] {
            let s = FourierWeights::segment(side, t, h, a, b);
            z[0] -= s[0] * 0.5;
            z[1] -= s[1] * 0.5;
        }
    }
    z
}

fn weight(t: f64, h: f64, w: &Window) -> f64 {
    if w.hann {
        segment(0., t - w.from, h, 1., 1., w)[0] / 2.
    } else {
        h
    }
}

// The PWM reads the command at its own edges, not at uniform analysis ticks.
// Fit the constant and excited lines at those instants, weighting each read
// by the time it remains active. Keep the actual (unclipped) first read time.
fn errors(reads: &[(f64, f64)], w: &Window) -> Vec<f64> {
    let end = w.from + w.width;
    let reads = &reads[..reads.partition_point(|x| x.0 < end)];
    let weights: Vec<_> = reads
        .iter()
        .enumerate()
        .map(|(i, &(at, _))| {
            let t = at.max(w.from);
            let next = reads.get(i + 1).map_or(end, |x| x.0);
            weight(t, (next - t).max(0.), w) / w.width
        })
        .collect();
    let mut residual: Vec<_> = reads.iter().map(|x| x.1).collect();
    let mut basis = vec![0.; reads.len()];
    // Weighted coordinate descent avoids a dense tones-by-reads matrix.
    // On an under-sampled trace only remove DC, never fit away all noise.
    let tones = if reads.len() > 2 * w.hz.len() + 1 {
        w.hz
    } else {
        &[]
    };
    for _ in 0..16 {
        let mut change: f64 = 0.;
        for k in 0..=2 * tones.len() {
            if k == 0 {
                basis.fill(1.);
            } else {
                let omega = TAU * tones[(k - 1) / 2];
                for (x, &(at, _)) in basis.iter_mut().zip(reads) {
                    let theta = omega * (at - w.from);
                    *x = if k % 2 == 1 { theta.cos() } else { theta.sin() };
                }
            }
            let mut sum = 0.;
            let mut norm = 0.;
            for ((&x, &e), &weight) in basis.iter().zip(&residual).zip(&weights) {
                sum += weight * x * e;
                norm += weight * x * x;
            }
            if norm <= f64::EPSILON {
                continue;
            }
            let correction = sum / norm;
            change = change.max(correction.abs());
            for (e, &x) in residual.iter_mut().zip(&basis) {
                *e -= x * correction;
            }
        }
        if change <= 1e-12 {
            break;
        }
    }
    residual
}

// Each sign owns its PWM clock. Merge updates before evaluating power;
// subtracting the powers of the individual traces loses their covariance.
pub(super) fn held(
    a: &[(f64, f64)],
    b: &[(f64, f64)],
    w: &Window,
    diagnose: bool,
) -> Option<(Vec<Z>, f64)> {
    let mut i = a
        .partition_point(|x| x.0 <= w.from || crate::same_clock_time(x.0, w.from))
        .checked_sub(1)?;
    let mut j = b
        .partition_point(|x| x.0 <= w.from || crate::same_clock_time(x.0, w.from))
        .checked_sub(1)?;
    let mut t = w.from;
    let end = t + w.width;
    let mut lines = vec![[0., 0.]; w.hz.len()];
    let offsets = (i, j);
    let deviations = diagnose.then(|| (errors(&a[i..], w), errors(&b[j..], w)));
    let mut power = 0.;
    while t < end {
        let x = a.get(i + 1).map_or(end, |p| p.0);
        let y = b.get(j + 1).map_or(end, |p| p.0);
        let next = x.min(y).min(end);
        let value = (a[i].1 - b[j].1) * 0.5;
        let h = next - t;
        for (&f, line) in w.hz.iter().zip(&mut lines) {
            let z = segment(f, t - w.from, h, value, value, w);
            line[0] += z[0] / w.width;
            line[1] += z[1] / w.width;
        }
        if let Some((ea, eb)) = &deviations {
            let e = (ea[i - offsets.0] - eb[j - offsets.1]) * 0.5;
            power += weight(t, h, w) * e * e;
        }
        i += usize::from(x == next);
        j += usize::from(y == next);
        t = next;
    }
    Some((lines, (power / w.width).max(0.).sqrt()))
}

// For coherent bins, advance a unit phasor for each sample. Restart the
// recurrence at short intervals to bound accumulated roundoff.
fn sampled(a: &[&[f64]], b: &[&[f64]], f: f64, w: &Window) -> Vec<Z> {
    let mut line = vec![[0., 0.]; a[0].len() - 1];
    let angle = -TAU * f * w.dt;
    let (s, c) = angle.sin_cos();
    let (mut u, mut v) = (1., 0.);
    for (i, (p, q)) in a.iter().zip(b).enumerate() {
        if i % 1024 == 0 {
            (v, u) = (angle * i as f64).sin_cos()
        }
        let weight = if w.hann {
            1. - (TAU * i as f64 / a.len() as f64).cos()
        } else {
            1.
        };
        let (re, im) = (u * weight, v * weight);
        for ((z, x), y) in line.iter_mut().zip(&p[1..]).zip(&q[1..]) {
            let d = x - y;
            z[0] += d * re;
            z[1] += d * im;
        }
        (u, v) = (u * c - v * s, u * s + v * c);
    }
    for z in &mut line {
        z[0] /= a.len() as f64;
        z[1] /= a.len() as f64
    }
    line
}

fn integrated(a: &[&[f64]], b: &[&[f64]], f: f64, w: &Window) -> Vec<Z> {
    let mut line = vec![[0., 0.]; a[0].len() - 1];
    for (p, q) in a.windows(2).zip(b.windows(2)) {
        let t = p[0][0];
        let h = p[1][0] - t;
        let left = t.max(w.from);
        let right = p[1][0].min(w.from + w.width);
        if right <= left {
            continue;
        }
        let l = (left - t) / h;
        let r = (right - t) / h;
        let x = segment(f, left - w.from, right - left, 1. - l, 1. - r, w);
        let y = segment(f, left - w.from, right - left, l, r, w);
        for (j, z) in line.iter_mut().enumerate() {
            let u = p[0][j + 1] - q[0][j + 1];
            let v = p[1][j + 1] - q[1][j + 1];
            for k in 0..2 {
                z[k] += (u * x[k] + v * y[k]) / (2. * w.width)
            }
        }
    }
    line
}

pub(super) fn project(
    out: &mut [Spectrum],
    pair: &[Segment],
    s: &Selection,
    w: &Window,
    slot: usize,
    feedback: Option<&Site>,
    edge_rows: bool,
) -> Result<(), Error> {
    let (a, b) = (&pair[0], &pair[1]);
    if edge_rows {
        // The two signs have different event times. Integrate separately
        // before differencing and retain duplicate (left/right) rows.
        let left = a.wave.rows().collect::<Vec<_>>();
        let right = b.wave.rows().collect::<Vec<_>>();
        let (lines, rms) = held(&a.holds, &b.holds, w, slot == 0).ok_or_else(unavailable)?;
        for ((&f, result), z) in w.hz.iter().zip(out.iter_mut()).zip(lines) {
            let mut values = vec![[0., 0.]; a.wave.channels().len() - 1];
            for (rows, sign) in [(&left, 1.), (&right, -1.)] {
                if rows.is_empty()
                    || rows[0][0] > w.from + w.dt * 1e-6
                    || rows.last().unwrap()[0] < w.from + w.width - w.dt * 1e-6
                {
                    return Err(unavailable());
                }
                for p in rows.windows(2) {
                    let t = p[0][0];
                    let h = p[1][0] - t;
                    let lo = t.max(w.from);
                    let hi = p[1][0].min(w.from + w.width);
                    if hi <= lo {
                        continue;
                    }
                    let l = (lo - t) / h;
                    let r = (hi - t) / h;
                    let x = segment(f, lo - w.from, hi - lo, 1. - l, 1. - r, w);
                    let y = segment(f, lo - w.from, hi - lo, l, r, w);
                    for (j, v) in values.iter_mut().enumerate() {
                        for k in 0..2 {
                            v[k] +=
                                sign * (p[0][j + 1] * x[k] + p[1][j + 1] * y[k]) / (2. * w.width)
                        }
                    }
                }
            }
            for (c, value) in a.wave.channels()[1..].iter().zip(values) {
                result.spectrum.entry(c.name.clone()).or_default()[slot] = value;
            }
            for (name, _) in s.signals.iter().filter(|(_, x)| x.sample_at.is_some()) {
                result.held_spectrum.entry(name.clone()).or_default()[slot] = z;
                if slot == 0 {
                    result.residual_rms.insert(name.clone(), rms);
                }
            }
        }
        return Ok(());
    }
    let left = startup::right_rows(&a.wave);
    let right = startup::right_rows(&b.wave);
    let channels = a.wave.channels();
    let n = (w.width / w.dt).round() as usize;
    if left.is_empty()
        || left.len() != right.len()
        || n == 0
        || left
            .iter()
            .zip(&right)
            .any(|(p, q)| !crate::same_clock_time(p[0], q[0]))
    {
        let mut e = unavailable();
        e.actual = Some(json!([left.len(), right.len(), w.from, w.width]));
        return Err(e);
    }
    let index = ((w.from - left[0][0]) / w.dt).round() as usize;
    let aligned = (n as f64 * w.dt - w.width).abs() < w.dt * 1e-6
        && left
            .get(index)
            .is_some_and(|r| (r[0] - w.from).abs() < w.dt * 1e-6);
    if (aligned && index + n > left.len())
        || (!aligned && (left[0][0] > w.from || left.last().unwrap()[0] < w.from + w.width))
    {
        return Err(unavailable());
    }
    for (&f, result) in w.hz.iter().zip(out.iter_mut()) {
        let line = if aligned {
            sampled(&left[index..index + n], &right[index..index + n], f, w)
        } else {
            integrated(&left, &right, f, w)
        };
        for (c, z) in channels[1..].iter().zip(line) {
            if !z.iter().all(|x| x.is_finite()) {
                return Err(unavailable());
            }
            result.spectrum.entry(c.name.clone()).or_default()[slot] = z;
        }
    }
    if slot == 0 {
        // A frequency command observed upstream of a PWM (feedback
        // injection) is continuous. There are no latch steps to remove.
        for (i, c) in channels.iter().enumerate().skip(1) {
            let Some(info) = s.signals.get(&c.name) else {
                continue;
            };
            if info.sample_at.is_some() || !matches!(info.kind, "frequency" | "phase") {
                continue;
            }
            let rms = if aligned
                && w.hann
                && w.hz[0] * w.width >= 1.999999
                && w.hz.windows(2).all(|v| (v[1] - v[0]) * w.width >= 1.999999)
            {
                // With one empty bin between lines (also next to DC),
                // Hann-weighted harmonics are orthogonal. Compute residual
                // power directly instead of fitting every sampled value.
                let mut dc = 0.;
                let mut power = 0.;
                for j in 0..n {
                    let x = (left[index + j][i] - right[index + j][i]) * 0.5;
                    let weight = 1. - (TAU * j as f64 / n as f64).cos();
                    dc += weight * x;
                    power += weight * x * x;
                }
                let signal = out
                    .iter()
                    .map(|r| {
                        let [x, y] = r.spectrum[&c.name][0];
                        (x * x + y * y) * 0.5
                    })
                    .sum::<f64>();
                (power / n as f64 - (dc / n as f64).powi(2) - signal)
                    .max(0.)
                    .sqrt()
            } else if aligned && !w.hann {
                let values = (index..index + n).map(|j| (left[j][i] - right[j][i]) * 0.5);
                let dc = values.clone().sum::<f64>() / n as f64;
                let ac = values.map(|x| (x - dc).powi(2)).sum::<f64>() / n as f64;
                let lines = out
                    .iter()
                    .map(|x| {
                        let [re, im] = x.spectrum[&c.name][0];
                        (re * re + im * im) * 0.5
                    })
                    .sum::<f64>();
                (ac - lines).max(0.).sqrt()
            } else {
                let start = left.partition_point(|x| x[0] <= w.from).saturating_sub(1);
                let values: Vec<_> = left[start..]
                    .iter()
                    .zip(&right[start..])
                    .take_while(|(x, _)| x[0] < w.from + w.width)
                    .map(|(x, y)| (x[0], 0.5 * (x[i] - y[i])))
                    .collect();
                let power = errors(&values, w)
                    .iter()
                    .enumerate()
                    .map(|(j, e)| {
                        let t = values[j].0.max(w.from);
                        let end = values.get(j + 1).map_or(w.from + w.width, |x| x.0);
                        weight(t, end - t, w) * e * e
                    })
                    .sum::<f64>();
                (power / w.width).max(0.).sqrt()
            };
            for result in out.iter_mut() {
                result.residual_rms.insert(c.name.clone(), rms);
            }
        }
    }
    if let Some(site) = feedback
        && let Some((lines, _)) = held(&a.holds, &b.holds, w, false)
    {
        for (result, z) in out.iter_mut().zip(lines) {
            result.held_spectrum.entry(site.channel()).or_default()[slot] = z;
        }
    }
    let mut sampled = s
        .signals
        .iter()
        .filter(|(_, info)| info.sample_at.is_some())
        .peekable();
    if sampled.peek().is_some() {
        let (lines, rms) = held(&a.holds, &b.holds, w, slot == 0).ok_or_else(unavailable)?;
        for (name, _) in sampled {
            for (result, z) in out.iter_mut().zip(&lines) {
                result.held_spectrum.entry(name.clone()).or_default()[slot] = *z;
                if slot == 0 {
                    result.residual_rms.insert(name.clone(), rms);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn only_unexplained_variation_counts_against_command_snr() {
    let w = Window {
        hz: &[3., 9.],
        from: 0.,
        width: 1.,
        hann: false,
        dt: 0.001,
    };
    let samples = |sign: f64, noise: f64| {
        (-1..111)
            .map(|i| {
                let t = (i as f64 + sign * 0.21) / 110.;
                (
                    t,
                    100000.
                        + sign
                            * ((TAU * 3. * t).sin()
                                + 2. * (TAU * 9. * t).cos()
                                + noise * (TAU * 14. * t).cos()),
                )
            })
            .collect::<Vec<_>>()
    };
    for noise in [0., 0.5] {
        let (z, rms) = held(&samples(1., noise), &samples(-1., noise), &w, true).unwrap();
        if noise == 0. {
            assert!(rms < 1e-9);
        } else {
            assert!(20. * (z[0][0].hypot(z[0][1]) / (rms * 2f64.sqrt())).log10() < 13.);
        }
    }
}

#[test]
fn asynchronous_holds_start_before_window_and_use_each_edge() {
    let w = Window {
        hz: &[1., 2.],
        from: 0.,
        width: 1.,
        hann: false,
        dt: 0.01,
    };
    let (z, _) = held(&[(-1., 0.), (0.25, 2.)], &[(-0.5, 0.), (0.5, 2.)], &w, true).unwrap();
    for (x, y) in z.iter().zip([
        [-1. / std::f64::consts::PI, -1. / std::f64::consts::PI],
        [0., 1. / std::f64::consts::PI],
    ]) {
        assert!((x[0] - y[0]).abs().max((x[1] - y[1]).abs()) < 1e-12);
    }
    assert!(held(&[], &[], &w, true).is_none());
}

impl Spectrum {
    pub(super) fn feedback(&self, site: &Site, hz: f64, r: &Reading) -> Value {
        let mut saved = json!(site);
        let h = std::f64::consts::PI * hz * site.period;
        let ratios = || {
            let u = self.spectrum.get(&site.reference)?;
            let y = self.held_spectrum.get(&site.channel())?;
            let mut q = [[0.; 2]; 4];
            for i in 0..4 {
                let [a, b] = u[i];
                let [c, d] = y[i];
                let (s, t) = h.sin_cos();
                let scale = h / (s * (a * a + b * b));
                let re = (c * a + d * b) * scale;
                let im = (d * a - c * b) * scale;
                q[i] = [re * t - im * s, im * t + re * s];
                if !q[i].iter().all(|v| v.is_finite()) {
                    return None;
                }
            }
            Some(q)
        };
        let mut reason = super::super::tuning::feedback::invalid(&json!(r), hz, site.period);
        if !r.trustworthy() {
            reason = Some("uncertainFeedback")
        }
        if let Some(q) = ratios() {
            let delta = |i: usize| (q[i][0] - q[i + 1][0]).hypot(q[i][1] - q[i + 1][1]);
            saved["q"] = json!({"re":q[0][0],"im":q[0][1]});
            saved["windowDelta"] = json!(delta(0).max(delta(2)));
        } else {
            reason = Some("missingMeasurement")
        }
        saved["valid"] = json!(reason.is_none());
        saved["reason"] = json!(reason);
        saved
    }
}
