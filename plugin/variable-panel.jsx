import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import { expandedExpressionLatex, transferLatex } from "./transfer-function.js";
import { Icon } from "./properties.jsx";
import { PARAMETER_LABELS } from "./parts.js";
import { expressionProblem, toggleGroup, variableEdit } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";
import { ownEntry, scopedRequest } from "./subcircuits.js";
import { addVariableKeys, checkPastedEdits, fieldKeys, isComposing, pastedVariableEdits, pastedVariableRows, variableRowKeys } from "./field-edits.js";
import { FieldCommits } from "./field-commit.jsx";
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
const selectedStyle = { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" };
const cell = { padding: "var(--space-1) var(--space-2)", borderBottom: border };
const GROUP_LABELS = { number: "숫자", transfer: "s-수식" };

/** Drafts survive these controls, so leaving a field for them does not apply it. */
const keepDraft = target => target?.closest?.("[data-editor-rail], [data-variable-placement], [data-left-panel-resize]");

// Toolbar commands wait for these edits. A refused one keeps blocking them after another
// variable is selected, until its draft is corrected, cancelled or discarded.
function useVariableCommits(drafts) {
  const commits = React.useContext(FieldCommits);
  const id = React.useId();
  const [names] = React.useState(() => new Set());
  const clear = React.useCallback((name, field) => commits.clear([id, field, name].join(":")), [commits, id]);
  const run = React.useCallback((name, field, commit) => {
    names.add(name);
    return commits.run([id, field, name].join(":"), commit);
  }, [commits, id, names]);
  React.useLayoutEffect(() => {
    for (const name of names) if (!drafts.has(name)) {
      names.delete(name);
      for (const field of ["name", "value"]) clear(name, field);
    }
  }, [drafts, names, clear]);
  React.useLayoutEffect(() => () => {
    for (const name of names) for (const field of ["name", "value"]) clear(name, field);
  }, [names, clear]);
  return React.useMemo(() => ({ run, clear }), [run, clear]);
}

function VariableName({ ui, name, variable, disabled, commit, drafts, changeDraft, commits }) {
  const { rename = name, renameError } = drafts.get(name) ?? {};
  const errorId = React.useId();
  const editing = React.useRef(false);
  const [pending, setPending] = React.useState(false);

  function update(value) {
    commits.clear(name, "name");
    editing.current = value !== name;
    changeDraft(name, variable, previous => ({ ...previous, rename: value, renameError: null }));
  }

  function submit() {
    if (rename === name || pending) return;
    editing.current = false;
    setPending(true);
    commits.run(name, "name", async () => {
      try {
        const result = await commit([{ op: "renameVariable", name, newName: rename }]);
        if (result?.problem) changeDraft(name, variable, previous => previous.rename !== rename ? previous
          : { ...previous, renameError: variableNameProblem(result.problem) }, true);
        return !!result && !result.problem;
      } finally {
        setPending(false);
      }
    });
  }

  return <>
    <ui.Input compact aria-label={name + " 이름"} title="Enter로 이름 바꾸기, Esc로 취소" value={rename} style={mono}
      aria-invalid={!!renameError} aria-describedby={renameError ? errorId : undefined}
      data-variable-field="name" data-variable-name={name} data-circuit-draft={rename !== name || undefined}
      readOnly={disabled || pending} spellCheck={false} autoComplete="off"
      onChange={event => update(event.target.value)}
      onBlur={event => { if (editing.current && !keepDraft(event.relatedTarget)) submit(); }}
      onKeyDown={pending ? undefined : fieldKeys(submit, () => update(name))} />
    {renameError && <span role="alert" id={errorId} style={errorStyle}>{renameError}</span>}
  </>;
}

function TransferResult({ ui, variable, variables, names, updatePanels }) {
  const html = React.useMemo(() => {
    const latex = names ? expandedExpressionLatex(variable.syntax, variables)
      : transferLatex(variable, { compact: true, prefix: "" });
    return latex && katex.renderToString("\\displaystyle " + latex);
  }, [names, variable, variables]);
  return <div style={stack}>
    <div style={spread}>
      <span style={muted}>분모 {variable.order}차</span>
      <div role="group" aria-label="s-수식 보기" style={{ ...line, gap: 0 }}>
        {[false, true].map(value => <ui.Button key={String(value)} type="button" variant="ghost" size="sm"
          aria-pressed={names === value} style={{ ...muted, ...(names === value && selectedStyle) }}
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
      const [, section, target, , key] = path.split("/").map(decode);
      const label = key ? [target, PARAMETER_LABELS[key] ?? key].join(" · ") : target;
      const open = section === "parts" ? () => jumpToPart(target) : section === "variables" ? () => select(target) : null;
      return <li key={path} style={{ minWidth: 0 }} title={open ? undefined : path}>{open ? <ui.Button type="button" size="sm" variant="ghost"
        title={section === "parts" ? `${label} · 회로도에서 고르기` : `${label} 변수 고르기`} style={{ paddingInline: 0, maxWidth: "100%" }}
        onClick={open}><span style={oneLine}>{label}</span></ui.Button> : <span style={muted}>{path}</span>}</li>;
    })}
  </ul>;
}

