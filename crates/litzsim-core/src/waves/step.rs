use super::{
    FILE_BATCH_BYTES, Header, Interval, UnknownChannel, interpolate, invalid, open_shared_read,
    read_header, read_rows_into,
};
use std::io::{self, BufReader};
use std::path::Path;

pub const STARTUP_CYCLES: i32 = 20;
const SETTLE_CYCLES: usize = 10;

#[derive(Clone, Copy, Debug)]
pub struct StepWindow {
    pub step_s: f64,
    pub end_s: f64,
    pub period_s: f64,
    pub before: f64,
    pub after: f64,
    /// Absolute half-width around each target, in signal units.
    pub band: f64,
}

impl StepWindow {
    fn in_band(self, mean: f64, target: f64) -> bool {
        (target - self.band..=target + self.band).contains(&mean)
    }
}

#[derive(Debug)]
pub enum StepResponse {
    /// Fewer than 20 preceding cycles or no whole observation cycle.
    InsufficientWindow,
    /// Unfinalized, truncated or missing data through the requested end.
    IncompleteRecord,
    Measured(StepMetrics),
}

#[derive(Debug)]
pub struct StepMetrics {
    pub pre_step_in_band: bool,
    /// Display history, oldest first. Only the last STARTUP_CYCLES count for diagnostics.
    pub pre_step_averages: Vec<f64>,
    /// Post-step means, centered at (index + 0.5) periods after the step.
    pub averages: Vec<f64>,
    pub undershoot: f64,
    pub overshoot: f64,
    /// Fractions of the absolute reference change. Absent for load steps.
    pub undershoot_ratio: Option<f64>,
    pub overshoot_ratio: Option<f64>,
    pub peak: f64,
    pub peak_s: f64,
    pub peak_at_end: bool,
    /// Start of the final in-band run, relative to the step. None unless
    /// at least ten consecutive cycles through the very end are in band.
    pub settled_s: Option<f64>,
    pub left_band_again: bool,
    /// Unaveraged [minimum, maximum] in the last cycle.
    pub raw_range: [f64; 2],
    pub ripple_pp: f64,
    pub ripple_exceeds_band: bool,
}

/// Measure a single channel of a finalized recording in one forward pass.
/// The caller supplies a completed run and an end on a PWM boundary.
/// Memory is one file batch plus one mean per observed period.
pub fn step_response(path: &Path, channel: &str, window: StepWindow) -> io::Result<StepResponse> {
    read_step(path, channel, window, None)
}

#[derive(Clone, Copy, Debug)]
pub struct StepSample {
    pub scale: f64,
    /// First PI tick and period in seconds. For an inherited centre SOC,
    /// the PI updates with the sampler, once per PWM cycle.
    pub schedule: Option<(f64, f64)>,
}

/// Record the last feedback value actually read by the PI before each PWM boundary.
pub fn sampled_step_response(
    path: &Path,
    channel: &str,
    window: StepWindow,
    sample: StepSample,
) -> io::Result<StepResponse> {
    read_step(path, channel, window, Some(sample))
}

fn read_step(
    path: &Path,
    channel: &str,
    window: StepWindow,
    sample: Option<StepSample>,
) -> io::Result<StepResponse> {
    let file = open_shared_read(path)?;
    let size = file.metadata()?.len();
    let mut input = BufReader::new(file);
    let Header { mut rows, channels } = match read_header(&mut input, size) {
        Ok(header) => header,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
            ) =>
        {
            return Ok(StepResponse::IncompleteRecord);
        }
        Err(e) => return Err(e),
    };
    let column = channels
        .iter()
        .position(|c| c.name == channel && c.name != "time")
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, UnknownChannel(channel.into()))
        })?;
    let width = channels.len();
    let batch = (FILE_BATCH_BYTES / (8 * width)).max(1) as u64;
    let mut samples = Vec::new();
    let mut offset = 0;
    let mut last = (f64::NEG_INFINITY, false);
    let result = cycles(window, sample, || {
        if offset == samples.len() {
            if rows == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let count = rows.min(batch);
            samples.clear();
            last = read_rows_into(&mut input, &mut samples, width, count, last)?;
            rows -= count;
            offset = 0;
        }
        let point = (samples[offset], samples[offset + column]);
        offset += width;
        Ok(point)
    });
    match result {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(StepResponse::IncompleteRecord),
        other => other,
    }
}

