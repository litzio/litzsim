import React from "react";
import {
  DUTY_UPDATE_LABELS, INTERVAL_LABELS, PARAMETER_LABELS, RECORDING_LABELS, ROTATE_SHORTCUT, formatSI, parseSI, partLabel, scalarInput,
  sinePeakFromInput, sineRmsFromPeak,
} from "./parts.js";
import {
  PANEL_SHORTCUTS, PART_STATE_LABELS, arrayText, clockProperty, expressionProblem, inheritedClockText, intervalResult, settingInput, stepAction, settingProblem, sourcePreviewRequest, stepBasisLabel, stepLimitText,
} from "./rules.js";
import { blockClockFields, clockFollowers } from "./clock-inputs.js";
import { clockFields, setParameter, shownFields, valueParameters } from "./value-fields.js";
import { clearedValue, fieldKeys, valueDraft, partFieldOwner, PORT_TYPES } from "./field-edits.js";
import { SourcePreview, useEditPreview } from "./source-preview.jsx";
import { ownEntry, scopedRequest } from "./subcircuits.js";
import { TransferFunctionSummary } from "./transfer-function-panel.jsx";
import { RefusedDrafts, useFieldCommit, usePartValueDraft } from "./field-commit.jsx";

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
  ac: "M3 3v16a2 2 0 0 0 2 2h16M19 9l-5 5-4-4-3 3",
  sweep: "M2 5h5m4 0h11M9 2v6M2 12h12m4 0h4M16 9v6M2 19h4m4 0h12M8 16v6",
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
  help: "M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3M12 17h.01",
  hide: "M6 6l6 6-6 6M13 6l6 6-6 6",
  search: "M21 21l-4.34-4.34M11 3a8 8 0 1 0 0 16a8 8 0 1 0 0-16",
};

export const Icon = ({ name, size = 18 }) => <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={ICONS[name]} /></svg>;

/** `owners` are the parts the value belongs to, none for a circuit setting. `label` names it when a run stops here. */
function useValueDraft({ shown, document, owner, owners, name, label, confirm, restoreVersion, variableRename, editValue, operations, confirmedValue = shown, batch }) {
  const fieldCommit = useFieldCommit();
  const refused = React.useContext(RefusedDrafts);
  const info = { owners, name, label, confirm };
  const [field] = React.useState(() => valueDraft({ owner, info, value: confirmedValue, restoreVersion }, fieldCommit,
    (draft, feedback) => {
      setDraft(draft);
      setFeedback(feedback);
    }, refused));
  const [draft, setDraft] = React.useState(field.initial.draft);
  const [feedback, setFeedback] = React.useState(field.initial.feedback);
  const { change, hasDraft } = field;
  const submit = () => field.submit(editValue, operations);
  React.useLayoutEffect(() => {
    field.sync({ owner, info, value: confirmedValue, restoreVersion, variableRename }, document);
  }, [confirmedValue, owner, restoreVersion, document, variableRename]);
  const compact = React.useContext(CompactValues);
  const failure = feedback?.problem;
  const problem = failure ? (owners ? expressionProblem : settingProblem)(failure) : null;
  const target = batch && failure?.targetId;
  return {
    onKeyDown: fieldKeys(submit, compact ? undefined : () => change(null)),
    draft: draft?.text ?? shown, change, submit, hasDraft, blank: Boolean(failure?.blank),
    problem: target && !problem.includes(target) ? `${target}: ${problem}` : problem,
    notice: feedback?.notices?.join(" "),
  };
}

