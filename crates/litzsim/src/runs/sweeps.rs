//! Sweep tables outlive individual waveforms. The circuit lease serializes
//! writers. A line per finished point avoids rewriting a growing table.
use super::{KEEP, Response, RunGroup, circuit_file, error, io_error, replace_json, unix_ms};
use litzsim_core::circuit::ac_sweep::measurement::{self, Pair};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

// Never put the source document into the table cloned for status polling.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct StoredSweep<'a> {
    #[serde(flatten)]
    table: &'a Value,
    measured_document: &'a Value,
}

pub(super) struct Journal {
    measured_document: Value,
    root: PathBuf,
    id: String,
    file: Mutex<io::Result<File>>,
}

fn published(path: &Path) -> io::Result<bool> {
    if path.extension().is_some_and(|ext| ext == "json") {
        return Ok(true);
    }
    let file = match File::open(path) {
        Ok(file) => file,
        // Final publication may have removed the journal during enumeration.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return path.with_extension("json").try_exists();
        }
        Err(e) => return Err(e),
    };
    let mut line = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut line)?;
    Ok(line.ends_with(b"\n"))
}

// Reservation and pruning must still count journals left before the first newline.
fn ids(root: &Path, published_only: bool) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        result => result?,
    };
    let mut ids = vec![];
    for entry in entries {
        let path = entry?.path();
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("json" | "jsonl")
        ) && let Some(id) = path.file_stem().and_then(|s| s.to_str())
            && id.bytes().all(|b| b.is_ascii_digit())
            && id.parse::<u128>().is_ok()
        {
            if published_only && !published(&path)? {
                continue;
            }
            ids.push(id.to_string());
        }
    }
    ids.sort_unstable_by_key(|id| std::cmp::Reverse(id.parse::<u128>().unwrap()));
    ids.dedup();
    Ok(ids)
}

// A map sweep measures an injected copy. Never make that copy the
// latest Bode sweep of the original circuit.
fn journal_root(group: &RunGroup, header: &Value) -> PathBuf {
    group.root.join(if header.get("mapRevision").is_some() {
        "map-sweeps"
    } else {
        "sweeps"
    })
}

pub(super) fn map_sweep(file: &Path, id: &str) -> Response {
    let (root, _) = circuit_file(file)?;
    load(&root.join("map-sweeps"), id)
}

impl Journal {
    pub(super) fn reserve(
        group: &RunGroup,
        header: &mut Value,
        occupied: impl Fn(&str) -> bool,
    ) -> Result<(), Value> {
        let root = journal_root(group, header);
        fs::create_dir_all(&root).map_err(io_error)?;
        let now = SystemTime::now();
        let stamp = now.duration_since(UNIX_EPOCH).map_err(io_error)?.as_nanos();
        // The circuit lease also covers a clock adjustment or a repeated tick.
        let latest = ids(&root, false)
            .map_err(io_error)?
            .first()
            .and_then(|s| s.parse::<u128>().ok())
            .unwrap_or(0);
        let mut id = stamp.max(
            latest
                .checked_add(1)
                .ok_or_else(|| error("ioError", "Sweep ID exhausted"))?,
        );
        while occupied(&id.to_string()) {
            id = id
                .checked_add(1)
                .ok_or_else(|| error("ioError", "Sweep ID exhausted"))?;
        }
        header["sweepId"] = json!(id.to_string());
        header["startedAt"] = json!(unix_ms(now));
        header["circuit"] = json!(group.circuit);
        if header["schemaVersion"] != 2 {
            header["state"] = json!("incomplete");
        }
        Ok(())
    }

    pub(super) fn start(
        group: &RunGroup,
        header: &Value,
        measured_document: Value,
    ) -> Result<Self, Value> {
        let root = journal_root(group, header);
        let id = header["sweepId"].as_str().unwrap().to_owned();
        let mut file = File::create_new(root.join(format!("{id}.jsonl"))).map_err(io_error)?;
        let mut bytes = serde_json::to_vec(&StoredSweep {
            table: header,
            measured_document: &measured_document,
        })
        .map_err(io_error)?;
        bytes.push(b'\n');
        file.write_all(&bytes).map_err(io_error)?;
        let journal = Self {
            measured_document,
            root,
            id,
            file: Mutex::new(Ok(file)),
        };
        journal.prune();
        Ok(journal)
    }

