import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { coreCall, failureText, fileName, openCircuitWaveform, sameFile, watchCircuitRevision, WAVEFORM_SCREEN } from "./rules.js";
import { CompensatorRow, editorRequest, useCompensator } from "./compensator.jsx";
import { MapOrStep } from "./tuning-map.jsx";
import { RunButton, useRunDisplay } from "./run-progress.jsx";
import { RUN_POLL_MS, RUN_REVEAL_MS } from "./run-progress.js";
import { autoRange, niceStep, ticks } from "./plot.js";
import { initialStep, restoreStep, stepLoadNotice, stepMessage, stepProblem, stepSelection, stepSettings, stepStale, stepTrace } from "./step-response.js";

const border = "var(--border-width) solid var(--id-color-border)";
const text = "var(--id-color-text)";
const muted = "var(--id-color-text-muted)";
const blue = "var(--id-color-accent-blue)";
const warning = "var(--id-color-warning)";
const surface = "var(--id-color-surface-muted)";
const row = { display: "flex", flexWrap: "wrap", gap: "var(--space-2)", alignItems: "center" };
const pair = { ...row, flexWrap: "nowrap", gap: "var(--space-1)" };
const number = (v, decimals = 2) => Number.isFinite(v) ? String(Number(v.toFixed(decimals))) : "—";
const name = (r, step) => step.rows.length === 1 ? "현재 회로" : r.caseId === "after" ? "조정 후" : "조정 전";
const stateNames = { completed: "완료", failed: "실행 실패", canceled: "중지됨", notRun: "미실행", running: "실행 중" };

export default function StepScreen({ ui, invoke, channel, openScreen, fileOpen }) {
  const file = fileOpen?.path;
  const adapter = useMemo(() => ({
    call: coreCall(invoke), channel,
    openCircuit: () => openScreen("main", { file }),
    openBode: () => openScreen("bode", { file }),
    openScreen: file => openScreen(WAVEFORM_SCREEN, { beside: true, file }),
  }), [invoke, channel, openScreen, file]);
  return file ? <MapOrStep key={file} {...{ ui, adapter, file, Step, Charts }} request={fileOpen.request} />
    : <ui.ScreenLayout>회로에서 계단 응답을 여세요.</ui.ScreenLayout>;
}

function useStepRun(adapter, file) {
  const [session, setSession] = useState();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState();
  const owner = useRef();
  useEffect(() => {
    let timer, generation = 0;
    const interrupted = "계단 응답 실행이 끊겼습니다. 다시 실행하세요.";
    async function read(commandError) {
      const n = ++generation;
      clearTimeout(timer);
      try {
        const result = await adapter.call("readStep", { file });
        if (n !== generation) return;
        setSession(result);
        setError(result.interrupted ? Error(interrupted) : commandError);
        if (result.step && !result.step.done) timer = setTimeout(read, RUN_POLL_MS);
      } catch (e) {
        if (n !== generation) return;
        setError(e);
        // A broken connection alone cannot tell us whether the run survived.
        if (!e.code) timer = setTimeout(read, RUN_POLL_MS);
      }
    }
    owner.current = async (operation, input) => {
      const n = ++generation;
      clearTimeout(timer);
      setPending(true);
      setError(null);
      let commandError;
      try {
        const result = await adapter.call(operation, { file, ...input });
        if (result.interrupted) commandError = Error(interrupted);
      } catch (e) { commandError = e; }
      if (n !== generation) return;
      await read(commandError);
      setPending(false);
    };
    read();
    return () => { ++generation; clearTimeout(timer); };
  }, [adapter, file]);
  return { session, pending, error, command: owner.current };
}