function NumberField({ ui, owner, fieldOwner = owner, restoreVersion, variableRename, name, text, unit, value, placeholder, disabled,
  editValue, document, owners, read = values => values[name], confirm = ([{ values }]) => JSON.stringify(read(values)),
  operations, previewOperations, format = formatSI, toParameter = Number, clearing = {}, defaultText,
  context, resolved, simulation, guidance, formulaRms = false, textExpression = false, scalar = Boolean(context), confirmedValue, batch,
  invalidMessage = "숫자 또는 4.7k, 10u 같은 값을 입력하세요." }) {
  const display = value => typeof value === "string" ? value : value === undefined ? "" : format(value);
  const shown = display(value);
  const parse = text => simulation ? settingInput(name, text) : textExpression ? text : scalar ? scalarInput(text) : parseSI(text);
  const convert = value => typeof value === "string" ? value : toParameter(value);
  const submission = useValueDraft({ shown, document, owner: fieldOwner, owners, name, label: text, confirm,
    restoreVersion, variableRename, editValue, confirmedValue, batch,
    operations: (text, values, id, given) => {
      if (given !== undefined) return operations(given, values, id);
      const current = display(read(values));
      // An empty field that started empty shows a default or several values. Leave them alone.
      if (text === current || (!text.trim() && !current)) return [];
      if (!text.trim()) return operations(clearedValue(clearing), values, id);
      const parameter = convert(parse(text));
      if (typeof parameter !== "string" && !Number.isFinite(parameter)) throw Error(invalidMessage);
      return operations(parameter, values, id);
    } });
  const { draft, problem, change, submit } = submission;
  const input = React.useRef(null);
  usePartValueDraft(input, submission);
  const next = parse(draft);
  const parameter = convert(next);
  const ops = () => previewOperations ? previewOperations(parameter) : [{ op: "setParameter", id: owner, key: name, value: parameter }];
  const canPreview = simulation ? typeof parameter === "string" : parameter !== undefined;
  const preview = useEditPreview(context, draft !== shown && draft.trim() && canPreview ? ops() : null);
  const error = problem ?? (preview?.error && (simulation ? settingProblem : expressionProblem)(preview.error));
  const evaluated = (preview?.response && read(ownEntry(preview.response.resolvedParameters, owner) ?? {}))
    ?? (draft === shown ? resolved : undefined);
  const compact = React.useContext(CompactValues);
  // An empty draft has no formula of its own; a block default shows in the placeholder.
  const result = typeof next === "string" && next.trim() && Number.isFinite(evaluated) ? formatSI(evaluated) : null;
  const rms = formulaRms && result ? formatSI(sineRmsFromPeak(evaluated)) : null;
  const unitSuffix = unit ? ` ${unit}` : "";
  const resultText = simulation
    ? !error && intervalResult(name, draft === shown ? value : next, draft === shown ? simulation : preview?.response?.resolvedSimulation)
    : result && `계산 결과 ${result}${unitSuffix}${rms ? ` · RMS ${rms}${unitSuffix}` : ""}`;
  const suffix = compact && result && result !== draft.trim().replace(/\s+/g, "")
    ? `= ${result}${rms ? ` · RMS ${rms}` : ""}` : null;
  const field = <ValueField text={<>{text}{unit && ` (${unit})`}</>} suffix={suffix} below={(error || (!compact && resultText)) && <>
    {!compact && resultText && <span style={formulaMuted}>{resultText}</span>}
    {error && <FormulaProblem message={error} />}
    <DefaultButton ui={ui} submission={submission} input={input} value={clearing.default} text={defaultText ?? display(clearing.default)} />
  </>}>
    <ui.Input ref={input} value={draft} disabled={disabled} aria-invalid={!!error} data-parameter={name}
      compact={compact || undefined} size={compact ? 1 : undefined} title={compact && resultText || undefined}
      data-circuit-draft={draft !== shown || undefined}
      placeholder={placeholder} onChange={event => change(event.target.value)} onBlur={submit}
      onKeyDown={submission.onKeyDown} />
  </ValueField>;
  return guidance ? <>{field}{!error && draft === shown && guidance}</> : field;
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

function ValueField({ text, children, suffix, below }) {
  const compact = React.useContext(CompactValues);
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

/** Offers the part's default after clearing a value that is not filled in by itself. */
function DefaultButton({ ui, submission: { blank, draft, change, submit }, input, value, text }) {
  if (!blank || draft.trim() || value === undefined) return null;
  return <ui.Button type="button" size="sm" data-fill-default=""
    style={{ justifySelf: "start", alignSelf: "start", height: "var(--size-control-compact)", paddingInline: "var(--space-2)", fontSize: "var(--font-size-xs)" }}
    // Keep the caret in the field, and Enter on the button from closing the value popover.
    onMouseDown={event => event.preventDefault()} onKeyDown={event => { if (event.key === "Enter") event.stopPropagation(); }}
    onClick={() => {
      change(text, value);
      submit();
      input.current?.focus({ preventScroll: true });
    }}>기본값 {text} 넣기</ui.Button>;
}

/** `intercept` returns true for an entry that opens something instead of being a value. */
function ValueSelect({ ui, name, label, value, scope, read, confirm = ([{ values }]) => JSON.stringify(read(values)), operations, intercept, ...props }) {
  const compact = React.useContext(CompactValues);
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown: value, name, label, confirm,
    operations: (next, current, id) => next === read(current) ? [] : operations(next, current, id) });
  usePartValueDraft(input, submission);
  const { draft, problem, change, submit } = submission;
  const control = <ui.Select label={label} value={problem ? value : draft} {...props} compact={compact || undefined}
    hideLabel={compact || undefined} onValueChange={next => {
      if (intercept?.(next)) return;
      change(next);
      submit();
    }} />;
  const error = problem && <FormulaProblem message={problem} />;
  // In the value popover Esc restores every value instead.
  if (!compact) return <>
    <div style={{ display: "contents" }} data-parameter-choice={name} onKeyDown={event => { if (event.key === "Escape") change(null); }}>{control}</div>
    {error}
  </>;
  return <div style={rowStyles.row}>
    <span style={rowStyles.name} aria-hidden="true">{label}</span>
    <span ref={input} data-value-invalid={problem ? "" : undefined}>{control}</span>
    {error && <span style={rowStyles.below}>{error}</span>}
  </div>;
}

