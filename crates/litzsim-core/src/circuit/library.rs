use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RecordQuantity {
    Voltage,
    Current,
    Output,
}

impl RecordQuantity {
    pub(crate) fn unit(self) -> &'static str {
        match self {
            Self::Voltage => "V",
            Self::Current => "A",
            Self::Output => "1",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    pub quantity: &'static str,
    pub unit: &'static str,
    pub from_pin: &'static str,
    /// A voltage measurement without a return pin uses the circuit's ground.
    pub to_pin: Option<&'static str>,
}

#[derive(Clone, Copy, Debug)]
pub struct PartDefinition {
    /// Named terminals in the order used by the archived circuit library.
    pub pins: &'static [&'static str],
    /// Grid offsets from the symbol center, in terminal order at rotation zero.
    pub pin_offsets: &'static [[i32; 2]],
    pub defaults: &'static [(&'static str, f64)],
    pub measurement: Option<Measurement>,
    /// Terminals in recording polarity. None means there are no optional signals.
    pub recording_pins: Option<[&'static str; 2]>,
    /// Schematic designator for new parts, numbered from 1 (R1, Q1, GND1).
    pub id_prefix: &'static str,
    /// Forces the voltage between its two terminals; one net on both is a short.
    pub voltage_source: bool,
    /// When the PWM captures the duty for its next switching period.
    pub duty_update_timing: Option<&'static str>,
    /// Text parameters and their allowed values. The first value is the default.
    pub choices: &'static [(&'static str, &'static [&'static str])],
    /// Number-array parameters and their defaults. An empty default marks an
    /// optional array that is omitted from new parts.
    pub arrays: &'static [(&'static str, &'static [f64])],
    /// Terminal roles in pin order. An empty slice means all are electrical.
    pin_kinds: &'static [PinKind],
    /// A subcircuit port: the terminal of the block that uses the definition.
    port: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PinKind {
    Electrical,
    SignalInput,
    SignalOutput,
    VoltageProbe,
    NetLabel,
}

impl PinKind {
    pub(crate) fn is_signal(self) -> bool {
        matches!(self, Self::SignalInput | Self::SignalOutput)
    }
}

impl PartDefinition {
    pub(super) fn new_parameters(self, kind: &str, id: &str) -> BTreeMap<String, Value> {
        match kind {
            "sum" => BTreeMap::from([
                ("inputs".into(), super::sum::DEFAULT_INPUTS.into()),
                ("iconShape".into(), super::sum::DEFAULT_SHAPE.into()),
            ]),
            MATH_FUNCTION => BTreeMap::from([
                (super::math_block::INPUT_COUNT.into(), 1.0.into()),
                (super::math_block::EXPRESSION.into(), "x1".into()),
            ]),
            "sampler" => BTreeMap::from([(
                "soc".into(),
                json!({"mode": "fixed", "frequency_Hz": 100000, "phase_deg": 0}),
            )]),
            "label" => BTreeMap::from([("text".into(), id.into())]),
            TRANSFER_FUNCTION_KIND => {
                BTreeMap::from([(super::variables::EXPRESSION.into(), "1/(100u*s+1)".into())])
            }
            // Signal flows left to right, so an output port starts on the right side.
            "outputPort" => BTreeMap::from([("side".into(), "right".into())]),
            _ => self
                .defaults
                .iter()
                .map(|&(key, value)| (key.to_owned(), value.into()))
                .chain(
                    self.choices
                        .iter()
                        .map(|&(key, allowed)| (key.to_owned(), allowed[0].into())),
                )
                .chain(
                    self.arrays
                        .iter()
                        .filter(|(_, default)| !default.is_empty())
                        .map(|&(key, default)| (key.to_owned(), default.to_vec().into())),
                )
                .collect(),
        }
    }

    pub(crate) fn pin_kind(self, pin: &str) -> PinKind {
        self.pins
            .iter()
            .zip(self.pin_kinds)
            .find_map(|(&name, &kind)| (name == pin).then_some(kind))
            .unwrap_or(PinKind::Electrical)
    }

