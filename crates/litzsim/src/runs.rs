use litzsim_core::{
    circuit::{self, Document, SaveMode},
    solver, waves,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub mod batch;
mod compute;
mod deletion_identity;
mod end_state;
pub use end_state::apply_end_state;
mod history;
pub mod storage;
pub mod sweeps;

type Response = Result<Value, Value>;

const SNAPSHOT: &str = "circuit.litzsim";
const RESULT: &str = "result.litzwave";
const STAGED: &str = "result.pending";
const STAGED_INIT: &str = "result.pending.init";
const STAGED_METRICS: &str = "metrics.pending";
const STAGED_LIMITS: &str = "limits.pending";
const STATUS: &str = "status.json";
const WORKER_ERROR: &str = "solver-error.json";
const CONTROL: &str = "status.lock";
const ADMISSION: &str = "admission.lock";
const RUN_SEQUENCE: &str = "run-sequence.json";
/// Suffix of the lock a circuit file's supervisor holds while its run is in progress.
const ACTIVE: &str = ".active.lock";
/// Suffix of the reservation a circuit file's run keeps until its supervisor holds the lock.
const STARTING: &str = ".starting";
const PINNED: &str = "pinned";
/// A name the user gave the run. It keeps the run like a pin, without setting the pin.
const LABEL: &str = "label.json";
const MAX_NAME: usize = 100;
/// The last time a JavaScript date can hold, Unix ms. Formatting a later one fails.
const LAST_DATE: f64 = 8.64e15;
const DELETING: &str = ".deleting";
const DELETE_MARKER: &str = "litzsim-delete";
const DELETE_PAYLOAD: &str = "run";
/// Limits for the runs of one circuit file that are neither pinned nor named.
const KEEP: usize = 10;
const KEEP_BYTES: u64 = 2_000_000_000;
const POLL: Duration = Duration::from_millis(10);
const FIRST_PROGRESS: Duration = Duration::from_millis(25);
const PROGRESS: Duration = Duration::from_millis(100);
const FIRST_FLUSH: Duration = Duration::from_millis(10);
const FLUSH: Duration = Duration::from_millis(150);
const GRACE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum State {
    Running,
    Stopping,
    Completed,
    Canceled,
    Failed,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    run_id: String,
    circuit: String,
    started_at: f64,
    revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    simulation_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build: Option<Value>,
    /// Absent if admission history was unavailable.
    #[serde(
        default,
        deserialize_with = "readable_previous",
        skip_serializing_if = "Option::is_none"
    )]
    previous: Option<Previous>,
    state: State,
    simulated_time: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    written_time: Option<f64>,
    stop_time: f64,
    #[serde(default)]
    output_start: f64,
    solver_pid: Option<u32>,
    #[serde(default)]
    warnings: Vec<solver::Warning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    integration_step: Option<solver::IntegrationStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time_step_formula: Option<String>,
    /// Absent until the run ends, and in runs made before this was recorded.
    #[serde(
        default,
        deserialize_with = "readable_limits",
        skip_serializing_if = "Option::is_none"
    )]
    limits: Option<solver::LimitReport>,
    /// See [`recording`]. Absent, and so unknown, in runs made before this was
    /// recorded and in runs without a waveform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recording: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    solver_thread_cycles: Option<u64>,
    /// The owning core ended while the run was going, and that canceled it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    owner_closed: bool,
    #[serde(
        default,
        deserialize_with = "readable_error",
        skip_serializing_if = "Option::is_none"
    )]
    error: Option<Value>,
}

/// The run admitted for the same circuit file just before this one, whether or
/// not it is still kept. Empty for the first run.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Previous {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
}

/// The screens read these fields of a failure as text. A damaged one is left out.
fn readable_error<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    let mut entry = Value::deserialize(input)?;
    let Some(fields) = entry.as_object_mut() else {
        return Ok(None);
    };
    fields.retain(|key, value| match key.as_str() {
        "code" | "message" | "hint" | "targetId" | "reason" => value.is_string(),
        "relatedIds" => value
            .as_array()
            .is_some_and(|ids| ids.iter().all(Value::is_string)),
        _ => true,
    });
    Ok(Some(entry))
}

/// A damaged entry must not take the rest of the status with it.
fn readable_previous<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Previous>, D::Error> {
    let entry = Value::deserialize(input)?;
    if !entry.is_object() {
        return Ok(None);
    }
    Ok(serde_json::from_value(entry)
        .ok()
        .filter(|previous: &Previous| previous.run_id.as_deref().is_none_or(valid_run_id)))
}

fn readable_limits<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<solver::LimitReport>, D::Error> {
    Ok(solver::LimitReport::from_value(Value::deserialize(input)?))
}

impl Status {
    fn has_final_wave(&self) -> bool {
        self.state == State::Completed
            || (self.state == State::Canceled && self.written_time.is_some())
    }

    /// Add what is not there yet, and tell whether anything was added.
    fn add_warnings(&mut self, warnings: &[solver::Warning]) -> bool {
        let before = self.warnings.len();
        for warning in warnings {
            if !self.warnings.contains(warning) {
                self.warnings.push(warning.clone());
            }
        }
        self.warnings.len() > before
    }
}

/// How a waveform was recorded: a time with two rows holds the values of its left
/// and right sides, except in `keptChannels`, which hold the former values at some
/// of the recorded times.
pub fn recording<S: Serialize>(kept_channels: &[S]) -> Value {
    json!({ "convention": "leftRight", "keptChannels": kept_channels })
}

#[derive(Deserialize, Serialize)]
struct StagedMetrics {
    warnings: Vec<solver::Warning>,
    integration_step: solver::IntegrationStep,
    thread_cycles: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_state_sha256: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Reservation {
    run_id: String,
    supervisor_pid: u32,
}

pub struct Runs {
    pub batches: batch::Jobs,
    pub ac_sweeps: batch::Jobs<String>,
    pub steps: batch::Jobs<String>,
    pub maps: batch::Jobs<String>,
    pub step_cache: batch::step::Cache,
    snapshots: history::Snapshots,
    /// When each run read by [`Runs::latest`] started. None if it is one of a set.
    /// Run IDs are never reused and neither changes after admission.
    started: HashMap<PathBuf, Option<f64>>,
    directories: RunIds,
    supervisors: Vec<thread::JoinHandle<()>>,
    closed: Arc<AtomicBool>,
    wave: Option<CachedWave>,
}

impl Default for Runs {
    fn default() -> Self {
        let directories = RunIds::default();
        Self {
            batches: batch::Jobs::new(&directories),
            ac_sweeps: batch::Jobs::new(&directories),
            steps: batch::Jobs::new(&directories),
            maps: batch::Jobs::new(&directories),
            step_cache: Default::default(),
            snapshots: Default::default(),
            started: Default::default(),
            directories,
            supervisors: Vec::new(),
            closed: Default::default(),
            wave: None,
        }
    }
}

// Issuance history belongs to the connection, including its worker threads.
// Deleting or pruning a directory must never erase a previous assignment.
#[derive(Clone, Default)]
struct RunIds(Arc<Mutex<HashMap<String, Vec<PathBuf>>>>);

impl RunIds {
    fn remember(&self, id: &str, path: &Path) {
        let mut ids = self.0.lock().unwrap();
        let paths = ids.entry(id.into()).or_default();
        if !paths.iter().any(|known| known == path) {
            paths.push(path.to_owned());
        }
    }

    // A directory-only request can refer to a deleted run too. Keep all
    // assignments in that directory, even after a different circuit starts.
    fn lookup(&self, id: &str, folder: Option<&Path>) -> Result<Option<PathBuf>, Value> {
        let ids = self.0.lock().unwrap();
        let mut paths = ids.get(id).into_iter().flatten().filter(|path| {
            folder.is_none_or(|root| path.parent().and_then(Path::parent) == Some(root))
        });
        let first = paths.next().cloned();
        if paths.next().is_some() {
            return Err(ambiguous_run(id));
        }
        Ok(first)
    }
}

fn ambiguous_run(id: &str) -> Value {
    json!({
        "code": "ambiguousRunId", "targetId": id,
        "message": format!("Run ID {id} was used by multiple circuits. Supply file to select the run."),
    })
}

struct CachedWave {
    path: PathBuf,
    attempt: Option<(String, f64)>,
    wave: waves::WaveIndex,
}

pub struct WaveSource<'a> {
    pub wave: waves::Recording<'a>,
    pub complete: bool,
    pub run_id: Option<String>,
    pub circuit: Option<String>,
    pub warnings: Vec<solver::Warning>,
}

impl<'a> WaveSource<'a> {
    fn new(wave: waves::Recording<'a>, status: Option<Status>) -> Self {
        Self {
            wave,
            complete: status.as_ref().is_none_or(|s| s.state == State::Completed),
            run_id: status.as_ref().map(|s| s.run_id.clone()),
            circuit: status.as_ref().map(|s| s.circuit.clone()),
            warnings: status.map(|s| s.warnings).unwrap_or_default(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveView<'a> {
    pub written_time: f64,
    pub complete: bool,
    #[serde(flatten)]
    pub view: waves::View<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveMeasurement<'a> {
    pub written_time: f64,
    pub complete: bool,
    #[serde(flatten)]
    pub measurement: waves::Measurement<'a>,
}

impl Runs {
    pub fn start(
        &mut self,
        file: PathBuf,
        document: Document,
        expected_revision: &str,
    ) -> Response {
        self.supervisors.retain(|child| !child.is_finished());
        let slot = compute::OWNER.try_single();
        let (response, child) = admit(
            &file,
            &document,
            expected_revision,
            Some(&self.directories),
            slot.is_none(),
        )?;
        let path = PathBuf::from(response["runDirectory"].as_str().expect("run directory"));
        let closed = self.closed.clone();
        let watcher = thread::Builder::new()
            .spawn(move || watch_supervisor(child, &path, &closed, slot))
            .map_err(io_error)?;
        self.supervisors.push(watcher);
        Ok(response)
    }

    pub fn directory(
        &self,
        id: &str,
        parent: Option<&Path>,
        file: Option<&Path>,
    ) -> Result<PathBuf, Value> {
        if !valid_run_id(id) {
            return Err(error("invalidRequest", "Invalid run ID"));
        }
        let path = if let Some(file) = file {
            let canonical = file.canonicalize();
            circuit_root(canonical.as_deref().unwrap_or(file))?.join(id)
        } else if let Some(parent) = parent {
            let canonical = parent.canonicalize();
            let parent = canonical.as_deref().unwrap_or(parent);
            let mut found = self.directories.lookup(id, Some(&parent.join("runs")))?;
            for root in circuit_roots(parent)? {
                let candidate = root.join(id);
                if candidate.try_exists().map_err(io_error)? {
                    if found.as_ref().is_some_and(|path| path != &candidate) {
                        return Err(ambiguous_run(id));
                    }
                    found = Some(candidate);
                }
            }
            found.ok_or_else(|| error("unknownRun", "Unknown run ID in the circuit directory"))?
        } else {
            self.directories.lookup(id, None)?.ok_or_else(|| {
                error(
                    "unknownRun",
                    "Unknown run ID. Supply the circuit file to reopen a run.",
                )
            })?
        };
        path.canonicalize().map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                error("unknownRun", "Unknown run ID in the circuit directory")
            } else {
                io_error(err)
            }
        })
    }

    /// Runs of a circuit folder, newest first. Completed runs add the rows, time
    /// range and signals of their result, read from its header. Runs with missing
    /// or damaged final waveforms are omitted. This is polled while the start
    /// screen is shown, so it does not compare the runs.
    pub fn list(&mut self, directory: &Path) -> Response {
        // Match the folder keys used by circuit_file, including Windows verbatim paths.
        let canonical = directory.canonicalize();
        let mut runs = Vec::new();
        for root in circuit_roots(canonical.as_deref().unwrap_or(directory))? {
            runs.extend(read_runs(&root, None, &mut self.snapshots)?);
        }
        runs.sort_by(newest_first);
        for (_, _, run) in &mut runs {
            run.as_object_mut().expect("run object").remove("previous");
        }
        Ok(listed(runs))
    }

    /// Runs of a circuit file with what each changed (see `list_circuit`).
    /// Snapshots already read in this session are not read again.
    pub fn list_circuit(&mut self, file: &Path) -> Response {
        list_circuit(file, &mut self.snapshots)
    }

    /// The status of the last run of a circuit file, or null, without the runs of a set (see
    /// [`history::grouped`]). It is the first of the others in `list_circuit`. Screens poll
    /// this to notice a run started elsewhere, so it reads the record of each run once and
    /// then one status, and no snapshot or waveform.
    pub fn latest(&mut self, file: &Path) -> Response {
        let (root, circuit) = circuit_file(file)?;
        let folders: HashMap<_, _> = run_folders(&root)?.into_iter().collect();
        self.started
            .retain(|path, _| path.parent() != Some(&root) || folders.contains_key(path));
        let mut runs = Vec::new();
        for (path, id) in folders {
            let started = match self.started.get(&path) {
                Some(started) => *started,
                None => {
                    let started = if history::grouped(&path).map_err(io_error)? {
                        None
                    } else {
                        match listed_status(&path) {
                            Ok(status) => same_circuit(&root, &circuit, &status.circuit)
                                .then_some(status.started_at),
                            Err(_) if status_removed(&path) => continue,
                            Err(err) => return Err(err),
                        }
                    };
                    self.started.insert(path.clone(), started);
                    started
                }
            };
            runs.extend(started.map(|started| (started, id, path)));
        }
        runs.sort_by(newest_first);
        for (_, _, path) in runs {
            let status = match listed_status(&path) {
                Ok(status) => status,
                Err(_) if status_removed(&path) => continue,
                Err(err) => return Err(err),
            };
            let ended = !matches!(status.state, State::Running | State::Stopping);
            let mut run = json!(status);
            // Nothing writes the status after the run ended.
            if ended
                && let Ok(modified) =
                    fs::metadata(path.join(STATUS)).and_then(|meta| meta.modified())
            {
                run["endedAt"] = json!(unix_ms(modified));
            }
            return Ok(ok(json!({ "run": run })));
        }
        Ok(ok(json!({ "run": null })))
    }