fn cycles(
    w: StepWindow,
    sample: Option<StepSample>,
    mut next: impl FnMut() -> io::Result<(f64, f64)>,
) -> io::Result<StepResponse> {
    let StepWindow {
        step_s,
        end_s,
        period_s,
        before,
        after,
        band,
    } = w;
    if ![step_s, end_s, period_s, before, after, band]
        .iter()
        .all(|x| x.is_finite())
        || period_s <= 0.0
        || step_s < 0.0
        || band < 0.0
    {
        return Err(invalid("Invalid step response window or targets"));
    }
    // Compute each edge from the step, never by accumulating periods. A row
    // timestamp on the same grid may differ by a few rounding bits.
    let eps = 8.0 * f64::EPSILON * end_s.abs().max(step_s);
    let count = ((end_s - step_s) / period_s).round();
    let edge = |i: i32| step_s + i as f64 * period_s;
    let start = edge(-STARTUP_CYCLES);
    if start < -eps || end_s < edge(1) - eps {
        return Ok(StepResponse::InsufficientWindow);
    }
    if count > i32::MAX as f64 || period_s <= 2.0 * eps || (edge(count as i32) - end_s).abs() > eps
    {
        return Err(invalid("Expected whole, resolvable PWM cycles"));
    }

    let mut right = next()?;
    if right.0 > start + eps {
        return Ok(StepResponse::InsufficientWindow);
    }
    // A tenth of the full plot precedes zero. Keep only complete recorded cycles.
    let available = ((step_s - right.0 + eps) / period_s).floor() as i32;
    let history = ((count / 9.0).ceil() as i32)
        .min(available)
        .max(STARTUP_CYCLES);
    let mut start = edge(-history);
    let mut left = right;
    let mut pre_step_averages = Vec::with_capacity(STARTUP_CYCLES as usize);
    let mut averages = Vec::new();
    let mut raw_range = [0.0; 2];
    for i in -history..count as i32 {
        let end = edge(i + 1);
        if let Some(sample) = sample {
            // The right limit at a PI tick includes simultaneous conversions.
            // A slower PI keeps its previous input across PWM cycles.
            let at = sample.schedule.map(|(first, period)| {
                let tick = ((end - eps - first) / period).floor();
                first + tick * period
            });
            while right.0 < end - eps
                && at.is_none_or(|t| right.0 <= t || crate::solver::same_clock_time(right.0, t))
            {
                left = right;
                right = next()?;
            }
            let value = left.1 * sample.scale;
            if !value.is_finite() {
                return Err(invalid("Invalid sampled feedback"));
            }
            if i < 0 {
                pre_step_averages.push(value);
            } else {
                averages.push(value);
                raw_range = [value, value];
            }
            if i + 1 == count as i32 {
                while right.0 < end - eps {
                    right = next()?;
                }
            }
            continue;
        }
        // Consume both rows at the start, but stop on the first at the end.
        // Keep the bracketing pair when a segment spans multiple boundaries.
        while right.0 <= start + eps {
            left = right;
            right = next()?;
        }
        let first = if start - left.0 <= eps {
            left.1
        } else {
            interpolate(left, right, start)
        };
        let mut interval = Interval::new(first);
        let mut previous = start;
        while right.0 < end - eps {
            interval.add(right.0 - previous, right.1, None);
            previous = right.0;
            left = right;
            right = next()?;
        }
        let last = if right.0 - end <= eps {
            right.1
        } else {
            interpolate(left, right, end)
        };
        interval.add(end - previous, last, None);
        let mean = interval.area / (end - start);
        if !mean.is_finite() {
            return Err(invalid("Cycle average exceeds numeric range"));
        }
        // In particular, a flat cycle at a band edge must stay on that edge.
        let mean = mean.clamp(interval.minimum, interval.maximum);
        if i < 0 {
            pre_step_averages.push(mean);
        } else {
            averages.push(mean);
            raw_range = [interval.minimum, interval.maximum];
        }
        start = end;
    }
    Ok(StepResponse::Measured(metrics(
        w,
        averages,
        raw_range,
        pre_step_averages,
    )))
}

