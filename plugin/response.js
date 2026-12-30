import { responseNames } from "./ac-sweep.js";
import { formatSI } from "./parts.js";

// Decisions of the response tab. Signals, signs, crossings, margins and reasons are the core's.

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
const sameSite = (a, b) => JSON.stringify([a?.site, a?.injection]) === JSON.stringify([b?.site, b?.injection]);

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
 * skipped event loses nothing but the startup waveform, which only its own events carry.
 * `base` is the last curve before this sweep, `loads` the values a periodic load can be fixed at.
 */
export function acceptSweep(session, { sweep, snapshot }) {
  const { result } = session;
  if (!sweep) return result ? {} : session;
  if (!supersedes(result, sweep)) return session;
  const fresh = result?.sweepId !== sweep.sweepId;
  const loads = sweep.operating?.loads ?? [];
  const fixed = sweep.settings?.fixedLoad?.pin;
  const known = session.loads?.some(load => load.pin === fixed) ||
    session.loads && sweep.settings?.periodic === "measure" ? session.loads : null;
  return {
    result: sweep,
    snapshot: snapshot ?? null,
    base: fresh ? result?.rows.length ? result : session.base : session.base,
    trace: sweep.event?.trace ?? (fresh ? null : session.trace),
    loads: loads.length ? loads : fresh ? known : session.loads,
  };
}

/** The earlier result, if it is the same response measured at the same place. */
export function comparable(base, result) {
  return base?.selection && result?.selection && sameSite(base.selection, result.selection) &&
    samePair(base.selection.selected, result.selection.selected) ? base : null;
}

export const needsProjection = (sweep, pair) => !!pair && !!sweep.selection && !samePair(sweep.selection.selected, pair);

export function responseKinds(selection) {
  return [...new Set(selection.responses.map(r => r.kind)), "custom"].map(kind => ({ kind, label: responseNames[kind] }));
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
  limit: "한계에 닿음", amplitude: "교란 크기에 따라 달라짐", unsettled: "정착하지 않음", periodic: "운전점이 주기적으로 변함",
};
const reasonPoints = { limit: "한계에 닿은 점", amplitude: "교란 크기에 따라 달라지는 점", unsettled: "정착하지 않은 점" };
export const reasonTexts = {
  limit: "지령이 한계에 닿아 응답이 달라졌습니다. 교란을 줄여도 풀리지 않았습니다.",
  amplitude: "교란을 세 번까지 줄여도 크기를 절반으로 하면 응답이 달라집니다.",
  unsettled: "더 기다린 뒤에도 앞뒤 두 구간의 값이 맞지 않습니다.",
  periodic: "교란의 응답과 운전점의 변화가 섞입니다.",
};

const span = points => points.length > 1
  ? between([points[0].frequency_Hz, points.at(-1).frequency_Hz]) : hertz(points[0].frequency_Hz);

/** What makes points hard to trust, one group per reason, with the largest difference the core measured. */
export function troubles(points) {
  const groups = Object.keys(reasonPoints).map(code => [code, points.filter(p => p.reasons?.includes(code))]);
  groups.push(["failed", points.filter(p => p.status === "failed" && !p.reasons?.some(code => reasonPoints[code]))]);
  groups.push(["warning", points.filter(p => p.status !== "failed" && !p.reasons?.length && isFlagged(p))]);
  return groups.filter(([, list]) => list.length).map(([code, list]) => ({
    code, points: list, span: span(list),
    label: `${reasonPoints[code] ?? (code === "failed" ? "재지 못한 점" : "경고가 있는 점")} ${list.length}개`,
  }));
}

export function periodText(seconds) {
  return seconds ? milliseconds(seconds) + " 주기로" : "주기적으로";
}

const kinds = {
  phase: { crossing: "gain", status: "phaseMarginStatus", id: "phaseMarginId", value: "phaseMargin_deg", hz: "gainCrossover_Hz" },
  gain: { crossing: "phase", status: "gainMarginStatus", id: "gainMarginId", value: "gainMargin_dB", hz: "phaseCrossover_Hz" },
};

/**
 * One margin to show. `settled` tells the core's minimum over every crossing from the smallest
 * one confirmed so far, which a crossing still waiting can undercut.
 */
export function margin(result, name) {
  const key = kinds[name];
  const { summary = {}, crossings = [], done = true } = result;
  const own = crossings.filter(c => c.kind === key.crossing);
  const checked = own.filter(c => c.status === "confirmed" || c.status === "range");
  const status = summary[key.status];
  const shape = (c, settled) => ({ status: c.status, settled, count: checked.length, crossing: c,
    value: c[key.value], range: c.range_Hz, frequency: c.frequency_Hz });
  if (status === "confirmed" || status === "range") {
    const crossing = checked.find(c => c.id === summary[key.id]);
    if (crossing) return shape(crossing, true);
  }
  if (status === "none" || status === "notApplicable") return { status, settled: true, count: 0 };
  const smallest = checked.reduce((low, c) => !low || c[key.value] < low[key.value] ? c : low, null);
  // Nothing was measured, so there is nothing that could not be checked either.
  return smallest ? shape(smallest, false) : { status: done && result.rows.length ? "unchecked" : "waiting", settled: false, count: 0 };
}

