//! Certified coordinates for circuits with an ideal two-port.
use super::{
    Device, Kind, Sample, Variable, audit,
    commutation::Root,
    constitutive::{Scalar, assemble_exact},
    cutsets::{
        Cuts, Endpoint, History,
        bounds::{self, Bound, BoundedFactors},
    },
    right_limit::{Row, dot, insert, reduce},
    transformer,
};
use num_rational::BigRational as Q;
use num_traits::{One, ToPrimitive, Zero};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Cache(Option<Box<ModeCache>>);

#[derive(Default)]
struct ModeCache {
    coordinates: Option<Coordinates>,
    modes: BTreeMap<Vec<u64>, Option<Mode>>,
}

pub(in crate::solver) struct Coordinates {
    permanent: Cuts,
    // Each pivot is reconstructed from independent, physical windings.
    pivots: Vec<Option<Row>>,
}

struct Mode {
    rows: Vec<usize>,
    columns: Vec<usize>,
    factors: BoundedFactors,
    coefficients: Vec<Vec<(usize, Q)>>,
}

struct Correction {
    estimate: Vec<Bound>,
    error: Vec<Bound>,
}

impl Correction {
    fn rounded(&self) -> impl Iterator<Item = Bound> {
        self.estimate
            .iter()
            .zip(&self.error)
            .map(|(v, e)| Bound::raw(v.value) + *e)
    }

    fn split(&self, columns: &[usize], n: usize) -> Option<(Row, Vec<Bound>)> {
        let mut center = vec![Q::zero(); n];
        let mut error = vec![Bound::default(); n];
        for ((&j, v), e) in columns.iter().zip(&self.estimate).zip(&self.error) {
            if !e.finite() {
                return None;
            }
            // A^-1 b lies in v + e. Keep the sum of the two binary64
            // centers exact and propagate only the uncertainty in e.
            center[j] = Q::raw(v.value) + Q::raw(e.value);
            error[j] = *e + -Bound::raw(e.value);
        }
        Some((center, error))
    }
}

pub(in crate::solver) struct Projection {
    pub rows: Vec<usize>,
    pub columns: Vec<usize>,
    pub(in crate::solver) square: Vec<Row>,
    pub(in crate::solver) differentiated: Vec<usize>,
}

pub(super) struct Step {
    pub values: Vec<f64>,
    pub windings: Endpoint,
    pub storage: Vec<(usize, f64)>,
    pub rows: audit::FloatRows,
    pub slopes: Vec<f64>,
    pub winding_slopes: Row,
}

pub(super) fn enclosure(value: &Q) -> Option<Bound> {
    let rounded = value.to_f64()?;
    if !rounded.is_finite() {
        return None;
    }
    let exact = Q::raw(rounded);
    Some(Bound {
        value: rounded,
        lo: if exact > *value {
            rounded.next_down()
        } else {
            rounded
        },
        hi: if exact < *value {
            rounded.next_up()
        } else {
            rounded
        },
    })
}

impl Coordinates {
    pub(in crate::solver) fn build(ds: &[Device], n: usize) -> Self {
        let mut available = ds.to_vec();
        for d in &mut available {
            if matches!(d.kind, Kind::Diode | Kind::Nmos(_) | Kind::TimedSwitch(_)) {
                d.conducting = true;
            }
            if let Kind::Resistance {
                ohms,
                input: Some(_),
            } = &mut d.kind
                && ohms.is_infinite()
            {
                *ohms = 1.;
            }
        }
        let permanent = Cuts::build(&available, n);
        // Eliminate from the end so earlier windings retain their coordinates.
        let mut pivots = reduce(
            permanent
                .rows
                .iter()
                .flatten()
                .map(|r| r.iter().rev().cloned().collect())
                .collect(),
            permanent.columns.len(),
        );
        pivots.reverse();
        for row in pivots.iter_mut().flatten() {
            row.reverse();
        }
        Self { permanent, pivots }
    }

    pub(in crate::solver) fn rank(&self) -> usize {
        self.pivots.iter().flatten().count()
    }

    pub(in crate::solver) fn keeps_history(&self, ds: &[Device], origin: Option<&Root>) -> bool {
        self.compatible(ds, &self.held_currents(ds, origin))
    }