function Step({ ui, adapter, file, request }) {
  const [revision, setRevision] = useState({});
  const [catalog, setCatalog] = useState();
  const [form, setForm] = useState();
  const [sweep, setSweep] = useState();
  const run = useStepRun(adapter, file);
  const { session } = run;
  const step = session?.step;
  useEffect(() => watchCircuitRevision(adapter, file, (value, _, editor) => {
    setRevision(old => old.value === value && old.editor === editor ? old : { value, editor });
  }), [adapter, file]);
  useEffect(() => {
    let live = true;
    const { value, editor } = revision;
    if (!value) return;
    async function load() {
      try {
        if (editor) await editorRequest(adapter.channel, file, value, "tuningSource");
        if (!live) return;
        const result = await adapter.call("stepResponsePreview", { file, expectedRevision: value, editor });
        if (live && result.revision === value) setCatalog({ ...result, source: revision });
      } catch (error) { if (live) setCatalog({ source: revision, error }); }
    }
    load();
    return () => { live = false; };
  }, [adapter, file, revision, request]);
  useEffect(() => {
    let sequence = 0;
    async function read() {
      const n = ++sequence;
      try {
        const { sweep } = await adapter.call("readAcSweep", { file });
        if (n === sequence) setSweep(sweep);
      } catch { if (n === sequence) setSweep(null); }
    }
    const off = adapter.channel?.subscribe(m => {
      if (m?.type === "acUpdated" && sameFile(m.file, file)) read();
    });
    read();
    return () => { sequence++; off?.(); };
  }, [adapter, file, request]);

  const current = catalog?.source === revision ? catalog : null;
  useEffect(() => {
    if (!current?.defaults || !session) return;
    setForm(old => restoreStep(current, old ?? session.snapshot?.form));
  }, [current, !!session]);

  const loop = current?.loops?.find(l => l.sum === form?.sum);
  const canTune = sweep?.done && sweep.settings.mode === "loop" && sweep.rows.some(r => r.status === "completed");
  const tuning = useCompensator(adapter, file, revision, loop && canTune ? sweep.sweepId : null, loop, true);
  const settings = form && stepSettings(form);
  const draft = !!tuning.draft.goal || Object.keys(tuning.draft.values).length > 0;
  const compare = draft && !tuning.applied;
  const edit = compare ? tuning.preview : { ops: [] };
  const stale = step && (!form || !tuning.active || tuning.version == null || stepStale(session, revision.value, form, edit));
  const running = step && !step.done;
  const progress = running && step.rows.reduce((sum, r) => sum + (r.status === "completed" ? 1 :
    r.stopTime ? r.simulatedTime / r.stopTime : 0), 0) / step.rows.length;
  const display = useRunDisplay(step && { runId: session.id, state: step.state, progress,
    timing: { revealAt: session.startedAt + RUN_REVEAL_MS } }, run.pending);
  const problem = !running && current?.defaults && form && (stepProblem(current, form) ||
    (compare && !tuning.preview?.ops?.length && "비교할 보상기 값을 확인하거나 원래대로 되돌리세요."));
  const disabled = run.pending || !session || (running ? !display.visible || display.stopping :
    !!problem || !loop || !settings || !tuning.active || tuning.version == null);
  function execute() {
    if (running) return run.command("stepResponseStop", { id: session.id });
    run.command("stepResponseStart", { settings, expectedRevision: revision.value, version: tuning.version,
      snapshot: { form }, comparison: compare ? { sweepId: tuning.measurement, token: tuning.preview.token } : null });
  }
  const error = current?.error ?? run.error;
  const loadNotice = stepLoadNotice(current, loop);
  const preview = tuning.open && tuning.preview;
  return <ui.ScreenLayout fillHeight details={fileName(file)} actions={<div style={row}>
    {sweep && <ui.Button onClick={adapter.openBode}>보드선도</ui.Button>}
    <ui.Button onClick={adapter.openCircuit}>회로</ui.Button>
  </div>}>
    <div style={{ display: "flex", flexDirection: "column", flex: 1, minHeight: 0, overflow: "auto",
      fontSize: "var(--font-size-xs)", fontVariantNumeric: "tabular-nums", color: muted }}>
      {error && <strong role="alert" style={{ color: "var(--id-color-danger)" }}>
        {stepMessage(error, true)}</strong>}
      {problem && <strong role="status" style={{ color: warning }}>{problem}</strong>}
      {loadNotice && <div>{loadNotice}</div>}
      {loop?.heldReference != null && form.kind === "resistance" &&
        <div>부하 시험에서는 {loop.reference} 지령을 처음부터 {loop.heldReference}로 유지합니다.</div>}
      {current?.excluded?.length > 0 && !loop?.stimuli.length && current.excluded.map((e, i) =>
        <div key={i}>{e.targetId} · {stepMessage(e)}</div>)}
      {loop && (loop.compensators.length > 0 || draft) && <CompensatorRow ui={ui} tuning={tuning} />}
      {(current?.defaults && form || running) && <div style={{ ...row, borderBlock: border, paddingBlock: "var(--space-2)" }}>
        {current?.defaults && form && <Conditions {...{ ui, form, setForm, loop, current }} />}
        <div style={{ marginLeft: "auto", opacity: problem ? .5 : 1 }} title={problem || undefined}>
          <RunButton ui={ui} disabled={disabled} onClick={execute}
            display={running ? display : { ...display, button: compare ? "비교 실행" : "실행" }} />
        </div>
      </div>}
      <div style={{ ...row, paddingBlock: "var(--space-1)" }}>
        {stale && <strong style={{ color: warning }}>이전 결과</strong>}
        {step?.rows.map((r, i) => <span key={i} style={{ color: i === step.rows.length - 1 ? blue : muted }}>
          {i === step.rows.length - 1 ? "━━ " : "┄┄ "}{name(r, step)}
          {(!step.done || r.status !== "completed") && " · " + (r.stage === "warmup" ? "기동" :
            r.stage === "observation" ? "관찰" : stateNames[r.status])}
          {r.stopTime > 0 && r.status === "running" && " " + number(1000 * r.simulatedTime, 1) + " / " + number(1000 * r.stopTime, 1) + " ms"}
        </span>)}
        {preview?.summary && <span>예상 교차 {number(preview.summary.gainCrossover_Hz)} Hz　위상 여유 {number(preview.summary.phaseMargin_deg)}°　이득 여유 {number(preview.summary.gainMargin_dB)} dB</span>}
        {step && <span role="status" style={{ marginLeft: "auto" }}>{stateNames[step.state] ?? display.announcement}</span>}
      </div>
      {step && <Results key={session.id} {...{ step, ui, adapter, file, request }} />}
    </div>
  </ui.ScreenLayout>;
}