    pub(super) fn checkpoint(&self, table: &Value) -> Result<(), Value> {
        let mut bytes = serde_json::to_vec(table).map_err(io_error)?;
        bytes.push(b'\n');
        self.file
            .lock()
            .unwrap()
            .as_mut()
            .map_err(io_error)?
            .write_all(&bytes)
            .map_err(io_error)
    }

    fn prune(&self) {
        if let Ok(ids) = ids(&self.root, false) {
            for id in ids
                .iter()
                .filter(|id| **id != self.id)
                .filter(|id| {
                    self.root.ends_with("map-sweeps")
                        || load(&self.root, id).is_ok_and(|t| t["schemaVersion"] == 2)
                })
                .skip(KEEP - 1)
            {
                for ext in ["json", "jsonl"] {
                    let _ = fs::remove_file(self.root.join(format!("{id}.{ext}")));
                }
            }
        }
    }

    pub(super) fn append(&self, index: usize, row: &Value) {
        let mut file = self.file.lock().unwrap();
        if let Ok(f) = file.as_mut()
            && let Err(e) = f.write_all(format!("[{index},{row}]\n").as_bytes())
        {
            eprintln!("Could not save partial sweep: {e}");
            *file = Err(e);
        }
    }

    pub(super) fn finish(self, table: &Value) -> Result<(), Value> {
        let saved = StoredSweep {
            table,
            measured_document: &self.measured_document,
        };
        replace_json(&self.root, &format!("{}.json", self.id), &saved).map_err(io_error)?;
        self.prune();
        drop(self.file);
        let _ = fs::remove_file(self.root.join(format!("{}.jsonl", self.id)));
        Ok(())
    }
}

pub(super) fn public(mut t: Value) -> Value {
    if let Some(m) = t.as_object_mut() {
        m.remove("measuredDocument");
        m.remove("loopResult");
        for k in ["rows", "extra"] {
            if let Some(rows) = m.get_mut(k).and_then(Value::as_array_mut) {
                for row in rows {
                    if let Some(row) = row.as_object_mut() {
                        for key in ["spectrum", "heldSpectrum", "residualRms"] {
                            row.remove(key);
                        }
                    }
                }
            }
        }
    }
    t
}

fn versioned(root: &Path, id: &str) -> Response {
    let t = load(root, id)?;
    if t["schemaVersion"] != 2 {
        return Err(
            json!({"code":"unsupportedSweepVersion","path":"/sweepId","message":"Expected AC sweep version 2"}),
        );
    }
    if t["sweepId"] != id
        || !t["rows"].is_array()
        || !t["extra"].is_array()
        || !t["event"].is_object()
        || !t["measuredDocument"].is_object()
    {
        return Err(error("ioError", "Invalid AC sweep"));
    }
    Ok(t)
}

fn item(t: &Value) -> Value {
    json!({
        "sweepId":t["sweepId"],"startedAt":t["startedAt"],"state":t["state"],
        "blockId":t["blockId"],"gains":t["gains"],
        "settings":{"fixedLoad":t["settings"]["fixedLoad"],"periodic":t["settings"]["periodic"]},
        "summary":t["summary"]
    })
}

pub fn query(file: &Path, id: Option<&str>) -> Response {
    query_with_live(file, id, None)
}