    pub(crate) fn is_control(self) -> bool {
        !self.voltage_source && !self.port && self.pin_kinds.contains(&PinKind::SignalOutput)
    }

    pub(crate) fn always_recorded(self) -> Option<RecordQuantity> {
        if self.is_control() {
            return None;
        }
        match self.measurement?.quantity {
            "voltage" => Some(RecordQuantity::Voltage),
            "current" => Some(RecordQuantity::Current),
            _ => None,
        }
    }

    pub(crate) fn recordable(self, theta: bool) -> &'static [RecordQuantity] {
        if theta {
            &[
                RecordQuantity::Voltage,
                RecordQuantity::Current,
                RecordQuantity::Output,
            ]
        } else if self.is_control() {
            &[RecordQuantity::Output]
        } else if self.recording_pins.is_some() {
            &[RecordQuantity::Voltage, RecordQuantity::Current]
        } else {
            &[]
        }
    }

    pub(crate) fn series_resistance(self) -> Option<(&'static str, f64)> {
        self.optional_nonnegative()
            .find(|(key, _)| key.ends_with("_ohm"))
    }

    pub(super) fn optional_numbers(self, kind: &str) -> impl Iterator<Item = (&'static str, f64)> {
        self.optional_nonnegative()
            .chain(self.defaults.iter().copied().filter(move |&(key, _)| {
                matches!(
                    (kind, key),
                    ("sine", "phase_deg") | (SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND, "gain")
                )
            }))
    }

    pub(super) fn optional_nonnegative(self) -> impl Iterator<Item = (&'static str, f64)> {
        self.defaults.iter().copied().filter(|(key, _)| {
            matches!(
                *key,
                "esr_ohm"
                    | "internalResistance_ohm"
                    | "dcr_ohm"
                    | "onResistance_ohm"
                    | "forwardVoltage_V"
            )
        })
    }
}

pub(crate) const TRANSFORMER_KIND: &str = "idealTransformer";
pub(crate) const TRANSFORMER_PINS: [&str; 4] = ["p1", "n1", "p2", "n2"];
pub(crate) const TURNS_RATIO: &str = "turnsRatio";
pub(crate) const PHASE_SHIFT_PWM_KIND: &str = "phaseShiftPwm";
pub(crate) const PHASE_SHIFT_GATES: [&str; 4] = ["gateA", "gateB", "gateC", "gateD"];
pub(crate) const DIGITAL_PWM_KIND: &str = "digitalPwm";
pub(crate) const TRANSFER_FUNCTION_KIND: &str = "transferFunction";
pub(crate) const SIGNAL_VOLTAGE_KIND: &str = "signalVoltage";
pub(crate) const SIGNAL_CURRENT_KIND: &str = "signalCurrent";
pub(crate) const AC_INJECTION_KIND: &str = "acInjection";
pub(crate) const NOT_KIND: &str = "not";
pub(crate) const SUBCIRCUIT_KIND: &str = "subcircuit";
pub(crate) const PORT_KINDS: [&str; 3] = ["port", "inputPort", "outputPort"];
pub(crate) const PORT_SIDES: [&str; 4] = ["left", "right", "top", "bottom"];

pub(crate) const CLARKE_KINDS: [&str; 2] = ["abcToAlphaBeta", "alphaBetaToAbc"];
pub(crate) const PARK_KINDS: [&str; 2] = ["alphaBetaToDq", "dqToAlphaBeta"];

use super::math_block::KIND as MATH_FUNCTION;

// The match and the catalogue share the same keys, including grouped definitions.
macro_rules! define_part_terminals {
    ($($($kind:tt)|+ => $definition:expr),+ $(,)?) => {
        pub const PART_KINDS: &[&str] = &[$($($kind),+),+];

        fn part_terminals(kind: &str) -> Option<PartTerminals> {
            Some(match kind {
                $($($kind)|+ => $definition,)+
                _ => return None,
            })
        }
    };
}

