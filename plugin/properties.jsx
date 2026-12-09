import React from "react";
import {
  DUTY_UPDATE_LABELS, PARAMETERS, RECORDING_LABELS, ROTATE_SHORTCUT, formatSI, parseSI, partLabel, scalarInput,
  sinePeakFromInput, sineRmsFromPeak,
} from "./parts.js";
import {
  PANEL_SHORTCUTS, arrayText, clockProperty, expressionProblem, inheritedClockText, sourcePreviewRequest,
} from "./rules.js";
import { clockFields, parameterFields, setParameter } from "./value-fields.js";
import { isComposing, keepValueDraft, partFieldOwner } from "./field-edits.js";
import { SourcePreview, useEditPreview } from "./source-preview.jsx";
import { TransferFunctionSummary } from "./transfer-function-panel.jsx";
import { useFieldCommit, usePartValueDraft } from "./field-commit.jsx";
import { ExtractForm, ExtractVariable, extractLabel, extractionField, useExtractionSuggestion } from "./extract-variable.jsx";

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
  measurements: "M3 12h4l3-7 4 14 3-7h4",
  variables: "M3 5h18v14H3zM3 10h18M3 15h18M10 5v14",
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

function useValueDraft({ shown, document, owner, restoreVersion, editValue, operations, confirmedValue = shown, batch }) {
  const [draft, setDraft] = React.useState(null);
  const [feedback, setFeedback] = React.useState(null);
  const field = React.useRef({ draft: null, applied: null });
  const fieldCommit = useFieldCommit();
  const confirmed = React.useRef({ owner, value: confirmedValue, restoreVersion });
  function change(text) {
    field.current.draft = text === null ? null : { text };
    setDraft(field.current.draft);
    setFeedback(null);
    fieldCommit.clear();
  }
  React.useLayoutEffect(() => {
    const previous = confirmed.current;
    const current = { owner, value: confirmedValue, restoreVersion };
    confirmed.current = current;
    // A reused panel field gets a new owner. Work already queued retains its original draft record.
    if (previous.owner !== owner) field.current = { draft: null, applied: null };
    if (!keepValueDraft(previous, current, field.current.applied === document)) change(null);
  }, [confirmedValue, owner, restoreVersion, document]);

  function submit() {
    const source = field.current;
    const requested = source.draft;
    if (!requested) return;
    return fieldCommit.run(async () => {
      // Target validation can fail before the edit reads the draft.
      let submitted = requested;
      const result = await editValue((values, id) => {
        submitted = source.draft;
        return submitted ? operations(submitted.text, values, id) : [];
      }, document => { source.applied = document; });
      if (submitted && source.draft === submitted) {
        if (!result?.problem) source.draft = null;
        if (field.current === source) {
          setDraft(source.draft);
          setFeedback(result);
        }
      }
      return !result?.problem;
    });
  }
  const failure = feedback?.problem;
  const problem = failure ? expressionProblem(failure) : null;
  const target = batch && failure?.targetId;
  return {
    draft: draft?.text ?? shown, change, submit, hasDraft: () => field.current.draft !== null,
    problem: target && !problem.includes(target) ? `${target}: ${problem}` : problem,
    notice: feedback?.notices?.join(" "),
  };
}

