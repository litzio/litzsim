use super::*;
use crate::circuit::{PinKind, part_catalog, part_definition, theta_output_enabled};

type Signals = BTreeMap<String, Signal>;

pub(super) fn command(path: &Path<'_>, pin: &str) -> Option<(&'static str, &'static str)> {
    let (id, input) = pin.rsplit_once('.')?;
    match (path.circuit.parts[id].kind.as_str(), input) {
        ("dutyPwm" | DIGITAL_PWM_KIND, "duty") => Some(("duty", "1")),
        (PHASE_SHIFT_PWM_KIND, "frequency") => Some(("frequency", "Hz")),
        (PHASE_SHIFT_PWM_KIND, "phase") => Some(("phase", "deg")),
        ("comparator", "plus" | "minus") => {
            let other = path
                .driver(id, if input == "plus" { "minus" } else { "plus" })
                .ok()?;
            let carrier = &path.circuit.parts[other];
            if carrier.kind != "carrier" {
                return None;
            }
            Some(
                if input == "plus"
                    && number(carrier, "offset") == 0.5
                    && number(carrier, "amplitude_pp") == 1.
                {
                    ("duty", "1")
                } else {
                    ("commandVoltage", "V")
                },
            )
        }
        _ => None,
    }
}

pub(super) fn catalog(
    path: &Path<'_>,
    sites: &BTreeMap<String, Site>,
    site: &Site,
    injection: &str,
) -> Signals {
    // Ask the same catalog that describes saved runs for polarity and channel names.
    let mut all = path.circuit.clone();
    for p in all.parts.values_mut() {
        let def = part_definition(&p.kind).unwrap();
        for &q in def.recordable(theta_output_enabled(&p.parameters)) {
            p.record.set(q, true)
        }
    }
    let recorded = part_catalog::recorded_measurements(path.circuit);
    let mut signals = Signals::new();
    for (name, m) in part_catalog::recorded_measurements(&all) {
        let pin = format!("{}.{}", m.part_path, m.measurement.from_pin);
        let p = &all.parts[&m.part_path];
        let mut kind = m.measurement.quantity;
        let mut unit = m.measurement.unit;
        if kind == "output" {
            if p.kind == DIGITAL_PWM_KIND
                && all.require_pin(&pin).ok() != Some(PinKind::SignalOutput)
            {
                continue;
            }
            if p.kind == "currentSensor" && number(p, "gain") == 1. {
                kind = "currentSensor";
                unit = "A"
            }
            if p.kind == "voltageSensor" && number(p, "gain") == 1. {
                kind = "voltageSensor";
                unit = "V"
            }
            if let Some(s) = sites.get(&pin)
                && let [to] = s.to.as_slice()
                && let Some(spec) = command(path, to)
            {
                (kind, unit) = spec;
            }
        }
        let return_pin = m
            .measurement
            .to_pin
            .map(|p| format!("{}.{}", m.part_path, p));
        signals.insert(
            name.clone(),
            Signal {
                pin,
                return_pin,
                kind,
                unit,
                recorded: recorded.contains_key(&name),
                sample_at: None,
            },
        );
    }
    let mut unit = signals
        .values()
        .find(|s| s.pin == site.from)
        .map_or("1", |s| s.unit);
    let mut sample_at = None;
    if let Some((to, (_, u))) = site
        .to
        .iter()
        .find_map(|pin| command(path, pin).map(|cmd| (pin, cmd)))
    {
        unit = u;
        if all.parts[part(to)].kind != "comparator" {
            sample_at = Some(to.clone())
        }
    }
    signals.insert(
        Channel::part_name(injection, "in"),
        Signal {
            pin: site.from.clone(),
            return_pin: None,
            kind: "before",
            unit,
            recorded: false,
            sample_at: None,
        },
    );
    signals.insert(
        out(injection),
        Signal {
            pin: site.to[0].clone(),
            return_pin: None,
            kind: "after",
            unit,
            recorded: recorded.contains_key(&out(injection)),
            sample_at,
        },
    );
    signals
}

// Positive polarity across the feedback terminals, or the unscaled sensor itself.
fn measured(path: &Path<'_>, signals: &Signals, control: &Loop<'_>) -> String {
    if path.circuit.parts[control.sensor].kind == "voltageSensor"
        && let Some([p, n]) = path.nodes.terminals(&path.nets, control.sensor)
    {
        let node = |pin: &str| {
            path.nets
                .net_of(pin)
                .map(|net| path.nodes.of_resolved_net(net))
        };
        if let Some((name, _)) = signals
            .iter()
            .filter(|(_, s)| {
                s.kind == "voltage"
                    && node(&s.pin) == Some(p)
                    && s.return_pin.as_deref().map_or(Some(None), node) == Some(n)
            })
            .min_by_key(|(_, s)| {
                (
                    !s.recorded,
                    path.circuit.parts[part(&s.pin)].kind != "voltmeter",
                )
            })
        {
            return name.clone();
        }
    }
    out(control.sensor)
}

