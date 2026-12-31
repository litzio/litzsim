//! One circuit lease spans operating point, baseline, sweep and parallel steps.
use super::{Progress, RunGroup, ac, admit_record, build_info, default_jobs, parallel_rows, step};
use crate::runs::{self, Response, error, sweeps};
use litzsim_core::{
    circuit::{
        Document,
        ac_sweep::{
            self,
            tuning::{Analysis, Goal},
        },
        step::{Analysis as StepAnalysis, tuning_copy},
    },
    solver, waves,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{path::Path, time::Instant};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    #[serde(rename = "frequencies_Hz")]
    frequencies: Vec<f64>,
    #[serde(rename = "phaseMargins_deg")]
    margins: Vec<f64>,
    #[serde(rename = "sweepId")]
    sweep_id: Option<String>,
    sweep: Map<String, Value>,
    step: Map<String, Value>,
    jobs: Option<usize>,
}

pub(super) struct Plan {
    block: String,
    settings: Settings,
    saved: Option<Value>,
    setup: Option<Setup>,
}

struct Setup {
    copies: tuning_copy::Prepared,
    sampler: Option<(String, waves::StepSample)>,
    request: Value,
    baseline: step::Plan,
    sweep: Option<ac::Plan>,
}

fn invalid(message: &str) -> Value {
    error("invalidRequest", message)
}

pub(super) fn plan(
    file: &Path,
    source: &Document,
    expected: &str,
    block: &str,
    raw: &str,
) -> Result<Plan, Value> {
    litzsim_core::circuit::check_revision(source, expected).map_err(|e| json!(e))?;
    if !raw.trim_start().starts_with('{') {
        return Err(invalid("Expected map settings object"));
    }
    let settings: Settings = serde_json::from_str(raw).map_err(|e| invalid(&e.to_string()))?;
    let count = |n| if n == 0 { 3 } else { n };
    if settings.jobs == Some(0)
        || settings.frequencies.iter().any(|&f| f <= 0.)
        || count(settings.frequencies.len()) * count(settings.margins.len()) > 100
    {
        return Err(invalid(
            "Expected positive frequencies and jobs, at most 100 cells",
        ));
    }
    if settings.step.keys().any(|k| {
        !matches!(
            k.as_str(),
            "stimulus" | "channel" | "start_s" | "duration_s" | "tolerance"
        )
    }) || settings
        .sweep
        .keys()
        .any(|k| !matches!(k.as_str(), "from_Hz" | "to_Hz" | "points" | "peak"))
    {
        return Err(invalid("Unknown map step or sweep option"));
    }
    let saved = if let Some(id) = &settings.sweep_id {
        if !settings.sweep.is_empty() {
            return Err(invalid("Choose sweep or sweepId"));
        }
        let saved = sweeps::map_sweep(file, id)?;
        if saved["mapRevision"] != expected {
            return Err(
                json!({"code":"revisionConflict","expected":saved["mapRevision"],"actual":expected,"message":"원본이 바뀌었습니다. 다시 측정하세요."}),
            );
        }
        if saved["mapBlockId"] != block
            || saved["sweepId"] != *id
            || !matches!(saved["state"].as_str(), Some("completed" | "failed"))
        {
            return Err(invalid("Select a finished map sweep for this PI"));
        }
        Some(saved)
    } else {
        None
    };
    // Reject structural, step and sweep errors before the lease, even in serve.
    // Only an inner loop needs a measured replacement for its DC command.
    let copies = tuning_copy::preview(source, block).map_err(|e| json!(e))?;
    let inner = copies.selection.role == tuning_copy::Role::Inner;
    let prepared = setup(copies, &settings, saved.as_ref())?;
    let setup = (!inner).then_some(prepared);
    Ok(Plan {
        block: block.into(),
        settings,
        saved,
        setup,
    })
}

pub fn execute(file: &Path, source: Document, expected: &str, block: &str, raw: &str) -> Response {
    let plan = plan(file, &source, expected, block, raw)?;
    run(
        source,
        plan,
        RunGroup::acquire(file)?,
        &Progress::reporting(),
    )
}

struct Experiment<'a> {
    group: &'a RunGroup,
    progress: &'a Progress,
    sampler: Option<(String, waves::StepSample)>,
    record: Value,
    channel: String,
    window: waves::StepWindow,
}

