import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import { DisplayOptions } from "./properties.jsx";
import { FrequencyResponse } from "./frequency-response.jsx";
import { problemText, sourceProblem } from "./formula.js";
import { Guidance } from "./guidance.jsx";
import {
  COEFFICIENT_KEYS, coefficientSlots, expandedExpressionLatex, slotCoefficients, symbolicTransferLatex,
  transferExpression, transferLatex, transferNames, transferParameterOps,
} from "./transfer-function.js";
import { formatSI, parseSI } from "./parts.js";
import { arrayText, expressionProblem, renameOps } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";

const stack = { display: "grid", gap: "var(--space-2)", minWidth: 0 };
const line = { display: "flex", alignItems: "center", gap: "var(--space-2)" };
const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const powers = ["상수", "s", "s²", "s³", "s⁴", "s⁵", "s⁶", "s⁷", "s⁸"];
const noMarks = [];

function Formula({ latex }) {
  const html = React.useMemo(() => katex.renderToString(latex, { displayMode: true }), [latex]);
  return <div data-transfer-formula="" style={{ textAlign: "center", overflow: "auto", minWidth: 0 }}>
    <div style={{ display: "inline-block", width: "max-content" }} dangerouslySetInnerHTML={{ __html: html }} />
  </div>;
}

function Preview({ ui, ratio, variables, stale, scope }) {
  const [copy, setCopy] = React.useState(null);
  const latex = transferLatex(ratio);
  const symbolic = symbolicTransferLatex(ratio);
  const expanded = ratio.syntax.expression && expandedExpressionLatex(ratio.syntax.expression, variables);
  async function copyLatex() {
    try {
      await navigator.clipboard.writeText(latex);
      setCopy({ latex, ok: true });
    } catch {
      setCopy({ latex, ok: false });
    }
  }
  return <section aria-label="수식 미리보기" data-frequency-preview={stale ? "stale" : "ready"}
    style={{ ...stack, gap: 0, background: "var(--id-color-surface-subtle)", padding: "var(--space-2)", opacity: stale ? .45 : 1 }}>
    <div style={{ ...line, ...muted, height: 28 }}>
      <strong>계산한 식 · 분모 {ratio.order}차 · 직접 전달 {ratio.directFeedthrough ? "있음" : "없음"}</strong>
      <span style={{ marginLeft: "auto" }} role="status">{copy?.latex === latex && (copy.ok ? "복사했습니다." :
        <input aria-label="LaTeX" style={{ width: 100 }} readOnly value={latex} onFocus={e => e.target.select()} />)}</span>
      <ui.Button type="button" size="sm" disabled={stale} onClick={copyLatex}>LaTeX 복사</ui.Button>
    </div>
    <div style={{ display: "grid", alignItems: "center", minWidth: 0, height: 84 }}>
      <Formula latex={transferLatex(ratio, { compact: true })} />
    </div>
    <FrequencyResponse ratio={ratio} marks={noMarks} width={520} note={scope && "정의의 기본값 기준"} />
    <details style={{ ...muted, minWidth: 0 }}>
      <summary>원본 기호식과 LaTeX</summary>
      <Formula latex={symbolic} />
      <ui.Input readOnly aria-label="원본 기호식 LaTeX" value={symbolic} onFocus={e => e.target.select()} />
      {expanded && "H(s) = " + expanded !== symbolic && <Formula latex={"H(s) = " + expanded} />}
    </details>
  </section>;
}

// Keep hidden powers in the draft. Only the visible suffix is sent to the core.
function coefficients(ratio) {
  return { order: ratio.denominator.length - 1, numerator: coefficientSlots(ratio.numerator, 8),
    denominator: coefficientSlots(ratio.denominator, 8) };
}

