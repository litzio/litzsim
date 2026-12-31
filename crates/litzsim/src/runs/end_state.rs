//! The worker stages only the storage it actually solved. The supervisor
//! binds it to the run and worker build before publishing completed status.
use super::*;
use sha2::{Digest, Sha256};

const FILE: &str = "end-state.json";
pub(super) const PENDING: &str = "end-state.pending";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    revision: String,
    boundary: solver::EndState,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    version: u32,
    run_id: String,
    circuit: String,
    started_at: f64,
    revision: String,
    simulation_revision: String,
    build: Value,
    boundary: solver::EndState,
    sha256: String,
}

impl Record {
    // Include the run warnings: dropping a conflict must not make a run eligible.
    fn checksum(&self, warnings: &[solver::Warning]) -> io::Result<String> {
        let bytes = serde_json::to_vec(&(
            self.version,
            &self.run_id,
            &self.circuit,
            self.started_at,
            &self.revision,
            &self.simulation_revision,
            &self.build,
            &self.boundary,
            warnings,
        ))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

pub(super) fn stage(
    path: &Path,
    revision: String,
    boundary: solver::EndState,
) -> io::Result<String> {
    let bytes = serde_json::to_vec(&Pending { revision, boundary })?;
    File::create_new(path.join(PENDING))?.write_all(&bytes)?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

pub(super) fn publish(path: &Path, status: &Status, digest: &str) -> io::Result<()> {
    let (Some(build), Some(simulation_revision)) = (&status.build, &status.simulation_revision)
    else {
        return Ok(());
    };
    // Parse the same bytes we checked, even if the file is replaced.
    let bytes = fs::read(path.join(PENDING))?;
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(io::Error::other(
            "End state differs from the worker's output",
        ));
    }
    let pending: Pending = serde_json::from_slice(&bytes)?;
    if pending.revision != status.revision || pending.boundary.time_s != status.stop_time {
        return Err(io::Error::other("Mismatched end state"));
    }
    let mut record = Record {
        version: VERSION,
        run_id: status.run_id.clone(),
        circuit: status.circuit.clone(),
        started_at: status.started_at,
        revision: pending.revision,
        simulation_revision: simulation_revision.clone(),
        build: build.clone(),
        boundary: pending.boundary,
        sha256: String::new(),
    };
    record.sha256 = record.checksum(&status.warnings)?;
    replace_json(path, FILE, &record)
}

pub(super) fn discard(path: &Path, status: &Status) {
    // Recovery can also visit old runs that never produced this file.
    let Ok(record) = read_json::<Record>(&path.join(FILE)) else {
        return;
    };
    if record.run_id != status.run_id || record.started_at != status.started_at {
        return;
    }
    if let Err(error) = fs::remove_file(path.join(FILE))
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Failed to discard end state: {error}");
    }
}

fn unavailable(reason: &str, target: &str, message: &str) -> Value {
    json!({"code":"endStateUnavailable", "reason":reason, "targetId":target, "message":message})
}

fn load(path: &Path, status: &Status) -> Result<Record, Value> {
    if status.state != State::Completed {
        return Err(json!({"code":"runNotCompleted", "targetId":status.run_id,
            "reason":status.state, "message":"완료한 실행에서만 초기값을 가져올 수 있습니다."}));
    }
    if path.join("case.json").try_exists().map_err(io_error)? {
        return Err(unavailable(
            "runKind",
            &status.run_id,
            "일괄 실행과 측정 실행의 끝 상태는 적용할 수 없습니다.",
        ));
    }
    let damaged = || {
        unavailable(
            "damaged",
            FILE,
            "끝 상태가 손상됐거나 실행 기록과 맞지 않습니다. 다시 실행하세요.",
        )
    };
    let file = path.join(FILE);
    let record = match read_json::<Record>(&file) {
        Ok(record) => record,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(unavailable(
                "rerunRequired",
                FILE,
                "끝 상태 파일이 없습니다. 이 버전에서 회로를 다시 실행하세요.",
            ));
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
            ) =>
        {
            return Err(damaged());
        }
        Err(e) => return Err(file_error(&file, e)),
    };
    if record.version != VERSION
        || record.run_id != status.run_id
        || record.circuit != status.circuit
        || record.started_at != status.started_at
        || record.revision != status.revision
        || Some(&record.simulation_revision) != status.simulation_revision.as_ref()
        || Some(&record.build) != status.build.as_ref()
        || record.boundary.time_s != status.stop_time
        || status.simulated_time != status.stop_time
        || status.written_time != Some(status.stop_time)
        || record.checksum(&status.warnings).map_err(io_error)? != record.sha256
    {
        return Err(damaged());
    }
    let snapshot = circuit::open(&path.join(SNAPSHOT)).map_err(|e| json!(e))?;
    if snapshot.revision != record.revision
        || snapshot.document.simulation_revision() != record.simulation_revision
        || snapshot.document.stop_time_s() != status.stop_time
    {
        return Err(unavailable(
            "snapshotMismatch",
            SNAPSHOT,
            "실행 당시의 회로와 스냅샷이 다릅니다.",
        ));
    }
    Ok(record)
}

