//! Fixed linear constitutive laws. Each emitted branch owns its oriented port
//! and, for storage, the variable whose derivative is driven by the conjugate
//! port quantity. Both matrix backends evaluate the original binary64 inputs.
use super::{Device, Kind, Node, Sample, System, sine_voltage};
use num_rational::BigRational as Q;
use num_traits::{One, Zero};
use std::ops::{Add, Div, Mul, Neg};

#[derive(Clone, Copy)]
struct Port {
    p: Node,
    n: Node,
}

#[derive(Clone, Copy)]
enum Variable {
    Current,
    Voltage,
}

#[derive(Clone, Copy)]
enum Law {
    Short,
    Open,
    Dc(f64),
    Sine {
        amplitude: f64,
        frequency: f64,
    },
    Storage {
        variable: Variable,
        scale: f64,
        initial: f64,
    },
}

#[derive(Clone, Copy)]
struct Branch {
    port: Port,
    index: usize,
    series: f64,
    law: Law,
}

enum Relation {
    Conductance(Port, f64),
    Branch(Branch),
}

impl Device<'_> {
    fn relations(&self, mut emit: impl FnMut(Relation)) {
        let port = Port {
            p: self.p,
            n: self.n,
        };
        let law = match self.kind {
            Kind::Voltmeter => return,
            Kind::Resistance { ohms, .. } => return emit(Relation::Conductance(port, ohms)),
            Kind::Dc(v) => Law::Dc(v),
            Kind::Sine(amplitude, frequency) => Law::Sine {
                amplitude,
                frequency,
            },
            Kind::Capacitor(scale, initial) => Law::Storage {
                variable: Variable::Voltage,
                scale,
                initial,
            },
            Kind::Inductor(scale, initial) => Law::Storage {
                variable: Variable::Current,
                scale,
                initial,
            },
            Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) if self.is_open_switch() => {
                Law::Open
            }
            Kind::Ammeter | Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => Law::Short,
        };
        emit(Relation::Branch(Branch {
            port,
            index: self.branch(),
            series: self.series_resistance,
            law,
        }));
    }
}

trait Scalar:
    Clone + Neg<Output = Self> + Div<Output = Self> + Add<Output = Self> + Mul<Output = Self>
{
    fn raw(v: f64) -> Self;
}
impl Scalar for f64 {
    fn raw(v: f64) -> Self {
        v
    }
}
impl Scalar for Q {
    fn raw(v: f64) -> Self {
        Q::from_float(v).expect("finite circuit coefficient")
    }
}

trait Matrix {
    type Value: Scalar;
    fn add(&mut self, i: Node, j: Node, v: Self::Value);
    fn rhs(&mut self, branch: usize, value: Self::Value);
}

impl Matrix for System {
    type Value = f64;
    fn add(&mut self, i: Node, j: Node, v: f64) {
        System::add(self, i, j, v);
    }
    fn rhs(&mut self, branch: usize, value: f64) {
        self.rhs[branch] = value;
    }
}

struct ExactMatrix<'a> {
    rows: &'a mut [Vec<Q>],
    states: &'a [Option<usize>],
}
impl Matrix for ExactMatrix<'_> {
    type Value = Q;
    fn add(&mut self, i: Node, j: Node, v: Q) {
        if let (Some(i), Some(j)) = (i, j) {
            self.rows[i][j] += v;
        }
    }
    fn rhs(&mut self, branch: usize, value: Q) {
        let n = self.rows.len();
        if let Some(k) = self.states[branch] {
            self.rows[branch][n + k] = -Q::one();
        } else {
            self.rows[branch][n] = -value;
        }
    }
}

fn assemble<M: Matrix>(matrix: &mut M, device: &Device<'_>, sample: Sample) {
    let raw = M::Value::raw;
    device.relations(|relation| match relation {
        Relation::Conductance(Port { p, n }, ohms) => {
            let g = if ohms.is_infinite() {
                raw(0.0)
            } else {
                raw(1.0) / raw(ohms)
            };
            matrix.add(p, p, g.clone());
            matrix.add(p, n, -g.clone());
            matrix.add(n, p, -g.clone());
            matrix.add(n, n, g);
        }
        Relation::Branch(branch) => {
            let Port { p, n } = branch.port;
            let k = Some(branch.index);
            matrix.add(p, k, raw(1.0));
            matrix.add(n, k, raw(-1.0));
            let (voltage, coefficient, rhs) = branch.backward_euler::<M::Value>(sample);
            if voltage {
                matrix.add(k, p, raw(1.0));
                matrix.add(k, n, raw(-1.0));
            }
            matrix.add(k, k, coefficient);
            matrix.rhs(branch.index, rhs);
        }
    });
}

