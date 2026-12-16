//! Finite-resistance transient switching with binary64 MNA.
use super::*;
use std::collections::BTreeSet;

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
const MARGIN_FLOOR: f64 = -1e-10;
const ROOT_STEP_FRACTION: f64 = 1e-3;
const FACTOR_CACHE_SIZE: usize = 32;
const INSTANT_CACHE_SIZE: usize = 128;
const INSTANT_PROBE_FRACTION: f64 = 1e-4;
const STORAGE_PROBE_RATIO: f64 = 1. / 16.;
/// TR-BDF2 splits a step at `GAMMA`. Its BDF2 stage then has the same
/// effective width as the trapezoidal half step, so both share one matrix.
const GAMMA: f64 = 2. - std::f64::consts::SQRT_2;
/// BDF2 stage history: `BDF2_STAGE` times the stage state less
/// `BDF2_START` times the step's starting state.
const BDF2_STAGE: f64 = 1. / (GAMMA * (2. - GAMMA));
const BDF2_START: f64 = (1. - GAMMA) * (1. - GAMMA) / (GAMMA * (2. - GAMMA));

fn normalized_sample(mut sample: Sample, step: f64) -> Sample {
    if sample.is_fixed_h(step) {
        sample.h = step;
    }
    sample
}

/// One storage companion in one solve: trapezoidal from `state` with the
/// stored slope, or backward Euler from `state`, over width `h`.
#[derive(Clone, Copy)]
struct Companion {
    state: f64,
    h: f64,
    trapezoidal: bool,
}

impl Companion {
    fn euler(state: f64, h: f64) -> Self {
        Self {
            state,
            h,
            trapezoidal: false,
        }
    }

    // TR at h and BE at h/2 stamp the same matrix.
    fn width(self) -> f64 {
        if self.trapezoidal {
            self.h * 0.5
        } else {
            self.h
        }
    }
}

fn storage_slope(d: &Device, storage: Storage, x: &[f64]) -> f64 {
    let conjugate = match storage.variable {
        Variable::Current => d.voltage(x) - d.series_resistance * x[d.branch()],
        Variable::Voltage => x[d.branch()],
    };
    conjugate / storage.scale
}

fn bdf2_history(d: &Device, storage: Storage, half: f64, x: &[f64]) -> f64 {
    let reached = match storage.variable {
        Variable::Current => x[d.branch()],
        Variable::Voltage => {
            storage.state + half * (storage.slope.unwrap() + storage_slope(d, storage, x))
        }
    };
    BDF2_STAGE * reached - BDF2_START * storage.state
}

fn source_command(d: &Device, time: f64, command: f64) -> Result<f64, Error> {
    if !command.is_finite() {
        return Err(Error::invalid(
            d.id,
            format!("{}: non-finite source command at {} s", d.id, time),
        ));
    }
    Ok(command)
}

fn non_finite_solve(time: f64) -> Error {
    Error::new(
        "simulationFailed",
        format!("Non-finite solve at {} s", time),
    )
}

/// Electrical blocks that integrate independently. Ground and nodes held by
/// ideal voltage sources from ground do not join blocks: a block behind such
/// a node sees a fixed voltage whatever another block does.
struct Blocks {
    /// Block of each MNA variable; none for a held node or its source current.
    of_variable: Vec<Option<usize>>,
    of_device: Vec<usize>,
    /// Blocks whose input changes with each signal source's command.
    of_command: Vec<Vec<usize>>,
    count: usize,
}

impl Blocks {
    fn new(devices: &[Device], size: usize) -> Self {
        let ideal = |d: &Device| {
            d.series_resistance == 0.
                && matches!(
                    d.kind,
                    Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { voltage: true, .. }
                )
        };
        let mut held = vec![false; size];
        let is_held = |held: &[bool], node: Node| node.is_none_or(|i| held[i]);
        let mut grown = true;
        while grown {
            grown = false;
            for d in devices.iter().filter(|d| ideal(d)) {
                for (from, to) in [(d.p, d.n), (d.n, d.p)] {
                    if let Some(to) = to
                        && !held[to]
                        && is_held(&held, from)
                    {
                        held[to] = true;
                        grown = true;
                    }
                }
            }
        }
        let clamps = |d: &Device| ideal(d) && is_held(&held, d.p) && is_held(&held, d.n);
        // Every node terminal, with the second winding of a transformer.
        let nodes = |d: &Device| {
            let (p2, n2) = d.transformer().map_or((None, None), |(p2, n2, _)| (p2, n2));
            [d.p, d.n, p2, n2]
        };
        let terminals = |d: &Device| {
            let second = d.transformer().map(|_| d.branch() + 1);
            nodes(d)
                .map(|node| node.filter(|&i| !held[i]))
                .into_iter()
                .chain([d.branch, second])
                .flatten()
        };
        let mut parent: Vec<_> = (0..size).collect();
        let mut clamp_parent: Vec<_> = (0..size).collect();
        for d in devices
            .iter()
            .filter(|d| !matches!(d.kind, Kind::Voltmeter))
        {
            if clamps(d) {
                if let (Some(p), Some(n)) = (d.p, d.n) {
                    let (i, j) = (
                        component_root(&mut clamp_parent, p),
                        component_root(&mut clamp_parent, n),
                    );
                    clamp_parent[i.max(j)] = i.min(j);
                }
                continue;
            }
            let mut vars = terminals(d);
            if let Some(first) = vars.next() {
                for other in vars {
                    let (i, j) = (
                        component_root(&mut parent, first),
                        component_root(&mut parent, other),
                    );
                    parent[i.max(j)] = i.min(j);
                }
            }
        }
        let mut ids = BTreeMap::new();
        let mut of_variable = vec![None; size];
        for (i, block) in of_variable.iter_mut().enumerate() {
            if !held[i] {
                let root = component_root(&mut parent, i);
                let next = ids.len();
                *block = Some(*ids.entry(root).or_insert(next));
            }
        }
        let mut count = ids.len();
        for d in devices.iter().filter(|d| clamps(d)) {
            if let Some(branch) = d.branch {
                of_variable[branch] = None;
            }
        }
        let of_device: Vec<_> = devices
            .iter()
            .map(|d| {
                terminals(d)
                    .find_map(|i| of_variable[i])
                    .unwrap_or_else(|| {
                        count += 1;
                        count - 1
                    })
            })
            .collect();
        let mut attached = BTreeMap::<usize, BTreeSet<usize>>::new();
        for (d, &block) in devices.iter().zip(&of_device) {
            if matches!(d.kind, Kind::Voltmeter) || clamps(d) {
                continue;
            }
            for node in nodes(d).into_iter().flatten().filter(|&i| held[i]) {
                attached
                    .entry(component_root(&mut clamp_parent, node))
                    .or_default()
                    .insert(block);
            }
        }
        let of_command = devices
            .iter()
            .zip(&of_device)
            .map(|(d, &block)| match d.kind {
                Kind::SignalSource { .. } if clamps(d) => [d.p, d.n]
                    .into_iter()
                    .flatten()
                    .flat_map(|node| {
                        attached
                            .get(&component_root(&mut clamp_parent, node))
                            .into_iter()
                            .flatten()
                            .copied()
                    })
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                Kind::SignalSource { .. } => vec![block],
                _ => Vec::new(),
            })
            .collect();
        Self {
            of_variable,
            of_device,
            of_command,
            count,
        }
    }
}

#[derive(Default)]
struct FactorCache {
    entries: Vec<(Vec<u64>, Result<factor::Factors, usize>)>,
    recent: usize,
}

impl FactorCache {
    fn find(&self, key: &[u64]) -> Option<usize> {
        if self.entries.get(self.recent).is_some_and(|(k, _)| k == key) {
            Some(self.recent)
        } else {
            self.entries.iter().position(|(k, _)| k == key)
        }
    }
}

enum StageError {
    Singular(usize, Sample),
    NonFinite(f64),
    Input(Error),
}

impl StageError {
    fn report(self, devices: &[Device]) -> Error {
        match self {
            Self::Singular(column, sample) => diagnose_constraint(devices, column, sample),
            Self::NonFinite(time) => non_finite_solve(time),
            Self::Input(error) => error,
        }
    }
}

impl From<Error> for StageError {
    fn from(error: Error) -> Self {
        Self::Input(error)
    }
}

struct Rows {
    a: factor::MatrixBuffer,
    b: Vec<f64>,
    x: Vec<f64>,
    gauges: Vec<usize>,
    step: f64,
    key: Vec<u64>,
    factors: FactorCache,
    instant_factors: FactorCache,
    trial_factor: factor::Factors,
    /// The key of `trial_factor`, kept for the second stage of a step cut
    /// short by an event, which shares the uncached width.
    trial_key: Option<Vec<u64>>,
    stamp_matrix: bool,
    source_values: Vec<f64>,
    sources: Vec<usize>,
    storage_devices: Vec<usize>,
    time_sources: Vec<usize>,
    key_devices: Vec<usize>,
    rhs_devices: Vec<usize>,
    rhs_rows: Vec<usize>,
    forward_drops: Vec<(usize, usize, f64)>,
    /// Each storage device's companion in the current solve.
    companions: Vec<Option<Companion>>,
    /// The last stage's backward Euler history, from which an accepted
    /// solve commits each stored state.
    history: Vec<(f64, f64)>,
    /// The first stage of the last two-stage solve and its time, so a
    /// junction that conducts only inside the step is still found.
    stage_x: Vec<f64>,
    stage_end: Option<f64>,
    /// Variables an instantaneous solve keeps at their left limits.
    pinned: Vec<bool>,
    pin_values: Vec<f64>,
}

impl constitutive::Matrix for Rows {
    type Value = f64;

    fn add(&mut self, row: Node, col: Node, value: f64) {
        if self.stamp_matrix
            && let (Some(i), Some(j)) = (row, col)
        {
            self.a.add(i, j, value);
        }
    }

    fn rhs(&mut self, row: usize, value: f64) {
        self.b[row] = value;
    }
}