impl Experiment<'_> {
    fn simulate(&self, rows: &mut [Value], docs: &[Option<Document>], jobs: usize) {
        let mut channels = vec![self.channel.clone()];
        if let Some((id, _)) = &self.sampler {
            channels.push(id.clone());
        }
        parallel_rows(
            self.progress,
            rows,
            jobs,
            |index, row| {
                let Some(doc) = &docs[index] else {
                    return Ok(None);
                };
                if self.progress.stopping() {
                    return Ok(None);
                }
                let flat = runs::validated_run(doc)?;
                let mut record = self.record.clone();
                record["snapshot"] = json!(doc.simulation_revision());
                record["operations"] = row["applyOps"].clone();
                record["caseId"] = row["caseId"].clone();
                record["in"] = row["in"].clone();
                record["goal"] = row["goal"].clone();
                let Some((path, _)) = admit_record(
                    self.group,
                    index,
                    self.progress,
                    doc,
                    flat.numeric(),
                    record,
                    None,
                )?
                else {
                    return Ok(None);
                };
                Ok(Some((path, doc)))
            },
            |index, row, admitted: Result<_, Value>| {
                let result = admitted.and_then(|admitted| {
                    let Some((path, doc)) = admitted else {
                        return Ok(());
                    };
                    #[cfg(test)]
                    if let Some(observe) = self.progress.on_attempt {
                        observe(self.progress, index, row);
                    }
                    let staged =
                        runs::stage_simulation(&path, &Default::default(), |observe, limits, _| {
                            waves::record_only(&channels, || {
                                solver::simulate_with_limits(doc, &[], None, limits, observe)
                            })
                        });
                    let (status, control) =
                        runs::publish_result(
                            &path,
                            |stopping| if stopping { Ok(()) } else { staged },
                        )?;
                    drop(control);
                    step::measure(
                        &path,
                        row,
                        status,
                        &self.channel,
                        self.window,
                        true,
                        self.sampler.as_ref(),
                    )
                });
                if let Err(e) = result {
                    row["status"] = json!("failed");
                    row["error"] = e;
                }
                row.as_object_mut().unwrap().remove("stage");
                if row["caseId"] != "before" {
                    row["comparisonReady"] =
                        json!(row["status"] == "completed" && row["preStepInBand"] == true);
                }
                self.progress.finished(index, Some(row), Some(self.group));
            },
        );
    }
}

fn cell(
    block: &str,
    analysis: &Analysis<'_>,
    steps: &StepAnalysis<'_>,
    (points, sweep): (&[Option<ac_sweep::Point>], &Value),
    goal: Goal,
    step_request: &Value,
    row: &mut Value,
) -> Result<Document, Value> {
    let preview = analysis.preview_sweep_goal(block, points, goal, Some(sweep))?;
    for key in [
        "summary",
        "goalCrossing",
        "in",
        "gainCrossings",
        "phaseCrossings",
        "phaseMarginRange_deg",
    ] {
        row[key] = preview[key].clone();
    }
    row["applyOps"] = preview["ops"].clone();
    row["kp"] = preview["ops"][0]["value"].clone();
    row["ki"] = preview["ops"][1]["value"].clone();
    for (i, warning) in preview["warnings"].as_array().unwrap().iter().enumerate() {
        row["warnings"]
            .as_array_mut()
            .unwrap()
            .push(json!({"code":warning,"message":preview["warningMessages"][i]}));
    }
    let mut request = step_request.clone();
    request["compareOps"] = preview["ops"].clone();
    request["in"] = preview["in"].clone();
    request["blockId"] = json!(block);
    let plan = step::map_step(steps, &request.to_string())?;
    plan.prepared
        .comparison
        .ok_or_else(|| plan.table["rows"][1]["error"].clone())
}

fn finish(mut table: Value, state: &str, group: &RunGroup) -> Response {
    table["ok"] = json!(state == "completed");
    table["state"] = json!(state);
    table["stage"] = json!("done");
    sweeps::refresh_directories(&group.root, &mut table);
    Ok(table)
}

