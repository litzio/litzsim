import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import { editorRequest } from "./compensator.jsx";
import { isComposing } from "./field-edits.js";
import { recordingDetail } from "./plot.js";
import { sizeText } from "./run-clear.jsx";
import { changesFromPrevious, changesToCurrent } from "./run-changes.js";

const line = "var(--border-width) solid var(--id-color-border-subtle)";
const muted = { color: "var(--id-color-text-muted)" };
const cell = { padding: "var(--space-1) var(--space-2)", borderBottom: line, verticalAlign: "top", textAlign: "start", whiteSpace: "nowrap" };
const styles = {
  panel: { display: "grid", gridTemplateRows: "auto minmax(0, 1fr)", gap: "var(--space-1)", boxSizing: "border-box",
    width: "max-content", maxWidth: "min(44rem, calc(100vw - 2rem))", maxHeight: "min(40rem, 70vh)", fontSize: "var(--font-size-sm)" },
  bases: { display: "flex", flexWrap: "wrap", gap: "var(--space-1)", alignItems: "center" },
  foot: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: "var(--space-2)",
    borderTop: line, paddingTop: "var(--space-1)", fontVariantNumeric: "tabular-nums" },
  scroll: { overflow: "auto", minHeight: 0, scrollbarGutter: "stable" },
  table: { borderCollapse: "separate", borderSpacing: 0, fontVariantNumeric: "tabular-nums" },
  head: { ...cell, ...muted, fontWeight: "normal", position: "sticky", top: 0, zIndex: 1, background: "var(--id-color-surface)" },
  changes: { ...cell, whiteSpace: "normal", overflowWrap: "anywhere", minWidth: "12rem", width: "100%" },
};
const BASES = [
  { id: "previous", label: "앞 실행", heading: "앞 실행에서 바꾼 값" },
  { id: "current", label: "지금 회로", heading: "지금 회로와 다른 값 (실행 값 → 지금)" },
];
const MAX_NAME = 100;

/**
 * How every run differs from the circuit now: the document of the editor while its tab is
 * open, unsaved changes included, otherwise the saved file. A comparison made for another
 * revision is never returned.
 */
function useCurrentComparison(adapter, { file, value, editor }, runs, enabled) {
  const [compared, setCompared] = useState(null);
  const listed = runs.map(run => run.runId).join("\n");
  const key = JSON.stringify([file, value, editor]);
  useEffect(() => {
    if (!enabled || !value) return undefined;
    let current = true;
    (async () => {
      if (editor) await editorRequest(adapter.channel, file, value, "tuningSource");
      if (!current) return;
      const reply = await adapter.call("compareRuns", { file, expectedRevision: value, editor });
      // The saved file can change before the next check of its revision, which compares again.
      if (current && reply.revision === value) setCompared({ key, runs: reply.runs });
    })().catch(() => {
      if (current) setCompared(previous => previous?.key === key ? previous : { key, failed: true });
    });
    return () => { current = false; };
  }, [adapter, key, listed, enabled]);
  return compared?.key === key ? compared : null;
}

function NameField({ ui, run, label, tabIndex, onName, onLeave }) {
  const saved = run.name ?? "";
  const [draft, setDraft] = useState(null);
  const saving = useRef(false);
  const commit = async () => {
    if (draft === null || saving.current) return;
    if (draft.trim() !== saved) {
      saving.current = true;
      // A name that could not be saved stays in the field.
      const stored = await onName(run, draft.trim());
      saving.current = false;
      if (!stored) return;
    }
    setDraft(null);
  };
  return <ui.Input compact aria-label={label} value={draft ?? saved} placeholder="이름 없음" title="이름을 붙인 실행은 자동 정리에서 빠집니다." maxLength={MAX_NAME}
    spellCheck={false} autoComplete="off" tabIndex={tabIndex} style={{ width: "9rem" }}
    onChange={event => setDraft(event.target.value)} onBlur={commit}
    onKeyDown={event => {
      if (isComposing(event)) return;
      if (event.key === "Enter") {
        event.preventDefault();
        event.stopPropagation();
        commit();
        onLeave();
      } else if (event.key === "Escape" && draft !== null && draft !== saved) {
        event.preventDefault();
        event.stopPropagation();
        setDraft(null);
      }
    }} />;
}

function Changes({ described }) {
  const { sweep, changes = [], note, base } = described;
  return <>
    {base && <div style={muted}>{base}</div>}
    {sweep && <div>{sweep}</div>}
    {changes.map((text, index) => <div key={index}>{text}</div>)}
    {note && <div style={muted}>{note}</div>}
  </>;
}