struct RhsOnly<'a>(&'a mut [f64]);

impl constitutive::Matrix for RhsOnly<'_> {
    type Value = f64;

    fn add(&mut self, _: Node, _: Node, _: f64) {}

    fn rhs(&mut self, row: usize, value: f64) {
        self.0[row] = value;
    }
}

impl RhsOnly<'_> {
    fn stamp(&mut self, d: &Device, sample: Sample, source_values: &[f64]) -> Result<(), Error> {
        if let Kind::SignalSource {
            input, gain, ramp, ..
        } = d.kind
        {
            self.0[d.branch()] = source_command(
                d,
                sample.time,
                gain * source_values[input] - ramp.at(sample.time),
            )?;
        } else {
            constitutive::assemble(self, d, sample);
        }
        Ok(())
    }
}

impl Rows {
    fn new(size: usize, step: f64, devices: &[Device]) -> Self {
        let sources = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d.kind, Kind::SignalSource { .. }).then_some(i))
            .collect();
        let forward_drops: Vec<_> = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| match d.kind {
                Kind::Diode(vf) if vf > 0. => Some((i, d.branch(), vf)),
                _ => None,
            })
            .collect();
        let rhs_devices: Vec<_> = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                matches!(
                    d.kind,
                    Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { .. } | Kind::Storage(_)
                )
                .then_some(i)
            })
            .collect();
        Self {
            a: factor::MatrixBuffer::new(size),
            b: vec![0.; size],
            x: vec![0.; size],
            gauges: Vec::new(),
            step,
            key: Vec::new(),
            factors: FactorCache::default(),
            instant_factors: FactorCache::default(),
            trial_factor: factor::Factors::default(),
            trial_key: None,
            stamp_matrix: true,
            source_values: Vec::new(),
            sources,
            storage_devices: devices
                .iter()
                .enumerate()
                .filter_map(|(i, d)| d.storage().is_some().then_some(i))
                .collect(),
            time_sources: devices
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    matches!(d.kind, Kind::Sine(..) | Kind::SignalSource { .. }).then_some(i)
                })
                .collect(),
            key_devices: devices
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    (d.storage().is_some() || d.mode_coefficient().is_some()).then_some(i)
                })
                .collect(),
            rhs_rows: rhs_devices
                .iter()
                .map(|&i| devices[i].branch())
                .chain(forward_drops.iter().map(|&(_, row, _)| row))
                .collect(),
            forward_drops,
            rhs_devices,
            companions: vec![None; devices.len()],
            history: vec![(0., 0.); devices.len()],
            stage_x: vec![0.; size],
            stage_end: None,
            pinned: Vec::new(),
            pin_values: Vec::new(),
        }
    }

    /// Keep the variables of blocks without a discontinuity at their left
    /// limits `x` in the following instantaneous solves.
    fn pin(&mut self, blocks: &Blocks, dirty: &[bool], x: &[f64]) {
        self.pinned.clear();
        self.pinned.extend(
            blocks
                .of_variable
                .iter()
                .map(|block| block.is_some_and(|b| !dirty[b])),
        );
        if self.pinned.contains(&true) {
            self.pin_values.clear();
            self.pin_values.extend_from_slice(x);
        } else {
            self.pinned.clear();
        }
    }

    fn unpin(&mut self) {
        self.pinned.clear();
    }

    /// Advance the stored state from `sample.interval_start` to `sample.time`.
    /// The default method is TR-BDF2. A restarting element takes two backward
    /// Euler stages instead: half steps if every element restarts, otherwise
    /// at the TR-BDF2 stage time so the other blocks keep their steps.
    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: IntegrationMethod,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        let sample = normalized_sample(sample, self.step);
        let cacheable = sample.h == self.step;
        let h = sample.h;
        let restarting = |s: &Storage| s.restart || s.slope.is_none();
        self.stage_end = None;
        if method == IntegrationMethod::BackwardEuler {
            for (companion, d) in self.companions.iter_mut().zip(devices) {
                *companion = d.storage().map(|s| Companion::euler(s.state, h));
            }
            return self.final_stage(devices, sample, cacheable, control);
        }
        let fraction = if self
            .storage_devices
            .iter()
            .all(|&i| restarting(&devices[i].storage().unwrap()))
        {
            0.5
        } else {
            GAMMA
        };
        let first = fraction * h;
        let mut uniform = fraction == GAMMA;
        for &i in &self.storage_devices {
            let s = devices[i].storage().unwrap();
            let trapezoidal = !restarting(&s);
            uniform &= trapezoidal;
            self.companions[i] = Some(Companion {
                state: s.state,
                h: first,
                trapezoidal,
            });
        }
        let stage = Sample {
            h: first,
            ..Sample::step(sample.interval_start + first, sample.interval_start)
        };
        let result = if uniform {
            self.stage::<true>(devices, stage, true, cacheable, false, control)
        } else {
            self.stage::<false>(devices, stage, true, cacheable, false, control)
        };
        result.map_err(|error| error.report(devices))?;
        self.stage_x.copy_from_slice(&self.x);
        self.stage_end = Some(stage.time);
        if uniform {
            return self.bdf2_stage(devices, sample, first, cacheable, control);
        }
        for &i in &self.storage_devices {
            let d = &devices[i];
            let storage = d.storage().unwrap();
            self.companions[i] = Some(if self.companions[i].unwrap().trapezoidal {
                Companion::euler(bdf2_history(d, storage, first * 0.5, &self.x), first * 0.5)
            } else {
                let reached = match storage.variable {
                    Variable::Current => self.x[d.branch()],
                    Variable::Voltage => storage.state + first * storage_slope(d, storage, &self.x),
                };
                Companion::euler(reached, h - first)
            });
        }
        self.final_stage(devices, sample, cacheable, control)
    }

    /// The search keeps this marker only while the origin, device modes,
    /// accepted storage and control inputs stay fixed. The same timestamp
    /// then leaves the same solution, stage values and commit history.
    fn solve_trial(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: IntegrationMethod,
        control: Option<&Control>,
        solved_at: &mut Option<u64>,
    ) -> Result<(), Error> {
        let at = Some(sample.time.to_bits());
        if *solved_at != at {
            self.solve(devices, sample, method, control)?;
            *solved_at = at;
        }
        Ok(())
    }

    fn final_stage(
        &mut self,
        devices: &[Device],
        sample: Sample,
        cacheable: bool,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        self.stage::<false>(devices, sample, true, cacheable, false, control)
            .map_err(|error| error.report(devices))?;
        for &i in &self.storage_devices {
            let companion = self.companions[i].unwrap();
            self.history[i] = (companion.state, companion.h);
        }
        Ok(())
    }

    /// The TR stage left the DC inputs and the factorization for this width
    /// in place. Overwrite only the time-dependent inputs and storage history.
    fn bdf2_stage(
        &mut self,
        devices: &[Device],
        sample: Sample,
        first: f64,
        cacheable: bool,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        if !self.sources.is_empty() {
            control
                .expect("compiled source inputs")
                .source_endpoint(sample.time, &mut self.source_values)?;
        }
        let mut rhs = RhsOnly(&mut self.b);
        for &i in &self.time_sources {
            rhs.stamp(&devices[i], sample, &self.source_values)?;
        }
        let width = first * 0.5;
        let stage = Sample { h: width, ..sample };
        for &i in &self.storage_devices {
            let d = &devices[i];
            let mut storage = d.storage().unwrap();
            storage.state = bdf2_history(d, storage, width, &self.x);
            storage.slope = None;
            constitutive::assemble_storage(&mut rhs, d, storage, stage);
            self.history[i] = (storage.state, width);
        }
        let factors = if cacheable {
            self.factors.entries[self.factors.recent]
                .1
                .as_ref()
                .expect("successful first stage")
        } else {
            &self.trial_factor
        };
        if !factors.apply_sparse(&self.b, &self.rhs_rows, &mut self.x) {
            return Err(non_finite_solve(sample.time));
        }
        Ok(())
    }

    /// Solve at `sample.time` with the storage held (`width` zero) or with a
    /// short backward Euler probe from the stored state.
    fn solve_instant(
        &mut self,
        devices: &[Device],
        source_sample: Sample,
        width: f64,
        control: Option<&Control>,
    ) -> Result<(), StageError> {
        for (companion, d) in self.companions.iter_mut().zip(devices) {
            *companion = d.storage().map(|s| Companion::euler(s.state, width));
        }
        // The companion width is independent of the source side. Preserve
        // the advancing endpoint inputs when testing a trial in an interval.
        self.stage::<false>(
            devices,
            Sample {
                h: width,
                ..Sample::step(source_sample.time, source_sample.time)
            },
            source_sample.time > source_sample.interval_start,
            true,
            true,
            control,
        )
    }

    /// One linear solve with the storage companions in `self.companions`.
    /// An instantaneous solve keeps the pinned variables.
    fn stage<const UNIFORM_TR: bool>(
        &mut self,
        devices: &[Device],
        sample: Sample,
        left_endpoint: bool,
        cacheable: bool,
        instant: bool,
        control: Option<&Control>,
    ) -> Result<(), StageError> {
        use constitutive::Matrix;
        let pinned = instant && !self.pinned.is_empty();
        // Topology, device order and gauges are fixed for these rows. The
        // changing matrix inputs are the companion widths, mode coefficients
        // and the set of pinned rows. Storage, source and pin values go in b.
        // Instantaneous entries use only BE companions, in a separate cache.
        self.key.clear();
        if UNIFORM_TR {
            let width = (sample.h * 0.5).to_bits();
            for &i in &self.key_devices {
                self.key
                    .push(devices[i].mode_coefficient().unwrap_or(width));
            }
        } else {
            for (d, companion) in devices.iter().zip(&self.companions) {
                if let Some(companion) = companion {
                    self.key.push(companion.width().to_bits());
                } else if let Some(bits) = d.mode_coefficient() {
                    self.key.push(bits);
                }
            }
        }
        if pinned {
            self.key.extend(self.pinned.iter().map(|&p| u64::from(p)));
        }
        let cache = if instant {
            &mut self.instant_factors
        } else {
            &mut self.factors
        };
        let cached = cacheable.then(|| cache.find(&self.key)).flatten();
        let reuse_trial = !cacheable && self.trial_key.as_ref() == Some(&self.key);
        self.stamp_matrix = cached.is_none() && !reuse_trial;
        self.b.fill(0.);
        // The conducting row is V(a) - V(k) - Ron * I = Vf, even on a cache hit.
        for &(i, row, vf) in &self.forward_drops {
            if devices[i].conducting {
                self.b[row] = vf;
            }
        }
        if self.stamp_matrix {
            self.a.clear();
        }
        if left_endpoint && !self.sources.is_empty() {
            control
                .expect("compiled source inputs")
                .source_endpoint(sample.time, &mut self.source_values)?;
        }
        let rhs_only = UNIFORM_TR && !self.stamp_matrix;
        let count = if rhs_only {
            self.rhs_devices.len()
        } else {
            devices.len()
        };
        for index in 0..count {
            if rhs_only {
                RhsOnly(&mut self.b).stamp(
                    &devices[self.rhs_devices[index]],
                    sample,
                    &self.source_values,
                )?;
                continue;
            }
            let i = index;
            let d = &devices[i];
            let companion = self.companions[i];
            if let Kind::SignalSource {
                input,
                gain,
                voltage,
                ramp,
            } = d.kind
            {
                let signal = if left_endpoint {
                    self.source_values[input]
                } else {
                    control.expect("compiled source inputs").signal_value(input)
                };
                let command = source_command(d, sample.time, gain * signal - ramp.at(sample.time))?;
                let branch = d.branch();
                let k = Some(branch);
                self.add(d.p, k, 1.);
                self.add(d.n, k, -1.);
                if voltage {
                    self.add(k, d.p, 1.);
                    self.add(k, d.n, -1.);
                } else {
                    self.add(k, k, 1.);
                }
                self.rhs(branch, command);
            } else if matches!(
                d.kind,
                Kind::Nmos(_) | Kind::Diode(_) | Kind::TimedSwitch(_)
            ) {
                if !self.stamp_matrix {
                    continue;
                }
                let k = Some(d.branch());
                self.add(d.p, k, 1.);
                self.add(d.n, k, -1.);
                let (voltage, current) = if d.driven || d.conducting {
                    let on = if d.series_resistance > 0. {
                        d.series_resistance
                    } else {
                        SWITCH_ON_OHMS
                    };
                    (1., -on)
                } else {
                    (-SWITCH_OFF_OHMS.recip(), 1.)
                };
                self.add(k, d.p, voltage);
                self.add(k, d.n, -voltage);
                self.add(k, k, current);
            } else if let (Some(companion), Some(mut storage)) = (companion, d.storage()) {
                storage.state = companion.state;
                if !companion.trapezoidal {
                    storage.slope = None;
                }
                let sample = Sample {
                    h: companion.h,
                    ..sample
                };
                constitutive::assemble_storage(self, d, storage, sample);
            } else {
                constitutive::assemble(self, d, sample);
            }
        }
        if pinned {
            for (i, _) in self.pinned.iter().enumerate().filter(|(_, p)| **p) {
                self.b[i] = self.pin_values[i];
            }
        }
        // Evaluate the RHS before returning even a cached failure, preserving
        // any input error that would have preceded the matrix diagnosis.
        let (cache, capacity) = if instant {
            (&mut self.instant_factors, INSTANT_CACHE_SIZE)
        } else {
            (&mut self.factors, FACTOR_CACHE_SIZE)
        };
        let factors = if let Some(index) = cached {
            cache.recent = index;
            cache.entries[index].1.as_ref()
        } else if reuse_trial {
            Ok(&self.trial_factor)
        } else {
            for &i in &self.gauges {
                self.a.set_gauge(i);
            }
            if pinned {
                for (i, _) in self.pinned.iter().enumerate().filter(|(_, p)| **p) {
                    self.a.set_gauge(i);
                }
            }
            self.trial_key = None;
            let built = self.trial_factor.build(&mut self.a);
            if cacheable {
                if !instant && let Err(column) = built {
                    return Err(StageError::Singular(column, sample));
                }
                if cache.entries.len() == capacity {
                    cache.entries.clear();
                }
                cache.recent = cache.entries.len();
                let entry = built.map(|()| std::mem::take(&mut self.trial_factor));
                cache.entries.push((self.key.clone(), entry));
                cache.entries[cache.recent].1.as_ref()
            } else {
                built.map_err(|column| StageError::Singular(column, sample))?;
                self.trial_key = Some(self.key.clone());
                Ok(&self.trial_factor)
            }
        }
        .map_err(|&column| StageError::Singular(column, sample))?;
        let ok = if UNIFORM_TR {
            factors.apply_sparse(&self.b, &self.rhs_rows, &mut self.x)
        } else {
            factors.apply(&self.b, &mut self.x)
        };
        if !ok {
            return Err(StageError::NonFinite(sample.time));
        }
        Ok(())
    }

    /// Commit the last advancing solve to the stored states and slopes.
    fn commit(&self, devices: &mut [Device]) {
        for (d, &(history, width)) in devices.iter_mut().zip(&self.history) {
            let Some(mut storage) = d.storage() else {
                continue;
            };
            let slope = storage_slope(d, storage, &self.x);
            storage.state = match storage.variable {
                Variable::Current => self.x[d.branch()],
                Variable::Voltage => history + width * slope,
            };
            storage.slope = Some(slope);
            d.kind = Kind::Storage(storage);
        }
    }
}

