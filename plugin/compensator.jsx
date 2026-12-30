import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { postSignal, sameFile } from "./rules.js";
import { currentPreview, matchingTarget, tuningInput } from "./compensator.js";

const empty = { values: {} };

/** Asks the open circuit screen. It answers with an error text, or with the value it was asked for. */
export function editorRequest(channel, file, revision, type, payload = {}) {
  return new Promise((resolve, reject) => {
    const id = crypto.randomUUID();
    const off = channel?.subscribe(m => {
      if (m?.type !== "tuningReply" || m.id !== id || !sameFile(file, m.file)) return;
      clearTimeout(timer);
      off();
      if (m.error) reject(Error(m.error));
      else resolve(m.value);
    });
    const timer = setTimeout(() => {
      off?.();
      reject(Error("회로 탭에서 응답이 없습니다. 회로를 열고 다시 시도하세요."));
    }, 6000);
    postSignal(channel, { type, id, file, revision, ...payload });
  });
}

/**
 * `settled` tells that a sweep has ended. Its last points can still move a prediction made before.
 * `measuredBlock` is the block the sweep was started from, taken until the user picks another.
 */
export function useCompensator(adapter, file, revision, sweepId, stepLoop, settled, measuredBlock) {
  const [session, setSession] = useState({});
  const [draft, setDraft] = useState(empty);
  const [reply, setReply] = useState();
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
  const candidate = candidates.find(c => c.blockId === draft.blockId) ??
    (draft.blockId ? null : candidates.find(c => c.blockId === measuredBlock) ?? (candidates.length === 1 ? candidates[0] : null));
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
    if (!candidate || !active || version == null) return;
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
  }, [adapter, file, candidate, draft, active, value, measurement, version, stepLoop, settled]);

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
    if (!editor || !blockId) return;
    const mark = blockId => postSignal(adapter.channel, { type: "tuningMarker", source: stepLoop ? "step" : "bode", blockId, file, revision: value });
    mark(blockId);
    const timer = setInterval(() => mark(blockId), 1200);
    return () => { clearInterval(timer); mark(null); };
  }, [adapter.channel, file, editor, value, blockId, stepLoop]);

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
  return { editor, catalog, candidate, candidates, draft, preview, applied, busy, locate, command,
    error: error ?? catalog.error ?? preview?.error,
    change, version, active, measurement, stepLoop };
}
