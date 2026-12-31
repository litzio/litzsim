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
    pub(super) kind: PartKind,
    /// Named terminals in the order used by the archived circuit library.
    pub pins: &'static [&'static str],
    /// Grid offsets from the symbol center, in terminal order at rotation zero.
    pub pin_offsets: &'static [[i32; 2]],
    pub defaults: &'static [(&'static str, f64)],
    /// Numbers inside a structured parameter: its key, the field and its default.
    pub fields: &'static [(&'static str, &'static str, f64)],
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

/// A place that takes a number or an expression: a parameter, or a number
/// inside a structured parameter.
#[derive(Clone, Copy)]
pub(super) struct NumericSlot {
    pub(super) key: &'static str,
    pub(super) field: Option<&'static str>,
    pub(super) default: f64,
}

impl NumericSlot {
    /// The name that carries the unit.
    pub(super) fn name(self) -> &'static str {
        self.field.unwrap_or(self.key)
    }

    pub(super) fn get(self, parameters: &BTreeMap<String, Value>) -> Option<&Value> {
        let value = parameters.get(self.key)?;
        self.field.map_or(Some(value), |field| value.get(field))
    }

    pub(super) fn get_mut(self, parameters: &mut BTreeMap<String, Value>) -> Option<&mut Value> {
        let value = parameters.get_mut(self.key)?;
        match self.field {
            Some(field) => value.get_mut(field),
            None => Some(value),
        }
    }

    pub(super) fn path(self, id: &str) -> String {
        match self.field {
            Some(field) => super::variables::field_path(id, self.key, field),
            None => super::variables::parameter_path(id, self.key),
        }
    }
}

