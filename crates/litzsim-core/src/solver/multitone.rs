//! Child of solver::commutation::trapezoidal_root. Builds multitone root pencils.
//! A common elapsed-time pencil with one sine and cosine column per frequency.
//! At a simple exit eliminate one excitation with the event equality. The
//! remaining excitation box and the Bernstein controls in elapsed time enclose
//! the left state, all source quadratures and the instantaneous restart.
use super::*;
use crate::solver::right_limit::series::integer_coordinates;
use crate::solver::{dependent::Reduction, rectifiers, tie_cut};
use num_bigint::BigInt;
use num_integer::Integer;
use std::collections::VecDeque;

type Polynomial = Row;
type Form = Vec<Polynomial>;

pub(super) fn sin_range(turns: &Q, bits: usize) -> Bounds {
    let t = turns - turns.floor();
    let u = if t <= q(0.25) {
        t
    } else if t < q(0.75) {
        q(0.5) - t
    } else {
        t - Q::one()
    };
    let (lo, hi, scale) = half_wave_interval(&u, bits);
    (Q::new(lo, scale.clone()), Q::new(hi, scale))
}

fn add(a: Bounds, b: Bounds) -> Bounds {
    (a.0 + b.0, a.1 + b.1)
}
fn midpoint(b: &Bounds) -> Q {
    (&b.0 + &b.1) / q(2.)
}

struct Tone {
    f: f64,
    origin: Option<(Q, Q)>,
}

fn tau_bounds() -> Bounds {
    let scale = 10u128.pow(30);
    let lo = Q::new(6283185307179586476925286766559i128.into(), scale.into());
    let hi = &lo + Q::new(1.into(), scale.into());
    (lo, hi)
}

fn angular_sine(radians: &Q, shift: Q, bits: usize) -> Bounds {
    let (lo, hi) = tau_bounds();
    let (a, b) = product((radians.clone(), radians.clone()), (hi.recip(), lo.recip()));
    let scale = Q::from_integer(num_bigint::BigInt::one() << bits);
    let center = ((&a + &b) * &scale / q(2.)).floor() / scale;
    let radius = (&center - a).abs().max((b - &center).abs()) * q(7.);
    let (lo, hi) = sin_range(&(center + shift), bits);
    (lo - &radius, hi + radius)
}

impl Tone {
    fn components(&self, start: &Q, h: &Q, bits: usize, stamp: bool) -> [Bounds; 2] {
        let f = q(self.f);
        if let Some((s, c)) = &self.origin {
            let (sine, cos) = if stamp {
                let angle = h * q(TAU * self.f);
                (
                    angular_sine(&angle, Q::zero(), bits),
                    angular_sine(&angle, q(0.25), bits),
                )
            } else {
                let angle = h * f;
                (sin_range(&angle, bits), sin_range(&(angle + q(0.25)), bits))
            };
            let scaled = |a: &Q, x: Bounds| product((a.clone(), a.clone()), x);
            [
                add(scaled(s, cos.clone()), scaled(c, sine.clone())),
                add(scaled(c, cos), scaled(&-s, sine)),
            ]
        } else {
            let angle = (start + h) * f;
            [sin_range(&angle, bits), sin_range(&(angle + q(0.25)), bits)]
        }
    }
}

struct Pencil {
    det: Polynomial,
    // Polynomial by excitation, then power of h, then physical output.
    columns: Vec<Vec<Row>>,
}

struct StartDelta {
    index: usize,
    state: Q,
    slope: Q,
}

pub(in crate::solver) struct AcceptedRows<'a> {
    pub(in crate::solver) start: f64,
    pub(in crate::solver) devices: Vec<Device<'a>>,
}

/// Prepared interpolation rows for a constant coefficient matrix. Stored
/// histories remain in the RHS and never enter the equality key.
#[derive(Default)]
pub(in crate::solver) struct PencilCache(VecDeque<ModePoints>);

struct ModePoints {
    first_coefficients: Vec<Row>,
    points: Vec<Option<InterpolationPoint>>,
}

struct InterpolationPoint {
    coefficients: Vec<Row>,
    weights: Row,
    basis_weights: Vec<BigInt>,
    negative_adjugate: Vec<Vec<(usize, BigInt)>>,
    denominator: BigInt,
}

impl InterpolationPoint {
    fn numerators(&self, rhs: &[BigInt], needed: Option<&[bool]>) -> Vec<BigInt> {
        self.negative_adjugate
            .iter()
            .enumerate()
            .map(|(j, row)| {
                if needed.is_none_or(|needs| needs[j]) {
                    row.iter().map(|(i, a)| a * &rhs[*i]).sum()
                } else {
                    BigInt::zero()
                }
            })
            .collect()
    }
}

/// Accumulate the outer products of Lagrange coefficients and sample
/// responses with a common positive denominator. Reduce each output
/// coefficient only once, after all sampled responses have contributed.
struct InterpolationSum {
    rows: Vec<Vec<BigInt>>,
    denominator: BigInt,
}

impl InterpolationSum {
    fn add(&mut self, weights: &[BigInt], mut values: Vec<BigInt>, denominator: BigInt) {
        let common = self.denominator.lcm(&denominator);
        if common != self.denominator {
            let scale = &common / &self.denominator;
            for out in self.rows.iter_mut().flatten().filter(|v| !v.is_zero()) {
                *out *= &scale;
            }
        }
        if common != denominator {
            let scale = &common / denominator;
            for value in values.iter_mut().filter(|v| !v.is_zero()) {
                *value *= &scale;
            }
        }
        self.denominator = common;
        for (row, weight) in self.rows.iter_mut().zip(weights) {
            for (out, value) in row
                .iter_mut()
                .zip(&values)
                .filter(|(_, value)| !value.is_zero())
            {
                *out += weight * value;
            }
        }
    }

