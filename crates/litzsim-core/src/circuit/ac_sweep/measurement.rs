//! Read an adaptive sweep for response selection and tuning.
use super::Point;
pub use super::adaptive::select;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub output: String,
    pub reference: String,
    pub sign: Option<i8>,
}

pub fn measured_point(r: &Value) -> Option<Point> {
    if r["status"] != "completed" {
        return None;
    }
    Some(Point {
        hz: r["frequency_Hz"].as_f64()?,
        gain_db: r["gain_dB"].as_f64()?,
        phase_deg: r["phase_deg"].as_f64()?,
        warned: ["warnings", "solverWarnings", "reasons"]
            .iter()
            .any(|key| r[*key].as_array().is_some_and(|a| !a.is_empty())),
    })
}

/// Only direct checks, never grid estimates or ends of uncertain ranges.
pub fn confirmed(table: &Value) -> impl Iterator<Item = &Value> {
    let extra = table["extra"].as_array();
    table["crossings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(move |c| {
            if c["status"] != "confirmed" {
                return None;
            }
            extra?.iter().find(|r| {
                r["id"] == c["marginPointId"] && measured_point(r).is_some_and(|p| !p.warned)
            })
        })
}

/// Include measured interior points without ever crossing a gap in the grid.
pub fn augmented(grid: &[Option<Point>], interior: &[Point]) -> Vec<Option<Point>> {
    let mut points = Vec::with_capacity(grid.len() + interior.len());
    for (i, &point) in grid.iter().enumerate() {
        points.push(point);
        if let (Some(a), Some(Some(b))) = (point, grid.get(i + 1))
            && !a.warned
            && !b.warned
        {
            let start = points.len();
            points.extend(
                interior
                    .iter()
                    .filter(|p| !p.warned && a.hz < p.hz && p.hz < b.hz)
                    .copied()
                    .map(Some),
            );
            points[start..].sort_by(|x, y| x.unwrap().hz.total_cmp(&y.unwrap().hz));
        }
    }
    points
}
