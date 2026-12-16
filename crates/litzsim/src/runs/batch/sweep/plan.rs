use super::{Plan, Response, default_jobs, error, peak_window};
use litzsim_core::{
    circuit::{
        Document,
        ac_sweep::{
            self,
            measurement::{RETRY_CYCLES, RETRY_DB, RETRY_DEG},
        },
        step::ac_target,
    },
    solver,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, ffi::OsString};

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Settings {
    target: Option<ac_target::Request>,
    points: Option<usize>,
    block_id: Option<String>,
    mode: Option<String>,
    input: Option<String>,
    output: Option<String>,
    #[serde(rename = "from_Hz")]
    from: Option<f64>,
    #[serde(rename = "to_Hz")]
    to: Option<f64>,
    per_decade: Option<usize>,
    peak: Option<f64>,
    #[serde(rename = "warmup_s")]
    warm: Option<f64>,
    #[serde(rename = "minSettle_s")]
    wait: Option<f64>,
    settle_cycles: Option<usize>,
    cycles: Option<usize>,
    jobs: Option<usize>,
}

pub(super) fn invalid(msg: impl Into<String>) -> Value {
    error("invalidRequest", msg)
}

fn parse(raw: &str) -> Result<Settings, Value> {
    serde_json::from_str(raw).map_err(|e| invalid(e.to_string()))
}

pub fn preview(source: &Document, raw: &str) -> Response {
    let mut reply = json!({"ok":true,"revision":source.revision(),
        "candidates":source.configured_injections(),"channels":{},
        "frequencies_Hz":[], "count":0,"aboveRecommendedBand":[],"frequencyOutOfRange":[]});
    let inspect = (|| -> Result<(), Value> {
        let settings = parse(raw)?;
        if settings.block_id.is_none() && settings.target.is_none() {
            if let Ok(units) = source.recorded_channel_units() {
                reply["channels"] = json!(units);
            }
            return Ok(());
        }
        request_plan(source, settings, None, Some(&mut reply))?;
        Ok(())
    })();
    if let Err(err) = inspect {
        reply["error"] = err;
    }
    Ok(reply)
}

pub(super) fn cli_plan(source: &Document, options: &[OsString]) -> Result<Plan, Value> {
    let mut args = BTreeMap::new();
    let mut iter = options.iter();
    while let Some(arg) = iter.next() {
        let key = arg
            .to_str()
            .ok_or_else(|| invalid("Expected UTF-8 option"))?;
        let value = if key == "--loop" {
            ""
        } else {
            iter.next()
                .and_then(|v| v.to_str())
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or_else(|| invalid(format!("Missing value for {key}")))?
        };
        if args.insert(key, value).is_some() {
            return Err(invalid(format!("Duplicate {key}")));
        }
    }
    let block_id = args.remove("--inject").map(String::from);
    let loop_gain = args.remove("--loop").is_some();
    let input = args.remove("--input").map(String::from);
    let mut output = args.remove("--output").map(String::from);
    let target = if block_id.is_none() {
        if loop_gain || input.is_some() {
            return Err(invalid("--loop and --input require --inject"));
        }
        Some(ac_target::Request {
            block_id: args.remove("--block").map(String::from),
            pin: args.remove("--pin").map(String::from),
            net: args.remove("--net").map(String::from),
            inject_at: args.remove("--inject-at").map(String::from),
            output: output.take(),
            reference: args.remove("--reference").map(String::from),
        })
    } else {
        if (loop_gain && (input.is_some() || output.is_some())) || (!loop_gain && output.is_none())
        {
            return Err(invalid(
                "Specify --loop or --output CHANNEL [--input CHANNEL]",
            ));
        }
        None
    };
    let mut number = |key: &str| match args.remove(key) {
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.)
            .map(Some)
            .ok_or_else(|| invalid(format!("Expected finite nonnegative {key}"))),
        None => Ok(None),
    };
    let from = number("--from-hz")?;
    let to = number("--to-hz")?;
    let warm = number("--warmup-s")?;
    let wait = number("--min-settle-s")?;
    let peak = number("--peak")?;

    let mut count = |key: &str| match args.remove(key) {
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0 || key == "--settle-cycles")
            .map(Some)
            .ok_or_else(|| invalid(format!("Invalid count for {key}"))),
        None => Ok(None),
    };
    let points = count("--points")?;
    let per_decade = count("--per-decade")?;
    let settle_cycles = count("--settle-cycles")?;
    let cycles = count("--cycles")?;
    let jobs = count("--jobs")?;
    if let Some(key) = args.keys().next() {
        return Err(invalid(format!("Unknown option {key}")));
    }
    let settings = Settings {
        mode: block_id
            .as_ref()
            .map(|_| if loop_gain { "loop" } else { "transfer" }.into()),
        block_id,
        target,
        points,
        input,
        output,
        from,
        to,
        warm,
        wait,
        peak,
        per_decade,
        settle_cycles,
        cycles,
        jobs,
    };
    if let Some(id) = &settings.block_id {
        let reference = solver::injection_reference_hz(source, id).map_err(|e| json!(e))?;
        prepare(source, settings, reference, None, None)
    } else {
        request_plan(source, settings, None, None)
    }
}

