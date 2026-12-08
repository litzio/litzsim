import React from "react";
import { formatSI } from "./parts.js";
import { activeRun, RUN_COMPLETE_MS, runDisplay } from "./run-progress.js";

const size = "calc(4 * var(--size-control))";
const accent = "var(--id-color-accent)";
const textColor = "var(--id-color-text)";
const percentage = value => `${100 * value}%`;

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
  const fill = display.fill;
  return {
    position: "relative", overflow: "hidden", inlineSize: size, flex: "none",
    fontVariantNumeric: "tabular-nums", opacity: 1,
    ...(display.visible && {
      color: textColor, borderColor: accent, backgroundColor: "var(--id-color-surface)",
      backgroundImage: fill === undefined ? "none"
        : `linear-gradient(to right, var(--id-color-surface-selected) ${percentage(fill)}, transparent 0)`,
    }),
  };
}

function Fill({ display }) {
  if (!display.visible) return null;
  return <span aria-hidden="true" style={{
    position: "absolute", inset: "auto 0 0",
    blockSize: "var(--space-1)", overflow: "hidden", background: "var(--id-color-surface-muted)",
  }}>
    <span className={display.fill === undefined ? "litzsim-run-waiting" : undefined} style={{
      display: "block", blockSize: "100%", background: accent,
      transform: display.fill === undefined ? undefined : `scaleX(${display.fill})`,
      transformOrigin: "left", transition: "transform var(--duration-normal) var(--ease-motion)",
    }} />
  </span>;
}

export function RunButton({ ui, display, ...props }) {
  return <ui.Button variant="default" {...props} style={surface(display)}>
    {display.button}<Fill display={display} />
  </ui.Button>;
}

export function RunStatus({ ui, run, display, waveform = false }) {
  const tone = run?.state === "completed" ? "ok" : run?.state === "failed" ? "error" : "neutral";
  return <>
    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{display.announcement}</span>
    {display.visible && <progress className="sr-only" aria-label="해석 진행" max={1} value={display.fill} />}
    {waveform && display.visible
      ? <span aria-hidden="true" style={{ ...surface(display), display: "inline-grid", placeItems: "center",
        minHeight: "var(--size-control)", fontSize: "var(--font-size-sm)",
        border: "var(--border-width) solid var(--id-color-accent)", borderRadius: "var(--id-radius-md)" }}>
        {display.finish ?? display.wave}<Fill display={display} />
      </span>
      : display.finish && <span aria-hidden="true"><ui.Status tone={tone} label={display.finish} /></span>}
    <style>{`
      .litzsim-run-waiting {
        width: 25%;
        animation: litzsim-run-sweep calc(4 * var(--duration-normal)) var(--ease-motion) infinite alternate;
      }
      @keyframes litzsim-run-sweep { to { transform: translateX(300%); } }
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
