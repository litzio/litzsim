use super::clock_ref;
use super::connections::{label_name, read_text};
use super::library::unlimited;
use super::migration::{OldProducts, ends_at_moved};
use super::subcircuit::{in_definition, is_port, state_path};
use super::variables::{COEFFICIENT_KEYS, EXPRESSION, References, parameter_path, variable_path};
use super::{
    Caption, Circuit, Document, Error, InputList, Mirror, Part, PartState, Placement,
    RecordQuantity, SampleTiming, choice_parameter, numeric_parameter, part_definition, transfer,
};
use crate::circuit::PartKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub mod batch;
mod dependencies;
mod routes;
mod subcircuit;
pub use routes::RouteChange;
pub use subcircuit::{SubcircuitBundle, SubcircuitExport, SubcircuitSource};

/// Copy these fields from a current layout segment (scene coordinates).
#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SegmentSelector {
    pub terminals: [String; 2],
    pub from: [i64; 2],
    pub to: [i64; 2],
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::present"
    )]
    #[schemars(with = "String")]
    pub net_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub segment: SegmentSelector,
    pub grid: [i32; 2],
}

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Add {
        #[serde(rename = "type")]
        kind: String,
        /// The definition of a `subcircuit` block, from `subcircuits`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        definition: Option<String>,
        /// The PWM for each clock input the block's definition needs.
        #[serde(
            rename = "clockInputs",
            default,
            skip_serializing_if = "BTreeMap::is_empty",
            deserialize_with = "super::unique_map"
        )]
        clock_inputs: BTreeMap<String, String>,
        /// The operators a `multiply` block starts with, such as `*/` for a
        /// division. New blocks multiply two inputs when omitted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inputs: Option<String>,
        #[serde(default)]
        grid: Option<[i32; 2]>,
    },
    Paste {
        fragment: Fragment,
        grid: Option<[i32; 2]>,
        /// A new PWM for each one the fragment follows but does not contain,
        /// by the reference it had where it was copied. Required when the
        /// fragment comes from another sheet or file.
        #[serde(
            default,
            skip_serializing_if = "BTreeMap::is_empty",
            deserialize_with = "super::unique_map"
        )]
        clocks: BTreeMap<String, String>,
        /// The label the copy gave its file. A different one means another file.
        #[serde(
            rename = "documentId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        document_id: Option<String>,
    },
    /// Set the PWM a block on this sheet gives a clock input of its definition.
    /// Use a PWM on the sheet, a path into a block such as X2/PWM1, or in a
    /// definition one of its own clock inputs such as @sync. Null removes it.
    SetClockInput {
        id: String,
        input: String,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[schemars(required)]
        pwm: Option<String>,
    },
    /// Set one clock input on blocks anywhere in the file. Needed when an edit
    /// inside a definition adds a clock input: give every block in the error's
    /// `uses` a PWM, seen from the sheet that holds the block.
    AssignClockInput {
        input: String,
        /// PWM by block path, such as /parts/X1 or /subcircuits/Outer/parts/X1.
        #[serde(deserialize_with = "super::unique_map")]
        #[schemars(length(min = 1))]
        blocks: BTreeMap<String, String>,
    },
    /// Rename a clock input of the definition selected with --in, for its parts
    /// and for every block that uses it.
    RenameClockInput {
        name: String,
        #[serde(rename = "newName")]
        new_name: String,
    },
    /// Move the selected parts into a new definition and put one block in their place.
    CreateSubcircuit {
        #[schemars(length(min = 1))]
        ids: Vec<String>,
        name: String,
    },
    /// Copy the definition under a new name and point only this block to it.
    DetachSubcircuit {
        id: String,
        name: String,
    },
    /// Replace one top-level block with its contents, keeping nested blocks.
    ExpandSubcircuit {
        id: String,
    },
    /// Delete a file-level definition that has no remaining blocks.
    RemoveSubcircuit {
        name: String,
    },
    /// Import a named definition and its dependencies. Use replace to update an import.
    ImportSubcircuit {
        bundle: SubcircuitBundle,
        source: SubcircuitSource,
        #[serde(default)]
        replace: bool,
    },
    Move {
        id: String,
        grid: [i32; 2],
    },
    Rotate {
        id: String,
    },
    /// Rotate the selected parts 90° clockwise about their shared grid center.
    RotateGroup {
        #[schemars(length(min = 1))]
        ids: Vec<String>,
    },
    Mirror {
        id: String,
        axis: MirrorAxis,
    },
    /// Reflect the selected parts about a shared sheet axis.
    MirrorGroup {
        #[schemars(length(min = 1))]
        ids: Vec<String>,
        axis: MirrorAxis,
    },
    SetParameter {
        id: String,
        /// Parameter key from inspect's document.parts entry.
        key: String,
        /// A number or expression in numeric slots, or the documented structured value.
        /// Use soc on sampler with fixed, pwm, onCenter, offCenter or pwmSoc.
        /// frequency_Hz and phase_deg of a fixed soc also take expressions.
        /// Use sampleClock on pi, integrator, step or ramp with fixed or pwm, or null to clear.
        /// Use sampleClock pwmIsr only on pi. pwmSoc and pwmIsr refer to a digitalPwm.
        /// A pwm value names a PWM on the sheet, a PWM inside a block as X2/PWM1,
        /// or inside a definition one of its clock inputs as @sync.
        /// digitalPwm socEvent is "zero" or "prd"; shadowLoad is "zero", "prd" or "both".
        /// transferFunction expression takes a ratio in s and replaces the coefficient arrays.
        /// numerator and denominator take numbers or scalar expressions in descending
        /// powers of s and together replace expression. Numeric lists also accept text
        /// separated by spaces or commas. initialState takes numbers only, or null to clear.
        /// On a subcircuit block, key is a variable of its definition; the number or
        /// expression uses the variables where the block is placed, and null restores
        /// the definition's default.
        value: Value,
    },
    /// Change the text of all network labels with the same name as id.
    RenameLabelGroup {
        id: String,
        text: String,
    },
    /// Create or replace a variable with a number or expression.
    SetVariable {
        name: String,
        #[schemars(schema_with = "variable_value_schema")]
        value: Value,
    },
    /// Rename a variable and its direct references in the selected scope.
    RenameVariable {
        name: String,
        #[serde(rename = "newName")]
        new_name: String,
    },
    /// Delete a variable with no references in the final batch.
    RemoveVariable {
        name: String,
    },
    SetRecording {
        id: String,
        quantity: RecordQuantity,
        enabled: bool,
    },
    /// Exclude a part from simulation, bypass a supported kind, or restore it with null.
    SetState {
        id: String,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[schemars(required, schema_with = "state_value_schema")]
        state: Option<PartState>,
    },
    /// Show or hide a block's ID caption. Network labels keep their text.
    SetShowName {
        id: String,
        show: bool,
    },
    /// Show or hide a part's value caption. Only parts listed with a value label accept it.
    SetShowValue {
        id: String,
        show: bool,
    },
    /// Change a simulation setting.
    SetSimulation {
        /// timeStep_s, stopTime_s, outputStep_s or outputStart_s.
        key: String,
        /// Time in seconds (timeStep_s and outputStep_s also accept formulas).
        /// null removes outputStep_s (record every step) or outputStart_s (record from 0).
        value: Value,
    },
    /// Fix one file net. Supply exactly one of route and junctionGrid.
    #[schemars(extend("oneOf" = [{"required":["route"]},{"required":["junctionGrid"]}]))]
    SetNetRoute {
        #[serde(rename = "netId")]
        net_id: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "super::present"
        )]
        #[schemars(with = "crate::layout::RouteTree")]
        route: Option<crate::layout::RouteTree>,
        #[serde(
            rename = "junctionGrid",
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "super::present"
        )]
        #[schemars(with = "[i32;2]")]
        junction_grid: Option<[i32; 2]>,
    },
    /// Return this file net to automatic routing, dropping its bends too.
    ClearNetRoute {
        #[serde(rename = "netId")]
        net_id: String,
    },
    /// Reroute only the legs up to the neighboring terminals or junctions.
    MoveJunction {
        #[serde(rename = "netId")]
        net_id: String,
        #[serde(rename = "atGrid")]
        at_grid: [i32; 2],
        #[serde(rename = "toGrid")]
        to_grid: [i32; 2],
    },
    /// Move a horizontal segment along y or a vertical one along x.
    DragSegment {
        #[serde(rename = "netId")]
        net_id: String,
        segment: SegmentSelector,
        #[serde(rename = "deltaGrid")]
        delta_grid: i32,
    },
    Connect {
        a: String,
        b: String,
        /// Ordered grid points where the new wire must turn.
        #[serde(
            rename = "viaGrid",
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "super::present"
        )]
        #[schemars(with = "Vec<[i32;2]>")]
        via_grid: Option<Vec<[i32; 2]>>,
        #[serde(
            rename = "attachA",
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "super::present"
        )]
        #[schemars(with = "Attachment")]
        attach_a: Option<Box<Attachment>>,
        #[serde(
            rename = "attachB",
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "super::present"
        )]
        #[schemars(with = "Attachment")]
        attach_b: Option<Box<Attachment>>,
    },
    Disconnect {
        pin: String,
    },
    Delete {
        id: String,
    },
    /// Give a part a new ID, updating its terminals in `nets`, `layout`, `bends` and `routes`.
    Rename {
        id: String,
        #[serde(rename = "newId")]
        new_id: String,
    },
    /// Cut one wire segment from `layout` without inserting a part.
    RemoveBranch {
        terminals: [String; 2],
        from: [i64; 2],
        to: [i64; 2],
    },
    /// Cut one wire segment from `layout` and put a two-terminal part in series.
    InsertInBranch {
        #[serde(rename = "type")]
        kind: String,
        /// Copy from layout's segments. For an ammeter, positive current flows
        /// from terminals[0] (pin p) toward terminals[1] (pin n).
        terminals: [String; 2],
        /// The segment's scene coordinates `from` and `to` from layout.
        from: [i64; 2],
        to: [i64; 2],
    },
}