    fn finish(self) -> Vec<Row> {
        self.rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|v| {
                        if v.is_zero() {
                            Q::zero()
                        } else {
                            Q::new(v, self.denominator.clone())
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

impl PencilCache {
    fn mode(&mut self, first: &[Row], count: usize) -> &mut ModePoints {
        const MAX_MODES: usize = 8;
        const MAX_POINTS: usize = 80;
        // Different labels can stamp the same pencil, for example when a
        // driven branch's old conducting flag does not change its rows.
        // Group by the first point's coefficients and validate every hit.
        let mode = if let Some(pos) = self.0.iter().position(|m| {
            m.points.len() == count && same_coefficients(&m.first_coefficients, first)
        }) {
            self.0.remove(pos).unwrap()
        } else {
            while self.0.len() == MAX_MODES
                || count + self.0.iter().map(|m| m.points.len()).sum::<usize>() > MAX_POINTS
            {
                self.0.pop_front();
            }
            ModePoints {
                first_coefficients: first
                    .iter()
                    .map(|row| row[..first.len()].to_vec())
                    .collect(),
                points: (0..count).map(|_| None).collect(),
            }
        };
        self.0.push_back(mode);
        self.0.back_mut().unwrap()
    }
}

fn same_coefficients(stored: &[Row], matrix: &[Row]) -> bool {
    stored.len() == matrix.len()
        && stored
            .iter()
            .zip(matrix)
            .all(|(a, b)| a == &b[..matrix.len()])
}

impl ModePoints {
    fn point(&mut self, matrix: &[Row], k: usize, work: &mut Work) -> Option<&InterpolationPoint> {
        let n = matrix.len();
        let count = self.points.len();
        let slot = &mut self.points[k - 1];
        // Mode and interpolation index only select the slot. The exact
        // coefficient comparison also covers changes in differentiated rows.
        if slot
            .as_ref()
            .is_some_and(|p| same_coefficients(&p.coefficients, matrix))
        {
            return slot.as_ref();
        }
        work.determinants += 1;
        let determinant = departure::determinant(matrix.to_vec());
        if determinant.is_zero() {
            return None;
        }
        work.exact_solves += 1;
        let augmented = matrix
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let mut augmented = row[..n].to_vec();
                augmented.resize(2 * n, Q::zero());
                augmented[n + i] = -Q::one();
                augmented
            })
            .collect();
        let basis = crate::solver::right_limit::reduce(augmented, 2 * n);
        let weights = departure::basis(k, count);
        let (basis_weights, basis_denominator) = integer_coordinates(&weights);
        // The interpolated numerator uses det(A) * x. Cancel the
        // inverse's determinant here, once for the unchanged matrix.
        let adjugate: Row = basis
            .into_iter()
            .take(n)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .flat_map(|r| r.into_iter().skip(n).map(|v| v * &determinant))
            .collect();
        let (adjugate, adjugate_denominator) = integer_coordinates(&adjugate);
        let mut adjugate = adjugate.into_iter();
        let entry = InterpolationPoint {
            coefficients: matrix.iter().map(|row| row[..n].to_vec()).collect(),
            weights: weights.iter().map(|w| w * &determinant).collect(),
            basis_weights,
            negative_adjugate: (0..n)
                .map(|_| {
                    adjugate
                        .by_ref()
                        .take(n)
                        .enumerate()
                        .filter(|(_, v)| !v.is_zero())
                        .collect()
                })
                .collect(),
            denominator: adjugate_denominator * basis_denominator,
        };
        *slot = Some(entry);
        slot.as_ref()
    }
}

impl Pencil {
    fn build(
        ds: &[Device],
        n: usize,
        tones: &[Tone],
        origin: Option<&Root>,
        work: &mut Work,
    ) -> Option<Self> {
        Self::assemble(ds, n, tones, origin, work, None, None, &[])
    }

    fn assemble(
        ds: &[Device],
        n: usize,
        tones: &[Tone],
        origin: Option<&Root>,
        work: &mut Work,
        cache: Option<&mut PencilCache>,
        columns_needed: Option<&[bool]>,
        deltas: &[StartDelta],
    ) -> Option<Self> {
        let reduction = Reduction::build(ds, n);
        let differentiated = crate::solver::dependent::active(ds, Sample::step(1., 0.));
        if differentiated && reduction.rank() != 0 && !deltas.is_empty() {
            return None;
        }
        let count = 1 + ds.iter().filter(|d| d.storage().is_some()).count()
            - if differentiated { reduction.rank() } else { 0 };
        let excitations = 1 + 2 * tones.len();
        let mut det = vec![Q::zero(); count];
        let mut columns: Vec<_> = (0..excitations)
            .map(|_| InterpolationSum {
                rows: vec![vec![BigInt::zero(); n]; count],
                denominator: BigInt::one(),
            })
            .collect();
        let mut cache = cache.filter(|_| n <= 64);
        let mut cached_mode = None;
        for k in 1..=count {
            let sample = Sample::step(k as f64, 0.);
            work.pencil_assemblies += 1;
            let mut matrix = rows_from(ds, n, sample, origin);
            for delta in deltas {
                let d = &ds[delta.index];
                let storage = d.storage()?;
                let scale = match storage.variable {
                    Variable::Current => -q(storage.scale),
                    Variable::Voltage => q(sample.h) / q(2.),
                };
                let shift = storage.exact_history(sample, delta.state.clone())
                    - storage.exact_history(sample, Q::zero());
                matrix[d.branch()][n] -= shift + scale * &delta.slope;
            }
            if crate::solver::has_transformer(ds) {
                crate::solver::transformer::fix_pencil_gauges(ds, &mut matrix);
            }
            for d in ds {
                if d.storage().is_some_and(|s| s.variable == Variable::Current) {
                    for c in &mut matrix[d.branch()] {
                        *c *= q(k as f64);
                    }
                }
                if matches!(d.kind, Kind::Sine(..)) {
                    matrix[d.branch()][n] = Q::zero();
                }
            }
            if differentiated {
                reduction.forcing(ds, &mut matrix, |_| Q::zero(), -1.);
            }
            if k == 1 {
                cached_mode = cache.take().map(|cache| cache.mode(&matrix, count));
            }
            let point = cached_mode
                .as_deref_mut()
                .and_then(|mode| mode.point(&matrix, k, work));
            let weights;
            let weights = if let Some(point) = point {
                &point.weights
            } else {
                work.determinants += 1;
                let mut determinant = departure::determinant(matrix.clone());
                if determinant.is_zero() {
                    rectifiers::constrain_circulations(ds, &mut matrix);
                    work.determinants += 1;
                    determinant = departure::determinant(matrix.clone());
                    if determinant.is_zero() {
                        let mut normalized = matrix.clone();
                        // Complete the determinant in the same minimum-norm
                        // voltage gauge as the solve of the original rows.
                        crate::solver::transformer::fix_pencil_gauges(ds, &mut normalized);
                        if normalized == matrix {
                            return None;
                        }
                        work.determinants += 1;
                        determinant = departure::determinant(normalized);
                        if determinant.is_zero() {
                            return None;
                        }
                    }
                }
                weights = departure::basis(k, count)
                    .into_iter()
                    .map(|v| v * &determinant)
                    .collect::<Row>();
                &weights
            };
            for (out, w) in det.iter_mut().zip(weights) {
                *out += w;
            }
            for (j, column) in columns.iter_mut().enumerate() {
                if j > 0 {
                    for r in &mut matrix {
                        r[n] = Q::zero();
                    }
                    let f = tones[(j - 1) / 2].f;
                    let sine = j % 2 == 1;
                    for d in ds {
                        if let Kind::Sine(a, w, b) = d.kind
                            && w == f
                        {
                            matrix[d.branch()][n] = -q(if sine { a } else { b });
                        }
                    }
                    if differentiated && (!sine || phased(ds)) {
                        reduction.forcing(
                            ds,
                            &mut matrix,
                            |i| match ds[i].kind {
                                Kind::Sine(a, w, b) if w == f => {
                                    q(if sine { -b } else { a }) * q(TAU * f)
                                }
                                _ => Q::zero(),
                            },
                            -1.,
                        );
                    }
                }
                if matrix.iter().all(|r| r[n].is_zero()) {
                    continue;
                }
                if let Some(point) = point {
                    let rhs: Row = matrix.iter().map(|r| r[n].clone()).collect();
                    let (rhs, denominator) = integer_coordinates(&rhs);
                    column.add(
                        &point.basis_weights,
                        point.numerators(&rhs, columns_needed),
                        &point.denominator * denominator,
                    );
                } else {
                    work.exact_solves += 1;
                    let (values, value_denominator) = integer_coordinates(&solve(matrix.clone())?);
                    let (weights, weight_denominator) = integer_coordinates(weights);
                    column.add(&weights, values, value_denominator * weight_denominator);
                }
            }
        }
        let mut columns: Vec<_> = columns.into_iter().map(InterpolationSum::finish).collect();
        let rank = det.iter().position(|v| !v.is_zero())?;
        let common = (0..rank)
            .take_while(|&k| columns.iter().all(|c| c[k].iter().all(Zero::is_zero)))
            .count();
        let sign = det[rank].signum();
        det.drain(..common);
        for c in &mut det {
            *c *= &sign;
        }
        for column in &mut columns {
            column.drain(..common);
            for c in column.iter_mut().flatten() {
                *c *= &sign;
            }
        }
        Some(Self { det, columns })
    }

    fn form(&self, f: impl Fn(&Row) -> Q) -> Form {
        self.columns
            .iter()
            .map(|column| {
                let mut p = column.iter().map(&f).collect();
                trim(&mut p);
                p
            })
            .collect()
    }

    fn margins(&self, ds: &[Device]) -> Option<(Vec<(usize, Form)>, Vec<tie_cut::Cut>)> {
        let groups = crate::solver::rectifiers::groups(ds);
        let mut forms: Vec<_> = ds
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some())
            .map(|(i, _)| {
                (
                    i,
                    self.form(|r| {
                        let row = crate::solver::rectifiers::exit_row(ds, &groups, i, r.len());
                        crate::solver::right_limit::dot(&row, r)
                    }),
                )
            })
            .collect();
        let cuts = tie_cut::positive_step_cuts(ds, |i| {
            forms
                .iter()
                .any(|(j, m)| *j == i && m.iter().all(Vec::is_empty))
        })?;
        forms.extend(
            cuts.iter()
                .map(|cut| (cut.branch, self.form(|r| cut.gradient(|i| &r[i])))),
        );
        Some((forms, cuts))
    }

    /// Remove the positive common denominator only when the complete
    /// margin is independent of the trial length apart from its phases.
    fn shape(&self, form: &Form) -> Option<Form> {
        let k = self.det.iter().position(|x| !x.is_zero())?;
        form.iter()
            .map(|p| {
                let c = p.get(k).cloned().unwrap_or_default() / &self.det[k];
                (0..self.det.len().max(p.len()))
                    .all(|i| {
                        p.get(i).cloned().unwrap_or_default()
                            == &c * self.det.get(i).cloned().unwrap_or_default()
                    })
                    .then(|| if c.is_zero() { vec![] } else { vec![c] })
            })
            .collect()
    }
}

// A singular zero-length pencil must reproduce the accepted source
// stamp exactly. Each branch must agree with the shared reference.
fn stamped_clock(ds: &[Device], f: f64, time: f64) -> Option<(Q, Q)> {
    let angle = TAU * time * f;
    let rotated = phased(ds);
    let mut pair = rotated.then(|| (q(angle.sin()), q(angle.cos())));
    for d in ds {
        if let Kind::Sine(a, w, b) = d.kind
            && w == f
        {
            let (v, c) = crate::solver::sine_pair(a, f, b, time);
            let stamp = (q(v), q(c));
            if rotated {
                let (s, c) = pair.as_ref()?;
                if stamp != project_sine(a, b, s, c) {
                    return None;
                }
            } else if a != 0. {
                let candidate = (stamp.0 / q(a), stamp.1 / q(a));
                if pair.as_ref().is_some_and(|p| *p != candidate) {
                    return None;
                }
                pair = Some(candidate);
            }
        }
    }
    pair
}

struct Trial {
    start: Q,
    tones: Vec<Tone>,
    stamp: bool,
}

impl Trial {
    fn new(
        ds: &[Device],
        start: f64,
        origin: Option<&Root>,
        frequencies: Vec<f64>,
    ) -> Option<Self> {
        let tones = frequencies
            .into_iter()
            .map(|f| {
                let origin = match origin {
                    Some(root) => Some(root.clock(f, ds, false)?),
                    None => None,
                };
                Some(Tone { f, origin })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            start: q(start),
            tones,
            stamp: false,
        })
    }
    fn box_at(&self, l: &Q, r: &Q, bits: usize) -> Vec<Bounds> {
        let mut b = vec![(Q::one(), Q::one())];
        let mid = (l + r) / q(2.);
        for tone in &self.tones {
            let radius = tone
                .origin
                .as_ref()
                .map_or_else(Q::one, |(s, c)| s.abs() + c.abs());
            let rate = if self.stamp {
                q(TAU * tone.f).abs() / q(2.)
            } else {
                q(3.5) * q(tone.f.abs())
            };
            let spread = (r - l) * rate * radius;
            for (lo, hi) in tone.components(&self.start, &mid, bits, self.stamp) {
                b.push((lo - &spread, hi + &spread));
            }
        }
        b
    }
    fn sign(&self, form: &Form, h: &Q) -> Option<std::cmp::Ordering> {
        for bits in [96, 192, 384] {
            let range = evaluate(form, h, h, &self.box_at(h, h, bits));
            if range.0.is_positive() || range.0 == range.1 {
                return Some(range.0.cmp(&Q::zero()));
            }
            if range.1.is_negative() {
                return Some(std::cmp::Ordering::Less);
            }
        }
        None
    }

