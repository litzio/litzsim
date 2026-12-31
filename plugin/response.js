import { fileKey } from "./rules.js";
import { responseNames } from "./ac-sweep.js";
import { formatSI } from "./parts.js";
import { niceStep, ticks } from "./plot.js";

// Decisions of the response tab. Signals, signs, crossings, margins and reasons are the core's.

export function gainUnit(selection) {
  const unit = role => selection?.signals?.[selection.selected?.[role]]?.unit;
  const a = unit("output"), b = unit("reference");
  if (!a || !b || a === b) return "";
  return b === "1" ? a : a + "/" + b;
}

// Split off whole decades before exponentiation, including when zoomed far out.
export function absoluteGain(db, digits = 3) {
  const decade = Math.floor(db / 20);
  const mantissa = Number((10 ** ((db - decade * 20) / 20)).toPrecision(digits));
  const power = decade + (mantissa === 10 ? 1 : 0);
  const factor = mantissa === 10 ? 1 : mantissa;
  if (power >= -3 && power < 5) return String(Number(factor + "e" + power));
  const exponent = String(power).replace(/[-0-9]/g, c => "⁻⁰¹²³⁴⁵⁶⁷⁸⁹"["-0123456789".indexOf(c)]);
  return (factor === 1 ? "" : factor + "×") + "10" + exponent;
}

export const gainFactor = db => "×" + absoluteGain(Math.abs(db), 2);

/** Keep coordinates in dB. Within a small fraction of a decade, subdivide the visible magnitudes. */
export function gainTicks(low, high, room) {
  const span = high - low, gap = span * .7 / room;
  const marks = [];
  function add(level, digits) {
    if (level < low || level > high || marks.length && level - marks.at(-1).level < gap) return;
    const name = absoluteGain(level, digits);
    if (name !== marks.at(-1)?.name) marks.push({ level, name });
  }
  if (span < 14) {
    const base = 20 * Math.floor(low / 20);
    const a = 10 ** ((low - base) / 20), b = 10 ** ((high - base) / 20);
    const step = niceStep(b - a, room);
    for (const v of ticks(a, b, step) ?? []) {
      if (v > 0) add(base + 20 * Math.log10(v), Math.min(15, Math.max(3, 1 + Math.floor(Math.log10(v)) - Math.floor(Math.log10(step)))));
    }
  } else {
    const factors = gap < 2.9 ? [1, 2, 3, 5, 7] : gap < 6 ? [1, 2, 5] : [1];
    const stride = 20 * Math.ceil(gap / 20);
    for (const base of ticks(low - 20, high, stride) ?? []) {
      for (const factor of factors) add(base + 20 * Math.log10(factor));
    }
  }
  if (!marks.length) add(low + span / 2, 6);
  return marks;
}

export const hertz = value => formatSI(value, { unit: "Hz", digits: 3 });
export const milliseconds = value => formatSI(value, { unit: "s", digits: 3 });
export const quantity = (value, unit, digits = 3) =>
  Number(value.toPrecision(digits)) + (unit && unit !== "1" ? " " + unit : "");
/** "560–680 Hz": the unit once when both ends share it. */
export const between = ([low, high], text = hertz) => {
  const [a, b] = [text(low), text(high)];
  const unit = b.split(" ")[1];
  return (a.endsWith(" " + unit) ? a.split(" ")[0] : a) + "–" + b;
};

const samePair = (a, b) => a.output === b.output && a.reference === b.reference;

/** Whether `next` may replace what is shown. A late reply must not bring back an earlier state. */
function supersedes(shown, next) {
  if (!shown) return true;
  if (shown.sweepId !== next.sweepId) return next.startedAt >= shown.startedAt;
  if (shown.done || next.done) return next.done;
  const [before, after] = [shown, next].map(sweep => sweep.event?.seq ?? 0);
  return after > before || after === before && !(shown.state === "stopping" && next.state === "running");
}

/**
 * The session after one `readAcSweep` reply. Every reply holds the whole result so far, so a
 * skipped event loses nothing. `base` is the last curve before this sweep, `loads` the values a
 * periodic load can be fixed at. The core finds them at the end of the startup, so until then
 * those of the sweep before stay. `asIs` is false once the core found that the load changes too slowly
 * or unevenly to be measured as it is. A sweep at a fixed load does not repeat it.
 */
