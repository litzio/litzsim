import { autoRange } from "./plot.js";
import { runFailureText } from "./rules.js";

const stepReasons = {
  inactivePi: "선택한 경로에 활성 PI가 없습니다. 소자 상태와 사용처를 확인하세요.",
  ambiguousLoop: "주입할 경로를 하나로 정할 수 없습니다. PI의 오차 합산과 센서 분기를 확인하세요.",
  outsideLoop: "선택한 PI가 PWM을 구동하는 루프에 연결되어 있지 않습니다.",
  bypass: "PI를 거치지 않는 귀환 경로가 있습니다. 센서 분기를 확인하세요.",
  feedback: "주입점을 끊어도 PI에 되먹임이 남습니다. 루프 연결과 표본 시점을 확인하세요.",
  injectionAfterSampler: "센서와 첫 샘플러 사이에 주입할 수 있도록 연결을 확인하세요.",
  sampledLoop: "표본 루프에서 이 PI의 계산 시점을 정할 수 없습니다. PI 시계를 확인하세요.",
  fastPi: "PI 계산 주기가 입력 표본이나 출력 갱신 주기보다 짧습니다. 계산 시점을 확인하세요.",
  unknownCarrier: "비교기 반송파 주기를 확인하세요.",
  notIndependent: "같은 편집 범위에서 Kp와 Ki를 따로 바꿀 수 있어야 합니다.",
  sharedEdit: "이득을 바꾸면 다른 소자도 바뀝니다. PI 전용 변수나 독립된 정의를 사용하세요.",
  outerFeedback: "안쪽 지령을 고정해도 바깥 PI가 전력단을 구동합니다. 바깥 PI에서 구동부로 이어지는 다른 신호 경로를 확인하세요.",
  unsettledCommand: "마지막 40개 PWM 주기에서 동작점을 확인할 수 없습니다. 부하·전원·지령이 바뀐 뒤 충분히 안정되도록 종료 시각을 늦추세요.",
  varyingOperatingPoint: "사본에서 이 입력의 동작점을 유지할 수 없습니다. 부하나 전원을 상수 또는 주기 시작에 갱신하는 계단으로 설정하거나 시간 스위치 전환 뒤로 종료 시각을 늦추세요.",
  invalidTuningCircuit: "튜닝 사본을 준비할 수 없습니다. 해당 소자의 연결과 실행 조건을 확인하세요.",
  missingDriver: "입력 신호가 없습니다. 연결되지 않은 입력에 신호 출력을 연결하세요.",
  variablePwm: "가변 주파수 PWM은 지원하지 않습니다. 고정 주파수 PWM을 사용하세요.",
  sinusoidalSource: "교류 전원이 있는 회로는 지원하지 않습니다. 직류 전원 회로에서 실행하세요.",
  feedbackPwm: "전력단을 구동하는 고정 주파수 PWM이 하나여야 합니다. 게이트 연결을 확인하세요.",
  comparatorCarrier: "비교기의 캐리어를 하나로 정할 수 없습니다. 캐리어 하나만 연결하세요.",
  carrierPhase: "캐리어 위상이 0이 아닙니다. 위상을 0°로 설정하세요.",
  cyclicInput: "오차 입력 경로가 순환합니다. 합산 입력 쪽의 순환 연결을 끊으세요.",
  sharedDefinition: "여러 블록이 같은 정의를 씁니다. 해당 블록의 링크를 끊고 펼치세요.",
  sharedSource: "신호가 여러 곳에 연결되어 있습니다. 계단 대상 전용 신호를 따로 연결하세요.",
  sourceClock: "신호의 계산 시점이 PWM 시작과 다릅니다. PWM 주기 시작에 맞추세요.",
  digitalSoc: "디지털 지령이 놓인 도면에서 이 루프의 PWM을 따를 수 있어야 합니다. 같은 도면이나 블록 안의 PWM, 또는 블록의 시계 입력에 맞추고 그 PWM의 SOC 시점을 ZERO로 설정하세요.",
  errorInputs: "오차 합산 입력이 두 개여야 합니다. 지령과 센서를 하나씩 연결하세요.",
  feedbackSensor: "전력단의 피드백을 찾지 못했습니다. 전압 또는 전류 센서를 오차 합산에 연결하세요.",
  unsupportedReference: "이 신호는 지령으로 쓸 수 없습니다. 오차 합산에 상수 지령이나 계단 지령을 연결하세요.",
  feedbackScale: "출력 목표를 계산할 수 없습니다. 센서와 입력 경로의 이득을 0이 아닌 값으로 설정하세요.",
  startupRamp: "기동 램프는 유지됩니다. 지령을 바꾸려면 상수 지령이나 계단 지령을 연결하세요.",
  rampTarget: "램프가 최종값에 도달하지 못합니다. 기울기와 최종값의 부호를 확인하세요.",
  sensorTerminals: "전압 센서가 단락되었거나 연결되지 않았습니다. 두 단자를 서로 다른 노드에 연결하세요.",
  zeroTarget: "유지할 지령이 0이라 부하 시험의 허용대를 정할 수 없습니다. 회로에서 지령의 최종값을 0이 아닌 값으로 설정하세요.",
  missingLoad: "부하 시험에는 전압 센서 양단에 연결된 저항이 필요합니다.",
  loadSource: "가변저항 입력에 상수 지령이나 계단 지령 하나를 연결하세요.",
  resistance: "부하 저항이 양수가 아닙니다. 저항을 0보다 크게 설정하세요.",
  stepWindow: "PWM 주기로 계산할 수 없는 시간입니다. 시작과 관찰 시간을 양수로 설정하고 범위를 확인하세요.",
  pwmGrid: "PWM 주기가 해석 간격과 맞지 않습니다. 한 주기를 정수로 나눌 수 있는 간격을 설정하세요.",
  missingSum: "오차 합산이 없습니다. 지령과 피드백의 차이를 구하는 합산 블록을 PWM 제어 경로에 연결하세요.",
  unknownLoop: "선택한 루프가 없습니다. 루프를 다시 선택하세요.",
  unsupportedStimulus: "선택한 루프에서 바꿀 수 없는 대상입니다. 계단 대상을 다시 선택하세요.",
  unknownChannel: "선택한 출력을 찾을 수 없습니다. 볼 출력을 다시 선택하세요.",
  beforeOverride: "변경 전 값은 계단 지령에서만 지정할 수 있습니다. 계단 대상을 다시 선택하세요.",
  sameLevels: "변경 전후 값이 같습니다. 서로 다른 값을 입력하세요.",
  invalidChange: "변경 전후에 서로 다른 값을 입력하고 저항과 허용대는 0보다 크게 설정하세요.",
  unknownCompensator: "이 루프의 보상기를 다시 선택하세요.",
  compensatorEdit: "보상기의 값만 바꿔 비교하세요.",
  compensatorValue: "편집할 수 없는 값입니다. 보상기 줄에서 조정할 값을 다시 선택하세요.",
  comparisonPart: "다른 소자 값도 바뀝니다. 보상기 전용 변수를 사용하세요.",
  comparisonState: "계산 시계, 제한값 또는 초기값이 달라집니다. 보상기 계수만 바꾸세요.",
  comparisonTimeStep: "이득과 해석 간격에 같은 변수를 사용해 두 값이 함께 바뀝니다. 비교하려면 해석 간격을 고정하세요.",
  comparisonTarget: "보상기 조정으로 출력 목표가 달라집니다. 지령과 피드백의 이득을 유지하세요.",
  rampTime: "기동 램프가 끝나기 전입니다. 시작 시각을 램프가 끝난 뒤로 옮기세요.",
};

