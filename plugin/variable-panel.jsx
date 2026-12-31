import { Guidance } from "./guidance.jsx";
import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import { expandedExpressionLatex, transferLatex } from "./transfer-function.js";
import { Icon, ParameterField } from "./properties.jsx";
import { RefusedDrafts } from "./field-commit.jsx";
import { shownFields } from "./value-fields.js";
import { formatSI, intervalUse, PARAMETER_LABELS } from "./parts.js";
import { expressionProblem, toggleGroup, variableEdit } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";
import { locatedPart, ownEntry, scopedRequest } from "./subcircuits.js";
import { addVariableKeys, checkPastedEdits, fieldKeys, isComposing, partFieldOwner, pastedVariableEdits, pastedVariableRows, variableRowKeys } from "./field-edits.js";
import { FormulaEditor } from "./formula-editor.jsx";
import { formulaCandidates, formulaProblem, isFormula, problemText, refusedName, relatedVariables, variableGroups, variableNameProblem, variableResult } from "./formula.js";

const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const errorStyle = { ...muted, color: "var(--id-color-danger)", overflowWrap: "anywhere" };
const border = "var(--border-width) solid var(--id-color-border)";
const line = { display: "flex", alignItems: "center", gap: "var(--space-2)", minWidth: 0 };
const spread = { ...line, justifyContent: "space-between" };
const stack = { display: "grid", gap: "var(--space-1)", minWidth: 0 };
const mono = { fontFamily: "var(--font-family-mono)" };
const oneLine = { minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" };
// Buttons in the one line below a number.
const small = { height: 22, paddingInline: "var(--space-1)", fontSize: "var(--font-size-xs)" };
const cell = { padding: "var(--space-1) var(--space-2)", borderBottom: border };
/** A single number, so the row's value cell can hold its whole source. */
const isPlainNumber = variable => variable.kind === "number" && !isFormula(variable);
const GROUP_LABELS = { number: "숫자", transfer: "s-수식" };

/** Drafts survive these controls, so leaving a field for them does not apply it. */
const keepDraft = target => target?.closest?.("[data-editor-rail], [data-variable-placement], [data-left-panel-resize]");

function TransferResult({ ui, variable, variables, names, updatePanels }) {
  const html = React.useMemo(() => {
    const latex = names ? expandedExpressionLatex(variable.syntax, variables)
      : transferLatex(variable, { compact: true, prefix: "" });
    return latex && katex.renderToString("\\displaystyle " + latex);
  }, [names, variable, variables]);
  return <div style={{ ...stack, width: "100%" }}>
    <div style={spread}>
      <span style={muted}>분모 {variable.order}차</span>
      <div role="group" aria-label="s-수식 보기" style={{ ...line, gap: 0 }}>
        {[false, true].map(value => <ui.Button key={String(value)} type="button" variant="ghost" size="sm"
          aria-pressed={names === value} style={{ ...muted, ...(names === value && { background: "var(--id-color-surface)", color: "var(--id-color-text-selected)" }) }}
          onClick={() => updatePanels(() => ({ showVariableNames: value }))}>{value ? "변수명" : "숫자"}</ui.Button>)}
      </div>
    </div>
    <div role="img" aria-label="조판된 s-수식" style={{ overflowX: "auto", overflowY: "hidden", paddingBlock: "var(--space-2)" }}>
      {html ? <span style={{ display: "inline-block", width: "max-content" }} dangerouslySetInnerHTML={{ __html: html }} />
        : <span style={muted}>식이 길어 펼치지 않았습니다.</span>}
    </div>
  </div>;
}

function VariableUses({ ui, paths, jumpToPart, select }) {
  if (!paths.length) return <span style={muted}>—</span>;
  const decode = text => text.replaceAll("~1", "/").replaceAll("~0", "~");
  return <ul aria-label="직접 사용처" style={{ ...line, flexWrap: "wrap", gap: "0 var(--space-2)", margin: 0, padding: 0, listStyle: "none" }}>
    {paths.map(path => {
      const [, section, target, , parameter, field] = path.split("/").map(decode);
      const key = parameter === "soc" && (field === "frequency_Hz" || field === "phase_deg") ? `soc.${field}` : parameter;
      const label = key ? [target, PARAMETER_LABELS[key] ?? key].join(" · ") : target;
      const open = section === "parts" ? () => jumpToPart(target) : section === "variables" ? () => select(target) : null;
      return <li key={path} style={{ minWidth: 0 }} title={open ? undefined : intervalUse(path) ?? path}>{open ? <ui.Button type="button" size="sm" variant="ghost"
        title={section === "parts" ? `${label} · 회로도에서 고르기` : `${label} 변수 고르기`} style={{ ...small, paddingInline: 0, maxWidth: "100%" }}
        onClick={open}><span style={oneLine}>{label}</span></ui.Button> : <span style={muted}>{intervalUse(path) ?? path}</span>}</li>;
    })}
  </ul>;
}

/**
 * The fields of the variable being added, or of the selected row inside its grid. A number stays in
 * the row's value cell. The field moves below, as the same element, once it needs the full width.
 */
function VariableEditor({ ui, wide, panels, updatePanels, context, catalog, variables, name, disabled, edits,
  drafts, changeDraft, jumpToPart, select, revealAdded, focusField, paste, leave, remove }) {
  const adding = name === undefined;
  const variable = ownEntry(variables, name);
  const source = adding ? "" : String(variable.source);
  const { newName = "", draft = source, attempted = false, failure, previewFailure, notice,
    rename = name, renameError, pending } = drafts.get(name) ?? {};
  const root = React.useRef(null);
  const nameInput = React.useRef(null);
  const editedSinceFocus = React.useRef(false);
  const nameEditedSinceFocus = React.useRef(false);
  const nameErrorId = React.useId();
  const [renaming, setRenaming] = React.useState(false);
  const [usesOpen, setUsesOpen] = React.useState(false);
  const [opened, setOpened] = React.useState(false);
  const changed = draft !== source;
  const intent = variableEdit(variables, name, newName, draft);
  const preview = useEditPreview(context, intent.op ? [intent.op] : null, { delay: 500 });
  const previewError = preview?.error;
  React.useEffect(() => {
    if (previewError) changeDraft(name, variable, previous => (
      previous.draft === draft && (previous.newName ?? "") === newName
        ? { ...previous, previewFailure: { revision: context.revision, problem: previewError } }
        : previous
    ));
  }, [changeDraft, name, variable, draft, newName, previewError, context.revision]);
  const problem = failure?.action === "edit" ? failure.problem
    : previewError ?? (previewFailure?.revision === context.revision ? previewFailure.problem : null);
  const nameRefused = adding && refusedName(problem);
  const nameError = !adding ? renameError
    : nameRefused ? variableNameProblem(problem) : (newName.trim() || attempted) && intent.nameError;
  const valueProblem = problem && !nameRefused ? formulaProblem(problem, draft, name ?? newName.trim())
    : attempted && intent.valueError ? { message: intent.valueError } : null;
  // A refused edit must not move the name/delete buttons between pointerdown and click.
  // The add form still expands on a refused submission.
  const needsRoom = !(adding || isPlainNumber(variable)) || draft.includes("\n") || (adding && attempted && !!valueProblem);
  const inline = !needsRoom && !opened;
  const blocks = new Set();
  for (const path of valueProblem?.instances ?? []) {
    const trail = locatedPart(context.document, path)?.trail;
    const block = context.in ? trail?.find((step, i) => trail[i - 1]?.definition === context.in) : trail?.[0];
    if (block) blocks.add(block.id);
  }
  const candidates = React.useMemo(() => formulaCandidates(variables, name ?? newName.trim(), catalog),
    [variables, name, newName, catalog]);
  const previewed = ownEntry(preview?.response?.variables, intent.op?.name);
  const shown = previewed ?? (!changed ? variable : null);
  const field = selector => root.current?.querySelector(`[data-variable-field="${selector}"]`);

  // Once moved, the field stays below until its text is applied or given up.
  React.useLayoutEffect(() => { if (!changed) setOpened(false); }, [changed, source]);
  React.useLayoutEffect(() => {
    if (opened) return;
    const { scrollWidth, clientWidth } = field("value");
    if (needsRoom ? changed : scrollWidth > clientWidth) setOpened(true);
  });

  function updateInput(key, value) {
    changeDraft(name, variable, previous => ({
      ...previous, [key]: value, failure: null, previewFailure: null, attempted: false,
    }));
  }

  function cancel() {
    editedSinceFocus.current = false;
    // An edit already on its way still has to find this draft.
    changeDraft(name, variable, ({ rename, renameError, pending, pasted }) => ({ rename, renameError, pending, pasted }));
    if (adding) field("name").focus();
  }

  async function applyValue() {
    const result = await edits.submit(name, "value");
    if (!result || result.problem) return result;
    const kind = ownEntry(result.variables, name)?.kind;
    if (kind && kind !== variable.kind) {
      updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => id !== kind) }));
    }
    // The core can store a number differently from its text. Select the text it settled on.
    const input = field("value");
    if (input && document.activeElement === input && input.selectionEnd - input.selectionStart === input.value.length) focusField("value");
  }

  // The fields empty as soon as they are submitted so the next name can be typed while the edit
  // waits. A refusal brings the draft back only if they are still empty.
  async function add(op) {
    const nameField = field("name");
    const outcome = edits.add();
    nameField.focus();
    const { problem, refused } = await outcome;
    if (!problem) return revealAdded([op.name]);
    if (refused.returned && document.activeElement === nameField && problem.reason !== "duplicateVariable" && !refusedName(problem)) {
      field("value").focus();
    }
  }

  function commitValue() {
    if (!adding) return applyValue();
    if (!newName.trim() && !draft.trim()) return;
    if (intent.op) return add(intent.op);
    changeDraft(name, variable, previous => ({ ...previous, attempted: true }));
    if (intent.nameError) field("name").focus();
  }

  // The applied text stays selected, so the next value replaces it right after a run.
  async function enterValue({ currentTarget: input }) {
    const { value, selectionStart, selectionEnd } = input;
    const outcome = applyValue();
    editedSinceFocus.current = false;
    if (valueProblem) return;
    input.select();
    // A refused text is there to be corrected. Unless the user went on, give the caret back.
    if ((await outcome)?.problem && input.value === value && input.selectionEnd - input.selectionStart === value.length) {
      input.setSelectionRange(selectionStart, selectionEnd);
    }
  }

  function updateName(value) {
    nameEditedSinceFocus.current = value !== name;
    changeDraft(name, variable, previous => ({ ...previous, rename: value, renameError: null }));
  }

  function closeName(refocus) {
    setRenaming(false);
    if (refocus) focusField("value");
  }

  async function submitName(refocus) {
    nameEditedSinceFocus.current = false;
    const outcome = edits.submit(name, "name");
    if (!outcome) return closeName(refocus && !renameError);
    const { problem } = await outcome;
    if (!problem) closeName(document.activeElement === nameInput.current);
  }

  const valueKeys = adding ? addVariableKeys(commitValue, cancel, !!(newName.trim() || draft.trim())) : fieldKeys(enterValue, cancel);
  const namePending = !!pending?.some(({ field }) => field === "name");
  const nameField = { compact: true, spellCheck: false, autoComplete: "off", "data-variable-field": "name",
    "aria-invalid": !!nameError, "aria-describedby": nameError ? nameErrorId : undefined };
  const below = { gridColumn: "1 / -1", minWidth: 0 };
  const deleteFailed = failure?.action === "delete" && failure.problem;
  const rowError = nameError || notice || (deleteFailed && (deleteFailed.reason === "inUse"
    ? "사용 중이라 삭제할 수 없습니다. 사용처의 값을 먼저 바꾸세요." : expressionProblem(deleteFailed)));
  const uses = deleteFailed?.uses ?? variable?.uses ?? [];
  const listed = !wide && uses.length > 1 && (usesOpen || !!deleteFailed);
  const usesList = <VariableUses ui={ui} paths={uses} jumpToPart={jumpToPart} select={select} />;
  const controls = report => (
    <div style={{ ...spread, ...below, gap: "var(--space-1)" }}>
      {!wide && (uses.length > 1 ? <ui.Button type="button" size="sm" variant="ghost" aria-expanded={listed} style={small}
        onClick={() => setUsesOpen(open => !open)}><Icon name={listed ? "unfolded" : "folded"} size={12} />사용처 {uses.length}</ui.Button>
        : <div style={{ ...line, ...muted, maxWidth: "46%", gap: "var(--space-1)" }}><span style={{ flex: "none" }}>사용처{uses.length ? "" : " 0"}</span>
          {uses.length > 0 && usesList}</div>)}
      {report}
      <div style={{ ...line, gap: 0, flex: "none" }}>
        <ui.Button type="button" size="sm" variant="ghost" aria-label={name + " 이름 바꾸기"} disabled={disabled} style={small}
          onClick={() => { setRenaming(true); focusField("name"); }}>이름 바꾸기</ui.Button>
        <ui.Button type="button" size="sm" variant="ghost" aria-label={name + " 삭제"} disabled={disabled}
          style={{ ...small, color: "var(--id-color-danger)" }} onClick={() => remove(name)}>삭제</ui.Button>
      </div>
    </div>
  );
  const typeset = shown?.kind === "transfer" && !(adding && inline);
  const showResult = changed && !rowError && !valueProblem && (!inline || (!adding && isFormula({ kind: "number", source: draft })));
  const value = <FormulaEditor ui={ui} value={draft} candidates={candidates} problem={valueProblem} typeset={typeset}
    controls={inline && !adding ? controls : undefined} maxLines={wide ? 12 : 8}
    height={!inline ? undefined : adding || wide ? 28 : 23}
    boxStyle={!inline ? { ...below, marginBlock: adding ? 0 : "var(--space-1)" } : adding ? undefined : { gridColumn: 2, gridRow: 1 }}
    textAlign={inline && !adding && !wide ? "end" : undefined}
    aria-label={adding ? "새 변수 수식 또는 값" : name + " 수식 또는 값"} placeholder={adding ? "수식/값" : undefined}
    title="Enter 적용 · Shift+Enter 줄바꿈 · Esc 취소 · Ctrl+Space 이름·함수"
    data-variable-name={name} data-circuit-draft={changed || undefined} readOnly={disabled}
    onChange={value => { editedSinceFocus.current = true; updateInput("draft", value); }}
    onFocus={() => { editedSinceFocus.current = false; }}
    onBlur={adding ? undefined : event => {
      if (editedSinceFocus.current && !keepDraft(event.relatedTarget)) leave(commitValue);
    }}
    onKeyDown={valueKeys}>
    {rowError && <span role="alert" id={nameErrorId} title={rowError} style={{ ...errorStyle, ...oneLine }}>{rowError}</span>}
    {blocks.size ? Array.from(blocks, id => <ui.Button key={id} type="button" size="sm" variant="ghost"
      style={{ ...small, justifySelf: "start", paddingInline: 0 }} onClick={() => jumpToPart(id)}>{id} 보기</ui.Button>)
      : typeset ? <TransferResult ui={ui} variable={shown} variables={preview?.response?.variables ?? variables}
      names={panels.showVariableNames} updatePanels={updatePanels} />
      : showResult && <div
        title={`미리보기 ${variableResult(shown)}`} style={{ ...line, ...oneLine, gap: "var(--space-1)" }}>
        <span style={{ ...muted, ...oneLine }}>미리보기</span>
        <span style={{ fontVariantNumeric: "tabular-nums" }}>{variableResult(shown)}</span>
      </div>}
  </FormulaEditor>;

  if (adding) return <section ref={root} aria-label="새 변수" data-variable-add="" onPaste={disabled ? undefined : paste}
    style={{ display: "grid", flex: "none", alignItems: "center", gap: "var(--space-1)", fontSize: "var(--font-size-sm)",
      gridTemplateColumns: `minmax(0, ${wide ? "24%" : "2fr"}) auto minmax(0, ${wide ? "1fr" : "3fr"})` }}>
    <div style={inline ? { minWidth: 0 } : below}>
      <ui.Input {...nameField} aria-label="새 변수 이름" placeholder="+ 새 이름" style={newName ? mono : undefined}
        value={newName} readOnly={disabled} data-circuit-draft={!!newName || undefined}
        onChange={event => updateInput("newName", event.target.value)}
        onKeyDown={addVariableKeys(() => focusField("value"), cancel)} />
    </div>
    {inline && <span aria-hidden="true" style={{ ...muted, ...mono }}>=</span>}
    {value}
  </section>;

  const nameShown = renaming || namePending || rename !== name || !!renameError;
  return <>
    <div role="gridcell" style={{ minWidth: 0 }}>{nameShown
      ? <ui.Input {...nameField} ref={nameInput} aria-label={name + " 이름"} title="Enter로 이름 바꾸기, Esc로 취소" value={rename}
        style={{ ...mono, height: 23, paddingInline: "var(--space-1)" }}
        data-variable-name={name} data-circuit-draft={rename !== name || undefined} readOnly={disabled || namePending}
        onChange={event => updateName(event.target.value)}
        onBlur={event => {
          if (keepDraft(event.relatedTarget)) return;
          if (nameEditedSinceFocus.current) leave(() => submitName(false));
          else if (!renameError) closeName(false);
        }}
        onKeyDown={namePending ? undefined : fieldKeys(() => submitName(true), () => { updateName(name); closeName(true); })} />
      : <RowName name={name} variable={variable} selected />}</div>
    <div role="gridcell" ref={root} onPaste={disabled ? undefined : paste} style={{ display: "contents" }}>
      {wide && !inline && <SourceText source={source} />}
      {value}
      {!wide && !inline && <Result variable={variable} />}
      {!inline && controls()}
      {listed && <div style={{ ...below, maxHeight: "6rem", overflow: "auto" }}>{usesList}</div>}
    </div>
    {wide && <Result variable={variable} wide role="gridcell" />}
    {wide && <div role="gridcell" style={{ gridColumn: 4, gridRow: 1, minWidth: 0 }}><VariableUses ui={ui} paths={variable.uses} jumpToPart={jumpToPart} select={select} /></div>}
  </>;
}

