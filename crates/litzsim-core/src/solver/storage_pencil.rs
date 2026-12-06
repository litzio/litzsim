//! DC trapezoidal mode pencil reduced by its storage update rows.
//! The exact row basis proves equivalence for h > 0. The interval plan
//! proves the sign on a whole prefix, leaving exit isolation to the
//! existing chronological exact path.
use super::audit::FloatRows;
use super::commutation::Root;
use super::constitutive::{Scalar, assemble_exact};
use super::cutsets::{
    Cuts, Endpoint, History,
    bounds::{self, Bound},
};
use super::dependent::Reduction;
use super::reflected_coordinates::{Coordinates, Step, enclosure as enclose, series_equalities};
use super::right_limit::{Row, dot, reduce, series};
use super::{Device, Kind, Sample, Variable, switch_sign, transformer};
use num_bigint::BigInt;
use num_integer::Integer;
use num_rational::BigRational as Q;
use num_traits::{One, ToPrimitive, Zero};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

type Form = Vec<(usize, Bound)>;
type Modes = BTreeMap<Vec<u64>, Option<Rc<Mode>>>;

#[derive(Default)]
pub(super) struct Cache {
    step: f64,
    modes: Option<Rc<RefCell<Modes>>>,
}

#[derive(Clone, Copy)]
enum Input {
    State(usize),
    Slope(usize),
    Source(usize),
}

impl Input {
    fn coefficient(self, ds: &[Device], sample: Sample) -> (usize, Q) {
        match self {
            Self::State(i) | Self::Slope(i) => {
                let mut storage = ds[i].storage().unwrap();
                let slope = matches!(self, Self::Slope(_));
                storage.slope = Some(if slope { 1. } else { 0. });
                let state = if slope { Q::zero() } else { Q::one() };
                (i, storage.exact_history(sample, state))
            }
            Self::Source(i) => (i, Q::one()),
        }
    }

    fn exact(self, ds: &[Device], root: Option<&Root>) -> Option<Q> {
        match self {
            Self::State(i) => {
                let d = &ds[i];
                root.and_then(|r| r.storage(d))
                    .or_else(|| d.winding_history.as_ref().map(|h| h.current.clone()))
                    .or_else(|| Q::from_float(d.storage()?.state))
            }
            Self::Slope(i) => {
                let d = &ds[i];
                if let Some(history) = &d.winding_history {
                    history.slope.clone()
                } else {
                    Q::from_float(d.storage()?.slope?)
                }
            }
            Self::Source(i) => match ds[i].kind {
                Kind::Dc(value) => Q::from_float(value),
                _ => None,
            },
        }
    }

    fn bound(self, ds: &[Device], root: Option<&Root>, exact: &Q) -> Option<Bound> {
        let value = match self {
            Self::State(i) if root.is_none() && ds[i].winding_history.is_none() => {
                ds[i].storage()?.state
            }
            Self::Slope(i) if ds[i].winding_history.is_none() => ds[i].storage()?.slope?,
            Self::Source(i) => match ds[i].kind {
                Kind::Dc(value) => value,
                _ => return None,
            },
            _ => {
                let value = exact.to_f64()?;
                let bound = if exact.is_zero() {
                    Bound::default()
                } else {
                    Bound {
                        value,
                        lo: value.next_down(),
                        hi: value.next_up(),
                    }
                };
                return bound.finite().then_some(bound);
            }
        };
        value.is_finite().then(|| Bound::raw(value))
    }
}

struct Mode {
    scale: f64,
    inputs: Vec<Input>,
    constraints: Vec<Row>,
    constraint_forms: Vec<series::Form>,
    determinant: Vec<Bound>,
    positive_determinant: bool,
    root_coefficients: std::cell::OnceCell<RootCoefficients>,
    margins: Vec<Margin>,
    a: Vec<Row>,
    z0: Vec<Row>,
    z1: Vec<Row>,
    outputs: Vec<Output>,
    slopes: Vec<Output>,
    capacitor_voltages: Vec<(usize, Output)>,
    points: RefCell<BTreeMap<u64, Option<Point>>>,
    reduction: Reduction,
    coordinates: Coordinates,
    mode_cuts: Cuts,
    winding_rounding: Option<WindingRounding>,
    permanent_cut: bool,
}

// A=M/D. At degree k, det(I+uA) uses denominator D^k.
struct RootCoefficients {
    determinant: Vec<BigInt>,
    matrix: Vec<Vec<BigInt>>,
    powers: Vec<BigInt>,
}

impl RootCoefficients {
    fn build(a: &[Row]) -> Self {
        let order = a.len();
        let entries: Row = a.iter().flatten().cloned().collect();
        let (integers, denominator) = series::integer_coordinates(&entries);
        let matrix: Vec<_> = integers.chunks(order.max(1)).map(<[_]>::to_vec).collect();
        let mut determinant = vec![BigInt::one()];
        let mut powers = vec![BigInt::one()];
        let mut adj: Vec<Vec<_>> = (0..order)
            .map(|i| (0..order).map(|j| BigInt::from(u8::from(i == j))).collect())
            .collect();
        for k in 1..=order {
            let mut product: Vec<Vec<BigInt>> = matrix
                .iter()
                .map(|row| {
                    (0..order)
                        .map(|j| {
                            row.iter()
                                .zip(&adj)
                                .filter(|(c, _)| !c.is_zero())
                                .map(|(c, r)| c * &r[j])
                                .sum()
                        })
                        .collect()
                })
                .collect();
            // The trace divided by k is an integer characteristic
            // coefficient of M. No per-entry rational reduction is needed.
            let trace: BigInt = product.iter().enumerate().map(|(i, row)| &row[i]).sum();
            debug_assert!(trace.is_multiple_of(&BigInt::from(k)));
            let c = trace / k;
            for (i, row) in product.iter_mut().enumerate() {
                for value in row.iter_mut() {
                    *value = -std::mem::take(value);
                }
                row[i] += &c;
            }
            determinant.push(c);
            powers.push(powers.last().unwrap() * &denominator);
            adj = product;
        }
        determinant.push(BigInt::ZERO);
        powers.push(powers.last().unwrap() * denominator);
        Self {
            determinant,
            matrix,
            powers,
        }
    }
}

