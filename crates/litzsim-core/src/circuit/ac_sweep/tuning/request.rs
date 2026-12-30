use super::{
    Analysis, Candidate, Document, Goal, Point, candidates_for, check_change, goal, predict_change,
};
use crate::circuit::{
    Operation,
    ac_sweep::measurement,
    edit,
    facts::{AnalysisView, Network, split_id},
    preview_in,
    step::{ac_target, tuning_copy::OperatingPoint},
    variables::{parameter_path, pointer_token, variable_path},
};
use serde_json::{Value, json};

const LOW_GAIN_MARGIN_DB: f64 = 6.;
const PHASE_MARGIN_TOLERANCE_DEG: f64 = 0.1;

fn gain_warning(margin: Option<f64>) -> Option<&'static str> {
    margin
        .is_some_and(|v| v < LOW_GAIN_MARGIN_DB)
        .then_some("최소 이득 여유가 6 dB 미만입니다.")
}

pub enum Preview {
    Edit {
        ops: Vec<Operation>,
        scope: Option<String>,
    },
    Goal(Goal),
}

fn instruction(reason: &str) -> &'static str {
    match reason {
        "sampledRipple" => {
            "표본 신호의 리플로 예상 위상 여유가 달라질 수 있으므로 값을 적용한 뒤 다시 측정하세요."
        }
        "injectionAfterSampler" => "AC 주입을 센서와 샘플러 사이로 옮겨 다시 측정하세요.",
        "sampledLoop" => "표본 루프에서는 연속 보상기 값을 바꾼 뒤 다시 측정해 비교하세요.",
        "outsideLoop" => "이 블록을 지나는 귀환 경로에 AC 주입을 놓고 다시 측정하세요.",
        "bypass" => "우회하는 가지가 있으므로 값을 바꾼 뒤 다시 측정해 비교하세요.",
        "feedback" => {
            "안쪽 되먹임 경로에서 이 블록을 한 번만 지나도록 AC 주입 위치를 바꿔 다시 측정하세요."
        }
        "fastPi" => {
            "PI가 입력 표본이나 출력 갱신보다 빠르므로 값을 바꾼 뒤 다시 측정해 비교하세요."
        }
        "unknownCarrier" => "비교기의 반송파 주기를 확인하고 값을 바꾼 뒤 다시 측정해 비교하세요.",
        _ => "회로가 바뀌었으므로 다시 측정하세요.",
    }
}

pub(super) fn failure(reason: &str, message: &str) -> Value {
    json!({"code":"tuningUnavailable","reason":reason,"message":message})
}

// Compare exactly the inputs covered by simulationRevision, retaining paths
// for diagnostics. A change of array length is not a coefficient edit.
fn differences(a: &Value, b: &Value, path: &str, changes: &mut Vec<String>) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                differences(
                    &a[k],
                    &b[k],
                    &format!("{path}/{}", pointer_token(k)),
                    changes,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (u, v)) in x.iter().zip(y).enumerate() {
                differences(u, v, &format!("{path}/{i}"), changes);
            }
        }
        _ => changes.push(path.to_owned()),
    }
}

fn accepts(candidate: &Candidate, changes: &[String]) -> bool {
    changes.iter().all(|path| {
        candidate.targets.iter().any(|t| match &t.definition {
            None => &t.path == path,
            Some(name) => format!("/subcircuits/{}{}", pointer_token(name), t.path) == *path,
        })
    })
}