    pub(super) fn includes_mode_cuts(&self, ds: &[Device], n: usize) -> bool {
        !Cuts::build(ds, n).adds_constraint(self.permanent.clone())
    }

    fn project(&self, values: &mut Row) {
        for (k, row) in self.pivots.iter().enumerate() {
            if let Some(row) = row {
                let residual = dot(row, values);
                values[k] -= residual;
            }
        }
    }

    fn held_currents(&self, ds: &[Device], event: Option<&Root>) -> Row {
        self.permanent
            .columns
            .iter()
            .map(|&i| {
                let d = &ds[i];
                event.and_then(|r| r.storage(d)).unwrap_or_else(|| {
                    d.winding_history
                        .as_ref()
                        .map_or_else(|| Q::raw(d.storage().unwrap().state), |h| h.current.clone())
                })
            })
            .collect()
    }

    fn compatible(&self, ds: &[Device], states: &Row) -> bool {
        if self.permanent.columns.iter().any(|&i| {
            let d = &ds[i];
            d.winding_history.as_ref().is_some_and(|history| {
                history.slope.is_some() != d.storage().unwrap().slope.is_some()
            })
        }) {
            return false;
        }
        let slopes: Row = self
            .permanent
            .columns
            .iter()
            .map(|&i| {
                let d = &ds[i];
                d.winding_history
                    .as_ref()
                    .and_then(|h| h.slope.clone())
                    .or_else(|| d.storage().unwrap().slope.map(Q::raw))
                    .unwrap_or_default()
            })
            .collect();
        self.pivots
            .iter()
            .flatten()
            .all(|row| dot(row, states).is_zero() && dot(row, &slopes).is_zero())
    }

    pub(in crate::solver) fn projection(
        &self,
        ds: &[Device],
        original: &[Row],
        sample: Sample,
    ) -> Option<Projection> {
        let n = original.len();
        if !self.includes_mode_cuts(ds, n) || super::dependent::Reduction::build(ds, n).rank() != 0
        {
            return None;
        }
        let nodes = ds.iter().filter_map(|d| d.branch).min()?;
        let components = transformer::gauge_components(ds, nodes);
        let across =
            |d: &Device| components[d.p.unwrap_or(nodes)] != components[d.n.unwrap_or(nodes)];
        if ds
            .iter()
            .any(|d| across(d) && (d.record.voltage || matches!(d.kind, Kind::Voltmeter)))
        {
            return None;
        }
        let branches: Vec<_> = self
            .permanent
            .columns
            .iter()
            .map(|&i| ds[i].branch())
            .collect();
        let mut matrix: Vec<Row> = original.iter().map(|r| r[..n].to_vec()).collect();
        // All physical rows and each winding drop annihilate these common-mode
        // translations. The sum of KCL over each island annihilates physical
        // branch columns, and every original KCL right-hand side is zero.
        gauge(ds, &mut matrix);
        let mut columns: Vec<_> = (0..n).collect();
        let mut differentiated = Vec::new();
        for (k, row) in self.pivots.iter().enumerate() {
            let Some(row) = row else { continue };
            let pivot = branches[k];
            if sample.h == 0. {
                // At h=0 KCL recovers the dependent winding current.
                // Replace its prescribed current with the differentiated cut.
                differentiated.push(pivot);
                matrix[pivot].fill(Q::zero());
                for (&i, coefficient) in self.permanent.columns.iter().zip(row) {
                    let d = &ds[i];
                    let gain = coefficient / Q::raw(d.storage()?.scale);
                    if let Some(p) = d.p {
                        matrix[pivot][p] += &gain;
                    }
                    if let Some(n) = d.n {
                        matrix[pivot][n] -= &gain;
                    }
                }
            } else {
                for eq in &mut matrix {
                    let factor = std::mem::take(&mut eq[pivot]);
                    for (&branch, coefficient) in branches.iter().zip(row) {
                        eq[branch] -= &factor * coefficient;
                    }
                }
                columns.retain(|&j| j != pivot);
            }
        }
        let mut homogeneous = vec![None; columns.len()];
        for d in ds.iter().filter(|d| d.transformer().is_some()) {
            let ratio = &matrix[d.branch() + 1];
            insert(
                &mut homogeneous,
                columns.iter().map(|&j| ratio[j].clone()).collect(),
            )?;
        }
        let mut rows = Vec::with_capacity(columns.len());
        let mut square = Vec::with_capacity(columns.len());
        // Keep every constitutive row. Drop KCL rows only in the span of
        // other KCL rows and homogeneous transformer current-ratio rows.
        for i in (nodes..n).chain(0..nodes) {
            let row: Row = columns.iter().map(|&j| matrix[i][j].clone()).collect();
            if i >= nodes || insert(&mut homogeneous, row.clone()).is_some() {
                rows.push(i);
                square.push(row);
            }
        }
        if rows.len() != columns.len() {
            return None;
        }
        Some(Projection {
            rows,
            columns,
            square,
            differentiated,
        })
    }

