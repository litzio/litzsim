import React, { useEffect, useState } from "react";
import { editorRequest } from "./compensator.jsx";
import { fileName, postSignal, startupWarningText, watchCircuitRevision } from "./rules.js";
import { RunButton, useRunDisplay } from "./run-progress.jsx";
import { lateText, RUN_POLL_MS, RUN_REVEAL_MS, elapsedLabel } from "./run-progress.js";
import { stepTrace } from "./step-response.js";
import { applicable, concise, goalLabel, hz, longerStep, mapReason, mapTrace, nearby, stageLabel } from "./tuning-map.js";

const line = { display: "flex", alignItems: "center", gap: "var(--space-2)", flexWrap: "wrap" };
const border = "var(--border-width) solid var(--id-color-border)";
const muted = "var(--id-color-text-muted)";
const blue = "var(--id-color-accent-blue)";
const warning = "var(--id-color-warning)";
const tint = "var(--id-color-surface-muted)";
const right = { marginLeft: "auto" };
const fixed = (v, n = 2) => Number.isFinite(v) ? Number(v.toFixed(n)) : "—";
const gains = r => "Kp " + concise(r.kp) + "　Ki " + concise(r.ki);
const role = { inner: "안쪽 루프 · 바깥 지령 고정", outer: "바깥 루프 · 안쪽 제어 유지", single: "단일 루프" };

export function useMapMenu(adapter, file, sheet, commit, currentSheet) {
  const [context, setContext] = useState({});
  function check(part) {
    if (sheet.document.parts[part]?.type !== "pi") return setContext({});
    const blockId = [...sheet.trail.map(t => t.id), part].join("/");
    const target = { sheet, blockId };
    setContext(target);
    const finish = result => setContext(prev => prev === target ? { ...target, ...result } : prev);
    adapter.call("tuningMapCheck", { document: sheet.rootDocument, blockId })
      .then(finish, e => finish({ reason: mapReason(e).split(". ")[0] }));
  }
  const reason = context.reason ?? (!context.selection && "확인 중");
  const actions = context.sheet === sheet && file ? [{
    id: "tuning-map", group: "ac", label: "튜닝" + (reason ? " · " + reason : ""), disabled: !!reason,
    run: () => commit(async () => {
      try {
        // Committing the drafts can have changed the circuit since the menu opened.
        const { rootDocument, revision } = currentSheet();
        await adapter.call("startMap", { file, document: rootDocument, expectedRevision: revision, blockId: context.blockId });
      } catch (e) { throw Error(mapReason(e)); }
      adapter.openStep(file);
    }),
  }] : [];
  return { check, actions };
}

export function MapOrStep(props) {
  const { file, adapter, request, Step, ui } = props;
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
  const reload = () => setRefresh(n => n + 1);
  if (error) return <ui.ScreenLayout><span role="alert">{mapReason(error)}</span>
    <ui.Button onClick={reload}>다시 확인</ui.Button></ui.ScreenLayout>;
  if (map === undefined) return null;
  return map ? <MapView key={map.mapId} {...props} map={map} reload={reload} /> : <Step {...props} />;
}

