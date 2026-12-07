import { parseSI } from "./parts.js";

export const COEFFICIENT_POWERS = [3, 2, 1, 0];
export const COEFFICIENT_KEYS = ["numerator", "denominator"];

export const PRESETS = {
  lpf1: { label: "1차 LPF", fields: [["K", "1"], ["fc (Hz)", "1k"]] },
  lpf2: { label: "2차 LPF", fields: [["K", "1"], ["f₀ (Hz)", "1k"], ["ζ", "0.707"]] },
  leadLag: { label: "Lead–Lag / Type II", fields: [["K", "1"], ["fz (Hz)", "1k"], ["fp (Hz)", "10k"]] },
  pr: { label: "PR 보상기", fields: [["Kp", "1"], ["Kr", "10"], ["f₀ (Hz)", "50"], ["ωc (rad/s)", "5"]] },
};

function withoutLeadingZeros(row) {
  const first = row.findIndex(value => value !== 0);
  return first < 0 ? [0] : row.slice(first);
}

function coefficients(numerator, denominator) {
  if (![...numerator, ...denominator].every(Number.isFinite)) throw Error("계수는 유한한 숫자여야 합니다.");
  const [n, d] = [numerator, denominator].map(withoutLeadingZeros);
  if (d[0] === 0) throw Error("분모는 0일 수 없습니다.");
  if (d.length < 2) throw Error("분모는 1차 이상이어야 합니다. 상수 이득에는 이득 블록을 사용하세요.");
  if (n.length > 4 || d.length > 4) throw Error("최고 차수는 3차입니다.");
  if (n.length > d.length) throw Error("분자 차수는 분모 차수를 초과할 수 없습니다.");
  return { numerator: n, denominator: d };
}

const omega = hz => 2 * Math.PI * hz;

export function presetCoefficients(preset, values, typeII = false) {
  const fields = PRESETS[preset].fields;
  const [gain, second, third, fourth] = fields.map(([label], index) => {
    const value = parseSI(values[index] ?? "");
    if (!Number.isFinite(value)) throw Error(`${label}에 유한한 숫자를 입력하세요.`);
    if ((label.endsWith("(Hz)") || label.endsWith("(rad/s)")) && value <= 0) {
      throw Error(`${label}에 0보다 큰 값을 입력하세요.`);
    }
    if (label === "ζ" && value < 0) throw Error("ζ에 0 이상의 값을 입력하세요.");
    return value;
  });
  switch (preset) {
    case "lpf1":
      return coefficients([gain], [1 / omega(second), 1]);
    case "lpf2": {
      const tau = 1 / omega(second);
      return coefficients([gain], [tau ** 2, 2 * third * tau, 1]);
    }
    case "leadLag":
      return coefficients([gain / omega(second), gain], typeII ? [1 / omega(third), 1, 0] : [1 / omega(third), 1]);
    case "pr": {
      // Kp + 2 Kr ωc s / (s² + 2 ωc s + ω₀²).
      const damping = 2 * fourth;
      const stiffness = omega(third) ** 2;
      return coefficients([gain, damping * (gain + second), gain * stiffness], [1, damping, stiffness]);
    }
  }
}

export function coefficientSlots(values) {
  return COEFFICIENT_POWERS.map(power => values.at(-1 - power)?.toString() ?? "");
}

export function slotCoefficients(rows) {
  const read = key => rows[key].map(text => text.trim() ? parseSI(text) : 0);
  return coefficients(read("numerator"), read("denominator"));
}

