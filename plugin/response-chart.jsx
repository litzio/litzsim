import React, { useId, useState } from "react";
import { usePlot } from "./response-zoom.jsx";
import { formatSI } from "./parts.js";
import { autoRange, niceStep, tickLabels, ticks } from "./plot.js";
import { absoluteGain, gainFactor, gainTicks, curvePoints, hertz, isFlagged } from "./response.js";

const muted = "var(--id-color-text-muted)";
const text = "var(--id-color-text)";
const warning = "var(--id-color-warning)";
const surface = "var(--id-color-surface)";
const grid = "var(--id-color-border-subtle)";
export const inks = { gain: "var(--id-color-accent-blue)", phase: "color-mix(in srgb, var(--id-color-danger) 65%, var(--id-color-warning))" };
const units = { gain: " dB", phase: "°" };
const LEFT = 48, RIGHT = 14;

/** A small waveform of [seconds, value] samples in the card over an empty chart. */
export function Trace({ samples, from = 0, height = 52, zero = true }) {
  const shown = samples.filter(([t]) => t >= from);
  if (shown.length < 2) return null;
  const values = shown.map(([, v]) => v);
  let low = Math.min(...values), high = Math.max(...values);
  if (zero) [low, high] = [Math.min(0, low), Math.max(0, high)];
  const [start, end] = [zero ? 0 : shown[0][0], shown.at(-1)[0]];
  const y = v => 2 + (high - v) / (high - low || 1) * 46;
  return <svg aria-hidden="true" width="100%" height={height} viewBox="0 0 300 50" preserveAspectRatio="none" style={{ display: "block" }}>
    {zero && <path d={`M0 ${y(0)}H300`} stroke={grid} vectorEffect="non-scaling-stroke" />}
    <path d={shown.map(([t, v], i) => (i ? "L" : "M") + (t - start) / (end - start) * 300 + " " + y(v)).join("")}
      fill="none" stroke={inks.gain} strokeWidth="1.4" vectorEffect="non-scaling-stroke" />
  </svg>;
}

function frequencyLabels(from, to, x, zoomed) {
  if (zoomed && to / from < 4) {
    const labels = [];
    for (const hz of ticks(from, to, niceStep(to - from, 12)) ?? []) {
      if (!labels.length || x(hz) - x(labels.at(-1)) > 55) labels.push(hz);
    }
    return labels;
  }
  const labels = zoomed ? [] : [from, ...(to > from ? [to] : [])];
  if (to > from) for (let base = 10 ** Math.floor(Math.log10(from)); base <= to; base *= 10) {
    for (const m of [1, 2, 4, 7, 1.5, 3, 5]) {
      const hz = Number((base * m).toPrecision(3));
      if (hz > from && hz < to && labels.every(other => Math.abs(x(hz) - x(other)) > 50)) labels.push(hz);
    }
  }
  return labels.sort((a, b) => a - b);
}

/**
 * Gain over phase on one logarithmic axis. Only the axes are worked out here: every mark
 * is a core row or crossing. `prediction` draws over the measured points, `base` behind them.
 */
