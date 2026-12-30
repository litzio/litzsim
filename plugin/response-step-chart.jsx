import React, { useLayoutEffect, useRef, useState } from "react";
import { autoRange, niceStep, ticks } from "./plot.js";
import { stepTrace } from "./step-response.js";

const border = "var(--border-width) solid var(--id-color-border)";
const text = "var(--id-color-text)";
const muted = "var(--id-color-text-muted)";
const blue = "var(--id-color-accent-blue)";
const number = (v, decimals = 2) => Number.isFinite(v) ? String(Number(v.toFixed(decimals))) : "—";

/** The output and its deviation from the target after a step. `map` draws one candidate of a response map. */
export function StepCharts({ step, rows, map }) {
  const area = useRef();
  const [size, setSize] = useState({});
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => setSize(entry.contentRect));
    observer.observe(area.current);
    return () => observer.disconnect();
  }, []);
  const { width = 0, height = 0 } = size;
  const { target, unit, band } = step;
  const period = step.period_s * 1000;
  const end = rows[0].averages.length * period;
  const left = 62, right = width - 26;
  const latest = map ? rows[1] : step.rows.at(-1);
  function graph(detail) {
    const top = (detail ? height / 2 : 0) + 40, bottom = top + height / 2 - 67;
    const firstSettle = Math.min(...rows.map(r => r.settled_s == null ? Infinity : r.settled_s * 1000));
    const to = map && !detail ? Math.min(end, map.window) : end;
    const from = detail && map ? 0 : detail ? Math.min(to * .25, 4, firstSettle * .75, Math.max(0, to - period * 12)) :
      -Math.min(rows[0].preAverages.length, Math.max(1, Math.ceil(to / period / 20))) * period;
    const x = t => left + (t - from) / (to - from) * (right - left);
    const convert = v => detail && map ? (v - target) * map.scale : detail ? (v - target) * 1000 : v;
    const traces = rows.map(r => stepTrace(r, period, from, to, right - left));
    const limits = traces.flatMap(points => points.map(p => [convert(p.v), convert(p.v)]));
    limits.push([convert(target - band), convert(target + band)]);
    const [minimum, high] = autoRange(limits);
    // Leave room below a valley for its label, clear of the returning trace and time ticks.
    const marked = latest ?? rows[0];
    const below = map && !detail && step.targetBefore >= target && marked.peak < step.targetBefore && marked.peak_s * 1000 <= to;
    const low = below ? minimum - (high - minimum) * 24 / (bottom - top - 24) : minimum;
    const y = v => top + (high - v) / (high - low) * (bottom - top);
    const Y = v => y(convert(v));
    const dy = niceStep(high - low, Math.max(2, (bottom - top) / 26));
    const dx = niceStep(to - from, Math.max(2, (right - left) / 65));
    const levels = ticks(low, high, dy) ?? [];
    const times = ticks(from, to, dx) ?? [];
    const values = levels.map(String);
    const labels = times.map(String);
    const label = (px, py, color, content, flip) => <text x={px + (flip ? -6 : 6)} y={py}
      textAnchor={flip ? "end" : "start"} fill={color} fontWeight="bold" paintOrder="stroke"
      stroke="var(--id-color-surface)" strokeWidth={4}>{content}</text>;
    return <g>
      <text x={8} y={top - 22} fill={text} fontWeight="bold">{map ? (detail ? map.deviation : map.label) : detail
        ? "목표 대비 편차 · m" + unit + "　" + number(target, 5) + " " + unit + " 기준　" + number(from, 4) + "–" + number(to, 4) + " ms 확대"
        : step.channel + " · " + unit + "　주기 평균"}</text>
      <text x={right} y={top - 22} textAnchor="end">{map && width < 470 ? "ms" : map ? "계단 이후 · ms" : detail ? "계단 이후 · ms" :
        "허용대 ±" + number(band * 1000, 4) + " m" + unit + "　계단 이후 · ms"}</text>
      {times.map((t, i) => <g key={i}>
        <line x1={x(t)} x2={x(t)} y1={top} y2={bottom} stroke={t ? "var(--id-color-border-subtle)" : muted}
          strokeDasharray={t ? undefined : "4 4"} />
        <text x={x(t)} y={bottom + 17} textAnchor="middle">{labels[i]}</text>
      </g>)}
      {levels.map((v, i) => <g key={i}>
        <line x1={left} x2={right} y1={y(v)} y2={y(v)} stroke="var(--id-color-border-subtle)" />
        <text x={left - 7} y={y(v) + 4} textAnchor="end">{values[i]}</text>
      </g>)}
      <rect x={x(Math.max(0, from))} y={Y(target + band)} width={right - x(Math.max(0, from))}
        height={Y(target - band) - Y(target + band)} fill="var(--id-color-success)" opacity=".17" />
      <line x1={x(Math.max(0, from))} x2={right} y1={Y(target)} y2={Y(target)} stroke={muted} strokeDasharray="4 4" />
      {rows.map((r, i) => {
        const primary = r === latest;
        const color = primary ? blue : muted;
        const peak = x(r.peak_s * 1000);
        const at = r.settled_s * 1000;
        const sx = x(at);
        const settle = r.averages[Math.round(at / period)];
        const same = !primary && latest?.settled_s === r.settled_s;
        return <g key={r.caseId}>
          <path d={traces[i].map((p, j) => (j ? "L" : "M") + x(p.t) + "," + Y(p.v)).join("")}
            fill="none" stroke={color} strokeWidth={primary ? 2 : 1.6}
            strokeDasharray={primary ? undefined : "5 4"} opacity={primary ? 1 : .8} />
          {!detail && (!map || r.peak_s * 1000 <= to) && <>
            <circle cx={peak} cy={Y(r.peak)} r={4} stroke="var(--id-color-surface)" fill={color} />
            {(primary || rows.length === 1) && label(peak, Y(r.peak) + (below ? 18 : -9), color, r.peak.toFixed(4) + (map && unit === "1" ? "" : " " + unit), peak > right - 100)}
          </>}
          {(!map || detail && primary) && r.settled_s != null && at >= from && !same && <>
            <line x1={sx} x2={sx} y1={top} y2={bottom} stroke={color} strokeDasharray="3 4" />
            <circle cx={x(at + period / 2)} cy={Y(settle)} r={3.5} fill={color} />
            {label(sx, bottom - (primary ? 10 : 28), color, number(at, 4) + " ms", sx > right - 85 || !primary && sx > left + 85)}
          </>}
        </g>;
      })}
    </g>;
  }
  return <div ref={area} style={{ position: "relative", flex: 1, minHeight: 325, borderTop: border }}>
    {width > 120 && <svg role="img" aria-label={map ? map.label + " 및 목표 대비 편차" : "출력의 주기 평균과 목표 대비 편차"} width={width} height={height}
      style={{ position: "absolute", inset: 0 }} fill={muted}>{graph(false)}{graph(true)}</svg>}
  </div>;
}
