// Run after `cargo build --release`: node --test "plugin/*.test.mjs"
import assert from "node:assert/strict";
import { frequencyCurve, responseAt, responseAxis, responsePath } from "./frequency-response.js";
import { acMessage, pointWarnings } from "./ac-sweep.js";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { previewRequest, requestEdit } from "./edit-preview.js";
import { coefficientSlots, expandedExpressionLatex, slotCoefficients, transferExpression, transferLatex, transferNames, transferParameterOps } from "./transfer-function.js";
import { exampleDrawings, openCircuits, startRequest } from "./host.mjs";
import {
  TRACE_COLORS, addPlotSignal, applyToAll, autoRange, axisUnits, changePlotSignals, defaultRun, formatValue, keepSignals, keepView, niceStep, panRange, readTimeAxis, ticks, toggleSignalAxis,
  hangulToKeys, plotChannelSelection, plotDragDelta, plotRanges, plotSignalLabel, renamePlotSignal, resetPlotRanges, searchPlotChannels, setPlotChannels, showsTimeAxis, tickLabels, timeAxisProblem, zoomAxis, zoomRange,
} from "./plot.js";
import { CATEGORIES, CHOICES, DUTY_UPDATE_LABELS, PARAMETER_LABELS, PARTS, RECORDING_LABELS, ROTATE_SHORTCUT, formatSI, libraryCategories, partLabel, partShortcuts, readShortcuts, scalarInput, shortcutOf, shortcutProblem, tileId, writeShortcuts } from "./parts.js";
import {
  arrayText, clipboardShortcut, clockOptions, clockParameterOps, clockProperty, clockReferenceLabel, clockReferences, clockTiming, deleteSelection, diskChange, editorNotices, errorNotice, failureText,
  hasUnsavedWork, inheritedClockText, initialClock, integrationStepText, isDirty, isDiskDirty, nearestPair, partStateActions, partStateShortcut, pasteClipboard, pasteNotice, renameOps, stepLimitText, sweepWarningText,
  recordedParts, recordingActions, renameProblem, renamedIds, runBlockReason, runFailureText, runInProgressText, samplingPositions, selectInBox, selectedSegmentIndex, selectionBox, sourcePreviewRequest, startNotice, subcircuitFailureText,
  undoRenamed, handleAt, handleOp, routeHandles, startsWireDrag, wireStyle, SNAP_DISTANCE, ambiguousText, checkConnection, connectOp, wireHint, wirePath, wireSelectionAt, wireShape, wireSource, wireTarget, yieldNotice,
  DEFAULT_VIEW, PANEL_SHORTCUTS, VIEW_KEY, clampPanelWidth, fieldCommits, libraryGroups, measurementRows, panelShortcut, pruneVariableDrafts, revealAxis, toggleAllGroups, toggleGroup, toggleLeftView, updateVariableDraft, variableEdit, viewSession, viewSettings, viewStore,
  coreCall, exampleGroups, expressionProblem, settingProblem, sweepInterval, warningPartIds, waveViewSession, waveViewSettings,
} from "./rules.js";
import { apply, call, memoryStorage, root, send, stateCall } from "./fixtures.mjs";
import { canUseImportedValues, definitionUseLabel, editorSheet, expandBlockReason, locatedPart, ownEntry, scopedRequest, subcircuitTrail } from "./subcircuits.js";
import { definitionDefaults, parameterFields, valueParameters } from "./value-fields.js";

test("only yielded routes get a band and a scoped count in the status hint", () => {
  const clear = { scope: null, netId: "input", before: "fixed", after: "auto" };
  const ground = { ...clear, netId: "ground", yielded: true };
  assert.equal(yieldNotice({ routeChanges: [clear] }), null);
  const preview = yieldNotice({ routeChanges: [clear, ground] }, true);
  assert.deepEqual(preview.changes, [ground]);
  assert.equal(preview.label + preview.action, "ground 배선을 자동으로 바꿈 · Esc 취소");
  const two = yieldNotice({ routeChanges: [ground, { ...clear, yielded: true }] });
  assert.equal(two.label + two.action, "ground, input 배선 2개를 자동으로 바꿈 · Ctrl+Z로 되돌리기");
  const many = yieldNotice({ routeChanges: [ground, { ...ground, scope: "A" }, { ...ground, scope: "B" }] });
  assert.equal(many.label + many.action, "ground 등 3개 네트를 자동 배선으로 전환 · Ctrl+Z로 되돌리기");
});

test("subcircuit actions present current block and port state and use paths returned by the core", async () => {
  const opened = await call("inspect", { file: `${root}examples/pfc-cllc-system.litzsim` });
  const { document } = opened;
  assert.equal(expandBlockReason({ rootDocument: document }, document.parts.X2), undefined);
  const disabled = await apply(opened, [{ op: "setState", id: "X2", state: "disabled" }]);
  assert.equal(expandBlockReason({ rootDocument: disabled.document }, disabled.document.parts.X2), "블록을 활성으로 되돌린 뒤 펼치세요.");
  const port = await call("apply", { document, in: "CLLC", expectedRevision: opened.revision,
    ops: [{ op: "setState", id: "bus", state: "disabled" }] });
  assert.equal(expandBlockReason({ rootDocument: port.document }, port.document.parts.X2), "정의 안의 포트를 활성으로 되돌린 뒤 펼치세요.");
  assert.equal(port.layout.symbols.find(symbol => symbol.id === "bus").meterMark, undefined);
  assert.equal(expandBlockReason({ rootDocument: document, scope: "PFC" }, document.subcircuits.PFC.parts.X1),
    "회로 최상위의 블록만 펼칠 수 있습니다.");

  const stage = await call("layout", { document, in: "PFC" });
  const off = await call("apply", { document, in: "PFC", expectedRevision: opened.revision,
    ops: [{ op: "setState", id: "X1", state: "disabled" }] });
  // A signal input ends in one filled head where its lead meets the body, and an output has none.
  // The head is a stroke of the symbol, so a disabled block keeps it and dims with the rest.
  const heads = (layout, pin) => {
    const symbol = layout.symbols.find(symbol => symbol.id === "X1");
    const tip = layout.pins[pin].at.map((n, axis) => n - symbol.center[axis]);
    const lead = symbol.strokes.find(({ kind, points }) => kind === "polyline" && points.length === 2 && points.some(at => String(at) === String(tip)));
    const [x, y] = lead.points.find(at => String(at) !== String(tip));
    const span = [Math.min(x, tip[0]) - 2, Math.max(x, tip[0]) + 2];
    return [[x, y], symbol.strokes.filter(({ kind, points }) => kind === "filledTriangle"
      && points.every(at => at[0] >= span[0] && at[0] <= span[1] && Math.abs(at[1] - y) <= 2))];
  };
  for (const layout of [stage, off.layout]) {
    const [[x, y], input] = heads(layout, "X1.CS1");
    assert.deepEqual(input.map(head => head.points), [[[x - 6, y + 2], [x - 2, y], [x - 6, y - 2]]]);
    assert.deepEqual(heads(layout, "X1.Cmp1H")[1], []);
    assert.equal(layout.pins["X1.CS1"].blockArrow, undefined);
  }
  assert.equal(off.layout.symbols.find(s => s.id === "X1").state, "disabled");

  // A port carries its name inside a tinted body instead of an I or O beside a separate name.
  const control = await call("layout", { document, in: "PfcControl" });
  for (const id of ["CS1", "Cmp1H"]) {
    const symbol = control.symbols.find(symbol => symbol.id === id);
    const names = control.labels.filter(label => label.partId === id);
    assert.equal(symbol.meterMark, undefined);
    assert.deepEqual(names.map(label => [label.kind, label.text]), [["id", id]]);
    assert.equal(symbol.strokes.filter(stroke => stroke.tint).length, 1);
    for (const axis of [0, 1]) {
      assert.ok(symbol.bounds.min[axis] <= names[0].bounds.min[axis] && names[0].bounds.max[axis] <= symbol.bounds.max[axis], id);
    }
  }

  for (const [name, label] of [["CLLC", "X2"], ["PfcControl", "PFC/X1"]]) {
    const response = await send("apply", { document, expectedRevision: opened.revision, ops: [{ op: "removeSubcircuit", name }] });
    assert.equal(response.error.reason, "inUse");
    assert.deepEqual(response.error.uses.map(definitionUseLabel), [label]);
  }
});

test("subcircuit creation refusals tell the user how to correct each name or selection", async () => {
  const buck = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  const system = await call("inspect", { file: `${root}examples/pfc-cllc-system.litzsim` });
  const pfc = await call("inspect", { file: `${root}examples/pfc.litzsim` });
  const cases = [
    [pfc, ["Tag_vac_1", "Tag_vac_2", "Tag_vac_4"], "Fold", undefined,
      /^같은 이름의 라벨을 일부만 골라 다음 단자가 연결에서 떨어집니다: (\w+\.\w+(, )?)+\. 같은 이름의 라벨을 모두 함께 고르거나/],
    [buck, ["PI_I"], "1Loop", undefined,
      "이미 쓰는 이름이거나 이름 형식이 맞지 않습니다. 영문자나 밑줄로 시작하는 새 이름을 입력하세요. 뒤에는 영문자, 숫자, 밑줄, 하이픈을 쓸 수 있습니다."],
    [system, ["bus"], "Stage", "CLLC",
      "bus 포트는 현재 정의의 연결에 쓰이므로 옮길 수 없습니다. 이 포트를 선택에서 빼고 다시 시도하세요."],
  ];
  for (const [opened, ids, name, scope, message] of cases) {
    const response = await send("apply", {
      document: opened.document, expectedRevision: opened.revision, in: scope,
      ops: [{ op: "createSubcircuit", ids, name }],
    });
    assert.equal(response.ok, false);
    const shown = subcircuitFailureText(response.error);
    if (message instanceof RegExp) assert.match(shown, message);
    else assert.equal(shown, message);
  }
});

