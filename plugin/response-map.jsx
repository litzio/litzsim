import React, { useEffect, useState } from "react";
import { siteName } from "./ac-sweep.js";
import { editorRequest } from "./compensator.jsx";
import { Metric, ValueInput } from "./response-parts.jsx";
import { StepCharts } from "./response-step-chart.jsx";
import { postSignal, startupWarningText } from "./rules.js";
import { RunButton, useRunDisplay } from "./run-progress.jsx";
import { lateText, RUN_POLL_MS, RUN_REVEAL_MS, elapsedLabel } from "./run-progress.js";
import { decreaseText, hertz, marginText, predictedMargin, tunable } from "./response.js";
import { responseRange, ViewButtons } from "./response-zoom.jsx";
import { commandPath, stepRanges, stepTrace } from "./step-response.js";
import { applicable, concise, goalLabel, hz, longerStep, mapReason, mapTrace, nearby, stageLabel } from "./tuning-map.js";

const blue = "var(--id-color-accent-blue)";
const muted = "var(--id-color-text-muted)";
const warning = "var(--id-color-warning)";
const fixed = (v, n = 2) => Number.isFinite(v) ? Number(v.toFixed(n)) : "—";
const role = { inner: "안쪽 루프 · 바깥 지령 고정", outer: "바깥 루프 · 안쪽 제어 유지", single: "단일 루프" };

function timeRange([from, to]) {
  const decimals = Math.max(0, Math.ceil(Math.log10(100 / (to - from))));
  return [from, to].map(t => String(fixed(t, decimals)).replace("-", "−")).join(" ~ ");
}

function useMap(adapter, file, request) {
  const [map, setMap] = useState();
  const [error, setError] = useState();
  const [refresh, setRefresh] = useState(0);
  useEffect(() => {
    let live = true, timer;
    async function read() {
      try {
        const result = await adapter.call("readMap", { file }, () => live);
        if (!live) return;
        setError(null);
        setMap(result.map ? { ...result.map, at: Date.now() } : null);
        if (result.map && !result.map.result.done) timer = setTimeout(read, RUN_POLL_MS);
      } catch (e) { if (live) setError(e); }
    }
    read();
    return () => { live = false; clearTimeout(timer); };
  }, [file, adapter, request, refresh]);
  return { map, error, reload: () => setRefresh(n => n + 1) };
}

/** Marks the tuned block on the drawing while its map is on screen. */
function useMarker(adapter, file, map, revision) {
  const { revision: measured, selection, site } = map ?? {};
  const blockId = selection?.blockId;
  const shown = !!map && revision.editor && (!revision.value || revision.value === measured);
  useEffect(() => {
    if (!shown) return;
    const mark = id => postSignal(adapter.channel, { file, revision: measured, type: "tuningMarker", source: "map", blockId: id, site: site ?? null });
    mark(blockId);
    const timer = setInterval(() => mark(blockId), 1200);
    return () => { clearInterval(timer); mark(null); };
  }, [file, adapter.channel, blockId, site?.from, shown, measured]);
}

/**
 * Candidates of one PI by target crossover and phase margin, each with its own step response.
 * Picking one shows its gains above; the circuit changes only when they are applied.
 */