function FormulaProblem({ message }) {
  return <span role="alert" style={{ ...formulaMuted, color: "var(--id-color-danger)" }}>{message}</span>;
}

/** Enter or blur commits the text. Esc restores the accepted value. `onRename` resolves to a refusal. */
function NameField({ ui, id, scope, disabled, onRename, labelText }) {
  const value = labelText ?? id;
  const submission = useValueDraft({ ...scope, shown: value, name: labelText === undefined ? "id" : "text",
    label: labelText === undefined ? "이름" : "라벨",
    confirm: ([part]) => labelText === undefined ? part.id : part.values.text,
    operations: text => text,
    editValue: async operations => {
      const text = operations(labelText === undefined ? undefined : { text: labelText }, id);
      const reason = labelText !== undefined && !text.trim() ? "라벨 이름을 입력하세요."
        : text === value ? null : await onRename(id, text);
      return reason ? { problem: Object.assign(Error(reason), { blank: !text.trim() }) } : {};
    } });
  const { draft, problem, change, submit } = submission;
  return <label style={styles.field}>
    <span>{labelText === undefined ? "이름" : "라벨"}</span>
    <ui.Input value={draft} disabled={disabled} aria-invalid={problem ? true : undefined}
      data-circuit-draft={draft !== value || undefined}
      data-name={labelText === undefined ? id : undefined} data-parameter={labelText === undefined ? undefined : "text"}
      spellCheck={false} autoComplete="off" onChange={event => change(event.target.value)}
      onBlur={submit} onKeyDown={submission.onKeyDown} />
    {problem && <span role="alert" style={{ color: "var(--id-color-danger)", fontSize: "var(--font-size-xs)" }}>{problem}</span>}
  </label>;
}

// A setting with a hint is optional: cleared, it goes back to what the hint says.
const SIMULATION = [
  ["timeStep_s", INTERVAL_LABELS.timeStep_s, "s"],
  ["stopTime_s", "종료 시각", "s"],
  ["outputStart_s", "기록 시작", "s", "0"],
  ["outputStep_s", INTERVAL_LABELS.outputStep_s, "s", "모든 스텝"],
];