test("common mistakes while drawing are refused with what to fix, by the terminal and block names on the drawing", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-refused-run-"));
  try {
    const file = path.join(folder, "buck.litzsim");
    copyFileSync(`${root}examples/buck.litzsim`, file);
    const buck = await call("inspect", { file });
    const load = await apply(buck, [{ op: "createSubcircuit", ids: ["C1", "R1"], name: "Load" }]);
    const failedRun = async (sheet, ops) => {
      const { document, revision } = await apply(sheet, ops);
      let run = await send("start", { file, document, expectedRevision: revision });
      // The editor shows a refused start as a failed run.
      if (!run.ok) run = { ...run, state: "failed" };
      while (["running", "stopping"].includes(run.state)) {
        await new Promise(resolve => setTimeout(resolve, 20));
        run = await call("status", startRequest({ file, runId: run.runId }));
      }
      return editorNotices(null, run)[0].message;
    };
    assert.equal(await failedRun(buck, [{ op: "delete", id: "GND" }]),
      "실행 실패 — 기준 접지가 없습니다. 접지를 놓고 회로의 0 V 기준이 될 곳에 연결하세요.");
    for (const [sheet, pins, listed] of [
      [buck, ["C1.n"], "C1.n"], [load, ["X1.output", "X1.ground"], "X1.ground, X1.output"],
      [buck, ["R1.p", "C1.n", "C1.p", "D1.k"], "C1.n, C1.p, D1.k 외 1개"],
    ]) {
      assert.equal(await failedRun(sheet, pins.map(pin => ({ op: "disconnect", pin }))),
        `실행 실패 — ${listed} 단자가 연결되어 있지 않습니다. 배선을 연결하세요.`);
    }
    assert.equal(await failedRun(buck, [{ op: "delete", id: "PWM" }]),
      "실행 실패 — Q1.g에 입력 신호가 없습니다. 이 단자에 신호 출력을 다시 연결하세요.");

    const outer = await apply(load, [{ op: "createSubcircuit", ids: ["X1", "VC"], name: "Outer" }]);
    const refused = async ({ document, revision }, op, scope) =>
      (await send("apply", { document, expectedRevision: revision, in: scope, ops: [op] })).error;
    const removePort = { op: "delete", id: "output" };
    assert.equal(failureText(await refused(load, removePort, "Load")),
      "output 포트는 바깥에서 연결되어 있어 지울 수 없습니다. 먼저 이 블록들에서 output 단자의 연결을 끊으세요: X1");
    assert.match(failureText(await refused(outer, removePort, "Load")), /: Outer\/X1$/);
    assert.equal(failureText(await refused(outer, { op: "add", type: "subcircuit", definition: "Outer", grid: [-20, -20] }, "Load")),
      "서브회로가 자기 자신을 포함하게 되어 놓을 수 없습니다. 이 정의를 쓰지 않는 블록을 놓으세요: Load → Outer → Load");
    // The same reason codes on a variable or a definition do not read as a port or a block.
    assert.match(failureText(await refused(load, { op: "removeSubcircuit", name: "Load" })), /^operationFailed: Load: /);

    for (const [key, value, message] of [
      ["timeStep_s", 0, "해석 간격은 0보다 큰 유한한 값이어야 합니다."],
      ["stopTime_s", 0, "종료 시각은 0보다 큰 유한한 값이어야 합니다."],
      ["outputStart_s", 10, "기록 시작은 0 이상이고 종료 시각보다 작아야 합니다."],
      ["outputStep_s", buck.document.simulation.timeStep_s * 1.5, "저장 간격은 해석 간격의 1배부터 10¹²배까지의 정수배여야 합니다."],
    ]) assert.equal(settingProblem(await refused(buck, { op: "setSimulation", key, value })), message);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("sampling that crosses a subcircuit boundary stays selected in the clock fields and names what is missing", async () => {
  let opened = await call("inspect", { file: `${root}examples/buck-dual-loop.litzsim` });
  opened = await apply(opened, [
    { op: "createSubcircuit", ids: ["PI_I", "ZOH_I"], name: "Loop" },
    { op: "createSubcircuit", ids: ["PWM"], name: "Clock" },
  ]);
  const { document } = opened;
  // The field lists the current PWM, so showing or changing another field keeps it.
  for (const [scope, id, pwm] of [[undefined, "ZOH_V", "X2/PWM"], ["Loop", "PI_I", "@sync"], ["Loop", "ZOH_I", "@sync"]]) {
    const layout = await call("layout", { document, in: scope });
    const parts = scope ? document.subcircuits[scope].parts : document.parts;
    const property = clockProperty(parts[id], layout.symbols.find(symbol => symbol.id === id));
    assert.equal(property.clock.pwm, pwm);
    for (const { mode, references } of property.modes.filter(({ references }) => references)) {
      assert.equal(initialClock(mode, property.clock, references).pwm, pwm, `${id} ${mode}`);
    }
  }
  const { symbols } = await call("layout", { document });
  assert.deepEqual(symbols.find(({ id }) => id === "X1").clockInputs, [
    { name: "sync", type: "pwm", consumers: ["PI_I", "ZOH_I"], reference: "X2/PWM", references: ["X2/PWM"] },
  ]);

  const input = { document, expectedRevision: opened.revision };
  const refused = async (command, more) => failureText((await send(command, { ...input, ...more })).error);
  assert.equal(await refused("apply", { ops: [{ op: "delete", id: "X2" }] }),
    "X2에 샘플링을 맞춘 소자가 있어 지울 수 없습니다. 먼저 이 소자들의 샘플링 기준을 바꾸세요: LOAD, REF, X1, ZOH_V");
  assert.equal(await refused("apply", { ops: [{ op: "add", type: "subcircuit", definition: "Loop", grid: [0, 0] }] }),
    "X3 블록에 샘플링 기준 PWM을 지정해야 합니다. 블록 안에서 쓰는 소자: PI_I, ZOH_I");
  const { text } = await call("copy", { document, partIds: ["ZOH_V"], documentId: "here" });
  assert.equal((await call("paste", { ...input, text, documentId: "here" })).document.parts.ZOH1.parameters.soc.pwm, "X2/PWM");
  assert.equal(await refused("paste", { text, documentId: "there" }),
    "ZOH_V의 샘플링 기준이 복사한 도면에만 있습니다. 이 도면에 대신 따를 PWM이 없으니 다음 PWM도 함께 복사하세요: X2/PWM");
});

test("definition and variable names that match JavaScript keys use only explicit file scope and own values", async () => {
  const opened = await rc();
  const names = ["undefined", "constructor", "__proto__"];
  for (const name of names) {
    const created = await call("apply", {
      document: opened.document, expectedRevision: opened.revision,
      ops: [{ op: "createSubcircuit", ids: ["R1", "C1"], name }],
    });
    const [id] = created.receipt.created;
    const edited = await call("apply", {
      document: created.document, expectedRevision: created.layout.revision, in: name,
      ops: names.map((name, index) => ({ op: "setVariable", name, value: index + 1 })),
    });
    const reopened = await call("inspect", { document: edited.document });
    const layout = await call("layout", { document: reopened.document });
    const top = editorSheet(reopened.document, layout);
    assert.equal(top.document, reopened.document);
    assert.deepEqual(recordedParts(top).meters, [{ id: "VC", type: "voltmeter", tag: "계측" }]);
    const trail = subcircuitTrail(reopened.document, [id]);
    const inside = editorSheet(reopened.document, edited.layout, trail);
    assert.equal(inside.scope, name);
    const root = { ...reopened.document, routes: { outer: {} } };
    assert.deepEqual(editorSheet(root, edited.layout, trail).document.routes, {});
    const inner = { ...root.subcircuits[name], routes: { inner: {} } };
    const scoped = editorSheet({ ...root, subcircuits: { [name]: inner } }, edited.layout, trail);
    assert.equal(scoped.document.routes, inner.routes);
    assert.equal(scopedRequest(scoped).document.routes, root.routes);
    assert.ok(Object.hasOwn(inside.document.parts, "R1"));
    const part = top.document.parts[id];
    const fields = parameterFields({ ...part, parameters: valueParameters(top.document, part) });
    const defaults = definitionDefaults(top.document, part);
    for (const [index, variable] of names.entries()) {
      const field = fields.find(field => field.name === variable);
      assert.equal(field.label, variable);
      assert.equal(field.read(part.parameters), undefined);
      assert.equal(defaults[variable], `기본값 ${index + 1}`);
    }
  }
  assert.equal(ownEntry({}, "constructor"), undefined);
  assert.equal(ownEntry({}, "__proto__"), undefined);
  assert.equal(ownEntry({ undefined: 1 }, undefined), undefined);
});

test("a definition edit keeps the file revision across the editor's JSON round trip", async () => {
  const opened = await call("inspect", { file: `${root}examples/pfc-stage.litzsim` });
  const prepared = await call("apply", {
    document: opened.document, expectedRevision: opened.revision, in: "PfcControl", ops: [
      { op: "setVariable", name: "Kp", value: 0.008 },
      { op: "setVariable", name: "Ki", value: 12 },
      { op: "setParameter", id: "PI1", key: "kp", value: "Kp" },
      { op: "setParameter", id: "PI1", key: "ki", value: "Ki" },
    ],
  });
  const created = await call("apply", {
    document: prepared.document, expectedRevision: prepared.layout.revision, in: "PfcControl",
    ops: [{ op: "createSubcircuit", ids: ["PI1", "Error1"], name: "CurrentLoop" }],
  });
  const [id] = created.receipt.created;
  const trail = subcircuitTrail(created.document, ["X2", "X1"]);
  const sheet = editorSheet(created.document, created.layout, trail);
  const input = {
    ...scopedRequest(sheet), expectedRevision: sheet.revision,
    ops: [{ op: "setParameter", id, key: "Kp", value: 0.01 }],
  };
  const preview = await call("preview", input);
  assert.equal(preview.revision, created.receipt.afterRevision);
  assert.equal(preview.resolvedParameters[id].Kp, 0.01);
  const edited = await call("apply", input);
  assert.equal(edited.document.subcircuits.CurrentLoop.variables.Kp, 0.008);
  assert.equal(edited.document.subcircuits.PfcControl.parts[id].parameters.Kp, 0.01);
  const restored = await call("undo", {
    in: sheet.scope,
    document: edited.document, expectedAfter: edited.receipt.afterRevision,
    previous: created.document, expectedBefore: edited.receipt.beforeRevision,
  });
  assert.equal(restored.receipt.beforeRevision, edited.receipt.afterRevision);
  assert.deepEqual(restored.document, created.document);
  assert.deepEqual(restored.layout, created.layout);
  const redone = await call("redo", {
    in: sheet.scope, document: restored.document, expectedBefore: edited.receipt.beforeRevision,
    next: edited.document, expectedAfter: edited.receipt.afterRevision,
  });
  assert.deepEqual(redone.layout, edited.layout);
  assert.equal(locatedPart(created.document, `X2/X1/${id}/PI1`).id, "PI1");
  assert.equal(locatedPart(created.document, `X2/X1/${id}/PI1_out`), null);
});

test("imported overrides follow the original definition and variable through undo, not reused names", () => {
  const step = body => ({ receipt: {}, next: { subcircuits: body && { PFC: body } } });
  const original = step({ variables: { Lphase: "400u" } });
  const first = { receipt: original.receipt, parameters: { Lphase: 0.0005 } };
  const restored = step({ variables: { Lphase: "500u" } });
  const canPlace = (...history) => canUseImportedValues(history, "PFC", first);
  assert.equal(canPlace(original, restored), true);
  const reimport = { ...restored, receipt: { replacedDefinitions: ["PFC"] } };
  assert.equal(canPlace(original, reimport), false);
  assert.equal(canPlace(original, { ...restored, receipt: { replacedDefinitions: ["PfcControl"] } }), true);
  assert.equal(canPlace(restored), false);
  assert.equal(canPlace(original, step(), restored), false);
  assert.equal(canPlace(original, step({ variables: { Lnew: "400u" } }), restored), false);
  assert.equal(canPlace(original, step({}), restored), false);
  assert.equal(canPlace(original), true);
});

test("the editor prepares a relative import and reimports through the same core operation", async () => {
  const file = `${root}examples/pfc-cllc-system.litzsim`;
  const { document, revision } = await call("new");
  const sourceFile = `${root}examples/pfc-stage.litzsim`;
  const { operation } = await call("prepareSubcircuitImport", { file, document, sourceFile, name: "PFC" });
  assert.deepEqual(operation.source, { file: "pfc-stage.litzsim", definition: "PFC" });
  const imported = await call("apply", { document, expectedRevision: revision, ops: [operation] });
  assert.deepEqual(Object.keys(imported.document.subcircuits), ["PFC", "PfcControl"]);
  const replacement = await call("prepareSubcircuitImport", { file, document: imported.document, name: "PFC", replace: true });
  assert.deepEqual(replacement.replaced, []);
  const local = structuredClone(imported.document);
  local.subcircuits.PfcControl.variables.Kpi = 0.02;
  const changed = await call("prepareSubcircuitImport", { file, document: local, name: "PFC", replace: true });
  assert.deepEqual(changed.replaced, ["PfcControl"]);
  assert.equal(changed.sourceRevision, replacement.sourceRevision);
  const replaced = await call("apply", { document: imported.document, expectedRevision: imported.layout.revision, ops: [replacement.operation] });
  assert.equal(replaced.layout.revision, imported.layout.revision);
});

/** The clock parameter of a part as the core's layout describes it. */
function coreClock(sheet, id) {
  return clockProperty(sheet.document.parts[id], sheet.layout.symbols.find(symbol => symbol.id === id),
    sheet.layout.inheritedClocks?.[id]);
}

const rc = async () => {
  const opened = await call("inspect", { file: `${root}examples/rc.litzsim` });
  return { document: opened.document, revision: opened.revision };
};

test("open circuit reports track each screen, distinguish activity from heartbeats and expire stale screens", () => {
  let time = 100_000;
  const { listOpenCircuits, reportOpenCircuit } = openCircuits(() => time);
  const report = (id, name, dirty = false, lastActiveAt = time) =>
    reportOpenCircuit({ id, file: name ? path.resolve(name) : null, dirty, lastActiveAt });
  const listed = () => listOpenCircuits().circuits;
  assert.deepEqual(listed(), []);
  const firstOpenedAt = time;
  report("a", "first.litzsim");
  time += 1000;
  report("b", "second.litzsim", true);
  time += 1000;
  report("a", "first.litzsim", false, firstOpenedAt);
  assert.deepEqual(listed().map(item => [path.basename(item.path), item.dirty]), [
    ["second.litzsim", true], ["first.litzsim", false],
  ]);
  time += 1000;
  report("a", "first.litzsim", false, time - 200);
  assert.equal(listed()[0].lastActiveAt, new Date(time - 200).toISOString());
  report("a", "third.litzsim");
  assert.ok(!listed().some(item => path.basename(item.path) === "first.litzsim"));
  report("a", null);
  assert.equal(listed().length, 1);
  time += 90_000;
  assert.deepEqual(listed(), []);
});

test("a recovered registry orders heartbeats by the screen's last activity", () => {
  let time = 100_000;
  const a = { id: "a", file: path.resolve("first.litzsim"), dirty: false, lastActiveAt: 99_000 };
  const b = { id: "b", file: path.resolve("second.litzsim"), dirty: false, lastActiveAt: 98_000 };
  const original = openCircuits(() => time);
  original.reportOpenCircuit(b);
  original.reportOpenCircuit(a);

  const recovered = openCircuits(() => time);
  recovered.reportOpenCircuit(a);
  time += 100;
  recovered.reportOpenCircuit(b);
  assert.deepEqual(recovered.listOpenCircuits(), original.listOpenCircuits());
  assert.deepEqual(recovered.listOpenCircuits().circuits, [a, b].map(({ file, dirty, lastActiveAt }) => ({
    path: file, dirty, lastActiveAt: new Date(lastActiveAt).toISOString(),
  })));
});

test("clearing a local command clock keeps a saved control circuit runnable", async () => {
  const file = `${root}examples/buck-dual-loop.litzsim`;
  const opened = await call("inspect", { file });
  assert.ok(opened.document.parts.REF.parameters.sampleClock);
  const cleared = await apply(opened, clockParameterOps("REF", "sampleClock", initialClock("default")));
  assert.equal(Object.hasOwn(cleared.document.parts.REF.parameters, "sampleClock"), false);
  assert.equal(runBlockReason(true), null);
  assert.deepEqual(runBlockReason(false), {
    label: "실행 불가 · 빈 회로", detail: "회로가 비어 있습니다.",
  });
});

test("creating blank and bundled circuits returns a saved revision and never replaces a destination", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-create-"));
  try {
    const directory = path.join(root, "examples");
    const catalog = JSON.parse(readFileSync(path.join(directory, "catalog.json"), "utf8"));
    const listed = await call("listExamples", { directory });
    assert.deepEqual(listed.examples, catalog);
    assert.ok(listed.examples.every(example => typeof example.category === "string" && example.category.length > 0));
    assert.equal(listed.examples.find(example => example.file === "buck.litzsim").category, "DC-DC");
    const blank = path.join(folder, "blank.litzsim");
    const example = "buck.litzsim";
    const original = path.join(directory, example);
    const source = readFileSync(original);
    const copy = path.join(folder, "copy.litzsim");
    const created = await call("create", { file: blank });
    assert.deepEqual(created.document.parts, {});
    const copied = await call("createExample", { directory, example, file: copy });
    assert.deepEqual(copied.document, (await call("inspect", { file: original })).document);
    for (const [file, expected] of [[blank, created], [copy, copied]]) {
      assert.deepEqual(await call("inspect", { file }), expected);
      const bytes = readFileSync(file);
      for (const op of ["create", "createExample"]) {
        const result = await send(op, { directory, example, file });
        assert.equal(result.ok, false);
        assert.equal(result.error.code, "fileExists");
        assert.deepEqual(readFileSync(file), bytes);
      }
    }
    const rejected = path.join(folder, "unknown.litzsim");
    assert.equal((await send("createExample", { directory, example: "../buck.litzsim", file: rejected })).ok, false);
    assert.equal(existsSync(rejected), false);
    assert.deepEqual(readFileSync(original), source);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("example groups remember folds independently and show search matches in catalog order", async () => {
  const categories = ["제어", "DC-DC", "기타"];
  const rows = [
    { category: "제어", title: "좌표 변환" }, { category: "DC-DC", title: "개루프 벅" },
    { category: "제어", title: "벅 제어" }, { title: "기본 회로" },
  ];
  const storage = memoryStorage();
  const store = viewStore(storage);
  await store.save({ ...DEFAULT_VIEW, collapsedGroups: ["control"], collapsedExamples: toggleGroup([], "제어") });
  const view = await viewSession(storage).restore();
  assert.deepEqual(view.collapsedGroups, ["control"]);
  const groups = (items, query) => exampleGroups(categories, items, view.collapsedExamples, query);
  assert.deepEqual(groups(rows, " "), [
    { category: "제어", items: [rows[0], rows[2]], open: false },
    { category: "DC-DC", items: [rows[1]], open: true },
    { category: "기타", items: [rows[3]], open: true },
  ]);
  assert.deepEqual(groups(rows.slice(1, 3), "벅"), [
    { category: "제어", items: [rows[2]], open: true },
    { category: "DC-DC", items: [rows[1]], open: true },
  ]);
  assert.equal(groups(rows)[0].open, false);
});

test("example cards validate the batch before reading and keep each drawing with its file", async () => {
  const directory = path.join(root, "examples");
  const files = ["trig-control.litzsim", "buck.litzsim"];
  const calls = [];
  const invoke = (op, input) => {
    calls.push(op);
    return send(op, input);
  };
  for (const invalid of ["../buck.litzsim", "unknown.litzsim", files[0]]) {
    const result = await exampleDrawings(invoke, directory, [files[0], invalid]);
    assert.equal(result.error.code, "invalidRequest");
    assert.deepEqual(calls.splice(0), ["listExamples"]);
  }
  const { drawings } = await exampleDrawings(invoke, directory, files);
  assert.deepEqual(calls, ["listExamples", "inspect", "layout", "inspect", "layout"]);
  for (const [index, file] of files.entries()) {
    const { document } = await call("inspect", { file: path.join(directory, file), only: "document" });
    assert.deepEqual(drawings[index], { file, layout: await call("layout", { document }), parts: document.parts });
  }
});

test("every example survives the editor's inspect, layout, save and reopen requests", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-example-save-"));
  try {
    const examples = path.join(root, "examples");
    for (const name of readdirSync(examples, { recursive: true }).filter(name => name.endsWith(".litzsim"))) {
      const file = path.join(folder, path.basename(name));
      copyFileSync(path.join(examples, name), file);
      const opened = await call("inspect", { file });
      assert.equal((await call("layout", { document: opened.document })).revision, opened.revision, name);
      await call("save", { file, document: opened.document, expectedDiskRevision: opened.diskRevision });
      const reopened = await call("inspect", { file });
      assert.deepEqual(reopened.document, opened.document, name);
      assert.equal(reopened.revision, opened.revision, name);
    }
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("editor operations build and rewire a 2:1 transformer and read both meter traces", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-transformer-screen-"));
  try {
    const file = path.join(folder, "sine-transformer.litzsim");
    const blank = await call("create", { file });
    const add = (type, grid) => ({ op: "add", type, grid });
    const set = (id, key, value) => ({ op: "setParameter", id, key, value });
    const connect = (a, b) => ({ op: "connect", a, b });
    const placed = await apply(blank, [
      add("idealTransformer", [8, 4]),
      { op: "rotate", id: "T1" },
    ]);
    assert.deepEqual(Object.fromEntries(Object.entries(placed.layout.pins).map(([id, pin]) => [id, pin.at])),
      { "T1.p1": [288, 96], "T1.n1": [224, 96], "T1.p2": [288, 160], "T1.n2": [224, 160] });
    assert.deepEqual(placed.layout.issues, []);
    const deleted = await apply(placed, [{ op: "delete", id: "T1" }]);
    assert.deepEqual(deleted.document, blank.document);
    const invalid = await send("apply", {
      document: placed.document, expectedRevision: placed.revision, ops: [set("T1", "turnsRatio", 0)],
    });
    assert.equal(invalid.ok, false);
    assert.equal(invalid.error.targetId, "T1");

    const sheet = await apply(placed, [
      ...Array.from({ length: 3 }, () => ({ op: "rotate", id: "T1" })),
      add("sine", [1, 4]), add("resistor", [4, 1]), add("resistor", [13, 4]), add("ground", [1, 8]),
      add("voltmeter", [4, 4]), add("voltmeter", [17, 4]), { op: "rotate", id: "R2" },
      set("V1", "amplitude_V", 18), set("R1", "resistance_ohm", 1), set("R2", "resistance_ohm", 2),
      set("T1", "turnsRatio", 2),
      { op: "setSimulation", key: "timeStep_s", value: 0.0001 },
      { op: "setSimulation", key: "stopTime_s", value: 0.01 },
      connect("V1.p", "R1.p"), connect("R1.n", "T1.p1"), connect("VM1.p", "T1.p1"),
      connect("T1.p2", "R2.p"), connect("VM2.p", "R2.p"),
      ...["V1.n", "T1.n1", "T1.n2", "R2.n", "VM1.n", "VM2.n"].map(pin => connect("GND1.ref", pin)),
    ]);
    await call("save", { file, document: sheet.document, expectedDiskRevision: blank.diskRevision });
    const reopened = await call("inspect", { file });
    assert.deepEqual(reopened.document, sheet.document);
    const reversed = await apply(sheet, [
      { op: "disconnect", pin: "T1.p2" }, { op: "disconnect", pin: "T1.n2" },
      connect("T1.n2", "R2.p"), connect("T1.p2", "GND1.ref"),
    ]);
    for (const [circuit, secondary] of [[reopened, 8], [reversed, -8]]) {
      const { runId } = await call("start", { file, document: circuit.document, expectedRevision: circuit.revision });
      let status;
      do {
        status = await call("status", startRequest({ file, runId }));
        if (status.state === "running") await new Promise(resolve => setTimeout(resolve, 50));
      } while (status.state === "running");
      assert.equal(status.state, "completed", JSON.stringify(status.error));
      const request = startRequest({ file, runId, channels: ["VM1_V", "VM2_V"], from_s: 0, to_s: 0.005 });
      const wave = await call("wave", { ...request, pixels: 200 });
      const stats = await call("measure", request);
      // At the 50 Hz positive crest, the 1 ohm series resistor sees the 8 ohm
      // reflected load. Hence V1 = 18 * 8/9 and V2 = ±V1/2.
      for (const [index, expected] of [16, secondary].entries()) {
        assert.ok(Math.abs(stats.channels[index].to.value - expected) < 1e-12);
        assert.ok(wave.channels[index].points.some(point => Math.abs(point.value - expected) < 1e-12));
      }
    }
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("circuit clipboard shortcuts leave editable controls and modified keys to the Host", () => {
  const target = { closest: () => null };
  const event = { target, ctrlKey: true, key: "c" };
  assert.equal(clipboardShortcut(event), "copy");
  assert.equal(clipboardShortcut({ ...event, key: "V", ctrlKey: false, metaKey: true }), "paste");
  assert.equal(clipboardShortcut({ ...event, key: "X" }), "cut");
  assert.equal(clipboardShortcut({ ...event, key: "x", target: { isContentEditable: true } }), null);
  assert.equal(clipboardShortcut({ ...event, shiftKey: true }), null);
  assert.equal(clipboardShortcut({ ...event, key: "v", altKey: true }), null);
  assert.equal(clipboardShortcut({ ...event, target: { closest: () => ({}) } }), null);
  assert.equal(clipboardShortcut({ ...event, key: "v", target: { isContentEditable: true } }), null);
});

test("clipboard text and an apply batch produce the same edit and once-only undo", async () => {
  const source = await rc();
  const { text } = await call("copy", { document: source.document, partIds: ["R1", "C1"] });
  const target = await call("new");
  const input = { document: target.document, expectedRevision: target.revision };
  const plain = await send("paste", { ...input, text: '{"version":1}' });
  assert.equal(plain.error.code, "invalidFragment");
  const pasted = await call("paste", { ...input, text, grid: [9, 5] });
  const batch = await call("apply", { ...input, ops: [{ op: "paste", fragment: JSON.parse(text), grid: [9, 5] }] });
  assert.deepEqual(pasted, batch);
  assert.deepEqual(pasted.receipt.created, ["C1", "R1"]);
  assert.deepEqual(pasted.document.nets, { net1: ["R1.n", "C1.p"] });
  const restored = await call("undo", {
    document: pasted.document, expectedAfter: pasted.receipt.afterRevision,
    expectedBefore: pasted.receipt.beforeRevision, previous: target.document,
  });
  assert.deepEqual(restored.document, target.document);
});

test("paste notices show both inductances and keep large selections together", async () => {
  const { document } = await rc();
  document.variables = { Lr: "25u" };
  document.parts.L1 = { type: "inductor", parameters: { inductance_H: "Lr", initialCurrent_A: 0 } };
  document.layout.L1 = { x: 20, y: 20 };
  const { text } = await call("copy", { document, partIds: ["L1"] });
  const target = await call("new");
  const { document: local, receipt } = await call("apply", { document: target.document, expectedRevision: target.revision,
    ops: [{ op: "setVariable", name: "Lr", value: "40u" }] });
  const pasted = await call("paste", { document: local, expectedRevision: receipt.afterRevision, text });
  const notices = pasted.receipt.notices;
  assert.equal(pasteNotice(notices), "Lr · 이 회로의 값 40 µH 사용 (복사한 곳은 25 µH)");
  const added = Array.from({ length: 12 }, (_, i) => ({ kind: "pasteVariable", created: true, targetId: "k" + i, value: { kind: "number", value: 0.002 } }));
  const summary = pasteNotice([...added, ...notices, { kind: "pasteDefinition", targetId: "Load_2", copiedName: "Load" }]);
  const blocks = ["Load", "Power"].map(copiedName => ({ kind: "pasteDefinition", copiedName, targetId: copiedName + "_2" }));
  assert.equal(pasteNotice([...blocks, { kind: "pasteRouteFailed" }, { kind: "pasteRouteFailed" }]),
    "서브회로 가져옴 · Load → Load_2, Power → Power_2 (같은 이름의 다른 서브회로가 있음) / 배선을 그리지 못한 연결 2개 · 블록을 옮겨 정리하세요");
  assert.match(summary, /^Lr .*40 µH .*25 µH.*Load → Load_2.*k0 0.002.*외 10개$/);
});

test("system circuit text takes precedence over the copy saved after a denied write", async () => {
  const source = await rc();
  const copied = async id => (await call("copy", { document: source.document, partIds: [id] })).text;
  const local = await copied("R1");
  const external = await copied("C1");
  const input = { document: source.document, expectedRevision: source.revision };

  for (const [systemText, created] of [[undefined, "R2"], ["ordinary text", "R2"], [external, "C2"]]) {
    const edits = [];
    const pasted = await pasteClipboard({ systemText, localText: local }, async text => {
      const result = await send("paste", { ...input, text });
      if (!result.ok) throw result.error;
      edits.push(...result.receipt.created);
    });
    assert.deepEqual(edits, [created]);
    assert.equal(pasted, true);
  }
  // The menu reports why nothing was pasted.
  const refuse = async () => { throw Object.assign(new Error("not a fragment"), { code: "invalidFragment" }); };
  assert.equal(await pasteClipboard({ systemText: "ordinary text" }, refuse), false);
  assert.equal(await pasteClipboard({}, refuse), false);
});

test("paste waits for an in-progress copy before using older system text", async () => {
  const source = await rc();
  const document = source.document;
  const input = { document, expectedRevision: source.revision };
  const { text: capacitor } = await call("copy", { document, partIds: ["C1"] });
  const { text: resistor } = await call("copy", { document, partIds: ["R1"] });
  const { promise: pending, resolve } = Promise.withResolvers();
  const edits = [];
  const pasted = pasteClipboard({ pending, systemText: capacitor }, async text => {
    edits.push(text);
    const result = await call("paste", { ...input, text });
    assert.deepEqual(result.receipt.created, ["R2"]);
  });

  await Promise.resolve();
  assert.deepEqual(edits, []);
  resolve(resistor);
  await pasted;
  assert.deepEqual(edits, [resistor]);
});

test("label rename checks the destination and can apply a whole name group in one undo", async () => {
  const opened = await call("inspect", { file: `${root}examples/control-signals-labels.litzsim` });
  const setText = (id, value) => ({ op: "setParameter", id, key: "text", value });
  const sheet = await apply(opened, [
    { op: "add", type: "label", grid: [12, -3] },
    { op: "add", type: "label", grid: [18, -3] },
    setText("LABEL1", " sTEp "), setText("LABEL2", "Return"),
  ]);
  assert.equal(sheet.layout.labelCounts.STEP_FROM, 3);
  assert.deepEqual(sheet.layout.labelGroups, [["LABEL1", "STEP_FROM", "STEP_TO"]]);
  const merges = async text => (await call("labelRenameMerges", {
    document: sheet.document, partId: "STEP_FROM", text,
  })).merges;
  assert.equal(await merges(" stEP "), false);
  assert.equal(await merges(" RETurN "), true);
  assert.equal(await merges("Other"), false);

  const single = await apply(sheet, [setText("STEP_FROM", "Other")]);
  assert.equal(single.document.parts.STEP_TO.parameters.text, "STEP");
  assert.equal(single.layout.labelCounts.STEP_FROM, 1);
  const changed = await call("apply", {
    document: sheet.document, expectedRevision: sheet.revision,
    ops: [{ op: "renameLabelGroup", id: "STEP_FROM", text: "Other" }],
  });
  assert.deepEqual(changed.receipt.modified, ["LABEL1", "STEP_FROM", "STEP_TO"]);
  assert.equal(changed.layout.labelCounts.STEP_FROM, 3);
  const restored = await call("undo", {
    document: changed.document, expectedAfter: changed.receipt.afterRevision,
    expectedBefore: sheet.revision, previous: sheet.document,
  });
  assert.deepEqual(restored.document, sheet.document);
});

test("reapplying an identical label group name keeps the core revision and receipt empty", async () => {
  const opened = await call("inspect", { file: `${root}examples/control-signals-labels.litzsim` });
  const rename = { op: "renameLabelGroup", id: "STEP_FROM", text: "Step" };
  const changed = await apply(opened, [rename]);
  assert.notEqual(changed.revision, opened.revision);
  const same = await call("apply", {
    document: changed.document, expectedRevision: changed.revision, ops: [rename],
  });
  assert.equal(same.receipt.beforeRevision, changed.revision);
  assert.equal(same.receipt.afterRevision, changed.revision);
  assert.deepEqual(same.receipt.modified, []);
  assert.deepEqual(same.document, changed.document);
});

test("library labels retain separate drawn segments and classify a remote probe as signal", async () => {
  const opened = await call("inspect", { file: `${root}examples/control-signals-labels.litzsim` });
  const sheet = await apply(opened, []);
  assert.ok(libraryCategories(sheet.layout).find(group => group.id === "connections").parts.includes(PARTS.label));
  const remote = await apply(sheet, [
    { op: "add", type: "voltageProbe", grid: [15, -3] },
    { op: "add", type: "label", grid: [12, -3] },
    { op: "connect", a: "LABEL1.p", b: "VP1.p" },
  ]);
  const net = remote.layout.pins["VP1.p"].netId;
  assert.ok(remote.layout.labelWarnings.some(warning => warning.partId === "LABEL1"));
  const joined = await apply(remote, [{ op: "setParameter", id: "LABEL1", key: "text", value: "sTeP" }]);
  assert.equal(joined.layout.labelWarnings, undefined);
  assert.equal(joined.layout.pins["VP1.p"].signalDirection, "input");
  assert.equal(joined.layout.pins["VP1.p"].netId, net);
  assert.ok(joined.layout.labels.some(label => label.partId === "LABEL1" && label.text === "sTeP"));
  assert.deepEqual(joined.layout.segments, remote.layout.segments);
  assert.equal(wireStyle(joined.layout.signalNets, net).stroke, "var(--id-color-accent-blue-paper)");
});

test("library search retries Korean keyboard input and unfinished syllables after a direct miss", async () => {
  const blank = await call("new");
  const layout = await call("layout", { document: blank.document });
  const matches = query => libraryCategories(layout, query).flatMap(group => group.parts.map(part => part.type));
  for (const [query, expected] of [
    [" fkqpf ", ["label"]],
    ["wjgkd", ["resistor", "variableResistor"]],
    ["라ㅂ", ["label"]],
    ["전압ㄱ", ["voltmeter", "voltageProbe"]],
    ["클라ㅋ", ["abcToAlphaBeta", "alphaBetaToAbc"]],
    ["spxm fkqpf", ["label"]],
    ["sin", ["sine", "sin"]],
    ["pi", ["pi"]],
    ["pwm", ["pwm", "dutyPwm", "digitalPwm", "phaseShiftPwm", "carrier", "comparator", "not", "and", "or", "xor"]],
    ["센서", ["voltageSensor", "currentSensor"]],
    ["tpstj", ["voltageSensor", "currentSensor"]],
    ["센ㅅ", ["voltageSensor", "currentSensor"]],
    ["좌표 변환", ["abcToAlphaBeta", "alphaBetaToAbc", "alphaBetaToDq", "dqToAlphaBeta"]],
    ["dc", ["dc", "dcCurrent"]],
    ["mosfet", ["nmos"]],
  ]) {
    assert.deepEqual(matches(query), expected, query);
  }

  // Unlisted core kinds use their names as labels, letting the search tests
  // exercise jamo that the current library names do not contain.
  const extraKinds = { controlKinds: ["빠 짜 따 까 싸 얘 예", "값과", "장치", "ㅇㅊ"] };
  const extraMatches = query => libraryCategories(extraKinds, query).flatMap(group => group.parts.map(part => part.type));
  assert.deepEqual(extraMatches("Qk Wk Ek Rk Tk dO dP"), ["빠 짜 따 까 싸 얘 예"]);
  assert.deepEqual(extraMatches("갑ㅅㄱㅗㅏ"), ["값과"]);
  assert.deepEqual(extraMatches("wkd"), ["장치"]);
  assert.deepEqual(extraMatches("dc"), ["dc", "dcCurrent"], "a direct type match wins over ㅇㅊ");
});

test("every searchable library tile uses the same geometry as placing that part", async () => {
  const blank = await call("new");
  const layout = await call("layout", { document: blank.document });
  const tiles = libraryCategories(layout).flatMap(group => group.parts);
  const { previews } = await call("librarySymbols", {
    types: tiles.map(({ id, type, inputs }) => id ? { id, type, inputs } : type),
  });
  assert.deepEqual(Object.keys(previews).sort(), tiles.map(tileId).sort());
  for (const tile of tiles) {
    const { type, inputs } = tile, id = tileId(tile);
    const { layout: placed } = await apply(blank, [{ op: "add", type, inputs, grid: [0, 0] }]);
    assert.ok(previews[id].symbol.strokes.length, id);
    assert.deepEqual(previews[id].symbol, placed.symbols[0], id);
    assert.deepEqual(previews[id].labels,
      placed.labels.filter(label => label.terminalId || type === "label"), id);
  }
  assert.notDeepEqual(previews.divide.symbol.strokes, previews.multiply.symbol.strokes);
  const matches = query => libraryCategories(layout, query).flatMap(group => group.parts.map(tileId));
  assert.deepEqual(["곱셈", "multiply", "나눗셈", "divide"].map(matches), [["multiply"], ["multiply"], ["divide"], ["divide"]]);
  assert.deepEqual(matches("  SHIFT+V  "), ["voltmeter"]);
  assert.deepEqual(matches("듀티 입력"), ["dutyPwm"]);
  assert.deepEqual(matches("캐리어"), ["carrier"]);
  assert.deepEqual(matches("comparator"), ["comparator"]);
  assert.deepEqual(matches("아크탄젠트"), ["atan2"]);
  assert.deepEqual(matches("가변저항"), ["variableResistor"]);
  assert.deepEqual(matches("이상 변압기"), ["idealTransformer"]);
  const transformer = previews.idealTransformer;
  assert.deepEqual(transformer.labels.map(label => label.text), ["p1", "n1", "p2", "n2"]);
  assert.deepEqual(transformer.symbol.strokes.filter(stroke => stroke.kind === "circle" && stroke.filled)
    .map(stroke => stroke.center), [[-22, -23], [22, -23]]);
  for (const [type, id, inputs] of [
    ["sin", "SIN1", [["in", [-32, 0]]]],
    ["cos", "COS1", [["in", [-32, 0]]]],
    ["atan2", "ATAN21", [["y", [-32, -32]], ["x", [-32, 32]]]],
  ]) {
    const { layout: placed } = await apply(blank, [{ op: "add", type, grid: [0, 0] }]);
    assert.equal(previews[type].symbol.meterMark.text, type);
    assert.deepEqual(placed.issues, []);
    for (const [pin, position] of [...inputs, ["out", [32, 0]]]) {
      const terminal = placed.pins[`${id}.${pin}`];
      assert.deepEqual(terminal.at, position);
      assert.equal(terminal.signalDirection, pin === "out" ? "output" : "input");
    }
  }
  const through = await apply(blank, [
    { op: "add", type: "sin", grid: [0, 0] },
    { op: "rotate", id: "SIN1" },
    { op: "mirror", id: "SIN1", axis: "vertical" },
    { op: "setState", id: "SIN1", state: "bypassed" },
  ]);
  const { symbols: [sine], pins: sinePins } = through.layout;
  assert.equal(sine.state, "bypassed");
  assert.deepEqual(sine.bypassLine, [sinePins["SIN1.in"].at, sinePins["SIN1.out"].at]);
  assert.deepEqual(sine.meterMark.at, [-9, 0]);
  assert.deepEqual(previews.atan2.labels.map(label => label.text), ["y", "x"]);
  const variable = await apply(blank, [{ op: "add", type: "variableResistor", grid: [0, 0] }]);
  assert.deepEqual(variable.document.parts.VR1.parameters, {});
  assert.equal(variable.layout.pins["VR1.r"].signalDirection, "input");
  for (const pin of ["p", "n"]) {
    assert.equal(variable.layout.pins[`VR1.${pin}`].signalDirection, undefined);
  }
  const comparator = await apply(blank, [{ op: "add", type: "comparator", grid: [0, 0] }]);
  for (const [name, y] of [["plus", -32], ["minus", 32]]) {
    const terminal = comparator.layout.pins[`CMP1.${name}`];
    assert.deepEqual(terminal.at, [-32, y]);
    const lead = previews.comparator.symbol.strokes.find(stroke =>
      stroke.points?.[0][0] === terminal.at[0] && stroke.points[0][1] === y);
    assert.equal(lead?.points.length, 2, `${name} has a direct input lead`);
    assert.equal(lead.points[1][1], y);
  }
  assert.deepEqual(comparator.layout.pins["CMP1.out"].at, [64, 0]);
  const control = libraryCategories(layout).find(group => group.id === "control");
  assert.ok(["carrier", "comparator"].every(type => control.parts.some(part => part.type === type)));
  const carrier = await apply(blank, [{ op: "add", type: "carrier", grid: [0, 0] }]);
  const saw = await apply(carrier, [{ op: "setParameter", id: "CAR1", key: "waveform", value: 1 }]);
  assert.notDeepEqual(saw.layout.symbols[0].strokes, previews.carrier.symbol.strokes);
  assert.deepEqual(saw.layout.pins, carrier.layout.pins);
  const nmos = await apply(blank, [{ op: "add", type: "nmos", grid: [0, 0] }]);
  assert.equal(nmos.layout.pins["Q1.g"].signalDirection, "input");
  for (const type of ["pwm", "dutyPwm"]) {
    const placed = await apply(blank, [{ op: "add", type, grid: [0, 0] }]);
    const [part] = Object.values(placed.document.parts);
    assert.deepEqual(Object.keys(part.parameters).sort(), type === "pwm" ? ["duty", "frequency_Hz"] : ["frequency_Hz"]);
  }
  assert.deepEqual(matches("연결"), ["label"]);
  assert.deepEqual(matches("unavailable"), []);

  const [type] = matches("  SHIFT+V  ");
  const grid = [-3, 7];
  const { document, layout: placed, receipt } = await call("apply", {
    document: blank.document, expectedRevision: layout.revision, ops: [{ op: "add", type, grid }],
  });
  assert.deepEqual(placed.symbols.map(symbol => [symbol.type, symbol.center]), [[type, [-96, 224]]]);
  const undone = await call("undo", {
    document, expectedAfter: receipt.afterRevision, expectedBefore: receipt.beforeRevision, previous: blank.document,
  });
  assert.deepEqual(undone.document, blank.document);
});

test("phase-shift PWM can be placed, wired and edited through the core", async () => {
  const sheet = await apply(await rc(), [
    { op: "add", type: "phaseShiftPwm", grid: [0, 12] },
    { op: "add", type: "constant", grid: [-5, 11] },
    { op: "add", type: "constant", grid: [-5, 13] },
    { op: "add", type: "nmos", grid: [5, 10] },
    { op: "connect", a: "CONST1.out", b: "PSPWM1.frequency" },
    { op: "connect", a: "CONST2.out", b: "PSPWM1.phase" },
    { op: "connect", a: "PSPWM1.gateA", b: "Q1.g" },
    { op: "setParameter", id: "PSPWM1", key: "deadTime_s", value: 2e-7 },
  ]);
  assert.deepEqual(sheet.document.parts.PSPWM1.parameters, {
    deadTime_s: 2e-7, legs: 2, minFrequency_Hz: 50000, maxFrequency_Hz: 200000,
  });
  const { pins } = sheet.layout;
  for (const pin of ["frequency", "phase"]) {
    assert.equal(pins[`PSPWM1.${pin}`].signalDirection, "input");
    assert.ok(pins[`PSPWM1.${pin}`].netId);
  }
  for (const pin of ["gateA", "gateB", "gateC", "gateD"]) {
    assert.equal(pins[`PSPWM1.${pin}`].signalDirection, "output");
  }
  assert.equal(pins["PSPWM1.gateA"].netId, pins["Q1.g"].netId);

  // A leg adds a phase input and a gate pair, and a connected leg cannot be removed.
  const wider = await apply(sheet, [
    { op: "setParameter", id: "PSPWM1", key: "legs", value: 3 },
    { op: "add", type: "nmos", grid: [9, 16] },
    { op: "connect", a: "PSPWM1.gateF", b: "Q2.g" },
  ]);
  assert.equal(wider.document.parts.PSPWM1.parameters.legs, 3);
  assert.equal(wider.layout.pins["PSPWM1.phase3"].signalDirection, "input");
  assert.equal(wider.layout.pins["PSPWM1.gateF"].netId, wider.layout.pins["Q2.g"].netId);
  assert.equal(wider.layout.pins["PSPWM1.gateG"], undefined);
  const setLegs = value => send("apply", {
    document: wider.document, expectedRevision: wider.revision, ops: [{ op: "setParameter", id: "PSPWM1", key: "legs", value }],
  });
  assert.match((await setLegs(2)).error.message, /^Disconnect PSPWM1\.gateF before removing this leg$/);
  for (const value of [1, 7, 2.5]) assert.match((await setLegs(value)).error.message, /legs must be an integer from 2 to 6/, String(value));
});

test("selecting one wire sends the core terminals and endpoints, even if segment indices change", async () => {
  const sheet = await apply(await rc(), []);
  const index = sheet.layout.segments.findIndex(wire => wire.netId === "input");
  const wire = sheet.layout.segments[index];
  const reversed = { segments: [...sheet.layout.segments].reverse() };
  assert.equal(selectedSegmentIndex(reversed, wire), reversed.segments.length - 1 - index);
  const ops = deleteSelection({ parts: [], wires: [wire] });
  assert.deepEqual(ops, [{ op: "removeBranch", terminals: wire.terminals, from: wire.from, to: wire.to }]);
  const next = await apply(sheet, ops);
  assert.equal(selectedSegmentIndex(next.layout, wire), -1);
  assert.deepEqual([next.layout.pins["V1.p"].netId, next.layout.pins["R1.p"].netId], [null, null]);
});

test("area selection collects intersecting parts and wires and deletes them in one batch", async () => {
  const sheet = await apply(await rc(), []);
  const selected = selectInBox(sheet.layout, selectionBox([162, 58], [85, 6]));
  assert.deepEqual(selected.parts, ["R1"]);
  assert.deepEqual(selected.wires.map(wire => wire.netId), ["input", "output"]);
  const ops = deleteSelection(selected);
  assert.deepEqual(ops.map(op => op.op), ["removeBranch", "removeBranch", "delete"]);
  const next = await apply(sheet, ops);
  assert.equal(next.document.parts.R1, undefined);
  const undone = await call("undo", {
    document: next.document, expectedAfter: next.revision, expectedBefore: sheet.revision, previous: sheet.document,
  });
  assert.equal(undone.layout.revision, sheet.revision);
  assert.deepEqual(undone.document, sheet.document);
});

test("sampler SOC and local clock edits use core PWM references", async () => {
  const sheet = await apply(await rc(), [
    { op: "add", type: "pwm" },
    { op: "add", type: "dutyPwm" },
    { op: "add", type: "sampler", grid: [0, 8] },
    { op: "add", type: "pi" },
  ]);
  const references = (id, mode) => clockReferences(coreClock(sheet, id), mode);
  assert.deepEqual(references("ZOH1", "onCenter"), ["PWM1", "PWM2"]);
  assert.deepEqual(references("PI1", "pwm"), ["PWM1", "PWM2"]);
  assert.deepEqual(references("PI1", "fixed"), []);
  assert.equal(partLabel("sampler"), "샘플러");
  assert.equal(sheet.layout.pins["ZOH1.in"].signalDirection, "input");
  assert.equal(sheet.layout.pins["ZOH1.out"].signalDirection, "output");
  assert.deepEqual(sheet.document.parts.ZOH1.parameters.soc, { mode: "fixed", frequency_Hz: 100000, phase_deg: 0 });
  const timed = await apply(sheet, [
    ...clockParameterOps("PI1", "sampleClock", { ...initialClock("pwm", null, ["PWM2"]), position: 0.75 }),
    ...clockParameterOps("ZOH1", "soc", initialClock("onCenter", null, ["PWM2"])),
    ...renameOps("PWM2", "Carrier"),
  ]);
  assert.equal(timed.document.parts.PI1.parameters.sampleClock.pwm, "Carrier");
  assert.equal(timed.document.parts.ZOH1.parameters.soc.pwm, "Carrier");
});

test("unlimited limits say where inf goes and what to set before wrapping", async () => {
  const sheet = await apply(await rc(), [{ op: "add", type: "integrator" }, { op: "add", type: "limiter" }]);
  assert.deepEqual([sheet.layout.resolvedParameters.INT1.min, sheet.layout.resolvedParameters.INT1.max], ["-inf", "inf"]);
  const [, max] = parameterFields(sheet.document.parts.LIM1, sheet.layout.symbols.find(({ id }) => id === "LIM1"));
  const edited = await apply(sheet, max.operations(scalarInput("inf"), sheet.document.parts.LIM1.parameters, "LIM1"));
  assert.equal(edited.document.parts.LIM1.parameters.max, "inf");
  const problem = async (id, key, value) => {
    // Go through the screen's own call, which copies each error field it needs.
    const failure = await coreCall(send)("preview", {
      document: edited.document, expectedRevision: edited.revision, ops: [{ op: "setParameter", id, key, value }],
    }).then(() => assert.fail(`${id}.${key} accepted ${value}`), error => error);
    return expressionProblem(failure);
  };
  const where = "inf는 PI·리미터와 Type II 보상기, 한계 동작이 제한인 적분기의 한계에만 쓸 수 있습니다. 상한에는 inf, 하한에는 -inf만 단독으로 입력하세요.";
  assert.equal(await problem("R1", "resistance_ohm", "inf"), where);
  assert.equal(await problem("LIM1", "max", "2*inf"), where);
  for (const text of ["Inf", "infinity"]) assert.match(await problem("LIM1", "max", text), /소문자 inf로 씁니다/);
  assert.equal(await problem("INT1", "limitMode", "wrap"),
    "순환에는 유한한 하한과 상한이 필요합니다. 하한과 상한을 먼저 숫자로 바꾸세요.");
});

test("clock properties show core inheritance and conflicts, and an override replaces inheritance", async () => {
  async function open(name) {
    const opened = await call("inspect", { file: `${root}examples/${name}.litzsim` });
    return { ...opened, layout: await call("layout", { document: opened.document }) };
  }
  const property = coreClock;
  const analog = await open("buck-analog-pi");
  assert.equal(inheritedClockText(property(analog, "PI").inherited), "현재: 매 해석 스텝");

  const dual = await open("buck-dual-loop");
  assert.equal(inheritedClockText(property(dual, "PI_V").inherited), "현재: PWM 위치 0");
  assert.deepEqual(property(dual, "PI_I").clock, initialClock("pwm", null, ["PWM"]));
  const labels = options => options.map(({ label }) => label);
  assert.deepEqual(labels(clockOptions(property(dual, "PI_I"))), [
    "입력 샘플링을 따름 (기본)", "PWM 주기에 맞춤", "고정 주파수",
  ]);
  assert.deepEqual(labels(clockOptions(property(dual, "REF"))), [
    "매 해석 스텝", "PWM 주기에 맞춤", "고정 주파수",
  ]);
  assert.deepEqual(labels(clockOptions(property(dual, "ZOH_I"))), [
    "고정 주파수", "PWM 주기에 맞춤",
  ]);
  assert.deepEqual(labels(samplingPositions(property(dual, "ZOH_I"))), [
    "주기 내 위치 지정", "PWM 켜짐 구간 중앙", "PWM 꺼짐 구간 중앙",
  ]);
  // A PI takes only a position within the period, so it gets no position list.
  assert.deepEqual(labels(samplingPositions(property(dual, "PI_I"))), ["주기 내 위치 지정"]);
  assert.equal(clockTiming("offCenter"), "pwm");
  // Without a PWM on the sheet the core offers no mode that needs one.
  assert.deepEqual(labels(clockOptions(property(analog, "PI"))), ["입력 샘플링을 따름 (기본)", "고정 주파수"]);
  const conflict = await apply(dual, clockParameterOps("PI_I", "sampleClock", initialClock("default")));
  assert.equal(property(conflict, "PI_I").clock, null);
  assert.equal(property(conflict, "PI_I").inherited.state, "conflict");
  assert.equal(
    inheritedClockText(property(conflict, "PI_I").inherited),
    "PWM 위치 0 / PWM 켜짐 구간 중앙 · 입력 샘플링 시점이 서로 다릅니다. 갱신 시점을 지정하세요.",
  );
  const restored = await apply(conflict, clockParameterOps("PI_I", "sampleClock", initialClock("pwm", null, ["PWM"])));
  assert.equal(restored.revision, dual.revision);

  const single = await open("buck-voltage-loop");
  assert.equal(inheritedClockText(property(single, "PI").inherited), "현재: 고정 10 kHz · 위상 0°");

  const feedback = "현재: 매 해석 스텝 · 되먹임 고리 안에서 예측한 뒤 한 번 수정";
  const oscillator = await open("integrator-oscillator");
  assert.equal(inheritedClockText(property(oscillator, "Velocity").inherited), feedback);
  const pll = await open("sogi-pll");
  for (const id of ["V1", "V2", "PIB", "TH"]) assert.equal(inheritedClockText(property(pll, id).inherited), feedback, id);
  const broken = await apply(oscillator, [{ op: "disconnect", pin: "Velocity.in" }]);
  assert.equal(inheritedClockText(property(broken, "Velocity").inherited),
    "갱신 시점을 알 수 없습니다. Velocity.in 단자의 연결을 확인하세요.");
  const blocks = ["Error", "I", "PI"];
  assert.equal(inheritedClockText({ state: "algebraicLoop", blocks }),
    "Error, I, PI 고리에서 지연 없이 서로의 출력을 계산합니다. 고리 안에 샘플러를 넣으세요.");
  assert.equal(inheritedClockText({ state: "clockedFeedback", blocks, source: "R" }),
    "Error, I, PI 되먹임 고리에 R 블록의 샘플링 시점을 함께 쓸 수 없습니다. 고리 안에 입력 시점에 맞춘 샘플러를 넣거나 고리와 입력의 샘플링 설정을 해제하세요.");
  assert.equal(inheritedClockText({ state: "definitionOnly", update: { state: "feedback" } }),
    "이 정의만 보면 매 해석 스텝마다 되먹임 고리 안에서 예측한 뒤 한 번 수정합니다. 블록에 들어오는 입력에 따라 달라질 수 있습니다.");
  assert.equal(inheritedClockText({ state: "definitionOnly", update: { state: "continuous" } }),
    "이 정의만 보면 매 해석 스텝마다 갱신합니다. 블록에 들어오는 입력에 따라 달라질 수 있습니다.");
  assert.equal(inheritedClockText({ state: "inactiveDriver", driver: "K", pin: "PI.in", bypassed: true }),
    "통과 상태인 K 블록에서 PI.in 단자로 신호가 오지 않습니다. K 블록의 입력 연결을 확인하세요.");
  // An open input inside the loop still asks for the wiring.
  const cut = await apply(pll, [{ op: "disconnect", pin: "U.out" }]);
  const checkWiring = "갱신 시점을 알 수 없습니다. ERR.in1 단자의 연결을 확인하세요.";
  assert.equal(inheritedClockText(property(cut, "V1").inherited), checkWiring);
  // A disabled source is wired, but cannot drive the input.
  const set = (sheet, id, state) => apply(sheet, [{ op: "setState", id, state }]);
  assert.equal(inheritedClockText(property(await set(pll, "U", "disabled"), "V1").inherited),
    "U 블록이 ERR.in1 단자에 신호를 보내지 않습니다. U 블록의 상태를 활성으로 바꾸세요.");
  const passed = await set(oscillator, "Velocity", "bypassed");
  assert.equal(inheritedClockText(property(passed, "Velocity").inherited), null);
  assert.equal(inheritedClockText(property(passed, "Position").inherited), feedback);
});

test("integration step text uses the run receipt and only shows a reduction", () => {
  assert.equal(integrationStepText(undefined), null);
  assert.equal(integrationStepText({ requested_s: 1e-6, applied_s: 1e-6 }), null);
  assert.equal(integrationStepText({
    requested_s: 2.5e-6, applied_s: 2.5e-6 / 3, limitingPartId: "CAR1", limitingFrequency_Hz: 1e5,
    reason: "NMOS comparator carrier requires at least 10 steps per period",
  }), "요청 2.5 µs / 적용 833.333 ns — CAR1 100 kHz — NMOS comparator carrier requires at least 10 steps per period");
});

test("custom keys survive a library update, malformed neighbors and duplicate assignments", () => {
  const parts = [...Object.values(PARTS), { type: "future", key: "B" }];
  const table = partShortcuts(parts, {
    resistor: "B", capacitor: "", diode: "B", unknown: "K", dc: "V",
    sine: "Shift+R", ground: 1, nmos: "Ctrl+Z", ammeter: "Shift+F", inductor: "Shift+Q",
  });
  assert.deepEqual(table.overrides, { resistor: "B", capacitor: "", inductor: "Shift+Q" });
  assert.equal(table.byKey.get("B").type, "resistor");
  assert.equal(table.byId.get("future").key, "");
  assert.equal(table.byKey.get("D").type, "diode");
  assert.equal(table.byKey.get("S").type, "sine");
  for (const key of ["R", "C", "K", "L"]) assert.equal(table.byKey.has(key), false);
  assert.equal(partShortcuts(parts, null).byKey.get("B").type, "future");
  const matches = libraryCategories({ shortcuts: table }, "Shift+Q").flatMap(group => group.parts);
  assert.deepEqual(matches, [table.byId.get("inductor")]);
});

test("capture names reserved commands and the other part without stealing a binding", () => {
  const table = partShortcuts(Object.values(PARTS));
  const conflict = event => shortcutProblem(event, table, "resistor");
  assert.match(conflict({ key: "R", shiftKey: true }), /회전/);
  assert.match(conflict({ key: "f" }), /반전/);
  assert.match(conflict({ key: "Delete" }), /삭제/);
  assert.match(conflict({ key: "c", ctrlKey: true }), /복사/);
  assert.match(conflict({ key: "v", metaKey: true }), /붙여넣기/);
  assert.match(conflict({ key: "t", ctrlKey: true }), /브라우저/);
  assert.match(conflict({ key: "c" }), /커패시터/);
  assert.equal(conflict({ key: "r" }), "");
  assert.equal(conflict({ key: "B", shiftKey: true }), "");
});

test("two circuit tabs keep both edits and reject a key claimed since opening", async () => {
  const storage = new Map();
  const parts = Object.values(PARTS);
  const first = partShortcuts(parts, await readShortcuts(storage));
  const second = partShortcuts(parts, await readShortcuts(storage));
  await writeShortcuts(storage, { id: tileId(second.byKey.get("R")), key: "B" }, parts);
  const merged = await writeShortcuts(storage, { id: tileId(first.byKey.get("C")), key: "K" }, parts);
  assert.deepEqual(merged.overrides, { resistor: "B", capacitor: "K" });
  assert.deepEqual(await readShortcuts(storage), { resistor: "B", capacitor: "K" });
  const result = await writeShortcuts(storage, { id: "diode", key: "B" }, parts);
  assert.match(result.problem, /저항/);
  assert.deepEqual(result.overrides, await readShortcuts(storage));
  assert.deepEqual(result.overrides, { resistor: "B", capacitor: "K" });
  await writeShortcuts(storage, { id: "resistor", key: "R" }, parts);
  assert.deepEqual(await readShortcuts(storage), { capacitor: "K" });
});

test("plugin storage round trips only deviations and removes the key on reset", async () => {
  const storage = new Map();
  const parts = Object.values(PARTS);
  for (const [id, key] of Object.entries({ dc: "V", resistor: "", label: "B" })) {
    await writeShortcuts(storage, { id, key }, parts);
  }
  assert.deepEqual(await readShortcuts(storage), { resistor: "", label: "B" });
  assert.equal(partShortcuts(parts, await readShortcuts(storage)).byKey.get("B").type, "label");
  await writeShortcuts(storage, null, parts);
  assert.equal(storage.size, 0);
  assert.equal(partShortcuts(parts, await readShortcuts(storage)).byKey.get("R").type, "resistor");
});

test("R places a resistor and Shift+R rotates the selection", () => {
  assert.equal(shortcutOf({ key: "r" }), PARTS.resistor.key);
  assert.equal(PARTS.resistor.key, "R");
  assert.equal(shortcutOf({ key: "R", shiftKey: true }), ROTATE_SHORTCUT);
  assert.equal(ROTATE_SHORTCUT, "Shift+R");
});

test("the measurement library offers the node voltage probe on N", () => {
  const meters = CATEGORIES.find(group => group.id === "meters");
  assert.equal(meters.label, "측정");
  assert.ok(meters.parts.includes(PARTS.voltageProbe));
  assert.equal(PARTS.voltageProbe.label, "노드 전압계");
  assert.equal(PARTS.voltageProbe.key, "N");
  assert.equal(shortcutOf({ key: "n" }), PARTS.voltageProbe.key);
  assert.deepEqual(Object.values(PARTS).filter(part => part.key === "N"), [PARTS.voltageProbe]);
});

test("the editor can connect a node voltage probe to a signal net through the core", async () => {
  const opened = await call("inspect", { file: `${root}examples/control-signals.litzsim` });
  const sheet = await apply(opened, [
    { op: "add", type: "voltageProbe", grid: [-3, 3] },
    { op: "connect", a: "VP1.p", b: "RAMP1.out" },
  ]);
  const { pins, segments, signalNets } = sheet.layout;
  assert.equal(pins["VP1.p"].netId, "ramp");
  assert.equal(pins["VP1.p"].signalDirection, "input");
  assert.ok(signalNets.includes("ramp"));
  const branch = segments.find(segment => segment.terminals[0] === "VP1.p");
  assert.ok(branch);
  assert.equal(wireStyle(signalNets, branch.netId).stroke, "var(--id-color-accent-blue-paper)");

  for (const [type, id] of [["voltmeter", "VM1"], ["ammeter", "AM1"], ["constant", "CONST2"]]) {
    const terminal = type === "constant" ? `${id}.out` : `${id}.p`;
    const refused = await send("apply", {
      document: sheet.document, expectedRevision: sheet.revision,
      ops: [{ op: "add", type }, { op: "connect", a: "VP1.p", b: terminal }],
    });
    assert.equal(refused.ok, false);
    assert.match(refused.error.message, type === "constant"
      ? /^Signal net has multiple outputs:/ : /^Cannot connect signal and electrical terminals:/);
  }
  const refused = await send("apply", {
    document: sheet.document, expectedRevision: sheet.revision,
    ops: [{ op: "insertInBranch", type: "ammeter", terminals: branch.terminals, from: branch.from, to: branch.to }],
  });
  assert.equal(refused.ok, false);
  assert.equal(refused.error.message, "expected an electrical branch");
});

test("recording visibility follows enabled quantities and keeps always-recorded meters separate", async () => {
  const sheet = await apply(await rc(), [
    { op: "add", type: "ammeter", grid: [0, 10] },
    { op: "add", type: "voltmeter", grid: [3, 10] },
    { op: "add", type: "voltageProbe", grid: [6, 10] },
    { op: "add", type: "constant", grid: [9, 10] },
    { op: "setRecording", id: "R1", quantity: "voltage", enabled: true },
    { op: "setRecording", id: "R1", quantity: "current", enabled: true },
    { op: "setRecording", id: "CONST1", quantity: "output", enabled: true },
  ]);
  const { configurable, meters } = recordedParts(sheet);
  assert.deepEqual(configurable, [
    { id: "CONST1", quantities: ["output"], tag: "OUT" },
    { id: "R1", quantities: ["voltage", "current"], tag: "V·I" },
  ]);
  assert.deepEqual(new Set(meters.map(item => item.type)), new Set(["ammeter", "voltmeter", "voltageProbe"]));
  assert.ok(meters.every(({ id, tag }) => tag === "계측" && !sheet.document.parts[id].record));
  assert.deepEqual(sheet.layout.symbols.filter(symbol => symbol.alwaysRecorded)
    .map(({ id, alwaysRecorded }) => [id, alwaysRecorded]), [
    ["AM1", "current"], ["VC", "voltage"], ["VM1", "voltage"], ["VP1", "voltage"],
  ]);
  const ammeter = sheet.layout.symbols.find(symbol => symbol.id === "AM1");
  const layout = { symbols: [{ ...ammeter, alwaysRecorded: undefined }] };
  assert.deepEqual(recordedParts({ document: sheet.document, layout }).meters, []);
  const disabled = await apply(sheet, [
    { op: "setRecording", id: "R1", quantity: "voltage", enabled: false },
    { op: "setRecording", id: "CONST1", quantity: "output", enabled: false },
  ]);
  assert.deepEqual(recordedParts(disabled), { configurable: [{ id: "R1", quantities: ["current"], tag: "I" }], meters });
  const menu = (source, id, busy = false) => recordingActions(source, id, busy, ops => ops);
  for (const id of [undefined, "GND", ...meters.map(meter => meter.id)]) assert.deepEqual(menu(sheet, id), []);
  const [record] = menu(disabled, "R1");
  assert.equal(record.label, "기록");
  assert.deepEqual(record.children.map(item => [item.label, item.checked, item.disabled]),
    [["전압", false, false], ["전류", true, false]]);
  const [voltage, current] = record.children;
  assert.deepEqual(voltage.run(), [{ op: "setRecording", id: "R1", quantity: "voltage", enabled: true }]);
  assert.deepEqual(current.run(), [{ op: "setRecording", id: "R1", quantity: "current", enabled: false }]);
  const [updated] = menu(sheet, "R1", true);
  assert.equal(record.id, updated.id);
  assert.deepEqual(updated.children.map(item => item.id), [voltage.id, current.id]);
  assert.ok(updated.children.every(item => item.checked && item.disabled));
  const [output] = menu(disabled, "CONST1")[0].children;
  assert.equal(output.label, "출력");
  assert.equal(output.checked, false);
});

test("the control library, recording and wire styles follow the core layout", async () => {
  const sheet = await apply(await rc(), [
    { op: "add", type: "constant", grid: [1, 10] },
    { op: "add", type: "sum", grid: [6, 11] },
    { op: "connect", a: "CONST1.out", b: "SUM1.in1" },
    { op: "setRecording", id: "SUM1", quantity: "output", enabled: true },
  ]);
  const { pins, segments, signalNets, symbols } = sheet.layout;
  const categories = libraryCategories(sheet.layout);
  const control = categories.find(group => group.id === "control");
  assert.equal(control.label, "제어");
  assert.deepEqual(control.parts.map(part => [tileId(part), part.key]), [
    ["pwm", "P"], ["dutyPwm", undefined], ["digitalPwm", undefined], ["phaseShiftPwm", undefined], ["voltageSensor", undefined], ["currentSensor", undefined],
    ["constant", undefined], ["step", undefined], ["ramp", undefined], ["sum", undefined], ["multiply", undefined], ["divide", undefined],
    ["acInjection", undefined], ["mathFunction", undefined], ["sin", undefined], ["cos", undefined], ["atan2", undefined],
    ["abcToAlphaBeta", undefined], ["alphaBetaToAbc", undefined],
    ["alphaBetaToDq", undefined], ["dqToAlphaBeta", undefined], ["gain", undefined],
    ["sampler", undefined], ["limiter", undefined], ["integrator", undefined], ["pi", undefined], ["transferFunction", undefined],
    ["lowPassFilter", undefined], ["notchFilter", undefined], ["prController", undefined], ["type2", undefined], ["leadLag", undefined], ["carrier", undefined],
    ["comparator", undefined], ["not", undefined], ["and", undefined], ["or", undefined], ["xor", undefined],
  ]);
  assert.equal(partLabel("digitalPwm"), "디지털 PWM");
  assert.ok(categories.find(group => group.id === "switches").parts.some(part => part.type === "timedSwitch"));
  const future = libraryCategories({ controlKinds: ["futureBlock"] }, "기타").find(group => group.id === "control");
  assert.deepEqual(future.parts, [{ type: "futureBlock", label: "futureBlock" }]);
  assert.deepEqual(future.subgroups.map(group => [group.label, group.parts]), [["기타", future.parts]]);
  const buck = await call("inspect", { file: `${root}examples/buck-voltage-loop.litzsim` });
  const { layout: loop } = await apply(buck, [{ op: "add", type: "pwm", grid: [0, 15] }]);
  assert.equal(DUTY_UPDATE_LABELS[loop.symbols.find(symbol => symbol.id === "PWM").dutyUpdateTiming], "주기 시작");
  assert.equal(loop.symbols.find(symbol => symbol.id === "PWM1").dutyUpdateTiming, undefined);
  const sum = symbols.find(symbol => symbol.id === "SUM1");
  assert.deepEqual(sum.recordable.map(quantity => RECORDING_LABELS[quantity]), ["출력 기록"]);
  assert.deepEqual(sheet.document.parts.SUM1.record, { output: true });

  const signal = pins["CONST1.out"].netId;
  assert.deepEqual(signalNets, [signal]);
  assert.ok(segments.some(segment => segment.netId === signal));
  assert.ok(segments.some(segment => segment.netId === "input"));
  assert.deepEqual(wireStyle(signalNets, signal), { stroke: "var(--id-color-accent-blue-paper)", strokeWidth: 1.5 });
  assert.deepEqual(wireStyle(signalNets, "input"), {});
  const refused = await send("apply", {
    document: sheet.document, expectedRevision: sheet.revision,
    ops: [{ op: "connect", a: "CONST1.out", b: "R1.p" }],
  });
  assert.equal(refused.ok, false);
  assert.match(refused.error.message, /^Cannot connect signal and electrical terminals:/);

  assert.ok(sum.strokes.some(stroke => stroke.kind === "circle"));
  assert.deepEqual(sheet.document.parts.SUM1.parameters, { inputs: "|+-", iconShape: "round" });
  const hasStroke = points => sum.strokes.some(stroke =>
    stroke.kind === "polyline" && JSON.stringify(stroke.points) === JSON.stringify(points));
  assert.ok(hasStroke([[-16, 0], [-8, 0]]));
  assert.ok(hasStroke([[-12, -4], [-12, 4]]));
  assert.ok(hasStroke([[-4, 12], [4, 12]]));
  assert.ok(!hasStroke([[0, 8], [0, 16]]));
  const changed = await apply(sheet, [
    { op: "setParameter", id: "SUM1", key: "inputs", value: "|++-" },
    { op: "setParameter", id: "SUM1", key: "iconShape", value: "rectangular" },
  ]);
  assert.deepEqual(changed.document.parts.SUM1.parameters, { inputs: "|++-", iconShape: "rectangular" });
  assert.equal(changed.layout.pins["SUM1.in3"].signalDirection, "input");
  assert.equal(changed.layout.symbols.find(symbol => symbol.id === "SUM1").strokes.some(stroke => stroke.kind === "circle"), false);
  const invalid = await send("apply", {
    document: sheet.document, expectedRevision: sheet.revision,
    ops: [{ op: "setParameter", id: "SUM1", key: "inputs", value: "|" }],
  });
  assert.equal(invalid.ok, false);
  assert.equal(invalid.error.targetId, "SUM1");
  assert.match(invalid.error.message, /^inputs /);
});

test("the operators of a product are refused in Korean for invalid inputs", async () => {
  const sheet = await apply(await rc(), [
    { op: "add", type: "sum", grid: [6, 11] }, { op: "add", type: "multiply", grid: [12, 11] },
    { op: "add", type: "multiply", inputs: "*/", grid: [18, 11] },
  ]);
  for (const value of ["+-", "a", "|", "", "0", "1.5", "2*3"]) {
    const { ok, error } = await send("apply", {
      document: sheet.document, expectedRevision: sheet.revision,
      ops: [{ op: "setParameter", id: "MUL1", key: "inputs", value }],
    });
    assert.equal(ok, false, value);
    assert.match(expressionProblem(error), /^입력 연산에는 \*, \/, \|와 양의 정수만 쓸 수 있습니다\./, value);
  }
});

test("a product and a quotient keep their signal pins, symbols and connections after saving and reopening", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-multiply-"));
  try {
    const file = path.join(folder, "multiply.litzsim");
    const blank = await call("create", { file });
    const sheet = await apply(blank, [
      { op: "add", type: "multiply", grid: [6, 5] },
      { op: "add", type: "constant", grid: [0, 4] },
      { op: "connect", a: "CONST1.out", b: "MUL1.in1" },
      { op: "connect", a: "CONST1.out", b: "MUL1.in2" },
      { op: "setRecording", id: "MUL1", quantity: "output", enabled: true },
      { op: "add", type: "multiply", inputs: "*/", grid: [12, 6] },
      { op: "add", type: "constant", grid: [6, 9] },
      { op: "connect", a: "MUL1.out", b: "MUL2.in1" },
      { op: "connect", a: "CONST2.out", b: "MUL2.in2" },
      { op: "setRecording", id: "MUL2", quantity: "output", enabled: true },
    ]);
    await call("save", { file, document: sheet.document, expectedDiskRevision: blank.diskRevision });
    const opened = await call("inspect", { file });
    assert.deepEqual(opened.document, sheet.document);
    const layout = await call("layout", { document: opened.document });
    assert.deepEqual(layout.issues, []);
    assert.deepEqual(["in1", "in2", "out"].map(pin => layout.pins["MUL1." + pin].signalDirection),
      ["input", "input", "output"]);
    const symbol = layout.symbols.find(s => s.id === "MUL1");
    const drawn = (symbol, points) => symbol.strokes.some(s => JSON.stringify(s.points) === JSON.stringify(points));
    assert.ok(drawn(symbol, [[-8, -8], [8, 8]]) && drawn(symbol, [[-8, 8], [8, -8]]));
    const [num, den, out] = ["in1", "in2", "out"].map(pin => layout.pins["MUL2." + pin]);
    assert.deepEqual([num, den, out].map(pin => pin.signalDirection), ["input", "input", "output"]);
    assert.ok(num.at[1] < den.at[1]);
    // The ÷ is at the denominator, and its operators are drawn instead of written.
    const divided = layout.symbols.find(s => s.id === "MUL2");
    assert.equal(drawn(divided, [[-8, -8], [8, 8]]), false);
    assert.deepEqual(divided.strokes.filter(s => s.filled).map(s => s.center), [[-11, 27], [-11, 37]]);
    assert.equal(layout.labels.some(l => l.terminalId?.startsWith("MUL2.")), false);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("new control and switch types use the same display names in the library and properties", async () => {
  const { layout } = await apply(await rc(), []);
  const entries = libraryCategories(layout).flatMap(group => group.parts);
  for (const [type, label] of [
    ["acInjection", "AC 주입"], ["mathFunction", "수식"], ["sin", "사인 (sin)"], ["cos", "코사인 (cos)"], ["atan2", "아크탄젠트 (atan2)"],
    ["abcToAlphaBeta", "클라크 변환 (abc → αβ)"], ["alphaBetaToAbc", "역 클라크 변환 (αβ → abc)"],
    ["alphaBetaToDq", "파크 변환 (αβ → dq)"], ["dqToAlphaBeta", "역 파크 변환 (dq → αβ)"],
    ["lowPassFilter", "저역 통과 필터"], ["notchFilter", "노치 필터"], ["prController", "PR 제어기"],
    ["type2", "Type II 보상기"], ["leadLag", "Lead–Lag 보상기"],
    ["integrator", "적분기"], ["pi", "PI 제어기"], ["transferFunction", "전달함수"], ["dutyPwm", "듀티 입력 PWM"], ["carrier", "캐리어"], ["comparator", "비교기"], ["not", "NOT 게이트"], ["and", "AND 게이트"], ["or", "OR 게이트"], ["xor", "XOR 게이트"], ["timedSwitch", "시간 스위치"], ["variableResistor", "가변저항"],
  ]) {
    assert.equal(entries.find(part => part.type === type)?.label, label);
    assert.equal(partLabel(type), label);
  }
  // One block type has two tiles. A placed block can be either, so its name covers both.
  assert.deepEqual(entries.filter(part => part.type === "multiply").map(part => part.label), ["곱셈", "나눗셈"]);
  assert.equal(partLabel("multiply"), "곱셈·나눗셈");
});

test("coordinate transform choices and optional terminals follow the core layout", async () => {
  const initial = await apply(await rc(), [
    { op: "add", type: "abcToAlphaBeta", grid: [20, 0] },
    { op: "add", type: "alphaBetaToAbc", grid: [26, 0] },
    { op: "add", type: "alphaBetaToDq", grid: [20, 6] },
    { op: "add", type: "dqToAlphaBeta", grid: [26, 6] },
  ]);
  const choices = (sheet, id, parameter) => Object.fromEntries(
    sheet.layout.symbols.find(symbol => symbol.id === id).choices)[parameter];
  for (const [ids, parameter] of [
    [["ABC2AB1", "AB2ABC1"], "zeroSequence"],
    [["AB2DQ1", "DQ2AB1"], "alignment"],
  ]) {
    for (const id of ids) {
      const [label, options] = CHOICES[parameter];
      assert.ok(label);
      assert.deepEqual(choices(initial, id, parameter), Object.keys(options));
      assert.equal(initial.document.parts[id].parameters[parameter], Object.keys(options)[0]);
    }
  }
  assert.equal(initial.layout.pins["ABC2AB1.zero"], undefined);
  assert.equal(initial.layout.pins["AB2ABC1.zero"], undefined);
  const enabled = await apply(initial, [
    { op: "setParameter", id: "ABC2AB1", key: "zeroSequence", value: "on" },
    { op: "setParameter", id: "AB2ABC1", key: "zeroSequence", value: "on" },
    { op: "connect", a: "ABC2AB1.zero", b: "AB2ABC1.zero" },
  ]);
  assert.equal(enabled.layout.pins["ABC2AB1.zero"].signalDirection, "output");
  assert.equal(enabled.layout.pins["AB2ABC1.zero"].signalDirection, "input");
  assert.ok(enabled.layout.segments.some(segment => segment.terminals.includes("ABC2AB1.zero")));
  assert.deepEqual(enabled.layout.issues, []);
});

test("a NOT of a continuous signal on a gate fails the run with the rejected output and the allowed signals", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-not-gate-"));
  try {
    const file = path.join(folder, "synchronous-buck.litzsim");
    copyFileSync(`${root}examples/synchronous-buck.litzsim`, file);
    // The editor connects any signal output to the NOT; only the core judges the gate.
    const sheet = await apply(await call("inspect", { file }), [
      { op: "add", type: "not", grid: [13, 15] },
      { op: "disconnect", pin: "Q2.g" },
      { op: "connect", a: "CMD.out", b: "NOT1.in" },
      { op: "connect", a: "NOT1.out", b: "Q2.g" },
    ]);
    assert.equal(sheet.layout.symbols.find(symbol => symbol.id === "NOT1").type, "not");
    const started = await call("start", { file, document: sheet.document, expectedRevision: sheet.revision });
    let status = started;
    while (["running", "stopping"].includes(status.state)) {
      await new Promise(resolve => setTimeout(resolve, 50));
      status = await call("status", startRequest({ file, runId: started.runId }));
    }
    assert.equal(status.state, "failed");
    const [card] = editorNotices(null, status, null);
    assert.equal(card.message, "실행 실패 — Q2.g 게이트는 CMD.out에서 NOT1 블록을 거쳐 온 신호를 받을 수 없습니다. "
      + "NOT에는 PWM·비교기 출력 또는 디지털 PWM의 게이트 출력을 연결하세요.");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("frequency preview matches analytic gains and phases at filter design points", async () => {
  const kinds = ["lowPassFilter", "notchFilter", "prController", "type2", "leadLag"];
  const first = await apply(await call("new"), kinds.map((type, i) => ({ op: "add", type, grid: [5 * i, 0] })));
  const { LPF1, NOTCH1, PR1, TYPE21, LEAD1 } = first.layout.transferFunctions;
  const db = magnitude => 20 * Math.log10(magnitude);
  const check = (ratio, hz, gain, phase) => {
    const point = responseAt(ratio, hz);
    assert.ok(Math.abs(point.gain_dB - gain) < 1e-8, JSON.stringify(point));
    assert.ok(Math.abs(point.phase_deg - phase) < 1e-8, JSON.stringify(point));
  };
  const half = db(Math.SQRT1_2);
  check(LPF1, 1000, half, -45);
  const second = await apply(first, [{ op: "setParameter", id: "LPF1", key: "order", value: 2 },
    { op: "setParameter", id: "NOTCH1", key: "gain", value: 0 }]);
  check(second.layout.transferFunctions.LPF1, 1000, db(1 / (2 * .707)), -90);
  assert.deepEqual(frequencyCurve(second.layout.transferFunctions.NOTCH1, [100]).points, []);
  const mid = Math.hypot(100, 25);
  check(NOTCH1, mid - 25, half, -45);
  check(NOTCH1, mid + 25, half, 45);
  assert.equal(responseAt(NOTCH1, 100).gain_dB, -Infinity);
  const notch = frequencyCurve(NOTCH1, [100]).points;
  assert.deepEqual(responseAxis(notch, "gain"), { min: -80, max: 0, labels: [-80, -40, 0] });
  const allPass = frequencyCurve({ numerator: [-.0000375, 1], denominator: [.0000375, 1] }, []);
  assert.deepEqual(responseAxis(allPass.points, "gain").labels, [-1, 0, 1]);
  assert.deepEqual(responseAxis([{ gain: .14 }, { gain: .14 }], "gain").labels, [-.86, .14, 1.14]);
  for (const [peak, top] of [[-13.2, 0], [1.1, 20], [-21, -20]]) {
    assert.deepEqual(responseAxis([{ gain: peak }, { gain: -160 }], "gain").labels, [top - 80, top - 40, top]);
  }
  const path = gains => responsePath(gains.map((gain, i) => ({ frequency_Hz: 10 ** i,
    gain: Number.isFinite(gain) ? gain : null, gain_dB: gain })), "gain", -80, Math.log10, v => -v);
  assert.equal(path([-60, -100, -120, -40]), "M0.00 60.00L0.50 80.00M2.50 80.00L3.00 40.00");
  assert.equal(path([-90, -100]), "");
  assert.equal(path([-20, -Infinity, -20]), "M0.00 20.00L1.00 80.00L2.00 20.00");
  assert.deepEqual(responseAxis(notch, "phase").labels, [-90, 0, 90]);
  assert.deepEqual(responseAxis(frequencyCurve(LPF1, [1000]).points, "phase").labels, [-90, -45, 0]);
  assert.deepEqual(responseAxis([{ phase: -108 }, { phase: -91 }], "phase").labels, [-110, -100, -90]);
  check(PR1, 50, db(11), 0);
  for (const hz of [1000, 10000]) {
    const z = hz / 1000, p = hz / 10000;
    const gain = db(Math.hypot(1, z) / Math.hypot(1, p));
    const phase = (Math.atan(z) - Math.atan(p)) * 180 / Math.PI;
    check(LEAD1, hz, gain, phase);
    check(TYPE21, hz, gain - db(z), phase - 90);
  }
});

test("filter edits keep their scalar sources, limit slots and computed transfer through copy and reopen", async () => {
  const types = ["lowPassFilter", "notchFilter", "prController", "type2", "leadLag"];
  const ids = ["LPF1", "NOTCH1", "PR1", "TYPE21", "LEAD1"];
  const set = (id, key, value) => ({ op: "setParameter", id, key, value });
  const added = await apply(await call("new"), [
    ...types.map((type, i) => ({ op: "add", type, grid: [5 * i, 0] })),
    { op: "setVariable", name: "fsw", value: "40k" },
    ...ids.map((id, i) => set(id, i < 3 ? "frequency_Hz" : "poleFrequency_Hz", "fsw / 2")),
    set("LPF1", "order", "1+1"), set("LPF1", "dampingRatio", "1/sqrt(2)"),
    set("NOTCH1", "gain", 0), set("PR1", "kr", -1), set("TYPE21", "min", "-1/2"),
    set("LEAD1", "gain", "-2"),
  ]);
  assert.deepEqual(ids.map(id => added.layout.transferFunctions[id].directFeedthrough), [false, false, true, false, true]);
  const changed = await apply(added, [
    set("LPF1", "order", 1), { op: "renameVariable", name: "fsw", newName: "rate" },
    { op: "rename", id: "LPF1", newId: "Filter" },
  ]);
  assert.equal(changed.layout.transferFunctions.Filter.order, 1);
  const { text } = await call("copy", { document: changed.document, partIds: ["Filter"] });
  const pasted = await apply(changed, [{ op: "paste", fragment: JSON.parse(text), grid: [0, 5] }]);
  const copy = Object.keys(pasted.document.parts).find(id => !Object.hasOwn(changed.document.parts, id));
  assert.deepEqual(pasted.document.parts[copy], changed.document.parts.Filter);
  const final = await apply(pasted, [set("Filter", "order", 2)]);
  const { document, transferFunctions } = await call("inspect", { document: final.document });
  assert.equal(document.version, 37);
  assert.deepEqual(transferFunctions, final.layout.transferFunctions);
  assert.equal(document.parts.Filter.parameters.dampingRatio, "1/sqrt(2)");
  assert.equal(document.parts.TYPE21.parameters.max, "inf");
  assert.equal(document.parts.TYPE21.parameters.min, "-1/2");
  assert.equal(transferFunctions.Filter.order, 2);
  for (const { parameters } of Object.values(document.parts)) {
    assert.equal(parameters.frequency_Hz ?? parameters.poleFrequency_Hz, "rate / 2");
    assert.ok(!("numerator" in parameters));
  }
  for (const [id, key, value] of [["Filter", "order", 3], ["Filter", "dampingRatio", 0],
    ["NOTCH1", "bandwidth_Hz", -1], ["PR1", "bandwidth_rad_s", 0], ["TYPE21", "min", 2],
    ["LEAD1", "zeroFrequency_Hz", 0], ["Filter", "initialState", [0]], ["PR1", "sampleClock", {}]]) {
    const ops = [set(id, key, value)];
    if (id === "TYPE21") ops.push(set(id, "max", 1));
    const { error } = await send("apply", { document, expectedRevision: final.revision, ops });
    assert.equal(error.targetId, id);
    assert.equal(error.path, `/parts/${id}/parameters/${key}`);
  }
  for (const part of Object.values(document.parts)) {
    const { error } = await send("inspect", { document: { ...document, version: 36, parts: { F: part }, layout: {} } });
    assert.equal(error.path, "/parts/F/type");
  }
});

test("both transfer inputs retain core coefficients exactly through apply", async () => {
  const sheet = await call("inspect", { file: root + "examples/buck-transfer-function.litzsim" });
  const replace = (state, next) => apply(state, transferParameterOps("TF1", state.document.parts.TF1.parameters, next));
  const source = sheet.transferFunctions.TF1;
  assert.equal(transferExpression({ numerator: [.02, 50], denominator: [1, 0] }), "(0.02*s+50)/(s)");
  for (const [numerator, denominator, expected] of [
    [[-.0000375, 1], [.0000375, 1], "(-0.0000375*s+1)/(0.0000375*s+1)"],
    [[-1, 0, 1e22, 0], [1, 0, -2.123456789012345, 0, 0, 0, 0, 0, 5e-324],
      "(-s^3+1e+22*s)/(s^8-2.123456789012345*s^6+5e-324)"],
    [[0], [1, 0], "(0)/(s)"],
  ]) {
    const coefficients = await replace(sheet, { numerator, denominator });
    const text = transferExpression(coefficients.layout.transferFunctions.TF1);
    assert.equal(text, expected);
    const roundTrip = await replace(coefficients, { expression: text });
    assert.deepEqual(roundTrip.layout.transferFunctions.TF1.numerator, numerator);
    assert.deepEqual(roundTrip.layout.transferFunctions.TF1.denominator, denominator);
  }
  const expression = await replace(sheet, { expression: transferExpression(source) });
  for (const key of ["numerator", "denominator"]) assert.deepEqual(expression.layout.transferFunctions.TF1[key], source[key]);

  const composed = await apply(expression, [
    ...Object.entries({ T_d: 75e-6, Gc: "(1-s*T_d/2)/(1+s*T_d/2)", K: 1.2345678901234567 })
      .map(([name, value]) => ({ op: "setVariable", name, value })),
    { op: "setParameter", id: "TF1", key: "expression", value: "K*Gc/(1+s*T_d)" },
  ]);
  const ratio = composed.layout.transferFunctions.TF1;
  assert.deepEqual(transferNames(ratio), ["K", "Gc", "T_d"]);
  const rows = { numerator: coefficientSlots(ratio.numerator, ratio.order), denominator: coefficientSlots(ratio.denominator, ratio.order) };
  const result = await replace(composed, slotCoefficients(rows));
  for (const key of ["numerator", "denominator"]) assert.deepEqual(result.layout.transferFunctions.TF1[key], ratio[key]);
  const withNames = await replace(result, { numerator: ["K*2"], denominator: ["T_d", 1] });
  assert.deepEqual(transferNames(withNames.layout.transferFunctions.TF1), ["K", "T_d"]);
});

test("unmarked transfer curves have a finite positive range even without a corner", () => {
  for (const [numerator, denominator] of [
    [[1], [1, 0]], [[1, 0], [1, 1]], [[1e-26, 1], [1e-25, 1]], [[0], [1, 0]],
    [[1], [1e-8, 8e-7, 28e-6, 56e-5, .007, .056, .28, .8, 1]],
  ]) {
    const { low, high, zero } = frequencyCurve({ numerator, denominator }, []);
    assert.ok(10 ** low > 0 && low < high && Number.isFinite(10 ** high));
    assert.equal(zero, numerator[0] === 0);
  }
  assert.equal(frequencyCurve({ numerator: [1], denominator: [1, 2 * Math.PI * 1000, 0] }, []).low, 2);
});


test("transfer function coefficients are typed as text and checked only by the core", async () => {
  const blank = await call("new");
  const sheet = await apply(blank, [{ op: "add", type: "transferFunction", grid: [0, 0] }]);
  const symbol = sheet.layout.symbols.find(item => item.id === "TF1");
  assert.deepEqual(symbol.arrays, ["numerator", "denominator", "initialState"]);
  assert.equal(symbol.meterMark.text, "TF");
  assert.deepEqual(symbol.arrays.map(name => PARAMETER_LABELS[name]),
    ["분자 계수 (s 내림차순)", "분모 계수 (s 내림차순)", "초기 상태 (비우면 0)"]);
  assert.deepEqual(sheet.document.parts.TF1.parameters, { expression: "1/(100u*s+1)" });
  assert.deepEqual(sheet.layout.resolvedParameters.TF1, { numerator: [1], denominator: [1e-4, 1] });
  // The field sends the typed text unchanged; the core returns the arrays.
  const typed = await apply(sheet, [
    { op: "setParameter", id: "TF1", key: "numerator", value: "1 0" },
    { op: "setParameter", id: "TF1", key: "denominator", value: "1, 0,98696.044" },
    { op: "setParameter", id: "TF1", key: "initialState", value: "0.5, -2" },
  ]);
  assert.deepEqual(typed.document.parts.TF1.parameters,
    { numerator: [1, 0], denominator: [1, 0, 98696.044], initialState: [0.5, -2] });
  assert.equal(arrayText(typed.document.parts.TF1.parameters.denominator), "1, 0, 98696.044");
  const reordered = await send("apply", {
    document: typed.document, expectedRevision: typed.revision,
    ops: [{ op: "setParameter", id: "TF1", key: "denominator", value: "1e-4 1" }],
  });
  assert.equal(reordered.ok, true);
  assert.equal(reordered.document.parts.TF1.parameters.initialState, undefined);
  assert.deepEqual(reordered.receipt.notices.map(notice => [notice.targetId, notice.message]),
    [["TF1", "initialState cleared: it had 2 values and the denominator now has order 1"]]);
  const refused = await send("apply", {
    document: typed.document, expectedRevision: typed.revision,
    ops: [{ op: "setParameter", id: "TF1", key: "denominator", value: "1, x" }],
  });
  assert.equal(refused.ok, false);
  assert.equal(refused.error.targetId, "TF1");
  assert.equal(refused.error.message, "denominator must be finite numbers separated by spaces or commas");

  const invoke = coreCall(send);
  const input = { document: sheet.document, expectedRevision: sheet.revision };
  const ops = [
    { op: "setVariable", name: "f_c", value: "2k" },
    { op: "setParameter", id: "TF1", key: "expression", value: "f_c/(s+f_c)" },
  ];
  const draft = await invoke("preview", { ...input, ops });
  assert.equal(draft.revision, sheet.revision);
  assert.deepEqual(draft.transferFunctions.TF1.source, { expression: "f_c/(s+f_c)" });
  const accepted = await invoke("apply", { ...input, ops });
  assert.deepEqual(draft.transferFunctions, accepted.layout.transferFunctions);
  assert.deepEqual(draft.resolvedParameters.TF1, { numerator: [2000], denominator: [1, 2000] });

  const composed = await invoke("preview", { ...input, ops: [
    ...Object.entries({ Kp: 0.05, Ki: 200, wc: "2*pi*2k", Gc: "Kp + Ki/s", Gf: "wc/(s+wc)", Gol: "Gc*Gf" })
      .map(([name, value]) => ({ op: "setVariable", name, value })),
    { op: "setParameter", id: "TF1", key: "expression", value: "Gol" },
  ] });
  const { variables, transferFunctions: { TF1 } } = composed;
  assert.equal(expandedExpressionLatex(TF1.syntax.expression, variables),
    String.raw`\left(\mathrm{Kp} + \frac{\mathrm{Ki}}{s}\right)\cdot \frac{\mathrm{wc}}{s + \mathrm{wc}}`);
  const fraction = transferLatex(variables.Gol, { compact: true, prefix: "" });
  assert.equal(transferLatex(TF1, { compact: true }), "H(s) = " + fraction);
  assert.match(fraction, /2\.51327\\,\\mathrm\{M\}/);

  const restore = { expectedBefore: sheet.revision, expectedAfter: accepted.layout.revision };
  const undone = await invoke("undo", { ...restore, document: accepted.document, previous: sheet.document });
  const redone = await invoke("redo", { ...restore, document: undone.document, next: accepted.document });
  assert.deepEqual(redone.document, accepted.document);
  await assert.rejects(invoke("redo", { ...restore, document: redone.document, next: accepted.document }),
    error => error.code === "revisionConflict");
  await assert.rejects(invoke("apply", {
    document: redone.document, expectedRevision: redone.layout.revision,
    ops: [{ op: "removeVariable", name: "f_c" }],
  }), error => error.reason === "inUse" && error.path === "/variables/f_c"
    && error.uses.join() === "/parts/TF1/parameters/expression");
  await assert.rejects(invoke("apply", {
    document: redone.document, expectedRevision: redone.layout.revision,
    ops: [{ op: "setVariable", name: "wc", value: "2*이득" }],
  }), error => error.path === "/variables/wc" && error.expression.start === 2 && error.expression.end === 4);
});

test("properties request a preview for the selected source using the current document", async () => {
  const sheet = await call("inspect", { file: `${root}examples/control-signals.litzsim` });
  const request = sourcePreviewRequest(sheet.document, "RAMP1");
  assert.deepEqual(request, { document: sheet.document, partId: "RAMP1" });
  assert.equal(sourcePreviewRequest(sheet.document, "SUM1"), null);
  const buck = await call("inspect", { file: `${root}examples/buck-voltage-loop.litzsim` });
  assert.equal(sourcePreviewRequest(buck.document, "PWM"), null);
  const before = await call("sourcePreview", request);
  const changed = await apply(sheet, [{ op: "setParameter", id: "RAMP1", key: "slope_per_s", value: 8 }]);
  const after = await call("sourcePreview", sourcePreviewRequest(changed.document, "RAMP1"));
  assert.notDeepEqual(before.points, after.points);
  assert.deepEqual(after.events, [{ kind: "rampEnd", time: 0.5 }]);
  const invalidEdit = await send("apply", {
    document: changed.document,
    expectedRevision: changed.revision,
    ops: [{ op: "setParameter", id: "RAMP1", key: "slope_per_s", value: -8 }],
  });
  assert.equal(invalidEdit.ok, false);
  assert.equal(invalidEdit.error.message, "Ramp slope must point toward finalValue");

  const invalidDocument = structuredClone(changed.document);
  invalidDocument.parts.RAMP1.parameters.slope_per_s = -8;
  const invalidPreview = await send("sourcePreview", sourcePreviewRequest(invalidDocument, "RAMP1"));
  assert.equal(invalidPreview.ok, false);
  assert.equal(invalidPreview.error.message, "Ramp slope must point toward finalValue");
});

test("a new circuit with only a changed simulation setting is unsaved", async () => {
  const created = await call("new");
  const blank = { document: created.document, revision: created.revision };
  assert.equal(isDirty(blank.revision, created.revision), false);
  const timed = await apply(blank, [{ op: "setSimulation", key: "stopTime_s", value: 0.002 }]);
  assert.equal(isDirty(timed.revision, created.revision), true);
  const undone = await call("undo", {
    document: timed.document, expectedAfter: timed.revision, expectedBefore: blank.revision, previous: blank.document,
  });
  assert.equal(isDirty(undone.layout.revision, created.revision), false);
});

test("closing asks about a variable draft that would be lost, and only then", () => {
  const Kp = { source: 0.05, value: 0.05 };
  const storage = { disk: { revision: "saved" } };
  let drafts = new Map();
  const unsaved = (name, fields) => {
    drafts = updateVariableDraft(drafts, name, name && Kp, previous => ({ ...previous, ...fields }));
    return hasUnsavedWork("saved", storage, { variableDrafts: drafts });
  };
  assert.equal(hasUnsavedWork("edited", storage, { variableDrafts: drafts }), true);
  assert.equal(hasUnsavedWork("saved", storage, { waiting: true, variableDrafts: drafts }), true, "an edit on its way");
  assert.equal(hasUnsavedWork("saved", storage, { hasRefused: true, variableDrafts: drafts }), true, "a refused property value");
  assert.deepEqual([unsaved("Kp", { draft: "0.07" }), unsaved("Kp", { draft: "0.05" }), unsaved("Kp", { draft: "" })], [true, false, true]);
  assert.equal(unsaved("Kp", { draft: undefined, attempted: true }), false, "a left field without a change");
  assert.deepEqual([unsaved("Kp", { rename: "Kq" }), unsaved("Kp", { rename: "Kp" })], [true, false]);
  assert.deepEqual([unsaved(undefined, { newName: "gain" }), unsaved(undefined, { draft: "2*Kp" })], [false, true],
    "a new variable needs a name and a value");
  assert.equal(unsaved(undefined, { newName: " " }), false);
});

test("undo after keeping local edits remains dirty against the external disk revision", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-revision-"));
  try {
    const file = path.join(folder, "circuit.litzsim");
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const initial = await call("inspect", { file });
    const local = await apply(initial, [{ op: "setSimulation", key: "stopTime_s", value: 0.007 }]);
    const changed = await apply(initial, [{ op: "setSimulation", key: "stopTime_s", value: 0.009 }]);
    await call("save", { file, document: changed.document, expectedDiskRevision: initial.diskRevision });
    const external = await call("inspect", { file });
    const undone = await call("undo", {
      document: local.document, expectedAfter: local.revision, expectedBefore: initial.revision, previous: initial.document,
    });
    const storage = { disk: { revision: external.revision, diskRevision: external.diskRevision, confirmOverwrite: true } };
    assert.equal(undone.layout.revision, initial.revision);
    assert.notEqual(undone.layout.revision, external.revision);
    assert.equal(isDiskDirty(undone.layout.revision, storage), true);
    assert.equal(isDiskDirty(external.revision, storage), false);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("another screen restoring the initial value after Keep requires a new conflict decision", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-restore-"));
  try {
    const file = path.join(folder, "circuit.litzsim");
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const openedA = await call("inspect", { file });
    const openedB = await call("inspect", { file });
    const screenA = await apply(openedA, [{ op: "setSimulation", key: "stopTime_s", value: 0.007 }]);
    const screenB = await apply(openedB, [{ op: "setSimulation", key: "stopTime_s", value: 0.009 }]);
    const savedB = await call("save", { file, document: screenB.document, expectedDiskRevision: openedB.diskRevision });
    const keptA = await call("inspect", { file });
    const undoneB = await call("undo", {
      document: screenB.document, expectedAfter: screenB.revision, expectedBefore: openedB.revision, previous: openedB.document,
    });
    await call("save", { file, document: undoneB.document, expectedDiskRevision: savedB.diskRevision });
    const restored = await call("inspect", { file, expectedDiskRevision: keptA.diskRevision });
    assert.equal(restored.revision, openedA.revision);
    assert.notEqual(restored.diskRevision, keptA.diskRevision);
    const storage = { disk: { revision: keptA.revision, diskRevision: keptA.diskRevision, confirmOverwrite: true } };
    assert.equal(diskChange(screenA.revision, storage, keptA), "unchanged");
    assert.equal(diskChange(screenA.revision, storage, restored), "conflict");
    assert.equal(diskChange(keptA.revision, storage, restored), "reload");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("suggestions never merge two connected nets (review repro: R1 dragged to [1,4])", async () => {
  const moved = await apply(await rc(), [{ op: "move", id: "R1", grid: [1, 4] }]);
  const { pins } = moved.layout;
  // R1.p (input) lands one grid below V1.n (ground): the old rule offered this pair.
  assert.equal(Math.hypot(pins["R1.p"].at[0] - pins["V1.n"].at[0], pins["R1.p"].at[1] - pins["V1.n"].at[1]), 32);
  assert.deepEqual([pins["R1.p"].netId, pins["V1.n"].netId], ["input", "ground"]);
  assert.equal(nearestPair(moved.layout, "R1"), null);

  // A free terminal dropped onto a connected one is still suggested.
  const added = await apply(await rc(), [{ op: "add", type: "resistor", grid: [9, 1] }]);
  const suggestion = nearestPair(added.layout, "R2");
  assert.deepEqual([suggestion.a, suggestion.b, suggestion.distance], ["R2.p", "C1.p", 0]);
});

test("a nearby terminal is suggested by distance and the core validates its net", async () => {
  const opened = await call("inspect", { file: `${root}examples/control-signals.litzsim` });
  const sheet = await apply(opened, [{ op: "add", type: "constant", grid: [1, 3] }]);
  const { a, b, distance } = nearestPair(sheet.layout, "CONST2");
  assert.deepEqual([a, b, distance], ["CONST2.out", "SUM1.in1", 32]);
  const refused = await send("apply", {
    document: sheet.document, expectedRevision: sheet.revision,
    ops: [{ op: "connect", a, b }],
  });
  assert.equal(refused.ok, false);
  assert.equal(refused.error.message, "Signal net has multiple outputs: CONST2.out, CONST1.out");

  // Moving the same terminal beside an output changes the nearest candidate,
  // even though the core would also refuse that connection.
  const nearOutput = await apply(opened, [{ op: "add", type: "constant", grid: [0, 3] }]);
  assert.equal(nearestPair(nearOutput.layout, "CONST2")?.b, "CONST1.out");
});

test("the core reports a shorted voltage source before the screen keeps the connection", async () => {
  const sheet = await rc();
  const connect = (a, b) => call("apply", {
    document: sheet.document, expectedRevision: sheet.revision, ops: [{ op: "connect", a, b }],
  });
  // The screen asks with these IDs and keeps `sheet` unless the user confirms.
  assert.deepEqual((await connect("R1.p", "V1.n")).receipt.shortedSources, ["V1"]);
  assert.deepEqual((await connect("V1.p", "V1.n")).receipt.shortedSources, ["V1"]);
  assert.deepEqual((await connect("R1.p", "C1.p")).receipt.shortedSources, []);
  assert.deepEqual((await connect("C1.n", "GND.ref")).receipt.shortedSources, []);
});

/** The editor's pre-release question: the shown document and one op, never kept. */
const probe = sheet => async ops => {
  const response = await send("apply", { document: sheet.document, expectedRevision: sheet.revision, ops });
  if (!response.ok) throw response.error;
  return response;
};

test("a release joins the pending preview only for the same sheet, scope, revision and operations", async () => {
  const sheet = { revision: "r1", scope: "PFC" };
  const ops = [{ op: "dragSegment", netId: "Duty1", deltaGrid: 1 }];
  const pending = new Map();
  const gate = Promise.withResolvers();
  const key = JSON.stringify([sheet.revision, sheet.scope, ops]);
  const trialResult = previewRequest(sheet, key, pending, () => gate.promise);
  const first = trialResult.apply();
  const release = (trialResult, input = ops) => requestEdit(sheet, sheet.scope, { ops: input }, trialResult, async () => "fresh");
  const commit = release(trialResult, structuredClone(ops));
  assert.equal(commit, first);
  assert.equal(previewRequest(sheet, key, pending, assert.fail).apply(), first);
  for (const mismatch of [
    { ...trialResult, sheet: { ...sheet } },
    { ...trialResult, key: JSON.stringify(["other", sheet.scope, ops]) },
    { ...trialResult, key: JSON.stringify([sheet.revision, "other", ops]) },
  ]) {
    const separate = release(mismatch);
    assert.notEqual(separate, first);
    assert.equal(await separate, "fresh");
  }
  assert.equal(await release(trialResult, [{ ...ops[0], deltaGrid: 2 }]), "fresh");
  gate.resolve("confirmed");
  assert.equal(await commit, "confirmed");
  assert.equal(await release(trialResult), "confirmed");
  assert.equal(pending.size, 0);
});

test("route handles keep screen dimensions and reserve only their own hit area for moves", async () => {
  const { document, revision } = await call("inspect", { file: `${root}examples/pfc-stage.litzsim` });
  const { layout } = await call("apply", { document, expectedRevision: revision, in: "PfcControl",
    ops: [{ op: "moveJunction", netId: "Duty1", atGrid: [34, 33], toGrid: [38, 32] }] });
  const handles = routeHandles(layout, "Duty1");
  const segment = handleAt(handles, [832, 1040], 1);
  const junction = handleAt(handles, [1216, 1024], 1);
  for (const zoom of [0.5, 1.25, 4]) {
    assert.equal(handleAt(handles, [832 + 4 / zoom, 1040], zoom), segment);
    assert.equal(handleAt(handles, [832 + 4.1 / zoom, 1040], zoom), undefined);
    assert.equal(handleAt(handles, [1216 - 7 / zoom, 1024], zoom), junction);
    assert.equal(handleAt(handles, [1216 - 7.1 / zoom, 1024], zoom), undefined);
  }
  assert.equal(handleOp(segment, 0, 32), null);
  assert.deepEqual(handleOp(segment, 32, 64), { op: "dragSegment", netId: "Duty1", deltaGrid: 1,
    segment: { from: [832, 1024], to: [832, 1056], terminals: ["Cmp1H_inner.plus", "Duty1.out"] } });
  assert.deepEqual(handleOp(junction, -128, 32), { op: "moveJunction", netId: "Duty1", atGrid: [38, 32], toGrid: [34, 33] });
  assert.equal(startsWireDrag([10, 10], [10, 13.99]), false);
  assert.equal(startsWireDrag([10, 10], [10, 14]), true);
});

test("a selected branch or a bend requests the exact wire point, ordinary connections stay automatic", async () => {
  const buck = await call("inspect", { file: `${root}examples/buck.litzsim` });
  const sheet = await apply(buck, [{ op: "disconnect", pin: "VC.p" }]);
  const { layout } = sheet;
  const pin = wireSource(layout, { pin: "VC.p" });
  const { wire, source } = wireSelectionAt(layout, [640, 64], 1.25);
  assert.equal(wire.netId, "output");
  assert.equal(handleAt(routeHandles(layout, wire.netId), [640, 64], 1.25), undefined);
  const { from, to, terminals } = wire;
  const attachment = { segment: { from, to, terminals }, grid: [20, 2] };
  const viaGrid = [[25, 0], [20, 0]];
  const pull = connectOp({ ...source, selected: true }, pin, layout);
  const drop = connectOp(pin, wireTarget(layout, [640, 64], pin), layout, viaGrid);
  assert.deepEqual(pull.attachA, attachment);
  assert.deepEqual(drop.attachB, attachment);
  assert.deepEqual(drop.viaGrid, viaGrid);
  assert.deepEqual(connectOp(pin, source, layout), { op: "connect", a: "VC.p", b: terminals[0] });
  for (const op of [pull, drop]) {
    const preview = await checkConnection(probe(sheet), op);
    assert.equal(preview.ok, true);
    assert.deepEqual(preview.layout, (await apply(sheet, [op])).layout);
    assert.ok(preview.junctions.some(([x, y]) => x === 640 && y === 64));
  }
  const ground = wireTarget(layout, [512, 192], pin);
  assert.deepEqual(connectOp(pin, ground, layout).attachB.grid, [16, 6]);
});

test("a wire released on an existing wire joins that wire's net with the core connect", async () => {
  // R2 at [9,6] has free terminals R2.p (256,192) and R2.n (320,192).
  const sheet = await apply(await rc(), [{ op: "add", type: "resistor", grid: [9, 6] }]);
  const source = wireSource(sheet.layout, { pin: "R2.p" });
  // Mid-wire of `output` (R1.n (160,32) → C1.p (256,32)), 3 units off its centerline and far from both terminals.
  const target = wireTarget(sheet.layout, [205, 35], source);
  const wire = sheet.layout.segments[target.segment];
  assert.equal(target.pin, undefined);
  assert.deepEqual([wire.netId, wire.from, wire.to], ["output", [160, 32], [256, 32]]);
  assert.deepEqual(target.at, [192, 32]);
  const op = connectOp(source, target);
  assert.deepEqual(op, { op: "connect", a: "R2.p", b: wire.terminals[0] });
  const check = await checkConnection(probe(sheet), op);
  assert.deepEqual([check.ok, check.shortedSources], [true, []]);
  assert.equal(wireHint({ source, target, mode: "drag" }, check), "놓으면 R2.p ↔ output 배선 연결");
  const joined = await apply(sheet, [op]);
  assert.equal(joined.layout.pins["R2.p"].netId, "output");
  assert.deepEqual(joined.document.nets.output.toSorted(), ["C1.p", "R1.n", "R2.p", "VC.p"]);
  // The core routes the new branch and draws its junction on the joined net, and the pre-release
  // band shows exactly that drawing, though the branch point is not where the wire was released.
  assert.ok(joined.layout.segments.some(segment => segment.netId === "output" && segment.terminals.includes("R2.p")));
  assert.deepEqual(check.wires, joined.layout.segments.filter(wire => wire.netId === "output").map(wire => wirePath(wire, joined.layout.jumps)));
  assert.deepEqual(check.junctions, joined.layout.junctions.filter(junction => junction.netId === "output").map(junction => junction.at));
  assert.ok(check.junctions.length > 0);
  assert.ok(check.junctions.every(([x, y]) => x !== target.at[0] || y !== target.at[1]));

  // Pulled out of a wire: the `ground` wire grabbed at (300,97) starts at its grid point (288,96).
  const branch = wireSource(joined.layout, {}, [300, 97]);
  assert.deepEqual([branch.at, branch.netId, branch.terminal], [[288, 96], "ground", "V1.n"]);
  const end = wireTarget(joined.layout, [326, 186], branch);
  assert.equal(end.pin, "R2.n");
  const grounded = await apply(joined, [connectOp(branch, end)]);
  assert.equal(grounded.layout.pins["R2.n"].netId, "ground");
});

test("a wire end snaps to the nearest terminal within half a grid, ahead of the wire under it", async () => {
  const sheet = await apply(await rc(), [{ op: "add", type: "resistor", grid: [9, 6] }]);
  const free = wireSource(sheet.layout, { pin: "R2.p" });
  const aim = at => wireTarget(sheet.layout, at, free);
  assert.equal(SNAP_DISTANCE, 16);
  // R1.p sits at (96,32): 14.1 units away snaps, 17 units away does not.
  assert.equal(aim([106, 42]).pin, "R1.p");
  assert.equal(aim([108, 44]), null);
  // Between R1.p (96,32) and R1.n (160,32) the closer terminal wins; the midpoint is out of reach of both.
  assert.equal(aim([110, 32]).pin, "R1.p");
  assert.equal(aim([146, 32]).pin, "R1.n");
  assert.equal(aim([128, 32]), null);
  // On the `input` wire next to R1.p, the terminal is preferred over the wire.
  assert.equal(aim([86, 32]).pin, "R1.p");
  assert.equal(aim([48, 32]).netId, "input");
  assert.equal(aim([48, 32]).pin, undefined);
  // 10 units off the wire is out of reach at 100%, but within 5 screen pixels at 40%.
  assert.equal(aim([48, 42]), null);
  assert.equal(wireTarget(sheet.layout, [48, 42], free, 0.4).netId, "input");
  assert.equal(wireTarget(sheet.layout, [48, 46], free, 0.4), null);
  // A wire end ignores its own terminal and its own net: joining them changes nothing.
  assert.equal(aim([256, 192]), null);
  const input = wireSource(sheet.layout, { pin: "V1.p" });
  assert.equal(wireTarget(sheet.layout, [96, 32], input), null);
  assert.equal(wireTarget(sheet.layout, [48, 32], input), null);
  assert.equal(wireTarget(sheet.layout, [160, 40], input).pin, "R1.n");
});

async function crossingSheet() {
  // The core crossing fixture (layout/tests.rs): horizontal net `a` hops over vertical net `b` at (0,0).
  const opened = await call("inspect", { document: {
    version: 17,
    parts: {
      left: { type: "ground", parameters: {} }, right: { type: "ground", parameters: {} },
      top: { type: "dc", parameters: { voltage_V: 5 } }, bottom: { type: "dc", parameters: { voltage_V: 5 } },
    },
    nets: { a: ["left.ref", "right.ref"], b: ["top.n", "bottom.p"] },
    layout: { left: { x: -4, y: 1 }, right: { x: 4, y: 1 }, top: { x: 0, y: -4 }, bottom: { x: 0, y: 4 } },
    simulation: { timeStep_s: 0.001, stopTime_s: 1 },
  } });
  return apply(opened, [{ op: "add", type: "resistor", grid: [5, 5] }]);
}

test("at a crossing a wire end joins the wire drawn there, and a spot drawn by two nets joins neither", async () => {
  const sheet = await crossingSheet();
  const [jump] = sheet.layout.jumps;
  assert.deepEqual([jump.at, jump.horizontalNetId, jump.verticalNetId, jump.radius], [[0, 0], "a", "b", 8]);
  // The horizontal wire is drawn as runs and a half circle over the crossing, and nothing under it.
  const horizontal = sheet.layout.segments.find(wire => wire.netId === "a" && wire.from[1] === 0 && wire.to[1] === 0
    && Math.min(wire.from[0], wire.to[0]) < 0 && Math.max(wire.from[0], wire.to[0]) > 0);
  assert.deepEqual(wireShape(horizontal, sheet.layout.jumps).filter(piece => piece.arc), [{ arc: { center: [0, 0], radius: 8 } }]);
  assert.match(wirePath(horizontal, sheet.layout.jumps), /L-8 0A8 8 0 0 1 8 0L/);
  const source = wireSource(sheet.layout, { pin: "R1.p" });
  const joins = async (at, zoom) => {
    const target = wireTarget(sheet.layout, at, source, zoom);
    const joined = await apply(sheet, [connectOp(source, target)]);
    return Object.entries(joined.document.nets).find(([, pins]) => pins.includes("R1.p"))[0];
  };
  for (const zoom of [0.25, 1, 2, 4]) {
    // The crossing point shows the vertical `b`; the hidden part of `a` under its hop is not there.
    assert.equal(await joins([0, 0], zoom), "b", `crossing at ${zoom}`);
    // The right slope of the hop shows `a`, though `b` runs 5.3 units away.
    assert.equal(await joins([Math.sqrt(28), -6], zoom), "a", `hop slope at ${zoom}`);
  }
  // The top of the hop is drawn by both nets: refused before release, with no edit to send.
  const shared = wireTarget(sheet.layout, [0, -8], source);
  assert.deepEqual([shared.ambiguous, shared.nets], [true, ["a", "b"]]);
  assert.equal(wireHint({ source, target: shared, mode: "drag" }, null), `연결할 수 없음 · ${ambiguousText(shared)}`);
  assert.equal(connectOp(source, wireTarget(sheet.layout, [Math.sqrt(28), -6], source), sheet.layout, [[4, 3]]), null);
  // The pre-release band of the joined net keeps its hop, as the core draws it.
  const target = wireTarget(sheet.layout, [Math.sqrt(28), -6], source);
  const check = await checkConnection(probe(sheet), connectOp(source, target));
  const joined = await apply(sheet, [connectOp(source, target)]);
  assert.deepEqual(check.wires, joined.layout.segments.filter(wire => wire.netId === "a").map(wire => wirePath(wire, joined.layout.jumps)));
  assert.ok(check.wires.some(path => path.includes("A8 8 0 0 1 8 0")));
});

test("a drag starts from the drawn net at a crossing and refuses a shared start", async () => {
  const sheet = await crossingSheet();
  // The vertical wire's SVG selection stroke covers all three points and is drawn last.
  const segment = sheet.layout.segments.findIndex(wire => wire.netId === "b");
  const hit = { segment };
  const pin = sheet.layout.pins["R1.p"].at;
  const observed = [];
  const expected = [];
  for (const zoom of [0.25, 1, 2, 4]) {
    for (const [at, net] of [[[Math.sqrt(28), -6], "a"], [[0, 0], "b"]]) {
      const source = wireSource(sheet.layout, hit, at, zoom);
      const target = wireTarget(sheet.layout, pin, source, zoom);
      const joined = await apply(sheet, [connectOp(source, target)]);
      observed.push({ zoom, at, source: source.netId, joined: joined.layout.pins["R1.p"].netId });
      expected.push({ zoom, at, source: net, joined: net });
    }
    const at = [0, -8];
    const shared = wireSource(sheet.layout, hit, at, zoom);
    observed.push({ zoom, at, ambiguous: shared.ambiguous, nets: shared.nets, terminal: shared.terminal });
    expected.push({ zoom, at, ambiguous: true, nets: ["a", "b"], terminal: undefined });
  }
  assert.deepEqual(observed, expected);
});

test("crossing ambiguity spans one screen pixel at every zoom", async () => {
  const { layout } = await crossingSheet();
  const source = wireSource(layout, { pin: "R1.p" });
  const outcomes = [0.25, 1, 2, 4].map(zoom => {
    // Points on the arc 0.8 and 1.2 screen pixels from the vertical wire.
    const result = pixels => {
      const x = pixels / zoom;
      const end = wireTarget(layout, [x, -Math.sqrt(64 - x * x)], source, zoom);
      return end.ambiguous ? end.nets : end.netId;
    };
    return { zoom, inside: result(0.8), outside: result(1.2) };
  });
  assert.deepEqual(outcomes, [0.25, 1, 2, 4].map(zoom => ({ zoom, inside: ["a", "b"], outside: "a" })));
});

test("Delete after clicking the crossing hop cuts only the visible horizontal wire", async () => {
  const sheet = await crossingSheet();
  const { wire } = wireSelectionAt(sheet.layout, [Math.sqrt(28), -6], 2);
  const next = await apply(sheet, deleteSelection({ parts: [], wires: [wire] }));
  assert.deepEqual(next.document.nets, { b: ["top.n", "bottom.p"] });
});

test("a drag refused at the top of the crossing hop leaves no wire to delete", async () => {
  const sheet = await crossingSheet();
  const { source, wire } = wireSelectionAt(sheet.layout, [0, -8], 2);
  assert.equal(source.ambiguous, true);
  assert.equal(wire, undefined);
});

test("a T-junction tie refuses branch selection but still connects its net", async () => {
  const sheet = await apply(await rc(), [{ op: "add", type: "resistor", grid: [9, 6] }]);
  const at = [128, 96];
  const { source, wire } = wireSelectionAt(sheet.layout, at, 2);
  assert.equal(wire, undefined);
  assert.equal(source.netId, "ground");
  for (const [x, from, to] of [[124, [0, 96], at], [132, at, [256, 96]]]) {
    const { wire: branch } = wireSelectionAt(sheet.layout, [x, 96], 2);
    assert.deepEqual([branch.from, branch.to], [from, to]);
  }
  const pin = wireSource(sheet.layout, { pin: "R2.p" });
  const target = wireTarget(sheet.layout, at, pin, 2);
  assert.equal(target.netId, "ground");
  assert.equal(connectOp(pin, target, sheet.layout, [[9, 4]]), null);
  for (const op of [connectOp(source, pin), connectOp(pin, target)]) {
    const joined = await apply(sheet, [op]);
    assert.equal(joined.layout.pins["R2.p"].netId, "ground");
  }
});

test("a marquee at a crossing deletes only branches whose drawn shapes touch it", async () => {
  const sheet = await crossingSheet();
  const cases = [
    [[7, 8], [-2, -1], ["b"], ["a"]],
    [[7, 8], [2, -1], [], ["a", "b"]],
    [[6, -5.5], [5, -6.5], ["a"], ["b"]],
    [[4, -3], [3, -4], [], ["a", "b"]],
  ];
  const observed = [];
  for (const [start, end] of cases) {
    const selected = selectInBox(sheet.layout, selectionBox(start, end));
    const ops = deleteSelection(selected);
    const next = ops.length ? await apply(sheet, ops) : sheet;
    observed.push([selected.wires.map(wire => wire.netId), Object.keys(next.document.nets).sort()]);
  }
  assert.deepEqual(observed, cases.map(([, , selected, remaining]) => [selected, remaining]));
});

test("a refused connection is shown with the core's reason before release and refused again on release", async () => {
  const opened = await call("inspect", { file: `${root}examples/control-signals.litzsim` });
  // R1 at [14,4] has electrical terminals R1.p (416,128) and R1.n (480,128).
  const sheet = await apply(opened, [{ op: "add", type: "resistor", grid: [14, 4] }]);
  const source = wireSource(sheet.layout, { pin: "R1.p" });
  // The `difference1` signal wire leaves SUM1.out (128,128) and turns up at (224,128) into SUM2.in2.
  const target = wireTarget(sheet.layout, [176, 130], source);
  assert.deepEqual([target.netId, target.terminal], ["difference1", "SUM2.in2"]);
  const op = connectOp(source, target);
  const check = await checkConnection(probe(sheet), op);
  assert.equal(check.ok, false);
  assert.match(check.message, /R1\.p.*SUM2\.in2.*전기 단자.*신호 단자/);
  assert.equal(wireHint({ source, target, mode: "drag" }, check), `연결할 수 없음 · ${check.message}`);
  // Releasing sends the same edit; the core refuses it with the same diagnostic and the sheet is kept.
  const released = await send("apply", { document: sheet.document, expectedRevision: sheet.revision, ops: [op] });
  assert.equal(released.ok, false);
  assert.equal(failureText(released.error), check.message);

  // A signal output onto another driven signal wire: the core's other rule, read the same way.
  const constant = wireSource(sheet.layout, { pin: "CONST1.out" });
  const driven = wireTarget(sheet.layout, [176, 128], constant);
  const twoOutputs = await checkConnection(probe(sheet), connectOp(constant, driven));
  assert.match(twoOutputs.message, /CONST1\.out.*SUM1\.out.*출력은 하나만 남기세요/);

  // An accepted connection that shorts a voltage source says so before release.
  const circuit = await apply(await rc(), []);
  const positive = wireSource(circuit.layout, { pin: "V1.p" });
  const ground = wireTarget(circuit.layout, [192, 97], positive);
  const shorted = await checkConnection(probe(circuit), connectOp(positive, ground));
  assert.deepEqual([shorted.ok, shorted.shortedSources], [true, ["V1"]]);
  assert.equal(wireHint({ source: positive, target: ground, mode: "click" }, shorted), "누르면 V1.p ↔ ground 배선 연결 · V1 단락 확인");
});

test("the name field sends one rename, follows the new ID and shows why the core refused a name", async () => {
  const sheet = await apply(await rc(), []);
  assert.deepEqual(renameOps("VC", " VC "), []);
  const ops = renameOps("VC", " Vout ");
  assert.deepEqual(ops, [{ op: "rename", id: "VC", newId: "Vout" }]);
  const renamed = await call("apply", { document: sheet.document, expectedRevision: sheet.revision, ops });
  assert.deepEqual(renamed.receipt.renamed, { VC: "Vout" });
  assert.deepEqual(renamed.receipt.created, []);
  assert.ok(renamed.layout.labels.some(label => label.partId === "Vout" && label.text === "Vout"));
  assert.deepEqual(renamedIds(["VC", "R1"], renamed.receipt.renamed), ["Vout", "R1"]);
  assert.deepEqual(renamedIds(["Vout"], undoRenamed(renamed.receipt)), ["VC"]);
  const constructorNamed = await call("apply", {
    document: sheet.document, expectedRevision: sheet.revision, ops: renameOps("VC", "constructor"),
  });
  assert.deepEqual(renamedIds(["VC"], constructorNamed.receipt.renamed), ["constructor"]);
  assert.deepEqual(renamedIds(["constructor"], {}), ["constructor"]);
  assert.deepEqual(renamedIds(["constructor"], undoRenamed(constructorNamed.receipt)), ["VC"]);
  const undone = await call("undo", {
    document: renamed.document, expectedAfter: renamed.layout.revision, expectedBefore: sheet.revision, previous: sheet.document,
  });
  assert.deepEqual(undone.document, sheet.document);

  for (const [text, reason] of [
    ["r1", "R1이(가) 이미 쓰는 이름입니다. 대소문자만 다른 이름도 쓸 수 없습니다."],
    ["  ", "이름을 입력하세요."],
    ["V out", "영문자로 시작하고 영문자·숫자·밑줄(_)만 쓸 수 있습니다."],
    ["V".repeat(33), "32자 이하로 입력하세요."],
  ]) {
    const refused = await send("apply", { document: sheet.document, expectedRevision: sheet.revision, ops: renameOps("VC", text) });
    assert.equal(refused.ok, false);
    assert.equal(refused.error.targetId, "VC");
    assert.equal(renameProblem(refused.error), reason);
  }
});

test("a run of a circuit at a drive root starts in that root, not a drive-relative path", () => {
  const drive = path.parse(process.cwd()).root;
  const payload = { document: {}, expectedRevision: "r" };
  assert.deepEqual(startRequest({ ...payload, file: path.join(drive, "rc.litzsim") }), { ...payload, file: path.join(drive, "rc.litzsim"), directory: drive });
  const folder = path.join(drive, "work", "circuits");
  assert.equal(startRequest({ ...payload, file: path.join(folder, "rc.litzsim") }).directory, folder);
  assert.deepEqual(startRequest({ ...payload, directory: "." }), { ...payload, directory: "." });
});

test("the waveform screen and plot SVG share tick, SI and palette vectors", () => {
  const cases = JSON.parse(readFileSync(new URL("../tests/fixtures/plot.json", import.meta.url), "utf8"));
  assert.deepEqual(TRACE_COLORS, cases.colors);
  for (const [span, count, expected] of cases.niceStep) assert.equal(niceStep(span, count), expected);
  for (const [low, high, step, expected] of cases.ticks) assert.deepEqual(ticks(low, high, step), expected);
  for (const [values, step, unit, expected] of cases.tickLabels) assert.deepEqual(tickLabels(values, step, unit), expected);
  for (const [value, unit, digits, expected] of cases.formatSI) assert.equal(formatSI(value, { unit, digits }), expected);
});

test("waveform grids use 1-2-5 steps, and a custom step that would flood the plot is refused", () => {
  assert.equal(niceStep(1e-3, 10), 1e-4);
  assert.equal(niceStep(4e-6, 1), 5e-6);
  assert.equal(niceStep(7, 4), 2);
  assert.equal(niceStep(0.9, 2), 0.5);
  assert.deepEqual(ticks(0, 1e-3, 2.5e-4), [0, 2.5e-4, 5e-4, 7.5e-4, 1e-3]);
  assert.deepEqual(ticks(-0.3, 0.3, 0.2), [-0.2, 0, 0.2]);
  assert.equal(ticks(0, 1, 1e-6), null);
  assert.equal(formatValue(2e-4, "s"), "200 µs");
  assert.equal(formatValue(0, "V"), "0 V");
  assert.equal(formatValue(-1.25e-3), "-1.25m");
  const ripple = ticks(5, 5.003, 0.0005);
  assert.deepEqual(tickLabels(ripple, 0.0005), ["5", "5.0005", "5.001", "5.0015", "5.002", "5.0025", "5.003"]);
  const tight = ticks(5, 5 + 4e-12, 1e-12);
  assert.equal(new Set(tickLabels(tight, 1e-12)).size, 5);
});

test("auto ranges pad the full-run extremes; Shift+wheel scales about the pointer value", () => {
  assert.deepEqual(autoRange([[0, 10], [null, null], [-10, 5]]), [-11, 11]);
  assert.deepEqual(autoRange([[5, 5]]), [4.5, 5.5]);
  assert.deepEqual(autoRange([]), [-1, 1]);
  assert.deepEqual(zoomAxis([0, 10], 0.5, 0.2), [1, 6]);
});

test("X zoom and pan keep the cached Y range through waveform replies", () => {
  let cache = new WeakMap();
  const automatic = { auto: true };
  const settings = { left: automatic, right: automatic };
  const voltage = addPlotSignal([], "voltage", "V");
  const graph = { id: 1, signals: voltage, settings };
  const full = [0, 10];
  const extremes = new Map([["voltage", [5, 5.003]], ["reference", [4, 4]]]);
  const original = plotRanges(cache, graph, extremes).left;
  assert.deepEqual(original, [4.99985, 5.00315]);
  const zoomed = zoomRange(full, 0.25, 5, full, 0.01);
  const panned = panRange(zoomed, 1, full);
  for (const timeRange of [zoomed, panned]) {
    assert.notDeepEqual(timeRange, full);
    const visibleReply = { timeRange, channels: [{ name: "voltage", minimum: 5.001, maximum: 5.002 }] };
    assert.strictEqual(plotRanges(cache, { ...graph, visibleReply }, extremes).left, original);
  }

  const added = addPlotSignal(voltage, "reference", "V");
  assert.deepEqual(plotRanges(cache, { ...graph, signals: added }, extremes).left, autoRange([[4, 5.003]]));
  const removed = added.filter(signal => signal.name !== "reference");
  assert.deepEqual(plotRanges(cache, { ...graph, signals: removed }, extremes).left, original);
  assert.notStrictEqual(plotRanges(cache, { ...graph, signals: removed }, extremes).left, original);

  const manual = { ...graph, settings: { ...settings, left: { auto: false, min: 5.001, max: 5.002 } } };
  assert.deepEqual(plotRanges(cache, manual, extremes).left, [5.001, 5.002]);
  const other = { id: 2, signals: added, settings };
  const otherRange = plotRanges(cache, other, extremes).left;
  resetPlotRanges(cache, [graph, other]);
  const afterFullView = plotRanges(cache, graph, extremes).left;
  assert.deepEqual(afterFullView, original);
  assert.notStrictEqual(afterFullView, original);
  assert.notStrictEqual(plotRanges(cache, other, extremes).left, otherRange);
  cache = new WeakMap();
  assert.deepEqual(plotRanges(cache, graph, new Map([["voltage", [6, 6]]])).left, [5.4, 6.6]);
});

test("mixed units default left and manual moves preserve the selected axis", () => {
  const reference = addPlotSignal([], "I_REF_out", "1");
  const signals = addPlotSignal(reference, "L1_A", "A");
  assert.deepEqual(signals.map(signal => signal.axis), ["left", "left"]);
  assert.equal(axisUnits(reference), "");
  assert.equal(axisUnits([...signals, { unit: "" }, { unit: "rad" }]), "A, rad");

  const moved = [signals[0], toggleSignalAxis(signals[1])];
  assert.deepEqual(moved.map(signal => signal.axis), ["left", "right"]);
  assert.deepEqual(toggleSignalAxis(moved[1]), signals[1]);
  assert.equal(addPlotSignal(moved, "L1_A", "A"), moved);
  const added = addPlotSignal(moved, "VM1_V", "V");
  assert.deepEqual(added.map(signal => signal.axis), ["left", "right", "left"]);
});

test("trace colors stay assigned as signals are added, removed and reordered by a new run", () => {
  const signals = TRACE_COLORS.reduce((placed, _, index) => addPlotSignal(placed, `signal ${index}`, "V"), []);
  assert.deepEqual(signals.map(signal => signal.color), TRACE_COLORS);
  const overflow = addPlotSignal(signals, "overflow", "V");
  assert.deepEqual(overflow.slice(0, signals.length), signals);
  assert.equal(overflow.at(-1).color, TRACE_COLORS[0]);

  const remaining = signals.slice(1);
  const replaced = addPlotSignal(remaining, "new signal", "A");
  assert.deepEqual(replaced.slice(0, remaining.length), remaining);
  assert.equal(replaced.at(-1).color, signals[0].color);
  const [newRun] = keepSignals([{ signals: replaced }], [...remaining].reverse());
  assert.deepEqual(newRun.signals, remaining);
});

test("click jitter cannot pan or move a cursor, but an active drag tracks every pixel", () => {
  for (const drag of [{ x: 20 }, { x: 20, cursor: 0 }]) {
    assert.equal(plotDragDelta(drag, 21), null);
    assert.equal(plotDragDelta(drag, 17), null);
    assert.equal(plotDragDelta(drag, 16), -4);
    assert.equal(plotDragDelta(drag, 19), -1);
    assert.equal(plotDragDelta(drag, 20), 0);
  }
});

test("a shared time axis is shown on the last graph, including a single graph", () => {
  assert.equal(showsTimeAxis(0, 1, false), true);
  assert.deepEqual([0, 1, 2].map(index => showsTimeAxis(index, 3, false)), [false, false, true]);
  assert.deepEqual([0, 1, 2].map(index => showsTimeAxis(index, 3, true)), [true, true, true]);
});

test("applying settings to all graphs copies grids and automatic choices, and typed ranges only to the same signals", () => {
  const axis = (auto, min = null, max = null, step = null) => ({ auto, min, max, step });
  const manual = { major: true, minor: false, left: axis(false, 0, 12, 2), right: axis(false, -1, 1, 0.5) };
  const graphs = [
    { id: 1, signals: [{ name: "VC_V", unit: "V", axis: "left" }], settings: manual },
    { id: 2, signals: [{ name: "VC_V", unit: "V", axis: "left" }, { name: "AM1_A", unit: "A", axis: "right" }], settings: manual },
    { id: 3, signals: [{ name: "VM1_V", unit: "V", axis: "left" }], settings: manual },
  ];
  const chosen = { major: false, minor: true, left: axis(false, 3.5, 5.5), right: axis(true) };
  const applied = applyToAll(graphs, 2, chosen);
  assert.deepEqual(applied[1].settings, chosen);
  for (const graph of applied) assert.deepEqual([graph.settings.major, graph.settings.minor], [false, true]);
  // VC_V gets the typed range; the gate signal keeps its own range but takes the automatic step.
  assert.deepEqual(applied[0].settings.left, chosen.left);
  assert.deepEqual(applied[2].settings.left, axis(false, 0, 12, null));
  // An automatic right axis turns every right axis automatic.
  assert.deepEqual(applied.map(graph => graph.settings.right.auto), [true, true, true]);
});

test("time zoom keeps the pointer time and stays inside the run; panning stops at its ends", () => {
  const full = [0, 1e-3];
  const zoomed = zoomRange(full, 0.5, 2.5e-4, full, 1e-6);
  assert.ok(Math.abs(zoomed[0] - 1.25e-4) < 1e-15 && Math.abs(zoomed[1] - 6.25e-4) < 1e-15);
  assert.deepEqual(zoomRange(zoomed, 10, 5e-4, full, 1e-6), full);
  const narrowest = zoomRange(full, 1e-9, 5e-4, full, 4e-7);
  assert.ok(Math.abs(narrowest[1] - narrowest[0] - 4e-7) < 1e-15);
  assert.deepEqual(panRange([2e-4, 4e-4], -1, full), [0, 2e-4]);
  assert.deepEqual(panRange([2e-4, 4e-4], 1, full), [8e-4, 1e-3]);
});

test("sweep bounds keep document seconds and parse typed milliseconds without a binary round trip", () => {
  for (const [ms, seconds] of [["1.05", 0.00105], ["2.1", 0.0021], ["4.2", 0.0042], ["8.4", 0.0084], ["16.8", 0.0168]]) {
    const simulation = { outputStart_s: seconds, stopTime_s: 0.02 };
    assert.deepEqual(sweepInterval({}, simulation), { from: ms, to: "20", from_s: seconds, to_s: 0.02 });
    assert.equal(sweepInterval({ from: ms }, simulation).from_s, seconds);
    assert.equal(sweepInterval({}, { stopTime_s: seconds }).to_s, seconds);
    assert.equal(sweepInterval({ to: ms }, simulation).to_s, seconds);
  }
  const simulation = { stopTime_s: 0.0042 };
  assert.equal(sweepInterval({ to: " 42E-1 " }, simulation).to_s, 0.0042);
  for (const from of ["", " ", "1e", "1.0e2e3", "4.2m", "1k"]) assert.ok(Number.isNaN(sweepInterval({ from }, simulation).from_s));
});

test("the time axis takes typed times with property-panel prefixes and refuses a range it cannot show", () => {
  const full = [0, 1e-3];
  // Untouched fields arrive as the live numbers and pass unchanged; typed ones are parsed.
  assert.deepEqual(readTimeAxis({ from: 2e-4, to: 4e-4, step: null }, full), { range: [2e-4, 4e-4], step: null });
  assert.deepEqual(readTimeAxis({ from: "0.5m", to: 1e-3, step: "50u" }, full), { range: [5e-4, 1e-3], step: 50e-6 });
  assert.deepEqual(readTimeAxis({ from: 0, to: 1e-3, step: " " }, full).step, null);
  // A formatted end a hair past the run is the run's end, not "out of range".
  assert.deepEqual(readTimeAxis({ from: 0, to: "1.0000000001m", step: null }, full).range, full);

  const refused = (fields, expected) => assert.deepEqual(Object.keys(readTimeAxis(fields, full).problems ?? {}), expected);
  refused({ from: "0.6m", to: "0.2m", step: null }, ["to"]);
  refused({ from: "0.5m", to: "0.5m", step: null }, ["to"]);
  refused({ from: "-1u", to: "1m", step: null }, ["from"]);
  refused({ from: 0, to: "2m", step: null }, ["to"]);
  refused({ from: "1 ms", to: "abc", step: "0" }, ["from", "to", "step"]);
  refused({ from: 0, to: 1e-3, step: "-1u" }, ["step"]);
  // A step that would draw more than 400 grid lines over the typed range.
  refused({ from: 0, to: 1e-3, step: "1n" }, ["step"]);
  assert.match(timeAxisProblem(readTimeAxis({ from: 0, to: "2m", step: null }, full).problems), /^끝: 실행 구간 0 s – 1 ms/);
});

test("signal search matches names and units and excludes only channels on this graph (#371)", () => {
  const channels = [{ name: "VOUT", unit: "V" }, { name: "I_IN", unit: "mA" }, { name: "VREF", unit: "V" }];
  const signals = [renamePlotSignal(addPlotSignal([], "VOUT", "V")[0], "Output")];
  assert.deepEqual(searchPlotChannels(channels, signals, " vRe "), [channels[2]]);
  assert.deepEqual(searchPlotChannels(channels, signals, "MA"), [channels[1]]);
  assert.deepEqual(searchPlotChannels(channels, signals, " "), channels.slice(1));
  assert.deepEqual(searchPlotChannels(channels, signals, "output"), []);
  assert.deepEqual(searchPlotChannels(channels, [], "out"), [channels[0]]);
});

test("signal list counts and changes only matching channels on this graph (#716)", () => {
  const channels = [{ name: "Cdc_V", unit: "V" }, { name: "Q3H_A", unit: "A" }, { name: "Q3L_A", unit: "A" }];
  const [voltage, high] = setPlotChannels([], channels.slice(0, 2), true);
  const otherRun = { ...high, name: "Q3L_A", runRef: "previous" };
  const signals = changePlotSignals([voltage, renamePlotSignal(high, "상단"), otherRun],
    new Set(["Q3H_A"]), signal => [toggleSignalAxis(signal)]);
  const moved = signals[1];
  assert.deepEqual(moved, { ...high, label: "상단", axis: "right" });
  const { matches, selected } = plotChannelSelection(channels, signals, "q3");
  assert.deepEqual(matches, channels.slice(1));
  assert.equal(selected.size, 1);
  assert.equal(selected.get("Q3H_A"), moved);
  const checked = setPlotChannels(signals, matches, true);
  assert.deepEqual(checked.slice(0, 3), signals);
  assert.equal(checked.length, 4);
  assert.equal(checked[3].axis, "left");
  assert.equal(plotChannelSelection(channels, checked, "Q3").selected.size, 2);
  assert.equal(plotChannelSelection(channels, checked, "").selected.size, 3);
  const cleared = setPlotChannels(checked, matches, false);
  assert.deepEqual(cleared, [voltage, otherRun]);
  assert.equal(plotChannelSelection(channels, cleared, "Q3").selected.size, 0);
});

test("signal list sorts paths, then units and natural names without changing file order (#748)", () => {
  const channels = Object.freeze([
    { name: "X10/Q1", unit: "V" }, { name: "X2/Q10", unit: "A" },
    { name: "X2/CTRL1/Q1", unit: "V" }, { name: "X2/Angle", unit: "rad" },
    { name: "Bat", unit: "A" }, { name: "X2/q2", unit: "A" },
    { name: "X2/Z", unit: "V" }, { name: "Link", unit: "V" },
    { name: "X2/Q1", unit: "A" }, { name: "X2/Gain", unit: "1" },
  ]);
  const { groups, matches, grouped } = plotChannelSelection(channels, [], "");
  assert.equal(grouped, true);
  assert.deepEqual(groups.map(group => group.path), ["", "X2", "X2/CTRL1", "X10"]);
  assert.deepEqual(matches.map(item => item.name), [
    "Link", "Bat", "X2/Z", "X2/Q1", "X2/q2", "X2/Q10", "X2/Angle", "X2/Gain", "X2/CTRL1/Q1", "X10/Q1",
  ]);
  const flat = plotChannelSelection([channels[4], channels[7]], [], "");
  assert.equal(flat.grouped, false);
  assert.deepEqual(flat.matches, [channels[7], channels[4]]);
});

test("folded signals stay on the graph but out of bulk selection until a search reveals them (#748)", () => {
  const channels = [{ name: "X1/Q1", unit: "A" }, { name: "Link", unit: "V" }, { name: "X2/Q1", unit: "A" }];
  const signals = setPlotChannels([], channels.slice(0, 2), true);
  const folded = new Set(["X1"]);
  const pick = query => plotChannelSelection(channels, signals, query, folded);
  const { matches, selected } = pick(" ");
  assert.deepEqual(matches, channels.slice(1));
  assert.deepEqual([...selected.keys()], ["Link"]);
  assert.deepEqual(setPlotChannels(signals, matches, false), [signals[0]]);
  assert.deepEqual(setPlotChannels([], matches, true).map(item => item.name), ["Link", "X2/Q1"]);
  assert.deepEqual(pick("x1/ㅂ").matches, [channels[0]]);
  assert.deepEqual(pick("A").matches, [channels[0], channels[2]]);
  assert.equal(pick("Link").grouped, true);
  assert.deepEqual(pick("").matches, matches);
  const closed = plotChannelSelection(channels, signals, "", new Set(["", "X1", "X2"]));
  assert.equal(closed.groups.length, 3);
  assert.deepEqual(closed.matches, []);
  assert.equal(closed.selected.size, 0);
});

test("two-set keys cover jamo, syllables and mixed input (#683)", () => {
  assert.equal(hangulToKeys("ㅑㅁㅊ"), "iac");
  assert.equal(hangulToKeys("패"), "vo");
  assert.equal(hangulToKeys("ㅘㄳㅃ"), "hkrtq");
  assert.equal(hangulToKeys("과값"), "rhkrkqt");
  assert.equal(hangulToKeys("Iㅁㅊ_2패"), "Iac_2vo");
  assert.equal(hangulToKeys(""), "");
});

test("signal search matches both Hangul and its two-set keys (#683)", () => {
  const channels = [{ name: "Iac_A" }, { name: "패널", unit: "mA" }, { name: "Vout" }];
  assert.deepEqual(searchPlotChannels(channels, [], "ㅑㅁㅊ"), [channels[0]]);
  assert.deepEqual(searchPlotChannels(channels, [], "패"), channels.slice(1));
  assert.deepEqual(searchPlotChannels(channels, [], "ㅡㅁ"), [channels[1]]);
  assert.deepEqual(searchPlotChannels(channels, [channels[0]], "ㅑㅁㅊ"), []);
});

test("signal aliases belong to each graph and survive session restore and a new run (#370)", async () => {
  const original = addPlotSignal([], "VC_V", "V")[0];
  const first = renamePlotSignal(original, "  출력 전압  ");
  const second = renamePlotSignal(toggleSignalAxis(original), "커패시터");
  const storage = memoryStorage();
  await waveViewSession(stateCall(storage)).save({ graphs: [{ signals: [first] }, { signals: [second] }] });
  const { view: restored } = await waveViewSession(stateCall(storage)).restore();
  const kept = keepSignals(restored.graphs, [{ name: "VC_V", unit: "V" }]);
  assert.deepEqual(kept.map(graph => graph.signals[0]), [first, second]);
  assert.deepEqual(kept.map(graph => plotSignalLabel(graph.signals[0])), ["출력 전압", "커패시터"]);
  assert.deepEqual(renamePlotSignal(first, "  "), original);
  assert.deepEqual(renamePlotSignal(first, "VC_V"), original);
  assert.deepEqual(waveViewSettings({ graphs: [{ signals: [{ ...original, label: 123 }] }] }).graphs[0].signals, [original]);
});

test("a new run keeps graphs, settings and the zoomed time range; only signals it did not record leave", () => {
  const settings = { major: true, minor: true, left: { auto: false, min: 3.5, max: 5.5, step: 0.5 }, right: { auto: true, min: null, max: null, step: null } };
  const graphs = [
    { id: 1, signals: [{ name: "VC_V", unit: "V", axis: "left" }], settings },
    { id: 2, signals: [{ name: "VC_V", unit: "V", axis: "left" }, { name: "AM1_A", unit: "A", axis: "right" }], settings },
    { id: 3, signals: [], settings },
  ];
  const kept = keepSignals(graphs, [{ name: "L1_A", unit: "A" }, { name: "VC_V", unit: "V" }]);
  assert.deepEqual(kept.map(graph => graph.id), [1, 2, 3]);
  assert.equal(kept[0], graphs[0], "a graph whose signals all remain is untouched");
  assert.deepEqual(kept[1].signals, [{ name: "VC_V", unit: "V", axis: "left" }]);
  assert.equal(kept[1].settings, settings);
  assert.equal(kept[2], graphs[2]);

  // A zoomed view stays; a whole-run view follows the new run; a view past its end is clipped or reset.
  assert.deepEqual(keepView([2e-4, 4e-4], [0, 1e-3], [0, 2e-3]), [2e-4, 4e-4]);
  assert.deepEqual(keepView([0, 1e-3], [0, 1e-3], [0, 2e-3]), [0, 2e-3]);
  assert.deepEqual(keepView([0, 1e-3 * (1 - 1e-12)], [0, 1e-3], [0, 5e-4]), [0, 5e-4]);
  assert.deepEqual(keepView([8e-4, 1e-3 - 1e-5], [0, 1e-3], [0, 9e-4]), [8e-4, 9e-4]);
  assert.deepEqual(keepView([6e-4, 8e-4], [0, 1e-3], [0, 5e-4]), [0, 5e-4]);
});

test("the waveform window opens the newest completed run of the circuit folder and reads it by file", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-wave-screen-"));
  try {
    const file = path.join(folder, "buck.litzsim");
    copyFileSync(`${root}tests/fixtures/solver/buck.litzsim`, file);
    const opened = await call("inspect", { file });
    assert.deepEqual((await call("runs", { file })).runs, []);
    const recording = { op: "setRecording", id: "L1", quantity: "current" };
    const sheet = await apply(opened, [{ ...recording, enabled: true }]);
    const disabled = await apply(sheet, [{ ...recording, enabled: false }]);
    assert.equal(disabled.document.parts.L1.record, undefined);
    assert.equal(disabled.revision, opened.revision);
    const started = await call("start", {
      file, document: sheet.document, expectedRevision: sheet.revision,
    });
    let status = started;
    while (["running", "stopping"].includes(status.state)) {
      await new Promise(resolve => setTimeout(resolve, 50));
      status = await call("status", startRequest({ file, runId: started.runId }));
    }
    assert.equal(status.state, "completed");

    const { runs } = await call("runs", { file });
    assert.equal(defaultRun(runs, null), started.runId);
    assert.equal(defaultRun([{ runId: "new", state: "failed" }, ...runs], "missing"), started.runId);
    const [run] = runs;
    assert.equal(run.revision, sheet.revision);
    assert.equal(run.circuit, "buck.litzsim");
    assert.equal(run.pinned, false);
    assert.deepEqual(run.channels.map(channel => channel.name), ["L1_A", "VC_V", "PWM_out"]);
    assert.equal(run.timeRange[0], 0);

    // Requests name the circuit file, so a core that did not start the run (after reopening Litzio) finds it.
    const request = { file, runId: run.runId, channels: ["L1_A", "VC_V"] };
    const wave = await call("wave", startRequest({ ...request, from_s: run.timeRange[0], to_s: run.timeRange[1], pixels: 400 }));
    const [current, voltage] = wave.channels;
    const fullExtrema = await call("wave", startRequest({ ...request, from_s: run.timeRange[0], to_s: run.timeRange[1], pixels: 1 }));
    assert.deepEqual(fullExtrema.channels.map(({ minimum, maximum }) => [minimum, maximum]),
      [[current.minimum, current.maximum], [voltage.minimum, voltage.maximum]]);
    const peak = current.points.find(point => point.value === current.maximum);
    assert.ok(peak, "the maximum is one of the drawn points");
    const measured = await call("measure", startRequest({ ...request, from_s: run.timeRange[0], to_s: run.timeRange[1] }));
    assert.equal(measured.channels[0].maximum, current.maximum);
    assert.equal(measured.channels[1].minimum, voltage.minimum);
    // The run ends on a PWM edge: the stop time has a left and a right row, and an interval ends on the left one.
    assert.equal(measured.channels[1].to.row, run.rows - 2);
    assert.ok(measured.channels[1].average > voltage.minimum && measured.channels[1].average < voltage.maximum);
    // The table shows A (from) and B (to) as sent and the core's differences.
    const swapped = await call("measure", startRequest({ ...request, from_s: run.timeRange[1], to_s: run.timeRange[0] }));
    assert.equal(swapped.deltaTime_s, -measured.deltaTime_s);
    assert.equal(swapped.frequency_Hz, 1 / (run.timeRange[1] - run.timeRange[0]));
    assert.equal(swapped.channels[1].delta, swapped.channels[1].to.value - swapped.channels[1].from.value);
    assert.equal(swapped.channels[1].average, measured.channels[1].average);

    // The run history pins, unpins and deletes the shown run by circuit file and run ID.
    const target = { file, runId: run.runId };
    assert.equal((await call("pin", startRequest(target))).pinned, true);
    assert.equal((await call("runs", { file })).runs[0].pinned, true);
    assert.equal((await call("unpin", startRequest(target))).pinned, false);
    assert.equal((await call("delete", startRequest(target))).runId, run.runId);
    assert.deepEqual((await call("runs", { file })).runs, []);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("periodic event failures name the block and clock field and distinguish AC sweep settings", async () => {
  const error = {
    code: "invalidCircuit", reason: "periodicEventLimitExceeded", targetId: "X1/Grid",
    path: "/parts/X1~1Grid/parameters/frequency_Hz", message: "English detail",
    actual: { frequency_Hz: 1.5000000000000002e30, stopTime_s: 1, events: 1.5000000000000002e30, acSweep: false },
  };
  const refused = await coreCall(async () => ({ ok: false, error }))("start").catch(e => e);
  assert.equal(failureText(refused),
    "X1/Grid의 주파수 1.5e30 Hz와 종료 시각 1 s에서 예상 사건 수(1.5e30회)가 10억 회를 넘습니다. 주파수를 낮추세요. 종료 시각을 직접 설정했다면 그 값을 줄여도 됩니다.");
  assert.match(runFailureText({ ...error, targetId: "PWM", path: "/parts/PWM/parameters/minFrequency_Hz" }),
    /^PWM의 최저 주파수 /);
  for (const [key, label] of [["soc", "샘플링 주파수"], ["sampleClock", "계산 시계 주파수"]]) {
    const clock = { ...error, targetId: "X1/S", path: `/parts/X1~1S/parameters/${key}/frequency_Hz` };
    assert.ok(runFailureText(clock).startsWith(`X1/S의 ${label} `));
  }
  const sweep = acMessage({ ...error, actual: { ...error.actual, acSweep: true } });
  assert.match(sweep, /스윕 시작 주파수를 높이세요/);
  assert.doesNotMatch(sweep, /종료 시각을 줄이세요/);
});

test("circuit errors use terminal IDs and signal order, including through coreCall", async () => {
  const check = async (reason, relatedIds, expected, more = {}) => {
    const error = { reason, relatedIds, targetId: "X1", message: "Core text", ...more };
    const refused = await coreCall(async () => ({ ok: false, error }))("apply").catch(e => e);
    assert.equal(failureText(refused), expected);
    assert.equal(runFailureText(error, null), expected);
    assert.equal(expressionProblem(refused), expected);
  };
  await check("multipleSignalOutputs", ["K.out", "PWM.out"],
    "K.out, PWM.out 두 출력이 같은 신호선에 연결되어 있습니다. 출력은 하나만 남기세요.");
  await check("mixedTerminalDomains", ["PI.out", "V1.p"],
    "PI.out, V1.p 중 하나는 전기 단자이고 다른 하나는 신호 단자입니다. 같은 종류의 단자끼리 연결하세요.");
  await check("injectionRequiresSignal", ["V1.p", "INJ.in"],
    "V1.p, INJ.in 사이에 전기선이 연결되어 있습니다. AC 주입에는 신호선을 연결하세요.");
  await check("invalidGateDriver", ["Q1.g", "K.out", "ZOH_V"],
    "Q1.g 게이트는 K.out의 신호를 받을 수 없습니다. PWM 또는 비교기 출력을 연결하세요.");
  await check("invalidGateInverterInput", ["Q1.g", "K.out"],
    "Q1.g 게이트는 K.out에서 N2 → N1 블록을 거쳐 온 신호를 받을 수 없습니다. NOT에는 PWM·비교기 출력 또는 디지털 PWM의 게이트 출력을 연결하세요.",
    { chain: ["N2", "N1"] });
  await check("invalidGateLogicInput", ["X/Q1.g", "X/PI.out"],
    "X/Q1.g 게이트는 X/PI.out에서 X/B → X/A 블록을 거쳐 온 신호를 받을 수 없습니다. 논리 블록에는 PWM·비교기 출력, 디지털 PWM·위상천이 PWM의 게이트 출력 또는 상수를 연결하세요.",
    { chain: ["X/B", "X/A"] });
  await check("idealVoltageLoop", ["V1"],
    "V1의 양쪽 단자가 같은 마디에 연결되어 있습니다. 연결을 확인하거나 직렬 저항을 넣으세요.");
  await check("idealVoltageLoop", ["V2", "V1"],
    "V2, V1 소자가 저항 없이 한 고리로 이어져 있습니다. 연결을 확인하거나 고리에 직렬 저항을 넣으세요.");
  await check("invalidResistance", ["R1.r"],
    "R1.r의 저항값(0 Ω)을 사용할 수 없습니다. 0보다 큰 유한한 저항값을 입력하세요.", { actual: 0 });
  await check("invalidResistance", ["R1.r"],
    "R1.r의 저항값을 사용할 수 없습니다. 0보다 큰 유한한 저항값을 입력하세요.", { actual: null });
  await check("clockPositionOutOfRange", [], "주기 내 위치는 0 이상 1 이하여야 합니다.");
  for (const key of ["soc", "sampleClock"]) {
    await check("domain", [], "위상은 0° 이상 360° 미만이어야 합니다.", { path: `/parts/X1/parameters/${key}/phase_deg` });
  }
  for (const reason of [undefined, "unknown", "domain", "invalidGateDriver", "idealVoltageLoop"]) {
    const error = { reason, targetId: "X1", path: "/parts/X1/parameters/phase_deg", message: "Core text" };
    assert.equal(runFailureText(error), "X1: Core text");
    assert.match(expressionProblem(error), /^Core text/);
  }
});

test("notifications: a new error replaces the card, a run warns and fails once, and no card is empty", () => {
  assert.equal(failureText({ code: "staleRevision", message: "changed" }), "staleRevision: changed");
  assert.equal(failureText({ message: "no code" }), "no code");
  assert.ok(failureText({}).length > 0);
  assert.equal(failureText({ code: "singularCircuit", targetId: "SW1", message: "SW1, C1", hint: "Add resistance." }),
    "singularCircuit: SW1: SW1, C1 — Add resistance.");

  // A different refusal gets a new ID, so a dismissed card does not hide it; the same text
  // (a repeated polling failure) keeps the dismissed card, and the next input clears it.
  const first = errorNotice(null, "reject", 1, "a");
  assert.deepEqual(first, { id: "reject:1", message: "a", severity: "error" });
  assert.equal(errorNotice(first, "reject", 2, "a"), first);
  assert.equal(errorNotice(first, "reject", 3, "b").id, "reject:3");
  assert.equal(errorNotice(first, "reject", 4, ""), null);

  assert.equal(startNotice("r1", []), null);
  const warning = startNotice("r1", [{ partId: "LBL1", text: "VDC" }, { partId: "LBL2", text: "SW" }]);
  assert.equal(warning.id, "start:r1");
  assert.equal(warning.severity, "warning");
  assert.match(warning.message, /VDC \(LBL1\), SW \(LBL2\)/);

  const failed = { runId: "r1", state: "failed", error: { code: "invalidCircuit", targetId: "PI_I", message: "Conflicting input clocks; set sampleClock" } };
  const cards = editorNotices(first, failed, warning);
  assert.deepEqual(cards.map(card => card.id), ["reject:1", "start:r1", "fail:r1"]);
  assert.equal(cards[2].message, "실행 실패 — invalidCircuit: PI_I: Conflicting input clocks; set sampleClock");
  const noticed = (reason, targetId, relatedIds) => editorNotices(null, {
    ...failed, error: { ...failed.error, reason, targetId, relatedIds, message: "Core text" },
  })[0].message;
  assert.equal(noticed("bypassShortCircuit", "X1/R1", ["X1/L1", "C1"]),
    "실행 실패 — X1/R1, X1/L1의 통과로 C1의 양단이 단락됩니다.");
  assert.match(noticed("disabledSampleClock", "PWM1", ["PI1"]), /PWM1.*PI1.*샘플 시계/);
  assert.match(noticed("disabledSignalDriver", "PWM1", ["Q1.g"]), /PWM1.*Q1\.g.*신호/);
  assert.equal(noticed("disabledReferenceGround", "G2", ["G2", "GND"]),
    "실행 실패 — 기준 접지가 모두 비활성입니다. G2, GND");
  assert.match(noticed("unknownReason", "R1", []), /Core text/);
  // Polling the same failed run gives the same IDs; a new run drops the old run's cards.
  assert.deepEqual(editorNotices(null, { ...failed }, warning).map(card => card.id), ["start:r1", "fail:r1"]);
  assert.deepEqual(editorNotices(null, { runId: "r2", state: "running" }, warning), []);
  assert.deepEqual(editorNotices(null, { ...failed, state: "canceled", interrupted: "lost" }, null),
    [{ id: "lost:r1", message: "lost", severity: "error" }]);
  assert.equal(failureText({ code: "coreStopped", message: "계산 프로그램이 종료되었습니다." }), "계산 프로그램이 종료되었습니다.");
  assert.deepEqual(editorNotices(null, null, null), []);

  // One card names every chattering comparator. Polling keeps its ID and a newly found one changes it.
  const chatter = (...ids) => ({ runId: "r3", state: "running",
    warnings: [{ code: "coarseTimeStep", partIds: ["CAR"] }, ...ids.map(id => ({ code: "comparatorChatter", partIds: [id] }))] });
  assert.deepEqual(editorNotices(null, chatter(), null), []);
  const [found, ...others] = editorNotices(null, chatter("CMP", "X1/CMP"), null);
  assert.deepEqual(others, []);
  assert.equal(found.severity, "warning");
  assert.match(found.message, /5,000번 이상 .*: CMP, X1\/CMP\..*변조 신호의 크기.*샘플링.*히스테리시스/);
  assert.equal(editorNotices(null, { ...chatter("CMP", "X1/CMP"), state: "canceled" }, null)[0].id, found.id);
  assert.notEqual(editorNotices(null, chatter("CMP"), null)[0].id, found.id);
  assert.ok(editorNotices(first, failed, warning).every(card => card.id && card.message));

  // A second run of the same circuit file keeps the core code and names the circuit in Korean.
  const busy = runInProgressText({ code: "runInProgress", message: "A run of this circuit file is already active" }, "C:\\work\\buck.litzsim");
  assert.equal(busy, "runInProgress: buck.litzsim 회로가 이미 실행 중입니다. 다른 탭이나 비서가 시작한 그 실행이 끝나거나 중지된 뒤 다시 실행하세요.");
});

test("part state choices follow the core catalog and edit the selection as one batch", async () => {
  const { parts: catalog } = await call("parts");
  const parts = { R: { type: "resistor" }, C: { type: "capacitor" }, TF: { type: "transferFunction", state: "disabled" } };
  const byType = Object.fromEntries(catalog.map(part => [part.type, part]));
  const batches = [];
  const actions = ids => partStateActions(parts, ids, byType, false, ops => batches.push(ops));
  const mixed = actions(["R", "C", "TF"]);
  assert.deepEqual(mixed.map(({ id }) => id), ["disable-state", "bypass-state", "restore-state"]);
  assert.deepEqual(mixed.map(action => action.label),
    ["선택 소자 비활성 (Ctrl+D)", "선택 소자 통과", "선택 소자 활성으로 되돌리기 (Ctrl+E)"]);
  assert.equal(actions(["R"])[0].label, "비활성 (Ctrl+D)");
  assert.equal(actions(["TF"])[2].label, "활성으로 되돌리기 (Ctrl+E)");
  const disable = { ctrlKey: true, key: "d" };
  const restore = { metaKey: true, key: "E" };
  assert.equal(partStateShortcut(disable, mixed), mixed[0]);
  assert.equal(partStateShortcut(restore, mixed), mixed[2]);
  assert.equal(partStateShortcut(disable, actions(["TF"])), undefined);
  assert.equal(partStateShortcut(restore, actions(["R"])), undefined);
  assert.equal(partStateShortcut(disable, actions([])), undefined);
  assert.equal(partStateShortcut(disable, partStateActions(parts, ["R"], byType, true)), undefined);
  for (const extra of [{ repeat: true }, { shiftKey: true }, { altKey: true }, { ctrlKey: false }, { key: "b" }]) {
    assert.equal(partStateShortcut({ ...disable, ...extra }, mixed), undefined);
  }
  assert.equal(mixed[1].disabled, true);
  assert.match(mixed[1].disabledReason, /C/);
  mixed[0].run();
  assert.equal(actions(["R", "TF"])[1].disabled, false);
  actions(["R", "TF"])[1].run();
  mixed[2].run();
  parts.R.state = "bypassed";
  partStateShortcut({ ctrlKey: true, key: "e" }, actions(["R", "C", "TF"])).run();
  assert.deepEqual(batches, [
    [{ op: "setState", id: "R", state: "disabled" }, { op: "setState", id: "C", state: "disabled" }],
    [{ op: "setState", id: "R", state: "bypassed" }, { op: "setState", id: "TF", state: "bypassed" }],
    [{ op: "setState", id: "TF", state: null }],
    [{ op: "setState", id: "R", state: null }, { op: "setState", id: "TF", state: null }],
  ]);
});

test("a digital PWM offers its SOC to samplers and its ISR to PI blocks, and names its text choices", async () => {
  const opened = await call("inspect", { file: `${root}examples/digital-pwm-buck.litzsim` });
  const layout = await call("layout", { document: opened.document });
  const { parts } = opened.document;
  const sheet = { ...opened, layout };
  // The core decides which modes and references each part may take; the screen lists them.
  const values = id => clockOptions(coreClock(sheet, id)).map(option => option.value);
  assert.deepEqual(values("ZOH_V"), ["fixed", "pwm", "pwmSoc"]);
  assert.deepEqual(values("PI_V"), ["default", "pwm", "fixed", "pwmIsr"]);
  assert.deepEqual(clockReferences(coreClock(sheet, "ZOH_V"), "pwmSoc"), ["DPWM1"]);
  assert.deepEqual(clockReferences(coreClock(sheet, "PI_V"), "pwmIsr"), ["DPWM1"]);
  assert.deepEqual(clockReferences(coreClock(sheet, "ZOH_V"), "pwm"), ["LOAD"]);
  assert.equal(clockReferenceLabel("pwmSoc"), "기준 디지털 PWM");
  assert.equal(clockReferenceLabel("pwm"), "기준 PWM");
  // Every listed choice is one the core accepts.
  for (const id of ["ZOH_V", "PI_V"]) {
    const property = coreClock(sheet, id);
    for (const { mode, references } of property.modes) {
      const value = { ...initialClock(mode, null, references), ...(mode === "pwm" ? { position: 0 } : {}) };
      await apply(sheet, clockParameterOps(id, property.key, value));
    }
  }
  // Switching modes keeps the reference only when the new mode also allows it.
  assert.deepEqual(initialClock("pwmSoc", { mode: "pwm", pwm: "LOAD", position: 0 }, ["DPWM1"]), { mode: "pwmSoc", pwm: "DPWM1" });
  assert.deepEqual(initialClock("pwm", parts.ZOH_V.parameters.soc, ["LOAD"]), { mode: "pwm", pwm: "LOAD", position: 0 });
  assert.deepEqual(initialClock("pwmIsr", parts.PI_V.parameters.sampleClock, ["OTHER", "DPWM1"]), parts.PI_V.parameters.sampleClock);
  assert.equal(inheritedClockText({ state: "sampled", clock: parts.ZOH_V.parameters.soc }), "현재: DPWM1 SOC");
  const symbol = layout.symbols.find(symbol => symbol.id === "DPWM1");
  for (const [name, options] of symbol.choices) {
    assert.ok(CHOICES[name][0], name);
    assert.deepEqual(Object.keys(CHOICES[name][1]), options);
  }
  for (const name of Object.keys(parts.DPWM1.parameters).filter(name => !CHOICES[name])) assert.ok(PARAMETER_LABELS[name], name);
  const edited = await apply({ document: opened.document, revision: opened.revision },
    [{ op: "setParameter", id: "DPWM1", key: "shadowLoad", value: "both" }]);
  assert.equal(edited.document.parts.DPWM1.parameters.shadowLoad, "both");
});

test("library groups fold one by one, a search opens every match, and folding never hides or adds a core part", async () => {
  const layout = await call("layout", { document: (await rc()).document });
  const all = libraryCategories(layout);
  const types = groups => groups.flatMap(group => group.parts.map(tileId));
  const control = groups => groups.find(group => group.id === "control");
  assert.deepEqual(all.map(group => [group.id, group.parts.length]), [
    ["sources", 6], ["passive", 5], ["switches", 3], ["control", 38], ["connections", 1], ["meters", 3],
  ]);
  assert.deepEqual(control(all).subgroups.map(group => [group.label, types([group])]), [
    ["센서", ["voltageSensor", "currentSensor"]],
    ["지령·신호원", ["constant", "step", "ramp", "acInjection"]],
    ["연산", ["sum", "gain", "multiply", "divide", "mathFunction", "sin", "cos", "atan2"]],
    ["좌표 변환", ["abcToAlphaBeta", "alphaBetaToAbc", "alphaBetaToDq", "dqToAlphaBeta"]],
    ["제어기·보상기", ["pi", "prController", "type2", "leadLag"]],
    ["필터·전달함수", ["lowPassFilter", "notchFilter", "transferFunction"]],
    ["신호 처리", ["integrator", "limiter", "sampler"]],
    ["PWM·변조·논리", ["pwm", "dutyPwm", "digitalPwm", "phaseShiftPwm", "carrier", "comparator", "not", "and", "or", "xor"]],
  ]);

  let collapsed = toggleGroup([], "control");
  collapsed = toggleGroup(collapsed, "meters");
  const controllerId = control(all).subgroups[4].id;
  collapsed = viewSettings({ collapsedGroups: toggleGroup(collapsed, controllerId) }).collapsedGroups;
  const folded = libraryGroups(all, collapsed);
  assert.deepEqual(folded.filter(group => !group.open).map(group => group.id), ["control", "meters"]);
  // Folding is a flag on the core's list: the groups, their order and their parts stay the same.
  assert.deepEqual(types(folded), types(all));
  assert.deepEqual(control(folded).subgroups.filter(group => !group.open).map(group => group.id), [controllerId]);
  assert.ok(types(folded).includes("pi") && layout.controlKinds.includes("pi"));

  // A search shows its matches even inside folded groups and does not change the folding.
  const found = libraryGroups(libraryCategories(layout, "PI"), collapsed, "PI");
  assert.ok(found.every(group => group.open));
  assert.ok(types(found).includes("pi"));
  assert.deepEqual(control(found).subgroups.map(group => [group.id, group.open, types([group])]),
    [[controllerId, true, ["pi"]]]);
  assert.deepEqual(collapsed, ["control", "meters", controllerId]);
  assert.equal(libraryGroups(all, collapsed, "   ").find(group => group.id === "control").open, false);

  assert.deepEqual(toggleGroup(collapsed, "control"), ["meters", controllerId]);
  // One button: fold everything while any group is open, then unfold everything.
  const everything = toggleAllGroups(all, collapsed);
  assert.equal(everything.length, 14);
  for (const [term, kind] of [["LPF", "lowPassFilter"], ["필터", "notchFilter"], ["로우패스", "lowPassFilter"],
    ["band stop", "notchFilter"], ["공진", "prController"], ["type 2", "type2"], ["lead lag", "leadLag"], ["진상", "leadLag"]]) {
    assert.ok(types(libraryCategories(layout, term)).includes(kind), term);
  }
  assert.ok(libraryGroups(all, everything).every(group => !group.open));
  assert.ok(control(libraryGroups(all, everything)).subgroups.every(group => !group.open));
  assert.deepEqual(toggleAllGroups(all, everything), []);
  // A stored ID of a group that no longer exists folds nothing.
  assert.ok(libraryGroups(all, ["removedGroup"]).every(group => group.open));
});

test("the remembered view falls back field by field, and a storage failure leaves a working default", async () => {
  assert.deepEqual(viewSettings(undefined), DEFAULT_VIEW);
  assert.deepEqual(viewSettings("broken"), DEFAULT_VIEW);
  assert.deepEqual(viewSettings({ libraryOpen: "no", propertiesOpen: false, collapsedGroups: ["control", 7, "control", null] }),
    { ...DEFAULT_VIEW, collapsedGroups: ["control"] });
  assert.equal(viewSettings({ libraryOpen: false }).leftView, null);
  assert.equal(viewSettings({ leftView: "unknown" }).leftView, "library");
  assert.equal(viewSettings({ leftView: ["library"] }).leftView, "library");
  assert.deepEqual(viewSettings({ collapsedGroups: "control" }).collapsedGroups, []);

  const kept = new Map();
  const store = viewStore({ get: async key => kept.get(key), set: async (key, value) => { kept.set(key, value); } });
  assert.deepEqual(await store.read(), { status: "none", view: null });
  const view = { leftView: "variables", collapsedGroups: ["meters"], collapsedExamples: ["DC-DC"],
    collapsedVariables: ["number"], showVariableNames: true, leftWidth: 280, variableListWidth: 300, variablesWidth: 510 };
  assert.deepEqual(viewSettings({ collapsedVariables: ["other"], showVariableNames: "yes" }), DEFAULT_VIEW);
  assert.equal(await store.save(view), true);
  assert.deepEqual([...kept.keys()], [VIEW_KEY]);
  assert.deepEqual(await store.read(), { status: "found", view });
  assert.deepEqual(Object.keys(kept.get(VIEW_KEY)).sort(), Object.keys(DEFAULT_VIEW).sort());
  assert.deepEqual(viewSettings({ ...view, leftWidth: "280" }), { ...view, leftWidth: null });
  assert.deepEqual(viewSettings({ ...view, variablesWidth: -1 }), { ...view, variablesWidth: null });
  assert.deepEqual(viewSettings({ ...view, leftWidth: Infinity }), { ...view, leftWidth: null });

  // Saves are applied in the order they were made, even when an earlier write is slower.
  const writes = [];
  const slow = viewStore({
    get: async () => undefined,
    set: (key, value) => new Promise(resolve => setTimeout(() => { writes.push(value.leftView === "library"); resolve(); }, value.leftView === "library" ? 20 : 0)),
  });
  await Promise.all([slow.save({ ...view, leftView: "library" }), slow.save(view)]);
  assert.deepEqual(writes, [true, false]);

  const failing = viewStore({ get: async () => { throw new Error("offline"); }, set: async () => { throw new Error("offline"); } });
  assert.deepEqual(await failing.read(), { status: "failed", view: null });
  assert.equal(await failing.save(view), false);
  assert.equal(await failing.save(view), false);
  // A Host that gives the screen no storage behaves the same way.
  const missing = viewStore(undefined);
  assert.deepEqual(await missing.read(), { status: "failed", view: null });
  assert.equal(await missing.save(view), false);
});

test("panel width respects both the content minimum and the space left by the drawing", () => {
  assert.equal(clampPanelWidth(219.6, 200, 650), 220);
  assert.equal(clampPanelWidth(20, 200, 650), 200);
  assert.equal(clampPanelWidth(720, 440, 650), 650);
  assert.equal(clampPanelWidth(480, 440, 320), 440);
});

test("Ctrl+[ toggles the library and is not part or clipboard shortcuts", () => {
  assert.equal(panelShortcut({ key: "[", ctrlKey: true }), "library");
  assert.equal(panelShortcut({ key: "]", ctrlKey: true }), null);
  assert.deepEqual(PANEL_SHORTCUTS, { library: "Ctrl+[" });
  assert.equal(panelShortcut({ key: "]" }), null);
  // Cmd+[ and Cmd+] stay the browser's Back and Forward on macOS.
  assert.equal(panelShortcut({ key: "[", metaKey: true }), null);
  assert.equal(panelShortcut({ key: "]", metaKey: true }), null);
  assert.equal(panelShortcut({ key: "]", ctrlKey: true, metaKey: true }), null);
  assert.equal(panelShortcut({ key: "]", ctrlKey: true, shiftKey: true }), null);
  assert.equal(panelShortcut({ key: "]", ctrlKey: true, altKey: true }), null);
  for (const key of ["[", "]"]) {
    assert.equal(shortcutOf({ key, ctrlKey: true }), "");
    assert.equal(clipboardShortcut({ key, ctrlKey: true, target: {} }), null);
    assert.equal(Object.values(PARTS).some(part => part.key === key), false);
  }
});

test("selecting another editor view replaces the previous one, and selecting it again closes it", () => {
  const session = viewSession(memoryStorage());
  const select = view => session.change(current => ({ leftView: toggleLeftView(current.leftView, view) }));
  for (const view of ["measurements", "variables", "library"]) {
    assert.equal(select(view).leftView, view);
    assert.equal(select(view).leftView, null);
  }
  assert.equal(select("measurements").leftView, "measurements");
  assert.equal(select("variables").leftView, "variables");
});

test("variable drafts and refused edits belong to the circuit's editor across view changes", () => {
  const session = viewSession(memoryStorage());
  const select = view => session.change(current => ({ leftView: toggleLeftView(current.leftView, view) }));
  const added = updateVariableDraft(new Map(), undefined, undefined, () => ({ newName: "C_NEW", draft: "220u" }));
  const failed = updateVariableDraft(added, "V_REF", { source: 5, value: 5 }, () => ({
    draft: "missing", failure: { action: "edit", problem: { reason: "undefined" } },
  }));
  select("variables");
  select("library");
  select("measurements");
  select("variables");
  assert.deepEqual(failed.get(undefined), { newName: "C_NEW", draft: "220u" });
  assert.equal(failed.get("V_REF").failure.problem.reason, "undefined");
  const cancelled = updateVariableDraft(failed, "V_REF", { source: 5, value: 5 }, () => undefined);
  assert.equal(cancelled.has("V_REF"), false);
  assert.equal(cancelled.get(undefined), added.get(undefined));
});

test("a variable draft discarded by undo stays gone after redo brings back the same value", async () => {
  const original = await apply(await rc(), []);
  const added = await apply(original, [variableEdit(original.layout.variables, undefined, "X", "10").op]);
  const variables = added.layout.variables;
  const session = viewSession(memoryStorage());
  const select = view => session.change(current => ({ leftView: toggleLeftView(current.leftView, view) }));
  select("variables");
  const draft = updateVariableDraft(new Map(), "X", variables.X, () => ({ draft: "20" }));
  select("library");
  const unrelated = await apply(added, [{ op: "setVariable", name: "OTHER", value: 123 }]);
  assert.equal(pruneVariableDrafts(draft, unrelated.layout.variables), draft);
  const edited = await apply(added, [{ op: "setVariable", name: "X", value: "5*2" }]);
  assert.equal(pruneVariableDrafts(draft, edited.layout.variables).has("X"), false);

  const undone = await call("undo", {
    document: added.document, expectedBefore: original.revision, expectedAfter: added.revision, previous: original.document,
  });
  const discarded = pruneVariableDrafts(draft, undone.layout.variables);
  const redone = await call("redo", {
    document: undone.document, expectedBefore: original.revision, expectedAfter: added.revision, next: added.document,
  });
  select("variables");
  const reopened = pruneVariableDrafts(discarded, redone.layout.variables);
  const shown = reopened.get("X")?.draft ?? String(redone.layout.variables.X.source);
  assert.equal(shown, "10");
  assert.equal(variableEdit(redone.layout.variables, "X", "", shown).op, undefined);
});

test("the toolbar waits for the blur edit and only proceeds after acceptance", async () => {
  let waiting = 0;
  const commits = fieldCommits(change => { waiting += change; });
  const actions = [];
  let reply;
  const value = new Promise(resolve => { reply = resolve; });
  const editing = commits.run("field", async () => {
    const accepted = await value;
    actions.push("edited");
    return accepted;
  });
  assert.equal(commits.run("field", () => assert.fail("duplicate edit")), editing);
  assert.equal(waiting, 1, "one edit is on its way");
  const saving = commits.accepted().then(accepted => { if (accepted) actions.push("saved"); });
  assert.deepEqual(actions, []);
  reply(true);
  await saving;
  assert.deepEqual(actions, ["edited", "saved"]);
  assert.equal(waiting, 0);

  commits.run("field", async () => false);
  assert.equal(await commits.accepted(), false);
  assert.equal(waiting, 0, "a refused edit is no longer on its way");
  commits.clear("field");
  assert.equal(await commits.accepted(), true);
});

test("a narrow frame reveals the drawing from either side and leaves an already visible pane in place", () => {
  assert.equal(revealAxis(0, 640, 552, 792), 152);
  assert.equal(revealAxis(0, 640, 312, 552), 0);
  assert.equal(revealAxis(0, 640, -60, 180), -60);
  assert.equal(revealAxis(0, 200, 312, 552), 312);
});

test("sweep warnings explain the time step, name affected parts and preserve unknown messages", () => {
  assert.equal(sweepWarningText({ code: "comparatorChatter", partIds: ["CMP", "X1/CMP"] }),
    "비교기가 해석 간격 하나에서 5,000번 이상 전환해 실행이 매우 느려집니다: CMP, X1/CMP. 변조 신호의 크기와 샘플링, 히스테리시스를 확인하세요.");
  const step = { code: "coarseTimeStep", basis: "switching", partIds: ["PWM"] };
  assert.equal(sweepWarningText({ ...step, recommendedStep_s: 5e-7 }),
    "해석 간격이 스위칭 주기에 비해 깁니다: PWM. 500 ns 이하로 줄이세요.");
  assert.equal(sweepWarningText({ ...step, basis: "resonance", partIds: ["L1", "C1"], recommendedStep_s: 1.6036e-7 }),
    "해석 간격이 공진 주기에 비해 깁니다: L1, C1. 160.3 ns 이하로 줄이세요.");
  assert.equal(sweepWarningText({ ...step, basis: "source", partIds: ["S", "T"], recommendedStep_s: 10e-6 }),
    "해석 간격이 전원 주기에 비해 깁니다: S, T. 10 µs 이하로 줄이세요.");
  assert.equal(sweepWarningText(step), "해석 간격이 스위칭 주기에 비해 깁니다: PWM. 해석 간격을 줄이세요.");
  assert.equal(sweepWarningText({ ...step, partIds: [], recommendedStep_s: 5e-7 }),
    "해석 간격이 스위칭 주기에 비해 깁니다. 500 ns 이하로 줄이세요.");
  assert.equal(sweepWarningText({ code: "other", partIds: ["Q1"], message: "Check Q1." }), "Q1 · Check Q1.");
});

test("engineering notation normalizes at rounding and prefix boundaries", () => {
  assert.equal(stepLimitText(1 / (20 * 300_000)), "166.6 ns");
  assert.equal(stepLimitText(1 / (20 * 500_000)), "100 ns");
  for (const [value, expected] of [[1e-15, "1 f"], [1e12, "1 T"], [999.9999, "1 k"],
    [-0.9999999, "-1"], [0.999, "999 m"], [1e-18, "1e-18"], [1e15, "1e+15"]]) {
    assert.equal(formatSI(value, { space: true }), expected);
  }
  assert.equal(formatValue(999.9999, "V"), "1 kV");
});

test("a measurement row lists every supported quantity and stays available to re-enable the last one", async () => {
  const baseline = await apply(await rc(), []);
  const on = await apply(baseline, [{ op: "setRecording", id: "R1", quantity: "current", enabled: true }]);
  const controls = (sheet, changed = []) => measurementRows(sheet, recordedParts(sheet), changed).find(row => row.id === "R1");
  assert.deepEqual(controls(on).quantities, [
    { key: "voltage", label: "전압", enabled: false },
    { key: "current", label: "전류", enabled: true },
  ]);
  const off = await apply(on, [{ op: "setRecording", id: "R1", quantity: "current", enabled: false }]);
  assert.equal(controls(off), undefined);
  assert.ok(controls(off, ["R1"]).quantities.every(control => !control.enabled));
  const undo = await call("undo", {
    document: off.document, expectedAfter: off.revision, expectedBefore: on.revision, previous: on.document,
  });
  assert.deepEqual(controls(undo), controls(on));
  const redo = await call("redo", {
    document: undo.document, expectedBefore: on.revision, expectedAfter: off.revision, next: off.document,
  });
  assert.equal(controls(redo), undefined);
});

test("variable edits preserve the source, preview SI values, and surface core refusals", async () => {
  const original = await apply(await rc(), []);
  const add = variableEdit(original.layout.variables, undefined, "  filter_cap  ", "220u").op;
  const first = await apply(original, [add]);
  assert.equal(first.layout.variables.filter_cap.source, "220u");
  assert.equal(formatSI(first.layout.variables.filter_cap.value, { space: true }), "220 µ");
  assert.equal(formatSI(100_000, { space: true }), "100 k");
  assert.equal(formatSI(0, { space: true }), "0");
  assert.equal(formatSI(-1e-9, { space: true }), "-1 n");
  assert.equal(formatValue(2e-4, "s"), "200 µs");
  assert.match(variableEdit(first.layout.variables, undefined, "filter_cap", "12").nameError, /이미 정의/);

  const invalid = variableEdit(first.layout.variables, "filter_cap", "", "missing_cap").op;
  const preview = await send("preview", { document: first.document, expectedRevision: first.revision, ops: [invalid] });
  assert.equal(preview.ok, false);
  assert.equal(preview.error.reason, "undefined");
  const update = variableEdit(first.layout.variables, "filter_cap", "", "100u/2").op;
  const second = await apply(first, [update]);
  assert.equal(second.layout.variables.filter_cap.source, "100u/2");
  assert.equal(formatSI(second.layout.variables.filter_cap.value, { space: true }), "50 µ");
  const removed = await apply(second, [{ op: "removeVariable", name: "filter_cap" }]);
  assert.equal(Object.hasOwn(removed.layout.variables, "filter_cap"), false);
  const undo = await call("undo", {
    document: removed.document, expectedAfter: removed.revision, expectedBefore: second.revision, previous: second.document,
  });
  assert.equal(undo.layout.variables.filter_cap.source, "100u/2");
});

test("a storage reply that arrives after the user started working does not rearrange the editor, and is not lost", async () => {
  const remembered = { ...DEFAULT_VIEW, leftView: "measurements", collapsedGroups: ["meters"], leftWidth: 320 };
  /** Storage whose read stays pending until `reply()`, like a slow Host. */
  function slowStorage(read = () => remembered) {
    let reply;
    const pending = new Promise((resolve, reject) => { reply = () => { try { resolve(read()); } catch (error) { reject(error); } }; });
    const writes = [];
    return { storage: { get: () => pending, set: async (key, value) => { writes.push(value); } }, reply, writes };
  }
  const settle = () => new Promise(resolve => setTimeout(resolve, 5));

  // Nothing touched yet: the late reply is the view to show.
  const idle = slowStorage();
  const untouched = viewSession(idle.storage);
  const restoring = untouched.restore();
  assert.deepEqual(untouched.view, DEFAULT_VIEW);
  idle.reply();
  assert.deepEqual(await restoring, remembered);
  assert.deepEqual(untouched.view, remembered);

  // Review repro: the user opened a circuit and is typing in a property field (a press in the
  // editor) while the read is pending. The reply must not hide the panel under the field.
  const typing = slowStorage();
  const session = viewSession(typing.storage);
  const late = session.restore();
  session.touch();
  typing.reply();
  assert.equal(await late, null);
  assert.deepEqual(typing.writes, []);
  // The next change starts from what the user sees. It is saved over the remembered view, which a
  // press alone does not replace: the next editor opens with the remembered panels and this change.
  assert.deepEqual(session.change(view => ({ collapsedGroups: toggleGroup(view.collapsedGroups, "control") })),
    { ...DEFAULT_VIEW, collapsedGroups: ["control"] });
  await settle();
  assert.deepEqual(typing.writes, [{ ...remembered, collapsedGroups: ["control"] }]);

  // A panel change made before the reply wins over it as well, and goes out with the reply.
  const toggling = slowStorage();
  const changed = viewSession(toggling.storage);
  const dropped = changed.restore();
  changed.change(view => ({ leftView: toggleLeftView(view.leftView, "library") }));
  await settle();
  assert.deepEqual(toggling.writes, []);
  toggling.reply();
  assert.equal(await dropped, null);
  assert.equal(changed.view.leftView, null);
  await settle();
  assert.deepEqual(toggling.writes, [{ ...remembered, leftView: null }]);

  // A view that could not be read is never replaced by the defaults and a change.
  const failing = slowStorage(() => { throw new Error("offline"); });
  const unread = viewSession(failing.storage);
  const failed = unread.restore();
  failing.reply();
  assert.equal(await failed, null);
  assert.equal(unread.change(view => ({ leftView: toggleLeftView(view.leftView, "variables") })).leftView, "variables");
  await settle();
  assert.deepEqual(failing.writes, []);
});

// The Litzio screen channel as its contract describes it: a message reaches the other
// subscribed screens only, and a screen that subscribes later gets nothing of the past.

test("the sheet draws with the font the core measured", async () => {
  const { SCHEMATIC_FONT } = await import("./vendor/litzsim-schematic-sans/font.js");
  const font = readFileSync(path.join(import.meta.dirname, "../crates/litzsim-core/src/layout/text/litzsim-schematic-sans.woff2"));
  assert.equal(SCHEMATIC_FONT, "data:font/woff2;base64," + font.toString("base64"));
});

test("time step limits omit missing or nonnumeric details in Korean", () => {
  const error = { code: "invalidCircuit", reason: "timeStepLimitExceeded", message: "English detail" };
  const grid = { applied_s: 1e-315, stopTime_s: 0.005 };
  const plain = "필요한 스텝 수가 정확히 표현할 수 있는 범위를 넘습니다. 해석 간격을 늘리거나 종료 시각을 줄이세요.";
  const withGrid = "적용 해석 간격 1e-315 s로 종료 시각 0.005 s까지 계산하면 " + plain;
  const withCount = "필요한 스텝 수(약 5.000e+27)가 정확히 표현할 수 있는 범위를 넘습니다. 해석 간격을 늘리거나 종료 시각을 줄이세요.";
  for (const [fields, expected] of [
    [{}, plain], [{ actual: null }, plain], [{ actual: "bad" }, plain],
    [{ actual: grid }, withGrid], [{ actual: { ...grid, steps: "bad" } }, withGrid],
    [{ actual: { ...grid, steps: null } }, withGrid], [{ actual: { ...grid, steps: Infinity } }, withGrid],
    [{ actual: { ...grid, applied_s: null, steps: 5e27 } }, withCount],
    [{ actual: { ...grid, stopTime_s: "bad", steps: 5e27 } }, withCount],
  ]) {
    const text = runFailureText({ ...error, ...fields });
    assert.equal(text, expected);
    assert.equal(failureText({ ...error, ...fields }), text);
    assert.equal(acMessage({ ...error, ...fields }), text);
  }
});

test("periodic event limits keep Korean advice without numeric details", () => {
  const error = { code: "invalidCircuit", reason: "periodicEventLimitExceeded", targetId: "PWM", message: "English detail" };
  for (const fields of [{}, { actual: null }, { actual: { frequency_Hz: "bad", stopTime_s: 1 } }]) {
    assert.equal(runFailureText({ ...error, ...fields }),
      "PWM의 예상 사건 수가 10억 회를 넘습니다. 주파수를 낮추세요. 종료 시각을 직접 설정했다면 그 값을 줄여도 됩니다.");
  }
  assert.match(acMessage({ ...error, targetId: undefined }), /^예상 사건 수가 10억 회를 넘습니다/);
  assert.equal(acMessage({ ...error, actual: { acSweep: true } }),
    "PWM의 예상 사건 수가 10억 회를 넘습니다. 블록 주파수를 낮추거나 스윕 시작 주파수를 높이세요.");
});

test("run and sweep show the applied time grid in Korean", () => {
  const error = {
    code: "invalidCircuit", reason: "timeStepLimitExceeded", targetId: "timeStep_s",
    path: "/simulation/timeStep_s", message: "English detail",
    actual: { timeStep_s: 1e-29, applied_s: 1e-30, stopTime_s: 0.005, steps: 5e27 },
  };
  assert.match(runFailureText(error), /적용 해석 간격 1e-30 s로 종료 시각 0.005 s.*5.000e\+27/);
  assert.equal(failureText(error), runFailureText(error));
});

test("첫 포착 경고는 스위치와 비교기 경로를 실행과 스윕에 함께 표시한다", () => {
  const warning = { code: "temporaryDrive", partIds: ["X1/FastL", "X1/FastHcmd"] };
  const [card] = editorNotices(null, { runId: "run", warnings: [warning] });
  assert.equal(card.message, sweepWarningText(warning));
  assert.match(card.message, /X1\/FastL, X1\/FastHcmd/);
  assert.equal(card.severity, "warning");
});

test("전류 카드는 실행마다 최대 크기 한 건을 보여 주고 기존 비교기 이동을 유지한다", () => {
  const first = { time_s: 10e-6, left_A: 0, right_A: 1200, nextInterval_s: 1e-6 };
  const peak = { time_s: 20e-6, left_A: -2, right_A: -3500, nextInterval_s: 1e-6 };
  const jump = (id, last) => ({ code: "currentJump", partIds: [id], message: "English detail",
    currentJump: { count: 2, first, peak: last } });
  const run = { runId: "r", state: "completed", warnings: [
    { code: "comparatorChatter", partIds: ["CMP"] }, jump("X2/Dah", { ...peak, right_A: 3499.99 }),
    jump("Q1", first), jump("Q2", first), jump("X2/Dal", peak),
  ] };
  const notices = (input, language = "ko") => editorNotices(null, input, null, language);
  const cards = notices(run);
  assert.deepEqual(cards.map(card => card.id), ["currentJump:r", "chatter:r:1"]);
  assert.deepEqual(notices(structuredClone(run)), cards);
  const [card] = cards;
  assert.equal(card.severity, "warning");
  assert.equal(card.message, "X2/Dah, Q1, Q2 외 1개의 전류가 같은 시각에 1,000배 넘게 뛰었습니다. 가장 큰 기록은 X2/Dal의 20 µs, −2 A → −3.5 kA입니다. 평균과 RMS가 크게 달라질 수 있습니다.");
  const [english] = notices(run, "en");
  assert.equal(english.id, card.id);
  assert.match(english.message, /1,000-fold.*X2\/Dah, Q1, Q2 and 1 more.*X2\/Dal at 20 µs \(−2 A → −3.5 kA\).*mean and RMS/);
  assert.doesNotMatch(english.message, /10 µs|jumps|interval|undefined|English detail/);
  assert.deepEqual(warningPartIds(run), ["CMP", "X2/Dah", "Q1"]);
  assert.deepEqual(warningPartIds(run, "CMP"), ["X2/Dah", "Q1", "Q2"]);
  const one = { ...run, runId: "s", warnings: [jump("C2", peak)] };
  const [single] = notices(one);
  assert.notEqual(single.id, card.id);
  assert.equal(single.message, "C2 전류가 같은 시각(20 µs)에 −2 A에서 −3.5 kA로 1,000배 넘게 뛰어 평균과 RMS가 크게 달라질 수 있습니다.");
  assert.equal(single.message, sweepWarningText(one.warnings[0]));
  assert.match(notices(one, "en")[0].message, /^At 20 µs, C2 current jumped more than 1,000-fold from −2 A to −3.5 kA, .*mean and RMS\.$/);
  const pair = { ...run, warnings: [jump("Q1", first), jump("Q2", first)] };
  assert.match(notices(pair)[0].message, /^Q1, Q2의 전류.*가장 큰 기록은 Q1의 10 µs, 0 A → 1.2 kA/);
});

test("첫 표본과 저장 상태 변화가 한 경고에 담겨도 실행과 스윕에 두 원인을 모두 표시한다", () => {
  const jump = { code: "sourceStorageConflict", partIds: ["X1/C"],
    message: "Storage state changed discontinuously at 0 s. The voltage or current peak depends on the time step." };
  const combined = { ...jump, message: jump.message +
    " At 0 s the first sample depends on the probe width. Match the initial storage state to the source." };
  const [card] = editorNotices(null, { runId: "run", warnings: [jump, combined] });
  assert.equal(editorNotices(null, { runId: "run", warnings: [jump] }).length, 0);
  assert.equal(card.message, sweepWarningText(combined));
  assert.match(card.message, /저장 소자.*해석 간격.*첫 표본.*탐침 폭.*X1\/C/);
  assert.doesNotMatch(card.message, /Storage|first sample/);
  assert.equal(pointWarnings({ warnings: [], solverWarnings: [combined] }), card.message);
});

test("AC 스윕은 첫 구동과 첫 표본 경고를 관련 소자와 함께 구분한다", () => {
  const drive = { code: "temporaryDrive", partIds: ["Q1", "CMP"] };
  const sample = { code: "firstSampleConflict", partIds: ["C1"] };
  const text = pointWarnings({ warnings: ["weakReference"], solverWarnings: [drive, sample] });
  assert.match(text, /분모 신호 약함 · .*임시로 끈 구동.*Q1, CMP · .*첫 표본.*탐침 폭.*C1/);
  assert.doesNotMatch(text, /측정 경고/);
});