struct Output {
    direct: Vec<BigInt>,
    direct_denominator: BigInt,
    feedback: Vec<(usize, BigInt)>,
    feedback_denominator: BigInt,
}

impl Output {
    fn new(mut b0: Row, b1: Row, feedback: &[Q]) -> Self {
        b0.extend(b1);
        let (direct, direct_denominator) = series::integer_coordinates(&b0);
        let (feedback, feedback_denominator) = series::integer_coordinates(feedback);
        Self {
            direct,
            direct_denominator,
            feedback: feedback
                .into_iter()
                .enumerate()
                .filter(|(_, c)| !c.is_zero())
                .collect(),
            feedback_denominator,
        }
    }

    fn form(&self, h: &Q, z: &[BigInt], z_denominator: &BigInt) -> series::Form {
        let width = self.direct.len() / 2;
        let (a, b) = self.direct.split_at(width);
        let feedback_denominator = &self.feedback_denominator * z_denominator;
        let common = self.direct_denominator.lcm(&feedback_denominator);
        let base_scale = &common / &self.direct_denominator;
        let feedback_scale = h.numer() * (&common / feedback_denominator);
        let coefficients = a
            .iter()
            .zip(b)
            .enumerate()
            .map(|(i, (a, b))| {
                let gain: BigInt = self
                    .feedback
                    .iter()
                    .map(|(j, c)| c * &z[j * width + i])
                    .sum();
                (a * h.denom() + b * h.numer()) * &base_scale - gain * &feedback_scale
            })
            .collect();
        series::Form::from_integers(coefficients, common * h.denom())
    }
}

struct Point {
    outputs: Vec<series::Form>,
    non_winding: Vec<usize>,
    slopes: Vec<series::Form>,
    capacitor_voltages: Vec<(usize, series::Form)>,
    original: FloatRows,
    rhs: Vec<(usize, series::Form)>,
    series_equalities: Vec<(usize, usize, bool)>,
    winding_transfer: Option<[WindingTransfer; 2]>,
}

struct WindingTransfer {
    denominator: BigInt,
    rows: Vec<series::Form>,
}

impl WindingTransfer {
    fn new<'a>(forms: impl Iterator<Item = &'a series::Form> + Clone) -> Self {
        let denominator = forms
            .clone()
            .fold(BigInt::one(), |d, f| d.lcm(f.denominator()));
        let rows = forms.map(|f| f.rescaled(&denominator)).collect();
        Self { denominator, rows }
    }
}

struct WindingRounding {
    pivots: Vec<Option<series::Form>>,
}

impl WindingRounding {
    fn new(ds: &[Device], cuts: &Cuts) -> Self {
        let mut rows = Vec::new();
        cuts.coordinate_constraints(ds, |r| rows.push(r));
        let pivots = reduce(rows, cuts.columns.len())
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                row.map(|mut r| {
                    r[i] = Q::zero();
                    series::Form::new(&r)
                })
            })
            .collect();
        Self { pivots }
    }

    fn apply(
        &self,
        transfer: &WindingTransfer,
        z: &[BigInt],
        denominator: &BigInt,
        outputs: Option<&[Bound]>,
        ds: &[Device],
        cuts: &Cuts,
    ) -> Option<Row> {
        let denominator = &transfer.denominator * denominator;
        let numerators: Vec<_> = transfer.rows.iter().map(|f| f.apply(z)).collect();
        let rounded = |i: usize| {
            outputs
                .map(|x| x[ds[cuts.columns[i]].branch()].value)
                .or_else(|| Q::new_raw(numerators[i].clone(), denominator.clone()).to_f64())
                .filter(|v| v.is_finite())
        };
        let rounded: Vec<_> = (0..self.pivots.len()).map(rounded).collect::<Option<_>>()?;
        self.round(numerators, &denominator, &rounded)
    }

    fn round(&self, numerators: Vec<BigInt>, denominator: &BigInt, rounded: &[f64]) -> Option<Row> {
        let exact = || {
            numerators
                .iter()
                .map(|n| Q::new(n.clone(), denominator.clone()))
                .collect()
        };
        let mut result: Row = self
            .pivots
            .iter()
            .zip(rounded)
            .map(|(pivot, &v)| {
                if pivot.is_none() {
                    Q::raw(v)
                } else {
                    Q::zero()
                }
            })
            .collect();
        // Rounding free coordinates preserves the sign unless a nonzero
        // exact value underflows. Keep the old exact solution in that case.
        if rounded
            .iter()
            .zip(&numerators)
            .any(|(&v, n)| v == 0. && !n.is_zero())
        {
            return Some(exact());
        }
        if self.pivots.iter().all(Option::is_none) {
            return Some(result);
        }
        let (free, scale) = series::integer_coordinates(&result);
        let changes: Vec<_> = self
            .pivots
            .iter()
            .zip(&numerators)
            .zip(free)
            .map(|((pivot, n), v)| {
                if pivot.is_none() {
                    n * &scale - v * denominator
                } else {
                    BigInt::ZERO
                }
            })
            .collect();
        let common = denominator * &scale;
        for (i, row) in self.pivots.iter().enumerate() {
            let Some(row) = row else { continue };
            // The pivot changes by B times (old_free - rounded_free).
            // Work on integer numerators until the sign and display checks
            // choose between the reconstructed and original representatives.
            let base = &numerators[i] * &scale * row.denominator();
            let candidate = base + row.apply(&changes);
            let divisor = &common * row.denominator();
            let raw = Q::new_raw(candidate, divisor);
            if raw.numer().sign() != numerators[i].sign()
                || raw.to_f64().filter(|v| v.is_finite())? != rounded[i]
            {
                return Some(exact());
            }
            let (num, den) = raw.into_raw();
            result[i] = Q::new(num, den);
        }
        Some(result)
    }
}

