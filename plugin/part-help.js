// The Korean help for each part type. Terminal names, kinds, units and defaults
// come from the core's `parts` reply; write only what the core does not know.
//
// summary: what the part does. lead: what to know before the equations.
// formula: LaTeX, or [Korean label, LaTeX]. notes: one is a sentence, more are a list.
// Everything but summary and pins can be left out.
import { CHOICES } from "./parts.js";
import { UNIT_LABELS } from "./value-fields.js";

const CONTROL_GUIDE = "docs/guide/control.md";
const ALIGNMENT = CHOICES.alignment[1];
const ALIGNMENT_LEAD = `${CHOICES.alignment[0]}은 θ = 0에서 a축과 겹치는 축입니다. a축은 α축과 같습니다.`;
const DEGREES = "도(°)로 된 각도는 π/180을 곱해 넣으세요.";

const aligned = (...lines) => String.raw`\begin{aligned}${lines.join(String.raw`\\`)}\end{aligned}`;

export const PART_HELP = {
  sin: {
    summary: "입력 각도의 사인을 출력합니다.",
    formula: [String.raw`\mathrm{out}=\sin(\mathrm{in})`],
    pins: { in: "각도", out: "사인 값 (−1 ~ 1)" },
    notes: [DEGREES],
    guide: `${CONTROL_GUIDE}#삼각함수`,
  },
  cos: {
    summary: "입력 각도의 코사인을 출력합니다.",
    formula: [String.raw`\mathrm{out}=\cos(\mathrm{in})`],
    pins: { in: "각도", out: "코사인 값 (−1 ~ 1)" },
    notes: [DEGREES],
    guide: `${CONTROL_GUIDE}#삼각함수`,
  },
  atan2: {
    summary: "원점에서 점 (x, y)를 향하는 방향의 각도를 출력합니다.",
    formula: [String.raw`\mathrm{out}=\operatorname{atan2}(y,\,x)`],
    pins: { y: "세로 성분", x: "가로 성분", out: "각도 (−π ~ π)" },
    notes: [
      "양의 x축이 0이고 반시계 방향이 양수입니다.",
      "음의 x축을 지날 때 π와 −π 사이에서 뜁니다.",
      "x와 y가 모두 0이면 방향이 없습니다. 보통 0을 출력하지만 x가 −0이면 ±π가 나옵니다.",
    ],
    guide: `${CONTROL_GUIDE}#삼각함수`,
  },
  alphaBetaToDq: {
    summary: "정지 좌표계의 α, β 성분을 회전 좌표계의 d, q 성분으로 바꿉니다.",
    lead: ALIGNMENT_LEAD,
    formula: [
      [ALIGNMENT.cos, aligned(String.raw`d&=\alpha\cos\theta+\beta\sin\theta`, String.raw`q&=-\alpha\sin\theta+\beta\cos\theta`)],
      [ALIGNMENT.sin, aligned(String.raw`d&=\alpha\sin\theta-\beta\cos\theta`, String.raw`q&=\alpha\cos\theta+\beta\sin\theta`)],
    ],
    pins: { alpha: "α축 성분", beta: "β축 성분", theta: "회전각 θ", d: "d축 성분", q: "q축 성분" },
    notes: ["되돌릴 때는 역 파크 변환에 같은 각도와 축 정렬을 쓰세요."],
    guide: `${CONTROL_GUIDE}#좌표-변환`,
  },
  dqToAlphaBeta: {
    summary: "회전 좌표계의 d, q 성분을 정지 좌표계의 α, β 성분으로 되돌립니다.",
    lead: ALIGNMENT_LEAD,
    formula: [
      [ALIGNMENT.cos, aligned(String.raw`\alpha&=d\cos\theta-q\sin\theta`, String.raw`\beta&=d\sin\theta+q\cos\theta`)],
      [ALIGNMENT.sin, aligned(String.raw`\alpha&=d\sin\theta+q\cos\theta`, String.raw`\beta&=-d\cos\theta+q\sin\theta`)],
    ],
    pins: { d: "d축 성분", q: "q축 성분", theta: "회전각 θ", alpha: "α축 성분", beta: "β축 성분" },
    notes: ["파크 변환에 쓴 것과 같은 각도와 축 정렬을 쓰세요."],
    guide: `${CONTROL_GUIDE}#좌표-변환`,
  },
  phaseShiftPwm: {
    summary: "주파수와 위상 지령으로 두 레그의 게이트 신호를 만듭니다. 각 레그는 듀티 50%로 켜고 끕니다.",
    formula: [["C·D가 A·B보다 늦는 시간", String.raw`\dfrac{\mathrm{phase}}{360}\times\dfrac{1}{\mathrm{frequency}}`]],
    pins: {
      frequency: "스위칭 주파수", phase: "A·B 기준 C·D의 위상 지연",
      gateA: "첫째 레그", gateB: "첫째 레그의 반대쪽", gateC: "둘째 레그", gateD: "둘째 레그의 반대쪽",
    },
    notes: [
      "+90°이면 C·D가 ¼주기 늦고, −90°이면 ¼주기 앞섭니다.",
      "지령은 A·B 주기가 시작될 때 읽고, 최소·최대 주파수와 ±180°로 제한한 값을 식에 씁니다.",
      "데드타임 동안 한 레그의 두 게이트가 모두 꺼져, 켜진 시간이 50%보다 짧아집니다.",
      "게이트 출력은 NMOS의 g와 NOT에만 연결합니다.",
    ],
    guide: `${CONTROL_GUIDE}#가변-주파수위상천이-pwm`,
  },
};

export const partHelp = type => Object.hasOwn(PART_HELP, type) ? PART_HELP[type] : undefined;

export const guideUrl = guide => `https://github.com/litzio/litzsim/blob/main/${guide}`;

// The core's terminal kinds, in the order the help lists them.
const PIN_GROUPS = {
  electrical: "전기 단자", signalInput: "입력", signalOutput: "출력", voltageProbe: "측정 단자", netLabel: "연결 단자",
};
// The core's `enabledWhen` conditions.
const PIN_CONDITIONS = {
  "zeroSequence is on": `${CHOICES.zeroSequence[0]}를 표시할 때`,
  "thetaOutput is zeroToTwoPi or minusPiToPi": `${CHOICES.thetaOutput[0]}을 표시할 때`,
};

/** The core's terminals of one part with their meaning, grouped by kind. Empty groups are left out. */
export function helpPins(help, info) {
  return Object.entries(PIN_GROUPS).map(([kind, label]) => [label, info.pins.filter(pin => pin.kind === kind)
    .map(({ name, unit, enabledWhen }) => ({
      name, unit: UNIT_LABELS[unit] ?? unit, text: help.pins[name],
      condition: enabledWhen && (PIN_CONDITIONS[enabledWhen] ?? enabledWhen),
    }))]).filter(([, pins]) => pins.length);
}

/** What a library tile says on hover. `info` is absent until the core's part list arrives. */
export function tileTitle(part, info) {
  const placing = "누르면 빈 자리에, 끌면 놓은 자리에 배치";
  const help = partHelp(part.type);
  if (!help) return `${part.label} — ${placing}`;
  const pins = info ? helpPins(help, info).flatMap(([group, list]) => list.filter(pin => pin.unit)
    .map(({ name, unit, text, condition }) => `${group} ${name}: ${text} [${unit}]${condition ? ` (${condition})` : ""}`)) : [];
  return [part.label, help.summary, ...pins, placing].join("\n");
}