    /// How each run of a circuit file differs from `document`, or from the saved file.
    pub fn compare(&mut self, file: &Path, document: Option<Document>) -> Response {
        let document = match document {
            Some(document) => document,
            None => circuit::open(file).map_err(|err| json!(err))?.document,
        };
        history::compare(file, &document, &mut self.snapshots)
    }

    /// Deletes a run folder. The cached waveform is held in memory, not as an open
    /// file, so a run shown in this session can be deleted.
    pub fn delete(&mut self, path: PathBuf) -> Response {
        if self.wave.as_ref().is_some_and(|cached| cached.path == path) {
            self.wave = None;
        }
        delete(&path)
    }

    /// Removes confirmed runs of a circuit (see [`storage::clear`]).
    pub fn clear(
        &mut self,
        file: &Path,
        confirmed: &[storage::Confirmed],
        keep_last: bool,
    ) -> Response {
        let result = storage::clear(file, confirmed, keep_last);
        if self
            .wave
            .as_ref()
            .is_some_and(|cached| !cached.path.exists())
        {
            self.wave = None;
        }
        result
    }

    pub fn wave(
        &mut self,
        path: PathBuf,
        channels: &[String],
        from: f64,
        to: f64,
        pixels: u32,
    ) -> Result<WaveView<'_>, Value> {
        let WaveSource { wave, complete, .. } = self.waveform(path)?;
        let written_time = wave.last_time();
        let view = wave
            .view(channels, from, to, pixels)
            .map_err(|err| wave_request_error(wave.channels(), err))?;
        Ok(WaveView {
            written_time,
            complete,
            view,
        })
    }

    pub fn measure(
        &mut self,
        path: PathBuf,
        channels: &[String],
        from: f64,
        to: f64,
        frequency_hz: Option<f64>,
    ) -> Result<WaveMeasurement<'_>, Value> {
        let WaveSource { wave, complete, .. } = self.waveform(path)?;
        let written_time = wave.last_time();
        let measurement = measure_waveform(&wave, channels, from, to, frequency_hz)?;
        Ok(WaveMeasurement {
            written_time,
            complete,
            measurement,
        })
    }

    /// The waveform of a run folder or a file, along with whether the run
    /// reached the end of its simulation (or a file was given directly). Final indexes
    /// stay in memory while the file stamp matches; in-progress runs append
    /// newly flushed rows incrementally.
    pub fn waveform(&mut self, path: PathBuf) -> Result<WaveSource<'_>, Value> {
        if path.is_file() {
            return self.complete_waveform(path.clone(), &path, None);
        }
        let status = recover_run(&path)?;
        self.run_waveform(path, status)
    }

    fn run_waveform(&mut self, path: PathBuf, mut status: Status) -> Result<WaveSource<'_>, Value> {
        while matches!(status.state, State::Running | State::Stopping) {
            let Some(written_time) = status.written_time else {
                if self.wave.as_ref().is_some_and(|cached| cached.path == path) {
                    self.wave = None;
                }
                return Err(error(
                    "waveformNotReady",
                    "Waveform data has not been written yet",
                ));
            };
            // AC retries replace the staged file at the same path. A reader
            // can miss the entire interval with no published rows.
            let attempt = Some((status.revision.clone(), status.output_start));
            let index = self
                .wave
                .take()
                .filter(|cache| cache.path == path && cache.attempt == attempt)
                .map(|cache| cache.wave)
                .unwrap_or_default();
            let result = index.open_partial(&path.join(STAGED), written_time);
            // A restart or final publication can race even a successful open.
            // Check after indexing, without holding the control lock over I/O.
            let latest = match &result {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                    ) =>
                {
                    recover_run(&path)?
                }
                _ => read_status(&path)?,
            };
            if latest.revision != status.revision
                || latest.output_start != status.output_start
                || !matches!(latest.state, State::Running | State::Stopping)
            {
                status = latest;
                continue;
            }
            let published = result.map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    error("waveformNotReady", "Waveform data has not been written yet")
                } else {
                    io_error(err)
                }
            })?;
            let cache = self.wave.insert(CachedWave {
                path,
                attempt,
                wave: Default::default(),
            });
            return Ok(WaveSource::new(
                published.cache_in(&mut cache.wave),
                Some(status),
            ));
        }
        if status.has_final_wave() {
            let result = path.join(RESULT);
            return self.complete_waveform(path, &result, Some(status));
        }
        if self.wave.as_ref().is_some_and(|cached| cached.path == path) {
            self.wave = None;
        }
        Err(run_not_completed())
    }

    fn complete_waveform(
        &mut self,
        key: PathBuf,
        result: &Path,
        status: Option<Status>,
    ) -> Result<WaveSource<'_>, Value> {
        let cache = self.wave.get_or_insert_with(|| CachedWave {
            path: key.clone(),
            attempt: None,
            wave: Default::default(),
        });
        cache.path = key;
        cache.attempt = None;
        Ok(WaveSource::new(
            cache
                .wave
                .open(result)
                .map_err(|err| file_error(result, err))?,
            status,
        ))
    }
}

/// Rows, time range and signals of a waveform file, read from its header.
pub fn wave_info(file: &Path) -> Response {
    let summary = waves::summary(file).map_err(|err| file_error(file, err))?;
    let mut info = json!({
        "rows": summary.rows,
        "timeRange": summary.time_range,
        "channels": summary.channels,
    });
    if file
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case(RESULT))
        && let Some(path) = file.parent()
        && let Ok(status) = managed_status(path)
    {
        info["circuit"] = json!(status.circuit);
    }
    Ok(ok(info))
}

fn measure_waveform<'a>(
    wave: &waves::Recording<'a>,
    channels: &[String],
    from: f64,
    to: f64,
    frequency_hz: Option<f64>,
) -> Result<waves::Measurement<'a>, Value> {
    wave.measure_with_frequency(channels, from, to, frequency_hz)
        .map_err(|err| wave_request_error(wave.channels(), err))
}

pub fn wave_request_error(channels: &[waves::Channel], err: io::Error) -> Value {
    if err.kind() != io::ErrorKind::InvalidData {
        return io_error(err);
    }
    let mut response = error("invalidWaveRequest", err.to_string());
    if let Some(channel) = err
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<waves::UnknownChannel>())
    {
        response["channel"] = json!(channel.0);
        response["availableChannels"] = json!(
            channels
                .iter()
                .map(|channel| &channel.name)
                .collect::<Vec<_>>()
        );
    }
    response
}

impl Drop for Runs {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        batch::Jobs::stop_all(&self.batches, &self.ac_sweeps, &self.steps, &self.maps);
        for watcher in self.supervisors.drain(..) {
            let _ = watcher.join();
        }
    }
}

// The existing owner pipe gates the supervisor before _solve, then carries
// EOF as before. Never block serve on a slot or on child termination.
fn watch_supervisor(
    mut child: Child,
    path: &Path,
    closed: &AtomicBool,
    mut slot: Option<compute::Slot<'_>>,
) {
    let mut sent = false;
    while !closed.load(Ordering::Acquire) {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        if !sent {
            if slot.is_none() {
                if !matches!(read_status(path), Ok(s) if s.state == State::Running) {
                    break;
                }
                slot = compute::OWNER.try_single();
            }
            if slot.is_some() {
                if child.stdin.as_mut().unwrap().write_all(&[1]).is_err() {
                    break;
                }
                sent = true;
            }
        }
        thread::sleep(POLL);
    }
    drop(child.stdin.take());
    let _ = child.wait();
}

pub fn start_file(path: &OsStr) -> Response {
    let path = Path::new(path);
    let path = path.canonicalize().map_err(|err| file_error(path, err))?;
    let opened = circuit::open(&path).map_err(|err| json!(err))?;
    let (response, _) = admit(&path, &opened.document, &opened.revision, None, false)?;
    Ok(response)
}

fn child_command(mode: &str) -> Result<Command, Value> {
    let mut command = Command::new(std::env::current_exe().map_err(io_error)?);
    command
        .arg(mode)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        prevent_pipe_inheritance().map_err(io_error)?;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    Ok(command)
}

#[cfg(windows)]
fn prevent_pipe_inheritance() -> io::Result<()> {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> Handle;
        fn GetFileType(handle: Handle) -> u32;
        fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
    }
    const PIPE: u32 = 3;
    const INHERIT: u32 = 1;
    // Windows can inherit the launcher pipes even when the child uses
    // redirected stdio. Command still passes its explicitly configured pipes.
    for which in [-10_i32, -11, -12] {
        // These calls only inspect or change this process's standard handles.
        unsafe {
            let handle = GetStdHandle(which as u32);
            if GetFileType(handle) == PIPE && SetHandleInformation(handle, INHERIT, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

/// Admits a run of `document`, saved as the circuit `file`, into the `runs`
/// folder next to it, then removes the circuit's oldest runs over the limits.
fn admit(
    file: &Path,
    document: &Document,
    expected_revision: &str,
    session: Option<&RunIds>,
    defer_prune: bool,
) -> Result<(Value, Child), Value> {
    let revision = circuit::check_revision(document, expected_revision).map_err(|e| json!(e))?;
    let flat = validated_run(document)?;
    let group = RunGroup::acquire(file)?;
    let root = &group.root;
    let circuit = group.circuit.as_str();
    let mut command = child_command("_supervise")?;
    let _admission = admission_lock(root)?;
    let (path, mut status) =
        group.admit_with_case(session, document, flat.numeric(), revision, None)?;
    command.arg(&path);
    if session.is_some() {
        command.arg("--owned").stdin(Stdio::piped());
    }
    let launch = (|| {
        let child = command
            .spawn()
            .map_err(|err| file_error(Path::new(command.get_program()), err))?;
        let reservation = Reservation {
            run_id: status.run_id.clone(),
            supervisor_pid: child.id(),
        };
        if let Err(err) = replace_json(root, &starting(circuit), &reservation) {
            drop(Worker(child));
            return Err(io_error(err));
        }
        Ok::<_, Value>(child)
    })();
    let child = match launch {
        Ok(child) => child,
        Err(cause) => {
            status.state = State::Failed;
            status.error = Some(cause.clone());
            write_status(&path, &status).map_err(io_error)?;
            return Err(cause);
        }
    };
    // A queued start needs its ID and snapshot for status/stop. Defer
    // eviction until final publication, including cancellation in the queue.
    let pruned = if defer_prune {
        Vec::new()
    } else {
        prune(root, circuit, &status.run_id, KEEP_BYTES)
    };
    let response = json!({
        "ok": true, "runId": status.run_id, "revision": status.revision,
        "simulationRevision": status.simulation_revision,
        "state": status.state, "runDirectory": path, "pruned": pruned,
    });
    drop(group);
    Ok((response, child))
}

fn validated_run(document: &Document) -> Result<std::borrow::Cow<'_, Document>, Value> {
    let flat = document.flatten().map_err(|err| json!(err))?;
    solver::validate_probe_reference(flat.numeric()).map_err(|err| json!(err))?;
    Ok(flat)
}

/// One exclusive lease per source file, shared by all cases of one batch.
/// Standalone runs transfer ownership to their supervisor via the reservation.
struct RunGroup {
    root: PathBuf,
    scratch: Option<MapScratch>,
    circuit: String,
    _active: File,
}

// A private run namespace keeps the usual solver, stop and retry protocol
// without allocating IDs or consuming retention slots in the user's runs.
struct MapScratch(PathBuf);

impl Drop for MapScratch {
    fn drop(&mut self) {
        // Also covers partial admissions, errors and a disconnected client.
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("Could not clean up map workspace: {e}");
        }
    }
}

impl RunGroup {
    fn temporary(mut self) -> Result<Self, Value> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = self
            .root
            .join(format!(".map-{}-{stamp}", std::process::id()));
        fs::create_dir(&path).map_err(io_error)?;
        self.scratch = Some(MapScratch(path));
        Ok(self)
    }

    fn run_root(&self) -> &Path {
        self.scratch.as_ref().map_or(&self.root, |s| &s.0)
    }

    fn acquire(file: &Path) -> Result<Self, Value> {
        let (root, circuit) = circuit_file(file)?;
        if root.to_str().is_none() {
            return Err(error(
                "invalidRequest",
                "Run directory must be valid Unicode",
            ));
        }

        fs::create_dir_all(&root).map_err(io_error)?;
        // Reject a folder the supervisor would refuse before admission can prune.
        let resolved = root.canonicalize().map_err(io_error)?;
        if !matches_circuit_folder(&resolved, &circuit) {
            return Err(error(
                "runFolderMismatch",
                "회로의 결과 폴더가 이름이 다른 폴더에 연결되어 있습니다. 대신 runs 폴더 전체를 연결하세요.",
            ));
        }
        let _admission = admission_lock(&root)?;
        let _active = active_lock(&root, &circuit)?;
        check_reservation(&root, &circuit)?;

        Ok(Self {
            root,
            circuit,
            scratch: None,
            _active,
        })
    }

    // Caller holds admission.lock through allocation and status publication.
    fn admit_with_case(
        &self,
        session: Option<&RunIds>,
        document: &Document,
        numeric: &Document,
        revision: String,
        case: Option<(Value, Option<&Document>)>,
    ) -> Result<(PathBuf, Status), Value> {
        let root = self.run_root();
        let circuit = self.circuit.as_str();
        let started = SystemTime::now();
        // Map scratch rows have private IDs and never expose a runDirectory.
        let session = session.filter(|_| self.scratch.is_none());
        let (path, run_id, previous) =
            create_run(root, started, circuit, session).map_err(io_error)?;
        circuit::save(&path.join(SNAPSHOT), document, SaveMode::New).map_err(|err| json!(err))?;
        if let Some((mut record, base)) = case {
            if let Some(base) = base {
                circuit::save(&path.join("base.litzsim"), base, SaveMode::New)
                    .map_err(|err| json!(err))?;
            }
            record["resolvedParameters"] =
                json!(numeric.evaluated_parameters().resolved_parameters);
            replace_json(&path, "case.json", &record).map_err(io_error)?;
        }
        File::create_new(path.join(CONTROL)).map_err(io_error)?;
        let status = Status {
            run_id,
            circuit: circuit.into(),
            started_at: unix_ms(started),
            revision,
            simulation_revision: Some(document.simulation_revision()),
            build: None,
            previous,
            state: State::Running,
            simulated_time: 0.0,
            written_time: None,
            stop_time: document.stop_time_s(),
            output_start: document.output_start_s(),
            solver_pid: None,
            warnings: solver::warnings(numeric),
            integration_step: solver::integration_step(numeric).ok(),
            time_step_formula: document
                .interval_formulas()
                .find(|(key, _)| *key == "timeStep_s")
                .map(|(_, text)| text.to_owned()),
            limits: None,
            recording: None,
            solver_thread_cycles: None,
            owner_closed: false,
            error: None,
        };
        write_status(&path, &status).map_err(io_error)?;
        Ok((path, status))
    }
}

