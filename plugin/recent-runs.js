import { failureText, fileKey, fileName, postSignal, readSignal, sameFile } from "./rules.js";
import { activeRun } from "./run-progress.js";

const circuitKey = entry => fileKey(fileName(entry.file));
const emptyRuns = [];

function groupFolders(entries) {
  const folders = new Map();
  for (const entry of entries) {
    if (!folders.has(entry.directoryKey)) {
      folders.set(entry.directoryKey, { directory: entry.directory, stamp: entry.runsStamp, entries: [] });
    }
    folders.get(entry.directoryKey).entries.push(entry);
  }
  return folders;
}

async function readFolder(call, { directory, stamp }) {
  const byCircuit = new Map();
  try {
    const { runs } = await call("runs", { directory });
    for (const run of runs) {
      const key = fileKey(run.circuit);
      if (!byCircuit.has(key)) byCircuit.set(key, []);
      byCircuit.get(key).push(run);
    }
    return { stamp, byCircuit };
  } catch {
    return { stamp, byCircuit, unavailable: true };
  }
}

async function refreshFolder(call, folder, cached, visible) {
  if (!cached || cached.unavailable || cached.stamp !== folder.stamp) return readFolder(call, folder);
  const active = folder.entries.map(entry => {
    const key = circuitKey(entry);
    return [key, cached.byCircuit.get(key), entry.file];
  }).filter(([, runs]) => activeRun(runs?.[0]));
  if (!active.length) return cached;

  const updated = await Promise.all(active.map(async ([key, [run, ...older], file]) => {
    try {
      const status = await call("status", { file, runId: run.runId });
      // Once recording starts or the run ends, the core list supplies the new channel metadata.
      if (!activeRun(status) || (!run.channels?.length && status.writtenTime != null)) return null;
      return [key, [{ ...run, ...status }, ...older]];
    } catch {
      return null;
    }
  }));
  if (updated.some(result => result === null)) return visible() ? readFolder(call, folder) : cached;
  const byCircuit = new Map(cached.byCircuit);
  for (const [key, runs] of updated) byCircuit.set(key, runs);
  return { ...cached, byCircuit };
}

function withRuns(entries, folders) {
  return entries.map(entry => {
    const folder = folders.get(entry.directoryKey);
    return {
      ...entry, runs: folder?.byCircuit.get(circuitKey(entry)) ?? emptyRuns,
      runsLoading: !folder, runsUnavailable: Boolean(folder?.unavailable),
    };
  });
}

/**
 * Repeats `refresh` every `interval` ms after it ends, only while the tab of `root` is
 * shown, and at once when the tab is shown again or its window gets the focus. A reply for
 * an earlier showing is dropped by the `visible` passed to `refresh`.
 */
function pollWhileShown(root, refresh, interval, onVisibility = () => {}) {
  const document = root.ownerDocument;
  const window = document.defaultView;
  let live = true;
  let busy = false;
  let generation = 0;
  let visibleBefore = false;
  let yields = false;
  let timer;
  const isShown = () => live && !document.hidden && !root.closest("[hidden]");

  // A tab that heard another do the work waits longer than that one, or both would go on
  // together, and by a varying time, so that two that heard each other part.
  function schedule() {
    window.clearTimeout(timer);
    timer = window.setTimeout(check, yields ? interval * (1.5 + Math.random() / 2) : interval);
    yields = false;
  }

  async function check() {
    const started = generation;
    const visible = () => started === generation && isShown();
    if (busy || !visible()) return;
    window.clearTimeout(timer);
    busy = true;
    try {
      await refresh(visible);
    } finally {
      if (started === generation) busy = false;
      if (visible()) schedule();
    }
  }

  function checkVisibility() {
    const shown = isShown();
    if (shown !== visibleBefore) {
      generation++;
      busy = false;
      onVisibility(shown);
    }
    if (!shown) window.clearTimeout(timer);
    else if (!visibleBefore) void check();
    visibleBefore = shown;
  }
  const observer = new window.MutationObserver(checkVisibility);
  // Host tabpanels apply the standard hidden attribute and retain their contents.
  for (let node = root; node; node = node.parentElement) {
    observer.observe(node, { attributes: true, attributeFilter: ["hidden"] });
  }
  document.addEventListener("visibilitychange", checkVisibility);
  window.addEventListener("focus", check);
  checkVisibility();
  return {
    check, isShown,
    /** Another tab just did the work. */
    yield() {
      yields = true;
      if (!busy) schedule();
    },
    stop() {
      live = false;
      if (visibleBefore) onVisibility(false);
      window.clearTimeout(timer);
      observer.disconnect();
      document.removeEventListener("visibilitychange", checkVisibility);
      window.removeEventListener("focus", check);
    },
  };
}

export function monitorRecentRuns(root, call, publish, reportError, onVisibility) {
  const window = root.ownerDocument.defaultView;
  const cached = new Map();
  return pollWhileShown(root, async visible => {
    try {
      const { entries } = await call("listRecentCircuits");
      if (!visible()) return;
      publish(withRuns(entries, cached));
      reportError("");
      // Commit the path/metadata rows before putting folder queries on the core queue.
      await new Promise(resolve => window.setTimeout(resolve, 0));
      if (!visible()) return;
      const folders = groupFolders(entries);
      for (const key of cached.keys()) if (!folders.has(key)) cached.delete(key);
      for (const [key, folder] of folders) {
        const previous = cached.get(key);
        const updated = await refreshFolder(call, folder, previous, visible);
        if (!visible()) return;
        if (updated === previous) continue;
        cached.set(key, updated);
        publish(withRuns(entries, cached));
      }
    } catch (failure) {
      if (visible()) reportError(failureText(failure));
    }
  }, 1500, onVisibility).stop;
}

export const LATEST_RUN_MS = 2000;

/**
 * Tells `update` the last run of a circuit file, over and over, so that a screen notices a
 * run it did not start. The circuit and waveform tabs of one circuit share the reading: the
 * one that read tells the other over the channel, which then waits, or reads the run itself
 * if it does not know that state yet. A failed read says nothing about the runs. The next
 * one asks again.
 */
export function watchLatestRun(root, { call, channel }, file, update) {
  let last;
  let reading = null;
  const state = run => `${run?.runId} ${run?.state}`;
  const poll = pollWhileShown(root, async visible => {
    // Hiding the tab does not end a slow reading. Do not add one each time the tab is shown.
    if (reading) {
      await reading.catch(() => {});
      if (!visible()) return;
    }
    let reply;
    try {
      reading = call("latestRun", { file });
      reply = await reading;
    } catch {
      return;
    } finally {
      reading = null;
    }
    // A run being admitted by a screen is not known as its own yet.
    if (!visible() || reply.starting) return;
    last = reply.run;
    postSignal(channel, { type: "latestRun", file, ...(last && { runId: last.runId, state: last.state }) });
    update(last);
  }, LATEST_RUN_MS);
  let unsubscribe;
  try {
    unsubscribe = channel?.subscribe?.(message => {
      const signal = readSignal(message);
      if (signal?.type !== "latestRun" || !sameFile(signal.file, file) || !poll.isShown()) return;
      if (last === undefined || state(signal) !== state(last)) return void poll.check();
      poll.yield();
      update(last);
    });
  } catch { /* without the channel each tab reads on its own */ }
  return () => {
    poll.stop();
    try { unsubscribe?.(); } catch { /* the Host already dropped the subscription */ }
  };
}