function PasteReview({ ui, context, variables, rows, disabled, apply, close }) {
  const edits = React.useMemo(() => pastedVariableEdits(variables, rows), [variables, rows]);
  const [checked, setChecked] = React.useState(null);
  const { adapter, document, in: scope, revision } = context;
  React.useEffect(() => {
    let live = true;
    checkPastedEdits(edits, ops => adapter.call("preview", { document, in: scope, expectedRevision: revision, ops })
      .then(() => null, problem => problem)).then(result => { if (live) setChecked({ edits, ...result }); });
    return () => { live = false; };
  }, [adapter, edits, document, scope, revision]);
  const result = checked?.edits === edits ? checked : null;
  const refused = result && (result.problems.size > 0 || result.other);
  const ready = result && !refused && edits.ops.length > 0 && !disabled;
  const count = change => edits.rows.filter(row => row.change === change).length;
  const summary = [["added", "추가"], ["changed", "값 변경"], ["same", "그대로"]]
    .filter(([change]) => count(change)).map(([change, label]) => `${label} ${count(change)}`).join(" · ");

  const status = refused ? "틀린 줄이 있어 적용하지 않습니다. 고쳐서 다시 붙여넣으세요." : result ? summary : "확인하는 중…";
  return <section tabIndex={-1} data-variable-review="" aria-label="붙여넣은 변수 확인" style={{ display: "flex", flexDirection: "column", gap: "var(--space-1)", outline: "none", flex: "0 1 auto", minHeight: "10rem" }}
    onKeyDown={event => {
      if (isComposing(event)) return;
      if (event.key === "Escape") close();
      if (event.key === "Enter" && ready && !event.target.closest("button")) {
        event.preventDefault();
        apply(edits.ops);
      }
    }}>
    <strong style={{ fontSize: "var(--font-size-sm)" }}>붙여넣은 변수 {rows.length}줄</strong>
    <div style={line}>
      <span role="status" title={status} style={{ ...(refused ? errorStyle : muted), ...oneLine }}>{status}</span>
      {result?.other && <span role="alert" title={expressionProblem(result.other)} style={{ ...errorStyle, ...oneLine }}>{expressionProblem(result.other)}</span>}
    </div>
    <ul aria-label="붙여넣은 줄" style={{ margin: 0, padding: 0, listStyle: "none", overflow: "auto", minHeight: 0, maxHeight: "20rem",
      border, borderRadius: "var(--id-radius-sm)" }}>
      {edits.rows.map(({ line: at, name, op, change, previous }) => {
        const problem = result?.problems.get(at);
        const reason = problem && `${at}번째 줄${name ? ` (${name})` : ""}: ${problem.start === undefined ? problem.message
          : "수식 " + problemText(problem, String(op.value)).replace(/^1줄 /, "")}`;
        return <li key={at} data-paste-change={problem ? "refused" : change} style={{ ...cell, ...stack, gap: 0, fontSize: "var(--font-size-sm)",
          ...(problem && { background: "var(--id-color-surface-danger)" }) }}>
          <div style={spread}>
            <span style={{ ...oneLine, ...mono }}>{name || `${at}번째 줄`}</span>
            {!problem && <span style={{ ...muted, flex: "none", ...(change === "changed" && { color: "var(--id-color-warning)" }) }}>
              {{ added: "추가", changed: "값 변경", same: "그대로" }[change]}</span>}
          </div>
          {change === "changed" && <span style={{ ...muted, ...mono, ...oneLine }} title={previous}>{previous} →</span>}
          {reason ? <span role="alert" style={{ ...errorStyle, ...oneLine }} title={reason + " · " + op.value}>{reason}</span>
            : <span style={{ ...muted, ...mono, ...oneLine, height: "1lh" }} title={String(op.value)}>{String(op.value)}</span>}
        </li>;
      })}
    </ul>
    <div style={{ ...line, justifyContent: "end" }}>
      <ui.Button type="button" size="sm" onClick={close}>취소 (Esc)</ui.Button>
      <ui.Button type="button" size="sm" variant="default" disabled={!ready} onClick={() => apply(edits.ops)}>적용 (Enter)</ui.Button>
    </div>
  </section>;
}

