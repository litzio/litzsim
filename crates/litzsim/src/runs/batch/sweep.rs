use super::{Progress, RunGroup, admit_record, default_jobs, error, parallel_rows};
use crate::runs::{self, Response, State, io_error, measure_waveform, sweeps::Journal};
use litzsim_core::{
    circuit::{
        self, Document,
        ac_sweep::{self, Limit},
    },
    solver::{self, AcInjection},
    waves::{FrequencyRatio, Recording, WaveIndex},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, ffi::OsString, path::Path};

const AUTO_FRACTION: f64 = 0.02;
const RETRY_CYCLES: [usize; 3] = [9, 27, 81];
const RETRY_DB: f64 = 0.2;
const RETRY_DEG: f64 = 2.;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    block_id: Option<String>,
    mode: Option<String>,
    input: Option<String>,
    output: Option<String>,
    #[serde(rename = "from_Hz")]
    from: Option<f64>,
    #[serde(rename = "to_Hz")]
    to: Option<f64>,
    per_decade: Option<usize>,
    peak: Option<f64>,
    #[serde(rename = "warmup_s")]
    warm: Option<f64>,
    #[serde(rename = "minSettle_s")]
    wait: Option<f64>,
    settle_cycles: Option<usize>,
    cycles: Option<usize>,
    jobs: Option<usize>,
}

fn invalid(msg: impl Into<String>) -> Value {
    error("invalidRequest", msg)
}

fn parse(raw: &str) -> Result<Settings, Value> {
    serde_json::from_str(raw).map_err(|e| invalid(e.to_string()))
}

pub fn preview(source: &Document, raw: &str) -> Response {
    let mut reply = json!({"ok":true,"revision":source.revision(),
        "candidates":source.configured_injections(),"channels":{},
        "frequencies_Hz":[], "count":0,"aboveRecommendedBand":[],"frequencyOutOfRange":[]});
    let inspect = (|| -> Result<(), Value> {
        let settings = parse(raw)?;
        if settings.block_id.is_none() {
            if let Ok(units) = source.recorded_channel_units() {
                reply["channels"] = json!(units);
            }
            return Ok(());
        }
        request_plan(source, settings, None, Some(&mut reply))?;
        Ok(())
    })();
    if let Err(err) = inspect {
        reply["error"] = err;
    }
    Ok(reply)
}

pub fn execute(file: &Path, options: &[OsString]) -> Response {
    let file = file.canonicalize().map_err(io_error)?;
    let source = circuit::open(&file).map_err(|e| json!(e))?;
    let plan = cli_plan(&source.document, options)?.with_rows();
    let group = RunGroup::acquire(&file)?;
    let table = run(plan, group, &Progress::default())?;
    print_summary(&table);
    Ok(table)
}

fn cli_plan(source: &Document, options: &[OsString]) -> Result<Plan, Value> {
    let mut args = BTreeMap::new();
    let mut iter = options.iter();
    while let Some(arg) = iter.next() {
        let key = arg
            .to_str()
            .ok_or_else(|| invalid("Expected UTF-8 option"))?;
        let value = if key == "--loop" {
            ""
        } else {
            iter.next()
                .and_then(|v| v.to_str())
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or_else(|| invalid(format!("Missing value for {key}")))?
        };
        if args.insert(key, value).is_some() {
            return Err(invalid(format!("Duplicate {key}")));
        }
    }
    let id = args
        .remove("--inject")
        .ok_or_else(|| invalid("Specify --inject ID"))?;
    let loop_gain = args.remove("--loop").is_some();
    let input = args.remove("--input").map(String::from);
    let output = args.remove("--output").map(String::from);
    if (loop_gain && (input.is_some() || output.is_some())) || (!loop_gain && output.is_none()) {
        return Err(invalid(
            "Specify --loop or --output CHANNEL [--input CHANNEL]",
        ));
    }
    let reference = solver::injection_reference_hz(source, id).map_err(|e| json!(e))?;
    let mut number = |key: &str| match args.remove(key) {
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.)
            .map(Some)
            .ok_or_else(|| invalid(format!("Expected finite nonnegative {key}"))),
        None => Ok(None),
    };
    let from = number("--from-hz")?;
    let to = number("--to-hz")?;
    let warm = number("--warmup-s")?;
    let wait = number("--min-settle-s")?;
    let peak = number("--peak")?;
    validate_range(from.unwrap_or(100.), to.unwrap_or(reference / 10.), peak)?;
    let mut count = |key: &str| match args.remove(key) {
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0 || key == "--settle-cycles")
            .map(Some)
            .ok_or_else(|| invalid(format!("Invalid count for {key}"))),
        None => Ok(None),
    };
    let per_decade = count("--per-decade")?;
    let settle_cycles = count("--settle-cycles")?;
    let cycles = count("--cycles")?;
    let jobs = count("--jobs")?;
    if let Some(key) = args.keys().next() {
        return Err(invalid(format!("Unknown option {key}")));
    }
    let settings = Settings {
        block_id: Some(id.into()),
        mode: Some(if loop_gain { "loop" } else { "transfer" }.into()),
        input,
        output,
        from,
        to,
        warm,
        wait,
        peak,
        per_decade,
        settle_cycles,
        cycles,
        jobs,
    };
    prepare(source, settings, reference, None)
}

