use super::{Candidate, Device, Node, Q, Row, dot, insert, subtract, switch_sign, zero};
use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, ToPrimitive, Zero};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    ops::Index,
    rc::Rc,
};

#[derive(Eq, Hash, PartialEq)]
struct Port {
    p: Node,
    n: Node,
    branch: Option<usize>,
    mode: Option<u64>,
    sign: Option<u64>,
}

#[derive(Eq, Hash, PartialEq)]
struct Structure {
    ports: Vec<Port>,
    equations: Equations,
}

#[derive(Eq, Hash, PartialEq)]
enum Equations {
    Instant {
        rows: Vec<Row>,
        derivative: Vec<Row>,
        nodes: usize,
        contracted: Vec<usize>,
    },
    Departure(DepartureRows),
}

#[derive(Eq, Hash, PartialEq)]
pub(in crate::solver) struct DepartureRows {
    pub samples: Vec<Vec<Row>>,
    pub tones: Vec<(usize, Q)>,
    pub quadratures: Vec<Row>,
}

enum CachedPlan {
    Instant(Plan),
    Departure(Option<DeparturePlan>),
}

/// Lives for one trapezoidal run. A hit never reuses a state, margin, or label
/// decision. Voltage reconciliation runs before the exact structural lookup.
#[derive(Default)]
pub(in crate::solver) struct Cache(HashMap<Structure, CachedPlan>);

impl Cache {
    fn entry(
        &mut self,
        devices: &[Device<'_>],
        equations: Equations,
    ) -> std::collections::hash_map::Entry<'_, Structure, CachedPlan> {
        let key = Structure {
            ports: devices
                .iter()
                .map(|d| Port {
                    p: d.p,
                    n: d.n,
                    branch: d.branch,
                    mode: d.mode_coefficient(),
                    sign: switch_sign(d).map(f64::to_bits),
                })
                .collect(),
            equations,
        };
        if self.0.len() >= 128 && !self.0.contains_key(&key) {
            self.0.clear();
        }
        self.0.entry(key)
    }

    pub(super) fn plan(
        &mut self,
        equations: Vec<Row>,
        derivative: &[Row],
        devices: &[Device<'_>],
        nodes: usize,
        contracted: &[usize],
    ) -> &mut Plan {
        // Without an initial state, build only the structure. Inconsistency
        // and precision are checked in that order when evaluating the plan.
        let plan = match self.entry(
            devices,
            Equations::Instant {
                rows: equations,
                derivative: derivative.to_vec(),
                nodes,
                contracted: contracted.to_vec(),
            },
        ) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let Equations::Instant { rows, .. } = &entry.key().equations else {
                    unreachable!()
                };
                let plan = Plan::build(rows.clone(), derivative, nodes, contracted, None, None)
                    .unwrap_or_else(|_| unreachable!("structural reduction has no initial state"));
                entry.insert(CachedPlan::Instant(plan))
            }
        };
        let CachedPlan::Instant(plan) = plan else {
            unreachable!()
        };
        plan
    }

    pub(in crate::solver) fn departure(
        &mut self,
        devices: &[Device<'_>],
        rows: DepartureRows,
        build: impl FnOnce(&DepartureRows) -> Option<DeparturePlan>,
    ) -> Option<&DeparturePlan> {
        let plan = self
            .entry(devices, Equations::Departure(rows))
            .or_insert_with_key(|key| {
                let Equations::Departure(rows) = &key.equations else {
                    unreachable!()
                };
                CachedPlan::Departure(build(rows))
            });
        let CachedPlan::Departure(plan) = plan else {
            unreachable!()
        };
        plan.as_ref()
    }
}

pub(in crate::solver) struct DeparturePlan {
    poles: Vec<Vec<Form>>,
    regular: Vec<Vec<Form>>,
}

impl DeparturePlan {
    pub(in crate::solver) fn new(rows: Vec<Vec<Row>>, poles: usize) -> Self {
        let mut forms = rows
            .iter()
            .map(|order| order.iter().map(Form::new).collect());
        Self {
            poles: forms.by_ref().take(poles).collect(),
            regular: forms.collect(),
        }
    }

