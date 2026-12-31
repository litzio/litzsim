import assert from "node:assert/strict";
import childProcess from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { coreTestTemp } from "./core-test-temp.mjs";
import { acMessage, drawingChannels, drawingTarget, heldValue, pairOf, pointWarnings, signalName, directTarget, matchesAcCircuit } from "./ac-sweep.js";
import { initialStep, restoreStep, stepLoadNotice, stepMessage, stepProblem, stepSelection, stepSettings, stepStale, stepTrace, stepRanges, stepAxes, commandPath } from "./step-response.js";
import { mapReason, mapTrace, nearby, longerStep } from "./tuning-map.js";
import { activate } from "./host.mjs";
import { circuitStates } from "./circuit-state.js";
import { conditionForm, measureSettings } from "./response.js";
import { currentPreview, tuningFields, tuningInput, tuningPart } from "./compensator.js";
import { coreCall, readWaveFrame, sweepInterval, waveViewSession } from "./rules.js";

const release = fileURLToPath(new URL("../target/release/", import.meta.url));
const executable = ["litzsim.exe", "litzsim"].map(name => path.join(release, name)).find(existsSync);
const realSpawn = childProcess.spawn;

function trackCore(t, start = options => realSpawn(executable, ["serve"], options), { captureStderr } = {}) {
  const temp = coreTestTemp();
  const children = [];
  t.mock.method(childProcess, "spawn", (_file, args, options) => {
    assert.deepEqual(args, ["serve"]);
    const child = start({ ...options, env: temp.env(options.env) }, children.length);
    const core = { child, closed: once(child, "close"), stderr: "" };
    if (captureStderr) child.stderr.on("data", chunk => { core.stderr = (core.stderr + chunk).slice(-4096); });
    children.push(core);
    return child;
  });
  syncBuiltinESMExports();
  t.after(async () => {
    t.mock.restoreAll();
    syncBuiltinESMExports();
    try {
      for (const { child, closed } of children) {
        if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
        await closed;
      }
    } finally {
      temp.remove();
    }
  });
  return children;
}

function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if (error.code === "ESRCH") return false;
    throw error;
  }
}

// Only new highs count. Repeated or regressing reports cannot keep a stuck job alive.
async function waitFor(read, ready, statusOf = result => result, children = []) {
  const started = performance.now();
  let lastProgress = started;
  const maxima = new Map();
  function observe(key, value) {
    if (value > (maxima.get(key) ?? 0)) {
      maxima.set(key, value);
      lastProgress = performance.now();
    }
  }
  function observeRun(run) {
    if (!run) return;
    observe(`${run.runId}:state`, ["pending", "running", "completed"].indexOf(run.state));
    observe(`${run.runId}:pid`, Boolean(run.solverPid));
    observe(`${run.runId}:time`, run.simulatedTime);
  }

  let job;
  do {
    const result = await read();
    job = statusOf(result);
    if (job == null) {
      const cores = children.map(({ child, stderr }) => ({
        pid: child.pid, exitCode: child.exitCode, signalCode: child.signalCode, stderr,
      }));
      assert.fail(`Missing job status: ${JSON.stringify({ result, cores })}`);
    }
    if (ready(job)) return result;

    // Batch rows are final. The active run can switch between concurrent cases.
    if ("current" in job) {
      observe("finished", job.rows.length);
      observeRun(job.current);
    } else if (job.rows) {
      observe("listed", job.listed);
      observe("acStage", ["warmup", "points"].indexOf(job.stage));
      // Maps reuse row indices across stages and omit rows during the sweep.
      observe("stage", ["preparing", "baseline", "sweep", "cells"].indexOf(job.stage));
      observe("points", job.pointsCompleted);
      job.rows.forEach((row, i) => {
        const key = `${job.stage}:${i}`;
        observe(`${key}:status`, ["notRun", "running", "completed"].indexOf(row.status));
        observe(key, row.simulatedTime);
      });
    }
    job.runs?.forEach(observeRun);
    if (job.runId) observeRun(job);
    await delay(20);
  } while (performance.now() - lastProgress < 5000 && performance.now() - started < 120_000);
  const now = performance.now();
  const last = JSON.stringify(job, ["state", "done", "stage", "stopping", "counts", "completed", "failed",
    "pointsCompleted", "rows", "status", "current", "running", "runs", "runId", "simulatedTime", "solverPid", "alive", "listed"]);
  assert.fail(`Timed out after ${Math.round(now - started)}ms (idle ${Math.round(now - lastProgress)}ms), last status: ${last}`);
}

function waitForJob(read, statusOf, children) {
  return waitFor(read, job => job.done, statusOf, children);
}

function fakeCore(script, options) {
  return realSpawn(process.execPath, ["--input-type=module", "-e", script], options);
}

// Preserve raw error replies and rejections without replaying the operation.
async function finalReply(host, op, input) {
  let reply = await host.operations[op](input);
  while (reply?.pendingId) reply = await host.operations.pollResult({ pendingId: reply.pendingId });
  return reply;
}

function recentCalls(host) {
  return {
    remember: input => finalReply(host, "rememberRecentCircuit", input),
    list: () => finalReply(host, "listRecentCircuits"),
    place: input => finalReply(host, "pickLocation", input),
  };
}

test("Host recent paths cap concurrent opens, promote saves, and prune missing files without reopening circuits", async t => {
  const children = trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-recents-"));
  const paths = Array.from({ length: 22 }, (_, index) => path.join(folder, `${index}.litzsim`));
  // These are intentionally not valid circuits. Listing recents only stats the files.
  for (const file of paths) writeFileSync(file, "{}");
  const values = new Map();
  const storage = {
    get: async key => values.get(key),
    async set(key, value) {
      await delay(1);
      values.set(key, value);
    },
  };
  const host = await activate({ storage });
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const { remember, list } = recentCalls(host);
  assert.deepEqual(await list(), { ok: true, entries: [] });
  await Promise.all(paths.map(file => remember({ file })));
  const expected = paths.slice(2).reverse();
  assert.deepEqual(values.get("recentCircuitPaths").paths, expected);

  // An external CLI changes the contents of an existing circuit folder only.
  const root = path.join(folder, "runs", "21");
  mkdirSync(root, { recursive: true });
  const stamp = async () => (await list()).entries[0].runsStamp;
  const empty = await stamp();
  const run = path.join(root, "20261230-101500");
  mkdirSync(run);
  const admitted = await stamp();
  assert.notEqual(admitted, empty);
  assert.ok(admitted.length <= 50, "the stamp stays compact instead of repeating directory entries");
  assert.equal(await stamp(), admitted);
  rmSync(run, { recursive: true });
  assert.notEqual(await stamp(), admitted);

  const [recent, reopened] = expected;
  rmSync(recent);
  const [result] = await Promise.all([list(), remember({ file: paths[0] }), remember({ file: reopened })]);
  assert.deepEqual(result.entries.map(entry => entry.file), expected.slice(1));
  assert.equal(result.entries[0].folder, path.basename(folder));
  assert.ok(Number.isFinite(result.entries[0].modified));
  assert.deepEqual(values.get("recentCircuitPaths").paths, [reopened, paths[0], ...expected.slice(2)]);
  await remember({ file: paths[1], from: reopened });
  assert.deepEqual(values.get("recentCircuitPaths").paths, [paths[1], paths[0], ...expected.slice(2)]);
  if (process.platform === "win32") {
    const alias = paths[0].toUpperCase().replaceAll("\\", "/");
    const original = (await list()).entries.find(entry => entry.file === paths[0]);
    await remember({ file: alias });
    const records = (await list()).entries;
    assert.equal(records.length, 20);
    assert.equal(records[0].fileKey, original.fileKey);
    assert.equal(records[0].directoryKey, original.directoryKey);
  }
  assert.equal((await remember({ file: "relative.litzsim" })).ok, false);
  assert.equal(children.length, 1);
});

test("pickers start in the open or last circuit's folder with a free name, and same-name recents show parents", async t => {
  trackCore(t);
  const root = mkdtempSync(path.join(tmpdir(), "litzsim-places-"));
  const folders = [path.join(root, "a", "x", "work"), path.join(root, "b", "y", "work"), path.join(root, "c")];
  const files = [...folders.slice(0, 2).map(folder => path.join(folder, "buck.litzsim")), path.join(folders[2], "other.litzsim")];
  for (const [index, file] of files.entries()) {
    mkdirSync(folders[index], { recursive: true });
    writeFileSync(file, "{}");
  }
  const values = new Map();
  const host = await activate({ storage: { get: async key => values.get(key), set: async (key, value) => values.set(key, value) } });
  t.after(async () => {
    await host.dispose();
    rmSync(root, { recursive: true, force: true });
  });
  const { remember, list, place } = recentCalls(host);
  for (const file of files) await remember({ file });
  const labels = Object.fromEntries((await list()).entries.map(entry => [entry.file, entry.folder]));
  assert.deepEqual(labels, { [files[0]]: path.join("x", "work"), [files[1]]: path.join("y", "work"), [files[2]]: "c" });

  assert.deepEqual(await place({ file: files[0] }), { ok: true, directory: folders[0] });
  writeFileSync(path.join(folders[2], "circuit.litzsim"), "{}");
  writeFileSync(path.join(folders[2], "Circuit-2.litzsim"), "{}");
  const free = process.platform === "win32" ? "circuit-3" : "circuit-2";
  assert.deepEqual(await place({ name: "circuit" }), { ok: true, directory: folders[2], name: free });
  assert.deepEqual(await place({ directory: folders[2] + path.sep, name: "other" }), { ok: true, directory: folders[2], name: "other-2" });
  rmSync(folders[2], { recursive: true });
  assert.deepEqual(await place({ name: "circuit" }), { ok: true, directory: null, name: "circuit" });
});

