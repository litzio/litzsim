// Waveform screen decisions that do not draw: axis ticks, ranges, signal placement
// and the default run. Kept free of React so `node --test plugin` can check them.
import { formatSI, parseSI } from "./parts.js";
import { activeRun } from "./run-progress.js";

// Litzio updates the window's root attribute without resizing the canvases.
export function watchPlotTheme(view, redraw) {
  const observer = new view.MutationObserver(redraw);
  observer.observe(view.document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  return () => observer.disconnect();
}

/**
 * Trace colors tell signals apart in light and dark themes. Litzio tokens name roles, not
 * series, so these are the documented token exception (docs/guide/waveform.md, "화면에서 파형 보기").
 */
export const TRACE_COLORS = ["#2f6fdb", "#d4512b", "#1f8f4e", "#8b4fd6", "#c08410", "#12909e", "#c63d86", "#647488"];

/** A value with an SI prefix: `formatValue(2e-4, "s")` is "200 µs"; without a unit, "200µ". */
export function formatValue(value, unit = "", digits = 6) {
  return Number.isFinite(value) ? formatSI(value, { unit, digits }) : "—";
}

/** Keep nearby tick labels distinct while retaining the usual SI prefixes. */
export function tickLabels(values, step, unit = "") {
  const magnitude = Math.max(...values.map(Math.abs));
  let digits = Math.min(17, Math.max(4, Math.floor(Math.log10(magnitude)) - Math.floor(Math.log10(step)) + 1));
  let labels = values.map(value => formatValue(value, unit, digits));
  while (new Set(labels).size < values.length && digits < 17) {
    labels = values.map(value => formatValue(value, unit, ++digits));
  }
  return labels;
}

/** 1, 2 or 5 × 10^k: the smallest such step dividing `span` into at most `count` intervals. */
export function niceStep(span, count) {
  if (!(span > 0) || !(count >= 1)) return 1;
  const raw = span / count;
  const exponent = Math.floor(Math.log10(raw));
  if (!Number.isFinite(exponent)) return raw;
  // Round each decimal step once, including its multiplier.
  return [1, 2, 5, 10].map(m => Number(`${m}e${exponent}`)).find(step => step >= raw * (1 - 1e-9));
}

/** Multiples of `step` inside [low, high], or null when there would be more than `limit`. */
export function ticks(low, high, step, limit = 400) {
  if (!(step > 0) || !(high >= low)) return [];
  const first = Math.ceil(low / step - 1e-9);
  const last = Math.floor(high / step + 1e-9);
  if (last - first + 1 > limit) return null;
  if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last)) return null;
  const values = [];
  for (let k = first; k <= last; ++k) values.push(k === 0 ? 0 : k * step);
  const rounded = values.map(value => Number(value.toPrecision(12)));
  return new Set(rounded).size === values.length ? rounded : values;
}

/** The full-run extremes of the signals on one axis, padded so traces stay inside the frame. */
export function autoRange(extremes) {
  let [low, high] = [Infinity, -Infinity];
  for (const [minimum, maximum] of extremes) {
    if (minimum === null || maximum === null) continue;
    low = Math.min(low, minimum);
    high = Math.max(high, maximum);
  }
  if (!Number.isFinite(low)) return [-1, 1];
  if (low === high) {
    const pad = Math.abs(low) * 0.1 || 1;
    return [low - pad, high + pad];
  }
  const pad = (high - low) * 0.05;
  return [low - pad, high + pad];
}

/** Cache the padded ranges for a signal assignment and the current full-run extrema. */
export function plotRanges(cache, { signals, settings }, extremes) {
  let automatic = cache.get(signals);
  if (!automatic) {
    automatic = {};
    for (const axis of ["left", "right"]) {
      const placed = signals.filter(signal => signal.axis === axis);
      if (placed.length && placed.every(signal => extremes.has(signal.name))) {
        automatic[axis] = autoRange(placed.map(signal => extremes.get(signal.name)));
      }
    }
    cache.set(signals, automatic);
  }
  const ranges = {};
  for (const axis of ["left", "right"]) {
    const set = settings[axis];
    if (!signals.some(signal => signal.axis === axis)) continue;
    ranges[axis] = !set.auto && set.min < set.max ? [set.min, set.max] : automatic[axis];
  }
  return ranges;
}