type PartTerminals = (&'static [&'static str], &'static [(&'static str, f64)]);

define_part_terminals! {
        "dc" => (
            &["p", "n"],
            &[("voltage_V", 5.0), ("internalResistance_ohm", 0.0)],
        ),
        "sine" => (
            &["p", "n", "theta"],
            &[
                ("amplitude_V", 1.0),
                ("frequency_Hz", 50.0),
                ("phase_deg", 0.0),
                ("internalResistance_ohm", 0.0),
            ],
        ),
        SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND => (&["p", "n", "in"], &[("gain", 1.0)]),
        "resistor" => (&["p", "n"], &[("resistance_ohm", 1000.0)]),
        "variableResistor" => (&["p", "n", "r"], &[]),
        "inductor" => (
            &["p", "n"],
            &[("inductance_H", 1e-3), ("initialCurrent_A", 0.0), ("dcr_ohm", 0.0)],
        ),
        "capacitor" => (
            &["p", "n"],
            &[
                ("capacitance_F", 1e-6),
                ("initialVoltage_V", 0.0),
                ("esr_ohm", 1e-6),
            ],
        ),
        TRANSFORMER_KIND => (&TRANSFORMER_PINS, &[(TURNS_RATIO, 1.0)]),
        "ground" => (&["ref"], &[]),
        "diode" => (&["a", "k"], &[("onResistance_ohm", 0.0), ("forwardVoltage_V", 0.0)]),
        "nmos" => (&["d", "g", "s"], &[("onResistance_ohm", 0.0)]),
        "timedSwitch" => (
            &["p", "n"],
            &[("initiallyClosed", 0.0), ("switchTime_s", 1e-3)],
        ),
        "pwm" => (&["out"], &[("frequency_Hz", 10000.0), ("duty", 0.5)]),
        "dutyPwm" => (&["out", "duty"], &[("frequency_Hz", 10000.0)]),
        PHASE_SHIFT_PWM_KIND => (
            &[
                "frequency",
                "phase",
                PHASE_SHIFT_GATES[0],
                PHASE_SHIFT_GATES[1],
                PHASE_SHIFT_GATES[2],
                PHASE_SHIFT_GATES[3],
            ],
            &[
                ("minFrequency_Hz", 50_000.0),
                ("maxFrequency_Hz", 200_000.0),
                ("deadTime_s", 0.0),
            ],
        ),
        DIGITAL_PWM_KIND => (
            &["duty", "gateA", "gateB"],
            &[
                ("frequency_Hz", 100000.0),
                ("isrDelay_s", 0.0),
                ("deadTime_s", 0.0),
                ("initialDuty", 0.0),
            ],
        ),
        "carrier" => (
            &["out"],
            &[
                ("waveform", 0.0),
                ("frequency_Hz", 100000.0),
                ("amplitude_pp", 1.0),
                ("offset", 0.5),
                ("phase_deg", 0.0),
            ],
        ),
        "comparator" => (&["plus", "minus", "out"], &[]),
        "voltmeter" | "ammeter" => (&["p", "n"], &[]),
        "voltageProbe" | "label" => (&["p"], &[]),
        "voltageSensor" | "currentSensor" => (&["p", "n", "out"], &[("gain", 1.0)]),
        "constant" => (&["out"], &[("value", 0.0)]),
        "step" => (
            &["out"],
            &[("stepTime_s", 0.0), ("before", 0.0), ("after", 1.0)],
        ),
        "ramp" => (
            &["out"],
            &[
                ("startTime_s", 0.0),
                ("slope_per_s", 1.0),
                ("finalValue", 1.0),
            ],
        ),
        "multiply" => (&["a", "b", "out"], &[]),
        "divide" => (&["num", "den", "out"], &[]),
        "atan2" => (&["y", "x", "out"], &[]),
        "sum" => (&["out"], &[]),
        "abcToAlphaBeta" => (&["a", "b", "c", "alpha", "beta", "zero"], &[]),
        "alphaBetaToAbc" => (&["alpha", "beta", "zero", "a", "b", "c"], &[]),
        "alphaBetaToDq" => (&["alpha", "beta", "theta", "d", "q"], &[]),
        "dqToAlphaBeta" => (&["d", "q", "theta", "alpha", "beta"], &[]),
        "sampler" => (&["in", "out"], &[]),
        "gain" => (&["in", "out"], &[("gain", 1.0)]),
        "limiter" => (&["in", "out"], &[("min", 0.0), ("max", 1.0)]),
        "integrator" => (
            &["in", "out"],
            &[("initialValue", 0.0), ("min", -1.0), ("max", 1.0)],
        ),
        "pi" => (
            &["in", "out"],
            &[
                ("kp", 1.0),
                ("ki", 1.0),
                ("initialIntegral", 0.0),
                ("min", 0.0),
                ("max", 1.0),
            ],
        ),
        MATH_FUNCTION => (&["in1", "out"], &[]),
        TRANSFER_FUNCTION_KIND => (&["in", "out"], &[]),
        AC_INJECTION_KIND | NOT_KIND | "sin" | "cos" => (&["in", "out"], &[]),
        "port" | "inputPort" | "outputPort" => (&["p"], &[]),
        // The block's terminals are the port parts of its definition.
        SUBCIRCUIT_KIND => (&[], &[]),
}

