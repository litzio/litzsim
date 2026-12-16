import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { coreCall, postSignal, failureText, fileName, openCircuitWaveform, sameFile, watchCircuitRevision, WAVEFORM_SCREEN } from "./rules.js";
import { autoRange, formatValue, niceStep, ticks, tickLabels } from "./plot.js";
import { Location, Signals, PairError } from "./ac-sweep.jsx";
import { directTarget, pairOf, responseNames, signalName, acState, matchesAcCircuit, peakRequiredText, pointState, pointWarnings } from "./ac-sweep.js";
import { RUN_POLL_MS } from "./run-progress.js";
import { CompensatorRow, useCompensator } from "./compensator.jsx";

const border = "var(--border-width) solid var(--id-color-border)";
const muted = "var(--id-color-text-muted)";
const warning = "var(--id-color-warning)";
const danger = "var(--id-color-danger)";
const colors = ["var(--id-color-accent-blue)", "color-mix(in srgb, var(--id-color-danger) 65%, var(--id-color-warning))"];
const surface = "var(--id-color-surface)";
const rowStyle = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-2)" };
const number = (value, unit = "") => Number.isFinite(value) ? value.toFixed(2) + unit : "—";
const missing = { none: "교차 없음", measuring: "측정 중", notApplicable: "해당 없음" };

export default function BodeScreen({ ui, invoke, channel, openScreen, fileOpen }) {
  const file = fileOpen?.path;
  const adapter = useMemo(() => ({
    call: coreCall(invoke), channel,
    openCircuit: () => openScreen("main", { file }),
    openScreen: file => openScreen(WAVEFORM_SCREEN, { beside: true, file }),
  }), [invoke, channel, openScreen, file]);
  return file ? <Bode key={file} {...{ ui, adapter, file }} request={fileOpen.request} />
    : <ui.ScreenLayout>회로의 AC 스윕에서 보드선도를 여세요.</ui.ScreenLayout>;
}

function Bode({ ui, adapter, file, request }) {
  const [revision, setRevision] = useState({});
  const [result, setResult] = useState();
  const [error, setError] = useState();
  const [runs, setRuns] = useState();
  async function listRuns() {
    const reply = await adapter.call("runs", { file });
    return new Map(reply.runs.map(r => [r.runId, r]));
  }
  useEffect(() => {
    let live = true;
    const refresh = () => listRuns().then(list => { if (live) setRuns(list); },
      e => { if (live) setError(e); });
    if (result) refresh();
    window.addEventListener("focus", refresh);
    return () => { live = false; window.removeEventListener("focus", refresh); };
  }, [adapter, file, result?.sweepId, result?.counts?.completed, result?.done]);
  useEffect(() => watchCircuitRevision(adapter, file, (value, simulationRevision, editor) => {
    setRevision(known => known.value === value && known.simulationRevision === simulationRevision && known.editor === editor
      ? known : { value, simulationRevision, editor });
  }), [file, adapter]);
  useEffect(() => {
    let timer, generation = 0;
    async function read(published = false) {
      const seq = ++generation;
      clearTimeout(timer);
      try {
        const { sweep, comparison } = await adapter.call("readAcSweep", { file });
        if (seq !== generation) return;
        setResult(sweep && { ...sweep, comparison });
        setError(null);
        if (sweep && !sweep.done) timer = setTimeout(read, published ? 2 * RUN_POLL_MS : RUN_POLL_MS);
      } catch (e) { if (seq === generation) setError(e); }
    }
    const unsubscribe = adapter.channel?.subscribe(message => {
      if (message?.type === "acUpdated" && sameFile(message.file, file)) read(true);
    });
    read();
    return () => { ++generation; clearTimeout(timer); unsubscribe?.(); };
  }, [adapter, file, request]);

  async function showWave(point) {
    try {
      const current = await listRuns();
      setRuns(current);
      if (!readable(current.get(point.runId))) return;
      if (!await openCircuitWaveform(adapter, file, point.runId)) throw Error("파형 탭을 열 수 없습니다.");
    } catch (e) { setError(e); }
  }
  return <ui.ScreenLayout fillHeight details={fileName(file)} actions={<ui.Button onClick={adapter.openCircuit}>회로</ui.Button>}>
    {error && <span role="alert" style={{ color: danger }}>{failureText(error)}</span>}
    {result === null && "아직 AC 스윕 결과가 없습니다."}
    {result && <ResponseView key={result.sweepId} {...{ ui, result, runs, showWave, adapter, file, revision }}
      stale={matchesAcCircuit(result, revision.value, revision.simulationRevision) === false} />}
  </ui.ScreenLayout>;
}

