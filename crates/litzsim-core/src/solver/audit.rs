//! Observations of accepted electrical samples and the searches that produced them.
use super::{Device, Kind, Sample, System, right_limit::Row, switch_sign};
use crate::circuit::RecordQuantity;
use num_rational::BigRational as Q;
use num_traits::ToPrimitive;
mod linear;

use linear::Linear;
pub(super) use linear::{FloatRows, certifies_row};
pub use linear::{LinearResidual, LinearStatus, ResidualMaximum, ResidualUnit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    pub linear_residual: LinearResidual,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_step_residual: Option<EventStepResidual>,
    pub max_capacitor_voltage_jump: Option<Maximum>,
    pub max_inductor_current_jump: Option<Maximum>,
    pub energy: Energy,
    pub mode_search: ModeSearch,
    pub commutation: Commutation,
    #[serde(default)]
    pub work_counters: WorkCounters,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rectifier_sharing: Vec<RectifierSharing>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventStepResidual {
    pub natural: EventRows,
    pub comparator: EventRows,
    pub short_endpoint: EventRows,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRows {
    #[serde(flatten)]
    pub rows: LinearResidual,
    pub violations: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkCounters {
    pub factor_cache_hits: u64,
    pub factor_misses_fixed_h: u64,
    pub factor_misses_trial_h: u64,
    pub triangular_substitutions: u64,
    pub comparator_trial_solves: u64,
    pub natural_root_trial_solves: u64,
    pub exact_delegations: u64,
    pub departure_exact_solves: u64,
    pub root_pencil_assemblies: u64,
    pub root_determinants: u64,
    pub root_rational_bisections: u64,
    pub remainder_exact_solves: u64,
    pub mode_candidate_visits: u64,
    pub schur_builds: u64,
    pub schur_solves: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RectifierSharing {
    pub start_s: f64,
    pub end_s: f64,
    pub branches: Vec<SharedBranch>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedBranch {
    pub part_id: String,
    pub lower_a: Option<f64>,
    pub upper_a: Option<f64>,
    pub representative_a: f64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Maximum {
    pub value: f64,
    pub unit: String,
    pub time_s: f64,
    pub part_ids: Vec<String>,
}

/// Natural rectifier transitions of the accepted timeline. Startup and
/// commanded edges are not counted.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Commutation {
    /// Distinct accepted coordinates strictly inside a scheduled interval.
    pub internal_splits: u64,
    /// Localized physical transitions. One equality is one event.
    pub natural_events: u64,
    /// Accepted roots located by certified reduced trials.
    #[serde(default)]
    pub reduced_roots: u64,
    /// One-coordinate exact restorations attempted by the reduced path.
    #[serde(default)]
    pub root_reconstructions: u64,
    /// Physical branches switched by those events.
    pub changed_branches: u64,
    /// Events located only by strict endpoint signs of a general margin.
    pub endpoint_sign_events: u64,
    /// Splits after which the same mode resumed from a new history.
    pub same_mode_restarts: u64,
    /// Branches whose departure at a grid start differed from the accepted mode.
    pub grid_changes: u64,
    /// Intervals whose transition was quantized to their end.
    pub unresolved_intervals: Vec<UnresolvedInterval>,
    /// Positive endpoints accepted in binary64 with a margin inside the tie
    /// band that the exact rows did not confirm.
    pub unverified_endpoints: u64,
    /// Minima of the recorded binary64 margins at accepted positive endpoints.
    pub conducting_current: MinimumMargin,
    pub blocking_voltage: MinimumMargin,
    /// Where locating the transitions spent its solves and wall time.
    pub work: CommutationWork,
}

/// Reason for sending a reduced natural-root trial through the exact path.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RootDelegation {
    History,
    Structure,
    Phase,
    Bracket,
    Order,
    Tie,
    Recovery,
    Restart,
}

/// Cost of the natural-transition procedure by stage. The exact mode
/// searches of accepted solves are reported under `modeSearch` instead.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommutationWork {
    /// Bracketing the first exit of the departure mode.
    pub root_search: Work,
    #[serde(skip)]
    pub(super) reduced_roots: u64,
    #[serde(skip)]
    pub(super) root_reconstructions: u64,
    /// Why a candidate was sent through the exact natural-root path.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub root_delegations: std::collections::BTreeMap<RootDelegation, u64>,
    /// Certifying the instantaneous right limit of a localized event.
    pub event_limit: Work,
    /// The complementarity step from the lower to the upper witness.
    pub short_interval: Work,
    /// Resuming the interrupted interval after an event.
    pub remainder: Work,
    /// Deciding the departure mode of an interval from its tied start.
    pub departure: Work,
    /// Confirming an endpoint that stays inside the tie band.
    pub tie_check: Work,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tie_cut: BTreeMap<TieCut, u64>,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    pub calls: u64,
    /// Binary64 trial solves.
    pub f64_solves: u64,
    /// Exact-arithmetic solves or expansions.
    pub exact_solves: u64,
    pub time_s: f64,
    #[serde(default)]
    pub interval_subdivisions: u64,
    #[serde(default)]
    pub interval_checks: u64,
    #[serde(default)]
    pub interval_fast_clears: u64,
    #[serde(default)]
    pub interval_exact_delegations: u64,
    #[serde(default)]
    pub interval_event_attributions: u64,
    #[serde(default)]
    pub interval_start_recomputations: u64,
    #[serde(skip)]
    pub(super) exact_delegations: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_cycles: Option<u64>,
    #[serde(skip)]
    pub(super) pencil_assemblies: u64,
    #[serde(skip)]
    pub(super) determinants: u64,
    #[serde(skip)]
    pub(super) rational_bisections: u64,
    #[serde(skip)]
    pub(super) selected_exact_solves: u64,
    #[serde(skip)]
    pub(super) mode_candidate_visits: u64,
    #[serde(skip)]
    pub(super) schur_builds: u64,
    #[serde(skip)]
    pub(super) schur_solves: u64,
}

impl Work {
    /// Count one call and the wall time of `run`.
    pub(super) fn timed<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        let start = Instant::now();
        let cycles = self.start_cycles();
        self.calls += 1;
        let result = run(self);
        self.add_cycles(cycles, 0);
        self.time_s += start.elapsed().as_secs_f64();
        result
    }

    pub(super) fn start_cycles(&self) -> Option<u64> {
        self.thread_cycles.and_then(|_| super::thread_cycles())
    }

    pub(super) fn add_cycles(&mut self, start: Option<u64>, nested_cycles: u64) {
        if let Some(total) = &mut self.thread_cycles {
            *total += start
                .and_then(|start| super::thread_cycles()?.checked_sub(start))
                .unwrap_or_default()
                .saturating_sub(nested_cycles);
        }
    }

    fn add(&mut self, other: &Self) {
        self.calls += other.calls;
        self.interval_checks += other.interval_checks;
        self.interval_fast_clears += other.interval_fast_clears;
        self.interval_subdivisions += other.interval_subdivisions;
        self.interval_exact_delegations += other.interval_exact_delegations;
        self.interval_event_attributions += other.interval_event_attributions;
        self.interval_start_recomputations += other.interval_start_recomputations;
        self.f64_solves += other.f64_solves;
        self.exact_solves += other.exact_solves;
        self.time_s += other.time_s;
        self.exact_delegations += other.exact_delegations;
        if let Some(cycles) = other.thread_cycles {
            *self.thread_cycles.get_or_insert(0) += cycles;
        }
        self.pencil_assemblies += other.pencil_assemblies;
        self.determinants += other.determinants;
        self.rational_bisections += other.rational_bisections;
        self.selected_exact_solves += other.selected_exact_solves;
        self.mode_candidate_visits += other.mode_candidate_visits;
        self.schur_builds += other.schur_builds;
        self.schur_solves += other.schur_solves;
    }
}

impl CommutationWork {
    pub(super) fn new(thread_cycles: Option<u64>) -> Self {
        let stage = Work {
            thread_cycles,
            ..Work::default()
        };
        Self {
            root_search: stage,
            event_limit: stage,
            short_interval: stage,
            remainder: stage,
            departure: stage,
            tie_check: stage,
            ..Self::default()
        }
    }
    pub(super) fn count_solver_work(&self, counters: &mut WorkCounters) {
        counters.natural_root_trial_solves +=
            self.root_search.f64_solves + self.root_search.exact_solves;
        counters.exact_delegations +=
            self.event_limit.exact_delegations + self.tie_check.exact_solves;
        counters.departure_exact_solves += self.departure.selected_exact_solves;
        counters.root_pencil_assemblies += self.root_search.pencil_assemblies;
        counters.root_determinants += self.root_search.determinants;
        counters.root_rational_bisections += self.root_search.rational_bisections;
        counters.remainder_exact_solves +=
            self.remainder.exact_solves + self.remainder.selected_exact_solves;
        counters.mode_candidate_visits +=
            self.event_limit.mode_candidate_visits + self.departure.mode_candidate_visits;
        counters.schur_builds += self.root_search.schur_builds;
        counters.schur_solves += self.root_search.schur_solves;
    }

    /// Move the counts gathered since the last accepted sample into `self`.
    pub(super) fn absorb(&mut self, other: &mut Self) {
        self.root_search.add(&other.root_search);
        self.reduced_roots += other.reduced_roots;
        self.root_reconstructions += other.root_reconstructions;
        for (reason, count) in std::mem::take(&mut other.root_delegations) {
            *self.root_delegations.entry(reason).or_default() += count;
        }
        self.event_limit.add(&other.event_limit);
        self.short_interval.add(&other.short_interval);
        self.remainder.add(&other.remainder);
        self.departure.add(&other.departure);
        self.tie_check.add(&other.tie_check);
        for (reason, calls) in &other.tie_cut {
            *self.tie_cut.entry(*reason).or_default() += calls;
        }
        *other = Self::new(other.root_search.thread_cycles.map(|_| 0));
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedInterval {
    pub start_s: f64,
    pub end_s: f64,
    /// Physical branches whose accepted mode differs from the departure.
    pub changed_branches: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MinimumMargin {
    pub count: u64,
    pub minimum: Option<Maximum>,
}

impl MinimumMargin {
    fn observe(&mut self, value: f64, unit: &str, time_s: f64, id: &str) {
        self.count += 1;
        if self.minimum.as_ref().is_none_or(|m| value < m.value) {
            self.minimum = Some(Maximum {
                value,
                unit: unit.to_owned(),
                time_s,
                part_ids: vec![id.to_owned()],
            });
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Quantity {
    /// Absent numerically when the aggregate exceeds binary64 range.
    pub value: Option<f64>,
    pub unit: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Energy {
    pub supplied_work: Quantity,
    pub resistor_loss: Quantity,
    pub capacitor_esr_loss: Quantity,
    pub source_internal_loss: Quantity,
    pub stored_energy_change: Quantity,
    pub continuous_residual: Quantity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub be_endpoint_residual: Option<Quantity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub be_numerical_dissipation: Option<Quantity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trapezoidal_midpoint: Option<MidpointEnergy>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MidpointEnergy {
    pub residual: Quantity,
    pub max_absolute_residual: Option<Maximum>,
    pub measured_intervals: u64,
    pub excluded_intervals: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeSearch {
    pub startup: SearchTotals,
    pub boundary: SearchTotals,
    pub positive_step: SearchTotals,
    pub trial: SearchTotals,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchTotals {
    pub solves: u64,
    pub choices: BTreeMap<usize, u64>,
    pub tied_choices: BTreeMap<usize, u64>,
    pub unknown_ties: u64,
    pub exact_search_width: BTreeMap<usize, u64>,
    pub f64_iterations: u64,
    pub f64_eliminations: u64,
    #[serde(default)]
    pub residual_delegations: u64,
    pub exact_certifications: u64,
    pub distinct_exact_modes: u64,
    pub exact_cache_reuses: u64,
    pub outcomes: BTreeMap<SearchOutcome, u64>,
    pub exact_time_s: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tie_cut: BTreeMap<TieCut, u64>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TieCut {
    Certified,
    NoCut,
    Representative,
    Margin,
    Unsupported,
    EventHistory,
}

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchOutcome {
    #[default]
    Exhausted,
    StrictMargins,
    UniqueStep,
    NonFiniteSolution,
    DistinctOutputs,
    NonUniqueMode,
    UnboundedMode,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Phase {
    Startup,
    Boundary,
    PositiveStep,
    Observation,
    Trial,
}

impl Phase {
    pub(super) fn accepted(sample: Sample) -> Self {
        if sample.h > 0.0 {
            Self::PositiveStep
        } else if sample.time == 0.0 {
            Self::Startup
        } else {
            Self::Boundary
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Power {
    source_port: f64,
    resistor: f64,
    esr: f64,
    internal: f64,
}

impl Power {
    fn at(devices: &[Device<'_>], x: &[f64]) -> Self {
        let mut power = Self::default();
        for d in devices {
            match d.kind {
                Kind::Resistance { ohms, .. } if ohms.is_finite() => {
                    let current = d.signal(RecordQuantity::Current, x);
                    power.resistor += d.voltage(x) * current;
                }
                Kind::Storage(s)
                    if s.variable == super::Variable::Voltage && d.series_resistance != 0.0 =>
                {
                    let current = x[d.branch()];
                    power.esr += (d.series_resistance * current) * current;
                }
                Kind::Dc(_) | Kind::Sine(..) => {
                    let current = x[d.branch()];
                    let internal = (d.series_resistance * current) * current;
                    power.source_port -= d.voltage(x) * current;
                    power.internal += internal;
                }
                _ => {}
            }
        }
        power
    }

    fn integrate(&mut self, start: Self, end: Self, h: f64) {
        let half = h / 2.0;
        self.source_port += half * start.source_port + half * end.source_port;
        self.resistor += half * start.resistor + half * end.resistor;
        self.esr += half * start.esr + half * end.esr;
        self.internal += half * start.internal + half * end.internal;
    }

    fn net(self) -> f64 {
        self.source_port - self.resistor - self.esr
    }
}

#[derive(Default)]
struct MidpointBalance {
    right: Vec<f64>,
    open_switches: Vec<bool>,
    voltage_modes: super::dependent::Cache,
    elapsed: Option<f64>,
    residual: f64,
    maximum: Option<Maximum>,
    measured: u64,
    excluded: u64,
}

impl MidpointBalance {
    fn start(&mut self, devices: &[Device<'_>], x: &[f64]) {
        self.right.clear();
        self.right.extend_from_slice(x);
        self.open_switches.clear();
        self.open_switches
            .extend(devices.iter().map(Device::is_open_switch));
    }

    fn observe(&mut self, devices: &[Device<'_>], end: &[f64], sample: Sample, delta_energy: f64) {
        let h = self.elapsed.take().unwrap_or(sample.h);
        // Tellegen applies to the averages on one fixed mode. A driven
        // dependent capacitor uses a differentiated constraint, and does not
        // necessarily integrate its current by the trapezoidal rule.
        if self.right.len() != end.len()
            || devices.iter().zip(&self.open_switches).any(|(d, &open)| {
                d.is_open_switch() != open || d.storage().is_some_and(|s| s.slope.is_none())
            })
            || self
                .voltage_modes
                .get(devices, end.len(), sample)
                .is_some_and(|mode| mode.driven(devices))
        {
            self.excluded += 1;
            return;
        }
        let mut net = 0.;
        for d in devices {
            let v = || 0.5 * d.voltage(&self.right) + 0.5 * d.voltage(end);
            let i = || 0.5 * self.right[d.branch()] + 0.5 * end[d.branch()];
            match d.kind {
                Kind::Resistance { ohms, .. } if ohms.is_finite() => {
                    let v = v();
                    net -= (v / ohms) * v;
                }
                Kind::Storage(s)
                    if s.variable == super::Variable::Voltage && d.series_resistance != 0.0 =>
                {
                    let i = i();
                    net -= (d.series_resistance * i) * i;
                }
                // The port work already subtracts the loss in the source's
                // internal resistor.
                Kind::Dc(_) | Kind::Sine(..) => net -= v() * i(),
                _ => {}
            }
        }
        let residual = delta_energy - h * net;
        self.measured += 1;
        self.residual += residual;
        maximum(
            &mut self.maximum,
            residual.abs(),
            "J",
            sample.time,
            Vec::new,
        );
    }
}

fn maximum(
    max: &mut Option<Maximum>,
    value: f64,
    unit: &str,
    time_s: f64,
    part_ids: impl FnOnce() -> Vec<String>,
) {
    if value.is_finite() && max.as_ref().is_none_or(|previous| value > previous.value) {
        *max = Some(Maximum {
            value,
            unit: unit.into(),
            time_s,
            part_ids: part_ids(),
        });
    }
}

#[derive(Default)]
pub(super) struct Collector {
    fixed_h: f64,
    pub(super) exact_candidate_solves: u64,
    pub(super) work_counters: WorkCounters,
    trapezoidal: bool,
    linear: Linear,
    natural_rows: Linear,
    comparator_rows: Linear,
    short_endpoint_rows: Linear,
    pub(super) commutation: Commutation,
    capacitor_jump: Option<Maximum>,
    inductor_jump: Option<Maximum>,
    storage: Vec<(usize, f64)>,
    right_power: Power,
    midpoint: MidpointBalance,
    integrated: Power,
    stored_change: f64,
    be_residual: f64,
    dissipation: f64,
    mode_search: ModeSearch,
    rectifier_sharing: Vec<RectifierSharing>,
}

impl Collector {
    #[cfg(feature = "kernel-comparison")]
    pub(super) fn observe_comparison(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        rows: &FloatRows,
        x: &[f64],
    ) {
        self.linear.begin();
        self.linear.f64(devices, sample, rows, x);
        if sample.h == 0. {
            for device in devices {
                if let Some(sign) = switch_sign(device) {
                    if device.conducting {
                        self.commutation.conducting_current.observe(
                            sign * x[device.branch()],
                            "A",
                            sample.time,
                            device.id,
                        );
                    } else {
                        self.commutation.blocking_voltage.observe(
                            -sign * device.voltage(x),
                            "V",
                            sample.time,
                            device.id,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn new(devices: &[Device<'_>], trapezoidal: bool, fixed_h: f64) -> Self {
        Self {
            trapezoidal,
            fixed_h,
            storage: devices
                .iter()
                .enumerate()
                .filter_map(|(index, d)| d.storage().map(|s| (index, s.state)))
                .collect(),
            ..Self::default()
        }
    }

    pub(super) fn observe_localized_arrival(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        events: &[super::commutation::Root],
        history: Option<&super::commutation::Root>,
        relative_elapsed: bool,
        left: &[f64],
        comparator: bool,
        use_event_rows_for_linear: bool,
    ) {
        let elapsed_origin = if relative_elapsed { None } else { history };
        let first = &events[0];
        let h = first.elapsed_since(elapsed_origin);
        if h > 0. {
            if self.trapezoidal && sample.h > 0. {
                self.midpoint.elapsed = Some(h);
            }
            let step = Sample { h, ..sample };
            let rows = first.event_rows(devices, step, history);
            self.observe_event_step(
                devices,
                step,
                rows,
                left,
                comparator,
                use_event_rows_for_linear,
            );
        }
        if events.len() > 1 {
            let mut mode = devices.to_vec();
            for pair in events.windows(2) {
                let (prior, event) = (&pair[0], &pair[1]);
                for &j in prior.branches.iter().chain(&event.arrival_changes) {
                    mode[j].conducting = !mode[j].conducting;
                }
                let h = event.elapsed_since(Some(prior));
                if h > 0. {
                    let step = Sample { h, ..sample };
                    let rows = event.event_rows(&mode, step, Some(prior));
                    let left: Vec<_> = event
                        .left
                        .iter()
                        .map(|q| q.to_f64().expect("finite event output"))
                        .collect();
                    self.observe_event_step(&mode, step, rows, &left, comparator, false);
                }
            }
        }
    }

    fn observe_event_step(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        rows: ExactRows,
        x: &[f64],
        comparator: bool,
        use_event_rows_for_linear: bool,
    ) {
        let mut observed = Linear::default();
        observed.exact(devices, sample, Some(rows), x);
        if comparator {
            observed.copy_pending_to(&mut self.comparator_rows, x.len());
        }
        observed.copy_pending_to(&mut self.natural_rows, x.len());
        if use_event_rows_for_linear {
            // The DC arrival's positive rows are also its accepted linear
            // rows. Move the same reading into the timeline's pending sample.
            self.linear.replace_pending(observed);
        }
    }

    pub(super) fn start_interval(&mut self, devices: &[Device<'_>], x: &[f64]) {
        if self.trapezoidal {
            self.midpoint.start(devices, x);
        }
    }

    pub(super) fn retain_event_rows(&mut self, retain: bool) {
        self.linear.retain_pending_max = retain;
    }

    pub(super) fn observe_event_endpoint(
        &mut self,
        comparator: bool,
        witness: Option<bool>,
        size: usize,
    ) {
        if comparator {
            self.linear.copy_pending_to(&mut self.comparator_rows, size);
        }
        if let Some(upper) = witness {
            let rows = if upper {
                &mut self.short_endpoint_rows
            } else {
                &mut self.natural_rows
            };
            self.linear.copy_pending_to(rows, size);
        }
    }

    // Natural limits solve the boundary constitutive equations with the
    // isolated source and storage coordinates, even when the preceding
    // integration interval has positive length.
    pub(super) fn observe_instant(
        &mut self,
        devices: &[Device<'_>],
        x: &[f64],
        root: Option<&super::commutation::Root>,
        sample: Sample,
    ) {
        self.linear.begin();
        self.linear.exact(
            devices,
            sample,
            Some(ExactRows::instant(devices, x.len(), sample, root)),
            x,
        );
    }

    pub(super) fn observe_sharing(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        ranges: &[super::right_limit::sharing::Range],
        values: &[f64],
    ) {
        if ranges.is_empty() {
            return;
        }
        let branches = ranges
            .iter()
            .map(|range| {
                let device = devices
                    .iter()
                    .find(|d| d.branch == Some(range.branch))
                    .unwrap();
                SharedBranch {
                    part_id: device.id.into(),
                    lower_a: range.low.as_ref().and_then(ToPrimitive::to_f64),
                    upper_a: range.high.as_ref().and_then(ToPrimitive::to_f64),
                    representative_a: values[range.branch],
                }
            })
            .collect();
        self.rectifier_sharing.push(RectifierSharing {
            start_s: sample.interval_start,
            end_s: sample.time,
            branches,
        });
    }

    /// One localized event of the arriving display group.
    pub(super) fn event(&mut self, root: &super::commutation::Root, internal: bool) {
        let changed = root.arrival_changes.len() + root.branches.len();
        let c = &mut self.commutation;
        c.internal_splits += u64::from(internal);
        if changed == 0 {
            c.same_mode_restarts += 1;
        } else {
            c.natural_events += 1;
            c.changed_branches += changed as u64;
        }
    }

    /// One witness of a general exit became a boundary. `changed` counts
    /// the physical branches that switched on arriving there and in its
    /// right limit.
    pub(super) fn split(&mut self, internal: bool, changed: usize) {
        let c = &mut self.commutation;
        c.internal_splits += u64::from(internal);
        if changed == 0 {
            c.same_mode_restarts += 1;
        } else {
            c.natural_events += 1;
            c.changed_branches += changed as u64;
            c.endpoint_sign_events += 1;
        }
    }

    /// The departure of a grid step replaces the accepted endpoint as the
    /// start of the next interval's power quadrature.
    pub(super) fn grid_change(&mut self, branches: usize, devices: &[Device<'_>], x: &[f64]) {
        self.commutation.grid_changes += branches as u64;
        self.right_power = Power::at(devices, x);
    }

    pub(super) fn commit_sample(&mut self, devices: &[Device<'_>], x: &[f64], sample: Sample) {
        self.linear.commit();
        let mut delta_energy = 0.0;
        let mut dissipation = 0.0;
        for (index, previous) in &mut self.storage {
            let device = &devices[*index];
            let storage = device.storage().expect("storage device");
            let coefficient = storage.scale;
            let state = storage.state;
            let (jump, unit) = match storage.variable {
                super::Variable::Voltage => (&mut self.capacitor_jump, "V"),
                super::Variable::Current => (&mut self.inductor_jump, "A"),
            };
            let delta = state - *previous;
            if sample.h > 0.0 {
                delta_energy += (coefficient * (0.5 * state + 0.5 * *previous)) * delta;
                dissipation += (coefficient * (0.5 * delta)) * delta;
            } else {
                maximum(jump, delta.abs(), unit, sample.time, || {
                    vec![device.id.into()]
                });
            }
            *previous = state;
        }
        let power = Power::at(devices, x);
        if sample.h > 0.0 {
            for d in devices {
                if let Some(sign) = switch_sign(d) {
                    if d.conducting {
                        self.commutation.conducting_current.observe(
                            sign * x[d.branch()],
                            "A",
                            sample.time,
                            d.id,
                        );
                    } else {
                        self.commutation.blocking_voltage.observe(
                            -sign * d.voltage(x),
                            "V",
                            sample.time,
                            d.id,
                        );
                    }
                }
            }
            if self.trapezoidal {
                self.midpoint.observe(devices, x, sample, delta_energy);
            }
            self.stored_change += delta_energy;
            self.dissipation += dissipation;
            self.be_residual += delta_energy - sample.h * power.net() + dissipation;
            self.integrated.integrate(self.right_power, power, sample.h);
        }
        self.right_power = power;
    }

    pub(super) fn finish(mut self) -> Audit {
        self.commutation
            .work
            .count_solver_work(&mut self.work_counters);
        self.commutation.reduced_roots = self.commutation.work.reduced_roots;
        self.commutation.root_reconstructions = self.commutation.work.root_reconstructions;
        let joules = |value: f64| Quantity {
            value: value.is_finite().then_some(value),
            unit: "J".into(),
        };
        Audit {
            linear_residual: self.linear.finish(),
            event_step_residual: Some(EventStepResidual {
                natural: self.natural_rows.finish_event(),
                comparator: self.comparator_rows.finish_event(),
                short_endpoint: self.short_endpoint_rows.finish_event(),
            }),
            commutation: self.commutation,
            work_counters: self.work_counters,
            max_capacitor_voltage_jump: self.capacitor_jump,
            max_inductor_current_jump: self.inductor_jump,
            energy: Energy {
                supplied_work: joules(self.integrated.source_port + self.integrated.internal),
                resistor_loss: joules(self.integrated.resistor),
                capacitor_esr_loss: joules(self.integrated.esr),
                source_internal_loss: joules(self.integrated.internal),
                stored_energy_change: joules(self.stored_change),
                continuous_residual: joules(self.stored_change - self.integrated.net()),
                be_endpoint_residual: (!self.trapezoidal).then(|| joules(self.be_residual)),
                be_numerical_dissipation: (!self.trapezoidal).then(|| joules(self.dissipation)),
                trapezoidal_midpoint: self.trapezoidal.then(|| MidpointEnergy {
                    residual: joules(self.midpoint.residual),
                    max_absolute_residual: self.midpoint.maximum,
                    measured_intervals: self.midpoint.measured,
                    excluded_intervals: self.midpoint.excluded,
                }),
            },
            mode_search: self.mode_search,
            rectifier_sharing: self.rectifier_sharing,
        }
    }
}

/// Pre-elimination rows after voltage reconciliation, with the accepted state
/// substituted on the right-hand side. Keep the original rational coefficients.
pub(super) struct ExactRows {
    matrix: Vec<Row>,
    rhs: Row,
}

impl ExactRows {
    pub(in crate::solver) fn instant(
        devices: &[Device<'_>],
        n: usize,
        sample: Sample,
        root: Option<&super::commutation::Root>,
    ) -> Self {
        use super::constitutive::{Dynamics, assemble_exact};
        // Without event coordinates or exact winding history, the branch
        // stamps already use the same source and storage values as Dynamics.
        // Take the stamped RHS directly.
        if root.is_none() && devices.iter().all(|d| d.winding_history.is_none()) {
            let mut matrix = vec![vec![Q::from_integer(0.into()); n + 1]; n];
            assemble_exact(&mut matrix, devices, sample, None);
            let rhs = matrix
                .iter_mut()
                .map(|row| -row.pop().expect("augmented row"))
                .collect();
            return Self { matrix, rhs };
        }
        let model = Dynamics::at(devices, n, sample, root);
        let mut matrix = vec![vec![Q::from_integer(0.into()); n + model.initial.len()]; n];
        assemble_exact(&mut matrix, devices, sample, Some(&model));
        Self::new(&matrix, &model.initial, n)
    }

    pub(in crate::solver) fn uncertified_row(&self, x: &[f64]) -> Option<usize> {
        linear::uncertified_exact_row(self, x)
    }

    pub(super) fn new(rows: &[Row], state: &[Q], n: usize) -> Self {
        Self {
            matrix: rows.iter().map(|row| row[..n].to_vec()).collect(),
            rhs: rows
                .iter()
                .map(|row| -super::right_limit::dot(&row[n..], state))
                .collect(),
        }
    }
}

pub(super) struct Search<'a> {
    collector: Option<&'a mut Collector>,
    phase: Phase,
    choices: usize,
    ties: Option<usize>,
    iterations: u64,
    eliminations: u64,
    residual_delegations: u64,
    exact_start: Option<Instant>,
    exact_width: Option<usize>,
    exact_calls: u64,
    cache_reuses: u64,
    outcome: SearchOutcome,
}

impl<'a> Search<'a> {
    pub(super) fn is_positive_step(&self) -> bool {
        self.phase == Phase::PositiveStep
    }

    pub(super) fn tie_cut(&mut self, result: TieCut) {
        if let Some(audit) = &mut self.collector {
            *audit
                .mode_search
                .positive_step
                .tie_cut
                .entry(result)
                .or_default() += 1;
        }
    }

    pub(super) fn accept_tie_cut(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        rows: Option<ExactRows>,
        x: &[f64],
        ties: usize,
    ) {
        self.ties(ties);
        self.tie_cut(TieCut::Certified);
        if let Some(audit) = &mut self.collector {
            audit
                .linear
                .record(false, |linear| linear.exact(devices, sample, rows, x));
        }
    }

    pub(super) fn new(mut collector: Option<&'a mut Collector>, phase: Phase) -> Self {
        // A new candidate for the timeline supersedes any pending observation.
        // Trials count as search work without touching the pending sample.
        if !matches!(phase, Phase::Trial | Phase::Observation)
            && let Some(audit) = collector.as_deref_mut()
        {
            audit.linear.begin();
        }
        Self {
            collector,
            phase,
            choices: 0,
            ties: None,
            iterations: 0,
            eliminations: 0,
            residual_delegations: 0,
            exact_start: None,
            exact_width: None,
            exact_calls: 0,
            cache_reuses: 0,
            outcome: SearchOutcome::Exhausted,
        }
    }

    pub(super) fn choices(&mut self, devices: &[Device<'_>]) {
        if self.collector.is_some() {
            self.choices = devices.iter().filter(|d| switch_sign(d).is_some()).count();
        }
    }

    pub(super) fn f64_iteration(&mut self) {
        self.iterations += 1;
    }
    pub(super) fn elimination(&mut self, sample: Sample) {
        self.eliminations += 1;
        if let Some(audit) = &mut self.collector {
            if sample.is_fixed_h(audit.fixed_h) {
                audit.work_counters.factor_misses_fixed_h += 1;
            } else {
                audit.work_counters.factor_misses_trial_h += 1;
            }
        }
    }
    pub(super) fn factor_cache_hit(&mut self) {
        if let Some(audit) = &mut self.collector {
            audit.work_counters.factor_cache_hits += 1;
        }
    }
    pub(super) fn triangular_substitution(&mut self) {
        if let Some(audit) = &mut self.collector {
            audit.work_counters.triangular_substitutions += 1;
        }
    }
    pub(super) fn residual_delegation(&mut self) {
        self.residual_delegations += 1;
    }
    pub(super) fn ties(&mut self, ties: usize) {
        self.ties = Some(ties);
    }
    pub(super) fn exact_delegation(&mut self) {
        if let Some(audit) = &mut self.collector {
            audit.work_counters.exact_delegations += 1;
        }
    }
    pub(super) fn exact_start(&mut self) {
        self.exact_delegation();
        if self.collector.is_some() {
            self.ties = None;
            self.exact_start = Some(Instant::now());
        }
    }
    pub(super) fn exact_width(&mut self, width: usize, certified: bool) {
        self.exact_width = Some(width);
        if certified {
            self.ties(width);
        }
    }
    pub(super) fn visits(&self) -> u64 {
        self.iterations + self.exact_calls + self.cache_reuses
    }

    pub(super) fn schur_build(&mut self) {
        if let Some(audit) = &mut self.collector {
            audit.work_counters.schur_builds += 1;
        }
    }

    pub(super) fn schur_solve(&mut self) {
        if let Some(audit) = &mut self.collector {
            audit.work_counters.schur_solves += 1;
        }
    }

    pub(super) fn exact_visit(&mut self) {
        self.exact_calls += 1;
    }
    pub(super) fn reuse(&mut self) {
        self.cache_reuses += 1;
    }
    pub(super) fn outcome(&mut self, outcome: SearchOutcome) {
        self.outcome = outcome;
    }

    /// The solve was not accepted. Count it with the other trials.
    pub(super) fn discard(&mut self) {
        self.phase = Phase::Trial;
    }

    pub(super) fn records_rows(&self) -> bool {
        self.phase != Phase::Trial
    }

    pub(super) fn observes_rows(&self) -> bool {
        self.collector.is_some() && self.phase != Phase::Trial
    }

    /// Accept binary64 values of this mode. `confirmed` tells that the exact
    /// rows of the mode certified every margin inside the tie band.
    pub(super) fn accept_f64(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        system: &System,
        confirmed: bool,
    ) {
        let x = &system.rhs;
        if self.phase == Phase::PositiveStep
            && !confirmed
            && let Some(audit) = self.collector.as_deref_mut()
            && devices.iter().any(|d| {
                switch_sign(d).is_some_and(|sign| {
                    let margin = if d.conducting {
                        x[d.branch()]
                    } else {
                        -d.voltage(x)
                    };
                    sign * margin <= super::SWITCH_EPSILON
                })
            })
        {
            audit.commutation.unverified_endpoints += 1;
        }
        if self.observes_rows()
            && let Some(audit) = self.collector.as_deref_mut()
        {
            audit
                .linear
                .record(self.phase == Phase::Observation, |linear| {
                    linear.f64(devices, sample, &system.original_rows, x);
                });
        }
    }

    pub(super) fn accept_sharing(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        ranges: &[super::right_limit::sharing::Range],
        values: &[f64],
    ) {
        if !matches!(self.phase, Phase::Trial)
            && let Some(audit) = &mut self.collector
        {
            audit.observe_sharing(devices, sample, ranges, values);
        }
    }

    pub(super) fn accept_exact(
        &mut self,
        devices: &[Device<'_>],
        sample: Sample,
        rows: Option<ExactRows>,
        x: &[f64],
        derivatives: &super::right_limit::Series,
    ) {
        if self.collector.is_some() {
            self.ties(
                devices
                    .iter()
                    .filter(|device| {
                        switch_sign(device).is_some()
                            && super::right_limit::tied(device, derivatives)
                    })
                    .count(),
            );
        }
        if self.observes_rows()
            && let Some(audit) = self.collector.as_deref_mut()
        {
            audit
                .linear
                .record(self.phase == Phase::Observation, |linear| {
                    linear.exact(devices, sample, rows, x);
                });
        }
    }
}

impl Drop for Search<'_> {
    fn drop(&mut self) {
        let visits = self.visits();
        let Some(audit) = self.collector.as_deref_mut() else {
            return;
        };
        audit.work_counters.mode_candidate_visits += visits;
        audit.exact_candidate_solves += self.exact_calls;
        let totals = match self.phase {
            Phase::Startup => &mut audit.mode_search.startup,
            Phase::Boundary => &mut audit.mode_search.boundary,
            Phase::PositiveStep => &mut audit.mode_search.positive_step,
            Phase::Trial | Phase::Observation => &mut audit.mode_search.trial,
        };
        totals.solves += 1;
        *totals.choices.entry(self.choices).or_default() += 1;
        if let Some(ties) = self.ties {
            *totals.tied_choices.entry(ties).or_default() += 1;
        } else {
            totals.unknown_ties += 1;
        }
        if let Some(width) = self.exact_width {
            *totals.exact_search_width.entry(width).or_default() += 1;
        }
        totals.f64_iterations += self.iterations;
        totals.f64_eliminations += self.eliminations;
        totals.residual_delegations += self.residual_delegations;
        totals.exact_certifications += self.exact_calls;
        // Enumeration visits each label once. The seeded label, if encountered
        // again, consumes its cached result without a second certification.
        totals.distinct_exact_modes += self.exact_calls;
        totals.exact_cache_reuses += self.cache_reuses;
        *totals.outcomes.entry(self.outcome).or_default() += 1;
        if let Some(start) = self.exact_start {
            totals.exact_time_s += start.elapsed().as_secs_f64();
        }
    }
}
