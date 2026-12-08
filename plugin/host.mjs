import { spawn } from "node:child_process";
import path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

/**
 * Requests about a run name the circuit folder: `directory`, or the parent folder
 * of the circuit `file` (drive roots included). `start` and `runs` send the circuit
 * `file` itself, which the core records with each run. A `wave` or `measure` request
 * for a waveform file names it as `waveFile` and passes unchanged.
 */
export function startRequest({ file, ...payload }) {
  return file === undefined ? payload : { ...payload, directory: path.dirname(file) };
}

export function openCircuits(now = Date.now) {
  const screens = new Map();
  const expiresAfter = 90_000;

  function expire(time) {
    for (const [id, screen] of screens) {
      if (time - screen.seenAt >= expiresAfter) screens.delete(id);
    }
  }

  return {
    reportOpenCircuit({ id, file, dirty, lastActiveAt }) {
      if (typeof id !== "string" || !id || (file !== null &&
          (typeof file !== "string" || !path.isAbsolute(file) || typeof dirty !== "boolean"
            || !Number.isSafeInteger(lastActiveAt) || lastActiveAt < 0 || lastActiveAt > 8.64e15))) {
        throw new Error("Invalid open circuit report.");
      }
      const time = now();
      expire(time);
      if (file === null) {
        screens.delete(id);
      } else {
        screens.set(id, { path: file, dirty, lastActiveAt, seenAt: time });
      }
      return { ok: true };
    },
    listOpenCircuits() {
      expire(now());
      const circuits = [...screens.values()]
        .sort((a, b) => b.lastActiveAt - a.lastActiveAt)
        .map(({ path, dirty, lastActiveAt }) => ({
          path, dirty, lastActiveAt: new Date(lastActiveAt).toISOString(),
        }));
      return { circuits };
    },
  };
}

export async function activate() {
  const circuits = openCircuits();
  const executable = fileURLToPath(new URL("./bin/litzsim.exe", import.meta.url));
  const examples = fileURLToPath(new URL("./examples/", import.meta.url));
  const child = spawn(executable, ["serve"], {
    stdio: ["pipe", "pipe", "ignore"],
    windowsHide: true,
  });
  const closed = new Promise(resolve => child.once("close", resolve));
  let pending;
  let version;
  let stopping;
  let queue = Promise.resolve();

  function fail(error) {
    version = undefined;
    pending?.reject(error);
  }

  child.on("error", fail);
  child.stdin.on("error", fail);
  child.stdout.on("error", fail);
  child.on("close", () => fail(new Error("LitzSim core exited.")));
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  lines.on("line", line => pending?.resolve(line));

  function dispose() {
    if (!stopping) {
      fail(new Error("LitzSim core is stopping."));
      const force = setTimeout(() => child.kill("SIGKILL"), 1000);
      stopping = closed.finally(() => clearTimeout(force));
      child.stdin.end();
    }
    return stopping;
  }

  async function request(op, payload) {
    if (stopping || child.exitCode !== null || child.signalCode !== null ||
        !child.stdin.writable) {
      throw new Error("LitzSim core is unavailable.");
    }
    let timer;
    try {
      const line = await new Promise((resolve, reject) => {
        pending = { resolve, reject };
        timer = setTimeout(() => reject(new Error("LitzSim core did not respond.")), 3000);
        child.stdin.write(JSON.stringify({ ...payload, op }) + "\n");
      });
      const response = JSON.parse(line);
      if (typeof response?.ok !== "boolean" ||
          (op === "ping" && (response.ok !== true || typeof response.version !== "string" || !response.version))) {
        throw new Error("Invalid LitzSim core response.");
      }
      return response;
    } catch (error) {
      // Without request IDs, dispose before a late response can reach another call.
      await dispose();
      throw error;
    } finally {
      clearTimeout(timer);
      pending = undefined;
    }
  }

  function invoke(op, payload) {
    const task = queue.then(() => request(op, payload));
    queue = task.catch(() => {});
    return task;
  }

  try {
    version = (await request("ping")).version;
  } catch {
    await dispose();
  }

  return {
    status: () => ({
      available: version !== undefined,
      message: version ? `LitzSim core ${version} ready` : "LitzSim core unavailable",
    }),
    operations: {
      reportOpenCircuit: payload => circuits.reportOpenCircuit(payload),
      "list-open-circuits": () => circuits.listOpenCircuits(),
      ping: () => invoke("ping"),
      create: payload => invoke("create", payload),
      listExamples: () => invoke("listExamples", { directory: examples }),
      createExample: ({ file, example }) => invoke("createExample", { directory: examples, file, example }),
      inspect: payload => invoke("inspect", payload),
      layout: payload => invoke("layout", payload),
      librarySymbols: payload => invoke("librarySymbols", payload),
      copy: payload => invoke("copy", payload),
      paste: payload => invoke("paste", payload),
      sourcePreview: payload => invoke("sourcePreview", payload),
      preview: payload => invoke("preview", payload),
      labelRenameMerges: payload => invoke("labelRenameMerges", payload),
      apply: payload => invoke("apply", payload),
      undo: payload => invoke("undo", payload),
      redo: payload => invoke("redo", payload),
      save: payload => invoke("save", payload),
      start: payload => invoke("start", payload),
      status: payload => invoke("status", startRequest(payload)),
      stop: payload => invoke("stop", startRequest(payload)),
      runs: payload => invoke("runs", payload),
      pin: payload => invoke("pin", startRequest(payload)),
      unpin: payload => invoke("unpin", startRequest(payload)),
      delete: payload => invoke("delete", startRequest(payload)),
      waveInfo: payload => invoke("waveInfo", payload),
      wave: payload => invoke("wave", startRequest(payload)),
      measure: payload => invoke("measure", startRequest(payload)),
    },
    dispose: () => dispose(),
  };
}
