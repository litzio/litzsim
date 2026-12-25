//! Reading both sides of a boundary beside the recorder (#532). A normal run
//! passes `()`, whose empty calls leave the solver as it is. Every read, copy
//! and allocation of the observation sits behind these calls.
//!
//! The functions that only the observation uses, here and in `control::sides`,
//! are `#[inline]` so that a program that never observes does not contain them.
//! Compiled into the library, they change how the solver itself is optimized.
use super::recording::Limits;
use super::*;
use crate::solver::control::sides::{Replays, SideSupport, Sides};

/// What the solver shows at one boundary.
pub(in crate::solver) struct Reading<'r, 'a> {
    pub devices: &'r [Device<'a>],
    pub x: &'r [f64],
    pub control: Option<&'r Control<'a>>,
    pub time: f64,
}

pub(in crate::solver) trait Observer<'a> {
    /// Before the boundary at `at.time` changes anything. `closes` tells whether
    /// it updates the controls accepted at `control_time`.
    fn before(&mut self, at: Reading<'_, 'a>, control_time: f64, closes: bool);

    /// After the boundary. `limits` tells whether the recorder stores this time,
    /// and `switched` whether the electrical solution was solved again.
    fn after(&mut self, at: Reading<'_, 'a>, limits: Limits, switched: bool);
}

impl<'a> Observer<'a> for () {
    #[inline(always)]
    fn before(&mut self, _: Reading<'_, 'a>, _: f64, _: bool) {}

    #[inline(always)]
    fn after(&mut self, _: Reading<'_, 'a>, _: Limits, _: bool) {}
}

/// Both sides of every recorded channel at one time.
#[derive(Clone, Debug, PartialEq)]
pub struct SideRow {
    pub time: f64,
    /// The left and right values.
    pub values: [Vec<f64>; 2],
    /// What the waveform stores at this time. A single stored row is both.
    pub recorded: [Vec<f64>; 2],
    pub support: Vec<SideSupport>,
    /// The electrical solution was solved again at this time.
    pub switched: bool,
}

impl SideRow {
    /// Whether this time needs two rows: the circuit switched, or a channel that
    /// does not keep its recorded values steps.
    #[inline]
    pub fn pair(&self) -> bool {
        self.switched || self.steps(|support| !matches!(support, SideSupport::Kept(_)))
    }

    /// Whether a channel that keeps its recorded values differs between them.
    /// This repeats the present approximation and is not a confirmed event.
    #[inline]
    pub fn kept_pair(&self) -> bool {
        self.steps(|support| matches!(support, SideSupport::Kept(_)))
    }

    #[inline]
    fn steps(&self, counts: impl Fn(SideSupport) -> bool) -> bool {
        let [left, right] = &self.values;
        std::iter::zip(left, right)
            .zip(&self.support)
            .any(|((left, right), &support)| counts(support) && left != right)
    }
}

/// The two sides of every stored time of one run.
#[derive(Clone, Debug, Default)]
pub struct SideTrace {
    /// Channel names in the order of the waveform, without the time.
    pub channels: Vec<String>,
    pub rows: Vec<SideRow>,
    pub replays: Replays,
    /// The first evaluation error. It does not stop the run.
    pub failure: Option<String>,
}

impl SideTrace {
    /// Successive events can share one time. Like the waveform, keep the first
    /// left side and the last right side.
    #[inline]
    fn push(&mut self, row: SideRow) {
        let Some(last) = self.rows.last_mut().filter(|last| last.time == row.time) else {
            self.rows.push(row);
            return;
        };
        let [_, right] = row.values;
        let [_, recorded] = row.recorded;
        last.values[1] = right;
        last.recorded[1] = recorded;
        last.switched |= row.switched;
        for (i, (support, new)) in last.support.iter_mut().zip(row.support).enumerate() {
            *support = new.max(*support);
            if matches!(support, SideSupport::Kept(_)) {
                for side in 0..2 {
                    last.values[side][i] = last.recorded[side][i];
                }
            }
        }
    }
}

pub(in crate::solver) struct SideRecorder<'t, 'a> {
    trace: &'t mut SideTrace,
    probes: Vec<(usize, RecordQuantity)>,
    sides: Option<Sides<'a>>,
    started: bool,
    left: Vec<f64>,
}

impl<'t, 'a> SideRecorder<'t, 'a> {
    #[inline]
    pub fn new(trace: &'t mut SideTrace) -> Self {
        *trace = SideTrace::default();
        Self {
            trace,
            probes: Vec::new(),
            sides: None,
            started: false,
            left: Vec::new(),
        }
    }

