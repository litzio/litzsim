pub mod ac_sweep;
pub(crate) mod average_buck;
mod changes;
mod clock_ref;
mod connections;
mod edit;
mod expression;
mod facts;
mod file;
mod input_list;
mod library;
pub(crate) mod math_block;
mod migration;
mod part_catalog;
mod part_state;
pub(crate) mod phase_shift;
pub mod step;
mod subcircuit;
#[cfg(test)]
mod tests;
mod transfer;
mod variables;

pub use changes::{Change, ChangeKind, RunInputs};
pub use clock_ref::{BlockClockInput, ClockInputInfo};
pub(crate) use connections::Connections;
pub use connections::LabelWarning;
pub use edit::{
    Attachment, EditResult, Fragment, MirrorAxis, NetChange, Notice, Operation, Receipt,
    RouteChange, SegmentSelector, SubcircuitBundle, SubcircuitExport, SubcircuitSource, apply,
    apply_in, batch, check_revision, copy, is_parameter_value, is_simulation_value,
    is_variable_value, operation_schema, preview, preview_in, redo, undo,
};
pub use expression::{Detail as ExpressionDetail, catalog as expression_catalog};
pub(crate) use expression::{Motion, ScalarEvaluator};
pub(crate) use facts::{reach::signal_path, timing};
#[cfg(windows)]
pub use file::REPLACE_RETRY_DELAYS;
pub(crate) use file::StagedFile;
pub use file::{
    Opened, SaveMode, check_new_file, open, open_if_changed, save, save_snapshot, write_export,
};
pub(crate) use input_list::InputList;
pub(crate) use library::PinKind;
pub use library::{
    Measurement, PART_KINDS, PartDefinition, PartKind, RecordQuantity, part_definition,
};
pub use part_catalog::PartMeasurement;
pub use part_catalog::{PartInfo, TransformerConvention, part_info};
pub(crate) use part_catalog::{has_value_label, parameter_unit, pin_unit};
pub(crate) use subcircuit::Block;
pub use subcircuit::{InstanceInfo, PortInfo, SubcircuitInfo, VariableInfo};
pub(crate) use transfer::{MAX_ORDER as MAX_TRANSFER_ORDER, TransferFunction};
pub use variables::{EvaluatedParameters, TransferDisplay, Variable, VariableValue};

use schemars::JsonSchema;
use serde::de::{Error as _, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, collections::BTreeMap};
use std::{fmt, sync::Arc};

#[cfg(test)]
use library::PORT_KINDS;
use library::PORT_SIDES;
pub(crate) use library::{
    BODY_DIODE_FORWARD_VOLTAGE, PHASE_SHIFT_GATES, TRANSFORMER_PINS, TURNS_RATIO, slot_number,
};

fn numeric_parameter(id: &str, key: &str, value: &Value) -> Result<f64, Error> {
    value.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
        Error::invalid(id, format!("invalid value for parameter: {key}"))
            .at("syntax", variables::parameter_path(id, key))
    })
}

/// A text parameter from the part's allowed values. None if `key` is not one.
fn choice_parameter<'a>(
    id: &str,
    kind: &library::PartType,
    key: &str,
    value: &'a Value,
) -> Result<Option<&'a str>, Error> {
    let Some((_, allowed)) = kind
        .definition()
        .and_then(|definition| definition.choices.iter().find(|(name, _)| *name == key))
    else {
        return Ok(None);
    };
    match value.as_str() {
        Some(text) if allowed.contains(&text) => Ok(Some(text)),
        _ => Err(Error::invalid(
            id,
            format!("{key} must be one of {}", allowed.join(", ")),
        )),
    }
}

const FILE_VERSION: i32 = 37;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    /// One-based position in the operation batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene_area: Option<Box<crate::layout::Rect>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// Location and specific reason of an expression problem in the text at `path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<Box<expression::Detail>>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    candidates: Option<Box<Candidates>>,
    #[serde(skip)]
    related_paths: Vec<String>,
    /// Additional operands used only to refine the operation, never the error code.
    #[serde(skip)]
    operation_paths: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Candidates {
    Terminals {
        valid_terminals: Vec<Cow<'static, str>>,
    },
    PartTypes {
        valid_part_types: &'static [&'static str],
    },
    TerminalParts {
        valid_part_ids: Vec<String>,
    },
    ClockTargets {
        valid_clock_targets: Vec<String>,
    },
    Recording {
        recordable: &'static [RecordQuantity],
        always_recorded: Option<RecordQuantity>,
        #[serde(skip_serializing_if = "Option::is_none")]
        always_recorded_channel: Option<crate::waves::Channel>,
    },
}

impl Error {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            target_id: None,
            operation: None,
            expected: None,
            actual: None,
            reason: None,
            scene_area: None,
            related_ids: Vec::new(),
            path: None,
            chain: None,
            uses: Vec::new(),
            expression: None,
            candidates: None,
            related_paths: Vec::new(),
            operation_paths: Vec::new(),
        }
    }

    pub(crate) fn parameter_domain(target: &str, key: &str, message: impl Into<String>) -> Self {
        Self::invalid(target, message).at("domain", variables::parameter_path(target, key))
    }

    pub(crate) fn field_domain(
        target: &str,
        key: &str,
        field: &str,
        message: impl Into<String>,
    ) -> Self {
        Self::invalid(target, message).at("domain", variables::field_path(target, key, field))
    }

    pub(crate) fn in_scene(mut self, area: crate::layout::Rect) -> Self {
        self.scene_area = Some(Box::new(area));
        self
    }

    pub(crate) fn with_reason(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    pub(crate) fn with_range(mut self, actual: f64, expected: Value) -> Self {
        self.actual = Some(actual.into());
        self.expected = Some(expected);
        self
    }

    fn at(mut self, reason: &'static str, path: String) -> Self {
        self.reason = Some(reason);
        self.path = Some(path);
        self
    }

    fn with_expression(mut self, detail: Option<Box<expression::Detail>>) -> Self {
        self.expression = detail;
        self
    }

    fn related_parameter(self, id: &str, key: &str) -> Self {
        self.related_path(variables::parameter_path(id, key))
    }

    fn related_path(mut self, path: String) -> Self {
        self.related_paths.push(path);
        self
    }

    fn related<'a>(mut self, ids: impl IntoIterator<Item = &'a str>) -> Self {
        self.related_ids.extend(ids.into_iter().map(str::to_owned));
        self
    }

    pub(crate) fn with_hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    pub(crate) fn invalid(target: &str, message: impl Into<String>) -> Self {
        let mut error = Self::new("invalidCircuit", message);
        error.target_id = Some(target.into());
        error
    }

    pub(crate) fn unconnected_signal_input(target: &str, terminal: &str, expected: &str) -> Self {
        let mut error = Self::invalid(
            target,
            format!("Unconnected signal input {terminal}: expected {expected}"),
        );
        error.reason = Some("unconnectedSignalInput");
        error.related_ids.push(terminal.into());
        error
    }

    fn with_candidates(mut self, candidates: Candidates) -> Self {
        self.candidates = Some(Box::new(candidates));
        self
    }

    pub fn unknown_part_type(kind: &str) -> Self {
        Self::invalid(kind, "unknown part type").with_part_types(kind)
    }

    fn with_part_types(mut self, kind: &str) -> Self {
        if kind == migration::DIVIDE {
            self = self.with_hint(
                "Use multiply with inputs \"*/\": in1 is the numerator and in2 the denominator",
            );
        }
        self.with_candidates(Candidates::PartTypes {
            valid_part_types: PART_KINDS,
        })
    }

    fn conflict(code: &'static str, expected: Option<&str>, actual: Option<&str>) -> Self {
        let mut error = Self::new(code, "Circuit revision conflict");
        error.expected = Some(expected.into());
        error.actual = Some(actual.into());
        error
    }
}

