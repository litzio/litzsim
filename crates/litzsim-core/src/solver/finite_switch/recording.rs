//! The rows of the waveform: one at each stored time, or a left and a right one
//! where a channel steps. The solver shows each boundary before and after it
//! updates. Nothing read here goes back to it.
use super::*;
use crate::solver::control::sides::{Kept, Settled, Sides};
use crate::waves;

/// What the solver shows at one boundary.
#[derive(Clone, Copy)]
pub(super) struct Reading<'r, 'a> {
    pub devices: &'r [Device<'a>],
    pub x: &'r [f64],
    pub control: Option<&'r Control<'a>>,
    pub time: f64,
}

impl Reading<'_, '_> {
    fn sense(&self) -> impl Fn(usize, RecordQuantity) -> f64 + '_ {
        read_for_devices(self.devices, self.x)
    }
}

/// How a boundary has changed the solver.
#[derive(Clone, Copy, Default)]
pub(super) struct Changes<'r> {
    /// The control outputs before the update, if the boundary updated them.
    pub held: Option<&'r [f64]>,
    /// The electrical solution was solved again.
    pub switched: bool,
}

/// The recorded channels, with what their next row needs from earlier times.
/// Each branch of a run continues from its own copy.
#[derive(Clone)]
pub(super) struct Channels<'a> {
    probes: Vec<(usize, RecordQuantity)>,
    /// `None` without a recorded control output.
    sides: Option<Sides<'a>>,
    event: Event,
    current_jumps: BTreeMap<usize, CurrentJump>,
}

/// Both sides of the last time that was read with an event.
#[derive(Clone)]
struct Event {
    time: f64,
    values: [Vec<f64>; 2],
    pending_pair: bool,
    /// The former recorded left values of the control outputs.
    former: Vec<f64>,
    kept: Vec<Kept>,
}

pub(super) struct Recorder<'a> {
    pub wave: Waveform,
    channels: Channels<'a>,
    /// The left values of the electrical channels at the present boundary.
    left: Vec<f64>,
    right: Vec<f64>,
    /// How many outputs keep their former values at every later time.
    lasting: usize,
    start: f64,
    stop: f64,
    stride: Option<u64>,
}

impl<'a> Channels<'a> {
    /// Choose the channels of a run, and name them in the order of the columns.
    fn new(state: &State<'a>) -> (Self, Vec<Channel>) {
        let selected = waves::take_selection();
        let mut names = Vec::new();
        let mut keep = |channel: Channel| {
            let keep = selected
                .as_ref()
                .is_none_or(|selected| selected.contains(&channel.name));
            if keep {
                names.push(channel);
            }
            keep
        };
        let mut probes = Vec::new();
        for (index, device) in state.electrical.devices.iter().enumerate() {
            for quantity in [RecordQuantity::Voltage, RecordQuantity::Current] {
                if device.record.enabled(quantity) {
                    let unit = quantity.unit();
                    let name = Channel::part_name(device.id, unit);
                    if keep(Channel {
                        name,
                        unit: unit.into(),
                    }) {
                        probes.push((index, quantity));
                    }
                }
            }
        }
        let sides = state.controls.graph.as_ref().and_then(|control| {
            let outputs: Vec<_> = std::iter::zip(control.channels(), control.channel_outputs())
                .filter_map(|(channel, output)| keep(channel).then_some(output))
                .collect();
            (!outputs.is_empty()).then(|| Sides::new(control, outputs))
        });
        let event = Event {
            time: f64::NAN,
            values: Default::default(),
            pending_pair: false,
            former: Vec::new(),
            kept: Vec::new(),
        };
        let channels = Self {
            probes,
            sides,
            event,
            current_jumps: BTreeMap::new(),
        };
        (channels, names)
    }

