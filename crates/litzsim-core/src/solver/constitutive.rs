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
}

impl Storage {
    pub(super) fn new(variable: Variable, scale: f64, initial: f64) -> Self {
        Self {
            variable,
            scale,
            state: initial,
            slope: None,
        }
    }

    pub(super) fn exact_history(self, sample: Sample, initial: Q) -> Q {
        self.history(sample, initial)
    }

    pub(super) fn history<S: Scalar>(self, sample: Sample, initial: S) -> S {
        self.companion(sample).row(initial, 0.).2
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
                    minus_z.clone(),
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
                (true, minus_z.clone(), minus_z * initial)
            }
            Self::Capacitive { h, c } => (true, -(raw(series) + raw(h) / raw(c)), initial),
        }
    }

    fn voltage_increment(self, current: f64) -> Option<f64> {
        match self {
            Self::TrapC { c, h, slope } => Some((h * 0.5) * (slope + current / c)),
            Self::Capacitive { h, c } if h > 0.0 => Some((h / c) * current),
            _ => None,
        }
    }

    fn endpoint(self, initial: f64, current: f64) -> f64 {
        match self {
            Self::TrapL { .. } | Self::Inductive { .. } => current,
            _ => self
                .voltage_increment(current)
                .map_or(initial, |delta| initial + delta),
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
    Sine { amplitude: f64, frequency: f64 },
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
            Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_) => {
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

    pub(super) fn certifies_storage_trial(&self, sample: Sample, x: &[f64]) -> bool {
        let storage = self.storage().expect("trial storage coordinate");
        let (_, coefficient, history) = storage
            .companion(sample)
            .row(storage.state, self.series_resistance);
        super::audit::certifies_row(
            history,
            [
                (1.0, super::node(x, self.p)),
                (-1.0, super::node(x, self.n)),
                (coefficient, x[self.branch()]),
            ]
            .into_iter(),
        )
    }

    pub(super) fn needs_exact_endpoint(&self, sample: Sample, x: &[f64]) -> bool {
        let Some(storage) = self.storage().filter(|s| {
            s.variable == Variable::Voltage && (s.slope.is_some() || self.series_resistance == 0.)
        }) else {
            return false;
        };
        let Some(delta) = storage
            .companion(sample)
            .voltage_increment(x[self.branch()])
        else {
            return false;
        };
        let mut scale = storage.state.abs().max(delta.abs());
        if let Some(slope) = storage.slope {
            scale = scale
                .max((0.5 * sample.h * slope).abs())
                .max((0.5 * sample.h * x[self.branch()] / storage.scale).abs());
        }
        let roundoff = f64::EPSILON * scale;
        !super::within_relative_tie(roundoff, (storage.state + delta).abs())
    }

    pub(super) fn exact_endpoint(
        &self,
        solution: &[Q],
        time: f64,
    ) -> Result<Option<f64>, super::Error> {
        if !self.has_exact_voltage_endpoint() {
            return Ok(None);
        }
        let at = |node: Node| node.map_or_else(Q::zero, |j| solution[j].clone());
        let mut voltage = at(self.p) - at(self.n);
        if self.series_resistance != 0.0 {
            voltage -= Q::raw(self.series_resistance) * &solution[self.branch()];
        }
        num_traits::ToPrimitive::to_f64(&voltage)
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| {
                super::Error::invalid(self.id, format!("Non-finite capacitor voltage at {time} s"))
            })
    }

    pub(super) fn has_exact_voltage_endpoint(&self) -> bool {
        self.storage().is_some_and(|s| {
            s.variable == Variable::Voltage && (s.slope.is_some() || self.series_resistance == 0.)
        })
    }

    pub(super) fn step_impedance(&self, sample: Sample) -> Impedance {
        let mut result = Impedance::Open;
        self.relations(|relation| {
            result = match relation {
                Relation::Conductance(_, r) if r.is_infinite() => Impedance::Open,
                Relation::Conductance(..) => Impedance::Positive,
                Relation::Transformer { .. } => Impedance::Ideal,
                Relation::Branch(b) => match b.law {
                    Law::Open => Impedance::Open,
                    Law::Storage(s) => s.companion(sample).impedance(b.series),
                    Law::Dc(_) | Law::Sine { .. } if b.series > 0.0 => Impedance::Positive,
                    _ => Impedance::Ideal,
                },
            }
        });
        result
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
            Kind::Voltmeter => return,
            Kind::Resistance { ohms, .. } => return emit(Relation::Conductance(port, ohms)),
            Kind::Dc(v) => Law::Dc(v),
            Kind::Sine(amplitude, frequency) => Law::Sine {
                amplitude,
                frequency,
            },
            Kind::Storage(storage) => Law::Storage(storage),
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

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Impedance {
    Open,
    Positive,
    Ideal,
    Tied,
}

impl System {
    // Exact endpoints are emitted in device order by the selected candidate.
    // Trial solves may replace that scratch space, but never write a history.
    pub(super) fn accept_storage(
        &mut self,
        devices: &mut [Device<'_>],
        sample: Sample,
    ) -> Result<(), super::Error> {
        if sample.h > 0.0 {
            if let Some(x) = self.winding_solution.take() {
                super::cutsets::accept(devices, &mut self.rhs, x)?;
            } else {
                self.singletons.settle(devices, &mut self.rhs);
            }
        }
        let reduction = self.voltage_modes.get(devices, self.rhs.len(), sample);
        let mut exact = self.exact_endpoints.drain(..).peekable();
        for (index, device) in devices.iter_mut().enumerate() {
            let voltage = device.voltage(&self.rhs);
            let Kind::Storage(storage) = &mut device.kind else {
                continue;
            };
            storage.state = if let Some((_, state)) = exact.next_if(|(i, _)| *i == index) {
                state
            } else if reduction.as_ref().is_some_and(|r| r.contains(index)) {
                voltage
            } else {
                storage
                    .companion(sample)
                    .endpoint(storage.state, self.rhs[device.branch.unwrap()])
            };
            if sample.h > 0.0 && storage.slope.is_some() {
                storage.slope = Some(
                    match storage.variable {
                        Variable::Current => voltage,
                        Variable::Voltage => self.rhs[device.branch.unwrap()],
                    } / storage.scale,
                );
                if !storage.state.is_finite() || !storage.slope.is_some_and(f64::is_finite) {
                    return Err(super::Error::new(
                        "insufficientPrecision",
                        format!(
                            "Non-finite storage history at {} s: {}",
                            sample.time, device.id
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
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
impl Scalar for Q {
    fn raw(v: f64) -> Self {
        Q::from_float(v).expect("finite circuit coefficient")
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
    fn state_supplies_rhs(&self, branch: usize) -> bool {
        self.states.get(branch).copied().flatten().is_some()
    }
    fn add(&mut self, i: Node, j: Node, v: Q) {
        if let (Some(i), Some(j)) = (i, j) {
            self.rows[i][j] += v;
        }
    }
    fn rhs(&mut self, branch: usize, value: Q) {
        let n = self.rows.len();
        if let Some(k) = self.states.get(branch).copied().flatten() {
            self.rows[branch][n + k] = -Q::one();
        } else {
            self.rows[branch][n] = -value;
        }
    }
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
        Relation::Branch(branch) => {
            let Port { p, n } = branch.port;
            let k = Some(branch.index);
            matrix.add(p, k, raw(1.0));
            matrix.add(n, k, raw(-1.0));
            let (voltage, coefficient, rhs) = branch
                .constitutive_row::<M::Value>(sample, matrix.state_supplies_rhs(branch.index));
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
        event: Option<(&super::commutation::Root, &Device<'_>)>,
        initial: &mut Vec<Q>,
        terms: &mut Vec<(usize, Node, Q)>,
    ) -> Option<usize> {
        let k = initial.len();
        match self.law {
            Law::Storage(Storage {
                variable,
                scale,
                state: value,
                ..
            }) => {
                initial.push(
                    event
                        .and_then(|(e, d)| e.storage(d))
                        .unwrap_or_else(|| Q::raw(value)),
                );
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
                let (value, quadrature) = if let Some((e, d)) = event {
                    e.source(d).expect("event contains each sine source")
                } else {
                    let phase = std::f64::consts::TAU * time * frequency;
                    (
                        Q::raw(sine_voltage(amplitude, frequency, time)),
                        Q::raw(amplitude * phase.cos()),
                    )
                };
                initial.extend([value, quadrature]);
                let omega = Q::raw(std::f64::consts::TAU * frequency);
                terms.push((k, Some(n + k + 1), omega.clone()));
                terms.push((k + 1, Some(n + k), -omega));
            }
            _ => return None,
        }
        Some(k)
    }

    fn constitutive_row<S: Scalar>(self, sample: Sample, state_supplies_rhs: bool) -> (bool, S, S) {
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
                if state_supplies_rhs {
                    raw(0.0)
                } else {
                    raw(sine_voltage(amplitude, frequency, sample.time))
                },
            ),
            Law::Storage(storage) => storage
                .companion(sample)
                .row(raw(storage.state), self.series),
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
    model: Option<&Dynamics>,
) {
    let mut matrix = ExactMatrix {
        rows,
        states: model.map_or(&[], |m| m.states.as_slice()),
    };
    for device in devices {
        assemble(&mut matrix, device, sample);
        if sample.h > 0.0
            && let Some(history) = &device.winding_history
        {
            let n = matrix.rows.len();
            matrix.rows[device.branch()][n] = -history.rhs(device, sample, &history.current);
        }
    }
}

pub(super) struct Dynamics {
    pub(super) initial: Vec<Q>,
    pub(super) derivative: Vec<Vec<Q>>,
    states: Vec<Option<usize>>,
}

impl Dynamics {
    pub(super) fn at(
        devices: &[Device<'_>],
        n: usize,
        sample: Sample,
        event: Option<&super::commutation::Root>,
    ) -> Self {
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
                    let state = branch.initial_states(
                        sample.time,
                        n,
                        event.map(|root| (root, device)),
                        &mut initial,
                        &mut terms,
                    );
                    if event.is_none()
                        && let (Some(k), Some(h)) = (state, &device.winding_history)
                    {
                        initial[k] = h.current.clone();
                    }
                    states[branch.index] = state;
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
            law: Law::Storage(Storage::new(Variable::Current, 1.0, 0.0)),
        };
        let sample = Sample::step(3.0, 0.0);
        let (voltage, coefficient, rhs) = branch.constitutive_row::<f64>(sample, false);
        assert!(voltage);
        assert_eq!(coefficient.to_bits(), (-1.0_f64 / 3.0).to_bits());
        assert_eq!(rhs.to_bits(), (-0.0_f64).to_bits());
        let (voltage, coefficient, rhs) = branch.constitutive_row::<Q>(sample, false);
        assert!(voltage);
        assert_eq!(coefficient, Q::new((-1).into(), 3.into()));
        assert!(rhs.is_zero());
    }
}
