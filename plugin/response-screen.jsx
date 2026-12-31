import React, { useEffect, useMemo, useRef, useState } from "react";
import { acMessage, heldValue, matchesAcCircuit, siteName } from "./ac-sweep.js";
import { editorRequest } from "./compensator.jsx";
import { ResponseBode } from "./response-bode.jsx";
import { ResponseMap } from "./response-map.jsx";
import { Records, useRecords } from "./response-records.jsx";
import { useResponseSession } from "./response-session.jsx";
import { ResponseStep } from "./response-step.jsx";
import { conditionForm, measureSettings, otherPair, siteKey, tunable } from "./response.js";
import { coreCall, fileName, postSignal, sameFile, viewStore, watchCircuitRevision, WAVEFORM_SCREEN } from "./rules.js";

const views = { bode: "보드선도", step: "계단 응답", map: "PI 응답 지도" };

export default function ResponseScreen({ ui, invoke, storage, channel, openScreen, fileOpen }) {
  const file = fileOpen?.path;
  const adapter = useMemo(() => ({
    call: coreCall(invoke), storage, channel, openCircuit: () => openScreen("main", { file }),
    openScreen: file => openScreen(WAVEFORM_SCREEN, { beside: true, file }),
  }), [invoke, storage, channel, openScreen, file]);
  return file ? <Response key={file} {...{ ui, adapter, file }} request={fileOpen.request} />
    : <ui.ScreenLayout>회로에서 PI나 신호선을 우클릭해 AC 스윕을 고르세요.</ui.ScreenLayout>;
}

/** The view the circuit screen opened the tab for. Without that screen the tab starts at the Bode plot. */
function useView({ channel }, file, request) {
  const [view, setView] = useState("bode");
  useEffect(() => {
    const unsubscribe = channel?.subscribe(message => {
      if (message?.type === "responseView" && sameFile(message.file, file) && Object.hasOwn(views, message.view)) setView(message.view);
    });
    postSignal(channel, { type: "responseQuery", file });
    return unsubscribe;
  }, [channel, file, request]);
  // The circuit screen keeps the last view, for a tab that moves to another window.
  return [view, next => { setView(next); postSignal(channel, { type: "responseShown", file, view: next }); }];
}

