// The Korean help for each part type. Terminal names, kinds, units and defaults
// come from the core's `parts` reply; write only what the core does not know.
//
// summary: what the part does. lead: what to know before the equations.
// formula: LaTeX, or [Korean label, LaTeX]. notes: one is a sentence, more are a list.
// Everything but summary and pins can be left out.
import { CHOICES } from "./parts.js";
import { timingLabel } from "./rules.js";
import { UNIT_LABELS } from "./value-fields.js";

const CONTROL_GUIDE = "docs/guide/control.md";
const ALIGNMENT = CHOICES.alignment[1];
const ALIGNMENT_LEAD = `${CHOICES.alignment[0]}은 θ = 0에서 a축과 겹치는 축입니다. a축은 α축과 같습니다.`;
const [ZERO_PIN, { off: ZERO_HIDDEN }] = CHOICES.zeroSequence;
const [, { clamp: CLAMP, wrap: WRAP }] = CHOICES.limitMode;
const FOLLOWS_SAMPLING = "입력이 샘플링된 신호면 그 시점마다, 아니면 매 해석 스텝에 계산합니다. 갱신 시점에서 바꿀 수 있습니다. 매 스텝이 아니면 첫 갱신 전에는 0을 출력하고, 첫 갱신부터 한 주기만큼 적분합니다.";
const UPDATES_SEPARATELY = "갱신 시점을 따로 정하면 갱신할 때만 값이 바뀌고, 첫 갱신 전에는 0입니다.";
// One line for in1, in2 and so on: the settings decide how many there are.
const NUMBERED = "in1, in2, …";
const DEGREES = "도(°)로 된 각도는 π/180을 곱해 넣으세요.";

const aligned = (...lines) => String.raw`\begin{aligned}${lines.join(String.raw`\\`)}\end{aligned}`;