fn validate_ops(c: &Candidate, ops: &[Operation], scope: Option<&str>) -> Result<(), Value> {
    let invalid = || failure("notEditable", "후보의 편집 대상에 해당하는 값만 바꾸세요.");
    if ops.is_empty() {
        return Err(invalid());
    }
    for op in ops {
        let path = match op {
            Operation::SetVariable { name, .. } => variable_path(name),
            Operation::SetParameter { id, key, .. } => parameter_path(id, key),
            _ => return Err(invalid()),
        };
        if !c.targets.iter().any(|t| {
            t.definition.as_deref() == scope
                && (t.path == path
                    || t.path
                        .strip_prefix(&path)
                        .is_some_and(|s| s.starts_with('/')))
        }) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn circuit_changed(changes: &[String]) -> Value {
    json!({"code":"circuitChanged","message":instruction("circuitChanged"),"paths":changes})
}

fn unavailable() -> Value {
    failure(
        "responseUnavailable",
        "측정 당시의 교란 조건을 확인할 수 없습니다. 다시 측정하세요.",
    )
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTarget {
    target: ac_target::Request,
    operating_point: Option<OperatingPoint>,
}

impl SavedTarget {
    /// Select the loop on the in-memory table only. Keep its warnings and gaps
    /// together with the projected gain and phase, even for an initial plant pair.
    pub fn load(table: &mut Value) -> Result<Self, Value> {
        let saved = serde::Deserialize::deserialize(&*table).map_err(|_| unavailable())?;
        let pair = table["selection"]["responses"]
            .as_array()
            .and_then(|pairs| pairs.iter().find(|p| p["loopGain"] == true))
            .ok_or_else(|| {
                failure(
                    "loopGainRequired",
                    "이 스윕에는 루프 이득 쌍이 없습니다. 폐루프의 귀환 쪽에서 측정하세요.",
                )
            })?;
        if table["settings"]["mode"] != "loop" {
            let pair = measurement::Pair {
                output: pair["output"].as_str().ok_or_else(unavailable)?.into(),
                reference: pair["reference"].as_str().ok_or_else(unavailable)?.into(),
                sign: None,
            };
            measurement::select(table, pair)?;
        }
        Ok(saved)
    }

    fn analyze<'a>(&self, source: &'a Document, injection: &str) -> Result<Analysis<'a>, Value> {
        let mut copy = ac_target::preview(source, &self.target).map_err(|e| json!(e))?;
        if copy.selection.injection != injection {
            return Err(unavailable());
        }
        let view = AnalysisView::new(source).map_err(|e| json!(e))?;
        match (&copy.selection.held_channel, &self.operating_point) {
            (Some(channel), Some(op)) => {
                let fixed = channel.strip_suffix("_out").ok_or_else(unavailable)?;
                let path = Network::new(&view).map_err(|e| json!(e))?;
                op.apply(&path, &mut copy.sweep, fixed)
                    .map_err(|e| json!(e))?;
            }
            (None, None) => {}
            _ => return Err(unavailable()),
        }
        // Follow the cut loop, but resolve variables and their uses before
        // the outer command and any future load steps were held.
        let sweep = AnalysisView::new(&copy.sweep).map_err(|e| json!(e))?;
        let mut network = Network::new(&sweep).map_err(|e| json!(e))?;
        network.origins = &view.origins;
        let (mut list, reference_hz) = candidates_for(&network, injection).map_err(|e| json!(e))?;
        let parts = &view.numeric().0.parts;
        for c in &mut list.eligible {
            c.before.retain(|id| parts.contains_key(id));
            c.after.retain(|id| parts.contains_key(id));
        }
        Ok(Analysis {
            view,
            injection: None,
            reference_hz,
            list,
        })
    }
}

/// Always compare the working copy and the final draft to the original sweep.
pub fn request(
    measured: &Document,
    current: &Document,
    expected: &str,
    injection: &str,
    points: &[Option<Point>],
    preview: Option<(&str, Preview)>,
) -> Result<Value, Value> {
    request_with_target(
        measured, current, expected, injection, None, points, preview,
    )
}

pub fn request_with_target(
    measured: &Document,
    current: &Document,
    expected: &str,
    injection: &str,
    target: Option<&SavedTarget>,
    points: &[Option<Point>],
    preview: Option<(&str, Preview)>,
) -> Result<Value, Value> {
    let candidates = preview.is_none();
    let mut result = request_inner(
        measured,
        current,
        expected,
        injection,
        target,
        (points, &[], None),
        preview,
    )?;
    if candidates {
        let mut response = super::response(points.iter().copied(), true);
        response.compare_gain(super::super::GainReference::Settled(response.count()));
        result["measuredWarning"] = json!(gain_warning(response.summary.gain_margin));
    }
    Ok(result)
}

/// Use the saved loop rows for direct edits. Point-only callers and goals
/// retain their original response-ratio calculation.
pub fn request_from_rows(
    measured: &Document,
    current: &Document,
    expected: &str,
    injection: &str,
    target: Option<&SavedTarget>,
    table: &Value,
    preview: Option<(&str, Preview)>,
) -> Result<Value, Value> {
    let rows = table["rows"].as_array().ok_or_else(unavailable)?;
    let points: Vec<_> = rows.iter().map(measurement::measured_point).collect();
    // Keep the original rows for the public curve and goal solver.
    let candidates = preview.is_none();
    let mut samples = vec![];
    if !candidates {
        samples.extend(rows.iter().chain(measurement::confirmed(table)).cloned());
    }
    let mut result = request_inner(
        measured,
        current,
        expected,
        injection,
        target,
        (
            &points,
            if candidates { rows } else { &samples },
            Some(table),
        ),
        preview,
    )?;
    if candidates {
        // Interpolation can put the margin on the other side of 6 dB.
        // Keep an unchecked minimum unknown even after the grid is full.
        result["measuredWarning"] = json!(gain_warning(table["summary"]["gainMargin_dB"].as_f64()));
    }
    Ok(result)
}

type Trace<'a> = (&'a [Option<Point>], &'a [Value], Option<&'a Value>);

