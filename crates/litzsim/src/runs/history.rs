//! What each run of a circuit changed, read from the circuit snapshot in its folder.

use super::{
    Listed, Response, SNAPSHOT, State, Status, circuit_file, ok, read_json, read_status,
    run_folders,
};
use litzsim_core::circuit::{self, Document, RunInputs};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Snapshots by run folder. Run IDs are never reused and the snapshot of a
/// finished run does not change, so each is read and upgraded once.
#[derive(Default)]
pub(super) struct Snapshots(HashMap<PathBuf, Entry>);

struct Entry {
    revision: String,
    circuit: Option<String>,
    /// An AC sweep can restart an active run with another snapshot.
    finished: bool,
    /// None if the file is missing, damaged, from an unsupported version or
    /// not the circuit this run solved.
    snapshot: Option<Arc<Snapshot>>,
}

pub(super) struct Snapshot {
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
    _case_id: Option<String>,
    #[serde(rename = "injection")]
    injection: Option<Injection>,
    stimulus: Option<serde_json::Map<String, Value>>,
    operations: Option<Vec<Applied>>,
}

#[derive(Deserialize)]
struct Injection {
    #[serde(rename = "frequency_Hz")]
    _frequency: Option<f64>,
}

#[derive(Deserialize)]
struct Applied {
    #[serde(rename = "in")]
    _scope: Option<String>,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Operation {
    SetVariable {
        #[serde(rename = "name")]
        _name: String,
        #[serde(rename = "value")]
        _value: Value,
    },
    SetParameter {
        #[serde(rename = "id")]
        _id: String,
        #[serde(rename = "key")]
        _key: String,
        #[serde(rename = "value")]
        _value: Value,
    },
    SetSimulation {
        #[serde(rename = "key")]
        _key: String,
        #[serde(rename = "value")]
        _value: Value,
    },
    /// Structural edits of a compared circuit set no value to describe.
    #[serde(other)]
    Other,
}

/// What a sweep or analysis applied to its run, without the values resolved for every part.
fn case(path: &Path) -> Option<Value> {
    let record: Value = read_json(&path.join("case.json")).ok()?;
    let checked = Case::deserialize(&record).ok()?;
    // Only a batch case is nothing without its operations.
    if checked.injection.is_none() && checked.stimulus.is_none() && checked.operations.is_none() {
        return None;
    }
    let kind = if record.get("injection").is_some() {
        "acSweep"
    } else if record.get("stimulus").is_some() {
        "stepResponse"
    } else {
        "batch"
    };
    let mut case = json!({ "kind": kind, "caseId": record["caseId"] });
    if let Some(frequency) = record["injection"].get("frequency_Hz") {
        case["frequency_Hz"] = frequency.clone();
    }
    if let Some(operations) = &checked.operations {
        case["operations"] = operations
            .iter()
            .zip(record["operations"].as_array().into_iter().flatten())
            .filter(|(checked, _)| !matches!(checked.operation, Operation::Other))
            .map(|(_, operation)| operation.clone())
            .collect();
    }
    Some(case)
}

impl Snapshots {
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
                circuit: status.circuit.clone(),
                finished: !matches!(status.state, State::Running | State::Stopping),
                snapshot: snapshot.clone(),
            },
        );
        snapshot
    }

    /// Forgets runs of `circuit` that are no longer listed.
    pub(super) fn keep(&mut self, root: &Path, circuit: &str, runs: &[Listed]) {
        let listed: HashSet<_> = runs.iter().map(|(_, id, _)| root.join(id)).collect();
        self.0.retain(|path, entry| {
            path.parent() != Some(root)
                || entry.circuit.as_deref().is_some_and(|name| name != circuit)
                || listed.contains(path)
        });
    }

    fn get(&self, path: &Path) -> Option<&Snapshot> {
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
        } else if let Some((_, older, _)) = runs[index + 1..]
            .iter()
            .find(|(_, _, other)| !run["circuit"].is_null() && other["circuit"] == run["circuit"])
        {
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
    let (directory, circuit) = circuit_file(file)?;
    let current = document.run_inputs();
    let mut runs = serde_json::Map::new();
    for (path, id) in run_folders(&directory.join("runs"))? {
        // A run can be removed meanwhile. The listing reports a damaged status.
        let Ok(status) = read_status(&path) else {
            continue;
        };
        if status
            .circuit
            .as_deref()
            .is_some_and(|name| name != circuit)
        {
            continue;
        }
        let compared = match snapshots.read(&path, &status) {
            Some(snapshot) => json!({ "changes": current.changes_since(&snapshot.inputs) }),
            None => json!({ "unavailable": "snapshot" }),
        };
        runs.insert(id, compared);
    }
    Ok(ok(json!({
        "revision": document.revision(),
        "simulationRevision": document.simulation_revision(),
        "runs": runs,
    })))
}
