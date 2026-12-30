//! How much space runs take, and clearing the ones the user confirmed. The
//! screens and the CLI list with [`list`] and remove with [`clear`], which checks
//! every run again under the admission lock that new runs, pins and names take.
use super::{
    ADMISSION, DELETING, Response, State, Status, active, admission_lock, circuit_folder,
    deletion_error, deletion_identity, directory_size, error, file_error, finish_deletion,
    holds_runs, io_error, kept, matches_circuit_folder, ok, recover_status, remove_run,
    run_folders, same_circuit, status_removed, try_folder_lock, unlocked_status, waves,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A run as the user saw it. The folder's identity tells it from another run
/// that later took the same ID, such as after `runs` was linked elsewhere.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Confirmed {
    pub run_id: String,
    pub identity: String,
}

struct Run {
    started: f64,
    id: String,
    path: PathBuf,
    final_wave: bool,
    circuit: String,
    /// Why the run always stays, as reported to the caller.
    hold: Option<&'static str>,
}

/// The runs of one circuit, newest first.
struct Group {
    circuit: String,
    runs: Vec<Run>,
    /// Runs the default choice keeps: the last one started, and the last with a
    /// waveform if that one has none. Empty when the circuit file is gone.
    last: Vec<String>,
    file_state: FileState,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum FileState {
    Present,
    Missing,
    /// The file is not here, but that does not prove it is gone.
    Unknown,
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_symlink())
}

/// Only a folder that answers can say that a file is gone, and only for its own
/// runs. A linked `runs` folder may hold the runs of circuits in other folders,
/// and a run does not record which folder its circuit file was in.
fn file_state(directory: &Path, circuit: &str) -> FileState {
    match directory.join(circuit).symlink_metadata() {
        Ok(_) => FileState::Present,
        Err(err)
            if err.kind() == io::ErrorKind::NotFound
                // Windows reports a missing drive or folder as 3, not as 2.
                && (cfg!(not(windows)) || err.raw_os_error() == Some(2))
                && !is_link(&directory.join("runs"))
                && directory.join("runs").is_dir() =>
        {
            FileState::Missing
        }
        Err(_) => FileState::Unknown,
    }
}

fn linked() -> Value {
    error(
        "runFolderLinked",
        "회로의 결과 폴더만 다른 위치에 연결되어 있어 비울 수 없습니다. 대신 runs 폴더 전체를 연결하세요.",
    )
}

fn mismatched() -> Value {
    error(
        "runFolderMismatch",
        "결과 폴더의 이름이 실행 기록의 회로와 달라 비울 수 없습니다. 옮기거나 복사한 결과는 직접 확인하세요.",
    )
}

fn nested() -> Value {
    error(
        "runHoldsRuns",
        "실행 폴더 안에 따로 실행한 결과(runs)가 있어 비우지 않습니다. 필요한 결과인지 직접 확인하세요.",
    )
}

fn problem(folder: &Path, run: Option<&str>, cause: Value) -> Value {
    let mut entry = json!({
        "folder": folder.file_name().map(OsStr::to_string_lossy),
        "error": cause,
    });
    if let Some(id) = run {
        entry["runId"] = id.into();
    }
    entry
}

/// The runs in one `runs/<circuit>` folder by circuit. What cannot be matched to
/// a circuit is left out of the groups and explained instead. Without `settle`
/// the caller holds the admission lock.
fn scan(directory: &Path, root: &Path, settle: bool) -> Result<(Vec<Group>, Vec<Value>), Value> {
    if is_link(root) {
        return Ok((Vec::new(), vec![problem(root, None, linked())]));
    }
    let resolved = root.canonicalize().map_err(|err| file_error(root, err))?;
    let mut problems = Vec::new();
    let mut runs = Vec::new();
    let mut foreign = false;
    for (path, id) in run_folders(root)? {
        if is_link(&path) {
            problems.push(problem(root, Some(&id), linked()));
            continue;
        }
        let read = unlocked_status(&path).and_then(|status: Status| {
            if status.run_id != id || !matches_circuit_folder(&resolved, &status.circuit) {
                foreign = true;
                return Ok(None);
            }
            // A run whose supervisor died is finished. Settle it as listings do.
            if settle {
                recover_status(&path, status, false).map(Some)
            } else {
                Ok(Some(status))
            }
        });
        match read {
            Ok(Some(status)) => {
                let hold = if matches!(status.state, State::Running | State::Stopping) {
                    Some("running")
                } else if kept(&path) {
                    Some("kept")
                } else if holds_runs(&path) {
                    problems.push(problem(root, Some(&id), nested()));
                    Some("nested")
                } else {
                    None
                };
                runs.push(Run {
                    started: status.started_at,
                    hold,
                    final_wave: status.has_final_wave(),
                    circuit: status.circuit,
                    id,
                    path,
                });
            }
            Ok(None) => (),
            Err(_) if status_removed(&path) => (),
            Err(cause) => problems.push(problem(root, Some(&id), cause)),
        }
    }
    if foreign {
        problems.push(problem(root, None, mismatched()));
    }
    runs.sort_by(|a, b| {
        b.started
            .total_cmp(&a.started)
            .then_with(|| b.id.cmp(&a.id))
    });
    let mut groups: Vec<Group> = Vec::new();
    for run in runs {
        match groups
            .iter_mut()
            .find(|group| same_circuit(root, &group.circuit, &run.circuit))
        {
            Some(group) => group.runs.push(run),
            None => groups.push(Group {
                file_state: file_state(directory, &run.circuit),
                circuit: run.circuit.clone(),
                runs: vec![run],
                last: Vec::new(),
            }),
        }
    }
    for group in &mut groups {
        hold_batch(root, group, settle)?;
        group.last = last(group);
    }
    Ok((groups, problems))
}

