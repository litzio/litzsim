import { FrequencyResponse } from "./frequency-response.jsx";
import { Equation } from "./part-help.jsx";
import { partHelp } from "./part-help.js";
import katexCss from "./vendor/katex/katex.css";
import { Guidance, ellipsis } from "./guidance.jsx";
import React from "react";
import {
  DUTY_UPDATE_LABELS, INTERVAL_LABELS, PARAMETER_LABELS, formatSI, isFilter, parseSI, scalarInput,
  sinePeakFromInput, sineRmsFromPeak,
} from "./parts.js";
import {
  arrayText, clockProperty, expressionProblem, inheritedClockText, intervalResult, renameOps, renameProblem, settingInput, stepAction, settingProblem, sourcePreviewRequest, stepBasisLabel, stepLimitText,
} from "./rules.js";
import { blockClockFields, clockFollowers } from "./clock-inputs.js";
import { clockFields, setParameter, shownFields } from "./value-fields.js";
import { clearedValue, fieldKeys, valueDraft, partFieldOwner } from "./field-edits.js";
import { instanceProblem } from "./formula.js";
import { SourcePreview, useEditPreview } from "./source-preview.jsx";
import { ownEntry, scopedRequest } from "./subcircuits.js";
import { PartValueDrafts, RefusedDrafts, useDraftSnapshot, useFieldCommit, usePartValueDraft } from "./field-commit.jsx";

export const propertyStyles = {
  group: { display: "flex", flexDirection: "column", gap: "var(--space-1)" },
  groupTitle: { margin: 0, fontSize: "var(--font-size-xs)", fontWeight: "var(--font-weight-semibold)" },
  iconButton: { width: "var(--size-control-compact)", height: "var(--size-control-compact)", flex: "none", display: "grid", placeItems: "center", padding: 0, border: "none", borderRadius: "var(--id-radius-sm)", background: "transparent", color: "var(--id-color-text-muted)", cursor: "pointer" },
};

const styles = {
  ...propertyStyles,
  field: { display: "flex", flexDirection: "column", gap: "var(--space-1)", fontSize: "var(--font-size-sm)" },
};

const ICONS = {
  plus: "M5 12h14M12 5v14",
  settings: "M10 2h4l.6 2.6 2 .9 2.3-1.4 2.8 2.8-1.4 2.3.8 2 .9.2v1.2l-.9.2-.8 2 1.4 2.3-2.8 2.8-2.3-1.4-2 .9L14 22h-4l-.6-2.6-2-.9-2.3 1.4-2.8-2.8 1.4-2.3-.8-2-.9-.2v-1.2l.9-.2.8-2-1.4-2.3 2.8-2.8 2.3 1.4 2-.9Z",
  help: "M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3M12 17h.01",
  clock: "M12 6v6l4 2",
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
  folded: "M9 6l6 6-6 6",
  unfolded: "M6 9l6 6 6-6",
  foldAll: "M7 4l5 5 5-5M7 20l5-5 5 5",
  unfoldAll: "M7 9l5-5 5 5M7 15l5 5 5-5",
  search: "M21 21l-4.34-4.34M11 3a8 8 0 1 0 0 16a8 8 0 1 0 0-16",
};

export const Icon = ({ name, size = 18 }) => <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
  strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={ICONS[name]} />
  {["settings", "clock"].includes(name) && <circle cx={12} cy={12} r={name === "settings" ? 3 : 10} />}</svg>;

function valueProblem(failure, block, setting) {
  if (block) return instanceProblem(failure).message;
  return setting ? settingProblem(failure) : expressionProblem(failure);
}

