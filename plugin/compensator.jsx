import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { acMessage } from "./ac-sweep.js";
import { stepMessage } from "./step-response.js";
import { postSignal, sameFile } from "./rules.js";
import { currentPreview, goalProblem, matchingTarget, tuningFields, tuningInput } from "./compensator.js";

const row = { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-1)" };
const text = "var(--id-color-text)";
const blue = "var(--id-color-accent-blue)";
const kind = { pi: "PI", gain: "이득", transferFunction: "전달함수" };
const concise = n => Number.isFinite(n) ? String(Number(n.toPrecision(7))) : "—";
const empty = { values: {} };

export function editorRequest(channel, file, revision, type, payload = {}) {
  return new Promise((resolve, reject) => {
    const id = crypto.randomUUID();
    const off = channel?.subscribe(m => {
      if (m?.type !== "tuningReply" || m.id !== id || !sameFile(file, m.file)) return;
      clearTimeout(timer);
      off();
      if (m.error) reject(Error(m.error));
      else resolve();
    });
    const timer = setTimeout(() => {
      off?.();
      reject(Error("회로 탭에서 응답이 없습니다. 회로를 열고 다시 시도하세요."));
    }, 6000);
    postSignal(channel, { type, id, file, revision, ...payload });
  });
}

export function useCompensator(adapter, file, revision, sweepId, stepLoop, initiallyOpen = false) {
  const [session, setSession] = useState({});
  const [draft, setDraft] = useState(empty);
  const [reply, setReply] = useState();
  const [open, setOpen] = useState(initiallyOpen);
  const [version, setVersion] = useState();
  const write = useRef(Promise.resolve());
  const reload = useRef();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState();
  const reveal = useRef();
  const { value, editor } = revision;
  const request = { file, expectedRevision: value, sweepId };
  const active = (stepLoop || sweepId) && session.stepLoop === stepLoop && session.revision === value &&
    session.sweepId === sweepId && session.editor === editor;
  const catalog = active ? session : {};
  const candidates = catalog.candidates ?? [];
  const candidate = candidates.find(c => c.blockId === draft.blockId) ?? (!draft.blockId && candidates.length === 1 ? candidates[0] : null);
  const measured = candidate && (!stepLoop || candidate.measuredTargets);
  const measurement = measured ? sweepId : null;
  const blockId = candidate?.blockId;
  const preview = candidate && currentPreview(reply, value, measurement, draft);

  useEffect(() => {
    if (!value || !(stepLoop || sweepId)) return;
    let live = true;
    let latest = -1;
    async function sync(notice) {
      try {
        const pending = write.current;
        await pending;
        const result = await adapter.call("readTuningDraft", { file, expectedRevision: value });
        if (!live || pending !== write.current || result.version < latest || (!notice && result.version === latest)) return;
        latest = result.version;
        setDraft(result.draft ?? empty);
        setVersion(result.version);
        setError(notice);
      } catch (e) { if (live) setError(e); }
    }
    reload.current = sync;
    const off = adapter.channel?.subscribe(m => {
      if (m?.type === "tuningChanged" && sameFile(file, m.file)) sync();
    });
    async function load() {
      try {
        if (editor && !stepLoop) await editorRequest(adapter.channel, file, value, "tuningSource");
        if (!live) return;
        const result = sweepId ? await adapter.call("tuningCandidates", request).catch(e => {
          if (!stepLoop) throw e;
          return {};
        }) : {};
        await sync();
        if (!live) return;
        // The DC loop can include blocks that cannot predict a frequency response.
        const candidates = stepLoop ? stepLoop.compensators.map(c => {
          const ac = result.candidates?.find(a => a.blockId === c.id);
          return { blockId: c.id, source: c.source, before: [], after: [],
            block: { type: c.kind, values: {} }, ...ac,
            targets: c.targets.map(t => ({ ...t, definition: t.in,
              uses: ac?.targets.find(a => a.path === t.path && a.definition === t.in)?.uses ?? [] })) };
        }) : result.candidates;
        setReply(null);
        setSession({ ...(!stepLoop && result), revision: value, sweepId, editor, stepLoop, candidates });
      } catch (error) {
        if (live) setSession({ revision: value, sweepId, editor, stepLoop, error });
      }
    }
    load();
    return () => { live = false; off?.(); };
  }, [adapter, file, value, editor, sweepId, stepLoop]);

  useEffect(() => {
    if (!candidate || !active || (!open && !stepLoop) || version == null) return;
    let live = true;
    const timer = setTimeout(async () => {
      const input = tuningInput(candidate, draft);
      if (!input || (!measurement && draft.goal)) return;
      try {
        const result = await adapter.call("tuningPreview", { ...request, draft, input, version,
          sum: stepLoop?.sum, sweepId: measurement });
        if (live) setReply({ ...result, sweepId: measurement, draft });
      } catch (error) {
        if (live) setReply({ revision: value, sweepId: measurement, draft, error });
      }
    }, 90);
    return () => { live = false; clearTimeout(timer); };
  }, [adapter, file, candidate, draft, active, open, value, measurement, version, stepLoop]);

  function change(next) {
    const draft = { blockId, ...next };
    setError(null);
    setReply(null);
    setDraft(draft);
    setVersion(null);
    // Only consecutive local keystrokes inherit the preceding write's version.
    // A conflict invalidates the whole queue based on that stale draft.
    const task = write.current.then(previous => {
      if (version == null && previous?.error) return previous;
      return adapter.call("writeTuningDraft", { file, expectedRevision: value, draft,
        version: version ?? previous?.version }).catch(error => ({ error }));
    });
    const pending = task.then(result => {
      if (result.error) {
        if (write.current === pending) reload.current(result.error);
      } else {
        if (write.current === pending) setVersion(result.version);
        postSignal(adapter.channel, { type: "tuningChanged", file });
      }
      return result;
    });
    write.current = pending;
  }

  useLayoutEffect(() => {
    if (!editor || !open || !blockId) return;
    const mark = blockId => postSignal(adapter.channel, { type: "tuningMarker", source: stepLoop ? "step" : "bode", blockId, file, revision: value });
    mark(blockId);
    const timer = setInterval(() => mark(blockId), 1200);
    return () => { clearInterval(timer); mark(null); };
  }, [adapter.channel, file, open, editor, value, blockId, stepLoop]);

  useEffect(() => adapter.channel?.subscribe(m => {
    const pending = reveal.current;
    if (pending && m?.type === "circuit" && sameFile(m.file, file)) {
      reveal.current = null;
      if (Date.now() < pending.expires) postSignal(adapter.channel, { type: "revealSignal", file, partPath: pending.path });
    }
  }), [adapter.channel, file]);

  function locate(path) {
    reveal.current = { path, expires: Date.now() + 5000 };
    if (adapter.openCircuit()) postSignal(adapter.channel, { type: "circuitQuery", file });
    else { reveal.current = null; setError(Error("회로 화면을 열 수 없습니다.")); }
  }

  async function command(type) {
    setBusy(true);
    setError(null);
    try {
      await editorRequest(adapter.channel, file, value, type, { sweepId: measurement, token: preview.token });
      return true;
    } catch (e) { setError(e); }
    finally { setBusy(false); }
  }
  const applied = !!preview?.ops && preview.draftRevision === value &&
    candidate.targets.some(f => matchingTarget(candidate.measuredTargets, f)?.source !== f.source);
  return { open, setOpen, editor, catalog, candidate, candidates, draft, preview, applied, busy, locate, command,
    error: error ?? catalog.error ?? preview?.error,
    change, version, active, measurement, stepLoop };
}

