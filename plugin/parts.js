// Library entries for the editor. Part types, terminals and defaults belong to
// the core; this file only names, groups and assigns default shortcuts.
export const INTERVAL_LABELS = { timeStep_s: "해석 간격", outputStep_s: "저장 간격" };

export function intervalUse(path) {
  const [, section, name] = path.split("/");
  return section === "simulation" && Object.hasOwn(INTERVAL_LABELS, name) ? "해석 설정 · " + INTERVAL_LABELS[name] : null;
}

export const CATEGORIES = [
  {
    id: "sources", label: "전원", parts: [
      { type: "dc", label: "직류 전압원", key: "V" },
      { type: "dcCurrent", label: "직류 전류원" },
      { type: "sine", label: "사인 전압원", key: "S" },
      { type: "signalVoltage", label: "신호 입력 전압원" },
      { type: "signalCurrent", label: "신호 입력 전류원" },
      { type: "ground", label: "접지", key: "G" },
    ],
  },
  {
    id: "passive", label: "수동 소자", parts: [
      { type: "resistor", label: "저항", key: "R" },
      { type: "variableResistor", label: "가변저항" },
      { type: "inductor", label: "인덕터", key: "L" },
      { type: "idealTransformer", label: "이상 변압기" },
      { type: "capacitor", label: "커패시터", key: "C" },
    ],
  },
  {
    id: "switches", label: "반도체·스위치", parts: [
      { type: "diode", label: "다이오드", key: "D" },
      { type: "nmos", label: "N채널 MOSFET", key: "M" },
    ],
  },
  { id: "control", label: "제어", parts: [{ type: "pwm", label: "PWM 신호", key: "P" }] },
  { id: "connections", label: "연결", parts: [{ type: "label", label: "네트 라벨" }] },
  {
    id: "meters", label: "측정", parts: [
      { type: "ammeter", label: "전류계", key: "A" },
      { type: "voltmeter", label: "전압계", key: "Shift+V" },
      { type: "voltageProbe", label: "노드 전압계", key: "N" },
    ],
  },
];

export const PARTS = Object.fromEntries(CATEGORIES.flatMap(group => group.parts.map(part => [part.type, part])));
export const ROTATE_SHORTCUT = "Shift+R";

const CONTROL_LABELS = {
  voltageSensor: "전압 센서",
  currentSensor: "전류 센서",
  constant: "상수 지령",
  step: "계단 지령",
  ramp: "램프 지령",
  multiply: "곱셈·나눗셈",
  acInjection: "AC 주입",
  mathFunction: "수식",
  sin: "사인 (sin)",
  cos: "코사인 (cos)",
  atan2: "아크탄젠트 (atan2)",
  abcToAlphaBeta: "클라크 변환 (abc → αβ)",
  alphaBetaToAbc: "역 클라크 변환 (αβ → abc)",
  alphaBetaToDq: "파크 변환 (αβ → dq)",
  dqToAlphaBeta: "역 파크 변환 (dq → αβ)",
  sum: "합산",
  gain: "이득",
  sampler: "샘플러",
  limiter: "리미터",
  integrator: "적분기",
  pi: "PI 제어기",
  transferFunction: "전달함수",
  lowPassFilter: "저역 통과 필터",
  notchFilter: "노치 필터",
  prController: "PR 제어기",
  type2: "Type II 보상기",
  leadLag: "Lead–Lag 보상기",
  dutyPwm: "듀티 입력 PWM",
  digitalPwm: "디지털 PWM",
  phaseShiftPwm: "가변 주파수·위상천이 PWM",
  carrier: "캐리어",
  comparator: "비교기",
  not: "NOT 게이트",
  and: "AND 게이트",
  or: "OR 게이트",
  xor: "XOR 게이트",
  timedSwitch: "시간 스위치",
};

// One block type offered as two tiles, which differ only in the operators a new block starts with.
const TILES = {
  multiply: [
    { type: "multiply", label: "곱셈" },
    { id: "divide", type: "multiply", inputs: "*/", label: "나눗셈" },
  ],
};

