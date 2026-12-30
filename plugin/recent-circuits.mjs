import { createHash } from "node:crypto";
import { readdir, stat } from "node:fs/promises";
import path from "node:path";
import { fileKey } from "./rules.js";

const LIMIT = 20;

const validPath = file => typeof file === "string" && path.isAbsolute(file) && /\.litzsim$/i.test(file);
export const keyOf = file => process.platform === "win32" ? fileKey(path.normalize(file)) : path.normalize(file);
export const missing = error => error.code === "ENOENT" || error.code === "ENOTDIR";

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
  // A new run only changes its circuit folder. Include the child names as
  // well as timestamps so two changes in one filesystem tick are visible.
  try {
    const root = path.join(folder, "runs");
    const entries = await readdir(root, { withFileTypes: true });
    const folders = entries.filter(entry => entry.isDirectory()).map(entry => entry.name).sort();
    const stamps = await Promise.all(folders.map(async name => {
      const directory = path.join(root, name);
      const [info, children] = await Promise.all([stat(directory), readdir(directory)]).catch(() => []);
      return info ? [name, info.birthtimeMs, info.mtimeMs, children.sort()] : [name, null];
    }));
    return createHash("sha256").update(JSON.stringify(stamps)).digest("base64url");
  } catch {
    return null;
  }
}

async function isFolder(directory) {
  try {
    return (await stat(directory)).isDirectory();
  } catch {
    return false;
  }
}

// circuit, circuit-2, circuit-3: the first name whose .litzsim file the folder does not hold.
async function freeName(directory, name) {
  let names;
  try {
    names = new Set((await readdir(directory)).map(entry => keyOf(entry)));
  } catch {
    return name;
  }
  const taken = candidate => names.has(keyOf(candidate + ".litzsim"));
  if (!taken(name)) return name;
  const [, stem, number] = /^(.*\S)-(\d+)$/.exec(name) ?? [, name, "1"];
  for (let n = Number(number) + 1; n < Number(number) + 10000; n++) {
    if (!taken(`${stem}-${n}`)) return `${stem}-${n}`;
  }
  return name;
}

// Show only as many parent folders as two entries with the same circuit name need to differ.
export function folderLabels(entries) {
  const parts = entries.map(entry => entry.directory.split(/[\\/]+/).filter(Boolean));
  const depth = entries.map(() => 1);
  const label = i => depth[i] >= parts[i].length ? entries[i].directory : parts[i].slice(-depth[i]).join(path.sep);
  for (let changed = true; changed;) {
    changed = false;
    const groups = new Map();
    entries.forEach((entry, i) => {
      const key = keyOf(path.basename(entry.file)) + "\0" + keyOf(label(i));
      groups.set(key, [...groups.get(key) ?? [], i]);
    });
    for (const group of groups.values()) {
      if (group.length < 2) continue;
      for (const i of group) {
        if (depth[i] < parts[i].length) {
          depth[i]++;
          changed = true;
        }
      }
    }
  }
  return entries.map((entry, i) => label(i));
}

/** The recent circuit paths, kept with the per-circuit screen state (see `circuitStates`). */
export function recentCircuits(states) {
  let queue = Promise.resolve();
  let version = 0;
  const changes = new Map();

  function serialize(operation) {
    const task = queue.then(operation);
    queue = task.catch(() => {});
    return task;
  }

  async function read() {
    return states.readPaths();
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
        await states.writePaths(next);
      }
      return { ok: true };
    }),
    folders: () => serialize(async () => [...new Set(paths(await read()).map(file => path.dirname(file)))]),
    // Start a picker in the given folder, the open circuit's folder or the last used circuit's
    // folder. A name is made unique in that folder. Without a folder the Host's default applies.
    location: ({ directory, file, name } = {}) => serialize(async () => {
      const last = validPath(file) ? file : paths(await read())[0];
      const folder = typeof directory === "string" && path.isAbsolute(directory) ? path.resolve(directory)
        : last ? path.dirname(last) : null;
      const shown = folder && await isFolder(folder) ? folder : null;
      const unique = typeof name === "string" && name && shown ? await freeName(shown, name) : name;
      return { ok: true, directory: shown, ...(typeof name === "string" && { name: unique }) };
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
          ...info,
          runsStamp: `${stamp ?? ""}:${changes.get(key) ?? 0}`,
        };
      }));
      const entries = checked.filter(Boolean);
      folderLabels(entries).forEach((folder, i) => { entries[i].folder = folder; });
      if (entries.length !== saved.length) await states.writePaths(entries.map(entry => entry.file));
      return { ok: true, entries };
    }),
  };
}
