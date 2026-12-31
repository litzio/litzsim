import { niceStep, ticks } from "./plot.js";
import { curvePoints } from "./response.js";

// Core coefficients are in descending powers of s. Horner's rule at s = jω.
function polynomial(coefficients, w) {
  let re = 0, im = 0;
  for (const c of coefficients) [re, im] = [c - w * im, w * re];
  return { magnitude: Math.hypot(re, im), angle: Math.atan2(im, re) };
}

export function responseAt({ numerator, denominator }, frequency_Hz) {
  const w = 2 * Math.PI * frequency_Hz;
  const n = polynomial(numerator, w), d = polynomial(denominator, w);
  const angle = n.angle - d.angle;
  return {
    frequency_Hz,
    gain_dB: 20 * (Math.log10(n.magnitude) - Math.log10(d.magnitude)),
    phase_deg: n.magnitude && d.magnitude ? Math.atan2(Math.sin(angle), Math.cos(angle)) * 180 / Math.PI : null,
  };
}

// Leave room for three phase labels and up to four gain labels in the compact plot.
export function responseAxis(points, key) {
  const values = points.map(p => p[key]).filter(Number.isFinite);
  if (!values.length) return null;
  const high = Math.max(...values), low = Math.min(...values);
  const gain = key === "gain";
  const notch = gain && points.some(p => p.gain_dB === -Infinity);
  if (gain && !notch && high - low < 1e-10) {
    const labels = [-1, 0, 1].map(offset => Number((high + offset).toFixed(2)) || 0);
    return { min: labels[0], max: labels[2], labels };
  }
  const step = gain ? Math.max(1, niceStep(Math.min(80, high - low), 3))
    : [10, 15, 30, 45, 90, 180, 360].find(s => Math.ceil(high / s) - Math.floor(low / s) <= 2) ?? 720;
  let min = Math.floor(low / step) * step;
  let max = Math.ceil(high / step) * step;
  if (max - min < 2 * step) {
    if (high <= 0) min = max - 2 * step;
    else max = min + 2 * step;
  }
  // A notch can have no finite sample at its minimum. Clip before rounding ticks.
  if (gain && (max - min > 80 || notch)) {
    const top = Math.ceil(high / 20) * 20 || 0;
    return { min: top - 80, max: top, labels: [top - 80, top - 40, top] };
  }
  const labels = ticks(min, max, step);
  return { min, max, labels: labels.length > 4 ? labels.filter((_, i) => i % 2 === 0) : labels };
}

// Interpolate in plot coordinates (log frequency), breaking the path below the floor.
export function responsePath(points, key, min, x, y) {
  let path = "", previous;
  const draw = (command, px, value) => {
    path += command + px.toFixed(2) + " " + y(value).toFixed(2);
  };
  for (const point of points) {
    const value = key === "gain" && point.gain_dB === -Infinity ? min : point[key];
    if (value === null) { previous = null; continue; }
    const px = x(point.frequency_Hz);
    if (previous && (previous.value < min) !== (value < min)) {
      const fraction = (min - previous.value) / (value - previous.value);
      draw(value < min ? "L" : "M", previous.px + fraction * (px - previous.px), min);
    }
    if (value >= min) draw(previous ? "L" : "M", px, value);
    previous = { px, value };
  }
  return path;
}

// Equal magnitudes of the first and last nonzero terms, excluding roots at zero.
function cornerFrequencies({ numerator, denominator }) {
  const frequencies = [];
  for (const row of [numerator, denominator]) {
    const first = row.findIndex(Boolean), last = row.findLastIndex(Boolean);
    if (last <= first) continue;
    const decades = (Math.log10(Math.abs(row[last])) - Math.log10(Math.abs(row[first]))) / (last - first);
    frequencies.push(10 ** Math.max(-305, Math.min(305, decades)) / (2 * Math.PI));
  }
  return frequencies.length ? frequencies : [1000];
}

export function frequencyCurve(ratio, marks) {
  if (!marks.length) marks = cornerFrequencies(ratio);
  const low = Math.floor(Math.log10(Math.min(...marks))) - 1;
  const high = Math.ceil(Math.log10(Math.max(...marks))) + 1;
  const samples = new Set(marks);
  for (let i = 0; i <= 480; i++) samples.add(10 ** (low + (high - low) * i / 480));
  // Keep both sides of a narrow resonance even when it falls between pixels.
  for (const hz of marks) for (const offset of [1e-6, 1e-4, .001, .005]) {
    samples.add(hz * (1 - offset));
    samples.add(hz * (1 + offset));
  }
  const rows = [...samples].map(hz => responseAt(ratio, hz));
  const zero = ratio.numerator.every(c => c === 0);
  const points = zero ? [] : curvePoints({ rows });
  return { low, high, points, zero };
}
