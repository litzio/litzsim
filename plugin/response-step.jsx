import React, { useEffect, useRef, useState } from "react";
import { editorRequest, useCompensator } from "./compensator.jsx";
import { ResponseCompensator } from "./response-compensator.jsx";
import { conditionStyles } from "./response-conditions.jsx";
import { tunable } from "./response.js";
import { Guidance, ellipsis } from "./guidance.jsx";
import { Chevron, Choices, Metric, useInputFeedback } from "./response-parts.jsx";
import { Elapsed } from "./response-session.jsx";
import { responseRange, ViewButtons } from "./response-zoom.jsx";
import { StepCharts } from "./response-step-chart.jsx";
import { failureText } from "./rules.js";
import { RunButton, readableRun, useRunDisplay, useRunList } from "./run-progress.jsx";
import { lateText, RUN_POLL_MS, RUN_REVEAL_MS } from "./run-progress.js";
import { initialStep, restoreStep, stepLoadNotice, stepMessage, stepProblem, stepRanges, stepSelection, stepSettings, stepStale } from "./step-response.js";

const warning = "var(--id-color-warning)";
const danger = "var(--id-color-danger)";
const number = (v, decimals = 2) => Number.isFinite(v) ? String(Number(v.toFixed(decimals))) : "—";
const name = (r, step) => step.rows.length === 1 ? "현재 회로" : r.caseId === "after" ? "조정 후" : "조정 전";
const stateNames = { completed: "완료", failed: "실행 실패", canceled: "중지됨", notRun: "미실행", running: "실행 중" };