function Response({ ui, adapter, file, request }) {
  const newest = useResponseSession(adapter, file);
  const records = useRecords(adapter, file, newest);
  const { session } = records;
  const { result } = session;
  const [view, setView] = useView(adapter, file, request);
  const [revision, setRevision] = useState({});
  const [chosen, setChosen] = useState(null);
  const [draft, setDraft] = useState(null);
  const conditions = draft?.sweepId === result?.sweepId ? draft?.values : null;
  const setConditions = values => { setProblem(null); setDraft(values && { sweepId: result?.sweepId, values }); };
  const [starting, setStarting] = useState(false);
  const [problem, setProblem] = useState(null);
  // These outlive a change of view.
  const gainStore = useMemo(() => viewStore(adapter.storage, "bodeGain", value => value === "abs" ? "abs" : "dB"), [adapter.storage]);
  const [gainDisplay, setGainDisplay] = useState(null);
  useEffect(() => {
    void gainStore.read().then(({ view }) => setGainDisplay(current => current ?? view));
  }, [gainStore]);
  function showGain(value) {
    setGainDisplay(value);
    void gainStore.save(value);
  }
  const [stepForm, setStepForm] = useState();
  const [ranges, setRanges] = useState({});
  const zoom = [ranges[view], next => setRanges(old => ({ ...old, [view]: next }))];
  const [cell, setCell] = useState(null);
  const [fill, setFill] = useState(null);
  const clicked = useRef(false);
  useEffect(() => watchCircuitRevision(adapter, file, (value, simulationRevision, editor) => {
    setRevision(known => known.value === value && known.simulationRevision === simulationRevision && known.editor === editor
      ? known : { value, simulationRevision, editor });
  }), [file, adapter]);
  const selection = result?.selection;
  const site = siteKey(selection);
  const choice = chosen && chosen.site === site ? chosen : null;
  const setChoice = pair => setChosen(pair && { ...pair, site });

  async function start(settings, snapshot) {
    setStarting(true);
    setProblem(null);
    try {
      if (newest.active) await newest.end();
      if (revision.editor) await editorRequest(adapter.channel, file, null, "measureResponse", { settings, ...snapshot && { snapshot } });
      else {
        const { document, revision: expectedRevision } = await adapter.call("inspect", { file, only: "document,revision" });
        await adapter.call("acSweepStart", { file, document, expectedRevision, settings, snapshot });
      }
      setConditions(null);
      await newest.refresh();
    } catch (error) {
      setProblem(error.code ? acMessage(error) : error.message);
    } finally { setStarting(false); }
  }
  /** Measures again at the same place and for the shown response. The open circuit screen starts it, so its unsaved edits count. */
  async function measure({ conditions: changed, load, target } = {}) {
    if (starting) return;
    const form = changed ?? conditionForm(session);
    const shown = !target && choice && { ...choice, loopGain: selection.responses.some(r => r.loopGain && r.output === choice.output && r.reference === choice.reference) };
    // A sweep from elsewhere left no form. Its numbers were not typed here, so they do not become one.
    await start(measureSettings(target ? { ...result, target } : result, form, { load, shown }), changed ?? session.snapshot ?? undefined);
  }
  /** The loop of a PI whose gains just went into the circuit. */
  async function measureLoop(blockId) {
    setView("bode");
    if (selection?.blockId === blockId && selection.responses.some(r => r.loopGain)) {
      setChosen(null);
      await measure();
    } else await start({ target: { blockId } }, {});
  }
  async function stop() {
    try { await newest.stop(); } catch (error) { setProblem(acMessage(error, "중지하지 못했습니다.")); }
  }

  /** The tab around one view: its own button at the head and what stands at the end of the first row. */
  const frame = (button, side, children) => <ui.ScreenLayout fillHeight details={fileName(file)} actions={<>
    <Records ui={ui} records={{ ...records, show: id => { setView("bode"); records.show(id); }, overlay: id => { setView("bode"); records.overlay(id); } }} />
    <ui.Button onClick={adapter.openCircuit}>회로</ui.Button>{button}</>}>
    <style>{styles}</style>
    <div className="litzsim-response">
      <div className="litzsim-response-row">
        <span role="group" aria-label="응답 보기" className="litzsim-response-segments">
          {Object.entries(views).map(([id, label]) => <ui.Button key={id} size="sm" variant="ghost" aria-pressed={id === view}
            // Each view brings its own layout, so the pressed button takes the focus over.
            ref={node => { if (id === view && clicked.current && node) { clicked.current = false; node.focus(); } }}
            onClick={() => { if (id !== view) { clicked.current = true; setView(id); } }}>{label}</ui.Button>)}
        </span>
        {side}
      </div>
      {children}
    </div>
  </ui.ScreenLayout>;
  const shared = { zoom, ui, adapter, file, request, revision, frame };
  if (view === "step") return <ResponseStep {...shared} sweep={newest.result} form={stepForm} setForm={setStepForm} />;
  if (view === "map") {
    const loop = tunable(result) && selection.selected.loopGain;
    return <ResponseMap {...shared} sweep={newest.result} choice={cell} setChoice={setCell} measure={measureLoop}
      predict={loop ? next => { setChosen(null); setFill(next); setView("bode"); } : null} />;
  }

  const stale = !!result?.done && matchesAcCircuit(result, revision.value, revision.simulationRevision) === false;
  const button = newest.active
    ? <ui.Button style={{ minWidth: 92 }} disabled={newest.stopping} onClick={stop}>{newest.stopping ? "중지하는 중" : "■ 중지"}</ui.Button>
    : <ui.Button style={{ minWidth: 92 }} disabled={!result || starting || result.state === "blocked" && !otherPair(result, choice)} onClick={() => measure()}>다시 측정</ui.Button>;
  return frame(button, selection && <span className="litzsim-response-end litzsim-response-site">
    <b>+∿ AC 주입</b> {siteName(selection.site)}
    {selection.heldCommand && <span style={{ color: "var(--id-color-warning)" }}>지령 고정 {siteName(selection.heldCommand)}
      {result.operatingPoint && " · " + heldValue(selection, result.operatingPoint)}</span>}
  </span>, <>
    {(!conditions && problem || session.error || result?.interrupted) && <div role="alert" style={{ color: "var(--id-color-danger)" }}>
      {problem ?? (session.error ? acMessage(session.error, "측정 결과를 읽지 못했습니다.") : typeof result.interrupted === "string" ? result.interrupted : "실행 연결이 끊겨 여기까지만 측정했습니다.")}</div>}
    {result ? <ResponseBode {...{ gainDisplay, showGain, zoom, ui, adapter, file, session, revision, choice, setChoice, measure, stale, conditions, setConditions, fill, setFill }} conditionsError={problem} />
      : session.ready && !session.error && <ui.EmptyState title="아직 측정한 응답이 없습니다" description="회로에서 PI나 신호선을 우클릭해 AC 스윕을 고르세요."
        action={<ui.Button variant="default" onClick={adapter.openCircuit}>회로 열기</ui.Button>} />}
  </>);
}

