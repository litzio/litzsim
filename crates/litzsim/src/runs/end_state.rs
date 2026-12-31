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

pub(super) fn stage(path: &Path, revision: String, boundary: solver::EndState) -> io::Result<()> {
    let bytes = serde_json::to_vec(&Pending { revision, boundary })?;
    fs::write(path.join(PENDING), bytes)
}

pub(super) fn publish(path: &Path, status: &Status) -> io::Result<()> {
    let (Some(build), Some(simulation_revision)) = (&status.build, &status.simulation_revision)
    else {
        return Ok(());
    };
    let pending: Pending = read_json(&path.join(PENDING))?;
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

pub(super) fn discard(path: &Path) {
    if let Err(error) = fs::remove_file(path.join(FILE))
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Failed to discard end state: {error}");
    }
}
