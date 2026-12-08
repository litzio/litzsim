import React from "react";
import { formatSI, parseSI } from "./parts.js";
import {
  addPlotSignal, applyToAll, axisUnits, defaultRun, formatValue, keepSignals, keepView, niceStep, panRange,
  plotRanges, plotSignalLabel, readTimeAxis, renamePlotSignal, resetPlotRanges, searchPlotChannels,
  showsTimeAxis, tickLabels, ticks, timeAxisProblem, toggleSignalAxis, zoomAxis, zoomRange,
} from "./plot.js";
import {
  HELLO_SIGNAL, PROGRESS_EXPIRES_MS, errorNotice, failureText, fileKey, fileName, integrationStepText, postSignal, progressAfterResult, readSignal,
  resultSession, resultStatus, sameResult, waveViewSession,
} from "./rules.js";
import { activeRun, observeRun, RUN_POLL_MS } from "./run-progress.js";
import { RunStatus, RunTime, useRunDisplay } from "./run-progress.jsx";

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
const MARGIN = { left: 64, right: 64, top: 22, bottom: 20 };
const WHEEL = 0.0015;
// Grid lines are about this many CSS pixels apart when their step is automatic.
const TIME_SPACING = 110;
const LEVEL_SPACING = 28;
const AXES = ["left", "right"];
const AXIS_NAME = { left: "왼쪽", right: "오른쪽" };
const freshAxis = () => ({ auto: true, min: null, max: null, step: null });
const freshSettings = () => ({ major: true, minor: false, left: freshAxis(), right: freshAxis() });
// The single entry of the run list when the result is a waveform file.
const FILE_RUN = "file";
const SAVE_VIEW_MS = 300;

const border = "var(--border-width) solid var(--id-color-border)";
const subtle = "var(--border-width) solid var(--id-color-border-subtle)";
const styles = {
  body: { position: "relative", display: "flex", flexDirection: "column", flex: 1, minHeight: 0, gap: "var(--space-2)" },
  graphs: { flex: 1, minHeight: 0, overflow: "auto", display: "flex", flexDirection: "column", gap: "var(--space-2)" },
  graph: { flex: "1 1 0", minHeight: "calc(var(--layout-screen-fill-min-height) * 0.75)", display: "flex", flexDirection: "column", border, borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", overflow: "hidden" },
  head: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-2)", padding: "var(--space-1) var(--space-2)", borderBottom: subtle },
  title: { margin: 0, marginRight: "var(--space-2)" },
  chip: { display: "inline-flex", alignItems: "center", gap: "var(--space-1)", border: subtle, borderRadius: "var(--id-radius-sm)", paddingLeft: "var(--space-2)", fontSize: "var(--font-size-sm)" },
  swatch: { width: "var(--space-4)", height: "var(--space-1)", borderRadius: "var(--id-radius-sm)" },
  plot: { position: "relative", flex: 1, minHeight: 0 },
  canvas: { position: "absolute", inset: 0, width: "100%", height: "100%", display: "block", touchAction: "none", outline: "none", cursor: "crosshair", fontSize: "var(--font-size-xs)", fontFamily: "var(--font-family-sans)" },
  readout: { display: "flex", flexDirection: "column", gap: "var(--space-1)", fontSize: "var(--font-size-sm)" },
  facts: { display: "flex", flexWrap: "wrap", gap: "var(--space-4)", fontVariantNumeric: "tabular-nums" },
  tableWrap: { overflow: "auto", maxHeight: "var(--layout-reading-preview-height)", border, borderRadius: "var(--id-radius-md)" },
  table: { width: "100%", borderCollapse: "collapse", fontVariantNumeric: "tabular-nums" },
  th: { textAlign: "left", fontWeight: "var(--font-weight-semibold)", padding: "var(--space-1) var(--space-3)", borderBottom: subtle, whiteSpace: "nowrap" },
  thNumber: { textAlign: "right", fontWeight: "var(--font-weight-semibold)", padding: "var(--space-1) var(--space-3)", borderBottom: subtle, whiteSpace: "nowrap" },
  td: { textAlign: "right", padding: "var(--space-1) var(--space-3)", borderBottom: subtle, whiteSpace: "nowrap" },
  status: { display: "flex", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between", gap: "var(--space-4)", padding: "var(--space-1) var(--space-3)", border, borderRadius: "var(--id-radius-md)", fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)", minHeight: "var(--size-control)" },
  dialog: { position: "absolute", top: 0, right: 0, zIndex: 3, width: "var(--layout-figure-popover-width)", maxWidth: "100%", maxHeight: "100%", overflow: "auto", display: "flex", flexDirection: "column", gap: "var(--space-3)", padding: "var(--space-4)", border, borderRadius: "var(--id-radius-md)", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)" },
  form: { display: "grid", gridTemplateColumns: "max-content 1fr", alignItems: "center", columnGap: "var(--space-4)", rowGap: "var(--space-2)", fontSize: "var(--font-size-sm)" },
  formLabel: { color: "var(--id-color-text-muted)" },
  formHeading: { gridColumn: "1 / -1", margin: 0, marginTop: "var(--space-2)", paddingTop: "var(--space-2)", borderTop: subtle },
  note: { margin: 0, fontSize: "var(--font-size-sm)", color: "var(--id-color-text-muted)" },
  inline: { display: "inline-flex", alignItems: "center", gap: "var(--space-1)", whiteSpace: "nowrap" },
  pair: { display: "flex", alignItems: "center", gap: "var(--space-2)" },
  actions: { display: "flex", flexWrap: "wrap", justifyContent: "flex-end", gap: "var(--space-2)" },
  invalid: { color: "var(--id-color-danger)", fontSize: "var(--font-size-sm)", margin: 0 },
  tools: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "var(--space-2)" },
};