function Conditions({ ui, current, loop, form, setForm }) {
  const change = patch => setForm({ ...form, ...patch });
  const options = values => values.map(value => ({ value, label: value }));
  const field = (key, label, width = 63) => <div style={{ width }}>
    <ui.Input compact aria-label={label} value={form[key]} onChange={e => change({ [key]: e.target.value })} /></div>;
  const select = (label, value, choices, onValueChange) => <div style={{ width: 116 }}><ui.Select compact hideLabel
    label={label} value={value ?? ""} options={choices} placeholder="선택…" onValueChange={onValueChange} /></div>;
  const stimulus = loop?.stimuli.find(s => s.kind === form.kind && s.id === form.id);
  function choose(s) { change(stepSelection(loop, s)); }
  return <>
    {current.loops.length > 1 && select("루프", form.sum, options(current.loops.map(l => l.sum)),
      sum => setForm(initialStep(current, sum)))}
    {loop && <>
      <div style={pair}>{[["reference", "지령"], ["resistance", "부하"]].map(([kind, label]) => {
        const option = loop.stimuli.find(s => s.kind === kind);
        return <ui.Button key={kind} size="sm" disabled={!option} aria-pressed={form.kind === kind}
          variant={form.kind === kind ? "default" : "secondary"} onClick={() => choose(option)}>{label}</ui.Button>;
      })}</div>
      <div style={pair}>
        {select("계단 대상", form.id, options(loop.stimuli.filter(s => s.kind === form.kind).map(s => s.id)),
          id => choose(loop.stimuli.find(s => s.id === id && s.kind === form.kind)))}
        {form.before != null ? field("before", "변경 전 값", 74) : stimulus?.before} → {field("after", "변경 후 값", 74)}{form.kind === "resistance" ? "Ω" : ""}
      </div>
      {select("볼 출력", form.channel, loop.outputs.map(o => ({ value: o.channel, label: o.channel + " · " + o.unit })),
        channel => change({ channel }))}
    </>}
    <label style={pair}>시작 {field("start", "시작")} ms</label>
    <label style={pair}>관찰 {field("duration", "관찰")} ms</label>
    <label style={pair}>허용대 ±{field("percent", "허용대", 54)} %</label>
  </>;
}

