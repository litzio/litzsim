use super::{Circuit, Document, Error, PinKind};
use crate::circuit::PartKind;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelWarning<'a> {
    pub code: &'static str,
    pub part_id: &'a str,
    pub text: &'a str,
    pub message: String,
}

#[derive(Default)]
pub(crate) struct Net<'a> {
    pub(crate) terminals: Vec<&'a str>,
    pub(crate) flow: super::facts::flow::SignalNet<'a>,
    labels: Vec<(&'a str, &'a str)>,
}

impl Net<'_> {
    pub(crate) fn describe_labels(&self, mut error: Error, use_label_target: bool) -> Error {
        if let Some(&(id, _)) = self.labels.first() {
            let labels = self
                .labels
                .iter()
                .map(|(id, text)| format!("{text:?} ({id})"))
                .collect::<Vec<_>>()
                .join(", ");
            error.message.push_str(&format!("; net labels: {labels}"));
            if use_label_target {
                error.target_id = Some(id.to_owned());
            }
        }
        error
    }
}

pub(crate) struct Connections<'a> {
    pub(crate) nets: BTreeMap<&'a str, Net<'a>>,
    pin_nets: BTreeMap<&'a str, &'a str>,
    drawn_to_resolved: BTreeMap<&'a str, &'a str>,
    pub(crate) warnings: Vec<LabelWarning<'a>>,
    pub(crate) label_groups: Vec<Vec<&'a str>>,
    pub(crate) label_counts: BTreeMap<&'a str, usize>,
}

/// Node identities in an expanded circuit. All resolved nets carrying a
/// ground terminal represent the same reference node, even across sheets.
pub(crate) struct ElectricalNodes<'a>(BTreeSet<&'a str>);

impl<'a> ElectricalNodes<'a> {
    pub(crate) fn has_ground(&self) -> bool {
        !self.0.is_empty()
    }

    /// Keep polarity here. A parallel load or capacitor may match either
    /// orientation, whereas a recorded voltage needs the actual sign.
    pub(super) fn terminals(
        &self,
        connections: &Connections<'a>,
        id: &str,
    ) -> Option<[Option<&'a str>; 2]> {
        let p = self.of_resolved_net(connections.net_of(&format!("{id}.p"))?);
        let n = self.of_resolved_net(connections.net_of(&format!("{id}.n"))?);
        (p != n).then_some([p, n])
    }

    /// The reference node is None; other nodes keep their resolved net ID.
    pub(crate) fn of_resolved_net(&self, net: &'a str) -> Option<&'a str> {
        (!self.0.contains(net)).then_some(net)
    }
}

impl<'a> Connections<'a> {
    pub(crate) fn net_of(&self, terminal: &str) -> Option<&'a str> {
        self.pin_nets.get(terminal).copied()
    }

    pub(super) fn resolved_net(&self, drawn: &str) -> Option<&Net<'a>> {
        Some(&self.nets[self.resolved_id(drawn)?])
    }

    pub(super) fn resolved_id(&self, drawn: &str) -> Option<&'a str> {
        self.drawn_to_resolved.get(drawn).copied()
    }

    pub(crate) fn electrical_nodes(&self, circuit: &Circuit) -> ElectricalNodes<'a> {
        ElectricalNodes(
            circuit
                .parts
                .iter()
                .filter(|(_, part)| part.kind.known() == Some(PartKind::Ground))
                .filter_map(|(id, _)| self.net_of(&format!("{id}.ref")))
                .collect(),
        )
    }

    pub(crate) fn signal_nets(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.drawn_to_resolved
            .iter()
            .filter_map(|(&drawn, resolved)| self.nets[resolved].flow.is_signal().then_some(drawn))
    }

    pub(super) fn validate(&self, circuit: &Circuit) -> Result<(), Error> {
        for net in self.nets.values() {
            circuit
                .validate_net(net.terminals.iter().copied())
                .map_err(|error| net.describe_labels(error, true))?;
        }
        Ok(())
    }
}

pub(super) fn read_text<'a>(id: &str, value: Option<&'a Value>) -> Result<&'a str, Error> {
    value
        .and_then(Value::as_str)
        .filter(|text| {
            !text.trim().is_empty()
                && !text
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
        })
        .ok_or_else(|| Error::invalid(id, "Label text must be a nonempty single line"))
}

