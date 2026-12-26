//! Convert only a fully traced, diode-rectified buck. Never publish an unchecked copy.
use super::{Connections, Document, Error, SampleTiming, timing};
use serde_json::Value;
use std::collections::BTreeSet;

mod rewrite;

const STEPS_PER_PERIOD: f64 = 5.;

pub(crate) fn build(source: &Document) -> Result<(Document, Buck<'_>), Error> {
    let numeric = source.numeric();
    let mut trace = Trace {
        doc: numeric,
        nets: numeric.0.connections(),
        used: BTreeSet::new(),
    };
    let buck = trace.check()?;
    let document = rewrite::replace(source, &trace.nets, &buck)?;
    Ok((document, buck))
}

pub(crate) struct Buck<'a> {
    dc: &'a str,
    q: &'a str,
    diode: &'a str,
    pub(crate) l: &'a str,
    pub(crate) c: &'a str,
    pwm: &'a str,
    pub(crate) period: f64,
}

impl Buck<'_> {
    pub(crate) fn probe(&self, doc: &Document) -> Document {
        let mut probe = doc.numeric().clone();
        probe.0.simulation.output_step_s = None;
        probe.0.simulation.output_start_s = None;
        probe.0.parts.get_mut(self.c).unwrap().record.voltage = true;
        probe.0.parts.get_mut(self.l).unwrap().record.current = true;
        probe
    }
}

fn topology(id: &str) -> Error {
    Error::invalid(
        id,
        "Expected one DC source, high-side NMOS, diode, series L and parallel C and load.",
    )
    .with_reason("unsupportedBuck")
}

fn control(id: &str) -> Error {
    Error::invalid(
        id,
        "Expected fixed PWM or slow PI feedback driving dutyPwm at the period boundary.",
    )
    .with_reason("unsupportedBuckControl")
}

struct Trace<'a> {
    doc: &'a Document,
    nets: Connections<'a>,
    used: BTreeSet<&'a str>,
}

