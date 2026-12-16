use super::{Analysis, Candidate, Document, Point, goal, request::failure, response};
use serde_json::{Value, json};

const STANDARD: [f64; 3] = [45., 60., 75.];

#[derive(Clone, Copy)]
struct Column {
    hz: f64,
    low: f64,
    high: f64,
}

fn blanks(columns: &[Column], margins: &[f64]) -> usize {
    columns
        .iter()
        .map(|c| margins.iter().filter(|&&m| m < c.low || m > c.high).count())
        .sum()
}

// When the preferred margins leave a whole column's worth of holes,
// find the widest intersection covering the most columns.
fn alternative(columns: &[Column]) -> [f64; 3] {
    let mut best = (0, 0., 180.);
    for c in columns {
        let a = c.low.max(0.);
        let mut b = 180_f64;
        let mut count = 0;
        for other in columns {
            if other.low <= a && a < other.high {
                b = b.min(other.high);
                count += 1;
            }
        }
        if b > a && (count > best.0 || count == best.0 && b - a > best.2 - best.1) {
            best = (count, a, b);
        }
    }
    let (_, lo, hi) = best;
    for gap in [15., 10., 5., 1.] {
        let first = (lo / 5.).ceil() * 5.;
        let last = (hi / 5.).floor() * 5. - 2. * gap;
        if first <= last {
            let start = (60_f64 - gap).clamp(first, last);
            return [start, start + gap, start + 2. * gap];
        }
    }
    let gap = (hi - lo) / 4.;
    [lo + gap, lo + 2. * gap, lo + 3. * gap]
}

fn rows(columns: &[Column], explicit: &[f64]) -> Vec<f64> {
    if !explicit.is_empty() {
        return explicit.to_vec();
    }
    let missing = blanks(columns, &STANDARD);
    if missing >= 3 {
        let other = alternative(columns);
        if blanks(columns, &other) < missing {
            return other.to_vec();
        }
    }
    STANDARD.to_vec()
}

/// Explicit coordinates are never silently moved or filtered.
pub fn map_grid(
    doc: &Document,
    injection: &str,
    block: &str,
    points: &[Option<Point>],
    hz: Vec<f64>,
    margins: Vec<f64>,
) -> Result<(Vec<f64>, Vec<f64>), Value> {
    if !hz.is_empty() && !margins.is_empty() {
        return Ok((hz, margins));
    }
    Analysis::new(doc, injection)
        .map_err(|e| json!(e))?
        .grid(block, points, hz, margins)
}

impl Analysis<'_> {
    pub fn grid(
        &self,
        block: &str,
        points: &[Option<Point>],
        hz: Vec<f64>,
        margins: Vec<f64>,
    ) -> Result<(Vec<f64>, Vec<f64>), Value> {
        if !hz.is_empty() && !margins.is_empty() {
            return Ok((hz, margins));
        }
        let list = &self.list;
        let c = list
            .eligible
            .iter()
            .find(|c| c.id == block)
            .ok_or_else(|| failure("unknownBlock", "PI를 확인하세요."))?;
        choose_grid(c, self.reference_hz / 10., points, hz, margins)
    }
}