/** The name of a library tile that is not a subcircuit definition: its type unless it has its own. */
export const tileId = part => part.id ?? part.type;

const CONTROL_SUBGROUPS = [
  { id: "control:sensors", label: "센서", kinds: ["voltageSensor", "currentSensor"] },
  { id: "control:references", label: "지령·신호원", kinds: ["constant", "step", "ramp", "acInjection"] },
  { id: "control:math", label: "연산", kinds: ["sum", "gain", "multiply", "divide", "mathFunction", "sin", "cos", "atan2"] },
  { id: "control:transforms", label: "좌표 변환", kinds: ["abcToAlphaBeta", "alphaBetaToAbc", "alphaBetaToDq", "dqToAlphaBeta"] },
  { id: "control:controllers", label: "제어기·보상기", kinds: ["pi", "prController", "type2", "leadLag"] },
  { id: "control:filters", label: "필터·전달함수", kinds: ["lowPassFilter", "notchFilter", "transferFunction"] },
  { id: "control:processing", label: "신호 처리", kinds: ["integrator", "limiter", "sampler"] },
  { id: "control:modulation", label: "PWM·변조·논리", kinds: ["pwm", "dutyPwm", "digitalPwm", "phaseShiftPwm", "carrier", "comparator", "not", "and", "or", "xor"] },
];

function controlSubgroups(parts) {
  const remaining = new Map(parts.map(part => [tileId(part), part]));
  const subgroups = CONTROL_SUBGROUPS.map(({ id, label, kinds }) => {
    const entries = kinds.map(id => remaining.get(id)).filter(Boolean);
    for (const id of kinds) remaining.delete(id);
    return { id, label, parts: entries };
  });
  subgroups.push({ id: "control:other", label: "기타", parts: [...remaining.values()] });
  return subgroups.filter(group => group.parts.length);
}

const SUBCIRCUIT_LABELS = {
  subcircuit: "서브회로",
  port: "전기 포트",
  inputPort: "신호 입력 포트",
  outputPort: "신호 출력 포트",
};

export function partLabel(type) {
  const labels = Object.hasOwn(SUBCIRCUIT_LABELS, type) ? SUBCIRCUIT_LABELS : CONTROL_LABELS;
  return PARTS[type]?.label ?? (Object.hasOwn(labels, type) ? labels[type] : type);
}

const QWERTY_JAMO = "ㅁㅠㅊㅇㄷㄹㅎㅗㅑㅓㅏㅣㅡㅜㅐㅔㅂㄱㄴㅅㅕㅍㅈㅌㅛㅋ";
const SHIFT_JAMO = { Q: "ㅃ", W: "ㅉ", E: "ㄸ", R: "ㄲ", T: "ㅆ", O: "ㅒ", P: "ㅖ" };
const COMPOUND_JAMO = {
  ㅘ: "ㅗㅏ", ㅙ: "ㅗㅐ", ㅚ: "ㅗㅣ", ㅝ: "ㅜㅓ", ㅞ: "ㅜㅔ", ㅟ: "ㅜㅣ", ㅢ: "ㅡㅣ",
  ㄳ: "ㄱㅅ", ㄵ: "ㄴㅈ", ㄶ: "ㄴㅎ", ㄺ: "ㄹㄱ", ㄻ: "ㄹㅁ", ㄼ: "ㄹㅂ",
  ㄽ: "ㄹㅅ", ㄾ: "ㄹㅌ", ㄿ: "ㄹㅍ", ㅀ: "ㄹㅎ", ㅄ: "ㅂㅅ",
};

function hangulJamo(text) {
  // NFD splits syllables into positional jamo. Match them as the same
  // compatibility jamo that an unfinished IME input can contain.
  return text.normalize("NFD")
    .replace(/[ᄀ-ᄒ]/g, char => "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"[char.charCodeAt(0) - 0x1100])
    .replace(/[ᅡ-ᅵ]/g, char => "ㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣ"[char.charCodeAt(0) - 0x1161])
    .replace(/[ᆨ-ᇂ]/g, char => "ㄱㄲㄳㄴㄵㄶㄷㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅄㅅㅆㅇㅈㅊㅋㅌㅍㅎ"[char.charCodeAt(0) - 0x11a8])
    .replace(/[ㅘㅙㅚㅝㅞㅟㅢㄳㄵㄶㄺㄻㄼㄽㄾㄿㅀㅄ]/g, char => COMPOUND_JAMO[char]);
}