pub(super) struct Plan {
    pub table: Value,
    measured_document: Value,
    doc: Document,
    limits: Vec<Limit>,
    id: String,
    channels: [String; 2],
    loop_gain: bool,
    reference: f64,
    frequencies: Vec<f64>,
    warm: f64,
    wait: f64,
    explicit_settle: bool,
    settle: usize,
    cycles: usize,
    jobs: usize,
    peak: Option<f64>,
}

impl Plan {
    // Ordinary AC sweeps keep their per-point error reporting. Maps can
    // reject an invalid grid before starting any step or reserving a journal.
    pub(super) fn validate_map(&self, automatic: bool) -> Result<(), Value> {
        let low = self.frequencies[0];
        let high = *self.frequencies.last().unwrap();
        if high >= self.reference / 2. || (automatic && low > self.reference / 10.) {
            return Err(invalid("Sweep outside the available map frequency range"));
        }
        for hz in [low, high] {
            let start = self.warm + self.wait.max(self.settle as f64 / hz);
            let end = start + self.cycles as f64 / hz;
            if !end.is_finite() || end <= start {
                return Err(invalid("Invalid sweep measurement window"));
            }
            ac_sweep::window(&self.doc, start, end).map_err(|e| json!(e))?;
        }
        Ok(())
    }

    fn with_rows(mut self) -> Self {
        let mut rows = Vec::with_capacity(self.frequencies.len());
        let method = &self.table["settleSelection"]["method"];
        for &hz in &self.frequencies {
            let mut row = json!({
                "frequency_Hz": hz, "gain_dB": null, "phase_deg": null, "status": "notRun",
                "warnings": [], "runId": null, "runDirectory": null,
                "settleMethod":method, "settle_s":null,"retryCount":0
            });
            if hz > self.reference / 10. {
                warn(&mut row, "aboveRecommendedBand");
            }
            rows.push(row);
        }
        self.table["rows"] = Value::Array(rows);
        self
    }
}

fn validate_range(from: f64, to: f64, peak: Option<f64>) -> Result<(), Value> {
    if from <= 0. || from > to || peak == Some(0.) {
        return Err(invalid("Expected 0 < from-hz <= to-hz and positive peak"));
    }
    Ok(())
}

pub(super) fn working_plan(source: &Document, expected: &str, raw: &str) -> Result<Plan, Value> {
    let actual = source.revision();
    if actual != expected {
        return Err(
            json!({"code":"revisionConflict","message":"Circuit revision conflict","expected":expected,"actual":actual}),
        );
    }
    Ok(request_plan(source, parse(raw)?, None, None)?.with_rows())
}

pub(super) fn map_plan(source: &Document, raw: &str, reference: f64) -> Result<Plan, Value> {
    Ok(request_plan(source, parse(raw)?, Some(reference), None)?.with_rows())
}

fn request_plan(
    source: &Document,
    options: Settings,
    reference: Option<f64>,
    mut preview: Option<&mut Value>,
) -> Result<Plan, Value> {
    let id = options
        .block_id
        .as_deref()
        .ok_or_else(|| invalid("Specify blockId"))?;
    let reference = match reference {
        Some(hz) => hz,
        None => solver::injection_reference_hz(source, id).map_err(|e| json!(e))?,
    };
    let mut units = source.recorded_channel_units().map_err(|e| json!(e))?;
    for suffix in ["in", "out"] {
        units.insert(format!("{id}_{suffix}"), "1");
    }
    if let Some(reply) = preview.as_deref_mut() {
        reply["channels"] = json!(units);
        reply["reference_Hz"] = json!(reference);
        reply["defaults"] = json!({
            "from_Hz":100., "to_Hz":reference/10., "validRange":reference/10. >= 100.,
            "warmup_s":source.stop_time_s(), "perDecade":10, "settleCycles":3, "cycles":8, "jobs":default_jobs()
        });
    }
    let plan = prepare(source, options, reference, preview)?;
    // Serve can diagnose these before starting. CLI keeps its row errors.
    if plan.peak.is_none() {
        peak_window(plan.warm, reference)?;
    }
    if let Some(name) = plan.channels.iter().find(|name| !units.contains_key(*name)) {
        return Err(invalid(format!("Unknown channel {name}")));
    }
    Ok(plan)
}

