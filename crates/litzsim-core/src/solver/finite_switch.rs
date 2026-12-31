//! Finite-resistance transient switching with binary64 MNA.
pub(crate) mod ac;
mod bridge;
mod chatter;
mod control_update;
pub(super) mod end_state;
mod events;
mod forward_root;
mod inductor_cutsets;
mod initial_loops;
mod integration;
#[cfg(any(test, litzsim_probe))]
mod interval_probe;
#[cfg(test)]
mod observation;
mod recording;
mod sine;
use super::*;
use chatter::Chatter;
use control_update::{ControlRun, ControlState};
use events::{Events, Interval};
pub(super) use inductor_cutsets::inrush_warning;
use integration::Integration;
use limits::Limits;
use recording::{Changes, Channels, Reading, Recorder};
use std::collections::BTreeSet;

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
const MARGIN_FLOOR: f64 = -1e-10;
const ROOT_STEP_FRACTION: f64 = 1e-3;
const FACTOR_CACHE_SIZE: usize = 32;
const INSTANT_CACHE_SIZE: usize = 128;
// Keep the active factor for the second stage. Only grow the ring when
// short steps actually revisit earlier widths and mode coefficients.
const INITIAL_TRIAL_SLOTS: usize = 3;
const EXPAND_AFTER_HITS: usize = 16;
const REPEATED_TRIAL_SLOTS: usize = 384;
const SHORT_TRIAL_MAX_DIMENSION: usize = 48;
const SHORT_TRIAL_MAX_KEY_WORDS: usize = 32;
const WIDTH_INDEX_BITS: u32 = 13;

// Multiplicative hashing spreads widths even when their low bits are zero.
// This only predicts a slot. Both width and full key must still match.
fn width_index(width: u64) -> usize {
    (width.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - WIDTH_INDEX_BITS)) as usize
}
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