export function acceptSweep(session, { sweep, snapshot }) {
  const { result } = session;
  if (!sweep) return result ? {} : session;
  if (!supersedes(result, sweep)) return session;
  const fresh = result?.sweepId !== sweep.sweepId;
  const fixed = sweep.settings?.fixedLoad?.pin;
  const known = session.loads?.some(load => load.pin === fixed) ||
    session.loads && sweep.settings?.periodic === "measure" ? session.loads : null;
  return {
    result: sweep,
    snapshot: snapshot ?? null,
    base: fresh ? result?.rows.length ? result : session.base : session.base,
    loads: sweep.operating ? sweep.operating.loads : fresh ? known : session.loads,
    asIs: sweep.operating?.periodicAvailable ?? (!fresh || known ? session.asIs : undefined),
  };
}

/** Whether the whole curve is there. From then on it can be read as another response and tuned over. */
export const wholeCurve = result => !!result?.rows.length && (result.done || result.rows.length >= result.settings.points);

/** The earlier result, if it is the same response measured at the same place. */
export function comparable(base, result) {
  return base?.selection && result?.selection && siteKey(base.selection) === siteKey(result.selection) &&
    samePair(base.selection.selected, result.selection.selected) ? base : null;
}

export const needsProjection = (sweep, pair) => !!pair && !!sweep.selection && !samePair(sweep.selection.selected, pair);

export function responseKinds(selection) {
  return [...new Set([...selection.responses.map(r => r.kind), "custom"])].map(kind => ({ kind, label: responseNames[kind] }));
}

/** Measured points in frequency order. Phase is made continuous only across neighbours that have one. */
export function curvePoints({ rows = [], extra = [] }) {
  let shift = 0, last;
  return [...rows, ...extra].sort((a, b) => a.frequency_Hz - b.frequency_Hz).map(row => {
    const raw = row.phase_deg ?? row.unwrappedPhase_deg;
    const measured = row.status !== "failed" && Number.isFinite(row.gain_dB) && Number.isFinite(raw);
    if (!measured) {
      last = undefined;
      return { ...row, measured, gain: null, phase: null };
    }
    if (last !== undefined) shift = Math.round((last - raw) / 360) * 360;
    last = raw + shift;
    return { ...row, measured, gain: row.gain_dB, phase: last };
  });
}

export const isFlagged = point => point.status === "failed" ||
  [point.reasons, point.warnings, point.solverWarnings].some(list => list?.length);

export const reasonNames = {
  limit: "한계에 닿음", gridSensitivity: "지령 변화가 해석 간격에 비해 작음", conductionChanged: "주입 중 소자의 도통이 달라짐",
  amplitude: "주입 크기에 따라 달라짐", unsettled: "정착하지 않음", periodic: "운전점이 주기적으로 변함",
};
const reasonPoints = {
  limit: "한계에 닿은 점", gridSensitivity: "지령 변화가 해석 간격에 비해 작은 점", conductionChanged: "주입 중 소자의 도통이 달라진 점",
  amplitude: "주입 크기에 따라 달라지는 점", unsettled: "정착하지 않은 점",
};
export const reasonTexts = {
  limit: "지령이 한계에 닿아 응답이 달라졌습니다. 주입 크기를 줄여도 풀리지 않았습니다.",
  gridSensitivity: "주입에 따른 PWM 지령 변화가 해석 간격에 비해 작습니다. 회로의 해석 간격을 줄여 다시 측정하세요.",
  conductionChanged: "주입 크기나 방향에 따라 스위치나 다이오드가 켜지는 순서가 달라졌습니다.",
  amplitude: "주입 크기를 최대 세 번 줄였지만 절반으로 줄일 때마다 응답이 달라집니다.",
  unsettled: "더 기다린 뒤에도 앞뒤 두 구간의 값이 맞지 않습니다.",
  periodic: "주입에 따른 응답과 운전점의 변화가 섞입니다.",
};

