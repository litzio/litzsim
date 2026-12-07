import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import {
  COEFFICIENT_KEYS, COEFFICIENT_POWERS, PRESETS, coefficientSlots,
  presetCoefficients, slotCoefficients, symbolicTransferLatex, transferLatex, transferParameterOps,
} from "./transfer-function.js";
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

function Formula({ ui, latex, label }) {
  const html = React.useMemo(() => katex.renderToString(latex, { displayMode: true }), [latex]);
  const area = React.useRef(null);
  const equation = React.useRef(null);
  const [copy, setCopy] = React.useState("");
  React.useEffect(() => { setCopy(""); }, [latex]);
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
      await navigator.clipboard.writeText(latex);
      setCopy("복사했습니다.");
    } catch {
      setCopy("복사하지 못했습니다. 아래 LaTeX를 선택해 복사하세요.");
    }
  }
  return <>
    <span style={muted}>{label}</span>
    <div ref={area} data-transfer-formula="" style={{ textAlign: "center", overflow: "hidden", minWidth: 0 }}>
      <div ref={equation} style={{ display: "inline-block", width: "max-content" }}
        dangerouslySetInnerHTML={{ __html: html }} />
    </div>
    <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "var(--space-2)" }}>
      <ui.Button type="button" size="sm" aria-label={`${label} LaTeX 복사`} onClick={copyLatex}>LaTeX 복사</ui.Button>
      {copy && <span role="status" style={muted}>{copy}</span>}
    </div>
    {copy.startsWith("복사하지") && <input aria-label="LaTeX" readOnly value={latex}
      onFocus={event => event.target.select()} style={{ width: "100%", minWidth: 0 }} />}
  </>;
}

