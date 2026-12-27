//! The left and right value of every recorded output at one boundary (#532).
//! The recorder reads the boundary before and after the solver updates it. The
//! evaluation works on its own copies, and no value goes back to the solver.
//!
//! At most control boundaries no output steps. The two sides are then the values
//! that the solver has just accepted, and only the marks below are kept current.
use super::*;
use crate::circuit::Motion;

/// Why an output keeps its former recorded values: the held value on the left
/// and the published one on the right. The later reason wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::solver) enum KeptReason {
    /// The evaluation gave an error or a non-finite value.
    Failed,
    /// The inputs that the solver used could not be confirmed.
    Unreproduced,
    /// Between two control updates, the state does not continue from the last
    /// one: a limit rejected its increment or its input has jumped since.
    BrokenTrajectory,
    /// The output, or a signal that it reads or has integrated, can jump at a
    /// time that the solver does not locate.
    UnlocatedJump,
}

/// `None` if each side is evaluated from the inputs of that side.
pub(in crate::solver) type Kept = Option<KeptReason>;

/// What one boundary did, read after its right limit.
#[derive(Clone, Copy)]
pub(in crate::solver) struct Settled<'c, 'a> {
    pub control: &'c Control<'a>,
    /// The outputs before the update, if the boundary updated the controls.
    pub held: Option<&'c [f64]>,
    pub time: f64,
    /// The electrical solution was solved again.
    pub switched: bool,
    /// The recorder stores this time.
    pub stored: bool,
}

#[derive(Clone)]
pub(in crate::solver) struct Sides<'a> {
    /// The recorded outputs and signal probes, in row order.
    outputs: Vec<usize>,
    /// The entries of the evaluation order behind them. Discrete outputs end
    /// the search, because their two values are known.
    plan: Vec<usize>,
    discrete: Vec<usize>,
    sensors: Vec<usize>,
    states: Vec<StateBefore>,
    /// Sources that jump, with their next jump after the last boundary.
    resets: Vec<(usize, f64)>,
    component: Vec<Option<usize>>,
    stateful: bool,
    /// The states advanced to a time without a control update.
    sampled: Option<Box<Control<'a>>>,
    sampled_failed: bool,
    held: Vec<f64>,
    values: [Vec<f64>; 2],
    kept: Vec<Kept>,
    /// `kept` at every time from now on.
    lasting: Vec<Kept>,
    /// Positions in `outputs`.
    lasting_outputs: Vec<usize>,
    /// The state has integrated an input with an unlocated jump.
    tainted: Vec<bool>,
    broken: Vec<bool>,
    any_broken: bool,
    /// The output jumped between two boundaries since the last stored row.
    missed: Vec<bool>,
    any_missed: bool,
    /// No source jumps before this time. Zero until time zero is settled.
    next_reset: f64,
    /// A state can wrap or reach a limit.
    watched: bool,
    interval: f64,
    #[cfg(test)]
    check: Option<Box<Control<'a>>>,
}

/// A PI or an integrator before the update of a boundary.
#[derive(Clone)]
struct StateBefore {
    index: usize,
    /// Its place in a feedback loop.
    member: Option<(usize, usize)>,
    state: f64,
    previous_input: f64,
}

/// A continuous state read on both sides of one time.
struct StateSides {
    values: [f64; 2],
    /// A limit rejected the increment, so the state is not the integral that
    /// the output was computed from.
    rejected: bool,
    reproduced: bool,
    wrapped: bool,
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

impl TransferState {
    #[cfg(test)]
    pub(super) fn state(&self) -> &[f64] {
        match self {
            Self::Low(space) => &space.state,
            Self::High(space) => &space.state,
        }
    }

    fn input(&self) -> Option<f64> {
        match self {
            Self::Low(space) => space.input,
            Self::High(space) => space.input,
        }
    }

