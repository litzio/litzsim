import { autoRange } from "./plot.js";
import { matchesCircuit, startupWarningText } from "./rules.js";
import { stepMessage } from "./step-response.js";

export function bodeRange(rows, key, reference) {
  const range = rows.map(r => [r[key] ?? null, r[key] ?? null]);
  if (reference != null) range.push([reference, reference]);
  return autoRange(range);
}

const missing = { none: "교차 없음", measuring: "측정 중", notApplicable: "해당 없음" };

export function crossingStatus(status, incomplete) {
  return incomplete ? "확정 불가" : missing[status] ?? "교차 없음";
}

export function acMessage(error, fallback = "AC 스윕 위치와 설정을 확인하세요.") {
  if (!error) return fallback;
  if (error.reason === "ambiguousLoop") return "제어 루프를 하나로 정할 수 없습니다. 신호선을 선택하세요.";
  // Keep AC-specific guidance when the core already supplies it in Korean.
  if (/^[가-힣]/.test(error.message)) return error.message;
  const message = stepMessage(error);
  return /[가-힣]/.test(message) ? message : fallback;
}

/** Whether two core previews describe the same sweep: its points, defaults, location and warnings. */
export function samePreview(shown, next) {
  const conditions = ({ document, key, revision, ...reply }) => JSON.stringify(reply);
  return !shown.error && !next.error && conditions(shown) === conditions(next);
}

export const initialAcForm = { points: "21" };

export function acSettings(form, target) {
  const settings = { target };
  for (const key of ["from_Hz", "to_Hz", "points", "jobs", "warmup_s", "settleCycles", "cycles", "peak", "minSettle_s"]) {
    if (key === "peak" && !form.manualPeak || key === "minSettle_s" && !form.manualSettle) continue;
    const text = form[key]?.trim();
    if (!text && !["peak", "minSettle_s", "points"].includes(key)) continue;
    if (!text || !Number.isFinite(Number(text))) return null;
    settings[key] = Number(text) / (key.endsWith("_s") ? 1000 : 1);
  }
  return settings;
}

export function acBlock(candidates, selected) {
  const enabled = Object.keys(candidates).filter(id => candidates[id] === null);
  return enabled.includes(selected) ? selected : enabled.length === 1 ? enabled[0] : "";
}

export const responseNames = { loopGain: "루프 이득", plant: "전력단", compensator: "보상기", custom: "직접 선택", output: "출력 응답" };
const quantities = { voltage: "전압", current: "전류", duty: "듀티", error: "오차", frequency: "주파수 지령",
  phase: "위상 지령", commandVoltage: "지령 전압", currentCommand: "전류 지령", voltageCommand: "전압 지령",
  voltageSensor: "감지 전압", currentSensor: "감지 전류", output: "출력" };
export const pinOwner = pin => pin.slice(0, pin.lastIndexOf("."));
export function signalName(selection, channel) {
  const signal = selection.signals[channel];
  if (!signal) return "신호 선택";
  const side = { before: "교란 직전", after: "교란 직후" }[signal.kind];
  const duty = signal.kind === "duty" || side && Object.values(selection.signals)
    .some(s => s.pin === selection.site.from && s.kind === "duty");
  const label = side ? side + (duty ? " 듀티" : "") : pinOwner(signal.pin) + " " + (quantities[signal.kind] ?? signal.pin.split(".").at(-1));
  const unit = duty ? "0–1" : signal.unit;
  return unit && unit !== "1" ? label + " (" + unit + ")" : label;
}

export function heldValue(selection, operatingPoint) {
  const unit = operatingPoint.unit ?? selection.signals[selection.heldChannel]?.unit ??
    Object.values(selection.signals).find(s => s.pin === selection.heldCommand.from)?.unit;
  return Number(operatingPoint.value.toPrecision(6)) + (unit && unit !== "1" ? " " + unit : "");
}

export const siteName = site => [site.from, site.reused, site.to.join(", ")].filter(Boolean).join(" → ");
export const pairOf = ({ output, reference }) => ({ output, reference });
export function directTarget(result) {
  const s = result.selection;
  const plant = s?.responses.find(r => r.kind === "plant");
  if (!plant || s.selected.reference !== plant.reference) return;
  const command = s.signals[plant.reference];
  if (!command || command.kind === "after" || !s.sites[command.pin]) return;
  if (!result.rows.some(r => r.warnings.includes("weakReference") ||
    r.warnings.includes("weakCommand") && r.commandSnr_dB?.[plant.reference] != null)) return;
  const { blockId, pin, net } = result.target;
  return { blockId, pin, net, injectAt: command.pin };
}

export function drawingTarget(sheet, { pin, part, net }) {
  const path = name => [...sheet.trail.map(t => t.id), name].join("/");
  if (pin) return { pin: path(pin) };
  if (net) return { net: path(net) };
  const type = sheet.document.parts[part]?.type;
  if (type === "acInjection") return { pin: path(part) + ".out" };
  if (["pi", "gain", "transferFunction"].includes(type)) return { blockId: path(part) };
}

// Match only the original terminals returned by the core. A part may offer both voltage and current.
export function drawingChannels(sheet, selection, { pin, part, net }) {
  const path = name => [...sheet.trail.map(t => t.id), name].join("/");
  const pins = new Set((pin ? [pin] : sheet.document.nets[net] ?? []).map(path));
  for (const id of [...pins]) {
    const site = selection.sites[id];
    if (site && !site.reused) pins.add(site.from);
  }
  return Object.keys(selection.signals).filter(key => {
    const signal = selection.signals[key];
    return part ? pinOwner(signal.pin) === path(part) : pins.has(signal.pin) || pins.has(signal.returnPin);
  });
}

const warnings = { weakReference: "기준 신호 약함", weakCommand: "조작량 신호 약함",
  continuousCommand: "연속 지령 사용 · PWM이 읽은 값과 위상이 다를 수 있음",
  unsettled: "정착 부족", sparseSamples: "표본 간격이 큼", aboveRecommendedBand: "대역 초과", clipped: "한계 닿음", weakResponse: "응답 약함",
  comparatorChatter: "비교기 전환이 너무 잦음" };
export function pointWarnings(row) {
  return [...row.warnings, ...(row.solverWarnings ?? [])]
    .map(w => warnings[w.code ?? w] ?? startupWarningText(w) ?? acMessage(w, "측정 경고")).join(" · ");
}

const stages = { warmup: "기동", settling: "정착", measurement: "측정" };
export function pointState(row) {
  if (row.status === "running") return (row.retryCount ? "재측정 " + row.retryCount + "회 · " : "") +
    (stages[row.pointStage] ?? "실행 중");
  if (row.status === "failed") {
    const reason = { frequencyOutOfRange: "기준 주파수의 절반 이상", noReference: "기준의 기본파가 없음",
      noResponse: "출력의 기본파가 없음" }[row.error?.code];
    return "실패 · " + (reason ?? acMessage(row.error));
  }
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
  if (!result.done && result.selection?.heldCommand && !result.operatingPoint && result.state === "running") {
    return "기동 · 고정 지령 측정 중";
  }
  if (result.stage === "warmup") return "기동 · 피크 결정 중";
  return { running: "실행 중", stopping: "중지하는 중", completed: "완료",
    canceled: "중지됨", incomplete: result.interrupted ? "실행 연결 끊김 · 미완료" : "미완료" }[result.state];
}
