import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { applyVariableExtraction, canRestoreExtractionFocus, extractionTargets } from "./extract-variable.js";
import { canEditPartValues, dismissPartValues, fieldKeys, isComposing, keepValueDraft, labelDraftSubmission, labelSubmitKey, opensNamePopover, partFieldOwner, variableRowKeys, pruneVariableDraftsAfterEdit, queuedFieldOps } from "./field-edits.js";
import { EMPTY_SELECTION, arrayText, clockParameterOps, clockProperty, errorNotice, expressionProblem, failureText, fieldCommits, pruneVariableDrafts, renameOps, renamedSweepForm, subcircuitFailureText, undoRenamed, updateVariableDraft } from "./rules.js";
import { PARAMETER_LABELS, formatSI, parseSI, scalarInput } from "./parts.js";
import { clockFields, commonValueFields, parameterFields, setParameter } from "./value-fields.js";
import { apply, call, root, send, sourceFunction } from "./fixtures.mjs";
import { editorSheet, ownEntry, subcircuitTrail } from "./subcircuits.js";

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

test("only labels and the three meters open a name popover on double-click", () => {
  for (const type of ["label", "voltageProbe", "voltmeter", "ammeter"]) {
    assert.equal(opensNamePopover(type), true, type);
  }
  for (const type of ["resistor", "comparator", "multiply", "divide", "ground", "transferFunction", "subcircuit"]) {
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
  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const file = "buck.litzsim", revision = "r", sweepId = "s";
  const latest = { current: { sheet: { revision }, storage: { file } } };
  let field, plans = 0;
  const screenRoot = { current: { querySelector: selector => selector === "[data-circuit-draft]" && field } };
  const adapter = { async call() { plans++; field = true; return { ops: [] }; } };
  const run = new Function("latest", "screenRoot", "file", "adapter", "ac", `
    const withCommittedInputs = task => task(), refreshDisk = async () => true;
    const sameFile = (a, b) => a === b;
    ${sourceFunction(editor, "runTuningCommand")}
    return runTuningCommand;
  `)(latest, screenRoot, file, adapter, { result: { done: true, sweepId } });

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

test("subcircuit diagnostic highlights leave rotation and subsequent selection tied to the original selection", async () => {
  const sheet = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const functions = ["applySubcircuitName", "setSelected", "setError", "perform", "rotateSelection"]
    .map(name => sourceFunction(editor, name)).join("\n");
  const applyNow = async ops => {
    const result = await send("apply", { document: sheet.document, expectedRevision: sheet.revision, ops });
    if (!result.ok) throw result.error;
    return result.document;
  };
  const run = new Function("sheet", "applyNow", "ownEntry", "subcircuitFailureText", "failureText", "errorNotice", "EMPTY_SELECTION", `
    const ref = current => ({ current });
    const latest = ref({ sheet }), queue = ref(Promise.resolve()), waiting = ref(0);
    const selectionVersion = ref(0), errorSeq = ref(0);
    const noop = () => {};
    const requestAnimationFrame = noop, setBusy = noop, setErrorNotice = noop, setMenuWire = noop;
    const setSubcircuitNameEdit = noop, confirmShortedSources = noop, revealParts = noop;
    let selected = EMPTY_SELECTION, diagnosticParts = null;
    const setSelection = next => { selected = next; };
    const setDiagnosticParts = parts => { diagnosticParts = parts; };
    const edit = ops => perform(() => applyNow(ops));
    ${functions}
    return {
      select: parts => setSelected({ ...EMPTY_SELECTION, parts }),
      refuse: () => applySubcircuitName({
        sheet, selectionVersion: selectionVersion.current,
        operation: { op: "createSubcircuit", ids: selected.parts },
      }, "Loop"),
      state: () => ({ selection: selected.parts, diagnosticParts }),
      rotate: rotateSelection,
    };
  `)(sheet, applyNow, ownEntry, subcircuitFailureText, failureText, errorNotice, EMPTY_SELECTION);
  run.select(["PI_I", "REF"]);
  await run.refuse();
  assert.deepEqual(run.state(), { selection: ["PI_I", "REF"],
    diagnosticParts: ["PI_I", "PWM", "LOAD", "REF", "ZOH_I", "ZOH_V"] });
  const rotated = await run.rotate();
  assert.deepEqual(rotated.layout.PWM, sheet.document.layout.PWM);
  assert.notDeepEqual(rotated.layout.REF, sheet.document.layout.REF);
  assert.equal(run.state().diagnosticParts, null);
  await run.refuse();
  run.select(["PWM"]);
  assert.deepEqual(run.state(), { selection: ["PWM"], diagnosticParts: null });
});

function partEditHarness(callCore, initial = 1100, otherPart, panel) {
  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const popover = editor.slice(editor.indexOf("function PartValuePopover"));
  const functions = [
    sourceFunction(editor, "perform"), sourceFunction(editor, "applyEdit"), sourceFunction(editor, "acceptEdit"),
    sourceFunction(editor, "applyNow"), sourceFunction(editor, "editValue"), sourceFunction(editor, "editExtraction"),
    sourceFunction(editor, "restorePartEdit"), sourceFunction(editor, "restoreEdit"), sourceFunction(popover, "dismiss"),
    sourceFunction(editor, "restoreSheet"), sourceFunction(editor, "followVariableRename"),
  ].join("\n");
  return new Function("fieldCommits", "dismissPartValues", "failureText", "queuedFieldOps", "undoRenamed",
    "applyVariableExtraction", "editorSheet", "subcircuitTrail", "callCore", "initial", "otherPart", "panel", `
    const ref = current => ({ current });
    const noop = () => {};
    const cameraKey = trail => trail.map(({ id }) => id).join("/");
    const toSheet = source => Object.assign(source, editorSheet(source.document, source.layout ?? { revision: source.revision }));
    const setError = noop, setBusy = noop, setSwitchingCircuit = noop, setExtractNotice = noop;
    const setHoverSegment = noop, keepSelection = noop, requestAnimationFrame = noop, clearWire = noop, setSuggestion = noop;
    const adapter = { call: async (...args) => {
      const response = await callCore(...args);
      if (!response?.sheet) return response;
      const { document, layout } = toSheet(response.sheet);
      return { ...response, document, layout };
    } };
    const queue = ref(Promise.resolve()), waiting = ref(0);
    const screenRoot = ref(null), fitPending = ref(false);
    const request = ref(null), form = ref(null);
    const drafts = new Map(), lastField = ref("value");
    const commits = fieldCommits();
    const sheet = toSheet(panel?.sheet ?? { document: { parts: { R1: initial, ...(otherPart && { R2: otherPart }) } }, revision: String(initial) });
    const history = panel?.history ?? [{ previous: { parts: { R1: 1000 } }, next: sheet.document }];
    const redoHistory = [{ previous: sheet.document, next: { parts: { R1: 1300 } } }];
    const session = { before: sheet, history, redoHistory };
    const activePartEdit = ref(panel ? null : session);
    const latest = ref({ sheet, history, redoHistory });
    const commit = (sheet, history, redoHistory) => Object.assign(latest.current, { sheet, history, redoHistory });
    const restore = () => restorePartEdit(session);
    const close = () => { activePartEdit.current = null; };
    ${functions}
    return {
      type(value) {
        commits.clear("value");
        let unapplied = true;
        drafts.set("value", {
          submit: () => commits.run("value", () => perform(async () => {
            try {
              await applyEdit("apply", { value }, { kind: "setParameter", partSession: session });
              unapplied = false;
              return true;
            } catch {
              return false;
            }
          })),
          hasDraft: () => unapplied,
        });
      },
      enter: () => dismiss("enter"),
      registerDraft(submission) { drafts.set("value", submission); },
      setExternalSheet(sheet) { latest.current.sheet = toSheet(sheet); },
      enqueue: task => perform(task),
      editValue: (operations, onApplied, id = "R1") => editValue(id, operations, onApplied, panel ? undefined : session),
      extract: (session, field, name) => editExtraction(session, field, name),
      undo: () => restoreEdit("undo"),
      commits,
      escape: () => dismiss("escape"),
      settled: () => queue.current,
      isOpen: () => Boolean(activePartEdit.current),
      current: () => latest.current,
      original: { history, redoHistory },
    };
  `)(fieldCommits, dismissPartValues, failureText, queuedFieldOps, undoRenamed,
    applyVariableExtraction, editorSheet, subcircuitTrail, callCore, initial, otherPart, panel);
}

function editResponse(current, value) {
  const revision = typeof value === "object" ? JSON.stringify(value) : String(value);
  return {
    sheet: { document: { parts: { R1: value } }, revision },
    receipt: { beforeRevision: current, afterRevision: revision, created: [], deleted: [], renamed: {} },
  };
}

test("Esc keeps pre-popover undo and redo history when a field edit queues during snapshot restoration", async () => {
  const applying = Promise.withResolvers();
  const restoreStarted = Promise.withResolvers();
  const restoring = Promise.withResolvers();
  const operations = [];
  const ui = partEditHarness(async (operation, input) => {
    operations.push([operation, input.value ?? input.previous.parts.R1]);
    if (input.value === 2200) await applying.promise;
    if (operation === "undo") {
      restoreStarted.resolve();
      await restoring.promise;
      return editResponse(input.expectedAfter, input.previous.parts.R1);
    }
    return editResponse(input.expectedRevision, input.value);
  });

  ui.type(2200);
  const first = ui.enter();
  const escaped = ui.escape();
  applying.resolve();
  await restoreStarted.promise;

  ui.type(3300);
  const afterEscape = ui.enter();
  restoring.resolve();

  assert.equal(await first, false);
  assert.equal(await escaped, true);
  await afterEscape;
  await ui.settled();
  assert.deepEqual(operations, [["apply", 2200], ["undo", 1100]]);
  assert.equal(ui.current().sheet.revision, "1100");
  assert.equal(ui.current().history, ui.original.history);
  assert.equal(ui.current().redoHistory, ui.original.redoHistory);
  assert.equal(ui.isOpen(), false);
});

test("a second Enter closes when the latest field edit is accepted", async () => {
  const started = Promise.withResolvers();
  const applying = Promise.withResolvers();
  const calls = [];
  const ui = partEditHarness(async (_, input) => {
    calls.push(input.value);
    if (input.value === 2200) {
      started.resolve();
      await applying.promise;
    }
    return editResponse(input.expectedRevision, input.value);
  });

  ui.type(2200);
  const first = ui.enter();
  await started.promise;
  ui.type(3300);
  const second = ui.enter();
  applying.resolve();

  await first;
  assert.equal(await second, true);
  await ui.settled();
  assert.deepEqual(calls, [2200, 3300]);
  assert.equal(ui.current().sheet.revision, "3300");
  assert.equal(ui.isOpen(), false);
});

test("a failed Escape restoration leaves the popover editable", async () => {
  const applying = Promise.withResolvers();
  const ui = partEditHarness(async (operation, input) => {
    if (operation === "undo") throw Error("snapshot rejected");
    if (input.value === 2200) await applying.promise;
    return editResponse(input.expectedRevision, input.value);
  });

  ui.type(2200);
  const first = ui.enter();
  ui.type(3300);
  applying.resolve();
  assert.equal(await first, false);

  assert.equal(await ui.escape(), false);
  assert.equal(ui.isOpen(), true);
  assert.equal(await ui.enter(), true);
  assert.equal(ui.current().sheet.revision, "3300");
});

function renderValueField(name, ui, props) {
  const properties = readFileSync(new URL("./properties.jsx", import.meta.url), "utf8");
  const component = sourceFunction(properties, name);
  const renderStart = { SumProperties: "  return <>", ValueSelect: "  const control =" };
  const prefix = component.slice(0, component.indexOf(renderStart[name] ?? "  return <ValueField"));
  const states = [];
  let cursor = 0;
  let effects;
  const useState = initial => {
    const slot = cursor++;
    if (!(slot in states)) states[slot] = typeof initial === "function" ? initial() : initial;
    return [states[slot], next => { states[slot] = typeof next === "function" ? next(states[slot]) : next; }];
  };
  const React = {
    useState, useRef: current => useState(() => ({ current }))[0], useContext: () => true,
    useLayoutEffect(effect, deps) {
      const [previous, record] = useState(null);
      if (previous?.every((value, i) => Object.is(value, deps[i]))) return;
      record(deps);
      effects.push(effect);
    },
  };
  const render = new Function("React", "arrayText", "useFieldCommit", "usePartValueDraft", "CompactValues",
    "PARAMETER_LABELS", "setParameter", "keepValueDraft", "expressionProblem", "formatSI", "parseSI", "scalarInput", "useEditPreview", "ownEntry", "fieldKeys",
    `${sourceFunction(properties, "useValueDraft")}\n${prefix}
    return submission;\n}\nreturn ${name};`)(
    React, arrayText, () => ({ run: handler => ui.commits.run("field", handler), clear: () => ui.commits.clear("field") }),
    (_, submission) => ui.registerDraft(submission), null, PARAMETER_LABELS, setParameter, keepValueDraft, expressionProblem,
    formatSI, parseSI, scalarInput, () => null, ownEntry, fieldKeys,
  );
  return (id = "R1") => {
    cursor = 0;
    effects = [];
    const { document } = ui.current().sheet;
    const editValue = (operations, onApplied) => ui.editValue(operations, onApplied, id);
    const scope = { document, owner: id, restoreVersion: 0, editValue };
    const parameters = document.parts[id]?.parameters;
    const field = render(props ? props(scope) : name === "NumberField"
      ? { ...scope, name: "resistance_ohm", value: parameters.resistance_ohm,
        operations: (value, _, id) => [{ op: "setParameter", id, key: "resistance_ohm", value }] }
      : { ui: {}, fields: parameterFields({ type: "sum", parameters }), name: "coefficients", value: parameters.coefficients, scope });
    effects.forEach(effect => effect());
    return field;
  };
}

for (const [name, accepted] of [["L_ph", true], ["pi", false]]) {
  test(`a delayed ${accepted ? "accepted" : "rejected"} extraction leaves another value draft unsubmitted`, async () => {
    const start = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
    const sheet = await apply(start, [{ op: "add", type: "resistor", grid: [-9, 3] }]);
    const session = { ...extractionTargets(sheet, ["L1"]), sheet };
    const release = Promise.withResolvers();
    const started = Promise.withResolvers();
    const requests = [];
    const ui = partEditHarness(async (operation, request) => {
      requests.push(request.ops);
      const result = await send(operation, request);
      if (requests.length === 1) {
        started.resolve();
        await release.promise;
      }
      if (!result.ok) throw Error(result.error.message);
      return { ...result, sheet: { ...result, revision: result.layout.revision } };
    }, undefined, undefined, { sheet, history: [] });
    const render = renderValueField("NumberField", ui);
    const resistor = render();
    const document = { body: {} };
    const panelInput = {};
    const frames = [];
    const focus = target => {
      if (document.activeElement === panelInput && target !== panelInput) void resistor.submit();
      document.activeElement = target;
    };
    const canvas = { focus: () => focus(canvas) };
    const form = { ownerDocument: document, contains: node => node === input };
    const input = { form, focus: () => focus(input) };
    focus(input);
    const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
    const popup = readFileSync(new URL("./extract-variable.jsx", import.meta.url), "utf8");
    let opened = session;
    const close = new Function("setExtractEdit", "requestAnimationFrame", "document", "scrollRef", `
      ${sourceFunction(editor, "closeExtraction")}
      return closeExtraction;
    `)(update => { opened = update(opened); }, callback => frames.push(callback), document, { current: canvas });
    let problem;
    const submit = new Function("stale", "name", "submitting", "setPending", "field", "apply", "input", "close",
      "setProblem", "expressionProblem", "canRestoreExtractionFocus", "canvas", `
      ${sourceFunction(popup, "closeWithFocus")}
      ${sourceFunction(popup, "submit")}
      return submit;
    `)(false, name, { current: false }, () => {}, session.values[0], (field, name) => ui.extract(session, field, name),
      { current: input }, restore => close(session, restore), value => { problem = value; }, expressionProblem,
      canRestoreExtractionFocus, canvas);

    const pending = submit({ preventDefault() {} });
    await started.promise;
    focus(panelInput);
    resistor.change("12k");
    release.resolve();
    await pending;
    frames.forEach(callback => callback());
    await ui.settled();

    assert.equal(document.activeElement, panelInput);
    assert.equal(opened, accepted ? null : session);
    assert.equal(problem, accepted ? undefined : "Invalid or reserved variable name");
    assert.equal(requests.length, 1);
    assert.equal(ui.current().sheet.document.parts.L1.parameters.inductance_H,
      accepted ? name : sheet.document.parts.L1.parameters.inductance_H);
    assert.equal(ui.current().sheet.document.parts.R1.parameters.resistance_ohm, sheet.document.parts.R1.parameters.resistance_ohm);
    assert.equal(render().draft, "12k");
  });
}

test("a single sampler applies a queued PWM reference after the sampling position changes", async () => {
  const start = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  const sheet = await apply(start, [{ op: "add", type: "pwm", grid: [-9, 3] }]);
  const id = "ZOH_V";
  const part = sheet.document.parts[id];
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === id);
  const fields = clockFields(clockProperty(part, symbol));
  const started = Promise.withResolvers();
  const release = Promise.withResolvers();
  const calls = [];
  const ui = partEditHarness(async (operation, input) => {
    const response = await call(operation, input);
    calls.push(input.ops[0].value);
    if (calls.length === 1) {
      started.resolve();
      await release.promise;
    }
    return { ...response, sheet: { ...response, revision: response.layout.revision } };
  }, undefined, undefined, { sheet, history: [] });
  const select = name => renderValueField("ValueSelect", ui, scope => ({
    ...fields.find(field => field.name === name), scope,
  }))(id);
  const position = select("mode");
  const pwm = select("pwm");
  position.change("onCenter");
  const moved = position.submit();
  await started.promise;
  pwm.change("PWM1");
  const changed = pwm.submit();
  release.resolve();

  assert.equal(await moved, true);
  assert.equal(await changed, true);
  assert.deepEqual(calls, [
    { mode: "onCenter", pwm: "PWM" },
    { mode: "onCenter", pwm: "PWM1" },
  ]);
  assert.deepEqual(ui.current().sheet.document.parts[id].parameters.soc, calls[1]);
});

test("a batch field shows a queued target refusal after undo and lets Escape clear it", async () => {
  const start = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  const before = await apply(start, [
    { op: "add", type: "inductor", grid: [-9, 3] },
    { op: "add", type: "inductor", grid: [-4, 3] },
  ]);
  const edited = await call("apply", {
    document: before.document, expectedRevision: before.revision,
    ops: [{ op: "setParameter", id: "L1", key: "inductance_H", value: "90u" }],
  });
  const sheet = { ...edited, revision: edited.layout.revision };
  const history = [{ previous: before.document, next: sheet.document, receipt: edited.receipt }];
  const ids = ["L2", "L3"];
  const started = Promise.withResolvers();
  const release = Promise.withResolvers();
  const operations = [];
  const ui = partEditHarness(async (operation, input) => {
    operations.push(operation);
    const response = await call(operation, input);
    started.resolve();
    await release.promise;
    return { ...response, sheet: { ...response, revision: response.layout.revision } };
  }, undefined, undefined, { sheet, history });
  const field = renderValueField("NumberField", ui, scope => ({
    ...scope, batch: true, ...commonValueFields(ui.current().sheet, ids).fields[0],
  }));

  ui.undo();
  await started.promise;
  const draft = field(ids);
  draft.change("150u");
  const enter = draft.submit();
  assert.equal(draft.submit(), enter); // Tab blur joins the pending Enter.
  release.resolve();

  assert.equal(await enter, false);
  assert.deepEqual(operations, ["undo"]);
  assert.deepEqual(ui.current().sheet.document, before.document);
  assert.equal(field(ids).draft, "150u");
  assert.equal(field(ids).problem, "회로가 바뀌었습니다. 초안을 확인하고 다시 적용하세요.");
  assert.equal(await ui.commits.accepted(), false);
  field(ids).change(null);
  assert.equal(await ui.commits.accepted(), true);
});

test("the common sine Peak field rejects the same negative numeric input as a single Peak", async () => {
  const start = await call("inspect", { file: `${root}examples/three-phase-dq.litzsim` });
  const sheet = await apply(start, []);
  const ids = Object.keys(sheet.document.parts).filter(id => sheet.document.parts[id].type === "sine").slice(0, 2);
  const field = commonValueFields(sheet, ids).fields.find(field => field.name === "amplitude_V");
  let calls = 0;
  const ui = partEditHarness(async () => { calls += 1; }, undefined, undefined, { sheet, history: [] });
  const render = renderValueField("NumberField", ui, scope => ({
    ...scope, ...field, batch: true,
  }));
  const draft = render(ids);
  draft.change("-100");
  assert.equal(await draft.submit(), false);
  assert.equal(calls, 0);
  assert.equal(render(ids).problem, "0 이상의 유한한 전압을 입력하세요.");
});

test("a numeric blur queued before selection changes still applies to the original part", async () => {
  const diskCheck = Promise.withResolvers();
  const otherPart = { parameters: { resistance_ohm: 4700 } };
  const requests = [];
  const ui = partEditHarness(async (_, input) => {
    requests.push(...input.ops);
    const response = editResponse(input.expectedRevision, { parameters: { resistance_ohm: 2200 } });
    response.sheet.document.parts.R2 = otherPart;
    return response;
  }, { parameters: { resistance_ohm: 1000 } }, otherPart);
  const field = renderValueField("NumberField", ui);
  ui.enqueue(() => diskCheck.promise);
  field().change("2200");
  const submitted = field().submit();
  field("R2");
  assert.equal(field("R2").draft, "4.7k");
  diskCheck.resolve();

  assert.equal(await submitted, true);
  assert.deepEqual(requests, [{ op: "setParameter", id: "R1", key: "resistance_ohm", value: 2200 }]);
  assert.equal(field("R2").draft, "4.7k");
});

for (const [name, key, initial, submitted, accepted, newer] of [
  ["SumProperties", "inputs", "|+-", "|++", "|++", "|--"],
  ["ArrayField", "coefficients", [1, 2], "3, 4", [3, 4], "5, 6"],
]) {
  test(`${name} keeps a newer draft after its own response and clears an error after an external value change`, async () => {
    const started = Promise.withResolvers();
    const response = Promise.withResolvers();
    const ui = partEditHarness(async (_, input) => {
      if (input.ops[0].value === "invalid") throw Error("rejected");
      assert.equal(input.ops[0].value, submitted);
      started.resolve();
      await response.promise;
      return editResponse(input.expectedRevision, { parameters: { [key]: accepted } });
    }, { parameters: { [key]: initial } });
    const field = renderValueField(name, ui);
    field().change(submitted);
    const pending = field().submit();
    await started.promise;
    field().change(newer);
    response.resolve();
    assert.equal(await pending, true);
    assert.equal(field().draft, newer);

    field().change("invalid");
    assert.equal(await field().submit(), false);
    assert.equal(field().problem, "rejected");
    ui.setExternalSheet(editResponse(ui.current().sheet.revision, { parameters: { [key]: initial } }).sheet);
    field();
    assert.equal(field().draft, key === "inputs" ? initial : arrayText(initial));
    assert.equal(field().problem, null);
    assert.equal(await ui.commits.accepted(), true);
  });
}

test("resubmitting the original sum value waits for the first apply and then closes at the original value", async () => {
  const started = Promise.withResolvers();
  const response = Promise.withResolvers();
  const calls = [];
  const ui = partEditHarness(async (_, input) => {
    const [{ value }] = input.ops;
    calls.push(value);
    if (value === "|++") {
      started.resolve();
      await response.promise;
    }
    return editResponse(input.expectedRevision, { parameters: { inputs: value } });
  }, { parameters: { inputs: "|+-" } });
  const field = renderValueField("SumProperties", ui);

  field().change("|++");
  field();
  const first = ui.enter();
  await started.promise;
  field().change("|+-");
  field();
  const second = ui.enter();
  response.resolve();

  await first;
  assert.equal(await second, true);
  assert.deepEqual(calls, ["|++", "|+-"]);
  assert.equal(ui.current().sheet.document.parts.R1.parameters.inputs, "|+-");
  assert.equal(ui.isOpen(), false);
});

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
  const sheet = value => ({ document: { parts: { R1: { parameters: { resistance_ohm: value } } } } });
  const ui = partEditHarness(null, undefined, undefined, { sheet: sheet("B"), history: [] });
  let variableRename;
  const render = renderValueField("NumberField", ui, scope => ({
    ...scope, variableRename, name: "resistance_ohm", value: scope.document.parts.R1.parameters.resistance_ohm,
  }));
  render().change("12");
  for (const [name, newName] of [["B", "Load"], ["Load", "B"]]) {
    variableRename = { name, newName };
    ui.setExternalSheet(sheet(newName));
    render();
    assert.equal(render().draft, "12");
  }
  variableRename = undefined;
  ui.setExternalSheet(sheet(5));
  render();
  assert.equal(render().draft, "5");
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