    fn mode(&self, ds: &[Device], original: &[Row], sample: Sample) -> Option<Mode> {
        let Projection {
            rows,
            columns,
            square,
            ..
        } = self.projection(ds, original, sample)?;
        let enclosed = square
            .iter()
            .map(|r| r.iter().map(enclosure).collect::<Option<Vec<_>>>())
            .collect::<Option<Vec<_>>>()?;
        let coefficients = square
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .enumerate()
                    .filter(|(_, q)| !q.is_zero())
                    .collect()
            })
            .collect();
        Some(Mode {
            rows,
            columns,
            factors: BoundedFactors::certified(&enclosed).ok()?,
            coefficients,
        })
    }

    fn recover(&self, ds: &[Device], bounds: &[Bound], slope: bool) -> Option<Row> {
        let winding: Vec<_> = self
            .permanent
            .columns
            .iter()
            .map(|&i| {
                let d = &ds[i];
                if slope {
                    Bound::voltage(d, bounds) / Bound::raw(d.storage().unwrap().scale)
                } else {
                    bounds[d.branch()]
                }
            })
            .collect();
        let mut values: Row = winding.iter().map(|v| Q::raw(v.value)).collect();
        self.project(&mut values);
        certify_windings(values, winding)
    }

    fn recover_centered(
        &self,
        ds: &[Device],
        held: &[Q],
        mode: &Mode,
        solution: &Correction,
        x: &mut [Bound],
        with_slopes: bool,
    ) -> Option<(Row, Option<Row>)> {
        let (center, error) = solution.split(&mode.columns, x.len())?;
        let branches = self.permanent.columns.iter().map(|&i| ds[i].branch());
        let mut currents: Row = branches
            .clone()
            .zip(held)
            .map(|(j, state)| &center[j] + state)
            .collect();
        // The held state satisfies the permanent cuts. Apply the same
        // exact reconstruction to the center and to the interval error
        // before rounding any winding current.
        self.project(&mut currents);
        let mut current_error: Vec<_> = branches.clone().map(|j| error[j]).collect();
        for (k, row) in self.pivots.iter().enumerate() {
            if let Some(row) = row {
                current_error[k] = row
                    .iter()
                    .zip(&current_error)
                    .filter(|(c, _)| !c.is_zero())
                    .try_fold(Bound::default(), |sum, (c, &e)| {
                        Some(sum + -enclosure(c)? * e)
                    })?;
            }
        }
        let winding = currents
            .iter()
            .zip(current_error)
            .map(|(q, e)| Some(enclosure(q)? + e))
            .collect::<Option<Vec<_>>>()?;
        for (j, &bound) in branches.zip(&winding) {
            x[j] = bound;
        }
        let currents = certify_windings(currents, winding)?;
        let slopes = if with_slopes {
            let mut slopes = Vec::with_capacity(currents.len());
            let mut bounds = Vec::with_capacity(currents.len());
            for &i in &self.permanent.columns {
                let d = &ds[i];
                let scale = d.storage()?.scale;
                let at = |node: Option<usize>| node.map_or_else(Q::zero, |j| center[j].clone());
                // Evaluate the winding drop on the exact center. Only the
                // residual correction error is propagated as node intervals.
                let slope = (at(d.p) - at(d.n)) / Q::raw(scale);
                bounds.push(enclosure(&slope)? + Bound::voltage(d, &error) / Bound::raw(scale));
                slopes.push(slope);
            }
            self.project(&mut slopes);
            Some(certify_windings(slopes, bounds)?)
        } else {
            None
        };
        Some((currents, slopes))
    }

    fn restore_series_currents(
        &self,
        ds: &[Device],
        original: &[Row],
        currents: &Row,
        x: &mut [Bound],
    ) -> Option<()> {
        let nodes = ds.iter().filter_map(|d| d.branch).min()?;
        self.restore_currents(ds, &series_equalities(original, nodes), currents, x)
    }

    fn restore_currents(
        &self,
        ds: &[Device],
        equalities: &[(usize, usize, bool)],
        currents: &Row,
        x: &mut [Bound],
    ) -> Option<()> {
        let mut assigned = vec![None; x.len()];
        for (&i, value) in self.permanent.columns.iter().zip(currents) {
            assigned[ds[i].branch()] = Some(value.clone());
        }
        // At an unbranched node both currents come from the same exact
        // coordinate. Preserve their single rounding in the recorded values.
        for _ in equalities {
            let mut advanced = false;
            for &(a, b, reverse) in equalities {
                let oriented = |q: &Q| if reverse { -q } else { q.clone() };
                match (&assigned[a], &assigned[b]) {
                    (Some(left), Some(right)) if oriented(left) != *right => return None,
                    (Some(left), None) => {
                        assigned[b] = Some(oriented(left));
                        advanced = true;
                    }
                    (None, Some(right)) => {
                        assigned[a] = Some(oriented(right));
                        advanced = true;
                    }
                    _ => {}
                }
            }
            if !advanced {
                break;
            }
        }
        for (bound, value) in x.iter_mut().zip(assigned) {
            if let Some(value) = value {
                let rounded = value.to_f64()?;
                if rounded < bound.lo.next_down() || rounded > bound.hi.next_up() {
                    return None;
                }
                bound.value = rounded;
            }
        }
        Some(())
    }

    /// Keep two binary64 components for each independent coordinate. The
    /// history stores their exact sum and the exact cut reconstruction.
    pub(super) fn endpoint_from_outputs(
        &self,
        ds: &[Device],
        equalities: &[(usize, usize, bool)],
        x: &mut [Bound],
        mut current_at: impl FnMut(usize, bool) -> Option<(Bound, f64)>,
        mut slope_at: impl FnMut(usize, bool) -> Option<(Bound, f64)>,
    ) -> Option<Endpoint> {
        let mut currents = Vec::with_capacity(self.pivots.len());
        let mut slopes = Vec::with_capacity(self.pivots.len());
        let mut current_bounds = Vec::with_capacity(self.pivots.len());
        let mut slope_bounds = Vec::with_capacity(self.pivots.len());
        let two_components = |bound: Bound, lo| Q::raw(bound.value) + Q::raw(lo);
        for (k, (&i, pivot)) in self.permanent.columns.iter().zip(&self.pivots).enumerate() {
            let branch = ds[i].branch();
            let independent = pivot.is_none();
            let (current, current_lo) = current_at(branch, independent)?;
            let (slope, slope_lo) = slope_at(k, independent)?;
            currents.push(if independent {
                two_components(current, current_lo)
            } else {
                Q::zero()
            });
            slopes.push(if independent {
                two_components(slope, slope_lo)
            } else {
                Q::zero()
            });
            current_bounds.push(current);
            slope_bounds.push(slope);
            x[branch] = current;
        }
        self.project(&mut currents);
        self.project(&mut slopes);
        // The old projection could move a dependent winding out of its
        // enclosure. Validate both histories against the direct exact
        // transfer before any accepted state can change.
        let certify = |values: Row, bounds: Vec<Bound>| {
            if values
                .iter()
                .zip(bounds)
                .any(|(q, b)| !matches_reduced_winding(q, b))
            {
                return None;
            }
            Some(values)
        };
        let currents = certify(currents, current_bounds)?;
        let slopes = certify(slopes, slope_bounds)?;
        self.restore_currents(ds, equalities, &currents, x)?;
        Some(Endpoint::Coordinates {
            states: self
                .permanent
                .columns
                .iter()
                .copied()
                .zip(
                    currents
                        .into_iter()
                        .zip(slopes)
                        .map(|(current, slope)| History {
                            current,
                            slope: Some(slope),
                        }),
                )
                .collect(),
            retain_history: true,
        })
    }

    pub(in crate::solver) fn normalized_pencil(
        &self,
        ds: &[Device],
        sample: Sample,
        n: usize,
        fraction: Q,
    ) -> Vec<Row> {
        let mut rows = vec![vec![Q::zero(); n + 1]; n];
        assemble_exact(&mut rows, ds, sample, None);
        gauge(ds, &mut rows);
        for (k, cut) in self.pivots.iter().enumerate() {
            let Some(cut) = cut else { continue };
            let pivot = ds[self.permanent.columns[k]].branch();
            for row in &mut rows {
                let factor = std::mem::take(&mut row[pivot]);
                for (&i, coefficient) in self.permanent.columns.iter().zip(cut) {
                    row[ds[i].branch()] -= &factor * coefficient;
                }
            }
        }
        // i(h) = i(0) + (h/H)*N*delta. Scaling the increment cancels the
        // pole of every winding companion, including at h=0.
        for &i in &self.permanent.columns {
            for row in &mut rows {
                row[ds[i].branch()] *= &fraction;
            }
        }
        rows
    }
}