/// A batch measures a run after it completed, so the runs of batches stay while
/// anything holds the circuit. A record that says it is running does not tell
/// who that is: its supervisor may have died before the batch started.
fn hold_batch(root: &Path, group: &mut Group, settle: bool) -> Result<(), Value> {
    let case = |run: &Run| run.path.join("case.json").exists();
    if !group.runs.iter().any(|run| run.hold.is_none() && case(run)) {
        return Ok(());
    }
    // Test the circuit's lock only with admission held, or a run starting now
    // would find it taken. `clear` always gets here with admission.
    let admission = if settle {
        try_folder_lock(root, ADMISSION)?
    } else {
        None
    };
    // If a listing cannot take admission, it cannot rule out an active batch.
    if (settle && admission.is_none()) || try_folder_lock(root, &active(&group.circuit))?.is_none()
    {
        for run in &mut group.runs {
            if run.hold.is_none() && case(run) {
                run.hold = Some("batch");
            }
        }
    }
    Ok(())
}

fn last(group: &Group) -> Vec<String> {
    if group.file_state == FileState::Missing {
        return Vec::new();
    }
    let newest = group.runs.first();
    let shown = group
        .runs
        .iter()
        .find(|run| run.final_wave && waves::summary(&run.path.join(super::RESULT)).is_ok());
    let mut ids: Vec<_> = newest
        .into_iter()
        .chain(shown)
        .filter(|run| run.hold.is_none())
        .map(|run| run.id.clone())
        .collect();
    ids.dedup();
    ids
}

/// The folder and name of a circuit file, which may be gone.
fn locate(file: &Path) -> Result<(PathBuf, String), Value> {
    let invalid = || error("invalidRequest", "Expected a circuit file name");
    let known = file.canonicalize().ok();
    let (directory, name) = match &known {
        Some(file) => (file.parent().ok_or_else(invalid)?.to_path_buf(), file),
        None => {
            let parent = file.parent().ok_or_else(invalid)?;
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            let directory = parent
                .canonicalize()
                .map_err(|err| file_error(parent, err))?;
            (directory, &file.to_path_buf())
        }
    };
    let name = name
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(invalid)?;
    Ok((directory, name.to_owned()))
}

fn describe(directory: &Path, root: &Path, group: &Group) -> io::Result<Option<Value>> {
    let (mut bytes, mut kept, mut running, mut batch, mut nested) = (0, 0, 0, 0, 0);
    let mut removable = Vec::new();
    let mut count = 0;
    for run in &group.runs {
        let measured = directory_size(&run.path)
            .and_then(|size| Ok((size, deletion_identity::read(&run.path)?)));
        let (size, identity) = match measured {
            Ok(measured) => measured,
            Err(_) if status_removed(&run.path) => continue,
            Err(err) => return Err(err),
        };
        count += 1;
        bytes += size;
        match run.hold {
            Some("running") => running += 1,
            Some("batch") => batch += 1,
            Some("nested") => nested += 1,
            Some(_) => kept += 1,
            None => {
                removable.push(json!({ "runId": run.id, "identity": identity, "sizeBytes": size }))
            }
        }
    }
    if count == 0 {
        return Ok(None);
    }
    Ok(Some(json!({
        "file": directory.join(&group.circuit), "circuit": group.circuit,
        "fileState": group.file_state, "folderId": deletion_identity::read(root)?,
        "lastStartedAt": group.runs.first().map(|run| run.started.clamp(0.0, super::LAST_DATE)),
        "runs": count, "sizeBytes": bytes, "keptRuns": kept, "activeRuns": running,
        "batchRuns": batch, "nestedRuns": nested,
        "removable": removable, "lastRuns": group.last,
    })))
}