export function stepMessage(error, showTarget = false) {
  const state = runFailureText(error, null);
  if (state) {
    return error.reason === "disabledSignalDriver" ? `${state} 회로에서 ${error.targetId} 소자를 활성으로 되돌리세요.` : state;
  }
  const prefix = showTarget && error.targetId ? error.targetId + " · " : "";
  return prefix + (stepReasons[error.reason] ?? error.message);
}

export function stepLoadNotice(catalog, loop) {
  if (loop?.heldReference !== 0) return;
  const exclusion = catalog.excluded.find(e => e.reason === "zeroTarget");
  if (exclusion) return stepMessage(exclusion);
}

export function stepSelection(loop, stimulus) {
  const editable = loop?.heldReference != null && stimulus?.kind === "reference";
  return { kind: stimulus?.kind, id: stimulus?.id, after: String(stimulus?.after ?? ""),
    before: editable ? String(stimulus.before) : undefined,
    defaultBefore: editable ? stimulus.before : undefined, defaultAfter: editable ? stimulus.after : undefined };
}

export function restoreStep(catalog, saved) {
  const loop = catalog.loops.find(l => l.sum === saved?.sum);
  const stimulus = loop?.stimuli.find(s => s.id === saved.id && s.kind === saved.kind);
  if (!stimulus || !loop.outputs.some(o => o.channel === saved.channel)) return initialStep(catalog);
  // Keep user edits across unrelated revisions, but refresh a changed step block or variable.
  const defaults = stepSelection(loop, stimulus);
  return saved.defaultBefore === defaults.defaultBefore && saved.defaultAfter === defaults.defaultAfter
    ? saved : { ...saved, ...defaults };
}

const valid = v => v.trim() && Number.isFinite(+v);

export function stepProblem(catalog, form) {
  const loop = catalog.loops.find(l => l.sum === form.sum);
  if (!loop && catalog.loops.some(l => l.stimuli.length)) return "실행할 루프를 선택하세요.";
  if (!loop?.stimuli.length) return "실행할 수 있는 계단 대상이 없습니다.";
  const stimulus = loop.stimuli.find(s => s.kind === form.kind && s.id === form.id);
  if (!stimulus) return "계단 대상을 선택하세요.";
  if (!form.channel) return "볼 출력을 선택하세요.";
  if (!valid(form.after) || form.before != null && !valid(form.before)) return "변경 전후 값을 숫자로 입력하세요.";
  if (+(form.before ?? stimulus.before) === +form.after) return stepReasons.sameLevels;
  if (form.kind === "resistance" && +form.after <= 0) return stepReasons.resistance;
  if (![form.start, form.duration, form.percent].every(v => valid(v) && +v > 0))
    return "시작, 관찰, 허용대에 0보다 큰 숫자를 입력하세요.";
}