impl PartDefinition {
    pub(super) fn is_port(self) -> bool {
        self.port
    }
    /// Every place of this part that takes a number or an expression, except
    /// the parts whose expressions have a syntax of their own.
    pub(super) fn numeric_slots(self) -> impl Iterator<Item = NumericSlot> {
        let parameters = self.defaults.iter().map(|&(key, default)| NumericSlot {
            key,
            field: None,
            default,
        });
        parameters.chain(
            self.fields
                .iter()
                .map(|&(key, field, default)| NumericSlot {
                    key,
                    field: Some(field),
                    default,
                }),
        )
    }
    /// Where the output of a block that numbers its inputs with `inputCount` ends.
    pub(crate) fn output_offset(self) -> [i32; 2] {
        *self.pin_offsets.last().expect("a block with an output")
    }
    pub(super) fn new_parameters(self, id: &str) -> BTreeMap<String, Value> {
        match self.kind {
            Sum | Multiply => super::input_list::default_parameters(self.kind),
            And | Or | Xor => BTreeMap::from([(super::math_block::INPUT_COUNT.into(), 2.0.into())]),
            MathFunction => BTreeMap::from([
                (super::math_block::INPUT_COUNT.into(), 1.0.into()),
                (super::math_block::EXPRESSION.into(), "x1".into()),
            ]),
            Sampler => BTreeMap::from([(
                "soc".into(),
                json!({"mode": "fixed", "frequency_Hz": DEFAULT_CLOCK.0, "phase_deg": DEFAULT_CLOCK.1}),
            )]),
            Label => BTreeMap::from([("text".into(), id.into())]),
            TransferFunction => {
                BTreeMap::from([(super::variables::EXPRESSION.into(), "1/(100u*s+1)".into())])
            }
            // Signal flows left to right, so an output port starts on the right side.
            OutputPort => BTreeMap::from([("side".into(), "right".into())]),
            DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
            | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
            | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter
            | Ammeter | VoltageProbe | VoltageSensor | CurrentSensor | Constant | Step | Ramp
            | Atan2 | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Gain
            | Limiter | Integrator | Pi | LowPassFilter | NotchFilter | PrController | Type2
            | LeadLag | AcInjection | Not | Sin | Cos | Port | InputPort | Subcircuit => self
                .defaults
                .iter()
                .map(|&(key, value)| (key.to_owned(), slot_value(value)))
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
        match self.kind {
            Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | VoltageSensor
            | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta
            | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | Limiter
            | Integrator | Pi | MathFunction | TransferFunction | LowPassFilter | NotchFilter
            | PrController | Type2 | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos => {
                true
            }
            DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
            | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
            | Voltmeter | Ammeter | VoltageProbe | Label | Port | InputPort | OutputPort
            | Subcircuit => false,
        }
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

    pub(super) fn optional_numbers(self) -> impl Iterator<Item = (&'static str, f64)> {
        self.optional_nonnegative()
            .chain(self.defaults.iter().copied().filter(move |&(key, _)| {
                matches!(
                    (self.kind, key),
                    (Sine, "phase_deg")
                        | (SignalVoltage | SignalCurrent, "gain")
                        | (PhaseShiftPwm, super::phase_shift::LEGS)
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
                    | BODY_DIODE_FORWARD_VOLTAGE
            )
        })
    }
}

/// Frequency in Hz and phase in degrees of a new fixed sample clock.
pub(super) const DEFAULT_CLOCK: (u32, u32) = (100_000, 0);
pub(crate) const TRANSFORMER_PINS: [&str; 4] = ["p1", "n1", "p2", "n2"];
pub(crate) const TURNS_RATIO: &str = "turnsRatio";
pub(crate) const BODY_DIODE_FORWARD_VOLTAGE: &str = "bodyDiodeForwardVoltage_V";
/// Two complementary gates for each leg, up to the largest leg count.
pub(crate) const PHASE_SHIFT_GATES: [&str; 12] = [
    "gateA", "gateB", "gateC", "gateD", "gateE", "gateF", "gateG", "gateH", "gateI", "gateJ",
    "gateK", "gateL",
];
#[cfg(test)]
pub(crate) const PORT_KINDS: [&str; 3] = ["port", "inputPort", "outputPort"];
pub(crate) const PORT_SIDES: [&str; 4] = ["left", "right", "top", "bottom"];

// File names, ID prefixes, catalogue order and terminals share one declaration.
macro_rules! define_part_terminals {
    ($($($variant:ident($kind:literal, $prefix:literal))|+ => $definition:expr),+ $(,)?) => {
        pub const PART_KINDS: &[&str] = &[$($($kind),+),+];

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum PartKind { $($($variant),+),+ }

        impl PartKind {
            pub(super) fn parse(name: &str) -> Option<Self> {
                match name {
                    $($( $kind => Some(Self::$variant), )+)+
                    _ => None,
                }
            }

            pub fn as_str(self) -> &'static str {
                match self { $($( Self::$variant => $kind, )+)+ }
            }

            fn id_prefix(self) -> &'static str {
                match self { $($( Self::$variant => $prefix, )+)+ }
            }
        }

        fn part_terminals(kind: PartKind) -> PartTerminals {
            match kind {
                $($(PartKind::$variant)|+ => $definition,)+
            }
        }
    };
}

type PartTerminals = (&'static [&'static str], &'static [(&'static str, f64)]);

