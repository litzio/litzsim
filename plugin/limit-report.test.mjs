import assert from "node:assert/strict";
import test from "node:test";
import { limitedBlocks, limitedSides, limitedSummary, limitedSymbols, limitedTotal, limitedWhen } from "./limit-report.js";

const block = (partId, values) => ({ partId, quantity: "output", min: -1, max: 1, count: 1, first_s: 0.001, last_s: 0.002,
  above_s: 0.001, below_s: 0, timelinePercent: [], ...values });

test("a block still at its limit when the run ended comes before a longer one", () => {
  const run = { state: "completed", limits: { end_s: 0.01, blocks: [
    block("LONG", { last_s: 0.009, above_s: 0.008 }),
    block("END", { count: 5, last_s: 0.01, untilEnd: { from_s: 0.009, count: 2 } }),
  ] } };
  assert.deepEqual(limitedBlocks(run).map(item => item.partId), ["END", "LONG"]);
  assert.equal(limitedSummary(run), "한계에 걸림 · END 9 ms부터 끝까지 2번 · 외 1");
  assert.equal(limitedWhen(limitedBlocks(run)[0]), "9 ms부터 끝까지 2번, 그 전 3번");
});

test("a stopped run reports up to the stop, and an unfinished or unrecorded run reports nothing", () => {
  const limits = { end_s: 0.01, blocks: [block("PWM", { first_s: 0, last_s: 0.01, untilEnd: { from_s: 0, count: 1 } })] };
  assert.equal(limitedSummary({ state: "canceled", limits }), "한계에 걸림 · PWM 처음부터 중지할 때까지");
  for (const run of [null, { state: "running", limits }, { state: "failed", limits }, { state: "completed" }, { state: "completed", limits: { end_s: 1, blocks: [] } }])
    assert.equal(limitedSummary(run), null);
});

test("limits, totals and single spans are named in the units of the block", () => {
  assert.equal(limitedSides({ quantity: "frequency", min: 5e4, max: 2e5, above_s: 1, below_s: 1 }), "최대 200 kHz 초과, 최소 50 kHz 미만");
  assert.equal(limitedSides({ quantity: "duty", min: 0, max: 1, above_s: 0, below_s: 1 }), "듀티 0 미만");
  assert.equal(limitedSides({ quantity: "output", max: 4, above_s: 1, below_s: 0 }), "상한 4");
  assert.equal(limitedTotal(block("A", { above_s: 1e-5 }), 0.01), "10 µs · 1% 미만");
  assert.equal(limitedWhen(block("A", { first_s: 0 })), "처음 2 ms");
  assert.equal(limitedWhen(block("A")), "1 ms ~ 2 ms");
});

test("a block inside a subcircuit tints the block that is drawn", () => {
  const blocks = [block("PI"), block("X1/X2/PI"), block("X10/PI")];
  assert.deepEqual([...limitedSymbols(blocks, [])], ["PI", "X1", "X10"]);
  assert.deepEqual([...limitedSymbols(blocks, [{ id: "X1" }])], ["X2"]);
  assert.deepEqual([...limitedSymbols(blocks, [{ id: "X1" }, { id: "X2" }])], ["PI"]);
});
