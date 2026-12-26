//! Circuits with two rows at one time (#532), for the stored values in
//! `same_time_rows` and for the reasons in the unit tests of the solver.
use serde_json::{Value, json};

pub const GRID: f64 = 0.25;

pub fn block(kind: &str, parameters: Value) -> Value {
    json!({"type": kind, "parameters": parameters, "record": {"output": true}})
}

pub fn ramp(slope: f64) -> Value {
    block(
        "ramp",
        json!({"startTime_s": 0, "slope_per_s": slope, "finalValue": 100}),
    )
}

pub fn sum(inputs: &str) -> Value {
    block("sum", json!({"inputs": inputs, "iconShape": "round"}))
}

pub fn sampler(frequency: f64, phase_deg: f64) -> Value {
    block(
        "sampler",
        json!({"soc": {"mode": "fixed", "frequency_Hz": frequency, "phase_deg": phase_deg}}),
    )
}

pub fn circuit(parts: Value, nets: Value) -> Value {
    json!({
        "version": 32, "layout": {},
        "simulation": {"timeStep_s": GRID, "stopTime_s": 1.5},
        "parts": parts, "nets": nets
    })
}

pub fn lead() -> Value {
    block(
        "transferFunction",
        json!({"numerator": [4, 1], "denominator": [1, 0]}),
    )
}

pub fn turn_on_circuit() -> Value {
    circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "RAMP": ramp(1.0),
            "LEVEL": block("constant", json!({"value": 0.6})),
            "SHIFT": sum("+-"),
            "E": {"type": "signalVoltage", "parameters": {}},
            "D": {"type": "diode", "parameters": {}, "record": {"current": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "F": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
            "RF": {"type": "resistor", "parameters": {"resistance_ohm": 1000}},
            "VS": block("voltageSensor", json!({"gain": 3})),
            "Z": sampler(2.0, 0.0),
            "ONE": block("constant", json!({"value": 1})),
            "COUNT": block("integrator", json!({"initialValue": 0, "min": "-inf", "max": "inf"}))
        }),
        json!({
            "ground": ["GND.ref", "E.n", "R.n", "F.n", "RF.n", "VS.n"],
            "ramp": ["RAMP.out", "SHIFT.in1", "F.in", "Z.in"],
            "level": ["LEVEL.out", "SHIFT.in2"], "shift": ["SHIFT.out", "E.in"],
            "input": ["E.p", "D.a"], "load": ["D.k", "R.p"],
            "free": ["F.p", "RF.p", "VS.p"], "one": ["ONE.out", "COUNT.in"]
        }),
    )
}

/// `Z` captures the constant 10 and `T` captures t at 5/8 s, halfway between
/// two grid times. Neither drives an electrical part, so the step is not split.
pub fn observation_between_grid_times() -> Value {
    circuit(
        json!({
            "RAMP": ramp(1.0), "TEN": block("constant", json!({"value": 10})),
            "Z": sampler(0.5, 112.5), "T": sampler(0.5, 112.5), "SUM": sum("++")
        }),
        json!({
            "ramp": ["RAMP.out", "SUM.in1", "T.in"], "ten": ["TEN.out", "Z.in"],
            "z": ["Z.out", "SUM.in2"]
        }),
    )
}

pub fn unlocated_jumps() -> Value {
    circuit(
        json!({
            "GND": {"type": "ground", "parameters": {}},
            "V": {"type": "sine", "parameters": {
                "amplitude_V": 1, "frequency_Hz": 1, "phase_deg": 72, "thetaOutput": "zeroToTwoPi"
            }, "record": {"output": true}},
            "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
            "ONE": block("constant", json!({"value": 1})),
            "I": block("integrator", json!({
                "initialValue": 0, "min": 0, "max": 0.875, "limitMode": "wrap"
            })),
            "RAMP": ramp(1.0), "LEVEL": block("constant", json!({"value": 0.875})),
            "Y": sum("+-"), "X": block("constant", json!({"value": -1})),
            "ANGLE": block("atan2", json!({})),
            "SIGN": block("mathFunction", json!({"inputCount": 1, "expression": "sign(x1)"}))
        }),
        json!({
            "ground": ["GND.ref", "V.n", "R.n"], "supply": ["V.p", "R.p"],
            "one": ["ONE.out", "I.in"], "ramp": ["RAMP.out", "Y.in1"],
            "level": ["LEVEL.out", "Y.in2"], "y": ["Y.out", "ANGLE.y", "SIGN.in1"], "x": ["X.out", "ANGLE.x"]
        }),
    )
}