fn request_inner(
    measured: &Document,
    current: &Document,
    expected: &str,
    injection: &str,
    target: Option<&SavedTarget>,
    trace: Trace<'_>,
    preview: Option<(&str, Preview)>,
) -> Result<Value, Value> {
    let analyze = |source| match target {
        Some(target) => target.analyze(source, injection),
        None => Analysis::new(source, injection).map_err(|e| json!(e)),
    };
    let revision = edit::check_revision(current, expected).map_err(|e| json!(e))?;
    let original = analyze(measured)?;
    if std::ptr::eq(measured, current) {
        return reply(&original, &original, &revision, trace, preview, &[]);
    }
    let baseline = json!(measured.simulation_inputs());
    let mut changes = vec![];
    differences(
        &baseline,
        &json!(current.simulation_inputs()),
        "",
        &mut changes,
    );
    let changed = || circuit_changed(&changes);
    let mut analysis =
        analyze(current).map_err(|e| if changes.is_empty() { e } else { changed() })?;
    let list = &mut analysis.list;
    if !changes.is_empty() {
        list.eligible.retain(|c| {
            if original
                .list
                .eligible
                .iter()
                .any(|base| base.id == c.id && accepts(base, &changes))
            {
                return true;
            }
            list.excluded.insert(c.id.clone(), "circuitChanged");
            false
        });
        if list.eligible.is_empty() {
            return Err(changed());
        }
        let old = original.view.numeric().simulation_inputs();
        let new = analysis.view.numeric().simulation_inputs();
        for c in &list.eligible {
            check_change(&old, &new, &c.id).map_err(|e| {
                let mut err = changed();
                err["relatedIds"] = json!(e.related_ids);
                err
            })?;
        }
    }
    reply(&original, &analysis, &revision, trace, preview, &changes)
}

impl Analysis<'_> {
    pub fn preview_goal(
        &self,
        id: &str,
        points: &[Option<Point>],
        goal: Goal,
    ) -> Result<Value, Value> {
        self.preview_sweep_goal(id, points, goal, None)
    }

    pub fn preview_sweep_goal(
        &self,
        id: &str,
        points: &[Option<Point>],
        goal: Goal,
        table: Option<&Value>,
    ) -> Result<Value, Value> {
        reply(
            self,
            self,
            &self.view.origins.source.revision(),
            (points, &[], table),
            Some((id, Preview::Goal(goal))),
            &[],
        )
    }
}

