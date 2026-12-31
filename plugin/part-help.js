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
const FILE_GUIDE = "docs/guide/file-format.md";
const SUBCIRCUIT_GUIDE = "docs/guide/editor.md#서브회로로-조립하고-편집하기";
const ALIGNMENT = CHOICES.alignment[1];
const ALIGNMENT_LEAD = `${CHOICES.alignment[0]}은 θ = 0에서 a축과 겹치는 축입니다. a축은 α축과 같습니다.`;
const [ZERO_PIN, { off: ZERO_HIDDEN }] = CHOICES.zeroSequence;
const [THETA, { zeroToTwoPi: THETA_TURN, minusPiToPi: THETA_HALF_TURNS }] = CHOICES.thetaOutput;
const [, { clamp: CLAMP, wrap: WRAP }] = CHOICES.limitMode;
const FOLLOWS_SAMPLING = "입력이 샘플링된 신호면 그 시점마다, 아니면 매 해석 스텝에 계산합니다. 갱신 시점에서 바꿀 수 있습니다. 매 스텝이 아니면 첫 갱신 전에는 0을 출력하고, 첫 갱신부터 한 주기만큼 적분합니다.";
const UPDATES_SEPARATELY = "갱신 시점을 따로 정하면 갱신할 때만 값이 바뀌고, 첫 갱신 전에는 0입니다.";
// One line for in1, in2 and so on: the settings decide how many there are.
const NUMBERED = "in1, in2, …";
const DEGREES = "도(°)로 된 각도는 π/180을 곱해 넣으세요.";
// One line each for the phase inputs and the gates of the legs after the second. The line says from which leg.
const FURTHER_PHASES = "phase3, …";
const FURTHER_GATES = "gateE, …";

// The core records every two-terminal part as the voltage from p to n and the current entering p.
const POLARITY = "전압은 n을 기준으로 한 p의 값이고, 전류는 p에서 n으로 흐를 때 양수입니다.";
const SOURCE_CURRENT = "전류는 전원 안에서 p에서 n으로 흐를 때 양수로 기록합니다. p에서 부하로 나가는 전류는 음수입니다.";
const COMMAND_TIMING = "시각 0의 지령은 처음부터 적용합니다. 그 뒤 계단 지령, PWM, 비교기, 샘플러의 변화는 바뀐 시각에 반영하고, 센서의 변화와 시계 없이 계산하는 PI·적분기·전달함수의 변화는 다음 해석 스텝에 걸쳐 직선으로 반영합니다. 다만 계단 변화가 분자와 분모의 차수가 같은 전달함수를 거쳐 바로 전달되는 몫은 같은 시각에 반영합니다.";
const SERIES_METER = [
  "p에서 n으로 흐르는 전류가 양수입니다.",
  "측정할 가지에 직렬로 연결합니다. 두 점에 병렬로 연결하면 그 사이가 단락됩니다.",
];
const PORT_PLACE = `포트의 이름이 블록의 단자 이름이 됩니다. ${CHOICES.side[0]}은 단자가 놓일 변입니다. 왼쪽과 오른쪽 변의 단자는 위에서 아래로, 위와 아래 변의 단자는 왼쪽에서 오른쪽으로, 이 도면에 놓인 위치 순서대로 늘어섭니다.`;

const aligned = (...lines) => String.raw`\begin{aligned}${lines.join(String.raw`\\`)}\end{aligned}`;

const LOGIC_GUIDE = `${CONTROL_GUIDE}#and-or-xor-게이트`;
const LOGIC_NOTES = [
  "입력은 2~8개이며 속성의 입력 개수로 정합니다.",
  "출력은 입력이 바뀌는 순간 함께 바뀝니다. 데드타임을 만들지 않으며, PWM이 넣은 데드타임은 그대로 지나갑니다.",
  "NMOS의 g를 구동하려면 PWM이나 비교기의 출력, 디지털·위상천이 PWM의 게이트, 상수만 입력하세요. 사이에 NOT이나 다른 논리 게이트가 있어도 됩니다.",
  "디지털 PWM이나 위상천이 PWM의 게이트를 입력하면 출력은 NMOS의 g와 NOT·AND·OR·XOR에만 연결합니다.",
];

