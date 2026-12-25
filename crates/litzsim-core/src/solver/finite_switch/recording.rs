//! Waveform sampling reads the solution on either side of an event.
//! The solver owns all transitions, including retention of observer state.
use super::*;

pub(super) struct Recorder {
    pub(super) wave: Waveform,
    probes: Vec<(usize, RecordQuantity)>,
    start: f64,
    stop: f64,
    stride: Option<u64>,
}

#[derive(Clone, Copy)]
pub(in crate::solver) enum Limits {
    Skip,
    Initial,
    Event,
}

impl Limits {
    pub(super) fn left(self) -> bool {
        matches!(self, Self::Event)
    }

    pub(super) fn right(self, changed: bool) -> bool {
        matches!(self, Self::Initial) || self.left() && changed
    }
}

impl Recorder {
    pub(super) fn new(state: &State<'_>, prefix: Option<&Waveform>) -> Result<Self, Error> {
        let settings = &state.document.circuit().simulation;
        let devices = &state.electrical.devices;
        let start = state.document.output_start_s();
        let stop = settings.stop_time_s;
        let stride = settings.output_step_s.map(|output| {
            ((output / settings.time_step_s).round() as u64).saturating_mul(state.divisions)
        });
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
        let wave = if let Some(prefix) = prefix {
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
            let mut wave = Waveform::new(
                channels.chain(state.controls.graph.iter().flat_map(Control::channels)),
            );
            check_channel_names(&wave, state.has_signal_probes)?;
            let output_step = state.integration.applied_s * stride.unwrap_or(1).max(1) as f64;
            wave.reserve_rows((((stop - start) / output_step) as usize).saturating_add(1));
            wave
        };

        Ok(Self {
            wave,
            probes,
            start,
            stop,
            stride,
        })
    }

    // Zero has only the initialized right limit. At subsequent boundaries
    // emit the left limit and add the right one only for a change.
    pub(super) fn boundary(&self, time: f64, tick: u64, on_grid: bool, event: bool) -> Limits {
        if time == 0. && self.start == 0. {
            Limits::Initial
        } else if time != 0.
            && event
            && time >= self.start
            && (time == self.stop
                || self
                    .stride
                    .is_none_or(|stride| on_grid && tick % stride == 0))
        {
            Limits::Event
        } else {
            Limits::Skip
        }
    }

    // Interior observer events never add rows with an explicit output step.
    // A closing endpoint is handled by boundary(), even when it has observers.
    pub(super) fn observer(&self, time: f64) -> Limits {
        if self.stride.is_none() && time >= self.start {
            Limits::Event
        } else {
            Limits::Skip
        }
    }

    pub(super) fn push_row(
        &mut self,
        devices: &[Device<'_>],
        control: Option<&Control<'_>>,
        time: f64,
        x: &[f64],
    ) -> Result<(), Error> {
        let signals = self
            .probes
            .iter()
            .map(|&(index, quantity)| devices[index].signal(quantity, x))
            .chain(
                control
                    .into_iter()
                    .flat_map(|control| control.recorded_values(time)),
            );
        if !self.wave.push(time, signals) {
            return Err(Error::new("simulationFailed", "Non-finite waveform value"));
        }
        Ok(())
    }
}