// Keep ordinary stems verbatim. The CLI can open other file extensions,
// so escape the entire file name (including its extension) when needed.
// Escape the escape spelling itself to keep this mapping one-to-one.
fn circuit_folder(name: &str) -> String {
    if let Some((stem, ext)) = name.rsplit_once('.')
        && (ext == "litzsim" || cfg!(windows) && ext.eq_ignore_ascii_case("litzsim"))
        && !stem.is_empty()
        && !stem.ends_with(['.', ' '])
        && !(stem.starts_with('~') && stem.ends_with('~'))
    {
        return stem.to_owned();
    }
    format!("~{name}~")
}

// Check the resolved directory, not the name of a junction pointing to it.
fn matches_circuit_folder(resolved_root: &Path, circuit: &str) -> bool {
    same_entry(resolved_root, &circuit_folder(circuit))
}

// Let the file system resolve case differences. Never interpret a recorded
// name as a path or follow a sibling link to another circuit.
fn same_entry(path: &Path, name: &str) -> bool {
    if path.file_name() == Some(OsStr::new(name)) {
        return true;
    }
    if Path::new(name).file_name() != Some(OsStr::new(name)) {
        return false;
    }
    let other = path.with_file_name(name);
    path.symlink_metadata().is_ok_and(|m| !m.is_symlink())
        && other.symlink_metadata().is_ok_and(|m| !m.is_symlink())
        && matches!((path.canonicalize(), other.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn same_circuit(root: &Path, circuit: &str, recorded: &str) -> bool {
    if circuit == recorded {
        return true;
    }
    // The extension is absent from the run folder. On a case-sensitive
    // volume even two extensions differing only in case can be distinct.
    let folder = circuit_folder(recorded);
    if folder != circuit_folder(circuit) {
        return same_entry(root, &folder);
    }
    root.parent().and_then(Path::parent).is_some_and(|dir| {
        Path::new(circuit).file_name() == Some(OsStr::new(circuit))
            && same_entry(&dir.join(circuit), recorded)
    })
}

// A job can outlive a rename of its source. Use the admitted path even
// when the source no longer exists.
fn circuit_root(file: &Path) -> Result<PathBuf, Value> {
    let name = file
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| error("invalidRequest", "Expected a circuit file name"))?;
    Ok(file
        .parent()
        .expect("file parent")
        .join("runs")
        .join(circuit_folder(name)))
}

/// The run root and file name of a saved circuit file.
fn circuit_file(file: &Path) -> Result<(PathBuf, String), Value> {
    let file = file.canonicalize().map_err(|err| file_error(file, err))?;
    if !file.is_file() {
        return Err(error("invalidRequest", "Expected a saved circuit file"));
    }
    let root = circuit_root(&file)?;
    let name = file
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| error("invalidRequest", "Circuit file name must be valid Unicode"))?;
    Ok((root, name.into()))
}

/// Whether the user keeps the run by pinning or naming it. A name that cannot be
/// read still counts: removing the run could not be undone.
fn kept(path: &Path) -> bool {
    [PINNED, LABEL]
        .iter()
        .any(|mark| !matches!(path.join(mark).try_exists(), Ok(false)))
}

/// Whether runs were started from inside a run folder, such as from its snapshot.
/// A link or anything unreadable of that name counts, as its contents are unknown.
fn holds_runs(path: &Path) -> bool {
    !matches!(path.join("runs").symlink_metadata(), Err(err) if err.kind() == io::ErrorKind::NotFound)
}

/// Removes the circuit's oldest runs to meet the count and size limits, which
/// leave out kept runs and runs containing other results. The caller holds the
/// admission lock, as pinning and naming do, so marks stay stable. The new run and
/// runs in progress count but stay. A run whose status lock another owner holds
/// is left out of the pass without waiting. It, folders in use and `*.deleting`
/// folders are retried at later admissions and completions.
fn prune(root: &Path, circuit: &str, current_id: &str, max_bytes: u64) -> Vec<String> {
    prune_except(root, circuit, current_id, max_bytes, |_, _| false)
}

fn prune_except(
    root: &Path,
    circuit: &str,
    current_id: &str,
    max_bytes: u64,
    mut protected: impl FnMut(&Path, bool) -> bool,
) -> Vec<String> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let current = root.join(current_id);
    let (slots, bytes) = if kept(&current) || holds_runs(&current) {
        (KEEP, Some(0))
    } else {
        (KEEP - 1, directory_size(&current).ok())
    };
    let mut runs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(run_id) = id.strip_suffix(DELETING) {
            finish_deletion(&path, run_id);
            continue;
        }
        if id == current_id || !valid_run_id(&id) || kept(&path) || holds_runs(&path) {
            continue;
        }
        // A finishing run prunes with its own status locked, and the owner of
        // another run's lock may be stalled. Leave a locked run to a later pass.
        let Ok(Some(status)) = try_read_status(&path) else {
            continue;
        };
        if same_circuit(root, circuit, &status.circuit) {
            runs.push((
                status.started_at,
                id,
                (status.state, directory_size(&path).ok()),
            ));
        }
    }
    runs.sort_by(newest_first);
    // If a size is unavailable, still enforce the count. The next pass can retry the size check.
    let mut total = bytes.and_then(|bytes| {
        runs.iter()
            .try_fold(bytes, |total, (_, _, (_, size))| Some(total + (*size)?))
    });
    runs.into_iter()
        .enumerate()
        .rev()
        .filter_map(|(index, (_, id, (state, size)))| {
            if index < slots && total.is_none_or(|bytes| bytes <= max_bytes) {
                return None;
            }
            // The batch takes progress on the first eviction check. Keep
            // all status reads above this loop, before that lock is taken.
            let running = matches!(state, State::Running | State::Stopping);
            if protected(&root.join(&id), running) {
                // Defer this eviction until measurement. Do not evict a
                // newer result in its place just because it finished first.
                total = total.zip(size).map(|(bytes, size)| bytes - size);
                return None;
            }
            if running {
                return None;
            }
            // A locked folder still occupies its eviction slot. Defer its
            // bytes too, so a failed rename never displaces a newer run.
            total = total.zip(size).map(|(bytes, size)| bytes - size);
            remove_run(root, &id, None).ok()?;
            Some(id)
        })
        .collect()
}

fn directory_size(path: &Path) -> io::Result<u64> {
    let mut bytes = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            // A running solver may rename a staged file during the scan.
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if metadata.is_file() {
            bytes += metadata.len();
        } else if metadata.is_dir() {
            bytes += directory_size(&entry.path())?;
        }
    }
    Ok(bytes)
}

fn newest_first<T>(a: &(f64, String, T), b: &(f64, String, T)) -> std::cmp::Ordering {
    b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1))
}

#[derive(Debug)]
enum RemovalError {
    Nested,
    Io(io::Error),
}

impl From<io::Error> for RemovalError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Moves the run out of the listing, then deletes it. On Windows the rename
/// fails while any file in the folder is open, so nothing is deleted then.
/// With `confirmed` only the folder of that identity goes. A snapshot can
/// start its own runs without taking the outer circuit's admission lock.
fn remove_run(root: &Path, id: &str, confirmed: Option<&str>) -> Result<(), RemovalError> {
    let source = root.join(id);
    let identity = {
        let directory = deletion_identity::open(&source)?;
        check_deletion_status(&source, id, false)?;
        deletion_identity::identity(&directory)?
    };
    if confirmed.is_some_and(|confirmed| confirmed != identity) {
        return Err(io::Error::other("run directory was replaced").into());
    }
    let trash = root.join(format!("{id}{DELETING}"));
    // Reserve an empty destination exclusively, even on systems where rename
    // can replace an existing directory. Never adopt a previous destination.
    fs::create_dir(&trash)?;
    let marker = trash.join(DELETE_MARKER);
    let mut file = File::create_new(&marker).inspect_err(|_| {
        let _ = fs::remove_dir(&trash);
    })?;
    let written = file.write_all(format!("{id}\n{identity}").as_bytes());
    drop(file);
    let moved = (|| {
        written?;
        if holds_runs(&source) {
            return Err(RemovalError::Nested);
        }
        fs::rename(&source, trash.join(DELETE_PAYLOAD))?;
        Ok(())
    })();
    if let Err(err) = moved {
        let _ = fs::remove_file(marker);
        let _ = fs::remove_dir(&trash);
        return Err(err);
    }
    // The run has left the listing. Cleanup can resume on the next pass.
    finish_deletion(&trash, id);
    Ok(())
}

fn finish_deletion(trash: &Path, id: &str) {
    if let Err(err) = remove_marked_run(trash, id) {
        eprintln!(
            "warning: kept {}. Check its contents before removing it manually: {err}",
            trash.display()
        );
    }
}

fn check_deletion_status(path: &Path, id: &str, resuming: bool) -> io::Result<()> {
    let file = path.join(STATUS);
    match file.symlink_metadata() {
        Err(err) if resuming && err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
        Ok(meta) if meta.is_file() && read_json::<Status>(&file)?.run_id == id => Ok(()),
        Ok(_) => Err(io::Error::other("unexpected run status during deletion")),
    }
}

/// The marker is outside the payload so it survives a partial deletion.
fn remove_marked_run(trash: &Path, id: &str) -> io::Result<()> {
    if !valid_run_id(id) {
        return Err(io::Error::other("unexpected deletion directory"));
    }
    let parent = deletion_identity::open(trash)?;
    let base = deletion_path(trash, &parent);
    let marker = base.join(DELETE_MARKER);
    let meta = marker.symlink_metadata()?;
    // A newline, up to 16 volume digits, a dash and up to 32 file ID digits.
    if !meta.is_file() || meta.len() > id.len() as u64 + 50 {
        return Err(io::Error::other("unconfirmed LitzSim deletion"));
    }
    let record = fs::read_to_string(&marker)?;
    let expected = record
        .strip_prefix(id)
        .and_then(|s| s.strip_prefix('\n'))
        .filter(|s| {
            s.split_once('-').is_some_and(|(volume, file)| {
                u64::from_str_radix(volume, 16).is_ok() && u128::from_str_radix(file, 16).is_ok()
            })
        })
        .ok_or_else(|| io::Error::other("missing deletion identity"))?;
    #[cfg(test)]
    if let Some(after_check) = ON_DELETE_CHECK.take() {
        after_check();
    }
    let payload = base.join(DELETE_PAYLOAD);
    match deletion_identity::open(&payload) {
        Ok(directory) => {
            if deletion_identity::identity(&directory)? != expected {
                return Err(io::Error::other("deletion directory was replaced"));
            }
            let path = deletion_path(&payload, &directory);
            check_deletion_status(&path, id, true)?;
            // Also cover a snapshot started across the rename or during an interruption.
            if holds_runs(&path) {
                return Err(io::Error::other("run directory holds other runs"));
            }
            // Never reopen the checked directory for recursive removal.
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    fs::remove_dir_all(entry.path())?;
                } else {
                    fs::remove_file(entry.path())?;
                }
            }
            remove_empty_directory(&payload, directory)?;
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => (),
        Err(err) => return Err(err),
    }
    fs::remove_file(marker)?;
    remove_empty_directory(trash, parent)
}

