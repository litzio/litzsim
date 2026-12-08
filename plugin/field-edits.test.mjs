import assert from "node:assert/strict";
import { test } from "node:test";
import { keepNumberDraft, labelDraftSubmission, labelSubmitKey, partFieldOwner, pruneVariableDraftsAfterEdit, queuedFieldOps } from "./field-edits.js";
import { clockParameterOps, pruneVariableDrafts, renameOps, updateVariableDraft } from "./rules.js";
import { apply, call, root } from "./fixtures.mjs";

test("editing a label draft abandons the submission waiting for its merge lookup", async () => {
  const draft = labelDraftSubmission();
  const lookup = Promise.withResolvers();
  const oldSubmission = draft.check(lookup.promise, false);
  draft.invalidate();
  const newSubmission = draft.check(lookup.promise, false);
  lookup.resolve({ merges: false });
  assert.equal(await oldSubmission, null);
  assert.deepEqual(await newSubmission, { merges: false });
});

test("label merge requires a visible warning and repeated Enter never submits", async () => {
  const draft = labelDraftSubmission();
  const lookup = Promise.resolve({ merges: true });
  assert.equal(await draft.check(lookup, false), null);
  assert.deepEqual(await draft.check(lookup, true), { merges: true });

  for (const type of ["text", "checkbox", "submit"]) {
    let prevented = false;
    let submitted = false;
    const event = {
      key: "Enter", repeat: true, target: { type },
      preventDefault: () => { prevented = true; },
      currentTarget: { requestSubmit: () => { submitted = true; } },
    };
    labelSubmitKey(event);
    assert.equal(prevented, true, type);
    assert.equal(submitted, false, type);
    prevented = false;
    labelSubmitKey({ ...event, repeat: false });
    assert.equal(prevented, type === "checkbox", type);
    assert.equal(submitted, type === "checkbox", type);
  }
});

test("number drafts follow a forward edit while typing and expire when undo changes the confirmed value", () => {
  const before = { owner: "S", value: 229.81, restoreVersion: 0 };
  const after = { ...before, value: 212.132 };
  assert.equal(keepNumberDraft(before, after, true), true);
  assert.equal(keepNumberDraft(before, after, false), false);
  assert.equal(keepNumberDraft(after, { ...before, restoreVersion: 1 }, true), false);
  assert.equal(keepNumberDraft(after, { ...after, restoreVersion: 1 }, true), true);
  assert.equal(keepNumberDraft(before, { ...before, owner: "S2" }, true), false);
});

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

test("a queued value edit cannot recreate a deleted variable", async () => {
  const opened = await call("inspect", { file: `${root}examples/half-wave.litzsim` });
  const before = await apply(opened, [{ op: "setVariable", name: "BBB", value: 2 }]);
  const removed = await call("apply", {
    document: before.document, expectedRevision: before.revision, ops: [{ op: "removeVariable", name: "BBB" }],
  });
  const history = [{ previous: before.document, next: removed.document, receipt: removed.receipt }];
  const queued = [{ op: "setVariable", name: "BBB", value: 888 }];
  assert.equal(queuedFieldOps(queued, before.document, [], { sheet: removed, history }), null);
  const added = [{ op: "setVariable", name: "NEW_VALUE", value: 888 }];
  assert.deepEqual(queuedFieldOps(added, before.document, [], { sheet: removed, history }), added);
});