pub(super) fn responses(
    path: &Path<'_>,
    doc: &Document,
    control: Option<&Loop<'_>>,
    site: &Site,
    injection: &str,
    signals: &mut Signals,
    automatic: bool,
) -> Result<Vec<Response>, Error> {
    let before = Channel::part_name(injection, "in");
    let after = out(injection);
    if let Some(c) = control {
        let feedback = part(&site.from) == c.sensor;
        let direct = (part(&site.from) == c.command || injection == c.command)
            && site.to.contains(&c.consumer);
        let reason = tuning::series_pi(doc, injection, c.pi)?;
        if automatic && let Some(reason) = reason {
            return Err(refusal(
                c.pi,
                reason,
                "루프를 분리할 수 없습니다. 신호선을 직접 선택하세요.",
            ));
        }
        if (feedback && reason.is_none())
            || (direct
                && c.feedback_merge.is_none()
                && !reaches(&path.links.edges, c.pi, c.pi, Some(injection))
                && !reaches(&path.links.edges, injection, injection, Some(c.pi)))
        {
            let y = measured(path, signals, c);
            let u = if direct && injection == c.command {
                out(part(&site.from))
            } else {
                out(&c.command)
            };
            let err = out(c.sum);
            let unit = signals[&out(c.sensor)].unit;
            let Some(e) = signals.get_mut(&err) else {
                return Err(refusal(
                    c.sum,
                    "unknownChannel",
                    "오차를 기록할 수 없습니다.",
                ));
            };
            e.kind = "error";
            e.unit = unit;
            let Some(m) = signals.get_mut(&u) else {
                return Err(refusal(
                    &c.command,
                    "unknownChannel",
                    "조작량을 기록할 수 없습니다.",
                ));
            };
            if let Some((kind, unit)) = c.command_kind {
                m.kind = kind;
                m.unit = unit;
                if direct {
                    let post = signals.get_mut(&after).unwrap();
                    post.unit = unit;
                    if c.role == Role::Outer {
                        post.sample_at = Some(c.consumer.clone())
                    }
                    signals.get_mut(&before).unwrap().unit = unit;
                }
            }
            let mut responses = vec![];
            if feedback {
                responses.push(Response::new("loopGain", &before, &after));
                if c.feedback_merge.is_some() {
                    return Ok(responses);
                }
            }
            responses.push(Response::new("plant", &y, if direct { &after } else { &u }));
            responses.push(Response::new("compensator", &u, &err));
            return Ok(responses);
        }
    }
    let open = site.to.len() == 1
        && command(path, &site.to[0]).is_some()
        && !reaches(&path.links.edges, injection, injection, None);
    let output = signals
        .iter()
        .filter(|(_, s)| {
            matches!(
                s.kind,
                "voltage" | "current" | "voltageSensor" | "currentSensor"
            ) && reaches(&path.links.edges, injection, part(&s.pin), None)
        })
        .min_by_key(|(_, s)| {
            (
                path.circuit.parts[part(&s.pin)].kind != "voltmeter",
                !s.recorded,
                s.unit != "V",
            )
        })
        .map(|(name, _)| name)
        .unwrap_or(&before);
    Ok(vec![Response::new(
        if open && output != &before {
            "output"
        } else {
            "custom"
        },
        output,
        &after,
    )])
}

pub(super) fn validate(
    path: &Path<'_>,
    signals: &Signals,
    id: &str,
    response: &Response,
) -> Result<(), Error> {
    let after = out(id);
    let before = Channel::part_name(id, "in");
    let driver = |name: &str| {
        let signal = signals
            .get(name)
            .ok_or_else(|| refusal(name, "unknownChannel", "기록할 수 있는 신호를 선택하세요."))?;
        let (owner, pin) = signal.pin.rsplit_once('.').unwrap();
        // The probe stays on its drawing pin, but its source can change after splicing.
        if signal.kind == "output" && path.circuit.parts[owner].kind == "voltageProbe" {
            path.driver(owner, pin)
        } else {
            Ok(owner)
        }
    };
    let y = driver(&response.output)?;
    let u = driver(&response.reference)?;
    if response.reference == after || u == id || response.output == before {
        return Ok(());
    }
    // Cut the actual block in the execution graph. Starting from a sensor OUTPUT
    // must follow its signal, never walk backwards through the sensor's power pins.
    let graph = &path.links.edges;
    let from_reference = |end: &str, cut: Option<&str>| {
        if response.reference == before {
            return cut.is_none() && (end == id || reaches(graph, id, end, None));
        }
        if matches!(
            path.circuit.parts[u].kind.as_str(),
            "currentSensor" | "voltageSensor"
        ) {
            return path
                .links
                .downstream
                .get(u)
                .into_iter()
                .flatten()
                .any(|&next| Some(next) != cut && (next == end || reaches(graph, next, end, cut)));
        }
        reaches(graph, u, end, cut)
    };
    if from_reference(id, None)
        && (response.output == after
            || y == id
            || (reaches(graph, id, y, None) && !from_reference(y, Some(id))))
    {
        let mut e = refusal(
            u,
            "injectionBetween",
            "기준과 출력 사이에 교란이 있습니다. 교란 직후를 기준으로 선택하세요.",
        );
        e.expected = Some(after.into());
        e.related_ids.push(y.into());
        return Err(e);
    }
    Ok(())
}