pub fn part_definition(kind: &str) -> Option<PartDefinition> {
    use PinKind::{Electrical, SignalInput, SignalOutput};

    let (pins, defaults) = part_terminals(kind)?;
    let measurement = match kind {
        "voltmeter" | "voltageProbe" | "voltageSensor" => Some(Measurement {
            quantity: "voltage",
            unit: "V",
            from_pin: pins[0],
            to_pin: pins.get(1).copied(),
        }),
        "ammeter" | "currentSensor" => Some(Measurement {
            quantity: "current",
            unit: "A",
            from_pin: pins[0],
            to_pin: Some(pins[1]),
        }),
        _ => None,
    };
    let pin_offsets: &[_] = match kind {
        TRANSFORMER_KIND => &[[-1, -1], [-1, 1], [1, -1], [1, 1]],
        "ground" => &[[0, -1]],
        "voltageProbe" | "label" => &[[0, 1]],
        // The body diode's anode is at S and cathode at D.
        "nmos" => &[[0, -1], [-1, 0], [0, 1]],
        "resistor" | "inductor" | "ammeter" => &[[-1, 0], [1, 0]],
        "variableResistor" => &[[-1, 0], [1, 0], [0, -1]],
        "diode" => &[[0, 1], [0, -1]],
        "sine" | "voltageSensor" => &[[0, -1], [0, 1], [1, 0]],
        SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND => &[[0, -1], [0, 1], [-1, 0]],
        "currentSensor" => &[[-1, 0], [1, 0], [0, -1]],
        "constant" | "step" | "ramp" => &[[1, 0]],
        "sum" => &[[1, 0]],
        "abcToAlphaBeta" => &[[-1, -1], [-1, 0], [-1, 1], [1, -1], [1, 1], [1, 0]],
        "alphaBetaToAbc" => &[[-1, -1], [-1, 1], [-1, 0], [1, -1], [1, 0], [1, 1]],
        "alphaBetaToDq" | "dqToAlphaBeta" => &[[-1, -1], [-1, 1], [0, 2], [1, -1], [1, 1]],
        "sampler"
        | "gain"
        | "limiter"
        | "integrator"
        | "pi"
        | MATH_FUNCTION
        | TRANSFER_FUNCTION_KIND
        | AC_INJECTION_KIND
        | NOT_KIND
        | "sin"
        | "cos" => &[[-1, 0], [1, 0]],
        "pwm" => &[[1, 0]],
        "dutyPwm" => &[[1, 0], [-1, 0]],
        PHASE_SHIFT_PWM_KIND => &[[-1, -1], [-1, 1], [1, -2], [1, -1], [1, 1], [1, 2]],
        DIGITAL_PWM_KIND => &[[-1, 0], [1, -1], [1, 1]],
        "carrier" => &[[1, 0]],
        "comparator" | "multiply" | "divide" | "atan2" => &[[-1, -1], [-1, 1], [1, 0]],
        // The inside of the definition lies on the terminal side.
        "port" | "inputPort" => &[[1, 0]],
        "outputPort" => &[[-1, 0]],
        SUBCIRCUIT_KIND => &[],
        _ => &[[0, -1], [0, 1]],
    };
    let id_prefix = match kind {
        "dc" | "sine" | SIGNAL_VOLTAGE_KIND => "V",
        SIGNAL_CURRENT_KIND => "I",
        "resistor" => "R",
        "variableResistor" => "VR",
        "inductor" => "L",
        "capacitor" => "C",
        TRANSFORMER_KIND => "T",
        "ground" => "GND",
        "diode" => "D",
        "nmos" => "Q",
        "timedSwitch" => "SW",
        "pwm" | "dutyPwm" => "PWM",
        DIGITAL_PWM_KIND => "DPWM",
        PHASE_SHIFT_PWM_KIND => "PSPWM",
        "carrier" => "CAR",
        "comparator" => "CMP",
        "voltmeter" => "VM",
        "voltageProbe" => "VP",
        "label" => "LABEL",
        "voltageSensor" => "VS",
        "currentSensor" => "CS",
        "constant" => "CONST",
        "step" => "STEP",
        "ramp" => "RAMP",
        "sum" => "SUM",
        "abcToAlphaBeta" => "ABC2AB",
        "alphaBetaToAbc" => "AB2ABC",
        "alphaBetaToDq" => "AB2DQ",
        "dqToAlphaBeta" => "DQ2AB",
        "sampler" => "ZOH",
        "multiply" => "MUL",
        "divide" => "DIV",
        MATH_FUNCTION => "MATH",
        "sin" => "SIN",
        "cos" => "COS",
        "atan2" => "ATAN2",
        "gain" => "GAIN",
        "limiter" => "LIM",
        "integrator" => "INT",
        "pi" => "PI",
        TRANSFER_FUNCTION_KIND => "TF",
        AC_INJECTION_KIND => "AC",
        NOT_KIND => "NOT",
        "port" => "P",
        "inputPort" => "IN",
        "outputPort" => "OUT",
        SUBCIRCUIT_KIND => "X",
        _ => "AM",
    };
    Some(PartDefinition {
        pins,
        pin_offsets,
        defaults,
        measurement,
        recording_pins: match kind {
            "nmos" => Some(["d", "s"]),
            "dc" | "sine" | "resistor" | "variableResistor" | "inductor" | "capacitor"
            | "diode" | "timedSwitch" | SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND => {
                Some([pins[0], pins[1]])
            }
            _ => None,
        },
        id_prefix,
        voltage_source: matches!(kind, "dc" | "sine" | SIGNAL_VOLTAGE_KIND),
        duty_update_timing: (kind == "dutyPwm").then_some("cycleStart"),
        choices: if kind == DIGITAL_PWM_KIND {
            &[
                ("socEvent", &["zero", "prd"]),
                ("shadowLoad", &["zero", "prd", "both"]),
            ]
        } else if CLARKE_KINDS.contains(&kind) {
            &[("zeroSequence", &["off", "on"])]
        } else if PARK_KINDS.contains(&kind) {
            &[("alignment", &["cos", "sin"])]
        } else if kind == "sine" {
            &[("thetaOutput", &["off", "zeroToTwoPi", "minusPiToPi"])]
        } else if PORT_KINDS.contains(&kind) {
            &[("side", &PORT_SIDES)]
        } else {
            &[]
        },
        arrays: if kind == TRANSFER_FUNCTION_KIND {
            &[
                ("numerator", &[1.0]),
                ("denominator", &[1e-4, 1.0]),
                ("initialState", &[]),
            ]
        } else {
            &[]
        },
        pin_kinds: match kind {
            "voltageProbe" => &[PinKind::VoltageProbe],
            "label" => &[PinKind::NetLabel],
            "sine" | "voltageSensor" | "currentSensor" => &[Electrical, Electrical, SignalOutput],
            "constant" | "step" | "ramp" => &[SignalOutput],
            "sum" => &[SignalOutput],
            "abcToAlphaBeta" | "alphaBetaToAbc" => &[
                SignalInput,
                SignalInput,
                SignalInput,
                SignalOutput,
                SignalOutput,
                SignalOutput,
            ],
            "alphaBetaToDq" | "dqToAlphaBeta" => &[
                SignalInput,
                SignalInput,
                SignalInput,
                SignalOutput,
                SignalOutput,
            ],
            "sampler"
            | "gain"
            | "limiter"
            | "integrator"
            | "pi"
            | MATH_FUNCTION
            | TRANSFER_FUNCTION_KIND
            | AC_INJECTION_KIND
            | NOT_KIND
            | "sin"
            | "cos" => &[SignalInput, SignalOutput],
            "pwm" | "carrier" => &[SignalOutput],
            "dutyPwm" => &[SignalOutput, SignalInput],
            PHASE_SHIFT_PWM_KIND => &[
                SignalInput,
                SignalInput,
                SignalOutput,
                SignalOutput,
                SignalOutput,
                SignalOutput,
            ],
            DIGITAL_PWM_KIND => &[SignalInput, SignalOutput, SignalOutput],
            "comparator" | "multiply" | "divide" | "atan2" => {
                &[SignalInput, SignalInput, SignalOutput]
            }
            "nmos" => &[Electrical, SignalInput, Electrical],
            "variableResistor" | SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND => {
                &[Electrical, Electrical, SignalInput]
            }
            // Inside the definition an input port drives its net.
            "inputPort" => &[SignalOutput],
            "outputPort" => &[SignalInput],
            _ => &[],
        },
        port: PORT_KINDS.contains(&kind),
    })
}