function RowName({ name, variable, relation, state, selected }) {
  return <span style={{ ...line, ...(selected && { color: "var(--id-color-text-selected)" }) }} data-variable-head="">
    <span style={{ ...mono, ...oneLine, ...(selected && { fontWeight: "bold" }) }} title={name}>{name}</span>
    {isFormula(variable) && <span title="수식" aria-label="수식" style={{ ...muted, ...mono, fontStyle: "italic", flex: "none" }}>fx</span>}
    {relation && <span style={{ ...muted, flex: "none", color: "var(--id-color-interaction)" }}>{relation}</span>}
    {state && <span style={{ ...muted, flex: "none", color: state === "오류" ? "var(--id-color-danger)" : "var(--id-color-warning)" }}>{state}</span>}
  </span>;
}

const blockValueStyle = variable => variable?.block && (variable.assigned
  ? { fontWeight: "var(--font-weight-semibold)" } : { color: muted.color });

const SourceText = ({ source, role, variable }) => <span role={role} title={source} data-variable-head=""
  style={{ gridColumn: 2, gridRow: 1, ...oneLine, ...mono, ...blockValueStyle(variable) }}>{source}</span>;

const Result = ({ variable, wide, role }) => <span role={role} data-variable-head=""
  style={{ gridColumn: wide ? 3 : 2, gridRow: 1, textAlign: "end", ...oneLine, fontVariantNumeric: "tabular-nums",
    ...blockValueStyle(variable) }}>{variableResult(variable)}</span>;

