import { formatSI } from "./parts.js";

// Editor decisions that do not draw anything, kept free of React so `node --test plugin`
// can check them against real core output.
export const GRID = 32;
export const SUGGEST_DISTANCE = 1.5 * GRID;
export const EMPTY_SELECTION = { parts: [], wires: [] };

export function ownsEditingKeys(target) {
  return target.isContentEditable || Boolean(target.closest?.("input, textarea, select, [role='menu']"));
}

export function clipboardShortcut(event) {
  if (ownsEditingKeys(event.target) || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return null;
  const key = event.key.toLowerCase();
  if (key === "c") return "copy";
  if (key === "v") return "paste";
  return null;
}

export async function pasteClipboard({ pending, systemText, localText }, applyPaste) {
  async function tryPaste(text) {
    if (!text) return false;
    try {
      await applyPaste(text);
      return true;
    } catch (failure) {
      if (failure.code !== "invalidFragment") throw failure;
      return false;
    }
  }

  if (pending) {
    await tryPaste(await pending);
    return;
  }
  if (await tryPaste(systemText)) return;
  if (localText !== systemText) await tryPaste(localText);
}

/** Apply the paper accent only to nets classified as signals by the core. */
export const SIGNAL_INK = "var(--id-color-accent-blue-paper)";

export function wireStyle(signalNets, netId) {
  return signalNets.includes(netId) ? { stroke: SIGNAL_INK, strokeWidth: 1.5 } : {};
}

/** A sheet differs from what was last saved, or from the blank/opened circuit it started as. */
export function isDirty(revision, savedRevision) {
  return revision !== savedRevision;
}

export function isDiskDirty(revision, { disk }) {
  return Boolean(disk && isDirty(revision, disk.revision));
}

export function diskChange(revision, storage, opened) {
  if (opened.unchanged || opened.diskRevision === storage.disk.diskRevision) return "unchanged";
  return isDiskDirty(revision, storage) ? "conflict" : "reload";
}

export function runBlockReason({ running, hasParts }) {
  if (running) return { label: null, detail: "실행 중입니다. 중지한 뒤 다시 실행할 수 있습니다." };
  return hasParts ? null : { label: "실행 불가 · 빈 회로", detail: "회로가 비어 있습니다." };
}

/** A layout can reorder segments after an edit. Match the selected wire by its geometry. */
export function selectedSegmentIndex(layout, selected) {
  if (!selected) return -1;
  return layout.segments.findIndex(segment => segment.netId === selected.netId
    && ["terminals", "from", "to"].every(key => segment[key].every((value, i) => value === selected[key][i])));
}

export function selectionBox(start, end) {
  return {
    min: start.map((value, axis) => Math.min(value, end[axis])),
    max: start.map((value, axis) => Math.max(value, end[axis])),
  };
}

/** Select symbols and orthogonal wire centerlines that touch the marquee. */
export function selectInBox(layout, box) {
  const touches = bounds => box.min.every((min, axis) => min <= bounds.max[axis] && bounds.min[axis] <= box.max[axis]);
  return {
    parts: layout.symbols.filter(symbol => touches(symbol.bounds)).map(symbol => symbol.id),
    wires: layout.segments.filter(wire => touches(selectionBox(wire.from, wire.to))),
  };
}

export function deleteSelection({ parts, wires }) {
  // Wire geometry comes from before the part deletions.
  return [
    ...wires.map(({ terminals, from, to }) => ({ op: "removeBranch", terminals, from, to })),
    ...parts.map(id => ({ op: "delete", id })),
  ];
}

/**
 * Closest terminal of another part for a part moved by offset. A suggestion only
 * attaches a free terminal: merging two existing nets is left to explicit clicks.
 * The core validates the connection when the candidate is accepted.
 */
export function nearestPair(layout, partId, [dx, dy] = [0, 0]) {
  const pins = Object.entries(layout.pins);
  let best = null;
  for (const [a, pin] of pins.filter(([, pin]) => pin.partId === partId)) {
    const from = [pin.at[0] + dx, pin.at[1] + dy];
    for (const [b, other] of pins) {
      if (other.partId === partId || (pin.netId !== null && other.netId !== null)) continue;
      const distance = Math.hypot(from[0] - other.at[0], from[1] - other.at[1]);
      if (distance <= SUGGEST_DISTANCE && (!best || distance < best.distance)) best = { a, b, from, to: other.at, distance };
    }
  }
  return best;
}

/** The core request for a typed part name; none when it names the part as it is. The core checks the name. */
export function renameOps(id, text) {
  const newId = text.trim();
  return newId === id ? [] : [{ op: "rename", id, newId }];
}

/** Selected IDs after an edit whose receipt renamed parts (`renamed` maps old ID → new ID). */
export function renamedIds(ids, renamed = {}) {
  return ids.map(id => Object.hasOwn(renamed, id) ? renamed[id] : id);
}

/** Undoing an edit gives its renamed parts their old IDs back. */
export function undoRenamed(receipt) {
  return Object.fromEntries(Object.entries(receipt.renamed ?? {}).map(([from, to]) => [to, from]));
}

/** The name field's reason for the core refusing a rename; other failures keep the core message. */
export function renameProblem(error) {
  const message = error?.message ?? "";
  const taken = /already in use: (\S+)/.exec(message);
  if (taken) return `${taken[1]}이(가) 이미 쓰는 이름입니다. 대소문자만 다른 이름도 쓸 수 없습니다.`;
  const length = /longer than (\d+)/.exec(message);
  if (length) return `${length[1]}자 이하로 입력하세요.`;
  if (/new ID is empty/.test(message)) return "이름을 입력하세요.";
  if (/invalid new ID/.test(message)) return "영문자로 시작하고 영문자·숫자·밑줄(_)만 쓸 수 있습니다.";
  return message || "이름을 바꾸지 못했습니다.";
}
export function sumParameterOps(id, key, value) {
  return [{ op: "setParameter", id, key, value }];
}

/** The text shown for a number-array parameter. The core parses what is typed back. */
export function arrayText(value) {
  return Array.isArray(value) ? value.join(", ") : "";
}

const INHERITS_CLOCK = new Set(["pi", "integrator"]);

/**
 * The clock parameter of a part. The core's `symbol.clock` names the key and
 * lists the modes and reference parts the sheet allows; this only shows them.
 */
export function clockProperty(part, symbol, inherited) {
  const choices = symbol?.clock;
  if (!choices) return null;
  return {
    key: choices.key,
    required: choices.required,
    modes: choices.modes,
    clock: part.parameters[choices.key] ?? null,
    inherited: INHERITS_CLOCK.has(part.type) ? inherited ?? { state: "unresolved" } : null,
  };
}

const TIMING_LABELS = {
  fixed: "고정 주파수",
  pwm: "PWM 주기에 맞춤",
  pwmSoc: "디지털 PWM의 SOC",
  pwmIsr: "디지털 PWM의 ISR",
};
// Positions within a PWM period are shown as one timing with a second list.
const POSITION_LABELS = {
  pwm: "주기 내 위치 지정",
  onCenter: "PWM 켜짐 구간 중앙",
  offCenter: "PWM 꺼짐 구간 중앙",
};
const REFERENCE_LABELS = { pwmSoc: "기준 디지털 PWM", pwmIsr: "기준 디지털 PWM" };

/** The timing list entry a clock mode belongs to. */
export function clockTiming(mode) {
  return mode in POSITION_LABELS ? "pwm" : mode;
}

export function clockOptions({ required, modes, inherited }) {
  const allowed = new Set(modes.map(({ mode }) => mode));
  const order = required ? ["fixed", "pwm", "pwmSoc", "pwmIsr"] : ["pwm", "fixed", "pwmSoc", "pwmIsr"];
  const options = order.filter(mode => allowed.has(mode)).map(mode => ({ value: mode, label: TIMING_LABELS[mode] }));
  return required ? options
    : [{ value: "default", label: inherited ? "입력 샘플링을 따름 (기본)" : "매 해석 스텝" }, ...options];
}

export function samplingPositions({ modes }) {
  return modes.filter(({ mode }) => mode in POSITION_LABELS)
    .map(({ mode }) => ({ value: mode, label: POSITION_LABELS[mode] }));
}

/** The parts the core allows `mode` to refer to. */
export function clockReferences({ modes }, mode) {
  return modes.find(entry => entry.mode === mode)?.references ?? [];
}

export function clockReferenceLabel(mode) {
  return REFERENCE_LABELS[mode] ?? "기준 PWM";
}

export function clockParameterOps(id, key, value) {
  return [{ op: "setParameter", id, key, value }];
}

export function initialClock(mode, current, references = []) {
  if (mode === "default") return null;
  if (mode === "fixed") return { mode, frequency_Hz: 100000, phase: 0 };
  // Keep the current reference when the new mode also allows it.
  const reference = references.includes(current?.pwm) ? current.pwm : references[0];
  return mode === "pwm" ? { mode, pwm: reference, position: current?.position ?? 0 }
    : { mode, pwm: reference };
}

function unitValue(value, unit) {
  const formatted = formatSI(value);
  return /[GMkmµnp]$/.test(formatted)
    ? `${formatted.slice(0, -1)} ${formatted.at(-1)}${unit}`
    : `${formatted} ${unit}`;
}

function clockDescription(clock) {
  switch (clock.mode) {
    case "fixed": return `고정 ${unitValue(clock.frequency_Hz, "Hz")} · 위상 ${clock.phase}`;
    case "pwm": return `${clock.pwm} 위치 ${clock.position}`;
    case "onCenter": return `${clock.pwm} 켜짐 구간 중앙`;
    case "offCenter": return `${clock.pwm} 꺼짐 구간 중앙`;
    case "pwmSoc": return `${clock.pwm} SOC`;
    case "pwmIsr": return `${clock.pwm} ISR`;
  }
}

export function inheritedClockText(inherited) {
  switch (inherited.state) {
    case "continuous": return "현재: 매 해석 스텝";
    case "sampled": return `현재: ${clockDescription(inherited.clock)}`;
    case "conflict":
      return `${inherited.clocks.map(clockDescription).join(" / ")} · 입력 샘플링 시점이 서로 다릅니다. 갱신 시점을 지정하세요.`;
    default: return "따를 샘플링 시점을 확인할 수 없습니다. 신호 연결을 확인하세요.";
  }
}

export function integrationStepText(step) {
  if (!step || !(step.applied_s < step.requested_s)) return null;
  const requested = unitValue(step.requested_s, "s");
  const applied = unitValue(step.applied_s, "s");
  const frequency = step.limitingFrequency_Hz && unitValue(step.limitingFrequency_Hz, "Hz");
  const limit = [step.limitingPartId, frequency].filter(Boolean).join(" ");
  return [`요청 ${requested} / 적용 ${applied}`, limit, step.reason].filter(Boolean).join(" — ");
}

const PREVIEW_SOURCES = new Set(["constant", "step", "ramp", "dc", "sine", "pwm", "timedSwitch"]);

export function sourcePreviewRequest(document, partId) {
  return PREVIEW_SOURCES.has(document.parts[partId]?.type) ? { document, partId } : null;
}

// Window notifications (`ui.Notifications`, SDK 0.23.0). The center hides a dismissed card
// while its ID stays listed, so an ID is reused only to update the same cause.

/** The text a card shows for a core or Host failure; never empty. */
export function failureText(failure) {
  const message = failure?.message || "알 수 없는 오류가 발생했습니다.";
  const diagnostic = [failure?.code, failure?.targetId, message].filter(Boolean).join(": ");
  return failure?.hint ? `${diagnostic} — ${failure.hint}` : diagnostic;
}

/**
 * The one error card of a slot: a different message replaces the previous card under a new ID
 * (`<kind>:<seq>`), the same message keeps the card (repeated polling or redraw failures stay
 * dismissed), and an empty message clears it.
 */
export function errorNotice(previous, kind, seq, message) {
  if (!message) return null;
  if (previous?.message === message) return previous;
  return { id: `${kind}:${seq}`, message, severity: "error" };
}

/** A run started with unpaired net labels warns once for that run; the run still goes ahead. */
export function startNotice(runId, labelWarnings) {
  if (!labelWarnings?.length) return null;
  const labels = labelWarnings.map(({ partId, text }) => `${text} (${partId})`).join(", ");
  return { id: `start:${runId}`, message: `짝 없는 네트 라벨 ${labelWarnings.length}개가 있는 채로 실행합니다: ${labels}`, severity: "warning" };
}

/** Cards of the editor: its error, then the shown run's start warning and failure (one each per run). */
export function editorNotices(error, run, start) {
  const failed = run?.state === "failed" && run.error
    ? { id: `fail:${run.runId}`, message: `실행 실패 — ${failureText(run.error)}`, severity: "error" } : null;
  return [error, run && start?.id === `start:${run.runId}` ? start : null, failed].filter(Boolean);
}

// Folded library groups and hidden panels are screen state. They live in the plugin's
// Host storage (the `storage` prop of a Litzio screen), never in the circuit file.
export const VIEW_KEY = "editorView";
export const DEFAULT_VIEW = Object.freeze({ libraryOpen: true, propertiesOpen: true, collapsedGroups: Object.freeze([]) });
const MAX_COLLAPSED = 64;

/** A stored view with every missing or malformed field replaced by its default. */
export function viewSettings(stored) {
  const value = stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {};
  const flag = name => typeof value[name] === "boolean" ? value[name] : DEFAULT_VIEW[name];
  const collapsed = Array.isArray(value.collapsedGroups) ? value.collapsedGroups.filter(id => typeof id === "string") : [];
  return {
    libraryOpen: flag("libraryOpen"),
    propertiesOpen: flag("propertiesOpen"),
    collapsedGroups: [...new Set(collapsed)].slice(0, MAX_COLLAPSED),
  };
}

/**
 * Reads and writes the view through the Host storage. A Host without storage or a failed
 * call never throws: `load` answers null (keep the defaults) and `save` answers false.
 * Saves run in order so the last change is the one that stays.
 */
export function viewStore(storage, key = VIEW_KEY, settings = viewSettings) {
  let tail = Promise.resolve();
  return {
    async load() {
      try {
        const stored = await storage.get(key);
        return stored === undefined || stored === null ? null : settings(stored);
      } catch {
        return null;
      }
    },
    save(view) {
      tail = tail.then(() => storage.set(key, settings(view))).then(() => true, () => false);
      return tail;
    },
  };
}

/**
 * The view of one open editor. The remembered view is applied only while the user has not
 * started working: `restore` answers null once `touch` or `change` ran, however late the
 * storage replies, so a late reply never closes a panel under a field being typed in.
 */
export function viewSession(storage) {
  const store = viewStore(storage);
  let view = DEFAULT_VIEW;
  let touched = false;
  return {
    get view() { return view; },
    /** The user pressed a pointer or key in the editor. */
    touch() { touched = true; },
    /** The stored view to show, or null when there is none or the user already works with this one. */
    async restore() {
      const stored = await store.load();
      if (!stored || touched) return null;
      view = stored;
      return view;
    },
    /** A panel or folding change by the user: shown at once and saved. */
    change(update) {
      touched = true;
      view = { ...view, ...update(view) };
      store.save(view);
      return view;
    },
  };
}

/**
 * Library groups as shown: the core's categories (already filtered by the search) with an
 * `open` flag. A search opens every group that has a match and leaves the folding untouched.
 */
export function libraryGroups(categories, collapsedGroups, query = "") {
  const searching = Boolean(query.trim());
  return categories.map(group => ({ ...group, open: searching || !collapsedGroups.includes(group.id) }));
}

export function toggleGroup(collapsedGroups, id) {
  return collapsedGroups.includes(id) ? collapsedGroups.filter(other => other !== id) : [...collapsedGroups, id];
}

/** Fold every group while any is open; unfold all once every group is folded. */
export function toggleAllGroups(categories, collapsedGroups) {
  const ids = categories.map(group => group.id);
  return ids.every(id => collapsedGroups.includes(id)) ? [] : ids;
}

export const PANEL_SHORTCUTS = { library: "Ctrl+[", properties: "Ctrl+]" };

/**
 * Ctrl+[ and Ctrl+] toggle the left and right panels, also while a field has focus.
 * Only Ctrl: Cmd+[ and Cmd+] are the browser's Back and Forward on macOS.
 */
export function panelShortcut(event) {
  if (!event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return null;
  if (event.key === "[") return "library";
  if (event.key === "]") return "properties";
  return null;
}

// The circuit and the waveforms are separate Litzio screens (SDK 0.34.0 `screens`), so
// they can sit side by side or in different windows. The screens share no memory: the
// circuit screen stores a pointer to the last result in the plugin storage and signals
// it over the screen `channel`; the waveform screen reads the data from the core.
export const WAVEFORM_SCREEN = "waveform";
export const RESULT_KEY = "lastResult";
/** File action IDs of the manifest. Litzio hands both to the circuit screen (`main`). */
export const FILE_ACTIONS = { circuit: "open-circuit", waveform: "open-waveform" };

const text = value => typeof value === "string" && value.length > 0;

/** A core operation through the plugin invoke channel; a refusal is thrown with the core's code and hint. */
export function coreCall(invoke) {
  return async function call(operation, input = {}) {
    const response = await invoke(operation, input);
    if (response?.ok !== true) {
      const error = new Error(response?.error?.message ?? "LitzSim core did not complete the request.");
      error.code = response?.error?.code;
      error.targetId = response?.error?.targetId;
      error.hint = response?.error?.hint;
      throw error;
    }
    return response;
  };
}

export function fileName(file) {
  return file.split(/[\\/]/).at(-1);
}

/** One key for the spellings of a file on this PC: slashes and letter case do not tell Windows paths apart. */
export function fileKey(file) {
  return file.replaceAll("\\", "/").toLowerCase();
}

export function sameFile(a, b) {
  return text(a) && text(b) && fileKey(a) === fileKey(b);
}

/**
 * What a result signal or the stored last result points at: a run of a circuit file
 * (`file`, `runId`) or a waveform file (`waveFile`). Null for anything else. `at` is
 * when a circuit screen published it (ms); of two results the later one is the newer.
 */
export function resultPointer(value) {
  if (!value || typeof value !== "object") return null;
  const at = Number.isFinite(value.at) && value.at > 0 ? { at: value.at } : {};
  if (text(value.waveFile)) return { waveFile: value.waveFile, ...at };
  return text(value.file) && text(value.runId) ? { file: value.file, runId: value.runId, ...at } : null;
}

const publishedAt = result => result?.at ?? 0;

/** Whether two results point at the same run or waveform file, whenever they were published. */
export function sameResult(a, b) {
  return Boolean(a && b) && (a.waveFile !== undefined ? a.waveFile === b.waveFile
    : b.waveFile === undefined && a.runId === b.runId && sameFile(a.file, b.file));
}

/** The circuit screen's signal for a polled run, or null when there is nothing to say. */
export function runSignal(file, run) {
  if (!text(file) || !text(run?.runId)) return null;
  if (run.state === "completed") return { type: "result", file, runId: run.runId };
  const timed = Number.isFinite(run.simulatedTime) && run.stopTime > 0;
  return {
    type: "progress", file, runId: run.runId, state: run.state,
    progress: timed ? Math.min(1, Math.max(0, run.simulatedTime / run.stopTime)) : null,
  };
}

/** The working revision of the circuit a screen edits; the waveform screen marks older results with it. */
export function circuitSignal(file, revision) {
  return text(file) && text(revision) ? { type: "circuit", file, revision } : null;
}

/**
 * A waveform screen that just opened asks the circuit screens to repeat their state:
 * the circuit's revision, an active run, and the result each published last (a result
 * signal marked `replay`).
 */
export const HELLO_SIGNAL = Object.freeze({ type: "hello" });

const RUN_STATES = ["running", "stopping", "completed", "canceled", "failed"];

/** A channel message as one of the signals above, or null: other screens' messages are data, not trusted. */
export function readSignal(message) {
  if (!message || typeof message !== "object") return null;
  switch (message.type) {
    case "hello": return HELLO_SIGNAL;
    case "result": {
      const result = resultPointer(message);
      return result && { type: "result", ...result, ...(message.replay === true ? { replay: true } : {}) };
    }
    case "circuit": return circuitSignal(message.file, message.revision);
    case "progress": {
      if (!text(message.file) || !text(message.runId) || !RUN_STATES.includes(message.state)) return null;
      const progress = Number.isFinite(message.progress) ? Math.min(1, Math.max(0, message.progress)) : null;
      return { type: "progress", file: message.file, runId: message.runId, state: message.state, progress };
    }
    default: return null;
  }
}

/** Posts a signal to the other screens. A Host without the channel or a refused message never throws. */
export function postSignal(channel, signal) {
  try {
    if (!signal || typeof channel?.post !== "function") return false;
    channel.post(signal);
    return true;
  } catch {
    return false;
  }
}

/** How long a result waits for the storage to answer before the open screens are signalled anyway. */
export const PUBLISH_WAIT_MS = 5000;

// The last publication for each storage: its write and its signal. The next one follows both.
const publishing = new WeakMap();
const IDLE = { written: Promise.resolve(), signalled: Promise.resolve() };

/**
 * The circuit screen's side of a result: remember it for waveform screens that open
 * later (the channel does not replay), then signal the ones that are open now. The
 * signal waits for the storage write to end: a waveform screen that mounts in between
 * hears no earlier signal and would read the result before this one, so it must still
 * be subscribed when this one is signalled.
 *
 * Results are written and signalled in the order they were published. A write starts
 * only when the one before it has ended, however long that takes: the Host applies
 * writes as they arrive, so a newer write sent past a slow one would be replaced by it.
 * Only the signal stops waiting after `PUBLISH_WAIT_MS` (counted from the publication),
 * so a storage that fails or does not answer keeps no open screen from the result, and
 * a failed channel does not stop the write. Resolves, once signalled, to whether the
 * result was stored by then.
 */
export function publishResult({ storage, channel }, pointer, wait = PUBLISH_WAIT_MS) {
  const result = resultPointer(pointer);
  if (!result) return Promise.resolve(false);
  const queue = storage !== null && typeof storage === "object" ? storage : null;
  const earlier = (queue && publishing.get(queue)) || IDLE;
  const written = earlier.written.then(() => storage.set(RESULT_KEY, result)).then(() => true, () => false);
  let timer;
  const late = new Promise(resolve => { timer = setTimeout(resolve, wait, false); });
  const signalled = earlier.signalled.then(() => Promise.race([written, late])).then(stored => {
    clearTimeout(timer);
    postSignal(channel, { type: "result", ...result });
    return stored;
  });
  if (queue) publishing.set(queue, { written, signalled });
  return signalled;
}

/**
 * What one circuit screen tells the waveform screens about results. It keeps the result
 * it published last in memory, because the channel replays nothing and the storage may
 * lag behind or not answer: a waveform screen that mounts asks, and `replay` answers.
 */
export function resultPublisher(adapter, wait = PUBLISH_WAIT_MS) {
  let reported = null;
  let last = null;
  function publish(pointer) {
    const result = resultPointer(pointer);
    if (!result) return Promise.resolve(false);
    last = { ...result, at: Math.max(Date.now(), publishedAt(last) + 1) };
    return publishResult(adapter, last, wait);
  }
  return {
    /** A result to show now: a completed run, or a waveform file the user opened. */
    publish,
    /** A polled state of the run: every state goes to the open screens, a completed run is published once. */
    report(file, run) {
      const signal = runSignal(file, run);
      if (!signal) return Promise.resolve(false);
      if (signal.type !== "result") return Promise.resolve(postSignal(adapter.channel, signal));
      // A run ID is unique only in its circuit's folder, so the circuit file is part of what was published.
      if (sameResult(reported, signal)) return Promise.resolve(false);
      reported = resultPointer(signal);
      return publish(signal);
    },
    /** The answer to a waveform screen that just mounted. */
    replay: () => postSignal(adapter.channel, last && { type: "result", ...last, replay: true }),
  };
}

/** How long a mounting waveform screen lets the circuit screens answer before it shows the stored result. */
export const REPLAY_WAIT_MS = 200;

function compareResultKeys(a, b) {
  return a[0] - b[0] || a[1] - b[1] || (a[2] > b[2]) - (a[2] < b[2]);
}

/**
 * Start restore before sending hello. The initial window collects signals and the
 * stored pointer, then shows only the greatest candidate. A late storage reply goes
 * through the same comparison as a late signal. The timer also ends the window if
 * storage never answers.
 *
 * Publication time sorts first. At the same time a live file open expresses user
 * intent, and the saved pointer breaks ties between circuit results. With neither,
 * the pointer's identity orders equal-time results independently of delivery order.
 */
export function resultSession(storage, onAccepted) {
  let shown = null;
  let initial = null;
  let opens = 0;
  let legacyOrder = 0;

  function accept(candidate) {
    if (!candidate || (shown && compareResultKeys(candidate.key, shown.key) <= 0)) return null;
    const { pointer, opened } = candidate;
    const repeated = pointer.at !== undefined && pointer.at === shown?.pointer.at && sameResult(pointer, shown.pointer);
    shown = candidate;
    if (repeated) return null;
    opens += 1;
    onAccepted?.(pointer, opens, opened);
    return pointer;
  }

  function offer(value, source) {
    const pointer = resultPointer(value);
    if (!pointer) return null;
    const live = source === "live";
    const opened = live && pointer.waveFile !== undefined;
    // Unstamped live messages predate publication clocks and keep their arrival
    // order among unstamped results, including repeated opens of the same file.
    const priority = live && pointer.at === undefined ? 3 + ++legacyOrder : opened ? 3 : source === "storage" ? 2 : 1;
    const identity = JSON.stringify(pointer.waveFile !== undefined ? [pointer.waveFile] : [fileKey(pointer.file), pointer.runId]);
    const candidate = { key: [publishedAt(pointer), priority, identity], pointer, opened };
    if (!initial) return accept(candidate);
    if (!initial.best || compareResultKeys(candidate.key, initial.best.key) > 0) initial.best = candidate;
    return null;
  }

  async function readStored() {
    try {
      return await storage.get(RESULT_KEY);
    } catch {
      return null;
    }
  }

  return {
    get result() { return shown?.pointer ?? null; },
    get opens() { return opens; },
    receive(signal) {
      return offer(signal, signal?.replay === true ? "replay" : "live");
    },
    async restore(wait = REPLAY_WAIT_MS) {
      const window = { best: null };
      initial = window;
      void readStored().then(stored => offer(stored, "storage"));
      await new Promise(resolve => setTimeout(resolve, wait));
      initial = null;
      return accept(window.best);
    },
  };
}

/**
 * What a `fileOpen` prop asks of the circuit screen, once per `request`: open the
 * circuit, or show the waveform file on the waveform screen. Litzio repeats the same
 * `request` only when it remounts the screen, which starts with nothing handled.
 */
export function fileOpenRequest(fileOpen, handled) {
  if (!fileOpen || !Number.isFinite(fileOpen.request) || fileOpen.request === handled || !text(fileOpen.path)) return null;
  if (fileOpen.actionId === FILE_ACTIONS.circuit) return { kind: "circuit", path: fileOpen.path };
  if (fileOpen.actionId === FILE_ACTIONS.waveform) return { kind: "waveform", path: fileOpen.path };
  return null;
}

/**
 * The run state a waveform screen keeps when a result is signalled. The result of the
 * reported run ends its progress, and so does a waveform file the user opened. The
 * result of another run does not: it may be signalled late, after a newer run of the
 * circuit screen already started or failed.
 */
export function progressAfterResult(progress, signal, opened = signal?.replay !== true) {
  const result = resultPointer(signal);
  if (!progress || !result) return progress;
  return (result.waveFile !== undefined ? opened : sameResult(result, progress)) ? null : progress;
}

/** A run that last reported `running` this long ago lost its circuit screen; stop showing progress. */
export const PROGRESS_EXPIRES_MS = 3000;

/**
 * The waveform header's run state: progress of an active run, a failure, and whether
 * the shown result is older than the circuit as it is now (`circuitRevision` is the
 * working revision of the result's circuit, or null when nobody knows it).
 */
export function resultStatus({ run, circuitRevision, progress, now }) {
  const status = [];
  const active = progress && ["running", "stopping"].includes(progress.state) && now - progress.at < PROGRESS_EXPIRES_MS;
  if (active) {
    status.push({ tone: "progress", label: progress.state === "stopping" ? "중지하는 중"
      : progress.progress === null ? "실행 중" : `실행 중 ${Math.round(progress.progress * 100)}%` });
  } else if (progress?.state === "failed") status.push({ tone: "error", label: "실행 실패 · 이전 결과 표시" });
  if (run && text(run.revision) && text(circuitRevision) && run.revision !== circuitRevision) {
    status.push({ tone: "warning", label: "이전 결과 · 회로가 바뀜" });
  }
  return status;
}

// Graphs, their signals and axes, the time range and the cursors of the waveform screen
// are screen state. They are remembered in the plugin storage because Litzio mounts the
// screen anew when it moves to another window, and a waveform window is set up once.
export const WAVE_VIEW_KEY = "waveformView";
const MAX_GRAPHS = 16;
const MAX_SIGNALS = 32;

const numberOrNull = value => (Number.isFinite(value) ? value : null);
const range = value => (Array.isArray(value) && value.length === 2 && value.every(Number.isFinite) && value[0] < value[1]
  ? [value[0], value[1]] : null);

function waveAxis(stored) {
  const value = stored && typeof stored === "object" ? stored : {};
  const [min, max] = [numberOrNull(value.min), numberOrNull(value.max)];
  const manual = value.auto === false && min !== null && max !== null && min < max;
  return { auto: !manual, min: manual ? min : null, max: manual ? max : null, step: value.step > 0 && Number.isFinite(value.step) ? value.step : null };
}

/** A stored waveform view with every missing or malformed part dropped or replaced by its default. */
export function waveViewSettings(stored) {
  const value = stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {};
  const graphs = (Array.isArray(value.graphs) ? value.graphs : []).filter(graph => graph && typeof graph === "object")
    .slice(0, MAX_GRAPHS).map(graph => {
      const names = new Set();
      const signals = (Array.isArray(graph.signals) ? graph.signals : []).filter(signal => {
        if (!signal || !text(signal.name) || names.has(signal.name)) return false;
        names.add(signal.name);
        return true;
      }).slice(0, MAX_SIGNALS).map(signal => ({
        name: signal.name, unit: typeof signal.unit === "string" ? signal.unit : "", axis: signal.axis === "right" ? "right" : "left",
      }));
      const settings = graph.settings && typeof graph.settings === "object" ? graph.settings : {};
      return {
        signals,
        settings: { major: settings.major !== false, minor: settings.minor === true, left: waveAxis(settings.left), right: waveAxis(settings.right) },
      };
    });
  const [view, full, cursor] = [range(value.view), range(value.full), Array.isArray(value.cursor) && value.cursor.length === 2
    && value.cursor.every(Number.isFinite) ? [...value.cursor] : null];
  return {
    graphs,
    // The time range is kept together with the whole range it was chosen in (see `keepView`).
    view: view && full ? view : null,
    full: view && full ? full : null,
    timeStep: value.timeStep > 0 && Number.isFinite(value.timeStep) ? value.timeStep : null,
    cursorsOn: value.cursorsOn === true && cursor !== null,
    cursor,
  };
}

/**
 * The remembered view of one waveform screen, with the editor's rule for late replies:
 * `restore` answers null once the user touched the screen or a change was saved.
 */
export function waveViewSession(storage) {
  const store = viewStore(storage, WAVE_VIEW_KEY, waveViewSettings);
  let touched = false;
  return {
    touch() { touched = true; },
    async restore() {
      const stored = await store.load();
      return stored && !touched ? stored : null;
    },
    save(view) {
      touched = true;
      return store.save(view);
    },
  };
}
