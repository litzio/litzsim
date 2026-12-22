// SPIKE #959: whole variable view mockups. Not product code.
// 가: narrow list with the selected variable's editor below. 나: one text sheet. 다 lives in editor.jsx (dock under the drawing).
import React from "react";
import katex from "./vendor/katex/katex.min.cjs";
import katexCss from "./vendor/katex/katex.css";
import { transferLatex } from "./transfer-function.js";
import { PARAMETER_LABELS, formatSI } from "./parts.js";
import { expressionProblem, variableEdit } from "./rules.js";
import { useEditPreview } from "./source-preview.jsx";
import { ownEntry, scopedRequest } from "./subcircuits.js";
import { pastedVariableEdits, pastedVariableRows, pastedRowsText } from "./field-edits.js";
import { FormulaEditor, formulaCandidates, locateProblem } from "./formula-editor.jsx";

/** now: current table, ga: list + editor, na: text sheet, da: wide table under the drawing. */
export const panelMode = () => globalThis.litzsimVariablePanel ?? "now";

const muted = { fontSize: "var(--font-size-xs)", color: "var(--id-color-text-muted)" };
const border = "var(--border-width) solid var(--id-color-border)";
const line = { display: "flex", alignItems: "center", gap: "var(--space-2)", minWidth: 0 };

const usersOf = variable => (variable?.uses ?? []).filter(path => path.startsWith("/variables/")).map(path => path.slice(11));
const referencesOf = (source, variables) => [...new Set(String(source ?? "").match(/[A-Za-z_]\w*/g) ?? [])]
  .filter(name => Object.hasOwn(variables, name));
const resultText = variable => !variable ? "—" : variable.kind === "transfer" ? `s-수식 ${variable.order}차`
  : Number.isFinite(variable.value) ? formatSI(variable.value, { space: true }) : "—";
const sortNames = variables => Object.keys(variables).sort((a, b) =>
  (variables[a].kind === "transfer") - (variables[b].kind === "transfer") || a.localeCompare(b));

function useContext(sheet, adapter) {
  return { adapter, ...scopedRequest(sheet), revision: sheet.revision };
}

function UseList({ ui, paths, jumpToPart, select }) {
  if (!paths?.length) return <span style={muted}>사용처 없음</span>;
  const decode = text => text.replaceAll("~1", "/").replaceAll("~0", "~");
  return <span style={{ ...line, flexWrap: "wrap", rowGap: 0 }}>
    {paths.map(path => {
      const [, section, target, , key] = path.split("/").map(decode);
      const label = section === "parts" ? (key ? `${target} · ${PARAMETER_LABELS[key] ?? key}` : target) : target;
      return <ui.Button key={path} type="button" size="sm" variant="ghost" style={{ paddingInline: "var(--space-1)" }}
        onClick={() => section === "parts" ? jumpToPart(target) : select?.(target)}>{label}</ui.Button>;
    })}
  </span>;
}

function Result({ variable }) {
  const html = React.useMemo(() => variable?.kind === "transfer"
    ? katex.renderToString("\\displaystyle " + transferLatex(variable, { compact: true, prefix: "" })) : null, [variable]);
  if (!html) return <span style={{ fontVariantNumeric: "tabular-nums" }}>{resultText(variable)}</span>;
  return <span style={{ overflowX: "auto", minWidth: 0 }} dangerouslySetInnerHTML={{ __html: html }} />;
}

// 가 ---------------------------------------------------------------------------------------------