struct Margin {
    direct: [Row; 2],
    indirect: Row,
    numerator: Vec<Form>,
    bernstein: std::cell::OnceCell<Option<Vec<Form>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Prefix {
    Clear,
    Exit,
    Uncertain,
}

fn form(row: &[Bound]) -> Form {
    row.iter()
        .copied()
        .enumerate()
        .filter(|(_, c)| c.lo != 0. || c.hi != 0.)
        .collect()
}

fn bind(form: &Form, input: &[Bound]) -> Bound {
    form.iter().fold(Bound::default(), |sum, &(i, c)| {
        let x = input[i];
        if x.lo == 0. && x.hi == 0. {
            return sum;
        }
        // The extreme of each bilinear term is at a corner. Fuse the
        // product with the running bound before rounding outward once.
        let lo = |a: f64| a.mul_add(if a >= 0. { x.lo } else { x.hi }, sum.lo);
        let hi = |a: f64| a.mul_add(if a >= 0. { x.hi } else { x.lo }, sum.hi);
        Bound {
            value: c.value.mul_add(x.value, sum.value),
            lo: lo(c.lo).min(lo(c.hi)).next_down(),
            hi: hi(c.lo).max(hi(c.hi)).next_up(),
        }
    })
}

impl Margin {
    fn bernstein(&self, width: usize) -> Option<&[Form]> {
        // On [0, 1], b_i is the sum of a_j * C(i,j)/C(n,j).
        // Apply the transform to input coefficients once per mode, keeping
        // the basis conversion and the online dot product outward-rounded.
        self.bernstein
            .get_or_init(|| {
                let degree = self.numerator.len() - 1;
                (0..=degree)
                    .map(|i| {
                        let mut ratio = Bound::raw(1.);
                        let mut row = vec![Bound::default(); width];
                        for (j, coefficients) in self.numerator.iter().enumerate().take(i + 1) {
                            if j > 0 {
                                ratio = ratio * Bound::raw((i - j + 1) as f64)
                                    / Bound::raw((degree - j + 1) as f64);
                            }
                            for &(k, coefficient) in coefficients {
                                row[k] = row[k] + ratio * coefficient;
                            }
                        }
                        row.iter().all(|c| c.finite()).then(|| form(&row))
                    })
                    .collect()
            })
            .as_deref()
    }
}

fn linear_combination(row: &[Q], matrix: &[Row], width: usize) -> Row {
    let mut result = vec![Q::zero(); width];
    for (gain, coefficients) in row.iter().zip(matrix).filter(|(q, _)| !q.is_zero()) {
        for (out, c) in result
            .iter_mut()
            .zip(coefficients)
            .filter(|(_, q)| !q.is_zero())
        {
            *out += gain * c;
        }
    }
    result
}

impl Cache {
    pub(super) fn share(&mut self) -> Self {
        let modes = self.modes.get_or_insert_with(Default::default).clone();
        Self {
            step: self.step,
            modes: Some(modes),
        }
    }

    pub(super) fn nominal(&self, sample: Sample) -> bool {
        self.step > 0. && sample.is_fixed_h(self.step)
    }

    pub(super) fn new(step: f64) -> Self {
        Self {
            step,
            ..Self::default()
        }
    }

    pub(super) fn keeps(
        &mut self,
        ds: &[Device],
        n: usize,
        sample: Sample,
        root: Option<&Root>,
    ) -> bool {
        self.mode(ds, n, sample)
            .is_some_and(|mode| mode.keeps(ds, sample, root))
    }

    fn mode(&mut self, ds: &[Device], n: usize, sample: Sample) -> Option<Rc<Mode>> {
        if !(sample.h > 0. && sample.h.is_finite() && self.step > 0.) {
            return None;
        }
        // The planner and accepting solver share a cache for one physical
        // circuit. Group contraction takes the existing path, so wiring,
        // storage scales and source family are constant within this cache.
        let key: Vec<_> = ds
            .iter()
            .filter_map(|d| {
                d.mode_coefficient()
                    .or_else(|| d.storage().map(|s| u64::from(s.slope.is_some())))
            })
            .collect();
        let mut modes = self.modes.get_or_insert_with(Default::default).borrow_mut();
        if modes.len() >= 24 && !modes.contains_key(&key) {
            modes.clear();
        }
        let mode = modes
            .entry(key)
            .or_insert_with(|| Mode::build(ds, n, self.step).map(Rc::new));
        mode.clone()
    }

    pub(super) fn root_response(
        &mut self,
        ds: &[Device],
        n: usize,
        sample: Sample,
    ) -> Option<(f64, Row, Vec<Row>)> {
        self.mode(ds, n, sample)?.root_response(ds, sample)
    }

    pub(super) fn step(&mut self, ds: &[Device], sample: Sample, n: usize) -> Option<Step> {
        self.mode(ds, n, sample)?.step(ds, sample, n)
    }