function MapView({ map, adapter, ui, file, Charts, reload }) {
  const { mapId, selection, result, site } = map;
  const { blockId } = selection;
  const [revision, setRevision] = useState({});
  const [choice, choose] = useState(map.chosen);
  const [hover, preview] = useState();
  const [busy, setBusy] = useState(false);
  const [applied, setApplied] = useState(false);
  const [error, setError] = useState();
  useEffect(() => watchCircuitRevision(adapter, file, (value, _, editor) =>
    setRevision({ value, editor })), [adapter, file]);
  const stale = revision.value && revision.value !== map.revision;
  useEffect(() => {
    if (stale || !revision.editor) return;
    const mark = id => postSignal(adapter.channel, { file, revision: map.revision, type: "tuningMarker",
      source: "map", blockId: id, site });
    mark(blockId);
    const timer = setInterval(() => mark(blockId), 1200);
    return () => { clearInterval(timer); mark(null); };
  }, [file, adapter.channel, blockId, site?.from, stale, revision.editor, map.revision]);

  const { before, rows, basis, stimulus, done, cells, error: failure, unit } = result;
  const baseline = mapTrace(before, basis);
  const grid = !!result.frequencies_Hz?.length && rows.some(r => r.goal);
  const completed = grid ? rows.filter(r => r.status === "completed") : [];
  const center = rows[Math.floor(rows.length / 2)];
  const selected = completed.find(r => r.caseId === choice) ??
    (done && applicable(center) ? center : completed.find(applicable) ?? completed[0]);
  const shown = completed.find(r => r.caseId === hover) ?? selected;
  const focus = selected && result.sweepId && nearby(result, selected);
  const longer = longerStep(result);
  const locked = busy || !done || !revision.editor || !revision.value;
  const display = useRunDisplay({ runId: mapId, state: result.state,
    timing: { revealAt: map.started + RUN_REVEAL_MS, at: map.at } }, busy);
  async function command(task) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try { await task(); reload(); }
    catch (e) { setError(mapReason(e)); }
    finally { setBusy(false); }
  }
  function start(settings = {}) {
    command(async () => {
      await editorRequest(adapter.channel, file, revision.value, "tuningSource");
      try {
        await adapter.call("startMap", { file, blockId, expectedRevision: revision.value, mapId,
          settings: { step: map.step, ...settings }, chosen: selected?.caseId });
      } catch (e) {
        if (settings.sweepId) throw Error("이전 주파수 측정을 쓸 수 없습니다. 다시 측정하세요.");
        throw e;
      }
    });
  }
  function apply() {
    command(async () => {
      await editorRequest(adapter.channel, file, result.baseRevision, "applyTuning", { mapId, caseId: selected.caseId });
      setApplied(true);
    });
  }
  const leave = back => command(() => adapter.call("leaveMap", { file, mapId, back }));
  const load = stimulus?.kind === "resistance";
  const physical = unit && unit !== "1";
  const scale = physical ? 1000 : 1;
  const delta = physical ? "m" + unit : "";
  const window = grid || baseline ? Math.min((result.end_s - result.start_s) * 1000,
    Math.max(load ? 1 : 2, result.period_s * 20000)) : 0;
  const label = result.channel + (physical ? " · " + unit : "") + (basis === "sample" ? " · PI 표본" : " · 주기 평균");
  const deviation = "목표 대비 편차" + (delta ? " · " + delta : "") + "　허용대 ±" + concise(result.band * scale);
  const response = r => !r.comparisonReady && r !== before ? "판정 보류" : load
    ? fixed(r.under * scale, physical ? 2 : 5) + " / " + fixed(r.over * scale, physical ? 2 : 5) + " " + delta
    : fixed(r.overRatio * 100) + "%";
  const settling = r => r.settled_s == null ? "미정착" : fixed(r.settled_s * 1000, 3) + " ms";
  const traces = [baseline, mapTrace(shown, basis)].filter(Boolean);
  const old = stale || applied;
  return <ui.ScreenLayout fillHeight details={fileName(file)} actions={<div style={line}>
    <ui.Button disabled={!done || busy} onClick={() => leave(false)}>일반 계단 응답</ui.Button>
    <ui.Button onClick={adapter.openCircuit}>회로</ui.Button>
  </div>}>
    <div className="pi-map" style={{ flex: 1, minHeight: 0, overflow: "auto", containerType: "inline-size",
      fontSize: "var(--font-size-xs)", fontVariantNumeric: "tabular-nums", color: "var(--id-color-text)" }}>
      <style>{`
        .pi-map .split { display:grid; grid-template-columns: minmax(450px,39%) minmax(0,1fr); }
        .pi-map .cell { background:var(--id-color-surface); border:${border}; color:inherit; font:inherit;
          border-radius:var(--id-radius-md); min-width:0; padding:var(--space-1); position:relative; }
        .pi-map .cell:disabled { background:transparent; border-style:dashed; color:${muted}; }
        .pi-map .cell:enabled { cursor:pointer; }
        .pi-map .cell:is(:enabled:hover,:focus-visible,[aria-pressed=true]) {
          border-color:${blue}; color:${blue}; background:color-mix(in srgb, ${blue} 7%, var(--id-color-surface)); }
        .pi-map .cell[aria-pressed=true] { box-shadow:inset 0 0 0 1px ${blue}; }
        @container (max-width: 970px) { .pi-map .split { grid-template-columns:minmax(0,1fr); } }
      `}</style>
      <div style={{ ...line, paddingBlock: "var(--space-2)", borderBlock: border }}>
        <ui.Button variant="ghost" size="sm" onClick={adapter.openCircuit}>{blockId}</ui.Button>
        <b>{role[selection.role]}</b> · {selection.sensor} 뒤 교란
        {stimulus && <span style={right}>{load ? "부하" : "지령"} {concise(stimulus.before)} → {concise(stimulus.after)}
          {load && " Ω"}　{fixed(result.start_s * 1000)} ms에 변경 · {fixed((result.end_s - result.start_s) * 1000)} ms 관찰</span>}
      </div>
      <div style={{ ...line, paddingBlock: "var(--space-2)", color: muted }} role="status">
        <strong>{stageLabel(result)}</strong>
        {display.late && <span>{lateText}</span>}
        {done && cells.total > 0 && <span>후보 {cells.completed}/{cells.total}{cells.unavailable > 0 && " · 계산 불가 " + cells.unavailable}</span>}
        {done && elapsedLabel(map.elapsed)}
        {result.measured && <span>실측 교차 {result.measured.gainCrossover_Hz == null ? "없음" : hz(result.measured.gainCrossover_Hz)} · 위상 여유 {margin(result.measured, true)} · 이득 여유 {margin(result.measured)}</span>}
        {old && <strong style={{ color: warning }}>{applied && !stale ? "적용 전 지도입니다. 다시 측정하세요." :
          (applied ? "적용됨 · " : "") + "회로가 바뀌어 지난 지도입니다."}</strong>}
        {done && !revision.editor && <span>적용하거나 다시 측정하려면 회로 탭을 여세요.</span>}
        <div style={{ ...line, ...right }}>
          {map.back && <ui.Button disabled={!done || busy} onClick={() => leave(true)}>이전 지도</ui.Button>}
          {done ? <ui.Button disabled={locked} onClick={() => start()}>다시 측정</ui.Button> :
            <RunButton ui={ui} display={display} disabled={busy || !display.visible || display.stopping}
              onClick={() => command(() => adapter.call("tuningMapStop", { mapId }))} />}
        </div>
      </div>
      {(failure || error) && <strong role="alert" style={{ color: warning }}>{error ?? mapReason(failure)}</strong>}
      {failure?.code === "unsettledBaseline" && <div style={line}>
        <span>지령과 출력 한계, PI 초기값을 확인하세요.</span>
        {longer && <ui.Button disabled={locked || old} onClick={() => start({ step: { ...map.step, ...longer } })}>
          {longer.start_s ? "기동" : "관찰"} 시간 2배로 다시 실행 · {concise((longer.start_s ?? longer.duration_s) * 1000)} ms</ui.Button>}
      </div>}
      <div className={grid ? "split" : undefined} style={{ borderBlock: border }}>
        {grid && <Grid {...{ ui, result, selected, choose, preview, response, settling, load, window }}
          zoom={() => start(focus)} disabled={locked || old || !focus} />}
        <div style={{ display: "flex", flexDirection: "column", padding: "var(--space-3)", gap: "var(--space-2)" }}>
          {shown && <div style={line}>
            <strong style={{ color: blue }}>{shown !== selected ? "미리보기" : "선택"}　목표 {goalLabel(shown)}</strong>
            <b style={right}>{gains(shown)}</b>
          </div>}
          {!traces.length ? <div style={{ padding: "var(--space-4)", color: muted }}>
            {done ? "표시할 응답이 없습니다." : "회로 사본에서 계산합니다. 원본은 바뀌지 않습니다."}</div> : <>
            <div style={line}><span style={{ color: muted }}>┄┄ 조정 전</span>
              {shown && <span style={{ color: blue }}>━━ 후보</span>}
              {shown && shown.peak_s * 1000 > window && <span>피크 {concise(shown.peak)} {physical && unit} · {concise(shown.peak_s * 1000)} ms</span>}
              <span style={right}>목표 {concise(result.target)} {physical && unit}</span></div>
            <Charts step={result} rows={traces}
              map={{ scale, window: grid ? window : Infinity, label, deviation }} />
            <div style={{ ...line, padding: "var(--space-2)", background: tint, borderBlock: border }}>
              {[[load ? "강하 / 상승" : "오버슈트", response(shown ?? before)],
                ["정착 시간", settling(shown ?? before)], ...(shown ? [["예상 최소 위상 여유", margin(shown.summary, true)],
                ["예상 최소 이득 여유", margin(shown.summary)]] : [])].map(([name, value]) =>
                <div key={name} style={{ flex: "1 0 auto", paddingInline: "var(--space-2)", borderLeft: border }}>
                  <div style={{ color: muted }}>{name}</div><b style={{ fontSize: "var(--font-size-sm)" }}>{value}</b>
                </div>)}
            </div>
          </>}
          <Warnings {...{ shown, before, result }} />
        </div>
      </div>
      {selected && <div style={{ ...line, padding: "var(--space-3)" }}>
        <b>적용 대상　{blockId} · {goalLabel(selected)}</b>{gains(selected)}
        {!applicable(selected) && <span style={{ color: warning }}>정착과 비교 조건을 확인하세요.</span>}
        <div style={right}><ui.Button variant="default" disabled={locked || old || !applicable(selected)} onClick={apply}>회로에 적용</ui.Button></div>
      </div>}
    </div>
  </ui.ScreenLayout>;
}

