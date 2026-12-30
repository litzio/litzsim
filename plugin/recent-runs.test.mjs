import assert from "node:assert/strict";
import { test } from "node:test";
import { followOutsideRuns } from "./editor-commands.js";
import { LATEST_RUN_MS, monitorRecentRuns, watchLatestRun } from "./recent-runs.js";
import { observeRun, runDisplay } from "./run-progress.js";
import { runSignal } from "./rules.js";

function tab(clock = { now: 0 }) {
  const document = new EventTarget();
  const window = new EventTarget();
  const timers = new Map();
  const panel = { parentElement: null, hidden: false };
  let serial = 0;
  let observer;
  Object.assign(window, {
    setTimeout(callback, delay) {
      const id = ++serial;
      timers.set(id, { callback, delay, at: clock.now + delay });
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

const circuit = `${directory}/buck.litzsim`;

/** Runs the timers of tabs that share `clock` for `ms`. Those due together all start before any reply. */
async function pass(clock, tabs, ms) {
  const end = clock.now + ms;
  for (;;) {
    const at = Math.min(...tabs.flatMap(view => [...view.timers.values()].map(task => task.at)));
    if (at > end) break;
    clock.now = at;
    for (const view of tabs) for (const [id, task] of [...view.timers]) if (task.at === at) {
      view.timers.delete(id);
      task.callback();
    }
    await settle();
  }
  clock.now = end;
}

/** Screens of one Host: a message reaches every other one. */
function channels() {
  const listeners = new Set();
  return () => {
    let own;
    return {
      post: message => { for (const listener of [...listeners]) if (listener !== own) listener(structuredClone(message)); },
      subscribe(listener) { own = listener; listeners.add(listener); return () => listeners.delete(listener); },
    };
  };
}

test("two tabs of a circuit read its last run once an interval and both hear a new one; a hidden or closed tab reads nothing", async t => {
  const open = channels();
  const clock = { now: 0 };
  const tabs = [0, 1].map(() => ({ ...tab(clock), channel: open(), seen: [], reads: 0 }));
  let last = { runId: "1", state: "completed" };
  let reply = async () => ({ run: last });
  const stops = tabs.map(view => watchLatestRun(view.root, { channel: view.channel, call: async (op, { file }) => {
    assert.deepEqual([op, file], ["latestRun", circuit]);
    view.reads += 1;
    return reply();
  } }, circuit, run => view.seen.push(run && `${run.runId} ${run.state}`)));
  t.after(() => stops.forEach(stop => stop()));
  await settle();
  for (const view of tabs) [view.reads, view.seen] = [0, []];
  // Both opened at once, so both timers are due at once.
  await pass(clock, tabs, 30 * LATEST_RUN_MS);
  const reads = tabs[0].reads + tabs[1].reads;
  assert.ok(reads >= 28 && reads <= 32, `${reads} readings in 30 intervals`);
  for (const view of tabs) assert.ok(view.seen.length >= 28, "each tab hears every reading");

  last = { runId: "2", state: "running" };
  await pass(clock, tabs, 2 * LATEST_RUN_MS);
  assert.deepEqual(tabs.map(view => view.seen.at(-1)), ["2 running", "2 running"]);

  // A slow reply from before the tab was hidden must not follow the newer one.
  const slow = Promise.withResolvers();
  tabs[1].setHidden(true);
  reply = () => slow.promise;
  await pass(clock, tabs, 2 * LATEST_RUN_MS);
  tabs[0].setHidden(true);
  reply = async () => ({ run: { runId: "2", state: "completed" } });
  tabs[1].setHidden(false);
  await settle();
  assert.equal(tabs[1].seen.at(-1), "2 completed", "the shown tab goes on alone");
  tabs[0].setHidden(false);
  await settle();
  slow.resolve({ run: { runId: "2", state: "running" } });
  await settle();
  assert.equal(tabs[0].seen.at(-1), "2 completed");

  // A failed read and a run still being admitted say nothing.
  const heard = tabs[0].seen.length;
  reply = async () => { throw new Error("offline"); };
  await pass(clock, tabs, 2 * LATEST_RUN_MS);
  reply = async () => ({ starting: true });
  await pass(clock, tabs, 2 * LATEST_RUN_MS);
  assert.equal(tabs[0].seen.length, heard);

  tabs.forEach(view => view.setHidden(true));
  const before = tabs.map(view => view.reads);
  await pass(clock, tabs, 5 * LATEST_RUN_MS);
  assert.deepEqual(tabs.map(view => view.reads), before);
  stops[0]();
  tabs[0].setHidden(false);
  await settle();
  assert.equal(tabs[0].reads, before[0]);
});

test("a tab hidden and shown again and again waits for the reading under way and reads once more", async t => {
  const view = tab();
  const replies = [];
  const seen = [];
  const stop = watchLatestRun(view.root, { call: () => {
    const reply = Promise.withResolvers();
    replies.push(reply);
    return reply.promise;
  } }, circuit, run => seen.push(run.runId));
  t.after(stop);
  for (let i = 0; i < 10; i++) for (const hidden of [true, false]) view.setHidden(hidden);
  await settle();
  assert.equal(replies.length, 1);
  replies[0].resolve({ run: { runId: "1", state: "running" } });
  await settle();
  assert.equal(replies.length, 2);
  assert.deepEqual(seen, [], "the reply of an earlier showing is old");
  replies[1].resolve({ run: { runId: "2", state: "running" } });
  await settle();
  assert.deepEqual([replies.length, seen, view.timers.size], [2, ["2"], 1]);
});

/** A circuit screen that follows the last run of its file. `stored` is the last result the Host kept for it. */
function circuitScreen(stored = null) {
  const screen = { latestRun: { current: null }, runFile: { current: null }, busy: false, shown: [], stored };
  screen.reads = 0;
  screen.watch = file => followOutsideRuns({
    file, isBusy: () => screen.busy, latestRun: screen.latestRun, runFile: screen.runFile, setStart() {},
    readResult: async () => { screen.reads += 1; return screen.stored; },
    updateRun(run, file) {
      screen.latestRun.current = run;
      screen.runFile.current = file;
      screen.shown.push(`${run.runId} ${run.state}`);
    },
  }, () => 50_000);
  return screen;
}
const status = (n, state, more = {}) => ({ runId: String(n), state, startedAt: n * 1000, stopTime: 2, simulatedTime: 1, ...more });

test("the circuit takes over runs started elsewhere, once each and only while it has none of its own", async () => {
  const screen = circuitScreen({ runId: "1" });
  const { latestRun, runFile, shown } = screen;
  const observe = screen.watch(circuit);

  observe(status(1, "completed", { endedAt: 1500 }));
  await settle();
  assert.deepEqual(shown, [], "a result this circuit already showed is old");
  screen.busy = true;
  observe(status(2, "running"));
  assert.deepEqual(shown, [], "a command of this screen goes first");
  screen.busy = false;
  observe(status(2, "running"));
  observe(status(2, "running"));
  assert.deepEqual(shown, ["2 running"]);
  const { attempt, outside } = latestRun.current;
  assert.deepEqual([attempt, outside], [undefined, true], "without an attempt no waveform tab opens by itself");
  assert.equal(runSignal(circuit, latestRun.current).outside, true);

  // The reading of the next run can arrive before the end of the tracked one was polled.
  const next = status(3, "completed", { endedAt: 3900 });
  observe(next);
  assert.deepEqual(shown, ["2 running"]);
  latestRun.current = observeRun(latestRun.current, status(2, "canceled"), 51_000);
  assert.equal(latestRun.current.outside, true, "the mark stays with the run");
  observe(next);
  assert.equal(shown.at(-1), "3 completed", "a run that started and ended between two readings");
  assert.equal(runDisplay(latestRun.current, 60_000).finish, "완료 · 0.9초");

  // Its own runs, the removal of the last one and an older reading announce nothing.
  latestRun.current = observeRun(null, status(4, "running", { attempt: { id: "a", at: 4000 } }), 4100);
  observe(status(4, "running"));
  latestRun.current = observeRun(latestRun.current, status(4, "completed"), 4900);
  for (const run of [status(4, "completed", { own: true }), status(3, "completed"), null, status(1, "completed")]) observe(run);
  assert.equal(shown.at(-1), "3 completed");
  assert.deepEqual(latestRun.current.attempt, { id: "a", at: 4000 });
  observe(status(5, "failed", { endedAt: 5200, error: { code: "x" } }));
  assert.equal(shown.at(-1), "5 failed");

  // A run of another circuit still going stays in the button; a reopened circuit finds its own again.
  latestRun.current = observeRun(null, status(6, "running"), 6100);
  runFile.current = `${directory}/other.litzsim`;
  const reopened = screen.watch(circuit);
  reopened(status(6, "running", { own: true }));
  assert.equal(shown.at(-1), "5 failed");
  latestRun.current = null;
  reopened(status(6, "running", { own: true }));
  assert.equal(shown.at(-1), "6 running");
  latestRun.current = null;
  screen.watch(circuit)(null);
  assert.equal(latestRun.current, null);
});

test("a reading older than the run a screen tracks or finished is dropped", async () => {
  // The reading that found run 1 is delivered after run 2 was started here and ended.
  for (const before of [null, undefined]) {
    const screen = circuitScreen();
    const observe = screen.watch(circuit);
    if (before === null) observe(null);
    screen.runFile.current = circuit;
    screen.latestRun.current = observeRun(null, { runId: "2", state: "running", attempt: { id: "a", at: 2000 } }, 2100, 2000);
    observe(status(1, "completed", { endedAt: 1500 }));
    screen.latestRun.current = observeRun(screen.latestRun.current, status(2, "completed"), 2300);
    observe(status(1, "completed", { endedAt: 1500 }));
    await settle();
    observe(status(2, "completed", { own: true }));
    await settle();
    assert.deepEqual([screen.shown, screen.latestRun.current.runId], [[], "2"]);
    observe(status(3, "running"));
    assert.deepEqual(screen.shown, ["3 running"], "a later run is still followed");
  }
});

test("a run that ended while its circuit was closed is shown once, and a result already shown stays old", async () => {
  const screen = circuitScreen({ runId: "1" });
  const ended = status(2, "completed", { endedAt: 2500 });
  const first = screen.watch(circuit);
  first(ended);
  first(ended);
  await settle();
  first(ended);
  assert.deepEqual([screen.shown, screen.reads], [["2 completed"], 1]);
  assert.equal(runDisplay(screen.latestRun.current, 60_000).finish, "완료 · 0.5초");
  assert.equal(runSignal(circuit, screen.latestRun.current).type, "result", "so the Host remembers it as shown");

  const reopen = async (run, stored) => {
    const again = circuitScreen(stored);
    again.watch(circuit)(run);
    await settle();
    return again.shown;
  };
  assert.deepEqual(await reopen(ended, { runId: "2" }), []);
  assert.deepEqual(await reopen({ ...ended, own: true }, null), [], "a run of a screen looks as before");
  assert.deepEqual(await reopen(status(3, "failed"), { runId: "2" }), [], "nothing remembers a failure as shown");

  // A run started here while the stored result was read goes first.
  const late = circuitScreen();
  late.watch(circuit)(ended);
  late.runFile.current = circuit;
  late.latestRun.current = observeRun(null, status(3, "running", { attempt: { id: "a", at: 3000 } }), 3100);
  await settle();
  assert.deepEqual(late.shown, []);
  // Busy as the stored result arrives, for example with a save: the next reading asks again.
  const other = observeRun(null, status(9, "running"), 9100);
  for (const [name, begin, end] of [
    ["a command", s => { s.busy = true; }, s => { s.busy = false; }],
    ["a run of another circuit", s => { s.latestRun.current = other; s.runFile.current = `${directory}/other.litzsim`; }, s => { s.latestRun.current = null; }],
  ]) {
    const saving = circuitScreen({ runId: "1" });
    const next = saving.watch(circuit);
    next(ended);
    begin(saving);
    await settle();
    next(ended);
    await settle();
    assert.deepEqual(saving.shown, [], name);
    end(saving);
    next(ended);
    await settle();
    next(ended);
    await settle();
    assert.deepEqual(saving.shown, ["2 completed"], name);
  }
  // A failed read is asked again with the next reading.
  const retried = circuitScreen();
  const watch = retried.watch(circuit);
  Object.defineProperty(retried, "stored", { configurable: true, get() { throw new Error("offline"); } });
  watch(ended);
  await settle();
  assert.deepEqual(retried.shown, []);
  Object.defineProperty(retried, "stored", { value: null });
  watch(ended);
  await settle();
  assert.deepEqual(retried.shown, ["2 completed"]);
});
