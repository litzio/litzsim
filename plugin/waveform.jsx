import React from "react";
import { Guidance, ellipsis } from "./guidance.jsx";
import { fieldKeys, isComposing } from "./field-edits.js";
import { copyBlockReason, wavePng } from "./wave-image.js";
import { formatSI, parseSI } from "./parts.js";
import {
  LEFT_VALUE_HINT, addPlotSignal, applyToAll, axisUnits, changePlotSignals, chooseWaveformRun, waveformChoices, formatValue, keepSignals, niceStep, outdatedList, panRange,
  plotChannelSelection, plotDragDelta, plotRanges, plotSignalLabel, readTimeAxis, renamePlotSignal, resetPlotRanges, setPlotChannels,
  showsTimeAxis, tickLabels, ticks, timeAxisProblem, toggleSignalAxis, unseenResult, watchPlotTheme, zoomAxis, zoomRange,
} from "./plot.js";
import {
  HELLO_SIGNAL, PROGRESS_EXPIRES_MS, canRefreshWave, defaultWaveCursors, errorNotice, failureText, fileName, integrationStepText, postSignal,
  matchesCircuit, progressAfterResult, readSignal, readWaveFrame, receiveRunProgress, recordedCircuit, recordedTime, resultSession, resultStatus, runSignal, sameFile, sameResult, screenRunId, watchCircuitRevision, waveformTimeRange,
  MAX_GRAPHS, circuitResult, newWaveGraph, removeWaveGraph, waveformRunSelection, waveTargets, waveTimeView, waveViewSession,
  waveViewSourceKey,
} from "./rules.js";
import { watchLatestRun } from "./recent-runs.js";
import { activeRun, elapsedLabel, observeRun, outsideRun, RUN_POLL_MS } from "./run-progress.js";
import { RunStatus, RunTime, useRunDisplay } from "./run-progress.jsx";
import { runSummary } from "./run-changes.js";
import { ClearDialog, clearRuns, clearedText } from "./run-clear.jsx";
import { RunPicker } from "./run-table.jsx";
import { LimitLine, useLimitList } from "./limit-report.jsx";

// PSIM-style waveform window, a Litzio screen of its own beside the circuit screen or
// in another window. It shows the last result: the circuit screen signals a completed
// run over the screen channel, and a window that opens later reads the same pointer
// from the plugin storage. Every probe of a completed run is recorded; the user
// adds empty graphs and picks the signals of each. Graphs, axes, grids and cursors
// are screen state only, remembered in the plugin storage and never written to the
// circuit. All data comes from the core: `wave` (per-pixel extremes of original rows)
// and `measure` (cursor rows and interval statistics). Canvases are drawn directly from
// input handlers and core replies, not through React renders, and a reply for an older
// view is dropped. A window without width (a hidden tab) does not ask for traces and
// catches up when it is shown again.
const LEGEND_HEIGHT = 22;
const MARGIN = { edge: 2, label: 6, cursor: 16, bottom: 20, noTimeAxis: 7 };
const WIDE_HEADER = 900;
const missingCircuit = "기록된 회로 파일을 찾을 수 없거나 읽을 수 없습니다.";
// The compact heading only says "파형". The rest of the old title allowance now holds 새 결과.
const HEADER_TITLE_ROOM = 40;
const WHEEL = 0.0015;
// Grid lines are about this many CSS pixels apart when their step is automatic.
const TIME_SPACING = 110;
const LEVEL_SPACING = 28;
const AXES = ["left", "right"];
const AXIS_NAME = { left: "왼쪽", right: "오른쪽" };
// The single entry of the run list when the result is a waveform file.
const FILE_RUN = "file";
const SAVE_VIEW_MS = 300;
const VIEW_NOTICES = {
  save: "파형 설정을 저장하지 못했습니다. 탭을 다시 열면 그래프 구성이 이어지지 않을 수 있습니다.",
  read: "저장된 파형 설정을 읽지 못했습니다. 저장된 설정을 지키도록 이 탭의 그래프 구성은 저장하지 않습니다.",
};

const border = "var(--border-width) solid var(--id-color-border)";
const subtle = "var(--border-width) solid var(--id-color-border-subtle)";
const styles = {
  body: { position: "relative", display: "flex", flexDirection: "column", flex: 1, minHeight: 0, gap: "var(--space-1)" },
  graphs: { flex: 1, minHeight: 0, overflow: "auto", display: "flex", flexDirection: "column", gap: "var(--space-1)" },
  graph: { flex: "1 1 0", minHeight: "calc(var(--layout-screen-fill-min-height) * 0.55)", position: "relative", background: "var(--id-color-surface)" },
  legend: { position: "absolute", left: "var(--plot-left)", right: "var(--plot-right)", top: 0,
    height: LEGEND_HEIGHT, display: "flex", alignItems: "center", gap: "var(--space-1)",
    fontSize: "var(--font-size-sm)", fontWeight: "var(--font-weight-semibold)" },
  legendEntries: { display: "flex", flex: 1, minWidth: 0, gap: "var(--space-3)" },
  legendLabel: { display: "inline-flex", gap: "var(--space-1)", minWidth: 0, overflow: "hidden", whiteSpace: "nowrap" },
  legendButton: { display: "inline-flex", minWidth: 0, padding: 0, border: "none", background: "transparent",
    font: "inherit", color: "inherit", cursor: "pointer" },
  graphTools: { display: "flex", flex: "none", alignItems: "center" },
  graphTool: { width: LEGEND_HEIGHT + 2, height: LEGEND_HEIGHT },
  ellipsis,
  menu: { display: "grid", gap: "var(--space-1)", minWidth: 0 },
  toolbar: { display: "flex", alignItems: "center", gap: "var(--space-1)", minWidth: 0, whiteSpace: "nowrap" },
  swatch: { width: "var(--space-4)", height: "var(--space-1)", borderRadius: "var(--id-radius-sm)" },
  canvas: { position: "absolute", inset: 0, width: "100%", height: "100%", display: "block", touchAction: "none", cursor: "crosshair", fontSize: "var(--font-size-xs)", fontFamily: "var(--font-family-sans)" },
  readout: { position: "relative", display: "flex", flexDirection: "column", gap: "var(--space-1)", fontSize: "var(--font-size-sm)" },
  facts: { display: "flex", alignItems: "center", flexWrap: "wrap", gap: "var(--space-4)", fontVariantNumeric: "tabular-nums" },
  tableWrap: { overflow: "auto", maxHeight: "var(--layout-reading-preview-height)", border, borderRadius: "var(--id-radius-md)" },
  table: { width: "100%", borderCollapse: "collapse", fontVariantNumeric: "tabular-nums" },
  th: { textAlign: "left", fontWeight: "var(--font-weight-semibold)", padding: "var(--space-1) var(--space-3)", borderBottom: subtle, whiteSpace: "nowrap" },
  thNumber: { textAlign: "right", fontWeight: "var(--font-weight-semibold)", padding: "var(--space-1) var(--space-3)", borderBottom: subtle, whiteSpace: "nowrap" },
  td: { textAlign: "right", padding: "var(--space-1) var(--space-3)", borderBottom: subtle, whiteSpace: "nowrap" },
  status: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-1) var(--space-3)", fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" },
  form: { display: "grid", gridTemplateColumns: "max-content minmax(0, 1fr)", alignItems: "center", columnGap: "var(--space-3)", rowGap: "var(--space-2)", fontSize: "var(--font-size-sm)" },
  formLabel: { color: "var(--id-color-text-muted)" },
  formHeading: { gridColumn: "1 / -1", margin: 0, marginTop: "var(--space-2)", paddingTop: "var(--space-2)", borderTop: subtle },
  note: { margin: 0, fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" },
  inline: { display: "inline-flex", alignItems: "center", gap: "var(--space-1)", whiteSpace: "nowrap" },
  pair: { display: "flex", alignItems: "center", gap: "var(--space-2)" },
  actions: { display: "flex", flexWrap: "wrap", justifyContent: "flex-end", gap: "var(--space-2)" },
  tools: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-2)" },
};

const READOUT = [["signal", "신호"], ["a", "A 값"], ["b", "B 값"], ["delta", "B − A"], ["average", "A–B 평균"],
  ["rms", "A–B RMS"], ["minimum", "A–B 최소"], ["maximum", "A–B 최대"]];
const shownChannels = (graphs, channels) => [...new Set(graphs.flatMap(graph => graph.signals.map(signal => signal.name)))]
  .filter(name => channels?.some(channel => channel.name === name));
const runKeyOf = (source, runId, load) => (source && runId ? `${JSON.stringify(source)}\n${runId}\n${load}` : null);
const resultIssue = run => ({ missing: "결과 파일 없음", damaged: "결과 파일 손상" })[run?.resultError?.code];
const runTime = run => new Date(run.startedAt).toLocaleString("ko-KR", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });
const runClock = { hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" };

const signalRow = { ...styles.inline, display: "flex", height: 32, paddingInline: "var(--space-1)",
  fontSize: "var(--font-size-sm)", borderTop: subtle };
const signalCheck = { width: 14, height: 14, flex: "none", margin: 0, accentColor: "var(--id-color-accent)" };

// The selected signal's own controls: display name, axis and removal from the graph.
function SignalEdit({ ui, signal, onSignal, close }) {
  const [draft, setDraft] = React.useState(plotSignalLabel(signal));
  const other = toggleSignalAxis(signal).axis;
  const unit = axisUnits([signal]);
  return <div style={{ ...styles.menu, width: "min(16rem, 75vw)" }}>
    <span style={{ ...styles.note, ...styles.ellipsis }} title={signal.name}>
      {unit ? `${signal.name} (${unit})` : signal.name}</span>
    <ui.Input compact size={1} autoFocus aria-label={`${signal.name} 표시 이름`} placeholder={signal.name}
      value={draft} autoComplete="off" spellCheck={false} onFocus={event => event.currentTarget.select()}
      onChange={event => setDraft(event.target.value)} onKeyDown={fieldKeys(() => {
        onSignal(item => [renamePlotSignal(item, draft)]);
        close();
      })} />
    <div role="group" aria-label="축" style={styles.pair}>
      {AXES.map(axis => <ui.Button key={axis} size="sm" variant={signal.axis === axis ? "outline" : "ghost"}
        aria-pressed={signal.axis === axis} style={{ flex: 1 }}
        title={signal.axis === axis ? `${AXIS_NAME[axis]} 축에 있습니다` : `${AXIS_NAME[axis]} 축으로 옮기기`}
        onClick={() => { if (axis === other) onSignal(item => [toggleSignalAxis(item)]); }}>{`${AXIS_NAME[axis]} 축`}</ui.Button>)}
    </div>
    <MenuButton ui={ui} danger onClick={() => { close(true); onSignal(() => []); }}>그래프에서 빼기</MenuButton>
  </div>;
}

/*! @license lucide-react 1.47.0 icon geometry
 * When Litzio Host updates Lucide, copy the geometry from the same version.
 *
 * ISC License
 *
 * Copyright (c) 2026 Lucide Icons and Contributors
 *
 * Permission to use, copy, modify, and/or distribute this software for any
 * purpose with or without fee is hereby granted, provided that the above
 * copyright notice and this permission notice appear in all copies.
 *
 * THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
 * WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
 * MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
 * ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
 * WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
 * ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
 * OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
 *
 * ---
 *
 * The following Lucide icons are derived from the Feather project:
 *
 * airplay, alert-circle, alert-octagon, alert-triangle, aperture, arrow-down-circle, arrow-down-left, arrow-down-right, arrow-down, arrow-left-circle, arrow-left, arrow-right-circle, arrow-right, arrow-up-circle, arrow-up-left, arrow-up-right, arrow-up, at-sign, calendar, cast, check, chevron-down, chevron-left, chevron-right, chevron-up, chevrons-down, chevrons-left, chevrons-right, chevrons-up, circle, clipboard, clock, code, columns, command, compass, corner-down-left, corner-down-right, corner-left-down, corner-left-up, corner-right-down, corner-right-up, corner-up-left, corner-up-right, crosshair, database, divide-circle, divide-square, dollar-sign, download, external-link, feather, frown, hash, headphones, help-circle, info, italic, key, layout, life-buoy, link-2, link, loader, lock, log-in, log-out, maximize, meh, minimize, minimize-2, minus-circle, minus-square, minus, monitor, moon, more-horizontal, more-vertical, move, music, navigation-2, navigation, octagon, pause-circle, percent, plus-circle, plus-square, plus, power, radio, rss, search, server, share, shopping-bag, sidebar, smartphone, smile, square, table-2, tablet, target, terminal, trash-2, trash, triangle, tv, type, upload, x-circle, x-octagon, x-square, x, zoom-in, zoom-out
 *
 * The MIT License (MIT) (for the icons listed above)
 *
 * Copyright (c) 2013-present Cole Bemis
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */
const WAVE_ICONS = {
  ChevronRight: [["path", { d: "m9 18 6-6-6-6", key: "mthhwq" }]],
  ChevronDown: [["path", { d: "m6 9 6 6 6-6", key: "qrunsl" }]],
  Check: [
    ["path", { d: "M20 6 9 17l-5-5", key: "1gmf2c" }],
  ],
  Info: [
    ["circle", { cx: "12", cy: "12", r: "10", key: "1mglay" }],
    ["path", { d: "M12 16v-4", key: "1dtifu" }],
    ["path", { d: "M12 8h.01", key: "e9boi3" }],
  ],
  CircleHelp: [
    ["circle", { cx: "12", cy: "12", r: "10", key: "1mglay" }],
    ["path", { d: "M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3", key: "1u773s" }],
    ["path", { d: "M12 17h.01", key: "p32p05" }],
  ],
  Copy: [
    ["rect", { width: "14", height: "14", x: "8", y: "8", rx: "2", ry: "2", key: "17jyea" }],
    ["path", { d: "M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2", key: "zix9uf" }],
  ],
  Ellipsis: [
    ["circle", { cx: "12", cy: "12", r: "1", key: "41hilf" }],
    ["circle", { cx: "19", cy: "12", r: "1", key: "1wjl8i" }],
    ["circle", { cx: "5", cy: "12", r: "1", key: "1pcz8c" }],
  ],
  Grid2X2: [
    ["path", { d: "M12 3v18", key: "108xh3" }],
    ["path", { d: "M3 12h18", key: "1i2n21" }],
    ["rect", { x: "3", y: "3", width: "18", height: "18", rx: "2", key: "h1oib" }],
  ],
  Maximize: [
    ["path", { d: "M8 3H5a2 2 0 0 0-2 2v3", key: "1dcmit" }],
    ["path", { d: "M21 8V5a2 2 0 0 0-2-2h-3", key: "1e4gt3" }],
    ["path", { d: "M3 16v3a2 2 0 0 0 2 2h3", key: "wsl5sc" }],
    ["path", { d: "M16 21h3a2 2 0 0 0 2-2v-3", key: "18trek" }],
  ],
  Pin: [
    ["path", { d: "M12 17v5", key: "bb1du9" }],
    ["path", { d: "M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z", key: "1nkz8b" }],
  ],
  PinOff: [
    ["path", { d: "M12 17v5", key: "bb1du9" }],
    ["path", { d: "M15 9.34V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H7.89", key: "znwnzq" }],
    ["path", { d: "m2 2 20 20", key: "1ooewy" }],
    ["path", { d: "M9 9v1.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h11", key: "c9qhm2" }],
  ],
  Plus: [
    ["path", { d: "M5 12h14", key: "1ays0h" }],
    ["path", { d: "M12 5v14", key: "s699le" }],
  ],
  Rows3: [
    ["rect", { width: "18", height: "18", x: "3", y: "3", rx: "2", key: "afitv7" }],
    ["path", { d: "M21 9H3", key: "1338ky" }],
    ["path", { d: "M21 15H3", key: "9uk58r" }],
  ],
  Ruler: [
    ["path", { d: "M21.3 15.3a2.4 2.4 0 0 1 0 3.4l-2.6 2.6a2.4 2.4 0 0 1-3.4 0L2.7 8.7a2.41 2.41 0 0 1 0-3.4l2.6-2.6a2.41 2.41 0 0 1 3.4 0Z", key: "icamh8" }],
    ["path", { d: "m14.5 12.5 2-2", key: "inckbg" }],
    ["path", { d: "m11.5 9.5 2-2", key: "fmmyf7" }],
    ["path", { d: "m8.5 6.5 2-2", key: "vc6u1g" }],
    ["path", { d: "m17.5 15.5 2-2", key: "wo5hmg" }],
  ],
  Sigma: [
    ["path", { d: "M18 7V5a1 1 0 0 0-1-1H6.5a.5.5 0 0 0-.4.8l4.5 6a2 2 0 0 1 0 2.4l-4.5 6a.5.5 0 0 0 .4.8H17a1 1 0 0 0 1-1v-2", key: "wuwx1p" }],
  ],
  Square: [
    ["rect", { width: "18", height: "18", x: "3", y: "3", rx: "2", key: "afitv7" }],
  ],
  Trash2: [
    ["path", { d: "M10 11v6", key: "nco0om" }],
    ["path", { d: "M14 11v6", key: "outv1u" }],
    ["path", { d: "M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6", key: "miytrc" }],
    ["path", { d: "M3 6h18", key: "d0wm0j" }],
    ["path", { d: "M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2", key: "e791ji" }],
  ],
};

function WaveIcon({ icon }) {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2}
    strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {icon.map(([tag, props]) => React.createElement(tag, props))}
  </svg>;
}