test("a rename cannot overwrite a newer view from the open waveform", { timeout: 5000 }, async t => {
  assert.ok(executable, "build the core first: cargo build --release");
  trackCore(t);
  const from = path.resolve("a.litzsim");
  const to = path.resolve("b.litzsim");
  const view = label => ({ graphs: [{ signals: [{ name: "V", label }] }] });
  const label = value => value.graphs[0].signals[0].label;
  const kept = new Map();
  let block;
  const storage = {
    get: async key => kept.get(key),
    async set(key, value) {
      const entry = value.circuits?.find(item => item.file === to);
      if (block && entry && label(entry.view) === "saved A") {
        block.entered.resolve();
        await block.release.promise;
      }
      kept.set(key, structuredClone(value));
    },
    delete: async key => kept.delete(key),
  };
  const host = await activate({ storage });
  const call = coreCall((operation, input) => host.operations[operation](input));
  const move = (from, to) => call("moveWaveView", { from, to });
  // What a restarted Host would read: the storage alone.
  const stored = file => circuitStates(storage).readView(file);
  t.after(async () => {
    block?.release.resolve();
    await host.dispose();
  });

  for (const editorFirst of [true, false]) {
    block = null;
    kept.clear();
    const live = waveViewSession(call, from);
    await live.save(view("saved A"));
    await circuitStates(storage).saveView(to, view("old B"));
    block = { entered: Promise.withResolvers(), release: Promise.withResolvers() };
    const first = editorFirst ? move(from, to) : live.relocate(to);
    await block.entered.promise;

    const wave = editorFirst ? live.relocate(to) : first;
    const saving = wave.save(view("live A"));
    const editor = editorFirst ? first : move(from, to);
    await Promise.resolve();
    assert.equal(label(await stored(to)), "old B");
    block.release.resolve();

    await editor;
    assert.equal(await saving, true);
    assert.equal(label(await stored(to)), "live A");
    assert.equal(label((await waveViewSession(call, to).restore()).view), "live A");
    await move(from, to);
    assert.equal(label(await stored(to)), "live A");
    assert.equal(await stored(from), null);
    assert.equal((await waveViewSession(call, from).restore()).view, null);
  }
});

test("buck sweeps measure through 4.2 ms but reject 4.3 ms beyond the recording", async t => {
  trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-sweep-"));
  const file = path.join(folder, "buck.litzsim");
  const document = JSON.parse(readFileSync(new URL("../tests/fixtures/solver/buck.litzsim", import.meta.url), "utf8"));
  document.simulation.stopTime_s = 0.0042;
  writeFileSync(file, JSON.stringify(document));
  const host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const { revision } = await call("inspect", { file });
  async function sweep(form) {
    const { from_s, to_s } = sweepInterval(form, document.simulation);
    const batch = {
      version: 1, targets: { x: { op: "setParameter", id: "R1", key: "resistance_ohm" } },
      cases: [20, 30, 40].map(x => ({ caseId: "r" + x, values: { x } })),
      measures: ["average", "ripple"].map(stat => ({ id: stat, stat, channel: "VC_V", from_s, to_s })),
    };
    const { batchId } = await call("batchStart", { file, document, expectedRevision: revision, batch });
    const status = await waitFor(() => call("batchStatus", { batchId }), job => job.done);
    return status.rows;
  }
  assert.deepEqual((await sweep({})).map(row => row.status), ["completed", "completed", "completed"]);
  const outside = await sweep({ to: "4.3" });
  assert.equal(outside.length, 3);
  for (const row of outside) {
    assert.equal(row.status, "failed");
    assert.equal(row.stage, "measurement");
    assert.equal(row.error.code, "incompleteInterval");
  }
});

test("sweeps survive gaps in polling and reattach by circuit until stop or disposal", async t => {
  const children = trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-reattach-"));
  const file = path.join(folder, "rc.litzsim");
  const document = JSON.parse(readFileSync(new URL("../examples/rc.litzsim", import.meta.url), "utf8"));
  document.simulation.stopTime_s = 10;
  document.simulation.outputStep_s = 0.01;
  writeFileSync(file, JSON.stringify(document));
  const host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const { revision } = await call("inspect", { file });
  const batch = {
    version: 1, targets: { x: { op: "setParameter", id: "V1", key: "voltage_V" } },
    cases: [3, 4].map(x => ({ caseId: "v" + x, values: { x } })),
    measures: [{ id: "v", stat: "average", channel: "VC_V", from_s: 0, to_s: 1 }],
  };
  const snapshot = { file, revision, values: [3, 4], channel: "VC_V" };
  const start = () => call("batchStart", { file, document, expectedRevision: revision, batch, snapshot });
  const reopen = () => call("readSweep", { file: file.toUpperCase().replaceAll("\\", "/") });
  const current = () => waitFor(reopen, status => status.current?.solverPid);
  const finish = () => waitFor(reopen, status => status.done);

  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { batchId } = await start();
  t.mock.timers.tick(5000);
  const completed = await finish();
  assert.equal(completed.batchId, batchId);
  assert.deepEqual(completed.snapshot, snapshot);
  assert.deepEqual(completed.rows.map(row => row.status), ["completed", "completed"]);
  assert.ok(completed.rows.every(row => Number.isFinite(row.measures.v)));
  assert.deepEqual(await reopen(), completed);
  assert.equal((await call("readSweep", { file: path.join(folder, "other.litzsim") })).snapshot, null);

  document.simulation.stopTime_s = 100_000;
  document.simulation.outputStep_s = 1;
  const working = await call("inspect", { document });
  const long = () => call("batchStart", { file, document, expectedRevision: working.revision, batch, snapshot });
  const next = await long();
  assert.equal((await call("batchStatus", { batchId: next.batchId })).done, false);
  t.mock.timers.tick(5000);
  const active = await current();
  assert.equal(active.batchId, next.batchId);
  assert.notEqual(active.batchId, batchId);
  assert.equal(active.stopping, false);
  assert.ok(active.running.includes(0));
  await assert.rejects(long(), { code: "runInProgress" });
  await call("batchStop", { batchId: active.batchId });
  const { rows } = await finish();
  assert.equal(rows[0].status, "canceled");
  assert.ok(rows.every(row => row.status === "canceled" || row.status === "skipped"));
  assert.equal(processAlive(active.current.solverPid), false);

  t.mock.timers.reset();
  async function startSolvers() {
    await long();
    await current();
    const { runs } = await waitFor(async () => {
      const { runs } = await call("runs", { file });
      return { runs: runs.filter(run => run.state === "running") };
    }, status => status.runs.length && status.runs.every(run => run.solverPid));
    return runs.map(run => run.solverPid);
  }
  const beforeEof = await startSolvers();
  children[0].child.stdin.end();
  await children[0].closed;
  assert.ok(beforeEof.every(pid => !processAlive(pid)));

  const replacement = children.length;
  const beforeDispose = await startSolvers();
  await host.dispose();
  // A killed owner cannot join its workers. They see EOF only as it exits.
  if (children[replacement].child.signalCode === "SIGKILL") {
    await Promise.all(beforeDispose.map(solverPid =>
      waitFor(() => ({ solverPid, alive: processAlive(solverPid) }), status => !status.alive)));
  }
  assert.ok(beforeDispose.every(pid => !processAlive(pid)));
});

test("AC results ignore layout edits but follow simulation edits and legacy revisions", () => {
  const sweep = { baseRevision: "original", simulationRevision: "R10" };
  assert.equal(matchesAcCircuit(sweep, "moved", "R10"), true);
  assert.equal(matchesAcCircuit(sweep, "changed", "R11"), false);
  assert.equal(matchesAcCircuit(sweep, "moved", null), null);
  assert.equal(matchesAcCircuit({ baseRevision: "original" }, "original", "R10"), true);
});