function ParameterField({ ui, field, scope, disabled, context, resolved, intercept, previewOperations }) {
  const { name, label, unit, value, read, operations, options, scalar, textExpression, mixed, confirmedValue,
    confirm, toParameter, invalidMessage } = field;
  const placeholder = mixed ? "여러 값" : field.placeholder;
  if (options) return <ValueSelect ui={ui} name={name} scope={{ ...scope, confirmedValue }} label={label} confirm={confirm}
    value={mixed ? "" : value} options={options} placeholder={placeholder} disabled={disabled} read={read} operations={operations}
    intercept={intercept} />;
  return <NumberField {...scope} ui={ui} name={name} text={label} unit={unit} value={value}
    confirmedValue={confirmedValue} confirm={confirm} clearing={field} placeholder={placeholder} disabled={disabled} read={read} operations={operations}
    scalar={scalar} textExpression={textExpression} context={context} resolved={resolved} previewOperations={previewOperations}
    format={field.match && !unit ? String : formatSI}
    toParameter={toParameter} invalidMessage={invalidMessage} />;
}

function ClockProperties({ ui, property, info, scope, disabled, id, context, values, resolved, onNewInput, followers }) {
  const { key, clock, inherited } = property;
  const compact = React.useContext(CompactValues);
  const [timing, ...details] = clockFields(property, info, Boolean(onNewInput));
  const intercept = field => next => {
    const start = field.startsInput?.(next);
    if (start) onNewInput(key, start);
    return Boolean(start);
  };
  const inheritedText = !clock && inherited && inheritedClockText(inherited);
  const followed = clock ? clock.pwm : inherited?.clock?.pwm;
  return <>
    <ParameterField ui={ui} field={timing} scope={scope} disabled={disabled} intercept={intercept(timing)} />
    {inheritedText && <span style={{ ...styles.field, ...(compact && rowStyles.below), color: inherited.state === "conflict"
      ? "var(--id-color-warning)" : "var(--id-color-text-muted)" }}>
      {inheritedText}
    </span>}
    {details.map(field => <React.Fragment key={field.name}>
      <ParameterField ui={ui} field={field} scope={scope} disabled={disabled} intercept={intercept(field)}
        {...field.scalar && {
          scope: { ...scope, owner: id, fieldOwner: scope.owner }, context, resolved: field.read(resolved),
          previewOperations: value => field.operations(value, values, id),
        }} />
      {field.name === "pwm" && followers?.(followed)}
    </React.Fragment>)}
    {!clock && followers?.(followed)}
  </>;
}

/** What `@sync` means for each block: the definition alone does not tell which PWM is followed. */
function ClockFollowers({ instances, scope, current, reference }) {
  if (!reference?.startsWith("@")) return null;
  const rows = clockFollowers(instances, scope, reference.slice(1));
  return <section aria-label="블록마다 따르는 PWM" style={{ ...styles.group, ...formulaMuted }}>
    <span>블록마다 따르는 PWM</span>
    {!instances ? <span role="status">확인하는 중…</span>
      : !rows.length ? <span>이 정의를 쓰는 블록이 없습니다.</span>
      : <ul style={{ margin: 0, padding: 0, listStyle: "none", maxHeight: "8rem", overflowY: "auto" }}>
        {rows.map(({ path, pwm }) => <li key={path} aria-current={path === current || undefined}
          style={path === current ? { color: "var(--id-color-text)", fontWeight: "var(--font-weight-semibold)" } : undefined}>
          {path} → {pwm ?? "정하지 않음"}</li>)}
      </ul>}
  </section>;
}

