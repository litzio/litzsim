use super::{Candidate, Compensator, Point, Target, request::failure, response};
use crate::circuit::{Operation, expression::Expression, facts::OriginIndex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    #[serde(rename = "frequency_Hz")]
    pub hz: f64,
    #[serde(rename = "phaseMargin_deg", skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
}

/// Between adjacent clean samples, using the unwrapped phase of the full sweep.
pub(super) fn between(a: (Point, f64), b: (Point, f64), hz: f64) -> (f64, f64) {
    let ((a, p), (b, q)) = (a, b);
    let t = (hz / a.hz).ln() / (b.hz / a.hz).ln();
    (a.gain_db + t * (b.gain_db - a.gain_db), p + t * (q - p))
}

pub(super) fn interpolate(points: &[Option<Point>], hz: f64) -> Result<(f64, f64), Value> {
    let phases = response(points.iter().copied(), true).phases;
    let mut previous: Option<(Point, f64)> = None;
    for (&point, phase) in points.iter().zip(phases) {
        let Some((b, q)) = point.zip(phase).filter(|(p, _)| !p.warned) else {
            previous = None;
            continue;
        };
        if hz == b.hz {
            return Ok((b.gain_db, q));
        }
        if let Some((a, p)) = previous
            && a.hz < hz
            && hz < b.hz
        {
            return Ok(between((a, p), (b, q), hz));
        }
        previous = Some((b, q));
    }
    Err(failure(
        "unmeasuredGoal",
        &format!("{hz} Hz를 포함하도록 주파수 범위를 정하고 경고나 실패 없이 다시 측정하세요."),
    ))
}

fn independent() -> Value {
    failure(
        "notIndependent",
        "두 이득을 같은 편집 범위에서 독립적으로 바꿀 수 없습니다. 값을 직접 입력하세요.",
    )
}

fn no_scale() -> Value {
    failure(
        "noScale",
        "독립적인 전체 배율이 없습니다. 보상기 값을 직접 입력하세요.",
    )
}

fn invalid() -> Value {
    failure(
        "invalidResponse",
        "이 주파수에서 유효한 응답을 구할 수 없습니다. 주파수와 보상기 값을 확인하세요.",
    )
}

pub(in crate::circuit) fn pi_targets<'a>(
    origins: &OriginIndex<'_>,
    c: &'a Candidate,
    mut visit_override: impl FnMut(&str, &str),
) -> Option<[&'a Target; 2]> {
    let p = origins.direct_target(
        &c.id,
        &c.targets,
        "kp",
        c.source.get("kp")?,
        &mut visit_override,
    )?;
    let i = origins.direct_target(&c.id, &c.targets, "ki", c.source.get("ki")?, visit_override)?;
    (p.definition == i.definition && p.path != i.path).then_some([p, i])
}

fn scale<'a>(origins: &OriginIndex<'_>, c: &'a Candidate) -> Option<&'a Target> {
    if let Some(gain) = c.source.get("gain") {
        return origins.direct_target(&c.id, &c.targets, "gain", gain, |_, _| {});
    }
    if let Some(num) = c
        .source
        .get("numerator")?
        .as_array()
        .filter(|n| n.len() == 1)
    {
        return origins.direct_target(&c.id, &c.targets, "numerator", &num[0], |_, _| {});
    }
    None
}

fn factor<'a>(origins: &OriginIndex<'_>, c: &'a Candidate) -> Option<&'a Target> {
    let variables = match origins.locate(&c.id).instance {
        Some(i) => &origins.source.0.definitions()[i.definition].variables,
        None => &origins.source.0.variables,
    };
    let mut pending = vec![c.source.get("expression")?.as_str()?];
    let mut visited = std::collections::BTreeSet::new();
    let mut found = None;
    while let Some(text) = pending.pop() {
        let expr = Expression::parse(text, true).ok()?;
        for name in expr.factors() {
            // wc/(s+wc) is a pole frequency, not an independent multiplier.
            if expr.names().filter(|&n| n == name).count() != 1 {
                continue;
            }
            if !visited.insert(name) {
                return None;
            }
            if let Some(t) =
                origins.direct_target(&c.id, &c.targets, "expression", &json!(name), |_, _| {})
            {
                if found.replace(t).is_some() {
                    return None;
                }
            } else if let Some(formula) = variables.get(name).and_then(Value::as_str) {
                pending.push(formula);
            }
        }
    }
    found
}

fn operation(t: &Target, value: f64) -> Result<Operation, Value> {
    if !value.is_finite() {
        return Err(invalid());
    }
    let path = t.path.split('/').collect::<Vec<_>>();
    let decode = |s: &str| s.replace("~1", "/").replace("~0", "~");
    Ok(match path.as_slice() {
        ["", "variables", name] => Operation::SetVariable {
            name: decode(name),
            value: json!(value),
        },
        ["", "parts", id, "parameters", key] => Operation::SetParameter {
            id: decode(id),
            key: decode(key),
            value: json!(value),
        },
        ["", "parts", id, "parameters", "numerator", "0"] => Operation::SetParameter {
            id: decode(id),
            key: "numerator".into(),
            value: json!([value]),
        },
        _ => return Err(no_scale()),
    })
}

