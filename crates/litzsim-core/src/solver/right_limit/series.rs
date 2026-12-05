use super::{Candidate, Device, Node, Q, Row, dot, insert, subtract, switch_sign, zero};
use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::collections::HashMap;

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
    outputs: Vec<Row>,
    pub(super) directions: Vec<Row>,
    pub(super) free_columns: Vec<usize>,
    pub(super) precise: bool,
    transfer: Option<Vec<Order>>,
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
            outputs,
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

    /// Reject a strictly forbidden order-zero margin before building the
    /// derivative transfer. A margin affected by a free current still needs
    /// the usual feasibility check, and a zero margin needs higher orders.
    pub(super) fn rejects_initial(&self, devices: &[Device], initial: &Row) -> bool {
        if self.transfer.is_some() {
            return false;
        }
        let output: Row = self.outputs.iter().map(|row| dot(row, initial)).collect();
        devices
            .iter()
            .filter(|d| switch_sign(d).is_some())
            .any(|d| {
                super::rectifier_margin(d, &output).is_negative()
                    && self
                        .directions
                        .iter()
                        .all(|row| super::rectifier_margin(d, row).is_zero())
            })
    }

    pub(super) fn direct(&self, derivative: &[Row], initial: &Row) -> Vec<Row> {
        let mut state = initial.clone();
        let mut rows = Vec::new();
        // The direct sum of two mode dynamics has dimension at most 2d.
        for _ in 0..2 * state.len() {
            let output: Row = self.outputs.iter().map(|row| dot(row, &state)).collect();
            let combined: Row = output.iter().chain(&state).cloned().collect();
            state = derivative.iter().map(|row| dot(row, &combined)).collect();
            rows.push(output);
            if state.iter().all(Zero::is_zero) {
                break;
            }
        }
        rows
    }

    pub(super) fn evaluate(&mut self, derivative: &[Row], initial: &Row) -> Vec<Row> {
        let transfer = self
            .transfer
            .get_or_insert_with(|| Order::build(&self.outputs, derivative));
        let (coordinates, denominator) = integer_coordinates(initial);
        let mut rows = Vec::new();
        for order in transfer {
            rows.push(
                order
                    .outputs
                    .iter()
                    .map(|row| row.evaluate(&coordinates, &denominator))
                    .collect(),
            );
            if !order
                .next
                .iter()
                .rev()
                .any(|row| !row.apply(&coordinates).is_zero())
            {
                break;
            }
        }
        rows
    }
}

struct Order {
    outputs: Vec<Form>,
    next: Vec<Form>,
}

fn common_denominator(row: &[Q]) -> BigInt {
    row.iter()
        .filter(|x| !x.denom().is_one())
        .fold(BigInt::one(), |denominator, x| denominator.lcm(x.denom()))
}

pub(in crate::solver) fn integer_coordinates(initial: &[Q]) -> (Vec<BigInt>, BigInt) {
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

    fn apply(&self, coordinates: &[BigInt]) -> BigInt {
        self.terms.iter().map(|(i, a)| a * &coordinates[*i]).sum()
    }

    fn evaluate(&self, coordinates: &[BigInt], denominator: &BigInt) -> Q {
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
}

impl Order {
    fn build(outputs: &[Row], derivative: &[Row]) -> Vec<Self> {
        let n = outputs.len();
        let d = derivative.len();
        // y = F z and z' = A z after substituting the exact output rows.
        let transition: Vec<Row> = derivative
            .iter()
            .map(|row| {
                let mut result = row[n..].to_vec();
                for (factor, output) in row[..n].iter().zip(outputs) {
                    if !factor.is_zero() {
                        subtract(&mut result, output, &-factor);
                    }
                }
                result
            })
            .collect();
        let advance = |rows: &[Row]| {
            rows.iter()
                .map(|row| {
                    let mut result = zero(d);
                    for (factor, term) in row.iter().zip(&transition) {
                        if !factor.is_zero() {
                            subtract(&mut result, term, &-factor);
                        }
                    }
                    result
                })
                .collect::<Vec<Row>>()
        };
        let mut output = outputs.to_vec();
        let mut next = transition.clone();
        let mut orders = Vec::with_capacity(2 * d);
        for _ in 0..2 * d {
            let subsequent_output = advance(&output);
            let subsequent_state = advance(&next);
            let stops = next.iter().flatten().all(Zero::is_zero);
            orders.push(Self {
                outputs: output.iter().map(Form::new).collect(),
                next: next.iter().map(Form::new).collect(),
            });
            if stops {
                break;
            }
            output = subsequent_output;
            next = subsequent_state;
        }
        orders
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
            assert_eq!(rows, expected.map(|y| vec![y]));
            assert_eq!(cache.0.len(), if coefficient == 2 { 1 } else { 2 });
        }
    }
}