// Windows denies a rename through the open handle.
#[cfg(windows)]
fn deletion_path(path: &Path, _directory: &File) -> PathBuf {
    path.to_owned()
}

// On Unix use the descriptor for child lookups even if the name is reused.
#[cfg(unix)]
fn deletion_path(_path: &Path, directory: &File) -> PathBuf {
    use std::os::fd::AsRawFd;
    let root = if cfg!(target_os = "linux") {
        "/proc/self/fd"
    } else {
        "/dev/fd"
    };
    Path::new(root).join(directory.as_raw_fd().to_string())
}

#[cfg(windows)]
fn remove_empty_directory(_path: &Path, directory: File) -> io::Result<()> {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(handle: RawHandle, class: u32, info: &u8, size: u32) -> i32;
    }
    // FileDispositionInfo (4) marks only this empty directory for deletion
    // on close, without releasing the rename guard and reopening by name.
    if unsafe { SetFileInformationByHandle(directory.as_raw_handle(), 4, &1, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn remove_empty_directory(path: &Path, directory: File) -> io::Result<()> {
    if deletion_identity::identity(&directory)?
        != deletion_identity::identity(&deletion_identity::open(path)?)?
    {
        return Err(io::Error::other("deletion directory was replaced"));
    }
    fs::remove_dir(path)
}

/// The circuit root and ID of a run folder; locks it against automatic pruning.
fn run_entry(path: &Path) -> Result<(PathBuf, String, File), Value> {
    let path = path.canonicalize().map_err(io_error)?;
    let id = path
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|id| valid_run_id(id))
        .ok_or_else(|| error("invalidRequest", "Expected a run directory"))?
        .to_owned();
    let root = path.parent().expect("run parent").to_path_buf();
    let admission = admission_lock(&root)?;
    Ok((root, id, admission))
}

/// Pins a run so automatic pruning never removes it, or removes the pin. The mark is an
/// empty `pinned` file in the run folder.
pub fn pin(path: &Path, pinned: bool) -> Response {
    let status = managed_status(path)?;
    let (root, id, _admission) = run_entry(path)?;
    let mark = root.join(&id).join(PINNED);
    let result = if pinned {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(mark)
            .map(drop)
    } else {
        match fs::remove_file(mark) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    };
    result.map_err(io_error)?;
    Ok(ok(json!({ "runId": status.run_id, "pinned": pinned })))
}

/// Names a run, or removes its name if `name` is blank. The name is a file of its
/// own, replaced in one step, so an interrupted write cannot damage the run.
pub fn name(path: &Path, name: &str) -> Response {
    let name = name.trim();
    if !valid_name(name) {
        return Err(error(
            "invalidRequest",
            format!("A run name is one line of at most {MAX_NAME} characters"),
        ));
    }
    let status = managed_status(path)?;
    let (root, id, _admission) = run_entry(path)?;
    let label = root.join(&id).join(LABEL);
    if name.is_empty() {
        match fs::remove_file(label) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    } else {
        circuit::write_export(&label, json!({ "name": name }).to_string().as_bytes())
    }
    .map_err(io_error)?;
    let name = (!name.is_empty()).then_some(name);
    Ok(ok(json!({ "runId": status.run_id, "name": name })))
}

fn valid_name(name: &str) -> bool {
    name.chars().count() <= MAX_NAME && !name.contains(char::is_control)
}

/// The run's name. An unreadable label only loses the name.
fn run_name(path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Label {
        name: String,
    }
    read_json::<Label>(&path.join(LABEL))
        .ok()
        .map(|label| label.name)
        .filter(|name| !name.trim().is_empty() && valid_name(name))
}

/// Deletes a finished run folder, even if it is pinned or named.
pub fn delete(path: &Path) -> Response {
    // Settle a run whose supervisor died before checking its state.
    let status = recover_run(path)?;
    let (root, id, _admission) = run_entry(path)?;
    if matches!(read_status(path)?.state, State::Running | State::Stopping) {
        return Err(error("runInProgress", "Stop the run before deleting it"));
    }
    remove_run(&root, &id, None).map_err(|err| deletion_error(&id, err))?;
    Ok(ok(json!({ "runId": status.run_id })))
}

fn deletion_error(id: &str, err: RemovalError) -> Value {
    let RemovalError::Io(err) = err else {
        return error(
            "runHoldsRuns",
            "실행 폴더 안에 따로 실행한 결과가 있어 삭제할 수 없습니다. 안쪽 실행이 모두 끝났고 필요한 결과가 없다면 안쪽 runs 폴더를 지운 뒤 다시 시도하세요.",
        );
    };
    if err.kind() == io::ErrorKind::AlreadyExists {
        return error(
            "runInUse",
            format!("Run {id} was not deleted. Check the existing {id}{DELETING} first."),
        );
    }
    error(
        "runInUse",
        format!("Run {id} was not deleted. Close programs using its files and retry: {err}"),
    )
}

fn check_reservation(root: &Path, circuit: &str) -> Result<(), Value> {
    if let Some(reservation) = read_reservation(root, circuit)? {
        if supervisor_alive(reservation.supervisor_pid).map_err(io_error)? {
            return Err(run_in_progress());
        }
        clear_dead_reservation(root, circuit, reservation, true)?;
    }
    Ok(())
}

fn read_reservation(root: &Path, circuit: &str) -> Result<Option<Reservation>, Value> {
    match read_json(&root.join(starting(circuit))) {
        Ok(reservation) => Ok(Some(reservation)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_error(err)),
    }
}

fn clear_dead_reservation(
    root: &Path,
    circuit: &str,
    reservation: Reservation,
    wait: bool,
) -> Result<(), Value> {
    if !valid_run_id(&reservation.run_id) {
        return Err(error("invalidRequest", "Invalid run admission ID"));
    }
    let path = root.join(reservation.run_id);
    let Some(_control) = recovery_control(&path, wait)? else {
        return Ok(());
    };
    let mut status = published_status(&path)?;
    status.state = State::Failed;
    status.written_time = None;
    status.error = Some(error(
        "supervisorExited",
        "Run supervisor exited during startup",
    ));
    write_status(&path, &status).map_err(io_error)?;
    cleanup_staged(&path);
    fs::remove_file(root.join(starting(circuit))).map_err(io_error)
}

fn valid_run_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-')
}

#[cfg(windows)]
fn supervisor_alive(pid: u32) -> io::Result<bool> {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
    }
    // Open a synchronization-only handle and poll the process without waiting.
    unsafe {
        let handle = OpenProcess(0x0010_0000, 0, pid);
        if handle.is_null() {
            return match io::Error::last_os_error() {
                err if err.raw_os_error() == Some(87) => Ok(false),
                err if err.kind() == io::ErrorKind::PermissionDenied => Ok(true),
                err => Err(err),
            };
        }
        let state = WaitForSingleObject(handle, 0);
        let wait_error = io::Error::last_os_error();
        CloseHandle(handle);
        match state {
            0 => Ok(false),
            258 => Ok(true),
            _ => Err(wait_error),
        }
    }
}

#[cfg(unix)]
fn supervisor_alive(pid: u32) -> io::Result<bool> {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    let pid = i32::try_from(pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid supervisor PID"))?;
    // Signal zero checks process existence without delivering a signal.
    if unsafe { kill(pid, 0) } == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    match err.kind() {
        io::ErrorKind::PermissionDenied => Ok(true),
        io::ErrorKind::NotFound => Ok(false),
        _ if err.raw_os_error() == Some(3) => Ok(false), // ESRCH
        _ => Err(err),
    }
}

#[cfg(test)]
thread_local! {
    static ON_DELETE_CHECK: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static ON_ADMISSION_WAIT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static ON_STATUS_WAIT: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
    static ON_STATUS_RETRY: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

fn admission_lock(root: &Path) -> Result<File, Value> {
    let lock = folder_lock(root, ADMISSION)?;
    #[cfg(test)]
    if let Some(on_wait) = ON_ADMISSION_WAIT.take() {
        assert!(matches!(lock.try_lock(), Err(TryLockError::WouldBlock)));
        on_wait();
    }
    lock.lock().map_err(io_error)?;
    Ok(lock)
}

/// The lock that keeps a second run of the circuit file from starting. Runs of
/// other circuit files in the same folder take their own.
fn active_lock(root: &Path, circuit: &str) -> Result<File, Value> {
    try_folder_lock(root, &active(circuit))?.ok_or_else(run_in_progress)
}

fn active(circuit: &str) -> String {
    format!("{circuit}{ACTIVE}")
}

fn starting(circuit: &str) -> String {
    format!("{circuit}{STARTING}")
}

fn try_folder_lock(root: &Path, name: &str) -> Result<Option<File>, Value> {
    let lock = folder_lock(root, name)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(io_error(err)),
    }
}

fn folder_lock(root: &Path, name: &str) -> Result<File, Value> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(name))
        .map_err(io_error)
}

fn run_in_progress() -> Value {
    error(
        "runInProgress",
        "A run of this circuit file is already active",
    )
}

pub fn supervise(path: &Path, owned: bool) -> Result<(), Value> {
    let root = path
        .parent()
        .ok_or_else(|| error("invalidRequest", "Expected a run directory"))?;
    let circuit = managed_status(path)?.circuit;
    let admission = admission_lock(root)?;
    let active = active_lock(root, &circuit)?;
    let reservation = root.join(starting(&circuit));
    let reserved: Reservation = read_json(&reservation).map_err(io_error)?;
    if path.file_name() != Some(OsStr::new(&reserved.run_id))
        || reserved.supervisor_pid != std::process::id()
    {
        return Err(error(
            "invalidRequest",
            "Run has no matching admission reservation",
        ));
    }
    // From here the supervisor holds the OS lease until the terminal status is visible.
    fs::remove_file(reservation).map_err(io_error)?;
    drop(admission);

    let owner_closed = if owned {
        if io::stdin().read_exact(&mut [0]).is_err() {
            stop_running(path, true)?;
            return finish_run(path, root, active, Ok(None), KEEP_BYTES);
        }
        watch_eof(io::stdin())
    } else {
        Arc::default()
    };
    let exit = supervise_solver(path, &owner_closed, owned);
    finish_run(path, root, active, exit, KEEP_BYTES)
}

fn finish_run(
    path: &Path,
    root: &Path,
    active: File,
    exit: Result<Option<ExitStatus>, Value>,
    max_bytes: u64,
) -> Result<(), Value> {
    // Take the locks in admission order. A single-run status query waits for
    // pruning, but listings and comparisons can see completion before it ends.
    let admission = admission_lock(root).ok();
    let (status, _control) = publish_run(path, exit)?;
    if admission.is_some() {
        prune(root, &status.circuit, &status.run_id, max_bytes);
    }
    drop(active);
    Ok(())
}

fn publish_run(
    path: &Path,
    exit: Result<Option<ExitStatus>, Value>,
) -> Result<(Status, File), Value> {
    publish_result(path, |stopping| {
        let exit = exit?;
        if !stopping
            && let Some(exit) = exit
            && !exit.success()
        {
            return Err(read_json(&path.join(WORKER_ERROR))
                .unwrap_or_else(|_| error("solverExited", format!("Solver exited with {exit}"))));
        }
        Ok(())
    })
}

fn publish_result(
    path: &Path,
    result: impl FnOnce(bool) -> Result<(), Value>,
) -> Result<(Status, File), Value> {
    let _control = control(path)?;
    let mut status = published_status(path)?;
    let outcome = result(status.state == State::Stopping);
    finish(path, &mut status, outcome);
    let published = write_status(path, &status).map_err(io_error);
    if published.is_err() && status.has_final_wave() {
        let _ = fs::remove_file(path.join(RESULT));
        if status.state == State::Completed {
            end_state::discard(path, &status);
        }
    }
    published?;
    Ok((status, _control))
}

fn supervise_solver(
    path: &Path,
    owner_closed: &AtomicBool,
    background: bool,
) -> Result<Option<ExitStatus>, Value> {
    if owner_closed.load(Ordering::Acquire) {
        stop_running(path, true)?;
        return Ok(None);
    }
    if read_status(path)?.state == State::Stopping {
        return Ok(None);
    }
    let mut command = child_command("_solve")?;
    if background {
        command.env("LITZSIM_BACKGROUND_SOLVE", "1");
    }
    command.arg(path).stdin(Stdio::piped());
    let mut worker = Worker(
        command
            .spawn()
            .map_err(|err| file_error(Path::new(command.get_program()), err))?,
    );
    {
        let _control = control(path)?;
        let mut status = published_status(path)?;
        status.solver_pid = Some(worker.0.id());
        write_status(path, &status).map_err(io_error)?;
    }
    // Worker drops and is reaped even when updating or monitoring fails.
    monitor(path, &mut worker, owner_closed).map(Some)
}

