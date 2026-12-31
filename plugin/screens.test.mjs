// Run after `cargo build --release`: node --test "plugin/*.test.mjs"
import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, symlinkSync, unlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { EXAMPLES_REQUEST_KEY, EXAMPLES_REQUEST_MS, circuitTab, openExamples, startTab, watchExamplesRequests, waveformTab, fileCommands, runCommands, saveCircuit } from "./editor-commands.js";
import { startRequest, waveformOpens } from "./host.mjs";
import { TRACE_COLORS, recordingDetail, addPlotSignal, chooseWaveformRun, waveformChoices, defaultRun, keepSignals, keepView, outdatedList, unseenResult } from "./plot.js";
import { copyBlockReason, waveImageLayout } from "./wave-image.js";
import {
  MAX_GRAPHS, addCircuitSignal, circuitResult, circuitWaveTargets, measurementLookup, measurementTargets, removeWaveGraph, signalActions, waveTargets,
  HELLO_SIGNAL, OPEN_CIRCUIT_ACTION, circuitStorageKey, PROGRESS_EXPIRES_MS, RESULT_KEY, WAVEFORM_SCREEN, WAVE_VIEW_KEY, canRefreshWave, circuitSignal, coreCall, fileName,
  circuitFolder, fileOpenRequest, movedRunsNotice, openCircuitWaveform, postSignal, progressAfterResult, publishResult, readSignal, resultPointer, resultSession, resultPublisher, resultStatus,
  readWaveFrame, receiveRunProgress, recordedCircuit, recordingExclusionText, runSignal, sameFile, sameResult, watchCircuitRevision, waveformRunSelection, waveformTimeRange, waveTimeView, waveViewSession, waveViewSettings, waveViewSourceKey,
} from "./rules.js";
import { apply, call, memoryStorage, root, send, stateCall } from "./fixtures.mjs";
import { MAX_CIRCUITS, MAX_STATE_BYTES, STATE_KEY, circuitStates } from "./circuit-state.js";
import { observeRun, runDisplay } from "./run-progress.js";
import { locatedPart } from "./subcircuits.js";

test("open plots redraw on theme changes and stop watching after cleanup", async () => {
  const { watchPlotTheme } = await import("./plot.js");
  const root = {};
  let notify, draws = 0;
  const view = {
    document: { documentElement: root },
    MutationObserver: class {
      constructor(callback) { this.callback = callback; }
      observe(target, options) {
        assert.equal(target, root);
        assert.deepEqual(options, { attributes: true, attributeFilter: ["data-theme"] });
        notify = this.callback;
      }
      disconnect() { notify = null; }
    },
  };
  const stop = watchPlotTheme(view, () => draws++);
  notify();
  notify();
  assert.equal(draws, 2);
  stop();
  assert.equal(notify, null);
});

test("the waveform launch reuses the circuit tab and requests the exact completed or recording run", async () => {
  const file = path.resolve("buck.litzsim");
  const alias = file.toUpperCase().replaceAll("\\", "/");
  const display = [];
  let now = 1000;
  const broker = waveformOpens(() => now);
  const calls = {
    prepareWaveformOpen: broker.prepare, readWaveformOpen: broker.read, clearWaveformOpen: broker.clear,
  };
  const adapter = {
    call: (op, input) => Promise.resolve(calls[op](input)),
    openScreen: async path => { display.push(path); return true; },
  };
  const list = [
    { runId: "3", state: "running", channels: [{ name: "I" }] },
    { runId: "2", state: "completed" },
    { runId: "1", state: "completed" },
  ];
  await openCircuitWaveform(adapter, file);
  assert.equal(broker.read({ file }).selection, null);
  await openCircuitWaveform(adapter, alias, "1");
  const {selection: completed} = broker.read({ file });
  const viewing = { circuitFile: file, preferred: "2", attemptId: "3" };
  const current = chooseWaveformRun(list, { ...viewing, current: { runId: "2" }, requested: completed.runId });
  assert.equal(current.runId, "1");
  await openCircuitWaveform(adapter, alias, "3");
  broker.clear({ file, token: completed.token });
  const {selection: running} = broker.read({ file });
  assert.equal(chooseWaveformRun(list, { ...viewing, current, requested: running.runId }).runId, "3");
  assert.deepEqual(display, [file, file, file]);
  broker.clear({ file, token: running.token });
  assert.equal(broker.read({ file }).selection, null);
  await openCircuitWaveform({ ...adapter, openScreen: async () => false }, file, "2");
  assert.equal(broker.read({ file }).selection, null);
  await openCircuitWaveform(adapter, file, "1");
  now += 30_001;
  assert.equal(broker.read({ file }).selection, null);
});

test("step guidance follows the working circuit, preserves the output grid and clears after apply", async () => {
  const read = async document => (await call("inspect", { document, only: "stepGuidance" })).stepGuidance;
  const example = await call("inspect", { file: `${root}examples/pfc-stage.litzsim` });
  assert.equal(example.stepGuidance.coarse, false);
  const coarse = await apply(example, [{ op: "setSimulation", key: "timeStep_s", value: 1e-6 }]);
  const opened = await call("inspect", { document: coarse.document });
  assert.deepEqual(opened.stepGuidance.partIds, ["X2/X1/Car1", "X2/X1/Car2"]);
  assert.equal(opened.stepGuidance.recommendedStep_s, 800e-9);
  assert.equal(opened.document.stepGuidance, undefined);
  const guidance = await read(opened.document);
  assert.equal(guidance.coarse, true);
  assert.equal(guidance.applyStep_s, 500e-9);
  const applied = await apply(opened, [{ op: "setSimulation", key: "timeStep_s", value: guidance.applyStep_s }]);
  assert.equal(applied.document.simulation.outputStep_s, 1e-6);
  assert.equal((await read(applied.document)).coarse, false);
  const undone = await call("undo", { document: applied.document, previous: opened.document,
    expectedAfter: applied.revision, expectedBefore: opened.revision });
  assert.deepEqual(await read(undone.document), guidance);
  const rc = await call("inspect", { file: `${root}examples/rc.litzsim` });
  assert.equal(await read(rc.document), undefined);
});

test("configured subcircuit recordings survive state exclusions in the parent measurement list", async () => {
  const opened = await call("inspect", { file: `${root}examples/pfc-cllc-system.litzsim` });
  assert.equal(opened.configuredRecordings, undefined);
  const read = document => call("inspect", { document, only: "configuredRecordings,measurements" });
  const path = "X2/AVG";
  const active = await read(opened.document);
  assert.equal(active.configuredRecordings[path], null);
  assert.ok(Object.values(active.measurements).some(channel => channel.partPath === path));
  const disabled = await apply(opened, [{ op: "setState", id: "X2", state: "disabled" }]);
  const projection = await read(disabled.document);
  assert.deepEqual(Object.keys(projection.configuredRecordings), Object.keys(active.configuredRecordings));
  assert.equal(recordingExclusionText(projection.configuredRecordings[path]), "비활성 · 실행에서 제외");
  assert.equal(projection.configuredRecordings["X1/L1"], null);
  assert.ok(!Object.values(projection.measurements).some(channel => channel.partPath === path));
  assert.ok(locatedPart(disabled.document, path));

  const bypassed = await call("apply", { document: opened.document, expectedRevision: opened.revision, in: "PFC",
    ops: [{ op: "setState", id: "L1", state: "bypassed" }] });
  const bypassedPath = (await read(bypassed.document)).configuredRecordings["X1/L1"];
  assert.equal(recordingExclusionText(bypassedPath), "통과 · 자체 출력 제외");
  const excluded = await apply({ document: bypassed.document, revision: bypassed.layout.revision },
    [{ op: "setState", id: "X1", state: "disabled" }]);
  assert.equal((await read(excluded.document)).configuredRecordings["X1/L1"], "disabled");
});