fn margin(d: &Device, x: &[f64]) -> Option<f64> {
    let (sign, vf) = passive_junction(d)?;
    Some(if d.conducting {
        sign * x[d.branch()]
    } else {
        vf - sign * d.voltage(x)
    })
}

fn margin_residual(d: &Device, x: &[f64]) -> Option<f64> {
    margin(d, x).map(|m| m - MARGIN_FLOOR)
}

fn invalid_margin(d: &Device, x: &[f64]) -> bool {
    margin_residual(d, x).is_some_and(|m| m < 0.)
}

fn instant(
    rows: &mut Rows,
    devices: &[Device],
    sample: Sample,
    step: f64,
    control: Option<&Control>,
) -> Result<bool, StageError> {
    rows.solve_instant(devices, sample, 0., control)
        .map(|_| false)
        .or_else(|_| {
            // A held-current cutset or a redundant held-voltage loop can leave
            // the instantaneous matrix singular. Read the limit with a positive
            // companion width, without committing any storage increment.
            rows.solve_instant(devices, sample, step * INSTANT_PROBE_FRACTION, control)
                .map(|_| true)
        })
}

fn accept_source_conflicts(
    devices: &mut [Device],
    solutions: [&[f64]; 2],
    at: f64,
    step: f64,
    warning: &mut Option<Warning>,
) -> bool {
    let width = step * INSTANT_PROBE_FRACTION;
    let widths = [width, width * STORAGE_PROBE_RATIO];
    let mut changed = Vec::new();
    for d in devices {
        let Some(mut storage) = d.storage() else {
            continue;
        };
        let branch = d.branch();
        // The BE companion gives the change in stored voltage, including
        // when series resistance makes the terminal voltage different.
        let [change, short_change] = std::array::from_fn(|i| match storage.variable {
            Variable::Current => solutions[i][branch] - storage.state,
            Variable::Voltage => widths[i] * (solutions[i][branch] / storage.scale),
        });
        let tolerance = 64. * f64::EPSILON * storage.state.abs().max(1.);
        // Regular motion shrinks with the probe width. Treat a change as a
        // jump only when it persists at the shorter width with similar size.
        if short_change.abs() <= tolerance
            || (change - short_change).abs() > short_change.abs() / 4.
        {
            continue;
        }
        changed.push(d.id.to_owned());
        if storage.variable == Variable::Current {
            // Use the accepted right-limit current as history so the first
            // outgoing BE interval does not integrate the jump a second time.
            storage.state = solutions[0][branch];
            d.kind = Kind::Storage(storage);
        }
    }
    if changed.is_empty() {
        return false;
    }
    warning.get_or_insert_with(|| Warning {
        code: "sourceStorageConflict".into(),
        basis: None,
        message: format!("Storage state changed discontinuously at {at} s. The voltage or current peak depends on the time step."),
        part_ids: changed,
        time_constant_s: Some(0.),
        frequency_hz: None,
        recommended_step_s: None,
        time_step_s: step,
    });
    true
}