    // Independent phase boxes cannot round a second sine to exact zero at
    // a common quadrature. Test the rational clock candidate in every
    // excitation, then require the complete exit equality.
    fn quadrature_root(&self, form: &Form, estimate: &Q, end: &Q) -> Option<Q> {
        let turns = |tone: &Tone, h: &Q| {
            let time = if tone.origin.is_some() {
                h.clone()
            } else {
                &self.start + h
            };
            time * q(tone.f) * q(4.)
        };
        let tone = self.tones.first()?;
        let quarter = turns(tone, estimate).round();
        let mut h = quarter / (q(tone.f) * q(4.));
        if tone.origin.is_none() {
            h -= &self.start;
        }
        if !h.is_positive()
            || &h > end
            || self.tones.iter().any(|tone| !turns(tone, &h).is_integer())
        {
            return None;
        }
        let range = evaluate(form, &h, &h, &self.box_at(&h, &h, 96));
        (range.0.is_zero() && range.1.is_zero()).then_some(h)
    }

    fn exit(&self, form: &Form, end: &Q, domain: &[Bounds]) -> Option<bool> {
        let z = Q::zero();
        if form.iter().all(Vec::is_empty) || evaluate(form, &z, end, domain).0.is_positive() {
            return Some(false);
        }
        if self.sign(form, &z)?.is_lt() {
            return None;
        }
        // One connected negative arc in each period. From an admissible
        // start to a strictly negative witness within one turn there is
        // exactly one downward zero even if the derivative changes sign.
        if self.tones.len() == 1
            && q(self.tones[0].f.abs()) * end <= Q::one()
            && form.iter().all(|p| p.len() <= 1)
            && self.sign(form, end)?.is_lt()
        {
            return Some(true);
        }
        let rate = self.rate(form, &z, end, domain, false);
        if !rate.0.is_negative() {
            return Some(false);
        }
        // A diode leaving conduction can start the blocking interval with
        // zero voltage and zero first derivative. Convexity then bounds the
        // first derivative from below by its value at the departure.
        if !self.rate(form, &z, end, domain, true).0.is_negative()
            && !self
                .rate(form, &z, &z, &self.box_at(&z, &z, 160), false)
                .0
                .is_negative()
        {
            return Some(false);
        }
        if !rate.1.is_negative() {
            return None;
        }
        Some(!self.sign(form, end)?.is_gt())
    }
    fn keeps_between(&self, form: &Form, first: &Q, end: &Q, depth: u8, strict: bool) -> bool {
        let domain = self.box_at(first, end, 96);
        let admits = |x: &Q| x.is_positive() || (!strict && x.is_zero());
        if admits(&evaluate(form, first, end, &domain).0) {
            return true;
        }
        let admissible = |h| {
            self.sign(form, h)
                .is_some_and(|sign| sign.is_gt() || (!strict && sign.is_eq()))
        };
        if !admissible(first) || !admissible(end) {
            return false;
        }
        let rate = self.rate(form, first, end, &domain, false);
        let curvature = self.rate(form, first, end, &domain, true);
        if !rate.0.is_negative()
            || !rate.1.is_positive()
            || !curvature.1.is_positive()
            || (!curvature.0.is_negative()
                && !self
                    .rate(form, first, first, &self.box_at(first, first, 160), false)
                    .0
                    .is_negative())
        {
            return true;
        }
        let left = evaluate(form, first, first, &self.box_at(first, first, 160)).0;
        let right = evaluate(form, end, end, &self.box_at(end, end, 160)).0;
        let width = end - first;
        if admits(&(left.min(right) - curvature.1.max(Q::zero()) * &width * &width / q(8.))) {
            return true;
        }
        // Each child still describes partial steps from the original
        // history, not a re-integration from its own lower bound.
        let middle = (first + end) / q(2.);
        depth > 0
            && self.keeps_between(form, first, &middle, depth - 1, strict)
            && self.keeps_between(form, &middle, end, depth - 1, strict)
    }

    fn descending_contact(&self, form: &Form, end: &Q) -> bool {
        self.sign(form, end).is_some_and(|sign| sign.is_eq())
            && self
                .rate(form, end, end, &self.box_at(end, end, 96), false)
                .1
                .is_negative()
    }

    // Find the first cell containing a transverse exit, with every
    // earlier cell admissible under the same partial-step equations.
    fn first_exit_cell(
        &self,
        forms: &[Form],
        end: &Q,
        include_terminal_contact: bool,
        work: &mut Work,
    ) -> Option<Option<Bounds>> {
        let mut pending = vec![(Q::zero(), end.clone(), 0)];
        while let Some((lo, hi, depth)) = pending.pop() {
            let domain = self.box_at(&lo, &hi, 96);
            let mut exit = false;
            let ordered = forms.iter().all(|m| {
                if self.keeps_between(m, &lo, &hi, 0, false) {
                    return true;
                }
                let crossing = self.sign(m, &lo).is_some_and(|s| !s.is_lt())
                    && self.sign(m, &hi).is_some_and(|s| s.is_lt())
                    && self.rate(m, &lo, &hi, &domain, false).1.is_negative();
                exit |= crossing;
                crossing
            });
            if ordered {
                if exit {
                    return Some(Some((lo, hi)));
                }
                // The closed prefix is admissible, but a descending equality
                // at the terminal clock needs a new mode at its right limit.
                if include_terminal_contact
                    && &hi == end
                    && forms.iter().any(|m| self.descending_contact(m, end))
                {
                    return Some(Some((hi.clone(), hi)));
                }
                continue;
            }
            if depth == 20 {
                return None;
            }
            work.interval_subdivisions += 1;
            let mid = (&lo + &hi) / q(2.);
            pending.push((mid.clone(), hi, depth + 1));
            pending.push((lo, mid, depth + 1));
        }
        Some(None)
    }

