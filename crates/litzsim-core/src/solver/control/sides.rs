//! The left and right value of every output at one boundary, evaluated beside
//! the rows that the recorder stores (#532). It reads the accepted boundary
//! and works on its own copy of the control graph. No value goes back to the
//! solver, so the solution, the samples and the warnings stay the same.
use super::*;
use crate::circuit::Motion;

/// How far the two values of one output are confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SideSupport {
    /// Each side is evaluated from the inputs of that side.
    Evaluated,
    /// Both sides share the state that the solver accepted, but the left inputs
    /// alone lead to another state. The values repeat what the solver computed
    /// and are not confirmed as the limits of the signal.
    Pending,
    /// The two recorded values are kept.
    Kept(KeptReason),
}

/// Why an output keeps its recorded values. The later reason wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeptReason {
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

/// Checks of the continuous states at the boundaries after time zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Replays {
    /// The accepted output follows bit for bit from the previous state and the
    /// inputs of the update.
    pub reproduced: u64,
    pub mismatched: u64,
    /// The input of the update is not kept: a state that cuts a feedback loop.
    pub unverified: u64,
    /// The boundary did not update the state.
    pub idle: u64,
}

pub(in crate::solver) struct Sides<'a> {
    /// The states before the update at a control boundary, and the states
    /// advanced with the left inputs at every other time.
    copy: Control<'a>,
    component: Vec<Option<usize>>,
    discrete: Vec<bool>,
    /// The block can jump at an unlocated time even if its inputs do not.
    jumps: Vec<bool>,
    held: Vec<f64>,
    values: [Vec<f64>; 2],
    support: Vec<SideSupport>,
    /// The state has integrated an input with an unlocated jump.
    tainted: Vec<bool>,
    broken: Vec<bool>,
    /// The output jumped between two boundaries since the last stored row.
    missed: Vec<bool>,
    previous: f64,
    interval: f64,
    closes: bool,
    pub failure: Option<Error>,
    pub replays: Replays,
}

/// A continuous state read on both sides of one time.
struct StateSides {
    values: [f64; 2],
    /// The left inputs alone lead to another state.
    diverges: bool,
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
    #[inline]
    pub(super) fn state(&self) -> &[f64] {
        match self {
            Self::Low(space) => &space.state,
            Self::High(space) => &space.state,
        }
    }

    #[inline]
    fn input(&self) -> Option<f64> {
        match self {
            Self::Low(space) => space.input,
            Self::High(space) => space.input,
        }
    }

    #[inline]
    fn output_for(&self, u: f64) -> f64 {
        match self {
            Self::Low(space) => space.output(&space.state, u),
            Self::High(space) => space.output(&space.state, u),
        }
    }
}

impl<'a> Sides<'a> {
    #[inline]
    pub fn new(control: &Control<'a>) -> Self {
        let mut copy = control.clone();
        let count = copy.blocks.len();
        let discrete: Vec<_> = (0..count).map(|i| control.is_discrete(i)).collect();
        for (block, &discrete) in copy.blocks.iter_mut().zip(&discrete) {
            block.sample_input = !discrete;
        }
        let mut component = vec![None; count];
        for (index, members) in copy.feedback.iter().enumerate() {
            for member in members {
                component[member.index] = Some(index);
            }
        }
        let mut steady = discrete.clone();
        let mut jumps = vec![false; count];
        for index in copy.order.iter().flat_map(|&entry| copy.members(entry)) {
            if discrete[index] {
                continue;
            }
            let motion = copy.motion(index, component[index].is_some(), &steady);
            steady[index] = motion == Motion::Steady;
            jumps[index] = motion == Motion::Jumps;
        }
        Self {
            component,
            discrete,
            jumps,
            held: vec![0.0; count],
            values: [vec![0.0; count], vec![0.0; count]],
            support: vec![SideSupport::Evaluated; count],
            tainted: vec![false; count],
            broken: vec![false; count],
            missed: vec![false; count],
            previous: 0.0,
            interval: 0.0,
            closes: true,
            failure: None,
            replays: Replays::default(),
            copy,
        }
    }

    /// Read the left side of `time`, before anything of this boundary happens.
    /// `closes` tells whether the boundary updates the controls.
    #[inline]
    pub fn before(
        &mut self,
        control: &Control<'a>,
        time: f64,
        control_time: f64,
        closes: bool,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) {
        self.closes = closes;
        self.interval = time - control_time;
        self.held.copy_from_slice(&control.values);
        self.copy.reset_trial(control);
        self.read_sensors(0, &mut sense);
        self.failure = None;
        if !closes {
            let evaluated = self.copy.evaluate(
                time,
                self.interval,
                Evaluation::Sample,
                &[],
                false,
                &[],
                None,
                None,
                sense,
            );
            self.failure = evaluated.err();
        }
    }

