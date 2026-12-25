import assert from "node:assert/strict";
import { test } from "node:test";
import { blockClockFields, clockFollowers, clockTargetChoices, clockTargetName, clockTargetOptions, clockTargetsKept, NEW_CLOCK_INPUT, unusedClockInput } from "./clock-inputs.js";
import { apply, call, root, send } from "./fixtures.mjs";
import { coreCall } from "./rules.js";
import { clockFields } from "./value-fields.js";

const core = coreCall((operation, input) => send(operation, input));

test("clock targets read as names on the drawing or as the block's clock input", () => {
  assert.deepEqual(clockTargetOptions(["PWM", "X2/Y/PWM", "@sync"]).map(({ label }) => label),
    ["PWM", "X2/Y/PWM (X2/Y 블록 안)", "블록의 시계 입력 sync"]);
  assert.equal(clockTargetName(undefined), undefined);
  assert.equal(unusedClockInput({ sync: {}, sync3: {} }), "sync2");
});

test("a clock input without a usable PWM says why in its own field", () => {
  const problems = [[null, ["PWM"]], ["X2/PWM", ["PWM"]], [null, []], ["PWM", ["PWM"]]].map(([reference, references]) =>
    blockClockFields({ clockInputs: [{ name: "sync", consumers: ["ZOH"], reference, references }] })[0].problem);
  assert.match(problems[0], /PWM을 고르세요/);
  assert.match(problems[1], /^X2\/PWM.*다른 PWM/);
  assert.match(problems[2], /PWM을 먼저 놓으세요/);
  assert.equal(problems[3], undefined);
  assert.deepEqual(blockClockFields({}), []);
});

test("a PWM picked from an older list is refused only when parts changed since", () => {
  const parts = { ZOH: { parameters: { soc: { mode: "pwm", pwm: "PWM", position: 0 } } }, X1: {} };
  const edited = { receipt: { created: [], deleted: [], renamed: {} } };
  const renamed = { receipt: { created: [], deleted: [], renamed: { PWM: "PWM1" } } };
  const pick = [{ op: "setParameter", id: "ZOH", key: "soc", value: { mode: "pwm", pwm: "PWM1", position: 0 } }];
  const move = [{ op: "setParameter", id: "ZOH", key: "soc", value: { mode: "pwm", pwm: "PWM", position: 0.5 } }];
  const follow = [{ op: "setClockInput", id: "X1", input: "sync", pwm: "PWM" }];
  assert.equal(clockTargetsKept(pick, parts, [edited]), true);
  assert.equal(clockTargetsKept(pick, parts, [edited, renamed]), false);
  assert.equal(clockTargetsKept(follow, parts, [renamed]), false);
  assert.equal(clockTargetsKept(move, parts, [renamed]), true);
});

test("the core lists the PWMs of the right kind for a paste, a placed block and every block of a new clock input", async () => {
  let opened = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  opened = await apply(opened, [
    { op: "createSubcircuit", ids: ["PI_I", "ZOH_I"], name: "Loop" },
    { op: "createSubcircuit", ids: ["PWM"], name: "Clock" },
    { op: "add", type: "digitalPwm", grid: [60, 60] },
    { op: "add", type: "pwm", grid: [60, 70] },
    { op: "createSubcircuit", ids: ["X1"], name: "Outer" },
  ]);
  const { document } = opened;
  const request = { document, expectedRevision: opened.revision };
  const outer = Object.keys(document.parts).find(id => document.parts[id].definition === "Outer");
  assert.deepEqual(clockFollowers((await call("inspect", { document, only: "instances" })).instances, "Loop", "sync"),
    [{ path: `${outer}/X1`, pwm: "X2/PWM" }]);

  const { text } = await call("copy", { document, partIds: ["ZOH_V"], documentId: "here" });
  assert.deepEqual([...await clockTargetChoices(["X2/PWM"], clocks => core("paste", { ...request, text, documentId: "there", clocks }))],
    [["X2/PWM", ["PWM1", "X2/PWM"]]]);
  const add = clockInputs => core("apply", { ...request, ops: [{ op: "add", type: "subcircuit", definition: "Loop", grid: [80, 80], clockInputs }] });
  assert.deepEqual((await clockTargetChoices(["sync"], add)).get("sync"), ["PWM1", "X2/PWM"]);

  // Blocks on two sheets: each row gets what its own sheet can follow.
  opened = await apply(opened, [{ op: "add", type: "subcircuit", definition: "Loop", grid: [80, 80], clockInputs: { sync: "PWM1" } }]);
  const set = { op: "setParameter", id: "ZOH_I", key: "soc", value: { mode: "onCenter", pwm: "@sync2" } };
  const inLoop = ops => core("apply", { document: opened.document, expectedRevision: opened.revision, in: "Loop", ops });
  const missing = await inLoop([set]).catch(error => error);
  assert.equal(missing.reason, "missingClockInput");
  assert.equal(missing.uses.length, 2);
  const withBlocks = blocks => inLoop([set, { op: "assignClockInput", input: "sync2", blocks }]);
  const choices = await clockTargetChoices(missing.uses, withBlocks);
  assert.deepEqual(missing.uses.map(path => choices.get(path)), missing.uses.map(path => path.startsWith("/subcircuits/") ? ["@sync"] : ["PWM1", "X2/PWM"]));
  await withBlocks(Object.fromEntries([...choices].map(([path, [first]]) => [path, first])));
  // Another refusal is not mistaken for an answer.
  await assert.rejects(clockTargetChoices(["nope"], clockInputs => core("apply", { ...request,
    ops: [{ op: "add", type: "subcircuit", definition: "Loop", grid: [80, 80], clockInputs }] })), { reason: "unknownClockInput" });
});

