// Run after `cargo build --release`: node --test plugin
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { openCircuits, startRequest } from "./host.mjs";
import {
  TRACE_COLORS, addPlotSignal, applyToAll, autoRange, axisUnits, defaultRun, formatValue, keepSignals, keepView, niceStep, panRange, readTimeAxis, ticks, toggleSignalAxis,
  plotRanges, plotSignalLabel, renamePlotSignal, resetPlotRanges, searchPlotChannels, showsTimeAxis, tickLabels, timeAxisProblem, zoomAxis, zoomRange,
} from "./plot.js";
import { CATEGORIES, CHOICES, DUTY_UPDATE_LABELS, PARAMETERS, PARTS, RECORDING_LABELS, ROTATE_SHORTCUT, libraryCategories, partLabel, shortcutOf } from "./parts.js";
import {
  arrayText, clipboardShortcut, clockOptions, clockParameterOps, clockProperty, clockReferenceLabel, clockReferences, clockTiming, deleteSelection, diskChange, editorNotices, errorNotice, failureText,
  inheritedClockText, initialClock, integrationStepText, isDirty, isDiskDirty, nearestPair, pasteClipboard, renameOps,
  recordedParts, renameProblem, renamedIds, runBlockReason, samplingPositions, selectInBox, selectedSegmentIndex, selectionBox, sourcePreviewRequest, startNotice,
  sumParameterOps, undoRenamed, wireStyle, SNAP_DISTANCE, ambiguousText, checkConnection, connectOp, wireHint, wirePath, wireSelectionAt, wireShape, wireSource, wireTarget,
  DEFAULT_VIEW, PANEL_SHORTCUTS, VIEW_KEY, libraryGroups, panelShortcut, toggleAllGroups, toggleGroup, viewSession, viewSettings, viewStore,
  FILE_ACTIONS, HELLO_SIGNAL, PROGRESS_EXPIRES_MS, RESULT_KEY, WAVEFORM_SCREEN, WAVE_VIEW_KEY, circuitSignal, coreCall, fileName, fileOpenRequest,
  postSignal, progressAfterResult, publishResult, readSignal, resultPointer, resultSession, resultPublisher, resultStatus, runSignal, sameFile, sameResult, waveViewSession, waveViewSettings,
} from "./rules.js";

const root = fileURLToPath(new URL("..", import.meta.url));
const executable = ["litzsim.exe", "litzsim"].map(name => `${root}target/release/${name}`).find(existsSync);
let core;
let lines;

before(() => {
  assert.ok(executable, "build the core first: cargo build --release");
  core = spawn(executable, ["serve"], { stdio: ["pipe", "pipe", "inherit"] });
  lines = createInterface({ input: core.stdout })[Symbol.asyncIterator]();
});
after(() => core.stdin.end());

async function send(op, payload = {}) {
  core.stdin.write(JSON.stringify({ ...payload, op }) + "\n");
  return JSON.parse((await lines.next()).value);
}

async function call(op, payload = {}) {
  const response = await send(op, payload);
  assert.equal(response.ok, true, JSON.stringify(response.error));
  return response;
}

async function apply(sheet, ops) {
  const response = await call("apply", { document: sheet.document, expectedRevision: sheet.revision, ops });
  return { document: response.document, revision: response.layout.revision, layout: response.layout };
}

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
  const settings = { running: false, hasParts: true };
  const reason = overrides => runBlockReason({ ...settings, ...overrides });
  assert.ok(opened.document.parts.REF.parameters.sampleClock);
  const cleared = await apply(opened, clockParameterOps("REF", "sampleClock", initialClock("default")));
  assert.equal(Object.hasOwn(cleared.document.parts.REF.parameters, "sampleClock"), false);
  assert.equal(reason(), null);
  assert.deepEqual(reason({ hasParts: false }), {
    label: "실행 불가 · 빈 회로", detail: "회로가 비어 있습니다.",
  });
  assert.deepEqual(reason({ running: true }), {
    label: null, detail: "실행 중입니다. 중지한 뒤 다시 실행할 수 있습니다.",
  });
});