fn reply(
    measured: &Analysis<'_>,
    working: &Analysis<'_>,
    revision: &str,
    trace: Trace<'_>,
    preview: Option<(&str, Preview)>,
    changes: &[String],
) -> Result<Value, Value> {
    let (points, rows, table) = trace;
    let original = &measured.list;
    let list = &working.list;
    let current = working.view.origins.source;
    let mut reply = json!({"ok":true,"revision":revision,"advisory":list.advisory});
    if let Some(advice) = list.advisory {
        reply["advisoryMessage"] = json!(instruction(advice));
    }
    let feedback = original
        .feedback
        .as_ref()
        .filter(|_| rows.iter().any(|r| !r["sampledFeedback"].is_null()));
    if feedback.is_some() {
        reply["advisoryMessage"] = json!(
            "직접 입력은 표본 리플을 보정하고, 목표로 구하기는 보정하지 않습니다. 적용 후 다시 측정하세요."
        );
    }
    let Some((id, mode)) = preview else {
        reply["candidates"] = list
            .eligible
            .iter()
            .map(|c| {
                let base = original.eligible.iter().find(|a| a.id == c.id).unwrap();
                json!({"blockId":c.id,"instancePath":split_id(&c.id).0,
                "before":c.before,"after":c.after,"block":c.block,"source":c.source,
                "measuredBlock":base.block,"measuredSource":base.source,
                "measuredTargets":base.targets,"targets":c.targets})
            })
            .collect();
        reply["excluded"] = list
            .excluded
            .iter()
            .map(|(id, reason)| {
                json!({
                    "blockId":id,"reason":reason,"message":instruction(reason)
                })
            })
            .collect();
        return Ok(reply);
    };
    let Some(c) = list.eligible.iter().find(|c| c.id == id) else {
        if !changes.is_empty() {
            return Err(circuit_changed(changes));
        }
        return Err(match list.excluded.get(id) {
            Some(reason) => failure(reason, instruction(reason)),
            None => failure("unknownBlock", "후보 목록에서 보상기를 선택하세요."),
        });
    };
    let base = original.eligible.iter().find(|a| a.id == id).unwrap();
    let correction = feedback.filter(|site| site.pi == id && matches!(&mode, Preview::Edit { .. }));
    reply["predictionMethod"] = json!(if correction.is_some() {
        "sampledFeedback"
    } else {
        "responseRatio"
    });
    let (ops, scope, goal) = match mode {
        Preview::Edit { ops, scope } => (ops, scope, None),
        Preview::Goal(g) => {
            reply["goal"] = json!(g);
            let Some((ops, scope)) =
                goal::solve(&working.view.origins, base, c, points, &g, &mut reply)?
            else {
                return Ok(reply);
            };
            (ops, scope, Some(g))
        }
    };
    validate_ops(c, &ops, scope.as_deref())?;
    let draft = preview_in(current, revision, &ops, scope.as_deref()).map_err(|e| json!(e))?;
    let baseline = json!(measured.view.origins.source.simulation_inputs());
    let mut edits = vec![];
    differences(&baseline, &json!(draft.simulation_inputs()), "", &mut edits);
    if !accepts(base, &edits) {
        return Err(failure(
            "notEditable",
            "측정한 보상기의 편집 대상만 바꾸세요.",
        ));
    }
    let view = AnalysisView::new(&draft).map_err(|e| json!(e))?;
    let extra = rows.get(points.len()..).unwrap_or_default();
    let mut prediction = predict_change(
        &measured.view.numeric().simulation_inputs(),
        &base.block,
        original.advisory,
        view.numeric(),
        measured.injection,
        id,
        (
            points
                .iter()
                .copied()
                .chain(extra.iter().map(measurement::measured_point)),
            correction.map(|site| (site, rows)),
        ),
    )
    .map_err(|e| {
        let mut error = json!(e);
        if !e.related_ids.is_empty() {
            error["reason"] = json!("sharedEdit");
            error["message"] =
                json!("다른 소자의 실행값도 바뀝니다. 변수 표에서 변경한 뒤 다시 측정하세요.");
        }
        error
    })?;
    let mut response = if extra.is_empty() {
        prediction.response
    } else {
        let interior = prediction.points.split_off(points.len());
        refined(&prediction.points, &interior)
    };
    let part = view.numeric().0.require_part(id).map_err(|e| json!(e))?;
    let (values, _) = view
        .origins
        .targets(id, part, super::tunable_parameter, true)
        .map_err(|e| json!(e))?;
    reply["draftRevision"] = json!(draft.revision());
    reply["draftTargets"] = json!(values);
    let mut warnings = Vec::new();
    let mut messages = Vec::new();
    let incomplete = correction.is_some() && prediction.points.iter().any(Result::is_err);
    if incomplete {
        warnings.push("incompleteFeedback");
        messages.push("보류한 점이 있어 값이 없는 교차와 전체 최소 여유는 확정 불가입니다. 표시값은 계산된 구간의 최솟값입니다. 측정 범위와 교란 크기를 확인하고 다시 측정하세요.");
    }
    let negative = if let Some(reference) = table.and_then(measurement::gain_reference) {
        response.compare_gain(reference)
    } else {
        let anchors: Vec<_> = extra
            .iter()
            .filter_map(measurement::measured_point)
            .collect();
        let original = super::response(measurement::augmented(points, &anchors), true);
        response.compare_to_measured(&original)
    };
    if negative && response.phase_crossings.is_empty() {
        warnings.push("phaseCrossingCountChanged");
        messages.push("실측과 예상의 위상 교차 수 차이가 달라졌습니다. 측정 범위에 예상 위상 교차가 없어 이득 여유를 표시할 수 없습니다.");
        response.summary.warned = true;
    }
    if let Some(message) = gain_warning(response.summary.gain_margin) {
        warnings.push("lowGainMargin");
        messages.push(message);
    }
    if let Some(g) = goal {
        if g.margin
            .zip(response.summary.phase_margin)
            .is_some_and(|(m, p)| p < m - PHASE_MARGIN_TOLERANCE_DEG)
        {
            warnings.push("belowTargetPhaseMargin");
            messages.push("최소 위상 여유가 목표에 미달합니다.");
        }
        let hit = response
            .gain_crossings
            .iter()
            .position(|x| x.bracket[0] <= g.hz && g.hz <= x.bracket[1]);
        reply["goalCrossing"] = json!(hit.map(|i| i + 1));
    }
    reply["warnings"] = json!(warnings);
    reply["warningMessages"] = json!(messages);
    reply["ops"] = json!(ops);
    reply["in"] = json!(scope);
    reply["summary"] = json!(response.summary);
    reply["summary"]["basis"] = json!("estimated");
    if incomplete {
        reply["summary"]["incomplete"] = json!(true);
        reply["summary"]["warned"] = json!(true);
    }
    reply["gainCrossings"] = json!(response.gain_crossings);
    reply["phaseCrossings"] = json!(response.phase_crossings);
    reply["rows"] = prediction
        .points
        .iter()
        .zip(response.phases)
        .map(|(p, phase)| match p {
            Ok(p) => json!({"frequency_Hz":p.hz,"gain_dB":p.gain_db,"phase_deg":p.phase_deg,
            "unwrappedPhase_deg":phase,"warned":p.warned,"status":"completed"}),
            Err(reason) => json!({"status":"failed","error":{"code":reason}}),
        })
        .collect();
    Ok(reply)
}

