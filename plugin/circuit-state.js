import {
  RESULT_KEY, WAVE_VIEW_KEY, circuitStorageKey, fileKey, resultPointer, sameFile, waveViewSettings, waveViewSourceKey,
} from "./rules.js";

// The plugin storage holds at most 128 keys, 64 KiB a value and 1 MiB in all. It offers get,
// set and delete but cannot list its keys. Up to 0.13.2 every circuit shown got its own
// `waveformView:<hash>` and `lastResult:<hash>` key, and none was removed: after about 60
// circuits the storage refused every new circuit's key.
//
// Each circuit's waveform view and last result now share one bounded value under the key
// that already holds the recent circuit paths. Every install that showed a circuit has that
// key, so a full storage still lets it be overwritten. Only the plugin host writes it, one
// change at a time, so screens in several windows keep each other's entries. An old
// per-circuit key is moved into the value when its circuit is used. It is deleted only once
// the value written holds what it held: a circuit left out for room keeps its old keys.
export const STATE_KEY = "recentCircuitPaths";
/** Circuits remembered; the least recently changed one goes first. */
export const MAX_CIRCUITS = 32;
/** Below the 64 KiB value limit, with room for the recent paths. */
export const MAX_STATE_BYTES = 60 * 1024;
/** Folders with runs, latest first. They leave most of the value to the circuits. */
export const MAX_FOLDERS = 200;
export const MAX_FOLDER_BYTES = 20 * 1024;

const bytes = value => new TextEncoder().encode(JSON.stringify(value)).length;
const matches = (entry, file) => (file ? sameFile(entry.file, file) : entry.file === null);
const memoryKey = file => (file ? fileKey(file) : "");

/** The stored value with each circuit once, newest first. Older installs stored only the path list. */
export function circuitStateValue(stored) {
  if (Array.isArray(stored)) return { paths: stored, circuits: [], folders: [] };
  const value = stored && typeof stored === "object" ? stored : {};
  const seen = new Set();
  const circuits = (Array.isArray(value.circuits) ? value.circuits : []).flatMap(entry => {
    const file = typeof entry?.file === "string" && entry.file ? entry.file : null;
    const key = memoryKey(file);
    const view = entry?.view && typeof entry.view === "object" ? entry.view : null;
    const result = file ? resultPointer(entry.result) : null;
    if (seen.has(key) || (!view && !result)) return [];
    seen.add(key);
    return [{ file, ...(view && { view }), ...(result && { result }) }];
  });
  const folders = (Array.isArray(value.folders) ? value.folders : []).filter(folder => typeof folder === "string" && folder);
  return { paths: Array.isArray(value.paths) ? value.paths : [], circuits, folders };
}

/**
 * Drop the oldest circuits until the value fits its limits. The latest folders take only the
 * room left after that, so remembering a folder never costs a circuit its view or result.
 */
function fit(state) {
  const circuits = state.circuits.slice(0, MAX_CIRCUITS);
  const value = { paths: state.paths, circuits };
  while (circuits.length && bytes(value) > MAX_STATE_BYTES) circuits.pop();
  const folders = state.folders.slice(0, MAX_FOLDERS);
  while (folders.length && (bytes(folders) > MAX_FOLDER_BYTES || bytes({ ...value, folders }) > MAX_STATE_BYTES)) folders.pop();
  return folders.length ? { ...value, folders } : value;
}

/** Whether the value holds the circuit's view or result. */
const holds = (value, file, kind) => value.circuits.some(entry => matches(entry, file) && entry[kind]);

/** Put the circuit's changed entry first. An entry left with nothing to remember goes away. */
function upsert(state, file, change) {
  const index = state.circuits.findIndex(entry => matches(entry, file));
  const entry = change(index < 0 ? { file: file ?? null } : state.circuits[index]);
  const rest = state.circuits.filter((_, i) => i !== index);
  state.circuits = entry.view || entry.result ? [entry, ...rest] : rest;
}

/**
 * Per-circuit screen state in the plugin host. The latest view a screen sent stays in memory
 * even when the storage refuses it, so a screen mounted in another window still gets it.
 */