    pub(super) fn output_for(&self, u: f64) -> f64 {
        match self {
            Self::Low(space) => space.output(&space.state, u),
            Self::High(space) => space.output(&space.state, u),
        }
    }
}

impl<'a> Sides<'a> {
    /// `outputs` selects from the recorded outputs and signal probes in order.
    pub fn new(control: &Control<'a>, outputs: Vec<usize>) -> Self {
        let count = control.blocks.len();
        let discrete: Vec<_> = (0..count).map(|i| control.is_discrete(i)).collect();
        let mut component = vec![None; count];
        for (index, members) in control.feedback.iter().enumerate() {
            for member in members {
                component[member.index] = Some(index);
            }
        }
        // A jump of a block itself lasts for the whole run and passes to every
        // block behind it. Those keep their former values and need no evaluation.
        let mut steady = discrete.clone();
        let mut lasting = vec![None; count];
        for &entry in &control.order {
            let mut jumps = false;
            for index in control.members(entry).filter(|&index| !discrete[index]) {
                let motion = control.motion(index, component[index].is_some(), &steady);
                steady[index] = motion == Motion::Steady;
                let inputs = &control.blocks[index].inputs;
                jumps |= motion == Motion::Jumps
                    || inputs.iter().any(|&driver| lasting[driver].is_some());
            }
            if jumps {
                for index in control.members(entry).filter(|&index| !discrete[index]) {
                    lasting[index] = Some(KeptReason::UnlocatedJump);
                }
            }
        }
        let mut needed = vec![false; count];
        let mut pending = outputs.clone();
        pending.retain(|&index| lasting[index].is_none());
        while let Some(i) = pending.pop() {
            if std::mem::replace(&mut needed[i], true) || discrete[i] {
                continue;
            }
            pending.extend(&control.blocks[i].inputs);
            if let Some(c) = component[i] {
                pending.extend(control.feedback[c].iter().map(|member| member.index));
            }
        }
        let plan = control.order.iter().copied().filter(|&entry| {
            let mut members = control.members(entry);
            members.any(|index| needed[index] && !discrete[index])
        });
        let plan = plan.collect();
        let find = |wanted: &dyn Fn(&Block<'_>) -> bool| -> Vec<usize> {
            (0..count)
                .filter(|&i| needed[i] && !discrete[i] && wanted(&control.blocks[i]))
                .collect()
        };
        let states: Vec<StateBefore> = find(&|block| {
            matches!(
                block.equation,
                Equation::Pi { .. } | Equation::Integrator { .. }
            )
        })
        .into_iter()
        .map(|index| StateBefore {
            index,
            member: component[index].map(|c| {
                let mut members = control.feedback[c].iter();
                let place = members.position(|member| member.index == index);
                (c, place.expect("loop member"))
            }),
            state: 0.0,
            previous_input: 0.0,
        })
        .collect();
        let resets = find(&|block| block.equation.is_time_source() && !block.equation.is_smooth())
            .into_iter()
            .map(|i| (i, control.blocks[i].equation.next_corner(0.0)))
            .collect();
        let watched = states
            .iter()
            .any(|saved| match control.blocks[saved.index].equation {
                Equation::Integrator { wrap, .. } => wrap,
                Equation::Pi { min, max, .. } => min.is_finite() || max.is_finite(),
                _ => false,
            });
        let mut sides = Self {
            plan,
            sensors: find(&|block| matches!(block.equation, Equation::Sensor(..))),
            stateful: !find(&|block| block.is_state()).is_empty(),
            discrete: (0..count).filter(|&i| needed[i] && discrete[i]).collect(),
            states,
            resets,
            component,
            sampled: None,
            sampled_failed: false,
            held: vec![0.0; count],
            values: [vec![0.0; count], vec![0.0; count]],
            kept: vec![None; count],
            lasting,
            lasting_outputs: Vec::new(),
            tainted: vec![false; count],
            broken: vec![false; count],
            any_broken: false,
            missed: vec![false; count],
            any_missed: false,
            next_reset: 0.0,
            watched,
            interval: 0.0,
            outputs,
            #[cfg(test)]
            check: crate::solver::boundary_trace::exhaustive().then(|| Box::new(control.clone())),
        };
        sides.list_lasting();
        sides
    }

