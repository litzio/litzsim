import React from "react";
import { isComposing } from "./field-edits.js";
import { limitedBlocks, limitedSides, limitedSummary, limitedTotal, limitedWhen, shortTime } from "./limit-report.js";

const cell = { padding: "2px var(--space-2)", whiteSpace: "nowrap", textAlign: "start", fontWeight: "normal" };
const link = { font: "inherit", border: 0, background: "transparent", cursor: "pointer", textDecoration: "underline" };
const TITLE = "한계에 걸린 블록";

/** Share of each slice of the run spent at a limit. */
function Timeline({ percents }) {
  const [width, height] = [2.5, 10];
  return <svg width={width * percents.length} height={height} aria-hidden="true" style={{ display: "block" }} fill="currentColor">
    <rect width={width * percents.length} height={height} opacity={0.12} />
    {percents.map((percent, i) => percent > 0 &&
      <rect key={i} x={i * width} width={width} height={height} opacity={0.3 + 0.006 * percent} />)}
  </svg>;
}

function LimitTable({ run, reveal }) {
  return <table aria-label={TITLE} style={{ borderCollapse: "collapse", fontSize: "var(--font-size-sm)", fontVariantNumeric: "tabular-nums" }}>
    <thead><tr style={{ color: "var(--id-color-text-muted)", fontSize: "var(--font-size-xs)" }}>
      {["블록", "한계", "언제", "모두 합해", `0 ~ ${shortTime(run.stopTime)}`].map(name => <th key={name} scope="col" style={cell}>{name}</th>)}
    </tr></thead>
    <tbody>{limitedBlocks(run).map(item => <tr key={item.partId} data-limit-row={item.partId}>
      <th scope="row" style={{ ...cell, padding: 0 }}>{reveal
        ? <button type="button" title="회로에서 보기" onClick={() => reveal(item.partId)}
          style={{ ...link, ...cell, color: "var(--id-color-text)" }}>{item.partId}</button>
        : <span style={cell}>{item.partId}</span>}</th>
      <td style={cell}>{limitedSides(item)}</td>
      <td style={cell}>{limitedWhen(item, run.state === "canceled")}</td>
      <td style={cell}>{limitedTotal(item, run.limits.end_s)}</td>
      <td style={{ ...cell, color: "var(--id-color-text-muted)" }}><Timeline percents={item.timelinePercent} /></td>
    </tr>)}</tbody>
  </table>;
}

/** Whether the list of `run` is open. It does not come back when the same run is shown again. */
export function useLimitList(run) {
  const [openFor, setOpenFor] = React.useState(null);
  const id = limitedBlocks(run).length ? run.runId : null;
  if (openFor !== null && openFor !== id) setOpenFor(null);
  return [id !== null && openFor === id, open => setOpenFor(open ? id : null)];
}

/** One muted line about the run's limited blocks. It opens the list; nothing is shown when no block was limited. */
export function LimitLine({ ui, run, open, setOpen, reveal }) {
  const anchor = React.useRef(null);
  const summary = limitedSummary(run);
  if (!summary) return null;
  const close = () => {
    anchor.current?.focus();
    setOpen(false);
  };
  return <>
    <button ref={anchor} type="button" data-limit-line="" aria-expanded={open} aria-haspopup="dialog" title={summary}
      onClick={() => setOpen(!open)}
      style={{ ...link, color: "inherit", padding: "0 var(--space-1)", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis",
        whiteSpace: "nowrap", textDecorationStyle: "dotted", textUnderlineOffset: 3 }}>{summary}</button>
    <ui.Popover anchor={anchor.current} open={open} onOpenChange={setOpen} compact side="top" align="start" label={TITLE}>
      {open && <div style={{ overflow: "auto", maxHeight: "16rem" }} onKeyDown={event => {
        if (event.key !== "Escape" || event.defaultPrevented || isComposing(event)) return;
        event.stopPropagation();
        close();
      }}><LimitTable run={run} reveal={reveal && (partId => { close(); reveal(partId); })} /></div>}
    </ui.Popover>
  </>;
}