fn prepare(
    source: &Document,
    options: Settings,
    reference: f64,
    preview: Option<&mut Value>,
) -> Result<Plan, Value> {
    let id = options.block_id.unwrap();
    let from = options.from.unwrap_or(100.);
    let to = options.to.unwrap_or(reference / 10.);
    let warm = options.warm.unwrap_or_else(|| source.stop_time_s());
    let explicit_settle = options.wait.is_some();
    let wait = options.wait.unwrap_or(0.);
    let density = options.per_decade.unwrap_or(10);
    let settle = options.settle_cycles.unwrap_or(3);
    let cycles = options.cycles.unwrap_or(8);
    let jobs = options.jobs.unwrap_or_else(default_jobs);
    if from < 0. || to < 0. || warm < 0. || wait < 0. || options.peak.is_some_and(|p| p < 0.) {
        return Err(invalid("Expected nonnegative times, frequencies and peak"));
    }
    validate_range(from, to, options.peak)?;
    if density == 0 || cycles == 0 || jobs == 0 {
        return Err(invalid("Expected positive perDecade, cycles and jobs"));
    }
    let frequencies = grid(from, to, density)?;
    if let Some(reply) = preview {
        reply["count"] = json!(frequencies.len());
        reply["frequencies_Hz"] = json!(frequencies);
        reply["aboveRecommendedBand"] = json!(
            frequencies
                .iter()
                .filter(|&&hz| hz > reference / 10.)
                .collect::<Vec<_>>()
        );
        reply["frequencyOutOfRange"] = json!(
            frequencies
                .iter()
                .filter(|&&hz| hz >= reference / 2.)
                .collect::<Vec<_>>()
        );
    }
    let (loop_gain, channels) = match (
        options.mode.as_deref().unwrap_or("loop"),
        options.input,
        options.output,
    ) {
        ("loop", None, None) => (true, [format!("{id}_out"), format!("{id}_in")]),
        ("transfer", input, Some(output)) => (
            false,
            [input.unwrap_or_else(|| format!("{id}_out")), output],
        ),
        _ => {
            return Err(invalid(
                "Specify loop or transfer with output and optional input",
            ));
        }
    };
    let (doc, limits) = ac_sweep::recording(source, &id, &channels).map_err(|e| json!(e))?;
    let peak = options.peak;
    let method = peak.map(|_| json!({"method":"explicit"}));
    let selection = if explicit_settle {
        json!({"method":"explicit","minSettle_s":wait})
    } else {
        json!({"method":"automatic", "retryCycles":RETRY_CYCLES,
               "gainThreshold_dB":RETRY_DB, "phaseThreshold_deg":RETRY_DEG})
    };
    let settings = json!({
        "settleSelection": selection,
        "blockId": id, "peak": peak, "peakSelection": method, "start_s": warm,
        "mode": if loop_gain {"loop"} else {"transfer"}, "input": channels[0], "output": channels[1],
        "minSettle_s": wait, "settleCycles": settle, "cycles": cycles, "reference_Hz": reference
    });
    let mut table = json!({
        "ok": false, "baseRevision": source.revision(),
        "simulationRevision": source.simulation_revision(),
        "peak": peak, "peakSelection": method, "reference_Hz": reference, "settings": settings, "settleSelection": selection,
    });
    table["settings"]["from_Hz"] = json!(from);
    table["settings"]["to_Hz"] = json!(to);
    table["settings"]["perDecade"] = json!(density);
    table["settings"]["jobs"] = json!(jobs);
    Ok(Plan {
        table,
        measured_document: json!(source),
        doc,
        limits,
        id,
        channels,
        loop_gain,
        reference,
        frequencies,
        warm,
        wait,
        explicit_settle,
        settle,
        cycles,
        jobs,
        peak,
    })
}

pub(super) fn run(plan: Plan, group: RunGroup, progress: &Progress) -> Response {
    run_in(plan, &group, progress)
}