    /// Pass on what the states have integrated to every block behind them.
    fn mark_lasting(&mut self, control: &Control<'a>) {
        for &entry in &self.plan {
            let jumps = control.members(entry).any(|i| {
                self.tainted[i]
                    || control.blocks[i]
                        .inputs
                        .iter()
                        .any(|&driver| self.lasting[driver].is_some())
            });
            for i in control.members(entry).filter(|_| jumps) {
                self.lasting[i] = Some(KeptReason::UnlocatedJump);
            }
        }
        self.list_lasting();
    }

    fn list_lasting(&mut self) {
        let outputs = self.outputs.iter().enumerate();
        self.lasting_outputs = outputs
            .filter_map(|(output, &i)| self.lasting[i].map(|_| output))
            .collect();
    }

    /// Read the left side of `time`, before anything of this boundary happens.
    /// `closes` tells whether it updates the controls accepted at `control_time`.
    pub fn before(
        &mut self,
        control: &Control<'a>,
        time: f64,
        control_time: f64,
        closes: bool,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) {
        self.interval = time - control_time;
        if closes {
            // The solver keeps the outputs. Only it knows the states later.
            for saved in &mut self.states {
                if let Some((c, place)) = saved.member {
                    saved.previous_input = control.feedback[c][place].previous_input;
                }
                saved.state = control.integral(saved.index);
            }
            #[cfg(test)]
            if let Some(check) = &mut self.check {
                check.clone_from(&Box::new(control.clone()));
            }
            return;
        }
        self.held.copy_from_slice(&control.values);
        for &i in &self.sensors {
            self.values[0][i] = control.sensed(i, &mut sense);
        }
        if !self.stateful {
            return;
        }
        let plan = &self.plan;
        let sampled = self.sampled.get_or_insert_with(|| {
            let mut copy = Box::new(control.clone());
            for block in &mut copy.blocks {
                block.sample_input = false;
            }
            for i in plan.iter().flat_map(|&entry| control.members(entry)) {
                copy.blocks[i].sample_input = true;
            }
            copy
        });
        sampled.reset_trial(control);
        // A failure can leave some values of the copy unchanged, so none of
        // its states is read then.
        self.sampled_failed = sampled
            .evaluate(
                time,
                self.interval,
                Evaluation::Sample,
                &[],
                &[],
                None,
                None,
                sense,
            )
            .is_err();
    }

    /// Settle the boundary. If this returns false, no output steps and the
    /// accepted outputs are both sides. Otherwise [`Self::side`] holds them.
    #[inline]
    pub fn after(
        &mut self,
        at: Settled<'_, 'a>,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) -> bool {
        // A right value differs from the accepted one only through an event of
        // this list. Otherwise its inputs have the same bits on both sides, and
        // so do the inputs that the update has read.
        let steady = at.time < self.next_reset
            && !(at.switched && !self.sensors.is_empty())
            && !(at.stored && self.any_missed)
            && at.held.is_some_and(|held| {
                let mut discrete = self.discrete.iter();
                discrete.all(|&i| same(held[i], at.control.values[i]))
            });
        #[cfg(test)]
        let steady = steady && self.check.is_none();
        if steady && (!(self.watched || self.any_broken) || self.continues(at)) {
            return false;
        }
        self.evaluate_event(at, &mut sense);
        true
    }

    /// Whether no integrator wraps in the update. Then settle which states
    /// continue from it.
    fn continues(&mut self, at: Settled<'_, 'a>) -> bool {
        let control = at.control;
        for saved in &self.states {
            let block = &control.blocks[saved.index];
            if let Equation::Integrator {
                wrap: true,
                min,
                max,
                ..
            } = block.equation
                && saved.member.is_none()
            {
                let next = saved.advanced(control.values[block.inputs[0]], self.interval);
                if !(min..max).contains(&next) {
                    return false;
                }
            }
        }
        // Every update decides anew whether a state continues from it.
        if self.any_broken {
            self.broken.fill(false);
            self.any_broken = false;
        }
        for saved in &self.states {
            let block = &control.blocks[saved.index];
            if let Equation::Pi {
                state, ki, limited, ..
            } = block.equation
                && limited != 0
                && !same(
                    state,
                    saved.integral(ki, control.values[block.inputs[0]], self.interval),
                )
            {
                self.any_broken = true;
                match saved.member {
                    None => self.broken[saved.index] = true,
                    Some((c, _)) => {
                        for member in &control.feedback[c] {
                            self.broken[member.index] = true;
                        }
                    }
                }
            }
        }
        true
    }