/** The core says why the size mattered in a warning next to `amplitude`. That cause takes its place. */
export function pointReasons({ reasons = [], warnings = [] }) {
  const causes = ["gridSensitivity", "conductionChanged"].filter(code => warnings.includes(code));
  return causes.length ? [...reasons.filter(code => code !== "amplitude"), ...causes] : reasons;
}

const span = points => points.length > 1
  ? between([points[0].frequency_Hz, points.at(-1).frequency_Hz]) : hertz(points[0].frequency_Hz);

/** What makes points hard to trust, one group per reason, with the largest difference the core measured. */
export function troubles(points) {
  const groups = Object.keys(reasonPoints).map(code => [code, points.filter(p => pointReasons(p).includes(code))]);
  groups.push(["failed", points.filter(p => p.status === "failed" && !p.reasons?.some(code => reasonPoints[code]))]);
  groups.push(["warning", points.filter(p => p.status !== "failed" && !p.reasons?.length && isFlagged(p))]);
  return groups.filter(([, list]) => list.length).map(([code, list]) => ({
    code, points: list, span: span(list),
    label: `${reasonPoints[code] ?? (code === "failed" ? "측정하지 못한 점" : "경고가 있는 점")} ${list.length}개`,
  }));
}

export function periodText(seconds) {
  return seconds ? milliseconds(seconds) + " 주기로" : "주기적으로";
}

const kinds = {
  phase: { crossing: "gain", status: "phaseMarginStatus", id: "phaseMarginId", value: "phaseMargin_deg", hz: "gainCrossover_Hz" },
  gain: { crossing: "phase", status: "gainMarginStatus", id: "gainMarginId", value: "gainMargin_dB", hz: "phaseCrossover_Hz" },
};

const least = (list, key) => list.reduce((low, c) => !low || c[key] < low[key] ? c : low, null);

/**
 * One margin to show: the smallest one the core confirmed or still estimates. `settled` tells the core's minimum over every crossing from the smallest
 * one confirmed so far, which a crossing still waiting can undercut.
 */
export function margin(result, name) {
  const key = kinds[name];
  const { summary = {}, crossings = [], done = true } = result;
  const own = crossings.filter(c => c.kind === key.crossing);
  const checked = own.filter(c => c.status === "confirmed" || c.status === "range");
  const status = summary[key.status];
  const shape = (c, settled) => ({ status: c.status, settled, count: checked.length, crossing: c,
    value: c[key.value], range: c.range_Hz, frequency: c.frequency_Hz, forDecrease: !!c.gainMarginForDecrease });
  if (status === "confirmed" || status === "range") {
    const crossing = checked.find(c => c.id === summary[key.id]);
    if (crossing) return shape(crossing, true);
  }
  if (status === "none" || status === "notApplicable") return { status, settled: true, count: 0 };
  const smallest = least([...checked, ...own.filter(c => c.status === "estimated")], key.value);
  // Nothing was measured, so there is nothing that could not be checked either.
  return smallest ? shape(smallest, false) : { status: done && result.rows.length ? "unchecked" : "waiting", settled: false, count: 0 };
}

/**
 * A prediction interpolates its crossings, so it has no confirmed crossing to name. The core gives the smallest margin over all of them.
 * When every phase crossing left the measured band and that changed the count, no margin does not mean a safe one.
 */
export function predictedMargin(prediction, name) {
  const { summary } = prediction;
  const key = kinds[name];
  const value = summary[key.value];
  const lost = name === "gain" && prediction.warnings?.some(w => (w.code ?? w) === "phaseCrossingCountChanged");
  return { status: Number.isFinite(value) ? "estimated" : lost ? "lost" : summary[key.status] === "none" ? "none" : "unchecked",
    settled: true, count: prediction[key.crossing + "Crossings"]?.length ?? 0, value, frequency: summary[key.hz],
    forDecrease: name === "gain" && !!summary.gainMarginForDecrease };
}

/** A gain margin is a distance to raise the gain by, unless the core says it is one to lower it by. */
export function decreaseText(m, before) {
  if (!m.forDecrease) return before?.forDecrease ? "이전 값은 이득을 낮출 때" : "";
  return (before && !before.forDecrease ? "새 값은 " : "") + "이득을 낮출 때";
}

