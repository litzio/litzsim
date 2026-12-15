import { failureText, fileKey, fileName } from "./rules.js";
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
      if (typeof run.circuit !== "string" || !run.circuit) continue;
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
    return [key, cached.byCircuit.get(key)];
  }).filter(([, runs]) => activeRun(runs?.[0]));
  if (!active.length) return cached;

  const updated = await Promise.all(active.map(async ([key, [run, ...older]]) => {
    try {
      const status = await call("status", { directory: folder.directory, runId: run.runId });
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

export function monitorRecentRuns(root, call, publish, reportError, onVisibility = () => {}) {
  const document = root.ownerDocument;
  const window = document.defaultView;
  let live = true;
  let busy = false;
  let generation = 0;
  let visibleBefore = false;
  let timer;
  const cached = new Map();
  const isShown = () => live && !document.hidden && !root.closest("[hidden]");

  async function refresh() {
    const started = generation;
    const visible = () => started === generation && isShown();
    if (busy || !visible()) return;
    window.clearTimeout(timer);
    busy = true;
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
    } finally {
      if (started === generation) busy = false;
      if (visible()) timer = window.setTimeout(refresh, 1500);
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
    else if (!visibleBefore) void refresh();
    visibleBefore = shown;
  }
  const observer = new window.MutationObserver(checkVisibility);
  // Host tabpanels apply the standard hidden attribute and retain their contents.
  for (let node = root; node; node = node.parentElement) {
    observer.observe(node, { attributes: true, attributeFilter: ["hidden"] });
  }
  document.addEventListener("visibilitychange", checkVisibility);
  window.addEventListener("focus", refresh);
  checkVisibility();
  return () => {
    live = false;
    if (visibleBefore) onVisibility(false);
    window.clearTimeout(timer);
    observer.disconnect();
    document.removeEventListener("visibilitychange", checkVisibility);
    window.removeEventListener("focus", refresh);
  };
}