    pub(in crate::solver) fn evaluate(&self, initial: &[Q]) -> Option<Vec<Row>> {
        let (coordinates, denominator) = integer_coordinates(initial);
        if self
            .poles
            .iter()
            .flatten()
            .any(|row| !row.apply(&coordinates).is_zero())
        {
            return None;
        }
        Some(
            self.regular
                .iter()
                .map(|order| {
                    order
                        .iter()
                        .map(|row| row.evaluate(&coordinates, &denominator))
                        .collect()
                })
                .collect(),
        )
    }
}

pub(super) struct Plan {
    constraints: Vec<Row>,
    outputs: Rc<Vec<Row>>,
    pub(super) directions: Vec<Row>,
    pub(super) free_columns: Vec<usize>,
    pub(super) precise: bool,
    transfer: Option<Rc<Transfer>>,
}

impl Plan {
    pub(super) fn build(
        equations: Vec<Row>,
        derivative: &[Row],
        nodes: usize,
        contracted: &[usize],
        reused: Option<Vec<Option<Row>>>,
        initial: Option<&Row>,
    ) -> Result<Self, Candidate> {
        let n = equations.len();
        let d = derivative.len();
        let mut basis = reused.unwrap_or_else(|| super::reduce(equations, n + d));

        loop {
            let constraints: Vec<Row> = basis[n..].iter().flatten().cloned().collect();
            let mut added = false;
            for row in constraints {
                if initial.is_some_and(|state| !dot(&row[n..], state).is_zero()) {
                    return Err(Candidate::Rejected);
                }
                let mut differentiated = zero(n + d);
                for (factor, derivative) in row[n..].iter().zip(derivative) {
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
        // The final pure-state row space includes every earlier constraint.
        let constraints = basis[n..]
            .iter()
            .flatten()
            .map(|r| r[n..].to_vec())
            .collect();

        // A free common potential is orthogonal to each admissible voltage
        // translation at the minimum-norm representative. Binding diode
        // inequalities are tested by the corresponding closed candidates.
        let mut gauges = Vec::new();
        let mut directions = Vec::new();
        let mut free_columns = Vec::new();
        let mut precise = true;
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
            if derivative.iter().any(|row| !dot(row, &direction).is_zero()) {
                precise = false;
                break;
            }
            if direction[nodes..n].iter().any(|v| !v.is_zero()) {
                free_columns.push(j);
                directions.push(direction);
            } else {
                for &i in contracted {
                    direction[i] = Q::zero();
                }
                gauges.push(direction);
            }
        }
        for gauge in gauges {
            insert(&mut basis, gauge);
        }
        let outputs = basis[..n]
            .iter()
            .map(|r| {
                r.as_ref()
                    .map_or_else(|| zero(d), |r| r[n..].iter().map(|x| -x).collect())
            })
            .collect();

        Ok(Self {
            constraints,
            outputs: Rc::new(outputs),
            directions,
            free_columns,
            precise,
            transfer: None,
        })
    }

    pub(super) fn consistent(&self, initial: &Row) -> bool {
        self.constraints
            .iter()
            .all(|row| dot(row, initial).is_zero())
    }

    pub(super) fn evaluate(&mut self, derivative: &[Row], initial: &Row) -> Series {
        let transfer = self
            .transfer
            .get_or_insert_with(|| Rc::new(Transfer::new(&self.outputs, derivative)));
        Series::new(Rc::clone(transfer), initial)
    }

    pub(super) fn direct(&self, derivative: &[Row], initial: &Row) -> Series {
        Series::new(Rc::new(Transfer::new(&self.outputs, derivative)), initial)
    }
}

pub(super) struct ProjectedPlan {
    transfer: Rc<Transfer>,
    free: Vec<usize>,
    constraints: Vec<Row>,
    constraint_forms: Vec<Form>,
}

impl ProjectedPlan {
    // The projected solve supplies a unique output map. The original
    // rows still need to hold on an invariant subspace of the state space.
    pub(super) fn build(rows: &[Row], outputs: Vec<Row>, derivative: &[Row]) -> Option<Self> {
        let n = outputs.len();
        let d = derivative.len();
        let apply = |row: &[Q]| {
            let mut result = row[n..].to_vec();
            for (c, y) in row[..n].iter().zip(&outputs).filter(|(c, _)| !c.is_zero()) {
                subtract(&mut result, y, &-c);
            }
            result
        };
        let constraints = super::reduce(rows.iter().map(|r| apply(r)).collect(), d);
        let transition: Vec<_> = derivative.iter().map(|r| apply(r)).collect();
        let mut invariant = constraints.clone();
        for c in constraints.iter().flatten() {
            let mut next = zero(d);
            for (factor, row) in c.iter().zip(&transition).filter(|(c, _)| !c.is_zero()) {
                subtract(&mut next, row, &-factor);
            }
            if insert(&mut invariant, next).is_some() {
                return None;
            }
        }
        // Substitute the held-state cuts into the output and derivative
        // rows. Only the free state coordinates advance in the recurrence.
        let free: Vec<_> = (0..d).filter(|&j| constraints[j].is_none()).collect();
        let project = |mut row: Row| {
            for (j, cut) in constraints.iter().enumerate() {
                if let Some(cut) = cut {
                    let factor = row[j].clone();
                    subtract(&mut row, cut, &factor);
                }
            }
            free.iter().map(|&j| row[j].clone()).collect::<Row>()
        };
        let outputs = Rc::new(outputs.into_iter().map(project).collect());
        let derivative = free
            .iter()
            .map(|&j| {
                let mut row = zero(n);
                row.extend(project(transition[j].clone()));
                row
            })
            .collect::<Vec<_>>();
        let constraints: Vec<_> = constraints.into_iter().flatten().collect();
        Some(Self {
            transfer: Rc::new(Transfer::new(&outputs, &derivative)),
            free,
            constraint_forms: constraints.iter().map(Form::new).collect(),
            constraints,
        })
    }

    pub(super) fn evaluate(&self, state: &[Q]) -> Option<Series> {
        if self
            .constraints
            .iter()
            .any(|row| !dot(row, state).is_zero())
        {
            return None;
        }
        Some(Series::new(
            Rc::clone(&self.transfer),
            &self.free.iter().map(|&j| state[j].clone()).collect(),
        ))
    }

    pub(super) fn outputs(&self) -> &[Row] {
        &self.transfer.outputs
    }

    pub(super) fn vertex(&self, state: &[BigInt], weight: &BigInt) -> Option<Vertex<'_>> {
        if self.constraint_forms.iter().any(|f| !f.is_zero_at(state)) {
            return None;
        }
        Some(Vertex {
            transfer: &self.transfer,
            state: (
                self.free.iter().map(|&j| state[j].clone()).collect(),
                weight.clone(),
            ),
        })
    }
}

pub(super) struct Vertex<'a> {
    transfer: &'a Transfer,
    state: (Vec<BigInt>, BigInt),
}

