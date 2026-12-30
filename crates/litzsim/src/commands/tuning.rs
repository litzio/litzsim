use super::{
    Request, Selection, circuit, core_error, document, parse_ops, read_input, request_error,
    required, runs, text_arg, usage,
};
use circuit::ac_sweep::tuning::{self, Goal, Preview};
use serde_json::{Value, json};
use std::{ffi::OsString, path::Path};

pub(super) fn cli(preview: bool, file: &Path, args: &[OsString]) -> Result<Value, Value> {
    let mut options = std::collections::BTreeMap::new();
    for pair in args.chunks(2) {
        let [key, value] = pair else {
            return Err(usage());
        };
        if options.insert(text_arg(key)?, value.as_os_str()).is_some() {
            return Err(usage());
        }
    }
    let id = text_arg(options.remove("--sweep").ok_or_else(usage)?)?;
    let expected = text_arg(options.remove("--expect").ok_or_else(usage)?)?;
    let selection = Selection::new(
        if preview {
            "tuningPreview"
        } else {
            "tuningCandidates"
        },
        options.remove("--only").map(text_arg).transpose()?,
    )?;
    let mode = if preview {
        let block = text_arg(options.remove("--block").ok_or_else(usage)?)?;
        let mode = if let Some(path) = options.remove("--ops") {
            Preview::Edit {
                ops: parse_ops(&read_input(path)?)?,
                scope: options
                    .remove("--in")
                    .map(text_arg)
                    .transpose()?
                    .map(str::to_owned),
            }
        } else {
            let number = |v| {
                text_arg(v)?
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(usage)
            };
            Preview::Goal(Goal {
                hz: number(options.remove("--frequency-hz").ok_or_else(usage)?)?,
                margin: options
                    .remove("--phase-margin-deg")
                    .map(number)
                    .transpose()?,
            })
        };
        Some((block, mode))
    } else {
        None
    };
    if !options.is_empty() {
        return Err(usage());
    }
    let current = circuit::open(file).map_err(core_error)?.document;
    execute(file, &current, expected, id, mode, None).map(|r| selection.project(r))
}

pub(super) fn serve(r: &Request<'_>, jobs: &runs::batch::Jobs<String>) -> Result<Value, Value> {
    let file = required(r.file.as_deref(), "file")?;
    let current = match r.document {
        Some(raw) => document(raw)?,
        None => circuit::open(file).map_err(core_error)?.document,
    };
    let mode = match (r.op, r.block_id, r.ops, r.goal, r.scope.as_ref()) {
        ("tuningCandidates", None, None, None, None) => None,
        ("tuningPreview", Some(id), Some(raw), None, scope) => Some((
            id,
            Preview::Edit {
                ops: parse_ops(raw.get().as_bytes())?,
                scope: scope.cloned(),
            },
        )),
        ("tuningPreview", Some(id), None, Some(goal), None) => Some((id, Preview::Goal(goal))),
        _ => {
            return Err(request_error(
                "tuningPreview requires blockId and either ops or goal",
            ));
        }
    };
    execute(
        file,
        &current,
        required(r.expected_revision, "expectedRevision")?,
        required(r.sweep_id, "sweepId")?,
        mode,
        jobs.live_ac(file, required(r.sweep_id, "sweepId")?)?,
    )
}

fn execute(
    file: &Path,
    current: &circuit::Document,
    expected: &str,
    id: &str,
    mode: Option<(&str, Preview)>,
    live: Option<Value>,
) -> Result<Value, Value> {
    let mut table = match live {
        Some(t) => t,
        None => runs::sweeps::for_tuning(file, id)?,
    };
    let target = if !table["target"].is_null() {
        Some(tuning::SavedTarget::load(&mut table)?)
    } else {
        None
    };
    if table["settings"]["mode"] != "loop" {
        return Err(request_error(
            "보상기 조정에는 루프 이득 스윕이 필요합니다.",
        ));
    }
    let injection = required(table["settings"]["blockId"].as_str(), "settings.blockId")?;
    let snapshot;
    let measured = if let Some(source) = table.get("measuredDocument") {
        snapshot =
            circuit::Document::from_bytes(source.to_string().as_bytes()).map_err(core_error)?;
        &snapshot
    } else {
        current
    };
    if measured.simulation_revision() != table["simulationRevision"]
        || (target.is_some() && measured.revision() != table["baseRevision"])
    {
        return Err(
            json!({"code":"circuitChanged","message":"측정 당시의 원본 회로를 확인할 수 없습니다. 다시 측정하세요."}),
        );
    }
    let rows = required(table["rows"].as_array(), "rows")?;
    let block = mode.as_ref().map(|(id, _)| *id);
    let mut reply = tuning::request_from_rows(
        measured,
        current,
        expected,
        injection,
        target.as_ref(),
        &table,
        mode,
    )?;
    reply["sweepId"] = json!(id);
    if let Some(block) = block {
        reply["blockId"] = json!(block);
        if let Some(results) = reply["rows"].as_array_mut() {
            for (result, row) in results.iter_mut().zip(rows) {
                for key in ["frequency_Hz", "warnings", "solverWarnings", "reasons"] {
                    result[key] = row[key].clone();
                }
                if row["status"] != "completed" {
                    result["error"] = row["error"].clone();
                    result["status"] = row["status"].clone();
                }
            }
        }
    }
    Ok(reply)
}
