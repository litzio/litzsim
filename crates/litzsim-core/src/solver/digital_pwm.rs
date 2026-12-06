//! Fixed-frequency symmetric PWM with SOC, delayed ISR, shadow load and
//! complementary gates with turn-on dead time.
//!
//! Period `n` has ZERO at `n/f` and PRD at `(n+1/2)/f`. Events at one accepted
//! boundary run in the order SOC, ISR completion, shadow load and gates. The
//! control graph samples at SOC and computes the shadow duty at ISR. This
//! state machine applies the load, decides the gate requests of the half
//! period that starts there, and schedules turn-on after the dead time.

use super::same_clock_time;
use crate::circuit::{Document, Error, Part};

#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    pub(super) frequency: f64,
    /// SOC position in the period: 0 for ZERO, 1/2 for PRD.
    pub(super) soc_position: f64,
    pub(super) isr_delay: f64,
    load_zero: bool,
    load_prd: bool,
    dead_time: f64,
    pub(super) initial_duty: f64,
}

impl Settings {
    pub(super) fn of(document: &Document, id: &str) -> Result<Self, Error> {
        Self::read(id, &document.circuit().parts[id])
    }

    pub(super) fn read(id: &str, part: &Part) -> Result<Self, Error> {
        let number = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
        let text = |key: &str| part.parameters[key].as_str().expect("validated parameter");
        let frequency = number("frequency_Hz");
        let period = 1.0 / frequency;
        if frequency <= 0.0 || !period.is_finite() {
            return Err(Error::invalid(
                id,
                "PWM frequency must have a positive, finite period",
            ));
        }
        let isr_delay = number("isrDelay_s");
        if !(0.0..period).contains(&isr_delay) {
            return Err(Error::invalid(
                id,
                format!("isrDelay_s must be in [0, {period} s), got {isr_delay} s"),
            ));
        }
        let dead_time = number("deadTime_s");
        if !(0.0..period / 2.0).contains(&dead_time) {
            return Err(Error::invalid(
                id,
                format!(
                    "deadTime_s must be in [0, {} s), got {dead_time} s",
                    period / 2.0
                ),
            ));
        }
        let initial_duty = number("initialDuty");
        if !(0.0..=1.0).contains(&initial_duty) {
            return Err(Error::invalid(id, "initialDuty must be in [0, 1]"));
        }
        let load = text("shadowLoad");
        Ok(Self {
            frequency,
            soc_position: if text("socEvent") == "prd" { 0.5 } else { 0.0 },
            isr_delay,
            load_zero: load != "prd",
            load_prd: load != "zero",
            dead_time,
            initial_duty,
        })
    }

    fn soc_time(&self, period: u64) -> f64 {
        (period as f64 + self.soc_position) / self.frequency
    }

    fn isr_time(&self, period: u64) -> f64 {
        self.soc_time(period) + self.isr_delay
    }

    /// Half-period boundary `k`: ZERO for even `k`, PRD for odd `k`.
    fn half_time(&self, half: u64) -> f64 {
        ((half / 2) as f64 + if half % 2 == 1 { 0.5 } else { 0.0 }) / self.frequency
    }
}

/// Recorded outputs after the solver's boundary, in channel order.
pub(super) const OUTPUTS: [&str; 6] = ["gateA", "gateB", "duty", "socTick", "isrTick", "loadTick"];

#[derive(Clone, Debug)]
pub(super) struct DigitalPwm {
    settings: Settings,
    next_soc: u64,
    next_isr: u64,
    next_half: u64,
    active: f64,
    request_a: bool,
    /// The request change inside the current half period.
    edge: f64,
    /// Scheduled turn-on of gate A and gate B.
    turn_on: [f64; 2],
    gates: [bool; 2],
    started: bool,
    ticks: [Option<u64>; 3],
}

impl DigitalPwm {
    pub(super) fn new(settings: Settings) -> Self {
        Self {
            settings,
            next_soc: 0,
            next_isr: 0,
            next_half: 0,
            active: settings.initial_duty,
            request_a: false,
            edge: f64::INFINITY,
            turn_on: [f64::INFINITY; 2],
            gates: [false; 2],
            started: false,
            ticks: [None; 3],
        }
    }

    pub(super) fn gate(&self, b: bool) -> bool {
        self.gates[usize::from(b)]
    }

