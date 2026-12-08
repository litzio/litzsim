import React from "react";
import { PARAMETERS, formatSI } from "./parts.js";
import { expressionProblem, variableEdit } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";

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
      const label = key ? [target, PARAMETERS[key]?.[0] ?? key].join(" · ") : target;
      return <li key={path} title={path}>{section === "parts" ? <ui.Button type="button" size="sm" variant="ghost"
        style={{ paddingInline: 0, maxWidth: "100%", whiteSpace: "normal", textAlign: "start", height: "auto",
          minHeight: "var(--size-control-compact)", wordBreak: "keep-all", overflowWrap: "anywhere" }}
        onClick={() => jumpToPart(target)}>{label}</ui.Button>
        : <span style={muted}>{section === "variables" ? target : path}</span>}</li>;
    })}
  </ul>;
}

function VariableRow({ ui, context, variables, name, busy, commit, jumpToPart, addNameInput }) {
  const adding = name === undefined;
  const variable = adding ? undefined : variables[name];
  const source = adding ? "" : String(variable.source);
  const [newName, setNewName] = React.useState("");
  const [draft, setDraft] = React.useState(source);
  const [attempted, setAttempted] = React.useState(false);
  const [failure, setFailure] = React.useState(null);
  const valueInput = React.useRef(null);
  const pending = React.useRef(false);
  const nameErrorId = React.useId();
  const valueErrorId = React.useId();
  const deleteErrorId = React.useId();
  React.useLayoutEffect(() => { setDraft(source); setFailure(null); setAttempted(false); }, [source]);

  const changed = draft !== source;
  const intent = variableEdit(variables, name, newName, draft);
  const preview = useEditPreview(context, intent.op ? [intent.op] : null);
  const problem = failure?.action === "edit" ? failure.problem : preview?.error;
  const nameRefused = adding && problem?.message === "Invalid or reserved variable name";
  const nameError = nameRefused ? expressionProblem(problem) : (newName.trim() || attempted) && intent.nameError;
  const valueError = problem && !nameRefused ? expressionProblem(problem) : attempted && intent.valueError;
  const deleteError = failure?.action === "delete" ? expressionProblem(failure.problem) : "";
  const evaluated = preview?.response?.variables[intent.op?.name]?.value ?? (!changed ? variable?.value : undefined);

  function resetError() {
    setFailure(null);
    setAttempted(false);
  }

  async function apply(op, action) {
    if (busy || pending.current) return;
    pending.current = true;
    try {
      const result = await commit([op]);
      if (result?.problem) {
        setFailure({ problem: result.problem, action });
      } else if (result && action === "edit") {
        setDraft(adding ? "" : String(op.value));
        resetError();
        if (adding) {
          setNewName("");
          addNameInput.current?.focus();
        }
      }
    } finally {
      pending.current = false;
    }
  }

  function commitValue() {
    if (!changed && !adding) return;
    setAttempted(true);
    if (intent.op) apply(intent.op, "edit");
    else if (adding && intent.nameError) addNameInput.current?.focus();
  }

  return <tr>
    <td style={cell}>
      <div style={field}>
        {adding ? <ui.Input ref={addNameInput} aria-label="새 변수 이름" placeholder="새 변수 이름"
          aria-invalid={!!nameError} aria-describedby={nameError ? nameErrorId : undefined}
          value={newName} readOnly={busy} spellCheck={false} autoComplete="off"
          data-circuit-draft={!!newName || undefined}
          onChange={event => { setNewName(event.target.value); resetError(); }}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter") { event.preventDefault(); valueInput.current?.focus(); }
            if (event.key === "Escape") { setNewName(""); setDraft(""); resetError(); }
          }} /> : <code>{name}</code>}
        {nameError && <span role="alert" id={nameErrorId} style={errorStyle}>{nameError}</span>}
      </div>
    </td>
    <td style={cell}>
      <div style={field}>
        <ui.Input ref={valueInput} aria-label={adding ? "새 변수 수식 또는 값" : name + " 수식 또는 값"}
          placeholder={adding ? "수식/값" : undefined} title="Enter로 적용, Esc로 취소" aria-invalid={!!valueError}
          aria-describedby={valueError ? valueErrorId : undefined} value={draft}
          readOnly={busy} spellCheck={false} autoComplete="off" data-circuit-draft={changed || undefined}
          onChange={event => { setDraft(event.target.value); resetError(); }}
          onBlur={adding ? undefined : commitValue}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter") { event.preventDefault(); commitValue(); }
            if (event.key === "Escape") { setDraft(source); resetError(); }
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
      title="변수 삭제" aria-label={name + " 삭제"} aria-describedby={deleteError ? deleteErrorId : undefined} disabled={busy}
      onClick={() => apply({ op: "removeVariable", name }, "delete")}>×</ui.Button>}</td>
  </tr>;
}

export function VariableTable({ ui, sheet, adapter, wide, togglePlacement, busy, commit, jumpToPart }) {
  const variables = sheet.layout.variables;
  const context = { adapter, document: sheet.document, revision: sheet.revision };
  const rowProps = { ui, context, variables, busy, commit, jumpToPart };
  const addNameInput = React.useRef(null);
  React.useLayoutEffect(() => { addNameInput.current?.focus(); }, []);
  const nameWidth = "calc(var(--layout-document-settings-label-width-narrow) - var(--space-4))";
  return <>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "var(--space-2)" }}>
      <h3 style={{ margin: 0 }}>변수</h3>
      <ui.Button type="button" size="sm" variant="ghost" onClick={togglePlacement}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>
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
        {Object.keys(variables).map(name => <VariableRow key={name} name={name} {...rowProps} />)}
        <VariableRow key="add-variable" {...rowProps} addNameInput={addNameInput} />
      </tbody>
    </table>
  </>;
}
