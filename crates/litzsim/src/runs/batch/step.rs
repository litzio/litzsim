//! Fixed-PWM step experiments share the batch lease, admission, workers and pruning.
use super::{Progress, RunGroup, admit_record, build_info, default_jobs, parallel_rows};
use crate::runs::{self, Response, State, error, io_error};
use litzsim_core::{
    circuit::{
        Document, Operation,
        step::{self, Kind, Stimulus},
    },
    waves::{self, StepResponse, StepWindow},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Selection {
    kind: Option<String>,
    id: Option<String>,
    before: Option<f64>,
    after: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    sum: Option<String>,
    stimulus: Selection,
    channel: Option<String>,
    start_s: Option<f64>,
    duration_s: Option<f64>,
    tolerance: Option<f64>,
    #[serde(rename = "blockId")]
    block: Option<String>,
    #[serde(rename = "in")]
    definition: Option<String>,
    #[serde(rename = "compareOps")]
    ops: Vec<Operation>,
    averages: bool,
}

fn invalid(msg: impl Into<String>) -> Value {
    error("invalidRequest", msg)
}

fn kind(s: &Stimulus) -> &'static str {
    match s.kind {
        Kind::Reference => "reference",
        Kind::Resistance => "resistance",
    }
}

fn stimulus(s: &Stimulus) -> Value {
    json!({"kind":kind(s),"id":s.id,"before":s.before,"after":s.after})
}

fn compensator(c: &step::Compensator) -> Value {
    let targets: Vec<_> = c
        .targets
        .iter()
        .map(|t| json!({"in":t.definition,"path":t.path,"source":t.source,"value":t.value}))
        .collect();
    json!({"id":c.id,"kind":c.kind,"source":c.source,"targets":targets})
}

fn default_block(path: &step::ControlLoop) -> Option<&str> {
    match path.compensators.as_slice() {
        [one] => Some(&one.id),
        _ => None,
    }
}

pub(crate) fn loop_info(path: &step::ControlLoop) -> Value {
    let outputs: Vec<_> = path
        .outputs
        .iter()
        .map(|o| {
            json!({
                "channel":o.channel, "unit":o.unit, "recorded":o.recorded,
                "before":o.before,"perReference":o.per_reference
            })
        })
        .collect();
    json!({
        "sum":path.sum,"sensor":path.sensor,"reference":path.reference,
        "injections":path.injections,"outputs":outputs,"heldReference":path.held_reference,
        "compensators":path.compensators.iter().map(compensator).collect::<Vec<_>>(),
        "defaultBlockId":default_block(path),
        "stimuli":path.stimuli.iter().map(stimulus).collect::<Vec<_>>(),
        "defaultChannel":path.default_channel,
        "defaultStimulus":path.default_stimulus().map(stimulus),
    })
}

pub fn preview(source: &Document) -> Response {
    let choices = step::candidates(source).map_err(|e| json!(e))?;
    let loops: Vec<_> = choices.loops.iter().map(loop_info).collect();
    Ok(
        json!({"ok":true,"revision":source.revision(),"pwm":choices.pwm,
        "period_s":choices.period_s,"loops":loops,"excluded":choices.excluded,
        "defaults":{"sum":choices.default_sum,"start_s":choices.start_s,
            "duration_s":choices.duration_s,"tolerance":choices.tolerance}}),
    )
}

pub(super) struct Plan {
    pub table: Value,
    pub(super) prepared: step::Prepared,
    averages: bool,
}

fn parse_settings(raw: &str) -> Result<Settings, Value> {
    if !raw.trim_start().starts_with('{') {
        return Err(invalid("Expected a step response settings object"));
    }
    serde_json::from_str(raw).map_err(|e| invalid(e.to_string()))
}