    pub(super) fn next_edge(&self) -> f64 {
        let s = &self.settings;
        [
            s.soc_time(self.next_soc),
            s.isr_time(self.next_isr),
            s.half_time(self.next_half),
            self.edge,
            self.turn_on[0],
            self.turn_on[1],
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
    }

    pub(super) fn outputs(&self) -> [f64; OUTPUTS.len()] {
        let tick = |tick: Option<u64>| tick.map_or(-1.0, |tick| tick as f64);
        [
            f64::from(self.gates[0]),
            f64::from(self.gates[1]),
            self.active,
            tick(self.ticks[0]),
            tick(self.ticks[1]),
            tick(self.ticks[2]),
        ]
    }

    /// Run the timer events due at an accepted boundary after the control
    /// graph has completed its SOC and ISR there. Returns whether a gate changed.
    pub(super) fn advance(&mut self, id: &str, time: f64, shadow: f64) -> Result<bool, Error> {
        let s = self.settings;
        let due = |at: f64| same_clock_time(at, time);
        let tie = |what: &str| {
            Error::invalid(id, format!("{what} is below clock resolution at {time} s"))
        };
        // SOC, ISR, the half-period boundary and gate request edges run in
        // this kind order at one accepted boundary. Nominal times tied within
        // clock resolution follow that order; outside resolution they must
        // not decrease in it, or a load could precede the ISR it should wait
        // for or replace an earlier request edge. Turn-on expiry follows the
        // dead-time rule instead.
        let mut previous: Option<(&str, u64, f64)> = None;
        let mut in_order = |kind: &'static str, index: u64, at: f64| match previous {
            Some((earlier, number, before)) if before > at && !same_clock_time(before, at) => {
                Err(Error::invalid(
                    id,
                    format!(
                        "{kind} {index} at {at} s would follow {earlier} {number} at {before} s \
                     in one accepted boundary at {time} s; their order is below clock resolution"
                    ),
                ))
            }
            _ => {
                previous = Some((kind, index, at));
                Ok(())
            }
        };
        if due(s.soc_time(self.next_soc)) {
            let soc = self.next_soc;
            in_order("SOC", soc, s.soc_time(soc))?;
            self.ticks[0] = Some(soc);
            self.next_soc += 1;
            if s.isr_delay > 0.0 && same_clock_time(s.soc_time(soc), s.isr_time(soc)) {
                return Err(tie("isrDelay_s"));
            }
        }
        if due(s.isr_time(self.next_isr)) {
            let isr = self.next_isr;
            // An ISR reads only the sample of the SOC that scheduled it, so
            // SOC k+1 must not be processed with ISR k even when they tie.
            if self.next_soc > isr + 1 {
                return Err(Error::invalid(
                    id,
                    format!(
                        "ISR {isr} at {} s would read SOC {} at {} s in one accepted \
                         boundary at {time} s; an ISR reads only the SOC that scheduled it",
                        s.isr_time(isr),
                        isr + 1,
                        s.soc_time(isr + 1)
                    ),
                ));
            }
            in_order("ISR", isr, s.isr_time(isr))?;
            self.ticks[1] = Some(isr);
            self.next_isr += 1;
        }
        let mut request = self.request_a;
        if due(s.half_time(self.next_half)) {
            let half = self.next_half;
            let zero = half % 2 == 0;
            let load = (zero && s.load_zero) || (!zero && s.load_prd);
            in_order(
                if load { "load" } else { "PWM half" },
                half,
                s.half_time(half),
            )?;
            // A request edge of the ending half period due here is a gate
            // event after the boundary; a tie lets the new request replace it.
            if due(self.edge) {
                in_order("gate request", half - 1, self.edge)?;
            }
            self.next_half += 1;
            if same_clock_time(s.half_time(self.next_half), time) {
                return Err(tie("PWM half period"));
            }
            if load {
                self.active = shadow;
                self.ticks[2] = Some(half);
            }
            // Request A while the up-down counter is below the duty. The
            // counter rises from ZERO and falls from PRD.
            let duty = self.active;
            let period = (half / 2) as f64;
            (request, self.edge) = if duty <= 0.0 {
                (false, f64::INFINITY)
            } else if duty >= 1.0 {
                (true, f64::INFINITY)
            } else if zero {
                (true, (period + duty / 2.0) / s.frequency)
            } else {
                (false, (period + 1.0 - duty / 2.0) / s.frequency)
            };
            if due(self.edge) {
                in_order("gate request", half, self.edge)?;
                (request, self.edge) = (!request, f64::INFINITY);
            }
        } else if due(self.edge) {
            in_order("gate request", self.next_half - 1, self.edge)?;
            (request, self.edge) = (!request, f64::INFINITY);
        }
        let before = self.gates;
        if request != self.request_a || !self.started {
            self.started = true;
            self.request_a = request;
            // Turn the other gate off and cancel its pending turn-on first.
            let (on, off) = if request { (0, 1) } else { (1, 0) };
            self.gates[off] = false;
            self.turn_on[off] = f64::INFINITY;
            if !self.gates[on] {
                let at = time + s.dead_time;
                if s.dead_time > 0.0 && same_clock_time(at, time) {
                    return Err(tie("deadTime_s"));
                }
                self.turn_on[on] = at;
            }
        }
        for gate in 0..2 {
            if due(self.turn_on[gate]) {
                self.turn_on[gate] = f64::INFINITY;
                // Only a turn-on still requested at its due time takes effect.
                self.gates[gate] = (gate == 0) == self.request_a;
            }
        }
        debug_assert!(self.next_edge() > time && !due(self.next_edge()));
        Ok(self.gates != before)
    }
}