const READOUT = [["signal", "신호"], ["a", "A 값"], ["b", "B 값"], ["delta", "B − A"], ["average", "A–B 평균"],
  ["rms", "A–B RMS"], ["minimum", "A–B 최소"], ["maximum", "A–B 최대"]];
const shownChannels = (graphs, channels) => [...new Set(graphs.flatMap(graph => graph.signals.map(signal => signal.name)))]
  .filter(name => channels?.some(channel => channel.name === name));
const runKeyOf = (source, runId, load) => (source && runId ? `${JSON.stringify(source)}\n${runId}\n${load}` : null);
const runTime = run => new Date(run.startedAt).toLocaleString("ko-KR", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });

const signalInput = { boxSizing: "border-box", width: "100%", font: "inherit", color: "inherit",
  background: "var(--id-color-surface)", border, borderRadius: "var(--id-radius-sm)", padding: "var(--space-1)" };

function SignalName({ ui, signal, onRename }) {
  const [draft, setDraft] = React.useState(null);
  const button = React.useRef(null);
  const returnFocus = React.useRef(false);
  const label = plotSignalLabel(signal);
  React.useLayoutEffect(() => {
    if (draft === null && returnFocus.current) {
      returnFocus.current = false;
      button.current?.querySelector("button")?.focus();
    }
  }, [draft]);
  return draft === null
    ? <span ref={button}><ui.Button size="sm" variant="ghost" title={signal.name} aria-label={`${label} 표시 이름 편집`}
      onClick={() => setDraft(label)}>{label}</ui.Button></span>
    : <input autoFocus aria-label={`${signal.name} 표시 이름`} style={{ ...signalInput, width: "12rem" }}
      value={draft} placeholder={signal.name} onFocus={event => event.currentTarget.select()}
      onChange={event => setDraft(event.target.value)} onBlur={() => setDraft(null)}
      onKeyDown={event => {
        if (event.nativeEvent.isComposing || !["Enter", "Escape"].includes(event.key)) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.key === "Enter") onRename(draft);
        returnFocus.current = true;
        setDraft(null);
      }} />;
}

