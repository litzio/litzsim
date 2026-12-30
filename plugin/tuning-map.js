import { acMessage } from "./ac-sweep.js";
import { stepMessage } from "./step-response.js";

export const concise = n => Number.isFinite(n) ? String(Number(n.toPrecision(6))) : "—";
export const hz = f => f >= 1000 ? concise(f / 1000) + " kHz" : concise(f) + " Hz";
export const goalLabel = r => hz(r.goal.frequency_Hz) + " · " + concise(r.goal.phaseMargin_deg) + "°";
export const applicable = r => r?.status === "completed" && r.comparisonReady && r.settled_s != null && r.applyOps?.length === 2;

export function mapReason(error) {
  const reason = {
    variablePwm: "가변 주파수 PWM은 지원하지 않습니다.",
    sinusoidalSource: "교류 전원이 있는 회로는 지원하지 않습니다.",
    sharedEdit: "다른 블록과 PI 값을 공유합니다.",
    sharedDefinition: "여러 블록이 같은 PI 정의를 씁니다.",
    unmeasuredGoal: "유효한 측정점 부족",
    phaseMarginOutOfRange: "가능한 여유 밖",
    unsettledBaseline: "조정 전 응답이 안정되지 않아 후보 계산을 멈췄습니다.",
    revisionConflict: "회로가 바뀌었습니다. 다시 측정하세요.",
    runInProgress: "진행 중인 실행을 먼저 중지하세요.",
  }[error.reason ?? error.code];
  if (reason) return reason;
  if (["operatingPointChange", "comparatorChatter"].includes(error.code)) return acMessage(error);
  const message = stepMessage(error);
  return /[가-힣]/.test(message) ? message : "회로 연결과 실행 조건을 확인하세요.";
}

export function mapTrace(row, basis) {
  if (row?.status !== "completed") return;
  const [preAverages, averages] = basis === "sample" ? [row.preSamples, row.samples] :
    basis === "average" ? [row.preAverages, row.averages] : [];
  if (averages?.length && preAverages) return { ...row, preAverages, averages };
}

export function nearby(result, cell) {
  function narrow(axis, center, positive) {
    const distances = axis.filter(x => x !== center).map(x => Math.abs(x - center));
    if (!distances.length) return;
    const d = Math.min(...distances, positive ? center : Infinity) / 2;
    if (Number.isFinite(d) && center - d < center && center + d > center) return [center - d, center, center + d];
  }
  const frequencies_Hz = narrow(result.frequencies_Hz, cell.goal.frequency_Hz, true);
  const phaseMargins_deg = narrow(result.phaseMargins_deg, cell.goal.phaseMargin_deg, false);
  if (frequencies_Hz && phaseMargins_deg) return { sweepId: result.sweepId, frequencies_Hz, phaseMargins_deg };
}

export function longerStep(result) {
  if (result.error?.code !== "unsettledBaseline" || result.before?.status !== "completed") return;
  if (!result.before.preStepInBand) return { start_s: result.start_s * 2 };
  return { duration_s: (result.end_s - result.start_s) * 2 };
}

export function stageLabel({ stage, cells, pointsCompleted, pointsTotal, state }) {
  if (state === "stopping") return "중지하는 중";
  if (stage === "baseline") return "조정 전 응답 계산 중";
  if (stage === "sweep") return "주파수 측정 " + pointsCompleted + "/" + pointsTotal;
  if (stage === "cells") return "후보 " + cells.completed + "/" + cells.total;
  if (stage === "done") return { completed: "완료", canceled: "중지됨", failed: "계산 실패" }[state] ?? "계산 종료";
  return "회로 사본 준비 중";
}
