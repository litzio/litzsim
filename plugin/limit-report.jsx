import React from "react";
import { badge } from "./ac-markers.jsx";
import { formatSI } from "./parts.js";
import { locatedPart } from "./subcircuits.js";

// #992 spike. Two ways to show which blocks were held at a limit, and when.
// "a": one line in the status bar that opens a list. "b": a mark on each block.
export const LIMIT_PLAN = () => globalThis.__limitPlan ?? "a";

const muted = "var(--id-color-text-muted)";
const time = value => formatSI(value, { unit: "s", digits: 3 });
const total = item => item.upper_s + item.lower_s;
const share = (item, stop) => {
  const percent = 100 * total(item) / stop;
  return percent < 1 ? "1% 미만" : `${Math.round(percent)}%`;
};

export function when(item) {
  if (item.count === 1) {
    return item.atEnd ? `${time(item.first_s)}부터 끝까지` : item.first_s === 0 ? `처음 ${time(item.last_s)}`
      : `${time(item.first_s)} ~ ${time(item.last_s)}`;
  }
  const count = `${item.count.toLocaleString("ko-KR")}번`;
  return item.atEnd ? `${time(item.first_s)}부터 끝까지 ${count}`
    : item.first_s === 0 ? `처음 ${time(item.last_s)} 동안 ${count}` : `${time(item.first_s)} ~ ${time(item.last_s)}, ${count}`;
}

// Blocks still held at the end come first, then the longest.
const ordered = limits => [...limits].sort((a, b) => b.atEnd - a.atEnd || total(b) - total(a));

function limitText(item, rootDocument) {
  const found = locatedPart(rootDocument, item.partId);
  const scope = found?.trail.at(-1)?.definition;
  const part = found && (scope === undefined ? rootDocument : rootDocument.subcircuits[scope]).parts[found.id];
  if (part?.type === "dutyPwm" || part?.type === "digitalPwm") {
    return [item.upper_s && "듀티 1 초과", item.lower_s && "듀티 0 미만"].filter(Boolean).join(", ");
  }
  const value = key => part?.parameters[key] === undefined ? "" : ` ${part.parameters[key]}`;
  return [item.upper_s && "상한" + value("max"), item.lower_s && "하한" + value("min")].filter(Boolean).join(", ");
}

function Strip({ bins, width = 120, height = 10 }) {
  const step = width / bins.length;
  return <svg width={width} height={height} aria-hidden="true" style={{ display: "block" }}>
    <StripMarks {...{ bins, step, height }} />
  </svg>;
}

function StripMarks({ bins, step, height }) {
  return <>
    <rect width={step * bins.length} height={height} fill="currentColor" opacity={0.12} />
    {bins.map((share, i) => share > 0 && <rect key={i} x={i * step} width={Math.max(step, 1.5)} height={height}
      fill="currentColor" opacity={0.3 + 0.6 * Math.min(1, share)} />)}
  </>;
}

function LimitRows({ limits, stop, rootDocument, reveal }) {
  const cell = { padding: "2px var(--space-2)", whiteSpace: "nowrap", textAlign: "start", fontWeight: "normal" };
  return <table aria-label="한계에 걸린 블록" style={{ borderCollapse: "collapse", fontSize: "var(--font-size-sm)", fontVariantNumeric: "tabular-nums" }}>
    <thead><tr style={{ color: muted, fontSize: "var(--font-size-xs)" }}>
      <th style={cell}>블록</th><th style={cell}>한계</th><th style={cell}>언제</th>
      <th style={cell}>모두 합해</th><th style={cell}>{`0 ~ ${time(stop)}`}</th>
    </tr></thead>
    <tbody>{ordered(limits).map(item => <tr key={item.partId} data-limit-row={item.partId}>
      <td style={{ ...cell, paddingInlineStart: 0 }}>
        <button type="button" disabled={!locatedPart(rootDocument, item.partId)} title="회로에서 보기"
          onClick={() => reveal(item.partId)} style={{ font: "inherit", border: 0, padding: "2px var(--space-2)", cursor: "pointer",
            background: "transparent", color: "var(--id-color-interaction, var(--id-color-text))", textDecoration: "underline" }}>{item.partId}</button>
      </td>
      <td style={cell}>{limitText(item, rootDocument)}</td>
      <td style={cell}>{when(item)}</td>
      <td style={cell}>{`${time(total(item))} · ${share(item, stop)}`}</td>
      <td style={{ ...cell, color: muted }}><Strip bins={item.bins} /></td>
    </tr>)}</tbody>
  </table>;
}