pub(super) fn run_in(plan: Plan, group: &RunGroup, progress: &Progress) -> Response {
    let Plan {
        mut table,
        measured_document,
        doc,
        limits,
        id,
        channels,
        loop_gain,
        reference,
        frequencies,
        warm,
        wait,
        explicit_settle,
        settle,
        cycles,
        jobs,
        peak,
    } = plan;
    let id = id.as_str();
    let resident = progress.report_rows;
    let peak = match peak {
        Some(peak) => peak,
        None => match automatic_peak(&doc, id, warm, reference, progress) {
            Ok((peak, method)) => {
                table["peak"] = json!(peak);
                table["peakSelection"] = method.clone();
                table["settings"]["peak"] = json!(peak);
                table["settings"]["peakSelection"] = method;
                peak
            }
            Err(err) if resident => {
                let journal = Journal::start(group, &table, measured_document)?;
                if progress.stopping() {
                    table["state"] = json!("canceled");
                } else {
                    table["state"] = json!("failed");
                    table["error"] = err;
                }
                summarize(&mut table);
                journal.finish(&table)?;
                return Ok(table);
            }
            Err(err) => return Err(err),
        },
    };
    if resident {
        progress.lock().sweep = table.clone();
    } else {
        Journal::reserve(group, &mut table, |_| false)?;
    }
    let journal = Journal::start(group, &table, measured_document)?;
    let mut rows = std::mem::take(table["rows"].as_array_mut().unwrap());
    // Only the summary records grid and scheduling options.
    let mut settings = table["settings"].clone();
    for key in ["from_Hz", "to_Hz", "perDecade", "jobs"] {
        settings.as_object_mut().unwrap().remove(key);
    }
    let mut recorded = channels.to_vec();
    recorded.extend(limits.iter().map(|limit| limit.channel.clone()));
    let analysis = Analysis {
        channels: &channels,
        limits: &limits,
        loop_gain,
        cycles,
    };
    parallel_rows(
        progress,
        &mut rows,
        jobs,
        |index, row| {
            if progress.stopping() {
                return Ok(None);
            }
            let hz = frequencies[index];
            let delay = wait.max(settle as f64 / hz);
            row["settle_s"] = json!(delay);
            if resident {
                progress.lock().sweep["rows"][index]["settle_s"] = json!(delay);
            }
            let start = warm + delay;
            let end = start + cycles as f64 / hz;
            let candidate = ac_sweep::window(&doc, start, end).map_err(|e| json!(e))?;
            let flat = runs::validated_run(&candidate)?;
            let mut injection = settings.clone();
            injection["frequency_Hz"] = json!(hz);
            injection["settle_s"] = json!(delay);
            injection["retryCount"] = json!(0);
            let record = json!({
                "baseRevision": table["baseRevision"], "caseId": format!("ac-{}",index+1),
                "injection": injection, "window": {"from_s": start, "to_s": end}
            });
            let Some((path, run_id)) = admit_record(
                group,
                index,
                progress,
                &candidate,
                flat.numeric(),
                record,
                None,
            )?
            else {
                return Ok(None);
            };
            if group.scratch.is_none() {
                row["runId"] = json!(run_id);
                row["runDirectory"] = json!(path);
            }
            Ok(Some((path, candidate, start, end)))
        },
        |index, row, admitted: Result<_, Value>| {
            let Some(admitted) = admitted.transpose() else {
                return;
            };
            let result = admitted.and_then(|(path, candidate, start, end)| {
                let tone = AcInjection {
                    block_id: id,
                    frequency_hz: frequencies[index],
                    peak,
                    start_s: warm,
                };
                let mut attempt = row.clone();
                let mut retries = RETRY_CYCLES.into_iter().filter(|&n| n > settle);
                let mut candidate = candidate;
                let (mut start, mut end) = (start, end);
                let mut measured = Ok(());
                // Keep a single admission and publish only the last attempt.
                let staged = (|| {
                    loop {
                        #[cfg(test)]
                        if let Some(observe) = progress.on_attempt {
                            observe(progress, index, row);
                        }
                        runs::stage_simulation(&path, &Default::default(), |observe| {
                            litzsim_core::waves::record_only(&recorded, || {
                                solver::simulate_with_injections(&candidate, &[tone], observe)
                            })
                        })?;
                        measured = WaveIndex::default()
                            .for_measurement(&path.join(runs::STAGED))
                            .map_err(io_error)
                            .and_then(|wave| {
                                analysis.measure(&wave, tone, start, end, &mut attempt)
                            });
                        if explicit_settle || measured.is_err() || !needs_retry(&attempt) {
                            break;
                        }
                        let Some(next) = retries.next() else { break };
                        let delay = next as f64 / tone.frequency_hz;
                        start = warm + delay;
                        end = start + cycles as f64 / tone.frequency_hz;
                        candidate = ac_sweep::window(&doc, start, end).map_err(|e| json!(e))?;
                        runs::validated_run(&candidate)?;
                        let count = row["retryCount"].as_u64().unwrap() + 1;
                        let mut state = progress.lock();
                        if progress.stopping() {
                            // The flag can precede stop_current. Never publish
                            // an attempt that still needs another measurement.
                            runs::stop_request(&path)?;
                            break;
                        }
                        if !restart(&path, &candidate, next, delay, count, start, end)? {
                            break;
                        }
                        row["settle_s"] = json!(delay);
                        row["retryCount"] = json!(count);
                        if resident {
                            state.sweep["rows"][index] = row.clone();
                        }
                        attempt = row.clone();
                    }
                    Ok(())
                })();
                let (status, control) =
                    runs::publish_result(&path, |stopping| if stopping { Ok(()) } else { staged })?;
                drop(control);
                if resident && status.state == State::Canceled {
                    row["status"] = json!("canceled");
                    return Ok(());
                }
                if status.state != State::Completed {
                    return Err(status
                        .error
                        .unwrap_or_else(|| error("runNotCompleted", "Simulation stopped")));
                }
                *row = attempt;
                if group.scratch.is_none() {
                    row["sizeBytes"] = json!(runs::directory_size(&path).ok());
                }
                row["solverWarnings"] = json!(status.warnings);
                measured
            });
            match result {
                Ok(()) if row["status"] == "canceled" => {}
                Ok(()) => row["status"] = json!("completed"),
                Err(err) => {
                    row["status"] = json!("failed");
                    row["error"] = err;
                }
            }
            journal.append(index, row);
            progress.finished(index, Some(row), Some(group));
        },
    );
    for row in &mut rows {
        if row["runDirectory"]
            .as_str()
            .is_some_and(|dir| !Path::new(dir).is_dir())
        {
            row["runDirectory"] = Value::Null;
            row["runDirectoryReason"] = json!("pruned");
        }
    }
    if !resident {
        print_table(&rows);
    }
    let ok = rows.iter().all(|r| r["status"] == "completed");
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
    table["ok"] = json!(ok);
    table["rows"] = Value::Array(rows);
    summarize(&mut table);
    journal.finish(&table)?;
    Ok(table)
}