const WIDE_COLUMNS = "24% minmax(0, 1fr) 7.5rem 28%";

// Typing changes only the selected row. The others keep their props, so a long list is not drawn again.
const VariableRow = React.memo(function VariableRow({ ui, wide, name, variable, relation, state, tabbable, added, editor, jumpToPart, select }) {
  const { block } = variable;
  return <div role="row" aria-selected={!!editor} tabIndex={tabbable ? 0 : -1} data-variable-row={block ? block + "/" + name : name} data-variable-added={added || undefined}
    style={{ display: "grid", alignItems: "center", columnGap: "var(--space-2)", fontSize: "var(--font-size-sm)", cursor: "default",
      gridTemplateColumns: wide ? WIDE_COLUMNS : editor && isPlainNumber(variable) ? "minmax(0, 9fr) minmax(0, 11fr)" : "minmax(0, 1fr) fit-content(50%)",
      padding: block && !wide ? "2px var(--space-2) 2px 26px" : `${wide ? "var(--space-1)" : editor ? "1px" : "2px"} var(--space-2)`,
      ...(wide && { borderBottom: border }), ...(block && { minHeight: 25, scrollMarginBlock: 30 }),
      ...(editor && { background: "var(--id-color-surface-selected)" }),
      ...(block && editor && { boxShadow: "inset 3px 0 0 var(--id-color-accent)" }),
      ...(added && { boxShadow: "inset var(--space-1) 0 0 var(--id-color-accent)" }) }}>
    {editor ?? <>
      <div role="gridcell" style={{ minWidth: 0 }}><RowName {...{ name, variable, relation, state }} /></div>
      {wide && <SourceText source={String(variable.source)} role="gridcell" variable={variable} />}
      <Result variable={variable} wide={wide} role="gridcell" />
      {wide && <div role="gridcell" style={block ? oneLine : { minWidth: 0 }}>{block ?? <VariableUses {...{ ui, jumpToPart, select }} paths={variable.uses} />}</div>}
    </>}
  </div>;
});