fn choose_grid(
    c: &Candidate,
    limit: f64,
    points: &[Option<Point>],
    hz: Vec<f64>,
    margins: Vec<f64>,
) -> Result<(Vec<f64>, Vec<f64>), Value> {
    let range = |hz, phase| {
        let (low, high, _) = goal::pi_range(c, hz, phase).ok()?;
        Some(Column { hz, low, high })
    };
    if !hz.is_empty() {
        let valid: Vec<_> = hz
            .iter()
            .filter_map(|&f| range(f, goal::interpolate(points, f).ok()?.1))
            .collect();
        return Ok((hz, rows(&valid, &margins)));
    }

    let measured = response(points.iter().copied(), true);
    let clean: Vec<_> = points
        .iter()
        .zip(measured.phases)
        .enumerate()
        .filter_map(|(i, (p, phase))| {
            let p = p.filter(|p| !p.warned && p.hz <= limit)?;
            Some((i, p, phase?))
        })
        .collect();
    let missing = || {
        failure(
            "unmeasuredGoal",
            "권장 대역에 경고 없는 측정점이 부족합니다. 스윕 구간이나 측정 조건을 바꾸세요.",
        )
    };
    let anchor = measured
        .summary
        .gain_crossover
        .or_else(|| {
            clean
                .iter()
                .min_by(|a, b| a.1.gain_db.abs().total_cmp(&b.1.gain_db.abs()))
                .map(|p| p.1.hz)
        })
        .ok_or_else(missing)?;

    // Look up many candidate goals without unwrapping the sweep per goal.
    // Original indices prevent interpolation across a failed or warned point.
    let column = |hz: f64| {
        let i = clean.partition_point(|p| p.1.hz < hz);
        let &(j, b, q) = clean.get(i)?;
        if b.hz == hz {
            return range(hz, q);
        }
        let &(k, a, p) = clean.get(i.checked_sub(1)?)?;
        if k + 1 != j {
            return None;
        }
        range(hz, goal::between((a, p), (b, q), hz).1)
    };
    let valid: Vec<_> = clean
        .iter()
        .filter_map(|&(_, p, phase)| range(p.hz, phase))
        .collect();
    let low = valid.first().ok_or_else(missing)?.hz;
    let high = valid.last().unwrap().hz;
    let rounded = |hz: f64| {
        let unit = 10_f64.powi(hz.log10().floor() as i32 - 1);
        let at = |step: f64| column((hz / step).round() * step);
        // Keep exact band limits if rounding would leave the sweep.
        // At an interior gap one extra digit can keep a clean target.
        at(unit)
            .or_else(|| {
                if low < hz && hz < high {
                    at(unit / 10.)
                } else {
                    None
                }
            })
            .or_else(|| column(hz))
    };
    let mut best = None;
    let mut consider = |cols: [Column; 3], ratio: f64| {
        let [a, b, c] = cols.map(|c| c.hz);
        if !(a < b && b < c) {
            return;
        }
        let ms = rows(&cols, &margins);
        // Up to two unavailable cells are acceptable. Preserve octave
        // spacing first, then standard margins, then proximity to crossover.
        let score = (
            blanks(&cols, &ms).saturating_sub(2),
            -ratio,
            ms != STANDARD,
            (b / anchor).ln().abs(),
        );
        if best.as_ref().is_none_or(|(old, _, _)| score < *old) {
            best = Some((score, vec![a, b, c], ms));
        }
    };
    // Try the original crossing and let any measurement anchor a column.
    // Moving the centre inward preserves both octaves at a band edge.
    for ratio in [2., std::f64::consts::SQRT_2, 1.25] {
        for mid in std::iter::once(anchor).chain(
            valid
                .iter()
                .flat_map(|c| [c.hz, c.hz * ratio, c.hz / ratio]),
        ) {
            if let [Some(a), Some(b), Some(c)] = [mid / ratio, mid, mid * ratio].map(rounded) {
                consider([a, b, c], ratio);
            }
        }
    }
    // Sparse or fragmented sweeps may not support a full octave.
    for w in valid.windows(3) {
        consider([w[0], w[1], w[2]], 1.);
    }
    if let [a, b] = valid.as_slice() {
        let mid = (low * high).sqrt();
        if let Some(m) = rounded(mid)
            .filter(|c| low < c.hz && c.hz < high)
            .or_else(|| column(mid))
        {
            consider([*a, m, *b], 1.);
        }
    }
    let Some(((excess, ..), hz, ms)) = best else {
        return Ok((valid.iter().map(|c| c.hz).collect(), rows(&valid, &margins)));
    };
    if excess == 0 {
        return Ok((hz, ms));
    }

    // Only refine a grid that loses at least three cells. A feasible
    // region may be wholly inside a clean measurement interval.
    let mut refined = None;
    let mut try_grid = |targets: [Option<Column>; 3], unrounded: bool| {
        let [Some(l), Some(m), Some(r)] = targets else {
            return;
        };
        if !(l.hz < m.hz && m.hz < r.hz) {
            return;
        }
        let cols = [l, m, r];
        let mut candidate = rows(&cols, &margins);
        if margins.is_empty() && blanks(&cols, &candidate) > 0 {
            let other = alternative(&cols);
            if blanks(&cols, &other) == 0 {
                candidate = other.to_vec();
            }
        }
        let lost = blanks(&cols, &candidate);
        let score = (
            lost,
            candidate != STANDARD,
            unrounded,
            -(r.hz / l.hz),
            (m.hz / anchor).ln().abs(),
        );
        if lost < excess + 2 && refined.as_ref().is_none_or(|(old, _)| score < *old) {
            refined = Some((score, (vec![l.hz, m.hz, r.hz], candidate)));
        }
    };
    for pair in clean.windows(2) {
        let [(i, a, _), (j, b, _)] = [pair[0], pair[1]];
        if i + 1 != j {
            continue;
        }
        let width = b.hz - a.hz;
        for part in 0..=4 {
            let mid = a.hz + width * part as f64 / 4.;
            for divisor in [2., 3., 4., 8., 16., 32., 64.] {
                let gap = width / divisor;
                let targets = [mid - gap, mid, mid + gap];
                try_grid(targets.map(rounded), false);
                try_grid(targets.map(column), true);
            }
        }
    }
    Ok(refined.map_or((hz, ms), |(_, grid)| grid))
}