fn setup(
    mut copies: tuning_copy::Prepared,
    settings: &Settings,
    saved: Option<&Value>,
) -> Result<Setup, Value> {
    let placeholder =
        copies.selection.role == tuning_copy::Role::Inner && copies.operating_point.is_none();
    let sweep = if let Some(saved) = saved {
        if (!placeholder && saved["simulationRevision"] != copies.sweep.simulation_revision())
            || saved["settings"]["blockId"] != copies.selection.injection
        {
            return Err(error(
                "circuitChanged",
                "측정 사본이 달라졌습니다. 다시 측정하세요.",
            ));
        }
        if !saved["rows"].is_array() {
            return Err(invalid("Missing sweep rows"));
        }
        None
    } else {
        let mut options = Value::Object(settings.sweep.clone());
        options["blockId"] = json!(copies.selection.injection);
        options["jobs"] = json!(settings.jobs.unwrap_or_else(default_jobs));
        let reference = copies.reference_hz;
        if options.get("from_Hz").is_none() {
            options["from_Hz"] = json!((reference / 500.).max(100.).min(reference / 20.));
        }
        let plan = ac::working_plan(
            &copies.sweep,
            &copies.sweep.revision(),
            &options.to_string(),
        )?;
        if settings.frequencies.is_empty()
            && plan.table["settings"]["from_Hz"].as_f64().unwrap() > reference / 10.
        {
            return Err(invalid("Sweep outside the available map frequency range"));
        }
        Some(plan)
    };
    let mut request = Value::Object(settings.step.clone());
    request["sum"] = json!(copies.control.sum);
    if request.get("channel").is_none() {
        request["channel"] = json!(
            copies
                .control
                .default_channel
                .clone()
                .unwrap_or_else(|| format!("{}_out", copies.selection.sensor))
        );
    }
    let sampler = copies
        .record_sampler(
            request["channel"]
                .as_str()
                .ok_or_else(|| invalid("Expected channel name"))?,
        )
        .map_err(|e| json!(e))?;
    let make =
        |request: &Value| step::plan(&copies.step, &copies.step.revision(), &request.to_string());
    let baseline = match make(&request) {
        // The placeholder level can equal an explicit target. Check all
        // other settings now, then check the true change after measurement.
        Err(e) if placeholder && e["reason"] == "sameLevels" => {
            let mut trial = request.clone();
            if let Some(stimulus) = trial["stimulus"].as_object_mut() {
                stimulus.remove("after");
            }
            make(&trial)?
        }
        result => result?,
    };
    let w = baseline.prepared.window;
    if w.step_s < 20. * w.period_s {
        return Err(invalid("Expected at least 20 PWM cycles before the step"));
    }
    if let Some((_, sample)) = &sampler
        && let Some((first, _)) = sample.schedule
        && first >= w.step_s - 19. * w.period_s
    {
        return Err(invalid(
            "Allow 20 PWM cycles of feedback after the first PI tick",
        ));
    }
    Ok(Setup {
        copies,
        sampler,
        request,
        baseline,
        sweep,
    })
}

