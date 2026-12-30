pub mod ac;
mod jobs;
pub mod map;
pub mod step;
pub mod sweep;
use super::{
    KEEP_BYTES, RESULT, RunGroup, State, admission_lock, error, io_error, measure_waveform,
    prune_except, publish_run, supervise_solver,
};
use jobs::Progress;
pub use jobs::{Jobs, values};
use litzsim_core::{
    circuit::{
        Document,
        batch::{Batch, Case, Common, Difference, Measure, Resistances, Slope, Stat},
    },
    solver, waves,
};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Instant;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row<'a> {
    pub case_id: &'a str,
    pub requested: &'a BTreeMap<String, f64>,
    applied: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved_simulation: Option<Value>,
    pub status: &'static str,
    pub stage: Option<&'static str>,
    error: Option<Value>,
    warnings: Vec<solver::Warning>,
    run_id: Option<String>,
    run_directory: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_directory_reason: Option<&'static str>,
    pub measures: BTreeMap<&'a str, f64>,
    pub slopes: Vec<Cell<'a>>,
}

#[derive(Serialize)]
pub struct Cell<'a> {
    #[serde(flatten)]
    pub slope: &'a Slope,
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Table<'a> {
    ok: bool,
    base_revision: &'a str,
    pub rows: Vec<Row<'a>>,
}

pub fn default_jobs() -> usize {
    thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1))
}

pub fn execute<'a>(
    file: &Path,
    source: &Document,
    expected: &'a str,
    batch: &'a Batch,
    jobs: usize,
) -> Result<Table<'a>, Value> {
    execute_with_progress(file, source, expected, batch, jobs, &Progress::default())
}

fn new_row(case: &Case) -> Row<'_> {
    Row {
        case_id: &case.case_id,
        requested: &case.values,
        applied: Value::Null,
        resolved_simulation: None,
        status: "failed",
        stage: Some("candidate"),
        error: None,
        warnings: vec![],
        run_id: None,
        run_directory: None,
        run_directory_reason: None,
        measures: BTreeMap::new(),
        slopes: vec![],
    }
}

fn execute_with_progress<'a>(
    file: &Path,
    source: &Document,
    expected: &'a str,
    batch: &'a Batch,
    jobs: usize,
    progress: &Progress,
) -> Result<Table<'a>, Value> {
    let plan = batch.validate(source, expected).map_err(|e| json!(e))?;
    let branches = plan
        .common
        .as_ref()
        .map(|common| Branches::new(common, progress, batch.cases.len()))
        .transpose()?;
    let group = RunGroup::acquire(file);
    let mut rows: Vec<_> = batch.cases.iter().map(new_row).collect();
    parallel_rows(
        progress,
        &mut rows,
        jobs,
        |index, row| {
            let admitted = admit_case(
                &group,
                source,
                batch,
                &batch.cases[index],
                row,
                index,
                progress,
                branches.as_ref(),
            );
            // Don't occupy the whole owner budget with workers waiting
            // inside OnceLock. Only this job's admission queue is held.
            if progress.budget.is_some()
                && let Ok(Some(run)) = &admitted
                && let Some(branches) = &branches
            {
                // The queue is fixed during this solve. Only check the tail
                // if the first admitted row stops, and at most once.
                let pending = std::cell::LazyCell::new(|| {
                    batch.cases[index + 1..]
                        .iter()
                        .any(|case| !progress.stopping() && batch.candidate(source, case).is_ok())
                });
                let _ = branches.common_point(&run.path, |_| *pending);
            }
            admitted
        },
        |index, row, admitted| {
            match admitted {
                Ok(Some(run)) => match run_case(
                    run,
                    batch,
                    row,
                    branches.as_ref(),
                    progress.budget.is_some(),
                ) {
                    Ok(()) => {
                        row.status = "completed";
                        row.stage = None;
                    }
                    Err(e) => row.error = Some(e),
                },
                Ok(None) => {
                    row.status = "skipped";
                    row.stage = None;
                }
                Err(e) => row.error = Some(e),
            }
            progress.finished(index, Some(row), group.as_ref().ok());
        },
    );
    let mut ok = rows.iter().all(|r| r.status == "completed");
    for diff in plan.differences {
        let result = slope(&rows, &diff);
        ok &= result.is_ok();
        rows[diff.center].slopes.push(Cell {
            slope: diff.slope,
            value: result.as_ref().ok().copied(),
            reason: result.err(),
        });
    }
    // Both admission and publication can prune earlier cases.
    for row in &mut rows {
        if let Some(path) = &row.run_directory
            && !path.is_dir()
        {
            row.run_directory = None;
            row.run_directory_reason = Some("pruned");
        }
    }
    Ok(Table {
        ok,
        base_revision: expected,
        rows,
    })
}

