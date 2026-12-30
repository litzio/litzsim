import { randomUUID } from "node:crypto";
import { lstat, readdir, stat } from "node:fs/promises";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { folderLabels, keyOf, missing } from "./recent-circuits.mjs";
import { CORE_STOPPED } from "./rules.js";

const RUN_FOLDER = /^\d{8}-\d{6}(-\d+)?$/;
const SKIPPED = new Set([".git", "node_modules", "$recycle.bin", "system volume information"]);
// A search that no screen asks about any more, such as after its tab closed, ends itself.
const SEARCH_IDLE_MS = 15_000;
const SEARCH_REPLY_MS = 400;
const READERS = 4;
const coreStopped = error => ({ ok: false, error: { code: CORE_STOPPED, message: error.message } });

/** Whether a folder that does not answer is really gone, not on a drive that is away. */
async function isGone(directory) {
  for (let at = directory; ;) {
    const error = await stat(at).then(() => null, error => error);
    if (!error) return at !== directory;
    if (!missing(error)) return false;
    // A link that leads nowhere may point to a drive that is away.
    if (await lstat(at).then(() => true, () => false)) return false;
    const parent = path.dirname(at);
    if (parent === at) return false;
    at = parent;
  }
}

/** Whether `runs` holds folders of runs by circuit. A stopped search finds nothing more. */
async function holdsRuns(runs, state) {
  for (const entry of await readdir(runs, { withFileTypes: true })) {
    if (state.stopped) return false;
    if (!entry.isDirectory()) continue;
    const names = await readdir(path.join(runs, entry.name)).catch(() => []);
    if (names.some(name => RUN_FOLDER.test(name))) return !state.stopped;
  }
  return false;
}

/** Folders at or below `directory` with runs. `state` reports progress and can stop the search. */
async function findRunFolders(directory, state) {
  // Choosing `runs` itself means the folder it is in.
  const isRuns = name => keyOf(name) === keyOf("runs");
  const start = isRuns(path.basename(directory)) ? path.dirname(directory) : directory;
  const waiting = [start];
  const pending = new Set();
  async function visit(folder) {
    let entries;
    try {
      entries = await readdir(folder, { withFileTypes: true });
    } catch (error) {
      if (folder === start) throw error;
      state.unread += 1;
      return;
    }
    state.visited += 1;
    for (const entry of entries) {
      if (state.stopped) return;
      const child = path.join(folder, entry.name);
      if (isRuns(entry.name) && (entry.isDirectory() || entry.isSymbolicLink())
        && await holdsRuns(child, state).catch(() => false)) state.found.push(folder);
      // A link can lead back up or out of the chosen folder.
      else if (entry.isDirectory() && !SKIPPED.has(entry.name.toLowerCase())) waiting.push(child);
    }
  }
  while (!state.stopped && (waiting.length || pending.size)) {
    while (waiting.length && pending.size < READERS) {
      const task = visit(waiting.pop()).finally(() => pending.delete(task));
      pending.add(task);
    }
    await Promise.race(pending);
  }
  await Promise.all(pending);
}