function NumberField({ ui, owner, fieldOwner = owner, restoreVersion, name, text, unit, value, placeholder, disabled,
  editValue, document, read = values => values[name], operations, format = formatSI, toParameter = Number,
  context, resolved, extraction, formulaRms = false, textExpression = false, scalar = Boolean(context), confirmedValue, batch,
  invalidMessage = "숫자 또는 4.7k, 10u 같은 값을 입력하세요." }) {
  const display = value => typeof value === "string" ? value : value === undefined ? "" : format(value);
  const shown = display(value);
  const parse = text => textExpression ? text : scalar ? scalarInput(text) : parseSI(text);
  const convert = value => typeof value === "string" ? value : toParameter(value);
  const submission = useValueDraft({ shown, document, owner: fieldOwner, restoreVersion, editValue, confirmedValue, batch,
    operations: (text, values, id) => {
      if ((batch && !text.trim()) || text === display(read(values))) return [];
      const parameter = convert(parse(text));
      if (!text.trim() || (typeof parameter !== "string" && !Number.isFinite(parameter))) throw Error(invalidMessage);
      return operations(parameter, values, id);
    } });
  const { draft, problem } = submission;
  const input = React.useRef(null);
  const next = parse(draft);
  const parameter = convert(next);
  const ops = [{ op: "setParameter", id: owner, key: name, value: parameter }];
  const preview = useEditPreview(context, draft !== shown && draft.trim() && parameter !== undefined ? ops : null);
  const error = problem ?? (preview?.error && expressionProblem(preview.error));
  const evaluated = preview?.response?.resolvedParameters[owner]?.[name]
    ?? (draft === shown ? resolved : undefined);
  const compact = React.useContext(CompactValues);
  const result = typeof next === "string" && Number.isFinite(evaluated) ? formatSI(evaluated) : null;
  const rms = formulaRms && result ? formatSI(sineRmsFromPeak(evaluated)) : null;
  const resultText = result && `계산 결과 ${result}${unit ? ` ${unit}` : ""}${rms ? ` · RMS ${rms} V` : ""}`;
  const suffix = compact && result && result !== draft.trim().replace(/\s+/g, "")
    ? `= ${result}${rms ? ` · RMS ${rms}` : ""}` : null;
  const label = `${text}${unit ? ` (${unit})` : ""}`;
  return <ValueFieldNumber key={fieldOwner} {...{ ui, name, label, shown, compact, suffix, resultText,
    error, input, extraction, submission, disabled, placeholder }} />;
}

function ValueFieldNumber({ ui, name, label, shown, compact, suffix, resultText,
  error: valueError, input, extraction, submission, disabled, placeholder }) {
  const { draft, change, submit } = submission;
  const extract = React.useContext(ExtractVariable);
  const [open, setOpen] = React.useState(false);
  const [armed, setArmed] = React.useState(false);
  const suggestion = useExtractionSuggestion(extract, extraction, draft, shown);
  const button = extraction && ["a", "a-hover", "a-suggest"].includes(extract?.mode);
  React.useEffect(() => { setOpen(false); setArmed(false); }, [extract?.mode, shown]);
  const normalSubmit = () => suggestion.pauseBlur ? undefined : submit();
  usePartValueDraft(input, { ...submission, submit: normalSubmit, hasDraft: () => !suggestion.pauseBlur && submission.hasDraft() });
  const error = suggestion.offer || suggestion.checking ? null : valueError;
  const close = () => { setOpen(false); input.current?.focus({ preventScroll: true }); };
  const action = button && <ui.Button type="button" variant="ghost" size="sm" data-extract-button=""
    aria-label={extractLabel} title={extractLabel} aria-expanded={open} disabled={disabled}
    onClick={() => open ? close() : setOpen(true)}>ƒx</ui.Button>;
  return <ValueField text={label} suffix={suffix} action={action} number hover={extract?.mode === "a-hover"}
    below={(error || (!compact && resultText) || open || suggestion.offer) && <>
    {!compact && resultText && <span style={formulaMuted}>{resultText}</span>}
    {error && <FormulaProblem message={error} />}
    {button && open && <ExtractForm ui={ui} fields={[extraction]} extraction={extract} close={close} />}
    {suggestion.offer && (suggestion.message ? <FormulaProblem message={suggestion.message} />
      : <ui.Button type="button" variant="ghost" size="sm" data-extract-offer="" disabled={suggestion.pending}
          style={{ whiteSpace: "normal", justifyContent: "start", textAlign: "start", height: "auto", paddingInline: "var(--space-1)" }}
          onClick={() => suggestion.submit(() => change(null))}>{suggestion.text}</ui.Button>)}
  </>}>
    <ui.Input ref={input} value={draft} disabled={disabled} aria-label={label} aria-invalid={!!error} data-parameter={name}
      compact={compact || undefined} size={compact ? 1 : undefined} title={compact && resultText || undefined}
      data-circuit-draft={draft !== shown || undefined}
      placeholder={placeholder} onChange={event => { change(event.target.value); setArmed(false); suggestion.reset(); }} onBlur={normalSubmit}
      onKeyDown={event => {
        if (event.key === "Enter" && !isComposing(event)) {
          event.preventDefault();
          if (suggestion.offer || suggestion.checking) {
            event.stopPropagation();
            if (armed && suggestion.offer && !suggestion.message) void suggestion.submit(() => change(null));
            else setArmed(true);
          } else submit();
        }
        if (event.key === "Escape" && !compact) change(null);
      }} />
  </ValueField>;
}