pub(super) fn run(source: Document, plan: Plan, group: RunGroup, progress: &Progress) -> Response {
    let Plan {
        block,
        settings,
        saved,
        setup: ready,
    } = plan;
    let jobs = settings.jobs.unwrap_or_else(default_jobs);
    let revision = source.revision();
    let Setup {
        copies,
        sampler,
        request,
        baseline,
        sweep,
    } = match ready {
        Some(prepared) => prepared,
        None => {
            // Only the inner loop measures an operating point. Release its
            // place before starting the baseline, sweep or cell workers.
            let _slot = progress.slot();
            let canceled = || {
                finish(
                    json!({"baseRevision":revision,"rows":[]}),
                    "canceled",
                    &group,
                )
            };
            if progress.stopping() {
                return canceled();
            }
            match tuning_copy::prepare(&source, &block, || progress.stopping()) {
                Ok(copies) => setup(copies, &settings, saved.as_ref())?,
                Err(_) if progress.stopping() => return canceled(),
                Err(e) => return Err(json!(e)),
            }
        }
    };
    let group = group.temporary()?;
    let mut table = baseline.table;
    table.as_object_mut().unwrap().remove("applyOps");
    table["baseRevision"] = json!(revision);
    table["simulationRevision"] = json!(source.simulation_revision());
    table["blockId"] = json!(block);
    table["selection"] = json!(copies.selection);
    table["operatingPoint"] = json!(copies.operating_point);
    table["basis"] = json!(if sampler.is_some() {
        "sample"
    } else {
        "average"
    });
    table["stage"] = json!("baseline");
    table["rows"][0]["applyOps"] = json!([]);
    progress.begin_stage(&table);
    let mut record = table.clone();
    record.as_object_mut().unwrap().remove("rows");
    record.as_object_mut().unwrap().remove("stage");
    record["build"] = build_info()?;
    let mut experiment = Experiment {
        group: &group,
        progress,
        sampler,
        record,
        channel: baseline.prepared.channel,
        window: baseline.prepared.window,
    };
    // Reuse only the completed baseline of this exact sweep, build and
    // fully resolved stimulus. Never reuse the previous end-of-cycle sampling rule.
    let key = json!({"mapVersion":2,"snapshot":baseline.prepared.original.simulation_revision(),"settings":experiment.record});
    if let Some(cache) = saved
        .as_ref()
        .map(|s| &s["baseline"])
        .filter(|b| b["key"] == key && b["row"]["status"] == "completed")
    {
        table["before"] = cache["row"].clone();
        table["before"]["reused"] = json!(true);
        table["baseline_s"] = json!(0.);
    } else {
        let start = Instant::now();
        experiment.simulate(
            table["rows"].as_array_mut().unwrap(),
            &[Some(baseline.prepared.original)],
            1,
        );
        table["baseline_s"] = json!(start.elapsed().as_secs_f64());
        table["before"] = table["rows"][0].take();
    }
    table["rows"] = json!([]);
    if progress.stopping() || table["before"]["status"] == "canceled" {
        return finish(table, "canceled", &group);
    }
    if table["before"]["status"] != "completed"
        || table["before"]["preStepInBand"] != true
        || table["before"]["settled_s"].is_null()
    {
        table["error"] = error(
            "unsettledBaseline",
            "조정 전 응답이 실패했거나 정착하지 않았습니다. 초기값과 기동·관찰 시간을 확인하세요.",
        );
        return finish(table, "failed", &group);
    }

    let sweep = if let Some(mut plan) = sweep {
        plan.table["baseline"] = json!({"key":key,"row":table["before"]});
        plan.table["mapRevision"] = table["baseRevision"].clone();
        plan.table["mapBlockId"] = json!(copies.selection.block_id);
        sweeps::Journal::reserve(&group, &mut plan.table, |_| false)?;
        progress.begin_stage(&plan.table);
        let start = Instant::now();
        let measured = ac::run_in(plan, &group, progress)?;
        table["sweep_s"] = json!(start.elapsed().as_secs_f64());
        measured
    } else {
        table["sweep_s"] = json!(0.);
        saved.expect("validated saved sweep")
    };
    table["sweepId"] = sweep["sweepId"].clone();
    table["reusedSweep"] = json!(settings.sweep_id.is_some());
    table["sweepSettings"] = sweep["settings"].clone();
    table["measured"] = sweep["summary"].clone();
    let points: Vec<_> = sweep["rows"]
        .as_array()
        .ok_or_else(|| invalid("Missing sweep rows"))?
        .iter()
        .map(ac_sweep::measurement::measured_point)
        .collect();
    table["pointsTotal"] = json!(points.len());
    table["pointsCompleted"] = json!(points.iter().flatten().count());
    table["pointWarnings"] = sweep["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| ac_sweep::measurement::measured_point(r).is_none_or(|p| p.warned))
        .map(|r| {
            json!({"frequency_Hz":r["frequency_Hz"],"warnings":r["warnings"],
                 "reasons":r["reasons"],"solverWarnings":r["solverWarnings"],"error":r["error"]})
        })
        .collect();
    if progress.stopping() || sweep["state"] == "canceled" {
        return finish(table, "canceled", &group);
    }
    if sweep["state"] == "blocked" {
        table["error"] =
            json!({"code":"sweepBlocked","reasons":sweep["reasons"],"limits":sweep["limits"]});
        return finish(table, "failed", &group);
    }
    if let Some(err) = sweep.get("error").filter(|e| !e.is_null()) {
        table["error"] = err.clone();
        return finish(table, "failed", &group);
    }
    let start = Instant::now();
    let analysis =
        Analysis::new(&copies.sweep, &copies.selection.injection).map_err(|e| json!(e))?;
    let checks: Vec<_> = ac_sweep::measurement::confirmed(&sweep)
        .filter_map(ac_sweep::measurement::measured_point)
        .collect();
    let points = ac_sweep::measurement::augmented(&points, &checks);
    let (frequencies, margins) =
        match analysis.grid(&block, &points, settings.frequencies, settings.margins) {
            Ok(grid) => grid,
            Err(err) => {
                table["error"] = err;
                return finish(table, "failed", &group);
            }
        };
    table["frequencies_Hz"] = json!(frequencies);
    table["phaseMargins_deg"] = json!(margins);
    table["stage"] = json!("cells");
    experiment.record["sweepId"] = table["sweepId"].clone();
    let steps = StepAnalysis::new(&copies.step).map_err(|e| json!(e))?;
    let mut rows = Vec::new();
    let mut docs = Vec::new();
    for &margin in &margins {
        for &hz in &frequencies {
            let goal = Goal {
                hz,
                margin: Some(margin),
            };
            let mut row = json!({"caseId":format!("cell-{}",rows.len()+1),"status":"notRun","goal":goal,"warnings":[],"runId":null,"runDirectory":null});
            let doc = if progress.stopping() {
                None
            } else {
                match cell(
                    &block,
                    &analysis,
                    &steps,
                    (&points, &sweep),
                    goal,
                    &request,
                    &mut row,
                ) {
                    Ok(d) => Some(d),
                    Err(err) => {
                        row["status"] = json!("unavailable");
                        row["error"] = err;
                        None
                    }
                }
            };
            docs.push(doc);
            rows.push(row);
        }
    }
    table["rows"] = json!(rows);
    progress.begin_stage(&table);
    experiment.simulate(&mut rows, &docs, jobs);
    table["cells_s"] = json!(start.elapsed().as_secs_f64());
    let state = if rows
        .iter()
        .any(|r| r["status"] == "notRun" || r["status"] == "canceled")
    {
        "canceled"
    } else if rows.iter().any(|r| r["status"] == "failed")
        || !rows.iter().any(|r| r["status"] == "completed")
    {
        "failed"
    } else {
        "completed"
    };
    table["rows"] = Value::Array(rows);
    finish(table, state, &group)
}

pub(super) fn status(mut table: Value, done: bool, stopping: bool) -> Value {
    if table.get("mapRevision").is_some() {
        let points = table["rows"].as_array().unwrap();
        let completed = points.iter().filter(|r| r["status"] == "completed").count();
        table = json!({"baseRevision":table["mapRevision"],"stage":"sweep","sweepId":table["sweepId"],
            "pointsCompleted":completed,"pointsTotal":table["event"]["totalPoints"],"rows":[]});
    }
    if !done {
        table["state"] = json!(if stopping { "stopping" } else { "running" });
    }
    let rows = table["rows"].as_array().unwrap();
    let count = |status| rows.iter().filter(|r| r["status"] == status).count();
    let counts = if table["stage"] == "baseline" {
        json!({"total":0,"completed":0})
    } else {
        json!({"total":rows.len(),"completed":count("completed"),"failed":count("failed"),"unavailable":count("unavailable")})
    };
    table["cells"] = counts;
    table["done"] = json!(done);
    table["mapOk"] = table["ok"].take();
    table["ok"] = json!(true);
    table
}

#[test]
fn tuning_map_stops_between_cells_without_losing_the_first_measurement() {
    if !runs::save_test::run_in_isolated_process() {
        return;
    }
    let file = std::env::temp_dir().join("buck.litzsim");
    let bytes = include_bytes!("../../../../../examples/buck-ac-sweep.litzsim");
    std::fs::write(&file, bytes).unwrap();
    let doc = Document::from_bytes(bytes).unwrap();
    let raw = json!({"jobs":1,"frequencies_Hz":[100],"phaseMargins_deg":[94,95,96],"sweep":{"to_Hz":100}});
    let plan = plan(&file, &doc, &doc.revision(), "PI", &raw.to_string()).unwrap();
    let mut progress = Progress::reporting();
    progress.on_attempt = Some(|p, _, row| {
        if row["caseId"] == "cell-2" {
            let snapshot = status(p.sweep_snapshot().unwrap(), false, false);
            assert_eq!(snapshot["pointsCompleted"], 1);
            assert_eq!(snapshot["cells"]["completed"], 1);
            assert_eq!(snapshot["rows"][1]["status"], "running");
            p.stop().unwrap();
        }
    });
    let table = run(doc, plan, RunGroup::acquire(&file).unwrap(), &progress).unwrap();
    assert_eq!(table["state"], "canceled");
    assert_eq!(table["rows"][0]["status"], "completed");
    assert!(table["rows"][0]["samples"].is_array());
    assert_eq!(table["rows"][1]["status"], "canceled");
    assert_eq!(table["rows"][2]["status"], "notRun");
    assert!(table["rows"][2]["runId"].is_null());
}
