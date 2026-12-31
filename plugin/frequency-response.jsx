import React from "react";
import { frequencyCurve } from "./frequency-response.js";
import { niceStep, ticks } from "./plot.js";
import { hertz } from "./response.js";
import { inks } from "./response-chart.jsx";

const left = 39, right = 307, muted = "var(--id-color-text-muted)", grid = "var(--id-color-border-subtle)";

function panel(points, key, top, height, x) {
  const values = points.map(p => p[key]).filter(Number.isFinite);
  if (!values.length) return null;
  const high = Math.max(...values);
  const low = key === "gain" ? Math.max(high - 80, Math.min(...values)) : Math.min(...values);
  const step = Math.max(1, niceStep(high - low, key === "gain" ? 4 : 2));
  const min = Math.floor(low / step) * step, max = Math.max(min + step, Math.ceil(high / step) * step);
  const y = v => top + height * (max - Math.max(min, v)) / (max - min);
  let move = true, path = "";
  for (const point of points) {
    const value = key === "gain" && point.gain_dB === -Infinity ? min : point[key];
    if (value === null) { move = true; continue; }
    path += (move ? "M" : "L") + x(point.frequency_Hz).toFixed(2) + " " + y(value).toFixed(2);
    move = false;
  }
  return <g>
    {ticks(min, max, step).map((v, i) => <g key={v}>
      <line x1={left} x2={right} y1={y(v)} y2={y(v)} stroke={grid} />
      {i % Math.ceil(13 * (max - min) / (step * height)) === 0 &&
        <text x={left - 4} y={y(v)} dominantBaseline="central" textAnchor="end">{v}</text>}
    </g>)}
    <path d={path} fill="none" stroke={inks[key]} strokeWidth="1.5" />
  </g>;
}

export function FrequencyResponse({ ratio, marks, note }) {
  const [cursor, setCursor] = React.useState(null);
  const { low, high, points, zero } = React.useMemo(() => frequencyCurve(ratio, marks), [ratio, marks]);
  const x = hz => left + (right - left) * (Math.log10(hz) - low) / (high - low);
  const labels = ticks(low, high, 1).filter(i => i === high || (i - low) % Math.ceil((high - low) / 4) === 0
    && high - i >= (high - low) / 5);
  const nearMark = marks.find(hz => Math.abs(x(hz) - cursor) <= 1);
  const selected = cursor === null ? null : nearMark ? points.find(p => p.frequency_Hz === nearMark) : points.reduce((best, p) =>
    !best || Math.abs(x(p.frequency_Hz) - cursor) < Math.abs(x(best.frequency_Hz) - cursor) ? p : best, null);
  const line = (hz, color, dash) => <line key={hz} x1={x(hz)} x2={x(hz)} y1="7" y2="124" stroke={color} strokeDasharray={dash} />;
  return <figure style={{ margin: 0, fontSize: "var(--font-size-xs)" }}>
    <figcaption style={{ display: "flex", alignItems: "center", gap: "var(--space-2)", height: 20, whiteSpace: "nowrap" }}>
      <strong>{selected ? hertz(selected.frequency_Hz) : "주파수 특성"}</strong>
      <span style={{ marginRight: "auto", color: muted }}>{note}</span>
      <span style={{ color: inks.gain }}>{selected ? (selected.gain_dB === -Infinity ? "−∞" : selected.gain_dB.toFixed(1)) + " dB" : "이득 (dB)"}</span>
      <span style={{ color: inks.phase }}>{selected ? selected.phase == null ? "—" : selected.phase.toFixed(1) + "°" : "위상 (°)"}</span>
    </figcaption>
    <svg role="img" aria-label="주파수 특성" viewBox="0 0 316 146" width="100%" height="146" style={{ display: "block", cursor: "crosshair" }}
      onPointerMove={e => setCursor(new DOMPoint(e.clientX, e.clientY).matrixTransform(e.currentTarget.getScreenCTM().inverse()).x)}
      onPointerLeave={() => setCursor(null)} fill={muted} fontSize="10">
      {labels.map(i => line(10 ** i, grid))}
      {labels.map(i => <text key={i} x={x(10 ** i)} y="141" textAnchor={i === low ? "start" : i === high ? "end" : "middle"}>{hertz(10 ** i)}</text>)}
      {[...new Set(marks)].map(hz => line(hz, muted, "3 3"))}
      {panel(points, "gain", 7, 65, x)}
      {panel(points, "phase", 84, 40, x)}
      {selected && line(selected.frequency_Hz, "currentColor")}
      {!points.some(p => p.measured) && <text x="158" y="70" textAnchor="middle">{zero ? "이득 0 · 위상 없음" : "응답을 계산할 수 없습니다"}</text>}
    </svg>
  </figure>;
}