    pub(super) fn plan(
        &mut self,
        ds: &[Device],
        sample: Sample,
        n: usize,
    ) -> Option<(Prefix, Option<Step>)> {
        let mode = self.mode(ds, n, sample)?;
        let input = mode.history(ds, sample, None)?;
        let (z, denominator) = series::integer_coordinates(&input);
        if !mode.compatible(&z) {
            return None;
        }
        let prefix = mode.prefix(ds, sample, None, &input);
        let step = (prefix != Prefix::Exit)
            .then(|| mode.endpoint(ds, sample, n, &z, &denominator))
            .flatten();
        Some((prefix, step))
    }
}

impl Mode {
    fn build(ds: &[Device], n: usize, step: f64) -> Option<Self> {
        if n > 64
            || !ds.iter().any(|d| d.storage().is_some())
            || ds.iter().any(|d| {
                matches!(d.kind, Kind::Sine(..)) || d.storage().is_some_and(|s| s.slope.is_none())
            })
        {
            return None;
        }
        let scale = f64::from_bits(((step.to_bits() >> 52) + 1) << 52);
        if !(scale.is_normal() && (2. * scale).is_normal()) {
            return None;
        }
        let nodes = ds.iter().filter_map(|d| d.branch).min()?;
        let roots = transformer::gauge_components(ds, nodes);
        if ds.iter().any(|d| {
            (d.record.voltage || matches!(d.kind, Kind::Voltmeter))
                && roots[d.p.unwrap_or(nodes)] != roots[d.n.unwrap_or(nodes)]
        }) {
            return None;
        }
        let inputs: Vec<_> = ds
            .iter()
            .enumerate()
            .flat_map(|(i, d)| {
                if d.storage().is_some() {
                    [Some(Input::State(i)), Some(Input::Slope(i))]
                } else {
                    [
                        matches!(d.kind, Kind::Dc(_)).then_some(Input::Source(i)),
                        None,
                    ]
                }
            })
            .flatten()
            .collect();
        let width = inputs.len();
        let reduction = Reduction::build(ds, n);
        let stamp = |h| {
            let sample = Sample::step(h, 0.);
            let mut rows = vec![vec![Q::zero(); n + 1]; n];
            assemble_exact(&mut rows, ds, sample, None);
            // Remove terms fixed by open branch laws before completing the
            // common-mode gauge. The island sum of original KCL then vanishes.
            for d in ds.iter().filter(|d| d.is_open_switch()) {
                for j in [d.p, d.n].into_iter().flatten() {
                    rows[j][d.branch()] = Q::zero();
                }
            }
            transformer::fix_pencil_gauges(ds, &mut rows);
            for row in &mut rows {
                row[n] = Q::zero();
                row.resize(n + 1 + width, Q::zero());
            }
            for (j, &input) in inputs.iter().enumerate() {
                let (i, coefficient) = input.coefficient(ds, sample);
                rows[ds[i].branch()][n + 1 + j] = coefficient;
            }
            reduction.apply(ds, &mut rows, |_| Q::zero(), -1.);
            for d in ds
                .iter()
                .filter(|d| d.storage().is_some_and(|s| s.variable == Variable::Current))
            {
                for c in &mut rows[d.branch()] {
                    *c *= Q::from_float(h)?;
                }
            }
            Some(rows)
        };
        let first = stamp(scale)?;
        let second = stamp(2. * scale)?;
        // u=h/scale. Multiplying each winding companion by h makes
        // both blocks affine in u. The differentiated KVL rows are constant.
        let mut rows: Vec<Row> = first
            .iter()
            .zip(&second)
            .map(|(p, q)| {
                let pairs: Vec<_> = p.iter().zip(q).map(|(p, q)| (p + p - q, q - p)).collect();
                let block = |k| {
                    pairs[..n]
                        .iter()
                        .chain(&pairs[n + 1..])
                        .map(move |(a, b)| if k == 0 { a.clone() } else { b.clone() })
                };
                block(0).chain(block(1)).collect()
            })
            .collect();

        // Eliminate the constant block using exact row operations. On a
        // vanishing row the constant RHS is a storage compatibility
        // condition, and only then may the linear coefficient replace it.
        let mut constraints = Vec::new();
        let block = n + width;
        loop {
            let basis = reduce(rows, 2 * block);
            let rank = basis[..n].iter().flatten().count();
            if rank == n {
                rows = basis.into_iter().take(n).collect::<Option<_>>()?;
                break;
            }
            if constraints.len() >= n {
                return None;
            }
            rows = basis.into_iter().flatten().collect();
            if rows.len() != n {
                return None;
            }
            for row in &mut rows[rank..] {
                constraints.push(row[n..block].to_vec());
                let (left, right) = row.split_at_mut(block);
                left.clone_from_slice(right);
                row[block..].fill(Q::zero());
            }
        }

        // x + u U V x = b0 + u b1. V is the exact row-space basis of
        // the dynamic block. Its pivot columns of U V give U directly.
        let basis = reduce(
            rows.iter().map(|r| r[block..block + n].to_vec()).collect(),
            n,
        );
        let (pivots, v): (Vec<_>, Vec<_>) = basis
            .into_iter()
            .enumerate()
            .filter_map(|(i, row)| Some((i, row?)))
            .unzip();
        let order = v.len();
        if order > 12 {
            return None;
        }
        let u: Vec<Row> = rows
            .iter()
            .map(|r| pivots.iter().map(|&j| r[block + j].clone()).collect())
            .collect();
        let b0: Vec<Row> = rows.iter().map(|r| r[n..block].to_vec()).collect();
        let b1: Vec<Row> = rows.iter().map(|r| r[block + n..].to_vec()).collect();
        let a: Vec<_> = v
            .iter()
            .map(|row| linear_combination(row, &u, order))
            .collect();
        let z0: Vec<_> = v
            .iter()
            .map(|row| linear_combination(row, &b0, width))
            .collect();
        let z1: Vec<_> = v
            .iter()
            .map(|row| linear_combination(row, &b1, width))
            .collect();

        let enclosed = |matrix: &[Row]| {
            matrix
                .iter()
                .map(|r| r.iter().map(enclose).collect::<Option<Vec<_>>>())
                .collect::<Option<Vec<_>>>()
        };
        let a_box = enclosed(&a)?;
        let zp = [enclosed(&z0)?, enclosed(&z1)?];
        let output = |row: &Row| {
            Output::new(
                linear_combination(row, &b0, width),
                linear_combination(row, &b1, width),
                &linear_combination(row, &u, order),
            )
        };
        let outputs = b0
            .iter()
            .zip(&b1)
            .zip(&u)
            .map(|((b0, b1), u)| Output::new(b0.clone(), b1.clone(), u))
            .collect();
        let voltage = |d: &Device, gain: &Q| {
            let mut v = vec![Q::zero(); n];
            if let Some(p) = d.p {
                v[p] += gain;
            }
            if let Some(n) = d.n {
                v[n] -= gain;
            }
            v
        };
        let slopes = ds
            .iter()
            .filter_map(|d| {
                let s = d.storage().filter(|s| s.variable == Variable::Current)?;
                Some(output(&voltage(d, &Q::raw(s.scale).recip())))
            })
            .collect();
        let capacitor_voltages = ds
            .iter()
            .enumerate()
            .filter(|(_, d)| d.has_exact_voltage_endpoint())
            .map(|(i, d)| {
                let mut row = voltage(d, &Q::one());
                row[d.branch()] -= Q::raw(d.series_resistance);
                (i, output(&row))
            })
            .collect();
        // Faddeev–LeVerrier on the storage-sized matrix. B_k are the
        // coefficients of adj(I+uA), c_k those of det(I+uA).
        let mut determinant = vec![Bound::raw(1.)];
        let mut adj = (0..order)
            .map(|i| {
                (0..order)
                    .map(|j| Bound::raw(f64::from(i == j)))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        for k in 1..=order {
            let product: Vec<Vec<_>> = a_box
                .iter()
                .map(|row| {
                    (0..order)
                        .map(|j| {
                            row.iter()
                                .zip(&adj)
                                .fold(Bound::default(), |s, (&a, b)| s + a * b[j])
                        })
                        .collect()
                })
                .collect();
            let coefficient = product
                .iter()
                .enumerate()
                .fold(Bound::default(), |sum, (i, row)| sum + row[i])
                / Bound::raw(k as f64);
            determinant.push(coefficient);
            adj = product
                .into_iter()
                .enumerate()
                .map(|(i, row)| {
                    row.into_iter()
                        .enumerate()
                        .map(|(j, c)| if i == j { coefficient + -c } else { -c })
                        .collect()
                })
                .collect();
        }
        let mut z = vec![zp[0].clone()];
        for k in 1..=order {
            let previous = &z[k - 1];
            let next = (0..order)
                .map(|j| {
                    (0..width)
                        .map(|i| {
                            determinant[k] * zp[0][j][i]
                                + determinant[k - 1] * zp[1][j][i]
                                + -a_box[j]
                                    .iter()
                                    .zip(previous)
                                    .fold(Bound::default(), |s, (&a, b)| s + a * b[i])
                        })
                        .collect()
                })
                .collect();
            z.push(next);
        }
        let mut margins: Vec<Margin> = Vec::new();
        for d in ds.iter().filter(|d| switch_sign(d).is_some()) {
            let sign = Q::from_float(switch_sign(d)?)?;
            let mut out = vec![Q::zero(); n];
            if d.conducting {
                out[d.branch()] = sign;
            } else {
                // A gauge-dependent margin cannot establish a physical sign.
                if roots[d.p.unwrap_or(nodes)] != roots[d.n.unwrap_or(nodes)] {
                    return None;
                }
                if let Some(p) = d.p {
                    out[p] -= &sign;
                }
                if let Some(n) = d.n {
                    out[n] += &sign;
                }
            }
            let direct = [
                linear_combination(&out, &b0, width),
                linear_combination(&out, &b1, width),
            ];
            let indirect = linear_combination(&out, &u, order);
            if direct.iter().flatten().chain(&indirect).all(Zero::is_zero) {
                return None;
            }
            // Compare the exact transfer on all inputs, before enclosing it.
            if margins
                .iter()
                .any(|m| m.direct == direct && m.indirect == indirect)
            {
                continue;
            }
            let direct_box = enclosed(&direct)?;
            let indirect_box = indirect.iter().map(enclose).collect::<Option<Vec<_>>>()?;
            let c = |k| determinant.get(k).copied().unwrap_or_default();
            let mut numerator = vec![form(&direct_box[0])];
            for k in 1..=order + 1 {
                numerator.push(form(
                    &(0..width)
                        .map(|i| {
                            c(k) * direct_box[0][i]
                                + c(k - 1) * direct_box[1][i]
                                + -indirect_box
                                    .iter()
                                    .zip(&z[k - 1])
                                    .fold(Bound::default(), |s, (&a, b)| s + a * b[i])
                        })
                        .collect::<Vec<_>>(),
                ));
            }
            margins.push(Margin {
                direct,
                indirect,
                numerator,
                bernstein: Default::default(),
            });
        }
        let coordinates = Coordinates::build(ds, n);
        let permanent_cut = coordinates.includes_mode_cuts(ds, n);
        let mode_cuts = Cuts::build(ds, n);
        let winding_rounding =
            (reduction.rank() != 0).then(|| WindingRounding::new(ds, &mode_cuts));
        Some(Self {
            winding_rounding,
            scale,
            inputs,
            constraint_forms: constraints
                .iter()
                .filter(|r| r.iter().any(|c| !c.is_zero()))
                .map(series::Form::new)
                .collect(),
            constraints,
            positive_determinant: positive(&determinant, 1.),
            determinant,
            root_coefficients: Default::default(),
            margins,
            a,
            z0,
            z1,
            outputs,
            slopes,
            capacitor_voltages,
            points: RefCell::default(),
            reduction,
            coordinates,
            mode_cuts,
            permanent_cut,
        })
    }

    fn root_response(&self, ds: &[Device], sample: Sample) -> Option<(f64, Row, Vec<Row>)> {
        if !self.permanent_cut
            || !self.coordinates.keeps_history(ds, None)
            || !self
                .reduction
                .keeps_dc_history(ds, sample.interval_start, None)
            || sample.h.next_up() / self.scale > 1.
        {
            return None;
        }
        let input = self
            .inputs
            .iter()
            .map(|i| i.exact(ds, None))
            .collect::<Option<Row>>()?;
        if self.constraints.iter().any(|r| !dot(r, &input).is_zero()) {
            return None;
        }
        // The same homogeneous response as the outward sweep, with
        // exact coefficients for the exit equality and reconstruction.
        let coefficients = self
            .root_coefficients
            .get_or_init(|| RootCoefficients::build(&self.a));
        let RootCoefficients {
            determinant,
            matrix,
            powers,
        } = coefficients;
        let order = matrix.len();
        let base: Row = self
            .z0
            .iter()
            .chain(&self.z1)
            .map(|r| dot(r, &input))
            .collect();
        let (base, state_denominator) = series::integer_coordinates(&base);
        let (b0, b1) = base.split_at(order);
        // The numerator of z uses denominator S*D^k at order k.
        let mut z = vec![b0.to_vec()];
        for k in 1..=order {
            let next = matrix
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let feedback: BigInt = row
                        .iter()
                        .zip(&z[k - 1])
                        .filter(|(c, _)| !c.is_zero())
                        .map(|(c, x)| c * x)
                        .sum();
                    &determinant[k] * &b0[i] + &determinant[k - 1] * &powers[1] * &b1[i] - feedback
                })
                .collect();
            z.push(next);
        }
        let (input, denominator) = series::integer_coordinates(&input);
        let mut rows = vec![Vec::with_capacity(self.outputs.len()); order + 2];
        for out in &self.outputs {
            let (a, b) = out.direct.split_at(input.len());
            let direct = |r: &[BigInt]| {
                r.iter()
                    .zip(&input)
                    .filter(|(c, _)| !c.is_zero())
                    .map(|(c, x)| c * x)
                    .sum::<BigInt>()
            };
            let direct_denominator = &denominator * &out.direct_denominator;
            let feedback_denominator = &state_denominator * &out.feedback_denominator;
            let common = direct_denominator.lcm(&feedback_denominator);
            let direct_scale = &common / direct_denominator;
            let (a, b) = (direct(a) * &direct_scale, direct(b) * direct_scale);
            let feedback_scale = &common / feedback_denominator;
            for (k, row) in rows.iter_mut().enumerate() {
                let mut numerator = &determinant[k] * &a;
                if k > 0 {
                    let gain: BigInt = out.feedback.iter().map(|(i, c)| &z[k - 1][*i] * c).sum();
                    numerator += (&determinant[k - 1] * &b - gain * &feedback_scale) * &powers[1];
                }
                row.push(Q::new(numerator, &common * &powers[k]));
            }
        }
        let det = determinant
            .iter()
            .zip(powers)
            .map(|(c, d)| Q::new(c.clone(), d.clone()))
            .collect();
        Some((self.scale, det, rows))
    }