/** Full view recomputes the automatic ranges for every graph. */
export function resetPlotRanges(cache, graphs) {
  for (const graph of graphs) cache.delete(graph.signals);
}

function nextTraceColor(used, index) {
  return TRACE_COLORS.find(color => !used.has(color)) ?? TRACE_COLORS[index % TRACE_COLORS.length];
}

/** Restore old signal entries in graph order, reserving every saved palette color first. */
export function restoreTraceColors(signals) {
  const used = new Set(signals.map(signal => signal.color));
  return signals.map((signal, index) => {
    if (TRACE_COLORS.includes(signal.color)) return signal;
    const color = nextTraceColor(used, index);
    used.add(color);
    return { ...signal, color };
  });
}

export function addPlotSignal(signals, name, unit) {
  if (signals.some(signal => !signal.runRef && signal.name === name)) return signals;
  const color = nextTraceColor(new Set(signals.map(signal => signal.color)), signals.length);
  return [...signals, { name, unit, axis: "left", color }];
}

export const plotSignalLabel = signal => signal.label ?? signal.name;

export function renamePlotSignal(signal, value) {
  const label = typeof value === "string" ? value.trim() : "";
  const { label: previous, ...original } = signal;
  if (!label || label === signal.name) return previous === undefined ? signal : original;
  return label === previous ? signal : { ...original, label };
}

const TWO_SET_KEYS = {
  ㄱ: "r", ㄲ: "r", ㄳ: "rt", ㄴ: "s", ㄵ: "sw", ㄶ: "sg", ㄷ: "e", ㄸ: "e",
  ㄹ: "f", ㄺ: "fr", ㄻ: "fa", ㄼ: "fq", ㄽ: "ft", ㄾ: "fx", ㄿ: "fv", ㅀ: "fg",
  ㅁ: "a", ㅂ: "q", ㅃ: "q", ㅄ: "qt", ㅅ: "t", ㅆ: "t", ㅇ: "d", ㅈ: "w",
  ㅉ: "w", ㅊ: "c", ㅋ: "z", ㅌ: "x", ㅍ: "v", ㅎ: "g",
  ㅏ: "k", ㅐ: "o", ㅑ: "i", ㅒ: "o", ㅓ: "j", ㅔ: "p", ㅕ: "u", ㅖ: "p",
  ㅗ: "h", ㅘ: "hk", ㅙ: "ho", ㅚ: "hl", ㅛ: "y", ㅜ: "n", ㅝ: "nj", ㅞ: "np",
  ㅟ: "nl", ㅠ: "b", ㅡ: "m", ㅢ: "ml", ㅣ: "l",
};

export function hangulToKeys(text) {
  return text.replace(/[ㄱ-ㅣ가-힣]/g, char => {
    if (char < "가") return TWO_SET_KEYS[char];
    // Unicode orders syllables by initial, vowel (21), then final (28 including none).
    const offset = char.charCodeAt(0) - 0xac00;
    const initial = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"[Math.floor(offset / (21 * 28))];
    const vowel = "ㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣ"[Math.floor(offset / 28) % 21];
    const final = " ㄱㄲㄳㄴㄵㄶㄷㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅄㅅㅆㅇㅈㅊㅋㅌㅍㅎ"[offset % 28];
    return TWO_SET_KEYS[initial] + TWO_SET_KEYS[vowel] + (offset % 28 ? TWO_SET_KEYS[final] : "");
  });
}

export function searchPlotChannels(channels, signals, query) {
  const added = new Set(signals.map(signal => signal.name));
  const term = query.trim().toLowerCase();
  const keys = hangulToKeys(term);
  const matches = value => value.includes(term) || (keys !== term && value.includes(keys));
  return channels.filter(({ name, unit }) => !added.has(name)
    && (matches(name.toLowerCase()) || matches(unit?.toLowerCase() ?? "")));
}

const channelOrder = new Intl.Collator("en", { numeric: true, sensitivity: "base" });
const unitOrder = unit => unit === "V" ? 0 : unit === "A" ? 1 : 2;