export const isFilter = type => Object.hasOwn(filterSearchTerms, type);

const filterSearchTerms = {
  lowPassFilter: "lpf low pass lowpass 로우패스 저역통과 filter",
  notchFilter: "notch band stop 대역 저지 filter",
  prController: "proportional resonant 비례 공진 보상기",
  type2: "type ii type 2 타입 compensator",
  leadLag: "lead lag lead-lag 진상 지상 compensator",
};

export function libraryCategories({ controlKinds, powerSwitchKinds, definitions, scope, shortcuts }, query = "") {
  const coreKinds = { control: controlKinds, switches: powerSwitchKinds };
  const trimmed = query.trim();
  const search = trimmed.toLowerCase();
  const categories = CATEGORIES.map(group => {
    const parts = [...group.parts, ...(coreKinds[group.id] ?? []).flatMap(type => TILES[type] ?? { type, label: partLabel(type) })];
    return { ...group, parts };
  });
  if (scope) categories.unshift({ id: "ports", label: "포트",
    parts: ["port", "inputPort", "outputPort"].map(type => ({ type, label: partLabel(type), compact: true })) });
  if (definitions) categories.unshift({ id: "subcircuits", label: "서브회로",
    parts: Object.entries(definitions).filter(([name]) => name !== scope).map(([name, definition]) => ({
      type: "subcircuit", definition: name, label: name, source: definition.source,
    })) });
  for (const group of categories) {
    if (shortcuts) group.parts = group.parts.map(part => shortcuts.byId.get(tileId(part)) ?? part);
    if (group.id === "control") group.subgroups = controlSubgroups(group.parts);
  }
  const filter = matches => categories.map(group => {
    const subgroupLabels = new Map(group.subgroups?.flatMap(subgroup =>
      subgroup.parts.map(part => [part, subgroup.label])));
    const parts = group.parts.filter(part => [
      part.label, tileId(part), filterSearchTerms[part.type] ?? "", part.key ?? "", group.label, subgroupLabels.get(part) ?? "",
    ].some(text => matches(text.toLowerCase())));
    if (!group.subgroups) return { ...group, parts };
    const matching = new Set(parts);
    const subgroups = group.subgroups.map(subgroup => ({
      ...subgroup, parts: subgroup.parts.filter(part => matching.has(part)),
    })).filter(subgroup => subgroup.parts.length);
    return { ...group, parts, subgroups };
  }).filter(group => group.parts.length || (group.id === "subcircuits" && !search));
  const direct = filter(text => text.includes(search));
  if (direct.length) return direct;

  if (/^[A-Za-z ]+$/.test(trimmed)) {
    const jamo = trimmed.replace(/[A-Za-z]/g, key =>
      SHIFT_JAMO[key] ?? QWERTY_JAMO[key.toLowerCase().charCodeAt(0) - 97]);
    return filter(text => hangulJamo(text).includes(jamo));
  }
  if (!/\p{Script=Hangul}/u.test(trimmed)) return direct;
  const jamo = hangulJamo(search);
  return filter(text => hangulJamo(text).includes(jamo));
}

export const RECORDING_LABELS = { voltage: "전압 기록", current: "전류 기록", output: "출력 기록" };
export const DUTY_UPDATE_LABELS = { cycleStart: "주기 시작" };