/** Adds a variable, or edits the selected one. The panel and the wide table share it. */
function VariableEditor({ ui, wide, panels, updatePanels, context, catalog, variables, name, disabled, commit, commits,
  drafts, changeDraft, jumpToPart, select, revealAdded, focusField, paste }) {
  const adding = name === undefined;
  const variable = ownEntry(variables, name);
  const source = adding ? "" : String(variable.source);
  const { newName = "", draft = source, attempted = false, failure, previewFailure, notice } = drafts.get(name) ?? {};
  const latestAdd = React.useRef(null);
  latestAdd.current = adding ? drafts.get(undefined) : null;
  const root = React.useRef(null);
  const editedSinceFocus = React.useRef(false);
  const nameErrorId = React.useId();
  const changed = draft !== source;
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
  const nameRefused = adding && refusedName(problem);
  const nameError = nameRefused ? variableNameProblem(problem) : (newName.trim() || attempted) && intent.nameError;
  const valueProblem = problem && !nameRefused ? formulaProblem(problem, draft, name ?? newName.trim())
    : attempted && intent.valueError ? { message: intent.valueError } : null;
  const candidates = React.useMemo(() => formulaCandidates(variables, name ?? newName.trim(), catalog),
    [variables, name, newName, catalog]);
  const previewed = ownEntry(preview?.response?.variables, intent.op?.name);
  const shown = previewed ?? (!changed ? variable : null);
  const field = selector => root.current?.querySelector(`[data-variable-field="${selector}"]`);

  function updateInput(key, value) {
    commits.clear(name, "value");
    changeDraft(name, variable, previous => ({
      ...previous, [key]: value, failure: null, previewFailure: null, attempted: false, pending: false,
    }));
  }

  function cancel() {
    editedSinceFocus.current = false;
    commits.clear(name, "value");
    changeDraft(name, variable, previous => !adding && previous.rename !== undefined
      ? { rename: previous.rename, renameError: previous.renameError } : undefined);
    if (adding) field("name").focus();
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
    const kind = ownEntry(result.variables, op.name)?.kind;
    if (action === "edit" && kind && kind !== variable.kind) {
      updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => id !== kind) }));
    }
    // The core can store a number differently from its text. Select the text it settled on.
    const input = field("value");
    if (action === "edit" && document.activeElement === input && input.selectionEnd - input.selectionStart === input.value.length) focusField("value");
    return true;
  }

  // The fields empty as soon as they are submitted so the next name can be typed while the edit
  // waits. A refusal brings the draft back only if they are still empty.
  async function add(op) {
    const submitted = { newName, draft };
    const nameField = field("name");
    changeDraft(undefined, undefined, () => undefined);
    nameField.focus();
    const result = await commit([op]);
    if (result && !result.problem) return revealAdded([op.name], result.variables);
    // The current variables already supply the duplicate error.
    const problem = result?.problem?.reason === "duplicateVariable" ? null : result?.problem;
    const current = latestAdd.current;
    if (current?.newName || current?.draft) {
      if (problem) changeDraft(undefined, undefined, previous => ({ ...previous,
        notice: `${submitted.newName} = ${submitted.draft}을(를) 추가하지 못했습니다. ${formulaProblem(problem, submitted.draft, op.name).message}` }));
      return;
    }
    changeDraft(undefined, undefined, () => ({ ...submitted, attempted: true,
      failure: problem && { problem, action: "edit" } }));
    if (document.activeElement === nameField && problem && !refusedName(problem)) field("value").focus();
  }

  function commitValue() {
    if (!changed && !adding) return;
    if (adding && !newName.trim() && !draft.trim()) return;
    if (adding && intent.op) return add(intent.op);
    changeDraft(name, variable, previous => ({ ...previous, attempted: true, pending: !adding && !!intent.op }));
    if (!adding) return commits.run(name, "value", () => intent.op ? apply(intent.op, "edit") : false);
    if (intent.nameError) field("name").focus();
  }

  // The applied text stays selected, so the next value replaces it right after a run.
  function enterValue(event) {
    commitValue();
    editedSinceFocus.current = false;
    if (!adding && !valueProblem) event.currentTarget.select();
  }

  const valueKeys = adding ? addVariableKeys(commitValue, cancel, !!(newName.trim() || draft.trim())) : fieldKeys(enterValue, cancel);
  const deleteFailed = failure?.action === "delete" && failure.problem;
  const uses = deleteFailed?.uses ?? variable?.uses;
  const footer = !adding && <>
    <div style={spread}>
      <span style={muted}>{wide ? "" : `사용처 ${uses.length}`}</span>
      <ui.Button type="button" size="sm" variant="ghost" aria-label={name + " 삭제"} disabled={disabled}
        style={{ color: "var(--id-color-danger)" }} onClick={() => apply({ op: "removeVariable", name }, "delete")}>삭제</ui.Button>
    </div>
    {deleteFailed && <span role="alert" style={errorStyle}>{deleteFailed.reason === "inUse"
      ? "사용 중이라 삭제할 수 없습니다. 사용처의 값을 먼저 바꾸세요." : expressionProblem(deleteFailed)}</span>}
    {!wide && uses.length > 0 && <div style={{ maxHeight: "6rem", overflow: "auto" }}>
      <VariableUses ui={ui} paths={uses} jumpToPart={jumpToPart} select={select} /></div>}
  </>;

  return <section ref={root} aria-label={adding ? "새 변수" : name + " 편집"} data-variable-editor="" onPaste={disabled ? undefined : paste}
    style={wide ? { ...stack, gridTemplateColumns: "minmax(7rem, 24%) minmax(0, 1fr)", alignItems: "start", gap: "var(--space-2)" } : stack}>
    <div style={stack}>
      {adding ? <ui.Input compact aria-label="새 변수 이름" placeholder="새 변수 이름" style={newName ? mono : undefined} data-variable-field="name"
        aria-invalid={!!nameError} aria-describedby={nameError ? nameErrorId : undefined}
        value={newName} readOnly={disabled} spellCheck={false} autoComplete="off" data-circuit-draft={!!newName || undefined}
        onChange={event => updateInput("newName", event.target.value)}
        onKeyDown={addVariableKeys(() => focusField("value"), cancel)} />
        : <VariableName {...{ ui, name, variable, disabled, commit, drafts, changeDraft, commits }} />}
      {nameError && <span role="alert" id={nameErrorId} style={errorStyle}>{nameError}</span>}
    </div>
    <FormulaEditor ui={ui} value={draft} candidates={candidates} problem={valueProblem} listAbove={!wide} maxLines={wide ? 12 : 8}
      aria-label={adding ? "새 변수 수식 또는 값" : name + " 수식 또는 값"} placeholder={adding ? "수식/값" : undefined}
      data-variable-name={name} data-circuit-draft={changed || undefined} readOnly={disabled}
      onChange={value => { editedSinceFocus.current = true; updateInput("draft", value); }}
      onFocus={() => { editedSinceFocus.current = false; }}
      onBlur={adding ? undefined : event => {
        if (editedSinceFocus.current && !keepDraft(event.relatedTarget)) commitValue();
      }}
      onKeyDown={valueKeys}>
      {notice && <span role="alert" style={errorStyle}>{notice}</span>}
      {shown?.kind === "transfer" ? <TransferResult ui={ui} variable={shown} variables={preview?.response?.variables ?? variables}
        names={panels.showVariableNames} updatePanels={updatePanels} />
        : !valueProblem && <div style={{ ...line, fontSize: "var(--font-size-sm)" }}>
          <span style={muted}>{previewed ? "미리보기" : "계산 결과 (SI)"}</span>
          <span style={{ fontVariantNumeric: "tabular-nums" }}>{variableResult(shown)}</span>
        </div>}
      <span style={muted}>Enter 적용 · Shift+Enter 줄바꿈 · Esc 취소 · Ctrl+Space 이름·함수</span>
      {footer}
    </FormulaEditor>
  </section>;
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
    <span role="status" style={refused ? errorStyle : muted}>{refused ? "틀린 줄이 있어 적용하지 않습니다. 고쳐서 다시 붙여넣으세요." : result ? summary : "확인하는 중…"}</span>
    {result?.other && <span role="alert" style={errorStyle}>{expressionProblem(result.other)}</span>}
    <ul aria-label="붙여넣은 줄" style={{ margin: 0, padding: 0, listStyle: "none", overflow: "auto", minHeight: 0, maxHeight: "20rem",
      border, borderRadius: "var(--id-radius-sm)" }}>
      {edits.rows.map(({ line: at, name, op, change, previous }) => {
        const problem = result?.problems.get(at);
        return <li key={at} data-paste-change={problem ? "refused" : change} style={{ ...cell, ...stack, gap: 0, fontSize: "var(--font-size-sm)",
          ...(problem && { background: "var(--id-color-surface-danger)" }) }}>
          <div style={spread}>
            <span style={{ ...oneLine, ...mono }}>{name || `${at}번째 줄`}</span>
            {!problem && <span style={{ ...muted, flex: "none", ...(change === "changed" && { color: "var(--id-color-warning)" }) }}>
              {{ added: "추가", changed: "값 변경", same: "그대로" }[change]}</span>}
          </div>
          {change === "changed" && !problem && <span style={{ ...muted, ...mono, ...oneLine }} title={previous}>{previous} →</span>}
          {String(op.value) && <span style={{ ...muted, ...mono, ...oneLine }} title={String(op.value)}>{String(op.value)}</span>}
          {problem && <span role="alert" style={errorStyle}>{at}번째 줄{name ? ` (${name})` : ""}: {problem.start === undefined ? problem.message
            : `수식 ${problemText(problem, String(op.value)).replace(/^1줄 /, "")}`}</span>}
        </li>;
      })}
    </ul>
    <div style={{ ...line, justifyContent: "end" }}>
      <ui.Button type="button" size="sm" onClick={close}>취소 (Esc)</ui.Button>
      <ui.Button type="button" size="sm" variant="default" disabled={!ready} onClick={() => apply(edits.ops)}>적용 (Enter)</ui.Button>
    </div>
  </section>;
}