function GroupToggle({ ui, kind, count, open, searching, updatePanels }) {
  const label = GROUP_LABELS[kind];
  return <ui.Button type="button" variant="ghost" size="sm" aria-expanded={open} aria-label={label + (open ? " 접기" : " 펼치기")} disabled={searching}
    style={{ ...muted, ...line, gap: "var(--space-1)", width: "100%", justifyContent: "start", paddingInline: "var(--space-1)",
      background: "var(--id-color-surface-subtle)", borderRadius: 0 }}
    onClick={() => updatePanels(view => ({ collapsedVariables: toggleGroup(view.collapsedVariables, kind) }))}>
    <Icon name={open ? "unfolded" : "folded"} size={14} />{label} <span>{count}</span>
  </ui.Button>;
}

// The layout already contains the numeric keys and evaluated values for each instance.
// A closed block needs only a count. Build fields only for the row being edited.
function blockGroups(sheet, query, expanded, history) {
  const lower = query.trim().toLowerCase();
  const matches = text => text.toLowerCase().includes(lower);
  const groups = [];
  for (const [id, part] of Object.entries(sheet.document.parts)) {
    if (part.type !== "subcircuit") continue;
    const resolved = ownEntry(sheet.layout.resolvedParameters, id);
    const names = Object.keys(resolved);
    const whole = !lower || [id, part.definition].some(text => lower.length > 1 ? matches(text) : text.toLowerCase() === lower);
    const found = whole ? names : names.filter(matches);
    if (!found.length) continue;
    // The scoped edit history gives the same identity through rename, undo and redo.
    const owner = partFieldOwner(id, history);
    const open = !!lower || expanded.includes(owner);
    const rows = open ? found.sort((a, b) => a.localeCompare(b, "en")).map(name => {
      const assigned = Object.hasOwn(part.parameters, name);
      const source = assigned ? part.parameters[name] : sheet.rootDocument.subcircuits[part.definition].variables[name];
      return { name, row: id + "/" + name, block: id, kind: "number", assigned, source, value: resolved[name] };
    }) : [];
    groups.push({ id, owner, part, resolved, open, count: found.length, assigned: Object.keys(part.parameters).length, rows });
  }
  return groups.sort((a, b) => a.id.localeCompare(b.id, "en"));
}

function BlockToggle({ ui, group, current, searching, toggle, wide }) {
  const { id, part, count, assigned, open } = group;
  const label = id + " " + part.definition;
  return <div role="row" style={wide ? undefined : { position: "sticky", top: 0, zIndex: 1 }}>
    <div role="gridcell" aria-colspan={wide ? 4 : 2}>
      <ui.Button type="button" size="sm" variant="ghost" aria-expanded={open} aria-disabled={searching}
        aria-label={label + " 변수 " + count + "개" + (assigned ? " · " + assigned + "개 지정" : "")}
        title={label} onClick={() => { if (!searching) toggle(); }}
        style={{ ...line, gap: "var(--space-1)", width: "100%", height: 28, paddingInline: "var(--space-2)",
          borderRadius: 0, borderTop: border, background: "var(--id-color-surface-subtle)",
          ...(current && { boxShadow: "inset 3px 0 var(--id-color-accent)" }) }}>
        <Icon name={open ? "unfolded" : "folded"} size={14} />
        <strong style={oneLine}>{id}</strong>
        <span style={{ ...oneLine, ...muted, marginRight: "auto" }}>{part.definition}</span>
        {!!assigned && <span style={{ ...muted, color: "var(--id-color-interaction)", flex: "none" }}>{assigned}개 지정</span>}
        <span style={muted}>{count}</span>
      </ui.Button>
    </div>
  </div>;
}