define_part_terminals! {
        DcCurrent("dcCurrent", "I") => (&["p", "n"], &[("current_A", 1.0)]),
        Dc("dc", "V") => (
            &["p", "n"],
            &[("voltage_V", 5.0), ("internalResistance_ohm", 0.0)],
        ),
        Sine("sine", "V") => (
            &["p", "n", "theta"],
            &[
                ("amplitude_V", 1.0),
                ("frequency_Hz", 50.0),
                ("phase_deg", 0.0),
                ("internalResistance_ohm", 0.0),
            ],
        ),
        SignalVoltage("signalVoltage", "V") | SignalCurrent("signalCurrent", "I") => (&["p", "n", "in"], &[("gain", 1.0)]),
        Resistor("resistor", "R") => (&["p", "n"], &[("resistance_ohm", 1000.0)]),
        VariableResistor("variableResistor", "VR") => (&["p", "n", "r"], &[]),
        Inductor("inductor", "L") => (
            &["p", "n"],
            &[("inductance_H", 1e-3), ("initialCurrent_A", 0.0), ("dcr_ohm", 0.0)],
        ),
        Capacitor("capacitor", "C") => (
            &["p", "n"],
            &[
                ("capacitance_F", 1e-6),
                ("initialVoltage_V", 0.0),
                ("esr_ohm", 1e-6),
            ],
        ),
        IdealTransformer("idealTransformer", "T") => (&TRANSFORMER_PINS, &[(TURNS_RATIO, 1.0)]),
        Ground("ground", "GND") => (&["ref"], &[]),
        Diode("diode", "D") => (&["a", "k"], &[("onResistance_ohm", 0.0), ("forwardVoltage_V", 0.0)]),
        Nmos("nmos", "Q") => (
            &["d", "g", "s"],
            &[("onResistance_ohm", 0.0), (BODY_DIODE_FORWARD_VOLTAGE, 0.0)],
        ),
        TimedSwitch("timedSwitch", "SW") => (
            &["p", "n"],
            &[("initiallyClosed", 0.0), ("switchTime_s", 1e-3)],
        ),
        Pwm("pwm", "PWM") => (&["out"], &[("frequency_Hz", 10000.0), ("duty", 0.5)]),
        DutyPwm("dutyPwm", "PWM") => (&["out", "duty"], &[("frequency_Hz", 10000.0)]),
        // The terminals of two legs. `Part::pins` adds a phase input and a gate
        // pair for each further leg.
        PhaseShiftPwm("phaseShiftPwm", "PSPWM") => (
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
                (super::phase_shift::LEGS, 2.0),
            ],
        ),
        DigitalPwm("digitalPwm", "DPWM") => (
            &["duty", "gateA", "gateB"],
            &[
                ("frequency_Hz", 100000.0),
                ("isrDelay_s", 0.0),
                ("deadTime_s", 0.0),
                ("initialDuty", 0.0),
            ],
        ),
        Carrier("carrier", "CAR") => (
            &["out"],
            &[
                ("waveform", 0.0),
                ("frequency_Hz", 100000.0),
                ("amplitude_pp", 1.0),
                ("offset", 0.5),
                ("phase_deg", 0.0),
            ],
        ),
        Comparator("comparator", "CMP") => (&["plus", "minus", "out"], &[]),
        Voltmeter("voltmeter", "VM") | Ammeter("ammeter", "AM") => (&["p", "n"], &[]),
        VoltageProbe("voltageProbe", "VP") | Label("label", "LABEL") => (&["p"], &[]),
        VoltageSensor("voltageSensor", "VS") | CurrentSensor("currentSensor", "CS") => (&["p", "n", "out"], &[("gain", 1.0)]),
        Constant("constant", "CONST") => (&["out"], &[("value", 0.0)]),
        Step("step", "STEP") => (
            &["out"],
            &[("stepTime_s", 0.0), ("before", 0.0), ("after", 1.0)],
        ),
        Ramp("ramp", "RAMP") => (
            &["out"],
            &[
                ("startTime_s", 0.0),
                ("slope_per_s", 1.0),
                ("finalValue", 1.0),
            ],
        ),
        Multiply("multiply", "MUL") | Sum("sum", "SUM") => (&["out"], &[]),
        Atan2("atan2", "ATAN2") => (&["y", "x", "out"], &[]),
        AbcToAlphaBeta("abcToAlphaBeta", "ABC2AB") => (&["a", "b", "c", "alpha", "beta", "zero"], &[]),
        AlphaBetaToAbc("alphaBetaToAbc", "AB2ABC") => (&["alpha", "beta", "zero", "a", "b", "c"], &[]),
        AlphaBetaToDq("alphaBetaToDq", "AB2DQ") => (&["alpha", "beta", "theta", "d", "q"], &[]),
        DqToAlphaBeta("dqToAlphaBeta", "DQ2AB") => (&["d", "q", "theta", "alpha", "beta"], &[]),
        Sampler("sampler", "ZOH") => (&["in", "out"], &[]),
        Gain("gain", "GAIN") => (&["in", "out"], &[("gain", 1.0)]),
        Limiter("limiter", "LIM") => (&["in", "out"], &[("min", 0.0), ("max", 1.0)]),
        Integrator("integrator", "INT") => (
            &["in", "out"],
            &[
                ("initialValue", 0.0),
                ("min", f64::NEG_INFINITY),
                ("max", f64::INFINITY),
            ],
        ),
        Pi("pi", "PI") => (
            &["in", "out"],
            &[
                ("kp", 1.0),
                ("ki", 1.0),
                ("initialIntegral", 0.0),
                ("min", f64::NEG_INFINITY),
                ("max", f64::INFINITY),
            ],
        ),
        MathFunction("mathFunction", "MATH") => (&["in1", "out"], &[]),
        LowPassFilter("lowPassFilter", "LPF") => (&["in", "out"], &[("order", 1.), ("frequency_Hz", 1000.), ("dampingRatio", 0.707), ("gain", 1.)]),
        NotchFilter("notchFilter", "NOTCH") => (&["in", "out"], &[("frequency_Hz", 100.), ("bandwidth_Hz", 50.), ("gain", 1.)]),
        PrController("prController", "PR") => (&["in", "out"], &[("kp", 1.), ("kr", 10.), ("frequency_Hz", 50.), ("bandwidth_rad_s", 5.)]),
        Type2("type2", "TYPE2") => (&["in", "out"], &[("gain", 1.), ("zeroFrequency_Hz", 1000.), ("poleFrequency_Hz", 10000.), ("min", f64::NEG_INFINITY), ("max", f64::INFINITY)]),
        LeadLag("leadLag", "LEAD") => (&["in", "out"], &[("gain", 1.), ("zeroFrequency_Hz", 1000.), ("poleFrequency_Hz", 10000.)]),
        TransferFunction("transferFunction", "TF") => (&["in", "out"], &[]),
        AcInjection("acInjection", "AC") | Not("not", "NOT") | Sin("sin", "SIN") | Cos("cos", "COS") => (&["in", "out"], &[]),
        // The terminals of a new block. inputCount adds or removes numbered inputs.
        And("and", "AND") | Or("or", "OR") | Xor("xor", "XOR") => (&["in1", "in2", "out"], &[]),
        Port("port", "P") | InputPort("inputPort", "IN") | OutputPort("outputPort", "OUT") => (&["p"], &[]),
        // The block's terminals are the port parts of its definition.
        Subcircuit("subcircuit", "X") => (&[], &[]),
}