// Use the same effective-edit checks before Apply as for an independent copy.
pub fn tuning_preview(source: &Document, expected: &str, raw: &str) -> Response {
    litzsim_core::circuit::check_revision(source, expected).map_err(|e| json!(e))?;
    let settings = parse_settings(raw)?;
    let choices = step::candidates(source).map_err(|e| json!(e))?;
    let path = choices
        .loops
        .iter()
        .find(|p| Some(&p.sum) == settings.sum.as_ref())
        .ok_or_else(|| invalid("Select a DC loop (sum)"))?;
    let block = settings
        .block
        .as_deref()
        .ok_or_else(|| invalid("Select a compensator"))?;
    let edit = step::Comparison {
        block,
        definition: settings.definition.as_deref(),
        ops: &settings.ops,
    };
    let draft = step::draft(source, path, edit).map_err(|e| json!(e))?;
    let updated = step::candidates(&draft).map_err(|e| json!(e))?;
    let candidate = updated
        .loops
        .iter()
        .find(|p| p.sum == path.sum)
        .and_then(|p| p.compensators.iter().find(|c| c.id == block))
        .ok_or_else(|| invalid("Compensator unavailable after edit"))?;
    Ok(
        json!({"ok":true, "revision":expected, "draftRevision":draft.revision(),
        "draftTargets":candidate.targets,"ops":settings.ops,"in":settings.definition,"blockId":block}),
    )
}

pub(super) fn plan(source: &Document, expected: &str, raw: &str) -> Result<Plan, Value> {
    litzsim_core::circuit::check_revision(source, expected).map_err(|e| json!(e))?;
    let settings = parse_settings(raw)?;
    let analysis = step::Analysis::new(source).map_err(|e| json!(e))?;
    plan_for(&analysis, expected, settings)
}

pub(super) fn map_step(analysis: &step::Analysis<'_>, raw: &str) -> Result<Plan, Value> {
    plan_for(
        analysis,
        &analysis.source().revision(),
        parse_settings(raw)?,
    )
}

fn plan_for(
    analysis: &step::Analysis<'_>,
    expected: &str,
    settings: Settings,
) -> Result<Plan, Value> {
    let source = analysis.source();
    let choices = analysis.choices();
    let sum = settings.sum.as_ref().or(choices.default_sum.as_ref());
    let selection_error =
        |msg| json!({"code":"invalidRequest","message":msg,"excluded":choices.excluded});
    let path = choices
        .loops
        .iter()
        .find(|p| Some(&p.sum) == sum)
        .ok_or_else(|| selection_error("Select a DC loop (sum)"))?;
    let select = settings.stimulus;
    let s = if select.id.is_none() && select.kind.is_none() {
        path.default_stimulus()
    } else {
        let mut matches = path.stimuli.iter().filter(|s| {
            select.kind.as_deref().is_none_or(|k| k == kind(s))
                && select.id.as_ref().is_none_or(|id| id == &s.id)
        });
        matches.next().filter(|_| matches.next().is_none())
    }
    .ok_or_else(|| selection_error("Select a unique stimulus"))?;
    let request = step::Request {
        sum: &path.sum,
        kind: s.kind,
        id: &s.id,
        before: select.before,
        after: select
            .after
            .or(s.after)
            .ok_or_else(|| invalid("Specify stimulus.after"))?,
        channel: settings
            .channel
            .as_deref()
            .or(path.default_channel.as_deref())
            .ok_or_else(|| invalid("Select a channel"))?,
        start_s: settings.start_s.unwrap_or(choices.start_s),
        duration_s: settings.duration_s.unwrap_or(choices.duration_s),
        tolerance: settings.tolerance.unwrap_or(choices.tolerance),
    };
    let compare = !settings.ops.is_empty();
    let block = if compare {
        settings
            .block
            .as_deref()
            .or_else(|| default_block(path))
            .ok_or_else(|| invalid("Select a compensator (blockId)"))?
    } else {
        ""
    };
    let edit = compare.then_some(step::Comparison {
        block,
        definition: settings.definition.as_deref(),
        ops: &settings.ops,
    });
    let row =
        |id| json!({"caseId":id,"status":"notRun","runId":null,"runDirectory":null,"warnings":[]});
    let mut rows = vec![row("before")];
    if compare {
        rows.push(row("after"));
    }
    // Never apply an invalid draft. A rejected edit must not hide a valid baseline.
    let prepared = match analysis.prepare(&request, edit) {
        Ok(p) => p,
        Err(e) if compare => {
            let original = analysis.prepare(&request, None).map_err(|e| json!(e))?;
            rows[1]["status"] = json!("failed");
            rows[1]["stage"] = json!("candidate");
            rows[1]["error"] = json!(e);
            original
        }
        Err(e) => return Err(json!(e)),
    };
    let w = prepared.window;
    let mut change = stimulus(s);
    change["before"] = json!(request.before.unwrap_or(s.before));
    change["after"] = json!(request.after);
    let mut table = json!({
        "baseRevision":expected, "simulationRevision":source.simulation_revision(),
        "sum":path.sum,"stimulus":change,"channel":prepared.channel,"unit":prepared.unit,
        "targetBefore":w.before,"target":w.after,"band":w.band,"tolerance":request.tolerance,
        "start_s":w.step_s,"end_s":w.end_s,"period_s":w.period_s,
        "rows":rows,"applyOps":[]
    });
    if prepared.comparison.is_some() {
        table["applyOps"] = json!(settings.ops);
        table["blockId"] = json!(block);
        table["in"] = json!(settings.definition);
    }
    Ok(Plan {
        table,
        prepared,
        averages: settings.averages,
    })
}

