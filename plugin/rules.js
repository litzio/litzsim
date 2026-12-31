import { INTERVAL_LABELS, formatSI, parseSI, scalarInput } from "./parts.js";
import { chooseWaveformRun, keepSignals, keepView, plotSignalLabel, renamePlotSignal, restoreTraceColors } from "./plot.js";
import { activeRun, RUN_POLL_MS } from "./run-progress.js";
import { definitionUseLabel, ownEntry } from "./subcircuits.js";
import { clockTargetName } from "./clock-inputs.js";

// Editor decisions that do not draw anything, kept free of React so `node --test plugin`
// can check them against real core output.
export const GRID = 32;
export const SUGGEST_DISTANCE = 1.5 * GRID;
export const EMPTY_SELECTION = { parts: [], wires: [] };

export const PART_STATE_LABELS = { active: "활성", disabled: "비활성", bypassed: "통과" };

export function recordingExclusionText(state) {
  if (state === "disabled") return "비활성 · 실행에서 제외";
  if (state === "bypassed") return "통과 · 자체 출력 제외";
  return null;
}

export function partStateActions(parts, ids, catalog, busy, edit) {
  const selected = ids.filter(id => ownEntry(parts, id));
  if (!selected.length) return [];
  const prefix = selected.length > 1 ? "선택 소자 " : "";
  const unsupported = catalog && selected.filter(id => !ownEntry(catalog, parts[id].type)?.bypass);
  const cannotBypass = unsupported?.length > 0;
  const disabledReason = !catalog ? "통과 지원 여부를 불러오는 중입니다." : cannotBypass
    ? prefix ? `통과 미지원 소자 · ${unsupported.join(", ")}`
      : ["capacitor", "dc", "dcCurrent", "sine", "signalVoltage", "signalCurrent"].includes(parts[unsupported[0]].type)
        ? "커패시터와 전원은 비활성을 쓰세요." : "이 소자는 통과를 지원하지 않습니다."
    : undefined;
  const action = (id, label, state, reason) => ({ id, label: prefix + label, icon: null, group: "state",
    visible: selected.some(id => (parts[id].state ?? null) !== state), disabled: busy || Boolean(reason),
    disabledReason: reason,
    run: () => edit(selected.filter(id => (parts[id].state ?? null) !== state)
      .map(id => ({ op: "setState", id, state }))),
  });
  return [action("disable-state", "비활성 (Ctrl+D)", "disabled"),
    action("bypass-state", "통과", "bypassed", disabledReason),
    action("restore-state", "활성으로 되돌리기 (Ctrl+E)", null)];
}

export function partStateShortcut(event, actions) {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.repeat) return;
  const key = event.key.toLowerCase();
  const id = key === "d" ? "disable-state" : key === "e" ? "restore-state" : null;
  if (id) return actions.find(action => action.id === id && action.visible && !action.disabled);
}

export const RECORDING_VIEW_SHORTCUT = "Ctrl+;";
export const NAME_VIEW_SHORTCUT = "Ctrl+Shift+;";
export const VALUE_VIEW_SHORTCUT = "Ctrl+Shift+'";
export const RECORDING_QUANTITIES = {
  voltage: { label: "전압", tag: "V" },
  current: { label: "전류", tag: "I" },
  output: { label: "출력", tag: "OUT" },
};

export function recordedParts({ document, layout }) {
  const configurable = [];
  const meters = [];
  for (const { id, type, recordable = [], alwaysRecorded } of layout.symbols) {
    if (alwaysRecorded) {
      meters.push({ id, type, tag: "계측" });
      continue;
    }
    const record = ownEntry(document.parts, id)?.record;
    const quantities = Object.keys(RECORDING_QUANTITIES)
      .filter(quantity => recordable.includes(quantity) && record?.[quantity] === true);
    if (quantities.length) {
      configurable.push({ id, quantities, tag: quantities.map(quantity => RECORDING_QUANTITIES[quantity].tag).join("·") });
    }
  }
  return { configurable, meters };
}

function recordingQuantities(parts, { id, recordable = [] }) {
  const record = ownEntry(parts, id)?.record;
  return Object.entries(RECORDING_QUANTITIES)
    .filter(([key]) => recordable.includes(key))
    .map(([key, { label }]) => ({ key, label, enabled: record?.[key] === true }));
}

export function recordingActions({ document, layout }, id, busy, edit) {
  const symbol = id && layout.symbols.find(item => item.id === id);
  if (!symbol || symbol.alwaysRecorded) return [];
  const children = recordingQuantities(document.parts, symbol).map(({ key, label, enabled }) => ({
    id: `record-${key}`, label, icon: null, checked: enabled, disabled: busy,
    run: () => edit([{ op: "setRecording", id, quantity: key, enabled: !enabled }]),
  }));
  return children.length ? [{ id: "record", label: "기록", icon: null, group: "record", children }] : [];
}

/** Include changed rows until this view closes so the last quantity can be turned back on. */
export function measurementRows(sheet, recordings, changedIds) {
  const visible = new Set([...recordings.configurable.map(({ id }) => id), ...changedIds]);
  return sheet.layout.symbols.filter(({ id, recordable, alwaysRecorded }) =>
    visible.has(id) && recordable?.length && !alwaysRecorded).map(symbol => ({
    id: symbol.id, type: symbol.type, quantities: recordingQuantities(sheet.document.parts, symbol),
  }));
}

export const duplicateVariableName = "이미 정의된 변수 이름입니다.";

export function variableEdit(variables, name, newName, draft) {
  const adding = name === undefined;
  const target = name ?? newName.trim();
  if (adding && Object.hasOwn(variables, target)) return { nameError: duplicateVariableName };
  if (!target) return { nameError: draft.trim() ? "변수 이름을 입력하세요." : "" };
  if (!adding && draft === String(ownEntry(variables, name)?.source)) return {};
  if (!draft.trim()) return { valueError: adding && !newName ? "" : "수식 또는 값을 입력하세요." };
  return { op: { op: "setVariable", name: target, value: scalarInput(draft) } };
}

export function ownsEditingKeys(target) {
  return target.isContentEditable || Boolean(target.closest?.("input, textarea, select, [role='menu']"));
}

/** A blur can start an edit before the toolbar receives the click. Keep its outcome
 * until the toolbar has seen it or the user replaces or leaves the draft. `changed` hears +1 and -1
 * as each edit starts and settles, and 0 when a draft is replaced. */
export function fieldCommits(changed = () => {}) {
  const edits = new Map();
  const pending = new Set();
  return {
    /** `info` describes the field when a command stops at its refused edit. */
    run(field, commit, info) {
      const previous = edits.get(field);
      if (previous?.pending) return previous.result;
      const entry = { pending: true, info };
      edits.set(field, entry);
      entry.result = Promise.resolve().then(commit).then(accepted => {
        if (accepted && edits.get(field) === entry) edits.delete(field);
        return accepted;
      }).finally(() => {
        entry.pending = false;
        pending.delete(entry.result);
        changed(-1);
      });
      pending.add(entry.result);
      changed(1);
      return entry.result;
    },
    clear(field) {
      edits.delete(field);
      changed(0);
    },
    refused: () => [...edits.values()].find(({ pending, info }) => !pending && info)?.info,
    async accepted() {
      // Replacing a draft clears its outcome, but its in-flight edit still has to settle.
      while (pending.size) await Promise.all(pending);
      return edits.size === 0;
    },
  };
}

export function sameVariableValue(previous, current) {
  if (!previous || !current || !Object.is(previous.source, current.source) || previous.kind !== current.kind) return false;
  if (current.kind !== "transfer") return Object.is(previous.value, current.value);
  return ["numerator", "denominator"].every(key => previous[key].length === current[key].length
    && previous[key].every((value, i) => Object.is(value, current[key][i])));
}

/** Reconcile every accepted sheet, including a variable's removal while its table is closed. */
export function pruneVariableDrafts(drafts, variables) {
  let retained = drafts;
  for (const [name, { base }] of drafts) {
    if (name !== undefined && !sameVariableValue(base, ownEntry(variables, name))) {
      if (retained === drafts) retained = new Map(drafts);
      retained.delete(name);
    }
  }
  return retained;
}

export function updateVariableDraft(drafts, name, base, update) {
  const previous = drafts.get(name);
  const current = previous ?? {};
  const next = update(current);
  if (current === next || (!previous && !next)) return drafts;
  const changed = new Map(drafts);
  // Match the table's source text. An equivalent formula is still an edit.
  const edited = next && (name === undefined
    ? next.newName || next.draft
    : (next.rename ?? name) !== name || (next.draft !== undefined && next.draft !== String(base.source)));
  if (next && (edited || next.failure || next.pending || next.attempted || next.notice || next.pasted)) {
    changed.set(name, name === undefined ? next : { ...next, base });
  } else changed.delete(name);
  return changed;
}

/** The smallest scroll that exposes the pane, or its start if it cannot fit. */
export function revealAxis(from, to, start, end) {
  if (end - start > to - from || start < from) return start - from;
  return Math.max(0, end - to);
}