/** The PWM a block follows. Only a definition with several clock inputs needs their names. */
function BlockClocks({ ui, fields, scope, disabled }) {
  const compact = React.useContext(CompactValues);
  const several = fields.length > 1;
  return <FieldGroup>
    {several && !compact && <h4 style={{ margin: 0 }}>따르는 PWM</h4>}
    {fields.map(({ name, consumers, value, options, problem, operations }) => <React.Fragment key={name}>
      <ValueSelect ui={ui} name={`clock input ${name}`} confirm={([{ part }]) => part?.clockInputs?.[name]} label={!several ? "따르는 PWM" : compact ? `따르는 PWM ${name}` : name}
        scope={{ ...scope, confirmedValue: value }} value={value} options={options} placeholder="PWM 고르기" disabled={disabled}
        read={() => undefined} operations={(pwm, _values, id) => operations(pwm, id)} />
      {several && <span style={{ ...formulaMuted, ...(compact && rowStyles.below) }}>쓰는 소자 {consumers.join(", ")}</span>}
      {problem && <span style={{ ...formulaMuted, ...(compact && rowStyles.below), color: "var(--id-color-warning)" }}>{problem}</span>}
    </React.Fragment>)}
  </FieldGroup>;
}

/** A block with one input for each symbol typed: the signs of a sum or the operators of a product. */
function InputListProperties({ ui, fields, scope, disabled }) {
  const inputField = fields.find(field => field.name === "inputs");
  const shape = fields.find(field => field.name === "iconShape");
  const inputs = inputField.value;
  const input = React.useRef(null);
  const compact = React.useContext(CompactValues);
  const submission = useValueDraft({ ...scope, shown: inputs, name: "inputs", label: inputField.label,
    confirm: ([{ values }]) => values.inputs,
    operations: (text, values, id, given) => inputField.operations(given ?? (text.trim() ? text : clearedValue(inputField)), values, id) });
  const { draft, change, submit, problem } = submission;
  usePartValueDraft(input, submission);
  return <>
    <ValueField text={inputField.label} below={problem && <>
      <FormulaProblem message={problem} />
      <DefaultButton ui={ui} submission={submission} input={input} value={inputField.default} text={inputField.default} />
    </>}>
      <ui.Input ref={input} compact={compact || undefined} size={compact ? 1 : undefined} data-parameter="inputs" value={draft} disabled={disabled} aria-invalid={!!problem}
        data-circuit-draft={draft !== inputs || undefined}
        onChange={event => change(event.target.value)} onBlur={submit} onKeyDown={submission.onKeyDown} />
    </ValueField>
    <ParameterField ui={ui} scope={scope} field={shape} disabled={disabled} />
  </>;
}