    fn point(&self, ds: &[Device], sample: Sample, n: usize) -> Option<Point> {
        let u = Q::from_float(sample.h / self.scale)?;
        let order = self.a.len();
        let matrix = self
            .a
            .iter()
            .zip(&self.z0)
            .zip(&self.z1)
            .enumerate()
            .map(|(i, ((a, z0), z1))| {
                a.iter()
                    .enumerate()
                    .map(|(j, a)| &u * a + if i == j { Q::one() } else { Q::zero() })
                    .chain(z0.iter().zip(z1).map(|(b, c)| b + &u * c))
                    .collect()
            })
            .collect();
        let z: Vec<Row> = reduce(matrix, order + self.inputs.len())
            .into_iter()
            .take(order)
            .map(|row| Some(row?[order..].to_vec()))
            .collect::<Option<_>>()?;
        let (z, z_denominator) =
            series::integer_coordinates(&z.into_iter().flatten().collect::<Row>());
        let build = |f: &Output| f.form(&u, &z, &z_denominator);
        // These rows precede voltage-loop reduction and gauge completion.
        // Their RHS uses the same exact histories as the reduced solve.
        let mut original = vec![vec![Q::zero(); n + 1]; n];
        assemble_exact(&mut original, ds, sample, None);
        let mut rhs = BTreeMap::new();
        for (j, &input) in self.inputs.iter().enumerate() {
            let (i, coefficient) = input.coefficient(ds, sample);
            let row = ds[i].branch();
            original[row][n] = Q::zero();
            rhs.entry(row)
                .or_insert_with(|| vec![Q::zero(); self.inputs.len()])[j] = coefficient;
        }
        let nodes = ds.iter().filter_map(|d| d.branch).min()?;
        let mut is_winding = vec![false; n];
        for d in ds.iter().filter(|d| super::cutsets::winding(d)) {
            is_winding[d.branch()] = true;
        }
        let outputs: Vec<_> = self.outputs.iter().map(build).collect();
        let slopes: Vec<_> = self.slopes.iter().map(build).collect();
        let winding_transfer = self.winding_rounding.as_ref().map(|_| {
            [
                WindingTransfer::new(
                    self.mode_cuts
                        .columns
                        .iter()
                        .map(|&i| &outputs[ds[i].branch()]),
                ),
                WindingTransfer::new(slopes.iter()),
            ]
        });
        Some(Point {
            winding_transfer,
            original: FloatRows::from_exact(&original)?,
            rhs: rhs
                .into_iter()
                .map(|(i, row)| (i, series::Form::new(&row)))
                .collect(),
            series_equalities: series_equalities(&original, nodes),
            outputs,
            non_winding: (0..n).filter(|&i| !is_winding[i]).collect(),
            slopes,
            capacitor_voltages: self
                .capacitor_voltages
                .iter()
                .map(|(i, f)| (*i, build(f)))
                .collect(),
        })
    }

