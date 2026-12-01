//! Consistency reduction for a fixed topology. The block row [M | B]
//! denotes M x + B z = 0, where x is the MNA solution and z contains
//! storage and source states. A pure state constraint must also hold
//! after differentiation on a right-open interval.
use super::{Device, Kind, Node, Sample, System, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};

pub(super) type Row = Vec<Q>;

fn exact(value: f64) -> Q {
    Q::from_float(value).expect("finite circuit coefficient")
}

fn zero(size: usize) -> Row {
    vec![Q::zero(); size]
}

fn dot(row: &[Q], vector: &[Q]) -> Q {
    row.iter()
        .zip(vector)
        .filter(|(a, b)| !a.is_zero() && !b.is_zero())
        .map(|(a, b)| a * b)
        .sum()
}

fn subtract(row: &mut [Q], pivot: &[Q], factor: &Q) {
    for (out, value) in row.iter_mut().zip(pivot) {
        if !value.is_zero() {
            *out -= factor * value;
        }
    }
}

/// Reduced row echelon basis including state columns. Returns the pivot
/// if this equation adds information to the fixed-mode system.
fn insert(basis: &mut [Option<Row>], mut row: Row) -> Option<usize> {
    for (i, previous) in basis.iter().enumerate() {
        if let Some(previous) = previous
            && !row[i].is_zero()
        {
            let factor = row[i].clone();
            subtract(&mut row[i..], &previous[i..], &factor);
        }
    }
    let pivot = row.iter().position(|v| !v.is_zero())?;
    let divisor = row[pivot].clone();
    for coefficient in &mut row[pivot..] {
        if !coefficient.is_zero() {
            *coefficient /= &divisor;
        }
    }
    for previous in basis.iter_mut().flatten() {
        if !previous[pivot].is_zero() {
            let factor = previous[pivot].clone();
            subtract(&mut previous[pivot..], &row[pivot..], &factor);
        }
    }
    basis[pivot] = Some(row);
    Some(pivot)
}

fn add_node(row: &mut Row, node: Node, coefficient: &Q) {
    if let Some(i) = node {
        row[i] += coefficient;
    }
}

struct Dynamics {
    initial: Row,
    // Each row gives one derivative as a linear form on [x,z].
    derivative: Vec<Row>,
    sources: Vec<(usize, usize)>,
}

