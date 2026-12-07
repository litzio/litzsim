//! Consistency reduction for a fixed topology. The block row [M | B]
//! denotes M x + B z = 0, where x is the MNA solution and z contains
//! storage and source states. A pure state constraint must also hold
//! after differentiation on a right-open interval.
pub(super) mod instant;
pub(super) mod series;
pub(super) mod sharing;
pub(super) use series::{Cache, Series};
mod voltage;
pub(super) use voltage::cycle_groups;

use super::audit::ExactRows;
use super::constitutive::{Dynamics, assemble_exact};
use super::{Device, Kind, Node, Sample, System, switch_sign};
use num_bigint::BigInt;
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};

pub(super) type Row = Vec<Q>;

fn exact(value: f64) -> Q {
    Q::from_float(value).expect("finite circuit coefficient")
}

fn zero(size: usize) -> Row {
    vec![Q::zero(); size]
}

pub(super) fn dot(row: &[Q], vector: &[Q]) -> Q {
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
pub(super) fn insert(basis: &mut [Option<Row>], mut row: Row) -> Option<usize> {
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

/// Reduce exact rows to their canonical RREF. Keep integer rows primitive
/// during elimination so that a zero in the pivot column needs no work.
pub(super) fn reduce(rows: Vec<Row>, width: usize) -> Vec<Option<Row>> {
    use num_integer::Integer;
    let mut matrix: Vec<_> = rows
        .iter()
        .map(|row| series::integer_coordinates(row).0)
        .collect();
    let mut pivots = Vec::new();
    for column in 0..width {
        let rank = pivots.len();
        let Some(index) = (rank..matrix.len())
            .filter(|&i| !matrix[i][column].is_zero())
            .min_by_key(|&i| matrix[i][column].bits())
        else {
            continue;
        };
        matrix.swap(rank, index);
        let (above, rest) = matrix.split_at_mut(rank);
        let (pivot_row, below) = rest.split_first_mut().unwrap();
        let pivot = &pivot_row[column];
        for row in above.iter_mut().chain(below) {
            let entry = std::mem::take(&mut row[column]);
            if entry.is_zero() {
                continue;
            }
            // Cross-multiply by coprime factors, then remove content. Each
            // operation is a nonzero row scaling or an exact row addition.
            let common = pivot.gcd(&entry);
            let scale = pivot / &common;
            let factor = entry / common;
            for (j, (value, other)) in row.iter_mut().zip(pivot_row.iter()).enumerate() {
                if j != column {
                    if !value.is_zero() && !scale.is_one() {
                        *value *= &scale;
                    }
                    if !other.is_zero() {
                        *value -= &factor * other;
                    }
                }
            }
            let content = row
                .iter()
                .filter(|x| !x.is_zero())
                .fold(BigInt::zero(), |gcd, value| {
                    if gcd.is_one() { gcd } else { gcd.gcd(value) }
                });
            if !content.is_zero() && !content.is_one() {
                for value in row.iter_mut().filter(|x| !x.is_zero()) {
                    *value /= &content;
                }
            }
        }
        pivots.push(column);
        if pivots.len() == matrix.len() {
            break;
        }
    }
    let mut basis = vec![None; width];
    for (column, row) in pivots.into_iter().zip(matrix) {
        let pivot = &row[column];
        basis[column] = Some(
            row.iter()
                .map(|value| {
                    if value.is_zero() {
                        Q::zero()
                    } else {
                        Q::new(value.clone(), pivot.clone())
                    }
                })
                .collect(),
        );
    }
    basis
}

pub(super) fn rectifier_margin(device: &Device<'_>, x: &Row) -> Q {
    let raw = if device.conducting {
        x[device.branch()].clone()
    } else {
        let v = |node: Node| node.map_or_else(Q::zero, |i| x[i].clone());
        v(device.n) - v(device.p)
    };
    if switch_sign(device) == Some(-1.0) {
        -raw
    } else {
        raw
    }
}

pub(super) fn tied(device: &Device<'_>, derivatives: &Series) -> bool {
    if device.conducting {
        derivatives.zero_column(device.branch())
    } else {
        derivatives.all_zero(|row| rectifier_margin(device, row).is_zero())
    }
}

pub(super) fn difference<'a>(
    mut a: impl Iterator<Item = &'a Row>,
    mut b: impl Iterator<Item = &'a Row>,
) -> Option<(usize, usize, Q, Q)> {
    let mut k = 0;
    loop {
        let left = a.next();
        let right = b.next();
        let empty;
        let (left, right) = match (left, right) {
            (Some(left), Some(right)) => (left, right),
            (Some(row), None) => {
                empty = zero(row.len());
                (row, &empty)
            }
            (None, Some(row)) => {
                empty = zero(row.len());
                (&empty, row)
            }
            (None, None) => return None,
        };
        if let Some(j) = left.iter().zip(right).position(|(x, y)| x != y) {
            return Some((j, k, left[j].clone(), right[j].clone()));
        }
        k += 1;
    }
}

pub(super) fn same_external(a: &Series, b: &Series, internal: &[bool]) -> bool {
    let empty = zero(internal.len());
    let mut a = a.iter();
    let mut b = b.iter();
    loop {
        let left = a.next();
        let right = b.next();
        if left.is_none() && right.is_none() {
            return true;
        }
        if left
            .unwrap_or(&empty)
            .iter()
            .zip(right.unwrap_or(&empty))
            .zip(internal)
            .any(|((left, right), &inside)| !inside && left != right)
        {
            return false;
        }
    }
}

pub(super) enum Candidate {
    VoltageConflict(Vec<usize>),
    Rejected,
    DelegatedPotential,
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
        derivatives: Series,
        rows: Option<ExactRows>,
        sharing: Vec<sharing::Range>,
        unique_potential: bool,
    },
}

