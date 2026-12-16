use super::{Document, Point, candidates, goal, request::failure, response};
use serde_json::{Value, json};

/// Use the closest group of three clean measurements with a common PI
/// range. Explicit coordinates are never silently moved or filtered.
pub fn map_grid(
    doc: &Document,
    injection: &str,
    block: &str,
    points: &[Option<Point>],
    mut hz: Vec<f64>,
    mut margins: Vec<f64>,
) -> Result<(Vec<f64>, Vec<f64>), Value> {
    if !hz.is_empty() && !margins.is_empty() {
        return Ok((hz, margins));
    }
    let list = candidates(doc, injection).map_err(|e| json!(e))?;
    let c = list
        .eligible
        .iter()
        .find(|c| c.id == block)
        .ok_or_else(|| failure("unknownBlock", "PI를 확인하세요."))?;
    let measured = response(points.iter().copied(), true);
    // When explicit columns have disjoint intervals, cover as many of
    // them as possible instead of falling back to three arbitrary margins.
    let common = |ranges: &[(f64, f64, f64)]| {
        let mut best = (0, 0., 180.);
        for &(_, low, _) in ranges {
            let a = low.max(0.);
            let mut b = 180_f64;
            let mut count = 0;
            for &(_, lo, hi) in ranges {
                if lo <= a && a < hi {
                    b = b.min(hi);
                    count += 1;
                }
            }
            if b > a && (count > best.0 || count == best.0 && b - a > best.2 - best.1) {
                best = (count, a, b);
            }
        }
        best
    };
    let range = |f, phase| goal::pi_range(c, f, phase).ok().map(|(a, b, _)| (f, a, b));
    let missing = || {
        failure(
            "unmeasuredGoal",
            "경고 없는 측정점이 부족합니다. 스윕 구간이나 측정 조건을 바꾸세요.",
        )
    };
    let (_, lo, hi) = if hz.is_empty() {
        let clean: Vec<_> = points
            .iter()
            .zip(measured.phases)
            .filter_map(|(p, phase)| {
                let p = p.filter(|p| !p.warned)?;
                range(p.hz, phase?).map(|r| (r, p.gain_db.abs()))
            })
            .collect();
        let center = measured
            .summary
            .gain_crossover
            .or_else(|| {
                clean
                    .iter()
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|p| p.0.0)
            })
            .ok_or_else(missing)?;
        let mut choices: Vec<_> = clean.into_iter().map(|p| p.0).collect();
        // A sparse sweep may have only two clean, adjacent endpoints.
        if choices.len() == 2 {
            let mid = (choices[0].0.ln() * 0.5 + choices[1].0.ln() * 0.5).exp();
            if let Ok((_, phase)) = goal::interpolate(points, mid)
                && let Some(r) = range(mid, phase)
            {
                choices.insert(1, r);
            }
        }
        let score = |s: &[(f64, f64, f64)]| {
            let matches = if margins.is_empty() {
                common(s).0
            } else {
                margins
                    .iter()
                    .map(|m| s.iter().filter(|(_, l, h)| l <= m && m <= h).count())
                    .sum()
            };
            (
                std::cmp::Reverse(matches),
                (s[s.len() / 2].0 / center).ln().abs(),
            )
        };
        let best = choices
            .windows(choices.len().clamp(1, 3))
            .min_by(|a, b| score(a).partial_cmp(&score(b)).unwrap())
            .ok_or_else(missing)?;
        hz.extend(best.iter().map(|p| p.0));
        common(best)
    } else {
        let valid: Vec<_> = hz
            .iter()
            .filter_map(|&f| range(f, goal::interpolate(points, f).ok()?.1))
            .collect();
        common(&valid)
    };
    if margins.is_empty() {
        let gap = 10_f64.min((hi - lo) / 4.);
        let center = 60_f64.clamp(lo + 1.5 * gap, hi - 1.5 * gap);
        margins = vec![center - gap, center, center + gap];
    }
    Ok((hz, margins))
}