    fn step(&self, ds: &[Device], sample: Sample, n: usize) -> Option<Step> {
        let input = self.history(ds, sample, None)?;
        let (z, denominator) = series::integer_coordinates(&input);
        self.compatible(&z)
            .then(|| self.endpoint(ds, sample, n, &z, &denominator))
            .flatten()
    }

    fn history(&self, ds: &[Device], sample: Sample, root: Option<&Root>) -> Option<Row> {
        let u = sample.h / self.scale;
        if !u.is_normal()
            || u > 1.
            || !self
                .reduction
                .keeps_dc_history(ds, sample.interval_start, root)
            || !self.coordinates.keeps_history(ds, root)
        {
            return None;
        }
        self.inputs.iter().map(|i| i.exact(ds, root)).collect()
    }

    fn compatible(&self, z: &[BigInt]) -> bool {
        self.constraint_forms.iter().all(|form| form.is_zero_at(z))
    }

    fn endpoint(
        &self,
        ds: &[Device],
        sample: Sample,
        n: usize,
        z: &[BigInt],
        denominator: &BigInt,
    ) -> Option<Step> {
        let mut points = self.points.borrow_mut();
        let key = sample.h.to_bits();
        if points.len() >= 32 && !points.contains_key(&key) {
            return None;
        }
        let point = points
            .entry(key)
            .or_insert_with(|| self.point(ds, sample, n))
            .as_ref()?;
        let round = |f: &series::Form| f.round(z, denominator);
        let enclosure = |value: f64, exact_zero| {
            value.is_finite().then_some(if exact_zero {
                Bound::default()
            } else {
                Bound {
                    value,
                    lo: value.next_down(),
                    hi: value.next_up(),
                }
            })
        };
        let enclosed = |f: &series::Form| {
            let (value, exact_zero) = f.round_with_zero(z, denominator)?;
            enclosure(value, exact_zero)
        };
        let winding = |f: &series::Form, independent| {
            if independent {
                let (hi, lo, exact_zero) = f.round_pair(z, denominator)?;
                Some((enclosure(hi, exact_zero)?, lo))
            } else {
                Some((enclosed(f)?, 0.))
            }
        };
        let (output, windings, storage) = if self.reduction.rank() == 0 {
            if !self.permanent_cut {
                return None;
            }
            let mut output = vec![Bound::default(); n];
            for &i in &point.non_winding {
                output[i] = enclosed(&point.outputs[i])?;
            }
            let windings = self.coordinates.endpoint_from_outputs(
                ds,
                &point.series_equalities,
                &mut output,
                |i, independent| winding(&point.outputs[i], independent),
                |i, independent| winding(&point.slopes[i], independent),
            )?;
            (output, windings, Vec::new())
        } else {
            let output = point
                .outputs
                .iter()
                .map(enclosed)
                .collect::<Option<Vec<_>>>()?;
            if !bounds::strict(ds, std::iter::empty(), &output, 0.) {
                return None;
            }
            // Storage commit only needs the winding currents and their
            // derivatives. The latter are exact (Vp - Vn) / L forms of the
            // same output, before either node voltage is rounded.
            let cuts = &self.mode_cuts;
            let [current, slope] = point.winding_transfer.as_ref()?;
            let rounding = self.winding_rounding.as_ref()?;
            let currents = rounding.apply(current, z, denominator, Some(&output), ds, cuts)?;
            let slopes = rounding.apply(slope, z, denominator, None, ds, cuts)?;
            let states = cuts
                .columns
                .iter()
                .copied()
                .zip(currents.into_iter().zip(slopes))
                .map(|(i, (current, slope))| {
                    (
                        i,
                        History {
                            current,
                            slope: Some(slope),
                        },
                    )
                })
                .collect();
            let storage = point
                .capacitor_voltages
                .iter()
                .map(|(i, f)| {
                    let value = round(f)?;
                    value.is_finite().then_some((*i, value))
                })
                .collect::<Option<_>>()?;
            (
                output,
                Endpoint::Coordinates {
                    states,
                    retain_history: true,
                },
                storage,
            )
        };
        if self.reduction.rank() == 0 && !bounds::strict(ds, std::iter::empty(), &output, 0.) {
            return None;
        }
        let values: Vec<_> = output.iter().map(|b| b.value).collect();
        if storage.is_empty() && ds.iter().any(|d| d.needs_exact_endpoint(sample, &values)) {
            return None;
        }
        let mut rows = point.original.clone();
        for (row, rhs) in &point.rhs {
            rows.set_rhs(*row, round(rhs)?);
        }
        if rows.uncertified_row(&values).is_some() {
            return None;
        }
        Some(Step {
            values,
            rows,
            windings,
            storage,
            slopes: Vec::new(),
            winding_slopes: Vec::new(),
        })
    }