// Keep unsupported names until validation so earlier file errors retain priority.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(from = "String")]
pub(crate) struct PartType(Result<PartKind, String>);

impl From<PartKind> for PartType {
    fn from(kind: PartKind) -> Self {
        Self(Ok(kind))
    }
}

impl From<String> for PartType {
    fn from(name: String) -> Self {
        Self(PartKind::parse(&name).ok_or(name))
    }
}

impl From<&str> for PartType {
    fn from(name: &str) -> Self {
        Self(PartKind::parse(name).ok_or_else(|| name.to_owned()))
    }
}

impl PartType {
    pub(super) fn definition(&self) -> Option<PartDefinition> {
        self.known().map(PartKind::definition)
    }
    pub(super) fn known(&self) -> Option<PartKind> {
        self.0.as_ref().ok().copied()
    }

    pub(crate) fn as_str(&self) -> &str {
        match &self.0 {
            Ok(kind) => kind.as_str(),
            Err(name) => name,
        }
    }
}

impl Serialize for PartType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl std::fmt::Display for PartType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for PartKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}
use PartKind::*;

pub fn part_definition(kind: &str) -> Option<PartDefinition> {
    Some(PartKind::parse(kind)?.definition())
}

impl PartKind {
    pub(super) fn is_port(self) -> bool {
        matches!(self, Port | InputPort | OutputPort)
    }

    pub(super) fn is_sensor(self) -> bool {
        matches!(self, VoltageSensor | CurrentSensor)
    }