fn create_undo_directory(undo: &Path) -> Result<PathBuf, Value> {
    // The last component must be new. Resolve its existing parent before
    // checking all enclosing runs, including runs of another circuit.
    let directory = match undo.canonicalize() {
        Ok(existing) => existing,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let Some(name) = undo.file_name() else {
                return Err(file_error(undo, err));
            };
            let parent = undo
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            parent
                .canonicalize()
                .map_err(|e| file_error(parent, e))?
                .join(name)
        }
        Err(err) => return Err(file_error(undo, err)),
    };
    if directory.ancestors().any(|dir| {
        dir.file_name()
            .and_then(OsStr::to_str)
            .is_some_and(valid_run_id)
            && has_status(dir)
    }) {
        return Err(unavailable(
            "undoInRun",
            "--undo-dir",
            "자동 정리로 되돌리기 사본이 삭제될 수 있습니다. 실행 폴더 밖에 새 폴더를 지정하세요.",
        ));
    }
    fs::create_dir(&directory).map_err(|e| file_error(undo, e))?;
    Ok(directory)
}

pub fn apply_end_state(file: &Path, path: &Path, commit: Option<(&str, &Path)>) -> Response {
    let (root, circuit) = circuit_file(file)?;
    let path = path.canonicalize().map_err(|err| file_error(path, err))?;
    if path.parent() != Some(&root.canonicalize().map_err(io_error)?) {
        return Err(error("unknownRun", "이 회로에서 실행한 폴더를 지정하세요."));
    }
    // Keep retention and deletion from taking the source between checking
    // its snapshot and saving the edit. Use the same lock order as finish_run.
    let _admission = admission_lock(&root)?;
    let status = managed_status(&path)?;
    if !same_circuit(&root, &circuit, &status.circuit) {
        return Err(error("unknownRun", "이 회로에서 실행한 폴더를 지정하세요."));
    }
    let record = load(&path, &status)?;
    let bytes = fs::read(file).map_err(|e| file_error(file, e))?;
    let (document, upgraded) = Document::from_bytes_with_version(&bytes).map_err(|e| json!(e))?;
    if upgraded.is_some() {
        return Err(unavailable(
            "upgradeRequired",
            "version",
            "되돌리기 전에 파일 형식이 바뀌지 않도록 먼저 현재 형식으로 저장하세요.",
        ));
    }
    let revision = document.revision();
    let expected = commit.map_or(revision.as_str(), |(rev, _)| rev);
    let edited = record
        .boundary
        .apply(
            &document,
            expected,
            &record.simulation_revision,
            &status.warnings,
        )
        .map_err(|e| json!(e))?;
    let changes = edited
        .document
        .run_inputs()
        .changes_since(&document.run_inputs());
    let mut reply = json!({
        "revision":revision, "simulationRevision":record.simulation_revision,
        "source":{"runId":record.run_id, "time_s":record.boundary.time_s,
            "revision":record.revision, "simulationRevision":record.simulation_revision, "build":record.build},
        "changes":changes, "applied":commit.is_some(),
        "notice":"새 0초부터 실행합니다. 수치 적분 이력과 스위치 상태는 이어지지 않습니다.",
    });
    if let Some((_, undo)) = commit {
        let directory = create_undo_directory(undo)?;
        let previous = directory.join("previous.litzsim");
        let receipt = directory.join("receipt.json");
        let store = |dest: &Path, data: &[u8]| {
            File::create_new(dest)
                .and_then(|mut f| {
                    f.write_all(data)?;
                    f.sync_all()
                })
                .map_err(|e| file_error(dest, e))
        };
        store(&previous, &bytes)?;
        store(
            &receipt,
            &serde_json::to_vec_pretty(&edited.receipt).map_err(io_error)?,
        )?;
        let disk_revision = circuit::save(
            file,
            &edited.document,
            SaveMode::Replace {
                expected_disk_revision: &format!("{:x}", Sha256::digest(&bytes)),
            },
        )
        .map_err(|e| json!(e))?;
        reply["previous"] = json!(undo.join("previous.litzsim"));
        reply["receipt"] = json!(edited.receipt);
        reply["revision"] = json!(edited.receipt.after_revision);
        reply["diskRevision"] = disk_revision.into();
        reply["simulationRevision"] = edited.document.simulation_revision().into();
    }
    Ok(ok(reply))
}