fn resolve_modes(
    rows: &mut Rows,
    devices: &mut [Device],
    sample: Sample,
    step: f64,
    control: Option<&Control>,
) -> Result<bool, Error> {
    let fallback =
        instant(rows, devices, sample, step, control).map_err(|error| error.report(devices))?;
    if !devices.iter().any(|d| invalid_margin(d, &rows.x)) {
        return Ok(fallback);
    }
    let passive: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| passive_junction(d).map(|_| i))
        .collect();
    let mut seen = BTreeSet::new();
    let mut single = false;
    // Update bridge arms together until a mode repeats. Then release or
    // close one junction at a time, comparing violations in amperes.
    for _ in 0..4 * passive.len() {
        let mode: Vec<_> = passive.iter().map(|&i| devices[i].conducting).collect();
        if !seen.insert(mode.clone()) && !single {
            single = true;
            seen.clear();
            seen.insert(mode.clone());
        }
        if single {
            let pivot = passive
                .iter()
                .enumerate()
                .filter_map(|(bit, &i)| {
                    let device = &devices[i];
                    let violation = margin(device, &rows.x)?;
                    if violation >= MARGIN_FLOOR {
                        return None;
                    }
                    let mut next = mode.clone();
                    next[bit] ^= true;
                    if seen.contains(&next) {
                        return None;
                    }
                    let current = if device.conducting {
                        violation
                    } else {
                        violation / SWITCH_OFF_OHMS
                    };
                    Some((i, current))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = pivot else {
                break;
            };
            devices[i].conducting ^= true;
        } else {
            for &i in &passive {
                devices[i].conducting ^= invalid_margin(&devices[i], &rows.x);
            }
        }
        let fallback =
            instant(rows, devices, sample, step, control).map_err(|error| error.report(devices))?;
        if passive
            .iter()
            .all(|&i| !invalid_margin(&devices[i], &rows.x))
        {
            return Ok(fallback);
        }
    }
    let mut error = Error::new(
        "simulationFailed",
        format!("Switch mode iteration limit at {} s", sample.time),
    );
    error.target_id = passive
        .iter()
        .map(|&i| &devices[i])
        .find(|device| invalid_margin(device, &rows.x))
        .map(|device| device.id.into());
    Err(error)
}

// Keep opposite signs around the crossing. A secant probe near one
// endpoint steps far enough to close the bracket if the estimate is good.
fn bracket_root(
    mut lo: f64,
    mut hi: f64,
    mut before: f64,
    mut after: f64,
    width: f64,
    mut evaluate: impl FnMut(f64) -> Result<f64, Error>,
) -> Result<(f64, f64), Error> {
    let mut iteration = 0;
    while hi - lo > width && !same_clock_time(lo, hi) {
        iteration += 1;
        let fraction = before / (before - after);
        let offset = width * 0.25;
        let mid = if iteration % 3 != 0 && before >= 0. && fraction.is_finite() {
            (lo + (hi - lo) * fraction).clamp(lo + offset, hi - offset)
        } else {
            lo.midpoint(hi)
        };
        if mid <= lo || mid >= hi {
            break;
        }
        let value = evaluate(mid)?;
        if value >= 0. {
            lo = mid;
            before = value;
        } else {
            hi = mid;
            after = value;
        }
    }
    // Refine the switched side with one checked interpolation. This also
    // limits the current spike from a voltage overshoot at a clamp.
    let fraction = before / (before - after);
    if before >= 0. && fraction.is_finite() {
        let at = lo + (hi - lo) * (fraction + 0.01 * (1. - fraction));
        if at > lo && at < hi {
            let value = evaluate(at)?;
            if value < 0. {
                return Ok((at, value));
            }
        }
    }
    Ok((hi, after))
}

struct JunctionSearch {
    junctions: Vec<usize>,
    candidates: Vec<(usize, f64, f64)>,
}

/// Find the earliest loss of a mode that also fails the right-limit test.
/// Each junction gets one advancing bracket and at most one right-limit
/// bracket from the same accepted history, without accepting a rejected step.
fn crossing(
    search: &mut JunctionSearch,
    rows: &mut Rows,
    devices: &[Device],
    left: &[f64],
    start: f64,
    end: f64,
    method: IntegrationMethod,
    control: Option<&Control>,
    solved_at: &mut Option<u64>,
    mut right_margin: impl FnMut(&mut Rows, f64, usize) -> Result<f64, Error>,
) -> Result<Option<(f64, usize)>, Error> {
    // A junction may leave its mode inside the step and return by its end.
    // The first stage of the step is checked as well, earliest first.
    let stage = rows.stage_end.filter(|&t| t > start && t < end);
    let candidates = &mut search.candidates;
    candidates.clear();
    candidates.extend(search.junctions.iter().filter_map(|&i| {
        let d = &devices[i];
        stage
            .and_then(|t| {
                margin_residual(d, &rows.stage_x)
                    .filter(|&m| m < 0.)
                    .map(|m| (i, t, m))
            })
            .or_else(|| {
                margin_residual(d, &rows.x)
                    .filter(|&m| m < 0.)
                    .map(|m| (i, end, m))
            })
    }));
    if candidates.is_empty() {
        return Ok(None);
    }
    let mut first = None;
    // Within this search the accepted storage, switch modes and control
    // inputs are fixed. Identical time bits therefore give the same width,
    // source values and RHS. Only advancing margins read these saved x's.
    let mut probes: Vec<(u64, Vec<f64>)> = Vec::new();
    let mut candidates = candidates.iter().copied();
    while let Some((i, hi, after)) = candidates.next() {
        let device = &devices[i];
        let width = (rows.step * ROOT_STEP_FRACTION).min((end - start) / 16.);
        let (mut at, _) = bracket_root(
            start,
            hi,
            margin_residual(device, left).expect("passive junction"),
            after,
            width,
            |at| {
                let bits = at.to_bits();
                if let Some((_, x)) = probes.iter().find(|(key, _)| *key == bits) {
                    return Ok(margin_residual(device, x).expect("passive junction"));
                }
                rows.solve_trial(devices, Sample::step(at, start), method, control, solved_at)?;
                if candidates.len() > 0 {
                    probes.push((bits, rows.x.clone()));
                }
                Ok(margin_residual(device, &rows.x).expect("passive junction"))
            },
        )?;
        // The advancing solve proposes a root. The instantaneous solve must
        // also reject the old mode at the storage reached by that root.
        let mut test_right = |at| {
            rows.solve_trial(devices, Sample::step(at, start), method, control, solved_at)?;
            right_margin(rows, at, i)
        };
        let before = test_right(at)?;
        if before >= 0. {
            if at == end {
                continue;
            }
            let after = test_right(end)?;
            if after >= 0. {
                continue;
            }
            (at, _) = bracket_root(at, end, before, after, width, test_right)?;
        }
        if first.is_none_or(|(earlier, _)| at < earlier) {
            first = Some((at, i));
        }
    }
    if first.is_none() {
        // The caller still needs the original advancing endpoint.
        rows.solve_trial(
            devices,
            Sample::step(end, start),
            method,
            control,
            solved_at,
        )?;
    }
    Ok(first)
}

// A trial electrically advances from the accepted storage at `origin` while
// the cloned controller measures its interval from the last control boundary.
// `left` is the solution at `start`. Only comparators that drive the power
// stage (`power`) or only observers (`!power`) are searched.
type ComparatorCandidate = (usize, usize, bool, f64, f64);

fn comparator_edges<'a>(
    control: &Control<'a>,
    trial: &mut Control<'a>,
    start_control: f64,
    devices: &[Device<'a>],
    rows: &mut Rows,
    left: &[f64],
    origin: f64,
    start: f64,
    end: f64,
    method: IntegrationMethod,
    power: bool,
    crossings: &mut Vec<ComparatorEdge>,
    differences: &mut [f64],
    candidates: &mut Vec<ComparatorCandidate>,
    solved_at: &mut Option<u64>,
) -> Result<f64, Error> {
    let mut differences_at = |at, x: &[f64], differences: &mut [f64]| {
        trial.reset_trial(control);
        trial.trial_differences(
            at,
            at - start_control,
            read_for_devices(devices, x),
            differences,
        )
    };
    differences_at(end, &rows.x, differences)?;
    let mut first = end;
    // Root probes write scratch differences. Read the candidate set from
    // the common endpoint before starting any root probe.
    candidates.clear();
    for (index, (&output, &difference)) in control
        .comparator_outputs()
        .iter()
        .zip(differences.iter())
        .enumerate()
        .filter(|(_, (output, _))| control.drives_power(**output) == power)
    {
        let high = control.gate_high("comparator", output, start)?;
        if difference != 0. && (difference > 0.) != high {
            candidates.push((index, output, high, difference, 0.));
        }
    }
    if !candidates.is_empty() {
        differences_at(start, left, differences)?;
        for (index, _, _, _, before) in &mut *candidates {
            *before = differences[*index];
        }
    }
    let electrical = control.has_electrical_sensors();
    // A signal-only probe needs no MNA solve. Keep its narrow pulse and
    // sampler ordering resolution.
    let width = if electrical {
        rows.step * ROOT_STEP_FRACTION
    } else {
        ROOT_TIME_TOLERANCE
    }
    .min((end - start) / 16.);
    for &(index, output, high, after, before) in candidates.iter() {
        let sign = if high { 1. } else { -1. };
        let (hi, after) = bracket_root(start, end, sign * before, sign * after, width, |at| {
            if electrical {
                rows.solve_trial(
                    devices,
                    Sample::step(at, origin),
                    method,
                    Some(control),
                    solved_at,
                )?;
            }
            differences_at(at, &rows.x, differences)?;
            Ok(sign * differences[index])
        })?;
        save_comparator_edge(
            &mut first,
            crossings,
            hi,
            ComparatorEdge {
                output,
                high: !high,
                difference: sign * after,
            },
        );
    }
    Ok(first)
}

fn observe_duty(trace: Option<&mut CommandTrace<'_>>, id: &str, time: f64, duty: f64) {
    if let Some(trace) = trace
        && trace.pin.strip_suffix(".duty") == Some(id)
    {
        trace.record(time, duty);
    }
}

/// Evaluate observation events in `(time, end]` from the accepted storage at
/// `time`. Each event solves the electrical trial and the cloned controller at
/// its own instant, then keeps only what that event changed. Observer
/// comparator crossings are found the same way. Events at a closing control
/// boundary are left to that boundary, with their comparator edges.
#[allow(clippy::too_many_arguments)]
fn observe_interval<'a>(
    control: &mut Control<'a>,
    mut search: Option<&mut Control<'a>>,
    differences: &mut [f64],
    candidates: &mut Vec<ComparatorCandidate>,
    devices: &[Device<'a>],
    clocks: &mut [Clock<'a>],
    physical: &[bool],
    rows: &mut Rows,
    probe_rows: &mut Rows,
    left: &[f64],
    accepted: &[f64],
    control_time: f64,
    time: f64,
    end: f64,
    closes: bool,
    method: IntegrationMethod,
    endpoint_edges: &mut Vec<ComparatorEdge>,
    probes: &[(usize, RecordQuantity)],
    record_from: Option<f64>,
    mut command: Option<&mut CommandTrace<'_>>,
    wave: &mut Waveform,
) -> Result<(), Error> {
    let monitor = control.has_monitor();
    let mut cursor = time;
    let mut cursor_x = left.to_vec();
    let mut edges = Vec::new();
    loop {
        let event = clocks
            .iter()
            .zip(physical)
            .filter(|(_, physical)| !**physical)
            .map(|(clock, _)| clock.next_edge(cursor))
            .fold(control.next_event(cursor, false), f64::min);
        let due = event < end || same_clock_time(event, end);
        if !due && !monitor {
            return Ok(());
        }
        let mut next = if due && !same_clock_time(event, end) {
            event
        } else {
            end
        };
        if next <= cursor {
            return Err(
                Error::new("simulationFailed", "Observation below clock resolution").with_hint(
                    "Check the sample frequencies and offsets on recorded control paths.",
                ),
            );
        }
        // Copying the accepted endpoint does not install its stage history.
        // Observer updates can also change the input between iterations.
        let mut solved_at = None;
        if next == end {
            rows.x.copy_from_slice(accepted);
        } else {
            rows.solve_trial(
                devices,
                Sample::step(next, time),
                method,
                Some(control),
                &mut solved_at,
            )?;
        }
        edges.clear();
        if monitor {
            let search = search.as_deref_mut().expect("observer comparator search");
            let found = comparator_edges(
                control,
                search,
                control_time,
                devices,
                rows,
                &cursor_x,
                time,
                cursor,
                next,
                method,
                false,
                &mut edges,
                differences,
                candidates,
                &mut solved_at,
            )?;
            if edges.is_empty() && !due {
                return Ok(());
            }
            if found != next || !edges.is_empty() && control.has_electrical_sensors() {
                next = found;
                rows.solve_trial(
                    devices,
                    Sample::step(next, time),
                    method,
                    Some(control),
                    &mut solved_at,
                )?;
            }
        }
        let last = same_clock_time(next, end);
        if last && closes {
            endpoint_edges.append(&mut edges);
            return Ok(());
        }
        let record = record_from.is_some_and(|start| next >= start);
        let read = read_for_devices(devices, &rows.x);
        if record {
            push_row(wave, devices, probes, Some(control), next, &rows.x)?;
        }
        let mut trial = control.clone();
        trial.take_scratch(control);
        for (clock, &physical) in clocks.iter().zip(physical) {
            if !physical && clock.sampled.is_some() && clock.cycle_starts_at(next) {
                trial.preserve_pwm_inputs(clock.id, next, next - control_time, &read)?;
            }
        }
        trial.capture(next, next - control_time, false, &read)?;
        let mut probe = |c: &Control<'_>, output, at| {
            c.right_comparator_level(output, at, end, clocks, |t| {
                probe_rows.solve(devices, Sample::step(t, time), method, Some(c))?;
                c.probe_comparator(
                    output,
                    at,
                    t,
                    false,
                    &mut read_for_devices(devices, &probe_rows.x),
                )
            })
        };
        trial.observe(next, next - control_time, &edges, clocks, &mut probe, &read)?;
        let mut latched = false;
        for (clock, &physical) in clocks.iter_mut().zip(physical) {
            if physical || clock.sampled.is_none() {
                continue;
            }
            let duty = trial.duty(clock.output);
            let (_, cycle) = clock.advance(next, duty);
            if let Some(cycle) = cycle {
                trial.latch_pwm(clock.id, cycle, clock.pulse.frequency, duty);
                observe_duty(command.as_deref_mut(), clock.id, next, duty);
                latched = true;
            }
        }
        if latched {
            trial.capture_after_latch(next, false, &read)?;
        }
        // Only the event's own observer outputs carry forward, and the row
        // shows those. Other controls stay at their accepted values, so a
        // continuous signal does not step back at the next boundary.
        control.take_scratch(&mut trial);
        let held = record.then(|| control.recorded_values(next).collect::<Vec<_>>());
        control.retain_observation_event(&trial, cursor, next);
        if let Some(held) = held
            && control.recorded_values(next).ne(held)
        {
            push_row(wave, devices, probes, Some(control), next, &rows.x)?;
        }
        if last {
            return Ok(());
        }
        cursor = next;
        cursor_x.copy_from_slice(&rows.x);
    }
}

/// Apply the commands that a control boundary at `time` computed to the
/// signal sources. A change made by time functions and by outputs that
/// change at their own instants (PWM, comparator, sampler, clocked blocks,
/// and the direct feedthrough of what they drive) steps the source and
/// restarts the blocks it drives. A change made by sensors and continuous
/// controller states reaches the source linearly at the next grid time
/// `end`, whatever happens electrically in between.
fn update_commands(
    devices: &mut [Device],
    sources: &[usize],
    blocks: &Blocks,
    control: &Control,
    held: &[f64],
    (time, end): (f64, f64),
    commands: &mut [Vec<f64>; 2],
    dirty: &mut [bool],
) -> Result<(), Error> {
    if sources.is_empty() {
        return Ok(());
    }
    control.stepped_values(time, held, commands)?;
    let [left, stepped] = commands;
    for &i in sources {
        let Kind::SignalSource {
            input,
            gain,
            ref mut ramp,
            ..
        } = devices[i].kind
        else {
            unreachable!("signal source")
        };
        if stepped[input] != left[input] {
            for &block in &blocks.of_command[i] {
                dirty[block] = true;
            }
        }
        *ramp = CommandRamp {
            remaining: ramp.at(time) + gain * (control.signal_value(input) - stepped[input]),
            start: time,
            end,
        };
    }
    Ok(())
}

type ResultWave = (Waveform, Vec<Warning>, IntegrationStep);

/// A committed left limit. Matrix factors, comparator trials and observation
/// scratch are not part of the accepted state.
#[derive(Clone)]
struct State<'a> {
    document: &'a Document,
    has_signal_probes: bool,
    devices: Vec<Device<'a>>,
    control: Option<Control<'a>>,
    clocks: Vec<Clock<'a>>,
    phase_shift: Vec<(&'a str, usize, phase_shift_pwm::PhaseShiftPwm)>,
    integration: IntegrationStep,
    divisions: u64,
    gauges: Vec<usize>,
    x: Vec<f64>,
    time: f64,
    tick: u64,
    control_time: f64,
    boundary: bool,
    natural: Option<usize>,
    crossings: Vec<ComparatorEdge>,
    restart_until: Vec<f64>,
    source_warning: Option<Warning>,
    coarse_step: Option<Warning>,
    unchecked_divisions: Vec<usize>,
    division_warnings: Vec<Warning>,
}

pub struct BranchPoint<'a> {
    // ScalarEvaluator has thread-local mutable scratch. Lock just while
    // cloning, then solve independently without holding the lock.
    state: std::sync::Mutex<State<'a>>,
    before: Vec<Warning>,
    wave: Waveform,
}