pub(super) fn series_equalities(original: &[Row], nodes: usize) -> Vec<(usize, usize, bool)> {
    original[..nodes]
        .iter()
        .filter_map(|row| {
            let mut terms = row.iter().enumerate().filter(|(_, c)| !c.is_zero());
            let ((a, ka), (b, kb)) = (terms.next()?, terms.next()?);
            (a >= nodes
                && b >= nodes
                && terms.next().is_none()
                && (ka.is_one() || ka == &-Q::one())
                && (kb.is_one() || kb == &-Q::one()))
                .then_some((a, b, ka == kb))
        })
        .collect()
}

fn matches_reduced_winding(value: &Q, bound: Bound) -> bool {
    if !bound.finite() {
        return false;
    }
    if bound.lo == bound.hi {
        // Rounding to the point is insufficient, including underflow to zero.
        return bound.value == bound.lo && *value == Q::raw(bound.lo);
    }
    value.to_f64() == Some(bound.value)
        && super::within_relative_tie(bound.hi - bound.lo, bound.value.abs())
}

#[test]
fn reduced_winding_point_requires_exact_value() {
    let underflow = Q::new(1.into(), num_bigint::BigInt::from(1) << 1076_usize);
    assert_eq!(underflow.to_f64(), Some(0.));
    assert!(!matches_reduced_winding(&underflow, Bound::default()));
    assert!(matches_reduced_winding(&Q::zero(), Bound::default()));

    let point = Bound::raw(1.);
    let rounds_to_point = Q::one() + Q::raw(2_f64.powi(-54));
    assert_eq!(rounds_to_point.to_f64(), Some(1.));
    assert!(!matches_reduced_winding(&rounds_to_point, point));
    assert!(matches_reduced_winding(&Q::one(), point));
}

