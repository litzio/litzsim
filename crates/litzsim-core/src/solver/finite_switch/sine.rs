//! Search-only extrema of a sin(2πft) + b cos(2πft).
use super::{Device, Kind, same_clock_time};

pub(super) struct Extrema {
    sources: Vec<(f64, f64)>,
    from: f64,
    until: f64,
}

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
        Self {
            sources,
            from: 0.,
            until: 0.,
        }
    }

    pub(super) fn next(&mut self, after: f64, target: f64) -> f64 {
        // A rejected trial can move the search back before the last probe.
        // Reuse only intervals wholly inside the known extremum-free span.
        if target <= self.until && after >= self.from {
            return target;
        }
        self.search(after, target)
    }

    fn search(&mut self, after: f64, target: f64) -> f64 {
        self.from = after;
        self.until = f64::INFINITY;
        let mut end = target;
        for &(rate, offset) in &self.sources {
            let index = (after * rate - offset).floor() + 1.;
            let mut at = (index + offset) / rate;
            if at <= after || same_clock_time(at, after) {
                at = (index + 1. + offset) / rate;
            }
            self.until = self.until.min(at);
            if at > after && at < end && !same_clock_time(at, end) {
                end = at;
            }
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_accepted_edge_invalidates_a_later_probe() {
        let mut extrema = Extrema {
            sources: vec![(2., 0.5)],
            from: 0.,
            until: 0.,
        };
        assert_eq!(extrema.next(0., 1.), 0.25);
        assert_eq!(extrema.next(0.25, 1.), 0.75);
        // A comparator won before the first crest. The following probe
        // ends inside the cached span but starts outside it.
        assert_eq!(extrema.next(0.125, 0.5), 0.25);
    }
}