// Waveform files carry the full channel name even when there is no circuit snapshot.
export function plotChannelSelection(channels, signals, query, folded = new Set()) {
  const grouped = channels.some(channel => channel.name.includes("/"));
  const searching = query.trim() !== "";
  const byPath = new Map();
  for (const channel of searchPlotChannels(channels, [], query)) {
    const slash = channel.name.lastIndexOf("/");
    const path = slash < 0 ? "" : channel.name.slice(0, slash);
    if (!byPath.has(path)) byPath.set(path, []);
    byPath.get(path).push(channel);
  }
  const groups = Array.from(byPath, ([path, items]) => ({
    path, open: !grouped || searching || !folded.has(path),
    items: items.sort((a, b) => unitOrder(a.unit) - unitOrder(b.unit) || channelOrder.compare(a.name, b.name)),
  })).sort((a, b) => channelOrder.compare(a.path, b.path));
  // The checkbox, selection count and Enter all use the same visible rows.
  const matches = groups.flatMap(group => group.open ? group.items : []);
  const names = new Set(matches.map(channel => channel.name));
  const selected = new Map(signals.filter(signal => !signal.runRef && names.has(signal.name))
    .map(signal => [signal.name, signal]));
  return { grouped, groups, matches, selected };
}

export function changePlotSignals(signals, names, change) {
  return signals.flatMap(signal => signal.runRef || !names.has(signal.name) ? [signal] : change(signal));
}

export function setPlotChannels(signals, channels, checked) {
  if (!checked) return changePlotSignals(signals, new Set(channels.map(channel => channel.name)), () => []);
  return channels.reduce((list, channel) => addPlotSignal(list, channel.name, channel.unit ?? ""), signals);
}

export function toggleSignalAxis(signal) {
  return { ...signal, axis: signal.axis === "left" ? "right" : "left" };
}

export function axisUnits(signals) {
  return [...new Set(signals.map(signal => signal.unit).filter(unit => unit && unit !== "1"))].join(", ");
}

/** Ignore click jitter until a pan or cursor drag starts, then track even a return to the origin. */
export function plotDragDelta(drag, x) {
  const delta = x - drag.x;
  if (!drag.moved && Math.abs(delta) < 4) return null;
  drag.moved = true;
  return delta;
}

export function showsTimeAxis(index, graphCount, showEachTimeAxis) {
  return showEachTimeAxis || index === graphCount - 1;
}

/** Prefer a completed result. A circuit tab can also show a run with only a status. */
export function defaultRun(runs, preferred, circuitFile) {
  const completed = runs.filter(run => run.state === "completed");
  return (completed.find(run => run.runId === preferred) ?? completed[0])?.runId
    ?? (circuitFile ? runs[0]?.runId : null) ?? null;
}

const noResult = run => run.state === "failed" || (run.state === "canceled" && !Number.isFinite(run.writtenTime));

/** Whether run `id` started after `other`, which may be gone from the list (newest first). No `other` is older than any. */
function startedAfter(runs, id, other) {
  if (other == null) return true;
  const [at, otherAt] = [id, other].map(runId => runs.findIndex(run => run.runId === runId));
  if (at < 0) return false;
  if (otherAt >= 0) return at < otherAt;
  const parts = runId => [Number(runId.split("-").slice(0, 2).join("")), Number(runId.split("-")[2] ?? 0)];
  const [[time, number], [otherTime, otherNumber]] = [parts(id), parts(other)];
  return time > otherTime || (time === otherTime && number > otherNumber);
}

/** Whether the user keeps an older run in view. Views of earlier versions say so only by their IDs. */
function keepsOlder(current, attempt) {
  return current?.picked ?? Boolean(attempt && attempt.runId !== current?.runId && !noResult(attempt));
}

/**
 * The run a circuit's waveform tab shows. `attemptId` is the last run a circuit screen
 * started: each is followed once, so a later pick belongs to it, even at publication.
 * A newer run in the list was started elsewhere. It is followed only from the newest
 * result: an older run the user picked (`picked`) stays, and `unseenResult` tells of the
 * other. The choice's `attemptId` is the last run it took into account. Runs of a sweep
 * or an analysis (`grouped`) are shown only when picked.
 */