    // Events are rare next to the boundaries without one.
    #[cold]
    #[inline(never)]
    fn evaluate_event(
        &mut self,
        at: Settled<'_, 'a>,
        sense: &mut dyn FnMut(usize, RecordQuantity) -> f64,
    ) {
        let control = at.control;
        self.pass_resets(control, at.time);
        // The calls below borrow the graph copies apart from the results.
        let own_held = std::mem::take(&mut self.held);
        let sampled = self.sampled.take();
        let plan = std::mem::take(&mut self.plan);
        let held = at.held.unwrap_or(&own_held);
        for &i in &self.discrete {
            self.values[0][i] = held[i];
            self.values[1][i] = control.values[i];
        }
        for &i in &self.sensors {
            if at.held.is_some() {
                // The update has read the left solution.
                self.values[0][i] = control.values[i];
            }
            self.values[1][i] = control.sensed(i, sense);
        }
        let settled = if at.held.is_some() {
            Some(control)
        } else {
            sampled.as_deref()
        };
        let mut tainted = false;
        self.any_broken = false;
        for &entry in &plan {
            tainted |= self.evaluate_entry(at, held, settled, entry);
        }
        // Time zero has only a right side.
        if at.time == 0.0 {
            let [left, right] = &mut self.values;
            left.copy_from_slice(right);
        }
        if at.stored && self.any_missed {
            self.missed.fill(false);
            self.any_missed = false;
        }
        self.held = own_held;
        self.sampled = sampled;
        self.plan = plan;
        if tainted {
            self.mark_lasting(control);
        }
    }

    /// Find the next jump of each source, and mark the ones that passed between
    /// the boundaries.
    fn pass_resets(&mut self, control: &Control<'a>, time: f64) {
        self.next_reset = f64::INFINITY;
        for (i, reset) in &mut self.resets {
            if *reset <= time || same_clock_time(*reset, time) {
                if !same_clock_time(*reset, time) {
                    self.missed[*i] = true;
                    self.any_missed = true;
                }
                *reset = control.blocks[*i].equation.next_corner(time);
            }
            // Stay below every time that counts as the reset itself.
            let before = *reset * (1.0 - 2.0 * crate::solver::CLOCK_EPSILON);
            self.next_reset = self.next_reset.min(before);
        }
    }

    /// Evaluate one block, or the members of one feedback loop together. A loop
    /// is kept as a whole, so no mark has to travel around it. Returns whether
    /// a state has newly integrated an unlocated jump.
    fn evaluate_entry(
        &mut self,
        at: Settled<'_, 'a>,
        held: &[f64],
        settled: Option<&Control<'a>>,
        entry: usize,
    ) -> bool {
        let Settled { control, time, .. } = at;
        let closes = at.held.is_some();
        let looped = entry >= control.blocks.len();
        let mut kept: Kept = None;
        let mut jumped = false;
        for i in control.members(entry) {
            for &driver in &control.blocks[i].inputs {
                if looped && self.component[driver] == self.component[i] {
                    continue;
                }
                kept = kept.max(self.kept[driver]);
                jumped |= !same(self.values[0][driver], self.values[1][driver]);
            }
        }
        let unlocated = kept == Some(KeptReason::UnlocatedJump);
        let mut keep = |reason| kept = kept.max(Some(reason));
        let stateful = control.members(entry).any(|i| control.blocks[i].is_state());
        if control
            .members(entry)
            .any(|i| self.tainted[i] || self.missed[i])
        {
            keep(KeptReason::UnlocatedJump);
        }
        if stateful && !closes {
            if self.sampled_failed {
                keep(KeptReason::Failed);
            }
            if control.members(entry).any(|i| self.broken[i]) {
                keep(KeptReason::BrokenTrajectory);
            }
        }
        let mut broken = false;
        for i in control.members(entry) {
            let block = &control.blocks[i];
            let sides = if block.is_state() {
                let state = self.state_sides(at, settled.expect("states at this time"), i);
                if !state.reproduced {
                    keep(KeptReason::Unreproduced);
                }
                if state.wrapped {
                    self.missed[i] = true;
                    self.any_missed = true;
                    keep(KeptReason::UnlocatedJump);
                }
                broken |= state.rejected || !state.reproduced;
                Some(state.values)
            } else {
                self.stateless_sides(block, i, time)
            };
            match sides.filter(|sides| sides.iter().all(|side| side.is_finite())) {
                Some([left, right]) => {
                    self.values[0][i] = left;
                    self.values[1][i] = right;
                }
                None => keep(KeptReason::Failed),
            }
        }
        let mut newly_tainted = false;
        for i in control.members(entry) {
            if stateful {
                newly_tainted |= unlocated && !self.tainted[i];
                self.tainted[i] |= unlocated;
                self.broken[i] = if closes {
                    broken
                } else {
                    self.broken[i] || jumped
                };
                self.any_broken |= self.broken[i];
            }
            if kept.is_some() {
                self.values[0][i] = control.recorded_value(held, i, time);
                self.values[1][i] = control.recorded_value(&control.values, i, time);
            }
            self.kept[i] = kept;
        }
        newly_tainted
    }