function CoefficientRows({ ui, draft, disabled, dirty, update }) {
  const [focused, setFocused] = React.useState(null);
  const labels = powers.slice(0, draft.order + 1).reverse();
  const rowStyle = { display: "grid", gridTemplateColumns: "32px repeat(" + labels.length + ", minmax(52px, 1fr))",
    gap: "var(--space-1)", alignItems: "center", textAlign: "center", ...muted };
  return <div style={{ overflowX: "auto", height: "100%" }}>
    <div style={rowStyle}><span />{labels.map(label => <span key={label}>{label}</span>)}</div>
    {COEFFICIENT_KEYS.map((key, row) => {
      const label = row ? "분모" : "분자";
      return <div key={key} role="group" aria-label={label} style={{ ...rowStyle, marginTop: "var(--space-1)" }}>
        <span>{label}</span>
        {labels.map((power, i) => {
          const index = 8 - draft.order + i;
          const field = label + " " + power;
          const text = draft[key][index];
          const value = parseSI(text);
          return <ui.Input key={power} compact aria-label={field} title={text} placeholder="0"
            value={focused !== field && Number.isFinite(value) ? formatSI(value) : text}
            onFocus={() => setFocused(field)} onBlur={() => setFocused(null)}
            data-circuit-draft={dirty || undefined} disabled={disabled}
            style={{ width: "100%", minWidth: 0, paddingInline: "var(--space-1)" }}
            onChange={event => update({ ...draft, [key]: draft[key].with(index, event.target.value) })} />;
        })}
      </div>;
    })}
  </div>;
}

function guidance(expression, moved) {
  if (!moved) return expression ? "변수 이름과 10k, 100u 같은 값을 쓸 수 있습니다. 곱셈은 *입니다."
    : "빈칸은 0입니다. 칸에 변수 이름이나 식도 쓸 수 있습니다.";
  const { names } = moved;
  const message = "같은 값을 " + (expression ? "s-수식으로" : "계수로") + " 옮겼습니다.";
  if (!names.length) return message;
  const list = names.slice(0, 2).join(", ") + (names.length > 2 ? " 외 " + (names.length - 2) + "개" : "");
  return message + " 적용하면 변수 " + list + "는 지금 값의 숫자로 바뀝니다.";
}