/// A candidate handed from the planner of a step to its accepting solve.
pub(super) struct Prepared {
    pub(super) sample: (u64, u64),
    /// Conduction of every selectable branch, in device order.
    pub(super) labels: Vec<bool>,
    pub(super) candidate: Candidate,
}

impl Prepared {
    pub(super) fn key(sample: Sample) -> (u64, u64) {
        (sample.time.to_bits(), sample.h.to_bits())
    }
}

pub(super) fn candidate_at(
    devices: &[Device<'_>],
    system: &mut System,
    sample: Sample,
    observe_rows: bool,
    event: Option<&super::commutation::Root>,
) -> Candidate {
    if sample.h > 0.0 && super::has_transformer(devices) && event.is_none() {
        let mut cache = std::mem::take(&mut system.reflected_steps);
        let result = candidate(
            devices,
            system,
            sample,
            observe_rows,
            None,
            Some(&mut cache),
        );
        system.reflected_steps = cache;
        result
    } else {
        candidate(devices, system, sample, observe_rows, event, None)
    }
}

pub(super) fn step_candidate(
    devices: &[Device<'_>],
    system: &mut System,
    sample: Sample,
    observe_rows: bool,
    cache: &mut Cache,
) -> Candidate {
    debug_assert!(sample.h > 0.0);
    candidate(devices, system, sample, observe_rows, None, Some(cache))
}

fn candidate(
    devices: &[Device<'_>],
    system: &mut System,
    sample: Sample,
    observe_rows: bool,
    event: Option<&super::commutation::Root>,
    step_cache: Option<&mut Cache>,
) -> Candidate {
    let n = system.rhs.len();
    if sample.h == 0.
        && super::dependent::active(devices, Sample::step(1., 0.))
        && let Some(group) =
            super::dependent::Reduction::build(devices, n).conflict(devices, sample.time, event)
    {
        return Candidate::VoltageConflict(group);
    }
    for device in devices {
        match device.kind {
            Kind::Sine(_, f, _)
                if !(std::f64::consts::TAU * f).is_finite()
                    || !(std::f64::consts::TAU * sample.time * f).is_finite() =>
            {
                return Candidate::Precision("sine source phase or angular frequency");
            }
            Kind::Storage(s) if !s.state.is_finite() || s.slope.is_some_and(|f| !f.is_finite()) => {
                return Candidate::Precision("stored-state history");
            }
            _ => {}
        }
    }
    let mut model = Dynamics::at(devices, n, sample, event);
    let d = model.initial.len();
    let nodes = devices.iter().filter_map(|d| d.branch).min().unwrap_or(n);
    let transformer = super::has_transformer(devices);
    if transformer && let Some(group) = super::transformer::voltage_conflict(devices, nodes, sample)
    {
        return Candidate::VoltageConflict(group);
    }
    // Assemble conductances from the original binary64 component values.
    // Converting an already summed f64 nodal diagonal to a rational would
    // turn cancellation/roundoff into a false exact rank certificate.
    let mut equations = vec![zero(n + d); n];
    assemble_exact(&mut equations, devices, sample, Some(&model));
    if sample.h > 0.0
        && let Some(root) = event
    {
        root.apply_history(devices, sample, &mut equations);
    }
    super::dependent::exact(devices, &mut equations, sample, event);
    if let Err(group) = voltage::reconcile(devices, sample, nodes, n, &mut equations, |d| {
        let root = event?;
        if d.series_resistance != 0.0
            || !(matches!(d.kind, Kind::Sine(..)) || d.held_voltage(sample).is_some())
        {
            return None;
        }
        if sample.h > 0.0 {
            root.advanced_source(d, sample.h).map(|(v, _)| v)
        } else {
            root.source(d).map(|(v, _)| v).or_else(|| root.storage(d))
        }
    }) {
        return Candidate::VoltageConflict(group);
    }
    let rows = observe_rows.then(|| ExactRows::new(&equations, &model.initial, n));
    let reused = system
        .remainder_rows
        .take()
        .and_then(|r| r.into_basis(&equations));
    let mut uncached;
    let max_step_size = if transformer { 64 } else { 16 };
    let cache = if let Some(cache) =
        step_cache.filter(|_| (1..=max_step_size).contains(&n) && reused.is_none())
    {
        // At h > 0 the only affine coordinate is the constant 1 and there
        // are no time derivatives. Give each nonzero reconciled RHS its own
        // held coordinate. The key includes these positions, so a zero RHS
        // stays fixed only while it is zero. This lets the transfer prove
        // identities such as a cutset current with no independent injection.
        for row in &mut equations {
            let rhs = -row.pop().expect("positive step row has an RHS");
            if !rhs.is_zero() {
                row.resize(n + model.initial.len(), Q::zero());
                row.push(-Q::one());
                model.initial.push(rhs);
            }
        }
        let width = n + model.initial.len();
        for row in &mut equations {
            row.resize(width, Q::zero());
        }
        model.derivative = vec![zero(width); model.initial.len()];
        Some(cache)
    } else {
        // Bound per-mode transfer size for larger circuits.
        system.instant_series.as_mut().filter(|_| {
            debug_assert_eq!(sample.h, 0.0);
            n <= 64 && d <= 16
        })
    };
    let cached = cache.is_some();
    let plan = if let Some(cache) = cache {
        cache.plan(
            equations,
            &model.derivative,
            devices,
            nodes,
            &system.contracted_nodes,
        )
    } else {
        uncached = match series::Plan::build(
            equations,
            &model.derivative,
            nodes,
            &system.contracted_nodes,
            reused,
            Some(&model.initial),
        ) {
            Ok(plan) => plan,
            Err(candidate) => return candidate,
        };
        &mut uncached
    };
    if cached && !plan.consistent(&model.initial) {
        return Candidate::Rejected;
    }
    if !plan.precise {
        return Candidate::Precision("fixed-mode storage derivative");
    }
    let mut derivatives = if cached {
        plan.evaluate(&model.derivative, &model.initial)
    } else {
        plan.direct(&model.derivative, &model.initial)
    };
    let directions = &plan.directions;
    let free_columns = &plan.free_columns;
    let mut bounds = Vec::new();
    for device in devices.iter().filter(|d| switch_sign(d).is_some()) {
        let margin = |x: &Row| rectifier_margin(device, x);
        let mut bound: Row = directions.iter().map(&margin).collect();
        if bound.iter().all(Zero::is_zero) {
            // Cayley-Hamilton certifies zero after d exact zero coefficients.
            if derivatives
                .iter()
                .take(d)
                .map(&margin)
                .find(|v| !v.is_zero())
                .is_some_and(|v| v.is_negative())
            {
                return Candidate::Rejected;
            }
        } else {
            bound.extend(derivatives.iter().map(&margin));
            bounds.push(bound);
        }
    }
    let mut sharing = Vec::new();
    if !directions.is_empty() {
        let mut expanded: Vec<Row> = derivatives.iter().cloned().collect();
        let mut fixed = Vec::new();
        let mut ambiguous = None;
        for (j, direction) in directions.iter().enumerate() {
            match projection(&bounds, directions.len(), j, expanded.len()) {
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
                    } else {
                        fixed.push((direction, value));
                    }
                }
                Err(()) => return Candidate::Rejected,
            }
        }
        if let Some(witness) = ambiguous {
            let Some((representative, ranges)) =
                sharing::representative(devices, &expanded, directions, &bounds)
            else {
                return witness;
            };
            expanded = representative;
            sharing = ranges;
        } else {
            for (direction, value) in fixed {
                sharing::translate(&mut expanded, direction, value);
            }
        }
        derivatives = Series::from_rows(expanded);
    }
    let potential = if transformer {
        super::transformer::potential(devices, &derivatives, nodes)
    } else {
        super::potential::representative(devices, &derivatives, nodes, &system.contracted_nodes)
    };
    let unique_potential = match potential {
        super::potential::Potential::Minimum { unique } => unique,
        super::potential::Potential::Unbounded(i) => return Candidate::Unbounded(i),
        super::potential::Potential::NotMinimum => return Candidate::Rejected,
        super::potential::Potential::Delegated => return Candidate::DelegatedPotential,
    };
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
        rows,
        sharing,
        unique_potential,
    }
}

