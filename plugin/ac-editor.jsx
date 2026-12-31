import { ellipsis } from "./guidance.jsx";
import React, { useEffect, useRef, useState } from "react";
import { acMessage, drawingChannels, drawingTarget, matchesAcCircuit, siteName } from "./ac-sweep.js";
import { Conditions } from "./response-conditions.jsx";
import { Chevron } from "./response-parts.jsx";
import { circuitConditions, conditionKey, conditionLabel, conditionForm, comparable, hertz, margin, marginText, stageName } from "./response.js";
import { useResponseSession } from "./response-session.jsx";
import { observeRun } from "./run-progress.js";
import { postSignal, sameFile } from "./rules.js";
import { ownEntry } from "./subcircuits.js";
import { mapReason } from "./tuning-map.js";

const muted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" };

/** The circuit screen's part in an AC sweep: it starts one, shows that it runs, and marks its signals. */
export function useAcEditor(adapter, file, sheet, start, showList) {
  const session = useResponseSession(adapter, file, true);
  const { result, active, stopping } = session;
  const [context, setContext] = useState({});
  const [display, setDisplay] = useState({});
  const forms = useRef(new Map());
  const [preview, setPreview] = useState(null);
  const [requested, setRequested] = useState(null);
  const [locate, setLocate] = useState(null);
  const [menu, setMenu] = useState(false);
  const read = (target, snapshot) => circuitConditions(file, target, forms.current, snapshot);
  function remember(target, snapshot) {
    if (target && snapshot) forms.current.set(conditionKey(file, target), snapshot);
  }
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
    if (!sameFile(message.file, file) || message.sweepId !== result?.sweepId) return;
    if (message.type === "acLocate") { setPreview(null); setLocate(message); }
    if (message.type !== "acDisplay") return;
    setDisplay(message.selected ? message : {});
  };
  useEffect(() => adapter.channel?.subscribe(message => { if (message) latest.current(message); }), [adapter.channel]);
  useEffect(() => {
    remember(result?.target, session.snapshot);
    setDisplay({});
    if (result?.sweepId) postSignal(adapter.channel, { type: "acQuery", file, sweepId: result.sweepId });
  }, [adapter.channel, file, result?.sweepId]);

  function menuTarget(data) {
    const target = drawingTarget(sheet, data);
    setContext({ target, sheet, file });
    setMenu(!!target);
    if (!target) return;
    const finish = state => setContext(prev => prev.target === target ? { ...prev, ...state } : prev);
    adapter.call("acTarget", { document: sheet.rootDocument, target }).then(
      ({ selection }) => finish({ selection }), error => finish({ reason: acMessage(error) }));
  }
  const reason = active ? "AC 스윕을 먼저 중지하세요." : context.reason ?? (!context.selection && "위치 확인 중");
  const actions = context.target && context.sheet === sheet ? [{
    id: "ac-sweep", group: "ac", label: "AC 스윕" + (reason ? " · " + reason : ""),
    disabled: !!reason, run: () => { setMenu(false); start({ target: context.target }); },
  }] : [];

  if (actions.length && context.target.blockId && sheet.document.parts[context.target.blockId.split("/").at(-1)]?.type === "pi") {
    actions.push({ id: "ac-conditions", group: "ac", label: "AC 스윕 조건…", disabled: !!reason,
      run: () => { setMenu(false); setRequested(context); showList(); } });
  }
  const candidate = menu ? context : preview;
  const before = candidate?.sheet === sheet && candidate?.file === file && candidate?.selection ? candidate : null;
  const shown = display.sweepId && display.sweepId === result?.sweepId && result?.selection && sheet
    && matchesAcCircuit(result, sheet.revision, sheet.layout.simulationRevision) ? { ...result.selection, selected: display.selected } : null;
  const send = payload => postSignal(adapter.channel, { file, sweepId: result.sweepId, ...payload });
  /** A click while the response tab waits for a signal answers it instead of selecting a part. */
  function hit(event) {
    if (!shown || !display.role || event.target.closest("[data-ac-marker]")) return false;
    send({ type: "acPicked", role: display.role, options: drawingChannels(sheet, shown, event.target.dataset) });
    event.stopPropagation();
    return true;
  }
  return { result, active, read, remember, setPreview, requested, setRequested, file, menu, clearMenu: () => setMenu(false), actions, menuTarget, hit, open, stop: session.stop,
    progress: run.current, refresh: session.refresh,
    hint: active ? stageName(result) : null,
    picking: shown && display.role ? `도면에서 ${{ output: "분자", reference: "분모" }[display.role]} 신호를 누르세요.` : null,
    previewHint: before && !active ? (before.id ?? before.target.blockId ?? before.selection.site.from) + " · 표시된 위치에 AC 신호를 주입해 측정합니다. 회로는 바뀌지 않습니다." : null,
    markers: before && !display.role ? { trail: sheet.trail, selection: before.selection, preview: true, menu, popup: before.popup, targetPin: before.target.pin }
      : shown && { locate, sweepId: result.sweepId, trail: sheet.trail, selection: shown, targetPin: result.target?.injectAt ?? result.target?.pin,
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
  const targets = React.useMemo(() => loopBlocks(document).map(({ id, injection }) =>
    ({ id, target: injection ? { pin: id + ".out" } : { blockId: id } })), [document]);
  useEffect(() => {
    let live = true;
    pending.current = null;
    hover.current = focus.current = null;
    Promise.all(targets.map(loop => adapter.call("acTarget", { document, target: loop.target }).then(
      reply => ({ ...loop, selection: reply.selection }), error => ({ ...loop, problem: acMessage(error) }))))
      .then(list => { if (live) setLoops({ document, list }); });
    return () => { live = false; pending.current = null; ac.setPreview(null); };
  }, [adapter, document]);
  const { result } = ac;
  const recent = result && loopText(result);
  const list = loops.document === document ? loops.list : targets;
  const hover = useRef(null);
  const focus = useRef(null);
  const [form, setForm] = useState(null);
  const pending = useRef(null);
  const current = form?.document === document ? form : null;
  const { setPreview, requested, setRequested, file } = ac;
  const highlighted = current?.id ?? hover.current ?? focus.current;
  function highlight(id = hover.current ?? focus.current, popup = false) {
    const loop = list.find(l => l.id === id);
    setPreview(loop?.selection ? { ...loop, sheet, file, popup } : null);
  }
  function changeForm(next) {
    pending.current = null;
    setForm(next);
    highlight(next?.id, !!next);
  }
  function edit(loop, anchor) {
    const { snapshot } = ac.read(loop.target);
    changeForm({ id: loop.id, document, anchor, conditions: conditionForm({ snapshot, result: {} }) });
  }
  function anchorReady(loop, node) {
    if (!node || requested?.target.blockId !== loop.id || requested.sheet !== sheet) return;
    setRequested(null);
    node.scrollIntoView({ block: "nearest" });
    edit(loop, node);
  }
  const blocked = disabled || ac.active;
  async function measure(loop, snapshot) {
    if (snapshot) {
      if (pending.current) return;
      pending.current = snapshot;
      const { settings } = ac.read(loop.target, snapshot);
      let problem;
      try { problem = (await adapter.call("acSweepPreview", { document, settings })).error; }
      catch (error) { problem = error; }
      if (pending.current !== snapshot) return;
      pending.current = null;
      if (problem) {
        setForm(old => old?.conditions === snapshot ? { ...old, error: acMessage(problem) } : old);
        return;
      }
    }
    hover.current = focus.current = null;
    setPreview(null);
    const error = await start({ target: loop.target }, null, snapshot);
    setForm(old => old?.id === loop.id && error ? { ...old, error } : null);
  }
  const known = list.some(loop => loop.id === result?.selection?.blockId);
  const last = <ui.Button size="sm" variant="ghost" onClick={open}>{ac.active ? "측정 중" : "최근"} {recent}</ui.Button>;
  return <>
    <h3 style={{ margin: 0 }}>AC 스윕</h3>
    {list.map(loop => {
      const { id, target, selection, problem } = loop;
      const { settings, snapshot } = ac.read(target);
      const to = settings.to_Hz ?? selection?.recommendedMax_Hz;
      const band = { from_Hz: to <= 100 ? to / 10 : 100, to_Hz: to, ...settings };
      const role = { inner: "안쪽 루프", outer: "바깥 루프" }[selection?.role];
      const site = problem ?? (selection ? "주입 " + siteName(selection.site) : "확인하는 중…");
      const held = selection?.heldCommand && selection.heldCommand.from.split(".")[0] + " 지령 고정";
      return <div key={id} role="group" aria-label={id} tabIndex={0}
        onPointerEnter={() => { hover.current = id; if (!current) highlight(); }}
        onPointerLeave={() => { hover.current = null; if (!current) highlight(); }}
        onFocus={() => { focus.current = id; if (!current) highlight(id); }}
        onBlur={e => {
          if (!e.currentTarget.contains(e.relatedTarget)) { focus.current = null; if (!current) highlight(); }
        }}
        style={{ display: "grid", gridTemplateColumns: "minmax(0, 1fr) auto", gap: "4px 6px", alignItems: "center",
          padding: "var(--space-2)", background: highlighted === id ? "var(--id-color-surface-selected)" : undefined,
          border: "var(--border-width) solid var(--id-color-border)", borderRadius: "var(--id-radius-md)" }}>
        <div style={ellipsis} title={[id, role].filter(Boolean).join(" ")}><b>{id}</b> <span style={muted}>{role}</span></div>
        <ui.Button size="sm" variant="default" disabled={blocked || !selection} onClick={() => measure(loop)}>측정</ui.Button>
        <div style={{ ...muted, gridColumn: "1/-1", display: "flex", minWidth: 0 }} title={[site, held].filter(Boolean).join(" · ")}>
          <span style={ellipsis}>{site}</span>
          {held && <span style={{ ...ellipsis, flexShrink: 0, maxWidth: "60%", color: "var(--id-color-warning)" }}> · {held}</span>}
        </div>
        {selection ? <ui.Button ref={node => anchorReady(loop, node)} size="sm" variant="outline"
          title={conditionLabel(band, snapshot)}
          style={{ gridColumn: "1/-1", justifySelf: "stretch", paddingInline: 4, maxWidth: "100%", height: 28, fontSize: "var(--font-size-xs)" }}
          aria-haspopup="dialog" aria-expanded={current?.id === id} onClick={e => edit(loop, e.currentTarget)}>
          <span style={ellipsis}>{conditionLabel(band, snapshot)}</span> <Chevron open /></ui.Button>
          : <span aria-hidden="true" style={{ gridColumn: "1/-1", height: 28 }} />}
        {current?.id === id && <Conditions {...{ ui, adapter, file }} revision={{ value: sheet.revision, document }}
          session={{ name: id, active: blocked, result: { settings: band, target, selection } }}
          conditions={current.conditions} anchor={{ current: current.anchor }} error={current.error}
          setConditions={conditions => changeForm(conditions && { ...current, conditions, error: null })}
          measure={({ conditions }) => measure(loop, conditions)} />}
        {result?.selection?.blockId === id && <div style={{ gridColumn: "1/-1" }}>{last}</div>}
      </div>;
    })}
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