    // Differentiate each polynomial times its oscillation at the same trial
    // time. Keep 2*pi enclosed tightly enough to resolve cancellation at a
    // tangent contact. The bounds below are consecutive 30-place decimals.
    fn rate(&self, form: &Form, l: &Q, r: &Q, domain: &[Bounds], second: bool) -> Bounds {
        if let [a, b] = self.tones.as_slice()
            && a.origin.is_some() == b.origin.is_some()
            && !self.stamp
            && form.iter().all(|p| p.len() <= 1)
        {
            // Keep the correlated phase difference when two source terms
            // almost cancel. Apply the derivative to their exact frequency
            // coefficients before bounding the sum and the difference.
            let coefficient = |j: usize| form[j].first().cloned().unwrap_or_default();
            let rate_coefficients = |tone: &Tone, f: &Q, j: usize| {
                let (mut s, mut c) = (coefficient(j), coefficient(j + 1));
                if let Some((sin, cos)) = &tone.origin {
                    (s, c) = (&s * cos - &c * sin, &s * sin + &c * cos);
                }
                if second {
                    (-s * f * f, -c * f * f)
                } else {
                    (-c * f, s * f)
                }
            };
            let (f, g) = (q(a.f), q(b.f));
            let (sa, ca) = rate_coefficients(a, &f, 1);
            let (sb, cb) = rate_coefficients(b, &g, 3);
            let start = if a.origin.is_some() {
                Q::zero()
            } else {
                self.start.clone()
            };
            let quadratures = |frequency: &Q| {
                let phase = (&start + (l + r) / q(2.)) * frequency;
                let spread = (r - l) * q(3.5) * frequency.abs();
                [phase.clone(), phase + q(0.25)].map(|t| {
                    let (lo, hi) = sin_range(&t, 96);
                    (lo - &spread, hi + &spread)
                })
            };
            let [s, c] = quadratures(&f);
            let [mean_s, mean_c] = quadratures(&((&f + &g) / q(2.)));
            let [difference, _] = quadratures(&((&g - &f) / q(2.)));
            let scale = |v: Q, bounds| product((v.clone(), v), bounds);
            let common = add(scale(sa + &sb, s), scale(ca + &cb, c));
            let beat = add(scale(q(2.) * sb, mean_c), scale(-q(2.) * cb, mean_s));
            let omega = tau_bounds();
            let multiplier = if second {
                product(omega.clone(), omega)
            } else {
                omega
            };
            return product(add(common, product(difference, beat)), multiplier);
        }
        let dp = |p: &Row| bounds(&derivative(p), l, r);
        let ddp = |p: &Row| bounds(&derivative(&derivative(p)), l, r);
        let mut out = if second { ddp(&form[0]) } else { dp(&form[0]) };
        for (i, t) in self.tones.iter().enumerate() {
            let omega = self.angular_rate(t);
            let s = 2 * i + 1;
            for (k, rot, sgn) in [(s, s + 1, 1.), (s + 1, s, -1.)] {
                let p = &form[k];
                let v = bounds(p, l, r);
                let deriv = if second { ddp(p) } else { dp(p) };
                out = add(out, product(deriv, domain[k].clone()));
                let cross = if second {
                    product((q(2.), q(2.)), dp(p))
                } else {
                    v.clone()
                };
                out = add(
                    out,
                    product(
                        product(product((q(sgn), q(sgn)), omega.clone()), cross),
                        domain[rot].clone(),
                    ),
                );
                if second {
                    let term = product(
                        product(product(omega.clone(), omega.clone()), v),
                        domain[k].clone(),
                    );
                    out = add(out, (-term.1, -term.0));
                }
            }
        }
        out
    }

    fn angular_rate(&self, tone: &Tone) -> Bounds {
        let f = q(tone.f);
        if self.stamp {
            let w = q(TAU * tone.f);
            (w.clone(), w)
        } else {
            product(tau_bounds(), (f.clone(), f))
        }
    }

    // Integrate the first provably positive derivative from the tied start.
    // All lower derivatives use the same exact phase and stamped angular rate.
    fn leaves_tie(&self, form: &Form, end: &Q) -> bool {
        let zero = Q::zero();
        let initial = self.box_at(&zero, &zero, 160);
        let domain = self.box_at(&zero, end, 160);
        let mut differentiated = form.clone();
        // Each real trigonometric polynomial contributes a pair of Jordan
        // chains, with length given by its polynomial degree plus one.
        let order = form[0].len()
            + form[1..]
                .chunks_exact(2)
                .map(|pair| 2 * pair[0].len().max(pair[1].len()))
                .sum::<usize>();
        for _ in 0..order {
            let (lo, hi) = evaluate(&differentiated, &zero, &zero, &initial);
            if lo.is_positive() {
                return evaluate(&differentiated, &zero, end, &domain)
                    .0
                    .is_positive();
            }
            if !lo.is_zero() || !hi.is_zero() {
                return false;
            }
            let mut next: Form = differentiated.iter().map(derivative).collect();
            for (i, tone) in self.tones.iter().enumerate() {
                let sine = 2 * i + 1;
                let cosine = sine + 1;
                let w = q(TAU * tone.f);
                for (to, from, rate) in [(sine, cosine, -&w), (cosine, sine, w)] {
                    let terms = &differentiated[from];
                    if next[to].len() < terms.len() {
                        next[to].resize(terms.len(), Q::zero());
                    }
                    for (a, b) in next[to].iter_mut().zip(terms) {
                        *a += &rate * b;
                    }
                }
            }
            differentiated = next;
        }
        false
    }

    fn keeps_with_tied_start(
        &self,
        form: &Form,
        end: &Q,
        ordinary: &Trial,
        nominal: &Form,
    ) -> bool {
        // Verify an ordinary suffix and prove the earlier part from the
        // formally matched start. Always keep the same partial-step history.
        let zero = Q::zero();
        let mut upper = end / q(2.);
        for _ in 0..20 {
            if (self.leaves_tie(form, &upper) || self.keeps_between(form, &zero, &upper, 0, true))
                && self.keeps_between(form, &upper, end, 4, true)
                && ordinary.keeps_between(nominal, &upper, end, 4, true)
            {
                return true;
            }
            upper /= q(2.);
        }
        false
    }

    fn quadrature_start(&self, ds: &[Device], time: f64) -> Option<Self> {
        let mut tones = Vec::new();
        for tone in &self.tones {
            let turns = &self.start * q(tone.f);
            if !(&turns * q(4.)).is_integer() {
                return None;
            }
            let (sine, _) = sin_range(&turns, 96);
            let (cosine, _) = sin_range(&(turns + q(0.25)), 96);
            for d in ds {
                if let Kind::Sine(a, f, b) = d.kind
                    && f == tone.f
                {
                    let (v, c) = crate::solver::sine_pair(a, f, b, time);
                    if (q(v), q(c)) != project_sine(a, b, &sine, &cosine) {
                        return None;
                    }
                }
            }
            tones.push(Tone {
                f: tone.f,
                origin: Some((sine, cosine)),
            });
        }
        Some(Self {
            start: self.start.clone(),
            tones,
            stamp: true,
        })
    }
}

fn evaluate(form: &Form, l: &Q, r: &Q, domain: &[Bounds]) -> Bounds {
    form.iter()
        .zip(domain)
        .fold((Q::zero(), Q::zero()), |sum, (p, b)| {
            add(sum, product(bounds(p, l, r), b.clone()))
        })
}

/// The incoming history for a witness bracket whose lower endpoint was kept.
/// Its floating-point witness signs must be certified before an attribution.
pub(in crate::solver) struct WitnessBracket<'a> {
    pub(in crate::solver) start: f64,
    pub(in crate::solver) lo: f64,
    pub(in crate::solver) hi: f64,
    pub(in crate::solver) departure: Vec<Device<'a>>,
}

