//! Structural influence across updates, independent of instantaneous evaluation order.
use crate::circuit::{
    Circuit, Connections, Error, PinKind, SampleTiming, connections::ElectricalNodes,
};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::circuit) type Graph<'a> = BTreeMap<&'a str, Vec<&'a str>>;

/// Signal wires in both directions, plus a forward graph including power
/// connections and duty-dependent sampling.
pub(in crate::circuit) struct Links<'a> {
    pub edges: Graph<'a>,
    pub upstream: Graph<'a>,
    pub downstream: Graph<'a>,
}

pub(in crate::circuit) fn links<'a>(
    circuit: &'a Circuit,
    connections: &Connections<'a>,
    nodes: &ElectricalNodes<'a>,
) -> Result<Links<'a>, Error> {
    let mut edges = Graph::new();
    let mut upstream = Graph::new();
    let mut downstream = Graph::new();
    for (&name, net) in &connections.nets {
        if let Some(output) = net.flow.output {
            let from = output.rsplit_once('.').unwrap().0;
            for input in &net.flow.inputs {
                let to = input.rsplit_once('.').unwrap().0;
                edges.entry(from).or_default().push(to);
                upstream.entry(to).or_default().push(from);
                downstream.entry(from).or_default().push(to);
            }
        }
        // Treat a connected power stage as mutually dependent. A common
        // reference alone cannot transmit a perturbation between stages.
        if !net.flow.is_signal() && nodes.of_resolved_net(name).is_some() {
            let mut first = None;
            for &pin in &net.terminals {
                if circuit.require_pin(pin)? == PinKind::Electrical {
                    let id = pin.rsplit_once('.').unwrap().0;
                    if let Some(other) = first {
                        edges.entry(other).or_default().push(id);
                        edges.entry(id).or_default().push(other);
                    } else {
                        first = Some(id);
                    }
                }
            }
        }
    }
    // A duty-dependent sampling instant is also a feedback path.
    for (id, part) in &circuit.parts {
        if let Some(SampleTiming::OnCenter { pwm } | SampleTiming::OffCenter { pwm }) =
            part.sample_timing(id)?
        {
            let (source, _) = circuit
                .parts
                .get_key_value(&pwm)
                .ok_or_else(|| Error::invalid(id, "Missing PWM"))?;
            edges.entry(source).or_default().push(id);
        }
    }
    Ok(Links {
        edges,
        upstream,
        downstream,
    })
}

impl Links<'_> {
    /// A sensor output can only leave on a signal wire. After that first
    /// edge, power connections and sampling can carry the perturbation.
    pub(in crate::circuit) fn reaches_from_output(
        &self,
        start: &str,
        end: &str,
        cut: Option<&str>,
    ) -> bool {
        self.downstream
            .get(start)
            .into_iter()
            .flatten()
            .any(|&next| Some(next) != cut && (next == end || reaches(&self.edges, next, end, cut)))
    }
}

/// Reachability after cutting one block. Start with the successors so a
/// return to the start requires at least one edge.
pub(in crate::circuit) fn reaches<'a>(
    graph: &Graph<'a>,
    start: &'a str,
    end: &str,
    cut: Option<&str>,
) -> bool {
    let mut pending = graph.get(start).cloned().unwrap_or_default();
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if Some(id) == cut || !visited.insert(id) {
            continue;
        }
        if id == end {
            return true;
        }
        if let Some(next) = graph.get(id) {
            pending.extend(next);
        }
    }
    false
}

// Follow signal wires only, stopping at the first match on each branch.
pub(in crate::circuit) fn first_signals<'a>(
    links: &Graph<'a>,
    id: &str,
    stop: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    let mut pending = links.get(id).cloned().unwrap_or_default();
    let mut visited = BTreeSet::new();
    let mut found = Vec::new();
    while let Some(node) = pending.pop() {
        if !visited.insert(node) {
            continue;
        }
        if stop(node) {
            found.push(node);
        } else if let Some(next) = links.get(node) {
            pending.extend(next);
        }
    }
    found
}

/// Follow the injection downstream, then include all inputs to that set.
/// Never fan back out from a shared input into a sibling branch. Indices
/// refer to parts for recording and to individual output slots for clocks.
pub(crate) fn signal_path<T>(
    start: usize,
    nodes: &[T],
    inputs: impl Fn(&T) -> &[usize],
) -> Vec<bool> {
    let mut consumers = vec![Vec::new(); nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for &input in inputs(node) {
            consumers[input].push(i);
        }
    }
    let mut path = vec![false; nodes.len()];
    let mut pending = vec![start];
    while let Some(i) = pending.pop() {
        if !std::mem::replace(&mut path[i], true) {
            pending.extend(&consumers[i]);
        }
    }
    pending.extend((0..nodes.len()).filter(|&i| path[i]));
    while let Some(i) = pending.pop() {
        for &input in inputs(&nodes[i]) {
            if !std::mem::replace(&mut path[input], true) {
                pending.push(input);
            }
        }
    }
    path
}