pub(super) fn label_name(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Labels join only within one subcircuit block. Expanded IDs carry the
/// block's path before the last `/`; other IDs are at the top level.
fn label_scope(id: &str) -> &str {
    id.rsplit_once('/').map_or("", |(scope, _)| scope)
}

fn root(parents: &mut [usize], mut index: usize) -> usize {
    while parents[index] != index {
        parents[index] = parents[parents[index]];
        index = parents[index];
    }
    index
}

impl Circuit {
    pub(super) fn label_text(&self, id: &str) -> Result<&str, Error> {
        let part = self.require_part(id)?;
        if part.kind.known() != Some(PartKind::Label) {
            return Err(Error::invalid(id, "Expected a network label"));
        }
        read_text(id, part.parameters.get("text"))
    }

    /// Resolve the graph once for validation, drawing metadata and simulation.
    /// Representatives use the first file net ID to preserve solver ordering
    /// for circuits without labels.
    pub(crate) fn connections(&self) -> Connections<'_> {
        self.try_connections().expect("validated terminals")
    }

    /// An edit can read a wired block from an expanded import before validation.
    pub(crate) fn try_connections(&self) -> Result<Connections<'_>, Error> {
        let drawn: Vec<_> = self.nets.keys().map(String::as_str).collect();
        let mut parents: Vec<_> = (0..drawn.len()).collect();
        let by_pin: BTreeMap<_, _> = drawn
            .iter()
            .enumerate()
            .flat_map(|(i, &net)| self.nets[net].iter().map(move |pin| (pin.as_str(), i)))
            .collect();
        let mut labels: BTreeMap<(&str, String), Vec<_>> = BTreeMap::new();
        for (id, part) in self
            .parts
            .iter()
            .filter(|(_, part)| part.kind.known() == Some(PartKind::Label))
        {
            let text = part.parameters["text"].as_str().expect("validated label");
            let key = (label_scope(id), label_name(text));
            labels.entry(key).or_default().push((
                id.as_str(),
                text,
                by_pin.get(format!("{id}.p").as_str()).copied(),
            ));
        }

        let mut warnings = Vec::new();
        let mut label_groups = Vec::new();
        let mut label_counts = BTreeMap::new();
        for group in labels.values() {
            label_counts.extend(group.iter().map(|&(id, _, _)| (id, group.len())));
            if let [(id, text, _)] = group.as_slice() {
                warnings.push(LabelWarning {
                    code: "unpairedLabel",
                    part_id: id,
                    text,
                    message: format!("Label {text:?} ({id}) has no matching label"),
                });
            } else {
                label_groups.push(group.iter().map(|&(id, _, _)| id).collect());
            }
            let mut connected = group.iter().filter_map(|&(_, _, net)| net);
            if let Some(first) = connected.next() {
                for net in connected {
                    let a = root(&mut parents, first);
                    let b = root(&mut parents, net);
                    parents[a.max(b)] = a.min(b);
                }
            }
        }

        let mut nets = BTreeMap::<_, Net<'_>>::new();
        let mut drawn_to_resolved = BTreeMap::new();
        let mut pin_nets = BTreeMap::new();
        for (index, &drawn_net) in drawn.iter().enumerate() {
            let representative = drawn[root(&mut parents, index)];
            drawn_to_resolved.insert(drawn_net, representative);
            let net = nets.entry(representative).or_default();
            for terminal in &self.nets[drawn_net] {
                pin_nets.insert(terminal.as_str(), representative);
                let kind = self.require_pin(terminal)?;
                net.flow.add(terminal, kind);
                if kind != PinKind::NetLabel {
                    net.terminals.push(terminal);
                }
            }
        }
        for (id, text, index) in labels.into_values().flatten() {
            if let Some(index) = index {
                let representative = drawn[root(&mut parents, index)];
                nets.get_mut(representative)
                    .unwrap()
                    .labels
                    .push((id, text));
            }
        }
        Ok(Connections {
            nets,
            pin_nets,
            drawn_to_resolved,
            warnings,
            label_counts,
            label_groups,
        })
    }
}

impl Document {
    /// Whether the new text already names a different label group.
    pub fn label_rename_merges(&self, id: &str, text: &str) -> Result<bool, Error> {
        let new = label_name(text);
        Ok(label_name(self.0.label_text(id)?) != new
            && self.0.parts.values().any(|part| {
                part.kind.known() == Some(PartKind::Label)
                    && label_name(part.parameters["text"].as_str().expect("validated label")) == new
            }))
    }
}