pub fn execute(
    file: &Path,
    source: &Document,
    expected: &str,
    raw: &str,
    preview_only: bool,
) -> Response {
    if preview_only {
        litzsim_core::circuit::check_revision(source, expected).map_err(|e| json!(e))?;
        return preview(source);
    }
    let plan = plan(source, expected, raw)?;
    let table = run(plan, RunGroup::acquire(file)?, &Progress::default(), None)?;
    print_table(&table);
    Ok(table)
}

// One completed baseline per file for this serve connection. The prepared
// simulation revision covers the actual step, initial state and integration
// settings. Draft edits and presentation options never enter the key.
#[derive(Clone, Default)]
pub struct Cache(Arc<Mutex<HashMap<PathBuf, Baseline>>>);

struct Baseline {
    key: Value,
    row: Value,
}

pub(super) fn run(
    plan: Plan,
    group: RunGroup,
    progress: &Progress,
    cache: Option<Cache>,
) -> Response {
    let Plan {
        mut table,
        prepared,
        averages,
    } = plan;
    let mut rows = std::mem::take(table["rows"].as_array_mut().unwrap());
    let build = build_info()?;
    let key = json!({
        "simulationRevision":table["simulationRevision"],"snapshot":prepared.original.simulation_revision(),
        "build":build,"sum":table["sum"],"stimulus":table["stimulus"],"channel":prepared.channel,
        "targetBefore":table["targetBefore"],"target":table["target"],"band":table["band"],
        "start_s":table["start_s"],"end_s":table["end_s"],"period_s":table["period_s"],
        "tolerance":table["tolerance"]
    });
    if rows.len() == 2
        && let Some(cache) = &cache
        && let Some(saved) = cache
            .0
            .lock()
            .unwrap()
            .get(&group.root)
            .filter(|saved| saved.key == key)
    {
        rows[0] = saved.row.clone();
        rows[0]["reused"] = json!(true);
    }
    parallel_rows(
        progress,
        &mut rows,
        default_jobs(),
        |index, row| {
            if row["status"] != "notRun" || progress.stopping() {
                return Ok(None);
            }
            let doc = if index == 0 {
                &prepared.original
            } else {
                prepared.comparison.as_ref().unwrap()
            };
            row["stage"] = json!("admission");
            let flat = runs::validated_run(doc)?;
            let mut record = key.clone();
            record["caseId"] = row["caseId"].clone();
            record["baseRevision"] = table["baseRevision"].clone();
            record["unit"] = table["unit"].clone();
            record["snapshot"] = json!(doc.simulation_revision());
            record["operations"] = if index == 0 {
                json!([])
            } else {
                table["applyOps"].clone()
            };
            if index == 1 {
                record["in"] = table["in"].clone();
                record["blockId"] = table["blockId"].clone();
            }
            let Some((path, id)) =
                admit_record(&group, index, progress, doc, flat.numeric(), record, None)?
            else {
                return Ok(None);
            };
            row["runId"] = json!(id);
            row["runDirectory"] = json!(path);
            Ok(Some(path))
        },
        |index, row, admitted: Result<_, Value>| {
            let result = admitted.and_then(|path| {
                if let Some(path) = path {
                    solve(
                        &path,
                        row,
                        &prepared.channel,
                        prepared.window,
                        averages || (index == 0 && cache.is_some()),
                        progress.budget.is_some(),
                    )?;
                    if index == 0
                        && row["status"] == "completed"
                        && let Some(cache) = &cache
                    {
                        cache.0.lock().unwrap().insert(
                            group.root.clone(),
                            Baseline {
                                key: key.clone(),
                                row: row.clone(),
                            },
                        );
                    }
                }
                Ok(())
            });
            if let Err(e) = result {
                row["status"] = json!("failed");
                row["error"] = e;
            }
            if row["status"] != "failed" {
                row.as_object_mut().unwrap().remove("stage");
            }
            if !averages {
                row.as_object_mut().unwrap().remove("averages");
                row.as_object_mut().unwrap().remove("preAverages");
            }
            progress.finished(index, Some(row), Some(&group));
        },
    );
    let ok = rows.iter().all(|r| r["status"] == "completed");
    table["ok"] = json!(ok);
    table["comparisonReady"] =
        json!(ok && rows.len() == 2 && rows.iter().all(|r| r["preStepInBand"] == true));
    table["state"] = json!(if ok {
        "completed"
    } else if rows
        .iter()
        .any(|r| r["status"] == "canceled" || r["status"] == "notRun")
    {
        "canceled"
    } else {
        "failed"
    });
    table["rows"] = Value::Array(rows);
    runs::sweeps::refresh_directories(&group.root, &mut table);
    Ok(table)
}