const PRECEDENCE = { "+": 1, "-": 1, "*": 2, "/": 2, "^": 4 };
const TOKEN = /\s*(?:(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?|pi|s|[()+*/^-])/y;
const syntax = () => Error("사칙연산과 괄호를 사용해 (분자) / (분모) 형태로 입력하세요.");

function expressionTree(input) {
  const text = input.trim();
  if (text.length > 512) throw Error("s-수식은 512자 이내로 입력하세요.");
  let position = 0;
  let token;
  function advance() {
    if (position === text.length) { token = null; return; }
    TOKEN.lastIndex = position;
    const match = TOKEN.exec(text);
    if (!match) throw syntax();
    position = TOKEN.lastIndex;
    token = match[0].trim();
  }
  function read(minimum) {
    const first = token;
    advance();
    let left;
    if (first === "(") {
      left = read(1);
      if (token !== ")") throw syntax();
      advance();
    } else if (first === "+" || first === "-") {
      left = { operator: first, right: read(3) };
    } else if (first === "s" || first === "pi" || /^\.?\d/.test(first ?? "")) {
      left = { value: first };
    } else {
      throw syntax();
    }
    while (PRECEDENCE[token] >= minimum) {
      const operator = token;
      const precedence = PRECEDENCE[operator];
      advance();
      left = { operator, left, right: read(operator === "^" ? precedence : precedence + 1) };
    }
    return left;
  }
  advance();
  const result = read(1);
  if (token !== null) throw syntax();
  return result;
}

// Polynomial arithmetic uses ascending powers here, then reverses each row for the core.
function polynomial({ value, operator, left, right }) {
  if (value === "s") return [0, 1];
  if (value !== undefined) {
    const number = value === "pi" ? Math.PI : Number(value);
    if (!Number.isFinite(number)) throw Error("계수는 유한한 숫자여야 합니다.");
    return [number];
  }
  const b = polynomial(right);
  const a = left ? polynomial(left) : [0];
  let result;
  if (operator === "+" || operator === "-") {
    result = Array.from({ length: Math.max(a.length, b.length) }, (_, i) =>
      (a[i] ?? 0) + (operator === "+" ? 1 : -1) * (b[i] ?? 0));
  } else if (operator === "*") {
    result = multiply(a, b);
  } else if (operator === "/") {
    if (b.length !== 1 || b[0] === 0) throw Error("다항식 내부 나눗셈의 제수는 0이 아닌 상수여야 합니다.");
    result = a.map(value => value / b[0]);
  } else if (a.length === 1 && b.length === 1) {
    result = [a[0] ** b[0]];
  } else {
    const power = b[0];
    if (b.length !== 1 || !Number.isInteger(power) || power < 0) {
      throw Error("s가 포함된 거듭제곱의 지수는 0 이상의 정수여야 합니다.");
    }
    if (power * (a.length - 1) > 3) throw Error("최고 차수는 3차입니다.");
    result = [1];
    for (let i = 0; i < power; i++) result = multiply(result, a);
  }
  if (!result.every(Number.isFinite)) throw Error("계수는 유한한 숫자여야 합니다.");
  while (result.length > 1 && result.at(-1) === 0) result.pop();
  return result;
}

function multiply(a, b) {
  const length = a.length + b.length - 1;
  if (length > 4) throw Error("최고 차수는 3차입니다.");
  const result = Array(length).fill(0);
  a.forEach((x, i) => b.forEach((y, j) => { result[i + j] += x * y; }));
  return result;
}

export function expressionCoefficients(text) {
  const { operator, left, right } = expressionTree(text);
  if (operator !== "/") throw syntax();
  return coefficients(polynomial(left).reverse(), polynomial(right).reverse());
}

function polynomialLatex(row) {
  const terms = [];
  row.forEach((value, index) => {
    if (value === 0) return;
    const power = row.length - index - 1;
    const magnitude = Math.abs(value);
    const [mantissa, exponent] = String(magnitude).split("e");
    const number = exponent === undefined ? mantissa : `${mantissa}\\times 10^{${Number(exponent)}}`;
    const sign = value < 0 ? (terms.length ? " - " : "-") : (terms.length ? " + " : "");
    terms.push(sign + (magnitude === 1 && power ? "" : number)
      + (power ? "s" : "") + (power > 1 ? `^{${power}}` : ""));
  });
  return terms.join("") || "0";
}

export function transferLatex({ numerator, denominator }) {
  return `H(s) = \\frac{${polynomialLatex(numerator)}}{${polynomialLatex(denominator)}}`;
}

function canSet(n, d) {
  if (n.length > d.length) return false;
  const lead = d[0];
  const direct = n.length === d.length ? n[0] / lead : 0;
  // Each individual edit must be representable before the next one runs.
  return Number.isFinite(direct) && d.slice(1).every((value, index) => {
    const a = value / lead;
    const b = (n[index + 1 - (d.length - n.length)] ?? 0) / lead;
    return Number.isFinite(a) && Number.isFinite(b - direct * a);
  });
}

export function transferParameterOps(id, current, next) {
  const set = (key, value = next[key]) => ({ op: "setParameter", id, key, value });
  const changed = COEFFICIENT_KEYS.filter(key => JSON.stringify(current[key]) !== JSON.stringify(next[key]));
  if (changed.length < 2 || canSet(next.numerator, current.denominator)) return changed.map(key => set(key));
  if (canSet(current.numerator, next.denominator)) return [set("denominator"), set("numerator")];
  // A zero numerator bridges two individually valid but incompatible intermediate pairs.
  return [set("numerator", [0]), set("denominator"), set("numerator")];
}
