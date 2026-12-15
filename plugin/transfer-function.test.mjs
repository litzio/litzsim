import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import katex from "./vendor/katex/katex.min.cjs";
import {
  coefficientSlots, expandedExpressionLatex, presetCoefficients, slotCoefficients, symbolicTransferLatex, transferLatex, transferParameterOps,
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
  }), { numerator: [10_000, -100e-6], denominator: [1, 0, 0.001, 0] });
  assert.deepEqual(slotCoefficients({
    numerator: ["", "", "", ""], denominator: ["", "", "1", ""],
  }), { numerator: [0], denominator: [1, 0] });
  assert.deepEqual(slotCoefficients({ numerator: ["", "", "", "100u"], denominator: ["", "", "1", "w_c"] },
    { numerator: ["100u"] }), { numerator: ["100u"], denominator: [1, "w_c"] });
  assert.deepEqual(slotCoefficients({ numerator: ["", "", "", "MAX(1KHz, 2**3)"],
    denominator: ["", "", "1", "12.5kOhm"] }),
  { numerator: ["MAX(1KHz, 2**3)"], denominator: [1, "12.5kOhm"] });
});

test("legacy SI numbers keep their numeric values and leading 0k leaves the denominator order unchanged", () => {
  const { parts } = JSON.parse(readFileSync(new URL("../examples/buck-transfer-function.litzsim", import.meta.url)));
  const source = parts.TF1.parameters;
  const denominator = coefficientSlots(source.denominator);
  assert.equal(denominator[0], "");
  denominator[0] = "0k";
  const numerator = coefficientSlots(source.numerator);
  assert.deepEqual(slotCoefficients({ numerator, denominator }, source).denominator, source.denominator);
  numerator[3] = "4.7k";
  assert.equal(slotCoefficients({ numerator, denominator }, source).numerator.at(-1), 4700);
  denominator[0] = "0*w_c";
  assert.equal(slotCoefficients({ numerator, denominator }, source).denominator[0], "0*w_c");
});

test("symbolic LaTeX renders escaped names and groups composite powers without evaluating the AST", () => {
  const name = { kind: "name", name: "w_c" };
  const number = literal => ({ kind: "number", literal });
  const binary = (operator, left, right) => ({ kind: "binary", operator, left, right });
  const syntax = { expression: [number("1e-3"), number("2"), binary("^", 0, 1),
    { kind: "s" }, name, binary("+", 3, 4), binary("/", 2, 5)] };
  const tf = { syntax: { expression: [number("1"), number("0"),
    { kind: "tf", numerator: [0], denominator: [0, 1] }] }, numerator: [1], denominator: [1, 0] };
  assert.match(katex.renderToString(symbolicTransferLatex(tf)), /tf/);
  // Compact source graphs can describe a much larger tree than the table can display.
  const variables = { w_c: { kind: "transfer", syntax: tf.syntax.expression } };
  for (let i = 0; i < 24; i++) {
    const ref = { kind: "name", name: i ? "G" + (i - 1) : "w_c" };
    variables["G" + i] = { kind: "transfer", syntax: [ref, ref, binary("+", 0, 1)] };
  }
  assert.match(expandedExpressionLatex(variables.G0.syntax, variables), /tf.*tf/);
  assert.equal(expandedExpressionLatex(variables.G23.syntax, variables), null);
  const expression = symbolicTransferLatex({ syntax });
  assert.match(expression, /\\left\(1\\times 10\^\{-3\}\\right\)\^\{2\}/);
  assert.match(expression, /\\mathrm\{w\\_c\}/);
  assert.match(katex.renderToString(expression), /<mfrac>/);
  const coefficients = symbolicTransferLatex({
    source: { numerator: ["w_c"], denominator: [1, "100u"] },
    syntax: { numerator: [[name]], denominator: [[number("1")], [number("100u")]] },
  });
  assert.match(katex.renderToString(coefficients), /<mfrac>/);
  assert.match(coefficients, /100\\mathrm\{u\}/);
  assert.throws(() => symbolicTransferLatex({ syntax: { expression: [{ ...name, name: "x}\\href" }] } }), /name/);
  assert.throws(() => symbolicTransferLatex({ syntax: { expression: [{ kind: "raw" }] } }), /node/);
});

