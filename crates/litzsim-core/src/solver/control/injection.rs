use super::{Block, Control, Document, Error, SampleTiming, TAU, same_clock_time};
use crate::circuit::{
    Connections, PartKind, signal_path,
    timing::{Rate, switching_rate},
};

/// A single run's perturbation. Use the expanded instance path for a nested block.
#[derive(Clone, Copy, Debug)]
pub struct AcInjection<'a> {
    pub block_id: &'a str,
    pub frequency_hz: f64,
    pub peak: f64,
    pub start_s: f64,
}

impl AcInjection<'_> {
    pub(super) fn validate(self, reference_hz: f64) -> Result<(), Error> {
        if !self.peak.is_finite()
            || self.peak <= 0.0
            || !self.start_s.is_finite()
            || self.start_s < 0.0
        {
            return Err(problem(
                self.block_id,
                "invalidInjection",
                "expected a finite positive peak and a finite nonnegative start time",
            ));
        }
        if !self.frequency_hz.is_finite()
            || self.frequency_hz <= 0.0
            || self.frequency_hz >= reference_hz / 2.0
        {
            return Err(problem(
                self.block_id,
                "frequencyOutOfRange",
                format!("expected 0 < frequency < {} Hz", reference_hz / 2.0),
            ));
        }
        Ok(())
    }
}

pub(in crate::solver) fn problem(
    id: &str,
    code: &'static str,
    message: impl std::fmt::Display,
) -> Error {
    let mut error = Error::invalid(id, format!("{id}: {message}"));
    error.code = code;
    error
}

#[derive(Clone)]
pub(in crate::solver) struct Tone {
    spectrum: Box<[(f64, f64, f64)]>,
    omega: f64,
    peak: f64,
    start: f64,
}

impl Tone {
    pub(super) fn new(request: AcInjection<'_>) -> Self {
        Self {
            omega: TAU * request.frequency_hz,
            peak: request.peak,
            start: request.start_s,
            spectrum: Box::default(),
        }
    }

    // Do not duplicate the spectrum loop in each instantiation of the
    // control evaluator, including ordinary runs without an injection.
    #[inline(never)]
    pub(super) fn add(&self, time: f64, input: f64) -> f64 {
        if time <= self.start {
            input
        } else if !self.spectrum.is_empty() {
            let t = time - self.start;
            input
                + self.peak
                    * self
                        .spectrum
                        .iter()
                        .map(|(omega, phase, weight)| weight * (omega * t + phase).sin())
                        .sum::<f64>()
        } else {
            input + self.peak * (self.omega * (time - self.start)).sin()
        }
    }
}

impl Control<'_> {
    pub(in crate::solver) fn excite(
        &mut self,
        id: &str,
        start: f64,
        scale: f64,
        hz: &[f64],
        peaks: &[f64],
    ) {
        let index = self.output_index(id);
        let super::Equation::Injection(tone) = &mut self.blocks[index].equation else {
            unreachable!("compiled injection")
        };
        tone.start = start;
        tone.peak = scale * peaks[0];
        tone.spectrum = hz
            .iter()
            .enumerate()
            .map(|(k, f)| {
                (
                    TAU * f,
                    TAU * 0.5 * (k * k) as f64 / hz.len() as f64,
                    peaks[k] / peaks[0],
                )
            })
            .collect();
    }
}

/// Conservative sampling/switching limit for a sweep, in Hz, before division by two.
pub fn injection_reference_hz(document: &Document, id: &str) -> Result<f64, Error> {
    let flat = document.flatten()?;
    let document = flat.numeric();
    Ok(sweep_control(document, None, id)?.reference_hz)
}