export function TransferFunctionDialog({ ui, id, part, display, variables, context, disabled, commit, onClose }) {
  const { parameters } = part;
  const [name, setName] = React.useState(id);
  const [options, setOptions] = React.useState({});
  const appearance = Object.entries(options).filter(([key, show]) => (part[key] !== false) !== show)
    .map(([key, show]) => ({ op: key === "showName" ? "setShowName" : "setShowValue", id, show }));
  const [draft, setDraft] = React.useState(() => parameters.expression !== undefined
    ? { expression: parameters.expression } : coefficients(parameters));
  const [moved, setMoved] = React.useState(null);
  const [problem, setProblem] = React.useState("");
  const savedState = arrayText(parameters.initialState ?? []);
  const [initialState, setInitialState] = React.useState(savedState);
  const formId = React.useId();
  const errorId = React.useId();
  const pending = React.useRef(false);

  const expression = draft.expression !== undefined;
  const { order } = draft;
  const next = expression ? draft : slotCoefficients({
    numerator: draft.numerator.slice(-order - 1), denominator: draft.denominator.slice(-order - 1),
  }, parameters);
  const ops = transferParameterOps(id, parameters, next);
  const dirty = ops.length > 0;
  if (initialState !== savedState) {
    ops.push({ op: "setParameter", id, key: "initialState", value: initialState.trim() || null });
  }
  const changes = [...ops, ...appearance, ...renameOps(id, name)];
  const [submit, setSubmit] = React.useState(false);
  const preview = useEditPreview(context, ops, { delay: submit ? 0 : 500,
    localError: expression && !draft.expression.trim() ? "수식이 비어 있습니다." : null });
  const current = ops.length ? preview?.response?.transferFunctions[id] : display;
  const last = React.useRef(display);
  React.useLayoutEffect(() => { if (current) last.current = current; }, [current]);
  const entry = React.useRef(null);
  const focusEntry = React.useCallback(node => {
    entry.current = node;
    node?.querySelector("textarea, input")?.focus();
  }, [expression]);
  React.useEffect(() => {
    if (submit && !preview?.pending) {
      setSubmit(false);
      if (current) entry.current?.closest("form")?.requestSubmit();
    }
  }, [submit, preview, current]);
  const failure = preview?.error;
  const error = problem || (failure && (expression && failure.expression && failure.path?.endsWith("/parameters/expression")
    ? problemText(sourceProblem(failure, draft.expression), draft.expression) : expressionProblem(failure)));
  const blocked = preview?.pending ? "계산이 끝나면 바꿀 수 있습니다." : !current ? "입력을 고친 뒤 바꿀 수 있습니다." : "";

  function update(value) {
    setDraft(value);
    setMoved(null);
    setProblem("");
    setSubmit(false);
  }
  function switchMode() {
    if (blocked || disabled) return;
    update(moved?.from ?? (expression ? coefficients(current) : { expression: transferExpression(current) }));
    if (!moved) setMoved({ from: draft, names: transferNames(current) });
  }
  function close() {
    if (!pending.current) onClose();
  }
  async function apply(event) {
    event.preventDefault();
    if (preview?.pending) { setSubmit(true); return; }
    if (disabled || pending.current || !changes.length || error || !current) return;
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
    description={id + " · 연속 전달함수"} size="wide" actions={<>
      <ui.Button type="button" size="sm" disabled={disabled} onClick={close}>취소</ui.Button>
      <ui.Button type="submit" form={formId} size="sm" variant="default"
        disabled={disabled || !changes.length || !!error || !current}>적용</ui.Button>
    </>}>
    <style>{katexCss}</style>
    <form id={formId} style={stack} onSubmit={apply}>
      <div style={{ ...line, height: 32 }}>
        <span style={muted}>입력 방식</span>
        <div role="group" aria-label="입력 방식" title={blocked} style={line}>
          {["s-수식", "계수"].map((label, i) => {
            const selected = expression === (i === 0);
            return <ui.Button key={label} type="button" size="sm" aria-pressed={selected} variant={selected ? "default" : "outline"}
              disabled={disabled || !!blocked} onClick={selected ? undefined : switchMode}>{label}</ui.Button>;
          })}
        </div>
        {!expression && <div style={{ ...line, marginLeft: "auto" }}>
          <span style={muted}>분모 차수</span>
          <ui.Button type="button" size="sm" aria-label="차수 낮추기" disabled={disabled || order <= 1}
            onClick={() => update({ ...draft, order: order - 1 })}>−</ui.Button>
          <b>{order}</b>
          <ui.Button type="button" size="sm" aria-label="차수 높이기" disabled={disabled || order >= 8}
            onClick={() => update({ ...draft, order: order + 1 })}>+</ui.Button>
        </div>}
      </div>
      <div ref={focusEntry} style={{ minWidth: 0, height: 108 }}>
        {expression ? <ui.Textarea aria-label="s-수식" value={draft.expression} disabled={disabled} spellCheck={false}
          style={{ width: "100%", height: "100%", resize: "none" }} aria-invalid={!!error} aria-describedby={errorId}
          data-circuit-draft={dirty || undefined} placeholder="w_c/(s+w_c)" onChange={event => update({ expression: event.target.value })}
          onKeyDown={event => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing && event.keyCode !== 229) apply(event);
          }} /> : <CoefficientRows ui={ui} draft={draft} disabled={disabled} dirty={dirty} update={update} />}
      </div>
      <Guidance error={error} id={errorId} hint={guidance(expression, moved)} />
      <Preview ui={ui} ratio={current ?? last.current} variables={variables} stale={!current} scope={context.in} />
      <details>
        <summary>초기 상태</summary>
        <label style={stack}>
          <span style={muted}>초기 상태 벡터 (공백 또는 쉼표로 구분)</span>
          <ui.Input value={initialState} disabled={disabled} data-circuit-draft={initialState !== savedState || undefined}
            onChange={event => { setInitialState(event.target.value); setProblem(""); setSubmit(false); }} />
        </label>
      </details>
      <div style={line}>
        <label style={{ ...line, flex: 1, minWidth: 0, whiteSpace: "nowrap" }}>이름<ui.Input compact value={name} disabled={disabled} data-name={id}
          data-circuit-draft={name !== id || undefined} onChange={event => { setName(event.target.value); setProblem(""); }} /></label>
        <DisplayOptions part={{ ...part, ...options }} valueLabel disabled={disabled} draft={appearance.length > 0}
          change={(key, show) => setOptions({ ...options, [key]: show })} />
      </div>
    </form>
  </ui.Dialog>;
}