export function initialStep(catalog, sum = catalog.defaults.sum) {
  const { start_s, duration_s, tolerance } = catalog.defaults;
  const loop = catalog.loops.find(l => l.sum === sum);
  const stimulus = loop?.defaultStimulus;
  return { sum, ...stepSelection(loop, stimulus),
    channel: loop?.defaultChannel, start: String(start_s * 1000), duration: String(duration_s * 1000),
    percent: String(tolerance * 100) };
}

export function stepSettings(form) {
  const { sum, kind, id, channel, before, after, start, duration, percent } = form;
  if (!sum || !kind || !id || !channel || ![after, start, duration, percent].every(valid)) return;
  if (before != null && !valid(before)) return;
  return { sum, stimulus: { kind, id, ...(before != null && { before: +before }), after: +after }, channel,
    start_s: start / 1000, duration_s: duration / 1000, tolerance: percent / 100 };
}

export function stepStale({ step, snapshot }, revision, form, edit) {
  // Both operation lists come from the core. A pending preview has no edit yet.
  return !edit?.ops || step.baseRevision !== revision ||
    JSON.stringify([step.applyOps, step.in, step.blockId]) !== JSON.stringify([edit.ops, edit.in, edit.blockId]) ||
    JSON.stringify(stepSettings(form)) !== JSON.stringify(stepSettings(snapshot.form));
}

// The step is at zero. Reserve one tenth of the width for recorded history.
export function stepRanges(step, rows) {
  if (!rows.length) return;
  const period = step.period_s * 1000;
  const end = rows[0].averages.length * period;
  const history = Math.max(...rows.map(r => r.preAverages.length)) * period;
  const range = t => [-Math.min(history, t / 9), t];
  const settle = Math.max(...rows.map(r => r.settled_s ?? Infinity));
  const fit = range(Math.min(end, Math.max(20 * period, 2500 * settle)));
  const key = JSON.stringify([step.sum, step.channel, step.stimulus, step.start_s, step.end_s, period]);
  return { key, fit, full: range(end), minimum: 10 * period };
}

// Keep the axes independent of horizontal zoom. Each trace has its own first arrival.
export function stepAxes({ target, targetBefore, band }, rows, scale) {
  let low = Math.min(targetBefore, target - band), high = Math.max(targetBefore, target + band);
  let min = -band, max = band;
  for (const { averages, preAverages } of rows) {
    const side = Math.sign(averages[0] - target);
    const inBand = v => v >= target - band && v <= target + band;
    // The first complete average may already include the load drop.
    const first = targetBefore === target && inBand(preAverages.at(-1)) ? 0 : averages.findIndex(v => inBand(v) || Math.sign(v - target) !== side);
    for (const v of preAverages) {
      low = Math.min(low, v);
      high = Math.max(high, v);
    }
    for (const [i, v] of averages.entries()) {
      low = Math.min(low, v);
      high = Math.max(high, v);
      if (i >= first) {
        min = Math.min(min, v - target);
        max = Math.max(max, v - target);
      }
    }
  }
  return [autoRange([[low, high]]), autoRange([[min * scale, max * scale]])];
}

export function commandPath(step, from, to, x, y) {
  const before = y(step.targetBefore), after = y(step.target);
  const change = from < 0 && to > 0 && before !== after ? "H" + x(0) + "V" + after : "";
  return "M" + x(from) + " " + (from < 0 ? before : after) + change + "H" + x(to);
}

// All time labels are relative to the applied edge, in milliseconds.
// Keep extrema in each pixel column for long records. Metrics always come from the core.
export function stepTrace(row, period, from, to, width, neighbours = false) {
  const pre = row.preAverages.length;
  const points = [];
  let column, first, low, high, last;
  function flush() {
    if (!first) return;
    for (const point of [first, ...(low.t < high.t ? [low, high] : [high, low]), last]) {
      if (point !== points.at(-1)) points.push(point);
    }
  }
  const start = (neighbours ? Math.floor : Math.ceil)(from / period - .5);
  const end = (neighbours ? Math.ceil : Math.floor)(to / period - .5);
  for (let i = Math.max(-pre, start); i <= end && i < row.averages.length; i++) {
    const t = (i + .5) * period;
    const point = { t, v: i < 0 ? row.preAverages[i + pre] : row.averages[i] };
    const pixel = Math.floor((t - from) / (to - from) * width);
    if (pixel !== column) {
      flush();
      column = pixel;
      first = low = high = point;
    }
    if (point.v < low.v) low = point;
    if (point.v > high.v) high = point;
    last = point;
  }
  flush();
  return points;
}
