import { literalValue } from "./extract-variable.js";
import { formatSI } from "./parts.js";
import { duplicateVariableName, expressionProblem } from "./rules.js";

// Korean text for the core's `expression.reason` codes (docs/guide/cli.md). A code that is
// not listed keeps the core's own message, so a newer core still explains itself.
const REASONS = {
  unknownFunction: text => `‘${text}’ 함수가 없습니다.`,
  argumentCount: text => `함수의 인자 수가 맞지 않습니다: ${text}`,
  expectedCall: text => `‘${text}’ 뒤에 여는 괄호 (가 필요합니다.`,
  unclosedParenthesis: () => "여는 괄호 (에 맞는 닫는 괄호 )가 없습니다.",
  unclosedBracket: () => "여는 괄호 [에 맞는 닫는 괄호 ]가 없습니다.",
  unmatchedParenthesis: () => "닫는 괄호 )에 맞는 여는 괄호 (가 없습니다.",
  invalidUnit: text => `숫자 뒤의 ‘${text}’ 단위를 알 수 없습니다.`,
  ambiguousUnit: text => `‘${text}’ 글자가 단위인지 변수인지 정할 수 없습니다. 곱셈이면 *를 넣으세요.`,
  invalidNumber: text => `숫자 형식이 맞지 않습니다: ${text}`,
  sNotAllowed: text => `‘${text}’ 자리에는 숫자 수식만 쓸 수 있습니다.`,
  sExpressionNotAllowed: text => `s-수식 ‘${text}’ 자리에는 숫자 수식만 쓸 수 있습니다.`,
  ambiguousName: text => `‘${text}’ 이름이 수식 블록의 입력이나 시각 이름과 겹칩니다.`,
  invalidCharacter: text => `수식에 쓸 수 없는 글자입니다: ${text}`,
  expectedOperand: () => "숫자, 이름 또는 여는 괄호가 필요합니다.",
  expectedOperator: () => "연산자(+ - * / **)나 쉼표가 필요합니다.",
  expectedCoefficients: () => "tf에는 [1, 2] 같은 계수 배열이 필요합니다.",
  orderTooHigh: () => "계수 배열의 차수가 너무 높습니다.",
  tooDeep: () => "괄호나 함수가 너무 깊게 겹쳤습니다.",
};

export function instanceProblem(problem) {
  const message = expressionProblem(problem);
  if (!problem.targetId?.includes("/")) return { message };
  const paths = [...new Set([problem.targetId, ...(problem.relatedIds ?? [])].filter(id => id.includes("/")))];
  const instances = paths.slice(0, 3);
  const more = paths.length > 3 ? ` 외 ${paths.length - 3}곳` : "";
  return { message: `${instances.join(", ")}${more} · ${message}`, instances };
}

/**
 * What to show for a refused variable edit, and the range to select in `source`.
 * The core can refuse the edit because of another formula. Its range then belongs to that text.
 */
export function formulaProblem(problem, source, name) {
  const { reason, chain, expression, path } = problem;
  const own = path?.endsWith("/variables/" + name);
  if (reason === "cycle" && chain?.length) {
    const message = `순환 참조입니다: ${chain.join(" → ")}`;
    if (own && expression) return { message, start: expression.start, end: expression.end };
    // The cycle was reported at another variable. Point at the name that leads into it from here.
    const next = chain[chain.indexOf(name) + 1];
    const found = chain.includes(name) && next && new RegExp(`(?<!\\w)${next}(?!\\w)`).exec(source);
    return found ? { message, start: found.index, end: found.index + next.length } : { message };
  }
  if (!own || !expression) return instanceProblem(problem);
  return sourceProblem(problem, source);
}

export function sourceProblem(problem, source) {
  const { expression } = problem;
  const { start, end } = expression;
  if (expression.reason === "undefinedVariable") return { message: expressionProblem(problem), start, end, showPosition: false };
  const message = Object.hasOwn(REASONS, expression.reason)
    ? REASONS[expression.reason](source.slice(start, end)) : expressionProblem(problem);
  return { message, start, end };
}

export function problemPosition(source, start) {
  const before = source.slice(0, start).split("\n");
  return { line: before.length, column: [...before.at(-1)].length + 1 };
}

export function problemText({ message, start, showPosition = true }, source) {
  if (start === undefined || !showPosition) return message;
  const { line, column } = problemPosition(source, start);
  return `${line}줄 ${column}번째 글자 · ${message}`;
}

/** The names a formula reads. Units and functions can be among them. */
export const formulaNames = source => source.match(/(?<![\w.])[A-Za-z_]\w*/g) ?? [];

export const refusedName = problem => /^(Invalid or reserved variable name$|inf is a reserved name)/.test(problem?.message);

