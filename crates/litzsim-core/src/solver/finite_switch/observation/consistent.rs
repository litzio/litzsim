//! Parallel right limit (#1116). All matrices, mode changes and solutions
//! belong to this copy. No trial step, clock advance or history update.
use super::*;

mod equations;
use equations::System;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Failure {
    ForcedVoltageJump,
    ForcedCurrentJump,
    VoltageConflict,
    CurrentConflict,
    CirculatingCurrent,
    FloatingVoltage,
    UnsupportedCommand,
    UncertainRank,
    Singular,
    NonFinite,
    Residual,
    ModeCycle,
}

#[derive(Debug)]
pub(super) struct Solution {
    pub x: Vec<f64>,
    // A tangent in this mode. Free loop-current and cut-voltage
    // derivatives use the homogeneous completion, not a second derivative.
    pub slope: Vec<f64>,
    pub equations: System,
    pub modes: Vec<(bool, bool)>,
    pub kcl: f64,
    pub kvl: f64,
    pub differentiated: f64,
    pub ratio: f64,
    pub loops: usize,
    pub cuts: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Command {
    pub value: f64,
    pub slope: f64,
}

pub(super) fn commands(
    devices: &[Device],
    time: f64,
    control: Option<&Control>,
) -> Result<Vec<(usize, Command)>, Failure> {
    let mut commands = vec![];
    let mut values = vec![];
    for d in devices {
        let command = match d.kind {
            Kind::SignalSource {
                input, gain, ramp, ..
            } => {
                let c = control.ok_or(Failure::UnsupportedCommand)?;
                if values.is_empty() {
                    c.source_values(time, true, c.values(), &mut values)
                        .map_err(|_| Failure::UnsupportedCommand)?;
                }
                let slope = c
                    .source_slope(time, input, &values)
                    .ok_or(Failure::UnsupportedCommand)?;
                let correction = if ramp.remaining != 0.
                    && time < ramp.end
                    && !same_clock_time(time, ramp.end)
                {
                    ramp.remaining / (ramp.end - ramp.start)
                } else {
                    0.
                };
                Command {
                    value: gain * values[input] - ramp.at(time),
                    slope: gain * slope + correction,
                }
            }
            Kind::Dc(value) => Command { value, slope: 0. },
            Kind::Sine(a, f, b) => {
                let w = std::f64::consts::TAU * f;
                let (s, c) = (w * time).sin_cos();
                Command {
                    value: sine_voltage(a, f, b, time),
                    slope: w * (a * c - b * s),
                }
            }
            _ => continue,
        };
        if !command.value.is_finite() || !command.slope.is_finite() {
            return Err(Failure::NonFinite);
        }
        commands.push((d.branch(), command));
    }
    Ok(commands)
}

pub(super) fn solve(
    devices: &[Device],
    size: usize,
    gauges: &[usize],
    commands: &[(usize, Command)],
) -> Result<Solution, Failure> {
    let mut copy = devices.to_vec();
    let mut seen = vec![];
    for _ in 0..=4 * copy
        .iter()
        .filter(|d| passive_junction(d).is_some())
        .count()
    {
        let mode = modes(&copy);
        if seen.contains(&mode) {
            return Err(Failure::ModeCycle);
        }
        seen.push(mode.clone());
        let system = System::new(&copy, size, gauges, commands)?;
        let solution = system.solve(mode)?;
        solution
            .equations
            .check_slope(&solution.x, &solution.slope)?;
        let mut changed = false;
        for d in &mut copy {
            let Some((sign, _)) = passive_junction(d) else {
                continue;
            };
            let m = margin(d, &solution.x).unwrap();
            // At the threshold use the outgoing derivative in this mode.
            let rate = if d.conducting {
                sign * solution.slope[d.branch()]
            } else {
                -sign * d.voltage(&solution.slope)
            };
            // Even a positive 31 fA is still conduction. Applying the
            // derivative before zero can make the off mode immediately
            // forward biased (buck-s-variables).
            if m < 0. || (m == 0. && rate < 0.) {
                d.conducting ^= true;
                changed = true;
            }
        }
        if !changed {
            return Ok(solution);
        }
    }
    Err(Failure::ModeCycle)
}