    fn stateless_sides(&self, block: &Block<'_>, index: usize, time: f64) -> Option<[f64; 2]> {
        let equation = &block.equation;
        if matches!(equation, Equation::Sensor(..)) {
            return Some([self.values[0][index], self.values[1][index]]);
        }
        if equation.is_time_source() {
            return Some([equation.left_value(time), equation.source_value(time)]);
        }
        let side = |values: &[f64]| {
            equation
                .combinational_value(
                    block.id,
                    time,
                    |pin| values[block.inputs[pin]],
                    block.inputs.len(),
                )
                .ok()
        };
        Some([side(&self.values[0])?, side(&self.values[1])?])
    }

    /// Both sides of a continuous state from one shared state: the accepted one
    /// at a control boundary, and the one advanced with the left inputs at any
    /// other time. Only the direct path of the input differs between the sides.
    fn state_sides(&self, at: Settled<'_, 'a>, settled: &Control<'a>, index: usize) -> StateSides {
        let h = self.interval;
        let block = &settled.blocks[index];
        let input = block.inputs[0];
        let sides = [self.values[0][input], self.values[1][input]];
        let right = settled.values[input];
        let used = if settled.scratch.interval.is_some() {
            settled.scratch.control.as_ref().unwrap().values[input]
        } else {
            right
        };
        let accepted = settled.values[index];
        let mut result = StateSides {
            values: [accepted; 2],
            rejected: false,
            reproduced: true,
            wrapped: false,
        };
        if block.equation.breaks_feedback() && self.component[index].is_some() {
            // The loop corrected this state with a provisional input.
            #[cfg(test)]
            self.count(at, None);
            return result;
        }
        match block.equation {
            Equation::Integrator { min, max, wrap, .. } => {
                let advanced = self.saved(at, index).advanced(used, h);
                result.reproduced = same(integral_limit(advanced, min, max, wrap), accepted);
                result.wrapped = wrap && !(min..max).contains(&advanced);
            }
            Equation::Pi {
                candidate,
                rejected,
                state: stored,
                kp,
                ki,
                min,
                max,
                ..
            } => {
                let saved = self.saved(at, index);
                // Replay publication with the control input, before the
                // electrical switch can change the sensor in the right row.
                let published = if used == right { candidate } else { stored };
                let output = |u: f64, integral: f64| (kp * u + integral).clamp(min, max);
                result.rejected = rejected;
                result.reproduced = same(candidate, saved.integral(ki, used, h))
                    && same(output(right, published), accepted)
                    && same(stored, if rejected { saved.state } else { candidate });
                result.values = [
                    output(sides[0], candidate),
                    settled.pi_after_switch(index, sides[1]),
                ];
            }
            Equation::TransferFunction(ref space) => {
                result.values = sides.map(|u| space.output_for(u));
                // The block keeps the input that it was advanced with.
                result.reproduced = space
                    .input()
                    .is_some_and(|used| same(space.output_for(used), accepted));
                #[cfg(test)]
                if let Some(before) = self.check.as_ref().filter(|_| at.held.is_some()) {
                    result.reproduced &= self.replays(before, space, index, used, accepted);
                }
            }
            _ => unreachable!("continuous state"),
        }
        #[cfg(test)]
        self.count(at, Some(result.reproduced));
        result
    }

