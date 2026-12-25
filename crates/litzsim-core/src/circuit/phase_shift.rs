//! The legs of a phase-shift PWM and the terminals that follow from their count.

use super::Error;
use super::library::{PHASE_SHIFT_GATES, PinKind};
use super::variables::parameter_path;
use serde_json::Value;

pub(crate) const LEGS: &str = "legs";
const DEFAULT_LEGS: usize = 2;
pub(crate) const MAX_LEGS: usize = PHASE_SHIFT_GATES.len() / 2;
/// The phase input of every leg after the first, which is the reference.
/// The second leg keeps the name it had when the block had two legs.
pub(crate) const PHASES: [&str; MAX_LEGS - 1] = ["phase", "phase3", "phase4", "phase5", "phase6"];

/// The leg count of a block. A block without `legs` has two.
pub(crate) fn legs(id: &str, value: Option<&Value>) -> Result<usize, Error> {
    let Some(value) = value else {
        return Ok(DEFAULT_LEGS);
    };
    let count = value.as_f64().filter(|&count| {
        (DEFAULT_LEGS as f64..=MAX_LEGS as f64).contains(&count) && count.fract() == 0.0
    });
    count.map(|count| count as usize).ok_or_else(|| {
        Error::invalid(
            id,
            format!("legs must be an integer from {DEFAULT_LEGS} to {MAX_LEGS}"),
        )
        .at("domain", parameter_path(id, LEGS))
    })
}

pub(crate) fn is_default(value: &Value) -> bool {
    value.as_f64() == Some(DEFAULT_LEGS as f64)
}

/// The command inputs in the order the modulator reads them.
pub(crate) fn inputs(legs: usize) -> impl Iterator<Item = &'static str> + Clone {
    std::iter::once("frequency").chain(PHASES[..legs - 1].iter().copied())
}

/// Whether a terminal of this name is a command input at the largest leg count.
pub(crate) fn is_input(pin: &str) -> bool {
    inputs(MAX_LEGS).any(|input| input == pin)
}

/// The grid row of a gate. The first two legs keep the rows around the center that
/// they had when the block had two legs, and each further leg adds two rows below.
fn gate_row(gate: usize) -> i32 {
    const FIRST: [i32; 4] = [-2, -1, 1, 2];
    FIRST.get(gate).copied().unwrap_or(gate as i32 - 1)
}

/// The lowest gate row, where the body ends.
pub(crate) fn last_row(legs: usize) -> i32 {
    gate_row(2 * legs - 1)
}

/// Every terminal with its grid offset: the commands on the left and the gate pairs
/// on the right. The frequency is beside the reference leg and each phase is on the
/// row of its leg's first gate, so adding or removing a leg moves no other terminal.
pub(crate) fn pins(legs: usize) -> impl Iterator<Item = (&'static str, [i32; 2], PinKind)> + Clone {
    let commands = inputs(legs).enumerate().map(|(leg, pin)| {
        let row = if leg == 0 { -1 } else { gate_row(2 * leg) };
        (pin, [-1, row], PinKind::SignalInput)
    });
    let gates = PHASE_SHIFT_GATES[..2 * legs]
        .iter()
        .enumerate()
        .map(|(gate, &pin)| (pin, [1, gate_row(gate)], PinKind::SignalOutput));
    commands.chain(gates)
}

/// The terminals that a block loses when its legs go from `before` to `after`.
pub(crate) fn removed_pins(before: usize, after: usize) -> impl Iterator<Item = &'static str> {
    let after = after.min(before);
    PHASES[after - 1..before - 1]
        .iter()
        .chain(&PHASE_SHIFT_GATES[2 * after..2 * before])
        .copied()
}
