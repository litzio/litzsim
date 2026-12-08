import React from "react";
import { PARAMETERS, partLabel, scalarInput } from "./parts.js";
import { RECORDING_QUANTITIES, expressionProblem } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";

const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const border = "var(--border-width) solid var(--id-color-border)";
const list = { display: "grid", gap: "var(--space-1)", margin: 0, padding: 0, listStyle: "none" };
const row = { padding: "var(--space-2) 0", borderBottom: border };
const field = { display: "grid", gap: "var(--space-1)", minWidth: 0 };
const cell = { padding: "var(--space-2)", borderBottom: border, verticalAlign: "top", overflowWrap: "anywhere" };

export function MeasurementView({ ui, sheet, recordings, busy, jumpToPart, edit, setHover }) {
  const [touched, setTouched] = React.useState([]);
  React.useLayoutEffect(() => () => setHover(null), [setHover]);
  const recorded = new Set(recordings.configurable.map(({ id }) => id));
  const parts = sheet.layout.symbols.filter(({ id, recordable }) =>
    recordable?.length && (recorded.has(id) || touched.includes(id)));
  const hover = id => ({
    onMouseEnter: () => setHover(id),
    onMouseLeave: () => setHover(null),
  });
  const partLink = (id, label) => <ui.Button type="button" size="sm" variant="ghost"
    style={{ justifyContent: "start", paddingInline: 0, maxWidth: "100%", height: "auto",
      minHeight: "var(--size-control-compact)", whiteSpace: "normal", overflowWrap: "anywhere" }}
    onClick={() => { setHover(null); jumpToPart(id); }}>{label}</ui.Button>;
  return <>
    <h3 style={{ margin: 0 }} {...hover(true)}>측정 신호</h3>
    <h4 style={{ margin: 0 }}>소자 기록</h4>
    {parts.length ? <ul aria-label="소자 기록" style={list}>
      {parts.map(({ id, type, recordable }) => <li key={id} style={row} {...hover(id)}>
        {partLink(id, <span>{id} <span style={muted}>· {partLabel(type)}</span></span>)}
        <div role="group" aria-label={id + " 기록"} style={{ display: "flex", flexWrap: "wrap", gap: "var(--space-3)" }}>
          {Object.entries(RECORDING_QUANTITIES).filter(([quantity]) => recordable.includes(quantity)).map(([quantity, { label }]) =>
            <label key={quantity} style={{ display: "inline-flex", alignItems: "center", gap: "var(--space-1)" }}>
              <input type="checkbox" checked={sheet.document.parts[id].record?.[quantity] === true} disabled={busy}
                onChange={event => {
                  if (!touched.includes(id)) setTouched([...touched, id]);
                  edit([{ op: "setRecording", id, quantity, enabled: event.target.checked }]);
                }} />
              {label}
            </label>)}
        </div>
      </li>)}
    </ul> : <span style={muted}>소자 속성에서 기록할 양을 켤 수 있습니다.</span>}
    <h4 style={{ margin: "var(--space-3) 0 0" }}>항상 기록되는 계측기</h4>
    {recordings.meters.length ? <ul aria-label="항상 기록되는 계측기" style={list}>
      {recordings.meters.map(({ id, type }) => <li key={id} style={row} {...hover(id)}>
        {partLink(id, <span>{id} <span style={muted}>· {partLabel(type)}</span></span>)}
      </li>)}
    </ul> : <span style={muted}>놓인 계측기가 없습니다.</span>}
  </>;
}

function VariableUses({ ui, paths, jumpToPart }) {
  if (!paths.length) return <span style={muted}>—</span>;
  const decode = text => text.replaceAll("~1", "/").replaceAll("~0", "~");
  return <ul aria-label="직접 사용처" style={list}>
    {paths.map(path => {
      const [, section, target, , key] = path.split("/").map(decode);
      const label = key ? `${target} · ${PARAMETERS[key]?.[0] ?? key}` : target;
      return <li key={path} title={path}>{section === "parts" ? <ui.Button type="button" size="sm" variant="ghost"
        style={{ paddingInline: 0, maxWidth: "100%", whiteSpace: "normal", textAlign: "start", height: "auto",
          minHeight: "var(--size-control-compact)", overflowWrap: "anywhere" }}
        onClick={() => jumpToPart(target)}>{label}</ui.Button>
        : <span style={muted}>{section === "variables" ? target : path}</span>}</li>;
    })}
  </ul>;
}