/** The space runs take in every folder the plugin knows, and clearing them. The core decides what may go. */
export function runStorage(states, recent, invoke) {
  // Folders in which a run started while a list was being read stay in the store.
  let started = 0;
  const startedAt = new Map();
  let search = null;

  function remember(file) {
    const directory = path.dirname(file);
    const key = keyOf(directory);
    startedAt.set(key, ++started);
    // The run goes on if the storage refuses this. Its folder can be searched for later.
    void states.changeFolders(folders => [directory, ...folders.filter(folder => keyOf(folder) !== key)]).catch(() => {});
  }

  async function list() {
    const since = started;
    const directories = new Map();
    for (const folder of [...await states.readFolders(), ...await recent.folders()]) {
      if (path.isAbsolute(folder) && !directories.has(keyOf(folder))) directories.set(keyOf(folder), folder);
    }
    // Two folders can link their `runs` to the same place. Those runs count once.
    const rows = new Map();
    const problems = [];
    const empty = new Set();
    for (const [key, directory] of directories) {
      const reply = await invoke("runStorage", { directory }).catch(coreStopped);
      if (!reply.ok) {
        if (await isGone(directory)) empty.add(key);
        else problems.push({ directory, error: reply.error });
        continue;
      }
      if (!reply.circuits.length && !reply.problems.length) empty.add(key);
      problems.push(...reply.problems.map(problem => ({ ...problem, directory })));
      for (const circuit of reply.circuits) {
        const id = `${circuit.folderId}\0${keyOf(circuit.circuit)}`;
        const known = rows.get(id);
        const order = ["present", "unknown", "missing"];
        const better = !known || order.indexOf(circuit.fileState) < order.indexOf(known.fileState);
        rows.set(id, { ...better ? circuit : known, key: id, directories: [...known?.directories ?? [], directory] });
      }
    }
    const circuits = [...rows.values()].sort((a, b) => b.sizeBytes - a.sizeBytes);
    const places = circuits.flatMap(row => row.directories.map(directory => ({ row, file: row.file, directory })));
    const labels = folderLabels(places);
    for (const row of circuits) row.folder = labels.filter((_, i) => places[i].row === row).join(", ");
    // Keep the folders of recent circuits too: a circuit file that is deleted leaves that list.
    await states.changeFolders(folders => {
      const known = new Set(folders.map(keyOf));
      return [...folders, ...[...directories].filter(([key]) => !known.has(key)).map(([, folder]) => folder)]
        .filter(folder => !empty.has(keyOf(folder)) || startedAt.get(keyOf(folder)) > since);
    }).catch(() => {});
    return { ok: true, circuits, problems };
  }

  /** Clears one circuit after the other. One that fails does not hold up the rest. */
  async function clear({ circuits, keepLast }) {
    const results = [];
    for (const { file, confirmed } of circuits) {
      const reply = await invoke("clearRuns", { file, confirmed, keepLast }).catch(coreStopped);
      recent.runsChanged(path.dirname(file));
      results.push(reply.ok ? { file, removed: reply.removed, sizeBytes: reply.sizeBytes, left: reply.left }
        : { file, removed: [], sizeBytes: 0, left: [], error: reply.error });
    }
    return { ok: true, results };
  }

  async function finish(state) {
    try {
      await findRunFolders(state.directory, state);
      if (state.found.length) {
        let candidates = [];
        const kept = await states.changeFolders(folders => {
          const known = new Set(folders.map(keyOf));
          candidates = state.found.filter(folder => !known.has(keyOf(folder)));
          return [...folders, ...candidates];
        });
        const stored = new Set(kept.map(keyOf));
        state.added = candidates.filter(folder => stored.has(keyOf(folder))).length;
        state.skipped = state.found.filter(folder => !stored.has(keyOf(folder))).length;
      }
    } catch (error) {
      state.error = { code: error.code ?? "ioError", message: error.message };
    } finally {
      clearTimeout(state.idle);
      state.done = true;
    }
  }

  function watch(state) {
    clearTimeout(state.idle);
    if (!state.done) state.idle = setTimeout(() => { state.stopped = true; }, SEARCH_IDLE_MS).unref();
  }

  return {
    remember, list, clear,
    async search(directory) {
      if (typeof directory !== "string" || !path.isAbsolute(directory)) {
        return { ok: false, error: { code: "invalidRequest", message: "폴더의 절대 경로가 필요합니다." } };
      }
      if (search) search.stopped = true;
      search = { id: randomUUID(), directory: path.resolve(directory), visited: 0, unread: 0, found: [], added: 0, skipped: 0, done: false };
      watch(search);
      search.finished = finish(search);
      return { ok: true, id: search.id };
    },
    async readSearch(id) {
      if (search?.id !== id) return { ok: false, error: { code: "unknownSearch", message: "폴더 찾기가 끝났습니다. 다시 찾으세요." } };
      watch(search);
      // The screen asks again at once, so this paces its progress.
      await Promise.race([search.finished, delay(SEARCH_REPLY_MS)]);
      const { done, stopped = false, visited, unread, found, added, skipped, error } = search;
      if (error) return { ok: false, error };
      return { ok: true, done, stopped, visited, unread, found: found.length, added, skipped };
    },
    async stopSearch(id) {
      if (search?.id === id) search.stopped = true;
      return { ok: true };
    },
    dispose() {
      if (search) {
        search.stopped = true;
        clearTimeout(search.idle);
      }
    },
  };
}
