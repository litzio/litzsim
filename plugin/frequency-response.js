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

export function frequencyCurve(ratio, marks) {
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
