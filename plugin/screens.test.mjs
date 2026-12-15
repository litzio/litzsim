// Run after `cargo build --release`: node --test "plugin/*.test.mjs"
import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { startRequest, waveformOpens } from "./host.mjs";
import { TRACE_COLORS, addPlotSignal, chooseWaveformRun, defaultRun, keepSignals, keepView } from "./plot.js";
import { copyBlockReason, waveImageLayout } from "./wave-image.js";
import {
  MAX_GRAPHS, addCircuitSignal, circuitWaveTargets, removeWaveGraph, signalActions, waveTargets,
  FILE_ACTIONS, HELLO_SIGNAL, PROGRESS_EXPIRES_MS, RESULT_KEY, WAVEFORM_SCREEN, WAVE_VIEW_KEY, canRefreshWave, circuitSignal, coreCall, fileName,
  circuitFolder, fileOpenRequest, isDiskDirty, moveWaveView, movedRunsNotice, openCircuitWaveform, postSignal, progressAfterResult, publishResult, readSignal, resultPointer, resultSession, resultPublisher, resultStatus,
  readWaveFrame, receiveRunProgress, recordedCircuit, recordingExclusionText, runSignal, sameFile, sameResult, watchCircuitRevision, waveformRunSelection, waveformTimeRange, waveTimeView, waveViewSession, waveViewSettings, waveViewSourceKey,
} from "./rules.js";
import { apply, call, memoryStorage, root, send } from "./fixtures.mjs";
import { observeRun, runDisplay } from "./run-progress.js";
import { locatedPart } from "./subcircuits.js";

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
    const result = await call("inspect", { document, only: "measurements" });
    const started = await call("start", { file, document, expectedRevision: layout.revision });
    assert.equal((await finished(file, started.runId)).state, "completed");
    const [run] = (await call("runs", { file })).runs;
    for (const [name, partPath] of [["X1/L1_A", "X1/L1"], ["X1/L1_A_A", "X1/L1_A"]]) {
      assert.equal(result.measurements[name].partPath, partPath);
      const channel = run.channels.find(channel => channel.name === name);
      const signal = readSignal({ type: "revealSignal", file, partPath: channel?.partPath });
      assert.equal(signal?.partPath, partPath);
      assert.deepEqual(waveTargets(file, partPath, run, []).names, [name]);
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
  const channel = open(), wave = open(), storage = memoryStorage();
  const run = { runId: "1", state: "completed", channels: [{ name: "Vout", partPath: "VC" }] };
  const graph = { signals: [{ name: "missing" }, { name: "Vout", label: "출력" }] };
  const received = [];
  const adapter = { channel, storage,
    call: async op => op === "runs" ? { runs: [run] } : { file },
    openScreen: async (target, options) => {
      assert.equal(target, file);
      assert.deepEqual(options, { ifAbsent: true, preserveFocus: true });
      return true;
    },
  };
  const fresh = await circuitWaveTargets({ ...adapter, channel: null }, file, "VC");
  assert.deepEqual(fresh.graphs, [{ id: 1, label: "" }]);
  await waveViewSession(storage, file).save({ graphs: [graph] });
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

test("waveform icons use the panel's button sizing and define every referenced shape", () => {
  const source = readFileSync(`${root}plugin/waveform.jsx`, "utf8");
  const geometry = /const WAVE_ICONS = \{([\s\S]+?)\r?\n\};/.exec(source)?.[1];
  assert.ok(geometry);
  const defined = new Set(Array.from(geometry.matchAll(/^  (\w+): \[/gm), ([, name]) => name));
  const used = new Set(Array.from(source.matchAll(/\bWAVE_ICONS\.(\w+)/g), ([, name]) => name));
  assert.ok(used.size > 0);
  assert.deepEqual(used, defined);

  const svg = /function WaveIcon\(\{ icon \}\) \{\s*return (<svg\b[^>]+>)/.exec(source)?.[1];
  assert.ok(svg);
  for (const attribute of [
    'viewBox="0 0 24 24"', 'fill="none"', 'stroke="currentColor"', 'strokeWidth={2}',
    'strokeLinecap="round"', 'strokeLinejoin="round"', 'aria-hidden="true"',
  ]) {
    assert.ok(svg.includes(attribute), attribute);
  }
  assert.doesNotMatch(svg, /\b(?:width|height|className)=/);

  // Each graph's name line carries its tools as icons, not behind a menu (#550).
  const tools = /function GraphTools\([\s\S]+?\r?\n\}\r?\n/.exec(source)?.[0];
  assert.ok(tools);
  assert.deepEqual(Array.from(tools.matchAll(/\bWAVE_ICONS\.(\w+)/g), ([, name]) => name),
    ["Check", "Copy", "Plus", "Grid2X2", "Trash2"]);
  assert.ok(tools.includes("그래프 ${index + 1} 그림 복사"));
  for (const hint of ["신호 추가", "축·격자", "그래프 삭제"]) assert.ok(tools.includes(`"${hint}"`), hint);
  assert.doesNotMatch(source, /\[⋯\]/, "no hint points at a graph menu that no longer exists");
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

test("the circuit screen reports its existing dirty state to the Host and clears it on save", () => {
  const screen = readFileSync(new URL("./screen.jsx", import.meta.url), "utf8");
  assert.match(screen, /function Screen\(\{[^}]*\bsetUnsaved\b[^}]*\}\)/);
  assert.match(screen, /\bsetUnsaved,\s*\/\*\*[^]*?\}\), \[[^\]]*\bsetUnsaved\b\]/);

  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const stateAndEffect = /  const dirty = [^\n]+;\r?\n  useLayoutEffect\([^\n]+;/.exec(editor)?.[0];
  assert.ok(stateAndEffect, "the dirty state must be reported by the editor");
  const save = async () => true;
  const render = new Function("sheet", "storage", "adapter", "isDiskDirty", "useLayoutEffect", "save", stateAndEffect);
  const reported = [];
  const adapter = { setUnsaved: (...args) => reported.push(args) };
  let previous;
  const effect = (publish, dependencies) => {
    if (!previous || dependencies.some((value, index) => value !== previous[index])) publish();
    previous = dependencies;
  };
  const saved = { disk: { revision: "saved" } };
  const edited = { revision: "edited" };
  render(null, saved, adapter, isDiskDirty, effect, save);
  render(edited, saved, adapter, isDiskDirty, effect, save);
  render(edited, { disk: { revision: edited.revision } }, adapter, isDiskDirty, effect, save);
  assert.deepEqual(reported, [[false, undefined], [true, { save }], [false, undefined]]);
  assert.doesNotThrow(() => render(edited, saved, {}, isDiskDirty, effect, save));
});

test("close-save writes the whole circuit and keeps the tab when another edit is queued", async () => {
  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const source = /  async function save\(\) \{[\s\S]+?\r?\n  \}/.exec(editor)?.[0];
  assert.ok(source);
  const createSave = new Function("withCommittedInputs", "refreshDisk", "latest", "adapter", "updateStorage",
    "waiting", "isDiskDirty", "rememberRecentCircuit", source + "\nreturn save;");
  const file = "C:\\work\\buck.litzsim";
  const latest = { current: {
    sheet: { scope: "controller", document: { name: "controller" }, rootDocument: { name: "buck" }, revision: "edited" },
    storage: { file, disk: { diskRevision: "old-bytes", revision: "saved" } },
  } };
  const waiting = { current: 0 };
  let finishWrite;
  let request;
  const remembered = [];
  const save = createSave(async work => work(), async () => true, latest, {
    async call(op, input) {
      request = [op, input];
      return new Promise(resolve => { finishWrite = resolve; });
    },
  }, storage => { latest.current.storage = storage; }, waiting, isDiskDirty, path => remembered.push(path));
  const closing = save();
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
  assert.match(manifest.description, /SDK 0\.56\.0 이상/);
  assert.deepEqual(manifest.screens.map(screen => screen.id), ["bode", "step", WAVEFORM_SCREEN]);
  // Every screen entry and what it imports is packaged.
  const packaged = readFileSync(`${root}xtask/src/main.rs`, "utf8");
  assert.match(packaged, /--min-sdk 0\.56\.0\b/);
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
    [FILE_ACTIONS.waveform, [".litzwave"], true, WAVEFORM_SCREEN],
  ]);

  const circuit = { request: 3, actionId: FILE_ACTIONS.circuit, path: "C:\\work\\buck.litzsim" };
  assert.deepEqual(fileOpenRequest(circuit, null), { kind: "circuit", path: circuit.path });
  // openScreen("main", { file }) is the same circuit tab with no file action.
  const sdk = { ...circuit, actionId: "" };
  assert.deepEqual(fileOpenRequest(sdk, null), { kind: "circuit", path: sdk.path });
  // A re-render with the same prop does nothing; choosing the same file again is a new request.
  assert.equal(fileOpenRequest(circuit, circuit), null);
  assert.deepEqual(fileOpenRequest({ ...circuit, request: 4 }, circuit), { kind: "circuit", path: circuit.path });
  const wave = { request: 5, actionId: FILE_ACTIONS.waveform, path: "C:\\work\\out.litzwave" };
  assert.equal(fileOpenRequest(wave, circuit), null);
  // The explorer renamed or moved the opened circuit: the same request brings the new path, once.
  const renamed = { ...circuit, path: "C:\\work\\buck-v2.litzsim" };
  assert.deepEqual(fileOpenRequest(renamed, circuit), { kind: "moved", from: circuit.path, path: renamed.path });
  assert.deepEqual(fileOpenRequest({ ...renamed, actionId: "" }, sdk), { kind: "moved", from: sdk.path, path: renamed.path });
  assert.equal(fileOpenRequest(renamed, renamed), null);
  assert.equal(fileOpenRequest(undefined, null), null);
  assert.equal(fileOpenRequest({ request: 6, actionId: "other", path: "C:\\work\\a.txt" }, null), null);
  assert.equal(fileOpenRequest({ request: 6, actionId: FILE_ACTIONS.circuit }, null), null);
  // The circuit already open keeps its working copy: Litzio and the picker may spell its path differently.
  assert.equal(sameFile("C:\\Work\\Buck.litzsim", "c:/work/buck.litzsim"), true);
  assert.equal(sameFile("C:\\work\\buck.litzsim", "C:\\work\\buck2.litzsim"), false);
  assert.equal(sameFile(null, "C:\\work\\buck.litzsim"), false);
  // The run list keeps the runs of a circuit's file name: one notice counts those of the old name.
  // Runs of unknown circuit stay listed under any name and are not counted.
  const oldRuns = [
    { runId: "a", circuit: "buck.litzsim", pinned: true },
    { runId: "b", circuit: "Buck.litzsim", pinned: false },
    { runId: "c", circuit: "pfc.litzsim", pinned: false },
    { runId: "d", circuit: null, pinned: false },
  ];
  const moved = movedRunsNotice(circuit.path, renamed.path, oldRuns);
  assert.equal(moved.severity, "warning");
  assert.match(moved.message, /^이전 이름의 buck\.litzsim 실행 2개\(고정 1개 포함\)는 실행 선택에 나오지 않습니다\. 회로 폴더의 runs/);
  assert.match(movedRunsNotice(circuit.path, "C:\\work\\sub\\buck.litzsim", oldRuns.slice(1)).message,
    /^옮기기 전 폴더의 buck\.litzsim 실행 1개는 .* 그 폴더의 runs/);
  assert.equal(movedRunsNotice(circuit.path, renamed.path, oldRuns.slice(2)), null);
  assert.equal(circuitFolder(circuit.path), "C:\\work\\");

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

test("the waveform view is remembered across mounts, sanitized, and a late reply does not rearrange a window in use", async () => {
  const axis = { auto: true, min: null, max: null, step: null };
  const blank = { signals: [], settings: { major: true, minor: false, left: axis, right: axis } };
  const empty = { graphs: [blank], sourceKey: null, view: null, full: null, timeStep: null, showEachTimeAxis: false,
    cursorsOn: false, tableCollapsed: false, pointerOnAllGraphs: false, showCursorValues: false, cursor: null };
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
    pointerOnAllGraphs: true, showCursorValues: true,
  });
  assert.equal(waveViewSettings({ graphs: Array.from({ length: 40 }, () => ({})) }).graphs.length, 16);

  const graphs = stored.graphs.map((graph, i) => ({ ...graph, id: i + 7 }));
  const last = removeWaveGraph(graphs, 8);
  assert.deepEqual(last, [graphs[0]]);
  assert.deepEqual(removeWaveGraph(last, 7), [{ ...graphs[0], signals: [] }]);
  assert.equal(graphs[0].signals.length, 1);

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

test("a remembered X range and cursor follow the circuit, across runs and screen mounts", async () => {
  const storage = memoryStorage();
  const short = [0, 0.001];
  const long = [0, 0.01];
  const view = [0.0008, 0.001];
  const cursor = [0.00085, 0.00095];
  const sourceKey = waveViewSourceKey({ file: "C:\\circuits\\A.litzsim", runId: "first" });
  await waveViewSession(storage).save({ sourceKey, full: short, view, cursor, cursorsOn: true, tableCollapsed: true });
  const remembered = await waveViewSession(storage).restore();
  assert.equal(remembered.tableCollapsed, true);
  assert.equal(remembered.pointerOnAllGraphs, false);
  assert.equal(remembered.showCursorValues, false);
  for (const [pointerOnAllGraphs, showCursorValues] of [[true, false], [false, true], [true, true]]) {
    await waveViewSession(storage).save({ ...remembered, cursorsOn: false, pointerOnAllGraphs, showCursorValues });
    const restored = await waveViewSession(storage).restore();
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
  const publisher = resultPublisher({ storage, channel: open() });
  await publisher.publish({ file: a, runId: "a", elapsedMs: 120 });
  await publisher.publish({ file: b, runId: "b", elapsedMs: 360 });
  const scoped = resultSession(storage, undefined, a);
  assert.equal(scoped.receive({ file: b, runId: "b", at: Date.now() + 1000 }), null);
  assert.equal(scoped.receive({ waveFile: "C:/a/standalone.litzwave" }), null);
  const { runId, elapsedMs } = await scoped.restore(0);
  assert.deepEqual({ runId, elapsedMs }, { runId: "a", elapsedMs: 120 });
  assert.equal((await resultSession(storage).restore(0)).runId, "b");

  const runRef = { file: "../example/buck.litzsim", runId: "other" };
  const signal = { name: "VC_V", unit: "V" };
  const saved = { graphs: [{ signals: [signal, { ...signal, runRef }, { ...signal, runRef },
    { ...signal, runRef: { ...runRef, file: "C:/example/buck.litzsim" } }] }] };
  await waveViewSession(storage, a).save(saved);
  await waveViewSession(storage, b).save({ graphs: [{ signals: [{ name: "I_A", unit: "A" }] }] });
  const aView = await waveViewSession(storage, a).restore();
  assert.deepEqual(aView.graphs[0].signals.map(trace => trace.runRef ?? null), [null, runRef]);
  assert.equal(keepSignals(aView.graphs, [signal])[0].signals.length, 1);
  assert.equal((await waveViewSession(storage, b).restore()).graphs[0].signals[0].name, "I_A");
  assert.equal(await waveViewSession(storage).restore(), null);
  assert.ok([...storage.kept.keys()].every(key => Buffer.byteLength(key) <= 128));
  const legacy = { ...saved, sourceKey: waveViewSourceKey({ file: a }) };
  await waveViewSession(storage).save(legacy);
  const onlyLegacy = { get: key => key === WAVE_VIEW_KEY ? storage.get(key) : undefined };
  assert.equal((await waveViewSession(onlyLegacy, a).restore()).sourceKey, legacy.sourceKey);
  assert.equal(await waveViewSession(onlyLegacy, b).restore(), null);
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

test("the file picker routes the chosen Host path to a file-bound circuit screen", async () => {
  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const screen = readFileSync(new URL("./screen.jsx", import.meta.url), "utf8");
  const handlers = /  function openCircuit\(\) \{[\s\S]+?\r?\n  function openCircuitTab\(path\) \{[\s\S]+?\r?\n  \}/.exec(editor)?.[0];
  const route = /^    openCircuit: (.+),\r?$/m.exec(screen)?.[1];
  assert.ok(handlers && route);
  const path = "C:\\Work\\Buck.litzsim";
  let selected = path;
  let task;
  let allowed = true;
  const requests = [];
  const errors = [];
  const openCircuit = new Function("openScreen", "return " + route)((id, options) => {
    requests.push({ id, options });
    return allowed;
  });
  const open = new Function("adapter", "perform", "setError", handlers + "\nreturn openCircuit;")({
    pickCircuit: async () => selected,
    openCircuit,
  }, action => { task = action(); }, message => errors.push(message));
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
});

test("progress opens a missing waveform tab once after publication or completion", async () => {
  const editor = readFileSync(new URL("./editor.jsx", import.meta.url), "utf8");
  const screen = readFileSync(new URL("./screen.jsx", import.meta.url), "utf8");
  const startRun = /^  function startRun\(\) \{[\s\S]+?^  \}/m.exec(editor)?.[0];
  const acceptRunStatus = /^  function acceptRunStatus\(.*\) \{[\s\S]+?^  \}/m.exec(editor)?.[0];
  const showWaveform = /^  function showWaveform\(.*\) \{[\s\S]+?^  \}/m.exec(editor)?.[0];
  const route = /^    async openScreen\(.*\) \{[\s\S]+?^    \}/m.exec(screen)?.[0];
  assert.ok(startRun && acceptRunStatus && showWaveform && route);

  const file = "C:\\Work\\Buck.litzsim";
  const requests = [];
  const errors = [];
  let canOpen = true;
  const openScreen = new Function("openScreen", "WAVEFORM_SCREEN", `return ({${route}}).openScreen;`)(
    (id, options) => { requests.push({ id, options }); return canOpen; }, "waveform");
  const latestRun = { current: null };
  const runFile = { current: null };
  let task;
  let rejectStart = false;
  let runNumber = 0;
  const handlers = new Function("adapter", "withCommittedInputs", "refreshDisk", "latest", "lockedUntil",
    "RUN_REVEAL_MS", "setStart", "startNotice", "updateRun", "observeRun", "setError", "runInProgressText", "failureText",
    "latestRun", "runFile", "waveformRequestedFor", "openCircuitWaveform",
    `${startRun}\n${acceptRunStatus}\n${showWaveform}\nreturn { startRun, acceptRunStatus, showWaveform };`)(
    { openScreen, async call(op, input) {
      assert.equal(input.file, file);
      if (op === "prepareWaveformOpen") return { file };
      assert.equal(op, "start");
      if (rejectStart) throw Object.assign(new Error("Already running"), { code: "runInProgress" });
      return { runId: `run-${++runNumber}`, state: "running" };
    } },
    action => { task = action(); }, async () => true,
    { current: { sheet: { layout: {} }, storage: { file } } }, { current: 0 }, 300,
    () => {}, () => {}, (next, target = runFile.current) => { latestRun.current = next; runFile.current = target; },
    observeRun, message => errors.push(message), () => "Already running", failure => failure.message,
    latestRun, runFile, { current: null }, openCircuitWaveform);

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
  assert.deepEqual(errors, ["Already running"]);

  await handlers.showWaveform(file);
  assert.deepEqual(requests.at(-1), { id: "waveform", options: { beside: true, file, ifAbsent: undefined, preserveFocus: undefined } });
  assert.match(errors.at(-1), /파형 화면을 열 수 없습니다/);
});

test("renaming a circuit moves saved graphs with the waveform screen closed", async () => {
  const storage = memoryStorage();
  storage.delete = async key => storage.kept.delete(key);
  const from = "C:/work/buck.litzsim";
  const to = "C:/work/buck-renamed.litzsim";
  const save = { graphs: [{ signals: [{ name: "VC_V", label: "output" }] }],
    sourceKey: waveViewSourceKey({ file: from }), view: [1, 2], full: [0, 3] };
  await waveViewSession(storage, from).save(save);
  const before = { request: 1, path: from, actionId: "" };
  const change = fileOpenRequest({ ...before, path: to }, before);
  assert.equal(change.kind, "moved");
  await moveWaveView(storage, change.from, change.path);
  const restored = await waveViewSession(storage, to).restore();
  assert.equal(restored.graphs[0].signals[0].label, "output");
  assert.equal(restored.sourceKey, waveViewSourceKey({ file: to }));
  assert.deepEqual(restored.view, [1, 2]);
  assert.equal(await waveViewSession(storage, from).restore(), null);
  // A deleted circuit formerly used the destination name and left a different view.
  await waveViewSession(storage, from).save(save);
  await waveViewSession(storage, to).save({ graphs: [{ signals: [{ name: "V_B", label: "old B" }] }] });
  await waveViewSession(storage).save({ ...save, graphs: [] });
  await moveWaveView(storage, from, to);
  await moveWaveView(storage, from, to);
  assert.equal((await waveViewSession(storage, to).restore()).graphs[0].signals[0].label, "output");
  assert.equal(await waveViewSession(storage, from).restore(), null);

  await waveViewSession(storage, from).save(save);
  const full = { ...storage, set: async () => { throw new Error("storage limit"); } };
  await assert.rejects(moveWaveView(full, from, "C:/work/another.litzsim"), /storage limit/);
  assert.equal((await waveViewSession(storage, from).restore()).graphs[0].signals[0].label, "output");
});

test("the selected execution's state is available without enabling partial plotting", () => {
  const file = "C:/work/buck.litzsim";
  const completed = { runId: "complete", state: "completed", channels: [{ name: "VC_V" }] };
  const active = { runId: "active", state: "running", channels: completed.channels, writtenTime: 0.001 };
  const stopped = { runId: "stopped", state: "canceled" };
  const retained = { ...active, runId: "retained", state: "canceled" };
  const failed = { runId: "failed", state: "failed" };
  const listing = [active, stopped, failed, completed];
  const waveform = readFileSync(new URL("./waveform.jsx", import.meta.url), "utf8");
  const choice = /^  const choices = (.+);\r?$/m.exec(waveform)?.[1];
  assert.ok(choice);
  assert.deepEqual(new Function("runs", "circuitFile", "return " + choice)(listing, file).map(item => item.runId),
    ["active", "stopped", "failed", "complete"]);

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
    const response = { writtenTime: state === "completed" ? 1 : 0.5, complete: state === "completed" };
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
    assert.deepEqual(calls, [["wave", view], ["wave", { ...view, ...extrema }]]);
  }

  const pendingTrace = Promise.withResolvers();
  const read = start(() => pendingTrace.promise);
  live.drag = {};
  pendingTrace.resolve({ writtenTime: 1, complete: true });
  assert.equal(await read, null, "a late trace reply cannot start an extrema query while held");
});

test("a managed waveform locates its recorded circuit without changing the Host's path spelling", async () => {
  const runId = "20261211-101500-12";
  for (const directory of ["C:/Project/Root/", "D:\\", "\\\\Share\\Project\\Mixed/"]) {
    const load = async (operation, args) => {
      assert.equal(operation, "status");
      assert.deepEqual(args, { directory, runId });
      return { circuit: "Pfc.Circuit.litzsim" };
    };
    assert.equal(await recordedCircuit(load, directory + "Runs\\" + runId + "/Result.LitzWave"),
      directory + "Pfc.Circuit.litzsim");
  }
  const waveform = "D:/runs/" + runId + "/result.litzwave";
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
