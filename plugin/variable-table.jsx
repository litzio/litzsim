import React from "react";
import { formatSI, scalarInput } from "./parts.js";
import { expressionProblem } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";

const styles = {
  group: { display: "flex", flexDirection: "column", gap: "var(--space-1)" },
  field: { display: "flex", flexDirection: "column", gap: "var(--space-1)", fontSize: "var(--font-size-sm)" },
  fact: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)", fontSize: "var(--font-size-sm)" },
};

const formulaMuted = { color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)", overflowWrap: "anywhere" };

function FormulaProblem({ message }) {
  return <span role="alert" style={{ ...formulaMuted, color: "var(--id-color-danger)" }}>{message}</span>;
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

export function VariableForm({ ui, context, busy, variable, name, variables, commit, selectPart }) {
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
