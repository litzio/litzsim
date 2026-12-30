//! A serve connection owns its batches, just as it owns single runs.
use super::{
    Batch, Document, KEEP_BYTES, RunGroup, Value, admission_lock, default_jobs, error,
    execute_with_progress, io_error, json, prune_except, solver,
};
use crate::runs::{Response, RunIds, compute, display_status, stop_request};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 10_000;

// Keep endpoints and steps on one decimal grid. Subtracting nearby f64
// endpoints first can reject an exact range (0.91 to 0.95 by 0.01).
fn decimal_grid(input: [&str; 3]) -> Option<([i128; 3], i32)> {
    let mut parts = [(0i128, 0i32); 3];
    for (part, text) in parts.iter_mut().zip(input) {
        let (mantissa, power) = text
            .trim()
            .split_once(['e', 'E'])
            .unwrap_or((text.trim(), "0"));
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let fraction = fraction.trim_end_matches('0');
        if fraction.is_empty() && matches!(whole, "" | "+" | "-") {
            continue; // .0 or -.0 (syntax was checked by the finite number parser)
        }
        let coefficient = format!("{whole}{fraction}").parse().ok()?;
        let exponent = power
            .parse::<i32>()
            .ok()?
            .checked_sub(i32::try_from(fraction.len()).ok()?)?;
        *part = (coefficient, exponent);
    }
    let exponent = parts
        .iter()
        .filter(|(n, _)| *n != 0)
        .map(|(_, e)| *e)
        .min()
        .unwrap_or(0);
    let mut grid = [0; 3];
    for (value, (n, e)) in grid.iter_mut().zip(parts) {
        if n != 0 {
            *value = n.checked_mul(10i128.checked_pow(e.abs_diff(exponent))?)?;
        }
    }
    Some((grid, exponent))
}

pub fn values(text: Option<String>, range: Option<[String; 3]>) -> Result<Vec<f64>, Value> {
    let invalid = |message| error("invalidRequest", message);
    let number = |s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .ok_or_else(|| invalid("빈칸 없이 유한한 숫자를 입력하세요."))
    };
    let limit = || invalid("한 번에 최대 10,000개까지 실행할 수 있습니다.");
    match (text, range) {
        (Some(list), None) => {
            if list.split(',').count() > LIMIT {
                return Err(limit());
            }
            list.split(',').map(number).collect()
        }
        (None, Some([a, b, h])) => {
            for field in [&a, &b, &h] {
                number(field)?;
            }
            let precision = || invalid("자릿수가 너무 많습니다. 유효 숫자를 줄이세요.");
            let ([a, b, h], exponent) = decimal_grid([&a, &b, &h]).ok_or_else(precision)?;
            let span = b.checked_sub(a).ok_or_else(precision)?;
            if h == 0 || span != 0 && span.signum() != h.signum() {
                return Err(invalid("끝값을 향하는 0이 아닌 간격을 입력하세요."));
            }
            if span.checked_rem(h) != Some(0) {
                return Err(invalid("간격을 바꿔 끝값에 정확히 맞추세요."));
            }
            let count = span / h;
            if count >= LIMIT as i128 {
                return Err(limit());
            }
            let mut result = Vec::with_capacity(count as usize + 1);
            for i in 0..=count {
                let v = number(&format!("{}e{exponent}", a + h * i))?;
                if result.last() == Some(&v) {
                    return Err(invalid("서로 다른 값이 되도록 간격을 늘리세요."));
                }
                result.push(v);
            }
            Ok(result)
        }
        _ => Err(invalid("목록 또는 범위 하나를 선택하세요.")),
    }
}

#[derive(Default)]
pub(super) struct State {
    pub current: BTreeMap<usize, PathBuf>,
    pub latest: String,
    pub sweep: Value,
    pub measured: Value,
    finished: usize,
    rows: BTreeMap<usize, Value>,
    retained: HashMap<String, usize>,
}

