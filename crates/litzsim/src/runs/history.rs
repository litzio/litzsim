//! What each run of a circuit changed, read from the circuit snapshot in its folder.

use super::{
    Listed, Response, SNAPSHOT, State, Status, circuit_file, display_status, ok, read_json,
    run_folders,
};
use litzsim_core::circuit::{self, Document, RunInputs};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

/// Snapshots by run folder. Run IDs are never reused and the snapshot of a
/// finished run does not change, so each is read and upgraded once.
#[derive(Default)]
pub(super) struct Snapshots(HashMap<PathBuf, Entry>);

struct Entry {
    revision: String,
    /// An AC sweep can restart an active run with another snapshot.
    finished: bool,
    /// None if the file is missing, damaged, from an unsupported version or
    /// not the circuit this run solved.
    snapshot: Option<Arc<Snapshot>>,
}

pub(super) struct Snapshot {
    pub(super) disk_revision: String,
    revision: String,
    inputs: RunInputs,
    channel_paths: Option<BTreeMap<String, String>>,
    case: Option<Value>,
}

impl Snapshot {
    fn open(path: &Path, status: &Status) -> Option<Self> {
        // Opening upgrades older versions, so a format change is not a value change.
        let opened = circuit::open(&path.join(SNAPSHOT)).ok()?;
        // The status has the hash of the snapshot as its version wrote it.
        // Upgrading changes the document's revision but not that of the file.
        if ![&opened.disk_revision, &opened.revision].contains(&&status.revision) {
            return None;
        }
        Some(Self {
            disk_revision: opened.disk_revision,
            inputs: opened.document.run_inputs(),
            channel_paths: opened.document.recorded_channel_paths().ok(),
            revision: opened.revision,
            case: case(path),
        })
    }

    pub(super) fn channel_paths(&self, status: &Status) -> Option<&BTreeMap<String, String>> {
        self.channel_paths
            .as_ref()
            .filter(|_| self.revision == status.revision)
    }
}

/// The fields of `case.json` that the list describes. Whoever reads the list
/// can rely on their types: a record of another shape is left out.
#[derive(Deserialize)]
struct Case {
    #[serde(rename = "caseId")]
    case_id: Option<String>,
    #[serde(rename = "baseSimulationRevision")]
    base_simulation_revision: Option<String>,
    injection: Option<Injection>,
    stimulus: Option<serde_json::Map<String, Value>>,
    /// The definition a step response edits, written once for all of its operations.
    #[serde(rename = "in")]
    scope: Option<String>,
    operations: Option<Vec<Applied>>,
}

#[derive(Deserialize)]
struct Injection {
    #[serde(rename = "frequency_Hz")]
    frequency: Option<serde_json::Number>,
}