function RunTable({ ui, adapter, runs, describe, runId, circuit, onChoose, onName, onClear, close }) {
  const [base, setBase] = useState("previous");
  const [active, setActive] = useState(runId);
  const rows = useRef(new Map());
  const compared = useCurrentComparison(adapter, circuit, runs, base === "current");
  const at = Math.max(0, runs.findIndex(run => run.runId === active));
  const activeId = runs[at]?.runId;
  const detail = recordingDetail(runs[at]);
  // Start on the run being shown. The Host keeps focus that is already inside the popover.
  useLayoutEffect(() => rows.current.get(activeId)?.focus(), []);
  const clock = id => {
    const run = runs.find(item => item.runId === id);
    return run && describe(run).time;
  };
  const { heading } = BASES.find(item => item.id === base);
  const source = !circuit.value ? "지금 회로를 읽을 수 없음" : compared?.failed ? "지금 회로와 비교하지 못함"
    : circuit.editor ? "편집 중인 회로와 비교" : "저장된 회로와 비교";

  function move(event) {
    if (isComposing(event) || event.ctrlKey || event.metaKey || event.altKey) return;
    const field = event.target.tagName === "INPUT";
    const last = runs.length - 1;
    const to = { ArrowUp: at - 1, ArrowDown: at + 1, ...(field ? {} : { Home: 0, End: last }) }[event.key];
    if (to !== undefined) {
      event.preventDefault();
      const row = rows.current.get(runs[Math.min(last, Math.max(0, to))].runId);
      (field ? row?.querySelector("input") : row)?.focus();
    } else if (event.key === "Enter" && !field) {
      event.preventDefault();
      if (!event.repeat) onChoose(activeId);
    }
  }

  return <div style={styles.panel} onKeyDown={event => {
    if (event.key !== "Escape" || event.defaultPrevented || isComposing(event)) return;
    event.stopPropagation();
    close();
  }}>
    <div role="group" aria-label="바꾼 값 비교 기준" style={styles.bases}>
      <span>비교 기준</span>
      {BASES.map(({ id, label }) => <ui.Button key={id} size="sm" variant={base === id ? "default" : "ghost"}
        aria-pressed={base === id} onClick={() => setBase(id)}>{label}</ui.Button>)}
      {base === "current" && <span role="status" style={muted}>{source}</span>}
    </div>
    <div style={styles.scroll}>
      <table role="grid" aria-label="실행 기록" style={styles.table} onKeyDown={move}>
        <thead><tr>{["시각", "이름", heading, "길이"].map(label =>
          <th key={label} scope="col" style={styles.head}>{label}</th>)}</tr></thead>
        <tbody>{runs.map(run => {
          const { time, day, length, size, marks } = describe(run);
          const described = base === "previous" ? changesFromPrevious(run, clock)
            : !circuit.value || compared?.failed ? { note: source } : changesToCurrent(run, compared?.runs[run.runId]);
          const tabIndex = run.runId === activeId ? 0 : -1;
          return <tr key={run.runId} className="litzsim-run-row" data-run-id={run.runId} aria-selected={run.runId === runId}
            tabIndex={tabIndex} onFocus={() => setActive(run.runId)} onClick={() => onChoose(run.runId)}
            ref={element => { if (element) rows.current.set(run.runId, element); else rows.current.delete(run.runId); }}>
            <td style={cell}>
              <div><span style={muted}>{day}</span> {time}</div>
              {marks.length > 0 && <div style={muted}>{marks.join(" · ")}</div>}
            </td>
            <td style={cell} onClick={event => event.stopPropagation()}>
              <NameField ui={ui} run={run} label={`${time} 실행 이름`} tabIndex={tabIndex} onName={onName}
                onLeave={() => rows.current.get(run.runId)?.focus()} />
            </td>
            <td style={styles.changes}><Changes described={described} /></td>
            <td style={cell}>
              <div>{length}</div>
              {size && <div style={muted}>{size}</div>}
            </td>
          </tr>;
        })}</tbody>
      </table>
    </div>
    {detail && <div role="status" style={{ overflowWrap: "anywhere", maxHeight: "20vh", overflow: "auto", padding: "var(--space-2)" }}>
      <strong>{clock(activeId)} 파형 기록</strong>
      <div>{detail}</div>
    </div>}
    <div style={styles.foot}>
      <span style={muted}>{`실행 ${runs.length}개 · ${sizeText(runs.reduce((sum, run) => sum + (run.sizeBytes ?? 0), 0))}`}</span>
      <ui.Button size="sm" onClick={onClear}>이 회로 비우기…</ui.Button>
    </div>
  </div>;
}

/** The header button that names the shown run and opens the table of every run. */
export function RunPicker({ ui, text, hintId, style, ...table }) {
  const [anchor, setAnchor] = useState(null);
  const [open, setOpen] = useState(false);
  const close = () => {
    setOpen(false);
    anchor?.focus();
  };
  return <>
    <ui.Button size="sm" variant="outline" aria-label={`실행 기록 ${text}`} aria-describedby={hintId} aria-haspopup="dialog"
      aria-expanded={open} data-run-id={table.runId} style={{ ...style, minWidth: 0, justifyContent: "space-between", overflow: "hidden" }}
      onClick={event => { setAnchor(event.currentTarget); setOpen(shown => !shown); }}
      onKeyDown={event => {
        if (event.key !== "ArrowDown" || open) return;
        event.preventDefault();
        setAnchor(event.currentTarget);
        setOpen(true);
      }}>
      <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{text}</span>
      <span aria-hidden="true">▾</span>
    </ui.Button>
    <ui.Popover anchor={anchor} open={open} onOpenChange={setOpen} side="bottom" align="start" compact label="실행 기록">
      {open && <RunTable ui={ui} {...table} close={close} onChoose={id => { close(); table.onChoose(id); }}
        onClear={() => { close(); table.onClear(); }} />}
    </ui.Popover>
  </>;
}
