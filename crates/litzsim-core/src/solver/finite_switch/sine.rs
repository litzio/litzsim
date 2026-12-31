//! Search-only extrema of a sin(2πft) + b cos(2πft).
use super::{Device, Kind, Node, same_clock_time};
use std::collections::{BTreeMap, BTreeSet};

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
        if sources.len() >= 2 {
            add_series_extrema(devices, step, &mut sources);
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

fn add_series_extrema(devices: &[Device], step: f64, sources: &mut Vec<(f64, f64)>) {
    let mut terminals = BTreeMap::<Node, Vec<usize>>::new();
    for (i, d) in devices.iter().enumerate() {
        // Voltmeters, node probes and voltage sensors draw no current.
        if matches!(d.kind, Kind::Voltmeter) {
            continue;
        }
        for node in [d.p, d.n] {
            terminals.entry(node).or_default().push(i);
        }
        if let Some((p, n, _)) = d.transformer() {
            for node in [p, n] {
                terminals.entry(node).or_default().push(i);
            }
        }
    }
    let other_terminal = |i, node| {
        let &[x, y] = terminals.get(&node)?.as_slice() else {
            return None;
        };
        let other = if i == x { y } else { x };
        (other != i).then_some(other)
    };
    // Keep maximal untapped chains, including those driving dynamic loads.
    // Ground ends a chain. Closed rings have no starting point.
    let neighbor = |i, node: Node| {
        node?;
        other_terminal(i, node).filter(|&j| matches!(devices[j].kind, Kind::Sine(..)))
    };
    let mut emit = |f: f64, a: f64, b: f64| {
        if (a != 0. || b != 0.) && a.is_finite() && b.is_finite() {
            let phase = b.atan2(a * f.signum()) / std::f64::consts::PI;
            sources.push((2. * f.abs(), 0.5 - phase));
        }
    };
    for (first, d) in devices.iter().enumerate() {
        let Kind::Sine(_, f, _) = d.kind else {
            continue;
        };
        let rate = 2. * f.abs();
        if rate * step > 64. {
            continue;
        }
        for start in [d.p, d.n] {
            if neighbor(first, start).is_some() {
                continue;
            }
            let (mut i, mut entry) = (first, start);
            let (mut a, mut b) = (0., 0.);
            loop {
                let source = &devices[i];
                let Kind::Sine(x, frequency, y) = source.kind else {
                    unreachable!()
                };
                if frequency != f || source.series_resistance != 0. {
                    break;
                }
                let (sign, exit) = if source.p == entry {
                    (1., source.n)
                } else {
                    (-1., source.p)
                };
                a += sign * x;
                b += sign * y;
                if let Some(next) = neighbor(i, exit) {
                    (i, entry) = (next, exit);
                    continue;
                }
                // Both ends walk the same chain. Emit only once, never for
                // a single source, a shorted chain or an exact cancellation.
                if first < i && start != exit {
                    emit(f, a, b);
                }
                break;
            }
        }
    }

    // A blocked diode and its series resistors form a fixed divider.
    // Only look for line voltages across such loads, not every phase pair.
    let mut pairs = BTreeSet::new();
    for (i, d) in devices.iter().enumerate() {
        if !matches!(d.kind, Kind::Diode(_)) {
            continue;
        }
        let end = |mut node| {
            let mut prev = i;
            while let Some(j) = other_terminal(prev, node) {
                let part = &devices[j];
                if !matches!(
                    part.kind,
                    Kind::Resistance { input: None, .. } | Kind::Ammeter
                ) {
                    break;
                }
                node = if node == part.p { part.n } else { part.p };
                prev = j;
            }
            node
        };
        let (p, n) = (end(d.p), end(d.n));
        if p != n
            && pairs.insert((p.min(n), p.max(n)))
            && let Some((f, a, b)) = tapped_voltage(devices, &terminals, p, n, step)
        {
            emit(f, a, b);
        }
    }
}

// Ideal voltage drops add along the path even through a grounded or
// branched neutral. A path without an internal tap was already emitted.
fn tapped_voltage(
    devices: &[Device],
    terminals: &BTreeMap<Node, Vec<usize>>,
    start: Node,
    end: Node,
    step: f64,
) -> Option<(f64, f64, f64)> {
    let mut seen = BTreeSet::from([start]);
    let mut stack = vec![(start, None, 0., 0., false)];
    while let Some((node, frequency, a, b, tapped)) = stack.pop() {
        let attached = &terminals[&node];
        let tapped = tapped || (node != start && (node.is_none() || attached.len() > 2));
        for &i in attached {
            let d = &devices[i];
            let Kind::Sine(x, f, y) = d.kind else {
                continue;
            };
            if d.series_resistance != 0.
                || frequency.is_some_and(|v| v != f)
                || 2. * f.abs() * step > 64.
            {
                continue;
            }
            let (sign, next) = if node == d.p { (1., d.n) } else { (-1., d.p) };
            if !seen.insert(next) {
                continue;
            }
            let (a, b) = (a + sign * x, b + sign * y);
            if next == end {
                return tapped.then_some((f, a, b));
            }
            stack.push((next, Some(f), a, b, tapped));
        }
    }
    None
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

    fn device(p: usize, n: usize, kind: Kind) -> Device<'static> {
        Device {
            id: "",
            kind,
            p: Some(p),
            n: Some(n),
            branch: None,
            record: Default::default(),
            series_resistance: 0.,
            driven: false,
            conducting: false,
        }
    }

    #[test]
    fn series_extrema_follow_terminal_direction_and_revisit_a_rejected_crest() {
        let a = device(0, 1, Kind::Sine(1., 1., 0.));
        let b = device(1, 2, Kind::Sine(0., 1., 1.));
        let mut probes = Extrema::new(&[a.clone(), b.clone()], 1., true);
        assert_eq!(probes.next(0., 1.), 0.125);
        assert_eq!(probes.next(0.125, 1.), 0.25);
        // A comparator won before the composite crest.
        assert_eq!(probes.next(0.0625, 0.2), 0.125);
        let reversed = device(2, 1, b.kind.clone());
        let mut probes = Extrema::new(&[a.clone(), reversed], 1., true);
        assert_eq!(probes.next(0.25, 1.), 0.375);
        let c = device(3, 2, Kind::Sine(0.5, 1., 0.));
        let mut probes = Extrema::new(&[b, c, a], 1., true);
        assert_eq!(probes.sources.len(), 4);
        assert!((probes.next(0., 1.) - 0.5_f64.atan() / std::f64::consts::TAU).abs() < 1e-15);
    }

    #[test]
    fn series_extrema_skip_cancellation_taps_and_intervening_devices() {
        let a = device(0, 1, Kind::Sine(1., 1., 0.));
        let b = device(1, 2, Kind::Sine(0., 1., 1.));
        let resistor = Kind::Resistance {
            ohms: 1.,
            input: None,
        };
        let mut lossy = b.clone();
        lossy.series_resistance = 1.;
        for devices in [
            vec![a.clone(), device(2, 1, a.kind.clone())],
            vec![a.clone(), device(1, 2, Kind::Sine(0., 2., 1.))],
            vec![a.clone(), lossy],
            vec![a.clone(), b.clone(), device(1, 3, resistor.clone())],
            vec![
                a.clone(),
                b.clone(),
                device(
                    3,
                    4,
                    Kind::IdealTransformer {
                        p2: Some(1),
                        n2: None,
                        ratio: 1.,
                    },
                ),
            ],
            vec![a, device(1, 3, resistor), device(3, 2, b.kind)],
        ] {
            assert_eq!(Extrema::new(&devices, 1., true).sources.len(), 2);
        }
    }
}