export const PARAMETER_LABELS = {
  "soc.frequency_Hz": "주파수",
  "soc.phase_deg": "위상",
  inputCount: "입력 개수",
  legs: "레그 수",
  expression: "수식",
  resistance_ohm: "저항",
  inductance_H: "인덕턴스",
  turnsRatio: "권수비 (1차 ÷ 2차)",
  initialCurrent_A: "초기 전류",
  capacitance_F: "커패시턴스",
  initialVoltage_V: "초기 전압",
  dcr_ohm: "DCR",
  onResistance_ohm: "도통 저항",
  forwardVoltage_V: "순방향 전압",
  bodyDiodeForwardVoltage_V: "바디 다이오드 순방향 전압",
  esr_ohm: "ESR",
  current_A: "전류",
  voltage_V: "전압",
  internalResistance_ohm: "내부 저항",
  amplitude_V: "진폭 (Peak)",
  frequency_Hz: "주파수",
  minFrequency_Hz: "최소 주파수",
  maxFrequency_Hz: "최대 주파수",
  phase_deg: "초기 위상",
  duty: "듀티비",
  waveform: "파형",
  amplitude_pp: "피크 간 진폭",
  offset: "중심 오프셋",
  gain: "이득",
  value: "지령값",
  stepTime_s: "전환 시각",
  before: "전환 전",
  after: "전환 후",
  startTime_s: "시작 시각",
  slope_per_s: "기울기",
  finalValue: "최종값",
  min: "하한",
  max: "상한",
  initialValue: "초기값",
  initialIntegral: "초기 적분값",
  kp: "비례 이득 (Kp)",
  ki: "적분 이득 (Ki)",
  kr: "공진 이득 (Kr)",
  order: "차수",
  dampingRatio: "감쇠비 (ζ)",
  bandwidth_Hz: "폭 (−3 dB)",
  bandwidth_rad_s: "공진 폭 (ωc)",
  zeroFrequency_Hz: "영점 주파수 (fz)",
  poleFrequency_Hz: "극점 주파수 (fp)",
  initiallyClosed: "초기 닫힘 (0/1)",
  switchTime_s: "스위치 전환 시각",
  isrDelay_s: "ISR 지연",
  deadTime_s: "데드타임",
  initialDuty: "초기 듀티",
  numerator: "분자 계수 (s 내림차순)",
  denominator: "분모 계수 (s 내림차순)",
  initialState: "초기 상태 (비우면 0)",
};

const PARAMETER_ORDER = {
  sine: ["amplitude_V", "frequency_Hz", "phase_deg", "internalResistance_ohm", "thetaOutput"],
  dcCurrent: ["current_A"],
  dc: ["voltage_V", "internalResistance_ohm"],
  capacitor: ["capacitance_F", "initialVoltage_V", "esr_ohm"],
  inductor: ["inductance_H", "initialCurrent_A", "dcr_ohm"],
  nmos: ["onResistance_ohm", "bodyDiodeForwardVoltage_V"],
  diode: ["onResistance_ohm", "forwardVoltage_V"],
  step: ["before", "after", "stepTime_s"],
  ramp: ["startTime_s", "slope_per_s", "finalValue"],
  pwm: ["frequency_Hz", "duty"],
  digitalPwm: ["frequency_Hz", "initialDuty", "socEvent", "isrDelay_s", "shadowLoad", "deadTime_s"],
  mathFunction: ["inputCount", "expression"],
  phaseShiftPwm: ["legs", "minFrequency_Hz", "maxFrequency_Hz", "deadTime_s"],
  carrier: ["waveform", "frequency_Hz", "amplitude_pp", "offset", "phase_deg"],
  lowPassFilter: ["order", "frequency_Hz", "dampingRatio", "gain"],
  notchFilter: ["frequency_Hz", "bandwidth_Hz", "gain"],
  prController: ["kp", "kr", "frequency_Hz", "bandwidth_rad_s"],
  type2: ["gain", "zeroFrequency_Hz", "poleFrequency_Hz", "min", "max"],
  leadLag: ["gain", "zeroFrequency_Hz", "poleFrequency_Hz"],
  pi: ["kp", "ki", "min", "max", "initialIntegral"],
  limiter: ["min", "max"],
  integrator: ["initialValue", "min", "max", "limitMode"],
  timedSwitch: ["initiallyClosed", "switchTime_s"],
  transferFunction: ["numerator", "denominator", "initialState"],
};

