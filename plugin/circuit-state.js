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
// per-circuit key is moved into the value when its circuit is used and is then deleted.
export const STATE_KEY = "recentCircuitPaths";
/** Circuits remembered; the least recently changed one goes first. */
export const MAX_CIRCUITS = 32;
/** Below the 64 KiB value limit, with room for the recent paths. */
export const MAX_STATE_BYTES = 60 * 1024;

const bytes = value => new TextEncoder().encode(JSON.stringify(value)).length;
const matches = (entry, file) => (file ? sameFile(entry.file, file) : entry.file === null);
const memoryKey = file => (file ? fileKey(file) : "");

/** The stored value with each circuit once, newest first. Older installs stored only the path list. */
export function circuitStateValue(stored) {
  if (Array.isArray(stored)) return { paths: stored, circuits: [] };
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
  return { paths: Array.isArray(value.paths) ? value.paths : [], circuits };
}

/** Drop the oldest circuits until the value fits its limits. */
function fit(state) {
  const circuits = state.circuits.slice(0, MAX_CIRCUITS);
  const value = { paths: state.paths, circuits };
  while (circuits.length && bytes(value) > MAX_STATE_BYTES) circuits.pop();
  return value;
}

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

  // The view and result in the keys of earlier versions, and the keys to delete once moved.
  async function legacy(file) {
    if (!storage) return { view: null, result: null, keys: [], fixed: null };
    const fixed = await storage.get(WAVE_VIEW_KEY);
    const plain = fixed && typeof fixed === "object" && !Array.isArray(fixed) ? fixed : null;
    if (!file) return { view: plain, result: null, keys: [], fixed: null };
    const [viewKey, resultKey] = [circuitStorageKey(WAVE_VIEW_KEY, file), circuitStorageKey(RESULT_KEY, file)];
    const [scoped, stored] = await Promise.all([storage.get(viewKey), storage.get(resultKey)]);
    const own = sameFile(scoped?.file, file) && scoped.view != null ? scoped.view : null;
    const adopted = !own && plain?.sourceKey === waveViewSourceKey({ file }) ? plain : null;
    const pointer = resultPointer(stored);
    const result = pointer && sameFile(pointer.file, file) ? pointer : null;
    return {
      view: own ?? adopted, result,
      keys: [own && viewKey, result && resultKey].filter(Boolean), fixed: adopted,
    };
  }

  async function write(state, stale = []) {
    if (!storage) return null;
    const value = fit(state);
    const remove = async () => {
      for (const key of stale.splice(0)) await storage.delete?.(key).catch(() => {});
    };
    try {
      await storage.set(STATE_KEY, value);
    } catch (error) {
      // A full storage refuses a key it does not hold yet. The old keys moved into the value make room.
      if (!stale.length || state.stored) throw error;
      await remove();
      await storage.set(STATE_KEY, value);
    }
    await remove();
    return value;
  }

  // A circuit without an entry may still have keys of earlier versions. Its entry takes
  // their content, first or (for older circuits) last, and the keys go once it is written.
  async function adopt(state, file, last = false) {
    if (state.circuits.some(entry => matches(entry, file))) return [];
    const old = await legacy(file);
    if (!old.view && !old.result) return [];
    const entry = { file: file ?? null, ...(old.view && { view: waveViewSettings(old.view) }), ...(old.result && { result: old.result }) };
    state.circuits = last ? [...state.circuits, entry] : [entry, ...state.circuits];
    return old.keys;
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
        const stale = await adopt(state, file);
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
        const value = await write(state, stale);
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
        const value = await write(state, stale);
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
        const stale = [...old?.keys ?? [], ...await adopt(state, to)];
        upsert(state, to, entry => ({ ...entry, view }));
        views.delete(memoryKey(from));
        remember(views, memoryKey(to), { file: to, view });
        await write(state, stale);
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
  };
}
