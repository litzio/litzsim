//! One coordinator, one journal and one immutable source per sweep.
mod plan;
use super::{Progress, RunGroup, default_jobs};
use crate::runs::{
    Response, io_error,
    sweeps::{self, Journal},
};
use litzsim_core::circuit::{
    self, Document,
    ac_sweep::adaptive::{self, Event, ResultSet, Settings},
    step::ac_target,
};
pub use plan::preview;
pub(super) use plan::working_plan;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

pub(super) struct Plan {
    pub table: Value,
    measured_document: Value,
    prepared: ac_target::Prepared,
    inner: Option<(Document, ac_target::Request)>,
    loads: Option<Value>,
    settings: Settings,
}

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
fn listen() -> Result<(), Value> {
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, add: i32) -> i32;
    }
    extern "system" fn handler(event: u32) -> i32 {
        if event > 1 {
            return 0;
        }
        INTERRUPTED.store(true, Ordering::Release);
        1
    }
    // CLI only. The callback has static lifetime and performs no allocation.
    if unsafe { SetConsoleCtrlHandler(handler, 1) } == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok(())
}
#[cfg(unix)]
fn listen() -> Result<(), Value> {
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    extern "C" fn handler(_: i32) {
        INTERRUPTED.store(true, Ordering::Release)
    }
    if unsafe { signal(2, handler) } == usize::MAX {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    Ok(())
}

pub fn execute(file: &Path, options: &[OsString]) -> Response {
    let file = file.canonicalize().map_err(io_error)?;
    let source = circuit::open(&file).map_err(|e| json!(e))?;
    let mut plan = plan::cli(&source.document, options)?;
    let group = RunGroup::acquire(&file)?;
    #[cfg(any(windows, unix))]
    listen()?;
    Journal::reserve(&group, &mut plan.table, |_| false)?;
    Ok(status(run(plan, group, &Progress::default())?, true, false))
}

pub(super) fn status(table: Value, done: bool, stopping: bool) -> Value {
    let mut t = sweeps::public(table);
    t["ok"] = json!(true);
    if !done && stopping {
        t["state"] = json!("stopping");
    }
    t
}

fn stamp(table: &mut Value, kind: &str, start: Instant) {
    let e = &mut table["event"];
    e["seq"] = json!(e["seq"].as_u64().unwrap() + 1);
    e["type"] = json!(kind);
    e["elapsed_s"] = json!(start.elapsed().as_secs_f64());
}

fn update(t: &mut Value, r: &ResultSet, loads: Option<&Value>) {
    let mut data = json!(r);
    let confirmed = r
        .crossings
        .iter()
        .filter(|v| matches!(v["status"].as_str(), Some("confirmed" | "range")))
        .count();
    t["event"]["confirmed"] = json!(confirmed);
    t["event"]["remaining"] = data["remaining"].take();
    data.as_object_mut().unwrap().remove("remaining");
    if let Some(loads) = loads {
        data["operating"]["loads"] = loads.clone()
    }
    if t["settings"]["mode"] != "loop" {
        t["loopResult"] = json!({"crossings":data["crossings"],"summary":data["summary"]});
        data["crossings"] = json!([]);
        data["summary"] = adaptive::pending_summary(false);
    }
    t.as_object_mut()
        .unwrap()
        .append(data.as_object_mut().unwrap());
}

pub(super) fn run(plan: Plan, group: RunGroup, progress: &Progress) -> Response {
    run_in(plan, &group, progress)
}

pub(super) fn run_in(plan: Plan, group: &RunGroup, progress: &Progress) -> Response {
    let start = Instant::now();
    let Plan {
        mut table,
        measured_document,
        mut prepared,
        inner,
        mut settings,
        loads,
    } = plan;
    progress.lock().measured = measured_document.clone();
    let mut journal = Journal::start(group, &table, measured_document)?;
    let stopped = || progress.stopping() || INTERRUPTED.load(Ordering::Acquire);
    let mut save_error = None;
    let result = (|| {
        let mut slots = vec![];
        if let Some(budget) = progress.budget {
            if let Some(first) = progress.slot() {
                slots.push(first)
            }
            while !stopped() && slots.len() < settings.jobs.min(8) {
                let Some(extra) = budget.spare() else { break };
                slots.push(extra)
            }
            settings.jobs = slots.len().max(1);
        }
        if stopped() {
            return Err(Value::Null);
        }
        if let Some((doc, target)) = inner {
            prepared = ac_target::prepare(&doc, &target, stopped).map_err(|e| json!(e))?;
            table["operatingPoint"] = json!(prepared.operating_point);
        }
        let failed = AtomicBool::new(false);
        adaptive::measure(
            &prepared,
            &settings,
            &|| stopped() || failed.load(Ordering::Acquire),
            |event| {
                let kind = match event {
                    Event::Startup {
                        time,
                        channel,
                        unit,
                        samples,
                    } => {
                        table["event"]["simulated_s"] = json!(time);
                        table["event"]["trace"] =
                            json!({"channel":channel,"unit":unit,"samples":samples});
                        "startup"
                    }
                    Event::Operating(r) => {
                        update(&mut table, r, loads.as_ref());
                        "startup"
                    }
                    Event::High(r) => {
                        update(&mut table, r, loads.as_ref());
                        "high"
                    }
                    Event::Curve(r) => {
                        update(&mut table, r, loads.as_ref());
                        "curve"
                    }
                    Event::Crossings(r) => {
                        update(&mut table, r, loads.as_ref());
                        "crossings"
                    }
                };
                if kind != "startup" {
                    table["event"]["trace"] = Value::Null
                }
                stamp(&mut table, kind, start);
                if let Err(e) = journal.checkpoint(&table) {
                    save_error = Some(e);
                    failed.store(true, Ordering::Release);
                }
                let snapshot = table.clone();
                progress.lock().sweep = snapshot;
                #[cfg(test)]
                if let Some(observe) = progress.on_checkpoint {
                    observe(progress, &table);
                }
            },
        )
        .map_err(|e| json!(e))
    })();
    let terminal = if let Some(e) = save_error {
        table["error"] = e;
        "failed"
    } else if stopped() {
        "canceled"
    } else {
        match result {
            Err(e) => {
                table["error"] = e;
                "failed"
            }
            Ok(r) => {
                update(&mut table, &r, loads.as_ref());
                if r.rows.is_empty() {
                    "blocked"
                } else {
                    table["event"]["remaining"] = json!(0);
                    "completed"
                }
            }
        }
    };
    table["state"] = json!(terminal);
    table["done"] = json!(true);
    stamp(&mut table, terminal, start);
    journal.finish(&table)?;
    Ok(table)
}