impl<'a> BranchPoint<'a> {
    /// The common input is the validated, expanded circuit from the batch.
    pub fn solve(
        document: &'a Document,
        until: f64,
        stop: impl FnMut(f64) -> bool,
    ) -> Result<Self, Error> {
        let state = initial(document.numeric(), None)?;
        let tick = branch_tick(until, document.stop_time_s(), &state.integration)?;
        let (state, wave) = advance(state, None, Some(tick), None, stop)?;
        let before = source_paths(&state.devices, state.integration.applied_s);
        Ok(Self {
            state: std::sync::Mutex::new(state),
            before,
            wave,
        })
    }

    pub fn resume(
        &self,
        changes: &crate::circuit::batch::Resistances,
        stop: impl FnMut(f64) -> bool,
    ) -> Result<ResultWave, Error> {
        let state = self.state.lock().unwrap().clone();
        let (wave, mut warnings, integration) = finish(advance(
            state,
            Some((&self.wave, &changes.0)),
            None,
            None,
            stop,
        )?);
        for warning in self.before.iter().rev() {
            if !warnings.contains(warning) {
                warnings.insert(0, warning.clone());
            }
        }
        Ok((wave, warnings, integration))
    }
}

fn finish((state, wave): (State<'_>, Waveform)) -> ResultWave {
    let State {
        devices,
        integration,
        source_warning,
        coarse_step,
        division_warnings,
        ..
    } = state;
    let mut warnings = source_paths(&devices, integration.applied_s);
    warnings.extend(source_warning);
    warnings.extend(coarse_step);
    warnings.extend(division_warnings);
    (wave, warnings, integration)
}

pub(crate) fn branch_tick(
    until: f64,
    stop: f64,
    integration: &IntegrationStep,
) -> Result<u64, Error> {
    let tick = (until / integration.applied_s).round() as u64;
    let at = tick as f64 * integration.applied_s;
    if tick == 0 || !same_clock_time(at, until) || at >= stop || same_clock_time(at, stop) {
        return Err(Error::new(
            "invalidRequest",
            "commonUntil_s must be on the applied integration grid strictly between zero and stopTime_s",
        ));
    }
    Ok(tick)
}

pub(super) fn simulate(
    document: &Document,
    injection: Option<AcInjection<'_>>,
    command: Option<&mut CommandTrace<'_>>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<ResultWave, Error> {
    let mut state = initial(document, injection)?;
    if let Some(reader) = command.as_ref().and_then(|t| t.inner_pi)
        && let (Some(c), Some(tone)) = (&mut state.control, injection)
    {
        c.watch_command(reader, tone.block_id);
    }
    advance(state, None, None, command, should_stop).map(finish)
}

fn initial<'a>(
    document: &'a Document,
    injection: Option<AcInjection<'_>>,
) -> Result<State<'a>, Error> {
    let settings = &document.circuit().simulation;
    let connections = document.circuit().connections();
    let signal_probes = connections.signal_probes();
    let mut control = Control::compile_for_run(document, &connections, &signal_probes, injection)?;
    let super::assemble::Assembly {
        devices,
        size,
        clocks,
        gauges,
    } = assemble(document, &connections, &signal_probes, control.as_ref())?;
    if let Some(c) = &mut control {
        c.bind_sensor_devices(&devices[..sensor_device_count(&devices)]);
    }
    let (integration, divisions) =
        IntegrationStep::from_control(settings.time_step_s, control.as_ref());
    let step = integration.applied_s;
    let coarse_step = coarse_step_warning(document, control.as_ref(), &devices, step);
    let phase_shift = document
        .control_parts()
        .filter(|(_, part)| part.kind == PHASE_SHIFT_PWM_KIND)
        .map(|(id, part)| {
            let output = control
                .as_ref()
                .expect("PWM is a control block")
                .output_index(id);
            (id, output, phase_shift_pwm::PhaseShiftPwm::new(part))
        })
        .collect::<Vec<_>>();
    let unchecked_divisions = control
        .as_ref()
        .map(Control::division_candidates)
        .unwrap_or_default();

    Ok(State {
        document,
        has_signal_probes: !signal_probes.is_empty(),
        devices,
        control,
        clocks,
        phase_shift,
        integration,
        divisions,
        gauges,
        x: vec![0.; size],
        time: 0.,
        tick: 1,
        control_time: 0.,
        boundary: true,
        natural: None,
        crossings: vec![],
        restart_until: vec![],
        source_warning: None,
        coarse_step,
        unchecked_divisions,
        division_warnings: vec![],
    })
}

