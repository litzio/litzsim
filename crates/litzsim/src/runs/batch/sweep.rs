use super::{Progress, RunGroup, admit_record, default_jobs, error, parallel_rows};
use crate::runs::{self, Response, State, io_error, measure_waveform};
use litzsim_core::{
    circuit::{
        self, Document,
        ac_sweep::{self, Limit},
    },
    solver::{self, AcInjection},
    waves::{FrequencyRatio, Waveform},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, ffi::OsString, path::Path};

const AUTO_FRACTION: f64 = 0.02;
const RETRY_CYCLES: [usize; 3] = [9, 27, 81];
const RETRY_DB: f64 = 0.2;
const RETRY_DEG: f64 = 2.;

pub fn execute(file: &Path, options: &[OsString]) -> Response {
    let file = file.canonicalize().map_err(io_error)?;
    let source = circuit::open(&file).map_err(|e| json!(e))?;
    let invalid = |msg: &str| error("invalidRequest", msg);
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
                .ok_or_else(|| invalid(&format!("Missing value for {key}")))?
        };
        if args.insert(key, value).is_some() {
            return Err(invalid(&format!("Duplicate {key}")));
        }
    }
    let id = args
        .remove("--inject")
        .ok_or_else(|| invalid("Specify --inject ID"))?;
    let loop_gain = args.remove("--loop").is_some();
    let channels = match (loop_gain, args.remove("--input"), args.remove("--output")) {
        (true, None, None) => [format!("{id}_out"), format!("{id}_in")],
        (false, input, Some(output)) => [
            input
                .map(String::from)
                .unwrap_or_else(|| format!("{id}_out")),
            output.to_string(),
        ],
        _ => {
            return Err(invalid(
                "Specify --loop or --output CHANNEL [--input CHANNEL]",
            ));
        }
    };
    let reference = solver::injection_reference_hz(&source.document, id).map_err(|e| json!(e))?;
    let explicit_settle = args.contains_key("--min-settle-s");
    let explicit_peak = args.contains_key("--peak");
    let mut number = |key: &str, default: f64| match args.remove(key) {
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.)
            .ok_or_else(|| invalid(&format!("Expected finite nonnegative {key}"))),
        None => Ok(default),
    };
    let from = number("--from-hz", 100.)?;
    let to = number("--to-hz", reference / 10.)?;
    let warm = number("--warmup-s", source.document.stop_time_s())?;
    let wait = number("--min-settle-s", 0.)?;
    let requested = number("--peak", 0.)?;
    if from <= 0. || from > to || (explicit_peak && requested == 0.) {
        return Err(invalid("Expected 0 < from-hz <= to-hz and positive peak"));
    }
    let mut count = |key: &str, default: usize| match args.remove(key) {
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0 || key == "--settle-cycles")
            .ok_or_else(|| invalid(&format!("Invalid count for {key}"))),
        None => Ok(default),
    };
    let density = count("--per-decade", 10)?;
    let settle = count("--settle-cycles", 3)?;
    let cycles = count("--cycles", 8)?;
    let jobs = count("--jobs", default_jobs())?;
    if let Some(key) = args.keys().next() {
        return Err(invalid(&format!("Unknown option {key}")));
    }
    let frequencies = grid(from, to, density)?;
    let (doc, limits) =
        ac_sweep::recording(&source.document, id, &channels).map_err(|e| json!(e))?;
    let group = RunGroup::acquire(&file)?;
    let (peak, method) = if explicit_peak {
        (requested, json!({"method":"explicit"}))
    } else {
        automatic_peak(&doc, id, warm, reference)?
    };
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
    let mut recorded = channels.to_vec();
    recorded.extend(limits.iter().map(|limit| limit.channel.clone()));
    let analysis = Analysis {
        channels: &channels,
        limits: &limits,
        loop_gain,
        cycles,
    };
    let progress = Progress::default();
    let mut rows: Vec<_> = frequencies
        .iter()
        .map(|&hz| {
            let mut row = json!({
                "frequency_Hz": hz, "gain_dB": null, "phase_deg": null, "status": "notRun",
                "warnings": [], "runId": null, "runDirectory": null,
                "settleMethod": selection["method"], "settle_s": null, "retryCount": 0
            });
            if hz > reference / 10. {
                warn(&mut row, "aboveRecommendedBand");
            }
            row
        })
        .collect();
    let mut table = json!({
        "ok": false, "baseRevision": source.revision,
        "simulationRevision": source.document.simulation_revision(),
        "peak": peak, "peakSelection": method, "reference_Hz": reference, "settings": settings, "settleSelection": selection,
        "rows": rows
    });
    table["settings"]["from_Hz"] = json!(from);
    table["settings"]["to_Hz"] = json!(to);
    table["settings"]["perDecade"] = json!(density);
    table["settings"]["jobs"] = json!(jobs);
    let journal = runs::sweeps::Journal::start(&group, &mut table)?;
    parallel_rows(
        &mut rows,
        jobs,
        |index, row| {
            let hz = frequencies[index];
            let delay = wait.max(settle as f64 / hz);
            row["settle_s"] = json!(delay);
            let start = warm + delay;
            let end = start + cycles as f64 / hz;
            let candidate = ac_sweep::window(&doc, start, end).map_err(|e| json!(e))?;
            let flat = runs::validated_run(&candidate)?;
            let mut injection = settings.clone();
            injection["frequency_Hz"] = json!(hz);
            injection["settle_s"] = json!(delay);
            injection["retryCount"] = json!(0);
            let record = json!({
                "baseRevision": source.revision, "caseId": format!("ac-{}",index+1),
                "injection": injection, "window": {"from_s": start, "to_s": end}
            });
            let (path, run_id) = admit_record(
                &group,
                index,
                &progress,
                &candidate,
                flat.numeric(),
                record,
                None,
            )?
            .expect("synchronous sweep cannot be skipped");
            row["runId"] = json!(run_id);
            row["runDirectory"] = json!(path);
            Ok((path, candidate, start, end))
        },
        |index, row, admitted: Result<_, Value>| {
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
                        runs::stage_simulation(&path, &Default::default(), |observe| {
                            litzsim_core::waves::record_only(&recorded, || {
                                solver::simulate_with_injections(&candidate, &[tone], observe)
                            })
                        })?;
                        measured = litzsim_core::waves::read(&path.join(runs::STAGED))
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
                        if !restart(&path, &candidate, next, delay, count, start, end)? {
                            break;
                        }
                        row["settle_s"] = json!(delay);
                        row["retryCount"] = json!(count);
                        attempt = row.clone();
                    }
                    Ok(())
                })();
                let (status, control) =
                    runs::publish_result(&path, |stopping| if stopping { Ok(()) } else { staged })?;
                drop(control);
                if status.state != State::Completed {
                    return Err(status
                        .error
                        .unwrap_or_else(|| error("runNotCompleted", "Simulation stopped")));
                }
                *row = attempt;
                row["sizeBytes"] = json!(runs::directory_size(&path).ok());
                row["solverWarnings"] = json!(status.warnings);
                measured
            });
            match result {
                Ok(()) => row["status"] = json!("completed"),
                Err(err) => {
                    row["status"] = json!("failed");
                    row["error"] = err;
                }
            }
            journal.append(index, row);
            progress.finished(index, None, Some(&group));
        },
    );
    print_table(&mut rows);
    let ok = rows.iter().all(|r| r["status"] == "completed");
    table["state"] = json!(if ok { "completed" } else { "failed" });
    table["ok"] = json!(ok);
    table["rows"] = Value::Array(rows);
    summarize(&mut table);
    journal.finish(&table)?;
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
    Ok(table)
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