fn validate_range(from: f64, to: f64, peak: Option<f64>) -> Result<(), Value> {
    if from <= 0. || from > to || peak == Some(0.) {
        return Err(invalid("Expected 0 < from-hz <= to-hz and positive peak"));
    }
    Ok(())
}

pub(in crate::runs::batch) fn working_plan(
    source: &Document,
    expected: &str,
    raw: &str,
) -> Result<Plan, Value> {
    let actual = source.revision();
    if actual != expected {
        return Err(
            json!({"code":"revisionConflict","message":"Circuit revision conflict","expected":expected,"actual":actual}),
        );
    }
    Ok(request_plan(source, parse(raw)?, None, None)?.with_rows())
}

pub(in crate::runs::batch) fn map_plan(
    source: &Document,
    raw: &str,
    reference: f64,
) -> Result<Plan, Value> {
    Ok(request_plan(source, parse(raw)?, Some(reference), None)?.with_rows())
}

fn request_plan(
    source: &Document,
    mut options: Settings,
    reference: Option<f64>,
    mut preview: Option<&mut Value>,
) -> Result<Plan, Value> {
    let mut prepared = None;
    if let Some(target) = &options.target {
        if options.block_id.is_some()
            || options.mode.is_some()
            || options.input.is_some()
            || options.output.is_some()
        {
            return Err(invalid(
                "Use either target or blockId with mode, input and output",
            ));
        }
        let copy = ac_target::preview(source, target).map_err(|e| json!(e))?;
        let selection = &copy.selection;
        options.block_id = Some(selection.injection.clone());
        if !selection.selected.loop_gain {
            options.mode = Some("transfer".into());
            options.input = Some(selection.selected.reference.clone());
            options.output = Some(selection.selected.output.clone());
        }
        if let Some(reply) = preview.as_deref_mut() {
            reply["selection"] = json!(selection);
        }
        prepared = Some(copy);
    }
    let (reference, units) = if let Some(copy) = &prepared {
        let units = copy
            .selection
            .signals
            .iter()
            .map(|(name, signal)| (name.clone(), signal.unit))
            .collect();
        (copy.reference_hz, units)
    } else {
        let id = options
            .block_id
            .as_deref()
            .ok_or_else(|| invalid("Specify blockId"))?;
        let reference = match reference {
            Some(hz) => hz,
            None => solver::injection_reference_hz(source, id).map_err(|e| json!(e))?,
        };
        let mut units = source.recorded_channel_units().map_err(|e| json!(e))?;
        for suffix in ["in", "out"] {
            units.insert(format!("{id}_{suffix}"), "1");
        }
        (reference, units)
    };
    if let Some(reply) = preview.as_deref_mut() {
        reply["channels"] = json!(units);
        reply["reference_Hz"] = json!(reference);
        reply["defaults"] = json!({
            "from_Hz":100., "to_Hz":reference/10., "validRange":reference/10. >= 100.,
            "warmup_s":source.stop_time_s(), "perDecade":10, "settleCycles":3, "cycles":8, "jobs":default_jobs()
        });
    }
    let plan = prepare(source, options, reference, preview, prepared)?;
    // Serve can diagnose these before starting. CLI keeps its row errors.
    if plan.peak.is_none() {
        peak_window(plan.warm, reference)?;
    }
    if let Some(name) = plan.channels.iter().find(|name| !units.contains_key(*name)) {
        return Err(invalid(format!("Unknown channel {name}")));
    }
    Ok(plan)
}