impl WitnessBracket<'_> {
    fn certifies(&self, ds: &[Device], n: usize, branch: usize, work: &mut Work) -> Option<()> {
        let trial = Trial::new(&self.departure, self.start, None, super::frequencies(ds))?;
        let model = Pencil::build(&self.departure, n, &trial.tones, None, work)?;
        let (lo, hi) = (q(self.lo) - q(self.start), q(self.hi) - q(self.start));
        if !lo.is_positive() || !bounds(&model.det, &lo, &hi).0.is_positive() {
            return None;
        }
        let (margins, cuts) = model.margins(&self.departure)?;
        let physical = margins.len() - cuts.len();
        let domain = trial.box_at(&lo, &hi, 160);
        margins
            .iter()
            .enumerate()
            .all(|(i, (index, form))| {
                if i < physical && *index == branch {
                    trial.sign(form, &lo).is_some_and(|s| s.is_gt())
                        && trial.sign(form, &hi).is_some_and(|s| s.is_lt())
                        && trial.rate(form, &lo, &hi, &domain, false).1.is_negative()
                } else {
                    trial.keeps_between(form, &lo, &hi, 0, false)
                }
            })
            .then_some(())
    }
}

fn abs_max((lo, hi): Bounds) -> Q {
    lo.abs().max(hi.abs())
}

fn attributes_prefix(
    trial: &Trial,
    model: &Pencil,
    margins: &[(usize, Form)],
    physical: usize,
    branches: &[usize],
    width: &Q,
    right: &Q,
    end: &Q,
) -> bool {
    let zero = Q::zero();
    let domain = trial.box_at(&zero, right, 160);
    let det = bounds(&model.det, &zero, right).0;
    if !det.is_positive() {
        return false;
    }
    let det_rate = abs_max(bounds(&derivative(&model.det), &zero, right));
    let mut attributed = false;
    for (i, (index, form)) in margins.iter().enumerate() {
        if trial.keeps_between(form, &zero, end, 0, false) {
            continue;
        }
        if i >= physical || !branches.contains(index) {
            return false;
        }
        let initial = evaluate(form, &zero, &zero, &trial.box_at(&zero, &zero, 160));
        let rate = trial.rate(form, &zero, right, &domain, false);
        if initial.1.is_positive()
            || (rate.0.is_negative()
                && trial
                    .rate(form, &zero, right, &domain, true)
                    .0
                    .is_negative())
            || !trial.keeps_between(form, right, end, 0, true)
        {
            return false;
        }
        // Bound the derivative in the physical margin's units by the
        // quotient rule. The bracket has a positive right witness, so the
        // mean value bound also applies to any negative value in its prefix.
        // Require the bound even with zero allowance for state rounding.
        let numerator = abs_max(evaluate(form, &zero, right, &domain));
        let slope = abs_max(rate) / &det + numerator * &det_rate / (&det * &det);
        if abs_max(initial) / &det > slope * width {
            return false;
        }
        attributed = true;
    }
    attributed
}

fn exact_restart_slope_delta(
    ds: &[Device],
    n: usize,
    time: f64,
    origin: &Root,
) -> Option<Vec<StartDelta>> {
    use crate::solver::right_limit::{Candidate, candidate_at};
    let mut system = crate::solver::System::new(n);
    let Candidate::Valid { derivatives, .. } = candidate_at(
        ds,
        &mut system,
        Sample::step(time, time),
        false,
        Some(origin),
    ) else {
        return None;
    };
    let values = derivatives.first()?;
    let mut delta = Vec::new();
    for (i, d) in ds.iter().enumerate() {
        let Some(storage) = d.storage() else {
            continue;
        };
        let rounded = storage.slope?;
        if d.winding_history.is_some() || storage.state != float(&origin.storage(d)?) {
            return None;
        }
        let conjugate = match storage.variable {
            Variable::Voltage => values[d.branch()].clone(),
            Variable::Current => voltage(d, values),
        };
        let exact = conjugate / q(storage.scale);
        if float(&exact) != rounded {
            return None;
        }
        if exact != q(rounded) {
            delta.push(StartDelta {
                index: i,
                state: Q::zero(),
                slope: exact - q(rounded),
            });
        }
    }
    Some(delta)
}

fn covers_start_rounding(
    nominal: &Trial,
    a: &Form,
    reference: &Trial,
    b: &Form,
    certified_left: bool,
) -> bool {
    let zero = Q::zero();
    let x = nominal.box_at(&zero, &zero, 160);
    let y = reference.box_at(&zero, &zero, 160);
    let coefficient = |p: &Row| p.first().cloned().unwrap_or_default();
    let bound: Q = a
        .iter()
        .zip(b)
        .zip(x.iter().zip(&y))
        .map(|((a, b), (x, y))| {
            let (a, b) = (coefficient(a), coefficient(b));
            let input_error = (&x.0 - &y.1).abs().max((&x.1 - &y.0).abs());
            a.abs() * input_error + (a - b).abs() * abs_max(y.clone())
        })
        .sum();
    // Prove the tie, or a positive margin recovered from a certified
    // accepted left solve. The same numerator error propagates through
    // the positive determinant at positive lengths.
    let (lo, hi) = evaluate(b, &zero, &zero, &y);
    (lo.is_zero() && hi.is_zero() || certified_left && lo.is_positive())
        && abs_max(evaluate(a, &zero, &zero, &x)) <= bound
}

fn clears_rounded_restart(
    ds: &[Device],
    n: usize,
    start: f64,
    end: &Q,
    origin: &Root,
    trial: &Trial,
    margins: &[(usize, Form)],
    physical: usize,
    work: &mut Work,
) -> Option<bool> {
    let zero = Q::zero();
    let tied = |form| trial.sign(form, &zero).is_some_and(|s| s.is_eq());
    let mut uncertain = Vec::new();
    for (i, (branch, margin)) in margins.iter().enumerate() {
        if trial.keeps_between(margin, &zero, end, 0, false) {
            continue;
        }
        if i >= physical || !origin.branches.contains(branch) || !tied(margin) {
            return Some(false);
        }
        uncertain.push(i);
    }
    if uncertain.is_empty() {
        return Some(false);
    }
    let delta = exact_restart_slope_delta(ds, n, start, origin)?;
    // Compare the nominal transfer with the exact rounded-to-binary64
    // restart, using the same exact storage and shared source coordinates.
    // The RHS changes by the slope rounding in its own constitutive row,
    // and the source rotates by the exact angular stamp of that row.
    let mut reference = Trial::new(ds, start, Some(origin), super::frequencies(ds))?;
    reference.stamp = true;
    let model = Pencil::assemble(
        ds,
        n,
        &reference.tones,
        Some(origin),
        work,
        None,
        None,
        &delta,
    )?;
    if !bounds(&model.det, &zero, end).0.is_positive() {
        return Some(false);
    }
    let (corrected, cuts) = model.margins(ds)?;
    if corrected.len() != margins.len() || physical != corrected.len() - cuts.len() {
        return Some(false);
    }
    for (i, ((branch, nominal), (other, exact))) in margins.iter().zip(&corrected).enumerate() {
        if branch != other {
            return Some(false);
        }
        let clear = if uncertain.contains(&i) {
            // The same tie anchors the two histories. The difference of
            // these transfers is the propagated rounding error on the
            // prefix; after it even the nominal history must be positive.
            covers_start_rounding(trial, nominal, &reference, exact, false)
                && reference.keeps_with_tied_start(exact, end, trial, nominal)
        } else {
            reference.keeps_between(exact, &zero, end, 3, false)
        };
        if !clear {
            return Some(false);
        }
    }
    Some(true)
}

