//! Resolve on a private copy, using expanded names for both drawing and execution.
//! A check may compile clocks, but never integrates the model.
mod paths;
mod signals;

pub use paths::SignalPath;

use super::{
    AnalysisView, Document, Error, Network, number, reaches, refusal, tuning,
    tuning_copy::{InnerLoop, OperatingPoint, Role, pi_clock},
};
use crate::circuit::{PartKind, phase_shift::PHASES};
use crate::{solver, waves::Channel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub block_id: Option<String>,
    pub pin: Option<String>,
    pub net: Option<String>,
    /// Output for the whole net or input for a single branch.
    pub inject_at: Option<String>,
    pub output: Option<String>,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Site {
    pub from: String,
    pub to: Vec<String>,
    pub reused: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub block_id: Option<String>,
    pub role: Option<Role>,
    pub injection: String,
    pub site: Site,
    /// Keys are selectable terminals in the original, including instance paths.
    pub sites: BTreeMap<String, Site>,
    pub held_command: Option<Site>,
    pub held_channel: Option<String>,
    #[serde(rename = "recommendedMax_Hz")]
    pub recommended_max_hz: f64,
    pub signals: BTreeMap<String, Signal>,
    // The command terminal is on the error sum, but the inner PI owns the clock.
    #[serde(skip)]
    pub(crate) modulator: Option<String>,
    #[serde(skip)]
    pub(crate) inner_pi: Option<String>,
    /// Power-stage feedback joins the PI output here, preventing a plant/controller split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback_merge: Option<String>,
    pub responses: Vec<Response>,
    /// Drawing only. Keys match the suggested response kinds.
    pub paths: BTreeMap<&'static str, SignalPath>,
    pub default_response: &'static str,
    pub selected: Response,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Signal {
    pub pin: String,
    pub return_pin: Option<String>,
    pub kind: &'static str,
    pub unit: &'static str,
    pub recorded: bool,
    /// Set when the continuous sum must be sampled at the consumer's read time.
    pub sample_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub kind: &'static str,
    pub output: String,
    pub reference: String,
    pub sign: i8,
    pub loop_gain: bool,
}

impl Response {
    fn new(kind: &'static str, output: &str, reference: &str) -> Self {
        let loop_gain = kind == "loopGain";
        Self {
            kind,
            output: output.into(),
            reference: reference.into(),
            sign: if loop_gain { -1 } else { 1 },
            loop_gain,
        }
    }
}

#[derive(Debug)]
pub struct Prepared {
    pub reference_hz: f64,
    pub selection: Selection,
    pub operating_point: Option<OperatingPoint>,
    pub sweep: Document,
}

fn part(pin: &str) -> &str {
    pin.rsplit_once('.').unwrap().0
}
fn out(id: &str) -> String {
    Channel::part_name(id, "out")
}

fn sites(path: &Network<'_>) -> BTreeMap<String, Site> {
    let mut sites = BTreeMap::new();
    let parts = &path.numeric.0.parts;
    for (from, flow) in path.nets.driven_signals(path.numeric.circuit()) {
        // Probes observe their original net. Only driven inputs define the cut.
        if flow.inputs.is_empty() {
            continue;
        }
        let source = part(from);
        let site = |to: &[&str]| {
            let mut site = Site {
                from: from.into(),
                to: to.iter().map(|s| s.to_string()).collect(),
                reused: None,
            };
            // A single branch can reuse an upstream injection only if it is the whole cut.
            if parts[source].kind() == PartKind::AcInjection && to == flow.inputs {
                if let Some(input) = path.nets.driver(&format!("{source}.in")) {
                    site.from = input.into();
                    site.reused = Some(source.into());
                }
            } else if let [pin] = to {
                let id = part(pin);
                if parts[id].kind() == PartKind::AcInjection
                    && let Some(output) = path.nets.flow(&format!("{id}.out"))
                    && !output.inputs.is_empty()
                {
                    site.to = output.inputs.iter().map(|s| s.to_string()).collect();
                    site.reused = Some(id.into());
                }
            }
            site.to.sort_unstable();
            site
        };
        sites.insert(from.into(), site(&flow.inputs));
        for &pin in &flow.inputs {
            sites.insert(pin.into(), site(&[pin]));
        }
    }
    sites
}

struct Loop<'a> {
    pi: &'a str,
    drive: &'a str,
    role: Role,
    sensor: &'a str,
    injection: Option<&'a str>,
    feedback_merge: Option<&'a str>,
    sum: &'a str,
    command: String,
    command_kind: Option<(&'static str, &'static str)>,
    consumer: String,
    inner_pi: Option<&'a str>,
}

impl<'a> Network<'a> {
    fn pick_pi(&self, pi: &str) -> Result<(Loop<'a>, Option<InnerLoop<'a, '_>>), Error> {
        let parts = &self.numeric.0.parts;
        let (pi, _) = parts
            .get_key_value(pi)
            .filter(|(_, p)| p.kind() == PartKind::Pi)
            .ok_or_else(|| refusal(pi, "inactivePi", "활성 PI의 사용처를 선택하세요."))?;
        let mut drives = parts.iter().filter(|(id, p)| {
            (crate::circuit::timing::latches_command(p) || p.kind() == PartKind::Comparator)
                && self.signal(pi, id)
                && parts
                    .iter()
                    .any(|(gate, g)| g.kind() == PartKind::Nmos && self.signal(id, gate))
        });
        let Some((drive, driver)) = drives.next() else {
            return Err(refusal(
                pi,
                "outsideLoop",
                "PI에서 스위치로 이어지는 변조기를 찾지 못했습니다.",
            ));
        };
        if drives.next().is_some() {
            return Err(refusal(
                pi,
                "feedbackPwm",
                "여러 변조기로 이어집니다. 신호선을 선택하세요.",
            ));
        }
        let (role, outer) = self.cascade(pi, drive)?;
        let sum = self.error_sum(pi)?;
        let feedback = self.trace_feedback(sum, drive, true)?;
        self.check_site(&feedback, drive)?;
        let mut hold = None;
        if let (Role::Inner, Some(outer)) = (role, outer) {
            if driver.kind() == PartKind::PhaseShiftPwm {
                return Err(refusal(
                    drive,
                    "variablePwm",
                    "가변 주기에서는 바깥 지령의 고정 구간을 결정할 수 없습니다.",
                ));
            }
            let pwm = if driver.kind() == PartKind::Comparator {
                self.clock()?.1
            } else {
                drive
            };
            let f = self.trace_feedback(self.error_sum(outer)?, drive, true)?;
            hold = Some(InnerLoop {
                path: self,
                pi,
                sum,
                drive,
                pwm,
                outer,
                feedback,
                outer_reference: f.reference,
                outer_sensor: f.sense,
            });
        }
        let (sink, inner_pi) = if role == Role::Outer {
            let inner = parts
                .iter()
                .find(|(id, p)| {
                    p.kind() == PartKind::Pi && self.signal(pi, id) && self.signal(id, drive)
                })
                .unwrap();
            let sum = self.error_sum(inner.0)?;
            // Reachability identifies the sum, but the PI tick only tells us
            // when the command was read through an instantaneous error path.
            let reader = self
                .input(inner.0, "in", 1.)
                .is_ok_and(|input| input.source == sum && input.sampler.is_none())
                .then_some(inner.0.as_str());
            (sum, reader)
        } else {
            (drive.as_str(), None)
        };
        let commands = |pins: &[&'static str]| -> Vec<_> {
            let moved = |&pin: &&'static str| {
                let source = self.driver(sink, pin).ok()?;
                (source == pi || self.signal(pi, source)).then_some((source, pin))
            };
            pins.iter().filter_map(moved).collect()
        };
        let mut found = commands(match parts[sink].kind() {
            PartKind::Sum => &["in1", "in2"],
            PartKind::Comparator => &["plus", "minus"],
            PartKind::PhaseShiftPwm => &["frequency", PHASES[0]],
            _ => &["duty"],
        });
        // The third and later legs count only when the PI moves neither input above,
        // so they never change or refuse the command of a loop that already has one.
        if found.is_empty()
            && let Some(legs) = parts[sink].phase_shift_legs()
        {
            found = commands(&PHASES[1..legs - 1]);
        }
        let (cmd, pin) = match found[..] {
            [] => return Err(refusal(pi, "missingCommand", "조작량을 찾지 못했습니다.")),
            [command] => command,
            _ => {
                return Err(refusal(
                    pi,
                    "ambiguousCommand",
                    "조작량이 여러 개입니다. 신호선을 선택하세요.",
                ));
            }
        };
        // Stop at the selected command, before the comparator or inner error sum.
        // A second input reachable from the stage without this PI is feedback.
        let feedback_merge = self.links.upstream.iter().find_map(|(&id, inputs)| {
            (inputs.len() > 1
                && (id == cmd || self.signal(id, cmd))
                && self.signal(pi, id)
                && inputs.iter().any(|&input| {
                    !self.signal(pi, input) && reaches(&self.links.edges, drive, input, Some(pi))
                }))
            .then_some(id)
        });
        let command_kind = if role == Role::Outer {
            let sense = self.trace_feedback(sink, drive, true)?.sense;
            match parts[sense].kind() {
                PartKind::CurrentSensor => Some(("currentCommand", "A")),
                PartKind::VoltageSensor => Some(("voltageCommand", "V")),
                _ => None,
            }
        } else {
            signals::command(self, &format!("{sink}.{pin}"))
        };
        Ok((
            Loop {
                pi,
                drive,
                role,
                sensor: feedback.sense,
                injection: feedback.injection,
                feedback_merge,
                sum,
                command: cmd.into(),
                command_kind,
                inner_pi,
                consumer: format!("{sink}.{pin}"),
            },
            hold,
        ))
    }
}