/// Coordinates in original output order with a common positive weight.
pub(in crate::solver) struct HomogeneousPoint {
    pub(in crate::solver) coordinates: Vec<BigInt>,
    pub(in crate::solver) weight: BigInt,
}

impl HomogeneousPoint {
    pub(in crate::solver) fn into_row(self) -> Row {
        self.coordinates
            .into_iter()
            .map(|v| Q::new(v, self.weight.clone()))
            .collect()
    }
}

impl Vertex<'_> {
    pub(super) fn advance(&mut self) {
        self.transfer.advance(&mut self.state);
    }

    pub(super) fn round(&self, form: &Form) -> Option<f64> {
        form.round(&self.state.0, &self.state.1)
            .filter(|v| v.is_finite())
    }

    pub(super) fn is_zero(&self, form: &Form) -> bool {
        form.is_zero_at(&self.state.0)
    }
}

// y = F z and z' = A z. Compile A only when a consumer needs order one.
// Cache these maps, not powers of A: successive orders need one matrix-vector
// product each, and each state and output remains exactly rational.
struct Transfer {
    outputs: Rc<Vec<Row>>,
    derivative: Vec<Row>,
    output_forms: OnceCell<Vec<Form>>,
    transition: OnceCell<Matrix>,
}

impl Transfer {
    fn new(outputs: &Rc<Vec<Row>>, derivative: &[Row]) -> Self {
        Self {
            outputs: Rc::clone(outputs),
            derivative: derivative.to_vec(),
            output_forms: OnceCell::new(),
            transition: OnceCell::new(),
        }
    }

