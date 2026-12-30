import assert from "node:assert/strict";
import { test } from "node:test";
import { monitorRecentRuns } from "./recent-runs.js";

function tab() {
  const document = new EventTarget();
  const window = new EventTarget();
  const timers = new Map();
  const panel = { parentElement: null, hidden: false };
  let serial = 0;
  let observer;
  Object.assign(window, {
    setTimeout(callback, delay) {
      const id = ++serial;
      timers.set(id, { callback, delay });
      return id;
    },
    clearTimeout: id => timers.delete(id),
    MutationObserver: class {
      constructor(callback) { observer = this; this.callback = callback; this.observed = new Map(); }
      observe(node, options) { this.observed.set(node, options); }
      disconnect() { this.observed.clear(); }
    },
  });
  Object.assign(document, { defaultView: window, hidden: false });
  const root = {
    ownerDocument: document, parentElement: panel,
    closest(selector) { return selector === "[hidden]" && panel.hidden ? panel : null; },
  };
  return {
    root, document, window, timers,
    setHidden(hidden) {
      panel.hidden = hidden;
      if (observer.observed.get(panel)?.attributeFilter.includes("hidden")) observer.callback();
    },
    async advance(delay) {
      const tasks = [...timers].filter(([, task]) => task.delay === delay);
      for (const [id, task] of tasks) {
        timers.delete(id);
        task.callback();
      }
      await settle();
    },
  };
}

const settle = () => new Promise(resolve => setImmediate(resolve));
const directory = "C:/Workspace/Circuits";
const entry = name => ({
  file: `${directory}/${name}.litzsim`, fileKey: `c:/workspace/circuits/${name.toLowerCase()}.litzsim`,
  directory, directoryKey: "c:/workspace/circuits", runsStamp: "initial",
});
const run = (runId, circuit, state = "completed") => ({runId, circuit, state, channels: [{ name: "I" }]});

test("recent paths are published before one shared-folder scan and focus only polls active runs", async t => {
  const view = tab();
  const folderScan = Promise.withResolvers();
  const entries = [entry("FIRST"), { ...entry("second"), directory: "c:\\workspace\\circuits" }];
  const active = run("2", "first.litzsim", "running");
  const another = run("2", "SECOND.LITZSIM", "running");
  const previous = run("1", "first.litzsim");
  let scanCount = 0;
  let terminal = false;
  const calls = [];
  const publications = [];
  t.after(monitorRecentRuns(view.root, async (op, payload) => {
    calls.push([op, payload]);
    if (op === "listRecentCircuits") return { entries };
    if (op === "runs") {
      assert.deepEqual(payload, { directory });
      scanCount++;
      if (scanCount === 1) return folderScan.promise;
      return { runs: [{ ...active, state: "completed" }, { ...another, state: "completed" }, previous] };
    }
    assert.equal(op, "status");
    return { state: terminal ? "completed" : "running", writtenTime: 0.002 };
  }, rows => publications.push(rows), error => assert.equal(error, "")));
  await settle();
  assert.deepEqual(calls.map(([op]) => op), ["listRecentCircuits"]);
  assert.deepEqual(publications[0].map(row => row.runsLoading), [true, true]);
  await view.advance(0);
  assert.equal(scanCount, 1);
  folderScan.resolve({ runs: [active, another, previous] });
  await settle();
  assert.deepEqual(publications.at(-1).map(row => row.runs.map(run => run.runId)), [["2", "1"], ["2"]]);
  view.window.dispatchEvent(new Event("focus"));
  await settle();
  await view.advance(0);
  assert.equal(scanCount, 1);
  assert.deepEqual(calls.filter(([op]) => op === "status").map(([, p]) => p),
    entries.map(({ file }) => ({ file, runId: "2" })));
  terminal = true;
  await view.advance(1500);
  await view.advance(0);
  assert.equal(scanCount, 2, "both terminal statuses refresh their shared folder once");
});

test("a maintained Host tab stops polling while hidden and resumes without a full scan", async t => {
  const view = tab();
  const calls = [];
  t.after(monitorRecentRuns(view.root, async (op, payload) => {
    calls.push([op, payload]);
    if (op === "listRecentCircuits") return { entries: [entry("first")] };
    if (op === "runs") return { runs: [run("2", "first.litzsim", "running")] };
    return { state: "running" };
  }, () => {}, error => assert.equal(error, "")));
  await settle();
  await view.advance(0);
  assert.equal(view.timers.size, 1);
  view.setHidden(true);
  assert.equal(view.timers.size, 0);
  view.window.dispatchEvent(new Event("focus"));
  await view.advance(1500);
  assert.deepEqual(calls.map(([op]) => op), ["listRecentCircuits", "runs"]);
  view.setHidden(false);
  await settle();
  await view.advance(0);
  assert.deepEqual(calls.map(([op]) => op), ["listRecentCircuits", "runs", "listRecentCircuits", "status"]);
  view.document.hidden = true;
  view.document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(view.timers.size, 0);
  view.document.hidden = false;
  view.document.dispatchEvent(new Event("visibilitychange"));
  await settle();
  await view.advance(0);
  assert.deepEqual(calls.map(([op]) => op).slice(-2), ["listRecentCircuits", "status"]);
});

test("a slow folder does not delay publishing earlier runs or clear later cached rows", async t => {
  const view = tab();
  const slow = Promise.withResolvers();
  const entries = [entry("first"), { ...entry("second"), directory: "D:/Other", directoryKey: "d:/other" }];
  let latest;
  t.after(monitorRecentRuns(view.root, async (op, input) => {
    if (op === "listRecentCircuits") return { entries };
    if (op === "status") return { state: "running", simulatedTime: 1 };
    if (input.directory !== directory) return slow.promise;
    return { runs: [run("1", "first.litzsim", "running")] };
  }, rows => { latest = rows; }, error => assert.equal(error, "")));
  await settle();
  await view.advance(0);
  assert.equal(latest[0].runs[0].state, "running");
  assert.equal(latest[1].runsLoading, true);
  slow.resolve({ runs: [run("2", "second.litzsim")] });
  await settle();
  await view.advance(1500);
  await view.advance(0);
  assert.equal(latest[0].runs[0].simulatedTime, 1);
  assert.equal(latest[1].runs[0].runId, "2");
});

test("hiding and reopening a tab drops the remaining folders and stale results", async t => {
  const view = tab();
  const stalled = Promise.withResolvers();
  const second = { ...entry("second"), directory: "D:/Other", directoryKey: "d:/other" };
  const folders = [];
  const publications = [];
  let first = true;
  t.after(monitorRecentRuns(view.root, async (op, payload) => {
    if (op === "listRecentCircuits") return { entries: first ? [entry("old"), second] : [entry("new")] };
    folders.push(payload.directory);
    return first ? stalled.promise : { runs: [run("2", "new.litzsim")] };
  }, rows => publications.push(rows), error => assert.equal(error, "")));
  await settle();
  await view.advance(0);
  assert.deepEqual(folders, [directory]);
  view.setHidden(true);
  first = false;
  view.setHidden(false);
  await settle();
  await view.advance(0);
  stalled.resolve({ runs: [run("1", "old.litzsim")] });
  await settle();
  assert.deepEqual(folders, [directory, directory]);
  assert.equal(publications.at(-1)[0].runs[0].runId, "2");
  assert.equal(view.timers.size, 1);
});