export function ResponseChart({ ui, abs, showGain, unit, range, result, base, baseLabel, prediction, margins, active, cursor, setCursor, openPoint, children }) {
  const clip = useId();
  const panels = [];
  const plot = usePlot(range, LEFT, RIGHT, panels);
  const { area, width, height, right } = plot;
  const [pointer, setPointer] = useState(0);
  const { settings, crossings = [], selection } = result;
  const loop = selection?.selected.loopGain;
  const points = curvePoints(result);
  const older = base ? beside(points, curvePoints(base)) : [];
  const ahead = prediction ? beside(points, curvePoints(prediction)) : [];
  const zoomed = range.view.some((v, i) => Math.abs(v - range.full[i]) > 1e-12);
  const [from, to] = zoomed ? range.view.map(v => 10 ** v) : [settings.from_Hz, settings.to_Hz];
  const bottom = height - 34, half = bottom / 2;
  const x = hz => LEFT + (right - LEFT) * (to > from ? Math.log(hz / from) / Math.log(to / from) : .5);
  const labels = width > 80 ? frequencyLabels(from, to, x, zoomed) : [];
  const limit = selection?.recommendedMax_Hz;
  const beyond = limit < to ? x(Math.max(limit, from)) : null;
  // The first curve covers the high band alone. Say what the gap on the left is.
  const waitingLow = active && points.length > 0 && points[0].frequency_Hz > from;
  const visible = p => x(p.frequency_Hz) >= LEFT - .01 && x(p.frequency_Hz) <= right + .01;
  const selected = !plot.dragging && points.find(p => p.id === cursor && visible(p));
  const doubtful = active ? [] : groups(points, p => p.measured && isFlagged(p));

  function nearest(event) {
    const px = event.clientX - area.current.getBoundingClientRect().left;
    let best = null, distance = Infinity;
    for (const p of points) {
      if (!visible(p)) continue;
      const d = Math.abs(x(p.frequency_Hz) - px);
      if (d < distance) [best, distance] = [p, d];
    }
    return { best, distance };
  }
  function move(event) {
    if (!points.length || plot.dragging || event.target.closest("[data-chart-card]")) return setCursor(null);
    setPointer(event.clientY - area.current.getBoundingClientRect().top);
    setCursor(nearest(event).best?.id ?? null);
  }
  function click(event) {
    const { best, distance } = nearest(event);
    if (plot.dragged.current || event.target.closest("[data-chart-card]") || active || !best || distance > 16 || !isFlagged(best)) return;
    openPoint(best, area.current.querySelector(`[data-point="${best.id}"]`));
  }

  function panel(key, index) {
    const top = half * index + 24, end = half * (index + 1) - 8;
    const color = inks[key];
    const m = margins?.[key];
    const list = [...points, ...older, ...ahead].map(p => [p[key], p[key]]);
    // The phase is drawn on from its first point, so it can cross the negative real axis a turn away from -180 degrees.
    const turn = phase => index ? -180 + 360 * Math.round((phase + 180) / 360) : 0;
    const reference = points.filter(p => p.measured).map(p => [turn(p[key]), Math.abs(p[key] - turn(p[key]))]).sort((a, b) => a[1] - b[1])[0]?.[0] ?? turn(-180);
    if (loop && points.length) list.push([reference, reference]);
    const axis = range.levels?.[index] ?? autoRange(list);
    panels[index] = { top, bottom: end, axis };
    const [low, high] = axis;
    const empty = !points.length;
    const y = value => top + (high - value) / (high - low) * (end - top);
    const room = Math.max(2, (end - top) / 26);
    const step = index && high - low >= 30 ? [15, 30, 45, 60, 90, 180, 360].find(s => (high - low) / s < room) ?? niceStep(high - low, room) : niceStep(high - low, room);
    const ratios = abs && !index && !empty ? gainTicks(low, high, room) : null;
    const levels = empty ? [] : ratios?.map(t => t.level) ?? ticks(low, high, step) ?? [];
    const names = ratios?.map(t => t.name) ?? (levels.length ? tickLabels(levels, step) : []);
    const path = rows => rows.map((p, i) => p[key] == null ? "" :
      (rows[i - 1]?.[key] == null ? "M" : "L") + x(p.frequency_Hz) + "," + y(p[key])).join("");
    const levelAt = hz => { const at = index ? between(points, hz) : null; return at?.measured ? turn(at.phase) : reference; };
    const turns = !loop || empty ? [] : !index ? [0] : [-2, -1, 0, 1, 2].map(k => -180 + 360 * k).filter(v => v >= low && v <= high);
    const checked = crossings.filter(c => c.kind === (index ? "phase" : "gain") && (c.range_Hz || c.frequency_Hz));
    return <g key={key} data-response={key}>
      <clipPath id={clip + index}><rect x={zoomed ? LEFT : LEFT - 5} y={top} width={right - LEFT + (zoomed ? 0 : 10)} height={end - top} /></clipPath>
      <text x={LEFT} y={top - 9} fill={color} fontWeight="650">{index ? "위상 (°)" : "이득"}</text>
      {!index && abs && unit && <text x={LEFT + 122} y={top - 9} fill={color} fontWeight="650">{unit}</text>}
      {beyond !== null && <>
        <rect x={beyond} y={top} width={right - beyond} height={end - top} fill={warning} opacity=".06" />
        <line x1={beyond} x2={beyond} y1={top} y2={end} stroke={warning} strokeDasharray="3 4" />
        {!index && <text x={right} y={top - 9} textAnchor="end" fill={warning}>△ 권장 대역 초과</text>}
      </>}
      {doubtful.map(([a, b]) => {
        const x0 = a ? (x(points[a - 1].frequency_Hz) + x(points[a].frequency_Hz)) / 2 : LEFT;
        const x1 = b < points.length - 1 ? (x(points[b].frequency_Hz) + x(points[b + 1].frequency_Hz)) / 2 : right;
        const start = Math.max(LEFT, x0), stop = Math.min(right, x1);
        if (start >= stop) return null;
        return <g key={a}>
          <rect x={start} y={top} width={stop - start} height={end - top} fill={warning} opacity=".09" />
          {!index && beyond === null && stop - start > 90 && <text x={stop - 6} y={top - 9} textAnchor="end" fill={warning} fontWeight="600">△ 믿기 어려움</text>}
        </g>;
      })}
      {labels.map(hz => <line key={hz} x1={x(hz)} x2={x(hz)} y1={top} y2={end} stroke={grid} />)}
      {levels.map((level, i) => <g key={level}>
        <text textAnchor="end" x={LEFT - 7} y={y(level) + 4} textLength={ratios && names[i].length > 5 ? LEFT - 10 : undefined} lengthAdjust="spacingAndGlyphs">{names[i]}</text>
        <line x1={LEFT} x2={right} y1={y(level)} y2={y(level)} stroke={grid} />
      </g>)}
      <rect x={LEFT} y={top} width={right - LEFT} height={end - top} stroke="var(--id-color-border)" fill="none" />
      <g clipPath={`url(#${clip + index})`}>
        {turns.map(v => <line key={v} x1={LEFT} x2={right} y1={y(v)} y2={y(v)} stroke={muted} strokeDasharray="4 4" />)}
        {older.length > 0 && <path data-curve="base" d={path(older)} fill="none" stroke={muted} strokeWidth="1.5" strokeDasharray="5 4" opacity=".75" />}
        <path data-curve="measured" d={path(points)} fill="none" stroke={color} strokeWidth={prediction ? 1.4 : 1.7}
          strokeDasharray={prediction ? "5 4" : undefined} opacity={prediction || active ? .6 : 1} />
        {prediction && <path data-curve="predicted" d={path(ahead)} fill="none" stroke={color} strokeWidth="1.8" />}
        <g opacity={prediction ? .4 : 1}>{points.map(p => {
          const flagged = !active && isFlagged(p);
          if (!p.measured && active) return null;
          const at = `translate(${x(p.frequency_Hz)} ${p.measured ? y(p[key]) : end - 6})`;
          return <g key={p.id ?? p.frequency_Hz} data-point={index ? undefined : p.id} transform={at}>
            {flagged || !p.measured
              ? <path d="M0 -5.5L5.2 4H-5.2Z" stroke={p.measured ? warning : "var(--id-color-danger)"} fill={surface} strokeWidth="1.5" />
              : <circle r={p.source === "grid" || !p.source ? 2.7 : 2.4} stroke={color} strokeWidth="1.4"
                fill={p.source === "grid" || !p.source ? surface : color} />}
          </g>;
        })}</g>
        {loop && !prediction && checked.map(c => {
          const [a, b] = c.range_Hz ?? [c.frequency_Hz, c.frequency_Hz];
          const level = y(levelAt(Math.sqrt(a * b)));
          const ink = c.reasons?.length ? warning : text, hollow = c.status === "estimated";
          return <g key={c.id} data-crossing={c.id} data-status={c.status} fill={hollow ? surface : ink}>
            {c.range_Hz && <path d={`M${x(a)} ${level}H${x(b)}M${x(a)} ${level - 5}v10M${x(b)} ${level - 5}v10`} stroke={text} strokeWidth="2" />}
            <path d="M0 -5L5 0L0 5L-5 0Z" stroke={hollow ? ink : surface} transform={`translate(${x(Math.sqrt(a * b))} ${level})`} />
          </g>;
        })}
      </g>
      {loop && !prediction && arrow(m, key, turn, y, [top, end])}
      {selected && <line x1={x(selected.frequency_Hz)} x2={x(selected.frequency_Hz)} y1={top} y2={end} stroke={muted} strokeDasharray="3 3" />}
      {waitingLow && <text x={(LEFT + Math.min(right, x(points[0].frequency_Hz))) / 2} y={(top + end) / 2} textAnchor="middle">저주파 측정 중</text>}
    </g>;
  }

  // From the axis the margin is measured against to the point the core read it at.
  function arrow(m, key, turn, y, [top, end]) {
    // The core estimates gain margin before adding samples that verify individual crossings.
    const estimated = m?.status === "estimated";
    const curve = estimated && key === "gain" ? points.filter(p => p.source === "grid" || p.source === "turn") : points;
    const point = estimated ? between(curve, m.frequency) : points.find(p => p.id === m?.crossing?.marginPointId);
    if (!point?.measured || !Number.isFinite(m.value)) return null;
    const foot = turn(point.phase), tip = point[key];
    const [ay, by] = [y(foot), y(tip)];
    if ([ay, by].some(v => v < top - 1 || v > end + 1)) return null;
    if (!visible(point)) return null;
    const ax = x(point.frequency_Hz);
    const head = Math.sign(by - ay) * Math.min(5, Math.abs(by - ay) / 2);
    const tight = Math.abs(by - ay) < 40, flip = ax > right - (tight ? 60 : 80);
    return <g fill={inks[key]} data-margin={key}>
      <path d={`M${ax} ${ay}V${by}`} stroke={inks[key]} strokeWidth="1.6" />
      <path d={`M${ax} ${ay}l-4 ${head}h8Z M${ax} ${by}l-4 ${-head}h8Z`} />
      <text x={ax + (flip ? -8 : 8)} y={tight ? Math.min(ay, by) - 9 : (ay + by) / 2 + 4} textAnchor={flip ? "end" : "start"}
        stroke={surface} strokeWidth="4" paintOrder="stroke" fontWeight="650">{abs && key === "gain" ? gainFactor(m.value) : m.value.toFixed(1) + units[key]}</text>
    </g>;
  }

  const legend = [
    older.length && "┄ 이전" + (baseLabel ? " · " + baseLabel : ""), prediction ? "┄ 측정  ━ 예상" : points.length && "○ 측정점",
    !prediction && points.some(p => p.source && p.source !== "grid") && "● 추가 측정점",
    loop && !prediction && crossings.some(c => c.status === "confirmed" || c.status === "range") && "◆ 교차",
    loop && !prediction && crossings.some(c => c.status === "estimated") && "◇ 교차 · 점 사이 계산",
  ].filter(Boolean).join("   ");
  const guide = selected && x(selected.frequency_Hz);
  const other = selected && (prediction ? ahead : older).find(p => p.frequency_Hz === selected.frequency_Hz);
  const gain = p => p.gain.toFixed(2) + " dB · " + absoluteGain(p.gain) + (unit ? " " + unit : "");
  return <div {...plot.props} className="litzsim-response-chart litzsim-response-plot" onPointerMove={move} onPointerLeave={() => setCursor(null)} onClick={click}>
    {width > 80 && <svg width={width} height={height} fill={muted} role="img" aria-label="이득과 위상">
      {["gain", "phase"].map(panel)}
      {labels.map(hz => <text key={hz} x={x(hz)} y={bottom + 8} textAnchor="middle">{formatSI(hz, { digits: zoomed ? 5 : 3 })}</text>)}
      <text x={LEFT} y={height - 6} xmlSpace="preserve">{legend}</text>
      <text x={right} y={height - 6} textAnchor="end">{width > 480 || !legend ? "주파수 (Hz) · 로그" : "Hz"}</text>
    </svg>}
    <span role="group" aria-label="이득 표시" className="litzsim-response-segments" data-chart-card="" style={{ left: LEFT + 32 }}
      onFocus={() => setCursor(null)}>
      {["dB", "abs"].map(value => <ui.Button key={value} size="sm" variant="ghost" aria-pressed={abs === (value === "abs")}
        onClick={() => showGain(value)}>{value}</ui.Button>)}
    </span>
    {children}
    {selected && <div role="tooltip" className="litzsim-response-tip" style={{
      left: guide, top: pointer,
      transform: `translate(clamp(${-guide}px, ${guide < width / 2 ? "10px" : "calc(-100% - 10px)"}, calc(${width - guide}px - 100%)), min(10px, calc(${height - pointer}px - 100%)))` }}>
      <b>{hertz(selected.frequency_Hz)}</b>
      {selected.measured ? <>
        <div style={{ color: inks.gain }}>이득　{gain(selected)}</div>
        <div style={{ color: inks.phase }}>위상　{selected.phase.toFixed(1)}°</div>
      </> : <div>측정하지 못함</div>}
      {other?.measured && <div>{prediction ? "예상" : "이전"}　{gain(other)} · {other.phase.toFixed(1)}°</div>}
      {!active && isFlagged(selected) && <div style={{ color: warning }}>△ 눌러서 이유 보기</div>}
    </div>}
  </div>;
}