export function orderedParameters(type, parameters) {
  const entries = new Map(Object.entries(parameters));
  const order = Object.hasOwn(PARAMETER_ORDER, type) ? PARAMETER_ORDER[type] : [];
  const ordered = [];
  for (const key of order) {
    if (!entries.has(key)) continue;
    ordered.push([key, entries.get(key)]);
    entries.delete(key);
  }
  return [...ordered, ...entries];
}

export function sineRmsFromPeak(peak) {
  return peak / Math.SQRT2;
}

export function sinePeakFromInput(value, rms = false) {
  const peak = rms ? value * Math.SQRT2 : value;
  return value >= 0 && Number.isFinite(peak) ? peak : undefined;
}

/** Names for the text parameters whose allowed values the core lists in a symbol's `choices`. */
export const CHOICES = {
  zeroSequence: ["영상분 단자", { off: "숨김", on: "표시" }],
  limitMode: ["한계 동작", { clamp: "제한 (Clamp)", wrap: "순환 (Wrap)" }],
  thetaOutput: ["위상각 출력", { off: "숨김", zeroToTwoPi: "0 ~ 2π rad", minusPiToPi: "−π ~ π rad" }],
  alignment: ["축 정렬", { cos: "θ = 0에서 a축 = d축", sin: "θ = 0에서 a축 = q축" }],
  socEvent: ["SOC 시점", { zero: "카운터 0 (ZERO)", prd: "카운터 정점 (PRD)" }],
  shadowLoad: ["섀도 로드 시점", { zero: "카운터 0 (ZERO)", prd: "카운터 정점 (PRD)", both: "ZERO와 PRD" }],
  side: ["단자 쪽", { left: "왼쪽", right: "오른쪽", top: "위", bottom: "아래" }],
};

const PREFIXES = [[1e12, "T"], [1e9, "G"], [1e6, "M"], [1e3, "k"], [1, ""],
  [1e-3, "m"], [1e-6, "µ"], [1e-9, "n"], [1e-12, "p"], [1e-15, "f"]];
const PREFIX_EXPONENT = Object.fromEntries(PREFIXES.map(([scale, prefix]) => [prefix, Math.round(Math.log10(scale))]));
PREFIX_EXPONENT.u = PREFIX_EXPONENT.µ;

export function formatSI(value, { digits = 6, unit = "", space = false } = {}) {
  if (!Number.isFinite(value)) return String(value);
  if (value === 0) return unit ? `0 ${unit}` : "0";
  const magnitude = Math.abs(value);
  let index = PREFIXES.findIndex(([scale]) => magnitude >= scale * (1 - 1e-9));
  let number = index < 0 ? NaN : Number((value / PREFIXES[index][0]).toPrecision(digits));
  if (Math.abs(number) >= 1000 && index > 0) {
    index -= 1;
    number = Number((value / PREFIXES[index][0]).toPrecision(digits));
  }
  if (index < 0 || Math.abs(number) >= 1000) {
    const [mantissa, exponent] = value.toExponential(digits - 1).split("e");
    const scientific = `${Number(mantissa)}e${exponent}`;
    return unit ? `${scientific} ${unit}` : scientific;
  }
  const [, prefix] = PREFIXES[index];
  const suffix = prefix + unit;
  return suffix && (space || unit) ? `${number} ${suffix}` : `${number}${suffix}`;
}

/** Plain numbers or an SI prefix such as 4.7k, 10u or 2.2µ. */
export function parseSI(text) {
  const match = /^\s*([-+]?(?:\d+\.?\d*|\.\d+))(?:[eE]([-+]?\d+))?\s*([TGMkmuµnpf]?)\s*$/.exec(text);
  if (!match) return NaN;
  const [, mantissa, exponent = "0", prefix] = match;
  // Shift before rounding the mantissa so a recording boundary cannot move by one floating-point step.
  const power = Number(exponent);
  const shifted = Number.isSafeInteger(power) ? power + PREFIX_EXPONENT[prefix] : exponent;
  return Number(mantissa + "e" + shifted);
}

