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

/** Select symbols and drawn wire centerlines that touch the marquee. */
export function selectInBox(layout, box) {
  const touches = bounds => box.min.every((min, axis) => min <= bounds.max[axis] && bounds.min[axis] <= box.max[axis]);
  return {
    parts: layout.symbols.filter(symbol => touches(symbol.bounds)).map(symbol => symbol.id),
    wires: layout.segments.filter(wire => wireShape(wire, layout.jumps).some(({ line, arc }) =>
      line ? touches(selectionBox(...line)) : arcTouchesBox(arc, box))),
  };
}

function arcTouchesBox({ center: [x, y], radius }, { min, max }) {
  // Clip the box to the upper half-plane. It touches the arc if the circle's radius
  // lies between the minimum and maximum distances from the center to the clipped box.
  if (min[1] > y) return false;
  const top = min[1] - y;
  const bottom = Math.min(max[1] - y, 0);
  const left = min[0] - x;
  const right = max[0] - x;
  const nearest = Math.hypot(clamp(0, left, right), bottom);
  const farthest = Math.hypot(Math.max(Math.abs(left), Math.abs(right)), top);
  return nearest <= radius && radius <= farthest;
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

// Drawing a wire (docs/design-rules.md, 배선 그리기). The screen only finds what is under
// the pointer; the core's `connect` decides whether and how the two nets join.
export const SNAP_DISTANCE = GRID / 2;
/** Half the width of the transparent wire hit stroke in schematic.jsx. */
export const WIRE_HIT = 6;
/** A wire stays reachable when zoomed out: never less than this many screen pixels. */
export const WIRE_HIT_PX = 5;

/**
 * The pieces a wire is drawn with (schematic.jsx draws exactly these): straight runs, and on a
 * horizontal wire an upper half circle over each crossing the core reported as its jump. Under a
 * jump nothing of this wire is drawn, so nothing there can be picked as this wire.
 */
export function wireShape(segment, jumps) {
  const [[x1, y1], [x2, y2]] = [segment.from, segment.to];
  if (y1 !== y2) return [{ line: [segment.from, segment.to] }];
  const [low, high] = [Math.min(x1, x2), Math.max(x1, x2)];
  const hops = jumps.filter(({ at: [x, y], horizontalNetId }) => horizontalNetId === segment.netId && y === y1 && x > low && x < high)
    .sort((a, b) => a.at[0] - b.at[0]);
  const pieces = [];
  let x = low;
  for (const { at: [center], radius } of hops) {
    pieces.push({ line: [[x, y1], [center - radius, y1]] }, { arc: { center: [center, y1], radius } });
    x = center + radius;
  }
  pieces.push({ line: [[x, y1], [high, y1]] });
  return pieces;
}

/** SVG path data of `wireShape`. */
export function wirePath(segment, jumps) {
  const pieces = wireShape(segment, jumps);
  let path = `M${pieces[0].line[0][0]} ${pieces[0].line[0][1]}`;
  for (const { line, arc } of pieces) {
    if (line) path += `L${line[1][0]} ${line[1][1]}`;
    else path += `A${arc.radius} ${arc.radius} 0 0 1 ${arc.center[0] + arc.radius} ${arc.center[1]}`;
  }
  return path;
}

const clamp = (value, a, b) => Math.min(Math.max(a, b), Math.max(Math.min(a, b), value));

/**
 * The drawn point of a wire nearest to `at` and its distance. On a straight run the point is the
 * nearest grid point of that run, for showing where the wire is grabbed or joined.
 */
function nearestOnWire(segment, jumps, at) {
  let best = null;
  for (const { line, arc } of wireShape(segment, jumps)) {
    let closest;
    let point;
    if (line) {
      const [from, to] = line;
      closest = [0, 1].map(axis => clamp(at[axis], from[axis], to[axis]));
      point = [0, 1].map(axis => clamp(Math.round(at[axis] / GRID) * GRID, from[axis], to[axis]));
    } else {
      const { center: [cx, cy], radius } = arc;
      const length = Math.hypot(at[0] - cx, at[1] - cy);
      // Below the center line the nearest point of the upper half circle is one of its ends.
      closest = at[1] <= cy && length > 0
        ? [cx + (at[0] - cx) * radius / length, cy + (at[1] - cy) * radius / length]
        : [at[0] < cx ? cx - radius : cx + radius, cy];
      point = closest;
    }
    const distance = Math.hypot(at[0] - closest[0], at[1] - closest[1]);
    if (!best || distance < best.distance) best = { distance, point };
  }
  return best;
}

/** Where a wire starts when it is pulled out of an existing wire at `at`. */
export function wireSource(layout, { pin }, at, zoom = 1) {
  if (pin !== undefined) {
    const { netId, at: point } = layout.pins[pin];
    return { pin, terminal: pin, netId, at: point };
  }
  return drawnWireAt(layout, at, zoom);
}

/** Resolve a press or hover to a branch for selection, and to a net for drawing. */
export function wireSelectionAt(layout, at, zoom = 1) {
  const source = drawnWireAt(layout, at, zoom);
  const wire = source?.branchTie ? undefined : layout.segments[source?.segment];
  return { wire, source };
}

/**
 * What a wire from `source` would join if released at `at`: the closest terminal within half a
 * grid, else the drawn wire nearest to the pointer within reach (`zoom` is screen pixels per scene
 * unit). Terminals of the source's own net are skipped, and pointing at the source's own wire joins
 * nothing, since joining them changes nothing. Where wires of two nets are drawn equally near
 * (within a screen pixel), the place is `ambiguous` and nothing is joined. A wire target names one
 * of its `terminals`; both belong to its net.
 */
export function wireTarget(layout, at, source, zoom = 1) {
  const ownNet = netId => source.netId !== null && netId === source.netId;
  let best = null;
  for (const [id, pin] of Object.entries(layout.pins)) {
    if (id === source.pin || ownNet(pin.netId)) continue;
    const distance = Math.hypot(at[0] - pin.at[0], at[1] - pin.at[1]);
    if (distance <= SNAP_DISTANCE && (!best || distance < best.distance || (distance === best.distance && id < best.pin))) {
      best = { key: `pin ${id}`, pin: id, terminal: id, netId: pin.netId, at: pin.at, distance };
    }
  }
  if (best) return best;
  const wire = drawnWireAt(layout, at, zoom);
  return wire && !wire.ambiguous && ownNet(wire.netId) ? null : wire;
}

function drawnWireAt(layout, at, zoom) {
  const reach = Math.max(WIRE_HIT, WIRE_HIT_PX / zoom);
  const tie = 1 / zoom;
  const near = new Map();
  layout.segments.forEach((wire, segment) => {
    const { distance, point } = nearestOnWire(wire, layout.jumps, at);
    if (distance > reach) return;
    const known = near.get(wire.netId);
    if (!known || distance < known.distance) {
      near.set(wire.netId, {
        key: `wire ${segment}`, segment, terminal: wire.terminals[0], netId: wire.netId, at: point, distance,
        branchTie: known !== undefined && known.distance - distance <= tie,
      });
    } else if (distance - known.distance <= tie) {
      known.branchTie = true;
    }
  });
  const [first, second] = [...near.values()].sort((a, b) => a.distance - b.distance);
  if (!first) return null;
  if (second && second.distance - first.distance <= tie) {
    const nets = [first.netId, second.netId].sort();
    return { key: `ambiguous ${nets}`, ambiguous: true, nets, at: [at[0], at[1]] };
  }
  return first;
}

/** The one edit a finished wire sends; the source net keeps its name, as with two clicked terminals. */
export function connectOp(source, target) {
  return { op: "connect", a: source.terminal, b: target.terminal };
}

/**
 * Ask the core about a connection before the wire is released. `apply` sends the ops against
 * the shown document and throws the core failure; its result is never kept except for showing
 * how the core would draw the joined net (`wires` as path data, `junctions`): its branch point can
 * differ from where the wire is released.
 */
export async function checkConnection(apply, op) {
  try {
    const { receipt, layout } = await apply([op]);
    const net = layout.pins[op.a].netId;
    return {
      ok: true,
      shortedSources: receipt.shortedSources,
      wires: layout.segments.filter(wire => wire.netId === net).map(wire => wirePath(wire, layout.jumps)),
      junctions: layout.junctions.filter(junction => junction.netId === net).map(junction => junction.at),
    };
  } catch (failure) {
    return { ok: false, message: failureText(failure) };
  }
}

const wireEndName = end => end.pin ?? `${end.netId} 배선`;

/** Why a wire is not joined where two nets' wires are drawn on the same spot. */
export function ambiguousText({ nets }) {
  return `${nets.join(", ")} 배선이 같은 자리에 있어 이을 배선을 정할 수 없습니다. 한 배선 위에 놓으세요.`;
}

/** Status-bar text while a wire is drawn; `check` is the core's answer for the current target. */
export function wireHint({ source, target, mode }, check) {
  const from = wireEndName(source);
  if (!target) return `${from}에서 이을 단자나 배선을 ${mode === "click" ? "누르세요" : "향해 끌어 놓으세요"} · Esc 취소`;
  if (target.ambiguous) return `연결할 수 없음 · ${ambiguousText(target)}`;
  const pair = `${from} ↔ ${wireEndName(target)}`;
  if (!check) return `${pair} · 연결 확인 중`;
  if (!check.ok) return `연결할 수 없음 · ${check.message}`;
  const shorted = check.shortedSources.length ? ` · ${check.shortedSources.join(", ")} 단락 확인` : "";
  return `${mode === "click" ? "누르면" : "놓으면"} ${pair} 연결${shorted}`;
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
export function viewStore(storage) {
  let tail = Promise.resolve();
  return {
    async load() {
      try {
        const stored = await storage.get(VIEW_KEY);
        return stored === undefined || stored === null ? null : viewSettings(stored);
      } catch {
        return null;
      }
    },
    save(view) {
      tail = tail.then(() => storage.set(VIEW_KEY, viewSettings(view))).then(() => true, () => false);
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