/// A circuit fragment as a JSON object.
#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fragment {
    format: FragmentFormat,
    version: u32,
    #[serde(
        default,
        deserialize_with = "super::unique_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    variables: BTreeMap<String, Value>,
    #[serde(
        default,
        deserialize_with = "super::unique_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    subcircuits: BTreeMap<String, super::subcircuit::Subcircuit>,
    /// File and sheet for definition reuse and PWM references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<FragmentOrigin>,
    #[serde(deserialize_with = "super::unique_map")]
    parts: BTreeMap<String, FragmentPart>,
    nets: Vec<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "super::unique_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    routes: BTreeMap<String, crate::layout::RouteTree>,
    #[serde(default, rename = "partialNets", skip_serializing_if = "Vec::is_empty")]
    partial_nets: Vec<usize>,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct FragmentOrigin {
    /// A label for the file, chosen by the caller that copied it.
    #[serde(
        rename = "documentId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    document_id: Option<String>,
    /// The definition that held the parts; absent at the top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    definition: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, Serialize)]
enum FragmentFormat {
    #[serde(rename = "litzsim-fragment")]
    Circuit,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
struct FragmentPart {
    part: Part,
    placement: Placement,
}

impl Fragment {
    /// v4 numbers the inputs of multiply blocks. Earlier fragments can hold the
    /// separate multiply and divide blocks of a v27 circuit. v5 has the terminals
    /// of a v29 circuit. v6 carries variable sources and definition bodies.
    const VERSION: u32 = 6;

    /// Label the file the parts were copied from, so that pasting them in
    /// another file cannot follow an unrelated PWM of the same name.
    pub fn from_document(mut self, id: Option<String>) -> Self {
        if let Some(origin) = &mut self.origin {
            origin.document_id = id;
        }
        self
    }

    /// PWMs the fragment follows but does not contain, with their followers.
    fn outside_clocks(&self) -> impl Iterator<Item = (&str, &str)> {
        self.parts.iter().flat_map(|(id, entry)| {
            entry
                .part
                .clock_references()
                .filter(|reference| {
                    clock_ref::head(reference).is_none_or(|head| !self.parts.contains_key(head))
                })
                .map(move |reference| (id.as_str(), reference))
        })
    }

    /// The fragment in today's version, checked against what its own could hold.
    fn upgraded(&self) -> Result<Cow<'_, Self>, Error> {
        let supported = match self.version {
            1 => self.routes.is_empty() && self.partial_nets.is_empty() && self.origin.is_none(),
            2 => self.origin.is_none(),
            3..=5 => true,
            Self::VERSION => return Ok(Cow::Borrowed(self)),
            _ => false,
        };
        if !supported || !self.variables.is_empty() || !self.subcircuits.is_empty() {
            return Err(Error::invalid(
                "fragment",
                "unsupported circuit fragment version",
            ));
        }
        let mut fragment = self.clone();
        fragment.version = Self::VERSION;
        if self.version == 5 {
            return Ok(Cow::Owned(fragment));
        }
        if self.version < 4 {
            let parts = fragment.parts.iter_mut();
            let old = OldProducts::merge(parts.map(|(id, entry)| (id, &mut entry.part)))?;
            for terminal in fragment.nets.iter_mut().flatten() {
                old.rename(terminal)?;
            }
            for route in fragment.routes.values_mut() {
                old.rename_keys(&mut route.pins)?;
            }
        }
        let Self { parts, routes, .. } = &mut fragment;
        routes.retain(|_, tree| {
            !ends_at_moved(tree.pins.keys(), |id| {
                parts.get(id).map(|entry| &entry.part)
            })
        });
        Ok(Cow::Owned(fragment))
    }

    pub fn from_text(text: &str) -> Result<Self, Error> {
        serde_json::from_str(text)
            .map_err(|_| Error::new("invalidFragment", "Expected a LitzSim circuit fragment"))
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("serializable circuit fragment")
    }
}

pub fn copy(document: &Document, part_ids: &[String]) -> Result<Fragment, Error> {
    if part_ids.is_empty() {
        return Err(Error::invalid(
            "fragment",
            "Select at least one part to copy",
        ));
    }
    let circuit = &document.0;
    let parts: BTreeMap<_, _> = part_ids
        .iter()
        .map(|id| {
            Ok((
                id.clone(),
                FragmentPart {
                    part: circuit.require_part(id)?.clone(),
                    placement: circuit.layout.get(id).copied().unwrap_or_default(),
                },
            ))
        })
        .collect::<Result<_, Error>>()?;
    let mut nets = Vec::new();
    let mut routes = BTreeMap::new();
    let mut partial_nets = Vec::new();
    for (id, pins) in &circuit.nets {
        let selected: Vec<_> = pins
            .iter()
            .filter(|pin| {
                pin.split_once('.')
                    .is_some_and(|(id, _)| parts.contains_key(id))
            })
            .cloned()
            .collect();
        if selected.len() < 2 {
            continue;
        }
        if let Some(tree) = circuit.routes.get(id) {
            if selected.len() == pins.len() {
                routes.insert(nets.len().to_string(), tree.clone());
            } else {
                partial_nets.push(nets.len());
            }
        }
        nets.push(selected);
    }
    let mut fragment = Fragment {
        format: FragmentFormat::Circuit,
        version: Fragment::VERSION,
        origin: None,
        variables: BTreeMap::new(),
        subcircuits: BTreeMap::new(),
        routes,
        partial_nets,
        parts,
        nets,
    };
    fragment.collect_dependencies(circuit)?;
    if !fragment.subcircuits.is_empty()
        || !fragment.variables.is_empty()
        || fragment.outside_clocks().next().is_some()
    {
        fragment.origin = Some(FragmentOrigin {
            document_id: None,
            definition: circuit.scope.as_ref().map(|scope| scope.name.clone()),
        });
    }
    Ok(fragment)
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MirrorAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy)]
enum LayoutTransform {
    Rotate,
    Mirror(MirrorAxis),
}

impl LayoutTransform {
    fn offset(self, [x, y]: [i64; 2]) -> [i64; 2] {
        match self {
            Self::Rotate => [-y, x],
            Self::Mirror(MirrorAxis::Horizontal) => [-x, y],
            Self::Mirror(MirrorAxis::Vertical) => [x, -y],
        }
    }

    fn orient(self, position: &mut Placement) {
        use MirrorAxis::{Horizontal, Vertical};
        position.mirror = match self {
            Self::Rotate => {
                position.rotation = Some((position.rotation.unwrap_or_default() + 90) % 360);
                // The reflection is expressed in sheet axes, so rotate its axis too.
                match position.mirror {
                    Some(Mirror::Horizontal) => Some(Mirror::Vertical),
                    Some(Mirror::Vertical) => Some(Mirror::Horizontal),
                    other => other,
                }
            }
            Self::Mirror(axis) => match (position.mirror, axis) {
                (None, Horizontal) => Some(Mirror::Horizontal),
                (None, Vertical) => Some(Mirror::Vertical),
                (Some(Mirror::Horizontal), Vertical) | (Some(Mirror::Vertical), Horizontal) => {
                    Some(Mirror::Both)
                }
                (Some(Mirror::Horizontal), Horizontal) | (Some(Mirror::Vertical), Vertical) => None,
                (Some(Mirror::Both), _) => unreachable!("normalized mirror"),
            },
        };
        position.normalize_orientation();
    }
}

/// Whether some variable can be set to `value`. Like the two below, this checks a
/// recorded edit without its circuit: only the form, not the formula or range.
pub fn is_variable_value(value: &Value) -> bool {
    value.is_number() || value.is_string()
}

/// Whether some part's parameter `key` can be set to `value`.
pub fn is_parameter_value(key: &str, value: &Value) -> bool {
    match value {
        Value::Null | Value::Number(_) | Value::String(_) => true,
        Value::Bool(_) => false,
        Value::Array(items) => {
            (COEFFICIENT_KEYS.contains(&key) && items.iter().all(is_variable_value))
                || (key == transfer::INITIAL_STATE && items.iter().all(Value::is_number))
        }
        Value::Object(_) => {
            let mut value = value.clone();
            for &(owner, field, default) in PartKind::Sampler.definition().fields {
                if owner == key
                    && let Some(source @ Value::String(_)) = value.get_mut(field)
                {
                    *source = default.into();
                }
            }
            matches!(key, "soc" | "sampleClock") && SampleTiming::read("", key, &value).is_ok()
        }
    }
}

/// Whether the simulation setting `key` can be set to `value`.
pub fn is_simulation_value(key: &str, value: &Value) -> bool {
    match key {
        "timeStep_s" | "outputStep_s" => value.is_number() || value.is_string(),
        "stopTime_s" | "outputStart_s" => value.is_number(),
        _ => false,
    }
}

fn variable_value_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "type": ["number", "string"] })
}

fn state_value_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    Option::<PartState>::json_schema(generator)
}