export function clipboardShortcut(event) {
  if (ownsEditingKeys(event.target) || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return null;
  const key = event.key.toLowerCase();
  if (key === "c") return "copy";
  if (key === "x") return "cut";
  if (key === "v") return "paste";
  return null;
}

// Show changes in value first, then summarize additions in the same notification.
export function pasteNotice(notices) {
  const changes = [], definitions = [], renamed = [], added = [];
  let automatic = 0, failed = 0;
  const short = text => text.length > 28 ? text.slice(0, 27) + "…" : text;
  for (const { kind, targetId, copiedName, created, value, copiedValue, unit } of notices) {
    if (kind === "pasteDefinition") {
      if (copiedName === targetId) definitions.push(short(targetId));
      else renamed.push(short(copiedName) + " → " + short(targetId));
    }
    if (kind === "pasteRoute") automatic++;
    if (kind === "pasteRouteFailed") failed++;
    if (kind !== "pasteVariable") continue;
    const name = short(targetId);
    const show = (v, exact = false) => {
      if (v.kind === "transfer") return short("[" + v.numerator + "] / [" + v.denominator + "]");
      if (!unit) return String(v.value);
      const symbol = unit.toLowerCase() === "ohm" ? "Ω" : unit;
      return exact ? v.value + " " + symbol : formatSI(v.value, { unit: symbol });
    };
    if (copiedValue) {
      const exact = show(value) === show(copiedValue);
      const action = created ? "추가 후 계산값 " : "이 회로의 값 ";
      changes.push(name + " · " + action + show(value, exact) + (created ? "" : " 사용") + " (복사한 곳은 " + show(copiedValue, exact) + ")");
    } else if (created) {
      added.push(name + " " + show(value));
    }
  }
  const summary = (items, limit) => {
    const shown = items.slice(0, limit);
    return shown.join(", ") + (shown.length < items.length ? " 외 " + (items.length - shown.length) + "개" : "");
  };
  const imported = [...renamed, ...definitions];
  return [
    summary(changes, 2),
    imported.length && "서브회로 가져옴 · " + summary(imported, 2) + (renamed.length ? " (같은 이름의 다른 서브회로가 있음)" : ""),
    added.length && "변수 추가 · " + summary(added, changes.length || imported.length ? 2 : 5),
    automatic && "자동 배선으로 변경한 네트 " + automatic + "개",
    failed && "배선을 그리지 못한 연결 " + failed + "개 · 블록을 옮겨 정리하세요",
  ].filter(Boolean).join(" / ");
}

/** Resolves true once a circuit fragment has been pasted. */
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

  if (pending) return tryPaste(await pending);
  if (await tryPaste(systemText)) return true;
  return localText !== systemText && tryPaste(localText);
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

/** Whether a draft holds an edit to lose. A new variable needs both its name and value to be one. */
export function editsVariable(name, { base, rename = name, newName = "", draft }) {
  return name === undefined ? Boolean(newName.trim() && draft?.trim())
    : rename !== name || (draft !== undefined && draft !== String(base.source));
}

/**
 * What closing the circuit would lose: accepted edits, edits on their way and drafts left in fields.
 * `waiting` tells whether an edit is on its way, `hasRefused` whether a property field's value was refused.
 * Every kind of draft that outlives its field belongs here.
 */
export function hasUnsavedWork(revision, storage, { waiting, hasRefused, variableDrafts }) {
  return Boolean(waiting || hasRefused) || isDiskDirty(revision, storage) || [...variableDrafts].some(([name, draft]) => editsVariable(name, draft));
}

export function diskChange(revision, storage, opened) {
  if (opened.unchanged || opened.diskRevision === storage.disk.diskRevision) return "unchanged";
  return isDiskDirty(revision, storage) ? "conflict" : "reload";
}

export function runBlockReason(hasParts) {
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

export const startsWireDrag = (start, end) => Math.hypot(end[0] - start[0], end[1] - start[1]) >= 4;

// The core is the only source of the distinction from a manual clear.
export function yieldNotice(receipt, preview = false) {
  const changes = receipt?.routeChanges?.filter(change => change.yielded) ?? [];
  const count = changes.length;
  if (!count) return null;
  const names = changes.map(change => change.netId);
  const label = count > 2 ? names[0] : names.join(", ");
  const action = count > 2 ? ` 등 ${count}개 네트를 자동 배선으로 전환`
    : preview ? " 배선을 자동으로 바꿈" : ` 배선 ${count}개를 자동으로 바꿈`;
  return { changes, label, action: action + (preview ? " · Esc 취소" : " · Ctrl+Z로 되돌리기") };
}

export function routeHandles(layout, netId) {
  const handles = [];
  for (const segment of layout.segments) {
    if (segment.netId !== netId) continue;
    const { from, to } = segment;
    const at = from.map((n, i) => (n + to[i]) / 2);
    handles.push({ at, segment, axis: from[0] === to[0] ? 0 : 1, netId });
  }
  const pins = Object.values(layout.pins);
  for (const { at, netId: net } of layout.junctions) {
    if (net === netId && !pins.some(pin => pin.at[0] === at[0] && pin.at[1] === at[1])) handles.push({ at, netId });
  }
  return handles;
}

export function handleAt(handles, [x, y], zoom) {
  // In paint order, junctions are above segment handles. Ignore the outline.
  return handles.findLast(({ at, segment }) => {
    const dx = x * zoom - at[0] * zoom, dy = y * zoom - at[1] * zoom;
    return segment ? Math.max(Math.abs(dx), Math.abs(dy)) <= 4 : Math.hypot(dx, dy) <= 7;
  });
}

const selector = ({ terminals, from, to }) => ({ terminals, from, to });

export function handleOp({ netId, at, segment, axis }, dx, dy) {
  if (segment) {
    const deltaGrid = [dx, dy][axis] / GRID;
    return deltaGrid ? { op: "dragSegment", netId, segment: selector(segment), deltaGrid } : null;
  }
  const atGrid = at.map(value => value / GRID);
  const toGrid = [(at[0] + dx) / GRID, (at[1] + dy) / GRID];
  return dx || dy ? { op: "moveJunction", netId, atGrid, toGrid } : null;
}

/** The one edit a finished wire sends; the source net keeps its name, as with two clicked terminals. */
export function connectOp(source, target, layout, viaGrid = []) {
  const op = { op: "connect", a: source.terminal, b: target.terminal };
  if (viaGrid.length) op.viaGrid = viaGrid;
  for (const [key, end] of [["attachA", source], ["attachB", target]]) {
    if (end.segment === undefined || !layout) continue;
    if (!viaGrid.length && !end.selected && !layout.fixedNetIds?.includes(end.netId)) continue;
    // A tied branch or a point on the curved stroke has no unique grid selector.
    if (end.branchTie || end.at.some(n => n % GRID)) return null;
    const segment = layout.segments[end.segment];
    if (segment?.netId !== end.netId) return null;
    op[key] = { segment: selector(segment), grid: end.at.map(n => n / GRID) };
  }
  return op;
}

/**
 * Ask the core about a connection before the wire is released. `apply` sends the ops against
 * the shown document and throws the core failure. Keep the full result for confirmation
 * and the paths and junctions for highlighting the new net.
 */
export async function checkConnection(apply, op) {
  try {
    const response = await apply([op]);
    const { receipt, layout } = response;
    const net = layout.pins[op.a].netId;
    return {
      ok: true,
      response, layout, shortedSources: receipt.shortedSources,
      wires: layout.segments.filter(wire => wire.netId === net).map(wire => wirePath(wire, layout.jumps)),
      junctions: layout.junctions.filter(junction => junction.netId === net).map(junction => junction.at),
    };
  } catch (failure) {
    return { ok: false, message: failureText(failure), sceneArea: failure.sceneArea };
  }
}

const wireEndName = end => end.pin ?? `${end.netId} 배선`;

/** Why a wire is not joined where two nets' wires are drawn on the same spot. */
export function ambiguousText({ nets }) {
  return `${nets.join(", ")} 배선이 같은 자리에 있어 이을 배선을 정할 수 없습니다. 한 배선 위에 놓으세요.`;
}

/** Status-bar text while a wire is drawn; `check` is the core's answer for the current target. */
export function wireHint({ source, target, mode, viaGrid = [] }, check) {
  const from = wireEndName(source);
  if (!target && mode === "click") return `꺾임 ${viaGrid.length}개 · 빈 격자 클릭으로 추가 · 단자나 도선 클릭으로 연결 · Esc 취소`;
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
    // A disabled or bypassed part is not in the run, so it has no update to describe.
    inherited: INHERITS_CLOCK.has(part.type) ? inherited ?? { state: part.state ? "inactive" : "unresolved" } : null,
    // PWM timings a definition can offer through a new clock input when its sheet has no PWM.
    newInputModes: choices.required ? ["pwm", "pwmSoc"] : part.type === "pi" ? ["pwm", "pwmIsr"] : ["pwm"],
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

export function timingLabel(mode) {
  return TIMING_LABELS[mode];
}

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
  if (mode === "fixed") return { mode, frequency_Hz: 100000, phase_deg: 0 };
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
    case "fixed": return `고정 ${unitValue(clock.frequency_Hz, "Hz")} · 위상 ${clock.phase_deg}°`;
    case "pwm": return `${clockTargetName(clock.pwm)} 위치 ${clock.position}`;
    case "onCenter": return `${clockTargetName(clock.pwm)} 켜짐 구간 중앙`;
    case "offCenter": return `${clockTargetName(clock.pwm)} 꺼짐 구간 중앙`;
    case "pwmSoc": return `${clockTargetName(clock.pwm)} SOC`;
    case "pwmIsr": return `${clockTargetName(clock.pwm)} ISR`;
  }
}

export function inheritedClockText(inherited) {
  if (inherited.state === "unresolved" && inherited.pin) {
    return `갱신 시점을 알 수 없습니다. ${inherited.pin} 단자의 연결을 확인하세요.`;
  }
  switch (inherited.state) {
    case "inactiveDriver":
      if (inherited.bypassed) {
        return `통과 상태인 ${inherited.driver} 블록에서 ${inherited.pin} 단자로 신호가 오지 않습니다. ${inherited.driver} 블록의 입력 연결을 확인하세요.`;
      }
      return `${inherited.driver} 블록이 ${inherited.pin} 단자에 신호를 보내지 않습니다. ${inherited.driver} 블록의 상태를 활성으로 바꾸세요.`;
    case "algebraicLoop":
      return `${inherited.blocks.join(", ")} 고리에서 지연 없이 서로의 출력을 계산합니다. 고리 안에 샘플러를 넣으세요.`;
    case "clockedFeedback":
      return `${inherited.blocks.join(", ")} 되먹임 고리에 ${inherited.source} 블록의 샘플링 시점을 함께 쓸 수 없습니다. 고리 안에 입력 시점에 맞춘 샘플러를 넣거나 고리와 입력의 샘플링 설정을 해제하세요.`;
    case "definitionOnly": {
      const { update } = inherited;
      const description = update.state === "feedback"
        ? "매 해석 스텝마다 되먹임 고리 안에서 예측한 뒤 한 번 수정합니다."
        : update.state === "continuous" ? "매 해석 스텝마다 갱신합니다."
        : inheritedClockText(update).replace(/^현재: /, "갱신 시점은 ") + (update.state === "sampled" ? "입니다." : "");
      return `이 정의만 보면 ${description} 블록에 들어오는 입력에 따라 달라질 수 있습니다.`;
    }
    case "continuous": return "현재: 매 해석 스텝";
    case "inactive": return null;
    case "feedback": return "현재: 매 해석 스텝 · 되먹임 고리 안에서 예측한 뒤 한 번 수정";
    case "sampled": return `현재: ${clockDescription(inherited.clock)}`;
    case "conflict":
      return `${inherited.clocks.map(clockDescription).join(" / ")} · 입력 샘플링 시점이 서로 다릅니다. 갱신 시점을 지정하세요.`;
    default: return "따를 샘플링 시점을 확인할 수 없습니다. 신호 연결을 확인하세요.";
  }
}

export function stepBasisLabel(basis) {
  return basis === "source" ? "전원" : basis === "resonance" ? "공진" : "스위칭";
}

export function stepLimitText(seconds) {
  // Truncate the positive mantissa before SI formatting so the displayed limit is safe to enter.
  const [mantissa, exponent] = seconds.toExponential().split("e");
  const digits = 4;
  return formatSI(Number(`${mantissa.slice(0, digits + 1)}e${exponent}`), { unit: "s", digits });
}

export function integrationStepText(step, formula) {
  if (!step || (!formula && !(step.applied_s < step.requested_s))) return null;
  const requested = unitValue(step.requested_s, "s") + (formula ? " (" + formula.trim() + ")" : "");
  const applied = unitValue(step.applied_s, "s");
  const frequency = step.limitingFrequency_Hz && unitValue(step.limitingFrequency_Hz, "Hz");
  const limit = [step.limitingPartId, frequency].filter(Boolean).join(" ");
  return [`요청 ${requested} / 적용 ${applied}`, limit, step.reason].filter(Boolean).join(" — ");
}

const PREVIEW_SOURCES = new Set(["constant", "step", "ramp", "dc", "dcCurrent", "sine", "pwm", "timedSwitch"]);

export function sourcePreviewRequest(document, partId) {
  return PREVIEW_SOURCES.has(document.parts[partId]?.type) ? { document, partId } : null;
}

// Window notifications (`ui.Notifications`, SDK 0.23.0). The center hides a dismissed card
// while its ID stays listed, so an ID is reused only to update the same cause.

/** The text a card shows for a core or Host failure; never empty. */
// Edits, run failures and field errors share the core's structured diagnostics.
function circuitProblem({ reason, targetId, path, relatedIds = [], chain = [], actual }) {
  const [first, second] = relatedIds;
  switch (reason) {
    case "timeStepLimitExceeded": {
      const hasGrid = Number.isFinite(actual?.applied_s) && Number.isFinite(actual.stopTime_s);
      const grid = hasGrid ? `적용 해석 간격 ${actual.applied_s} s로 종료 시각 ${actual.stopTime_s} s까지 계산하면 ` : "";
      const count = Number.isFinite(actual?.steps) ? `(약 ${actual.steps.toExponential(3)})` : "";
      return `${grid}필요한 스텝 수${count}가 정확히 표현할 수 있는 범위를 넘습니다. 해석 간격을 늘리거나 종료 시각을 줄이세요.`;
    }
    case "periodicEventLimitExceeded": {
      const field = path?.endsWith("/soc/frequency_Hz") ? "샘플링 주파수"
        : path?.endsWith("/sampleClock/frequency_Hz") ? "계산 시계 주파수"
        : path?.endsWith("/minFrequency_Hz") ? "최저 주파수" : "주파수";
      const number = n => n >= 1e12 || n < 1e-4
        ? n.toExponential(11).replace(/\.?0+e\+?/, "e")
        : n.toLocaleString("ko-KR", { maximumSignificantDigits: 12 });
      const advice = actual?.acSweep ? "블록 주파수를 낮추거나 스윕 시작 주파수를 높이세요."
        : "주파수를 낮추세요. 종료 시각을 직접 설정했다면 그 값을 줄여도 됩니다.";
      if (!targetId || !Number.isFinite(actual?.frequency_Hz) || !Number.isFinite(actual.stopTime_s)) {
        return `${targetId ? targetId + "의 " : ""}예상 사건 수가 10억 회를 넘습니다. ${advice}`;
      }
      const count = Number.isFinite(actual.events) ? `(${number(actual.events)}회)` : "";
      return `${targetId}의 ${field} ${number(actual.frequency_Hz)} Hz와 종료 시각 ${number(actual.stopTime_s)} s에서 예상 사건 수${count}가 10억 회를 넘습니다. ${advice}`;
    }
    case "domain":
      if (/\/parameters\/(frequency_Hz|zeroFrequency_Hz|poleFrequency_Hz|bandwidth_Hz|bandwidth_rad_s|dampingRatio)$/.test(path)) {
        return "계산할 수 있는 범위에서 0보다 큰 값을 입력하세요.";
      }
      return /\/parameters\/(soc|sampleClock)\/phase_deg$/.test(path)
        ? "위상은 0° 이상 360° 미만이어야 합니다." : null;
    case "clockPositionOutOfRange":
      return "주기 내 위치는 0 이상 1 이하여야 합니다.";
    case "invalidResistance": {
      if (!first) return null;
      const value = Number.isFinite(actual) ? `(${actual} Ω)` : "";
      return `${first}의 저항값${value}을 사용할 수 없습니다. 0보다 큰 유한한 저항값을 입력하세요.`;
    }
    case "idealVoltageLoop": {
      if (!first) return null;
      return second
        ? `${relatedIds.join(", ")} 소자가 저항 없이 한 고리로 이어져 있습니다. 연결을 확인하거나 고리에 직렬 저항을 넣으세요.`
        : `${first}의 양쪽 단자가 같은 마디에 연결되어 있습니다. 연결을 확인하거나 직렬 저항을 넣으세요.`;
    }
    case "multipleSignalOutputs":
      return first && second ? `${first}, ${second} 두 출력이 같은 신호선에 연결되어 있습니다. 출력은 하나만 남기세요.` : null;
    case "mixedTerminalDomains":
      return first && second ? `${first}, ${second} 중 하나는 전기 단자이고 다른 하나는 신호 단자입니다. 같은 종류의 단자끼리 연결하세요.` : null;
    case "injectionRequiresSignal":
      return first && second ? `${first}, ${second} 사이에 전기선이 연결되어 있습니다. AC 주입에는 신호선을 연결하세요.` : null;
    case "invalidGateDriver":
    case "invalidGateInverterInput":
    case "invalidGateLogicInput": {
      if (!first || !second || (reason !== "invalidGateDriver" && !chain.length)) return null;
      const via = chain.length ? `에서 ${chain.join(" → ")} 블록을 거쳐 온` : "의";
      const cause = `${first} 게이트는 ${second}${via} 신호를 받을 수 없습니다.`;
      if (reason === "invalidGateLogicInput") {
        return `${cause} 논리 블록에는 PWM·비교기 출력, 디지털 PWM·위상천이 PWM의 게이트 출력 또는 상수를 연결하세요.`;
      }
      if (reason === "invalidGateInverterInput") {
        return `${cause} NOT에는 PWM·비교기 출력 또는 디지털 PWM의 게이트 출력을 연결하세요.`;
      }
      return `${cause} PWM 또는 비교기 출력을 연결하세요.`;
    }
    default:
      return null;
  }
}

export function failureText(failure) {
  if (failure?.code === "runHoldsRuns" && failure.message) return failure.message;
  const known = failure && (circuitProblem(failure) ?? clockFailureText(failure) ?? structureFailureText(failure));
  if (known) return known;
  const message = failure?.message || "알 수 없는 오류가 발생했습니다.";
  const code = failure?.code !== CORE_STOPPED && failure?.code;
  const diagnostic = [code, failure?.targetId, message].filter(Boolean).join(": ");
  return failure?.hint ? `${diagnostic} — ${failure.hint}` : diagnostic;
}

// An edit refused because a part would lose the PWM its sampling follows.
function clockFailureText({ reason, targetId: id, relatedIds = [] }) {
  const related = relatedIds.map(clockTargetName).join(", ");
  switch (reason) {
    case "clockTargetMissing":
      return `${id}의 샘플링 기준 PWM을 찾을 수 없습니다: ${related}`;
    case "clockTargetKind":
      return `${id}의 샘플링 기준으로 쓸 수 없는 종류의 PWM입니다: ${related}`;
    case "clockInputKind":
      return `디지털 PWM과 일반 PWM은 같은 시계 입력을 함께 쓸 수 없습니다: ${id}, ${related}`;
    case "clockInUse":
      return `${id}에 샘플링을 맞춘 소자가 있어 지울 수 없습니다. 먼저 이 소자들의 샘플링 기준을 바꾸세요: ${related}`;
    case "clockPasteTarget":
      return `${id}의 샘플링 기준이 복사한 도면에만 있습니다. 이 도면에 대신 따를 PWM이 없으니 다음 PWM도 함께 복사하세요: ${related}`;
    case "missingClockInput":
      return `${id} 블록에 샘플링 기준 PWM을 지정해야 합니다. 블록 안에서 쓰는 소자: ${related}`;
    default:
      return null;
  }
}

// An edit refused because of how the file's subcircuit definitions use each other.
// The core gives these reasons to variables too, so the path tells what was refused.
function structureFailureText({ reason, path, targetId: id, uses = [], chain = [] }) {
  if (reason === "inUse" && path?.startsWith("/subcircuits/") && path.endsWith(`/parts/${id}`)) {
    return `${id} 포트는 바깥에서 연결되어 있어 지울 수 없습니다. 먼저 이 블록들에서 ${id} 단자의 연결을 끊으세요: ${uses.map(definitionUseLabel).join(", ")}`;
  }
  if (reason === "cycle" && path === `/subcircuits/${id}`) {
    return `서브회로가 자기 자신을 포함하게 되어 놓을 수 없습니다. 이 정의를 쓰지 않는 블록을 놓으세요: ${chain.join(" → ")}`;
  }
  return null;
}

export function runFailureText(failure, fallback) {
  const id = failure.targetId;
  if (failure.reason === "timeStepLimitExceeded" || failure.reason === "periodicEventLimitExceeded") {
    return circuitProblem(failure);
  }
  if (!id) return fallback === undefined ? failureText(failure) : fallback;
  const related = failure.relatedIds ?? [];
  switch (failure.reason) {
    case "missingReferenceGround":
      return "기준 접지가 없습니다. 접지를 놓고 회로의 0 V 기준이 될 곳에 연결하세요.";
    case "unconnectedTerminal": {
      const rest = related.length - 3;
      return `${related.slice(0, 3).join(", ")}${rest > 0 ? ` 외 ${rest}개` : ""} 단자가 연결되어 있지 않습니다. 배선을 연결하세요.`;
    }
    case "unconnectedSignalInput":
      return `${related[0] ?? id}에 입력 신호가 없습니다. 이 단자에 신호 출력을 다시 연결하세요.`;
    case "disabledSignalDriver":
      return `${id}의 비활성으로 ${related[0] ?? "연결된 입력"}에 신호를 공급하는 소자가 없습니다.`;
    case "bypassedSignalDriver":
      return `${id}의 통과로 ${related[0] ?? "연결된 입력"}에 신호를 공급하는 소자가 없습니다.`;
    case "disabledSampleClock":
      return `${id}의 비활성으로 ${related[0] ?? "연결된 소자"}에 샘플 시계가 공급되지 않습니다.`;
    case "bypassShortCircuit": {
      const bypassed = [id, ...related.slice(0, -1)].join(", ");
      return `${bypassed}의 통과로 ${related.at(-1) ?? "연결된 소자"}의 양단이 단락됩니다.`;
    }
    case "floatingReference":
      return `${id}의 접지 기준 측정에 기준 접지가 없습니다.${related.length ? ` 분리된 네트 ${related.join(", ")}` : ""}`;
    case "disabledReferenceGround":
      return related.length > 1 ? `기준 접지가 모두 비활성입니다. ${related.join(", ")}` : `유일한 기준 접지 ${id}가 비활성입니다.`;
    default:
      return fallback === undefined ? failureText(failure) : circuitProblem(failure) ?? fallback;
  }
}

export function subcircuitFailureText(failure) {
  const { reason, targetId: id, relatedIds = [] } = failure;
  switch (reason) {
    case "invalidSubcircuitName":
      return "이미 쓰는 이름이거나 이름 형식이 맞지 않습니다. 영문자나 밑줄로 시작하는 새 이름을 입력하세요. 뒤에는 영문자, 숫자, 밑줄, 하이픈을 쓸 수 있습니다.";
    case "enclosingSubcircuitPort":
      return `${id} 포트는 현재 정의의 연결에 쓰이므로 옮길 수 없습니다. 이 포트를 선택에서 빼고 다시 시도하세요.`;
    case "subcircuitLabelSplit":
      return `같은 이름의 라벨을 일부만 골라 다음 단자가 연결에서 떨어집니다: ${relatedIds.join(", ")}. 같은 이름의 라벨을 모두 함께 고르거나 모두 선택에서 빼고 다시 시도하세요.`;
    default: {
      const detail = runFailureText(failure, failure.message ?? "");
      return `서브회로를 만들 수 없습니다. 회로 오류를 확인하고 다시 시도하세요.${detail ? ` (${detail})` : ""}`;
    }
  }
}

// Older cores and nonnumeric edits can omit the reason.
export function settingInput(name, text) {
  const seconds = parseSI(text);
  return Object.hasOwn(INTERVAL_LABELS, name) && Number.isNaN(seconds) ? text : seconds;
}

export function intervalResult(name, value, simulation) {
  if (!Number.isFinite(simulation?.[name])) return null;
  const result = typeof value === "string" ? "계산 결과 " + formatSI(simulation[name]) + " s" : null;
  if (name !== "outputStep_s" || value == null) return result;
  const count = Math.round(simulation[name] / simulation.timeStep_s);
  if (!Number.isSafeInteger(count) || count < 1) return result;
  return (result ? result + " · " : "") + `해석 ${count}회마다`;
}

export function stepAction(value, applyStep_s) {
  if (applyStep_s == null) return "적용 불가";
  const step = formatSI(applyStep_s, { unit: "s" });
  return typeof value === "string" ? `숫자로 바꿔 적용 (${step})` : `${step} 적용`;
}

export function sweepIntervals(simulation) {
  if (!simulation) return null;
  const output = simulation.outputStep_s ? " · 저장 " + formatSI(simulation.outputStep_s) + " s" : "";
  return "해석 " + formatSI(simulation.timeStep_s) + " s" + output;
}

export function sweepProblem(error, values) {
  if (error.message?.includes("drives a simulation interval; commonUntil_s cannot be used")) {
    return "간격을 정하는 변수를 바꿀 때는 공통 구간을 재사용할 수 없습니다.";
  }
  const point = /^c(\d+): /.exec(error.message);
  const [, section, key] = error.path?.split("/") ?? [];
  if (!point || !["variables", "simulation"].includes(section)) return null;
  const field = section === "variables" ? "변수 " + key : ownEntry(INTERVAL_LABELS, key) ?? key;
  const detail = settingProblem(error);
  const reason = detail.startsWith(field) ? detail : field + " · " + detail;
  return "조건 " + point[1] + " (" + values[Number(point[1]) - 1] + ") · " + reason;
}

const SETTING_PROBLEMS = {
  timeStep_s: "해석 간격은 0보다 큰 유한한 값이어야 합니다.",
  stopTime_s: "종료 시각은 0보다 큰 유한한 값이어야 합니다.",
  outputStart_s: "기록 시작은 0 이상이고 종료 시각보다 작아야 합니다.",
  outputStep_s: "저장 간격은 해석 간격의 1배부터 10¹²배까지의 정수배여야 합니다.",
};

/** Why the core refused a value of the circuit settings. A part can have the same name as a setting. */
export function settingProblem(failure) {
  const setting = !failure.reason || ["invalidSimulationTime", "invalidOutputStart", "invalidOutputStep"].includes(failure.reason);
  return setting && Object.hasOwn(SETTING_PROBLEMS, failure.targetId)
    ? SETTING_PROBLEMS[failure.targetId] : expressionProblem(failure);
}

export function expressionProblem(failure) {
  const problem = circuitProblem(failure) ?? clockFailureText(failure);
  if (problem) return problem;
  if (failure.expression?.reason === "undefinedVariable") {
    return failure.message.replace(/^Undefined variable: /, "정의되지 않은 변수: ");
  }
  if (failure.reason === "inputOperators") {
    return "입력 연산에는 *, /, |와 양의 정수만 쓸 수 있습니다. 기호로 쓸 때는 *나 /가 하나 이상 있어야 합니다. 예: */, **/, 3";
  }
  if (failure.expression?.reason === "infinityNotAllowed") {
    return "inf는 PI·리미터와 Type II 보상기, 한계 동작이 제한인 적분기의 한계에만 쓸 수 있습니다. 상한에는 inf, 하한에는 -inf만 단독으로 입력하세요.";
  }
  if (failure.expression?.reason === "infinitySpelling") {
    return "한계를 없애는 값은 소문자 inf로 씁니다. PI·리미터와 Type II 보상기, 한계 동작이 제한인 적분기의 상한에는 inf, 하한에는 -inf만 단독으로 입력하세요.";
  }
  if (failure.expression?.reason === "finiteLimitRequired") {
    const [limits] = /(?<=set ).+(?= to)/.exec(failure.message);
    const names = { min: "하한", max: "상한", "min and max": "하한과 상한" }[limits];
    return `순환에는 유한한 하한과 상한이 필요합니다. ${names}을 먼저 숫자로 바꾸세요.`;
  }
  const match = /^(.+) cannot use s-expression (\w+)$/.exec(failure.message);
  if (match) {
    const [, context, name] = match;
    if (context === "Numeric parameter") return `s-수식 ${name} 대신 숫자 또는 숫자 수식을 입력하세요.`;
    if (context === "Math function block") return `수식 블록에서는 s-수식을 쓸 수 없습니다. 전달함수 블록에 ${name} 입력을 시도하세요.`;
    const coefficient = /^(?:tf )?(numerator|denominator)(?: coefficient (\d+))?$/.exec(context);
    if (coefficient) {
      const row = coefficient[1] === "numerator" ? "분자" : "분모";
      const offset = failure.path?.match(/\/(\d+)$/)?.[1];
      const index = coefficient[2] ?? (offset && Number(offset) + 1);
      return `${row} ${index ? index + "번째 " : ""}계수에 s-수식 ${name} 대신 숫자 계수를 입력하세요.`;
    }
    if (context !== "Exponent") return `${context}의 인자에는 s-수식(${name})을 쓸 수 없습니다.`;
  }
  return [failure.message,
    failure.chain?.length && `참조: ${failure.chain.join(" → ")}`].filter(Boolean).join(" · ");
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

/**
 * The card for a start refused because a run of the same circuit file is already active, started
 * from another tab or by the assistant. The refusal leaves this circuit's run state as it was.
 */
export function runInProgressText(failure, file) {
  return failureText({ ...failure, message: `${fileName(file)} 회로가 이미 실행 중입니다. 다른 탭이나 비서가 시작한 그 실행이 끝나거나 중지된 뒤 다시 실행하세요.` });
}

/** Comparators the run reported for switching too often within one time step, in the order found. */
export function chatteringParts(run) {
  return (run?.warnings ?? []).filter(warning => warning.code === "comparatorChatter").flatMap(warning => warning.partIds);
}

/** Keep the comparator shortcuts in place when the finished run adds current jumps. */
export function warningPartIds(run, errorPart) {
  const jumps = (run?.warnings ?? []).filter(w => w.code === "currentJump").flatMap(w => w.partIds);
  return [...new Set([...chatteringParts(run), ...jumps])].filter(id => id !== errorPart).slice(0, 3);
}

function warningTargets(parts) {
  return parts.length ? `: ${parts.join(", ")}` : "";
}

function chatterText(parts) {
  return `비교기가 해석 간격 하나에서 5,000번 이상 전환해 실행이 매우 느려집니다${warningTargets(parts)}. 변조 신호의 크기와 샘플링, 히스테리시스를 확인하세요.`;
}

/** One card per run. A comparator found later replaces the card under a new ID, so it shows again. */
function chatterNotice(run) {
  const parts = chatteringParts(run);
  if (!parts.length) return null;
  return { id: `chatter:${run.runId}:${parts.length}`, severity: "warning", message: chatterText(parts) };
}

export function startupWarningText(warning) {
  const { partIds = [], message } = warning;
  const code = warning.code ?? warning;
  const targets = partIds.length ? ` 관련 소자 ${partIds.join(", ")}` : "";
  if (code === "temporaryDrive") {
    return `0초에 임시로 끈 구동이 첫 표본이나 제어 판정에 영향을 줄 수 있습니다. 초기 지령과 표본 시각을 확인하세요.${targets}`;
  }
  // The solver appends the sample diagnostic to a jump on the same parts.
  const combined = code === "sourceStorageConflict" && message?.includes("first sample");
  if (code === "firstSampleConflict" || combined) {
    const jump = combined ? "저장 소자의 상태가 갑자기 바뀌어 전압이나 전류의 최댓값이 해석 간격에 따라 달라집니다. " : "";
    return `${jump}0초의 첫 표본 값이 탐침 폭에 따라 달라집니다. 전원과 저장 소자의 초기값을 맞추세요.${targets}`;
  }
}

// Compare all devices before rounding or limiting the list of names.
function currentJumpText(jumps, language) {
  if (!jumps.length) return;
  let largest = jumps[0];
  for (const jump of jumps) {
    if (!jump.currentJump?.peak) return jump.message;
    if (Math.abs(jump.currentJump.peak.right_A) > Math.abs(largest.currentJump.peak.right_A)) largest = jump;
  }
  const id = largest.partIds[0];
  const { peak } = largest.currentJump;
  const time = formatSI(peak.time_s, { unit: "s", digits: 4 });
  const current = (value, digits) => formatSI(value, { unit: "A", digits }).replace(/^-/, "−");
  const left = current(peak.left_A, 3), right = current(peak.right_A, 4);
  const names = jumps.slice(0, 3).map(w => w.partIds[0]).join(", ");
  const more = jumps.length - 3;
  if (language === "ko") {
    if (jumps.length === 1) return `${id} 전류가 같은 시각(${time})에 ${left}에서 ${right}로 1,000배 넘게 뛰어 평균과 RMS가 크게 달라질 수 있습니다.`;
    const parts = more > 0 ? `${names} 외 ${more}개` : names;
    return `${parts}의 전류가 같은 시각에 1,000배 넘게 뛰었습니다. 가장 큰 기록은 ${id}의 ${time}, ${left} → ${right}입니다. 평균과 RMS가 크게 달라질 수 있습니다.`;
  }
  if (jumps.length === 1) return `At ${time}, ${id} current jumped more than 1,000-fold from ${left} to ${right}, which can substantially change the mean and RMS.`;
  const parts = more > 0 ? `${names} and ${more} more` : names;
  return `Current jumped more than 1,000-fold between rows at the same time for ${parts}. The largest reading was on ${id} at ${time} (${left} → ${right}). This can substantially change the mean and RMS.`;
}

export function runWarningText(warning) {
  return warning.code === "currentJump" ? currentJumpText([warning], "ko") : startupWarningText(warning);
}

export function sweepWarningText(warning) {
  const text = runWarningText(warning);
  if (text) return text;
  const { code, partIds = [], basis, recommendedStep_s, message } = warning;
  if (code === "comparatorChatter") return chatterText(partIds);
  if (code === "coarseTimeStep") {
    const period = `${stepBasisLabel(basis)} 주기`;
    const action = recommendedStep_s == null ? "해석 간격을 줄이세요." : `${stepLimitText(recommendedStep_s)} 이하로 줄이세요.`;
    return `해석 간격이 ${period}에 비해 깁니다${warningTargets(partIds)}. ${action}`;
  }
  return [...partIds, message].join(" · ");
}

/** Current jumps share one stable card per run, separate from startup and chatter. */
export function editorNotices(error, run, start, language) {
  const failed = run?.interrupted ? { id: `lost:${run.runId}`, message: run.interrupted, severity: "error" }
    : run?.state === "failed" && run.error
    ? { id: `fail:${run.runId}`, message: `실행 실패 — ${runFailureText(run.error)}`, severity: "error" } : null;
  const warnings = run?.warnings ?? [];
  const startup = warnings.flatMap(w => {
    const message = startupWarningText(w);
    return message ? [{ id: `startup:${run.runId}:${w.code}`, severity: "warning", message }] : [];
  });
  const message = currentJumpText(warnings.filter(w => w.code === "currentJump"), language);
  const jump = message && { id: `currentJump:${run.runId}`, severity: "warning", message };
  return [error, ...startup, jump, run && start?.id === `start:${run.runId}` ? start : null, chatterNotice(run), failed].filter(Boolean);
}

// Folded library and example groups and hidden panels are screen state. They live in the plugin's
// Host storage (the `storage` prop of a Litzio screen), never in the circuit file.
export const VIEW_KEY = "editorView";
export const LEFT_VIEWS = { library: "부품", measurements: "측정 신호", variables: "변수", sweep: "스윕", ac: "AC 스윕" };
export const DEFAULT_VIEW = Object.freeze({
  leftView: "library", collapsedGroups: Object.freeze([]),
  collapsedExamples: Object.freeze([]), leftWidth: null, variableListWidth: null, variablesWidth: null,
  collapsedVariables: Object.freeze([]), showVariableNames: false,
});
const MAX_COLLAPSED = 64;

export function clampPanelWidth(width, minimum, available) {
  return Math.max(minimum, Math.min(available, Math.round(width)));
}

export function toggleLeftView(current, requested) {
  return current === requested ? null : requested;
}

/** A stored view with every missing or malformed field replaced by its default. */
export function viewSettings(stored) {
  const value = stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {};
  const collapsed = ids => Array.isArray(ids)
    ? [...new Set(ids.filter(id => typeof id === "string"))].slice(0, MAX_COLLAPSED) : [];
  const leftView = value.leftView === null || typeof value.leftView === "string" && Object.hasOwn(LEFT_VIEWS, value.leftView) ? value.leftView
    : value.libraryOpen === false ? null : DEFAULT_VIEW.leftView;
  const width = value => Number.isSafeInteger(value) && value > 0 ? value : null;
  return {
    leftView,
    collapsedGroups: collapsed(value.collapsedGroups),
    collapsedExamples: collapsed(value.collapsedExamples),
    collapsedVariables: collapsed(value.collapsedVariables).filter(id => id === "number" || id === "transfer"),
    showVariableNames: value.showVariableNames === true,
    leftWidth: width(value.leftWidth),
    variableListWidth: width(value.variableListWidth),
    variablesWidth: width(value.variablesWidth),
  };
}

/**
 * Reads and writes the view through the Host storage. A Host without storage or a failed
 * call never throws: `read` answers `failed` and `save` answers false. A key that is not
 * there reads as `none`. Saves run in order so the last change is the one that stays.
 */
export function viewStore(storage, key = VIEW_KEY, settings = viewSettings) {
  let tail = Promise.resolve();
  return {
    async read() {
      try {
        const stored = await storage.get(key);
        return stored === undefined || stored === null ? { status: "none", view: null } : { status: "found", view: settings(stored) };
      } catch {
        return { status: "failed", view: null };
      }
    },
    save(view) {
      tail = tail.then(() => storage.set(key, settings(view))).then(() => true, () => false);
      return tail;
    },
  };
}

/**
 * The view of one open editor. The remembered view is shown only while the user has not
 * started working: once `touch` or `change` ran, a late reply rearranges nothing, so it
 * never closes a panel under a field being typed in. It still is what the user's changes
 * are saved on top of, so a late reply loses nothing either. Nothing is saved while the
 * reply is pending or after it failed; changes made meanwhile go out with the reply.
 */
export function viewSession(storage) {
  const store = viewStore(storage);
  let view = DEFAULT_VIEW;
  let base = null;
  let touched = false;
  const changed = {};
  const save = () => store.save({ ...(base ?? DEFAULT_VIEW), ...changed });
  return {
    get view() { return view; },
    /** The user pressed a pointer or key in the editor. */
    touch() { touched = true; },
    /** The stored view to show, or null when there is none, it failed or the user already works with this one. */
    async restore() {
      const { status, view: stored } = await store.read();
      if (status === "failed") return null;
      base = stored ?? DEFAULT_VIEW;
      if (Object.keys(changed).length) save();
      if (!stored || touched) return null;
      view = stored;
      return view;
    },
    /** A panel or folding change by the user: shown at once and saved once the stored view was read. */
    change(update) {
      touched = true;
      const next = update(view);
      Object.assign(changed, next);
      view = { ...view, ...next };
      if (base) save();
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
  const show = group => ({ ...group, open: searching || !collapsedGroups.includes(group.id) });
  return categories.map(group => group.subgroups
    ? { ...show(group), subgroups: group.subgroups.map(show) }
    : show(group));
}

// Keep catalog order even when filtering removes the first example of a category.
export function exampleGroups(categories, rows, collapsedExamples, query = "") {
  const searching = Boolean(query.trim());
  return categories.map(category => ({
    category,
    items: rows.filter(row => (row.category || "기타") === category),
    open: searching || !collapsedExamples.includes(category),
  })).filter(group => group.items.length);
}

export function toggleGroup(collapsedGroups, id) {
  return collapsedGroups.includes(id) ? collapsedGroups.filter(other => other !== id) : [...collapsedGroups, id];
}

/** Fold every group while any is open; unfold all once every group is folded. */
export function toggleAllGroups(categories, collapsedGroups) {
  const ids = categories.flatMap(group => [group.id, ...(group.subgroups ?? []).map(subgroup => subgroup.id)]);
  return ids.every(id => collapsedGroups.includes(id)) ? [] : ids;
}

export const PANEL_SHORTCUTS = { library: "Ctrl+[" };

/**
 * Ctrl+[ toggles the library, also while a field has focus.
 * Only Ctrl: Cmd+[ and Cmd+] are the browser's Back and Forward on macOS.
 */
export function panelShortcut(event) {
  if (!event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return null;
  if (event.key === "[") return "library";
  return null;
}

// The circuit and the waveforms are separate Litzio screens (SDK 0.34.0 `screens`), so
// they can sit side by side or in different windows. The screens share no memory: the
// circuit screen stores a pointer to the last result in the plugin storage and signals
// it over the screen `channel`; the waveform screen reads the data from the core.
export const WAVEFORM_SCREEN = "waveform";
export const RESULT_KEY = "lastResult";
/** The manifest's file action that Litzio hands to the circuit screen (`main`). */
export const OPEN_CIRCUIT_ACTION = "open-circuit";

const text = value => typeof value === "string" && value.length > 0;

/** The core that ran a job, or was asked for one, is gone. The message says how and what was lost. */
export const CORE_STOPPED = "coreStopped";

// Only repeat status reads whose Host call itself broke, as when Litzio aborts the request.
// A lost reply to a command does not mean it was rejected. A core that ended is an answer
// (CORE_STOPPED), never repeated here.
const statusReads = new Set(["status", "batchStatus", "readSweep", "readAcSweep", "readStep", "readMap"]);
const STATUS_ATTEMPTS = 3;
export const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

/** A core operation through the plugin invoke channel; a refusal is thrown with the core's code and hint. */
export function coreCall(invoke) {
  return async function call(operation, input = {}, current = () => true) {
    let response;
    for (let attempt = 1; ; attempt++) {
      try {
        response = await invoke(operation, input);
        while (response?.pendingId) {
          response = await invoke("pollResult", { pendingId: response.pendingId });
        }
        break;
      } catch (error) {
        if (!statusReads.has(operation) || attempt >= STATUS_ATTEMPTS || !current()) throw error;
        await delay(RUN_POLL_MS);
        if (!current()) throw error;
      }
    }
    if (response?.ok !== true) {
      const error = new Error(response?.error?.message ?? "LitzSim core did not complete the request.");
      error.code = response?.error?.code;
      error.targetId = response?.error?.targetId;
      error.sceneArea = response?.error?.sceneArea;
      error.hint = response?.error?.hint;
      error.reason = response?.error?.reason;
      error.actual = response?.error?.actual;
      error.expected = response?.error?.expected;
      error.relatedIds = response?.error?.relatedIds;
      error.validClockTargets = response?.error?.validClockTargets;
      error.path = response?.error?.path;
      error.chain = response?.error?.chain;
      error.expression = response?.error?.expression;
      error.uses = response?.error?.uses;
      error.phaseMarginRange_deg = response?.error?.phaseMarginRange_deg;
      error.paths = response?.error?.paths;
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

export const WAVEFORM_OPEN_MS = 30_000;
let waveformSource;
let waveformSequence = 0;

/** Open the circuit-keyed tab; its file-open event reads the request from our Host. */
export async function openCircuitWaveform(adapter, file, runId, options, selection = {}) {
  if (!/\.litzsim$/i.test(file ?? "")) return adapter.openScreen(file);
  const input = { file, runId };
  if (runId) {
    waveformSource ??= Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-");
    input.order = { source: waveformSource, sequence: ++waveformSequence, sent: Date.now() };
  }
  const admission = await adapter.call("prepareWaveformOpen", input);
  const { isCurrent = () => true, pendingRefresh } = selection;
  // The screen only knows dispatch time, which bounds the Host's token lifetime.
  const unexpired = () => !input.order || Date.now() < input.order.sent + WAVEFORM_OPEN_MS;
  async function open(target) {
    while (unexpired() && isCurrent()) {
      const refresh = pendingRefresh?.();
      // Open in the same turn as the last check, including on alias retry.
      if (!refresh) return adapter.openScreen(target, options);
      await refresh;
    }
  }
  let opened = false;
  try {
    if (admission.superseded) return;
    opened = await open(admission.file);
    if (!opened && admission.file !== file) opened = await open(file);
    return opened;
  } finally {
    if (!opened && admission.token !== undefined) {
      await adapter.call("clearWaveformOpen", { file, token: admission.token }).catch(() => {});
    }
  }
}

// A full Host path can exceed the storage key's 128 byte limit. The value for
// a scoped key also carries its file so a hash collision cannot restore another view.
// Only the plugin host still reads these keys of earlier versions (see `circuitStates`).
export function circuitStorageKey(key, file) {
  let hash = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode(fileKey(file))) {
    hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
  }
  return key + ":" + hash.toString(16);
}

/**
 * The run of a circuit file (`file`, `runId`) a result signal or the stored last result
 * points at. Null for anything else. `at` is when a circuit screen published it (ms); of
 * two results the later one is the newer. A run may also carry the elapsed time observed
 * when it finished, and `outside` if no screen started it: a waveform screen need not
 * switch to it (see `chooseWaveformRun`).
 */
export function resultPointer(value) {
  if (!value || typeof value !== "object") return null;
  const at = Number.isFinite(value.at) && value.at > 0 ? { at: value.at } : {};
  const elapsedMs = value.elapsedMs ?? value.timing?.elapsedMs;
  const duration = Number.isFinite(elapsedMs) && elapsedMs >= 0 ? { elapsedMs } : {};
  return text(value.file) && text(value.runId)
    ? { file: value.file, runId: value.runId, ...at, ...duration, ...outsideMark(value) } : null;
}

const outsideMark = run => (run.outside === true ? { outside: true } : {});

/** The last run a screen started, by its attempt or else its result. */
export const screenRunId = (attempt, result) => [attempt, result].find(run => run && !run.outside)?.runId ?? null;

const publishedAt = result => result?.at ?? 0;

/** Whether two results point at the same run, whenever they were published. */
export function sameResult(a, b) {
  return Boolean(a && b) && a.runId === b.runId && sameFile(a.file, b.file);
}

/** Progress selects the status, while the run list supplies the recorded channels. */
export function waveformRunSelection(selected, file, progress) {
  const run = selected?.state === "completed" || (recordedTime(selected) !== null
    && (activeRun(selected) || selected.state === "canceled") && selected.channels?.length) ? selected : null;
  const matches = selected && sameResult(progress, { file, runId: selected.runId })
    && (activeRun(selected) || progress.state === selected?.state);
  const status = matches ? progress : selected?.waveFile ? null : selected;
  return { run: selected?.resultError ? null : run, status };
}

export function renamedSweepForm(form, document, scope, { name, newName }) {
  if (!form.key) return form;
  // A restored sweep can carry a key from an earlier screen version.
  let target;
  try { target = JSON.parse(form.key); } catch { return form; }
  if (!target) return form;
  if (target.op === "setVariable" && target.in === scope && target.name === name) {
    target.name = newName;
  } else if (scope && target.op === "setParameter" && target.key === name) {
    const body = target.in ? ownEntry(document.subcircuits, target.in) : document;
    if (ownEntry(body?.parts, target.id)?.definition !== scope) return form;
    target.key = newName;
  } else return form;
  return { ...form, key: JSON.stringify(target) };
}

export function sweepInterval({ from, to }, { outputStart_s = 0, stopTime_s }) {
  // Display seconds in ms (×10³). Only convert typed ms back to seconds.
  return {
    from: from ?? String(parseSI(outputStart_s + "k")),
    to: to ?? String(parseSI(stopTime_s + "k")),
    from_s: from == null ? outputStart_s : parseSI(from + "m"),
    to_s: to == null ? stopTime_s : parseSI(to + "m"),
  };
}

export function recordedTime(run) {
  const time = run?.writtenTime;
  return Number.isFinite(time) && time >= 0 ? time : null;
}

export function waveformTimeRange(run) {
  const start = run?.outputStart ?? 0;
  return run?.stopTime > start && (run.outputStart !== undefined || activeRun(run) || run.state === "canceled")
    ? [start, run.stopTime] : run?.timeRange;
}

export function canRefreshWave(live, request = live) {
  return !live.closed && !live.drag && live.seq === request.seq && live.runKey === request.runKey;
}

export const WAVE_POINT = Object.freeze({
  format: "f64le", bytes: 24, row: 0, t_s: 8, value: 16,
  compact: Object.freeze({ bytes: 18, row: 0, t_s: 2, value: 10 }),
});

// Decode only current replies. Empty channels keep their original points array.
function unpackWavePoints(trace) {
  for (const channel of trace.channels) {
    if (typeof channel.points !== "string") continue;
    let bytes;
    if (Uint8Array.fromBase64) {
      bytes = Uint8Array.fromBase64(channel.points);
    } else {
      const raw = atob(channel.points);
      bytes = new Uint8Array(raw.length);
      for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    }
    const data = new DataView(bytes.buffer);
    const base = channel.rowBase;
    const compact = base !== undefined;
    const layout = compact ? WAVE_POINT.compact : WAVE_POINT;
    const points = new Array(bytes.length / layout.bytes);
    for (let i = 0; i < points.length; i++) {
      const offset = i * layout.bytes;
      points[i] = {
        row: compact ? base + data.getUint16(offset, true) : data.getFloat64(offset + layout.row, true),
        t_s: data.getFloat64(offset + layout.t_s, true),
        value: data.getFloat64(offset + layout.value, true),
      };
    }
    if (compact) delete channel.rowBase;
    channel.points = points;
  }
}

/** Read visible traces and any missing extrema as one update of the current view. */
export async function readWaveFrame(call, params, current, extremaQuery) {
  if (!current()) return null;
  const trace = await call("wave", { ...params, pointFormat: WAVE_POINT.format, compactRows: true });
  if (!current()) return null;
  unpackWavePoints(trace);
  const query = extremaQuery(trace);
  const extrema = query ? await call("wave", { ...params, ...query }) : null;
  return current() ? { trace, extrema } : null;
}

/** Resolve the recorded circuit using the waveform path's original spelling. */
export async function recordedCircuit(call, waveFile) {
  const match = /^(.*[\\/])runs[\\/][^\\/]+[\\/][\d-]+[\\/]result\.litzwave$/i.exec(waveFile);
  if (!match) return null;
  const [, directory] = match;
  try {
    const { circuit } = await call("waveInfo", { waveFile });
    return text(circuit) && !/[\\/:]/.test(circuit) && circuit !== "." && circuit !== ".." ? directory + circuit : null;
  } catch {
    return null;
  }
}

/** Runs of a circuit share its time view; an opened waveform file has its own identity. */
export function waveViewSourceKey(source) {
  if (text(source?.waveFile)) return `wave:${source.waveFile}`;
  return text(source?.file) ? `circuit:${fileKey(source.file)}` : null;
}

/** Report the attempt even before the core assigns it a run ID. */
export function runSignal(file, run) {
  if (!text(file) || (!run?.attempt && !text(run?.runId))) return null;
  const attempt = run.attempt ? { attempt: run.attempt } : {};
  const timing = run.timing ? { timing: run.timing } : {};
  const receipt = { ...(text(run.runId) ? { runId: run.runId } : {}), ...outsideMark(run) };
  if (run.state === "completed" && receipt.runId) return { type: "result", file, ...receipt, ...attempt, ...timing };
  const timed = Number.isFinite(run.simulatedTime) && run.stopTime > 0;
  return {
    type: "progress", file, ...receipt, ...attempt, state: run.state,
    ...(recordedTime(run) !== null ? { writtenTime: run.writtenTime } : {}),
    progress: timed ? Math.min(1, Math.max(0, run.simulatedTime / run.stopTime)) : null, ...timing,
  };
}

/** The working revision of the circuit a screen edits; the waveform screen marks older results with it. */
export function circuitSignal(file, revision, simulationRevision) {
  return text(file) && text(revision) ? { type: "circuit", file, revision,
    ...(text(simulationRevision) ? { simulationRevision } : {}) } : null;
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
    case "showExamples": return { type: "showExamples" };
    case "result": {
      const result = resultPointer(message);
      return result && { type: "result", ...result,
        ...(message.replay === true ? { replay: true } : message.stored === true ? { stored: true } : {}) };
    }
    case "circuit": return circuitSignal(message.file, message.revision, message.simulationRevision);
    case "circuitQuery": return text(message.file) ? { type: "circuitQuery", file: message.file } : null;
    case "latestRun": return text(message.file) ? { type: "latestRun", file: message.file,
      ...(text(message.runId) && RUN_STATES.includes(message.state) ? { runId: message.runId, state: message.state } : {}) } : null;
    case "runsRemoved": return text(message.file) ? { type: "runsRemoved", file: message.file } : null;
    case "waveReady": return text(message.file) ? { type: "waveReady", file: message.file } : null;
    case "waveQuery":
      return text(message.file) && text(message.partPath)
        ? { type: "waveQuery", file: message.file, partPath: message.partPath } : null;
    case "waveTargets": {
      const { file, partPath, runId, names, graphs } = message;
      return text(file) && text(partPath) && (runId === null || text(runId))
        && Array.isArray(names) && names.every(text)
        && Array.isArray(graphs) && graphs.every(g => Number.isSafeInteger(g?.id) && typeof g.label === "string")
        ? { type: "waveTargets", file, partPath, runId, names, graphs } : null;
    }
    case "addSignal": {
      const { file, runId, name, graphId } = message;
      return text(file) && text(runId) && text(name) && (graphId === null || Number.isSafeInteger(graphId))
        ? { type: "addSignal", file, runId, name, graphId } : null;
    }
    case "revealSignal":
      return text(message.file) && text(message.partPath)
        ? { type: "revealSignal", file: message.file, partPath: message.partPath } : null;
    case "progress": {
      const runId = text(message.runId) ? message.runId : null;
      const attempt = text(message.attempt?.id) && Number.isFinite(message.attempt.at)
        ? { id: message.attempt.id, at: message.attempt.at } : null;
      if (!text(message.file) || (!runId && !attempt) || !RUN_STATES.includes(message.state)) return null;
      const progress = Number.isFinite(message.progress) ? Math.min(1, Math.max(0, message.progress)) : null;
      const timing = message.timing;
      const clock = timing && [timing.at, timing.startedAt, timing.revealAt, timing.elapsedMs].every(Number.isFinite);
      const times = timing?.stopTime > 0 && Number.isFinite(timing.stopTime) && Number.isFinite(timing.simulatedTime);
      return { type: "progress", file: message.file, ...(runId ? { runId } : {}), ...(attempt ? { attempt } : {}),
        state: message.state, progress, ...outsideMark(message),
        ...(recordedTime(message) !== null ? { writtenTime: message.writtenTime } : {}),
        ...(clock ? { timing: {
          at: timing.at, startedAt: timing.startedAt, revealAt: timing.revealAt, elapsedMs: Math.max(0, timing.elapsedMs),
          simulatedTime: times ? timing.simulatedTime : null, stopTime: times ? timing.stopTime : null,
          remaining: Number.isFinite(timing.remaining) && timing.remaining > 0 ? timing.remaining : null,
        } } : {}),
      };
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

/** Prefer a working revision only while an editor for this file still answers. */
export function watchCircuitRevision(adapter, file, update, interval = 2000, wait = REPLAY_WAIT_MS) {
  let closed = false;
  let received = 0;
  let timer;
  let disk = null;
  let unsubscribe;
  try {
    unsubscribe = adapter.channel?.subscribe?.(message => {
      const signal = readSignal(message);
      if (closed || signal?.type !== "circuit" || !sameFile(file, signal.file)) return;
      received += 1;
      update(signal.revision, signal.simulationRevision, true);
    });
  } catch { /* if the channel is unavailable, inspect the saved file */ }

  function check() {
    const before = received;
    const asked = postSignal(adapter.channel, { type: "circuitQuery", file });
    timer = setTimeout(async () => {
      if (received === before) {
          const diskHint = disk ? { expectedDiskRevision: disk.diskRevision } : {};
        try {
          const reply = await adapter.call("inspect", { file, ...diskHint });
          if (!reply.unchanged) disk = reply;
        } catch { disk = null; }
        if (!closed && received === before) update(disk?.revision ?? null, disk?.simulationRevision);
      }
      if (!closed) timer = setTimeout(check, interval);
    }, asked ? wait : 0);
  }
  check();
  return () => {
    closed = true;
    clearTimeout(timer);
    try { unsubscribe?.(); } catch { /* the Host already dropped the subscription */ }
  };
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
    postSignal(channel, { type: "result", ...result,
      ...(stored ? { stored: true } : {}) });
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
    // The plugin host keeps each circuit's last result (see `circuitStates`).
    adapter.call?.("saveCircuitResult", { result: last }).catch(() => {});
    return publishResult(adapter, last, wait);
  }
  return {
    /** A completed run to show now. */
    publish,
    /** A polled state of the run: every state goes to the open screens, a completed run is published once. */
    report(file, run) {
      const signal = runSignal(file, run);
      if (!signal) return Promise.resolve(false);
      if (signal.type !== "result") return Promise.resolve(postSignal(adapter.channel, signal));
      // A run ID is unique only in its circuit's folder, so the circuit file is part of what was published.
      if (sameResult(reported, signal)) return Promise.resolve(false);
      reported = resultPointer(signal);
      if (signal.timing) postSignal(adapter.channel, { ...signal, type: "progress", state: "completed" });
      return publish(signal);
    },
    /** The answer to a waveform screen that just mounted. */
    replay: signal => {
      if (signal?.type === "progress") postSignal(adapter.channel, signal);
      if (signal?.type === "result" && signal.timing && sameResult(signal, last)) {
        postSignal(adapter.channel, { ...signal, type: "progress", state: "completed" });
      }
      return postSignal(adapter.channel, last && { type: "result", ...last, replay: true });
    },
  };
}

/** How long a mounting waveform screen lets the circuit screens answer before it shows the stored result. */
export const REPLAY_WAIT_MS = 200;

function compareResultKeys(a, b) {
  return a[0] - b[0] || a[1] - b[1] || a[2] - b[2] || (a[3] > b[3]) - (a[3] < b[3]);
}

/**
 * Start restore before sending hello. The initial window collects signals and the
 * stored pointer, then shows only the greatest candidate. A late storage reply goes
 * through the same comparison as a late signal. The timer also ends the window if
 * storage never answers.
 *
 * Publication time sorts first. At the same time, successful live saves follow their
 * notification order and supersede the initial storage snapshot. The saved pointer still
 * beats replays and unconfirmed notifications, which use identity to break ties.
 * `readCircuit(file)` answers the circuit's own last result, which the plugin host keeps.
 */
export function resultSession(storage, onAccepted, file, readCircuit) {
  let shown = null;
  let initial = null;
  let opens = 0;
  let savedOrder = 0;

  function accept(candidate) {
    if (!candidate || (shown && compareResultKeys(candidate.key, shown.key) <= 0)) return null;
    const { pointer } = candidate;
    const repeated = shown && pointer.at === shown.pointer.at && sameResult(pointer, shown.pointer);
    shown = candidate;
    if (repeated) return null;
    opens += 1;
    onAccepted?.(pointer, opens);
    return pointer;
  }

  function offer(value, source) {
    const pointer = resultPointer(value);
    if (!pointer || (file && !sameFile(file, pointer.file))) return null;
    const saved = source === "live" && value.stored === true;
    const identity = JSON.stringify([fileKey(pointer.file), pointer.runId]);
    const candidate = { key: [publishedAt(pointer), saved || source === "storage" ? 2 : 1, saved ? ++savedOrder : 0, identity], pointer };
    if (!initial) return accept(candidate);
    if (!initial.best || compareResultKeys(candidate.key, initial.best.key) > 0) initial.best = candidate;
    return null;
  }

  async function readStored(read) {
    try {
      return await read();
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
      void readStored(() => storage.get(RESULT_KEY)).then(stored => offer(stored, "storage"));
      if (file && readCircuit) void readStored(() => readCircuit(file)).then(stored => offer(stored, "storage"));
      await delay(wait);
      initial = null;
      return accept(window.best);
    },
  };
}

/**
 * What a `fileOpen` prop asks of the circuit screen, given the `fileOpen` it last acted
 * on (`handled`). A new `request` opens the circuit. Litzio repeats a request on
 * remount, when nothing has been handled. On rename or move it repeats the request
 * with the new path (`moved`, from the old one).
 */
export function fileOpenRequest(fileOpen, handled) {
  if (!fileOpen || !Number.isFinite(fileOpen.request) || !text(fileOpen.path)) return null;
  if (fileOpen.actionId !== OPEN_CIRCUIT_ACTION
      && !(fileOpen.actionId === "" && /\.litzsim$/i.test(fileOpen.path))) return null;
  if (fileOpen.request !== handled?.request) return { kind: "circuit", path: fileOpen.path };
  return fileOpen.path !== handled.path ? { kind: "moved", from: handled.path, path: fileOpen.path } : null;
}

/** The folder of a circuit file with its trailing separator, for a request about all runs in it. */
export function circuitFolder(file) {
  return file.slice(0, file.length - fileName(file).length);
}

/**
 * The run list of a circuit holds the runs of its file name in its folder, so after a
 * rename or move the runs of the old name drop out of it. Given the old folder's runs,
 * one notice says how many; none when there are none.
 */
export function movedRunsNotice(from, to, runs) {
  const name = fileName(from);
  const left = (runs ?? []).filter(run => text(run?.circuit) && fileKey(run.circuit) === fileKey(name));
  if (!left.length) return null;
  const kept = left.filter(run => run.pinned || run.name).length;
  const moved = fileKey(circuitFolder(from)) !== fileKey(circuitFolder(to));
  return {
    id: `moved:${fileKey(to)}`, severity: "warning",
    message: `${moved ? "옮기기 전 폴더" : "이전 이름"}의 ${name} 실행 ${left.length}개${kept ? `(고정하거나 이름을 붙인 ${kept}개 포함)` : ""}는 실행 선택에 나오지 않습니다. ${moved ? "그 폴더" : "회로 폴더"}의 runs에 남아 있습니다.`,
  };
}

/**
 * The waveform screen keeps a completion announcement alongside its result. Other
 * results clear only the matching run's progress.
 */
export function progressAfterResult(progress, signal) {
  return progress && progress.state !== "completed" && sameResult(resultPointer(signal), progress) ? null : progress;
}

/** Keep the newest attempt's status independent of the waveform result being shown. */
export function receiveRunProgress(current, signal, at) {
  const sameAttempt = current?.attempt && signal.attempt
    ? current.attempt.id === signal.attempt.id && sameFile(current.file, signal.file)
    : text(current?.runId) && text(signal.runId) && sameResult(current, signal);
  if (sameAttempt && ((!activeRun(current) && activeRun(signal))
    || (current.timing?.at ?? 0) > (signal.timing?.at ?? 0))) return current;
  const previous = current?.attempt?.at ?? current?.timing?.startedAt;
  const incoming = signal.attempt?.at ?? signal.timing?.startedAt;
  if (!sameAttempt && previous > incoming) return current;
  return { ...signal, at };
}

/** A run that last reported `running` this long ago lost its circuit screen; stop showing progress. */
export const PROGRESS_EXPIRES_MS = 3000;

/** Older runs only have the document revision. Unknown inputs give no verdict. */
export function matchesCircuit(run, circuitRevision, simulationRevision) {
  const [recorded, current] = text(run?.simulationRevision)
    ? [run.simulationRevision, simulationRevision] : [run?.revision, circuitRevision];
  return text(recorded) && text(current) ? recorded === current : null;
}

/**
 * The waveform header's run state: progress of an active run, a failure, and whether
 * the shown result is older than the circuit or of other values than it as it is now (`circuitRevision` is the
 * working revision of the result's circuit, or null when nobody knows it).
 */
export function resultStatus({ run, circuitRevision, simulationRevision, progress, now }) {
  const status = [];
  const active = progress && ["running", "stopping"].includes(progress.state) && now - progress.at < PROGRESS_EXPIRES_MS;
  if (active) {
    status.push({ tone: "progress", label: progress.state === "stopping" ? "중지하는 중"
      : progress.progress === null ? "실행 중" : `실행 중 ${Math.round(progress.progress * 100)}%` });
  } else if (progress?.state === "failed") status.push({ tone: "error", label: "실행 실패 · 이전 결과 표시" });
  if (matchesCircuit(run, circuitRevision, simulationRevision) === false) {
    // A single run compares other values of the circuit it was started from.
    const base = run.grouped ? null : run.case?.baseSimulationRevision;
    status.push(text(base) && base === simulationRevision
      ? { tone: "warning", label: "회로와 다른 값", detail: "저장된 회로와 다른 값으로 실행한 결과입니다." }
      : { tone: "warning", label: "이전 결과 · 회로가 바뀜" });
  }
  return status;
}

// Graphs, their signals and axes, the time range, the cursors and the chosen run of the
// waveform screen are screen state. The plugin host remembers them per circuit (see
// `circuitStates`) because Litzio mounts the screen anew when it moves to another window,
// and a waveform window is set up once. Earlier versions stored them under this key.
export const WAVE_VIEW_KEY = "waveformView";
export const MAX_GRAPHS = 16;
const MAX_SIGNALS = 32;

// Keep the reply small even with long legend labels (the screen channel allows 4 KiB).
export function waveTargets(file, partPath, run, graphs) {
  const names = (run?.channels ?? []).filter(channel => channel.partPath === partPath).map(channel => channel.name);
  return { type: "waveTargets", file, partPath, runId: run?.runId ?? null, names,
    graphs: graphs.map(({ id, signals }, index) => {
      const label = Array.from(signals.slice(0, 3).map(plotSignalLabel).join(", "));
      const short = label.slice(0, 22).join("") + (label.length > 22 || signals.length > 3 ? "…" : "");
      return { id: id ?? index + 1, label: short };
    }) };
}

// Match the current recording choices to the run by identity, never by suffix or unit.
export function measurementTargets(targets, measurements, quantity) {
  const configured = Object.entries(measurements).filter(([, m]) =>
    m.partPath === targets.partPath && (!quantity || m.quantity === quantity)).map(([name]) => name);
  const names = targets.names.filter(name => configured.includes(name));
  return { ...targets, names, title: names.length === 1 ? names[0] : configured.join(", ") };
}

// Buttons on the same part share an outstanding query. Only the last open button can publish it.
export function measurementLookup() {
  const pending = new Map();
  let active;
  return {
    cancel() { active = null; },
    async open(button, load, show) {
      if (active?.anchor === button.anchor) return;
      active = button;
      const { partPath, quantity } = button;
      if (!pending.has(partPath)) {
        pending.set(partPath, load(partPath).finally(() => pending.delete(partPath)));
      }
      try {
        const [targets, { recordedMeasurements }] = await pending.get(partPath);
        if (active === button) show({ ...button, targets: measurementTargets(targets, recordedMeasurements, quantity) });
      } catch (error) {
        if (active === button) show({ ...button, error: failureText(error) });
      }
    },
  };
}

export function signalActions(targets, add) {
  if (!targets?.runId || !targets.names.length) return [];
  const { names, graphs } = targets;
  const destinations = (name, index) => [...graphs, null].map((graph, i) => ({
    id: `add-signal-${index}-${i}`, icon: null,
    label: graph ? `그래프 ${i + 1}${graph.label ? " · " + graph.label : ""}` : "새 그래프에 추가",
    disabled: !graph && graphs.length >= MAX_GRAPHS,
    run: () => add(name, graph?.id ?? null),
  }));
  const children = names.length === 1 ? destinations(names[0], 0) : names.map((name, index) => ({
    id: `signal-${index}`, label: name, icon: null, children: destinations(name, index),
  }));
  return [{ id: "add-signal", label: "파형에 추가", icon: null, group: "waveform", children }];
}

// A newly opened waveform tab announces readiness after restoring both run and graphs.
function queryWaveTargets({ channel }, file, partPath, wait) {
  return new Promise(resolve => {
    let unsubscribe;
    const ask = () => postSignal(channel, { type: "waveQuery", file, partPath });
    const finish = value => {
      clearTimeout(timer);
      unsubscribe?.();
      resolve(value);
    };
    const timer = setTimeout(() => finish(null), wait);
    unsubscribe = channel?.subscribe?.(message => {
      const reply = readSignal(message);
      if (!sameFile(reply?.file, file)) return;
      if (reply.type === "waveReady") ask();
      if (reply.type === "waveTargets" && reply.partPath === partPath) finish(reply);
    });
    if (!ask()) finish(null);
  });
}

export async function circuitWaveTargets(adapter, file, partPath, latest) {
  const shown = await queryWaveTargets(adapter, file, partPath, REPLAY_WAIT_MS);
  if (shown) return shown;
  const [{ runs }, { view }, result] = await Promise.all([
    adapter.call("runs", { file }), waveViewSession(adapter.call, file).restore(),
    latest?.state === "completed" ? latest : resultSession(adapter.storage, null, file, circuitResult(adapter.call)).restore(),
  ]);
  // The run the waveform tab would show, including the one it remembers (see `restoreRun` in waveform.jsx).
  const { runId } = chooseWaveformRun(runs, {
    current: view?.run ? { file, ...view.run } : null,
    circuitFile: file, preferred: result?.runId, attemptId: screenRunId(latest, result),
  });
  const { run } = waveformRunSelection(runs.find(item => item.runId === runId), file);
  return waveTargets(file, partPath, run, run ? keepSignals(view?.graphs ?? [newWaveGraph()], run.channels) : []);
}

export async function addCircuitSignal(adapter, targets, name, graphId) {
  const { file, partPath, runId } = targets;
  if (!await openCircuitWaveform(adapter, file, undefined, { ifAbsent: true, preserveFocus: true })) {
    throw new Error("파형 탭을 옆에 열 수 없습니다. 파형 보기로 먼저 열어 주세요.");
  }
  const ready = await queryWaveTargets(adapter, file, partPath, 5000);
  if (ready?.runId !== runId || !ready.names.includes(name)
      || (graphId !== null && !ready.graphs.some(graph => graph.id === graphId))) {
    throw new Error("실행과 그래프를 확인한 뒤 다시 추가하세요.");
  }
  if (!postSignal(adapter.channel, { type: "addSignal", file, runId, name, graphId })) {
    throw new Error("파형 화면에 신호를 보낼 수 없습니다.");
  }
}

const numberOrNull = value => (Number.isFinite(value) ? value : null);
const range = value => (Array.isArray(value) && value.length === 2 && value.every(Number.isFinite) && value[0] < value[1]
  ? [value[0], value[1]] : null);

function waveAxis(stored) {
  const value = stored && typeof stored === "object" ? stored : {};
  const [min, max] = [numberOrNull(value.min), numberOrNull(value.max)];
  const manual = value.auto === false && min !== null && max !== null && min < max;
  return { auto: !manual, min: manual ? min : null, max: manual ? max : null, step: value.step > 0 && Number.isFinite(value.step) ? value.step : null };
}

export function newWaveGraph(signals = []) {
  return { signals, settings: { major: true, minor: false, left: waveAxis(), right: waveAxis() } };
}

export function removeWaveGraph(graphs, id) {
  if (graphs.length === 1 && graphs[0].id === id) return [{ ...graphs[0], signals: [] }];
  return graphs.filter(graph => graph.id !== id);
}

const runIdOrNull = value => (text(value) ? value : null);
/** The run a waveform screen showed (see `chooseWaveformRun`). Its circuit is the view's own. */
function waveRunChoice(value) {
  return text(value?.runId)
    ? { runId: value.runId, attemptId: runIdOrNull(value.attemptId), previousId: runIdOrNull(value.previousId),
      ...(value.picked === true ? { picked: true } : {}) } : null;
}

/** The file is relative to the waveform tab's circuit directory, with "/" separators. */
function relativeRunRef(value) {
  if (!text(value?.file) || !text(value?.runId)) return null;
  const file = value.file.replaceAll("\\", "/");
  return !file.startsWith("/") && !/[:\u0000]/.test(file) && /\.litzsim$/i.test(file)
    ? { file, runId: value.runId } : null;
}

/** A stored waveform view with every missing or malformed part dropped or replaced by its default. */
export function waveViewSettings(stored) {
  const value = stored && typeof stored === "object" && !Array.isArray(stored) ? stored : {};
  const graphs = (Array.isArray(value.graphs) ? value.graphs : []).filter(graph => graph && typeof graph === "object")
    .slice(0, MAX_GRAPHS).map(graph => {
      const names = new Set();
      const signals = (Array.isArray(graph.signals) ? graph.signals : []).flatMap(signal => {
        if (!text(signal?.name)) return [];
        const runRef = relativeRunRef(signal.runRef);
        if (signal.runRef != null && !runRef) return [];
        const identity = JSON.stringify([signal.name, runRef]);
        if (names.has(identity)) return [];
        names.add(identity);
        return [renamePlotSignal({
          name: signal.name, unit: typeof signal.unit === "string" ? signal.unit : "", axis: signal.axis === "right" ? "right" : "left",
          color: signal.color, ...(runRef ? { runRef } : {}),
        }, signal.label)];
      }).slice(0, MAX_SIGNALS);
      const settings = graph.settings && typeof graph.settings === "object" ? graph.settings : {};
      return {
        signals: restoreTraceColors(signals),
        settings: { major: settings.major !== false, minor: settings.minor === true, left: waveAxis(settings.left), right: waveAxis(settings.right) },
      };
    });
  const [view, full, cursor] = [range(value.view), range(value.full), Array.isArray(value.cursor) && value.cursor.length === 2
    && value.cursor.every(Number.isFinite) ? [...value.cursor] : null];
  return {
    graphs: graphs.length ? graphs : [newWaveGraph()],
    sourceKey: text(value.sourceKey) ? value.sourceKey : null,
    // The time range is kept together with the whole range it was chosen in (see `keepView`).
    view: view && full ? view : null,
    full: view && full ? full : null,
    timeStep: value.timeStep > 0 && Number.isFinite(value.timeStep) ? value.timeStep : null,
    showEachTimeAxis: value.showEachTimeAxis === true,
    cursorsOn: value.cursorsOn === true && cursor !== null,
    tableCollapsed: value.tableCollapsed === true,
    pointerOnAllGraphs: value.pointerOnAllGraphs === true,
    showCursorValues: value.showCursorValues === true,
    cursor,
    run: waveRunChoice(value.run),
  };
}

export function defaultWaveCursors([from, to]) {
  return [from + (to - from) / 3, from + (2 * (to - from)) / 3];
}

export function waveTimeView(previous, full, sourceKey) {
  const sameSource = sourceKey !== null && sourceKey === previous.sourceKey;
  return {
    view: sameSource && previous.view ? keepView(previous.view, previous.full, full) : [...full],
    cursor: sameSource && previous.cursor ? previous.cursor.map(t => clamp(t, ...full)) : defaultWaveCursors(full),
  };
}

/** How long a waveform screen waits for its remembered view before it lets the user change the graphs. */
export const VIEW_READ_WAIT_MS = 3000;

/** The per-circuit last result the plugin host keeps (see `circuitStates`). */
export function circuitResult(call) {
  return async file => (await call("readCircuitResult", { file })).result;
}

/**
 * The remembered view of one waveform screen, read and written through the plugin host.
 * `restore` tells a view that is not there (`none`) from one that could not be read
 * (`failed`); a screen must not replace a view it could not read. Saves run in order and
 * answer whether the storage kept the view: the host still hands the last one to a screen
 * that mounts later, in another window too.
 */
export function waveViewSession(call, file, ready) {
  let tail = Promise.resolve();
  const path = file ?? null;
  return {
    /** The stored view; `onWaiting` runs once if it takes longer than `wait` ms. */
    restore(onWaiting, wait = VIEW_READ_WAIT_MS) {
      let settled = false;
      const reading = (async () => {
        try {
          const { view } = await call("readWaveView", { file: path });
          return view ? { status: "found", view: waveViewSettings(view) } : { status: "none", view: null };
        } catch {
          return { status: "failed", view: null };
        } finally {
          settled = true;
        }
      })();
      if (onWaiting) void delay(wait).then(() => { if (!settled) onWaiting(); });
      return reading;
    },
    /** The circuit file moved: drain this session, join the Host's move, then save under the new path. */
    relocate(to) {
      const transferred = tail.then(async () => {
        if (ready && !(await ready)) return false;
        await call("moveWaveView", { from: path, to });
        return true;
      }).catch(() => false);
      return waveViewSession(call, to, transferred);
    },
    save(view) {
      tail = tail.then(async () => {
        if (ready && !(await ready)) return false;
        return (await call("saveWaveView", { file: path, view: waveViewSettings(view) })).stored === true;
      }).catch(() => false);
      return tail;
    },
  };
}

/** What clearing a circuit removes: the removable runs, without the last ones if they are to stay. */
export function clearPlan(circuit, keepLast) {
  const last = new Set(keepLast ? circuit.lastRuns : []);
  const runs = circuit.removable.filter(run => !last.has(run.runId));
  return { circuit, runs, sizeBytes: runs.reduce((total, run) => total + run.sizeBytes, 0), last: circuit.removable.length - runs.length };
}

/**
 * What the clear dialog says beside the count: `removed` when a circuit without its file loses
 * its last run although last runs are to stay, `kept` for the runs that stay. With `asksLast`
 * the dialog has its own check box for the last run.
 */
export function clearNotes(plans, keepLast, asksLast) {
  const total = field => plans.reduce((sum, plan) => sum + plan.circuit[field], 0);
  const single = plans.length === 1;
  const holds = [
    ["keptRuns", "고정하거나 이름을 붙인 실행"], ["activeRuns", "진행 중인 실행"],
    ["batchRuns", "회로가 실행 중이라 비울 수 없는 일괄 실행"], ["nestedRuns", "폴더 안에 따로 실행한 결과가 있는 실행"],
  ].map(([field, label]) => ({ label, count: total(field) })).filter(item => item.count);
  const gone = keepLast ? plans.filter(plan => plan.circuit.fileState === "missing" && plan.runs.length) : [];
  // The last run itself may be one of those that always stay.
  const sure = gone.every(({ circuit, runs, last }) => runs.length + last === circuit.runs);
  const removed = gone.length ? `${single ? "회로 파일이 없어" : `회로 파일이 없는 회로 ${gone.length}개는`} 마지막 실행도 ${sure ? "지웁니다" : "따로 남기지 않습니다"}.` : "";
  const items = [
    !asksLast && plans.some(plan => plan.last) && { text: single ? "마지막 실행" : gone.length ? "나머지 회로의 마지막 실행" : "회로마다 마지막 실행", and: "과", ends: "은" },
    ...holds.map(({ label, count }) => ({ text: `${label} ${count}개`, and: "와", ends: "는" })),
  ].filter(Boolean);
  const kept = items.map(({ text, and, ends }, i) => i === items.length - 1 ? `${text}${ends} 남깁니다.` : `${text}${and} `).join("");
  return { removed, kept };
}
