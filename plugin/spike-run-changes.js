// Spike #972 only: text for what a run changed. Not product code.
import { formatSI, PARAMETER_LABELS, parseSI } from "./parts.js";

export const spikePlan = () => globalThis.__litzsimSpikePlan || "now";

const SIM_LABELS = { stopTime_s: "종료 시각", timeStep_s: "해석 간격", outputStart_s: "기록 시작", integrationMethod: "적분법" };

function value(raw, unit) {
  if (raw === undefined || raw === null) return "없음";
  if (typeof raw === "number") return formatSI(raw, { unit, digits: 4 });
  if (typeof raw === "string") {
    const number = parseSI(raw);
    return Number.isFinite(number) && unit ? formatSI(number, { unit, digits: 4 }) : raw;
  }
  return JSON.stringify(raw);
}

function unitOf(key) {
  const match = /_([A-Za-z]+)$/.exec(key);
  return match && !["s", "per"].includes(match[1]) ? match[1] : match?.[1] === "s" ? "s" : "";
}

/** One change as a short phrase, e.g. `Imax 8 → 10` or `L1 인덕턴스 100µH → 150µH`. */
export function changeText(change) {
  switch (change.kind) {
    case "variable": return `${change.name} ${value(change.from)} → ${value(change.to)}`;
    case "parameter": {
      const [part, key] = change.name.split(".");
      const unit = unitOf(key);
      return `${part} ${PARAMETER_LABELS[key] ?? key} ${value(change.from, unit)} → ${value(change.to, unit)}`;
    }
    case "simulation": return `${SIM_LABELS[change.name] ?? change.name} ${value(change.from, unitOf(change.name))} → ${value(change.to, unitOf(change.name))}`;
    case "state": return `${change.name} ${change.to ?? "사용"}`;
    case "partAdded": return `${change.name} 추가`;
    case "partRemoved": return `${change.name} 삭제`;
    case "partType": return `${change.name} 종류 변경`;
    case "wiring": return "배선 변경";
    default: return `${change.name ?? "기타"} 변경`;
  }
}

/** The changes against the chosen base, or a reason there are none. */
export function changeList(run, base) {
  const changes = run?.changes;
  if (!changes) return { note: "이전 형식" };
  if (changes.unavailable) return { note: "회로 사본 없음" };
  const list = changes[base];
  if (list === null || list === undefined) return { note: base === "previous" ? "첫 실행" : "지금 회로 없음" };
  if (list.unavailable) return { note: "앞 실행 사본 없음" };
  if (!list.length) return { note: base === "previous" ? "바뀐 것 없음" : "지금 회로와 같음", items: [] };
  return { items: list.map(changeText) };
}

/** A sweep case's applied values, e.g. `스윕 VR1 저항 5Ω`. */
export function caseText(run) {
  const operations = run?.case?.operations;
  if (!Array.isArray(operations) || !operations.length) return run?.case ? "스윕" : null;
  return "스윕 " + operations.map(op => {
    const name = op.name ?? `${op.id} ${PARAMETER_LABELS[op.key] ?? op.key}`;
    const v = op.value ?? op.expression;
    return `${name} = ${typeof v === "number" ? formatSI(v, { digits: 4, unit: unitOf(op.key ?? "") }) : v}`;
  }).join(", ");
}

/** Up to `max` phrases, then `외 N개`. */
export function summary(run, base, max = 2) {
  const sweep = caseText(run);
  if (sweep) return sweep;
  const { note, items } = changeList(run, base);
  if (!items?.length) return note;
  return items.slice(0, max).join(", ") + (items.length > max ? ` 외 ${items.length - max}개` : "");
}