export function variableNameProblem(problem) {
  const { message, path } = problem;
  if (message === "Variable name already exists") return duplicateVariableName;
  if (refusedName(problem)) return "예약어이거나 변수 이름 규칙에 맞지 않습니다.";
  if (message === "Ambiguous math function name") return "수식 블록의 입력이나 시각 이름과 겹칩니다. " + path;
  if (message?.startsWith("Ambiguous unit")) return "수식의 단위와 겹칩니다. " + path;
  return expressionProblem(problem);
}

const variableUsers = variable => (variable?.uses ?? []).flatMap(path => /\/variables\/([^/]+)$/.exec(path)?.[1] ?? []);

/** The variables a selected one reads and the ones that read it, from the core's direct uses. */
export function relatedVariables(variables, name) {
  const related = new Map(variableUsers(variables[name]).map(user => [user, "사용"]));
  for (const other of Object.keys(variables)) if (variableUsers(variables[other]).includes(name)) related.set(other, "참조");
  return related;
}

export function variableResult(variable) {
  if (variable?.kind === "transfer") return variable.order + "차";
  return Number.isFinite(variable?.value) ? formatSI(variable.value, { space: true }) : "—";
}

/** A row marks formulas only, so plain values stay unmarked. */
export const isFormula = ({ kind, source }) => kind === "number" && typeof source === "string" && !literalValue.test(source);

const alphabetical = (a, b) => a.localeCompare(b, "en") || (a < b ? -1 : 1);

/** Number and s-expression names. A search puts its closest name first, so Enter picks it. */
export function variableGroups(variables, query) {
  const typed = query.trim();
  const lower = typed.toLowerCase();
  const rank = name => !typed || name === typed ? 0 : name.toLowerCase() === lower ? 1
    : name.toLowerCase().startsWith(lower) ? 2 : 3;
  const groups = { number: [], transfer: [] };
  for (const name of Object.keys(variables)) if (name.toLowerCase().includes(lower)) groups[variables[name].kind].push(name);
  return Object.entries(groups).map(([kind, names]) => ({ kind,
    names: names.sort((a, b) => rank(a) - rank(b) || alphabetical(a, b)) }))
    .filter(({ names }) => names.length)
    .sort((a, b) => rank(a.names[0]) - rank(b.names[0]));
}

// The core lists its functions with English descriptions. A function without text here shows that.
const FUNCTION_TEXT = {
  sin: "사인(라디안)", cos: "코사인(라디안)", tan: "탄젠트(라디안)", asin: "역사인", acos: "역코사인", atan: "역탄젠트",
  atan2: "사분면을 구분하는 역탄젠트", sinh: "쌍곡사인", cosh: "쌍곡코사인", tanh: "쌍곡탄젠트", pow: "x의 y제곱",
  pwr: "|x|의 y제곱", sqr: "제곱", sqrt: "제곱근", hypot: "제곱합의 제곱근", exp: "지수 함수", ln: "자연로그", log10: "상용로그",
  abs: "절댓값", sign: "부호", ceil: "올림", floor: "내림", min: "최솟값", max: "최댓값", tf: "계수로 쓰는 전달함수",
};
const CONSTANT_TEXT = { pi: "원주율", s: "라플라스 변수" };

/** Names a variable's formula can use. `catalog` is the core's `functions` reply. */
export function formulaCandidates(variables, self, catalog) {
  const blocked = new Set(self ? [self] : []);
  const waiting = [...blocked];
  while (waiting.length) for (const user of variableUsers(variables[waiting.pop()])) {
    if (!blocked.has(user)) { blocked.add(user); waiting.push(user); }
  }
  return [
    ...Object.keys(variables).filter(name => name !== self).sort(alphabetical).map(name => ({ name, insert: name,
      detail: blocked.has(name) ? "순환 참조" : (variables[name].kind === "transfer" ? "s-수식 " : "") + variableResult(variables[name]),
      blocked: blocked.has(name) })),
    ...(catalog?.constants ?? []).filter(({ contexts }) => contexts.includes("sExpression")).map(({ name, description }) => ({ name, insert: name, detail: CONSTANT_TEXT[name] ?? description })),
    ...(catalog?.functions ?? []).map(({ name, aliases, signature, description }) => ({ name, aliases, insert: name + "(",
      label: signature, detail: FUNCTION_TEXT[name] ?? description })),
  ];
}

/** The name being typed at the caret. Letters after a digit are a unit, not a name. */
export function wordAt(text, caret) {
  const word = /[A-Za-z_]\w*$/.exec(text.slice(0, caret))?.[0] ?? "";
  const start = caret - word.length;
  return /[\w.]$/.test(text.slice(0, start)) ? { start: caret, word: "" } : { start, word };
}

export function matchingCandidates(candidates, word) {
  const lower = word.toLowerCase();
  const names = ({ name, aliases = [] }) => [name, ...aliases].map(text => text.toLowerCase());
  const starts = item => names(item).some(name => name.startsWith(lower));
  return [...candidates.filter(starts), ...candidates.filter(item => !starts(item) && names(item).some(name => name.includes(lower)))];
}