export function chooseWaveformRun(runs, { current, requested, preferred, circuitFile, attemptId }) {
  const find = id => runs.find(run => run.runId === id);
  const chosen = find(requested);
  const shown = find(current?.runId);
  if (!circuitFile) return { file: circuitFile, runId: (chosen ?? shown)?.runId ?? defaultRun(runs, preferred) };
  const single = runs.filter(run => !run.grouped);
  const isOlder = run => Boolean(run.grouped) || single.some(item => !noResult(item) && startedAfter(runs, item.runId, run.runId));
  const admitted = find(attemptId) && attemptId !== current?.attemptId && startedAfter(runs, attemptId, current?.attemptId);
  const known = admitted ? attemptId : current?.attemptId ?? null;
  if (chosen) {
    const picked = isOlder(chosen);
    let seen = picked && known ? known : single[0]?.runId ?? null;
    // Leaving a run started elsewhere before it ends: its result is still news.
    if (picked && seen !== attemptId && activeRun(find(seen))) seen = single.find(run => !activeRun(run))?.runId ?? null;
    return { file: circuitFile, runId: chosen.runId, attemptId: seen, previousId: current?.previousId, picked };
  }
  const older = keepsOlder(current, find(current?.attemptId));
  if (shown && older && !admitted) return { ...current, file: circuitFile, picked: isOlder(shown) };
  const newest = single[0] && startedAfter(runs, single[0].runId, known) ? single[0] : find(known);
  const isNew = newest && newest.runId !== current?.attemptId;
  let previousId = current?.previousId;
  if (isNew) {
    // Another run can have ended between two reads of the list.
    const between = !older && current?.attemptId && single.find(run => run !== newest && !noResult(run)
      && startedAfter(runs, run.runId, current.attemptId));
    previousId = between?.runId ?? current?.runId;
  }
  const back = isNew || shown === newest ? find(previousId) : shown;
  const run = (newest && !noResult(newest) ? newest : back) ?? single.find(item => !noResult(item));
  return {
    file: circuitFile, runId: run?.runId ?? defaultRun(runs, preferred, circuitFile),
    attemptId: newest?.runId ?? known, previousId, picked: run ? isOlder(run) : false,
  };
}

/**
 * Whether the list (newest first) has a last run that `last`, the core's answer to `latestRun`,
 * is older than: that run was removed elsewhere, or the answer is late. Reading the list tells.
 */
export function outdatedList(runs, last) {
  const newest = runs.find(run => !run.grouped);
  return Boolean(newest) && !(last?.startedAt >= newest.startedAt);
}

/** The last run started elsewhere that ended with a waveform while the user kept an older run in view. */
export function unseenResult(runs, choice) {
  if (!choice?.picked) return null;
  return runs?.find(run => !run.grouped && !activeRun(run) && !noResult(run) && !run.resultError
    && startedAfter(runs, run.runId, choice.attemptId)) ?? null;
}

/**
 * A new run keeps the visible time range where it still has rows; a whole-run view
 * stays whole, so a finished run that is longer or shorter shows all of it.
 */
export function keepView(view, previous, full) {
  const tolerance = (previous[1] - previous[0]) * 1e-9;
  const whole = Math.abs(view[0] - previous[0]) <= tolerance && Math.abs(view[1] - previous[1]) <= tolerance;
  const [from, to] = [Math.max(view[0], full[0]), Math.min(view[1], full[1])];
  return whole || !(from < to) ? [...full] : [from, to];
}

/** A new run keeps every graph and its settings; only signals it did not record leave. */
export function keepSignals(graphs, channels) {
  const names = new Set(channels.map(channel => channel.name));
  const visible = signal => !signal.runRef && names.has(signal.name);
  return graphs.map(graph => (graph.signals.every(visible) ? graph
    : { ...graph, signals: graph.signals.filter(visible) }));
}

const TIME_FIELDS = { from: "시작", to: "끝", step: "눈금 간격" };

/**
 * The typed time axis. Fields the user did not touch arrive as numbers, typed ones as
 * text with the property panel's SI prefixes (`1m`, `200u`); an empty step is automatic.
 * Returns `{ range, step }`, or `{ problems }` with the reason for each refused field.
 */
