//! Side calculations only. No mutable path back to Integration, the clock,
//! control, or the accepted electrical history. Absent from normal binaries.
use super::*;
use serde::Serialize;

mod search;
#[cfg(test)]
mod tests;

#[derive(Serialize)]
struct Record<'a> {
    start: f64,
    target: f64,
    external: f64,
    grid: f64,
    reservation: f64,
    stop: f64,
    // A tie retains all causes, in grid, reservation, stop, expiry order.
    causes: [bool; 4],
    expires: &'a [f64],
    control: f64,
    endpoint: Option<f64>,
    natural: Option<usize>,
    // Assembly order distinguishes a channel from a separately stamped body.
    modes: Vec<(&'a str, bool, bool)>,
    comparison: Option<Comparison>,
}

#[derive(Serialize, Default)]
struct Comparison {
    through: f64,
    paths: [Path; 2],
    // Device index, voltage storage (Q) or current storage (flux),
    // whole and split increments in SI units, normalized discrepancy.
    storage: Vec<(usize, bool, f64, f64, f64)>,
    score: f64,
    // Signed margins (A on, V off), then secants over the same valid prefix.
    margins: Vec<(usize, [f64; 2], [f64; 2])>,
    time_delta: Option<f64>,
    trial_off: Option<Vec<(usize, bool)>>,
    suspect: bool,
    candidate_conflict: bool,
}

#[derive(Serialize, Default)]
struct Path {
    valid: f64,
    violated: Option<f64>,
    // Each passive junction's last valid and first invalid sample, if seen.
    brackets: Vec<(usize, Option<Point>, Option<Point>)>,
    first: Vec<usize>,
    cut: Option<usize>,
    after_off: Option<Vec<(usize, bool)>>,
    unresolved: bool,
}

type Point = (f64, f64);

pub(super) struct Probe {
    rows: Rows,
    extrema: sine::Extrema,
}

impl Probe {
    pub(super) fn new(e: &Electrical, step: f64, trace: Option<&Trace>) -> Option<Self> {
        trace.filter(|t| t.enabled).map(|_| {
            let mut rows = Rows::new(e.x.len(), step, &e.devices);
            rows.gauges.clone_from(&e.gauges);
            Self {
                rows,
                extrema: sine::Extrema::new(&e.devices, step, true),
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn inspect(
        &mut self,
        trace: &mut Trace,
        e: &Electrical,
        controls: &ControlState,
        start: f64,
        interval: &Interval,
        target: f64,
        stop: f64,
        method: IntegrationMethod,
        endpoint: Option<&integration::Endpoint>,
    ) {
        let end = endpoint.map(|p| p.at);
        let natural = endpoint.and_then(|p| p.boundary.natural());
        // Respect an earlier power-comparator boundary. A natural root is
        // precisely what the two independent searches need to check.
        let limit = end
            .filter(|&t| t < target && natural.is_none())
            .unwrap_or(target);
        let input = search::Input {
            e,
            start,
            method,
            control: controls.graph.as_ref(),
        };
        let comparison = self.compare(&input, limit, end.zip(natural)).ok();
        trace.record(Record {
            start,
            target,
            external: interval.end,
            grid: interval.grid,
            reservation: interval.reserved,
            stop,
            causes: [
                same_clock_time(target, interval.grid),
                same_clock_time(target, interval.reserved),
                target == stop,
                method != IntegrationMethod::BackwardEuler
                    && e.restart_until.iter().any(|&t| same_clock_time(target, t)),
            ],
            expires: &e.restart_until,
            control: controls.control_time,
            endpoint: end,
            natural,
            modes: e
                .devices
                .iter()
                .map(|d| (d.id, d.driven, d.conducting))
                .collect(),
            comparison,
        });
    }
}

// The test owns its sink for exactly one advance, including early returns.
// A research CLI can instead stream records or measure without trace I/O.
pub(super) struct Trace {
    enabled: bool,
    #[cfg(test)]
    data: tests::Data,
    #[cfg(not(test))]
    output: Option<std::io::BufWriter<std::fs::File>>,
    #[cfg(not(test))]
    detail: bool,
}

impl Trace {
    #[cfg(not(test))]
    pub(super) fn open() -> Option<Self> {
        let path = std::env::var_os("LITZSIM_INTERVAL_PROBE")?;
        let output = (path != "cycles").then(|| {
            std::io::BufWriter::new(std::fs::File::create_new(path).expect("fresh trace file"))
        });
        Some(Self {
            enabled: true,
            output,
            detail: std::env::var_os("LITZSIM_INTERVAL_DETAIL").is_some(),
        })
    }

    fn record(&mut self, record: Record) {
        #[cfg(test)]
        self.data.record(record);
        #[cfg(not(test))]
        {
            use std::io::Write;
            let Some(out) = &mut self.output else {
                std::hint::black_box(record);
                return;
            };
            if self.detail {
                serde_json::to_writer(&mut *out, &record).unwrap();
                writeln!(out).unwrap();
            } else {
                let c = record.comparison.as_ref();
                writeln!(
                    out,
                    "{} {} {} {} {} {}",
                    record.start,
                    record.endpoint.unwrap_or(record.target),
                    c.map_or(-1, |x| i32::from(x.suspect)),
                    c.filter(|x| !x.storage.is_empty())
                        .map_or(f64::NAN, |x| x.score),
                    c.and_then(|x| x.time_delta).unwrap_or(f64::NAN),
                    i32::from(c.is_some_and(|x| x.candidate_conflict))
                )
                .unwrap();
            }
        }
    }
}
