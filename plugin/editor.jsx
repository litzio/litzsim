import React from "react";
import {
  CATEGORIES, CHOICES, DUTY_UPDATE_LABELS, PARTS, PARAMETERS, RECORDING_LABELS, ROTATE_SHORTCUT,
  formatSI, libraryCategories, orderedParameters, parseSI, partLabel, scalarInput, shortcutOf, sinePeakFromInput, sineRmsFromPeak,
} from "./parts.js";
import { Schematic, sheetView, contentBounds } from "./schematic.jsx";
import { PartTile } from "./part-tile.jsx";
import {
  DEFAULT_VIEW, EMPTY_SELECTION, PANEL_SHORTCUTS, ambiguousText, arrayText, checkConnection, circuitSignal, clipboardShortcut, clockOptions, clockParameterOps, clockProperty, clockReferenceLabel, clockReferences, clockTiming, connectOp, deleteSelection, diskChange, editorNotices, errorNotice,
  NAME_VIEW_SHORTCUT, RECORDING_QUANTITIES, RECORDING_VIEW_SHORTCUT, recordedParts,
  expressionProblem, failureText, fileName, fileOpenRequest, inheritedClockText, initialClock, integrationStepText, isDiskDirty, libraryGroups, nearestPair, ownsEditingKeys,
  panelShortcut, pasteClipboard, postSignal, readSignal, renameOps, renameProblem, renamedIds, resultPublisher, runBlockReason, runSignal, sameFile, samplingPositions, selectInBox, selectedSegmentIndex,
  selectionBox, sourcePreviewRequest, startNotice, sumParameterOps, toggleAllGroups, toggleGroup, undoRenamed, viewSession, wireHint, wireSelectionAt, wireSource, wireTarget,
} from "./rules.js";
import { SourcePreview, useEditPreview } from "./source-preview.jsx";
import { TransferFunctionPanel } from "./transfer-function-panel.jsx";
import { COEFFICIENT_KEYS } from "./transfer-function.js";

// The editor owns only screen state: selection, drag previews, hover, the
// folded library groups, the hidden panels and the undo snapshots it hands back to the core. Every
// circuit change is one core `apply`; every drawing is the core `layout`.
// Waveforms are a separate Litzio screen: this one tells it which run finished and
// which revision the circuit has now (see `resultPublisher` and the signals in rules.js).
const GRID = 32;
const POLL_MS = 250;
const DISK_POLL_MS = 2000;
const OPEN_HEARTBEAT_MS = 10_000;
const ZOOM = { min: 0.25, max: 4, fitMax: 1.25, step: 1.25, margin: 48 };
const ACTIVE = ["running", "stopping"];
const BY_KEY = Object.fromEntries(Object.values(PARTS).map(part => [part.key, part]));

const border = "var(--border-width) solid var(--id-color-border)";
const floatingRight = "calc(var(--space-3) + var(--litzsim-scrollbar-width, 0px))";
const styles = {
  body: { display: "flex", flexDirection: "column", flex: 1, minHeight: 0, gap: "var(--space-2)" },
  // Beside the waveform screen the editor can be narrower than its panels: the drawing keeps
  // a usable width and the frame scrolls sideways instead of squeezing it to nothing.
  frame: { display: "flex", flex: 1, minHeight: 0, border, borderRadius: "var(--id-radius-md)", overflowX: "auto", overflowY: "hidden", background: "var(--id-color-surface)" },
  rail: { width: "var(--layout-activity-bar-width-icons)", flex: "none", display: "flex", flexDirection: "column", alignItems: "center", gap: "var(--space-1)", padding: "var(--space-2) 0", borderRight: border, background: "var(--id-color-surface-subtle)" },
  library: { width: "var(--layout-sidebar-width-narrow)", flex: "none", overflow: "auto", borderRight: border, padding: "var(--space-3)", display: "flex", flexDirection: "column", gap: "var(--space-2)" },
  canvas: { flex: 1, minWidth: 0, overflow: "auto", background: "var(--id-color-canvas)", outline: "none" },
  panel: { width: "var(--layout-sidebar-width)", flex: "none", overflow: "auto", borderLeft: border, padding: "var(--space-3)", display: "flex", flexDirection: "column", gap: "var(--space-4)" },
  status: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-1) var(--space-4)", padding: "var(--space-1) var(--space-3)", border, borderRadius: "var(--id-radius-md)", fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)", minHeight: "var(--size-control)" },
  group: { display: "flex", flexDirection: "column", gap: "var(--space-1)" },
  groupTitle: { margin: 0, fontSize: "var(--font-size-xs)", fontWeight: "var(--font-weight-semibold)" },
  // A folder row: the whole width folds and unfolds its group.
  groupToggle: { display: "flex", alignItems: "center", gap: "var(--space-1)", width: "100%", minHeight: "var(--size-control-compact)", padding: "0 var(--space-1)", border: "none", borderRadius: "var(--id-radius-sm)", background: "transparent", color: "var(--id-color-text-muted)", font: "inherit", textAlign: "start", cursor: "pointer" },
  groupCount: { marginInlineStart: "auto", fontWeight: "var(--font-weight-regular, 400)", fontVariantNumeric: "tabular-nums" },
  libraryHead: { display: "flex", alignItems: "center", gap: "var(--space-1)" },
  panelHead: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)", minWidth: 0 },
  iconButton: { width: "var(--size-control-compact)", height: "var(--size-control-compact)", flex: "none", display: "grid", placeItems: "center", padding: 0, border: "none", borderRadius: "var(--id-radius-sm)", background: "transparent", color: "var(--id-color-text-muted)", cursor: "pointer" },
  reveal: { position: "absolute", top: "var(--space-3)", right: floatingRight, zIndex: 2, display: "flex", alignItems: "center", gap: "var(--space-1)", height: "var(--size-control)", padding: "0 var(--space-2)", border, borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)", color: "var(--id-color-text)", font: "inherit", fontSize: "var(--font-size-sm)", cursor: "pointer" },
  libraryGrid: { display: "grid", gridTemplateColumns: "repeat(2, minmax(0, 1fr))", gap: "var(--space-1)" },
  libraryTile: { cursor: "grab", touchAction: "none" },
  railButton: { width: "var(--size-control)", height: "var(--size-control)", display: "grid", placeItems: "center", border: "none", borderRadius: "var(--id-radius-sm)", background: "transparent", color: "var(--id-color-text-muted)", cursor: "pointer" },
  field: { display: "flex", flexDirection: "column", gap: "var(--space-1)", fontSize: "var(--font-size-sm)" },
  fact: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)", fontSize: "var(--font-size-sm)" },
  hint: { position: "absolute", zIndex: 1 },
  inlineLabel: {
    position: "absolute", zIndex: 2, display: "grid", gap: "var(--space-1)",
    padding: "var(--space-1)", border, borderRadius: "var(--id-radius-sm)",
    background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)",
    color: "var(--id-color-danger)", fontSize: "var(--font-size-xs)", overflowWrap: "anywhere",
  },
  inlineLabelInput: { width: "100%", minWidth: 0, color: "var(--id-color-text)", font: "inherit", fontSize: "var(--font-size-sm)" },
  stage: { position: "relative", flex: 1, minWidth: "var(--layout-sidebar-width)", display: "flex" },
  quickInsert: {
    position: "absolute", zIndex: 3, boxSizing: "border-box", display: "flex", flexDirection: "column",
    gap: "var(--space-2)", padding: "var(--space-2)", overflow: "auto", border,
    borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)",
  },
  zoom: { position: "absolute", right: floatingRight, bottom: "calc(var(--space-3) + var(--litzsim-scrollbar-height, 0px))", display: "flex", alignItems: "center", gap: "var(--space-1)", padding: "var(--space-1)", border, borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)", fontSize: "var(--font-size-sm)", zIndex: 2 },
  zoomValue: { minWidth: "3.5em", textAlign: "center", fontVariantNumeric: "tabular-nums", color: "var(--id-color-text-muted)" },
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

const Icon = ({ name, size = 18 }) => <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={ICONS[name]} /></svg>;

const formatTime = seconds => `${formatSI(seconds)} s`;
const gridOf = ([x, y]) => [Math.round(x / GRID), Math.round(y / GRID)];
const sheetOf = response => ({ document: response.document, revision: response.layout.revision, layout: response.layout });
const additive = event => event.button === 0 && (event.shiftKey || event.ctrlKey);
const toggle = (items, item) => items.includes(item) ? items.filter(value => value !== item) : [...items, item];
const branchTieNotice = "도선 가지를 구분할 수 없습니다. 선택할 가지에서 조금 옆을 누르세요.";

function intersects(a, b) {
  return a.min[0] < b.max[0] && b.min[0] < a.max[0] && a.min[1] < b.max[1] && b.min[1] < a.max[1];
}

/** A screen convenience for click placement: the nearest grid cell clear of symbols. */
function freeSpot(layout, near) {
  const boxes = [...layout.symbols.map(symbol => symbol.bounds), ...layout.labels.map(item => item.bounds)];
  for (let ring = 0; ring < 24; ++ring) {
    for (let dx = -ring; dx <= ring; ++dx) {
      for (let dy = -ring; dy <= ring; ++dy) {
        if (Math.max(Math.abs(dx), Math.abs(dy)) !== ring) continue;
        const at = [near[0] + 3 * dx, near[1] + 3 * dy];
        const box = { min: [at[0] * GRID - 48, at[1] * GRID - 48], max: [at[0] * GRID + 48, at[1] * GRID + 48] };
        if (!boxes.some(other => intersects(other, box))) return at;
      }
    }
  }
  return near;
}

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