export function VariableListEditor({ ui, sheet, adapter, commit, jumpToPart, disabled }) {
  const variables = sheet.layout.variables;
  const context = useContext(sheet, adapter);
  const [selected, setSelected] = React.useState(null);
  const [query, setQuery] = React.useState("");
  const [adding, setAdding] = React.useState(null);
  const [draft, setDraft] = React.useState(null);
  const [rename, setRename] = React.useState(null);
  const [failure, setFailure] = React.useState(null);
  const [notice, setNotice] = React.useState(null);
  const [added, setAdded] = React.useState([]);
  const newName = React.useRef(null);
  const editorRef = React.useRef(null);
  const listRef = React.useRef(null);
  const target = adding ? undefined : selected;
  const current = target ? ownEntry(variables, target) : null;
  const text = draft ?? (current ? String(current.source) : "");
  const intent = adding ? variableEdit(variables, undefined, adding.name, text)
    : current && draft !== null ? variableEdit(variables, target, "", text) : {};
  const preview = useEditPreview(context, intent.op ? [intent.op] : null);
  const problem = failure ?? preview?.error;
  const located = problem && (locateProblem(problem, text) ?? { message: expressionProblem(problem) });
  const shown = ownEntry(preview?.response?.variables, intent.op?.name) ?? current;
  const references = current ? referencesOf(current.source, variables) : [];
  const users = current ? usersOf(current) : [];
  const candidates = React.useMemo(() => formulaCandidates(variables, adding ? adding.name.trim() : target),
    [variables, adding, target]);
  const names = sortNames(variables).filter(name => name.toLowerCase().includes(query.trim().toLowerCase()));

  function select(name) {
    setAdding(null);
    setSelected(name);
    setDraft(null);
    setRename(null);
    setFailure(null);
  }

  React.useLayoutEffect(() => {
    listRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  async function apply() {
    if (!intent.op) {
      if (intent.nameError || intent.valueError) setFailure({ message: intent.nameError || intent.valueError });
      return;
    }
    const name = intent.op.name;
    const result = await commit([intent.op]);
    if (result?.problem) return setFailure(result.problem);
    if (!result) return;
    setFailure(null);
    setDraft(null);
    if (adding) {
      // Keep adding: the next name goes into the same row.
      setAdded([name]);
      setAdding({ name: "" });
      newName.current?.focus();
    }
  }

  async function submitRename() {
    if (!rename || rename === target) return setRename(null);
    const result = await commit([{ op: "renameVariable", name: target, newName: rename }]);
    if (result?.problem) return setFailure(result.problem);
    if (result) { setSelected(rename); setRename(null); }
  }

  async function paste(event) {
    const rows = pastedVariableRows(event.clipboardData.getData("text/plain"));
    if (!rows) return;
    event.preventDefault();
    const { ops, problems } = pastedVariableEdits(variables, rows);
    if (problems.length) return setNotice(pastedRowsText(problems));
    const result = await commit(ops);
    if (result?.problem) return setNotice(expressionProblem(result.problem));
    setNotice(null);
    setAdded(ops.map(op => op.name));
  }

  function listKeys(event) {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Enter") return;
    event.preventDefault();
    if (event.key === "Enter") return editorRef.current?.focus();
    const index = names.indexOf(selected) + (event.key === "ArrowDown" ? 1 : -1);
    if (names[index]) select(names[index]);
  }

  const tag = (text, color) => <span style={{ ...muted, color, flex: "none" }}>{text}</span>;
  return <div data-variable-panel="ga" style={{ flex: 1, minHeight: 0, display: "grid", gap: "var(--space-2)",
    gridTemplateRows: "auto auto minmax(0, 1fr) auto" }}>
    <style>{katexCss}</style>
    <div style={{ ...line, justifyContent: "space-between" }}>
      <h3 style={{ margin: 0 }}>변수</h3>
      <span style={muted}>{Object.keys(variables).length}개</span>
    </div>
    <ui.Input compact aria-label="변수 찾기" placeholder="찾기" value={query} spellCheck={false}
      onChange={event => setQuery(event.target.value)}
      onKeyDown={event => { if (event.key === "Enter" && names[0]) { select(names[0]); editorRef.current?.focus(); } }} />
    <div ref={listRef} role="listbox" aria-label="회로 변수" tabIndex={0} onKeyDown={listKeys}
      style={{ overflow: "auto", minHeight: 0, border, borderRadius: "var(--id-radius-sm)" }}>
      {names.map(name => {
        const variable = variables[name];
        const isSelected = name === selected && !adding;
        const relation = references.includes(name) ? "참조" : users.includes(name) ? "사용" : null;
        return <div key={name} role="option" aria-selected={isSelected} data-variable-row={name}
          onClick={() => select(name)} onDoubleClick={() => { select(name); setTimeout(() => editorRef.current?.focus()); }}
          style={{ ...line, justifyContent: "space-between", padding: "3px var(--space-2)", cursor: "default",
            borderBottom: "var(--border-width) solid var(--id-color-border-subtle)",
            ...(added.includes(name) && { boxShadow: "inset var(--space-1) 0 0 var(--id-color-accent)" }),
            ...(relation && { background: "color-mix(in srgb, var(--id-color-accent-blue) 12%, transparent)" }),
            ...(isSelected && { background: "var(--id-color-surface-selected)", color: "var(--id-color-text-selected)" }) }}>
          <span style={{ ...line, gap: "var(--space-1)" }}>
            <span style={{ fontFamily: "var(--font-family-mono)" }}>{name}</span>
            {relation && tag(relation === "참조" ? "← 참조" : "→ 사용", "var(--id-color-accent-blue)")}
          </span>
          <span style={{ ...muted, color: "inherit", fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" }}>{resultText(variable)}</span>
        </div>;
      })}
      <div style={{ padding: "var(--space-1)" }}>
        <ui.Input compact ref={newName} aria-label="새 변수 이름" placeholder="+ 새 변수 이름" spellCheck={false} autoComplete="off"
          value={adding?.name ?? ""} readOnly={disabled}
          onFocus={() => { if (!adding) { setAdding({ name: "" }); setDraft(null); setFailure(null); } }}
          onChange={event => { setAdding({ name: event.target.value }); setFailure(null); }}
          onPaste={paste}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if ((event.key === "Tab" && !event.shiftKey) || event.key === "Enter") {
              event.preventDefault();
              editorRef.current?.focus();
            }
            if (event.key === "Escape") { setAdding(null); setDraft(null); }
          }} />
      </div>
      {notice && <p role="alert" style={{ ...muted, color: "var(--id-color-danger)", whiteSpace: "pre-line", margin: "var(--space-1)" }}>{notice}</p>}
    </div>
    <section aria-label="변수 편집" data-variable-editor="" style={{ display: "grid", gap: "var(--space-1)", borderTop: border, paddingTop: "var(--space-2)", minWidth: 0 }}>
      {adding ? <span style={{ fontWeight: "var(--font-weight-semibold)" }}>새 변수 {adding.name ? "· " + adding.name : ""}</span>
        : current ? <div style={line}>
          <ui.Input compact aria-label={target + " 이름"} value={rename ?? target} spellCheck={false} style={{ flex: 1, minWidth: 0 }}
            onChange={event => setRename(event.target.value)} onBlur={submitRename}
            onKeyDown={event => { if (event.key === "Enter") submitRename(); if (event.key === "Escape") setRename(null); }} />
          <ui.Button type="button" size="sm" variant="ghost" disabled={disabled}
            onClick={async () => {
              const result = await commit([{ op: "removeVariable", name: target }]);
              if (result?.problem) setFailure(result.problem); else if (result) select(null);
            }}>삭제</ui.Button>
        </div> : <span style={muted}>목록에서 변수를 고르거나 맨 아래에 새 이름을 쓰세요.</span>}
      {(adding || current) && <FormulaEditor key={adding ? "+" : target} ui={ui} value={text} candidates={candidates}
        problem={located} editorRef={editorRef} autoFocus={false} minLines={2} maxLines={8}
        label={(adding ? "새 변수" : target) + " 수식"}
        onChange={value => { setDraft(value); setFailure(null); }}
        onApply={apply}
        onCancel={() => { setDraft(null); setFailure(null); if (adding) newName.current?.focus(); }}
        onTab={event => {
          if (event.shiftKey && adding) { event.preventDefault(); return newName.current?.focus(); }
          if (adding && !event.shiftKey && (adding.name.trim() || text.trim())) { event.preventDefault(); apply(); }
        }}
        onLeave={event => {
          if (!adding && intent.op && !event.relatedTarget?.closest?.("[data-variable-editor]")) apply();
        }} />}
      {(adding || current) && <div style={{ ...line, alignItems: "baseline" }}>
        <span style={{ ...muted, flex: "none" }}>{intent.op && shown !== current ? "미리보기" : "계산 결과"}</span>
        <Result variable={shown} />
      </div>}
      {current && !adding && <div style={{ display: "grid", gap: 2 }}>
        <span style={muted}>사용처</span>
        <UseList ui={ui} paths={current.uses} jumpToPart={jumpToPart} select={select} />
        {references.length > 0 && <span style={muted}>참조: {references.join(", ")}</span>}
      </div>}
    </section>
  </div>;
}

// 나 ---------------------------------------------------------------------------------------------

// Mocked: the file keeps variables in name order without notes. The sheet's order, blank lines
// and comments live only in this screen until the file format can store them.
const sheets = new Map();

function defaultText(variables) {
  return sortNames(variables).flatMap(name => {
    const [first, ...rest] = String(variables[name].source).split("\n");
    return [`${name} = ${first}`, ...rest];
  }).join("\n") + "\n";
}

/** Lines `name = formula  # note`. An indented line continues the formula above it. */
export function parseSheet(text) {
  const defs = [];
  const errors = [];
  let offset = 0;
  text.split("\n").forEach((raw, index) => {
    const hash = raw.indexOf("#");
    const code = hash < 0 ? raw : raw.slice(0, hash);
    const last = defs.at(-1);
    if (code.trim() && /^\s/.test(code) && last?.end === index - 1) {
      const body = code.trimEnd();
      last.source += "\n" + body;
      last.segments.push({ text: offset, source: last.source.length - body.length, length: body.length });
      last.end = index;
    } else if (code.trim()) {
      const match = /^(\s*)([A-Za-z_]\w*)\s*=\s*/.exec(code);
      if (!match) errors.push({ line: index, message: "이름 = 수식 형태로 쓰세요." });
      else {
        const body = code.slice(match[0].length).trimEnd();
        defs.push({ name: match[2], source: body, start: index, end: index,
          segments: [{ text: offset + match[0].length, source: 0, length: body.length }] });
      }
    }
    offset += raw.length + 1;
  });
  return { defs, errors };
}

function sourceToText(def, index) {
  const segment = [...def.segments].reverse().find(item => item.source <= index) ?? def.segments[0];
  return segment.text + Math.min(index - segment.source, segment.length);
}

function sheetOps(defs, variables, previous) {
  const ops = [];
  const present = new Set(defs.map(def => def.name));
  const missing = Object.keys(variables).filter(name => !present.has(name));
  defs.forEach((def, index) => {
    const existing = ownEntry(variables, def.name);
    // A new name where an old one stood on the same line is a rename, so references follow it.
    const was = previous?.[index];
    if (!existing && was && missing.includes(was)) {
      ops.push({ op: "renameVariable", name: was, newName: def.name });
      missing.splice(missing.indexOf(was), 1);
      if (def.source !== String(variables[was].source)) ops.push({ op: "setVariable", name: def.name, value: def.source });
    } else if (!existing || def.source !== String(existing.source)) {
      if (def.source.trim()) ops.push({ op: "setVariable", name: def.name, value: def.source });
    }
  });
  for (const name of missing) ops.push({ op: "removeVariable", name });
  return ops;
}

export function VariableSheet({ ui, sheet, adapter, commit, jumpToPart, file }) {
  const variables = sheet.layout.variables;
  const context = useContext(sheet, adapter);
  const key = file + "|" + (sheet.scope ?? "");
  const [text, setText] = React.useState(() => sheets.get(key) ?? defaultText(variables));
  const [caretDef, setCaretDef] = React.useState(null);
  const [failure, setFailure] = React.useState(null);
  const dirty = React.useRef(false);
  const appliedNames = React.useRef(null);
  const { defs, errors } = React.useMemo(() => parseSheet(text), [text]);
  appliedNames.current ??= defs.map(def => def.name);
  const ops = React.useMemo(() => sheetOps(defs, variables, appliedNames.current), [defs, variables]);
  const preview = useEditPreview(context, ops.length && !errors.length ? ops : null);
  const problem = failure ?? preview?.error;
  const problemName = problem?.path?.split("/")[2];
  const problemDef = defs.find(def => def.name === problemName)
    ?? (problem?.operation && defs.find(def => def.name === ops[problem.operation - 1]?.name || def.name === ops[problem.operation - 1]?.newName));
  let located = null;
  if (problem && problemDef) {
    const inSource = locateProblem(problem, problemDef.source);
    located = inSource?.end !== undefined
      ? { ...inSource, start: sourceToText(problemDef, inSource.start), end: sourceToText(problemDef, inSource.end),
        line: problemDef.start + inSource.line, message: `${problemDef.name}: ${inSource.message}` }
      : { message: `${problemDef.start + 1}줄 ${problemDef.name}: ${inSource?.message ?? expressionProblem(problem)}` };
  } else if (problem) located = { message: expressionProblem(problem) };
  else if (errors.length) located = { message: `${errors[0].line + 1}줄: ${errors[0].message}` };
  const shownVariables = preview?.response?.variables ?? variables;

  // Recalculation, undo or edits elsewhere update the formulas in place and keep order and notes.
  const ownApply = React.useRef(0);
  React.useEffect(() => {
    if (ownApply.current) { ownApply.current -= 1; return; }
    const current = parseSheet(latest.current.text);
    if (dirty.current || !sheetOps(current.defs, variables, appliedNames.current).length) return;
    const text = latest.current.text;
    const defs = current.defs;
    const lines = text.split("\n");
    for (const def of [...defs].reverse()) {
      const variable = ownEntry(variables, def.name);
      const replacement = variable ? defaultText({ [def.name]: variable }).trimEnd().split("\n") : [];
      const note = lines[def.start].includes("#") ? "  " + lines[def.start].slice(lines[def.start].indexOf("#")) : "";
      if (replacement.length) replacement[0] += note;
      lines.splice(def.start, def.end - def.start + 1, ...replacement);
    }
    const known = new Set(defs.map(def => def.name));
    const extra = sortNames(variables).filter(name => !known.has(name));
    const next = (lines.join("\n").replace(/\n*$/, "\n") + (extra.length ? defaultText(Object.fromEntries(extra.map(name => [name, variables[name]]))) : ""));
    setText(next);
    appliedNames.current = parseSheet(next).defs.map(def => def.name);
  }, [variables]);
  React.useEffect(() => { sheets.set(key, text); }, [key, text]);

  const latest = React.useRef(null);
  latest.current = { text, variables };
  // One apply at a time: lines typed while one waits go out with the next.
  const applying = React.useRef(null);
  async function apply() {
    if (applying.current) { applying.current.again = true; return; }
    applying.current = { again: false };
    try {
      await applyNow();
    } finally {
      const { again } = applying.current;
      applying.current = null;
      if (again) apply();
    }
  }
  async function applyNow() {
    const parsed = parseSheet(latest.current.text);
    const pending = sheetOps(parsed.defs, latest.current.variables, appliedNames.current);
    if (!pending.length || parsed.errors.length) return;
    ownApply.current += 1;
    const result = await commit(pending);
    if (!result || result.problem) ownApply.current = Math.max(0, ownApply.current - 1);
    if (result?.problem) return setFailure(result.problem);
    if (!result) return;
    if (result.variables) latest.current.variables = result.variables;
    setFailure(null);
    dirty.current = false;
    appliedNames.current = parsed.defs.map(def => def.name);
  }

  function caret(position, value) {
    const lineIndex = value.slice(0, position).split("\n").length - 1;
    const def = parseSheet(value).defs.find(item => item.start <= lineIndex && lineIndex <= item.end);
    const name = def?.name ?? null;
    // Leaving a formula applies the sheet, like Enter in the table.
    if (name !== caretDef) {
      setCaretDef(name);
      latest.current.text = value;
      if (dirty.current) apply();
    }
  }

  const gutter = text.split("\n").map((_, index) => {
    const def = defs.find(item => item.start === index);
    if (!def) return errors.some(error => error.line === index) ? "⚠" : "";
    if (def === problemDef) return "⚠ 오류";
    return resultText(ownEntry(shownVariables, def.name));
  }).join("\n");
  const focusVariable = ownEntry(variables, caretDef);
  const candidates = React.useMemo(() => formulaCandidates(variables, caretDef), [variables, caretDef]);

  return <div data-variable-panel="na" style={{ flex: 1, minHeight: 0, display: "grid", gap: "var(--space-2)", gridTemplateRows: "auto minmax(0, 1fr) auto" }}>
    <div style={{ ...line, justifyContent: "space-between" }}>
      <h3 style={{ margin: 0 }}>변수</h3>
      <span style={muted}>{ops.length ? `적용 전 ${ops.length}` : `${defs.length}개`}</span>
    </div>
    <div style={{ minHeight: 0, overflow: "auto" }}>
      <FormulaEditor ui={ui} value={text} candidates={candidates} problem={located} autoFocus={false}
        label="변수 시트" enterBreaks noWrap minLines={24} maxLines={60} gutter={gutter}
        hintText="Enter 줄바꿈 · 다른 변수 줄로 옮기면 적용 · 들여쓴 줄은 위 수식에 이어짐 · # 뒤는 설명"
        onChange={value => { dirty.current = true; setFailure(null); setText(value); }}
        onCaret={caret}
        onCancel={() => {}}
        onLeave={() => { if (dirty.current) apply(); }} />
    </div>
    <div aria-label="고른 변수" style={{ display: "grid", gap: 2, borderTop: border, paddingTop: "var(--space-1)", minHeight: 44 }}>
      {focusVariable ? <>
        <span style={muted}>{caretDef} 사용처</span>
        <UseList ui={ui} paths={focusVariable.uses} jumpToPart={jumpToPart} />
      </> : <span style={muted}>변수 줄에 커서를 두면 사용처를 보여 줍니다.</span>}
    </div>
  </div>;
}
