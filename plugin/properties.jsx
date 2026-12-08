import React from "react";
import {
  CHOICES, DUTY_UPDATE_LABELS, PARAMETERS, RECORDING_LABELS, ROTATE_SHORTCUT, formatSI, orderedParameters, parseSI, partLabel, scalarInput,
  sinePeakFromInput, sineRmsFromPeak,
} from "./parts.js";
import {
  PANEL_SHORTCUTS, arrayText, clockOptions, clockParameterOps, clockProperty, clockReferenceLabel, clockReferences, clockTiming,
  RECORDING_QUANTITIES, expressionProblem, inheritedClockText, initialClock, samplingPositions, sourcePreviewRequest,
} from "./rules.js";
import { SourcePreview, useEditPreview } from "./source-preview.jsx";
import { TransferFunctionPanel } from "./transfer-function-panel.jsx";
import { COEFFICIENT_KEYS } from "./transfer-function.js";

export const propertyStyles = {
  group: { display: "flex", flexDirection: "column", gap: "var(--space-1)" },
  groupTitle: { margin: 0, fontSize: "var(--font-size-xs)", fontWeight: "var(--font-weight-semibold)" },
  iconButton: { width: "var(--size-control-compact)", height: "var(--size-control-compact)", flex: "none", display: "grid", placeItems: "center", padding: 0, border: "none", borderRadius: "var(--id-radius-sm)", background: "transparent", color: "var(--id-color-text-muted)", cursor: "pointer" },
};

const styles = {
  ...propertyStyles,
  panelHead: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)", minWidth: 0 },
  field: { display: "flex", flexDirection: "column", gap: "var(--space-1)", fontSize: "var(--font-size-sm)" },
  fact: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)", fontSize: "var(--font-size-sm)" },
};

const ICONS = {
  library: "M4 5h16v14H4zM9 5v14",
  sources: "M12 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14M12 8v4M10 10h4M10 15h4",
  passive: "M2 12h4l2-4 3 8 3-8 3 8 2-4h3",
  switches: "M3 12h6M15 12h6M9 7v10l6-5zM15 7v10",
  control: "M3 16h4V8h5v8h5V8h4",
  connections: "M6 21V4h10l3 4-3 4H6",
  meters: "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16M9 15l3-7 3 7M10 13h4",
  properties: "M4 5h16v14H4zM15 5v14",
  folded: "M9 6l6 6-6 6",
  unfolded: "M6 9l6 6 6-6",
  foldAll: "M7 4l5 5 5-5M7 20l5-5 5 5",
  unfoldAll: "M7 9l5-5 5 5M7 15l5 5 5-5",
  hide: "M6 6l6 6-6 6M13 6l6 6-6 6",
};

export const Icon = ({ name, size = 18 }) => <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={ICONS[name]} /></svg>;

function NumberField({ ui, owner, name, text, unit, value, placeholder, disabled, onCommit, format = formatSI,
  toParameter = Number, context, resolved, formulaRms = false,
  invalidMessage = "숫자 또는 4.7k, 10u 같은 값을 입력하세요." }) {
  const shown = typeof value === "string" ? value : value === undefined ? "" : format(value);
  const [draft, setDraft] = React.useState(shown);
  const [problem, setProblem] = React.useState(null);
  const sending = React.useRef(false);
  React.useLayoutEffect(() => { setDraft(shown); setProblem(null); }, [owner, value]);
  const next = context ? scalarInput(draft) : parseSI(draft);
  const parameter = typeof next === "string" ? next : toParameter(next);
  const ops = [{ op: "setParameter", id: owner, key: name, value: parameter }];
  const preview = useEditPreview(context, draft !== shown && draft.trim() && parameter !== undefined ? ops : null);
  const error = problem ?? (preview?.error && expressionProblem(preview.error));
  const evaluated = preview?.response?.resolvedParameters[owner]?.[name]
    ?? (draft === shown ? resolved : undefined);
  async function commit() {
    if (disabled || sending.current) return;
    if (draft === shown) return;
    if (!draft.trim() || (typeof parameter !== "string" && !Number.isFinite(parameter))) return setProblem(invalidMessage);
    setProblem(null);
    if (next === value) {
      setDraft(shown);
      return;
    }
    sending.current = true;
    try {
      const result = await onCommit(name, parameter);
      if (result?.problem) setProblem(expressionProblem(result.problem));
    } finally {
      sending.current = false;
    }
  }
  return <label style={styles.field}>
    <span>{text}{unit && ` (${unit})`}</span>
    <ui.Input value={draft} disabled={disabled} aria-invalid={!!error} data-parameter={name}
      data-circuit-draft={draft !== shown || undefined}
      placeholder={placeholder} onChange={event => { setDraft(event.target.value); setProblem(null); }} onBlur={commit}
      onKeyDown={event => {
        if (event.key === "Enter") { event.preventDefault(); commit(); }
        if (event.key === "Escape") { setDraft(shown); setProblem(null); }
      }} />
    {typeof next === "string" && Number.isFinite(evaluated) && <span style={formulaMuted}>
      계산 결과 {formatSI(evaluated)}{unit && ` ${unit}`}
      {formulaRms && ` · RMS ${formatSI(sineRmsFromPeak(evaluated))} V`}</span>}
    {error && <FormulaProblem message={error} />}
  </label>;
}

