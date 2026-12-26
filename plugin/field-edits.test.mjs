import assert from "node:assert/strict";
import { test } from "node:test";
import { runTuningCommand } from "./editor-commands.js";
import { addVariableKeys, canEditPartValues, clearedValue, dismissPartValues, partDismissals, fieldKeys, checkPastedEdits, pastedVariableEdits, pastedVariableRows, valueDraft, isComposing, keepValueDraft, labelDraftSubmission, labelSubmitKey, opensNamePopover, partFieldOwner, variableRowKeys, pruneVariableDraftsAfterEdit, queuedFieldOps, refusedDrafts, refusedText, variableSubmissions } from "./field-edits.js";
import { arrayText, clockParameterOps, fieldCommits, hasUnsavedWork, pruneVariableDrafts, renameOps, renamedSweepForm, updateVariableDraft } from "./rules.js";
import { clockFields, commonValueFields, parameterFields, setParameter } from "./value-fields.js";
import { apply, call, root, send } from "./fixtures.mjs";

import { intervalUse } from "./parts.js";
import { changeText } from "./run-changes.js";
import { integrationStepText, intervalResult, settingInput, stepAction, sweepIntervals, sweepProblem } from "./rules.js";

test("interval drafts retain source and use only the current core projection", async () => {
  const key = "timeStep_s", output = "outputStep_s";
  const text = " 1 / (100 * fsw) ";
  const op = (key, text) => ({ op: "setSimulation", key, value: settingInput(key, text) });
  assert.equal(settingInput(key, "100n"), 1e-7);
  for (const name of ["stopTime_s", "outputStart_s"]) assert.ok(Number.isNaN(settingInput(name, text)));
  const sheet = await apply(await call("new"), [
    { op: "setVariable", name: "fsw", value: 62500 }, op(key, text), op(output, "1/(20*fsw)"),
  ]);
  const { document, revision, layout } = sheet;
  assert.equal(document.simulation[key], text);
  assert.equal(intervalResult(key, text, layout.resolvedSimulation), "계산 결과 160n s");
  assert.equal(intervalResult(output, document.simulation[output], layout.resolvedSimulation), "계산 결과 800n s · 해석 5회마다");
  assert.equal(intervalResult(key, 1e-7, layout.resolvedSimulation), null);
  assert.deepEqual(layout.variables.fsw.uses.map(intervalUse).sort(), ["해석 설정 · 저장 간격", "해석 설정 · 해석 간격"]);
  const preview = await call("preview", { document, expectedRevision: revision, ops: [op(key, "1/(200*fsw)")] });
  assert.equal(intervalResult(key, "1/(200*fsw)", preview.resolvedSimulation), "계산 결과 80n s");
  const field = draftField(text);
  for (const bad of ["unknown", "0*fsw", "-1/fsw", "160ns", "1/(21*fsw)"]) {
    field.change(bad);
    await field.submit(async read => {
      const reply = await send("preview", { document, expectedRevision: revision, ops: read() });
      assert.match(reply.error.path, /^\/simulation\/(timeStep_s|outputStep_s)$/);
      assert.equal(intervalResult(key, bad, reply.resolvedSimulation), null);
      return { problem: reply.error };
    }, draft => [op(key, draft)]);
    assert.equal(await field.commits.accepted(), false);
    assert.equal(field.view.text, bad);
  }
  field.change(null);
  assert.equal(await field.commits.accepted(), true);
  const next = await apply(sheet, [op(key, "80n")]);
  assert.equal(stepAction(next.document.simulation[key]), "권장값 적용");
  const restored = await call("undo", { document: next.document, previous: document, expectedAfter: next.revision, expectedBefore: revision });
  assert.equal(restored.document.simulation[key], text);
  assert.equal(stepAction(text), "숫자로 바꿔 적용");
});

test("interval sweep, run changes and waveform use the recorded point", () => {
  assert.equal(sweepIntervals({ timeStep_s: 160e-9, outputStep_s: 800e-9 }), "해석 160n s · 저장 800n s");
  assert.equal(sweepIntervals(undefined), null);
  assert.match(sweepProblem({ path: "/simulation/outputStep_s", targetId: "outputStep_s", message: "c2: grid" }, [1, 2]), /조건 2 .*저장 간격.*정수배/);
  assert.match(sweepProblem({ message: "fsw drives a simulation interval; commonUntil_s cannot be used" }), /재사용할 수 없/);
  for (const [key, label] of [["timeStep_s", "해석 간격"], ["outputStep_s", "저장 간격"]]) {
    assert.equal(changeText({ kind: "simulation", key, from: " 1 / f ", to: " 2 / f " }), label + " 1 / f → 2 / f");
  }
  const step = { requested_s: 160e-9, applied_s: 160e-9 };
  assert.equal(integrationStepText(step), null);
  assert.equal(integrationStepText(step, " 1 / f "), "요청 160 ns (1 / f) / 적용 160 ns");
});

