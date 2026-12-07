import assert from "node:assert/strict";
import { test } from "node:test";
import katex from "./vendor/katex/katex.min.cjs";
import {
  coefficientSlots, expressionCoefficients, presetCoefficients, slotCoefficients, transferLatex, transferParameterOps,
} from "./transfer-function.js";

const evaluate = (row, s) => row.reduce((value, coefficient) => value * s + coefficient, 0);
function agrees({ numerator, denominator }, reference) {
  for (const s of [1, 150, 750, 10_000]) {
    const actual = evaluate(numerator, s) / evaluate(denominator, s);
    const expected = reference(s);
    assert.ok(Math.abs(actual - expected) <= Math.abs(expected) * 1e-12, `s=${s}: ${actual} vs ${expected}`);
  }
}

test("first-order LPF reproduces its gain and cutoff formula", () => {
  agrees(presetCoefficients("lpf1", ["2", "1k"]), s => 2 / (1 + s / (2000 * Math.PI)));
});

test("second-order LPF includes the requested damping", () => {
  agrees(presetCoefficients("lpf2", ["-2", "50", "0.7"]), s => {
    const normalized = s / (100 * Math.PI);
    return -2 / (1 + 1.4 * normalized + normalized ** 2);
  });
});

test("lead-lag places the zero and pole, with the optional Type II origin pole", () => {
  const reference = s => 3 * (1 + s / (200 * Math.PI)) / (1 + s / (2000 * Math.PI));
  agrees(presetCoefficients("leadLag", ["3", "100", "1k"]), reference);
  agrees(presetCoefficients("leadLag", ["3", "100", "1k"], true), s => reference(s) / s);
});

test("PR sums the proportional and damped resonant branches", () => {
  agrees(presetCoefficients("pr", ["2", "8", "60", "5"]), s =>
    2 + 80 * s / (s ** 2 + 10 * s + (120 * Math.PI) ** 2));
  assert.throws(() => presetCoefficients("pr", ["2", "8", "0", "5"]), /f₀/);
  assert.throws(() => presetCoefficients("lpf2", ["2", "60", "-1"]), /ζ/);
  assert.throws(() => presetCoefficients("lpf1", ["oops", "60"]), /K/);
});

test("four fraction slots preserve powers, SI prefixes and stored precision", () => {
  assert.deepEqual(coefficientSlots([Math.PI, 0, 1]), ["", String(Math.PI), "0", "1"]);
  assert.deepEqual(slotCoefficients({
    numerator: ["", "0", "10k", "-100u"],
    denominator: ["1", "", "1e-3", "0"],
  }), { numerator: [10_000, -100 * 1e-6], denominator: [1, 0, 0.001, 0] });
  assert.deepEqual(slotCoefficients({
    numerator: ["", "", "", ""], denominator: ["", "", "1", ""],
  }), { numerator: [0], denominator: [1, 0] });
  assert.throws(() => slotCoefficients({ numerator: ["4k"], denominator: ["", "oops", "1"] }), /유한/);
});

test("s-expressions handle scientific notation, pi, parentheses, precedence and expansion", () => {
  assert.deepEqual(expressionCoefficients("(1 + 1e-3*s) / (1e-6*s^2 + 1e-3*s + 1)"), {
    numerator: [1e-3, 1], denominator: [1e-6, 1e-3, 1],
  });
  assert.deepEqual(expressionCoefficients(" 10 / (1 + s/(2*pi*1000)) "), {
    numerator: [10], denominator: [1 / (2 * Math.PI * 1000), 1],
  });
  assert.deepEqual(expressionCoefficients("((-s^2 + (-s)^2 + 2^3 / 4) / ((s+1)^2*(s-1)))"), {
    numerator: [2], denominator: [1, 1, -1, -1],
  });
  assert.deepEqual(expressionCoefficients("(1e+3 / 2^(-1)) / s"), { numerator: [2000], denominator: [1, 0] });
});

test("s-expressions reject invalid denominators, improper fractions and unsupported syntax", () => {
  for (const [input, message] of [
    ["1/(s-s)", /분모는 0/], ["1/2", /1차 이상/], ["1/(s^4+1)", /3차/], ["1/(s^3*s)", /3차/],
    ["s^3/(s+1)", /분자 차수/], ["s/s^(-1)", /정수/], ["(s/(s+1))/(s+2)", /상수/],
    ["1/(s/0)", /상수/], ["1/(s/1e999+1)", /유한/], ["alert(1)/s", /분자/], ["1/s junk", /분자/],
  ]) assert.throws(() => expressionCoefficients(input), message, input);
});

test("LaTeX omits zeros, preserves signs and scientific notation, and renders with KaTeX", () => {
  const latex = transferLatex({ numerator: [-1, 0, 2e-9, -5], denominator: [1, 0, 0, 0] });
  assert.equal(latex, String.raw`H(s) = \frac{-s^{3} + 2\times 10^{-9}s - 5}{s^{3}}`);
  assert.equal(transferLatex({ numerator: [0, 0], denominator: [1, 2] }), String.raw`H(s) = \frac{0}{s + 2}`);
  assert.equal(transferLatex({ numerator: [1e21], denominator: [-2, 0] }), String.raw`H(s) = \frac{1\times 10^{21}}{-2s}`);
  const html = katex.renderToString(latex, { displayMode: true });
  assert.match(html, /class="katex-display"/);
  assert.match(html, /class="frac-line"/);
  assert.match(html, /<mfrac>/);
  assert.match(html, /<msup>/);
  assert.doesNotMatch(html, /katex-error/);
});

test("batch orders setParameter for increasing and decreasing degree and skips unchanged values", () => {
  const low = { numerator: [1], denominator: [1, 1] };
  const high = { numerator: [2, 0, 3], denominator: [1, 1, 1] };
  const set = (key, value) => ({ op: "setParameter", id: "TF1", key, value });
  assert.deepEqual(transferParameterOps("TF1", low, high), [
    set("denominator", high.denominator), set("numerator", high.numerator),
  ]);
  assert.deepEqual(transferParameterOps("TF1", high, low), [
    set("numerator", low.numerator), set("denominator", low.denominator),
  ]);
  assert.deepEqual(transferParameterOps("TF1", low, low), []);
  const tinyLead = { numerator: [1e100, 0], denominator: [1e-200, 1e-200] };
  const widerNumerator = { numerator: [1e250], denominator: [1, 1e250] };
  assert.deepEqual(transferParameterOps("TF1", tinyLead, widerNumerator), [
    set("numerator", [0]), set("denominator", widerNumerator.denominator), set("numerator", widerNumerator.numerator),
  ]);
});