fn prepare(
    source: &Document,
    options: Settings,
    reference: f64,
    preview: Option<&mut Value>,
    prepared: Option<ac_target::Prepared>,
) -> Result<Plan, Value> {
    let id = options.block_id.unwrap();
    let from = options.from.unwrap_or(100.);
    let to = options.to.unwrap_or(reference / 10.);
    let warm = options.warm.unwrap_or_else(|| source.stop_time_s());
    let explicit_settle = options.wait.is_some();
    let wait = options.wait.unwrap_or(0.);
    let density = options.per_decade.unwrap_or(10);
    let settle = options.settle_cycles.unwrap_or(3);
    let cycles = options.cycles.unwrap_or(8);
    let jobs = options.jobs.unwrap_or_else(default_jobs);
    if from < 0. || to < 0. || warm < 0. || wait < 0. || options.peak.is_some_and(|p| p < 0.) {
        return Err(invalid("Expected nonnegative times, frequencies and peak"));
    }
    validate_range(from, to, options.peak)?;
    if density == 0 || cycles == 0 || jobs == 0 {
        return Err(invalid("Expected positive perDecade, cycles and jobs"));
    }
    let frequencies = if let Some(n) = options.points {
        if options.per_decade.is_some() {
            return Err(invalid("Choose points or perDecade"));
        }
        if !(1..=10_000).contains(&n) || (from == to) != (n == 1) {
            return Err(invalid("Expected 2–10000 points, or 1 for equal endpoints"));
        }
        let mut values = vec![from];
        for i in 1..n {
            let f = if i == n - 1 {
                to
            } else {
                (from.ln() + (to.ln() - from.ln()) * (i as f64 / (n - 1) as f64)).exp()
            };
            if f <= values[i - 1] || f > to {
                return Err(invalid("Frequency points are too close"));
            }
            values.push(f);
        }
        values
    } else {
        grid(from, to, density)?
    };
    if let Some(reply) = preview {
        reply["count"] = json!(frequencies.len());
        reply["frequencies_Hz"] = json!(frequencies);
        reply["aboveRecommendedBand"] = json!(
            frequencies
                .iter()
                .filter(|&&hz| hz > reference / 10.)
                .collect::<Vec<_>>()
        );
        reply["frequencyOutOfRange"] = json!(
            frequencies
                .iter()
                .filter(|&&hz| hz >= reference / 2.)
                .collect::<Vec<_>>()
        );
    }
    let (loop_gain, channels) = match (
        options.mode.as_deref().unwrap_or("loop"),
        options.input,
        options.output,
    ) {
        ("loop", None, None) => (true, [format!("{id}_out"), format!("{id}_in")]),
        ("transfer", input, Some(output)) => (
            false,
            [input.unwrap_or_else(|| format!("{id}_out")), output],
        ),
        _ => {
            return Err(invalid(
                "Specify loop or transfer with output and optional input",
            ));
        }
    };
    let working = prepared.as_ref().map_or(source, |p| &p.sweep);
    let (doc, limits) = ac_sweep::recording_for(
        working,
        &id,
        &channels,
        prepared.as_ref().map(|p| &p.selection),
    )
    .map_err(|e| json!(e))?;
    let selection = prepared.map(|p| p.selection);
    let peak = options.peak;
    let method = peak.map(|_| json!({"method":"explicit"}));
    let settle_selection = if explicit_settle {
        json!({"method":"explicit","minSettle_s":wait})
    } else {
        json!({"method":"automatic", "retryCycles":RETRY_CYCLES,
               "gainThreshold_dB":RETRY_DB, "phaseThreshold_deg":RETRY_DEG})
    };
    let settings = json!({
        "settleSelection": settle_selection,
        "blockId": id, "peak": peak, "peakSelection": method, "start_s": warm,
        "mode": if loop_gain {"loop"} else {"transfer"}, "input": channels[0], "output": channels[1],
        "minSettle_s": wait, "settleCycles": settle, "cycles": cycles, "reference_Hz": reference
    });
    let mut table = json!({
        "ok": false, "baseRevision": source.revision(),
        "simulationRevision": source.simulation_revision(),
        "peak": peak, "peakSelection": method, "reference_Hz": reference, "settings": settings, "settleSelection": settle_selection,
    });
    table["settings"]["from_Hz"] = json!(from);
    table["settings"]["to_Hz"] = json!(to);
    if let Some(n) = options.points {
        table["settings"]["points"] = json!(n);
    } else {
        table["settings"]["perDecade"] = json!(density);
    }
    let mut inner = None;
    if let (Some(target), Some(s)) = (options.target, selection.as_ref()) {
        table["settings"]["sign"] = json!(s.selected.sign);
        table["target"] = json!(target);
        table["selection"] = json!(s);
        table["operatingPoint"] = Value::Null;
        if s.held_channel.is_some() {
            inner = Some((source.clone(), target));
        }
    }
    table["settings"]["jobs"] = json!(jobs);
    Ok(Plan {
        table,
        measured_document: json!(source),
        selection,
        inner,
        doc,
        limits,
        id,
        channels,
        loop_gain,
        reference,
        frequencies,
        warm,
        wait,
        explicit_settle,
        settle,
        cycles,
        jobs,
        peak,
    })
}

fn grid(from: f64, to: f64, density: usize) -> Result<Vec<f64>, Value> {
    let mut frequencies = vec![];
    for i in 0..=10_000 {
        let hz = from * 10_f64.powf(i as f64 / density as f64);
        if hz >= to * (1. - 8. * f64::EPSILON) && (i != 0 || from == to) {
            break;
        }
        frequencies.push(hz);
    }
    if frequencies.len() >= 10_000 {
        return Err(error("invalidRequest", "At most 10,000 points per sweep"));
    }
    frequencies.push(to);

    Ok(frequencies)
}
