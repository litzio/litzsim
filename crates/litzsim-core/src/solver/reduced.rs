//! Fixed-mode previews with the same companion laws as the accepting MNA solve.
use super::constitutive::Scalar;
use super::cutsets::bounds::{Bound, solve_enclosed};
use super::right_limit::instant::{TrialForm, TrialTransfer};
use super::{Device, Kind, ROOT_TIME_TOLERANCE, Sample, sine_voltage, switch_sign};
use nalgebra::{DMatrix, linalg::Schur};
use std::collections::{BTreeMap, VecDeque};

const MAX_MODES: usize = 64;
type ModeKey = Vec<(u64, super::Node, super::Node)>;

#[derive(Default)]
pub(super) struct Cache {
    modes: BTreeMap<ModeKey, Option<Mode>>,
    order: VecDeque<ModeKey>,
    key: ModeKey,
}

impl Cache {
    pub(super) fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        values: &mut [f64],
        search: &mut super::audit::Search<'_>,
    ) -> bool {
        self.mode(devices, values.len(), || search.schur_build())
            .is_some_and(|mode| mode.solve(devices, sample, values, || search.schur_solve()))
    }

    fn mode(
        &mut self,
        devices: &[Device],
        size: usize,
        building: impl FnOnce(),
    ) -> Option<&mut Mode> {
        self.key.clear();
        for d in devices {
            if d.winding_history.is_some() {
                return None;
            }
            // A controlled resistance is held at the accepted value by the
            // time loop for this trial. Its effective ohms are part of the key.
            if let Some(bits) = d.mode_coefficient() {
                self.key.push((bits, d.p, d.n));
            }
        }
        if !self.modes.contains_key(&self.key) {
            // Also remember unsupported modes. FIFO bounds retained transfers
            // without clearing unrelated modes when a single new one appears.
            if self.order.len() == MAX_MODES {
                self.modes.remove(&self.order.pop_front().unwrap());
            }
            self.order.push_back(self.key.clone());
            self.modes
                .insert(self.key.clone(), Mode::build(devices, size, building));
        }
        self.modes.get_mut(&self.key)?.as_mut()
    }

    pub(super) fn crossing(
        &mut self,
        devices: &[Device],
        size: usize,
        start: f64,
        end: f64,
        work: &mut super::audit::Work,
    ) -> Option<(usize, f64, f64, f64)> {
        self.mode(devices, size, || work.schur_builds += 1)?
            .crossing(devices, size, start, end, work)
    }

    pub(super) fn keeps_dc_interval(
        &mut self,
        devices: &[Device],
        size: usize,
        length: f64,
        work: &mut super::audit::Work,
    ) -> bool {
        self.mode(devices, size, || work.schur_builds += 1)
            .is_some_and(|mode| {
                mode.sources.is_empty() && mode.dc_enclosure(devices, length) == Some(true)
            })
    }
}

struct StorageCoordinate {
    device: usize,
    index: usize,
    fixed_zero: bool,
    forcing: TrialForm,
}

struct Mode {
    transfer: TrialTransfer,
    storage: Vec<StorageCoordinate>,
    dynamic: Vec<usize>,
    sources: Vec<(usize, f64, f64)>,
    q: DMatrix<f64>,
    t: DMatrix<f64>,
    coordinates: Vec<f64>,
    step_rhs: Vec<f64>,
    schur_rhs: Vec<f64>,
}

fn dot(form: &TrialForm, coordinates: &[f64]) -> f64 {
    form.iter().map(|&(j, a)| a * coordinates[j]).sum()
}

fn enclosed_dot(form: &[(usize, Bound)], coordinates: &[Bound]) -> Bound {
    form.iter()
        .fold(Bound::raw(0.), |sum, &(i, a)| sum + a * coordinates[i])
}

