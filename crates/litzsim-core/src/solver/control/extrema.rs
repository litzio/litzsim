//! Inside a ramp segment, use normalized time u in [0,1]. Only compile
//! paths whose operands can be reduced to lines and one final operation.
use super::{Block, Control, Equation, RecordQuantity};
use crate::solver::{Device, Kind, sine_voltage};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub(super) fn path(blocks: &[Block], order: &[usize], path: &[usize]) -> Vec<usize> {
    let mut nonlinear = false;
    for &i in path {
        let b = &blocks[i];
        if b.clock.is_some() {
            return vec![];
        }
        match &b.equation {
            Equation::Constant(_)
            | Equation::Ramp { .. }
            | Equation::Carrier {
                sawtooth: false, ..
            }
            | Equation::Sum(_)
            | Equation::Gain(_)
            | Equation::Comparator => (),
            Equation::Product(d) if d.len() == 2 && !d.contains(&true) => nonlinear = true,
            Equation::Sin | Equation::Cos | Equation::Atan2 => nonlinear = true,
            Equation::Transform(t) if t.nonlinear() => nonlinear = true,
            _ => return vec![],
        }
    }
    if !nonlinear {
        return vec![];
    }
    order
        .iter()
        .copied()
        .filter(|i| path.binary_search(i).is_ok())
        .collect()
}

#[derive(Clone, Copy)]
pub(super) struct Line {
    base: f64,
    delta: f64,
}

// The ordinary probes are a single pair. On a sloping carrier, successive
// extrema of the difference drift by one period's worth of carrier slope.
#[derive(Clone, Copy)]
pub(in crate::solver) struct Probes {
    times: [f64; 2],
    period: f64,
}

impl Probes {
    fn once(times: [f64; 2]) -> Self {
        Self {
            times,
            period: f64::INFINITY,
        }
    }

    pub(in crate::solver) fn interior(self, end: f64) -> bool {
        self.times[0] < end
    }

    pub(in crate::solver) fn times(self, end: f64) -> impl Iterator<Item = f64> {
        // Bound work for arbitrarily fast ramps. Stop on loss of time
        // resolution. The endpoint remains the last candidate in either case.
        std::iter::successors(Some(self.times), move |pair| {
            let next = pair.map(|t| t + self.period);
            (next[0] > pair[1] && next[0] < end).then_some(next)
        })
        .take(4096)
        .flatten()
        .take_while(move |&t| t < end)
    }
}

// Only an ideal voltage source fixes the sensor reading independently
// of the rest of the circuit. Bind it once, after node assembly.
#[derive(Clone, Copy)]
pub(super) struct SineSensor {
    a: f64,
    frequency: f64,
    b: f64,
    offset: f64,
    gain: f64,
    threshold: f64,
}

impl SineSensor {
    pub(super) fn bind(blocks: &[Block], output: usize, devices: &[Device]) -> Option<Self> {
        let cmp = &blocks[output];
        let plus = &blocks[cmp.inputs[0]];
        let minus = &blocks[cmp.inputs[1]];
        if cmp.clock.is_some() || plus.clock.is_some() || minus.clock.is_some() {
            return None;
        }
        // Negate both terms when the sensor drives the minus input.
        use Equation::{Constant, Sensor};
        use RecordQuantity::Voltage;
        let (index, gain, threshold) = match (&plus.equation, &minus.equation) {
            (Sensor(Voltage, g, i), Constant(c)) => (*i, *g, *c),
            (Constant(c), Sensor(Voltage, g, i)) => (*i, -*g, -*c),
            _ => return None,
        };
        let sensor = &devices[index];
        devices.iter().find_map(|source| {
            let Kind::Sine(a, frequency, b) = source.kind else {
                return None;
            };
            if source.series_resistance != 0. {
                return None;
            }
            let gain = if source.p == sensor.p && source.n == sensor.n {
                gain
            } else if source.p == sensor.n && source.n == sensor.p {
                -gain
            } else {
                return None;
            };
            let offset = 0.5 - b.atan2(a * frequency.signum()) / PI;
            Some(Self {
                a,
                frequency,
                b,
                offset,
                gain,
                threshold,
            })
        })
    }

    fn probes(self, start: f64, end: f64) -> Probes {
        // The same maximum and minimum repeat every period.
        let rate = 2. * self.frequency.abs();
        let index = (start * rate - self.offset).floor() + 1.;
        let at = |i| (i + self.offset) / rate;
        let mut first = at(index);
        if first <= start {
            first = at(index + 1.);
        }
        if first > start && first < end {
            Probes::once([first, first + rate.recip()])
        } else {
            Probes::once([end; 2])
        }
    }
}

