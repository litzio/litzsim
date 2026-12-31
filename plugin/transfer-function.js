import { formatSI, parseSI } from "./parts.js";

export const COEFFICIENT_KEYS = ["numerator", "denominator"];

export function coefficientSlots(values, order) {
  return Array.from({ length: order + 1 }, (_, i) => values.at(i - order - 1)?.toString() ?? "");
}

export function slotCoefficients(rows, source = {}) {
  return Object.fromEntries(COEFFICIENT_KEYS.map(key => {
    const values = rows[key].map((text, i) => {
      if (!text.trim()) return 0;
      const original = source[key]?.at(i - rows[key].length);
      if (original?.toString() === text) return original;
      const value = parseSI(text);
      return Number.isFinite(value) ? value : text;
    });
    // Keep explicit leading zeros already in the file. Added empty powers are padding.
    while (values.length > 1 && values[0] === 0 && values.length > (source[key]?.length ?? 0)) values.shift();
    return [key, values];
  }));
}

export function transferExpression({ numerator, denominator }) {
  function polynomial(row) {
    let text = "";
    row.forEach((value, index) => {
      if (value === 0) return;
      const power = row.length - index - 1;
      const magnitude = Math.abs(value);
      text += value < 0 ? "-" : text ? "+" : "";
      if (!power || magnitude !== 1) text += String(magnitude) + (power ? "*" : "");
      if (power) text += power === 1 ? "s" : "s^" + power;
    });
    return text || "0";
  }
  return "(" + polynomial(numerator) + ")/(" + polynomial(denominator) + ")";
}

export function transferNames({ syntax }) {
  const nodes = syntax.expression ?? [...syntax.numerator, ...syntax.denominator].flat();
  return [...new Set(nodes.filter(node => node.kind === "name").map(node => node.name))];
}

// The core supplies postorder nodes. Only these node types and tokens can emit TeX.
const BINARY = {
  "+": [1, " + "], "-": [1, " - "], "*": [2, "\\cdot "], "/": [2], "^": [4],
};

function numericLatex(value, followedByPower = false) {
  const [mantissa, exponent] = String(value).split("e");
  if (exponent !== undefined) return mantissa + "\\times 10^{" + Number(exponent) + "}";
  const prefix = mantissa.match(/[TGMkµmnpf]$/)?.[0];
  if (!prefix) return mantissa;
  const suffix = prefix === "µ" ? "\\,{\\mu}" : "\\,\\mathrm{" + prefix + "}";
  return mantissa.slice(0, -1) + suffix + (followedByPower ? "\\cdot " : "");
}