export function ResponseMap({ zoom, ui, adapter, file, request, revision, sweep, choice, setChoice, measure, predict, frame }) {
  const { map, error: readError, reload } = useMap(adapter, file, request);
  const [hover, preview] = useState();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState();
  useMarker(adapter, file, map, revision);
  const display = useRunDisplay(map && { runId: map.mapId, state: map.result.state,
    timing: { revealAt: map.started + RUN_REVEAL_MS, at: map.at } }, busy);
  async function command(task) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try { await task(); reload(); }
    catch (e) { setError(mapReason(e)); }
    finally { setBusy(false); }
  }
  const start = (input, settings) => command(async () => {
    await editorRequest(adapter.channel, file, revision.value, "tuningSource");
    try {
      await adapter.call("startMap", { file, expectedRevision: revision.value, ...input, settings });
    } catch (e) {
      if (settings?.sweepId) throw Error("이전 주파수 측정을 쓸 수 없습니다. 다시 측정하세요.");
      throw e;
    }
  });
  const problem = error ?? (readError && mapReason(readError));
  const alert = problem && <div role="alert" style={{ color: warning }}>{problem}{readError && <> <ui.Button size="sm" onClick={reload}>다시 확인</ui.Button></>}</div>;
  if (!map) {
    const blockId = tunable(sweep) ? sweep.selection?.blockId : null;
    return frame(null, null, <>{alert}
      {map === null && <ui.EmptyState title="아직 만든 응답 지도가 없습니다"
        description={blockId ? "목표 교차와 위상 여유마다 이득을 구해 계단 응답을 견줍니다. 회로에 적용하기 전까지 원래 값은 바뀌지 않습니다." : "회로에서 PI를 우클릭해 튜닝을 고르세요."}
        action={blockId ? <ui.Button variant="default" disabled={busy || !revision.editor || !revision.value} onClick={() => start({ blockId })}>{blockId} 지도 만들기</ui.Button>
          : <ui.Button variant="default" onClick={adapter.openCircuit}>회로 열기</ui.Button>} />}</>);
  }

  const { mapId, selection, result, site } = map;
  const { blockId } = selection;
  const { before, rows, basis, stimulus, done, cells, error: failure, unit, measured } = result;
  const picked = choice?.mapId === mapId ? choice : { caseId: map.chosen };
  const stale = revision.value && revision.value !== map.revision;
  const grid = !!result.frequencies_Hz?.length && rows.some(r => r.goal);
  const completed = grid ? rows.filter(r => r.status === "completed") : [];
  const center = rows[Math.floor(rows.length / 2)];
  const selected = completed.find(r => r.caseId === picked.caseId) ??
    (done && applicable(center) ? center : completed.find(applicable) ?? completed[0]);
  const shown = completed.find(r => r.caseId === hover) ?? selected;
  const focus = selected && result.sweepId && nearby(result, selected);
  const longer = longerStep(result);
  const locked = busy || !done || !revision.editor || !revision.value;
  const old = stale || picked.applied;
  const again = settings => start({ blockId, mapId, chosen: selected?.caseId }, { step: map.step, ...settings });
  const apply = remeasure => command(async () => {
    await editorRequest(adapter.channel, file, result.baseRevision, "applyTuning", { mapId, caseId: selected.caseId });
    setChoice({ mapId, caseId: selected.caseId, applied: true });
    if (remeasure) await measure(blockId);
  });

  const load = stimulus?.kind === "resistance";
  const physical = unit && unit !== "1";
  const scale = physical ? 1000 : 1;
  const delta = physical ? "m" + unit : "";
  const baseline = mapTrace(before, basis);
  const range = responseRange(zoom, stepRanges(result, baseline ? [baseline] : []));
  const label = result.channel + (physical ? " · " + unit : "") + (basis === "sample" ? " · PI 표본" : " · 주기 평균");
  const deviation = "목표 대비 편차" + (delta ? " · " + delta : "") + "　허용대 ±" + concise(result.band * scale);
  const response = r => !r.comparisonReady && r !== before ? "판정 보류" : load
    ? fixed(r.under * scale, physical ? 2 : 5) + " / " + fixed(r.over * scale, physical ? 2 : 5) + " " + delta
    : fixed(r.overRatio * 100, 1) + "%";
  const settling = r => r.settled_s == null ? "미정착" : fixed(r.settled_s * 1000, 3) + " ms";
  const traces = baseline ? [baseline, mapTrace(shown, basis)].filter(Boolean) : [];
  const earlier = before?.status === "completed" ? before : null;
  // The goal names one crossing. The margin is the smallest over all of them, so it says where it is.
  const known = measured && { summary: measured };
  const expected = (name, title, unit) => {
    const text = m => marginText(m, unit), of = row => predictedMargin(row, name);
    const { count, frequency } = of(shown ?? { summary: {} });
    const place = Number.isFinite(frequency) && hertz(frequency) + (count > 1 ? ` · ${count}곳 중 최소` : "");
    return [`예상 ${count > 1 ? "최소 " : ""}${title} 여유`, text, of, known, shown && [place, decreaseText(of(shown), known && of(known))].filter(Boolean).join(" · ")];
  };
  const metrics = [
    [load ? "강하 / 상승" : "오버슈트", response, r => r, earlier], ["정착 시간", settling, r => r, earlier],
    expected("phase", "위상", "°"), expected("gain", "이득", " dB"),
  ];

  return frame(done ? <ui.Button style={{ minWidth: 92 }} disabled={locked} title={revision.editor ? undefined : "다시 측정하려면 회로 탭을 여세요."} onClick={() => again()}>다시 측정</ui.Button>
    : <RunButton ui={ui} display={display} disabled={busy || !display.visible || display.stopping}
      onClick={() => command(() => adapter.call("tuningMapStop", { mapId }))} />,
  site && <span className="litzsim-response-end litzsim-response-site"><b>+∿ AC 주입</b> {siteName(site)}</span>,
  <>
    {alert}
    <div className="litzsim-response-row litzsim-response-compensator">
      <ui.Button size="sm" variant="ghost" style={{ paddingInline: 0 }} title={"회로에서 보기 · " + role[selection.role]} onClick={adapter.openCircuit}><b>{blockId}</b></ui.Button>
      {selected && [["Kp", selected.kp], ["Ki", selected.ki]].map(([name, value]) => <label key={name}>{name}
        <ValueInput ui={ui} readOnly aria-label={name} title={String(value)} value={String(Number(value.toPrecision(4)))} /></label>)}
      <span>{role[selection.role]}</span>
      {selected && <span className="litzsim-response-end">
        <ui.Button size="sm" variant="ghost" disabled={locked || old || !applicable(selected)} onClick={() => apply(false)}>회로에 적용</ui.Button>
        <ui.Button size="sm" variant="default" disabled={locked || old || !applicable(selected)} onClick={() => apply(true)}>적용하고 다시 측정</ui.Button>
      </span>}
    </div>
    {shown && <div className="litzsim-response-metrics">{metrics.map(([name, text, of, from, detail]) =>
      <Metric key={name} name={name} before={from ? text(of(from)) : null} value={text(of(shown))} detail={detail} word />)}</div>}
    <div className="litzsim-response-row litzsim-response-trust" role="status">
      {done ? <span>{stageLabel(result)}{cells.total > 0 && ` · 후보 ${cells.completed}/${cells.total}`}{cells.unavailable > 0 && " · 계산 불가 " + cells.unavailable}</span>
        : <ol className="litzsim-response-steps"><li data-state="now">{stageLabel(result)}</li></ol>}
      {display.late && <span>{lateText}</span>}
      {measured && <span>실측 교차 {measured.gainCrossover_Hz == null ? "없음" : hz(measured.gainCrossover_Hz)}</span>}
      {old && <b style={{ color: warning }}>{picked.applied && !stale ? "적용 전 지도입니다. 다시 측정하세요." :
        (picked.applied ? "적용됨 · " : "") + "회로가 바뀌어 지난 지도입니다."}</b>}
      {done && !revision.editor && <span>적용하거나 다시 측정하려면 회로 탭을 여세요.</span>}
      {selected && !applicable(selected) && <span style={{ color: warning }}>정착과 비교 조건을 확인하세요.</span>}
      <span className="litzsim-response-end">
        {map.back && <ui.Button size="sm" variant="ghost" disabled={!done || busy} onClick={() => command(() => adapter.call("leaveMap", { file, mapId }))}>이전 지도</ui.Button>}
        {grid && <ui.Button size="sm" variant="ghost" disabled={locked || old || !focus} onClick={() => again(focus)}>주변 더 보기</ui.Button>}
        {done && elapsedLabel(map.elapsed)}
      </span>
    </div>
    {failure && <strong role="alert" style={{ color: warning }}>{mapReason(failure)}</strong>}
    {failure?.code === "unsettledBaseline" && <div className="litzsim-response-row">
      <span>지령과 출력 한계, PI 초기값을 확인하세요.</span>
      {longer && <ui.Button size="sm" disabled={locked || old} onClick={() => again({ step: { ...map.step, ...longer } })}>
        {longer.start_s ? "기동" : "관찰"} 시간 2배로 다시 실행 · {concise((longer.start_s ?? longer.duration_s) * 1000)} ms</ui.Button>}
    </div>}
    <div className="litzsim-response-map">
      {grid && range && <div>
        <Grid {...{ result, selected, preview, response, settling, view: range.view, choose: caseId => setChoice({ mapId, caseId }) }} />
        <div className="litzsim-response-row litzsim-response-line">
          <span>가로 목표 교차 · 세로 목표 위상 여유 · {timeRange(range.view)} ms</span>
          <span className="litzsim-response-end">┄ 조정 전　━ 후보</span>
        </div>
      </div>}
      <div className="litzsim-response-compare">
        {!traces.length ? <div className="litzsim-response-line">{done ? "표시할 응답이 없습니다." : "여러 PI 설정을 계산합니다. 회로에 적용하기 전까지 원래 값은 바뀌지 않습니다."}</div> : <>
          <div className="litzsim-response-row litzsim-response-line">
            {shown && <b style={{ color: blue }}>{shown !== selected ? "미리보기" : "선택"} · 목표 {goalLabel(shown)}</b>}
            {shown && (shown.peak_s * 1000 > range.view[1] || shown.peak_s * 1000 < range.view[0]) && <span>피크 {concise(shown.peak)} {physical && unit} · {concise(shown.peak_s * 1000)} ms</span>}
            {stimulus && <span>{load ? "부하" : "지령"} {concise(stimulus.before)} → {concise(stimulus.after)}{load && " Ω"} · {fixed(result.start_s * 1000)} ms에 변경 · {fixed((result.end_s - result.start_s) * 1000)} ms 관찰</span>}
            {selected && predict && !old && <ui.Button size="sm" variant="ghost" onClick={() => predict({ blockId, ops: selected.applyOps ?? [], in: selected.in })}>보드선도에서 예상 보기</ui.Button>}
            <ViewButtons {...{ ui, range }} />
          </div>
          <StepCharts range={range} step={result} rows={traces} map={{ scale, label, deviation }} />
        </>}
        <Warnings {...{ shown, before, result }} />
      </div>
    </div>
  </>);
}