fn certify_windings(values: Row, bounds: Vec<Bound>) -> Option<Row> {
    for (value, b) in values.iter().zip(bounds) {
        let v = value.to_f64()?;
        if !b.finite()
            || v < b.lo.next_down()
            || v > b.hi.next_up()
            || !super::within_relative_tie(b.hi - b.lo, v.abs())
        {
            return None;
        }
    }
    Some(values)
}

fn gauge(ds: &[Device], rows: &mut [Row]) {
    // Each open-switch law fixes i=0. Remove those terms from KCL before
    // using the zero sum of KCL within a floating island.
    for d in ds.iter().filter(|d| d.is_open_switch()) {
        if let Some(p) = d.p {
            rows[p][d.branch()] = Q::zero();
        }
        if let Some(n) = d.n {
            rows[n][d.branch()] = Q::zero();
        }
    }
    transformer::fix_pencil_gauges(ds, rows);
}

fn mode_key(ds: &[Device], h: f64) -> Vec<u64> {
    [h.to_bits()]
        .into_iter()
        .chain(ds.iter().filter_map(|d| {
            d.mode_coefficient()
                .or_else(|| d.storage().map(|s| u64::from(s.slope.is_some())))
        }))
        .collect()
}

impl Mode {
    fn solve(&self, rhs: Row) -> Option<Correction> {
        let estimate = self
            .factors
            .apply_rhs(rhs.iter().map(enclosure).collect::<Option<_>>()?)
            .ok()?;
        if estimate.iter().any(|b| !b.value.is_finite()) {
            return None;
        }
        let x: Row = estimate.iter().map(|b| Q::raw(b.value)).collect();
        // Solve for a correction from the original exact residual. This
        // retains the interval pivot proof without amplifying roundoff in
        // the winding derivative when several node voltages nearly cancel.
        let residual = rhs
            .into_iter()
            .zip(&self.coefficients)
            .map(|(b, row)| {
                let product: Q = row.iter().map(|(j, a)| a * &x[*j]).sum();
                enclosure(&(b - product))
            })
            .collect::<Option<_>>()?;
        let error = self.factors.apply_rhs(residual).ok()?;
        Some(Correction { estimate, error })
    }
}