    fn advance(&self, state: &mut (Vec<BigInt>, BigInt)) {
        let transition = self.transition.get_or_init(|| {
            let n = self.outputs.len();
            let coefficients: Vec<_> = self
                .derivative
                .iter()
                .flat_map(|row| {
                    let mut result = row[n..].to_vec();
                    for (factor, output) in row[..n].iter().zip(self.outputs.iter()) {
                        if !factor.is_zero() {
                            subtract(&mut result, output, &-factor);
                        }
                    }
                    result
                })
                .collect();
            let (integers, denominator) = integer_coordinates(&coefficients);
            let rows = integers
                .chunks(self.derivative.len())
                .map(|row| {
                    row.iter()
                        .enumerate()
                        .filter(|(_, x)| !x.is_zero())
                        .map(|(i, x)| (i, x.clone()))
                        .collect()
                })
                .collect();
            Matrix { rows, denominator }
        });
        state.0 = transition
            .rows
            .iter()
            .map(|row| row.iter().map(|(i, a)| a * &state.0[*i]).sum())
            .collect();
        state.1 *= &transition.denominator;
        // A common divisor can keep the shared denominator small, especially
        // when the applied state repeatedly cancels part of the matrix scale.
        let divisor = state.0.iter().fold(state.1.clone(), |gcd, x| gcd.gcd(x));
        if !divisor.is_one() {
            state.1 /= &divisor;
            for x in &mut state.0 {
                *x /= &divisor;
            }
        }
    }
}

struct Matrix {
    rows: Vec<Vec<(usize, BigInt)>>,
    denominator: BigInt,
}

/// A candidate's rows, memoized in order. Keep the former 2d bound for
/// comparisons across modes and the same stop at the first zero next state.
#[derive(Default)]
pub(in crate::solver) struct Series {
    rows: Vec<OnceCell<Option<Row>>>,
    recurrence: Option<Recurrence>,
}

struct Recurrence {
    transfer: Rc<Transfer>,
    state: RefCell<(Vec<BigInt>, BigInt)>,
}

impl Series {
    fn new(transfer: Rc<Transfer>, initial: &Row) -> Self {
        Self {
            rows: (0..2 * initial.len()).map(|_| OnceCell::new()).collect(),
            recurrence: Some(Recurrence {
                transfer,
                state: RefCell::new(integer_coordinates(initial)),
            }),
        }
    }

    pub(super) fn from_rows(rows: Vec<Row>) -> Self {
        Self {
            rows: rows
                .into_iter()
                .map(|row| OnceCell::from(Some(row)))
                .collect(),
            recurrence: None,
        }
    }

    pub(super) fn get(&self, order: usize) -> Option<&Row> {
        // An indexed consumer can jump ahead. Fill only the missing suffix,
        // since the recurrence state is shared by all readers of this series.
        let slot = self.rows.get(order)?;
        if slot.get().is_none() {
            let start = self.rows[..order]
                .iter()
                .rposition(|row| row.get().is_some())
                .map_or(0, |i| i + 1);
            let rec = self.recurrence.as_ref().unwrap();
            let mut state = rec.state.borrow_mut();
            for k in start..=order {
                let current = &self.rows[k];
                let row = if k != 0 && self.rows[k - 1].get().unwrap().is_none() {
                    None
                } else {
                    if k != 0 {
                        rec.transfer.advance(&mut state);
                    }
                    (k == 0 || state.0.iter().any(|x| !x.is_zero())).then(|| {
                        rec.transfer
                            .output_forms
                            .get_or_init(|| rec.transfer.outputs.iter().map(Form::new).collect())
                            .iter()
                            .map(|form| form.evaluate(&state.0, &state.1))
                            .collect()
                    })
                };
                current.set(row).unwrap();
            }
        }
        slot.get()?.as_ref()
    }