function rowStyle({ selected, relation, added }) {
  return {
    cursor: "default",
    ...(relation && { background: "color-mix(in srgb, var(--id-color-interaction) 10%, transparent)" }),
    ...(selected && selectedStyle),
    ...(added && { boxShadow: "inset var(--space-1) 0 0 var(--id-color-accent)" }),
  };
}

function RowName({ name, variable, relation, state }) {
  return <span style={line}>
    <span style={{ ...mono, ...oneLine }} title={name}>{name}</span>
    {isFormula(variable) && <span title="수식" aria-label="수식" style={{ ...muted, ...mono, fontStyle: "italic", flex: "none" }}>fx</span>}
    {relation && <span style={{ ...muted, flex: "none", color: "var(--id-color-interaction)" }}>{relation}</span>}
    {state && <span style={{ ...muted, flex: "none", color: state === "오류" ? "var(--id-color-danger)" : "var(--id-color-warning)" }}>{state}</span>}
  </span>;
}

// Typing changes only the editor below. Rows keep their props, so a long list is not drawn again.
const VariableRow = React.memo(function VariableRow(props) {
  const { name, variable, selected, tabbable, added } = props;
  return <div role="option" aria-selected={selected} tabIndex={tabbable ? 0 : -1} data-variable-row={name} data-variable-added={added || undefined}
    style={{ ...spread, padding: "2px var(--space-2)", fontSize: "var(--font-size-sm)", ...rowStyle(props) }}>
    <RowName {...props} />
    <span style={{ flex: "none", maxWidth: "50%", ...oneLine, fontVariantNumeric: "tabular-nums" }}>{variableResult(variable)}</span>
  </div>;
});