pub(super) fn status(mut table: Value, done: bool, stopping: bool) -> Value {
    if !done {
        let warm = table["settings"]["start_s"].as_f64().unwrap();
        for row in table["rows"].as_array_mut().unwrap() {
            if let Some(time) = row["simulatedTime"].as_f64() {
                row["pointStage"] = json!(if time < warm {
                    "warmup"
                } else if time < warm + row["settle_s"].as_f64().unwrap() {
                    "settling"
                } else {
                    "measurement"
                });
            }
        }
        summarize(&mut table);
        for key in ["phaseMarginStatus", "gainMarginStatus"] {
            if table["summary"][key] == "none" {
                table["summary"][key] = json!("measuring");
            }
        }
        table["state"] = json!(if stopping { "stopping" } else { "running" });
    }
    for (key, crossings) in [
        ("gainCrossingStatus", "gainCrossings"),
        ("phaseCrossingStatus", "phaseCrossings"),
    ] {
        table[key] = json!(if key == "phaseCrossingStatus"
            && table["settings"]["mode"] == "transfer"
        {
            "notApplicable"
        } else if !table[crossings].as_array().unwrap().is_empty() {
            "available"
        } else if done {
            "none"
        } else {
            "measuring"
        });
    }
    table["stage"] = json!(if done {
        "done"
    } else if table["peak"].is_null() {
        "warmup"
    } else {
        "points"
    });
    let mut counts = json!({"completed":0,"running":0,"notRun":0,"failed":0,"canceled":0});
    for row in table["rows"].as_array().unwrap() {
        let key = row["status"].as_str().unwrap();
        counts[key] = json!(counts[key].as_u64().unwrap() + 1);
    }
    table["counts"] = counts;
    table["done"] = json!(done);
    table["stopping"] = json!(stopping);
    table["sweepOk"] = table["ok"].take();
    table["ok"] = json!(true);
    table
}

fn print_summary(table: &Value) {
    let loop_gain = table["settings"]["mode"] == "loop";
    let summary = &table["summary"];
    for (target, freq, margin, status, unit) in [
        (
            "0 dB",
            "gainCrossover_Hz",
            "phaseMargin_deg",
            "phaseMarginStatus",
            "deg",
        ),
        (
            "-180 deg",
            "phaseCrossover_Hz",
            "gainMargin_dB",
            "gainMarginStatus",
            "dB",
        ),
    ] {
        if !loop_gain && margin == "gainMargin_dB" {
            break;
        }
        let frequency = summary[freq]
            .as_f64()
            .map_or("none".into(), |f| format!("{f:.2} Hz"));
        let value = summary[margin].as_f64().map_or_else(
            || summary[status].as_str().unwrap().to_string(),
            |x| format!("{x:.2} {unit}"),
        );
        eprintln!("{target} {frequency}  {margin} {value}");
    }
    if summary["warned"] == true {
        eprintln!("warning: selected crossover includes a warned measurement");
    }
}

fn needs_retry(row: &Value) -> bool {
    let diff = &row["halfWindowDifference"];
    matches!((diff["gain_dB"].as_f64(), diff["phase_deg"].as_f64()),
        (Some(db), Some(deg)) if db > RETRY_DB || deg > RETRY_DEG)
}