fn parallel_rows<R: Send, A>(
    progress: &Progress,
    rows: &mut [R],
    jobs: usize,
    admit: impl Fn(usize, &mut R) -> A + Sync,
    finish: impl Fn(usize, &mut R, A) + Sync,
) {
    // Assign each worker its own output slot. Admit in input order so that
    // retention and run IDs are independent of the order of solver exits.
    let count = jobs.min(rows.len());
    let count = if progress.budget.is_some() {
        count.min(default_jobs())
    } else {
        count
    };
    let queue = Mutex::new(rows.iter_mut().enumerate());
    let work = || loop {
        let mut queue = queue.lock().unwrap();
        let Some((index, row)) = queue.next() else {
            break;
        };
        // Wait before creating a run. On stop the admission callbacks still
        // mark remaining rows skipped/notRun without allocating any history.
        let _slot = progress.slot();
        let admitted = admit(index, row);
        drop(queue);
        finish(index, row, admitted);
    };
    thread::scope(|scope| {
        for _ in 1..count {
            if thread::Builder::new()
                .spawn_scoped(scope, || {
                    if progress.budget.is_some() {
                        super::compute::lower_priority();
                    }
                    work();
                })
                .is_err()
            {
                break; // Already started workers and the caller drain the queue.
            }
        }
        work();
    });
}

struct Admitted {
    path: PathBuf,
    resistances: Resistances,
}

struct Branches<'a> {
    common: &'a Common,
    progress: &'a Progress,
    count: usize,
    build: Value,
    point: OnceLock<Result<solver::BranchPoint<'a>, Value>>,
    /// Found in the common interval. The solver of a branch does not send them.
    warnings: Mutex<Vec<solver::Warning>>,
}

pub fn build_info() -> Result<Value, Value> {
    let exe = std::env::current_exe().map_err(io_error)?;
    let digest = Sha256::digest(std::fs::read(exe).map_err(io_error)?);
    Ok(json!({"version":litzsim_core::VERSION, "sha256":format!("{digest:x}")}))
}

impl<'a> Branches<'a> {
    fn new(common: &'a Common, progress: &'a Progress, count: usize) -> Result<Self, Value> {
        let build = build_info()?;
        Ok(Self {
            common,
            progress,
            count,
            build,
            point: OnceLock::new(),
            warnings: Mutex::default(),
        })
    }