/** Keep formulas verbatim. Legacy SI spellings with a space or µ still accept numeric input. */
export function scalarInput(text) {
  const trimmed = text.trim();
  if (/^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$/.test(trimmed)
      || /µ|\d[Tf]$|\d\s+[GMkmunp]$/.test(trimmed)) {
    const value = parseSI(text);
    if (Number.isFinite(value)) return value;
  }
  return text;
}

export function shortcutOf(event) {
  if (event.ctrlKey || event.metaKey || event.altKey || event.key.length !== 1) return "";
  return (event.shiftKey ? "Shift+" : "") + event.key.toUpperCase();
}

const reserved = new Map([
  [ROTATE_SHORTCUT, "회전"], ["F", "좌우 반전"], ["Shift+F", "상하 반전"],
  ["Delete", "삭제"], ["Backspace", "삭제"], ["Home", "전체 보기"],
  [" ", "화면 이동"], ["Enter", "편집 확인"], ["+", "확대"], ["=", "확대"], ["-", "축소"],
]);

const placementKey = /^(Shift\+)?[A-Z]$/;

export function shortcutProblem(event, table, id) {
  if (event.ctrlKey || event.metaKey || event.altKey) {
    const action = !event.altKey && (event.ctrlKey || event.metaKey) && new Map([
      ["c", "복사"], ["v", "붙여넣기"], ["x", "잘라내기"], ["s", "저장"],
      ["z", event.shiftKey ? "다시 실행" : "되돌리기"], ["y", "다시 실행"],
    ]).get(event.key.toLowerCase());
    return action ? `‘${action}’ 단축키와 겹칩니다.` : "편집기나 브라우저에서 쓰도록 비워 둔 조합입니다.";
  }
  const key = shortcutOf(event);
  const action = reserved.get(key) ?? reserved.get(event.key);
  if (action) return `‘${action}’ 단축키와 겹칩니다.`;
  if (!placementKey.test(key)) return "영문자 하나를 누르거나 Shift와 함께 누르세요.";
  return shortcutOwnerProblem(table, id, key);
}

function shortcutOwnerProblem(table, id, key) {
  const owner = table?.byKey.get(key);
  return owner && tileId(owner) !== id ? `‘${owner.label}’ 단축키와 겹칩니다.` : "";
}

// Resolve explicit assignments first, including a deliberate empty key. Library order
// breaks ties between duplicate stored assignments, independent of JSON key order.
export function partShortcuts(parts, saved) {
  const overrides = {};
  const claimed = new Set();
  if (saved && typeof saved === "object" && !Array.isArray(saved)) {
    for (const part of parts) {
      const id = tileId(part);
      const key = Object.hasOwn(saved, id) && saved[id];
      if (key === (part.key ?? "") || typeof key !== "string") continue;
      if (key && (!placementKey.test(key) || reserved.has(key) || claimed.has(key))) continue;
      overrides[id] = key;
      if (key) claimed.add(key);
    }
  }
  const byKey = new Map();
  const byId = new Map();
  for (const part of parts) {
    const id = tileId(part);
    const key = overrides[id] ?? (claimed.has(part.key) ? "" : part.key ?? "");
    const entry = { ...part, key, changed: key !== (part.key ?? ""), defaultKey: part.key ?? "" };
    byId.set(id, entry);
    if (key) byKey.set(key, entry);
  }
  return { overrides, byId, byKey };
}

const shortcutKey = "part-shortcuts";
export const readShortcuts = storage => storage.get(shortcutKey);

// Tabs share storage, but not their snapshots. Only the edited tile belongs to
// this write. Recheck ownership even when the requested key is the default.
export async function writeShortcuts(storage, change, parts) {
  if (!change) {
    await storage.delete(shortcutKey);
    return { overrides: {} };
  }
  const { id, key } = change;
  const latest = partShortcuts(parts, await readShortcuts(storage));
  const problem = shortcutOwnerProblem(latest, id, key);
  const { overrides } = latest;
  if (problem) return { overrides, problem };
  if (key === latest.byId.get(id).defaultKey) delete overrides[id];
  else overrides[id] = key;
  if (Object.keys(overrides).length) await storage.set(shortcutKey, overrides);
  else await storage.delete(shortcutKey);
  return { overrides };
}
