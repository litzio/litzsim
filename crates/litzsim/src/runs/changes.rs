//! Spike #972 only: what each listed run changed, read from the circuit
//! snapshot every run folder already keeps. Not product code.
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

/// Keys that only move the drawing.
const DRAWING: [&str; 3] = ["layout", "routes", "version"];

/// The parts of a circuit document that can change a result.
pub(super) struct Values(Map<String, Value>);

pub(super) fn read(path: &Path) -> Option<Values> {
    let text = fs::read(path).ok()?;
    match serde_json::from_slice(&text).ok()? {
        Value::Object(mut map) => {
            for key in DRAWING {
                map.remove(key);
            }
            Some(Values(map))
        }
        _ => None,
    }
}

fn object<'a>(map: &'a Map<String, Value>, key: &str) -> Map<String, Value> {
    map.get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn push_map(out: &mut Vec<Value>, kind: &str, prefix: &str, from: &Map<String, Value>, to: &Map<String, Value>) {
    let mut keys: Vec<_> = from.keys().chain(to.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        let (a, b) = (from.get(key), to.get(key));
        if a != b {
            out.push(json!({"kind": kind, "name": format!("{prefix}{key}"), "from": a, "to": b}));
        }
    }
}

/// Changes from `older` to `newer`, values first, then structure.
pub(super) fn between(older: &Values, newer: &Values) -> Vec<Value> {
    let (a, b) = (&older.0, &newer.0);
    let mut out = Vec::new();
    push_map(&mut out, "variable", "", &object(a, "variables"), &object(b, "variables"));
    let (pa, pb) = (object(a, "parts"), object(b, "parts"));
    let mut structure = Vec::new();
    for (id, part) in &pb {
        let Some(before) = pa.get(id) else {
            structure.push(json!({"kind": "partAdded", "name": id}));
            continue;
        };
        if before.get("type") != part.get("type") {
            structure.push(json!({"kind": "partType", "name": id}));
            continue;
        }
        let params = |p: &Value| p.get("parameters").and_then(Value::as_object).cloned().unwrap_or_default();
        push_map(&mut out, "parameter", &format!("{id}."), &params(before), &params(part));
        if before.get("state") != part.get("state") {
            out.push(json!({"kind": "state", "name": id, "from": before.get("state"), "to": part.get("state")}));
        }
    }
    for id in pa.keys().filter(|id| !pb.contains_key(*id)) {
        structure.push(json!({"kind": "partRemoved", "name": id}));
    }
    push_map(&mut out, "simulation", "", &object(a, "simulation"), &object(b, "simulation"));
    if a.get("nets") != b.get("nets") {
        structure.push(json!({"kind": "wiring"}));
    }
    let mut others: Vec<_> = a.keys().chain(b.keys())
        .filter(|k| !["variables", "parts", "simulation", "nets"].contains(&k.as_str()))
        .collect();
    others.sort();
    others.dedup();
    for key in others {
        if a.get(key) != b.get(key) {
            structure.push(json!({"kind": "other", "name": key}));
        }
    }
    out.extend(structure);
    out
}

/// The values a sweep case applied, if the run came from a sweep or batch.
pub(super) fn case(path: &Path) -> Option<Value> {
    let text = fs::read(path.join("case.json")).ok()?;
    let case: Value = serde_json::from_slice(&text).ok()?;
    Some(json!({
        "applied": case.get("applied").cloned().unwrap_or(Value::Null),
        "operations": case.get("operations").cloned().unwrap_or(Value::Null),
    }))
}