export const PART_HELP = {
  dcCurrent: {
    summary: "화살표 방향으로 일정한 전류를 흘립니다.",
    formula: [["전류(A)", String.raw`i_{p\to n}=I`]],
    pins: { p: "양의 전류가 들어오는 단자", n: "양의 전류가 나가는 단자" },
    notes: ["음수를 입력하면 반대 방향으로 흐릅니다. 전압은 p에서 n을 뺀 값입니다."],
  },
  dc: {
    summary: "일정한 전압을 내는 전원입니다.",
    formula: [["Rᵢ는 내부 저항", String.raw`v_p-v_n=V+R_i\,i_{p\to n}`]],
    pins: { p: "+ 단자", n: "− 단자" },
    notes: [SOURCE_CURRENT],
  },
  sine: {
    summary: "진폭과 주파수가 일정한 사인파 전압을 내는 전원입니다.",
    formula: [["내부 저항이 0일 때, φ는 초기 위상(°)", String.raw`v_p-v_n=V_{\mathrm{pk}}\sin\!\bigl(2\pi ft+\tfrac{\pi}{180}\varphi\bigr)`]],
    pins: { p: "+ 단자", n: "− 단자", theta: "사인 함수 안의 각도" },
    notes: [
      "진폭은 피크값이며 실효값의 √2배입니다.",
      "초기 위상이 양수이면 파형이 그만큼 앞섭니다. 90°이면 코사인 파형입니다.",
      `theta는 ${THETA_TURN} 또는 ${THETA_HALF_TURNS}에서 상한에 닿으면 하한으로 돌아가며, 파크 변환의 theta에 바로 연결할 수 있습니다. ${THETA}에서 범위를 고르면 단자가 나타납니다.`,
      SOURCE_CURRENT,
    ],
    guide: `${FILE_GUIDE}#직류사인-전압원`,
  },
  signalVoltage: {
    summary: "입력 신호에 이득을 곱한 전압을 내는 전원입니다.",
    formula: [String.raw`v_p-v_n=K\times\mathrm{in}`],
    pins: { p: "+ 단자", n: "− 단자", in: "전압 지령" },
    notes: [
      COMMAND_TIMING,
      "내부 저항이 없습니다. ESR이 0인 커패시터에 직결하면 지령이 뛸 때의 전류 피크가 해석 간격에 따라 달라집니다.",
      SOURCE_CURRENT,
    ],
    guide: `${CONTROL_GUIDE}#신호-입력-전원`,
  },
  signalCurrent: {
    summary: "입력 신호에 이득을 곱한 전류를 p에서 n으로 흘리는 전원입니다.",
    formula: [String.raw`i_{p\to n}=K\times\mathrm{in}`],
    pins: { p: "양의 전류가 전원으로 들어가는 쪽", n: "양의 전류가 전원에서 나오는 쪽", in: "전류 지령" },
    notes: [
      "기호의 화살표가 양의 방향입니다. K × in이 양수일 때 부하에 전류를 공급하려면 n을 부하의 + 쪽에 연결하세요.",
      COMMAND_TIMING,
      "인덕터와 직렬로 연결하면 지령이 뛸 때의 전압 피크가 해석 간격에 따라 달라집니다.",
    ],
    guide: `${CONTROL_GUIDE}#신호-입력-전원`,
  },
  ground: {
    summary: "모든 노드 전압의 기준이 되는 0 V입니다.",
    pins: { ref: "0 V로 둘 노드" },
    notes: [
      "접지는 몇 개를 놓아도 한 노드입니다. 서브회로 안의 접지도 바깥 접지와 이어집니다.",
      "전기 회로를 실행하려면 접지가 하나 이상 있어야 합니다.",
    ],
  },
  resistor: {
    summary: "전류에 비례하는 전압이 걸리는 소자입니다.",
    formula: [String.raw`v_p-v_n=R\,i_{p\to n}`],
    pins: { p: "+ 기준", n: "− 기준" },
  },
  variableResistor: {
    summary: "입력 신호의 값을 저항으로 쓰는 소자입니다.",
    formula: [String.raw`v_p-v_n=r\,i_{p\to n}`],
    pins: { p: "+ 기준", n: "− 기준", r: "저항값" },
    notes: [
      "r은 시각 0부터 해석 스텝의 경계마다 읽어 다음 경계까지 유지합니다. 스텝 중간에 바뀐 계단 지령은 다음 경계에서 반영합니다.",
      "r이 0 이하가 되면 실행이 멈춥니다. 그럴 수 있는 지령에는 하한이 0보다 큰 리미터를 거치게 하세요.",
    ],
  },
  inductor: {
    summary: "전류의 변화율에 비례하는 유도 전압이 생기는 소자입니다.",
    formula: [["i는 p에서 n으로 흐르는 전류", String.raw`v_p-v_n=L\,\dfrac{di}{dt}+\mathrm{DCR}\,i`]],
    pins: { p: "+ 기준", n: "− 기준" },
    notes: ["초기 전류는 시각 0에 흐르는 전류이며 p에서 n으로 흐를 때 양수입니다. 전류원과 직렬이면 초기 전류 대신 전류원의 전류가 처음부터 흐릅니다."],
    guide: `${FILE_GUIDE}#인덕터와-커패시터`,
  },
  capacitor: {
    summary: "커패시턴스에 걸린 전압의 변화율에 비례하는 전류가 흐르는 소자입니다.",
    formula: [["i는 p에서 n으로 흐르는 전류", aligned(String.raw`v_p-v_n&=v_C+\mathrm{ESR}\,i`, String.raw`i&=C\,\tfrac{dv_C}{dt}`)]],
    pins: { p: "+ 기준", n: "− 기준" },
    notes: [
      "초기 전압은 시각 0에 ESR을 제외한 커패시턴스에 걸린 전압이며 p 쪽이 +입니다.",
      "내부 저항이 0인 전압원에 직결하면 소자 전압이 처음부터 전압원과 같고, 전압원과 커패시턴스의 전압차를 ESR(기본 1\u00a0µΩ)로 나눈 돌입 전류가 흐릅니다. ESR이 0이면 피크가 해석 간격에 따라 달라집니다. 실제 피크를 보려면 회로의 직렬 저항을 넣으세요.",
    ],
    guide: `${FILE_GUIDE}#인덕터와-커패시터`,
  },
  idealTransformer: {
    summary: "두 권선의 전압과 전류를 권수비 n(1차 ÷ 2차)으로 바꾸고 양쪽을 절연합니다.",
    lead: "v는 점이 있는 단자의 전압에서 반대쪽 단자의 전압을 뺀 값, i는 점으로 들어가는 전류입니다.",
    formula: [aligned(String.raw`v_1&=n\,v_2`, String.raw`i_2&=-n\,i_1`)],
    pins: { p1: "1차 권선의 점", n1: "1차 권선의 반대쪽", p2: "2차 권선의 점", n2: "2차 권선의 반대쪽" },
    notes: [
      "1차의 점으로 들어간 전류는 2차의 점에서 나옵니다. 극성을 바꾸려면 한 권선의 두 배선을 맞바꾸세요.",
      "자화 인덕턴스와 누설 인덕턴스가 없어 직류도 그대로 변환합니다. 자화 인덕턴스는 한 권선에 병렬로, 누설 인덕턴스는 권선에 직렬로 인덕터를 연결해 만듭니다.",
      "내부 저항이 0인 전압원은 권선에 바로 병렬로 연결할 수 없습니다. 직류·사인 전압원은 내부 저항을 0보다 크게 하고, 신호 입력 전압원은 저항을 직렬로 연결하세요.",
      "2차에 접지가 없어도 됩니다. 이때 2차 전압은 노드 전압계 대신 전압계로 잽니다.",
    ],
    guide: `${FILE_GUIDE}#이상-변압기`,
  },
  diode: {
    summary: "애노드에서 캐소드 방향으로만 도통하는 소자입니다.",
    formula: [
      ["도통", String.raw`v_a-v_k=V_f+R_{\mathrm{on}}\,i_{a\to k}`],
      ["차단", String.raw`v_a-v_k=10\,\mathrm{M\Omega}\times i_{a\to k}`],
    ],
    pins: { a: "애노드", k: "캐소드" },
    notes: [
      "a의 전압이 k보다 순방향 전압을 넘게 높으면 켜지고, a에서 k로 흐르던 전류가 0보다 작아지면 꺼집니다.",
      "도통 저항이 0이면 10 µΩ으로 계산합니다.",
      "역회복과 접합 용량은 계산하지 않습니다.",
    ],
    guide: `${FILE_GUIDE}#mosfet과-다이오드`,
  },
  nmos: {
    summary: "게이트 신호로 켜고 끄는 스위치입니다. s에서 d로 향하는 바디 다이오드가 들어 있습니다.",
    formula: [
      ["채널이 도통", String.raw`v_d-v_s=R_{\mathrm{on}}\,i_{d\to s}`],
      ["바디 다이오드만 도통", String.raw`v_d-v_s=-V_f+R_{\mathrm{on}}\,i_{d\to s}`],
      ["채널과 다이오드가 함께 도통", String.raw`v_d-v_s=\frac{R_{\mathrm{on}}\,i_{d\to s}-V_f}{2}`],
      ["차단", String.raw`v_d-v_s=10\,\mathrm{M\Omega}\times i_{d\to s}`],
    ],
    pins: { d: "드레인", s: "소스", g: "1이면 켜짐, 0이면 꺼짐" },
    notes: [
      "켜진 채널에는 양방향으로 전류가 흐릅니다. 꺼져 있어도 s의 전압이 d보다 바디 다이오드 순방향 전압을 넘게 높으면 바디 다이오드로 흐릅니다.",
      "순방향 전압을 0보다 크게 적으면 채널과 다이오드를 병렬로 그린 것과 같습니다. 켜진 채널의 역방향 전압 강하가 순방향 전압을 넘으면 다이오드도 함께 도통하고, 차단 저항은 5 MΩ이 됩니다.",
      "순방향 전압이 0이면 켜져 있는 동안 채널로만 흐릅니다. 바디 다이오드의 저항은 채널과 같고, 도통 저항이 0이면 10 µΩ으로 계산합니다.",
      "g에는 PWM 블록이나 비교기의 출력, 또는 그 출력을 뒤집은 NOT만 연결합니다. 다른 신호는 비교기를 거쳐 연결하세요.",
      "기록한 전류는 바디 다이오드의 전류도 포함하며, d에서 s로 흐를 때 양수입니다.",
    ],
    guide: `${FILE_GUIDE}#mosfet과-다이오드`,
  },
  timedSwitch: {
    summary: "정한 시각에 한 번 닫히거나 열리는 스위치입니다.",
    pins: { p: "+ 기준", n: "− 기준" },
    notes: [
      "초기 닫힘이 0이면 열려 있다가 전환 시각부터 닫히고, 1이면 닫혀 있다가 전환 시각부터 열립니다. 전환 시각이 0이면 처음부터 바뀐 상태입니다.",
      "닫히면 10 µΩ, 열리면 10 MΩ인 저항으로 계산합니다. 닫히면 양방향으로 흐릅니다.",
      "흐르던 인덕터 전류를 끊으면 그 전류가 10 MΩ에 흘러 매우 큰 전압이 생깁니다. 전류가 흐를 다른 길을 두세요.",
      POLARITY,
    ],
    guide: `${CONTROL_GUIDE}#시간-제어-스위치`,
  },
  voltmeter: {
    summary: "두 점 사이의 전압을 기록합니다.",
    formula: [String.raw`v=v_p-v_n`],
    pins: { p: "+ 측정점", n: "− 측정점" },
    notes: ["측정할 두 점에 병렬로 연결합니다. 전압계에는 전류가 흐르지 않습니다."],
  },
  ammeter: {
    summary: "지나가는 전류를 기록합니다.",
    pins: { p: "전류가 들어오는 쪽", n: "전류가 나가는 쪽" },
    notes: SERIES_METER,
  },
  voltageProbe: {
    summary: "접지를 기준으로 한 노드의 전압을 기록합니다.",
    pins: { p: "측정할 노드나 신호선" },
    notes: [
      "신호선에 연결하면 그 신호의 값을 기록합니다.",
      "변압기의 2차처럼 접지와 이어지지 않은 곳에는 쓸 수 없습니다. 그곳에서는 전압계로 두 점 사이를 재세요.",
    ],
  },
  label: {
    summary: "이름이 같은 라벨끼리 선 없이 연결합니다.",
    pins: { p: "이름을 붙일 선" },
    notes: [
      "대소문자와 앞뒤 공백은 구별하지 않습니다.",
      "서브회로 안의 라벨은 그 블록 안에서만 이어집니다. 블록 안팎은 포트로 연결하세요.",
    ],
  },
  port: {
    summary: "서브회로 블록에 전기 단자를 만듭니다.",
    pins: { p: "블록 단자와 이어질 노드" },
    notes: [PORT_PLACE, "블록을 쓰는 도면에서 이 단자를 연결해야 실행할 수 있습니다."],
    guide: SUBCIRCUIT_GUIDE,
  },
  inputPort: {
    summary: "서브회로 블록에 신호 입력 단자를 만듭니다.",
    pins: { p: "블록 밖에서 들어온 신호" },
    notes: [PORT_PLACE, "안에서 이 신호를 쓰면, 블록을 쓰는 도면에서 단자에 신호를 연결해야 실행할 수 있습니다."],
    guide: SUBCIRCUIT_GUIDE,
  },
  outputPort: {
    summary: "서브회로 블록에 신호 출력 단자를 만듭니다.",
    pins: { p: "블록 밖으로 내보낼 신호" },
    notes: [PORT_PLACE, "블록을 쓰는 도면에서 단자를 비워 두어도 됩니다."],
    guide: SUBCIRCUIT_GUIDE,
  },
  // Its terminals belong to the definition, so the core lists none for the type.
  subcircuit: {
    summary: "따로 그려 둔 회로를 블록 하나로 씁니다. 단자는 그 회로에 놓은 포트입니다.",
    pins: {},
    notes: [
      "같은 정의를 쓰는 블록은 내부가 같습니다. 정의를 고치면 모두 바뀌고, 이 블록만 고치려면 먼저 링크를 끊으세요.",
      "속성의 값은 정의의 변수를 이 블록에서만 바꿉니다. 비워 두면 정의의 값을 씁니다.",
      "블록을 더블클릭하면 내부가 열립니다. 내부 소자의 파형은 그 소자에서 기록을 켜면 남습니다.",
    ],
    guide: SUBCIRCUIT_GUIDE,
  },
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
    notes: SERIES_METER,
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
  lowPassFilter: {
    summary: "센서 신호의 고주파 리플을 줄입니다.",
    formula: [["1차", String.raw`\dfrac{K}{1+s/\omega_c}`],
      ["2차", String.raw`K\,\dfrac{\omega_0^2}{s^2+2\zeta\omega_0 s+\omega_0^2}`]],
    notes: ["K는 직류 이득입니다. 1차의 차단 주파수와 2차의 고유 주파수는 같은 칸에 Hz로 넣습니다.",
      "2차에서 감쇠비 ζ가 작으면 고유 주파수 근처에서 이득이 커집니다. 1차로 바꿔도 ζ는 남습니다."],
    guide: `${CONTROL_GUIDE}#필터와-보상기`,
    pins: { in: "입력 신호", out: "필터 출력" },
  },
  notchFilter: {
    summary: "중심 주파수 부근의 간섭을 줄입니다.",
    formula: [String.raw`K\,\dfrac{s^2+\omega_0^2}{s^2+2\pi B s+\omega_0^2}`],
    notes: ["중심 주파수 f₀와 폭 B는 Hz입니다. B는 통과 대역 이득 K보다 3 dB 낮은 두 주파수의 차이입니다.",
      "Q = f₀/B가 클수록 좁은 대역을 제거합니다."],
    guide: `${CONTROL_GUIDE}#필터와-보상기`,
    pins: { in: "입력 신호", out: "필터 출력" },
  },
  prController: {
    summary: "교류 지령을 따라가도록 공진 주파수에서 제어 이득을 높입니다.",
    formula: [String.raw`K_p+\dfrac{2K_r\omega_c s}{s^2+2\omega_c s+\omega_0^2}`],
    notes: ["공진 주파수 f₀에서 비례 이득 Kp에 공진 이득 Kr가 더해집니다.",
      "f₀는 Hz, 공진 폭 ωc는 rad/s입니다. 폭이 작을수록 공진 대역이 좁아집니다."],
    guide: `${CONTROL_GUIDE}#필터와-보상기`,
    pins: { in: "오차", out: "제어 출력" },
  },
  type2: {
    summary: "출력 한계가 있는 PI 제어기 뒤에 1차 저역 통과 필터를 둡니다.",
    formula: [["한계에 닿지 않을 때", String.raw`K\,\dfrac{1+\omega_z/s}{1+s/\omega_p}`]],
    notes: ["영점 fz 아래에서 오차를 적분하고 극점 fp 위에서 이득을 줄입니다. K는 중간 대역 이득입니다.",
      "하한과 상한은 내부 PI와 최종 출력에 적용됩니다. 한계를 더 넘기는 적분은 멈춥니다. 제한이 없으면 -inf와 inf를 씁니다."],
    guide: `${CONTROL_GUIDE}#필터와-보상기`,
    pins: { in: "오차", out: "한계 안으로 제한한 출력" },
  },
  leadLag: {
    summary: "영점과 극점 사이에서 위상을 앞당기거나 늦춥니다.",
    formula: [String.raw`K\,\dfrac{1+s/\omega_z}{1+s/\omega_p}`],
    notes: ["K는 직류 이득입니다. 영점 fz가 극점 fp보다 낮으면 위상을 앞당기고, 높으면 늦춥니다. 두 주파수는 Hz로 넣습니다."],
    guide: `${CONTROL_GUIDE}#필터와-보상기`,
    pins: { in: "입력 신호", out: "보상한 신호" },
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
      "duty 경로에는 이 PWM의 SOC를 따르는 샘플러, 이 PWM의 ISR을 따르는 PI, 상수 지령과 이들을 잇는 연산·좌표 변환·리미터·논리 게이트만 쓸 수 있습니다.",
      "게이트는 바로 끄고, 반대쪽은 데드타임 뒤에 켭니다. 그 사이에는 둘 다 꺼집니다.",
      "게이트 출력은 NMOS의 g와 NOT·AND·OR·XOR에만 연결합니다.",
    ],
    guide: "docs/guide/digital-pwm.md#디지털-pwm",
  },
  phaseShiftPwm: {
    summary: "주파수와 위상 지령으로 레그 2~6개의 게이트 신호를 만듭니다. 각 레그는 듀티 50%로 켜고 끕니다.",
    formula: [["레그가 첫째 레그(A·B)보다 늦는 시간", String.raw`\dfrac{\mathrm{phase}}{360}\times\dfrac{1}{\mathrm{frequency}}`]],
    pins: {
      frequency: "스위칭 주파수", phase: "A·B 기준 C·D의 위상 지연", [FURTHER_PHASES]: "셋째 레그부터의 위상 지연",
      gateA: "첫째 레그", gateB: "첫째 레그의 반대쪽", gateC: "둘째 레그", gateD: "둘째 레그의 반대쪽",
      [FURTHER_GATES]: "셋째 레그부터의 게이트 쌍",
    },
    notes: [
      "+90°이면 그 레그가 ¼주기 늦고, −90°이면 ¼주기 앞섭니다.",
      "레그 수를 늘리면 레그마다 위상 입력과 게이트 한 쌍이 생깁니다. 줄이려면 없어질 단자의 연결을 먼저 끊으세요.",
      "지령은 A·B 주기가 시작될 때 함께 읽습니다. 주파수는 최소·최대 주파수로, phase는 ±180°로 제한합니다. phase3부터는 ±360°까지 받아, 270°가 −90°와 같습니다.",
      "데드타임 동안 한 레그의 두 게이트가 모두 꺼져, 켜진 시간이 50%보다 짧아집니다.",
      "게이트 출력은 NMOS의 g와 NOT·AND·OR·XOR에만 연결합니다.",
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
      "디지털 PWM이나 위상천이 PWM의 게이트를 뒤집은 출력은 NMOS의 g와 NOT·AND·OR·XOR에만 연결합니다.",
    ],
    guide: `${CONTROL_GUIDE}#not-게이트`,
  },
  and: {
    summary: "모든 입력이 0이 아니면 1, 하나라도 0이면 0을 출력합니다.",
    pins: { [NUMBERED]: "참·거짓으로 볼 신호", out: "논리값 (0 또는 1)" },
    notes: LOGIC_NOTES,
    guide: LOGIC_GUIDE,
  },
  or: {
    summary: "0이 아닌 입력이 하나라도 있으면 1, 모두 0이면 0을 출력합니다.",
    pins: { [NUMBERED]: "참·거짓으로 볼 신호", out: "논리값 (0 또는 1)" },
    notes: LOGIC_NOTES,
    guide: LOGIC_GUIDE,
  },
  xor: {
    summary: "0이 아닌 입력이 홀수 개이면 1, 짝수 개이면 0을 출력합니다.",
    pins: { [NUMBERED]: "참·거짓으로 볼 신호", out: "논리값 (0 또는 1)" },
    notes: LOGIC_NOTES,
    guide: LOGIC_GUIDE,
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
  ...Object.fromEntries([3, 4, 5].map(legs => [`legs is ${legs} or more`, `레그 수가 ${legs} 이상일 때`])),
  "legs is 6": "레그 수가 6일 때",
};