function Warnings({ shown, before, result }) {
  const warnings = new Set();
  if (shown?.comparisonReady === false) warnings.add("계단 직전부터 허용대를 벗어나 비교를 보류합니다.");
  if (shown?.settled_s === null) warnings.add("관찰 시간 안에 정착하지 않았습니다.");
  if (result.operatingPoint?.saturated?.length) warnings.add("기동 중 출력 한계에 닿았습니다.");
  if (result.selection?.advisory === "sampledRipple") warnings.add("표본 리플로 예상 여유가 달라질 수 있습니다.");
  if (shown?.summary?.warned || result.measured?.warned) warnings.add("경고가 있는 측정점에서 여유를 구했습니다.");
  for (const r of [before, shown]) {
    for (const w of [...(r?.warnings ?? []), ...(r?.solverWarnings ?? [])]) {
      warnings.add(startupWarningText(w) ?? ({ meanOutsideBand: "PI 표본과 달리 주기 평균이 허용대를 벗어납니다.",
        rippleExceedsBand: "마지막 주기의 리플이 허용대보다 큽니다." })[w.code] ??
        (/[가-힣]/.test(w.message) ? w.message : "측정 조건과 출력 한계를 확인하세요."));
    }
  }
  return warnings.size > 0 && <div className="litzsim-response-line" style={{ color: warning }}>△ {[...warnings].join(" ")}</div>;
}

