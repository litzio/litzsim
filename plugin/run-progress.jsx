import React from "react";
import { formatSI } from "./parts.js";

const SHOW_AFTER_MS = 300;
const COMPLETE_HOLD_MS = 500;
const ESTIMATE_INTERVAL_MS = 1000;
export const RUN_POLL_MS = 250;

export const runIsActive = run => run?.state === "running" || run?.state === "stopping";

export function observeRun(previous, run, at, requestedAt = at) {
  const same = previous?.runId === run.runId ? previous : null;
  if (same && (!runIsActive(same) || (same.state === "stopping" && run.state === "running"))) return same;
  const startedAt = run.startedAt ?? same?.startedAt ?? requestedAt;
  const elapsedMs = Math.max(0, at - startedAt);
  const timed = run.simulatedTime > 0 && run.stopTime > 0;
  let remaining = run.state === "running" ? same?.timing.remaining ?? null : null;
  let samples = same?.samples ?? [];
  if (timed && run.state === "running") {
    samples = [...samples.filter(sample => at - sample.at < 2 * ESTIMATE_INTERVAL_MS), { at, time: run.simulatedTime }];
  }
  let estimateAt = same?.estimateAt ?? startedAt;
  const first = samples[0];
  if (run.state === "running" && first && at - first.at >= ESTIMATE_INTERVAL_MS && at - estimateAt >= ESTIMATE_INTERVAL_MS) {
    estimateAt = at;
    const mid = samples[Math.floor(samples.length / 2)];
    const earlyRate = (mid.time - first.time) / (mid.at - first.at);
    const recentRate = (run.simulatedTime - mid.time) / (at - mid.at);
    const stable = Math.min(earlyRate, recentRate) > 0
      && Math.max(earlyRate, recentRate) <= 1.5 * Math.min(earlyRate, recentRate);
    const rate = (run.simulatedTime - first.time) / (at - first.at);
    remaining = stable ? Math.max(1, Math.round((run.stopTime - run.simulatedTime) / rate / 1000)) : null;
  } else if (remaining !== null && at - estimateAt >= 2 * ESTIMATE_INTERVAL_MS) {
    remaining = null;
  }
  return {
    ...run, startedAt, samples, estimateAt,
    timing: { at, elapsedMs, remaining, simulatedTime: timed ? run.simulatedTime : null, stopTime: timed ? run.stopTime : null },
  };
}

export function runPercent(run) {
  const timing = run?.timing;
  return timing?.simulatedTime > 0 ? Math.min(1, timing.simulatedTime / timing.stopTime) : undefined;
}

const wallTime = ms => ms < 100 ? `${Math.max(1, Math.round(ms))} ms` : `${(ms / 1000).toFixed(1)}초`;

function labelOf(run) {
  switch (run?.state) {
    case "running": return "실행 중";
    case "stopping": return "중지하는 중";
    case "completed": return "완료";
    case "canceled": return "중지됨";
    case "failed": return "실행 실패";
    default: return "";
  }
}

function remainingTime(run) {
  const seconds = run?.timing?.remaining;
  return run?.state === "running" && Number.isFinite(seconds) ? `남은 약 ${seconds}초` : "";
}

export function RunState({ ui, run, presentation, meter, showActive = false }) {
  const state = labelOf(run);
  const active = runIsActive(run);
  const tone = run?.state === "completed" ? "ok" : run?.state === "failed" ? "error" : "neutral";
  const elapsed = !active && Number.isFinite(run?.timing?.elapsedMs) ? ` · ${wallTime(run.timing.elapsedMs)}` : "";
  const progress = runPercent(run);
  const percent = progress === undefined ? "" : `${Math.round(progress * 100)}%`;
  const terminal = state && !active;
  return <>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{state + elapsed}</span>
    {presentation === "capsule" && (meter.visible || terminal) &&
      <span className="litzsim-run-capsule" data-run-capsule="">
        {terminal
          ? <span aria-hidden="true"><ui.Status variant="plain" tone={tone} label={state + elapsed} /></span>
          : <span>{[showActive ? state : "", percent, remainingTime(run)].filter(Boolean).join(" · ") || state}</span>}
        {meter.visible && <ui.Progress label="해석 진행" value={meter.value} />}
      </span>}
    {presentation === "button" && <>
      {meter.visible && <progress className="sr-only" aria-label="해석 진행" max={1} value={meter.value} />}
      {showActive && (active || meter.visible)
        ? <span className="litzsim-run-filled-status" style={runFillStyle(meter)} aria-hidden="true">
          <RunFillLabel meter={meter}>{active ? [state, percent].filter(Boolean).join(" ") : state + elapsed}</RunFillLabel>
        </span>
        : terminal && <span aria-hidden="true"><ui.Status tone={tone} label={state + elapsed} /></span>}
    </>}
    <style>{runStyles}</style>
  </>;
}