// Diagnostic only. A sampled controller may track its command perfectly
// while the mean stays on one side of the band over the whole window.
fn steady_offset(means: &[f64], target: f64, band: f64) -> bool {
    let low = means.iter().copied().fold(f64::INFINITY, f64::min);
    let high = means.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (low > target + band || high < target - band) && high - low <= band * 0.1
}

fn solve(
    path: &Path,
    row: &mut Value,
    channel: &str,
    w: StepWindow,
    averages: bool,
    background: bool,
) -> Result<(), Value> {
    row["stage"] = json!("simulation");
    let (status, control) = runs::publish_run(
        path,
        runs::supervise_solver(path, &Default::default(), background),
    )?;
    drop(control);
    measure(path, row, status, channel, w, averages, None)
}

pub(super) fn measure(
    path: &Path,
    row: &mut Value,
    status: runs::Status,
    channel: &str,
    w: StepWindow,
    averages: bool,
    sampler: Option<&(String, waves::StepSample)>,
) -> Result<(), Value> {
    row["solverWarnings"] = json!(status.warnings);
    // Stopping also finalizes the wave file. Only publication decides completion.
    if status.state == State::Canceled {
        row["status"] = json!("canceled");
        return Ok(());
    }
    if status.state != State::Completed {
        return Err(status
            .error
            .unwrap_or_else(|| error("runNotCompleted", "Simulation did not complete")));
    }
    row["stage"] = json!("measurement");
    let file = path.join(runs::RESULT);
    let measured = |response| match response {
        StepResponse::Measured(m) => Ok(m),
        StepResponse::IncompleteRecord => Err(error(
            "incompleteRecord",
            "파형이 관찰 끝까지 기록되지 않았습니다. 다시 실행하세요.",
        )),
        StepResponse::InsufficientWindow => Err(error(
            "insufficientWindow",
            "계단 전 20주기와 이후 한 주기 이상이 필요합니다. 시작을 늦추거나 관찰을 늘리세요.",
        )),
    };
    let mean = measured(waves::step_response(&file, channel, w).map_err(io_error)?)?;
    let Some((id, scale)) = sampler else {
        fill(row, w, &mean, averages, true);
        return Ok(());
    };
    let sample = measured(waves::sampled_step_response(&file, id, w, *scale).map_err(io_error)?)?;
    let mut means = json!({"warnings":[]});
    fill(&mut means, w, &mean, false, true);
    row["preAverages"] = json!(mean.pre_step_averages);
    row["averages"] = json!(mean.averages);
    row["meanMetrics"] = means;
    row["preSamples"] = json!(sample.pre_step_averages);
    row["samples"] = json!(sample.averages);
    fill(row, w, &sample, false, false);
    for key in ["rawRange", "ripplePp", "rippleExceedsBand"] {
        row[key] = row["meanMetrics"][key].clone();
    }
    for note in row["meanMetrics"]["warnings"].as_array().unwrap().clone() {
        if note["code"] == "rippleExceedsBand" {
            row["warnings"].as_array_mut().unwrap().push(note);
        }
    }
    if !mean.pre_step_in_band && sample.pre_step_in_band
        || mean.settled_s.is_none() && sample.settled_s.is_some()
    {
        row["warnings"].as_array_mut().unwrap().push(error(
            "meanOutsideBand",
            "표본과 주기 평균의 판정이 다릅니다. 실제 평균과 리플을 확인하세요.",
        ));
    }
    Ok(())
}