/** `owners` are the parts the value belongs to, none for a circuit setting. `label` names it when a run stops here. */
function useValueDraft({ shown, document, owner, owners, name, label, confirm, restoreVersion, variableRename, editValue, operations, confirmedValue = shown, block, inline, nextInputs }) {
  const fieldCommit = useFieldCommit();
  const refused = React.useContext(RefusedDrafts);
  const info = { owners, name, label, confirm, block, inline };
  const [field] = React.useState(() => valueDraft({ owner, info, value: confirmedValue, restoreVersion, nextInputs }, fieldCommit,
    (draft, feedback) => {
      setDraft(draft);
      setFeedback(feedback);
    }, refused));
  const [draft, setDraft] = React.useState(field.initial.draft);
  const [feedback, setFeedback] = React.useState(field.initial.feedback);
  const { change, hasDraft } = field;
  const submit = () => field.submit(editValue, operations);
  React.useLayoutEffect(() => {
    field.sync({ owner, info, value: confirmedValue, restoreVersion, variableRename, nextInputs }, document);
  }, [confirmedValue, owner, restoreVersion, document, variableRename, nextInputs]);
  const failure = feedback?.problem;
  const problem = failure ? valueProblem(failure, block, !owners) : null;
  return {
    label, shown, isName: name === "id" && !block,
    onKeyDown: fieldKeys(submit),
    draft: draft?.text ?? shown, change: inline ? text => change(text, undefined, submit) : change,
    submit, hasDraft, refused: field.refused,
    problem,
    notice: feedback?.notices?.join(" "),
  };
}

function NumberField({ ui, owner, fieldOwner = owner, restoreVersion, variableRename, name, text, unit, value, placeholder, disabled,
  editValue, document, owners, read = values => values[name], confirm = ([{ values }]) => JSON.stringify(read(values)),
  operations, previewOperations, format = formatSI, toParameter = Number, clearing = {}, defaultText, inline, nextInputs,
  context, resolved, simulation, guidance, formulaRms = false, textExpression = false, scalar = Boolean(context), confirmedValue,
  invalidMessage = "숫자 또는 4.7k, 10u 같은 값을 입력하세요." }) {
  const display = value => typeof value === "string" ? value : value === undefined ? "" : format(value);
  const shown = display(value);
  const parse = text => simulation ? settingInput(name, text) : textExpression ? text : scalar ? scalarInput(text) : parseSI(text);
  const convert = value => typeof value === "string" ? value : toParameter(value);
  const submission = useValueDraft({ shown, document, owner: fieldOwner, owners, name, label: text, confirm,
    restoreVersion, variableRename, editValue, confirmedValue, block: !!owners && clearing.optional, inline: !!inline, nextInputs,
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
  const next = parse(draft);
  const parameter = convert(next);
  const ops = () => previewOperations ? previewOperations(parameter) : [{ op: "setParameter", id: owner, key: name, value: parameter }];
  const canPreview = simulation
    ? typeof parameter === "string" || (name === "outputStep_s" && Number.isFinite(parameter))
    : parameter !== undefined;
  const editingPart = !simulation && !inline;
  const empty = editingPart && !draft.trim() && shown && !clearing.optional && !(clearing.auxiliary && clearing.default !== undefined);
  const localError = empty ? "값이 비어 있습니다." : editingPart && draft.trim() && typeof parameter !== "string"
    && !Number.isFinite(parameter) ? invalidMessage : null;
  const preview = useEditPreview(context, !problem && draft !== shown && draft.trim() && canPreview && !localError ? ops() : null,
    { delay: 500, localError });
  const error = problem ?? (preview?.error && valueProblem(preview.error, clearing.optional, simulation));
  const evaluated = (preview?.response && read(ownEntry(preview.response.resolvedParameters, owner) ?? {}))
    ?? (draft === shown ? resolved : undefined);
  // An empty draft has no formula of its own; a block default shows in the placeholder.
  const result = typeof next === "string" && next.trim() && Number.isFinite(evaluated) ? formatSI(evaluated) : null;
  const rms = formulaRms && result ? formatSI(sineRmsFromPeak(evaluated)) : null;
  const unitSuffix = unit ? ` ${unit}` : "";
  const resultText = simulation
    ? !error && intervalResult(name, draft === shown ? value : next, draft === shown ? simulation : preview?.response?.resolvedSimulation)
    : result && `계산 결과 ${result}${unitSuffix}${rms ? ` · RMS ${rms}${unitSuffix}` : ""}`;
  const suffix = result && result !== draft.trim().replace(/\s+/g, "")
    ? `= ${result}${rms ? ` · RMS ${rms}` : ""}` : null;
  const fill = <DefaultButton ui={ui} submission={submission} input={input} value={clearing.default} text={defaultText ?? display(clearing.default)} />;
  usePartValueDraft(input, submission, { error, fill, name, preview, result: simulation && resultText,
    recommendation: !error && draft === shown && guidance });
  if (inline) return inline({ input, draft, shown, change, submit, error, resultText, hasDraft: submission.hasDraft() });
  const field = <ValueField text={<>{text}{unit && ` (${unit})`}</>} suffix={clearing.quality ? <Quality suffix={suffix} values={clearing.quality} /> : suffix}>
    <ui.Input ref={input} value={draft} disabled={disabled} aria-invalid={!!error} data-parameter={name}
      compact size={1} title={resultText || undefined}
      style={suffix || clearing.quality ? { paddingInlineEnd: "42%" } : undefined}
      data-circuit-draft={draft !== shown || undefined}
      placeholder={placeholder} onChange={event => change(event.target.value)} onBlur={submit}
      onKeyDown={submission.onKeyDown} />
  </ValueField>;
  return field;
}

const formulaMuted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)", overflowWrap: "anywhere" };

const rowStyles = {
  grid: { display: "grid", gridTemplateColumns: "minmax(5.5rem, max-content) minmax(9rem, 1fr)",
    columnGap: "var(--space-2)", rowGap: "var(--space-1)", alignItems: "center", fontSize: "var(--font-size-sm)" },
  row: { display: "grid", gridColumn: "1 / -1", gridTemplateColumns: "subgrid", alignItems: "center", rowGap: "var(--space-1)" },
  name: { overflowWrap: "anywhere" },
  below: { gridColumn: 2, display: "grid", width: 0, minWidth: "100%", overflowWrap: "anywhere" },
  control: { position: "relative", display: "flex", alignItems: "center", gap: "var(--space-1)", minWidth: 0 },
};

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
    ? rowStyles.grid.gridTemplateColumns : `${labelWidth}px minmax(9rem, 1fr)` }}>{children}</div>;
}