function Results({ step, ui, adapter, file, request }) {
  const [runs, setRuns] = useState();
  const [error, setError] = useState();
  async function list() {
    const reply = await adapter.call("runs", { file });
    return new Set(reply.runs.filter(r => r.rows > 0 && r.channels?.length).map(r => r.runId));
  }
  useEffect(() => {
    if (!step.done) return;
    let live = true;
    const refresh = () => list().then(result => { if (live) setRuns(result); }, e => { if (live) setError(e); });
    refresh();
    window.addEventListener("focus", refresh);
    return () => { live = false; window.removeEventListener("focus", refresh); };
  }, [adapter, file, request, step.done]);
  async function showWave(id) {
    try {
      const current = await list();
      setRuns(current);
      if (current.has(id) && !await openCircuitWaveform(adapter, file, id)) throw Error("파형 탭을 열 수 없습니다.");
    } catch (e) { setError(e); }
  }
  const { rows, unit } = step;
  const completed = rows.filter(r => r.status === "completed" && r.averages?.length);
  const messages = new Set(rows.flatMap(r => r.warnings.map(w => w.message)));
  const metrics = [["under", "언더슈트", "m" + unit], ["over", "오버슈트", "m" + unit],
    ["peak", "피크", unit], ["peak_s", "피크 시각", "ms"], ["settled_s", "정착 시간", "ms"]];
  function value(r, key) {
    if (r.status !== "completed") return "—";
    if (key === "settled_s" && r[key] == null) return "미정착";
    return key === "peak" ? r[key].toFixed(4) : number(r[key] * 1000);
  }
  return <>
    {error && <span role="alert">{failureText(error)}</span>}
    {rows.map(r => r.error && <strong key={r.caseId} style={{ color: "var(--id-color-danger)" }}>
      {name(r, step)} · {r.error.targetId} {stepMessage(r.error)}</strong>)}
    {completed.length > 0 && <>
      <Charts step={step} rows={completed} />
      <div style={{ ...row, background: surface, borderBlock: border, padding: "var(--space-2)" }}>
        {metrics.map(([key, label, unit]) => <div key={key} style={{ flex: "1 0 auto", borderLeft: border, paddingInline: "var(--space-2)" }}>
          {label} · {unit}
          <div style={{ fontSize: "var(--font-size-sm)", whiteSpace: "nowrap" }}>
            {rows.length === 2 && value(rows[0], key) + " → "}
            <b style={{ color: blue }}>{value(rows.at(-1), key)}</b>
          </div>
        </div>)}
      </div>
    </>}
    {[...messages].map(message => <div key={message} style={{ color: warning }}>
      {rows.filter(r => r.warnings.some(w => w.message === message)).map(r => name(r, step)).join(" · ")}　{message}
    </div>)}
    {step.done && <div style={{ ...row, paddingTop: "var(--space-1)" }}>
      {step.stimulus.id}　{step.stimulus.before} → {step.stimulus.after}　시작 {number(step.start_s * 1000, 5)} ms · 주기 {number(step.period_s * 1e6, 4)} µs
      <div style={{ ...row, marginLeft: "auto" }}>
        {rows.map(r => r.runId && <div key={r.caseId} style={pair}>
          {r.rawRange && <span>마지막 주기 {r.rawRange.map(v => number(v, 4)).join("–")} {unit}</span>}
          <ui.Button variant="ghost" size="sm" disabled={!runs?.has(r.runId)} onClick={() => showWave(r.runId)}>
            {name(r, step)} {runs && !runs.has(r.runId) ? "원본 없음" : "파형"}</ui.Button>
        </div>)}
      </div>
    </div>}
  </>;
}