function Grid({ result, selected, choose, preview, response, settling, view: [from, to] }) {
  const { frequencies_Hz: xs, phaseMargins_deg: ys, rows, before, period_s, target, basis } = result;
  const curve = row => {
    const trace = mapTrace(row, basis);
    return trace && stepTrace(trace, period_s * 1000, from, to, 140, true);
  };
  const curves = rows.map(curve), earlier = curve(before);
  let high = Math.max(result.targetBefore, target), low = Math.min(result.targetBefore, target);
  for (const row of [before, ...rows]) {
    const trace = mapTrace(row, basis);
    if (!trace) continue;
    for (const list of [trace.preAverages, trace.averages]) for (const v of list) {
      high = Math.max(high, v);
      low = Math.min(low, v);
    }
  }
  const x = t => (t - from) / (to - from) * 140;
  const y = v => 55 - (v - low) / (high - low || 1) * 50;
  const path = points => points.map((p, j) => (j ? "L" : "M") + x(p.t) + "," + y(p.v)).join("");
  function cell(i) {
    const r = rows[i], points = curves[i];
    const notice = r.error ? mapReason(r.error) : { canceled: "중지됨", notRun: result.done ? "미실행" : "대기 중",
      running: "계산 중", failed: "실행 실패" }[r.status];
    return <button key={r.caseId} type="button" className="litzsim-response-cell" aria-pressed={selected?.caseId === r.caseId} disabled={!points}
      aria-label={goalLabel(r) + " · " + (points ? response(r) + " · " + settling(r) : notice)}
      onMouseEnter={() => preview(r.caseId)} onMouseLeave={() => preview(null)}
      onFocus={() => preview(r.caseId)} onBlur={() => preview(null)} onClick={() => choose(r.caseId)}>
      {points ? <>
        <svg width="100%" height="52" viewBox="0 0 140 60" preserveAspectRatio="none" aria-hidden="true" fill="none">
          <path d={commandPath(result, from, to, x, y)} stroke="var(--id-color-success)" strokeDasharray="4 3" vectorEffect="non-scaling-stroke" />
          {earlier && <path d={path(earlier)} stroke={muted} strokeDasharray="4 3" vectorEffect="non-scaling-stroke" />}
          <path d={path(points)} stroke={blue} strokeWidth="1.7" vectorEffect="non-scaling-stroke" />
        </svg>
        <b>{response(r)} · {settling(r)}</b>
      </> : notice}
    </button>;
  }
  return <div className="litzsim-response-grid" style={{ gridTemplateColumns: `auto repeat(${xs.length}, minmax(0, 1fr))` }}>
    <span />{xs.map(f => <b key={f}>{hz(f)}</b>)}
    {ys.map((_, j) => <React.Fragment key={j}>
      <b style={{ alignSelf: "center" }}>{concise(ys[ys.length - 1 - j])}°</b>
      {xs.map((_, i) => cell((ys.length - 1 - j) * xs.length + i))}
    </React.Fragment>)}
  </div>;
}
