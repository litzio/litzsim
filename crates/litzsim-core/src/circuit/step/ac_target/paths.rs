//! A drawing hint, never an input to sweep planning. Follow only unique signal
//! branches and recognize a series buck stage without orienting a general net.
use super::{Loop, Network, PartKind, Response, Signal, Site, part};
use crate::circuit::facts::split_id;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

type Wire = [String; 2];

#[derive(Debug, Default, Serialize)]
pub struct SignalPath {
    pub segments: Vec<Wire>,
    pub complete: bool,
}

fn only<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

// Flattening joins ports and bypasses. Confirm each pair on the authored
// sheet, splitting a label jump into the two visible wires.
fn drawn(net: &Network<'_>, [from, to]: Wire) -> Option<Vec<Wire>> {
    let (scope, a) = split_id(&from);
    let (other, b) = split_id(&to);
    if scope != other || net.nets.net_of(&from)? != net.nets.net_of(&to)? {
        return None;
    }
    let source = &net.origins.source.0;
    let nets = match net.origins.locate(part(&from)).instance {
        Some(instance) => &source.definitions().get(instance.definition)?.nets,
        None => &source.nets,
    };
    let find = |pin: &str| nets.values().find(|pins| pins.iter().any(|p| p == pin));
    let left = find(a)?;
    if left.iter().any(|p| p == b) {
        return Some(vec![[from, to]]);
    }
    let label = |pins: &[String]| {
        only(pins.iter().filter_map(|pin| {
            let full = if scope.is_empty() {
                pin.clone()
            } else {
                format!("{scope}/{pin}")
            };
            (net.numeric.0.parts.get(part(&full))?.kind() == PartKind::Label).then_some(full)
        }))
    };
    let start = label(left)?;
    let end = label(find(b)?)?;
    if !net
        .nets
        .label_groups
        .iter()
        .any(|group| group.contains(&part(&start)) && group.contains(&part(&end)))
    {
        return None;
    }
    Some(vec![[from, start], [end, to]])
}

fn signal<'a>(net: &Network<'a>, mut at: &'a str, end: &str) -> Option<Vec<Wire>> {
    let mut seen = BTreeSet::new();
    let mut wires = vec![];
    while at != end {
        if !seen.insert(at) {
            return None;
        }
        let next = only(
            net.links
                .downstream
                .get(at)?
                .iter()
                .copied()
                .filter(|&id| id == end || net.signal(id, end)),
        )?;
        let (from, to) = only(
            net.nets
                .nets
                .values()
                .filter_map(|n| {
                    let from = n.flow.output?;
                    (part(from) == at).then_some((from, &n.flow.inputs))
                })
                .flat_map(|(from, inputs)| inputs.iter().map(move |&to| (from, to)))
                .filter(|(_, to)| part(to) == next),
        )?;
        wires.push([from.into(), to.into()]);
        at = next;
    }
    Some(wires)
}

// Only the high-side switch, freewheel diode and a single series chain
// qualify. Extra branches, floating returns and bridges have no implied arrow.
fn buck(net: &Network<'_>, switch: &str, target: &str) -> Option<Vec<Wire>> {
    let pins = |pin: &str| {
        let name = net.nodes.of_resolved_net(net.nets.net_of(pin)?)?;
        Some(&net.nets.nets.get(name)?.terminals)
    };
    let grounded = |id: &str, pin: &str| {
        net.nets
            .net_of(&format!("{id}.{pin}"))
            .is_some_and(|n| net.nodes.of_resolved_net(n).is_none())
    };
    let kind = |pin: &str| net.numeric.0.parts.get(part(pin)).map(|p| p.kind());
    let drain = format!("{switch}.d");
    let supply = only(pins(&drain)?.iter().copied().filter(|&p| p != drain))?;
    if kind(supply)? != PartKind::Dc || !supply.ends_with(".p") || !grounded(part(supply), "n") {
        return None;
    }
    let mut from = format!("{switch}.s");
    let mut wires = vec![];
    let mut seen = BTreeSet::new();
    while seen.insert(from.clone()) {
        let node = pins(&from)?;
        if !wires.is_empty() && node.contains(&target) {
            wires.push([from, target.into()]);
            return Some(wires);
        }
        let others = node.iter().copied().filter(|&p| p != from);
        let next = if wires.is_empty() {
            let diode = only(others.clone().filter(|p| kind(p) == Some(PartKind::Diode)))?;
            if !diode.ends_with(".k") || !grounded(part(diode), "a") {
                return None;
            }
            let pin = only(others.filter(|&p| p != diode))?;
            if kind(pin)? != PartKind::Inductor {
                return None;
            }
            pin
        } else {
            let pin = only(others)?;
            if kind(pin)? != PartKind::CurrentSensor {
                return None;
            }
            pin
        };
        if !next.ends_with(".p") {
            return None;
        }
        wires.push([from, next.into()]);
        from = format!("{}.n", part(next));
    }
    None
}

