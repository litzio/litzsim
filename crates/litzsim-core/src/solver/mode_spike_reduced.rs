use super::{Device, Kind, Sample, right_limit, sine_voltage};
use nalgebra::{DMatrix, linalg::Schur};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Method {
    Be,
    Exponential,
}

#[derive(Default)]
pub(super) struct Cache {
    modes: BTreeMap<Vec<(u64, Option<usize>, Option<usize>)>, Option<Mode>>,
    key: Vec<(u64, Option<usize>, Option<usize>)>,
}

struct Mode {
    outputs: Vec<Vec<(usize, f64)>>,
    slopes: Vec<Vec<(usize, f64)>>,
    storage: Vec<(usize, usize)>,
    sine: Vec<(usize, f64, f64)>,
    zero: Vec<usize>,
    q: DMatrix<f64>,
    t: DMatrix<f64>,
    exponential_norm: f64,
    initial: Vec<f64>,
    reduced: Vec<f64>,
    term: Vec<f64>,
    next: Vec<f64>,
}

fn sparse(row: Vec<f64>) -> Vec<(usize, f64)> {
    row.into_iter()
        .enumerate()
        .filter(|&(_, v)| v != 0.)
        .collect()
}

fn dot(row: &[(usize, f64)], state: &[f64]) -> f64 {
    row.iter().map(|&(j, a)| a * state[j]).sum()
}

impl Cache {
    pub(super) fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: Method,
        rhs: &mut [f64],
        endpoints: &mut Vec<(usize, f64)>,
    ) -> (bool, bool) {
        self.key.clear();
        self.key.extend(
            devices
                .iter()
                .filter_map(|d| d.mode_coefficient().map(|value| (value, d.p, d.n))),
        );
        let built = !self.modes.contains_key(&self.key);
        if built {
            if self.modes.len() == 64 {
                self.modes.clear();
            }
            self.modes
                .insert(self.key.clone(), Mode::build(devices, rhs.len()));
        }
        let solved = self
            .modes
            .get_mut(&self.key)
            .and_then(Option::as_mut)
            .is_some_and(|mode| mode.solve(devices, sample, method, rhs, endpoints));
        (built, solved)
    }
}

