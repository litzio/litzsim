//! Search-only extrema of a sin(2πft) + b cos(2πft).
use super::{Device, Kind, same_clock_time};

#[derive(Default)]
pub(super) struct Extrema(Vec<(f64, f64)>);

impl Extrema {
    pub(super) fn new(devices: &[Device], step: f64, has_junctions: bool) -> Self {
        let mut sources = Vec::new();
        if has_junctions {
            for device in devices {
                if let Kind::Sine(a, frequency, b) = device.kind {
                    // Electrical sources do not schedule periodic control events.
                    // Bound optional work even for an arbitrarily high frequency.
                    let rate = 2. * frequency.abs();
                    if rate * step <= 64. {
                        let phase = b.atan2(a * frequency.signum()) / std::f64::consts::PI;
                        sources.push((rate, 0.5 - phase));
                    }
                }
            }
        }
        Self(sources)
    }

    pub(super) fn next(&self, after: f64, target: f64) -> f64 {
        let mut end = target;
        for &(rate, offset) in &self.0 {
            let index = (after * rate - offset).floor() + 1.;
            let mut at = (index + offset) / rate;
            if at <= after || same_clock_time(at, after) {
                at = (index + 1. + offset) / rate;
            }
            if at > after && at < end && !same_clock_time(at, end) {
                end = at;
            }
        }
        end
    }
}