// A help that names one of these lines shows it in place of the run of terminals: [line, the first terminal, the rest].
const SERIES = [
  [NUMBERED, "in1", /^in([2-9]|\d{2,})$/], [FURTHER_PHASES, "phase3", /^phase[4-6]$/], [FURTHER_GATES, "gateE", /^gate[F-L]$/],
];

/** The core's terminals of one part with their meaning, grouped by kind. Empty groups are left out. */
export function helpPins(help, info) {
  const series = SERIES.filter(([line]) => Object.hasOwn(help.pins, line));
  const listed = info.pins.filter(pin => !series.some(([, , rest]) => rest.test(pin.name)))
    .map(pin => {
      const line = series.find(([, first]) => first === pin.name)?.[0];
      return line ? { ...pin, name: line, enabledWhen: undefined } : pin;
    });
  return Object.entries(PIN_GROUPS).map(([kind, label]) => [label, listed.filter(pin => pin.kind === kind)
    .map(({ name, unit, enabledWhen }) => ({
      name, unit: UNIT_LABELS[unit] ?? unit, text: help.pins[name],
      condition: enabledWhen && (PIN_CONDITIONS[enabledWhen] ?? enabledWhen),
    }))]).filter(([, pins]) => pins.length);
}

/** What a library tile says on hover. `info` is absent until the core's part list arrives. */
export function tileTitle(part, info) {
  const placing = "누르면 빈 자리에, 끌면 놓은 자리에 배치" + (part.key ? ` · 단축키 ${part.key}` : "");
  const help = partHelp(part.type);
  if (!help) return `${part.label} — ${placing}`;
  const pins = info ? helpPins(help, info).flatMap(([group, list]) => list.filter(pin => pin.unit)
    .map(({ name, unit, text, condition }) => `${group} ${name}: ${text} [${unit}]${condition ? ` (${condition})` : ""}`)) : [];
  return [part.label, help.summary, ...pins, placing].join("\n");
}