fn clears_rounded_grid(
    ds: &[Device],
    n: usize,
    start: f64,
    end: &Q,
    labels: &[bool],
    accepted: Option<&AcceptedRows<'_>>,
    trial: &Trial,
    margins: &[(usize, Form)],
    work: &mut Work,
    cache: Option<&mut PencilCache>,
) -> Option<bool> {
    let zero = Q::zero();
    let recovered = if let Some(accepted) = accepted {
        let mut system = crate::solver::System::new(n);
        let crate::solver::right_limit::Candidate::Valid { derivatives, .. } =
            crate::solver::right_limit::candidate_at(
                &accepted.devices,
                &mut system,
                Sample::step(start, accepted.start),
                false,
                None,
            )
        else {
            return Some(false);
        };
        let values = derivatives.first()?;
        ds.iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let s = d.storage()?;
                let value = match s.variable {
                    Variable::Voltage => {
                        voltage(d, values) - q(d.series_resistance) * &values[d.branch()]
                    }
                    Variable::Current => values[d.branch()].clone(),
                };
                Some((i, value))
            })
            .collect()
    } else {
        let mut locked = ds.to_vec();
        for (d, &on) in locked.iter_mut().zip(labels) {
            d.conducting = on;
        }
        Reduction::build(&locked, n).source_locked_coordinates(|j| {
            locked[j].ideal_voltage(Sample::step(start, start)).map(q)
        })?
    };
    let mut delta = Vec::new();
    for (i, exact) in recovered {
        let d = &ds[i];
        let storage = d.storage()?;
        if storage.slope.is_some() || d.winding_history.is_some() {
            return Some(false);
        }
        // The accepted positive-step mode imposes this ideal-voltage
        // coordinate independently of the incoming charge. Its discrepancy
        // includes rounding in the row solve and in the companion update.
        delta.push(StartDelta {
            index: i,
            state: exact - q(storage.state),
            slope: Q::zero(),
        });
    }
    if delta.is_empty() {
        return Some(false);
    }
    let mut tones = Vec::new();
    for tone in &trial.tones {
        let Some(pair) = stamped_clock(ds, tone.f, start) else {
            return Some(false);
        };
        tones.push(Tone {
            f: tone.f,
            origin: Some(pair),
        });
    }
    let reference = Trial {
        start: trial.start.clone(),
        tones,
        stamp: true,
    };
    let model = Pencil::assemble(ds, n, &reference.tones, None, work, cache, None, &delta)?;
    let rank = model.det.iter().position(|c| !c.is_zero())?;
    if !bounds(&model.det[rank..], &zero, end).0.is_positive() {
        return Some(false);
    }
    let (exact, _) = model.margins(ds)?;
    if exact.len() != margins.len() {
        return Some(false);
    }
    Some(margins.iter().zip(&exact).all(|((i, a), (j, b))| {
        i == j
            && ((trial.keeps_between(a, &zero, end, 0, false)
                && reference.keeps_between(b, &zero, end, 0, false))
                || (covers_start_rounding(trial, a, &reference, b, accepted.is_some())
                    && reference.keeps_with_tied_start(b, end, trial, a)))
    }))
}

fn project(form: &Form, exit: &Form, pivot: usize) -> Form {
    form.iter()
        .enumerate()
        .map(|(k, p)| {
            let mut out = convolution(p, &exit[pivot]);
            let minus = convolution(&form[pivot], &exit[k]);
            out.resize(out.len().max(minus.len()), Q::zero());
            for (v, m) in out.iter_mut().zip(minus) {
                *v -= m;
            }
            trim(&mut out);
            out
        })
        .collect()
}

pub(in crate::solver) fn keeps_multitone_interval(
    ds: &[Device],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    work: &mut Work,
) -> bool {
    certify_driven_interval(
        ds, n, start, end, origin, None, None, None, false, work, None,
    ) == Some(DrivenInterval::Clear)
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::solver) enum DrivenInterval {
    Clear,
    AtClock,
    ExitBefore {
        lower: f64,
        upper: f64,
        witness: f64,
    },
}

pub(in crate::solver) fn certify_driven_interval(
    ds: &[Device],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    witness_bracket: Option<&WitnessBracket<'_>>,
    grid_start: Option<&[bool]>,
    accepted: Option<&AcceptedRows<'_>>,
    clock_departure: bool,
    work: &mut Work,
    mut cache: Option<&mut PencilCache>,
) -> Option<DrivenInterval> {
    work.timed(|w| {
        let mut trial = Trial::new(ds, start, origin, super::frequencies(ds))?;
        let model = Pencil::assemble(
            ds,
            n,
            &trial.tones,
            origin,
            w,
            cache.as_deref_mut(),
            None,
            &[],
        )?;
        let event_time = origin
            .and_then(|r| r.relative_start.map(|t| q(t) + &r.elapsed))
            .unwrap_or_else(|| q(start));
        let h = q(end) - &event_time;
        if !h.is_positive() {
            return None;
        }
        let z = Q::zero();
        let rank = model.det.iter().position(|c| !c.is_zero())?;
        if !bounds(&model.det[rank..], &z, &h).0.is_positive() {
            return None;
        }
        if rank > 0
            && origin.is_none()
            && let [tone] = trial.tones.as_mut_slice()
        {
            // Match the single-frequency exact pencil's accepted binary64
            // source in a singular zero-width companion model.
            tone.origin = Some(stamped_clock(ds, tone.f, start)?);
        }
        let (margins, cuts) = model.margins(ds)?;
        let physical = margins.len() - cuts.len();
        let event = if let Some(root) = origin {
            Some((root.lo, root.hi, root.branches.clone()))
        } else {
            witness_bracket.map(|bracket| {
                let changed = ds
                    .iter()
                    .zip(&bracket.departure)
                    .enumerate()
                    .filter(|(_, (right, left))| right.conducting != left.conducting)
                    .map(|(i, _)| i)
                    .collect();
                (bracket.lo, bracket.hi, changed)
            })
        };
        if let Some((lo, hi, branches)) = event
            && !branches.is_empty()
            && lo <= start
            && start <= hi
            && hi < end
        {
            let (lo, hi) = (q(lo), q(hi));
            let width = &hi - &lo;
            if lo <= event_time
                && event_time < hi
                && width <= q(crate::solver::ROOT_TIME_TOLERANCE)
                && attributes_prefix(
                    &trial,
                    &model,
                    &margins,
                    physical,
                    &branches,
                    &width,
                    &(&hi - &event_time),
                    &h,
                )
                && (origin.is_some()
                    || (branches.len() == 1
                        && witness_bracket.is_some_and(|bracket| {
                            bracket.certifies(ds, n, branches[0], w).is_some()
                        })))
            {
                w.interval_event_attributions += 1;
                return Some(DrivenInterval::Clear);
            }
        }
        let forms: Vec<_> = margins
            .iter()
            .map(|(_, m)| model.shape(m).unwrap_or_else(|| m.clone()))
            .collect();
        let initial = trial.box_at(&z, &z, 96);
        // A strict violation at the starting end cannot yield a first exit
        // bracket by subdividing the nominal interval.
        let negative = forms
            .iter()
            .any(|m| evaluate(m, &z, &z, &initial).1.is_negative());
        if clock_departure && origin.is_none() {
            // A zero of a length-independent phase surface can round to
            // the left clock. Prove its signed bracket and every other
            // margin up to the proposed upper witness.
            if let Some(left) = super::root_certificate::clock_departure_left(start, end) {
                let before = q(left) - &event_time;
                let domain = trial.box_at(&before, &h, 96);
                let mut crossing: Option<Form> = None;
                if margins.iter().all(|(_, form)| {
                    if trial.keeps_between(form, &z, &h, 0, false) {
                        return true;
                    }
                    let Some(shape) = model.shape(form) else {
                        return false;
                    };
                    if let Some(other) = &crossing {
                        let factor = |f: &Form| {
                            f.iter()
                                .map(|p| p.first().cloned().unwrap_or_default())
                                .collect::<Row>()
                        };
                        let (a, b) = (factor(other), factor(&shape));
                        let k = a.iter().position(|x| !x.is_zero()).unwrap();
                        return b[k].signum() == a[k].signum()
                            && a.iter().zip(&b).all(|(x, y)| x * &b[k] == y * &a[k]);
                    }
                    if trial.sign(&shape, &before).is_some_and(|s| s.is_gt())
                        && trial.sign(&shape, &h).is_some_and(|s| s.is_lt())
                        && trial
                            .rate(&shape, &before, &h, &domain, false)
                            .1
                            .is_negative()
                    {
                        crossing = Some(shape);
                        true
                    } else {
                        false
                    }
                }) && crossing.is_some()
                {
                    return Some(DrivenInterval::ExitBefore {
                        lower: start,
                        upper: end,
                        witness: end,
                    });
                }
            }
        }
        let exit = if negative {
            None
        } else {
            trial.first_exit_cell(&forms, &h, phased(ds), w)
        };
        if exit == Some(None) {
            return Some(DrivenInterval::Clear);
        }
        if let Some(root) = origin
            && clears_rounded_restart(ds, n, start, &h, root, &trial, &margins, physical, w)
                == Some(true)
        {
            w.interval_start_recomputations += 1;
            return Some(DrivenInterval::Clear);
        }
        if origin.is_none()
            && let Some(reference) = trial.quadrature_start(ds, start)
            && margins.iter().all(|(_, form)| {
                trial.keeps_between(form, &z, &h, 0, false)
                    || (trial.sign(form, &z).is_some_and(|sign| sign.is_eq())
                        && reference.keeps_with_tied_start(form, &h, &trial, form))
            })
        {
            w.interval_start_recomputations += 1;
            return Some(DrivenInterval::Clear);
        }
        if origin.is_none()
            && let Some(labels) = grid_start
            && clears_rounded_grid(
                ds, n, start, &h, labels, accepted, &trial, &margins, w, cache,
            ) == Some(true)
        {
            w.interval_start_recomputations += 1;
            return Some(DrivenInterval::Clear);
        }
        let (lo, hi) = exit??;
        let midpoint = &h / q(2.);
        let upper = float(&(&event_time + &hi));
        let lo = &event_time + lo;
        let lower = float(&lo);
        let lower = if q(lower) < lo {
            lower.next_up()
        } else {
            lower
        };
        let witness = if midpoint > hi
            && forms
                .iter()
                .any(|m| trial.sign(m, &midpoint).is_some_and(|s| s.is_lt()))
        {
            float(&(&event_time + &midpoint))
        } else {
            upper
        };
        (upper > start && witness <= end).then_some(DrivenInterval::ExitBefore {
            lower,
            upper,
            witness,
        })
    })
}

