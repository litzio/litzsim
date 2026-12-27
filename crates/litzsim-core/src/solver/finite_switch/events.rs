//! A branch pauses before the left limit. On resume the order is left
//! limit, control (including comparator edges), load change, natural
//! transition, drives and modes, right limit, then stop or consume the tick.
//! Only accepted events survive a branch. Trial endpoints are recomputed.
use super::*;

#[derive(Clone)]
pub(super) struct Events {
    pub time: f64,
    pub tick: u64,
    pub on_grid: bool,
    pub boundary: Boundary,
    pub crossings: Vec<ComparatorEdge>,
}

// Control (including comparator edges) runs before a simultaneous junction
// change. A restart expiry alone neither samples control nor updates drives.
#[derive(Clone, Copy)]
pub(super) enum Boundary {
    Control { natural: Option<usize> },
    Natural(usize),
    Restart,
}

impl Boundary {
    pub fn closes(self) -> bool {
        matches!(self, Self::Control { .. })
    }

    pub fn natural(self) -> Option<usize> {
        match self {
            Self::Control { natural } => natural,
            Self::Natural(i) => Some(i),
            Self::Restart => None,
        }
    }

    pub fn updates_drives(self) -> bool {
        !matches!(self, Self::Restart)
    }
}

impl Events {
    pub fn initial() -> Self {
        Self {
            time: 0.,
            tick: 1,
            on_grid: false,
            boundary: Boundary::Control { natural: None },
            crossings: Vec::new(),
        }
    }

    // Pause before either limit is recorded. On resume this tick and all
    // pending changes still belong to the boundary we just reached.
    pub fn at_branch(&self, until: Option<u64>) -> bool {
        self.on_grid && until == Some(self.tick)
    }

    pub fn next_grid(&self, integration: &IntegrationStep, divisions: u64) -> f64 {
        let tick = self.tick + u64::from(self.on_grid);
        if tick % divisions == 0 {
            (tick / divisions) as f64 * integration.requested_s
        } else {
            tick as f64 * integration.applied_s
        }
    }

    // Called after the right limit. Stop wins over consuming a grid tick.
    pub fn finish_boundary(&mut self, stop: f64) -> bool {
        if self.time == stop {
            return true;
        }
        self.tick += u64::from(self.on_grid);
        false
    }

    pub fn accept(&mut self, time: f64, grid: f64, boundary: Boundary) {
        self.time = time;
        self.on_grid = same_clock_time(grid, time);
        self.boundary = boundary;
        #[cfg(test)]
        boundary_trace::accepted(time, self.on_grid, boundary.closes());
    }
}

pub(super) struct Interval {
    pub(super) grid: f64,
    pub(super) reserved: f64,
    // The control endpoint survives a shorter trial for local restart.
    pub(super) end: f64,
}

impl Interval {
    pub fn new(
        grid: f64,
        stop: f64,
        discontinuity: f64,
        phase_shift: &[(&str, usize, phase_shift_pwm::PhaseShiftPwm)],
    ) -> Self {
        let next_pwm_edge = phase_shift
            .iter()
            .map(|(_, _, timer)| timer.next_edge())
            .fold(f64::INFINITY, f64::min);
        let reserved = discontinuity.min(next_pwm_edge);
        // Keep the grid representation on a clock tie, then snap to stop.
        let boundary_end = grid.min(stop);
        let mut end = if same_clock_time(boundary_end, reserved) {
            boundary_end
        } else {
            boundary_end.min(reserved)
        };
        if same_clock_time(end, stop) {
            end = stop;
        }
        Self {
            grid,
            reserved,
            end,
        }
    }

    // Drives use the next grid or reservation, even on the final boundary.
    pub fn right_sample(&self, time: f64) -> f64 {
        time.midpoint(self.reserved.min(self.grid))
    }

    pub fn target(
        &self,
        time: f64,
        method: IntegrationMethod,
        restart_until: &[f64],
    ) -> Result<f64, Error> {
        let end = self.end;
        // Only a strictly interior expiry can shorten this trial.
        let restart_end = restart_until
            .iter()
            .copied()
            .filter(|&until| {
                method != IntegrationMethod::BackwardEuler
                    && until > time
                    && until < end
                    && !same_clock_time(until, time)
                    && !same_clock_time(until, end)
            })
            .fold(f64::INFINITY, f64::min);
        let target = end.min(restart_end);
        if target <= time {
            return Err(Error::new(
                "simulationFailed",
                format!("Non-advancing grid or control clock at {time} s"),
            ));
        }
        Ok(target)
    }

    // Power comparators can shorten the junction trial. Only exact equality
    // retains the junction, whereas the grid admits roundoff-separated times.
    // Observer edges may join a closing boundary later, never create one.
    pub fn boundary(
        &self,
        at: f64,
        crossing: Option<(f64, usize)>,
        crossings: &[ComparatorEdge],
    ) -> Boundary {
        let natural = crossing.filter(|(root, _)| *root == at).map(|(_, i)| i);
        if !crossings.is_empty() || at == self.end || same_clock_time(at, self.grid) {
            Boundary::Control { natural }
        } else if let Some(i) = natural {
            Boundary::Natural(i)
        } else {
            Boundary::Restart
        }
    }

    pub fn before_reservation(&self, at: f64) -> bool {
        at < self.reserved && !same_clock_time(at, self.reserved)
    }
}