impl fmt::Display for Error {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(operation) = self.operation {
            write!(output, "operation {operation}: ")?;
        }
        if let Some(target) = &self.target_id {
            write!(output, "{target}: ")?;
        }
        output.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Document(Circuit, #[serde(skip)] Option<Arc<Projection>>);

#[derive(Debug, PartialEq)]
struct Projection {
    numeric: Document,
    variables: variables::VariableValues,
}

impl Projection {
    fn new((numeric, variables): (Circuit, variables::VariableValues)) -> Arc<Self> {
        Arc::new(Self {
            numeric: Document(numeric, None),
            variables,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Circuit {
    #[serde(deserialize_with = "integer")]
    version: i32,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    variables: BTreeMap<String, Value>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub(crate) subcircuits: BTreeMap<String, subcircuit::Subcircuit>,
    #[serde(skip)]
    pub(crate) math_programs: BTreeMap<String, Arc<expression::ScalarProgram>>,
    #[serde(deserialize_with = "unique_map")]
    pub(crate) parts: BTreeMap<String, Part>,
    #[serde(deserialize_with = "unique_map")]
    pub(crate) nets: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "unique_map")]
    layout: BTreeMap<String, Placement>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_map"
    )]
    bends: Option<BTreeMap<String, Point>>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "crate::circuit::unique_map"
    )]
    pub(crate) routes: BTreeMap<String, crate::layout::RouteTree>,
    pub(crate) simulation: Simulation,
    /// Set when this circuit is the body of a subcircuit definition.
    #[serde(skip)]
    pub(crate) scope: Option<Arc<subcircuit::Scope>>,
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Part {
    #[serde(rename = "type")]
    #[schemars(with = "String")]
    pub(crate) kind: library::PartType,
    /// The definition a `subcircuit` block uses.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub(crate) definition: Option<String>,
    /// Numbers or expressions. A block's keys are its definition's variables.
    #[serde(deserialize_with = "unique_map")]
    pub(crate) parameters: BTreeMap<String, Value>,
    /// The PWM a block gives each clock input of its definition.
    #[serde(
        rename = "clockInputs",
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "unique_map"
    )]
    pub(crate) clock_inputs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Record::is_off")]
    pub(crate) record: Record,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "PartState")]
    pub(crate) state: Option<PartState>,
    #[serde(
        rename = "showName",
        default,
        deserialize_with = "present",
        skip_serializing_if = "caption_is_visible"
    )]
    #[schemars(with = "bool")]
    pub(crate) show_name: Option<bool>,
    #[serde(
        rename = "showValue",
        default,
        deserialize_with = "present",
        skip_serializing_if = "caption_is_visible"
    )]
    #[schemars(with = "bool")]
    pub(crate) show_value: Option<bool>,
    /// A block's terminals, from its definition.
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) block: Option<Arc<Block>>,
}

#[derive(Clone, Copy, Debug, JsonSchema, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PartState {
    Disabled,
    Bypassed,
}

fn caption_is_visible(show: &Option<bool>) -> bool {
    *show != Some(false)
}

/// A caption a part can hide on the sheet. Only hidden captions are stored.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Caption {
    Name,
    Value,
}

impl Caption {
    const ALL: [Self; 2] = [Self::Name, Self::Value];

    /// Network labels keep their text, and parts without a value label have
    /// no value to hide.
    fn supported(self, kind: PartKind) -> bool {
        match self {
            Self::Name => kind != PartKind::Label,
            Self::Value => part_catalog::has_value_label(kind),
        }
    }

    fn check(self, id: &str, kind: PartKind) -> Result<(), Error> {
        if self.supported(kind) {
            return Ok(());
        }
        let message = match self {
            Self::Name => "Network labels do not support showName".into(),
            Self::Value => format!("{} has no value label for showValue", kind.as_str()),
        };
        Err(Error::invalid(id, message))
    }
}

impl Part {
    pub(crate) fn kind(&self) -> PartKind {
        self.kind.known().expect("validated part")
    }

    pub(crate) fn validate_for_layout(&self, id: &str) -> Result<(), Error> {
        let kind = self.kind();
        if kind == PartKind::Subcircuit && self.block.is_none() {
            return Err(Error::missing_block_definition(id));
        }
        part_catalog::validate_state(id, kind, self.state)
    }

    fn caption_mut(&mut self, caption: Caption) -> &mut Option<bool> {
        match caption {
            Caption::Name => &mut self.show_name,
            Caption::Value => &mut self.show_value,
        }
    }

    pub(crate) fn set_caption(
        &mut self,
        id: &str,
        caption: Caption,
        show: bool,
    ) -> Result<(), Error> {
        caption.check(id, self.kind())?;
        *self.caption_mut(caption) = (!show).then_some(false);
        Ok(())
    }

    /// Change a run copy's part kind. Captions are display only, so drop
    /// those the new kind cannot hold instead of failing validation.
    pub(crate) fn change_kind(&mut self, kind: PartKind) {
        self.kind = kind.into();
        for caption in Caption::ALL {
            if !caption.supported(kind) {
                *self.caption_mut(caption) = None;
            }
        }
    }

    fn validate_captions(&self, id: &str, kind: PartKind) -> Result<(), Error> {
        Caption::ALL
            .into_iter()
            .filter(|&caption| match caption {
                Caption::Name => self.show_name.is_some(),
                Caption::Value => self.show_value.is_some(),
            })
            .try_for_each(|caption| caption.check(id, kind))
    }

    /// Whether the file spells out a caption's default visibility.
    fn shows_caption_explicitly(&self) -> bool {
        self.show_name == Some(true) || self.show_value == Some(true)
    }

    fn normalize_parameters(&mut self) {
        for caption in Caption::ALL {
            let show = self.caption_mut(caption);
            if caption_is_visible(show) {
                *show = None;
            }
        }
        let definition = self.kind.definition().expect("validated part");
        for &(key, allowed) in definition.choices {
            if optional_choice(key) {
                self.parameters
                    .entry(key.into())
                    .or_insert_with(|| allowed[0].into());
            }
        }
        for (key, default) in definition.optional_numbers() {
            self.parameters
                .entry(key.into())
                .or_insert_with(|| default.into());
        }
        for key in ["min", "max"] {
            if let Some(value) = self.parameters.get_mut(key)
                && let Some(text) = library::unlimited(definition.kind, key, value)
            {
                *value = text.into();
            }
        }
        let numbers = self.parameters.values_mut().flat_map(|value| match value {
            Value::Array(items) => items.iter_mut().collect(),
            value => vec![value],
        });
        for value in numbers {
            if let Some(number) = value.as_f64() {
                *value = number.into();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) voltage: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) current: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) output: bool,
    /// Private observation on analysis copies, never a circuit setting.
    #[serde(skip)]
    pub(crate) type2_pi: bool,
}

impl Record {
    fn is_off(&self) -> bool {
        !self.voltage && !self.current && !self.output
    }

    pub(crate) fn enabled(self, quantity: RecordQuantity) -> bool {
        match quantity {
            RecordQuantity::Voltage => self.voltage,
            RecordQuantity::Current => self.current,
            RecordQuantity::Output => self.output,
        }
    }

    fn set(&mut self, quantity: RecordQuantity, enabled: bool) {
        match quantity {
            RecordQuantity::Voltage => self.voltage = enabled,
            RecordQuantity::Current => self.current = enabled,
            RecordQuantity::Output => self.output = enabled,
        }
    }
}

pub(crate) fn zero_pin_enabled(parameters: &BTreeMap<String, serde_json::Value>) -> bool {
    parameters
        .get("zeroSequence")
        .and_then(serde_json::Value::as_str)
        == Some("on")
}

pub(crate) fn theta_output_enabled(parameters: &BTreeMap<String, Value>) -> bool {
    matches!(
        parameters.get("thetaOutput").and_then(Value::as_str),
        Some("zeroToTwoPi" | "minusPiToPi")
    )
}