const formulaMuted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)", overflowWrap: "anywhere" };

function FormulaProblem({ message }) {
  return <span role="alert" style={{ ...formulaMuted, color: "var(--id-color-danger)" }}>{message}</span>;
}

/** Enter or blur commits the text. Esc restores the accepted value. */
function NameField({ ui, id, disabled, onRename, labelText }) {
  const value = labelText ?? id;
  const [draft, setDraft] = React.useState(value);
  const [problem, setProblem] = React.useState(null);
  const owner = React.useRef(id);
  const sending = React.useRef(null);
  React.useEffect(() => { owner.current = id; setDraft(value); setProblem(null); }, [id, value]);
  async function commit() {
    // Disabling the field while the edit runs blurs it; do not send the same name twice.
    if (draft === value || sending.current === draft) return;
    sending.current = draft;
    const reason = await onRename(id, draft);
    sending.current = null;
    if (owner.current === id) setProblem(reason);
  }
  return <label style={styles.field}>
    <span>{labelText === undefined ? "이름" : "라벨"}</span>
    <ui.Input value={draft} disabled={disabled} aria-invalid={problem ? true : undefined}
      data-circuit-draft={draft !== value || undefined}
      data-name={labelText === undefined ? id : undefined} data-parameter={labelText === undefined ? undefined : "text"}
      spellCheck={false} autoComplete="off" onChange={event => setDraft(event.target.value)} onBlur={commit}
      onKeyDown={event => {
        if (event.key === "Enter") { event.preventDefault(); commit(); }
        if (event.key === "Escape") { setDraft(value); setProblem(null); }
      }} />
    {problem && <span role="alert" style={{ color: "var(--id-color-danger)", fontSize: "var(--font-size-xs)" }}>{problem}</span>}
  </label>;
}

const SIMULATION = [
  ["timeStep_s", "해석 간격", "s"],
  ["stopTime_s", "종료 시각", "s"],
  ["outputStep_s", "저장 간격", "s", "모든 스텝"],
];

function ClockProperties({ ui, property, id, disabled, edit }) {
  const { key, clock, inherited } = property;
  const mode = clock?.mode ?? "default";
  const timing = clockTiming(mode);
  const positions = samplingPositions(property);
  const commit = value => edit(clockParameterOps(id, key, value));
  const clockField = (name, text, unit) => <NumberField key={name} ui={ui} owner={id} name={name}
    text={text} unit={unit} value={clock[name]} disabled={disabled} format={unit ? formatSI : String}
    onCommit={(_, value) => commit({ ...clock, [name]: value })} />;
  return <>
    <ui.Select label={key === "soc" ? "샘플링 시점" : "갱신 시점"} value={timing} options={clockOptions(property)}
      disabled={disabled} onValueChange={next => {
        if (next !== timing) commit(initialClock(next, clock, clockReferences(property, next)));
      }} />
    {!clock && inherited && <span style={{ ...styles.field, color: inherited.state === "conflict"
      ? "var(--id-color-warning)" : "var(--id-color-text-muted)" }}>
      {inheritedClockText(inherited)}
    </span>}
    {mode === "fixed" && <>
      {clockField("frequency_Hz", "주파수", "Hz")}
      {clockField("phase_deg", "위상 (°)")}
    </>}
    {clock?.pwm && <ui.Select label={clockReferenceLabel(mode)} value={clock.pwm} disabled={disabled}
      options={clockReferences(property, mode).map(id => ({ value: id, label: id }))}
      onValueChange={pwm => commit({ ...clock, pwm })} />}
    {timing === "pwm" && positions.length > 1 && <ui.Select label="샘플링 위치" value={mode} options={positions}
      disabled={disabled} onValueChange={next => {
        if (next !== mode) commit(initialClock(next, clock, clockReferences(property, next)));
      }} />}
    {mode === "pwm" && clockField("position", "주기 내 위치 (0–1)")}
  </>;
}