    /// The state before the update, or the accepted one between two updates.
    fn saved(&self, at: Settled<'_, 'a>, index: usize) -> StateBefore {
        let mut states = self.states.iter();
        let saved = states.find(|saved| saved.index == index).expect("a state");
        let mut saved = saved.clone();
        if at.held.is_none() {
            saved.state = at.control.integral(index);
            if let Some((c, place)) = saved.member {
                saved.previous_input = at.control.feedback[c][place].previous_input;
            }
        }
        saved
    }

    /// Whether advancing the transfer function again gives the accepted bits.
    #[cfg(test)]
    fn replays(
        &self,
        before: &Control<'a>,
        space: &TransferState,
        index: usize,
        used: f64,
        accepted: f64,
    ) -> bool {
        let Equation::TransferFunction(mut replay) = before.blocks[index].equation.clone() else {
            unreachable!("transfer function")
        };
        match self.component[index] {
            Some(c) => {
                let mut members = before.feedback[c].iter();
                let member = members.find(|member| member.index == index);
                let previous = member.expect("loop member").previous_input;
                replay.feedback(previous, used, self.interval, false)
            }
            None => replay.advance(used, self.interval),
        };
        same(
            replay.output_for(space.input().expect("an input")),
            accepted,
        ) && std::iter::zip(replay.state(), space.state()).all(|(&a, &b)| same(a, b))
    }

    #[cfg(test)]
    fn count(&self, at: Settled<'_, 'a>, reproduced: Option<bool>) {
        if self.check.is_some() && at.held.is_some() && self.interval > 0.0 {
            crate::solver::boundary_trace::repeated(reproduced);
        }
    }

    pub fn len(&self) -> usize {
        self.outputs.len()
    }

    /// The outputs that keep their former values at every time from now on.
    pub fn lasting(&self) -> &[usize] {
        &self.lasting_outputs
    }

    /// `evaluated` is what [`Self::after`] has returned for this time.
    pub fn kept(&self, output: usize, evaluated: bool) -> Kept {
        let index = self.outputs[output];
        self.lasting[index].or(self.kept[index].filter(|_| evaluated))
    }

    pub fn side(&self, at: Settled<'_, 'a>, evaluated: bool, side: usize, output: usize) -> f64 {
        let index = self.outputs[output];
        if self.lasting[index].is_some() {
            self.former(at, side, output)
        } else if evaluated {
            self.values[side][index]
        } else {
            at.control.values[index]
        }
    }

    /// Append both sides of every output at a time without an event: the accepted
    /// value, or the two former ones of an output that keeps them. Returns
    /// whether any differ. Without such an output, `right` stays as it is.
    #[inline]
    pub fn steady(&self, at: Settled<'_, 'a>, left: &mut Vec<f64>, right: &mut Vec<f64>) -> bool {
        let values = &at.control.values[..];
        if self.lasting_outputs.is_empty() {
            left.extend(self.outputs.iter().map(|&index| values[index]));
            return false;
        }
        let held = at.held.unwrap_or(&self.held);
        right.clear();
        right.extend_from_slice(left);
        let mut pair = false;
        for &index in &self.outputs {
            let sides = if self.lasting[index].is_none() {
                [values[index]; 2]
            } else if at.control.records_its_value(index) {
                [held[index], values[index]]
            } else {
                [held, values].map(|values| at.control.recorded_value(values, index, at.time))
            };
            left.push(sides[0]);
            right.push(sides[1]);
            pair |= sides[0] != sides[1];
        }
        pair
    }