    // A later event at the same time can replace the right row. Wait for the
    // next stored time (or the end of the run), even across a batch branch.
    // Pairs in store_steady differ only in control outputs.
    fn accept_pair(&mut self, next: Option<f64>) {
        self.event.pending_pair = false;
        let time_s = self.event.time;
        let [left, right] = &self.event.values;
        for (column, &(device, quantity)) in self.probes.iter().enumerate() {
            if quantity == RecordQuantity::Current {
                CurrentJump::observe(
                    &mut self.current_jumps,
                    device,
                    CurrentJumpSample {
                        time_s,
                        left_a: left[column],
                        right_a: right[column],
                        next_interval_s: next.map(|t| t - time_s),
                    },
                );
            }
        }
    }

    pub(super) fn warn_current_jumps(
        mut self,
        devices: &[Device],
        step: f64,
        warnings: &mut Vec<Warning>,
    ) {
        if self.event.pending_pair {
            self.accept_pair(None);
        }
        for (device, jump) in self.current_jumps {
            warnings.push(jump.warning(devices[device].id, step));
        }
    }
}

impl<'a> Recorder<'a> {
    pub fn new(state: &mut State<'a>, prefix: Option<&Waveform>) -> Result<Self, Error> {
        let settings = &state.document.circuit().simulation;
        let start = state.document.output_start_s();
        let stop = settings.stop_time_s;
        let time_step = settings.time_step()?;
        let stride = settings
            .output_step()?
            .map(|output| ((output / time_step).round() as u64).saturating_mul(state.divisions));
        let (channels, wave) = if let Some(prefix) = prefix {
            let wave = prefix
                .branch()
                .map_err(|e| Error::new("ioError", e.to_string()))?;
            (state.channels.take().expect("a solved prefix"), wave)
        } else {
            let (channels, names) = Channels::new(state);
            let mut wave = Waveform::new(names);
            check_channel_names(&wave, state.has_signal_probes)?;
            let output_step = state.integration.applied_s * stride.unwrap_or(1).max(1) as f64;
            wave.reserve_rows((((stop - start) / output_step) as usize).saturating_add(1));
            (channels, wave)
        };
        Ok(Self {
            wave,
            channels,
            left: Vec::new(),
            right: Vec::new(),
            lasting: 0,
            start,
            stop,
            stride,
        })
    }

    pub fn finish(self) -> (Waveform, Channels<'a>) {
        (self.wave, self.channels)
    }

    fn started(&self, time: f64) -> bool {
        time >= self.start || same_clock_time(time, self.start)
    }

    /// Whether a row belongs to this boundary of the run.
    pub fn stores(&self, time: f64, tick: u64, on_grid: bool) -> bool {
        self.started(time)
            && (time == 0.0
                || time == self.stop
                || self
                    .stride
                    .is_none_or(|stride| on_grid && tick % stride == 0))
    }

    /// Events between the boundaries add no row with an explicit output step.
    pub fn stores_between(&self, time: f64) -> bool {
        self.stride.is_none() && self.started(time)
    }

    /// Read the left side, before anything of this boundary happens. `closes`
    /// tells whether it updates the controls accepted at `control_time`.
    #[inline]
    pub fn before(&mut self, at: Reading<'_, 'a>, control_time: f64, closes: bool, stored: bool) {
        if stored {
            self.left.clear();
            let probes = self.channels.probes.iter();
            self.left
                .extend(probes.map(|&(i, quantity)| at.devices[i].signal(quantity, at.x)));
        }
        if let (Some(sides), Some(control)) = (&mut self.channels.sides, at.control) {
            sides.before(control, at.time, control_time, closes, at.sense());
        }
    }