/// Only stateless paths with exactly one binary source. Resolve inputs
/// from the same expanded, ordered graph that evaluates the circuit.
pub(crate) fn load_levels(document: &Document) -> Result<Vec<(&str, &str, [f64; 2])>, Error> {
    use super::Equation;
    fn levels<'a>(
        blocks: &[Block<'a>],
        i: usize,
        seen: &mut [bool],
    ) -> Option<(Option<&'a str>, [f64; 2])> {
        let b = &blocks[i];
        match &b.equation {
            Equation::Pwm => return Some((Some(b.id), [0., 1.])),
            Equation::Constant(v) => return Some((None, [*v; 2])),
            Equation::Sum(_) | Equation::Product(_) | Equation::Gain(_) => (),
            Equation::MathFunction(e)
                if b.inputs.len() == 1 && e.motion(|_| true) == crate::circuit::Motion::Steady =>
            {
                ()
            }
            _ => return None,
        }
        if b.clock.is_some() || std::mem::replace(&mut seen[i], true) {
            return None;
        }
        let mut source = None;
        let mut inputs = Vec::new();
        for &j in &b.inputs {
            let (driver, value) = levels(blocks, j, seen)?;
            if let Some(id) = driver
                && source.replace(id).is_some()
            {
                return None;
            }
            inputs.push(value);
        }
        let eval = |k: usize| {
            b.equation
                .combinational_value(b.id, 0., |j| inputs[j][k], inputs.len())
                .ok()
        };
        Some((source, [eval(0)?, eval(1)?]))
    }
    let nets = document.circuit().connections();
    let Some(graph) = Control::compile(document, &nets, &nets.signal_probes())? else {
        return Ok(vec![]);
    };
    let mut out = vec![];
    for (&id, &(pin, index)) in &graph.power_inputs {
        if pin == "r"
            && let Some((Some(driver), v)) =
                levels(&graph.blocks, index, &mut vec![false; graph.blocks.len()])
            && v[0] != v[1]
            && v.iter().all(|x| x.is_finite() && *x > 0.)
        {
            out.push((id, driver, v));
        }
    }
    Ok(out)
}

/// One validated injection. Only tuning needs the nominal block and SOC periods.
pub(crate) struct SweepControl<'a> {
    document: &'a Document,
    control: Control<'a>,
    pub reference_hz: f64,
}

impl<'a> SweepControl<'a> {
    // Only follow consumers of the injection. Other inputs to the
    // same network (e.g. an independent oscillator) are not modulated.
    pub(crate) fn modulator(&self, id: &str) -> Option<String> {
        let blocks = &self.control.blocks;
        if !blocks
            .iter()
            .any(|b| matches!(b.equation, super::Equation::PhaseShiftPwm { .. }))
        {
            return None;
        }
        let mut reached = vec![false; blocks.len()];
        reached[self.control.outputs[id]] = true;
        loop {
            let mut changed = false;
            for (i, b) in blocks.iter().enumerate() {
                if reached[i] {
                    continue;
                }
                if let Some(j) = b.inputs.iter().position(|&k| reached[k]) {
                    if matches!(b.equation, super::Equation::PhaseShiftPwm { .. }) {
                        let input = crate::circuit::phase_shift::inputs(b.inputs.len()).nth(j)?;
                        return Some(format!("{}.{input}", b.id));
                    }
                    reached[i] = true;
                    changed = true;
                }
            }
            if !changed {
                return None;
            }
        }
    }

    pub(crate) fn periods(&self) -> Result<std::collections::BTreeMap<&'a str, f64>, Error> {
        let control = &self.control;
        let document = self.document;
        let mut periods = std::collections::BTreeMap::new();
        for sampler in &control.samplers {
            periods.insert(control.blocks[sampler.index].id, sampler.clock.period());
        }
        for block in &control.blocks {
            if let Some(clock) = &block.clock {
                periods.insert(block.id, clock.period());
            } else if matches!(
                block.equation,
                super::Equation::DutyPwm { .. } | super::Equation::PhaseShiftPwm { .. }
            ) {
                let rate = switching_rate(block.id, &document.circuit().parts[block.id])?
                    .expect("PWM clock");
                periods.insert(block.id, rate.longest_period());
            }
        }
        Ok(periods)
    }
}

pub(crate) fn sweep_control<'a>(
    document: &'a Document,
    connections: Option<&Connections<'a>>,
    id: &str,
) -> Result<SweepControl<'a>, Error> {
    require_block(document, id)?;
    let nets;
    let connections = match connections {
        Some(c) => c,
        None => {
            nets = document.circuit().connections();
            &nets
        }
    };
    let probes = connections.signal_probes();
    let control =
        Control::compile(document, connections, &probes)?.expect("injection is a control block");
    let reference_hz = reference(document, &control.blocks, control.outputs[id])?;
    Ok(SweepControl {
        document,
        control,
        reference_hz,
    })
}

pub(in crate::solver) fn require_block(document: &Document, id: &str) -> Result<(), Error> {
    if document
        .circuit()
        .parts
        .get(id)
        .is_some_and(|p| p.kind() == PartKind::AcInjection)
    {
        Ok(())
    } else {
        Err(problem(
            id,
            "invalidInjection",
            "expected an active acInjection block",
        ))
    }
}