pub fn check(source: &Document, request: &Request) -> Result<Selection, Error> {
    Ok(resolve(source, request, None)?.selection)
}

/// Resolve a runnable topology without integrating the inner-loop operating
/// point. Its placeholder must be replaced by prepare before simulation.
pub fn preview(source: &Document, request: &Request) -> Result<Prepared, Error> {
    resolve(source, request, None)
}

pub fn prepare(
    source: &Document,
    request: &Request,
    mut stop: impl FnMut() -> bool,
) -> Result<Prepared, Error> {
    resolve(source, request, Some(&mut stop))
}

fn resolve(
    source: &Document,
    r: &Request,
    stop: Option<&mut dyn FnMut() -> bool>,
) -> Result<Prepared, Error> {
    build(source, r, stop, true).map_err(|mut error| {
        error.reason.get_or_insert(error.code);
        error
    })
}

/// An explicit injection preserves the original feedback paths, including
/// an outer loop that would be opened by an automatic inner PI selection.
pub fn explicit(
    source: &Document,
    id: &str,
    output: &str,
    reference: &str,
    loop_gain: bool,
) -> Result<Prepared, Error> {
    let request = Request {
        pin: Some(format!("{id}.out")),
        output: Some(output.into()),
        reference: Some(reference.into()),
        ..Default::default()
    };
    let mut p = build(source, &request, None, false)?;
    if p.selection.injection != id {
        return Err(refusal(
            id,
            "invalidInjection",
            "Expected an active injection",
        ));
    }
    if loop_gain {
        if output != Channel::part_name(id, "in") || reference != out(id) {
            return Err(refusal(
                id,
                "invalidTarget",
                "Expected the injection input and output",
            ));
        }
        let pair = Response::new("loopGain", output, reference);
        p.selection.selected = pair.clone();
        p.selection.responses.retain(|r| !r.loop_gain);
        p.selection.responses.insert(0, pair);
        p.selection.default_response = "loopGain";
    }
    Ok(p)
}

