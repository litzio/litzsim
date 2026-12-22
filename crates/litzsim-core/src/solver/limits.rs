//! When committed control values were cut at a limit. Only accepted control
//! updates are read, and nothing here feeds back into the solution. Each
//! block keeps a fixed-size record, however often it reaches its limit.

use super::control::Control;
use serde::{Deserialize, Serialize};

/// Slices of the run in `BlockLimits::timeline_percent`.
const SLICES: usize = 48;

/// Longest pause within one run of cuts, as a share of the run time. Two
/// periods of slow switching can span a whole run, and a short cut at the
/// start would then last to its end. A run of 40 periods keeps both periods.
const LONGEST_PAUSE: f64 = 0.05;

/// The side on which a value was cut: 1 above the maximum, -1 below the minimum.
pub(super) type Side = i8;

/// A value equal to a limit is not cut.
pub(super) fn side(value: f64, min: f64, max: f64) -> Side {
    i8::from(value > max) - i8::from(value < min)
}

/// `side` for a value that a block only reads. Roundoff from the gains that
/// scale a command to exactly its limit is not a cut.
pub(super) fn command_side(value: f64, min: f64, max: f64) -> Side {
    let slack = 1e-12 * max;
    side(value, min - slack, max + slack)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LimitedQuantity {
    /// The output of a PI or the state of an integrator.
    Output,
    /// The duty command read by a PWM.
    Duty,
    /// The frequency command read by a phase-shift PWM.
    Frequency,
}

/// Blocks cut at a limit from the start of a run until `end_s`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LimitReport {
    pub end_s: f64,
    /// Empty when nothing was cut.
    pub blocks: Vec<BlockLimits>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockLimits {
    pub part_id: String,
    pub quantity: LimitedQuantity,
    /// Limits of this run. An unlimited side is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// How many separate times the value was cut.
    pub count: u64,
    #[serde(rename = "first_s")]
    pub first_s: f64,
    #[serde(rename = "last_s")]
    pub last_s: f64,
    /// Total time above the maximum and below the minimum.
    #[serde(rename = "above_s")]
    pub above_s: f64,
    #[serde(rename = "below_s")]
    pub below_s: f64,
    /// Present when the cuts lasted to the end of the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_end: Option<UntilEnd>,
    /// Share of each equal slice of the configured run time, 1 to 100 when cut at all.
    pub timeline_percent: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct UntilEnd {
    pub from_s: f64,
    pub count: u64,
}

impl LimitReport {
    /// Drop entries that a reader cannot trust. Values come from a file.
    /// Without any readable entry the report is absent, not empty: an empty
    /// one says that nothing was cut.
    pub fn from_value(value: serde_json::Value) -> Option<Self> {
        let saved = value.get("blocks")?.as_array()?;
        let end_s = value.get("end_s")?.as_f64()?;
        let blocks: Vec<_> = saved
            .iter()
            .filter_map(|block| serde_json::from_value(block.clone()).ok())
            .filter(|block: &BlockLimits| block.is_consistent(end_s))
            .collect();
        (end_s >= 0.0 && blocks.is_empty() == saved.is_empty()).then_some(Self { end_s, blocks })
    }
}

impl BlockLimits {
    fn is_consistent(&self, end: f64) -> bool {
        !self.part_id.is_empty()
            && self.count > 0
            && 0.0 <= self.first_s
            && self.first_s <= self.last_s
            && self.last_s <= end
            && self.above_s >= 0.0
            && self.below_s >= 0.0
            && self.until_end.is_none_or(|run| {
                (self.first_s..=self.last_s).contains(&run.from_s)
                    && (1..=self.count).contains(&run.count)
            })
            && self.timeline_percent.len() == SLICES
            && self.timeline_percent.iter().all(|&share| share <= 100)
    }
}

/// One limited block of the control graph.
pub(super) struct Candidate<'a> {
    pub index: usize,
    pub id: &'a str,
    pub quantity: LimitedQuantity,
    pub bounds: [f64; 2],
    /// Reads its command only when a cycle starts.
    pub latched: bool,
    /// Slowest period of the switching that the value drives, 0 without any.
    pub period: f64,
}

#[derive(Clone)]
struct Tracker<'a> {
    index: usize,
    id: &'a str,
    quantity: LimitedQuantity,
    bounds: [f64; 2],
    /// Longest pause that still counts as the same run of cuts. Ripple
    /// releases a value within each period of the switching it drives, and a
    /// PWM reads its command once per period.
    gap: f64,
    side: Side,
    since: f64,
    count: u64,
    first: f64,
    last: f64,
    /// Start and count of the latest cuts separated by at most `gap`.
    run: UntilEnd,
    /// Time below the minimum and above the maximum.
    total: [f64; 2],
    slices: [f64; SLICES],
}