/// The UTF-8 JSON array accepted by both file and in-memory batch editing.
pub fn operation_schema() -> Value {
    let mut schema = schemars::schema_for!(Vec<Operation>).to_value();
    schema["examples"] = serde_json::json!([
        [
            {"op":"setVariable", "name":"f_c", "value":"2k"},
            {"op":"setParameter", "id":"TF1", "key":"expression", "value":"f_c/(s+f_c)"},
        ],
        [
            {"op":"setParameter", "id":"L1", "key":"dcr_ohm", "value":0.1},
            {"op":"setParameter", "id":"Q1", "key":"onResistance_ohm", "value":0.05},
            {"op":"setParameter", "id":"Q1", "key":"bodyDiodeForwardVoltage_V", "value":0.7},
            {"op":"setParameter", "id":"D1", "key":"onResistance_ohm", "value":0.05},
            {"op":"setParameter", "id":"D1", "key":"forwardVoltage_V", "value":0.7},
        ],
        [{"op":"setNetRoute","netId":"Duty1","junctionGrid":[34,33]}],
        [{"op":"moveJunction","netId":"Duty1","atGrid":[34,33],"toGrid":[35,33]}],
        [{"op":"dragSegment","netId":"Duty1","deltaGrid":1,"segment":{
            "from":[1088,960],"to":[1088,1056],"terminals":["Cmp1H_inner.plus","Cmp1L_inner.minus"]
        }}],
        [{"op":"disconnect","pin":"Q1.g"},{"op":"connect","a":"PWM.out","b":"Q1.g","viaGrid":[[7,4],[7,3]]}],
        [{"op":"clearNetRoute","netId":"Duty1"}],
        [{"op":"removeVariable", "name":"unused"}],
        [{"op":"add", "type":"multiply", "inputs":"**/", "grid":[8,5]}],
        [{"op":"renameLabelGroup", "id":"LABEL1", "text":"Gate"}],
        [{"op":"rotateGroup", "ids":["PI_I", "PI_V"]}],
        [{"op":"mirrorGroup", "ids":["PI_I", "PI_V"], "axis":"horizontal"}],
        [{"op":"setState", "id":"TF1", "state":"bypassed"}],
        [{"op":"setState", "id":"X2", "state":"disabled"}, {"op":"setState", "id":"Rload", "state":null}],
        [Operation::SetParameter {
            id: "C1".into(),
            key: "capacitance_F".into(),
            value: serde_json::json!(0.000002),
        }],
        [Operation::SetParameter {
            id: "ZOH_V".into(),
            key: "soc".into(),
            value: serde_json::json!({"mode": "fixed", "frequency_Hz": 10_000, "phase_deg": 0}),
        }],
        [Operation::SetParameter {
            id: "PI_I".into(),
            key: "sampleClock".into(),
            value: serde_json::json!({"mode": "pwm", "pwm": "PWM", "position": 0}),
        }],
        [
            Operation::SetParameter {
                id: "DPWM1".into(),
                key: "shadowLoad".into(),
                value: serde_json::json!("prd"),
            },
            Operation::SetParameter {
                id: "ZOH_V".into(),
                key: "soc".into(),
                value: serde_json::json!({"mode": "pwmSoc", "pwm": "DPWM1"}),
            },
            Operation::SetParameter {
                id: "PI_V".into(),
                key: "sampleClock".into(),
                value: serde_json::json!({"mode": "pwmIsr", "pwm": "DPWM1"}),
            },
        ],
        [
            Operation::SetParameter {
                id: "TF1".into(),
                key: "numerator".into(),
                value: serde_json::json!([1, 0]),
            },
            Operation::SetParameter {
                id: "TF1".into(),
                key: "denominator".into(),
                value: serde_json::json!([1, 0, 98696.044]),
            },
        ],
        [
            Operation::Add {
                kind: "sin".into(),
                definition: None,
                clock_inputs: BTreeMap::new(),
                inputs: None,
                grid: Some([3, 3]),
            },
            Operation::Add {
                kind: "cos".into(),
                definition: None,
                clock_inputs: BTreeMap::new(),
                inputs: None,
                grid: Some([3, 7]),
            },
            Operation::Add {
                kind: "atan2".into(),
                definition: None,
                clock_inputs: BTreeMap::new(),
                inputs: None,
                grid: Some([8, 5]),
            },
            Operation::Connect {
                a: "SIN1.out".into(),
                b: "ATAN21.y".into(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            },
            Operation::Connect {
                a: "COS1.out".into(),
                b: "ATAN21.x".into(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            },
        ],
        // Drive the low-side switch with the inverted high-side PWM.
        [
            Operation::Add {
                kind: "not".into(),
                definition: None,
                clock_inputs: BTreeMap::new(),
                inputs: None,
                grid: Some([13, 15]),
            },
            Operation::Disconnect { pin: "Q2.g".into() },
            Operation::Connect {
                a: "PWM.out".into(),
                b: "NOT1.in".into(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            },
            Operation::Connect {
                a: "NOT1.out".into(),
                b: "Q2.g".into(),
                via_grid: None,
                attach_a: None,
                attach_b: None,
            },
        ],
        [Operation::InsertInBranch {
            kind: "ammeter".into(),
            terminals: ["V1.p".into(), "R1.p".into()],
            from: [0, 32],
            to: [96, 32],
        }],
        // A block of definition CurrentLoop, then its parameter Kp back to the default.
        [
            {"op":"add", "type":"subcircuit", "definition":"CurrentLoop", "grid":[20, 24]},
            {"op":"setParameter", "id":"X1", "key":"Kp", "value":"Kp_i"},
        ],
        [{"op":"setParameter", "id":"X1", "key":"Kp", "value":null}],
        // Record every step from the start again.
        [
            {"op":"setSimulation", "key":"outputStep_s", "value":null},
            {"op":"setSimulation", "key":"outputStart_s", "value":null},
        ],
        [{"op":"createSubcircuit", "ids":["ZOH_V","REF","ERR","PI_V","DPWM1"], "name":"Controller"}],
        // Only the controller moves; X1 gets clock input sync and keeps following DPWM1.
        [{"op":"createSubcircuit", "ids":["ZOH_V","REF","ERR","PI_V"], "name":"Regulator"}],
        // A block of a definition with a clock input, then the same input on a PWM inside block X2.
        [{"op":"add", "type":"subcircuit", "definition":"Regulator", "clockInputs":{"sync":"DPWM1"}, "grid":[20, 24]}],
        [{"op":"setClockInput", "id":"X1", "input":"sync", "pwm":"X2/DPWM1"}],
        [{"op":"setParameter", "id":"ZOH_V", "key":"soc", "value":{"mode":"pwmSoc", "pwm":"X2/DPWM1"}}],
        // With --in Regulator: a new clock input for a part, and its PWM on every block.
        [
            {"op":"setParameter", "id":"ZOH_V", "key":"soc", "value":{"mode":"pwmSoc", "pwm":"@adc"}},
            {"op":"assignClockInput", "input":"adc", "blocks":{"/parts/X1":"DPWM1", "/subcircuits/Outer/parts/X3":"@sync"}},
        ],
        [{"op":"renameClockInput", "name":"sync", "newName":"adc"}],
        [{"op":"detachSubcircuit", "id":"X1", "name":"CurrentLoopCopy"}],
        [{"op":"expandSubcircuit", "id":"X1"}],
        [{"op":"removeSubcircuit", "name":"CurrentLoop"}],
        [{
            "op":"importSubcircuit",
            "bundle":{"Meter":{"parts":{"VM1":{"type":"voltmeter","parameters":{}}},"nets":{},"layout":{}}},
            "source":{"file":"meter.litzsim","definition":"Meter"},
            "replace":false
        }],
    ]);
    schema
}

#[derive(Debug, Serialize)]
pub struct EditResult {
    pub document: Document,
    pub receipt: Receipt,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub before_revision: String,
    pub after_revision: String,
    pub created: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
    /// Names of variables added, replaced or removed.
    pub changed_variables: Vec<String>,
    /// Surviving parts with changed evaluated parameters or references to changed variables.
    pub affected_parts: Vec<String>,
    pub nets: BTreeMap<String, NetChange>,
    pub route_changes: Vec<RouteChange>,
    /// Surviving parts with a new ID, as old ID → new ID.
    pub renamed: BTreeMap<String, String>,
    /// Voltage sources whose two terminals share one net after, but not before.
    pub shorted_sources: Vec<String>,
    /// Additional changes, including partial copies returned to automatic routing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<Notice>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub target_id: String,
    /// One-based position in the operation batch.
    pub operation: usize,
    pub message: String,
    #[serde(flatten)]
    pub dependency: Option<dependencies::DependencyNotice>,
}

#[derive(Debug, Serialize)]
pub struct NetChange {
    pub before: Option<Vec<String>>,
    pub after: Option<Vec<String>>,
}

pub fn apply(
    document: &Document,
    expected_revision: &str,
    ops: &[Operation],
) -> Result<EditResult, Error> {
    apply_in(document, expected_revision, ops, None)
}

fn apply_batch(
    document: &Document,
    expected_revision: &str,
    ops: &[Operation],
    edits: &mut EditPaths,
) -> Result<EditResult, Error> {
    let before = check_revision(document, expected_revision)?;
    let mut next = document.clone();
    // Current ID → original ID, only for surviving parts from before the batch.
    let mut origins: BTreeMap<&str, &str> = document
        .0
        .parts
        .keys()
        .map(|id| (id.as_str(), id.as_str()))
        .collect();
    let mut rerouted = BTreeSet::<String>::new();
    let mut nested = BTreeMap::new();
    let mut notices = Vec::new();
    let mut yielded = routes::Yielded::default();
    if let Some(scope) = &document.0.scope {
        edits.moved = document
            .0
            .parts
            .keys()
            .map(|id| (id.clone(), id.clone()))
            .collect();
        edits.inputs = document.0.needed_clock_inputs(&scope.name);
    }
    let deletions: BTreeMap<&str, usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| match op {
            Operation::Delete { id } => Some((id.as_str(), index)),
            _ => None,
        })
        .collect();
    let mut remaining = ops.iter().enumerate().peekable();
    while let Some((index, op)) = remaining.next() {
        // Resolve IDs against this step, including ports renamed twice in one batch.
        let port_edit = next.0.scope.is_some() && next.0.edits_ports(op);
        if port_edit {
            edits.port_edit = Some(index);
        }
        let direct = match op {
            Operation::MoveJunction { .. } | Operation::DragSegment { .. } => true,
            Operation::Connect {
                via_grid,
                attach_a,
                attach_b,
                ..
            } => via_grid.is_some() || attach_a.is_some() || attach_b.is_some(),
            _ => false,
        };
        let previous = (direct
            || !next.0.routes.is_empty()
            || match op {
                Operation::ImportSubcircuit { .. }
                | Operation::ExpandSubcircuit { .. }
                | Operation::CreateSubcircuit { .. } => true,
                Operation::Paste { fragment, .. } => {
                    !fragment.routes.is_empty() || !fragment.subcircuits.is_empty()
                }
                _ => false,
            })
        .then(|| routing_view(&next, document, &origins));
        let mut last = index;
        let mut changed_blocks = false;
        let mut expanded = Vec::new();
        let mut fold = subcircuit::Fold::default();
        let result = match op {
            Operation::Move { .. } if previous.is_some() => {
                next.0.apply(op).map_err(|e| operation_failed(e, index))?;
                while let Some((i, movement)) =
                    remaining.next_if(|(_, op)| matches!(op, Operation::Move { .. }))
                {
                    next.0.apply(movement).map_err(|e| operation_failed(e, i))?;
                    if next.0.scope.is_some() && next.0.edits_ports(movement) {
                        edits.port_edit = Some(i);
                    }
                    last = i;
                }
                Ok(())
            }
            Operation::SetNetRoute {
                net_id,
                route,
                junction_grid,
            } => {
                let routing = previous.unwrap_or_else(|| routing_view(&next, document, &origins));
                next.0
                    .set_route(routing, net_id, route.as_ref(), *junction_grid)
                    .map_err(|e| operation_failed(e, index))?;
                yielded.forget(&next.0, net_id);
                let pins = &next.0.nets[net_id];
                rerouted.retain(|p| !pins.contains(p));
                if junction_grid.is_some() {
                    rerouted.extend(pins.iter().cloned());
                }
                continue;
            }
            Operation::MoveJunction { .. } | Operation::DragSegment { .. } => Ok(()),
            Operation::ClearNetRoute { net_id } => next.0.clear_route(net_id).map(|()| {
                rerouted.retain(|p| !next.0.nets[net_id].contains(p));
            }),
            Operation::RemoveBranch { .. } => {
                // All consecutive wire selections refer to the same drawn layout.
                let cuts = std::iter::once((index, op)).chain(std::iter::from_fn(|| {
                    remaining.next_if(|(_, op)| matches!(op, Operation::RemoveBranch { .. }))
                }));
                let routing = routing_view(&next, document, &origins);
                remove_branches(&mut next.0, &routing, cuts)?;
                Ok(())
            }
            Operation::InsertInBranch {
                kind,
                terminals,
                from,
                to,
            } => {
                let routing = previous.unwrap_or_else(|| routing_view(&next, document, &origins));
                let id = insert_in_branch(&mut next.0, &routing, kind, terminals, *from, *to)
                    .map_err(|e| operation_failed(e, index))?;
                if !routing.0.routes.is_empty() {
                    let mut view = routing_view(&next, document, &origins);
                    routes::place_insert(&routing, &mut view, op, &id, &mut yielded)
                        .map_err(|e| operation_failed(e, index))?;
                    *next.0.layout.get_mut(&id).unwrap() = view.0.layout[&id];
                    next.0.routes = view.0.routes;
                }
                continue;
            }
            Operation::Paste {
                fragment,
                grid,
                clocks,
                document_id,
            } => next
                .0
                .paste(
                    fragment,
                    *grid,
                    clocks,
                    document_id.as_deref(),
                    index,
                    &mut notices,
                )
                .map(|(ids, changed)| {
                    changed_blocks = changed;
                    edits.pasted.extend(ids.into_iter().map(|id| (id, index)));
                }),
            Operation::CreateSubcircuit { ids, name } => {
                next.create_subcircuit(ids, name).map(|folded| {
                    fold = folded;
                    for place in edits.moved.values_mut() {
                        let head = clock_ref::head(place).expect("part path");
                        if ids.iter().any(|id| id == head) {
                            let inner = fold.selected_names.get(head).map_or(head, String::as_str);
                            let inner = clock_ref::with_head(place, inner);
                            *place = format!("{}/{inner}", fold.block);
                        }
                    }
                    for id in ids {
                        origins.remove(id.as_str());
                        edits.parts.remove(id);
                        edits.pasted.remove(id);
                        edits.enabled.remove(id);
                    }
                })
            }
            Operation::ImportSubcircuit {
                bundle,
                source,
                replace,
            } => {
                let changed = next
                    .0
                    .import_subcircuit(bundle, source, *replace)
                    .map_err(|e| operation_failed(e, index))?;
                if *replace {
                    edits.imported = Some(index);
                }
                let previous = previous.expect("import has a routing view");
                if !changed.is_empty()
                    && [&previous.0, &next.0].iter().any(|sheet| {
                        !sheet.routes.is_empty()
                            || sheet.subcircuits.values().any(|d| !d.routes.is_empty())
                    })
                {
                    // Validate even a raw bundle before indexing its terminals.
                    next.0
                        .validate_batch_state(true)
                        .and_then(|()| next.0.validate_definitions(true))
                        .map_err(|e| operation_failed(e, index))?;
                    let mut view = routing_view(&next, document, &origins);
                    routes::check_instances(
                        &previous,
                        &mut view,
                        &changed,
                        None,
                        &mut rerouted,
                        &mut nested,
                        None,
                    )
                    .map_err(|e| operation_failed(e, index))?;
                    next.0.routes = view.0.routes;
                    next.0.subcircuits = view.0.subcircuits;
                }
                continue;
            }
            Operation::ExpandSubcircuit { id } => next
                .0
                .expand_subcircuit(
                    id,
                    previous.as_ref().expect("expansion has a routing view"),
                    |trial| routing_view(trial, document, &origins),
                )
                .map(|pieces| {
                    expanded = pieces;
                    origins.remove(id.as_str());
                    edits.parts.remove(id);
                    edits.pasted.remove(id);
                    edits.enabled.remove(id);
                }),
            Operation::Rename { id, new_id } => next.0.rename(id, new_id).map(|()| {
                for place in edits.moved.values_mut() {
                    if clock_ref::head(place) == Some(id) {
                        *place = clock_ref::with_head(place, new_id);
                    }
                }
                if let Some(index) = edits.clocks.remove(id) {
                    edits.clocks.insert(new_id.clone(), index);
                }
                if !rerouted.is_empty() {
                    rerouted = std::mem::take(&mut rerouted)
                        .into_iter()
                        .map(|pin| match pin.split_once('.') {
                            Some((part, name)) if part == id => format!("{new_id}.{name}"),
                            _ => pin,
                        })
                        .collect();
                }
                if let Some(origin) = origins.remove(id.as_str()) {
                    origins.insert(new_id, origin);
                }
                if let Some(index) = edits.pasted.remove(id) {
                    edits.pasted.insert(new_id.clone(), index);
                }
                if let Some(index) = edits.enabled.remove(id) {
                    edits.enabled.insert(new_id.clone(), index);
                }
                if let Some(parameters) = edits.parts.remove(id) {
                    edits.parts.insert(new_id.clone(), parameters);
                }
            }),
            Operation::Disconnect { pin } => next.0.apply(op).map(|()| {
                rerouted.remove(pin);
            }),
            Operation::Add {
                definition: Some(_),
                ..
            } => {
                let id = next_id("X", &next.0.parts);
                next.0.apply(op).map(|()| {
                    edits.clocks.insert(id, index);
                })
            }
            Operation::SetClockInput { id, input, pwm } => {
                next.0.set_clock_input(id, input, pwm.as_deref()).map(|()| {
                    edits.clocks.insert(id.clone(), index);
                })
            }
            // A definition cannot reach the blocks around it. Its caller
            // assigns them once the edited body is back in the file.
            Operation::AssignClockInput { input, blocks } => {
                if next.0.scope.is_some() {
                    edits.assignments.push(index);
                    Ok(())
                } else {
                    next.0.assign_clock_input(input, blocks)
                }
            }
            Operation::RenameClockInput { name, new_name } => {
                next.0.rename_clock_input(name, new_name).map(|()| {
                    // Follow the name the enclosing blocks still use.
                    if edits.inputs.remove(name) {
                        edits.inputs.insert(new_name.clone());
                    }
                })
            }
            Operation::Delete { id } => {
                let users: Vec<_> = next
                    .0
                    .clock_users(id)
                    .into_iter()
                    .filter(|user| deletions.get(user).is_none_or(|&later| later < index))
                    .collect();
                if users.is_empty() {
                    next.0.apply(op)
                } else {
                    Err(Circuit::clock_in_use(id, &users))
                }
            }
            .map(|()| {
                edits.moved.retain(|part, place| {
                    let kept = clock_ref::head(place) != Some(id);
                    if !kept {
                        edits.deleted.insert(part.clone(), id.clone());
                    }
                    kept
                });
                edits.clocks.remove(id);
                rerouted.retain(|p| !p.split_once('.').is_some_and(|(part, _)| part == id));
                origins.remove(id.as_str());
                edits.parts.remove(id);
                edits.pasted.remove(id);
                edits.enabled.remove(id);
            }),
            Operation::SetParameter { id, key, .. } => next.0.apply(op).map(|()| {
                edits
                    .parts
                    .entry(id.clone())
                    .or_default()
                    .insert(key.clone(), index);
            }),
            Operation::SetState { id, state: None } => next.0.apply(op).map(|()| {
                edits.enabled.insert(id.clone(), index);
            }),
            Operation::RenameVariable { name, new_name } => {
                next.0.rename_variable(name, new_name).map(|()| {
                    if let Some(origin) = edits.variables.remove(name) {
                        edits.variables.insert(new_name.clone(), origin);
                    }
                })
            }
            Operation::SetVariable { name, .. } | Operation::RemoveVariable { name } => {
                next.0.apply(op).map(|()| {
                    edits.variables.insert(name.clone(), index);
                })
            }
            Operation::SetSimulation { key, .. } => next.0.apply(op).map(|()| {
                edits.simulation.insert(format!("/simulation/{key}"), index);
            }),
            _ => next.0.apply(op),
        };
        result.map_err(|error| operation_failed(error, index))?;
        let routed = previous.as_ref().is_some_and(|previous| {
            direct
                || !previous.0.routes.is_empty()
                || !next.0.routes.is_empty()
                || !expanded.is_empty()
        });
        if let (Some(previous), Operation::CreateSubcircuit { name, .. }) = (&previous, op) {
            let mut view = routing_view(&next, document, &origins);
            if routed {
                // The port order controls both drawings. Commit the first
                // candidate that routes the definition and its new block.
                let (inside, outside) = view
                    .route_fold(previous, name, &fold, &mut yielded)
                    .map_err(|e| operation_failed(e, index))?;
                nested.insert(name.clone(), inside);
                rerouted.extend(outside);
            } else {
                view.settle_fold(previous, name, &fold)
                    .map_err(|e| operation_failed(e, index))?;
            }
            next.0
                .layout
                .insert(fold.block.clone(), view.0.layout[&fold.block]);
            view.check_joined(name, fold)
                .map_err(|e| operation_failed(e, index))?;
            next.0.subcircuits = view.0.subcircuits;
            next.0.scope = view.0.scope;
            next.0.refresh_blocks();
            next.0.bends = view.0.bends;
            next.0.routes = view.0.routes;
            continue;
        }
        if changed_blocks {
            let mut view = routing_view(&next, document, &origins);
            notices.extend(
                routes::route_paste(
                    previous.as_ref().expect("paste with definitions"),
                    &mut view,
                    index + 1,
                )
                .map_err(|e| operation_failed(e, index))?,
            );
            next.0.routes = view.0.routes;
            continue;
        }
        if let Some(previous) = previous
            && routed
        {
            let mut view = routing_view(&next, document, &origins);
            let can_yield = port_edit
                || matches!(
                    op,
                    Operation::Move { .. }
                        | Operation::Rotate { .. }
                        | Operation::Mirror { .. }
                        | Operation::RotateGroup { .. }
                        | Operation::MirrorGroup { .. }
                        | Operation::ExpandSubcircuit { .. }
                );
            let edit = match op {
                Operation::Add { .. } if !port_edit => routes::RouteEdit::UnconnectedPart,
                Operation::Delete { .. } if !port_edit && previous.0.nets == view.0.nets => {
                    routes::RouteEdit::UnconnectedPart
                }
                Operation::Rename { id, new_id } => routes::RouteEdit::Rename(id, new_id),
                _ => routes::RouteEdit::Other,
            };
            routes::route_edit(
                &previous,
                &mut view,
                edit,
                if can_yield {
                    routes::Routing::Yield(&mut yielded)
                } else {
                    routes::Routing::Strict
                },
                &mut rerouted,
                |sheet, pins, skip| {
                    if matches!(op, Operation::ExpandSubcircuit { .. }) {
                        routes::rebuild(sheet, expanded.clone(), pins, skip)
                    } else {
                        routes::adapt(&previous, sheet, op, pins, skip)
                    }
                },
                |error, part| {
                    let movement = ops[index..=last].iter().rposition(
                        |op| matches!(op, Operation::Move { id, .. } if Some(id.as_str()) == part),
                    );
                    operation_failed(error, movement.map_or(last, |offset| index + offset))
                },
            )?;
            next.0.routes = view.0.routes;
            next.0.bends = view.0.bends;
        }
    }
    let references = next.0.references();
    edits.check_removals(&next.0, &references)?;
    notices.extend(edits.clear_obsolete_initial_states(&mut next.0));
    next.refresh_projection()
        .and_then(|()| next.numeric().0.validate())
        .map_err(|error| edits.attribute(error, &references))?;
    let mut receipt = receipt(document, &next, before, &origins);
    receipt.notices = notices;
    yielded.report(&mut receipt.route_changes, &document.0, &next.0);
    routes::record_pins(&mut receipt.route_changes, &next.0, &rerouted, &nested);
    Ok(EditResult {
        receipt,
        document: next,
    })
}

/// Apply a batch to the body and variables of definition `scope`, or to the
/// top level without one. Renaming a port renames the terminal of every block
/// that uses the definition; deleting a port that a block connects is rejected.
pub fn apply_in(
    document: &Document,
    expected_revision: &str,
    ops: &[Operation],
    scope: Option<&str>,
) -> Result<EditResult, Error> {
    let mut edits = EditPaths::default();
    let result = match scope {
        Some(name) => apply_definition(document, expected_revision, ops, name, &mut edits),
        None => apply_batch(document, expected_revision, ops, &mut edits),
    }?;
    // Validate the complete file, including imported and enclosing definitions,
    // at the same boundary as save/reopen, before publishing the batch.
    if let Some(index) = ops
        .iter()
        .rposition(|op| matches!(op, Operation::Paste { .. }))
    {
        Document::from_bytes(&result.document.to_bytes())
            .map_err(|e| operation_failed(e, index))?;
    }
    Ok(result)
}

fn apply_definition(
    document: &Document,
    expected_revision: &str,
    ops: &[Operation],
    name: &str,
    edits: &mut EditPaths,
) -> Result<EditResult, Error> {
    let before = check_revision(document, expected_revision)?;
    if let Some(index) = ops
        .iter()
        .position(|op| matches!(op, Operation::SetSimulation { .. }))
    {
        return Err(operation_failed(
            Error::invalid(
                "simulation",
                "Simulation settings belong to the top level; apply setSimulation without a scope",
            ),
            index,
        ));
    }
    let body = document.scoped(name)?;
    let edited = apply_batch(&body, &body.revision(), ops, edits)
        .map_err(|error| in_definition(error, name))?;
    let port = |id: &String| body.0.parts.get(id).is_some_and(|part| is_port(&part.kind));
    let renamed: BTreeMap<_, _> = edited
        .receipt
        .renamed
        .iter()
        .filter(|(old, _)| port(old))
        .map(|(old, new)| (old.clone(), new.clone()))
        .collect();
    let deleted: Vec<_> = edited
        .receipt
        .deleted
        .iter()
        .filter(|id| port(id))
        .cloned()
        .collect();
    let mut next = document.clone();
    let mut edited_body = edited.document.0;
    let scope = edited_body.scope.take().expect("definition scope");
    if !std::sync::Arc::ptr_eq(&scope, body.0.scope.as_ref().expect("original scope")) {
        next.0.subcircuits =
            std::sync::Arc::unwrap_or_clone(std::sync::Arc::unwrap_or_clone(scope).definitions);
    }
    next.0.store_body(name, edited_body);
    let deleted_by = |error: Error| {
        let deletion = ops.iter().rposition(
            |op| matches!(op, Operation::Delete { id } if error.target_id.as_ref() == Some(id)),
        );
        match deletion {
            Some(index) => operation_failed(error, index),
            None => error,
        }
    };
    next.0
        .update_ports(name, &deleted, &renamed)
        .map_err(deleted_by)?;
    next.0
        .follow_clock_paths(&document.0, name, &edits.moved, &edits.deleted)
        .map_err(deleted_by)?;
    for op in ops {
        if let Operation::RenameClockInput {
            name: old,
            new_name,
        } = op
        {
            next.0.rename_block_inputs(name, old, new_name);
        }
    }
    next.0.drop_unused_inputs(name, &edits.inputs);
    for &index in &edits.assignments {
        let Operation::AssignClockInput { input, blocks } = &ops[index] else {
            unreachable!("recorded assignment");
        };
        next.0
            .assign_clock_input(input, blocks)
            .map_err(|error| operation_failed(error, index))?;
    }
    for (index, op) in ops.iter().enumerate() {
        if let Operation::RenameVariable {
            name: old,
            new_name,
        } = op
        {
            next.0
                .rename_overrides(name, old, new_name)
                .map_err(|error| operation_failed(error, index))?;
        }
    }
    for (index, op) in ops.iter().enumerate() {
        if let Operation::RemoveVariable { name: variable } = op
            && !next.0.subcircuits[name].variables.contains_key(variable)
            && let Err(error) = next.0.check_override_removal(name, variable)
        {
            return Err(operation_failed(error, index));
        }
    }
    next.refresh_projection()
        .and_then(|()| next.numeric().0.validate())
        .map_err(|error| {
            let prefix = super::subcircuit::definition_path(name);
            let references = next.0.body(name).expect("stored definition").references();
            edits.attribute_in(error, &references, &prefix)
        })?;
    let mut receipt = edited.receipt;
    let mut rerouted = BTreeSet::new();
    let mut nested = BTreeMap::new();
    let mut yielded = routes::Yielded::default();
    if let Some(index) = edits.port_edit {
        routes::check_instances(
            document,
            &mut next,
            &[name.into()],
            Some(&receipt.renamed),
            &mut rerouted,
            &mut nested,
            Some(&mut yielded),
        )
        .map_err(|e| operation_failed(e, index))?;
        next.refresh_projection()?;
    }
    let mut changes = routes::changes(&document.0, &next.0);
    changes.retain(|change| {
        change.scope.as_deref() != Some(name) && [change.before, change.after].contains(&"fixed")
    });
    routes::record_pins(&mut changes, &next.0, &rerouted, &nested);
    receipt.route_changes.extend(changes);
    yielded.report(&mut receipt.route_changes, &document.0, &next.0);
    receipt.before_revision = before;
    receipt.after_revision = next.revision();
    Ok(EditResult {
        document: next,
        receipt,
    })
}

fn operation_failed(mut error: Error, index: usize) -> Error {
    error.code = "operationFailed";
    error.operation = Some(index + 1);
    error
}

#[derive(Default)]
struct EditPaths {
    simulation: BTreeMap<String, usize>,
    port_edit: Option<usize>,
    parts: BTreeMap<String, BTreeMap<String, usize>>,
    variables: BTreeMap<String, usize>,
    pasted: BTreeMap<String, usize>,
    /// Parts an operation returned to the active state.
    enabled: BTreeMap<String, usize>,
    /// Blocks whose clock inputs an operation set, or that it added.
    clocks: BTreeMap<String, usize>,
    /// The last import that could replace a definition.
    imported: Option<usize>,
    /// Edited definition only: each surviving original part to its path now,
    /// each other one to the ID its deletion named, the clock inputs needed
    /// before the edit under their new names, and the assignments to blocks
    /// outside the definition.
    moved: BTreeMap<String, String>,
    deleted: BTreeMap<String, String>,
    inputs: BTreeSet<String>,
    assignments: Vec<usize>,
}

impl EditPaths {
    fn attribute(&self, error: Error, references: &References) -> Error {
        self.attribute_in(error, references, "")
    }

    /// The operation that left a clock reference without its PWM.
    fn clock_operation(&self, error: &Error) -> Option<usize> {
        if !matches!(
            error.reason,
            Some(
                "missingClockInput"
                    | "unknownClockInput"
                    | "clockInputKind"
                    | "clockTargetKind"
                    | "clockTargetMissing"
            )
        ) {
            return None;
        }
        error
            .target_id
            .iter()
            .chain(&error.related_ids)
            .flat_map(|id| {
                let parameters = self.parts.get(id);
                ["soc", "sampleClock"]
                    .into_iter()
                    .filter_map(move |key| parameters?.get(key))
                    .chain(self.clocks.get(id))
                    .chain(self.pasted.get(id))
            })
            .copied()
            .max()
            .or(self.imported)
    }

    fn attribute_in(&self, error: Error, references: &References, prefix: &str) -> Error {
        let mut error = self.attribute_paths(error, references, prefix);
        if !error.operation_paths.is_empty() {
            // Keep the existing invalidCircuit/operationFailed distinction even
            // when the other operand supplies a previously missing number.
            let code = error.code;
            error.related_paths.append(&mut error.operation_paths);
            error = self.attribute_paths(error, references, prefix);
            error.code = code;
        }
        error
    }

    fn attribute_paths(&self, error: Error, references: &References, prefix: &str) -> Error {
        if let Some(index) = self.clock_operation(&error) {
            return operation_failed(error, index);
        }
        if error.reason == Some("cycle") {
            let operation = error
                .chain
                .iter()
                .flatten()
                .filter_map(|name| self.variables.get(name).copied())
                .max();
            return match operation {
                Some(index) => operation_failed(error, index),
                None => error,
            };
        }
        let mut paths: Vec<_> = error
            .path
            .iter()
            .chain(&error.related_paths)
            .cloned()
            .collect();
        paths.extend(error.uses.iter().cloned());
        if !prefix.is_empty() {
            paths = paths
                .into_iter()
                .filter_map(|path| path.strip_prefix(prefix).map(str::to_owned))
                .collect();
        }
        let dependencies = if error.reason == Some("inUse") {
            // Other operands in the remaining expressions cannot cause the deletion conflict.
            BTreeSet::new()
        } else {
            references.dependencies(paths.iter().cloned())
        };
        let variable_edits = self.variables.iter().filter_map(|(name, &index)| {
            (dependencies.contains(name) || paths.contains(&variable_path(name))).then_some(index)
        });
        let parameter_edits = self
            .parts
            .iter()
            .flat_map(|(id, parameters)| {
                parameters.iter().map(move |(key, &index)| (id, key, index))
            })
            .filter_map(|(id, key, index)| {
                let path = sampler_field(key)
                    .map_or_else(|| parameter_path(id, key), |slot| slot.path(id));
                let matches = if paths.is_empty() {
                    Some(id) == error.target_id.as_ref()
                } else {
                    paths.iter().any(|source| {
                        source == &path
                            || source
                                .strip_prefix(&path)
                                .is_some_and(|suffix| suffix.starts_with('/'))
                    })
                };
                matches.then_some(index)
            });
        // A block's state path marks an error inside its expanded body.
        let expanded = |id: &String| paths.contains(&state_path(id));
        let pasted = self
            .pasted
            .iter()
            .filter(|(id, _)| Some(*id) == error.target_id.as_ref() || expanded(id));
        let enabled = self.enabled.iter().filter(|(id, _)| expanded(id));
        let placed = pasted.chain(enabled).map(|(_, &index)| index);
        // A replaced definition breaks a block when no other edit does.
        let imported = || {
            let path = error.path.as_deref()?;
            self.imported.filter(|_| path.starts_with("/subcircuits/"))
        };
        match variable_edits
            .chain(
                paths
                    .iter()
                    .filter_map(|path| self.simulation.get(path).copied()),
            )
            .chain(parameter_edits)
            .chain(placed)
            .max()
            .or_else(imported)
        {
            Some(index) => operation_failed(error, index),
            None => error,
        }
    }

    fn check_removals(&self, circuit: &Circuit, references: &References) -> Result<(), Error> {
        for name in self
            .variables
            .keys()
            .filter(|name| !circuit.variables.contains_key(*name))
        {
            let uses: Vec<_> = references.uses(name).map(str::to_owned).collect();
            if !uses.is_empty() {
                let mut error = Error::invalid(name, format!("Variable {name} is still in use"))
                    .at("inUse", variable_path(name));
                error.uses = uses;
                return Err(self.attribute(error, references));
            }
        }
        Ok(())
    }

    fn clear_obsolete_initial_states(&self, circuit: &mut Circuit) -> Vec<Notice> {
        let mut notices = Vec::new();
        for (id, edits) in &self.parts {
            let Some(&index) = edits.get("denominator") else {
                continue;
            };
            let part = circuit.parts.get_mut(id).expect("edited part");
            // An explicit state belongs to the final denominator regardless of edit order.
            if part.kind.known() != Some(PartKind::TransferFunction)
                || edits.contains_key(transfer::INITIAL_STATE)
            {
                continue;
            }
            let parameters = &mut part.parameters;
            let Some(order) = parameters
                .get("denominator")
                .and_then(Value::as_array)
                .and_then(|array| array.len().checked_sub(1))
            else {
                continue;
            };
            let Some(length) = parameters
                .get(transfer::INITIAL_STATE)
                .and_then(Value::as_array)
                .map(Vec::len)
            else {
                continue;
            };
            if length != order {
                parameters.remove(transfer::INITIAL_STATE);
                notices.push(Notice {
                    target_id: id.clone(),
                    operation: index + 1,
                    dependency: None,
                    message: format!("initialState cleared: it had {length} values and the denominator now has order {order}"),
                });
            }
        }
        notices.sort_by_key(|notice| notice.operation);
        notices
    }
}

/// Evaluate a draft using the same atomic batch contract as a committed edit.
pub fn preview(
    document: &Document,
    expected_revision: &str,
    ops: &[Operation],
) -> Result<Document, Error> {
    preview_in(document, expected_revision, ops, None)
}

pub fn preview_in(
    document: &Document,
    expected_revision: &str,
    ops: &[Operation],
    scope: Option<&str>,
) -> Result<Document, Error> {
    if let Some(index) = ops.iter().position(|op| {
        !matches!(
            op,
            Operation::SetVariable { .. } | Operation::SetParameter { .. }
        ) && !matches!(op, Operation::SetSimulation { key, .. }
            if matches!(key.as_str(), "timeStep_s" | "outputStep_s"))
    }) {
        return Err(operation_failed(
            Error::new(
                "invalidCircuit",
                "Preview accepts setVariable, setParameter and simulation intervals",
            ),
            index,
        ));
    }
    Ok(apply_in(document, expected_revision, ops, scope)?.document)
}

pub fn undo(
    current: &Document,
    expected_after: &str,
    expected_before: &str,
    previous: &Document,
) -> Result<EditResult, Error> {
    restore(
        current,
        expected_after,
        expected_before,
        previous,
        "previous",
    )
}

pub fn redo(
    current: &Document,
    expected_before: &str,
    expected_after: &str,
    next: &Document,
) -> Result<EditResult, Error> {
    restore(current, expected_before, expected_after, next, "next")
}

fn restore(
    current: &Document,
    expected_current: &str,
    expected_snapshot: &str,
    snapshot: &Document,
    target: &str,
) -> Result<EditResult, Error> {
    let before = check_revision(current, expected_current)?;
    let actual = snapshot.revision();
    if actual != expected_snapshot {
        let code = if target == "previous" {
            "previousMismatch"
        } else {
            "nextMismatch"
        };
        let mut error = Error::conflict(code, Some(expected_snapshot), Some(&actual));
        error.target_id = Some(target.into());
        error.message = if target == "previous" {
            "Previous snapshot does not match the receipt's before revision".into()
        } else {
            "Next snapshot does not match the receipt's after revision".into()
        };
        return Err(error);
    }
    // Snapshot restoration matches surviving parts by ID.
    let origins = snapshot
        .0
        .parts
        .keys()
        .filter(|id| current.0.parts.contains_key(*id))
        .map(|id| (id.as_str(), id.as_str()))
        .collect();
    Ok(EditResult {
        document: snapshot.clone(),
        receipt: receipt(current, snapshot, before, &origins),
    })
}

pub fn check_revision(document: &Document, expected: &str) -> Result<String, Error> {
    let actual = document.revision();
    if actual != expected {
        return Err(Error::conflict(
            "revisionConflict",
            Some(expected),
            Some(&actual),
        ));
    }
    Ok(actual)
}

impl Circuit {
    fn shrink_inputs(&mut self, id: &str, before: usize, after: usize) -> Result<(), Error> {
        let removed: Vec<_> = (after + 1..=before)
            .map(|index| format!("{id}.in{index}"))
            .collect();
        if let Some(pin) = removed.iter().find(|pin| self.net_of(pin).is_some()) {
            return Err(Error::invalid(
                id,
                format!("Disconnect {pin} before removing this input"),
            ));
        }
        if let Some(bends) = &mut self.bends {
            for pin in removed {
                bends.remove(&pin);
            }
        }
        Ok(())
    }

    fn remove_legs(&mut self, id: &str, before: usize, after: usize) -> Result<(), Error> {
        let removed: Vec<_> = super::phase_shift::removed_pins(before, after)
            .map(|pin| format!("{id}.{pin}"))
            .collect();
        if let Some(pin) = removed.iter().find(|pin| self.net_of(pin).is_some()) {
            return Err(Error::invalid(
                id,
                format!("Disconnect {pin} before removing this leg"),
            ));
        }
        if let Some(bends) = &mut self.bends {
            for pin in removed {
                bends.remove(&pin);
            }
        }
        Ok(())
    }

    fn apply(&mut self, op: &Operation) -> Result<(), Error> {
        match op {
            Operation::Add {
                kind,
                definition: block_definition,
                clock_inputs,
                inputs,
                grid,
            } => {
                let definition =
                    part_definition(kind).ok_or_else(|| Error::unknown_part_type(kind))?;
                let block = match (definition.kind == PartKind::Subcircuit, block_definition) {
                    (true, Some(name)) => {
                        self.check_nesting(name)?;
                        Some(self.block(name)?)
                    }
                    (true, None) => {
                        return Err(Error::invalid(
                            kind,
                            "add subcircuit requires definition, the name of a subcircuits entry",
                        ));
                    }
                    (false, Some(_)) => {
                        return Err(Error::invalid(
                            kind,
                            "definition is only for subcircuit parts",
                        ));
                    }
                    (false, None) => None,
                };
                let id = next_id(definition.id_prefix, &self.parts);
                let mut parameters = definition.new_parameters(&id);
                if let Some(inputs) = inputs {
                    if definition.kind != PartKind::Multiply {
                        return Err(Error::invalid(kind, "inputs is only for multiply parts"));
                    }
                    parameters.insert("inputs".into(), inputs.as_str().into());
                    InputList::read(definition.kind, &id, &parameters)?;
                }
                if definition.kind == PartKind::Label {
                    let text = (0..)
                        .map(|suffix| {
                            if suffix == 0 {
                                id.clone()
                            } else {
                                format!("{id}_{suffix}")
                            }
                        })
                        .find(|candidate| {
                            !self.parts.values().any(|part| {
                                part.kind.known() == Some(PartKind::Label)
                                    && part.parameters["text"]
                                        .as_str()
                                        .unwrap()
                                        .trim()
                                        .to_lowercase()
                                        == candidate.to_lowercase()
                            })
                        })
                        .expect("available label name");
                    parameters.insert("text".into(), text.into());
                }
                let [x, y] = grid.unwrap_or_default();
                self.layout.insert(
                    id.clone(),
                    super::Placement {
                        x,
                        y,
                        ..Default::default()
                    },
                );
                self.parts.insert(
                    id.clone(),
                    Part {
                        kind: definition.kind.into(),
                        definition: block_definition.clone(),
                        parameters,
                        record: Default::default(),
                        show_name: None,
                        show_value: None,
                        state: None,
                        block,
                        clock_inputs: BTreeMap::new(),
                    },
                );
                for (input, pwm) in clock_inputs {
                    self.set_clock_input(&id, input, Some(pwm))?;
                }
            }
            Operation::Move { id, grid: [x, y] } => {
                self.require_part(id)?;
                let position = self.layout.entry(id.clone()).or_default();
                position.x = *x;
                position.y = *y;
            }
            Operation::Rotate { id } => {
                self.require_part(id)?;
                LayoutTransform::Rotate.orient(self.layout.entry(id.clone()).or_default());
            }
            Operation::RotateGroup { ids } => {
                self.transform_group(ids, LayoutTransform::Rotate)?;
            }
            Operation::Mirror { id, axis } => {
                self.require_part(id)?;
                LayoutTransform::Mirror(*axis).orient(self.layout.entry(id.clone()).or_default());
            }
            Operation::MirrorGroup { ids, axis } => {
                self.transform_group(ids, LayoutTransform::Mirror(*axis))?;
            }
            Operation::RenameLabelGroup { id, text } => {
                let source = label_name(self.label_text(id)?);
                let value = Value::from(text.as_str());
                read_text(id, Some(&value))?;
                for part in self
                    .parts
                    .values_mut()
                    .filter(|part| part.kind.known() == Some(PartKind::Label))
                {
                    let label = part.parameters.get_mut("text").expect("validated label");
                    if label_name(label.as_str().expect("validated label")) == source {
                        *label = value.clone();
                    }
                }
                self.try_connections()?.validate(self)?;
            }
            Operation::SetParameter { id, key, value } => {
                let part = self.require_part(id)?;
                if part.kind.known() == Some(PartKind::Subcircuit) {
                    let name = part
                        .definition
                        .as_deref()
                        .ok_or_else(|| Error::missing_block_definition(id))?;
                    let definition = self.require_definition(name)?;
                    if !definition.variables.contains_key(key) {
                        return Err(super::subcircuit::unknown_parameter(
                            id, name, definition, key,
                        ));
                    }
                    let part = self.parts.get_mut(id).unwrap();
                    if value.is_null() {
                        part.parameters.remove(key);
                    } else if value.is_string() {
                        part.parameters.insert(key.clone(), value.clone());
                    } else {
                        part.parameters
                            .insert(key.clone(), numeric_parameter(id, key, value)?.into());
                    }
                    return Ok(());
                }
                if part.kind.known() == Some(PartKind::Sampler)
                    && let Some(slot) = sampler_field(key)
                    && part
                        .parameters
                        .get(slot.key)
                        .and_then(|soc| soc.get("mode"))
                        .and_then(Value::as_str)
                        == Some("fixed")
                {
                    let mut revised = part.clone();
                    revised.parameters.get_mut(slot.key).unwrap()[slot.name()] = value.clone();
                    self.validate_part_clock(id, &revised)?;
                    self.parts.insert(id.clone(), revised);
                    return Ok(());
                }
                if key == "sampleClock" && part.supports_sample_clock() {
                    let mut revised = part.clone();
                    if value.is_null() {
                        revised.parameters.remove(key);
                    } else {
                        revised.parameters.insert(key.clone(), value.clone());
                    }
                    self.validate_part_clock(id, &revised)?;
                    self.parts.insert(id.clone(), revised);
                    return Ok(());
                }
                if part.kind.known() == Some(PartKind::TransferFunction) {
                    let revised = transfer_parameter(id, part, key, value)?;
                    self.parts.insert(id.clone(), revised);
                    return Ok(());
                }
                if !part.parameters.contains_key(key) {
                    let error = Error::invalid(id, format!("unknown parameter: {key}"));
                    return Err(if part.kind().is_filter() {
                        error.at("domain", parameter_path(id, key))
                    } else {
                        error
                    });
                }
                let is_label = part.kind.known() == Some(PartKind::Label);
                let value = if is_label {
                    read_text(id, Some(value))?;
                    value.clone()
                } else if let Some(list) = part.input_list() {
                    let mut parameters = part.parameters.clone();
                    parameters.insert(key.clone(), value.clone());
                    let revised = InputList::read(part.kind(), id, &parameters)?;
                    if key == "inputs" {
                        let before = list.operators().count();
                        let after = revised.operators().count();
                        self.shrink_inputs(id, before, after)?;
                    }
                    value.clone()
                } else if let Some(before) = part.input_count() {
                    if key == super::math_block::INPUT_COUNT {
                        let after = super::math_block::input_count(part.kind(), id, Some(value))?;
                        self.shrink_inputs(id, before, after)?;
                        Value::from(after as f64)
                    } else {
                        value.clone()
                    }
                } else if let Some(before) = part
                    .phase_shift_legs()
                    .filter(|_| key == super::phase_shift::LEGS)
                {
                    let after = super::phase_shift::legs(id, Some(value))?;
                    self.remove_legs(id, before, after)?;
                    Value::from(after as f64)
                } else if part.kind.known() == Some(PartKind::Sampler) {
                    let mut revised = part.clone();
                    revised.parameters.insert(key.clone(), value.clone());
                    self.validate_part_clock(id, &revised)?;
                    value.clone()
                } else if choice_parameter(id, &part.kind, key, value)?.is_some() {
                    let optional_pin = match key.as_str() {
                        "zeroSequence" => Some("zero"),
                        "thetaOutput" => Some("theta"),
                        _ => None,
                    };
                    if let Some(name) = optional_pin
                        && value.as_str() == Some("off")
                    {
                        let pin = format!("{id}.{name}");
                        if self.net_of(&pin).is_some() {
                            return Err(Error::invalid(
                                id,
                                format!("Disconnect {pin} before removing this terminal"),
                            ));
                        }
                        if let Some(bends) = &mut self.bends {
                            bends.remove(&pin);
                        }
                    }
                    value.clone()
                } else if value.is_string()
                    && part.kind.definition().is_some_and(|definition| {
                        definition.defaults.iter().any(|(name, _)| name == key)
                    })
                {
                    unlimited(part.kind(), key, value).map_or_else(|| value.clone(), Value::from)
                } else {
                    numeric_parameter(id, key, value)?.into()
                };
                let part = self.parts.get_mut(id).unwrap();
                if key == "thetaOutput" && value.as_str() == Some("off") {
                    part.record.output = false;
                }
                part.parameters.insert(key.clone(), value);
                if is_label {
                    self.try_connections()?.validate(self)?;
                }
            }
            Operation::SetVariable { name, value } => {
                let mut source = value.clone();
                super::variables::normalize_variable_source(&mut source);
                self.variables.insert(name.clone(), source);
            }
            Operation::RemoveVariable { name } => {
                if self.variables.remove(name).is_none() {
                    return Err(Error::invalid(name, "Unknown variable")
                        .at("undefined", variable_path(name)));
                }
            }
            Operation::SetRecording {
                id,
                quantity,
                enabled,
            } => {
                let part = self.require_part(id)?;
                let definition = part.kind.definition().expect("validated part");
                if !definition
                    .recordable(super::theta_output_enabled(&part.parameters))
                    .contains(quantity)
                {
                    return Err(self.recording_error(id, part, definition));
                }
                let record = &mut self.parts.get_mut(id).unwrap().record;
                record.set(*quantity, *enabled);
            }
            Operation::SetState { id, state } => {
                let part = self.require_part(id)?;
                super::part_catalog::validate_state(id, part.kind(), *state)?;
                self.parts.get_mut(id).unwrap().state = *state;
            }
            Operation::SetShowName { id, show } => self.set_caption(id, Caption::Name, *show)?,
            Operation::SetShowValue { id, show } => self.set_caption(id, Caption::Value, *show)?,
            Operation::SetSimulation { key, value } => {
                let simulation = &mut self.simulation;
                let seconds = || {
                    value.as_f64().ok_or_else(|| {
                        Error::invalid(key, "expected positive finite simulation time")
                    })
                };
                let interval = || match value {
                    Value::String(text) => Ok(super::Interval::Formula(text.clone())),
                    _ => value
                        .as_f64()
                        .map(super::Interval::Seconds)
                        .ok_or_else(|| super::Interval::type_error(key)),
                };
                match key.as_str() {
                    "outputStep_s" if value.is_null() => simulation.output_step_s = None,
                    "timeStep_s" | "outputStep_s" => simulation.set_interval(key, interval()?),
                    "stopTime_s" => simulation.stop_time_s = seconds()?,
                    "outputStart_s" if value.is_null() => simulation.output_start_s = None,
                    "outputStart_s" => {
                        simulation.output_start_s = Some(value.as_f64().ok_or_else(|| {
                            Error::invalid(key, "expected a numeric recording start time")
                        })?);
                    }
                    _ => {
                        return Err(Error::invalid(
                            "simulation",
                            format!("unknown simulation setting: {key}"),
                        ));
                    }
                }
            }
            Operation::Connect { a, b, .. } => self.connect(a, b)?,
            Operation::Disconnect { pin } => {
                self.require_pin(pin)?;
                self.disconnect(pin);
            }
            Operation::Delete { id } => {
                let part = self.require_part(id)?;
                for (pin, _, _) in part.pins() {
                    let terminal = format!("{id}.{pin}");
                    self.disconnect(&terminal);
                    if let Some(bends) = &mut self.bends {
                        bends.remove(&terminal);
                    }
                }
                self.parts.remove(id);
                self.layout.remove(id);
            }
            Operation::SetNetRoute { .. }
            | Operation::MoveJunction { .. }
            | Operation::DragSegment { .. }
            | Operation::ClearNetRoute { .. }
            | Operation::Paste { .. }
            | Operation::CreateSubcircuit { .. }
            | Operation::ExpandSubcircuit { .. }
            | Operation::ImportSubcircuit { .. }
            | Operation::RemoveBranch { .. }
            | Operation::InsertInBranch { .. }
            | Operation::RenameVariable { .. }
            | Operation::SetClockInput { .. }
            | Operation::AssignClockInput { .. }
            | Operation::RenameClockInput { .. }
            | Operation::Rename { .. } => {
                unreachable!("applied by `apply`")
            }
            Operation::DetachSubcircuit { id, name } => self.detach_subcircuit(id, name)?,
            Operation::RemoveSubcircuit { name } => self.remove_subcircuit(name)?,
        }
        Ok(())
    }

    fn transform_group(&mut self, ids: &[String], transform: LayoutTransform) -> Result<(), Error> {
        let mut placements = BTreeMap::new();
        for id in ids {
            self.require_part(id)?;
            placements.insert(id, self.layout.get(id).copied().unwrap_or_default());
        }
        let Some((_, anchor)) = placements.first_key_value() else {
            return Err(Error::invalid("ids", "Select at least one part"));
        };
        // Round each bounding-box midpoint toward the same part. This tie-break
        // follows the group when an axis is flipped or swapped, so the center
        // stays fixed even when the extents have different parity.
        let midpoint = |coordinate: fn(&Placement) -> i32| {
            let anchor = i64::from(coordinate(anchor));
            let (min, max) = placements
                .values()
                .fold((anchor, anchor), |(min, max), part| {
                    let value = i64::from(coordinate(part));
                    (min.min(value), max.max(value))
                });
            let sum = min + max;
            sum.div_euclid(2) + i64::from(sum.rem_euclid(2) != 0 && 2 * anchor > sum)
        };
        let [cx, cy] = [midpoint(|p| p.x), midpoint(|p| p.y)];
        for (id, mut position) in placements {
            let [x, y] = transform.offset([i64::from(position.x) - cx, i64::from(position.y) - cy]);
            let overflow = || Error::invalid(id, "transformed position is outside the grid range");
            position.x = i32::try_from(cx + x).map_err(|_| overflow())?;
            position.y = i32::try_from(cy + y).map_err(|_| overflow())?;
            transform.orient(&mut position);
            self.layout.insert(id.clone(), position);
        }
        Ok(())
    }

    fn paste(
        &mut self,
        fragment: &Fragment,
        grid: Option<[i32; 2]>,
        clocks: &BTreeMap<String, String>,
        document_id: Option<&str>,
        index: usize,
        notices: &mut Vec<Notice>,
    ) -> Result<(Vec<String>, bool), Error> {
        let fragment = &*fragment.upgraded()?;
        let left = fragment.parts.values().map(|part| part.placement.x).min();
        let top = fragment.parts.values().map(|part| part.placement.y).min();
        let (Some(left), Some(top)) = (left, top) else {
            return Err(Error::invalid("fragment", "circuit fragment has no parts"));
        };
        // Anchor the top-left of the symbol centers. Offsets can span the whole i32 range.
        let [dx, dy] = grid.map_or([2, 2], |[x, y]| {
            [
                i64::from(x) - i64::from(left),
                i64::from(y) - i64::from(top),
            ]
        });
        self.check_pasted_clocks(fragment, clocks, document_id)?;
        let names = self.paste_dependencies(fragment, document_id, index + 1, notices)?;
        let changed = dependencies::PasteRoutes::compare(
            self,
            fragment,
            &names,
            fragment.parts.iter().map(|(id, entry)| (id, &entry.part)),
        )?;
        for (old, entry) in &fragment.parts {
            if entry.part.kind.known() == Some(PartKind::Subcircuit) {
                let name =
                    entry.part.definition.as_deref().ok_or_else(|| {
                        Error::invalid(old, "subcircuit part requires a definition")
                    })?;
                let name = names.get(name).map_or(name, String::as_str);
                self.require_definition(name).map_err(|mut error| {
                    error
                        .message
                        .push_str("; add the definition to this file before pasting");
                    error
                })?;
                self.check_nesting(name)?;
            }
        }
        let mut ids = BTreeMap::new();
        for (old, entry) in &fragment.parts {
            let definition = entry
                .part
                .kind
                .definition()
                .ok_or_else(|| Error::unknown_part_type(old))?;
            let id = next_id(definition.id_prefix, &self.parts);
            let mut placement = entry.placement;
            let overflow = || Error::invalid(old, "paste position is outside the grid range");
            placement.x = i32::try_from(i64::from(placement.x) + dx).map_err(|_| overflow())?;
            placement.y = i32::try_from(i64::from(placement.y) + dy).map_err(|_| overflow())?;
            let mut part = entry.part.clone();
            if let Some(name) = &mut part.definition
                && let Some(mapped) = names.get(name)
            {
                name.clone_from(mapped);
            }
            self.parts.insert(id.clone(), part);
            self.layout.insert(id.clone(), placement);
            ids.insert(old.as_str(), id);
        }
        for id in ids.values() {
            let part = self.parts.get_mut(id).expect("pasted part");
            part.change_clock_references(|reference| {
                match clock_ref::head(reference).and_then(|head| ids.get(head)) {
                    Some(new) => Some(clock_ref::with_head(reference, new)),
                    None => clocks.get(reference).cloned(),
                }
            });
        }
        let terminal = |pin: &str| {
            let (id, pin) = pin
                .split_once('.')
                .and_then(|(id, pin)| Some((ids.get(id)?, pin)))
                .ok_or_else(|| Error::invalid(pin, "terminal is outside the fragment"))?;
            Ok::<_, Error>(format!("{id}.{pin}"))
        };
        let mut routes = fragment.routes.clone();
        let mut partial = fragment.partial_nets.iter().copied().peekable();
        for (i, net) in fragment.nets.iter().enumerate() {
            if net.len() < 2 {
                return Err(Error::invalid(
                    "fragment",
                    "a copied net requires at least two terminals",
                ));
            }
            let pins = net
                .iter()
                .map(|p| terminal(p))
                .collect::<Result<Vec<_>, _>>()?;
            let net_id = next_id("net", &self.nets);
            if let Some(mut tree) = routes.remove(&i.to_string()) {
                if changed.touches(net) {
                    notices.push(dependencies::automatic(index + 1, net_id.clone()));
                    self.nets.insert(net_id, pins);
                    continue;
                }
                tree.pins = tree
                    .pins
                    .into_iter()
                    .map(|(p, j)| Ok((terminal(&p)?, j)))
                    .collect::<Result<_, Error>>()?;
                for point in &mut tree.points {
                    for (v, delta) in point.iter_mut().zip([dx, dy]) {
                        *v = v.checked_add(delta).ok_or_else(|| {
                            Error::invalid(&net_id, "paste route is outside the grid range")
                        })?;
                    }
                }
                self.routes.insert(net_id.clone(), tree);
            } else if partial.next_if_eq(&i).is_some() {
                notices.push(Notice {
                    target_id: net_id.clone(),
                    dependency: None,
                    operation: index + 1,
                    message: format!(
                        "Only part of a fixed net was copied. {net_id} uses automatic routing."
                    ),
                });
            }
            self.nets.insert(net_id, pins);
        }
        if !routes.is_empty() || partial.next().is_some() {
            return Err(Error::invalid(
                "fragment",
                "Invalid or duplicate fragment net index",
            ));
        }
        self.refresh_blocks();
        // Check the complete topology, including connections through existing labels.
        self.validate_batch_state(true)?;
        for id in ids.values() {
            self.layout
                .get_mut(id)
                .expect("pasted placement")
                .normalize_orientation();
            self.parts
                .get_mut(id)
                .expect("pasted part")
                .normalize_parameters();
        }
        if !fragment.routes.is_empty() {
            self.normalize_sheet()?;
        }
        Ok((ids.into_values().collect(), changed.changed))
    }

    /// A fragment keeps following the PWMs outside it only on the sheet it
    /// was copied from. Elsewhere the same name can be an unrelated PWM.
    fn check_pasted_clocks(
        &self,
        fragment: &Fragment,
        clocks: &BTreeMap<String, String>,
        document_id: Option<&str>,
    ) -> Result<(), Error> {
        let origin = fragment.origin.clone().unwrap_or_default();
        // A fragment that does not say where it came from may be from any file.
        let same_sheet = fragment.same_document(document_id)
            && origin.definition.as_deref() == self.scope.as_ref().map(|scope| scope.name.as_str());
        if !same_sheet {
            let missing: Vec<_> = fragment
                .outside_clocks()
                .filter(|(_, reference)| !clocks.contains_key(*reference))
                .collect();
            if let Some(&(id, _)) = missing.first() {
                let pwms: BTreeSet<_> = missing.iter().map(|&(_, reference)| reference).collect();
                let names = pwms.iter().copied().collect::<Vec<_>>().join(", ");
                let mut error = Error::invalid(
                    id,
                    format!(
                        "{id} follows {names} on the sheet it was copied from. Copy the PWM too, or name one here for it in clocks. Only a paste on that same sheet keeps the PWM, and it needs the same documentId on copy and paste"
                    ),
                )
                .related(pwms);
                error.reason = Some("clockPasteTarget");
                return Err(self.with_clock_candidates(error));
            }
        }
        for (id, entry) in &fragment.parts {
            if let Some((pwm, digital)) = entry.part.followed_pwm(id)?
                && clock_ref::head(&pwm).is_none_or(|head| !fragment.parts.contains_key(head))
            {
                self.validate_pwm(id, clocks.get(&pwm).unwrap_or(&pwm), digital)?;
            }
        }
        Ok(())
    }

    fn rename(&mut self, id: &str, new_id: &str) -> Result<(), Error> {
        let part = self.require_part(id)?;
        let pins = part.pins();
        if new_id == id {
            return Err(Error::invalid(id, "new ID is the same as the current ID"));
        }
        if new_id.is_empty() {
            return Err(Error::invalid(id, "new ID is empty"));
        }
        if new_id.len() > MAX_PART_ID_LENGTH {
            return Err(Error::invalid(
                id,
                format!("new ID is longer than {MAX_PART_ID_LENGTH} characters: {new_id}"),
            ));
        }
        // Waveform channels are named `<ID>_<unit>`, so keep to channel-safe characters.
        let mut bytes = new_id.bytes();
        if !(bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
        {
            return Err(Error::invalid(
                id,
                format!(
                    "invalid new ID: {new_id} (use letters, digits and underscores, starting with a letter)"
                ),
            ));
        }
        if let Some(existing) = self
            .parts
            .keys()
            .find(|other| *other != id && other.eq_ignore_ascii_case(new_id))
        {
            return Err(Error::invalid(
                id,
                format!("part ID already in use: {existing}"),
            ));
        }
        let part = self.parts.remove(id).expect("required part");
        self.parts.insert(new_id.into(), part);
        for part in self.parts.values_mut() {
            part.change_clock_references(|reference| {
                (clock_ref::head(reference) == Some(id))
                    .then(|| clock_ref::with_head(reference, new_id))
            });
        }
        if let Some(placement) = self.layout.remove(id) {
            self.layout.insert(new_id.into(), placement);
        }
        for (pin, _, _) in pins {
            let (old, new) = (format!("{id}.{pin}"), format!("{new_id}.{pin}"));
            for terminal in self.nets.values_mut().flatten() {
                if *terminal == old {
                    terminal.clone_from(&new);
                }
            }
            for tree in self.routes.values_mut() {
                if let Some(i) = tree.pins.remove(&old) {
                    tree.pins.insert(new.clone(), i);
                }
            }
            if let Some(bends) = &mut self.bends
                && let Some(bend) = bends.remove(&old)
            {
                bends.insert(new, bend);
            }
        }
        Ok(())
    }

    fn net_of(&self, pin: &str) -> Option<&str> {
        self.nets.iter().find_map(|(id, pins)| {
            pins.iter()
                .any(|candidate| candidate == pin)
                .then_some(id.as_str())
        })
    }

    fn connect(&mut self, a: &str, b: &str) -> Result<(), Error> {
        self.require_pin(a)?;
        self.require_pin(b)?;
        let left = self.net_of(a);
        let right = self.net_of(b);
        if a == b || left.is_some() && left == right {
            return Ok(());
        }
        self.validate_net(
            [a, b].into_iter().chain(
                [left, right]
                    .into_iter()
                    .flatten()
                    .flat_map(|net| self.nets[net].iter().map(String::as_str)),
            ),
        )?;
        // Keep the first pin's net when merging, as in the archived editor.
        let id = left
            .or(right)
            .map(str::to_owned)
            .unwrap_or_else(|| next_id("net", &self.nets));
        let merged = if left.is_some() {
            right
                .map(str::to_owned)
                .and_then(|right| self.nets.remove(&right))
        } else {
            None
        };
        let pins = self.nets.entry(id).or_default();
        pins.extend(merged.into_iter().flatten());
        for pin in [a, b] {
            if !pins.iter().any(|existing| existing == pin) {
                pins.push(pin.into());
            }
        }
        self.try_connections()?.validate(self)
    }

    fn disconnect(&mut self, pin: &str) {
        if let Some(net) = self.net_of(pin).map(str::to_owned) {
            let pins = self.nets.get_mut(&net).unwrap();
            pins.retain(|existing| existing != pin);
            if pins.is_empty() {
                self.nets.remove(&net);
            }
        }
    }
}

// A scalar edit or sweep addresses one entry without replacing the rest of soc.
fn sampler_field(key: &str) -> Option<super::library::NumericSlot> {
    let field = key.strip_prefix("soc.")?;
    PartKind::Sampler
        .definition()
        .numeric_slots()
        .find(|slot| slot.key == "soc" && slot.field == Some(field))
}

/// Store the requested source and switch modes; the completed batch validates the pair.
fn transfer_parameter(id: &str, part: &Part, key: &str, value: &Value) -> Result<Part, Error> {
    let mut revised = part.clone();
    if key == EXPRESSION {
        for key in COEFFICIENT_KEYS {
            revised.parameters.remove(key);
        }
        revised.parameters.insert(key.into(), value.clone());
        return Ok(revised);
    }
    let definition = part.kind.definition().expect("validated part");
    let Some(&(_, default)) = definition.arrays.iter().find(|(name, _)| *name == key) else {
        return Err(Error::invalid(id, format!("unknown parameter: {key}")));
    };
    let edited = if key != transfer::INITIAL_STATE
        && value
            .as_array()
            .is_some_and(|items| items.iter().any(Value::is_string))
    {
        Some(value.clone())
    } else {
        transfer::edited_numbers(id, key, value)
            .map_err(|error| error.at("domain", parameter_path(id, key)))?
    };
    match edited {
        Some(numbers) => revised.parameters.insert(key.into(), numbers),
        None if default.is_empty() => revised.parameters.remove(key),
        None => {
            return Err(
                Error::invalid(id, format!("{key} must have at least one coefficient"))
                    .at("domain", parameter_path(id, key)),
            );
        }
    };
    if COEFFICIENT_KEYS.contains(&key) {
        revised.parameters.remove(EXPRESSION);
    }
    revised.normalize_parameters();
    Ok(revised)
}

fn routing_view(draft: &Document, original: &Document, origins: &BTreeMap<&str, &str>) -> Document {
    let mut circuit = draft.0.clone();
    let values = draft
        .0
        .routing_values(original.1.as_ref().map(|projection| &projection.variables));
    for (id, part) in &mut circuit.parts {
        let previous = origins
            .get(id.as_str())
            .map(|old| &original.numeric().0.parts[*old]);
        Circuit::resolve_routing_part(part, previous, &values);
    }
    circuit.variables.clear();
    Document(circuit, None)
}

fn remove_branches<'a>(
    circuit: &mut Circuit,
    routing: &Document,
    cuts: impl Iterator<Item = (usize, &'a Operation)>,
) -> Result<(), Error> {
    let mut partitions = BTreeMap::new();
    for (index, op) in cuts {
        let Operation::RemoveBranch {
            terminals,
            from,
            to,
        } = op
        else {
            unreachable!("only wire cuts are grouped");
        };
        let (net, far) = crate::layout::branch_cut(routing, terminals, *from, *to)
            .map_err(|error| operation_failed(error, index))?;
        let groups = partitions
            .entry(net.clone())
            .or_insert_with(|| vec![circuit.nets[&net].clone()]);
        // Each cut divides any group that still has terminals on both sides.
        // Keep the original ID with the first group and preserve file order.
        let mut splits = Vec::new();
        for group in groups.iter_mut() {
            let moved: Vec<_> = group
                .iter()
                .filter(|pin| far.contains(pin))
                .cloned()
                .collect();
            if !moved.is_empty() && moved.len() < group.len() {
                group.retain(|pin| !far.contains(pin));
                splits.push(moved);
            }
        }
        groups.extend(splits);
    }
    let nets = &mut circuit.nets;
    let mut disconnected = Vec::new();
    for (net, groups) in partitions {
        let mut groups = groups.into_iter();
        let near = groups.next().expect("original net");
        if near.len() >= 2 {
            nets.insert(net, near);
        } else {
            disconnected.push(net);
        }
        for far in groups.filter(|pins| pins.len() >= 2) {
            nets.insert(next_id("net", nets), far);
        }
    }
    for net in disconnected {
        nets.remove(&net);
    }
    Ok(())
}

fn insert_in_branch(
    circuit: &mut Circuit,
    routing: &Document,
    kind: &str,
    terminals: &[String; 2],
    from: [i64; 2],
    to: [i64; 2],
) -> Result<String, Error> {
    let definition = part_definition(kind).ok_or_else(|| Error::unknown_part_type(kind))?;
    if definition.is_control() && definition.kind != PartKind::CurrentSensor {
        return Err(Error::invalid(
            kind,
            "expected a part for electrical series insertion",
        ));
    }
    let (first, second) = match definition.pins {
        &[first, second, "out"] if definition.kind == PartKind::CurrentSensor => (first, second),
        &[first, second] => (first, second),
        _ => return Err(Error::invalid(kind, "expected a two-terminal part")),
    };
    let first_terminal = &terminals[0];
    let kind_at_terminal = circuit.require_pin(first_terminal)?;
    let connections = circuit.try_connections()?;
    if kind_at_terminal.is_signal()
        || connections
            .flow(first_terminal)
            .is_some_and(|flow| flow.is_signal())
    {
        return Err(Error::invalid(
            first_terminal,
            "expected an electrical branch",
        ));
    }
    let (net, far) = crate::layout::branch_cut(routing, terminals, from, to)?;
    // Center the part on the segment and turn its first pin toward `from`.
    let pitch = crate::layout::GRID_PITCH;
    let center = |axis: usize| {
        let grid = (from[axis] + to[axis] + pitch).div_euclid(2 * pitch);
        i32::try_from(grid).map_err(|_| Error::invalid(&terminals[1], "segment out of range"))
    };
    let toward = [0, 1].map(|axis| (from[axis] - to[axis]).signum() as i32);
    let mut placement = super::Placement {
        x: center(0)?,
        y: center(1)?,
        ..Default::default()
    };
    placement.rotation = [0, 90, 180, 270]
        .into_iter()
        .find(|&rotation| {
            let turned = super::Placement {
                rotation: Some(rotation),
                ..placement
            };
            turned.orient(definition.pin_offsets[0]) == toward
        })
        .filter(|&rotation| rotation != 0);
    let length = from[0].abs_diff(to[0]) + from[1].abs_diff(to[1]);
    if matches!(definition.kind, PartKind::Ammeter | PartKind::CurrentSensor)
        && length <= (3 * pitch) as u64
        && let Some(neighbor) =
            crate::layout::series_part_overlap(routing, definition.kind, placement, [from, to])
    {
        return Err(Error::invalid(
            neighbor,
            format!("{kind} would overlap {neighbor} on this short segment"),
        ));
    }
    let id = next_id(definition.id_prefix, &circuit.parts);
    circuit.layout.insert(id.clone(), placement);
    circuit.parts.insert(
        id.clone(),
        Part {
            kind: definition.kind.into(),
            definition: None,
            record: Default::default(),
            show_name: None,
            show_value: None,
            state: None,
            block: None,
            clock_inputs: BTreeMap::new(),
            parameters: definition
                .defaults
                .iter()
                .map(|&(key, value)| (key.to_owned(), value.into()))
                .collect(),
        },
    );
    let pins = circuit.nets.get_mut(&net).expect("segment net");
    pins.retain(|pin| !far.contains(pin));
    pins.push(format!("{id}.{first}"));
    let split = next_id("net", &circuit.nets);
    let far_side = std::iter::once(format!("{id}.{second}"))
        .chain(far)
        .collect();
    circuit.nets.insert(split, far_side);
    Ok(id)
}

/// Renamed parts may use any case, so skip numbers taken in another case too.
fn next_id<T>(prefix: &str, entries: &BTreeMap<String, T>) -> String {
    (1..)
        .map(|index| format!("{prefix}{index}"))
        .find(|id| !entries.keys().any(|used| used.eq_ignore_ascii_case(id)))
        .expect("available ID")
}

const MAX_PART_ID_LENGTH: usize = 32;

fn receipt(
    before: &Document,
    after: &Document,
    before_revision: String,
    origins: &BTreeMap<&str, &str>,
) -> Receipt {
    let mut receipt = Receipt {
        before_revision,
        after_revision: after.revision(),
        created: Vec::new(),
        modified: Vec::new(),
        deleted: Vec::new(),
        changed_variables: before
            .0
            .variables
            .keys()
            .chain(after.0.variables.keys())
            .filter(|name| before.0.variables.get(*name) != after.0.variables.get(*name))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        affected_parts: Vec::new(),
        nets: BTreeMap::new(),
        route_changes: routes::changes(&before.0, &after.0),
        renamed: origins
            .iter()
            .filter(|(id, old)| id != old)
            .map(|(&id, &old)| (old.to_owned(), id.to_owned()))
            .collect(),
        shorted_sources: Vec::new(),
        notices: Vec::new(),
    };
    for (id, part) in &after.0.parts {
        match origins.get(id.as_str()).copied() {
            None => receipt.created.push(id.clone()),
            Some(old)
                if &before.0.parts[old] != part
                    || before.0.layout.get(old) != after.0.layout.get(id)
                    || part.pins().into_iter().any(|(pin, _, _)| {
                        let bend = |document: &Document, id: &str| {
                            let bends = document.0.bends.as_ref()?;
                            bends.get(&format!("{id}.{pin}")).cloned()
                        };
                        bend(before, old) != bend(after, id)
                    }) =>
            {
                receipt.modified.push(id.clone())
            }
            Some(_) => {}
        }
    }
    let references = after.0.references();
    for (&id, &old) in origins {
        let changed_parameters =
            before.numeric().0.parts[old].parameters != after.numeric().0.parts[id].parameters;
        if changed_parameters || references.part_depends_on(id, &receipt.changed_variables) {
            receipt.affected_parts.push(id.to_owned());
        }
    }
    let survivors: BTreeSet<&str> = origins.values().copied().collect();
    receipt.deleted = before
        .0
        .parts
        .keys()
        .filter(|id| !survivors.contains(id.as_str()))
        .cloned()
        .collect();
    for id in before.0.nets.keys().chain(
        after
            .0
            .nets
            .keys()
            .filter(|id| !before.0.nets.contains_key(*id)),
    ) {
        let old = before.0.nets.get(id);
        let new = after.0.nets.get(id);
        if old != new {
            receipt.nets.insert(
                id.clone(),
                NetChange {
                    before: old.cloned(),
                    after: new.cloned(),
                },
            );
        }
    }
    let before_connections = before.0.connections();
    let after_connections = after.0.connections();
    receipt.shorted_sources = after
        .0
        .parts
        .iter()
        .filter(|(id, part)| {
            let definition = part.kind.definition().unwrap();
            let shorted = |connections: &super::Connections<'_>, id: &str| {
                let Some([first, second]) = definition.recording_pins else {
                    return false;
                };
                let net = |pin| connections.net_of(&format!("{id}.{pin}"));
                net(first).is_some() && net(first) == net(second)
            };
            definition.voltage_source
                && shorted(&after_connections, id)
                && !origins
                    .get(id.as_str())
                    .is_some_and(|old| shorted(&before_connections, old))
        })
        .map(|(id, _)| id.clone())
        .collect();
    receipt
}
