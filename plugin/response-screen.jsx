import React, { useEffect, useMemo, useState } from "react";
import { acMessage, heldValue, matchesAcCircuit, siteName } from "./ac-sweep.js";
import { editorRequest } from "./compensator.jsx";
import { ResponseBode } from "./response-bode.jsx";
import { useResponseSession } from "./response-session.jsx";
import { conditionForm, measureSettings } from "./response.js";
import { coreCall, fileName, watchCircuitRevision } from "./rules.js";

const views = { bode: "보드선도", step: "계단 응답", map: "PI 응답 지도" };

export default function ResponseScreen({ ui, invoke, channel, openScreen, fileOpen }) {
  const file = fileOpen?.path;
  const adapter = useMemo(() => ({
    call: coreCall(invoke), channel, openCircuit: () => openScreen("main", { file }),
  }), [invoke, channel, openScreen, file]);
  return file ? <Response key={file} {...{ ui, adapter, file }} />
    : <ui.ScreenLayout>회로에서 PI나 신호선을 우클릭해 AC 스윕을 고르세요.</ui.ScreenLayout>;
}

function Response({ ui, adapter, file }) {
  const session = useResponseSession(adapter, file);
  const { result, active } = session;
  const [revision, setRevision] = useState({});
  const [choice, setChoice] = useState(null);
  const [conditions, setConditions] = useState(null);
  const [starting, setStarting] = useState(false);
  const [problem, setProblem] = useState(null);
  useEffect(() => watchCircuitRevision(adapter, file, (value, simulationRevision, editor) => {
    setRevision(known => known.value === value && known.simulationRevision === simulationRevision && known.editor === editor
      ? known : { value, simulationRevision, editor });
  }), [file, adapter]);

  /** Measures again at the same place. The open circuit screen starts it, so its unsaved edits count. */
  async function measure({ conditions: changed, load, target } = {}) {
    if (starting || active) return;
    const form = changed ?? conditionForm(session);
    const settings = measureSettings(target ? { ...result, target } : result, form, load);
    // A sweep from elsewhere left no form. Its numbers were not typed here, so they do not become one.
    const snapshot = changed ?? session.snapshot ?? undefined;
    setStarting(true);
    setProblem(null);
    try {
      if (revision.editor) await editorRequest(adapter.channel, file, null, "measureResponse", { settings, ...snapshot && { snapshot } });
      else {
        const { document, revision: expectedRevision } = await adapter.call("inspect", { file, only: "document,revision" });
        await adapter.call("acSweepStart", { file, document, expectedRevision, settings, snapshot });
      }
      setConditions(null);
      await session.refresh();
    } catch (error) {
      setProblem(error.code ? acMessage(error) : error.message);
    } finally { setStarting(false); }
  }
  async function stop() {
    try { await session.stop(); } catch (error) { setProblem(acMessage(error, "중지하지 못했습니다.")); }
  }

  const stale = !!result?.done && matchesAcCircuit(result, revision.value, revision.simulationRevision) === false;
  const selection = result?.selection;
  const button = active
    ? <ui.Button style={{ minWidth: 92 }} disabled={session.stopping} onClick={stop}>{session.stopping ? "중지하는 중" : "■ 중지"}</ui.Button>
    : <ui.Button style={{ minWidth: 92 }} disabled={!result || starting || result.state === "blocked"} onClick={() => measure()}>다시 재기</ui.Button>;
  return <ui.ScreenLayout fillHeight details={fileName(file)} actions={<>
    <ui.Button onClick={adapter.openCircuit}>회로</ui.Button>{button}</>}>
    <style>{styles}</style>
    <div className="litzsim-response">
      <div className="litzsim-response-row">
        <span role="group" aria-label="응답 보기" className="litzsim-response-segments">
          {Object.entries(views).map(([id, label]) => <ui.Button key={id} size="sm" variant="ghost" aria-pressed={id === "bode"} disabled={id !== "bode"}>{label}</ui.Button>)}
        </span>
        {selection && <span className="litzsim-response-end" style={{ color: "var(--id-color-accent-plum, var(--id-color-accent))" }}>
          <b>+∿ 교란</b> {siteName(selection.site)}
          {selection.heldCommand && <span style={{ color: "var(--id-color-warning)" }}>지령 고정 {siteName(selection.heldCommand)}
            {result.operatingPoint && " · " + heldValue(selection, result.operatingPoint)}</span>}
        </span>}
      </div>
      {(problem || session.error || result?.interrupted) && <div role="alert" style={{ color: "var(--id-color-danger)" }}>
        {problem ?? (session.error ? acMessage(session.error, "측정 결과를 읽지 못했습니다.") : typeof result.interrupted === "string" ? result.interrupted : "실행 연결이 끊겨 여기까지만 측정했습니다.")}</div>}
      {result ? <ResponseBode {...{ ui, adapter, file, session, revision, choice, setChoice, measure, stale, conditions, setConditions }} conditionsError={problem} />
        : session.ready && !session.error && <ui.EmptyState title="아직 측정한 응답이 없습니다" description="회로에서 PI나 신호선을 우클릭해 AC 스윕을 고르세요."
          action={<ui.Button variant="default" onClick={adapter.openCircuit}>회로 열기</ui.Button>} />}
    </div>
  </ui.ScreenLayout>;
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
  .litzsim-response-compensator { margin-top: 8px; padding: 6px 0; min-height: 39px; border-top: 1px solid var(--id-color-border); }
  .litzsim-response-compensator label { display: inline-flex; align-items: center; gap: 4px; }
  .litzsim-response-compensator summary { cursor: pointer; }
  .litzsim-response-input { display: inline-block; width: 74px; }
  .litzsim-response-metrics { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; flex: none; min-height: 66px; padding: 7px 10px;
    background: var(--id-color-surface-muted); border-block: 1px solid var(--id-color-border); }
  .litzsim-response-metrics span { display: block; color: var(--id-color-text); font-size: 20px; line-height: 26px; font-weight: 650; white-space: nowrap; }
  .litzsim-response-metrics span[data-tone=ahead] { color: var(--id-color-accent-blue); }
  .litzsim-response-metrics span[data-tone=warning] { color: var(--id-color-warning); }
  .litzsim-response-metrics span[data-tone=wait] { color: var(--id-color-text-muted); font-weight: 500; }
  .litzsim-response-metrics span[data-word] { font-size: 15px; }
  .litzsim-response-metrics small { font-size: 13px; font-weight: 400; color: var(--id-color-text-muted); }
  .litzsim-response-trust, .litzsim-response-hold { min-height: 34px; padding: 4px 0; border-bottom: 1px solid var(--id-color-border-subtle); }
  .litzsim-response-hold > span:first-child { color: var(--id-color-text); }
  .litzsim-response-steps { display: flex; flex-wrap: wrap; gap: 2px 14px; list-style: none; margin: 0; padding: 0; }
  .litzsim-response-steps li { display: flex; align-items: center; gap: 5px; white-space: nowrap; }
  .litzsim-response-steps li::before { content: ""; width: 8px; height: 8px; border-radius: 50%; border: 1.5px solid var(--id-color-border-strong, var(--id-color-border)); }
  .litzsim-response-steps li:not([data-state=wait])::before { border-color: var(--id-color-accent); background: var(--id-color-accent); }
  .litzsim-response-steps li[data-state=now] { color: var(--id-color-text); font-weight: 600; }
  .litzsim-response-steps li[data-state=now]::before { animation: litzsim-response-pulse 1.1s ease-in-out infinite; }
  @keyframes litzsim-response-pulse { 50% { opacity: .35; } }
  @media (prefers-reduced-motion: reduce) { .litzsim-response-steps li::before { animation: none !important; } }
  .litzsim-response-chart { position: relative; flex: 1; min-height: 300px; }
  .litzsim-response-chart > svg { position: absolute; inset: 0; overflow: hidden; }
  .litzsim-response-card { position: absolute; left: calc(50% + 17px); top: 25%; transform: translate(-50%, max(-50%, -62px)); width: min(300px, calc(100% - 80px));
    padding: 8px 10px; color: var(--id-color-text); background: var(--id-color-surface); border: 1px solid var(--id-color-border); border-radius: var(--id-radius-md); }
  .litzsim-response-card[role=group] { padding: 12px; line-height: 19px; }
  .litzsim-response-muted { color: var(--id-color-text-muted); font-size: var(--font-size-xs); }
  .litzsim-response-tip { position: absolute; z-index: 5; width: 164px; padding: 7px 9px; pointer-events: none; color: var(--id-color-text);
    background: var(--id-color-surface); border: 1px solid var(--id-color-border); border-radius: var(--id-radius-md); box-shadow: var(--shadow-overlay); }
  .litzsim-response-fold { flex: none; max-height: 170px; overflow: auto; }
  .litzsim-response-points { width: 100%; border-spacing: 0; text-align: right; color: var(--id-color-text); }
  .litzsim-response-points th, .litzsim-response-points td { padding: 4px 8px; border-bottom: 1px solid var(--id-color-border-subtle); white-space: nowrap; }
  .litzsim-response-points th { position: sticky; top: 0; background: var(--id-color-surface); }
  .litzsim-response-points :is(th, td):last-child { text-align: left; }
  .litzsim-response-points tr[data-selected] { background: var(--id-color-surface-selected); }
  .litzsim-response-conditions, .litzsim-response-why { font-size: var(--font-size-sm); font-variant-numeric: tabular-nums; }
  .litzsim-response-conditions { display: grid; grid-template-columns: auto 1fr; align-items: center; gap: 6px 12px; }
  .litzsim-response-conditions > span:nth-of-type(even) { display: flex; align-items: center; gap: 6px; }
  .litzsim-response-conditions h3, .litzsim-response-why h3 { grid-column: 1/-1; margin: 0 0 4px; font-size: var(--font-size-md); }
  .litzsim-response-why { display: grid; gap: 8px; }
  .litzsim-response-why th { text-align: left; font-weight: 400; padding-right: 12px; }
  @container (max-width: 560px) { .litzsim-response-metrics span { font-size: 17px; } }
`;