function SumProperties({ ui, id, parameters, disabled, commit }) {
  const { inputs, iconShape } = parameters;
  const [draft, setDraft] = React.useState(inputs);
  const [inputError, setInputError] = React.useState(null);
  const [shapeError, setShapeError] = React.useState(null);
  const pending = React.useRef(false);
  React.useEffect(() => { setDraft(inputs); setInputError(null); }, [inputs]);
  React.useEffect(() => { setShapeError(null); }, [iconShape]);
  async function commitInputs() {
    if (disabled || pending.current || draft === inputs) return;
    pending.current = true;
    try {
      setInputError(await commit(id, "inputs", draft));
    } finally {
      pending.current = false;
    }
  }
  const errorStyle = { color: "var(--id-color-danger)", fontSize: "var(--font-size-xs)" };
  return <>
    <label style={styles.field}>
      <span>입력 부호</span>
      <ui.Input data-parameter="inputs" value={draft} disabled={disabled} aria-invalid={!!inputError}
        data-circuit-draft={draft !== inputs || undefined}
        onChange={event => { setDraft(event.target.value); setInputError(null); }}
        onBlur={commitInputs} onKeyDown={event => {
          if (event.key === "Enter") { event.preventDefault(); commitInputs(); }
          if (event.key === "Escape") { setDraft(inputs); setInputError(null); }
        }} />
      {inputError && <span role="alert" style={errorStyle}>{inputError}</span>}
    </label>
    <ui.Select label="모양" value={iconShape} disabled={disabled} options={[
      { value: "round", label: "원형" },
      { value: "rectangular", label: "사각형" },
    ]} onValueChange={async value => setShapeError(await commit(id, "iconShape", value))} />
    {shapeError && <span role="alert" style={errorStyle}>{shapeError}</span>}
  </>;
}

/** Coefficients are typed as text separated by spaces or commas. The core parses
 * them; a refusal or a change to another parameter is shown under the field. */