function IconButton({ ui, icon, label, hint = label, variant = "ghost", ...props }) {
  return <ui.Button size="icon" variant={variant} title={hint} aria-label={label} {...props}>
    <WaveIcon icon={icon} />
  </ui.Button>;
}

function MenuButton({ ui, icon, danger, style, children, ...props }) {
  return <ui.Button size="sm" variant="ghost" {...props}
    style={{ justifyContent: "flex-start", ...(danger && { color: "var(--id-color-danger)" }), ...style }}>
    {icon && <WaveIcon icon={icon} />}{children}
  </ui.Button>;
}

const closeOnEscape = close => event => {
  if (event.key !== "Escape" || event.defaultPrevented || isComposing(event)) return;
  event.stopPropagation();
  close();
};

function WavePopover({ ui, icon, triggerStyle, label, hint, side, align, compact, menuStyle = styles.menu, children, ...props }) {
  const [anchor, setAnchor] = React.useState(null);
  const [open, setOpen] = React.useState(false);
  const close = () => {
    anchor?.focus();
    setOpen(false);
  };
  return <>
    <IconButton ui={ui} icon={icon} style={triggerStyle} label={label} hint={hint} {...props} aria-expanded={open} aria-haspopup="dialog"
      onClick={event => { setAnchor(event.currentTarget); setOpen(shown => !shown); }} />
    <ui.Popover anchor={anchor} open={open} onOpenChange={setOpen} side={side} compact={compact} align={align} label={label}>
      {open && <div style={menuStyle} onKeyDown={closeOnEscape(close)}>{children(close)}</div>}
    </ui.Popover>
  </>;
}

function GraphTools({ ui, index, channels, graph, copy, pickerWidth, onSelect, onSignal, onSettings, onRemove }) {
  const label = `그래프 ${index + 1} 그림 복사`;
  return <div style={styles.graphTools}>
    <IconButton ui={ui} icon={copy.done ? WAVE_ICONS.Check : WAVE_ICONS.Copy}
      style={{ ...styles.graphTool, pointerEvents: "auto" }} label={label}
      hint={copy.reason || label} disabled={!!copy.reason} onClick={copy.onClick} />
    <WavePopover ui={ui} data-add-signal="" icon={WAVE_ICONS.Plus} triggerStyle={styles.graphTool} label={`그래프 ${index + 1}에 신호 추가`}
      compact align="start" hint="신호 추가" disabled={!channels.length}
      menuStyle={{ ...styles.menu, minHeight: 0, gridTemplateRows: "auto auto minmax(0, 1fr)",
        width: `calc(${pickerWidth}px - 2 * (var(--space-1) + var(--border-width)))` }}>{() =>
      <SignalPicker ui={ui} channels={channels} signals={graph.signals} onSelect={onSelect} onSignal={onSignal} />
    }</WavePopover>
    <IconButton ui={ui} icon={WAVE_ICONS.Grid2X2} style={styles.graphTool} label={`그래프 ${index + 1} 축·격자`}
      hint="축·격자" onClick={onSettings} />
    <IconButton ui={ui} icon={WAVE_ICONS.Trash2} style={styles.graphTool} className="litzsim-wave-danger"
      label={`그래프 ${index + 1} 삭제`} hint="그래프 삭제" onClick={onRemove} />
  </div>;
}

