import React, { useEffect, useRef, useState } from "react";
import { postSignal, sameFile } from "./rules.js";
import { RUN_POLL_MS } from "./run-progress.js";
import { acceptSweep } from "./response.js";

/**
 * The newest AC sweep of a circuit. The circuit screen reads as the editor and tells the
 * response tab about each reply. Closing either screen ends only its own reading.
 */
export function useResponseSession(adapter, file, editor = false) {
  const [state, setState] = useState({});
  const [stopping, setStopping] = useState(null);
  const reader = useRef();
  const latest = useRef();
  latest.current = adapter;
  useEffect(() => {
    setState({ file });
    if (!file) return;
    let timer, generation = 0;
    async function read(told = false) {
      const seq = ++generation;
      const current = () => seq === generation;
      clearTimeout(timer);
      try {
        const reply = await latest.current.call("readAcSweep", { file, editor }, current);
        if (!current()) return;
        setState(old => ({ ...acceptSweep(old.file === file ? old : {}, reply), file, ready: true, at: Date.now() }));
        if (editor && reply.sweep) postSignal(latest.current.channel, { type: "acUpdated", file });
        // Without the editor's signal the tab keeps reading on its own, only less often.
        if (reply.sweep && !reply.sweep.done) timer = setTimeout(read, told ? 2 * RUN_POLL_MS : RUN_POLL_MS, told);
      } catch (error) {
        if (current()) setState(old => ({ ...old, file, ready: true, error }));
      }
    }
    reader.current = read;
    const unsubscribe = editor ? undefined : adapter.channel?.subscribe(message => {
      if (message?.type === "acUpdated" && sameFile(message.file, file)) read(true);
    });
    read();
    return () => { ++generation; clearTimeout(timer); reader.current = null; unsubscribe?.(); };
  }, [adapter.channel, file, editor]);

  const session = state.file === file ? state : {};
  const { result, error } = session;
  // A lost connection leaves the last reply on screen, but nothing is known to be running.
  const active = !!result && !result.done && !error;
  async function stop() {
    const { sweepId } = result;
    setStopping(sweepId);
    try { await adapter.call("acSweepStop", { sweepId }); }
    catch (failure) { if (failure.code !== "unknownSweep") throw failure; }
    finally {
      setStopping(null);
      await reader.current?.();
    }
  }
  return { ...session, active, stop, stopping: active && (stopping === result.sweepId || result.state === "stopping"),
    refresh: () => reader.current?.() };
}

/** Seconds since the start while running, the core's own count at the end. */
export function Elapsed({ result, active }) {
  const [, tick] = useState(0);
  useEffect(() => {
    if (!active) return;
    const timer = setInterval(() => tick(n => n + 1), 100);
    return () => clearInterval(timer);
  }, [active]);
  const seconds = active ? (Date.now() - result.startedAt) / 1000 : result.event?.elapsed_s;
  return Number.isFinite(seconds) ? <span aria-live="off">{Math.max(0, seconds).toFixed(1)}초</span> : null;
}
