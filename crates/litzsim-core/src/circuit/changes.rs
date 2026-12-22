//! What differs between the inputs of two runs, for telling saved runs apart.

use super::{Circuit, Document, Part, Simulation};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// A circuit without its drawing: positions, routes and captions never count
/// as a change. There are no changes when the `simulation_revision`s are equal.
#[derive(Debug)]
pub struct RunInputs(Circuit);

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Variable,
    Parameter,
    /// A value a block gives to a variable of its definition.
    BlockVariable,
    /// The PWM a block gives to a clock input of its definition.
    ClockInput,
    Simulation,
    State,
    Recording,
    PartType,
    /// The definition a block uses.
    BlockDefinition,
    PartAdded,
    PartRemoved,
    DefinitionAdded,
    DefinitionRemoved,
    /// Which terminals are joined.
    Wiring,
    /// The same terminals are joined under other net IDs.
    NetIds,
}

/// One difference. A missing `from` or `to` means the older or newer circuit
/// has no such value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub kind: ChangeKind,
    /// The subcircuit definition containing the change.
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// A part ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The name of a variable, definition or clock input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A parameter or simulation setting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Value>,
}

impl Document {
    pub fn run_inputs(&self) -> RunInputs {
        RunInputs(self.simulation_inputs())
    }
}

impl RunInputs {
    /// Changes that turn `older` into this circuit: values first, then
    /// structure, the circuit before its definitions.
    pub fn changes_since(&self, older: &Self) -> Vec<Change> {
        let (old, new) = (&older.0, &self.0);
        let mut found = Found::default();
        found.simulation(&old.simulation, &new.simulation);
        found.sheet(&Sheet::top(old), &Sheet::top(new));
        for name in keys(&old.subcircuits, &new.subcircuits) {
            match (old.subcircuits.get(name), new.subcircuits.get(name)) {
                (Some(a), Some(b)) => {
                    found.scope = Some(name.clone());
                    found.sheet(
                        &Sheet(&a.variables, &a.parts, &a.nets),
                        &Sheet(&b.variables, &b.parts, &b.nets),
                    );
                    found.scope = None;
                }
                (before, _) => found.structure.push(Change {
                    name: Some(name.clone()),
                    ..found.change(match before {
                        Some(_) => ChangeKind::DefinitionRemoved,
                        None => ChangeKind::DefinitionAdded,
                    })
                }),
            }
        }
        found.values.append(&mut found.settings);
        found.values.append(&mut found.structure);
        found.values
    }
}

struct Sheet<'a>(
    &'a BTreeMap<String, Value>,
    &'a BTreeMap<String, Part>,
    &'a BTreeMap<String, Vec<String>>,
);

impl<'a> Sheet<'a> {
    fn top(circuit: &'a Circuit) -> Self {
        Self(&circuit.variables, &circuit.parts, &circuit.nets)
    }
}

#[derive(Default)]
struct Found {
    scope: Option<String>,
    values: Vec<Change>,
    settings: Vec<Change>,
    structure: Vec<Change>,
}

impl Found {
    fn change(&self, kind: ChangeKind) -> Change {
        Change {
            kind,
            scope: self.scope.clone(),
            id: None,
            name: None,
            key: None,
            from: None,
            to: None,
        }
    }

    fn simulation(&mut self, old: &Simulation, new: &Simulation) {
        let fields = |settings: &Simulation| match json!(settings) {
            Value::Object(fields) => fields.into_iter().collect::<BTreeMap<_, _>>(),
            _ => unreachable!("settings serialize as an object"),
        };
        for (key, from, to) in differences(&fields(old), &fields(new)) {
            self.settings.push(Change {
                key: Some(key),
                from,
                to,
                ..self.change(ChangeKind::Simulation)
            });
        }
    }

    fn sheet(&mut self, old: &Sheet<'_>, new: &Sheet<'_>) {
        for (name, from, to) in differences(old.0, new.0) {
            self.values.push(Change {
                name: Some(name),
                from,
                to,
                ..self.change(ChangeKind::Variable)
            });
        }
        for id in keys(old.1, new.1) {
            match (old.1.get(id), new.1.get(id)) {
                (Some(a), Some(b)) => self.part(id, a, b),
                (None, Some(part)) => self.structure.push(Change {
                    id: Some(id.clone()),
                    to: Some(json!(part.kind)),
                    ..self.change(ChangeKind::PartAdded)
                }),
                (Some(part), None) => self.structure.push(Change {
                    id: Some(id.clone()),
                    from: Some(json!(part.kind)),
                    ..self.change(ChangeKind::PartRemoved)
                }),
                (None, None) => unreachable!("key of either map"),
            }
        }
        if old.2 != new.2 {
            // Terminals are sorted within each net. A net of one terminal joins nothing.
            let joined = |nets: &BTreeMap<String, Vec<String>>| {
                nets.values()
                    .filter(|pins| pins.len() > 1)
                    .cloned()
                    .collect::<BTreeSet<_>>()
            };
            let kind = if joined(old.2) == joined(new.2) {
                ChangeKind::NetIds
            } else {
                ChangeKind::Wiring
            };
            self.structure.push(self.change(kind));
        }
    }

    fn part(&mut self, id: &str, old: &Part, new: &Part) {
        let values = |kind, from, to| Change {
            id: Some(id.into()),
            from,
            to,
            ..self.change(kind)
        };
        if old.kind != new.kind {
            let change = values(
                ChangeKind::PartType,
                Some(json!(old.kind)),
                Some(json!(new.kind)),
            );
            self.structure.push(change);
            return;
        }
        let mut found = Vec::new();
        if old.definition != new.definition {
            found.push(values(
                ChangeKind::BlockDefinition,
                old.definition.as_ref().map(|name| json!(name)),
                new.definition.as_ref().map(|name| json!(name)),
            ));
        }
        for (key, from, to) in differences(&old.parameters, &new.parameters) {
            found.push(if new.definition.is_some() {
                Change {
                    name: Some(key),
                    ..values(ChangeKind::BlockVariable, from, to)
                }
            } else {
                Change {
                    key: Some(key),
                    ..values(ChangeKind::Parameter, from, to)
                }
            });
        }
        for input in keys(&old.clock_inputs, &new.clock_inputs) {
            let [from, to] = [old, new].map(|part| part.clock_inputs.get(input));
            if from != to {
                found.push(Change {
                    name: Some(input.clone()),
                    ..values(
                        ChangeKind::ClockInput,
                        from.map(|pwm| json!(pwm)),
                        to.map(|pwm| json!(pwm)),
                    )
                });
            }
        }
        if old.state != new.state {
            found.push(values(
                ChangeKind::State,
                old.state.map(|state| json!(state)),
                new.state.map(|state| json!(state)),
            ));
        }
        if old.record != new.record {
            found.push(values(
                ChangeKind::Recording,
                Some(json!(old.record)),
                Some(json!(new.record)),
            ));
        }
        self.values.append(&mut found);
    }
}

fn keys<'a, T>(old: &'a BTreeMap<String, T>, new: &'a BTreeMap<String, T>) -> BTreeSet<&'a String> {
    old.keys().chain(new.keys()).collect()
}

fn differences(
    old: &BTreeMap<String, Value>,
    new: &BTreeMap<String, Value>,
) -> Vec<(String, Option<Value>, Option<Value>)> {
    keys(old, new)
        .into_iter()
        .map(|key| (key, old.get(key), new.get(key)))
        .filter(|(_, from, to)| from != to)
        .map(|(key, from, to)| (key.clone(), from.cloned(), to.cloned()))
        .collect()
}
