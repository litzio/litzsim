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

// Traverse the union of the two time axes. At an event the preceding
// interval ends on the left limit and the next starts on the right limit.
// Interpolating each sign separately avoids smearing a duty-dependent edge.
fn intervals(
    a: &[&[f64]],
    b: &[&[f64]],
    from: f64,
    end: f64,
    w: &Window,
    mut visit: impl FnMut(f64, f64, &[f64], &[f64]),
) -> Result<(), Error> {
    let mut a = a.iter().copied();
    let mut b = b.iter().copied();
    let mut x = a.next().ok_or_else(unavailable)?;
    let mut y = b.next().ok_or_else(unavailable)?;
    let mut lo = from;
    if x[0].max(y[0]) > lo + w.dt * 1e-6 {
        return Err(unavailable());
    }
    let mut u = vec![0.; x.len() - 1];
    let mut v = u.clone();
    let mut p = a.next().ok_or_else(unavailable)?;
    let mut q = b.next().ok_or_else(unavailable)?;
    while lo < end && !crate::same_clock_time(lo, end) {
        while p[0] <= lo {
            x = p;
            p = a.next().ok_or_else(unavailable)?;
        }
        while q[0] <= lo {
            y = q;
            q = b.next().ok_or_else(unavailable)?;
        }
        let hi = p[0].min(q[0]).min(end);
        let at = |t: f64, z: &mut [f64]| {
            let l = (t - x[0]) / (p[0] - x[0]);
            let r = (t - y[0]) / (q[0] - y[0]);
            for (j, z) in z.iter_mut().enumerate() {
                let k = j + 1;
                *z = (x[k] + l * (p[k] - x[k]) - (y[k] + r * (q[k] - y[k]))) * 0.5;
            }
        };
        at(lo, &mut u);
        at(hi, &mut v);
        visit(lo, hi - lo, &u, &v);
        lo = hi;
    }
    Ok(())
}

// Only PWM updates (needed for the weighted residual fit) and the
// unmatched ends of the two time axes survive a solver chunk.
#[derive(Default)]
pub(super) struct Pair {
    pub holds: [Vec<(f64, f64)>; 2],
    tail: [Vec<Vec<f64>>; 2],
    through: Option<f64>,
    channels: Vec<Channel>,
    integrals: [Integral; 2],
}

#[derive(Default)]
struct Integral {
    values: Vec<Vec<Z>>,
    residuals: Vec<(usize, f64, f64)>,
}

impl Pair {
    pub fn push(
        &mut self,
        pair: &[Segment],
        s: &Selection,
        windows: &[Window; 2],
        offset: usize,
    ) -> Result<(), Error> {
        if self.through.is_none() {
            self.channels = pair[0].wave.channels()[1..].to_vec();
            self.integrals =
                std::array::from_fn(|i| Integral::new(&self.channels, s, &windows[i], offset + i));
        }
        let tail = std::mem::take(&mut self.tail);
        let rows: [Vec<_>; 2] = std::array::from_fn(|i| {
            let h = &mut self.holds[i];
            // The resumed solver includes the last hold from the preceding chunk.
            h.extend(
                pair[i]
                    .holds
                    .iter()
                    .skip(usize::from(!h.is_empty()))
                    .copied(),
            );
            tail[i]
                .iter()
                .map(Vec::as_slice)
                .chain(pair[i].wave.rows())
                .collect()
        });
        let end = rows[0].last().ok_or_else(unavailable)?[0]
            .min(rows[1].last().ok_or_else(unavailable)?[0]);
        for (w, integral) in windows.iter().zip(&mut self.integrals) {
            let lo = w.from.max(self.through.unwrap_or(w.from));
            let hi = end.min(w.from + w.width);
            if hi > lo {
                integral.add(&rows, lo, hi, w)?;
            }
        }
        for (src, dest) in rows.iter().zip(&mut self.tail) {
            let i = src.partition_point(|r| r[0] <= end).saturating_sub(1);
            dest.extend(src[i..].iter().map(|r| r.to_vec()));
        }
        self.through = Some(end);
        Ok(())
    }