test("batch fields intersect the single-part fields, comparing original values and choice lists", () => {
  const sheet = {
    document: { parts: {
      L1: { type: "inductor", parameters: { inductance_H: 0.0001, initialCurrent_A: 0 } },
      L2: { type: "inductor", parameters: { inductance_H: "100u", initialCurrent_A: 0 } },
      L3: { type: "inductor", parameters: { inductance_H: "100u", initialCurrent_A: 2 } },
      G: { type: "ground", parameters: {} },
      LABEL: { type: "label", parameters: { text: "A" } },
      S1: { type: "sampler", parameters: { soc: { mode: "fixed", frequency_Hz: 100, phase_deg: 0 } } },
      S2: { type: "sampler", parameters: { soc: { mode: "fixed", frequency_Hz: 200, phase_deg: 0 } } },
    } },
    layout: { symbols: [
      { id: "S1", clock: { key: "soc", required: true, modes: [{ mode: "fixed" }] } },
      { id: "S2", clock: { key: "soc", required: true, modes: [{ mode: "fixed" }, { mode: "pwm" }] } },
    ] },
  };
  const { fields, ids } = commonValueFields(sheet, ["L1", "LABEL", "L2", "L3"]);
  assert.deepEqual(ids, ["L1", "L2", "L3"]);
  assert.deepEqual(fields.map(({ name, value, mixed }) => [name, value, mixed]),
    [["inductance_H", undefined, true], ["initialCurrent_A", undefined, true]]);
  assert.equal(commonValueFields(sheet, ["L1", "G"]), null);
  assert.deepEqual(commonValueFields(sheet, ["S1", "S2"]).fields.map(field => field.name), ["frequency_Hz", "phase_deg"]);
  sheet.layout.symbols[1].clock = sheet.layout.symbols[0].clock;
  assert.equal(commonValueFields(sheet, ["S1", "S2"]).fields[0].options[0].value, "fixed");
});

test("source gains use their core units for display and common field matching", async () => {
  const sheet = await apply(await call("new"), [
    { op: "add", type: "signalVoltage", grid: [0, 0] },
    { op: "add", type: "signalCurrent", grid: [5, 0] },
    { op: "add", type: "signalVoltage", grid: [10, 0] },
  ]);
  assert.equal(commonValueFields(sheet, ["V1", "I1"]), null);
  const gain = id => parameterFields(sheet.document.parts[id], sheet.layout.symbols.find(symbol => symbol.id === id))[0];
  assert.equal(gain("V1").unit, "V/signal");
  assert.equal(gain("I1").unit, "A/signal");
  assert.equal(commonValueFields(sheet, ["V1", "V2"]).fields[0].unit, "V/signal");
});

test("a common field sends one atomic apply, leaves other values alone and undoes once", async () => {
  const start = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  const prepared = await apply(start, [{ op: "add", type: "sum", grid: [-9, 3] }]);
  const common = commonValueFields(prepared, ["SUM1", "ERR_I"]);
  const field = common.fields.find(field => field.name === "inputs");
  const current = common.ids.map(id => prepared.document.parts[id].parameters);
  const ops = field.operations("|+", current, common.ids);
  assert.deepEqual(ops, common.ids.map(id => ({ op: "setParameter", id, key: "inputs", value: "|+" })));
  const acceptedAlone = await apply(prepared, [ops[0]]);
  assert.equal(acceptedAlone.document.parts.SUM1.parameters.inputs, "|+");
  const refused = await send("apply", {
    document: prepared.document, expectedRevision: prepared.revision,
    ops,
  });
  assert.equal(refused.ok, false);
  assert.equal(refused.error.targetId, "ERR_I");
  assert.equal(refused.document, undefined);
  const next = await apply(prepared, field.operations("|++", current, common.ids));
  for (const id of common.ids) assert.deepEqual(next.document.parts[id].parameters, {
    ...prepared.document.parts[id].parameters, inputs: "|++",
  });
  assert.deepEqual(next.document.nets, prepared.document.nets);
  const restored = await call("undo", {
    document: next.document, previous: prepared.document,
    expectedAfter: next.revision, expectedBefore: prepared.revision,
  });
  assert.deepEqual(restored.document, prepared.document);
});

test("only labels, the three meters and the three subcircuit ports open a name popover on double-click", () => {
  for (const type of ["label", "voltageProbe", "voltmeter", "ammeter", "port", "inputPort", "outputPort"]) {
    assert.equal(opensNamePopover(type), true, type);
  }
  for (const type of ["resistor", "comparator", "multiply", "ground", "transferFunction", "subcircuit"]) {
    assert.equal(opensNamePopover(type), false, type);
  }
});

test("part values open for one selected part with fields when there is no connection suggestion", () => {
  assert.equal(canEditPartValues("resistor", 1, null, true), true);
  assert.equal(canEditPartValues("label", 1, null, true), false);
  assert.equal(canEditPartValues("transferFunction", 1, null, true), false);
  assert.equal(canEditPartValues("resistor", 2, null, true), false);
  assert.equal(canEditPartValues("resistor", 1, {}, true), false);
  assert.equal(canEditPartValues("ground", 1, null, false), false);
  assert.equal(isComposing({ nativeEvent: { isComposing: true } }), true);
  assert.equal(isComposing({ nativeEvent: {}, keyCode: 229 }), true);
  assert.equal(isComposing({ nativeEvent: {}, keyCode: 13 }), false);
  fieldKeys(assert.fail, assert.fail)({ key: "Escape", nativeEvent: {}, keyCode: 229 });
});

test("tuning refuses unsubmitted fields and drafts started while awaiting the plan", async () => {
  const file = "buck.litzsim", revision = "r", sweepId = "s";
  const latest = { current: { sheet: { revision }, storage: { file } } };
  let field, plans = 0;
  const screenRoot = { current: { querySelector: selector => selector === "[data-circuit-draft]" && field } };
  const adapter = { async call() { plans++; field = true; return { ops: [] }; } };
  const run = message => runTuningCommand(message, {
    latest, screenRoot, file, adapter, ac: { result: { done: true, sweepId } },
    withCommittedInputs: task => task(), refreshDisk: async () => true,
    applyNow: () => assert.fail("applied while a draft was pending"),
  });

  for (const request of [
    { type: "applyTuning", file, revision, sweepId },
    { type: "repeatTuning", file, revision, sweepId },
    { type: "applyTuning", file, revision, sweepId: null },
  ]) {
    const before = plans;
    latest.current.tuningDraftPending = true;
    assert.match(await run(request), /입력 중인 값/);
    latest.current.tuningDraftPending = false;
    field = true;
    assert.match(await run(request), /입력 중인 값/);
    assert.equal(plans, before);
    field = false;
    assert.match(await run(request), /입력 중인 값/);
    assert.equal(plans, before + 1);
  }
});