impl Cache {
    pub(super) fn step(
        &mut self,
        ds: &[Device],
        sample: Sample,
        n: usize,
        event: Option<&Root>,
        search: &mut audit::Search,
    ) -> Option<Step> {
        // The ordinary MNA and comparator trial workspaces do not need to
        // reserve space for weighted cuts or reflected factorization maps.
        self.0
            .get_or_insert_with(Box::default)
            .step(ds, sample, n, event, search)
    }
}

impl ModeCache {
    fn step(
        &mut self,
        ds: &[Device],
        sample: Sample,
        n: usize,
        event: Option<&Root>,
        search: &mut audit::Search,
    ) -> Option<Step> {
        let coordinates = self
            .coordinates
            .get_or_insert_with(|| Coordinates::build(ds, n));
        let held = coordinates.held_currents(ds, event);
        if !coordinates.compatible(ds, &held) {
            return None;
        }
        let mut original = vec![vec![Q::zero(); n + 1]; n];
        assemble_exact(&mut original, ds, sample, None);
        if sample.h == 0. {
            for d in ds {
                if let Some(s) = d.storage() {
                    let state = event
                        .and_then(|root| root.storage(d))
                        .or_else(|| d.winding_history.as_ref().map(|h| h.current.clone()))
                        .unwrap_or_else(|| Q::raw(s.state));
                    original[d.branch()][n] = -s.exact_history(sample, state);
                } else if let Some((source, _)) = event.and_then(|root| root.source(d)) {
                    original[d.branch()][n] = -source;
                }
            }
        } else if let Some(root) = event {
            root.apply_history(ds, sample, &mut original);
        }
        let key = mode_key(ds, sample.h);
        if self.modes.contains_key(&key) {
            search.factor_cache_hit();
        } else {
            search.elimination(sample);
            if self.modes.len() >= 32 {
                self.modes.clear();
            }
            self.modes
                .insert(key.clone(), coordinates.mode(ds, &original, sample));
        }
        let mode = self.modes.get(&key)?.as_ref()?;
        let rhs = mode
            .rows
            .iter()
            .map(|&i| {
                if sample.h > 0. {
                    // Shift the winding columns by the exact accepted current.
                    // The large -Z*i0 in the companion RHS cancels before
                    // rounding, and the KCL receives the held currents.
                    let offset: Q = coordinates
                        .permanent
                        .columns
                        .iter()
                        .zip(&held)
                        .map(|(&j, state)| &original[i][ds[j].branch()] * state)
                        .sum();
                    return -(&original[i][n] + offset);
                }
                if !coordinates
                    .permanent
                    .columns
                    .iter()
                    .zip(&coordinates.pivots)
                    .any(|(&j, pivot)| pivot.is_some() && ds[j].branch() == i)
                {
                    return -&original[i][n];
                }
                Q::zero()
            })
            .collect();
        search.triangular_substitution();
        let solution = mode.solve(rhs)?;
        let mut x = vec![Bound::default(); n];
        for (&j, value) in mode.columns.iter().zip(solution.rounded()) {
            x[j] = value;
        }
        if sample.h > 0. {
            for (k, row) in coordinates.pivots.iter().enumerate() {
                if let Some(row) = row {
                    let mut value = Bound::default();
                    for (&i, c) in coordinates.permanent.columns.iter().zip(row) {
                        if !c.is_zero() {
                            value = value + -enclosure(c)? * x[ds[i].branch()];
                        }
                    }
                    x[ds[coordinates.permanent.columns[k]].branch()] = value;
                }
            }
            for (&i, state) in coordinates.permanent.columns.iter().zip(&held) {
                let branch = ds[i].branch();
                x[branch] = x[branch] + enclosure(state)?;
            }
        }
        if !x.iter().all(|b| b.finite()) || !bounds::strict(ds, std::iter::empty(), &x, 0.) {
            return None;
        }
        let with_slopes = sample.h == 0.
            || ds
                .iter()
                .filter_map(Device::storage)
                .any(|s| s.slope.is_some());
        let recovered = (|| {
            let currents = coordinates.recover(ds, &x, false)?;
            let slopes = if with_slopes {
                Some(coordinates.recover(ds, &x, true)?)
            } else {
                None
            };
            coordinates.restore_series_currents(ds, &original, &currents, &mut x)?;
            Some((currents, slopes))
        })();
        let (currents, slopes) = match recovered {
            Some(values) => values,
            None if sample.h > 0. => {
                let values = coordinates.recover_centered(
                    ds,
                    &held,
                    mode,
                    &solution,
                    &mut x,
                    with_slopes,
                )?;
                coordinates.restore_series_currents(ds, &original, &values.0, &mut x)?;
                values
            }
            None => return None,
        };
        let values: Vec<_> = x.iter().map(|b| b.value).collect();
        if ds.iter().any(|d| d.needs_exact_endpoint(sample, &values)) {
            return None;
        }
        let mut rows = audit::FloatRows::default();
        let a = original
            .iter()
            .map(|r| {
                r[..n]
                    .iter()
                    .map(ToPrimitive::to_f64)
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        let b = original
            .iter()
            .map(|r| (-&r[n]).to_f64())
            .collect::<Option<Vec<_>>>()?;
        rows.snapshot(&a, &b);
        if rows.uncertified_row(&values).is_some()
            || event.is_some()
                && audit::ExactRows::new(&original, &[Q::one()], n)
                    .uncertified_row(&values)
                    .is_some()
        {
            return None;
        }
        let storage = if let Some(root) = event.filter(|_| sample.h > 0.) {
            bounds::remainder_voltages(ds, sample, root, &x)?
        } else {
            Vec::new()
        };
        let states = coordinates
            .permanent
            .columns
            .iter()
            .zip(currents)
            .enumerate()
            .map(|(j, (&i, current))| {
                (
                    i,
                    History {
                        current,
                        slope: slopes.as_ref().map(|s| s[j].clone()),
                    },
                )
            })
            .collect();
        let mut derivatives = Vec::new();
        if sample.h == 0. {
            let mut winding_slopes = slopes.as_ref()?.iter();
            for d in ds {
                if let Some(s) = d.storage() {
                    if s.variable == Variable::Current {
                        derivatives.push(winding_slopes.next()?.to_f64()?);
                        continue;
                    }
                    let derivative = x[d.branch()] / Bound::raw(s.scale);
                    if !derivative.finite()
                        || !super::within_relative_tie(
                            derivative.hi - derivative.lo,
                            derivative.value.abs(),
                        )
                    {
                        return None;
                    }
                    derivatives.push(derivative.value);
                }
            }
        }
        Some(Step {
            values,
            windings: Endpoint::Coordinates {
                states,
                retain_history: coordinates.pivots.iter().any(Option::is_some),
            },
            storage,
            rows,
            slopes: derivatives,
            winding_slopes: slopes.unwrap_or_default(),
        })
    }
}