/// Fourier-Motzkin elimination only on a singular mode's free currents.
/// Constants are ordered lexicographically by their right derivatives.
fn projection(bounds: &[Row], variables: usize, target: usize, d: usize) -> Result<(Row, Row), ()> {
    match limits(bounds, variables, target)? {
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

fn limits(
    bounds: &[Row],
    variables: usize,
    target: usize,
) -> Result<(Option<Row>, Option<Row>), ()> {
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
    if lower
        .as_ref()
        .zip(upper.as_ref())
        .is_some_and(|(a, b)| a > b)
    {
        return Err(());
    }
    Ok((lower, upper))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::{Record, Storage, TimedSwitch, Variable, solve_fixed};

    #[test]
    fn fraction_free_reduction_matches_incremental_basis() {
        // A skipped column and a pivot swap, with both dependent and
        // independent augmented rows and nonintegral input coefficients.
        let input = [
            [0, 0, 2, 4, 2],
            [0, 3, 2, 1, 4],
            [0, 6, 4, 2, 8],
            [0, 3, 4, 5, 7],
            [0, 0, 0, 0, 0],
        ];
        let rows: Vec<Row> = input
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                row.into_iter()
                    .map(|x| Q::new(x.into(), (i + 1).into()))
                    .collect()
            })
            .collect();
        let mut expected = vec![None; 5];
        for row in &rows {
            insert(&mut expected, row.clone());
        }
        assert_eq!(reduce(rows, 5), expected);
    }

    #[test]
    fn integer_reduction_preserves_signed_factors_and_dependent_rows() {
        let magnitude = BigInt::one() << 130usize;
        let a = Q::new(-magnitude.clone(), 3.into());
        let b = Q::new(magnitude, 5.into());
        let first = vec![a.clone(), Q::zero(), b.clone(), Q::one()];
        let second = vec![Q::from_integer(2.into()), b, Q::zero(), a];
        let dependent = first.iter().zip(&second).map(|(a, b)| a + b).collect();
        let rows = vec![first, second, dependent];
        let mut expected = vec![None; 4];
        for row in &rows {
            insert(&mut expected, row.clone());
        }
        assert_eq!(reduce(rows, 4), expected);
    }

    #[test]
    fn zero_crossing_bridge_requires_second_order_forward_current() {
        // Nodes: AC+, AC-, rectified input, boost switch, output.
        let definitions = [
            ("V", Kind::Sine(100.0, 60.0, 0.0), Some(0), Some(1)),
            ("DA", Kind::Diode, Some(0), Some(2)),
            ("DB", Kind::Diode, Some(1), Some(2)),
            ("DC", Kind::Diode, None, Some(0)),
            ("DD", Kind::Diode, None, Some(1)),
            (
                "L",
                Kind::Storage(Storage::new(Variable::Current, 250e-6, 0.0)),
                Some(2),
                Some(3),
            ),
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
            (
                "C",
                Kind::Storage(Storage::new(Variable::Voltage, 470e-6, 0.0)),
                Some(4),
                None,
            ),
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
                    winding_history: None,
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
        use super::super::audit::{Phase, Search};
        solve_fixed(
            &mut devices,
            &mut system,
            sample,
            false,
            &[],
            None,
            &mut Search::new(None, Phase::Startup),
        )
        .unwrap();
        let Candidate::Valid { derivatives, .. } =
            candidate_at(&devices, &mut system, sample, false, None)
        else {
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