export function CompensatorRow({ ui, tuning, target }) {
  const { open, setOpen, catalog, candidates, candidate, draft, preview, error, applied, change, busy, editor } = tuning;
  const goal = tuning.measurement && draft.goal;
  const problem = goal && goalProblem(goal);
  const range = preview?.phaseMarginRange_deg ?? error?.phaseMarginRange_deg;
  const fields = candidate ? tuningFields(candidate) : [];
  const unavailable = !tuning.stepLoop && tuning.active && !candidates.length;
  const scope = fields.find(f => Object.hasOwn(draft.values, f.identity));
  const messages = [error && (tuning.stepLoop ? stepMessage(error) : acMessage(error)), ...(error?.paths ?? []), ...(error?.relatedIds ?? []),
    ...(preview?.warningMessages ?? []), !preview?.summary && !goal && candidate && catalog.measuredWarning,
    preview?.advisoryMessage ?? catalog.advisoryMessage,
    ...(catalog.excluded ?? []).filter(e => !target?.blockId || target.blockId === e.blockId)
      .map(e => e.blockId + " · " + (["feedback", "outsideLoop"].includes(e.reason) ? stepMessage(e) : acMessage(e)))].filter(Boolean);
  if (unavailable && !messages.length) messages.push("이 루프에는 조정할 수 있는 보상기가 없습니다.");
  const solved = f => matchingTarget(preview?.draftTargets, f);
  const source = f => draft.values[f.identity] ?? String(goal && solved(f) ? solved(f).source : f.source);
  function direct() {
    const values = {};
    if (goal && preview?.ops) for (const f of fields) {
      if (solved(f) && solved(f).source !== f.source) values[f.identity] = source(f);
    }
    change({ values });
  }
  const link = path => <ui.Button key={path} variant="ghost" size="sm" onClick={() => tuning.locate(path)}
    title={"회로에서 보기 · " + path}><span style={{ color: candidate.blockId === path ? blue : text }}>{path}</span></ui.Button>;
  const goalField = (key, label, unit) => <label style={row}>{label}
    <div style={{ width: 70 }}><ui.Input compact aria-label={"목표 " + label} value={goal[key]} disabled={busy}
      aria-invalid={problem?.key === key}
      onChange={e => change({ values: {}, goal: { ...goal, [key]: e.target.value } })} /></div>{unit}</label>;
  return <div className="compensator" style={{ borderTop: "var(--border-width) solid var(--id-color-border)", paddingBlock: "var(--space-1)" }}>
    <style>{`
      .compensator button { min-height: 0; height: 26px; padding: 0 var(--space-2); }
      .compensator input { font-variant-numeric: tabular-nums; }
      .compensator summary { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; cursor: pointer; }
      .compensator details[open] summary { white-space: normal; overflow-wrap: anywhere; }
    `}</style>
    <div style={row}>
      <ui.Button size="sm" variant="ghost" disabled={unavailable} aria-expanded={open} onClick={() => setOpen(!open)}>
        <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor"
          strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
          <path d={open ? "m6 9 6 6 6-6" : "m9 18 6-6-6-6"} />
        </svg>{tuning.stepLoop ? "보상기" : "보상기 조정"}
      </ui.Button>
      {open && tuning.active && draft.blockId && !candidate && <ui.Button variant="ghost" size="sm" onClick={() => change({ blockId: undefined, values: {} })}>
        {draft.blockId} 사용 불가 · 원래대로</ui.Button>}
      {open && candidates.length > 1 && <div style={{ width: 154 }}><ui.Select compact label="보상기 선택" hideLabel
        placeholder="블록 선택…" disabled={busy} value={candidate?.blockId ?? ""}
        options={candidates.map(c => ({ value: c.blockId, label: c.blockId + " · " + kind[c.block.type] }))}
        onValueChange={blockId => change({ blockId, values: {} })} /></div>}
      {candidate && <>
        {open && candidate.before.length > 0 && <>{candidate.before.map(link)} →</>}
        {link(candidate.blockId)}
        {open && candidate.after.length > 0 && <>→ {candidate.after.map(link)}</>}
        {candidate.blockId !== kind[candidate.block.type] && kind[candidate.block.type]} {candidate.block.values.period_s && concise(candidate.block.values.period_s * 1e6) + " µs"}
        {open && tuning.measurement && <div style={{ ...row, marginLeft: "auto" }}>
          <ui.Button size="sm" variant={goal ? "ghost" : "default"} aria-pressed={!goal} disabled={busy} onClick={() => goal && direct()}>직접 입력</ui.Button>
          <ui.Button size="sm" variant={goal ? "default" : "ghost"} aria-pressed={!!goal} disabled={busy}
            onClick={() => !goal && change({ values: {}, goal: { frequency: "", margin: "" } })}>목표로 구하기</ui.Button>
        </div>}
      </>}
    </div>
    {open && candidate && <>
      {goal && <div style={{ ...row, padding: "var(--space-1)" }}>
        {goalField("frequency", "교차", "Hz")}
        {candidate.block.type === "pi" && goalField("margin", "위상 여유", "°")}
        {problem && <span role="alert" style={{ color: "var(--id-color-danger)" }}>{problem.message}</span>}
        {range && <span title={range.min + " – " + range.max}>가능 {range.min.toFixed(2)}–{range.max.toFixed(2)}°</span>}
        {preview?.goalCrossing && preview.gainCrossings.length > 1 && <b>{preview.goalCrossing}번째 교차</b>}
      </div>}
      <div style={{ ...row, padding: "var(--space-1)", columnGap: "var(--space-3)" }}>
        {fields.map(f => {
          const calculated = solved(f) ?? (!Object.hasOwn(draft.values, f.identity) ? f : null);
          const old = matchingTarget(candidate.measuredTargets, f) ?? f;
          const value = source(f);
          return <label key={f.identity} style={row} title={[f.definition, f.path, ...f.uses].filter(Boolean).join(" · ")}>
            <b style={{ color: text }}>{f.name}</b>
            <span title={String(old.source)}>{concise(old.value)} →</span>
            <div style={{ width: 116 }}><ui.Input compact aria-label={f.name} title={value}
              value={goal ? concise(solved(f)?.value) : value} readOnly={!!goal}
              disabled={busy || !!scope && scope.definition !== f.definition}
              onChange={e => change({ values: { ...draft.values, [f.identity]: e.target.value } })} /></div>
            {!goal && calculated && Number(value) !== calculated.value && <span>= {concise(calculated.value)}</span>}
          </label>;
        })}
        <div style={{ ...row, marginLeft: "auto" }}>
          <ui.Button size="sm" variant="ghost" disabled={busy} onClick={() => change(empty)}>원래대로</ui.Button>
          {!editor && <span>적용하려면 회로 탭을 여세요.</span>}
          {applied && !tuning.stepLoop ? <><b>적용됨 · 재측정 전</b><ui.Button size="sm" variant="default" disabled={busy || !editor}
            onClick={() => tuning.command("repeatTuning")}>재측정</ui.Button></>
            : <ui.Button size="sm" variant="default" disabled={busy || !editor || !preview?.ops?.length || preview.draftRevision === catalog.revision}
              onClick={() => tuning.command("applyTuning")}>회로에 적용</ui.Button>}
        </div>
      </div>
    </>}
    {(open || unavailable) && !!messages.length && <details style={{ color: error ? "var(--id-color-danger)" : "var(--id-color-warning)" }}>
      <summary title={messages.join("\n")}>{messages.join(" · ")}</summary>
    </details>}
  </div>;
}
