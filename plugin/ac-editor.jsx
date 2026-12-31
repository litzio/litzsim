import React, { useEffect, useRef, useState } from "react";
import { acMessage, drawingChannels, drawingTarget, matchesAcCircuit, siteName } from "./ac-sweep.js";
import { comparable, hertz, margin, marginText, stageName } from "./response.js";
import { useResponseSession } from "./response-session.jsx";
import { observeRun } from "./run-progress.js";
import { postSignal, sameFile } from "./rules.js";
import { ownEntry } from "./subcircuits.js";
import { mapReason } from "./tuning-map.js";

const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };

/** The circuit screen's part in an AC sweep: it starts one, shows that it runs, and marks its signals. */
export function useAcEditor(adapter, file, sheet, start) {
  const session = useResponseSession(adapter, file, true);
  const { result, active, stopping } = session;
  const [context, setContext] = useState({});
  const [display, setDisplay] = useState({});
  const run = useRef(null);
  if (!active) run.current = null;
  else if (run.current?.source !== session) {
    // Every reply renews the time the run button compares with, or it would call the sweep late.
    const previous = run.current?.runId === result.sweepId ? run.current : null;
    run.current = { ...observeRun(previous, { runId: result.sweepId, startedAt: result.startedAt, state: stopping ? "stopping" : "running" },
      session.at), source: session };
  }
  const latest = useRef();
  const view = useRef({});
  const tell = () => postSignal(adapter.channel, { type: "responseView", file, view: view.current.view });
  /** Opens the response tab at one of its views: bode, step or map. */
  function open(name) {
    view.current = { file, view: name };
    adapter.openResponse(file);
    // A tab that was open hears this. A new one asks when it is ready.
    tell();
  }
  latest.current = message => {
    if (sameFile(message.file, file) && sameFile(view.current.file, file)) {
      if (message.type === "responseQuery") tell();
      if (message.type === "responseShown") view.current.view = message.view;
    }
    if (message.type !== "acDisplay" || !sameFile(message.file, file) || message.sweepId !== result?.sweepId) return;
    setDisplay(message.selected ? message : {});
  };
  useEffect(() => adapter.channel?.subscribe(message => { if (message) latest.current(message); }), [adapter.channel]);
  useEffect(() => {
    setDisplay({});
    if (result?.sweepId) postSignal(adapter.channel, { type: "acQuery", file, sweepId: result.sweepId });
  }, [adapter.channel, file, result?.sweepId]);

  function menuTarget(data) {
    const target = drawingTarget(sheet, data);
    setContext({ target, sheet });
    if (!target) return;
    const finish = state => setContext(prev => prev.target === target ? { ...prev, ...state } : prev);
    adapter.call("acTarget", { document: sheet.rootDocument, target }).then(
      () => finish({ ready: true }), error => finish({ reason: acMessage(error) }));
  }
  const reason = active ? "AC 스윕을 먼저 중지하세요." : context.reason ?? (!context.ready && "위치 확인 중");
  const actions = context.target && context.sheet === sheet ? [{
    id: "ac-sweep", group: "ac", label: "AC 스윕" + (reason ? " · " + reason : ""),
    disabled: !!reason, run: () => start({ target: context.target }),
  }] : [];

  const shown = display.sweepId && result?.selection && sheet
    && matchesAcCircuit(result, sheet.revision, sheet.layout.simulationRevision) ? { ...result.selection, selected: display.selected } : null;
  const send = payload => postSignal(adapter.channel, { file, sweepId: result.sweepId, ...payload });
  /** A click while the response tab waits for a signal answers it instead of selecting a part. */
  function hit(event) {
    if (!shown || !display.role || event.target.closest("[data-ac-marker]")) return false;
    send({ type: "acPicked", role: display.role, options: drawingChannels(sheet, shown, event.target.dataset) });
    event.stopPropagation();
    return true;
  }
  return { result, active, actions, menuTarget, hit, open, stop: session.stop,
    progress: run.current, refresh: session.refresh,
    hint: active ? stageName(result) : null,
    picking: shown && display.role ? `도면에서 ${{ output: "분자", reference: "분모" }[display.role]} 신호를 누르세요.` : null,
    markers: shown && { trail: sheet.trail, selection: shown, targetPin: result.target?.injectAt ?? result.target?.pin,
      pick: display.enabled ? role => send({ type: "acPick", role }) : null } };
}

/** The item that starts the response map of a PI. It names why a PI cannot have one. */
export function useMapMenu(adapter, file, sheet, commit, currentSheet, open) {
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
      open();
    }),
  }] : [];
  return { check, actions };
}

// Injection blocks and PIs of the whole circuit, by the path the core uses.
function loopBlocks(document) {
  const found = [];
  function visit({ parts }, prefix, depth) {
    for (const [id, part] of Object.entries(parts)) {
      if (part.type === "pi" || part.type === "acInjection") found.push({ id: prefix + id, injection: part.type === "acInjection" });
      const definition = part.type === "subcircuit" && ownEntry(document.subcircuits, part.definition);
      if (definition && depth < 8) visit(definition, prefix + id + "/", depth + 1);
    }
  }
  visit(document, "", 0);
  return found;
}

/** One card per loop. Its button measures at once; other places start from the drawing. */
export function AcLoops({ ui, adapter, sheet, ac, disabled, start, open }) {
  const { rootDocument: document } = sheet;
  const [loops, setLoops] = useState({});
  useEffect(() => {
    let live = true;
    const targets = loopBlocks(document).map(({ id, injection }) => ({ id, target: injection ? { pin: id + ".out" } : { blockId: id } }));
    Promise.all(targets.map(loop => adapter.call("acTarget", { document, target: loop.target }).then(
      reply => ({ ...loop, site: siteName(reply.selection.site) }), error => ({ ...loop, problem: acMessage(error) }))))
      .then(list => { if (live) setLoops({ document, list }); });
    return () => { live = false; };
  }, [adapter, document]);
  const { result } = ac;
  const recent = result && loopText(result);
  const list = loops.document === document ? loops.list : loops.list ?? [];
  const known = list.some(loop => loop.id === result?.selection?.blockId);
  const last = <ui.Button size="sm" variant="ghost" onClick={open}>{ac.active ? "측정 중" : "최근"} {recent}</ui.Button>;
  return <>
    <h3 style={{ margin: 0 }}>AC 스윕</h3>
    {list.map(({ id, target, site, problem }) => <div key={id} role="group" aria-label={id} style={{ display: "grid",
      gridTemplateColumns: "minmax(0, 1fr) auto", gap: "var(--space-1) var(--space-2)", alignItems: "center", padding: "var(--space-2)",
      border: "var(--border-width) solid var(--id-color-border)", borderRadius: "var(--id-radius-md)" }}>
      <div style={{ overflowWrap: "anywhere" }}><b>{id}</b><div style={muted}>{problem ?? site}</div></div>
      <ui.Button size="sm" variant="default" disabled={disabled || ac.active || !!problem || loops.document !== document}
        onClick={() => start({ target })}>측정</ui.Button>
      {result?.selection?.blockId === id && <div style={{ gridColumn: "1/-1" }}>{last}</div>}
    </div>)}
    {result && !known && <div>{last}</div>}
    <span style={muted}>다른 위치는 도면에서 우클릭</span>
  </>;
}

function loopText(result) {
  if (!result.done) return "";
  if (!result.rows.length) return "멈춤";
  if (!comparable(result, result)?.selection.selected.loopGain) return "응답";
  const m = margin(result, "phase");
  return [Number.isFinite(m.frequency) && hertz(m.frequency), marginText(m, "°")].filter(Boolean).join(" · ");
}
