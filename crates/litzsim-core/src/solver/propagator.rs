use super::right_limit::instant::TrialTransfer;
use super::{Device, Kind, Sample, sine_voltage};
use nalgebra::DMatrix;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) enum Method {
    Exponential,
    Pade23,
}

#[derive(Default, serde::Serialize)]
pub(super) struct Work {
    builds: u64,
    nominal_hits: u64,
    partial: u64,
    propagated_solves: u64,
    unsupported: u64,
    numerical: u64,
    stock_solves: u64,
    propagated_intervals: u64,
    stock_intervals: u64,
    fixed_solve_seconds: f64,
    propagator_seconds: f64,
}

type ModeKey = Vec<(u64, super::Node, super::Node)>;

pub(super) struct Run {
    pub(super) method: Option<Method>,
    pub(super) step: f64,
    pub(super) measure: bool,
    pub(super) work: Work,
    modes: BTreeMap<ModeKey, Option<Mode>>,
    order: VecDeque<ModeKey>,
    key: ModeKey,
}

thread_local! {
    pub(super) static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
}

impl Run {
    pub(super) fn new(method: Option<Method>, measure: bool) -> Self {
        Self {
            method,
            step: 0.,
            measure,
            work: Work::default(),
            modes: BTreeMap::new(),
            order: VecDeque::new(),
            key: Vec::new(),
        }
    }

    pub(super) fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        values: &mut [f64],
        endpoints: &mut Vec<(usize, f64)>,
    ) -> bool {
        let method = self.method.unwrap();
        let started = self.measure.then(Instant::now);
        self.key.clear();
        self.key.extend(devices.iter().filter_map(|device| {
            device
                .mode_coefficient()
                .map(|bits| (bits, device.p, device.n))
        }));
        if !self.modes.contains_key(&self.key) {
            if self.order.len() == 64 {
                self.modes.remove(&self.order.pop_front().unwrap());
            }
            self.order.push_back(self.key.clone());
            self.modes
                .insert(self.key.clone(), Mode::build(devices, values.len()));
            self.work.builds += 1;
        }
        let solved = match self.modes.get_mut(&self.key).unwrap() {
            None => {
                self.work.unsupported += 1;
                false
            }
            Some(mode) => {
                let nominal =
                    (sample.h - self.step).abs() <= 8. * f64::EPSILON * sample.time.max(self.step);
                if nominal {
                    self.work.nominal_hits += u64::from(mode.nominal.is_some());
                } else {
                    self.work.partial += 1;
                }
                let solved = mode.solve(
                    devices,
                    sample,
                    method,
                    nominal.then_some(self.step),
                    values,
                    endpoints,
                );
                self.work.propagated_solves += u64::from(solved);
                self.work.numerical += u64::from(!solved);
                solved
            }
        };
        if let Some(started) = started {
            self.work.propagator_seconds += started.elapsed().as_secs_f64();
        }
        solved
    }

    pub(super) fn no_transfer(&mut self) {
        self.work.unsupported += 1;
    }

    pub(super) fn elapsed(&mut self, started: Instant, propagated: bool) {
        self.work.fixed_solve_seconds += started.elapsed().as_secs_f64();
        self.work.stock_solves += u64::from(!propagated);
    }
}

pub(super) fn accepted(propagated: bool) {
    RUN.with_borrow_mut(|slot| {
        if let Some(run) = slot {
            run.work.propagated_intervals += u64::from(propagated);
            run.work.stock_intervals += u64::from(!propagated);
        }
    });
}

struct Mode {
    transfer: TrialTransfer,
    generator: DMatrix<f64>,
    storage: Vec<(usize, usize)>,
    sine: Vec<(usize, f64, f64)>,
    initial: DMatrix<f64>,
    nominal: Option<DMatrix<f64>>,
}

