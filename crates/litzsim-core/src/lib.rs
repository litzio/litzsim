use serde_json::{Value, json};

pub mod average_buck;
pub mod circuit;
pub mod layout;
pub mod solver;
pub mod waves;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn ping() -> Value {
    json!({ "ok": true, "version": VERSION })
}

const CLOCK_EPSILON: f64 = 8.0 * f64::EPSILON;

/// Treat roundoff-separated clock boundaries as one event.
pub(crate) fn same_clock_time(a: f64, b: f64) -> bool {
    let difference = (a - b).abs();
    difference.is_finite() && difference <= CLOCK_EPSILON * a.max(b)
}
