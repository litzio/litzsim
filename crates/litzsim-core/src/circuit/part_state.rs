use super::{
    Circuit, Error, PartState, PinKind,
    library::PartKind,
    part_catalog::{self, Bypass},
};
use std::collections::{BTreeMap, VecDeque, btree_map::Entry};

fn representative<'a>(merged: &BTreeMap<&'a str, &'a str>, mut net: &'a str) -> &'a str {
    while let Some(&next) = merged.get(net) {
        net = next;
    }
    net
}

/// Remove inactive devices from the expanded circuit and join bypassed terminals.
/// Keep the first drawn net ID in a join, as for labels and subcircuit ports.
/// Clock inspection collects inactive drivers instead of refusing incomplete wiring.
pub(super) fn apply(
    circuit: &mut Circuit,
    open_inputs: &mut BTreeMap<String, String>,
    inactive: Option<&mut BTreeMap<String, (String, bool)>>,
) -> Result<(), Error> {
    let refuse = inactive.is_none();
    if circuit.parts.values().all(|part| part.state.is_none()) {
        return Ok(());
    }
    let nets = std::mem::take(&mut circuit.nets);
    let by_pin: BTreeMap<_, _> = nets
        .iter()
        .flat_map(|(net, pins)| pins.iter().map(move |pin| (pin.as_str(), net.as_str())))
        .collect();
    let mut merged = BTreeMap::new();
    let mut shorts = Vec::new();
    let mut disabled_outputs = Vec::new();
    let mut bypassed_outputs = Vec::new();
    let disabled_grounds = circuit
        .parts
        .iter()
        .filter(|(_, part)| part.kind.known() == Some(PartKind::Ground))
        .map(|(id, part)| (part.state == Some(PartState::Disabled)).then(|| id.clone()))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    for (id, part) in &circuit.parts {
        let Some(state) = part.state else {
            // The PWM can also sit inside a disabled block, which stays closed.
            if refuse
                && let Some(timing) = part.sample_timing(id)?
                && let Some(pwm) = timing.pwm().and_then(|pwm| {
                    pwm.match_indices('/')
                        .map(|(end, _)| &pwm[..end])
                        .chain([pwm])
                        .find(|id| {
                            circuit
                                .parts
                                .get(*id)
                                .is_some_and(|part| part.state == Some(PartState::Disabled))
                        })
                })
            {
                let mut error = Error::invalid(
                    pwm,
                    format!("Disabled part {pwm} provides the sample clock for {id}"),
                );
                error.reason = Some("disabledSampleClock");
                error.related_ids.push(id.clone());
                return Err(error);
            }
            continue;
        };
        let net_of = |pin: &str| by_pin.get(format!("{id}.{pin}").as_str()).copied();
        if state == PartState::Disabled {
            for (pin, _, kind) in part.pins() {
                if kind == PinKind::SignalOutput
                    && let Some(net) = net_of(&pin)
                {
                    disabled_outputs.push((net, id.clone()));
                }
            }
            continue;
        }
        let bypass = part_catalog::bypass(part.kind.known().expect("validated part"))
            .expect("validated bypass");
        let [a, b] = bypass.pins().map(net_of);
        if bypass == Bypass::SignalThrough
            && let Some(output) = b
        {
            bypassed_outputs.push((output, id.clone()));
        }
        if let (Some(a), Some(b)) = (a, b) {
            if bypass == Bypass::Short {
                shorts.push((a, b, id.clone()));
            }
            let a = representative(&merged, a);
            let b = representative(&merged, b);
            if a != b {
                merged.insert(a.max(b), a.min(b));
            }
        }
    }
    for (net, pins) in &nets {
        let pins = pins.iter().filter(|pin| {
            let (part, _) = pin.split_once('.').expect("validated terminal");
            circuit.parts[part].state.is_none()
        });
        circuit
            .nets
            .entry(net.clone())
            .or_default()
            .extend(pins.cloned());
    }
    circuit.parts.retain(|_, part| part.state.is_none());
    circuit
        .math_programs
        .retain(|id, _| circuit.parts.contains_key(id));
    if refuse && !shorts.is_empty() {
        check_shorts(circuit, &shorts)?;
    }
    for (net, pins) in std::mem::take(&mut circuit.nets) {
        if !pins.is_empty() {
            circuit
                .nets
                .entry(representative(&merged, &net).into())
                .or_default()
                .extend(pins);
        }
    }
    for (net, port) in std::mem::take(open_inputs) {
        open_inputs
            .entry(representative(&merged, &net).into())
            .or_insert(port);
    }
    let connections = circuit.connections();
    connections.validate(circuit)?;
    if let Some(drivers) = inactive {
        // Use the same joins and driver precedence as the run diagnostic below.
        for (bypassed, outputs) in [(false, disabled_outputs), (true, bypassed_outputs)] {
            for (net, id) in outputs {
                if let Some(key) = connections.resolved_id(representative(&merged, net)) {
                    drivers.entry(key.to_owned()).or_insert((id, bypassed));
                }
            }
        }
        return Ok(());
    }
    if let Some(id) = disabled_grounds.first()
        && connections
            .nets
            .values()
            .any(|net| !net.flow.is_signal() && !net.terminals.is_empty())
    {
        let message = if disabled_grounds.len() == 1 {
            format!("Missing reference ground: {id} is disabled")
        } else {
            "Missing reference ground".into()
        };
        let mut error = Error::invalid(id, message);
        error.reason = Some("disabledReferenceGround");
        if disabled_grounds.len() > 1 {
            error.related_ids = disabled_grounds;
        }
        return Err(error);
    }
    for (state, reason, outputs) in [
        ("Disabled", "disabledSignalDriver", disabled_outputs),
        ("Bypassed", "bypassedSignalDriver", bypassed_outputs),
    ] {
        for (net, id) in outputs {
            let Some(net) = connections.resolved_net(representative(&merged, net)) else {
                continue;
            };
            if let Some(consumer) = net.undriven_receiver() {
                let mut error = Error::invalid(
                    &id,
                    format!("{state} part {id} leaves {consumer} without a signal driver"),
                );
                error.reason = Some(reason);
                error.related_ids.push(consumer.to_owned());
                return Err(error);
            }
        }
    }
    Ok(())
}

