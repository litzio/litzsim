import { formatSI } from "./parts.js";
import { parameterFields } from "./value-fields.js";
import { ownEntry } from "./subcircuits.js";

// Recognize a single core literal. The resolved value always comes from layout.
export const literalValue = /^\s*[+-]?\s*(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?[pnumkKMG]?(?:Ohm|ohm|Hz|[HFVAW])?\s*$/;

export const extractionChanged = "회로가 바뀌었습니다. 값을 확인하고 다시 값을 변수로 만들기를 여세요.";

export function canRestoreExtractionFocus(form, canvas) {
  const { activeElement, body } = form.ownerDocument;
  return activeElement === body || activeElement === canvas || form.contains(activeElement);
}

export function extractionTargets(sheet, selected, common) {
  const ids = selected.filter(id => sheet.document.parts[id]?.type !== "label");
  const part = ids.length === 1 && sheet.document.parts[ids[0]];
  const fields = common?.fields ?? (part && part.type !== "transferFunction"
    ? parameterFields(part, sheet.layout.symbols.find(symbol => symbol.id === ids[0])) : []);
  return {
    ids,
    values: fields.filter(field => field.scalar && !field.textExpression && !field.options && !field.match).map(field => {
      const { name, label, unit } = field;
      const sources = ids.map(id => ownEntry(sheet.document.parts[id].parameters, name));
      const numbers = ids.map(id => ownEntry(ownEntry(sheet.layout.resolvedParameters, id), name));
      const expressions = [...new Set(sources.filter(source => typeof source === "string" && !literalValue.test(source)))];
      const [value] = numbers;
      const different = numbers.some(number => number !== value);
      const problem = [different && "값이 서로 다름", expressions.length && expressions.join(", ")].filter(Boolean).join(" · ")
        || (!Number.isFinite(value) ? "숫자 값을 확인할 수 없음" : "");
      return { name, label, unit, value, source: sources[0], problem };
    }),
  };
}

export async function applyVariableExtraction(openedSheet, currentSheet, ids, field, name, apply) {
  if (openedSheet !== currentSheet) throw Error(extractionChanged);
  if (field.problem) throw Error(field.problem);
  const variables = openedSheet.layout.variables;
  const existing = ownEntry(variables, name);
  if (existing?.kind === "transfer") throw Error(`s-수식에 이미 쓰는 이름입니다(${name}). 다른 이름을 입력하세요.`);
  if (existing && existing.value !== field.value) {
    const value = formatSI(existing.value, { unit: field.unit, space: true });
    throw Error(`${name}의 현재 값은 ${value}입니다. 다른 이름을 입력하세요.`);
  }
  const ops = ids.map(id => ({ op: "setParameter", id, key: field.name, value: name }));
  if (!existing) ops.unshift({ op: "setVariable", name, value: field.source });
  await apply(ops);
  return `${name} ${existing ? "참조 연결" : "변수 생성"} · 소자 ${ids.length}개에 적용`;
}