export function LimitPopover({ ui, anchor, close, side, ...rows }) {
  return <ui.Popover anchor={anchor} open compact side={side ?? "bottom"} align="start" label="한계에 걸린 블록"
    onOpenChange={open => { if (!open) close(); }}>
    <div style={{ overflow: "auto", maxHeight: "16rem" }}><LimitRows {...rows} /></div>
  </ui.Popover>;
}

export function LimitLine({ ui, ...rows }) {
  const anchor = React.useRef(null);
  const [open, setOpen] = React.useState(false);
  const [first, ...rest] = ordered(rows.limits);
  return <>
    <button ref={anchor} type="button" data-limit-line="" aria-expanded={open} onClick={() => setOpen(!open)}
      title="한계에 걸린 블록과 시각 보기"
      style={{ font: "inherit", color: "inherit", background: "transparent", border: 0, padding: "0 var(--space-1)",
        cursor: "pointer", textDecoration: "underline", textDecorationStyle: "dotted", textUnderlineOffset: 3 }}>
      {`한계에 걸림 · ${first.partId} ${when(first)}${rest.length ? ` · 외 ${rest.length}` : ""}`}
    </button>
    {open && <LimitPopover ui={ui} {...rows} anchor={anchor.current} side="top" close={() => setOpen(false)} />}
  </>;
}

const short = item => item.atEnd ? "끝까지" : item.count === 1 ? time(total(item)) : `${item.count.toLocaleString("ko-KR")}번`;

export function LimitBadges({ limits, trail, layout, zoom, open }) {
  const prefix = trail.map(step => step.id + "/").join("");
  const groups = new Map();
  for (const item of limits) {
    if (!item.partId.startsWith(prefix)) continue;
    const id = item.partId.slice(prefix.length).split("/")[0];
    groups.set(id, [...groups.get(id) ?? [], item]);
  }
  const solid = [...layout.symbols, ...layout.labels].map(item => item.bounds);
  const obstacles = [...solid, ...layout.segments.map(({ from, to }) => ({
    min: from.map((n, i) => Math.min(n, to[i])), max: from.map((n, i) => Math.max(n, to[i])),
  }))];
  const bounds = { min: [-1e6, -1e6], max: [1e6, 1e6] };
  return <g>{layout.symbols.filter(symbol => groups.has(symbol.id)).map(symbol => {
    const items = ordered(groups.get(symbol.id));
    const inside = prefix + symbol.id !== items[0].partId;
    const text = inside ? `안쪽 ${items.length} · ${short(items[0])}` : `한계 ${short(items[0])}`;
    const width = 18 + 10 * [...text].length;
    const at = [symbol.center[0], symbol.bounds.max[1]];
    const spot = badge(at, width, zoom, obstacles, bounds, solid);
    if (!spot) return null;
    const bins = items[0].bins.map((_, i) => Math.max(...items.map(item => item.bins[i])));
    return <g key={symbol.id} data-limit-badge={symbol.id} role="button" tabIndex={0} aria-label={`${symbol.id} ${text}`}
      style={{ cursor: "pointer", color: "#4b5563" }} onPointerDown={event => event.stopPropagation()}
      onClick={event => { event.stopPropagation(); open({ anchor: event.currentTarget, limits: items }); }}>
      <line x1={at[0]} y1={at[1]} x2={spot.x} y2={spot.y} stroke="currentColor" strokeWidth={1} strokeDasharray="2 2" vectorEffect="non-scaling-stroke" />
      <g transform={`translate(${spot.x} ${spot.y}) scale(${1 / zoom})`}>
        <rect x={-width / 2} y={-13} width={width} height={26} rx={4} fill="#fff" stroke="currentColor" />
        <text y={1} textAnchor="middle" fontSize={11} fill="currentColor" style={{ fontFamily: "var(--font-sans, sans-serif)" }}>{text}</text>
        <g transform={`translate(${-width / 2 + 6} 5)`}><StripMarks bins={bins} step={(width - 12) / bins.length} height={4} /></g>
      </g>
    </g>;
  })}</g>;
}