function ResponseView({ ui, result: original, adapter, file, revision, stale, ...rest }) {
  const [projection, setProjection] = useState();
  const [custom, setCustom] = useState(false);
  const [pick, setPick] = useState();
  const [draft, setDraft] = useState();
  const [error, setError] = useState();
  const seq = useRef(0);
  const result = projection ?? original;
  const { sweepId, selection, done } = result;
  const selected = selection?.selected;
  const available = !!selection && original.rows.some(r => r.spectrum?.signals) &&
    original.rows.every(r => r.status !== "completed" || r.spectrum?.signals);
  const enabled = done && available;
  const canPick = enabled && revision.editor && !stale;
  const send = payload => postSignal(adapter.channel, { file, sweepId, ...payload });
  const publish = (response, role, focus) => send({ type: "acDisplay", selected: response, role, focus, enabled: canPick });

  // Send only the pair. The circuit already owns the selection catalog for this sweep.
  useEffect(() => {
    if (!selected) return;
    publish(selected, canPick && pick?.role, false);
    return () => publish(null);
  }, [adapter.channel, file, sweepId, selected, pick, canPick]);
  useEffect(() => () => { ++seq.current; }, []);
  useEffect(() => adapter.channel?.subscribe(m => {
    if (!m || !sameFile(m.file, file) || m.sweepId !== sweepId) return;
    if (m.type === "acQuery" && selected) publish(selected, canPick && pick?.role, false);
    if (!canPick) return;
    if (m.type === "acPick") { setCustom(true); startPick(m.role); }
    if (m.type === "acPicked" && m.role === pick?.role) {
      if (m.options.length === 1) choose({ ...pairOf(selected), ...draft, [m.role]: m.options[0] });
      else setPick({ role: m.role, options: m.options });
    }
  }), [adapter.channel, file, sweepId, selected, pick, draft, canPick]);

  function startPick(role) {
    setPick(role && { role });
    publish(selected, role, true);
  }
  async function choose(pair, direct = true) {
    const id = ++seq.current;
    setPick(null);
    setCustom(direct);
    setDraft(pair);
    setError(null);
    try {
      const { sweep } = await adapter.call("acResponse", { file, sweepId, pair });
      if (id !== seq.current) return;
      setProjection({ ...sweep, done: true, comparison: sweep.selection.selected.loopGain ? original.comparison : null });
      setDraft(null);
      publish(sweep.selection.selected, null, true);
    } catch (e) { if (id === seq.current) setError(e); }
  }
  const kinds = ["loopGain", selection?.defaultResponse === "output" ? "output" : "plant", "compensator", "custom"];
  const direct = result.rows.some(r => r.warnings.includes("weakReference")) && directTarget(result);
  return <Result {...{ ...rest, ui, result, adapter, file, revision, stale }}>
    <div style={{ ...rowStyle, marginBottom: "var(--space-2)" }}>
      {kinds.map(kind => {
        const preset = selection?.responses.find(r => r.kind === kind);
        const pressed = (custom ? "custom" : selected?.kind) === kind;
        const disabled = !enabled || !preset && kind !== "custom";
        return <ui.Button key={kind} size="sm" variant={pressed ? "default" : "ghost"} aria-pressed={pressed}
          disabled={disabled} title={enabled && disabled ? "이 위치에서 제공되지 않는 응답입니다." : undefined}
          onClick={() => {
            if (kind !== "custom") return choose(pairOf(preset), false);
            setCustom(true);
            startPick(canPick ? "output" : null);
          }}>{responseNames[kind]}</ui.Button>;
      })}
      {done && !available && <span>신호별 측정값이 없어 응답을 바꿀 수 없습니다.</span>}
    </div>
    {selection && <>
      <div style={{ ...rowStyle, marginBottom: "var(--space-2)" }}>
        {selected.sign < 0 && "−"}
        <b style={{ color: colors[0] }}>{signalName(selection, selected.output)}</b> ÷
        <b style={{ color: "var(--id-color-success)" }}>{signalName(selection, selected.reference)}</b>
        <Location selection={selection} operatingPoint={result.operatingPoint} />
      </div>
      {custom && <Signals {...{ ui, selection, draft, choose, pick, startPick, canPick }} />}
      {error && <PairError {...{ ui, error, choose }} pair={draft} />}
      {direct && canPick && <div style={{ ...rowStyle, color: warning }}>
        기준이 약한 점이 있습니다.
        <ui.Button size="sm" onClick={() => send({ type: "acSetup", target: direct })}>
          조작량에 직접 교란해 다시 측정하기…</ui.Button>
      </div>}
    </>}
  </Result>;
}