pub(super) fn query_with_live(file: &Path, id: Option<&str>, live: Option<Value>) -> Response {
    let (root, _) = circuit_file(file)?;
    let dir = root.join("sweeps");
    if let Some(id) = id {
        let data = match live {
            Some(t) if t["sweepId"] == id => t,
            _ => versioned(&dir, id)?,
        };
        return Ok(json!({"ok":true,"sweep":public(data)}));
    }
    let mut list = vec![];
    if let Some(t) = &live {
        list.push(item(t))
    }
    for id in ids(&dir, true).map_err(io_error)? {
        if live.as_ref().is_some_and(|t| t["sweepId"] == id) {
            continue;
        }
        let t = match versioned(&dir, &id) {
            Ok(t) => t,
            Err(e) if e["code"] == "unsupportedSweepVersion" => continue,
            Err(e) => return Err(e),
        };
        list.push(item(&t));
        if list.len() == KEEP {
            break;
        }
    }
    Ok(json!({"ok":true,"sweeps":list}))
}

pub fn project(mut table: Value, pair: Pair) -> Response {
    measurement::select(&mut table, pair)?;
    Ok(json!({"ok":true,"sweep":public(table)}))
}

pub fn response(file: &Path, id: &str, pair: Pair) -> Response {
    project(for_tuning(file, id)?, pair)
}

pub(crate) fn for_tuning(file: &Path, id: &str) -> Response {
    let (root, _) = circuit_file(file)?;
    versioned(&root.join("sweeps"), id)
}

fn load(root: &Path, id: &str) -> Response {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(error("invalidRequest", "Invalid sweep ID"));
    }
    let path = root.join(format!("{id}.json"));
    let table: Value = match super::read_json(&path) {
        Ok(table) => table,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            match fs::read(root.join(format!("{id}.jsonl"))) {
                Ok(data) => partial(&data, id)?,
                // Publication can replace the journal between the two reads.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    super::read_json(&path).map_err(io_error)?
                }
                Err(e) => return Err(io_error(e)),
            }
        }
        Err(e) => return Err(io_error(e)),
    };
    Ok(table)
}

pub(super) fn refresh_directories(root: &Path, table: &mut Value) {
    let refresh = |row: &mut Value| {
        if let Some(run) = row["runId"].as_str().filter(|s| super::valid_run_id(s)) {
            let path = root.join(run);
            if !path.is_dir() {
                row["runDirectory"] = Value::Null;
                row["runDirectoryReason"] = json!("pruned");
            } else {
                row["runDirectory"] = json!(path);
            }
        }
    };
    if let Some(before) = table.get_mut("before") {
        refresh(before);
    }
    if let Some(rows) = table.get_mut("rows").and_then(Value::as_array_mut) {
        rows.iter_mut().for_each(refresh);
    }
}

fn partial(data: &[u8], id: &str) -> Response {
    // A process may exit partway through writing the last line.
    let mut lines = data.split_inclusive(|b| *b == b'\n');
    let first = lines.next().unwrap_or_default();
    if !first.ends_with(b"\n") {
        return Ok(json!({"sweepId":id,"state":"incomplete","ok":false,"rows":[]}));
    }
    let mut header: Value = serde_json::from_slice(first).map_err(io_error)?;
    if header["schemaVersion"] == 2 {
        let doc = header["measuredDocument"].take();
        if let Some(last) = lines.filter(|s| s.ends_with(b"\n")).last() {
            header = serde_json::from_slice(last).map_err(io_error)?;
        }
        if !header.is_object() {
            return Err(error("ioError", "Invalid AC journal"));
        }
        header["measuredDocument"] = doc;
        header["state"] = json!("incomplete");
        header["done"] = json!(true);
        header["event"]["type"] = json!("incomplete");
        return Ok(header);
    }
    let rows = header
        .get_mut("rows")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| error("ioError", "Missing sweep rows"))?;
    for line in lines.filter(|s| s.ends_with(b"\n")) {
        let (index, row): (usize, Value) = serde_json::from_slice(line).map_err(io_error)?;
        *rows
            .get_mut(index)
            .ok_or_else(|| error("ioError", "Invalid sweep index"))? = row;
    }
    if rows.iter().any(|r| !r.is_object()) {
        return Err(error("ioError", "Invalid sweep row"));
    }
    measurement::summarize(&mut header);
    Ok(header)
}