    /// The former recorded value: from the outputs before the boundary on the
    /// left and from the published ones on the right.
    pub fn former(&self, at: Settled<'_, 'a>, side: usize, output: usize) -> f64 {
        let values = match side {
            0 => at.held.unwrap_or(&self.held),
            _ => &at.control.values,
        };
        at.control
            .recorded_value(values, self.outputs[output], at.time)
    }
}

impl StateBefore {
    /// An integrator outside a loop, before its limits.
    fn advanced(&self, u: f64, h: f64) -> f64 {
        if h > 0.0 {
            self.state + u * h
        } else {
            self.state
        }
    }

    /// The integral that a PI adds to its proportional term.
    fn integral(&self, ki: f64, u: f64, h: f64) -> f64 {
        self.state
            + if h <= 0.0 {
                0.0
            } else if self.member.is_some() {
                (h / 2.0) * (ki * self.previous_input + ki * u)
            } else {
                (ki * u) * h
            }
    }
}

impl Equation {
    /// A time source without a jump of its own.
    fn is_smooth(&self) -> bool {
        !matches!(
            self,
            Self::Step { .. } | Self::SineTheta { .. } | Self::Carrier { sawtooth: true, .. }
        )
    }
}

impl Block<'_> {
    pub(super) fn is_state(&self) -> bool {
        matches!(
            self.equation,
            Equation::Pi { .. } | Equation::Integrator { .. } | Equation::TransferFunction(_)
        )
    }
}