/// Find the bypass path between a protected device's terminals. Existing
/// connections share the node identities used by solver assembly.
fn check_shorts(circuit: &Circuit, shorts: &[(&str, &str, String)]) -> Result<(), Error> {
    let connections = circuit.connections();
    let electrical = connections.electrical_nodes(circuit);
    let node_of_net = |net| electrical.of_resolved_net(net);
    let mut edges = BTreeMap::<_, Vec<_>>::new();
    for (a, b, id) in shorts {
        let [a, b] =
            [a, b].map(|net| node_of_net(connections.resolved_id(net).expect("drawn bypass net")));
        if a == b {
            continue;
        }
        edges.entry(a).or_default().push((b, id.as_str()));
        edges.entry(b).or_default().push((a, id.as_str()));
    }
    for (id, part) in &circuit.parts {
        let definition = part.kind.definition().expect("validated part");
        let protected = if definition.kind == PartKind::Capacitor {
            "capacitor"
        } else if definition.voltage_source {
            if let Some((key, _)) = definition.series_resistance()
                && part.parameters[key].as_f64() != Some(0.0)
            {
                continue;
            }
            "ideal voltage source"
        } else {
            continue;
        };
        let [Some(p), Some(n)] =
            ["p", "n"].map(|pin| connections.net_of(&format!("{id}.{pin}")).map(node_of_net))
        else {
            continue;
        };
        if p == n || !edges.contains_key(&p) || !edges.contains_key(&n) {
            continue;
        }
        let mut previous = BTreeMap::from([(p, (p, ""))]);
        let mut pending = VecDeque::from([p]);
        while let Some(node) = pending.pop_front() {
            if node == n {
                let mut path = Vec::new();
                let mut end = node;
                while end != p {
                    let (from, bypass) = previous[&end];
                    path.push(bypass);
                    end = from;
                }
                path.reverse();
                let mut error = Error::invalid(
                    path[0],
                    format!("Bypassed parts {} short {protected} {id}", path.join(", ")),
                );
                error.reason = Some("bypassShortCircuit");
                error
                    .related_ids
                    .extend(path.into_iter().skip(1).map(str::to_owned));
                error.related_ids.push(id.clone());
                return Err(error);
            }
            for &(next, bypass) in &edges[&node] {
                if let Entry::Vacant(entry) = previous.entry(next) {
                    entry.insert((node, bypass));
                    pending.push_back(next);
                }
            }
        }
    }
    Ok(())
}