    /// Evaluate both sides after everything of the boundary has happened.
    #[inline]
    pub fn after(
        &mut self,
        control: &Control<'a>,
        time: f64,
        mut sense: impl FnMut(usize, RecordQuantity) -> f64,
    ) {
        self.read_sensors(1, &mut sense);
        for (i, block) in self.copy.blocks.iter().enumerate() {
            if self.discrete[i] {
                self.values[0][i] = self.held[i];
                self.values[1][i] = control.values[i];
            }
            if !self.discrete[i] && block.equation.is_time_source() && !block.equation.is_smooth() {
                let jump = block.equation.next_corner(self.previous);
                self.missed[i] |= jump < time && !same_clock_time(jump, time);
            }
        }
        self.previous = time;
        let order = std::mem::take(&mut self.copy.order);
        for &entry in &order {
            if entry >= self.copy.blocks.len() || !self.discrete[entry] {
                self.evaluate_entry(control, entry, time);
            }
        }
        self.copy.order = order;
        // Time zero has only a right side.
        if time == 0.0 {
            let [left, right] = &mut self.values;
            left.copy_from_slice(right);
        }
    }

    /// The indices of the recorded outputs and signal probes, in row order.
    #[inline]
    pub fn outputs(&self) -> impl Iterator<Item = usize> + '_ {
        let probes = self.copy.probes.iter().map(|&(_, driver)| driver);
        self.copy.recorded.iter().copied().chain(probes)
    }

    #[inline]
    pub fn value(&self, side: usize, output: usize) -> f64 {
        self.values[side][output]
    }

    #[inline]
    pub fn support(&self, output: usize) -> SideSupport {
        self.support[output]
    }

    /// A row now holds the marks of the jumps found so far.
    #[inline]
    pub fn stored(&mut self) {
        self.missed.fill(false);
    }

    #[inline]
    fn read_sensors(&mut self, side: usize, sense: &mut dyn FnMut(usize, RecordQuantity) -> f64) {
        for (block, value) in self.copy.blocks.iter().zip(&mut self.values[side]) {
            if let Equation::Sensor(quantity, gain, device) = block.equation {
                *value = sense(device, quantity) * gain;
            }
        }
    }

    /// Evaluate one block, or the members of one feedback loop together. A loop
    /// is kept as a whole, so no mark has to travel around it.
    #[inline]
    fn evaluate_entry(&mut self, control: &Control<'a>, entry: usize, time: f64) {
        let members = self.copy.members(entry);
        let looped = entry >= self.copy.blocks.len();
        let mut support = SideSupport::Evaluated;
        let mut diverges = false;
        let mut jumped = false;
        for &member in &members {
            for &driver in &self.copy.blocks[member].inputs {
                if looped && self.component[driver] == self.component[member] {
                    continue;
                }
                support = support.max(self.support[driver]);
                let [left, right] = self.input(driver);
                jumped |= !same(left, right);
                // The states of a loop move with every input of the loop.
                let used = self.settled(control).values[driver];
                diverges |= looped && self.interval > 0.0 && !same(left, used);
            }
        }
        let unlocated = support == SideSupport::Kept(KeptReason::UnlocatedJump);
        let mut keep = |reason| support = support.max(SideSupport::Kept(reason));
        if members
            .iter()
            .any(|&i| self.jumps[i] || self.tainted[i] || self.missed[i])
        {
            keep(KeptReason::UnlocatedJump);
        }
        let stateful = members.iter().any(|&i| self.copy.blocks[i].is_state());
        if stateful && !self.closes {
            if self.failure.is_some() {
                keep(KeptReason::Failed);
            }
            if members.iter().any(|&i| self.broken[i]) {
                keep(KeptReason::BrokenTrajectory);
            }
            // An observation event has given the state block its new input.
            diverges |= members
                .iter()
                .any(|&i| !same(control.values[i], self.held[i]));
        }
        let mut broken = false;
        for &member in &members {
            let values = if self.copy.blocks[member].is_state() {
                let state = self.state_sides(control, member);
                if !state.reproduced {
                    keep(KeptReason::Unreproduced);
                }
                if state.wrapped {
                    self.missed[member] = true;
                    keep(KeptReason::UnlocatedJump);
                }
                diverges |= state.diverges || state.rejected && jumped;
                broken |= state.rejected || !state.reproduced;
                Ok(state.values)
            } else {
                self.stateless_sides(member, time)
            };
            match values {
                Ok(values) if values.iter().all(|value| value.is_finite()) => {
                    self.values[0][member] = values[0];
                    self.values[1][member] = values[1];
                }
                problem => {
                    keep(KeptReason::Failed);
                    let error = problem.err().unwrap_or_else(|| {
                        let id = self.copy.blocks[member].id;
                        Error::invalid(id, format!("Non-finite side at {time} s"))
                    });
                    self.failure.get_or_insert(error);
                }
            }
        }
        if diverges {
            support = support.max(SideSupport::Pending);
        }
        for &member in &members {
            if stateful {
                self.tainted[member] |= unlocated;
                self.broken[member] = if self.closes {
                    broken
                } else {
                    self.broken[member] || jumped
                };
            }
            if matches!(support, SideSupport::Kept(_)) {
                let equation = &self.copy.blocks[member].equation;
                let recorded = |values: &[f64]| match equation {
                    Equation::SineTheta { .. } => equation.source_value(time),
                    _ => values[member],
                };
                self.values[0][member] = recorded(&self.held);
                self.values[1][member] = recorded(&control.values);
            }
            self.support[member] = support;
        }
    }

    /// The graph with the states and inputs of this time.
    #[inline]
    fn settled<'c>(&'c self, control: &'c Control<'a>) -> &'c Control<'a> {
        if self.closes { control } else { &self.copy }
    }

    #[inline]
    fn input(&self, driver: usize) -> [f64; 2] {
        [self.values[0][driver], self.values[1][driver]]
    }

    #[inline]
    fn stateless_sides(&self, index: usize, time: f64) -> Result<[f64; 2], Error> {
        let block = &self.copy.blocks[index];
        let equation = &block.equation;
        if matches!(equation, Equation::Sensor(..)) {
            return Ok(self.input(index));
        }
        if equation.is_time_source() {
            return Ok([equation.left_value(time), equation.source_value(time)]);
        }
        let side = |values: &[f64]| {
            equation.combinational_value(
                block.id,
                time,
                |pin| values[block.inputs[pin]],
                block.inputs.len(),
            )
        };
        Ok([side(&self.values[0])?, side(&self.values[1])?])
    }

    /// Both sides of a continuous state from one shared state: the accepted one
    /// at a control boundary, and the one advanced with the left inputs at any
    /// other time. Only the direct path of the input differs between the sides.
    #[inline]
    fn state_sides(&mut self, control: &Control<'a>, index: usize) -> StateSides {
        let h = self.interval;
        let input = self.copy.blocks[index].inputs[0];
        let sides = self.input(input);
        let looped = self.component[index].is_some();
        let (before, settled) = if self.closes {
            (&self.copy, control)
        } else {
            (control, &self.copy)
        };
        let used = settled.values[input];
        let accepted = settled.values[index];
        // The previous input of a loop member. Other blocks do not keep it.
        let previous = self.component[index].map(|component| {
            let members = &before.feedback[component];
            let member = members.iter().find(|member| member.index == index);
            member.expect("loop member").previous_input
        });
        let mut result = StateSides {
            values: [accepted; 2],
            diverges: false,
            rejected: false,
            reproduced: true,
            wrapped: false,
        };
        let counted = self.closes && h > 0.0;
        if self.copy.blocks[index].equation.breaks_feedback() && looped {
            // The loop corrected this state with a provisional input.
            self.replays.unverified += u64::from(counted);
            self.replays.idle += u64::from(!self.closes);
            return result;
        }
        match (
            &before.blocks[index].equation,
            &settled.blocks[index].equation,
        ) {
            (
                &Equation::Integrator {
                    state,
                    min,
                    max,
                    wrap,
                    ..
                },
                _,
            ) => {
                let advance = |u: f64| if h > 0.0 { state + u * h } else { state };
                let value = |u| integral_limit(advance(u), min, max, wrap);
                result.reproduced = same(value(used), accepted);
                result.diverges = !same(value(sides[0]), accepted);
                result.wrapped = wrap && !(min..max).contains(&advance(used));
            }
            (
                &Equation::Pi {
                    state,
                    kp,
                    ki,
                    min,
                    max,
                    ..
                },
                &Equation::Pi { state: stored, .. },
            ) => {
                let integral = |u: f64| {
                    state
                        + match previous {
                            _ if h <= 0.0 => 0.0,
                            Some(previous) => (h / 2.0) * (ki * previous + ki * u),
                            None => (ki * u) * h,
                        }
                };
                // The output uses this integral even when a limit rejects it.
                let shared = integral(used);
                let output = |u: f64| (kp * u + shared).clamp(min, max);
                result.values = sides.map(output);
                result.rejected = !same(stored, shared);
                result.reproduced =
                    same(output(used), accepted) && (!result.rejected || same(stored, state));
                result.diverges = !same(integral(sides[0]), shared);
            }
            (Equation::TransferFunction(old), Equation::TransferFunction(space)) => {
                result.values = sides.map(|u| space.output_for(u));
                // The block keeps the input that it was advanced with.
                let used = space.input();
                result.diverges = h > 0.0 && used.is_none_or(|used| !same(used, sides[0]));
                if self.closes {
                    let mut replay = old.clone();
                    result.reproduced = used.is_some_and(|used| {
                        let output = match previous {
                            Some(previous) => replay.feedback(previous, used, h, false),
                            None => replay.advance(used, h),
                        };
                        same(output, accepted)
                            && std::iter::zip(replay.state(), space.state())
                                .all(|(&a, &b)| same(a, b))
                    });
                }
            }
            _ => unreachable!("continuous state"),
        }
        if counted {
            let count = if result.reproduced {
                &mut self.replays.reproduced
            } else {
                &mut self.replays.mismatched
            };
            *count += 1;
        } else if !self.closes {
            self.replays.idle += 1;
        }
        result
    }
}