test("AC targets are named by their place and refusals in plain words", () => {
  const sheet = { trail: [{ id: "X1" }], document: { parts: { PI: { type: "pi" } } } };
  assert.deepEqual(drawingTarget(sheet, { part: "PI" }), { blockId: "X1/PI" });
  assert.deepEqual(drawingTarget(sheet, { pin: "PI.out" }), { pin: "X1/PI.out" });
  assert.deepEqual(drawingTarget(sheet, { net: "iL" }), { net: "X1/iL" });
  assert.equal(pointWarnings({ warnings: ["weakReference", "weakCommand", "unsettled", "sparseSamples"] }),
    "분모 신호 약함 · 조작량 신호 약함 · 정착 부족 · 표본 간격이 큼");
  assert.match(pointWarnings({ warnings: ["continuousCommand"] }), /PWM/);
  assert.equal(acMessage({ reason: "ambiguousLoop", message: "Expected a unique error sum and feedback branch" }),
    "제어 루프를 하나로 정할 수 없습니다. 신호선을 선택하세요.");
  const multi = { reason: "feedbackPwm", message: "여러 변조기로 이어집니다. 신호선을 선택하세요." };
  assert.equal(acMessage(multi), multi.message);
  const chatter = { code: "comparatorChatter", targetId: "X1/CMP", message: "Comparator X1/CMP switched 5000 times" };
  assert.match(acMessage(chatter), /^비교기 X1\/CMP가 .*주입 크기를 .*히스테리시스/);
  assert.equal(mapReason(chatter), acMessage(chatter));
  assert.equal(acMessage({ reason: "variablePwm" }), stepMessage({ reason: "variablePwm" }));
  const held = { heldCommand: { from: "REF.out" }, signals: { ref: { pin: "REF.out", unit: "1" } } };
  assert.equal(heldValue(held, { value: 3 }), "3");
  assert.equal(heldValue(held, { value: 3, unit: "A" }), "3 A");
  held.signals.ref.unit = "V";
  assert.equal(heldValue(held, { value: 3 }), "3 V");
});

test("tuning keeps the instance path, coefficient sources and only the latest draft", () => {
  assert.equal(tuningPart("X/Y/PI", []), "X");
  assert.equal(tuningPart("X/Y/PI", [{ id: "X" }]), "Y");
  assert.equal(tuningPart("X/Y/PI", [{ id: "X" }, { id: "Y" }]), "PI");
  assert.equal(tuningPart("X/Y/PI", [{ id: "Other" }]), undefined);
  const candidate = { blockId: "X/T", source: { numerator: [1, "K", 3] },
    targets: [0, 2].map(i => ({ definition: "Reg", path: "/parts/T/parameters/numerator/" + i })) };
  const [a, b] = tuningFields(candidate);
  const draft = { values: { [a.identity]: "1/2", [b.identity]: "0" } };
  assert.deepEqual(tuningInput(candidate, draft), { blockId: "X/T", in: "Reg",
    ops: [{ op: "setParameter", id: "T", key: "numerator", value: ["1/2", "K", 0] }] });
  assert.deepEqual(candidate.source.numerator, [1, "K", 3]);
  for (const frequency of ["", "0", "-1", "NaN"]) {
    assert.equal(tuningInput(candidate, { goal: { frequency, margin: "" } }), null);
  }
  assert.deepEqual(tuningInput(candidate, { goal: { frequency: "120", margin: "" } }),
    { blockId: "X/T", goal: { frequency_Hz: 120 } });
  const reply = { revision: "r", sweepId: "s", draft };
  assert.equal(currentPreview(reply, "r", "s", draft), reply);
  assert.equal(currentPreview(reply, "r", "s", { ...draft }), null);
  assert.equal(currentPreview(reply, "r", "s2", draft), null);
  assert.equal(currentPreview(reply, "r2", "s", draft), null);
});

test("lost AC sessions reject unrelated records and a restart wins during recovery", async t => {
  const file = "loop.litzsim";
  const reading = Promise.withResolvers();
  const release = Promise.withResolvers();
  const children = trackCore(t, options => fakeCore(`
    import { createInterface } from "node:readline";
    let id = 0, reads = 0, unavailable = true;
    for await (const line of createInterface({ input: process.stdin })) {
      const { op, sweepId } = JSON.parse(line);
      let reply = { ok: true, version: "fixture" };
      if (op === "acSweepStart") {
        reads = 0;
        reply.sweepId = String(++id);
      }
      if (op === "acSweepStatus") {
        ++reads;
        if (reads === 1) Object.assign(reply, { sweepId, done: false, state: "running", rows: [], event: null });
        else reply = { ok: false, error: { code: reads === 2 ? "unknownSweep" : "duplicate" } };
      }
      if (op === "runs") {
        const sweep = { ok: true, state: "completed", circuit: "loop.litzsim", sweepId,
          rows: [{ frequency_Hz: 1000, status: "completed" }] };
        if (!sweepId) reply.sweeps = [{ sweepId: "0" }];
        else if (sweepId === "1" || (sweepId === "5" && unavailable)) {
          unavailable = sweepId !== "5";
          reply = { ok: false, error: { code: "ioError" } };
        } else if (sweepId === "2") reply.sweep = { ...sweep, sweepId: "0" };
        else if (sweepId === "3") reply.sweep = { ...sweep, circuit: "other.litzsim" };
        else if (sweepId === "4") reply.sweep = { ...sweep, rows: null };
        else reply.sweep = sweep;
      }
      console.log(JSON.stringify(reply));
    }
  `, options));
  const host = await activate();
  t.after(() => host.dispose());
  const call = coreCall((op, input) => host.operations[op](input));
  const start = () => call("acSweepStart", { file });
  const read = editor => call("readAcSweep", { file, editor });
  t.mock.method(Date, "now", () => 1000);
  for (const id of ["1", "2", "3", "4"]) {
    await start();
    const live = await read(true);
    assert.equal(live.sweep.sweepId, id);
    assert.deepEqual((await read(false)).sweep, live.sweep);
    for (const editor of [true, false, true]) {
      await assert.rejects(read(editor), { code: "unknownSweep" });
    }
  }

  await start();
  await read(true);
  await assert.rejects(read(true), { code: "unknownSweep" });
  assert.equal((await read(false)).sweep.state, "completed");

  // Hold the disk response until a new start has passed through the owner queue.
  const stream = children[1].child.stdin;
  const write = stream.write.bind(stream);
  t.mock.method(stream, "write", line => {
    reading.resolve();
    release.promise.then(() => write(line));
    return true;
  });
  await start();
  await read(true);
  const old = read(true);
  await Promise.race([reading.promise, old.then(() => assert.fail("missing recovery"))]);
  const next = await start();
  release.resolve();
  assert.equal((await old).sweep.sweepId, next.sweepId);
});

test("an AC sweep stopped after startup is read back without points", async t => {
  const file = "loop.litzsim";
  trackCore(t, options => fakeCore(`
    import { createInterface } from "node:readline";
    for await (const line of createInterface({ input: process.stdin })) {
      const { op, sweepId } = JSON.parse(line);
      const result = { ok: true, circuit: "loop.litzsim", sweepId, rows: [], event: null };
      let reply = { ok: true, version: "fixture" };
      if (op === "runs") {
        if (!sweepId) reply.sweeps = [{ sweepId: "1" }];
        else reply.sweep = { ...result, state: "blocked", operating: { loads: [{ values: [5, 2.5] }] } };
      }
      console.log(JSON.stringify(reply));
    }
  `, options));
  const host = await activate();
  t.after(() => host.dispose());
  const call = coreCall((op, input) => host.operations[op](input));
  const { sweep } = await call("readAcSweep", { file });
  assert.equal(sweep.state, "blocked");
  assert.equal(sweep.done, true);
  assert.deepEqual(sweep.rows, []);
  assert.deepEqual(sweep.operating.loads, [{ values: [5, 2.5] }]);
});

test("a lost AC sweep is recovered without points unless it claims to be complete", async t => {
  const file = "loop.litzsim";
  trackCore(t, options => fakeCore(`
    import { createInterface } from "node:readline";
    let id = 0;
    for await (const line of createInterface({ input: process.stdin })) {
      const { op, sweepId } = JSON.parse(line);
      let reply = { ok: true, version: "fixture" };
      if (op === "acSweepStart") reply.sweepId = String(++id);
      if (op === "acSweepStatus") reply = { ok: false, error: { code: "unknownSweep" } };
      if (op === "runs") {
        if (!sweepId) reply.sweeps = [];
        else reply.sweep = { ok: true, circuit: "loop.litzsim", sweepId, rows: [], state: sweepId === "1" ? "blocked" : "completed" };
      }
      console.log(JSON.stringify(reply));
    }
  `, options));
  const host = await activate();
  t.after(() => host.dispose());
  const call = coreCall((op, input) => host.operations[op](input));
  await call("acSweepStart", { file });
  assert.equal((await call("readAcSweep", { file })).sweep.state, "blocked");
  await call("acSweepStart", { file });
  await assert.rejects(call("readAcSweep", { file }), { code: "unknownSweep" });
});