export function marginText(m, unit) {
  if (m.status === "none") return "교차 없음";
  if (m.status === "unchecked") return "확인 못함";
  if (m.status === "lost") return "알 수 없음";
  return Number.isFinite(m.value) ? m.value.toFixed(1) + unit : "—";
}
export function crossingText(m) {
  if (m.range) return between(m.range);
  return Number.isFinite(m.frequency) ? hertz(m.frequency) : marginText(m, "");
}
export function marginNote(m, result) {
  if (m.settled || m.status === "waiting") return m.status === "confirmed" || m.status === "range" ? "확정" : "";
  if (m.status === "estimated") return result.done ? "확인 전 중지" : "확인 중";
  if (m.status !== "unchecked") return result.done ? "확인한 곳 중 최소" : "지금까지 최소";
  return result.state === "canceled" ? "확인 전 중지" : "";
}

const diagnostics = {
  possibleTouch: "곡선이 0 dB에 닿는지 넘는지 정할 수 없습니다.",
  unresolved: "다섯 번 측정해도 교차 주파수가 한곳으로 모이지 않았습니다.",
  uncertain: "측정 차이가 커서 교차 주파수를 정할 수 없습니다.",
  missingMeasurement: "교차 근처에 측정하지 못한 점이 있습니다.",
};
/** Why a crossing stayed unchecked. The core has no diagnostic for one it never came to. */
export const uncheckedText = ({ diagnostic }, { state }) => diagnostics[diagnostic] ??
  (state === "canceled" ? "확인하기 전에 측정을 중지했습니다." : state === "completed" ? "" : "확인하기 전에 측정이 끊겼습니다.");

/** The stages of a running sweep, from its last event. A count appears only when the core gave it. */
export function stages(result) {
  const { event, rows, settings, selection, operating } = result;
  const loop = selection?.selected.loopGain;
  const type = event?.type;
  const high = rows.filter(r => r.band === "high").length;
  const highPoints = event?.highPoints ?? high;
  const at = !type || type === "startup" ? operating ? 1 : 0 : high < highPoints ? 1 : rows.length < settings.points ? 2 : 3;
  const total = event?.remaining == null ? null : event.confirmed + event.remaining;
  const names = [
    "기동" + (event?.simulated_s > 0 ? ` ${milliseconds(event.simulated_s)}${at ? "" : "째"}` : ""),
    "고주파" + (!highPoints ? "" : at === 1 ? ` ${high} / ${highPoints}점` : ` ${highPoints}점`),
    "저주파" + (settings.points ? at === 2 ? ` ${rows.length} / ${settings.points}점` : `까지 ${settings.points}점` : ""),
    ...(loop ? ["교차점 확인" + (at === 3 && total ? ` ${event.confirmed} / ${total}곳` : "")] : []),
  ];
  return names.map((label, i) => ({ label, state: i < at ? "done" : i === at ? "now" : "wait" }));
}

export const stageName = result => stages(result).find(stage => stage.state === "now")?.label ?? "마무리";

/** Whether a compensator can be worked out over this sweep. */
export const tunable = result => wholeCurve(result) && result.settings.mode === "loop" && result.state !== "failed" &&
  curvePoints(result).some(p => p.measured);

/** A choice of signals belongs to the place it was made at. A sweep elsewhere starts from its own response. */
export const siteKey = selection => selection ? JSON.stringify([selection.site, selection.injection]) : null;

/** Whether a sweep stopped at startup may settle for another output. A loop has only its own. */
export const canRepick = ({ state, settings, selection }) => state === "blocked" && settings.mode === "transfer" && !!selection;
export const otherPair = (result, choice) => !!choice && canRepick(result) &&
  ["output", "reference"].some(role => choice[role] !== result.selection.selected[role]);

const conditionKeys = ["from_Hz", "to_Hz", "points", "peak", "jobs"];