const styles = `
  .litzsim-response { flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden auto; position: relative; container-type: inline-size;
    font-size: var(--font-size-xs); line-height: 16px; color: var(--id-color-text-muted); font-variant-numeric: tabular-nums; }
  .litzsim-response p { display: flex; justify-content: space-between; margin: 0; }
  .litzsim-response b { font-weight: 650; }
  .litzsim-response-row { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; flex: none; }
  .litzsim-response-row button { min-height: 0; height: 26px; padding-block: 0; font-size: var(--font-size-xs); }
  .litzsim-response-end { margin-left: auto; display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .litzsim-response-segments { display: inline-flex; gap: 2px; padding: 2px; border-radius: var(--id-radius-md); background: var(--id-color-surface-muted); }
  .litzsim-response-segments button[aria-pressed=true] { background: var(--id-color-surface); color: var(--id-color-text); box-shadow: 0 0 0 1px var(--id-color-border-subtle); }
  .litzsim-response-pair { margin-top: 6px; }
  .litzsim-response-compensator { margin-top: 8px; padding: 6px 0; min-height: 41px; border-top: 1px solid var(--id-color-border); }
  .litzsim-response-compensator:has([data-value-guidance], details) { min-height: 63px; }
  .litzsim-response-compensator label { display: inline-flex; align-items: center; gap: 4px; }
  .litzsim-response-compensator > details { flex-basis: 100%; min-width: 0; }
  .litzsim-response-compensator summary { display: flex; cursor: pointer; }
  .litzsim-response-compensator summary::before { content: "▸"; margin-right: 4px; }
  .litzsim-response-compensator details[open] summary::before { content: "▾"; }
  .litzsim-response-compensator summary > span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .litzsim-response-input { display: inline-block; width: 104px; max-width: 100%; font-size: var(--font-size-md); }
  .litzsim-response-site { color: var(--id-color-accent-plum, var(--id-color-accent)); }
  .litzsim-response-line { flex: none; padding: 4px 0; }
  .litzsim-response-metrics { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr); gap: 8px; flex: none; min-height: 66px; padding: 7px 10px;
    background: var(--id-color-surface-muted); border-block: 1px solid var(--id-color-border); }
  .litzsim-response-metrics span { display: block; color: var(--id-color-text); font-size: 20px; line-height: 26px; font-weight: 650; white-space: nowrap; }
  .litzsim-response-metrics [data-metric] > span { overflow: hidden; text-overflow: ellipsis; }
  .litzsim-response-metrics [data-metric="이득 여유"] > span { white-space: normal; overflow-wrap: normal; }
  .litzsim-response-factor { display: inline-block; white-space: pre; }
  @container (max-width: 760px) {
    .litzsim-response-metrics small ~ .litzsim-response-factor { display: none; }
  }
  .litzsim-response-metrics span[data-tone=ahead] { color: var(--id-color-accent-blue); }
  .litzsim-response-metrics span[data-tone=warning] { color: var(--id-color-warning); }
  .litzsim-response-metrics span[data-tone=wait] { color: var(--id-color-text-muted); font-weight: 500; }
  .litzsim-response-metrics span[data-word] { font-size: 15px; }
  .litzsim-response-metrics small { font-size: 13px; font-weight: 400; color: var(--id-color-text-muted); }
  .litzsim-response-trust, .litzsim-response-hold { min-height: 35px; padding: 4px 0; border-bottom: 1px solid var(--id-color-border-subtle); }
  .litzsim-response-trust[data-bode] { flex-wrap: nowrap; }
  .litzsim-response-trust[data-bode] > .litzsim-response-end { flex: none; flex-wrap: nowrap; }
  .litzsim-response-trust[data-bode] > :not(.litzsim-response-end) { min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .litzsim-response-hold > span:first-child { color: var(--id-color-text); }
  .litzsim-response-steps { display: flex; flex-wrap: wrap; gap: 2px 14px; list-style: none; margin: 0; padding: 0; }
  .litzsim-response-trust[data-bode] > ol { display: grid; grid-auto-flow: column; grid-auto-columns: minmax(0, 1fr);
    width: min(540px, 100% - 132px); gap: 6px; }
  .litzsim-response-steps li { display: flex; align-items: center; gap: 5px; white-space: nowrap; }
  .litzsim-response-steps li::before { content: ""; width: 8px; height: 8px; border-radius: 50%; border: 1.5px solid var(--id-color-border-strong, var(--id-color-border)); }
  .litzsim-response-steps li:not([data-state=wait])::before { border-color: var(--id-color-accent); background: var(--id-color-accent); }
  .litzsim-response-steps li[data-state=now] { color: var(--id-color-text); font-weight: 600; }
  .litzsim-response-steps li[data-state=now]::before { animation: litzsim-response-pulse 1.1s ease-in-out infinite; }
  @keyframes litzsim-response-pulse { 50% { opacity: .35; } }
  @media (prefers-reduced-motion: reduce) { .litzsim-response-steps li::before { animation: none !important; } }
  .litzsim-response-plot { user-select: none; touch-action: none; cursor: grab; }
  .litzsim-response-plot[data-dragging] { cursor: grabbing; }
  .litzsim-response-chart { position: relative; flex: 1; min-height: 300px; }
  .litzsim-response-chart .litzsim-response-segments { position: absolute; top: 0; padding: 1px; cursor: default; }
  .litzsim-response-chart .litzsim-response-segments button { min-height: 0; height: 19px; width: 40px; padding: 0; font-size: var(--font-size-xs); }
  .litzsim-response-chart > svg { position: absolute; inset: 0; overflow: hidden; }
  .litzsim-response-card { position: absolute; left: calc(50% + 17px); top: 25%; transform: translate(-50%, max(-50%, -62px)); width: min(300px, calc(100% - 80px));
    padding: 8px 10px; color: var(--id-color-text); background: var(--id-color-surface); border: 1px solid var(--id-color-border); border-radius: var(--id-radius-md); }
  .litzsim-response-card[role=group] { padding: 12px; line-height: 19px; }
  .litzsim-response-muted { color: var(--id-color-text-muted); font-size: var(--font-size-xs); }
  .litzsim-response-tip { position: absolute; z-index: 5; width: max-content; max-width: 100%; box-sizing: border-box; padding: 7px 9px; pointer-events: none; color: var(--id-color-text);
    background: var(--id-color-surface); border: 1px solid var(--id-color-border); border-radius: var(--id-radius-md); box-shadow: var(--shadow-overlay); }
  .litzsim-response-fold { flex: none; max-height: 170px; overflow: auto; }
  .litzsim-response-points { width: 100%; border-spacing: 0; text-align: right; color: var(--id-color-text); }
  .litzsim-response-points th, .litzsim-response-points td { padding: 4px 8px; border-bottom: 1px solid var(--id-color-border-subtle); white-space: nowrap; }
  .litzsim-response-points th { position: sticky; top: 0; background: var(--id-color-surface); }
  .litzsim-response-points :is(th, td):last-child { text-align: left; }
  .litzsim-response-points tr[data-selected] { background: var(--id-color-surface-selected); }
  .litzsim-response-records { padding: 12px; font-size: var(--font-size-sm); font-variant-numeric: tabular-nums; }
  .litzsim-response-records h3 { margin: 0 0 8px; font-size: var(--font-size-md); }
  .litzsim-response-records .litzsim-response-points :is(th, td) { text-align: left; }
  .litzsim-response-records p { margin: 8px 0 0; }
  .litzsim-response-map { flex: 1; display: grid; grid-template-rows: auto minmax(330px, 1fr); }
  .litzsim-response-compare { display: flex; flex-direction: column; min-width: 0; }
  .litzsim-response-grid { display: grid; gap: 4px; padding: 6px; text-align: center; color: var(--id-color-text); background: var(--id-color-surface-muted); }
  .litzsim-response-cell { min-width: 0; min-height: 84px; padding: 4px; font: inherit; color: inherit; background: var(--id-color-surface);
    border: 1px solid var(--id-color-border); border-radius: var(--id-radius-md); }
  .litzsim-response-cell:disabled { background: transparent; border-style: dashed; color: var(--id-color-text-muted); }
  .litzsim-response-cell:enabled { cursor: pointer; }
  .litzsim-response-cell:is(:enabled:hover, :focus-visible, [aria-pressed=true]) { border-color: var(--id-color-accent-blue); }
  .litzsim-response-cell[aria-pressed=true] { box-shadow: inset 0 0 0 1px var(--id-color-accent-blue); }
  .litzsim-response-why { font-size: var(--font-size-sm); font-variant-numeric: tabular-nums; }
  .litzsim-response-why h3 { grid-column: 1/-1; margin: 0 0 4px; font-size: var(--font-size-md); }
  .litzsim-response-why { display: grid; gap: 8px; }
  .litzsim-response-why th { text-align: left; font-weight: 400; padding-right: 12px; }
  @container (min-width: 970px) { .litzsim-response-map { grid-template: auto / minmax(450px, 39%) minmax(0, 1fr); gap: 12px; } }
  @container (max-width: 560px) {
    .litzsim-response-metrics span { font-size: 17px; }
  }
`;