fn fill(row: &mut Value, w: StepWindow, m: &waves::StepMetrics, averages: bool, is_mean: bool) {
    let warnings = row["warnings"].as_array_mut().unwrap();
    let n = waves::STARTUP_CYCLES as usize;
    let startup = &m.pre_step_averages[m.pre_step_averages.len() - n..];
    let initial_offset = is_mean && steady_offset(startup, w.before, w.band);
    let final_offset = is_mean
        && m.averages.len() >= n
        && steady_offset(&m.averages[m.averages.len() - n..], w.after, w.band);
    for (condition, code, message) in [
        (
            initial_offset,
            "initialMeanOffset",
            "계단 직전 주기 평균이 일정하지만 목표와 다릅니다. 비교를 보류하고 입력 전압과 출력 제한에서 지령에 도달할 수 있는지, PWM 표본 시점의 값으로 제어하는지 확인하세요.",
        ),
        (
            !m.pre_step_in_band && !initial_offset,
            "startupIncomplete",
            "기동 미완료 가능성이 있습니다. 비교를 보류하고 시작을 늦춰 다시 실행하세요.",
        ),
        (
            final_offset,
            "finalMeanOffset",
            "마지막 20주기 평균이 일정하지만 목표와 달라 미정착입니다. 입력 전압과 출력 제한에서 지령에 도달할 수 있는지, PWM 표본 시점의 값으로 제어하는지 확인하세요.",
        ),
        (
            m.settled_s.is_none() && !final_offset,
            "notSettled",
            "관찰 시간 내 미정착입니다. 관찰 시간을 늘리세요.",
        ),
        (
            m.ripple_exceeds_band,
            "rippleExceedsBand",
            "마지막 주기의 원파형 리플이 허용대 폭보다 큽니다. 원파형 범위를 확인하세요.",
        ),
        (
            m.peak_at_end,
            "peakAtEnd",
            "피크가 관찰 끝에 있습니다. 관찰 시간을 늘리세요.",
        ),
    ] {
        if condition {
            warnings.push(error(code, message));
        }
    }
    let metrics = json!({
        "status":"completed","preStepInBand":m.pre_step_in_band,
        "under":m.undershoot,"over":m.overshoot,"underRatio":m.undershoot_ratio,"overRatio":m.overshoot_ratio,
        "peak":m.peak,"peak_s":m.peak_s,"peakAtEnd":m.peak_at_end,"settled_s":m.settled_s,
        "leftBandAgain":m.left_band_again,"rawRange":m.raw_range,"ripplePp":m.ripple_pp,
        "rippleExceedsBand":m.ripple_exceeds_band
    });
    if let Value::Object(fields) = metrics {
        row.as_object_mut().unwrap().extend(fields);
    }
    if averages {
        row["preAverages"] = json!(m.pre_step_averages);
        row["averages"] = json!(m.averages);
    }
}

