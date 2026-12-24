import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { call, root } from "./fixtures.mjs";
import { PART_HELP, helpPins, tileTitle } from "./part-help.js";
import katex from "./vendor/katex/katex.min.cjs";

test("every core part and terminal has help", async () => {
  const { parts } = await call("parts");
  assert.deepEqual(Object.keys(PART_HELP).sort(), parts.map(part => part.type).sort());
  for (const info of parts) {
    const { type } = info;
    const help = PART_HELP[type];
    const shown = helpPins(help, info).flatMap(([, pins]) => pins.map(pin => pin.name));
    assert.deepEqual(Object.keys(help.pins).sort(), shown.sort(), `${type} terminals`);
    const { lead = help.summary, formula = [], notes = [] } = help;
    for (const text of [help.summary, lead, ...formula.flat(), ...notes, ...Object.values(help.pins)]) assert.ok(text.trim(), type);
    for (const latex of formula.map(item => [item].flat().at(-1))) {
      assert.match(katex.renderToString(latex, { throwOnError: true, strict: "error" }), /<math /, `${type}: MathML for screen readers`);
    }
  }
});

test("each guide link names a heading of an existing guide", () => {
  for (const [type, { guide }] of Object.entries(PART_HELP).filter(([, help]) => help.guide)) {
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
  assert.deepEqual(shown("phaseShiftPwm"), [
    ["입력", ["frequency Hz", "phase °", "phase3, … °"]], ["출력", ["gateA", "gateB", "gateC", "gateD", "gateE, …"]],
  ], "one line for the legs after the second");
  const legs = Object.fromEntries([{ pins: {} }, PART_HELP.phaseShiftPwm].flatMap(help => helpPins(help, catalog.phaseShiftPwm))
    .flatMap(([, pins]) => pins.map(pin => [pin.name, pin.condition])));
  assert.deepEqual(["phase", "gateD", "phase3, …", "gateE, …", "phase3", "gateH", "gateI", "phase6"].map(pin => legs[pin]), [
    undefined, undefined, undefined, undefined, "레그 수가 3 이상일 때", "레그 수가 4 이상일 때", "레그 수가 5 이상일 때", "레그 수가 6일 때",
  ]);
  assert.deepEqual(shown("atan2"), [["입력", ["y", "x"]], ["출력", ["out rad"]]]);
  for (const type of ["sum", "multiply", "mathFunction", "and", "or", "xor"]) {
    assert.deepEqual(shown(type), [["입력", ["in1, in2, …"]], ["출력", ["out"]]], `${type}: one line for its inputs`);
  }
  const title = tileTitle({ type: "sin", label: "사인 (sin)" }, catalog.sin);
  assert.match(title, /^사인 \(sin\)\n입력 각도의 사인을 출력합니다\.\n입력 in: 각도 \[rad\]\n.*배치$/);
  assert.match(tileTitle({ type: "variableResistor", label: "가변저항" }, catalog.variableResistor), /\n입력 r: .+ \[Ω\]\n/);
  assert.match(tileTitle({ type: "subcircuit", definition: "Stage", label: "Stage" }, catalog.subcircuit), /^Stage\n.+\n.*배치$/, "a definition keeps its own name");
});

test("every core terminal falls in a named group and a conditional one says when it is there", async () => {
  const { parts } = await call("parts");
  const groups = Object.fromEntries(parts.map(part => [part.type, helpPins({ pins: {} }, part)]));
  for (const { type, pins } of parts) {
    assert.ok(groups[type].every(([, list]) => list.length), `${type}: empty group`);
    const listed = groups[type].flatMap(([, list]) => list);
    assert.deepEqual(listed.map(pin => pin.name).sort(), pins.map(pin => pin.name).sort(), type);
    for (const { name, enabledWhen } of pins) {
      const { condition } = listed.find(pin => pin.name === name);
      if (enabledWhen) assert.match(condition, /때$/, `${type}.${name}`);
      else assert.equal(condition, undefined, `${type}.${name}`);
    }
  }
  const names = type => groups[type].map(([label, list]) => [label, ...list.map(pin => pin.name)]);
  assert.deepEqual(names("nmos"), [["전기 단자", "d", "s"], ["입력", "g"]]);
  assert.deepEqual(names("currentSensor"), [["전기 단자", "p", "n"], ["출력", "out"]]);
  assert.deepEqual(names("resistor"), [["전기 단자", "p", "n"]]);
});