test("part value dismissal awaits acceptance and a refused draft keeps the popover open", async () => {
  for (const reason of ["enter", "outside", "focus", "other"]) {
    for (const accepted of [true, false]) {
      const edit = Promise.withResolvers();
      const outcome = dismissPartValues(reason, () => edit.promise, assert.fail);
      edit.resolve(accepted);
      assert.equal(await outcome, accepted, reason);
    }
  }
});

test("a second Enter submits the latest draft and joins the pending dismissal", async () => {
  const dismiss = partDismissals();
  const first = Promise.withResolvers();
  const second = Promise.withResolvers();
  const commits = fieldCommits();
  const submitted = [];
  const enter = (value, edit) => {
    commits.clear("field");
    return dismiss("enter", () => {
      submitted.push(value);
      commits.run("field", () => edit.promise);
    }, () => commits.accepted(), accepted => accepted);
  };
  const closing = enter(2200, first);
  await Promise.resolve();
  assert.equal(enter(3300, second), closing);
  first.resolve(true);
  second.resolve(true);
  assert.equal(await closing, true);
  assert.deepEqual(submitted, [2200, 3300]);
});

test("Esc skips the draft and the core restores the snapshot before multiple part value edits", async () => {
  const start = await call("inspect", { file: `${root}examples/rc.litzsim` });
  const first = await apply(start, [{ op: "setParameter", id: "R1", key: "resistance_ohm", value: 2200 }]);
  const second = await apply(first, [{ op: "setParameter", id: "R1", key: "resistance_ohm", value: 3300 }]);
  assert.notEqual(second.revision, start.revision);
  assert.equal(await dismissPartValues("escape", assert.fail, async () => {
    const restored = await call("undo", {
      document: second.document, previous: start.document,
      expectedAfter: second.revision, expectedBefore: start.revision,
    });
    assert.deepEqual(restored.document, start.document);
    return true;
  }), true);
});

function draftField(value) {
  const commits = fieldCommits();
  const view = {};
  const initial = { owner: "R1", value, restoreVersion: 0 };
  const field = valueDraft(initial, {
    run: commit => commits.run("value", commit), clear: () => commits.clear("value"),
  }, (draft, feedback) => {
    view.text = draft?.text;
    view.problem = feedback?.problem?.message;
  });
  return { ...field, view, commits, initial };
}

test("a cleared value follows the core's part list, alone or shared by several parts", async () => {
  const catalog = Object.fromEntries((await call("parts")).parts.map(part => [part.type, part]));
  const sheet = await apply(await call("new"), [
    { op: "add", type: "inductor", grid: [0, 0] }, { op: "add", type: "inductor", grid: [5, 0] },
    { op: "add", type: "capacitor", grid: [10, 0] }, { op: "add", type: "sampler", grid: [15, 0] },
  ]);
  const single = id => parameterFields(sheet.document.parts[id], undefined, catalog[sheet.document.parts[id].type]);
  const named = (fields, name) => fields.find(field => field.name === name);
  const blank = error => error.blank === true;
  assert.equal(clearedValue(named(single("L1"), "dcr_ohm")), 0);
  assert.equal(clearedValue(named(single("C1"), "esr_ohm")), 1e-6);
  assert.throws(() => clearedValue(named(single("L1"), "inductance_H")), blank);
  assert.equal(named(single("L1"), "inductance_H").default, 0.001);
  const shared = commonValueFields(sheet, ["L1", "L2"], catalog).fields;
  assert.equal(clearedValue(named(shared, "dcr_ohm")), 0);
  assert.throws(() => clearedValue(named(shared, "inductance_H")), blank);
  const clock = clockFields({ key: "soc", clock: sheet.document.parts.ZOH1.parameters.soc, modes: [] }, catalog.sampler);
  assert.equal(clearedValue(named(clock, "phase_deg")), 0);
  assert.throws(() => clearedValue(named(clock, "frequency_Hz")), blank);
  // Before the part list arrives nothing is filled in by guesswork.
  assert.throws(() => clearedValue(named(parameterFields(sheet.document.parts.L1), "dcr_ohm")), blank);
});