#[derive(Default, Deserialize, Serialize)]
struct RunSequence {
    latest: String,
    next: u64,
    // A repeated local hour (or a clock adjustment) can revisit older stamps.
    max_suffix: u64,
    /// The last run admitted for each circuit file name.
    #[serde(default)]
    last_runs: BTreeMap<String, String>,
    /// Whether `last_runs` covers every admission in this folder. False once a
    /// version that did not record them has used it.
    #[serde(default)]
    complete: bool,
}

fn run_sequence(root: &Path, stamp: &str) -> io::Result<RunSequence> {
    match read_json(&root.join(RUN_SEQUENCE)) {
        Ok(state) => return Ok(state),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    // The counter may be missing. Skip gaps below existing suffixes.
    let mut state = RunSequence {
        latest: stamp.into(),
        complete: true,
        ..Default::default()
    };
    let prefix = format!("{stamp}-");
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        state.complete &= !valid_run_id(&name);
        if let Some(suffix) = name
            .strip_prefix(&prefix)
            .and_then(|n| n.parse::<u64>().ok())
        {
            state.next = state.next.max(suffix.saturating_add(1));
        }
    }
    Ok(state)
}

/// Called under admission.lock. Keep the allocation history independent of
/// run folders, including when retention or manual deletion removes them all.
fn create_run(
    root: &Path,
    started: SystemTime,
    circuit: &str,
    session: Option<&RunIds>,
) -> io::Result<(PathBuf, String, Option<Previous>)> {
    let stamp = local_stamp(started)?;
    let mut state = run_sequence(root, &stamp)?;
    let first = match stamp.cmp(&state.latest) {
        std::cmp::Ordering::Greater => 0,
        std::cmp::Ordering::Equal => state.next,
        std::cmp::Ordering::Less => state.max_suffix.saturating_add(1),
    };
    for sequence in first..u64::MAX {
        let id = match sequence {
            0 => stamp.clone(),
            _ => format!("{stamp}-{sequence}"),
        };
        let path = root.join(&id);
        match fs::create_dir(&path) {
            Ok(()) => {
                if stamp >= state.latest {
                    state.latest = stamp;
                    state.next = sequence + 1;
                }
                state.max_suffix = state.max_suffix.max(sequence);
                // Reuse the existing key across case-only renames.
                let key = state
                    .last_runs
                    .keys()
                    .find(|name| same_circuit(root, circuit, name))
                    .cloned()
                    .unwrap_or_else(|| circuit.into());
                let last = state.last_runs.insert(key, id.clone());
                replace_json(root, RUN_SEQUENCE, &state)?;
                if let Some(session) = session {
                    // Directory lookups enumerate the spelling stored on disk.
                    session.remember(&id, &path.canonicalize()?);
                }
                let previous =
                    (last.is_some() || state.complete).then_some(Previous { run_id: last });
                return Ok((path, id, previous));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::other("Run sequence exhausted"))
}

fn unix_ms(time: SystemTime) -> f64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

#[cfg(windows)]
fn local_stamp(time: SystemTime) -> io::Result<String> {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Calendar {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(time: *const FileTime, calendar: *mut Calendar) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            zone: *const c_void,
            universal: *const Calendar,
            local: *mut Calendar,
        ) -> i32;
    }
    // FILETIME counts 100 ns intervals from 1601-01-01 UTC.
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();
    let ticks = (seconds + 11_644_473_600) * 10_000_000;
    let file_time = FileTime {
        low: ticks as u32,
        high: (ticks >> 32) as u32,
    };
    let (mut universal, mut local) = (Calendar::default(), Calendar::default());
    // Both calls only convert the values passed in; a null zone is the current one.
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut universal) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &universal, &mut local) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let Calendar {
        year,
        month,
        day,
        hour,
        minute,
        second,
        ..
    } = local;
    Ok(format!(
        "{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}"
    ))
}

#[cfg(unix)]
fn local_stamp(time: SystemTime) -> io::Result<String> {
    use std::ffi::{c_char, c_int, c_long};
    #[repr(C)]
    struct Tm {
        second: c_int,
        minute: c_int,
        hour: c_int,
        day: c_int,
        month: c_int,
        year: c_int,
        weekday: c_int,
        yearday: c_int,
        dst: c_int,
        offset: c_long,
        zone: *const c_char,
    }
    unsafe extern "C" {
        fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
    }
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs() as i64;
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    // localtime_r fills only the caller's buffer.
    let tm = unsafe {
        if localtime_r(&seconds, tm.as_mut_ptr()).is_null() {
            return Err(io::Error::last_os_error());
        }
        tm.assume_init()
    };
    Ok(format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        tm.year + 1900,
        tm.month + 1,
        tm.day,
        tm.hour,
        tm.minute,
        tm.second
    ))
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            drop(self.0.stdin.take());
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn monitor(
    path: &Path,
    worker: &mut Worker,
    owner_closed: &AtomicBool,
) -> Result<ExitStatus, Value> {
    let mut stopping = None;
    loop {
        if stopping.is_none() {
            let state = if owner_closed.load(Ordering::Acquire) {
                stop_running(path, true)?.state
            } else {
                read_status(path)?.state
            };
            if state == State::Stopping {
                drop(worker.0.stdin.take());
                stopping = Some(Instant::now());
            }
        }
        if let Some(exit) = worker.0.try_wait().map_err(io_error)? {
            return Ok(exit);
        }
        if stopping.is_some_and(|since| since.elapsed() >= GRACE) {
            // The child can exit between try_wait and kill.
            let _ = worker.0.kill();
            return worker.0.wait().map_err(io_error);
        }
        thread::sleep(POLL);
    }
}

fn finish(path: &Path, status: &mut Status, exit: Result<(), Value>) {
    let result = match exit {
        Ok(()) if status.state == State::Stopping => (|| {
            if let Some(written_time) = status.written_time {
                let staged = path.join(STAGED);
                waves::finish_staged_until(&staged, written_time).map_err(io_error)?;
                rename_staged(&staged, &path.join(RESULT)).map_err(io_error)?;
            } else {
                status.recording = None;
            }
            status.limits = read_json(&path.join(STAGED_LIMITS)).ok();
            status.state = State::Canceled;
            Ok(())
        })(),
        Ok(()) => (|| {
            let metrics: StagedMetrics = read_json(&path.join(STAGED_METRICS)).map_err(io_error)?;
            rename_staged(&path.join(STAGED), &path.join(RESULT)).map_err(io_error)?;
            // The solver already includes the warnings computed at admission.
            status.warnings = metrics.warnings;
            status.integration_step = Some(metrics.integration_step);
            status.limits = read_json(&path.join(STAGED_LIMITS)).ok();
            status.solver_thread_cycles = metrics.thread_cycles;
            status.state = State::Completed;
            status.simulated_time = status.stop_time;
            status.written_time = Some(status.stop_time);
            // A missing auxiliary file must not discard a successful waveform.
            if let Some(digest) = metrics.end_state_sha256
                && let Err(error) = end_state::publish(path, status, &digest)
            {
                eprintln!("Failed to publish end state: {error}");
            }
            Ok(())
        })(),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        status.state = State::Failed;
        status.written_time = None;
        status.recording = None;
        status.error = Some(error);
    }
    cleanup_staged(path);
}

fn cleanup_staged(path: &Path) {
    for name in [
        STAGED,
        STAGED_INIT,
        STAGED_METRICS,
        STAGED_LIMITS,
        end_state::PENDING,
        "end-state.json.tmp",
        "status.json.tmp",
        WORKER_ERROR,
    ] {
        let _ = fs::remove_file(path.join(name));
    }
}

fn rename_staged(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    const RETRY_DELAYS: [Duration; 4] = [
        Duration::from_millis(10),
        Duration::from_millis(25),
        Duration::from_millis(50),
        Duration::from_millis(100),
    ];
    #[cfg(not(windows))]
    const RETRY_DELAYS: [Duration; 0] = [];

    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err)
                if attempt < RETRY_DELAYS.len()
                    && (err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32))) =>
            {
                thread::sleep(RETRY_DELAYS[attempt]);
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

pub fn solve(path: &Path) -> bool {
    // The supervisor launches a fresh executable by path. Identify the actual
    // worker, in parallel with solving, before the supervisor publishes exit.
    let result = thread::scope(|scope| {
        let ordinary = matches!(path.join("case.json").try_exists(), Ok(false));
        if ordinary {
            let _ = thread::Builder::new().spawn_scoped(scope, || record_build(path));
        }
        solve_staged(path, ordinary)
    });
    if let Err(error) = result {
        let _ = fs::write(path.join(WORKER_ERROR), error.to_string());
        return false;
    }
    true
}

fn record_build(path: &Path) -> Result<(), Value> {
    let build = batch::build_info()?;
    update_status(path, |status| status.build = Some(build))
}

fn update_status(path: &Path, change: impl FnOnce(&mut Status)) -> Result<(), Value> {
    let _control = control(path)?;
    let mut status = published_status(path)?;
    change(&mut status);
    write_status(path, &status).map_err(io_error)
}

fn solve_staged(path: &Path, ordinary: bool) -> Result<(), Value> {
    let owner_closed = watch_eof(io::stdin());
    if std::env::var_os("LITZSIM_BACKGROUND_SOLVE").is_some() {
        compute::lower_priority();
    }
    let opened = circuit::open(&path.join(SNAPSHOT)).map_err(|err| json!(err))?;
    let flat = opened.document.flatten().map_err(|err| json!(err))?;
    stage_simulation(path, &owner_closed, |observe, limits, end| {
        if !ordinary {
            return solver::simulate_with_limits(&flat, &[], None, limits, observe);
        }
        let (result, state) = solver::simulate_with_end_state(&flat, limits, observe)?;
        *end = Some((opened.revision, state));
        Ok(result)
    })
}

/// The warnings a solver has sent through its waveform since the last call.
fn solver_warnings(stream: &waves::StreamHandle) -> Vec<solver::Warning> {
    let notices = stream.take_notices().into_iter();
    notices
        .map(|notice| serde_json::from_value(notice).expect("solver warning"))
        .collect()
}

fn stage_simulation(
    path: &Path,
    owner_closed: &AtomicBool,
    solve: impl FnOnce(
        &mut dyn FnMut(f64) -> bool,
        &mut Option<solver::LimitReport>,
        &mut Option<(String, solver::EndState)>,
    ) -> Result<
        (
            waves::Waveform,
            Vec<solver::Warning>,
            solver::IntegrationStep,
        ),
        circuit::Error,
    >,
) -> Result<(), Value> {
    let started = Instant::now();
    let mut next_poll = started;
    let mut next_flush = started + FIRST_FLUSH;
    let mut next_progress = started + FIRST_PROGRESS;
    let mut progress_error = None;
    let mut limits = None;
    let mut end = None;
    let staged = path.join(STAGED);
    let start_cycles = solver::thread_cycles();
    let ((result, write_cycles, kept_channels), stream_error) =
        waves::stream_staged(&staged, |stream| {
            let mut observe = |time| {
                if owner_closed.load(Ordering::Acquire) {
                    return true;
                }
                let now = Instant::now();
                if now < next_poll {
                    return false;
                }
                next_poll = now + POLL;
                if stream.has_error() {
                    return true;
                }
                if now >= next_flush {
                    stream.request_flush();
                    next_flush = now + FLUSH;
                }
                let mut observe = || -> Result<bool, Value> {
                    let _control = control(path)?;
                    let mut status = published_status(path)?;
                    let news = status.add_warnings(&solver_warnings(stream));
                    if status.state == State::Stopping {
                        if news {
                            write_status(path, &status).map_err(io_error)?;
                        }
                        return Ok(true);
                    }
                    if news || now >= next_progress {
                        status.simulated_time = time;
                        if let Some(written) = stream.written_time() {
                            status.written_time = Some(written);
                            // A killed solver leaves the rows up to here.
                            status.recording = Some(recording(&stream.kept_channels()));
                        }
                        write_status(path, &status).map_err(io_error)?;
                        next_progress = now + PROGRESS;
                    }
                    Ok(false)
                };
                match observe() {
                    Ok(stop) => stop,
                    Err(err) => {
                        progress_error = Some(err);
                        true
                    }
                }
            };
            let result = solve(&mut observe, &mut limits, &mut end);
            (result, stream.write_cycles(), stream.kept_channels())
        });
    let thread_cycles = start_cycles
        .and_then(|start| solver::thread_cycles()?.checked_sub(start))
        .map(|cycles| cycles.saturating_sub(write_cycles));
    if let Some(error) = stream_error {
        return Err(io_error(error));
    }
    if let Some(error) = progress_error {
        return Err(error);
    }
    // A stopped run keeps these too.
    update_status(path, |status| {
        status.recording = Some(recording(&kept_channels));
    })?;
    if let Some(limits) = limits {
        let bytes = serde_json::to_vec(&limits).map_err(io_error)?;
        fs::write(path.join(STAGED_LIMITS), bytes).map_err(io_error)?;
    }
    let (mut wave, warnings, integration_step) = result.map_err(|err| json!(err))?;
    // Only a successful write by this worker can authorize publication.
    let end_state_sha256 = end.and_then(|(revision, state)| {
        end_state::stage(path, revision, state)
            .inspect_err(|error| eprintln!("Failed to stage end state: {error}"))
            .ok()
    });
    let bytes = serde_json::to_vec(&StagedMetrics {
        warnings,
        integration_step,
        thread_cycles,
        end_state_sha256,
    })
    .map_err(io_error)?;
    fs::write(path.join(STAGED_METRICS), bytes).map_err(io_error)?;
    waves::finish_staged(&staged, &mut wave).map_err(io_error)
}

fn watch_eof(mut input: impl Read + Send + 'static) -> Arc<AtomicBool> {
    let closed = Arc::new(AtomicBool::new(false));
    let notify = closed.clone();
    thread::spawn(move || {
        let _ = io::copy(&mut input, &mut io::sink());
        notify.store(true, Ordering::Release);
    });
    closed
}

/// Runs of a circuit file, newest first.
/// Each says what it changed from the run before it.
fn list_circuit(file: &Path, snapshots: &mut history::Snapshots) -> Response {
    let (root, circuit) = circuit_file(file)?;
    let mut runs = read_runs(&root, Some(&circuit), snapshots)?;
    snapshots.keep(&root, &runs);
    history::describe(&root, &mut runs, snapshots);
    Ok(listed(runs))
}

/// Start time, ID and listed fields of a run.
type Listed = (f64, String, Value);

fn listed(runs: Vec<Listed>) -> Value {
    let runs: Vec<_> = runs.into_iter().map(|(_, _, run)| run).collect();
    ok(json!({ "runs": runs }))
}

fn read_runs(
    root: &Path,
    circuit: Option<&str>,
    snapshots: &mut history::Snapshots,
) -> Result<Vec<Listed>, Value> {
    let mut runs = snapshots.scan(
        run_folders(root)?,
        listed_status,
        |path, id, snapshots, status| list_run(path, id, circuit, snapshots, status),
    )?;
    runs.sort_by(newest_first);
    Ok(runs)
}

fn circuit_roots(directory: &Path) -> Result<Vec<PathBuf>, Value> {
    let entries = match fs::read_dir(directory.join("runs")) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(io_error(err)),
    };
    let mut roots = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        if entry.file_type().map_err(io_error)?.is_dir() {
            roots.push(entry.path());
        }
    }
    Ok(roots)
}