function ValueGuidance({ hint, simulation, filter }) {
  const session = React.useContext(PartValueDrafts);
  const current = useDraftSnapshot(fields => {
    return fields.find(field => field.problem || field.guidance?.error) ?? (filter ? fields.find(field => field.guidance?.preview) : undefined)
      ?? fields.find(field => field.notice) ?? (simulation ? fields.at(-1) : undefined);
  });
  const error = current?.problem ?? current?.guidance?.error;
  if (simulation && !error) {
    const fields = [...session.drafts.values()];
    const recommendation = fields.find(field => field.guidance?.recommendation)?.guidance.recommendation;
    const results = SIMULATION.map(([name]) => fields.find(field => field.guidance?.name === name))
      .filter(field => field?.guidance.result);
    return <Guidance compactControl>
      {results.map(({ label, guidance }) => <span key={label} style={ellipsis}
        title={label + ": " + guidance.result}>{guidance.result}</span>)}
      {recommendation}
    </Guidance>;
  }
  return <>
    <Guidance compactControl label={error || current?.notice ? current.label : undefined} error={error} hint={current?.notice ?? hint}>
      {error && current.guidance?.fill}
    </Guidance>
    {filter && <FilterPreview key={filter.id} {...filter} error={error} preview={current?.guidance?.preview} />}
  </>;
}

function FilterPreview({ type, id, layout, scope, error, preview }) {
  const [last, setLast] = React.useState(layout);
  const stale = !!(error || preview?.pending);
  const source = stale ? last : preview?.response ?? layout;
  if (source !== last) setLast(source);
  const ratio = source.transferFunctions[id];
  const values = source.resolvedParameters[id];
  const marks = React.useMemo(() => values.frequency_Hz === undefined
    ? [values.zeroFrequency_Hz, values.poleFrequency_Hz] : [values.frequency_Hz], [values]);
  const equation = partHelp(type).formula[type === "lowPassFilter" ? values.order - 1 : 0];
  return <div data-frequency-preview={stale ? "stale" : "ready"} style={{ gridColumn: "1 / -1", minWidth: 0, opacity: stale ? .45 : 1 }}>
    <style>{katexCss}</style>
    <div style={{ display: "grid", placeItems: "center", height: 56 }}>
      <Equation formula={Array.isArray(equation) ? equation[1] : equation} />
    </div>
    <FrequencyResponse ratio={ratio} marks={marks} note={scope && "정의의 기본값 기준"} />
  </div>;
}

