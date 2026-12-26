//! Fixed linear constitutive laws. Each emitted branch owns its oriented port
//! and, for storage, the variable whose derivative is driven by the conjugate
//! port quantity. Both matrix backends evaluate the original binary64 inputs.
use super::{Device, Kind, Node, Sample, sine_voltage};
use std::ops::{Add, Div, Mul, Neg};

#[derive(Clone, Copy)]
struct Port {
    p: Node,
    n: Node,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Variable {
    Current,
    Voltage,
}

#[derive(Clone, Copy)]
pub(super) struct Storage {
    pub(super) variable: Variable,
    pub(super) scale: f64,
    pub(super) state: f64,
    pub(super) slope: Option<f64>,
    /// The element's electrical block is restarting after a discontinuity:
    /// integrate with backward Euler and ignore the stored slope.
    pub(super) restart: bool,
}

impl Storage {
    pub(super) fn new(variable: Variable, scale: f64, initial: f64) -> Self {
        Self {
            variable,
            scale,
            state: initial,
            slope: None,
            restart: false,
        }
    }

    fn companion(self, sample: Sample) -> Companion {
        let h = sample.h;
        if h > 0.0
            && let Some(slope) = self.slope
        {
            return match self.variable {
                Variable::Current => Companion::TrapL {
                    l: self.scale,
                    h,
                    slope,
                },
                Variable::Voltage => Companion::TrapC {
                    c: self.scale,
                    h,
                    slope,
                },
            };
        }
        match self.variable {
            Variable::Current if h == 0.0 => Companion::HeldCurrent,
            Variable::Current => Companion::Inductive { l: self.scale, h },
            Variable::Voltage => Companion::Capacitive { h, c: self.scale },
        }
    }
}

// Keep the operands until the backend is known. Using a rounded f64 impedance
// here would change both the exact certificate and the endpoint update.
#[derive(Clone, Copy)]
enum Companion {
    HeldCurrent,
    TrapL { l: f64, h: f64, slope: f64 },
    TrapC { c: f64, h: f64, slope: f64 },
    Inductive { l: f64, h: f64 },
    Capacitive { h: f64, c: f64 },
}

impl Companion {
    fn row<S: Scalar>(self, initial: S, series: f64) -> (bool, S, S) {
        let raw = S::raw;
        match self {
            Self::TrapL { l, h, slope } => {
                let minus_z = -(raw(2.0) * raw(l) / raw(h));
                (
                    true,
                    minus_z.clone() + -raw(series),
                    minus_z * initial + -(raw(l) * raw(slope)),
                )
            }
            Self::TrapC { c, h, slope } => {
                let half = raw(h) / raw(2.0);
                (
                    true,
                    -(raw(series) + half.clone() / raw(c)),
                    initial + half * raw(slope),
                )
            }
            Self::HeldCurrent => (false, raw(1.0), initial),
            Self::Inductive { l, h } => {
                let minus_z = -(raw(l) / raw(h));
                (true, minus_z.clone() + -raw(series), minus_z * initial)
            }
            Self::Capacitive { h, c } => (true, -(raw(series) + raw(h) / raw(c)), initial),
        }
    }

    fn impedance(self, series: f64) -> Impedance {
        match self {
            Self::HeldCurrent => Impedance::Open,
            Self::Capacitive { h: 0.0, .. } if series == 0.0 => Impedance::Ideal,
            Self::TrapL { .. }
            | Self::TrapC { .. }
            | Self::Inductive { .. }
            | Self::Capacitive { .. } => Impedance::Positive,
        }
    }
}

#[derive(Clone, Copy)]
enum Law {
    Short,
    Open,
    Dc(f64),
    Sine(f64, f64, f64),
    Storage(Storage),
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
    Transformer {
        primary: Port,
        secondary: Port,
        index: usize,
        ratio: f64,
    },
}

impl Device<'_> {
    /// Mutable coefficient of a fixed circuit's electrical rows or mode.
    /// Source parameters and wiring are constant over one simulation.
    pub(super) fn mode_coefficient(&self) -> Option<u64> {
        match self.kind {
            Kind::Resistance {
                ohms,
                input: Some(_),
            } => Some(ohms.to_bits()),
            Kind::Diode(_) | Kind::Nmos(_) | Kind::TimedSwitch(_) => {
                Some((u64::from(self.driven) << 1) | u64::from(self.conducting))
            }
            _ => None,
        }
    }

    pub(super) fn storage(&self) -> Option<Storage> {
        match self.kind {
            Kind::Storage(storage) => Some(storage),
            _ => None,
        }
    }

    pub(super) fn held_voltage(&self, sample: Sample) -> Option<f64> {
        self.port_voltage_state()
            .filter(|s| s.companion(sample).impedance(self.series_resistance) == Impedance::Ideal)
            .map(|s| s.state)
    }

    pub(super) fn held_current(&self, sample: Sample) -> bool {
        self.storage()
            .is_some_and(|s| matches!(s.companion(sample), Companion::HeldCurrent))
    }

    fn port_voltage_state(&self) -> Option<Storage> {
        self.storage()
            .filter(|s| s.variable == Variable::Voltage && self.series_resistance == 0.0)
    }