function syntaxLatex(nodes, compact, expansion) {
  // A reference can double the size at every level. Charge each visit, including aliases.
  if (expansion && (expansion.remaining -= nodes.length) < 0) throw expansion.limit;
  const terms = [];
  const wrap = (term, minimum) => term.precedence < minimum ? "\\left(" + term.tex + "\\right)" : term.tex;
  for (const node of nodes) {
    const child = index => {
      const term = Number.isInteger(index) && terms[index];
      if (!term) throw Error("Invalid transfer display child");
      return term;
    };
    let precedence = 5;
    let tex;
    switch (node.kind) {
      case "number": {
        const number = /^([+-]?(?:\d+\.?\d*|\.\d+))(?:[eE]([+-]?\d+))?([A-Za-z]*)$/.exec(node.literal);
        if (!number) throw Error("Invalid transfer display number");
        const [, mantissa, exponent, suffix] = number;
        const value = parseSI(node.literal);
        const formatted = compact && mantissa.length > 8 && Number.isFinite(value) ? formatSI(value) : null;
        if (mantissa.startsWith("-")) precedence = 3;
        else if (exponent || suffix || /[a-zµ]/i.test(formatted ?? "")) precedence = 2;
        tex = formatted === null
          ? mantissa + (exponent ? "\\times 10^{" + exponent + "}" : "")
            + (suffix ? "\\mathrm{" + suffix + "}" : "")
          : numericLatex(formatted);
        break;
      }
      case "name": {
        if (typeof node.name !== "string" || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(node.name)) {
          throw Error("Invalid transfer display name");
        }
        const variable = expansion && Object.hasOwn(expansion.variables, node.name) && expansion.variables[node.name];
        if (variable?.kind === "transfer") {
          terms.push(syntaxLatex(variable.syntax, compact, expansion));
          continue;
        }
        tex = "\\mathrm{" + node.name.replaceAll("_", "\\_") + "}";
        break;
      }
      case "pi": tex = "\\pi"; break;
      case "s": tex = "s"; break;
      case "tf": {
        const row = indices => "[" + indices.map(index => child(index).tex).join(", ") + "]";
        tex = "\\operatorname{tf}\\left(" + row(node.numerator) + ", " + row(node.denominator) + "\\right)";
        break;
      }
      case "call": {
        if (typeof node.name !== "string" || !/^[A-Za-z][A-Za-z0-9]*$/.test(node.name)
            || !Array.isArray(node.arguments) || !node.arguments.length) {
          throw Error("Invalid transfer display call");
        }
        const args = node.arguments.map(index => child(index).tex);
        tex = node.name.toLowerCase() === "sqrt" && args.length === 1
          ? "\\sqrt{" + args[0] + "}"
          : "\\operatorname{" + node.name + "}\\left(" + args.join(", ") + "\\right)";
        break;
      }
      case "negate":
        precedence = 3;
        tex = "-" + wrap(child(node.operand), 4);
        break;
      case "binary": {
        if (!Object.hasOwn(BINARY, node.operator)) throw Error("Invalid transfer display operator");
        const [strength, separator] = BINARY[node.operator];
        const left = child(node.left);
        const right = child(node.right);
        precedence = strength;
        if (node.operator === "/") {
          tex = "\\frac{" + left.tex + "}{" + right.tex + "}";
          precedence = 5;
        } else if (node.operator === "^") {
          tex = wrap(left, 5) + "^{" + right.tex + "}";
        } else {
          tex = wrap(left, strength) + separator + wrap(right, strength + 1);
        }
        break;
      }
      default: throw Error("Invalid transfer display node");
    }
    if (expansion && tex.length > 4096) throw expansion.limit;
    terms.push({ tex, precedence });
  }
  if (!terms.length) throw Error("Empty transfer display");
  return terms.at(-1);
}

export function expandedExpressionLatex(nodes, variables) {
  const expansion = { variables, remaining: 256, limit: Symbol() };
  try {
    return syntaxLatex(nodes, false, expansion).tex;
  } catch (error) {
    if (error === expansion.limit) return null;
    throw error;
  }
}

export function symbolicTransferLatex({ source, syntax }, { compact = false } = {}) {
  if (syntax.expression) return "H(s) = " + syntaxLatex(syntax.expression, compact).tex;
  const row = key => syntax[key].flatMap((nodes, index) => {
    const value = source[key][index];
    if (value === 0) return [];
    const power = syntax[key].length - index - 1;
    const { tex, precedence } = compact && typeof value === "number"
      ? { tex: numericLatex(formatSI(value), power > 0) } : syntaxLatex(nodes, compact);
    if (!power) return [tex];
    const coefficient = value === 1 ? "" : value === -1 ? "-" : typeof value === "string" && precedence < 4
      ? "\\left(" + tex + "\\right)" : tex;
    return [`${coefficient} s${power > 1 ? "^{" + power + "}" : ""}`];
  }).join(" + ").replaceAll(" + -", " - ") || "0";
  return "H(s) = \\frac{" + row("numerator") + "}{" + row("denominator") + "}";
}

function polynomialLatex(row, compact) {
  const terms = [];
  row.forEach((value, index) => {
    if (value === 0) return;
    const power = row.length - index - 1;
    const magnitude = Math.abs(value);
    const number = numericLatex(compact ? formatSI(magnitude) : magnitude, power > 0);
    const sign = value < 0 ? (terms.length ? " - " : "-") : (terms.length ? " + " : "");
    terms.push(sign + (magnitude === 1 && power ? "" : number)
      + (power ? "s" : "") + (power > 1 ? `^{${power}}` : ""));
  });
  return terms.join("") || "0";
}

export function transferLatex({ numerator, denominator }, { compact = false, prefix = "H(s) = " } = {}) {
  return prefix + "\\frac{" + polynomialLatex(numerator, compact) + "}{" + polynomialLatex(denominator, compact) + "}";
}

export function transferParameterOps(id, current, next) {
  const keys = Object.hasOwn(next, "expression") ? ["expression"] : COEFFICIENT_KEYS;
  return keys.filter(key => JSON.stringify(current[key]) !== JSON.stringify(next[key]))
    .map(key => ({ op: "setParameter", id, key, value: next[key] }));
}
