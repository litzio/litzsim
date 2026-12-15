import React from "react";
import { PARAMETER_LABELS, formatSI } from "./parts.js";
import { duplicateVariableName, expressionProblem, variableEdit } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";
import { ownEntry, scopedRequest } from "./subcircuits.js";
import { variableRowKeys } from "./field-edits.js";
import { useFieldCommit } from "./field-commit.jsx";

const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const errorStyle = { ...muted, color: "var(--id-color-danger)" };
const border = "var(--border-width) solid var(--id-color-border)";
const field = { display: "grid", gap: "var(--space-1)", minWidth: 0 };
const cell = { padding: "var(--space-2)", borderBottom: border, verticalAlign: "top", overflowWrap: "anywhere" };
const numberCell = { ...cell, textAlign: "end", fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" };
const actionCell = { ...cell, textAlign: "end", paddingInline: "var(--space-1)" };

function VariableUses({ ui, paths, jumpToPart }) {
  if (!paths.length) return <span style={muted}>—</span>;
  const decode = text => text.replaceAll("~1", "/").replaceAll("~0", "~");
  return <ul aria-label="직접 사용처" style={{ margin: 0, padding: 0, listStyle: "none" }}>
    {paths.map(path => {
      const [, section, target, , key] = path.split("/").map(decode);
      const label = key ? [target, PARAMETER_LABELS[key] ?? key].join(" · ") : target;
      return <li key={path} title={section === "parts" ? undefined : path}>{section === "parts" ? <ui.Button type="button" size="sm" variant="ghost"
        title={label} style={{ paddingInline: 0, maxWidth: "100%" }}
        onClick={() => jumpToPart(target)}><span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{label}</span></ui.Button>
        : <span style={muted}>{section === "variables" ? target : path}</span>}</li>;
    })}
  </ul>;
}

const keepDraft = target => target?.closest?.("[data-editor-rail], [data-variable-placement], [data-left-panel-resize]");

function renameProblem(problem) {
  const { message, path } = problem;
  if (message === "Variable name already exists") return duplicateVariableName;
  if (message === "Invalid or reserved variable name") return "예약어이거나 변수 이름 규칙에 맞지 않습니다.";
  if (message === "Ambiguous math function name") return "수식 블록의 입력이나 시각 이름과 겹칩니다. " + path;
  if (message?.startsWith("Ambiguous unit")) return "수식의 단위와 겹칩니다. " + path;
  return expressionProblem(problem);
}

function VariableName({ ui, name, variable, disabled, commit, drafts, changeDraft }) {
  const { rename = name, renameError } = drafts.get(name) ?? {};
  const errorId = React.useId();
  const { run, clear } = useFieldCommit();
  const editing = React.useRef(false);
  const [pending, setPending] = React.useState(false);
  const changed = rename !== name;

  React.useLayoutEffect(() => {
    if (!drafts.has(name)) {
      editing.current = false;
      clear();
    }
  }, [drafts, name, clear]);

  function update(value) {
    clear();
    editing.current = value !== name;
    changeDraft(name, variable, previous => ({ ...previous, rename: value, renameError: null }));
  }

  function submit() {
    if (!changed || pending) return;
    editing.current = false;
    setPending(true);
    run(async () => {
      try {
        const result = await commit([{ op: "renameVariable", name, newName: rename }]);
        if (result?.problem) changeDraft(name, variable, previous => previous.rename !== rename ? previous
          : { ...previous, renameError: renameProblem(result.problem) }, true);
        return !!result && !result.problem;
      } finally {
        setPending(false);
      }
    });
  }

  return <>
    <ui.Input aria-label={name + " 이름"} title="Enter로 적용, Esc로 취소" value={rename}
      aria-invalid={!!renameError} aria-describedby={renameError ? errorId : undefined}
      data-variable-name={name} data-circuit-draft={changed || undefined}
      readOnly={disabled || pending} spellCheck={false} autoComplete="off"
      onChange={event => update(event.target.value)}
      onBlur={event => { if (editing.current && !keepDraft(event.relatedTarget)) submit(); }}
      onKeyDown={event => {
        if (event.nativeEvent.isComposing || pending) return;
        if (event.key === "Enter") { event.preventDefault(); submit(); }
        if (event.key === "Escape") update(name);
      }} />
    {renameError && <span role="alert" id={errorId} style={errorStyle}>{renameError}</span>}
  </>;
}

function VariableRow({ ui, context, variables, name, disabled, commit, jumpToPart, addNameInput, drafts, changeDraft }) {
  const adding = name === undefined;
  const variable = ownEntry(variables, name);
  const source = adding ? "" : String(variable.source);
  const { newName = "", draft = source, attempted = false, failure, previewFailure } = drafts.get(name) ?? {};
  const { run: commitField, clear: clearCommit } = useFieldCommit();
  const valueInput = React.useRef(null);
  const editedSinceFocus = React.useRef(false);
  const pending = React.useRef(false);
  const nameErrorId = React.useId();
  const valueErrorId = React.useId();
  const deleteErrorId = React.useId();
  const changed = draft !== source;
  const baseSource = variable?.source;
  const baseValue = variable?.value;
  React.useLayoutEffect(() => {
    if (drafts.has(name)) return;
    editedSinceFocus.current = false;
    clearCommit();
  }, [baseSource, baseValue, clearCommit]);
  const intent = variableEdit(variables, name, newName, draft);
  const preview = useEditPreview(context, intent.op ? [intent.op] : null);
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
  const nameRefused = adding && problem?.message === "Invalid or reserved variable name";
  const nameError = nameRefused ? expressionProblem(problem) : (newName.trim() || attempted) && intent.nameError;
  const valueError = problem && !nameRefused ? expressionProblem(problem) : attempted && intent.valueError;
  const deleteError = failure?.action === "delete" ? expressionProblem(failure.problem) : "";
  const evaluated = ownEntry(preview?.response?.variables, intent.op?.name)?.value ?? (!changed ? variable?.value : undefined);

  function updateInput(field, value) {
    clearCommit();
    changeDraft(name, variable, previous => ({
      ...previous, [field]: value, failure: null, previewFailure: null, attempted: false, pending: false,
    }));
  }

  function cancel() {
    editedSinceFocus.current = false;
    clearCommit();
    changeDraft(name, variable, previous => !adding && previous.rename !== undefined
      ? { rename: previous.rename, renameError: previous.renameError } : undefined);
  }

  async function apply(op, action) {
    if (adding && pending.current) return false;
    if (adding) pending.current = true;
    try {
      const result = await commit([op]);
      // The current variables already supply the name error, which clears if the rename is undone.
      if (adding && result?.problem?.reason === "duplicateVariable") return false;
      if (result?.problem) {
        changeDraft(name, variable, previous => action === "edit" && !adding && previous.draft !== draft
          ? previous : { ...previous, pending: false, failure: { problem: result.problem, action } }, true);
        return false;
      }
      if (!result) return false;
      changeDraft(name, variable, previous => {
        if (action === "edit" && previous.draft !== draft) return previous;
        if (!adding && previous.rename !== undefined) return { rename: previous.rename, renameError: previous.renameError };
      });
      if (adding) addNameInput.current?.focus();
      return true;
    } finally {
      pending.current = false;
    }
  }

  function commitValue() {
    if (!changed && !adding) return;
    changeDraft(name, variable, previous => ({ ...previous, attempted: true, pending: !adding && !!intent.op }));
    if (!adding) return commitField(() => intent.op ? apply(intent.op, "edit") : false);
    if (intent.op) apply(intent.op, "edit");
    else if (intent.nameError) addNameInput.current?.focus();
  }

  return <tr>
    <td style={cell}>
      <div style={field}>
        {adding ? <ui.Input ref={addNameInput} aria-label="새 변수 이름" placeholder="새 변수 이름"
          aria-invalid={!!nameError} aria-describedby={nameError ? nameErrorId : undefined}
          value={newName} readOnly={disabled} spellCheck={false} autoComplete="off"
          data-circuit-draft={!!newName || undefined}
          onChange={event => updateInput("newName", event.target.value)}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter") { event.preventDefault(); valueInput.current?.focus(); }
            if (event.key === "Escape") cancel();
          }} /> : <VariableName {...{ ui, name, variable, disabled, commit, drafts, changeDraft }} />}
        {nameError && <span role="alert" id={nameErrorId} style={errorStyle}>{nameError}</span>}
      </div>
    </td>
    <td style={cell}>
      <div style={field}>
        <ui.Input ref={valueInput} aria-label={adding ? "새 변수 수식 또는 값" : name + " 수식 또는 값"}
          data-variable-name={name}
          placeholder={adding ? "수식/값" : undefined} title="Enter로 적용, Esc로 취소" aria-invalid={!!valueError}
          aria-describedby={valueError ? valueErrorId : undefined} value={draft}
          readOnly={disabled} spellCheck={false} autoComplete="off" data-circuit-draft={changed || undefined}
          onFocus={() => { editedSinceFocus.current = false; }}
          onChange={event => {
            editedSinceFocus.current = true;
            updateInput("draft", event.target.value);
          }}
          onBlur={adding ? undefined : event => {
            if (editedSinceFocus.current && !keepDraft(event.relatedTarget)) commitValue();
          }}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter") { event.preventDefault(); commitValue(); }
            if (event.key === "Escape") cancel();
          }} />
        {valueError && <span role="alert" id={valueErrorId} style={errorStyle}>{valueError}</span>}
      </div>
    </td>
    <td style={numberCell}>{Number.isFinite(evaluated) ? formatSI(evaluated, { space: true }) : "—"}</td>
    <td style={cell}>{!adding && <>
      <VariableUses ui={ui} paths={failure?.problem?.uses ?? variable.uses} jumpToPart={jumpToPart} />
      {deleteError && <span role="alert" id={deleteErrorId} style={errorStyle}>{deleteError}</span>}
    </>}</td>
    <td style={actionCell}>{!adding && <ui.Button type="button" size="icon" variant="ghost"
      title="변수 삭제" aria-label={name + " 삭제"} aria-describedby={deleteError ? deleteErrorId : undefined} disabled={disabled}
      onClick={() => apply({ op: "removeVariable", name }, "delete")}>×</ui.Button>}</td>
  </tr>;
}