fn advance<'a>(
    state: State<'a>,
    resume: Option<(&Waveform, &BTreeMap<String, f64>)>,
    until: Option<u64>,
    mut command: Option<&mut CommandTrace<'_>>,
    mut should_stop: impl FnMut(f64) -> bool,
) -> Result<(State<'a>, Waveform), Error> {
    let State {
        document,
        has_signal_probes,
        mut devices,
        mut control,
        mut clocks,
        mut phase_shift,
        integration,
        divisions,
        gauges,
        x,
        mut time,
        mut tick,
        mut control_time,
        mut boundary,
        mut natural,
        mut crossings,
        mut restart_until,
        mut source_warning,
        coarse_step,
        mut unchecked_divisions,
        mut division_warnings,
    } = state;
    let size = x.len();
    let step = integration.applied_s;
    let settings = &document.circuit().simulation;
    let base_method = settings.integration_method;
    let stop = settings.stop_time_s;
    let output_start = document.output_start_s();
    let grid_time = |tick: u64| {
        if tick % divisions == 0 {
            (tick / divisions) as f64 * settings.time_step_s
        } else {
            tick as f64 * step
        }
    };
    let stride = settings
        .output_step_s
        .map(|output| ((output / settings.time_step_s).round() as u64).saturating_mul(divisions));
    let record = |tick, at| {
        at >= output_start
            && (at == stop
                || stride.is_none_or(|stride| {
                    same_clock_time(at, grid_time(tick)) && tick % stride == 0
                }))
    };
    let probes = devices
        .iter()
        .enumerate()
        .flat_map(|(i, d)| {
            [RecordQuantity::Voltage, RecordQuantity::Current]
                .into_iter()
                .filter(move |&q| d.record.enabled(q))
                .map(move |q| (i, q))
        })
        .collect::<Vec<_>>();
    let switches = devices
        .iter()
        .filter_map(|d| match d.kind {
            Kind::TimedSwitch(switch) => Some(switch),
            _ => None,
        })
        .collect::<Vec<_>>();
    let resistors = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match d.kind {
            Kind::Resistance {
                input: Some(input), ..
            } => Some((i, input)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let sampled = clocks
        .iter()
        .enumerate()
        .filter(|(_, c)| c.sampled.is_some())
        .map(|(i, c)| (c.id, i, c.output))
        .collect::<Vec<_>>();
    let digital = clocks
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.digital.is_some().then_some(i))
        .collect::<Vec<_>>();
    // Clocks that only reach observers are observation events, evaluated
    // from the accepted state without splitting the step.
    let physical = clocks
        .iter()
        .map(|c| {
            control
                .as_ref()
                .is_none_or(|control| control.drives_power(c.output))
        })
        .collect::<Vec<_>>();
    let observing = control
        .as_ref()
        .is_some_and(Control::has_observation_events);

    let mut changes = None;
    let mut wave = if let Some((prefix, values)) = resume {
        changes = Some(values);
        prefix
            .branch()
            .map_err(|e| Error::new("ioError", e.to_string()))?
    } else {
        let channels = probes.iter().map(|&(i, q)| {
            let unit = q.unit();
            Channel {
                name: Channel::part_name(devices[i].id, unit),
                unit: unit.into(),
            }
        });
        let mut wave = Waveform::new(channels.chain(control.iter().flat_map(Control::channels)));
        check_channel_names(&wave, has_signal_probes)?;
        let output_step = step * stride.unwrap_or(1).max(1) as f64;
        wave.reserve_rows((((stop - output_start) / output_step) as usize).saturating_add(1));

        wave
    };
    let mut rows = Rows::new(size, step, &devices);
    rows.x = x;
    rows.gauges = gauges;
    let mut probe_rows = Rows::new(size, step, &devices);
    probe_rows.gauges.clone_from(&rows.gauges);
    let mut probe_devices = devices.clone();
    let blocks = Blocks::new(&devices, size);
    // Each block integrates with backward Euler until its restart time.
    restart_until.resize(blocks.count, 0.);
    let mut dirty = vec![false; blocks.count];
    let mut held = Vec::new();
    let mut commands = [Vec::new(), Vec::new()];
    let mut pending = Vec::new();
    if time == 0. {
        if let Some(c) = &mut control {
            for clock in clocks.iter().filter(|c| c.digital.is_none()) {
                c.set_pwm_output(clock.output, clock.is_high(0.));
            }
            c.prepare_initial(step.min(stop), &clocks)?;
            update_comparator_gates(&mut devices, c, 0.)?;
            for &(id, index, output) in &sampled {
                if c.initially_known(output) {
                    let duty = c.duty(output);
                    clocks[index].latch_initial(duty);
                    observe_duty(command.as_deref_mut(), id, 0., duty);
                    c.latch_pwm(id, 0, clocks[index].pulse.frequency, duty);
                    c.set_pwm_output(output, clocks[index].is_high(0.));
                } else {
                    pending.push((id, index, output));
                }
            }
            update_resistances(&mut devices, &resistors, c, 0., true, |_| {})?;
            hold_unknown_inverted_gates(&mut devices, c, &pending);
        }
        update_drives(&mut devices, &clocks, Sample::step(0., 0.), |_| {});
        resolve_modes(
            &mut rows,
            &mut devices,
            Sample::step(0., 0.),
            step,
            control.as_ref(),
        )?;
    }
    // Only diodes and MOSFET body diodes can produce a passive margin.
    // Their order is fixed; margin_residual still checks the current drive.
    let mut junction_search = JunctionSearch {
        junctions: devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d.kind, Kind::Diode(_) | Kind::Nmos(_)).then_some(i))
            .collect(),
        candidates: Vec::new(),
    };
    let mut candidates = Vec::new();
    let mut trial = control
        .as_ref()
        .filter(|c| !c.comparator_outputs().is_empty())
        .cloned();
    let mut differences = vec![0.; trial.as_ref().map_or(0, |c| c.comparator_outputs().len())];
    let mut reuse_trial = false;
    let mut left = vec![0.; size];
    let mut modes = Vec::new();
    let mut observe_rows = None;
    let next_pwm_edge = |timers: &[(_, _, phase_shift_pwm::PhaseShiftPwm)]| {
        timers
            .iter()
            .map(|(_, _, timer)| timer.next_edge())
            .fold(f64::INFINITY, f64::min)
    };
    loop {
        if should_stop(time) {
            return Err(Error::new("simulationCanceled", "Simulation canceled"));
        }
        let grid = grid_time(tick);
        let on_grid = same_clock_time(grid, time);
        // Stop after commit and before recording or sampling this boundary.
        if until == Some(tick) && on_grid {
            break;
        }
        let left_recorded = time != 0. && (boundary || natural.is_some()) && record(tick, time);
        if left_recorded {
            push_row(
                &mut wave,
                &devices,
                &probes,
                control.as_ref(),
                time,
                &rows.x,
            )?;
        }
        dirty.fill(time == 0.);
        let mut control_changed = false;
        if boundary && let Some(c) = &mut control {
            held.clear();
            held.extend_from_slice(c.values());
            let read = read_for_devices(&devices, &rows.x);
            let probe_end = grid_time(tick + u64::from(on_grid));
            let mut probe = |c: &Control<'_>, output, start| {
                c.right_comparator_level(output, start, probe_end, &clocks, |at| {
                    probe_rows.solve(&devices, Sample::step(at, start), base_method, Some(c))?;
                    c.probe_comparator(
                        output,
                        start,
                        at,
                        time == 0.,
                        &mut read_for_devices(&devices, &probe_rows.x),
                    )
                })
            };
            if time == 0. {
                for &(id, _, _) in &pending {
                    c.preserve_pwm_inputs(id, 0., 0., &read)?;
                }
                c.capture(0., 0., false, &read)?;
                c.finish_initial(&clocks, &mut probe, read)?;
                for &(id, index, output) in &pending {
                    let duty = c.duty(output);
                    clocks[index].latch_initial(duty);
                    observe_duty(command.as_deref_mut(), id, 0., duty);
                    c.latch_pwm(id, 0, clocks[index].pulse.frequency, duty);
                    c.set_pwm_output(output, clocks[index].is_high(0.));
                }
                release_held_gates(&mut devices);
            } else {
                for &(id, index, _) in &sampled {
                    if clocks[index].cycle_starts_at(time) {
                        c.preserve_pwm_inputs(id, time, time - control_time, &read)?;
                    }
                }
                control_changed |= c.capture(time, time - control_time, time == stop, &read)?;
                control_changed |= c.run_step(
                    &clocks,
                    time,
                    time - control_time,
                    time == stop,
                    &crossings,
                    Some(&mut probe),
                    trial.as_ref().filter(|_| reuse_trial),
                    read,
                )?;
            }
            let mut latched = time == 0.;
            if time > 0. {
                for &(id, index, output) in &sampled {
                    let clock = &mut clocks[index];
                    let duty = c.duty(output);
                    if let Some(cycle) = clock.advance(time, duty).1 {
                        c.latch_pwm(id, cycle, clock.pulse.frequency, duty);
                        observe_duty(command.as_deref_mut(), id, time, duty);
                        latched = true;
                    }
                }
            }
            for &index in &digital {
                control_changed |= advance_digital(&mut clocks[index], c, time, time == stop)?.1;
            }
            for (id, output, timer) in &mut phase_shift {
                let at = timer.next_edge();
                if at <= time || same_clock_time(at, time) {
                    let inputs = timer.cycle_due(time).then(|| c.phase_shift_inputs(*output));
                    let gates = timer.advance(id, time, inputs, command.as_deref_mut())?;
                    control_changed |= c.set_phase_shift_outputs(*output, gates, time == stop);
                }
            }
            if latched {
                control_changed |=
                    c.capture_after_latch(time, time == stop, read_for_devices(&devices, &rows.x))?;
            }
            if let Some(trace) = &mut command
                && let Some(value) = c.take_command_read()
            {
                trace.record(time, value);
            }
            update_comparator_gates(&mut devices, c, time)?;
            update_resistances(&mut devices, &resistors, c, time, false, |i| {
                dirty[blocks.of_device[i]] = true;
            })?;
            if time > 0. {
                let end = grid_time(tick + u64::from(on_grid));
                update_commands(
                    &mut devices,
                    &rows.sources,
                    &blocks,
                    c,
                    &held,
                    (time, end),
                    &mut commands,
                    &mut dirty,
                )?;
            }
            if !unchecked_divisions.is_empty() {
                unchecked_divisions.retain(|&index| {
                    if let Some(warning) = c.division_warning(index, time, step) {
                        division_warnings.push(warning);
                        return false;
                    }
                    true
                });
            }
            control_time = time;
        }
        if let Some(values) = changes.take() {
            for (i, d) in devices.iter_mut().enumerate() {
                if let Kind::Resistance { ohms, input: None } = &mut d.kind
                    && let Some(&next) = values.get(d.id)
                    && *ohms != next
                {
                    *ohms = next;
                    dirty[blocks.of_device[i]] = true;
                }
            }
            // A right-comparator probe above may already have factored the
            // old load. Fixed resistances are absent from the cache key.
            probe_rows = Rows::new(size, step, &devices);
            probe_rows.gauges.clone_from(&rows.gauges);
        }
        if let Some(i) = natural {
            devices[i].conducting ^= true;
            dirty[blocks.of_device[i]] = true;
        }
        let reserved = next_discontinuity(time, &clocks, &physical, &switches, control.as_ref())
            .min(next_pwm_edge(&phase_shift));
        if boundary || natural.is_some() {
            let right = time.midpoint(reserved.min(grid_time(tick + u64::from(on_grid))));
            update_drives(
                &mut devices,
                &clocks,
                Sample {
                    interior: right,
                    ..Sample::step(time, time)
                },
                |i| dirty[blocks.of_device[i]] = true,
            );
        }
        let switching = dirty.contains(&true);
        if switching {
            // A control boundary has committed its right-side values. A
            // natural edge inside that interval still uses the endpoint
            // inputs from the advancing solve.
            let sample = Sample {
                interval_start: if boundary { time } else { control_time },
                ..Sample::step(time, time)
            };
            // The instantaneous solve gives the right limit and the modes
            // of the blocks with a discontinuity. The others continue from
            // their left limits, so their states and slopes stay as they are.
            left.copy_from_slice(&rows.x);
            let fallback = loop {
                if time > 0. {
                    rows.pin(&blocks, &dirty, &left);
                }
                modes.clear();
                modes.extend(devices.iter().map(|d| d.conducting));
                let fallback =
                    resolve_modes(&mut rows, &mut devices, sample, step, control.as_ref())?;
                let mut grown = false;
                for (i, (d, &was)) in devices.iter().zip(&modes).enumerate() {
                    let block = blocks.of_device[i];
                    if d.conducting != was && !dirty[block] {
                        dirty[block] = true;
                        grown = true;
                    }
                }
                if !grown {
                    break fallback;
                }
            };
            if fallback && !rows.sources.is_empty() {
                probe_rows.pinned.clone_from(&rows.pinned);
                probe_rows.pin_values.clone_from(&rows.pin_values);
                if probe_rows
                    .solve_instant(
                        &devices,
                        sample,
                        step * INSTANT_PROBE_FRACTION * STORAGE_PROBE_RATIO,
                        control.as_ref(),
                    )
                    .is_ok()
                {
                    accept_source_conflicts(
                        &mut devices,
                        [&rows.x, &probe_rows.x],
                        time,
                        step,
                        &mut source_warning,
                    );
                }
                probe_rows.unpin();
            }
            rows.unpin();
            for (until, _) in restart_until.iter_mut().zip(&dirty).filter(|(_, d)| **d) {
                *until = time + step;
            }
        }
        if (time == 0. && output_start == 0.) || left_recorded && (switching || control_changed) {
            push_row(
                &mut wave,
                &devices,
                &probes,
                control.as_ref(),
                time,
                &rows.x,
            )?;
        }
        if time == stop {
            break;
        }
        if on_grid {
            tick += 1;
        }
        let grid = grid_time(tick);
        let boundary_end = grid.min(stop);
        let mut end = if same_clock_time(boundary_end, reserved) {
            boundary_end
        } else {
            boundary_end.min(reserved)
        };
        if same_clock_time(end, stop) {
            end = stop;
        }
        // A restart lasts one integration step of elapsed time. If it ends
        // inside this interval, stop there and continue with TR-BDF2.
        let restart_end = restart_until
            .iter()
            .copied()
            .filter(|&until| {
                base_method != IntegrationMethod::BackwardEuler
                    && until > time
                    && until < end
                    && !same_clock_time(until, time)
                    && !same_clock_time(until, end)
            })
            .fold(f64::INFINITY, f64::min);
        let (target, method) = (end.min(restart_end), base_method);
        if target <= time {
            return Err(Error::new(
                "simulationFailed",
                format!("Non-advancing grid or control clock at {time} s"),
            ));
        }
        // Grid or control boundaries may split a restart into smaller
        // intervals.
        for (d, &block) in devices.iter_mut().zip(&blocks.of_device) {
            if let Kind::Storage(storage) = &mut d.kind {
                let until = restart_until[block];
                storage.restart = time < until && !same_clock_time(time, until);
            }
        }
        left.copy_from_slice(&rows.x);
        rows.solve(
            &devices,
            Sample::step(target, time),
            method,
            control.as_ref(),
        )?;
        let mut solved_at = Some(target.to_bits());
        let right_margin = |rows: &mut Rows, at, i: usize| {
            let sample = normalized_sample(Sample::step(at, time), step);
            probe_devices.clone_from_slice(&devices);
            rows.commit(&mut probe_devices);
            // An unsolvable old mode cannot veto a transition. The
            // resolver still checks the proposed mode after the edge.
            Ok(instant(
                &mut probe_rows,
                &probe_devices,
                sample,
                step,
                control.as_ref(),
            )
            .map_or(f64::NEG_INFINITY, |_| {
                margin_residual(&probe_devices[i], &probe_rows.x).expect("passive junction")
            }))
        };
        let crossing = crossing(
            &mut junction_search,
            &mut rows,
            &devices,
            &left,
            time,
            target,
            method,
            control.as_ref(),
            &mut solved_at,
            right_margin,
        )?;
        let mut at = crossing.map_or(target, |(at, _)| at);
        if crossing.is_some() {
            rows.solve_trial(
                &devices,
                Sample::step(at, time),
                method,
                control.as_ref(),
                &mut solved_at,
            )?;
        }
        let prior_endpoint = at;
        crossings.clear();
        if let (Some(c), Some(trial)) = (&control, &mut trial) {
            at = comparator_edges(
                c,
                trial,
                control_time,
                &devices,
                &mut rows,
                &left,
                time,
                time,
                at,
                method,
                true,
                &mut crossings,
                &mut differences,
                &mut candidates,
                &mut solved_at,
            )?;
        }
        natural = crossing.filter(|(root, _)| *root == at).map(|(_, i)| i);
        if at != prior_endpoint
            || !crossings.is_empty()
                && control
                    .as_ref()
                    .is_some_and(Control::has_electrical_sensors)
        {
            rows.solve_trial(
                &devices,
                Sample::step(at, time),
                method,
                control.as_ref(),
                &mut solved_at,
            )?;
        }
        let closes = !crossings.is_empty() || at == end || same_clock_time(at, grid);
        // Only an untouched endpoint trial can serve the next acceptance.
        // Exclude discontinuous time sources, samplers, local clocks, PWM
        // and switch events, and intervals with any active local restart.
        reuse_trial = trial.is_some()
            && closes
            && !observing
            && at == prior_endpoint
            && crossing.is_none()
            && crossings.is_empty()
            && at < reserved
            && !same_clock_time(at, reserved)
            && !restart_until
                .iter()
                .any(|&until| time < until && !same_clock_time(time, until))
            && control.as_ref().is_some_and(|c| !c.has_trial_boundary(at));
        if observing && let Some(c) = &mut control {
            let observe_rows = observe_rows.get_or_insert_with(|| {
                let mut scratch = Rows::new(size, step, &devices);
                scratch.gauges.clone_from(&rows.gauges);
                scratch
            });
            observe_interval(
                c,
                trial.as_mut(),
                &mut differences,
                &mut candidates,
                &devices,
                &mut clocks,
                &physical,
                observe_rows,
                &mut probe_rows,
                &left,
                &rows.x,
                control_time,
                time,
                at,
                closes,
                method,
                &mut crossings,
                &probes,
                stride.is_none().then_some(output_start),
                command.as_deref_mut(),
                &mut wave,
            )?;
        }
        rows.commit(&mut devices);
        time = at;
        boundary = closes;
    }
    Ok((
        State {
            document,
            has_signal_probes,
            devices,
            control,
            clocks,
            phase_shift,
            integration,
            divisions,
            gauges: rows.gauges,
            x: rows.x,
            time,
            tick,
            control_time,
            boundary,
            natural,
            crossings,
            restart_until,
            source_warning,
            coarse_step,
            unchecked_divisions,
            division_warnings,
        },
        wave,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_cllc_crossings_do_not_fragment_the_grid() {
        let circuit = Document::from_bytes(include_bytes!(
            "../../../../tools/verify/psim/cllc-reference-open.litzsim"
        ))
        .unwrap();
        // The circuit has 300,000 grid steps. Allow extra intervals for
        // switching and restarts without allowing repeated rejected roots.
        let mut intervals = 0;
        let (wave, _, _) = simulate_with_details(&circuit, |_| {
            intervals += 1;
            intervals > 310_000
        })
        .expect("CLLC must finish within the grid and switching interval budget");
        assert_eq!(wave.rows().last().unwrap()[0], 0.003);
    }

    #[test]
    fn ramp_driven_diode_conducts_in_the_first_step() {
        let mut input: serde_json::Value = serde_json::from_str(r#"{
            "version": 19,
            "layout": {},
            "simulation": {"timeStep_s": 5e-6, "stopTime_s": 0.0003},
            "parts": {
                "G": {"type": "ground", "parameters": {}},
                "Ramp": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 100000, "finalValue": 50}},
                "S": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
                "Rs": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "D": {"type": "diode", "parameters": {}, "record": {"current": true}},
                "C": {"type": "capacitor", "parameters": {"capacitance_F": 2.2e-6, "esr_ohm": 0.05, "initialVoltage_V": 0}, "record": {"voltage": true}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 400}}
            },
            "nets": {
                "cmd": ["Ramp.out", "S.in"],
                "in": ["S.p", "Rs.p"],
                "diodeIn": ["Rs.n", "D.a"],
                "load": ["D.k", "C.p", "R.p"],
                "gnd": ["G.ref", "S.n", "C.n", "R.n"]
            }
        }"#).unwrap();
        let run = |input: &serde_json::Value| {
            let circuit = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            super::super::simulate(&circuit, || false).unwrap()
        };
        let coarse = run(&input);
        let first_grid = coarse
            .rows()
            .rfind(|row| same_clock_time(row[0], 5e-6))
            .unwrap();
        assert!((first_grid[1] - 0.33021).abs() < 1e-4);
        assert!(
            first_grid[2] > 0.16,
            "first-grid diode current {first_grid:?}"
        );

        input["simulation"]["timeStep_s"] = serde_json::json!(5e-8);
        let fine = run(&input);
        let peak = |wave: &Waveform| wave.rows().map(|row| row[2]).fold(0., f64::max);
        let coarse_peak = peak(&coarse);
        let fine_peak = peak(&fine);
        assert!((coarse_peak - 0.29372).abs() < 5e-5, "peak {coarse_peak}");
        assert!(
            (coarse_peak - fine_peak).abs() < 5e-5,
            "coarse {coarse_peak}, fine {fine_peak}"
        );
    }

    #[test]
    fn signal_current_splits_an_off_grid_step_and_keeps_branch_direction() {
        let circuit = Document::from_bytes(br#"{
            "version": 19,
            "simulation": {"timeStep_s": 0.001, "stopTime_s": 0.003},
            "layout": {},
            "parts": {
                "S": {"type": "step", "parameters": {"stepTime_s": 0.00125, "before": 0.5, "after": -1}},
                "G1": {"type": "gain", "parameters": {"gain": 2}},
                "I1": {"type": "signalCurrent", "parameters": {}, "record": {"voltage": true, "current": true}},
                "R1": {"type": "resistor", "parameters": {"resistance_ohm": 10}, "record": {"voltage": true}},
                "GND": {"type": "ground", "parameters": {}}
            },
            "nets": {
                "step": ["S.out", "G1.in"],
                "command": ["G1.out", "I1.in"],
                "output": ["I1.n", "R1.p"],
                "ground": ["I1.p", "R1.n", "GND.ref"]
            }
        }"#).unwrap();
        let wave = super::super::simulate(&circuit, || false).unwrap();
        let columns = wave
            .channels()
            .iter()
            .map(|channel| channel.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(columns, ["time", "I1_V", "I1_A", "R1_V"]);
        let edge: Vec<_> = wave.rows().filter(|row| row[0] == 0.00125).collect();
        assert_eq!(
            edge,
            [&[0.00125, -10., 1., 10.], &[0.00125, 20., -2., -20.]]
        );
    }

    #[test]
    fn signal_voltage_evaluates_a_ramp_at_the_integration_endpoint() {
        let circuit = Document::from_bytes(br#"{
            "version": 19,
            "simulation": {"timeStep_s": 0.001, "stopTime_s": 0.003},
            "layout": {},
            "parts": {
                "RAMP": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 500, "finalValue": 2}},
                "V1": {"type": "signalVoltage", "parameters": {"gain": 2}, "record": {"voltage": true}},
                "R1": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
                "C1": {"type": "capacitor", "parameters": {"capacitance_F": 0.0001, "initialVoltage_V": 0, "esr_ohm": 0}, "record": {"voltage": true}},
                "GND": {"type": "ground", "parameters": {}}
            },
            "nets": {
                "command": ["RAMP.out", "V1.in"],
                "drive": ["V1.p", "R1.p"],
                "output": ["R1.n", "C1.p"],
                "ground": ["V1.n", "C1.n", "GND.ref"]
            }
        }"#).unwrap();
        let wave = super::super::simulate(&circuit, || false).unwrap();
        let rows = wave
            .rows()
            .filter(|row| row[0] <= 0.002)
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][2], 1.);
        // The start restarts with two backward Euler half steps (tau = h):
        // the capacitor reaches 1/6 V at 0.5 ms, then (1/6 + 1/2) / 1.5 V.
        assert!((rows[1][1] - 4. / 9.).abs() < 1e-14);
    }

    #[test]
    fn ideal_current_source_has_one_inductor_impulse_with_a_series_ammeter() {
        let circuit = Document::from_bytes(br#"{
            "version": 19,
            "simulation": {"timeStep_s": 0.0001, "stopTime_s": 0.001},
            "parts": {
                "PWM1": {"type": "pwm", "parameters": {"frequency_Hz": 2000, "duty": 0.7}},
                "I1": {"type": "signalCurrent", "parameters": {"gain": 0.4}},
                "A1": {"type": "ammeter", "parameters": {}},
                "L1": {"type": "inductor", "parameters": {"inductance_H": 0.001, "initialCurrent_A": 0},
                    "record": {"voltage": true, "current": true}},
                "GND": {"type": "ground", "parameters": {}}
            },
            "nets": {
                "command": ["PWM1.out", "I1.in"],
                "output": ["I1.n", "A1.p"],
                "meter": ["A1.n", "L1.p"],
                "ref": ["I1.p", "L1.n", "GND.ref"]
            },
            "layout": {}
        }"#).unwrap();
        let (wave, warnings, _) = simulate(&circuit, None, None, |_| false).unwrap();
        let pulses = wave
            .rows()
            .filter(|row| row[2].abs() > 1e-10)
            .collect::<Vec<_>>();
        assert_eq!(pulses.len(), 5);
        for (row, (time, sign)) in pulses.iter().zip([
            (0., 1.),
            (0.00035, -1.),
            (0.0005, 1.),
            (0.00085, -1.),
            (0.001, 1.),
        ]) {
            assert!(same_clock_time(row[0], time));
            assert!((row[2] - sign * 40_000.).abs() < 1e-8);
            assert_eq!(row[3], if sign > 0. { 0.4 } else { 0. });
        }
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[1].code, "coarseTimeStep");
        assert_eq!(warnings[0].code, "sourceStorageConflict");
        assert_eq!(warnings[0].part_ids, ["L1"]);
        assert!(warnings[0].message.contains("at 0 s"));
    }

    #[test]
    fn rc_matches_restart_and_tr_bdf2_closed_forms() {
        let device = |id, kind, branch| Device {
            id,
            kind,
            p: Some(0),
            n: None,
            branch,
            record: Record::default(),
            series_resistance: 0.,
            driven: false,
            conducting: false,
        };
        // dv/dt = -v with 2 ohm and 0.5 F, in steps of 0.25 s.
        let mut devices = [
            device(
                "R",
                Kind::Resistance {
                    ohms: 2.,
                    input: None,
                },
                None,
            ),
            device(
                "C",
                Kind::Storage(Storage::new(Variable::Voltage, 0.5, 3.)),
                Some(1),
            ),
        ];
        let mut rows = Rows::new(2, 0.25, &devices);
        let z: f64 = -0.25;
        let a = 1. - std::f64::consts::FRAC_1_SQRT_2;
        // Without a slope the first step restarts with two half-step BE stages.
        let restart = (1. - z / 2.).powi(-2);
        let tr_bdf2 = (1. + (1. - 2. * a) * z) / (1. - a * z).powi(2);
        let mut expected = 3.;
        for (i, factor) in [restart, tr_bdf2, tr_bdf2, tr_bdf2].into_iter().enumerate() {
            let time = i as f64 * 0.25;
            let sample = Sample::step(time + 0.25, time);
            rows.solve(&devices, sample, IntegrationMethod::Trapezoidal, None)
                .unwrap();
            expected *= factor;
            assert!(
                (rows.x[0] - expected).abs() < 1e-14,
                "step {i}: {}",
                rows.x[0]
            );
            rows.commit(&mut devices);
        }
        // Both restart stages share one factorization, and both TR-BDF2
        // stages share another.
        assert_eq!(rows.factors.entries.len(), 2);
    }
}
