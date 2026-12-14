//! A serve connection owns its batches, just as it owns single runs.
use super::{Batch, Document, Row, Value, error, execute_with_progress, io_error, json};
use crate::runs::{Response, read_status, stop_request};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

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
    pub stopping: bool,
    pub current: Option<PathBuf>,
    rows: Vec<Value>,
}

#[derive(Default)]
pub(super) struct Progress(Mutex<State>);

impl Progress {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stopping(&self) -> bool {
        self.lock().stopping
    }

    pub fn finished(&self, row: &Row<'_>) {
        let mut state = self.lock();
        state.current = None;
        state.rows.push(json!(row));
    }

    fn stop(&self) -> Response {
        let mut state = self.lock();
        state.stopping = true;
        if let Some(path) = &state.current {
            stop_request(path)?;
        }
        Ok(json!({"ok":true}))
    }
}

struct Job {
    progress: Arc<Progress>,
    worker: JoinHandle<Response>,
    last_poll: Instant,
}

#[derive(Default)]
pub struct Jobs(HashMap<u64, Job>);

fn unknown() -> Value {
    error("unknownBatch", "스윕 실행을 찾을 수 없습니다.")
}

impl Jobs {
    pub fn start(
        &mut self,
        file: PathBuf,
        source: Document,
        expected: &str,
        batch: Batch,
    ) -> Response {
        batch.validate(&source, expected).map_err(|e| json!(e))?;
        let expected = expected.to_owned();
        self.0
            .retain(|_, job| !job.worker.is_finished() || job.last_poll.elapsed().as_secs() < 600);
        let mut id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        while self.0.contains_key(&id) {
            id += 1;
        }
        let progress = Arc::new(Progress::default());
        let observer = progress.clone();
        let worker = thread::Builder::new().spawn(move || {
            let table = execute_with_progress(&file, &source, &expected, &batch, Some(&observer))?;
            Ok(json!({"ok":true, "done":true, "rows":table.rows, "baseRevision":table.base_revision}))
        }).map_err(io_error)?;
        self.0.insert(
            id,
            Job {
                progress,
                worker,
                last_poll: Instant::now(),
            },
        );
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
        job.last_poll = Instant::now();
        let state = job.progress.lock();
        let current = state
            .current
            .as_deref()
            .and_then(|path| read_status(path).ok());
        Ok(
            json!({"ok":true,"done":false,"stopping":state.stopping,"current":current,"rows":state.rows}),
        )
    }

    pub fn stop(&self, id: u64) -> Response {
        self.0.get(&id).ok_or_else(unknown)?.progress.stop()
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        for job in self.0.values() {
            let _ = job.progress.stop();
        }
        for (_, job) in self.0.drain() {
            let _ = job.worker.join();
        }
    }
}