function VariableRow({ ui, context, variables, name, busy, commit, jumpToPart }) {
  const adding = name === undefined;
  const variable = adding ? undefined : variables[name];
  const source = adding ? "" : String(variable.source);
  const [newName, setNewName] = React.useState("");
  const [draft, setDraft] = React.useState(source);
  const [failure, setFailure] = React.useState(null);
  const nameInput = React.useRef(null);
  const valueInput = React.useRef(null);
  const pending = React.useRef(false);
  const nameErrorId = React.useId();
  const valueErrorId = React.useId();
  React.useLayoutEffect(() => { setDraft(source); setFailure(null); }, [source]);
  const target = name ?? newName.trim();
  const duplicate = adding && Object.hasOwn(variables, target);
  const changed = draft !== source;
  const ops = changed && target && draft.trim() && !duplicate
    ? [{ op: "setVariable", name: target, value: scalarInput(draft) }] : null;
  const preview = useEditPreview(context, ops);
  const problem = failure?.problem ?? preview?.error;
  const nameProblem = duplicate ? "이미 정의된 변수 이름입니다."
    : failure?.field === "name" || problem?.message === "Invalid or reserved variable name" ? expressionProblem(problem) : null;
  const draftProblem = nameProblem ? null : problem && expressionProblem(problem);
  const value = preview?.response?.variables[target]?.value ?? (!changed ? variable?.value : undefined);

  async function apply(operations, field = "value") {
    if (busy || pending.current) return;
    pending.current = true;
    try {
      const result = await commit(operations);
      if (result?.problem) setFailure({ problem: result.problem, field });
      else if (result && adding) {
        setNewName("");
        setDraft("");
        setFailure(null);
        nameInput.current?.focus();
      }
    } finally {
      pending.current = false;
    }
  }

  function commitValue() {
    if (ops) apply(ops);
    else if (!target && draft.trim()) {
      setFailure({ problem: { message: "변수 이름을 입력하세요." }, field: "name" });
      nameInput.current?.focus();
    } else if (changed && !draft.trim() && !adding) {
      setFailure({ problem: { message: "수식 또는 값을 입력하세요." }, field: "value" });
    }
  }

  const errorStyle = { ...muted, color: "var(--id-color-danger)" };
  return <tr>
    <td style={cell}>
      <div style={field}>
        {adding ? <ui.Input ref={nameInput} data-variable-add-name="" aria-label="새 변수 이름" placeholder="새 변수 이름"
          aria-invalid={!!nameProblem} aria-describedby={nameProblem ? nameErrorId : undefined}
          value={newName} readOnly={busy} spellCheck={false} autoComplete="off"
          data-circuit-draft={!!newName || undefined}
          onChange={event => { setNewName(event.target.value); setFailure(null); }}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter") { event.preventDefault(); valueInput.current?.focus(); }
            if (event.key === "Escape") { setNewName(""); setDraft(""); setFailure(null); }
          }} /> : <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "var(--space-1)" }}>
          <code>{name}</code>
          <ui.Button type="button" size="sm" variant="ghost" title="변수 삭제" aria-label={`${name} 삭제`} disabled={busy}
            style={{ paddingInline: "var(--space-1)" }} onClick={() => apply([{ op: "removeVariable", name }])}>×</ui.Button>
        </div>}
        {nameProblem && <span role="alert" id={nameErrorId} style={errorStyle}>{nameProblem}</span>}
      </div>
    </td>
    <td style={cell}>
      <div style={field}>
        <ui.Input ref={valueInput} aria-label={adding ? "새 변수 수식 또는 값" : `${name} 수식 또는 값`}
          placeholder={adding ? "입력 후 Enter" : undefined} aria-invalid={!!draftProblem}
          aria-describedby={draftProblem ? valueErrorId : undefined} value={draft}
          readOnly={busy} spellCheck={false} autoComplete="off" data-circuit-draft={changed || undefined}
          onChange={event => { setDraft(event.target.value); setFailure(null); }}
          onBlur={adding ? undefined : commitValue}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Enter") { event.preventDefault(); commitValue(); }
            if (event.key === "Escape") { setDraft(source); setFailure(null); }
          }} />
        {draftProblem && <span role="alert" id={valueErrorId} style={errorStyle}>{draftProblem}</span>}
      </div>
    </td>
    <td style={{ ...cell, textAlign: "end", fontVariantNumeric: "tabular-nums" }}>{Number.isFinite(value) ? String(value) : "—"}</td>
    <td style={cell}>
      {!adding && <VariableUses ui={ui} paths={problem?.uses ?? variable.uses} jumpToPart={jumpToPart} />}
    </td>
  </tr>;
}

export function VariableView({ ui, sheet, adapter, wide, setWide, busy, commit, jumpToPart }) {
  const variables = sheet.layout.variables;
  const context = { adapter, document: sheet.document, revision: sheet.revision };
  const props = { ui, context, variables, busy, commit, jumpToPart };
  const root = React.useRef(null);
  React.useLayoutEffect(() => { root.current.querySelector("[data-variable-add-name]")?.focus(); }, []);
  return <div ref={root} style={{ display: "grid", gap: "var(--space-2)" }}>
    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "var(--space-2)" }}>
      <h3 style={{ margin: 0 }}>변수</h3>
      <ui.Button size="sm" variant="ghost" onClick={() => setWide(!wide)}>{wide ? "왼쪽에 보기" : "넓게 보기"}</ui.Button>
    </div>
    <div style={{ overflowX: "auto" }}>
      <table aria-label="회로 변수" style={{ width: "100%", borderCollapse: "collapse", tableLayout: "fixed" }}>
        <colgroup>
          <col style={{ width: "var(--layout-document-settings-label-width-narrow)" }} />
          <col />
          <col style={{ width: "calc(var(--layout-document-settings-label-width-narrow) - var(--space-6))" }} />
          <col />
        </colgroup>
        <thead style={{ background: "var(--id-color-surface-subtle)" }}>
          <tr>{["이름", "수식/값", "계산 결과 (SI)", "사용처"].map((label, index) =>
            <th key={label} scope="col" style={{ ...cell, textAlign: index === 2 ? "end" : "start" }}>{label}</th>)}</tr>
        </thead>
        <tbody>
          {Object.keys(variables).map(name => <VariableRow key={name} name={name} {...props} />)}
          <VariableRow {...props} />
        </tbody>
      </table>
    </div>
  </div>;
}