/** Blank means automatic. A sweep started elsewhere has no form, so its own numbers stand in. */
export function conditionForm({ result, snapshot }) {
  const { settings } = result;
  return Object.fromEntries(conditionKeys.map(key => [key,
    snapshot ? snapshot[key] ?? "" : settings[key] == null ? "" : String(settings[key])]));
}

// A projection changes the ratio, not the group that was measured.
export function conditionKey(file, target) {
  return JSON.stringify([fileKey(file), target.blockId, target.pin, target.net, target.injectAt]);
}

export function conditionLabel(settings, snapshot) {
  const points = snapshot?.points?.trim();
  const automatic = snapshot && conditionKeys.every(key => !snapshot[key]?.trim());
  return hertz(settings.from_Hz) + "–" + hertz(settings.to_Hz)
    + (points ? " · " + points + "점" : "") + (snapshot ? automatic ? " · 자동" : " · 직접" : "");
}

export function circuitConditions(file, target, forms, snapshot = forms.get(conditionKey(file, target)) ?? {}) {
  const settings = conditionSettings({ target, settings: {} }, snapshot);
  return { settings, snapshot };
}

export function conditionProblem(form) {
  return conditionKeys.find(key => form[key]?.trim() && !(Number(form[key]) > 0 && Number.isFinite(Number(form[key]))));
}

/**
 * The request that repeats `result`, with only the conditions the user wrote and at most one load
 * choice. `shown` is the response chosen after it was measured: the core settles for that one.
 */
export function measureSettings({ settings, target }, form, { load, shown } = {}) {
  const { blockId, mode, input, output, periodic, fixedLoad } = settings;
  const pair = shown && { output: shown.output, reference: shown.reference };
  const loop = shown ? shown.loopGain : mode === "loop";
  const request = target ? { target: { ...target, ...pair } }
    : loop ? { blockId, mode: "loop" }
    : { blockId, mode: "transfer", input: shown?.reference ?? input, output: shown?.output ?? output };
  for (const key of conditionKeys) if (form[key]?.trim()) request[key] = Number(form[key]);
  const { fixedLoad: fixed, periodic: choice } = load ?? { periodic, fixedLoad };
  if (fixed) request.fixedLoad = fixed;
  else if (choice === "measure") request.periodic = "measure";
  return request;
}

/** The same request without the load, to ask the core about the conditions alone. */
export const conditionSettings = (result, form) => measureSettings(result, form, { load: {} });

/**
 * Why a prediction may be off when a sampler reads the ripple too. The core corrects direct
 * values from points that carry `sampledFeedback`, and never a goal.
 */
export function rippleAdvice({ rows }, preview, { draft }) {
  const corrected = !draft.goal && rows.some(row => row.sampledFeedback);
  return corrected ? null : preview.advisoryMessage ?? null;
}

/** The gains the core measured with, Kp before Ki: "Kp 0.08 · Ki 80". */
export const gainText = gains => gainEntries(gains)
  .map(([name, value]) => (name === "gain" ? "이득" : name) + " " + gainValue(value)).join(" · ");
const gainEntries = gains => Object.entries(gains ?? {}).sort(([a], [b]) => (b === "Kp") - (a === "Kp"));
const gainValue = value => [value].flat().map(v => shortNumber(String(v))).join(", ");

/** A written number with at most seven digits to read. Formulas and shorter numbers stay as written. */
export function shortNumber(text) {
  const short = text.trim() && Number.isFinite(Number(text)) ? String(Number(Number(text).toPrecision(7))) : text;
  return short.length < text.length && text.length > 10 ? short : text;
}

/**
 * Rows of the record list, newest first, from what the core lists of its kept sweeps. A list of
 * bare IDs tells nothing to choose by, so it gives no rows. The change is against the sweep
 * before it at the same place.
 */
export function recordRows(sweeps) {
  const kept = sweeps.filter(sweep => sweep?.sweepId && sweep.summary).sort((a, b) => b.startedAt - a.startedAt);
  return kept.map((sweep, i) => {
    const { sweepId, startedAt, state, summary, settings: { fixedLoad, periodic } = {} } = sweep;
    const before = kept.slice(i + 1).find(other => other.blockId === sweep.blockId);
    const value = summary.phaseMargin_deg;
    const ended = { blocked: "멈춤", failed: "실패" }[state];
    return { sweepId, startedAt, fixedLoad, periodic, ending: ended, change: recordChange(sweep, before),
      time: new Date(startedAt).toTimeString().slice(0, 5),
      margin: { status: summary.phaseMarginStatus, value, range: summary.gainCrossoverRange_Hz, frequency: summary.gainCrossover_Hz } };
  });
}