// The run is still private to this point. Never restart a stopped run or
// expose a completed status with an earlier waveform and a later window.
fn restart(
    path: &Path,
    doc: &Document,
    cycles: usize,
    delay: f64,
    count: u64,
    start: f64,
    end: f64,
) -> Result<bool, Value> {
    use std::fs;

    let _control = runs::control(path)?;
    let old_status = fs::read(path.join(runs::STATUS)).map_err(io_error)?;
    let mut status: runs::Status = serde_json::from_slice(&old_status).map_err(io_error)?;
    if status.state != State::Running {
        return Ok(false);
    }
    let old_case = fs::read(path.join("case.json")).map_err(io_error)?;
    let mut record: Value = serde_json::from_slice(&old_case).map_err(io_error)?;
    record["injection"]["settleCycles"] = json!(cycles);
    record["injection"]["settle_s"] = json!(delay);
    record["injection"]["retryCount"] = json!(count);
    record["window"] = json!({"from_s":start, "to_s":end});
    let previous = std::mem::replace(&mut status.revision, doc.revision());
    status.simulation_revision = Some(doc.simulation_revision());
    status.stop_time = doc.stop_time_s();
    status.output_start = doc.output_start_s();
    status.simulated_time = 0.;
    status.written_time = None;
    // The control lock covers status readers until commit or rollback. Save
    // the revision-checked snapshot last so only the two small JSON files
    // can need restoring, and a locked case file changes nothing.
    let files = [
        (
            "case.json",
            old_case,
            serde_json::to_vec(&record).map_err(io_error)?,
        ),
        (
            runs::STATUS,
            old_status,
            serde_json::to_vec(&status).map_err(io_error)?,
        ),
    ];
    let replace = |name: &str, bytes: &[u8]| {
        let staged = path.join(format!("{name}.tmp"));
        let result =
            fs::write(&staged, bytes).and_then(|()| runs::rename_staged(&staged, &path.join(name)));
        if result.is_err() {
            let _ = fs::remove_file(staged);
        }
        result
    };
    let mut replaced = 0;
    let update = (|| {
        for (name, _, bytes) in &files {
            replace(name, bytes).map_err(io_error)?;
            replaced += 1;
        }
        let mode = circuit::SaveMode::Replace {
            expected_disk_revision: &previous,
        };
        circuit::save(&path.join(runs::SNAPSHOT), doc, mode).map_err(|e| json!(e))
    })();
    if let Err(mut error) = update {
        for (name, original, _) in files[..replaced].iter().rev() {
            if let Err(err) = replace(name, original) {
                error = io_error(format!("{error}; could not restore {name}: {err}"));
            }
        }
        return Err(error);
    }
    runs::cleanup_staged(path);
    Ok(true)
}

pub(crate) fn measured_point(r: &Value) -> Option<ac_sweep::Point> {
    if r["status"] != "completed" {
        return None;
    }
    Some(ac_sweep::Point {
        hz: r["frequency_Hz"].as_f64()?,
        gain_db: r["gain_dB"].as_f64()?,
        phase_deg: r["phase_deg"].as_f64()?,
        warned: ["warnings", "solverWarnings"]
            .iter()
            .any(|key| r[*key].as_array().is_some_and(|a| !a.is_empty())),
    })
}

pub(in crate::runs) fn summarize(table: &mut Value) {
    let loop_gain = table["settings"]["mode"] == "loop";
    let rows = table["rows"].as_array_mut().unwrap();
    let result = ac_sweep::response(rows.iter().map(measured_point), loop_gain);
    for (row, phase) in rows.iter_mut().zip(result.phases) {
        row["unwrappedPhase_deg"] = json!(phase);
    }
    table["gainCrossings"] = json!(result.gain_crossings);
    table["phaseCrossings"] = json!(result.phase_crossings);
    table["summary"] = json!(result.summary);
}

fn print_table(rows: &[Value]) {
    eprintln!("Hz\tdB\tphase_deg\tstatus");
    for row in rows {
        let pruned = row["runDirectoryReason"] == "pruned";
        let retries = row["retryCount"].as_u64().unwrap_or(0);
        let note = if retries > 0 {
            format!(" (retries={retries})")
        } else {
            String::new()
        };
        let cell = |key: &str| row[key].as_f64().map_or("-".into(), |v| format!("{v:.5}"));
        eprintln!(
            "{}\t{}\t{}\t{}{}{note} {} {} {}",
            row["frequency_Hz"],
            cell("gain_dB"),
            cell("phase_deg"),
            row["status"].as_str().unwrap(),
            if pruned { " (pruned)" } else { "" },
            row["warnings"],
            row["error"]["code"].as_str().unwrap_or(""),
            row["error"]["message"].as_str().unwrap_or("")
        );
    }
}

