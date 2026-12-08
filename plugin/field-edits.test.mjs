import assert from "node:assert/strict";
import { test } from "node:test";
import { partFieldOwner, pruneVariableDraftsAfterEdit, queuedFieldOps } from "./field-edits.js";
import { clockParameterOps, pruneVariableDrafts, renameOps, updateVariableDraft } from "./rules.js";
import { call, root } from "./fixtures.mjs";

test("a preceding edit can recalculate the variable currently being typed", () => {
  const base = { source: "X*2", value: 4 };
  const variables = { Y: { source: "X*2", value: 6 } };
  const drafts = updateVariableDraft(new Map(), "Y", base, () => ({ draft: "8" }));
  const retained = pruneVariableDraftsAfterEdit(drafts, variables, "Y");
  assert.deepEqual(retained.get("Y"), { draft: "8", base: variables.Y });
  assert.equal(pruneVariableDrafts(drafts, variables).has("Y"), false);
  assert.equal(pruneVariableDraftsAfterEdit(retained, { Y: { source: 8, value: 8 } }, "Y").has("Y"), false);
  const pending = updateVariableDraft(drafts, "Y", base, draft => ({ ...draft, pending: true }));
  assert.equal(pruneVariableDraftsAfterEdit(pending, variables).get("Y").draft, "8");
});

test("queued fields follow a rename and merge clock fields with the latest accepted edit", async () => {
  const initial = await call("inspect", { file: `${root}examples/control-signals-labels.litzsim` });
  const originalClock = initial.document.parts.RAMP1.parameters.sampleClock;
  const first = await call("apply", {
    document: initial.document, expectedRevision: initial.revision,
    ops: [...renameOps("RAMP1", "Ramp"), ...clockParameterOps("Ramp", "sampleClock", { ...originalClock, frequency_Hz: 100 })],
  });
  const current = { sheet: first, history: [{ previous: initial.document, receipt: first.receipt }] };
  const queued = clockParameterOps("RAMP1", "sampleClock", clock => ({ ...clock, phase_deg: 45 }));
  const ops = queuedFieldOps(queued, initial.document, [], current);
  assert.equal(partFieldOwner("Ramp", current.history), "RAMP1");
  const result = await call("apply", { document: first.document, expectedRevision: first.layout.revision, ops });
  assert.deepEqual(result.document.parts.Ramp.parameters.sampleClock, { mode: "fixed", frequency_Hz: 100, phase_deg: 45 });
  assert.equal(queuedFieldOps(queued, initial.document, [], { sheet: first, history: [] }), null);
});