const WideVariableRow = React.memo(function WideVariableRow(props) {
  const { ui, name, variable, selected, tabbable, added, jumpToPart, select } = props;
  return <tr aria-selected={selected} tabIndex={tabbable ? 0 : -1} data-variable-row={name} data-variable-added={added || undefined}
    style={{ fontSize: "var(--font-size-sm)", ...rowStyle(props) }}>
    <td style={cell}><RowName {...props} /></td>
    <td style={{ ...cell, ...oneLine, ...mono }} title={String(variable.source)}>{String(variable.source)}</td>
    <td style={{ ...cell, textAlign: "end", fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" }}>{variableResult(variable)}</td>
    <td style={cell}><VariableUses {...{ ui, jumpToPart, select }} paths={variable.uses} /></td>
  </tr>;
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

/** The latest function under one identity, for memoized rows. */
function useLatest(run) {
  const latest = React.useRef(run);
  latest.current = run;
  return React.useCallback((...args) => latest.current(...args), []);
}

export function VariablePanel({ ui, panels, updatePanels, sheet, history, adapter, wide, togglePlacement, disabled, commit,
  jumpToPart, drafts, changeDraft, selection, setSelection }) {
  const variables = sheet.layout.variables;
  const name = ownEntry(variables, selection) ? selection : undefined;
  const context = { adapter, ...scopedRequest(sheet), revision: sheet.revision };
  const root = React.useRef(null);
  const commits = useVariableCommits(drafts);
  const keys = React.useMemo(() => variableRowKeys(history, sheet.scope), [history, sheet.scope]);
  const [catalog, setCatalog] = React.useState(null);
  const [query, setQuery] = React.useState("");
  const [added, setAdded] = React.useState([]);
  const [pasted, setPasted] = React.useState(null);
  // What the next render shows and focuses, once its rows and fields exist.
  const [target, setTarget] = React.useState({ focus: name ? "value" : "name" });
  const related = React.useMemo(() => name ? relatedVariables(variables, name) : new Map(), [variables, name]);
  const groups = React.useMemo(() => variableGroups(variables, query), [variables, query]);
  const searching = !!query.trim();
  const grouped = Object.values(variables).some(({ kind }) => kind === "transfer");
  const isOpen = kind => searching || !grouped || !panels.collapsedVariables.includes(kind);
  const visible = groups.flatMap(({ kind, names }) => isOpen(kind) ? names : []);
  const tabbable = visible.includes(name) ? name : visible[0];

  React.useEffect(() => {
    // The formula fields work without the list when an older core cannot supply it.
    adapter.call("functions").then(setCatalog, () => {});
  }, [adapter]);

  React.useLayoutEffect(() => {
    if (!target) return;
    const row = name => root.current.querySelector(`[data-variable-row="${CSS.escape(name)}"]`);
    if (target.row) row(target.row)?.scrollIntoView({ block: "nearest" });
    const field = target.focus === "row" ? row(target.row) : target.focus === "review" ? root.current.querySelector("[data-variable-review]")
      : target.focus && root.current.querySelector(`[data-variable-editor] [data-variable-field="${target.focus}"]`);
    field?.focus({ preventScroll: !wide });
    field?.select?.();
    setTarget(null);
  }, [target]);

  const select = useLatest((next, focus = "value") => {
    setPasted(null);
    setSelection(next);
    const kind = ownEntry(variables, next)?.kind;
    if (kind && !visible.includes(next)) {
      setQuery("");
      updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => id !== kind) }));
    }
    setTarget({ row: next, focus });
  });
  const jump = useLatest(jumpToPart);

  function startAdding() {
    setPasted(null);
    setSelection(undefined);
    setTarget({ focus: "name" });
  }

  // Show where the new rows went without taking focus from the next name.
  function revealAdded(names, result) {
    const kinds = names.map(name => ownEntry(result, name)?.kind);
    updatePanels(view => ({ collapsedVariables: view.collapsedVariables.filter(id => !kinds.includes(id)) }));
    setQuery("");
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
    const result = await commit(ops);
    // The review checks again against the current circuit and shows what changed.
    if (!result || result.problem) return setPasted(rows => rows && [...rows]);
    const names = ops.map(op => op.name);
    startAdding();
    revealAdded(names, result.variables);
    setTarget({ row: names[0], focus: "name" });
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

  function onListClick(event) {
    const row = event.target.closest("[data-variable-row]");
    if (row && !event.target.closest("button")) select(row.dataset.variableRow);
  }

  const draftState = name => {
    const draft = drafts.get(name);
    return !draft ? undefined : draft.failure?.action === "edit" || draft.renameError ? "오류" : draft.failure ? undefined : "입력 중";
  };
  const rowProps = row => ({ name: row, variable: variables[row], selected: row === name, tabbable: row === tabbable,
    relation: related.get(row), added: added.includes(row), state: row === name ? undefined : draftState(row) });
  const editor = <VariableEditor key={name === undefined ? "new" : "edit-" + (keys.get(name) ?? name)}
    {...{ ui, wide, panels, updatePanels, context, catalog, variables, name, disabled, commit, commits, drafts, changeDraft,
      jumpToPart, select, revealAdded, paste }} focusField={focus => setTarget({ focus })} />;
  const review = pasted && <PasteReview {...{ ui, context, variables, disabled }} rows={pasted} apply={applyPaste}
    close={() => { setPasted(null); setTarget({ focus: name ? "value" : "name" }); }} />;
  const toggle = ({ kind, names }) => <GroupToggle {...{ ui, kind, searching, updatePanels }} open={isOpen(kind)} count={names.length} />;
  const empty = !groups.length && <p style={{ ...muted, margin: "var(--space-2)" }}>{searching ? "맞는 변수가 없습니다."
    : "아래에 이름과 값을 입력하세요. ‘이름 = 수식’ 여러 줄을 붙여넣을 수도 있습니다."}</p>;
  const list = { flex: 1, minHeight: "4rem", overflow: "auto", border, borderRadius: "var(--id-radius-sm)" };

  return <div ref={root} style={{ display: "flex", flexDirection: "column", gap: "var(--space-2)", flex: 1, minHeight: 0, containerType: "size" }}>
    <style>{katexCss}</style>
    <div style={spread}>
      <h3 style={{ margin: 0, whiteSpace: "nowrap" }}>변수 <span style={{ ...muted, fontWeight: "normal" }}>{Object.keys(variables).length}</span></h3>
      <div style={{ ...line, gap: 0 }}>
        <ui.Button type="button" size="sm" variant="ghost" aria-pressed={!name && !pasted} disabled={disabled}
          title={name && drafts.has(undefined) ? "입력하던 새 변수로 돌아가기" : undefined} onClick={startAdding}>
          새 변수{name && drafts.has(undefined) ? " •" : ""}</ui.Button>
        <ui.Button type="button" size="sm" variant="ghost" data-variable-placement=""
          onClick={() => { togglePlacement(); setTarget({ row: name, focus: name ? "value" : "name" }); }}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>
      </div>
    </div>
    <ui.Input compact aria-label="변수 찾기" placeholder="찾기 · Enter로 값 고치기" style={{ flex: "none" }} value={query} spellCheck={false} autoComplete="off"
      onFocus={event => event.currentTarget.select()} onPaste={disabled ? undefined : paste}
      onChange={event => setQuery(event.target.value)}
      onKeyDown={fieldKeys(() => {
        if (!groups.length) return;
        select(groups[0].names[0]);
        setQuery("");
      }, () => setQuery(""))} />
    {wide ? <div style={list} onClick={onListClick} onKeyDown={onListKey}>
      <table aria-label="회로 변수" style={{ width: "100%", borderCollapse: "collapse", tableLayout: "fixed" }}>
        <colgroup><col style={{ width: "24%" }} /><col /><col style={{ width: "7.5rem" }} /><col style={{ width: "28%" }} /></colgroup>
        <thead style={{ position: "sticky", top: 0, zIndex: 1, background: "var(--id-color-surface-subtle)" }}><tr>
          {["이름", "수식/값", "계산 결과 (SI)", "사용처"].map((label, index) =>
            <th key={label} scope="col" style={{ ...cell, fontSize: "var(--font-size-sm)", whiteSpace: "nowrap", textAlign: index === 2 ? "end" : "start" }}>{label}</th>)}
        </tr></thead>
        <tbody>
          {groups.flatMap(group => [
            grouped && <tr key={"group-" + group.kind}><td colSpan={4} style={{ padding: 0 }}>{toggle(group)}</td></tr>,
            ...(isOpen(group.kind) ? group.names.flatMap(row => [
              <WideVariableRow key={keys.get(row) ?? row} {...rowProps(row)} ui={ui} jumpToPart={jump} select={select} />,
              row === name && !pasted && <tr key={"editor-" + (keys.get(row) ?? row)}>
                <td colSpan={4} style={{ ...cell, padding: "var(--space-2)", background: "var(--id-color-surface-subtle)" }}>{editor}</td></tr>,
            ]) : []),
          ])}
        </tbody>
      </table>
      {empty}
    </div> : <div role="group" aria-label="회로 변수" style={list} onClick={onListClick} onKeyDown={onListKey}>
      {groups.map(group => <React.Fragment key={group.kind}>
        {grouped && toggle(group)}
        {isOpen(group.kind) && <div role="listbox" aria-label={GROUP_LABELS[group.kind] + " 변수"}>
          {group.names.map(row => <VariableRow key={keys.get(row) ?? row} {...rowProps(row)} />)}
        </div>}
      </React.Fragment>)}
      {empty}
    </div>}
    {review || ((!wide || !visible.includes(name)) && <div style={{ flex: "none", minWidth: 0 }}>{editor}</div>)}
  </div>;
}