function BlockEditor({ ui, sheet, context, group, variable, name, wide, disabled, blockFields, leave, exit }) {
  const { id, owner, part, resolved } = group;
  const { restoreVersion, editValue, partEdit, save, restoreEdit } = blockFields;
  const field = React.useMemo(() => shownFields(sheet, id).find(field => field.name === name), [sheet, id, name]);
  const assigned = field.value !== undefined;
  // A default formula can depend on other values overridden in this very block.
  const reset = useEditPreview(context, assigned ? field.operations(null, part.parameters, id) : null);
  const base = ownEntry(ownEntry(reset?.response?.resolvedParameters, id), name);
  const defaultValue = !assigned ? variableResult(variable) : Number.isFinite(base) ? formatSI(base, { space: true })
    : sheet.rootDocument.subcircuits[part.definition].variables[name];
  const scope = { owner: id, fieldOwner: owner, owners: [owner], document: sheet.document, restoreVersion,
    variableRename: sheet.variableRename, editValue: (ops, applied) => editValue(id, ops, applied), nextInputs: partEdit?.nextInputs };
  const [focused, setFocused] = React.useState(false);
  const store = React.useContext(RefusedDrafts);
  // Don't briefly clear a selected refusal while the inline editor takes over.
  const mirror = React.useSyncExternalStore(store.subscribe, () => store.blockText(owner, name));
  const label = id + " " + name + " 값";
  const props = { compact: true, size: 1, "aria-label": label, "data-variable-field": "value",
    placeholder: assigned ? undefined : defaultValue, style: { textAlign: wide ? "start" : "end", paddingInline: "var(--space-1)",
      ...(wide && blockValueStyle(variable)) } };
  const below = { gridColumn: "1 / -1", minWidth: 0 };
  const expanded = !wide && isFormula(variable);
  const render = ({ input, draft, shown, change, submit, error, resultText, hasDraft }) => <>
    <div role="gridcell" style={expanded ? below : { minWidth: 0, gridColumn: 2, gridRow: 1 }}>
      <ui.Input {...props} ref={input} value={hasDraft ? draft : mirror ?? shown}
          readOnly={disabled || (!!partEdit && !focused)} aria-invalid={!!error}
          data-circuit-draft={draft !== shown || undefined} title={resultText || undefined}
          onChange={event => change(event.target.value)}
          onFocus={() => setFocused(true)}
          onBlur={() => { setFocused(false); leave(submit); }}
          onKeyDown={event => {
            if (isComposing(event)) return;
            const modifier = event.ctrlKey || event.metaKey;
            if (modifier && event.key.toLowerCase() === "s") {
              event.preventDefault();
              save();
            } else if (modifier && event.key.toLowerCase() === "z" && draft === shown) {
              event.preventDefault();
              restoreEdit(event.shiftKey ? "redo" : "undo");
            } else fieldKeys(() => { submit(); input.current.select(); }, () => { change(null); exit(); })(event);
          }} />
    </div>
    <div style={{ ...below, ...spread, gap: 0, minHeight: 22 }}>
      <div style={{ flex: 1, minWidth: 0 }}>
        <Guidance error={[error, reset?.error && "기본값 확인 실패 · " + expressionProblem(reset.error)].filter(Boolean).join(" · ")}
          hint={`${id}만 바뀜 · 기본값 ${defaultValue}`} />
      </div>
      {assigned && <ui.Button type="button" size="sm" variant="ghost" style={small} onPointerDown={event => event.preventDefault()}
        disabled={disabled || !!partEdit} onClick={() => { change(""); submit(); input.current.focus(); }}>기본값으로</ui.Button>}
    </div>
  </>;
  return <>
    <div role="gridcell" style={{ minWidth: 0 }}><RowName name={name} variable={variable} selected /></div>
    {(wide || expanded) && <Result variable={variable} wide={wide} role="gridcell" />}
    {wide && <span role="gridcell" style={{ ...oneLine, gridColumn: 4, gridRow: 1 }}>{id}</span>}
    <ParameterField ui={ui} field={field} scope={scope} context={context} resolved={resolved[name]} inline={render} />
  </>;
}

/** The latest function under one identity, for memoized rows. */
function useLatest(run) {
  const latest = React.useRef(run);
  latest.current = run;
  return React.useCallback((...args) => latest.current(...args), []);
}