// A measured phase crossing can resolve the curvature of a steep resonance.
// Interpolate only inside a clean gain bracket, with monotone gain and phase.
// Keep the same grid and gaps, including the original unwrap branch.
fn refined(grid: &[Result<Point, &str>], interior: &[Result<Point, &str>]) -> super::Response {
    let points: Vec<_> = grid.iter().map(|p| p.as_ref().ok().copied()).collect();
    let anchors: Vec<_> = interior.iter().flatten().copied().collect();
    let mut result = super::response(measurement::augmented(&points, &anchors), true);
    result.phases = super::response(points, true).phases;
    for (i, pair) in grid.windows(2).enumerate() {
        let [Ok(a), Ok(b)] = pair else { continue };
        if a.warned || b.warned || a.gain_db * b.gain_db >= 0. {
            continue;
        }
        let Some(hit) = result
            .gain_crossings
            .iter_mut()
            .find(|c| c.bracket[0] >= a.hz && c.bracket[1] <= b.hz)
        else {
            continue;
        };
        let Some(m) = interior
            .iter()
            .flatten()
            .find(|p| !p.warned && a.hz < p.hz && p.hz < b.hz)
        else {
            continue;
        };
        if interior
            .iter()
            .flatten()
            .filter(|p| !p.warned && a.hz < p.hz && p.hz < b.hz)
            .count()
            != 1
        {
            continue;
        }
        let u = (m.hz - a.hz) / (b.hz - a.hz);
        let curve = |x: f64, y: f64, z: f64| {
            let k = (y - x - u * (z - x)) / (u * (u - 1.));
            // Endpoint slopes must have the same sign.
            (k.abs() <= (z - x).abs()).then_some(move |t: f64| x + t * (z - x + k * (t - 1.)))
        };
        let x = result.phases[i].unwrap();
        let y = super::super::phase_near(m.phase_deg, x);
        let Some(phase) = curve(x, y, result.phases[i + 1].unwrap()) else {
            continue;
        };
        let Some(gain) = curve(a.gain_db, m.gain_db, b.gain_db) else {
            continue;
        };
        let (mut l, mut r) = (0., 1.);
        for _ in 0..48 {
            let t = (l + r) * 0.5;
            if gain(t) * a.gain_db > 0. {
                l = t
            } else {
                r = t
            }
        }
        hit.bracket = [a.hz, b.hz];
        hit.hz = a.hz + r * (b.hz - a.hz);
        hit.phase_deg = phase(r);
    }
    if let Some(hit) = super::super::minimum_phase_margin(&result.gain_crossings) {
        result.summary.gain_crossover = Some(hit.hz);
        result.summary.phase_margin = Some(hit.phase_margin());
    }
    result
}
