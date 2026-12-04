//! Fixed-mode previews with the same companion laws as the accepting MNA solve.
use super::right_limit::instant::{TrialForm, TrialTransfer};
use super::{Device, Kind, Sample, sine_voltage};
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
        self.key.clear();
        for d in devices {
            if d.winding_history.is_some() {
                return false;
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
                .insert(self.key.clone(), Mode::build(devices, values.len(), search));
        }
        self.modes
            .get_mut(&self.key)
            .unwrap()
            .as_mut()
            .is_some_and(|mode| mode.solve(devices, sample, values, search))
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

impl Mode {
    fn build(
        devices: &[Device],
        size: usize,
        search: &mut super::audit::Search<'_>,
    ) -> Option<Self> {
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
            search.schur_build();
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
        search: &mut super::audit::Search<'_>,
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
            search.schur_solve();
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