impl Branch {
    /// Append this row's storage or source coordinates and their linear right
    /// derivatives on [x,z]. The first coordinate supplies the branch RHS.
    fn initial_states(
        self,
        time: f64,
        n: usize,
        initial: &mut Vec<Q>,
        terms: &mut Vec<(usize, Node, Q)>,
    ) -> Option<usize> {
        let k = initial.len();
        match self.law {
            Law::Storage {
                variable,
                scale,
                initial: value,
            } => {
                initial.push(Q::raw(value));
                let gain = Q::raw(scale).recip();
                match variable {
                    Variable::Current => {
                        terms.push((k, self.port.p, gain.clone()));
                        terms.push((k, self.port.n, -gain));
                    }
                    Variable::Voltage => terms.push((k, Some(self.index), gain)),
                }
            }
            Law::Sine {
                amplitude,
                frequency,
            } => {
                let phase = std::f64::consts::TAU * time * frequency;
                initial.extend([
                    Q::raw(sine_voltage(amplitude, frequency, time)),
                    Q::raw(amplitude * phase.cos()),
                ]);
                let omega = Q::raw(std::f64::consts::TAU * frequency);
                terms.push((k, Some(n + k + 1), omega.clone()));
                terms.push((k + 1, Some(n + k), -omega));
            }
            _ => return None,
        }
        Some(k)
    }

    fn backward_euler<S: Scalar>(self, sample: Sample) -> (bool, S, S) {
        let raw = S::raw;
        match self.law {
            Law::Open => (false, raw(1.0), raw(0.0)),
            Law::Short => (true, raw(0.0), raw(0.0)),
            Law::Dc(v) => (true, -raw(self.series), raw(v)),
            Law::Sine {
                amplitude,
                frequency,
            } => (
                true,
                -raw(self.series),
                raw(sine_voltage(amplitude, frequency, sample.time)),
            ),
            Law::Storage {
                variable: Variable::Current,
                initial,
                ..
            } if sample.h == 0.0 => (false, raw(1.0), raw(initial)),
            Law::Storage {
                variable: Variable::Current,
                initial,
                scale,
            } => {
                let minus_z = -(raw(scale) / raw(sample.h));
                (true, minus_z.clone(), minus_z * raw(initial))
            }
            Law::Storage {
                variable: Variable::Voltage,
                initial,
                scale,
            } => (
                true,
                -(raw(self.series) + raw(sample.h) / raw(scale)),
                raw(initial),
            ),
        }
    }
}

pub(super) fn assemble_float(system: &mut System, device: &Device<'_>, sample: Sample) {
    assemble(system, device, sample);
}
pub(super) fn assemble_exact(
    rows: &mut [Vec<Q>],
    devices: &[Device<'_>],
    sample: Sample,
    model: &Dynamics,
) {
    let mut matrix = ExactMatrix {
        rows,
        states: &model.states,
    };
    for device in devices {
        assemble(&mut matrix, device, sample);
    }
}

pub(super) struct Dynamics {
    pub(super) initial: Vec<Q>,
    pub(super) derivative: Vec<Vec<Q>>,
    states: Vec<Option<usize>>,
}

impl Dynamics {
    pub(super) fn new(devices: &[Device<'_>], n: usize, sample: Sample) -> Self {
        let mut initial = vec![Q::one()];
        let mut states = vec![None; n];
        // Sparse derivative terms are collected until the final state dimension is known.
        let mut terms = Vec::new();
        if sample.h == 0.0 {
            for device in devices {
                device.relations(|relation| {
                    let Relation::Branch(branch) = relation else {
                        return;
                    };
                    states[branch.index] =
                        branch.initial_states(sample.time, n, &mut initial, &mut terms);
                });
            }
        }
        let mut derivative = vec![vec![Q::zero(); n + initial.len()]; initial.len()];
        for (row, column, value) in terms {
            if let Some(column) = column {
                derivative[row][column] += value;
            }
        }
        Self {
            initial,
            derivative,
            states,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // L/h is not representable here. Exact certification must retain the
    // original ratio while the fast path retains the sign of the history RHS.
    #[test]
    fn inductor_companion_uses_native_precision_and_preserves_zero_sign() {
        let branch = Branch {
            port: Port {
                p: Some(0),
                n: None,
            },
            index: 1,
            series: 0.0,
            law: Law::Storage {
                variable: Variable::Current,
                scale: 1.0,
                initial: 0.0,
            },
        };
        let sample = Sample::step(3.0, 0.0);
        let (voltage, coefficient, rhs) = branch.backward_euler::<f64>(sample);
        assert!(voltage);
        assert_eq!(coefficient.to_bits(), (-1.0_f64 / 3.0).to_bits());
        assert_eq!(rhs.to_bits(), (-0.0_f64).to_bits());
        let (voltage, coefficient, rhs) = branch.backward_euler::<Q>(sample);
        assert!(voltage);
        assert_eq!(coefficient, Q::new((-1).into(), 3.into()));
        assert!(rhs.is_zero());
    }
}