    fn relations(&self, mut emit: impl FnMut(Relation)) {
        let port = Port {
            p: self.p,
            n: self.n,
        };
        let law = match self.kind {
            Kind::IdealTransformer { p2, n2, ratio } => {
                return emit(Relation::Transformer {
                    primary: port,
                    secondary: Port { p: p2, n: n2 },
                    index: self.branch(),
                    ratio,
                });
            }
            Kind::DcCurrent(_) | Kind::Voltmeter => return,
            Kind::Resistance { ohms, .. } => return emit(Relation::Conductance(port, ohms)),
            Kind::Dc(v) => Law::Dc(v),
            Kind::SignalSource { .. } => {
                unreachable!("signal source is stamped by the finite kernel")
            }
            Kind::Sine(a, f, b) => Law::Sine(a, f, b),
            Kind::Storage(storage) => Law::Storage(storage),
            Kind::Diode(_) | Kind::Nmos(_) | Kind::TimedSwitch(_) if self.is_open_switch() => {
                Law::Open
            }
            Kind::Ammeter | Kind::Diode(_) | Kind::Nmos(_) | Kind::TimedSwitch(_) => Law::Short,
        };
        emit(Relation::Branch(Branch {
            port,
            index: self.branch(),
            series: self.series_resistance,
            law,
        }));
    }
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Impedance {
    Open,
    Positive,
    Ideal,
}

pub(super) trait Scalar:
    Clone + Neg<Output = Self> + Div<Output = Self> + Add<Output = Self> + Mul<Output = Self>
{
    fn raw(v: f64) -> Self;
}
impl Scalar for f64 {
    fn raw(v: f64) -> Self {
        v
    }
}
pub(super) trait Matrix {
    type Value: Scalar;
    fn state_supplies_rhs(&self, _branch: usize) -> bool {
        false
    }
    fn add(&mut self, i: Node, j: Node, v: Self::Value);
    fn rhs(&mut self, branch: usize, value: Self::Value);
}

pub(super) fn assemble<M: Matrix>(matrix: &mut M, device: &Device<'_>, sample: Sample) {
    let raw = M::Value::raw;
    device.relations(|relation| match relation {
        Relation::Transformer {
            primary,
            secondary,
            index,
            ratio,
        } => {
            let first = Some(index);
            let second = Some(index + 1);
            for (port, column) in [(primary, first), (secondary, second)] {
                matrix.add(port.p, column, raw(1.0));
                matrix.add(port.n, column, raw(-1.0));
            }
            matrix.add(first, primary.p, raw(1.0));
            matrix.add(first, primary.n, raw(-1.0));
            matrix.add(first, secondary.p, raw(-ratio));
            matrix.add(first, secondary.n, raw(ratio));
            matrix.add(second, first, raw(ratio));
            matrix.add(second, second, raw(1.0));
        }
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
        Relation::Branch(branch) => assemble_branch(matrix, branch, sample),
    });
}

/// Stamp a storage device with a stage's own history in place of its stored
/// one: `storage.state` and `storage.slope` select the companion over `sample.h`.
pub(super) fn assemble_storage<M: Matrix>(
    matrix: &mut M,
    device: &Device<'_>,
    storage: Storage,
    sample: Sample,
) {
    let branch = Branch {
        port: Port {
            p: device.p,
            n: device.n,
        },
        index: device.branch(),
        series: device.series_resistance,
        law: Law::Storage(storage),
    };
    assemble_branch(matrix, branch, sample);
}

fn assemble_branch<M: Matrix>(matrix: &mut M, branch: Branch, sample: Sample) {
    let raw = M::Value::raw;
    let Port { p, n } = branch.port;
    let k = Some(branch.index);
    matrix.add(p, k, raw(1.0));
    matrix.add(n, k, raw(-1.0));
    let (voltage, coefficient, rhs) =
        branch.constitutive_row::<M::Value>(sample, matrix.state_supplies_rhs(branch.index));
    if voltage {
        matrix.add(k, p, raw(1.0));
        matrix.add(k, n, raw(-1.0));
    }
    matrix.add(k, k, coefficient);
    matrix.rhs(branch.index, rhs);
}

impl Branch {
    fn constitutive_row<S: Scalar>(self, sample: Sample, state_supplies_rhs: bool) -> (bool, S, S) {
        let raw = S::raw;
        match self.law {
            Law::Open => (false, raw(1.0), raw(0.0)),
            Law::Short => (true, raw(0.0), raw(0.0)),
            Law::Dc(v) => (true, -raw(self.series), raw(v)),
            Law::Sine(a, frequency, b) => (
                true,
                -raw(self.series),
                if state_supplies_rhs {
                    raw(0.0)
                } else {
                    raw(sine_voltage(a, frequency, b, sample.time))
                },
            ),
            Law::Storage(storage) => storage
                .companion(sample)
                .row(raw(storage.state), self.series),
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
            law: Law::Storage(Storage::new(Variable::Current, 1.0, 0.0)),
        };
        let sample = Sample::step(3.0, 0.0);
        let (voltage, coefficient, rhs) = branch.constitutive_row::<f64>(sample, false);
        assert!(voltage);
        assert_eq!(coefficient.to_bits(), (-1.0_f64 / 3.0).to_bits());
        assert_eq!(rhs.to_bits(), (-0.0_f64).to_bits());
    }
}
