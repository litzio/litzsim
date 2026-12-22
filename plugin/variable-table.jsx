import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import { expandedExpressionLatex, transferLatex } from "./transfer-function.js";
import { Icon } from "./properties.jsx";
import { PARAMETER_LABELS, formatSI } from "./parts.js";
import { duplicateVariableName, expressionProblem, toggleGroup, variableEdit } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";
import { ownEntry, scopedRequest } from "./subcircuits.js";
import { addRowKeys, fieldKeys, pastedRowsText, pastedVariableEdits, pastedVariableRows, variableRowKeys } from "./field-edits.js";
import { useFieldCommit } from "./field-commit.jsx";
import { FormulaEditor, formulaCandidates, formulaMode, locateProblem, needsEditor, oneLine, problemText } from "./formula-editor.jsx";

const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const errorStyle = { ...muted, color: "var(--id-color-danger)" };
const border = "var(--border-width) solid var(--id-color-border)";
const field = { display: "grid", gap: "var(--space-1)", minWidth: 0 };
const cell = { padding: "var(--space-2)", borderBottom: border, verticalAlign: "top", overflowWrap: "anywhere" };
const numberCell = { ...cell, textAlign: "end", fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" };
const actionCell = { ...cell, textAlign: "end", paddingInline: "var(--space-1)" };

const compactCell = { ...cell, paddingBlock: "var(--space-1)", verticalAlign: "middle" };
const line = { display: "flex", alignItems: "center", gap: "var(--space-2)", minWidth: 0 };
const selected = { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" };

function VariableGroup({ ui, kind, count, panels, updatePanels }) {
  const open = !panels.collapsedVariables.includes(kind);
  const label = kind === "number" ? "숫자" : "s-수식";
  const names = panels.showVariableNames;
  return <tr style={{ background: "var(--id-color-surface-subtle)" }}>
    <th colSpan={3} style={{ ...compactCell, textAlign: "start" }}>
      <div style={{ ...line, justifyContent: "space-between" }}>
        <ui.Button type="button" variant="ghost" size="sm" aria-expanded={open} aria-label={label + (open ? " 접기" : " 펼치기")}
          style={{ ...muted, ...line, background: "transparent", paddingInline: "var(--space-1)" }}
          onClick={() => updatePanels(view => ({ collapsedVariables: toggleGroup(view.collapsedVariables, kind) }))}>
          <Icon name={open ? "unfolded" : "folded"} size={14} />{label} <span>{count}</span>
        </ui.Button>
        {kind === "transfer" && <div role="group" aria-label="s-수식 보기" style={line}>
          {[false, true].map(value => <ui.Button key={String(value)} type="button" variant="ghost" size="sm"
            aria-pressed={names === value} style={{ ...muted, ...(names === value && selected) }}
            onClick={() => updatePanels(() => ({ showVariableNames: value }))}>{value ? "변수명" : "숫자"}</ui.Button>)}
        </div>}
      </div>
    </th>
    <td colSpan={2} style={compactCell} />
  </tr>;
}

// Observe the unscaled formula even while the summary is visible, including font and panel changes.
function useVariableResult({ result, variables, names, preview, focused, error, compact }) {
  const transfer = result?.kind === "transfer";
  const html = React.useMemo(() => {
    if (!transfer) return null;
    const latex = names ? expandedExpressionLatex(result.syntax, variables)
      : transferLatex(result, { compact: true, prefix: "" });
    return latex && katex.renderToString("\\displaystyle " + latex);
  }, [transfer, names, result, variables]);
  const box = React.useRef(null);
  const formula = React.useRef(null);
  const [overflow, setOverflow] = React.useState(false);
  React.useLayoutEffect(() => {
    if (!html) return;
    const measure = () => setOverflow(formula.current.getBoundingClientRect().width > box.current.getBoundingClientRect().width);
    const observer = new ResizeObserver(measure);
    observer.observe(box.current);
    observer.observe(formula.current);
    measure();
    return () => observer.disconnect();
  }, [html]);
  const number = Number.isFinite(result?.value) ? formatSI(result.value, { space: true }) : "—";
  const shortened = preview || overflow;
  const detail = preview || (focused && overflow && html);
  const equation = html && <span style={{ display: "inline-block", width: "max-content" }} dangerouslySetInnerHTML={{ __html: html }} />;
  const resultStyle = compact ? { ...numberCell, ...compactCell } : numberCell;
  const resultCell = <td style={resultStyle}>
    {transfer ? <div style={{ ...line, gap: "var(--space-1)", justifyContent: "end", fontSize: "var(--font-size-sm)" }}>
      <div ref={box} style={{ flex: 1, minWidth: 0, position: "relative", overflow: shortened ? "hidden" : "visible" }}>
        {html && <span ref={formula} aria-hidden={shortened} style={{ display: "inline-block", width: "max-content",
          ...(shortened && { position: "absolute", visibility: "hidden" }) }}>{equation}</span>}
        {(!html || shortened) && <span style={muted}>s-수식</span>}
      </div>
      <span style={{ ...muted, color: "var(--id-color-text-selected)" }}>{result.order}차</span>
    </div> : number}
  </td>;
  const detailContent = detail && <div style={line}>
    {preview && <span style={{ ...muted, flex: "none" }}>미리보기</span>}
    <div style={{ overflowX: "auto", minWidth: 0, paddingBlock: "var(--space-1)" }}>
      {transfer ? equation ?? "s-수식 " + result.order + "차" : number}
    </div>
    {preview && <span style={{ ...muted, flex: "none" }}>Enter 적용 · Esc 취소</span>}
  </div>;
  const detailRow = (detail || error) && <tr style={{ background: error ? "var(--id-color-surface-danger)" : selected.background }}>
    <td colSpan={5} style={compactCell}>
      {error || detailContent}
    </td>
  </tr>;
  return { resultCell, detailRow, detailContent };
}

function VariableUses({ ui, paths, jumpToPart, compact }) {
  if (!paths.length) return <span style={muted}>—</span>;
  const decode = text => text.replaceAll("~1", "/").replaceAll("~0", "~");
  return <ul aria-label="직접 사용처" style={{ margin: 0, padding: 0, listStyle: "none",
    ...(compact && { ...line, flexWrap: "wrap", rowGap: 0 }) }}>
    {paths.map(path => {
      const [, section, target, , key] = path.split("/").map(decode);
      const label = key ? [target, PARAMETER_LABELS[key] ?? key].join(" · ") : target;
      return <li key={path} style={{ minWidth: 0 }} title={section === "parts" ? undefined : path}>{section === "parts" ? <ui.Button type="button" size="sm" variant="ghost"
        title={label} style={{ paddingInline: 0, maxWidth: "100%" }}
        onClick={() => jumpToPart(target)}><span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{label}</span></ui.Button>
        : <span style={muted}>{section === "variables" ? target : path}</span>}</li>;
    })}
  </ul>;
}

const keepDraft = target => target?.closest?.("[data-editor-rail], [data-variable-placement], [data-left-panel-resize], [data-formula-editor]");

function renameProblem(problem) {
  const { message, path } = problem;
  if (message === "Variable name already exists") return duplicateVariableName;
  if (message === "Invalid or reserved variable name") return "예약어이거나 변수 이름 규칙에 맞지 않습니다.";
  if (message === "Ambiguous math function name") return "수식 블록의 입력이나 시각 이름과 겹칩니다. " + path;
  if (message?.startsWith("Ambiguous unit")) return "수식의 단위와 겹칩니다. " + path;
  return expressionProblem(problem);
}

function VariableName({ ui, compact, name, variable, disabled, commit, drafts, changeDraft }) {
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
    <ui.Input compact={compact} aria-label={name + " 이름"} title="Enter로 적용, Esc로 취소" value={rename}
      aria-invalid={!!renameError} aria-describedby={renameError ? errorId : undefined}
      data-variable-name={name} data-circuit-draft={changed || undefined} data-row-name=""
      readOnly={disabled || pending} spellCheck={false} autoComplete="off"
      onChange={event => update(event.target.value)}
      onBlur={event => { if (editing.current && !keepDraft(event.relatedTarget)) submit(); }}
      onKeyDown={pending ? undefined : fieldKeys(submit, () => update(name))} />
    {renameError && <span role="alert" id={errorId} style={errorStyle}>{renameError}</span>}
  </>;
}

function VariableRow({ ui, compact, names, reveal, revealAdded, added, context, variables, name, disabled, commit, jumpToPart, addNameInput, drafts, changeDraft, bar }) {
  const adding = name === undefined;
  const variable = ownEntry(variables, name);
  const source = adding ? "" : String(variable.source);
  const { newName = "", draft = source, attempted = false, failure, previewFailure, notice } = drafts.get(name) ?? {};
  const latestAdd = React.useRef(null);
  latestAdd.current = adding ? drafts.get(undefined) : null;
  const { run: commitField, clear: clearCommit } = useFieldCommit();
  const valueInput = React.useRef(null);
  const editedSinceFocus = React.useRef(false);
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
  // SPIKE #959: Korean message and place, mocked from the core's English text and byte offset.
  const located = problem && !nameRefused ? locateProblem(problem, draft) : null;
  const valueError = located ? problemText(located) : problem && !nameRefused ? expressionProblem(problem) : attempted && intent.valueError;
  const deleteError = failure?.action === "delete" ? expressionProblem(failure.problem) : "";
  const [focused, setFocused] = React.useState(false);
  const mode = formulaMode();
  const [expanded, setExpanded] = React.useState(null);
  const suppressExpand = React.useRef(false);
  const composingValue = React.useRef(false);
  const editorRef = React.useRef(null);
  const listOpen = React.useRef(false);
  const rowRef = React.useRef(null);
  const valueCell = React.useRef(null);
  const candidates = React.useMemo(() => formulaCandidates(variables, adding ? newName.trim() : name),
    [variables, adding, newName, name]);
  const candidate = ownEntry(preview?.response?.variables, intent.op?.name);
  const { resultCell, detailRow, detailContent } = useVariableResult({
    result: candidate ?? (!changed ? variable : null), variables: preview?.response?.variables ?? variables,
    names, preview: !!candidate, focused, compact,
    error: !expanded && valueError && <span role="alert" id={valueErrorId} style={errorStyle}>{valueError}</span>,
  });
  const style = compact ? compactCell : cell;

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
    const result = await commit([op]);
    if (result?.problem) {
      changeDraft(name, variable, previous => action === "edit" && previous.draft !== draft
        ? previous : { ...previous, pending: false, failure: { problem: result.problem, action } }, true);
      return false;
    }
    if (!result) return false;
    changeDraft(name, variable, previous => {
      if (action === "edit" && previous.draft !== draft) return previous;
      if (previous.rename !== undefined) return { rename: previous.rename, renameError: previous.renameError };
    });
    if (action === "edit") {
      const kind = ownEntry(result.variables, op.name)?.kind;
      if (kind && kind !== variable.kind) reveal(op.name, kind);
    }
    return true;
  }

  // The row empties as soon as it is submitted so the next name can be typed while the edit
  // waits. A refusal brings the draft back only if the row is still empty.
  async function add(op) {
    const submitted = { newName, draft };
    setExpanded(null);
    changeDraft(undefined, undefined, () => undefined);
    addNameInput.current?.focus();
    const result = await commit([op]);
    if (result && !result.problem) return revealAdded([op.name], result.variables);
    // The current variables already supply the duplicate error.
    const problem = result?.problem?.reason === "duplicateVariable" ? null : result?.problem;
    const current = latestAdd.current;
    if (current?.newName || current?.draft) {
      if (problem) changeDraft(undefined, undefined, previous => ({ ...previous,
        notice: `${submitted.newName} = ${submitted.draft}을(를) 추가하지 못했습니다. ${expressionProblem(problem)}` }));
      return;
    }
    changeDraft(undefined, undefined, () => ({ ...submitted, attempted: true,
      failure: problem && { problem, action: "edit" } }));
    if (document.activeElement === addNameInput.current
      && !(problem?.message === "Invalid or reserved variable name" || !problem)) valueInput.current?.focus();
  }

  async function paste(event) {
    const rows = pastedVariableRows(event.clipboardData.getData("text/plain"));
    if (!rows) return;
    event.preventDefault();
    const { ops, problems } = pastedVariableEdits(variables, rows);
    const report = list => changeDraft(undefined, undefined, previous => ({ ...previous, notice: pastedRowsText(list) }));
    if (problems.length) return report(problems);
    changeDraft(undefined, undefined, previous => previous?.newName || previous?.draft ? { ...previous, notice: null } : undefined);
    const result = await commit(ops);
    if (result && !result.problem) return revealAdded(ops.map(op => op.name), result.variables);
    if (!result?.problem) return;
    // Find the first row the core refuses by previewing the rows above it as well.
    for (let index = 0; index < ops.length; index += 1) {
      try {
        await context.adapter.call("preview", { document: context.document, in: context.in,
          expectedRevision: context.revision, ops: ops.slice(0, index + 1) });
      } catch (problem) {
        const { line, name } = rows.find(row => row.name === ops[index].name);
        return report([{ line, name, message: expressionProblem(problem) }]);
      }
    }
    report([{ line: rows[0].line, name: "", message: expressionProblem(result.problem) }]);
  }

  function commitValue() {
    if (!changed && !adding) return;
    if (adding && !newName.trim() && !draft.trim()) return;
    if (adding && intent.op) return add(intent.op);
    changeDraft(name, variable, previous => ({ ...previous, attempted: true, pending: !adding && !!intent.op }));
    if (!adding) return commitField(() => intent.op ? apply(intent.op, "edit") : false);
    if (intent.nameError) addNameInput.current?.focus();
  }

  function tryExpand(input) {
    if (suppressExpand.current) { suppressExpand.current = false; return; }
    if (!composingValue.current && needsEditor(input, draft)) setExpanded({ caret: draft.includes("\n") ? draft.length : input.selectionStart ?? draft.length });
  }
  // Typing past the cell's width opens the editor at the same caret, after any composition ends.
  React.useLayoutEffect(() => {
    if (!expanded && document.activeElement === valueInput.current && !composingValue.current
      && needsEditor(valueInput.current, draft)) setExpanded({ caret: valueInput.current.selectionStart ?? draft.length });
  }, [draft]);
  function collapse(focusCell) {
    setExpanded(null);
    if (focusCell) {
      suppressExpand.current = true;
      valueInput.current?.focus();
    }
  }
  function nextNameInput() {
    const inputs = [...rowRef.current.closest("table").querySelectorAll("input[data-row-name]")];
    const own = rowRef.current.querySelector("input[data-row-name]");
    return inputs[inputs.indexOf(own) + 1];
  }
  const editor = expanded && <FormulaEditor ui={ui} value={draft} caret={expanded.caret} openList={expanded.list} candidates={candidates}
    problem={located} editorRef={editorRef} listOpenRef={listOpen}
    label={(adding ? newName.trim() || "새 변수" : name) + " 수식 편집"}
    onChange={value => { editedSinceFocus.current = true; updateInput("draft", value); }}
    onApply={() => { commitValue(); }}
    onCancel={() => { cancel(); collapse(true); }}
    onTab={event => {
      event.preventDefault();
      if (event.shiftKey) {
        setExpanded(null);
        return rowRef.current.querySelector("input[data-row-name]")?.focus();
      }
      if (adding && (newName.trim() || draft.trim())) return commitValue();
      if (!adding && editedSinceFocus.current) commitValue();
      setExpanded(null);
      nextNameInput()?.focus();
    }}
    onLeave={event => {
      if (event.relatedTarget === valueInput.current) return;
      setExpanded(null);
      if (!adding && editedSinceFocus.current && !keepDraft(event.relatedTarget)) commitValue();
    }} />;
  // C registers the editor in the table's formula bar instead of rendering it in the row.
  React.useLayoutEffect(() => {
    if (mode !== "C") return;
    if (expanded) bar.show(name ?? "", editor, adding ? newName.trim() || "새 변수" : name);
    else bar.hide(name ?? "");
  });
  React.useEffect(() => () => { if (mode === "C") bar.hide(name ?? ""); }, []);

  return <><tr ref={rowRef} data-variable-added={added || undefined} onFocus={() => setFocused(true)}
    onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false); }}
    style={changed ? { background: valueError ? "var(--id-color-surface-danger)" : selected.background } : undefined}>
    <td style={added ? { ...style, boxShadow: "inset var(--space-1) 0 0 var(--id-color-accent)" } : style}>
      <div style={field}>
        {adding ? <ui.Input compact={compact} ref={addNameInput} aria-label="새 변수 이름" placeholder={compact ? "새 이름" : "새 변수 이름"}
          aria-invalid={!!nameError} aria-describedby={nameError ? nameErrorId : undefined}
          value={newName} readOnly={disabled} spellCheck={false} autoComplete="off"
          data-circuit-draft={!!newName || undefined} data-row-name=""
          onChange={event => updateInput("newName", event.target.value)}
          onPaste={disabled ? undefined : paste}
          onKeyDown={addRowKeys(() => valueInput.current?.focus(), cancel)} /> : <VariableName {...{ ui, compact, name, variable, disabled, commit, drafts, changeDraft }} />}
        {nameError && <span role="alert" id={nameErrorId} style={errorStyle}>{nameError}</span>}
      </div>
    </td>
    <td ref={valueCell} style={style}>
      <div style={field}>
        <ui.Input compact={compact} ref={valueInput} aria-label={adding ? "새 변수 수식 또는 값" : name + " 수식 또는 값"}
          data-variable-name={name}
          placeholder={adding ? "수식/값" : undefined} title="Enter로 적용, Esc로 취소" aria-invalid={!!valueError}
          aria-describedby={valueError ? valueErrorId : undefined} value={draft.includes("\n") ? oneLine(draft) : draft}
          readOnly={disabled || draft.includes("\n")} spellCheck={false} autoComplete="off" data-circuit-draft={changed || undefined}
          style={expanded ? { outline: "var(--border-width) dashed var(--id-color-border-focus)" } : undefined}
          onFocus={event => {
            if (expanded) return editorRef.current?.focus();
            editedSinceFocus.current = false;
            tryExpand(event.target);
          }}
          onClick={event => { if (!expanded && needsEditor(event.target, draft)) setExpanded({ caret: event.target.selectionStart ?? draft.length }); }}
          onCompositionStart={() => { composingValue.current = true; }}
          onCompositionEnd={event => { composingValue.current = false; tryExpand(event.target); }}
          onChange={event => {
            editedSinceFocus.current = true;
            updateInput("draft", event.target.value);
          }}
          onBlur={adding ? undefined : event => {
            if (editedSinceFocus.current && !keepDraft(event.relatedTarget)) commitValue();
          }}
          onKeyDown={event => {
            // Ctrl+Space opens the same editor with the name list, also for a short value.
            if (event.key === " " && event.ctrlKey) {
              event.preventDefault();
              return setExpanded({ caret: event.target.selectionStart ?? draft.length, list: true });
            }
            (adding ? addRowKeys(commitValue, cancel, !!(newName.trim() || draft.trim())) : fieldKeys(commitValue, cancel))(event);
          }} />
      </div>
    </td>
    {resultCell}
    <td style={style}>{!adding && <>
      <VariableUses ui={ui} paths={failure?.problem?.uses ?? variable.uses} jumpToPart={jumpToPart} compact={compact} />
      {deleteError && <span role="alert" id={deleteErrorId} style={errorStyle}>{deleteError}</span>}
    </>}</td>
    <td style={compact ? { ...actionCell, paddingBlock: "var(--space-1)" } : actionCell}>{!adding && <ui.Button type="button" size="icon" variant="ghost"
      title="변수 삭제" aria-label={name + " 삭제"} aria-describedby={deleteError ? deleteErrorId : undefined} disabled={disabled}
      onClick={() => apply({ op: "removeVariable", name }, "delete")}>×</ui.Button>}</td>
  </tr>
  {mode === "A" && editor && <tr><td colSpan={5} style={{ ...compactCell, paddingBlock: "var(--space-2)", background: "var(--id-color-surface-subtle)" }}>{editor}</td></tr>}
  {mode === "B" && editor && <ui.Popover anchor={valueCell.current} open side="bottom" align="start" compact label={(adding ? "새 변수" : name) + " 수식 편집"}
    onOpenChange={(open, reason) => {
      if (open) return;
      if (reason === "escape") {
        if (listOpen.current) return;
        cancel();
        return collapse(true);
      }
      setExpanded(null);
      if (!adding && editedSinceFocus.current) commitValue();
    }}>
    <div style={{ width: "min(36rem, 70vw)", display: "grid", gap: "var(--space-1)" }}>{editor}{detailContent}</div>
  </ui.Popover>}
  {!(mode === "B" && editor) && detailRow}{notice && <tr style={{ background: "var(--id-color-surface-danger)" }}>
    <td colSpan={5} style={compactCell}>
      <span role="alert" style={{ ...errorStyle, whiteSpace: "pre-line" }}>{notice}</span>
    </td>
  </tr>}</>;
}