const formulaMuted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)", overflowWrap: "anywhere" };

const CompactValues = React.createContext(false);
const rowStyles = {
  grid: { display: "grid", gridTemplateColumns: "max-content minmax(8rem, max-content)",
    columnGap: "var(--space-2)", rowGap: "var(--space-1)", alignItems: "center", fontSize: "var(--font-size-sm)" },
  row: { display: "grid", gridColumn: "1 / -1", gridTemplateColumns: "subgrid", alignItems: "center", rowGap: "var(--space-1)" },
  name: { overflowWrap: "anywhere" },
  control: { display: "flex", alignItems: "center", gap: "var(--space-1)", minWidth: 0 },
  below: { gridColumn: 2, display: "grid", width: 0, minWidth: "100%", overflowWrap: "anywhere" },
};

function FieldGroup({ children }) {
  return React.useContext(CompactValues) ? children : <div style={styles.group}>{children}</div>;
}

function CompactValueGrid({ children }) {
  const grid = React.useRef(null);
  const [labelWidth, setLabelWidth] = React.useState(null);
  React.useLayoutEffect(() => {
    const element = grid.current;
    // Keep the input column aligned when a clock mode adds or removes label rows.
    const observer = new ResizeObserver(() => {
      if (!element.getBoundingClientRect().width) return;
      const firstTrack = Number.parseFloat(getComputedStyle(element).gridTemplateColumns);
      if (!Number.isFinite(firstTrack) || firstTrack <= 0) return;
      setLabelWidth(firstTrack);
      observer.disconnect();
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return <div ref={grid} style={{ ...rowStyles.grid, gridTemplateColumns: labelWidth === null
    ? rowStyles.grid.gridTemplateColumns : `${labelWidth}px minmax(8rem, max-content)` }}>{children}</div>;
}

function ValueField({ text, children, suffix, below, action, hover, number }) {
  const compact = React.useContext(CompactValues);
  if (number) return <div style={compact ? rowStyles.row : styles.field} data-extract-hover={hover || undefined}>
    <span style={compact ? rowStyles.name : undefined}>{text}</span>
    {compact || action ? <div style={rowStyles.control}>
      {children}
      {suffix && <span style={{ ...formulaMuted, flex: "none", whiteSpace: "nowrap" }} aria-hidden="true">{suffix}</span>}
      {action}
    </div> : children}
    {below && <div style={compact ? rowStyles.below : undefined}>{below}</div>}
  </div>;
  if (!compact) return <label style={styles.field}><span>{text}</span>{children}{below}</label>;
  return <label style={rowStyles.row}>
    <span style={rowStyles.name}>{text}</span>
    <span style={rowStyles.control}>
      {children}
      {suffix && <span style={{ ...formulaMuted, flex: "none", whiteSpace: "nowrap" }} aria-hidden="true">{suffix}</span>}
    </span>
    {below && <span style={rowStyles.below}>{below}</span>}
  </label>;
}

function ValueSelect({ ui, label, value, scope, read, operations, ...props }) {
  const compact = React.useContext(CompactValues);
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown: value,
    operations: (next, current, id) => next === read(current) ? [] : operations(next, current, id) });
  usePartValueDraft(input, submission);
  const { draft, problem, change, submit } = submission;
  const control = <ui.Select label={label} value={problem ? value : draft} {...props} compact={compact || undefined}
    hideLabel={compact || undefined} onValueChange={next => { change(next); submit(); }} />;
  const error = problem && <FormulaProblem message={problem} />;
  if (!compact) return <>{control}{error}</>;
  return <div style={rowStyles.row}>
    <span style={rowStyles.name} aria-hidden="true">{label}</span>
    <span ref={input} data-value-invalid={problem ? "" : undefined}>{control}</span>
    {error && <span style={rowStyles.below}>{error}</span>}
  </div>;
}

function FormulaProblem({ message }) {
  return <span role="alert" style={{ ...formulaMuted, color: "var(--id-color-danger)" }}>{message}</span>;
}

/** Enter or blur commits the text. Esc restores the accepted value. */
function NameField({ ui, id, disabled, onRename, labelText }) {
  const value = labelText ?? id;
  const [draft, setDraft] = React.useState(value);
  const [problem, setProblem] = React.useState(null);
  const owner = React.useRef(id);
  const fieldCommit = useFieldCommit();
  React.useEffect(() => { owner.current = id; setDraft(value); setProblem(null); fieldCommit.clear(); }, [id, value]);
  function commit() {
    if (draft === value) return;
    return fieldCommit.run(async () => {
      const reason = await onRename(id, draft);
      if (owner.current === id) setProblem(reason);
      return !reason;
    });
  }
  return <label style={styles.field}>
    <span>{labelText === undefined ? "이름" : "라벨"}</span>
    <ui.Input value={draft} disabled={disabled} aria-invalid={problem ? true : undefined}
      data-circuit-draft={draft !== value || undefined}
      data-name={labelText === undefined ? id : undefined} data-parameter={labelText === undefined ? undefined : "text"}
      spellCheck={false} autoComplete="off" onChange={event => {
        setDraft(event.target.value); setProblem(null); fieldCommit.clear();
      }} onBlur={commit}
      onKeyDown={event => {
        if (event.key === "Enter") { event.preventDefault(); commit(); }
        if (event.key === "Escape") { setDraft(value); setProblem(null); fieldCommit.clear(); }
      }} />
    {problem && <span role="alert" style={{ color: "var(--id-color-danger)", fontSize: "var(--font-size-xs)" }}>{problem}</span>}
  </label>;
}

const SIMULATION = [
  ["timeStep_s", "해석 간격", "s"],
  ["stopTime_s", "종료 시각", "s"],
  ["outputStep_s", "저장 간격", "s", "모든 스텝"],
];

function ParameterField({ ui, field, scope, disabled, context, resolved, extraction }) {
  const { name, label, unit, value, read, operations, options, scalar, textExpression, mixed, confirmedValue,
    toParameter, invalidMessage = name === "expression" ? "수식을 입력하세요." : undefined } = field;
  const placeholder = mixed ? "여러 값" : undefined;
  if (options) return <ValueSelect ui={ui} scope={{ ...scope, confirmedValue }} label={label}
    value={mixed ? "" : value} options={options} placeholder={placeholder} disabled={disabled} read={read} operations={operations} />;
  return <NumberField {...scope} ui={ui} name={name} text={label} unit={unit} value={value}
    confirmedValue={confirmedValue} placeholder={placeholder} disabled={disabled} read={read} operations={operations}
    scalar={scalar} textExpression={textExpression} context={context} resolved={resolved} extraction={extraction}
    format={field.match && !unit ? String : formatSI}
    toParameter={toParameter} invalidMessage={invalidMessage} />;
}

function ClockProperties({ ui, property, scope, disabled }) {
  const { clock, inherited } = property;
  const compact = React.useContext(CompactValues);
  const [timing, ...details] = clockFields(property);
  return <>
    <ParameterField ui={ui} field={timing} scope={scope} disabled={disabled} />
    {!clock && inherited && <span style={{ ...styles.field, ...(compact && rowStyles.below), color: inherited.state === "conflict"
      ? "var(--id-color-warning)" : "var(--id-color-text-muted)" }}>
      {inheritedClockText(inherited)}
    </span>}
    {details.map(field => <ParameterField key={field.name} ui={ui} field={field} scope={scope} disabled={disabled} />)}
  </>;
}

function SumProperties({ ui, fields, scope, disabled }) {
  const inputField = fields.find(field => field.name === "inputs");
  const shape = fields.find(field => field.name === "iconShape");
  const inputs = inputField.value;
  const input = React.useRef(null);
  const compact = React.useContext(CompactValues);
  const submission = useValueDraft({ ...scope, shown: inputs, operations: inputField.operations });
  const { draft, change, submit, problem } = submission;
  usePartValueDraft(input, submission);
  return <>
    <ValueField text={inputField.label} below={problem && <FormulaProblem message={problem} />}>
      <ui.Input ref={input} compact={compact || undefined} size={compact ? 1 : undefined} data-parameter="inputs" value={draft} disabled={disabled} aria-invalid={!!problem}
        data-circuit-draft={draft !== inputs || undefined}
        onChange={event => change(event.target.value)} onBlur={submit} onKeyDown={event => {
          if (event.key === "Enter" && !isComposing(event)) { event.preventDefault(); submit(); }
          if (event.key === "Escape" && !compact) change(null);
        }} />
    </ValueField>
    <ParameterField ui={ui} scope={scope} field={shape} disabled={disabled} />
  </>;
}

/** The core parses coefficient text and reports any accompanying changes. */
function ArrayField({ ui, name, value, scope, disabled }) {
  const shown = arrayText(value);
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown, operations: (text, values, id) =>
    text === arrayText(values[name]) ? [] : setParameter(id, name, text, values) });
  const { draft, change, submit, problem, notice } = submission;
  usePartValueDraft(input, submission);
  const [text] = PARAMETERS[name] ?? [name];
  const compact = React.useContext(CompactValues);
  return <ValueField text={text} below={(problem || notice) && <>
    {problem && <FormulaProblem message={problem} />}
    {notice && <span role="status" style={{ color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" }}>{notice}</span>}
  </>}>
    <ui.Input ref={input} compact={compact || undefined} size={compact ? 1 : undefined} data-parameter={name} value={draft} disabled={disabled} aria-invalid={!!problem}
      data-circuit-draft={draft !== shown || undefined}
      onChange={event => change(event.target.value)} onBlur={submit} onKeyDown={event => {
        if (event.key === "Enter" && !isComposing(event)) { event.preventDefault(); submit(); }
        if (event.key === "Escape" && !compact) change(null);
      }} />
  </ValueField>;
}

export function hasPartValues(sheet, id) {
  const part = sheet?.document.parts[id];
  if (!part) return false;
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === id);
  return Object.keys(part.parameters).length > 0 || Boolean(symbol?.arrays?.length || clockProperty(part, symbol));
}

export function PartValueFields({ ui, sheet, selectedId, history, restoreVersion, busy, editValue, adapter, compact }) {
  const extraction = React.useContext(ExtractVariable);
  const part = sheet.document.parts[selectedId];
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === selectedId);
  const context = { adapter, document: sheet.document, revision: sheet.revision };
  const clock = clockProperty(part, symbol, sheet.layout.inheritedClocks?.[selectedId]);
  const arrays = symbol?.arrays ?? [];
  const fieldOwner = partFieldOwner(selectedId, history);
  const scope = { document: sheet.document, owner: fieldOwner, restoreVersion,
    editValue: (operations, onApplied) => editValue(selectedId, operations, onApplied) };
  const arrayField = name => <ArrayField key={`${fieldOwner}:${name}`} ui={ui} name={name}
    value={part.parameters[name]} scope={scope} disabled={busy} />;
  const parameters = parameterFields(part, symbol);
  const resolved = sheet.layout.resolvedParameters[selectedId] ?? {};
  const sineAmplitudeField = (isRms, { value: peak, toParameter, invalidMessage }) => <NumberField {...scope} ui={ui} owner={selectedId} fieldOwner={fieldOwner}
    restoreVersion={restoreVersion} name={isRms ? "amplitude_RMS" : "amplitude_V"}
    text={isRms ? "실효값 (RMS)" : PARAMETERS.amplitude_V[0]} unit="V"
    value={isRms ? sineRmsFromPeak(peak) : peak} disabled={busy}
    context={isRms ? undefined : context} resolved={resolved.amplitude_V} formulaRms={!isRms}
    toParameter={isRms ? value => sinePeakFromInput(value, true) : toParameter}
    invalidMessage={invalidMessage}
    read={values => isRms ? sineRmsFromPeak(values.amplitude_V) : values.amplitude_V}
    operations={(next, values, id) => setParameter(id, "amplitude_V", next, values)} />;
  const values = <>
    {parameters.length + arrays.length > 0 && <FieldGroup>
      {!compact && <h4 style={{ margin: 0 }}>값</h4>}
      {arrays.map(arrayField)}
      {part.type === "sum" ? <SumProperties key={fieldOwner} ui={ui} fields={parameters} scope={scope} disabled={busy} />
        : parameters.map(field => part.type === "sine" && field.name === "amplitude_V"
          ? <React.Fragment key={field.name}>
            {sineAmplitudeField(false, field)}
            {typeof field.value === "number" && sineAmplitudeField(true, field)}
          </React.Fragment>
          : <ParameterField key={field.name} ui={ui} field={field} scope={{ ...scope, owner: selectedId, fieldOwner }}
            disabled={busy} context={context} resolved={resolved[field.name]}
            extraction={extraction && extractionField(sheet, [selectedId], field)} />)}
    </FieldGroup>}
    {clock && <FieldGroup>
      <ClockProperties key={fieldOwner} ui={ui} property={clock} scope={scope} disabled={busy} />
    </FieldGroup>}
  </>;
  return <CompactValues.Provider value={Boolean(compact)}>
    {compact ? <CompactValueGrid>{values}</CompactValueGrid> : values}
  </CompactValues.Provider>;
}

function CommonValueFields({ ui, sheet, common, history, restoreVersion, busy, editValue }) {
  const extraction = React.useContext(ExtractVariable);
  const { ids, fields } = common;
  const owner = JSON.stringify(ids.map(id => partFieldOwner(id, history)));
  const scope = {
    document: sheet.document, owner, restoreVersion, batch: true,
    editValue: (operations, onApplied) => editValue(ids, operations, onApplied),
  };
  return <FieldGroup>
    <h4 style={{ margin: 0 }}>값</h4>
    {fields.map(field => <ParameterField key={field.key} ui={ui} field={field} scope={scope} disabled={busy}
      extraction={extraction && extractionField(sheet, ids, field)} />)}
  </FieldGroup>;
}

export function Properties({ ui, sheet, selectedId, history, restoreVersion, selectionSummary, common, busy, selectPart, edit, rename, editLabelText, editValue, openTransferEdit, adapter, onHide }) {
  const hideLabel = `속성 패널 숨기기 (${PANEL_SHORTCUTS.properties})`;
  const head = title => <div style={styles.panelHead}>
    <h3 style={{ margin: 0, minWidth: 0, overflowWrap: "anywhere" }}>{title}</h3>
    <button type="button" style={styles.iconButton} aria-label={hideLabel} title={hideLabel} data-properties-hide=""
      onClick={onHide}><Icon name="hide" size={16} /></button>
  </div>;
  if (selectionSummary) return <>
    {head(selectionSummary.title)}<span>{selectionSummary.detail}</span>
    {common && <CommonValueFields {...{ ui, sheet, common, history, restoreVersion, busy, editValue }} />}
  </>;
  const part = selectedId && sheet.document.parts[selectedId];
  const pins = Object.entries(sheet.layout.pins);
  if (!part) {
    const missing = pins.filter(([, pin]) => pin.netId === null).map(([id]) => id);
    const unpairedLabels = sheet.layout.labelWarnings ?? [];
    const { simulation } = sheet.document;
    return <>
      {head("회로 설정")}
      <div style={styles.group}>
        <div style={styles.fact}><span>소자</span><span>{Object.keys(sheet.document.parts).length}</span></div>
        <div style={styles.fact}><span>네트</span><span>{Object.keys(sheet.document.nets).length}</span></div>
      </div>
      <div style={styles.group}>
        <h4 style={{ margin: 0 }}>해석 설정</h4>
        {SIMULATION.map(([name, text, unit, placeholder]) => <NumberField key={name} ui={ui} owner="simulation"
          restoreVersion={restoreVersion} name={name} text={text} unit={unit} placeholder={placeholder} value={simulation[name]} disabled={busy}
          document={sheet.document} editValue={(operations, onApplied) => editValue(undefined, operations, onApplied)}
          operations={(value, current) => Object.is(current[name], value) ? [] : [{ op: "setSimulation", key: name, value }]} />)}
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
    </>;
  }
  const own = pins.filter(([, pin]) => pin.partId === selectedId);
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === selectedId);
  const recordable = symbol?.recordable ?? [];
  const dutyUpdate = DUTY_UPDATE_LABELS[symbol?.dutyUpdateTiming];
  const preview = sourcePreviewRequest(sheet.document, selectedId);
  const labelCount = sheet.layout.labelCounts?.[selectedId];
  const transfer = part.type === "transferFunction";
  return <>
    {head(partLabel(part.type))}
    {transfer && <TransferFunctionSummary ui={ui} display={sheet.layout.transferFunctions[selectedId]} disabled={busy}
      onEdit={() => openTransferEdit(selectedId)} />}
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
    {part.type !== "label" && !transfer && <PartValueFields ui={ui} sheet={sheet} selectedId={selectedId}
      history={history} restoreVersion={restoreVersion} busy={busy} editValue={editValue} adapter={adapter} />}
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
