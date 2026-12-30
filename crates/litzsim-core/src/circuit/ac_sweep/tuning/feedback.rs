//! Fixed-phase, single-rate PI loop. U is the continuous signal just after
//! injection. X is its sampled value, before the hold. Q = X/U.
use super::*;
use serde_json::Value;

// Limit amplification of measurement errors to 5x. Reserve roughly 0.26 dB
// and 1.72 degrees for uncertainty in the denominator (first order).
const MIN_DENOMINATOR: f64 = 0.20;
const MAX_UNCERTAINTY: f64 = 0.03;

#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::circuit::ac_sweep) struct Site {
    pub sampler: String,
    pub pi: String,
    pub pwm: String,
    #[serde(rename = "period_s")]
    pub period: f64,
    pub position: f64,
    pub reference: String,
    pub output: String,
}

fn only<'a>(graph: &Graph<'a>, id: &str) -> Option<&'a str> {
    let &[node] = graph.get(id)?.as_slice() else {
        return None;
    };
    Some(node)
}

impl Site {
    pub(super) fn find(paths: &Paths<'_>, injection: &str) -> Option<Self> {
        if paths.advisory != Some("sampledRipple") {
            return None;
        }
        let parts = &paths.circuit.parts;
        let Links {
            upstream,
            downstream,
            ..
        } = paths.links;
        let sensor = only(upstream, injection)?;
        let sampler = only(downstream, injection)?;
        if !parts[sensor].kind().is_sensor() || parts[sampler].kind() != PartKind::Sampler {
            return None;
        }
        let SampleTiming::Pwm { pwm, position } = parts[sampler].sample_timing(sampler).ok()??
        else {
            return None;
        };
        let sum = only(downstream, sampler)?;
        let pi = only(downstream, sum)?;
        // The other input must not contribute an independent AC component.
        let inputs = upstream.get(sum)?;
        if parts[sum].kind() != PartKind::Sum
            || inputs.len() != 2
            || inputs
                .iter()
                .filter(|&&s| parts[s].kind() == PartKind::Constant)
                .count()
                != 1
            || parts[pi].kind() != PartKind::Pi
            || only(downstream, pi)? != pwm
            || parts[&pwm].kind() != PartKind::DutyPwm
            || exclusion(paths, injection, pi, &parts[pi]).is_some()
        {
            return None;
        }
        let period = *paths.periods.get(sampler)?;
        for node in [pi, pwm.as_str()] {
            if !clock_matches(period, *paths.periods.get(node)?) {
                return None;
            }
        }
        // Inherited PI timing, or one explicit tick on this same PWM.
        if let Some(clock) = parts[pi].sample_timing(pi).ok()?
            && !matches!(clock, SampleTiming::Pwm {pwm: ref source,..} if source==&pwm)
        {
            return None;
        }
        if paths.periods.keys().any(|&id| {
            ![sampler, pi, pwm.as_str()].contains(&id)
                && reaches(&paths.links.edges, injection, id, None)
                && reaches(&paths.links.edges, id, injection, None)
        }) {
            return None;
        }
        Some(Self {
            sampler: sampler.into(),
            pi: pi.into(),
            pwm,
            period,
            position,
            reference: format!("{injection}_out"),
            output: format!("{injection}_in"),
        })
    }

    pub fn channel(&self) -> String {
        Channel::part_name(&self.sampler, "out")
    }

    pub(super) fn correct(
        &self,
        row: &Value,
        point: &mut Point,
        ratio: &FrequencyRatio,
    ) -> Result<(), &'static str> {
        let saved = &row["sampledFeedback"];
        if saved.is_null() {
            return Err("missingSampledFeedback");
        }
        if serde_json::from_value::<Site>(saved.clone()).ok().as_ref() != Some(self) {
            return Err("feedbackMismatch");
        }
        if let Some(reason) = invalid(row, point.hz, self.period) {
            return Err(reason);
        }
        if saved["valid"] != true {
            return Err(match saved["reason"].as_str() {
                Some("missingHalfWindow") => "missingHalfWindow",
                Some("missingMeasurement") => "missingMeasurement",
                Some("nonFinite") => "nonFinite",
                _ => "invalidSampledFeedback",
            });
        }
        let q: Fundamental =
            serde_json::from_value(saved["q"].clone()).map_err(|_| "invalidSampledFeedback")?;
        let delta = saved
            .get("windowDelta")
            .unwrap_or(&saved["halfWindowDelta"])
            .as_f64()
            .filter(|v| *v >= 0.)
            .ok_or("missingHalfWindow")?;
        let mag = 10f64.powf(ratio.gain_db.ok_or(ratio.status)? / 20.);
        let (sin, cos) = ratio.phase_deg.ok_or(ratio.status)?.to_radians().sin_cos();
        // D = 1 + (r - 1)(1 - Q). The point already includes r.
        let (x, y) = (mag * cos - 1., mag * sin);
        let re = 1. + x * (1. - q.re) + y * q.im;
        let im = y * (1. - q.re) - x * q.im;
        let d = re.hypot(im);
        if !d.is_finite() {
            return Err("nonFinite");
        }
        if d < MIN_DENOMINATOR {
            return Err("smallFeedbackDenominator");
        }
        if x.hypot(y) * delta / d > MAX_UNCERTAINTY {
            return Err("uncertainFeedback");
        }
        point.gain_db -= 20. * d.log10();
        point.phase_deg -= im.atan2(re).to_degrees();
        Ok(())
    }
}

pub(in crate::circuit::ac_sweep) fn invalid(
    row: &Value,
    hz: f64,
    period: f64,
) -> Option<&'static str> {
    if hz * period >= 0.5 {
        return Some("feedbackNyquist");
    }
    [
        "clipped",
        "unsettled",
        "weakResponse",
        "weakReference",
        "sparseSamples",
        "weakCommand",
    ]
    .into_iter()
    .find(|code| {
        row["warnings"]
            .as_array()
            .is_some_and(|w| w.iter().any(|v| v == *code))
    })
}