function Quality({ suffix, values }) {
  const session = React.useContext(PartValueDrafts);
  const current = useDraftSnapshot(fields => fields.find(field => field.guidance?.preview || field.problem));
  const preview = current?.guidance?.preview;
  if (current?.problem || preview?.error || preview?.pending) return suffix;
  const { frequency_Hz, bandwidth_Hz } = preview?.response?.resolvedParameters[session.id] ?? values;
  return [suffix, "Q = " + Number((frequency_Hz / bandwidth_Hz).toPrecision(3))].filter(Boolean).join(" · ");
}

function ValueField({ text, children, suffix }) {
  return <label style={rowStyles.row}>
    <span style={rowStyles.name}>{text}</span>
    <span style={rowStyles.control}>
      {children}
      {suffix && <span style={{ ...formulaMuted, position: "absolute", right: "var(--space-2)", maxWidth: "36%",
        overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", pointerEvents: "none" }} aria-hidden="true">{suffix}</span>}
    </span>
  </label>;
}

/** Offers the part's default after clearing a value that is not filled in by itself. */
function DefaultButton({ ui, submission: { draft, change, submit }, input, value, text }) {
  if (draft.trim() || value === undefined) return null;
  return <ui.Button type="button" size="sm" data-fill-default=""
    style={{ flex: "none", justifySelf: "start", alignSelf: "start", height: "var(--size-control-compact)", paddingInline: "var(--space-2)", fontSize: "var(--font-size-xs)" }}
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
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown: value, name, label, confirm,
    operations: (next, current, id) => next === read(current) ? [] : operations(next, current, id) });
  const option = props.options?.find(item => item.value === value);
  usePartValueDraft(input, { ...submission, shown: option?.label ?? value });
  const { draft, problem, change, submit } = submission;
  // A choice submits immediately. Wait for undo to replace the history it would submit against.
  const control = <ui.Select label={label} value={problem ? value : draft} {...props}
    disabled={props.disabled || scope.undoPending} compact hideLabel onValueChange={next => {
      if (intercept?.(next)) return;
      change(next);
      submit();
    }} />;
  return <div style={rowStyles.row}>
    <span style={rowStyles.name} aria-hidden="true">{label}</span>
    <span ref={input} data-parameter-choice={name} data-value-invalid={problem ? "" : undefined}>{control}</span>
  </div>;
}

function NameField({ ui, id, scope, disabled, onRename, context }) {
  const submission = useValueDraft({ ...scope, shown: id, name: "id", label: "이름",
    confirm: ([part]) => part.id, operations: text => text,
    editValue: async operations => {
      const text = operations(undefined, id);
      const reason = text === id ? null : await onRename(id, text);
      return reason ? { problem: Object.assign(Error(reason), { blank: !text.trim() }) } : {};
    } });
  const { draft, problem, change, submit } = submission;
  const input = React.useRef(null);
  const preview = useEditPreview(context, renameOps(id, draft), { delay: 500 });
  const error = problem ?? (preview?.error && renameProblem(preview.error));
  usePartValueDraft(input, submission, { error });
  return <ValueField text="이름">
    <ui.Input compact size={1} ref={input} value={draft} disabled={disabled} aria-invalid={!!error}
      data-circuit-draft={draft !== id || undefined} data-name={id}
      spellCheck={false} autoComplete="off" onChange={event => change(event.target.value)}
      onBlur={submit} onKeyDown={submission.onKeyDown} />
  </ValueField>;
}

// A setting with a hint is optional: cleared, it goes back to what the hint says.
const SIMULATION = [
  ["timeStep_s", INTERVAL_LABELS.timeStep_s, "s"],
  ["stopTime_s", "종료 시각", "s"],
  ["outputStart_s", "기록 시작", "s", "0"],
  ["outputStep_s", INTERVAL_LABELS.outputStep_s, "s", "모든 스텝"],
];

export function ParameterField({ ui, field, scope, disabled, context, resolved, intercept, previewOperations, inline }) {
  const { name, label, unit, value, read, operations, options, scalar, textExpression, placeholder, confirmedValue,
    confirm, toParameter, invalidMessage } = field;
  if (options) return <ValueSelect ui={ui} name={name} scope={{ ...scope, confirmedValue }} label={label} confirm={confirm}
    value={value} options={options} placeholder={placeholder} disabled={disabled} read={read} operations={operations}
    intercept={intercept} />;
  return <NumberField {...scope} ui={ui} name={name} text={label} unit={unit} value={value} inline={inline}
    confirmedValue={confirmedValue} confirm={confirm} clearing={field} placeholder={placeholder} disabled={disabled} read={read} operations={operations}
    scalar={scalar} textExpression={textExpression} context={context} resolved={resolved} previewOperations={previewOperations}
    format={field.parent && !unit ? String : formatSI}
    toParameter={toParameter} invalidMessage={invalidMessage} />;
}

function ClockProperties({ ui, property, info, scope, disabled, id, context, values, resolved, onNewInput, followers }) {
  const { key, clock, inherited } = property;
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
    {inheritedText && <span style={{ ...styles.field, ...rowStyles.below, color: inherited.state === "conflict"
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
  return <section aria-label="블록마다 따르는 PWM" style={{ ...styles.group, ...formulaMuted, gridColumn: "1 / -1" }}>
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
  const several = fields.length > 1;
  return <>
    {fields.map(({ name, consumers, value, options, problem, operations }) => <React.Fragment key={name}>
      <ValueSelect ui={ui} name={`clock input ${name}`} confirm={([{ part }]) => part?.clockInputs?.[name]} label={!several ? "따르는 PWM" : `따르는 PWM ${name}`}
        scope={{ ...scope, confirmedValue: value }} value={value} options={options} placeholder="PWM 고르기" disabled={disabled}
        read={() => undefined} operations={(pwm, _values, id) => operations(pwm, id)} />
      {several && <span style={{ ...formulaMuted, ...rowStyles.below }}>쓰는 소자 {consumers.join(", ")}</span>}
      {problem && <span style={{ ...formulaMuted, ...rowStyles.below, color: "var(--id-color-warning)" }}>{problem}</span>}
    </React.Fragment>)}
  </>;
}

/** A block with one input for each symbol typed: the signs of a sum or the operators of a product. */
function InputListProperties({ ui, fields, scope, disabled, context, id }) {
  const inputField = fields.find(field => field.name === "inputs");
  const shape = fields.find(field => field.name === "iconShape");
  const inputs = inputField.value;
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown: inputs, name: "inputs", label: inputField.label,
    confirm: ([{ values }]) => values.inputs,
    operations: (text, values, id, given) => inputField.operations(given ?? (text.trim() ? text : clearedValue(inputField)), values, id) });
  const { draft, change, submit, problem } = submission;
  const fill = <DefaultButton ui={ui} submission={submission} input={input} value={inputField.default} text={inputField.default} />;
  const preview = useEditPreview(context, draft === inputs ? null : [{ op: "setParameter", id, key: "inputs", value: draft }],
    { delay: 500, localError: !draft.trim() && !inputField.auxiliary ? "값이 비어 있습니다." : null });
  const error = problem ?? (preview?.error && expressionProblem(preview.error));
  usePartValueDraft(input, submission, { error, fill });
  return <>
    <ValueField text={inputField.label}>
      <ui.Input ref={input} compact size={1} data-parameter="inputs" value={draft} disabled={disabled} aria-invalid={!!error}
        data-circuit-draft={draft !== inputs || undefined}
        onChange={event => change(event.target.value)} onBlur={submit} onKeyDown={submission.onKeyDown} />
    </ValueField>
    <ParameterField ui={ui} scope={scope} field={shape} disabled={disabled} />
  </>;
}

/** The core parses coefficient text and reports any accompanying changes. */
function ArrayField({ ui, name, value, scope, disabled, context, id }) {
  const shown = arrayText(value);
  const input = React.useRef(null);
  const submission = useValueDraft({ ...scope, shown, name, label: PARAMETER_LABELS[name] ?? name,
    confirm: ([{ values }]) => arrayText(values[name]), operations: (text, values, id) =>
    text === arrayText(values[name]) ? [] : setParameter(id, name, text, values) });
  const { draft, change, submit, problem } = submission;
  const preview = useEditPreview(context, draft === shown ? null : [{ op: "setParameter", id, key: name, value: draft }], { delay: 500 });
  const error = problem ?? (preview?.error && expressionProblem(preview.error));
  usePartValueDraft(input, submission, { error });
  const text = PARAMETER_LABELS[name] ?? name;
  return <ValueField text={text}>
    <ui.Input ref={input} compact size={1} data-parameter={name} value={draft} disabled={disabled} aria-invalid={!!error}
      data-circuit-draft={draft !== shown || undefined}
      onChange={event => change(event.target.value)} onBlur={submit} onKeyDown={submission.onKeyDown} />
  </ValueField>;
}

export function PartValueFields({ ui, sheet, selectedId, history, restoreVersion, undoPending, busy, editValue, adapter, catalog, instances, onNewInput, rename, edit, nextInputs }) {
  const part = sheet.document.parts[selectedId];
  const symbol = sheet.layout.symbols.find(symbol => symbol.id === selectedId);
  const context = { adapter, ...scopedRequest(sheet), revision: sheet.revision };
  const clock = clockProperty(part, symbol, sheet.layout.inheritedClocks?.[selectedId]);
  const blockClocks = blockClockFields(symbol);
  const arrays = symbol?.arrays ?? [];
  const fieldOwner = partFieldOwner(selectedId, history);
  const info = ownEntry(catalog, part.type);
  const scope = { document: sheet.document, owner: fieldOwner, owners: [fieldOwner], restoreVersion, undoPending, variableRename: sheet.variableRename,
    editValue: (operations, onApplied) => editValue(selectedId, operations, onApplied) };
  const arrayField = name => <ArrayField context={context} id={selectedId} key={`${fieldOwner}:${name}`} ui={ui} name={name}
    value={part.parameters[name]} scope={scope} disabled={busy} />;
  const resolved = ownEntry(sheet.layout.resolvedParameters, selectedId) ?? {};
  const parameters = shownFields(sheet, selectedId, info);
  const filter = isFilter(part.type);
  if (part.type === "notchFilter") parameters.find(field => field.name === "bandwidth_Hz").quality = resolved;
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
    {parameters.length + arrays.length > 0 && <>
      {arrays.map(arrayField)}
      {part.type === "sum" || part.type === "multiply" ? <InputListProperties context={context} id={selectedId} key={fieldOwner} ui={ui} fields={parameters} scope={scope} disabled={busy} />
        : parameters.map(field => part.type === "sine" && field.name === "amplitude_V"
          ? <React.Fragment key={field.name}>
            {sineAmplitudeField(false, field)}
            {typeof field.value === "number" && sineAmplitudeField(true, field)}
          </React.Fragment>
          : field.name === "dampingRatio" && part.type === "lowPassFilter" && resolved.order === 1
          ? <ValueField key={field.name} text={field.label}>
            <ui.Input compact size={1} disabled data-parameter={field.name} value="" placeholder="2차에서 사용" />
          </ValueField>
          : <ParameterField key={field.name} ui={ui} field={field} scope={{ ...scope, owner: selectedId, fieldOwner, nextInputs }}
            disabled={busy} context={context} resolved={ownEntry(resolved, field.name)} />)}
    </>}
    {blockClocks.length > 0 && <BlockClocks key={fieldOwner} ui={ui} fields={blockClocks} scope={scope} disabled={busy} />}
    {clock && <>
      <ClockProperties key={fieldOwner} ui={ui} property={clock} info={info} scope={scope} disabled={busy}
        id={selectedId} context={context} values={part.parameters} resolved={resolved}
        onNewInput={sheet.scope && onNewInput ? (key, start) => onNewInput(selectedId, key, start) : undefined}
        followers={sheet.scope ? reference => <ClockFollowers instances={instances} scope={sheet.scope} reference={reference}
          current={sheet.trail.map(({ id }) => id).join("/")} /> : undefined} />
    </>}
  </>;
  const preview = sourcePreviewRequest(sheet.document, selectedId);
  const dutyUpdate = DUTY_UPDATE_LABELS[symbol?.dutyUpdateTiming];
  const hasValues = parameters.length || arrays.length || blockClocks.length || clock;
  return <>
    <CompactValueGrid>
      {values}
      {dutyUpdate && <div style={rowStyles.row}><span>듀티 갱신 시점</span><span>{dutyUpdate}</span></div>}
      <ValueGuidance filter={filter && { type: part.type, id: selectedId, layout: sheet.layout, scope: sheet.scope }}
        hint={filter ? part.type === "type2" ? "한계에 닿지 않을 때의 응답입니다." : partHelp(part.type).summary : undefined} />
      {preview && <div style={{ gridColumn: "1 / -1" }}>
        <SourcePreview type={part.type} key={JSON.stringify([sheet.revision, sheet.scope, selectedId])}
          adapter={adapter} request={{ ...preview, ...scopedRequest(sheet) }} />
      </div>}
      {Boolean(hasValues) && <div style={{ gridColumn: "1 / -1", marginBlock: "var(--space-1)", borderTop: "1px solid var(--id-color-border)" }} />}
      <NameField ui={ui} id={selectedId} context={context} scope={scope} disabled={busy} onRename={rename} />
    </CompactValueGrid>
    <DisplayOptions part={part} valueLabel={symbol?.valueLabel} disabled={busy}
      change={(key, show) => edit([{ op: key === "showName" ? "setShowName" : "setShowValue", id: selectedId, show }])} />
  </>;
}

export function DisplayOptions({ part, valueLabel, disabled, change, draft }) {
  const option = (key, label) => <label style={{ display: "flex", gap: "var(--space-1)", alignItems: "center" }}>
    <input type="checkbox" checked={part[key] !== false} disabled={disabled} data-circuit-draft={draft || undefined}
      onChange={event => change(key, event.target.checked)} />{label}
  </label>;
  return <div style={{ display: "flex", gap: "var(--space-3)", fontSize: "var(--font-size-sm)" }}>
    {option("showName", "이름 표시")}
    {valueLabel && option("showValue", "값 표시")}
  </div>;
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
  const replacement = typeof value === "string" ? "적용하면 수식이 숫자로 바뀝니다." : "";
  return <>
      <span title={`${basis} ${frequency} · ${limit} 이하 ${replacement}`.trim()}
        style={{ ...ellipsis, color: "var(--id-color-warning)" }}>{hint}</span>
      <ui.Button type="button" size="sm" title={title} disabled={busy || applyStep_s == null}
        style={{ height: "var(--size-control-compact)", paddingInline: "var(--space-2)", fontSize: "inherit" }}
        onMouseDown={event => event.preventDefault()}
        onClick={() => edit([{ op: "setSimulation", key: "timeStep_s", value: applyStep_s }])}>{stepAction(value, applyStep_s)}</ui.Button>
  </>;
}

export function SimulationFields({ ui, sheet, resolved, restoreVersion, busy, adapter, editValue, edit, stepGuidance }) {
  const { simulation } = sheet.rootDocument;
  return <CompactValueGrid>
    {SIMULATION.map(([name, text, unit, placeholder]) =>
      <NumberField key={name} ui={ui} owner="simulation"
        simulation={resolved ?? {}}
        context={Object.hasOwn(INTERVAL_LABELS, name) ? { adapter, document: sheet.rootDocument, revision: sheet.revision } : undefined}
        previewOperations={value => [{ op: "setSimulation", key: name, value }]}
        restoreVersion={restoreVersion} name={name} text={text} unit={unit} placeholder={placeholder} clearing={{ optional: Boolean(placeholder) }}
        value={simulation[name]} disabled={busy}
        document={sheet.document} editValue={(operations, onApplied) => editValue(undefined, operations, onApplied)}
        operations={(value, current) => Object.is(current[name], value) ? [] : [{ op: "setSimulation", key: name, value }]}
        guidance={name === "timeStep_s" && stepGuidance?.coarse &&
          <StepGuidance ui={ui} guidance={stepGuidance} edit={edit} busy={busy} value={simulation[name]} />} />)}
    <ValueGuidance simulation />
  </CompactValueGrid>;
}