export function circuitStates(storage) {
  let queue = Promise.resolve();
  const views = new Map();
  const results = new Map();
  const pending = new Map();
  function serial(task) {
    const run = queue.then(task);
    queue = run.catch(() => {});
    return run;
  }
  function remember(map, key, value) {
    map.delete(key);
    map.set(key, value);
    if (map.size > MAX_CIRCUITS * 2) map.delete(map.keys().next().value);
  }

  async function load() {
    const stored = storage ? await storage.get(STATE_KEY) : undefined;
    return { ...circuitStateValue(stored), stored: stored !== undefined };
  }

  // The view and result in the keys of earlier versions, and each key with what it held: it
  // goes once the value written holds the circuit's view or result in its place.
  async function legacy(file) {
    if (!storage) return { view: null, result: null, stale: [], fixed: null };
    const fixed = await storage.get(WAVE_VIEW_KEY);
    const plain = fixed && typeof fixed === "object" && !Array.isArray(fixed) ? fixed : null;
    if (!file) return { view: plain, result: null, stale: [], fixed: null };
    const [viewKey, resultKey] = [circuitStorageKey(WAVE_VIEW_KEY, file), circuitStorageKey(RESULT_KEY, file)];
    const [scoped, stored] = await Promise.all([storage.get(viewKey), storage.get(resultKey)]);
    const own = sameFile(scoped?.file, file) && scoped.view != null ? scoped.view : null;
    const adopted = !own && plain?.sourceKey === waveViewSourceKey({ file }) ? plain : null;
    const pointer = resultPointer(stored);
    const result = pointer && sameFile(pointer.file, file) ? pointer : null;
    return {
      view: own ?? adopted, result, fixed: adopted,
      stale: [
        own && { key: viewKey, raw: scoped, file, kind: "view", keep: waveViewSettings(own) },
        result && { key: resultKey, raw: stored, file, kind: "result", keep: result },
      ].filter(Boolean),
    };
  }

  async function remove(stale) {
    const removed = [];
    for (const old of stale) {
      if (await storage.delete?.(old.key).then(() => true, () => false)) removed.push(old);
    }
    return removed;
  }

  // Old keys deleted to make room come back when the value still cannot be written. If one
  // cannot, what it held stays in memory for the rest of this Host session.
  async function putBack(removed) {
    for (const old of removed) {
      if (await storage.set(old.key, old.raw).then(() => true, () => false)) continue;
      const key = memoryKey(old.file);
      if (old.kind === "view" && !views.has(key)) remember(views, key, { file: old.file, view: old.keep });
      if (old.kind === "result" && !results.has(key)) remember(results, key, old.keep);
    }
  }

  // `changed` names the circuit a screen changed: when its entry alone is past the limit,
  // nothing is written, and only that save fails.
  async function write(state, stale = [], changed) {
    if (!storage) return null;
    const value = fit(state);
    if (changed && !value.circuits.some(entry => matches(entry, changed.file))) {
      throw new Error("The circuit's waveform settings are larger than the plugin storage allows.");
    }
    const moved = stale.filter(old => holds(value, old.file, old.kind));
    try {
      await storage.set(STATE_KEY, value);
    } catch (error) {
      // A full storage refuses a key it does not hold yet. The old keys moved into the value make room.
      if (!moved.length || state.stored) throw error;
      const removed = await remove(moved);
      try {
        await storage.set(STATE_KEY, value);
      } catch (again) {
        await putBack(removed);
        throw again;
      }
      return value;
    }
    await remove(moved);
    return value;
  }

  // A circuit without an entry may still have keys of earlier versions. Its entry takes their
  // content. A screen's change puts it first; reading only moves it in last, where it never
  // pushes out another circuit and is itself left out when there is no room.
  async function adopt(state, file, last = false) {
    if (state.circuits.some(entry => matches(entry, file))) return [];
    const old = await legacy(file);
    if (!old.view && !old.result) return [];
    const entry = { file: file ?? null, ...(old.view && { view: waveViewSettings(old.view) }), ...(old.result && { result: old.result }) };
    state.circuits = last ? [...state.circuits, entry] : [entry, ...state.circuits];
    return old.stale;
  }

  // One write covers every change to the same circuit queued before it starts.
  function coalesce(key, change) {
    if (pending.has(key)) return pending.get(key);
    const task = serial(async () => {
      pending.delete(key);
      return change();
    });
    pending.set(key, task);
    return task;
  }

  return {
    /** The circuit's remembered view (with its chosen run), or null. Throws when the storage cannot be read. */
    readView(file) {
      const kept = views.get(memoryKey(file));
      if (kept) return Promise.resolve(kept.view);
      return serial(async () => {
        const state = await load();
        const stale = await adopt(state, file, true);
        const view = state.circuits.find(entry => matches(entry, file))?.view;
        if (stale.length) await write(state, stale).catch(() => {});
        return view ? waveViewSettings(view) : null;
      });
    },
    /** Remember the view now and store it; answers whether the storage kept it. */
    saveView(file, view) {
      const key = "view:" + memoryKey(file);
      remember(views, memoryKey(file), { file, view: waveViewSettings(view) });
      return coalesce(key, async () => {
        const latest = views.get(memoryKey(file))?.view;
        if (!latest) return false;
        const state = await load();
        const stale = await adopt(state, file);
        upsert(state, file, entry => ({ ...entry, view: latest }));
        const value = await write(state, stale, { file });
        return Boolean(value?.circuits.some(entry => matches(entry, file) && entry.view));
      }).catch(() => false);
    },
    /** The circuit's last published result, or null. */
    readResult(file) {
      const kept = results.get(memoryKey(file));
      if (kept) return Promise.resolve(kept);
      return serial(async () => {
        const state = await load();
        const found = state.circuits.find(entry => matches(entry, file))?.result;
        return found ?? (await legacy(file)).result;
      });
    },
    saveResult(pointer) {
      const result = resultPointer(pointer);
      if (!result) return Promise.resolve(false);
      remember(results, memoryKey(result.file), result);
      return coalesce("result:" + memoryKey(result.file), async () => {
        const latest = results.get(memoryKey(result.file));
        const state = await load();
        const stale = await adopt(state, result.file);
        upsert(state, result.file, entry => ({ ...entry, result: latest }));
        const value = await write(state, stale, { file: result.file });
        return Boolean(value?.circuits.some(entry => matches(entry, result.file) && entry.result));
      }).catch(() => false);
    },
    /** A renamed or moved circuit file takes its view along; the old path keeps none. */
    move(from, to) {
      if (sameFile(from, to)) return Promise.resolve();
      return serial(async () => {
        const state = await load();
        const kept = views.get(memoryKey(from))?.view;
        const index = state.circuits.findIndex(entry => matches(entry, from));
        const old = kept || state.circuits[index]?.view ? null : await legacy(from);
        const source = kept ?? state.circuits[index]?.view ?? old?.view;
        if (!source) return;
        const [oldSource, newSource] = [waveViewSourceKey({ file: from }), waveViewSourceKey({ file: to })];
        // Runs stay with the old path, so the chosen one does not follow.
        const view = waveViewSettings({ ...source, sourceKey: source.sourceKey === oldSource ? newSource : source.sourceKey, run: null });
        upsert(state, from, ({ view: _, ...entry }) => entry);
        // The old path's view key goes once the new path holds the view.
        const moved = (old?.stale ?? []).map(key => (key.kind === "view" ? { ...key, file: to, keep: view } : key));
        const stale = [...moved, ...await adopt(state, to)];
        upsert(state, to, entry => ({ ...entry, view }));
        views.delete(memoryKey(from));
        remember(views, memoryKey(to), { file: to, view });
        await write(state, stale, { file: to });
        // Keep the fileless view of earlier versions, without its association with the old path.
        if (old?.fixed) await storage.set(WAVE_VIEW_KEY, { ...old.fixed, sourceKey: newSource });
      });
    },
    /** Move the old keys of these circuits (the recent paths) into the state. */
    adoptAll(files) {
      return serial(async () => {
        const state = await load();
        const stale = [];
        for (const file of files) stale.push(...await adopt(state, file, true));
        if (stale.length) await write(state, stale);
      });
    },
    readPaths: () => serial(async () => (await load()).paths),
    writePaths(paths) {
      return serial(async () => {
        const state = await load();
        if (state.paths.length === paths.length && state.paths.every((file, i) => file === paths[i])) return;
        state.paths = paths;
        await write(state);
      });
    },
    readFolders: () => serial(async () => (await load()).folders),
    /** Change the folders with runs. Answers the ones kept. */
    changeFolders(change) {
      return serial(async () => {
        if (!storage) return [];
        const state = await load();
        const before = state.folders;
        state.folders = change(before);
        const { folders = [] } = fit(state);
        if (folders.length !== before.length || folders.some((folder, i) => folder !== before[i])) await write(state);
        return folders;
      });
    },
  };
}