pub(in crate::runs) fn summarize(table: &mut Value) {
    let loop_gain = table["settings"]["mode"] == "loop";
    let rows = table["rows"].as_array_mut().unwrap();
    let result = ac_sweep::response(
        rows.iter().map(|r| {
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
        }),
        loop_gain,
    );
    for (row, phase) in rows.iter_mut().zip(result.phases) {
        row["unwrappedPhase_deg"] = json!(phase);
    }
    table["gainCrossings"] = json!(result.gain_crossings);
    table["phaseCrossings"] = json!(result.phase_crossings);
    table["summary"] = json!(result.summary);
}

fn print_table(rows: &mut [Value]) {
    eprintln!("Hz\tdB\tphase_deg\tstatus");
    for row in rows {
        let pruned = row["runDirectory"]
            .as_str()
            .is_some_and(|dir| !Path::new(dir).is_dir());
        if pruned {
            row["runDirectory"] = Value::Null;
            row["runDirectoryReason"] = json!("pruned");
        }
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
) -> Result<(f64, Value), Value> {
    let missing = || {
        error(
            "peakRequired",
            "운전점 평균이 0에 가깝거나 기동 구간이 짧습니다. --peak 값을 지정하거나 센서 출력에 AC 주입 블록을 놓고 충분히 기동하면 자동으로 정할 수 있습니다.",
        )
    };
    // Tail sixth of startup, rounded down to whole reference periods.
    let n = (warm * reference / 6.).floor().max(1.);
    let start = warm - n / reference;
    if start < 0. || start >= warm {
        return Err(missing());
    }
    let candidate = ac_sweep::window(doc, start, warm).map_err(|e| json!(e))?;
    let output = [format!("{id}_out")];
    let wave = litzsim_core::waves::record_only(&output, || solver::simulate(&candidate, || false))
        .map_err(|e| json!(e))?;
    let m = measure_waveform(&wave, &output, start, warm, None)?;
    let stats = &m.channels[0];
    let avg = stats
        .average
        .filter(|v| v.is_finite() && v.abs() > 1e-9_f64.max(0.01 * stats.rms.unwrap_or(0.)))
        .ok_or_else(missing)?;
    Ok((
        avg.abs() * AUTO_FRACTION,
        json!({"method":"operatingPoint","average":avg,"fraction":AUTO_FRACTION,"from_s":start,"to_s":warm}),
    ))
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
        wave: &Waveform,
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
            .rows()
            .zip(wave.rows().skip(1))
            .any(|(a, b)| b[0] > start && a[0] < end && (b[0] - a[0]) * tone.frequency_hz >= 0.5);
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
