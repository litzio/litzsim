import React from "react";
import { openCircuitWaveform } from "./rules.js";
import { formatSI } from "./parts.js";
import { activeRun, RUN_COMPLETE_MS, runDisplay } from "./run-progress.js";

const size = "calc(4 * var(--size-control))";
const accent = "var(--id-color-accent)";
const textColor = "var(--id-color-text)";

export const readableRun = run => run?.channels?.length && run.rows > 0;

// A missing run only means it was pruned after we have listed this result.
export function useRunList(adapter, file, key, open) {
  const [listing, setListing] = React.useState({});
  const generation = React.useRef(0);
  async function read(id) {
    const seq = ++generation.current;
    let runs;
    try {
      const reply = await adapter.call("runs", { file });
      if (seq !== generation.current) return;
      runs = new Map(reply.runs.map(r => [r.runId, r]));
      setListing({ key, runs });
      if (!readableRun(runs.get(id))) return;
      if (open) open(file, id);
      else if (!await openCircuitWaveform(adapter, file, id)) throw Error("파형 탭을 열 수 없습니다.");
    } catch (error) {
      if (seq === generation.current) setListing({ key, runs, error });
    }
  }
  React.useEffect(() => {
    if (!key) return;
    const refresh = () => read();
    refresh();
    window.addEventListener("focus", refresh);
    return () => { ++generation.current; window.removeEventListener("focus", refresh); };
  }, [adapter, file, key]);
  const { runs, error } = listing.key === key ? listing : {};
  return { runs, error, showWave: id => read(id) };
}

export function useRunDisplay(run, stopPending) {
  const [, tick] = React.useState(0);
  const previous = React.useRef(null);
  const now = Date.now();
  const display = runDisplay(run, now, stopPending);
  React.useEffect(() => {
    if (display.visible) previous.current = run.runId;
  }, [display.visible, run?.runId]);
  const end = run?.state === "completed" && run.runId === previous.current && run.timing
    ? run.timing.at + RUN_COMPLETE_MS : 0;
  const deadline = display.active ? run.timing?.revealAt : end;
  React.useEffect(() => {
    if (!deadline) return undefined;
    const timer = setTimeout(() => tick(value => value + 1), Math.max(0, deadline - Date.now()));
    return () => clearTimeout(timer);
  }, [deadline]);
  return end > now ? { ...display, visible: true, fill: 1 } : display;
}

function surface(display) {
  return {
    position: "relative", overflow: "hidden", inlineSize: size, flex: "none",
    fontVariantNumeric: "tabular-nums", opacity: 1,
    ...(display.visible && {
      color: textColor, borderColor: accent, backgroundColor: "var(--id-color-surface)",
    }),
  };
}

function RunLabel({ display, label }) {
  const waiting = display.fill === undefined;
  // Clip the face and its copy of the label together without moving the text.
  return <>
    <span>{label}</span>
    {display.visible && <span aria-hidden="true" data-run-fill=""
      className={waiting ? "litzsim-run-waiting" : undefined}
      style={{
        position: "absolute", inset: 0, display: "grid", placeItems: "center",
        pointerEvents: "none", whiteSpace: "nowrap", backgroundColor: accent,
        color: "var(--id-color-text-on-accent)",
        clipPath: `inset(0 ${waiting ? 75 : 100 * (1 - display.fill)}% 0 0)`,
      }}>
      <span>{label}</span>
    </span>}
  </>;
}

export function RunButton({ ui, display, ...props }) {
  return <ui.Button variant="default" {...props} style={surface(display)}>
    <RunLabel display={display} label={display.button} />
  </ui.Button>;
}

export function RunStatus({ ui, run, display, waveform = false }) {
  const tone = run?.state === "completed" ? "ok" : run?.state === "failed" ? "error" : "neutral";
  return <>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{display.announcement}</span>
    {display.visible && <progress className="sr-only" aria-label="해석 진행" max={1} value={display.fill} />}
    {waveform && display.visible
      ? <span aria-hidden="true" style={{ ...surface(display), display: "inline-grid", placeItems: "center",
        inlineSize: "auto", paddingInline: "var(--space-2)", whiteSpace: "nowrap",
        minHeight: "var(--size-control)", fontSize: "var(--font-size-sm)",
        border: "var(--border-width) solid var(--id-color-accent)", borderRadius: "var(--id-radius-md)" }}>
        <RunLabel display={display} label={display.finish ?? display.wave} />
      </span>
      : display.finish && <span aria-hidden="true"><ui.Status tone={tone} variant={waveform ? "plain" : undefined} label={display.finish} /></span>}
    <style>{`
      .litzsim-run-waiting {
        animation: litzsim-run-sweep calc(4 * var(--duration-normal)) var(--ease-motion) infinite alternate;
      }
      @keyframes litzsim-run-sweep { to { clip-path: inset(0 0 0 75%); } }
      @media (prefers-reduced-motion: reduce) { .litzsim-run-waiting { animation: none; } }
    `}</style>
  </>;
}

export function RunTime({ run, display }) {
  if (!activeRun(run) || !display.visible || !run.timing) return null;
  const { simulatedTime, stopTime, elapsedMs } = run.timing;
  const options = { unit: "s", digits: 3 };
  return <span aria-live="off" style={{ fontVariantNumeric: "tabular-nums" }}>
    {[
      stopTime > 0 && `${formatSI(simulatedTime, options)} / ${formatSI(stopTime, options)}`,
      `경과 ${Math.floor(elapsedMs / 1000)}초`,
      display.remaining !== null && `남은 약 ${display.remaining}초`,
    ].filter(Boolean).join(" · ")}
  </span>;
}