const readable = run => run?.channels?.length && run.rows > 0;

function Result({ children, ui, result, runs, showWave, stale, adapter, file, revision }) {
  const { settings, peakSelection, rows, counts } = result;
  const [cursor, setCursor] = useState(null);
  const [folded, setFolded] = useState(false);
  useEffect(() => { if (result.comparison) setFolded(true); }, [!!result.comparison]);
  const table = useRef();
  const selected = cursor?.index;
  useLayoutEffect(() => {
    const body = table.current;
    const row = body?.querySelector("tr[data-selected]");
    if (row) body.scrollTop = row.offsetTop - (body.clientHeight - row.offsetHeight) / 2;
  }, [selected, folded]);
  const loop = settings.mode === "loop";
  const canTune = loop && result.done && rows.some(r => r.status === "completed");
  const tuning = useCompensator(adapter, file, revision, canTune ? result.sweepId : null);
  const prediction = canTune && tuning.open && tuning.preview?.summary ? tuning.preview : null;
  const prior = prediction ? result : loop && result.comparison;
  const shown = prediction ?? result;
  const metrics = [
    ["0 dB 교차", "gainCrossover_Hz", " Hz", shown.gainCrossingStatus],
    ["위상 여유", "phaseMargin_deg", "°", shown.summary.phaseMarginStatus],
    ["이득 여유", "gainMargin_dB", " dB", shown.summary.gainMarginStatus],
  ];
  const failed = rows.filter(r => r.status === "failed").length;
  const warned = rows.filter(r => pointWarnings(r)).length;
  return <div style={{ display: "flex", flexDirection: "column", minHeight: 0, flex: 1, overflow: "auto",
    fontSize: "var(--font-size-xs)", fontVariantNumeric: "tabular-nums", color: muted }}>
    {children}
    <div style={{ ...rowStyle, paddingBottom: "var(--space-2)" }}>
      {!result.selection && <>
        <strong style={{ color: "var(--id-color-text)" }}>{loop ? "루프 이득" : "전송비"} · {settings.blockId}</strong>
        {!loop && <span>{settings.input} → {settings.output}</span>}
      </>}
      <span>{acState(result)}{result.state !== "failed" && <> · {!result.done && counts.completed + " / "}{rows.length}점</>}</span>
      {stale && !(prediction && tuning.applied) && <strong style={{ color: warning }}>이전 결과</strong>}
      <span style={{ marginLeft: "auto" }}>교란 피크 <b>{result.peak == null ? "—" : Number(result.peak.toPrecision(6))}</b>
        {peakSelection && (peakSelection.method === "explicit" ? " · 직접 지정" :
          " · 자동 (평균 절댓값의 " + peakSelection.fraction * 100 + "%)")}</span>
    </div>
    {canTune && !!tuning.candidates.length && <CompensatorRow ui={ui} tuning={tuning} />}
    {loop && <div style={{ ...rowStyle, padding: "var(--space-2)", borderBlock: border, background: "var(--id-color-surface-muted)" }}>
      {metrics.map(([label, key, unit, status], i) => <div key={key} style={{ flex: "1 0 auto" }}>
        {label}{!i && shown.gainCrossings.length > 1 && " · " + shown.gainCrossings.length + "곳"}
        {i === 2 && shown.phaseCrossings.length > 1 && " · " + shown.phaseCrossings.length + "곳"}
        {prior ? <br /> : " "}
        {prior && <>{numberOrStatus(prior.summary[key], unit)} → </>}
        <b style={{ color: prediction ? colors[0] : "var(--id-color-text)", fontSize: "var(--font-size-sm)" }}>
          {numberOrStatus(shown.summary[key], unit, status)}</b>
      </div>)}
    </div>}
    {result.error && <div style={{ color: danger }}>{result.error.code === "peakRequired" ? peakRequiredText : failureText(result.error)}</div>}
    <Charts {...{ result, cursor, setCursor, shown, prior, prediction }} />
    <div style={{ ...rowStyle, borderTop: border }}>
      <ui.Button size="sm" variant="ghost" aria-expanded={!folded} onClick={() => setFolded(!folded)}>
        {folded ? "›" : "⌄"} 측정점 {rows.length}개</ui.Button>
      {!!warned && <span style={{ color: warning }}>△ 경고 {warned}</span>}
      {!!failed && <span style={{ color: danger }}>실패 {failed}</span>}
      <span style={{ marginLeft: "auto" }}>위상 연속 표시</span>
    </div>
    {!folded && <div ref={table} style={{ overflow: "auto", position: "relative", flex: "0 0 23%", minHeight: 84 }}>
      <style>{`
        .ac-points td, .ac-points th { padding: var(--space-1) var(--space-2); border-bottom: ${border}; white-space: nowrap; }
        .ac-points td:last-child { padding-block: 0; }
        .ac-points td button { height: var(--size-view-segment); min-height: 0; padding-block: 0; }
        .ac-points th { position: sticky; top: 0; background: ${surface}; z-index: 1; }
        .ac-points tr[data-selected] { background: var(--id-color-surface-selected); }
        .ac-points tr:hover { background: var(--id-color-surface-hover); }
        .ac-points td:nth-child(n+4), .ac-points th:nth-child(n+4) { text-align: left; }
      `}</style>
      <table className="ac-points" style={{ width: "100%", borderSpacing: 0, textAlign: "right", color: "var(--id-color-text)" }}>
        <thead><tr><th>주파수 (Hz)</th><th>이득 (dB)</th><th>위상 (°)</th><th>경고 / 상태</th><th>파형</th></tr></thead>
        <tbody>{rows.map((r, i) => {
          const warnings = pointWarnings(r);
          const bad = r.status === "failed";
          const run = runs?.get(r.runId);
          const pruned = r.runDirectoryReason === "pruned" || result.done && runs && r.runId && !run;
          return <tr key={i} data-selected={selected === i || undefined}>
            <td>{number(r.frequency_Hz)}</td><td>{number(r.gain_dB)}</td><td>{number(r.unwrappedPhase_deg)}</td>
            <td style={{ color: bad ? danger : warnings ? warning : muted }} title={bad ? pointState(r) : undefined}>
              {[pointState(r), warnings && "△ " + warnings].filter(Boolean).join(" · ") || "—"}</td>
            <td>{!pruned && readable(run) ? <ui.Button size="sm" variant="ghost" onClick={() => showWave(r)}>파형</ui.Button>
              : pruned ? "실행 정리됨" : run ? "기록 없음" : "—"}</td>
          </tr>;
        })}</tbody>
      </table>
    </div>}
  </div>;
}