    fn common_point(
        &self,
        run_path: &Path,
        has_pending: impl Fn(usize) -> bool,
    ) -> Result<&solver::BranchPoint<'a>, Value> {
        self.point
            .get_or_init(|| {
                let mut next = Instant::now() + super::FIRST_PROGRESS;
                // The first run can be pruned while other branches still need the prefix.
                let prefix = run_path.with_file_name("common");
                let (point, error) = waves::stream_private(&prefix, |stream| {
                    let received = || {
                        let mut warnings = self.warnings.lock().unwrap();
                        warnings.extend(super::solver_warnings(stream));
                        warnings
                    };
                    let stop = |time| {
                        if self.progress.stopping() {
                            return true;
                        }
                        #[cfg(test)]
                        if let Some(check) = &self.progress.on_common {
                            check(self.progress);
                            next = Instant::now();
                        }
                        if Instant::now() < next {
                            return false;
                        }
                        next = Instant::now() + super::PROGRESS;
                        self.progress
                            .common_finished(time, &received(), &has_pending)
                    };
                    let document = &self.common.document;
                    let point = solver::BranchPoint::solve(document, self.common.until, stop);
                    drop(received());
                    point
                });
                if let Some(error) = error {
                    return Err(io_error(error));
                }
                point.map_err(|e| json!(e))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Put the warnings of the solved common interval in the status of a branch.
    fn report_common_warnings(&self, path: &Path) -> Result<State, Value> {
        let _control = super::control(path)?;
        let mut status: super::Status =
            super::read_json(&path.join(super::STATUS)).map_err(io_error)?;
        if status.add_warnings(&self.warnings.lock().unwrap()) {
            super::write_status(path, &status).map_err(io_error)?;
        }
        Ok(status.state)
    }

    fn solve(&self, run: &Admitted) -> Result<(), Value> {
        let point = self.common_point(&run.path, |seen| seen < self.count);
        if self.report_common_warnings(&run.path)? == State::Stopping {
            return Ok(());
        }
        let point = point?;
        super::stage_simulation(&run.path, &Default::default(), |observe, limits| {
            point.resume(&run.resistances, limits, observe)
        })
    }
}

fn admit_case(
    group: &Result<RunGroup, Value>,
    source: &Document,
    batch: &Batch,
    case: &Case,
    row: &mut Row<'_>,
    index: usize,
    progress: &Progress,
    branches: Option<&Branches<'_>>,
) -> Result<Option<Admitted>, Value> {
    if progress.stopping() {
        return Ok(None);
    }
    let (candidate, mut record) = batch.candidate(source, case).map_err(|e| json!(e))?;
    if candidate.interval_formulas().next().is_some() {
        let (step, output) = candidate.requested_intervals().map_err(|e| json!(e))?;
        let mut intervals = json!({"timeStep_s": step});
        if candidate
            .interval_formulas()
            .any(|(key, _)| key == "outputStep_s")
        {
            intervals["outputStep_s"] = json!(output);
        }
        row.resolved_simulation = Some(intervals);
    }
    row.applied = record["applied"].clone();
    // A screen follows its own sweep by its rows, so their runs stay a set even
    // if there is one (see `history::grouped`).
    if progress.session.is_none() {
        record["caseCount"] = json!(batch.cases.len());
        // Tells other values of the same circuit from a circuit that changed.
        record["baseSimulationRevision"] = json!(source.simulation_revision());
    }
    row.stage = Some("admission");
    let group = group.as_ref().map_err(Clone::clone)?;
    let flat = super::validated_run(&candidate)?;
    let resistances = if let Some(branches) = branches {
        batch.branch_record(branches.common, case, &mut record);
        record["build"] = branches.build.clone();
        branches.common.resistances(&flat).map_err(|e| json!(e))?
    } else {
        Resistances::default()
    };
    let Some((path, id)) = admit_record(
        group,
        index,
        progress,
        &candidate,
        flat.numeric(),
        record,
        branches.map(|_| source),
    )?
    else {
        return Ok(None);
    };
    row.run_id = Some(id);
    row.run_directory = Some(path.clone());
    Ok(Some(Admitted { path, resistances }))
}

fn admit_record(
    group: &RunGroup,
    index: usize,
    progress: &Progress,
    candidate: &Document,
    numeric: &Document,
    record: Value,
    base: Option<&Document>,
) -> Result<Option<(PathBuf, String)>, Value> {
    if progress.stopping() {
        return Ok(None);
    }
    // Always take admission before progress, including when pruning after
    // measurement. Status and stop need progress while another owner has admission.
    let _admission = admission_lock(group.run_root())?;
    let mut state = progress.lock();
    if progress.stopping() {
        return Ok(None);
    }
    let (path, status) = group.admit_with_case(
        progress.session.as_ref(),
        candidate,
        numeric,
        candidate.revision(),
        Some((record, base)),
    )?;
    state.current.insert(index, path.clone());
    if group.scratch.is_none() {
        state.latest = status.run_id.clone();
        progress.prune(group, state);
    }
    Ok(Some((path, status.run_id)))
}

fn run_case<'a>(
    run: Admitted,
    batch: &'a Batch,
    row: &mut Row<'a>,
    branches: Option<&Branches<'_>>,
    background: bool,
) -> Result<(), Value> {
    row.stage = Some("simulation");
    let path = &run.path;
    let (status, control) = if let Some(branches) = branches {
        let result = branches.solve(&run);
        // batchStop sets the shared flag before issuing each stop request.
        if branches.progress.stopping() {
            super::stop_request(path)?;
        }
        super::publish_result(path, |stopping| if stopping { Ok(()) } else { result })?
    } else {
        publish_run(
            path,
            supervise_solver(path, &Default::default(), background),
        )?
    };
    drop(control);
    row.warnings = status.warnings;
    if status.state == State::Canceled {
        row.status = "canceled";
        row.stage = None;
        return Err(error("canceled", "Simulation stopped"));
    }
    if status.state != State::Completed {
        return Err(status
            .error
            .unwrap_or_else(|| error("runNotCompleted", "Simulation did not complete")));
    }
    row.stage = Some("measurement");
    let mut index = waves::WaveIndex::default();
    let wave = index
        .for_measurement(&path.join(RESULT))
        .map_err(io_error)?;
    for m in &batch.measures {
        let value = measure(&wave, m).map_err(|mut e| {
            e["measure"] = json!(m.id);
            e
        })?;
        row.measures.insert(&m.id, value);
    }
    Ok(())
}

fn measure(wave: &waves::Recording, m: &Measure) -> Result<f64, Value> {
    if !wave.covers_interval(m.from, m.to) {
        return Err(error(
            "incompleteInterval",
            "Recording does not cover the whole measurement interval",
        ));
    }
    let result = measure_waveform(wave, std::slice::from_ref(&m.channel), m.from, m.to, None)?;
    let stats = &result.channels[0];
    match m.stat {
        Stat::Average => stats.average,
        Stat::Rms => stats.rms,
        Stat::Minimum => stats.minimum,
        Stat::Maximum => stats.maximum,
        Stat::Ripple => stats.maximum.zip(stats.minimum).map(|(max, min)| max - min),
    }
    .filter(|v| v.is_finite())
    .ok_or_else(|| error("invalidMeasurement", "No finite statistic"))
}

fn slope(rows: &[Row<'_>], diff: &Difference<'_>) -> Result<f64, String> {
    let value = |i: usize| {
        let row = &rows[i];
        if let Some(e) = &row.error {
            return Err(format!(
                "{} ({}) {}",
                row.case_id,
                row.stage.unwrap_or("failed"),
                e["message"].as_str().unwrap_or("unavailable")
            ));
        }
        row.measures
            .get(diff.slope.measure.as_str())
            .copied()
            .ok_or_else(|| format!("{} ({})", row.case_id, row.status))
    };
    value(diff.center)?;
    let result = (value(diff.plus)? - value(diff.minus)?) / diff.span;
    result
        .is_finite()
        .then_some(result)
        .ok_or_else(|| "Non-finite slope".into())
}