function recordChange(sweep, before) {
  if (!before) return "처음";
  const gains = gainEntries(sweep.gains)
    .filter(([name, value]) => before.gains?.[name] !== undefined && String(before.gains[name]) !== String(value))
    .map(([name, value]) => `${gainText({ [name]: before.gains[name] })} → ${gainValue(value)}`);
  if (gains.length) return gains.join(" · ");
  const load = ({ settings }) => JSON.stringify([settings?.fixedLoad ?? null, settings?.periodic === "measure"]);
  return load(sweep) !== load(before) ? "부하만" : "같은 값";
}

export const loadText = ({ value }, unit = "Ω") => quantity(value, unit, 6);

/** Which limit a block reached, such as "PI 출력이 최댓값 0.99". */
export function limitText({ blockId, output, min, max }) {
  const top = Math.abs(output - max) <= Math.abs(output - min);
  return `${blockId} 출력이 ${top ? "최댓값" : "최솟값"} ${quantity(top ? max : min, "", 4)}`;
}

/** Why a sweep ended without a curve. `actions` names what the tab can offer. */
export function stopNotice(sweep, loads) {
  const { reasons, operating, error, state, limits } = sweep;
  if (error?.code === "peakRequired") {
    return { title: "주입 크기를 정할 수 없음", text: "주입 대상 신호의 평균이 0입니다. 주입 크기를 직접 입력하세요.", peak: true };
  }
  if (state !== "blocked") return null;
  if (reasons.includes("limit")) {
    return { title: "지령이 한계에 닿아 측정하지 않음", text: `기동을 마쳐도 ${limits?.length ? limits.map(limitText).join(", ") : "지령이 한계"}에 닿아 있습니다. 운전점을 바꾼 뒤 다시 측정하세요.` };
  }
  if (reasons.includes("periodic")) {
    const [load] = loads ?? [];
    const asIs = operating?.periodicAvailable !== false;
    const cannot = "주기가 20 ms보다 길거나 반복이 일정하지 않아 그대로는 측정할 수 없습니다.";
    if (!load) return { title: `운전점이 ${periodText(operating?.period_s)} 변함`, periodic: true, asIs,
      text: `교류 전원처럼 계속 변하는 신호가 있어 운전점이 하나가 아닙니다. ${asIs ? "‘그대로 측정’을 선택하면 주기 전체에 걸쳐 측정합니다. 안정 여유는 참고만 하세요." : cannot}` };
    const owner = pin => pin.slice(0, pin.lastIndexOf("."));
    const values = load.values.map(value => loadText({ value }, load.unit)).join("과 ");
    return { title: `부하가 ${operating?.period_s ? hertz(1 / operating.period_s) + "로" : "주기적으로"} 변함`,
      text: `${owner(load.source)} 출력이 ${owner(load.pin)} 저항을 ${values} 사이에서 바꿔 운전점이 하나가 아닙니다.${asIs ? "" : " " + cannot}`, periodic: true, asIs };
  }
  const drift = operating?.projectedDrift;
  const advice = drift >= .01
    ? `측정하는 동안에도 약 ${quantity(drift * 100, "", 2)}% 변할 것으로 보여 종료 시각만 늘려서는 해결되지 않을 수 있습니다. 부하와 충전 조건을 확인하거나 측정 조건의 시작 주파수를 올리세요.`
    : "회로의 종료 시각을 늘리세요.";
  return { title: "운전점이 정착하지 않아 측정하지 않음", text: `${operating ? milliseconds(operating.to_s) + "까지 " : ""}기동해도 출력이 일정해지지 않았습니다. ${advice}${canRepick(sweep) ? " 직접 선택에서 다른 분자 신호를 골라 다시 측정할 수도 있습니다." : ""}` };
}
