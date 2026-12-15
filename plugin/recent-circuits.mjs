import { stat } from "node:fs/promises";
import path from "node:path";
import { fileKey } from "./rules.js";

const KEY = "recentCircuitPaths";
const LIMIT = 20;

const validPath = file => typeof file === "string" && path.isAbsolute(file) && /\.litzsim$/i.test(file);
const keyOf = file => process.platform === "win32" ? fileKey(path.normalize(file)) : path.normalize(file);
const missing = error => error.code === "ENOENT" || error.code === "ENOTDIR";

async function fileInfo(file) {
  try {
    const info = await stat(file);
    return info.isFile() ? { modified: info.mtimeMs } : null;
  } catch (error) {
    // A temporarily unavailable drive or a permission error must not erase the path.
    return missing(error) ? null : { modified: null };
  }
}

async function runsStamp(folder) {
  // The core creates/removes a child folder on admission/deletion. This stamp only
  // invalidates the screen's cache. Run identity and status still come from the core.
  try {
    const info = await stat(path.join(folder, "runs"));
    return [info.birthtimeMs, info.mtimeMs].join(":");
  } catch {
    return null;
  }
}

export function recentCircuits(storage) {
  let queue = Promise.resolve();
  let version = 0;
  const changes = new Map();

  function serialize(operation) {
    const task = queue.then(operation);
    queue = task.catch(() => {});
    return task;
  }

  async function read() {
    const saved = await storage?.get(KEY);
    return Array.isArray(saved) ? saved : [];
  }

  function paths(saved) {
    const seen = new Set();
    const entries = [];
    for (const file of saved) {
      if (!validPath(file)) continue;
      const key = keyOf(file);
      if (seen.has(key)) continue;
      seen.add(key);
      entries.push(file);
      if (entries.length === LIMIT) break;
    }
    return entries;
  }

  return {
    runsChanged(directory) {
      const key = keyOf(directory);
      changes.delete(key);
      changes.set(key, ++version);
      if (changes.size > LIMIT) changes.delete(changes.keys().next().value);
    },
    remember: (file, from) => serialize(async () => {
      if (!validPath(file)) return { ok: false, error: { code: "invalidRequest", message: "회로 파일의 절대 경로가 필요합니다." } };
      const previous = validPath(from) ? keyOf(from) : null;
      const saved = await read();
      const next = paths([file, ...saved.filter(item => !validPath(item) || keyOf(item) !== previous)]);
      if (next.length !== saved.length || next.some((item, index) => item !== saved[index])) {
        await storage?.set(KEY, next);
      }
      return { ok: true };
    }),
    list: (canceled = () => false) => serialize(async () => {
      if (canceled()) return { ok: true, entries: [] };
      const saved = await read();
      const pathsToCheck = paths(saved);
      const folders = new Map();
      const checked = await Promise.all(pathsToCheck.map(async file => {
        const info = await fileInfo(file);
        if (!info) return null;
        const directory = path.dirname(file);
        const key = keyOf(directory);
        if (!folders.has(key)) folders.set(key, runsStamp(directory));
        const stamp = await folders.get(key);
        return {
          file, fileKey: keyOf(file), directory, directoryKey: key,
          folder: path.basename(directory) || directory, ...info,
          runsStamp: `${stamp ?? ""}:${changes.get(key) ?? 0}`,
        };
      }));
      const entries = checked.filter(Boolean);
      if (entries.length !== saved.length) await storage?.set(KEY, entries.map(entry => entry.file));
      return { ok: true, entries };
    }),
  };
}