fn grid(from: f64, to: f64, density: usize) -> Result<Vec<f64>, Value> {
    let mut frequencies = vec![];
    for i in 0..=10_000 {
        let hz = from * 10_f64.powf(i as f64 / density as f64);
        if hz >= to * (1. - 8. * f64::EPSILON) && (i != 0 || from == to) {
            break;
        }
        frequencies.push(hz);
    }
    if frequencies.len() >= 10_000 {
        return Err(error("invalidRequest", "At most 10,000 points per sweep"));
    }
    frequencies.push(to);

    Ok(frequencies)
}

fn automatic_peak(
    doc: &Document,
    id: &str,
    warm: f64,
    reference: f64,
    progress: &Progress,
) -> Result<(f64, Value), Value> {
    let _slot = progress.slot();
    if progress.stopping() {
        return Err(error("canceled", "Simulation stopped"));
    }
    let start = peak_window(warm, reference)?;
    let candidate = ac_sweep::window(doc, start, warm).map_err(|e| json!(e))?;
    let output = [format!("{id}_out")];
    let wave = litzsim_core::waves::record_only(&output, || {
        solver::simulate(&candidate, || progress.stopping())
    })
    .map_err(|e| json!(e))?;
    let m = wave
        .measure(&output, start, warm)
        .map_err(|e| runs::wave_request_error(wave.channels(), e))?;
    let stats = &m.channels[0];
    let avg = stats
        .average
        .filter(|v| v.is_finite() && v.abs() > 1e-9_f64.max(0.01 * stats.rms.unwrap_or(0.)))
        .ok_or_else(peak_required)?;
    Ok((
        avg.abs() * AUTO_FRACTION,
        json!({"method":"operatingPoint","average":avg,"fraction":AUTO_FRACTION,"from_s":start,"to_s":warm}),
    ))
}

fn peak_required() -> Value {
    error(
        "peakRequired",
        "운전점 평균이 0에 가깝거나 기동 구간이 짧습니다. --peak 값을 지정하거나 센서 출력에 AC 주입 블록을 놓고 충분히 기동하면 자동으로 정할 수 있습니다.",
    )
}

fn peak_window(warm: f64, reference: f64) -> Result<f64, Value> {
    // Tail sixth of startup, rounded down to whole reference periods.
    let n = (warm * reference / 6.).floor().max(1.);
    let start = warm - n / reference;
    if start < 0. || start >= warm {
        return Err(peak_required());
    }
    Ok(start)
}

fn warn(row: &mut Value, code: &str) {
    row["warnings"].as_array_mut().unwrap().push(json!(code));
}

struct Analysis<'a> {
    channels: &'a [String; 2],
    limits: &'a [Limit],
    loop_gain: bool,
    cycles: usize,
}

impl Analysis<'_> {
    fn measure(
        &self,
        wave: &Recording,
        tone: AcInjection<'_>,
        start: f64,
        end: f64,
        row: &mut Value,
    ) -> Result<(), Value> {
        let response = |a, b| {
            let m = measure_waveform(wave, self.channels, a, b, Some(tone.frequency_hz))?;
            let component = |i: usize| {
                m.channels[i].fundamental.flatten().ok_or_else(|| {
                    error(
                        "incompleteWindow",
                        "Recording does not cover the measurement window",
                    )
                })
            };
            let input = component(0)?;
            let mut output = component(1)?;
            if self.loop_gain {
                output.re = -output.re;
                output.im = -output.im;
            }
            Ok::<_, Value>((
                FrequencyRatio::new(input, output),
                input.re.hypot(input.im),
                output.re.hypot(output.im),
            ))
        };
        let (ratio, input, output) = response(start, end)?;
        row["referenceAmplitude"] = json!(input);
        row["responseAmplitude"] = json!(output);
        // A PI output and a PWM command can share a channel but have different bounds.
        for limit in self.limits {
            let stats =
                measure_waveform(wave, std::slice::from_ref(&limit.channel), start, end, None)?;
            let s = &stats.channels[0];
            if s.minimum.is_some_and(|x| x <= limit.min)
                || s.maximum.is_some_and(|x| x >= limit.max)
            {
                warn(row, "clipped");
                break;
            }
        }
        if ratio.status != "completed" {
            if ratio.status == "noResponse" {
                warn(row, "weakResponse");
            }
            return Err(error(ratio.status, "Cannot form a frequency ratio"));
        }
        // A complete window can still span a half-period between two
        // recorded samples. Interpolation cannot recover the missing tone.
        let sparse = wave
            .has_sparse_interval(start, end, tone.frequency_hz)
            .map_err(io_error)?;
        let mut weak = sparse || (self.loop_gain && output < 0.001 * tone.peak);
        if self.cycles.is_multiple_of(2) {
            let mid = start + (end - start) / 2.;
            let (a, ..) = response(start, mid)?;
            let (b, ..) = response(mid, end)?;
            weak |= match (a.gain_db, b.gain_db, a.phase_deg, b.phase_deg) {
                (Some(x), Some(y), Some(p), Some(q)) => {
                    let gain = (x - y).abs();
                    let phase = ((p - q + 180.).rem_euclid(360.) - 180.).abs();
                    row["halfWindowDifference"] = json!({"gain_dB":gain,"phase_deg":phase});
                    gain > 1. || phase > 5.
                }
                _ => true,
            };
        }
        if weak {
            warn(row, "weakResponse");
        }
        row["gain_dB"] = json!(ratio.gain_db);
        row["phase_deg"] = json!(ratio.phase_deg);
        Ok(())
    }
}