export const PART_HELP = {
  voltageSensor: {
    summary: "두 점 사이의 전압에 이득을 곱해 신호로 내보냅니다.",
    formula: [String.raw`\mathrm{out}=K\times(v_p-v_n)`],
    pins: { p: "+ 측정점", n: "− 측정점", out: "전압 × 이득 K" },
    notes: ["측정할 두 점에 병렬로 연결합니다. 센서에는 전류가 흐르지 않습니다."],
  },
  currentSensor: {
    summary: "지나가는 전류에 이득을 곱해 신호로 내보냅니다.",
    formula: [String.raw`\mathrm{out}=K\times i_{p\to n}`],
    pins: { p: "전류가 들어오는 쪽", n: "전류가 나가는 쪽", out: "전류 × 이득 K" },
    notes: [
      "p에서 n으로 흐르는 전류가 양수입니다.",
      "측정할 가지에 직렬로 연결합니다. 두 점에 병렬로 연결하면 그 사이가 단락됩니다.",
    ],
  },
  constant: {
    summary: "항상 같은 지령값을 출력합니다.",
    pins: { out: "지령값" },
  },
  step: {
    summary: "전환 시각에 값이 한 번 바뀌는 지령입니다.",
    pins: { out: "전환 시각 전에는 전환 전 값, 그 시각부터 전환 후 값" },
    notes: [UPDATES_SEPARATELY],
  },
  ramp: {
    summary: "0에서 시작해 일정한 기울기로 변하다가 최종값에서 멈추는 지령입니다.",
    formula: [["시작 시각 t₀부터 최종값에 닿을 때까지 (k는 기울기)", String.raw`\mathrm{out}=k\,(t-t_0)`]],
    pins: { out: "지령값" },
    notes: ["시작 시각 전에는 0입니다. 다른 값에서 시작하려면 상수 지령을 더하세요.", UPDATES_SEPARATELY],
  },
  acInjection: {
    summary: "AC 스윕에서 사인파를 더할 자리입니다. 평소에는 입력을 그대로 내보냅니다.",
    formula: [["AC 스윕에서 주입을 시작한 시각 t₀부터", String.raw`\mathrm{out}=\mathrm{in}+A\sin\bigl(2\pi f(t-t_0)\bigr)`]],
    pins: { in: "원래 신호", out: "주입한 신호" },
    notes: ["신호선을 끊고 그 사이에 넣습니다. 신호를 보내는 쪽을 in에, 받는 쪽을 out에 연결하세요."],
    guide: `${CONTROL_GUIDE}#ac-주입`,
  },
  sum: {
    summary: "입력마다 정한 부호로 더하거나 뺍니다.",
    formula: [["입력 부호가 +-일 때", String.raw`\mathrm{out}=\mathrm{in1}-\mathrm{in2}`]],
    pins: { [NUMBERED]: "입력 부호의 +나 −를 차례로 적용할 값", out: "합" },
    notes: ["입력 부호에 적은 +와 -마다 입력이 하나씩 생깁니다. |는 단자가 없는 빈 자리입니다."],
    guide: `${CONTROL_GUIDE}#합산`,
  },
  gain: {
    summary: "입력에 이득을 곱합니다.",
    formula: [String.raw`\mathrm{out}=K\times\mathrm{in}`],
    pins: { in: "입력 값", out: "이득 K를 곱한 값" },
  },
  multiply: {
    summary: "입력마다 정한 연산으로 곱하거나 나눕니다.",
    formula: [
      ["입력 연산이 **일 때", String.raw`\mathrm{out}=\mathrm{in1}\times\mathrm{in2}`],
      ["입력 연산이 */일 때", String.raw`\mathrm{out}=\mathrm{in1}\div\mathrm{in2}`],
    ],
    pins: { [NUMBERED]: "입력 연산의 ×나 ÷를 차례로 적용할 값", out: "계산 결과" },
    notes: [
      "입력 연산에 적은 *와 /마다 입력이 하나씩 생기고, in1부터 순서대로 계산합니다. |는 단자가 없는 빈 자리입니다.",
      "빈 자리를 빼고 첫 연산이 /이면 1 ÷ in1에서 시작합니다.",
      "나누는 값이 정확히 0이면 그 값을 1e-8로 바꿔 계산합니다.",
    ],
    guide: `${CONTROL_GUIDE}#곱셈나눗셈`,
  },
  mathFunction: {
    summary: "입력과 시각으로 쓴 수식을 계산합니다.",
    formula: [String.raw`\mathrm{out}=f(x_1,\,x_2,\,\ldots,\,t)`],
    pins: { [NUMBERED]: "수식의 x1, x2, …", out: "수식의 값" },
    notes: [
      "t는 시뮬레이션 시각(초)입니다. 입력이 하나면 x1을 x로 써도 됩니다.",
      "0으로 나누면 그때의 출력 전체가 0이 됩니다. 음수의 제곱근처럼 계산할 수 없는 값이 나오면 실행이 멈춥니다.",
      "sign, floor처럼 값이 뛰는 함수는 다음 계산 시점에 바뀝니다. 정확한 전환 시각이 필요하면 비교기나 PWM을 쓰세요.",
    ],
    guide: `${CONTROL_GUIDE}#수식-제어-블록`,
  },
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
  abcToAlphaBeta: {
    summary: "3상 a, b, c를 정지 좌표계의 α, β 성분으로 바꿉니다. 평형 3상의 진폭은 그대로 유지됩니다.",
    formula: [aligned(
      String.raw`\alpha&=\tfrac{2}{3}\bigl(a-\tfrac{1}{2}b-\tfrac{1}{2}c\bigr)`,
      String.raw`\beta&=\tfrac{1}{\sqrt{3}}(b-c)`,
      String.raw`\mathrm{zero}&=\tfrac{1}{3}(a+b+c)`,
    )],
    pins: { a: "a상", b: "b상", c: "c상", alpha: "α축 성분", beta: "β축 성분", zero: "영상분" },
    guide: `${CONTROL_GUIDE}#좌표-변환`,
  },
  alphaBetaToAbc: {
    summary: "정지 좌표계의 α, β 성분을 3상 a, b, c로 되돌립니다.",
    formula: [aligned(
      String.raw`a&=\alpha+\mathrm{zero}`,
      String.raw`b&=-\tfrac{1}{2}\alpha+\tfrac{\sqrt{3}}{2}\beta+\mathrm{zero}`,
      String.raw`c&=-\tfrac{1}{2}\alpha-\tfrac{\sqrt{3}}{2}\beta+\mathrm{zero}`,
    )],
    pins: { alpha: "α축 성분", beta: "β축 성분", zero: "영상분", a: "a상", b: "b상", c: "c상" },
    notes: [`${ZERO_PIN}가 ${ZERO_HIDDEN}이면 zero를 0으로 계산합니다.`],
    guide: `${CONTROL_GUIDE}#좌표-변환`,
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
  integrator: {
    summary: "초기값에서 시작해 입력을 시간으로 적분합니다.",
    lead: "h는 방금 끝난 해석 스텝의 길이이고, 갱신 시점이 정해져 있으면 한 주기입니다. 아래는 한계에 닿지 않을 때의 식입니다.",
    formula: [
      ["일반 계산", String.raw`\mathrm{out}_k=\mathrm{out}_{k-1}+h\,\mathrm{in}_k`],
      ["샘플러 없이 제어 블록끼리 되먹일 때", String.raw`\mathrm{out}_k=\mathrm{out}_{k-1}+\tfrac{h}{2}(\mathrm{in}_{k-1}+\mathrm{in}_k)`],
    ],
    pins: { in: "적분할 값", out: "적분값" },
    notes: [
      `${CLAMP}은 적분값을 하한이나 상한에서 멈춥니다.`,
      `${WRAP}은 넘은 만큼 반대쪽 끝에서 이어 가며, 출력은 하한 이상 상한 미만입니다. 두 한계가 모두 유한해야 합니다. 각도라면 0 ~ 2π나 −π ~ π로 두세요.`,
      "되먹임 식의 inₖ는 먼저 예측한 출력으로 한 번 구한 값입니다.",
      FOLLOWS_SAMPLING,
    ],
    guide: `${CONTROL_GUIDE}#적분기-한계-동작`,
  },
  pi: {
    summary: "오차에 비례하는 값과 오차를 적분한 값을 더해 출력합니다.",
    formula: [["하한과 상한에 닿지 않을 때의 연속시간 식", String.raw`\mathrm{out}=K_p\,\mathrm{in}+I_0+K_i\!\int_0^t\!\mathrm{in}\,dt`]],
    pins: { in: "오차 (지령 − 측정값)", out: "제어 출력" },
    notes: [
      "I₀는 초기 적분값입니다. Ki의 단위는 1/s이며 샘플 주기를 곱하지 않은 값을 넣습니다.",
      "계산한 값이 한계를 넘으면 출력을 한계로 자릅니다. 적분이 넘은 쪽으로 더 밀 때만 적분값을 유지하고, 반대쪽이면 계속 적분합니다.",
      FOLLOWS_SAMPLING,
      `SOC 샘플러 뒤에서 디지털 PWM의 duty를 만드는 PI는 갱신 시점을 ${timingLabel("pwmIsr")}로 고르세요.`,
    ],
    guide: `${CONTROL_GUIDE}#샘플링과-갱신-시점`,
  },
  transferFunction: {
    summary: "s의 분수식으로 쓴 연속 전달함수를 입력에 적용합니다.",
    formula: [["초기 상태가 0일 때 (1 ≤ n ≤ 8, m ≤ n)", String.raw`\dfrac{\mathrm{out}(s)}{\mathrm{in}(s)}=\dfrac{b_m s^m+\cdots+b_0}{a_n s^n+\cdots+a_0}`]],
    pins: { in: "입력 신호", out: "응답" },
    notes: [
      "샘플러 뒤에 놓아도 매 해석 스텝에 계산합니다. 그 뒤의 PI와 적분기도 샘플링 시점을 따르지 않습니다.",
      "분자와 분모의 차수가 같으면 입력의 변화가 출력에 바로 나타납니다.",
      "초기 상태는 출력값이 아니라 내부 상태 x₁…xₙ의 값입니다.",
      "출력 제한은 없습니다. 필요하면 뒤에 리미터를 연결하세요.",
    ],
    guide: `${CONTROL_GUIDE}#전달함수`,
  },
  limiter: {
    summary: "입력이 하한보다 작으면 하한을, 상한보다 크면 상한을 출력합니다.",
    pins: { in: "제한할 값", out: "제한한 값" },
    notes: ["상한만 쓰려면 하한에 -inf를, 하한만 쓰려면 상한에 inf를 넣으세요."],
  },
  sampler: {
    summary: "샘플링 시점마다 입력을 읽고 다음 샘플까지 유지합니다.",
    pins: { in: "읽을 신호", out: "마지막으로 읽은 값" },
    notes: [
      "첫 샘플 전에는 0을 출력합니다.",
      "PWM이나 비교기가 같은 시각에 바뀌면 바뀌기 전 값을 읽습니다.",
    ],
    guide: `${CONTROL_GUIDE}#샘플링과-갱신-시점`,
  },
  pwm: {
    summary: "정해진 주파수와 듀티비로 1과 0을 번갈아 출력합니다.",
    pins: { out: "주기 시작부터 듀티비만큼 1, 나머지는 0" },
    notes: ["첫 주기는 시각 0에 시작합니다. 듀티비는 0보다 크고 1보다 작아야 합니다."],
  },
  dutyPwm: {
    summary: "주기가 시작될 때 읽은 듀티만큼 1을 출력하고 나머지 시간에는 0을 출력합니다.",
    pins: { duty: "듀티 지령 (0 ~ 1로 제한)", out: "PWM 신호 (0 또는 1)" },
    notes: [
      "주기 도중에 바뀐 듀티는 다음 주기부터 반영합니다.",
      "듀티가 0이면 주기 내내 0, 1이면 주기 내내 1입니다.",
    ],
    guide: `${CONTROL_GUIDE}#샘플링과-갱신-시점`,
  },
  digitalPwm: {
    summary: "디지털 제어기처럼 샘플링과 계산 지연을 거친 듀티로 한 레그의 두 게이트를 만듭니다.",
    lead: "SOC에서 표본을 잡고, ISR 지연 뒤 duty를 읽어, 섀도 로드 시점에 반영합니다. D₋와 D₊는 카운터가 0이 되는 시각 nT 직전과 직후의 듀티이며, ZERO에서 로드하지 않으면 서로 같습니다.",
    // Regular subscript signs are too thin to see at this size.
    formula: [["gateA를 켜는 구간 (데드타임 적용 전, n번째 주기)", String.raw`-\tfrac{1}{2}D_{\boldsymbol{-}}T\le t-nT<\tfrac{1}{2}D_{\boldsymbol{+}}T,\ T=\tfrac{1}{f}`]],
    pins: { duty: "듀티 지령 (0 ~ 1로 제한)", gateA: "카운터 0을 중심으로 켜는 게이트", gateB: "gateA의 반대쪽" },
    notes: [
      "여러 일이 같은 시각에 겹치면 SOC → ISR → 섀도 로드 → 게이트 순서로 처리합니다.",
      "duty 경로에는 이 PWM의 SOC를 따르는 샘플러, 이 PWM의 ISR을 따르는 PI, 상수 지령과 이들을 잇는 연산·좌표 변환·리미터·NOT만 쓸 수 있습니다.",
      "게이트는 바로 끄고, 반대쪽은 데드타임 뒤에 켭니다. 그 사이에는 둘 다 꺼집니다.",
      "게이트 출력은 NMOS의 g와 NOT에만 연결합니다.",
    ],
    guide: "docs/guide/digital-pwm.md#디지털-pwm",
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
  carrier: {
    summary: "비교기로 PWM을 만들 때 쓰는 삼각파나 상승 톱니파를 출력합니다.",
    pins: { out: "중심 오프셋 ± 피크 간 진폭의 절반" },
    notes: ["초기 위상이 0°이면 시각 0에 가장 낮은 값에서 올라갑니다. 양수이면 파형이 그만큼 앞섭니다."],
  },
  comparator: {
    summary: "plus가 minus보다 크면 1, 작으면 0을 출력합니다.",
    pins: { plus: "비교할 값. PWM에서는 지령", minus: "기준 값. PWM에서는 캐리어", out: "비교 결과 (0 또는 1)" },
    notes: ["두 값이 같으면 바로 뒤에 어느 쪽이 커지는지로 정하고, 계속 같으면 0을 출력합니다."],
    guide: `${CONTROL_GUIDE}#제어-신호`,
  },
  not: {
    summary: "입력이 0이면 1, 0이 아니면 0을 출력합니다.",
    pins: { in: "뒤집을 신호", out: "뒤집은 신호 (0 또는 1)" },
    notes: [
      "음수나 아주 작은 값도 0이 아니므로 0을 출력합니다.",
      "NMOS의 g를 구동하려면 PWM이나 비교기의 출력을 입력하세요. NOT을 여러 개 이어도 됩니다.",
      "디지털 PWM이나 위상천이 PWM의 게이트를 뒤집은 출력은 NMOS의 g와 다른 NOT에만 연결합니다.",
    ],
    guide: `${CONTROL_GUIDE}#not-게이트`,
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
  const numbered = Object.hasOwn(help.pins, NUMBERED);
  const listed = info.pins.filter(pin => !numbered || !/^in([2-9]|\d{2,})$/.test(pin.name))
    .map(pin => numbered && pin.name === "in1" ? { ...pin, name: NUMBERED } : pin);
  return Object.entries(PIN_GROUPS).map(([kind, label]) => [label, listed.filter(pin => pin.kind === kind)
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
