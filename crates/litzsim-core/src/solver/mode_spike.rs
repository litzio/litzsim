use super::{
    ComparatorEdge, Device, Error, Kind, Sample,
    mode_spike_reduced::{Cache, Method},
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufWriter, Write};

#[derive(Clone, Copy, Debug)]
pub(super) enum Purpose {
    Other,
    Comparator,
    Natural,
}

const PURPOSES: [&str; 3] = ["other", "comparator", "natural"];
const LENGTHS: [&str; 4] = ["zero", "nominal_bits", "nominal_roundoff", "split"];
const OUTCOMES: [&str; 3] = ["hit", "miss", "uncached"];

struct Counts {
    step: f64,
    values: [[[[u64; 3]; 4]; 2]; 3],
    reduced: [[u64; 3]; 3],
    accepted: [u64; 2],
    eviction: Option<[[u64; 7]; 3]>,
}

thread_local! {
    static METHOD: Cell<Option<Method>> = const { Cell::new(None) };
    static REDUCED: RefCell<Cache> = RefCell::new(Cache::default());
    static COUNTS: RefCell<Option<Counts>> = const { RefCell::new(None) };
}

pub(super) fn count(purpose: Purpose, trial: bool, sample: Sample, outcome: usize) {
    COUNTS.with_borrow_mut(|slot| {
        if let Some(counts) = slot {
            let length = if sample.h == 0. {
                0
            } else if sample.h == counts.step {
                1
            } else if (sample.h - counts.step).abs() <= 8. * f64::EPSILON * sample.time {
                2
            } else {
                3
            };
            counts.values[purpose as usize][usize::from(trial)][length][outcome] += 1;
        }
    });
}

pub(super) fn exponential() -> bool {
    METHOD.get() == Some(Method::Exponential)
}

pub(super) fn solve_reduced(
    purpose: Purpose,
    trial: bool,
    devices: &[Device],
    sample: Sample,
    rhs: &mut [f64],
    endpoints: &mut Vec<(usize, f64)>,
) -> bool {
    let Some(method) = METHOD.get() else {
        return false;
    };
    if method == Method::Be && (!trial || matches!(purpose, Purpose::Other)) {
        return false;
    }
    let (built, solved) =
        REDUCED.with_borrow_mut(|cache| cache.solve(devices, sample, method, rhs, endpoints));
    COUNTS.with_borrow_mut(|slot| {
        if let Some(counts) = slot {
            let row = &mut counts.reduced[purpose as usize];
            row[0] += u64::from(built);
            row[1] += u64::from(solved);
            row[2] += u64::from(!solved);
        }
    });
    solved
}

pub(super) fn accepted(exponential: bool) {
    COUNTS.with_borrow_mut(|slot| {
        if let Some(counts) = slot {
            counts.accepted[usize::from(exponential)] += 1;
        }
    });
}

// Observe the real cache and replay a separate 32-entry cache with only
// fixed-h requests. Neither replay nor instrumentation changes the solve.
#[derive(Default)]
pub(super) struct Eviction {
    last_eviction: BTreeMap<Vec<u64>, Option<bool>>,
    fixed_only: BTreeSet<Vec<u64>>,
}

impl Eviction {
    pub(super) fn observe<'a>(
        &mut self,
        purpose: Purpose,
        sample: Sample,
        key: &[u64],
        hit: bool,
        cleared: Option<impl Iterator<Item = &'a Vec<u64>>>,
    ) {
        COUNTS.with_borrow_mut(|slot| {
            let Some(counts) = slot else { return };
            let Some(rows) = &mut counts.eviction else {
                return;
            };
            let row = &mut rows[purpose as usize];
            // Match PR #241's fixed step classifier.
            let fixed = sample.h > 0.
                && super::same_clock_time(sample.time, sample.interval_start + counts.step);
            if fixed {
                if hit {
                    row[0] += 1;
                } else {
                    let bucket = match self.last_eviction.get(key) {
                        Some(Some(true)) => 2,
                        Some(Some(false)) => 3,
                        _ => 1,
                    };
                    row[bucket] += 1;
                }
                if !self.fixed_only.contains(key) {
                    row[4] += 1;
                    if self.fixed_only.len() == 32 {
                        self.fixed_only.clear();
                    }
                    self.fixed_only.insert(key.to_vec());
                }
            }
            if let Some(keys) = cleared {
                row[if fixed { 6 } else { 5 }] += 1;
                for evicted in keys {
                    if let Some(mark) = self.last_eviction.get_mut(evicted) {
                        *mark = Some(!fixed);
                    }
                }
            }
            if fixed {
                self.last_eviction.insert(key.to_vec(), None);
            }
        });
    }
}