test("a definition without a PWM can still start following one through a new clock input", () => {
  const property = { key: "soc", required: true, modes: [{ mode: "fixed" }], newInputModes: ["pwm", "pwmSoc"], clock: { mode: "fixed", frequency_Hz: 1e5, phase_deg: 0 } };
  const [timing] = clockFields(property, undefined, true);
  assert.deepEqual(timing.options.map(({ value }) => value), ["fixed", "pwm", "pwmSoc"]);
  assert.equal(timing.startsInput("pwmSoc")({ [property.key]: property.clock }).mode, "pwmSoc");
  assert.equal(timing.startsInput("fixed"), false);
  assert.deepEqual(clockFields(property)[0].options.map(({ value }) => value), ["fixed"]);
  const followed = { ...property, modes: [{ mode: "pwmSoc", references: ["@sync"] }], clock: { mode: "pwmSoc", pwm: "@sync" } };
  const pwm = clockFields(followed, undefined, true).find(({ name }) => name === "pwm");
  assert.deepEqual(pwm.options.map(({ value }) => value), ["@sync", NEW_CLOCK_INPUT]);
  assert.equal(pwm.startsInput(NEW_CLOCK_INPUT)({ [followed.key]: followed.clock }), followed.clock);
});

test("only a sampler's fixed clock takes expressions", () => {
  const scalars = (key, clock) => clockFields({ key, clock, modes: [] }).filter(({ scalar }) => scalar).map(({ name }) => name);
  const fixed = { mode: "fixed", frequency_Hz: "fsw", phase_deg: 0 };
  assert.deepEqual(scalars("soc", fixed), ["frequency_Hz", "phase_deg"]);
  assert.deepEqual(scalars("sampleClock", fixed), []);
  assert.deepEqual(scalars("soc", { mode: "pwm", pwm: "PWM", position: 0 }), []);
});

test("a clock edit made while another is pending keeps what the other changed", () => {
  const modes = ["fixed", "pwm", "onCenter", "offCenter"].map(mode => ({ mode, ...mode !== "fixed" && { references: ["PWM", "PWM2"] } }));
  modes.push({ mode: "pwmSoc", references: ["DPWM"] });
  const clocks = [{ mode: "fixed", frequency_Hz: 1e4, phase_deg: 0 }, { mode: "pwm", pwm: "PWM", position: 0 },
    { mode: "onCenter", pwm: "PWM" }, { mode: "pwmSoc", pwm: "DPWM" }];
  const edits = { soc: ["fixed", "pwm", "pwmSoc"], frequency_Hz: [2e4, "fsw"], phase_deg: [90, "360/4"], pwm: ["PWM2", NEW_CLOCK_INPUT],
    mode: ["pwm", "onCenter", "offCenter"], position: [0.37] };
  const outcomes = {};
  for (const clock of clocks) {
    const fields = clockFields({ key: "soc", clock, modes, newInputModes: [] }, undefined, true);
    // What the panel shows stays the same while the edits run one after another on the newest value.
    const run = (field, next, soc) => {
      const start = field.startsInput?.(next);
      if (start) return { ...start({ soc }), pwm: "@sync2" };
      return field.read({ soc }) === next ? soc : field.operations(next, { soc }, "ZOH1")[0].value;
    };
    for (const first of fields) for (const a of edits[first.name]) for (const second of fields) for (const b of edits[second.name]) {
      if (first === second || a === first.value || b === second.value) continue;
      const pending = run(first, a, clock);
      let result;
      try {
        result = run(second, b, pending);
      } catch (error) {
        assert.match(error.message, /시계 설정이 바뀌었습니다/);
      }
      const title = `${JSON.stringify(clock)}: ${first.name}=${a}, ${second.name}=${b}`;
      const pair = `${first.name} > ${second.name}`;
      (outcomes[pair] ??= new Set()).add(result ? "kept" : "refused");
      if (!result) continue;
      const changed = Object.keys(pending).filter(entry => pending[entry] !== clock[entry]);
      const chosen = second.name === "soc" ? "mode" : second.name;
      for (const entry of changed) {
        if (entry === chosen) continue;
        // Only a mode that has no such entry, or does not allow this PWM, may drop it.
        const allowed = Object.hasOwn(result, entry) && (entry !== "pwm" || pending.pwm.startsWith("@")
          || modes.find(({ mode }) => mode === result.mode).references.includes(pending.pwm));
        if (allowed) assert.equal(result[entry], pending[entry], title);
        else assert.equal(chosen, "mode", title);
      }
    }
  }
  assert.deepEqual([...outcomes["position > pwm"]], ["kept"]);
  assert.deepEqual([...outcomes["pwm > position"]], ["kept"]);
  assert.deepEqual([...outcomes["pwm > mode"]], ["kept"]);
  assert.deepEqual([...outcomes["frequency_Hz > phase_deg"]], ["kept"]);
  assert.deepEqual([...outcomes["phase_deg > frequency_Hz"]], ["kept"]);
  assert.deepEqual([...outcomes["soc > pwm"]], ["refused"]);
  assert.deepEqual([...outcomes["soc > mode"]], ["refused"]);
});
