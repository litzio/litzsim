import { formatSI } from "./parts.js";
import { matchesCircuit, startupWarningText } from "./rules.js";
import { stepMessage } from "./step-response.js";

const refusals = {
  "invalidGrid/settings/from_Hz": "시작 주파수에 0보다 큰 수를 입력하세요.",
  "invalidGrid/settings/to_Hz": "끝 주파수는 시작 주파수 이상이고 기준 주파수의 절반보다 낮아야 합니다.",
  "invalidGrid/settings/points": "이 범위를 그 측정점 수로 나눌 수 없습니다. 2–10,000점을 입력하고, 한 점은 시작과 끝을 같게 하세요.",
  "invalidFixedLoad/settings/fixedLoad": "부하를 그 값으로 고정할 수 없습니다. 회로의 부하 값을 확인하세요.",
  sweepNotReady: "전체 곡선을 측정한 뒤에 볼 수 있습니다.",
  responseUnavailable: "이 신호의 측정 자료가 없습니다. 다시 측정하세요.",
};
export function acMessage(error, fallback = "AC 스윕 위치와 설정을 확인하세요.") {
  if (!error) return fallback;
  if (error.reason === "ambiguousLoop") return "제어 루프를 하나로 정할 수 없습니다. 신호선을 선택하세요.";
  if (error.code === "operatingPointChange") {
    return `${error.targetId}의 값이 ${formatSI(error.actual, { unit: "s", digits: 3 })}부터 바뀌어 측정과 겹칩니다. 바뀐 뒤 정착할 때까지 회로의 종료 시각을 늘리고 다시 측정하세요.`;
  }
  if (error.code === "comparatorChatter") {
    return `비교기 ${error.targetId}가 해석 간격 하나에서 5,000번 넘게 바뀌어 측정을 멈췄습니다. 주입 크기를 크게 설정했다면 줄이세요. 그래도 멈추면 비교기의 히스테리시스와 입력 신호의 샘플링을 확인하세요.`;
  }
  // Keep AC-specific guidance when the core already supplies it in Korean.
  if (/^[가-힣]/.test(error.message)) return error.message;
  const refusal = refusals[error.code + (error.path ?? "")] ?? refusals[error.code];
  if (refusal) return refusal;
  const message = stepMessage(error);
  return /[가-힣]/.test(message) ? message : fallback;
}

export const responseNames = { loopGain: "루프 이득", plant: "전력단", compensator: "보상기", custom: "직접 선택", output: "출력 응답" };
const quantities = { voltage: "전압", current: "전류", duty: "듀티", error: "오차", frequency: "주파수 지령",
  phase: "위상 지령", commandVoltage: "지령 전압", currentCommand: "전류 지령", voltageCommand: "전압 지령",
  voltageSensor: "감지 전압", currentSensor: "감지 전류", output: "출력" };
export const pinOwner = pin => pin.slice(0, pin.lastIndexOf("."));
export function signalName(selection, channel) {
  const signal = selection.signals[channel];
  if (!signal) return "신호 선택";
  const side = { before: "주입 전단", after: "주입 후단" }[signal.kind];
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

const warnings = { weakReference: "분모 신호 약함", weakCommand: "조작량 신호 약함",
  continuousCommand: "연속 지령 사용 · PWM이 읽은 값과 위상이 다를 수 있음",
  unsettled: "정착 부족", sparseSamples: "표본 간격이 큼", aboveRecommendedBand: "대역 초과", clipped: "한계 닿음", weakResponse: "응답 약함",
  comparatorChatter: "비교기 전환이 너무 잦음" };
export function pointWarnings(row) {
  return [...row.warnings, ...(row.solverWarnings ?? [])]
    .map(w => warnings[w.code ?? w] ?? startupWarningText(w) ?? acMessage(w, "측정 경고")).join(" · ");
}

export function matchesAcCircuit(result, revision, simulationRevision) {
  return matchesCircuit({ revision: result.baseRevision, simulationRevision: result.simulationRevision },
    revision, simulationRevision);
}
