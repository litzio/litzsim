//! Initial outputs are a view of the unadvanced graph. Publish only the
//! drive values and their availability, leaving state for finish_initial.
use super::*;

impl Control<'_> {
    pub(super) fn prepare_output(
        &mut self,
        i: usize,
        end: f64,
        clocks: &[super::super::Clock<'_>],
    ) -> Result<(), Error> {
        let block = &self.blocks[i];
        // Signal sources keep held blocks in the evaluation order for
        // jump propagation. That must not publish a gate before its latch.
        if block.held {
            return Ok(());
        }
        let input = |pin: usize| self.values[block.inputs[pin]];
        let known = |pin: usize| self.initially_known(block.inputs[pin]).then(|| input(pin));
        let ready = block.inputs.iter().all(|&j| self.initially_known(j));
        let value = match &block.equation {
            Equation::Sensor(_, gain, _) => (*gain == 0.).then_some(0.),
            // A clocked command is held at zero until its first real tick.
            // Its time function is not the pre-tick output.
            Equation::Step { .. } | Equation::Ramp { .. }
                if block
                    .clock
                    .as_ref()
                    .is_some_and(|clock| !same_clock_time(clock.next(), 0.)) =>
            {
                Some(0.)
            }
            Equation::Integrator {
                state,
                min,
                max,
                wrap,
                ..
            } => Some(integral_limit(*state, *min, *max, *wrap)),
            Equation::Pi {
                state,
                kp,
                min,
                max,
                ..
            } => {
                let proportional = if block.clock.is_some() || *kp == 0. {
                    Some(0.)
                } else {
                    known(0).map(|v| kp * v)
                };
                proportional.map(|v| (state + v).clamp(*min, *max))
            }
            Equation::TransferFunction(space) => (ready || space.feedthrough() == 0.)
                .then(|| space.clone().advance(known(0).unwrap_or_default(), 0.)),
            Equation::DigitalPwm { .. }
            | Equation::ScheduledOutput
            | Equation::PhaseShiftPwm { .. }
            | Equation::Pwm => Some(self.values[i]),
            Equation::MathFunction(expr) => expr.initial_value(known),
            Equation::Gain(0.) => Some(0.),
            Equation::Product(div)
                if div
                    .iter()
                    .enumerate()
                    .any(|(k, &d)| d && known(k) == Some(0.)) =>
            {
                None
            }
            Equation::Product(div)
                if div
                    .iter()
                    .enumerate()
                    .any(|(k, &d)| !d && known(k) == Some(0.)) =>
            {
                Some(0.)
            }
            _ if !ready => None,
            Equation::Comparator => {
                let delta = self.difference(i);
                let high = if delta == 0. && self.right_probe_outputs.binary_search(&i).is_ok() {
                    self.right_comparator_level(i, 0., end, clocks, |at| {
                        self.probe_comparator(i, 0., at, true, &mut |_, _| 0.)
                    })?
                } else {
                    delta > 0.
                };
                Some(f64::from(high))
            }
            Equation::DutyPwm { .. } => {
                let duty = input(0).clamp(0., 1.);
                let level = clocks
                    .iter()
                    .find(|c| c.output == i)
                    .is_some_and(|c| c.right_level(0., Some(duty)));
                if let Equation::DutyPwm { duty: stored } = &mut self.blocks[i].equation {
                    *stored = duty;
                }
                Some(f64::from(level))
            }
            eq if eq.is_time_source() => Some(eq.source_value(0.)),
            eq => Some(eq.combinational_value(block.id, 0., input, block.inputs.len())?),
        }
        .filter(|v| v.is_finite());
        self.blocks[i].deferred = value.is_none();
        self.values[i] = value.unwrap_or_default();
        Ok(())
    }

    pub(in crate::solver) fn pending_drives(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for (&id, &(_, i)) in &self.power_inputs {
            if !self.initially_known(i) {
                ids.push(id.to_owned());
            }
        }
        for (&id, (gate, _)) in &self.gates {
            let i = match gate {
                GateSource::Signal { output } => *output,
                GateSource::Pwm(name) => self.outputs[name],
                _ => continue,
            };
            if !self.initially_known(i) {
                ids.push(id.to_owned());
            }
        }
        ids
    }

    pub(in crate::solver) fn capture_changes(&self, other: &Self, storage: bool) -> Vec<String> {
        let differs = |a: f64, b: f64| {
            let scale = a.abs().max(b.abs());
            let tolerance = if storage {
                64. * f64::EPSILON * scale.max(1.)
            } else {
                1e-9_f64.max(1e-6 * scale)
            };
            (a - b).abs() > tolerance
        };
        let mut changed = Vec::new();
        let mut decisions = Vec::new();
        for (i, block) in self.blocks.iter().enumerate() {
            let a = self.values[i];
            let b = other.values[i];
            let retained = block.clock.is_some()
                || self.recorded.contains(&i)
                || self.probes.iter().any(|p| p.1 == i)
                || matches!(
                    block.equation,
                    Equation::Sampler
                        | Equation::TransferFunction(_)
                        | Equation::Pi { .. }
                        | Equation::Integrator { .. }
                        | Equation::DigitalPwm { .. }
                );
            let discrete = matches!(
                block.equation,
                Equation::Comparator
                    | Equation::Logic { .. }
                    | Equation::Not { .. }
                    | Equation::ScheduledOutput
                    | Equation::Pwm
                    | Equation::DutyPwm { .. }
            );
            let state = match (&block.equation, &other.blocks[i].equation) {
                (Equation::Pi { state: a, .. }, Equation::Pi { state: b, .. })
                | (Equation::Integrator { state: a, .. }, Equation::Integrator { state: b, .. })
                | (Equation::DutyPwm { duty: a }, Equation::DutyPwm { duty: b }) => differs(*a, *b),
                _ => false,
            };
            if discrete && a != b || retained && differs(a, b) || state {
                if discrete && a != b {
                    decisions.push(block.id.to_owned());
                } else {
                    changed.push(block.id.to_owned());
                }
            }
        }
        if decisions.is_empty() {
            changed
        } else {
            decisions
        }
    }
}