/// Written out again from these fields, so nothing unchecked is passed on.
#[derive(Deserialize, Serialize)]
struct Applied {
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Operation {
    SetVariable {
        name: String,
        value: Value,
    },
    SetParameter {
        id: String,
        key: String,
        value: Value,
    },
    SetSimulation {
        key: String,
        value: Value,
    },
    /// Structural edits of a compared circuit set no value to describe.
    #[serde(other)]
    Other,
}

impl Operation {
    fn has_valid_value(&self) -> bool {
        match self {
            Self::SetVariable { value, .. } => circuit::is_variable_value(value),
            Self::SetParameter { key, value, .. } => circuit::is_parameter_value(key, value),
            Self::SetSimulation { key, value } => circuit::is_simulation_value(key, value),
            Self::Other => true,
        }
    }
}

/// What a sweep or analysis applied to its run, without the values resolved for every part.
fn case(path: &Path) -> Option<Value> {
    let record: Case = read_json(&path.join("case.json")).ok()?;
    let kind = if record.injection.is_some() {
        "acSweep"
    } else if record.stimulus.is_some() {
        "stepResponse"
    } else {
        // Only a batch case is nothing without its operations.
        record.operations.as_ref()?;
        "batch"
    };
    let mut case = json!({ "kind": kind, "caseId": record.case_id });
    if let Some(revision) = record.base_simulation_revision {
        case["baseSimulationRevision"] = revision.into();
    }
    if let Some(frequency) = record.injection.and_then(|injection| injection.frequency) {
        case["frequency_Hz"] = frequency.into();
    }
    if let Some(mut operations) = record.operations {
        if !operations
            .iter()
            .all(|item| item.operation.has_valid_value())
        {
            return None;
        }
        operations.retain(|item| !matches!(item.operation, Operation::Other));
        if kind == "stepResponse" {
            for item in &mut operations {
                if item.scope.is_none() {
                    item.scope.clone_from(&record.scope);
                }
            }
        }
        case["operations"] = json!(operations);
    }
    Some(case)
}

/// Whether a run is one of a set: a condition of a batch of several, a row of a
/// screen's sweep, or a point of an analysis. The screens show such a run only
/// when asked. A batch of one condition is a run of its own, like `start`.
/// Records from before `caseCount` or of another shape do not tell, so they count as a set.
/// Admission writes the record before the status and nothing changes it later.
pub(super) fn grouped(path: &Path) -> io::Result<bool> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Origin {
        case_count: Option<u64>,
        injection: Option<serde::de::IgnoredAny>,
        stimulus: Option<serde::de::IgnoredAny>,
    }
    match read_json::<Origin>(&path.join("case.json")) {
        Ok(origin) => Ok(origin.case_count != Some(1)
            || origin.injection.is_some()
            || origin.stimulus.is_some()),
        Err(err) => match err.kind() {
            io::ErrorKind::NotFound => Ok(false),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => Ok(true),
            _ => Err(err),
        },
    }
}

impl Snapshots {
    /// Only uncached, finished runs can be read independently. Leave recovery
    /// and locked runs to the caller, in the original directory order.
    pub(super) fn scan<T: Send>(
        &mut self,
        folders: Vec<(PathBuf, String)>,
        serial_status: fn(&Path) -> Result<Status, Value>,
        read: impl Fn(&Path, String, &mut Self, Result<Status, Value>) -> Result<Option<T>, Value>
        + Sync,
    ) -> Result<Vec<T>, Value> {
        let mut ready: Vec<_> = folders.iter().map(|_| None).collect();
        let cold = folders.iter().filter(|(path, _)| self.get(path).is_none());
        // Avoid thread startup for small or already cached lists.
        if cold.take(8).count() == 8 && super::batch::default_jobs() > 1 {
            let queue = Mutex::new(folders.iter().zip(&mut ready));
            let work = || loop {
                let Some(((path, id), slot)) = queue.lock().unwrap().next() else {
                    break;
                };
                if self.get(path).is_some() {
                    continue;
                }
                let status = match super::try_read_status(path) {
                    Ok(Some(s)) if !matches!(s.state, State::Running | State::Stopping) => Ok(s),
                    Ok(_) => continue,
                    Err(err) => Err(err),
                };
                let mut local = Self::default();
                let result = read(path, id.clone(), &mut local, status);
                *slot = Some((result, local));
            };
            thread::scope(|scope| {
                for _ in 1..4.min(super::batch::default_jobs()) {
                    if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                        break;
                    }
                }
                work();
            });
        }
        // Publish snapshots only through the first error, as in a serial scan.
        let mut runs = Vec::new();
        for ((path, id), slot) in folders.into_iter().zip(ready) {
            let run = match slot {
                Some((result, local)) => {
                    self.0.extend(local.0);
                    result?
                }
                None => read(&path, id, self, serial_status(&path))?,
            };
            runs.extend(run);
        }
        Ok(runs)
    }

    pub(super) fn read(&mut self, path: &Path, status: &Status) -> Option<Arc<Snapshot>> {
        if let Some(entry) = self.0.get(path)
            && entry.finished
            && entry.revision == status.revision
            && let Some(snapshot) = &entry.snapshot
        {
            return Some(snapshot.clone());
        }
        let snapshot = Snapshot::open(path, status).map(Arc::new);
        self.0.insert(
            path.into(),
            Entry {
                revision: status.revision.clone(),
                finished: !matches!(status.state, State::Running | State::Stopping),
                snapshot: snapshot.clone(),
            },
        );
        snapshot
    }

    /// Forgets runs of this circuit that are no longer listed.
    pub(super) fn keep(&mut self, root: &Path, runs: &[Listed]) {
        let listed: HashSet<_> = runs.iter().map(|(_, id, _)| root.join(id)).collect();
        self.0
            .retain(|path, _| path.parent() != Some(root) || listed.contains(path));
    }

    pub(super) fn get(&self, path: &Path) -> Option<&Snapshot> {
        self.0.get(path)?.snapshot.as_deref()
    }
}

