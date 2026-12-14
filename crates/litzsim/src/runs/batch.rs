use super::{RESULT, State, admit_with_case, error, io_error, measure_waveform, recover_run};
use litzsim_core::{
    circuit::{
        Document,
        batch::{Batch, Case, Difference, Measure, Slope, Stat},
    },
    solver, waves,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row<'a> {
    pub case_id: &'a str,
    pub requested: &'a BTreeMap<String, f64>,
    applied: Value,
    pub status: &'static str,
    pub stage: Option<&'static str>,
    error: Option<Value>,
    warnings: Vec<solver::Warning>,
    run_id: Option<String>,
    run_directory: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_directory_reason: Option<&'static str>,
    pub measures: BTreeMap<&'a str, f64>,
    pub slopes: Vec<Cell<'a>>,
}

#[derive(Serialize)]
pub struct Cell<'a> {
    #[serde(flatten)]
    pub slope: &'a Slope,
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Table<'a> {
    ok: bool,
    base_revision: &'a str,
    pub rows: Vec<Row<'a>>,
}

/// Measure each result before retention can prune it on the next admission.
/// Keep only the table, not the waveforms.
pub fn execute<'a>(
    file: &Path,
    source: &Document,
    expected: &'a str,
    batch: &'a Batch,
) -> Result<Table<'a>, Value> {
    let differences = batch.validate(source, expected).map_err(|e| json!(e))?;
    let mut rows = Vec::new();
    for case in &batch.cases {
        let mut row = Row {
            case_id: &case.case_id,
            requested: &case.values,
            applied: Value::Null,
            status: "failed",
            stage: Some("candidate"),
            error: None,
            warnings: vec![],
            run_id: None,
            run_directory: None,
            run_directory_reason: None,
            measures: BTreeMap::new(),
            slopes: vec![],
        };
        match run_case(file, source, batch, case, &mut row) {
            Ok(()) => {
                row.status = "completed";
                row.stage = None;
            }
            Err(e) => row.error = Some(e),
        }
        rows.push(row);
    }
    let mut ok = rows.iter().all(|r| r.error.is_none());
    for diff in differences {
        let result = slope(&rows, &diff);
        ok &= result.is_ok();
        rows[diff.center].slopes.push(Cell {
            slope: diff.slope,
            value: result.as_ref().ok().copied(),
            reason: result.err(),
        });
    }
    // Both admission and publication can prune earlier cases.
    for row in &mut rows {
        if let Some(path) = &row.run_directory
            && !path.is_dir()
        {
            row.run_directory = None;
            row.run_directory_reason = Some("pruned");
        }
    }
    Ok(Table {
        ok,
        base_revision: expected,
        rows,
    })
}

fn run_case<'a>(
    file: &Path,
    source: &Document,
    batch: &'a Batch,
    case: &Case,
    row: &mut Row<'a>,
) -> Result<(), Value> {
    let (candidate, record) = batch.candidate(source, case).map_err(|e| json!(e))?;
    row.applied = record["applied"].clone();
    row.stage = Some("admission");
    let (accepted, mut child) =
        admit_with_case(file, &candidate, &candidate.revision(), true, Some(record))?;
    let path = Path::new(accepted["runDirectory"].as_str().expect("admitted run"));
    row.run_id = Some(accepted["runId"].as_str().expect("run ID").into());
    row.run_directory = Some(path.into());
    row.stage = Some("simulation");
    // wait() would close the owner's pipe and cancel the simulation.
    let _owner = child.stdin.take();
    child.wait().map_err(io_error)?;
    let status = recover_run(path)?;
    row.warnings = status.warnings;
    if status.state != State::Completed {
        return Err(status
            .error
            .unwrap_or_else(|| error("runNotCompleted", "Simulation did not complete")));
    }
    row.stage = Some("measurement");
    let wave = waves::read(&path.join(RESULT)).map_err(io_error)?;
    for m in &batch.measures {
        let value = measure(&wave, m).map_err(|mut e| {
            e["measure"] = json!(m.id);
            e
        })?;
        row.measures.insert(&m.id, value);
    }
    Ok(())
}

fn measure(wave: &waves::Waveform, m: &Measure) -> Result<f64, Value> {
    let mut rows = wave.rows();
    if rows.next().is_none_or(|r| r[0] > m.from.min(m.to))
        || wave.last_time().is_none_or(|t| t < m.from.max(m.to))
    {
        return Err(error(
            "incompleteInterval",
            "Recording does not cover the whole measurement interval",
        ));
    }
    let result = measure_waveform(wave, std::slice::from_ref(&m.channel), m.from, m.to)?;
    let stats = &result.channels[0];
    match m.stat {
        Stat::Average => stats.average,
        Stat::Rms => stats.rms,
        Stat::Minimum => stats.minimum,
        Stat::Maximum => stats.maximum,
    }
    .filter(|v| v.is_finite())
    .ok_or_else(|| error("invalidMeasurement", "No finite statistic"))
}

fn slope(rows: &[Row<'_>], diff: &Difference<'_>) -> Result<f64, String> {
    let value = |i: usize| {
        let row = &rows[i];
        if let Some(e) = &row.error {
            return Err(format!(
                "{} ({}) {}",
                row.case_id,
                row.stage.unwrap_or("failed"),
                e["message"].as_str().unwrap_or("unavailable")
            ));
        }
        Ok(row.measures[diff.slope.measure.as_str()])
    };
    value(diff.center)?;
    let result = (value(diff.plus)? - value(diff.minus)?) / diff.span;
    result
        .is_finite()
        .then_some(result)
        .ok_or_else(|| "Non-finite slope".into())
}