#[cfg(windows)]
#[test]
fn restart_keeps_the_last_attempt_when_a_file_cannot_be_replaced() {
    use std::{fs, os::windows::fs::OpenOptionsExt};

    if !runs::save_test::run_in_isolated_process() {
        return;
    }
    let file = std::env::temp_dir().join("buck.litzsim");
    fs::write(
        &file,
        include_bytes!("../../../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let source = circuit::open(&file).unwrap().document;
    let first = ac_sweep::window(&source, 0.013, 0.021).unwrap();
    let next = ac_sweep::window(&source, 0.019, 0.027).unwrap();
    let group = RunGroup::acquire(&file).unwrap();
    let record = json!({
        "injection": {"settleCycles":3, "settle_s":0.003, "retryCount":0},
        "window": {"from_s":0.013, "to_s":0.021}
    });
    let (path, _) = group
        .admit_with_case(
            &first,
            first.numeric(),
            first.revision(),
            Some((record, None)),
        )
        .unwrap();
    let case = fs::read(path.join("case.json")).unwrap();
    let status = fs::read(path.join(runs::STATUS)).unwrap();

    for name in ["case.json", runs::SNAPSHOT, runs::STATUS] {
        // Allow reads and writes but not replacement. Hold through all retries.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(path.join(name))
            .unwrap();
        let err = restart(&path, &next, 9, 0.009, 1, 0.019, 0.027).unwrap_err();
        drop(lock);
        assert_eq!(err["code"], "ioError", "{name}: {err}");
        let saved = circuit::open(&path.join(runs::SNAPSHOT)).unwrap();
        let state = runs::read_status(&path).unwrap();
        assert_eq!(saved.revision, state.revision, "{name}");
        assert_eq!(
            Some(saved.document.simulation_revision()),
            state.simulation_revision,
            "{name}"
        );
        assert_eq!(saved.document.stop_time_s(), state.stop_time, "{name}");
        assert_eq!(
            saved.document.output_start_s(),
            state.output_start,
            "{name}"
        );
        assert_eq!(fs::read(path.join("case.json")).unwrap(), case, "{name}");
        assert_eq!(fs::read(path.join(runs::STATUS)).unwrap(), status, "{name}");
    }
}

#[test]
fn ac_sweep_stop_at_retry_keeps_only_finished_points() {
    if !runs::save_test::run_in_isolated_process() {
        return;
    }
    let file = std::env::temp_dir().join("buck.litzsim");
    std::fs::write(
        &file,
        include_bytes!("../../../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let source = circuit::open(&file).unwrap();
    let group = RunGroup::acquire(&file).unwrap();
    let mut plan = working_plan(
        &source.document,
        &source.revision,
        r#"{"blockId":"INJ","jobs":1,"perDecade":2}"#,
    )
    .unwrap();
    Journal::reserve(&group, &mut plan.table, |_| false).unwrap();
    let mut progress = Progress::default();
    progress.report_rows = true;
    // Synchronize on the actual retry. A polling interval could miss it entirely.
    progress.on_attempt = Some(|progress, index, row| {
        if index == 1 && row["retryCount"] == 1 {
            let table = status(progress.sweep_snapshot().unwrap(), false, false);
            assert_eq!(table["counts"]["completed"], 1);
            assert_eq!(table["rows"][1]["status"], "running");
            assert_eq!(table["rows"][1]["retryCount"], 1);
            assert_eq!(table["rows"][1]["simulatedTime"], 0.);
            assert!(table["rows"][1]["stopTime"].as_f64().unwrap() > 0.06);
            progress.stop().unwrap();
        }
    });
    let table = run(plan, group, &progress).unwrap();
    assert_eq!(table["state"], "canceled", "{table}");
    assert!(table["rows"][0]["gain_dB"].is_number());
    assert_eq!(table["rows"][1]["status"], "canceled");
    assert!(table["rows"][1]["gain_dB"].is_null());
    assert_eq!(table["rows"][2]["status"], "notRun");
    let saved = runs::sweeps::query(&file, table["sweepId"].as_str()).unwrap();
    assert_eq!(saved["sweep"], table);
}