export function VariableTable({ ui, sheet, history, adapter, wide, togglePlacement, disabled, commit, jumpToPart, drafts, changeDraft }) {
  const variables = sheet.layout.variables;
  const keys = React.useMemo(() => variableRowKeys(history, sheet.scope), [history, sheet.scope]);
  const context = { adapter, ...scopedRequest(sheet), revision: sheet.revision };
  const rowProps = { ui, context, variables, disabled, commit, jumpToPart, drafts, changeDraft };
  const addNameInput = React.useRef(null);
  React.useLayoutEffect(() => { addNameInput.current?.focus({ preventScroll: true }); }, []);
  const nameWidth = "calc(var(--layout-document-settings-label-width-narrow) - var(--space-4))";
  return <>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "var(--space-2)" }}>
      <h3 style={{ margin: 0 }}>변수</h3>
      <ui.Button type="button" size="sm" variant="ghost" data-variable-placement=""
        onClick={togglePlacement}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>
    </div>
    <table aria-label="회로 변수" style={{ width: "100%", borderCollapse: "collapse", tableLayout: "fixed" }}>
      <colgroup>
        <col style={{ width: nameWidth }} />
        <col />
        <col style={{ width: "var(--layout-document-settings-label-width-narrow)" }} />
        <col />
        <col style={{ width: "calc(var(--size-control) + 2 * var(--space-1))" }} />
      </colgroup>
      <thead style={{ background: "var(--id-color-surface-subtle)" }}>
        <tr>
          <th scope="col" style={{ ...cell, textAlign: "start" }}>이름</th>
          <th scope="col" style={{ ...cell, textAlign: "start" }}>수식/값</th>
          <th scope="col" style={numberCell}>계산 결과 (SI)</th>
          <th scope="col" style={{ ...cell, textAlign: "start" }}>사용처</th>
          <th scope="col" aria-label="행 작업" style={actionCell} />
        </tr>
      </thead>
      <tbody>
        {Object.keys(variables).map(name => <VariableRow key={keys.get(name) ?? name} name={name} {...rowProps} />)}
        <VariableRow key="add-variable" {...rowProps} addNameInput={addNameInput} />
      </tbody>
    </table>
  </>;
}