    fn keeps(&self, ds: &[Device], sample: Sample, root: Option<&Root>) -> bool {
        let Some(input) = self.history(ds, sample, root) else {
            return false;
        };
        if self.constraints.iter().any(|r| !dot(r, &input).is_zero()) {
            return false;
        }
        self.prefix(ds, sample, root, &input) == Prefix::Clear
    }

    fn prefix(&self, ds: &[Device], sample: Sample, root: Option<&Root>, input: &Row) -> Prefix {
        let end = (sample.h.next_up() / self.scale).next_up();
        if end > 1. || !(self.positive_determinant || positive(&self.determinant, end)) {
            return Prefix::Uncertain;
        }
        let Some(bounds) = self
            .inputs
            .iter()
            .zip(input)
            .map(|(i, x)| i.bound(ds, root, x))
            .collect::<Option<Vec<_>>>()
        else {
            return Prefix::Uncertain;
        };
        let mut strict_start = true;
        let mut exit = false;
        let mut clear = true;
        for m in &self.margins {
            if m.bernstein(input.len()).is_some_and(|forms| {
                forms.iter().all(|f| {
                    let value = bind(f, &bounds);
                    value.finite() && value.lo > 0.
                })
            }) {
                continue;
            }
            let mut polynomial: Vec<_> = m.numerator.iter().map(|f| bind(f, &bounds)).collect();
            strict_start &= polynomial[0].finite() && polynomial[0].lo > 0.;
            if positive(&polynomial, end) {
                continue;
            }
            if polynomial[0].lo > 0. || polynomial[0].hi < 0. {
                let h = Bound::raw(sample.h / self.scale);
                let terminal = polynomial
                    .iter()
                    .rev()
                    .fold(Bound::default(), |v, &c| v * h + c);
                exit |= terminal.finite() && terminal.hi < 0.;
                clear = false;
                continue;
            }
            // Initial zero coefficients are properties of the exact
            // input and pencil, not small residuals. Since det(0)=1,
            // the first nonzero coefficient of the response and of its
            // numerator coincide.
            let x = input;
            let mut leading = dot(&m.direct[0], x);
            let mut coefficients = None;
            let mut positive_after_contact = false;
            for k in 0..polynomial.len() {
                if k > 0 {
                    let z = coefficients
                        .get_or_insert_with(|| self.z0.iter().map(|r| dot(r, x)).collect::<Row>());
                    leading = -dot(&m.indirect, z);
                    if k == 1 {
                        leading += dot(&m.direct[1], x);
                    }
                    if leading.is_zero() {
                        *z = self
                            .a
                            .iter()
                            .zip(&self.z1)
                            .map(|(r, b)| -dot(r, z) + if k == 1 { dot(b, x) } else { Q::zero() })
                            .collect();
                    }
                }
                if !leading.is_zero() {
                    if let Some(b) = enclose(&leading) {
                        polynomial[k] = b;
                        positive_after_contact = positive(&polynomial[k..], end);
                    }
                    break;
                }
            }
            clear &= positive_after_contact;
        }
        if clear {
            Prefix::Clear
        } else if self.permanent_cut && strict_start && exit {
            Prefix::Exit
        } else {
            Prefix::Uncertain
        }
    }
}

pub(super) fn positive(p: &[Bound], end: f64) -> bool {
    let h = Bound {
        value: end,
        lo: 0.,
        hi: end,
    };
    let range = p.iter().rev().fold(Bound::default(), |v, &c| v * h + c);
    if range.finite() && range.lo > 0. {
        return true;
    }
    // Convert to Bernstein on the requested width, never extrapolate
    // from sampled margins or treat a zero-containing interval as equal.
    let n = p.len() - 1;
    let e = Bound::raw(end);
    let scaled: Vec<_> = p
        .iter()
        .scan(Bound::raw(1.), |power, &c| {
            let value = c * *power;
            *power = *power * e;
            Some(value)
        })
        .collect();
    (0..=n).all(|i| {
        let mut ratio = Bound::raw(1.);
        let mut value = scaled[0];
        for (j, &c) in scaled.iter().enumerate().take(i + 1).skip(1) {
            ratio = ratio * Bound::raw((i - j + 1) as f64) / Bound::raw((n - j + 1) as f64);
            value = value + ratio * c;
        }
        value.finite() && value.lo > 0.
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::Document;
    use crate::solver::{self, Control, commutation, cutsets};
    use num_traits::Signed;

    #[test]
    fn winding_rounding_keeps_the_affine_constraint_or_the_original_history() {
        let rounding = WindingRounding {
            pivots: vec![Some(series::Form::new(&vec![Q::zero(), Q::one()])), None],
        };
        let denominator = BigInt::from(3);
        let rounded = [7. / 3., 1. / 3.];
        let projected = rounding
            .round(vec![7.into(), 1.into()], &denominator, &rounded)
            .unwrap();
        assert_eq!(projected[1], Q::raw(rounded[1]));
        assert_eq!(&projected[0] + &projected[1], Q::new(8.into(), 3.into()));
        assert_eq!(projected[0].to_f64(), Some(rounded[0]));

        // Rounding the free winding would move the pivot away from exact zero.
        let fallback = rounding
            .round(vec![0.into(), 1.into()], &denominator, &[0., rounded[1]])
            .unwrap();
        assert_eq!(fallback, vec![Q::zero(), Q::new(1.into(), 3.into())]);
    }

    #[test]
    fn cllc_frozen_mode_interior_exit() {
        let inputs: [&[u8]; 2] = [
            include_bytes!("../../tests/commutation_circuits/cllc-esr.litzsim"),
            include_bytes!("../../../../examples/reference/cllc.litzsim"),
        ];
        for bytes in inputs {
            let document = Document::from_bytes(bytes).unwrap();
            let connections = document.circuit().connections();
            let probes = solver::signal_probes(&document, &connections);
            let control = Control::compile(&document, &connections, &probes).unwrap();
            let (mut ds, n, clocks) =
                solver::assemble(&document, &connections, &probes, control.as_ref()).unwrap();
            let at = Sample::step(0., 0.);
            solver::update_drives(&mut ds, &clocks, at);
            for d in &mut ds {
                if let Kind::Storage(ref mut s) = d.kind {
                    s.slope = Some(0.);
                    if d.id == "L2" {
                        s.scale = 0.1;
                    }
                }
            }
            cutsets::initialize(&mut ds, n).unwrap();
            let mut instant = solver::right_limit::instant::TrapezoidalInstant::default();
            let solution = instant
                .restart(&mut ds, n, at, None, &mut Default::default())
                .unwrap();
            let mut slopes = solution.slopes.into_iter();
            for d in &mut ds {
                if let Kind::Storage(ref mut s) = d.kind {
                    s.slope = slopes.next();
                }
            }
            cutsets::restart(&mut ds, &solution.winding_slopes);
            // Freeze the first dead-time mode. A larger secondary
            // inductance keeps the rectifier current positive while the
            // primary switch margins leave and later re-enter.
            let left = 40e-9;
            let witness = 60e-9;
            let end = 100e-6;
            let signs = |h| {
                let values = commutation::dc_test_values(&ds, n, Sample::step(h, 0.)).unwrap();
                ds.iter()
                    .filter(|d| switch_sign(d).is_some())
                    .map(|d| (d.id, solver::right_limit::rectifier_margin(d, &values)))
                    .collect::<Vec<_>>()
            };
            assert!(signs(left).iter().all(|(_, margin)| margin.is_positive()));
            assert!(signs(end).iter().all(|(_, margin)| margin.is_positive()));
            let middle = signs(witness);
            for id in ["QAl", "QBh"] {
                assert!(
                    middle
                        .iter()
                        .any(|(d, margin)| *d == id && margin.is_negative())
                );
            }
            let mode = Mode::build(&ds, n, end).expect("valid reduced pencil");
            let inputs: Row = mode
                .inputs
                .iter()
                .map(|input| input.exact(&ds, None))
                .collect::<Option<_>>()
                .unwrap();
            let (coordinates, denominator) = series::integer_coordinates(&inputs);
            let reproduced: Row = mode
                .point(&ds, Sample::step(left, 0.), n)
                .unwrap()
                .outputs
                .iter()
                .map(|row| row.evaluate(&coordinates, &denominator))
                .collect();
            assert_eq!(
                reproduced,
                commutation::dc_test_values(&ds, n, Sample::step(left, 0.)).unwrap()
            );
            assert!(mode.keeps(&ds, Sample::step(left, 0.), None));
            assert!(!mode.keeps(&ds, Sample::step(end, 0.), None));
            let mut cache = Cache::new(end);
            let (prefix, endpoint) = cache.plan(&ds, Sample::step(left, 0.), n).unwrap();
            assert!(prefix == Prefix::Clear);
            assert!(cache.plan(&ds, Sample::step(end, 0.), n).unwrap().0 != Prefix::Clear);
            if mode.reduction.rank() != 0 {
                let step = endpoint.expect("dependent capacitor endpoint");
                let mut reference = ds.clone();
                let mut actual = ds.clone();
                let mut reference_values = step.values.clone();
                let mut actual_values = step.values;
                cutsets::accept(
                    &mut reference,
                    &mut reference_values,
                    Endpoint::Discrete(reproduced),
                )
                .unwrap();
                cutsets::accept(&mut actual, &mut actual_values, step.windings).unwrap();
                assert_eq!(actual_values, reference_values);
                for (a, b) in actual
                    .iter()
                    .zip(&reference)
                    .filter(|(d, _)| cutsets::winding(d))
                {
                    let a = a.winding_history.as_ref().unwrap();
                    let b = b.winding_history.as_ref().unwrap();
                    assert_eq!(a.current, b.current);
                    assert_eq!(a.slope, b.slope);
                }
            }
            let mut work = solver::audit::CommutationWork::default();
            let mut pencil = commutation::PencilCache::default();
            let upper =
                commutation::dc_prefix(&ds, n, 0., end, None, &mut work.root_search, &mut pencil)
                    .flatten()
                    .expect("exact chronological prefix found an exit");
            let event = commutation::trapezoidal_event(
                &ds,
                n,
                0.,
                upper,
                None,
                &mut instant,
                &mut work,
                &mut pencil,
                &mut commutation::RootCache::default(),
            )
            .expect("first exit");
            assert!(left < event.lo && event.hi < witness);
            assert!(event.hi - event.lo <= solver::ROOT_TIME_TOLERANCE);
        }
    }
}