/// Run folders and their IDs. A folder counts once admission has written its status.
fn run_folders(root: &Path) -> Result<Vec<(PathBuf, String)>, Value> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(io_error(err)),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let path = entry.path();
        if let Some(id) = entry.file_name().to_str()
            && valid_run_id(id)
            && has_status(&path)
        {
            folders.push((path, id.to_owned()));
        }
    }
    Ok(folders)
}

fn has_status(path: &Path) -> bool {
    let file = path.join(STATUS);
    if file.is_file() {
        return true;
    }
    // Admission writes the first status without the lock. A publisher replacing
    // it holds the exclusive lock. Shared probes cannot fool each other.
    let Ok(lock) = control_file(path) else {
        return false;
    };
    match lock.try_lock_shared() {
        Ok(()) => file.is_file(),
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

/// Skip other circuits, removed runs and folders that never published a status.
/// Other errors fail the listing.
fn list_run(
    path: &Path,
    id: String,
    circuit: Option<&str>,
    snapshots: &mut history::Snapshots,
    status: Result<Status, Value>,
) -> Result<Option<Listed>, Value> {
    match status.and_then(|status| read_listed_run(path, id, circuit, snapshots, status)) {
        Err(_) if status_removed(path) => Ok(None),
        result => result,
    }
}

fn status_removed(path: &Path) -> bool {
    fs::symlink_metadata(path.join(STATUS)).is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
}

fn listed_status(path: &Path) -> Result<Status, Value> {
    match try_read_status(path)? {
        Some(status) => recover_status(path, status, false),
        None => unlocked_status(path),
    }
}

fn read_listed_run(
    path: &Path,
    id: String,
    circuit: Option<&str>,
    snapshots: &mut history::Snapshots,
    status: Status,
) -> Result<Option<Listed>, Value> {
    if circuit
        .is_some_and(|name| !same_circuit(path.parent().expect("run root"), name, &status.circuit))
    {
        return Ok(None);
    }
    let started = status.started_at.clamp(0.0, LAST_DATE);
    let snapshot = circuit.map(|_| snapshots.read(path, &status));
    let describe = |channels: &[waves::Channel]| match &snapshot {
        Some(snapshot) => {
            let paths = snapshot
                .as_deref()
                .and_then(|snapshot| snapshot.channel_paths(&status));
            describe_channels(channels, paths)
        }
        None => snapshot_channels(path, &status, channels, snapshots.get(path)),
    };
    let mut run = json!(status);
    if let Some(name) = run_name(path) {
        run["name"] = name.into();
    }
    run["sizeBytes"] = directory_size(path).map_err(io_error)?.into();
    run["startedAt"] = json!(started);
    run["pinned"] = path.join(PINNED).exists().into();
    if history::grouped(path).unwrap_or(true) {
        run["grouped"] = true.into();
    }
    if status.has_final_wave() {
        let file = path.join(RESULT);
        match waves::summary(&file) {
            Ok(summary) => {
                run["rows"] = summary.rows.into();
                run["timeRange"] = json!(summary.time_range);
                run["channels"] = describe(&summary.channels);
            }
            Err(err) => {
                let code = match err.kind() {
                    io::ErrorKind::NotFound => "missing",
                    io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => "damaged",
                    _ => return Err(file_error(&file, err)),
                };
                if circuit.is_none() || status_removed(path) {
                    return Ok(None);
                }
                run["resultError"] = json!({ "code": code, "target": RESULT });
            }
        }
    } else if matches!(status.state, State::Running | State::Stopping)
        && let Some(written_time) = status.written_time
        && let Ok(summary) = waves::summary_partial_until(&path.join(STAGED), written_time)
    {
        run["rows"] = summary.rows.into();
        run["timeRange"] = json!(summary.time_range);
        run["channels"] = describe(&summary.channels);
        run["writtenTime"] = json!(summary.time_range[1]);
    }
    Ok(Some((started, id, run)))
}

fn snapshot_channels(
    path: &Path,
    status: &Status,
    channels: &[waves::Channel],
    cached: Option<&history::Snapshot>,
) -> Value {
    // A folder scan must still notice a replaced or damaged snapshot, even
    // after a file listing or comparison already resolved its channel paths.
    let known = cached.map(|s| s.disk_revision.as_str());
    match circuit::open_if_changed(&path.join(SNAPSHOT), known) {
        Ok(None) => describe_channels(channels, cached.and_then(|s| s.channel_paths(status))),
        Ok(Some(opened)) if opened.revision == status.revision => {
            channels_with_part_paths(channels, Some(&opened.document))
        }
        _ => describe_channels(channels, None),
    }
}

pub(crate) fn channels_with_part_paths(
    channels: &[waves::Channel],
    document: Option<&Document>,
) -> Value {
    let paths = document.and_then(|document| document.recorded_channel_paths().ok());
    describe_channels(channels, paths.as_ref())
}

fn describe_channels(
    channels: &[waves::Channel],
    paths: Option<&BTreeMap<String, String>>,
) -> Value {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Description<'a> {
        #[serde(flatten)]
        channel: &'a waves::Channel,
        #[serde(skip_serializing_if = "Option::is_none")]
        part_path: Option<&'a str>,
    }

    let descriptions: Vec<_> = channels
        .iter()
        .map(|channel| Description {
            channel,
            part_path: paths
                .and_then(|paths| paths.get(&channel.name))
                .map(String::as_str),
        })
        .collect();
    json!(descriptions)
}

pub fn status(path: &Path) -> Response {
    let mut result = json!(recover_run(path)?);
    result["sizeBytes"] = directory_size(path).map_err(io_error)?.into();
    Ok(ok(result))
}

pub fn stop(path: &Path) -> Response {
    let status = recover_run(path)?;
    if status.state == State::Running {
        return Ok(ok(json!(stop_request(path)?)));
    }
    Ok(ok(json!(status)))
}

// Direct CLI paths must identify a run of the recorded circuit before
// recovery, marking or deletion can touch anything.
fn managed_status(path: &Path) -> Result<Status, Value> {
    let path = path.canonicalize().map_err(io_error)?;
    let unknown = || {
        error(
            "unknownRun",
            "Run folder moved or renamed. Expected runs/<circuit>/<runId>. Open result.litzwave directly to read the waveform.",
        )
    };
    // A junction can give the runs directory a different name on disk.
    let root = path.parent().ok_or_else(unknown)?;
    let status = read_status(&path)?;
    if !valid_run_id(&status.run_id)
        || path.file_name() != Some(OsStr::new(&status.run_id))
        || !matches_circuit_folder(root, &status.circuit)
    {
        return Err(unknown());
    }
    Ok(status)
}

fn recover_run(path: &Path) -> Result<Status, Value> {
    recover_status(path, managed_status(path)?, true)
}

fn recover_status(path: &Path, status: Status, wait: bool) -> Result<Status, Value> {
    if !matches!(status.state, State::Running | State::Stopping) {
        return Ok(status);
    }
    let run_directory = path.canonicalize().map_err(io_error)?;
    let root = run_directory
        .parent()
        .ok_or_else(|| error("invalidRequest", "Expected a run directory"))?;
    let Some(_admission) = try_folder_lock(root, ADMISSION)? else {
        return Ok(status);
    };
    let circuit = &status.circuit;
    let Some(_active) = try_folder_lock(root, &active(circuit))? else {
        return Ok(status);
    };
    if let Some(reservation) = read_reservation(root, circuit)?
        && reservation.run_id == status.run_id
    {
        if supervisor_alive(reservation.supervisor_pid).map_err(io_error)? {
            return Ok(status);
        }
        clear_dead_reservation(root, circuit, reservation, wait)?;
        return unlocked_status(path);
    }

    // A healthy supervisor holds its circuit's active lock through terminal publication.
    // Re-read under the status lock in case it just finished and released it.
    let Some(_control) = recovery_control(path, wait)? else {
        return unlocked_status(path);
    };
    let mut status = published_status(path)?;
    if matches!(status.state, State::Running | State::Stopping) {
        // A supervisor can exit between sealing a stopped result and publishing
        // the terminal state. Recovery still treats that run as failed.
        if status.state == State::Stopping && status.written_time.is_some() {
            let _ = fs::remove_file(path.join(RESULT));
        }
        status.state = State::Failed;
        status.written_time = None;
        status.error = Some(error(
            "supervisorExited",
            "Run supervisor exited before completing the run",
        ));
        end_state::discard(path, &status);
        write_status(path, &status).map_err(io_error)?;
        cleanup_staged(path);
    }
    Ok(status)
}

fn read_status(path: &Path) -> Result<Status, Value> {
    let _control = control(path)?;
    published_status(path)
}

// write_status replaces the complete file. A busy run can be displayed from
// this snapshot, but only a lock holder may recover or update it.
fn published_status(path: &Path) -> Result<Status, Value> {
    let file = path.join(STATUS);
    read_json(&file).map_err(|err| file_error(&file, err))
}

// On Windows a replacement can briefly hide the file or deny the open.
// Retry only the unlocked read, never wait for the publisher's lock.
fn unlocked_status(path: &Path) -> Result<Status, Value> {
    let file = path.join(STATUS);
    let mut result = read_json(&file);
    for ms in [1, 4, 10, 20, 80] {
        if !result.as_ref().is_err_and(|err| {
            err.kind() == io::ErrorKind::NotFound
                || cfg!(windows) && matches!(err.raw_os_error(), Some(5 | 32))
        }) {
            break;
        }
        #[cfg(test)]
        if let Some(on_retry) = ON_STATUS_RETRY.take() {
            on_retry();
        }
        thread::sleep(Duration::from_millis(ms));
        result = read_json(&file);
    }
    result.map_err(|err| file_error(&file, err))
}

fn display_status(path: &Path) -> Result<Status, Value> {
    match try_read_status(path)? {
        Some(status) => Ok(status),
        None => unlocked_status(path),
    }
}

/// The run's status, or `None` without waiting if its status lock is held.
fn try_read_status(path: &Path) -> Result<Option<Status>, Value> {
    let Some(_control) = try_control(path)? else {
        return Ok(None);
    };
    published_status(path).map(Some)
}

// Another process may have taken the lock since the initial status read.
fn recovery_control(path: &Path, wait: bool) -> Result<Option<File>, Value> {
    if wait {
        control(path).map(Some)
    } else {
        try_control(path)
    }
}

fn try_control(path: &Path) -> Result<Option<File>, Value> {
    let control = control_file(path)?;
    match control.try_lock() {
        Ok(()) => Ok(Some(control)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(io_error(err)),
    }
}

fn stop_request(path: &Path) -> Result<Status, Value> {
    stop_running(path, false)
}

fn stop_running(path: &Path, owner_closed: bool) -> Result<Status, Value> {
    let _control = control(path)?;
    let mut status = published_status(path)?;
    if status.state == State::Running {
        status.state = State::Stopping;
        status.owner_closed = owner_closed;
        write_status(path, &status).map_err(io_error)?;
    }
    Ok(status)
}

fn control_file(path: &Path) -> Result<File, Value> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path.join(CONTROL))
        .map_err(|err| file_error(&path.join(CONTROL), err))
}