pub(super) fn event(
    ds: &[Device],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    work: &mut Work,
    frequencies: Vec<f64>,
) -> Option<Isolated> {
    let trial = Trial::new(ds, start, origin, frequencies)?;
    let model = Pencil::build(ds, n, &trial.tones, origin, work)?;
    let end = q(end) - q(start);
    let zero = Q::zero();
    if !bounds(&model.det, &zero, &end).0.is_positive() {
        return None;
    }
    let domain = trial.box_at(&zero, &end, 96);
    let mut exits = Vec::new();
    let (margins, cuts) = model.margins(ds)?;
    let margins: Vec<_> = margins
        .into_iter()
        .map(|(i, m)| (i, model.shape(&m).unwrap_or(m)))
        .collect();
    let cell = if phased(ds) {
        let forms: Vec<_> = margins.iter().map(|(_, m)| m.clone()).collect();
        Some(trial.first_exit_cell(&forms, &end, true, work)??)
    } else {
        None
    };
    for (i, m) in margins {
        if let Some((left, right)) = &cell {
            if left == right {
                if trial.descending_contact(&m, right) {
                    exits.push((right.clone(), i, m));
                }
            } else if trial.sign(&m, right)?.is_lt() {
                let (mut lo, mut hi) = (left.clone(), right.clone());
                for _ in 0..16 {
                    let h = (&lo + &hi) / q(2.);
                    if trial.sign(&m, &h)?.is_gt() {
                        lo = h
                    } else {
                        hi = h
                    }
                }
                exits.push((hi, i, m));
            }
        } else if trial.exit(&m, &end, &domain)? {
            let (mut lo, mut hi) = (0., float(&end));
            for _ in 0..55 {
                let h = (lo + hi) / 2.;
                let poly = |p: &Row| p.iter().rev().fold(0., |v, a| v * h + float(a));
                let mut v = poly(&m[0]);
                for (j, tone) in trial.tones.iter().enumerate() {
                    let phase = TAU * tone.f * (start + h);
                    v += poly(&m[2 * j + 1]) * phase.sin() + poly(&m[2 * j + 2]) * phase.cos();
                }
                if v > 0. { lo = h } else { hi = h }
            }
            exits.push((q(hi), i, m));
        }
    }
    exits.sort_by(|a, b| a.0.cmp(&b.0));
    let (estimate, exit, m) = exits.into_iter().next()?;
    let pivot = (1..m.len())
        .filter(|&i| {
            let (l, r) = bounds(&m[i], &zero, &end);
            l.signum() == r.signum() && !l.is_zero()
        })
        .max_by(|&a, &b| {
            value(&m[a], &estimate)
                .abs()
                .cmp(&value(&m[b], &estimate).abs())
        });
    if pivot.is_none() && m[1..].iter().any(|p| !p.is_empty()) {
        return None;
    }
    // Some rectifier margins do not depend on the driven coordinates even
    // when those coordinates appear in other rows. Reduce each coefficient
    // modulo the exit polynomial, as in the DC root path, and keep all phase
    // enclosures for the other outputs.
    let project_rows = |form: &Form| match pivot {
        Some(pivot) => project(form, &m, pivot),
        None => form.iter().map(|p| remainder(p.clone(), &m[0])).collect(),
    };
    let det = match pivot {
        Some(pivot) => convolution(&model.det, &m[pivot]),
        None => remainder(model.det.clone(), &m[0]),
    };
    let mut outputs: Vec<_> = (0..n)
        .map(|i| project_rows(&model.form(|r| r[i].clone())))
        .collect();
    for j in 1..m.len() {
        let mut phase = vec![vec![]; m.len()];
        phase[j] = model.det.clone();
        outputs.push(project_rows(&phase));
    }
    // Enclose the elapsed time and every independent phase on that same
    // bracket. Physical zeros implied by the exit are polynomial zeros.
    let (mut l, mut r) = cell.unwrap_or((zero, end.clone()));
    let width = &end * q(1e-8);
    let a = (&estimate - &width).max(l.clone());
    let b = (&estimate + &width).min(r.clone());
    if l < r
        && let Some(h) = trial.quadrature_root(&m, &estimate, &end)
    {
        l = h.clone();
        r = h;
    } else if trial.sign(&m, &a)?.is_gt() && !trial.sign(&m, &b)?.is_gt() {
        l = a;
        r = b;
    }
    for pass in 0..130 {
        work.rational_bisections += 1;
        let mid = (&l + &r) / q(2.);
        match trial.sign(&m, &mid)? {
            std::cmp::Ordering::Greater => l = mid.clone(),
            std::cmp::Ordering::Less => r = mid.clone(),
            std::cmp::Ordering::Equal => {
                l = mid.clone();
                r = mid.clone();
            }
        }
        if pass % 6 != 0 || float(&(&trial.start + &l)) != float(&(&trial.start + &r)) {
            continue;
        }
        let box_ = trial.box_at(&l, &r, 160);
        let denom = bounds(&det, &l, &r);
        if denom.0.is_zero() || denom.0.signum() != denom.1.signum() {
            continue;
        }
        let reciprocal = (denom.1.recip(), denom.0.recip());
        let single = |form: &Form| {
            let (lo, hi) = product(evaluate(form, &l, &r, &box_), reciprocal.clone());
            float(&lo) == float(&hi) && float(&lo).is_finite()
        };
        if !outputs.iter().all(single) {
            continue;
        }
        let vals = |forms: &[Form], h: &Q, phase: &[Q]| -> Row {
            let d = value(&det, h);
            forms
                .iter()
                .map(|form| {
                    form.iter()
                        .zip(phase)
                        .map(|(p, c)| value(p, h) * c)
                        .sum::<Q>()
                        / &d
                })
                .collect()
        };
        let coordinates = vals(
            &outputs,
            &mid,
            &trial
                .box_at(&mid, &mid, 160)
                .iter()
                .map(midpoint)
                .collect::<Vec<_>>(),
        );
        let unpack = |x: &[Q]| {
            trial
                .tones
                .iter()
                .zip(x[n..].chunks_exact(2))
                .map(|(t, sc)| (t.f, sc[0].clone(), sc[1].clone()))
                .collect()
        };
        let time = &trial.start + &mid;
        let mut root = Root {
            lo: float(&(&trial.start + &l)),
            hi: float(&(&trial.start + &r)),
            display_time: float(&time),
            elapsed: mid,
            relative_start: None,
            left: coordinates[..n].to_vec(),
            tones: unpack(&coordinates),
            sources: vec![],
            phase: None,
            position: None,
            right: vec![],
            sharing: vec![],
            branches: vec![],
            arrival_changes: vec![],
            slopes: vec![],
            winding_slopes: vec![],
        };
        if q(root.lo) > &trial.start + &l {
            root.lo = root.lo.next_down();
        }
        if q(root.hi) < &trial.start + &r {
            root.hi = root.hi.next_up();
        }
        let degree = outputs
            .iter()
            .flatten()
            .map(Vec::len)
            .chain([det.len()])
            .max()?
            - 1;
        let w = bernstein(&det, degree, &l, &r);
        if w.iter().any(|x| x.signum() != denom.0.signum()) {
            continue;
        }
        // A scaled cross-polytope encloses the phase box using two vertices
        // per active coordinate instead of an exponential corner enumeration.
        let center: Row = box_.iter().map(midpoint).collect();
        let axes: Vec<_> = (1..box_.len())
            .filter(|&k| {
                Some(k) != pivot
                    && box_[k].0 != box_[k].1
                    && outputs.iter().any(|f| !f[k].is_empty())
            })
            .collect();
        let mut vertices = vec![center.clone()];
        for &k in &axes {
            let radius = (&box_[k].1 - &center[k]) * q(axes.len() as f64);
            for delta in [-&radius, radius] {
                let mut v = center.clone();
                v[k] += delta;
                vertices.push(v);
            }
        }
        let mut controls = Vec::new();
        let mut phase_controls = Vec::new();
        for v in vertices {
            let control: Vec<_> = outputs
                .iter()
                .map(|f| {
                    let mut p = vec![Q::zero(); degree + 1];
                    for (column, x) in f.iter().zip(&v) {
                        for (c, a) in p.iter_mut().zip(column) {
                            *c += a * x;
                        }
                    }
                    bernstein(&p, degree, &l, &r)
                })
                .collect();
            for (k, weight) in w.iter().enumerate() {
                let point: Row = control.iter().map(|b| &b[k] / weight).collect();
                if ds
                    .iter()
                    .any(|d| switch_sign(d).is_some() && margin(d, &point).is_negative())
                    || cuts
                        .iter()
                        .any(|cut| cut.gradient(|i| &point[i]).is_negative())
                {
                    return None;
                }
                controls.push(point[..n].to_vec());
                phase_controls.push(unpack(&point));
            }
        }
        return Some(Isolated {
            root,
            exit,
            simultaneous: vec![],
            controls,
            homogeneous: Vec::new(),
            phase_controls,
        });
    }
    None
}

