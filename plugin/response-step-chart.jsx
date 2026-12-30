import React, { useId } from "react";
import { niceStep, ticks } from "./plot.js";
import { usePlot } from "./response-zoom.jsx";
import { commandPath, stepAxes, stepTrace } from "./step-response.js";

const border = "var(--border-width) solid var(--id-color-border)";
const text = "var(--id-color-text)";
const muted = "var(--id-color-text-muted)";
const blue = "var(--id-color-accent-blue)";
const number = (v, decimals = 2) => Number.isFinite(v) ? String(Number(v.toFixed(decimals))) : "—";

/** The output and its deviation from the target after a step. `map` draws one candidate of a response map. */
export function StepCharts({ step, rows, map, range }) {
  const clip = useId();
  const panels = [];
  const left = 62;
  const { width, height, right, props } = usePlot(range, left, 26, panels);
  const { target, targetBefore, unit, band } = step;
  const period = step.period_s * 1000;
  const latest = map ? rows[1] : step.rows.at(-1);
  const scale = map?.scale ?? 1000;
  const axes = stepAxes(step, rows, scale);
  const [from, to] = range.view;
  const x = t => left + (t - from) / (to - from) * (right - left);
  const traces = rows.map(r => stepTrace(r, period, from, to, right - left, true));
  const dots = period * (right - left) / (to - from) > 11;
  function graph(detail) {
    const index = Number(detail);
    const top = index * height / 2 + 40, bottom = top + height / 2 - 67;
    const convert = v => detail ? (v - target) * scale : v;
    const [minimum, high] = axes[index];
    const marked = latest ?? rows[0];
    const below = !detail && marked.peak < targetBefore;
    const lowLimit = below ? minimum - (high - minimum) * 24 / (bottom - top - 24) : minimum;
    const axis = range.levels?.[index] ?? [lowLimit, high];
    panels[index] = { top, bottom, axis };
    const [low, upper] = axis;
    const y = v => top + (upper - v) / (upper - low) * (bottom - top);
    const Y = v => y(convert(v));
    const dy = niceStep(upper - low, Math.max(2, (bottom - top) / 26));
    const dx = niceStep(to - from, Math.max(2, (right - left) / 65));
    const levels = ticks(low, upper, dy) ?? [];
    const times = ticks(from, to, dx) ?? [];
    const values = levels.map(String);
    const labels = times.map(String);
    const label = (px, py, color, content, flip) => <text x={px + (flip ? -6 : 6)} y={py}
      textAnchor={flip ? "end" : "start"} fill={color} fontWeight="bold" paintOrder="stroke"
      stroke="var(--id-color-surface)" strokeWidth={4}>{content}</text>;
    const inside = (t, v) => t >= from && t <= to && Y(v) >= top && Y(v) <= bottom;
    const cut = `url(#${clip + index})`;
    return <g data-response={detail ? "deviation" : "output"}>
      <clipPath id={clip + index}><rect x={left} y={top} width={right - left} height={bottom - top} /></clipPath>
      <text x={8} y={top - 22} fill={text} fontWeight="bold">{map ? (detail ? map.deviation : map.label) : detail
        ? "목표 대비 편차 · m" + unit + "　" + number(target, 5) + " " + unit + " 기준"
        : step.channel + " · " + unit + "　주기 평균"}</text>
      <text x={right} y={top - 22} textAnchor="end">{width < 470 ? "ms" : map || detail ? "계단 이후 · ms" :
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
      <g clipPath={cut}>
        {to > 0 && <rect x={x(Math.max(0, from))} y={Y(target + band)} width={right - x(Math.max(0, from))}
          height={Y(target - band) - Y(target + band)} fill="var(--id-color-success)" opacity=".17" />}
        <path data-command="" d={commandPath(step, from, to, x, Y)} fill="none" stroke={text} strokeWidth="1.2" opacity=".6" />
      </g>
      {!detail && inside(0, targetBefore) && x(0) - left > 46 && label(left, Y(targetBefore) - 9, text,
        (map && step.stimulus.kind === "resistance" ? "지령 " : "") + number(targetBefore, 3) + (unit === "1" ? "" : " " + unit))}
      {rows.map((r, i) => {
        const primary = r === latest;
        const color = primary ? blue : muted;
        const peak = x(r.peak_s * 1000);
        const at = r.settled_s * 1000;
        const sx = x(at);
        const settle = r.averages[Math.round(at / period)];
        const same = !primary && latest?.settled_s === r.settled_s;
        return <g key={r.caseId}>
          <g clipPath={cut}>
            <path data-curve={primary ? "primary" : "before"} d={traces[i].map((p, j) => (j ? "L" : "M") + x(p.t) + "," + Y(p.v)).join("")}
              fill="none" stroke={color} strokeWidth={primary ? 2 : 1.6}
              strokeDasharray={primary ? undefined : "5 4"} opacity={primary ? 1 : .8} />
            {dots && traces[i].map(p => <circle key={p.t} cx={x(p.t)} cy={Y(p.v)} r="2.2" fill="var(--id-color-surface)" stroke={color} strokeWidth="1.3" />)}
          </g>
          {!detail && inside(r.peak_s * 1000, r.peak) && <>
            <circle cx={peak} cy={Y(r.peak)} r={4} stroke="var(--id-color-surface)" fill={color} />
            {(primary || rows.length === 1) && label(peak, Y(r.peak) + (below ? 18 : -9), color, r.peak.toFixed(4) + (map && unit === "1" ? "" : " " + unit), peak > right - 100)}
          </>}
          {(!map || detail && primary) && r.settled_s != null && at >= from && at <= to && !same && <>
            <line x1={sx} x2={sx} y1={top} y2={bottom} stroke={color} strokeDasharray="3 4" />
            {inside(at + period / 2, settle) && <circle cx={x(at + period / 2)} cy={Y(settle)} r={3.5} fill={color} />}
            {label(sx, bottom - (primary ? 10 : 28), color, number(at, 4) + " ms", sx > right - 85 || !primary && sx > left + 85)}
          </>}
        </g>;
      })}
    </g>;
  }
  return <div {...props} className="litzsim-response-plot" style={{ position: "relative", flex: 1, minHeight: 325, borderTop: border }}>
    {width > 120 && <svg role="img" aria-label={map ? map.label + " 및 목표 대비 편차" : "출력의 주기 평균과 목표 대비 편차"} width={width} height={height}
      style={{ position: "absolute", inset: 0 }} fill={muted}>{graph(false)}{graph(true)}</svg>}
  </div>;
}