fn build(
    source: &Document,
    r: &Request,
    stop: Option<&mut dyn FnMut() -> bool>,
    infer: bool,
) -> Result<Prepared, Error> {
    let view = AnalysisView::new(source)?;
    let numeric = view.numeric();
    let path = Network::new(&view)?;
    let sites = sites(&path);
    let mut sweep = source.clone();
    let mut held_command = None;
    let mut held_channel = None;
    let mut operating_point = None;
    let mut chosen = None;
    let pin = match (&r.block_id, &r.pin, &r.net) {
        (Some(pi), None, None) => {
            let (control, hold) = path.pick_pi(pi)?;
            let pin = format!("{}.out", control.injection.unwrap_or(control.sensor));
            chosen = Some((control, hold));
            pin
        }
        (None, Some(pin), None) => pin.clone(),
        (None, None, Some(net)) => {
            let pins = numeric
                .0
                .nets
                .get(net)
                .ok_or_else(|| refusal(net, "unknownNet", "연결을 찾지 못했습니다."))?;
            // Only a sender on the drawn segment selects the whole resolved net.
            if let Some(sender) = path.nets.resolved_net(net).and_then(|n| n.flow.output)
                && pins.iter().any(|p| p == sender)
            {
                sender.to_owned()
            } else {
                let mut inputs = pins.iter().filter(|p| sites.contains_key(*p));
                let p = inputs
                    .next()
                    .ok_or_else(|| refusal(net, "notSignal", "제어 신호선을 선택하세요."))?;
                if inputs.next().is_some() {
                    return Err(refusal(
                        net,
                        "ambiguousBranch",
                        "갈라지는 연결에서 받는 단자를 선택하세요.",
                    ));
                }
                p.clone()
            }
        }
        _ => {
            return Err(refusal(
                "target",
                "invalidTarget",
                "PI, 단자, 연결 중 하나를 선택하세요.",
            ));
        }
    };
    let lookup = |pin: &str| {
        sites
            .get(pin)
            .ok_or_else(|| refusal(pin, "notSignal", "연결된 제어 신호 단자를 선택하세요."))
    };
    lookup(&pin)?;
    let key = r.inject_at.as_deref().unwrap_or(&pin);
    let site = lookup(key)?.clone();
    // Infer a loop only at an unambiguous sensor or command connection.
    // A branch or an unrecognized controller is still usable as a custom pair.
    if chosen.is_none() && site.to.len() == 1 {
        let mut matches = numeric
            .0
            .parts
            .iter()
            .filter(|(_, p)| p.kind() == PartKind::Pi)
            .filter_map(|(pi, _)| path.pick_pi(pi).ok())
            .filter(|(c, _)| {
                let from = part(&site.from);
                (from == c.sensor && path.signal(part(&site.to[0]), c.pi))
                    || (site.to[0] == c.consumer
                        && (from == c.command || site.reused.as_ref() == Some(&c.command)))
            });
        chosen = matches.next().filter(|_| matches.next().is_none());
    }
    let mut control = None;
    if let Some((selected, hold)) = chosen {
        let pi = selected.pi;
        if let Some(inner) = hold
            && infer
        {
            let command = format!("{}.out", inner.feedback.reference);
            held_command = sites.get(&command).cloned();
            let clock = pi_clock(&path, pi)?;
            let (fixed, op) = inner.open(&mut sweep, clock, |e| e, stop)?;
            path.origins.part_mut(&mut sweep.0, &fixed).record.output = true;
            held_channel = Some(out(&fixed));
            operating_point = op;
        }
        control = Some(selected);
    }
    if held_command.as_ref().is_some_and(|h| h.from == site.from) {
        return Err(refusal(
            key,
            "heldCommand",
            "고정된 바깥 지령 대신 안쪽 신호선을 선택하세요.",
        ));
    }
    let injection = if let Some(id) = &site.reused {
        id.clone()
    } else {
        let (id, pin) = key.rsplit_once('.').unwrap();
        path.splice(&mut sweep, id, pin, key != site.from, None)?
    };
    // Preserve injection diagnostics before resolving paths on the edited copy.
    let compile = |doc, nets: &_| {
        solver::sweep_control(doc, Some(nets), &injection).map_err(|mut e| {
            e.reason.get_or_insert(e.code);
            e.related_ids
                .extend(site.to.iter().map(|pin| part(pin).to_owned()));
            e
        })
    };
    let sweep_view;
    let (injected, clock) = if held_channel.is_some() || site.reused.is_none() {
        sweep_view = AnalysisView::new(&sweep)?;
        let numeric = sweep_view.numeric();
        let nets = numeric.circuit().connections();
        let clock = compile(numeric, &nets)?;
        (&Network::with_connections(&sweep_view, nets)?, clock)
    } else {
        (&path, compile(path.numeric, &path.nets)?)
    };
    let modulator = clock.modulator(&injection);
    let reference_hz = clock.reference_hz;
    let mut signals = signals::catalog(&path, &sites, &site, &injection);
    let responses = signals::responses(
        injected,
        &clock,
        control.as_ref(),
        &site,
        &injection,
        &mut signals,
        r.block_id.is_some() && r.inject_at.is_none(),
    )?;
    signals::command_probes(injected, &mut signals);
    let default = &responses[0];
    let output = r.output.as_ref().unwrap_or(&default.output);
    let reference = r.reference.as_ref().unwrap_or(&default.reference);
    let selected = responses
        .iter()
        .find(|resp| &resp.output == output && &resp.reference == reference)
        .cloned()
        .unwrap_or_else(|| Response::new("custom", output, reference));
    signals::validate(injected, &signals, &injection, &selected)?;
    let mut enabled = std::collections::BTreeSet::new();
    for resp in responses.iter().chain([&selected]) {
        enabled.extend([resp.output.as_str(), resp.reference.as_str()]);
    }
    for name in enabled {
        let signal = &signals[name];
        if signal.recorded
            || name == out(&injection)
            || name == Channel::part_name(&injection, "in")
        {
            continue;
        }
        let p = path.origins.part_mut(&mut sweep.0, part(&signal.pin));
        match signal.kind {
            "voltage" => p.record.voltage = true,
            "current" => p.record.current = true,
            _ => p.record.output = true,
        }
    }
    path.origins
        .part_mut(&mut sweep.0, &injection)
        .record
        .output = true;
    sweep.refresh_projection()?;
    let recorded = sweep.flatten()?;
    let numeric = recorded.numeric();
    solver::validate_sweep_channels(
        numeric,
        &numeric.circuit().connections(),
        [Channel::part_name(&injection, "in")].into(),
    )?;
    let selection = Selection {
        paths: paths::trace(&path, control.as_ref(), &site, &signals, &responses),
        modulator,
        block_id: control.as_ref().map(|c| c.pi.into()),
        feedback_merge: control
            .as_ref()
            .and_then(|c| c.feedback_merge)
            .map(str::to_owned),
        inner_pi: control
            .as_ref()
            .filter(|c| signals[&out(&injection)].sample_at.as_ref() == Some(&c.consumer))
            .and_then(|c| c.inner_pi)
            .map(str::to_owned),
        role: control.map(|c| c.role),
        injection,
        site,
        sites,
        held_command,
        held_channel,
        recommended_max_hz: reference_hz / 10.,
        signals,
        default_response: default.kind,
        responses,
        selected,
    };
    Ok(Prepared {
        reference_hz,
        selection,
        operating_point,
        sweep,
    })
}