/** The core parses coefficient text and reports any accompanying changes. */
function ArrayField({ ui, name, value, scope, disabled }) {
  const shown = arrayText(value);
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown, name, label: PARAMETER_LABELS[name] ?? name,
    confirm: ([{ values }]) => arrayText(values[name]), operations: (text, values, id) =>
    text === arrayText(values[name]) ? [] : setParameter(id, name, text, values) });
  const { draft, change, submit, problem, notice } = submission;
  usePartValueDraft(input, submission);
  const text = PARAMETER_LABELS[name] ?? name;
  const compact = React.useContext(CompactValues);
  return <ValueField text={text} below={(problem || notice) && <>
    {problem && <FormulaProblem message={problem} />}
    {notice && <span role="status" style={{ color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" }}>{notice}</span>}
  </>}>
    <ui.Input ref={input} compact={compact || undefined} size={compact ? 1 : undefined} data-parameter={name} value={draft} disabled={disabled} aria-invalid={!!problem}
      data-circuit-draft={draft !== shown || undefined}
      onChange={event => change(event.target.value)} onBlur={submit} onKeyDown={submission.onKeyDown} />
  </ValueField>;
}

export function hasPartValues(sheet, id) {
  const part = sheet?.document.parts[id];
  if (!part) return false;
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === id);
  return Object.keys(valueParameters(sheet.document, part, ownEntry(sheet.layout.resolvedParameters, id))).length > 0
    || Boolean(symbol?.arrays?.length || symbol?.clockInputs?.length || clockProperty(part, symbol));
}

export function PartValueFields({ ui, sheet, selectedId, history, restoreVersion, busy, editValue, adapter, catalog, compact, instances, onNewInput }) {
  const part = sheet.document.parts[selectedId];
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === selectedId);
  const context = { adapter, ...scopedRequest(sheet), revision: sheet.revision };
  const clock = clockProperty(part, symbol, sheet.layout.inheritedClocks?.[selectedId]);
  const blockClocks = blockClockFields(symbol);
  const arrays = symbol?.arrays ?? [];
  const fieldOwner = partFieldOwner(selectedId, history);
  const info = ownEntry(catalog, part.type);
  const scope = { document: sheet.document, owner: fieldOwner, owners: [fieldOwner], restoreVersion, variableRename: sheet.variableRename,
    editValue: (operations, onApplied) => editValue(selectedId, operations, onApplied) };
  const arrayField = name => <ArrayField key={`${fieldOwner}:${name}`} ui={ui} name={name}
    value={part.parameters[name]} scope={scope} disabled={busy} />;
  const resolved = ownEntry(sheet.layout.resolvedParameters, selectedId) ?? {};
  const parameters = shownFields(sheet, selectedId, info);
  const sineAmplitudeField = (isRms, { value: peak, label, unit, toParameter, invalidMessage, ...field }) => <NumberField {...scope} ui={ui} owner={selectedId} fieldOwner={fieldOwner}
    restoreVersion={restoreVersion} name={isRms ? "amplitude_RMS" : "amplitude_V"}
    text={isRms ? "실효값 (RMS)" : label} unit={unit}
    value={isRms ? sineRmsFromPeak(peak) : peak} disabled={busy}
    context={isRms ? undefined : context} resolved={resolved.amplitude_V} formulaRms={!isRms}
    toParameter={isRms ? value => sinePeakFromInput(value, true) : toParameter}
    invalidMessage={invalidMessage} clearing={field}
    defaultText={isRms && field.default !== undefined ? formatSI(sineRmsFromPeak(field.default)) : undefined}
    read={values => isRms ? sineRmsFromPeak(values.amplitude_V) : values.amplitude_V}
    operations={(next, values, id) => setParameter(id, "amplitude_V", next, values)} />;
  const values = <>
    {parameters.length + arrays.length > 0 && <FieldGroup>
      {!compact && <h4 style={{ margin: 0 }}>값</h4>}
      {arrays.map(arrayField)}
      {part.type === "sum" || part.type === "multiply" ? <InputListProperties key={fieldOwner} ui={ui} fields={parameters} scope={scope} disabled={busy} />
        : parameters.map(field => part.type === "sine" && field.name === "amplitude_V"
          ? <React.Fragment key={field.name}>
            {sineAmplitudeField(false, field)}
            {typeof field.value === "number" && sineAmplitudeField(true, field)}
          </React.Fragment>
          : <ParameterField key={field.name} ui={ui} field={field} scope={{ ...scope, owner: selectedId, fieldOwner }}
            disabled={busy} context={context} resolved={ownEntry(resolved, field.name)} />)}
    </FieldGroup>}
    {blockClocks.length > 0 && <BlockClocks key={fieldOwner} ui={ui} fields={blockClocks} scope={scope} disabled={busy} />}
    {clock && <FieldGroup>
      <ClockProperties key={fieldOwner} ui={ui} property={clock} info={info} scope={scope} disabled={busy}
        id={selectedId} context={context} values={part.parameters} resolved={resolved}
        onNewInput={sheet.scope && onNewInput ? (key, start) => onNewInput(selectedId, key, start) : undefined}
        followers={sheet.scope && !compact ? reference => <ClockFollowers instances={instances} scope={sheet.scope} reference={reference}
          current={sheet.trail.map(({ id }) => id).join("/")} /> : undefined} />
    </FieldGroup>}
  </>;
  return <CompactValues.Provider value={Boolean(compact)}>
    {compact ? <CompactValueGrid>{values}</CompactValueGrid> : values}
  </CompactValues.Provider>;
}