// SPIKE #959 다: spreadsheet movement between the table's one-line inputs.
function gridKeys(event, table) {
  const input = event.target;
  if (input.tagName !== "INPUT" || event.nativeEvent.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const rows = [...table.querySelectorAll("tbody tr")].map(row => [...row.querySelectorAll("input")]).filter(inputs => inputs.length);
  const row = rows.findIndex(inputs => inputs.includes(input));
  const column = rows[row]?.indexOf(input);
  let next;
  if (event.key === "ArrowUp" || event.key === "ArrowDown") {
    for (let index = row + (event.key === "ArrowUp" ? -1 : 1); rows[index] && !next; index += event.key === "ArrowUp" ? -1 : 1) next = rows[index][column];
  } else if (event.key === "ArrowLeft" && input.selectionStart === 0 && input.selectionEnd === 0) next = rows[row][column - 1];
  else if (event.key === "ArrowRight" && input.selectionStart === input.value.length) next = rows[row][column + 1];
  if (!next) return;
  event.preventDefault();
  next.focus();
  next.select();
}

// SPIKE #959 C: one fixed formula bar under the table edits the focused row's value.
function formulaBarStore() {
  let entry = null;
  const listeners = new Set();
  const notify = () => listeners.forEach(listener => listener(entry));
  return {
    show(key, editor, label) { entry = { key, editor, label }; notify(); },
    hide(key) { if (entry?.key === key) { entry = null; notify(); } },
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
  };
}

function FormulaBar({ store }) {
  const [entry, setEntry] = React.useState(null);
  React.useEffect(() => store.subscribe(setEntry), [store]);
  return <section aria-label="수식 줄" style={{ position: "sticky", bottom: "calc(-1 * var(--space-3))", marginTop: "auto",
    marginInline: "calc(-1 * var(--space-3))", marginBottom: "calc(-1 * var(--space-3))", padding: "var(--space-2) var(--space-3)",
    background: "var(--id-color-surface)", borderTop: border, display: "grid", gap: "var(--space-1)", zIndex: 1 }}>
    <span style={muted}>수식{entry ? " · " + entry.label : ""}</span>
    {entry?.editor ?? <div style={{ ...muted, minHeight: 70, display: "grid", alignContent: "center", border: "var(--border-width) dashed var(--id-color-border)",
      borderRadius: "var(--id-radius-sm)", paddingInline: "var(--space-2)" }}>
      긴 수식에 초점을 두면 여기서 여러 줄로 고칩니다.</div>}
  </section>;
}

export function VariableTable({ ui, panels, updatePanels, sheet, history, adapter, wide, togglePlacement, disabled, commit, jumpToPart, drafts, changeDraft, grid }) {
  const variables = sheet.layout.variables;
  const keys = React.useMemo(() => variableRowKeys(history, sheet.scope), [history, sheet.scope]);
  const context = { adapter, ...scopedRequest(sheet), revision: sheet.revision };
  const table = React.useRef(null);
  const addNameInput = React.useRef(null);
  const [target, setTarget] = React.useState(null);
  const [added, setAdded] = React.useState([]);
  function reveal(name, kind) {
    updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => id !== kind) }));
    setTarget({ name });
  }
  // Show where the new rows went without taking focus from the next empty row.
  function revealAdded(names, result) {
    const kinds = names.map(name => ownEntry(result, name)?.kind).filter(Boolean);
    updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => !kinds.includes(id)) }));
    setAdded(names);
    setTarget({ added: names });
  }
  React.useLayoutEffect(() => {
    if (!target) return;
    if (target.added) {
      table.current.querySelector("tr[data-variable-added]")?.scrollIntoView({ block: "nearest" });
      addNameInput.current?.scrollIntoView({ block: "nearest" });
    } else {
      const input = table.current.querySelector('input[data-variable-name="' + CSS.escape(target.name) + '"]');
      input?.focus();
      input?.scrollIntoView({ block: "nearest" });
    }
    setTarget(null);
  }, [target]);
  const groups = { number: [], transfer: [] };
  for (const name of Object.keys(variables).sort()) groups[variables[name].kind].push(name);
  const compact = groups.transfer.length > 0;
  const bar = React.useMemo(formulaBarStore, []);
  const rowProps = { ui, context, variables, disabled, commit, jumpToPart, drafts, changeDraft, bar,
    compact, names: panels.showVariableNames, reveal, revealAdded };
  React.useLayoutEffect(() => { addNameInput.current?.focus({ preventScroll: true }); }, []);
  const nameWidth = "calc(var(--layout-document-settings-label-width-narrow) - var(--space-4))";
  return <>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "var(--space-2)" }}>
      <h3 style={{ margin: 0 }}>변수</h3>
      {grid ? <span style={muted}>↑↓←→ 칸 이동 · Enter 적용</span> : <ui.Button type="button" size="sm" variant="ghost" data-variable-placement=""
        onClick={togglePlacement}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>}
    </div>
    <style>{katexCss}</style>
    <table ref={table} aria-label="회로 변수" style={{ width: "100%", borderCollapse: "collapse", tableLayout: "fixed" }}
      onKeyDown={grid ? event => gridKeys(event, table.current) : undefined}>
      <colgroup>
        <col style={{ width: compact ? wide ? "15%" : "18%" : nameWidth }} />
        <col />
        <col style={{ width: compact ? "32%" : "var(--layout-document-settings-label-width-narrow)" }} />
        <col style={{ width: compact ? "18%" : undefined }} />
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
        {Object.entries(groups).flatMap(([kind, rows]) => [
          compact && <VariableGroup key={"group-" + kind} {...{ ui, kind, panels, updatePanels }} count={rows.length} />,
          ...(!compact || !panels.collapsedVariables.includes(kind) ? rows.map(name =>
            <VariableRow key={keys.get(name) ?? name} name={name} added={added.includes(name)} {...rowProps} />) : []),
        ])}
        <VariableRow key="add-variable" {...rowProps} addNameInput={addNameInput} />
      </tbody>
    </table>
    {formulaMode() === "C" && <FormulaBar store={bar} />}
  </>;
}
