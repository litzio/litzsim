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
const dialogStyle = {
  position: "fixed", inset: 0, margin: "auto",
  width: "min(var(--layout-settings-content-width), calc(100vw - 2 * var(--space-4)))",
  maxHeight: "calc(100dvh - 2 * var(--space-4))", overflow: "auto", padding: "var(--space-4)",
  border: "var(--border-width) solid var(--id-color-border)", borderRadius: "var(--id-radius-md)",
  boxShadow: "var(--shadow-overlay)", background: "var(--id-color-surface)", color: "var(--id-color-text)",
};
const modes = [
  { value: "coefficients", label: "차수별 계수" },
  { value: "preset", label: "전력전자 프리셋" },
  { value: "expression", label: "s-수식" },
  { value: "arrays", label: "계수 배열" },
];

function Formula({ ui, latex, label, copyable = true }) {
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
    {label && <span style={muted}>{label}</span>}
    <div ref={area} data-transfer-formula="" style={{ textAlign: "center", overflow: "hidden", minWidth: 0 }}>
      <div ref={equation} style={{ display: "inline-block", width: "max-content" }}
        dangerouslySetInnerHTML={{ __html: html }} />
    </div>
    {copyable && <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "var(--space-2)" }}>
      <ui.Button type="button" size="sm" aria-label={`${label} LaTeX 복사`} onClick={copyLatex}>LaTeX 복사</ui.Button>
      {copy && <span role="status" style={muted}>{copy}</span>}
    </div>}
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

export function TransferFunctionPanel({ ui, id, parameters, display, context, disabled, commit, editing, onEdit, onClose }) {
  const [notice, setNotice] = React.useState("");
  return <section aria-label="전달함수" style={stack}>
    {/* The screen runs from an ESM blob. The CSS bundles its WOFF2 URLs as data. */}
    <style>{katexCss}</style>
    <Formula ui={ui} latex={symbolicTransferLatex(display)} copyable={false} />
    <div><ui.Button size="sm" onClick={onEdit} disabled={disabled}>편집…</ui.Button></div>
    {notice && <span role="status" style={muted}>{notice}</span>}
    {editing && <TransferFunctionDialog ui={ui} id={id} parameters={parameters} display={display}
      context={context} disabled={disabled} commit={commit} onClose={onClose}
      onApplied={notices => setNotice(notices?.join(" ") ?? "")} />}
  </section>;
}

function TransferFunctionDialog({ ui, id, parameters, display, context, disabled, commit, onClose, onApplied }) {
  const hasExpression = typeof parameters.expression === "string";
  const [mode, setMode] = React.useState(hasExpression ? "expression" : "coefficients");
  const [draft, setDraft] = React.useState(null);
  const [preset, setPreset] = React.useState("lpf1");
  const [presetDraft, setPresetDraft] = React.useState(null);
  const [problem, setProblem] = React.useState("");
  const savedState = arrayText(parameters.initialState ?? []);
  const [initialState, setInitialState] = React.useState(savedState);
  const dialog = React.useRef(null);
  const heading = React.useId();
  const errorId = React.useId();
  const pending = React.useRef(false);
  React.useLayoutEffect(() => { dialog.current.showModal(); }, []);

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
  }

  let ops = null;
  let inputProblem = "";
  try {
    let next;
    if (mode === "coefficients" && draft) next = slotCoefficients(rows, parameters);
    if (mode === "preset") next = presetCoefficients(preset, presetValues.fields, presetValues.typeII);
    if (mode === "expression" && draft !== null) next = { expression };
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
  const shown = candidate ?? display;
  const error = problem || inputProblem || (preview?.error && expressionProblem(preview.error));

  function close() {
    dialog.current?.close();
    onClose();
  }

  async function apply(event) {
    event.preventDefault();
    if (disabled || pending.current || !ops?.length || error || preview?.pending) return;
    pending.current = true;
    try {
      const result = await commit(ops);
      if (result?.problem) setProblem(expressionProblem(result.problem));
      else if (result) {
        onApplied(result.notices);
        close();
      }
    } finally {
      pending.current = false;
    }
  }

  return <dialog ref={dialog} className="litzsim-transfer-dialog" aria-labelledby={heading} style={dialogStyle}
    onKeyDown={event => event.stopPropagation()} onKeyUp={event => event.stopPropagation()}
    onCancel={event => { event.preventDefault(); if (!pending.current) close(); }}>
    <style>{".litzsim-transfer-dialog::backdrop { background: var(--id-color-backdrop); }"}</style>
    <form style={{ ...stack, gap: "var(--space-3)" }} onSubmit={apply}>
      <header>
        <h2 id={heading} style={{ margin: 0 }}>전달함수 편집</h2>
        <span style={muted}>{id} · 연속 전달함수</span>
      </header>
      <ui.Select label="입력 방식" value={mode} disabled={disabled} options={modes} onValueChange={next => {
        setMode(next);
        update(null);
      }} />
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
        <ui.Input value={expression} disabled={disabled} aria-invalid={!!error} aria-describedby={error ? errorId : undefined}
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
      <details>
        <summary>초기 상태</summary>
        <label style={stack}>
          <span style={muted}>초기 상태 벡터 (공백 또는 쉼표로 구분)</span>
          <ui.Input value={initialState} disabled={disabled} data-circuit-draft={initialState !== savedState || undefined}
            onChange={event => { setInitialState(event.target.value); setProblem(""); }} />
        </label>
      </details>
      {error && (mode === "expression" && ui.FieldError
        ? <ui.FieldError id={errorId} portalContainer={dialog.current}>{error}</ui.FieldError>
        : <span role="alert" id={errorId} style={danger}>{error}</span>)}
      <section aria-label="수식 미리보기" style={{ ...stack, background: "var(--id-color-surface-subtle)", padding: "var(--space-3)" }}>
        <strong>{candidate ? "수식 미리보기" : "현재 수식"}</strong>
        <Formula ui={ui} latex={symbolicTransferLatex(shown)} copyable={false} />
        <details>
          <summary>평가된 숫자식과 LaTeX</summary>
          <Formula ui={ui} latex={transferLatex(shown)} label="평가된 숫자식" />
          <Formula ui={ui} latex={symbolicTransferLatex(shown)} label="원본 기호식" />
        </details>
      </section>
      <footer style={{ display: "flex", justifyContent: "end", gap: "var(--space-2)" }}>
        <ui.Button type="button" size="sm" disabled={disabled} onClick={close}>취소</ui.Button>
        <ui.Button type="submit" size="sm" variant="default"
          disabled={disabled || !ops?.length || !!error || !!preview?.pending}>적용</ui.Button>
      </footer>
    </form>
  </dialog>;
}