fn metrics(
    w: StepWindow,
    averages: Vec<f64>,
    raw_range: [f64; 2],
    pre_step_averages: Vec<f64>,
) -> StepMetrics {
    let change = w.after - w.before;
    let score = |y: f64| {
        if change > 0.0 {
            y
        } else if change < 0.0 {
            -y
        } else {
            (y - w.after).abs()
        }
    };
    let mut peak = 0;
    let mut undershoot = 0.0_f64;
    let mut overshoot = 0.0_f64;
    let mut first = 0;
    let mut left_band_again = false;
    for (i, &y) in averages.iter().enumerate() {
        undershoot = undershoot.max(w.before.min(w.after) - y);
        overshoot = overshoot.max(y - w.before.max(w.after));
        if score(y) > score(averages[peak]) {
            peak = i;
        }
        if !w.in_band(y, w.after) {
            left_band_again |= i > first;
            first = i + 1;
        }
    }
    let ripple_pp = raw_range[1] - raw_range[0];
    StepMetrics {
        pre_step_in_band: pre_step_averages
            .iter()
            .rev()
            .take(STARTUP_CYCLES as usize)
            .all(|&y| w.in_band(y, w.before)),
        pre_step_averages,
        undershoot,
        overshoot,
        undershoot_ratio: (change != 0.0).then(|| undershoot / change.abs()),
        overshoot_ratio: (change != 0.0).then(|| overshoot / change.abs()),
        peak: averages[peak],
        peak_s: (peak as f64 + 0.5) * w.period_s,
        peak_at_end: peak + 1 == averages.len(),
        settled_s: (averages.len() - first >= SETTLE_CYCLES).then_some(first as f64 * w.period_s),
        left_band_again,
        raw_range,
        ripple_pp,
        ripple_exceeds_band: ripple_pp > 2.0 * w.band,
        averages,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waves::{Channel, Waveform, write};

    const WINDOW: StepWindow = StepWindow {
        step_s: 20.0,
        end_s: 32.0,
        period_s: 1.0,
        before: 0.0,
        after: 2.0,
        band: 0.25,
    };

    fn measured(window: StepWindow, points: &[(f64, f64)]) -> StepMetrics {
        let mut rows = points.iter().copied();
        let result = cycles(window, None, || Ok(rows.next().unwrap())).unwrap();
        let StepResponse::Measured(m) = result else {
            panic!("{result:?}")
        };
        m
    }

    #[test]
    fn display_history_stops_at_recording_start_and_preserves_startup_check() {
        let w = StepWindow {
            step_s: 30.,
            end_s: 250.,
            ..WINDOW
        };
        let points = [
            (5., 9.),
            (10., 9.),
            (10., 0.),
            (30., 0.),
            (30., 2.),
            (250., 2.),
        ];
        for start in [5., 8.5, 10.] {
            let mut record = points;
            record[0].0 = start;
            let m = measured(w, &record);
            assert_eq!(m.pre_step_averages.len(), (30. - start).floor() as usize);
            assert!(m.pre_step_in_band);
            assert_eq!(m.settled_s, Some(0.));
            assert_eq!((m.peak, m.peak_s, m.overshoot), (2., 0.5, 0.));
        }
    }

    #[test]
    fn reference_peaks_follow_direction_and_keep_the_first_tie() {
        let points = [
            (0., 0.),
            (20., 0.),
            (20., 3.),
            (22., 3.),
            (22., 2.),
            (32., 2.),
        ];
        let up = measured(WINDOW, &points);
        assert!(up.pre_step_in_band);
        assert_eq!(
            (up.undershoot, up.overshoot_ratio, up.peak, up.peak_s),
            (0., Some(0.5), 3., 0.5)
        );
        assert_eq!(up.settled_s, Some(2.));
        let falling = StepWindow {
            before: 2.,
            after: 0.,
            ..WINDOW
        };
        let down = measured(falling, &points.map(|(t, y)| (t, 2. - y)));
        assert_eq!(
            (
                down.overshoot,
                down.undershoot_ratio,
                down.peak,
                down.peak_s
            ),
            (0., Some(0.5), -1., 0.5)
        );
        assert_eq!(down.settled_s, Some(2.));

        // During a four-cycle ramp, every mean stays between the two references.
        let ramp = [(0., 0.), (20., 0.), (24., 2.), (32., 2.)];
        assert_eq!(measured(WINDOW, &ramp).undershoot, 0.);
        let down = measured(falling, &ramp.map(|(t, y)| (t, 2. - y)));
        assert_eq!(down.overshoot, 0.);
    }

    #[test]
    fn load_uses_largest_absolute_deviation_and_checks_all_twenty_startup_cycles() {
        let m = measured(
            StepWindow {
                before: 2.,
                ..WINDOW
            },
            &[
                (0., 1.),
                (1., 1.),
                (1., 2.),
                (20., 2.),
                (20., 3.),
                (21., 3.),
                (21., 0.),
                (22., 0.),
                (22., 2.),
                (32., 2.),
            ],
        );
        assert!(!m.pre_step_in_band);
        assert_eq!(
            (m.undershoot, m.overshoot, m.peak, m.peak_s),
            (2., 1., 0., 1.5)
        );
        assert_eq!((m.undershoot_ratio, m.overshoot_ratio), (None, None));
    }

    #[test]
    fn off_grid_boundaries_split_linear_segments_and_weight_uneven_samples() {
        // Ramp 0..4 over two periods, then a quarter period at 4 and the rest at 0.
        let m = measured(
            StepWindow {
                end_s: 23.,
                ..WINDOW
            },
            &[
                (0., 0.),
                (20., 0.),
                (22., 4.),
                (22.25, 4.),
                (22.25, 0.),
                (24., 0.),
            ],
        );
        assert_eq!(m.averages, [1., 3., 1.]);
        assert_eq!(m.raw_range, [0., 4.]);
        assert_eq!(m.settled_s, None);
    }

    #[test]
    fn sampler_uses_held_output_after_center_soc_and_catches_late_exit() {
        let mut data = [
            (0., 0.),
            (20.25, 0.),
            (20.25, 1.),
            (30.1, 1.),
            (30.1, 1.5),
            (31., 1.5),
            (31., 1.),
            (32., 1.),
            (32., 9.),
        ]
        .into_iter();
        let StepResponse::Measured(m) = cycles(
            WINDOW,
            Some(StepSample {
                scale: 2.,
                schedule: None,
            }),
            || Ok(data.next().unwrap()),
        )
        .unwrap() else {
            panic!()
        };
        assert_eq!(m.pre_step_averages, [0.; 20]);
        assert_eq!(&m.averages[..10], &[2.; 10]);
        assert_eq!(&m.averages[10..], &[3., 2.]);
        assert_eq!(m.overshoot_ratio, Some(0.5));
        assert!(m.left_band_again);
        assert_eq!(m.settled_s, None);
    }

    #[test]
    fn pi_reads_the_latest_conversion_at_its_own_tick() {
        // Two conversions per period. The right side of each conversion
        // is held until the next one. Include a slower independent PI.
        for (first, period, expected) in [
            (0., 1., [40., 42., 44.]),
            (0.5, 1., [41., 43., 45.]),
            (0.75, 2., [41., 41., 45.]),
        ] {
            let mut data = (0..=64).flat_map(|i| {
                let t = i as f64 * 0.5;
                [(t, i as f64 - 1.), (t, i as f64)]
            });
            let feedback = StepSample {
                scale: 1.,
                schedule: Some((first, period)),
            };
            let StepResponse::Measured(m) =
                cycles(WINDOW, Some(feedback), || Ok(data.next().unwrap())).unwrap()
            else {
                panic!()
            };
            assert_eq!(m.averages[..3], expected);
        }
    }

    #[test]
    fn ten_cycles_including_band_edges_are_required_after_the_last_exit() {
        let points = [
            (0., 0.),
            (20., 0.),
            (20., 2.25),
            (30., 2.25),
            (30., 3.),
            (31., 3.),
            (31., 2.),
            (41., 2.),
        ];
        let until = |end_s| measured(StepWindow { end_s, ..WINDOW }, &points);
        assert_eq!(until(29.).settled_s, None);
        assert_eq!(until(30.).settled_s, Some(0.));
        let last = until(31.);
        assert!(last.peak_at_end && last.left_band_again);
        assert_eq!(last.settled_s, None);
        assert_eq!(until(40.).settled_s, None);
        assert_eq!(until(41.).settled_s, Some(11.));
    }

    #[test]
    fn final_ripple_uses_inner_limits_and_does_not_override_settling() {
        let m = measured(
            WINDOW,
            &[
                (0., 0.),
                (20., 0.),
                (20., 2.),
                (31., 2.),
                (31., 1.),
                (32., 3.),
                (32., 99.),
            ],
        );
        assert_eq!(m.settled_s, Some(0.));
        assert_eq!(m.raw_range, [1., 3.]);
        assert_eq!(m.ripple_pp, 2.);
        assert!(m.ripple_exceeds_band);
        assert!(!m.peak_at_end && !m.left_band_again);
    }

    #[test]
    fn incomplete_record_and_insufficient_window_never_return_metrics() {
        let path =
            std::env::temp_dir().join(format!("litzsim-step-{}.litzwave", std::process::id()));
        let mut wave = Waveform::new([Channel {
            name: "v".into(),
            unit: "V".into(),
        }]);
        for (t, y) in [(0., 0.), (20., 0.), (20., 2.), (32., 2.)] {
            assert!(wave.push(t, [y].into_iter()));
        }
        write(&path, &wave).unwrap();
        let read = |w| step_response(&path, "v", w).unwrap();
        assert!(matches!(read(WINDOW), StepResponse::Measured(_)));
        assert!(matches!(
            read(StepWindow {
                step_s: 19.,
                ..WINDOW
            }),
            StepResponse::InsufficientWindow
        ));
        assert!(matches!(
            read(StepWindow {
                end_s: 20.75,
                ..WINDOW
            }),
            StepResponse::InsufficientWindow
        ));
        assert!(matches!(
            read(StepWindow {
                end_s: 33.,
                ..WINDOW
            }),
            StepResponse::IncompleteRecord
        ));
        std::fs::remove_file(path).unwrap();
    }
}