impl Dynamics {
    fn new(devices: &[Device<'_>], n: usize, sample: Sample) -> Self {
        if sample.h > 0.0 {
            return Self {
                initial: vec![Q::one()],
                derivative: vec![zero(n + 1)],
                sources: Vec::new(),
            };
        }
        let mut initial = vec![Q::one()];
        let mut sources = Vec::new();
        for device in devices {
            match device.kind {
                Kind::Inductor(_, i) | Kind::Capacitor(_, i) => {
                    sources.push((device.branch(), initial.len()));
                    initial.push(exact(i));
                }
                Kind::Sine(a, f) => {
                    let phase = std::f64::consts::TAU * sample.time * f;
                    sources.push((device.branch(), initial.len()));
                    initial.extend([
                        exact(super::sine_voltage(a, f, sample.time)),
                        exact(a * phase.cos()),
                    ]);
                }
                _ => {}
            }
        }
        let mut derivative = vec![zero(n + initial.len()); initial.len()];
        let mut i = 1;
        for device in devices {
            match device.kind {
                Kind::Inductor(l, _) => {
                    let gain = exact(l).recip();
                    add_node(&mut derivative[i], device.p, &gain);
                    add_node(&mut derivative[i], device.n, &-gain);
                    i += 1;
                }
                Kind::Capacitor(c, _) => {
                    derivative[i][device.branch()] = exact(c).recip();
                    i += 1;
                }
                Kind::Sine(_, f) => {
                    let omega = exact(std::f64::consts::TAU * f);
                    derivative[i][n + i + 1] = omega.clone();
                    derivative[i + 1][n + i] = -omega;
                    i += 2;
                }
                _ => {}
            }
        }
        Self {
            initial,
            derivative,
            sources,
        }
    }
}

pub(super) fn tied(device: &Device<'_>, derivatives: &[Row]) -> bool {
    derivatives.iter().all(|x| {
        if device.conducting {
            x[device.branch()].is_zero()
        } else {
            let at = |n: Node| n.map_or_else(Q::zero, |i| x[i].clone());
            at(device.p) == at(device.n)
        }
    })
}

pub(super) fn difference(a: &[Row], b: &[Row]) -> Option<(usize, usize, Q, Q)> {
    let empty = zero(a[0].len());
    for k in 0..a.len().max(b.len()) {
        let left = a.get(k).unwrap_or(&empty);
        let right = b.get(k).unwrap_or(&empty);
        if let Some(j) = left.iter().zip(right).position(|(x, y)| x != y) {
            return Some((j, k, left[j].clone(), right[j].clone()));
        }
    }
    None
}

pub(super) enum Candidate {
    Rejected,
    Unbounded(usize),
    Precision(&'static str),
    NonUnique {
        column: usize,
        order: usize,
        low: Q,
        high: Q,
    },
    Valid {
        values: Vec<f64>,
        derivatives: Vec<Row>,
    },
}

/// Compare voltages across the same terminals before row elimination mixes
/// their units or cancels their scale. The forest stores V(node) - V(parent).
/// Tied redundant rows take the forest voltage at this instant. Their branch
/// currents and right-derivative equations remain in the MNA system.
fn reconcile_voltages(
    devices: &[Device<'_>],
    sample: Sample,
    ground: usize,
    n: usize,
    equations: &mut [Row],
) -> bool {
    let mut constraints: Vec<_> = devices
        .iter()
        .filter_map(|device| device.ideal_voltage(sample).map(|v| (device, v)))
        .collect();
    // Preserve zero-drop connections, then sources, then stored voltages.
    constraints.sort_by_key(|(device, _)| match device.kind {
        Kind::Capacitor(..) => 2,
        Kind::Dc(_) | Kind::Sine(..) => 1,
        _ => 0,
    });
    let mut forest: Vec<_> = (0..=ground).map(|i| (i, Q::zero())).collect();
    let reference = |mut i: usize, forest: &[(usize, Q)]| {
        let mut voltage = Q::zero();
        while forest[i].0 != i {
            voltage += &forest[i].1;
            i = forest[i].0;
        }
        (i, voltage)
    };
    for (device, value) in constraints {
        let (p, vp) = reference(device.p.unwrap_or(ground), &forest);
        let (q, vq) = reference(device.n.unwrap_or(ground), &forest);
        let imposed = exact(value);
        let difference = vp - vq;
        let residual = imposed.clone() - &difference;
        if p != q {
            forest[p] = (q, residual);
        } else if !residual.is_zero() {
            let scale = imposed.abs().max(difference.abs());
            let scale = scale.to_f64().unwrap_or(f64::INFINITY);
            if !scale.is_finite()
                || !super::within_relative_tie(residual.to_f64().unwrap_or(f64::INFINITY), scale)
            {
                return false;
            }
            equations[device.branch()][n] += residual;
        }
    }
    true
}

pub(super) fn candidate(devices: &[Device<'_>], system: &mut System, sample: Sample) -> Candidate {
    let n = system.rhs.len();
    for device in devices {
        match device.kind {
            Kind::Sine(_, f)
                if !(std::f64::consts::TAU * f).is_finite()
                    || !(std::f64::consts::TAU * sample.time * f).is_finite() =>
            {
                return Candidate::Precision("sine source phase or angular frequency");
            }
            Kind::Inductor(_, history) | Kind::Capacitor(_, history) if !history.is_finite() => {
                return Candidate::Precision("stored-state history");
            }
            _ => {}
        }
    }
    let model = Dynamics::new(devices, n, sample);
    let d = model.initial.len();
    let mut basis = vec![None; n + d];
    let nodes = devices.iter().filter_map(|d| d.branch).min().unwrap_or(n);
    // Assemble conductances from the original binary64 component values.
    // Converting an already summed f64 nodal diagonal to a rational would
    // turn cancellation/roundoff into a false exact rank certificate.
    let mut equations = vec![zero(n + d); n];
    for device in devices {
        if let Kind::Resistance { ohms, .. } = device.kind {
            if ohms.is_infinite() {
                continue;
            }
            let g = exact(ohms).recip();
            for (node, other) in [(device.p, device.n), (device.n, device.p)] {
                if let Some(i) = node {
                    equations[i][i] += &g;
                    add_node(&mut equations[i], other, &-g.clone());
                }
            }
            continue;
        }
        let Some(j) = device.branch else {
            continue;
        };
        if let Some(i) = device.p {
            equations[i][j] += Q::one();
        }
        if let Some(i) = device.n {
            equations[i][j] -= Q::one();
        }
        let row = &mut equations[j];
        let open = device.is_open_switch();
        if open || (sample.h == 0.0 && matches!(device.kind, Kind::Inductor(..))) {
            row[j] = Q::one();
        } else {
            add_node(row, device.p, &Q::one());
            add_node(row, device.n, &-Q::one());
            let h = exact(sample.h);
            row[j] = match device.kind {
                Kind::Inductor(l, i) => {
                    let z = exact(l) / h;
                    row[n] = &z * exact(i);
                    -z
                }
                Kind::Capacitor(c, v) => {
                    row[n] = -exact(v);
                    -exact(device.series_resistance) - h / exact(c)
                }
                Kind::Dc(v) => {
                    row[n] = -exact(v);
                    -exact(device.series_resistance)
                }
                Kind::Sine(a, f) => {
                    row[n] = -exact(super::sine_voltage(a, f, sample.time));
                    -exact(device.series_resistance)
                }
                _ => Q::zero(),
            };
        }
        if let Some((_, k)) = model.sources.iter().find(|(branch, _)| *branch == j) {
            row[n] = Q::zero();
            row[n + k] = -Q::one();
        }
    }
    if !reconcile_voltages(devices, sample, nodes, n, &mut equations) {
        return Candidate::Rejected;
    }
    for row in equations {
        insert(&mut basis, row);
    }

    loop {
        let constraints: Vec<Row> = basis[n..].iter().flatten().cloned().collect();
        let mut added = false;
        for row in constraints {
            if !dot(&row[n..], &model.initial).is_zero() {
                return Candidate::Rejected;
            }
            let mut differentiated = zero(n + d);
            for (factor, derivative) in row[n..].iter().zip(&model.derivative) {
                if !factor.is_zero() {
                    subtract(&mut differentiated, derivative, &-factor);
                }
            }
            added |= insert(&mut basis, differentiated).is_some();
        }
        if !added {
            break;
        }
    }

    // A free common potential is orthogonal to each admissible voltage
    // translation at the minimum-norm representative. Binding diode
    // inequalities are tested by the corresponding closed candidates.
    let mut gauges = Vec::new();
    let mut directions = Vec::new();
    let mut free_columns = Vec::new();
    for j in 0..n {
        if basis[j].is_some() {
            continue;
        }
        let mut direction = zero(n + d);
        for i in 0..n {
            direction[i] = if i == j {
                Q::one()
            } else {
                basis[i].as_ref().map_or_else(Q::zero, |row| -&row[j])
            };
        }
        if model
            .derivative
            .iter()
            .any(|row| !dot(row, &direction).is_zero())
        {
            return Candidate::Precision("fixed-mode storage derivative");
        }
        if direction[nodes..n].iter().any(|v| !v.is_zero()) {
            free_columns.push(j);
            directions.push(direction);
        } else {
            for &i in &system.contracted_nodes {
                direction[i] = Q::zero();
            }
            gauges.push(direction);
        }
    }
    for gauge in gauges {
        insert(&mut basis, gauge);
    }
    let mut state = model.initial.clone();
    let mut derivatives = Vec::new();
    // The direct sum of two mode dynamics has dimension at most 2d.
    for _ in 0..2 * d {
        let x: Row = basis[..n]
            .iter()
            .map(|r| r.as_ref().map_or_else(Q::zero, |r| -dot(&r[n..], &state)))
            .collect();
        let combined: Row = x.iter().chain(&state).cloned().collect();
        state = model
            .derivative
            .iter()
            .map(|row| dot(row, &combined))
            .collect();
        derivatives.push(x);
        if state.iter().all(Zero::is_zero) {
            break;
        }
    }
    let mut bounds = Vec::new();
    for (device, sign) in devices
        .iter()
        .filter_map(|dev| switch_sign(dev).map(|sign| (dev, sign)))
    {
        let margin = |x: &Row| {
            let raw = if device.conducting {
                x[device.branch()].clone()
            } else {
                let v = |node: Node| node.map_or_else(Q::zero, |i| x[i].clone());
                v(device.n) - v(device.p)
            };
            if sign > 0.0 { raw } else { -raw }
        };
        let mut bound: Row = directions.iter().map(&margin).collect();
        let series: Row = derivatives.iter().map(&margin).collect();
        if bound.iter().all(Zero::is_zero) {
            // Cayley-Hamilton certifies zero after d exact zero coefficients.
            if series
                .iter()
                .take(d)
                .find(|v| !v.is_zero())
                .is_some_and(Signed::is_negative)
            {
                return Candidate::Rejected;
            }
        } else {
            bound.extend(series);
            bounds.push(bound);
        }
    }
    if !directions.is_empty() {
        // Each free circulation is subject to all conducting branches'
        // one-sided current constraints, even when its MNA column is free.
        // Project those inequalities before declaring the mode non-unique.
        let mut ambiguous = None;
        for (j, direction) in directions.iter().enumerate() {
            match projection(&bounds, directions.len(), j, derivatives.len()) {
                Ok((value, high)) => {
                    if let Some((k, (a, b))) = value
                        .iter()
                        .zip(&high)
                        .enumerate()
                        .find(|(_, (a, b))| a != b)
                    {
                        ambiguous = Some(Candidate::NonUnique {
                            column: free_columns[j],
                            order: k,
                            low: a.clone(),
                            high: b.clone(),
                        });
                        continue;
                    }
                    for (x, amount) in derivatives.iter_mut().zip(value) {
                        for (v, component) in x.iter_mut().zip(direction) {
                            *v += component * &amount;
                        }
                    }
                }
                Err(()) => return Candidate::Rejected,
            }
        }
        if let Some(witness) = ambiguous {
            return witness;
        }
    }
    match super::potential::representative(devices, &derivatives, nodes, &system.contracted_nodes) {
        super::potential::Potential::Minimum => {}
        super::potential::Potential::Unbounded(i) => return Candidate::Unbounded(i),
        super::potential::Potential::NotMinimum => return Candidate::Rejected,
    }
    let Some(values) = derivatives[0]
        .iter()
        .map(ToPrimitive::to_f64)
        .collect::<Option<Vec<_>>>()
    else {
        return Candidate::Precision("conversion of the electrical solution to binary64");
    };
    if values.iter().any(|v| !v.is_finite()) {
        return Candidate::Precision("conversion of the electrical solution to binary64");
    }
    Candidate::Valid {
        values,
        derivatives,
    }
}

/// Fourier-Motzkin elimination only on a singular mode's free currents.
/// Constants are ordered lexicographically by their right derivatives.
fn projection(bounds: &[Row], variables: usize, target: usize, d: usize) -> Result<(Row, Row), ()> {
    let mut rows = bounds.to_vec();
    for i in (0..variables).filter(|&i| i != target) {
        let mut next: Vec<_> = rows.iter().filter(|r| r[i].is_zero()).cloned().collect();
        for lower in rows.iter().filter(|r| r[i].is_positive()) {
            for upper in rows.iter().filter(|r| r[i].is_negative()) {
                let bound = lower
                    .iter()
                    .zip(upper)
                    .map(|(a, b)| a / &lower[i] - b / &upper[i])
                    .collect();
                next.push(bound);
            }
        }
        rows = next;
    }
    let (mut lower, mut upper): (Option<Row>, Option<Row>) = (None, None);
    for row in rows {
        let a = &row[target];
        let series = &row[variables..];
        if a.is_zero() {
            if series
                .iter()
                .find(|v| !v.is_zero())
                .is_some_and(Signed::is_negative)
            {
                return Err(());
            }
            continue;
        }
        let value: Row = series.iter().map(|v| -v / a).collect();
        if a.is_positive() {
            if lower.as_ref().is_none_or(|old| value > *old) {
                lower = Some(value);
            }
        } else if upper.as_ref().is_none_or(|old| value < *old) {
            upper = Some(value);
        }
    }
    match (lower, upper) {
        (Some(a), Some(b)) if a > b => Err(()),
        (Some(a), Some(b)) => Ok((a, b)),
        (Some(a), None) => {
            let mut b = a.clone();
            b[0] += Q::one();
            Ok((a, b))
        }
        (None, Some(b)) => {
            let mut a = b.clone();
            a[0] -= Q::one();
            Ok((a, b))
        }
        (None, None) => {
            let a = zero(d);
            let mut b = a.clone();
            b[0] = Q::one();
            Ok((a, b))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::{Record, TimedSwitch, solve_fixed};

    #[test]
    fn zero_crossing_bridge_requires_second_order_forward_current() {
        // Nodes: AC+, AC-, rectified input, boost switch, output.
        let definitions = [
            ("V", Kind::Sine(100.0, 60.0), Some(0), Some(1)),
            ("DA", Kind::Diode, Some(0), Some(2)),
            ("DB", Kind::Diode, Some(1), Some(2)),
            ("DC", Kind::Diode, None, Some(0)),
            ("DD", Kind::Diode, None, Some(1)),
            ("L", Kind::Inductor(250e-6, 0.0), Some(2), Some(3)),
            (
                "Q",
                Kind::TimedSwitch(TimedSwitch {
                    at: 1.0,
                    initially_closed: true,
                }),
                Some(3),
                None,
            ),
            ("D", Kind::Diode, Some(3), Some(4)),
            ("C", Kind::Capacitor(470e-6, 0.0), Some(4), None),
            (
                "R",
                Kind::Resistance {
                    ohms: 8.0,
                    input: None,
                },
                Some(4),
                None,
            ),
        ];
        let mut n = 5;
        let mut devices: Vec<_> = definitions
            .into_iter()
            .map(|(id, kind, p, node)| {
                let branch = if matches!(kind, Kind::Resistance { .. }) {
                    None
                } else {
                    n += 1;
                    Some(n - 1)
                };
                Device {
                    id,
                    kind,
                    p,
                    n: node,
                    branch,
                    record: Record::default(),
                    series_resistance: 0.0,
                    driven: id == "Q",
                    conducting: false,
                }
            })
            .collect();
        let mut system = System::new(n);
        let sample = Sample::step(0.0, 0.0);
        solve_fixed(&mut devices, &mut system, sample, false).unwrap();
        let Candidate::Valid { derivatives, .. } = candidate(&devices, &mut system, sample) else {
            panic!("invalid selected mode")
        };
        let slope = 100.0 * 60.0 * std::f64::consts::TAU;
        for id in ["L", "DA", "DD"] {
            let j = devices.iter().find(|d| d.id == id).unwrap().branch();
            assert!(derivatives[0][j].is_zero() && derivatives[1][j].is_zero());
            assert!((derivatives[2][j].to_f64().unwrap() / (slope / 250e-6) - 1.0).abs() < 1e-14);
        }
        assert!(
            ((derivatives[1][2].clone() - &derivatives[1][3])
                .to_f64()
                .unwrap()
                / slope
                - 1.0)
                .abs()
                < 1e-14
        );
    }
}
