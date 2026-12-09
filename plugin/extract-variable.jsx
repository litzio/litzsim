import React from "react";
import { isComposing } from "./field-edits.js";
import { formatSI, parseSI, scalarInput } from "./parts.js";
import { expressionProblem } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";

export const ExtractVariable = React.createContext(null);
export const extractLabel = "값을 변수로 만들기…";
const caption = { fontSize: "var(--font-size-xs)", overflowWrap: "anywhere" };
const stack = { display: "grid", gap: "var(--space-1)", minWidth: 0 };

export function extractionField(sheet, ids, field) {
  if (!field.scalar || field.options || field.textExpression || field.match) return null;
  const sources = ids.map(id => sheet.document.parts[id]?.parameters[field.name]);
  if (!sources.every(source => Number.isFinite(typeof source === "string" ? parseSI(source) : source))) return null;
  const numbers = ids.map(id => sheet.layout.resolvedParameters[id]?.[field.name]);
  if (!numbers.every(Number.isFinite)) return null;
  return { ...field, ids, value: numbers[0], source: sources[0], mixed: numbers.some(value => value !== numbers[0]) };
}

const show = (field, value = field.value) => formatSI(value, { unit: field.unit, space: true });

function extractIntent(sheet, field, name, explicit) {
  const value = explicit === undefined ? field.value : parseSI(explicit);
  if (!Number.isFinite(value)) return { problem: "변수에 넣을 숫자 값을 입력하세요." };
  if (field.mixed && explicit === undefined) return { problem: "선택한 소자의 값이 다릅니다." };
  const existing = sheet.layout.variables?.[name];
  if (existing && Math.abs(existing.value - value) > Number.EPSILON * Math.max(Math.abs(value), Math.abs(existing.value))) {
    return { problem: `${name}은(는) 이미 ${show(field, existing.value)}입니다. 다른 이름을 입력하세요.` };
  }
  const source = explicit === undefined ? field.source : scalarInput(explicit);
  const refs = field.ids.map(id => ({ op: "setParameter", id, key: field.name, value: name }));
  return {
    ops: existing ? refs : [{ op: "setVariable", name, value: source }, ...refs],
    existing: Boolean(existing),
  };
}

function useSubmit(extraction) {
  const [problem, setProblem] = React.useState(null);
  const [pending, setPending] = React.useState(false);
  async function submit(field, name, explicit, after) {
    if (pending || !name.trim()) return;
    const intent = extractIntent(extraction.sheet, field, name.trim(), explicit);
    if (intent.problem) { setProblem(intent.problem); return; }
    setPending(true);
    const error = await extraction.apply(intent.ops, name.trim(), intent.existing);
    setPending(false);
    if (error) setProblem(expressionProblem(error));
    else after();
  }
  return { problem, setProblem, pending, submit };
}

export function ExtractForm({ ui, fields, extraction, close, showFields = false }) {
  const [key, setKey] = React.useState(fields[0].name);
  const field = fields.find(item => item.name === key);
  const [name, setName] = React.useState(extraction.suggest ? `${field.ids[0]}_${field.name}` : "");
  const result = useSubmit(extraction);
  const input = React.useRef(null);
  React.useEffect(() => {
    input.current?.focus({ preventScroll: true });
    input.current?.select();
  }, []);
  const blocked = field.mixed ? "선택한 소자의 값이 다릅니다." : null;
  return <div style={stack} data-extract-form onKeyDown={event => {
    if (event.key === "Escape" && !isComposing(event)) {
      event.stopPropagation();
      close();
    }
  }}>
    {showFields && <div role="group" aria-label="변수로 만들 값" style={stack}>
      {fields.map(item => <ui.Button key={item.name} type="button" size="sm"
        variant={item.name === key ? "default" : "ghost"} aria-pressed={item.name === key}
        style={{ justifyContent: "start", height: "var(--size-control-compact)" }}
        onClick={() => { setKey(item.name); result.setProblem(null); input.current?.focus(); }}>
        {`${item.label} · ${item.mixed ? "여러 값" : show(item)}`}
      </ui.Button>)}
    </div>}
    <ui.Input compact ref={input} size={1} aria-label="변수 이름" placeholder="변수 이름" value={name}
      disabled={Boolean(blocked)} readOnly={result.pending}
      aria-invalid={Boolean(result.problem)} onChange={event => { setName(event.target.value); result.setProblem(null); }}
      onKeyDown={event => {
        if (event.key !== "Enter" || isComposing(event)) return;
        event.preventDefault();
        event.stopPropagation();
        void result.submit(field, name, undefined, close);
      }} />
    {(blocked || result.problem) && <span role="alert" style={caption}>{blocked || result.problem}</span>}
  </div>;
}

export function useExtractionSuggestion(extraction, field, draft, shown) {
  const result = useSubmit(extraction);
  const assignment = /^([^=]+)=(.*)$/.exec(draft);
  const name = (assignment?.[1] ?? draft).trim();
  const enabled = extraction?.mode === "b" && field && draft !== shown;
  const bareName = /^[\p{L}_][\p{L}\p{N}_]*$/u.test(name);
  const knownName = Object.hasOwn(extraction?.sheet.document.variables ?? {}, name);
  const explicit = assignment?.[2]?.trim();
  const candidate = enabled && (assignment || bareName)
    ? extractIntent(extraction.sheet, field, name, explicit)
    : null;
  const preview = useEditPreview(extraction?.context, candidate?.ops);
  const offer = Boolean(candidate && (assignment || preview?.response || (bareName && (field.mixed || knownName))));
  const message = !offer ? null : result.problem ?? candidate.problem ?? (preview?.error && expressionProblem(preview.error));
  return {
    offer, message, pending: result.pending, checking: Boolean(candidate && preview?.pending),
    pauseBlur: Boolean(candidate && (offer || preview?.pending)),
    reset: () => result.setProblem(null),
    text: offer && !message && (candidate.existing ? `${name} 참조 연결`
      : `${name} 없음 · ${show(field, assignment ? parseSI(explicit) : field.value).replace(" ", "\u00a0")}로 만들기`),
    submit: after => result.submit(field, name, explicit, after),
  };
}