impl Progress {
    // Admission keeps latest, pins and names stable. Let status and stop through
    // while the scan reads older records, then hold progress from the
    // first eviction check through removal and publication of pruned paths.
    pub fn prune(&self, group: &RunGroup, state: MutexGuard<'_, State>) {
        let latest = state.latest.clone();
        let current = state.current.clone();
        drop(state);
        let mut eviction = None;
        let pruned = prune_except(
            &group.root,
            &group.circuit,
            &latest,
            KEEP_BYTES,
            |path, running| {
                let state = eviction.get_or_insert_with(|| self.lock());
                // A row scanned as running may have finished meanwhile. Defer
                // its bytes to its own prune so it cannot displace a newer row.
                // For terminal rows protect only measurements still in progress.
                let protected = if running { &current } else { &state.current };
                protected.values().any(|p| p == path)
            },
        );
        let Some(mut state) = eviction else { return };
        for id in pruned {
            if let Some(index) = state.retained.remove(&id)
                && let Some(row) = state.rows.get_mut(&index)
            {
                row["runDirectory"] = Value::Null;
                row["runDirectoryReason"] = json!("pruned");
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Progress {
    pub(super) session: Option<RunIds>,
    state: Mutex<State>,
    stopping: AtomicBool,
    pub report_rows: bool,
    pub(super) budget: Option<&'static compute::Budget>,
    #[cfg(test)]
    pub on_attempt: Option<fn(&Progress, usize, &Value)>,
    #[cfg(test)]
    pub on_common: Option<Box<dyn Fn(&Progress) + Send + Sync>>,
}

impl Progress {
    fn resident(session: &RunIds) -> Self {
        Self {
            session: Some(session.clone()),
            budget: Some(&compute::OWNER),
            ..Self::reporting()
        }
    }

    pub(super) fn slot(&self) -> Option<compute::Slot<'_>> {
        self.budget?.acquire(&self.stopping)
    }

    fn cancel(&self) {
        if let Some(budget) = self.budget {
            budget.cancel(&self.stopping);
        } else {
            self.stopping.store(true, Ordering::Release);
        }
    }

    pub(super) fn reporting() -> Self {
        Self {
            report_rows: true,
            ..Default::default()
        }
    }
    pub(super) fn begin_stage(&self, table: &Value) {
        let mut state = self.lock();
        debug_assert!(state.current.is_empty());
        *state = State {
            sweep: table.clone(),
            ..Default::default()
        };
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    pub fn finished(
        &self,
        index: usize,
        row: Option<&impl serde::Serialize>,
        group: Option<&RunGroup>,
    ) {
        let row = row.filter(|_| self.report_rows).map(|r| json!(r));
        let mut state = self.lock();
        state.finished += 1;
        if let Some(row) = row {
            if let Some(id) = row["runId"].as_str() {
                state.retained.insert(id.to_owned(), index);
            }
            state.rows.insert(index, row);
        }
        if let Some(path) = state.current.remove(&index)
            && let Some(group) = group
        {
            // Publish the measured row and retire its path together. Readers
            // have finished with the path before we release progress here.
            drop(state);
            if group.scratch.is_some() {
                // The workspace guard also cleans up if a file is still busy.
                let _ = std::fs::remove_dir_all(path);
            } else if let Ok(_admission) = admission_lock(&group.root) {
                // As in admit_record, lock progress second. Another row may
                // have been admitted while we waited, so use the latest state.
                self.prune(group, self.lock());
            }
        }
    }

    // During the shared solve, stopping a single row must not cancel the
    // prefix needed by the remaining rows (including those still queued).
    // Every admitted row also shows the warnings found in the prefix so far.
    pub fn common_finished(
        &self,
        time: f64,
        warnings: &[solver::Warning],
        has_pending: impl FnOnce(usize) -> bool,
    ) -> bool {
        let state = self.lock();
        let mut needed = false;
        for path in state.current.values() {
            let update = || -> Result<bool, Value> {
                use crate::runs::{STATUS, State, Status, control, read_json, write_status};
                let _lock = control(path)?;
                let mut status: Status = read_json(&path.join(STATUS)).map_err(io_error)?;
                let news = status.add_warnings(warnings);
                if status.state == State::Stopping {
                    if news {
                        write_status(path, &status).map_err(io_error)?;
                    }
                    return Ok(false);
                }
                status.simulated_time = time;
                write_status(path, &status).map_err(io_error)?;
                Ok(true)
            };
            // Leave an I/O error to the individual row's publication.
            needed |= update().unwrap_or(true);
        }
        // Rejected cases finish without entering current. Release the
        // progress lock before checking candidates so status/stop can run.
        let seen = state.current.len() + state.finished;
        drop(state);
        !needed && !has_pending(seen)
    }

    pub(super) fn stop(&self) -> Response {
        self.cancel();
        self.stop_current()
    }

    fn stop_current(&self) -> Response {
        let state = self.lock();
        let mut result = Ok(json!({"ok":true}));
        for path in state.current.values() {
            if let Err(err) = stop_request(path) {
                result = Err(err);
            }
        }
        result
    }
}

struct Job {
    progress: Arc<Progress>,
    worker: JoinHandle<Response>,
    file: PathBuf,
}

pub struct Jobs<K = u64>(HashMap<K, Job>, RunIds);

impl<K> Jobs<K> {
    pub(in crate::runs) fn new(session: &RunIds) -> Self {
        Self(HashMap::new(), session.clone())
    }
}

fn unknown() -> Value {
    error("unknownBatch", "스윕 실행을 찾을 수 없습니다.")
}

impl Jobs {
    pub fn stop_all(
        batches: &Self,
        ac_sweeps: &Jobs<String>,
        steps: &Jobs<String>,
        maps: &Jobs<String>,
    ) {
        // Block all admissions before a single run's status lock can delay EOF.
        let jobs = batches
            .0
            .values()
            .chain(ac_sweeps.0.values())
            .chain(steps.0.values())
            .chain(maps.0.values());
        for job in jobs.clone() {
            job.progress.cancel();
        }
        for job in jobs {
            let _ = job.progress.stop_current();
        }
    }

    pub fn start(
        &mut self,
        file: PathBuf,
        source: Document,
        expected: &str,
        batch: Batch,
    ) -> Response {
        batch.validate(&source, expected).map_err(|e| json!(e))?;
        let expected = expected.to_owned();
        let mut id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        while self.0.contains_key(&id) {
            id += 1;
        }
        let progress = Arc::new(Progress::resident(&self.1));
        let observer = progress.clone();
        let source_file = file.clone();
        let worker = thread::Builder::new().spawn(move || {
            compute::lower_priority();
            let table = execute_with_progress(&file, &source, &expected, &batch, default_jobs(), &observer)?;
            Ok(json!({"ok":true, "done":true, "rows":table.rows, "baseRevision":table.base_revision}))
        }).map_err(io_error)?;
        self.insert(id, source_file, progress, worker);
        Ok(json!({"ok":true, "batchId":id}))
    }

    pub fn status(&mut self, id: u64) -> Response {
        let job = self.0.get_mut(&id).ok_or_else(unknown)?;
        if job.worker.is_finished() {
            return self
                .0
                .remove(&id)
                .unwrap()
                .worker
                .join()
                .map_err(|_| error("batchFailed", "스윕이 예기치 않게 종료되었습니다."))?;
        }
        let state = job.progress.lock();
        let current = state
            .current
            .values()
            .next()
            .and_then(|path| display_status(path).ok());
        let running: Vec<_> = state.current.keys().collect();
        let rows: Vec<_> = state.rows.values().collect();
        Ok(
            json!({"ok":true,"done":false,"stopping":job.progress.stopping(),
            "current":current,"running":running,"rows":rows}),
        )
    }

    pub fn stop(&self, id: u64) -> Response {
        self.0.get(&id).ok_or_else(unknown)?.progress.stop()
    }
}

impl<K: Eq + std::hash::Hash> Jobs<K> {
    fn insert(
        &mut self,
        id: K,
        source_file: PathBuf,
        progress: Arc<Progress>,
        worker: JoinHandle<Response>,
    ) {
        // A closed tab may not collect its final table until much later.
        // Only a new sweep of that file supersedes an uncollected result.
        self.0
            .retain(|_, job| job.file != source_file || !job.worker.is_finished());
        self.0.insert(
            id,
            Job {
                progress,
                worker,
                file: source_file,
            },
        );
    }
}

fn unknown_ac() -> Value {
    error("unknownSweep", "AC 스윕 실행을 찾을 수 없습니다.")
}

fn unknown_map() -> Value {
    error("unknownMap", "응답 지도 실행을 찾을 수 없습니다.")
}

fn unknown_step() -> Value {
    error("unknownStep", "계단 응답 실행을 찾을 수 없습니다.")
}

impl Jobs<String> {
    pub fn start_map(
        &mut self,
        file: PathBuf,
        source: Document,
        expected: &str,
        block: &str,
        raw: &str,
    ) -> Response {
        let file = file.canonicalize().map_err(io_error)?;
        let plan = super::map::plan(&file, &source, expected, block, raw)?;
        let group = RunGroup::acquire(&file)?;
        let mut stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        while self.0.contains_key(&stamp.to_string()) {
            stamp += 1
        }
        let id = stamp.to_string();
        let table = json!({"rows":[],"stage":"preparing","baseRevision":expected});
        self.start_table(id.clone(), file, table, move |p| {
            super::map::run(source, plan, group, p)
        })?;
        Ok(json!({"ok":true,"mapId":id}))
    }

    pub fn status_map(&mut self, id: &str) -> Response {
        self.status_table(id, unknown_map, super::map::status, || {
            error("mapFailed", "응답 지도 실행이 예기치 않게 종료되었습니다.")
        })
    }
    pub fn stop_map(&self, id: &str) -> Response {
        self.0.get(id).ok_or_else(unknown_map)?.progress.stop()
    }

    pub fn start_step(
        &mut self,
        file: PathBuf,
        source: Document,
        expected: &str,
        raw: &str,
        cache: super::step::Cache,
    ) -> Response {
        let mut plan = super::step::plan(&source, expected, raw)?;
        let file = file.canonicalize().map_err(io_error)?;
        let group = RunGroup::acquire(&file)?;
        let mut id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        while self.0.contains_key(&id.to_string()) {
            id += 1;
        }
        let id = id.to_string();
        plan.table["stepId"] = json!(id);
        self.start_table(id.clone(), file, plan.table.clone(), move |progress| {
            super::step::run(plan, group, progress, Some(cache))
        })?;
        Ok(json!({"ok":true,"stepId":id}))
    }

    pub fn status_step(&mut self, id: &str) -> Response {
        self.status_table(id, unknown_step, super::step::status, || {
            error("stepFailed", "계단 응답 실행이 예기치 않게 종료되었습니다.")
        })
    }

    pub fn stop_step(&self, id: &str) -> Response {
        self.0.get(id).ok_or_else(unknown_step)?.progress.stop()
    }

    pub fn start_ac(
        &mut self,
        file: PathBuf,
        source: Document,
        expected: &str,
        raw: &str,
    ) -> Response {
        let mut plan = super::ac::working_plan(&source, expected, raw)?;
        let file = file.canonicalize().map_err(io_error)?;
        let group = RunGroup::acquire(&file)?;
        crate::runs::sweeps::Journal::reserve(&group, &mut plan.table, |id| {
            self.0.contains_key(id)
        })?;
        let id = plan.table["sweepId"].as_str().unwrap().to_owned();
        self.start_table(id.clone(), file, plan.table.clone(), move |progress| {
            super::ac::run(plan, group, progress)
        })?;
        Ok(json!({"ok":true,"sweepId":id}))
    }

    fn start_table(
        &mut self,
        id: String,
        file: PathBuf,
        table: Value,
        run: impl FnOnce(&Progress) -> Response + Send + 'static,
    ) -> Result<(), Value> {
        let progress = Arc::new(Progress::resident(&self.1));
        progress.lock().sweep = table;
        let observer = progress.clone();
        let worker = thread::Builder::new()
            .spawn(move || {
                // MinGW starts main with x87 control word 0x37f, but Windows
                // starts threads with 0x27f. Even exp(log(f)) can differ by
                // one ulp. Give the sweep coordinator the CLI environment.
                #[cfg(all(windows, target_env = "gnu", target_arch = "x86_64"))]
                unsafe {
                    unsafe extern "C" {
                        fn _fpreset();
                    }
                    // Only resets this fresh thread, before any calculations.
                    _fpreset();
                }
                compute::lower_priority();
                run(&observer)
            })
            .map_err(io_error)?;
        self.insert(id, file, progress, worker);
        Ok(())
    }

    pub fn query_ac(&self, file: &std::path::Path, id: Option<&str>) -> Response {
        let Ok(canonical) = file.canonicalize() else {
            return crate::runs::sweeps::query(file, id);
        };
        let mut live = None;
        if let Some(job) = self
            .0
            .values()
            .find(|job| job.file == canonical && !job.worker.is_finished())
        {
            let mut table = job.progress.sweep_snapshot()?;
            if job.progress.stopping() {
                table["state"] = json!("stopping")
            }
            live = Some(table);
        }
        crate::runs::sweeps::query_with_live(file, id, live)
    }

    pub fn live_ac(&self, file: &std::path::Path, id: &str) -> Result<Option<Value>, Value> {
        let Some(job) = self.0.get(id) else {
            return Ok(None);
        };
        if job.file != file.canonicalize().map_err(io_error)? || job.worker.is_finished() {
            return Ok(None);
        }
        let state = job.progress.lock();
        let t = &state.sweep;
        if t["rows"].as_array().map(Vec::len)
            != t["settings"]["points"].as_u64().map(|x| x as usize)
        {
            return Err(
                json!({"code":"sweepNotReady","path":"/sweepId","message":"AC grid is not complete"}),
            );
        }
        let mut v = t.clone();
        v["measuredDocument"] = state.measured.clone();
        Ok(Some(v))
    }
    pub fn status_ac(&mut self, id: &str) -> Response {
        self.status_table(id, unknown_ac, super::ac::status, || {
            error("sweepFailed", "AC 스윕이 예기치 않게 종료되었습니다.")
        })
    }

    fn status_table(
        &mut self,
        id: &str,
        unknown: fn() -> Value,
        status: fn(Value, bool, bool) -> Value,
        failed: fn() -> Value,
    ) -> Response {
        let job = self.0.get(id).ok_or_else(unknown)?;
        if job.worker.is_finished() {
            let job = self.0.remove(id).unwrap();
            let mut table = job.worker.join().map_err(|_| failed())??;
            crate::runs::sweeps::refresh_directories(
                &crate::runs::circuit_root(&job.file)?,
                &mut table,
            );
            return Ok(status(table, true, false));
        }
        let mut table = job.progress.sweep_snapshot()?;
        // A reused baseline can already have lost its waveform in a prior job.
        if table.get("stepId").is_some() || table.get("before").is_some() {
            crate::runs::sweeps::refresh_directories(
                &crate::runs::circuit_root(&job.file)?,
                &mut table,
            );
        }
        Ok(status(table, false, job.progress.stopping()))
    }

    pub fn stop_ac(&self, id: &str) -> Response {
        self.0.get(id).ok_or_else(unknown_ac)?.progress.stop()
    }
}

impl Progress {
    pub fn sweep_snapshot(&self) -> Response {
        let state = self.lock();
        let mut table = state.sweep.clone();
        for (&index, row) in &state.rows {
            table["rows"][index] = row.clone();
        }
        for (&index, path) in &state.current {
            let s = display_status(path)?;
            let row = &mut table["rows"][index];
            row["status"] = json!("running");
            if !state.latest.is_empty() {
                row["runId"] = json!(s.run_id);
            }
            row["simulatedTime"] = json!(s.simulated_time);
            row["stopTime"] = json!(s.stop_time);
        }
        Ok(table)
    }
}

impl<K> Drop for Jobs<K> {
    fn drop(&mut self) {
        for (_, job) in self.0.drain() {
            let _ = job.worker.join();
        }
    }
}

#[cfg(test)]
fn check_admission_wait(finishing: bool) {
    use crate::runs::{self, SaveMode, circuit, read_status};
    if !runs::save_test::run_in_isolated_process() {
        return;
    }
    let file = std::env::temp_dir().join("rc.litzsim");
    let doc = Document::from_bytes(include_bytes!("../../../../../examples/rc.litzsim")).unwrap();
    circuit::save(&file, &doc, SaveMode::New).unwrap();
    let group = RunGroup::acquire(&file).unwrap();
    let progress = Arc::new(Progress::reporting());
    progress.begin_stage(&json!({"rows":[{"status":"notRun"},{"status":"notRun"}]}));
    let admit = |i| {
        super::admit_record(&group, i, &progress, &doc, doc.numeric(), json!({}), None).unwrap()
    };
    let (path, id) = admit(0).unwrap();
    // A stalled publisher must not block the progress table.
    let stalled = runs::control(&path).unwrap();
    runs::ON_STATUS_WAIT.set(Some(Box::new(|| panic!("table waited for status"))));
    let table = progress.sweep_snapshot().unwrap();
    assert_eq!(table["rows"][0]["runId"], id);
    assert_eq!(table["rows"][0]["status"], "running");
    assert!(runs::ON_STATUS_WAIT.take().is_some());
    drop(stalled);

    let sequence = group.root.join(runs::RUN_SEQUENCE);
    let before = std::fs::read(&sequence).unwrap();
    if finishing {
        stop_request(&path).unwrap();
        drop(runs::publish_result(&path, |_| Ok(())).unwrap());
    }

    // Release a second handle only after observing real contention. A blocking
    // snapshot alone would hang the test on a lock-order regression.
    let owner = admission_lock(&group.root).unwrap();
    let reader = progress.clone();
    runs::ON_ADMISSION_WAIT.set(Some(Box::new(move || {
        assert!(
            reader.state.try_lock().is_ok(),
            "progress locked during admission wait"
        );
        let table = reader.sweep_snapshot().unwrap();
        assert_eq!(
            table["rows"][0]["status"],
            if finishing { "canceled" } else { "running" }
        );
        assert_eq!(table["rows"][1]["status"], "notRun");
        reader.stop().unwrap();
        drop(owner);
    })));
    if finishing {
        progress.finished(
            0,
            Some(&json!({"status":"canceled","runId":id})),
            Some(&group),
        );
    } else {
        assert!(admit(1).is_none());
        assert!(read_status(&path).unwrap().state == runs::State::Stopping);
    }
    assert!(progress.stopping());
    assert_eq!(progress.lock().latest, id);
    assert_eq!(std::fs::read(sequence).unwrap(), before);
}

#[test]
fn stop_during_admission_wait_skips_the_waiting_row() {
    check_admission_wait(false);
}

#[test]
fn status_and_stop_during_prune_wait_see_the_finished_row() {
    check_admission_wait(true);
}

#[test]
fn map_sweep_stop_flag_discards_only_attempts_that_need_a_retry() {
    use super::sweep;
    use crate::runs::{self, State as RunState, read_status, sweeps};

    if !runs::save_test::run_in_isolated_process() {
        return;
    }
    let file = std::env::temp_dir().join("buck.litzsim");
    let source = include_bytes!("../../../../../examples/buck-ac-sweep.litzsim");
    std::fs::write(&file, source).unwrap();
    let doc = Document::from_bytes(source).unwrap();
    for (hz, expected) in [(1000, "canceled"), (100, "completed")] {
        let settings = json!({"blockId":"INJ","from_Hz":hz,"to_Hz":hz,"jobs":1});
        let mut plan = sweep::working_plan(&doc, &doc.revision(), &settings.to_string()).unwrap();
        let group = RunGroup::acquire(&file).unwrap();
        plan.table["mapRevision"] = json!("test");
        sweeps::Journal::reserve(&group, &mut plan.table, |_| false).unwrap();
        let progress = Progress {
            report_rows: true,
            on_attempt: Some(|progress, index, row| {
                // Pause cancellation between the admission flag and stop_current.
                assert_eq!(row["retryCount"], 0);
                progress.stopping.store(true, Ordering::Release);
                let status = read_status(&progress.lock().current[&index]).unwrap();
                assert!(status.state == RunState::Running);
            }),
            ..Default::default()
        };
        let table = sweep::run(plan, group, &progress).unwrap();
        let mut saved = sweeps::map_sweep(&file, table["sweepId"].as_str().unwrap()).unwrap();
        saved.as_object_mut().unwrap().remove("measuredDocument");
        let row = &saved["rows"][0];
        assert_eq!(row["status"], expected, "{row}");
        assert_eq!(row["retryCount"], 0);
        assert_eq!(row["gain_dB"].is_null(), expected == "canceled");
        assert_eq!(row["phase_deg"].is_null(), expected == "canceled");
        assert_eq!(table["ok"], expected == "completed");
        assert_eq!(saved, table);
    }
}

#[test]
fn common_stop_accounts_for_rejected_and_queued_cases() {
    use super::{Branches, admit_case, new_row};
    use crate::runs::{State as RunState, publish_result};
    use std::fs;

    let dir = std::env::temp_dir().join(format!("litzsim-common-stop-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("rc.litzsim");
    let rc = include_bytes!("../../../../../examples/rc.litzsim");
    fs::write(&file, rc).unwrap();
    let source = Document::from_bytes(rc).unwrap();
    // Drive the same admission and progress calls as CLI and serve, pausing
    // between rows so the test never races a solver or a progress timer.
    for report_rows in [false, true] {
        for values in [[500, 0], [0, 500], [500, 1000]] {
            let batch: Batch = serde_json::from_value(json!({
                "version":1, "commonUntil_s":0.002,
                "targets":{"r":{"op":"setParameter","id":"R1","key":"resistance_ohm"}},
                "cases":[{"caseId":"a","values":{"r":values[0]}},
                         {"caseId":"b","values":{"r":values[1]}}],
                "measures":[{"id":"v","channel":"VC_V","stat":"average","from_s":0.002,"to_s":0.005}]
            })).unwrap();
            let progress = Progress {
                report_rows,
                ..Default::default()
            };
            let common = batch
                .validate(&source, &source.revision())
                .unwrap()
                .common
                .unwrap();
            let branches = Branches::new(&common, &progress, 2).unwrap();
            let group = RunGroup::acquire(&file);
            for (i, case) in batch.cases.iter().enumerate() {
                let mut row = new_row(case);
                let result = admit_case(
                    &group,
                    &source,
                    &batch,
                    case,
                    &mut row,
                    i,
                    &progress,
                    Some(&branches),
                );
                if values[i] == 0 {
                    row.error = Some(result.err().unwrap());
                    assert!(row.run_id.is_none());
                    progress.finished(i, Some(&row), group.as_ref().ok());
                } else {
                    let run = result.unwrap().unwrap();
                    assert!(!progress.common_finished(0.0005, &[], |seen| seen < 2));
                    stop_request(&run.path).unwrap();
                }
                assert_eq!(
                    progress.common_finished(0.001, &[], |seen| seen < 2),
                    i == 1,
                    "{values:?}"
                );
            }
            for path in progress.lock().current.values() {
                let (status, _) = publish_result(path, |_| Ok(())).unwrap();
                assert!(status.state == RunState::Canceled);
            }
            drop(group);
            RunGroup::acquire(&file).unwrap();
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn resident_common_stop_checks_candidates_before_their_admission() {
    use crate::runs::{SaveMode, State as RunState, circuit, read_status, save_test};
    if !save_test::run_in_isolated_process() {
        return;
    }
    let file = std::env::temp_dir().join("rc.litzsim");
    let doc = Document::from_bytes(include_bytes!("../../../../../examples/rc.litzsim")).unwrap();
    circuit::save(&file, &doc, SaveMode::New).unwrap();
    for valid_tail in [false, true] {
        let mut cases = vec![
            json!({"caseId":"a","values":{"r":500}}),
            json!({"caseId":"b","values":{"r":0}}),
        ];
        if valid_tail {
            cases.push(json!({"caseId":"c","values":{"r":1000}}));
        }
        let batch = serde_json::from_value(json!({
            "version":1, "commonUntil_s":0.002,
            "targets":{"r":{"op":"setParameter","id":"R1","key":"resistance_ohm"}},
            "cases":cases,
            "measures":[{"id":"v","channel":"VC_V","stat":"average","from_s":0.002,"to_s":0.005}]
        }))
        .unwrap();
        // Check every solver tick instead of racing the progress timer.
        let progress = Progress {
            on_common: Some(Box::new(move |progress| {
                let state = progress.lock();
                assert_eq!(state.current.len(), 1);
                assert!(state.rows.is_empty());
                let path = &state.current[&0];
                let status = read_status(path).unwrap();
                if status.state == RunState::Stopping {
                    assert!(valid_tail, "unneeded common solve advanced after stop");
                } else if status.simulated_time > 0.0 {
                    stop_request(path).unwrap();
                }
            })),
            ..Progress::resident(&RunIds::default())
        };
        let revision = doc.revision();
        let table = execute_with_progress(&file, &doc, &revision, &batch, 3, &progress).unwrap();
        assert_eq!(table.rows[0].status, "canceled");
        assert_eq!(table.rows[1].status, "failed");
        assert_eq!(table.rows[1].stage, Some("candidate"));
        assert!(table.rows[1].run_id.is_none());
        if valid_tail {
            assert_eq!(table.rows[2].status, "completed");
        }
    }
}

#[test]
fn owner_limits_sweeps_and_singles_and_stops_before_admission() {
    use crate::runs::{SaveMode, circuit, save_test};
    if !save_test::run_in_isolated_process() {
        return;
    }
    let budget = &*compute::OWNER;
    let busy = Progress::resident(&RunIds::default());
    let _rows: Vec<_> = (0..default_jobs()).map(|_| busy.slot().unwrap()).collect();
    let source = include_bytes!("../../../../../examples/buck-ac-sweep.litzsim");
    let doc = Document::from_bytes(source).unwrap();
    let mut sweeps = Jobs::<String>::new(&RunIds::default());
    let mut ids = vec![];
    // The first waits before row admission, the second before automatic peak.
    for (i, settings) in [r#"{"blockId":"INJ","peak":0.05}"#, r#"{"blockId":"INJ"}"#]
        .iter()
        .enumerate()
    {
        let file = std::env::temp_dir().join(format!("buck-{i}.litzsim"));
        circuit::save(&file, &doc, SaveMode::New).unwrap();
        let started = sweeps
            .start_ac(file, doc.clone(), &doc.revision(), settings)
            .unwrap();
        ids.push(started["sweepId"].as_str().unwrap().to_string());
        budget.wait_for_queue(ids.len());
    }
    // A single can still start, but a second would exceed the combined cap.
    let _single = budget.try_single().unwrap();
    assert!(budget.try_single().is_none());
    for id in ids.into_iter().rev() {
        sweeps.stop_ac(&id).unwrap();
        let job = sweeps.0.remove(&id).unwrap();
        let table = job.worker.join().unwrap().unwrap();
        assert_eq!(table["state"], "canceled");
        assert!(
            table["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["runId"].is_null() && r["status"] == "notRun")
        );
    }
}
