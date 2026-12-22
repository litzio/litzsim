// The Korean help for each part type. Terminal names, units and defaults come
// from the core's `parts` reply; write only what the core does not know.
import { UNIT_LABELS } from "./value-fields.js";

const CONTROL_GUIDE = "docs/guide/control.md";

export const PART_HELP = {
  sin: {
    summary: "입력 각도의 사인을 출력합니다.",
    formula: ["out = sin(in)"],
    pins: { in: "각도", out: "사인 값 (−1 ~ 1)" },
    notes: ["도(°) 값은 π/180을 곱해 넣으세요."],
    guide: `${CONTROL_GUIDE}#삼각함수`,
  },
  cos: {
    summary: "입력 각도의 코사인을 출력합니다.",
    formula: ["out = cos(in)"],
    pins: { in: "각도", out: "코사인 값 (−1 ~ 1)" },
    notes: ["도(°) 값은 π/180을 곱해 넣으세요."],
    guide: `${CONTROL_GUIDE}#삼각함수`,
  },
  atan2: {
    summary: "가로 x, 세로 y인 점이 놓인 방향의 각도를 출력합니다.",
    formula: ["out = atan2(y, x)"],
    pins: { y: "세로 성분", x: "가로 성분", out: "각도 (−π ~ π)" },
    notes: ["도(°)로 보려면 출력에 180/π를 곱하세요."],
    guide: `${CONTROL_GUIDE}#삼각함수`,
  },
  alphaBetaToDq: {
    summary: "정지한 α·β 신호를 각도 θ로 회전하는 d·q 축의 값으로 바꿉니다.",
    formula: [
      "a축 = d축: d = α·cos θ + β·sin θ, q = −α·sin θ + β·cos θ",
      "a축 = q축: d = α·sin θ − β·cos θ, q = α·cos θ + β·sin θ",
    ],
    pins: { alpha: "α축 신호", beta: "β축 신호", theta: "회전각 θ", d: "d축 신호", q: "q축 신호" },
    notes: ["θ = 0에서 a축과 맞출 축을 속성의 축 정렬에서 고릅니다. a축은 α축과 같습니다."],
    guide: `${CONTROL_GUIDE}#좌표-변환`,
  },
  dqToAlphaBeta: {
    summary: "각도 θ로 회전하는 d·q 축의 값을 정지한 α·β 신호로 되돌립니다.",
    formula: [
      "a축 = d축: α = d·cos θ − q·sin θ, β = d·sin θ + q·cos θ",
      "a축 = q축: α = d·sin θ + q·cos θ, β = −d·cos θ + q·sin θ",
    ],
    pins: { d: "d축 신호", q: "q축 신호", theta: "회전각 θ", alpha: "α축 신호", beta: "β축 신호" },
    notes: ["축 정렬은 짝이 되는 파크 변환과 같게 두세요. a축은 α축과 같습니다."],
    guide: `${CONTROL_GUIDE}#좌표-변환`,
  },
  phaseShiftPwm: {
    summary: "주파수와 위상 지령으로 두 레그의 50% 상보 게이트 신호를 만듭니다.",
    formula: ["C·D가 늦는 시간 = phase ÷ 360 ÷ frequency"],
    pins: {
      frequency: "스위칭 주파수", phase: "A·B에 대한 C·D의 지연",
      gateA: "첫째 레그", gateB: "gateA의 상보", gateC: "둘째 레그", gateD: "gateC의 상보",
    },
    notes: [
      "위상이 음수이면 C·D가 앞서고, 위상은 ±180°로 제한합니다.",
      "지령은 A·B 주기 시작에 읽고, 주파수는 속성의 최소·최대로 제한합니다.",
    ],
    guide: `${CONTROL_GUIDE}#가변-주파수위상천이-pwm`,
  },
};

export const partHelp = type => Object.hasOwn(PART_HELP, type) ? PART_HELP[type] : undefined;

export const guideUrl = guide => `https://github.com/litzio/litzsim/blob/main/${guide}`;

/** The core's terminals of one part with their meaning, split by direction. */
export function helpPins(help, info) {
  const pins = info.pins.map(({ name, kind, unit }) => ({
    name, output: kind === "signalOutput", unit: UNIT_LABELS[unit] ?? unit, text: help.pins[name],
  }));
  return [["입력", pins.filter(pin => !pin.output)], ["출력", pins.filter(pin => pin.output)]];
}

/** What a library tile says on hover. `info` is absent until the core's part list arrives. */
export function tileTitle(part, info) {
  const placing = "누르면 빈 자리에, 끌면 놓은 자리에 배치";
  const help = partHelp(part.type);
  if (!help) return `${part.label} — ${placing}`;
  const pins = info ? helpPins(help, info).flatMap(([side, list]) => list.filter(pin => pin.unit)
    .map(({ name, unit, text }) => `${side} ${name}: ${text}, 단위 ${unit}`)) : [];
  return [part.label, help.summary, ...pins, placing].join("\n");
}