#[derive(Clone, Default)]
pub(super) struct Limits<'a> {
    /// Blocks whose committed value holds until the next control update.
    held: Vec<Tracker<'a>>,
    /// PWM commands, read only when a cycle latches them.
    latched: Vec<Tracker<'a>>,
    stop: f64,
}

impl<'a> Limits<'a> {
    pub fn new(candidates: impl Iterator<Item = Candidate<'a>>, stop: f64, step: f64) -> Self {
        let (mut held, mut latched) = (Vec::new(), Vec::new());
        for candidate in candidates {
            let group = if candidate.latched {
                &mut latched
            } else {
                &mut held
            };
            group.push(Tracker {
                index: candidate.index,
                id: candidate.id,
                quantity: candidate.quantity,
                bounds: candidate.bounds,
                gap: (2.0 * candidate.period.max(step)).min(LONGEST_PAUSE * stop),
                side: 0,
                since: 0.0,
                count: 0,
                first: 0.0,
                last: 0.0,
                run: UntilEnd {
                    from_s: 0.0,
                    count: 0,
                },
                total: [0.0; 2],
                slices: [0.0; SLICES],
            });
        }
        Self {
            held,
            latched,
            stop,
        }
    }

    /// Read the values committed at `time`.
    pub fn commit(&mut self, control: &Control<'_>, time: f64) {
        for tracker in &mut self.held {
            let side = control.limited(tracker.index);
            if side != tracker.side {
                tracker.set(time, side, self.stop);
            }
        }
    }

    /// The PWM at `index` read its command at `time`.
    pub fn latch(&mut self, index: usize, command: f64, time: f64) {
        if let Some(tracker) = self.latched.iter_mut().find(|t| t.index == index) {
            let [min, max] = tracker.bounds;
            tracker.set(time, command_side(command, min, max), self.stop);
        }
    }

    /// Close the record at `end`, the stop time or the time of a cancellation.
    pub fn report(&self, end: f64) -> LimitReport {
        LimitReport {
            end_s: end,
            blocks: self
                .held
                .iter()
                .chain(&self.latched)
                .filter_map(|tracker| tracker.clone().report(end, self.stop))
                .collect(),
        }
    }
}

impl Tracker<'_> {
    /// Rare, so it stays out of the update loop that calls it.
    #[cold]
    fn set(&mut self, time: f64, side: Side, stop: f64) {
        if side == self.side {
            return;
        }
        if self.side != 0 && time > self.since {
            let start = self.since;
            if self.count == 0 {
                self.first = start;
            }
            if self.count == 0 || start - self.last > self.gap {
                self.run = UntilEnd {
                    from_s: start,
                    count: 0,
                };
            }
            self.count += 1;
            self.run.count += 1;
            self.last = time;
            self.total[usize::from(self.side > 0)] += time - start;
            let width = stop / SLICES as f64;
            for slice in (start / width) as usize..SLICES {
                let from = slice as f64 * width;
                if from >= time {
                    break;
                }
                let covered = time.min(from + width) - start.max(from);
                self.slices[slice] += covered.max(0.0) / width;
            }
        }
        self.side = side;
        self.since = time;
    }

    fn report(mut self, end: f64, stop: f64) -> Option<BlockLimits> {
        self.set(end, 0, stop);
        // A run stopped early is shorter than its configured time.
        let gap = self.gap.min(LONGEST_PAUSE * end);
        let [min, max] = self.bounds.map(|limit| limit.is_finite().then_some(limit));
        (self.count > 0).then(|| BlockLimits {
            part_id: self.id.into(),
            quantity: self.quantity,
            min,
            max,
            count: self.count,
            first_s: self.first,
            last_s: self.last,
            above_s: self.total[1],
            below_s: self.total[0],
            until_end: (end - self.last <= gap).then_some(self.run),
            timeline_percent: self
                .slices
                .iter()
                .map(|share| (100.0 * share).ceil().min(100.0) as u8)
                .collect(),
        })
    }
}