test("a refused draft outlives its field and ends when undone, corrected or overtaken", async () => {
  const store = refusedDrafts();
  const document = { parts: { R1: { parameters: { r: 2 } }, R2: { parameters: { r: 3 } } } };
  const describe = id => ({ owners: [id], name: "r", label: "저항", confirm: ([{ values }]) => values.r });
  const commits = fieldCommits();
  const open = (id, publish = () => {}) => valueDraft({ owner: id, info: describe(id), value: document.parts[id].parameters.r, restoreVersion: 0 }, {
    run: (commit, info) => commits.run(id, commit, info), clear: () => commits.clear(id),
  }, publish, store);
  const refuse = async id => {
    const field = open(id);
    field.change("");
    await field.submit(operations => {
      try {
        operations(document.parts[id].parameters, id);
      } catch (problem) {
        return { problem };
      }
      return {};
    }, () => clearedValue({ default: 1000 }));
  };
  await refuse("R1");
  await refuse("R2");
  assert.equal(refusedText("실행", ["R1"], store.first().info), "실행 안 함 · R1 저항: 비어 있음");
  // A new field for the part shows the same empty draft.
  assert.equal(open("R1").initial.draft.text, "");
  // An unrelated accepted edit keeps both; a change to one refused value drops only that one.
  store.prune(document, []);
  assert.deepEqual([store.first().info.owners, store.last().info.owners], [["R1"], ["R2"]]);
  store.prune({ parts: { ...document.parts, R1: { parameters: { r: 5 } } } }, []);
  assert.deepEqual(store.first().info.owners, ["R2"]);
  store.prune({ parts: { R1: document.parts.R1 } }, []);
  assert.equal(store.first(), undefined);
  await refuse("R1");
  store.discard(store.last());
  assert.equal(store.first(), undefined);
  assert.equal(open("R1").initial.draft, null);
  // Dropping a draft its own field still shows leaves nothing that blocks a command.
  for (const drop of [source => store.discard(source), () => store.clear(),
    () => store.prune({ parts: { ...document.parts, R1: { parameters: { r: 5 } } } }, [])]) {
    await refuse("R1");
    assert.equal(await commits.accepted(), false);
    assert.equal(commits.refused(), store.first().info);
    drop(store.first());
    assert.deepEqual([store.first(), commits.refused(), await commits.accepted()], [undefined, undefined, true]);
  }
  // A block's clock input is not among its values: `confirm` reads the part itself.
  const block = pwm => ({ parts: { X1: { parameters: {}, clockInputs: { sync: pwm } } } });
  const followed = valueDraft({ owner: "X1", value: "PWM1", restoreVersion: 0,
    info: { owners: ["X1"], name: "clock input sync", label: "따르는 PWM", confirm: ([{ part }]) => part.clockInputs.sync } },
  { run: (commit, info) => commits.run("X1", commit, info), clear: () => commits.clear("X1") }, () => {}, store);
  followed.change("PWM2");
  await followed.submit((operations, _applied, { parts: { X1 } } = block("PWM1")) => {
    operations(X1.parameters, "X1", X1);
    return { problem: Error("refused") };
  }, () => []);
  store.prune(block("PWM1"), []);
  assert.equal(store.first().info.name, "clock input sync");
  store.prune(block("PWM3"), []);
  assert.deepEqual([store.first(), await commits.accepted()], [undefined, true]);
  assert.equal(refusedText("저장", [], { label: "종료 시각", blank: false }), "저장 안 함 · 종료 시각: 입력 오류");
  assert.equal(refusedText("실행", ["R1", "R2", "R3", "R4"], { label: "저항", blank: true }), "실행 안 함 · R1, R2, R3 외 1개 저항: 비어 있음");
});

test("a numeric blur queued before selection changes still applies to the original part", async () => {
  const field = draftField("1k");
  const diskCheck = Promise.withResolvers();
  field.change("2200");
  const requests = [];
  const submitted = field.submit(async read => {
    await diskCheck.promise;
    requests.push(...read({ resistance_ohm: 1000 }, "R1"));
    return {};
  }, (text, values, id) => setParameter(id, "resistance_ohm", Number(text), values));
  field.sync({ ...field.initial, owner: "R2", value: "4.7k" }, {});
  assert.equal(field.hasDraft(), false);
  diskCheck.resolve();
  assert.equal(await submitted, true);
  assert.deepEqual(requests, [{ op: "setParameter", id: "R1", key: "resistance_ohm", value: 2200 }]);
  assert.equal(field.hasDraft(), false);
});

for (const [name, key, initial, submitted, accepted, newer] of [
  ["InputListProperties", "inputs", "|+-", "|++", "|++", "|--"],
  ["ArrayField", "coefficients", [1, 2], "3, 4", [3, 4], "5, 6"],
]) {
  test(`${name} keeps a newer draft after its own response and clears an error after an external value change`, async () => {
    const display = value => Array.isArray(value) ? arrayText(value) : value;
    const field = draftField(display(initial));
    const started = Promise.withResolvers();
    const response = Promise.withResolvers();
    const document = {};
    const submit = () => field.submit(async (read, applied) => {
      const [{ value }] = read({ [key]: initial }, "R1");
      if (value === "invalid") return { problem: Error("rejected") };
      assert.equal(value, submitted);
      started.resolve();
      await response.promise;
      applied(document);
      return {};
    }, (text, values, id) => setParameter(id, key, text, values));

    field.change(submitted);
    const pending = submit();
    await started.promise;
    field.change(newer);
    response.resolve();
    assert.equal(await pending, true);
    field.sync({ ...field.initial, value: display(accepted) }, document);
    assert.equal(field.view.text, newer);

    field.change("invalid");
    assert.equal(await submit(), false);
    assert.equal(field.view.problem, "rejected");
    field.sync(field.initial, {});
    assert.equal(field.hasDraft(), false);
    assert.equal(field.view.problem, undefined);
    assert.equal(await field.commits.accepted(), true);
  });
}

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
      key: "Enter", nativeEvent: {}, repeat: true, target: { type },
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
  assert.equal(keepValueDraft(before, after, true), true);
  assert.equal(keepValueDraft(before, after, false), false);
  assert.equal(keepValueDraft(after, { ...before, restoreVersion: 1 }, true), false);
  assert.equal(keepValueDraft(after, { ...after, restoreVersion: 1 }, true), true);
  assert.equal(keepValueDraft(before, { ...before, owner: "S2" }, true), false);
});