    /// Read the right side and store the rows of this time.
    #[inline]
    pub fn after(
        &mut self,
        at: Reading<'_, 'a>,
        changes: Changes<'_>,
        stored: bool,
    ) -> Result<(), Error> {
        let Changes { held, switched } = changes;
        let settled = at.control.map(|control| Settled {
            control,
            held,
            time: at.time,
            switched,
            stored,
        });
        // Skipped times still move what later rows depend on.
        let evaluated = match (&mut self.channels.sides, settled) {
            (Some(sides), Some(settled)) => sides.after(settled, at.sense()),
            _ => false,
        };
        if !stored {
            return Ok(());
        }
        let again = self.channels.event.time == at.time;
        if !again && self.channels.event.pending_pair {
            self.channels.accept_pair(Some(at.time));
        }
        let finite = if evaluated || switched || again {
            self.store_event(at, settled, evaluated, switched, again)
        } else {
            self.store_steady(at.time, settled)
        };
        if finite {
            Ok(())
        } else {
            Err(Error::new("simulationFailed", "Non-finite waveform value"))
        }
    }

    /// Without an event the electrical values are those of the left side, and
    /// only an output that keeps its former values can differ between the sides.
    #[inline]
    fn store_steady(&mut self, time: f64, settled: Option<Settled<'_, 'a>>) -> bool {
        let Self {
            wave,
            channels,
            left,
            right,
            lasting,
            ..
        } = self;
        let electrical = left.len();
        let mut pair = false;
        for (sides, settled) in channels.sides.iter().zip(settled) {
            pair = sides.steady(settled, left, right);
            if *lasting != sides.lasting().len() {
                *lasting = sides.lasting().len();
                for &output in sides.lasting() {
                    wave.keep_former(1 + electrical + output);
                }
            }
            #[cfg(test)]
            for output in 0..sides.len() {
                boundary_trace::kept(time, output, sides.kept(output, false));
            }
        }
        if pair {
            wave.push_pair(time, left.iter().copied(), right.iter().copied())
        } else {
            wave.push(time, left.iter().copied())
        }
    }

    /// Two rows if the circuit switched or a channel steps, and otherwise one.
    /// Several events of one time join their outer sides.
    #[inline(never)]
    fn store_event(
        &mut self,
        at: Reading<'_, 'a>,
        settled: Option<Settled<'_, 'a>>,
        evaluated: bool,
        switched: bool,
        again: bool,
    ) -> bool {
        let Channels {
            probes,
            sides,
            event,
            ..
        } = &mut self.channels;
        // Time zero has only a right side.
        let started = at.time == 0.0;
        event.time = at.time;
        let [left, right] = &mut event.values;
        right.clear();
        right.extend(
            probes
                .iter()
                .map(|&(i, quantity)| at.devices[i].signal(quantity, at.x)),
        );
        if !again {
            left.clear();
            left.extend_from_slice(if started { right } else { &self.left });
            event.former.clear();
            event.kept.clear();
        }
        for (sides, settled) in sides.iter().zip(settled) {
            for output in 0..sides.len() {
                let kept = sides.kept(output, evaluated);
                let mut former = [0, 1].map(|side| sides.former(settled, side, output));
                if started {
                    former[0] = former[1];
                }
                if !again {
                    left.push(sides.side(settled, evaluated, 0, output));
                    event.former.push(former[0]);
                    event.kept.push(None);
                }
                right.push(sides.side(settled, evaluated, 1, output));
                let joined = &mut event.kept[output];
                *joined = kept.max(*joined);
                if joined.is_some() {
                    let column = probes.len() + output;
                    left[column] = event.former[output];
                    right[column] = former[1];
                    self.wave.keep_former(1 + column);
                }
                #[cfg(test)]
                boundary_trace::kept(at.time, output, *joined);
            }
        }
        if again {
            self.wave.withdraw(at.time);
        }
        // A boundary ends an interval, whose times all come after its start. So
        // another event of this time can only be an earlier observation, and
        // that switches nothing.
        event.pending_pair = switched && !started || left != right;
        if event.pending_pair {
            let sides = [&*left, right].map(|side| side.iter().copied());
            let [left, right] = sides;
            self.wave.push_pair(at.time, left, right)
        } else {
            self.wave.push(at.time, right.iter().copied())
        }
    }
}