function margin(summary, phase = false) {
  const v = phase ? summary?.phaseMargin_deg : summary?.gainMargin_dB;
  const state = phase ? summary?.phaseMarginStatus : summary?.gainMarginStatus;
  return v == null ? state === "none" ? "교차 없음" : "확인 불가" : fixed(v, 2) + (phase ? "°" : " dB");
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
  return <div style={{ color: warning }}>{[...warnings].join(" ")}</div>;
}

function Grid({ ui, result, selected, choose, preview, response, settling, load, window, zoom, disabled }) {
  const { frequencies_Hz: xs, phaseMargins_deg: ys, rows, period_s, target, basis } = result;
  const curves = rows.map(r => {
    const trace = mapTrace(r, basis);
    return trace && stepTrace(trace, period_s * 1000, 0, window, 140);
  });
  const values = curves.flatMap(points => points?.map(p => p.v) ?? []);
  const high = Math.max(target, ...values), low = Math.min(target, ...values);
  const y = v => 55 - (v - low) / (high - low || 1) * 50;
  function cell(i) {
    const r = rows[i], points = curves[i];
    const picked = selected?.caseId === r.caseId;
    const notice = r.error ? mapReason(r.error) : { canceled: "중지됨", notRun: result.done ? "미실행" : "대기 중",
      running: "계산 중", failed: "실행 실패" }[r.status];
    return <button key={r.caseId} className="cell" aria-pressed={picked} disabled={!points}
      aria-label={goalLabel(r) + " · " + (points ? response(r) + " · " + settling(r) : notice)}
      onMouseEnter={() => preview(r.caseId)} onMouseLeave={() => preview(null)}
      onFocus={() => preview(r.caseId)} onBlur={() => preview(null)} onClick={() => choose(r.caseId)}>
      {points ? <>
        {picked && <b style={{ position: "absolute", top: 2, right: 5 }}>✓</b>}
        <svg width="100%" height="62" viewBox="0 0 140 60" preserveAspectRatio="none" aria-hidden="true">
          <path d={"M0 " + y(target) + "h140"} stroke="var(--id-color-success)" strokeDasharray="4 3" />
          <path fill="none" stroke={blue} strokeWidth="1.7" vectorEffect="non-scaling-stroke"
            d={points.map((p, j) => (j ? "L" : "M") + p.t / window * 140 + "," + y(p.v)).join("")} />
        </svg>
        <b style={{ display: "flex", justifyContent: "center", flexWrap: "wrap", columnGap: 4 }}>
          <span>{response(r)}</span><span>· {settling(r)}</span></b>
      </> : notice}
    </button>;
  }
  return <div style={{ padding: "var(--space-3)", background: tint, borderRight: border, display: "grid", gap: "var(--space-2)" }}>
    <div style={line}><b style={{ fontSize: "var(--font-size-sm)" }}>{result.reusedSweep ? "주변 자세히" : "응답 지도"}</b>
      <span style={right}>목표 교차 주파수 →</span></div>
    <div style={{ display: "grid", gap: "var(--space-1)", textAlign: "center", gridTemplateColumns:
      "auto repeat(" + xs.length + ", minmax(0, 1fr))", gridTemplateRows: "auto repeat(" + ys.length + ", minmax(105px,1fr))" }}>
      <span>위상<br/>여유</span>{xs.map(f => <b key={f} style={{ alignSelf: "center" }}>{hz(f)}</b>)}
      {ys.map((margin, j) => <React.Fragment key={j}>
        <b style={{ alignSelf: "center" }}>{concise(ys[ys.length - 1 - j])}°</b>
        {xs.map((_, i) => cell((ys.length - 1 - j) * xs.length + i))}
      </React.Fragment>)}
    </div>
    <span style={{ color: muted }}>{load ? "강하 / 상승" : "오버슈트"} · 정착 시간　0–{concise(window)} ms 공통 축</span>
    <div style={line}><ui.Button disabled={disabled} onClick={zoom}>주변 더 보기</ui.Button>
      가리키면 비교하고 클릭하면 선택합니다.</div>
  </div>;
}
