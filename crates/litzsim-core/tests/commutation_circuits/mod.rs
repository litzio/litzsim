use super::{BRIDGE_PERIOD, BUCK_PERIOD};
use serde_json::{Value, json};

pub fn diode_bridge() -> Value {
    json!({
        "version":19, "layout":{}, "simulation":{"timeStep_s":7e-6,"stopTime_s":2e-3},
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
        "version":19, "layout":{}, "simulation":{"timeStep_s":BRIDGE_PERIOD,"stopTime_s":BRIDGE_PERIOD},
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
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/solver/buck.litzsim"
    ))
    .unwrap();
    value["simulation"] = json!({"timeStep_s": 0.37e-6, "stopTime_s": 2.0 * BUCK_PERIOD});
    value["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!(0);
    value["parts"]["C1"] =
        json!({"type":"dc","parameters":{"voltage_V":3,"internalResistance_ohm":0}});
    value["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(initial);
    value["parts"]["L1"]["record"] = json!({"current":true,"voltage":true});
    value["parts"]["D1"]["record"] = json!({"current":true,"voltage":true});
    value
}

#[allow(dead_code)]
pub fn interleaved_buck(phases: u32, stop: f64) -> Value {
    let mut input = json!({"version":19,"layout":{},"simulation":{"timeStep_s":1e-8,"stopTime_s":stop},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"dc","parameters":{"voltage_V":12}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":1e-4,"initialVoltage_V":0,"esr_ohm":0}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":20}},
        "CMD":{"type":"constant","parameters":{"value":0.3}}},
        "nets":{"gnd":["G.ref","V.n","C.n","R.n"],"in":["V.p"],"out":["C.p","R.p"],"cmd":["CMD.out"]}});
    for k in 0..phases {
        let id = |name: &str| format!("{name}{k}");
        input["parts"][id("Q")] = json!({"type":"nmos","parameters":{}});
        input["parts"][id("D")] =
            json!({"type":"diode","parameters":{},"record":{"current":true,"voltage":true}});
        input["parts"][id("L")] = json!({"type":"inductor",
            "parameters":{"inductance_H":1e-5,"initialCurrent_A":0},"record":{"current":true}});
        input["parts"][id("CAR")] = json!({"type":"carrier","parameters":{"waveform":1,
            "frequency_Hz":100000,"amplitude_pp":1,"offset":0.5,"phase_deg":360.0 * f64::from(k) / f64::from(phases)}});
        input["parts"][id("K")] = json!({"type":"comparator","parameters":{}});
        for (net, part, terminal) in [
            ("in", "Q", "d"),
            ("gnd", "D", "a"),
            ("out", "L", "n"),
            ("cmd", "K", "plus"),
        ] {
            input["nets"][net]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{}.{terminal}", id(part))));
        }
        input["nets"][id("sw")] = json!([
            format!("{}.s", id("Q")),
            format!("{}.k", id("D")),
            format!("{}.p", id("L"))
        ]);
        input["nets"][id("car")] =
            json!([format!("{}.out", id("CAR")), format!("{}.minus", id("K"))]);
        input["nets"][id("gate")] = json!([format!("{}.out", id("K")), format!("{}.g", id("Q"))]);
    }
    input
}