export function readTimeAxis({ from, to, step }, full) {
  const problems = {};
  const read = (key, value) => {
    const number = typeof value === "number" ? value : parseSI(value);
    if (!Number.isFinite(number)) problems[key] = "숫자 또는 1m, 200u 같은 값을 입력하세요.";
    return number;
  };
  // Formatting and float steps may put an edge a hair outside the run; that is still inside.
  const slack = (full[1] - full[0]) * 1e-9;
  const edges = [read("from", from), read("to", to)];
  ["from", "to"].forEach((key, index) => {
    if (!problems[key] && (edges[index] < full[0] - slack || edges[index] > full[1] + slack)) {
      problems[key] = `실행 구간 ${formatValue(full[0], "s")} – ${formatValue(full[1], "s")} 안의 시각을 입력하세요.`;
    }
  });
  const range = [Math.max(edges[0], full[0]), Math.min(edges[1], full[1])];
  if (!problems.from && !problems.to && !(range[0] < range[1])) problems.to = "끝은 시작보다 늦은 시각이어야 합니다.";
  let chosen = null;
  if (typeof step === "number") chosen = step;
  else if (step?.trim()) {
    chosen = parseSI(step);
    if (!(chosen > 0)) problems.step = "0보다 큰 값을 입력하세요. 비우면 자동입니다.";
  }
  if (!Object.keys(problems).length && chosen !== null && ticks(range[0], range[1], chosen) === null) {
    problems.step = "눈금이 400개를 넘습니다. 더 큰 간격을 입력하세요.";
  }
  return Object.keys(problems).length ? { problems } : { range, step: chosen };
}

/** One line naming each refused time-axis field and why. */
export function timeAxisProblem(problems) {
  return Object.keys(TIME_FIELDS).filter(key => problems[key]).map(key => `${TIME_FIELDS[key]}: ${problems[key]}`).join(" ");
}

/** Scale [from, to] by `factor` about time `at`, inside `full` and no narrower than `minimum`. */
export function zoomRange([from, to], factor, at, full, minimum) {
  const span = Math.min(full[1] - full[0], Math.max(minimum, (to - from) * factor));
  const ratio = to > from ? (at - from) / (to - from) : 0.5;
  return clampRange(at - ratio * span, span, full);
}

/** Shift [from, to] by `shift` seconds without leaving `full`. */
export function panRange([from, to], shift, full) {
  return clampRange(from + shift, to - from, full);
}

function clampRange(from, span, [first, last]) {
  const start = Math.min(Math.max(from, first), last - span);
  return [start, start + span];
}

/** Scale an axis range by `factor` about the value at `fraction` of its height from the bottom. */
export function zoomAxis([low, high], factor, fraction) {
  const at = low + fraction * (high - low);
  return [at + (low - at) * factor, at + (high - at) * factor];
}

const signalsOf = (graph, axis) => graph.signals.filter(signal => signal.axis === axis).map(signal => signal.name).sort().join(",");

/**
 * "Apply to all graphs": grids and automatic choices go to every graph. A typed axis range or step goes only to axes showing the same signals, so the
 * range chosen for one voltage never clips another signal.
 */
export function applyToAll(graphs, sourceId, settings) {
  const source = graphs.find(graph => graph.id === sourceId);
  return graphs.map(graph => {
    if (graph.id === sourceId) return { ...graph, settings };
    const next = { ...graph.settings, major: settings.major, minor: settings.minor };
    for (const axis of ["left", "right"]) {
      const chosen = settings[axis];
      if (signalsOf(source, axis) && signalsOf(graph, axis) === signalsOf(source, axis)) {
        next[axis] = chosen;
        continue;
      }
      next[axis] = { ...next[axis] };
      if (chosen.auto) next[axis].auto = true;
      if (chosen.step === null) next[axis].step = null;
    }
    return { ...graph, settings: next };
  });
}

export const LEFT_VALUE_HINT = "같은 시각의 두 행 중 왼쪽 값은 전환 직전에 따로 계산한 값이 아닐 수 있습니다. 어느 시각이 해당하는지는 기록에 남지 않습니다.";

export function recordingDetail(run) {
  const names = run?.recording?.keptChannels;
  if (!names) return run?.state === "completed" || Number.isFinite(run?.writtenTime)
    ? "이 실행의 파형 기록 방식을 알 수 없습니다." : null;
  return names.length ? names.join(", ") + " · " + LEFT_VALUE_HINT : null;
}

export function waveformChoices(runs, circuitFile) {
  return (circuitFile ? runs : runs?.filter(item => item.state === "completed")) ?? [];
}