fn append(net: &Network<'_>, segments: &mut Vec<Wire>, wires: &[Wire]) -> Option<()> {
    for pair in wires {
        segments.extend(drawn(net, pair.clone())?);
    }
    Some(())
}

// A virtual injection at a label leaves the sending half of the wire at
// the end of the loop. An existing injection has its own input and output.
fn route(
    net: &Network<'_>,
    c: &Loop<'_>,
    site: &Site,
    wires: &[Wire],
    response: &Response,
    output: &Signal,
    segments: &mut Vec<Wire>,
) -> Option<()> {
    let command = wires.iter().position(|pair| pair[1] == c.consumer)?;
    let sensor = response.loop_gain || part(&output.pin) == c.sensor;
    let mut tail = vec![];
    match response.kind {
        "compensator" => {
            let end = if site.reused.as_deref() == Some(&c.command) {
                command
            } else {
                command + 1
            };
            let error = wires[..end]
                .iter()
                .position(|pair| part(&pair[0]) == c.sum)?;
            return append(net, segments, &wires[error..end]);
        }
        "plant" => {
            append(net, segments, &wires[command..])?;
            if sensor && site.reused.is_none() && part(&site.from) == c.sensor {
                let cut = drawn(net, wires[0].clone())?;
                if cut.len() == 2 {
                    tail.push(cut[0].clone());
                }
            }
        }
        "loopGain" => {
            let (first, rest) = wires.split_first()?;
            if first[0] != site.from {
                return None;
            }
            let mut cut = drawn(net, first.clone())?;
            if let Some(id) = &site.reused {
                if part(&first[1]) != id {
                    return None;
                }
                tail = cut;
            } else {
                if cut.len() == 2 {
                    tail.push(cut.remove(0));
                }
                segments.extend(cut);
            }
            append(net, segments, rest)?;
        }
        _ => return None,
    }
    let parts = &net.numeric.0.parts;
    let (switch, _) = only(parts.iter().filter(|(_, p)| p.kind() == PartKind::Nmos))?;
    append(net, segments, &signal(net, c.drive, switch)?)?;
    if parts
        .values()
        .any(|p| matches!(p.kind(), PartKind::IdealTransformer | PartKind::TimedSwitch))
    {
        return None;
    }
    let target = if sensor {
        format!("{}.p", c.sensor)
    } else {
        output.pin.clone()
    };
    let power = buck(net, switch, &target)?;
    let mut stage = vec![];
    append(net, &mut stage, &power)?;
    segments.extend(stage);
    segments.extend(tail);
    Some(())
}

pub(super) fn trace(
    net: &Network<'_>,
    control: Option<&Loop<'_>>,
    site: &Site,
    signals: &BTreeMap<String, Signal>,
    responses: &[Response],
) -> BTreeMap<&'static str, SignalPath> {
    let Some(c) = control else {
        return BTreeMap::new();
    };
    let wires = signal(net, c.sensor, c.drive).unwrap_or_default();
    responses
        .iter()
        .filter(|r| matches!(r.kind, "loopGain" | "plant" | "compensator"))
        .map(|r| {
            let mut path = SignalPath::default();
            path.complete = signals
                .get(&r.output)
                .and_then(|s| route(net, c, site, &wires, r, s, &mut path.segments))
                .is_some();
            (r.kind, path)
        })
        .collect()
}
