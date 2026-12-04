//! Temporary #257 instrumentation. Enable phase timing and detailed traces
//! independently so exact rows and JSON serialization never enter phase timing.
use super::{Device, audit::Work, right_limit::Row, switch_sign};
use num_traits::{Signed, Zero};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Phase {
    Other,
    Propagation,
    Comparator,
    Roots,
    Right,
    Departure,
    AuditOutput,
}

thread_local! {
    static TIMING: Cell<bool> = const { Cell::new(false) };
    static DETAILS: Cell<bool> = const { Cell::new(false) };
    static CURRENT: Cell<Phase> = const { Cell::new(Phase::Other) };
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_CYCLES: Cell<Option<u64>> = const { Cell::new(None) };
    static CYCLES: RefCell<[u64; 7]> = RefCell::default();
    static TOTALS: RefCell<[Duration; 7]> = RefCell::default();
    static ROWS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    pub(super) static MARGIN: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn detailed() -> bool {
    DETAILS.get()
}
pub(super) fn row(value: Value) {
    ROWS.with_borrow_mut(|rows| rows.push(value));
}

pub(super) struct Run;
impl Run {
    pub(super) fn start() -> Self {
        TIMING.set(std::env::var_os("LITZSIM_257_PHASES").is_some());
        DETAILS.set(std::env::var_os("LITZSIM_257_ROWS").is_some());
        if TIMING.get() {
            CURRENT.set(Phase::Other);
            LAST.set(Some(Instant::now()));
            LAST_CYCLES.set(
                std::env::var_os("LITZSIM_257_CYCLES")
                    .is_some()
                    .then(super::thread_cycles)
                    .flatten(),
            );
        }
        Self
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if TIMING.replace(false) {
            transition(Phase::Other);
            let t = TOTALS.take().map(|x| x.as_secs_f64());
            let c = CYCLES.take();
            let keys = [
                "other",
                "propagation",
                "comparator",
                "roots",
                "right",
                "departure",
                "audit_output",
            ];
            let times: std::collections::BTreeMap<_, _> = keys.into_iter().zip(t).collect();
            let cycles: std::collections::BTreeMap<_, _> = keys.into_iter().zip(c).collect();
            eprintln!("{}", json!({"phase_s": times, "phase_cycles": cycles}));
        }
        if DETAILS.replace(false) {
            for r in ROWS.take() {
                eprintln!("{r}");
            }
        }
    }
}

fn transition(to: Phase) -> Phase {
    let now = Instant::now();
    let from = CURRENT.replace(to);
    if let Some(last) = LAST.replace(Some(now)) {
        TOTALS.with_borrow_mut(|t| t[from as usize] += now - last);
    }
    if let Some(last) = LAST_CYCLES.get()
        && let Some(now) = super::thread_cycles()
    {
        LAST_CYCLES.set(Some(now));
        CYCLES.with_borrow_mut(|c| c[from as usize] += now.saturating_sub(last));
    }
    from
}
pub(super) struct Scope(Option<Phase>);
impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(from) = self.0 {
            transition(from);
        }
    }
}
pub(super) fn scope(phase: Phase) -> Scope {
    Scope(TIMING.get().then(|| transition(phase)))
}
pub(super) fn measure<T>(phase: Phase, run: impl FnOnce() -> T) -> T {
    let _scope = scope(phase);
    run()
}

pub(super) fn labels(devices: &[Device<'_>]) -> Value {
    json!(
        devices
            .iter()
            .filter_map(|d| Some((d.id, d.mode_coefficient()?)))
            .collect::<Vec<_>>()
    )
}

pub(super) fn zero_ties(devices: &[Device<'_>], values: &Row) -> Vec<String> {
    devices
        .iter()
        .filter(|d| {
            switch_sign(d).is_some() && super::right_limit::rectifier_margin(d, values).is_zero()
        })
        .map(|d| d.id.to_owned())
        .collect()
}

#[derive(Default)]
pub(super) struct Departure {
    pub(super) generated_order: Option<usize>,
    pub(super) decisive_order: Option<usize>,
    pub(super) initial_negative_order: Option<usize>,
}
impl Departure {
    pub(super) fn series(&mut self, mode: &[Device<'_>], rows: &[Row], initial: bool) {
        if !detailed() {
            return;
        }
        let generated = rows.len() - 1;
        self.generated_order = Some(self.generated_order.map_or(generated, |x| x.max(generated)));
        for d in mode.iter().filter(|d| switch_sign(d).is_some()) {
            if let Some((k, m)) = rows
                .iter()
                .enumerate()
                .map(|(k, r)| (k, super::right_limit::rectifier_margin(d, r)))
                .find(|(_, m)| !m.is_zero())
            {
                self.decisive_order = Some(self.decisive_order.map_or(k, |x| x.max(k)));
                if initial && m.is_negative() {
                    self.initial_negative_order =
                        Some(self.initial_negative_order.map_or(k, |x| x.min(k)));
                }
            }
        }
    }
    pub(super) fn record(
        self,
        time: f64,
        elapsed: Duration,
        changed: bool,
        before: Work,
        after: Work,
    ) {
        row(
            json!({"departure":time, "seconds":elapsed.as_secs_f64(), "changed":changed,
            "generated_order":self.generated_order, "decisive_order":self.decisive_order,
            "initial_negative_order":self.initial_negative_order, "exact_attempts":after.exact_solves-before.exact_solves}),
        );
    }
}
