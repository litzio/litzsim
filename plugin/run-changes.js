import { CHOICES, INTERVAL_LABELS, PARAMETER_LABELS, formatSI, parseSI } from "./parts.js";
import { PART_STATE_LABELS, clockOptions, samplingPositions } from "./rules.js";
import { ownEntry } from "./subcircuits.js";
import { clockTargetName } from "./clock-inputs.js";

// What a saved run changed, in the words of the circuit screen. The core compares the
// circuits (`runs` against the run before, `compareRuns` against the circuit now).

const LABELS = {
  ...PARAMETER_LABELS,
  ...Object.fromEntries(Object.entries(CHOICES).map(([key, [label]]) => [key, label])),
  inputs: "입력",
  soc: "샘플링 시점",
  sampleClock: "갱신 시점",
  ...INTERVAL_LABELS,
  stopTime_s: "종료 시각",
  outputStart_s: "기록 시작",
  integrationMethod: "적분법",
};
const OPTIONS = {
  ...Object.fromEntries(Object.entries(CHOICES).map(([key, [, options]]) => [key, options])),
  waveform: { 0: "삼각파", 1: "상승 톱니파" },
  integrationMethod: { trapezoidal: "사다리꼴", backwardEuler: "후진 오일러" },
};
const ABSENT = { outputStart_s: "0 s", outputStep_s: "모든 스텝", soc: "기본", sampleClock: "기본" };
const UNITS = { ohm: "Ω", H: "H", F: "F", V: "V", A: "A", Hz: "Hz", s: "s", deg: "°" };

const label = key => ownEntry(LABELS, key) ?? key;
const unitOf = key => /_per_/.test(key) ? "" : ownEntry(UNITS, /_([A-Za-z]+)$/.exec(key)?.[1]) ?? "";

function clockText(clock, exact) {
  const modes = [{ mode: clock.mode }];
  const mode = samplingPositions({ modes })[0] ?? clockOptions({ required: true, modes })[0];
  return [mode?.label ?? clock.mode, clockTargetName(clock.pwm), "frequency_Hz" in clock && valueText(clock.frequency_Hz, "frequency_Hz", exact),
    "phase_deg" in clock && valueText(clock.phase_deg, "phase_deg", exact),
    "position" in clock && valueText(clock.position, "position", exact)].filter(Boolean).join(" · ");
}

function valueText(value, key = "", exact = false, digits = 6) {
  if (value === undefined || value === null) return ownEntry(ABSENT, key) ?? "없음";
  const option = ownEntry(ownEntry(OPTIONS, key), String(value));
  if (option) return option;
  const unit = unitOf(key);
  // A formula has no unit of its own; a typed number such as 150u does.
  const number = typeof value === "string" ? parseSI(value) : value;
  if (Number.isFinite(number)) return exact ? `${number}${unit && ` ${unit}`}` : formatSI(number, { unit, digits });
  if (Array.isArray(value)) return `[${value.map(item => valueText(item, "", exact)).join(", ")}]`;
  if (typeof value === "object") return typeof value.mode === "string" ? clockText(value, exact) : JSON.stringify(value);
  return String(value);
}

function fromTo({ from, to }, key) {
  const values = [from, to].map(value =>
    Object.hasOwn(INTERVAL_LABELS, key) && typeof value === "string" ? value.trim() : value);
  let pair = values.map(value => valueText(value, key));
  // Rounding must not hide a small change, nor 1000 typed as 1k look like nothing happened.
  if (pair[0] === pair[1]) pair = values.map(value => valueText(value, key, true));
  if (pair[0] === pair[1]) pair = values.map(value => JSON.stringify(value) ?? "없음");
  return pair.join(" → ");
}

/** One change as a short phrase, e.g. `Imax 8 → 10` or `L1 인덕턴스 100 µH → 150 µH`. */
export function changeText(change) {
  const { kind, id, name, key, from, to } = change;
  const text = {
    variable: () => `${name} ${fromTo(change)}`,
    parameter: () => `${id} ${label(key)} ${fromTo(change, key)}`,
    blockVariable: () => `${id} ${name} ${fromTo(change)}`,
    clockInput: () => `${id} 샘플링 기준 ${name} ${fromTo({ from: clockTargetName(from), to: clockTargetName(to) })}`,
    simulation: () => `${label(key)} ${fromTo(change, key)}`,
    state: () => `${id} ${PART_STATE_LABELS[from ?? "active"] ?? from} → ${PART_STATE_LABELS[to ?? "active"] ?? to}`,
    recording: () => `${id} 기록 변경`,
    partType: () => `${id} 종류 변경`,
    blockDefinition: () => `${id} 정의 ${from} → ${to}`,
    partAdded: () => `${id} 추가`,
    partRemoved: () => `${id} 삭제`,
    definitionAdded: () => `${name} 정의 추가`,
    definitionRemoved: () => `${name} 정의 삭제`,
    wiring: () => "배선 변경",
    netIds: () => "네트 이름 변경",
  }[kind]?.() ?? "회로 변경";
  return change.in === undefined ? text : `${change.in} 정의의 ${text}`;
}

