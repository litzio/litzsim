//! Read-only authoring metadata for the core circuit library.

use super::library::{DEFAULT_CLOCK, PartKind, PartKind::*};
use super::variables::COEFFICIENT_KEYS;
use super::{
    BODY_DIODE_FORWARD_VOLTAGE, Circuit, Document, Error, Measurement, PHASE_SHIFT_GATES, Part,
    PartState, PinKind, RecordQuantity, TRANSFORMER_PINS, TURNS_RATIO, phase_shift,
    subcircuit::Subcircuit as BlockDefinition, variables::pointer_token,
};
use crate::waves::Channel;
use serde::Serialize;
use serde_json::{Value, json};
use std::{borrow::Cow, collections::BTreeMap};

pub(super) const THETA_ENABLED_WHEN: &str = "thetaOutput is zeroToTwoPi or minusPiToPi";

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

pub(super) fn bypass(kind: PartKind) -> Option<Bypass> {
    match kind {
        Resistor | Inductor => Some(Bypass::Short),
        TransferFunction | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag | Gain
        | Sampler | Limiter | Integrator | Pi | Not | Sin | Cos => Some(Bypass::SignalThrough),
        DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | VariableResistor | Capacitor
        | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Pwm | DutyPwm
        | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
        | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
        | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta | MathFunction | AcInjection | And | Or | Xor | Port | InputPort
        | OutputPort | Subcircuit => None,
    }
}

/// Kinds that can show a value label on the sheet. The label itself may still
/// be omitted when the value is a default or too long for one line.
pub(crate) fn has_value_label(kind: PartKind) -> bool {
    match kind {
        Resistor | Inductor | Capacitor | DcCurrent | Dc | Sine | Pwm | DutyPwm | DigitalPwm
        | TimedSwitch | IdealTransformer | Constant | Gain | VoltageSensor | CurrentSensor
        | SignalVoltage | SignalCurrent | Limiter | Pi | Step | Ramp | Carrier | PhaseShiftPwm
        | Sampler | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
        | LeadLag | MathFunction | Diode | Nmos => true,
        // An integrator has no gain and its output limits rarely tell one
        // integrator from another. A variable resistor takes its value from a
        // signal and a block holds per-use overrides of its definition.
        Integrator | VariableResistor | Ground | Comparator | Voltmeter | Ammeter
        | VoltageProbe | Label | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc
        | AlphaBetaToDq | DqToAlphaBeta | AcInjection | Not | And | Or | Xor | Sin | Cos | Port
        | InputPort | OutputPort | Subcircuit => false,
    }
}

pub(super) fn validate_state(
    id: &str,
    kind: PartKind,
    state: Option<PartState>,
) -> Result<(), Error> {
    if state == Some(PartState::Bypassed) && bypass(kind).is_none() {
        let advice = match kind {
            Capacitor | DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent => {
                ". Use disabled to exclude it from simulation"
            }
            Resistor | VariableResistor | Inductor | IdealTransformer | Ground | Diode | Nmos
            | TimedSwitch | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator
            | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor | CurrentSensor
            | Constant | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc
            | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi
            | MathFunction | TransferFunction | LowPassFilter | NotchFilter | PrController
            | Type2 | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Port
            | InputPort | OutputPort | Subcircuit => "",
        };
        let kind = kind.as_str();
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
    unit: Option<&'static str>,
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
    /// An editor fills in the default when this value is cleared. Clearing any
    /// other number leaves the choice to the author.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    auxiliary: bool,
    /// The numbers inside a structured value.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    fields: BTreeMap<&'static str, ParameterInfo>,
}

impl ParameterInfo {
    fn new(key: &str, unit: Option<&'static str>, default: Value) -> Self {
        Self {
            unit,
            default,
            choices: &[],
            used_when: None,
            auxiliary: is_auxiliary(key),
            fields: BTreeMap::new(),
        }
    }
}

/// Parasitics, initial conditions and phases. A value that could be the point
/// of the part, such as a dead time or a limit, is not listed.
fn is_auxiliary(key: &str) -> bool {
    matches!(
        key,
        "dcr_ohm"
            | "esr_ohm"
            | "internalResistance_ohm"
            | "onResistance_ohm"
            | "forwardVoltage_V"
            | BODY_DIODE_FORWARD_VOLTAGE
            | "initialCurrent_A"
            | "initialVoltage_V"
            | "initialValue"
            | "initialIntegral"
            | "initialDuty"
            | "phase_deg"
    )
}

/// The numbers a sample clock can hold, in any of its modes.
fn clock_fields() -> BTreeMap<&'static str, ParameterInfo> {
    let (frequency, phase) = DEFAULT_CLOCK;
    [
        ("frequency_Hz", Some("Hz"), frequency),
        ("phase_deg", Some("deg"), phase),
        ("position", Some("1"), 0),
    ]
    .into_iter()
    .map(|(key, unit, default)| (key, ParameterInfo::new(key, unit, default.into())))
    .collect()
}

