use super::{
    Block, Control, DIGITAL_PWM_KIND, Document, Error, PHASE_SHIFT_PWM_KIND, SampleTiming, TAU,
    pwm_frequency, same_clock_time,
};
use crate::circuit::AC_INJECTION_KIND;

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

#[derive(Clone, Copy)]
pub(in crate::solver) struct Tone {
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
        }
    }

    pub(super) fn add(self, time: f64, input: f64) -> f64 {
        if time <= self.start {
            input
        } else {
            input + self.peak * (self.omega * (time - self.start)).sin()
        }
    }
}

/// Conservative sampling/switching limit for a sweep, in Hz, before division by two.
pub fn injection_reference_hz(document: &Document, id: &str) -> Result<f64, Error> {
    let flat = document.flatten()?;
    let document = flat.numeric();
    let control = sweep_control(document, id)?;
    reference(document, &control.blocks, control.outputs[id])
}

/// Nominal block and SOC periods after inheritance and ISR scheduling.
/// Include command latches, using the longest period for variable PWM.
pub(crate) fn sweep_sample_periods<'a>(
    document: &'a Document,
    id: &str,
) -> Result<std::collections::BTreeMap<&'a str, f64>, Error> {
    let control = sweep_control(document, id)?;
    reference(document, &control.blocks, control.outputs[id])?;
    let mut periods = std::collections::BTreeMap::new();
    for sampler in &control.samplers {
        periods.insert(control.blocks[sampler.index].id, sampler.clock.period());
    }
    for block in &control.blocks {
        if let Some(clock) = &block.clock {
            periods.insert(block.id, clock.period());
        } else if matches!(block.equation, super::Equation::DutyPwm { .. }) {
            periods.insert(block.id, 1. / pwm_frequency(document, block.id)?);
        } else if matches!(block.equation, super::Equation::PhaseShiftPwm { .. }) {
            let params = &document.circuit().parts[block.id].parameters;
            periods.insert(block.id, 1. / params["minFrequency_Hz"].as_f64().unwrap());
        }
    }
    Ok(periods)
}

fn sweep_control<'a>(document: &'a Document, id: &str) -> Result<Control<'a>, Error> {
    require_block(document, id)?;
    let connections = document.circuit().connections();
    let probes = super::super::signal_probes(document, &connections);
    Ok(Control::compile(document, &connections, &probes)?.expect("injection is a control block"))
}

pub(in crate::solver) fn require_block(document: &Document, id: &str) -> Result<(), Error> {
    if document
        .circuit()
        .parts
        .get(id)
        .is_some_and(|p| p.kind == AC_INJECTION_KIND)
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
    let mut consumers = vec![Vec::new(); blocks.len()];
    for (i, block) in blocks.iter().enumerate() {
        for &input in &block.inputs {
            consumers[input].push(i);
        }
    }
    // Follow the injected signal, then the inputs that set the clocks on
    // that path (e.g. the carrier on the other comparator pin). Never fan
    // back out from a shared reference into independent control loops.
    let mut path = vec![false; blocks.len()];
    let mut pending = vec![target];
    while let Some(i) = pending.pop() {
        if !std::mem::replace(&mut path[i], true) {
            pending.extend(&consumers[i]);
        }
    }
    pending.extend((0..blocks.len()).filter(|&i| path[i]));
    while let Some(i) = pending.pop() {
        for &input in &blocks[i].inputs {
            if !std::mem::replace(&mut path[input], true) {
                pending.push(input);
            }
        }
    }

    let mut rates = Vec::new();
    let mut variable = None;
    for (i, block) in blocks.iter().enumerate().filter(|(i, _)| path[*i]) {
        let part = &parts[block.id];
        let timing = part.sample_timing(block.id)?;
        if part.kind == DIGITAL_PWM_KIND || matches!(timing, Some(SampleTiming::PwmIsr { .. })) {
            // Only a sampler separates the external signal from the ISR.
            let mut seen = vec![false; blocks.len()];
            pending.push(i);
            while let Some(j) = pending.pop() {
                if j == target {
                    return Err(unsupported("cannot inject directly inside a PWM ISR"));
                }
                if !std::mem::replace(&mut seen[j], true) && parts[blocks[j].id].kind != "sampler" {
                    pending.extend(&blocks[j].inputs);
                }
            }
        }
        match part.kind.as_str() {
            "pwm" | "dutyPwm" | DIGITAL_PWM_KIND | "carrier" => {
                rates.push(pwm_frequency(document, block.id)?)
            }
            PHASE_SHIFT_PWM_KIND => {
                let params = &part.parameters;
                let lower = params["minFrequency_Hz"].as_f64().unwrap();
                if params["maxFrequency_Hz"].as_f64() == Some(lower) {
                    rates.push(lower);
                } else if variable.replace(lower).is_some() {
                    return Err(unsupported("multiple variable PWM clocks"));
                }
            }
            _ => {}
        }
        match timing {
            Some(SampleTiming::Fixed { frequency_hz, .. }) => rates.push(frequency_hz),
            Some(
                SampleTiming::Pwm { pwm, .. }
                | SampleTiming::OnCenter { pwm }
                | SampleTiming::OffCenter { pwm }
                | SampleTiming::PwmSoc { pwm }
                | SampleTiming::PwmIsr { pwm },
            ) => rates.push(pwm_frequency(document, &pwm)?),
            None => {}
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