fn euler_history(d: &Device, storage: Storage, first: f64, x: &[f64]) -> f64 {
    match storage.variable {
        Variable::Current => x[d.branch()],
        Variable::Voltage => storage.state + first * storage_slope(d, storage, x),
    }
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
    #[cfg(test)]
    trial_solves: usize,
    a: factor::MatrixBuffer,
    b: Vec<f64>,
    x: Vec<f64>,
    gauges: Vec<usize>,
    step: f64,
    key: Vec<u64>,
    factors: FactorCache,
    instant_factors: FactorCache,
    loops: Vec<initial_loops::Loop>,
    cutsets: Vec<inductor_cutsets::Cutset>,
    trial_factor: factor::Factors,
    /// The key of `trial_factor`, kept for the second stage of a step cut
    /// short by an event, which shares the uncached width.
    trial_key: Option<Vec<u64>>,
    // Only non-instantaneous steps shorter than the grid enter the ring.
    trial_width: Option<u64>,
    older_trials: Vec<(u64, Vec<u64>, factor::Factors)>,
    next_trial: usize,
    trial_hits: usize,
    next_repeated: usize,
    // Last width and predicted slot at each hash, populated only after hits.
    width_slots: Vec<(u64, usize)>,
    stamp_matrix: bool,
    source_values: Vec<f64>,
    sources: Vec<usize>,
    storage_devices: Vec<usize>,
    time_sources: Vec<usize>,
    key_devices: Vec<usize>,
    rhs_devices: Vec<usize>,
    injections: Vec<(usize, f64)>,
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
        // Constant nodal RHS, including shared terminals only once in the sparse solve.
        let mut injections = std::collections::BTreeMap::new();
        for d in devices {
            if let Kind::DcCurrent(i) = d.kind {
                for (node, value) in [(d.p, -i), (d.n, i)] {
                    if let Some(row) = node {
                        *injections.entry(row).or_insert(0.) += value;
                    }
                }
            }
        }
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
            #[cfg(test)]
            trial_solves: 0,
            a: factor::MatrixBuffer::new(size),
            b: vec![0.; size],
            x: vec![0.; size],
            gauges: Vec::new(),
            step,
            key: Vec::new(),
            factors: FactorCache::default(),
            instant_factors: FactorCache::default(),
            loops: initial_loops::find(devices, size),
            cutsets: inductor_cutsets::find(devices, size),
            trial_factor: factor::Factors::default(),
            trial_key: None,
            trial_width: None,
            older_trials: Vec::new(),
            next_trial: 0,
            trial_hits: 0,
            next_repeated: INITIAL_TRIAL_SLOTS,
            width_slots: Vec::new(),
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
                .chain(injections.keys().copied())
                .chain(forward_drops.iter().map(|&(_, row, _)| row))
                .collect(),
            injections: injections.into_iter().collect(),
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

    // DC injections can force a storage jump without a control graph.
    fn has_conflict_sources(&self) -> bool {
        !self.sources.is_empty() || !self.injections.is_empty()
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
    /// The method is TR-BDF2. A restarting element takes two backward
    /// Euler stages instead: half steps if every element restarts, otherwise
    /// at the TR-BDF2 stage time so the other blocks keep their steps.
    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        let sample = normalized_sample(sample, self.step);
        let cacheable = sample.h == self.step;
        let h = sample.h;
        let restarting = |s: &Storage| s.restart || s.slope.is_none();
        self.stage_end = None;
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
            return self.second_stage::<true>(devices, sample, first, cacheable, control);
        }
        // During a full restart the two BE stages also share a matrix
        // if their widths are bit-identical. Keep the general solve for
        // mixed restarts and unequal halves (including underflow).
        if fraction == 0.5 && first == h - first && !cacheable {
            return self.second_stage::<false>(devices, sample, first, false, control);
        }
        for &i in &self.storage_devices {
            let d = &devices[i];
            let storage = d.storage().unwrap();
            self.companions[i] = Some(if self.companions[i].unwrap().trapezoidal {
                Companion::euler(bdf2_history(d, storage, first * 0.5, &self.x), first * 0.5)
            } else {
                let reached = euler_history(d, storage, first, &self.x);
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
        control: Option<&Control>,
        solved_at: &mut Option<u64>,
    ) -> Result<(), Error> {
        let at = Some(sample.time.to_bits());
        if *solved_at != at {
            #[cfg(test)]
            {
                self.trial_solves += 1;
            }
            self.solve(devices, sample, control)?;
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

    /// The first stage left the DC inputs and the factorization for this width
    /// in place. Overwrite only the time-dependent inputs and storage history.
    fn second_stage<const BDF2: bool>(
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
        let width = if BDF2 { first * 0.5 } else { first };
        let stage = Sample { h: width, ..sample };
        for &i in &self.storage_devices {
            let d = &devices[i];
            let mut storage = d.storage().unwrap();
            storage.state = if BDF2 {
                bdf2_history(d, storage, width, &self.x)
            } else {
                euler_history(d, storage, first, &self.x)
            };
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
        #[cfg(test)]
        observation::solve();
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

    // Root searches can revisit an earlier width in the same mode. Keep the
    // active factor in place for the second stage and reuse displaced buffers.
    fn rotate_trial(&mut self, hit: Option<usize>, width: u64) {
        let Some(previous) = self.trial_width else {
            return;
        };
        if hit.is_some() && self.width_slots.is_empty() {
            self.trial_hits += 1;
            if self.trial_hits == EXPAND_AFTER_HITS {
                self.width_slots.resize(1 << WIDTH_INDEX_BITS, (0, 0));
            }
        }
        let slot = self.width_slots.get_mut(width_index(previous));
        let index = hit.unwrap_or_else(|| {
            // Most root probes use a width only once. Let those cycle through
            // the small ring without evicting repeatedly used factors.
            let repeated = self.older_trials.len() >= INITIAL_TRIAL_SLOTS
                && slot.as_ref().is_some_and(|entry| entry.0 == previous);
            let index = if repeated {
                let index = self.next_repeated;
                self.next_repeated = if index + 1 == INITIAL_TRIAL_SLOTS + REPEATED_TRIAL_SLOTS {
                    INITIAL_TRIAL_SLOTS
                } else {
                    index + 1
                };
                index
            } else {
                let index = self.next_trial;
                self.next_trial = (index + 1) % INITIAL_TRIAL_SLOTS;
                index
            };
            if index == self.older_trials.len() {
                self.older_trials
                    .push((0, Vec::new(), factor::Factors::default()));
            }
            index
        });
        if let Some(slot) = slot {
            *slot = (previous, index);
        }
        let (h, key, factor) = &mut self.older_trials[index];
        *h = previous;
        std::mem::swap(key, self.trial_key.as_mut().unwrap());
        std::mem::swap(factor, &mut self.trial_factor);
        self.trial_width = hit.map(|_| width);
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
        // Loop consistency depends on the instantaneous RHS. Look up
        // factors only after identifying the differentiated rows.
        let check_loops = instant
            && self
                .loops
                .iter()
                .any(|circuit| sample.time == 0. || circuit.sine);
        let cache = if instant {
            &mut self.instant_factors
        } else {
            &mut self.factors
        };
        let mut cached = (cacheable && !check_loops)
            .then(|| cache.find(&self.key))
            .flatten();
        let short_trial = !cacheable
            && self.x.len() <= SHORT_TRIAL_MAX_DIMENSION
            && self.key.len() <= SHORT_TRIAL_MAX_KEY_WORDS;
        let previous = !cacheable && self.trial_key.as_ref() == Some(&self.key);
        let rotate = short_trial && !previous && self.trial_width.is_some();
        // A stale slot or a collision is just a miss. As for the previous
        // factor, the key includes every effective companion width and mode.
        let earlier = if rotate {
            let width = sample.h.to_bits();
            let matches =
                |(h, key, _): &(u64, Vec<u64>, factor::Factors)| *h == width && *key == self.key;
            if self.width_slots.is_empty() {
                self.older_trials.iter().position(matches)
            } else {
                let (seen, index) = self.width_slots[width_index(width)];
                (seen == width && matches(&self.older_trials[index])).then_some(index)
            }
        } else {
            None
        };
        let reuse_trial = previous || earlier.is_some();
        self.stamp_matrix = cached.is_none() && !reuse_trial;
        self.b.fill(0.);
        for &(row, value) in &self.injections {
            if !self.gauges.contains(&row) {
                self.b[row] = value;
            }
        }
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
        let loop_start = self.key.len();
        if check_loops {
            self.key.push(u64::MAX);
            for circuit in &self.loops {
                if let Some(row) =
                    circuit.stamp(devices, sample, &mut self.a, &mut self.b, &self.pinned)
                {
                    self.key.push(row as u64);
                }
            }
            cached = self.instant_factors.find(&self.key);
        }
        if instant && sample.h == 0. {
            for cut in &self.cutsets {
                let row = cut.row;
                if self.gauges.contains(&row) || (pinned && self.pinned[row]) {
                    continue;
                }
                // Only initial currents are user-supplied. Later states
                // already satisfy KCL from the advancing solve.
                if sample.time == 0. && !cut.consistent(devices) {
                    return Err(StageError::Singular(row, sample));
                }
                self.b[row] = 0.;
                if self.stamp_matrix {
                    cut.stamp(devices, &mut self.a);
                }
            }
        }
        if pinned {
            for (i, _) in self.pinned.iter().enumerate().filter(|(_, p)| **p) {
                // A direct source loop already set i = C dv/dt. Its
                // matrix row is the same unit row as the pin.
                if !self.key[loop_start..].contains(&(i as u64)) {
                    self.b[i] = self.pin_values[i];
                }
            }
        }
        if rotate {
            self.rotate_trial(earlier, sample.h.to_bits());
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
            self.trial_width = None;
            let mut key = self.trial_key.take().unwrap_or_default();
            #[cfg(test)]
            observation::factor();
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
                key.clone_from(&self.key);
                self.trial_key = Some(key);
                self.trial_width = short_trial.then(|| sample.h.to_bits());
                Ok(&self.trial_factor)
            }
        }
        .map_err(|&column| StageError::Singular(column, sample))?;
        #[cfg(test)]
        observation::solve();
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
    let result = rows.solve_instant(devices, sample, 0., control);
    #[cfg(test)]
    observation::attempt(devices, result.as_ref().err());
    result.map(|_| false).or_else(|_| {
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
        current_jump: None,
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
    // `after` came from another discretization than `evaluate`.
    mut foreign_end: bool,
    mut evaluate: impl FnMut(f64) -> Result<f64, Error>,
) -> Result<(f64, f64), Error> {
    let mut iteration = 0;
    while hi - lo > width && !same_clock_time(lo, hi) && lo.next_up() < hi {
        iteration += 1;
        let fraction = before / (before - after);
        let offset = width * 0.25;
        let mid = if iteration % 3 != 0 && before >= 0. && fraction.is_finite() {
            // The offset can round away at large clock times. Keep the
            // probe inside the bracket even then. Every third probe bisects.
            (lo + (hi - lo) * fraction).clamp(
                (lo + offset).max(lo.next_up()),
                (hi - offset).min(hi.next_down()),
            )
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
            foreign_end = false;
        }
    }
    // The interpolation below needs both margins from `evaluate`. A margin
    // from another discretization moves its root estimate off the root.
    if foreign_end {
        after = evaluate(hi)?;
        if after >= 0. {
            return Ok((hi, after));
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
    bridge: Option<bridge::Bridge>,
    start_probe: bool,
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
        let mut width = (rows.step * ROOT_STEP_FRACTION).min((end - start) / 16.);
        if device.conducting {
            // A late turn-off reverses the inductor current. That current
            // through Roff can falsely turn on the opposite junction.
            width = width.min(ROOT_TIME_TOLERANCE);
        }
        let initial = margin_residual(device, left).expect("passive junction");
        let mut lower = (start, initial);
        let mut evaluate = |at: f64| {
            let bits = at.to_bits();
            let value = if let Some((_, x)) = probes.iter().find(|(key, _)| *key == bits) {
                margin_residual(device, x)
            } else {
                rows.solve_trial(devices, Sample::step(at, start), control, solved_at)?;
                if candidates.len() > 0 {
                    probes.push((bits, rows.x.clone()));
                }
                margin_residual(device, &rows.x)
            };
            Ok(value.expect("passive junction"))
        };
        let (mut at, residual) = bracket_root(start, hi, initial, after, width, hi != end, |t| {
            let m = evaluate(t)?;
            if m >= 0. && t > lower.0 {
                lower = (t, m);
            }
            Ok(m)
        })?;
        let limit = if !device.conducting {
            forward_root::limit(device, left, devices, &search.junctions)
        } else {
            f64::INFINITY
        };
        if residual < -limit {
            let mut upper = (at, residual);
            // A paired junction may already have narrowed this bracket.
            for (bits, x) in &probes {
                let t = f64::from_bits(*bits);
                if lower.0 < t && t < upper.0 {
                    let m = margin_residual(device, x).expect("passive junction");
                    if m < 0. {
                        upper = (t, m);
                    } else {
                        lower = (t, m);
                    }
                }
            }
            let probe = search.start_probe && lower.0 == start;
            let estimate =
                if probe && *solved_at == Some(upper.0.to_bits()) && rows.stage_end.is_some() {
                    let stage = margin_residual(device, &rows.stage_x).expect("passive junction");
                    forward_root::estimate(
                        upper.0 - start,
                        rows.step * INSTANT_PROBE_FRACTION,
                        initial,
                        stage,
                        upper.1,
                        limit,
                    )
                    .map(|h| start + h)
                } else {
                    None
                };
            at = forward_root::refine(device.id, lower, upper, limit, probe, estimate, |t| {
                rows.solve_trial(devices, Sample::step(t, start), control, solved_at)?;
                if candidates.len() > 0 {
                    probes.push((t.to_bits(), rows.x.clone()));
                }
                Ok(margin_residual(device, &rows.x).expect("passive junction"))
            })?;
        }
        // The advancing solve proposes a root. The instantaneous solve must
        // also reject the old mode at the storage reached by that root.
        let mut test_right = |at| {
            rows.solve_trial(devices, Sample::step(at, start), control, solved_at)?;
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
            (at, _) = bracket_root(at, end, before, after, width, false, test_right)?;
            if !device.conducting {
                rows.solve_trial(devices, Sample::step(at, start), control, solved_at)?;
                let m = margin_residual(device, &rows.x).expect("passive junction");
                if m < -limit {
                    return Err(forward_root::failure(device.id, at, m, limit));
                }
            }
        } else if device.conducting
            && residual < MARGIN_FLOOR
            && search
                .bridge
                .as_ref()
                .is_some_and(|bridge| bridge.overshot(devices, &rows.x))
        {
            at = bridge::refine(lower.0, at, |t| {
                rows.solve_trial(devices, Sample::step(t, start), control, solved_at)?;
                let m = margin_residual(device, &rows.x).expect("passive junction");
                let rejected = (MARGIN_FLOOR..0.).contains(&m) && right_margin(rows, t, i)? < 0.;
                Ok((m, rejected))
            })?;
        }
        if first.is_none_or(|(earlier, _)| at < earlier) {
            first = Some((at, i));
        }
    }
    if first.is_none() {
        // The caller still needs the original advancing endpoint.
        rows.solve_trial(devices, Sample::step(end, start), control, solved_at)?;
    }
    Ok(first)
}

// A trial electrically advances from the accepted storage at `origin` while
// the cloned controller measures its interval from the last control boundary.
// `left` is the solution at `start`. Only comparators that drive the power
// stage (`power`) or only observers (`!power`) are searched.
type ComparatorCandidate = (usize, usize, bool, f64, f64, control::Probes);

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
    power: bool,
    crossings: &mut Vec<ComparatorEdge>,
    differences: &mut [f64],
    candidates: &mut Vec<ComparatorCandidate>,
    solved_at: &mut Option<u64>,
) -> Result<f64, Error> {
    let differences_at =
        |trial: &mut Control<'a>, at, x: &[f64], differences: &mut [f64], refine: Option<usize>| {
            trial.reset_trial(control);
            trial.trial_differences(
                at,
                at - start_control,
                read_for_devices(devices, x),
                differences,
            )?;
            // Only refine a confirmed crossing. The relative tie band is for
            // deciding levels, and can be wider than the time tolerance.
            if let Some(i) = refine {
                differences[i] = trial.raw_difference(control.comparator_outputs()[i]);
            }
            Ok::<_, Error>(())
        };
    differences_at(trial, end, &rows.x, differences, None)?;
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
        let probes = trial.extrema(index, start, end);
        if probes.interior(end) || difference != 0. && (difference > 0.) != high {
            candidates.push((index, output, high, difference, 0., probes));
        }
    }
    if !candidates.is_empty() {
        differences_at(trial, start, left, differences, None)?;
        for (index, _, _, _, before, _) in &mut *candidates {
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
    for &(index, output, high, after, before, probes) in candidates.iter() {
        let sign = if high { 1. } else { -1. };
        // Split only the search. A probe neither advances the circuit nor
        // clocks the controller. Keep the first strict departure.
        let mut lower = start;
        let mut initial = sign * before;
        let mut limit = end;
        let mut margin = sign * after;
        for at in probes.times(end) {
            // A direct sensor reads the source at the extremum, not the
            // accepted left solution. Leave the endpoint MNA trial intact.
            let difference = if let Some(value) = control.sine_sensor_difference(index, at) {
                value
            } else {
                differences_at(trial, at, left, differences, None)?;
                differences[index]
            };
            let value = sign * difference;
            if value < 0. {
                limit = at;
                margin = value;
                break;
            }
            // A tie at the grid boundary may already have switched the
            // output before the raw zero. Start at the last confirmed
            // interior level so we cannot rediscover that old crossing.
            if value > 0. {
                lower = at;
                initial = value;
            }
        }
        if margin >= 0. {
            continue;
        }
        let search = |at| {
            if electrical {
                rows.solve_trial(devices, Sample::step(at, origin), Some(control), solved_at)?;
            }
            differences_at(
                trial,
                at,
                &rows.x,
                differences,
                (probes.interior(end) && initial > 0.).then_some(index),
            )?;
            Ok(sign * differences[index])
        };
        // Refine a direct sensor crossing only on intervals containing
        // an extremum. Ordinary endpoint crossings keep their old width.
        let width = if probes.interior(end) && control.has_sine_sensor(index) {
            width.min(ROOT_TIME_TOLERANCE)
        } else {
            width
        };
        let (hi, after) = bracket_root(lower, limit, initial, margin, width, false, search)?;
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

type ResultWave = (Waveform, Vec<Warning>, IntegrationStep);

/// A committed left limit. Matrix factors, comparator trials and observation
/// scratch are not part of the accepted state.
#[derive(Clone)]
struct State<'a> {
    document: &'a Document,
    has_signal_probes: bool,
    electrical: Electrical<'a>,
    controls: ControlState<'a>,
    integration: IntegrationStep,
    divisions: u64,
    events: Events,
    coarse_step: Option<Warning>,
    /// `None` until the run starts to record.
    channels: Option<Channels<'a>>,
}

#[derive(Clone)]
struct Electrical<'a> {
    devices: Vec<Device<'a>>,
    gauges: Vec<usize>,
    x: Vec<f64>,
    restart_until: Vec<f64>,
    source_warning: Option<Warning>,
    startup_warnings: Vec<Warning>,
}

impl<'a> Electrical<'a> {
    fn reading<'r>(&'r self, control: Option<&'r Control<'a>>, time: f64) -> Reading<'r, 'a> {
        Reading {
            devices: &self.devices,
            x: &self.x,
            control,
            time,
        }
    }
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
        let (state, wave) = advance(
            state,
            None,
            Some(tick),
            None,
            &mut None,
            stop,
            #[cfg(test)]
            None,
        )?;
        let before = source_paths(
            &state.electrical.devices,
            state.electrical.x.len(),
            state.integration.applied_s,
        );
        Ok(Self {
            state: std::sync::Mutex::new(state),
            before,
            wave,
        })
    }

    pub fn resume(
        &self,
        changes: &crate::circuit::batch::Resistances,
        limits: &mut Option<LimitReport>,
        stop: impl FnMut(f64) -> bool,
    ) -> Result<ResultWave, Error> {
        let state = self.state.lock().unwrap().clone();
        let (wave, mut warnings, integration) = finish(advance(
            state,
            Some((&self.wave, &changes.0)),
            None,
            None,
            limits,
            stop,
            #[cfg(test)]
            None,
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
        electrical,
        integration,
        coarse_step,
        controls,
        channels,
        ..
    } = state;
    let mut warnings = source_paths(
        &electrical.devices,
        electrical.x.len(),
        integration.applied_s,
    );
    warnings.extend(electrical.startup_warnings);
    warnings.extend(electrical.source_warning);
    warnings.extend(coarse_step);
    warnings.extend(controls.division_warnings);
    warnings.extend(controls.chatter.warnings);
    // AC observation segments collect diagnostics without a saved waveform.
    if wave.row_count() != 0
        && let Some(channels) = channels
    {
        channels.warn_current_jumps(&electrical.devices, integration.applied_s, &mut warnings);
    }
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

pub(super) fn simulate<'a>(
    document: &'a Document,
    injection: Option<AcInjection<'_>>,
    command: Option<&mut CommandTrace<'_>>,
    limits: &mut Option<LimitReport>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<ResultWave, Error> {
    transient(document, injection, command, limits, should_stop).map(finish)
}

fn transient<'a>(
    document: &'a Document,
    injection: Option<AcInjection<'_>>,
    command: Option<&mut CommandTrace<'_>>,
    limits: &mut Option<LimitReport>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(State<'a>, Waveform), Error> {
    let mut state = initial(document, injection)?;
    if let Some(reader) = command.as_ref().and_then(|t| t.inner_pi)
        && let (Some(c), Some(tone)) = (&mut state.controls.graph, injection)
    {
        c.watch_command(reader, tone.block_id);
    }
    advance(
        state,
        None,
        None,
        command,
        limits,
        should_stop,
        #[cfg(test)]
        None,
    )
}

// Events uses a u64 tick, but converts it to f64 before multiplying.
// At or below 2^53 ticks, any t < stop has half an ulp smaller than
// the applied step. Testing stop + step would include a nonexistent
// step past the end. Recording only filters these ticks by stride/start.
fn validate_time_grid(integration: &IntegrationStep, stop: f64) -> Result<(), Error> {
    const MAX_TICKS: u64 = 1 << f64::MANTISSA_DIGITS;
    let step = integration.applied_s;
    if stop <= step * MAX_TICKS as f64 {
        return Ok(());
    }
    let steps = (stop / step).ceil();
    let estimate = if steps.is_finite() {
        format!("{steps:e}")
    } else {
        format!("more than {:e}", f64::MAX)
    };
    let mut error = Error::invalid("timeStep_s", format!(
        "Applied step {step:e} s to stop time {stop:e} s requires approximately {estimate} steps. Increase the step or shorten the run."
    )).with_reason("timeStepLimitExceeded");
    error.path = Some("/simulation/timeStep_s".into());
    error.actual = Some(serde_json::json!({
        "timeStep_s": integration.requested_s, "applied_s": step,
        "stopTime_s": stop, "steps": steps
    }));
    error.expected = Some(MAX_TICKS.into());
    Err(error)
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
        IntegrationStep::from_control(settings.time_step()?, control.as_ref());
    let step = integration.applied_s;
    validate_time_grid(&integration, settings.stop_time_s)?;
    let coarse_step = coarse_step_warning(document, control.as_ref(), &devices, step);
    let phase_shift = document
        .control_parts()
        .filter(|(_, part)| part.kind() == PartKind::PhaseShiftPwm)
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
    let chatter = Chatter::new(control.as_ref());
    let limits = control.as_ref().map_or_else(Limits::default, |control| {
        Limits::new(
            control.limit_candidates(document),
            settings.stop_time_s,
            step,
        )
    });

    Ok(State {
        document,
        has_signal_probes: !signal_probes.is_empty(),
        electrical: Electrical {
            devices,
            gauges,
            x: vec![0.; size],
            restart_until: vec![],
            source_warning: None,
            startup_warnings: Vec::new(),
        },
        controls: ControlState {
            graph: control,
            clocks,
            phase_shift,
            control_time: 0.,
            unchecked_divisions,
            division_warnings: vec![],
            chatter,
            limits,
        },
        integration,
        divisions,
        events: Events::initial(),
        coarse_step,
        channels: None,
    })
}

fn advance<'a>(
    mut state: State<'a>,
    resume: Option<(&Waveform, &BTreeMap<String, f64>)>,
    until: Option<u64>,
    command: Option<&mut CommandTrace<'_>>,
    report: &mut Option<LimitReport>,
    mut should_stop: impl FnMut(f64) -> bool,
    #[cfg(test)] mut trace: Option<&mut interval_probe::Trace>,
) -> Result<(State<'a>, Waveform), Error> {
    let (prefix, mut changes) = resume.unzip();
    let mut recorder = Recorder::new(&mut state, prefix)?;

    let State {
        document,
        has_signal_probes,
        mut electrical,
        controls,
        integration,
        divisions,
        mut events,
        coarse_step,
        channels: _,
    } = state;
    let step = integration.applied_s;
    let settings = &document.circuit().simulation;
    let mut updates = ControlRun::new(controls, command, &electrical.devices, document, step);
    #[cfg(all(litzsim_probe, not(test)))]
    let mut output = interval_probe::Trace::open();
    #[cfg(all(litzsim_probe, not(test)))]
    let mut trace = output.as_mut();
    #[cfg(any(test, litzsim_probe))]
    let mut probe = interval_probe::Probe::new(&electrical, step, trace.as_deref());
    let mut solver = Integration::new(&mut electrical, &mut updates, events.time, step)?;
    loop {
        let time = events.time;
        if should_stop(time) {
            *report = Some(updates.state.limits.report(time));
            return Err(Error::new("simulationCanceled", "Simulation canceled"));
        }
        if events.at_branch(until) {
            break;
        }
        let boundary = events.boundary;
        let grid = events.next_grid(&integration, divisions);
        let closes = boundary.closes();
        // A restart expiry changes no output and has no row.
        let recorded = boundary.updates_drives();
        let stored = recorded && recorder.stores(time, events.tick, events.on_grid);
        if recorded {
            let at = electrical.reading(updates.state.graph.as_ref(), time);
            recorder.before(at, updates.state.control_time, closes, stored);
        }
        #[cfg(test)]
        let before = observation::before(&electrical);
        solver.update_control(&mut electrical, &events, grid, &mut updates)?;
        let controls = &mut updates.state;
        if let Some(control) = &controls.graph {
            controls
                .chatter
                .update(control, time, step, &recorder.wave)?;
        }
        let (interval, switched) = solver.right_limit(
            &mut electrical,
            &events,
            grid,
            settings.stop_time_s,
            &updates,
            changes.take(),
        )?;
        #[cfg(test)]
        if let Some(trace) = trace.as_deref_mut() {
            trace.boundary(&events, &electrical, updates.state.control_time, switched);
        }
        #[cfg(test)]
        observation::after(
            &events,
            before,
            &electrical,
            switched,
            updates.state.graph.as_ref(),
        );
        if recorded {
            let at = electrical.reading(updates.state.graph.as_ref(), time);
            let changes = Changes {
                held: closes.then_some(&updates.held),
                switched,
            };
            recorder.after(at, changes, stored)?;
        }
        if events.finish_boundary(settings.stop_time_s) {
            break;
        }

        if closes {
            updates.start_interval(&electrical, switched)?;
        }
        let target = solver.prepare_interval(&mut electrical, time, &interval)?;
        let endpoint = solver.trial(&electrical, &updates, time, &interval, target);
        #[cfg(any(test, litzsim_probe))]
        if let (Some(probe), Some(trace)) = (&mut probe, trace.as_deref_mut()) {
            probe.inspect(
                trace,
                &electrical,
                &updates.state,
                time,
                &interval,
                target,
                settings.stop_time_s,
                endpoint.as_ref().ok(),
            );
        }
        let endpoint = endpoint?;
        if updates.observing {
            solver.observe_interval(&electrical, &mut updates, time, &endpoint, &mut recorder)?;
        }
        solver.accept(&mut electrical, &mut events, grid, endpoint);
    }
    if until.is_none() {
        *report = Some(updates.state.limits.report(settings.stop_time_s));
    }
    let (wave, channels) = recorder.finish();
    Ok((
        State {
            document,
            has_signal_probes,
            electrical,
            controls: updates.state,
            integration,
            divisions,
            events,
            coarse_step,
            channels: Some(channels),
        },
        wave,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn electrical_root_advances_one_tick_from_a_zero_margin() {
        let start = 4096_f64;
        let step = 1024. * (start.next_up() - start);
        let width = step * ROOT_STEP_FRACTION;
        // Sensor crossings and passive junctions share the step-based width.
        // A first-stage junction margin also needs a checked switched side.
        for foreign_end in [false, true] {
            let (at, margin) =
                bracket_root(start, start + step, 0., -step, width, foreign_end, |t| {
                    Ok(start - t)
                })
                .unwrap();
            assert_eq!(at, start.next_up());
            assert!(margin < 0.);
        }
    }

    #[test]
    fn root_near_upper_end_keeps_shrinking_after_secant_rounds_up() {
        let lo = 4096_f64;
        let tick = lo.next_up() - lo;
        let step = 1024. * tick;
        let hi = lo + step;
        // The zero is 16 ticks below hi, but the first secant estimate
        // is only 16² / 1024 = 0.25 ticks below it and rounds to hi.
        let margin = |at: f64| ((hi - at) / tick).powi(2) - 16. * 16.;
        let (at, _) = bracket_root(
            lo,
            hi,
            margin(lo),
            margin(hi),
            step * ROOT_STEP_FRACTION,
            false,
            |t| Ok(margin(t)),
        )
        .unwrap();
        let root = hi - 16. * tick;
        assert!(at > root && at - root <= 8. * tick, "{at} vs {root}");
    }

    #[test]
    fn foreign_end_margin_does_not_move_the_accepted_root() {
        // A body diode sees 6.8 V/ns in a 14.318 ns step. The root lies 7.9 ps
        // before the first-stage time, inside the first secant offset, so the
        // search never replaces the far end. The first-stage margin there is
        // a tenth of the search function's value.
        let width = 4e-11;
        let hi = 1.4318e-8;
        let root = hi - 7.9e-12;
        let search = |at: f64| 6.8e9 * (root - at);
        let stage_margin = search(hi) / 10.;
        let (at, margin) = bracket_root(0., hi, search(0.), stage_margin, width, true, |at| {
            Ok(search(at))
        })
        .unwrap();
        assert!(margin < 0. && margin == search(at), "margin {margin}");
        // The last interpolation aims 1% of the closed bracket past the root.
        assert!(
            at > root && at - root <= 0.01 * width,
            "accepted {:e} s past the root",
            at - root
        );

        // The search function may not have crossed where the stage did.
        let late = |at: f64| 6.8e9 * (hi + 1e-12 - at);
        let (at, margin) = bracket_root(0., hi, late(0.), stage_margin, width, true, |at| {
            Ok(late(at))
        })
        .unwrap();
        assert_eq!(at, hi);
        assert!(margin > 0., "margin {margin}");
    }

    #[test]
    fn resistive_bridge_crossings_finish_with_and_without_forward_drop() {
        for vf in [0.7, 0.] {
            let mut circuit = serde_json::json!({
                "version":33, "layout":{},
                "simulation":{"timeStep_s":1e-8,"stopTime_s":0.002},
                "parts":{
                    "G":{"type":"ground","parameters":{}},
                    "S":{"type":"sine","parameters":{"amplitude_V":48.,"frequency_Hz":100000.}},
                    "L":{"type":"inductor","parameters":{"inductance_H":1e-5,"initialCurrent_A":0.}},
                    "R":{"type":"resistor","parameters":{"resistance_ohm":10.},"record":{"voltage":true}}
                },
                "nets":{
                    "g":["G.ref","R.n","D3.a","D4.a"], "s":["S.p","L.p"],
                    "o":["R.p","D1.k","D2.k"], "a":["L.n","D1.a","D3.k"], "b":["S.n","D2.a","D4.k"]
                }
            });
            for name in ["D1", "D2", "D3", "D4"] {
                circuit["parts"][name] =
                    serde_json::json!({"type":"diode","parameters":{"forwardVoltage_V":vf}});
            }
            let doc = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
            let wave = super::super::simulate(&doc, || false).unwrap();
            assert_eq!(wave.rows().next_back().unwrap()[0], 0.002);
        }
    }

    // Two parallel junctions see the same sine. A small Vf and a steep
    // slope force several advancing trials before the voltage fits.
    fn sine_crossing(pair: bool, veto_until: f64) -> Result<usize, Error> {
        let device = |id, kind, branch| Device {
            id,
            kind,
            p: Some(0),
            n: None,
            branch: Some(branch),
            record: Record::default(),
            series_resistance: 0.,
            driven: false,
            conducting: false,
        };
        let devices = [
            device("S", Kind::Sine(1000., 1., 0.), 1),
            device("D1", Kind::Diode(0.01), 2),
            device("D2", Kind::Diode(0.01), 3),
        ];
        let mut search = JunctionSearch {
            start_probe: false,
            bridge: None,
            junctions: if pair { vec![1, 2] } else { vec![1] },
            candidates: vec![],
        };
        let end = 0.2;
        let mut rows = Rows::new(4, end, &devices);
        rows.solve(&devices, Sample::step(end, 0.), None)?;
        let mut checks = 0;
        let root = crossing(
            &mut search,
            &mut rows,
            &devices,
            &[0.; 4],
            0.,
            end,
            None,
            &mut Some(end.to_bits()),
            |_, at, _| {
                checks += 1;
                Ok(veto_until - at)
            },
        )?;
        assert!(root.is_some());
        if veto_until == 0. {
            assert_eq!(checks, if pair { 2 } else { 1 });
        }
        Ok(rows.trial_solves)
    }

    #[test]
    fn paired_junction_reuses_the_first_refinement() {
        let single = sine_crossing(false, 0.).unwrap();
        assert!(single > 1);
        assert_eq!(sine_crossing(true, 0.).unwrap(), single);
    }

    #[test]
    fn moved_crossing_rechecks_the_advancing_voltage() {
        let error = sine_crossing(false, 0.1).unwrap_err();
        assert_eq!(error.reason, Some("forwardRootResidual"));
        assert_eq!(error.target_id.as_deref(), Some("D1"));
    }

    #[test]
    fn forward_voltage_budget_scales_with_the_rectifier_bus() {
        for bus in [5., 50.] {
            let mut input: serde_json::Value =
                serde_json::from_str(include_str!("../../../../examples/reference/cllc.litzsim"))
                    .unwrap();
            for part in input["parts"].as_object_mut().unwrap().values_mut() {
                for key in ["voltage_V", "initialVoltage_V", "initialCurrent_A"] {
                    if let Some(value) = part["parameters"][key].as_f64() {
                        part["parameters"][key] = serde_json::json!(value * bus / 400.);
                    }
                }
            }
            let circuit = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            let wave = super::super::simulate(&circuit, || false).unwrap();
            let i = wave
                .channels()
                .iter()
                .position(|c| c.name == "Vab_V")
                .unwrap();
            let peak = wave.rows().map(|row| row[i].abs()).fold(0., f64::max);
            // Two junction budgets plus the on-state drop.
            assert!(
                peak >= bus && peak <= bus * 1.0013,
                "bus {bus}, peak {peak}"
            );
        }
    }

    #[test]
    fn one_tick_budget_needs_verified_signs_and_stays_capped() {
        let t = 0.2_f64;
        let check = |probe, m| {
            forward_root::refine(
                "D",
                (t, 0.0001),
                (t.next_up(), m),
                1e-6,
                probe,
                None,
                |_| unreachable!(),
            )
        };
        assert_eq!(check(false, -0.0004).unwrap(), t.next_up());
        assert!(check(true, -0.0004).is_err());
        assert!(check(false, -0.251).is_err());
    }

    #[test]
    fn forward_voltage_search_reports_an_unresolved_crossing() {
        for end in [1_f64.next_up(), 2.] {
            let mut trials = Vec::new();
            let error = forward_root::refine("X/D", (1., 1.), (end, -1.), 0.25, false, None, |t| {
                trials.push(t);
                Ok(1.)
            })
            .unwrap_err();
            // Every trial stays blocked, so the last one is the lower end.
            // The search stops because no time is left between the ends.
            assert_eq!(trials.last().unwrap_or(&1.).next_up(), end);
            assert!(trials.len() <= 32 + f64::MANTISSA_DIGITS as usize);
            assert_eq!(trials.len(), if end == 2. { 51 } else { 0 });
            assert_eq!(error.reason, Some("forwardRootResidual"));
            assert_eq!(error.target_id.as_deref(), Some("X/D"));
            assert!(error.message.contains(&format!("{end} s")));
            assert!(error.message.contains("1 V > 0.25 V"));
        }
    }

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
    fn dc_current_accepts_the_same_initial_inductor_jump_as_a_constant_signal() {
        use serde_json::json;
        let mut circuit = json!({
            "version":36,"layout":{},
            "simulation":{"timeStep_s":1e-6,"stopTime_s":1e-4},
            "parts":{
                "I1":{"type":"dcCurrent","parameters":{"current_A":2},"record":{"voltage":true,"current":true}},
                "L2":{"type":"inductor","parameters":{"inductance_H":0.01,"initialCurrent_A":0},"record":{"voltage":true,"current":true}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":10},"record":{"voltage":true}},
                "G":{"type":"ground","parameters":{}}
            },
            "nets":{"a":["I1.n","L2.p"],"b":["L2.n","R.p"],"g":["G.ref","I1.p","R.n"]}
        });
        let run = |input: &serde_json::Value| {
            let doc = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            simulate(&doc, None, None, &mut None, |_| false).unwrap()
        };
        let (dc, warnings, _) = run(&circuit);
        circuit["parts"]["I1"]["type"] = json!("signalCurrent");
        circuit["parts"]["I1"]["parameters"] = json!({"gain":1});
        circuit["parts"]["K"] = json!({"type":"constant","parameters":{"value":2}});
        circuit["nets"]["command"] = json!(["K.out", "I1.in"]);
        let (reference, expected, _) = run(&circuit);
        assert_eq!(warnings, expected);
        assert_eq!(warnings[0].code, "sourceStorageConflict");
        assert_eq!(warnings[0].part_ids, ["L2"]);
        assert_eq!(dc.channels(), reference.channels());
        assert_eq!(dc.row_count(), reference.row_count());
        let column = dc.channels().iter().position(|c| c.name == "L2_V").unwrap();
        assert!(dc.rows().nth(1).unwrap()[column].abs() < 1e-8);
        for (a, b) in dc.rows().zip(reference.rows()) {
            assert_eq!(a.len(), b.len());
            for (&x, &y) in a.iter().zip(b) {
                assert!((x - y).abs() <= 1e-8 + 1e-12 * y.abs(), "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn dc_current_drives_passive_loads_and_reports_cutsets() {
        use serde_json::json;
        let base = json!({
            "version":36, "layout":{},
            "simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
            "parts":{
                "I1":{"type":"dcCurrent","parameters":{"current_A":2},"record":{"current":true,"voltage":true}},
                "R":{"type":"resistor","parameters":{"resistance_ohm":10},"record":{"voltage":true}},
                "G":{"type":"ground","parameters":{}}
            },
            "nets":{"out":["I1.n","R.p"],"ref":["I1.p","R.n","G.ref"]}
        });
        let run = |input: &serde_json::Value| {
            let doc = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            super::super::simulate(&doc, || false)
        };
        let check =
            |v: f64, expected: f64| assert!((v - expected).abs() < 1e-8, "{v} vs {expected}");
        let mut parallel = base.clone();
        parallel["parts"]["I2"] = json!({"type":"dcCurrent","parameters":{"current_A":3}});
        parallel["nets"]["out"] = json!(["I1.n", "I2.n", "R.p"]);
        parallel["nets"]["ref"] = json!(["I1.p", "I2.p", "R.n", "G.ref"]);
        for row in run(&parallel).unwrap().rows() {
            check(row[3], 50.);
        }
        for (i, reverse) in [(2., false), (-2., false), (0., false), (2., true)] {
            let mut c = base.clone();
            c["parts"]["I1"]["parameters"]["current_A"] = json!(i);
            if reverse {
                c["nets"]["out"][0] = json!("I1.p");
                c["nets"]["ref"][0] = json!("I1.n");
            }
            let wave = run(&c).unwrap();
            for row in wave.rows() {
                check(row[1], -10. * i);
                check(row[2], i);
                check(row[3], if reverse { -10. * i } else { 10. * i });
            }
        }
        let mut c = base.clone();
        c["parts"]["R"] = json!({"type":"capacitor","parameters":{"capacitance_F":0.001,"initialVoltage_V":0,"esr_ohm":0}});
        let wave = run(&c).unwrap();
        for row in wave.rows() {
            check(row[1], -2000. * row[0]);
        }
        check(wave.rows().last().unwrap()[1], -2.);
        let mut c = base.clone();
        c["parts"]["L"] = json!({"type":"inductor","parameters":{"inductance_H":0.01,"initialCurrent_A":0,"dcr_ohm":0}});
        c["nets"]["out"] = json!(["I1.n", "R.p", "L.p"]);
        c["nets"]["ref"] = json!(["I1.p", "R.n", "G.ref", "L.n"]);
        let v = run(&c).unwrap().rows().last().unwrap()[3];
        assert!((v - 20. / std::f64::consts::E).abs() < 0.01, "{v}");
        for initial in [0, 2] {
            let mut c = base.clone();
            c["parts"]["R"] = json!({"type":"inductor","parameters":{"inductance_H":0.01,"initialCurrent_A":initial,"dcr_ohm":0},"record":{"current":true}});
            check(run(&c).unwrap().rows().last().unwrap()[3], 2.);
        }
        for (kind, params, voltage) in [
            ("dc", json!({"voltage_V":5}), 5.),
            (
                "timedSwitch",
                json!({"initiallyClosed":0,"switchTime_s":1}),
                2e7,
            ),
            ("diode", json!({}), -2e7),
        ] {
            let mut c = base.clone();
            c["parts"]["R"] = json!({"type":kind,"parameters":params});
            if kind == "diode" {
                c["nets"]["out"][1] = json!("R.a");
                c["nets"]["ref"][1] = json!("R.k");
                c["parts"]["I1"]["parameters"]["current_A"] = json!(-2);
            }
            check(run(&c).unwrap().rows().last().unwrap()[1], -voltage);
        }
        let mut c = base.clone();
        c["parts"]["V"] = json!({"type":"dc","parameters":{"voltage_V":5}});
        c["nets"]["ref"][1] = json!("V.n");
        c["nets"]["mid"] = json!(["V.p", "R.n"]);
        check(run(&c).unwrap().rows().last().unwrap()[1], -25.);
        for other in [1, 2] {
            let mut c = base.clone();
            c["parts"]["R"] = json!({"type":"dcCurrent","parameters":{"current_A":other}});
            let error = run(&c).err().unwrap();
            assert!(
                error.message.contains("DC current source cutset"),
                "{error:?}"
            );
            assert_eq!(error.target_id.as_deref(), Some("I1"));
        }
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
        let (wave, warnings, _) = simulate(&circuit, None, None, &mut None, |_| false).unwrap();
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
    fn instant_loop_factors_follow_the_equations_and_reuse_matching_rows() {
        let device = |kind, branch| Device {
            id: if branch == 1 { "V" } else { "C" },
            kind,
            p: Some(0),
            n: None,
            branch: Some(branch),
            record: Record::default(),
            series_resistance: 0.,
            driven: false,
            conducting: false,
        };
        let capacitor = |voltage| {
            device(
                Kind::Storage(Storage::new(Variable::Voltage, 1e-6, voltage)),
                2,
            )
        };
        let at = Sample::step(0.0005, 0.0005);
        let solve = |source, voltage| {
            let devices = [device(source, 1), capacitor(voltage)];
            let mut rows = Rows::new(3, 1e-6, &devices);
            let first = rows.solve_instant(&devices, at, 0., None).is_ok();
            let second = rows.solve_instant(&devices, at, 0., None).is_ok();
            assert_eq!(first, second);
            assert_eq!(rows.instant_factors.entries.len(), 1);
            first
        };
        // Only a driven sine loop replaces the redundant voltage constraint after startup.
        assert!(!solve(Kind::Dc(5.), 5.));
        assert!(!solve(Kind::Sine(0., 1000., 0.), 1e-30));
        assert!(!solve(Kind::Sine(10., 1000., 0.), 1e-9));
        assert!(solve(Kind::Sine(10., 1000., 0.), 0.));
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
        // Rejected probes may change the factor scratch, but the selected
        // short restart must leave the same stages and history as a fresh solve.
        let mut solved_at = None;
        for at in [0.125, 0.0625, 0.1875, 0.125] {
            rows.solve_trial(&devices, Sample::step(at, 0.), None, &mut solved_at)
                .unwrap();
        }
        let mut fresh = Rows::new(2, 0.125, &devices);
        fresh
            .solve(&devices, Sample::step(0.125, 0.), None)
            .unwrap();
        let bits = |r: &Rows| {
            r.stage_x
                .iter()
                .chain(&r.x)
                .copied()
                .chain([r.history[1].0, r.history[1].1])
                .map(f64::to_bits)
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(&rows), bits(&fresh));

        let z: f64 = -0.25;
        let a = 1. - std::f64::consts::FRAC_1_SQRT_2;
        // Without a slope the first step restarts with two half-step BE stages.
        let restart = (1. - z / 2.).powi(-2);
        let tr_bdf2 = (1. + (1. - 2. * a) * z) / (1. - a * z).powi(2);
        let mut expected = 3.;
        for (i, factor) in [restart, tr_bdf2, tr_bdf2, tr_bdf2].into_iter().enumerate() {
            let time = i as f64 * 0.25;
            let sample = Sample::step(time + 0.25, time);
            rows.solve(&devices, sample, None).unwrap();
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

        // Revisit short TR widths after the history has changed. A different
        // resistance or even an adjacent width must not select the old matrix.
        let resistance = |ohms| Kind::Resistance {
            ohms,
            input: Some(0),
        };
        devices[0].kind = resistance(2.);
        let mut rows = Rows::new(2, 1., &devices);
        let mut trials = vec![
            (0.25, 2., false),
            (0.125, 2., false),
            (0.25, 4., false),
            (0.25_f64.next_up(), 2., false),
            (0.25, 2., true),
            (0.125, 2., true),
        ];
        // Alternate until the width index takes over. Then force a collision
        // and check the full key again after the resistance changes.
        for _ in 0..EXPAND_AFTER_HITS {
            trials.extend([(0.25, 2., true), (0.125, 2., true)]);
        }
        let width = 0.25_f64;
        // The first stage, not the full interval, supplies the lookup width.
        let slot = |h: f64| width_index((GAMMA * h).to_bits());
        let collision = (1..100_000)
            .map(|offset| f64::from_bits(width.to_bits() + offset))
            .find(|other| slot(*other) == slot(width))
            .unwrap();
        trials.extend([
            (collision, 2., false),
            (0.125, 2., true),
            (collision, 4., false),
            (0.125, 2., true),
            (width, 2., false),
        ]);
        for (width, ohms, hit) in trials {
            devices[0].kind = resistance(ohms);
            let mut fresh = Rows::new(2, 1., &devices);
            for run in [&mut fresh, &mut rows] {
                run.solve(&devices, Sample::step(width, 0.), None).unwrap();
            }
            assert_eq!(!rows.stamp_matrix, hit, "width={width}, ohms={ohms}");
            assert_eq!(bits(&rows), bits(&fresh));
            rows.commit(&mut devices);
        }
        assert!(rows.older_trials.len() > INITIAL_TRIAL_SLOTS);
    }
}
