//! Tighten only the advancing, off-to-on voltage bracket.
use super::{Device, Error, passive_junction};

// Use the local rail span of two series junctions, not a remote bus.
// Include the forward drops even when the load voltage vanishes.
// If several paths meet, respect the smallest budget. Without a pair
// use the voltage across this junction at the start of the interval.
pub(super) fn limit(d: &Device, left: &[f64], devices: &[Device], junctions: &[usize]) -> f64 {
    let terminals = |d: &Device| {
        let (sign, vf) = passive_junction(d)?;
        Some(if sign > 0. {
            (d.p, d.n, vf)
        } else {
            (d.n, d.p, vf)
        })
    };
    let (a, k, vf) = terminals(d).expect("passive junction");
    let v = |node: Option<usize>| node.map_or(0., |i| left[i]);
    let span = junctions
        .iter()
        .filter_map(|&i| {
            let (p, n, other_vf) = terminals(&devices[i])?;
            if p == k && n != a {
                Some((v(a) - v(n)).abs() + vf + other_vf)
            } else if n == a && p != k {
                Some((v(p) - v(k)).abs() + vf + other_vf)
            } else {
                None
            }
        })
        .reduce(f64::min)
        .unwrap_or_else(|| d.voltage(left).abs() + vf);
    (span / 1600.).clamp(1e-6, 0.25)
}

// Fit the probe and two backward Euler half steps to a single decay.
// This predicts a trial time only. The advancing solve must verify it.
pub(super) fn estimate(h: f64, delta: f64, p: f64, s: f64, f: f64, limit: f64) -> Option<f64> {
    let r = 2. * delta / h;
    let y = (p - s) / ((f - s) * (r - 1.));
    let z = (y - 1.) / (1. - r * y);
    let e = f + (f - s) / z;
    let v = s + (s - e) * z;
    let t = h * (((v - e) / (-0.24 * limit - e)).sqrt() - 1.) / z;
    (z > 0. && e < 0. && v > 0. && t > 0. && t < h).then_some(t)
}

pub(super) fn failure(id: &str, at: f64, m: f64, limit: f64) -> Error {
    let mut error = Error::new(
        "simulationFailed",
        format!(
            "Forward crossing of {id} at {at} s exceeds the voltage limit: {} V > {limit} V",
            -m
        ),
    );
    error.target_id = Some(id.into());
    error.reason = Some("forwardRootResidual");
    error
}

pub(super) fn refine(
    id: &str,
    mut lo: (f64, f64),
    mut hi: (f64, f64),
    limit: f64,
    mut probe: bool,
    mut estimate: Option<f64>,
    mut evaluate: impl FnMut(f64) -> Result<f64, Error>,
) -> Result<f64, Error> {
    for iteration in 1..=32 {
        if hi.1 >= -limit {
            return Ok(hi.0);
        }
        let mid = lo.0.midpoint(hi.0);
        let mut t = if let Some(t) = estimate.take() {
            t
        } else if probe || iteration % 4 == 0 {
            mid
        } else {
            let fraction = lo.1 / (lo.1 - hi.1);
            lo.0 + (hi.0 - lo.0) * (fraction + 0.02 * (1. - fraction)).clamp(0.002, 0.998)
        };
        if !(lo.0 < t && t < hi.0) {
            t = mid;
        }
        if t == lo.0 || t == hi.0 {
            break;
        }
        let m = evaluate(t)?;
        if m < 0. {
            hi = (t, m);
        } else {
            lo = (t, m);
            probe = false;
        }
    }
    // Only two consecutive representable times with verified opposite
    // signs certify that no closer advancing endpoint exists. A startup
    // probe is not such an endpoint. Keep the absolute safety cap.
    let limit = if !probe && lo.1 >= 0. && lo.0.next_up() == hi.0 {
        limit.max(lo.1 - hi.1).min(0.25)
    } else {
        limit
    };
    if hi.1 < -limit {
        Err(failure(id, hi.0, hi.1, limit))
    } else {
        Ok(hi.0)
    }
}