function useStepRun(adapter, file) {
  const [session, setSession] = useState();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState();
  const owner = useRef();
  useEffect(() => {
    let timer, generation = 0;
    async function read(commandError) {
      const n = ++generation;
      clearTimeout(timer);
      try {
        const result = await adapter.call("readStep", { file }, () => n === generation);
        if (n !== generation) return;
        setSession({ ...result, at: Date.now() });
        setError(result.interrupted ? Error(result.interrupted) : commandError);
        if (result.step && !result.step.done) timer = setTimeout(read, RUN_POLL_MS);
      } catch (e) {
        if (n !== generation) return;
        setSession({ step: null });
        setError(e);
      }
    }
    owner.current = async (operation, input) => {
      const n = ++generation;
      clearTimeout(timer);
      setPending(true);
      setError(null);
      let commandError;
      try {
        await adapter.call(operation, { file, ...input });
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

/** What the core can step in the circuit as it is now: loops, stimuli, outputs and defaults. */
function useStepCatalog(adapter, file, revision, request) {
  const [catalog, setCatalog] = useState();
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
  return catalog?.source === revision ? catalog : null;
}

/** The output after a step of the command or the load. It needs no AC sweep and no PI. */
export function ResponseStep({ zoom, ui, adapter, file, request, revision, sweep, form, setForm, frame }) {
  const run = useStepRun(adapter, file);
  const current = useStepCatalog(adapter, file, revision, request);
  const [conditions, setConditions] = useState(null);
  const { session } = run;
  const step = session?.step;
  const completed = step?.rows.filter(r => r.status === "completed" && r.averages?.length) ?? [];
  const range = responseRange(zoom, stepRanges(step, completed));
  useEffect(() => {
    if (!current?.defaults || !session) return;
    setForm(old => restoreStep(current, old ?? session.snapshot?.form));
  }, [current, !!session]);

  const loop = current?.loops?.find(l => l.sum === form?.sum);
  const tuning = useCompensator(adapter, file, revision, loop && tunable(sweep) ? sweep.sweepId : null, loop, sweep?.done);
  const settings = form && stepSettings(form);
  const draft = !!tuning.draft.goal || Object.keys(tuning.draft.values).length > 0;
  const compare = draft && !tuning.applied;
  const edit = compare ? tuning.preview : { ops: [] };
  const stale = step && (!form || !tuning.active || tuning.version == null || stepStale(session, revision.value, form, edit));
  const running = step && !step.done;
  const progress = running && step.rows.reduce((sum, r) => sum + (r.status === "completed" ? 1 :
    r.stopTime ? r.simulatedTime / r.stopTime : 0), 0) / step.rows.length;
  const display = useRunDisplay(step && { runId: session.id, state: step.state, progress,
    timing: { revealAt: session.startedAt + RUN_REVEAL_MS, at: session.at } }, run.pending);
  const problem = !running && current?.defaults && form && (stepProblem(current, form) ||
    (compare && !tuning.preview?.ops?.length && "비교할 보상기 값을 확인하거나 원래대로 되돌리세요."));
  const disabled = run.pending || !session || (running ? !display.visible || display.stopping :
    !!problem || !loop || !settings || !tuning.active || tuning.version == null);
  function execute() {
    setConditions(null);
    if (running) return run.command("stepResponseStop", { id: session.id });
    run.command("stepResponseStart", { settings, expectedRevision: revision.value, version: tuning.version,
      snapshot: { form }, comparison: compare ? { sweepId: tuning.measurement, token: tuning.preview.token } : null });
  }
  const error = current?.error ?? run.error;
  const notices = [
    stepLoadNotice(current, loop),
    loop?.heldReference != null && form.kind === "resistance" && `부하 시험에서는 ${loop.reference} 지령을 처음부터 ${loop.heldReference}로 유지합니다.`,
    ...(loop?.stimuli.length ? [] : current?.excluded ?? []).map(e => [e.targetId, stepMessage(e)].filter(Boolean).join(" · ")),
  ].filter(Boolean);
  const { preview } = tuning;
  const stimulus = loop?.stimuli.find(s => s.kind === form.kind && s.id === form.id);
  const change = patch => setForm({ ...form, ...patch });
  const feedback = useInputFeedback();
  const summary = loop && `${form.id} ${form.before ?? stimulus?.before} → ${form.after} · 관찰 ${form.duration} ms`;
  const button = compare ? "비교 실행" : "실행";

  return frame(<RunButton ui={ui} disabled={disabled} onClick={execute} title={problem || undefined}
    display={running ? display : { ...display, button }} />,
  current?.loops?.length > 1 && form && <label className="litzsim-response-end">루프 <span style={{ width: 130 }}><ui.Select compact hideLabel label="루프"
    value={form.sum ?? ""} options={current.loops.map(l => ({ value: l.sum, label: l.sum }))} placeholder="선택…"
    onValueChange={sum => setForm(initialStep(current, sum))} /></span></label>,
  <>
    {error && <div role="alert" style={{ color: danger }}>{stepMessage(error, true)}</div>}
    {loop && <div className="litzsim-response-row" style={{ marginTop: 8 }}>
      <Choices ui={ui} label="계단 종류" value={form.kind} choose={kind => change(stepSelection(loop, loop.stimuli.find(s => s.kind === kind)))}
        options={[["reference", "지령"], ["resistance", "부하"]].map(([value, label]) => ({ value, label, disabled: !loop.stimuli.some(s => s.kind === value) }))} />
      <span style={{ width: 150 }}><ui.Select compact hideLabel label="볼 출력" value={form.channel ?? ""} placeholder="선택…"
        options={loop.outputs.map(o => ({ value: o.channel, label: o.channel + " · " + o.unit }))} onValueChange={channel => change({ channel })} /></span>
      <span className="litzsim-response-end">
        <ui.Button size="sm" variant="ghost" aria-haspopup="dialog" aria-expanded={!!conditions}
          onClick={event => setConditions(conditions ? null : event.currentTarget)}>
          <span style={{ ...ellipsis, width: "min(222px, 65cqw)" }} title={summary}>{summary}</span> <Chevron open /></ui.Button>
      </span>
    </div>}
    <ui.Popover label="계단 조건" anchor={conditions} open={!!conditions && !!loop} align="end" onOpenChange={open => { if (!open) setConditions(null); }}>
      {conditions && loop && <Conditions {...{ ui, form, change, loop, stimulus, feedback, problem, disabled, execute, button }} />}
    </ui.Popover>
    {loop && (loop.compensators.length > 0 || draft) && <ResponseCompensator {...{ ui, adapter, file, revision, tuning, feedback }} />}
    <StepMetrics {...{ ui, range, step, form, stimulus }} />
    <div className="litzsim-response-row litzsim-response-trust" role="status">
      {running ? <ol className="litzsim-response-steps">{step.rows.map(r => <li key={r.caseId} data-state={{ completed: "done", running: "now" }[r.status] ?? "wait"}>
        {name(r, step)}{r.status === "running" && ` · ${r.stage === "warmup" ? "기동" : "관찰"} ${number(1000 * r.simulatedTime, 1)} / ${number(1000 * r.stopTime, 1)} ms`}</li>)}</ol>
        : step ? <span>{stateNames[step.state] ?? display.announcement} · {step.channel} 주기 평균</span>
        : problem ? null : <span>{loop ? "아직 실행하지 않음" : current || error ? "" : "회로 확인 중"}</span>}
      {display.late && <span>{lateText}</span>}
      {stale && <b style={{ color: warning }}>이전 결과</b>}
      {problem && !feedback.typing && <b style={{ ...ellipsis, color: warning }} title={problem}>{problem}</b>}
      {preview?.summary && <span className="litzsim-response-end">예상 교차 {number(preview.summary.gainCrossover_Hz)} Hz · 위상 여유 {number(preview.summary.phaseMargin_deg)}° · 이득 여유 {number(preview.summary.gainMargin_dB)} dB{preview.summary.gainMarginForDecrease && " · 이득을 낮출 때"}</span>}
      {running && <span className="litzsim-response-end"><Elapsed result={session} active /></span>}
    </div>
    {notices.map(text => <div key={text} className="litzsim-response-line">{text}</div>)}
    {step && <Results key={session.id} {...{ range, completed, step, adapter, file, request, ui }} />}
  </>);
}

function Conditions({ ui, form, change, loop, stimulus, feedback, problem, disabled, execute, button }) {
  const field = (key, label) => <span style={{ width: 84 }}><ui.Input compact aria-label={label} value={form[key]}
    onChange={e => change({ [key]: e.target.value })} /></span>;
  return <div className="litzsim-response-conditions" {...feedback.events} onKeyDown={e => { if (e.key === "Enter" && !e.nativeEvent.isComposing && e.target.matches("input") && !disabled) execute(); }}>
    <style>{conditionStyles}</style>
    <h3>계단 조건</h3>
    <span>계단 대상</span><span><ui.Select compact hideLabel label="계단 대상" value={form.id ?? ""} placeholder="선택…"
      options={loop.stimuli.filter(s => s.kind === form.kind).map(s => ({ value: s.id, label: s.id }))}
      onValueChange={id => change(stepSelection(loop, loop.stimuli.find(s => s.id === id && s.kind === form.kind)))} /></span>
    <span>값</span><span>{form.before != null ? field("before", "변경 전 값") : stimulus?.before} → {field("after", "변경 후 값")}{form.kind === "resistance" && "Ω"}</span>
    <span>시작 (ms)</span><span>{field("start", "시작")}</span>
    <span>관찰 (ms)</span><span>{field("duration", "관찰")}</span>
    <span>허용대 (±%)</span><span>{field("percent", "허용대")}</span>
    <Guidance error={!feedback.typing && problem} />
    <span style={{ gridColumn: "1/-1", textAlign: "end" }}><ui.Button size="sm" variant="default" disabled={disabled} onClick={execute}>이 조건으로 {button}</ui.Button></span>
  </div>;
}

/** The core's own numbers, the earlier circuit before the tried one. */
function StepMetrics({ ui, range, step, form, stimulus }) {
  if (!step && !form) return null;
  const { unit = "", kind = form?.kind } = step ? { unit: step.unit, kind: step.stimulus.kind } : {};
  const rows = step?.rows ?? [];
  function pair(key, text) {
    const [before, after] = rows.length === 2 ? rows : [null, rows[0]];
    const value = r => r?.status !== "completed" ? "—" : text(r[key]);
    return { before: before && value(before), value: value(after) };
  }
  const milli = v => number(v * 1000) + " m" + unit;
  const time = v => v == null ? "미정착" : number(v * 1000) + " ms";
  const swings = [["over", "오버슈트"], ["under", "언더슈트"]];
  if (kind === "resistance") swings.reverse();
  const [main, other] = swings;
  const applied = step?.stimulus ?? (form && { before: form.before ?? stimulus?.before, after: form.after });
  const stepUnit = kind === "resistance" ? " Ω" : "";
  const line = [[other[1], pair(other[0], milli)], ["피크", pair("peak", v => v.toFixed(4) + " " + unit)], ["피크 시각", pair("peak_s", time)]];
  return <>
    <div className="litzsim-response-metrics">
      <Metric name={main[1]} {...pair(main[0], milli)} />
      <Metric name="정착 시간" note={step ? "±" + number(step.band * 1000, 4) + " m" + unit : undefined} {...pair("settled_s", time)} />
      <Metric name={kind === "resistance" ? "부하" : "지령"} value={applied.before + " → " + applied.after + stepUnit} word />
    </div>
    {rows.some(r => r.status === "completed") && <div className="litzsim-response-row litzsim-response-line">
      {line.map(([label, { before, value }]) => <span key={label}>{label} {before && before + " → "}<b>{value}</b></span>)}
      {range && <ViewButtons {...{ ui, range }} />}</div>}
  </>;
}

function Results({ range, completed, step, ui, adapter, file, request }) {
  // Results is already keyed by session.id. Reopening the tab only refreshes the list.
  const { runs, showWave, error } = useRunList(adapter, file, step.done, request);
  const { rows, unit } = step;
  const messages = new Set(rows.flatMap(r => r.warnings.map(w => w.message)));
  return <>
    {error && <span role="alert">{failureText(error)}</span>}
    {rows.map(r => r.error && <strong key={r.caseId} style={{ color: danger }}>{name(r, step)} · {r.error.targetId} {stepMessage(r.error)}</strong>)}
    {[...messages].map(message => <div key={message} className="litzsim-response-line" style={{ color: warning }}>
      △ {rows.length > 1 && rows.filter(r => r.warnings.some(w => w.message === message)).map(r => name(r, step)).join(" · ") + " · "}{message}
    </div>)}
    {completed.length > 0 && <StepCharts range={range} step={step} rows={completed} />}
    {step.done && <div className="litzsim-response-row">
      {rows.length === 2 && <span>┄ 조정 전　━ 조정 후</span>}
      <span>시작 {number(step.start_s * 1000, 5)} ms · 주기 {number(step.period_s * 1e6, 4)} µs</span>
      <span className="litzsim-response-end">
        {rows.map(r => r.runId && <span key={r.caseId}>
          {r.rawRange && "마지막 주기 " + r.rawRange.map(v => number(v, 4)).join("–") + " " + unit}
          <ui.Button variant="ghost" size="sm" disabled={!readableRun(runs?.get(r.runId))} onClick={() => showWave(r.runId)}>
            {name(r, step)} {runs && !readableRun(runs.get(r.runId)) ? "원본 없음" : "파형"}</ui.Button>
        </span>)}
      </span>
    </div>}
  </>;
}