/** A prediction interpolates its crossings, so it has no confirmed crossing to name. */
export function predictedMargin({ summary }, name) {
  const key = kinds[name];
  const value = summary[key.value];
  return { status: Number.isFinite(value) ? "estimated" : summary[key.status] === "none" ? "none" : "unchecked",
    settled: true, count: 0, value, frequency: summary[key.hz] };
}

export function marginText(m, unit) {
  if (m.status === "none") return "교차 없음";
  if (m.status === "unchecked") return "확인 못함";
  return Number.isFinite(m.value) ? m.value.toFixed(1) + unit : "—";
}
export function crossingText(m) {
  if (m.range) return between(m.range);
  return Number.isFinite(m.frequency) ? hertz(m.frequency) : marginText(m, "");
}
export function marginNote(m, result) {
  if (m.settled || m.status === "waiting") return m.status === "confirmed" || m.status === "range" ? "확정" : "";
  if (m.status !== "unchecked") return result.done ? "확인한 곳 중 최소" : "지금까지 최소";
  return result.state === "canceled" ? "확인 전 중지" : "";
}

/** The stages of a running sweep, from its last event. A count appears only when the core gave it. */
export function stages(result) {
  const { event, rows, settings, selection, operating } = result;
  const loop = selection?.selected.loopGain;
  const type = event?.type;
  const at = !type || type === "startup" ? operating ? 1 : 0
    : type === "high" ? 2 : rows.length < settings.points ? 2 : 3;
  const high = rows.filter(r => r.band === "high").length;
  const total = event?.remaining == null ? null : event.confirmed + event.remaining;
  const names = [
    "기동" + (event?.simulated_s > 0 ? ` ${milliseconds(event.simulated_s)}${at ? "" : "째"}` : ""),
    "고역" + (high ? ` ${high}점` : ""),
    `저역까지 ${settings.points}점`,
    ...(loop ? ["교차 확인" + (at === 3 && total ? ` ${event.confirmed} / ${total}곳` : "")] : []),
  ];
  return names.map((label, i) => ({ label, state: i < at ? "done" : i === at ? "now" : "wait" }));
}

export const stageName = result => stages(result).find(stage => stage.state === "now")?.label ?? "마무리";

const conditionKeys = ["from_Hz", "to_Hz", "points", "peak", "jobs"];

/** Blank means automatic. A sweep started elsewhere has no form, so its own numbers stand in. */
export function conditionForm({ result, snapshot }) {
  const { settings } = result;
  return Object.fromEntries(conditionKeys.map(key => [key,
    snapshot ? snapshot[key] ?? "" : settings[key] == null ? "" : String(settings[key])]));
}

export function conditionProblem(form) {
  return conditionKeys.find(key => form[key]?.trim() && !(Number(form[key]) > 0 && Number.isFinite(Number(form[key]))));
}

/** The request that repeats `result`, with only the conditions the user wrote and at most one load choice. */
export function measureSettings({ settings, target }, form, choice) {
  const { blockId, mode, input, output, periodic, fixedLoad } = settings;
  const request = target ? { target } : { blockId, mode, input, output };
  for (const key of conditionKeys) if (form[key]?.trim()) request[key] = Number(form[key]);
  const load = choice ?? { periodic, fixedLoad };
  if (load.fixedLoad) request.fixedLoad = load.fixedLoad;
  else if (load.periodic === "measure") request.periodic = "measure";
  return request;
}

export const loadText = ({ value }, unit = "Ω") => quantity(value, unit, 6);

/** Why a sweep ended without a curve. `actions` names what the tab can offer. */
export function stopNotice({ reasons, operating, error, state }, loads) {
  if (error?.code === "peakRequired") {
    return { title: "교란 크기를 정할 수 없음", text: "교란을 넣는 신호의 평균이 0입니다. 교란 크기를 직접 입력하세요.", peak: true };
  }
  if (state !== "blocked") return null;
  if (reasons.includes("limit")) {
    return { title: "지령이 한계에 닿아 재지 않음", text: "기동부터 지령이 최댓값이나 최솟값에 닿아 있습니다. 운전점을 바꾼 뒤 다시 재세요." };
  }
  if (reasons.includes("periodic")) {
    const [load] = loads ?? [];
    if (!load) return { title: `운전점이 ${periodText(operating?.period_s)} 변함`, text: "변하는 부하를 찾지 못했습니다. 그대로 재면 안정 여유를 믿기 어렵습니다.", periodic: true };
    const owner = pin => pin.slice(0, pin.lastIndexOf("."));
    const values = load.values.map(value => loadText({ value }, load.unit)).join("과 ");
    return { title: `부하가 ${operating?.period_s ? hertz(1 / operating.period_s) + "로" : "주기적으로"} 변함`,
      text: `${owner(load.source)} 출력이 ${owner(load.pin)} 저항을 ${values} 사이에서 바꿔 운전점이 하나가 아닙니다.`, periodic: true };
  }
  return { title: "운전점이 정착하지 않아 재지 않음", text: "60 ms까지 기동해도 출력이 일정해지지 않았습니다." };
}
