import assert from "node:assert/strict";
import { test } from "node:test";
import { applyVariableExtraction, extractionChanged, extractionTargets } from "./extract-variable.js";
import { apply, call, root, send } from "./fixtures.mjs";
import { commonValueFields } from "./value-fields.js";

async function fixture() {
  const { document, revision } = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  return apply({ document, revision }, [
    { op: "add", type: "inductor", grid: [-9, 3] },
    { op: "setParameter", id: "L1", key: "inductance_H", value: "100uH" },
    { op: "setParameter", id: "L2", key: "inductance_H", value: 0.0001 },
    { op: "setVariable", name: "L_calc", value: "200u/2" },
    { op: "setVariable", name: "L_other", value: "120u" },
  ]);
}

const targets = (sheet, ids) => extractionTargets(sheet, ids, commonValueFields(sheet, ids));
const inductance = ({ values }) => values.find(field => field.name === "inductance_H");

test("extractable rows share the editor's numeric fields and explain blocked values", async () => {
  let sheet = await fixture();
  const ids = ["L1", "L2"];
  assert.equal(inductance(targets(sheet, ids)).problem, "");
  assert.equal(targets(sheet, ids).values.find(field => field.name === "dcr_ohm").problem, "");
  assert.equal(inductance(targets(sheet, ids)).source, "100uH");
  assert.equal(targets(sheet, ["PI_V"]).values.length, 5);
  assert.deepEqual(targets(sheet, ["GND"]).values, []);
  sheet = await apply(sheet, [
    { op: "setParameter", id: "L2", key: "inductance_H", value: 0.00012 },
    { op: "setParameter", id: "L1", key: "initialCurrent_A", value: 0.25 },
    { op: "setParameter", id: "L2", key: "initialCurrent_A", value: "2*0.125" },
    { op: "setParameter", id: "L2", key: "dcr_ohm", value: 0.1 },
  ]);
  const selected = targets(sheet, ids);
  assert.equal(inductance(selected).problem, "값이 서로 다름");
  assert.equal(selected.values.find(field => field.name === "initialCurrent_A").problem, "2*0.125");
  assert.equal(selected.values.some(field => !field.problem), false);
  assert.equal(selected.disabledReason, "변수로 만들 수 있는 값이 없습니다.");
  assert.equal(targets(await fixture(), ids).disabledReason, undefined);
  sheet = await apply(sheet, [{ op: "add", type: "limiter", grid: [-20, 3] },
    { op: "setParameter", id: "LIM1", key: "min", value: "-inf" }, { op: "setParameter", id: "LIM1", key: "max", value: "inf" }]);
  assert.equal(targets(sheet, ["LIM1"]).disabledReason, "제한 없는 한계는 변수로 만들 수 없습니다.");
});

test("one core apply preserves the original literal and one undo restores the whole edit", async () => {
  const before = await fixture();
  const selected = targets(before, ["L1", "L2"]);
  const { ids } = selected;
  const field = inductance(selected);
  let calls = 0;
  let result;
  const message = await applyVariableExtraction(before, before, ids, field, "L_ph", async ops => {
    calls += 1;
    result = await call("apply", { document: before.document, expectedRevision: before.revision, ops });
  });
  assert.equal(calls, 1);
  assert.match(message, /L_ph 변수 생성 · 소자 2개/);
  assert.equal(result.document.variables.L_ph, "100uH");
  for (const id of ids) {
    assert.equal(result.document.parts[id].parameters.inductance_H, "L_ph");
    assert.equal(result.layout.resolvedParameters[id].inductance_H, before.layout.resolvedParameters[id].inductance_H);
  }
  const restored = await call("undo", { document: result.document, expectedAfter: result.receipt.afterRevision,
    expectedBefore: result.receipt.beforeRevision, previous: before.document });
  assert.deepEqual(restored.document, before.document);
});

test("reuse reads the core calculation and conflicts, stale sheets and mixed values never apply", async () => {
  const before = await fixture();
  const ids = ["L1", "L2"];
  const field = inductance(targets(before, ids));
  const changed = await apply(before, [{ op: "setParameter", id: "L2", key: "inductance_H", value: 0.00012 }]);
  const unexpected = () => assert.fail("a rejected extraction reached the core apply");
  await assert.rejects(applyVariableExtraction(before, changed, ids, field, "L_ph", unexpected), { message: extractionChanged });
  await assert.rejects(applyVariableExtraction(before, { ...before }, ids, field, "L_ph", unexpected), { message: extractionChanged });
  await assert.rejects(applyVariableExtraction(changed, changed, ids, inductance(targets(changed, ids)), "L_ph", unexpected), /값이 서로 다름/);
  await assert.rejects(applyVariableExtraction(before, before, ids, field, "L_other", unexpected), /120 µH.*다른 이름/);
  const mixed = await apply(before, [{ op: "setVariable", name: "Gc", value: "1/s" }]);
  await assert.rejects(applyVariableExtraction(mixed, mixed, ids, field, "Gc", unexpected), /s-수식.*Gc.*다른 이름/);
  let reused;
  const message = await applyVariableExtraction(before, before, ids, field, "L_calc", async ops => {
    assert.deepEqual(ops.map(op => op.op), ["setParameter", "setParameter"]);
    reused = await apply(before, ops);
  });
  assert.match(message, /L_calc 참조 연결/);
  assert.deepEqual(reused.document.variables, before.document.variables);
});

test("the core rejects a reserved name, a unit conflict and a batch with a bad target", async () => {
  const before = await fixture();
  const ids = ["L1", "L2"];
  const field = inductance(targets(before, ids));
  const submit = async ops => {
    const result = await send("apply", { document: before.document, expectedRevision: before.revision, ops });
    assert.equal(result.ok, false);
    assert.equal(result.document, undefined);
    throw Object.assign(new Error(result.error.message), { targetId: result.error.targetId });
  };
  await assert.rejects(applyVariableExtraction(before, before, ids, field, "pi", submit), /Invalid or reserved variable name/);
  await assert.rejects(applyVariableExtraction(before, before, ids, field, "H", submit), /Ambiguous unit/);
  await assert.rejects(applyVariableExtraction(before, before, ["L1", "missing"], field, "L_ph", submit),
    { message: "unknown part", targetId: "missing" });
});

test("negative zero shares a value row and can reuse a positive zero variable", async () => {
  const sheet = await apply(await fixture(), [
    { op: "setParameter", id: "L1", key: "initialCurrent_A", value: "-0" },
    { op: "setParameter", id: "L2", key: "initialCurrent_A", value: 0 },
    { op: "setVariable", name: "I_zero", value: 0 },
  ]);
  const ids = ["L1", "L2"];
  const field = targets(sheet, ids).values.find(value => value.name === "initialCurrent_A");
  assert.equal(field.value, -0);
  assert.equal(sheet.layout.resolvedParameters.L2.initialCurrent_A, 0);
  assert.equal(field.problem, "");
  await applyVariableExtraction(sheet, sheet, ids, field, "I_zero", async ops => {
    assert.deepEqual(ops.map(op => op.op), ["setParameter", "setParameter"]);
    const next = await apply(sheet, ops);
    assert.deepEqual(next.document.variables, sheet.document.variables);
  });
});