    pub(crate) fn definition(self) -> PartDefinition {
        let kind = self;
        use PinKind::{Electrical, SignalInput, SignalOutput};

        let (pins, defaults) = part_terminals(kind);
        let measurement = match kind {
            Voltmeter | VoltageProbe | VoltageSensor => Some(Measurement {
                quantity: "voltage",
                unit: "V",
                from_pin: pins[0],
                to_pin: pins.get(1).copied(),
            }),
            Ammeter | CurrentSensor => Some(Measurement {
                quantity: "current",
                unit: "A",
                from_pin: pins[0],
                to_pin: Some(pins[1]),
            }),
            DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
            | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
            | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Label
            | Constant | Step | Ramp | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc
            | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi
            | MathFunction | TransferFunction | LowPassFilter | NotchFilter | PrController
            | Type2 | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Port
            | InputPort | OutputPort | Subcircuit => None,
        };
        let pin_offsets: &[_] = match kind {
            IdealTransformer => &[[-1, -1], [-1, 1], [1, -1], [1, 1]],
            Ground => &[[0, -1]],
            VoltageProbe | Label => &[[0, 1]],
            // The body diode's anode is at S and cathode at D.
            Nmos => &[[0, -1], [-1, 0], [0, 1]],
            Resistor | Inductor | Ammeter => &[[-1, 0], [1, 0]],
            VariableResistor => &[[-1, 0], [1, 0], [0, -1]],
            Diode => &[[0, 1], [0, -1]],
            Sine | VoltageSensor => &[[0, -1], [0, 1], [1, 0]],
            SignalVoltage | SignalCurrent => &[[0, -1], [0, 1], [-1, 0]],
            CurrentSensor => &[[-1, 0], [1, 0], [0, -1]],
            Constant | Step | Ramp => &[[1, 0]],
            Multiply | Sum => &[[1, 0]],
            AbcToAlphaBeta => &[[-1, -1], [-1, 0], [-1, 1], [1, -1], [1, 1], [1, 0]],
            AlphaBetaToAbc => &[[-1, -1], [-1, 1], [-1, 0], [1, -1], [1, 0], [1, 1]],
            AlphaBetaToDq | DqToAlphaBeta => &[[-1, -1], [-1, 1], [0, 2], [1, -1], [1, 1]],
            Sampler | Gain | Limiter | Integrator | Pi | MathFunction | TransferFunction
            | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag | AcInjection | Not
            | Sin | Cos => &[[-1, 0], [1, 0]],
            Pwm => &[[1, 0]],
            DutyPwm => &[[1, 0], [-1, 0]],
            PhaseShiftPwm => &[[-1, -1], [-1, 1], [1, -2], [1, -1], [1, 1], [1, 2]],
            DigitalPwm => &[[-1, 0], [1, -1], [1, 1]],
            Carrier => &[[1, 0]],
            // Logic blocks stand in the place of a comparator.
            Comparator | And | Or | Xor => &[[-1, -1], [-1, 1], [2, 0]],
            Atan2 => &[[-1, -1], [-1, 1], [1, 0]],
            // The inside of the definition lies on the terminal side.
            Port | InputPort => &[[1, 0]],
            OutputPort => &[[-1, 0]],
            Subcircuit => &[],
            DcCurrent | Dc | Capacitor | TimedSwitch | Voltmeter => &[[0, -1], [0, 1]],
        };
        PartDefinition {
            kind,
            pins,
            pin_offsets,
            defaults,
            fields: match kind {
                Sampler => &[
                    ("soc", "frequency_Hz", DEFAULT_CLOCK.0 as f64),
                    ("soc", "phase_deg", DEFAULT_CLOCK.1 as f64),
                ],
                DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor
                | VariableResistor | Inductor | Capacitor | IdealTransformer | Ground | Diode
                | Nmos | TimedSwitch | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm | Carrier
                | Comparator | Voltmeter | Ammeter | VoltageProbe | Label | VoltageSensor
                | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2 | Sum
                | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Gain
                | Limiter | Integrator | Pi | MathFunction | TransferFunction | LowPassFilter
                | NotchFilter | PrController | Type2 | LeadLag | AcInjection | Not | And | Or
                | Xor | Sin | Cos | Port | InputPort | OutputPort | Subcircuit => &[],
            },
            measurement,
            recording_pins: match kind {
                Nmos => Some(["d", "s"]),
                DcCurrent | Dc | Sine | Resistor | VariableResistor | Inductor | Capacitor
                | Diode | TimedSwitch | SignalVoltage | SignalCurrent => Some([pins[0], pins[1]]),
                IdealTransformer | Ground | Pwm | DutyPwm | PhaseShiftPwm | DigitalPwm
                | Carrier | Comparator | Voltmeter | Ammeter | VoltageProbe | Label
                | VoltageSensor | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2
                | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta
                | Sampler | Gain | Limiter | Integrator | Pi | MathFunction | TransferFunction
                | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag | AcInjection
                | Not | And | Or | Xor | Sin | Cos | Port | InputPort | OutputPort | Subcircuit => {
                    None
                }
            },
            id_prefix: kind.id_prefix(),
            voltage_source: match kind {
                Dc | Sine | SignalVoltage => true,
                DcCurrent | SignalCurrent | Resistor | VariableResistor | Inductor | Capacitor
                | IdealTransformer | Ground | Diode | Nmos | TimedSwitch | Pwm | DutyPwm
                | PhaseShiftPwm | DigitalPwm | Carrier | Comparator | Voltmeter | Ammeter
                | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
                | Multiply | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
                | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
                | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
                | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort
                | OutputPort | Subcircuit => false,
            },
            duty_update_timing: (kind == DutyPwm).then_some("cycleStart"),
            choices: match kind {
                DigitalPwm => &[
                    ("socEvent", &["zero", "prd"]),
                    ("shadowLoad", &["zero", "prd", "both"]),
                ],
                AbcToAlphaBeta | AlphaBetaToAbc => &[("zeroSequence", &["off", "on"])],
                AlphaBetaToDq | DqToAlphaBeta => &[("alignment", &["cos", "sin"])],
                Integrator => &[("limitMode", &["clamp", "wrap"])],
                Sine => &[("thetaOutput", &["off", "zeroToTwoPi", "minusPiToPi"])],
                Port | InputPort | OutputPort => &[("side", &PORT_SIDES)],
                DcCurrent | Dc | SignalVoltage | SignalCurrent | Resistor | VariableResistor
                | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
                | Pwm | DutyPwm | PhaseShiftPwm | Carrier | Comparator | Voltmeter | Ammeter
                | VoltageProbe | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp
                | Multiply | Atan2 | Sum | Sampler | Gain | Limiter | Pi | MathFunction
                | TransferFunction | LowPassFilter | NotchFilter | PrController | Type2
                | LeadLag | AcInjection | Not | And | Or | Xor | Sin | Cos | Subcircuit => &[],
            },
            arrays: if kind == TransferFunction {
                &[
                    ("numerator", &[1.0]),
                    ("denominator", &[1e-4, 1.0]),
                    ("initialState", &[]),
                ]
            } else {
                &[]
            },
            pin_kinds: match kind {
                VoltageProbe => &[PinKind::VoltageProbe],
                Label => &[PinKind::NetLabel],
                Sine | VoltageSensor | CurrentSensor => &[Electrical, Electrical, SignalOutput],
                Constant | Step | Ramp => &[SignalOutput],
                Multiply | Sum => &[SignalOutput],
                AbcToAlphaBeta | AlphaBetaToAbc => &[
                    SignalInput,
                    SignalInput,
                    SignalInput,
                    SignalOutput,
                    SignalOutput,
                    SignalOutput,
                ],
                AlphaBetaToDq | DqToAlphaBeta => &[
                    SignalInput,
                    SignalInput,
                    SignalInput,
                    SignalOutput,
                    SignalOutput,
                ],
                Sampler | Gain | Limiter | Integrator | Pi | MathFunction | TransferFunction
                | LowPassFilter | NotchFilter | PrController | Type2 | LeadLag | AcInjection
                | Not | Sin | Cos => &[SignalInput, SignalOutput],
                Pwm | Carrier => &[SignalOutput],
                DutyPwm => &[SignalOutput, SignalInput],
                PhaseShiftPwm => &[
                    SignalInput,
                    SignalInput,
                    SignalOutput,
                    SignalOutput,
                    SignalOutput,
                    SignalOutput,
                ],
                DigitalPwm => &[SignalInput, SignalOutput, SignalOutput],
                Comparator | Atan2 | And | Or | Xor => &[SignalInput, SignalInput, SignalOutput],
                Nmos => &[Electrical, SignalInput, Electrical],
                VariableResistor | SignalVoltage | SignalCurrent => {
                    &[Electrical, Electrical, SignalInput]
                }
                // Inside the definition an input port drives its net.
                InputPort => &[SignalOutput],
                OutputPort => &[SignalInput],
                DcCurrent | Dc | Resistor | Inductor | Capacitor | IdealTransformer | Ground
                | Diode | TimedSwitch | Voltmeter | Ammeter | Port | Subcircuit => &[],
            },
            port: kind.is_port(),
        }
    }
}

