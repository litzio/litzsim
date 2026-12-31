import { randomUUID } from "node:crypto";
import { spawn } from "node:child_process";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { RUN_POLL_MS } from "./run-progress.js";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { CORE_STOPPED, fileKey, sameFile, WAVEFORM_OPEN_MS, WAVE_POINT } from "./rules.js";
import { circuitStates } from "./circuit-state.js";
import { mapSessions } from "./map-session.mjs";
import { recentCircuits } from "./recent-circuits.mjs";
import { runStorage } from "./run-storage.mjs";

// Keep file for per-circuit run IDs and directory for folder cache invalidation.
export function startRequest({ file, ...payload }) {
  return file === undefined ? payload : { ...payload, file, directory: path.dirname(file) };
}

export function waveformOpens(now = Date.now) {
  const paths = new Map();
  const pending = new Map();
  const latest = new Map();
  let serial = 0;
  const key = file => fileKey(path.normalize(file));
  function requestFor(circuit) {
    const request = pending.get(circuit);
    if (request && now() >= request.expires) {
      pending.delete(circuit);
      return null;
    }
    return request ?? null;
  }
  return {
    prepare({ file, runId, order }) {
      if (typeof file !== "string" || !path.isAbsolute(file) || !/\.litzsim$/i.test(file)
        || (runId !== undefined && (typeof runId !== "string" || !/^[\d-]+$/.test(runId)))) {
        return { ok: false, error: { code: "invalidRequest", message: "회로 경로와 실행 ID를 확인하세요." } };
      }
      const circuit = key(file);
      const admitted = paths.get(circuit) ?? requestFor(circuit)?.file ?? file;
      if (!runId) return { ok: true, file: admitted };
      const at = now();
      // Delivery can race even after the tab cleared its token. Compare
      // sequence numbers only within one sender, and expire them with the
      // delivery window. Wall time never orders clicks.
      if (order) {
        const sender = JSON.stringify([circuit, order.source]);
        for (const [id, entry] of latest) if (entry.expires <= at) latest.delete(id);
        if (order.sent + WAVEFORM_OPEN_MS <= at || order.sequence <= latest.get(sender)?.sequence) {
          return { ok: true, file: admitted, superseded: true };
        }
        latest.set(sender, { sequence: order.sequence, expires: at + WAVEFORM_OPEN_MS });
      }
      const request = { file: admitted, runId, token: ++serial, at, expires: at + WAVEFORM_OPEN_MS };
      pending.set(circuit, request);
      for (const circuit of pending.keys()) requestFor(circuit);
      return { ok: true, file: admitted, token: request.token };
    },
    read({ file }) {
      const circuit = key(file);
      // The Host's admitted spelling identifies the actual tab, even for a case alias.
      paths.set(circuit, file);
      return { ok: true, selection: requestFor(circuit) };
    },
    clear({ file, token }) {
      const circuit = key(file);
      if (pending.get(circuit)?.token === token) pending.delete(circuit);
      return { ok: true };
    },
  };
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

const REPLY_MS = 3000;
// A long silence ends a core. The jobs it runs would end with it, so the owner gets
// the time a busy PC needs. An idle one answers in milliseconds.
const OWNER_REPLY_MS = 60_000;

function spawnCore(executable, replyMs) {
  const child = spawn(executable, ["serve"], {
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  });
  const closed = new Promise(resolve => child.once("close", resolve));
  // The core answers in order. A request keeps its place until its own reply
  // arrives or the connection ends, so a late reply never answers another one.
  const pending = [];
  let clock;
  let failure;
  let stopping;
  let stderr = "";

  function reject(error) {
    clearInterval(clock);
    for (const request of pending.splice(0)) request.reject(error);
  }

  function fail(error) {
    failure ??= error;
    reject(failure);
  }

  // Count seconds this Host was awake. After sleep or a stall of its own, it must
  // read the replies already waiting before it can call the core silent.
  function watch() {
    clearInterval(clock);
    if (!pending.length) return;
    const seconds = pending[0].limit / 1000;
    let silent = 0;
    clock = setInterval(() => {
      if (++silent >= seconds) fail(new Error(`계산 프로그램이 ${seconds}초 동안 응답하지 않아 종료했습니다.`));
    }, 1000);
  }

  const tail = () => stderr.trimEnd().split(/\r?\n/).slice(-6).join("\n").trim();
  function diagnostic(error) {
    return tail() ? new Error(`${error.message}\n${tail()}`, { cause: error }) : error;
  }

  child.stderr.setEncoding("utf8");
  child.stderr.on("data", chunk => { stderr = (stderr + chunk).slice(-4096); });
  child.on("error", fail);
  child.stdin.on("error", cause => fail(new Error("계산 프로그램과 연결이 끊겼습니다.", { cause })));
  child.stderr.on("error", fail);
  child.on("close", (code, signal) => fail(new Error(`계산 프로그램이 종료되었습니다 (종료 코드 ${signal ?? code}).`)));
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  lines.on("error", fail);
  lines.on("line", line => {
    pending.shift()?.resolve(line);
    watch();
  });

  function available() {
    return !failure && !stopping && child.exitCode === null && child.signalCode === null && child.stdin.writable;
  }

  function dispose() {
    if (!stopping) {
      const force = setTimeout(() => child.kill("SIGKILL"), 1000);
      stopping = closed.finally(() => clearTimeout(force));
      reject(new Error("LitzSim core is stopping."));
      child.stdin.end();
    }
    return stopping;
  }

  async function request(op, payload, limit) {
    try {
      if (!available()) throw failure ?? new Error("LitzSim core is unavailable.");
      const line = await new Promise((resolve, reject) => {
        // Background folder scans can read many snapshots and waveform headers.
        const folderRuns = op === "runs" && typeof payload?.directory === "string";
        const long = ["wave", "measure", "runStorage", "clearRuns"].includes(op) || folderRuns;
        limit ??= long ? 60_000 : replyMs;
        pending.push({ resolve, reject, limit });
        if (pending.length === 1) watch();
        child.stdin.write(JSON.stringify({ ...payload, op }) + "\n");
      });
      const response = JSON.parse(line);
      if (typeof response?.ok !== "boolean" ||
          (op === "ping" && (response.ok !== true || typeof response.version !== "string" || !response.version))) {
        throw new Error("Invalid LitzSim core response.");
      }
      return response;
    } catch (error) {
      // Wait for this child and its streams. A late reply belongs to this connection.
      fail(error);
      await dispose();
      throw diagnostic(failure);
    }
  }

  /** What happened to this core, then what became of its job. */
  function lost(consequence) {
    return [`${failure?.message ?? "계산 프로그램이 종료되었습니다."} ${consequence}`, tail()].filter(Boolean).join("\n");
  }

  return {
    available, dispose, request,
    problem: () => failure && diagnostic(failure).message,
    lost,
    ended: consequence => closed.then(() => lost(consequence)),
  };
}

// One catalog check and one Host round trip for the cards entering the viewport.
export async function exampleDrawings(invoke, directory, files) {
  const listed = await invoke("listExamples", { directory });
  if (!listed.ok) return listed;
  const allowed = new Set(listed.examples.map(entry => entry.file));
  if (!Array.isArray(files) || files.length > allowed.size || new Set(files).size !== files.length ||
    files.some(file => typeof file !== "string" || path.basename(file) !== file || !allowed.has(file))) {
    return { ok: false, error: { code: "invalidRequest", message: "등록된 예제 회로를 한 번씩만 요청하세요." } };
  }
  const drawings = [];
  for (const file of files) {
    const opened = await invoke("inspect", { file: path.join(directory, file), only: "document" });
    if (!opened.ok) {
      drawings.push({ file, error: opened.error });
      continue;
    }
    const layout = await invoke("layout", { document: opened.document });
    drawings.push(layout.ok ? { file, layout, parts: opened.document.parts } : { file, error: layout.error });
  }
  return { ok: true, drawings };
}

// Only the screen opts in. Keep metadata, text and errors visible to the Host.
// Dense views can address every row relative to the first with an unsigned 16-bit offset.
function packWavePoints(reply, compactRows) {
  if (!reply.ok) return reply;
  for (const channel of reply.channels) {
    const { points } = channel;
    if (!points.length) continue;
    if (!points.every(p => Number.isSafeInteger(p.row) && Number.isFinite(p.t_s) && Number.isFinite(p.value))) continue;
    const base = points[0].row;
    const compact = compactRows && points.every(p => p.row >= base && p.row - base <= 0xffff);
    if (compact) channel.rowBase = base;
    const layout = compact ? WAVE_POINT.compact : WAVE_POINT;
    const bytes = Buffer.alloc(points.length * layout.bytes);
    for (let i = 0; i < points.length; i++) {
      const { row, t_s, value } = points[i];
      const offset = i * layout.bytes;
      if (compact) bytes.writeUInt16LE(row - base, offset + layout.row);
      else bytes.writeDoubleLE(row, offset + layout.row);
      bytes.writeDoubleLE(t_s, offset + layout.t_s);
      bytes.writeDoubleLE(value, offset + layout.value);
    }
    channel.points = bytes.toString("base64");
  }
  return reply;
}

// Keep the fast path to one round trip. The Host times out the entire RPC,
// including time spent queued. Poll the same promise, never resubmit a write.
// A remembered view belongs to an absolute circuit or waveform file, or to the screen without one.
async function viewFile(file) {
  if (file === null || file === undefined) return null;
  if (typeof file === "string" && path.isAbsolute(file)) return file;
  throw new Error("Expected an absolute file path.");
}

function shortCalls() {
  const jobs = new Map();

  async function respond(task, pendingId) {
    const waiting = Symbol();
    let timer;
    try {
      const limit = new Promise(resolve => { timer = setTimeout(resolve, 1000, waiting); });
      const result = await Promise.race([task, limit]);
      if (result !== waiting) return result;
      if (pendingId) return { pendingId };

      const id = randomUUID();
      jobs.set(id, task);
      // Start the retention period after completion, even for a long queue.
      const expire = () => setTimeout(() => jobs.delete(id), 120_000).unref();
      task.then(expire, expire);
      return { pendingId: id };
    } finally {
      clearTimeout(timer);
    }
  }

  async function pollResult({ pendingId }) {
    const task = jobs.get(pendingId);
    if (!task) throw new Error("LitzSim request expired.");
    let reply;
    try {
      reply = await respond(task, pendingId);
      return reply;
    } finally {
      if (!reply?.pendingId) jobs.delete(pendingId);
    }
  }

  return { respond, pollResult };
}

function coreConnection(executable, replyMs = REPLY_MS) {
  let core;
  let version;
  let disposed = false;
  let queue = Promise.resolve();

  async function connect() {
    await core?.dispose();
    if (disposed) throw new Error("LitzSim core is stopping.");
    version = undefined;
    core = spawnCore(executable, replyMs);
    const ready = await core.request("ping", undefined, REPLY_MS);
    version = ready.version;
    return ready;
  }

  function enqueue(operation) {
    const task = queue.then(async () => {
      if (disposed) throw new Error("LitzSim core is stopping.");
      return operation();
    });
    queue = task.catch(() => {});
    return task;
  }

  async function request(op, payload) {
    if (!core?.available()) {
      const ready = await connect();
      if (op === "ping") return ready;
    }
    return core.request(op, payload);
  }

  function invoke(op, payload) {
    return enqueue(() => request(op, payload));
  }

  return {
    enqueue, request, invoke,
    current: () => core,
    status() {
      const available = !disposed && version !== undefined && core.available();
      return {
        available,
        message: available ? `LitzSim core ${version} ready` : core?.problem() ?? "LitzSim core unavailable",
      };
    },
    async dispose() {
      disposed = true;
      await core?.dispose();
    },
  };
}

export async function activate({ storage } = {}) {
  const circuits = openCircuits();
  const states = circuitStates(storage);
  const recent = recentCircuits(states);
  // Older versions kept a key per circuit. Move those of the recent circuits now, which also frees keys.
  if (storage) void states.readPaths().then(paths => states.adoptAll(paths.filter(file => typeof file === "string" && file))).catch(() => {});
  const waveOpens = waveformOpens();
  const executable = fileURLToPath(new URL("./bin/litzsim.exe", import.meta.url));
  const examples = fileURLToPath(new URL("./examples/", import.meta.url));
  // Only the owner holds supervisors and sweep sessions. Interactive reads and
  // edits must not wait behind it, the gallery, folder scans or a large waveform.
  const owner = coreConnection(executable, OWNER_REPLY_MS);
  const interactive = coreConnection(executable);
  const background = coreConnection(executable);
  const { enqueue } = owner;
  // Clearing takes long for large runs. Owner jobs would end with a core that is silent too long.
  const saved = runStorage(states, recent, background.invoke);
  let disposed = false;

  // Answer with the cause. A thrown error reaches the screens without its text and
  // reads as a broken Host call, which they would repeat against a new core.
  async function request(op, payload) {
    try {
      return await owner.request(op, payload);
    } catch (error) {
      if (disposed) throw error;
      return { ok: false, error: { code: CORE_STOPPED, message: error.message } };
    }
  }
  const invoke = (op, payload) => enqueue(() => request(op, payload));

  // A job lives in the core that accepted it. Once that core is gone, a new one knows nothing of it.
  async function askJob({ core }, op, payload, consequence) {
    if (core.available()) {
      const reply = await request(op, payload);
      if (reply.error?.code !== CORE_STOPPED) return reply;
    }
    return { ok: false, error: { code: CORE_STOPPED, message: core.lost(consequence) } };
  }

  // Send a stop at once, behind at most the reads already sent. A job that has
  // finished or lost its core needs no stop; its next status tells the screen.
  async function stopJob(op, payload) {
    const reply = await (owner.current()?.available() ? request(op, payload) : invoke(op, payload));
    return [CORE_STOPPED, "unknownBatch", "unknownSweep", "unknownStep", "unknownMap"].includes(reply.error?.code)
      ? { ok: true } : reply;
  }

  // The last run of each circuit, with what to say if its core ends.
  const runs = new Map();
  const starting = new Map();
  function startRun(payload) {
    const started = enqueue(async () => {
      const reply = await request("start", payload);
      if (reply.ok) saved.remember(payload.file);
      if (reply.ok) runs.set(sweepKey(payload.file), { runId: reply.runId,
        lost: owner.current().ended("진행 중이던 실행이 중단되었습니다. 다시 실행하세요.") });
      return reply;
    });
    if (!payload?.file) return started;
    const key = sweepKey(payload.file);
    starting.set(key, started);
    const settled = () => { if (starting.get(key) === started) starting.delete(key); };
    started.then(settled, settled);
    return started;
  }

  // The last run of a circuit and whether a screen started it (`own`). Its record can be
  // on disk before the start is answered; until then the run belongs to nobody yet.
  async function latestRun({ file }) {
    const reply = await interactive.invoke("latestRun", { file });
    if (!reply.ok) return reply;
    const key = sweepKey(file);
    if (starting.has(key)) return { ok: true, starting: true };
    if (!reply.run) return reply;
    return { ...reply, run: { ...reply.run, own: runs.get(key)?.runId === reply.run.runId } };
  }

  // A run's state and stop request are files, so neither waits behind the owner.
  // The record tells a run its core took down from one that was stopped or failed.
  async function runStatus(op, payload) {
    const reply = await interactive.invoke(op, startRequest(payload));
    if (reply.state !== "canceled" || !reply.ownerClosed || !payload.file) return reply;
    const run = runs.get(sweepKey(payload.file));
    if (run?.runId !== payload.runId) return reply;
    // An ending core is killed after a second. One that lives on did not take the run down by ending.
    return { ...reply, interrupted: await Promise.race([run.lost, delay(2000)]) };
  }
  // A session lasts for one visible interval. Hold cancellation state only
  // while a query is outstanding, including between the steps of a gallery batch.
  const queries = new Set();

  async function startQuery({ session, operation, input }) {
    const token = { session };
    const canceled = () => !queries.has(token);
    const query = (op, payload) => background.enqueue(() => {
      if (canceled()) throw new Error("Start screen hidden.");
      return background.request(op, payload);
    });
    queries.add(token);
    try {
      switch (operation) {
        case "listRecentCircuits": return await recent.list(canceled);
        case "listExamples": return await query(operation, { directory: examples });
        case "exampleDrawings": return await exampleDrawings(query, examples, input.files);
        case "inspect":
        case "layout":
        case "runs":
        case "status": return await query(operation, input);
        default: throw new Error("Unknown start screen query.");
      }
    } finally {
      queries.delete(token);
    }
  }

  // The screen can disappear during any invoke. Serialize collection with
  // starts and reopens because serve returns the final table only once.
  const sweeps = new Map();
  const acSweeps = new Map();
  const sweepKey = file => fileKey(path.normalize(file));

  // Only small notifications cross the screen channel. Keep the editor source and
  // the latest draft per circuit here, never in the saved circuit or sweep.
  const tuning = new Map();
  function tuningState(file) {
    const key = sweepKey(file);
    if (!tuning.has(key)) tuning.set(key, {});
    return tuning.get(key);
  }

  function readTuningDraft({ file, expectedRevision }) {
    const state = tuningState(file);
    return { ok: true, version: state.version ?? 0,
      draft: state.editRevision === expectedRevision ? state.draft : null };
  }

  function writeDraft({ file, expectedRevision, draft, version }) {
    const state = tuningState(file);
    if (version !== (state.version ?? 0)) {
      return { ok: false, error: { code: "draftConflict", message: "다른 탭에서 값이 바뀌어 최신 초안을 불러왔습니다." } };
    }
    if (expectedRevision === state.editRevision && JSON.stringify(draft) === JSON.stringify(state.draft)) {
      return readTuningDraft({ file, expectedRevision });
    }
    state.version = (state.version ?? 0) + 1;
    state.editRevision = expectedRevision;
    state.draft = draft;
    state.plans = new Map();
    return readTuningDraft({ file, expectedRevision });
  }

  // Only the core that measures a sweep knows it before the end. Its points are asked there.
  function askSweep(op, payload) {
    const session = acSweeps.get(sweepKey(payload.file));
    const running = payload.sweepId && session?.sweepId === payload.sweepId && !session.result;
    return (running ? invoke : interactive.invoke)(op, payload);
  }

  async function tuningCandidates(payload) {
    const state = tuningState(payload.file);
    const source = { ...payload, document: state.revision === payload.expectedRevision ? state.document : undefined };
    const reply = await askSweep("tuningCandidates", source);
    return { ...reply, ...(!reply.ok ? {} : readTuningDraft(payload)) };
  }

  async function tuningPreview({ draft, input, sum, version, ...payload }) {
    const state = tuningState(payload.file);
    const revision = payload.expectedRevision;
    const stale = () => version !== (state.version ?? 0);
    if (stale()) throw Error("보상기 값이 바뀌었습니다.");
    if (!input) return { ok: true };
    const document = state.revision === revision ? state.document : undefined;
    let reply;
    if (payload.sweepId) {
      reply = await askSweep("tuningPreview", { ...payload, ...input, document });
      if (!reply.ok || !reply.ops) return reply;
    }
    if (sum) {
      const { blockId, ops, in: scope } = reply ?? input;
      const checked = await interactive.invoke("stepTuningPreview", { document, expectedRevision: revision,
        settings: { sum, blockId, compareOps: ops, in: scope } });
      if (!checked.ok) return checked;
      reply ??= checked;
    }
    if (stale()) throw Error("보상기 값이 바뀌었습니다.");
    // Both tabs may preview the same edit independently. Writes invalidate both.
    const view = sum ? "step" : "bode";
    state.plans ??= new Map();
    const prior = state.plans.get(view);
    const token = prior && prior.revision === revision && prior.sum === sum && prior.sweepId === payload.sweepId &&
      JSON.stringify(prior.preview.ops) === JSON.stringify(reply.ops) ? prior.token : randomUUID();
    const entry = { token, sweepId: payload.sweepId, revision, sum, preview: reply };
    state.plans.set(view, entry);
    return { ...reply, token: entry.token };
  }

  function tuningPlan({ file, sweepId, token, revision }) {
    const plans = tuningState(file).plans;
    const entry = plans && [...plans.values()].find(e => e.token === token);
    if (!entry?.preview || entry.sweepId !== sweepId || entry.revision !== revision) {
      throw Error("보상기 값이나 회로가 바뀌었습니다. 다시 확인하세요.");
    }
    return entry.preview;
  }

  const maps = mapSessions({ enqueue, request, askJob, current: owner.current }, interactive, tuningState);
  const steps = new Map();
  /** The document the open editor shared just before, or the saved file. */
  async function tuningDocument({ file, expectedRevision, editor }) {
    const state = tuningState(file);
    if (!editor) {
      const saved = await interactive.invoke("inspect", { file, only: "document,revision" });
      if (!saved.ok) return saved;
      if (saved.revision === expectedRevision) Object.assign(state, { revision: saved.revision, document: saved.document });
    }
    if (state.revision !== expectedRevision) throw Error("회로가 바뀌었습니다.");
    return { ok: true, document: state.document };
  }
  async function stepPreview(payload) {
    const { document, ...reply } = await tuningDocument(payload);
    return document ? interactive.invoke("stepResponsePreview", { document }) : reply;
  }
  /** What the core would measure under these conditions, without starting. */
  async function acPreview({ settings, document: working, ...payload }) {
    if (working) return interactive.invoke("acSweepPreview", { document: working, settings });
    const { document, ...reply } = await tuningDocument(payload);
    return document ? interactive.invoke("acSweepPreview", { document, settings }) : reply;
  }

  /** Compares saved runs with the editor's document, shared just before, or with the saved file. */
  async function compareRuns({ file, expectedRevision, editor }) {
    const { revision, document } = editor ? tuningState(file) : {};
    if (editor && revision !== expectedRevision) throw Error("회로가 바뀌었습니다.");
    return background.invoke("compareRuns", { file, document });
  }

  // A terminal status can be collected once. Keep it even if the requesting tab closed.
  async function stepStatus(key, session) {
    if (session.result) return session.result;
    const status = await askJob(session, "stepResponseStatus", { stepId: session.stepId },
      "진행 중이던 계단 응답이 중단되었습니다. 다시 실행하세요.");
    if (status.error?.code === CORE_STOPPED) {
      steps.delete(key);
      return { ok: true, interrupted: status.error.message, step: null };
    }
    if (status.done) session.result = status;
    return status;
  }

  function startStep({ file, expectedRevision, settings, snapshot, comparison, version }) {
    return enqueue(async () => {
      const key = sweepKey(file);
      const previous = steps.get(key);
      if (previous) {
        const status = await stepStatus(key, previous);
        if (!status.ok) return status;
        if (!status.interrupted && !status.done) throw Error("계단 응답 실행 중입니다.");
      }
      const state = tuningState(file);
      if (state.revision !== expectedRevision || (state.version ?? 0) !== version) throw Error("회로나 초안이 바뀌었습니다.");
      const plan = comparison && tuningPlan({ ...comparison, file, revision: expectedRevision });
      const reply = await request("stepResponseStart", { file, document: state.document, expectedRevision,
        settings: { ...settings, averages: true, ...(plan && { compareOps: plan.ops, blockId: plan.blockId, in: plan.in }) } });
      if (reply.ok) saved.remember(file);
      if (reply.ok) steps.set(key, { core: owner.current(), stepId: reply.stepId, snapshot, startedAt: Date.now(), id: randomUUID() });
      return reply;
    });
  }

  function readStep({ file }) {
    return enqueue(async () => {
      const key = sweepKey(file);
      const session = steps.get(key);
      if (!session) return { ok: true, step: null };
      const step = await stepStatus(key, session);
      if (step.interrupted) return step;
      const { snapshot, startedAt, id } = session;
      return step.ok ? { ok: true, step, snapshot, startedAt, id } : step;
    });
  }

  async function stopStep({ file, id }) {
    const session = steps.get(sweepKey(file));
    if (!session || session.id !== id || session.result) return { ok: true };
    return stopJob("stepResponseStop", { stepId: session.stepId });
  }

  async function readStatus(sweep) {
    if (sweep.result) return sweep.result;
    const status = sweep.sweepId
      ? await askJob(sweep, "acSweepStatus", { sweepId: sweep.sweepId }, "진행 중이던 AC 스윕이 중단되었습니다. 다시 실행하세요.")
      : await askJob(sweep, "batchStatus", { batchId: sweep.batchId }, "진행 중이던 스윕이 중단되었습니다. 다시 실행하세요.");
    if (status.done || status.error?.code === CORE_STOPPED || (sweep.sweepId && status.error?.code === "unknownSweep")) {
      sweep.published = null;
      sweep.result = status;
    }
    return status;
  }

  function startSweep({ snapshot, ...payload }, ac = false) {
    return enqueue(async () => {
      const key = sweepKey(payload.file);
      const sessions = ac ? acSweeps : sweeps;
      const previous = sessions.get(key);
      if (previous) {
        const status = await readStatus(previous);
        if (status.ok && !status.done) {
          return { ok: false, error: { code: "runInProgress", message: "이미 스윕이 실행 중입니다." } };
        }
      }
      const reply = await request(ac ? "acSweepStart" : "batchStart", payload);
      if (reply.ok) saved.remember(payload.file);
      if (reply.ok) sessions.set(key, ac
        ? { core: owner.current(), sweepId: reply.sweepId, snapshot }
        : { core: owner.current(), batchId: reply.batchId, snapshot });
      return reply;
    });
  }

  function readSweep({ file }) {
    return enqueue(async () => {
      const sweep = sweeps.get(sweepKey(file));
      if (!sweep?.snapshot) return { ok: true, snapshot: null };
      const status = await readStatus(sweep);
      if (!status.ok) return status;
      return { ...status, batchId: sweep.batchId, snapshot: sweep.snapshot };
    });
  }

  async function savedAcSweep(file, sweepId) {
    const saved = await interactive.invoke("runs", { file, sweepId });
    if (!saved.ok) return saved;
    return { ...saved.sweep, ok: true, done: true };
  }

  function canRecoverAcSweep(result, file, sweepId) {
    if (!result.ok || result.sweepId !== sweepId || !sameFile(result.circuit, path.basename(file))) return false;
    if (!["completed", "failed", "canceled", "blocked", "incomplete"].includes(result.state)) return false;
    const { rows } = result;
    if (!Array.isArray(rows) || !rows.every(row => Number.isFinite(row?.frequency_Hz))) return false;
    // A sweep that stopped before its first point is a result too. A finished one has points.
    return result.state !== "completed" || rows.length > 0;
  }

  async function recoverAcSweep(file, { sweepId, result: { error } }) {
    const result = await savedAcSweep(file, sweepId);
    const cause = error.code === CORE_STOPPED && error.message;
    if (!canRecoverAcSweep(result, file, sweepId)) {
      return { ok: false, error: { code: "unknownSweep", message: cause || "AC 스윕 실행이 끊겼습니다. 이번 실행의 기록을 읽을 수 없습니다." } };
    }
    // The end of its owner cancels a sweep too, so only the core's loss tells that from a stop.
    if (cause && result.state === "canceled") return { ...result, interrupted: cause };
    return result.state === "incomplete" ? { ...result, interrupted: cause || true } : result;
  }

  async function readAcSweep({ file, editor }, recovered) {
    const key = sweepKey(file);
    // Restoring from disk must not hold the owner queue. A start during
    // the read takes precedence over the saved result.
    let restored;
    if (!acSweeps.has(key)) {
      const list = await interactive.invoke("runs", { file, sweeps: true });
      if (!list.ok) return list;
      const sweepId = list.sweeps[0]?.sweepId;
      if (sweepId) {
        const result = await savedAcSweep(file, sweepId);
        if (!result.ok) return result;
        restored = { sweepId, result };
      }
    }
    const reply = await enqueue(async () => {
      if (restored && !acSweeps.has(key)) acSweeps.set(key, restored);
      const session = acSweeps.get(key);
      if (!session) return { ok: true, sweep: null };
      if (session === recovered?.lost) {
        if (!recovered.result.ok) return recovered.result;
        session.result = recovered.result;
      }
      // Both screens show the same sample. Without the editor, the plot polls on its own.
      const recent = !editor && !session.result && session.published && Date.now() - session.publishedAt < RUN_POLL_MS;
      const sweep = recent ? session.published : await readStatus(session);
      if (!sweep.ok && ["unknownSweep", CORE_STOPPED].includes(sweep.error?.code)) return { lost: session };
      if (!sweep.ok) return sweep;
      if (editor) {
        session.published = sweep.done ? null : sweep;
        session.publishedAt = Date.now();
      }
      return { ok: true, sweep, snapshot: session.snapshot };
    });
    const { lost } = reply;
    if (!lost) return reply;
    // Only this ID can supersede the lost owner. Share the disk read outside
    // the owner queue, then recheck the session before publishing anything.
    lost.recovery ??= recoverAcSweep(file, lost).finally(() => { lost.recovery = null; });
    const result = await lost.recovery;
    return readAcSweep({ file, editor }, { lost, result });
  }

  async function batchStatus({ batchId }) {
    await delay(RUN_POLL_MS);
    return enqueue(() => {
      const sweep = sweeps.values().find(entry => entry.batchId === batchId);
      return sweep ? readStatus(sweep) : request("batchStatus", { batchId });
    });
  }

  async function changePin(operation, payload) {
    const request = startRequest(payload);
    const reply = await invoke(operation, request);
    if (reply.ok && request.directory) recent.runsChanged(request.directory);
    return reply;
  }

  try {
    await invoke("ping");
  } catch {
    // The next request can try a fresh connection.
  }

  function wave(payload) {
    const input = startRequest(payload);
    if (input.pointFormat !== WAVE_POINT.format) return background.invoke("wave", input);
    delete input.pointFormat;
    const compactRows = input.compactRows === true;
    delete input.compactRows;
    return background.invoke("wave", input).then(reply => packWavePoints(reply, compactRows));
  }

  const { respond, pollResult } = shortCalls();
  return {
    status: () => owner.status(),
    // The SDK checks these literal functions at install time. Wrap each new
    // operation in respond here, outside all queues and multi-step work.
    operations: {
      pollResult: payload => pollResult(payload),
      startQuery: payload => respond(startQuery(payload)),
      cancelStart({ session }) {
        for (const token of queries) if (token.session === session) queries.delete(token);
        return respond({ ok: true });
      },
      reportOpenCircuit: payload => respond(circuits.reportOpenCircuit(payload)),
      "list-open-circuits": () => respond(circuits.listOpenCircuits()),
      listRecentCircuits: () => respond(recent.list()),
      rememberRecentCircuit: ({ file, from }) => respond(recent.remember(file, from)),
      pickLocation: payload => respond(recent.location(payload)),
      prepareWaveformOpen: payload => respond(waveOpens.prepare(payload)),
      readWaveformOpen: payload => respond(waveOpens.read(payload)),
      clearWaveformOpen: payload => respond(waveOpens.clear(payload)),
      moveWaveView: ({ from, to }) => respond((async () => {
        if (![from, to].every(file => typeof file === "string" && path.isAbsolute(file))) {
          throw new Error("Expected absolute circuit paths.");
        }
        await states.move(from, to);
        return { ok: true };
      })()),
      readWaveView: ({ file }) => respond(viewFile(file).then(file => states.readView(file)).then(view => ({ ok: true, view }))),
      saveWaveView: ({ file, view }) => respond(viewFile(file).then(file => states.saveView(file, view)).then(stored => ({ ok: true, stored }))),
      readCircuitResult: ({ file }) => respond(viewFile(file).then(file => states.readResult(file)).then(result => ({ ok: true, result }))),
      saveCircuitResult: ({ result }) => respond(viewFile(result?.file).then(() => states.saveResult(result)).then(stored => ({ ok: true, stored }))),
      ping: () => respond(invoke("ping")),
      parts: () => respond(interactive.invoke("parts")),
      functions: () => respond(interactive.invoke("functions")),
      create: payload => respond(interactive.invoke("create", payload)),
      exampleDrawings: ({ files }) => respond(exampleDrawings(background.invoke, examples, files)),
      createExample: ({ file, example }) => respond(interactive.invoke("createExample", { directory: examples, file, example })),
      inspect: payload => respond(interactive.invoke("inspect", payload)),
      layout: payload => respond(interactive.invoke("layout", payload)),
      librarySymbols: payload => respond(interactive.invoke("librarySymbols", payload)),
      copy: payload => respond(interactive.invoke("copy", payload)),
      exportSubcircuit: payload => respond(circuits.listOpenCircuits().circuits.some(tab => sameFile(tab.path, payload.file))
        ? { ok: false, error: { code: "circuitOpen", message: "열려 있는 회로입니다. 다른 이름을 입력하세요." } }
        : interactive.invoke("exportSubcircuit", payload)),
      prepareSubcircuitImport: payload => respond(interactive.invoke("prepareSubcircuitImport", payload)),
      paste: payload => respond(interactive.invoke("paste", payload)),
      sourcePreview: payload => respond(interactive.invoke("sourcePreview", payload)),
      preview: payload => respond(interactive.invoke("preview", payload)),
      labelRenameMerges: payload => respond(interactive.invoke("labelRenameMerges", payload)),
      apply: payload => respond(interactive.invoke("apply", payload)),
      undo: payload => respond(interactive.invoke("undo", payload)),
      redo: payload => respond(interactive.invoke("redo", payload)),
      save: payload => respond(interactive.invoke("save", payload)),
      shareTuningSource({ file, revision, document }) {
        Object.assign(tuningState(file), { revision, document });
        return respond({ ok: true });
      },
      readTuningDraft: payload => respond(readTuningDraft(payload)),
      writeTuningDraft: payload => respond(writeDraft(payload)),
      startMap: payload => respond(maps.start(payload)),
      readMap: payload => respond(maps.read(payload)),
      leaveMap: payload => respond(maps.leave(payload)),
      mapPlan: payload => respond(maps.plan(payload)),
      tuningMapCheck: payload => respond(interactive.invoke("tuningMapCheck", payload)),
      tuningMapStop: payload => respond(stopJob("tuningMapStop", payload)),
      stepResponsePreview: payload => respond(stepPreview(payload)),
      stepResponseStart: payload => respond(startStep(payload)),
      readStep: payload => respond(readStep(payload)),
      stepResponseStop: payload => respond(stopStep(payload)),
      tuningCandidates: payload => respond(tuningCandidates(payload)),
      tuningPreview: payload => respond(tuningPreview(payload)),
      tuningPlan: payload => respond(tuningPlan(payload)),
      acTarget: payload => respond(interactive.invoke("acTarget", payload)),
      acResponse: payload => respond(askSweep("acResponse", payload)),
      acSweepPreview: payload => respond(acPreview(payload)),
      acSweepStart: payload => respond(startSweep(payload, true)),
      readAcSweep: payload => respond(readAcSweep(payload)),
      acSweepStop: payload => respond(stopJob("acSweepStop", payload)),
      sweepChannels: payload => respond(interactive.invoke("sweepChannels", payload)),
      sweepValues: payload => respond(interactive.invoke("sweepValues", payload)),
      batchStart: payload => respond(startSweep(payload)),
      readSweep: payload => respond(readSweep(payload)),
      batchStatus: payload => respond(batchStatus(payload)),
      batchStop: payload => respond(stopJob("batchStop", payload)),
      start: payload => respond(startRun(payload)),
      status: payload => respond(runStatus("status", payload)),
      stop: payload => respond(runStatus("stop", payload)),
      runs: payload => respond(background.invoke("runs", payload)),
      latestRun: payload => respond(latestRun(payload)),
      compareRuns: payload => respond(compareRuns(payload)),
      nameRun: payload => respond(invoke("nameRun", startRequest(payload))),
      pin: payload => respond(changePin("pin", payload)),
      unpin: payload => respond(changePin("unpin", payload)),
      delete: payload => respond(invoke("delete", startRequest(payload))),
      runStorage: ({ file } = {}) => respond(file ? background.invoke("runStorage", { file }) : saved.list()),
      clearRuns: payload => respond(saved.clear(payload)),
      searchRunFolders: ({ directory }) => respond(saved.search(directory)),
      readRunFolderSearch: ({ id }) => respond(saved.readSearch(id)),
      stopRunFolderSearch: ({ id }) => respond(saved.stopSearch(id)),
      waveInfo: payload => respond(background.invoke("waveInfo", payload)),
      wave: payload => respond(wave(payload)),
      measure: payload => respond(background.invoke("measure", startRequest(payload))),
    },
    async dispose() {
      disposed = true;
      saved.dispose();
      sweeps.clear();
      acSweeps.clear();
      tuning.clear();
      steps.clear();
      runs.clear();
      await Promise.all([owner.dispose(), interactive.dispose(), background.dispose()]);
    },
  };
}
