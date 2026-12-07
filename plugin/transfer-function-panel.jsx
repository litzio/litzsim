import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import {
  COEFFICIENT_KEYS, COEFFICIENT_POWERS, PRESETS, coefficientSlots,
  expressionCoefficients, presetCoefficients, slotCoefficients, transferLatex,
} from "./transfer-function.js";

const stack = { display: "grid", gap: "var(--space-2)", minWidth: 0 };
const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const danger = { ...muted, color: "var(--id-color-danger)", overflowWrap: "anywhere" };
const modes = [
  { value: "coefficients", label: "차수별 계수" },
  { value: "preset", label: "전력전자 프리셋" },
  { value: "expression", label: "s-수식" },
  { value: "arrays", label: "계수 배열" },
];

function Formula({ ui, parameters, preview }) {
  const latex = transferLatex(parameters);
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
    {/* The screen runs from an ESM blob. The CSS bundles its WOFF2 URLs as data. */}
    <style>{katexCss}</style>
    <div ref={area} data-transfer-formula="" style={{ textAlign: "center", overflow: "hidden", minWidth: 0 }}>
      <div ref={equation} style={{ display: "inline-block", width: "max-content" }}
        dangerouslySetInnerHTML={{ __html: html }} />
    </div>
    <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "var(--space-2)" }}>
      <ui.Button type="button" size="sm" onClick={copyLatex}>LaTeX 복사</ui.Button>
      {preview && <span style={muted}>입력 미리보기</span>}
      {copy && <span role="status" style={muted}>{copy}</span>}
    </div>
    {copy.startsWith("복사하지") && <input aria-label="LaTeX" readOnly value={latex}
      onFocus={event => event.target.select()} style={{ width: "100%", minWidth: 0 }} />}
  </>;
}

function CoefficientRows({ ui, rows, disabled, onChange }) {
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
            disabled={disabled} placeholder="0" style={{ width: "100%", minWidth: 0, paddingInline: "var(--space-1)" }}
            onChange={event => onChange(key, COEFFICIENT_POWERS[column], event.target.value)} />
        </label>)}
      </div>
    </div>;
  });
}

export function TransferFunctionPanel({ ui, parameters, disabled, commit, arrayFields }) {
  const [mode, setMode] = React.useState("coefficients");
  const [draft, setDraft] = React.useState(null);
  const [preset, setPreset] = React.useState("lpf1");
  const [notice, setNotice] = React.useState("");
  const [problem, setProblem] = React.useState("");
  const pending = React.useRef(false);
  const version = JSON.stringify(COEFFICIENT_KEYS.map(key => parameters[key]));
  const values = draft?.version === version ? draft.values : null;
  const rows = (mode === "coefficients" && values) || Object.fromEntries(
    COEFFICIENT_KEYS.map(key => [key, coefficientSlots(parameters[key])]));
  const presetValues = (mode === "preset" && values) || {
    fields: PRESETS[preset].fields.map(([, value]) => value), typeII: false,
  };
  const expression = (mode === "expression" && values) || "";
  function update(values) {
    setDraft({ version, values });
    setProblem("");
  }
  let preview = null;
  let draftProblem = "";
  try {
    if (mode === "coefficients" && values) preview = slotCoefficients(rows);
    if (mode === "preset") preview = presetCoefficients(preset, presetValues.fields, presetValues.typeII);
    if (mode === "expression" && expression.trim()) preview = expressionCoefficients(expression);
  } catch (error) {
    draftProblem = error.message;
  }

  const previewVersion = preview && JSON.stringify(COEFFICIENT_KEYS.map(key => preview[key]));
  async function apply(event) {
    event.preventDefault();
    if (disabled || pending.current) return;
    setNotice("");
    if (!preview) {
      setProblem(draftProblem || "적용할 s-수식을 입력하세요.");
      return;
    }
    pending.current = true;
    try {
      const result = await commit(preview);
      setProblem(result?.problem ?? "");
      setNotice(result?.notices.join(" ") ?? "");
      if (result && !result.problem) {
        setDraft(mode === "preset" ? { version: previewVersion, values: presetValues } : null);
      }
    } finally {
      pending.current = false;
    }
  }
  return <section aria-label="전달함수 설정" style={stack}>
    <Formula ui={ui} parameters={preview ?? parameters} preview={preview && version !== previewVersion} />
    <ui.Select label="입력 방식" value={mode} disabled={disabled} options={modes} onValueChange={next => {
      setMode(next);
      setDraft(null);
      setProblem("");
    }} />
    {mode === "arrays" ? arrayFields : <form style={stack} onSubmit={apply}>
      {mode === "coefficients" && <>
        <CoefficientRows ui={ui} rows={rows} disabled={disabled} onChange={(key, power, value) =>
          update({ ...rows, [key]: rows[key].map((text, index) => COEFFICIENT_POWERS[index] === power ? value : text) })} />
        <span style={muted}>빈 칸은 0으로 처리합니다. 10k, 100u처럼 입력할 수 있습니다.</span>
      </>}
      {mode === "preset" && <>
        <ui.Select label="프리셋" value={preset} disabled={disabled}
          options={Object.entries(PRESETS).map(([value, { label }]) => ({ value, label }))}
          onValueChange={next => { setPreset(next); setDraft(null); setProblem(""); }} />
        <div style={{ ...stack, gridTemplateColumns: "repeat(2, minmax(0, 1fr))" }}>
          {PRESETS[preset].fields.map(([label], index) => <label key={label} style={stack}>
            <span style={muted}>{label}</span>
            <ui.Input value={presetValues.fields[index]} disabled={disabled}
              style={{ width: "100%", minWidth: 0 }}
              onChange={event => update({ ...presetValues, fields: presetValues.fields.map((text, i) => i === index ? event.target.value : text) })} />
          </label>)}
        </div>
        {preset === "leadLag" && <label style={muted}>
          <input type="checkbox" checked={presetValues.typeII} disabled={disabled}
            onChange={event => update({ ...presetValues, typeII: event.target.checked })} /> 원점 극 추가 (Type II)
        </label>}
      </>}
      {mode === "expression" && <label style={stack}>
        <span style={muted}>s-수식 (곱셈은 *)</span>
        <ui.Input value={expression} disabled={disabled} maxLength={512}
          placeholder="10 / (1 + s/(2*pi*1000))" onChange={event => update(event.target.value)} />
      </label>}
      <div><ui.Button type="submit" size="sm" disabled={disabled || (mode === "coefficients" && !values)}>
        전달함수 적용
      </ui.Button></div>
    </form>}
    {problem && <span role="alert" style={danger}>{problem}</span>}
    {notice && <span role="status" style={muted}>{notice}</span>}
  </section>;
}