pub(super) struct Run {
    trace: Option<BufWriter<std::fs::File>>,
    states: Vec<(usize, bool, bool)>,
}

impl Run {
    pub(super) fn new(step: f64, trapezoidal: bool, audit: bool) -> Result<Self, Error> {
        let method = match std::env::var("LITZSIM_SPIKE_METHOD").as_deref() {
            Ok("be") if !trapezoidal => Some(Method::Be),
            Ok("exp") if !trapezoidal && !audit => Some(Method::Exponential),
            Ok(_) => {
                return Err(Error::new(
                    "spikeMethod",
                    "Use BE or run exp with --no-audit",
                ));
            }
            Err(_) => None,
        };
        METHOD.set(method);
        let eviction = std::env::var_os("LITZSIM_SPIKE_EVICTION").is_some();
        if eviction || std::env::var_os("LITZSIM_SPIKE_COUNTS").is_some() {
            COUNTS.with_borrow_mut(|s| {
                *s = Some(Counts {
                    step,
                    values: Default::default(),
                    reduced: Default::default(),
                    accepted: Default::default(),
                    eviction: eviction.then(Default::default),
                })
            });
        }
        let trace = std::env::var_os("LITZSIM_SPIKE_TRACE")
            .map(|path| BufWriter::new(std::fs::File::create(path).expect("open spike trace")));
        Ok(Self {
            trace,
            states: Vec::new(),
        })
    }

    pub(super) fn observe(
        &mut self,
        time: f64,
        stage: &str,
        devices: &[Device],
        crossings: &[ComparatorEdge],
    ) {
        let Some(trace) = &mut self.trace else { return };
        for edge in crossings {
            writeln!(trace, "{time:.17e},root,{},{}", edge.output, edge.high).unwrap();
        }
        let next: Vec<_> = devices
            .iter()
            .enumerate()
            .filter(|(_, d)| matches!(d.kind, Kind::Diode | Kind::TimedSwitch(_) | Kind::Nmos(_)))
            .map(|(i, d)| (i, d.driven, !d.is_open_switch()))
            .collect();
        if next != self.states {
            write!(trace, "{time:.17e},{stage}").unwrap();
            for &(i, driven, closed) in &next {
                write!(trace, ",{}:{driven}:{closed}", devices[i].id).unwrap();
            }
            writeln!(trace).unwrap();
            self.states = next;
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if METHOD.replace(None).is_some() {
            REDUCED.with_borrow_mut(|cache| *cache = Cache::default());
        }
        COUNTS.with_borrow_mut(|slot| {
            if let Some(counts) = slot.take() {
                eprintln!(
                    "positive_accept,stock,exp,{},{}",
                    counts.accepted[0], counts.accepted[1]
                );
                for (p, [build, solved, fallback]) in counts.reduced.into_iter().enumerate() {
                    eprintln!(
                        "reduced,{},build,solved,fallback,{build},{solved},{fallback}",
                        PURPOSES[p]
                    );
                }
                if let Some(eviction) = counts.eviction {
                    for (p, [hit, cold, lost_trial, lost_fixed, shadow_miss, flush_trial, flush_fixed])
                        in eviction.into_iter().enumerate()
                    {
                        eprintln!(
                            "eviction,{},hit,cold,lost_trial,lost_fixed,shadow_miss,flush_trial,flush_fixed,{hit},{cold},{lost_trial},{lost_fixed},{shadow_miss},{flush_trial},{flush_fixed}",
                            PURPOSES[p],
                        );
                    }
                }
                for (p, phases) in counts.values.iter().enumerate() {
                    for (t, lengths) in phases.iter().enumerate() {
                        for (h, outcomes) in lengths.iter().enumerate() {
                            for (o, &value) in outcomes.iter().enumerate().filter(|&(_, v)| *v != 0)
                            {
                                eprintln!(
                                    "mna,{},{t},{},{},{value}",
                                    PURPOSES[p], LENGTHS[h], OUTCOMES[o]
                                );
                            }
                        }
                    }
                }
            }
        });
    }
}
