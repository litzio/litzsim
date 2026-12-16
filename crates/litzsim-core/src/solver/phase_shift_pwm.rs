//! Cycle-latched full-bridge gate requests for the finite-switch kernel.

use super::same_clock_time;
use crate::circuit::{Error, Part};

const NEVER: f64 = f64::INFINITY;

fn due(at: f64, time: f64) -> bool {
    at <= time || same_clock_time(at, time)
}

#[derive(Clone, Default)]
struct Leg {
    requested_a: Option<bool>,
    on: bool,
    turn_on: Option<f64>,
}

impl Leg {
    fn request(&mut self, high: bool, time: f64, dead_time: f64) {
        if self.requested_a != Some(high) {
            self.requested_a = Some(high);
            self.on = false;
            self.turn_on = Some(time + dead_time);
        }
    }

    fn advance(&mut self, time: f64) -> [bool; 2] {
        if self.turn_on.is_some_and(|at| due(at, time)) {
            self.turn_on = None;
            self.on = true;
        }
        [
            self.on && self.requested_a == Some(true),
            self.on && self.requested_a == Some(false),
        ]
    }
}

#[derive(Clone)]
pub(super) struct PhaseShiftPwm {
    dead_time: f64,
    min_frequency: f64,
    max_frequency: f64,
    cycle: f64,
    // Each leg can have two request changes inside the leading leg's cycle.
    edges: [[(f64, bool); 2]; 2],
    legs: [Leg; 2],
}

impl PhaseShiftPwm {
    pub(super) fn new(part: &Part) -> Self {
        let number = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
        Self {
            dead_time: number("deadTime_s"),
            min_frequency: number("minFrequency_Hz"),
            max_frequency: number("maxFrequency_Hz"),
            cycle: 0.0,
            edges: [[(NEVER, false); 2]; 2],
            legs: Default::default(),
        }
    }

    pub(super) fn next_edge(&self) -> f64 {
        self.edges
            .iter()
            .flatten()
            .map(|&(at, _)| at)
            .chain(self.legs.iter().filter_map(|leg| leg.turn_on))
            .fold(self.cycle, f64::min)
    }

    pub(super) fn cycle_due(&self, time: f64) -> bool {
        due(self.cycle, time)
    }

    pub(super) fn advance(
        &mut self,
        id: &str,
        time: f64,
        command: Option<[f64; 2]>,
        observed: Option<&mut super::CommandTrace<'_>>,
    ) -> Result<[bool; 4], Error> {
        let mut requests = [None; 2];
        if let Some([frequency, phase]) = command {
            let start = self.cycle;
            let frequency = frequency.clamp(self.min_frequency, self.max_frequency);
            let period = frequency.recip();
            self.cycle = start + period;
            if due(self.cycle, time) {
                return Err(Error::invalid(
                    id,
                    format!("PWM period is below clock resolution at {time} s"),
                ));
            }
            let phase = phase.clamp(-180.0, 180.0);
            if let Some(trace) = observed {
                match trace.pin.rsplit_once('.') {
                    Some((pwm, "frequency")) if pwm == id => trace.record(time, frequency),
                    Some((pwm, "phase")) if pwm == id => trace.record(time, phase),
                    _ => {}
                }
            }
            let phase = phase / 360.0;
            // Lay out each leg's square wave on [start, start + period).
            // A negative phase starts in C-high and puts C's next rising
            // edge near the end of this same cycle.
            let (c_high, first, second) = if phase < 0.0 {
                (true, 0.5 + phase, 1.0 + phase)
            } else {
                (false, phase, phase + 0.5)
            };
            let edge_at = |fraction: f64| start + fraction * period;
            requests = [Some(true), Some(c_high)];
            self.edges = [
                [(edge_at(0.5), false), (NEVER, false)],
                [(edge_at(first), !c_high), (edge_at(second), c_high)],
            ];
            // Edges at the end belong to the next cycle's freshly latched command.
            if same_clock_time(self.edges[1][1].0, self.cycle) {
                self.edges[1][1].0 = NEVER;
            }
        }
        for ((request, edges), leg) in requests.iter_mut().zip(&mut self.edges).zip(&mut self.legs)
        {
            for (at, high) in edges {
                if due(*at, time) {
                    *request = Some(*high);
                    *at = NEVER;
                }
            }
            if let Some(high) = *request {
                leg.request(high, time, self.dead_time);
            }
        }
        let [a, b] = self.legs[0].advance(time);
        let [c, d] = self.legs[1].advance(time);
        Ok([a, b, c, d])
    }
}