impl Mode {
    fn build(devices: &[Device], size: usize) -> Option<Self> {
        // As in #239, use the instantaneous algebraic output and slope forms.
        let transfer = TrialTransfer::build(devices, size)?;
        let mut storage = Vec::new();
        let mut sine = Vec::new();
        let mut width = 1;
        for (i, device) in devices.iter().enumerate() {
            if device.storage().is_some() {
                storage.push((i, width));
                width += 1;
            } else if let Kind::Sine(amplitude, frequency) = device.kind {
                sine.push((width, amplitude, frequency));
                width += 2;
            }
        }
        if transfer
            .fixed_zero
            .iter()
            .any(|j| !storage.iter().any(|s| s.1 == *j))
        {
            return None;
        }
        let mut generator = DMatrix::zeros(width, width);
        for (&(_, row), slope) in storage.iter().zip(&transfer.slopes) {
            if !transfer.fixed_zero.contains(&row) {
                for &(column, coefficient) in slope {
                    generator[(row, column)] = coefficient;
                }
            }
        }
        for &(j, _, frequency) in &sine {
            let omega = std::f64::consts::TAU * frequency;
            generator[(j, j + 1)] = omega;
            generator[(j + 1, j)] = -omega;
        }
        generator.iter().all(|v| v.is_finite()).then(|| Self {
            transfer,
            generator,
            storage,
            sine,
            initial: DMatrix::zeros(width, 1),
            nominal: None,
        })
    }

    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: Method,
        nominal: Option<f64>,
        values: &mut [f64],
        endpoints: &mut Vec<(usize, f64)>,
    ) -> bool {
        self.initial[0] = 1.;
        for &(i, j) in &self.storage {
            self.initial[j] = devices[i].storage().unwrap().state;
        }
        if self
            .transfer
            .fixed_zero
            .iter()
            .any(|&j| self.initial[j] != 0.)
        {
            return false;
        }
        for &(j, amplitude, frequency) in &self.sine {
            self.initial[j] = sine_voltage(amplitude, frequency, sample.interval_start);
            self.initial[j + 1] =
                amplitude * (std::f64::consts::TAU * sample.interval_start * frequency).cos();
        }
        let partial;
        let phi = if let Some(h) = nominal {
            if self.nominal.is_none() {
                self.nominal = transition(&self.generator, h, method);
            }
            self.nominal.as_ref()
        } else {
            partial = transition(&self.generator, sample.h, method);
            partial.as_ref()
        };
        let Some(phi) = phi else {
            return false;
        };
        let mut endpoint = phi * &self.initial;
        endpoint[0] = 1.;
        // Recover algebraic outputs with the prescribed source at the exact
        // sample time. The integrated storage used the augmented input.
        for &(j, amplitude, frequency) in &self.sine {
            endpoint[j] = sine_voltage(amplitude, frequency, sample.time);
            endpoint[j + 1] = amplitude * (std::f64::consts::TAU * sample.time * frequency).cos();
        }
        for &j in &self.transfer.fixed_zero {
            endpoint[j] = 0.;
        }
        for (value, form) in values.iter_mut().zip(&self.transfer.outputs) {
            *value = form.iter().map(|&(j, a)| a * endpoint[j]).sum();
        }
        if !endpoint.iter().chain(values.iter()).all(|v| v.is_finite())
            || !self.transfer.certifies(values, endpoint.as_slice())
        {
            return false;
        }
        endpoints.extend(self.storage.iter().map(|&(i, j)| (i, endpoint[j])));
        true
    }
}

fn transition(generator: &DMatrix<f64>, h: f64, method: Method) -> Option<DMatrix<f64>> {
    let z = generator * h;
    if !z.iter().all(|v| v.is_finite()) {
        return None;
    }
    let phi = match method {
        // nalgebra uses adaptive Padé scaling-and-squaring.
        Method::Exponential => z.exp(),
        Method::Pade23 => {
            let identity = DMatrix::identity(z.nrows(), z.ncols());
            let square = &z * &z;
            let cube = &square * &z;
            let numerator = &identity + &z * (2. / 5.) + &square * (1. / 20.);
            let denominator = identity - z * (3. / 5.) + square * (3. / 20.) - cube * (1. / 60.);
            denominator.lu().solve(&numerator)?
        }
    };
    phi.iter().all(|v| v.is_finite()).then_some(phi)
}

#[cfg(test)]
mod tests {
    use super::{DMatrix, Method, transition};

    #[test]
    fn stiff_repeated_modes_decay_at_nominal_and_partial_widths() {
        let a = DMatrix::from_fn(3, 3, |i, j| if i == j && i < 2 { -1e9 } else { 0. });
        for h in [2e-5, 7e-6] {
            let exp = transition(&a, h, Method::Exponential).unwrap();
            let pade = transition(&a, h, Method::Pade23).unwrap();
            let z = -1e9 * h;
            let expected =
                (1. + 0.4 * z + z * z / 20.) / (1. - 0.6 * z + 0.15 * z * z - z * z * z / 60.);
            for i in 0..2 {
                assert!(exp[(i, i)].abs() < 1e-15);
                assert!((pade[(i, i)] - expected).abs() < 1e-15);
            }
            assert!((exp[(2, 2)] - 1.).abs() < 1e-12);
            assert_eq!(pade[(2, 2)], 1.);
        }
    }
}