test("AC readers share one final reply, reopen by circuit and restore the latest saved sweep", async t => {
  const children = trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-ac-"));
  const file = path.join(folder, "loop.litzsim");
  const other = path.join(folder, "other.litzsim");
  const document = JSON.parse(readFileSync(new URL("../examples/buck-ac-sweep.litzsim", import.meta.url), "utf8"));
  for (const name of [file, other]) writeFileSync(name, JSON.stringify(document));
  let host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const settings = { blockId: "INJ", mode: "loop", from_Hz: 1000, to_Hz: 1000, peak: 0.01 };
  const { revision } = await call("inspect", { file, only: "revision" });
  const preview = (settings, more) => call("acSweepPreview", { file, expectedRevision: revision, settings, ...more });
  assert.equal((await preview(settings)).count, 1);
  const form = { points: "1" };
  const start = () => call("acSweepStart", { file, document, settings, expectedRevision: revision, snapshot: form });
  const read = () => call("readAcSweep", { file });
  const finish = () => waitFor(async () => (await read()).sweep, sweep => sweep.done);
  // The owner can exit after publication but before either screen collects the table.
  const first = await start();
  const saved = async sweepId => (await call("runs", { file, sweepId })).sweep;
  await waitFor(async () => {
    const { sweeps } = await call("runs", { file, sweeps: true });
    if (!sweeps.some(sweep => sweep.sweepId === first.sweepId)) return { listed: false };
    return { listed: true, ...await saved(first.sweepId) };
  }, sweep => sweep.state === "completed");
  const disconnect = async owner => {
    assert.equal(owner.child.kill("SIGKILL"), true);
    await owner.closed;
  };
  await disconnect(children[0]);
  const alias = process.platform === "win32" ? file.toUpperCase() : file;
  const completed = (await call("readAcSweep", { file: alias })).sweep;
  assert.equal(completed.sweepId, first.sweepId);
  assert.equal(completed.state, "completed");
  assert.deepEqual(await finish(), completed);
  const next = await call("acSweepStart", { file, document, expectedRevision: revision,
    settings: { ...settings, from_Hz: 10, to_Hz: 2000, points: 21, jobs: 2 } });
  const owner = children.at(-1);
  const editor = () => call("readAcSweep", { file, editor: true });
  await waitFor(async () => (await editor()).sweep, sweep => sweep.rows.length > 0);
  await disconnect(owner);
  const partial = await saved(next.sweepId);
  assert.equal(partial.state, "incomplete");
  const [lost, plot] = await Promise.all([editor(), read()]);
  assert.equal(lost.sweep.done, true);
  assert.equal(lost.sweep.sweepId, next.sweepId);
  assert.equal(lost.sweep.state, "incomplete");
  assert.match(lost.sweep.interrupted, /종료되었습니다.*AC 스윕이 중단/);
  assert.deepEqual(lost.sweep.rows, partial.rows);
  assert.deepEqual(plot.sweep, lost.sweep);
  assert.deepEqual((await read()).sweep, lost.sweep);
  const fresh = await activate();
  try {
    const cold = await coreCall((op, input) => fresh.operations[op](input))("readAcSweep", { file });
    assert.equal(cold.sweep.sweepId, next.sweepId);
    assert.equal(cold.sweep.state, "incomplete");
    assert.equal(cold.sweep.interrupted, undefined);
  } finally {
    await fresh.dispose();
  }
  const { sweepId } = await start();
  assert.equal((await read()).sweep.sweepId, sweepId);
  assert.equal((await call("readAcSweep", { file: other })).sweep, null);
  const result = await finish();
  assert.equal(result.state, "completed");
  const reopen = () => call("readAcSweep", { file: file.toUpperCase(), editor: true });
  const [a, b] = await Promise.all([reopen(), reopen()]);
  assert.deepEqual(a.sweep, result);
  assert.deepEqual(b.sweep, result);
  assert.deepEqual(a.snapshot, form);
  await host.dispose();
  host = await activate();
  const restored = await read();
  assert.equal(restored.sweep.sweepId, sweepId);
  assert.equal(restored.sweep.baseRevision, revision);
  assert.deepEqual(restored.sweep.rows, result.rows);
  const base = { file, expectedRevision: revision, sweepId };
  const candidate = (await call("tuningCandidates", base)).candidates[0];
  const kp = tuningFields(candidate).find(f => f.name === "Kp");
  const draft = { values: { [kp.identity]: "1/20" } };
  const { version } = await call("writeTuningDraft", { ...base, version: 0, draft });
  const tuned = await call("tuningPreview", { ...base, version, draft, input: tuningInput(candidate, draft) });
  assert.equal(tuned.draftTargets.find(t => t.path === kp.path).value, 0.05);
  assert.deepEqual((await call("readTuningDraft", { file, expectedRevision: revision })).draft, draft);
  assert.equal((await call("readTuningDraft", { file: other, expectedRevision: revision })).draft, null);
  assert.equal((await call("readTuningDraft", { file, expectedRevision: tuned.draftRevision })).draft, null);
  const plan = { file, sweepId, revision, token: tuned.token };
  assert.deepEqual((await call("tuningPlan", plan)).ops, tuned.ops);
  await assert.rejects(call("tuningPlan", { ...plan, file: other }));
  await call("shareTuningSource", { file, document, revision });
  const ki = tuningFields(candidate).find(f => f.name === "Ki");
  await assert.rejects(call("writeTuningDraft", { ...base, version: 0, draft: { values: { [ki.identity]: "135" } } }),
    { code: "draftConflict" });
  assert.deepEqual((await call("readTuningDraft", base)).draft, draft);
  const input = tuningInput(candidate, draft);
  const step = await call("tuningPreview", { ...base, version, draft, input, sum: "ERR" });
  assert.deepEqual((await call("tuningPlan", plan)).ops, tuned.ops);
  assert.deepEqual((await call("tuningPlan", { ...plan, token: step.token })).ops, tuned.ops);
  await call("writeTuningDraft", { ...base, version, draft: { values: {} } });
  await assert.rejects(call("tuningPlan", { ...plan, token: step.token }));
  await assert.rejects(call("tuningPreview", { ...base, version, draft, input, sum: "ERR" }));
  await assert.rejects(call("tuningPlan", plan));
  // The conditions as the response tab repeats them.
  const again = result => measureSettings(result, conditionForm({ result, snapshot: null }));
  const repeat = again(result);
  for (const [key, value] of Object.entries(settings)) assert.equal(repeat[key], value);
  assert.equal((await preview(repeat, { editor: true })).count, 1);
  const target = { blockId: "PI" };
  const { selection } = await call("acTarget", { document, target });
  assert.equal(selection.site.reused, "INJ");
  assert.equal(signalName(selection, "PI_out"), "PI 듀티 (0–1)");
  assert.deepEqual(drawingChannels({ document, trail: [] }, selection, { part: "L1" }), ["L1_A", "L1_V"]);
  await call("acSweepStart", { file, document, expectedRevision: revision,
    settings: { target, from_Hz: 1000, to_Hz: 1000, points: 1, peak: 0.01 } });
  const measured = await finish();
  const rerun = again(measured);
  assert.equal(rerun.points, 1);
  assert.equal((await preview(rerun)).selection.site.reused, "INJ");
  assert.equal(signalName(selection, "REF_out"), "REF 출력");
  const plant = selection.responses.find(r => r.kind === "plant");
  const weak = { ...measured, selection: { ...selection, selected: plant }, rows: [{ warnings: ["weakReference"] }] };
  assert.equal(directTarget({ ...weak, rows: [{ warnings: [] }] }), undefined);
  assert.equal(directTarget({ ...weak, selection: { ...selection, selected: { ...plant, reference: "REF_out" } } }), undefined);
  assert.equal(directTarget({ ...weak, rows: [{ warnings: ["weakCommand"], commandSnr_dB: { PI_out: 9 } }] }).injectAt, "PI.out");
  const direct = directTarget(weak);
  assert.equal(direct.injectAt, "PI.out");
  const injected = (await call("acTarget", { document, target: direct })).selection;
  assert.equal(injected.selected.kind, "plant");
  assert.doesNotMatch(signalName(injected, injected.selected.reference), /TuneAc/);
  const response = pair => call("acResponse", { file, sweepId: measured.sweepId, pair });
  for (const r of [...selection.responses, { kind: "custom", output: "L1_A", reference: "PI_out" }]) {
    const { sweep } = await response(pairOf(r));
    assert.equal(sweep.selection.selected.kind, r.kind);
    assert.equal(sweep.rows[0].runId, measured.rows[0].runId);
  }
  await assert.rejects(response({ output: "VC_V", reference: "INJ_in" }),
    { reason: "injectionBetween", expected: "INJ_out" });
});