/// Space used by the runs beside the circuits of a folder, or by one circuit's
/// runs. `removable` holds every run that can go, `lastRuns` the ones among
/// them that stay unless the user gives up the last run too.
pub fn list(path: &Path) -> Response {
    if path.is_dir() {
        let mut circuits = Vec::new();
        let mut problems = Vec::new();
        let entries = match fs::read_dir(path.join("runs")) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound && !is_link(&path.join("runs")) => {
                return Ok(ok(json!({ "circuits": [], "problems": [] })));
            }
            Err(err) => return Err(file_error(&path.join("runs"), err)),
        };
        for entry in entries {
            let root = entry.map_err(io_error)?.path();
            if !root.is_dir() && !is_link(&root) {
                continue;
            }
            // One folder that cannot be read must not hide the others.
            let read = scan(path, &root, true).and_then(|(groups, found)| {
                problems.extend(found);
                groups
                    .iter()
                    .filter_map(|group| describe(path, &root, group).transpose())
                    .collect::<io::Result<Vec<_>>>()
                    .map_err(|err| file_error(&root, err))
            });
            match read {
                Ok(found) => circuits.extend(found),
                Err(cause) => problems.push(problem(&root, None, cause)),
            }
        }
        return Ok(ok(json!({ "circuits": circuits, "problems": problems })));
    }
    let (directory, name) = locate(path)?;
    let runs = directory.join("runs");
    if is_link(&runs) {
        // A link without its target is not an empty folder.
        fs::metadata(&runs).map_err(|err| file_error(&runs, err))?;
    }
    let root = runs.join(circuit_folder(&name));
    if !is_link(&root) && !root.try_exists().map_err(io_error)? {
        // A misspelled name must not read as a circuit without runs.
        path.symlink_metadata()
            .map_err(|err| file_error(path, err))?;
        return Ok(ok(json!({ "circuits": [], "problems": [] })));
    }
    let (groups, problems) = scan(&directory, &root, true)?;
    let mut circuits = Vec::new();
    for group in groups
        .iter()
        .filter(|group| same_circuit(&root, &name, &group.circuit))
    {
        let shown = path.parent().unwrap_or(Path::new(""));
        circuits.extend(describe(shown, &root, group).map_err(|err| file_error(&root, err))?);
    }
    Ok(ok(json!({ "circuits": circuits, "problems": problems })))
}

/// Removes the confirmed runs of a circuit that can still go. A run that was
/// pinned, named or replaced since, or got runs of its own inside, stays. So does
/// the last one if it is to be kept.
/// So does one another program has open, without holding up the others.
pub fn clear(file: &Path, confirmed: &[Confirmed], keep_last: bool) -> Response {
    let (directory, name) = locate(file)?;
    let runs = directory.join("runs");
    let root = runs.join(circuit_folder(&name));
    if is_link(&root) {
        return Err(linked());
    }
    // From here on work in the folder found now, even if a link moves away.
    let resolved = match root.canonicalize() {
        Ok(resolved) => resolved,
        Err(err) if err.kind() == io::ErrorKind::NotFound && !is_link(&runs) => {
            let left: Vec<_> = confirmed.iter().map(|run| left(run, "missing")).collect();
            return Ok(ok(json!({ "removed": [], "sizeBytes": 0, "left": left })));
        }
        Err(err) => return Err(file_error(&root, err)),
    };
    if !matches_circuit_folder(&resolved, &name) {
        return Err(mismatched());
    }
    let _admission = admission_lock(&resolved)?;
    // Continue deletions that were interrupted, as automatic pruning does.
    for entry in fs::read_dir(&resolved).map_err(io_error)?.flatten() {
        if let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(DELETING))
        {
            finish_deletion(&entry.path(), id);
        }
    }
    let (groups, _) = scan(&directory, &resolved, false)?;
    let group = groups
        .iter()
        .find(|group| same_circuit(&resolved, &name, &group.circuit));
    let mut removed = Vec::new();
    let mut stay = Vec::new();
    let mut bytes = 0;
    for wanted in confirmed.iter().rev() {
        let found = group.and_then(|group| group.runs.iter().find(|run| run.id == wanted.run_id));
        let reason = match found {
            None => Some("missing"),
            Some(run) => run.hold.or_else(|| {
                let last = group.is_some_and(|group| group.last.contains(&run.id));
                (keep_last && last).then_some("last")
            }),
        };
        if let Some(reason) = reason {
            stay.push(left(wanted, reason));
            continue;
        }
        let path = resolved.join(&wanted.run_id);
        if !deletion_identity::read(&path).is_ok_and(|identity| identity == wanted.identity) {
            stay.push(left(wanted, "changed"));
            continue;
        }
        let size = directory_size(&path).unwrap_or(0);
        match remove_run(&resolved, &wanted.run_id, Some(&wanted.identity)) {
            Ok(()) => {
                // Files that could not be erased yet still take their space.
                let trash = resolved.join(format!("{}{DELETING}", wanted.run_id));
                bytes += size.saturating_sub(directory_size(&trash).unwrap_or(0));
                removed.push(&wanted.run_id);
            }
            Err(super::RemovalError::Nested) => stay.push(left(wanted, "nested")),
            Err(err) => {
                let mut entry = left(wanted, "inUse");
                entry["error"] = deletion_error(&wanted.run_id, err);
                stay.push(entry);
            }
        }
    }
    Ok(ok(
        json!({ "removed": removed, "sizeBytes": bytes, "left": stay }),
    ))
}