function ArrayField({ ui, id, name, value, disabled, commit }) {
  const shown = arrayText(value);
  const [draft, setDraft] = React.useState(shown);
  const [problem, setProblem] = React.useState(null);
  const [notice, setNotice] = React.useState(null);
  const pending = React.useRef(false);
  React.useEffect(() => { setDraft(shown); setProblem(null); }, [shown]);
  async function commitDraft() {
    if (disabled || pending.current || draft === shown) return;
    pending.current = true;
    try {
      const result = await commit(id, name, draft);
      setProblem(result?.problem ? expressionProblem(result.problem) : null);
      setNotice(result?.notices?.join(" ") || null);
    } finally {
      pending.current = false;
    }
  }
  const [text] = PARAMETERS[name] ?? [name];
  return <label style={styles.field}>
    <span>{text}</span>
    <ui.Input data-parameter={name} value={draft} disabled={disabled} aria-invalid={!!problem}
      data-circuit-draft={draft !== shown || undefined}
      onChange={event => { setDraft(event.target.value); setProblem(null); }}
      onBlur={commitDraft} onKeyDown={event => {
        if (event.key === "Enter") { event.preventDefault(); commitDraft(); }
        if (event.key === "Escape") { setDraft(shown); setProblem(null); }
      }} />
    {problem && <span role="alert" style={{ color: "var(--id-color-danger)", fontSize: "var(--font-size-xs)" }}>{problem}</span>}
    {notice && <span role="status" style={{ color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" }}>{notice}</span>}
  </label>;
}

function VariableUses({ ui, paths, selectPart }) {
  if (!paths.length) return <span style={formulaMuted}>사용처 없음</span>;
  return <ul aria-label="직접 사용처" style={{ ...formulaMuted, margin: 0, paddingInlineStart: "1.25em" }}>
    {paths.map(path => {
      const [, section, target] = path.split("/");
      const id = target?.replaceAll("~1", "/").replaceAll("~0", "~");
      return <li key={path}>{section === "parts" ? <ui.Button type="button" size="sm" variant="ghost"
        style={{ maxWidth: "100%", whiteSpace: "normal", textAlign: "start", overflowWrap: "anywhere", height: "auto" }}
        onClick={() => selectPart(id)}>{path}</ui.Button> : path}</li>;
    })}
  </ul>;
}

function VariableForm({ ui, context, busy, variable, name, variables, commit, selectPart }) {
  const adding = !variable;
  const source = adding ? "" : String(variable.source);
  const [newName, setNewName] = React.useState("");
  const [draft, setDraft] = React.useState(source);
  const [failure, setFailure] = React.useState(null);
  React.useLayoutEffect(() => { setDraft(source); setFailure(null); }, [source, variable?.source]);
  const target = name ?? newName.trim();
  const duplicate = adding && Object.hasOwn(variables, target);
  const changed = adding || draft !== source;
  const ops = changed && target && draft.trim() && !duplicate
    ? [{ op: "setVariable", name: target, value: scalarInput(draft) }] : null;
  const preview = useEditPreview(context, ops);
  const problem = failure ?? preview?.error;
  const value = preview?.response?.variables[target]?.value ?? variable?.value;
  async function apply(operations) {
    const result = await commit(operations);
    setFailure(result?.problem ?? null);
    if (result && !result.problem && adding) {
      setNewName("");
      setDraft("");
    }
  }
  return <form style={styles.group} aria-label={name ?? "변수 추가"} onSubmit={event => {
    event.preventDefault();
    if (!busy && ops) apply(ops);
  }}>
    {adding ? <label style={styles.field}>
      <span>변수 이름</span>
      <ui.Input value={newName} disabled={busy} data-circuit-draft={!!newName || undefined}
        onChange={event => { setNewName(event.target.value); setFailure(null); }} />
    </label> : <strong style={{ overflowWrap: "anywhere" }}>{name}</strong>}
    <label style={styles.field}>
      <span>수식 또는 값</span>
      <ui.Input value={draft} disabled={busy} data-circuit-draft={draft !== source || undefined} aria-invalid={!!problem}
        onChange={event => { setDraft(event.target.value); setFailure(null); }} />
    </label>
    {Number.isFinite(value) && <span style={formulaMuted}>
      {preview?.response || !changed ? "계산 결과" : "현재 계산 결과"} {formatSI(value)}</span>}
    {duplicate && <FormulaProblem message="이미 정의된 변수 이름입니다." />}
    {problem && <FormulaProblem message={expressionProblem(problem)} />}
    {!adding && <VariableUses ui={ui} paths={problem?.uses ?? variable.uses} selectPart={selectPart} />}
    <div style={styles.fact}>
      <ui.Button type="submit" size="sm" disabled={busy || !ops}>{adding ? "변수 추가" : "변경 적용"}</ui.Button>
      {!adding && <ui.Button type="button" size="sm" variant="ghost" disabled={busy}
        onClick={() => apply([{ op: "removeVariable", name }])}>삭제</ui.Button>}
    </div>
  </form>;
}

function RecordedSignals({ ui, recordings, busy, jumpToPart, stopRecording, setHover }) {
  React.useLayoutEffect(() => () => setHover(null), [setHover]);
  const { configurable, meters } = recordings;
  const onHover = id => ({
    onMouseEnter: () => setHover(id),
    onMouseLeave: () => setHover(null),
  });
  const listStyle = { ...styles.group, margin: 0, padding: 0, listStyle: "none" };
  return <section aria-label="기록 중인 신호" style={styles.group}>
    <h4 style={{ margin: 0 }} {...onHover(true)}>기록 중인 신호</h4>
    {configurable.length > 0 && <ul aria-label="소자 기록" style={listStyle}>
      {configurable.map(({ id, quantities }) => <li key={id} style={styles.fact} {...onHover(id)}>
        <ui.Button size="sm" variant="ghost" style={{ alignSelf: "start", maxWidth: "100%", overflowWrap: "anywhere", whiteSpace: "normal" }}
          onClick={() => jumpToPart(id, { focusCanvas: true })}>{id} · {quantities.map(quantity => RECORDING_QUANTITIES[quantity].label).join("·")}</ui.Button>
        <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-1)" }}>
          {quantities.map(quantity => <ui.Button key={quantity} size="sm" variant="ghost" disabled={busy}
            aria-label={`${id} ${RECORDING_LABELS[quantity]} 해제`}
            onClick={() => stopRecording(id, quantity)}>{RECORDING_QUANTITIES[quantity].label} 해제</ui.Button>)}
        </div>
      </li>)}
    </ul>}
    {meters.length > 0 && <>
      <div style={{ ...styles.groupTitle, color: "var(--id-color-text-muted)" }}>항상 기록되는 계측기</div>
      <ul aria-label="항상 기록되는 계측기" style={listStyle}>
        {meters.map(({ id, type }) => <li key={id} {...onHover(id)}>
          <ui.Button size="sm" variant="ghost" style={{ maxWidth: "100%", overflowWrap: "anywhere", whiteSpace: "normal" }}
            onClick={() => jumpToPart(id, { focusCanvas: true })}>{id} · {partLabel(type)}</ui.Button>
        </li>)}
      </ul>
    </>}
    {!configurable.length && !meters.length && <span style={{ fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" }}>
      기록 중인 신호가 없습니다.
    </span>}
  </section>;
}

export function Properties({ ui, sheet, selectedId, busy, selectPart, jumpToPart, edit, rename, editLabelText, editSumParameter, editArrayParameter, editDraft, adapter, onHide, recordingProps }) {
  const [tab, setTab] = React.useState("properties");
  const context = { adapter, document: sheet.document, revision: sheet.revision };
  const variables = sheet.layout.variables;
  const hideLabel = `속성 패널 숨기기 (${PANEL_SHORTCUTS.properties})`;
  const head = title => <><div style={styles.panelHead}>
    <h3 style={{ margin: 0, minWidth: 0, overflowWrap: "anywhere" }}>{title}</h3>
    <button type="button" style={styles.iconButton} aria-label={hideLabel} title={hideLabel} data-properties-hide=""
      onClick={onHide}><Icon name="hide" size={16} /></button>
  </div>
    <div role="group" aria-label="속성 보기" style={styles.fact}>
      <ui.Button size="sm" aria-pressed={tab === "properties"} onClick={() => setTab("properties")}>속성</ui.Button>
      <ui.Button size="sm" aria-pressed={tab === "variables"} onClick={() => setTab("variables")}>변수 관리</ui.Button>
    </div>
  </>;
  if (tab === "variables") {
    const goToUse = id => { jumpToPart(id); setTab("properties"); };
    const props = { ui, context, busy, variables, commit: editDraft, selectPart: goToUse };
    return <>
      {head("회로 변수")}
      {Object.entries(variables).map(([name, variable]) => <VariableForm key={name} {...props} name={name} variable={variable} />)}
      <VariableForm key="new-variable" {...props} />
    </>;
  }
  const part = selectedId && sheet.document.parts[selectedId];
  const pins = Object.entries(sheet.layout.pins);
  if (!part) {
    const missing = pins.filter(([, pin]) => pin.netId === null).map(([id]) => id);
    const unpairedLabels = sheet.layout.labelWarnings ?? [];
    const { simulation } = sheet.document;
    return <>
      {head("회로")}
      <div style={styles.group}>
        <div style={styles.fact}><span>소자</span><span>{Object.keys(sheet.document.parts).length}</span></div>
        <div style={styles.fact}><span>네트</span><span>{Object.keys(sheet.document.nets).length}</span></div>
      </div>
      <RecordedSignals ui={ui} busy={busy} jumpToPart={jumpToPart} {...recordingProps} />
      <div style={styles.group}>
        <h4 style={{ margin: 0 }}>해석 설정</h4>
        {SIMULATION.map(([name, text, unit, placeholder]) => <NumberField key={name} ui={ui} owner="simulation"
          name={name} text={text} unit={unit} placeholder={placeholder} value={simulation[name]} disabled={busy}
          onCommit={(key, value) => edit([{ op: "setSimulation", key, value }])} />)}
        <ui.Select label="적분법" value={simulation.integrationMethod} disabled={busy}
          options={[
            { value: "trapezoidal", label: "사다리꼴" },
            { value: "backwardEuler", label: "후진 오일러" },
          ]}
          onValueChange={value => {
            if (value !== simulation.integrationMethod) edit([{ op: "setSimulation", key: "integrationMethod", value }]);
          }} />
      </div>
      {missing.length > 0 && <div style={styles.group}>
        <h4 style={{ margin: 0 }}>미접속 단자 {missing.length}</h4>
        <span style={{ fontSize: "var(--font-size-sm)", color: "var(--id-color-warning)", wordBreak: "break-word" }}>{missing.join(", ")}</span>
      </div>}
      {unpairedLabels.length > 0 && <div style={styles.group}>
        <h4 style={{ margin: 0 }}>짝 없는 라벨 {unpairedLabels.length}</h4>
        <ul style={{ margin: 0, paddingInlineStart: "1.25em", fontSize: "var(--font-size-sm)", overflowWrap: "anywhere" }}>
          {unpairedLabels.map(({ partId, text }) => <li key={partId}>
            <ui.Button size="sm" variant="ghost" title={partId} disabled={busy}
              style={{
                maxWidth: "100%", minHeight: "var(--size-control-compact)", height: "auto",
                whiteSpace: "normal", overflowWrap: "anywhere", textAlign: "start",
              }}
              onClick={() => selectPart(partId)}>{text}</ui.Button>
          </li>)}
        </ul>
      </div>}
      <p style={{ margin: 0, fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" }}>
        소자를 누르면 이름·값·단자 연결을 볼 수 있습니다.</p>
    </>;
  }
  const own = pins.filter(([, pin]) => pin.partId === selectedId);
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === selectedId);
  const recordable = symbol?.recordable ?? [];
  const dutyUpdate = DUTY_UPDATE_LABELS[symbol?.dutyUpdateTiming];
  const preview = sourcePreviewRequest(sheet.document, selectedId);
  const labelCount = sheet.layout.labelCounts?.[selectedId];
  const clock = clockProperty(part, symbol, sheet.layout.inheritedClocks?.[selectedId]);
  const arrays = symbol?.arrays ?? [];
  const transfer = part.type === "transferFunction";
  const arrayField = name => <ArrayField key={`${selectedId}:${name}`} ui={ui} id={selectedId} name={name}
    value={part.parameters[name]} disabled={busy} commit={editArrayParameter} />;
  const parameters = orderedParameters(part.type, part.parameters)
    .filter(([name]) => name !== clock?.key && !arrays.includes(name) && !(transfer && name === "expression"));
  const choices = Object.fromEntries(symbol?.choices ?? []);
  const setParameter = (key, value) => editDraft([{ op: "setParameter", id: selectedId, key, value }]);
  const resolved = sheet.layout.resolvedParameters[selectedId];
  const sineAmplitudeField = (isRms, peak) => <NumberField ui={ui} owner={selectedId}
    name={isRms ? "amplitude_RMS" : "amplitude_V"}
    text={isRms ? "실효값 (RMS)" : PARAMETERS.amplitude_V[0]} unit="V"
    value={isRms ? sineRmsFromPeak(peak) : peak} disabled={busy}
    context={isRms ? undefined : context} resolved={resolved.amplitude_V} formulaRms={!isRms}
    toParameter={value => sinePeakFromInput(value, isRms)}
    invalidMessage="0 이상의 유한한 전압을 입력하세요."
    onCommit={(_, next) => next === peak ? undefined : setParameter("amplitude_V", next)} />;
  return <>
    {head(partLabel(part.type))}
    {transfer && <TransferFunctionPanel key={selectedId} ui={ui} parameters={part.parameters} disabled={busy}
      id={selectedId} display={sheet.layout.transferFunctions[selectedId]} context={context} commit={editDraft} />}
    <div style={styles.group}>
      {part.type === "label" ? <>
        <NameField key={selectedId} ui={ui} id={selectedId} labelText={part.parameters.text}
          disabled={busy} onRename={editLabelText} />
        <span style={{ fontSize: "var(--font-size-sm)", color: labelCount === 1 ? "var(--id-color-warning)" : undefined }}>
          같은 라벨: {labelCount}개
        </span>
      </> : part.type === "ground" ? (
        <span>기준 접지 (0 V · 모든 접지 기호는 같은 기준 노드로 연결됩니다)</span>
      ) : <NameField ui={ui} id={selectedId} disabled={busy} onRename={rename} />}
      {part.type !== "label" && <label style={styles.fact}>
        <span>이름 표시</span>
        <input type="checkbox" checked={part.showName !== false} disabled={busy}
          onChange={event => edit([{ op: "setShowName", id: selectedId, show: event.target.checked }])} />
      </label>}
    </div>
    {part.type !== "label" && parameters.length + arrays.length > 0 && <div style={styles.group}>
      <h4 style={{ margin: 0 }}>값</h4>
      {arrays.filter(name => !transfer || !COEFFICIENT_KEYS.includes(name)).map(arrayField)}
      {part.type === "sum" ? <SumProperties key={selectedId} ui={ui} id={selectedId}
        parameters={part.parameters} disabled={busy} commit={editSumParameter} />
        : parameters.map(([name, value]) => part.type === "sine" && name === "amplitude_V"
          ? <React.Fragment key={name}>
            {sineAmplitudeField(false, value)}
            {typeof value === "number" && sineAmplitudeField(true, value)}
          </React.Fragment>
          : name === "waveform" && part.type === "carrier"
          ? <ui.Select key={name} label={PARAMETERS.waveform[0]} value={String(value)} disabled={busy}
            options={[{ value: "0", label: "삼각파" }, { value: "1", label: "상승 톱니파" }]}
            onValueChange={next => edit([{ op: "setParameter", id: selectedId, key: name, value: Number(next) }])} />
          : choices[name] ? <ui.Select key={name} label={CHOICES[name]?.[0] ?? name} value={value} disabled={busy}
            options={choices[name].map(option => ({ value: option, label: CHOICES[name]?.[1][option] ?? option }))}
            onValueChange={next => {
              if (next !== value) edit([{ op: "setParameter", id: selectedId, key: name, value: next }]);
            }} />
          : <NumberField key={name} ui={ui} owner={selectedId}
        name={name} text={(PARAMETERS[name] ?? [name])[0]} unit={(PARAMETERS[name] ?? [name, ""])[1]} value={value}
        disabled={busy} context={context} resolved={resolved[name]} onCommit={setParameter} />)}
    </div>}
    {clock && <div style={styles.group}>
      <ClockProperties key={selectedId} ui={ui} property={clock} id={selectedId}
        disabled={busy} edit={edit} />
    </div>}
    {preview && <SourcePreview key={JSON.stringify([sheet.revision, selectedId])} adapter={adapter} request={preview} />}
    {dutyUpdate && <div style={styles.fact}><span>듀티 갱신 시점</span><span>{dutyUpdate}</span></div>}
    {recordable.length > 0 && <div style={styles.group}>
      {recordable.map(quantity => <label key={quantity} style={styles.fact}>
        <span>{RECORDING_LABELS[quantity]}</span>
        <input type="checkbox" checked={part.record?.[quantity] ?? false} disabled={busy}
          onChange={event => edit([{ op: "setRecording", id: selectedId, quantity, enabled: event.target.checked }])} />
      </label>)}
    </div>}
    <div style={styles.group}>
      <h4 style={{ margin: 0 }}>배치</h4>
      <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-1)" }}>
        <ui.Button size="sm" disabled={busy} onClick={() => edit([{ op: "rotate", id: selectedId }])}>회전 {ROTATE_SHORTCUT}</ui.Button>
        <ui.Button size="sm" disabled={busy} onClick={() => edit([{ op: "mirror", id: selectedId, axis: "horizontal" }])}>좌우 반전 F</ui.Button>
        <ui.Button size="sm" disabled={busy} onClick={() => edit([{ op: "mirror", id: selectedId, axis: "vertical" }])}>상하 반전 Shift+F</ui.Button>
        <ui.Button size="sm" variant="destructive" disabled={busy} onClick={() => edit([{ op: "delete", id: selectedId }])}>삭제</ui.Button>
      </div>
    </div>
    <div style={styles.group}>
      <h4 style={{ margin: 0 }}>단자 연결</h4>
      {own.map(([id, pin]) => <div key={id} style={styles.fact} data-terminal={id}>
        <code>{id.slice(selectedId.length + 1)}</code>
        <span style={{ color: pin.netId ? "var(--id-color-text)" : "var(--id-color-warning)" }}>{pin.netId ?? "미접속"}</span>
        <ui.Button size="sm" disabled={busy || pin.netId === null}
          onClick={() => edit([{ op: "disconnect", pin: id }])}>연결 끊기</ui.Button>
      </div>)}
    </div>
  </>;
}