function SignalPicker({ ui, channels, signals, onSelect, onSignal }) {
  const [query, setQuery] = React.useState("");
  const [folded, setFolded] = React.useState(() => new Set());
  const { grouped, groups, matches, selected } = plotChannelSelection(channels, signals, query, folded);
  // Start with the unfiltered rows. Filtering or folding only changes the scroll contents.
  const [rows] = React.useState(() => channels.length + (grouped ? groups.length : 0));
  const all = matches.length > 0 && selected.size === matches.length;

  function toggle(path) {
    setFolded(previous => {
      const next = new Set(previous);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  function channelRow(channel) {
    const { name, unit } = channel;
    const signal = selected.get(name);
    return <div key={name} style={signalRow}>
      <label title={name} style={{ ...styles.pair, flex: 1, minWidth: 0 }}>
        <input type="checkbox" aria-label={name} style={signalCheck} checked={!!signal}
          onChange={event => onSelect([channel], event.target.checked)} />
        <span style={{ ...styles.ellipsis, color: signal?.color, fontWeight: signal && "var(--font-weight-semibold)" }}>
          {name.slice(name.lastIndexOf("/") + 1)}
        </span>
      </label>
      <span style={{ ...styles.formLabel, fontSize: "var(--font-size-xs)" }}>{unit}</span>
      <div role="group" aria-label={`${name} 축`} style={{ ...styles.inline, gap: 2 }}>
        {AXES.map(axis => {
          const pressed = signal?.axis === axis;
          const label = `${AXIS_NAME[axis]} 축`;
          return <ui.Button key={axis} size="sm" variant={pressed ? "default" : "ghost"}
            style={{ width: 28, height: 24, padding: 0, fontSize: "var(--font-size-xs)" }}
            disabled={!signal} aria-pressed={pressed} aria-label={label}
            title={pressed ? `${label}에 있습니다` : `${label}으로 옮기기`}
            onClick={() => { if (!pressed) onSignal(name, item => [toggleSignalAxis(item)]); }}>
            {axis === "left" ? "L" : "R"}
          </ui.Button>;
        })}
      </div>
    </div>;
  }

  return <>
    <ui.Input compact autoFocus size={1} type="search" aria-label="신호 검색" placeholder="이름 또는 단위 검색"
      value={query} onChange={event => setQuery(event.target.value)} onKeyDown={fieldKeys(() => {
        const first = matches.find(channel => !selected.has(channel.name));
        if (first) onSelect([first], true);
      })} />
    <div style={{ ...signalRow, borderTop: "none", justifyContent: "space-between" }}>
      <label style={{ ...styles.pair, fontWeight: "var(--font-weight-semibold)" }}>
        <input type="checkbox" style={signalCheck} checked={all} disabled={!matches.length}
          ref={node => { if (node) node.indeterminate = selected.size > 0 && !all; }}
          onChange={event => onSelect(matches, event.target.checked)} />
        보이는 것 모두
      </label>
      <span role="status" style={{ ...styles.formLabel, fontSize: "var(--font-size-xs)" }}>
        {`${selected.size} / ${matches.length} 선택`}
      </span>
    </div>
    {/* Fit above or below + even at mid-height. */}
    <div key={query} style={{ overflowY: "auto", height: rows * 32, maxHeight: "clamp(64px, round(down, 50vh - 108px, 32px), 384px)", minWidth: 0 }}>
      {groups.map(({ path, items, open }) => <React.Fragment key={path}>
        {grouped && <button type="button" className="litzsim-signal-group" aria-expanded={open}
          disabled={!!query.trim()} onClick={() => toggle(path)}>
          <span aria-hidden="true" style={{ width: 14, flex: "none" }}>{open ? "▾" : "▸"}</span>
          <span title={path || "최상위"} style={styles.ellipsis}>{path || "최상위"}</span>
          <span style={{ ...styles.formLabel, fontSize: "var(--font-size-xs)", fontWeight: "normal" }}>{items.length}개</span>
        </button>}
        {open && items.map(channelRow)}
      </React.Fragment>)}
      {!groups.length && <p role="status" style={styles.note}>검색 결과가 없습니다.</p>}
    </div>
  </>;
}

function HeaderDetail({ text, style, children }) {
  const id = React.useId();
  return <span className="litzsim-wave-detail" style={style}>
    {children(id)}
    <span id={id} className="litzsim-wave-hint" role="tooltip">{text}</span>
  </span>;
}

function RecordingHint({ name }) {
  const id = React.useId();
  return <span className="litzsim-recording">
    <span role="img" tabIndex={0} aria-label={name + " 파형 기록"} aria-describedby={id} title="">
      <WaveIcon icon={WAVE_ICONS.Info} />
    </span>
    <span role="tooltip" id={id} className="litzsim-wave-hint">{LEFT_VALUE_HINT}</span>
  </span>;
}

function LegendLabel({ ui, signal, onSignal, onReveal }) {
  const [anchor, setAnchor] = React.useState(null);
  const [open, setOpen] = React.useState(false);
  const name = plotSignalLabel(signal);
  const unit = axisUnits([signal]);
  const text = unit ? `${name} (${unit})` : name;
  // Focus goes back to the name, or to the plot when the signal left the graph.
  const close = removed => {
    setOpen(false);
    (removed ? anchor?.closest("[data-graph]")?.querySelector("canvas") : anchor)?.focus();
  };
  return <>
    <button type="button" className="litzsim-wave-legend-label" aria-label={`${text} 신호 설정`}
      aria-haspopup="dialog" aria-expanded={open} style={styles.legendButton}
      onClick={event => { setAnchor(event.currentTarget); setOpen(shown => !shown); }}>
      <span style={{ ...styles.legendLabel, color: signal.color }} aria-hidden="true">
        <span style={styles.ellipsis}>{name}</span>
        {unit && <span>({unit})</span>}
      </span>
      <span className="litzsim-wave-hint" aria-hidden="true">{text}</span>
    </button>
    <ui.Popover anchor={anchor} open={open} onOpenChange={setOpen} side="bottom" align="start" compact label={`${signal.name} 신호 설정`}>
      {open && <div onKeyDown={closeOnEscape(close)}>
        <SignalEdit ui={ui} signal={signal} onSignal={onSignal} close={close} />
        {onReveal && <ui.Button size="sm" variant="ghost" onClick={() => { close(); onReveal(); }}>회로에서 보기</ui.Button>}
      </div>}
    </ui.Popover>
  </>;
}

/** The plot rectangle inside a canvas, in CSS pixels. Hit tests and drawing share it. */
function plotBox(canvas) {
  const [w, h] = [canvas.clientWidth, canvas.clientHeight];
  const bottom = canvas.hasAttribute("data-time-axis") ? MARGIN.bottom : MARGIN.noTimeAxis;
  const left = Number(canvas.dataset.plotLeft ?? MARGIN.edge);
  const right = Number(canvas.dataset.plotRight ?? MARGIN.edge);
  const top = LEGEND_HEIGHT + (canvas.hasAttribute("data-cursors") ? MARGIN.cursor : 0);
  return { w, h, x0: left, x1: Math.max(left + 1, w - right), y0: top, y1: Math.max(top + 1, h - bottom) };
}

const xOf = (box, [from, to], t) => box.x0 + ((t - from) / (to - from)) * (box.x1 - box.x0);

function timeAt(box, [from, to], x) {
  const fraction = Math.min(1, Math.max(0, (x - box.x0) / (box.x1 - box.x0)));
  return from + fraction * (to - from);
}

function palette(canvas) {
  const style = getComputedStyle(canvas);
  const token = name => style.getPropertyValue(name).trim();
  return {
    text: token("--id-color-text"), muted: token("--id-color-text-muted"), frame: token("--id-color-border"),
    grid: token("--id-color-border-subtle"), plot: token("--id-color-surface"), font: `${style.fontSize} ${style.fontFamily}`,
  };
}

/** Grid steps: the user's step unless it would draw too many lines, else 1-2-5 steps. */
function tickValues(low, high, step, pixels, spacing) {
  const auto = niceStep(high - low, Math.max(2, pixels / spacing));
  const chosen = step && ticks(low, high, step) ? step : auto;
  return { step: chosen, values: ticks(low, high, chosen) ?? [] };
}

/** Measure the same strings that will be drawn, with the actual canvas font. */
function measureAxis(ctx, range, step, height) {
  if (!range) return { margin: MARGIN.edge, values: [], labels: [] };
  const ticks = tickValues(...range, step, height, LEVEL_SPACING);
  const labels = tickLabels(ticks.values, ticks.step);
  const width = labels.reduce((maximum, label) => Math.max(maximum, ctx.measureText(label).width), 0);
  return { ...ticks, labels, margin: Math.ceil(width) + MARGIN.label + MARGIN.edge };
}

function drawGraph(canvas, graph, live) {
  const dpr = window.devicePixelRatio || 1;
  const box = plotBox(canvas);
  const [width, height] = [Math.round(box.w * dpr), Math.round(box.h * dpr)];
  if (canvas.width !== width || canvas.height !== height) [canvas.width, canvas.height] = [width, height];
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, box.w, box.h);
  paintGraph(ctx, box, palette(canvas), canvas.hasAttribute("data-time-axis"), graph, live);
}

/** Grids, traces, axes and cursors for the live canvas and the printable image. */
function paintGraph(ctx, box, colors, timeAxis, graph, live) {
  const { x0, x1, y0, y1 } = box;
  const view = live.view;
  const { settings } = graph;
  const data = name => live.exact?.series.get(name);

  const ranges = live.ranges.get(graph.id) ?? {};
  const axes = live.axisLayout.get(graph.id);
  const yOf = ([low, high]) => value => y1 - ((value - low) / (high - low)) * (y1 - y0);
  const gridAxis = ranges.left ? "left" : ranges.right ? "right" : null;

  ctx.fillStyle = colors.plot;
  ctx.fillRect(x0, y0, x1 - x0, y1 - y0);
  const time = tickValues(view[0], view[1], live.timeStep, x1 - x0, TIME_SPACING);
  const level = gridAxis ? axes[gridAxis] : null;
  const vertical = values => values.forEach(t => { const x = Math.round(xOf(box, view, t)) + 0.5; ctx.moveTo(x, y0); ctx.lineTo(x, y1); });
  const horizontal = values => values.forEach(v => { const y = Math.round(yOf(ranges[gridAxis])(v)) + 0.5; ctx.moveTo(x0, y); ctx.lineTo(x1, y); });
  ctx.lineWidth = 1;
  ctx.strokeStyle = colors.grid;
  if (settings.minor) {
    ctx.save();
    ctx.globalAlpha = 0.5;
    ctx.setLineDash([2, 3]);
    ctx.beginPath();
    vertical(ticks(view[0], view[1], time.step / 5) ?? []);
    if (level) horizontal(ticks(...ranges[gridAxis], level.step / 5) ?? []);
    ctx.stroke();
    ctx.restore();
  }
  if (settings.major) {
    ctx.beginPath();
    vertical(time.values);
    if (level) horizontal(level.values);
    ctx.stroke();
  }

  ctx.save();
  ctx.beginPath();
  ctx.rect(x0, y0, x1 - x0, y1 - y0);
  ctx.clip();
  ctx.lineWidth = 1.25;
  ctx.lineJoin = "round";
  for (const signal of graph.signals) {
    const series = data(signal.name);
    if (!series?.points.length || !ranges[signal.axis]) continue;
    const y = yOf(ranges[signal.axis]);
    ctx.strokeStyle = signal.color;
    ctx.beginPath();
    series.points.forEach((point, index) => {
      const x = xOf(box, view, point.t_s);
      if (index) ctx.lineTo(x, y(point.value));
      else ctx.moveTo(x, y(point.value));
    });
    ctx.stroke();
  }
  ctx.restore();

  ctx.strokeStyle = colors.frame;
  ctx.strokeRect(x0 + 0.5, y0 + 0.5, x1 - x0 - 1, y1 - y0 - 1);
  ctx.font = colors.font;
  ctx.fillStyle = colors.muted;
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  if (timeAxis) {
    const endLabel = live.run && !live.run.waveFile && view[0] === 0 && view[1] === live.full[1]
      ? formatValue(view[1], "s", 4) : null;
    const endWidth = endLabel ? ctx.measureText(endLabel).width : 0;
    const endX = Math.min(x1, box.w - endWidth / 2 - 1);
    tickLabels(time.values, time.step, "s").forEach((label, index) => {
      const half = ctx.measureText(label).width / 2;
      const x = Math.max(half, Math.min(box.w - half - 1, xOf(box, view, time.values[index])));
      if (!endLabel || x + half + 8 < endX - endWidth / 2) ctx.fillText(label, x, y1 + 4);
    });
    if (endLabel) ctx.fillText(endLabel, endX, y1 + 4);
  }
  for (const axis of AXES) {
    if (!ranges[axis]) continue;
    ctx.textAlign = axis === "left" ? "right" : "left";
    const x = axis === "left" ? x0 - MARGIN.label : x1 + MARGIN.label;
    ctx.textBaseline = "middle";
    const marks = axes[axis];
    const y = yOf(ranges[axis]);
    marks.labels.forEach((label, index) => ctx.fillText(label, x, y(marks.values[index])));
  }
  if (!graph.signals.length) {
    ctx.fillStyle = colors.muted;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    const hint = "더블클릭하거나 오른쪽 위 [+]에서 볼 신호를 고르세요";
    const available = Math.max(1, x1 - x0 - 12);
    const x = (x0 + x1) / 2;
    const y = (y0 + y1) / 2;
    if (ctx.measureText(hint).width > available && y1 - y0 >= 36) {
      ctx.fillText("더블클릭하거나", x, y - 8, available);
      ctx.fillText("오른쪽 위 [+]에서 볼 신호를 고르세요", x, y + 8, available);
    } else {
      ctx.fillText(hint, x, y, available);
    }
  }
  if (live.cursorsOn) {
    live.cursor.forEach((t, index) => {
      const x = Math.round(xOf(box, view, t)) + 0.5;
      if (x < x0 || x > x1) return;
      ctx.strokeStyle = colors.text;
      ctx.setLineDash(index ? [4, 3] : []);
      ctx.beginPath();
      ctx.moveTo(x, y0);
      ctx.lineTo(x, y1);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = colors.text;
      ctx.textAlign = "center";
      ctx.textBaseline = "bottom";
      ctx.fillText(index ? "B" : "A", x, y0 - 1);
    });
  }
}

function AxisSettings({ ui, index, graph, ranges, onApply, onApplyAll, onClose }) {
  const text = value => (value === null || value === undefined ? "" : formatValue(value, "", 6));
  const axisDraft = axis => {
    const set = graph.settings[axis];
    const shown = set.auto ? ranges?.[axis] : [set.min, set.max];
    return { auto: set.auto, min: text(shown?.[0]), max: text(shown?.[1]), stepAuto: set.step === null, step: text(set.step) };
  };
  const [draft, setDraft] = React.useState(() => ({
    major: graph.settings.major, minor: graph.settings.minor, left: axisDraft("left"), right: axisDraft("right"),
  }));
  const [problem, setProblem] = React.useState("");
  const [moved, setMoved] = React.useState(() => new Set());
  const placed = graph.signals.map(signal => moved.has(signal.name) ? toggleSignalAxis(signal) : signal);
  const set = patch => setDraft(current => ({ ...current, ...patch }));
  const setAxis = (axis, patch) => {
    setProblem("");
    setDraft(current => ({ ...current, [axis]: { ...current[axis], ...patch } }));
  };

  function settings() {
    const step = (auto, value, name) => {
      if (auto) return null;
      const parsed = parseSI(value);
      if (!(parsed > 0)) throw new Error(`${name} 간격은 0보다 큰 값이어야 합니다.`);
      return parsed;
    };
    const axis = side => {
      const value = draft[side];
      const result = { auto: value.auto, min: null, max: null, step: step(value.stepAuto, value.step, `${AXIS_NAME[side]} 축`) };
      if (!value.auto) {
        [result.min, result.max] = [parseSI(value.min), parseSI(value.max)];
        if (!(result.min < result.max)) throw new Error(`${AXIS_NAME[side]} 축의 최소는 최대보다 작은 값이어야 합니다.`);
      }
      return result;
    };
    return { major: draft.major, minor: draft.minor, left: axis("left"), right: axis("right") };
  }

  function submit(apply) {
    try {
      apply(settings(), moved);
    } catch (failure) {
      setProblem(failure.message);
    }
  }

  const check = (checked, onChange, label) => <label style={styles.inline}>
    <input type="checkbox" checked={checked} onChange={event => onChange(event.target.checked)} />{label}
  </label>;
  const field = (label, value, onChange, disabled, unit) => <label style={styles.inline}>
    <span>{label}</span>
    <ui.Input value={value} disabled={disabled} aria-label={`${label}${unit ? ` (${unit})` : ""}`} size={8} onChange={event => onChange(event.target.value)} />
    {unit && <span>{unit}</span>}
  </label>;
  const signals = axis => placed.filter(signal => signal.axis === axis);
  const move = name => setMoved(current => {
    const next = new Set(current);
    if (!next.delete(name)) next.add(name);
    return next;
  });

  const actions = <>
    <ui.Button variant="ghost" onClick={onClose}>취소</ui.Button>
    <ui.Button onClick={() => submit(onApplyAll)}>모든 그래프에 적용</ui.Button>
    <ui.Button onClick={() => submit(onApply)}>적용</ui.Button>
  </>;
  return <ui.Dialog open onOpenChange={open => { if (!open) onClose(); }}
    title={`그래프 ${index + 1} 축·격자`} size="wide" actions={actions}>
    <div style={styles.form}>
      <span style={styles.formLabel}>격자</span>
      <span style={styles.pair}>
        {check(draft.major, major => set({ major }), "주 격자")}
        {check(draft.minor, minor => set({ minor }), "보조 격자 (주 격자의 1/5)")}
      </span>
      {AXES.map(axis => <React.Fragment key={axis}>
        <h4 style={styles.formHeading}>
          {`${AXIS_NAME[axis]} 축 · ${signals(axis).map(plotSignalLabel).join(", ") || "신호 없음"}`}</h4>
        {signals(axis).length > 0 && <>
          <span style={styles.formLabel}>신호 이동</span>
          <span style={styles.tools}>{signals(axis).map(signal => <ui.Button key={signal.name} size="sm" variant="ghost" title={signal.name}
            onClick={() => move(signal.name)}>
            {`${plotSignalLabel(signal)} ${AXIS_NAME[toggleSignalAxis(signal).axis]} 축으로 옮기기`}
          </ui.Button>)}</span>
        </>}
        <span style={styles.formLabel}>범위</span>
        <span style={styles.pair}>
          {check(draft[axis].auto, auto => setAxis(axis, { auto }), "자동")}
          {field("최소", draft[axis].min, min => setAxis(axis, { min }), draft[axis].auto)}
          {field("최대", draft[axis].max, max => setAxis(axis, { max }), draft[axis].auto)}
        </span>
        <span style={styles.formLabel}>격자 간격</span>
        <span style={styles.pair}>
          {check(draft[axis].stepAuto, stepAuto => setAxis(axis, { stepAuto }), "자동")}
          {field("간격", draft[axis].step, step => setAxis(axis, { step }), draft[axis].stepAuto)}
        </span>
      </React.Fragment>)}
    </div>
    <p style={styles.note}>시간축은 모든 그래프가 함께 쓰며 위 도구의 X축 범위에서 정합니다. 자동 범위는 실행 전체의 최솟값·최댓값에 맞춥니다.
      [모든 그래프에 적용]은 격자·자동 선택을 모든 그래프에, 직접 입력한 축 범위와 간격은 같은 신호를 보이는 축에만 적용합니다.</p>
    <Guidance error={problem} />
  </ui.Dialog>;
}

/**
 * The shared time axis typed as numbers. It shows the live view (wheel, drag and double
 * click change the same range) except in fields being typed; Enter or [적용] applies all
 * three, and a refused field keeps its text and says why.
 */
function TimeAxis({ ui, live, full, step, onApply, onAuto }) {
  const [view, setShown] = React.useState(() => [...live.view]);
  const [draft, setDraft] = React.useState({});
  const [problems, setProblems] = React.useState({});
  React.useEffect(() => {
    live.onView = next => setShown([...next]);
    setShown([...live.view]);
    return () => { live.onView = null; };
  }, []);
  const values = { from: draft.from ?? view[0], to: draft.to ?? view[1], step: draft.step ?? step };
  const shown = value => (typeof value === "string" ? value : value === null ? "" : formatSI(value));
  const clear = () => { setDraft({}); setProblems({}); };

  function apply() {
    const result = readTimeAxis(values, full);
    if (result.problems) {
      setProblems(result.problems);
      return;
    }
    clear();
    onApply(result.range, result.step);
  }

  const problem = timeAxisProblem(problems);
  const field = (key, label, placeholder) => <React.Fragment>
    <label htmlFor={`litzsim-time-${key}`}>{label}</label>
    <span style={{ ...styles.pair, minWidth: 0 }}>
    <ui.Input id={`litzsim-time-${key}`} value={shown(values[key])} style={{ minWidth: 0 }} placeholder={placeholder} aria-label={`X축 ${label} (s)`}
      aria-invalid={problems[key] ? true : undefined} aria-describedby={problems[key] ? "litzsim-time-axis-problem" : undefined}
      onChange={event => {
        const text = event.target.value;
        setDraft(current => ({ ...current, [key]: text }));
        setProblems(current => ({ ...current, [key]: undefined }));
      }}
      onKeyDown={fieldKeys(apply)} />
    <span>s</span>
    </span>
  </React.Fragment>;
  return <div role="group" aria-label="X축 범위" style={{ ...styles.menu, paddingTop: "var(--space-2)", borderTop: subtle }}>
    <strong>X축 범위</strong>
    <div style={styles.form}>
      {field("from", "시작")}
      {field("to", "끝")}
      {field("step", "눈금 간격", "자동")}
    </div>
    <div style={styles.actions}>
      <ui.Button size="sm" onClick={apply}>적용</ui.Button>
      <ui.Button size="sm" title="실행 전체 시간과 자동 눈금 간격으로 되돌립니다." onClick={() => { clear(); onAuto(); }}>자동</ui.Button>
    </div>
    <Guidance id="litzsim-time-axis-problem" error={problem} />
  </div>;
}

const MAX_READOUT_SIGNALS = 12;

function measureWave(call, target, channels, from_s, to_s = from_s) {
  return call("measure", { ...target, channels, from_s, to_s });
}

function signalValues(measurement, endpoint) {
  return new Map(measurement.channels.map(series => [series.name, series[endpoint].value]));
}

// Keep pointer updates local to this layer so that
// moving over a trace neither repaints the canvases nor rebuilds the table.
function PlotReadouts({ areaRef, canvases, live, call, pointerOnAllGraphs, readout, children }) {
  const [pointer, setPointer] = React.useState(null);
  const [zooming, setZooming] = React.useState(false);
  const [pressed, setPressed] = React.useState(false);
  const [, refresh] = React.useReducer(n => n + 1, 0);
  const latest = React.useRef(null);
  const busy = React.useRef(false);
  const zoomTimer = React.useRef(null);
  const cursorValues = React.useMemo(() => readout && !readout.summaryOnly
    ? [signalValues(readout, "from"), signalValues(readout, "to")] : null, [readout]);

  function clear() {
    latest.current = null;
    setPointer(null);
  }

  React.useLayoutEffect(() => {
    live.onPlotFrame = () => {
      clear();
      if (live.showCursorValues && live.cursorsOn) refresh();
    };
    clear();
    return () => {
      latest.current = null;
      live.onPlotFrame = null;
    };
  }, [live.runKey, pointerOnAllGraphs]);
  React.useEffect(() => () => clearTimeout(zoomTimer.current), []);

  function zoom() {
    clear();
    setZooming(true);
    clearTimeout(zoomTimer.current);
    zoomTimer.current = setTimeout(() => setZooming(false), 140);
  }

  // At most one point request in flight. Skip all intermediate positions.
  async function measure() {
    if (busy.current) return;
    busy.current = true;
    while (latest.current) {
      const request = latest.current;
      const { time, channels } = request;
      let values;
      try {
        const result = await measureWave(call, live.target, channels, time);
        values = signalValues(result, "from");
      } catch {
        // A live run may not yet have a readable row. Never reuse an older value.
        values = new Map();
      }
      if (request !== latest.current) continue;
      latest.current = null;
      if (canRefreshWave(live, request)) setPointer({ ...request, values });
    }
    busy.current = false;
  }

  function track(event) {
    const canvas = event.target;
    if (event.buttons || zooming || live.drag || canvas.tagName !== "CANVAS") return clear();
    const box = plotBox(canvas);
    const { offsetX: x, offsetY: y } = event.nativeEvent;
    if (x < box.x0 || x > box.x1 || y < box.y0 || y > box.y1) return clear();
    const time = timeAt(box, live.view, x);
    if (pointer?.canvas === canvas && pointer.time === time && pointer.values) {
      setPointer({ ...pointer, y });
      return;
    }
    const targets = live.graphs.filter(g => pointerOnAllGraphs || canvases.current.get(g.id) === canvas);
    const channels = [...new Set(targets.flatMap(g => g.signals.slice(0, MAX_READOUT_SIGNALS).map(s => s.name)))];
    const request = { canvas, time, y, channels, seq: live.seq, runKey: live.runKey };
    if (!channels.length || (live.streaming && time > live.writtenTime)) return clear();
    setPointer(request);
    latest.current = request;
    measure();
  }

  function overlay(graph) {
    const canvas = canvases.current.get(graph.id);
    if (!canvas?.clientWidth) return null;
    const box = plotBox(canvas);
    const top = canvas.parentElement.offsetTop + box.y0;
    const height = box.y1 - box.y0;
    const x = time => xOf(box, live.view, time);
    function card(time, values, label, y) {
      if (!graph.signals.length || time < live.view[0] || time > live.view[1]) return null;
      const capacity = Math.floor((height - 10) / 18) - 1;
      const more = graph.signals.length > Math.min(MAX_READOUT_SIGNALS, capacity);
      const rows = graph.signals.slice(0, Math.max(0, Math.min(MAX_READOUT_SIGNALS, capacity - Number(more))));
      const left = x(time);
      const right = box.x1 - left;
      const flip = right < 220 && left - box.x0 > right;
      const h = (1 + rows.length + Number(more)) * 18 + 10;
      const below = y + 12 + h <= height;
      const dy = Math.max(0, Math.min(height - h, below ? y + 12 : y - h - 12));
      return <div key={label} className="litzsim-values" style={{
        top: top + dy, left: left + (flip ? -12 : 12), transform: flip ? "translateX(-100%)" : undefined,
        maxWidth: Math.max(0, (flip ? left - box.x0 : right) - 12), maxHeight: height,
      }}>
        <strong>{label}{formatValue(time, "s")}</strong>
        {rows.map(signal => <div key={signal.name} style={{ display: "flex", alignItems: "center", gap: "var(--space-2)" }}>
          <span style={{ ...styles.swatch, background: signal.color }} />
          <span style={{ ...styles.ellipsis, flex: 1 }}>{plotSignalLabel(signal)}</span>
          <span>{values ? formatValue(values.get(signal.name), axisUnits([signal])) : "…"}</span>
        </div>)}
        {more && <div>{graph.signals.length - rows.length}개 더</div>}
      </div>;
    }

    // Paint the pointer card last so it remains legible on a cursor line.
    return <React.Fragment key={graph.id}>
      {pointer && <div style={{ position: "absolute", top, height, left: x(pointer.time),
        borderLeft: "1px dashed var(--id-color-text-muted)" }} />}
      {showCursors && readout.cursor.map((time, i) =>
        card(time, cursorValues[i], i ? "B · " : "A · ", i ? height : 0))}
      {pointer && (pointerOnAllGraphs || canvas === pointer.canvas) &&
        card(pointer.time, pointer.values, "", canvas === pointer.canvas ? pointer.y - box.y0 : 0)}
    </React.Fragment>;
  }

  const showCursors = cursorValues && readout.cursor.every((t, i) => t === live.cursor[i]);
  return <div ref={areaRef} style={{ ...styles.graphs, position: "relative" }}
    onPointerMove={track} onPointerOut={clear} onScroll={clear}
    onPointerDown={event => { clear(); setPressed(event.target.tagName === "CANVAS" && event.button === 0); }}
    onPointerUp={() => setPressed(false)} onPointerCancel={() => setPressed(false)}
    onLostPointerCapture={() => setPressed(false)} onWheel={zoom}
    onKeyDown={event => { if (["Home", "=", "+", "-"].includes(event.key)) zoom(); }}>
    {children}
    {!pressed && !zooming && (showCursors || pointer) && <div aria-hidden="true" style={{ position: "absolute", inset: 0, pointerEvents: "none" }}>
      {live.graphs.map(overlay)}
    </div>}
  </div>;
}

function WaveformWindow({ ui, adapter, circuitFile, circuitRequest, waveOpen }) {
  const { useState, useRef, useMemo, useEffect, useLayoutEffect } = React;
  // The result to show (a run of a circuit file, or a waveform file) and whether the
  // storage has answered; what the circuit screens last said about their circuits and runs.
  const [published, setResult] = useState(null);
  const [restored, setRestored] = useState(false);
  // The remembered view was read, or the screen stopped waiting for it (see `VIEW_READ_WAIT_MS`).
  const [viewSettled, setViewSettled] = useState(false);
  const [viewNotice, setViewNotice] = useState(null);
  const [clearNotice, setClearNotice] = useState(null);
  const [clearing, setClearing] = useState(null);
  const [revision, setRevision] = useState(null);
  const [waveCircuit, setWaveCircuit] = useState(null);
  const [latestProgress, setProgress] = useState(null);
  const receiveResult = useRef(null);
  const [reload, setReload] = useState(0);
  // Results taken so far: one opened again is read again (see `resultSession`).
  const [resultOpens, setOpens] = useState(0);
  const opens = waveOpen?.request ?? resultOpens;
  // The run list as read for `loaded.source`; it stays shown while a newer result loads.
  const [loaded, setLoaded] = useState(null);
  const loadedPublication = useRef(null);
  const [choice, setChoice] = useState(null);
  const runId = choice?.runId;
  const requestedRun = useRef(null);
  const [selectedGraphs, setGraphs] = useState(() => [{ id: 1, ...newWaveGraph() }]);
  const [graphsReady, setGraphsReady] = useState(false);
  const [cursorsOn, setCursorsOn] = useState(false);
  const [tableCollapsed, setTableCollapsed] = useState(false);
  const [pointerOnAllGraphs, setPointerOnAllGraphs] = useState(false);
  const [showCursorValues, setShowCursorValues] = useState(false);
  const [readout, setReadout] = useState(null);
  const [drawn, setDrawn] = useState(null);
  const [editing, setEditing] = useState(null);
  const [timeStep, setTimeStep] = useState(null);
  const [showEachTimeAxis, setShowEachTimeAxis] = useState(false);
  const toolbarRef = useRef(null);
  const [capacity, setCapacity] = useState(3);
  const [headerWidth, setHeaderWidth] = useState(0);
  const [framePending, setFramePending] = useState(false);
  // Disabling the focused menu item during a write would dismiss its popover.
  const copying = useRef(false);
  const [copied, setCopied] = useState(null);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(null), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  // One error card in the window notification center; a different failure replaces it.
  const [error, setErrorNotice] = useState(null);
  const errorSeq = useRef(0);
  const rootRef = useRef(null);
  const areaRef = useRef(null);
  const canvases = useRef(new Map());
  const canvasRefs = useRef(new Map());
  const detach = useRef(new Map());
  const nextId = useRef(selectedGraphs.length + 1);
  const viewState = useRef(null);
  const viewPath = waveOpen?.path ?? circuitFile;
  const viewFile = useRef(viewPath);
  viewState.current ??= waveViewSession(adapter.call, viewPath);
  // Live drawing state, read by native input handlers between React renders.
  const live = useRef({
    sourceKey: null, view: [0, 1], full: [0, 1], exact: null, ranges: new Map(), cursor: [0, 0], seq: 0,
    waiting: false, measuring: false, measureAgain: false, measureSeq: 0, drag: null, width: 0, closed: false,
    stale: false, request: 0, onView: null, viewReady: false, viewDirty: false, saveTimer: null, restoredRun: null, viewNoticed: new Set(),
    drawFrame: null,
    extremes: new Map(), extremesThrough: new Map(), growingRanges: new Map(), autoRanges: new WeakMap(), axisLayout: new Map(),
  }).current;
  const result = waveOpen ? { waveFile: waveOpen.path } : circuitFile
    ? (sameFile(published?.file, circuitFile) ? { ...published, file: circuitFile } : { file: circuitFile })
    : published;
  const source = !circuitFile || loaded?.source.file === circuitFile ? loaded?.source ?? null : null;
  const runs = source ? loaded.runs : null;
  const file = source?.file;
  const waveFile = source?.waveFile;
  const waveLink = waveCircuit?.waveFile === waveFile && waveCircuit?.opens === opens ? waveCircuit : null;
  const circuitTarget = circuitFile ?? file ?? waveLink?.file;
  const selected = runs?.find(item => item.runId === runId) ?? null;
  const { run, status: chosenStatus } = waveformRunSelection(selected, file, latestProgress);
  const [limitsOpen, setLimitsOpen] = useLimitList(run);
  const attempt = !circuitFile || sameFile(latestProgress?.file, circuitFile) ? latestProgress : null;
  const [unreachable, setUnreachable] = useState(null);
  const progress = chosenStatus && chosenStatus === unreachable ? null
    : circuitFile ? chosenStatus ?? (!selected ? attempt : null) : latestProgress;
  const diskAttempt = selected !== unreachable && activeRun(selected) && selected.runId !== attempt?.runId ? selected : null;
  // While an older run is kept in view, `watchLatestRun` is enough to see the other one end.
  const watchedRun = activeRun(attempt) && !(attempt.outside && choice?.picked) ? attempt : diskAttempt;
  const watchedFile = watchedRun?.file ?? file;
  const display = useRunDisplay(progress);
  const streaming = activeRun(run);
  const writtenTime = Math.max(recordedTime(run) ?? -1, streaming ? recordedTime(chosenStatus) ?? -1 : -1);
  const full = waveformTimeRange(run);
  const runKey = runKeyOf(source, run?.runId, loaded?.load);
  // Filter for drawing only. Saved selections come back when a run has those channels again.
  const graphs = useMemo(() => run ? keepSignals(selectedGraphs, run.channels) : selectedGraphs, [selectedGraphs, run]);
  // What `wave`, `measure`, `pin` and `delete` are asked about: the waveform file or the run of the circuit file.
  const target = run?.waveFile ? { waveFile: run.waveFile } : { file, runId: selected?.runId };
  const appliedStep = integrationStepText(run?.integrationStep, run?.timeStepFormula);
  Object.assign(live, { runs, selected, run, runKey, target, source, graphs, selectedGraphs, cursorsOn, tableCollapsed,
    pointerOnAllGraphs, showCursorValues, timeStep, showEachTimeAxis, choice });
  const targetsReady = Boolean(circuitFile && runs && graphsReady);
  Object.assign(live, { streaming, writtenTime, targetsReady });
  const channelKey = shownChannels(graphs, run?.channels).join("\n");
  const revisionFile = circuitFile ?? file;
  const circuitRevision = revision?.file === revisionFile ? revision?.value ?? null : null;
  const simulationRevision = revision?.file === revisionFile ? revision?.simulationRevision : null;
  const pendingReveal = useRef(null);
  const unseen = circuitFile && sameFile(choice?.file, circuitFile) ? unseenResult(runs, choice) : null;

  function setError(message) {
    const seq = ++errorSeq.current;
    setErrorNotice(previous => errorNotice(previous, "wave", seq, message));
  }
  const fail = failure => setError(failureText(failure));

  useEffect(() => {
    live.closed = false;
    return () => {
      live.closed = true;
      if (live.drawFrame !== null) cancelAnimationFrame(live.drawFrame);
      live.drawFrame = null;
    };
  }, []);

  // Signals of the circuit screens, and the last result for a window that opened after
  // its signal (first opened, moved to another window, reloaded). The channel does not
  // replay, so the window also asks the circuit screens to repeat their state.
  useEffect(() => {
    if (waveOpen) return undefined;
    let open = true;
    const session = resultSession(adapter.storage, (pointer, count) => {
      if (!open) return;
      setResult(pointer);
      setOpens(count);
      setProgress(current => progressAfterResult(current, pointer));
    }, circuitFile, circuitResult(adapter.call));
    receiveResult.current = session.receive;
    function onSignal(message) {
      const signal = readSignal(message);
      if (!open || !signal || (circuitFile && !sameFile(signal.file, circuitFile))) return;
      if (live.targetsReady && signal.type === "waveQuery") {
        postSignal(adapter.channel, waveTargets(circuitFile, signal.partPath, live.run, live.graphs));
      } else if (live.targetsReady && signal.type === "addSignal" && signal.runId === live.run?.runId) {
        addSignal(signal.graphId, signal.name);
      }
      const requested = pendingReveal.current;
      if (signal.type === "circuit" && requested && sameFile(signal.file, requested.file)) {
        pendingReveal.current = null;
        if (Date.now() < requested.expires) postSignal(adapter.channel, { type: "revealSignal", file: requested.file, partPath: requested.partPath });
      }
      if (signal.type === "runsRemoved") live.runsRemoved?.();
      if (signal.type === "result") {
        // The older run kept in view is not read again for a run started elsewhere.
        if (!(signal.outside && live.choice?.picked)) session.receive(signal);
      } else if (signal.type === "progress") {
        const at = Date.now();
        setProgress(current => receiveRunProgress(current, signal, at));
      }
    }
    const restored = session.restore();
    let unsubscribe;
    try {
      unsubscribe = adapter.channel?.subscribe?.(onSignal);
    } catch { /* without the channel the window still shows the stored result */ }
    postSignal(adapter.channel, HELLO_SIGNAL);
    restored.then(() => {
      if (open) setRestored(true);
    });
    return () => {
      open = false;
      receiveResult.current = null;
      try { unsubscribe?.(); } catch { /* the Host already dropped the subscription */ }
    };
  }, [adapter, circuitFile, Boolean(waveOpen)]);

  // A request from the diagram must see both the selected run and the restored graph IDs.
  useEffect(() => {
    if (targetsReady) postSignal(adapter.channel, { type: "waveReady", file: circuitFile });
  }, [adapter, circuitFile, targetsReady]);

  useEffect(() => {
    if (!circuitFile || circuitRequest == null) return undefined;
    let current = true;
    adapter.call("readWaveformOpen", { file: circuitFile }).then(({ selection }) => {
      if (!current || !selection) return;
      requestedRun.current = selection;
      live.leaving = null;
      setReload(count => count + 1);
    }).catch(failure => {
      if (current) fail(failure);
    });
    return () => { current = false; };
  }, [adapter, circuitFile, circuitRequest]);

  // Litzio keeps this screen mounted when its entry file moves.
  useLayoutEffect(() => {
    if (viewFile.current === viewPath) return;
    const sourceAt = file => waveOpen ? { waveFile: file } : { file };
    if (live.sourceKey === waveViewSourceKey(sourceAt(viewFile.current))) {
      live.sourceKey = waveViewSourceKey(sourceAt(viewPath));
    }
    viewState.current = viewFile.current && circuitFile
      ? viewState.current.relocate(circuitFile)
      : waveViewSession(adapter.call, viewPath);
    viewFile.current = viewPath;
    saveView();
  }, [adapter.call, viewPath, circuitFile, Boolean(waveOpen)]);

  // The remembered graphs, time range, cursors and run. The run list waits for them, so no
  // graph can change before they arrive; a reply later than `VIEW_READ_WAIT_MS` still
  // replaces what was shown meanwhile. A view that could not be read is never replaced.
  useEffect(() => {
    let open = true;
    viewState.current.restore(() => { if (open) setViewSettled(true); }).then(({ status, view: stored }) => {
      if (!open) return;
      setViewSettled(true);
      setGraphsReady(true);
      if (status === "failed") {
        noteView("read");
        return;
      }
      live.viewReady = true;
      if (!stored) {
        if (live.viewDirty) saveView();
        return;
      }
      nextId.current = stored.graphs.length + 1;
      const kept = stored.graphs.map((graph, index) => ({ id: index + 1, ...graph }));
      setGraphs(kept);
      setTimeStep(stored.timeStep);
      setShowEachTimeAxis(stored.showEachTimeAxis);
      if (live.run) {
        fitTimeView(stored, live.full, live.sourceKey);
        fetchExact();
      } else {
        live.sourceKey = stored.sourceKey;
        if (stored.view) [live.view, live.full] = [stored.view, stored.full];
        if (stored.cursor) live.cursor = stored.cursor;
      }
      setCursorsOn(stored.cursorsOn);
      setTableCollapsed(stored.tableCollapsed);
      setPointerOnAllGraphs(stored.pointerOnAllGraphs);
      setShowCursorValues(stored.showCursorValues);
      restoreRun(stored.run);
    });
    // A window that closes (returned to the main window) runs no cleanup: send the waiting change now.
    const flush = () => {
      if (live.saveTimer === null) return;
      clearTimeout(live.saveTimer);
      writeView();
    };
    window.addEventListener("pagehide", flush);
    return () => {
      open = false;
      window.removeEventListener("pagehide", flush);
      // A change still waiting for its save is written now; the plugin host finishes it after the tab closes.
      flush();
    };
  }, []);

  /** One notice for each cause in this window; a later successful save removes the save notice. */
  function noteView(cause) {
    if (live.closed || live.viewNoticed.has(cause)) return;
    live.viewNoticed.add(cause);
    setViewNotice({ id: "view:" + cause, message: VIEW_NOTICES[cause], severity: "error" });
  }

  /** The run shown before the move, unless a newer run started since or it was deleted (see `chooseWaveformRun`). */
  function restoreRun(run) {
    if (!circuitFile || !run) return;
    if (!live.runs) {
      live.restoredRun = run;
      return;
    }
    setChoice(previous => chooseWaveformRun(live.runs, {
      current: { ...previous, file: circuitFile, picked: undefined, ...run }, preferred: live.preferredRun, circuitFile, attemptId: live.attemptId,
    }));
  }

  function writeView() {
    live.saveTimer = null;
    const shown = circuitFile && sameFile(live.choice?.file, circuitFile) ? live.choice : null;
    viewState.current.save({
      graphs: live.selectedGraphs.map(({ signals, settings }) => ({ signals, settings })),
      sourceKey: live.sourceKey, view: live.view, full: live.full, timeStep: live.timeStep, showEachTimeAxis: live.showEachTimeAxis,
      cursorsOn: live.cursorsOn, cursor: live.cursor, tableCollapsed: live.tableCollapsed,
      pointerOnAllGraphs: live.pointerOnAllGraphs, showCursorValues: live.showCursorValues, run: shown,
    }).then(stored => {
      if (!stored) noteView("save");
      else if (!live.closed) setViewNotice(notice => (notice?.id === "view:save" ? null : notice));
    });
  }

  /** Remember the view shortly after its last change; nothing is written before the stored view was read, or after it could not be. */
  function saveView() {
    if (!live.viewReady) {
      live.viewDirty = true;
      return;
    }
    clearTimeout(live.saveTimer);
    live.saveTimer = setTimeout(writeView, SAVE_VIEW_MS);
  }

  const viewSaved = useRef(false);
  useEffect(() => {
    // The first render has nothing of the user's to save.
    if (viewSaved.current) saveView();
    viewSaved.current = true;
  }, [selectedGraphs, timeStep, showEachTimeAxis, cursorsOn, tableCollapsed, pointerOnAllGraphs, showCursorValues, choice]);

  // When its circuit tab stops relaying, a known run can still be read from the core.
  useEffect(() => {
    if (!watchedFile || !watchedRun?.runId) return undefined;
    let current = true;
    const timer = setTimeout(async () => {
      try {
        const status = await adapter.call("status", { file: watchedFile, runId: watchedRun.runId }, () => current);
        if (!current) return;
        const at = Date.now();
        // An unannounced run in the list has no screen left that would tell of it.
        const observed = observeRun(watchedRun.timing ? watchedRun : null, watchedRun === diskAttempt ? { ...status, outside: true } : status, at);
        setProgress(latest => latest === latestProgress ? { ...observed, file: watchedFile, at, polled: true } : latest);
        if (status.state === "completed") {
          receiveResult.current?.({ type: "result", file: watchedFile, runId: watchedRun.runId, at, timing: observed.timing, outside: observed.outside });
        }
      } catch (error) {
        if (!current) return;
        if (selected?.runId === watchedRun.runId) setUnreachable(selected);
        setProgress(latest => latest === watchedRun ? null : latest);
        fail(error);
      }
    }, watchedRun === diskAttempt || watchedRun.polled ? RUN_POLL_MS : PROGRESS_EXPIRES_MS);
    return () => { current = false; clearTimeout(timer); };
  }, [watchedRun, watchedFile, diskAttempt, latestProgress, adapter]);

  /** The last run of the circuit, over and over. One the list does not show in this state was started elsewhere, or ended there. */
  function noticeRun(run) {
    if (!live.runs || !sameFile(live.source?.file, circuitFile)) return;
    const outdated = outdatedList(live.runs, run);
    const answer = `${live.runs[0]?.runId} ${run?.runId}`;
    // Once for each answer, and again after a reading that failed.
    if (live.asked === null || (outdated && live.asked !== answer)) {
      live.asked = answer;
      void showRemaining(live.source, []);
      return;
    }
    if (outdated) return;
    if (!run || run.own) return;
    const listed = live.runs.find(item => item.runId === run.runId);
    if (listed && (listed.state === run.state || !activeRun(listed))) return;
    const at = Date.now();
    const signal = { ...runSignal(circuitFile, outsideRun(run, at)), type: "progress", state: run.state };
    setProgress(current => {
      const next = current?.runId === run.runId && !current.outside ? current : receiveRunProgress(current, signal, at);
      return next === current ? current : { ...next, polled: true };
    });
  }

  // A closed or unreachable editor cannot keep a working revision alive.
  useEffect(() => {
    if (!revisionFile) return undefined;
    const stopWatching = circuitFile && watchLatestRun(rootRef.current, adapter, circuitFile, noticeRun);
    const stopRevision = watchCircuitRevision(adapter, revisionFile, (value, simulationRevision, editor = false) => {
      setRevision(known => known?.file === revisionFile && known.value === value && known.simulationRevision === simulationRevision
        && known.editor === editor ? known : { file: revisionFile, value, simulationRevision, editor });
    });
    return () => {
      stopRevision();
      stopWatching?.();
    };
  }, [adapter, revisionFile]);

  useEffect(() => {
    if (!waveFile) return undefined;
    let closed = false;
    let unwatch;
    recordedCircuit(adapter.call, waveFile).then(path => {
      if (closed) return;
      if (!path) {
        setWaveCircuit({ waveFile, opens, reason: "이 파형 파일에서 원래 회로를 확인할 수 없습니다." });
        return;
      }
      // Check the saved file even if an editor still has a working copy open.
      const disk = { call: (op, input) => adapter.call(op, { ...input, only: "revision" }) };
      unwatch = watchCircuitRevision(disk, path, revision => {
        const file = revision ? path : null;
        setWaveCircuit(previous => previous?.waveFile === waveFile && previous.opens === opens && previous.file === file
          ? previous : { waveFile, opens, file, reason: file ? undefined : missingCircuit });
      });
    });
    return () => { closed = true; unwatch?.(); };
  }, [adapter, waveFile, opens]);

  // Load the circuit's runs and show the signalled run, or read the header
  // of a waveform file. Graphs keep their signals (see `runKey`).
  const resultKey = result ? JSON.stringify(result) : null;
  const publication = JSON.stringify([resultKey, opens, reload]);
  const attemptId = circuitFile ? screenRunId(attempt, result) : null;
  Object.assign(live, { attemptId, preferredRun: result?.runId ?? FILE_RUN });
  // Refresh on admission, state changes and the first record (to obtain channels).
  const attemptKey = circuitFile && attempt?.runId
    ? JSON.stringify([attempt.runId, attempt.state, recordedTime(attempt) !== null]) : null;
  /**
   * Every reading of the list. An answer is dropped once a later reading began, which takes over
   * what this one was for (see `showNewResult`). Rejects only if the last reading failed;
   * `noticeRun` then asks again.
   */
  async function readRuns() {
    const request = ++live.request;
    const superseded = () => live.closed || request !== live.request;
    try {
      const list = result.waveFile
        ? await adapter.call("waveInfo", { waveFile: result.waveFile }).then(info => [{
          runId: FILE_RUN, state: "completed", waveFile: result.waveFile, rows: info.rows, timeRange: info.timeRange, channels: info.channels,
        }])
        : (await adapter.call("runs", { file: result.file })).runs;
      if (superseded()) return;
      setError("");
      const samePublication = publication === loadedPublication.current;
      loadedPublication.current = publication;
      setLoaded(previous => samePublication ? { ...previous, runs: list } : { source: result, runs: list, load: request });
      const selection = requestedRun.current;
      const requested = sameFile(selection?.file, circuitFile) ? selection : null;
      const started = attempt?.attempt?.at ?? attempt?.timing?.startedAt ?? result.at ?? 0;
      const restoredRun = live.restoredRun;
      live.restoredRun = null;
      const { leaving, choice: shown } = live;
      live.leaving = null;
      const leaves = leaving && leaving.runId === shown.runId && sameFile(leaving.file, shown.file);
      // The button leaves now. Keep the keyboard in the header.
      if (leaves && document.activeElement?.matches("[data-new-result]")) {
        toolbarRef.current?.querySelector('[aria-haspopup="dialog"]')?.focus();
      }
      const picked = (leaves && unseenResult(list, shown)?.runId) || (requested?.at >= started ? requested.runId : null);
      setChoice(previous => {
        const current = circuitFile && sameFile(previous?.file, circuitFile) ? previous
          : circuitFile && restoredRun ? { file: circuitFile, ...restoredRun } : null;
        return chooseWaveformRun(list, {
          // If the shown run is gone, the newest one takes its place.
          current: !current || list.some(item => item.runId === current.runId) ? current : { ...current, previousId: null },
          requested: picked, preferred: result.runId ?? FILE_RUN, circuitFile, attemptId,
        });
      });
      if (requested) {
        requestedRun.current = null;
        void adapter.call("clearWaveformOpen", { file: circuitFile, token: requested.token }).catch(() => {});
        if (!list.some(run => run.runId === requested.runId)) setError("선택한 실행 기록을 찾을 수 없습니다.");
      }
    } catch (failure) {
      if (superseded()) return;
      live.asked = null;
      live.leaving = null;
      throw failure;
    }
  }
  live.readRuns = readRuns;
  useEffect(() => {
    if ((!waveOpen && !restored) || !viewSettled || !result) return;
    readRuns().catch(fail);
    return () => { live.request += 1; };
  }, [restored, viewSettled, publication, attemptKey, adapter]);

  /** Resolves to whether the name was saved. */
  async function nameRun({ runId }, name) {
    const shown = live.source;
    try {
      const response = await adapter.call("nameRun", { file: shown.file, runId, name });
      if (live.closed) return true;
      setError("");
      setLoaded(state => (state?.source !== shown ? state : {
        ...state, runs: state.runs.map(item => (item.runId === runId ? { ...item, name: response.name } : item)),
      }));
      return true;
    } catch (failure) {
      if (!live.closed) fail(failure);
      return false;
    }
  }

  /** Pinning and deleting are core operations; the window only shows their result. */
  function togglePin() {
    const current = live.selected;
    const shown = live.source;
    adapter.call(current.pinned ? "unpin" : "pin", live.target).then(response => {
      if (live.closed) return;
      setError("");
      setLoaded(state => (state?.source !== shown ? state : {
        ...state, runs: state.runs.map(item => (item.runId === response.runId ? { ...item, pinned: response.pinned } : item)),
      }));
    }).catch(failure => {
      if (!live.closed) fail(failure);
    });
  }

  async function deleteRun() {
    const [current, shown, request] = [live.selected, live.source, live.target];
    try {
      const confirmed = await adapter.confirm({
        title: "실행 삭제",
        message: `${runTime(current)} 실행의 회로 스냅샷과 파형을 지웁니다. 되돌릴 수 없습니다.`,
        confirmLabel: "삭제",
      });
      if (!confirmed || live.closed) return;
      await adapter.call("delete", request);
      await showRemaining(shown, [current.runId]);
    } catch (failure) {
      if (!live.closed) fail(failure);
    }
  }

  /** Lists the runs again after some were removed. */
  async function showRemaining(shown, removed) {
    // The run after a deleted one no longer has a run to compare with.
    try {
      await live.readRuns();
    } catch {
      if (live.source !== shown || !removed.length) return;
      const remaining = live.runs.filter(item => !removed.includes(item.runId));
      setLoaded(state => ({ ...state, runs: remaining }));
      setChoice(previous => chooseWaveformRun(remaining, {
        current: remaining.some(item => item.runId === previous?.runId) ? previous : { ...previous, previousId: null },
        preferred: shown.runId, circuitFile, attemptId: live.attemptId,
      }));
      setError("");
    }
  }
  live.runsRemoved = () => { if (live.source?.file) void showRemaining(live.source, []); };

  /** Read what can go now, so the dialog shows runs that ended since the list was read. */
  async function askClear() {
    const shown = live.source;
    try {
      const { circuits } = await adapter.call("runStorage", { file: shown.file });
      if (live.closed || live.source !== shown) return;
      setError("");
      if (circuits.length) setClearing({ shown, circuits, keepLast: true });
      else await showRemaining(shown, []);
    } catch (failure) {
      if (!live.closed) fail(failure);
    }
  }

  async function clearCircuit(plans) {
    const { shown, keepLast } = clearing;
    setClearing(null);
    try {
      const results = await clearRuns(adapter, plans, keepLast);
      if (live.closed) return;
      const { text, failed } = clearedText(results);
      setClearNotice({ id: `clear:${Date.now()}`, message: text, severity: failed ? "warning" : "info" });
      for (const { file, removed } of results) if (removed.length) postSignal(adapter.channel, { type: "runsRemoved", file });
      await showRemaining(shown, results.flatMap(item => item.removed));
    } catch (failure) {
      if (!live.closed) fail(failure);
    }
  }

  function drawAll() {
    if (live.drawFrame !== null) return;
    live.drawFrame = requestAnimationFrame(paintAll);
  }

  function paintAll() {
    live.drawFrame = null;
    if (live.closed) return;
    for (const graph of live.graphs) {
      const canvas = canvases.current.get(graph.id);
      if (canvas?.clientWidth) drawGraph(canvas, graph, live);
    }
    live.onPlotFrame?.();
  }

  function plotWidth() {
    if (document.hidden) return 0;
    let width = 0;
    for (const canvas of canvases.current.values()) {
      if (!canvas.clientWidth) continue;
      const { x0, x1 } = plotBox(canvas);
      width = Math.max(width, x1 - x0);
    }
    return width;
  }

  // While zoomed, a single bucket covers the rows outside the visible range.
  // During a run, only its suffix since the last extrema query is needed.
  function extremaQuery(params, range, streaming, writtenTime) {
    const through = live.extremesThrough;
    const channels = params.channels.filter(name => streaming
      ? (through.get(name) ?? -1) < writtenTime : !live.extremes.has(name) || through.has(name));
    if (!channels.length) return null;
    const from_s = streaming ? Math.min(...channels.map(name => through.get(name) ?? range[0])) : range[0];
    return { channels, from_s, to_s: range[1], pixels: 1 };
  }

  function applyExtrema(extrema, streaming) {
    let changed = false;
    for (const { name, minimum, maximum } of extrema.channels) {
      if (minimum === null || maximum === null) continue;
      const previous = live.extremes.get(name);
      const low = streaming ? Math.min(previous?.[0] ?? Infinity, minimum) : minimum;
      const high = streaming ? Math.max(previous?.[1] ?? -Infinity, maximum) : maximum;
      if (low !== previous?.[0] || high !== previous?.[1]) {
        live.extremes.set(name, [low, high]);
        changed = true;
      }
      if (streaming) live.extremesThrough.set(name, extrema.writtenTime);
      else live.extremesThrough.delete(name);
    }
    if (changed) live.autoRanges = new WeakMap();
    return changed;
  }

  /** Ask the core for the newest view; one request at a time, older replies are dropped. */
  function fetchExact() {
    const current = live.run;
    const channels = shownChannels(live.graphs, current?.channels);
    if (!current || !channels.length || !canRefreshWave(live)) return;
    // A hidden tab has no width to draw for: ask when it is shown (see the resize observer).
    const pixels = plotWidth();
    if (!pixels) {
      live.stale = true;
      return;
    }
    if (live.waiting) return;
    live.width = pixels;
    const [seq, key] = [live.seq, live.runKey];
    const { streaming, writtenTime } = live;
    const view = [...live.view];
    live.waiting = true;
    setFramePending(true);
    const params = {
      ...live.target, channels, from_s: view[0], to_s: view[1], pixels,
    };
    const request = { seq, runKey: key };
    const range = streaming ? live.full : current.timeRange;
    const coversRange = view[0] <= range[0] && view[1] >= range[1];
    const canApply = () => canRefreshWave(live, request) && plotWidth() > 0;
    readWaveFrame(adapter.call, params, canApply, trace => (
      coversRange ? null : extremaQuery(params, range, streaming, trace.writtenTime)
    )).then(frame => {
      if (!frame || !canApply()) return;
      const { trace } = frame;
      const extrema = coversRange ? trace : frame.extrema;
      const resized = extrema && applyExtrema(extrema, streaming);
      const changedState = live.exact?.streaming !== streaming;
      live.exact = { ...request, view, pixels, streaming, writtenTime: trace.writtenTime, complete: trace.complete,
        series: new Map(trace.channels.map(series => [series.name, series])) };
      if (streaming || current.state === "canceled") setDrawn({ key, time: trace.writtenTime });
      if (resized || changedState) {
        measurePlotAxes();
        live.width = plotWidth();
      }
      // The exact reply supersedes any queued preview. Paint before the next frame.
      if (live.drawFrame !== null) cancelAnimationFrame(live.drawFrame);
      paintAll();
    }).catch(failure => {
      if (canApply() && !(streaming && ["waveformNotReady", "runNotCompleted"].includes(failure?.code))) fail(failure);
    })
      .finally(() => {
        live.waiting = false;
        if (seq !== live.seq || (live.streaming && live.writtenTime > Math.max(writtenTime, live.exact?.writtenTime ?? -1))) fetchExact();
        if (!live.closed && !live.waiting) setFramePending(false);
      });
  }

  /** Cursor values and statistics from the core for A (from) and B (to); a reply for older cursors is dropped. */
  function fetchMeasure() {
    const current = live.run;
    if (!current || !live.cursorsOn || !canRefreshWave(live) || !plotWidth()) return;
    // measure requires at least one channel, even for just the time summary.
    const shown = shownChannels(live.graphs, current.channels);
    const summaryOnly = !shown.length || (live.tableCollapsed && !live.showCursorValues);
    const channels = summaryOnly ? current.channels.slice(0, 1).map(channel => channel.name) : shown;
    live.measureSeq += 1;
    if (!channels.length) {
      setReadout(null);
      return;
    }
    if (live.measuring) {
      live.measureAgain = true;
      return;
    }
    live.measuring = true;
    live.measureAgain = false;
    const [seq, key] = [live.measureSeq, live.runKey];
    const cursor = [...live.cursor];
    const canApply = () => canRefreshWave(live) && seq === live.measureSeq && live.runKey === key;
    measureWave(adapter.call, live.target, channels, ...cursor).then(response => {
      if (canApply()) setReadout({ cursor, ...response, summaryOnly });
    }).catch(failure => {
      if (canApply() && !(activeRun(current) && ["waveformNotReady", "runNotCompleted"].includes(failure?.code))) fail(failure);
    })
      .finally(() => {
        live.measuring = false;
        if (live.measureAgain) fetchMeasure();
      });
  }

  function setView(view) {
    live.view = view;
    live.onView?.(view);
    live.seq += 1;
    drawAll();
    fetchExact();
    saveView();
  }

  function fullView() {
    resetPlotRanges(live.autoRanges, live.graphs);
    setGraphs(list => list.map(graph => ({
      ...graph, settings: { ...graph.settings, left: { ...graph.settings.left, auto: true }, right: { ...graph.settings.right, auto: true } },
    })));
    setView([...live.full]);
  }

  const minimumSpan = () => (live.run ? ((live.run.timeRange[1] - live.run.timeRange[0]) / Math.max(1, live.run.rows - 1)) * 4 : 0);

  function zoomTime(factor, at) {
    setView(zoomRange(live.view, factor, at, live.full, minimumSpan()));
  }

  /** Shift+wheel: zoom the graph's vertical axes about the pointer, which makes them manual. */
  function zoomValues(graphId, factor, fraction) {
    const ranges = live.ranges.get(graphId) ?? {};
    setGraphs(list => list.map(graph => {
      if (graph.id !== graphId) return graph;
      const settings = { ...graph.settings };
      for (const axis of AXES) {
        if (!ranges[axis]) continue;
        const [min, max] = zoomAxis(ranges[axis], factor, fraction);
        settings[axis] = { ...settings[axis], auto: false, min, max };
      }
      return { ...graph, settings };
    }));
  }

  // Native listeners: the wheel must cancel page scrolling, and drags update the canvas without React.
  const handlers = {
    wheel(graphId, canvas, event) {
      event.preventDefault();
      if (!live.run) return;
      const box = plotBox(canvas);
      const rect = canvas.getBoundingClientRect();
      // Windows delivers Shift+wheel as horizontal scrolling.
      const delta = event.deltaY || event.deltaX;
      if (!delta) return;
      const factor = Math.exp(delta * WHEEL);
      if (event.shiftKey) {
        zoomValues(graphId, factor, (box.y1 - (event.clientY - rect.top)) / (box.y1 - box.y0));
        return;
      }
      zoomTime(factor, timeAt(box, live.view, event.clientX - rect.left));
    },
    pointerdown(graphId, canvas, event) {
      if (event.button !== 0 || !live.run) return;
      canvas.focus({ preventScroll: true });
      const box = plotBox(canvas);
      const x = event.clientX - canvas.getBoundingClientRect().left;
      const near = live.cursorsOn ? live.cursor.map((t, index) => [Math.abs(xOf(box, live.view, t) - x), index])
        .filter(([distance]) => distance <= 6).sort((a, b) => a[0] - b[0])[0] : null;
      live.drag = { x: event.clientX, cursor: near?.[1], view: [...live.view], width: box.x1 - box.x0 };
      canvas.setPointerCapture(event.pointerId);
      event.preventDefault();
    },
    pointermove(graphId, canvas, event) {
      const drag = live.drag;
      const box = plotBox(canvas);
      const x = event.clientX - canvas.getBoundingClientRect().left;
      if (!drag) {
        const onCursor = live.cursorsOn && live.cursor.some(t => Math.abs(xOf(box, live.view, t) - x) <= 6);
        canvas.style.cursor = onCursor ? "ew-resize" : "crosshair";
        return;
      }
      const delta = plotDragDelta(drag, event.clientX);
      if (delta === null) return;
      if (drag.cursor !== undefined) {
        live.cursor[drag.cursor] = timeAt(box, live.view, x);
        drawAll();
        fetchMeasure();
        return;
      }
      const shift = (-delta / drag.width) * (drag.view[1] - drag.view[0]);
      const next = panRange(drag.view, shift, live.full);
      if (next[0] !== live.view[0]) setView(next);
    },
    pointerup(graphId, canvas, event) {
      if (live.drag?.moved && live.drag.cursor !== undefined) saveView();
      releaseDrag();
      if (canvas.hasPointerCapture(event.pointerId)) canvas.releasePointerCapture(event.pointerId);
    },
    pointercancel(graphId, canvas) {
      releaseDrag();
    },
    lostpointercapture() {
      releaseDrag();
    },
    dblclick(graphId, canvas, event) {
      event.preventDefault();
      if (!live.run) return;
      canvas.closest("[data-graph]")?.querySelector("[data-add-signal]")?.click();
    },
    keydown(graphId, canvas, event) {
      if (!live.run) return;
      const middle = (live.view[0] + live.view[1]) / 2;
      if (event.key === "Home") fullView();
      else if (event.key === "+" || event.key === "=") zoomTime(1 / 1.25, middle);
      else if (event.key === "-") zoomTime(1.25, middle);
      else return;
      event.preventDefault();
    },
  };
  function releaseDrag() {
    if (!live.drag) return;
    live.drag = null;
    live.seq += 1;
    fetchExact();
    fetchMeasure();
  }
  const handlerRef = useRef(handlers);
  handlerRef.current = handlers;

  function canvasRef(graphId) {
    if (!canvasRefs.current.has(graphId)) {
      canvasRefs.current.set(graphId, canvas => {
        detach.current.get(graphId)?.();
        detach.current.delete(graphId);
        if (!canvas) {
          canvases.current.delete(graphId);
          return;
        }
        canvases.current.set(graphId, canvas);
        const off = ["wheel", "pointerdown", "pointermove", "pointerup", "pointercancel", "lostpointercapture", "dblclick", "keydown"].map(type => {
          const listener = event => handlerRef.current[type](graphId, canvas, event);
          const options = type === "wheel" ? { passive: false } : undefined;
          canvas.addEventListener(type, listener, options);
          return () => canvas.removeEventListener(type, listener, options);
        });
        detach.current.set(graphId, () => off.forEach(remove => remove()));
      });
    }
    return canvasRefs.current.get(graphId);
  }

  function fitTimeView(previous, full, sourceKey) {
    Object.assign(live, waveTimeView(previous, full, sourceKey), { full: [...full], sourceKey });
    live.onView?.(live.view);
    live.seq += 1;
  }

  // The range and cursor positions follow runs of the same circuit.
  useLayoutEffect(() => {
    const sourceKey = waveViewSourceKey(source);
    const changedSource = live.sourceKey !== sourceKey;
    const sameRun = !changedSource && run && run.runId === live.plottedRun && !run.waveFile;
    live.plottedRun = run?.runId;
    if (!sameRun) {
      live.extremes.clear();
      live.extremesThrough.clear();
      live.growingRanges.clear();
      live.autoRanges = new WeakMap();
      live.exact = null;
      live.drag = null;
      setReadout(null);
    }
    if (!run) return;
    fitTimeView(live, full, sourceKey);
    if (changedSource) saveView();
  }, [runKey, streaming]);

  useLayoutEffect(() => {
    live.seq += 1;
    fetchExact();
  }, [runKey, channelKey, streaming]);

  useEffect(() => {
    if (!streaming || writtenTime <= (live.exact?.writtenTime ?? -1)) return;
    fetchExact();
    fetchMeasure();
  }, [streaming, writtenTime]);

  // All plots share the widest left scale. The right scale is specific to each graph.
  function measurePlotAxes() {
    let left = MARGIN.edge;
    for (const graph of live.graphs) {
      const canvas = canvases.current.get(graph.id);
      if (!canvas?.clientWidth) continue;
      const box = plotBox(canvas);
      const ctx = canvas.getContext("2d");
      ctx.font = palette(canvas).font;
      const ranges = plotRanges(live.autoRanges, graph, live.extremes);
      if (live.streaming) {
        const previous = live.growingRanges.get(graph.id) ?? {};
        for (const axis of AXES) {
          if (!graph.settings[axis].auto || !graph.signals.some(signal => signal.axis === axis)) continue;
          if (ranges[axis] && previous[axis]) {
            ranges[axis] = [Math.min(ranges[axis][0], previous[axis][0]), Math.max(ranges[axis][1], previous[axis][1])];
          }
          ranges[axis] ??= previous[axis];
          previous[axis] = ranges[axis];
        }
        live.growingRanges.set(graph.id, previous);
      }
      const axes = {
        left: measureAxis(ctx, ranges.left, graph.settings.left.step, box.y1 - box.y0),
        right: measureAxis(ctx, ranges.right, graph.settings.right.step, box.y1 - box.y0),
      };
      live.ranges.set(graph.id, ranges);
      live.axisLayout.set(graph.id, axes);
      left = Math.max(left, axes.left.margin);
    }
    for (const [id, canvas] of canvases.current) {
      if (!canvas.clientWidth) continue;
      const right = live.axisLayout.get(id).right.margin;
      if (Number(canvas.dataset.plotLeft) !== left) canvas.dataset.plotLeft = left;
      if (Number(canvas.dataset.plotRight) !== right) canvas.dataset.plotRight = right;
      const style = canvas.parentElement.style;
      style.setProperty("--plot-left", `${left}px`);
      style.setProperty("--plot-right", `${right}px`);
    }
  }

  // Settings, cursors and graph changes redraw from the live state after each render.
  function redrawForSize() {
    if (live.drag) return;
    measurePlotAxes();
    const width = plotWidth();
    drawAll();
    if (width && (width !== live.width || live.stale)) {
      live.width = width;
      live.stale = false;
      live.seq += 1;
      fetchExact();
    }
  }

  useLayoutEffect(redrawForSize, [graphs, runKey, streaming, cursorsOn, showEachTimeAxis, timeStep]);

  useEffect(() => {
    if (cursorsOn) fetchMeasure();
    else setReadout(null);
  }, [runKey, channelKey, streaming, cursorsOn, tableCollapsed, showCursorValues]);

  useEffect(() => {
    const area = areaRef.current;
    if (!area) return undefined;
    const observer = new ResizeObserver(() => {
      redrawForSize();
    });
    observer.observe(area);
    const stopWatchingTheme = watchPlotTheme(window, drawAll);
    document.fonts?.addEventListener("loadingdone", redrawForSize);
    const onVisibility = () => {
      if (document.hidden) live.stale = true;
      else redrawForSize();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      observer.disconnect();
      stopWatchingTheme();
      document.fonts?.removeEventListener("loadingdone", redrawForSize);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [Boolean(run)]);

  useEffect(() => {
    const root = rootRef.current;
    if (!root) return undefined;
    const bar = toolbarRef.current;
    const more = bar?.querySelector("[data-wave-more]");
    const status = bar?.querySelector("[data-result-status]");
    const picker = status?.previousElementSibling;
    const unseenButton = bar?.querySelector("[data-new-slot]");
    const circuit = status?.nextElementSibling;
    const resizeHeader = () => {
      if (root.clientWidth) setHeaderWidth(root.clientWidth);
      if (!more || !root.clientWidth || root.clientWidth >= WIDE_HEADER) return;
      // Optional icons have the same width as ⋯. Count slots without measuring
      // the currently folded set, so a resize cannot alternate between layouts.
      const gap = parseFloat(getComputedStyle(bar).columnGap);
      const minimum = parseFloat(getComputedStyle(picker).minWidth) || picker.offsetWidth;
      const available = root.clientWidth - HEADER_TITLE_ROOM - minimum - status.offsetWidth - circuit.offsetWidth - 3 * gap - more.offsetWidth
        - (unseenButton?.offsetWidth ? unseenButton.offsetWidth + gap : 0);
      setCapacity(Math.max(0, Math.min(3, Math.floor(available / (more.offsetWidth + gap)))));
    };
    const observer = new ResizeObserver(resizeHeader);
    observer.observe(root);
    if (more) for (const item of [bar, picker, status, circuit, more]) observer.observe(item);
    resizeHeader();
    return () => observer.disconnect();
  }, [runKey, Boolean(selected)]);

  function addGraph(signals = []) {
    const id = nextId.current++;
    setGraphs(list => list.length >= MAX_GRAPHS ? list : [...list, { id, ...newWaveGraph(signals) }]);
  }

  function removeGraph(graphId) {
    setGraphs(list => removeWaveGraph(list, graphId));
    if (selectedGraphs.length > 1) canvasRefs.current.delete(graphId);
    live.ranges.delete(graphId);
    live.growingRanges.delete(graphId);
    live.axisLayout.delete(graphId);
    if (editing === graphId) setEditing(null);
  }

  function addSignal(graphId, name) {
    const channel = live.run?.channels.find(channel => channel.name === name);
    if (!channel) return;
    const unit = channel.unit ?? "";
    if (graphId === null) return addGraph(addPlotSignal([], name, unit));
    changeSignals(graphId, signals => addPlotSignal(signals, name, unit));
  }

  function changeSignals(graphId, change) {
    setGraphs(list => list.map(graph => {
      if (graph.id !== graphId) return graph;
      const signals = change(graph.signals);
      return signals === graph.signals ? graph : { ...graph, signals };
    }));
  }

  function changeSignal(graphId, name, change) {
    changeSignals(graphId, signals => changePlotSignals(signals, new Set([name]), change));
  }

  function toggleCursors() {
    if (!cursorsOn) live.cursor = defaultWaveCursors(live.view);
    setCursorsOn(on => !on);
  }

  function applyTimeAxis(range, step) {
    setTimeStep(step);
    setView(range);
  }

  function autoTimeAxis() {
    setTimeStep(null);
    setView([...live.full]);
  }

  function applySettings(graphId, settings, moved, all) {
    setGraphs(list => {
      const updated = list.map(graph => graph.id !== graphId ? graph : {
        ...graph, settings,
        signals: graph.signals.map(signal => !signal.runRef && moved.has(signal.name) ? toggleSignalAxis(signal) : signal),
      });
      return all ? applyToAll(updated, graphId, settings) : updated;
    });
    setEditing(null);
  }

  const choices = waveformChoices(runs, circuitFile);
  function chooseRun(value) {
    requestedRun.current = null;
    live.leaving = null;
    setChoice(previous => chooseWaveformRun(runs, { current: previous, requested: value, circuitFile, attemptId }));
  }
  /**
   * Shows the result the header tells of, as the list is now: it can have been removed since the list was read.
   * `live.leaving` is the run to leave for it. The next list shown does so if that run is still the one in view.
   */
  function showNewResult() {
    live.leaving = { file: live.choice.file, runId: live.choice.runId };
    live.readRuns().catch(fail);
  }
  function describeRun(item) {
    const date = new Date(item.startedAt);
    const status = waveformRunSelection(item, file, attempt).status;
    const state = status?.state ?? item.state;
    const size = status?.sizeBytes ?? item.sizeBytes;
    return {
      time: date.toLocaleTimeString("ko-KR", runClock),
      day: date.toLocaleDateString("ko-KR", { month: "2-digit", day: "2-digit" }),
      length: item.state === "completed" && item.timeRange
        ? formatValue(item.timeRange[1] - item.timeRange[0], "s", 4)
        : { running: "실행 중", stopping: "중지하는 중", canceled: "중지됨", failed: "실행 실패", completed: "완료" }[state],
      size: Number.isFinite(size) ? formatValue(size, "B", 3) : undefined,
      marks: [resultIssue(item), matchesCircuit(item, circuitRevision, simulationRevision) && "현재 회로",
        item.pinned && "고정"].filter(Boolean),
    };
  }
  const editingIndex = graphs.findIndex(graph => graph.id === editing);
  // The core sends A as `from`, B as `to` and their differences; the screen only formats them.
  const readoutRows = tableCollapsed || readout?.summaryOnly ? [] : readout?.channels.map(series => {
    const value = number => formatValue(number, series.unit);
    const traces = graphs.flatMap(graph => graph.signals.filter(signal => signal.name === series.name));
    return {
      signal: series.name,
      label: [...new Set(traces.map(plotSignalLabel))].join(" / ") || series.name,
      colors: new Set(traces.map(signal => signal.color)),
      a: value(series.from.value), b: value(series.to.value), delta: value(series.delta),
      average: value(series.average), rms: value(series.rms), minimum: value(series.minimum), maximum: value(series.maximum),
    };
  }) ?? [];

  async function openCircuit() {
    if (waveFile && !circuitTarget) return;
    if (waveFile) {
      try {
        await adapter.call("inspect", { file: circuitTarget, only: "revision" });
      } catch {
        setWaveCircuit(current => current === waveLink
          ? { waveFile, opens, file: null, reason: missingCircuit } : current);
        return;
      }
      if (live.closed || live.source?.waveFile !== waveFile) return;
    }
    Promise.resolve().then(() => adapter.openCircuit(circuitTarget)).then(opened => {
      if (opened === false) setError("회로 화면을 열 수 없습니다.");
    }, fail);
  }

  async function revealSignal(partPath) {
    const target = circuitFile ?? file;
    try {
      pendingReveal.current = { file: target, partPath, expires: Date.now() + 5000 };
      if (!(await adapter.openCircuit(target))) {
        pendingReveal.current = null;
        setError("회로 화면을 열 수 없습니다.");
        return;
      }
      postSignal(adapter.channel, { type: "circuitQuery", file: target });
    } catch (failure) {
      pendingReveal.current = null;
      fail(failure);
    }
  }


  const shownFile = source ?? result;
  const shownName = !circuitFile && shownFile ? fileName(shownFile.waveFile ?? shownFile.file) : undefined;
  const failure = circuitFile && selected && attempt?.state === "failed" && attempt.runId !== runId ? attempt : null;
  const status = resultStatus({ run, circuitRevision, simulationRevision, progress: failure, now: Date.now() });
  const pickerWidth = headerWidth < 700 ? 224 : 274;
  const wideHeader = headerWidth >= WIDE_HEADER;
  const compactHeader = !wideHeader && Boolean(selected);
  const slots = compactHeader ? capacity : 3;
  const shownRun = choices.find(item => item.runId === runId);
  const described = shownRun && !shownRun.waveFile ? describeRun(shownRun) : null;
  const runText = described ? `${described.time} · ${runSummary(shownRun)}` : "";
  const runDetail = [circuitFile ? fileName(circuitFile) : shownName, runText,
    ...(described ? [described.length, described.size, described.day, ...described.marks] : []), circuitFile && runId].filter(Boolean).join(" · ");
  const hasSelection = Boolean(selected);
  const completion = run?.state === "completed" && !run.waveFile && (circuitFile ? !display.visible
    : (!display.finish && !display.active
      || progress?.state === "completed" && !display.visible && sameResult(progress, { file, runId })));
  const storedDuration = runId === source?.runId ? source?.elapsedMs : undefined;
  const duration = sameResult(progress, { file, runId }) ? progress.timing?.elapsedMs ?? storedDuration : storedDuration;
  const completeLabel = Number.isFinite(duration) ? `완료 · ${elapsedLabel(duration)}` : "완료";
  const compactCompletion = completeLabel !== "완료" && !wideHeader && status.length && headerWidth < 580;
  // Beside "새 결과" a narrow tab has no room for all of "회로와 다른 값". Its hint says the rest.
  const stateLabel = ({ label }) => wideHeader ? label
    : unseen && headerWidth < 580 ? label.split(" · ")[0].replace("회로와 ", "") : label.split(" · ")[0];
  const toggleTimeAxes = () => setShowEachTimeAxis(shown => !shown);
  const timeAxisIcon = showEachTimeAxis ? WAVE_ICONS.Check : WAVE_ICONS.Square;
  const timeAxisToggle = { "aria-pressed": showEachTimeAxis, onClick: toggleTimeAxes };
  function copyAction(graph) {
    const id = graph?.id ?? "all";
    const hasSignals = graph ? graph.signals.length : graphs.some(item => item.signals.length);
    const reason = copyBlockReason(live, hasSignals, framePending);
    return {
      reason, done: copied?.runKey === runKey && copied?.id === id,
      onClick: async () => {
        // Native pan/zoom handlers can invalidate the frame before React repaints the buttons.
        if (copying.current || reason || copyBlockReason(live, hasSignals)) return;
        copying.current = true;
        setCopied(null);
        try {
          if (!navigator.clipboard?.write || typeof ClipboardItem === "undefined") {
            throw new Error("이 창에서는 클립보드에 그림을 쓸 수 없습니다.");
          }
          const selected = graph ? [graph] : graphs;
          const canvas = canvases.current.get(selected.find(item => item.signals.length).id);
          const title = fileName(waveFile ?? circuitFile ?? file);
          const png = wavePng(selected, live, canvas, title, palette(canvas).font, paintGraph);
          const write = navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
          await Promise.all([png, write]);
          if (!live.closed && runKey === live.runKey) setCopied({ runKey, id });
        } catch (error) {
          if (!live.closed && runKey === live.runKey) setError(`그림 복사 실패 · ${error.message}`);
        } finally {
          copying.current = false;
        }
      },
    };
  }
  const all = copyAction();
  const copyAllLabel = "전체 그래프 그림 복사";
  const copyAll = {
    icon: all.done ? WAVE_ICONS.Check : WAVE_ICONS.Copy, disabled: !!all.reason,
    title: all.reason || copyAllLabel, style: { pointerEvents: "auto" }, onClick: all.onClick,
  };
  // A focused action can leave either the header or the open popover.
  const followTool = React.useCallback(node => () => {
    if (node.contains(document.activeElement)) toolbarRef.current?.querySelector("[data-wave-more]")?.focus();
  }, []);
  const movingTool = { ref: followTool, style: { display: "contents" } };
  const tools = [
    { priority: 2, icon: WAVE_ICONS.Ruler, label: "커서", hint: cursorsOn ? "커서 끄기" : "커서 켜기",
      variant: cursorsOn ? "outline" : "ghost", "aria-pressed": cursorsOn, onClick: toggleCursors },
    { priority: 3, icon: WAVE_ICONS.Maximize, label: "전체 보기", hint: "전체 보기 (그래프에서 Home)", onClick: fullView },
    { priority: 1, icon: WAVE_ICONS.Plus, label: "그래프 추가", variant: "default",
      disabled: graphs.length >= MAX_GRAPHS, onClick: () => addGraph() },
  ];
  const headerTool = ({ priority, ...props }) => slots >= priority &&
    <span {...movingTool}><IconButton ui={ui} {...props} /></span>;
  // End-align the controls into the clear space after the title. The Host reserves
  // a tab's worth of space for the heading even when the actual title is shorter.
  const toolbar = <div style={compactHeader || (selected && !selected.waveFile) ? { width: 0, display: "flex", justifyContent: "flex-end" } : undefined}>
    <div ref={toolbarRef} style={{ ...styles.toolbar, flex: "none", width: compactHeader ? headerWidth - HEADER_TITLE_ROOM : undefined,
      gap: wideHeader ? "var(--space-2)" : "var(--space-1)" }} data-wave-toolbar="">
      <span role="status" data-new-slot="" style={selected && !selected.waveFile ? { flex: "0 0 58px" } : { display: "contents" }}>
        {unseen && <ui.Button size="sm" style={{ paddingInline: "var(--space-2)", color: "var(--id-color-text-selected)", backgroundColor: "var(--id-color-surface-selected)" }}
          title="방금 끝난 실행의 결과로 바꿉니다." data-new-result="" onClick={showNewResult}>새 결과</ui.Button>}
      </span>
      {hasSelection && (selected.waveFile
        ? <HeaderDetail text={shownName}>{hintId =>
          <span style={styles.formLabel} tabIndex={0} aria-describedby={hintId}>파형 파일</span>
        }</HeaderDetail>
        : <HeaderDetail text={runDetail} style={compactHeader ? { flex: "1 1 0", minWidth: "6.75rem" } : undefined}>{hintId =>
          <RunPicker ui={ui} adapter={adapter} text={runText} hintId={hintId} runs={choices} describe={describeRun} runId={runId}
            circuit={{ file: revisionFile, value: circuitRevision, editor: Boolean(revision?.editor) }}
            onName={nameRun} onClear={askClear} onChoose={chooseRun} style={{ width: wideHeader ? "15rem" : "100%" }} />
        }</HeaderDetail>)}
      <div style={{ ...styles.toolbar, flex: "none", height: "var(--size-control)",
        width: !selected || selected.waveFile ? undefined : wideHeader ? 190 : headerWidth < 580 ? 102 : 148,
        fontVariantNumeric: "tabular-nums" }} data-result-status="">
        <RunStatus ui={ui} run={progress} display={completion ? { ...display, finish: null } : display} waveform />
        {completion && <HeaderDetail text={completeLabel}>{hintId =>
          <span tabIndex={0} aria-describedby={hintId}><ui.Status tone="ok" variant="plain" label={<span style={ellipsis}>{compactCompletion ? "완료" : completeLabel}</span>} /></span>
        }</HeaderDetail>}
        {status.map(item => <HeaderDetail key={item.label} text={item.detail ?? item.label}>{hintId =>
          <span tabIndex={0} aria-describedby={hintId}><ui.Status tone={item.tone} variant="plain" label={<span style={ellipsis}>{stateLabel(item)}</span>} /></span>
        }</HeaderDetail>)}
      </div>
      {waveFile && !circuitTarget
        ? <HeaderDetail text={waveLink?.reason ?? "원래 회로 파일을 확인하는 중입니다."}>{hintId =>
          <span tabIndex={0} aria-describedby={hintId} aria-label="회로">
            <ui.Button size="sm" style={{ paddingInline: "var(--space-1)", pointerEvents: "none" }}
              disabled data-open-circuit="">회로</ui.Button>
          </span>}
        </HeaderDetail>
        : <ui.Button size="sm" style={{ paddingInline: "var(--space-1)" }}
          title={circuitTarget ? `‘${fileName(circuitTarget)}’ 회로를 엽니다.` : "LitzSim 회로 화면을 엽니다."} data-open-circuit="" onClick={openCircuit}>회로</ui.Button>}
      {hasSelection && <span style={{ display: "contents", visibility: run ? undefined : "hidden" }}>
        {wideHeader && <span {...movingTool}><IconButton ui={ui} icon={WAVE_ICONS.Rows3} label="각 그래프에 X축 표시"
          hint={showEachTimeAxis ? "각 그래프의 X축 숨기기" : "각 그래프에 X축 표시"}
          variant={showEachTimeAxis ? "outline" : "ghost"} {...timeAxisToggle} /></span>}
        {headerTool(tools[0])}
        {headerTool(tools[1])}
        {wideHeader && <span {...movingTool}><IconButton ui={ui} {...copyAll} label={copyAllLabel} /></span>}
        {headerTool(tools[2])}
      </span>}
      {hasSelection && <span style={{ display: "contents", visibility: run || selected.resultError ? undefined : "hidden" }}>
        <WavePopover key={runKey ?? runId} ui={ui} data-wave-more="" icon={WAVE_ICONS.Ellipsis} label="파형 도구">{close => <>
          {run && !wideHeader && <span {...movingTool}><MenuButton ui={ui} {...copyAll} aria-label={copyAllLabel}>{copyAllLabel}</MenuButton></span>}
          {run && tools.filter(tool => tool.priority > slots).map(({ label, icon, hint, disabled, onClick, "aria-pressed": pressed }) =>
            <span key={label} {...movingTool}>
              <MenuButton ui={ui} icon={icon} title={hint} disabled={disabled} aria-pressed={pressed}
                onClick={() => { close(); onClick(); }}>{label}</MenuButton>
            </span>)}
          {!selected.waveFile && !streaming && <>
            <MenuButton ui={ui} icon={selected.pinned ? WAVE_ICONS.PinOff : WAVE_ICONS.Pin} aria-pressed={selected.pinned}
              title="고정한 실행은 자동 정리에서 빠집니다. 고정하지도 이름을 붙이지도 않은 실행은 회로마다 최근 10개만 남습니다."
              onClick={togglePin}>{selected.pinned ? "고정 해제" : "고정"}</MenuButton>
            <MenuButton ui={ui} icon={WAVE_ICONS.Trash2} danger title="이 실행의 폴더를 지웁니다."
              onClick={() => { close(); deleteRun(); }}>실행 삭제</MenuButton>
          </>}
          {run && <>
            {!wideHeader && <span {...movingTool}><MenuButton ui={ui} icon={timeAxisIcon} {...timeAxisToggle}>각 그래프에 X축 표시</MenuButton></span>}
            <MenuButton ui={ui} icon={pointerOnAllGraphs ? WAVE_ICONS.Check : WAVE_ICONS.Square}
              aria-pressed={pointerOnAllGraphs} onClick={() => setPointerOnAllGraphs(on => !on)}>모든 그래프에 포인터 값 표시</MenuButton>
            <MenuButton ui={ui} icon={showCursorValues ? WAVE_ICONS.Check : WAVE_ICONS.Square}
              aria-pressed={showCursorValues} onClick={() => setShowCursorValues(on => !on)}>커서 선에 값 표시</MenuButton>
            <MenuButton ui={ui} icon={WAVE_ICONS.Sigma} disabled title="수식으로 새 신호를 만드는 기능은 후속 단계에서 제공합니다.">수식 신호</MenuButton>
            <TimeAxis ui={ui} live={live} full={full} step={timeStep} onApply={applyTimeAxis} onAuto={autoTimeAxis} />
          </>}
        </>}</WavePopover>
      </span>}
    </div>
  </div>;
  const frame = content => <ui.ScreenLayout fillHeight details={wideHeader || !run ? shownName : undefined} actions={toolbar}>
    <style>{`
      header:has([data-wave-toolbar]) { flex-wrap: nowrap; }
      .litzsim-values {
        position: absolute; box-sizing: border-box; width: 202px; overflow: hidden; white-space: nowrap;
        padding: var(--space-1) var(--space-2); color: var(--id-color-text); background: var(--id-color-surface);
        border: var(--border-width) solid var(--id-color-border); border-radius: var(--id-radius-sm);
        box-shadow: var(--shadow-overlay); font-size: var(--font-size-xs); line-height: 18px; font-variant-numeric: tabular-nums;
      }
      .litzsim-signal-group { display: flex; align-items: center; gap: var(--space-2); width: 100%; height: 32px;
        padding: 0 var(--space-1); border: 0; white-space: nowrap; color: var(--id-color-text);
        font-size: var(--font-size-sm); font-weight: var(--font-weight-semibold); background: var(--id-color-surface-subtle); }
      .litzsim-signal-group::after { content: ""; flex: 1; border-bottom: var(--border-width) solid var(--id-color-border); }
      .litzsim-signal-group:enabled:hover { background: var(--id-color-surface-hover); cursor: pointer; }
      .litzsim-signal-group:focus-visible { outline: 2px solid var(--id-color-border-focus); outline-offset: -2px; }
      /* Use the cell padding for the icon and anchor the hint outside the scrolling table. */
      .litzsim-recording { display: inline-flex; width: 0; height: 0; vertical-align: middle; align-items: center; }
      .litzsim-recording > [role="img"] { display: flex; flex: none; width: 14px; height: 14px;
        margin-inline-start: var(--space-1); color: var(--id-color-text-muted); cursor: help; }
      .litzsim-recording .litzsim-wave-hint { inset-block: auto 100%; font-weight: normal; }
      .litzsim-recording > :is(:hover, :focus) + .litzsim-wave-hint { visibility: visible; }
      [data-result-status] .litzsim-wave-detail > [tabindex], [data-result-status] > [aria-hidden=true] {
        min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      [data-result-status] .litzsim-wave-detail > [tabindex] > * { max-width: 100%; }
      [data-result-status] > [aria-hidden=true] > span { max-width: 100%; overflow: hidden; text-overflow: ellipsis; }
      .litzsim-wave-detail { position: relative; display: inline-flex; min-width: 0; }
      /* Keep a long run hint within the pane, including the space reserved for 새 결과. */
      [data-wave-toolbar] { position: relative; }
      [data-new-slot] + .litzsim-wave-detail { position: static; }
      [data-wave-toolbar] [data-result-status] .litzsim-wave-hint { inset-inline: auto 0; }
      .litzsim-wave-hint { visibility: hidden; position: absolute; z-index: 3; inset-block-start: 100%; inset-inline-start: 0;
        width: max-content; max-width: min(22rem, 55vw); white-space: normal; overflow-wrap: anywhere;
        padding: var(--space-2); color: var(--id-color-text); background: var(--id-color-surface);
        border: var(--border-width) solid var(--id-color-border); border-radius: var(--id-radius-sm); box-shadow: var(--shadow-overlay); }
      .litzsim-wave-detail:hover .litzsim-wave-hint, .litzsim-wave-detail:focus-within .litzsim-wave-hint { visibility: visible; }
      .litzsim-wave-detail:has(> [aria-expanded="true"]) .litzsim-wave-hint,
      .litzsim-wave-legend-label[aria-expanded="true"] .litzsim-wave-hint { visibility: hidden !important; }
      [data-graph] .litzsim-wave-danger { color: var(--id-color-text-muted); }
      [data-graph] .litzsim-wave-danger:hover, [data-graph] .litzsim-wave-danger:focus-visible { color: var(--id-color-danger); }
      .litzsim-wave-legend-label .litzsim-wave-hint {
        max-width: 100%; box-sizing: border-box; font-weight: normal; pointer-events: none;
      }
      .litzsim-wave-legend-label:hover .litzsim-wave-hint,
      .litzsim-wave-legend-label:focus .litzsim-wave-hint { visibility: visible; }
      .litzsim-wave-legend:has(.litzsim-wave-legend-label:focus-visible) .litzsim-wave-legend-label:not(:focus-visible) .litzsim-wave-hint {
        visibility: hidden;
      }
      .litzsim-run-row { cursor: pointer; }
      .litzsim-run-row:hover { background: var(--id-color-surface-hover); }
      .litzsim-run-row[aria-selected="true"] { background: var(--id-color-surface-selected); }
      .litzsim-run-row:focus-visible { outline: 2px solid var(--id-color-border-focus); outline-offset: -2px; }
      .litzsim-wave-legend-label:focus-visible { outline: 2px solid var(--id-color-border-focus); outline-offset: -2px; }
      [data-graph] canvas:focus-visible { outline: 2px solid var(--id-color-border-focus); outline-offset: -2px; }
    `}</style>
    <ui.Notifications items={[error, viewNotice, clearNotice].filter(Boolean)} />
    {clearing && <ClearDialog ui={ui} circuits={clearing.circuits} keepLast={clearing.keepLast}
      onKeepLast={clearing.circuits.some(row => row.lastRuns.length) ? keepLast => setClearing(state => ({ ...state, keepLast })) : undefined}
      onClose={() => setClearing(null)} onConfirm={clearCircuit} />}
    <section ref={rootRef} aria-label="LitzSim 파형 창" style={styles.body} data-result={resultKey ?? undefined}>
      {content}
      {(!runs || !run) && display.active && display.visible && <footer style={{ ...styles.status, marginTop: "auto" }}>
        <RunTime run={progress} display={display} />
      </footer>}
    </section>
  </ui.ScreenLayout>;

  if (!runs || !run) {
    return frame(!restored || !viewSettled ? <ui.Progress label="마지막 결과 읽기" />
      : !result ? <ui.EmptyState title="표시할 결과가 없습니다"
        description="회로 화면에서 [실행]을 누르면 완료된 결과가 이 화면에 나타나고, 다시 실행하면 새 결과로 바뀝니다. 탐색기에서 .litzwave 파일을 열어도 됩니다." />
        : !runs ? (error ? <ui.EmptyState title="결과를 읽을 수 없습니다" description={error.message}
          action={<ui.Button onClick={() => { setError(""); setReload(count => count + 1); }}>다시 읽기</ui.Button>} />
          : <ui.Progress label="실행 기록 읽기" />)
          : selected?.resultError ? <div style={{ marginBlock: "auto" }}>
            <ui.EmptyState title={resultIssue(selected)} description="실행 기록에서 다른 실행을 고르거나 회로 화면에서 다시 실행하세요." />
          </div>
          : selected ? <ui.EmptyState title={display.active ? (display.stopping ? "중지하는 중" : "첫 파형을 기다리는 중") : "표시할 파형이 없습니다"} />
          : <ui.EmptyState title="완료된 실행이 없습니다" description="회로 화면에서 [실행]을 누르고 완료되면 이 화면에서 파형을 볼 수 있습니다." />);
  }

  return frame(<>

    <PlotReadouts areaRef={areaRef} canvases={canvases} live={live} call={adapter.call}
      pointerOnAllGraphs={pointerOnAllGraphs} readout={cursorsOn && showCursorValues ? readout : null}>
      {graphs.map((graph, index) => (
        <div key={graph.id} style={styles.graph} data-graph={index + 1}>
          <canvas ref={canvasRef(graph.id)} style={styles.canvas} tabIndex={0}
            data-time-axis={showsTimeAxis(index, graphs.length, showEachTimeAxis) ? "" : undefined}
            data-right-axis={graph.signals.some(signal => signal.axis === "right") ? "" : undefined}
            data-cursors={cursorsOn ? "" : undefined}
            aria-label={`그래프 ${index + 1}: ${graph.signals.map(plotSignalLabel).join(", ") || "신호 없음"}`} />
          <div className="litzsim-wave-legend" style={styles.legend}>
            <div style={styles.legendEntries}>
              {graph.signals.map(signal => {
                const partPath = run.channels.find(channel => channel.name === signal.name)?.partPath;
                return <LegendLabel key={`${runKey}\n${signal.name}`} ui={ui} signal={signal}
                  onReveal={revisionFile && partPath ? () => revealSignal(partPath) : undefined}
                  onSignal={change => changeSignal(graph.id, signal.name, change)} />;
              })}
            </div>
            <GraphTools key={runKey} ui={ui} index={index} channels={run.channels} graph={graph}
              copy={copyAction(graph)}
              pickerWidth={pickerWidth}
              onSelect={(channels, checked) => changeSignals(graph.id, signals => setPlotChannels(signals, channels, checked))}
              onSignal={(name, change) => changeSignal(graph.id, name, change)}
              onSettings={() => setEditing(graph.id)} onRemove={() => removeGraph(graph.id)} />
          </div>
        </div>
      ))}
    </PlotReadouts>

    {cursorsOn && <div style={styles.readout} aria-live="polite">
      <div style={styles.facts}>
        <IconButton ui={ui} label={tableCollapsed ? "측정표 펼치기" : "측정표 접기"}
          icon={tableCollapsed ? WAVE_ICONS.ChevronRight : WAVE_ICONS.ChevronDown}
          aria-expanded={!tableCollapsed} style={styles.graphTool} onClick={() => setTableCollapsed(value => !value)} />
        {readout ? <>
          <span>{`A ${formatValue(readout.cursor[0], "s")}`}</span>
          <span>{`B ${formatValue(readout.cursor[1], "s")}`}</span>
          <span>{`Δt ${formatValue(readout.deltaTime_s, "s")}`}</span>
          <span>{`1/|Δt| ${readout.frequency_Hz === null ? "—" : formatValue(readout.frequency_Hz, "Hz")}`}</span>
        </> : <span>그래프에 신호를 추가하면 커서 값을 표시합니다.</span>}
      </div>
      {readoutRows.length > 0 && <div style={styles.tableWrap}>
        <table style={styles.table} aria-label="커서 값">
          <thead><tr>{READOUT.map(([key, label]) => <th key={key} scope="col" style={key === "signal" ? styles.th : styles.thNumber}>{label}</th>)}</tr></thead>
          <tbody>{readoutRows.map(row => <tr key={row.signal}>
            {READOUT.map(([key]) => (key === "signal"
              ? <th key={key} scope="row" style={styles.th} title={row.signal}><span style={styles.inline}>
                {[...row.colors].map(color => <span key={color} aria-hidden="true" style={{ ...styles.swatch, background: color }} />)}
                {row.label}</span>
                {run?.recording?.keptChannels.includes(row.signal) && <RecordingHint name={row.signal} />}
              </th>
              : <td key={key} style={styles.td}>{row[key]}</td>))}
          </tr>)}</tbody>
        </table>
      </div>}
    </div>}
    {editingIndex >= 0 && <AxisSettings key={editing} ui={ui} index={editingIndex} graph={graphs[editingIndex]}
      ranges={live.ranges.get(editing)} onClose={() => setEditing(null)}
      onApply={(settings, moved) => applySettings(editing, settings, moved)}
      onApplyAll={(settings, moved) => applySettings(editing, settings, moved, true)} />}
    <footer style={styles.status}>
      {appliedStep && <span style={{ flexBasis: "100%", overflowWrap: "anywhere" }}>{appliedStep}</span>}
      <span><WavePopover ui={ui} icon={WAVE_ICONS.CircleHelp} label="조작 안내" side="top">{() =>
        <ul style={{ margin: 0, paddingInlineStart: "var(--space-4)" }}>
          <li>휠로 모든 그래프의 시간축 확대·축소</li>
          <li>Shift+휠로 해당 그래프의 세로축 확대·축소</li>
          <li>그래프를 끌어서 시간축 이동</li>
          <li>그래프를 더블클릭해 신호 목록 열기</li>
          <li>커서 A·B는 선을 끌어서 이동</li>
          <li>그래프에 초점을 둔 뒤 Home으로 전체 보기, +·-로 시간축 확대·축소</li>
        </ul>
      }</WavePopover></span>
      <span>{`${run.channels.length}개 신호${streaming ? "" : ` · 원본 ${run.rows.toLocaleString("ko-KR")}행`}`}</span>
      {(streaming || run.state === "canceled") && <span>
        {`기록 ${formatValue(drawn?.key === runKey ? drawn.time : run.writtenTime, "s", 4)}까지`}
      </span>}
      {circuitFile && <LimitLine ui={ui} run={run} open={limitsOpen} setOpen={setLimitsOpen} reveal={revealSignal} />}
      {circuitFile && !streaming && !run.limits &&
        <span title="블록이 한계에 걸린 기록이 없는 실행입니다. 다시 실행하면 기록됩니다.">한계에 걸렸는지 알 수 없음</span>}
    </footer>
  </>);
}

export const Waveform = WaveformWindow;