/// Adds to each listed run, newest first, the values a sweep applied and what
/// changed from the run before it.
pub(super) fn describe(root: &Path, runs: &mut [Listed], snapshots: &Snapshots) {
    let previous: Vec<_> = (0..runs.len())
        .map(|index| previous(root, runs, index, snapshots))
        .collect();
    for ((_, id, run), previous) in runs.iter_mut().zip(previous) {
        run["previous"] = previous;
        if let Some(case) = snapshots
            .get(&root.join(id))
            .and_then(|snapshot| snapshot.case.as_ref())
        {
            run["case"] = case.clone();
        }
    }
}

fn previous(root: &Path, runs: &[Listed], index: usize, snapshots: &Snapshots) -> Value {
    let (_, id, run) = &runs[index];
    let recorded = &run["previous"];
    let (relation, older) =
        if let Some(older) = recorded["runId"].as_str().filter(|older| older != id) {
            ("immediate", older)
        } else if recorded.as_object().is_some_and(|record| record.is_empty()) {
            return json!({ "relation": "first" });
        } else if let Some((_, older, _)) = runs.get(index + 1) {
            // The list already contains only runs of this circuit folder.
            // Runs between the two may have been removed. Say so instead of
            // presenting the oldest one left as the run before this one.
            ("remaining", older.as_str())
        } else {
            return json!({ "relation": "unknown" });
        };
    let mut result = json!({ "relation": relation, "runId": older });
    let kept = runs.iter().any(|(_, id, _)| id == older);
    let changes = match (
        snapshots.get(&root.join(id)),
        snapshots.get(&root.join(older)),
    ) {
        (None, _) => Err("snapshot"),
        _ if !kept => Err("removed"),
        (_, None) => Err("previousSnapshot"),
        (Some(run), Some(older)) => Ok(run.inputs.changes_since(&older.inputs)),
    };
    match changes {
        Ok(changes) => result["changes"] = json!(changes),
        Err(reason) => result["unavailable"] = reason.into(),
    }
    result
}

/// Changes from each run of the circuit file to `document`, by run ID.
pub(super) fn compare(file: &Path, document: &Document, snapshots: &mut Snapshots) -> Response {
    let (root, circuit) = circuit_file(file)?;
    let current = document.run_inputs();
    let runs = snapshots.scan(
        run_folders(&root)?,
        display_status,
        |path, id, snapshots, status| {
            // A run can be removed meanwhile. The listing reports a damaged status.
            let Ok(status) = status else {
                return Ok(None);
            };
            if !super::same_circuit(&root, &circuit, &status.circuit) {
                return Ok(None);
            }
            let compared = match snapshots.read(path, &status) {
                Some(snapshot) => json!({ "changes": current.changes_since(&snapshot.inputs) }),
                None => json!({ "unavailable": "snapshot" }),
            };
            Ok(Some((id, compared)))
        },
    )?;
    let runs: serde_json::Map<_, _> = runs.into_iter().collect();
    Ok(ok(json!({
        "revision": document.revision(),
        "simulationRevision": document.simulation_revision(),
        "runs": runs,
    })))
}
