import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { call, root } from "./fixtures.mjs";
import { PART_HELP, helpPins, tileTitle } from "./part-help.js";

// Kinds whose help is still to be written (#1025). Remove a kind when its help is added.
const NOT_WRITTEN = [
  "abcToAlphaBeta", "acInjection", "alphaBetaToAbc", "ammeter", "capacitor", "carrier", "comparator", "constant",
  "currentSensor", "dc", "digitalPwm", "diode", "divide", "dutyPwm", "gain", "ground", "idealTransformer",
  "inductor", "inputPort", "integrator", "label", "limiter", "mathFunction", "multiply", "nmos", "not", "outputPort",
  "pi", "port", "pwm", "ramp", "resistor", "sampler", "signalCurrent", "signalVoltage", "sine", "step", "subcircuit",
  "sum", "timedSwitch", "transferFunction", "variableResistor", "voltageProbe", "voltageSensor", "voltmeter",
];

test("every core part and terminal has help or is listed as not written", async () => {
  const { parts } = await call("parts");
  const written = Object.keys(PART_HELP);
  assert.deepEqual(written.filter(type => NOT_WRITTEN.includes(type)), [], "help exists, so remove it from NOT_WRITTEN");
  assert.deepEqual([...written, ...NOT_WRITTEN].sort(), parts.map(part => part.type).sort());
  for (const { type, pins } of parts.filter(part => written.includes(part.type))) {
    const help = PART_HELP[type];
    assert.deepEqual(Object.keys(help.pins).sort(), pins.map(pin => pin.name).sort(), `${type} terminals`);
    for (const text of [help.summary, ...help.formula, ...help.notes, ...Object.values(help.pins)]) assert.ok(text.trim(), type);
  }
});

test("each guide link names a heading of an existing guide", () => {
  for (const [type, { guide }] of Object.entries(PART_HELP)) {
    const [file, anchor] = guide.split("#");
    // GitHub drops punctuation and turns spaces into hyphens.
    const anchors = [...readFileSync(root + file, "utf8").matchAll(/^#+ (.+?)\r?$/gm)]
      .map(([, title]) => title.toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").replaceAll(" ", "-"));
    assert.ok(anchors.includes(anchor), `${type}: ${guide}`);
  }
});

test("help and the library tooltip show the core's units and terminal directions", async () => {
  const catalog = Object.fromEntries((await call("parts")).parts.map(part => [part.type, part]));
  const shown = type => helpPins(PART_HELP[type], catalog[type]).map(([side, pins]) =>
    [side, pins.map(({ name, unit }) => unit ? `${name} ${unit}` : name)]);
  assert.deepEqual(shown("phaseShiftPwm"),
    [["입력", ["frequency Hz", "phase °"]], ["출력", ["gateA", "gateB", "gateC", "gateD"]]]);
  assert.deepEqual(shown("atan2"), [["입력", ["y", "x"]], ["출력", ["out rad"]]]);
  const title = tileTitle({ type: "sin", label: "사인 (sin)" }, catalog.sin);
  assert.match(title, /^사인 \(sin\)\n입력 각도의 사인을 출력합니다\.\n입력 in: 각도, 단위 rad\n.*배치$/);
  assert.equal(tileTitle({ type: "resistor", label: "저항" }, catalog.resistor), "저항 — 누르면 빈 자리에, 끌면 놓은 자리에 배치");
});