const fill = value => `${value * 100}%`;
const fillGradient = (left, right, value) => `linear-gradient(to right, var(${left}) ${fill(value)}, var(${right}) ${fill(value)})`;

export function runFillStyle(meter) {
  return {
    inlineSize: "calc(4 * var(--size-control))",
    flex: "none",
    paddingInline: 0,
    backgroundClip: "padding-box",
    ...(meter.visible && {
      backgroundImage: meter.value === undefined ? undefined : fillGradient("--id-color-accent", "--id-color-surface", meter.value),
      backgroundColor: "var(--id-color-surface-selected)",
      borderColor: "var(--id-color-accent)",
      color: "var(--id-color-text)",
      opacity: 1,
    }),
  };
}

export function RunFillLabel({ meter, children }) {
  const style = meter.visible && meter.value !== undefined ? {
    backgroundImage: fillGradient("--id-color-text-on-accent", "--id-color-text", meter.value),
    backgroundClip: "text",
    color: "transparent",
  } : undefined;
  return <span className="litzsim-run-fill-label" style={style}>{children}</span>;
}

const footerStyle = {
  fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)",
  fontVariantNumeric: "tabular-nums",
};

export function RunTime({ run, showRemaining }) {
  if (!runIsActive(run) || !run.timing) return null;
  const { simulatedTime, stopTime, elapsedMs } = run.timing;
  const options = { unit: "s", digits: 3 };
  const time = simulatedTime === null ? null : `${formatSI(simulatedTime, options)} / ${formatSI(stopTime, options)}`;
  const elapsed = `경과 ${Math.floor(elapsedMs / 1000)}초`;
  return <span data-run-time="" aria-live="off" style={footerStyle}>
    {[time, elapsed, showRemaining && remainingTime(run)].filter(Boolean).join(" · ")}
  </span>;
}

export function useRunMeter(run) {
  const active = runIsActive(run) && Boolean(run.timing);
  const id = run?.runId;
  const showAt = active ? run.timing.at - run.timing.elapsedMs + SHOW_AFTER_MS : null;
  const [clock, setClock] = React.useState(0);
  const shownRun = React.useRef(null);
  const full = run?.state === "completed" && id === shownRun.current;
  const end = full ? run.timing.at + COMPLETE_HOLD_MS : null;
  React.useEffect(() => {
    const deadline = showAt ?? end;
    if (deadline === null) return undefined;
    const timer = setTimeout(() => setClock(deadline), Math.max(0, deadline - Date.now()));
    return () => clearTimeout(timer);
  }, [showAt, end]);
  const showing = active && showAt <= Math.max(clock, Date.now());
  React.useEffect(() => {
    if (showing) shownRun.current = id;
  }, [showing, id]);
  return { visible: showing || (end !== null && end > Math.max(clock, Date.now())), value: full ? 1 : runPercent(run) };
}

const runStyles = `
      .litzsim-run-capsule {
        display: inline-grid;
        align-content: center;
        gap: var(--space-1);
        min-height: var(--size-control);
        width: calc(7 * var(--size-control));
        max-width: 100%;
        padding: var(--space-1) var(--space-3);
        border: var(--border-width) solid var(--id-color-border-subtle);
        border-radius: var(--id-radius-xl);
        background: var(--id-color-surface-subtle);
        color: var(--id-color-text);
        font-size: var(--font-size-xs);
        font-variant-numeric: tabular-nums;
        text-align: center;
      }
      .litzsim-run-capsule .screen-progress { position: relative; }
      .litzsim-run-capsule .screen-progress > span { display: none; }
      .litzsim-run-capsule .settings-progress { height: var(--space-1); display: block; }
      .litzsim-run-capsule .screen-progress:has(progress:indeterminate) {
        background: var(--id-color-surface-muted);
        border-radius: var(--id-radius-sm);
        position: relative;
        overflow: hidden;
      }
      .litzsim-run-capsule progress.settings-progress:indeterminate { opacity: 0; }
      .litzsim-run-capsule .screen-progress:has(progress:indeterminate)::after {
        content: "";
        position: absolute;
        inset: 0 auto 0 0;
        width: 25%;
        background: var(--id-color-accent);
        animation: litzsim-run-sweep calc(4 * var(--duration-normal)) var(--ease-motion) infinite alternate;
      }
      @keyframes litzsim-run-sweep { from { transform: translateX(0); } to { transform: translateX(300%); } }
      @media (prefers-reduced-motion: reduce) {
        .litzsim-run-capsule .screen-progress:has(progress:indeterminate)::after { animation: none; }
      }
      .litzsim-run-filled-status {
        display: inline-flex;
        align-items: center;
        height: var(--size-control);
        border: var(--border-width) solid var(--id-color-border);
        border-radius: var(--id-radius-md);
        font-size: var(--font-size-sm);
      }
      .litzsim-run-fill-label {
        display: block;
        width: 100%;
        text-align: center;
        font-variant-numeric: tabular-nums;
      }
    `;
