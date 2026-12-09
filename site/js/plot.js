// Shared drawing helpers for the page's canvases. Data comes from site/data/*.json,
// which tools/site/build-data.mjs writes from real `litzsim` runs.

export const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
export const lang = document.documentElement.lang === "en" ? "en" : "ko";
export const dataUrl = name => new URL(`../data/${name}`, import.meta.url);

/** Undo the delta coding: t in seconds, v in channel units. */
export function unpack({ t, v }, tq, vq) {
  const time = new Float64Array(t.length), value = new Float32Array(v.length);
  let accT = 0, accV = 0;
  for (let i = 0; i < t.length; i++) {
    accT += t[i]; accV += v[i];
    time[i] = accT * tq; value[i] = accV / vq;
  }
  return { time, value };
}

/** Index of the first point at or after `t`. */
export function lowerBound(time, t) {
  let low = 0, high = time.length;
  while (low < high) { const mid = (low + high) >> 1; if (time[mid] < t) low = mid + 1; else high = mid; }
  return low;
}

/** A 1–2–5 step that gives about `count` divisions over `span`. */
export function niceStep(span, count) {
  const raw = span / count, power = 10 ** Math.floor(Math.log10(raw)), scaled = raw / power;
  return (scaled < 1.5 ? 1 : scaled < 3.5 ? 2 : scaled < 7.5 ? 5 : 10) * power;
}

const UNITS = [[1, "s"], [1e-3, "ms"], [1e-6, "µs"], [1e-9, "ns"]];
/** "20 ms", "500 µs": the largest unit that keeps the number at 1 or more. */
export function formatTime(seconds, digits = 3) {
  if (seconds === 0) return "0";
  const [scale, unit] = UNITS.find(([scale]) => Math.abs(seconds) >= scale * 0.9995) ?? UNITS.at(-1);
  return `${+(seconds / scale).toPrecision(digits)} ${unit}`;
}
/** Tick labels share one unit and just enough decimals to tell neighbours apart. */
export function tickFormatter(from, to, step) {
  const [scale, unit] = UNITS.find(([scale]) => Math.max(Math.abs(from), Math.abs(to)) >= scale * 0.9995) ?? UNITS.at(-1);
  const decimals = Math.max(0, Math.min(6, Math.ceil(-Math.log10(step / scale) - 1e-9)));
  return t => `${(t / scale).toFixed(decimals)} ${unit}`;
}

/** Size a canvas to its box at device resolution; calls `draw(ctx, width, height)` in CSS pixels. */
export function fitCanvas(canvas, draw) {
  const ctx = canvas.getContext("2d");
  let width = 0, height = 0;
  const resize = () => {
    const box = canvas.getBoundingClientRect();
    const ratio = Math.min(window.devicePixelRatio || 1, 2.5);
    width = box.width; height = box.height;
    canvas.width = Math.max(1, Math.round(width * ratio));
    canvas.height = Math.max(1, Math.round(height * ratio));
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    render();
  };
  const render = () => { if (width && height) draw(ctx, width, height); };
  new ResizeObserver(resize).observe(canvas);
  document.addEventListener("litzsim:theme", render);
  return render;
}

/** Colors and fonts come from the stylesheet so the canvases follow the theme. */
export function palette() {
  const style = getComputedStyle(document.documentElement);
  const read = name => style.getPropertyValue(name).trim();
  return {
    traces: [read("--trace-1"), read("--trace-2"), read("--trace-3")],
    text: read("--text"), muted: read("--muted"), faint: read("--faint"), line: read("--line"), line2: read("--line-2"),
    accent: read("--accent"), surface: read("--surface"), mono: read("--mono"), dark: style.colorScheme !== "light",
  };
}

/** Draw `time/value` between `from` and `to` as one polyline, like the waveform screen does. */
export function trace(ctx, { time, value }, from, to, x, y, color, { width = 1.2, glow = 0, until = Infinity } = {}) {
  const start = Math.max(0, lowerBound(time, from) - 1);
  ctx.beginPath();
  let drawn = false;
  for (let i = start; i < time.length; i++) {
    const t = time[i];
    if (t > until) break;
    const px = x(t), py = y(value[i]);
    if (drawn) ctx.lineTo(px, py); else { ctx.moveTo(px, py); drawn = true; }
    if (t > to) break;
  }
  ctx.lineWidth = width; ctx.lineJoin = "round"; ctx.strokeStyle = color;
  ctx.shadowColor = color; ctx.shadowBlur = glow;
  ctx.stroke();
  ctx.shadowBlur = 0;
}