impl Control<'_> {
    pub(in crate::solver) fn sine_sensor_difference(&self, index: usize, at: f64) -> Option<f64> {
        let sensor = self.sine_sensors[index]?;
        let value = sine_voltage(sensor.a, sensor.frequency, sensor.b, at) * sensor.gain;
        Some(Self::level_difference(value, sensor.threshold))
    }

    pub(in crate::solver) fn has_sine_sensor(&self, index: usize) -> bool {
        self.sine_sensors[index].is_some()
    }

    pub(in crate::solver) fn extrema(&mut self, index: usize, start: f64, end: f64) -> Probes {
        if let Some(sensor) = self.sine_sensors[index] {
            return sensor.probes(start, end);
        }
        let path = &self.extrema_paths[index];
        if path.is_empty() {
            return Probes::once([end; 2]);
        }
        // Each path overwrites its inputs in evaluation order.
        let lines = &mut self.scratch.lines;
        lines.resize(self.blocks.len(), None);
        for &i in path {
            let block = &self.blocks[i];
            let input = |j: usize| lines[block.inputs[j]];
            lines[i] = match &block.equation {
                Equation::Constant(_) | Equation::Ramp { .. } => {
                    let base = block.equation.source_value(start);
                    Some(Line {
                        base,
                        delta: block.equation.source_value(end) - base,
                    })
                }
                Equation::Gain(g) => input(0).map(|v: Line| Line {
                    base: g * v.base,
                    delta: g * v.delta,
                }),
                Equation::Sum(signs) => signs.iter().enumerate().try_fold(
                    Line {
                        base: 0.,
                        delta: 0.,
                    },
                    |v, (j, s)| {
                        let x = input(j)?;
                        Some(Line {
                            base: v.base + s * x.base,
                            delta: v.delta + s * x.delta,
                        })
                    },
                ),
                _ => None,
            };
        }
        let inputs = &self.blocks[self.comparators[index]].inputs;
        let (curve, reference) = match (lines[inputs[0]], lines[inputs[1]]) {
            (Some(r), None) => (inputs[1], r),
            (None, Some(r)) => (inputs[0], r),
            (None, None) => {
                return ripple(&self.blocks, inputs, lines, start, end)
                    .unwrap_or_else(|| Probes::once([end; 2]));
            }
            _ => return Probes::once([end; 2]),
        };
        let mut times = [end; 2];
        if let Some(points) = turns(&self.blocks[curve], lines, reference.delta) {
            for (at, u) in times.iter_mut().zip(points) {
                if u > 0. && u < 1. {
                    let time = start + (end - start) * u;
                    if time > start {
                        *at = time;
                    }
                }
            }
            if times[1] < times[0] {
                times.swap(0, 1);
            }
        }
        Probes::once(times)
    }
}

// On one triangle flank, d(carrier - bias - gain*sin(angle))/du = 0
// exactly when cos(angle) = carrier_delta / (gain * angle_delta).
fn ripple(
    blocks: &[Block],
    inputs: &[usize],
    lines: &[Option<Line>],
    start: f64,
    end: f64,
) -> Option<Probes> {
    let triangle = |i: usize| {
        matches!(
            blocks[i].equation,
            Equation::Carrier {
                sawtooth: false,
                ..
            }
        )
    };
    let (a, b) = (inputs[0], inputs[1]);
    let (carrier, reference) = if triangle(a) {
        (a, b)
    } else if triangle(b) {
        (b, a)
    } else {
        return None;
    };
    let sum = &blocks[reference];
    let Equation::Sum(signs) = &sum.equation else {
        return None;
    };
    let mut sine = None;
    for (&i, &sign) in sum.inputs.iter().zip(signs) {
        if matches!(blocks[i].equation, Equation::Constant(_)) {
            continue;
        }
        let (j, gain) = match blocks[i].equation {
            Equation::Gain(g) => (blocks[i].inputs[0], sign * g),
            _ => (i, sign),
        };
        if sine.is_some() || !matches!(blocks[j].equation, Equation::Sin) {
            return None;
        }
        sine = Some((lines[blocks[j].inputs[0]]?, gain));
    }
    let (angle, gain) = sine?;
    let wave = &blocks[carrier].equation;
    let slope = wave.source_value(end) - wave.source_value(start);
    let ratio = slope / (gain * angle.delta);
    if !ratio.is_finite() || ratio.abs() >= 1. {
        return None;
    }
    let theta = ratio.acos();
    let scale = (end - start) / angle.delta.abs();
    let mut times = [theta, -theta].map(|phase| {
        let distance = ((phase - angle.base) * angle.delta.signum()).rem_euclid(TAU);
        let at = start + distance * scale;
        if at > start { at } else { start + TAU * scale }
    });
    if times[1] < times[0] {
        times.swap(0, 1);
    }
    if times[0] <= start {
        return None;
    }
    Some(Probes {
        times,
        period: TAU * scale,
    })
}

fn turns(block: &Block, lines: &[Option<Line>], slope: f64) -> Option<[f64; 2]> {
    let input = |j: usize| lines[block.inputs[j]];
    let constant = |j| input(j).filter(|x| x.delta == 0.).map(|x| x.base);
    let (angle, phase) = match &block.equation {
        Equation::Product(_) => {
            let a = input(0)?;
            let b = input(1)?;
            let u = (slope - a.base * b.delta - b.base * a.delta) / (2. * a.delta * b.delta);
            return Some([u, 1.]);
        }
        Equation::Atan2 => {
            // x > 0 keeps atan2 continuous. y' x/(x²+y²) = reference slope.
            let y = input(0)?;
            let x = constant(1)?;
            if x <= 0. || slope == 0. {
                return None;
            }
            let height = (y.delta * x / slope - x * x).sqrt();
            return Some([(-height - y.base) / y.delta, (height - y.base) / y.delta]);
        }
        Equation::Sin => (input(0)?, FRAC_PI_2),
        Equation::Cos => (input(0)?, 0.),
        Equation::Transform(t) if t.nonlinear() => {
            let x = constant(0)?;
            let y = constant(1)?;
            // Evaluate the transform on the two basis vectors of (cos,sin).
            let value = |angle| t.value(|j| [x, y, angle][j], 3);
            (input(2)?, value(FRAC_PI_2).atan2(value(0.)))
        }
        _ => return None,
    };
    if slope != 0. || angle.delta == 0. {
        return None;
    }
    // Against a constant the first maximum and minimum cover every period.
    let distance = ((phase - angle.base) * angle.delta.signum()).rem_euclid(PI);
    let first = if distance == 0. { PI } else { distance };
    Some([first / angle.delta.abs(), (first + PI) / angle.delta.abs()])
}