impl Part {
    pub(crate) fn input_list(&self) -> Option<InputList> {
        let kind = self
            .kind
            .known()
            .filter(|&kind| InputList::supports(kind))?;
        Some(InputList::read(kind, kind.as_str(), &self.parameters).expect("validated input list"))
    }

    pub(crate) fn pins(&self) -> Vec<(Cow<'static, str>, [i32; 2], PinKind)> {
        if self.kind.known() == Some(PartKind::Subcircuit) {
            return self
                .block
                .iter()
                .flat_map(|block| &block.pins)
                .map(|pin| (pin.name.clone().into(), pin.offset, pin.kind))
                .collect();
        }
        if let Some(legs) = self.phase_shift_legs() {
            return phase_shift::pins(legs)
                .map(|(pin, offset, kind)| (pin.into(), offset, kind))
                .collect();
        }
        let definition = self.kind.definition().expect("validated part");
        if let Some(count) = self.input_count() {
            return math_block::input_offsets(count)
                .enumerate()
                .map(|(index, offset)| {
                    (
                        format!("in{}", index + 1).into(),
                        offset,
                        PinKind::SignalInput,
                    )
                })
                .chain([(
                    "out".into(),
                    definition.output_offset(),
                    PinKind::SignalOutput,
                )])
                .collect();
        }
        if let Some(list) = self.input_list() {
            return list
                .ports()
                .enumerate()
                .map(|(index, (_, offset))| {
                    (
                        format!("in{}", index + 1).into(),
                        offset,
                        PinKind::SignalInput,
                    )
                })
                .chain([(
                    "out".into(),
                    [list.output_column(), 0],
                    PinKind::SignalOutput,
                )])
                .collect();
        }
        definition
            .pins
            .iter()
            .zip(definition.pin_offsets)
            .filter(|&(&pin, _)| pin != "zero" || zero_pin_enabled(&self.parameters))
            .filter(|&(&pin, _)| {
                self.kind.known() != Some(PartKind::Sine)
                    || pin != "theta"
                    || theta_output_enabled(&self.parameters)
            })
            .map(|(&pin, &offset)| (pin.into(), offset, definition.pin_kind(pin)))
            .collect()
    }

    /// The number of inputs of a block that numbers them with `inputCount`.
    pub(crate) fn input_count(&self) -> Option<usize> {
        let kind = self.kind.known()?;
        math_block::input_range(kind).map(|_| {
            math_block::input_count(
                kind,
                kind.as_str(),
                self.parameters.get(math_block::INPUT_COUNT),
            )
            .expect("validated input count")
        })
    }

    pub(crate) fn phase_shift_legs(&self) -> Option<usize> {
        (self.kind.known() == Some(PartKind::PhaseShiftPwm)).then(|| {
            phase_shift::legs(
                PartKind::PhaseShiftPwm.as_str(),
                self.parameters.get(phase_shift::LEGS),
            )
            .expect("validated legs")
        })
    }

    fn optional_defaults(&self) -> impl Iterator<Item = (&'static str, f64)> + use<> {
        self.kind
            .definition()
            .into_iter()
            .flat_map(PartDefinition::optional_nonnegative)
    }
}

#[derive(Clone, Copy, Debug, Default, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Placement {
    #[serde(deserialize_with = "integer")]
    pub(crate) x: i32,
    #[serde(deserialize_with = "integer")]
    pub(crate) y: i32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "optional_integer"
    )]
    #[schemars(with = "i32", default)]
    pub(crate) rotation: Option<i32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    #[schemars(with = "Mirror", default)]
    pub(crate) mirror: Option<Mirror>,
}

#[derive(Clone, Copy, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Mirror {
    Horizontal,
    Vertical,
    Both,
}

impl Placement {
    fn normalize_orientation(&mut self) {
        let mut rotation = self.rotation.unwrap_or_default();
        if self.mirror == Some(Mirror::Both) {
            self.mirror = None;
            rotation = (rotation + 180) % 360;
        }
        self.rotation = (rotation != 0).then_some(rotation);
    }

    pub(crate) fn orient(self, [x, y]: [i32; 2]) -> [i32; 2] {
        let [mut x, mut y] = match self.rotation.unwrap_or_default() {
            0 => [x, y],
            90 => [-y, x],
            180 => [-x, -y],
            270 => [y, -x],
            _ => unreachable!("validated rotation"),
        };
        if self.mirror == Some(Mirror::Horizontal) {
            x = -x;
        }
        if self.mirror == Some(Mirror::Vertical) {
            y = -y;
        }
        [x, y]
    }

    fn pin_position(self, offset: [i32; 2]) -> [i64; 2] {
        let [x, y] = self.orient(offset);
        [
            i64::from(self.x) + i64::from(x),
            i64::from(self.y) + i64::from(y),
        ]
    }
}

#[derive(Clone, Debug, JsonSchema, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Point {
    #[serde(deserialize_with = "integer")]
    x: i32,
    #[serde(deserialize_with = "integer")]
    y: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Simulation {
    #[serde(rename = "timeStep_s")]
    pub(crate) time_step_s: Interval,
    #[serde(rename = "stopTime_s")]
    pub(crate) stop_time_s: f64,
    #[serde(
        rename = "outputStep_s",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) output_step_s: Option<Interval>,
    #[serde(
        rename = "outputStart_s",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub(crate) output_start_s: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    model: Option<String>,
}

// The four modes share one identity for inheritance and reference editing.
#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "mode", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum SampleTiming {
    Fixed {
        #[serde(rename = "frequency_Hz")]
        frequency_hz: f64,
        phase_deg: f64,
    },
    Pwm {
        pwm: String,
        position: f64,
    },
    OnCenter {
        pwm: String,
    },
    OffCenter {
        pwm: String,
    },
    /// The start-of-conversion event of a digital PWM.
    PwmSoc {
        pwm: String,
    },
    /// The interrupt that completes after a digital PWM's SOC.
    PwmIsr {
        pwm: String,
    },
}

impl fmt::Display for SampleTiming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed {
                frequency_hz,
                phase_deg,
            } => {
                let hz = *frequency_hz;
                let (scale, unit) = match hz {
                    1e9..1e12 => (1e9, "GHz"),
                    1e6..1e9 => (1e6, "MHz"),
                    1e3..1e6 => (1e3, "kHz"),
                    1.0..1e3 => (1.0, "Hz"),
                    _ => return write!(f, "fixed {hz:e} Hz phase {phase_deg}°"),
                };
                write!(f, "fixed {} {unit} phase {phase_deg}°", hz / scale)
            }
            Self::Pwm { pwm, position } => write!(f, "{pwm} position {position}"),
            Self::OnCenter { pwm } => write!(f, "{pwm} on-center"),
            Self::OffCenter { pwm } => write!(f, "{pwm} off-center"),
            Self::PwmSoc { pwm } => write!(f, "{pwm} SOC"),
            Self::PwmIsr { pwm } => write!(f, "{pwm} ISR"),
        }
    }
}

impl SampleTiming {
    pub(crate) fn read(id: &str, key: &str, value: &Value) -> Result<Self, Error> {
        let timing = Self::deserialize(value)
            .map_err(|error| Error::invalid(id, format!("Invalid {key}: {error}")))?;
        let domain = |field: &str, message: &str| Error::field_domain(id, key, field, message);
        match &timing {
            Self::Fixed {
                frequency_hz,
                phase_deg,
            } => {
                if !frequency_hz.is_finite()
                    || *frequency_hz <= 0.0
                    || !(1.0 / frequency_hz).is_finite()
                    || 1.0 / frequency_hz == 0.0
                {
                    return Err(domain(
                        "frequency_Hz",
                        "Clock frequency and period must be positive and finite",
                    ));
                }
                if !(0.0..360.0).contains(phase_deg) {
                    return Err(domain("phase_deg", "Clock phase_deg must be in [0, 360)"));
                }
            }
            Self::Pwm { position, .. } => validate_position(id, key, *position)?,
            _ => {}
        }
        Ok(timing)
    }