    pub fn finish(
        &mut self,
        out: &mut [Spectrum],
        s: &Selection,
        windows: &[Window; 2],
        offset: usize,
        feedback: Option<&Site>,
    ) -> Result<(), Error> {
        for (i, w) in windows.iter().enumerate() {
            if self.through.is_none_or(|t| {
                t < w.from + w.width && !crate::same_clock_time(t, w.from + w.width)
            }) {
                return Err(unavailable());
            }
            let Integral { values, residuals } = std::mem::take(&mut self.integrals[i]);
            let channels = &self.channels;
            let [a, b] = &self.holds;
            let slot = offset + i;
            for (result, line) in out.iter_mut().zip(values) {
                for (c, [x, y]) in channels.iter().zip(line) {
                    if c.name.ends_with(Channel::TYPE2_PI) {
                        continue;
                    }
                    if !x.is_finite() || !y.is_finite() {
                        return Err(unavailable());
                    }
                    result.spectrum.entry(c.name.clone()).or_default()[slot] =
                        [x / w.width, y / w.width];
                }
            }
            for (i, dc, power) in residuals {
                let name = &channels[i].name;
                let signal = out
                    .iter()
                    .map(|r| {
                        let [x, y] = r.spectrum[name][0];
                        (x * x + y * y) * 0.5
                    })
                    .sum::<f64>();
                let rms = (power / w.width - (dc / w.width).powi(2) - signal)
                    .max(0.)
                    .sqrt();
                for result in out.iter_mut() {
                    result.residual_rms.insert(name.clone(), rms);
                }
            }
            if let Some(site) = feedback
                && let Some((lines, _)) = held(a, b, w, false)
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
                let (lines, rms) = held(a, b, w, slot == 0).ok_or_else(unavailable)?;
                for (name, _) in sampled {
                    for (result, z) in out.iter_mut().zip(&lines) {
                        result.held_spectrum.entry(name.clone()).or_default()[slot] = *z;
                        if slot == 0 {
                            result.residual_rms.insert(name.clone(), rms);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl Integral {
    fn new(channels: &[Channel], s: &Selection, w: &Window, slot: usize) -> Self {
        let values = vec![vec![[0., 0.]; channels.len()]; w.hz.len()];
        let residuals: Vec<_> = channels
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                slot == 0
                    && s.signals.get(&c.name).is_some_and(|x| {
                        x.sample_at.is_none() && matches!(x.kind, "frequency" | "phase")
                    })
            })
            .map(|(i, _)| (i, 0., 0.))
            .collect();

        Self { values, residuals }
    }
    fn add(&mut self, rows: &[Vec<&[f64]>; 2], lo: f64, hi: f64, w: &Window) -> Result<(), Error> {
        intervals(&rows[0], &rows[1], lo, hi, w, |lo, h, u, v| {
            for (i, dc, power) in &mut self.residuals {
                let (x, y) = (u[*i], v[*i]);
                let dt = weight(lo, h, w);
                *dc += dt * (x + y) / 2.;
                *power += dt * (x * x + x * y + y * y) / 3.;
            }
            for (z, &f) in self.values.iter_mut().zip(w.hz) {
                let mut basis = FourierWeights::basis(f, lo - w.from, h);
                if w.hann {
                    for side in [f - 1. / w.width, f + 1. / w.width] {
                        for (v, z) in
                            basis
                                .iter_mut()
                                .zip(FourierWeights::basis(side, lo - w.from, h))
                        {
                            v[0] -= z[0] * 0.5;
                            v[1] -= z[1] * 0.5;
                        }
                    }
                }
                let [x, y] = basis;
                for ((value, &a), &b) in z.iter_mut().zip(u).zip(v) {
                    value[0] += a * x[0] + b * y[0];
                    value[1] += a * x[1] + b * y[1];
                }
            }
        })
    }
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