    pub(in crate::solver) fn first(&self) -> Option<&Row> {
        self.get(0)
    }

    pub(in crate::solver) fn iter(&self) -> impl Iterator<Item = &Row> + Clone {
        (0..self.rows.len()).map_while(|k| self.get(k))
    }

    pub(in crate::solver) fn all_zero(&self, test: impl FnMut(&Row) -> bool) -> bool {
        // Every linear output of the fixed-mode recurrence obeys its
        // degree-d characteristic polynomial. Projected sharing rows have
        // their own representatives, so inspect their full stored sequence.
        let limit = self
            .recurrence
            .as_ref()
            .map_or(self.rows.len(), |r| r.transfer.derivative.len());
        self.iter().take(limit).all(test)
    }

    pub(in crate::solver) fn zero_column(&self, column: usize) -> bool {
        self.recurrence
            .as_ref()
            .is_some_and(|r| r.transfer.outputs[column].iter().all(Zero::is_zero))
            || self.all_zero(|row| row[column].is_zero())
    }
}

impl Index<usize> for Series {
    type Output = Row;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("available right-limit derivative")
    }
}

fn common_denominator(row: &[Q]) -> BigInt {
    row.iter()
        .filter(|x| !x.denom().is_one())
        .fold(BigInt::one(), |denominator, x| denominator.lcm(x.denom()))
}

pub(in crate::solver) fn integer_coordinates(initial: &[Q]) -> (Vec<BigInt>, BigInt) {
    // Binary64 storage, including split windings, usually shares a dyadic
    // grid. On that grid LCM and exact division are shifts. Event
    // coordinates may have arbitrary denominators and take the general path.
    let dyadic = |x: &Q| {
        let d = x.denom();
        (d.sign() == num_bigint::Sign::Plus)
            .then(|| d.trailing_zeros())
            .flatten()
            .filter(|&shift| shift + 1 == d.bits())
    };
    if let Some(shifts) = initial.iter().map(dyadic).collect::<Option<Vec<_>>>() {
        let width = shifts.iter().copied().max().unwrap_or(0);
        let coordinates = initial
            .iter()
            .zip(shifts)
            .map(|(x, shift)| x.numer() << (width - shift))
            .collect();
        return (coordinates, BigInt::one() << width);
    }

    let denominator = common_denominator(initial);
    let coordinates = initial
        .iter()
        .map(|x| {
            if x.is_zero() || x.denom() == &denominator {
                x.numer().clone()
            } else if x.denom().is_one() {
                x.numer() * &denominator
            } else {
                x.numer() * (&denominator / x.denom())
            }
        })
        .collect();
    (coordinates, denominator)
}

/// Evaluate each form with integer products and one rational reduction.
/// Both vectors use a common denominator, so the zero test needs no division.
pub(in crate::solver) struct Form {
    denominator: BigInt,
    terms: Vec<(usize, BigInt)>,
}

impl Form {
    pub(in crate::solver) fn from_integers(row: Vec<BigInt>, denominator: BigInt) -> Self {
        Self {
            denominator,
            terms: row
                .into_iter()
                .enumerate()
                .filter(|(_, c)| !c.is_zero())
                .collect(),
        }
    }

    pub(in crate::solver) fn new(row: &Row) -> Self {
        let denominator = common_denominator(row);
        let terms = row
            .iter()
            .enumerate()
            .filter(|(_, x)| !x.is_zero())
            .map(|(i, x)| (i, x.numer() * (&denominator / x.denom())))
            .collect();
        Self { denominator, terms }
    }

    /// Express the same coefficients over a multiple of the current denominator.
    pub(in crate::solver) fn rescaled(&self, denominator: &BigInt) -> Self {
        let scale = denominator / &self.denominator;
        Self {
            denominator: denominator.clone(),
            terms: self.terms.iter().map(|(i, c)| (*i, c * &scale)).collect(),
        }
    }