impl Equation {
    /// A time source without a jump of its own.
    #[inline]
    fn is_smooth(&self) -> bool {
        !matches!(
            self,
            Self::Step { .. } | Self::SineTheta { .. } | Self::Carrier { sawtooth: true, .. }
        )
    }
}

impl Block<'_> {
    #[inline]
    fn is_state(&self) -> bool {
        matches!(
            self.equation,
            Equation::Pi { .. } | Equation::Integrator { .. } | Equation::TransferFunction(_)
        )
    }
}

impl Control<'_> {
    /// The blocks that an entry of the evaluation order stands for.
    #[inline]
    fn members(&self, entry: usize) -> Vec<usize> {
        match entry.checked_sub(self.blocks.len()) {
            None => vec![entry],
            Some(component) => self.feedback[component].iter().map(|m| m.index).collect(),
        }
    }

    /// How a continuous output moves between located events. A block that
    /// branches or divides is safe only if its inputs keep their values there.
    #[inline]
    fn motion(&self, index: usize, looped: bool, steady: &[bool]) -> Motion {
        let block = &self.blocks[index];
        let steady = |pin: usize| steady[block.inputs[pin]];
        let all = (0..block.inputs.len()).all(steady);
        match &block.equation {
            Equation::Constant(_) | Equation::Step { .. } => Motion::Steady,
            Equation::Integrator { wrap: true, .. } if looped => Motion::Jumps,
            Equation::Injection(_) => Motion::Jumps,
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

    /// No circuit is known to give an update that the replay cannot repeat, so
    /// this changes the accepted output or state by one bit after the update.
    #[test]
    fn an_update_that_the_replay_cannot_repeat_keeps_the_recorded_values() {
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
        let sense = |_, _| unreachable!();
        let kept = SideSupport::Kept(KeptReason::Unreproduced);
        let sum = start.output_index("SUM");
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
            let mut control = start.clone();
            let mut sides = Sides::new(&control);
            sides.before(&control, 0.0, 0.0, true, sense);
            sides.after(&control, 0.0, sense);

            sides.before(&control, 0.25, 0.0, true, sense);
            let held = control.values.clone();
            let mut accept = |time| {
                let done = control.run_step(&[], time, 0.25, false, &[], None, None, sense);
                done.unwrap();
                control.clone()
            };
            let accepted = accept(0.25);
            let mut changed = accepted.clone();
            let changes = !id.is_empty();
            if changes {
                let index = changed.output_index(id);
                let value = match &mut changed.blocks[index].equation {
                    _ if output => &mut changed.values[index],
                    Equation::Pi { state, .. } => state,
                    Equation::TransferFunction(TransferState::Low(space)) => &mut space.state[0],
                    _ => unreachable!("a state apart from its output"),
                };
                *value = value.next_up();
            }
            sides.after(&changed, 0.25, sense);
            for name in ["PI", "INT", "TF"] {
                let index = changed.output_index(name);
                let expected = if name == id {
                    kept
                } else {
                    SideSupport::Evaluated
                };
                assert_eq!(sides.support(index), expected, "{name}, {id} {output}");
            }
            if changes {
                // The block and what reads it repeat the recorded values.
                assert_eq!(sides.support(sum), kept);
                for index in [changed.output_index(id), sum] {
                    let read = [0, 1].map(|side| sides.value(side, index));
                    assert_eq!(read, [held[index], changed.values[index]]);
                }
            }
            let count = (sides.replays.reproduced, sides.replays.mismatched);
            assert_eq!(
                count,
                if changes { (2, 1) } else { (3, 0) },
                "{id} {output}"
            );

            // The next update starts from the state that the solver holds.
            sides.before(&accepted, 0.5, 0.25, true, sense);
            sides.after(&accept(0.5), 0.5, sense);
            assert_eq!(sides.support(sum), SideSupport::Evaluated);
            assert_eq!(sides.replays.reproduced, count.0 + 3);
        }
    }
}
