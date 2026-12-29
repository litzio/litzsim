import { DisplayOptions } from "./properties.jsx";
import { renameOps } from "./rules.js";
import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import {
  COEFFICIENT_KEYS, COEFFICIENT_POWERS, PRESETS, coefficientSlots, expandedExpressionLatex,
  presetCoefficients, slotCoefficients, symbolicTransferLatex, transferLatex, transferParameterOps,
} from "./transfer-function.js";
import { formatSI, parseSI } from "./parts.js";
import { arrayText, expressionProblem } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";

const stack = { display: "grid", gap: "var(--space-2)", minWidth: 0 };
const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const danger = { ...muted, color: "var(--id-color-danger)", overflowWrap: "anywhere" };
const modes = [
  { value: "coefficients", label: "차수별 계수" },
  { value: "preset", label: "전력전자 프리셋" },
  { value: "expression", label: "s-수식" },
  { value: "arrays", label: "계수 배열" },
];

function Formula({ ui, latex, label, copyable = true, copySource = latex }) {
  const html = React.useMemo(() => katex.renderToString(latex, { displayMode: true }), [latex]);
  const area = React.useRef(null);
  const equation = React.useRef(null);
  const [copy, setCopy] = React.useState("");
  React.useEffect(() => { setCopy(""); }, [copySource]);
  React.useLayoutEffect(() => {
    const box = area.current;
    const formula = equation.current;
    const fit = () => {
      if (box.clientWidth > 2) formula.style.zoom = String(Math.min(1, (box.clientWidth - 2) / formula.offsetWidth));
    };
    const observer = new ResizeObserver(fit);
    observer.observe(box);
    observer.observe(formula);
    fit();
    return () => observer.disconnect();
  }, [html]);
  async function copyLatex() {
    try {
      await navigator.clipboard.writeText(copySource);
      setCopy("복사했습니다.");
    } catch {
      setCopy("복사하지 못했습니다. 아래 LaTeX를 선택해 복사하세요.");
    }
  }
  return <>
    {label && <span style={muted}>{label}</span>}
    <div ref={area} data-transfer-formula="" style={{ textAlign: "center", overflow: "hidden", minWidth: 0 }}>
      <div ref={equation} style={{ display: "inline-block", width: "max-content" }}
        dangerouslySetInnerHTML={{ __html: html }} />
    </div>
    {copyable && <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "var(--space-2)" }}>
      <ui.Button type="button" size="sm" aria-label={`${label} LaTeX 복사`} onClick={copyLatex}>LaTeX 복사</ui.Button>
      {copy && <span role="status" style={muted}>{copy}</span>}
    </div>}
    {copy.startsWith("복사하지") && <input aria-label="LaTeX" readOnly value={copySource}
      onFocus={event => event.target.select()} style={{ width: "100%", minWidth: 0 }} />}
  </>;
}

function CoefficientRows({ ui, rows, disabled, draftActive, onChange }) {
  const [focused, setFocused] = React.useState(null);
  return COEFFICIENT_KEYS.map((key, row) => {
    const label = row === 0 ? "분자" : "분모";
    return <div key={key} role="group" aria-label={label} style={{
      ...stack, paddingBottom: row === 0 ? "var(--space-2)" : undefined,
      borderBottom: row === 0 ? "1px solid var(--id-color-text-muted)" : undefined,
    }}>
      <span style={muted}>{label}</span>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(0, 1fr))", gap: "var(--space-1)" }}>
        {["s³", "s²", "s", "상수"].map((power, column) => {
          const field = `${key}:${column}`;
          const text = rows[key][column];
          const value = parseSI(text);
          const shown = focused !== field && Number.isFinite(value) ? formatSI(value) : text;
          return <label key={power} style={{ ...stack, textAlign: "center" }}>
            <span style={muted}>{power}</span>
            <ui.Input aria-label={`${label} ${power}`} value={shown} title={text}
              onFocus={() => setFocused(field)} onBlur={() => setFocused(null)}
              data-circuit-draft={draftActive || undefined}
              disabled={disabled} placeholder="0" style={{ width: "100%", minWidth: 0, paddingInline: "var(--space-1)" }}
              onChange={event => onChange(key, COEFFICIENT_POWERS[column], event.target.value)} />
          </label>;
        })}
      </div>
    </div>;
  });
}

const arrayInput = text => {
  if (!text.trimStart().startsWith("[")) return text;
  try {
    return JSON.parse(text);
  } catch {
    throw Error("계수 목록을 JSON 배열로 입력하세요.");
  }
};

