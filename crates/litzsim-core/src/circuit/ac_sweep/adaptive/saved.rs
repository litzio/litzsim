//! Rebuild the physical cut without solving again, even for an inner PI.
use super::*;
use crate::circuit::{ac_sweep::measurement::Pair, facts::AnalysisView, step::ac_target};

pub fn metadata(p: &Prepared) -> Result<Value, Error> {
    let s = &p.selection;
    let view = AnalysisView::new(&p.sweep)?;
    let parts = &view.numeric().circuit().parts;
    let mut selection = json!(s);
    for signal in selection["signals"].as_object_mut().unwrap().values_mut() {
        signal["basis"] = json!(if signal["sampleAt"].is_null() {
            "continuous"
        } else {
            "held"
        });
    }
    let single = if s.block_id.is_none() && s.responses.iter().any(|r| r.loop_gain) {
        super::super::tuning::candidates(&p.sweep, &s.injection)
            .ok()
            .and_then(|mut list| (list.eligible.len() == 1).then(|| list.eligible.remove(0).id))
    } else {
        None
    };
    let id = s.block_id.as_ref().or(single.as_ref());
    let gains = id.and_then(|i| parts.get(i)).and_then(|part| {
        let p = &part.parameters;
        match part.kind() {
            PartKind::Pi => Some(json!({"Kp":p["kp"],"Ki":p["ki"]})),
            PartKind::Gain => Some(json!({"gain":p["gain"]})),
            PartKind::TransferFunction => {
                Some(json!({"numerator":p["numerator"],"denominator":p["denominator"]}))
            }
            _ => None,
        }
    });
    Ok(json!({"selection":selection,"blockId":id,"gains":gains}))
}

fn missing() -> Value {
    json!({"code":"responseUnavailable","path":"/pair","message":"Missing saved sweep components"})
}

pub fn select(table: &mut Value, pair: Pair) -> Result<(), Value> {
    let source = Document::from_bytes(table["measuredDocument"].to_string().as_bytes())
        .map_err(|e| json!(e))?;
    if table["baseRevision"] != source.revision()
        || table["simulationRevision"] != source.simulation_revision()
    {
        return Err(missing());
    }
    let load = &table["settings"]["fixedLoad"];
    let doc = if load.is_null() {
        source
    } else {
        fix_load(
            &source,
            load["pin"].as_str().ok_or_else(missing)?,
            load["value"].as_f64().ok_or_else(missing)?,
        )
        .map_err(|e| json!(e))?
    };
    let mut s = if table["target"].is_null() {
        let id = table["settings"]["blockId"].as_str().ok_or_else(missing)?;
        let is_loop = table["selection"]["responses"]
            .as_array()
            .ok_or_else(missing)?
            .iter()
            .any(|x| {
                x["loopGain"] == true
                    && x["output"] == pair.output
                    && x["reference"] == pair.reference
            });
        ac_target::explicit(&doc, id, &pair.output, &pair.reference, is_loop)
            .map_err(|e| json!(e))?
            .selection
    } else {
        let mut target: ac_target::Request =
            serde_json::from_value(table["target"].clone()).map_err(|_| missing())?;
        target.output = Some(pair.output);
        target.reference = Some(pair.reference);
        ac_target::check(&doc, &target).map_err(|e| json!(e))?
    };
    if table["selection"]["injection"] != s.injection || table["selection"]["site"] != json!(s.site)
    {
        return Err(missing());
    }
    let p = &mut s.selected;
    if let Some(sign) = pair.sign {
        if !matches!(sign, -1 | 1) {
            return Err(
                json!({"code":"invalidRequest","path":"/pair/sign","message":"Expected sign -1 or 1"}),
            );
        }
        if sign != p.sign {
            p.sign = sign;
            p.loop_gain = false;
            p.kind = "custom";
        }
    }
    for key in [&p.reference, &p.output] {
        let saved = &table["selection"]["signals"][key];
        if saved["sampleAt"] != json!(s.signals[key].sample_at)
            || saved["pin"] != s.signals[key].pin
            || saved["returnPin"] != json!(s.signals[key].return_pin)
        {
            return Err(missing());
        }
    }
    if p.loop_gain && table["settings"]["mode"] != "loop" {
        table["crossings"] = table["loopResult"]["crossings"].clone();
        table["summary"] = table["loopResult"]["summary"].clone();
        if !table["crossings"].is_array() || !table["summary"].is_object() {
            return Err(missing());
        }
    } else if !p.loop_gain {
        table["crossings"] = json!([]);
        table["summary"] = crossings::summary(&[], "notApplicable");
    }
    table["selection"]["selected"] = json!(p);
    table["settings"]["mode"] = json!(if p.loop_gain { "loop" } else { "transfer" });
    table["settings"]["input"] = json!(p.reference);
    table["settings"]["output"] = json!(p.output);
    table["settings"]["sign"] = json!(p.sign);
    for field in ["rows", "extra"] {
        for row in table[field].as_array_mut().ok_or_else(missing)? {
            let components: Spectrum =
                serde::Deserialize::deserialize(&*row).map_err(|_| missing())?;
            let has = |key: &String| {
                if s.signals[key].sample_at.is_some() {
                    components.held_spectrum.contains_key(key)
                } else {
                    components.spectrum.contains_key(key)
                }
            };
            if !has(&s.selected.reference) || !has(&s.selected.output) {
                return Err(missing());
            }
            let periodic = row["reasons"]
                .as_array()
                .ok_or_else(missing)?
                .iter()
                .any(|x| x == "periodic");
            let mut reading = components.read(
                &s,
                &s.selected,
                row["peak"].as_f64().ok_or_else(missing)?,
                periodic && field == "extra",
            );
            if periodic {
                reading.reason("periodic")
            }
            if row["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x == "limit")
            {
                reading.reason("limit")
            }
            for warning in [
                "aboveRecommendedBand",
                "conductionChanged",
                "gridSensitivity",
            ] {
                if row["warnings"]
                    .as_array()
                    .ok_or_else(missing)?
                    .iter()
                    .any(|x| x == warning)
                {
                    reading.warnings.push(warning);
                    if warning != "aboveRecommendedBand" {
                        reading.reason("amplitude")
                    }
                }
            }
            row.as_object_mut()
                .ok_or_else(missing)?
                .remove("commandSnr_dB");
            row.as_object_mut()
                .ok_or_else(missing)?
                .extend(json!(reading).as_object().unwrap().clone());
        }
    }
    Ok(())
}