test("creating blank and bundled circuits returns a saved revision and never replaces a destination", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-create-"));
  try {
    const directory = path.join(root, "examples");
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

test("system circuit text takes precedence over the copy saved after a denied write", async () => {
  const source = await rc();
  const copied = async id => (await call("copy", { document: source.document, partIds: [id] })).text;
  const local = await copied("R1");
  const external = await copied("C1");
  const input = { document: source.document, expectedRevision: source.revision };

  for (const [systemText, created] of [[undefined, "R2"], ["ordinary text", "R2"], [external, "C2"]]) {
    const edits = [];
    await pasteClipboard({ systemText, localText: local }, async text => {
      const result = await send("paste", { ...input, text });
      if (!result.ok) throw result.error;
      edits.push(...result.receipt.created);
    });
    assert.deepEqual(edits, [created]);
  }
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
    ["pwm", ["pwm", "dutyPwm", "digitalPwm", "carrier", "comparator", "not"]],
    ["센서", ["voltageSensor", "currentSensor"]],
    ["tpstj", ["voltageSensor", "currentSensor"]],
    ["센ㅅ", ["voltageSensor", "currentSensor"]],
    ["좌표 변환", ["abcToAlphaBeta", "alphaBetaToAbc", "alphaBetaToDq", "dqToAlphaBeta"]],
    ["dc", ["dc"]],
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
  assert.deepEqual(extraMatches("dc"), ["dc"], "a direct type match wins over ㅇㅊ");
});

test("every searchable library tile uses the same geometry as placing that part", async () => {
  const blank = await call("new");
  const layout = await call("layout", { document: blank.document });
  const types = libraryCategories(layout).flatMap(group => group.parts.map(part => part.type));
  const { previews } = await call("librarySymbols", { types });
  assert.deepEqual(Object.keys(previews).sort(), [...types].sort());
  for (const type of types) {
    const { layout: placed } = await apply(blank, [{ op: "add", type, grid: [0, 0] }]);
    assert.ok(previews[type].symbol.strokes.length, type);
    assert.deepEqual(previews[type].symbol, placed.symbols[0], type);
    assert.deepEqual(previews[type].labels,
      placed.labels.filter(label => label.terminalId || type === "label"), type);
  }
  const matches = query => libraryCategories(layout, query).flatMap(group => group.parts.map(part => part.type));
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
  assert.deepEqual(sheet.document.parts.ZOH1.parameters.soc, { mode: "fixed", frequency_Hz: 100000, phase: 0 });
  const timed = await apply(sheet, [
    ...clockParameterOps("PI1", "sampleClock", { ...initialClock("pwm", null, ["PWM2"]), position: 0.75 }),
    ...clockParameterOps("ZOH1", "soc", initialClock("onCenter", null, ["PWM2"])),
    ...renameOps("PWM2", "Carrier"),
  ]);
  assert.equal(timed.document.parts.PI1.parameters.sampleClock.pwm, "Carrier");
  assert.equal(timed.document.parts.ZOH1.parameters.soc.pwm, "Carrier");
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
  assert.equal(inheritedClockText(property(single, "PI").inherited), "현재: 고정 10 kHz · 위상 0");
});

test("integration step text uses the run receipt and only shows a reduction", () => {
  assert.equal(integrationStepText(undefined), null);
  assert.equal(integrationStepText({ requested_s: 1e-6, applied_s: 1e-6 }), null);
  assert.equal(integrationStepText({
    requested_s: 2.5e-6, applied_s: 2.5e-6 / 3, limitingPartId: "CAR1", limitingFrequency_Hz: 1e5,
    reason: "NMOS comparator carrier requires at least 10 steps per period",
  }), "요청 2.5 µs / 적용 833.333 ns — CAR1 100 kHz — NMOS comparator carrier requires at least 10 steps per period");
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
  assert.deepEqual(control.parts.map(part => [part.type, part.key]), [
    ["pwm", "P"], ["dutyPwm", undefined], ["digitalPwm", undefined], ["voltageSensor", undefined], ["currentSensor", undefined],
    ["constant", undefined], ["step", undefined], ["ramp", undefined], ["sum", undefined], ["multiply", undefined],
    ["sin", undefined], ["cos", undefined], ["atan2", undefined],
    ["abcToAlphaBeta", undefined], ["alphaBetaToAbc", undefined],
    ["alphaBetaToDq", undefined], ["dqToAlphaBeta", undefined], ["gain", undefined],
    ["sampler", undefined], ["limiter", undefined], ["integrator", undefined], ["pi", undefined], ["transferFunction", undefined], ["carrier", undefined],
    ["comparator", undefined], ["not", undefined],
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
  const signs = sumParameterOps("SUM1", "inputs", "|++-");
  const shape = sumParameterOps("SUM1", "iconShape", "rectangular");
  assert.deepEqual(signs, [{ op: "setParameter", id: "SUM1", key: "inputs", value: "|++-" }]);
  assert.deepEqual(shape, [{ op: "setParameter", id: "SUM1", key: "iconShape", value: "rectangular" }]);
  const changed = await apply(sheet, [...signs, ...shape]);
  assert.deepEqual(changed.document.parts.SUM1.parameters, { inputs: "|++-", iconShape: "rectangular" });
  assert.equal(changed.layout.pins["SUM1.in3"].signalDirection, "input");
  assert.equal(changed.layout.symbols.find(symbol => symbol.id === "SUM1").strokes.some(stroke => stroke.kind === "circle"), false);
  const invalid = await send("apply", {
    document: sheet.document, expectedRevision: sheet.revision, ops: sumParameterOps("SUM1", "inputs", "|"),
  });
  assert.equal(invalid.ok, false);
  assert.equal(invalid.error.targetId, "SUM1");
  assert.match(invalid.error.message, /^inputs /);
});

test("multiply keeps its signal pins, symbol and connections after saving and reopening", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-multiply-"));
  try {
    const file = path.join(folder, "multiply.litzsim");
    const blank = await call("create", { file });
    const sheet = await apply(blank, [
      { op: "add", type: "multiply", grid: [6, 5] },
      { op: "add", type: "constant", grid: [0, 4] },
      { op: "connect", a: "CONST1.out", b: "MUL1.a" },
      { op: "connect", a: "CONST1.out", b: "MUL1.b" },
      { op: "setRecording", id: "MUL1", quantity: "output", enabled: true },
    ]);
    await call("save", { file, document: sheet.document, expectedDiskRevision: blank.diskRevision });
    const opened = await call("inspect", { file });
    assert.deepEqual(opened.document, sheet.document);
    const layout = await call("layout", { document: opened.document });
    assert.deepEqual(layout.issues, []);
    assert.deepEqual(["a", "b", "out"].map(pin => layout.pins["MUL1." + pin].signalDirection),
      ["input", "input", "output"]);
    const symbol = layout.symbols.find(s => s.id === "MUL1");
    assert.deepEqual(symbol.strokes.slice(4, 6).map(s => s.points),
      [[[-8, -8], [8, 8]], [[-8, 8], [8, -8]]]);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("new control and switch types use the same display names in the library and properties", async () => {
  const { layout } = await apply(await rc(), []);
  const entries = libraryCategories(layout).flatMap(group => group.parts);
  for (const [type, label] of [
    ["sin", "사인 (sin)"], ["cos", "코사인 (cos)"], ["atan2", "아크탄젠트 (atan2)"],
    ["abcToAlphaBeta", "클라크 변환 (abc → αβ)"], ["alphaBetaToAbc", "역 클라크 변환 (αβ → abc)"],
    ["alphaBetaToDq", "파크 변환 (αβ → dq)"], ["dqToAlphaBeta", "역 파크 변환 (dq → αβ)"],
    ["multiply", "곱셈"], ["integrator", "적분기"], ["pi", "PI 제어기"], ["transferFunction", "전달함수"], ["dutyPwm", "듀티 입력 PWM"], ["carrier", "캐리어"], ["comparator", "비교기"], ["not", "NOT 게이트"], ["timedSwitch", "시간 스위치"], ["variableResistor", "가변저항"],
  ]) {
    assert.equal(entries.find(part => part.type === type)?.label, label);
    assert.equal(partLabel(type), label);
  }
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

test("a NOT of a continuous signal on a gate fails the run with the core diagnostic", async () => {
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
    assert.equal(card.message, "실행 실패 — invalidCircuit: NOT1: NOT1 drives Q2.g but inverts CMD.out: "
      + "a NOT driving a gate requires a PWM, comparator or digital PWM gate output");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("transfer function coefficients are typed as text and checked only by the core", async () => {
  const blank = await call("new");
  const sheet = await apply(blank, [{ op: "add", type: "transferFunction", grid: [0, 0] }]);
  const symbol = sheet.layout.symbols.find(item => item.id === "TF1");
  assert.deepEqual(symbol.arrays, ["numerator", "denominator", "initialState"]);
  assert.equal(symbol.meterMark.text, "TF");
  assert.deepEqual(symbol.arrays.map(name => PARAMETERS[name][0]),
    ["분자 계수 (s 내림차순)", "분모 계수 (s 내림차순)", "초기 상태 (비우면 0)"]);
  assert.deepEqual(symbol.arrays.map(name => arrayText(sheet.document.parts.TF1.parameters[name])),
    ["1", "0.0001, 1", ""]);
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
  const sheet = await apply(opened, [{ op: "add", type: "constant", grid: [2, 4] }]);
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
  const nearOutput = await apply(opened, [{ op: "add", type: "constant", grid: [0, 1] }]);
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
    version: 13,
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
  // The `difference2` signal wire runs from SUM2.out (352,64) to GAIN1.in (448,64).
  const target = wireTarget(sheet.layout, [400, 66], source);
  assert.deepEqual([target.netId, target.terminal], ["difference2", "SUM2.out"]);
  const op = connectOp(source, target);
  const check = await checkConnection(probe(sheet), op);
  assert.equal(check.ok, false);
  assert.match(check.message, /Cannot connect signal and electrical terminals/);
  assert.equal(wireHint({ source, target, mode: "drag" }, check), `연결할 수 없음 · ${check.message}`);
  // Releasing sends the same edit; the core refuses it with the same diagnostic and the sheet is kept.
  const released = await send("apply", { document: sheet.document, expectedRevision: sheet.revision, ops: [op] });
  assert.equal(released.ok, false);
  assert.equal(failureText(released.error), check.message);

  // A signal output onto another driven signal wire: the core's other rule, read the same way.
  const constant = wireSource(sheet.layout, { pin: "CONST1.out" });
  const driven = wireTarget(sheet.layout, [400, 64], constant);
  const twoOutputs = await checkConnection(probe(sheet), connectOp(constant, driven));
  assert.match(twoOutputs.message, /Signal net has multiple outputs/);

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
  assert.deepEqual(startRequest({ ...payload, file: path.join(drive, "rc.litzsim") }), { ...payload, directory: drive });
  const folder = path.join(drive, "work", "circuits");
  assert.equal(startRequest({ ...payload, file: path.join(folder, "rc.litzsim") }).directory, folder);
  assert.deepEqual(startRequest({ ...payload, directory: "." }), { ...payload, directory: "." });
});

test("waveform grids use 1-2-5 steps, and a custom step that would flood the plot is refused", () => {
  assert.equal(niceStep(1e-3, 10), 1e-4);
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
  resetPlotRanges(cache, [graph, other], graph.id);
  const afterDoubleClick = plotRanges(cache, graph, extremes).left;
  assert.deepEqual(afterDoubleClick, original);
  assert.notStrictEqual(afterDoubleClick, original);
  assert.strictEqual(plotRanges(cache, other, extremes).left, otherRange);
  resetPlotRanges(cache, [graph, other]);
  assert.notStrictEqual(plotRanges(cache, graph, extremes).left, afterDoubleClick);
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

test("the time axis takes typed times with property-panel prefixes and refuses a range it cannot show", () => {
  const full = [0, 1e-3];
  // Untouched fields arrive as the live numbers and pass unchanged; typed ones are parsed.
  assert.deepEqual(readTimeAxis({ from: 2e-4, to: 4e-4, step: null }, full), { range: [2e-4, 4e-4], step: null });
  assert.deepEqual(readTimeAxis({ from: "0.5m", to: 1e-3, step: "50u" }, full), { range: [5e-4, 1e-3], step: 50 * 1e-6 });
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

test("signal aliases belong to each graph and survive session restore and a new run (#370)", async () => {
  const original = addPlotSignal([], "VC_V", "V")[0];
  const first = renamePlotSignal(original, "  출력 전압  ");
  const second = renamePlotSignal(toggleSignalAxis(original), "커패시터");
  const storage = memoryStorage();
  await waveViewSession(storage).save({ graphs: [{ signals: [first] }, { signals: [second] }] });
  const restored = await waveViewSession(storage).restore();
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
    copyFileSync(`${root}examples/buck.litzsim`, file);
    const opened = await call("inspect", { file });
    assert.deepEqual((await call("runs", { file })).runs, []);
    const recording = { op: "setRecording", id: "L1", quantity: "current" };
    const sheet = await apply(opened, [{ ...recording, enabled: true }]);
    const disabled = await apply(sheet, [{ ...recording, enabled: false }]);
    assert.equal(disabled.document.parts.L1.record, undefined);
    assert.equal(disabled.revision, opened.revision);
    const started = await call("start", { file, document: sheet.document, expectedRevision: sheet.revision });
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
    assert.equal(measured.channels[1].to.row, run.rows - 1);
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
  // Polling the same failed run gives the same IDs; a new run drops the old run's cards.
  assert.deepEqual(editorNotices(null, { ...failed }, warning).map(card => card.id), ["start:r1", "fail:r1"]);
  assert.deepEqual(editorNotices(null, { runId: "r2", state: "running" }, warning), []);
  assert.deepEqual(editorNotices(null, null, null), []);
  assert.ok(editorNotices(first, failed, warning).every(card => card.id && card.message));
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
  for (const name of Object.keys(parts.DPWM1.parameters).filter(name => !CHOICES[name])) assert.ok(PARAMETERS[name], name);
  const edited = await apply({ document: opened.document, revision: opened.revision },
    [{ op: "setParameter", id: "DPWM1", key: "shadowLoad", value: "both" }]);
  assert.equal(edited.document.parts.DPWM1.parameters.shadowLoad, "both");
});

test("library groups fold one by one, a search opens every match, and folding never hides or adds a core part", async () => {
  const layout = await call("layout", { document: (await rc()).document });
  const all = libraryCategories(layout);
  const types = groups => groups.flatMap(group => group.parts.map(part => part.type));
  const control = groups => groups.find(group => group.id === "control");
  assert.deepEqual(all.map(group => [group.id, group.parts.length]), [
    ["sources", 3], ["passive", 5], ["switches", 3], ["control", 26], ["connections", 1], ["meters", 3],
  ]);
  assert.deepEqual(control(all).subgroups.map(group => [group.label, types([group])]), [
    ["센서", ["voltageSensor", "currentSensor"]],
    ["지령·신호원", ["constant", "step", "ramp"]],
    ["연산", ["sum", "gain", "multiply", "sin", "cos", "atan2"]],
    ["좌표 변환", ["abcToAlphaBeta", "alphaBetaToAbc", "alphaBetaToDq", "dqToAlphaBeta"]],
    ["제어기·블록", ["pi", "integrator", "transferFunction", "limiter", "sampler"]],
    ["PWM·변조·논리", ["pwm", "dutyPwm", "digitalPwm", "carrier", "comparator", "not"]],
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
  assert.equal(everything.length, 12);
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
    { libraryOpen: true, propertiesOpen: false, collapsedGroups: ["control"] });
  assert.deepEqual(viewSettings({ collapsedGroups: "control" }).collapsedGroups, []);

  const kept = new Map();
  const store = viewStore({ get: async key => kept.get(key), set: async (key, value) => { kept.set(key, value); } });
  assert.equal(await store.load(), null);
  const view = { libraryOpen: false, propertiesOpen: false, collapsedGroups: ["meters"] };
  assert.equal(await store.save(view), true);
  assert.deepEqual([...kept.keys()], [VIEW_KEY]);
  assert.deepEqual(await store.load(), view);
  // The view holds only panel and folding flags: nothing of the circuit reaches storage.
  assert.deepEqual(Object.keys(kept.get(VIEW_KEY)).sort(), ["collapsedGroups", "libraryOpen", "propertiesOpen"]);

  // Saves are applied in the order they were made, even when an earlier write is slower.
  const writes = [];
  const slow = viewStore({
    get: async () => undefined,
    set: (key, value) => new Promise(resolve => setTimeout(() => { writes.push(value.propertiesOpen); resolve(); }, value.propertiesOpen ? 20 : 0)),
  });
  await Promise.all([slow.save({ ...view, propertiesOpen: true }), slow.save(view)]);
  assert.deepEqual(writes, [true, false]);

  const failing = viewStore({ get: async () => { throw new Error("offline"); }, set: async () => { throw new Error("offline"); } });
  assert.equal(await failing.load(), null);
  assert.equal(await failing.save(view), false);
  assert.equal(await failing.save(view), false);
  // A Host that gives the screen no storage behaves the same way.
  const missing = viewStore(undefined);
  assert.equal(await missing.load(), null);
  assert.equal(await missing.save(view), false);
});

test("Ctrl+[ and Ctrl+] toggle the panels and are not part or clipboard shortcuts", () => {
  assert.equal(panelShortcut({ key: "[", ctrlKey: true }), "library");
  assert.equal(panelShortcut({ key: "]", ctrlKey: true }), "properties");
  assert.deepEqual(PANEL_SHORTCUTS, { library: "Ctrl+[", properties: "Ctrl+]" });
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

test("a storage reply that arrives after the user started working does not rearrange the editor", async () => {
  const remembered = { libraryOpen: true, propertiesOpen: false, collapsedGroups: ["meters"] };
  /** Storage whose read stays pending until `reply()`, like a slow Host. */
  function slowStorage() {
    let reply;
    const pending = new Promise(resolve => { reply = () => resolve(remembered); });
    const writes = [];
    return { storage: { get: () => pending, set: async (key, value) => { writes.push(value); } }, reply, writes };
  }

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
  assert.equal(session.view.propertiesOpen, true);
  assert.deepEqual(typing.writes, []);
  // The next change starts from what the user sees and is what gets remembered.
  assert.deepEqual(session.change(view => ({ collapsedGroups: toggleGroup(view.collapsedGroups, "control") })),
    { ...DEFAULT_VIEW, collapsedGroups: ["control"] });
  await new Promise(resolve => setTimeout(resolve, 5));
  assert.deepEqual(typing.writes, [{ libraryOpen: true, propertiesOpen: true, collapsedGroups: ["control"] }]);

  // A panel change made before the reply wins over it as well.
  const toggling = slowStorage();
  const changed = viewSession(toggling.storage);
  const dropped = changed.restore();
  changed.change(() => ({ libraryOpen: false }));
  toggling.reply();
  assert.equal(await dropped, null);
  assert.equal(changed.view.libraryOpen, false);
  assert.equal(changed.view.propertiesOpen, true);
});

// The Litzio screen channel as its contract describes it: a message reaches the other
// subscribed screens only, and a screen that subscribes later gets nothing of the past.
function screenChannels() {
  const screens = new Set();
  return function open() {
    const handlers = new Set();
    const screen = {
      post(message) {
        const json = JSON.stringify(message);
        if (Buffer.byteLength(json) > 4096) throw Object.assign(new Error("too large"), { code: "screen_channel_limit" });
        for (const other of screens) if (other !== handlers) for (const handler of other) handler(JSON.parse(json));
      },
      subscribe(handler) {
        handlers.add(handler);
        return () => handlers.delete(handler);
      },
    };
    screens.add(handlers);
    return screen;
  };
}

function memoryStorage() {
  const kept = new Map();
  return { kept, get: async key => kept.get(key), set: async (key, value) => { kept.set(key, structuredClone(value)); } };
}

async function finished(file, runId) {
  let status;
  do {
    status = await call("status", startRequest({ file, runId }));
    if (["running", "stopping"].includes(status.state)) await new Promise(resolve => setTimeout(resolve, 50));
  } while (["running", "stopping"].includes(status.state));
  return status;
}

test("screens: a finished run reaches the open waveform screen and a later run replaces it; an edited circuit marks the result old", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-screens-"));
  try {
    const file = path.join(folder, "rc.litzsim");
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const opened = await call("inspect", { file });
    const open = screenChannels();
    const storage = memoryStorage();
    const circuit = { storage, channel: open() };
    // The waveform screen is open beside the circuit (or in another window) before the run.
    const waveform = { session: resultSession(storage), channel: open(), revisions: new Map(), progress: [] };
    waveform.channel.subscribe(message => {
      const signal = readSignal(message);
      if (signal?.type === "result") waveform.session.receive(signal);
      if (signal?.type === "circuit") waveform.revisions.set(signal.file, signal.revision);
      if (signal?.type === "progress") waveform.progress.push(signal);
    });
    assert.equal(await waveform.session.restore(), null, "nothing ran yet");
    postSignal(circuit.channel, circuitSignal(file, opened.revision));

    const first = await call("start", { file, document: opened.document, expectedRevision: opened.revision });
    // `start` answers before the first progress report.
    assert.deepEqual(runSignal(file, first), { type: "progress", file, runId: first.runId, state: "running", progress: null });
    postSignal(circuit.channel, runSignal(file, first));
    assert.deepEqual(waveform.progress, [{ type: "progress", file, runId: first.runId, state: "running", progress: null }]);
    assert.equal(waveform.session.result, null, "a running run is not a result");
    const done = await finished(file, first.runId);
    assert.equal(done.state, "completed");
    assert.deepEqual(runSignal(file, done), { type: "result", file, runId: first.runId });
    assert.equal(await publishResult(circuit, runSignal(file, done)), true);
    assert.deepEqual(waveform.session.result, { file, runId: first.runId });
    assert.deepEqual(storage.kept.get(RESULT_KEY), { file, runId: first.runId });

    // The waveform screen reads the signalled run from the core and shows it.
    let { runs } = await call("runs", { file: waveform.session.result.file });
    let shown = runs.find(run => run.runId === defaultRun(runs, waveform.session.result.runId));
    assert.equal(shown.runId, first.runId);
    assert.deepEqual(resultStatus({ run: shown, circuitRevision: waveform.revisions.get(file), progress: null, now: 0 }), []);
    const graphs = [{ id: 1, signals: addPlotSignal([], shown.channels[0].name, shown.channels[0].unit), settings: {} }];

    // Editing the circuit after the run: the screen's working revision no longer matches the result.
    const edited = await apply(opened, [{ op: "setSimulation", key: "stopTime_s", value: opened.document.simulation.stopTime_s / 2 }]);
    postSignal(circuit.channel, circuitSignal(file, edited.revision));
    assert.deepEqual(resultStatus({ run: shown, circuitRevision: waveform.revisions.get(file), progress: null, now: 0 }),
      [{ tone: "warning", label: "이전 결과 · 회로가 바뀜" }]);

    // Running the edited circuit replaces the result; the graph keeps its signal and the mark goes away.
    const second = await call("start", { file, document: edited.document, expectedRevision: edited.revision });
    assert.deepEqual(resultStatus({
      run: shown, circuitRevision: edited.revision, now: 1000,
      progress: { ...runSignal(file, { ...second, simulatedTime: 0.25, stopTime: 1 }), at: 900 },
    }).map(item => item.label), ["실행 중 25%", "이전 결과 · 회로가 바뀜"]);
    await publishResult(circuit, runSignal(file, await finished(file, second.runId)));
    assert.deepEqual(waveform.session.result, { file, runId: second.runId });
    ({ runs } = await call("runs", { file }));
    const previous = shown;
    shown = runs.find(run => run.runId === defaultRun(runs, waveform.session.result.runId));
    assert.equal(shown.runId, second.runId);
    assert.equal(shown.revision, edited.revision);
    assert.equal(keepSignals(graphs, shown.channels)[0], graphs[0], "same signal names stay on their graphs");
    assert.deepEqual(keepView([0, previous.timeRange[1] / 4], previous.timeRange, shown.timeRange), [0, previous.timeRange[1] / 4]);
    assert.deepEqual(resultStatus({ run: shown, circuitRevision: waveform.revisions.get(file), progress: null, now: 0 }), []);
    // The older run can still be picked from the history and is marked as older than the circuit.
    assert.equal(resultStatus({ run: previous, circuitRevision: edited.revision, progress: null, now: 0 })[0].tone, "warning");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("screens: of two circuits the last finished run is shown, and a waveform screen opened afterwards reads it from storage", async () => {
  const open = screenChannels();
  const storage = memoryStorage();
  const [a, b] = [{ storage, channel: open() }, { storage, channel: open() }];
  const early = resultSession(storage);
  open().subscribe(message => early.receive(readSignal(message)));
  await publishResult(a, { file: "C:\\work\\buck.litzsim", runId: "20261207-101500" });
  await publishResult(b, { file: "C:\\work\\pfc.litzsim", runId: "20261207-101502" });
  assert.deepEqual(early.result, { file: "C:\\work\\pfc.litzsim", runId: "20261207-101502" });
  assert.equal(fileName(early.result.file), "pfc.litzsim");

  // Opened after both runs (or moved to another window, which mounts it anew): the channel
  // replays nothing, so the screen reads the last result itself.
  const late = resultSession(storage);
  const heard = [];
  open().subscribe(message => heard.push(message));
  assert.deepEqual(heard, []);
  assert.equal(late.result, null);
  assert.deepEqual(await late.restore(), early.result);
  assert.deepEqual(late.result, early.result);

  // A run that finishes while the storage read is pending is newer than the reply.
  let reply;
  const slow = resultSession({ get: () => new Promise(resolve => { reply = resolve; }) });
  const pending = slow.restore();
  slow.receive(readSignal({ type: "result", file: "C:\\work\\buck.litzsim", runId: "20261207-101530" }));
  reply({ file: "C:\\work\\pfc.litzsim", runId: "20261207-101502" });
  assert.equal((await pending).runId, "20261207-101530");
  assert.equal(slow.result.runId, "20261207-101530");

  // Storage that fails, is missing or holds something else leaves an empty screen, never a broken one.
  for (const broken of [undefined, { get: async () => { throw new Error("offline"); } }, { get: async () => "old" },
    { get: async () => ({ file: 7, runId: "x" }) }, { get: async () => null }]) {
    const session = resultSession(broken);
    assert.equal(await session.restore(), null);
    assert.equal(session.result, null);
  }
  // Neither side of publishing stops the other: the signal goes out without storage, the result is stored without a channel.
  const pointer = { file: "C:\\work\\buck.litzsim", runId: "20261207-101600" };
  const listener = resultSession(undefined);
  const lone = open();
  open().subscribe(message => listener.receive(readSignal(message)));
  assert.equal(await publishResult({ storage: { set: async () => { throw new Error("full"); } }, channel: lone }, pointer), false);
  assert.deepEqual(listener.result, pointer);
  const kept = memoryStorage();
  assert.equal(await publishResult({ storage: kept, channel: { post() { throw new Error("closed"); } } }, pointer), true);
  assert.equal(await publishResult({ storage: kept, channel: undefined }, { ...pointer, runId: "20261207-101601" }), true);
  assert.equal(kept.kept.get(RESULT_KEY).runId, "20261207-101601");
  assert.equal(await publishResult({ storage: kept, channel: lone }, { runId: "no file" }), false);
});

test("screens: a waveform screen that mounts while the result is still being stored ends on the new result", async () => {
  const open = screenChannels();
  const storage = memoryStorage();
  const [a, b] = [{ file: "C:\\work\\rc.litzsim", runId: "20261207-101500" }, { file: "C:\\work\\rc.litzsim", runId: "20261207-101502" }];
  const circuit = { storage, channel: open() };
  await publishResult(circuit, a);

  // The Host answers the storage write late. Meanwhile the open waveform screen is moved to
  // another window: its subscription ends and a new one starts, which reads the storage.
  let finish;
  const held = { get: storage.get, set: async (key, value) => { await new Promise(resolve => { finish = resolve; }); return storage.set(key, value); } };
  const first = resultSession(held);
  const close = open().subscribe(message => first.receive(readSignal(message)));
  const publishing = publishResult({ storage: held, channel: circuit.channel }, b);
  await new Promise(resolve => setImmediate(resolve));
  close();
  const moved = resultSession(held);
  open().subscribe(message => moved.receive(readSignal(message)));
  assert.deepEqual(await moved.restore(), a);
  finish();
  assert.equal(await publishing, true);
  assert.deepEqual(moved.result, b);
  assert.deepEqual(storage.kept.get(RESULT_KEY), b);

  // A storage that never answers does not keep the open screens waiting for ever.
  const patient = resultSession(undefined);
  const stop = open().subscribe(message => patient.receive(readSignal(message)));
  assert.equal(await publishResult({ storage: { set: () => new Promise(() => {}) }, channel: circuit.channel }, a, 20), false);
  assert.deepEqual(patient.result, a);
  stop();

  // Results published one after another are stored and signalled in that order, however long each write takes.
  const order = [];
  const waits = [];
  const uneven = { set: (key, value) => new Promise(resolve => { waits.push(() => { order.push(`set ${value.runId}`); resolve(); }); }) };
  const heard = open();
  heard.subscribe(message => order.push(`post ${message.runId}`));
  const both = [publishResult({ storage: uneven, channel: circuit.channel }, a), publishResult({ storage: uneven, channel: circuit.channel }, b)];
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(waits.length, 1);
  waits[0]();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(waits.length, 2);
  waits[1]();
  await Promise.all(both);
  assert.deepEqual(order, ["set 20261207-101500", "post 20261207-101500", "set 20261207-101502", "post 20261207-101502"]);
});

test("screens: a result whose storage write arrives late does not replace the newer result", async () => {
  const open = screenChannels();
  const [a, b] = [{ file: "C:/work/rc.litzsim", runId: "20261207-101500" }, { file: "C:/work/rc.litzsim", runId: "20261207-101502" }];
  // The Host storage applies writes in the order they arrive; the first one is held on its way there.
  const kept = new Map();
  const arrivals = [];
  let release;
  const storage = {
    get: async key => kept.get(key),
    async set(key, value) {
      if (!release) await new Promise(resolve => { release = resolve; });
      arrivals.push(value.runId);
      kept.set(key, structuredClone(value));
    },
  };
  const circuit = { storage, channel: open() };
  const shown = resultSession(storage);
  const heard = [];
  open().subscribe(message => { heard.push(message.runId); shown.receive(readSignal(message)); });

  // Both results reach the open screen after the wait, in the order they were published,
  // while the first write is still on its way.
  const publications = [publishResult(circuit, a, 20), publishResult(circuit, b, 20)];
  assert.deepEqual(await Promise.all(publications), [false, false]);
  assert.deepEqual(heard, [a.runId, b.runId]);
  assert.deepEqual(shown.result, b);
  // The newer write has not overtaken the held one.
  assert.deepEqual(arrivals, []);
  release();
  while (arrivals.length < 2) await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(arrivals, [a.runId, b.runId]);
  // Moved to another window after the late write arrived: the screen restores the newer result.
  const moved = resultSession(storage);
  assert.deepEqual(await moved.restore(), b);

  // A third result published after all that is stored and signalled as usual.
  const c = { ...b, runId: "20261207-101504" };
  assert.equal(await publishResult(circuit, c, 20), true);
  assert.deepEqual(kept.get(RESULT_KEY), c);
  assert.deepEqual(shown.result, c);
});

test("screens: a result signalled late leaves the state of another run in place", () => {
  const [a, b] = [{ file: "C:/work/rc.litzsim", runId: "20261207-101500" }, { file: "C:/work/rc.litzsim", runId: "20261207-101502" }];
  const failed = { type: "progress", ...b, state: "failed", progress: null, at: 1000 };
  // Run B failed while the result of run A was still being stored: A is shown, B stays marked as failed.
  assert.equal(progressAfterResult(failed, { type: "result", ...a }), failed);
  assert.equal(resultStatus({ run: null, circuitRevision: null, progress: progressAfterResult(failed, a), now: 9000 })[0].label, "실행 실패 · 이전 결과 표시");
  // The run's own result ends its progress; so does a waveform file the user opened.
  const running = { type: "progress", ...b, state: "running", progress: 0.9, at: 1000 };
  assert.equal(progressAfterResult(running, { type: "result", ...b }), null);
  assert.equal(progressAfterResult(running, { type: "result", file: "c:" + String.fromCharCode(92) + "WORK" + String.fromCharCode(92) + "rc.litzsim", runId: b.runId }), null);
  assert.equal(progressAfterResult(running, { type: "result", ...b, file: "C:/other/rc.litzsim" }), running);
  assert.equal(progressAfterResult(failed, { type: "result", waveFile: "C:/work/out.litzwave" }), null);
  assert.equal(progressAfterResult(failed, { type: "result", waveFile: "C:/work/out.litzwave", replay: true }), failed);
  assert.equal(progressAfterResult(null, { type: "result", ...a }), null);
  assert.equal(progressAfterResult(failed, { type: "other" }), failed);
});

test("screens: a waveform screen that mounts while the storage does not answer gets the newest result from the circuit screen", async () => {
  const open = screenChannels();
  const file = "C:/work/rc.litzsim";
  const stale = { file, runId: "20261207-090000" };
  const kept = new Map([[RESULT_KEY, stale]]);
  // From here on the Host answers no write; reads still work and return what was stored before.
  const storage = { get: async key => kept.get(key), set: () => new Promise(() => {}) };
  const circuit = { storage, channel: open() };
  const results = resultPublisher(circuit, 20);
  circuit.channel.subscribe(message => { if (readSignal(message)?.type === "hello") results.replay(); });
  const shown = resultSession(storage);
  open().subscribe(message => shown.receive(readSignal(message)));
  const done = runId => ({ runId, state: "completed" });
  for (const runId of ["20261207-090100", "20261207-090200", "20261207-090300"]) assert.equal(await results.report(file, done(runId)), false);
  const newest = { file, runId: "20261207-090300" };
  assert.ok(sameResult(shown.result, newest));
  assert.deepEqual(kept.get(RESULT_KEY), stale);

  // Moved to another window: the screen mounts anew, asks the circuit screens and reads the storage.
  const moved = resultSession(storage);
  const screen = open();
  screen.subscribe(message => moved.receive(readSignal(message)));
  const mounted = moved.restore(20);
  postSignal(screen, HELLO_SIGNAL);
  await mounted;
  assert.ok(sameResult(moved.result, newest), JSON.stringify(moved.result));
  assert.equal(moved.opens, 1);
  // The screen that was open all along heard the answer too and has nothing to read again.
  assert.equal(shown.opens, 3);

  // The answer may come before the publication's own signal (it still waits for the storage): that is one result, read once.
  const early = resultSession(storage);
  const early2 = open();
  early2.subscribe(message => early.receive(readSignal(message)));
  const publishing = results.publish({ waveFile: "C:/work/out.litzwave" });
  postSignal(early2, HELLO_SIGNAL);
  assert.equal(early.result.waveFile, "C:/work/out.litzwave");
  await publishing;
  assert.equal(early.opens, 1);
  // The same file opened again is a later publication and is read again.
  await results.publish({ waveFile: "C:/work/out.litzwave" });
  assert.equal(early.opens, 2);
});

test("screens: of a circuit screen's answer and the stored result a mounting waveform screen shows the later one", async () => {
  const open = screenChannels();
  const storage = memoryStorage();
  const mount = async (wait = 20) => {
    const session = resultSession(storage);
    const screen = open();
    const heard = [];
    screen.subscribe(message => { heard.push(message); session.receive(readSignal(message)); });
    const pending = session.restore(wait);
    postSignal(screen, HELLO_SIGNAL);
    const restored = await pending;
    return { session, heard, restored };
  };
  const answering = (publisher, channel) => channel.subscribe(message => { if (readSignal(message)?.type === "hello") publisher.replay(); });

  // No circuit screen is open: the stored result is shown after the short wait for answers.
  const first = resultPublisher({ storage, channel: open() });
  await first.publish({ file: "C:/work/a/rc.litzsim", runId: "20261207-100000" });
  const alone = await mount();
  assert.equal(alone.restored.runId, "20261207-100000");
  assert.deepEqual(alone.heard, []);

  // An open circuit screen that published nothing has no answer; nor does one without a channel break.
  const silent = open();
  answering(resultPublisher({ storage, channel: silent }), silent);
  assert.equal(resultPublisher({ storage, channel: undefined }).replay(), false);
  assert.equal((await mount()).session.result.runId, "20261207-100000");

  // A circuit screen that published earlier answers, but another screen, closed since, stored a later result.
  const olderChannel = open();
  const older = resultPublisher({ storage, channel: olderChannel });
  answering(older, olderChannel);
  await older.publish({ file: "C:/work/a/rc.litzsim", runId: "20261207-100100" });
  await new Promise(resolve => setTimeout(resolve, 2));
  await resultPublisher({ storage, channel: open() }).publish({ file: "C:/work/b/buck.litzsim", runId: "20261207-100200" });
  const both = await mount();
  assert.equal(both.heard.length, 1);
  assert.equal(both.heard[0].replay, true);
  assert.equal(both.session.result.runId, "20261207-100200");
  assert.equal(both.session.opens, 1);

  // The storage answers first with an older result: it is not shown before the circuit screen's answer.

  const slowAnswer = resultSession({ get: () => Promise.resolve({ file: "C:/work/a/rc.litzsim", runId: "20261207-090000", at: 5 }) });
  const pending = slowAnswer.restore(40);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(slowAnswer.result, null);
  slowAnswer.receive(readSignal({ type: "result", replay: true, file: "C:/work/a/rc.litzsim", runId: "20261207-100100", at: 9 }));
  assert.equal((await pending).runId, "20261207-100100");
  assert.equal(slowAnswer.result.runId, "20261207-100100");
  assert.equal(slowAnswer.opens, 1);
  // A late answer that is older than what the screen shows, or the same, changes nothing; a result stored without a time is the oldest.
  assert.equal(slowAnswer.receive(readSignal({ type: "result", replay: true, file: "C:/work/a/rc.litzsim", runId: "20261207-090000", at: 5 })), null);
  assert.equal(slowAnswer.receive(readSignal({ type: "result", replay: true, file: "C:/work/a/rc.litzsim", runId: "20261207-100100", at: 9 })), null);
  assert.equal(slowAnswer.opens, 1);
  assert.deepEqual(resultPointer({ file: "f", runId: "r", at: "soon" }), { file: "f", runId: "r" });
  assert.deepEqual(readSignal({ type: "result", waveFile: "w", at: 3, replay: "yes" }), { type: "result", waveFile: "w", at: 3 });

});

test("screens: remount only applies the newest result before looking up channels and saving the view", async () => {
  const a = { file: "C:/work/a.litzsim", runId: "a", at: 10 };
  const b = { file: "C:/work/b.litzsim", runId: "b", at: 11 };
  const channels = { a: [{ name: "VOLD_V", unit: "V" }], b: [{ name: "VC_V", unit: "V" }] };
  let graphs = [{ id: 1, signals: addPlotSignal([], "VC_V", "V"), settings: {} }];
  const lookedUp = [];
  const saved = memoryStorage();
  const view = waveViewSession(saved);
  await view.restore();
  let answer;
  const session = resultSession({ get: () => new Promise(resolve => { answer = resolve; }) });
  const apply = async result => {
    if (!result) return;
    lookedUp.push(result.runId);
    graphs = keepSignals(graphs, channels[result.runId]);
    await view.save({ graphs });
  };

  const mounted = session.restore();
  await apply(session.receive({ type: "result", ...a, replay: true }));
  answer(b);
  await apply(await mounted);
  assert.deepEqual({ lookedUp, signals: saved.kept.get(WAVE_VIEW_KEY).graphs[0].signals.map(signal => signal.name) },
    { lookedUp: ["b"], signals: ["VC_V"] });
});

test("screens: same-millisecond circuit publications follow successful storage order (#356)", async t => {
  t.mock.method(Date, "now", () => 100);
  const open = screenChannels();
  const storage = memoryStorage();
  // Independent circuit screens have distinct storage adapters.
  const a = resultPublisher({ storage: { ...storage }, channel: open() });
  const b = resultPublisher({ storage: { ...storage }, channel: open() });
  const accepted = [];
  const shown = resultSession(storage, pointer => accepted.push(pointer.runId));
  open().subscribe(message => shown.receive(readSignal(message)));
  await shown.restore(0);

  const late = resultSession({ get: async () => delayedRead });
  let finishRead;
  const delayedRead = new Promise(resolve => { finishRead = resolve; });
  open().subscribe(message => late.receive(readSignal(message)));
  const restoring = late.restore(0);
  const done = runId => ({ runId, state: "completed" });
  assert.equal(await a.report("z-a/A.litzsim", done("a")), true);
  const stale = storage.kept.get(RESULT_KEY);
  assert.equal(await b.report("a-b/B.litzsim", done("b")), true);
  await restoring;
  finishRead(stale);
  await new Promise(resolve => setImmediate(resolve));
  a.replay();
  b.replay();
  const reopened = resultSession(storage);
  open().subscribe(message => reopened.receive(readSignal(message)));
  const mounting = reopened.restore(0);
  b.replay();
  a.replay();
  const saved = storage.kept.get(RESULT_KEY);
  assert.equal(saved.at, stale.at);
  assert.deepEqual(await mounting, saved);
  assert.deepEqual([shown.result, late.result], [saved, saved]);
  assert.deepEqual(accepted, ["a", "b"]);
  assert.equal(reopened.opens, 1);
});

test("screens: the stored pointer wins an equal timestamp and older live notifications cannot roll it back", async () => {
  const a = { file: "C:/work/z.litzsim", runId: "a", at: 10 };
  const b = { file: "C:/work/a.litzsim", runId: "b", at: 10 };
  const session = resultSession({ get: async () => b });
  const mounted = session.restore(20);
  session.receive({ type: "result", ...a, replay: true });
  session.receive({ type: "result", ...b, replay: true });
  await mounted;
  const selected = session.result;
  const reads = session.opens;
  const older = session.receive({ type: "result", ...a, at: 9 });
  const tied = session.receive({ type: "result", ...a });
  const repeated = session.receive({ type: "result", ...b });
  assert.deepEqual({ selected, older, tied, repeated, result: session.result, reads: session.opens },
    { selected: b, older: null, tied: null, repeated: null, result: b, reads: 1 });
  assert.equal(reads, 1);
});

test("screens: a mount finishes without storage and a greater late pointer is applied once", async () => {
  const a = { waveFile: "C:/work/old.litzwave", at: 10 };
  const b = { file: "C:/work/b.litzsim", runId: "b", at: 11 };
  const failed = { ...b, runId: "failed", state: "failed" };
  let progress = failed;
  let reply;
  const accepted = [];
  const session = resultSession({ get: () => new Promise(resolve => { reply = resolve; }) }, (pointer, opens, opened) => {
    accepted.push({ pointer, opens });
    progress = progressAfterResult(progress, pointer, opened);
  });
  const mounted = session.restore(20);
  assert.equal(session.receive({ type: "result", ...a, replay: true }), null);
  assert.deepEqual(await mounted, a);
  assert.equal(progress, failed);
  reply(b);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(accepted, [{ pointer: a, opens: 1 }, { pointer: b, opens: 2 }]);
  assert.equal(progress, failed);
  const opened = { ...a, at: b.at };
  assert.deepEqual(session.receive({ type: "result", ...opened }), opened);
  assert.equal(progress, null);
  assert.equal(session.receive({ type: "result", ...opened, replay: true }), null);
  assert.equal(session.opens, 3);
});

test("screens: runs of two circuits in different folders are both delivered when their run IDs are equal", async () => {
  const open = screenChannels();
  const storage = memoryStorage();
  const circuit = { storage, channel: open() };
  const heard = [];
  open().subscribe(message => heard.push(readSignal(message)));
  const { report } = resultPublisher(circuit);
  // Run IDs are the admission second, unique only inside one circuit folder.
  const done = { runId: "20261207-091232", state: "completed" };
  const [rc, buck] = ["C:\\work\\a\\rc.litzsim", "C:\\work\\b\\buck.litzsim"];
  assert.equal(await report(rc, { ...done, state: "running", simulatedTime: 1, stopTime: 2 }), true);
  assert.equal(await report(rc, done), true);
  // The same completed state polled or rendered again is not published twice.
  assert.equal(await report(rc, { ...done }), false);
  assert.equal(await report(buck, done), true);
  const delivered = heard.filter(signal => signal.type === "result");
  assert.deepEqual(delivered.map(({ at, ...signal }) => signal), [
    { type: "result", file: rc, runId: done.runId, stored: true }, { type: "result", file: buck, runId: done.runId, stored: true },
  ]);
  // Each publication is later than the one before it, also within one millisecond.
  assert.ok(delivered[0].at > 0 && delivered[1].at > delivered[0].at);
  assert.deepEqual(storage.kept.get(RESULT_KEY), { file: buck, runId: done.runId, at: delivered[1].at });
  assert.equal(await report(buck, done), false);
  assert.equal(await report(null, done), false);
});

test("screens: opening the same waveform file again is a new lookup", async () => {
  const open = screenChannels();
  const storage = memoryStorage();
  const circuit = { storage, channel: open() };
  const session = resultSession(storage);
  open().subscribe(message => session.receive(readSignal(message)));
  assert.equal(session.opens, 0);
  await publishResult(circuit, { waveFile: "C:\\work\\out.litzwave" });
  assert.equal(session.opens, 1);
  // The file may have been replaced since: the screen reads it again, not its earlier answer.
  await publishResult(circuit, { waveFile: "C:\\work\\out.litzwave" });
  assert.equal(session.opens, 2);
  assert.deepEqual(session.result, { waveFile: "C:\\work\\out.litzwave" });
  const late = resultSession(storage);
  await late.restore();
  assert.equal(late.opens, 1);
  assert.equal(late.receive({ type: "other" }), null);
  assert.equal(late.opens, 1);
});

test("screens: signals are checked before use and a progress report expires", () => {
  assert.equal(readSignal(null), null);
  assert.equal(readSignal("result"), null);
  assert.equal(readSignal({ type: "result", file: "", runId: "r" }), null);
  assert.equal(readSignal({ type: "progress", file: "f", runId: "r", state: "paused" }), null);
  assert.equal(readSignal({ type: "circuit", file: "f" }), null);
  assert.equal(readSignal({ type: "other" }), null);
  assert.deepEqual(readSignal({ type: "hello", extra: 1 }), HELLO_SIGNAL);
  assert.deepEqual(readSignal({ type: "result", waveFile: "C:\\out\\a.litzwave", runId: "ignored" }), { type: "result", waveFile: "C:\\out\\a.litzwave" });
  assert.deepEqual(readSignal({ type: "progress", file: "f", runId: "r", state: "running", progress: 7, more: true }),
    { type: "progress", file: "f", runId: "r", state: "running", progress: 1 });
  assert.equal(runSignal(null, { runId: "r", state: "completed" }), null);
  assert.equal(runSignal("f", null), null);
  assert.equal(circuitSignal("f", undefined), null);
  assert.equal(postSignal(undefined, HELLO_SIGNAL), false);
  assert.equal(postSignal({ post() {} }, null), false);
  // Every signal fits the channel's 4 KiB limit with a long Windows path.
  const long = `C:\\${"folder\\".repeat(36)}circuit.litzsim`;
  for (const signal of [runSignal(long, { runId: "20261207-101500-12", state: "running", simulatedTime: 1, stopTime: 3 }),
    runSignal(long, { runId: "20261207-101500-12", state: "completed" }), circuitSignal(long, "f".repeat(64))]) {
    assert.ok(Buffer.byteLength(JSON.stringify(signal)) < 1024);
  }

  assert.equal(sameResult({ file: "C:\\a\\B.litzsim", runId: "1" }, { file: "c:/a/b.litzsim", runId: "1" }), true);
  assert.equal(sameResult({ file: "C:\\a\\B.litzsim", runId: "1" }, { file: "c:/a/b.litzsim", runId: "2" }), false);
  assert.equal(sameResult({ waveFile: "a" }, { file: "a", runId: "1" }), false);
  assert.equal(resultPointer({ waveFile: "" }), null);

  const running = { type: "progress", file: "f", runId: "r", state: "running", progress: 0.5, at: 1000 };
  assert.deepEqual(resultStatus({ run: null, circuitRevision: null, progress: running, now: 1200 }), [{ tone: "progress", label: "실행 중 50%" }]);
  // The circuit screen closed mid-run: no more reports, so the header stops claiming progress.
  assert.deepEqual(resultStatus({ run: null, circuitRevision: null, progress: running, now: 1000 + PROGRESS_EXPIRES_MS }), []);
  assert.deepEqual(resultStatus({ run: null, circuitRevision: null, progress: { ...running, state: "stopping" }, now: 1200 }), [{ tone: "progress", label: "중지하는 중" }]);
  assert.equal(resultStatus({ run: null, circuitRevision: null, progress: { ...running, state: "failed" }, now: 9e9 })[0].tone, "error");
  assert.deepEqual(resultStatus({ run: null, circuitRevision: null, progress: { ...running, state: "canceled" }, now: 1200 }), []);
  // Without a known circuit revision (a waveform file, an unreadable circuit) nothing is called old.
  assert.deepEqual(resultStatus({ run: { revision: "a" }, circuitRevision: null, progress: null, now: 0 }), []);
  assert.deepEqual(resultStatus({ run: { runId: "file" }, circuitRevision: "b", progress: null, now: 0 }), []);
});

test("file association: the manifest hands both file types to the circuit screen, which opens a circuit once or relays a waveform file", async () => {
  const manifest = JSON.parse(readFileSync(`${root}plugin/litzio-plugin.json`, "utf8"));
  assert.match(manifest.description, /SDK 0\.34\.0 이상/);
  assert.deepEqual(manifest.screens.map(screen => screen.id), [WAVEFORM_SCREEN]);
  // Every screen entry and what it imports is packaged.
  const packaged = readFileSync(`${root}xtask/src/main.rs`, "utf8");
  for (const entry of [manifest.screen, ...manifest.screens.map(screen => screen.entry)]) {
    assert.ok(existsSync(`${root}plugin/${entry}`), entry);
    const pending = [entry];
    for (const source of pending) {
      assert.ok(packaged.includes(`"${source}"`), `cargo xtask plugin copies ${source}`);
      for (const [, imported] of readFileSync(`${root}plugin/${source}`, "utf8").matchAll(/from "\.\/([^"]+)"/g)) {
        if (!pending.includes(imported)) pending.push(imported);
      }
    }
  }
  assert.deepEqual(manifest.fileActions.map(({ id, extensions, openByDefault, screenId }) => [id, extensions, openByDefault, screenId]), [
    [FILE_ACTIONS.circuit, [".litzsim"], true, undefined],
    [FILE_ACTIONS.waveform, [".litzwave"], true, undefined],
  ]);

  const circuit = { request: 3, actionId: FILE_ACTIONS.circuit, path: "C:\\work\\buck.litzsim" };
  assert.deepEqual(fileOpenRequest(circuit, null), { kind: "circuit", path: circuit.path });
  // A re-render with the same prop does nothing; choosing the same file again is a new request.
  assert.equal(fileOpenRequest(circuit, 3), null);
  assert.deepEqual(fileOpenRequest({ ...circuit, request: 4 }, 3), { kind: "circuit", path: circuit.path });
  assert.deepEqual(fileOpenRequest({ request: 5, actionId: FILE_ACTIONS.waveform, path: "C:\\work\\out.litzwave" }, 4),
    { kind: "waveform", path: "C:\\work\\out.litzwave" });
  assert.equal(fileOpenRequest(undefined, null), null);
  assert.equal(fileOpenRequest({ request: 6, actionId: "other", path: "C:\\work\\a.txt" }, null), null);
  assert.equal(fileOpenRequest({ request: 6, actionId: FILE_ACTIONS.circuit }, null), null);
  // The circuit already open keeps its working copy: Litzio and the picker may spell its path differently.
  assert.equal(sameFile("C:\\Work\\Buck.litzsim", "c:/work/buck.litzsim"), true);
  assert.equal(sameFile("C:\\work\\buck.litzsim", "C:\\work\\buck2.litzsim"), false);
  assert.equal(sameFile(null, "C:\\work\\buck.litzsim"), false);

  // A waveform file opened from the explorer is the stored last result and the signal, like a finished run.
  const open = screenChannels();
  const storage = memoryStorage();
  const shown = resultSession(storage);
  open().subscribe(message => shown.receive(readSignal(message)));
  await publishResult({ storage, channel: open() }, { waveFile: "C:\\work\\out.litzwave" });
  assert.deepEqual(shown.result, { waveFile: "C:\\work\\out.litzwave" });
  assert.deepEqual(await resultSession(storage).restore(), { waveFile: "C:\\work\\out.litzwave" });

  const call = coreCall(async () => ({ ok: false, error: { code: "ioError", message: "missing", hint: "check" } }));
  await assert.rejects(call("waveInfo", {}), failure => failure.code === "ioError" && failure.message === "missing" && failure.hint === "check");
});

test("a waveform file is read by the same core view and measurement as the run it came from", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-wavefile-"));
  try {
    const file = path.join(folder, "rc.litzsim");
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const opened = await call("inspect", { file });
    const started = await call("start", { file, document: opened.document, expectedRevision: opened.revision });
    assert.equal((await finished(file, started.runId)).state, "completed");
    const [run] = (await call("runs", { file })).runs;
    const waveFile = path.join(folder, "copy of result.litzwave");
    copyFileSync(path.join(folder, "runs", run.runId, "result.litzwave"), waveFile);

    const info = await call("waveInfo", { waveFile });
    assert.deepEqual([info.rows, info.timeRange, info.channels], [run.rows, run.timeRange, run.channels]);
    const channels = run.channels.map(channel => channel.name);
    const view = { channels, from_s: run.timeRange[0], to_s: run.timeRange[1] };
    // The Host passes a waveform-file request unchanged and names the folder for a run request.
    assert.deepEqual(startRequest({ waveFile, ...view }), { waveFile, ...view });
    assert.deepEqual(await call("wave", startRequest({ waveFile, ...view, pixels: 300 })),
      await call("wave", startRequest({ file, runId: run.runId, ...view, pixels: 300 })));
    assert.deepEqual(await call("measure", startRequest({ waveFile, ...view })),
      await call("measure", startRequest({ file, runId: run.runId, ...view })));

    assert.equal((await send("waveInfo", { waveFile: path.join(folder, "missing.litzwave") })).error.code, "ioError");
    assert.equal((await send("wave", { waveFile: path.join(folder, "missing.litzwave"), ...view, pixels: 10 })).error.code, "ioError");
    assert.equal((await send("wave", { waveFile, runId: run.runId, ...view, pixels: 10 })).error.code, "invalidRequest");
    assert.equal((await send("waveInfo", { waveFile: file })).ok, false, "a circuit file is not a waveform");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("the waveform view is remembered across mounts, sanitized, and a late reply does not rearrange a window in use", async () => {
  const axis = { auto: true, min: null, max: null, step: null };
  const empty = { graphs: [], view: null, full: null, timeStep: null, showEachTimeAxis: false, cursorsOn: false, cursor: null };
  assert.deepEqual(waveViewSettings(undefined), empty);
  assert.deepEqual(waveViewSettings("broken"), empty);
  assert.deepEqual(waveViewSettings({ graphs: "x", view: [1, 0], full: [0, 1], timeStep: -1, showEachTimeAxis: "true", cursorsOn: true }), empty);
  const stored = waveViewSettings({
    graphs: [
      { id: 9, signals: [{ name: "VC_V", unit: "V", axis: "right", color: "red" }, { name: "VC_V" }, { name: 3 }, null],
        settings: { major: false, minor: true, left: { auto: false, min: 0, max: 5, step: 1 }, right: { auto: false, min: 5, max: 5 } } },
      null,
      { signals: [{ name: "L1_A", unit: "A" }, { name: "VREF", unit: "V", color: TRACE_COLORS[0] }] },
    ],
    view: [0.001, 0.002], full: [0, 0.01], timeStep: 0.0005, showEachTimeAxis: true, cursorsOn: true, cursor: [0.0012, 0.0018],
  });
  assert.deepEqual(stored, {
    graphs: [
      { signals: [{ name: "VC_V", unit: "V", axis: "right", color: TRACE_COLORS[0] }],
        settings: { major: false, minor: true, left: { auto: false, min: 0, max: 5, step: 1 }, right: axis } },
      { signals: [{ name: "L1_A", unit: "A", axis: "left", color: TRACE_COLORS[1] },
        { name: "VREF", unit: "V", axis: "left", color: TRACE_COLORS[0] }], settings: { major: true, minor: false, left: axis, right: axis } },
    ],
    view: [0.001, 0.002], full: [0, 0.01], timeStep: 0.0005, showEachTimeAxis: true, cursorsOn: true, cursor: [0.0012, 0.0018],
  });
  assert.equal(waveViewSettings({ graphs: Array.from({ length: 40 }, () => ({})) }).graphs.length, 16);

  // Moved to another window: the new mount gets the graphs and the zoomed range back.
  const storage = memoryStorage();
  const first = waveViewSession(storage);
  assert.equal(await first.restore(), null);
  assert.equal(await first.save(stored), true);
  assert.deepEqual([...storage.kept.keys()], [WAVE_VIEW_KEY]);
  const moved = waveViewSession(storage);
  const again = await moved.restore();
  assert.deepEqual(again, stored);
  // The remembered range follows the rule of a new run: kept where the result has rows.
  assert.deepEqual(keepView(again.view, again.full, [0, 0.0015]), [0.001, 0.0015]);
  assert.deepEqual(keepSignals(again.graphs, [{ name: "L1_A" }]).map(graph => graph.signals.length), [0, 1]);

  // The user already added a graph while the storage was slow: the reply is dropped and not overwritten by defaults.
  let reply;
  const writes = [];
  const session = waveViewSession({ get: () => new Promise(resolve => { reply = resolve; }), set: async (key, value) => { writes.push(value); } });
  const late = session.restore();
  session.touch();
  reply(stored);
  assert.equal(await late, null);
  assert.deepEqual(writes, []);
  const failing = waveViewSession({ get: async () => { throw new Error("offline"); }, set: async () => { throw new Error("offline"); } });
  assert.equal(await failing.restore(), null);
  assert.equal(await failing.save(stored), false);
});