export function TransferFunctionDialog({ ui, id, part, display, variables, context, disabled, commit, onClose }) {
  const { parameters } = part;
  const [name, setName] = React.useState(id);
  const [options, setOptions] = React.useState({});
  const appearance = Object.entries(options).filter(([key, show]) => (part[key] !== false) !== show)
    .map(([key, show]) => ({ op: key === "showName" ? "setShowName" : "setShowValue", id, show }));
  const hasExpression = typeof parameters.expression === "string";
  const fitsSlots = display.denominator.length <= COEFFICIENT_POWERS.length;
  const [mode, setMode] = React.useState(hasExpression ? "expression" : fitsSlots ? "coefficients" : "arrays");
  const [drafts, setDrafts] = React.useState({});
  const [preset, setPreset] = React.useState("lpf1");
  const [presetDraft, setPresetDraft] = React.useState(null);
  const [problem, setProblem] = React.useState("");
  const savedState = arrayText(parameters.initialState ?? []);
  const [initialState, setInitialState] = React.useState(savedState);
  const formId = React.useId();
  const errorId = React.useId();
  const pending = React.useRef(false);

  const draft = drafts[mode];
  const rows = drafts.coefficients ?? Object.fromEntries(COEFFICIENT_KEYS.map(key =>
    [key, coefficientSlots(parameters[key] ?? display[key])]));
  const presetValues = presetDraft ?? {
    fields: PRESETS[preset].fields.map(([, value]) => value), typeII: false,
  };
  const expression = drafts.expression ?? parameters.expression ?? "";
  const arrays = drafts.arrays ?? Object.fromEntries(COEFFICIENT_KEYS.map(key => {
    const values = parameters[key] ?? display[key];
    return [key, values.some(value => typeof value === "string") ? JSON.stringify(values) : arrayText(values)];
  }));
  function update(values) {
    setDrafts(current => ({ ...current, [mode]: values }));
    setProblem("");
  }

  let ops = null;
  let inputProblem = "";
  try {
    let next;
    if (mode === "coefficients" && draft) next = slotCoefficients(rows, parameters);
    if (mode === "preset") next = presetCoefficients(preset, presetValues.fields, presetValues.typeII);
    if (mode === "expression" && draft !== undefined) next = { expression };
    if (mode === "arrays" && draft) next = Object.fromEntries(COEFFICIENT_KEYS.map(key => [key, arrayInput(arrays[key])]));
    ops = next ? transferParameterOps(id, parameters, next) : [];
    if (initialState !== savedState) {
      ops.push({ op: "setParameter", id, key: "initialState", value: initialState.trim() || null });
    }
  } catch (error) {
    inputProblem = error.message;
  }
  const preview = useEditPreview(context, ops);
  const candidate = preview?.response?.transferFunctions[id];
  const shown = candidate ?? (!ops?.length && !inputProblem ? display : null);
  const expanded = shown?.syntax.expression && expandedExpressionLatex(shown.syntax.expression, variables);
  const error = problem || inputProblem || (preview?.error && expressionProblem(preview.error));

  const changes = [...(ops ?? []), ...appearance, ...renameOps(id, name)];
  function close() {
    if (!pending.current) onClose();
  }

  async function apply(event) {
    event.preventDefault();
    if (disabled || pending.current || !changes.length || error || !shown) return;
    pending.current = true;
    try {
      const result = await commit(changes);
      if (result?.problem) setProblem(expressionProblem(result.problem));
      else if (result) onClose();
    } finally {
      pending.current = false;
    }
  }

  return <ui.Dialog open onOpenChange={open => { if (!open) close(); }} title="전달함수 편집"
    description={`${id} · 연속 전달함수`} size="wide" actions={<>
      <ui.Button type="button" size="sm" disabled={disabled} onClick={close}>취소</ui.Button>
      <ui.Button type="submit" form={formId} size="sm" variant="default"
        disabled={disabled || !changes.length || !!error || !shown}>적용</ui.Button>
    </>}>
    <style>{katexCss}</style>
    <form id={formId} style={{ ...stack, gap: "var(--space-3)" }} onSubmit={apply}>
      <ui.Select label="입력 방식" value={mode} disabled={disabled} options={fitsSlots ? modes : modes.filter(item => item.value !== "coefficients")} onValueChange={next => {
        setMode(next);
        setProblem("");
      }} />
      {mode === "coefficients" && <>
        <CoefficientRows ui={ui} rows={rows} disabled={disabled} draftActive={draft !== undefined} onChange={(key, power, value) =>
          update({ ...rows, [key]: rows[key].map((text, index) => COEFFICIENT_POWERS[index] === power ? value : text) })} />
        <span style={muted}>빈 칸은 0으로 처리합니다. 10k, 100u처럼 입력할 수 있습니다.</span>
      </>}
      {mode === "preset" && <>
        <ui.Select label="프리셋" value={preset} disabled={disabled}
          options={Object.entries(PRESETS).map(([value, { label }]) => ({ value, label }))}
          onValueChange={next => { setPreset(next); setPresetDraft(null); setProblem(""); }} />
        <div style={{ ...stack, gridTemplateColumns: "repeat(2, minmax(0, 1fr))" }}>
          {PRESETS[preset].fields.map(([label], index) => <label key={label} style={stack}>
            <span style={muted}>{label}</span>
            <ui.Input value={presetValues.fields[index]} disabled={disabled}
              data-circuit-draft={presetDraft !== null || undefined}
              style={{ width: "100%", minWidth: 0 }}
              onChange={event => {
                setPresetDraft({ ...presetValues, fields: presetValues.fields.map((text, i) => i === index ? event.target.value : text) });
                setProblem("");
              }} />
          </label>)}
        </div>
        {preset === "leadLag" && <label style={muted}>
          <input type="checkbox" checked={presetValues.typeII} disabled={disabled}
            data-circuit-draft={presetDraft !== null || undefined}
            onChange={event => { setPresetDraft({ ...presetValues, typeII: event.target.checked }); setProblem(""); }} /> 원점 극 추가 (Type II)
        </label>}
      </>}
      {mode === "expression" && <label style={stack}>
        <span style={muted}>s-수식 (곱셈은 *)</span>
        <ui.Input value={expression} disabled={disabled} aria-invalid={!!error} aria-describedby={error ? errorId : undefined}
          data-circuit-draft={draft !== undefined || undefined}
          placeholder="w_c/(s+w_c)" onChange={event => update(event.target.value)} />
      </label>}
      {mode === "arrays" && <>
        {COEFFICIENT_KEYS.map((key, index) => <label key={key} style={stack}>
          <span style={muted}>{index === 0 ? "분자 계수" : "분모 계수"}</span>
          <ui.Input value={arrays[key]} disabled={disabled} aria-invalid={!!error} data-parameter={key}
            data-circuit-draft={draft !== undefined || undefined}
            onChange={event => update({ ...arrays, [key]: event.target.value })} />
        </label>)}
        <span style={muted}>숫자는 공백이나 쉼표로 구분하세요. 수식이 있으면 [1, "w_c"]처럼 입력하세요.</span>
      </>}
      <details>
        <summary>초기 상태</summary>
        <label style={stack}>
          <span style={muted}>초기 상태 벡터 (공백 또는 쉼표로 구분)</span>
          <ui.Input value={initialState} disabled={disabled} data-circuit-draft={initialState !== savedState || undefined}
            onChange={event => { setInitialState(event.target.value); setProblem(""); }} />
        </label>
      </details>
      {error && (mode === "expression" && ui.FieldError
        ? <ui.FieldError id={errorId}>{error}</ui.FieldError>
        : <span role="alert" id={errorId} style={danger}>{error}</span>)}
      {shown && <section aria-label="수식 미리보기" style={{ ...stack, background: "var(--id-color-surface-subtle)", padding: "var(--space-3)" }}>
        <strong>{expanded ? "펼친 수식" : "원본 수식"} · 분모 {shown.order}차 · 직접 전달 {shown.directFeedthrough ? "있음" : "없음"}</strong>
        <Formula ui={ui} latex={expanded ? "H(s) = " + expanded : symbolicTransferLatex(shown, { compact: true })} copyable={false} />
        <Formula ui={ui} latex={transferLatex(shown, { compact: true })} copySource={transferLatex(shown)} label="평가된 숫자식" />
        <details>
          <summary>원본 기호식과 LaTeX</summary>
          <Formula ui={ui} latex={symbolicTransferLatex(shown)} label="원본 기호식" />
        </details>
      </section>}
      <label style={stack}>이름<ui.Input compact value={name} disabled={disabled} data-name={id} data-circuit-draft={name !== id || undefined}
        onChange={event => { setName(event.target.value); setProblem(""); }} /></label>
      <DisplayOptions part={{ ...part, ...options }} valueLabel disabled={disabled} draft={appearance.length > 0}
        change={(key, show) => setOptions({ ...options, [key]: show })} />
    </form>
  </ui.Dialog>;
}