function CoefficientRows({ ui, rows, disabled, draftActive, onChange }) {
  return COEFFICIENT_KEYS.map((key, row) => {
    const label = row === 0 ? "분자" : "분모";
    return <div key={key} role="group" aria-label={label} style={{
      ...stack, paddingBottom: row === 0 ? "var(--space-2)" : undefined,
      borderBottom: row === 0 ? "1px solid var(--id-color-text-muted)" : undefined,
    }}>
      <span style={muted}>{label}</span>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(0, 1fr))", gap: "var(--space-1)" }}>
        {["s³", "s²", "s", "상수"].map((power, column) => <label key={power} style={{ ...stack, textAlign: "center" }}>
          <span style={muted}>{power}</span>
          <ui.Input aria-label={`${label} ${power}`} value={rows[key][column]} title={rows[key][column]}
            data-circuit-draft={draftActive || undefined}
            disabled={disabled} placeholder="0" style={{ width: "100%", minWidth: 0, paddingInline: "var(--space-1)" }}
            onChange={event => onChange(key, COEFFICIENT_POWERS[column], event.target.value)} />
        </label>)}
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

export function TransferFunctionPanel({ ui, id, parameters, display, context, disabled, commit }) {
  const hasExpression = typeof parameters.expression === "string";
  const [mode, setMode] = React.useState(hasExpression ? "expression" : "coefficients");
  const [draft, setDraft] = React.useState(null);
  const [preset, setPreset] = React.useState("lpf1");
  const [presetDraft, setPresetDraft] = React.useState(null);
  const [notice, setNotice] = React.useState("");
  const [problem, setProblem] = React.useState("");
  const pending = React.useRef(false);
  const version = JSON.stringify(display.source);
  React.useLayoutEffect(() => {
    setDraft(null);
    setProblem("");
    // Follow source mode changes made by Undo/Redo without changing array input preferences.
    setMode(current => hasExpression ? "expression" : current === "expression" ? "coefficients" : current);
  }, [version]);

  const rows = mode === "coefficients" && draft || Object.fromEntries(COEFFICIENT_KEYS.map(key =>
    [key, coefficientSlots(parameters[key] ?? display[key])]));
  const presetValues = presetDraft ?? {
    fields: PRESETS[preset].fields.map(([, value]) => value), typeII: false,
  };
  const expression = (mode === "expression" ? draft : null) ?? parameters.expression ?? "";
  const arrays = mode === "arrays" && draft || Object.fromEntries(COEFFICIENT_KEYS.map(key => {
    const values = parameters[key] ?? display[key];
    return [key, values.some(value => typeof value === "string") ? JSON.stringify(values) : arrayText(values)];
  }));
  function update(values) {
    setDraft(values);
    setProblem("");
    setNotice("");
  }

  let ops = null;
  let inputProblem = "";
  try {
    let next;
    if (mode === "coefficients" && draft) next = slotCoefficients(rows, parameters);
    if (mode === "preset") next = presetCoefficients(preset, presetValues.fields, presetValues.typeII);
    if (mode === "expression" && draft !== null) next = { expression };
    if (mode === "arrays" && draft) next = Object.fromEntries(COEFFICIENT_KEYS.map(key => [key, arrayInput(arrays[key])]));
    if (next) ops = transferParameterOps(id, parameters, next);
  } catch (error) {
    inputProblem = error.message;
  }
  const preview = useEditPreview(context, ops);
  const candidate = preview?.response?.transferFunctions[id];
  const shown = candidate ?? display;
  const error = problem || inputProblem || (preview?.error && expressionProblem(preview.error));

  async function apply(event) {
    event.preventDefault();
    if (disabled || pending.current || !ops?.length) return;
    pending.current = true;
    setNotice("");
    try {
      const result = await commit(ops);
      setProblem(result?.problem ? expressionProblem(result.problem) : "");
      setNotice(result?.notices?.join(" ") ?? "");
    } finally {
      pending.current = false;
    }
  }

  return <section aria-label="전달함수 설정" style={stack}>
    {/* The screen runs from an ESM blob. The CSS bundles its WOFF2 URLs as data. */}
    <style>{katexCss}</style>
    {candidate && <span role="status" style={muted}>입력 미리보기</span>}
    <Formula ui={ui} latex={symbolicTransferLatex(shown)} label="원본 기호식" />
    <Formula ui={ui} latex={transferLatex(shown)} label="평가된 숫자식" />
    <ui.Select label="입력 방식" value={mode} disabled={disabled} options={modes} onValueChange={next => {
      setMode(next);
      update(null);
    }} />
    <form style={stack} onSubmit={apply}>
      {mode === "coefficients" && <>
        <CoefficientRows ui={ui} rows={rows} disabled={disabled} draftActive={draft !== null} onChange={(key, power, value) =>
          update({ ...rows, [key]: rows[key].map((text, index) => COEFFICIENT_POWERS[index] === power ? value : text) })} />
        <span style={muted}>빈 칸은 0으로 처리합니다. 10k, 100u처럼 입력할 수 있습니다.</span>
      </>}
      {mode === "preset" && <>
        <ui.Select label="프리셋" value={preset} disabled={disabled}
          options={Object.entries(PRESETS).map(([value, { label }]) => ({ value, label }))}
          onValueChange={next => { setPreset(next); setPresetDraft(null); update(null); }} />
        <div style={{ ...stack, gridTemplateColumns: "repeat(2, minmax(0, 1fr))" }}>
          {PRESETS[preset].fields.map(([label], index) => <label key={label} style={stack}>
            <span style={muted}>{label}</span>
            <ui.Input value={presetValues.fields[index]} disabled={disabled}
              data-circuit-draft={presetDraft !== null || undefined}
              style={{ width: "100%", minWidth: 0 }}
              onChange={event => {
                setPresetDraft({ ...presetValues, fields: presetValues.fields.map((text, i) => i === index ? event.target.value : text) });
                update(null);
              }} />
          </label>)}
        </div>
        {preset === "leadLag" && <label style={muted}>
          <input type="checkbox" checked={presetValues.typeII} disabled={disabled}
            data-circuit-draft={presetDraft !== null || undefined}
            onChange={event => { setPresetDraft({ ...presetValues, typeII: event.target.checked }); update(null); }} /> 원점 극 추가 (Type II)
        </label>}
      </>}
      {mode === "expression" && <label style={stack}>
        <span style={muted}>s-수식 (곱셈은 *)</span>
        <ui.Input value={expression} disabled={disabled} aria-invalid={!!error}
          data-circuit-draft={draft !== null || undefined}
          placeholder="w_c/(s+w_c)" onChange={event => update(event.target.value)} />
      </label>}
      {mode === "arrays" && <>
        {COEFFICIENT_KEYS.map((key, index) => <label key={key} style={stack}>
          <span style={muted}>{index === 0 ? "분자 계수" : "분모 계수"}</span>
          <ui.Input value={arrays[key]} disabled={disabled} aria-invalid={!!error} data-parameter={key}
            data-circuit-draft={draft !== null || undefined}
            onChange={event => update({ ...arrays, [key]: event.target.value })} />
        </label>)}
        <span style={muted}>숫자는 공백이나 쉼표로 구분하세요. 수식이 있으면 [1, "w_c"]처럼 입력하세요.</span>
      </>}
      <div><ui.Button type="submit" size="sm" disabled={disabled || !ops?.length}>전달함수 적용</ui.Button></div>
    </form>
    {error && <span role="alert" style={danger}>{error}</span>}
    {notice && <span role="status" style={muted}>{notice}</span>}
  </section>;
}