impl Mode {
    fn build(devices: &[Device], n: usize) -> Option<Self> {
        let (outputs, slopes, zero) = right_limit::instant::spike_forms(devices, n)?;
        let width = outputs.first()?.len();
        let mut storage = Vec::new();
        let mut sine = Vec::new();
        let mut coordinate = 1;
        for (i, device) in devices.iter().enumerate() {
            if device.storage().is_some() {
                storage.push((i, coordinate));
                coordinate += 1;
            } else if let Kind::Sine(amplitude, frequency) = device.kind {
                sine.push((coordinate, amplitude, frequency));
                coordinate += 2;
            }
        }
        let dimension = storage.len();
        let a = DMatrix::from_fn(dimension, dimension, |i, j| slopes[i][storage[j].1]);
        let (q, t) = if dimension == 0 {
            (a.clone(), a)
        } else {
            Schur::try_new(a, f64::EPSILON, 128)?.unpack()
        };
        let mut augmented = vec![Vec::new(); width];
        for ((_, j), row) in storage.iter().zip(slopes) {
            augmented[*j] = sparse(row);
        }
        for &(j, _, frequency) in &sine {
            let omega = std::f64::consts::TAU * frequency;
            augmented[j] = vec![(j + 1, omega)];
            augmented[j + 1] = vec![(j, -omega)];
        }
        let exponential_norm = augmented
            .iter()
            .map(|row| row.iter().map(|&(_, a)| a.abs()).sum::<f64>())
            .fold(0., f64::max);
        Some(Self {
            outputs: outputs.into_iter().map(sparse).collect(),
            slopes: augmented,
            storage,
            sine,
            zero,
            q,
            t,
            exponential_norm,
            initial: vec![0.; width],
            reduced: vec![0.; dimension],
            term: vec![0.; width],
            next: vec![0.; width],
        })
    }

    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: Method,
        rhs: &mut [f64],
        endpoints: &mut Vec<(usize, f64)>,
    ) -> bool {
        self.initial[0] = 1.;
        for &(i, j) in &self.storage {
            self.initial[j] = devices[i].storage().unwrap().state;
        }
        let source_time = match method {
            Method::Be => sample.time,
            Method::Exponential => sample.interval_start,
        };
        for &(j, a, f) in &self.sine {
            self.initial[j] = sine_voltage(a, f, source_time);
            self.initial[j + 1] = a * (std::f64::consts::TAU * source_time * f).cos();
        }
        if self.zero.iter().any(|&j| self.initial[j] != 0.) {
            return false;
        }
        match method {
            Method::Be => self.backward_euler(sample.h),
            Method::Exponential => {
                if !self.exponential(sample.h) {
                    return false;
                }
            }
        }
        // The exact homogeneous singleton constraint fixes this coordinate
        // at zero for the whole step, including after the Schur basis rotation.
        for &j in &self.zero {
            self.initial[j] = 0.;
        }
        if self.initial.iter().any(|x| !x.is_finite()) {
            return false;
        }
        for (y, row) in rhs.iter_mut().zip(&self.outputs) {
            *y = dot(row, &self.initial);
        }
        if method == Method::Exponential {
            endpoints.extend(self.storage.iter().map(|&(i, j)| (i, self.initial[j])));
        }
        true
    }

    fn backward_euler(&mut self, h: f64) {
        // Form x+h*b using only the constant and source coordinates.
        self.next.copy_from_slice(&self.initial);
        for &(_, j) in &self.storage {
            self.next[j] = 0.;
        }
        for &(_, j) in &self.storage {
            self.term[j] = self.initial[j] + h * dot(&self.slopes[j], &self.next);
        }
        let n = self.storage.len();
        for i in 0..n {
            self.reduced[i] = (0..n)
                .map(|j| self.q[(j, i)] * self.term[self.storage[j].1])
                .sum();
        }
        // Simultaneous solve of each real 2x2 Schur block, or a scalar solve.
        let mut end = n;
        while end > 0 {
            let j = end - 1;
            let rhs = |i| {
                self.reduced[i]
                    + h * (end..n)
                        .map(|k| self.t[(i, k)] * self.reduced[k])
                        .sum::<f64>()
            };
            let d = 1. - h * self.t[(j, j)];
            if j > 0 && self.t[(j, j - 1)] != 0. {
                let i = j - 1;
                let a = 1. - h * self.t[(i, i)];
                let b = -h * self.t[(i, j)];
                let c = -h * self.t[(j, i)];
                let det = a * d - b * c;
                let (u, v) = (rhs(i), rhs(j));
                self.reduced[i] = (d * u - b * v) / det;
                self.reduced[j] = (a * v - c * u) / det;
                end = i;
            } else {
                self.reduced[j] = rhs(j) / d;
                end = j;
            }
        }
        for (i, &(_, j)) in self.storage.iter().enumerate() {
            self.initial[j] = (0..n).map(|k| self.q[(i, k)] * self.reduced[k]).sum();
        }
    }

    fn exponential(&mut self, h: f64) -> bool {
        // Same Taylor action and norm bound as tests/reference/mod.rs.
        let splits = (self.exponential_norm * h).ceil().max(1.) as usize;
        if splits > 128 {
            return false;
        }
        let dt = h / splits as f64;
        for _ in 0..splits {
            self.term.copy_from_slice(&self.initial);
            for k in 1..=20 {
                for (i, row) in self.slopes.iter().enumerate() {
                    let value = dot(row, &self.term) * (dt / k as f64);
                    self.next[i] = value;
                    self.initial[i] += value;
                }
                std::mem::swap(&mut self.next, &mut self.term);
            }
        }
        true
    }
}