#[derive(Debug, Serialize)]
struct KernelModels {
    finite: &'static str,
}

/// Signal terminals whose unit is fixed by the block's own equation. Any other
/// signal carries whatever its driver means.
const PIN_UNITS: [(PartKind, &str, &str); 13] = [
    (Sine, "theta", "rad"),
    (VariableResistor, "r", "ohm"),
    (Sin, "in", "rad"),
    (Cos, "in", "rad"),
    (Atan2, "out", "rad"),
    (AlphaBetaToDq, "theta", "rad"),
    (DqToAlphaBeta, "theta", "rad"),
    (PhaseShiftPwm, "frequency", "Hz"),
    (PhaseShiftPwm, "phase", "deg"),
    (PhaseShiftPwm, "phase3", "deg"),
    (PhaseShiftPwm, "phase4", "deg"),
    (PhaseShiftPwm, "phase5", "deg"),
    (PhaseShiftPwm, "phase6", "deg"),
];

pub(crate) fn pin_unit(kind: PartKind, pin: &str) -> Option<&'static str> {
    PIN_UNITS
        .iter()
        .find_map(|&(owner, name, unit)| (owner == kind && name == pin).then_some(unit))
}

fn output_unit(kind: PartKind, pin: &str) -> &'static str {
    pin_unit(kind, pin).unwrap_or(RecordQuantity::Output.unit())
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
                || part
                    .kind
                    .definition()
                    .expect("validated part")
                    .always_recorded()
                    .is_some()
        })
    }

    /// Include disabled instances even if their removal makes flattening fail.
    pub fn configured_injections(&self) -> BTreeMap<String, Option<PartState>> {
        self.configured_parts(|part| part.kind.known() == Some(AcInjection))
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
    definitions: &BTreeMap<String, BlockDefinition>,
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
        let definition = part.kind.definition().expect("validated part");
        let mut always = definition.always_recorded();
        if definition.kind == VoltageProbe
            && let Some(flow) = connections.flow(&format!("{id}.p"))
            && flow.is_signal()
        {
            if let Some((driver, pin)) = flow.output.and_then(|p| p.split_once('.')) {
                let kind = circuit.parts[driver].kind.known().expect("validated part");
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
            if let Some(legs) = part.phase_shift_legs() {
                pins = PHASE_SHIFT_GATES[..2 * legs].to_vec();
            }
            if definition.kind == DigitalPwm {
                // The remaining recorded digital-PWM values are solver-owned,
                // with no terminal on the symbol.
                pins.extend(["shadow", "duty", "socTick", "isrTick", "loadTick"]);
            }
            for pin in pins {
                channels.insert(
                    Channel::part_name(id, pin),
                    describe(Measurement {
                        quantity: "output",
                        unit: output_unit(part.kind.known().expect("validated part"), pin),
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
    let units: BTreeMap<_, _> = PIN_UNITS
        .into_iter()
        .filter(|(kind, pin, _)| kind.definition().pin_kind(pin) == PinKind::SignalOutput)
        .map(|(kind, pin, unit)| (format!("{}.{pin}", kind.as_str()), unit))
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
    let flow = connections.flow(&format!("{id}.p"))?;
    if flow.is_signal() {
        let (driver, pin) = flow.output?.split_once('.')?;
        let part = &draft.parts[driver];
        // Recovery only accepts outputs visible on the draft symbol.
        part.pins().into_iter().find(|(name, _, _)| name == pin)?;
        Some((
            RecordQuantity::Output,
            Channel {
                name: id.into(),
                unit: output_unit(part.kind.known().expect("validated part"), pin).into(),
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
    let kind = PartKind::parse(kind)?;
    let definition = kind.definition();
    let part = Part {
        kind: kind.into(),
        definition: None,
        record: Default::default(),
        show_name: None,
        show_value: None,
        state: None,
        block: None,
        clock_inputs: BTreeMap::new(),
        parameters: definition.new_parameters(&format!("{}1", definition.id_prefix)),
    };
    let mut pins: Vec<_> = part
        .pins()
        .into_iter()
        .map(|(name, _, pin_kind)| PinInfo {
            unit: pin_unit(kind, &name),
            name,
            kind: pin_kind,
            enabled_when: None,
        })
        .collect();
    for &name in definition.pins {
        let enabled_when = match (kind, name) {
            (Sine, "theta") => THETA_ENABLED_WHEN,
            (_, "zero") => "zeroSequence is on",
            _ => continue,
        };
        pins.push(PinInfo {
            name: name.into(),
            kind: definition.pin_kind(name),
            unit: pin_unit(kind, name),
            enabled_when: Some(enabled_when),
        });
    }
    if kind == PhaseShiftPwm {
        // Each leg after the second adds its phase input and its gate pair.
        const ENABLED_WHEN: [&str; phase_shift::MAX_LEGS - 2] = [
            "legs is 3 or more",
            "legs is 4 or more",
            "legs is 5 or more",
            "legs is 6",
        ];
        let further = (2..phase_shift::MAX_LEGS).zip(ENABLED_WHEN);
        let phases = further
            .clone()
            .map(|(leg, when)| (phase_shift::PHASES[leg - 1], PinKind::SignalInput, when));
        let gates = further.flat_map(|(leg, when)| {
            let pair = &PHASE_SHIFT_GATES[2 * leg..2 * leg + 2];
            pair.iter()
                .map(move |&gate| (gate, PinKind::SignalOutput, when))
        });
        for (name, pin_kind, enabled_when) in phases.chain(gates) {
            pins.push(PinInfo {
                name: name.into(),
                kind: pin_kind,
                unit: pin_unit(kind, name),
                enabled_when: Some(enabled_when),
            });
        }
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
                    choices,
                    fields: if name == "soc" {
                        clock_fields()
                    } else {
                        BTreeMap::new()
                    },
                    ..ParameterInfo::new(name, parameter_unit(kind, name), value.clone())
                },
            )
        })
        .collect();
    for &(key, _) in definition.arrays {
        parameters.insert(
            key.into(),
            ParameterInfo {
                used_when: COEFFICIENT_KEYS
                    .contains(&key)
                    .then_some("Provide numerator and denominator together instead of expression"),
                ..ParameterInfo::new(
                    key,
                    None,
                    part.parameters.get(key).cloned().unwrap_or_default(),
                )
            },
        );
    }
    if part.supports_sample_clock() {
        parameters.insert(
            "sampleClock".into(),
            ParameterInfo {
                fields: clock_fields(),
                ..ParameterInfo::new("sampleClock", None, Value::Null)
            },
        );
    }
    let kernel_models = match kind {
        Nmos => Some(KernelModels {
            finite: "Gate high selects a low finite drain-source resistance. With gate low an intrinsic diode can conduct from s to d; onResistance_ohm applies to both conduction paths (0 selects 10 µΩ). Blocking uses 10 MΩ. bodyDiodeForwardVoltage_V above 0 adds the diode's turn-on threshold and fixed drop as a diode in parallel with the channel: it also conducts while the gate is high if the channel drop exceeds the threshold, and blocking is 5 MΩ. At 0 (default) the diode conducts from 0 V and only the channel conducts while the gate is high.",
        }),
        Diode => Some(KernelModels {
            finite: "Anode a to cathode k. onResistance_ohm sets conduction resistance (0 selects 10 µΩ), and forwardVoltage_V sets the turn-on threshold and fixed drop (default 0 V). Blocking uses 10 MΩ.",
        }),
        DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
        | Inductor | Capacitor | IdealTransformer | Ground | TimedSwitch | Pwm | DutyPwm
        | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
        | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
        | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
        | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag
        | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort | OutputPort
        | Subcircuit => None,
    };
    let convention = match kind {
        Sine => Some(
            "amplitude_V is peak amplitude; positive phase_deg advances the waveform. Enable thetaOutput and record.output to record <ID>_theta in rad.",
        ),
        VoltageProbe => Some(
            "On an electrical net, records p relative to ground. On a signal net, always records the signal as output.",
        ),
        Label => {
            Some("New labels use the part ID as text when available. Matching text joins nets.")
        }
        IdealTransformer => Some(
            "turnsRatio must be positive. To wire a dc or sine source directly across a winding, set its internalResistance_ohm above zero. Use meters to record winding voltage or current.",
        ),
        Sum => Some(
            "Each + or - in inputs adds a numbered signal input (in1, in2, ...); | leaves an empty symbol slot. A positive integer specifies that many positive inputs. For control error, use |+- and the round icon with the reference on the left (+) and feedback at the bottom (-).",
        ),
        And | Or | Xor => Some(
            "inputCount (2 to 8) determines the numbered signal inputs (in1, in2, ...). An input is true when it is not zero, and out is exactly 0 or 1; xor is 1 when an odd number of inputs is true. To drive an NMOS gate, every signal behind the logic must be a pwm, dutyPwm or comparator output, a digitalPwm or phaseShiftPwm gate, or a constant. The block adds no dead time.",
        ),
        MathFunction => Some("inputCount determines the numbered signal inputs (in1, in2, ...)."),
        LowPassFilter => Some(
            "order 1 or 2. frequency_Hz is the cutoff for order 1 or natural frequency for order 2. dampingRatio is used only for order 2.",
        ),
        NotchFilter => {
            Some("frequency_Hz is the center frequency. bandwidth_Hz is the -3 dB width.")
        }
        PrController => Some(
            "frequency_Hz is the resonant frequency. bandwidth_rad_s is the resonant width in rad/s.",
        ),
        Type2 => Some(
            "PI with kp=gain and ki=gain*2*pi*zeroFrequency_Hz, followed by a pole at poleFrequency_Hz. min and max limit both PI and final output.",
        ),
        LeadLag => {
            Some("gain is the DC gain. zeroFrequency_Hz below poleFrequency_Hz gives phase lead.")
        }
        TransferFunction => Some(
            "Use expression or the numerator/denominator pair in descending powers of s. An omitted initialState gives zero states.",
        ),
        Sampler => Some(
            "soc samples at a fixed frequency or follows a PWM: {\"mode\":\"pwmSoc\",\"pwm\":\"DPWM1\"}. In fixed mode frequency_Hz and phase_deg also take expressions. pwm is NAME on the same sheet, X2/DPWM1 inside block X2, or @sync for a clock input, only inside a definition.",
        ),
        Integrator | Pi | Step | Ramp => Some(
            "sampleClock is optional. It updates at a fixed frequency or follows a PWM: {\"mode\":\"pwm\",\"pwm\":\"PWM1\",\"position\":0}. pwm is NAME on the same sheet, X2/PWM1 inside block X2, or @sync for a clock input, only inside a definition.",
        ),
        SignalVoltage => Some("V(p) - V(n) = gain * in."),
        DcCurrent => Some("I(p -> n) = current_A. Positive current flows from p to n."),
        SignalCurrent => Some("I(p -> n) = gain * in."),
        Sin | Cos => Some("Input is in radians."),
        Multiply => Some(
            "Each * or / in inputs adds a numbered signal input (in1, in2, ...), applied from left to right: ** is in1 * in2, */ is in1 / in2, **/ is in1 * in2 / in3, and a leading / is 1 / in1. | leaves an empty symbol slot. A positive integer multiplies that many inputs. A denominator of exactly zero is replaced with 1e-8.",
        ),
        Atan2 => Some("Output is atan2(y, x) in radians."),
        AlphaBetaToDq | DqToAlphaBeta => {
            Some("theta is in radians. At theta = 0, cos aligns a with d and sin aligns a with q.")
        }
        PhaseShiftPwm => Some(
            "legs (2 to 6, default 2) sets the number of 50% complementary legs: gateA/gateB, gateC/gateD, then gateE/gateF up to gateK/gateL. The frequency input is in Hz and each phase input is in degrees: a positive phase delays that leg relative to gateA and gateB. phase commands the second leg (gateC and gateD) and is limited to [-180, 180]. phase3 to phase6 command the third to sixth legs; they are limited to [-360, 360] and then placed modulo 360, so 200 equals -160. Frequency and every phase are latched together at each gateA cycle start. Disconnect a leg's terminals before reducing legs.",
        ),
        Port => Some(
            "Only inside a subcircuit definition. Its ID names an electrical terminal of the block. side (left, right, top or bottom) places the terminal on the block; on a side, terminals follow the ports' places in the definition (top to bottom, or left to right).",
        ),
        InputPort => Some(
            "Only inside a subcircuit definition. Its ID names a signal input of the block; inside, p drives the definition's net. side places the terminal on the block.",
        ),
        OutputPort => Some(
            "Only inside a subcircuit definition. Its ID names a signal output of the block; inside, p reads the definition's net. side places the terminal on the block. An unconnected output is allowed.",
        ),
        Subcircuit => Some(
            "A block that uses definition, an entry of the circuit's subcircuits: {\"type\":\"subcircuit\",\"definition\":\"CurrentLoop\",\"parameters\":{\"Kp\":\"Kp_i\"}}. Its terminals are the definition's port IDs (X1.ref). parameters may set any of the definition's variables to a number or an expression in the variables where the block is placed; others use the definition's values. Expressions inside a definition use only its own variables. Before simulating, X1's parts become X1/L1 and their channels X1/L1_A; labels join only within the same block. Add with {\"op\":\"add\",\"type\":\"subcircuit\",\"definition\":\"CurrentLoop\"}. If parts inside follow a PWM outside, inspect lists the definition's clockInputs and the block names a PWM for each: \"clockInputs\":{\"sync\":\"DPWM1\"}, or \"X2/DPWM1\" for a PWM inside block X2. Create from a selection with apply createSubcircuit, import a definition with litzsim import, or edit it with apply --in NAME.",
        ),
        Dc | Resistor | VariableResistor | Inductor | Capacitor | Ground | Diode | Nmos
        | TimedSwitch | Pwm | DutyPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
        | VoltageSensor | CurrentSensor | Constant | AbcToAlphaBeta | AlphaBetaToAbc | Gain
        | Limiter | AcInjection | Not => None,
    };
    let output_recording = (matches!(kind, AbcToAlphaBeta | AlphaBetaToAbc)
        || matches!(kind, Sine | Atan2))
    .then(|| {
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
    let is_probe = kind == VoltageProbe;
    Some(PartInfo {
        kind: kind.as_str(),
        bypass: bypass(kind),
        id_prefix: definition.id_prefix,
        pins,
        default_parameters: part.parameters,
        parameters,
        recordable: definition.recordable(false),
        recordable_with_theta: (kind == Sine).then(|| definition.recordable(true)),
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
        transformer_convention: (kind == IdealTransformer).then_some(TRANSFORMER_CONVENTION),
        kernel_models,
        convention,
    })
}

pub(crate) fn parameter_unit(kind: PartKind, key: &str) -> Option<&'static str> {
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
        "bandwidth_rad_s" => "rad/s",
        "slope_per_s" => "signal/s",
        key if key.ends_with("_s") => "s",
        "gain" if kind == SignalVoltage => "V/signal",
        "gain" if kind == SignalCurrent => "A/signal",
        TURNS_RATIO
        | "duty"
        | "initialDuty"
        | "initiallyClosed"
        | "gain"
        | "inputCount"
        | "waveform"
        | "kp"
        | "kr"
        | "order"
        | "dampingRatio"
        | phase_shift::LEGS => "1",
        "ki" => "1/s",
        "value" | "before" | "after" | "finalValue" | "amplitude_pp" | "offset"
        | "initialValue" | "initialIntegral" | "min" | "max" => "signal",
        _ => return None,
    })
}