#[test]
fn display_history_does_not_change_offset_warnings() {
    let w = StepWindow {
        step_s: 30.,
        end_s: 250.,
        period_s: 1.,
        before: 0.,
        after: 2.,
        band: 0.1,
    };
    let mut m = waves::StepMetrics {
        pre_step_in_band: false,
        pre_step_averages: vec![1.; 20],
        averages: vec![2.; 200],
        undershoot: 0.,
        overshoot: 1.,
        undershoot_ratio: Some(0.),
        overshoot_ratio: Some(0.5),
        peak: 3.,
        peak_s: 200.5,
        peak_at_end: false,
        settled_s: None,
        left_band_again: true,
        raw_range: [3., 3.],
        ripple_pp: 0.,
        ripple_exceeds_band: false,
    };
    m.averages.extend([3.; 20]);
    let row = |metrics: &waves::StepMetrics| {
        let mut row = json!({"warnings":[]});
        fill(&mut row, w, metrics, false, true);
        row
    };
    let reference = row(&m);
    assert_eq!(reference["warnings"][0]["code"], "initialMeanOffset");
    assert_eq!(reference["warnings"][1]["code"], "finalMeanOffset");
    m.pre_step_averages.splice(..0, [0.; 5]);
    assert_eq!(row(&m), reference);
}

pub(super) fn status(mut table: Value, done: bool, stopping: bool) -> Value {
    table["completed"] = json!(
        table["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["status"] == "completed")
            .count()
    );
    if !done {
        table["state"] = json!(if stopping { "stopping" } else { "running" });
        let start = table["start_s"].as_f64().unwrap();
        for row in table["rows"].as_array_mut().unwrap() {
            if let Some(t) = row["simulatedTime"].as_f64() {
                row["stage"] = json!(if t < start { "warmup" } else { "observation" });
            }
        }
    }
    table["done"] = json!(done);
    table["stepOk"] = table["ok"].take();
    table["ok"] = json!(true);
    table
}

fn print_table(table: &Value) {
    let rows = table["rows"].as_array().unwrap();
    let unit = table["unit"].as_str().unwrap();
    eprintln!(
        "target {} ± {} {unit}  step {} s",
        table["target"], table["band"], table["start_s"]
    );
    for key in [
        "caseId",
        "status",
        "under",
        "over",
        "peak",
        "peak_s",
        "settled_s",
        "ripplePp",
    ] {
        let cells: Vec<_> = rows
            .iter()
            .map(|r| match &r[key] {
                Value::String(s) => s.clone(),
                Value::Number(n) => format!("{:.7}", n.as_f64().unwrap()),
                _ => "-".into(),
            })
            .collect();
        eprintln!("{key:12} {}", cells.join(" → "));
    }
    for row in rows {
        for note in row["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .chain(row.get("error"))
        {
            eprintln!(
                "{}  {}",
                row["caseId"].as_str().unwrap(),
                note["message"].as_str().unwrap_or("")
            );
        }
    }
}