// A strict negative witness in each negative arc prevents a complete
// excursion of a source-locked sinusoid being hidden by two positive ends.
// Multiplying the binary64 estimate by the certified trigonometric intervals
// decides its sign. The estimate itself never decides a transition.
fn negative_phase(form: &Form) -> Option<Option<f64>> {
    let c = |k: usize| form[k].first().cloned().unwrap_or_default();
    let (dc, s, c) = (c(0), c(1), c(2));
    if !dc.is_negative() && &dc * &dc >= &s * &s + &c * &c {
        return Some(None);
    }
    let scale = s.abs().max(c.abs());
    if scale.is_zero() {
        return Some(Some(0.));
    }
    let phase = (-float(&(&s / &scale))).atan2(-float(&(&c / &scale))) / TAU;
    let turns = phase.rem_euclid(1.);
    let t = q(turns);
    for bits in [96, 192, 384] {
        let domain = [
            (Q::one(), Q::one()),
            sin_range(&t, bits),
            sin_range(&(&t + q(0.25)), bits),
        ];
        if evaluate(form, &Q::zero(), &Q::zero(), &domain)
            .1
            .is_negative()
        {
            return Some(Some(turns));
        }
    }
    None
}

pub(in crate::solver) fn locked_witnesses(
    ds: &[Device],
    n: usize,
    f: f64,
    work: &mut Work,
) -> Option<Vec<f64>> {
    let reduction = Reduction::build(ds, n);
    if reduction.rank() == 0 {
        return Some(vec![]);
    }
    let model = Pencil::build(ds, n, &[Tone { f, origin: None }], None, work)?;
    let mut phases = Vec::new();
    for d in ds.iter().filter(|d| switch_sign(d).is_some()) {
        let mut m = model.form(|r| margin(d, r));
        // With free charge the DC term may change. The two source gains
        // do not depend on history. Recheck the actual margin at the
        // proposed phase before using it as an exit witness.
        if !reduction.fixes_storage(ds) {
            m[0].clear();
        }
        if let Some(m) = model.shape(&m)
            && let Some(turns) = negative_phase(&m)?
        {
            phases.push(turns);
        }
    }
    Some(phases)
}

pub(super) fn single_response(
    ds: &[Device],
    n: usize,
    origin: Option<&Root>,
    work: &mut Work,
    cache: &mut PencilCache,
    margins_only: bool,
) -> Option<Response> {
    let tones: Vec<_> = super::frequencies(ds)
        .into_iter()
        .map(|f| Tone { f, origin: None })
        .collect();
    let selected = margins_only.then(|| {
        let mut needed = vec![false; n];
        for d in ds.iter().filter(|d| switch_sign(d).is_some()) {
            if d.conducting {
                needed[d.branch()] = true;
            } else {
                for node in [d.p, d.n].into_iter().flatten() {
                    needed[node] = true;
                }
            }
        }
        needed
    });
    let Pencil { det, columns } = Pencil::assemble(
        ds,
        n,
        &tones,
        origin,
        work,
        Some(cache),
        selected.as_deref(),
        &[],
    )?;
    let mut iter = columns.into_iter();
    let rows = iter.next()?;
    let sine = iter
        .next()
        .unwrap_or_else(|| vec![vec![Q::zero(); n]; rows.len()]);
    if iter.any(|c| c.iter().flatten().any(|v| !v.is_zero())) {
        return None;
    }
    Some(Response { det, rows, sine })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_point_reuses_coefficients_with_a_fresh_rhs() {
        let mut cache = PencilCache::default();
        let mut work = Work::default();
        let mut rows = vec![vec![q(0.), q(3.), q(4.)], vec![q(2.), q(1.), q(5.)]];
        for (rhs, coefficient, builds) in [(4., 2., 1), (-7., 2., 1), (-7., 5., 2)] {
            rows[0][2] = q(rhs);
            rows[1][0] = q(coefficient);
            let expected = solve(rows.clone()).unwrap();
            let point = cache.mode(&rows, 3).point(&rows, 1, &mut work).unwrap();
            let rhs = [rows[0][2].clone(), rows[1][2].clone()];
            let (coordinates, denominator) = integer_coordinates(&rhs);
            let mut sum = InterpolationSum {
                rows: vec![vec![BigInt::zero(); 2]; 3],
                denominator: BigInt::one(),
            };
            sum.add(
                &point.basis_weights,
                point.numerators(&coordinates, None),
                &point.denominator * denominator,
            );
            for (row, weight) in sum.finish().into_iter().zip(&point.weights) {
                assert_eq!(row, expected.iter().map(|v| v * weight).collect::<Row>());
            }
            assert_eq!(work.exact_solves, builds);
        }
    }

    #[test]
    fn a_negative_endpoint_after_multiple_turns_cannot_certify_a_unique_exit() {
        // cos starts at +1 and crosses down at both 1/4 and 5/4 turns.
        let form = vec![vec![], vec![], vec![Q::one()]];
        let end = q(1.5);
        for f in [-1., 1.] {
            let trial = Trial {
                start: Q::zero(),
                tones: vec![Tone { f, origin: None }],
                stamp: false,
            };
            let domain = trial.box_at(&Q::zero(), &end, 96);
            assert_eq!(trial.exit(&form, &end, &domain), None);
        }
    }
}