export function VariablePanel({ ui, panels, updatePanels, sheet, history, adapter, wide, togglePlacement, disabled, edits,
  jumpToPart, drafts, changeDraft, selection, setSelection, returning, returned, blockFields }) {
  const variables = sheet.layout.variables;
  const block = selection?.includes("/") ? selection.split("/")[0] : undefined;
  const name = block || ownEntry(variables, selection) ? selection : undefined;
  const context = { adapter, ...scopedRequest(sheet), revision: sheet.revision };
  const root = React.useRef(null);
  const list = React.useRef(null);
  const focusedField = React.useRef(null);
  const press = React.useRef(null);
  const keys = React.useMemo(() => variableRowKeys(history, sheet.scope), [history, sheet.scope]);
  const [catalog, setCatalog] = React.useState(null);
  const [query, setQuery] = React.useState("");
  const [expanded, setExpanded] = React.useState(() => block ? [partFieldOwner(block, blockFields.history)] : []);
  function expand(id) {
    const owner = partFieldOwner(id, blockFields.history);
    setExpanded(current => current.includes(owner) ? current : [...current, owner]);
  }
  const [added, setAdded] = React.useState([]);
  // The row that took the focus of a deleted one, without being selected.
  const [neighbor, setNeighbor] = React.useState(undefined);
  // Rows waiting for review stay with the new variable's draft, so a refusal finds them after a view change.
  const { pasted } = drafts.get(undefined) ?? {};
  const setPasted = rows => changeDraft(undefined, undefined, previous => ({ ...previous, pasted: rows ?? undefined }));
  // What the next render shows and focuses, once its rows and fields exist. Without a row it is the new variable's field.
  const [target, setTarget] = React.useState({ row: name, focus: name ? "value" : "name" });
  const related = React.useMemo(() => name && !block ? relatedVariables(variables, name) : new Map(), [variables, name, block]);
  const groups = React.useMemo(() => variableGroups(variables, query), [variables, query]);
  const blocks = React.useMemo(() => blockGroups(sheet, query, expanded, blockFields.history), [sheet, query, expanded, blockFields.history]);
  const searching = !!query.trim();
  const grouped = Object.values(variables).some(({ kind }) => kind === "transfer");
  const isOpen = kind => searching || !grouped || !panels.collapsedVariables.includes(kind);
  const visible = groups.flatMap(({ kind, names }) => isOpen(kind) ? names : []).concat(blocks.flatMap(group => group.rows.map(item => item.row)));
  const tabbable = [name, neighbor].find(row => visible.includes(row)) ?? visible[0];

  React.useEffect(() => {
    // The formula fields work without the list when an older core cannot supply it.
    adapter.call("functions").then(setCatalog, () => {});
  }, [adapter]);

  React.useLayoutEffect(() => {
    // A refused save or run asks for its field ahead of anything the panel wanted.
    const next = returning ? { row: returning.name, focus: returning.field, caret: true } : target;
    if (!next) {
      // A row can move or disappear even on a disk refresh, outside the command queue.
      // Keep typing off the drawing without redirecting it to another value or search.
      const field = focusedField.current;
      if (field && document.activeElement === document.body) {
        // The search may still match the old block name. Reveal the same value, if it exists.
        if (block && searching && !visible.includes(name)
          && ownEntry(ownEntry(sheet.layout.resolvedParameters, block), name.split("/")[1]) !== undefined) {
          setQuery("");
          setTarget({ row: name, focus: "value" });
          return;
        }
        (field.isConnected ? field : list.current).focus({ preventScroll: true });
      }
      return;
    }
    const { focus, top, caret, ifLost } = next;
    // A renamed row is still the selected one.
    const at = next.selected ? name : next.row;
    if (at?.includes("/") && !visible.includes(at)) {
      const [id, key] = at.split("/");
      if (ownEntry(ownEntry(sheet.layout.resolvedParameters, id), key) !== undefined) {
        setQuery("");
        expand(id);
        return;
      }
    }
    const kind = ownEntry(variables, at)?.kind;
    if (kind && !visible.includes(at)) {
      // A search or a folded group hides it. Show the row first.
      if (!groups.some(({ names }) => names.includes(at))) setQuery("");
      return updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => id !== kind) }));
    }
    setTarget(null);
    if (returning) returned();
    if (ifLost && document.activeElement !== document.body) return;
    const row = at === undefined ? undefined : list.current.querySelector(`[data-variable-row="${CSS.escape(at)}"]`);
    // The previous row closing above must not move the row away from the pointer.
    if (row && top !== undefined) list.current.scrollTop += row.getBoundingClientRect().top - top;
    row?.scrollIntoView({ block: "nearest" });
    const field = focus === "row" ? row : focus === "review" ? root.current.querySelector("[data-variable-review]")
      : focus && (at === undefined ? root.current.querySelector("[data-variable-add]") : row)?.querySelector(`[data-variable-field="${focus}"]`);
    field?.focus({ preventScroll: !wide });
    if (!caret || at?.includes("/")) field?.select?.();
  }, [target, returning, visible]);

  const select = useLatest((next, focus = "value", top) => {
    if (next?.includes("/")) expand(next.split("/")[0]);
    setSelection(next);
    setTarget({ row: next, focus, top });
  });
  const jump = useLatest(jumpToPart);

  // Show where the new rows went without taking focus from the next name.
  function revealAdded(names) {
    setAdded(names);
    setTarget({ row: names[0] });
  }

  function paste(event) {
    const cells = event.target.dataset.variableField !== "value";
    const rows = pastedVariableRows(event.clipboardData.getData("text/plain"), cells);
    if (!rows) return;
    event.preventDefault();
    setPasted(rows);
    setTarget({ focus: "review" });
  }

  async function applyPaste(ops) {
    const result = await edits.paste(pasted, ops);
    if (!result || result.problem) return;
    revealAdded(ops.map(op => op.name));
    root.current?.querySelector('[data-variable-add] [data-variable-field="name"]').focus();
  }

  // The row goes with its focus. Hand that to the next one, so the keyboard goes on from there.
  async function remove(name) {
    const at = visible.indexOf(name);
    const row = visible[at + 1] ?? visible[at - 1];
    const result = await edits.remove(name);
    if (!result || result.problem) return;
    setNeighbor(row);
    setTarget({ row, focus: row ? "row" : "name", ifLost: true });
  }

  // The outcome of a field left by this press can move the rows. Send it on release, or the click would miss.
  function holdEdits(event) {
    const held = press.current = [];
    const view = event.currentTarget.ownerDocument.defaultView;
    const ends = ["pointerup", "pointercancel"];
    const release = () => {
      for (const type of ends) view.removeEventListener(type, release, true);
      if (press.current === held) press.current = null;
      for (const submit of held) submit();
    };
    for (const type of ends) view.addEventListener(type, release, true);
  }

  function onListKey(event) {
    const row = event.target.dataset.variableRow;
    if (row === undefined || event.ctrlKey || event.metaKey || event.altKey) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    const next = step ? visible[visible.indexOf(row) + step] : ["Enter", " ", "F2"].includes(event.key) ? row : undefined;
    if (!step && next === undefined) return;
    event.preventDefault();
    if (next !== undefined) select(next, step ? "row" : "value");
  }

  function onListClick({ target }) {
    const row = target.closest("[data-variable-row]");
    const at = row?.dataset.variableRow;
    // Around the selected row's fields only its name and result go back to the value.
    if (!row || target.closest("button") || (at === name && !target.closest("[data-variable-head]"))) return;
    select(at, "value", row.getBoundingClientRect().top);
  }

  function renderBlock(group) {
    const { id } = group;
    const stop = group.rows.find(variable => variable.row === tabbable) ?? group.rows[0];
    return <React.Fragment key={group.owner}>
      <BlockToggle {...{ ui, group, wide, searching }} current={blockFields.selectedId === id} toggle={() => {
        if (block === id) setSelection(undefined);
        setExpanded(current => toggleGroup(current, group.owner));
      }} />
      {group.rows.map(variable => <VariableRow key={variable.name} {...{ ui, wide, variable }} name={variable.name} tabbable={variable === stop}
        editor={variable.row === name ? <BlockEditor {...{ ui, sheet, context, group, variable, wide, disabled, blockFields }}
          name={variable.name} leave={editing.leave} exit={() => select(variable.row, "row")} /> : undefined} />)}
    </React.Fragment>;
  }

  const draftState = name => {
    const draft = drafts.get(name);
    return !draft ? undefined : draft.failure?.action === "edit" || draft.renameError ? "오류" : draft.failure ? undefined : "입력 중";
  };
  const editing = { ui, wide, panels, updatePanels, context, catalog, variables, disabled, edits, drafts, changeDraft,
    jumpToPart: jump, select, revealAdded, paste, remove, leave: submit => press.current ? press.current.push(submit) : submit() };
  const renderRow = row => <VariableRow key={keys.get(row) ?? row} {...{ ui, wide, select }} jumpToPart={jump} name={row} variable={variables[row]}
    tabbable={row === tabbable} relation={related.get(row)} added={added.includes(row)} state={row === name ? undefined : draftState(row)}
    editor={row === name ? <VariableEditor {...editing} name={name} focusField={focus => setTarget({ selected: true, focus })} /> : undefined} />;

  return <div ref={root} onPointerDownCapture={holdEdits}
    style={{ display: "flex", flexDirection: "column", gap: "var(--space-2)", flex: 1, minHeight: 0 }}>
    <style>{katexCss}</style>
    <div style={spread}>
      <h3 style={{ margin: 0, whiteSpace: "nowrap" }}>변수 <span style={{ ...muted, fontWeight: "normal" }}>{Object.keys(variables).length}</span></h3>
      <ui.Button type="button" size="sm" variant="ghost" data-variable-placement=""
        onClick={() => { togglePlacement(); setTarget({ row: name, focus: name ? "value" : "name" }); }}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>
    </div>
    <div style={{ position: "relative", flex: "none" }}>
      <span style={{ ...muted, position: "absolute", insetBlock: 0, left: "var(--space-2)", display: "flex", alignItems: "center", pointerEvents: "none" }}>
        <Icon name="search" size={14} /></span>
      <ui.Input compact aria-label="변수 찾기" placeholder="찾기 · Enter로 값 고치기" style={{ paddingInlineStart: "calc(var(--space-3) + 14px)" }}
        value={query} spellCheck={false} autoComplete="off"
        onFocus={event => event.currentTarget.select()} onPaste={disabled ? undefined : paste}
        onChange={event => { setQuery(event.target.value); if (block) setSelection(undefined); }}
        onKeyDown={fieldKeys(() => {
          const first = groups[0]?.names[0] ?? blocks[0]?.rows[0]?.row;
          if (first) select(first);
        }, () => setQuery(""))} />
    </div>
    <VariableEditor {...editing} focusField={focus => setTarget({ focus })} />
    {pasted && <PasteReview {...{ ui, context, variables, disabled }} rows={pasted} apply={applyPaste}
      close={() => { setPasted(null); setTarget({ focus: "name" }); }} />}
    <div ref={list} role="grid" tabIndex={-1} aria-label="회로 변수" onClick={onListClick} onKeyDown={onListKey}
      onFocusCapture={event => { focusedField.current = event.target.matches("[data-variable-field]") ? event.target : null; }}
      onBlurCapture={event => { if (event.relatedTarget) focusedField.current = null; }}
      style={{ flex: 1, minHeight: "4rem", overflow: "auto", border, borderRadius: "var(--id-radius-sm)" }}>
      {wide && <div role="row" style={{ display: "grid", gridTemplateColumns: WIDE_COLUMNS, columnGap: "var(--space-2)", position: "sticky", top: 0, zIndex: 2,
        padding: "var(--space-1) var(--space-2)", borderBottom: border, background: "var(--id-color-surface-subtle)", fontSize: "var(--font-size-sm)", fontWeight: "bold" }}>
        {["이름", "수식/값", "계산 결과 (SI)", "사용처"].map((label, index) =>
          <span key={label} role="columnheader" style={{ whiteSpace: "nowrap", textAlign: index === 2 ? "end" : "start" }}>{label}</span>)}
      </div>}
      {/* One flat list. A row that changes its group keeps its field and focus. */}
      {groups.flatMap(({ kind, names }) => [
        grouped && <div key={"group-" + kind} role="row"><div role="gridcell" aria-colspan={wide ? 4 : 2}><GroupToggle {...{ ui, kind, searching, updatePanels }}
          open={isOpen(kind)} count={names.length} /></div></div>,
        ...(isOpen(kind) ? names.map(renderRow) : []),
      ])}
      {blocks.map(renderBlock)}
      {!groups.length && !blocks.length && <p style={{ ...muted, margin: "var(--space-2)" }}>{searching ? "맞는 변수가 없습니다."
        : "위에 이름과 값을 입력하세요. ‘이름 = 수식’ 여러 줄을 붙여넣을 수도 있습니다."}</p>}
    </div>
  </div>;
}
