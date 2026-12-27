use super::{Progress, RunGroup, admit_record, default_jobs, error, parallel_rows};
use crate::runs::{self, Response, State, io_error, sweeps::Journal};
use litzsim_core::{
    circuit::{
        self, Document,
        ac_sweep::{
            self, Limit,
            measurement::{Analysis, RETRY_CYCLES, summarize},
        },
        step::ac_target,
    },
    solver::{self, AcInjection},
    waves::WaveIndex,
};
mod plan;
pub(crate) use litzsim_core::circuit::ac_sweep::measurement::measured_point;
use plan::invalid;
pub use plan::preview;
pub(super) use plan::{map_plan, working_plan};
use serde_json::{Value, json};
use std::{ffi::OsString, path::Path};

const AUTO_FRACTION: f64 = 0.02;

pub fn execute(file: &Path, options: &[OsString]) -> Response {
    let file = file.canonicalize().map_err(io_error)?;
    let source = circuit::open(&file).map_err(|e| json!(e))?;
    let plan = plan::cli_plan(&source.document, options)?.with_rows();
    let group = RunGroup::acquire(&file)?;
    let table = run(plan, group, &Progress::default())?;
    print_summary(&table);
    Ok(table)
}

pub(super) struct Plan {
    pub table: Value,
    measured_document: Value,
    selection: Option<ac_target::Selection>,
    inner: Option<(Document, ac_target::Request)>,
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

pub(super) fn run(plan: Plan, group: RunGroup, progress: &Progress) -> Response {
    run_in(plan, &group, progress)
}

pub(super) fn run_in(plan: Plan, group: &RunGroup, progress: &Progress) -> Response {
    let Plan {
        mut table,
        measured_document,
        selection,
        inner,
        mut doc,
        mut limits,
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
    let initialize = (|| {
        if let Some((original, request)) = inner {
            let _slot = progress.slot();
            let copy = ac_target::prepare(&original, &request, || progress.stopping())
                .map_err(|e| json!(e))?;
            (doc, limits) = ac_sweep::recording_for(&copy.sweep, id, &channels, selection.as_ref())
                .map_err(|e| json!(e))?;
            table["operatingPoint"] = json!(copy.operating_point);
        }
        if let Some(value) = peak {
            return Ok(value);
        }
        let (peak, method) = automatic_peak(&doc, id, warm, reference, progress)?;
        table["peak"] = json!(peak);
        table["peakSelection"] = method.clone();
        table["settings"]["peak"] = json!(peak);
        table["settings"]["peakSelection"] = method;
        Ok(peak)
    })();
    let peak = match initialize {
        Ok(peak) => peak,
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
    for key in ["from_Hz", "to_Hz", "perDecade", "points", "jobs"] {
        settings.as_object_mut().unwrap().remove(key);
    }
    let mut analysis = Analysis::new(channels, loop_gain, &limits, selection.as_ref(), cycles);
    analysis.observe_feedback(&mut doc, id);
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
                        let mut command = analysis.command_trace(start);
                        runs::stage_simulation(&path, &Default::default(), |observe, limits| {
                            litzsim_core::waves::record_only(&analysis.channels, || {
                                solver::simulate_with_limits(
                                    &candidate,
                                    &[tone],
                                    command.as_mut(),
                                    limits,
                                    observe,
                                )
                            })
                        })?;
                        let retry;
                        (retry, measured) =
                            match WaveIndex::default().for_measurement(&path.join(runs::STAGED)) {
                                Ok(wave) => analysis.measure(
                                    &wave,
                                    tone,
                                    [start, end],
                                    command.as_ref(),
                                    &mut attempt,
                                    |e| runs::wave_request_error(wave.channels(), e),
                                ),
                                Err(e) => (false, Err(io_error(e))),
                            };
                        if explicit_settle || !retry {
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

// Never restart a stopped run or expose a completed status with an earlier
// waveform and a later window.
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
    // Drop what the previous attempt reported while solving.
    status.warnings = solver::warnings(runs::validated_run(doc)?.as_ref());
    // Listings and comparisons can read the new status before the snapshot
    // matches it. Save the revision-checked snapshot last so only the two
    // small JSON files can need restoring, and a locked case file changes nothing.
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
            None,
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

    // A warning from the previous attempt must not stay beside the next one.
    let mut state = runs::read_status(&path).unwrap();
    let admitted = state.warnings.clone();
    state.warnings.push(solver::Warning {
        code: "comparatorChatter".into(),
        basis: None,
        message: String::new(),
        part_ids: vec![],
        time_constant_s: None,
        frequency_hz: None,
        recommended_step_s: None,
        time_step_s: 1e-6,
    });
    runs::write_status(&path, &state).unwrap();
    assert!(restart(&path, &next, 9, 0.009, 1, 0.019, 0.027).unwrap());
    assert_eq!(runs::read_status(&path).unwrap().warnings, admitted);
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