test("KaTeX renders pi coefficients immediately before s and its powers", () => {
  const one = [{ kind: "number", literal: "1" }];
  for (const power of [1, 2]) {
    const zeros = Array(power - 1).fill(0);
    const latex = symbolicTransferLatex({
      source: { numerator: [1], denominator: ["pi", ...zeros, 1] },
      syntax: { numerator: [one], denominator: [[{ kind: "pi" }], ...zeros.map(() => [{ kind: "number", literal: "0" }]), one] },
    });
    assert.match(katex.renderToString(latex), /<mfrac>/);
  }
});

test("KaTeX renders nested function calls and unit suffixes supplied by the core", () => {
  const syntax = { expression: [
    { kind: "number", literal: "1e-2KHz" },
    { kind: "number", literal: "4V" },
    { kind: "call", name: "sqrt", arguments: [1] },
    { kind: "call", name: "MAX", arguments: [0, 2] },
  ] };
  const latex = symbolicTransferLatex({ syntax });
  assert.match(latex, /\\operatorname\{MAX\}\\left\(1\\times 10\^\{-2\}\\mathrm\{KHz\}, \\sqrt\{4\\mathrm\{V\}\}\\right\)/);
  assert.doesNotMatch(katex.renderToString(latex), /katex-error/);
  assert.throws(() => symbolicTransferLatex({ syntax: {
    expression: [{ kind: "call", name: "sin", arguments: [1] }],
  } }), /child/);
});

test("every editable transfer input marks drafts for the disk refresh guard", () => {
  const panel = readFileSync(new URL("./transfer-function-panel.jsx", import.meta.url), "utf8");
  for (const [input] of panel.matchAll(/<(?:ui\.Input|input)\b[\s\S]*?\/>/g)) {
    if (!input.includes("readOnly")) assert.match(input, /data-circuit-draft=\{[^}]+\}/, input);
  }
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

test("compact transfer formulas separate SI prefixes from s powers", () => {
  const source = { numerator: [93.62055e-6, 0.002, 1], denominator: [2e3, 2, 1, 0.005] };
  const syntax = Object.fromEntries(Object.entries(source).map(([key, values]) =>
    [key, values.map(value => [{ kind: "number", literal: String(value) }])]));
  const options = { compact: true };
  for (const latex of [transferLatex(source, options), symbolicTransferLatex({ source, syntax }, options)]) {
    assert.match(latex, /93\.6206\\,\{\\mu\}\\cdot +s\^\{2\}/);
    assert.match(latex, /2\\,\\mathrm\{m\}\\cdot +s/);
    assert.match(latex, /2\\,\\mathrm\{k\}\\cdot +s\^\{3\} \+ 2 *s\^\{2\} \+ +s \+ 5\\,\\mathrm\{m\}/);
    assert.match(katex.renderToString(latex), /<mfrac>/);
  }
});

test("transfer edits send only the changed originals and switch modes atomically", () => {
  const arrays = { numerator: ["w_c"], denominator: [1, "w_c"] };
  const expression = { expression: "w_c/(s+w_c)" };
  const set = (key, value) => ({ op: "setParameter", id: "TF1", key, value });
  assert.deepEqual(transferParameterOps("TF1", arrays, expression), [set("expression", expression.expression)]);
  assert.deepEqual(transferParameterOps("TF1", expression, arrays), [
    set("numerator", arrays.numerator), set("denominator", arrays.denominator),
  ]);
  assert.deepEqual(transferParameterOps("TF1", arrays, arrays), []);
});