    #[inline]
    fn start(&mut self, at: &Reading<'_, 'a>) {
        self.started = true;
        for (index, device) in at.devices.iter().enumerate() {
            for quantity in [RecordQuantity::Voltage, RecordQuantity::Current] {
                if device.record.enabled(quantity) {
                    self.probes.push((index, quantity));
                    let name = Channel::part_name(device.id, quantity.unit());
                    self.trace.channels.push(name);
                }
            }
        }
        let outputs = at.control.into_iter().flat_map(Control::channels);
        self.trace
            .channels
            .extend(outputs.map(|channel| channel.name));
        self.sides = at.control.map(Sides::new);
    }

    /// The row that the recorder stores from the same state.
    #[inline]
    fn recorded(&self, at: &Reading<'_, 'a>) -> Vec<f64> {
        let read = read_for_devices(at.devices, at.x);
        let electrical = self.probes.iter().map(|&(i, quantity)| read(i, quantity));
        let outputs = at.control.into_iter();
        electrical
            .chain(outputs.flat_map(|control| control.recorded_values(at.time)))
            .collect()
    }
}

impl<'a> Observer<'a> for SideRecorder<'_, 'a> {
    #[inline]
    fn before(&mut self, at: Reading<'_, 'a>, control_time: f64, closes: bool) {
        if !self.started {
            self.start(&at);
        }
        self.left = self.recorded(&at);
        if let (Some(sides), Some(control)) = (&mut self.sides, at.control) {
            let read = read_for_devices(at.devices, at.x);
            sides.before(control, at.time, control_time, closes, read);
        }
    }

    #[inline]
    fn after(&mut self, at: Reading<'_, 'a>, limits: Limits, switched: bool) {
        // Skipped times still move the states that later rows depend on.
        if let (Some(sides), Some(control)) = (&mut self.sides, at.control) {
            sides.after(control, at.time, read_for_devices(at.devices, at.x));
            self.trace.replays = sides.replays;
            if self.trace.failure.is_none() {
                self.trace.failure = sides.failure.as_ref().map(|e| e.message.clone());
            }
        }
        if matches!(limits, Limits::Skip) {
            return;
        }
        let right = self.recorded(&at);
        let left = match limits {
            Limits::Initial => right.clone(),
            _ => std::mem::take(&mut self.left),
        };
        let mut values = [left.clone(), right.clone()];
        let mut support = vec![SideSupport::Evaluated; right.len()];
        if let Some(sides) = &mut self.sides {
            for (channel, output) in (self.probes.len()..).zip(sides.outputs()) {
                for (side, values) in values.iter_mut().enumerate() {
                    values[channel] = sides.value(side, output);
                }
                support[channel] = sides.support(output);
            }
            sides.stored();
        }
        self.trace.push(SideRow {
            time: at.time,
            values,
            recorded: [left, right],
            support,
            // Time zero has no left side to switch from.
            switched: switched && !matches!(limits, Limits::Initial),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::control::sides::KeptReason;

    fn row(time: f64, sides: [f64; 2], recorded: [f64; 2], support: SideSupport) -> SideRow {
        SideRow {
            time,
            values: sides.map(|value| vec![value]),
            recorded: recorded.map(|value| vec![value]),
            support: vec![support],
            switched: false,
        }
    }

    #[test]
    fn events_at_one_time_join_their_outer_sides() {
        let kept = SideSupport::Kept(KeptReason::BrokenTrajectory);
        let mut trace = SideTrace::default();
        // An output steps up at an observation and back at the junction that
        // switches at the same time.
        trace.push(row(1.0, [2.0, 5.0], [1.0, 5.0], SideSupport::Evaluated));
        assert!(trace.rows[0].pair());
        trace.push(row(1.0, [5.0, 2.0], [5.0, 2.0], SideSupport::Evaluated));
        assert_eq!(trace.rows.len(), 1);
        assert_eq!(trace.rows[0].values, [[2.0], [2.0]]);
        assert!(!trace.rows[0].pair());
        // The electrical switching stays known, and so does a missing support.
        // Both sides then keep what the waveform stores.
        let switched = SideRow {
            switched: true,
            ..row(1.0, [2.0, 3.0], [2.0, 3.0], kept)
        };
        trace.push(switched);
        trace.push(row(1.0, [3.0, 4.0], [3.0, 6.0], SideSupport::Evaluated));
        let joined = &trace.rows[0];
        assert_eq!(
            (&joined.values, joined.support[0]),
            (&[vec![1.0], vec![6.0]], kept)
        );
        assert!(joined.switched && joined.pair() && joined.kept_pair());
        trace.push(row(2.0, [4.0, 4.0], [4.0, 4.0], SideSupport::Pending));
        assert_eq!(trace.rows.len(), 2);
        assert!(!trace.rows[1].pair() && !trace.rows[1].kept_pair());
    }
}