/** A curve compared with `points`, moved by whole turns to start next to them. Each one alone starts at its own first phase. */
function beside(points, curve) {
  const from = points.find(p => p.measured);
  const [near] = curve.filter(p => p.measured).sort((a, b) => Math.abs(Math.log(a.frequency_Hz / from?.frequency_Hz)) - Math.abs(Math.log(b.frequency_Hz / from?.frequency_Hz)));
  const turns = from && near ? Math.round((from.phase - near.phase) / 360) : 0;
  return turns ? curve.map(p => p.measured ? { ...p, phase: p.phase + 360 * turns } : p) : curve;
}

// Where the supplied curve passes a frequency the core estimated a crossing at.
function between(points, hz) {
  const i = points.findIndex(p => p.frequency_Hz >= hz);
  const [a, b] = [points[i - 1], points[i]];
  if (!a?.measured || !b?.measured) return null;
  const part = Math.log(hz / a.frequency_Hz) / Math.log(b.frequency_Hz / a.frequency_Hz);
  return { frequency_Hz: hz, measured: true,
    gain: a.gain + (b.gain - a.gain) * part, phase: a.phase + (b.phase - a.phase) * part };
}

// Runs of neighbouring points that `test` holds for, as [first, last] indexes.
function groups(points, test) {
  const runs = [];
  points.forEach((p, i) => {
    if (!test(p)) return;
    if (runs.at(-1)?.[1] === i - 1) runs.at(-1)[1] = i;
    else runs.push([i, i]);
  });
  return runs;
}
