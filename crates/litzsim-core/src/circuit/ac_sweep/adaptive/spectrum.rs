use super::*;
use crate::waves::FourierWeights;
use solver::ac::Segment;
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

// Each sign owns its PWM clock. Merge updates before evaluating power;
// subtracting the powers of the individual traces loses their covariance.
fn held(a: &[(f64, f64)], b: &[(f64, f64)], w: &Window) -> Option<(Vec<Z>, f64)> {
    let mut i = a
        .partition_point(|x| x.0 <= w.from || crate::same_clock_time(x.0, w.from))
        .checked_sub(1)?;
    let mut j = b
        .partition_point(|x| x.0 <= w.from || crate::same_clock_time(x.0, w.from))
        .checked_sub(1)?;
    let mut t = w.from;
    let end = t + w.width;
    let mut lines = vec![[0., 0.]; w.hz.len()];
    let mut dc = 0.;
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
        let weight = if w.hann {
            segment(0., t - w.from, h, 1., 1., w)[0] / 2.
        } else {
            h
        };
        dc += weight * value;
        power += weight * value * value;
        i += usize::from(x == next);
        j += usize::from(y == next);
        t = next;
    }
    let mut residual = power / w.width - (dc / w.width).powi(2);
    for z in &lines {
        residual -= 0.5 * (z[0] * z[0] + z[1] * z[1])
    }
    Some((lines, residual.max(0.).sqrt()))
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
) -> Result<(), Error> {
    let (a, b) = (&pair[0], &pair[1]);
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
    let mut sampled = s
        .signals
        .iter()
        .filter(|(_, info)| info.sample_at.is_some())
        .peekable();
    if sampled.peek().is_some() {
        let (lines, rms) = held(&a.holds, &b.holds, w).ok_or_else(unavailable)?;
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
fn asynchronous_holds_start_before_window_and_use_each_edge() {
    let w = Window {
        hz: &[1., 2.],
        from: 0.,
        width: 1.,
        hann: false,
        dt: 0.01,
    };
    let (z, _) = held(&[(-1., 0.), (0.25, 2.)], &[(-0.5, 0.), (0.5, 2.)], &w).unwrap();
    for (x, y) in z.iter().zip([
        [-1. / std::f64::consts::PI, -1. / std::f64::consts::PI],
        [0., 1. / std::f64::consts::PI],
    ]) {
        assert!((x[0] - y[0]).abs().max((x[1] - y[1]).abs()) < 1e-12);
    }
    assert!(held(&[], &[], &w).is_none());
}