    pub(in crate::solver) fn apply(&self, coordinates: &[BigInt]) -> BigInt {
        self.terms.iter().map(|(i, a)| a * &coordinates[*i]).sum()
    }

    /// Apply the form with an output scale divisible by its denominator.
    pub(super) fn scaled_numerator(&self, scale: &BigInt, coordinates: &[BigInt]) -> BigInt {
        self.apply(coordinates) * (scale / &self.denominator)
    }

    pub(in crate::solver) fn denominator(&self) -> &BigInt {
        &self.denominator
    }

    pub(in crate::solver) fn is_zero_at(&self, coordinates: &[BigInt]) -> bool {
        self.apply(coordinates).is_zero()
    }

    pub(in crate::solver) fn evaluate(&self, coordinates: &[BigInt], denominator: &BigInt) -> Q {
        let numerator = self.apply(coordinates);
        if numerator.is_zero() {
            Q::zero()
        } else {
            Q::new(numerator, &self.denominator * denominator)
        }
    }

    pub(in crate::solver) fn round(
        &self,
        coordinates: &[BigInt],
        denominator: &BigInt,
    ) -> Option<f64> {
        if self.terms.is_empty() {
            return Some(0.);
        }
        Q::new_raw(self.apply(coordinates), &self.denominator * denominator).to_f64()
    }

    pub(in crate::solver) fn round_with_zero(
        &self,
        coordinates: &[BigInt],
        denominator: &BigInt,
    ) -> Option<(f64, bool)> {
        let numerator = self.apply(coordinates);
        if numerator.is_zero() {
            return Some((0., true));
        }
        Some((
            Q::new_raw(numerator, &self.denominator * denominator).to_f64()?,
            false,
        ))
    }

    /// Split the exact dot product without normalizing its ratio. Both
    /// roundings operate on the same numerator and denominator.
    pub(in crate::solver) fn round_pair(
        &self,
        coordinates: &[BigInt],
        denominator: &BigInt,
    ) -> Option<(f64, f64, bool)> {
        let numerator = self.apply(coordinates);
        if numerator.is_zero() {
            return Some((0., 0., true));
        }
        let ratio = Q::new_raw(numerator, &self.denominator * denominator);
        let hi = ratio.to_f64().filter(|v| v.is_finite())?;
        let high = Q::from_float(hi)?;
        let residual = ratio.numer() * high.denom() - high.numer() * ratio.denom();
        let lo = Q::new_raw(residual, ratio.denom() * high.denom()).to_f64()?;
        lo.is_finite().then_some((hi, lo, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_series_reuses_structure_and_reduces_changed_rows() {
        let q = |n: i64, d: i64| Q::new(n.into(), d.into());
        let mut cache = Cache::default();
        let derivative = vec![vec![q(1, 5), q(0, 1)]];
        let equations = |coefficient: i64| vec![vec![q(1, 1), q(-coefficient, 1)]];
        for (coefficient, state, reused, expected) in [
            (2, q(1, 3), false, [q(2, 3), q(4, 15)]),
            (2, q(3, 7), true, [q(6, 7), q(12, 35)]),
            (4, q(3, 7), false, [q(12, 7), q(48, 35)]),
        ] {
            let initial = vec![state];
            let plan = cache.plan(equations(coefficient), &derivative, &[], 1, &[]);
            assert_eq!(plan.transfer.is_some(), reused);
            let rows = plan.evaluate(&derivative, &initial);
            assert_eq!(rows[0], vec![expected[0].clone()]);
            let rec = rows.recurrence.as_ref().unwrap();
            assert_eq!(rec.transfer.transition.get().is_some(), reused);
            assert!(rows.rows[1].get().is_none());
            assert_eq!(
                rows.iter().cloned().collect::<Vec<_>>(),
                expected.map(|y| vec![y])
            );
            assert_eq!(cache.0.len(), if coefficient == 2 { 1 } else { 2 });
        }
    }
}