type Batch = (Vec<Operation>, Option<String>);

/// Feasible PI interval on the same phase branch used by goal solving.
pub(super) fn pi_range(
    base: &Candidate,
    hz: f64,
    phase: f64,
) -> Result<(f64, f64, crate::waves::Fundamental), Value> {
    let Compensator::Pi { period_s, .. } = base.block else {
        return Err(invalid());
    };
    let old = base.block.at(hz).ok_or_else(invalid)?;
    let b = Compensator::Pi {
        kp: 0.,
        ki: 1.,
        period_s,
    }
    .at(hz)
    .ok_or_else(invalid)?;
    if b.im >= 0. || period_s.is_some_and(|h| hz * h >= 0.5) || old.re.hypot(old.im) <= f64::EPSILON
    {
        return Err(invalid());
    }
    let high = 180. + phase - old.im.atan2(old.re).to_degrees();
    // The continuous PI interval is at most 90 degrees wide. Choose its
    // equivalent turn nearest the 0..180 degree design targets, regardless
    // of how many turns the plotted trace accumulated before this column.
    let shift = b.im.atan2(b.re).to_degrees();
    let high = super::super::phase_near(high, 90. - shift / 2.);
    let low = high + shift;
    Ok((low, high, b))
}

pub(super) fn solve(
    origins: &OriginIndex<'_>,
    base: &Candidate,
    c: &Candidate,
    points: &[Option<Point>],
    g: &Goal,
    reply: &mut Value,
) -> Result<Option<Batch>, Value> {
    let hz = g.hz;
    let (db, phase) = interpolate(points, hz)?;
    let old = base.block.at(hz).ok_or_else(invalid)?;
    let magnitude = old.re.hypot(old.im);
    let required = magnitude * 10f64.powf(-db / 20.);
    if magnitude <= f64::EPSILON || !required.is_finite() || required <= 0. {
        return Err(invalid());
    }
    if let Compensator::Pi { .. } = base.block {
        let (low, high, b) = pi_range(base, hz, phase)?;
        let range = json!({"min":low,"max":high});
        reply["phaseMarginRange_deg"] = range.clone();
        let Some(m) = g.margin else {
            return Ok(None);
        };
        if !(low..=high).contains(&m) {
            let mut e = failure(
                "phaseMarginOutOfRange",
                if m < low {
                    "Kp가 음수가 됩니다. 위상 여유를 높이거나 교차 주파수를 바꾸세요."
                } else {
                    "Ki가 음수가 됩니다. 위상 여유를 낮추거나 교차 주파수를 바꾸세요."
                },
            );
            e["phaseMarginRange_deg"] = range;
            return Err(e);
        }
        // Rotate the measured C by M - 180 - phase. At either limit
        // one coefficient is exactly zero, independent of trig roundoff.
        let (sin, cos) = (m - high).to_radians().sin_cos();
        let ki = if m == high { 0. } else { required * sin / b.im };
        let kp = if m == low {
            0.
        } else {
            required * cos - ki * b.re
        };
        if kp < 0. || ki < 0. {
            return Err(invalid());
        }
        let [p, i] = pi_targets(origins, c, |_, _| {}).ok_or_else(independent)?;
        Ok(Some((
            vec![operation(p, kp)?, operation(i, ki)?],
            p.definition.clone(),
        )))
    } else {
        if g.margin.is_some() {
            return Err(failure(
                "frequencyOnly",
                "이득과 전달함수에는 교차 주파수만 입력하세요.",
            ));
        }
        let t = scale(origins, c)
            .or_else(|| factor(origins, c))
            .ok_or_else(no_scale)?;
        let now = c.block.at(hz).ok_or_else(invalid)?;
        let ratio = required / now.re.hypot(now.im);
        let value = t.value * ratio;
        if value == 0. || !value.is_finite() {
            return Err(invalid());
        }
        let ops = vec![operation(t, value)?];
        // A named multiplier might also occur in another term. Require the
        // entire transfer function to scale, including every coefficient.
        if let Compensator::Transfer {
            numerator,
            denominator,
        } = &c.block
        {
            let doc = origins.source;
            let draft =
                crate::circuit::preview_in(doc, &doc.revision(), &ops, t.definition.as_deref())
                    .map_err(|e| json!(e))?;
            let flat = draft.flatten().map_err(|e| json!(e))?;
            let part = &flat.numeric().0.parts[&c.id];
            let Compensator::Transfer {
                numerator: n,
                denominator: d,
            } = Compensator::read(&c.id, part, None).map_err(|e| json!(e))?
            else {
                return Err(no_scale());
            };
            if &d != denominator
                || n.len() != numerator.len()
                || n.iter()
                    .zip(numerator)
                    .any(|(&a, &b)| (a - b * ratio).abs() > 1e-10 * a.abs())
            {
                return Err(no_scale());
            }
        }
        Ok(Some((ops, t.definition.clone())))
    }
}
