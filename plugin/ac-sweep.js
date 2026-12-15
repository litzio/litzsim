import { failureText, matchesCircuit } from "./rules.js";

export const initialAcForm = { mode: "loop", perDecade: "20" };

export function acSettings(form, blockId) {
  const settings = { blockId, mode: form.mode };
  if (form.mode === "transfer") {
    if (form.output) settings.output = form.output;
    if (form.input) settings.input = form.input;
  }
  for (const key of ["from_Hz", "to_Hz", "perDecade", "warmup_s", "settleCycles", "cycles", "peak", "minSettle_s"]) {
    if (key === "peak" && !form.manualPeak || key === "minSettle_s" && !form.manualSettle) continue;
    const text = form[key]?.trim();
    if (!text && !["peak", "minSettle_s", "perDecade"].includes(key)) continue;
    if (!text || !Number.isFinite(Number(text))) return null;
    settings[key] = Number(text) / (key.endsWith("_s") ? 1000 : 1);
  }
  return settings;
}

export function acBlock(candidates, selected) {
  const enabled = Object.keys(candidates).filter(id => candidates[id] === null);
  return enabled.includes(selected) ? selected : enabled.length === 1 ? enabled[0] : "";
}

const warnings = { aboveRecommendedBand: "대역 초과", clipped: "한계 닿음", weakResponse: "응답 약함" };
export function pointWarnings(row) {
  return [...row.warnings, ...(row.solverWarnings ?? [])]
    .map(w => warnings[w.code ?? w] ?? w.message ?? w.code ?? String(w)).join(" · ");
}

const stages = { warmup: "기동", settling: "정착", measurement: "측정" };
export function pointState(row) {
  if (row.status === "running") return (row.retryCount ? "재측정 " + row.retryCount + "회 · " : "") +
    (stages[row.pointStage] ?? "실행 중");
  if (row.status === "failed") return "실패 · " + (row.error?.code === "frequencyOutOfRange"
    ? "기준 주파수의 절반 이상" : failureText(row.error));
  if (row.status === "completed") return row.retryCount ? "재측정 " + row.retryCount + "회" : "";
  return row.status === "canceled" ? "중지됨" : "미실행";
}

export function matchesAcCircuit(result, revision, simulationRevision) {
  return matchesCircuit({ revision: result.baseRevision, simulationRevision: result.simulationRevision },
    revision, simulationRevision);
}

export const peakRequiredText = "자동 피크를 정할 수 없습니다. 기동 시간을 늘리거나 교란 피크를 직접 지정하세요.";

export function acState(result) {
  if (result.state === "failed") {
    // Saved summaries omit live progress counts.
    const completed = result.counts?.completed ?? result.rows.filter(r => r.status === "completed").length;
    const failed = result.counts?.failed ?? result.rows.filter(r => r.status === "failed").length;
    return completed ? `완료 ${completed} · 실패 ${failed}` : "실패";
  }
  if (result.stage === "warmup") return "기동 · 피크 결정 중";
  return { running: "실행 중", stopping: "중지하는 중", completed: "완료",
    canceled: "중지됨", incomplete: "미완료" }[result.state];
}