    /// Every mode, with whether its reference is a digital PWM.
    const MODES: [(&'static str, Option<bool>); 6] = [
        ("fixed", None),
        ("pwm", Some(false)),
        ("onCenter", Some(false)),
        ("offCenter", Some(false)),
        ("pwmSoc", Some(true)),
        ("pwmIsr", Some(true)),
    ];

    fn mode(&self) -> &'static str {
        match self {
            Self::Fixed { .. } => "fixed",
            Self::Pwm { .. } => "pwm",
            Self::OnCenter { .. } => "onCenter",
            Self::OffCenter { .. } => "offCenter",
            Self::PwmSoc { .. } => "pwmSoc",
            Self::PwmIsr { .. } => "pwmIsr",
        }
    }

    pub(crate) fn pwm(&self) -> Option<&str> {
        match self {
            Self::Fixed { .. } => None,
            Self::Pwm { pwm, .. }
            | Self::OnCenter { pwm }
            | Self::OffCenter { pwm }
            | Self::PwmSoc { pwm }
            | Self::PwmIsr { pwm } => Some(pwm),
        }
    }

    fn digital(&self) -> bool {
        matches!(self, Self::PwmSoc { .. } | Self::PwmIsr { .. })
    }
}

/// Why a part kind's clock parameter rejects a mode, if it does. Validation
/// and the editor's list of selectable modes both read this one rule.
fn clock_mode_problem(kind: &library::PartType, mode: &str) -> Option<&'static str> {
    if kind.known() == Some(PartKind::Sampler) {
        (mode == "pwmIsr").then_some("soc requires fixed, pwm, onCenter, offCenter or pwmSoc mode")
    } else if !matches!(mode, "fixed" | "pwm" | "pwmIsr") {
        Some("sampleClock requires fixed, pwm or pwmIsr mode")
    } else if mode == "pwmIsr" && kind.known() != Some(PartKind::Pi) {
        Some("pwmIsr sampleClock requires a PI")
    } else {
        None
    }
}

/// A part's clock parameter and what the sheet currently lets it be set to.
#[derive(Debug, Serialize)]
pub struct ClockChoices {
    pub key: &'static str,
    /// Whether the part must always have this parameter.
    pub required: bool,
    pub modes: Vec<ClockMode>,
}

/// A selectable clock mode. `references` lists the PWMs a referring mode may
/// name: on this sheet, inside a block (`X2/PWM`), or a clock input (`@sync`).
#[derive(Debug, Serialize)]
pub struct ClockMode {
    pub mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<Vec<String>>,
}

fn optional_choice(key: &str) -> bool {
    matches!(
        key,
        "zeroSequence" | "alignment" | "thetaOutput" | "limitMode"
    )
}

impl Part {
    pub(crate) fn supports_sample_clock(&self) -> bool {
        timing::supports_sample_clock(self)
    }

    fn clock_key(&self) -> Option<&'static str> {
        if self.kind.known() == Some(PartKind::Sampler) {
            Some("soc")
        } else {
            self.supports_sample_clock().then_some("sampleClock")
        }
    }

    pub(crate) fn sample_timing(&self, id: &str) -> Result<Option<SampleTiming>, Error> {
        let key = if self.kind.known() == Some(PartKind::Sampler) {
            "soc"
        } else {
            "sampleClock"
        };
        let Some(value) = self.parameters.get(key) else {
            return Ok(None);
        };
        let timing = SampleTiming::read(id, key, value)?;
        match clock_mode_problem(&self.kind, timing.mode()) {
            Some(problem) => Err(Error::invalid(id, problem)),
            None => Ok(Some(timing)),
        }
    }

    /// The PWM this part's own clock follows, with whether it is a digital one.
    /// An edit in progress can hold expressions whose variables a later edit
    /// sets. A clock with one follows no PWM, and the final numbers are checked
    /// on the numeric projection.
    fn followed_pwm(&self, id: &str) -> Result<Option<(String, bool)>, Error> {
        let unresolved = self.kind.definition().is_some_and(|definition| {
            definition.numeric_slots().any(|slot| {
                slot.field.is_some() && slot.get(&self.parameters).is_some_and(Value::is_string)
            })
        });
        if unresolved {
            return Ok(None);
        }
        let timing = self.sample_timing(id)?;
        Ok(timing.and_then(|timing| Some((timing.pwm()?.to_owned(), timing.digital()))))
    }
}

fn validate_position(id: &str, key: &str, position: f64) -> Result<(), Error> {
    if !(0.0..=1.0).contains(&position) {
        return Err(Error::invalid(id, "Clock position must be in [0, 1]")
            .at(
                "clockPositionOutOfRange",
                variables::field_path(id, key, "position"),
            )
            .with_range(position, json!({"minimum":0,"maximum":1})));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection<'a> {
    pub document: &'a Document,
    pub revision: String,
    pub simulation_revision: String,
    #[serde(flatten)]
    pub evaluated: EvaluatedParameters<'a>,
    pub pin_nets: BTreeMap<String, Option<&'a str>>,
    pub resolved_pin_nets: BTreeMap<String, Option<&'a str>>,
    pub pin_positions: BTreeMap<String, [i64; 2]>,
    pub measurements: BTreeMap<String, PartMeasurement>,
    pub transformer_conventions: BTreeMap<&'a str, TransformerConvention>,
    pub missing_pins: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub label_warnings: Vec<LabelWarning<'a>>,
    /// Each subcircuit definition's ports, variables, uses and source.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub subcircuits: BTreeMap<&'a str, SubcircuitInfo<'a>>,
    /// Each block by path ID with its definition and variable values.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub instances: BTreeMap<String, InstanceInfo<'a>>,
}

#[derive(Debug, Serialize)]
pub struct SignalFlow<'a> {
    pub from: &'a str,
    pub to: Vec<&'a str>,
    pub net: Option<&'a str>,
}

pub(crate) struct LayoutPart<'a> {
    pub state: Option<PartState>,
    pub bypass_pins: Option<[&'static str; 2]>,
    pub id: &'a str,
    pub kind: PartKind,
    pub parameters: &'a BTreeMap<String, Value>,
    pub placement: Placement,
    pub input_list: Option<InputList>,
    pub input_count: Option<usize>,
    pub phase_shift_legs: Option<usize>,
    pub show_name: bool,
    pub show_value: bool,
    pub definition: Option<&'a str>,
    pub block: Option<&'a Block>,
}