/// The canonical text of an unlimited limit. It stays text in the numeric
/// circuit too, because JSON has no infinity.
pub(super) fn unlimited(kind: PartKind, key: &str, value: &Value) -> Option<&'static str> {
    if !matches!(kind, Limiter | Integrator | Pi | Type2) {
        return None;
    }
    [("min", "-inf"), ("max", "inf")]
        .into_iter()
        .find(|&(limit, text)| {
            limit == key && value.as_str().is_some_and(|value| value.trim() == text)
        })
        .map(|(_, text)| text)
}

/// The value of a validated numeric slot, infinite for an unlimited limit.
pub(crate) fn slot_number(value: &Value) -> Option<f64> {
    match value.as_str() {
        Some("inf") => Some(f64::INFINITY),
        Some("-inf") => Some(f64::NEG_INFINITY),
        _ => value.as_f64(),
    }
}

/// The JSON of a numeric slot's value, the reverse of `slot_number`.
pub(super) fn slot_value(number: f64) -> Value {
    if number == f64::INFINITY {
        "inf".into()
    } else if number == f64::NEG_INFINITY {
        "-inf".into()
    } else {
        number.into()
    }
}

/// Check local constraints on the numeric slots before inspecting connectivity
/// or building solver equations. Optional parameters use the library defaults.
pub(super) fn validate_numeric_domains(id: &str, part: &super::Part) -> Result<(), super::Error> {
    let number = |key: &str| slot_number(&part.parameters[key]).expect("validated parameter");
    let domain = |key: &str, message: String| super::Error::parameter_domain(id, key, message);
    let kind = part.kind.known().expect("validated part");
    let definition = kind.definition();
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
    if kind == Integrator
        && part
            .parameters
            .get("limitMode")
            .is_some_and(|mode| mode == "wrap")
    {
        let mut unlimited = ["min", "max"]
            .into_iter()
            .filter(|key| number(key).is_infinite());
        if let Some(key) = unlimited.next() {
            let other = unlimited.next();
            let limits = match other {
                Some(_) => "min and max to numbers".to_owned(),
                None => format!("{key} to a number"),
            };
            let error = domain(
                key,
                format!("Wrapping integrator requires finite limits: set {limits} first"),
            )
            .with_expression(super::expression::Detail::whole(
                "finiteLimitRequired",
                part.parameters
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ))
            .related_parameter(id, "limitMode");
            return Err(match other {
                Some(other) => error.related_parameter(id, other),
                None => error,
            });
        }
    }
    let positive =
        |key: &'static str| (number(key) <= 0.0).then(|| (key, format!("{key} must be positive")));
    let nonnegative = |key: &'static str| (key, format!("{key} must be nonnegative"));
    let violation = match kind {
        LowPassFilter if !matches!(number("order"), 1.0 | 2.0) => Some(("order", "order must be 1 or 2".into())),
        LowPassFilter => positive("frequency_Hz").or_else(|| positive("dampingRatio")),
        NotchFilter => positive("frequency_Hz").or_else(|| positive("bandwidth_Hz")),
        PrController => positive("frequency_Hz").or_else(|| positive("bandwidth_rad_s")),
        Type2 | LeadLag if number("zeroFrequency_Hz") <= 0. => positive("zeroFrequency_Hz"),
        Type2 | LeadLag if number("poleFrequency_Hz") <= 0. => positive("poleFrequency_Hz"),
        Resistor => positive("resistance_ohm"),
        Capacitor => positive("capacitance_F"),
        Inductor => positive("inductance_H"),
        IdealTransformer => positive(TURNS_RATIO),
        Pwm | DutyPwm if number("frequency_Hz") <= 0.0 => positive("frequency_Hz"),
        TimedSwitch if number("switchTime_s") < 0.0 => Some(nonnegative("switchTime_s")),
        Step if number("stepTime_s") < 0.0 => Some(nonnegative("stepTime_s")),
        Ramp if number("startTime_s") < 0.0 => Some(nonnegative("startTime_s")),
        TimedSwitch if !matches!(number("initiallyClosed"), 0.0 | 1.0) => {
            Some(("initiallyClosed", "initiallyClosed must be 0 or 1".into()))
        }
        Pwm if !(0.0 < number("duty") && number("duty") < 1.0) => {
            Some(("duty", "PWM duty must be in (0, 1)".into()))
        }
        Ramp
            if number("finalValue") != 0.0
                && (number("slope_per_s") == 0.0
                    || number("slope_per_s").signum() != number("finalValue").signum()) =>
        {
            Some((
                "slope_per_s",
                "Ramp slope must point toward finalValue".into(),
            ))
        }
        Integrator if part.parameters.get("limitMode").is_some_and(|mode| mode == "wrap")
            && number("min") >= number("max") => Some(("min", "Wrapping integrator requires min < max".into())),
        Limiter | Integrator | Pi | Type2 if number("min") > number("max") => {
            let name = if kind == Limiter {
                "Limiter"
            } else if kind == Type2 {
                "Type II"
            } else if kind == Integrator {
                "Integrator"
            } else {
                "PI"
            };
            Some(("min", format!("{name} min must not exceed max")))
        }
        Carrier if !matches!(number("waveform"), 0.0 | 1.0) => Some((
            "waveform",
            "waveform must be 0 (triangle) or 1 (rising sawtooth)".into(),
        )),
        Carrier => ["frequency_Hz", "amplitude_pp", "phase_deg"]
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
        PhaseShiftPwm => {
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
        DigitalPwm => {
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
        DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | VariableResistor | Ground | Diode | Nmos
        | TimedSwitch | Pwm | DutyPwm | Comparator | Voltmeter | Ammeter | VoltageProbe
        | Label | VoltageSensor | CurrentSensor | Constant | Step | Ramp | Multiply
         | Atan2 | Sum | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq
        | DqToAlphaBeta | Sampler | Gain | Limiter | Integrator | Pi | MathFunction
        | Type2 | LeadLag | TransferFunction | AcInjection | Not | And | Or | Xor | Sin | Cos | Port | InputPort | OutputPort
        | Subcircuit => None,
    };
    match violation {
        Some((key, message)) => {
            let error = domain(key, message);
            Err(match key {
                "slope_per_s" if kind == Ramp => error.related_parameter(id, "finalValue"),
                "min" if kind == Integrator && number("min") == number("max") => error
                    .related_parameter(id, "max")
                    .related_parameter(id, "limitMode"),
                "min" if matches!(kind, Limiter | Integrator | Pi | Type2) => {
                    error.related_parameter(id, "max")
                }
                "isrDelay_s" | "deadTime_s" if kind == DigitalPwm => {
                    error.related_parameter(id, "frequency_Hz")
                }
                "deadTime_s" | "maxFrequency_Hz" if kind == PhaseShiftPwm => {
                    let mut error = error;
                    let bound = if key == "maxFrequency_Hz" {
                        "minFrequency_Hz"
                    } else if number(key) >= 0.0 {
                        "maxFrequency_Hz"
                    } else {
                        return Err(error);
                    };
                    error
                        .operation_paths
                        .push(super::variables::parameter_path(id, bound));
                    error
                }
                _ => error,
            })
        }
        None if kind.is_filter() => super::transfer::Filter::read(id, part).map(|_| ()),
        None => Ok(()),
    }
}