test("map operations share the working document and cancel through the owning connection", async t => {
  const children = trackCore(t, undefined, { captureStderr: true });
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-map-"));
  const file = path.join(folder, "buck.litzsim");
  const document = JSON.parse(readFileSync(new URL("../examples/buck-voltage-loop.litzsim", import.meta.url), "utf8"));
  writeFileSync(file, JSON.stringify(document));
  const host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const blockId = "PI";
  document.parts.PI.parameters.ki = 120;
  const { revision, selection } = await call("tuningMapCheck", { document, blockId });
  assert.equal(selection.ki.value, 120);
  const base = { file, document, expectedRevision: revision, blockId };
  const { mapId } = await call("startMap", { ...base, settings: { step: { duration_s: 2 } } });
  await call("tuningMapStop", { mapId });
  const read = () => call("readMap", { file });
  const { map: { result } } = await waitForJob(read, result => result.map?.result, children);
  assert.equal(result.baseRevision, revision);
  assert.equal(result.state, "canceled");
  assert.equal(result.mapOk, false);
  assert.equal(result.cells.completed, 0);

  // A tab can disappear while serve is returning the last frame.
  const started = await call("startMap", { ...base,
    settings: { frequencies_Hz: [100], phaseMargins_deg: [90], sweep: { to_Hz: 100 } } });
  const { map } = await waitForJob(read, result => result.map?.result, children);
  assert.deepEqual((await read()).map, map);
  assert.equal(map.mapId, started.mapId);
  const measured = map.result;
  const cell = measured.rows[0];
  if (!cell) assert.fail(`Missing map cell: ${JSON.stringify(measured)}`);
  assert.equal(cell.status, "completed");
  assert.deepEqual(mapTrace(cell, "sample").averages, cell.samples);
  assert.deepEqual(mapTrace(cell, "average").averages, cell.averages);
  assert.notDeepEqual(cell.samples, cell.averages);
  const plan = { file, mapId: map.mapId, revision, caseId: cell.caseId };
  assert.deepEqual((await call("mapPlan", plan)).ops, cell.applyOps);
  await assert.rejects(call("mapPlan", { ...plan, revision: "stale" }));
  const grid = { sweepId: measured.sweepId, frequencies_Hz: [100, 200, 400], phaseMargins_deg: [90, 105, 120] };
  assert.deepEqual(nearby(grid, cell), { sweepId: measured.sweepId, frequencies_Hz: [50, 100, 150], phaseMargins_deg: [82.5, 90, 97.5] });
  assert.deepEqual(longerStep({ ...measured, error: { code: "unsettledBaseline" },
    before: { status: "completed", preStepInBand: true, settled_s: null } }), { duration_s: 0.08 });
  await call("leaveMap", plan);
  assert.equal((await read()).map, undefined);
});

test("step tab keeps one-shot results by file and validates unmeasured drafts", async t => {
  const children = trackCore(t, undefined, { captureStderr: true });
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-step-"));
  const file = path.join(folder, "buck.litzsim");
  const document = JSON.parse(readFileSync(new URL("../examples/buck-voltage-loop.litzsim", import.meta.url), "utf8"));
  writeFileSync(file, JSON.stringify(document));
  const host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const { revision } = await call("inspect", { file });
  const base = { file, expectedRevision: revision };
  const catalog = await call("stepResponsePreview", base);
  const form = initialStep(catalog);
  const settings = stepSettings(form);
  assert.equal(settings.duration_s, 0.04);
  assert.equal(settings.tolerance, 0.02);
  const draft = { blockId: "PI", values: { [JSON.stringify([null, "/parts/PI/parameters/ki"])]: "127" } };
  const { version } = await call("writeTuningDraft", { ...base, version: 0, draft });
  const candidate = catalog.loops[0].compensators[0];
  const input = tuningInput({ blockId: candidate.id, targets: candidate.targets.map(t => ({ ...t, definition: t.in })) }, draft);
  const preview = { ...base, draft, version, sum: form.sum, sweepId: null };
  await assert.rejects(call("tuningPreview", { ...preview, input: { ...input,
    ops: [{ op: "setParameter", id: "PI", key: "initialIntegral", value: 1 }] } }));
  const edit = await call("tuningPreview", { ...preview, input });
  await call("stepResponseStart", { ...base, settings, version, comparison: { sweepId: null, token: edit.token },
    snapshot: { form } });
  const read = () => call("readStep", { file });
  const finish = () => waitForJob(read, result => result.step, children);
  const session = await finish();
  assert.deepEqual(session.step.rows.map(r => r.status), ["completed", "completed"]);
  assert.equal(session.step.rows[1].preAverages.length, 45);
  assert.deepEqual(await read(), session);
  assert.equal((await call("readStep", { file: path.join(folder, "other.litzsim") })).step, null);
  assert.equal(stepStale(session, revision, form, edit), false);
  // The same goal can produce different PI edits after remeasurement.
  for (const changed of [null, { ops: [] }, { ...edit, in: "sub" }, { ...edit, blockId: "PI2" },
    { ...edit, ops: [{ ...edit.ops[0], value: 128 }] }]) {
    assert.equal(stepStale(session, revision, form, changed), true);
  }
  assert.equal(stepStale(session, revision, { ...form, duration: "4" }, edit), true);
  assert.equal(stepStale(session, "changed", form, edit), true);

  const single = { ...base, settings, version, snapshot: { form } };
  await call("stepResponseStart", { ...single, settings: { ...settings, duration_s: 1.5 } });
  assert.equal((await read()).step.done, false);
  assert.equal(children[0].child.kill("SIGKILL"), true);
  await children[0].closed;
  const lost = await read();
  assert.match(lost.interrupted, /종료되었습니다.*계단 응답이 중단/);
  assert.equal(lost.step, null);
  assert.equal((await read()).step, null);
  await call("stepResponseStart", single);
  const restarted = await finish();
  assert.equal(stepStale(restarted, revision, form, { ops: [] }), false);
});

test("step tab uses block defaults and explains exclusions and preview failures by reason", async t => {
  trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-step-"));
  const host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const doc = JSON.parse(readFileSync(new URL("../examples/buck-voltage-loop.litzsim", import.meta.url), "utf8"));
  async function preview(name, document = doc) {
    const file = path.join(folder, name + ".litzsim");
    writeFileSync(file, JSON.stringify(document));
    const { revision } = await call("inspect", { file });
    return call("stepResponsePreview", { file, expectedRevision: revision });
  }
  doc.parts.REF = { type: "step", parameters: { stepTime_s: .055, before: 0, after: 0 } };
  const equal = await preview("equal");
  const form = initialStep(equal);
  assert.equal(stepProblem(equal, form), "변경 전후 값이 같습니다. 서로 다른 값을 입력하세요.");
  assert.deepEqual(equal.loops[0].stimuli.map(s => s.kind), ["reference"]);
  doc.parts.REF.parameters.after = 3;
  const catalog = await preview("changed");
  const updated = restoreStep(catalog, form);
  assert.equal(stepProblem(catalog, updated), undefined);
  assert.deepEqual(stepSettings(updated).stimulus, { kind: "reference", id: "REF", before: 0, after: 3 });
  const loop = catalog.loops[0];
  const load = { ...updated, ...stepSelection(loop, loop.stimuli[1]) };
  assert.deepEqual(stepSettings(load).stimulus, { kind: "resistance", id: "R1", after: 5 });

  doc.parts.REF.parameters = { stepTime_s: .055, before: 2.5, after: 0 };
  const zero = await preview("zero");
  assert.equal(stepProblem(zero, initialStep(zero)), undefined);
  assert.deepEqual(zero.excluded.map(e => [e.targetId, e.reason]), [["R1", "zeroTarget"]]);
  assert.ok(stepLoadNotice(zero, zero.loops[0]).includes("부하 시험"));
  assert.equal(stepLoadNotice(catalog, loop), undefined);

  doc.parts.REF.state = "disabled";
  await assert.rejects(preview("disabled"), e => {
    const message = stepMessage(e);
    return e.reason === "disabledSignalDriver" && message.includes("REF") &&
      message.includes("ERR.in1") && message.includes("활성으로 되돌리세요");
  });
  delete doc.parts.REF.state;
  const reference = doc.nets.reference;
  delete doc.nets.reference;
  await assert.rejects(preview("unwired"), e => e.reason === "unconnectedSignalInput" &&
    stepMessage(e).includes("ERR.in1") && stepMessage(e).includes("다시 연결하세요"));
  doc.nets.reference = reference;

  const buck = JSON.parse(readFileSync(new URL("../examples/buck-ac-sweep.litzsim", import.meta.url), "utf8"));
  buck.parts.REF = { type: "step", parameters: {
    stepTime_s: .055, before: 2.5, after: 3, sampleClock: { mode: "pwm", pwm: "PWM", position: 0 },
  } };
  const file = path.join(folder, "buck.litzsim");
  writeFileSync(file, JSON.stringify(buck));
  const opened = await call("inspect", { file });
  const grouped = await call("apply", {
    document: opened.document, expectedRevision: opened.revision,
    ops: [{ op: "createSubcircuit", ids: ["ERR"], name: "Compare" }],
  });
  const disconnected = await call("apply", {
    document: grouped.document, expectedRevision: grouped.layout.revision,
    ops: [{ op: "disconnect", pin: "X1.reference" }],
  });
  await assert.rejects(preview("open-port", disconnected.document), e => {
    assert.equal(e.reason, "unconnectedSignalInput");
    assert.equal(e.targetId, "X1.reference");
    assert.deepEqual(e.relatedIds, ["X1.reference"]);
    assert.equal(stepMessage(e, true), "X1.reference에 입력 신호가 없습니다. 이 단자에 신호 출력을 다시 연결하세요.");
    return true;
  });

  doc.parts.REF = { type: "carrier", parameters: { frequency_Hz: 10000, phase_deg: 0, amplitude_pp: 1, offset: .5, waveform: 1 } };
  const blocked = await preview("carrier");
  assert.equal(blocked.excluded[0].reason, "unsupportedReference");
  assert.ok(stepMessage({ ...blocked.excluded[0], message: "changed" }).includes("계단 지령"));
  doc.simulation.timeStep_s = 3e-7;
  await assert.rejects(preview("grid"), e => e.reason === "pwmGrid" && stepMessage(e).includes("해석 간격"));
});