impl Control<'_> {
    /// The blocks that an entry of the evaluation order stands for.
    fn members(&self, entry: usize) -> impl Iterator<Item = usize> + '_ {
        let (single, members) = match entry.checked_sub(self.blocks.len()) {
            None => (Some(entry), &[][..]),
            Some(component) => (None, &self.feedback[component][..]),
        };
        single
            .into_iter()
            .chain(members.iter().map(|member| member.index))
    }

    /// Whether [`Self::recorded_value`] is the published value of the block.
    fn records_its_value(&self, index: usize) -> bool {
        !matches!(
            self.blocks[index].equation,
            Equation::SineTheta { .. } | Equation::Injection(_)
        )
    }

    /// The state of a PI or an integrator.
    fn integral(&self, index: usize) -> f64 {
        match self.blocks[index].equation {
            Equation::Pi { state, .. } | Equation::Integrator { state, .. } => state,
            _ => unreachable!("an integral"),
        }
    }

    fn sensed(&self, index: usize, sense: &mut dyn FnMut(usize, RecordQuantity) -> f64) -> f64 {
        let Equation::Sensor(quantity, gain, device) = self.blocks[index].equation else {
            unreachable!("a sensor")
        };
        sense(device, quantity) * gain
    }

    /// How a continuous output moves between located events. A block that
    /// branches or divides is safe only if its inputs keep their values there.
    fn motion(&self, index: usize, looped: bool, steady: &[bool]) -> Motion {
        let block = &self.blocks[index];
        let steady = |pin: usize| steady[block.inputs[pin]];
        let all = (0..block.inputs.len()).all(steady);
        match &block.equation {
            Equation::Constant(_) | Equation::Step { .. } => Motion::Steady,
            Equation::Integrator { wrap: true, .. } if looped => Motion::Jumps,
            // The tone starts from zero and moves even with a constant input.
            Equation::Injection(_) => Motion::Continuous,
            // The solver computes the reset times of a rising angle only.
            Equation::SineTheta { frequency, .. } if *frequency < 0.0 => Motion::Jumps,
            Equation::MathFunction(expression) => expression.motion(steady),
            Equation::Atan2 | Equation::Not { .. } | Equation::Logic { .. } if !all => {
                Motion::Jumps
            }
            Equation::Product(divides)
                if divides
                    .iter()
                    .enumerate()
                    .any(|(pin, &divides)| divides && !steady(pin)) =>
            {
                Motion::Jumps
            }
            equation if equation.is_combinational() && all => Motion::Steady,
            _ => Motion::Continuous,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::boundary_trace::with_sides;

    fn settled<'c, 'a>(control: &'c Control<'a>, held: &'c [f64], time: f64) -> Settled<'c, 'a> {
        Settled {
            control,
            held: Some(held),
            time,
            switched: false,
            stored: true,
        }
    }

    /// No circuit is known to give an update that the replay cannot repeat, so
    /// this changes the accepted output or state by one bit after the update.
    #[test]
    fn an_update_that_the_replay_cannot_repeat_keeps_the_former_values() {
        let document = Document::from_bytes(
            br#"{
            "version":22, "layout":{},
            "simulation":{"timeStep_s":0.25,"stopTime_s":0.5},
            "parts":{
                "ONE":{"type":"constant","parameters":{"value":1}},
                "PI":{"type":"pi","parameters":{"kp":2,"ki":1,"initialIntegral":0,"min":"-inf","max":"inf"}},
                "INT":{"type":"integrator","parameters":{"initialValue":0,"min":"-inf","max":"inf"}},
                "TF":{"type":"transferFunction","parameters":{"expression":"(4*s+1)/s"}},
                "SUM":{"type":"sum","parameters":{"inputs":"+++","iconShape":"round"}}
            },
            "nets":{"one":["ONE.out","PI.in","INT.in","TF.in"],
                "pi":["PI.out","SUM.in1"],"int":["INT.out","SUM.in2"],"tf":["TF.out","SUM.in3"]}
        }"#,
        )
        .unwrap();
        let doc = document.numeric();
        let compiled = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new());
        let mut start = compiled.unwrap().unwrap();
        start.prepare_initial(0.25, &[]).unwrap();
        // Replay reads the accepted input, never the startup preview.
        start.capture(0., 0., |_, _| unreachable!()).unwrap();
        start
            .finish_initial(&[], &mut |_, _, _| unreachable!(), |_, _| unreachable!())
            .unwrap();
        let sense = |_, _| unreachable!();
        let kept = Some(KeptReason::Unreproduced);
        let names = ["PI", "INT", "TF", "SUM"];
        let outputs = names.map(|name| start.output_index(name));
        const SUM: usize = 3;
        // Each case names the block and whether its output or its state changes.
        // The output of an integrator is its state.
        for (id, output) in [
            ("", false),
            ("PI", true),
            ("PI", false),
            ("INT", true),
            ("TF", true),
            ("TF", false),
        ] {
            let changes = !id.is_empty();
            let ((), trace) = with_sides(true, || {
                let mut control = start.clone();
                let mut sides = Sides::new(&control, outputs.to_vec());
                sides.before(&control, 0.0, 0.0, true, sense);
                sides.after(settled(&control, &control.values, 0.0), sense);

                sides.before(&control, 0.25, 0.0, true, sense);
                let held = control.values.clone();
                let mut accept = |time| {
                    let done = control.run_step(&[], time, 0.25, &[], None, None, sense);
                    done.unwrap();
                    control.clone()
                };
                let accepted = accept(0.25);
                let mut changed = accepted.clone();
                if changes {
                    let index = changed.output_index(id);
                    let value = match &mut changed.blocks[index].equation {
                        _ if output => &mut changed.values[index],
                        Equation::Pi { state, .. } => state,
                        Equation::TransferFunction(TransferState::Low(space)) => {
                            &mut space.state[0]
                        }
                        _ => unreachable!("a state apart from its output"),
                    };
                    *value = value.next_up();
                }
                let at = settled(&changed, &held, 0.25);
                assert!(sides.after(at, sense));
                for (output, name) in names.into_iter().enumerate() {
                    // The block and what reads it repeat the former values.
                    let expected = kept.filter(|_| changes && (name == id || output == SUM));
                    assert_eq!(sides.kept(output, true), expected, "{name}, {id}");
                    if expected.is_some() {
                        let read = [0, 1].map(|side| sides.side(at, true, side, output));
                        let index = outputs[output];
                        assert_eq!(read, [held[index], changed.values[index]]);
                    }
                }

                // The next update starts from the state that the solver holds.
                sides.before(&accepted, 0.5, 0.25, true, sense);
                sides.after(settled(&accept(0.5), &accepted.values, 0.5), sense);
                assert_eq!(sides.kept(SUM, true), None);
            });
            let count = (trace.reproduced, trace.mismatched);
            assert_eq!(
                count,
                if changes { (5, 1) } else { (6, 0) },
                "{id} {output}"
            );
        }
    }
}