function SignalPicker({ ui, index, channels, signals, onAdd }) {
  const id = React.useId();
  const panel = React.useRef(null);
  const input = React.useRef(null);
  const trigger = React.useRef(null);
  const [query, setQuery] = React.useState("");
  const [expanded, setExpanded] = React.useState(false);
  const available = searchPlotChannels(channels, signals, "");
  const matches = searchPlotChannels(available, [], query);
  if (!available.length) return null;

  function close() {
    panel.current.hidePopover();
    trigger.current.focus();
  }

  function choose(channel) {
    close();
    onAdd(channel.name);
  }

  return <>
    <ui.Button size="sm" aria-label={`그래프 ${index + 1}에 신호 추가`} aria-expanded={expanded}
      aria-controls={id} onClick={event => {
        const popup = panel.current;
        trigger.current = event.currentTarget;
        if (popup.matches(":popover-open")) { close(); return; }
        setQuery("");
        const anchor = trigger.current.getBoundingClientRect();
        popup.style.maxHeight = "";
        popup.showPopover({ source: trigger.current });
        const below = window.innerHeight - anchor.bottom;
        const above = anchor.top;
        const dropDown = below >= popup.offsetHeight || below >= above;
        popup.style.left = `${Math.max(0, Math.min(anchor.left, window.innerWidth - popup.offsetWidth))}px`;
        popup.style.top = dropDown ? `${anchor.bottom}px` : "auto";
        popup.style.bottom = dropDown ? "auto" : `${window.innerHeight - anchor.top}px`;
        popup.style.maxHeight = `${Math.max(0, dropDown ? below : above)}px`;
        input.current.focus();
      }}>신호 추가</ui.Button>
    <div ref={panel} id={id} popover="auto" role="group" aria-label="신호 추가"
      onToggle={event => {
        const show = event.currentTarget.matches(":popover-open");
        setExpanded(show);
        if (!show) setQuery("");
      }}
      onKeyDown={event => {
        if (event.nativeEvent.isComposing || event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        close();
      }}
      style={{ position: "fixed", inset: "auto", margin: 0, boxSizing: "border-box", overflow: "auto", width: "min(18rem, 100vw)",
        padding: "var(--space-2)", color: "var(--id-color-text)", background: "var(--id-color-surface)",
        border, borderRadius: "var(--id-radius-md)", boxShadow: "var(--shadow-overlay)" }}>
      <input ref={input} type="search" aria-label="신호 검색" placeholder="이름 또는 단위 검색" style={signalInput} value={query}
        onChange={event => setQuery(event.target.value)} onKeyDown={event => {
          if (!event.nativeEvent.isComposing && event.key === "Enter" && matches.length) {
            event.preventDefault();
            choose(matches[0]);
          }
        }} />
      <div style={{ overflowY: "auto", maxHeight: "min(12rem, 30vh)", display: "grid", marginTop: "var(--space-1)" }}>
        {matches.map(channel => <ui.Button key={channel.name} size="sm" variant="ghost" onClick={() => choose(channel)}>
          {channel.name} ({channel.unit})
        </ui.Button>)}
        {!matches.length && <p role="status" style={styles.note}>검색 결과가 없습니다.</p>}
      </div>
    </div>
  </>;
}

/** The plot rectangle inside a canvas, in CSS pixels. Hit tests and drawing share it. */
function plotBox(canvas) {
  const [w, h] = [canvas.clientWidth, canvas.clientHeight];
  const bottom = canvas.hasAttribute("data-time-axis") ? MARGIN.bottom : 8;
  return { w, h, x0: MARGIN.left, x1: Math.max(MARGIN.left + 1, w - MARGIN.right), y0: MARGIN.top, y1: Math.max(MARGIN.top + 1, h - bottom) };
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

/** One graph: grids, traces of the newest exact reply (projected while a new one is pending), axes and cursors. */
function drawGraph(canvas, graph, live) {
  const dpr = window.devicePixelRatio || 1;
  const box = plotBox(canvas);
  const [width, height] = [Math.round(box.w * dpr), Math.round(box.h * dpr)];
  if (canvas.width !== width || canvas.height !== height) [canvas.width, canvas.height] = [width, height];
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, box.w, box.h);
  const colors = palette(canvas);
  const { x0, x1, y0, y1 } = box;
  const view = live.view;
  const { settings } = graph;
  const data = name => live.exact?.series.get(name);

  const ranges = plotRanges(live.autoRanges, graph, live.extremes);
  live.ranges.set(graph.id, ranges);
  const yOf = ([low, high]) => value => y1 - ((value - low) / (high - low)) * (y1 - y0);
  const gridAxis = ranges.left ? "left" : ranges.right ? "right" : null;

  ctx.fillStyle = colors.plot;
  ctx.fillRect(x0, y0, x1 - x0, y1 - y0);
  const time = tickValues(view[0], view[1], live.timeStep, x1 - x0, TIME_SPACING);
  const level = gridAxis ? tickValues(...ranges[gridAxis], settings[gridAxis].step, y1 - y0, LEVEL_SPACING) : null;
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
  if (canvas.hasAttribute("data-time-axis")) {
    tickLabels(time.values, time.step, "s").forEach((label, index) => ctx.fillText(label, xOf(box, view, time.values[index]), y1 + 4));
  }
  for (const axis of AXES) {
    if (!ranges[axis]) continue;
    const signals = graph.signals.filter(signal => signal.axis === axis);
    ctx.textAlign = axis === "left" ? "right" : "left";
    const x = axis === "left" ? x0 - 6 : x1 + 6;
    ctx.textBaseline = "middle";
    const marks = tickValues(...ranges[axis], settings[axis].step, y1 - y0, LEVEL_SPACING);
    const y = yOf(ranges[axis]);
    tickLabels(marks.values, marks.step).forEach((label, index) => ctx.fillText(label, x, y(marks.values[index])));
    ctx.textBaseline = "top";
    const units = axisUnits(signals);
    if (units) ctx.fillText(units, x, 2);
  }
  if (!graph.signals.length) {
    ctx.fillStyle = colors.muted;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText("위의 [신호 추가]에서 이 그래프에 볼 신호를 고르세요", (x0 + x1) / 2, (y0 + y1) / 2);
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
  const setAxis = (axis, patch) => setDraft(current => ({ ...current, [axis]: { ...current[axis], ...patch } }));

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

  return <div role="dialog" aria-label={`그래프 ${index + 1} 축·격자 설정`} style={styles.dialog}
    onKeyDown={event => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}>
    <h3 style={{ margin: 0 }}>{`그래프 ${index + 1} 축·격자`}</h3>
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
    <p style={styles.note}>시간축은 모든 그래프가 함께 쓰며 위의 X축에서 정합니다. 자동 범위는 실행 전체의 최솟값·최댓값에 맞춥니다.
      [모든 그래프에 적용]은 격자·자동 선택을 모든 그래프에, 직접 입력한 축 범위와 간격은 같은 신호를 보이는 축에만 적용합니다.</p>
    {problem && <p role="alert" style={styles.invalid}>{problem}</p>}
    <div style={styles.actions}>
      <ui.Button variant="ghost" onClick={onClose}>취소</ui.Button>
      <ui.Button onClick={() => submit(onApplyAll)}>모든 그래프에 적용</ui.Button>
      <ui.Button onClick={() => submit(onApply)}>적용</ui.Button>
    </div>
  </div>;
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
  const field = (key, label, placeholder) => <label style={styles.inline}>
    <span>{label}</span>
    <ui.Input value={shown(values[key])} size={8} placeholder={placeholder} aria-label={`X축 ${label} (s)`}
      aria-invalid={problems[key] ? true : undefined} aria-describedby={problems[key] ? "litzsim-time-axis-problem" : undefined}
      onChange={event => {
        const text = event.target.value;
        setDraft(current => ({ ...current, [key]: text }));
        setProblems(current => ({ ...current, [key]: undefined }));
      }}
      onKeyDown={event => {
        if (event.key === "Enter") { event.preventDefault(); apply(); }
        if (event.key === "Escape") clear();
      }} />
    <span>s</span>
  </label>;
  return <div role="group" aria-label="X축(시간)" style={styles.tools}>
    <span style={styles.formLabel}>X축</span>
    {field("from", "시작")}
    {field("to", "끝")}
    {field("step", "눈금 간격", "자동")}
    <ui.Button onClick={apply}>적용</ui.Button>
    <ui.Button title="실행 전체 시간과 자동 눈금 간격으로 되돌립니다." onClick={() => { clear(); onAuto(); }}>자동</ui.Button>
    {problem && <p id="litzsim-time-axis-problem" role="alert" style={styles.invalid}>{problem}</p>}
  </div>;
}

function WaveformWindow({ ui, adapter }) {
  const { useState, useRef, useMemo, useEffect, useLayoutEffect } = React;
  // The result to show (a run of a circuit file, or a waveform file) and whether the
  // storage has answered; what the circuit screens last said about their circuits and runs.
  const [result, setResult] = useState(null);
  const [restored, setRestored] = useState(false);
  const [revisions, setRevisions] = useState({});
  const [progress, setProgress] = useState(null);
  const display = useRunDisplay(progress);
  const receiveResult = useRef(null);
  const [reload, setReload] = useState(0);
  // Results taken so far: one opened again is read again (see `resultSession`).
  const [opens, setOpens] = useState(0);
  // The run list as read for `loaded.source`; it stays shown while a newer result loads.
  const [loaded, setLoaded] = useState(null);
  const [runId, setRunId] = useState(null);
  const [selectedGraphs, setGraphs] = useState([]);
  const [cursorsOn, setCursorsOn] = useState(false);
  const [readout, setReadout] = useState(null);
  const [editing, setEditing] = useState(null);
  const [timeStep, setTimeStep] = useState(null);
  const [showEachTimeAxis, setShowEachTimeAxis] = useState(false);
  // One error card in the window notification center; a different failure replaces it.
  const [error, setErrorNotice] = useState(null);
  const errorSeq = useRef(0);
  const rootRef = useRef(null);
  const areaRef = useRef(null);
  const canvases = useRef(new Map());
  const canvasRefs = useRef(new Map());
  const detach = useRef(new Map());
  const nextId = useRef(1);
  const viewState = useRef(null);
  viewState.current ??= waveViewSession(adapter.storage);
  // Live drawing state, read by native input handlers between React renders.
  const live = useRef({
    view: [0, 1], full: [0, 1], exact: null, ranges: new Map(), cursor: [0, 0], seq: 0, frames: 0,
    waiting: false, measuring: false, measureAgain: false, measureSeq: 0, input: null, drag: null, width: 0, closed: false,
    stale: false, request: 0, onView: null, viewReady: false, viewDirty: false, saveTimer: null,
    extremes: new Map(), autoRanges: new WeakMap(),
  }).current;
  const runs = loaded?.runs ?? null;
  const source = loaded?.source ?? null;
  const file = source?.file;
  const run = runs?.find(item => item.runId === runId) ?? null;
  const runKey = runKeyOf(source, run?.runId, loaded?.load);
  // Filter for drawing only. Saved selections come back when a run has those channels again.
  const graphs = useMemo(() => run ? keepSignals(selectedGraphs, run.channels) : selectedGraphs, [selectedGraphs, run]);
  // What `wave`, `measure`, `pin` and `delete` are asked about: the waveform file or the run of the circuit file.
  const target = run?.waveFile ? { waveFile: run.waveFile } : { file, runId: run?.runId };
  const appliedStep = integrationStepText(run?.integrationStep);
  Object.assign(live, { runs, run, runKey, target, source, graphs, selectedGraphs, cursorsOn, timeStep, showEachTimeAxis });
  const channelKey = shownChannels(graphs, run?.channels).join("\n");
  const circuitRevision = file ? revisions[fileKey(file)] ?? null : null;

  function setError(message) {
    const seq = ++errorSeq.current;
    setErrorNotice(previous => errorNotice(previous, "wave", seq, message));
  }
  const fail = failure => setError(failureText(failure));

  useEffect(() => {
    live.closed = false;
    return () => { live.closed = true; };
  }, []);

  // Signals of the circuit screens, and the last result for a window that opened after
  // its signal (first opened, moved to another window, reloaded). The channel does not
  // replay, so the window also asks the circuit screens to repeat their state.
  useEffect(() => {
    let open = true;
    const session = resultSession(adapter.storage, (pointer, count, opened) => {
      if (!open) return;
      setResult(pointer);
      setOpens(count);
      setProgress(current => progressAfterResult(current, pointer, opened));
    });
    receiveResult.current = session.receive;
    function onSignal(message) {
      const signal = readSignal(message);
      if (!open || !signal) return;
      if (signal.type === "result") {
        session.receive(signal);
      } else if (signal.type === "circuit") {
        setRevisions(known => ({ ...known, [fileKey(signal.file)]: signal.revision }));
      } else if (signal.type === "progress") {
        const at = Date.now();
        setProgress(current => {
          if (sameResult(current, signal) && (!activeRun(current) && activeRun(signal)
            || (current.timing?.at ?? 0) > (signal.timing?.at ?? 0))) return current;
          if (current?.timing && signal.timing && !sameResult(current, signal)
            && current.timing.startedAt > signal.timing.startedAt) return current;
          return { ...signal, at };
        });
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
  }, []);

  // The remembered graphs, time range and cursors, unless the user already works in this window.
  useEffect(() => {
    let open = true;
    viewState.current.restore().then(stored => {
      live.viewReady = true;
      if (!open) return;
      if (!stored) {
        if (live.viewDirty) saveView();
        return;
      }
      nextId.current = stored.graphs.length + 1;
      const kept = stored.graphs.map((graph, index) => ({ id: index + 1, ...graph }));
      setGraphs(kept);
      setTimeStep(stored.timeStep);
      setShowEachTimeAxis(stored.showEachTimeAxis);
      if (stored.view) {
        if (live.run) live.view = keepView(stored.view, stored.full, live.full);
        else [live.view, live.full] = [[...stored.view], [...stored.full]];
        live.onView?.(live.view);
        live.seq += 1;
        fetchExact();
      }
      if (stored.cursor) live.cursor = stored.cursor.map(t => (live.run ? Math.min(Math.max(t, live.full[0]), live.full[1]) : t));
      setCursorsOn(stored.cursorsOn);
    });
    const root = rootRef.current;
    const touch = () => viewState.current.touch();
    const touches = ["pointerdown", "keydown", "wheel"];
    touches.forEach(type => root.addEventListener(type, touch, { capture: true, passive: true }));
    return () => {
      open = false;
      touches.forEach(type => root.removeEventListener(type, touch, { capture: true }));
      // A change still waiting for its save is written now; the Host finishes it after the tab closes.
      if (live.saveTimer !== null) {
        clearTimeout(live.saveTimer);
        writeView();
      }
    };
  }, []);

  function writeView() {
    live.saveTimer = null;
    viewState.current.save({
      graphs: live.selectedGraphs.map(({ signals, settings }) => ({ signals, settings })),
      view: live.view, full: live.full, timeStep: live.timeStep, showEachTimeAxis: live.showEachTimeAxis,
      cursorsOn: live.cursorsOn, cursor: live.cursor,
    });
  }

  /** Remember the view shortly after its last change; nothing is written before the stored view was read. */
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
  }, [selectedGraphs, timeStep, showEachTimeAxis, cursorsOn]);

  // When its circuit tab stops relaying, a known run can still be read from the core.
  useEffect(() => {
    if (!activeRun(progress)) return undefined;
    let current = true;
    const timer = setTimeout(async () => {
      try {
        const status = await adapter.call("status", { file: progress.file, runId: progress.runId });
        if (!current) return;
        const at = Date.now();
        const observed = observeRun(progress.timing ? progress : null, status, at);
        setProgress(latest => latest === progress ? { ...observed, file: progress.file, at, polled: true } : latest);
        if (status.state === "completed") receiveResult.current?.({ type: "result", file: progress.file, runId: progress.runId, at });
      } catch {
        if (current) setProgress(latest => latest === progress ? null : latest);
      }
    }, progress.polled ? RUN_POLL_MS : PROGRESS_EXPIRES_MS);
    return () => { current = false; clearTimeout(timer); };
  }, [progress]);

  // The saved circuit's revision until a circuit screen tells its working revision.
  useEffect(() => {
    if (!file) return;
    const key = fileKey(file);
    adapter.call("inspect", { file }).then(opened => {
      if (!live.closed) setRevisions(known => (known[key] ? known : { ...known, [key]: opened.revision }));
    }).catch(() => { /* an unreadable circuit only leaves the result unmarked */ });
  }, [file]);

  // The result's data: the runs of its circuit file (and older runs of unknown circuit),
  // of which the signalled run becomes the shown one, or the header of its waveform
  // file. Graphs keep their signals (see `runKey`).
  const resultKey = result ? JSON.stringify(result) : null;
  useEffect(() => {
    if (!result) return;
    const request = ++live.request;
    const reading = result.waveFile
      ? adapter.call("waveInfo", { waveFile: result.waveFile }).then(info => [{
        runId: FILE_RUN, state: "completed", waveFile: result.waveFile, rows: info.rows, timeRange: info.timeRange, channels: info.channels,
      }])
      : adapter.call("runs", { file: result.file }).then(response => response.runs);
    reading.then(list => {
      if (live.closed || request !== live.request) return;
      setError("");
      setLoaded({ source: result, runs: list, load: request });
      setRunId(defaultRun(list, result.runId ?? FILE_RUN));
    }).catch(failure => {
      if (!live.closed && request === live.request) fail(failure);
    });
  }, [resultKey, opens, reload]);

  /** Pinning and deleting are core operations; the window only shows their result. */
  function togglePin() {
    const current = live.run;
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
    const [current, shown, request] = [live.run, live.source, live.target];
    try {
      const confirmed = await adapter.confirm({
        title: "실행 삭제",
        message: `${runTime(current)} 실행의 회로 스냅샷과 파형을 지웁니다. 되돌릴 수 없습니다.`,
        confirmLabel: "삭제",
      });
      if (!confirmed || live.closed) return;
      await adapter.call("delete", request);
      if (live.closed || live.source !== shown) return;
      setError("");
      const remaining = live.runs.filter(item => item.runId !== current.runId);
      setLoaded(state => ({ ...state, source: shown, runs: remaining }));
      setRunId(defaultRun(remaining, shown.runId));
    } catch (failure) {
      if (!live.closed) fail(failure);
    }
  }

  function drawAll() {
    for (const graph of live.graphs) {
      const canvas = canvases.current.get(graph.id);
      if (canvas?.clientWidth) drawGraph(canvas, graph, live);
    }
  }

  /** Ask the core for the newest view; one request at a time, older replies are dropped. */
  function fetchExact() {
    const current = live.run;
    const channels = shownChannels(live.graphs, current?.channels);
    const canvas = canvases.current.values().next().value;
    if (!current || !channels.length || live.closed) return;
    // A hidden tab has no width to draw for: ask when it is shown (see the resize observer).
    if (!canvas?.clientWidth) {
      live.stale = true;
      return;
    }
    if (live.waiting) return;
    const [seq, key] = [live.seq, live.runKey];
    const view = [...live.view];
    const box = plotBox(canvas);
    live.waiting = true;
    const sent = performance.now();
    adapter.call("wave", {
      ...live.target, channels, from_s: view[0], to_s: view[1], pixels: Math.max(1, Math.round(box.x1 - box.x0)),
    }).then(response => {
      if (seq !== live.seq || live.runKey !== key || live.closed) return;
      const received = performance.now();
      live.exact = { view, pixels: Math.round(box.x1 - box.x0), series: new Map(response.channels.map(series => [series.name, series])) };
      drawAll();
      shown(seq, sent, received);
    }).catch(failure => { if (!live.closed) fail(failure); })
      .finally(() => {
        live.waiting = false;
        if (seq !== live.seq) fetchExact();
      });
  }

  /** Record the first frame that shows the exact reply for an input (stale replies never get here). */
  function shown(seq, sent, received) {
    const input = live.input;
    if (!input || input.seq !== seq) return;
    live.input = null;
    const drawn = performance.now();
    requestAnimationFrame(() => {
      const frame = performance.now();
      live.frames += 1;
      rootRef.current?.setAttribute("data-wave-frame", JSON.stringify({
        n: live.frames, kind: input.kind, totalMs: frame - input.at, queuedMs: sent - input.at,
        coreMs: received - sent, drawMs: drawn - received,
      }));
    });
  }

  /** Cursor values and statistics from the core for A (from) and B (to); a reply for older cursors is dropped. */
  function fetchMeasure() {
    const current = live.run;
    const channels = shownChannels(live.graphs, current?.channels);
    if (!current || !live.cursorsOn || live.closed) return;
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
    adapter.call("measure", { ...live.target, channels, from_s: cursor[0], to_s: cursor[1] }).then(response => {
      if (seq === live.measureSeq && live.runKey === key && !live.closed) setReadout({ cursor, ...response });
    }).catch(failure => { if (!live.closed) fail(failure); })
      .finally(() => {
        live.measuring = false;
        if (live.measureAgain) fetchMeasure();
      });
  }

  function setView(view, kind, at) {
    live.view = view;
    live.onView?.(view);
    live.seq += 1;
    live.input = { seq: live.seq, kind, at };
    drawAll();
    fetchExact();
    saveView();
  }

  function fullView(at, graphId) {
    resetPlotRanges(live.autoRanges, live.graphs, graphId);
    setGraphs(list => list.map(graph => (graphId !== undefined && graph.id !== graphId ? graph
      : { ...graph, settings: { ...graph.settings, left: { ...graph.settings.left, auto: true }, right: { ...graph.settings.right, auto: true } } })));
    setView([...live.full], "full", at);
  }

  const minimumSpan = () => (live.run ? ((live.full[1] - live.full[0]) / Math.max(1, live.run.rows - 1)) * 4 : 0);

  function zoomTime(factor, at, event) {
    setView(zoomRange(live.view, factor, at, live.full, minimumSpan()), "wheel", event.timeStamp);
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
      zoomTime(factor, timeAt(box, live.view, event.clientX - rect.left), event);
    },
    pointerdown(graphId, canvas, event) {
      if (event.button !== 0 || !live.run) return;
      canvas.focus({ preventScroll: true });
      const box = plotBox(canvas);
      const x = event.clientX - canvas.getBoundingClientRect().left;
      const near = live.cursorsOn ? live.cursor.map((t, index) => [Math.abs(xOf(box, live.view, t) - x), index])
        .filter(([distance]) => distance <= 6).sort((a, b) => a[0] - b[0])[0] : null;
      live.drag = near ? { cursor: near[1] } : { x: event.clientX, view: [...live.view], width: box.x1 - box.x0 };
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
      if (drag.cursor !== undefined) {
        live.cursor[drag.cursor] = timeAt(box, live.view, x);
        drawAll();
        fetchMeasure();
        return;
      }
      const shift = (-(event.clientX - drag.x) / drag.width) * (drag.view[1] - drag.view[0]);
      const next = panRange(drag.view, shift, live.full);
      if (next[0] !== live.view[0]) setView(next, "drag", event.timeStamp);
    },
    pointerup(graphId, canvas, event) {
      if (live.drag?.cursor !== undefined) saveView();
      live.drag = null;
      if (canvas.hasPointerCapture(event.pointerId)) canvas.releasePointerCapture(event.pointerId);
    },
    pointercancel(graphId, canvas) {
      live.drag = null;
    },
    dblclick(graphId, canvas, event) {
      event.preventDefault();
      if (live.run) fullView(event.timeStamp, graphId);
    },
    keydown(graphId, canvas, event) {
      if (!live.run) return;
      const middle = (live.view[0] + live.view[1]) / 2;
      if (event.key === "Home") fullView(event.timeStamp);
      else if (event.key === "+" || event.key === "=") zoomTime(1 / 1.25, middle, event);
      else if (event.key === "-") zoomTime(1.25, middle, event);
      else return;
      event.preventDefault();
    },
  };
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
        const off = ["wheel", "pointerdown", "pointermove", "pointerup", "pointercancel", "dblclick", "keydown"].map(type => {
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

  // Keep the time range and cursors where the new run still has rows.
  useLayoutEffect(() => {
    live.extremes.clear();
    live.autoRanges = new WeakMap();
    if (!run) return;
    const previous = live.full;
    live.full = [...run.timeRange];
    live.view = keepView(live.view, previous, live.full);
    live.onView?.(live.view);
    live.cursor = live.cursor.map(t => Math.min(Math.max(t, live.full[0]), live.full[1]));
    live.exact = null;
    live.seq += 1;
    setReadout(null);
  }, [runKey]);

  // A single bucket yields exact extrema from all original rows with a small reply.
  // Reuse these for all graphs in this run, even while the X axis is zoomed.
  useLayoutEffect(() => {
    if (!run) return undefined;
    const channels = shownChannels(live.graphs, run.channels).filter(name => !live.extremes.has(name));
    if (!channels.length) return undefined;
    let canceled = false;
    adapter.call("wave", {
      ...target, channels, from_s: run.timeRange[0], to_s: run.timeRange[1], pixels: 1,
    }).then(response => {
      if (canceled) return;
      for (const { name, minimum, maximum } of response.channels) live.extremes.set(name, [minimum, maximum]);
      for (const graph of live.graphs) {
        if (graph.signals.some(signal => channels.includes(signal.name))) live.autoRanges.delete(graph.signals);
      }
      drawAll();
    }).catch(failure => { if (!canceled) fail(failure); });
    return () => { canceled = true; };
  }, [runKey, channelKey]);

  useLayoutEffect(() => {
    live.seq += 1;
    fetchExact();
  }, [runKey, channelKey]);

  // Settings, cursors and graph changes redraw from the live state after each render.
  useLayoutEffect(() => drawAll());

  useEffect(() => {
    if (cursorsOn) fetchMeasure();
    else setReadout(null);
  }, [runKey, channelKey, cursorsOn]);

  useEffect(() => {
    const area = areaRef.current;
    if (!area) return undefined;
    const observer = new ResizeObserver(() => {
      const canvas = canvases.current.values().next().value;
      const width = canvas ? Math.round(plotBox(canvas).x1 - plotBox(canvas).x0) : 0;
      drawAll();
      // A new width, or a tab shown again after a view or result changed behind it.
      if (width && (width !== live.width || live.stale)) {
        live.width = width;
        live.stale = false;
        live.seq += 1;
        fetchExact();
      }
    });
    observer.observe(area);
    return () => observer.disconnect();
  }, [Boolean(run)]);

  // Verification hook: the exact reply the canvases draw, for comparison with original rows.
  useEffect(() => {
    if (rootRef.current) rootRef.current.litzsimWave = () => live.exact;
  });

  function addGraph() {
    const id = nextId.current++;
    setGraphs(list => [...list, { id, signals: [], settings: freshSettings() }]);
  }

  function removeGraph(graphId) {
    setGraphs(list => list.filter(graph => graph.id !== graphId));
    canvasRefs.current.delete(graphId);
    if (editing === graphId) setEditing(null);
  }

  function addSignal(graphId, name) {
    const unit = run.channels.find(channel => channel.name === name)?.unit ?? "";
    setGraphs(list => list.map(graph => {
      if (graph.id !== graphId) return graph;
      const signals = addPlotSignal(graph.signals, name, unit);
      return signals === graph.signals ? graph : { ...graph, signals };
    }));
  }

  function changeSignal(graphId, name, change) {
    setGraphs(list => list.map(graph => (graph.id !== graphId ? graph
      : { ...graph, signals: graph.signals.flatMap(signal => (signal.name !== name ? [signal] : change(signal))) })));
  }

  function toggleCursors() {
    if (!cursorsOn) {
      const [from, to] = live.view;
      live.cursor = [from + (to - from) / 3, from + (2 * (to - from)) / 3];
    }
    setCursorsOn(on => !on);
  }

  function applyTimeAxis(range, step) {
    setTimeStep(step);
    setView(range, "axis", performance.now());
  }

  function autoTimeAxis() {
    setTimeStep(null);
    setView([...live.full], "axis", performance.now());
  }

  function applySettings(graphId, settings, moved, all) {
    setGraphs(list => {
      const updated = list.map(graph => graph.id !== graphId ? graph : {
        ...graph, settings,
        signals: graph.signals.map(signal => moved.has(signal.name) ? toggleSignalAxis(signal) : signal),
      });
      return all ? applyToAll(updated, graphId, settings) : updated;
    });
    setEditing(null);
  }

  const completed = runs?.filter(item => item.state === "completed") ?? [];
  const runOptions = completed.map(item => ({
    value: item.runId,
    label: `${runTime(item)} · ${formatValue(item.timeRange[1] - item.timeRange[0], "s", 4)}${item.revision === circuitRevision ? " · 현재 회로" : ""}${item.circuit === null ? " · 이전 형식" : ""}${item.pinned ? " · 고정" : ""}`,
  }));
  const editingIndex = graphs.findIndex(graph => graph.id === editing);
  // The core sends A as `from`, B as `to` and their differences; the screen only formats them.
  const readoutRows = readout?.channels.map(series => {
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

  function openCircuit() {
    Promise.resolve().then(() => adapter.openCircuit()).then(opened => {
      if (opened === false) setError("회로 화면을 열 수 없습니다.");
    }, fail);
  }

  const circuitButton = <ui.Button title="LitzSim 회로 화면을 엽니다." data-open-circuit="" onClick={openCircuit}>회로</ui.Button>;
  const shownName = source ? fileName(source.waveFile ?? source.file) : result ? fileName(result.waveFile ?? result.file) : undefined;
  const status = resultStatus({ run, circuitRevision, progress: null, now: Date.now() });
  const frame = content => <ui.ScreenLayout fillHeight details={shownName} actions={circuitButton}
    status={<span style={styles.tools} data-result-status="">
      <RunStatus ui={ui} run={progress} display={display} waveform />
      {status.map(item => <ui.Status key={item.label} tone={item.tone} label={item.label} />)}</span>}>
    <ui.Notifications items={error ? [error] : []} />
    <section ref={rootRef} aria-label="LitzSim 파형 창" style={styles.body} data-result={resultKey ?? undefined}>
      {content}
      {(!runs || !run) && display.active && display.visible && <footer style={{ ...styles.status, marginTop: "auto" }}>
        <RunTime run={progress} display={display} />
      </footer>}
    </section>
  </ui.ScreenLayout>;

  if (!runs || !run) {
    return frame(!restored ? <ui.Progress label="마지막 결과 읽기" />
      : !result ? <ui.EmptyState title="표시할 결과가 없습니다"
        description="회로 화면에서 [실행]을 누르면 완료된 결과가 이 화면에 나타나고, 다시 실행하면 새 결과로 바뀝니다. 탐색기에서 .litzwave 파일을 열어도 됩니다." />
        : !runs ? (error ? <ui.Notice tone="error">
          <div>{error.message}</div>
          <ui.Button onClick={() => { setError(""); setReload(count => count + 1); }}>다시 읽기</ui.Button>
        </ui.Notice> : <ui.Progress label="실행 기록 읽기" />)
          : <ui.EmptyState title="완료된 실행이 없습니다" description="회로 화면에서 [실행]을 누르고 완료되면 이 화면에서 파형을 볼 수 있습니다." />);
  }

  return frame(<>
    <div style={styles.tools}>
      {run.waveFile ? <span style={styles.formLabel}>파형 파일</span> : <>
        <ui.Select label="실행 기록" hideLabel value={runId} options={runOptions} onValueChange={setRunId} />
        <ui.Button aria-pressed={run.pinned} title="고정한 실행은 자동 정리에서 빠집니다. 고정하지 않은 실행은 회로마다 최근 10개만 남습니다."
          onClick={togglePin}>{run.pinned ? "고정 해제" : "고정"}</ui.Button>
        <ui.Button variant="destructive" title="이 실행의 폴더를 지웁니다." onClick={deleteRun}>삭제</ui.Button>
      </>}
      <span style={{ flex: 1 }} />
      <ui.Button aria-pressed={showEachTimeAxis} onClick={() => setShowEachTimeAxis(shown => !shown)}>각 그래프에 X축 표시</ui.Button>
      <ui.Button aria-pressed={cursorsOn} onClick={toggleCursors}>{cursorsOn ? "커서 끄기" : "커서"}</ui.Button>
      <ui.Button onClick={() => fullView(performance.now())}>전체 보기</ui.Button>
      <ui.Button disabled title="수식으로 새 신호를 만드는 기능은 후속 단계에서 제공합니다.">수식 신호</ui.Button>
      <ui.Button variant="default" onClick={addGraph}>그래프 추가</ui.Button>
    </div>
    <TimeAxis ui={ui} live={live} full={run.timeRange} step={timeStep} onApply={applyTimeAxis} onAuto={autoTimeAxis} />
    <div ref={areaRef} style={styles.graphs}>
      {!graphs.length && <ui.EmptyState title="그래프를 추가하세요"
        description="[그래프 추가]로 빈 그래프를 만들고 볼 신호를 고릅니다. 새 신호는 왼쪽 축에 놓이며 [축·격자]에서 오른쪽 축으로 옮길 수 있습니다." />}
      {graphs.map((graph, index) => (
        <div key={graph.id} style={styles.graph} data-graph={index + 1}>
          <div style={styles.head}>
            <h3 style={styles.title}>{`그래프 ${index + 1}`}</h3>
            {graph.signals.map(signal => <span key={signal.name} style={styles.chip} data-signal={signal.name}>
              <span aria-hidden="true" style={{ ...styles.swatch, background: signal.color }} />
              <SignalName key={runKey} ui={ui} signal={signal}
                onRename={value => changeSignal(graph.id, signal.name, item => [renamePlotSignal(item, value)])} />
              <ui.Button size="sm" variant="ghost" title={`${AXIS_NAME[signal.axis === "left" ? "right" : "left"]} 축으로 옮기기`}
                aria-label={`${plotSignalLabel(signal)} ${AXIS_NAME[signal.axis === "left" ? "right" : "left"]} 축으로 옮기기`}
                onClick={() => changeSignal(graph.id, signal.name, item => [toggleSignalAxis(item)])}>
                {signal.axis === "left" ? "좌" : "우"}</ui.Button>
              <ui.Button size="sm" variant="ghost" aria-label={`${plotSignalLabel(signal)} 빼기`} title="이 그래프에서 빼기"
                onClick={() => changeSignal(graph.id, signal.name, () => [])}>×</ui.Button>
            </span>)}
            <SignalPicker key={runKey} ui={ui} index={index} channels={run.channels} signals={graph.signals}
              onAdd={name => addSignal(graph.id, name)} />
            <span style={{ flex: 1 }} />
            <ui.Button size="sm" variant="ghost" onClick={() => setEditing(graph.id)}>축·격자</ui.Button>
            <ui.Button size="sm" variant="ghost" aria-label={`그래프 ${index + 1} 삭제`} onClick={() => removeGraph(graph.id)}>삭제</ui.Button>
          </div>
          <div style={styles.plot}>
            <canvas ref={canvasRef(graph.id)} style={styles.canvas} tabIndex={0}
              data-time-axis={showsTimeAxis(index, graphs.length, showEachTimeAxis) ? "" : undefined}
              aria-label={`그래프 ${index + 1}: ${graph.signals.map(plotSignalLabel).join(", ") || "신호 없음"}`} />
          </div>
        </div>
      ))}
    </div>
    {cursorsOn && <div style={styles.readout} aria-live="polite">
      <div style={styles.facts}>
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
                {row.label}</span></th>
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
      <span>휠 시간축 확대·축소(모든 그래프) · Shift+휠 그 그래프 세로축 · 끌기 이동 · 더블클릭 전체 보기 · 커서 선은 끌어서 옮김</span>
      <span>{`${run.channels.length}개 신호 · 원본 ${run.rows.toLocaleString("ko-KR")}행`}</span>
      <RunTime run={progress} display={display} />
    </footer>
  </>);
}

export const Waveform = WaveformWindow;