/// Check local constraints on the numeric slots before inspecting connectivity
/// or building solver equations. Optional parameters use the library defaults.
pub(super) fn validate_numeric_domains(id: &str, part: &super::Part) -> Result<(), super::Error> {
    let number = |key: &str| part.parameters[key].as_f64().expect("validated parameter");
    let domain = |key: &str, message: String| super::Error::parameter_domain(id, key, message);
    let definition = part_definition(&part.kind).expect("validated part");
    for (key, _) in definition.optional_nonnegative() {
        if part
            .parameters
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .is_some_and(|value| value < 0.0)
        {
            return Err(domain(key, format!("{key} must be nonnegative")));
        }
    }
    let positive = match part.kind.as_str() {
        "resistor" => Some("resistance_ohm"),
        "capacitor" => Some("capacitance_F"),
        "inductor" => Some("inductance_H"),
        TRANSFORMER_KIND => Some(TURNS_RATIO),
        "pwm" | "dutyPwm" => Some("frequency_Hz"),
        _ => None,
    };
    if let Some(key) = positive
        && number(key) <= 0.0
    {
        return Err(domain(key, format!("{key} must be positive")));
    }
    let nonnegative = match part.kind.as_str() {
        "timedSwitch" => Some("switchTime_s"),
        "step" => Some("stepTime_s"),
        "ramp" => Some("startTime_s"),
        _ => None,
    };
    if let Some(key) = nonnegative
        && number(key) < 0.0
    {
        return Err(domain(key, format!("{key} must be nonnegative")));
    }
    let violation = match part.kind.as_str() {
        "timedSwitch" if !matches!(number("initiallyClosed"), 0.0 | 1.0) => {
            Some(("initiallyClosed", "initiallyClosed must be 0 or 1".into()))
        }
        "pwm" if !(0.0 < number("duty") && number("duty") < 1.0) => {
            Some(("duty", "PWM duty must be in (0, 1)".into()))
        }
        "ramp"
            if number("finalValue") != 0.0
                && (number("slope_per_s") == 0.0
                    || number("slope_per_s").signum() != number("finalValue").signum()) =>
        {
            Some((
                "slope_per_s",
                "Ramp slope must point toward finalValue".into(),
            ))
        }
        "limiter" | "integrator" | "pi" if number("min") > number("max") => {
            let name = match part.kind.as_str() {
                "limiter" => "Limiter",
                "integrator" => "Integrator",
                _ => "PI",
            };
            Some(("min", format!("{name} min must not exceed max")))
        }
        "carrier" if !matches!(number("waveform"), 0.0 | 1.0) => Some((
            "waveform",
            "waveform must be 0 (triangle) or 1 (rising sawtooth)".into(),
        )),
        "carrier" => ["frequency_Hz", "amplitude_pp", "phase_deg"]
            .into_iter()
            .find(|key| match *key {
                "phase_deg" => !(0.0..360.0).contains(&number(key)),
                _ => number(key) <= 0.0,
            })
            .map(|key| {
                (
                    key,
                    "Carrier requires positive frequency_Hz and amplitude_pp, and phase_deg in [0, 360)"
                        .into(),
                )
            }),
        PHASE_SHIFT_PWM_KIND => {
            let min = number("minFrequency_Hz");
            let max = number("maxFrequency_Hz");
            if min <= 0.0 || !min.recip().is_finite() {
                Some((
                    "minFrequency_Hz",
                    "Minimum frequency must have a positive, finite period".into(),
                ))
            } else if max < min {
                Some((
                    "maxFrequency_Hz",
                    "Maximum frequency must be at least the minimum frequency".into(),
                ))
            } else if !(0.0..0.5 / max).contains(&number("deadTime_s")) {
                Some((
                    "deadTime_s",
                    "Dead time must be nonnegative and shorter than half the shortest period"
                        .into(),
                ))
            } else {
                None
            }
        }
        DIGITAL_PWM_KIND => {
            let frequency = number("frequency_Hz");
            let period = 1.0 / frequency;
            if frequency <= 0.0 || !period.is_finite() {
                Some((
                    "frequency_Hz",
                    "PWM frequency must have a positive, finite period".into(),
                ))
            } else if !(0.0..period).contains(&number("isrDelay_s")) {
                Some((
                    "isrDelay_s",
                    format!(
                        "isrDelay_s must be in [0, {period} s), got {} s",
                        number("isrDelay_s")
                    ),
                ))
            } else if !(0.0..period / 2.0).contains(&number("deadTime_s")) {
                Some((
                    "deadTime_s",
                    format!(
                        "deadTime_s must be in [0, {} s), got {} s",
                        period / 2.0,
                        number("deadTime_s")
                    ),
                ))
            } else if !(0.0..=1.0).contains(&number("initialDuty")) {
                Some(("initialDuty", "initialDuty must be in [0, 1]".into()))
            } else {
                None
            }
        }
        _ => None,
    };
    match violation {
        Some((key, message)) => {
            let error = domain(key, message);
            Err(match (part.kind.as_str(), key) {
                ("ramp", "slope_per_s") => error.related_parameter(id, "finalValue"),
                ("limiter" | "integrator" | "pi", "min") => error.related_parameter(id, "max"),
                (DIGITAL_PWM_KIND, "isrDelay_s" | "deadTime_s") => {
                    error.related_parameter(id, "frequency_Hz")
                }
                _ => error,
            })
        }
        None => Ok(()),
    }
}
