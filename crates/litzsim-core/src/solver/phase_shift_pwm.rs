//! Cycle-latched gate requests of two to six 50% legs for the finite-switch kernel.

use super::same_clock_time;
use crate::circuit::{
    Error, PHASE_SHIFT_GATES, Part,
    phase_shift::{MAX_LEGS, PHASES},
};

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

/// The frequency and the phase of every leg after the first, read together
/// at one cycle start. Phases beyond the block's legs are unused.
pub(super) type Command = (f64, [f64; MAX_LEGS - 1]);

/// The accepted phase in degrees of a leg after the first. The second leg keeps
/// the limit it had when the block had two legs, and further legs accept a whole
/// turn either way.
fn clamped_phase(leg: usize, phase: f64) -> f64 {
    let limit = if leg == 1 { 180.0 } else { 360.0 };
    phase.clamp(-limit, limit)
}

/// The phase in [-180, 180] degrees that lays out a leg after the first. A phase
/// beyond that range wraps onto it, so a sum of shifts needs no folding outside
/// the block.
fn limited_phase(leg: usize, phase: f64) -> f64 {
    let phase = clamped_phase(leg, phase);
    if phase > 180.0 {
        phase - 360.0
    } else if phase < -180.0 {
        phase + 360.0
    } else {
        phase
    }
}

/// Cycle starts. While the latched frequency keeps its exact value, a start is
/// the origin plus a whole number of periods, the product a fixed sampler clock
/// uses. A new frequency makes the last start the origin. The exact rounding
/// error of adding the elapsed time to the old origin goes into the next sum,
/// whichever of the two is larger. The product itself is rounded once.
#[derive(Clone)]
pub(super) struct CycleClock {
    origin: f64,
    /// How far `origin` is above the sum it rounds.
    excess: f64,
    /// Infinite, a zero period, before the first cycle.
    frequency: f64,
    cycles: u64,
}

impl CycleClock {
    pub(super) fn new() -> Self {
        Self {
            origin: 0.0,
            excess: 0.0,
            frequency: f64::INFINITY,
            cycles: 0,
        }
    }

    /// The last start and how far it is above the sum it rounds.
    fn last(&self) -> (f64, f64) {
        let elapsed = self.cycles as f64 * self.frequency.recip() - self.excess;
        let start = self.origin + elapsed;
        let added = start - self.origin;
        let kept = start - added;
        (start, (kept - self.origin) + (added - elapsed))
    }

    /// The end of a cycle at `frequency` that begins at the last start.
    pub(super) fn advance(&mut self, frequency: f64) -> f64 {
        if frequency != self.frequency {
            (self.origin, self.excess) = self.last();
            self.frequency = frequency;
            self.cycles = 0;
        }
        self.cycles += 1;
        self.last().0
    }
}

#[derive(Clone)]
pub(super) struct PhaseShiftPwm {
    dead_time: f64,
    min_frequency: f64,
    max_frequency: f64,
    clock: CycleClock,
    /// The next cycle start as computed, not the time accepted for it.
    cycle: f64,
    // Each leg can have two request changes inside the leading leg's cycle.
    edges: Vec<[(f64, bool); 2]>,
    legs: Vec<Leg>,
}

impl PhaseShiftPwm {
    pub(super) fn new(part: &Part) -> Self {
        let number = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
        let legs = part.phase_shift_legs().expect("phase-shift PWM");
        Self {
            dead_time: number("deadTime_s"),
            min_frequency: number("minFrequency_Hz"),
            max_frequency: number("maxFrequency_Hz"),
            clock: CycleClock::new(),
            cycle: 0.0,
            edges: vec![[(NEVER, false); 2]; legs],
            legs: vec![Leg::default(); legs],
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
        command: Option<Command>,
        observed: Option<&mut super::CommandTrace<'_>>,
    ) -> Result<[bool; PHASE_SHIFT_GATES.len()], Error> {
        let mut requests = [None; MAX_LEGS];
        if let Some((frequency, phases)) = command {
            let start = self.cycle;
            let frequency = frequency.clamp(self.min_frequency, self.max_frequency);
            let period = frequency.recip();
            self.cycle = self.clock.advance(frequency);
            if due(self.cycle, time) {
                return Err(Error::invalid(
                    id,
                    format!("PWM period is below clock resolution at {time} s"),
                ));
            }
            #[cfg(test)]
            super::boundary_trace::latched(super::boundary_trace::Latch {
                pwm: id.into(),
                start,
                next: self.cycle,
                frequency,
                phase: limited_phase(1, phases[0]),
            });
            if let Some(trace) = observed
                && let Some((pwm, pin)) = trace.pin.rsplit_once('.')
                && pwm == id
            {
                if pin == "frequency" {
                    trace.record(time, frequency);
                } else if let Some(leg) = PHASES.iter().position(|&phase| phase == pin) {
                    // Keep the accepted command. Wrapping it would put a jump of a
                    // whole turn into the tone when the command crosses 180 degrees.
                    trace.record(time, clamped_phase(leg + 1, phases[leg]));
                }
            }
            let edge_at = |fraction: f64| start + fraction * period;
            requests[0] = Some(true);
            self.edges[0] = [(edge_at(0.5), false), (NEVER, false)];
            for (leg, edges) in self.edges.iter_mut().enumerate().skip(1) {
                let phase = limited_phase(leg, phases[leg - 1]) / 360.0;
                // Lay out each leg's square wave on [start, start + period).
                // A negative phase starts with the leg high and puts its next
                // rising edge near the end of this same cycle.
                let (high, first, second) = if phase < 0.0 {
                    (true, 0.5 + phase, 1.0 + phase)
                } else {
                    (false, phase, phase + 0.5)
                };
                requests[leg] = Some(high);
                *edges = [(edge_at(first), !high), (edge_at(second), high)];
                // Edges at the end belong to the next cycle's freshly latched command.
                if same_clock_time(edges[1].0, self.cycle) {
                    edges[1].0 = NEVER;
                }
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
        let mut gates = [false; PHASE_SHIFT_GATES.len()];
        for (leg, pair) in self.legs.iter_mut().zip(gates.chunks_exact_mut(2)) {
            pair.copy_from_slice(&leg.advance(time));
        }
        Ok(gates)
    }

    /// The gates in terminal order, two for each leg.
    pub(super) fn gate_count(&self) -> usize {
        2 * self.legs.len()
    }
}