test("step comparison explains how to keep the time step fixed when tuning gain", () => {
  const error = { code: "invalidCircuit", reason: "comparisonTimeStep", targetId: "timeStep_s", message: "changed" };
  const message = "이득과 해석 간격에 같은 변수를 사용해 두 값이 함께 바뀝니다. 비교하려면 해석 간격을 고정하세요.";
  assert.equal(stepMessage(error), message);
  assert.equal(stepMessage(error, true), "timeStep_s · " + message);
  assert.equal(stepMessage({ ...error, reason: "unknown" }), error.message);
});

test("step trace retains pre-edge midpoints and both extrema in a single column", () => {
  const row = { preAverages: [1, 2], averages: [3, 8, 4, -1, 5] };
  const points = stepTrace(row, 1, -1, 5, 1);
  assert.deepEqual(points, [{ t: -.5, v: 2 }, { t: 1.5, v: 8 }, { t: 3.5, v: -1 }, { t: 4.5, v: 5 }]);
});

test("step ranges use the slower settling time and only available history", () => {
  const step = { period_s: .001 };
  const row = { averages: Array(900), preAverages: Array(100), settled_s: .036 };
  assert.deepEqual(stepRanges(step, [row]).fit, [-10, 90]);
  assert.deepEqual(stepRanges(step, [row, { ...row, settled_s: .072 }]).fit, [-20, 180]);
  const unsettled = stepRanges(step, [row, { ...row, settled_s: null }]);
  assert.deepEqual(unsettled.fit, [-100, 900]);
  assert.deepEqual(unsettled.full, unsettled.fit);
  assert.deepEqual(stepRanges(step, [{ ...row, preAverages: Array(20) }]).full, [-20, 900]);
  assert.deepEqual(stepRanges(step, [{ ...row, settled_s: 0 }]).fit, [-20 / 9, 20]);
});

test("deviation follows each first band entry or crossing and keeps the whole load drop", () => {
  const step = { target: 10, targetBefore: 2, band: .25 };
  const row = averages => ({ averages, preAverages: [2] });
  const axes = rows => stepAxes(step, rows, 1)[1];
  assert.deepEqual(axes([row([2, 9.8, 9]), row([2, 4, 12, 10])]), axes([row([10, 9, 12])]));
  const load = { ...step, targetBefore: 10 };
  assert.ok(stepAxes(load, [row([10, 3, 9, 10])], 1)[1][0] <= -7);
  assert.ok(stepAxes(load, [{ preAverages: [10], averages: [9, 3, 10] }], 1)[1][0] <= -7);
  assert.ok(axes([row([2, 3])])[0] <= -8);
  assert.equal(commandPath(load, -1, 9, Number, Number), "M-1 10H9");
  assert.equal(commandPath(step, -1, 9, Number, Number), "M-1 2H0V10H9");
  assert.equal(commandPath(step, -2, -1, Number, Number), "M-2 2H-1");
});

test("the last run tells a screen's own run apart, takes a batch of one from the CLI and leaves sweeps out", async t => {
  const children = trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-latest-"));
  const file = path.join(folder, "rc.litzsim");
  const document = JSON.parse(readFileSync(new URL("../examples/rc.litzsim", import.meta.url), "utf8"));
  writeFileSync(file, JSON.stringify(document));
  let host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const last = async () => (await call("latestRun", { file })).run;
  assert.equal(await last(), null);

  // The record of a run can be on disk before its start is answered.
  const { revision } = await call("inspect", { file });
  const starting = call("start", { file, document, expectedRevision: revision });
  assert.deepEqual(await call("latestRun", { file }), { ok: true, starting: true });
  const { runId } = await starting;
  const ended = await waitFor(last, run => run.state === "completed");
  assert.deepEqual([ended.runId, ended.own], [runId, true]);

  // A sweep of one value leaves a run of its own, also for a Host that did not start it.
  const batch = values => ({
    version: 1, targets: { x: { op: "setParameter", id: "V1", key: "voltage_V" } },
    cases: values.map(x => ({ caseId: "v" + x, values: { x } })),
    measures: [{ id: "v", stat: "average", channel: "VC_V", from_s: 0, to_s: document.simulation.stopTime_s }],
  });
  const { batchId } = await call("batchStart", { file, document, expectedRevision: revision, batch: batch([3]) });
  const { rows } = await waitFor(() => call("batchStatus", { batchId }), job => job.done);
  assert.equal(rows[0].status, "completed");
  await host.dispose();
  await Promise.all(children.map(core => core.closed));
  host = await activate();
  const { runs } = await call("runs", { file });
  assert.deepEqual(runs.map(run => [run.runId, run.grouped]), [[rows[0].runId, true], [runId, undefined]]);
  assert.deepEqual([(await last()).runId, (await last()).own], [runId, false]);

  const cases = path.join(folder, "cases.json");
  const outside = values => {
    writeFileSync(cases, JSON.stringify(batch(values)));
    const { status, stdout } = childProcess.spawnSync(executable, ["batch", file, "--cases", cases], { encoding: "utf8" });
    assert.equal(status, 0, stdout);
    return JSON.parse(stdout).rows.map(row => row.runId);
  };
  const [one] = outside([4]);
  assert.deepEqual([(await last()).runId, (await last()).own], [one, false]);
  outside([5, 6]);
  assert.equal((await last()).runId, one);
});

test("runs compare with the shared document of the asked revision or with the saved file", async t => {
  trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-host-"));
  const file = path.join(folder, "rc.litzsim");
  const source = JSON.parse(readFileSync(new URL("../examples/rc.litzsim", import.meta.url), "utf8"));
  writeFileSync(file, JSON.stringify(source));
  const host = await activate();
  t.after(async () => {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  });
  const call = coreCall((op, input) => host.operations[op](input));
  const opened = await call("inspect", { file });
  // A finished run as saved. A real one would still be writing here when the test compares or cleans up.
  const runId = "20261222-120000";
  const runFolder = path.join(folder, "runs", "rc", runId);
  mkdirSync(runFolder, { recursive: true });
  writeFileSync(path.join(runFolder, "circuit.litzsim"), JSON.stringify(opened.document));
  writeFileSync(path.join(runFolder, "status.lock"), "");
  writeFileSync(path.join(runFolder, "status.json"), JSON.stringify({
    runId, circuit: "rc.litzsim", startedAt: Date.parse("2026-12-22T12:00:00"), revision: opened.revision,
    state: "completed", simulatedTime: source.simulation.stopTime_s, stopTime: source.simulation.stopTime_s,
  }));
  const edited = await call("apply", { document: opened.document, expectedRevision: opened.revision,
    ops: [{ op: "setSimulation", key: "stopTime_s", value: 2 * source.simulation.stopTime_s }] });
  const revision = edited.layout.revision;
  await call("shareTuningSource", { file, revision, document: edited.document });
  const compare = input => call("compareRuns", { file, ...input });
  const working = await compare({ expectedRevision: revision, editor: true });
  assert.equal(working.revision, revision);
  assert.deepEqual(working.runs[runId].changes.map(change => change.key), ["stopTime_s"]);
  // A newer edit was not shared yet, and a closed editor leaves its document behind.
  await assert.rejects(compare({ expectedRevision: opened.revision, editor: true }), /회로가 바뀌었습니다/);
  const saved = await compare({ expectedRevision: revision, editor: false });
  assert.equal(saved.revision, opened.revision);
  assert.deepEqual(saved.runs[runId].changes, []);
});