const target = item => JSON.stringify([item.in ?? null, item.id ?? null, item.name ?? item.key]);

// Neighbouring values of a fine sweep must read differently. Doubles from an even
// division stay readable.
const SWEEP_DIGITS = 12;

function caseText({ kind, operations = [], frequency_Hz }) {
  const values = operations.filter(item => "value" in item).map(item =>
    `${[item.in && `${item.in} 정의의`, item.id, item.name ?? label(item.key)].filter(Boolean).join(" ")} = ${valueText(item.value, item.key, false, SWEEP_DIGITS)}`);
  const title = kind === "acSweep" ? "AC 스윕" : kind === "stepResponse" ? "계단 응답" : "스윕";
  return [title, Number.isFinite(frequency_Hz) && formatSI(frequency_Hz, { unit: "Hz" }), values.join(", ")].filter(Boolean).join(" ");
}

/**
 * The sweep line of a run and what the sweep set. The record is a file of its own: if it
 * cannot be described, the run is shown without it and with all of its changes.
 */
function sweepOf({ case: record }) {
  try {
    if (record) return { sweep: caseText(record), swept: new Set(record.operations?.map(target)) };
  } catch {
    // Only the record is read above, never the changes.
  }
  return { swept: new Set() };
}

const PREVIOUS = {
  removed: "앞 실행 기록 없음 (정리 또는 삭제됨)",
  previousSnapshot: "앞 실행의 회로 사본이 없거나 실행 당시와 다름",
};
const NO_SNAPSHOT = "회로 사본이 없거나 실행 당시와 다름";

/** The lines of a run against the run before it: `changes`, or a `note` saying why there are none. */
export function changesFromPrevious(run, clock) {
  const { relation, runId, changes, unavailable } = run.previous ?? {};
  const { sweep, swept } = sweepOf(run);
  if (relation === "first") return { sweep, note: "첫 실행" };
  if (unavailable) return { sweep, note: PREVIOUS[unavailable] ?? NO_SNAPSHOT };
  if (!changes) return { sweep, note: "앞 실행 기록 없음" };
  // The comparison groups the clock, but a sweep may set just one of its fields.
  const lines = changes.flatMap(change => {
    if (swept.has(target(change))) return [];
    const { from, to } = change;
    if (change.kind === "parameter" && change.key === "soc" && from?.mode === "fixed" && to?.mode === "fixed") {
      const fields = ["frequency_Hz", "phase_deg"];
      const remaining = fields.filter(field => !swept.has(target({ ...change, key: "soc." + field })));
      if (remaining.length < fields.length) {
        return remaining.filter(field => from[field] !== to[field]).map(field =>
          changeText({ ...change, key: "soc." + field, from: from[field], to: to[field] }));
      }
    }
    return [changeText(change)];
  });
  return {
    sweep, changes: lines,
    note: lines.length || changes.length ? undefined : "바뀐 것 없음",
    base: relation === "remaining" ? `남아 있는 앞 기록${clock ? ` ${clock(runId)}` : ""} 기준` : undefined,
  };
}

/** The same against the circuit now. `compared` is this run's entry of `compareRuns`. */
export function changesToCurrent(run, compared) {
  const { sweep } = sweepOf(run);
  if (!compared) return { sweep, note: "비교하는 중" };
  if (!compared.changes) return { sweep, note: NO_SNAPSHOT };
  return { sweep, changes: compared.changes.map(changeText), note: compared.changes.length ? undefined : "지금 회로와 같음" };
}

/** The run in one short line for the waveform header. */
export function runSummary(run) {
  if (run.name) return run.name;
  const { sweep, changes = [], note } = changesFromPrevious(run);
  return sweep ?? (changes.length > 1 ? `${changes[0]} 외 ${changes.length - 1}개` : changes[0] ?? note);
}