pub(super) fn reference(
    document: &Document,
    blocks: &[Block<'_>],
    target: usize,
) -> Result<f64, Error> {
    let id = blocks[target].id;
    let unsupported = |reason| problem(id, "unsupportedClock", reason);
    let parts = &document.circuit().parts;
    // Injection validation also runs before inheritance. Follow the sources
    // and their explicit clocks without requiring a compiled period table.
    let path = signal_path(target, blocks, |block| &block.inputs);
    let mut rates = Vec::new();
    let mut variable = None;
    for (i, block) in blocks.iter().enumerate().filter(|(i, _)| path[*i]) {
        let part = &parts[block.id];
        let timing = part.sample_timing(block.id)?;
        if part.kind() == PartKind::DigitalPwm
            || matches!(timing, Some(SampleTiming::PwmIsr { .. }))
        {
            // Only a sampler separates the external signal from the ISR.
            let mut seen = vec![false; blocks.len()];
            let mut pending = vec![i];
            while let Some(j) = pending.pop() {
                if j == target {
                    return Err(unsupported("cannot inject directly inside a PWM ISR"));
                }
                if !std::mem::replace(&mut seen[j], true)
                    && parts[blocks[j].id].kind() != PartKind::Sampler
                {
                    pending.extend(&blocks[j].inputs);
                }
            }
        }
        match switching_rate(block.id, part)? {
            Some(Rate::Fixed(hz)) => rates.push(hz),
            Some(Rate::Variable { min_hz }) => {
                if variable.replace(min_hz).is_some() {
                    return Err(unsupported("multiple variable PWM clocks"));
                }
            }
            None => {}
        }
        if let Some(timing) = timing {
            rates.push(timing.frequency(document)?);
        }
    }
    if let Some(hz) = variable {
        return if rates.is_empty() {
            Ok(hz)
        } else {
            Err(unsupported("independent fixed and variable clocks"))
        };
    }
    let slowest =
        rates.iter().copied().reduce(f64::min).ok_or_else(|| {
            unsupported("no sample, update or switching clock on the signal path")
        })?;
    if rates
        .iter()
        .any(|hz| !same_clock_time(*hz, (hz / slowest).round() * slowest))
    {
        return Err(unsupported("asynchronous clocks on the signal path"));
    }
    Ok(slowest)
}

#[test]
fn ac_injection_transform_pins_and_compiled_slots_stay_distinct() {
    use serde_json::json;
    let mut v: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../examples/digital-pwm-buck.litzsim"
    ))
    .unwrap();
    for id in ["A", "B", "T"] {
        v["parts"][id] = json!({"type":"constant","parameters":{"value":1}});
    }
    v["parts"]["P"] = json!({"type":"alphaBetaToDq","parameters":{}});
    v["parts"]["D"] = json!({"type":"gain","parameters":{"gain":1}});
    v["parts"]["Q"] = json!({"type":"gain","parameters":{"gain":1}});
    v["nets"]["alpha"] = json!(["A.out", "P.alpha"]);
    v["nets"]["beta"] = json!(["B.out", "P.beta"]);
    v["nets"]["angle"] = json!(["T.out", "P.theta"]);
    v["nets"]["direct"] = json!(["P.d", "D.in"]);
    v["nets"]["quadrature"] = json!(["P.q", "Q.in"]);
    let source = Document::from_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
    let numeric = source.numeric();
    let inspect = numeric.inspect();
    let pins: Vec<_> = inspect
        .signal_flow()
        .into_iter()
        .filter(|f| f.from.starts_with("P."))
        .map(|f| (f.from, f.to))
        .collect();
    assert_eq!(pins, [("P.d", vec!["D.in"]), ("P.q", vec!["Q.in"])]);
    let nets = numeric.circuit().connections();
    let control = Control::compile(numeric, &nets, &Default::default())
        .unwrap()
        .unwrap();
    let inputs = |id, name| {
        let b = control
            .blocks
            .iter()
            .find(|b| b.id == id && b.name == name)
            .unwrap();
        b.inputs
            .iter()
            .map(|&i| (control.blocks[i].id, control.blocks[i].name))
            .collect::<Vec<_>>()
    };
    for name in ["d", "q"] {
        assert_eq!(
            inputs("P", name),
            [("A", "out"), ("B", "out"), ("T", "out")]
        );
    }
    assert_eq!(inputs("D", "out"), [("P", "d")]);
    assert_eq!(inputs("Q", "out"), [("P", "q")]);
    assert_eq!(inputs("DPWM1", "shadow"), [("PI_V", "out")]);
    for gate in ["gateA", "gateB"] {
        assert!(inputs("DPWM1", gate).is_empty());
    }
}
