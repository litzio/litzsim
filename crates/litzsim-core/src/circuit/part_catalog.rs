//! Read-only authoring metadata for the core circuit library.

use super::variables::COEFFICIENT_KEYS;
use super::{
    CLARKE_KINDS, Circuit, Document, Error, Measurement, NOT_KIND, Part, PartState, PinKind,
    RecordQuantity, SIGNAL_CURRENT_KIND, SIGNAL_VOLTAGE_KIND, TRANSFER_FUNCTION_KIND,
    TRANSFORMER_KIND, TRANSFORMER_PINS, TURNS_RATIO, math_block, part_definition,
    subcircuit::Subcircuit, variables::pointer_token,
};
use crate::waves::Channel;
use serde::Serialize;
use serde_json::{Value, json};
use std::{borrow::Cow, collections::BTreeMap};

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformerConvention {
    ratio_parameter: &'static str,
    voltage_relation: &'static str,
    current_relation: &'static str,
    primary_pins: [&'static str; 2],
    secondary_pins: [&'static str; 2],
    dot_pins: [&'static str; 2],
    reference_direction: &'static str,
}

pub(super) const TRANSFORMER_CONVENTION: TransformerConvention = TransformerConvention {
    ratio_parameter: TURNS_RATIO,
    voltage_relation: "v1 = n * v2",
    current_relation: "i2 = -n * i1",
    primary_pins: [TRANSFORMER_PINS[0], TRANSFORMER_PINS[1]],
    secondary_pins: [TRANSFORMER_PINS[2], TRANSFORMER_PINS[3]],
    dot_pins: [TRANSFORMER_PINS[0], TRANSFORMER_PINS[2]],
    reference_direction: "n is turnsRatio. On each winding voltage is dot minus undotted and positive current enters the dot.",
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartInfo<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    bypass: Option<Bypass>,
    id_prefix: &'static str,
    pins: Vec<PinInfo>,
    default_parameters: BTreeMap<String, Value>,
    parameters: BTreeMap<String, ParameterInfo>,
    recordable: &'static [RecordQuantity],
    #[serde(skip_serializing_if = "Option::is_none")]
    recordable_with_theta: Option<&'static [RecordQuantity]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_recording: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recording_cases: Option<Value>,
    always_recorded: Option<RecordQuantity>,
    measurement: Option<Measurement>,
    recording_polarity: Option<[&'static str; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transformer_convention: Option<TransformerConvention>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel_models: Option<KernelModels>,
    #[serde(skip_serializing_if = "Option::is_none")]
    convention: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Bypass {
    Short,
    SignalThrough,
}

impl Bypass {
    pub(super) fn pins(self) -> [&'static str; 2] {
        match self {
            Self::Short => ["p", "n"],
            Self::SignalThrough => ["in", "out"],
        }
    }
}

pub(super) fn bypass(kind: &str) -> Option<Bypass> {
    match kind {
        "resistor" | "inductor" => Some(Bypass::Short),
        TRANSFER_FUNCTION_KIND
        | "gain"
        | "sampler"
        | "limiter"
        | "integrator"
        | "pi"
        | NOT_KIND
        | "sin"
        | "cos" => Some(Bypass::SignalThrough),
        _ => None,
    }
}

pub(super) fn validate_state(id: &str, kind: &str, state: Option<PartState>) -> Result<(), Error> {
    if state == Some(PartState::Bypassed) && bypass(kind).is_none() {
        let advice = match kind {
            "capacitor" | "dc" | "sine" | SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND => {
                ". Use disabled to exclude it from simulation"
            }
            _ => "",
        };
        return Err(
            Error::invalid(id, format!("Cannot bypass {id} ({kind}){advice}")).at(
                "unsupportedBypass",
                format!("/parts/{}/state", pointer_token(id)),
            ),
        );
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PinInfo {
    name: Cow<'static, str>,
    kind: PinKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled_when: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ParameterInfo {
    unit: Option<&'static str>,
    default: Value,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    choices: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    used_when: Option<&'static str>,
}

#[derive(Debug, Serialize)]
struct KernelModels {
    finite: &'static str,
}

const RADIAN_OUTPUTS: [(&str, &str); 2] = [("sine", "theta"), ("atan2", "out")];

fn output_unit(kind: &str, pin: &str) -> &'static str {
    if RADIAN_OUTPUTS.contains(&(kind, pin)) {
        "rad"
    } else {
        RecordQuantity::Output.unit()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartMeasurement {
    pub part_path: String,
    #[serde(flatten)]
    pub measurement: Measurement,
}

impl Document {
    /// Authored recording sources and state exclusions, even when the circuit cannot run.
    pub fn configured_recordings(&self) -> BTreeMap<String, Option<PartState>> {
        self.configured_parts(|part| {
            !part.record.is_off()
                || part_definition(&part.kind)
                    .expect("validated part")
                    .always_recorded()
                    .is_some()
        })
    }

    /// Include disabled instances even if their removal makes flattening fail.
    pub fn configured_injections(&self) -> BTreeMap<String, Option<PartState>> {
        self.configured_parts(|part| part.kind == super::AC_INJECTION_KIND)
    }

    fn configured_parts(&self, matches: fn(&Part) -> bool) -> BTreeMap<String, Option<PartState>> {
        let mut paths = BTreeMap::new();
        collect_parts(
            &self.0.parts,
            self.0.definitions(),
            "",
            false,
            matches,
            &mut paths,
        );
        paths
    }
}

fn collect_parts(
    parts: &BTreeMap<String, Part>,
    definitions: &BTreeMap<String, Subcircuit>,
    prefix: &str,
    ancestor_disabled: bool,
    matches: fn(&Part) -> bool,
    paths: &mut BTreeMap<String, Option<PartState>>,
) {
    for (id, part) in parts {
        if let Some(name) = part.definition.as_deref() {
            collect_parts(
                &definitions[name].parts,
                definitions,
                &format!("{prefix}{id}/"),
                ancestor_disabled || part.state == Some(PartState::Disabled),
                matches,
                paths,
            );
        } else if matches(part) {
            let state = if ancestor_disabled {
                Some(PartState::Disabled)
            } else {
                part.state
            };
            paths.insert(format!("{prefix}{id}"), state);
        }
    }
}

/// Recorded channels of the flat circuit, with their owning part IDs.
pub(super) fn recorded_measurements(circuit: &Circuit) -> BTreeMap<String, PartMeasurement> {
    let connections = circuit.connections();
    let mut channels = BTreeMap::new();
    for (id, part) in &circuit.parts {
        let describe = |measurement| PartMeasurement {
            part_path: id.clone(),
            measurement,
        };
        let definition = part_definition(&part.kind).expect("validated part");
        let mut always = definition.always_recorded();
        if part.kind == "voltageProbe"
            && let Some(net) = connections.net_of(&format!("{id}.p"))
            && connections.nets[net].signal
        {
            if let Some((kind, pin)) = connections.nets[net].terminals.iter().find_map(|terminal| {
                let (driver, pin) = terminal.split_once('.')?;
                (circuit.require_pin(terminal).ok()? == PinKind::SignalOutput)
                    .then_some((circuit.parts[driver].kind.as_str(), pin))
            }) {
                channels.insert(
                    id.clone(),
                    describe(Measurement {
                        quantity: "output",
                        unit: output_unit(kind, pin),
                        from_pin: "p",
                        to_pin: None,
                    }),
                );
            }
            always = None;
        }
        for (quantity, name) in [
            (RecordQuantity::Voltage, "voltage"),
            (RecordQuantity::Current, "current"),
        ] {
            if part.record.enabled(quantity) || always == Some(quantity) {
                let unit = quantity.unit();
                let measurement = definition.measurement.unwrap_or_else(|| {
                    let [from_pin, to_pin] =
                        definition.recording_pins.expect("recording terminals");
                    Measurement {
                        quantity: name,
                        unit,
                        from_pin,
                        to_pin: Some(to_pin),
                    }
                });
                channels.insert(Channel::part_name(id, unit), describe(measurement));
            }
        }
        if part.record.output {
            let mut pins: Vec<_> = definition
                .pins
                .iter()
                .copied()
                .filter(|pin| {
                    definition.pin_kind(pin) == PinKind::SignalOutput
                        && (*pin != "zero" || super::zero_pin_enabled(&part.parameters))
                })
                .collect();
            if part.kind == super::DIGITAL_PWM_KIND {
                // The remaining recorded digital-PWM values are solver-owned,
                // with no terminal on the symbol.
                pins.extend(["shadow", "duty", "socTick", "isrTick", "loadTick"]);
            }
            for pin in pins {
                channels.insert(
                    Channel::part_name(id, pin),
                    describe(Measurement {
                        quantity: "output",
                        unit: output_unit(&part.kind, pin),
                        from_pin: pin,
                        to_pin: None,
                    }),
                );
            }
        }
    }
    channels
}

fn probe_recording_cases() -> Value {
    let units: BTreeMap<_, _> = RADIAN_OUTPUTS
        .into_iter()
        .map(|(kind, pin)| (format!("{kind}.{pin}"), output_unit(kind, pin)))
        .collect();
    json!({
        "electrical": {
            "quantity": RecordQuantity::Voltage, "channel": "<ID>_V", "unit": RecordQuantity::Voltage.unit()
        },
        "signal": {
            "quantity": RecordQuantity::Output, "channel": "<ID>",
            "defaultUnit": RecordQuantity::Output.unit(), "unitsByDriver": units
        }
    })
}

pub(super) fn probe_recording(circuit: &Circuit, id: &str) -> Option<(RecordQuantity, Channel)> {
    // Recovery can run before the original graph has been validated. Check a
    // draft with recording flags removed, preserving the first error on failure.
    let mut draft = circuit.clone();
    for part in draft.parts.values_mut() {
        part.record = Default::default();
    }
    draft.validate_batch_state(true).ok()?;
    let connections = draft.connections();
    let net = &connections.nets[connections.net_of(&format!("{id}.p"))?];
    if net.signal {
        let (kind, pin) = net.terminals.iter().find_map(|terminal| {
            let (driver, pin) = terminal.split_once('.')?;
            let part = &draft.parts[driver];
            part.pins()
                .iter()
                .any(|(name, _, kind)| name == pin && *kind == PinKind::SignalOutput)
                .then_some((part.kind.as_str(), pin))
        })?;
        Some((
            RecordQuantity::Output,
            Channel {
                name: id.into(),
                unit: output_unit(kind, pin).into(),
            },
        ))
    } else {
        let quantity = RecordQuantity::Voltage;
        Some((
            quantity,
            Channel {
                name: format!("{id}_{}", quantity.unit()),
                unit: quantity.unit().into(),
            },
        ))
    }
}

pub fn part_info(kind: &str) -> Option<PartInfo<'_>> {
    let definition = part_definition(kind)?;
    let part = Part {
        kind: kind.into(),
        definition: None,
        record: Default::default(),
        show_name: None,
        state: None,
        block: None,
        parameters: definition.new_parameters(kind, &format!("{}1", definition.id_prefix)),
    };
    let mut pins: Vec<_> = part
        .pins()
        .into_iter()
        .map(|(name, _, kind)| PinInfo {
            name,
            kind,
            enabled_when: None,
        })
        .collect();
    for &name in definition.pins {
        let enabled_when = match (kind, name) {
            ("sine", "theta") => "thetaOutput is zeroToTwoPi or minusPiToPi",
            (_, "zero") => "zeroSequence is on",
            _ => continue,
        };
        pins.push(PinInfo {
            name: name.into(),
            kind: definition.pin_kind(name),
            enabled_when: Some(enabled_when),
        });
    }
    let mut parameters: BTreeMap<_, _> = part
        .parameters
        .iter()
        .map(|(name, value)| {
            let choices = definition
                .choices
                .iter()
                .find_map(|&(key, values)| (key == name).then_some(values))
                .unwrap_or_default();
            (
                name.clone(),
                ParameterInfo {
                    unit: parameter_unit(kind, name),
                    default: value.clone(),
                    choices,
                    used_when: None,
                },
            )
        })
        .collect();
    for &(key, _) in definition.arrays {
        parameters.insert(
            key.into(),
            ParameterInfo {
                unit: None,
                default: part.parameters.get(key).cloned().unwrap_or_default(),
                choices: &[],
                used_when: COEFFICIENT_KEYS
                    .contains(&key)
                    .then_some("Provide numerator and denominator together instead of expression"),
            },
        );
    }
    if part.supports_sample_clock() {
        parameters.insert(
            "sampleClock".into(),
            ParameterInfo {
                unit: None,
                default: Value::Null,
                choices: &[],
                used_when: None,
            },
        );
    }
    let kernel_models = match kind {
        "nmos" => Some(KernelModels {
            finite: "Gate high selects a low finite drain-source resistance. With gate low an intrinsic diode can conduct from s to d; onResistance_ohm applies to both conduction paths (0 selects 10 µΩ). Blocking uses 10 MΩ.",
        }),
        "diode" => Some(KernelModels {
            finite: "Anode a to cathode k. onResistance_ohm sets conduction resistance (0 selects 10 µΩ), and forwardVoltage_V sets the turn-on threshold and fixed drop (default 0 V). Blocking uses 10 MΩ.",
        }),
        _ => None,
    };
    let convention = match kind {
        "sine" => Some(
            "amplitude_V is peak amplitude; positive phase_deg advances the waveform. Enable thetaOutput and record.output to record <ID>_theta in rad.",
        ),
        "voltageProbe" => Some(
            "On an electrical net, records p relative to ground. On a signal net, always records the signal as output.",
        ),
        "label" => {
            Some("New labels use the part ID as text when available. Matching text joins nets.")
        }
        TRANSFORMER_KIND => Some(
            "turnsRatio must be positive. To wire a dc or sine source directly across a winding, set its internalResistance_ohm above zero. Use meters to record winding voltage or current.",
        ),
        "sum" => Some(
            "Each + or - in inputs adds a numbered signal input (in1, in2, ...); | leaves an empty symbol slot. A positive integer specifies that many positive inputs. For control error, use |+- and the round icon with the reference on the left (+) and feedback at the bottom (-).",
        ),
        math_block::KIND => {
            Some("inputCount determines the numbered signal inputs (in1, in2, ...).")
        }
        TRANSFER_FUNCTION_KIND => Some(
            "Use expression or the numerator/denominator pair in descending powers of s. An omitted initialState gives zero states.",
        ),
        SIGNAL_VOLTAGE_KIND => Some("V(p) - V(n) = gain * in."),
        SIGNAL_CURRENT_KIND => Some("I(p -> n) = gain * in."),
        "sin" | "cos" => Some("Input is in radians."),
        "divide" => Some("Output is num / den. An exact zero denominator is replaced with 1e-8."),
        "atan2" => Some("Output is atan2(y, x) in radians."),
        "alphaBetaToDq" | "dqToAlphaBeta" => {
            Some("theta is in radians. At theta = 0, cos aligns a with d and sin aligns a with q.")
        }
        "phaseShiftPwm" => Some(
            "The frequency input is in Hz and phase is in degrees. Positive phase delays gateC and gateD relative to gateA and gateB.",
        ),
        "port" => Some(
            "Only inside a subcircuit definition. Its ID names an electrical terminal of the block. side (left, right, top or bottom) places the terminal on the block; on a side, terminals follow the ports' places in the definition (top to bottom, or left to right).",
        ),
        "inputPort" => Some(
            "Only inside a subcircuit definition. Its ID names a signal input of the block; inside, p drives the definition's net. side places the terminal on the block.",
        ),
        "outputPort" => Some(
            "Only inside a subcircuit definition. Its ID names a signal output of the block; inside, p reads the definition's net. side places the terminal on the block. An unconnected output is allowed.",
        ),
        "subcircuit" => Some(
            "A block that uses definition, an entry of the circuit's subcircuits: {\"type\":\"subcircuit\",\"definition\":\"CurrentLoop\",\"parameters\":{\"Kp\":\"Kp_i\"}}. Its terminals are the definition's port IDs (X1.ref). parameters may set any of the definition's variables to a number or an expression in the variables where the block is placed; others use the definition's values. Expressions inside a definition use only its own variables. Before simulating, X1's parts become X1/L1 and their channels X1/L1_A; labels join only within the same block. Add with {\"op\":\"add\",\"type\":\"subcircuit\",\"definition\":\"CurrentLoop\"}. Create from a selection with apply createSubcircuit, import a definition with litzsim import, or edit it with apply --in NAME.",
        ),
        _ => None,
    };
    let output_recording =
        (CLARKE_KINDS.contains(&kind) || matches!(kind, "sine" | "atan2")).then(|| {
            pins.iter()
                .filter(|pin| pin.kind == PinKind::SignalOutput)
                .map(|pin| {
                    let mut channel = json!({
                        "pin": pin.name, "channel": format!("<ID>_{}", pin.name),
                        "unit": output_unit(kind, &pin.name)
                    });
                    if let Some(condition) = pin.enabled_when {
                        channel["enabledWhen"] = condition.into();
                    }
                    channel
                })
                .collect()
        });
    let is_probe = kind == "voltageProbe";
    Some(PartInfo {
        kind,
        bypass: bypass(kind),
        id_prefix: definition.id_prefix,
        pins,
        default_parameters: part.parameters,
        parameters,
        recordable: definition.recordable(false),
        recordable_with_theta: (kind == "sine").then(|| definition.recordable(true)),
        output_recording,
        recording_cases: is_probe.then(probe_recording_cases),
        always_recorded: if is_probe {
            None
        } else {
            definition.always_recorded()
        },
        measurement: if is_probe {
            None
        } else {
            definition.measurement
        },
        recording_polarity: definition.recording_pins,
        transformer_convention: (kind == TRANSFORMER_KIND).then_some(TRANSFORMER_CONVENTION),
        kernel_models,
        convention,
    })
}

pub(crate) fn parameter_unit(kind: &str, key: &str) -> Option<&'static str> {
    match key.rsplit_once('_').map(|(_, suffix)| suffix) {
        Some("V") => return Some("V"),
        Some("A") => return Some("A"),
        Some("F") => return Some("F"),
        Some("H") => return Some("H"),
        Some("Hz") => return Some("Hz"),
        Some("ohm") => return Some("ohm"),
        Some("deg") => return Some("deg"),
        _ => {}
    }
    Some(match key {
        "slope_per_s" => "signal/s",
        key if key.ends_with("_s") => "s",
        "gain" if kind == SIGNAL_VOLTAGE_KIND => "V/signal",
        "gain" if kind == SIGNAL_CURRENT_KIND => "A/signal",
        TURNS_RATIO | "duty" | "initialDuty" | "initiallyClosed" | "gain" | "inputCount"
        | "waveform" | "kp" => "1",
        "ki" => "1/s",
        "value" | "before" | "after" | "finalValue" | "amplitude_pp" | "offset"
        | "initialValue" | "initialIntegral" | "min" | "max" => "signal",
        _ => return None,
    })
}