function Charts({ step, rows, map }) {
  const area = useRef();
  const [size, setSize] = useState({});
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => setSize(entry.contentRect));
    observer.observe(area.current);
    return () => observer.disconnect();
  }, []);
  const { width = 0, height = 0 } = size;
  const { target, unit, band } = step;
  const period = step.period_s * 1000;
  const end = rows[0].averages.length * period;
  const left = 62, right = width - 26;
  const latest = map ? rows[1] : step.rows.at(-1);
  function graph(detail) {
    const top = (detail ? height / 2 : 0) + 40, bottom = top + height / 2 - 67;
    const firstSettle = Math.min(...rows.map(r => r.settled_s == null ? Infinity : r.settled_s * 1000));
    const to = map && !detail ? Math.min(end, map.window) : end;
    const from = detail && map ? 0 : detail ? Math.min(to * .25, 4, firstSettle * .75, Math.max(0, to - period * 12)) :
      -Math.min(rows[0].preAverages.length, Math.max(1, Math.ceil(to / period / 20))) * period;
    const x = t => left + (t - from) / (to - from) * (right - left);
    const convert = v => detail && map ? (v - target) * map.scale : detail ? (v - target) * 1000 : v;
    const traces = rows.map(r => stepTrace(r, period, from, to, right - left));
    const limits = traces.flatMap(points => points.map(p => [convert(p.v), convert(p.v)]));
    limits.push([convert(target - band), convert(target + band)]);
    const [minimum, high] = autoRange(limits);
    // Leave room below a valley for its label, clear of the returning trace and time ticks.
    const marked = latest ?? rows[0];
    const below = map && !detail && step.targetBefore >= target && marked.peak < step.targetBefore && marked.peak_s * 1000 <= to;
    const low = below ? minimum - (high - minimum) * 24 / (bottom - top - 24) : minimum;
    const y = v => top + (high - v) / (high - low) * (bottom - top);
    const Y = v => y(convert(v));
    const dy = niceStep(high - low, Math.max(2, (bottom - top) / 26));
    const dx = niceStep(to - from, Math.max(2, (right - left) / 65));
    const levels = ticks(low, high, dy) ?? [];
    const times = ticks(from, to, dx) ?? [];
    const values = levels.map(String);
    const labels = times.map(String);
    const label = (px, py, color, content, flip) => <text x={px + (flip ? -6 : 6)} y={py}
      textAnchor={flip ? "end" : "start"} fill={color} fontWeight="bold" paintOrder="stroke"
      stroke="var(--id-color-surface)" strokeWidth={4}>{content}</text>;
    return <g>
      <text x={8} y={top - 22} fill={text} fontWeight="bold">{map ? (detail ? map.deviation : map.label) : detail
        ? "목표 대비 편차 · m" + unit + "　" + number(target, 5) + " " + unit + " 기준　" + number(from, 4) + "–" + number(to, 4) + " ms 확대"
        : step.channel + " · " + unit + "　주기 평균"}</text>
      <text x={right} y={top - 22} textAnchor="end">{map && width < 470 ? "ms" : map ? "계단 이후 · ms" : detail ? "계단 이후 · ms" :
        "허용대 ±" + number(band * 1000, 4) + " m" + unit + "　계단 이후 · ms"}</text>
      {times.map((t, i) => <g key={i}>
        <line x1={x(t)} x2={x(t)} y1={top} y2={bottom} stroke={t ? "var(--id-color-border-subtle)" : muted}
          strokeDasharray={t ? undefined : "4 4"} />
        <text x={x(t)} y={bottom + 17} textAnchor="middle">{labels[i]}</text>
      </g>)}
      {levels.map((v, i) => <g key={i}>
        <line x1={left} x2={right} y1={y(v)} y2={y(v)} stroke="var(--id-color-border-subtle)" />
        <text x={left - 7} y={y(v) + 4} textAnchor="end">{values[i]}</text>
      </g>)}
      <rect x={x(Math.max(0, from))} y={Y(target + band)} width={right - x(Math.max(0, from))}
        height={Y(target - band) - Y(target + band)} fill="var(--id-color-success)" opacity=".17" />
      <line x1={x(Math.max(0, from))} x2={right} y1={Y(target)} y2={Y(target)} stroke={muted} strokeDasharray="4 4" />
      {rows.map((r, i) => {
        const primary = r === latest;
        const color = primary ? blue : muted;
        const peak = x(r.peak_s * 1000);
        const at = r.settled_s * 1000;
        const sx = x(at);
        const settle = r.averages[Math.round(at / period)];
        const same = !primary && latest?.settled_s === r.settled_s;
        return <g key={r.caseId}>
          <path d={traces[i].map((p, j) => (j ? "L" : "M") + x(p.t) + "," + Y(p.v)).join("")}
            fill="none" stroke={color} strokeWidth={primary ? 2 : 1.6}
            strokeDasharray={primary ? undefined : "5 4"} opacity={primary ? 1 : .8} />
          {!detail && (!map || r.peak_s * 1000 <= to) && <>
            <circle cx={peak} cy={Y(r.peak)} r={4} stroke="var(--id-color-surface)" fill={color} />
            {(primary || rows.length === 1) && label(peak, Y(r.peak) + (below ? 18 : -9), color, r.peak.toFixed(4) + (map && unit === "1" ? "" : " " + unit), peak > right - 100)}
          </>}
          {(!map || detail && primary) && r.settled_s != null && at >= from && !same && <>
            <line x1={sx} x2={sx} y1={top} y2={bottom} stroke={color} strokeDasharray="3 4" />
            <circle cx={x(at + period / 2)} cy={Y(settle)} r={3.5} fill={color} />
            {label(sx, bottom - (primary ? 10 : 28), color, number(at, 4) + " ms", sx > right - 85 || !primary && sx > left + 85)}
          </>}
        </g>;
      })}
    </g>;
  }
  return <div ref={area} style={{ position: "relative", flex: 1, minHeight: 325, borderTop: border }}>
    {width > 120 && <svg role="img" aria-label={map ? map.label + " 및 목표 대비 편차" : "출력의 주기 평균과 목표 대비 편차"} width={width} height={height}
      style={{ position: "absolute", inset: 0 }} fill={muted}>{graph(false)}{graph(true)}</svg>}
  </div>;
}