function InlineLabel({ value, position, rename, close }) {
  const input = React.useRef(null);
  const submitting = React.useRef(false);
  const [draft, setDraft] = React.useState(value);
  const [problem, setProblem] = React.useState(null);
  const [pending, setPending] = React.useState(false);
  const problemId = React.useId();

  React.useLayoutEffect(() => {
    input.current.focus({ preventScroll: true });
    input.current.select();
  }, []);

  async function submit() {
    if (submitting.current) return;
    submitting.current = true;
    if (draft === value) {
      close();
      return;
    }
    setPending(true);
    const reason = await rename(draft);
    if (!input.current) return;
    if (reason === null) close();
    else {
      submitting.current = false;
      setPending(false);
      setProblem(reason ?? "라벨 이름을 변경하지 못했습니다.");
      input.current.focus({ preventScroll: true });
    }
  }

  return <div style={{ ...styles.inlineLabel, ...position }}>
    <input ref={input} aria-label="네트 라벨 이름" aria-invalid={Boolean(problem)}
      aria-describedby={problem ? problemId : undefined} data-circuit-draft=""
      value={draft} readOnly={pending} autoComplete="off" spellCheck={false}
      style={styles.inlineLabelInput}
      onChange={event => { setDraft(event.target.value); setProblem(null); }}
      onBlur={() => { if (!problem) submit(); }}
      onKeyUp={event => event.stopPropagation()}
      onKeyDown={event => {
        event.stopPropagation();
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key !== "Enter" && event.key !== "Escape") return;
        event.preventDefault();
        if (submitting.current) return;
        if (event.key === "Enter") submit();
        else {
          submitting.current = true;
          close();
        }
      }} />
    {problem && <span id={problemId} role="alert">{problem}</span>}
  </div>;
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
      {clockField("phase", "위상 (0–1)")}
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