function numberOrStatus(value, unit, status) {
  return value == null ? missing[status] ?? "교차 없음" : number(value, unit);
}

// Only axis coordinates and ticks are generated here. All markers use core rows or crossings.
function Charts({ result, cursor, setCursor, shown, prior, prediction }) {
  const area = useRef();
  const [size, setSize] = useState({});
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => setSize(entry.contentRect));
    observer.observe(area.current);
    return () => observer.disconnect();
  }, []);
  const { rows } = result;
  const { gainCrossings, phaseCrossings, summary } = shown;
  const { width = 0, height = 0 } = size;
  const left = 50, right = width - 24, bottom = height - 40;
  const panel = bottom / 2;
  const from = rows[0].frequency_Hz, to = rows.at(-1).frequency_Hz;
  const x = hz => left + (right - left) * (from === to ? 0.5 : Math.log(hz / from) / Math.log(to / from));
  // The upper edge of the recommended band is one decade below the reference.
  const band = from === to ? (rows[0].warnings.includes("aboveRecommendedBand") ? left : Infinity) : x(result.reference_Hz / 10);
  const labels = [from];
  for (let base = 10 ** Math.floor(Math.log10(from)); base <= to && base > 0; base *= 10) {
    for (const m of [1, 1.5, 2, 2.5, 3, 4, 5, 6, 7, 8, 9]) {
      const hz = base * m;
      if (x(hz) - x(labels.at(-1)) > 56 && x(to) - x(hz) > 56) labels.push(hz);
    }
  }
  if (to !== from) labels.push(to);
  const selected = rows[cursor?.index];
  const guide = selected && x(selected.frequency_Hz);
  function move(event) {
    const rect = area.current.getBoundingClientRect();
    const px = event.clientX - rect.left;
    let index, distance = Infinity;
    rows.forEach((r, i) => {
      const dx = Math.abs(x(r.frequency_Hz) - px);
      if (r.status === "completed" && dx < distance) { distance = dx; index = i; }
    });
    if (index != null && index !== cursor?.index) setCursor({ index, y: event.clientY - rect.top });
  }
  function graph(key, title, reference, crossings, index) {
    const color = colors[index];
    const top = panel * index + 26, end = panel * (index + 1) - 8;
    const hz = index ? summary.gainCrossover_Hz : summary.phaseCrossover_Hz;
    const margin = index ? summary.phaseMargin_deg : summary.gainMargin_dB;
    const arrow = result.settings.mode === "loop" && Number.isFinite(hz) && Number.isFinite(margin);
    const range = [...shown.rows, ...(prior?.rows ?? [])].map(r => [r[key], r[key]]);
    if (arrow) range.push([reference, reference]);
    const [low, high] = autoRange(range);
    const y = value => top + (high - value) / (high - low) * (end - top);
    const step = niceStep(high - low, Math.max(2, (end - top) / 26));
    const levels = ticks(low, high, step) ?? [];
    const values = tickLabels(levels, step);
    const path = points => points.map((r, i) => r[key] == null ? "" :
      (points[i - 1]?.[key] == null ? "M" : "L") + x(r.frequency_Hz) + "," + y(r[key])).join("");
    const ax = arrow && x(hz), ay = y(reference), by = y(reference + (index ? margin : -margin));
    const direction = Math.sign(by - ay) * Math.min(5, Math.abs(by - ay) / 2);
    const flip = ax > right - 90 || index && ax > (right + left) / 2;
    return <g>
      <text x={left} y={top - 10} fill={color} fontWeight="bold">{title}</text>
      {band < right && <rect x={Math.max(left, band)} y={top} width={right - Math.max(left, band)} height={end - top}
        fill={warning} opacity=".08" />}
      {band >= left && band < right && <line x1={band} x2={band} y1={top} y2={end} stroke={warning} strokeDasharray="3 4" />}
      {labels.map(hz => <line key={hz} x1={x(hz)} x2={x(hz)} y1={top} y2={end} stroke="var(--id-color-border-subtle)" />)}
      {levels.map((level, i) => <g key={i}>
        <text textAnchor="end" x={left - 7} y={y(level) + 4}>{values[i]}</text>
        <line x1={left} x2={right} y1={y(level)} y2={y(level)} stroke="var(--id-color-border-subtle)" />
      </g>)}
      <rect x={left} y={top} width={right - left} height={end - top} stroke="var(--id-color-border)" fill="none" />
      {low <= reference && high >= reference && <line x1={left} x2={right} y1={y(reference)} y2={y(reference)}
        stroke={muted} strokeDasharray="4 4" />}
      {prior && <path d={path(prior.rows)} stroke={muted} strokeWidth={prediction ? 1.4 : 3.6}
        opacity={prediction ? .55 : .8} strokeDasharray="5 4" fill="none" />}
      <g opacity={prediction ? .45 : 1}>
      {rows.map((r, i) => r[key] == null && pointWarnings(r) ?
        <path key={i} d="M0 -5L5 4H-5Z" transform={`translate(${x(r.frequency_Hz)} ${end})`}
          stroke={warning} fill={surface}><title>{pointWarnings(r)}</title></path>
        : r[key] != null && <g key={i} transform={`translate(${x(r.frequency_Hz)} ${y(r[key])})`}>
        {pointWarnings(r) ? <path d="M0 -5L5 4H-5Z" stroke={warning} fill={surface} strokeWidth="1.5" />
          : <circle r={r === selected ? 4 : 2.7} stroke={color} strokeWidth="1.4" fill={r === selected ? color : surface} />}
      </g>)}
      </g>
      <path d={path(shown.rows)} stroke={color} strokeWidth="1.6" fill="none" />
      {arrow && <g fill={color}>
        <line x1={ax} x2={ax} y1={ay} y2={by} stroke={color} strokeWidth={1.6} />
        <path d={`M${ax} ${ay}l-4 ${direction}h8Z M${ax} ${by}l-4 ${-direction}h8Z`} />
        <text x={ax + (flip ? -8 : 8)} textAnchor={flip ? "end" : "start"} y={(ay + by) / 2 + 4}
          stroke={surface} strokeWidth={4} paintOrder="stroke" fontWeight="bold">{number(margin, index ? "°" : " dB")}</text>
      </g>}
      {result.settings.mode === "loop" && crossings.map((c, i) => <path key={i} d="M0 -5L5 0L0 5L-5 0Z" stroke={surface}
        fill={c.warned.some(Boolean) ? warning : "var(--id-color-text)"} transform={`translate(${x(c.frequency_Hz)} ${y(reference)})`} />)}
      {selected && <line x1={guide} x2={guide} y1={top} y2={end} stroke={muted} strokeDasharray="3 3" />}
    </g>;
  }
  return <div ref={area} style={{ flex: 1, position: "relative", minHeight: 300 }}
    onPointerMove={move} onPointerLeave={() => setCursor(null)}>
    {width > 80 && <svg width={width} height={height} style={{ position: "absolute", inset: 0 }} fill={muted}>
      {graph("gain_dB", "이득 (dB)", 0, gainCrossings, 0)}
      {graph("unwrappedPhase_deg", "위상 (°)", -180, phaseCrossings, 1)}
      {labels.map(hz => <text key={hz} x={x(hz)} y={bottom + 10} textAnchor="middle">{formatValue(hz, "", 4)}</text>)}
      <text x={left} y={height - 8}>{prediction ? "○ 측정 → ━ 예상" : prior ? "┄ 예상 → ○ 재측정" : "○ 측정점"}{result.settings.mode === "loop" && "　◆ 교차"}</text>
      {band < right && <text x={right} y={16} textAnchor="end" fill={warning}>△ 권장 대역 초과</text>}
      <text x={right} y={height - 8} textAnchor="end">주파수 (Hz) · 로그</text>
    </svg>}
    {selected && <div role="tooltip" style={{ position: "absolute", pointerEvents: "none", width: 154,
      left: Math.max(0, guide + 165 < width ? guide + 10 : guide - 164), top: Math.max(0, Math.min(cursor.y, height - 115)),
      background: surface, border, borderRadius: "var(--id-radius-sm)", boxShadow: "var(--shadow-overlay)",
      padding: "var(--space-2)", color: "var(--id-color-text)" }}>
      <strong>{number(selected.frequency_Hz, " Hz")}</strong>
      <div style={{ color: colors[0] }}>이득　{number(selected.gain_dB, " dB")}</div>
      <div style={{ color: colors[1] }}>위상　{number(selected.unwrappedPhase_deg, "°")}</div>
      {prior && <div>예상　{number((prediction || prior).rows[cursor.index]?.gain_dB, " dB")} · {number((prediction || prior).rows[cursor.index]?.unwrappedPhase_deg, "°")}</div>}
      {pointWarnings(selected) && <div style={{ color: warning }}>△ {pointWarnings(selected)}</div>}
    </div>}
  </div>;
}