/// The command line form of [`list`] and [`clear`]. It lists what would go with a
/// revision of exactly those runs, and removes them only for that revision.
pub fn command(path: &Path, keep_last: bool, expected: Option<&str>) -> Response {
    let listed = list(path)?;
    let mut digest = Sha256::new();
    let mut circuits = Vec::new();
    let (mut count, mut bytes) = (0, 0);
    for mut circuit in listed["circuits"].as_array().cloned().unwrap_or_default() {
        let last: Vec<String> =
            serde_json::from_value(circuit["lastRuns"].take()).map_err(io_error)?;
        let mut size = 0;
        let mut chosen = Vec::new();
        for run in circuit["removable"].as_array().into_iter().flatten() {
            let id = run["runId"].as_str().unwrap_or_default();
            if keep_last && last.iter().any(|kept| kept == id) {
                continue;
            }
            size += run["sizeBytes"].as_u64().unwrap_or(0);
            let identity = run["identity"].as_str().unwrap_or_default();
            digest.update(format!("{id}\n{identity}\n"));
            chosen.push(Confirmed {
                run_id: id.into(),
                identity: identity.into(),
            });
        }
        count += chosen.len();
        bytes += size;
        let fields = circuit.as_object_mut().expect("circuit object");
        for internal in ["removable", "folderId", "lastRuns"] {
            fields.remove(internal);
        }
        if keep_last {
            circuit["lastRuns"] = json!(last);
        }
        circuit["remove"] = chosen.iter().map(|run| run.run_id.as_str()).collect();
        circuit["removeBytes"] = size.into();
        circuits.push((circuit, chosen));
    }
    let revision = format!("{:x}", digest.finalize());
    let Some(expected) = expected else {
        let circuits: Vec<_> = circuits.into_iter().map(|(circuit, _)| circuit).collect();
        return Ok(ok(json!({
            "revision": revision, "removeRuns": count, "removeBytes": bytes,
            "circuits": circuits, "problems": listed["problems"],
        })));
    };
    if expected != revision {
        return Err(error(
            "runsChanged",
            "The runs to remove changed since they were listed. Nothing was removed. Run clear without --expect and check them again.",
        ));
    }
    let (mut removed, mut freed, mut left) = (0, 0, 0);
    let mut failed = false;
    let mut results = Vec::new();
    for (circuit, chosen) in circuits.iter().filter(|(_, chosen)| !chosen.is_empty()) {
        let file = &circuit["file"];
        let path = PathBuf::from(file.as_str().unwrap_or_default());
        let mut result = clear(&path, chosen, keep_last).unwrap_or_else(|cause| {
            failed = true;
            json!({ "error": cause })
        });
        removed += result["removed"].as_array().map_or(0, Vec::len);
        freed += result["sizeBytes"].as_u64().unwrap_or(0);
        left += result["left"].as_array().map_or(0, Vec::len);
        result["file"] = file.clone();
        result.as_object_mut().expect("result object").remove("ok");
        results.push(result);
    }
    Ok(json!({
        "ok": !failed && left == 0, "removedRuns": removed, "sizeBytes": freed, "leftRuns": left,
        "circuits": results, "problems": listed["problems"],
    }))
}

fn left(run: &Confirmed, reason: &str) -> Value {
    json!({ "runId": run.run_id, "reason": reason })
}