function Properties({ ui, sheet, selectedId, busy, selectPart, jumpToPart, edit, rename, editLabelText, editSumParameter, editArrayParameter, editDraft, adapter, onHide, recordingProps }) {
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

export function Editor({ ui, adapter, fileOpen }) {
  const { useState, useRef, useEffect, useLayoutEffect, useMemo } = React;
  const [sheet, setSheet] = useState(null);
  // The disk baseline advances when the screen adopts or the user acknowledges a version.
  const [storage, setStorage] = useState({ file: null, disk: null, pendingDisk: null });
  const { file, pendingDisk } = storage;
  const [examples, setExamples] = useState([]);
  const [history, setHistory] = useState([]);
  const [redoHistory, setRedoHistory] = useState([]);
  const [selected, setSelected] = useState(EMPTY_SELECTION);
  const selectedCount = selected.parts.length + selected.wires.length;
  const selectedId = selectedCount === 1 ? selected.parts[0] : undefined;
  const [marquee, setMarquee] = useState(null);
  const [showGrid, setShowGrid] = useState(true);
  const [showNames, setShowNames] = useState(true);
  const [showRecording, setShowRecording] = useState(false);
  const [recordingHover, setRecordingHover] = useState(null);
  const recordings = useMemo(() => sheet && recordedParts(sheet), [sheet]);
  // A wire being drawn: `drawing` holds the pointer state, `wiring` what the drawing shows.
  const [wiring, setWiring] = useState(null);
  const [wireCheck, setWireCheck] = useState(null);
  const [hoverSegment, setHoverSegment] = useState(null);
  const [preview, setPreview] = useState(null);
  const [ghost, setGhost] = useState(null);
  const [suggestion, setSuggestion] = useState(null);
  // Folded groups and hidden panels: screen state remembered in the Host's plugin storage.
  const [panels, setPanels] = useState(DEFAULT_VIEW);
  const { libraryOpen, propertiesOpen, collapsedGroups } = panels;
  const viewState = useRef(null);
  viewState.current ??= viewSession(adapter.storage);
  const [previews, setPreviews] = useState({});
  const [query, setQuery] = useState("");
  const [quickInsert, setQuickInsert] = useState(null);
  const [inlineLabelId, setInlineLabelId] = useState(null);
  const retryCreation = useRef(null);
  const [run, setRun] = useState(null);
  const latestRun = useRef(null);
  latestRun.current = run;
  // The last refused edit, stop or status failure, and the shown run's start warning:
  // cards of the window notification center (see `editorNotices`).
  const [error, setErrorNotice] = useState(null);
  const [start, setStart] = useState(null);
  const errorSeq = useRef(0);
  const [busy, setBusy] = useState(false);
  // View controls are screen state only.
  const [zoom, setZoom] = useState(1);
  const [canvasSize, setCanvasSize] = useState([0, 0]);
  const [, setAnchorTick] = useState(0);
  const [panning, setPanning] = useState(false);
  const svgRef = useRef(null);
  const anchor = useRef(null);
  const geometry = useRef(null);
  const shown = useRef(null);
  const fitPending = useRef(false);
  const pan = useRef(null);
  const space = useRef(false);
  const stageRef = useRef(null);
  const scrollRef = useRef(null);
  const queue = useRef(Promise.resolve());
  const waiting = useRef(0);
  // Queued work reads the newest document and undo snapshots, not a render's copy.
  const latest = useRef({ sheet: null, history: [], redoHistory: [], storage });
  const screenRoot = useRef(null);
  const reportCircuit = useRef(null);
  const reportActivity = useRef(null);
  const lastActiveAt = useRef(0);
  const [diskProblem, setDiskProblem] = useState("");
  const drag = useRef(null);
  const drawing = useRef(null);
  const wireChecks = useRef(new Map());
  const area = useRef(null);
  const backgroundClick = useRef(false);
  const firstBackgroundClick = useRef(false);
  const libraryDrag = useRef(null);
  const pointer = useRef(null);
  const circuitClipboard = useRef({ pending: null, local: null });
  const frame = useRef(null);
  const groups = useRef({});
  const symbolClick = useRef({ down: null, first: null });
  // The circuit file of the run being polled (the editor can show another circuit by
  // then), the run already published as a result and the `fileOpen` request already handled.
  const runFile = useRef(null);
  const results = useRef(null);
  results.current ??= resultPublisher(adapter);
  const handledOpen = useRef(null);

  // The remembered view arrives once and only rearranges a screen the user has not started
  // working in (see `viewSession`). Storage failures leave the defaults.
  useEffect(() => {
    let live = true;
    viewState.current.restore().then(stored => { if (live && stored) setPanels(stored); });
    return () => { live = false; };
  }, []);

  function updatePanels(change) {
    setPanels(viewState.current.change(change));
  }

  function togglePanel(name) {
    const panel = screenRoot.current?.querySelector(name === "library" ? "[data-panel='library']" : "[data-panel='properties']");
    // A field of the panel being hidden applies its draft (blur) before it goes away.
    if (panel?.contains(document.activeElement)) {
      document.activeElement.blur();
      scrollRef.current?.focus({ preventScroll: true });
    }
    updatePanels(view => ({ [`${name}Open`]: !view[`${name}Open`] }));
  }

  function showGroup(id) {
    setQuery("");
    updatePanels(view => ({ libraryOpen: true, collapsedGroups: view.collapsedGroups.filter(other => other !== id) }));
    requestAnimationFrame(() => groups.current[id]?.scrollIntoView({ block: "start" }));
  }

  function setError(message) {
    const seq = ++errorSeq.current;
    setErrorNotice(previous => errorNotice(previous, "reject", seq, message));
  }

  // Inputs run one at a time in arrival order; none is dropped while another waits.
  // The next input clears the previous error card; a new failure replaces it.
  function perform(task, { clearError = true } = {}) {
    waiting.current += 1;
    setBusy(true);
    const result = queue.current.then(async () => {
      if (clearError) setError("");
      try {
        return await task();
      } catch (failure) {
        setError(failureText(failure));
        return undefined;
      } finally {
        if (--waiting.current === 0) setBusy(false);
        // Buttons disabled while busy drop focus; keep shortcuts on the drawing.
        requestAnimationFrame(() => {
          if (!document.activeElement || document.activeElement === document.body) scrollRef.current?.focus({ preventScroll: true });
        });
      }
    });
    queue.current = result;
    return result;
  }

  function commit(next, history, redoHistory = []) {
    Object.assign(latest.current, { sheet: next, history, redoHistory });
    setSheet(next);
    setHistory(history);
    setRedoHistory(redoHistory);
  }

  function updateStorage(next) {
    latest.current.storage = next;
    setStorage(next);
  }

  function reset(next, nextFile, nextDisk) {
    lastActiveAt.current = Date.now();
    commit(next, []);
    updateStorage({ file: nextFile, disk: nextDisk, pendingDisk: null });
    setDiskProblem("");
    setSelected(EMPTY_SELECTION);
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    setQuickInsert(null);
    setInlineLabelId(null);
    fitPending.current = true;
    // A finished run belongs to the previous circuit; an active one stays stoppable.
    setRun(current => (current && ACTIVE.includes(current.state) ? current : null));
  }

  async function showCircuit(path, opened) {
    const drawn = await adapter.call("layout", { document: opened.document });
    reset({ document: opened.document, revision: opened.revision, layout: drawn }, path,
      { diskRevision: opened.diskRevision, revision: opened.revision });
  }

  useEffect(() => {
    perform(async () => {
      const result = await adapter.call("listExamples");
      setExamples(result.examples);
    });
  }, []);

  const ready = Boolean(sheet);
  useEffect(() => {
    if (!ready) return;
    const types = libraryCategories(sheet.layout).flatMap(group => group.parts.map(part => part.type));
    perform(async () => {
      const symbols = await adapter.call("librarySymbols", { types });
      setPreviews(symbols.previews);
    });
  }, [ready]);

  useEffect(() => {
    const pane = scrollRef.current;
    const stage = stageRef.current;
    if (!pane || !stage) return undefined;
    const observer = new ResizeObserver(() => {
      const { clientWidth, clientHeight, offsetWidth, offsetHeight } = pane;
      stage.style.setProperty("--litzsim-scrollbar-width", `${offsetWidth - clientWidth}px`);
      stage.style.setProperty("--litzsim-scrollbar-height", `${offsetHeight - clientHeight}px`);
      setCanvasSize([clientWidth, clientHeight]);
    });
    observer.observe(pane);
    // The stage can resize by the scrollbar thickness while the pane's content box stays the same.
    observer.observe(stage);
    // Wheel zoom must cancel scrolling, which a passive React wheel handler cannot do.
    const onWheel = event => {
      event.preventDefault();
      zoomAt(Math.exp(-event.deltaY * 0.0015), event.clientX, event.clientY);
    };
    pane.addEventListener("wheel", onWheel, { passive: false });
    return () => { observer.disconnect(); pane.removeEventListener("wheel", onWheel); };
  }, [ready]);

  // After a zoom change keep the anchored scene point under the same pane pixel.
  useLayoutEffect(() => {
    const pane = scrollRef.current;
    const current = geometry.current;
    if (!pane || !current || !canvasSize[0]) return;
    if (fitPending.current) {
      fitPending.current = false;
      fitAll();
      return;
    }
    const target = anchor.current;
    const last = shown.current;
    const left = pane.getBoundingClientRect().left;
    shown.current = { x: current.view.x, y: current.view.y, zoom: current.zoom, left };
    // The library opened or closed: the pane's left edge moved, the drawing stays on screen.
    if (last?.left !== undefined) pane.scrollLeft += left - last.left;
    if (target) {
      anchor.current = null;
      pane.scrollLeft = (target.scene[0] - current.view.x) * current.zoom - target.at[0];
      pane.scrollTop = (target.scene[1] - current.view.y) * current.zoom - target.at[1];
    } else if (last && last.zoom === current.zoom) {
      // The padded sheet grew or the pane resized: keep the drawing where it was.
      pane.scrollLeft += (last.x - current.view.x) * current.zoom;
      pane.scrollTop += (last.y - current.view.y) * current.zoom;
    }
  });

  function zoomTo(next, scene, at) {
    anchor.current = { scene, at };
    setZoom(Math.min(ZOOM.max, Math.max(ZOOM.min, next)));
    setAnchorTick(tick => tick + 1);
  }

  /** Zoom by a factor, keeping the scene point under the client position fixed. */
  function zoomAt(factor, clientX, clientY) {
    const pane = scrollRef.current;
    const { view, zoom: current } = geometry.current;
    const box = pane.getBoundingClientRect();
    const at = [clientX - box.left, clientY - box.top];
    const scene = [view.x + (pane.scrollLeft + at[0]) / current, view.y + (pane.scrollTop + at[1]) / current];
    zoomTo(current * factor, scene, at);
  }

  function zoomCenter(factor) {
    const box = scrollRef.current.getBoundingClientRect();
    zoomAt(factor, box.left + box.width / 2, box.top + box.height / 2);
  }

  /** Show the whole drawing centered, no larger than a comfortable reading size. */
  function fitAll() {
    const pane = scrollRef.current;
    const bounds = contentBounds(latest.current.sheet.layout);
    const size = [pane.clientWidth, pane.clientHeight];
    if (!bounds) {
      zoomTo(1, [-2 * GRID, -2 * GRID], [0, 0]);
      return;
    }
    const extent = [0, 1].map(axis => Math.max(GRID, bounds.max[axis] - bounds.min[axis]));
    const fit = Math.min(...[0, 1].map(axis => (size[axis] - 2 * ZOOM.margin) / extent[axis]), ZOOM.fitMax);
    const center = [0, 1].map(axis => (bounds.min[axis] + bounds.max[axis]) / 2);
    zoomTo(fit, center, size.map(value => value / 2));
  }

  function startPan(event) {
    const pane = scrollRef.current;
    pan.current = { x: event.clientX, y: event.clientY, left: pane.scrollLeft, top: pane.scrollTop };
    svgRef.current.setPointerCapture(event.pointerId);
    setPanning(true);
  }

  // Record the first frame that shows a confirmed edit, from the input handler.
  useLayoutEffect(() => {
    const sample = frame.current;
    if (!sample) return undefined;
    frame.current = null;
    const id = requestAnimationFrame(() => {
      const shown = performance.now();
      requestAnimationFrame(() => {
        if (svgRef.current) svgRef.current.dataset.edit = JSON.stringify({
          kind: sample.kind, revision: sample.revision, totalMs: shown - sample.started, coreMs: sample.received - sample.started,
        });
      });
    });
    return () => cancelAnimationFrame(id);
  }, [sheet]);

  function keepSelection(next, createdId, renamed) {
    setSelected(current => createdId ? { ...EMPTY_SELECTION, parts: [createdId] } : {
      parts: renamedIds(current.parts, renamed).filter(id => next.document.parts[id]),
      wires: current.wires.map(wire => next.layout.segments[selectedSegmentIndex(next.layout, wire)]).filter(Boolean),
    });
  }

  // `review` sees the core result before it replaces the working sheet; false discards it.
  function edit(ops, options) {
    return perform(() => applyNow(ops, options));
  }

  function applyNow(ops, { kind = ops[0].op, ...options } = {}) {
    return applyEdit("apply", { ops }, { kind, ...options });
  }

  async function applyEdit(operation, input, { kind, started = performance.now(), review }) {
    const { sheet: before, history: undoable } = latest.current;
    const response = await adapter.call(operation, { document: before.document, expectedRevision: before.revision, ...input });
    if (review && !(await review(response))) return undefined;
    const next = sheetOf(response);
    frame.current = { kind, started, received: performance.now(), revision: next.revision };
    commit(next, [...undoable, { previous: before.document, next: next.document, receipt: response.receipt }]);
    if (!Object.keys(before.document.parts).length && Object.keys(next.document.parts).length) fitPending.current = true;
    setHoverSegment(null);
    if (kind === "paste") {
      setSelected({ ...EMPTY_SELECTION, parts: response.receipt.created });
      clearWire();
      setSuggestion(null);
    } else {
      keepSelection(next, response.receipt.created[0], response.receipt.renamed);
    }
    return { ...next, created: response.receipt.created, notices: response.receipt.notices ?? [] };
  }

  /** Resolves to the name field's reason when the core refuses the name, else null. */
  function rename(id, text) {
    const ops = renameOps(id, text);
    if (!ops.length) return Promise.resolve(null);
    return perform(async () => {
      try {
        await applyNow(ops);
        return null;
      } catch (failure) {
        return renameProblem(failure);
      }
    });
  }

  function editSumParameter(id, key, value) {
    return perform(async () => {
      try {
        await applyNow(sumParameterOps(id, key, value));
        return null;
      } catch (failure) {
        return failure.message;
      }
    });
  }

  function editArrayParameter(id, key, text) {
    return editDraft([{ op: "setParameter", id, key, value: text }]);
  }

  function editDraft(ops) {
    return perform(async () => {
      try {
        if (latest.current.sheet !== sheet) {
          return { problem: { reason: "revisionConflict", message: "회로가 바뀌었습니다. 초안을 확인하고 다시 적용하세요." } };
        }
        const next = await applyNow(ops);
        return { notices: next.notices.map(notice => notice.message) };
      } catch (problem) {
        return { problem };
      }
    });
  }

  function editLabelText(id, value) {
    return perform(async () => {
      try {
        const next = await applyNow([{ op: "setParameter", id, key: "text", value }], {
          review: confirmShortedSources,
        });
        return next ? null : "라벨 변경을 취소했습니다.";
      } catch (failure) {
        return failure.message;
      }
    });
  }

  function restoreEdit(operation) {
    perform(async () => {
      const { sheet: current, history: undoable, redoHistory: redoable } = latest.current;
      const undoing = operation === "undo";
      const last = (undoing ? undoable : redoable).at(-1);
      if (!last) return;
      const response = await adapter.call(operation, {
        document: current.document, expectedAfter: last.receipt.afterRevision,
        expectedBefore: last.receipt.beforeRevision,
        ...(undoing ? { previous: last.previous } : { next: last.next }),
      });
      const next = sheetOf(response);
      if (undoing) commit(next, undoable.slice(0, -1), [...redoable, last]);
      else commit(next, [...undoable, last], redoable.slice(0, -1));
      setSuggestion(null);
      clearWire();
      setHoverSegment(null);
      keepSelection(next, undefined, undoing ? undoRenamed(last.receipt) : last.receipt.renamed);
    });
  }

  const hasParts = Boolean(sheet && Object.keys(sheet.document.parts).length);
  const dirty = Boolean(sheet && isDiskDirty(sheet.revision, storage));
  const running = Boolean(run && ACTIVE.includes(run.state));

  useEffect(() => {
    if (!ready) return undefined;
    const root = screenRoot.current;
    const id = Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-");
    let inFlight = false;
    let pending = false;
    let activityTimer;
    let closed = false;

    function publish() {
      pending = true;
      if (inFlight) return;
      pending = false;
      inFlight = true;
      const { sheet, storage } = latest.current;
      const path = closed ? null : storage.file;
      const report = {
        id, file: path,
        lastActiveAt: lastActiveAt.current,
        dirty: path !== null && isDiskDirty(sheet.revision, storage),
      };
      // The next state change or heartbeat restores the entry after a Host reload.
      adapter.call("reportOpenCircuit", report).catch(() => {}).finally(() => {
        inFlight = false;
        if (pending) publish();
      });
    }

    function recordActivity() {
      lastActiveAt.current = Date.now();
      activityTimer ??= setTimeout(() => {
        activityTimer = undefined;
        publish();
      }, 250);
    }
    function onFocus(event) {
      if (event.target === window && !root.contains(document.activeElement)) return;
      recordActivity();
      publish();
    }
    // Any press in the editor is the user starting to work: a later view restore is dropped.
    const touchView = () => viewState.current.touch();
    const touches = ["pointerdown", "keydown", "wheel", "paste"];
    touches.forEach(type => root.addEventListener(type, touchView, { capture: true, passive: true }));
    root.addEventListener("pointerdown", recordActivity, true);
    root.addEventListener("keydown", recordActivity, true);
    root.addEventListener("focusin", onFocus);
    window.addEventListener("focus", onFocus);
    reportCircuit.current = publish;
    reportActivity.current = recordActivity;
    const heartbeat = setInterval(publish, OPEN_HEARTBEAT_MS);
    return () => {
      closed = true;
      // If the Host cancels this call on unmount, the Node entry expires.
      publish();
      reportCircuit.current = null;
      reportActivity.current = null;
      clearTimeout(activityTimer);
      clearInterval(heartbeat);
      touches.forEach(type => root.removeEventListener(type, touchView, { capture: true }));
      root.removeEventListener("pointerdown", recordActivity, true);
      root.removeEventListener("keydown", recordActivity, true);
      root.removeEventListener("focusin", onFocus);
      window.removeEventListener("focus", onFocus);
    };
  }, [adapter, ready]);

  useEffect(() => { reportCircuit.current?.(); }, [file, dirty, adapter]);

  async function refreshDisk({ reload = false, background = false } = {}) {
    const { sheet: current, storage } = latest.current;
    const { file, disk, pendingDisk } = storage;
    const opened = await adapter.call("inspect", reload ? { file } : { file, expectedDiskRevision: disk.diskRevision });
    setDiskProblem("");
    const change = reload ? "reload" : diskChange(current.revision, storage, opened);
    if (change === "unchanged") {
      if (pendingDisk) updateStorage({ ...storage, pendingDisk: null });
      return true;
    }
    const nextDisk = { diskRevision: opened.diskRevision, revision: opened.revision };
    if (change === "conflict") {
      if (pendingDisk?.diskRevision !== nextDisk.diskRevision) updateStorage({ ...storage, pendingDisk: nextDisk });
      return false;
    }
    const drawn = opened.revision === current.revision ? current.layout
      : await adapter.call("layout", { document: opened.document });
    if (background && (waiting.current || drag.current || area.current || libraryDrag.current || drawing.current?.mode === "drag"
        || screenRoot.current?.querySelector("[data-circuit-draft]:focus"))) return false;
    const next = { document: opened.document, revision: opened.revision, layout: drawn };
    commit(next, []);
    updateStorage({ file, disk: nextDisk, pendingDisk: null });
    keepSelection(next);
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    setQuickInsert(null);
    setInlineLabelId(null);
    return true;
  }

  useEffect(() => {
    if (!file) return undefined;
    let live = true;
    let checking = false;
    function checkDisk() {
      if (checking || waiting.current || drag.current || area.current || libraryDrag.current) return;
      checking = true;
      queue.current = queue.current.then(async () => {
        if (!live || latest.current.storage.file !== file) return;
        try {
          await refreshDisk({ background: true });
        } catch {
          if (live) setDiskProblem("디스크에서 회로를 읽지 못했습니다.");
        }
      }).finally(() => { checking = false; });
    }
    function onVisible() {
      if (!document.hidden) checkDisk();
    }
    const root = screenRoot.current;
    function onFocusIn(event) {
      if (!root.contains(event.relatedTarget)) checkDisk();
    }
    const interval = setInterval(checkDisk, DISK_POLL_MS);
    root.addEventListener("focusin", onFocusIn);
    window.addEventListener("focus", checkDisk);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      live = false;
      clearInterval(interval);
      root.removeEventListener("focusin", onFocusIn);
      window.removeEventListener("focus", checkDisk);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [file, adapter]);

  async function discardChanges(title) {
    const { sheet, storage } = latest.current;
    return !sheet || !isDiskDirty(sheet.revision, storage)
      || adapter.confirm({ title, message: "저장하지 않은 변경을 버립니다.", confirmLabel: "변경 버리기" });
  }

  function createCircuit(example = null) {
    perform(async () => {
      const title = example ? "예제 회로 만들기" : "새 회로";
      if (!(await discardChanges(example ? "예제 회로를 만들까요?" : "새 회로를 만들까요?"))) return;
      const retry = retryCreation.current?.example === example ? retryCreation.current : null;
      const path = await adapter.pickNewCircuit({
        title,
        defaultName: retry?.name ?? example?.replace(/\.litzsim$/i, "") ?? "circuit",
        initialPath: retry?.folder,
      });
      if (!path) return;
      retryCreation.current = null;
      let opened;
      try {
        opened = await adapter.call(example ? "createExample" : "create", { file: path, example });
      } catch (failure) {
        if (failure.code === "fileExists") {
          const name = path.split(/[\\/]/).at(-1);
          retryCreation.current = { example, folder: path.slice(0, -name.length), name: name.replace(/\.litzsim$/i, "") };
        }
        throw failure;
      }
      await showCircuit(path, opened);
    });
  }

  function openCircuit() {
    perform(async () => {
      if (!(await discardChanges("다른 회로를 열까요?"))) return;
      const path = await adapter.pickCircuit();
      if (path) await showCircuit(path, await adapter.call("inspect", { file: path }));
    });
  }

  function save() {
    perform(async () => {
      if (!(await refreshDisk())) return;
      const { sheet: current, storage } = latest.current;
      const { file, disk } = storage;
      if (disk.confirmOverwrite && isDiskDirty(current.revision, storage) && !(await adapter.confirm({
        title: "디스크의 회로를 덮어쓸까요?",
        message: "다른 곳에서 저장한 변경을 화면의 회로로 덮어씁니다.",
        confirmLabel: "덮어쓰기",
      }))) return;
      try {
        const saved = await adapter.call("save", {
          file, document: current.document, expectedDiskRevision: disk.diskRevision,
        });
        updateStorage({ file, disk: { diskRevision: saved.diskRevision, revision: current.revision }, pendingDisk: null });
      } catch (failure) {
        if (failure.code === "diskRevisionConflict") await refreshDisk();
        throw failure;
      }
    });
  }

  function startRun() {
    perform(async () => {
      if (!(await refreshDisk())) return;
      const { sheet: current, storage: { file } } = latest.current;
      const started = await adapter.call("start", { file, document: current.document, expectedRevision: current.revision });
      runFile.current = file;
      setStart(startNotice(started.runId, current.layout.labelWarnings));
      setRun(started);
    });
  }

  async function stopRun() {
    try {
      setRun(await adapter.call("stop", { runId: run.runId }));
    } catch (failure) {
      setError(failureText(failure));
    }
  }

  useEffect(() => {
    if (!running) return undefined;
    let live = true;
    let waiting = false;
    const timer = setInterval(async () => {
      if (waiting) return;
      waiting = true;
      try {
        const status = await adapter.call("status", { runId: run.runId });
        if (live) setRun(status);
      } catch (failure) {
        if (live) setError(failureText(failure));
      } finally {
        waiting = false;
      }
    }, POLL_MS);
    return () => { live = false; clearInterval(timer); };
  }, [run?.runId, running]);

  // Before a wire is released, ask the core whether its connection would be accepted.
  // The answer is shown and thrown away; releasing sends the same edit as an ordinary one.
  const aimed = wiring?.target && !wiring.target.ambiguous && sheet ? connectOp(wiring.source, wiring.target) : null;
  const aimedKey = aimed && `${sheet.revision} ${aimed.a} ${aimed.b}`;
  useEffect(() => {
    if (!aimedKey) return undefined;
    const known = wireChecks.current.get(aimedKey);
    if (known) {
      setWireCheck({ key: aimedKey, ...known });
      return undefined;
    }
    let live = true;
    const { document, revision } = sheet;
    checkConnection(ops => adapter.call("apply", { document, expectedRevision: revision, ops }), aimed).then(result => {
      if (wireChecks.current.size > 64) wireChecks.current.clear();
      wireChecks.current.set(aimedKey, result);
      if (live) setWireCheck({ key: aimedKey, ...result });
    });
    return () => { live = false; };
  }, [aimedKey]);
  const aimedCheck = aimedKey && wireCheck?.key === aimedKey ? wireCheck : null;

  // Every polled state of the run goes to the waveform screen; a completed run is also
  // remembered once as the last result for a waveform screen opened later.
  useEffect(() => {
    results.current.report(runFile.current, run);
  }, [run]);

  // The waveform screen marks a result as older than the circuit by the working revision.
  const revision = sheet?.revision;
  useEffect(() => {
    postSignal(adapter.channel, circuitSignal(file, revision));
  }, [file, revision]);

  // A waveform screen that opens later asks for the state it missed.
  useEffect(() => {
    if (typeof adapter.channel?.subscribe !== "function") return undefined;
    let unsubscribe;
    try {
      unsubscribe = adapter.channel.subscribe(message => {
        if (readSignal(message)?.type !== "hello") return;
        const { sheet: current, storage: { file: openFile } } = latest.current;
        postSignal(adapter.channel, circuitSignal(openFile, current?.revision));
        const active = runSignal(runFile.current, latestRun.current);
        if (active?.type === "progress") postSignal(adapter.channel, active);
        results.current.replay();
      });
    } catch {
      return undefined;
    }
    return () => { try { unsubscribe?.(); } catch { /* the Host already dropped the subscription */ } };
  }, [adapter]);

  // A file chosen in Litzio (explorer double-click or its file action menu). A circuit
  // that is already open keeps its working copy; a waveform file goes to the waveform screen.
  const openRequest = fileOpen?.request;
  useEffect(() => {
    const request = fileOpenRequest(fileOpen, handledOpen.current);
    if (!request) return;
    handledOpen.current = fileOpen.request;
    if (request.kind === "waveform") {
      results.current.publish({ waveFile: request.path });
      showWaveform();
      return;
    }
    perform(async () => {
      if (sameFile(latest.current.storage.file, request.path)) return;
      if (!(await discardChanges("다른 회로를 열까요?"))) return;
      await showCircuit(request.path, await adapter.call("inspect", { file: request.path }));
    });
  }, [openRequest]);

  /** Show the waveform screen beside this one; if it is already open, Litzio activates it where it is. */
  function showWaveform() {
    Promise.resolve().then(() => adapter.openScreen()).then(opened => {
      if (opened === false) setError("파형 화면을 열 수 없습니다. Litzio가 SDK 0.34.0 이상을 포함하는지 확인하세요.");
    }, failure => setError(failureText(failure)));
  }

  function sceneFromClient(x, y) {
    const svg = svgRef.current;
    const box = scrollRef.current?.getBoundingClientRect();
    if (!svg || !box || x < box.left || x > box.right || y < box.top || y > box.bottom) return null;
    const point = new DOMPoint(x, y).matrixTransform(svg.getScreenCTM().inverse());
    return [point.x, point.y];
  }

  function visibleCenter() {
    const box = scrollRef.current.getBoundingClientRect();
    return gridOf(sceneFromClient(box.left + box.width / 2, box.top + box.height / 2) ?? [0, 0]);
  }

  async function place(type, grid, started) {
    const at = grid ?? (pointer.current ? gridOf(pointer.current) : freeSpot(sheet.layout, visibleCenter()));
    setSuggestion(null);
    const next = await edit([{ op: "add", type, grid: at }], { kind: "add", started });
    if (next?.created.length) setSuggestion(nearestPair(next.layout, next.created[0]));
  }

  function confirmShortedSources({ receipt }) {
    return !receipt.shortedSources.length || adapter.confirm({
      title: "전압원을 단락할까요?",
      message: `${receipt.shortedSources.join(", ")}의 두 단자가 같은 네트가 됩니다.`,
      confirmLabel: "그래도 적용",
    });
  }

  /** Connect two terminals; if the core reports a newly shorted voltage source, ask first. */
  function connect(a, b, started) {
    return edit([{ op: "connect", a, b }], {
      kind: "connect",
      started,
      review: confirmShortedSources,
    });
  }

  async function acceptSuggestion(started = performance.now()) {
    const { a, b } = suggestion;
    const partId = sheet.layout.pins[a].partId;
    setSuggestion(null);
    const next = await connect(a, b, started);
    if (next) setSuggestion(nearestPair(next.layout, partId));
  }

  // A wire starts at a terminal or is pulled out of a wire. Dragging ends it where the button
  // is released; a click on a terminal leaves it waiting for the next click (docs/design-rules.md).
  function showWire() {
    const active = drawing.current;
    setWiring(active && active.mode !== "press" ? { source: active.source, end: active.end, target: active.target, mode: active.mode } : null);
  }

  function clearWire() {
    const active = drawing.current;
    drawing.current = null;
    if (active?.pointerId !== undefined && svgRef.current?.hasPointerCapture(active.pointerId)) {
      svgRef.current.releasePointerCapture(active.pointerId);
    }
    setWiring(null);
  }

  function beginWire(source, event) {
    drawing.current = { source, mode: "press", client: [event.clientX, event.clientY], end: source.at, target: null, pointerId: event.pointerId };
    svgRef.current.setPointerCapture(event.pointerId);
    setSuggestion(null);
    if (source.pin !== undefined) setWiring({ source, end: source.at, target: null, mode: "press" });
  }

  /** Follow the pointer: snap to the terminal or wire it would join, else to the grid. */
  function aimWire(at) {
    const active = drawing.current;
    const target = wireTarget(sheet.layout, at, active.source, zoom);
    const end = target?.at ?? [Math.round(at[0] / GRID) * GRID, Math.round(at[1] / GRID) * GRID];
    if ((target?.key ?? null) === (active.target?.key ?? null) && end[0] === active.end[0] && end[1] === active.end[1]) return;
    Object.assign(active, { target, end });
    showWire();
  }

  function finishWire(target, started) {
    const { source } = drawing.current;
    clearWire();
    if (!target || (source.pin !== undefined && !sheet.layout.pins[source.pin])) return;
    if (target.ambiguous) {
      setError(ambiguousText(target));
      return;
    }
    const { a, b } = connectOp(source, target);
    connect(a, b, started);
  }

  /** While a clicked terminal waits, the next press anywhere ends the wire at what it lands on. */
  function onPointerStart(event) {
    backgroundClick.current = false;
    symbolClick.current.down = null;
    const active = drawing.current;
    if (active?.mode !== "click" || event.button !== 0 || space.current) return;
    const at = sceneFromClient(event.clientX, event.clientY);
    const target = at && wireTarget(sheet.layout, at, active.source, zoom);
    if (target) {
      event.stopPropagation();
      finishWire(target, performance.now());
      return;
    }
    // A second click on the waiting terminal cancels it; elsewhere the press does what it always did.
    if (event.target.dataset?.pin === active.source.pin) event.stopPropagation();
    clearWire();
  }

  function onPinDown(id, event) {
    if (space.current || event.button !== 0) return;
    event.stopPropagation();
    scrollRef.current.focus({ preventScroll: true });
    setHoverSegment(null);
    beginWire(wireSource(sheet.layout, { pin: id }), event);
  }

  function onSymbolDown(id, event) {
    if (space.current || (event.button !== 0 && event.button !== 2)) return;
    event.stopPropagation();
    scrollRef.current.focus({ preventScroll: true });
    if (event.button === 0) symbolClick.current.down = id;
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    if (additive(event)) {
      setSelected(current => ({ ...current, parts: toggle(current.parts, id) }));
      return;
    }
    const keep = event.button === 0 && selected.parts.includes(id);
    const ids = keep ? selected.parts : [id];
    if (!keep) setSelected({ ...EMPTY_SELECTION, parts: ids });
    if (event.button !== 0 || busy) return;
    const start = sceneFromClient(event.clientX, event.clientY);
    if (!start) return;
    drag.current = { id, ids, start, revision: sheet.revision, moved: false, dx: 0, dy: 0 };
    svgRef.current.setPointerCapture(event.pointerId);
  }

  function onSegmentDown(event) {
    if (space.current || (event.button !== 0 && event.button !== 2)) return;
    event.stopPropagation();
    scrollRef.current.focus({ preventScroll: true });
    const at = sceneFromClient(event.clientX, event.clientY);
    const { source, wire } = at ? wireSelectionAt(sheet.layout, at, zoom) : {};
    const add = additive(event);
    if (add) {
      if (wire) setSelected(current => ({ ...current, wires: toggle(current.wires, wire) }));
    } else {
      setSelected(wire ? { ...EMPTY_SELECTION, wires: [wire] } : EMPTY_SELECTION);
    }
    clearWire();
    setSuggestion(null);
    setHoverSegment(wire ? source.segment : null);
    // A click selects the wire; dragging past a few pixels pulls a new wire out of its net.
    if (source && event.button === 0 && !add) beginWire(source, event);
    else if (source?.branchTie) setError(branchTieNotice);
  }

  function onBackgroundDown(event) {
    scrollRef.current.focus({ preventScroll: true });
    if (event.button === 1 || (event.button === 0 && space.current)) {
      event.preventDefault();
      startPan(event);
      setHoverSegment(null);
      return;
    }
    if (event.button !== 0 && event.button !== 2) return;
    setSelected(EMPTY_SELECTION);
    clearWire();
    setSuggestion(null);
    setHoverSegment(null);
    if (event.button === 0) {
      event.preventDefault();
      const start = sceneFromClient(event.clientX, event.clientY);
      if (!start) return;
      area.current = { start, background: event.target.hasAttribute("data-background") && !additive(event) };
      svgRef.current.setPointerCapture(event.pointerId);
    }
  }

  function onPointerMove(event) {
    const moving = pan.current;
    if (moving) {
      scrollRef.current.scrollLeft = moving.left - (event.clientX - moving.x);
      scrollRef.current.scrollTop = moving.top - (event.clientY - moving.y);
      return;
    }
    const at = sceneFromClient(event.clientX, event.clientY);
    pointer.current = at;
    const active = drawing.current;
    if (active) {
      if (active.mode === "press") {
        if (Math.hypot(event.clientX - active.client[0], event.clientY - active.client[1]) < 4) return;
        if (active.source.ambiguous) {
          clearWire();
          setSelected(EMPTY_SELECTION);
          setError(`${active.source.nets.join(", ")} 배선이 같은 자리에 있어 시작 배선을 정할 수 없습니다. 한 배선 위에서 끄세요.`);
          return;
        }
        active.mode = "drag";
        // The pressed wire was selected by the press; pulling a branch out of it is not a selection.
        if (active.source.segment !== undefined) setSelected(EMPTY_SELECTION);
        setHoverSegment(null);
      }
      if (at) aimWire(at);
      return;
    }
    if (area.current) {
      if (!at || (!area.current.box && Math.hypot(at[0] - area.current.start[0], at[1] - area.current.start[1]) < 4)) return;
      const box = selectionBox(area.current.start, at);
      area.current.box = box;
      setMarquee(box);
      setSelected(selectInBox(sheet.layout, box));
      return;
    }
    const dragged = drag.current;
    if (!dragged) {
      const hit = at && event.target.dataset?.segment !== undefined && wireSelectionAt(sheet.layout, at, zoom);
      setHoverSegment(hit?.wire ? hit.source.segment : null);
      return;
    }
    if (!at) return;
    const [dx, dy] = [0, 1].map(axis => Math.round((at[axis] - dragged.start[axis]) / GRID) * GRID);
    if (!dragged.moved && Math.hypot(at[0] - dragged.start[0], at[1] - dragged.start[1]) < 4) return;
    dragged.moved = true;
    if (dx === dragged.dx && dy === dragged.dy && preview) return;
    Object.assign(dragged, { dx, dy });
    setPreview({ ids: dragged.ids, dx, dy });
    if (dragged.ids.length === 1) setSuggestion(nearestPair(sheet.layout, dragged.id, [dx, dy]));
  }

  async function onPointerUp(event) {
    backgroundClick.current = Boolean(area.current?.background && !area.current.box
      && document.elementFromPoint(event.clientX, event.clientY)?.hasAttribute("data-background"));
    // A drag can end without a click event, so invalidate the sequence here.
    if (!backgroundClick.current) firstBackgroundClick.current = false;
    if (pan.current) {
      pan.current = null;
      if (!space.current) setPanning(false);
      if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
      return;
    }
    if (area.current) {
      area.current = null;
      setMarquee(null);
      if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
      return;
    }
    const drawn = drawing.current;
    if (drawn && drawn.mode !== "click") {
      if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
      if (drawn.mode === "drag") {
        const at = sceneFromClient(event.clientX, event.clientY);
        finishWire(at && wireTarget(sheet.layout, at, drawn.source, zoom), performance.now());
      } else if (drawn.source.pin !== undefined) {
        // A terminal clicked without dragging waits for the terminal or wire clicked next.
        drawn.mode = "click";
        showWire();
      } else {
        clearWire();
        if (drawn.source.branchTie) setError(branchTieNotice);
      }
      return;
    }
    const active = drag.current;
    if (!active) return;
    const started = performance.now();
    drag.current = null;
    if (svgRef.current.hasPointerCapture(event.pointerId)) svgRef.current.releasePointerCapture(event.pointerId);
    setPreview(null);
    setSuggestion(null);
    if (active.revision !== sheet.revision) return;
    if (!active.moved) setSelected({ ...EMPTY_SELECTION, parts: [active.id] });
    else symbolClick.current.down = null;
    if (!active.dx && !active.dy) return;
    const ops = active.ids.map(id => {
      const symbol = sheet.layout.symbols.find(item => item.id === id);
      return { op: "move", id, grid: gridOf([symbol.center[0] + active.dx, symbol.center[1] + active.dy]) };
    });
    const next = await edit(ops, { kind: "move", started });
    if (next && active.ids.length === 1) setSuggestion(nearestPair(next.layout, active.id));
  }

  function onPointerCancel() {
    backgroundClick.current = false;
    firstBackgroundClick.current = false;
    pan.current = null;
    area.current = null;
    drag.current = null;
    if (drawing.current?.mode !== "click") clearWire();
    setMarquee(null);
    setPreview(null);
    setSuggestion(null);
    setPanning(space.current);
  }

  function onSchematicClick(event) {
    const pressed = symbolClick.current;
    if (event.detail === 1) {
      firstBackgroundClick.current = backgroundClick.current;
      pressed.first = pressed.down;
    }
    if (event.detail !== 2) return;
    if (pressed.down && pressed.down === pressed.first) {
      const id = pressed.down;
      pressed.first = null;
      if (sheet.document.parts[id]?.type === "label") {
        if (!waiting.current) setInlineLabelId(id);
      } else if (!viewState.current.view.propertiesOpen) updatePanels(() => ({ propertiesOpen: true }));
      return;
    }
    const eligible = firstBackgroundClick.current && backgroundClick.current;
    firstBackgroundClick.current = false;
    if (!eligible) return;
    const scene = sceneFromClient(event.clientX, event.clientY);
    if (!scene) return;
    const box = scrollRef.current.getBoundingClientRect();
    setQuickInsert({
      grid: gridOf(scene), x: event.clientX - box.left, y: event.clientY - box.top, query: "", index: 0,
    });
  }

  function closeInlineLabel() {
    setInlineLabelId(null);
    scrollRef.current?.focus({ preventScroll: true });
  }

  function closeQuickInsert() {
    scrollRef.current.focus({ preventScroll: true });
    setQuickInsert(null);
  }

  function insertQuickPart(part) {
    if (!part) return;
    closeQuickInsert();
    place(part.type, quickInsert.grid);
  }

  function onQuickInsertKey(event) {
    event.stopPropagation();
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Escape") closeQuickInsert();
    else if (event.key === "Enter") insertQuickPart(quickParts[quickInsert.index]);
    else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      const step = event.key === "ArrowUp" ? -1 : 1;
      const index = Math.max(0, Math.min(quickParts.length - 1, quickInsert.index + step));
      setQuickInsert(current => ({ ...current, index }));
      event.currentTarget.querySelector(`[data-quick-index="${index}"]`)?.scrollIntoView({ block: "nearest" });
    } else return;
    event.preventDefault();
  }

  function onLibraryDown(type, event) {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    libraryDrag.current = { type, x: event.clientX, y: event.clientY, moved: false };
  }

  function onLibraryMove(event) {
    const active = libraryDrag.current;
    if (!active || (!active.moved && Math.hypot(event.clientX - active.x, event.clientY - active.y) < 5)) return;
    active.moved = true;
    const at = sceneFromClient(event.clientX, event.clientY);
    setGhost(at ? {
      at: gridOf(at).map(value => value * GRID), label: partLabel(active.type), symbol: previews[active.type]?.symbol,
    } : null);
  }

  function onLibraryUp(event) {
    const active = libraryDrag.current;
    libraryDrag.current = null;
    setGhost(null);
    if (!active) return;
    const started = performance.now();
    if (!active.moved) {
      place(active.type, freeSpot(sheet.layout, visibleCenter()), started);
      return;
    }
    const at = sceneFromClient(event.clientX, event.clientY);
    if (at) place(active.type, gridOf(at), started);
  }

  function copySelection(partIds) {
    const clipboard = circuitClipboard.current;
    const pending = perform(async () => {
      const { text } = await adapter.call("copy", { document: latest.current.sheet.document, partIds });
      try {
        await navigator.clipboard.writeText(text);
        clipboard.local = null;
      } catch {
        clipboard.local = text;
      }
      return text;
    });
    clipboard.pending = pending;
    pending.then(() => {
      if (clipboard.pending === pending) clipboard.pending = null;
    });
  }

  function onPaste(event) {
    if (!sheet || ownsEditingKeys(event.target)) return;
    const systemText = event.clipboardData?.getData("text/plain");
    const { pending, local } = circuitClipboard.current;
    if (!systemText && !pending && !local) return;
    event.preventDefault();
    const grid = pointer.current ? gridOf(pointer.current) : undefined;
    perform(() => pasteClipboard({ pending, systemText, localText: local }, text => applyEdit("paste", { text, grid }, {
      kind: "paste",
      review: response => {
        setError("");
        return confirmShortedSources(response);
      },
    })), { clearError: false });
  }

  function onKeyDown(event) {
    const panel = sheet && panelShortcut(event);
    if (panel) {
      event.preventDefault();
      togglePanel(panel);
      return;
    }
    if (!sheet || ownsEditingKeys(event.target)) return;
    const clipboard = clipboardShortcut(event);
    if (clipboard === "copy" && selected.parts.length) {
      event.preventDefault();
      copySelection(selected.parts);
      return;
    }
    const modifier = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();
    let handled = true;
    if (event.key === " ") {
      space.current = true;
      setPanning(true);
    } else if (modifier && !event.altKey && key === "z") restoreEdit(event.shiftKey ? "redo" : "undo");
    else if (modifier && !event.altKey && !event.shiftKey && key === "y") restoreEdit("redo");
    else if (modifier && key === "s") save();
    else if (event.ctrlKey && !event.shiftKey && !event.altKey && key === "'") setShowGrid(show => !show);
    else if (event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey && key === ";") {
      if (!event.repeat) setShowRecording(show => !show);
    }
    else if (event.ctrlKey && !event.metaKey && event.shiftKey && !event.altKey && event.code === "Semicolon") {
      if (!event.repeat) setShowNames(show => !show);
    }
    else if (event.key === "Home" || (modifier && key === "0")) fitAll();
    else if (!modifier && (event.key === "+" || event.key === "=")) zoomCenter(ZOOM.step);
    else if (!modifier && event.key === "-") zoomCenter(1 / ZOOM.step);
    else if (event.key === "Escape") {
      onPointerCancel();
      clearWire();
      setHoverSegment(null);
      setSelected(EMPTY_SELECTION);
    } else if (event.key === "Enter" && suggestion) acceptSuggestion();
    else if ((event.key === "Delete" || event.key === "Backspace") && selectedCount) {
      if (!busy && !marquee) edit(deleteSelection(selected));
    } else {
      const shortcut = shortcutOf(event);
      if (shortcut === ROTATE_SHORTCUT && selectedId) edit([{ op: "rotate", id: selectedId }]);
      else if (shortcut === "F" && selectedId) edit([{ op: "mirror", id: selectedId, axis: "horizontal" }]);
      else if (shortcut === "Shift+F" && selectedId) edit([{ op: "mirror", id: selectedId, axis: "vertical" }]);
      else if (BY_KEY[shortcut]) place(BY_KEY[shortcut].type);
      else handled = false;
    }
    if (handled) event.preventDefault();
  }

  function onKeyUp(event) {
    if (event.key !== " ") return;
    space.current = false;
    if (!pan.current) setPanning(false);
  }

  const circuitActions = <>
    <ui.Button variant={sheet ? "ghost" : "default"} disabled={busy} onClick={() => createCircuit()}>새 회로…</ui.Button>
    <ui.Button disabled={busy} onClick={openCircuit}>열기…</ui.Button>
    <div style={{ width: "8rem", minWidth: 0 }}>
      <ui.Select label="예제…" hideLabel placeholder="예제…" value=""
        disabled={busy || !examples.length} onValueChange={createCircuit}
        options={examples.map(({ file, title, description }) => ({
          value: file, label: `${title} · ${description}`,
        }))} />
    </div>
  </>;

  if (!sheet) {
    return <ui.ScreenLayout fillHeight>
      <ui.Notifications items={editorNotices(error, run, start)} />
      <ui.EmptyState title="회로 시작하기" action={
        <ui.Toolbar label="회로 시작하기">{circuitActions}</ui.Toolbar>
      } />
    </ui.ScreenLayout>;
  }

  const view = sheetView(sheet.layout, canvasSize.map(value => value / zoom));
  geometry.current = { view, zoom };
  const scaled = value => value * zoom;
  const labelBounds = inlineLabelId && sheet.layout.labels.find(label => label.partId === inlineLabelId)?.bounds;
  const inlineLabelPosition = labelBounds && (() => {
    const pane = scrollRef.current;
    const width = Math.min(192, pane.clientWidth);
    const x = scaled((labelBounds.min[0] + labelBounds.max[0]) / 2 - view.x);
    const y = scaled((labelBounds.min[1] + labelBounds.max[1]) / 2 - view.y);
    return {
      width, boxSizing: "border-box",
      left: Math.max(pane.scrollLeft, Math.min(x - width / 2, pane.scrollLeft + pane.clientWidth - width)),
      top: Math.max(pane.scrollTop, Math.min(y - 16, pane.scrollTop + pane.clientHeight - 64)),
    };
  })();
  const count = code => sheet.layout.issues.filter(issue => issue.code === code).length;
  const issues = [count("overlap") && `겹침 ${count("overlap")}`, count("routeFailed") && `배선 실패 ${count("routeFailed")}`]
    .filter(Boolean).join(" · ");
  const selection = selectedId && sheet.document.parts[selectedId];
  const wire = selectedCount === 1 ? selected.wires[0] : undefined;
  const selectedWires = new Set(selected.wires);
  const runReason = runBlockReason({ running, hasParts });
  // `start` answers before the first progress report; times arrive with `status`.
  const timed = Boolean(run && Number.isFinite(run.simulatedTime) && run.stopTime > 0);
  const progress = timed ? Math.min(1, run.simulatedTime / run.stopTime) : 0;
  const appliedStep = integrationStepText(run?.integrationStep);
  const runStatus = runReason?.label ? <ui.Status tone="warning" label={runReason.label} /> : !run ? null
    : run.state === "running" ? <ui.Status tone="progress" label={`실행 중 ${Math.round(progress * 100)}%`} />
      : run.state === "stopping" ? <ui.Status tone="progress" label="중지하는 중" />
        : run.state === "completed" ? <ui.Status tone="ok" label="실행 완료" />
          : run.state === "canceled" ? <ui.Status tone="neutral" label="중지됨" />
            : <ui.Status tone="error" label="실행 실패" />;

  const categories = libraryGroups(libraryCategories(sheet.layout, query), collapsedGroups, query);
  const searching = Boolean(query.trim());
  const allFolded = categories.every(group => !group.open && (group.subgroups ?? []).every(subgroup => !subgroup.open));
  const foldAllLabel = allFolded ? "모두 펼치기" : "모두 접기";
  function renderLibraryGroup(group, nested = false) {
    const Heading = nested ? "h5" : "h4";
    return <div key={group.id} ref={nested ? undefined : node => { groups.current[group.id] = node; }}
      style={styles.group} data-library-group={group.id}>
      <Heading style={{ ...styles.groupTitle, marginInlineStart: nested ? "var(--space-2)" : 0 }}>
        <button type="button" style={{ ...styles.groupToggle, cursor: searching ? "default" : "pointer" }}
          aria-expanded={group.open} aria-controls={`litzsim-library-${group.id}`} aria-disabled={searching || undefined}
          title={searching ? undefined : group.open ? `${group.label} 접기` : `${group.label} 펼치기`}
          onClick={() => {
            if (!searching) updatePanels(view => ({ collapsedGroups: toggleGroup(view.collapsedGroups, group.id) }));
          }}>
          <Icon name={group.open ? "unfolded" : "folded"} size={14} />
          <span>{group.label}</span>
          <span style={styles.groupCount} aria-label={`부품 ${group.parts.length}개`}>{group.parts.length}</span>
        </button>
      </Heading>
      {group.open && <div id={`litzsim-library-${group.id}`} style={group.subgroups ? undefined : styles.libraryGrid}>
        {group.subgroups ? group.subgroups.map(subgroup => renderLibraryGroup(subgroup, true)) : group.parts.map(part => <PartTile key={part.type} part={part}
          preview={previews[part.type]} style={styles.libraryTile} data-library={part.type}
          title={`${part.label} — 누르면 빈 자리에, 끌면 놓은 자리에 배치`}
          onPointerDown={event => onLibraryDown(part.type, event)} onPointerMove={onLibraryMove} onPointerUp={onLibraryUp}
          onClick={event => { if (event.detail === 0) place(part.type, freeSpot(sheet.layout, visibleCenter())); }} />)}
      </div>}
    </div>;
  }

  const libraryLabel = `부품 라이브러리 ${libraryOpen ? "접기" : "펼치기"} (${PANEL_SHORTCUTS.library})`;
  const revealLabel = `속성 패널 표시 (${PANEL_SHORTCUTS.properties})`;
  const quickParts = quickInsert ? libraryCategories(sheet.layout, quickInsert.query).flatMap(group => group.parts) : [];
  const quickWidth = Math.min(256, canvasSize[0]);
  const quickHeight = Math.min(240, canvasSize[1]);

  const selectionName = selection?.type === "label" ? `${selection.parameters.text} 라벨`
    : selection?.type === "ground" ? "GND" : selectedId;
  const hint = marquee ? `영역 선택 · 소자 ${selected.parts.length} · 도선 ${selected.wires.length}`
    : suggestion && !preview ? `연결 추천: ${suggestion.a} ↔ ${suggestion.b} · Enter 연결 · Esc 취소`
    : preview ? (suggestion ? `놓으면 ${suggestion.a} ↔ ${suggestion.b} 연결을 추천합니다` : "놓을 위치로 끌어 옮기세요")
      : wiring && wiring.mode !== "press" ? wireHint(wiring, aimedCheck)
        : wire ? `도선 선택 · ${wire.terminals.join(" – ")} · Delete / Backspace / 우클릭으로 삭제`
          : selectedCount > 1 ? `소자 ${selected.parts.length} · 도선 ${selected.wires.length} 선택 · Delete 삭제 · Esc 해제`
            : selection ? `${selectionName} 선택 · ${ROTATE_SHORTCUT} 회전 · F 좌우 반전 · Shift+F 상하 반전 · Delete 삭제 · 끌어서 이동`
              : "빈 곳 끌기 영역 선택 · 가운데 버튼 또는 Space+끌기 이동 · R 저항 · Ctrl+' 격자 보기 · Ctrl+Z 되돌리기";

  const menu = [
    { id: "rotate", label: `회전 (${ROTATE_SHORTCUT})`, icon: null, visible: Boolean(selection), disabled: busy, run: () => edit([{ op: "rotate", id: selectedId }]) },
    { id: "mirror-h", label: "좌우 반전 (F)", icon: null, visible: Boolean(selection), disabled: busy, run: () => edit([{ op: "mirror", id: selectedId, axis: "horizontal" }]) },
    { id: "mirror-v", label: "상하 반전 (Shift+F)", icon: null, visible: Boolean(selection), disabled: busy, run: () => edit([{ op: "mirror", id: selectedId, axis: "vertical" }]) },
    { id: "delete", label: wire ? "도선 삭제" : "삭제 (Delete)", icon: null, danger: true, visible: selectedCount > 0, disabled: busy, run: () => edit(deleteSelection(selected)) },
    { id: "grid", label: "격자 보기 (Ctrl+')", icon: <span aria-label={showGrid ? "켜짐" : "꺼짐"}>{showGrid ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowGrid(show => !show) },
    { id: "names", label: `이름 표시 (${NAME_VIEW_SHORTCUT})`, icon: <span aria-label={showNames ? "켜짐" : "꺼짐"}>{showNames ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowNames(show => !show) },
    { id: "recording", label: `기록 표시 (${RECORDING_VIEW_SHORTCUT})`, icon: <span aria-label={showRecording ? "켜짐" : "꺼짐"}>{showRecording ? "✓" : "□"}</span>, visible: !selectedCount, run: () => setShowRecording(show => !show) },
  ];

  const markActivity = () => reportActivity.current?.();
  return <ui.ScreenLayout fillHeight
    details={`${fileName(file)}${dirty ? " · 저장하지 않은 변경" : ""}`}
    status={runStatus}
    actions={<div onFocus={markActivity} onPointerDown={markActivity} onKeyDown={markActivity}
      style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-3)", minWidth: 0 }}>
      {circuitActions}
      <ui.Button disabled={busy || Boolean(pendingDisk)} onClick={save}>저장</ui.Button>
      <ui.Button disabled={busy || !history.length} title="Ctrl+Z" onClick={() => restoreEdit("undo")}>되돌리기</ui.Button>
      <ui.Button disabled={busy || !redoHistory.length} title="Ctrl+Y / Ctrl+Shift+Z" onClick={() => restoreEdit("redo")}>다시 실행</ui.Button>
      <ui.Button variant="default" disabled={busy || Boolean(pendingDisk) || Boolean(runReason)} title={runReason?.detail}
        aria-describedby={runReason ? "litzsim-run-reason" : undefined} onClick={startRun}>실행</ui.Button>
      <ui.Button disabled={!running || run.state === "stopping"} onClick={stopRun}>중지</ui.Button>
      <ui.Button title="파형 화면을 옆에 엽니다. 실행이 끝나면 그 화면이 새 결과로 바뀝니다. 탭 메뉴에서 새 창으로 옮길 수 있습니다."
        data-open-waveform="" onClick={showWaveform}>파형</ui.Button>
    </div>}>
    <ui.Notifications items={editorNotices(error, run, start)} />
    {diskProblem && <ui.Notice tone="error">{diskProblem}</ui.Notice>}
    {pendingDisk && <ui.Notice>
      <div role="status">디스크의 회로가 바뀌었습니다. 어느 버전을 사용할까요?</div>
      <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-2)" }}>
        <ui.Button disabled={busy} onClick={() => perform(() => refreshDisk({ reload: true }))}>다시 불러오기</ui.Button>
        <ui.Button disabled={busy} onClick={() => perform(() => {
          const current = latest.current.storage;
          if (current.pendingDisk === pendingDisk) {
            updateStorage({ ...current, disk: { ...pendingDisk, confirmOverwrite: true }, pendingDisk: null });
          }
        })}>내 변경 유지</ui.Button>
      </div>
    </ui.Notice>}
    <section ref={screenRoot} aria-label="LitzSim 회로 편집기" style={styles.body}
        onKeyDown={onKeyDown} onKeyUp={onKeyUp} onPaste={onPaste}>
        <div style={styles.frame}>
          <nav aria-label="부품 분류" style={styles.rail}>
            <button type="button" style={styles.railButton} aria-pressed={libraryOpen} aria-label={libraryLabel}
              title={libraryLabel} onClick={() => togglePanel("library")}>
              <Icon name="library" />
            </button>
            {CATEGORIES.map(group => <button key={group.id} type="button" style={styles.railButton} aria-label={group.label} title={group.label}
              onClick={() => showGroup(group.id)}><Icon name={group.id} /></button>)}
          </nav>
          {libraryOpen && <aside aria-label="부품 라이브러리" data-panel="library" style={styles.library}>
            <div style={styles.libraryHead}>
              <div style={{ flex: 1, minWidth: 0 }}>
                <ui.Input value={query} placeholder="부품 검색" aria-label="부품 검색" onChange={event => setQuery(event.target.value)} />
              </div>
              <button type="button" style={{ ...styles.iconButton, opacity: searching ? 0.4 : 1, cursor: searching ? "default" : "pointer" }}
                disabled={searching} aria-label={foldAllLabel} data-library-fold-all=""
                title={searching ? "검색 중에는 맞는 분류를 모두 펼쳐 보여 줍니다." : foldAllLabel}
                onClick={() => updatePanels(view => ({ collapsedGroups: toggleAllGroups(categories, view.collapsedGroups) }))}>
                <Icon name={allFolded ? "unfoldAll" : "foldAll"} size={16} />
              </button>
            </div>
            {categories.map(group => renderLibraryGroup(group))}
            {!categories.length && <span style={{ fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" }}>맞는 부품이 없습니다.</span>}
          </aside>}
          <div ref={stageRef} style={styles.stage}>
          <ui.ContextMenu actions={menu} trigger={
            <div ref={scrollRef} tabIndex={0} role="application" aria-label="회로도 편집 영역"
              style={{ ...styles.canvas, cursor: panning ? "grab" : undefined }}
              onPointerLeave={() => { pointer.current = null; setHoverSegment(null); }}>
              <div style={{ position: "relative", width: scaled(view.width), height: scaled(view.height) }}>
                <Schematic layout={sheet.layout} view={view} zoom={zoom} svgRef={svgRef} selectedIds={selected.parts} pendingPin={wiring?.source.pin}
                  hoverSegment={hoverSegment} selectedWires={selectedWires} showGrid={showGrid} showNames={showNames} marquee={marquee}
                  recordings={recordings} recordingHover={recordingHover} showRecording={showRecording}
                  preview={preview} ghost={ghost} suggestion={suggestion}
                  wiring={wiring?.mode === "press" ? null : wiring} verdict={aimedCheck && (aimedCheck.ok ? "ok" : "refused")} joined={aimedCheck?.ok ? aimedCheck : null}
                  onSegmentDown={onSegmentDown}
                  onSymbolDown={onSymbolDown} onPinDown={onPinDown}
                  onBackgroundDown={onBackgroundDown} onPointerStart={onPointerStart}
                  onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={onPointerCancel}
                  onClick={onSchematicClick} />
                {inlineLabelPosition && <InlineLabel key={inlineLabelId}
                  value={sheet.document.parts[inlineLabelId].parameters.text} position={inlineLabelPosition}
                  rename={value => editLabelText(inlineLabelId, value)} close={closeInlineLabel} />}
                {suggestion && !preview && <div style={{ ...styles.hint, left: scaled(suggestion.to[0] - view.x) + 12, top: scaled(suggestion.to[1] - view.y) + 12 }}>
                  <ui.Button size="sm" disabled={busy} onClick={() => acceptSuggestion()}>{`${suggestion.a} ↔ ${suggestion.b} 연결 (Enter)`}</ui.Button>
                </div>}
              </div>
            </div>} />
            {quickInsert && <div role="dialog" aria-label="빠른 소자 삽입" style={{
              ...styles.quickInsert, width: quickWidth, maxHeight: quickHeight,
              left: Math.max(0, Math.min(quickInsert.x, canvasSize[0] - quickWidth)),
              top: Math.max(0, Math.min(quickInsert.y, canvasSize[1] - quickHeight)),
            }} onKeyDown={onQuickInsertKey} onBlur={event => {
              if (!event.currentTarget.contains(event.relatedTarget)) setQuickInsert(null);
            }}>
              <input autoFocus aria-label="삽입할 소자 검색" placeholder="소자 검색" value={quickInsert.query}
                onChange={event => setQuickInsert(current => ({ ...current, query: event.target.value, index: 0 }))} />
              <div style={{ ...styles.libraryGrid, overflow: "auto" }}>
                {quickParts.map((part, index) => <PartTile key={part.type} part={part} preview={previews[part.type]}
                  tabIndex={-1} data-quick-index={index} aria-pressed={index === quickInsert.index}
                  style={{ cursor: "pointer", outline: index === quickInsert.index ? "2px solid var(--id-color-interaction)" : undefined,
                    outlineOffset: -2 }} onMouseDown={event => event.preventDefault()} onClick={() => insertQuickPart(part)} />)}
              </div>
              {!quickParts.length && <span role="status">검색 결과 없음</span>}
            </div>}
            {!propertiesOpen && <button type="button" style={styles.reveal} aria-label={revealLabel} title={revealLabel}
              data-properties-show="" onClick={() => togglePanel("properties")}>
              <Icon name="properties" size={16} />
              <span>{selection ? `${selectionName} 속성` : "속성"}</span>
            </button>}
            <div role="toolbar" aria-label="확대" style={styles.zoom}>
              <ui.Button size="sm" variant="ghost" aria-label="축소" title="축소 (-)" onClick={() => zoomCenter(1 / ZOOM.step)}>−</ui.Button>
              <span style={styles.zoomValue} data-zoom={zoom}>{`${Math.round(zoom * 100)}%`}</span>
              <ui.Button size="sm" variant="ghost" aria-label="확대" title="확대 (+)" onClick={() => zoomCenter(ZOOM.step)}>+</ui.Button>
              <ui.Button size="sm" variant="ghost" title="전체 보기 (Home, Ctrl+0)" onClick={fitAll}>전체 보기</ui.Button>
            </div>
          </div>
          {propertiesOpen && <aside aria-label="속성" data-panel="properties" style={styles.panel}>
            <Properties key={file} ui={ui} sheet={sheet} selectedId={selectedId} busy={busy} edit={edit} rename={rename}
              recordingProps={{
                recordings, setHover: setRecordingHover,
                stopRecording: (id, quantity) => {
                  setRecordingHover(null);
                  scrollRef.current.focus({ preventScroll: true });
                  edit([{ op: "setRecording", id, quantity, enabled: false }]);
                },
              }}
              onHide={() => togglePanel("properties")}
              selectPart={id => setSelected({ ...EMPTY_SELECTION, parts: [id] })}
              jumpToPart={(id, { focusCanvas = false } = {}) => {
                const symbol = sheet.layout.symbols.find(item => item.id === id);
                if (!symbol) return;
                const pane = scrollRef.current;
                setSelected({ ...EMPTY_SELECTION, parts: [id] });
                if (focusCanvas) pane.focus({ preventScroll: true });
                zoomTo(zoom, symbol.center, [pane.clientWidth / 2, pane.clientHeight / 2]);
              }}
              editSumParameter={editSumParameter} editArrayParameter={editArrayParameter} editDraft={editDraft}
              editLabelText={editLabelText} adapter={adapter} />
          </aside>}
        </div>
        <footer style={styles.status} aria-live="polite">
          <span data-hint="">{hint}</span>
          {appliedStep && <span style={{ overflowWrap: "anywhere" }}>{appliedStep}</span>}
          <span style={{ display: "flex", alignItems: "center", gap: "var(--space-2)" }}>
            {issues && <span style={{ color: "var(--id-color-warning)" }}>{issues}</span>}
            {running && <span style={{ width: "8rem" }}><ui.Progress value={timed ? progress : undefined} label="해석 진행" /></span>}
            {running && timed && <span>{`${formatTime(run.simulatedTime)} / ${formatTime(run.stopTime)}`}</span>}
            {runReason && <span id="litzsim-run-reason" style={{ overflowWrap: "anywhere" }}>{runReason.detail}</span>}
          </span>
        </footer>
    </section>
  </ui.ScreenLayout>;
}