fn control(path: &Path) -> Result<File, Value> {
    let file = control_file(path)?;
    #[cfg(test)]
    if let Some(on_wait) = ON_STATUS_WAIT.take() {
        assert!(matches!(file.try_lock(), Err(TryLockError::WouldBlock)));
        on_wait();
    }
    file.lock().map_err(io_error)?;
    Ok(file)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn write_status(path: &Path, value: &Status) -> io::Result<()> {
    replace_json(path, STATUS, value)
}

fn replace_json(path: &Path, name: &str, value: &impl Serialize) -> io::Result<()> {
    let staged = path.join(format!("{name}.tmp"));
    let result = fs::write(&staged, serde_json::to_vec(value)?)
        .and_then(|()| rename_staged(&staged, &path.join(name)));
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

fn run_not_completed() -> Value {
    error("runNotCompleted", "This run has no available waveform")
}

fn ok(mut result: Value) -> Value {
    result["ok"] = true.into();
    result
}

fn error(code: &str, message: impl Into<String>) -> Value {
    json!({ "code": code, "message": message.into() })
}

fn file_error(path: &Path, err: io::Error) -> Value {
    io_error(format!("{}: {err}", path.display()))
}

pub fn io_error(err: impl std::fmt::Display) -> Value {
    error("ioError", err.to_string())
}

#[cfg(test)]
#[path = "../../../tests/support/save_test.rs"]
mod save_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_requires_directory_for_a_shared_run_id_even_after_deletion() {
        let root = std::env::temp_dir().join(format!("litzsim-shared-id-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let create = |session: &Runs, folder: &str, stem: &str| {
            let runs = root.join(folder).join("runs").join(stem);
            fs::create_dir_all(&runs).unwrap();
            let circuit = format!("{stem}.litzsim");
            let (path, id, _) = create_run(
                &runs.canonicalize().unwrap(),
                time,
                &circuit,
                Some(&session.directories),
            )
            .unwrap();
            File::create_new(path.join(CONTROL)).unwrap();
            replace_json(
                &path,
                STATUS,
                &json!({
                    "runId": id, "circuit": circuit, "startedAt": 0, "revision": "r", "state": "completed",
                    "simulatedTime": 1, "stopTime": 1, "solverPid": null,
                }),
            )
            .unwrap();
            (path.canonicalize().unwrap(), id)
        };
        let mut session = Runs::default();
        let (a, id) = create(&session, "A", "A");
        let request = |session: &mut Runs, op: &str, folder: Option<&str>| {
            let mut input = json!({
                "op": op, "runId": id,
                "name": "sample", "channels": ["VC"], "from_s": 0, "to_s": 1, "pixels": 100
            });
            if let Some(name) = folder {
                input["directory"] = json!(root.join(name));
            }
            json!(crate::commands::serve_request(session, &input.to_string()))
        };
        assert_eq!(
            request(&mut session, "status", None)["circuit"],
            "A.litzsim"
        );
        let (b, other) = create(&session, "B", "B");
        assert_eq!(id, other);
        for folder in ["A", "B"] {
            let reply = request(&mut session, "status", Some(folder));
            assert_eq!(reply["circuit"], format!("{folder}.litzsim"));
        }
        let check_ambiguous = |session: &mut Runs| {
            for op in [
                "status", "stop", "nameRun", "pin", "unpin", "wave", "measure", "delete",
            ] {
                let reply = request(session, op, None);
                assert_eq!(reply["ok"], false, "{op}: {reply}");
                assert_eq!(reply["error"]["code"], "ambiguousRunId", "{op}: {reply}");
                assert_eq!(reply["error"]["targetId"], id);
            }
        };
        check_ambiguous(&mut session);
        assert!(a.is_dir() && b.is_dir());
        let deleted = request(&mut session, "delete", Some("A"));
        assert_eq!(deleted["ok"], true, "{deleted}");
        check_ambiguous(&mut session);
        assert!(!a.exists() && b.is_dir());
        let remaining = request(&mut session, "status", Some("B"));
        assert_eq!(remaining["circuit"], "B.litzsim");

        // Same second and same parent folder. Only the file selects a circuit.
        let (c, same) = create(&session, "B", "C");
        assert_eq!(same, id);
        let by_file = |session: &mut Runs, op: &str, stem: &str| {
            let input = json!({"op": op, "file": root.join("B").join(format!("{stem}.litzsim")), "runId": id});
            json!(crate::commands::serve_request(session, &input.to_string()))
        };
        for op in [
            "status", "stop", "pin", "unpin", "nameRun", "wave", "measure", "delete",
        ] {
            assert_eq!(
                request(&mut session, op, Some("B"))["error"]["code"],
                "ambiguousRunId"
            );
        }
        assert_eq!(by_file(&mut session, "pin", "B")["pinned"], true);
        assert!(b.join(PINNED).is_file() && !c.join(PINNED).exists());
        assert_eq!(by_file(&mut session, "delete", "C")["ok"], true);
        assert_eq!(
            request(&mut session, "delete", Some("B"))["error"]["code"],
            "ambiguousRunId"
        );
        assert_eq!(by_file(&mut session, "status", "B")["circuit"], "B.litzsim");
        assert!(!c.exists() && b.is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deleting_checks_the_actual_directory_and_remaining_status_after_the_marker() {
        let root =
            std::env::temp_dir().join(format!("litzsim-delete-check-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let id = "20261211-100003";
        let trash = root.join(format!("{id}{DELETING}"));
        let run = trash.join(DELETE_PAYLOAD);
        let status = |id: &str| {
            json!({
                "runId": id, "circuit": "rc.litzsim", "startedAt": 0, "revision": "r", "state": "completed",
                "simulatedTime": 1, "stopTime": 1, "solverPid": null,
            })
            .to_string()
        };
        fs::create_dir(root.join(id)).unwrap();
        fs::write(root.join(id).join(STATUS), status(id)).unwrap();
        let swap = run.clone();
        let original = root.join("original");
        let saved = original.clone();
        // Replace the payload after the marker has been checked, even keeping the same ID.
        let copy = status(id);
        ON_DELETE_CHECK.set(Some(Box::new(move || {
            fs::rename(&swap, saved).unwrap();
            fs::create_dir(&swap).unwrap();
            fs::write(swap.join(STATUS), copy).unwrap();
            fs::write(swap.join("notes.csv"), "keep").unwrap();
        })));
        // Runs that appeared inside since the last look keep the confirmed folder.
        let inner = root.join(id).join("runs");
        fs::create_dir(&inner).unwrap();
        let identity = deletion_identity::read(&root.join(id)).unwrap();
        assert!(remove_run(&root, id, Some(&identity)).is_err());
        assert!(inner.is_dir() && !trash.exists());
        fs::remove_dir(inner).unwrap();
        remove_run(&root, id, None).unwrap();
        assert!(ON_DELETE_CHECK.take().is_none());
        assert_eq!(fs::read(run.join("notes.csv")).unwrap(), b"keep");
        fs::remove_file(run.join(STATUS)).unwrap();
        assert!(remove_marked_run(&trash, id).is_err());
        assert_eq!(fs::read(run.join("notes.csv")).unwrap(), b"keep");
        fs::rename(&run, root.join("copy")).unwrap();
        fs::rename(original, &run).unwrap();
        // A run created across the rename must also survive resumed deletion.
        fs::create_dir(run.join("runs")).unwrap();
        assert!(remove_marked_run(&trash, id).is_err());
        fs::remove_dir(run.join("runs")).unwrap();
        fs::write(run.join(RESULT), "partial").unwrap();
        #[cfg(windows)]
        {
            let guard = deletion_identity::open(&run).unwrap();
            assert!(fs::rename(&run, root.join("swapped")).is_err());
            drop(guard);
        }
        for invalid in [status("20261211-100004"), "{".into()] {
            fs::write(run.join(STATUS), &invalid).unwrap();
            assert!(remove_marked_run(&trash, id).is_err());
            assert_eq!(fs::read_to_string(run.join(STATUS)).unwrap(), invalid);
            assert_eq!(fs::read(run.join(RESULT)).unwrap(), b"partial");
        }
        // A genuine partial deletion can resume even if status.json was removed first.
        fs::remove_file(run.join(STATUS)).unwrap();
        remove_marked_run(&trash, id).unwrap();
        assert!(!trash.try_exists().unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retention_trims_bytes_at_admission_and_again_after_publishing_the_result() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;

        let root =
            std::env::temp_dir().join(format!("litzsim-retention-bytes-{}", std::process::id()));
        let base = root;
        let root = base.join("runs/rc");
        fs::create_dir_all(&root).unwrap();
        let circuit = "rc.litzsim";
        let make_run = |index, state, name: &str| {
            let id = format!("20261211-1000{index:02}");
            let path = root.join(&id);
            fs::create_dir_all(path.join("extra")).unwrap();
            fs::write(path.join("extra/data"), [0; 256]).unwrap();
            File::create_new(path.join(CONTROL)).unwrap();
            let status = json!({
                "runId": id, "circuit": name, "startedAt": index,
                "revision": "r", "state": state, "simulatedTime": 0,
                "stopTime": 1, "solverPid": null,
            });
            fs::write(path.join(STATUS), status.to_string()).unwrap();
            (id, path)
        };
        // The oldest runs stay for their name, even one that cannot be read.
        let (_, named) = make_run(0, "failed", circuit);
        name(&named, "기준").unwrap();
        let (_, damaged) = make_run(1, "failed", circuit);
        fs::write(damaged.join(LABEL), "{\"na").unwrap();
        let (old_id, old) = make_run(2, "failed", circuit);
        let (_, newer) = make_run(3, "failed", circuit);
        let (_, running) = make_run(4, "running", circuit);
        let (_, stopping) = make_run(5, "stopping", circuit);
        let (_, pinned) = make_run(6, "failed", circuit);
        File::create_new(pinned.join(PINNED)).unwrap();
        let (_, other) = make_run(7, "failed", "other.litzsim");
        let (current_id, current) = make_run(9, "running", circuit);

        let cap: u64 = [&newer, &running, &stopping, &current]
            .into_iter()
            .map(|path| fs::metadata(path.join(STATUS)).unwrap().len() + 256)
            .sum();
        // A finished but unmeasured older case must survive the byte check
        // without displacing a newer result that will fit after measurement.
        assert!(prune_except(&root, circuit, &current_id, cap, |p, _| p == old).is_empty());
        assert!(old.is_dir() && newer.is_dir());
        // A nested result may appear after the scan, just before eviction.
        let nested = old.join("runs");
        assert!(
            prune_except(&root, circuit, &current_id, cap, |path, _| {
                assert_eq!(path, old);
                fs::create_dir(&nested).unwrap();
                false
            })
            .is_empty()
        );
        assert!(nested.is_dir() && newer.is_dir());
        fs::remove_dir(nested).unwrap();
        // Even the finishing run itself can now hold another result.
        let nested = current.join("runs");
        let without_current =
            cap - directory_size(&current).unwrap() + directory_size(&old).unwrap();
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("sweep.json"), [0; 1024]).unwrap();
        assert!(prune(&root, circuit, &current_id, without_current).is_empty());
        assert!(old.is_dir() && newer.is_dir());
        fs::remove_dir_all(nested).unwrap();
        #[cfg(windows)]
        {
            let reader = File::open(old.join("extra/data")).unwrap();
            // Eleven runs: only the oldest is outside the count limit.
            let extra: Vec<_> = (10..16)
                .map(|i| make_run(i, "completed", circuit).1)
                .collect();
            assert!(prune(&root, circuit, &current_id, u64::MAX).is_empty());
            for path in extra {
                fs::remove_dir_all(path).unwrap();
            }
            // Only the byte limit is exceeded. Retry after the reader closes.
            assert!(prune(&root, circuit, &current_id, cap).is_empty());
            assert!(old.is_dir() && newer.is_dir());
            drop(reader);
        }
        // A stalled process holds the oldest run's status lock. The pass leaves
        // that run without waiting for the lock, and the next pass removes it.
        let stalled = control(&old).unwrap();
        ON_STATUS_WAIT.set(Some(Box::new(|| {
            panic!("pruning waited for a status lock")
        })));
        assert!(prune(&root, circuit, &current_id, cap).is_empty());
        assert!(ON_STATUS_WAIT.take().is_some());
        assert!(old.is_dir() && newer.is_dir());
        drop(stalled);
        assert_eq!(prune(&root, circuit, &current_id, cap), [old_id]);
        assert!(!old.exists() && newer.is_dir());

        let document =
            Document::from_bytes(include_bytes!("../../../examples/rc.litzsim")).unwrap();
        let flat = document.flatten().unwrap();
        replace_json(
            &current,
            STAGED_METRICS,
            &StagedMetrics {
                warnings: Vec::new(),
                integration_step: solver::integration_step(flat.numeric()).unwrap(),
                thread_cycles: None,
                end_state_sha256: None,
            },
        )
        .unwrap();
        fs::write(current.join(STAGED), [0; 4096]).unwrap();
        // While this run finishes, another process is naming a run.
        let (raced_id, raced) = make_run(10, "failed", circuit);
        let label = raced.join(LABEL);
        let naming = admission_lock(&root).unwrap();
        ON_ADMISSION_WAIT.set(Some(Box::new(move || {
            fs::write(label, r#"{"name":"방금"}"#).unwrap();
            drop(naming);
        })));
        finish_run(
            &current,
            &root,
            active_lock(&root, circuit).unwrap(),
            Ok(Some(ExitStatus::from_raw(0))),
            cap,
        )
        .unwrap();
        assert!(!newer.exists() && raced.is_dir());
        // Without its name the run goes at the next pass. A name that arrives
        // during that pass is refused instead of reported as saved.
        name(&raced, "").unwrap();
        let pruning = admission_lock(&root).unwrap();
        let pass = (root.clone(), current_id.clone());
        ON_ADMISSION_WAIT.set(Some(Box::new(move || {
            assert_eq!(prune(&pass.0, circuit, &pass.1, cap), [raced_id]);
            drop(pruning);
        })));
        assert!(name(&raced, "늦은 이름").is_err());
        assert!(!raced.exists());
        let finished = status(&current).unwrap();
        assert_eq!(finished["state"], "completed");
        assert_eq!(
            finished["sizeBytes"],
            4096 + 256 + fs::metadata(current.join(STATUS)).unwrap().len()
        );
        assert!(finished["sizeBytes"].as_u64().unwrap() > cap);
        for retained in [&named, &damaged, &running, &stopping, &pinned, &other] {
            assert!(retained.is_dir());
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn live_wave_restarts_at_the_same_path_without_an_intermediate_query() {
        let root =
            std::env::temp_dir().join(format!("litzsim-wave-restart-{}", std::process::id()));
        let base = root;
        let root = base.join("runs/rc");
        let path = root.join("20261211-100000");
        fs::create_dir_all(&path).unwrap();
        let active = active_lock(&root, "rc.litzsim").unwrap();
        File::create_new(path.join(CONTROL)).unwrap();
        let pending = path.join(STAGED);
        let publish = |start: f64, written: f64| {
            let mut rc: Value =
                serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
            rc["simulation"]["outputStart_s"] = json!(start);
            let doc = Document::from_bytes(&serde_json::to_vec(&rc).unwrap()).unwrap();
            let wave = solver::simulate(&doc, || false).unwrap();
            waves::stage(&pending, &wave).unwrap();
            replace_json(&path, STATUS, &json!({
                "runId": "20261211-100000", "circuit": "rc.litzsim", "startedAt": 0,
                "revision": doc.revision(), "state": "running", "simulatedTime": written,
                "writtenTime": written, "outputStart": start, "stopTime": 0.005, "solverPid": null
            })).unwrap();
            wave
        };
        let names = ["VC_V".to_string()];
        let mut runs = Runs::default();
        publish(0., 0.001);
        let old = runs.wave(path.clone(), &names, 0., 0.001, 7).unwrap();
        assert!(!old.view.channels[0].points.is_empty());
        let mut previous = read_status(&path).unwrap();
        fs::remove_file(&pending).unwrap();
        let next = publish(0.002, 0.004);
        let outside = runs.wave(path.clone(), &names, 0., 0.001, 7).unwrap();
        assert!(outside.view.channels[0].points.is_empty());
        let current = runs
            .measure(path.clone(), &names, 0.002, 0.003, None)
            .unwrap();
        assert_eq!(
            json!(current.measurement),
            json!(next.measure(&names, 0.002, 0.003).unwrap())
        );
        // Force a replacement between reading status and opening the file.
        // The previous limit still yields a valid, but too short, prefix.
        previous.written_time = Some(0.003);
        let mut racing = Runs::default();
        let source = racing.run_waveform(path.clone(), previous).unwrap();
        assert_eq!(source.wave.first_time(), next.rows().next().unwrap()[0]);
        assert_eq!(source.wave.last_time(), current.written_time);
        drop(source);
        let mut status = read_status(&path).unwrap();
        status.state = State::Completed;
        status.written_time = Some(status.stop_time);
        fs::rename(pending, path.join(RESULT)).unwrap();
        write_status(&path, &status).unwrap();
        let final_view = runs.wave(path, &names, 0., 0.005, 7).unwrap();
        assert!(final_view.complete);
        assert_eq!(
            json!(final_view.view),
            json!(next.view(&names, 0., 0.005, 7).unwrap())
        );
        drop(active);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn run_folders_are_named_by_local_start_time_and_never_reused() {
        let root = std::env::temp_dir().join(format!("litzsim-run-names-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        for (file, folder) in [
            ("buck.litzsim", "buck"),
            ("a.b.litzsim", "a.b"),
            ("buck..litzsim", "~buck..litzsim~"),
            ("~buck..litzsim~.litzsim", "~~buck..litzsim~.litzsim~"),
            ("buck .litzsim", "~buck .litzsim~"),
            ("buck.json", "~buck.json~"),
            (".litzsim", "~.litzsim~"),
            ("buck~.litzsim", "buck~"),
        ] {
            assert_eq!(circuit_folder(file), folder);
        }
        let stamp = local_stamp(time).unwrap();
        let ids: Vec<_> = (0..3)
            .map(|_| create_run(&root, time, "buck.litzsim", None).unwrap().1)
            .collect();
        fs::remove_dir(root.join(&ids[0])).unwrap();
        assert_eq!(
            create_run(&root, time, "buck.litzsim", None).unwrap().1,
            format!("{stamp}-3")
        );
        // Finish an eleven-case batch. A new request in this same second
        // has no access to the first batch's in-memory IDs.
        for index in 4..=10 {
            assert_eq!(
                create_run(&root, time, "buck.litzsim", None).unwrap().1,
                format!("{stamp}-{index}")
            );
        }
        assert_eq!(
            create_run(&root, time, "buck.litzsim", None).unwrap().1,
            format!("{stamp}-11")
        );
        assert!(!root.join(&ids[0]).exists());
        let later = time + Duration::from_secs(1);
        create_run(&root, later, "buck.litzsim", None).unwrap();
        assert_eq!(
            create_run(&root, time, "buck.litzsim", None).unwrap().1,
            format!("{stamp}-12")
        );
        let missing_counter = root.join("missing-counter");
        fs::create_dir(&missing_counter).unwrap();
        fs::create_dir(missing_counter.join(format!("{stamp}-10"))).unwrap();
        assert_eq!(
            create_run(&missing_counter, time, "buck.litzsim", None)
                .unwrap()
                .1,
            format!("{stamp}-11")
        );
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            ids,
            [stamp.clone(), format!("{stamp}-1"), format!("{stamp}-2")]
        );
        assert!(valid_run_id(&ids[2]));
        let (date, clock) = stamp.split_once('-').unwrap();
        let field = |text: &str, range: std::ops::Range<usize>| text[range].parse::<u32>().unwrap();
        assert!(date.len() == 8 && clock.len() == 6, "{stamp}");
        assert!(field(date, 0..4) >= 2026);
        assert!((1..=12).contains(&field(date, 4..6)) && (1..=31).contains(&field(date, 6..8)));
        assert!(field(clock, 0..2) < 24 && field(clock, 2..4) < 60 && field(clock, 4..6) < 61);
    }

    #[test]
    fn listing_skips_runs_removed_while_reading_but_reports_other_errors() {
        let directory = std::env::temp_dir().join(format!("litzsim-list-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        let root = directory.join("runs/rc");
        let run = |id: &str, status: &[u8]| {
            let path = root.join(id);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join(STATUS), status).unwrap();
            fs::write(path.join(CONTROL), b"").unwrap();
            path
        };
        let failed = |id: &str| {
            json!({
                "runId": id, "circuit": "rc.litzsim", "startedAt": 0, "revision": "r", "state": "failed",
                "simulatedTime": 0.0, "stopTime": 1.0, "solverPid": null,
            })
            .to_string()
        };
        run("20261128-100000", failed("20261128-100000").as_bytes());
        let gone = run("20261128-110000", failed("20261128-110000").as_bytes());
        let admitting = root.join("20261128-120001");
        fs::create_dir(&admitting).unwrap();
        File::create_new(admitting.join(CONTROL)).unwrap();
        let mut session = Runs::default();
        // The owner has published progress but stalled while staging the next update.
        let mut progress = read_status(&gone).unwrap();
        progress.state = State::Running;
        let owner = control(&gone).unwrap();
        write_status(&gone, &progress).unwrap();
        let before = fs::read(gone.join(STATUS)).unwrap();
        fs::write(gone.join("status.json.tmp"), b"{").unwrap();
        ON_STATUS_WAIT.set(Some(Box::new(|| panic!("listing waited for status"))));
        let list = session.list(&directory).unwrap();
        assert_eq!(list["runs"].as_array().unwrap().len(), 2);
        assert_eq!(list["runs"][0]["state"], "running");
        assert_eq!(list["runs"][1]["state"], "failed");
        assert_eq!(fs::read(gone.join(STATUS)).unwrap(), before);

        // Restore the published file only after the unlocked read sees NotFound.
        let interrupt_read = || {
            let file = gone.join(STATUS);
            let saved = gone.join("saved.json");
            fs::rename(&file, &saved).unwrap();
            ON_STATUS_RETRY.set(Some(Box::new(move || fs::rename(saved, file).unwrap())));
        };
        interrupt_read();
        assert!(display_status(&gone).unwrap().state == State::Running);
        interrupt_read();
        let list = session.list(&directory).unwrap();
        assert_eq!(list["runs"][0]["state"], "running");

        // Contention can also start between the first read and recovery.
        let previous = published_status(&gone).unwrap();
        progress.simulated_time = 0.5;
        #[cfg(windows)]
        let reader = {
            use std::os::windows::fs::OpenOptionsExt;

            // Briefly deny replacement, as a reader on a share can do.
            let handle = OpenOptions::new()
                .read(true)
                .share_mode(1 | 2)
                .open(gone.join(STATUS))
                .unwrap();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(5));
                drop(handle);
            })
        };
        write_status(&gone, &progress).unwrap();
        #[cfg(windows)]
        reader.join().unwrap();
        interrupt_read();
        let latest = recover_status(&gone, previous, false).unwrap();
        assert!(latest.state == State::Running);
        assert_eq!(latest.simulated_time, 0.5);
        assert_eq!(
            session.list(&directory).unwrap()["runs"][0]["simulatedTime"],
            0.5
        );
        assert!(ON_STATUS_WAIT.take().is_some());
        drop(owner);
        let recovered = session.list(&directory).unwrap();
        assert_eq!(recovered["runs"][0]["error"]["code"], "supervisorExited");

        // Pruning can lock a folder that never published its first status.
        let pruning = control(&admitting).unwrap();
        assert_eq!(session.list(&directory).unwrap(), recovered);
        drop(pruning);

        // Deletion renames the folder away after the listing found its status.
        fs::remove_dir_all(&gone).unwrap();
        assert!(
            list_run(
                &gone,
                "20261128-110000".into(),
                None,
                &mut session.snapshots,
                listed_status(&gone),
            )
            .unwrap()
            .is_none()
        );

        // A run that is still there but unreadable fails the listing.
        let damaged = run("20261128-120000", b"{");
        assert_eq!(session.list(&directory).unwrap_err()["code"], "ioError");
        let owner = control(&damaged).unwrap();
        ON_STATUS_WAIT.set(Some(Box::new(|| panic!("listing waited for status"))));
        let err = session.list(&directory).unwrap_err();
        assert!(ON_STATUS_WAIT.take().is_some());
        drop(owner);
        assert_eq!(err["code"], "ioError", "{err}");
        assert!(err["message"].as_str().unwrap().contains(STATUS));

        // Several errors in a cold scan must still report the first in directory order.
        let folders = std::iter::once((
            damaged.canonicalize().unwrap(),
            "20261128-120000".to_owned(),
        ))
        .chain((2..=10).map(|id| {
            let id = id.to_string();
            (run(&id, b"[]"), id)
        }))
        .collect();
        let errors =
            session
                .snapshots
                .scan(folders, listed_status, |path, id, snapshots, status| {
                    list_run(path, id, None, snapshots, status)
                });
        assert_eq!(errors.unwrap_err(), err);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn admission_does_not_wait_for_supervisor_handshake() {
        if !save_test::run_in_isolated_process() {
            return;
        }
        let directory =
            std::env::temp_dir().join(format!("litzsim-admission-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let file = directory.join("rc.litzsim");
        fs::write(&file, include_bytes!("../../../examples/rc.litzsim")).unwrap();
        let document =
            Document::from_bytes(include_bytes!("../../../examples/rc.litzsim")).unwrap();
        let revision = document.revision();

        // In a unit test current_exe is the test runner. The private supervisor
        // arguments make it exit without initializing a solver or replying.
        let (first, mut child) = admit(&file, &document, &revision, None, false).unwrap();
        let path = Path::new(first["runDirectory"].as_str().unwrap());
        assert_eq!(first["state"], "running");
        assert_eq!(
            circuit::open(&path.join(SNAPSHOT)).unwrap().revision,
            revision
        );
        assert!(status(path).unwrap()["solverPid"].is_null());
        child.wait().unwrap();

        let failed = status(path).unwrap();
        assert_eq!(failed["state"], "failed");
        assert_eq!(failed["error"]["code"], "supervisorExited");
        let (next, mut child) = admit(&file, &document, &revision, None, false).unwrap();
        assert_ne!(first["runId"], next["runId"]);
        child.wait().unwrap();
        fs::remove_dir_all(directory).unwrap();
    }
}