test("Host respawns after the real core is killed, recovers the run status and saves the editor document", async t => {
  assert.ok(executable, "build the core first: cargo build --release");
  const children = trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-host-"));
  const file = path.join(folder, "long.litzsim");
  const source = JSON.parse(readFileSync(new URL("../examples/rc.litzsim", import.meta.url), "utf8"));
  source.simulation.stopTime_s = 100_000;
  source.simulation.outputStep_s = 1;
  writeFileSync(file, JSON.stringify(source));
  const host = await activate();
  const call = coreCall((op, input) => host.operations[op](input));
  try {
    const opened = await call("inspect", { file });
    const edited = await call("apply", {
      document: opened.document, expectedRevision: opened.revision,
      ops: [{ op: "setSimulation", key: "stopTime_s", value: 99_999 }],
    });
    const started = await call("start", { file, document: edited.document, expectedRevision: edited.layout.revision });
    const query = { file, runId: started.runId };
    const running = await waitFor(() => call("status", query), status => {
      assert.equal(status.state, "running");
      return status.solverPid;
    });

    const original = children[0];
    assert.equal(original.child.kill("SIGKILL"), true);
    await original.closed;
    const readStatus = () => JSON.parse(readFileSync(path.join(started.runDirectory, "status.json"), "utf8"));
    const canceled = await waitFor(readStatus, status => status.state === "canceled");
    assert.equal(canceled.revision, edited.layout.revision);
    await waitFor(() => ({ solverPid: running.solverPid, alive: processAlive(running.solverPid) }), status => !status.alive);
    t.diagnostic("Force-killed serve: active run persisted as canceled and the solver exited.");

    await call("ping");
    assert.equal(children.length, 3, "the interactive reader survived the owner restart");
    assert.ok(processAlive(children[1].child.pid));
    const lost = await call("status", query);
    assert.equal(lost.state, "canceled");
    assert.match(lost.interrupted, /종료되었습니다.*실행이 중단/);
    const next = await call("start", { file, document: edited.document, expectedRevision: edited.layout.revision });
    const stopped = { file, runId: next.runId };
    await waitFor(() => call("status", stopped), status => status.solverPid);
    await call("stop", stopped);
    await waitFor(() => call("status", stopped), status => status.state === "canceled");
    const owner = children.at(-1);
    owner.child.kill("SIGKILL");
    await owner.closed;
    assert.equal((await call("status", stopped)).interrupted, undefined, "a stopped run was not lost with its core");
    const after = await call("apply", {
      document: edited.document, expectedRevision: edited.layout.revision,
      ops: [
        { op: "setSimulation", key: "outputStep_s", value: 2 },
        { op: "setSimulation", key: "outputStart_s", value: 99_000 },
      ],
    });
    const saved = await call("save", { file, document: after.document, expectedDiskRevision: opened.diskRevision });
    const reopened = await call("inspect", { file });
    assert.equal(reopened.diskRevision, saved.diskRevision);
    assert.equal(reopened.document.simulation.stopTime_s, 99_999);
    assert.equal(reopened.document.simulation.outputStep_s, 2);
    assert.equal(reopened.document.simulation.outputStart_s, 99_000);
  } finally {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  }
  assert.ok(children.every(({ child }) => !processAlive(child.pid)));
});

// Answers every request, or holds the replies back like a core on a busy PC. While
// held it also ignores the end of its input, so only a kill can end it. The
// parent hears of each request as it arrives, so no test waits for the clock.
function gatedCore(options, status = { state: "running" }) {
  return fakeCore(`
    import { createInterface } from "node:readline";
    let held = false, id = 0;
    const waiting = [];
    const replies = {
      ping: () => ({ version: "fixture" }), status: () => (${JSON.stringify(status)}),
      start: () => ({ runId: "run" + ++id, state: "running" }),
      batchStart: () => ({ batchId: process.pid * 10 + ++id }), batchStatus: () => ({ done: false, rows: [] }),
      stepResponseStart: () => ({ stepId: "s" + ++id }), acSweepStart: () => ({ sweepId: "a" + ++id }),
      tuningMapStart: () => ({ mapId: "m" + ++id }), tuningMapCheck: () => ({ selection: {} }),
      runs: () => ({ sweeps: [], sweep: { ok: false } }),
    };
    function drain() {
      while (!held && waiting.length) {
        const op = waiting.shift();
        console.log(JSON.stringify({ ok: true, op, ...replies[op]?.() }));
      }
    }
    process.on("message", value => { held = value; drain(); process.send(value ? "held" : "released"); });
    createInterface({ input: process.stdin }).on("line", line => {
      const { op } = JSON.parse(line);
      waiting.push(op);
      process.send(op);
      drain();
    }).on("close", () => { if (!held) process.exit(); });
  `, { ...options, stdio: ["pipe", "pipe", "pipe", "ipc"] });
}

async function heard({ child }, wanted, act) {
  const seen = Promise.withResolvers();
  const listen = message => { if (message === wanted) seen.resolve(); };
  child.on("message", listen);
  const result = act();
  await seen.promise;
  child.off("message", listen);
  return result;
}
const setHeld = (core, held) => heard(core, held ? "held" : "released", () => { core.child.send(held); });

test("a slow owner keeps its jobs, answers in order and takes a stop at once; a silent one ends", { timeout: 10000 }, async t => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const children = trackCore(t, gatedCore);
  const host = await activate();
  t.after(() => host.dispose());
  const call = coreCall((op, input) => host.operations[op](input));
  const file = path.resolve("slow.litzsim");
  const start = () => call("batchStart", { file, snapshot: {} });
  const { batchId } = await start();
  const { runId } = await call("start", { file });
  const [owner] = children;

  await setHeld(owner, true);
  // Wrap the pending replies: an async function would otherwise wait for them.
  const { status } = await heard(owner, "batchStatus", () => ({ status: call("batchStatus", { batchId }) }));
  t.mock.timers.tick(59_000);
  const { stop } = await heard(owner, "batchStop", () => ({ stop: call("batchStop", { batchId }) }));
  // A run's progress and stop, the waveform tab's lookup, edits and saves go on beside the waiting owner.
  assert.equal((await call("status", { file, runId })).op, "status");
  assert.equal((await call("status", { directory: path.dirname(file), runId })).op, "status");
  assert.equal((await call("stop", { file, runId })).op, "stop");
  assert.equal((await call("apply")).op, "apply");
  assert.equal((await call("save")).op, "save");
  await setHeld(owner, false);
  assert.equal((await status).op, "batchStatus");
  assert.equal((await stop).op, "batchStop");
  assert.equal((await call("batchStatus", { batchId })).op, "batchStatus");
  assert.equal(children.length, 2, "one owner and one interactive core");

  await setHeld(owner, true);
  const { silent } = await heard(owner, "batchStatus", () => ({ silent: call("batchStatus", { batchId }) }));
  const failed = assert.rejects(silent, error => error.code === "coreStopped"
    && /60초 동안 응답하지 않아.*스윕이 중단/.test(error.message));
  t.mock.timers.tick(60_000);
  await failed;
  assert.equal(processAlive(owner.child.pid), false);
  await assert.rejects(call("readSweep", { file }), { code: "coreStopped" });
  const again = await start();
  assert.notEqual(again.batchId, batchId);
  assert.equal((await call("batchStatus", again)).op, "batchStatus");
});

test("each lost job names the ended core and itself, and starts again without reopening", { timeout: 20000 }, async t => {
  let owner;
  const children = trackCore(t, options => {
    const child = gatedCore(options, { state: "canceled", ownerClosed: true });
    child.on("message", op => { if (/start$/i.test(op)) owner = child; });
    return child;
  });
  const host = await activate();
  t.after(() => host.dispose());
  const call = coreCall((op, input) => host.operations[op](input));
  const file = path.resolve("lost.litzsim");
  await call("shareTuningSource", { file, revision: "r", document: {} });
  const base = { file, expectedRevision: "r", document: {} };
  for (const [job, start, read] of [
    ["실행", () => call("start", base), async ({ runId }) => (await call("status", { file, runId })).interrupted],
    ["스윕", () => call("batchStart", { ...base, snapshot: {} }),
      ({ batchId }) => call("batchStatus", { batchId }).then(() => null, error => error.message)],
    ["계단 응답", () => call("stepResponseStart", { ...base, version: 0 }), async () => (await call("readStep", { file })).interrupted],
    ["AC 스윕", () => call("acSweepStart", base), () => call("readAcSweep", { file }).then(() => null, error => error.message)],
    ["응답 지도", () => call("startMap", base), async () => (await call("readMap", { file })).map.result.error.message],
  ]) {
    const started = await start();
    const { child, closed } = children.find(({ child }) => child === owner);
    child.kill("SIGKILL");
    await closed;
    assert.match(await read(started), new RegExp(`종료되었습니다 \\(종료 코드 SIGKILL\\)\\. 진행 중이던 ${job}[이가] 중단`), job);
    await start();
    assert.notEqual(owner, child, job);
  }
});