impl Mode {
    fn build(devices: &[Device], size: usize, building: impl FnOnce()) -> Option<Self> {
        // The exact transfer constructs angular-frequency coefficients, even
        // though a preview only needs the supplied source values.
        if devices
            .iter()
            .any(|d| matches!(d.kind, Kind::Sine(_, f) if !(std::f64::consts::TAU * f).is_finite()))
        {
            return None;
        }
        let transfer = TrialTransfer::build(devices, size)?;
        let (mut storage, mut sources) = (Vec::new(), Vec::new());
        let mut width = 1;
        for (i, d) in devices.iter().enumerate() {
            if d.storage().is_some() {
                storage.push(StorageCoordinate {
                    device: i,
                    index: width,
                    fixed_zero: transfer.fixed_zero.contains(&width),
                    forcing: Vec::new(),
                });
                width += 1;
            } else if let Kind::Sine(amplitude, frequency) = d.kind {
                sources.push((width, amplitude, frequency));
                width += 2;
            }
        }
        if transfer
            .fixed_zero
            .iter()
            .any(|j| !storage.iter().any(|s| s.index == *j))
        {
            return None;
        }
        let mut positions = vec![None; width];
        let dynamic: Vec<_> = storage
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (!s.fixed_zero).then_some(i))
            .collect();
        for (j, &i) in dynamic.iter().enumerate() {
            positions[storage[i].index] = Some(j);
        }
        let n = dynamic.len();
        let mut a = DMatrix::zeros(n, n);
        for (row, &i) in dynamic.iter().enumerate() {
            for &(j, gain) in &transfer.slopes[i] {
                if let Some(col) = positions[j] {
                    a[(row, col)] = gain;
                } else {
                    storage[i].forcing.push((j, gain));
                }
            }
        }
        let (q, t) = if n == 0 {
            (a.clone(), a)
        } else {
            building();
            Schur::try_new(a, f64::EPSILON, 128)?.unpack()
        };
        Some(Self {
            transfer,
            storage,
            dynamic,
            sources,
            q,
            t,
            coordinates: vec![0.; width],
            step_rhs: vec![0.; n],
            schur_rhs: vec![0.; n],
        })
    }

    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        values: &mut [f64],
        solving: impl FnOnce(),
    ) -> bool {
        // A mixed companion family does not have one common I - theta*h*A.
        let trap = self
            .storage
            .first()
            .is_some_and(|s| devices[s.device].storage().unwrap().slope.is_some());
        let h = if trap { 0.5 * sample.h } else { sample.h };
        self.coordinates[0] = 1.;
        for &(j, amplitude, frequency) in &self.sources {
            self.coordinates[j] = sine_voltage(amplitude, frequency, sample.time);
            self.coordinates[j + 1] =
                amplitude * (std::f64::consts::TAU * sample.time * frequency).cos();
        }
        for s in &self.storage {
            let initial = devices[s.device].storage().unwrap();
            if initial.slope.is_some() != trap
                || (s.fixed_zero && (initial.state != 0. || initial.slope.unwrap_or(0.) != 0.))
            {
                return false;
            }
            self.coordinates[s.index] = 0.;
        }
        for (b, &i) in self.step_rhs.iter_mut().zip(&self.dynamic) {
            let s = &self.storage[i];
            let initial = devices[s.device].storage().unwrap();
            *b = initial.state
                + h * (initial.slope.unwrap_or(0.) + dot(&s.forcing, &self.coordinates));
        }
        let n = self.dynamic.len();
        for i in 0..n {
            self.schur_rhs[i] = (0..n).map(|j| self.q[(j, i)] * self.step_rhs[j]).sum();
        }
        if n != 0 {
            solving();
        }
        solve_schur(&self.t, h, &mut self.schur_rhs);
        for (i, &j) in self.dynamic.iter().enumerate() {
            self.coordinates[self.storage[j].index] =
                (0..n).map(|k| self.q[(i, k)] * self.schur_rhs[k]).sum();
        }
        for (value, form) in values.iter_mut().zip(&self.transfer.outputs) {
            *value = dot(form, &self.coordinates);
        }
        // The restored algebraic rows and the discrete storage update together
        // are the original branch laws and KCL, with the storage coordinate
        // exposed. They also cover zero-dimensional modes.
        values.iter().all(|v| v.is_finite())
            && self.transfer.certifies(values, &self.coordinates)
            && self
                .storage
                .iter()
                .all(|s| devices[s.device].certifies_storage_trial(sample, values))
    }

    // Solve for (z(h) - z(0))/(theta*h). Holding the common factor outside
    // the interval solve preserves the start value, including exact zero.
    fn dc_enclosure(&self, devices: &[Device], length: f64) -> Option<bool> {
        let n = self.dynamic.len();
        let mut coordinates = vec![Bound::raw(0.); self.coordinates.len()];
        coordinates[0] = Bound::raw(1.);
        let mut matrix = vec![vec![Bound::raw(0.); n + 1]; n];
        let trap = devices[self.storage.first()?.device]
            .storage()?
            .slope
            .is_some();
        let width = length.next_up();
        let length = Bound {
            value: length,
            lo: 0.,
            hi: width,
        };
        let weight = Bound::raw(if trap { 0.5 } else { 1. });
        let step = length * weight;
        let mut slopes = Vec::with_capacity(self.storage.len());
        for s in &self.storage {
            let device = &devices[s.device];
            let stored = device.storage()?;
            if stored.slope.is_some() != trap {
                return None;
            }
            let derivative = stored.slope.unwrap_or(0.);
            if s.fixed_zero && (stored.state != 0. || derivative != 0.) {
                return None;
            }
            coordinates[s.index] = Bound::raw(stored.state);
            slopes.push(Bound::raw(derivative));
        }
        for (j, &i) in self.dynamic.iter().enumerate() {
            let form = &self.transfer.slope_bounds[i];
            for (col, &k) in self.dynamic.iter().enumerate() {
                if let Some(&(_, a)) = form.iter().find(|&&(i, _)| i == self.storage[k].index) {
                    matrix[j][col] = -(step * a);
                }
            }
            matrix[j][j] = matrix[j][j] + Bound::raw(1.);
            matrix[j][n] = slopes[i] + enclosed_dot(form, &coordinates);
        }
        let mut increments = vec![Bound::raw(0.); coordinates.len()];
        for (&i, v) in self.dynamic.iter().zip(solve_enclosed(matrix)?) {
            increments[self.storage[i].index] = v;
        }
        Some(self.transfer.margin_bounds.iter().all(|form| {
            let base = enclosed_dot(form, &coordinates);
            let gain = enclosed_dot(form, &increments);
            (base.lo >= 0. && gain.lo >= 0.) || (base + step * gain).lo >= 0.
        }))
    }

    // Bound z(h) and dz/dh using the original transfer coefficients. The
    // Schur factors locate the root but do not enter its sign proof.
    fn enclosure(&self, devices: &[Device], length: Bound, rate: bool) -> Option<Vec<Bound>> {
        let n = self.dynamic.len();
        let mut coordinates = vec![Bound::raw(0.); self.coordinates.len()];
        coordinates[0] = Bound::raw(1.);
        let mut matrix = vec![vec![Bound::raw(0.); n + 1]; n];
        let mut slope = Vec::with_capacity(n);
        let half = length * Bound::raw(0.5);
        for (j, &i) in self.dynamic.iter().enumerate() {
            let s = &self.storage[i];
            let initial = devices[s.device].storage()?;
            let form = &self.transfer.slope_bounds[i];
            let b = Bound::raw(initial.slope?) + enclosed_dot(form, &coordinates);
            slope.push(Bound::raw(initial.slope?));
            for (col, &k) in self.dynamic.iter().enumerate() {
                if let Some(&(_, a)) = form.iter().find(|&&(i, _)| i == self.storage[k].index) {
                    matrix[j][col] = -(half * a);
                }
            }
            matrix[j][j] = matrix[j][j] + Bound::raw(1.);
            matrix[j][n] = Bound::raw(initial.state) + half * b;
        }
        let state = solve_enclosed(matrix.clone())?;
        for (&i, v) in self.dynamic.iter().zip(state) {
            coordinates[self.storage[i].index] = v;
        }
        if rate {
            // (I - h A/2) z' = (slope0 + g(z))/2.
            for (j, &i) in self.dynamic.iter().enumerate() {
                matrix[j][n] = (slope[j]
                    + enclosed_dot(&self.transfer.slope_bounds[i], &coordinates))
                    * Bound::raw(0.5);
            }
            let state = solve_enclosed(matrix)?;
            coordinates[0] = Bound::raw(0.);
            for (&i, v) in self.dynamic.iter().zip(state) {
                coordinates[self.storage[i].index] = v;
            }
        }
        Some(
            self.transfer
                .margin_bounds
                .iter()
                .map(|m| enclosed_dot(m, &coordinates))
                .collect(),
        )
    }

    fn crossing(
        &mut self,
        devices: &[Device],
        size: usize,
        start: f64,
        end: f64,
        work: &mut super::audit::Work,
    ) -> Option<(usize, f64, f64, f64)> {
        if !self.sources.is_empty()
            || self.storage.iter().any(|s| {
                let initial = devices[s.device].storage().unwrap();
                initial.slope.is_none()
                    || (s.fixed_zero && (initial.state != 0. || initial.slope != Some(0.)))
            })
        {
            return None;
        }
        let length = end - start;
        let start_margins = self.enclosure(devices, Bound::raw(0.), false)?;
        let end_margins = self.enclosure(devices, Bound::raw(length), false)?;
        let (index, (a, b)) = start_margins
            .iter()
            .zip(&end_margins)
            .enumerate()
            .find(|&(_, (a, b))| a.lo > 0. && b.hi < 0.)?;
        let span = Bound {
            value: length * 0.5,
            lo: 0.,
            hi: length.next_up(),
        };
        let margins = self.enclosure(devices, span, false)?;
        if margins
            .iter()
            .enumerate()
            .any(|(i, m)| i != index && !(m.lo > 0.))
            || !(self.enclosure(devices, span, true)?[index].hi < 0.)
        {
            return None;
        }
        let (branch, device) = devices
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some())
            .nth(index)?;
        if !device.conducting {
            return None;
        }
        let sign = switch_sign(device)?;
        let mut values = vec![0.; size];
        let (mut lo, mut hi, mut a, mut b) = (0., length, a.value, b.value);
        let mut evaluate = |mode: &mut Self, h| {
            work.f64_solves += 1;
            mode.solve(
                devices,
                Sample {
                    h,
                    ..Sample::step(start + h, start)
                },
                &mut values,
                || work.schur_solves += 1,
            )
            .then(|| sign * values[device.branch()])
        };
        for _ in 0..64 {
            if hi - lo <= ROOT_TIME_TOLERANCE * 0.5 {
                break;
            }
            let h = super::commutation::next_probe(lo, hi, a, b);
            let value = evaluate(self, h)?;
            if value > 0. {
                (lo, a) = (h, value);
            } else {
                (hi, b) = (h, value);
            }
        }
        if hi - lo > ROOT_TIME_TOLERANCE * 0.5 {
            return None;
        }
        let secant =
            |lo: f64, hi: f64, a: f64, b: f64| (lo + (hi - lo) * (a / (a - b))).clamp(lo, hi);
        let first = secant(lo, hi, a, b);
        // Verify a binary64 bracket around the prediction. The witnesses are
        // intentionally wider than the final secant rounding error.
        let radius = ROOT_TIME_TOLERANCE * 0.24;
        let (left, right) = (first - radius, first + radius);
        if !(0. < left && right < length && (right - left).next_up() <= ROOT_TIME_TOLERANCE)
            || !(self.enclosure(devices, Bound::raw(left), false)?[index].lo > 0.)
            || !(self.enclosure(devices, Bound::raw(right), false)?[index].hi < 0.)
        {
            return None;
        }
        for _ in 0..12 {
            let h = secant(lo, hi, a, b);
            if h <= lo || h >= hi {
                break;
            }
            let value = evaluate(self, h)?;
            if value == 0. {
                return (left <= h && h <= right).then_some((branch, h, left, right));
            }
            if value > 0. {
                (lo, a) = (h, value);
            } else {
                (hi, b) = (h, value);
            }
        }
        let h = if a < -b { lo } else { hi };
        (left <= h && h <= right).then_some((branch, h, left, right))
    }
}