test("the measurement and run channel identify their owner even when the channel name is another part ID", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-channel-origin-"));
  try {
    const file = path.join(folder, "system.litzsim");
    copyFileSync(`${root}examples/pfc-cllc-system.litzsim`, file);
    const opened = await call("inspect", { file });
    const { document, layout } = await call("apply", {
      document: opened.document, expectedRevision: opened.revision, in: "PFC",
      ops: [{ op: "rename", id: "L2", newId: "L1_A" }],
    });
    const result = await call("inspect", { document, only: "measurements,recordedMeasurements" });
    const started = await call("start", { file, document, expectedRevision: layout.revision });
    assert.equal((await finished(file, started.runId)).state, "completed");
    const [run] = (await call("runs", { file })).runs;
    for (const [name, partPath] of [["X1/L1_A", "X1/L1"], ["X1/L1_A_A", "X1/L1_A"]]) {
      assert.equal(result.measurements[name].partPath, partPath);
      const channel = run.channels.find(channel => channel.name === name);
      const signal = readSignal({ type: "revealSignal", file, partPath: channel?.partPath });
      assert.equal(signal?.partPath, partPath);
      const targets = waveTargets(file, partPath, run, []);
      assert.deepEqual(targets.names, [name]);
      assert.deepEqual(measurementTargets(targets, result.recordedMeasurements, "current").names, [name]);
      const target = locatedPart(document, signal.partPath);
      assert.deepEqual(target, { trail: [{ id: "X1", definition: "PFC" }], id: partPath.split("/")[1] });
    }
    assert.equal(readSignal({ type: "revealSignal", file, name: "X1/L1_A" }), null);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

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

async function finished(file, runId) {
  let status;
  do {
    status = await call("status", startRequest({ file, runId }));
    if (["running", "stopping"].includes(status.state)) await new Promise(resolve => setTimeout(resolve, 50));
  } while (["running", "stopping"].includes(status.state));
  return status;
}

test("panel quantities follow the core after a rename and exclude channels missing from the selected run", async () => {
  const opened = await call("inspect", { file: root + "examples/buck.litzsim" });
  const { document } = await apply(opened, [
    { op: "rename", id: "VC", newId: "Sense_A" },
    { op: "setRecording", id: "L1", quantity: "voltage", enabled: true },
  ]);
  const { recordedMeasurements } = await call("inspect", { document, only: "recordedMeasurements" });
  const forPart = (partPath, names, quantity) => measurementTargets({ partPath, names }, recordedMeasurements, quantity);
  assert.deepEqual(forPart("Sense_A", ["Sense_A_V"]).names, ["Sense_A_V"]);
  assert.deepEqual(forPart("Sense_A", ["VC_V"]).names, []);
  assert.deepEqual(forPart("L1", ["L1_A"], "voltage"), { partPath: "L1", names: [], title: "L1_V" });
  assert.deepEqual(forPart("L1", ["L1_A", "L1_V"], "current").names, ["L1_A"]);
  assert.deepEqual(forPart("L1", ["L1_A", "L1_V"]).names, ["L1_A", "L1_V"]);
  const output = { partPath: "X/PI", quantity: "output", unit: "V" };
  assert.deepEqual(measurementTargets({ partPath: output.partPath, names: ["ref"] }, { ref: output }, "output").names, ["ref"]);
});

test("a late panel lookup cannot replace a newer quantity or reopen a dismissed menu", async () => {
  const lookup = measurementLookup();
  const pending = Promise.withResolvers();
  let calls = 0;
  const shown = [];
  const open = anchor => lookup.open({ anchor, partPath: "L1", quantity: anchor },
    () => { calls++; return pending.promise; }, menu => shown.push(menu.targets.names));
  const requests = [open("current"), open("current"), open("voltage")];
  assert.equal(calls, 1);
  pending.resolve([{ partPath: "L1", names: ["U", "I"] }, { recordedMeasurements: {
    U: { partPath: "L1", quantity: "voltage" }, I: { partPath: "L1", quantity: "current" },
  } }]);
  await Promise.all(requests);
  assert.deepEqual(shown, [["U"]]);
  const late = open("current");
  lookup.cancel();
  await late;
  assert.deepEqual(shown, [["U"]]);
});

test("the circuit menu uses recorded owners, visible legend names and graph order, not channel prefixes or graph IDs", () => {
  const file = "buck.litzsim";
  const run = { runId: "1", channels: [
    { name: "Vout", partPath: "R1" }, { name: "load", partPath: "R1" },
    { name: "R2_V", partPath: "X/R2" }, { name: "R2_A" },
  ] };
  const graphs = [{ id: 7, signals: [{ name: "a", label: "Vin" }, { name: "IL" }] }, { id: 9, signals: [] }];
  const actions = path => signalActions(waveTargets(file, path, run, graphs), (name, id) => [name, id]);
  assert.deepEqual(actions("R2"), []);
  const labels = items => items.map(item => item.label);
  const destinations = ["그래프 1 · Vin, IL", "그래프 2", "새 그래프에 추가"];
  const one = actions("X/R2");
  assert.deepEqual(labels(one), ["파형에 추가"]);
  assert.deepEqual(labels(one[0].children), destinations);
  assert.deepEqual(one[0].children[0].run(), ["R2_V", 7]);
  const both = actions("R1");
  assert.deepEqual(labels(both), ["파형에 추가"]);
  const signals = both[0].children;
  assert.deepEqual(labels(signals), ["Vout", "load"]);
  for (const signal of signals) assert.deepEqual(labels(signal.children), destinations);
  assert.deepEqual(signals[0].children[0].run(), ["Vout", 7]);
  assert.deepEqual(signals[1].children[1].run(), ["load", 9]);
  assert.deepEqual(signals[1].children[2].run(), ["load", null]);
  const full = waveTargets(file, "X/R2", run, Array(MAX_GRAPHS).fill({ signals: [{ name: "가".repeat(300) }] }));
  assert.ok(Buffer.byteLength(JSON.stringify(full)) <= 4096);
  assert.ok(full.graphs[0].label.endsWith("…"));
  assert.equal(signalActions(full)[0].children.at(-1).disabled, true);
});

test("the circuit waits for the restored tab, ignores duplicates and refuses a different run", async () => {
  const open = screenChannels();
  const file = path.resolve("buck.litzsim");
  const channel = open(), wave = open(), storage = memoryStorage(), host = stateCall(storage);
  const run = { runId: "1", state: "completed", channels: [{ name: "Vout", partPath: "VC" }] };
  const graph = { signals: [{ name: "missing" }, { name: "Vout", label: "출력" }] };
  const received = [];
  const adapter = { channel, storage,
    call: async (op, input) => op === "runs" ? { runs: [run] } : op.startsWith("read") ? host(op, input) : { file },
    openScreen: async (target, options) => {
      assert.equal(target, file);
      assert.deepEqual(options, { ifAbsent: true, preserveFocus: true });
      return true;
    },
  };
  const fresh = await circuitWaveTargets({ ...adapter, channel: null }, file, "VC");
  assert.deepEqual(fresh.graphs, [{ id: 1, label: "" }]);
  await waveViewSession(host, file).save({ graphs: [graph] });
  const targets = await circuitWaveTargets(adapter, file, "VC");
  assert.deepEqual(targets.graphs, [{ id: 1, label: "출력" }]);
  let ready = false;
  wave.subscribe(message => {
    const signal = readSignal(message);
    if (signal?.type === "waveQuery" && ready) wave.post(waveTargets(file, signal.partPath, run, [graph]));
    if (signal?.type === "addSignal") received.push(signal);
  });
  const pending = addCircuitSignal(adapter, targets, "Vout", 1);
  setImmediate(() => { ready = true; wave.post({ type: "waveReady", file }); });
  await pending;
  assert.deepEqual(received, [{ type: "addSignal", file, runId: "1", name: "Vout", graphId: 1 }]);
  assert.equal(addPlotSignal(graph.signals, received[0].name, "V"), graph.signals);
  run.runId = "2";
  await assert.rejects(addCircuitSignal(adapter, targets, "Vout", null), /실행과 그래프/);
  assert.equal(received.length, 1);
});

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
      if (signal?.type === "circuit") waveform.revisions.set(signal.file,
        { circuitRevision: signal.revision, simulationRevision: signal.simulationRevision });
      if (signal?.type === "progress") waveform.progress.push(signal);
    });
    assert.equal(await waveform.session.restore(), null, "nothing ran yet");
    postSignal(circuit.channel, circuitSignal(file, opened.revision, opened.simulationRevision));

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
    assert.equal(shown.simulationRevision, opened.simulationRevision);
    assert.deepEqual(resultStatus({ run: shown, ...waveform.revisions.get(file), progress: null, now: 0 }), []);
    const graphs = [{ id: 1, signals: addPlotSignal([], shown.channels[0].name, shown.channels[0].unit), settings: {} }];

    const moved = await apply(opened, [{ op: "move", id: "R1", grid: [5, 1] }]);
    postSignal(circuit.channel, circuitSignal(file, moved.revision, moved.layout.simulationRevision));
    assert.deepEqual(resultStatus({ run: shown, ...waveform.revisions.get(file) }), []);
    assert.deepEqual(resultStatus({ run: { revision: shown.revision }, ...waveform.revisions.get(file) }),
      [{ tone: "warning", label: "이전 결과 · 회로가 바뀜" }]);

    const edited = await apply(moved, [{ op: "setSimulation", key: "stopTime_s", value: opened.document.simulation.stopTime_s / 2 }]);
    postSignal(circuit.channel, circuitSignal(file, edited.revision, edited.layout.simulationRevision));
    assert.deepEqual(resultStatus({ run: shown, ...waveform.revisions.get(file), progress: null, now: 0 }),
      [{ tone: "warning", label: "이전 결과 · 회로가 바뀜" }]);

    // Running the edited circuit replaces the result; the graph keeps its signal and the mark goes away.
    const second = await call("start", { file, document: edited.document, expectedRevision: edited.revision });
    assert.deepEqual(resultStatus({
      run: shown, ...waveform.revisions.get(file), now: 1000,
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
    assert.deepEqual(resultStatus({ run: shown, ...waveform.revisions.get(file), progress: null, now: 0 }), []);
    // The older run can still be picked from the history and is marked as older than the circuit.
    assert.equal(resultStatus({ run: previous, ...waveform.revisions.get(file), progress: null, now: 0 })[0].tone, "warning");
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
});

test("screens: a rejected start replaces the completion announcement and keeps the previous waveform", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-rejected-start-"));
  try {
    const file = path.join(folder, "rc.litzsim");
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const opened = await call("inspect", { file });
    const grounded = await apply(opened, [
      { op: "add", type: "voltageProbe", grid: [8, 5] },
      { op: "connect", a: "VP1.p", b: "R1.n" },
    ]);
    const open = screenChannels();
    const storage = memoryStorage();
    const publisher = resultPublisher({ storage, channel: open() });
    let progress = null;
    let completionSignal;
    const waveform = resultSession(storage, pointer => { progress = progressAfterResult(progress, pointer); });
    open().subscribe(message => {
      const signal = readSignal(message);
      if (signal.type === "result") waveform.receive(signal);
      if (signal.type === "progress") {
        progress = receiveRunProgress(progress, signal, Date.now());
        if (signal.state === "completed") completionSignal = signal;
      }
    });

    const requestedAt = Date.now();
    const attempt = { id: "first", at: requestedAt };
    const start = { file, document: grounded.document, expectedRevision: grounded.revision };
    const receipt = await call("start", start);
    const accepted = observeRun(null, { ...receipt, attempt }, Date.now(), requestedAt);
    await publisher.report(file, accepted);
    const completed = observeRun(accepted, await finished(file, receipt.runId), Date.now());
    await publisher.report(file, completed);
    assert.equal(progress.state, "completed");
    assert.deepEqual(progress.attempt, attempt);
    const previousResult = waveform.result;
    assert.equal(previousResult.runId, receipt.runId);

    const floating = await apply(grounded, [{ op: "delete", id: "GND" }]);
    const refusal = await send("start", { ...start, document: floating.document, expectedRevision: floating.revision });
    assert.equal(refusal.ok, false);
    assert.equal(refusal.error.code, "invalidCircuit");
    assert.equal(refusal.runId, undefined);
    const nextAt = Date.now();
    const rejected = observeRun(null, { state: "failed", attempt: { id: "second", at: nextAt } }, nextAt + 3, nextAt);
    await publisher.report(file, rejected);
    assert.equal(progress.runId, undefined);
    assert.equal(runDisplay(progress, nextAt + 3).finish, "실행 실패 · 3 ms");
    assert.deepEqual(waveform.result, previousResult);
    assert.deepEqual(storage.kept.get(RESULT_KEY), previousResult);
    assert.equal(receiveRunProgress(progress, completionSignal, nextAt + 4), progress, "late completion must not replace the failed attempt");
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
  await publishResult(a, { file: "C:\\work\\buck.litzsim", runId: "20261207-101500", at: 1 });
  await publishResult(b, { file: "C:\\work\\pfc.litzsim", runId: "20261207-101502", at: 2 });
  assert.deepEqual(early.result, { file: "C:\\work\\pfc.litzsim", runId: "20261207-101502", at: 2 });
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
  slow.receive(readSignal({ type: "result", file: "C:\\work\\buck.litzsim", runId: "20261207-101530", at: 3 }));
  reply({ file: "C:\\work\\pfc.litzsim", runId: "20261207-101502", at: 2 });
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
  const [a, b] = [{ file: "C:\\work\\rc.litzsim", runId: "20261207-101500", at: 1 }, { file: "C:\\work\\rc.litzsim", runId: "20261207-101502", at: 2 }];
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
  const [a, b] = [{ file: "C:/work/rc.litzsim", runId: "20261207-101500", at: 1 }, { file: "C:/work/rc.litzsim", runId: "20261207-101502", at: 2 }];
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
  const c = { ...b, runId: "20261207-101504", at: 3 };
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
  // The run's own result ends its progress.
  const running = { type: "progress", ...b, state: "running", progress: 0.9, at: 1000 };
  assert.equal(progressAfterResult(running, { type: "result", ...b }), null);
  assert.equal(progressAfterResult(running, { type: "result", file: "c:" + String.fromCharCode(92) + "WORK" + String.fromCharCode(92) + "rc.litzsim", runId: b.runId }), null);
  assert.equal(progressAfterResult(running, { type: "result", ...b, file: "C:/other/rc.litzsim" }), running);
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
  const publishing = results.publish({ file, runId: "20261207-090400" });
  postSignal(early2, HELLO_SIGNAL);
  assert.equal(early.result.runId, "20261207-090400");
  await publishing;
  assert.equal(early.opens, 1);
  // The same run published again is a later publication and is read again.
  await results.publish({ file, runId: "20261207-090400" });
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
  assert.deepEqual(resultPointer({ file: "f", runId: "r", outside: true }), { file: "f", runId: "r", outside: true });
  assert.deepEqual(readSignal({ type: "result", file: "f", runId: "r", at: 3, replay: "yes" }), { type: "result", file: "f", runId: "r", at: 3 });
});

test("screens: remount only applies the newest result before looking up channels and saving the view", async () => {
  const a = { file: "C:/work/a.litzsim", runId: "a", at: 10 };
  const b = { file: "C:/work/b.litzsim", runId: "b", at: 11 };
  const channels = { a: [{ name: "VOLD_V", unit: "V" }], b: [{ name: "VC_V", unit: "V" }] };
  let graphs = [{ id: 1, signals: addPlotSignal([], "VC_V", "V"), settings: {} }];
  const lookedUp = [];
  const saved = memoryStorage();
  const view = waveViewSession(stateCall(saved));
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
  assert.deepEqual({ lookedUp, signals: saved.kept.get(STATE_KEY).circuits[0].view.graphs[0].signals.map(signal => signal.name) },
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
  const a = { file: "C:/work/old.litzsim", runId: "a", at: 10 };
  const b = { file: "C:/work/b.litzsim", runId: "b", at: 11 };
  const failed = { ...b, runId: "failed", state: "failed" };
  let progress = failed;
  let reply;
  const accepted = [];
  const session = resultSession({ get: () => new Promise(resolve => { reply = resolve; }) }, (pointer, opens) => {
    accepted.push({ pointer, opens });
    progress = progressAfterResult(progress, pointer);
  });
  const mounted = session.restore(20);
  assert.equal(session.receive({ type: "result", ...a, replay: true }), null);
  assert.deepEqual(await mounted, a);
  assert.equal(progress, failed);
  reply(b);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(accepted, [{ pointer: a, opens: 1 }, { pointer: b, opens: 2 }]);
  assert.equal(progress, failed);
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
  const timing = { startedAt: 1_000, at: 2_250, elapsedMs: 1_250, revealAt: 1_300, remaining: null };
  assert.equal(await report(buck, { ...done, timing }), true);
  const delivered = heard.filter(signal => signal.type === "result");
  assert.deepEqual(delivered.map(({ at, ...signal }) => signal), [
    { type: "result", file: rc, runId: done.runId, stored: true },
    { type: "result", file: buck, runId: done.runId, stored: true, elapsedMs: 1_250 },
  ]);
  // Each publication is later than the one before it, also within one millisecond.
  assert.ok(delivered[0].at > 0 && delivered[1].at > delivered[0].at);
  const latest = { file: buck, runId: done.runId, at: delivered[1].at, elapsedMs: 1_250 };
  assert.deepEqual(storage.kept.get(RESULT_KEY), latest);
  assert.deepEqual(await resultSession(storage).restore(0), latest);
  assert.equal(await report(buck, done), false);
  assert.equal(await report(null, done), false);
});

test("screens: signals are checked before use and a progress report expires", () => {
  assert.equal(readSignal(null), null);
  assert.equal(readSignal("result"), null);
  assert.equal(readSignal({ type: "result", file: "", runId: "r" }), null);
  assert.equal(readSignal({ type: "progress", file: "f", runId: "r", state: "paused" }), null);
  assert.equal(readSignal({ type: "circuit", file: "f" }), null);
  assert.equal(readSignal({ type: "other" }), null);
  assert.deepEqual(readSignal({ type: "hello", extra: 1 }), HELLO_SIGNAL);
  assert.equal(readSignal({ type: "result", waveFile: "C:\\out\\a.litzwave" }), null);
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

test("wave copy requires a settled frame of the selected run and range", () => {
  const live = { runKey: "buck", seq: 4, exact: { runKey: "buck", seq: 4 } };
  assert.equal(copyBlockReason(live, true), "");
  assert.match(copyBlockReason(live, false), /신호/);
  assert.match(copyBlockReason({ ...live, streaming: true }, true), /실행/);
  for (const change of [{ waiting: true }, { drag: {} }, { seq: 5 }, { runKey: "boost" }, { exact: null }]) {
    assert.match(copyBlockReason({ ...live, ...change }, true), /범위/);
  }
});

test("wave images align both scales, skip empty graphs and put time ticks on the last included graph", () => {
  const a = { id: 7, signals: addPlotSignal([], "L1_A", "A") };
  const b = { id: 2, signals: [{ name: "C1_V", label: "출력 전압", unit: "V", color: "#123456", axis: "right" }] };
  const empty = { id: 3, signals: [] };
  const live = { cursorsOn: true, axisLayout: new Map([
    [7, { left: { margin: 60 }, right: { margin: 2 } }],
    [2, { left: { margin: 2 }, right: { margin: 45 } }],
  ]) };
  const layout = (graphs, w = 800, h = 240) => waveImageLayout(graphs, live, w, h, text => text.length * 9);
  const { w, h, panels } = layout([a, empty, b, empty]);
  assert.deepEqual([w, h], [1600, 960]);
  assert.deepEqual(panels.map(p => [p.graph.id, p.top, p.timeAxis]), [[7, 0, false], [2, 240, true]]);
  assert.deepEqual(panels.map(p => [p.box.x0, p.box.x1]), [[66, 749], [66, 749]]);
  assert.equal(panels[1].legend[0].label, "출력 전압 (V)");
  assert.equal(panels[1].legend[0].color, "#123456");
  const single = layout([a]).panels[0];
  assert.equal(single.timeAxis, true);
  assert.ok(single.box.y0 > single.legend[0].y + 16);
  assert.throws(() => layout([empty]), /파형/);
  assert.throws(() => layout([a, b], 4000, 1200), /하나씩/);
  assert.throws(() => layout([a, b], 400, 4200), /하나씩/);
});

test("close-save writes the whole circuit and keeps the tab when another edit is queued", async () => {
  const file = "C:\\work\\buck.litzsim";
  const latest = { current: {
    sheet: { scope: "controller", document: { name: "controller" }, rootDocument: { name: "buck" }, revision: "edited" },
    storage: { file, disk: { diskRevision: "old-bytes", revision: "saved" } },
    variableDrafts: new Map(),
  } };
  const waiting = { current: 0 };
  let finishWrite;
  let request;
  const remembered = [];
  const closing = saveCircuit({
    withCommittedInputs: async work => work(), refreshDisk: async () => true, latest, waiting,
    adapter: {
      async call(op, input) {
        request = [op, input];
        return new Promise(resolve => { finishWrite = resolve; });
      },
    },
    updateStorage: storage => { latest.current.storage = storage; },
    rememberRecentCircuit: path => remembered.push(path),
  });
  await Promise.resolve();
  assert.deepEqual(request, ["save", { file, document: latest.current.sheet.rootDocument, expectedDiskRevision: "old-bytes" }]);
  assert.deepEqual(remembered, []);
  waiting.current = 1;
  finishWrite({ diskRevision: "new-bytes" });
  assert.equal(await closing, false);
  assert.deepEqual(latest.current.storage.disk, { diskRevision: "new-bytes", revision: "edited" });
  assert.deepEqual(remembered, [file]);
});

test("file association routes circuit and waveform files to their own screens", async () => {
  const manifest = JSON.parse(readFileSync(`${root}plugin/litzio-plugin.json`, "utf8"));
  assert.match(manifest.description, /SDK 0\.65\.0 이상/);
  assert.deepEqual(manifest.screens.map(screen => screen.id), ["response", WAVEFORM_SCREEN]);
  // Every screen entry and what it imports is packaged.
  const packaged = readFileSync(`${root}xtask/src/main.rs`, "utf8");
  assert.match(packaged, /--min-sdk 0\.65\.0\b/);
  const intro = JSON.parse(readFileSync(`${root}plugin/litzio-intro.json`, "utf8"));
  const overview = readFileSync(`${root}plugin/OVERVIEW.md`, "utf8");
  const images = Array.from(overview.matchAll(/!\[[^\]]*\]\(([^)]+)\)/g), match => match[1]);
  assert.ok(images.length > 0, "OVERVIEW.md references at least one image");
  for (const file of ["litzio-intro.json", ...intro.images.map(image => image.file), "OVERVIEW.md", ...images]) {
    assert.ok(existsSync(`${root}plugin/${file}`), file);
    assert.ok(packaged.includes(`"${file}"`), `cargo xtask plugin copies ${file}`);
  }
  for (const entry of [manifest.screen, ...manifest.screens.map(screen => screen.entry)]) {
    assert.ok(existsSync(`${root}plugin/${entry}`), entry);
  }
  // Include all screen modules, even ones reached only through a secondary tab.
  for (const entry of readdirSync(`${root}plugin`, { recursive: true })) {
    const name = entry.split(path.sep).join("/");
    if (/\.(jsx?|cjs|css)$/.test(name)) assert.ok(packaged.includes(`"${name}"`), `cargo xtask plugin copies ${name}`);
  }
  assert.deepEqual(manifest.fileActions.map(({ id, extensions, openByDefault, screenId }) => [id, extensions, openByDefault, screenId]), [
    [OPEN_CIRCUIT_ACTION, [".litzsim"], true, undefined],
    ["open-waveform", [".litzwave"], true, WAVEFORM_SCREEN],
  ]);

  const circuit = { request: 3, actionId: OPEN_CIRCUIT_ACTION, path: "C:\\work\\buck.litzsim" };
  assert.deepEqual(fileOpenRequest(circuit, null), { kind: "circuit", path: circuit.path });
  // openScreen("main", { file }) is the same circuit tab with no file action.
  const sdk = { ...circuit, actionId: "" };
  assert.deepEqual(fileOpenRequest(sdk, null), { kind: "circuit", path: sdk.path });
  // A re-render with the same prop does nothing; choosing the same file again is a new request.
  assert.equal(fileOpenRequest(circuit, circuit), null);
  assert.deepEqual(fileOpenRequest({ ...circuit, request: 4 }, circuit), { kind: "circuit", path: circuit.path });
  const wave = { request: 5, actionId: "open-waveform", path: "C:\\work\\out.litzwave" };
  assert.equal(fileOpenRequest(wave, circuit), null);
  // The explorer renamed or moved the opened circuit: the same request brings the new path, once.
  const renamed = { ...circuit, path: "C:\\work\\buck-v2.litzsim" };
  assert.deepEqual(fileOpenRequest(renamed, circuit), { kind: "moved", from: circuit.path, path: renamed.path });
  assert.deepEqual(fileOpenRequest({ ...renamed, actionId: "" }, sdk), { kind: "moved", from: sdk.path, path: renamed.path });
  assert.equal(fileOpenRequest(renamed, renamed), null);
  assert.equal(fileOpenRequest(undefined, null), null);
  assert.equal(fileOpenRequest({ request: 6, actionId: "other", path: "C:\\work\\a.txt" }, null), null);
  assert.equal(fileOpenRequest({ request: 6, actionId: OPEN_CIRCUIT_ACTION }, null), null);
  // The circuit already open keeps its working copy: Litzio and the picker may spell its path differently.
  assert.equal(sameFile("C:\\Work\\Buck.litzsim", "c:/work/buck.litzsim"), true);
  assert.equal(sameFile("C:\\work\\buck.litzsim", "C:\\work\\buck2.litzsim"), false);
  assert.equal(sameFile(null, "C:\\work\\buck.litzsim"), false);
  // The run list keeps the runs of a circuit's file name: one notice counts those of the old name.
  const oldRuns = [
    { runId: "a", circuit: "buck.litzsim", pinned: true },
    { runId: "b", circuit: "Buck.litzsim", pinned: false, name: "기준" },
    { runId: "c", circuit: "pfc.litzsim", pinned: false },
  ];
  const moved = movedRunsNotice(circuit.path, renamed.path, oldRuns);
  assert.equal(moved.severity, "warning");
  assert.match(moved.message, /^이전 이름의 buck\.litzsim 실행 2개\(고정하거나 이름을 붙인 2개 포함\)는 실행 선택에 나오지 않습니다\. 회로 폴더의 runs/);
  assert.match(movedRunsNotice(circuit.path, "C:\\work\\sub\\buck.litzsim", [{ ...oldRuns[1], name: undefined }]).message,
    /^옮기기 전 폴더의 buck\.litzsim 실행 1개는 .* 그 폴더의 runs/);
  assert.equal(movedRunsNotice(circuit.path, renamed.path, oldRuns.slice(2)), null);
  assert.equal(circuitFolder(circuit.path), "C:\\work\\");

  const call = coreCall(async () => ({ ok: false, error: { code: "ioError", message: "missing", hint: "check" } }));
  await assert.rejects(call("waveInfo", {}), failure => failure.code === "ioError" && failure.message === "missing" && failure.hint === "check");
});

test("a runs junction can store a run and still identify its circuit from the waveform", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-junction-"));
  const disk = path.join(folder, "big-disk");
  const link = path.join(folder, "runs");
  const file = path.join(folder, "buck.litzsim");
  mkdirSync(disk);
  symlinkSync(disk, link, "junction");
  try {
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const opened = await call("inspect", { file });
    const { runId } = await call("start", { file, document: opened.document, expectedRevision: opened.revision });
    assert.equal((await finished(file, runId)).state, "completed");
    assert.ok(existsSync(path.join(disk, "buck", runId, "result.litzwave")));
    assert.equal(await recordedCircuit(call, path.join(link, "buck", runId, "result.litzwave")), file);
    await call("delete", { file, runId });
    assert.ok(!existsSync(path.join(disk, "buck", runId)));
  } finally {
    unlinkSync(link);
    assert.ok(existsSync(disk));
    rmSync(folder, { recursive: true, force: true });
  }
});

test("a misnamed circuit junction rejects starts before pruning any completed run", async () => {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-retention-"));
  const file = path.join(folder, "buck.litzsim");
  const link = path.join(folder, "runs", "buck");
  const store = path.join(folder, "store");
  const snapshot = () => readdirSync(store, { recursive: true }).sort().map(name => {
    const pathOnDisk = path.join(store, name);
    const info = statSync(pathOnDisk, { bigint: true });
    return [name, info.mtimeNs, info.isFile() ? readFileSync(pathOnDisk) : null];
  });
  try {
    copyFileSync(`${root}examples/rc.litzsim`, file);
    const { document, revision } = await call("inspect", { file });
    const request = { file, document, expectedRevision: revision };
    for (let i = 0; i < 10; i++) {
      const { runId } = await call("start", request);
      assert.equal((await finished(file, runId)).state, "completed");
    }
    assert.equal((await call("runs", { file })).runs.length, 10);
    renameSync(link, store);
    symlinkSync(store, link, "junction");
    try {
      const before = snapshot();
      for (let i = 0; i < 4; i++) {
        const reply = await send("start", request);
        assert.equal(reply.error?.code, "runFolderMismatch");
        assert.deepEqual(snapshot(), before);
      }
    } finally {
      unlinkSync(link);
    }
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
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
    const managed = path.join(folder, "runs", "rc", run.runId, "result.litzwave");
    assert.equal(await recordedCircuit(call, managed), file);
    copyFileSync(managed, waveFile);

    const info = await call("waveInfo", { waveFile });
    assert.deepEqual([info.rows, info.timeRange, info.channels],
      [run.rows, run.timeRange, run.channels.map(({ name, unit }) => ({ name, unit }))]);
    assert.equal(run.channels.find(channel => channel.name === "VC_V").partPath, "VC");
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

test("the waveform view is remembered across mounts, sanitized, and a slow or failed read is told apart", async () => {
  const axis = { auto: true, min: null, max: null, step: null };
  const blank = { signals: [], settings: { major: true, minor: false, left: axis, right: axis } };
  const empty = { graphs: [blank], sourceKey: null, view: null, full: null, timeStep: null, showEachTimeAxis: false,
    cursorsOn: false, tableCollapsed: false, pointerOnAllGraphs: false, showCursorValues: false, cursor: null, run: null };
  assert.deepEqual(waveViewSettings(undefined), empty);
  assert.deepEqual(waveViewSettings({ graphs: [] }), empty);
  assert.deepEqual(waveViewSettings({ graphs: [null, false] }), empty);
  assert.deepEqual(waveViewSettings("broken"), empty);
  assert.deepEqual(waveViewSettings({ graphs: "x", view: [1, 0], full: [0, 1], timeStep: -1, showEachTimeAxis: "true",
    cursorsOn: true, pointerOnAllGraphs: "true", showCursorValues: 1 }), empty);
  const stored = waveViewSettings({
    graphs: [
      { id: 9, signals: [{ name: "VC_V", unit: "V", axis: "right", color: "red" }, { name: "VC_V" }, { name: 3 }, null],
        settings: { major: false, minor: true, left: { auto: false, min: 0, max: 5, step: 1 }, right: { auto: false, min: 5, max: 5 } } },
      null,
      { signals: [{ name: "L1_A", unit: "A" }, { name: "VREF", unit: "V", color: TRACE_COLORS[0] }] },
    ],
    sourceKey: "circuit:c:/circuits/a.litzsim", view: [0.001, 0.002], full: [0, 0.01], timeStep: 0.0005, showEachTimeAxis: true, cursorsOn: true, tableCollapsed: true, cursor: [0.0012, 0.0018],
    pointerOnAllGraphs: true, showCursorValues: true,
  });
  assert.deepEqual(stored, {
    graphs: [
      { signals: [{ name: "VC_V", unit: "V", axis: "right", color: TRACE_COLORS[0] }],
        settings: { major: false, minor: true, left: { auto: false, min: 0, max: 5, step: 1 }, right: axis } },
      { signals: [{ name: "L1_A", unit: "A", axis: "left", color: TRACE_COLORS[1] },
        { name: "VREF", unit: "V", axis: "left", color: TRACE_COLORS[0] }], settings: { major: true, minor: false, left: axis, right: axis } },
    ],
    sourceKey: "circuit:c:/circuits/a.litzsim", view: [0.001, 0.002], full: [0, 0.01], timeStep: 0.0005, showEachTimeAxis: true, cursorsOn: true, tableCollapsed: true, cursor: [0.0012, 0.0018],
    pointerOnAllGraphs: true, showCursorValues: true, run: null,
  });
  assert.equal(waveViewSettings({ graphs: Array.from({ length: 40 }, () => ({})) }).graphs.length, 16);

  const graphs = stored.graphs.map((graph, i) => ({ ...graph, id: i + 7 }));
  const last = removeWaveGraph(graphs, 8);
  assert.deepEqual(last, [graphs[0]]);
  assert.deepEqual(removeWaveGraph(last, 7), [{ ...graphs[0], signals: [] }]);
  assert.equal(graphs[0].signals.length, 1);

  // Moved to another window: the new mount gets the graphs and the zoomed range back.
  const storage = memoryStorage();
  const host = stateCall(storage);
  const first = waveViewSession(host);
  assert.deepEqual(await first.restore(), { status: "none", view: null });
  assert.equal(await first.save(stored), true);
  assert.deepEqual([...storage.kept.keys()], [STATE_KEY]);
  const moved = waveViewSession(host);
  const { status, view: again } = await moved.restore();
  assert.equal(status, "found");
  assert.deepEqual(again, stored);
  assert.deepEqual((await waveViewSession(stateCall(storage)).restore()).view, stored, "a restarted Host reads the stored view");
  // The remembered range follows the rule of a new run: kept where the result has rows.
  assert.deepEqual(keepView(again.view, again.full, [0, 0.0015]), [0.001, 0.0015]);
  assert.deepEqual(keepSignals(again.graphs, [{ name: "L1_A" }]).map(graph => graph.signals.length), [0, 1]);

  // A slow read only tells the screen it is waiting; the view still arrives. Presses no longer drop it.
  let reply;
  let waiting = 0;
  const slow = waveViewSession(async op => (op === "readWaveView" ? new Promise(resolve => { reply = resolve; }) : { stored: true }));
  const late = slow.restore(() => waiting++, 5);
  await new Promise(resolve => setTimeout(resolve, 20));
  assert.equal(waiting, 1);
  reply({ view: stored });
  assert.deepEqual(await late, { status: "found", view: stored });
  // A read that failed is told apart from a missing view, so the screen does not overwrite it.
  const failing = waveViewSession(async () => { throw new Error("offline"); });
  assert.deepEqual(await failing.restore(), { status: "failed", view: null });
  assert.equal(await failing.save(stored), false);
});

test("a remembered X range and cursor follow the circuit, across runs and screen mounts", async () => {
  const storage = memoryStorage();
  const short = [0, 0.001];
  const long = [0, 0.01];
  const view = [0.0008, 0.001];
  const cursor = [0.00085, 0.00095];
  const sourceKey = waveViewSourceKey({ file: "C:\\circuits\\A.litzsim", runId: "first" });
  await waveViewSession(stateCall(storage)).save({ sourceKey, full: short, view, cursor, cursorsOn: true, tableCollapsed: true });
  const { view: remembered } = await waveViewSession(stateCall(storage)).restore();
  assert.equal(remembered.tableCollapsed, true);
  assert.equal(remembered.pointerOnAllGraphs, false);
  assert.equal(remembered.showCursorValues, false);
  for (const [pointerOnAllGraphs, showCursorValues] of [[true, false], [false, true], [true, true]]) {
    await waveViewSession(stateCall(storage)).save({ ...remembered, cursorsOn: false, pointerOnAllGraphs, showCursorValues });
    const { view: restored } = await waveViewSession(stateCall(storage)).restore();
    assert.equal(restored.pointerOnAllGraphs, pointerOnAllGraphs);
    assert.equal(restored.showCursorValues, showCursorValues);
  }
  assert.deepEqual(waveTimeView(remembered, long, waveViewSourceKey({ file: "c:/circuits/a.litzsim", runId: "second" })), { view, cursor });
  const reset = { view: long, cursor: [long[1] / 3, (2 * long[1]) / 3] };
  assert.deepEqual(waveTimeView(remembered, long, waveViewSourceKey({ file: "c:/circuits/b.litzsim" })), reset);
  assert.deepEqual(waveTimeView(remembered, long, waveViewSourceKey({ waveFile: "c:/circuits/a.litzsim" })), reset);
  assert.deepEqual(waveTimeView(waveViewSettings({ full: short, view, cursor }), long, sourceKey), reset);
  assert.deepEqual(waveTimeView(remembered, [0, 0.0005], sourceKey), {
    view: [0, 0.0005], cursor: [0.0005, 0.0005],
  });
});

test("file-bound waveforms restore only their circuit's result and graph settings", async () => {
  const open = screenChannels();
  const storage = memoryStorage();
  // The SDK's 128-byte storage-key limit also applies to deeply nested files.
  const bottom = "긴 폴더/".repeat(45) + "buck.litzsim";
  const [a, b] = ["C:/a/" + bottom, "C:/b/" + bottom];
  const host = stateCall(storage);
  const publisher = resultPublisher({ storage, channel: open(), call: host });
  await publisher.publish({ file: a, runId: "a", elapsedMs: 120 });
  await publisher.publish({ file: b, runId: "b", elapsedMs: 360 });
  const scoped = resultSession(storage, undefined, a, circuitResult(stateCall(storage)));
  assert.equal(scoped.receive({ file: b, runId: "b", at: Date.now() + 1000 }), null);
  const { runId, elapsedMs } = await scoped.restore(0);
  assert.deepEqual({ runId, elapsedMs }, { runId: "a", elapsedMs: 120 });
  assert.equal((await resultSession(storage).restore(0)).runId, "b");

  const runRef = { file: "../example/buck.litzsim", runId: "other" };
  const signal = { name: "VC_V", unit: "V" };
  const saved = { graphs: [{ signals: [signal, { ...signal, runRef }, { ...signal, runRef },
    { ...signal, runRef: { ...runRef, file: "C:/example/buck.litzsim" } }] }] };
  await waveViewSession(host, a).save(saved);
  await waveViewSession(host, b).save({ graphs: [{ signals: [{ name: "I_A", unit: "A" }] }] });
  const { view: aView } = await waveViewSession(stateCall(storage), a).restore();
  assert.deepEqual(aView.graphs[0].signals.map(trace => trace.runRef ?? null), [null, runRef]);
  assert.equal(keepSignals(aView.graphs, [signal])[0].signals.length, 1);
  assert.equal((await waveViewSession(stateCall(storage), b).restore()).view.graphs[0].signals[0].name, "I_A");
  assert.equal((await waveViewSession(stateCall(storage)).restore()).status, "none");
  assert.ok([...storage.kept.keys()].every(key => Buffer.byteLength(key) <= 128));
  // Versions before per-circuit views kept one view, bound to its circuit by the source key.
  const legacy = waveViewSettings({ ...saved, sourceKey: waveViewSourceKey({ file: a }) });
  const onlyLegacy = { get: async key => key === WAVE_VIEW_KEY ? legacy : undefined };
  assert.equal((await waveViewSession(stateCall(onlyLegacy), a).restore()).view.sourceKey, legacy.sourceKey);
  assert.equal((await waveViewSession(stateCall(onlyLegacy), b).restore()).status, "none");
});

test("working revision yields to the disk when its circuit screen closes", { timeout: 1000 }, async t => {
  const open = screenChannels();
  const editor = open();
  const file = "C:/work/buck.litzsim";
  const disconnect = editor.subscribe(message => {
    if (message.type === "circuitQuery") editor.post(circuitSignal(file, "working", "working-inputs"));
  });
  const revisions = [];
  const disk = Promise.withResolvers();
  let inspections = 0;
  const stop = watchCircuitRevision({
    channel: open(),
    async call(operation, input) {
      assert.equal(operation, "inspect");
      assert.equal(input.file, file);
      inspections += 1;
      return { revision: "saved", simulationRevision: "saved-inputs", diskRevision: "disk" };
    },
  }, file, (value, simulationRevision) => {
    revisions.push([value, simulationRevision]);
    if (value === "saved") disk.resolve();
  }, 10, 0);
  t.after(stop);
  assert.deepEqual(revisions, [["working", "working-inputs"]]);
  assert.equal(inspections, 0);
  disconnect();
  await disk.promise;
  assert.deepEqual(revisions.at(-1), ["saved", "saved-inputs"]);
});

test("the file picker starts in the open circuit's folder and routes the chosen Host path to a file-bound circuit screen", async () => {
  const path = "C:\\Work\\Buck.litzsim";
  let selected = path;
  let task;
  let allowed = true;
  let located = { ok: true, directory: "C:\\Work\\deep" };
  const requests = [];
  const errors = [];
  const starts = [];
  const { openCircuit: open } = fileCommands({
    currentFile: () => "C:\\Work\\deep\\Now.litzsim",
    adapter: {
      async call(operation, input) {
        assert.deepEqual([operation, input], ["pickLocation", { file: "C:\\Work\\deep\\Now.litzsim" }]);
        if (located instanceof Error) throw located;
        return located;
      },
      pickCircuit: async initialPath => {
        starts.push(initialPath);
        return selected;
      },
      openCircuit(file) {
        const [id, options] = circuitTab(file);
        requests.push({ id, options });
        return allowed;
      },
    },
    perform: action => { task = action(); },
    setError: message => errors.push(message),
  });
  open();
  await task;
  assert.deepEqual(requests, [{ id: "main", options: { file: path } }]);
  selected = null;
  open();
  await task;
  assert.equal(requests.length, 1);
  selected = path;
  allowed = false;
  open();
  await task;
  assert.equal(errors.length, 1);
  // Without a readable start folder the Host's default place applies.
  located = new Error("LitzSim request expired.");
  open();
  await task;
  assert.deepEqual(starts, ["C:\\Work\\deep", "C:\\Work\\deep", "C:\\Work\\deep", null]);
});

test("예제… sends an open or a later start tab to its examples once and leaves no request behind", async () => {
  const storage = { ...memoryStorage(), delete: async key => { storage.kept.delete(key); } };
  const listeners = new Set();
  const channel = {
    post: message => listeners.forEach(listener => listener(structuredClone(message))),
    subscribe: listener => { listeners.add(listener); return () => listeners.delete(listener); },
  };
  const tabs = [];
  let opens = true;
  const button = { storage, channel, openStart: () => { tabs.push(startTab()); return opens; } };
  const settle = () => new Promise(resolve => setTimeout(resolve, 0));
  let now = 1000;

  // An open start tab, whatever its view, follows the signal.
  let shown = 0;
  const stop = watchExamplesRequests({ storage, channel }, () => shown++, () => now);
  assert.equal(await openExamples(button, now), true);
  await settle();
  assert.equal(shown, 1);
  assert.deepEqual(tabs, [["main"]]);
  assert.equal(storage.kept.has(EXAMPLES_REQUEST_KEY), false);
  stop();
  channel.post({ type: "showExamples" });
  assert.equal(shown, 1);

  // A closed start tab opens later and finds the request; a tab opened another time does not.
  assert.equal(await openExamples(button, now), true);
  now += EXAMPLES_REQUEST_MS - 1;
  shown = 0;
  watchExamplesRequests({ storage }, () => shown++, () => now)();
  await settle();
  assert.equal(shown, 0, "an unmounted tab ignores its own late read");
  watchExamplesRequests({ storage }, () => shown++, () => now);
  await settle();
  assert.equal(shown, 1);
  watchExamplesRequests({ storage }, () => shown++, () => now);
  await settle();
  assert.equal(shown, 1);

  await openExamples(button, now);
  now += EXAMPLES_REQUEST_MS;
  watchExamplesRequests({ storage }, () => shown++, () => now);
  await settle();
  assert.equal(shown, 1, "a request older than a slow load is dropped");
  assert.equal(storage.kept.has(EXAMPLES_REQUEST_KEY), false);

  // A refused tab keeps no request for a start tab opened later.
  opens = false;
  assert.equal(await openExamples(button, now), false);
  assert.equal(storage.kept.has(EXAMPLES_REQUEST_KEY), false);
  // A Host without storage or channel still opens the tab.
  opens = true;
  assert.equal(await openExamples({ openStart: button.openStart }, now), true);
  assert.equal(tabs.length, 5);
});

test("progress opens a missing waveform tab once after publication or completion", async () => {
  const file = "C:\\Work\\Buck.litzsim";
  const requests = [];
  const errors = [];
  let canOpen = true;
  async function openScreen(file, flags) {
    const [id, options] = waveformTab(file, flags);
    requests.push({ id, options });
    return canOpen;
  }
  const latestRun = { current: null };
  const runFile = { current: null };
  let task;
  let rejectStart = false;
  let runNumber = 0;
  const handlers = runCommands({
    adapter: { openScreen, async call(op, input) {
      assert.equal(input.file, file);
      if (op === "prepareWaveformOpen") return { file };
      assert.equal(op, "start");
      if (rejectStart) throw Object.assign(new Error("Already running"), { code: "runInProgress" });
      return { runId: `run-${++runNumber}`, state: "running" };
    } },
    withCommittedInputs: action => { task = action(); },
    refreshDisk: async () => true,
    latest: { current: { sheet: { layout: {} }, storage: { file } } },
    lockedUntil: { current: 0 }, setStart() {},
    updateRun(next, target = runFile.current) { latestRun.current = next; runFile.current = target; },
    setError: message => errors.push(message),
    latestRun, runFile, waveformRequestedFor: { current: null },
  });

  const poll = async (status, revealAt = latestRun.current.timing.revealAt) => {
    handlers.acceptRunStatus({ runId: latestRun.current.runId, ...status }, revealAt, { fromPoll: true });
    await Promise.resolve();
    await Promise.resolve();
  };
  const expected = { id: "waveform", options: { beside: true, file, ifAbsent: true, preserveFocus: true } };

  handlers.startRun();
  await task;
  assert.equal(requests.length, 0);
  await poll({ state: "running", writtenTime: null });
  assert.equal(requests.length, 0);
  await poll({ state: "failed", error: { code: "invalidCircuit", targetId: "VC.p" } });
  assert.equal(latestRun.current.error.code, "invalidCircuit");
  assert.equal(requests.length, 0);

  handlers.startRun();
  await task;
  await poll({ state: "running", writtenTime: 0 }, latestRun.current.timing.revealAt - 1);
  assert.equal(requests.length, 0);
  await poll({ state: "running", writtenTime: 0 });
  assert.deepEqual(requests, [expected]);
  await poll({ state: "running", writtenTime: 0.001 });
  await poll({ state: "completed", writtenTime: 0.005 });
  assert.deepEqual(requests, [expected]);

  handlers.startRun();
  await task;
  canOpen = false;
  await poll({ state: "completed" });
  assert.deepEqual(requests, [expected, expected]);
  assert.deepEqual(errors, []);

  rejectStart = true;
  handlers.startRun();
  await task;
  assert.equal(requests.length, 2);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /이미 실행 중입니다/);

  await handlers.showWaveform(file);
  assert.deepEqual(requests.at(-1), { id: "waveform", options: { beside: true, file, ifAbsent: undefined, preserveFocus: undefined } });
  assert.match(errors.at(-1), /파형 화면을 열 수 없습니다/);
});

/** Plugin storage with the Host's limits: 128 keys, 64 KiB a value, 1 MiB in all. */
function limitedStorage(entries = {}) {
  const kept = new Map(Object.entries(entries));
  const size = map => Buffer.byteLength(JSON.stringify(Object.fromEntries(map)));
  return {
    kept,
    get: async key => structuredClone(kept.get(key)),
    async set(key, value) {
      if (Buffer.byteLength(JSON.stringify(value)) > 64 * 1024) throw new Error("storage_limit value");
      const next = new Map(kept).set(key, structuredClone(value));
      if (next.size > 128 || size(next) > 1024 * 1024) throw new Error("storage_limit");
      kept.set(key, next.get(key));
    },
    delete: async key => { kept.delete(key); },
  };
}

const storageCircuits = storage => storage.kept.get(STATE_KEY).circuits.map(entry => entry.file);

test("per-circuit views stay within the storage limits, and a full storage recovers on update (#981)", async () => {
  const view = (name, label = name) => ({ graphs: [{ signals: [{ name, unit: "V", label }] }] });
  const name = value => value?.graphs[0].signals[0].name;
  const file = i => `C:/work/c${i}.litzsim`;

  // Many circuits: one key, the newest circuits kept, and never past the value limit.
  const storage = limitedStorage();
  const host = circuitStates(storage);
  for (let i = 0; i < 100; i++) assert.equal(await host.saveView(file(i), view("V" + i, "출력 전압 ".repeat(20))), true);
  assert.deepEqual([...storage.kept.keys()], [STATE_KEY]);
  const { circuits } = storage.kept.get(STATE_KEY);
  assert.ok(circuits.length <= MAX_CIRCUITS && Buffer.byteLength(JSON.stringify(storage.kept.get(STATE_KEY))) <= MAX_STATE_BYTES);
  assert.equal(circuits[0].file, file(99));
  const restarted = circuitStates(storage);
  assert.equal(name(await restarted.readView(file(99))), "V99");
  assert.equal(await restarted.readView(file(0)), null, "the least recently changed circuit went first");

  // An install of 0.13.2 that reached 128 keys: its fixed keys, two circuits it still knows and dead keys.
  const [known, recent] = ["C:/old/known.litzsim", "C:/old/recent.litzsim"];
  const legacy = {
    recentCircuitPaths: [recent], lastResult: { file: known, runId: "r1", at: 1 }, editorView: {},
    [circuitStorageKey(WAVE_VIEW_KEY, known)]: { file: known, view: view("VK") },
    [circuitStorageKey(RESULT_KEY, known)]: { file: known, runId: "r1", at: 1 },
    [circuitStorageKey(WAVE_VIEW_KEY, recent)]: { file: recent, view: view("VR") },
  };
  for (let i = 0; Object.keys(legacy).length < 128; i++) legacy[`waveformView:dead${i}`] = { file: `C:/gone/${i}.litzsim`, view: {} };
  const full = limitedStorage(legacy);
  await assert.rejects(full.set(circuitStorageKey(WAVE_VIEW_KEY, "C:/new/fresh.litzsim"), {}), /storage_limit/);
  const updated = circuitStates(full);
  assert.equal(await updated.saveView("C:/new/fresh.litzsim", view("VF")), true, "a circuit first shown after the storage filled");
  assert.deepEqual((await updated.readPaths()), [recent]);
  assert.equal(name(await updated.readView(known)), "VK", "an old per-circuit view is read and kept");
  assert.equal((await updated.readResult(known)).runId, "r1");
  await updated.adoptAll([recent]);
  assert.equal(full.kept.size, 125, "the moved keys are gone");
  for (const key of [circuitStorageKey(WAVE_VIEW_KEY, known), circuitStorageKey(RESULT_KEY, known), circuitStorageKey(WAVE_VIEW_KEY, recent)]) {
    assert.equal(full.kept.has(key), false);
  }
  const reread = circuitStates(full);
  assert.deepEqual(await Promise.all(["C:/new/fresh.litzsim", known, recent].map(async path => name(await reread.readView(path)))), ["VF", "VK", "VR"]);
  // Without the fixed key, the old keys of the circuit in use make room for it.
  const { recentCircuitPaths: _, ...noFixed } = legacy;
  const crowded = limitedStorage({ ...noFixed, filler: 1 });
  assert.equal(await circuitStates(crowded).saveView(known, view("VK2")), true);
  assert.equal(name(await circuitStates(crowded).readView(known)), "VK2");

  // 20 recent circuits whose old views and results together pass the value limit. The Host
  // moves them in at its start; those left out for room keep their old keys, also after one of
  // them is opened again and the Host restarts. No circuit loses its view or result.
  const wide = i => ({ graphs: Array.from({ length: 8 }, (_, g) => ({ signals: Array.from({ length: 4 }, (_, s) => ({ name: `W${i}_${g}_${s}`, unit: "V", label: "출력 전압 측정 신호" })) })) });
  const recents = Array.from({ length: 20 }, (_, i) => `C:/wide/c${i}.litzsim`);
  const old = { recentCircuitPaths: recents };
  recents.forEach((path, i) => Object.assign(old, {
    [circuitStorageKey(WAVE_VIEW_KEY, path)]: { file: path, view: wide(i) },
    [circuitStorageKey(RESULT_KEY, path)]: { file: path, runId: "r" + i, at: i },
  }));
  for (let i = 0; Object.keys(old).length < 128; i++) old[`waveformView:dead${i}`] = { file: `C:/gone/${i}.litzsim`, view: {} };
  const wideStorage = limitedStorage(old);
  const start = async () => {
    const states = circuitStates(wideStorage);
    await states.readPaths().then(paths => states.adoptAll(paths));
    return states;
  };
  const everyCircuit = async () => {
    const states = circuitStates(wideStorage);
    return Promise.all(recents.map(async path => [name(await states.readView(path)), (await states.readResult(path))?.runId]));
  };
  const expected = recents.map((_, i) => [`W${i}_0_0`, "r" + i]);
  await start();
  const movedIn = storageCircuits(wideStorage);
  assert.ok(movedIn.length > 0 && movedIn.length < 20, "only part of them fits");
  assert.ok(Buffer.byteLength(JSON.stringify(wideStorage.kept.get(STATE_KEY))) <= MAX_STATE_BYTES);
  const left = recents.filter(path => !movedIn.includes(path));
  assert.ok(left.every(path => wideStorage.kept.has(circuitStorageKey(WAVE_VIEW_KEY, path)) && wideStorage.kept.has(circuitStorageKey(RESULT_KEY, path))));
  assert.ok(movedIn.every(path => !wideStorage.kept.has(circuitStorageKey(WAVE_VIEW_KEY, path))), "the moved ones free their keys");
  assert.equal(name(await circuitStates(wideStorage).readView(left.at(-1))), `W${recents.indexOf(left.at(-1))}_0_0`, "a circuit left out opens again");
  await start();
  assert.deepEqual(storageCircuits(wideStorage), movedIn, "opening it pushes no other circuit out");
  assert.deepEqual(await everyCircuit(), expected);

  // Review case: 32 circuits in use and a recent circuit with only an old key, opened in the editor alone.
  const busy = limitedStorage({ [circuitStorageKey(WAVE_VIEW_KEY, file(40))]: { file: file(40), view: view("V40") } });
  const busyHost = circuitStates(busy);
  for (let i = 0; i < MAX_CIRCUITS; i++) await busyHost.saveView(file(i), view("V" + i));
  await busyHost.writePaths([file(40)]);
  const busyStart = circuitStates(busy);
  await busyStart.readPaths().then(paths => busyStart.adoptAll(paths));
  assert.equal(name(await circuitStates(busy).readView(file(40))), "V40", "after a restart");

  // A view alone past the value limit fails by itself; the other circuits keep theirs.
  const huge = { graphs: Array.from({ length: 16 }, (_, g) => ({ signals: Array.from({ length: 32 }, (_, s) => ({ name: `S${g}_${s}`.padEnd(120, "x"), unit: "V" })) })) };
  assert.equal(await busyHost.saveView(file(50), huge), false);
  assert.equal(storageCircuits(busy).length, MAX_CIRCUITS);
  assert.equal(name(await circuitStates(busy).readView(file(1))), "V1");
  assert.equal(name(await busyHost.readView(file(50))), "S0_0".padEnd(120, "x"), "this Host session still has it");

  // When old keys were deleted to make room and the value is still refused, they come back;
  // when they cannot, this Host session keeps what they held.
  const lone = "C:/old/lone.litzsim";
  const loneKeys = { [circuitStorageKey(WAVE_VIEW_KEY, lone)]: { file: lone, view: view("VL") }, [circuitStorageKey(RESULT_KEY, lone)]: { file: lone, runId: "rl", at: 1 } };
  const refusing = (entries, refuse) => {
    const store = limitedStorage(entries);
    const set = store.set;
    return Object.assign(store, { set: async (key, value) => { if (refuse(key)) throw new Error("disk"); return set(key, value); } });
  };
  const putBack = refusing(loneKeys, key => key === STATE_KEY);
  assert.equal(name(await circuitStates(putBack).readView(lone)), "VL");
  assert.deepEqual([...putBack.kept.keys()], Object.keys(loneKeys), "the old keys are written back");
  const lost = refusing(loneKeys, () => true);
  const lostHost = circuitStates(lost);
  assert.equal(name(await lostHost.readView(lone)), "VL");
  assert.equal(lost.kept.size, 0);
  assert.deepEqual([name(await lostHost.readView(lone)), (await lostHost.readResult(lone))?.runId], ["VL", "rl"]);

  // Screens of two windows and the recent list write at the same time through one Host: none is lost.
  const sharedStorage = limitedStorage();
  const shared = circuitStates(sharedStorage);
  assert.deepEqual(await Promise.all([
    shared.saveView(file(1), view("A1")), shared.saveView(file(2), view("B1")), shared.writePaths([file(1), file(2)]),
    shared.saveResult({ file: file(2), runId: "b", at: 2 }), shared.saveView(file(1), view("A2")),
  ]), [true, true, undefined, true, true]);
  const after = circuitStates(sharedStorage);
  assert.deepEqual(await after.readPaths(), [file(1), file(2)]);
  assert.deepEqual([name(await after.readView(file(1))), name(await after.readView(file(2))), (await after.readResult(file(2))).runId], ["A2", "B1", "b"]);
});

test("a view the storage refuses still reaches a screen mounted later, and the chosen run follows it (#981)", async () => {
  const file = "C:/work/buck.litzsim";
  const refusing = { get: async () => undefined, set: async () => { throw new Error("storage_limit"); }, delete: async () => {} };
  const host = stateCall(refusing);
  const run = { runId: "older", attemptId: "newest", previousId: null };
  const view = { graphs: [{ signals: [{ name: "VC_V", unit: "V" }] }], cursorsOn: true, cursor: [0, 1], run };
  assert.equal(await waveViewSession(host, file).save(view), false, "the screen is told, to show its notice");
  const { status, view: moved } = await waveViewSession(host, file).restore();
  assert.equal(status, "found", "the window it moved to gets the last view from the Host");
  assert.deepEqual([moved.graphs[0].signals[0].name, moved.cursorsOn, moved.run], ["VC_V", true, run]);
  assert.equal((await waveViewSession(stateCall(refusing), file).restore()).status, "none", "only a Host restart loses it");

  // The restored choice keeps the older run while no newer run started; a new run or a deleted one ends it.
  const runs = [{ runId: "newest", state: "completed" }, { runId: "older", state: "completed" }];
  const current = { file, ...moved.run };
  assert.equal(chooseWaveformRun(runs, { current, preferred: "newest", circuitFile: file, attemptId: "newest" }).runId, "older");
  const next = [{ runId: "next", state: "running" }, ...runs];
  assert.equal(chooseWaveformRun(next, { current, preferred: "newest", circuitFile: file, attemptId: "next" }).runId, "next");
  assert.equal(chooseWaveformRun(runs.slice(0, 1), { current, preferred: "newest", circuitFile: file, attemptId: "newest" }).runId, "newest");
  assert.equal(waveViewSettings({ run: { runId: 3 } }).run, null);
});

test("renaming a circuit moves saved graphs with the waveform screen closed", async () => {
  const storage = memoryStorage();
  const host = stateCall(storage);
  const restore = async file => (await waveViewSession(stateCall(storage), file).restore()).view;
  const from = "C:/work/buck.litzsim";
  const to = "C:/work/buck-renamed.litzsim";
  const save = { graphs: [{ signals: [{ name: "VC_V", label: "output" }] }],
    sourceKey: waveViewSourceKey({ file: from }), view: [1, 2], full: [0, 3], run: { runId: "old" } };
  await waveViewSession(host, from).save(save);
  const before = { request: 1, path: from, actionId: "" };
  const change = fileOpenRequest({ ...before, path: to }, before);
  assert.equal(change.kind, "moved");
  await host("moveWaveView", { from: change.from, to: change.path });
  const restored = await restore(to);
  assert.equal(restored.graphs[0].signals[0].label, "output");
  assert.equal(restored.sourceKey, waveViewSourceKey({ file: to }));
  assert.deepEqual(restored.view, [1, 2]);
  assert.equal(restored.run, null, "the runs stay with the old path");
  assert.equal(await restore(from), null);
  assert.equal((await waveViewSession(host, from).restore()).view, null);
  // A deleted circuit formerly used the destination name and left a different view.
  await waveViewSession(host, from).save(save);
  await waveViewSession(host, to).save({ graphs: [{ signals: [{ name: "V_B", label: "old B" }] }] });
  await waveViewSession(host).save({ ...save, graphs: [] });
  await host("moveWaveView", { from, to });
  await host("moveWaveView", { from, to });
  assert.equal((await restore(to)).graphs[0].signals[0].label, "output");
  assert.equal(await restore(from), null);

  await waveViewSession(host, from).save(save);
  const full = { ...storage, set: async () => { throw new Error("storage limit"); } };
  await assert.rejects(stateCall(full)("moveWaveView", { from, to: "C:/work/another.litzsim" }), /storage limit/);
  assert.equal((await restore(from)).graphs[0].signals[0].label, "output");
});

test("the selected execution's state is available without enabling partial plotting", () => {
  const file = "C:/work/buck.litzsim";
  const completed = { runId: "complete", state: "completed", channels: [{ name: "VC_V" }] };
  const active = { runId: "active", state: "running", channels: completed.channels, writtenTime: 0.001 };
  const stopped = { runId: "stopped", state: "canceled" };
  const retained = { ...active, runId: "retained", state: "canceled" };
  const failed = { runId: "failed", state: "failed" };
  const listing = [active, stopped, failed, completed];
  assert.deepEqual(waveformChoices(listing, file).map(item => item.runId),
    ["active", "stopped", "failed", "complete"]);
  assert.deepEqual(waveformChoices(listing, null), [completed]);

  const recorded = keptChannels => ({ ...completed, recording: { convention: "leftRight", keptChannels } });
  assert.match(recordingDetail(recorded(["Hz_out", "PD_out", "TH_out"])), /^Hz_out, PD_out, TH_out .*전환 직전.*어느 시각/);
  assert.equal(recordingDetail(recorded([])), null);
  for (const old of [completed, retained]) assert.match(recordingDetail(old), /기록 방식을 알 수 없/);
  for (const empty of [failed, stopped]) assert.equal(recordingDetail(empty), null);

  for (const [persisted, report, label, plottable] of [
    [active, null, "실행 중", true],
    [active, { file, runId: active.runId, state: "stopping" }, "중지하는 중", true],
    [{ ...active, writtenTime: undefined }, null, "실행 중", false],
    [stopped, { file, runId: stopped.runId, state: "running" }, "중지됨", false],
    [retained, { file, runId: retained.runId, state: "running" }, "중지됨", true],
    [active, { file: "C:/other/buck.litzsim", runId: active.runId, state: "stopping" }, "실행 중", true],
    [failed, { file, runId: active.runId, state: "running" }, "실행 실패", false],
  ]) {
    const { run, status } = waveformRunSelection(persisted, file, report);
    const display = runDisplay(status, Date.now());
    assert.equal(run, plottable ? persisted : null);
    assert.equal(display.finish ?? display.wave, label);
  }
  const { run, status } = waveformRunSelection(completed, file, { ...active, file });
  assert.equal(run, completed);
  assert.equal(runDisplay(status, Date.now()).finish, "완료");

  for (const writtenTime of [0, 0.001, -1, NaN, "0.001"]) {
    const signal = runSignal(file, { ...active, writtenTime });
    const expected = typeof writtenTime === "number" && writtenTime >= 0 ? writtenTime : undefined;
    assert.equal(signal.writtenTime, expected);
    assert.equal(readSignal({ ...signal, writtenTime }).writtenTime, expected);
  }
});

test("the waveform axis keeps the configured recording interval across run states", () => {
  for (const state of ["running", "stopping", "canceled", "completed"]) {
    assert.deepEqual(waveformTimeRange({
      state, outputStart: 0.12, stopTime: 0.14, timeRange: [0.121, 0.13],
    }), [0.12, 0.14]);
  }
  assert.deepEqual(waveformTimeRange({ state: "running", stopTime: 0.14 }), [0, 0.14]);
  assert.deepEqual(waveformTimeRange({ state: "completed", timeRange: [0.121, 0.14] }), [0.121, 0.14]);
});

test("dragging defers visible traces and extrema through partial, completed and canceled updates", async () => {
  const view = { channels: ["VC_V"], from_s: 0.2, to_s: 0.4, pixels: 450 };
  const extrema = { from_s: 0, to_s: 1, pixels: 1 };
  const live = { closed: false, drag: null, seq: 0, runKey: "run", streaming: true };
  const start = call => {
    const request = { seq: live.seq, runKey: live.runKey };
    return readWaveFrame(call, view, () => canRefreshWave(live, request), () => extrema);
  };
  for (const state of ["running", "completed", "canceled"]) {
    const calls = [];
    const response = { channels: [], writtenTime: state === "completed" ? 1 : 0.5, complete: state === "completed" };
    const pendingExtrema = Promise.withResolvers();
    const read = async (op, params) => {
      calls.push([op, params]);
      return params.pixels === 1 ? pendingExtrema.promise : response;
    };
    live.streaming = true;
    const inFlight = start(read);
    await Promise.resolve();
    assert.equal(calls.length, 2, "hold the second reply in flight");
    live.drag = {};
    live.streaming = state === "running";
    pendingExtrema.resolve(response);
    assert.equal(await inFlight, null, "a late extrema reply cannot publish a frame during a drag");
    calls.length = 0;
    assert.equal(await start(read), null);
    assert.deepEqual(calls, [], "neither query starts until release");
    live.drag = null;
    live.seq += 1;
    assert.deepEqual(await start(read), { trace: response, extrema: response });
    assert.deepEqual(calls, [["wave", { ...view, pointFormat: "f64le", compactRows: true }], ["wave", { ...view, ...extrema }]]);
  }

  const pendingTrace = Promise.withResolvers();
  const read = start(() => pendingTrace.promise);
  live.drag = {};
  pendingTrace.resolve({ writtenTime: 1, complete: true });
  assert.equal(await read, null, "a late trace reply cannot start an extrema query while held");

  live.drag = null;
  const late = Promise.withResolvers();
  let shown;
  const publish = async call => {
    const frame = await start(call);
    if (frame) shown = frame.trace;
  };
  const old = publish(() => late.promise);
  live.seq += 1;
  const latest = { channels: [], writtenTime: 2, complete: true };
  await publish(async () => latest);
  late.resolve({ channels: [], writtenTime: 1, complete: true });
  await old;
  assert.equal(shown, latest, "an older trace cannot replace the final frame after release");
});

test("a managed waveform locates its recorded circuit without changing the Host's path spelling", async () => {
  const runId = "20261211-101500-12";
  for (const directory of ["C:/Project/Root/", "D:\\", "\\\\Share\\Project\\Mixed/"]) {
    const waveFile = directory + "Runs\\Pfc.Circuit/" + runId + "/Result.LitzWave";
    const load = async (operation, args) => {
      assert.equal(operation, "waveInfo");
      assert.deepEqual(args, { waveFile });
      return { circuit: "Pfc.Circuit.litzsim" };
    };
    assert.equal(await recordedCircuit(load, waveFile), directory + "Pfc.Circuit.litzsim");
  }
  const waveform = "D:/runs/Pfc.Circuit/" + runId + "/result.litzwave";
  for (const circuit of [undefined, "", "../other.litzsim", "other\\Pfc.litzsim", "C:other.litzsim"]) {
    assert.equal(await recordedCircuit(async () => ({ circuit }), waveform), null);
  }
  assert.equal(await recordedCircuit(async () => { throw new Error("unknown run"); }, waveform), null);
  let requested = false;
  assert.equal(await recordedCircuit(async () => { requested = true; }, "D:/export.litzwave"), null);
  assert.equal(requested, false);
});

test("a newly admitted run replaces a completed waveform before result publication", () => {
  const circuitFile = "buck.litzsim";
  const history = [{ runId: "2", state: "completed" }, { runId: "1", state: "completed" }];
  const next = { runId: "3", state: "running" };
  const list = [next, ...history];
  const options = { circuitFile, preferred: "2", attemptId: "3" };
  assert.equal(chooseWaveformRun([next], { circuitFile }).runId, "3");
  const before = chooseWaveformRun(history, { circuitFile, preferred: "2" });
  const following = chooseWaveformRun(list, { ...options, current: before });
  assert.equal(following.runId, "3");
  const manual = chooseWaveformRun(list, { ...options, current: following, requested: "1" });
  assert.equal(chooseWaveformRun([{ ...next, writtenTime: 0 }, ...history], { ...options, current: manual }).runId, "1");
  const finished = [{ ...next, state: "completed" }, ...history];
  const missing = { ...finished[0], resultError: { code: "missing", target: "result.litzwave" } };
  const chosen = chooseWaveformRun([missing, ...history], { ...options, preferred: "3", current: following });
  assert.equal(chosen.runId, "3");
  assert.deepEqual(waveformRunSelection(missing, circuitFile), { run: null, status: missing });
  const after = chooseWaveformRun(finished, { ...options, preferred: "3", current: manual });
  assert.equal(after.runId, "1");
  assert.equal(chooseWaveformRun([{ ...next, runId: "4" }, ...finished],
    { ...options, attemptId: "4", current: after }).runId, "4");
});

test("an empty attempt restores the exact prior run, a stopped recording stays selected", () => {
  const history = [{ runId: "2", state: "completed" }, { runId: "1", state: "completed" }];
  const options = { circuitFile: "buck.litzsim", preferred: "2", attemptId: "3" };
  const next = { runId: "3", state: "running" };
  const current = chooseWaveformRun([next, ...history], { ...options, current: { runId: "1" } });
  for (const state of ["failed", "canceled"]) {
    assert.equal(chooseWaveformRun([{ ...next, state }, ...history], { ...options, current }).runId, "1");
  }
  assert.equal(chooseWaveformRun([{ ...next, state: "canceled", writtenTime: 0 }, ...history],
    { ...options, current }).runId, "3");
});

test("a run started elsewhere is followed from the newest result only; an older run stays and one notice names the last result", () => {
  const circuitFile = "buck.litzsim";
  const run = (n, state = "completed", more = {}) => ({ runId: `20261230-10000${n}`, state, ...more });
  const id = n => run(n).runId;
  // Nothing here was started by a screen after run 1, which one published.
  const choose = (runs, current, more = {}) => chooseWaveformRun(runs, { circuitFile, preferred: id(1), attemptId: id(1), current, ...more });
  const reopened = choice => ({ file: circuitFile, ...waveViewSettings({ run: choice }).run });
  const one = [run(1)];
  const start = choose(one, null);
  assert.deepEqual([start.runId, start.picked], [id(1), false]);
  const summary = (runs, choice) => [choice.runId, unseenResult(runs, choice)?.runId];

  // The newest result: running, then done, failed or stopped with and without rows.
  const following = choose([run(2, "running"), ...one], start);
  assert.equal(following.runId, id(2));
  for (const [state, more, shown] of [["completed", {}, 2], ["canceled", { writtenTime: 1 }, 2], ["canceled", {}, 1], ["failed", {}, 1]]) {
    const runs = [run(2, state, more), ...one];
    for (const current of [following, start]) {
      const next = choose(runs, current);
      assert.deepEqual(summary(runs, next), [id(shown), undefined], state);
      assert.equal(choose([run(3), ...runs], next).runId, id(3), "and goes on following");
    }
  }
  // Two runs between two readings of the list, the later one without a result.
  assert.equal(choose([run(3, "failed"), run(2), ...one], start).runId, id(2));
  // A tab closed meanwhile restores the choice; a result stored by a screen is older than the list.
  assert.equal(choose([run(2), ...one], reopened(start)).runId, id(2));
  assert.equal(choose([run(2), ...one], null).runId, id(2), "nor does a tab opened for the first time show the stored one");

  // An older run the user picked.
  const two = [run(2), ...one];
  const picked = choose(two, choose(two, start), { requested: id(1) });
  assert.deepEqual(summary(two, picked), [id(1), undefined], "the results in the table when it was picked are no news");
  const running = [run(3, "running"), ...two];
  assert.deepEqual(summary(running, choose(running, picked)), [id(1), undefined]);
  for (const state of ["failed", "canceled"]) assert.deepEqual(summary([run(3, state), ...two], picked), [id(1), undefined]);
  const three = [run(3), ...two];
  const kept = choose(three, picked);
  assert.deepEqual(summary(three, kept), [id(1), id(3)]);
  const four = [run(5, "completed", { grouped: true }), run(4), ...three];
  assert.deepEqual(summary(four, choose(four, kept)), [id(1), id(4)], "one notice, for the last one, never for a sweep's run");
  assert.deepEqual(summary(four, choose(four, reopened(kept))), [id(1), id(4)], "also when the tab was closed meanwhile");
  const other = choose(four, kept, { requested: id(2) });
  assert.deepEqual(summary(four, other), [id(2), id(4)], "another older run leaves the notice");
  const seen = choose(four, other, { requested: id(4) });
  assert.deepEqual(summary(four, seen), [id(4), undefined]);
  assert.equal(choose([run(6), ...four], seen).runId, id(6), "and the newest result is followed again");

  // Picking an older run while one started elsewhere is still going leaves its result as news.
  const away = choose(running, choose(running, picked, { requested: id(3) }), { requested: id(1) });
  assert.deepEqual(summary(three, choose(three, away)), [id(1), id(3)]);

  // Two conditions compared one right after the other: the shown run is the last one, or one notice names it.
  let [watching, keeping] = [choose(two, null), picked];
  for (const runs of [[run(3, "running"), ...two], three, [run(4, "running"), ...three], [run(4), ...three]]) {
    [watching, keeping] = [choose(runs, watching), choose(runs, keeping)];
    assert.equal(watching.runId, runs[0].runId);
    assert.deepEqual(summary(runs, keeping), [id(1), runs.find(item => item.state === "completed" && item.runId > id(2))?.runId]);
  }

  // The seen result or the shown run was removed.
  assert.deepEqual(summary(one, choose(one, picked)), [id(1), undefined]);
  assert.equal(choose([run(3)], picked).runId, id(3));
  // Deleting the shown run leaves the newest one, not the run seen before it.
  const removed = choose(two, { ...choose(three, start), previousId: null });
  assert.deepEqual(summary(two, removed), [id(2), undefined]);
  assert.equal(removed.picked, false);

  // The last run was deleted elsewhere: the list is read again, and what is left decides about the notice.
  const last = n => ({ runId: id(n), startedAt: n });
  const dated = runs => runs.map(item => ({ ...item, startedAt: Number(item.runId.at(-1)) }));
  const listed = dated([run(5, "completed", { grouped: true }), ...three]);
  assert.deepEqual([last(3), last(4), last(2), null].map(item => outdatedList(listed, item)), [false, false, true, true]);
  assert.equal(outdatedList(dated([run(5, "completed", { grouped: true })]), null), false, "a sweep's run is no last run");
  assert.equal(outdatedList([], null), false);
  assert.deepEqual(summary(two, choose(two, kept)), [id(1), undefined]);
  const both = [run(4), ...three];
  assert.equal(unseenResult(three, choose(both, choose(three, kept))).runId, id(3), "the notice names the newest one left");

  // A sweep's run is shown only when picked, and is not left for a run started elsewhere.
  const sweep = [run(2, "completed", { grouped: true }), ...one];
  assert.equal(choose(sweep, start).runId, id(1));
  const inspected = choose(sweep, start, { requested: id(2) });
  assert.deepEqual(summary([run(3), ...sweep], choose([run(3), ...sweep], inspected)), [id(2), id(3)]);

  // A run started from a screen always replaces the shown one, also after one started elsewhere.
  const five = [run(5, "running"), ...three];
  const own = choose(five, kept, { attemptId: id(5) });
  assert.deepEqual(summary(five, own), [id(5), undefined]);
  const lost = [run(5, "failed"), ...three];
  assert.equal(choose(lost, own, { attemptId: id(5) }).runId, id(1), "a failed one gives the run before it back");
  assert.equal(choose(three, choose(three, picked), { attemptId: id(1) }).runId, id(1), "an older attempt is not admitted again");
});

test("a single run of other values than its circuit says so until the circuit changes", () => {
  const compared = { runId: "2", revision: "b", simulationRevision: "sb", case: { kind: "batch", baseSimulationRevision: "sa" } };
  const at = (run, simulationRevision) => resultStatus({ run, circuitRevision: "x", simulationRevision, progress: null, now: 0 });
  const other = [{ tone: "warning", label: "회로와 다른 값", detail: "저장된 회로와 다른 값으로 실행한 결과입니다." }];
  const older = [{ tone: "warning", label: "이전 결과 · 회로가 바뀜" }];
  assert.deepEqual(at(compared, "sa"), other);
  assert.deepEqual(at(compared, "sc"), older, "the circuit changed since");
  assert.deepEqual(at(compared, "sb"), [], "the circuit took the values over");
  assert.deepEqual(at(compared, null), []);
  assert.deepEqual(at({ ...compared, grouped: true }, "sa"), older, "a run of a sweep keeps its label");
  assert.deepEqual(at({ ...compared, case: { kind: "batch" } }, "sa"), older, "a record without the base circuit");
});

test("status reads recover after an aborted request and deliver terminal results", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  for (const operation of ["batchStatus", "status", "readSweep", "readAcSweep", "readStep", "readMap"]) {
    let calls = 0;
    const done = { ok: true, done: true, state: "completed" };
    const call = coreCall(async () => {
      if (++calls === 1) throw Error("request aborted");
      return done;
    });
    const result = call(operation);
    await Promise.resolve();
    t.mock.timers.tick(249);
    await Promise.resolve();
    assert.equal(calls, 1);
    t.mock.timers.tick(1);
    assert.equal(await result, done, operation);
    assert.equal(calls, 2);
  }
});

test("status reads stop at three transport failures, stale sessions and actual failures", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let calls = 0;
  const call = coreCall(async () => { ++calls; throw Error("offline"); });
  const failed = assert.rejects(call("batchStatus"), /offline/);
  for (let i = 1; i <= 2; i++) {
    await Promise.resolve();
    t.mock.timers.tick(250);
    await Promise.resolve();
    assert.equal(calls, i + 1);
  }
  await failed;
  let live = true;
  const stale = assert.rejects(call("status", {}, () => live), /offline/);
  await Promise.resolve();
  live = false;
  t.mock.timers.tick(250);
  await stale;
  assert.equal(calls, 4);
  await assert.rejects(call("batchStart"), /offline/);
  assert.equal(calls, 5);
  const refused = coreCall(async () => ({ ok: false, error: { code: "unknownBatch" } }));
  await assert.rejects(refused("batchStatus"), { code: "unknownBatch" });
  const terminal = coreCall(async (_, input) => ({ ok: true, ...input }));
  for (const state of ["failed", "canceled"]) assert.equal((await terminal("status", { state })).state, state);
});