test("Host closes a timed-out core before the next request and never replays the failed call", { timeout: 10000 }, async t => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const children = trackCore(t, gatedCore);
  const host = await activate();
  try {
    const call = coreCall((op, input) => host.operations[op](input));
    await call("inspect");
    const interactive = children[1];
    await setHeld(interactive, true);
    const { edit } = await heard(interactive, "apply", () => ({ edit: call("apply") }));
    const failed = assert.rejects(edit, /3초 동안 응답하지 않아/);
    const queued = call("inspect");
    t.mock.timers.tick(3000);
    await failed;
    assert.equal((await queued).op, "inspect");
    assert.equal(children.length, 3);
    assert.equal(processAlive(interactive.child.pid), false);
    assert.equal(processAlive(children[0].child.pid), true, "an edit that times out leaves the jobs alone");
  } finally {
    await host.dispose();
  }
  assert.ok(children.every(({ child }) => !processAlive(child.pid)));
});

test("screen wave points survive JSON transport without changing ordinary wave replies", async t => {
  const points = [
    { row: 0, t_s: 0, value: -0 },
    { row: 4, t_s: 0.1, value: Number.MIN_VALUE },
    { row: 5, t_s: 0.1, value: -Math.PI },
    { row: 2 ** 32, t_s: 0.2, value: Number.MAX_VALUE },
  ];
  const dense = points.map((point, i) => ({ ...point, row: 2 ** 32 + [0, 4, 5, 65535][i] }));
  const reply = { ok: true, complete: true, writtenTime: 0.2, timeRange: [0, 0.2], channels: [
    { name: "X1/전압", unit: "V", minimum: -Math.PI, maximum: Number.MAX_VALUE, points },
    { name: "dense", unit: "V", minimum: -Math.PI, maximum: Number.MAX_VALUE, points: dense },
    { name: "empty", unit: "A", minimum: null, maximum: null, points: [] },
  ] };
  const failure = { ok: false, error: { code: "ioError", message: "파형 읽기 실패" } };
  // JSON.stringify would lose the sign before the fixture even reached the plugin.
  const line = JSON.stringify(reply).replaceAll('"value":0}', '"value":-0.0}');
  trackCore(t, options => fakeCore(`
    import { createInterface } from "node:readline";
    for await (const line of createInterface({ input: process.stdin })) {
      const { op, pointFormat, compactRows, waveFile } = JSON.parse(line);
      if (op === "ping") console.log(JSON.stringify({ ok: true, version: "fixture" }));
      else if (pointFormat || compactRows || waveFile === "missing") console.log(JSON.stringify(${JSON.stringify(failure)}));
      else console.log(${JSON.stringify(line)});
    }
  `, options));
  const host = await activate();
  try {
    const params = { waveFile: "data.litzwave", pixels: 500 };
    assert.deepEqual(await finalReply(host, "wave", params), reply);
    assert.deepEqual(await finalReply(host, "wave", { ...params, pointFormat: "unknown" }), failure);
    const call = coreCall(async (op, input) => {
      const wire = JSON.parse(JSON.stringify(await finalReply(host, op, input)));
      if (wire.ok) {
        assert.equal(typeof wire.channels[0].points, "string");
        // A round trip alone cannot detect matching layout changes on both sides.
        const bytes = Buffer.from(wire.channels[0].points, "base64");
        assert.equal(bytes.length, points.length * 24);
        for (const [i, point] of points.entries()) {
          assert.equal(bytes.readDoubleLE(i * 24), point.row);
          assert.equal(bytes.readDoubleLE(i * 24 + 8), point.t_s);
          assert.equal(bytes.readDoubleLE(i * 24 + 16), point.value);
        }
        assert.equal(wire.channels[0].name, "X1/전압");
        assert.equal(wire.channels[0].rowBase, undefined);
        assert.equal(wire.channels[1].rowBase, 2 ** 32);
        const packed = Buffer.from(wire.channels[1].points, "base64");
        assert.equal(packed.length, dense.length * 18);
        for (const [i, point] of dense.entries()) {
          assert.equal(packed.readUInt16LE(i * 18), point.row - 2 ** 32);
          assert.equal(packed.readDoubleLE(i * 18 + 2), point.t_s);
          assert.equal(packed.readDoubleLE(i * 18 + 10), point.value);
        }
      } else assert.deepEqual(wire, failure);
      return wire;
    });
    const read = input => readWaveFrame(call, input, () => true, () => null);
    assert.deepEqual(await read(params), { trace: reply, extrema: null });
    const truncated = async () => ({ channels: [{ points: Buffer.alloc(23).toString("base64") }] });
    await assert.rejects(readWaveFrame(truncated, params, () => true, () => null), RangeError);
    await assert.rejects(read({ waveFile: "missing" }), failure.error);
  } finally {
    await host.dispose();
  }
});

test("a first wave or measurement can take over three seconds without restarting the core", { timeout: 15000 }, async t => {
  const children = trackCore(t, options => fakeCore(`
    import { createInterface } from "node:readline";
    import { setTimeout as delay } from "node:timers/promises";
    for await (const line of createInterface({ input: process.stdin })) {
      const { op } = JSON.parse(line);
      if (op === "runs") continue; // A single circuit's run list still has the short deadline.
      if (op === "wave" || op === "measure") await delay(3100);
      console.log(JSON.stringify({ ok: true, version: "fixture", op, pid: process.pid }));
    }
  `, options));
  const host = await activate();
  try {
    // Guard new operations too, without making every kind of write slow.
    // pollResult already waits on the original task with its existing ID.
    for (const [name, handler] of Object.entries(host.operations)) {
      if (name !== "pollResult") assert.match(handler.toString(), /(?:=>|return)\s*respond\s*\(/, name);
    }
    const call = coreCall((op, input) => host.operations[op](input));
    const first = await host.operations.wave({});
    assert.ok(first.pendingId);
    const queued = host.operations.measure({});
    const skipped = call("startQuery", { session: "hidden", operation: "runs", input: { directory: path.resolve(".") } });
    await call("cancelStart", { session: "hidden" });
    assert.equal((await call("apply")).pid, children[2].child.pid);
    assert.equal((await call("inspect")).pid, children[2].child.pid);
    const second = await queued;
    assert.ok(second.pendingId, "queue time also counts toward the RPC deadline");
    assert.notEqual(second.pendingId, first.pendingId);
    const rejected = assert.rejects(skipped, /hidden/);
    for (const [op, ticket] of [["wave", first], ["measure", second]]) {
      const result = await call("pollResult", ticket);
      assert.equal(result.op, op);
      assert.equal(result.pid, children[1].child.pid);
      await assert.rejects(call("pollResult", ticket), /expired/);
      assert.equal((await finalReply(host, "ping")).version, "fixture");
      assert.equal(children.length, 3);
      assert.equal(processAlive(children[0].child.pid), true);
    }
    await rejected;
    await assert.rejects(call("startQuery", { session: "shown", operation: "runs", input: { file: path.resolve("rc.litzsim") } }), /3초 동안 응답하지 않아/);
    assert.equal(processAlive(children[1].child.pid), false);
    assert.equal((await call("apply")).pid, children[2].child.pid);
    assert.equal((await call("inspect")).pid, children[2].child.pid);
    assert.equal((await call("waveInfo")).pid, children[3].child.pid);
  } finally {
    await host.dispose();
  }
});

test("Host reports the stderr tail on a failed restart ping and closes permanently on dispose", async t => {
  const children = trackCore(t, (options, index) => {
    if (index !== 1) return realSpawn(executable, ["serve"], options);
    return fakeCore(`
      import { createInterface } from "node:readline";
      for await (const line of createInterface({ input: process.stdin })) {
        const { op } = JSON.parse(line);
        console.error("old diagnostic\\n" + "x".repeat(8192) + "\\nfinal diagnostic (" + op + ")");
        process.exitCode = 2;
        break;
      }
      process.stdin.destroy();
    `, options);
  });
  const host = await activate();
  try {
    children[0].child.kill("SIGKILL");
    await children[0].closed;
    const { error } = await finalReply(host, "start", {});
    assert.equal(error.code, "coreStopped");
    assert.match(error.message, /종료되었습니다/);
    assert.match(error.message, /final diagnostic \(ping\)/);
    assert.doesNotMatch(error.message, /old diagnostic/);
    assert.ok(error.message.length < 4500);
    assert.equal(children.length, 2, "a failed ping does not spawn again in the same call");
    assert.equal(host.status().available, false);
    assert.equal((await finalReply(host, "ping")).ok, true);
    assert.equal(children.length, 3);
    children[2].child.kill("SIGKILL");
    await children[2].closed;
  } finally {
    await host.dispose();
  }
  await assert.rejects(finalReply(host, "ping"), /stopping|unavailable/);
  assert.equal(children.length, 3);
  assert.ok(children.every(({ child }) => !processAlive(child.pid)));
});