test("restoring a variable clears the tuning guard only when both fields are unchanged", () => {
  const base = { source: 10, value: 10 };
  const edit = (drafts, fields) => updateVariableDraft(drafts, "R", base, previous => ({ ...previous, ...fields }));
  const changed = edit(new Map(), { draft: "11" });
  assert.equal(changed.size, 1);
  assert.equal(edit(changed, { draft: "10" }).size, 0);
  const renamed = edit(changed, { rename: "load", draft: "10" });
  assert.equal(renamed.size, 1);
  assert.equal(edit(renamed, { rename: "R" }).size, 0);
  assert.equal(edit(changed, { draft: "5+5" }).size, 1);
  const added = updateVariableDraft(new Map(), undefined, undefined, () => ({ newName: "X", draft: "" }));
  assert.equal(added.size, 1);
  assert.equal(updateVariableDraft(added, undefined, undefined, () => ({ newName: "", draft: "" })).size, 0);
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

test("a variable rename follows its row, draft, queued value and scoped sweep without altering the snapshot", async () => {
  const opened = await call("inspect", { file: `${root}examples/rc.litzsim` });
  const before = await apply(opened, [{ op: "setVariable", name: "R", value: 2 }]);
  const variableRename = { op: "renameVariable", name: "R", newName: "load" };
  const after = await apply(before, [variableRename]);
  const history = [{ previous: before.document, next: after.document, variableRename }];
  assert.equal(variableRowKeys(history).get("load"), "R");
  assert.notEqual(variableRowKeys(history).get("R"), "R");
  const queued = [{ op: "setVariable", name: "R", value: 10 }];
  assert.deepEqual(queuedFieldOps(queued, before.document, [], { sheet: after, history }), [{ ...queued[0], name: "load" }]);
  const drafts = new Map([["R", { base: before.layout.variables.R, rename: "load", draft: "bad", failure: { action: "edit" } }]]);
  const moved = pruneVariableDraftsAfterEdit(drafts, after.layout.variables, undefined, variableRename);
  assert.equal(moved.get("load").draft, "bad");
  assert.equal(moved.get("load").failure, undefined);
  assert.equal(moved.has("R"), false);
  assert.equal(pruneVariableDraftsAfterEdit(drafts, { R: { source: 3, value: 3 } }, "R").get("R").rename, "load");

  const key = name => JSON.stringify({ op: "setVariable", name, in: "Stage" });
  const form = { key: key("R"), list: "1,2" };
  assert.equal(renamedSweepForm(form, {}, undefined, variableRename), form);
  const next = renamedSweepForm(form, {}, "Stage", variableRename);
  assert.deepEqual(next, { key: key("load"), list: "1,2" });
  assert.equal(form.key, key("R"));
  const block = { parts: { X: { definition: "Stage" } } };
  const override = { key: JSON.stringify({ op: "setParameter", id: "X", key: "R" }) };
  assert.equal(JSON.parse(renamedSweepForm(override, block, "Stage", variableRename).key).key, "load");
});

test("a dependent variable keeps its draft through rename, undo and redo", async () => {
  const opened = await call("inspect", { file: `${root}examples/rc.litzsim` });
  const before = await apply(opened, [
    { op: "setVariable", name: "A", value: 2 },
    { op: "setVariable", name: "B", value: "A*3" },
    { op: "setParameter", id: "R1", key: "resistance_ohm", value: "B" },
  ]);
  const rename = { op: "renameVariable", name: "A", newName: "Load" };
  const after = await apply(before, [rename]);
  assert.equal(after.layout.resolvedParameters.R1.resistance_ohm, 6);
  const undo = { name: "Load", newName: "A" };
  for (const [draft, active] of [["12", undefined], ["A*5", "B"]]) {
    let drafts = new Map([["B", { draft, base: before.layout.variables.B }]]);
    for (const [sheet, change] of [[after, rename], [before, undo], [after, rename]]) {
      drafts = pruneVariableDraftsAfterEdit(drafts, sheet.layout.variables, active, change);
      assert.equal(drafts.get("B")?.draft, draft);
      assert.equal(drafts.get("B").base, sheet.layout.variables.B);
    }
  }
});

test("a part value draft survives a variable rename and its reversal on the same part", () => {
  const field = draftField("B");
  field.change("12");
  for (const [name, newName] of [["B", "Load"], ["Load", "B"]]) {
    field.sync({ ...field.initial, value: newName, variableRename: { name, newName } }, {});
    assert.equal(field.view.text, "12");
  }
  field.sync({ ...field.initial, value: 5 }, {});
  assert.equal(field.hasDraft(), false);
});

test("a queued addition cannot replace a variable renamed to the requested name", async () => {
  const opened = await call("inspect", { file: `${root}examples/rc.litzsim` });
  const before = await apply(opened, [{ op: "setVariable", name: "A", value: 2 }]);
  const variableRename = { op: "renameVariable", name: "A", newName: "Load" };
  const sheet = await apply(before, [variableRename]);
  const history = [{ previous: before.document, next: sheet.document, variableRename }];
  const queued = name => queuedFieldOps([{ op: "setVariable", name, value: 77 }], before.document, [], { sheet, history });
  assert.equal(queued("A")[0].name, "Load");
  assert.throws(() => queued("Load"), /이미 정의된 변수 이름입니다/);

  // A top-level name does not reserve it in a definition, or vice versa.
  const document = { variables: { Load: 2 }, subcircuits: { Stage: { variables: {} } } };
  const op = { op: "setVariable", name: "Load", value: 77 };
  const inStage = rootDocument => queuedFieldOps([op], document, [], {
    sheet: { rootDocument, scope: "Stage" }, history: [{ previous: document, next: rootDocument, scope: "Stage" }],
  }, "Stage");
  assert.deepEqual(inStage(document), [op]);
  assert.throws(() => inStage({ subcircuits: { Stage: { variables: { Load: 2 } } } }), /이미 정의된 변수 이름입니다/);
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

test("a new variable adds on Tab only when filled and lets a composition finish", () => {
  const calls = [];
  const key = (key, extra = {}) => {
    const event = { key, shiftKey: false, nativeEvent: { isComposing: false }, keyCode: 0, ...extra,
      preventDefault() { this.prevented = true; } };
    return event;
  };
  const filled = addVariableKeys(() => calls.push("submit"), () => calls.push("cancel"), true);
  const tab = key("Tab");
  filled(tab);
  assert.deepEqual([calls, tab.prevented], [["submit"], true]);
  const back = key("Tab", { shiftKey: true });
  filled(back);
  assert.deepEqual([calls.length, back.prevented], [1, undefined]);
  const composing = key("Tab", { keyCode: 229 });
  filled(composing);
  filled(key("Enter", { nativeEvent: { isComposing: true } }));
  assert.deepEqual([calls.length, composing.prevented], [1, true]);
  const empty = key("Tab");
  addVariableKeys(() => calls.push("submit"), null, false)(empty);
  assert.deepEqual([calls.length, empty.prevented], [1, undefined]);
});

test("pasted lines become one checked edit, or none when any line is wrong", async () => {
  const lines = "Cr = 22n  # 공진 커패시터\r\n\r\n# 설명\r\n Lm=\t50u \r\nVin = 24\nk = Cr*2\nn=8";
  assert.deepEqual(pastedVariableRows(lines).map(({ line, name, value }) => [line, name, value]),
    [[1, "Cr", "22n"], [4, "Lm", "50u"], [5, "Vin", "24"], [6, "k", "Cr*2"], [7, "n", "8"]]);
  assert.deepEqual(pastedVariableRows("Cr\t22n\nLm\t 50u \t\n", true).map(({ name, value }) => [name, value]), [["Cr", "22n"], ["Lm", "50u"]]);
  // A formula that spans lines stays an ordinary paste in the formula field.
  for (const [text, cells] of [["a\n + b"], ["Cr\t22n", true], ["Cr\t22n\r\n\r\n", true], ["=A1*2"]]) {
    assert.equal(pastedVariableRows(text, cells), null);
  }

  const opened = await call("inspect", { file: `${root}examples/rc.litzsim` });
  const before = await apply(opened, [{ op: "setVariable", name: "Vin", value: 12 }, { op: "setVariable", name: "n", value: 8 }]);
  const preview = async ops => (await send("preview", { document: before.document, expectedRevision: before.revision, ops })).error;
  const check = async (text, cells) => {
    const edits = pastedVariableEdits(before.layout.variables, pastedVariableRows(text, cells));
    return { edits, ...await checkPastedEdits(edits, preview) };
  };
  const accepted = await check("k = Cr*2\n" + lines.replace("k = Cr*2\n", ""));
  assert.equal(accepted.problems.size, 0, "a row can use a later row");
  assert.deepEqual(accepted.edits.rows.map(({ name, change, previous }) => [name, change, previous]),
    [["k", "added", undefined], ["Cr", "added", undefined], ["Lm", "added", undefined], ["Vin", "changed", "12"], ["n", "same", "8"]]);
  const after = await apply(before, accepted.edits.ops);
  assert.equal(after.document.variables.Vin, 24);

  const refused = await check("a = 1+\nVin 3\na = 2\nb = 2*이득\nsin = 1\nc = a*b\nd =\ne = d\n");
  assert.deepEqual([...refused.problems].sort(([a], [b]) => a - b).map(([line, { message, start }]) => [line, start, message.slice(0, 12)]), [
    [1, 2, "숫자, 이름 또는 여는"], [2, undefined, "‘이름 = 수식’으로 "], [3, undefined, "1번째 줄에 같은 이름"], [4, 2, "수식에 쓸 수 없는 글"],
    [5, undefined, "예약어이거나 변수 이름"], [7, undefined, "수식 또는 값을 입력하"],
  ]);
  assert.equal(refused.other, undefined);
  for (const [text, expected] of [["inf = 3\nh = 1+", ["예약어이거나 변수 이름", "숫자, 이름 또는 여는"]], ["g = inf", ["inf는 PI·리미터와"]]]) {
    const { problems } = await check(text);
    assert.deepEqual([...problems.keys()].sort().map(line => problems.get(line).message.slice(0, 12)), expected);
  }
  const columns = await check("a\t1\nk\nx\t1\t2\n\t4\n= 5", true);
  assert.deepEqual([...columns.problems.keys()].sort(), [2, 3, 4, 5], "a missing value, three columns and two empty names");
  assert.match(columns.problems.get(3).message, /두 칸만/);
  assert.match(columns.problems.get(4).message, /이름을 입력/);

  // A row that reads a wrong row is judged only once that row is right; its own mistakes still count.
  const wrongLines = text => check(text).then(({ problems, other }) => [[...problems.keys()].sort(), other]);
  assert.deepEqual(await wrongLines("aa=1+\nbb=1/(aa-1.2345)\ncc=1/(bb-1.2345)"), [[1], undefined]);
  assert.deepEqual(await wrongLines("aa=2\nbb=1/(aa-1.2345)"), [[], undefined]);
  assert.deepEqual(await wrongLines("aa=1+\nbb=1/(aa-1.2345)\ncc=aa*\ndd=1/0"), [[1, 3, 4], undefined]);
  assert.deepEqual(await wrongLines("sin=1\nbb=sin+1\ncc=2"), [[1, 2], undefined], "a function without its call is wrong on its own");
});

/** The editor's queue, drafts and working copy around the real core. */
async function draftEditor(variables) {
  const opened = await call("inspect", { file: `${root}examples/rc.litzsim` });
  const initial = await apply(opened, Object.entries(variables).map(([name, value]) => ({ op: "setVariable", name, value })));
  const editor = { sheet: initial, history: [], drafts: new Map(), hold: Promise.resolve(), waiting: 0 };
  const commits = fieldCommits(change => { editor.waiting += change; });
  let queue = Promise.resolve();
  const edits = variableSubmissions({
    store: { get: () => editor.drafts, update: change => { editor.drafts = change(editor.drafts); } },
    snapshot: () => ({ sheet: editor.sheet, history: editor.history }),
    track: outcome => { commits.run(outcome, () => outcome.then(() => true)); },
    apply(ops, typed) {
      const { hold } = editor;
      return queue = queue.then(async () => {
        await hold;
        const before = editor.sheet;
        try {
          const response = await send("apply", { document: before.document, expectedRevision: before.revision,
            ops: queuedFieldOps(ops, typed.sheet.document, typed.history, editor) });
          if (!response.ok) throw response.error;
          const next = { document: response.document, revision: response.layout.revision, layout: response.layout, receipt: response.receipt };
          const variableRename = ops[0].op === "renameVariable" ? ops[0] : undefined;
          editor.drafts = pruneVariableDraftsAfterEdit(editor.drafts, next.layout.variables, undefined, variableRename);
          editor.history = [...editor.history, { previous: before.document, next: next.document, receipt: next.receipt, variableRename }];
          editor.sheet = next;
          return { variables: next.layout.variables };
        } catch (problem) {
          return { problem };
        }
      });
    },
  });
  const type = (name, fields) => {
    editor.drafts = updateVariableDraft(editor.drafts, name, editor.sheet.layout.variables[name], previous => ({ ...previous, failure: null, ...fields }));
  };
  // What a toolbar command does: null when it may go on.
  const command = async () => {
    const submitted = edits.submitAll();
    await commits.accepted();
    return submitted;
  };
  const source = name => editor.sheet.document.variables[name];
  return Object.assign(editor, { ...edits, type, command, source });
}

test("a command applies every variable draft left behind, and a refused one keeps blocking it", async () => {
  const editor = await draftEditor({ Kp: 2, Ki: 3, G: "Ki*2" });
  editor.type("Kp", { draft: "Ki + 1" });
  editor.type("Ki", { draft: "7", rename: "Kint" });
  editor.type(undefined, { newName: "half" });
  assert.equal(await editor.command(), null);
  assert.deepEqual(["Kp", "Kint", "G"].map(editor.source), ["Kint + 1", 7, "Kint*2"]);
  assert.equal(editor.history.length, 2, "the values are one edit");
  assert.deepEqual([...editor.drafts.keys()], [undefined], "a new variable that was never added stays a draft");

  editor.type("G", { draft: "1+" });
  for (let attempt = 0; attempt < 2; attempt += 1) {
    const { name, problem } = await editor.command();
    assert.equal(name, "G");
    assert.equal(problem.expression.start, 2);
    assert.equal(editor.drafts.get("G").failure.problem, problem);
  }
  editor.type("G", { draft: " " });
  assert.equal((await editor.command()).name, "G");
  assert.equal(editor.refusal("G").info.blank, true);
  editor.type("G", { draft: "Kint*2", rename: "Kp" });
  assert.equal((await editor.command()).name, "G");
  assert.match(editor.drafts.get("G").renameError, /이미 정의된/);
  editor.type("G", { rename: "G" });
  assert.equal(await editor.command(), null);
});

test("a command adds a new variable once it has a name and a value", async () => {
  const editor = await draftEditor({ Kp: 2 });
  editor.type(undefined, { newName: "gain", draft: "2*Kp" });
  editor.type("Kp", { draft: "gain0 + 1" });
  assert.equal((await editor.command()).name, "Kp");
  editor.type("Kp", { draft: "3" });
  assert.equal(await editor.command(), null);
  assert.deepEqual([editor.source("gain"), editor.source("Kp"), editor.drafts.size], ["2*Kp", 3, 0]);

  // Neither a wrong formula nor a name in use loses what was typed or lets the command go on.
  for (const fields of [{ newName: "wrong", draft: "1+" }, { newName: "Kp", draft: "5" }]) {
    editor.type(undefined, fields);
    const refused = await editor.command();
    assert.deepEqual([refused.name, refused.explained], [undefined, true]);
    const { newName, draft } = editor.drafts.get(undefined);
    assert.deepEqual({ newName, draft }, fields);
  }
  assert.equal(editor.source("Kp"), 3);

  editor.type(undefined, { newName: "late", draft: "1" });
  const command = editor.command();
  editor.type(undefined, { newName: "later" });
  assert.equal(await command, null);
  assert.deepEqual([editor.source("late"), editor.drafts.get(undefined).newName], [1, "later"], "text typed while it was added stays");
});

test("every variable edit on its way counts as unsaved, and a command waits for it and stops if it is refused", async () => {
  const rows = text => pastedVariableRows(text);
  const paths = {
    add: (editor, wrong) => {
      editor.type(undefined, { newName: "gain", draft: wrong ? "1+" : "2*Kp" });
      return editor.add();
    },
    value: (editor, wrong) => {
      editor.type("Kp", { draft: wrong ? "1+" : "5" });
      return editor.submit("Kp", "value");
    },
    name: (editor, wrong) => {
      editor.type("Kp", { rename: wrong ? "Ki" : "Kq" });
      return editor.submit("Kp", "name");
    },
    remove: (editor, wrong) => editor.remove(wrong ? "Kp" : "Ki"),
    paste: (editor, wrong) => {
      const pasted = rows("a = 1\nb = 2");
      editor.type(undefined, { pasted });
      return editor.paste(pasted, [{ op: "setVariable", name: "a", value: wrong ? "1+" : 1 }]);
    },
  };
  const left = {
    add: draft => [draft.newName, draft.draft, draft.failure.action], value: draft => [draft.draft, draft.failure.action],
    name: draft => [draft.rename, /이미 정의된/.test(draft.renameError)], remove: draft => [draft.failure.action, draft.failure.problem.reason],
    paste: draft => [draft.pasted.length],
  };
  const notes = {
    add: ["value", "실행 안 함 · 새 변수 gain: 입력 오류"], value: ["value", "실행 안 함 · 변수 Kp: 입력 오류"],
    name: ["name", "실행 안 함 · 변수 Kp: 입력 오류"], remove: ["value", "실행 안 함 · 변수 Kp: 삭제할 수 없음"],
    paste: ["review", "실행 안 함 · 붙여넣은 변수: 입력 오류"],
  };
  const expected = { add: ["gain", "1+", "edit"], value: ["1+", "edit"], name: ["Ki", true], remove: ["delete", "inUse"], paste: [2] };
  for (const [path, begin] of Object.entries(paths)) for (const wrong of [false, true]) {
    const editor = await draftEditor({ Kp: 2, Ki: "Kp*3" });
    const label = `${path} ${wrong ? "refused" : "accepted"}`;
    const { revision } = editor.sheet;
    const gate = Promise.withResolvers();
    editor.hold = gate.promise;
    begin(editor, wrong);
    assert.equal(hasUnsavedWork(revision, { disk: { revision } }, { waiting: editor.waiting > 0, variableDrafts: editor.drafts }), true, label);
    let settled = false;
    const command = editor.command().finally(() => { settled = true; });
    await new Promise(setImmediate);
    assert.equal(settled, false, label + " is waited for");
    gate.resolve();
    const refused = await command;
    assert.equal(editor.waiting, 0, label);
    if (wrong) {
      const at = path === "add" || path === "paste" ? undefined : "Kp";
      assert.deepEqual([refused.name, refused.explained], [at, path !== "paste"], label);
      assert.deepEqual(left[path](editor.drafts.get(at)), expected[path], label);
      const { info, field, live } = editor.refusal(at);
      assert.deepEqual([field, refusedText("실행", [], info), live()], [...notes[path], true], label);
      editor.type(at, { draft: "" });
      assert.equal(live(), false, label + " and changed");
      assert.equal(editor.sheet.revision, revision, label);
    } else {
      assert.equal(refused, null, label);
      assert.equal(editor.drafts.size, 0, label);
      assert.notEqual(editor.sheet.revision, revision, label);
    }
  }
});

test("queued additions that are refused all come back, and a refused value is found after its rename", async () => {
  const editor = await draftEditor({ Kp: 2 });
  for (const [newName, draft] of [["a", "1+"], ["b", "2+"], ["c", "3+"]]) {
    editor.type(undefined, { newName, draft });
    editor.add();
  }
  assert.equal((await editor.command()).name, undefined);
  const { newName, draft, notice } = editor.drafts.get(undefined);
  assert.deepEqual([newName, draft], ["a", "1+"]);
  assert.match(notice, /b = 2\+.*c = 3\+/);
  editor.drafts = new Map();

  editor.type("Kp", { draft: "1+", rename: "Kq" });
  const refused = await editor.command();
  assert.equal(refused.name, "Kq");
  assert.equal(editor.drafts.get("Kq").draft, "1+");
});

test("an earlier outcome keeps the text typed after it was submitted", async () => {
  const editor = await draftEditor({ Kp: 2 });
  const hold = () => {
    const gate = Promise.withResolvers();
    editor.hold = gate.promise;
    return gate.resolve;
  };
  const enter = text => {
    editor.type("Kp", { draft: text });
    return editor.submit("Kp", "value");
  };
  let release = hold();
  let first = enter("9");
  assert.equal(editor.submit("Kp", "value"), undefined, "Enter again sends nothing");
  editor.type("Kp", { draft: "10" });
  release();
  await first;
  assert.equal(editor.source("Kp"), 9);
  assert.equal(editor.drafts.get("Kp").draft, "10");
  assert.equal(editor.drafts.get("Kp").base, editor.sheet.layout.variables.Kp);
  assert.equal(await editor.command(), null);
  assert.equal(editor.source("Kp"), 10);
  assert.equal(editor.drafts.size, 0);

  // Typing the old value again is an edit too, and an earlier refusal does not block a later value.
  for (const [submitted, next] of [["11", "10"], ["1+", "12"]]) {
    release = hold();
    first = enter(submitted);
    editor.type("Kp", { draft: next });
    const command = editor.command();
    release();
    assert.equal(await command, null);
    assert.equal(editor.source("Kp"), Number(next));
    assert.equal(editor.drafts.size, 0);
  }

  // Undo and outside changes still discard a draft that nothing submitted.
  editor.type("Kp", { draft: "13" });
  assert.equal(pruneVariableDrafts(editor.drafts, { Kp: { source: 1, value: 1 } }).size, 0);
});