/// Back substitution on I - h*T for a real Schur form (1x1 and 2x2 blocks).
fn solve_schur(t: &DMatrix<f64>, h: f64, rhs: &mut [f64]) {
    let mut end = rhs.len();
    while end > 0 {
        let j = end - 1;
        let above = |i| rhs[i] + h * (end..rhs.len()).map(|k| t[(i, k)] * rhs[k]).sum::<f64>();
        let d = 1. - h * t[(j, j)];
        if j > 0 && t[(j, j - 1)] != 0. {
            let i = j - 1;
            let (u, v) = (above(i), above(j));
            let a = 1. - h * t[(i, i)];
            let b = -h * t[(i, j)];
            let c = -h * t[(j, i)];
            let det = a * d - b * c;
            rhs[i] = (d * u - b * v) / det;
            rhs[j] = (a * v - c * u) / det;
            end = i;
        } else {
            rhs[j] = above(j) / d;
            end = j;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DMatrix, solve_schur};

    #[test]
    fn schur_back_substitution_keeps_the_complex_pair_coupled() {
        let t = DMatrix::from_row_slice(3, 3, &[-2., 7., 5., -3., -2., -2., 0., 0., -1.]);
        let h = 0.25;
        let expected = [2., -3., 4.];
        let mut rhs = std::array::from_fn::<_, 3, _>(|i| {
            expected[i] - h * (0..3).map(|j| t[(i, j)] * expected[j]).sum::<f64>()
        });
        solve_schur(&t, h, &mut rhs);
        for (actual, expected) in rhs.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-14);
        }
    }
}