impl<'a> Trace<'a> {
    fn find(&self, kind: &str) -> Option<&'a str> {
        self.doc
            .0
            .parts
            .iter()
            .find(|(_, p)| p.kind.as_str() == kind)
            .map(|(id, _)| id.as_str())
    }

    fn take(&mut self, kind: &str, target: &str) -> Result<&'a str, Error> {
        let id = self.find(kind).ok_or_else(|| topology(target))?;
        self.used.insert(id);
        Ok(id)
    }

    fn net(&self, id: &str, pin: &str) -> Result<&'a str, Error> {
        self.nets
            .net_of(&format!("{id}.{pin}"))
            .ok_or_else(|| topology(id))
    }

    fn pair(&self, id: &str, p: &str, n: &str) -> Result<(), Error> {
        if self.net(id, "p")? != p || self.net(id, "n")? != n {
            return Err(topology(id));
        }
        Ok(())
    }

    // Trace a dedicated two-terminal signal edge, including through label pairs.
    fn driver(&mut self, id: &str, pin: &str, kinds: &[&str]) -> Result<&'a str, Error> {
        let net = self.net(id, pin).map_err(|_| control(id))?;
        let pins = &self.nets.nets[net].terminals;
        let from = pins
            .iter()
            .find_map(|s| s.strip_suffix(".out"))
            .ok_or_else(|| control(id))?;
        if pins.len() != 2
            || !kinds.contains(&self.doc.0.parts[from].kind.as_str())
            || !self.used.insert(from)
        {
            return Err(control(from));
        }
        Ok(from)
    }

    fn check(&mut self) -> Result<Buck<'a>, Error> {
        let parts = &self.doc.0.parts;
        if let Some(id) = self.find("digitalPwm") {
            return Err(
                Error::invalid(id, "Digital PWM and dead time are not supported.")
                    .with_reason("digitalBuckPwm"),
            );
        }
        let q = self.take(
            "nmos",
            parts.keys().next().map_or("circuit", String::as_str),
        )?;
        for (id, p) in parts {
            if p.state.is_some() {
                return Err(topology(id));
            }
            if p.kind.as_str() == "nmos" && id != q {
                return Err(Error::invalid(
                    id,
                    "Synchronous or multiple switches are not supported.",
                )
                .with_reason("multipleBuckSwitches"));
            }
            if matches!(p.kind.as_str(), "nmos" | "diode")
                && p.parameters.values().any(|v| v.as_f64() != Some(0.))
            {
                return Err(
                    Error::invalid(id, "Explicit switch losses would be discarded.")
                        .with_reason("buckLoss"),
                );
            }
        }
        let dc = self.take("dc", q)?;
        let resistance = parts[dc]
            .parameters
            .get("internalResistance_ohm")
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        if resistance != 0. {
            return Err(Error::invalid(
                dc,
                "Averaging requires a DC source with zero internal resistance.",
            )
            .with_reason("buckInputResistance"));
        }
        let diode = self.take("diode", q)?;
        let l = self.take("inductor", q)?;
        let c = self.take("capacitor", q)?;
        let ground = self.take("ground", dc)?;
        let input = self.net(dc, "p")?;
        let ret = self.net(dc, "n")?;
        let sw = self.net(q, "s")?;
        let out = self.net(c, "p")?;
        if BTreeSet::from([input, ret, sw, out]).len() != 4
            || self.net(q, "d")? != input
            || self.net(diode, "a")? != ret
            || self.net(diode, "k")? != sw
            || self.net(l, "p")? != sw
            || self.nets.nets[sw].terminals.len() != 3
            || self.net(c, "n")? != ret
            || self.net(ground, "ref")? != ret
            || parts[dc].parameters["voltage_V"]
                .as_f64()
                .unwrap_or_default()
                <= 0.
        {
            return Err(topology(q));
        }
        let current = self.find("currentSensor");
        if let Some(cs) = current {
            let middle = self.net(l, "n")?;
            if [input, ret, sw, out].contains(&middle)
                || self.nets.nets[middle].terminals.len() != 2
            {
                return Err(topology(cs));
            }
            self.pair(cs, middle, out)?;
        } else if self.net(l, "n")? != out {
            return Err(topology(l));
        }
        let pwm = self.driver(q, "g", &["pwm", "dutyPwm"])?;
        let freq = parts[pwm].parameters["frequency_Hz"]
            .as_f64()
            .ok_or_else(|| control(pwm))?;
        let period = 1. / freq;
        if !period.is_finite()
            || self.doc.0.simulation.time_step()? > period / STEPS_PER_PERIOD
            || self.doc.0.simulation.stop_time_s < period
        {
            return Err(Error::invalid(
                pwm,
                "Need a full PWM period and at least five steps per period.",
            )
            .with_reason("buckResolution"));
        }
        let clock = Clock { pwm, freq };
        let load = if self.find("variableResistor").is_some() {
            let r = self.take("variableResistor", c)?;
            let step = self.driver(r, "r", &["step", "constant"])?;
            if let Some(t) = parts[step].sample_timing(step)? {
                if parts[pwm].kind.as_str() == "pwm" && matches!(t, SampleTiming::Pwm { .. }) {
                    return Err(control(step));
                }
                clock.require_start(step, &t)?
            }
            r
        } else {
            self.take("resistor", c)?
        };
        self.pair(load, out, ret)?;
        if parts[pwm].kind.as_str() == "dutyPwm" {
            let pi = self.driver(pwm, "duty", &["pi"])?;
            self.feedback(pi, current, &clock, out, ret)?;
        } else if parts[pwm]
            .parameters
            .keys()
            .any(|s| !matches!(s.as_str(), "frequency_Hz" | "duty"))
        {
            return Err(control(pwm));
        }
        for (id, p) in parts {
            match p.kind.as_str() {
                "label" => (),
                "voltmeter" => self.pair(id, out, ret)?,
                _ if self.used.contains(id.as_str()) => (),
                _ => return Err(topology(id)),
            }
        }
        Ok(Buck {
            dc,
            q,
            diode,
            l,
            c,
            pwm,
            period,
        })
    }

    fn feedback(
        &mut self,
        pi: &'a str,
        current: Option<&str>,
        clock: &Clock,
        out: &str,
        ret: &str,
    ) -> Result<(), Error> {
        let parts = &self.doc.0.parts;
        // The required feedback sampler propagates through the sum to the PI
        // unless an explicit PI clock overrides it.
        match timing::sample_update(self.doc, &self.nets, pi)? {
            Some(timing::Update::Sampled { clock: t, .. }) => clock.require_start(pi, &t)?,
            _ => return Err(control(pi)),
        };
        let sum = self.driver(pi, "in", &["sum"])?;
        if parts[sum].parameters["inputs"]
            .as_str()
            .unwrap_or("")
            .replace('|', "")
            != "+-"
        {
            return Err(control(sum));
        }
        let sample = self.driver(sum, "in2", &["sampler"])?;
        let t = parts[sample]
            .sample_timing(sample)?
            .ok_or_else(|| control(sample))?;
        if let Some(cs) = current {
            if !matches!(t,SampleTiming::OnCenter{pwm} if pwm==clock.pwm) {
                return Err(
                    Error::invalid(sample, "Sample inductor current at onCenter.")
                        .with_reason("buckCurrentSample"),
                );
            }
            if self.driver(sample, "in", &["currentSensor"])? != cs {
                return Err(control(cs));
            }
            self.check_speed(pi, cs, clock)?;
        } else {
            clock.require_start(sample, &t)?;
            let vs = self.driver(sample, "in", &["voltageSensor"])?;
            self.pair(vs, out, ret)?;
            self.check_speed(pi, vs, clock)?;
        }
        let reference = self.driver(sum, "in1", &["constant", "ramp", "step", "limiter", "pi"])?;
        match parts[reference].kind.as_str() {
            "limiter" | "pi" if current.is_some() => {
                let outer = if parts[reference].kind.as_str() == "pi" {
                    reference
                } else {
                    self.driver(reference, "in", &["pi"])?
                };
                self.feedback(outer, None, clock, out, ret)?;
            }
            "limiter" | "pi" => return Err(control(reference)),
            _ => {
                if let Some(t) = parts[reference].sample_timing(reference)? {
                    clock.require_start(reference, &t)?
                }
            }
        }
        Ok(())
    }

    // Reject loops that still have unity gain at Nyquist under the high-frequency
    // plant approximation. This is a screen, not a closed-loop stability proof.
    fn check_speed(&self, pi: &str, sensor: &str, clock: &Clock) -> Result<(), Error> {
        let parts = &self.doc.0.parts;
        let number = |kind: &str, key: &str| {
            self.find(kind)
                .and_then(|id| parts[id].parameters.get(key))
                .and_then(Value::as_f64)
                .ok_or_else(|| control(pi))
        };
        let omega = std::f64::consts::PI * clock.freq;
        let vl = number("dc", "voltage_V")? / (omega * number("inductor", "inductance_H")?);
        let zc = 1. / (omega * number("capacitor", "capacitance_F")?);
        let plant = if parts[sensor].kind.as_str() == "currentSensor" {
            vl
        } else if self.find("currentSensor").is_some() {
            zc
        } else {
            vl * zc
        };
        let gain = parts[sensor]
            .parameters
            .get("gain")
            .and_then(Value::as_f64)
            .unwrap_or(1.);
        let p = &parts[pi].parameters;
        let kp = p.get("kp").and_then(Value::as_f64).unwrap_or_default();
        let ki = p.get("ki").and_then(Value::as_f64).unwrap_or_default();
        let loop_gain = gain * plant * kp.hypot(ki / omega);
        if gain <= 0. || kp < 0. || ki < 0. || !loop_gain.is_finite() || loop_gain >= 1. {
            return Err(control(pi));
        }
        Ok(())
    }
}

struct Clock<'a> {
    pwm: &'a str,
    freq: f64,
}
impl Clock<'_> {
    fn require_start(&self, id: &str, t: &SampleTiming) -> Result<(), Error> {
        match t {
            SampleTiming::Pwm { pwm, position: 0. } if pwm == self.pwm => Ok(()),
            SampleTiming::Fixed {
                frequency_hz,
                phase_deg: 0.,
            } if *frequency_hz == self.freq => Ok(()),
            _ => Err(control(id)),
        }
    }
}
