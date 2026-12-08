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

export function RunState({ ui, run, showActive = false }) {
  const state = labelOf(run);
  const active = runIsActive(run);
  const tone = active ? "progress" : run?.state === "completed" ? "ok" : run?.state === "failed" ? "error" : "neutral";
  const elapsed = !active && Number.isFinite(run?.timing?.elapsedMs) ? ` · ${wallTime(run.timing.elapsedMs)}` : "";
  const progress = run?.state === "running" ? runPercent(run) : undefined;
  const percent = progress === undefined ? "" : ` ${Math.round(progress * 100)}%`;
  return <span role="status" aria-live="polite" aria-atomic="true">
    <span className="sr-only">{state + elapsed}</span>
    {state && (!active || showActive) && <span aria-hidden="true">
      <ui.Status tone={tone} label={state + elapsed + percent} />
    </span>}
  </span>;
}

const footerStyle = {
  fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)",
  fontVariantNumeric: "tabular-nums",
};

export function RunTime({ run }) {
  if (!runIsActive(run) || !run.timing) return null;
  const { simulatedTime, stopTime, elapsedMs, remaining } = run.timing;
  const options = { unit: "s", digits: 3 };
  const time = simulatedTime === null ? null : `${formatSI(simulatedTime, options)} / ${formatSI(stopTime, options)}`;
  const elapsed = `경과 ${Math.floor(elapsedMs / 1000)}초`;
  return <span data-run-time="" aria-live="off" style={footerStyle}>
    {[time, elapsed, remaining === null || run.state !== "running" ? null : `남은 약 ${remaining}초`].filter(Boolean).join(" · ")}
  </span>;
}

export function RunProgress({ ui, run }) {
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
  const visible = showing || (end !== null && end > Math.max(clock, Date.now()));
  return <div className="litzsim-run-progress" data-visible={visible ? "" : undefined}>
    <style>{`
      .litzsim-run-progress { height: var(--space-1); flex: none; }
      .litzsim-run-progress .screen-progress > span { display: none; }
      .litzsim-run-progress .settings-progress { height: var(--space-1); display: block; }
      .litzsim-run-progress:has(progress:indeterminate) {
        background: var(--id-color-surface-muted);
        border-radius: var(--id-radius-sm);
        position: relative;
        overflow: hidden;
      }
      .litzsim-run-progress progress.settings-progress:indeterminate { opacity: 0; }
      .litzsim-run-progress:has(progress:indeterminate)::after {
        content: "";
        position: absolute;
        inset: 0 auto 0 0;
        width: 25%;
        background: var(--id-color-accent);
        animation: litzsim-run-sweep calc(4 * var(--duration-normal)) var(--ease-motion) infinite alternate;
      }
      @keyframes litzsim-run-sweep { from { transform: translateX(0); } to { transform: translateX(300%); } }
      @media (prefers-reduced-motion: reduce) {
        .litzsim-run-progress:has(progress:indeterminate)::after { animation: none; }
      }
    `}</style>
    {visible && <ui.Progress label="해석 진행" value={full ? 1 : runPercent(run)} />}
  </div>;
}
