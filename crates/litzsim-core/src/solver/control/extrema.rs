//! Inside a ramp segment, use normalized time u in [0,1]. Only compile
//! paths whose operands can be reduced to lines and one final operation.
use super::{Block, Control, Equation};
use std::f64::consts::{FRAC_PI_2, PI};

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

impl Control<'_> {
    pub(in crate::solver) fn extrema(&mut self, index: usize, start: f64, end: f64) -> [f64; 2] {
        let path = &self.extrema_paths[index];
        if path.is_empty() {
            return [end; 2];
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
            _ => return [end; 2],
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
        times
    }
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
