use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct Options {
    target: Option<ac_target::Request>,
    block_id: Option<String>,
    mode: Option<String>,
    input: Option<String>,
    output: Option<String>,
    #[serde(rename = "from_Hz")]
    from: Option<f64>,
    #[serde(rename = "to_Hz")]
    to: Option<f64>,
    points: Option<usize>,
    jobs: Option<usize>,
    peak: Option<f64>,
    periodic: Option<String>,
    fixed_load: Option<Fixed>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Fixed {
    pin: String,
    value: f64,
}

fn invalid(key: &str) -> Value {
    json!({"code":"invalidRequest","path":format!("/settings/{}",key.replace('~',"~0").replace('/',"~1")),
 "message":format!("Invalid AC setting {key}")})
}
fn parse(raw: &str) -> Result<Options, Value> {
    let v: Value = serde_json::from_str(raw).map_err(|_| invalid(""))?;
    for (key, x) in v.as_object().ok_or_else(|| invalid(""))? {
        if x.is_null() && matches!(key.as_str(), "fixedLoad" | "peak") {
            continue;
        }
        let ok = match key.as_str() {
            "target" => serde_json::from_value::<ac_target::Request>(x.clone()).is_ok(),
            "fixedLoad" => serde_json::from_value::<Fixed>(x.clone()).is_ok(),
            "points" | "jobs" => x.as_u64().is_some_and(|x| x > 0),
            "from_Hz" | "to_Hz" | "peak" => x.as_f64().is_some_and(|x| x > 0.),
            "blockId" | "mode" | "input" | "output" | "periodic" => {
                x.as_str().is_some_and(|s| !s.is_empty())
            }
            _ => false,
        };
        if !ok {
            return Err(invalid(key));
        }
    }
    serde_json::from_str(raw).map_err(|_| invalid(""))
}

pub(super) fn cli(source: &Document, options: &[OsString]) -> Result<Plan, Value> {
    let mut args = BTreeMap::new();
    let mut it = options.iter();
    while let Some(arg) = it.next() {
        let key = arg.to_str().ok_or_else(|| invalid(""))?;
        let v = if matches!(key, "--loop" | "--measure-periodic") {
            ""
        } else {
            it.next()
                .and_then(|x| x.to_str())
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or_else(|| invalid(key))?
        };
        if args.insert(key, v).is_some() {
            return Err(invalid(key));
        }
    }
    let mut v = json!({});
    if let Some(id) = args.remove("--inject") {
        v["blockId"] = json!(id);
        v["mode"] = json!(if args.remove("--loop").is_some() {
            "loop"
        } else {
            "transfer"
        });
        for (k, f) in [("--input", "input"), ("--output", "output")] {
            if let Some(x) = args.remove(k) {
                v[f] = json!(x)
            }
        }
    } else {
        v["target"] = json!({});
        for (k, f) in [
            ("--block", "blockId"),
            ("--pin", "pin"),
            ("--net", "net"),
            ("--inject-at", "injectAt"),
            ("--reference", "reference"),
            ("--output", "output"),
        ] {
            if let Some(x) = args.remove(k) {
                v["target"][f] = json!(x)
            }
        }
    }
    if args.remove("--measure-periodic").is_some() {
        v["periodic"] = json!("measure")
    }
    let number = |f: &str, x: &str| {
        x.parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .ok_or_else(|| invalid(f))
    };
    if let Some(value) = args.remove("--fix-load") {
        let (pin, x) = value.split_once('=').ok_or_else(|| invalid("fixedLoad"))?;
        v["fixedLoad"] = json!({"pin":pin,"value":number("fixedLoad",x)?});
    }
    for (k, f) in [
        ("--from-hz", "from_Hz"),
        ("--to-hz", "to_Hz"),
        ("--peak", "peak"),
    ] {
        if let Some(x) = args.remove(k) {
            v[f] = json!(number(f, x)?)
        }
    }
    for (k, f) in [("--jobs", "jobs"), ("--points", "points")] {
        if let Some(x) = args.remove(k) {
            v[f] = json!(x.parse::<usize>().map_err(|_| invalid(f))?)
        }
    }
    if let Some(k) = args.keys().next() {
        return Err(invalid(match *k {
            "--warmup-s" => "warmup_s",
            "--min-settle-s" => "minSettle_s",
            "--settle-cycles" => "settleCycles",
            "--cycles" => "cycles",
            "--per-decade" => "perDecade",
            _ => k,
        }));
    }
    build(source, parse(&v.to_string())?, &mut Value::Null)
}

pub fn preview(source: &Document, raw: &str) -> Response {
    let mut reply = json!({"ok":true,"revision":source.revision(),"candidates":source.configured_injections(),
 "frequencies_Hz":[],"bands":[],"count":0,"aboveRecommendedBand":[],"frequencyOutOfRange":[]});
    let result = (|| {
        let o = parse(raw)?;
        if o.target.is_none() && o.block_id.is_none() {
            reply["channels"] = json!(source.recorded_channel_units().map_err(|e| json!(e))?);
        } else {
            build(source, o, &mut reply)?;
        }
        Ok::<_, Value>(())
    })();
    if let Err(e) = result {
        reply["error"] = e;
    }
    Ok(reply)
}
pub(in crate::runs::batch) fn working_plan(
    source: &Document,
    expected: &str,
    raw: &str,
) -> Result<Plan, Value> {
    circuit::check_revision(source, expected).map_err(|e| json!(e))?;
    build(source, parse(raw)?, &mut Value::Null)
}

fn build(source: &Document, o: Options, preview: &mut Value) -> Result<Plan, Value> {
    let periodic = o.periodic.as_deref().unwrap_or("stop");
    if !matches!(periodic, "stop" | "measure") || (periodic == "measure" && o.fixed_load.is_some())
    {
        return Err(invalid("periodic"));
    }
    let mut loads = None;
    let doc = if let Some(f) = &o.fixed_load {
        loads = Some(adaptive::load_candidates(source).map_err(|e| json!(e))?);
        adaptive::fix_load(source, &f.pin, f.value).map_err(|e| json!(e))?
    } else {
        source.clone()
    };
    let p = if let Some(t) = &o.target {
        if o.block_id.is_some() || o.mode.is_some() || o.input.is_some() || o.output.is_some() {
            return Err(invalid("target"));
        }
        ac_target::preview(&doc, t)
    } else {
        let id = o.block_id.as_deref().ok_or_else(|| invalid("blockId"))?;
        let after = format!("{id}_out");
        match (
            o.mode.as_deref().unwrap_or("loop"),
            o.input.as_deref(),
            o.output.as_deref(),
        ) {
            ("loop", None, None) => {
                ac_target::explicit(&doc, id, &format!("{id}_in"), &after, true)
            }
            ("transfer", input, Some(y)) => {
                ac_target::explicit(&doc, id, y, input.unwrap_or(&after), false)
            }
            _ => return Err(invalid("mode")),
        }
    }
    .map_err(|e| {
        let mut err = json!(e);
        if err["path"].is_null() {
            err["path"] = json!(if o.target.is_some() {
                "/settings/target"
            } else {
                "/settings/blockId"
            })
        }
        err
    })?;
    let reference = p.reference_hz;
    let to = o.to.unwrap_or(reference / 10.);
    let from = o.from.unwrap_or(if to <= 100. { to / 10. } else { 100. });
    let points = o.points.unwrap_or(if from == to { 1 } else { 21 });
    let jobs = o.jobs.unwrap_or_else(|| default_jobs().min(8));
    let settings = Settings {
        from,
        to,
        points,
        peak: o.peak,
        jobs,
        measure_periodic: periodic == "measure",
    };
    let mut table = adaptive::metadata(&p).map_err(|e| json!(e))?;
    let s = &p.selection;
    let pair = &s.selected;
    if preview.is_object() {
        preview["selection"] = table["selection"].clone();
        preview["reference_Hz"] = json!(reference);
        preview["channels"] = json!(
            s.signals
                .iter()
                .map(|(k, v)| (k, v.unit))
                .collect::<BTreeMap<_, _>>()
        );
        preview["defaults"] = json!({"from_Hz":if to<=100.{to/10.}else{100.},"to_Hz":reference/10.,"points":if from==to{1}else{21},"jobs":default_jobs().min(8),"periodic":"stop","fixedLoad":null,"peak":null});
        if to >= reference / 2. {
            preview["frequencyOutOfRange"] = json!([to]);
        }
    }
    let bands = adaptive::grid_for(&p, &settings).map_err(|e| json!(e))?;
    if preview.is_object() {
        let grid = bands
            .iter()
            .rev()
            .flat_map(|b| b.hz.iter().copied())
            .collect::<Vec<_>>();
        preview["frequencies_Hz"] = json!(grid);
        preview["aboveRecommendedBand"] = json!(
            grid.iter()
                .filter(|&&x| x > reference / 10.)
                .collect::<Vec<_>>()
        );
        preview["count"] = json!(points);
        preview["bands"] = json!(bands);
    }
    let summary = adaptive::pending_summary(pair.loop_gain);
    let high = bands[0].hz.len();
    let header = json!({
        "schemaVersion":2, "baseRevision":source.revision(),
        "simulationRevision":source.simulation_revision(),
        "settings":{
            "from_Hz":from, "to_Hz":to, "points":points, "peak":o.peak,
            "jobs":jobs, "fixedLoad":o.fixed_load, "periodic":periodic,
            "blockId":s.injection, "mode":if pair.loop_gain{"loop"}else{"transfer"},
            "input":pair.reference,"output":pair.output,"sign":pair.sign
        },
        "target":o.target, "reference_Hz":reference, "basePeak":null,
        "operating":null, "operatingPoint":null,
        "state":"running", "done":false, "error":null,
        "reasons":[], "limits":[], "rows":[], "extra":[], "crossings":[], "summary":summary,
        "event":{
            "seq":1, "type":"startup", "elapsed_s":0., "simulated_s":0.,
            "trace":null, "confirmed":0, "remaining":null, "highPoints":high, "totalPoints":points
        }
    });
    table
        .as_object_mut()
        .unwrap()
        .extend(header.as_object().unwrap().clone());
    let inner = if s.held_channel.is_some() {
        o.target.map(|t| (doc, t))
    } else {
        None
    };
    Ok(Plan {
        table,
        prepared: p,
        inner,
        settings,
        measured_document: json!(source),
        loads,
    })
}