impl Document {
    pub(crate) fn layout_parts(&self) -> impl Iterator<Item = LayoutPart<'_>> {
        self.numeric().0.parts.iter().map(|(id, part)| LayoutPart {
            state: part.state,
            bypass_pins: (part.state == Some(PartState::Bypassed)).then(|| {
                part_catalog::bypass(part.kind())
                    .expect("validated bypass")
                    .pins()
            }),
            id,
            kind: part.kind(),
            parameters: &part.parameters,
            placement: self.0.layout.get(id).copied().unwrap_or_default(),
            input_list: part.input_list(),
            input_count: part.input_count(),
            phase_shift_legs: part.phase_shift_legs(),
            show_name: caption_is_visible(&part.show_name),
            show_value: caption_is_visible(&part.show_value),
            definition: part.definition.as_deref(),
            block: part.block.as_deref(),
        })
    }

    pub(crate) fn layout_nets(&self) -> &BTreeMap<String, Vec<String>> {
        &self.0.nets
    }

    pub(crate) fn layout_bend(&self, pin: &str) -> Option<[i64; 2]> {
        let bend = self.0.bends.as_ref()?.get(pin)?;
        Some([i64::from(bend.x), i64::from(bend.y)])
    }

    pub fn new() -> Self {
        Self(
            Circuit {
                version: FILE_VERSION,
                variables: BTreeMap::new(),
                subcircuits: BTreeMap::new(),
                math_programs: BTreeMap::new(),
                parts: BTreeMap::new(),
                nets: BTreeMap::new(),
                layout: BTreeMap::new(),
                bends: None,
                routes: BTreeMap::new(),
                simulation: Simulation {
                    time_step_s: Interval::Seconds(1e-6),
                    stop_time_s: 0.001,
                    output_step_s: None,
                    output_start_s: None,
                    model: None,
                },
                scope: None,
            },
            None,
        )
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Self::from_bytes_with_version(bytes).map(|(document, _)| document)
    }

    /// Read a document and report its source version when migration was needed.
    pub fn from_bytes_with_version(bytes: &[u8]) -> Result<(Self, Option<i32>), Error> {
        Self::read(bytes).map(|(document, _, upgraded_from)| (document, upgraded_from))
    }

    fn read(bytes: &[u8]) -> Result<(Self, bool, Option<i32>), Error> {
        let (bytes, upgraded_from) = migration::upgrade(bytes)?;
        let mut circuit: Circuit = serde_json::from_slice(&bytes).map_err(|error| {
            // Recover a field path on type errors without decoding valid documents twice.
            if let Ok(raw) = serde_json::from_slice::<Value>(&bytes)
                && let Some(settings) = raw.get("simulation")
            {
                for key in ["timeStep_s", "outputStep_s"] {
                    if let Some(value) = settings.get(key)
                        && !(key == "outputStep_s" && value.is_null())
                        && !value.is_number()
                        && !value.is_string()
                    {
                        return Interval::type_error(key);
                    }
                }
            }
            Error::new("invalidCircuit", error.to_string())
        })?;
        if upgraded_from.is_some() {
            circuit.reject_legacy_filters()?;
        }
        if upgraded_from.is_some_and(|version| version < 28) {
            circuit.merge_products()?;
        }
        for source in circuit.variables.values_mut().chain(
            circuit
                .subcircuits
                .values_mut()
                .flat_map(|definition| definition.variables.values_mut()),
        ) {
            variables::normalize_variable_source(source);
        }
        if upgraded_from.is_some_and(|version| version < 26) {
            circuit.rename_infinity_variables()?;
        }
        circuit.refresh_blocks();
        // Validate the resulting types before normalizing part defaults.
        let mut projection = circuit.resolve()?;
        projection
            .as_ref()
            .map_or(&circuit, |(numeric, _)| numeric)
            .validate()?;
        if upgraded_from.is_some_and(|version| version < 29) {
            circuit.free_moved_terminals();
            if let Some((numeric, _)) = &mut projection {
                numeric.free_moved_terminals();
            }
        }
        circuit.normalize_routes()?;
        if let Some((numeric, _)) = &mut projection {
            numeric.normalize_routes()?;
            numeric.normalize();
        }
        let mut needs_canonical_save = upgraded_from.is_some();
        for part in circuit.parts.values().chain(
            circuit
                .subcircuits
                .values()
                .flat_map(|definition| definition.parts.values()),
        ) {
            needs_canonical_save |= part.optional_defaults().any(|(key, default)| {
                part.parameters.get(key).and_then(Value::as_f64) == Some(default)
            }) || part.shows_caption_explicitly();
        }
        circuit.normalize();
        Ok((
            Self(circuit, projection.map(Projection::new)),
            needs_canonical_save,
            upgraded_from,
        ))
    }

    /// The validated numeric circuit used during simulation. Numeric source
    /// documents can be passed through directly.
    pub fn numeric(&self) -> &Self {
        self.1
            .as_ref()
            .map_or(self, |projection| &projection.numeric)
    }

    fn refresh_projection(&mut self) -> Result<(), Error> {
        self.0.refresh_blocks();
        self.1 = self.0.resolve()?.map(Projection::new);
        Ok(())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        // Inspection and edit responses expose the effective parameters.
        // Files and their canonical revisions omit the new optional defaults.
        let mut stored = self.0.clone();
        for part in stored.parts.values_mut().chain(
            stored
                .subcircuits
                .values_mut()
                .flat_map(|definition| definition.parts.values_mut()),
        ) {
            for (key, default) in part.optional_defaults() {
                if part.parameters.get(key).and_then(Value::as_f64) == Some(default) {
                    part.parameters.remove(key);
                }
            }
            if part.kind.known() == Some(PartKind::Integrator)
                && part.parameters.get("limitMode").and_then(Value::as_str) == Some("clamp")
            {
                part.parameters.remove("limitMode");
            }
            if part
                .parameters
                .get(phase_shift::LEGS)
                .is_some_and(phase_shift::is_default)
                && part.kind.known() == Some(PartKind::PhaseShiftPwm)
            {
                part.parameters.remove(phase_shift::LEGS);
            }
            if part.kind.known() == Some(PartKind::Sine) {
                if part.parameters["phase_deg"].as_f64() == Some(0.0) {
                    part.parameters.remove("phase_deg");
                }
                if part.parameters["thetaOutput"].as_str() == Some("off") {
                    part.parameters.remove("thetaOutput");
                }
            }
        }
        let mut bytes = serde_json::to_vec_pretty(&stored).expect("serializable circuit");
        bytes.push(b'\n');
        bytes
    }

    pub fn revision(&self) -> String {
        revision(&self.to_bytes())
    }

    /// Identity of a run's inputs, including channel selection. Start from the
    /// normalized document so new fields count unless explicitly excluded.
    pub fn simulation_revision(&self) -> String {
        let mut inputs = self.simulation_inputs();
        let model = inputs.simulation.model.take();
        let mut bytes = serde_json::to_vec(&inputs).expect("serializable circuit");
        // Files before v36 stored the integration method last but for the
        // model. Every circuit now uses the former default, so runs saved
        // with it still match.
        assert!(bytes.ends_with(b"}}"), "simulation is the last field");
        bytes.truncate(bytes.len() - 2);
        bytes.extend_from_slice(br#","integrationMethod":"trapezoidal""#);
        if let Some(model) = model {
            bytes.extend_from_slice(format!(r#","model":{}"#, Value::from(model)).as_bytes());
        }
        bytes.extend_from_slice(b"}}");
        revision(&bytes)
    }

    fn simulation_inputs(&self) -> Circuit {
        let mut circuit = self.0.clone();
        // Keep the bytes hashed by 0.17.0 even when FILE_VERSION advances.
        // Migrated values and connections still participate in the hash.
        // If unchanged JSON would simulate differently, bump this to the new format version.
        circuit.version = 31;
        circuit.layout.clear();
        circuit.bends = None;
        circuit.routes.clear();
        for definition in circuit.subcircuits.values_mut() {
            definition.layout.clear();
            definition.bends = None;
            definition.routes.clear();
            definition.source = None;
        }
        // Net IDs determine node ordering, but terminals within a net
        // are addressed by name, independent of their order in the file.
        for pins in circuit.nets.values_mut().chain(
            circuit
                .subcircuits
                .values_mut()
                .flat_map(|definition| definition.nets.values_mut()),
        ) {
            pins.sort_unstable();
        }
        for part in circuit.parts.values_mut().chain(
            circuit
                .subcircuits
                .values_mut()
                .flat_map(|definition| definition.parts.values_mut()),
        ) {
            part.show_name = None;
            part.show_value = None;
            // Only these built-ins use these keys for geometry. A block
            // can have variables of the same names that affect the result.
            if subcircuit::is_port(&part.kind) {
                part.parameters.remove("side");
            } else if part.kind.known().is_some_and(InputList::supports) {
                part.parameters.remove(input_list::ICON_SHAPE);
            } else if part.kind.known() == Some(PartKind::Nmos)
                && part.parameters.get(BODY_DIODE_FORWARD_VOLTAGE) == Some(&0.0.into())
            {
                // Absent from the bytes that 0.17.0 hashed, with the same result.
                part.parameters.remove(BODY_DIODE_FORWARD_VOLTAGE);
            }
        }
        circuit
    }

    /// Original expressions and their requested values for run and sweep reports.
    pub fn interval_formulas(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.0.interval_formulas()
    }

    pub fn requested_intervals(&self) -> Result<(f64, Option<f64>), Error> {
        let simulation = &self.numeric().0.simulation;
        Ok((simulation.time_step()?, simulation.output_step()?))
    }

    pub fn stop_time_s(&self) -> f64 {
        self.0.simulation.stop_time_s
    }

    pub fn output_start_s(&self) -> f64 {
        self.0.simulation.output_start_s.unwrap_or(0.0)
    }

    pub(crate) fn circuit(&self) -> &Circuit {
        &self.0
    }

    pub(crate) fn control_parts(&self) -> impl Iterator<Item = (&str, &Part)> {
        self.0.parts.iter().filter_map(|(id, part)| {
            let definition = part.kind.definition().expect("validated part");
            (definition.is_control()
                || part.kind.known() == Some(PartKind::Sine)
                    && theta_output_enabled(&part.parameters))
            .then_some((id.as_str(), part))
        })
    }

    /// Missing terminals are diagnosed separately from file/operation validation.
    pub fn inspect(&self) -> Inspection<'_> {
        let mut inspection = self.inspect_with_connections(self.0.connections());
        if let Ok(Cow::Owned(flat)) = self.flatten() {
            inspection.measurements.extend(
                part_catalog::recorded_measurements(&flat.0)
                    .into_iter()
                    .filter(|(_, measurement)| measurement.part_path.contains('/')),
            );
        }
        inspection
    }

    /// Channels keyed by their run names, including configured quantities in each instance.
    pub fn recorded_measurements(&self) -> Result<BTreeMap<String, PartMeasurement>, Error> {
        Ok(part_catalog::recorded_measurements(&self.flatten()?.0))
    }

    pub fn recorded_channel_units(&self) -> Result<BTreeMap<String, &'static str>, Error> {
        Ok(self
            .recorded_measurements()?
            .into_iter()
            .map(|(name, m)| (name, m.measurement.unit))
            .collect())
    }

    /// Map recorded channel names to the parts that created them, in run snapshot scope.
    pub fn recorded_channel_paths(&self) -> Result<BTreeMap<String, String>, Error> {
        Ok(self
            .recorded_measurements()?
            .into_iter()
            .map(|(name, measurement)| (name, measurement.part_path))
            .collect())
    }

    pub(crate) fn inspect_with_connections<'a>(
        &'a self,
        connections: Connections<'a>,
    ) -> Inspection<'a> {
        let pin_nets = self.0.pin_nets();
        let resolved_pin_nets = pin_nets
            .keys()
            .map(|pin| (pin.clone(), connections.net_of(pin)))
            .collect();
        let pin_positions = pin_positions(&self.0.parts, &self.0.layout);
        let mut measurements = BTreeMap::new();
        let mut transformer_conventions = BTreeMap::new();
        for (id, part) in &self.0.parts {
            let definition = part.kind.definition().expect("validated part");
            if part.kind.known() == Some(PartKind::IdealTransformer) {
                transformer_conventions.insert(id.as_str(), part_catalog::TRANSFORMER_CONVENTION);
            }
            if part.state.is_none()
                && let Some(mut measurement) = definition.measurement
            {
                if part.kind.known() == Some(PartKind::VoltageProbe)
                    && connections
                        .flow(&format!("{id}.p"))
                        .is_some_and(|flow| flow.is_signal())
                {
                    measurement.quantity = "output";
                    measurement.unit = RecordQuantity::Output.unit();
                }
                measurements.insert(
                    id.clone(),
                    PartMeasurement {
                        part_path: id.clone(),
                        measurement,
                    },
                );
            }
        }
        let missing_pins = pin_nets
            .iter()
            .filter(|(_, net)| net.is_none())
            .map(|(pin, _)| pin.clone())
            .collect();
        Inspection {
            document: self,
            revision: self.revision(),
            simulation_revision: self.simulation_revision(),
            evaluated: self.evaluated_parameters(),
            pin_nets,
            resolved_pin_nets,
            pin_positions,
            measurements,
            transformer_conventions,
            missing_pins,
            label_warnings: connections.warnings,
            subcircuits: self.subcircuit_info(),
            instances: self.instance_info(),
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

fn pin_positions(
    parts: &BTreeMap<String, Part>,
    placements: &BTreeMap<String, Placement>,
) -> BTreeMap<String, [i64; 2]> {
    let mut positions = BTreeMap::new();
    for (id, part) in parts {
        let position = placements.get(id).copied().unwrap_or_default();
        for (pin, offset, _) in part.pins() {
            positions.insert(format!("{id}.{pin}"), position.pin_position(offset));
        }
    }
    positions
}

impl Circuit {
    /// Canonical orientation and parameter defaults, in definitions too.
    fn normalize(&mut self) {
        let layouts = std::iter::once(&mut self.layout).chain(
            self.subcircuits
                .values_mut()
                .map(|definition| &mut definition.layout),
        );
        for position in layouts.flat_map(|layout| layout.values_mut()) {
            position.normalize_orientation();
        }
        for part in self.parts.values_mut() {
            part.normalize_parameters();
        }
        for definition in self.subcircuits.values_mut() {
            for part in definition.parts.values_mut() {
                part.normalize_parameters();
            }
        }
    }

    fn recording_error(&self, id: &str, part: &Part, definition: PartDefinition) -> Error {
        let (always_recorded, always_recorded_channel) = if part.kind.known()
            == Some(PartKind::VoltageProbe)
        {
            part_catalog::probe_recording(self, id).map_or((None, None), |(quantity, channel)| {
                (Some(quantity), Some(channel))
            })
        } else {
            (definition.always_recorded(), None)
        };
        Error::invalid(id, "part does not support waveform recording").with_candidates(
            Candidates::Recording {
                recordable: definition.recordable(theta_output_enabled(&part.parameters)),
                always_recorded,
                always_recorded_channel,
            },
        )
    }

    pub(crate) fn pin_nets(&self) -> BTreeMap<String, Option<&str>> {
        let mut pin_nets = BTreeMap::new();
        for (id, part) in &self.parts {
            for (pin, _, _) in part.pins() {
                pin_nets.insert(format!("{id}.{pin}"), None);
            }
        }
        for (net, pins) in &self.nets {
            for pin in pins {
                *pin_nets.get_mut(pin).expect("validated terminal") = Some(net.as_str());
            }
        }
        pin_nets
    }

    fn validate(&self) -> Result<(), Error> {
        self.validate_batch_state(false)?;
        self.validate_clock_inputs()?;
        self.validate_definitions(false)
    }

    /// Paste needs valid parts and wiring for later operations in the batch.
    /// Formula, transfer mode and numeric domain checks run on the final batch.
    fn validate_batch_state(&self, pending: bool) -> Result<(), Error> {
        self.validate_sheet(pending, pending)
    }

    /// `pending_clocks` leaves clock references that cross a subcircuit
    /// boundary to the final batch.
    fn validate_sheet(&self, pending_expressions: bool, pending_clocks: bool) -> Result<(), Error> {
        let validate_part_clock = |id: &str, part: &Part| {
            if pending_clocks
                && part
                    .clock_references()
                    .any(|reference| reference.contains(['@', '/']))
            {
                return part.sample_timing(id).map(|_| ());
            }
            self.validate_part_clock(id, part)
        };
        if self.version != FILE_VERSION {
            return Err(Error::invalid(
                "version",
                format!("unsupported circuit version: {}", self.version),
            ));
        }
        // Draft operations validate topology before variables and both interval
        // expressions have their final values. Only validate the resolved grid.
        if !pending_expressions && self.scope.is_none() {
            self.simulation.validate()?;
        }
        for (id, part) in &self.parts {
            if !identifier(id) {
                return Err(Error::invalid(id, "invalid part ID"));
            }
            let definition = part.kind.definition().ok_or_else(|| {
                Error::invalid(id, format!("unsupported part type: {}", part.kind))
                    .with_part_types(part.kind.as_str())
            })?;
            let kind = definition.kind;
            part_catalog::validate_state(id, kind, part.state)?;
            part.validate_captions(id, kind)?;
            if kind == PartKind::Subcircuit {
                if part.record != Record::default() {
                    return Err(self.recording_error(id, part, definition));
                }
                self.validate_instance(id, part, pending_expressions)?;
                continue;
            }
            if part.definition.is_some() {
                return Err(Error::invalid(
                    id,
                    "definition is only for subcircuit parts",
                ));
            }
            if !part.clock_inputs.is_empty() {
                return Err(Error::invalid(
                    id,
                    "clockInputs is only for subcircuit parts",
                ));
            }
            if definition.is_port() && self.scope.is_none() {
                return Err(Error::invalid(
                    id,
                    format!(
                        "{} belongs inside a subcircuit definition (subcircuits.NAME.parts)",
                        part.kind
                    ),
                ));
            }
            if [
                RecordQuantity::Voltage,
                RecordQuantity::Current,
                RecordQuantity::Output,
            ]
            .into_iter()
            .any(|quantity| {
                part.record.enabled(quantity)
                    && !definition
                        .recordable(theta_output_enabled(&part.parameters))
                        .contains(&quantity)
            }) {
                return Err(self.recording_error(id, part, definition));
            }
            match kind {
                PartKind::Sampler => {
                    if part.parameters.len() != 1 || !part.parameters.contains_key("soc") {
                        return Err(Error::invalid(
                            id,
                            "Sampler requires a single soc parameter",
                        ));
                    }
                    validate_part_clock(id, part)?;
                    continue;
                }
                PartKind::Sum | PartKind::Multiply => {
                    InputList::read(kind, id, &part.parameters)?;
                    continue;
                }
                PartKind::And | PartKind::Or | PartKind::Xor => {
                    math_block::validate_logic(kind, id, &part.parameters)?;
                    continue;
                }
                PartKind::MathFunction => {
                    math_block::validate_parameters(id, &part.parameters)?;
                    continue;
                }
                // The terminals follow from the count, so it is never a formula.
                PartKind::PhaseShiftPwm => {
                    phase_shift::legs(id, part.parameters.get(phase_shift::LEGS))?;
                }
                PartKind::TransferFunction => {
                    if !pending_expressions {
                        TransferFunction::read(id, &part.parameters)?;
                    }
                    continue;
                }
                PartKind::Label => {
                    if part.parameters.len() != 1 {
                        return Err(Error::invalid(id, "Label requires a single text parameter"));
                    }
                    connections::read_text(id, part.parameters.get("text"))?;
                    continue;
                }
                PartKind::DcCurrent
                | PartKind::Dc
                | PartKind::Sine
                | PartKind::SignalVoltage
                | PartKind::SignalCurrent
                | PartKind::Resistor
                | PartKind::VariableResistor
                | PartKind::Inductor
                | PartKind::Capacitor
                | PartKind::IdealTransformer
                | PartKind::Ground
                | PartKind::Diode
                | PartKind::Nmos
                | PartKind::TimedSwitch
                | PartKind::Pwm
                | PartKind::DutyPwm
                | PartKind::DigitalPwm
                | PartKind::Carrier
                | PartKind::Comparator
                | PartKind::Voltmeter
                | PartKind::Ammeter
                | PartKind::VoltageProbe
                | PartKind::VoltageSensor
                | PartKind::CurrentSensor
                | PartKind::Constant
                | PartKind::Step
                | PartKind::Ramp
                | PartKind::Atan2
                | PartKind::AbcToAlphaBeta
                | PartKind::AlphaBetaToAbc
                | PartKind::AlphaBetaToDq
                | PartKind::DqToAlphaBeta
                | PartKind::Gain
                | PartKind::Limiter
                | PartKind::Integrator
                | PartKind::Pi
                | PartKind::LowPassFilter
                | PartKind::NotchFilter
                | PartKind::PrController
                | PartKind::Type2
                | PartKind::LeadLag
                | PartKind::AcInjection
                | PartKind::Not
                | PartKind::Sin
                | PartKind::Cos
                | PartKind::Port
                | PartKind::InputPort
                | PartKind::OutputPort
                | PartKind::Subcircuit => {}
            }
            for (key, value) in &part.parameters {
                if key == "sampleClock" && part.supports_sample_clock() {
                    validate_part_clock(id, part)?;
                    continue;
                }
                if choice_parameter(id, &part.kind, key, value)?.is_some() {
                    continue;
                }
                if !definition.defaults.iter().any(|(name, _)| name == key) {
                    let error = Error::invalid(id, format!("unknown parameter: {key}"));
                    return Err(if kind.is_filter() {
                        error.at("domain", variables::parameter_path(id, key))
                    } else {
                        error
                    });
                }
                if !(pending_expressions && value.is_string())
                    && library::unlimited(kind, key, value).is_none()
                {
                    numeric_parameter(id, key, value)?;
                }
            }
            for key in definition.defaults.iter().map(|(key, _)| key).chain(
                definition
                    .choices
                    .iter()
                    .filter_map(|(key, _)| (!optional_choice(key)).then_some(key)),
            ) {
                if !part.parameters.contains_key(*key)
                    && !definition.optional_numbers().any(|(name, _)| name == *key)
                {
                    let error = Error::invalid(id, format!("missing parameter: {key}"));
                    return Err(if kind.is_filter() {
                        error.at("domain", variables::parameter_path(id, key))
                    } else {
                        error
                    });
                }
            }
        }
        if !pending_expressions {
            for (id, part) in &self.parts {
                library::validate_numeric_domains(id, part)?;
            }
        }
        let mut connected = std::collections::BTreeSet::new();
        for (id, pins) in &self.nets {
            if !identifier(id) {
                return Err(Error::invalid(id, "invalid net ID"));
            }
            for pin in pins {
                self.require_pin(pin)?;
                if !connected.insert(pin) {
                    return Err(Error::invalid(pin, "multiply connected terminal"));
                }
            }
            self.validate_net(pins.iter().map(String::as_str))?;
        }
        for (id, pos) in &self.layout {
            self.require_part(id)?;
            if !matches!(pos.rotation, None | Some(0 | 90 | 180 | 270)) {
                return Err(Error::invalid(id, "invalid rotation"));
            }
        }
        if let Some(bends) = &self.bends {
            for pin in bends.keys() {
                self.require_pin(pin)?;
            }
        }
        self.connections().validate(self)
    }

    fn require_part(&self, id: &str) -> Result<&Part, Error> {
        self.parts
            .get(id)
            .ok_or_else(|| Error::invalid(id, "unknown part"))
    }

    fn set_caption(&mut self, id: &str, caption: Caption, show: bool) -> Result<(), Error> {
        self.parts
            .get_mut(id)
            .ok_or_else(|| Error::invalid(id, "unknown part"))?
            .set_caption(id, caption, show)
    }

    pub(crate) fn require_pin(&self, terminal: &str) -> Result<PinKind, Error> {
        if let Some((id, pin)) = terminal.split_once('.')
            && let Some(part) = self.parts.get(id)
        {
            if part.kind.known() == Some(PartKind::Subcircuit) && part.definition.is_none() {
                return Err(Error::missing_block_definition(id));
            }
            if matches!(
                part.kind.known(),
                Some(
                    PartKind::Sum
                        | PartKind::Multiply
                        | PartKind::MathFunction
                        | PartKind::PhaseShiftPwm
                        | PartKind::And
                        | PartKind::Or
                        | PartKind::Xor
                        | PartKind::Subcircuit
                )
            ) || matches!(pin, "zero" | "theta")
            {
                if let Some((_, _, kind)) = part.pins().into_iter().find(|(name, _, _)| name == pin)
                {
                    return Ok(kind);
                }
            } else {
                let definition = part.kind.definition().expect("validated part");
                if definition.pins.contains(&pin) {
                    return Ok(definition.pin_kind(pin));
                }
            }
            let error = if part.kind.known() == Some(PartKind::Sine) && pin == "theta" {
                let condition = part_catalog::THETA_ENABLED_WHEN;
                Error::invalid(
                    terminal,
                    format!("Cannot connect hidden terminal {terminal} unless {condition}"),
                )
            } else if part.kind.known() == Some(PartKind::Multiply)
                && matches!(pin, "a" | "b" | "num" | "den")
            {
                Error::invalid(terminal, "unknown terminal").with_hint(
                    "Inputs of multiply are numbered: use in1 for a or num, and in2 for b or den",
                )
            } else {
                Error::invalid(terminal, "unknown terminal")
            };
            return Err(error.with_candidates(Candidates::Terminals {
                valid_terminals: part.pins().into_iter().map(|(pin, _, _)| pin).collect(),
            }));
        }
        Err(
            Error::invalid(terminal, "unknown terminal").with_candidates(
                Candidates::TerminalParts {
                    valid_part_ids: self.parts.keys().cloned().collect(),
                },
            ),
        )
    }

    fn validate_net<'a>(
        &self,
        terminals: impl Iterator<Item = &'a str> + Clone,
    ) -> Result<(), Error> {
        let mut domain: Option<(&str, bool)> = None;
        let mut output = None;
        for terminal in terminals.clone() {
            let kind = self.require_pin(terminal)?;
            if matches!(kind, PinKind::VoltageProbe | PinKind::NetLabel) {
                continue;
            }
            if let Some((first, signal)) = domain
                && kind.is_signal() != signal
            {
                if let Some(id) = terminals
                    .filter_map(|pin| pin.rsplit_once('.').map(|(id, _)| id))
                    .find(|id| {
                        self.parts
                            .get(*id)
                            .is_some_and(|p| p.kind.known() == Some(PartKind::AcInjection))
                    })
                {
                    let mut error = Error::invalid(
                        id,
                        format!(
                            "{id}: AC injection requires a signal net, got {first}, {terminal}"
                        ),
                    );
                    error.code = "invalidInjection";
                    return Err(error
                        .with_reason("injectionRequiresSignal")
                        .related([first, terminal]));
                }
                return Err(Error::invalid(
                    terminal,
                    format!("Cannot connect signal and electrical terminals: {first}, {terminal}"),
                )
                .with_reason("mixedTerminalDomains")
                .related([first, terminal]));
            }
            domain.get_or_insert((terminal, kind.is_signal()));
            if kind == PinKind::SignalOutput {
                if let Some(previous) = output
                    && previous != terminal
                {
                    return Err(Error::invalid(
                        terminal,
                        format!("Signal net has multiple outputs: {previous}, {terminal}"),
                    )
                    .with_reason("multipleSignalOutputs")
                    .related([previous, terminal]));
                }
                output = Some(terminal);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Interval {
    Seconds(f64),
    Formula(String),
}

impl Interval {
    fn type_error(key: &str) -> Error {
        Error::invalid(
            key,
            "Expected a number of seconds or a numeric expression string",
        )
        .at("syntax", format!("/simulation/{key}"))
    }

    fn seconds(&self, key: &str) -> Result<f64, Error> {
        match self {
            Self::Seconds(value) => Ok(*value),
            Self::Formula(_) => Err(Error::invalid(
                key,
                "Resolve the simulation interval before using it",
            )
            .at("unresolvedInterval", format!("/simulation/{key}"))),
        }
    }
}

impl Simulation {
    pub(crate) fn time_step(&self) -> Result<f64, Error> {
        self.time_step_s.seconds("timeStep_s")
    }

    pub(crate) fn output_step(&self) -> Result<Option<f64>, Error> {
        self.output_step_s
            .as_ref()
            .map(|step| step.seconds("outputStep_s"))
            .transpose()
    }

    fn set_interval(&mut self, key: &str, value: Interval) {
        match key {
            "timeStep_s" => self.time_step_s = value,
            "outputStep_s" => self.output_step_s = Some(value),
            _ => unreachable!("interval key"),
        }
    }
    /// Keep an explicit recording grid intact when applying a smaller step.
    pub(crate) fn step_at_most(&self, limit: f64) -> Option<f64> {
        let mut candidate = self.clone();
        candidate.time_step_s = Interval::Seconds(limit);
        if let Some(output) = self.output_step().ok()?
            && candidate.validate().is_err()
        {
            candidate.time_step_s = Interval::Seconds(output / (output / limit).ceil());
        }
        candidate.validate().ok()?;
        candidate.time_step().ok()
    }

    fn validate(&self) -> Result<(), Error> {
        if let Some(model) = &self.model
            && model != "mna"
        {
            return Err(Error::invalid(
                "simulation.model",
                format!("unsupported simulation model: {model}"),
            ));
        }
        let time_step = self.time_step()?;
        for (name, value) in [("timeStep_s", time_step), ("stopTime_s", self.stop_time_s)] {
            if !value.is_finite() || value <= 0.0 {
                return Err(
                    Error::invalid(name, "expected positive finite simulation time")
                        .at("invalidSimulationTime", format!("/simulation/{name}"))
                        .with_range(value, json!({"exclusiveMinimum":0})),
                );
            }
        }
        if let Some(start) = self.output_start_s
            && !(0.0..self.stop_time_s).contains(&start)
        {
            return Err(Error::invalid(
                "outputStart_s",
                "recording start time must be at least 0 and less than stopTime_s",
            )
            .at("invalidOutputStart", "/simulation/outputStart_s".into())
            .related_path("/simulation/stopTime_s".into())
            .with_range(
                start,
                json!({"minimum":0,"exclusiveMaximum":self.stop_time_s}),
            ));
        }
        if let Some(step) = self.output_step()? {
            let ratio = step / time_step;
            let rounded = ratio.round();
            if !(1.0..=1e12).contains(&rounded) || (ratio - rounded).abs() > 1e-8 {
                return Err(Error::invalid(
                    "outputStep_s",
                    "must be a positive integer multiple of timeStep_s",
                )
                .at("invalidOutputStep", "/simulation/outputStep_s".into())
                .related_path("/simulation/timeStep_s".into())
                .with_range(
                    step,
                    json!({
                        "multipleOf": time_step,
                        "minMultiple": 1,
                        "maxMultiple": 1_000_000_000_000u64
                    }),
                ));
            }
        }
        Ok(())
    }
}

fn identifier(id: &str) -> bool {
    let mut bytes = id.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'a'..=b'z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn integer<'de, D: Deserializer<'de>>(input: D) -> Result<i32, D::Error> {
    let number = f64::deserialize(input)?;
    let integer = number as i32;
    if f64::from(integer) == number {
        Ok(integer)
    } else {
        Err(D::Error::custom("expected a 32-bit integer"))
    }
}

fn optional_integer<'de, D: Deserializer<'de>>(input: D) -> Result<Option<i32>, D::Error> {
    integer(input).map(Some)
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

fn optional_map<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<BTreeMap<String, T>>, D::Error> {
    unique_map(input).map(Some)
}

pub(crate) fn unique_map<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Unique<T>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Unique<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
            output.write_str("an object with unique keys")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some(key) = input.next_key::<String>()? {
                if map.contains_key(&key) {
                    return Err(A::Error::custom(format!("duplicate key: {key}")));
                }
                map.insert(key, input.next_value()?);
            }
            Ok(map)
        }
    }

    input.deserialize_map(Unique(std::marker::PhantomData))
}
