use super::{BRIDGE_PERIOD, BUCK_PERIOD};
use serde_json::{Value, json};

pub fn diode_bridge() -> Value {
    json!({
        "version":5, "layout":{}, "simulation":{"timeStep_s":7e-6,"stopTime_s":2e-3},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "V":{"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":1000,"internalResistance_ohm":0}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10},"record":{"current":true}},
            "D1":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
            "D2":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
            "D3":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
            "D4":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}}
        },
        "nets":{
            "acPlus":["V.p","D1.a","D4.k"],
            "acMinus":["G.ref","V.n","D2.a","D3.k"],
            "dcPlus":["R.p","D1.k","D2.k"],
            "dcMinus":["R.n","D3.a","D4.a"]
        }
    })
}

pub fn offset_rectifier(offset: f64) -> Value {
    json!({
        "version":5, "layout":{}, "simulation":{"timeStep_s":BRIDGE_PERIOD,"stopTime_s":BRIDGE_PERIOD},
        "parts":{
            "G":{"type":"ground","parameters":{}},
            "S":{"type":"sine","parameters":{"amplitude_V":1,"frequency_Hz":1000}},
            "V":{"type":"dc","parameters":{"voltage_V":offset}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10},"record":{"current":true}},
            "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}}
        },
        "nets":{"gnd":["G.ref","V.n","R.n"],"offset":["V.p","S.n"],"input":["S.p","D.a"],"load":["D.k","R.p"]}
    })
}

pub fn clamp_buck(initial: f64) -> Value {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../../examples/buck.litzsim")).unwrap();
    value["simulation"] = json!({"timeStep_s": 0.37e-6, "stopTime_s": 2.0 * BUCK_PERIOD});
    value["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!(0);
    value["parts"]["C1"] =
        json!({"type":"dc","parameters":{"voltage_V":3,"internalResistance_ohm":0}});
    value["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(initial);
    value["parts"]["L1"]["record"] = json!({"current":true,"voltage":true});
    value["parts"]["D1"]["record"] = json!({"current":true,"voltage":true});
    value
}
