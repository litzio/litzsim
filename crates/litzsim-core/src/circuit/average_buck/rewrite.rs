use super::{Buck, Connections, Document, Error, STEPS_PER_PERIOD, topology};
use serde_json::{Value, json};

pub(super) fn replace(
    source: &Document,
    nets: &Connections<'_>,
    b: &Buck<'_>,
) -> Result<Document, Error> {
    let src = &source.0;
    let prefix = (1..)
        .map(|i| format!("Avg{i}_"))
        .find(|s| {
            !src.parts
                .keys()
                .chain(src.nets.keys())
                .any(|id| id.starts_with(s))
        })
        .unwrap();
    let mut copy = serde_json::to_value(source).expect("validated document");
    let obj = copy.as_object_mut().unwrap();
    obj.remove("bends");
    obj.remove("routes");
    let sim = obj.get_mut("simulation").unwrap().as_object_mut().unwrap();
    sim.remove("outputStep_s");
    sim.remove("outputStart_s");
    sim.insert("timeStep_s".into(), json!(b.period / STEPS_PER_PERIOD));

    let parts = copy["parts"].as_object_mut().unwrap();
    parts.remove(b.q);
    parts.remove(b.diode);
    let fixed = src.parts[b.pwm].kind.as_str() == "pwm";
    if fixed {
        parts.insert(
            b.pwm.into(),
            json!({"type":"constant","parameters":{"value":src.parts[b.pwm].parameters["duty"]}}),
        );
    }
    let mut add = |id: &str, kind: &str, parameters: Value| {
        parts.insert(
            format!("{prefix}{id}"),
            json!({"type":kind,"parameters":parameters}),
        );
    };
    add("Duty", "limiter", json!({"min":0,"max":1}));
    for (id, kind) in [
        ("Vin", "voltageSensor"),
        ("IL", "currentSensor"),
        ("Bus", "signalCurrent"),
        ("Mid", "signalVoltage"),
    ] {
        add(id, kind, json!({"gain":1}));
    }
    for id in ["DV", "DI"] {
        add(id, "multiply", json!({"inputs":"**","iconShape":"round"}))
    }
    if b.hold {
        // A sampler would latch the preceding PI value, delaying the first pulse by T.
        add(
            "Latch",
            "pi",
            json!({"kp":1,"ki":0,"min":0,"max":1,"initialIntegral":0,
            "sampleClock":{"mode":"pwm","pwm":b.pwm,"position":0}}),
        );
    }

    let gate = nets.net_of(&format!("{}.g", b.q));
    let sw = nets.net_of(&format!("{}.s", b.q));
    let mut wiring = serde_json::Map::new();
    for (id, pins) in &src.nets {
        let resolved = nets.resolved_id(id);
        if resolved == gate || resolved == sw {
            for pin in pins {
                if let Some(label) = pin.strip_suffix(".p")
                    && src.parts[label].kind.as_str() == "label"
                {
                    parts.remove(label);
                }
            }
            continue;
        }
        let mut keep = pins.clone();
        keep.retain(|p| p != &format!("{}.d", b.q) && p != &format!("{}.a", b.diode));
        for (anchor, extra) in [
            (format!("{}.p", b.dc), &["Vin.p", "Bus.p"][..]),
            (format!("{}.n", b.dc), &["Vin.n", "Bus.n", "Mid.n"][..]),
            (
                format!("{}.duty", b.pwm),
                &[if b.hold { "Latch.in" } else { "Duty.in" }][..],
            ),
        ] {
            if pins.contains(&anchor) {
                keep.extend(extra.iter().map(|p| format!("{prefix}{p}")))
            }
        }
        if keep.len() < 2 {
            return Err(topology(id));
        }
        wiring.insert(id.clone(), json!(keep));
    }
    if fixed {
        wiring.insert(
            format!("{prefix}Set"),
            json!([format!("{}.out", b.pwm), format!("{prefix}Duty.in")]),
        );
    }
    wiring.insert(
        format!("{prefix}Line"),
        json!([format!("{prefix}IL.n"), format!("{}.p", b.l)]),
    );
    let mut wire = |name: &str, pins: &[&str]| {
        wiring.insert(
            format!("{prefix}{name}"),
            Value::Array(pins.iter().map(|p| json!(format!("{prefix}{p}"))).collect()),
        );
    };
    if b.hold {
        wire("Held", &["Latch.out", "Duty.in"])
    }
    wire("D", &["Duty.out", "DV.in1", "DI.in1"]);
    wire("V", &["Vin.out", "DV.in2"]);
    wire("I", &["IL.out", "DI.in2"]);
    wire("Voltage", &["DV.out", "Mid.in"]);
    wire("Current", &["DI.out", "Bus.in"]);
    wire("Switch", &["Mid.p", "IL.p"]);

    let mut layout = serde_json::Map::new();
    let bottom = src.layout.values().map(|p| p.y).max().unwrap_or(0);
    for id in parts.keys() {
        if let Some(old) = src.layout.get(id) {
            layout.insert(id.clone(), json!(old));
        } else {
            let (x, y) = match &id[prefix.len()..] {
                "Latch" => (0, 1),
                "Duty" => (1, 1),
                "Vin" => (1, 2),
                "DV" => (2, 2),
                "DI" => (2, 1),
                "Bus" => (3, 1),
                "Mid" => (3, 2),
                _ => (4, 2),
            };
            layout.insert(id.clone(), json!({"x":x*12,"y":i64::from(bottom)+y*10}));
        }
    }
    copy["layout"] = Value::Object(layout);
    copy["nets"] = Value::Object(wiring);
    Document::from_bytes(&serde_json::to_vec(&copy).unwrap())
}