function CommonValueFields({ ui, sheet, common, history, restoreVersion, busy, editValue }) {
  const { ids, fields } = common;
  const owners = ids.map(id => partFieldOwner(id, history));
  const scope = {
    document: sheet.document, owner: JSON.stringify(owners), owners, restoreVersion, variableRename: sheet.variableRename, batch: true,
    editValue: (operations, onApplied) => editValue(ids, operations, onApplied),
  };
  return <FieldGroup>
    <h4 style={{ margin: 0 }}>값</h4>
    {fields.map(field => <ParameterField key={field.key} ui={ui} field={field} scope={scope} disabled={busy} />)}
  </FieldGroup>;
}

function StepGuidance({ ui, guidance, edit, busy, value }) {
  const { frequency_Hz, recommendedStep_s, applyStep_s } = guidance;
  const frequency = formatSI(frequency_Hz, { unit: "Hz", digits: 4 });
  const limit = stepLimitText(recommendedStep_s);
  const basis = stepBasisLabel(guidance.basis);
  const hint = `${basis} · ${limit} 이하`;
  const title = applyStep_s == null ? "저장 간격을 먼저 조정하세요."
    : applyStep_s === recommendedStep_s ? "권장 해석 간격 적용"
    : `저장 간격을 유지하도록 ${formatSI(applyStep_s, { unit: "s" })} 적용`;
  return <>
    {typeof value === "string" && <span style={formulaMuted}>적용하면 수식이 숫자로 바뀝니다.</span>}
    <div style={{ ...styles.fact, flexWrap: "nowrap", gap: "var(--space-1)", fontSize: "var(--font-size-xs)" }}>
      <span title={`${basis} ${frequency} · ${limit} 이하`} style={{ color: "var(--id-color-warning)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{hint}</span>
      <ui.Button type="button" size="sm" title={title} disabled={busy || applyStep_s == null}
        style={{ height: "var(--size-control-compact)", paddingInline: "var(--space-2)", fontSize: "inherit" }}
        onClick={() => edit([{ op: "setSimulation", key: "timeStep_s", value: applyStep_s }])}>{stepAction(value)}</ui.Button>
    </div>
  </>;
}

function HelpButton({ open, onOpen }) {
  // Pressing the button already closes the popover as an outside press. Its click must not open it again.
  const closing = React.useRef(false);
  return <button type="button" style={{ ...styles.iconButton, marginInlineEnd: "auto" }} aria-label="도움말" title="도움말"
    aria-haspopup="dialog" aria-expanded={open} onPointerDown={() => { closing.current = open; }}
    onClick={event => { if (!event.detail || !closing.current) onOpen(); }}><Icon name="help" size={16} /></button>;
}

export function Properties({ ui, sheet, selectedId, history, restoreVersion, selectionSummary, common, busy, selectPart, edit, rename, editLabelText, editValue, openTransferEdit, adapter, onHide, blockActions, catalog, stepGuidance, instances, onNewInput, onHelp, helpOpen }) {
  const hideLabel = `속성 패널 숨기기 (${PANEL_SHORTCUTS.properties})`;
  const head = title => <div style={styles.panelHead}>
    <h3 style={{ margin: 0, minWidth: 0, overflowWrap: "anywhere" }}>{title}</h3>
    {onHelp && <HelpButton open={helpOpen} onOpen={onHelp} />}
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
        {SIMULATION.map(([name, text, unit, placeholder]) =>
          <NumberField key={name} ui={ui} owner="simulation"
            simulation={sheet.layout.resolvedSimulation}
            context={Object.hasOwn(INTERVAL_LABELS, name) ? { adapter, ...scopedRequest(sheet), revision: sheet.revision } : undefined}
            previewOperations={value => [{ op: "setSimulation", key: name, value }]}
            restoreVersion={restoreVersion} name={name} text={text} unit={unit} placeholder={placeholder} clearing={{ optional: Boolean(placeholder) }}
            value={simulation[name]} disabled={busy}
            document={sheet.document} editValue={(operations, onApplied) => editValue(undefined, operations, onApplied)}
            operations={(value, current) => Object.is(current[name], value) ? [] : [{ op: "setSimulation", key: name, value }]}
            guidance={name === "timeStep_s" && stepGuidance?.coarse &&
              <StepGuidance ui={ui} guidance={stepGuidance} edit={edit} busy={busy} value={simulation[name]} />} />)}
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
  const nameOwner = partFieldOwner(selectedId, history);
  const nameScope = { document: sheet.document, owner: nameOwner, owners: [nameOwner], restoreVersion };
  const state = part.state ?? "active";
  const stateOptions = Object.entries(PART_STATE_LABELS)
    .filter(([value]) => value !== "bypassed" || value === state || ownEntry(catalog, part.type)?.bypass)
    .map(([value, label]) => ({ value, label }));
  return <>
    {head(partLabel(part.type))}
    <div style={{ display: "grid", gridTemplateColumns: "auto minmax(0, 1fr)", alignItems: "center", gap: "var(--space-3)" }}>
      <span>상태</span>
      <ui.Select label="상태" hideLabel compact value={state} disabled={busy} options={stateOptions}
        onValueChange={value => edit([{ op: "setState", id: selectedId, state: value === "active" ? null : value }])} />
    </div>
    {part.type === "subcircuit" && <div style={styles.group}>
      <div style={styles.fact}><span>정의</span><strong>{part.definition}</strong></div>
      <div style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-1)" }}>
        {blockActions.map(({ id, label, disabled, disabledReason, run }) => <ui.Button key={id} size="sm"
          style={{ paddingInline: "var(--space-2)" }} disabled={disabled} title={disabledReason}
          aria-description={disabledReason} onClick={run}>{label}</ui.Button>)}
      </div>
    </div>}
    {transfer && <TransferFunctionSummary ui={ui} display={sheet.layout.transferFunctions[selectedId]} disabled={busy}
      onEdit={() => openTransferEdit(selectedId)} />}
    <div style={styles.group}>
      {part.type === "label" ? <>
        <NameField key={selectedId} ui={ui} id={selectedId} scope={nameScope} labelText={part.parameters.text}
          disabled={busy} onRename={editLabelText} />
        <span style={{ fontSize: "var(--font-size-sm)", color: labelCount === 1 ? "var(--id-color-warning)" : undefined }}>
          같은 라벨: {labelCount}개
        </span>
      </> : part.type !== "ground" && <NameField ui={ui} id={selectedId} scope={nameScope} disabled={busy} onRename={rename} />}
      {/* A net label and a port show their name inside the body, so it has no switch. */}
      {part.type !== "label" && !PORT_TYPES.includes(part.type) && <label style={styles.fact}>
        <span>이름 표시</span>
        <input type="checkbox" checked={part.showName !== false} disabled={busy}
          onChange={event => edit([{ op: "setShowName", id: selectedId, show: event.target.checked }])} />
      </label>}
      {symbol?.valueLabel && <label style={styles.fact}>
        <span>값 표시</span>
        <input type="checkbox" checked={part.showValue !== false} disabled={busy}
          onChange={event => edit([{ op: "setShowValue", id: selectedId, show: event.target.checked }])} />
      </label>}
    </div>
    {part.type !== "label" && !transfer && <PartValueFields ui={ui} sheet={sheet} selectedId={selectedId}
      history={history} restoreVersion={restoreVersion} busy={busy} editValue={editValue} adapter={adapter} catalog={catalog}
      instances={instances} onNewInput={onNewInput} />}
    {preview && <SourcePreview key={JSON.stringify([sheet.revision, sheet.scope, selectedId])}
      adapter={adapter} request={{ ...preview, ...scopedRequest(sheet) }} />}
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
