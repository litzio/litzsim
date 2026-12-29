import React from "react";
import { AcMarkers } from "./ac-markers.jsx";
// Wires are drawn with `wirePath`, the same pieces the editor picks a wire end from.
import { GRID, SIGNAL_INK, wirePath, wireStyle } from "./rules.js";
import { PORT_TYPES } from "./field-edits.js";
import { SCHEMATIC_FONT } from "./vendor/litzsim-schematic-sans/font.js";

// Publication decision: white paper and black electrical ink in every theme.
// These two values are the documented exception to Litzio color tokens.
const INK = "#000";
const PAPER = "#fff";
// The dark theme's accent is a pale color for dark surfaces. Mirroring its lightness gives about the depth
// of the light accent in the same hue. Light accents are below the mirror point and stay as they are.
const ACCENT = "oklch(from var(--id-color-accent) min(l, 1.3 - l) c h)";
const LABEL_PEER = "var(--id-color-highlight-pink-paper)";
const WARNING = "var(--id-color-warning-paper)";
// A block that a run cut at its limit: a pale tint in the hue of the theme-independent paper token, apart from
// the orange of warnings and the pink of a selection. Mixing the dark token with white alone turns khaki.
const LIMITED = "oklch(from var(--id-color-highlight-amber-paper) 0.95 0.11 h)";
const LIMITED_FALLBACK = `color-mix(in srgb, var(--id-color-highlight-amber-paper) 30%, ${PAPER})`;
const LINE = 2;
const INACTIVE_INK = "#707882";
// Values and terminal names read quieter than part names. No paper token lies between the
// text and the muted gray, so this is a fixed value: 11.5:1 on the white paper of both themes.
export const QUIET_INK = "#333a44";
// The body of a port, which sets it apart from a net label. A paper token keeps its light value in both themes.
const TINT = "var(--id-color-border-subtle-paper, #e7eaf0)";
// Labels use Pretendard, whose glyph widths the core sizes each label box with (docs/layout.md).
// The sheet brings the file the core measured: the pieces Litzio loads its Pretendard in have
// no µ or −, and letters in different pieces (a letter and `_`) are drawn without their kerning.
// Other characters, such as Hangul, still come from the Litzio body face. No contextual forms:
// they would draw `1x2` as 1×2, and a name reads as typed.
const FAMILY = "LitzSim Schematic Sans";
const SANS = { fontFamily: `"${FAMILY}", var(--font-family-sans)`, fontVariantLigatures: "no-contextual" };
// One copy for the document: the circuit and waveform screens each load this module.
if (![...document.fonts].some(face => face.family.replaceAll('"', "") === FAMILY)) {
  document.fonts.add(new FontFace(FAMILY, `url(${SCHEMATIC_FONT})`, { weight: "400 700" }));
}

const join = points => points.map(([x, y]) => `${x},${y}`).join(" ");

function Stroke({ stroke }) {
  switch (stroke.kind) {
    case "polyline":
      return <polyline points={join(stroke.points)} strokeWidth={stroke.width} fill={stroke.tint ? TINT : "none"} />;
    case "filledTriangle":
      return <polygon points={join(stroke.points)} fill={INK} />;
    case "circle":
      return <circle cx={stroke.center[0]} cy={stroke.center[1]} r={stroke.radius} fill={stroke.filled ? INK : "none"} />;
    case "upperArc": {
      const [[x, y], [rx, ry]] = [stroke.center, stroke.radii];
      return <path d={`M${x - rx} ${y}A${rx} ${ry} 0 0 1 ${x + rx} ${y}`} fill="none" />;
    }
    case "cubic": {
      const [a, b, c, d] = stroke.points;
      return <path d={`M${a}C${b} ${c} ${d}`.replaceAll(",", " ")} strokeLinecap={stroke.round ? "round" : undefined} fill="none" />;
    }
    default:
      return null;
  }
}

/** Core strokes are centered at the origin: rotate, mirror on sheet axes, then translate. */
function symbolTransform(symbol) {
  const sx = symbol.mirror === "horizontal" ? -1 : 1;
  const sy = symbol.mirror === "vertical" ? -1 : 1;
  return `translate(${symbol.center[0]} ${symbol.center[1]}) scale(${sx} ${sy}) rotate(${symbol.rotation})`;
}

function Symbol({ symbol, tagInk }) {
  const arrow = symbol.currentArrow;
  const mark = symbol.meterMark;
  return <g>
    <g transform={symbolTransform(symbol)} stroke={tagInk}>
      {symbol.strokes.map((stroke, index) => <Stroke key={index} stroke={stroke} />)}
    </g>
    {arrow && <g fill="none">
      <line x1={arrow.from[0]} y1={arrow.from[1]} x2={arrow.to[0]} y2={arrow.to[1]} />
      <polyline points={join([arrow.head[0], arrow.to, arrow.head[1]])} />
    </g>}
    {mark && <text x={mark.at[0]} y={mark.at[1]}
      fontSize={symbol.bypassLine ? 10 : 14} textAnchor="middle" dominantBaseline="central" fill={INK} stroke="none" style={SANS}>{mark.text}</text>}
  </g>;
}

/** The glyphs keep their own widths. Text beside a part starts from the edge of its box that faces the part. */
function Label({ label, tagInk }) {
  const { min, max } = label.bounds;
  const { fontSize, fontWeight, padding } = label.metrics;
  const y = (min[1] + max[1]) / 2;
  const x = label.align === "start" ? min[0] + padding : label.align === "end" ? max[0] - padding : (min[0] + max[0]) / 2;
  const quiet = label.kind === "value" || label.kind === "terminal";
  return <text x={x} y={y} fontSize={fontSize}
    transform={label.rotation ? `rotate(${label.rotation} ${x} ${y})` : undefined}
    fontWeight={fontWeight} textAnchor={label.align ?? "middle"} dominantBaseline="central"
    fill={tagInk ?? (quiet ? QUIET_INK : INK)} stroke="none" data-label={label.id}>{label.text}</text>;
}

/** The box around a symbol and its labels. */
function drawnBounds(symbol, labels) {
  const boxes = [symbol.bounds, ...labels.map(label => label.bounds)];
  return {
    min: [0, 1].map(axis => Math.min(...boxes.map(box => box.min[axis]))),
    max: [0, 1].map(axis => Math.max(...boxes.map(box => box.max[axis]))),
  };
}

/** A library symbol with its terminal names, at a fixed scale. */
export function SymbolFigure({ preview: { symbol, labels }, scale = 0.9 }) {
  const box = boxProps(drawnBounds(symbol, labels), 4);
  return <svg aria-hidden="true" viewBox={`${box.x} ${box.y} ${box.width} ${box.height}`}
    width={box.width * scale} height={box.height * scale} style={{ display: "block", background: PAPER, ...SANS }}
    stroke={INK} strokeWidth={LINE} strokeLinecap="square" strokeLinejoin="miter">
    <Symbol symbol={symbol} />
    {labels.map(label => <Label key={label.id} label={label} />)}
  </svg>;
}

export function SymbolThumbnail({ preview: { symbol, labels } }) {
  // Keep the same framing when terminal names are hidden in tiles.
  const { min: [left, top], max: [right, bottom] } = drawnBounds(symbol, labels);
  // A minimum 72-unit view box height caps the scale at 0.5 px per scene unit.
  const height = Math.max(72, bottom - top + 8);
  return <svg aria-hidden="true" viewBox={`${left - 4} ${(top + bottom - height) / 2} ${right - left + 8} ${height}`}
    style={{ display: "block", width: "100%", height: 36, background: PAPER, ...SANS }}
    stroke={INK} strokeWidth={LINE} strokeLinecap="square" strokeLinejoin="miter">
    <Symbol symbol={symbol} />
    {labels.filter(label => label.kind !== "terminal").map(label => <Label key={label.id} label={label} />)}
  </svg>;
}

const boxProps = ({ min, max }, pad = 0) => ({
  x: min[0] - pad, y: min[1] - pad, width: max[0] - min[0] + 2 * pad, height: max[1] - min[1] + 2 * pad,
});

function RecordingBadge({ symbol, tag }) {
  const width = tag.length === 1 ? 16 : 30;
  const x = symbol.bounds.max[0] + 4;
  const y = symbol.bounds.min[1];
  return <g data-recording-badge={symbol.id} pointerEvents="none" aria-hidden="true">
    <rect x={x} y={y} width={width} height={15} rx={4} fill={PAPER} stroke={ACCENT} />
    <text x={x + width / 2} y={y + 7.5} fontSize={10} fontWeight={700} textAnchor="middle"
      dominantBaseline="central" fill={INK} style={SANS}>{tag}</text>
  </g>;
}

function RouteGuides({ op, view, zoom, blocked }) {
  if (!op) return null;
  const { segment, toGrid, deltaGrid } = op;
  let points;
  if (segment) {
    const axis = segment.from[0] === segment.to[0] ? 0 : 1;
    points = [segment.from, segment.to].map(p => p.map((n, i) => i === axis ? n + deltaGrid * GRID : n));
  } else {
    const [x, y] = toGrid.map(n => n * GRID);
    return <g pointerEvents="none" stroke={blocked ? WARNING : ACCENT} fill="none" strokeWidth={1 / zoom} strokeDasharray="5 4">
      <path d={`M${view.x} ${y}h${view.width}M${x} ${view.y}v${view.height}`} />
      <circle cx={x} cy={y} r={7 / zoom} />
    </g>;
  }
  return <polyline points={join(points)} stroke={blocked ? WARNING : ACCENT} strokeWidth={3 / zoom}
    pointerEvents="none" fill="none" strokeDasharray="5 4" />;
}

export function Schematic({
  layout, handles = [], contextNet, check, yielding, view, zoom, svgRef, selectedIds, pendingPin, hoverSegment, selectedWires, showGrid, marquee, preview, ghost, suggestion, wiring, verdict, joined,
  recordings, recordingHover, showRecording, showNames, showValues = true, diagnosticParts, selectedLabelId, variableBlock, tuningId, limitedIds, acMarkers, helpId, helpRef,
  onSymbolDown, onPinDown, onSegmentDown, onEditLabel, onBackgroundDown, onPointerMove, onPointerUp, onPointerCancel,
  onPointerStart, onClick,
}) {
  const gridId = `litzsim-grid-${React.useId()}`;
  const states = new Map(layout.symbols.filter(s => s.state).map(s => [s.id, s.state]));
  // Wire edits can change the route without changing any symbol or label.
  const labelKey = React.useMemo(() => JSON.stringify(layout.labels), [layout.labels]);
  const blocked = check && !check.ok;
  const area = check?.sceneArea;
  const cross = area && area.min.map((n, i) => (n + area.max[i]) / 2);
  const selectedNet = contextNet ?? handles[0]?.netId ?? (check?.ok && preview?.handle?.netId);
  const moving = preview?.ids && !check?.ok ? layout.symbols.filter(symbol => preview.ids.includes(symbol.id)) : [];
  const unpairedLabels = new Set(layout.labelWarnings?.map(warning => warning.partId));
  const labelGroup = selectedLabelId && layout.labelGroups?.find(ids => ids.includes(selectedLabelId));
  const labelPeers = labelGroup && new Set(labelGroup.filter(id => id !== selectedLabelId));
  const tagInk = new Map(layout.symbols.filter(symbol => symbol.type === "label").map(({ id }) => [
    id, unpairedLabels.has(id) ? WARNING : layout.pins[`${id}.p`].signalDirection ? SIGNAL_INK : INK,
  ]));
  // A net label and a port carry their name inside the body: it is the symbol, not a caption.
  const tagNames = new Map(layout.symbols.filter(symbol => symbol.type === "label" || PORT_TYPES.includes(symbol.type))
    .map(({ id, type }) => [id, type === "label" ? "네트 라벨" : "포트"]));
  const hovered = layout.segments[hoverSegment];
  // A wire being drawn shows the net it would join; the core's verdict colors it before release.
  // Once the core accepts, the band shows the joined net as the core will draw it, branch points included.
  // Where two nets' wires share the spot, both are marked and nothing is joined.
  const aimed = wiring?.target;
  const aimInk = verdict === "refused" || aimed?.ambiguous ? WARNING : ACCENT;
  const aimedNets = aimed?.ambiguous ? aimed.nets : aimed && aimed.netId !== null ? [aimed.netId] : [];
  const aimedWires = joined ? joined.wires
    : layout.segments.filter(segment => aimedNets.includes(segment.netId)).map(segment => wirePath(segment, layout.jumps));
  const recordingMarks = new Map();
  if (recordingHover || showRecording) {
    for (const { id, tag } of recordings.configurable) {
      const highlighted = recordingHover === true || recordingHover === id;
      if (highlighted || showRecording) recordingMarks.set(id, { tag, highlighted });
    }
    for (const { id, tag } of recordings.meters) {
      if (recordingHover === true || recordingHover === id) recordingMarks.set(id, { tag, highlighted: true });
    }
  }
  const marked = recordingMarks.size ? layout.symbols.filter(symbol => recordingMarks.has(symbol.id)) : [];
  const symbolKey = React.useMemo(() => JSON.stringify(layout.symbols), [layout.symbols]);
  const styleKey = JSON.stringify([[...states], [...tagInk]]);
  const symbols = React.useMemo(() => layout.symbols.map(symbol => <g key={symbol.id} opacity={symbol.state ? 0.47 : undefined}>
    <Symbol symbol={symbol} tagInk={tagInk.get(symbol.id)} />
  </g>), [symbolKey, styleKey]);
  // The view switches hide part names and values. Net label and port names, terminal names and polarity stay.
  const shown = label => label.kind === "id" ? showNames || tagNames.has(label.partId) : showValues || label.kind !== "value";
  const texts = React.useMemo(() => layout.labels.filter(shown)
    .map(label => <Label key={label.id} label={label} tagInk={states.get(label.partId) ? INACTIVE_INK : tagInk.get(label.partId)} />),
    [labelKey, styleKey, showNames, showValues]);
  // Selection, pointer feedback and confirmation can share the same core drawing.
  const ink = React.useMemo(() => <>
    <g stroke={INK} strokeWidth={LINE} strokeLinecap="square" strokeLinejoin="miter" fill="none" pointerEvents="none">
      {layout.segments.map((segment, index) => <path key={index} d={wirePath(segment, layout.jumps)}
        {...wireStyle(layout.signalNets, segment.netId)} />)}
      {symbols}
    </g>
    <g fill={INK} stroke="none" pointerEvents="none">
      {layout.junctions.map((junction, index) => <circle key={index} cx={junction.at[0]} cy={junction.at[1]} r={3.5}
        fill={layout.signalNets.includes(junction.netId) ? SIGNAL_INK : undefined} />)}
    </g>
    <g style={SANS} pointerEvents="none">
      {texts}
    </g>
    <g fill={PAPER} stroke={INK} strokeWidth={1.5} pointerEvents="none">
      {Object.entries(layout.pins).map(([id, pin]) => states.get(pin.partId) === "disabled"
        ? <circle key={id} cx={pin.at[0]} cy={pin.at[1]} r={4.5} stroke={INACTIVE_INK} vectorEffect="non-scaling-stroke" />
        : pin.netId === null && <circle key={id} cx={pin.at[0]} cy={pin.at[1]} r={3} stroke={pin.signalDirection ? SIGNAL_INK : undefined} />)}
    </g>
    <g fill="none" pointerEvents="none">
      {layout.symbols.map(({ id, bypassLine: points }) => points && <g key={id} data-bypass-line={id}>
        <polyline points={join(points)} stroke={PAPER} strokeWidth={3.5} vectorEffect="non-scaling-stroke" />
        <polyline points={join(points)} stroke={INACTIVE_INK} strokeWidth={1.7} strokeDasharray="4 3" vectorEffect="non-scaling-stroke" />
      </g>)}
    </g>
    <g fill="none" stroke={WARNING} strokeWidth={1.5} strokeDasharray="3 3" pointerEvents="none">
      {layout.issues.map((issue, index) => <rect key={index} data-issue={issue.code} {...boxProps(issue.area, 4)}>
        <title>{`${issue.code === "overlap" ? "겹침" : "배선 실패"}: ${issue.targets.map(target => target.id).join(", ")}`}</title>
      </rect>)}
    </g>
  </>, [layout, symbols, texts]);
  const wireHits = React.useMemo(() => layout.segments.map((segment, index) =>
    <path key={index} data-segment={index} data-terminals={segment.terminals.join(" ")} data-net={segment.netId}
      data-selected={selectedWires.has(segment) || undefined} d={wirePath(segment, layout.jumps)}
      pointerEvents="stroke" style={{ cursor: "pointer" }} />), [layout, selectedWires]);
  const pinHits = React.useMemo(() => Object.entries(layout.pins).map(([id, pin]) =>
    <circle key={id} data-pin={id} cx={pin.at[0]} cy={pin.at[1]} r={7}
      fill={id === pendingPin ? ACCENT : "transparent"} fillOpacity={id === pendingPin ? 0.35 : 1}
      stroke={id === pendingPin ? ACCENT : "none"} strokeWidth={1.5} style={{ cursor: "crosshair" }}>
      <title>{id}</title>
    </circle>), [layout.pins, pendingPin]);
  return <svg ref={svgRef} role="group" aria-label="회로도" data-revision={layout.revision}
    viewBox={`${view.x} ${view.y} ${view.width} ${view.height}`} width={view.width * zoom} height={view.height * zoom}
    // The browser draws the focus ring of a net label for the light scheme, like the paper under it.
    style={{ display: "block", background: PAPER, colorScheme: "light", touchAction: "none", userSelect: "none" }}
    onPointerDownCapture={onPointerStart} onPointerDown={onBackgroundDown} onPointerMove={onPointerMove}
    onPointerUp={onPointerUp} onPointerCancel={onPointerCancel} onClick={onClick}>
    <defs>
      <pattern id={gridId} width={32} height={32} patternUnits="userSpaceOnUse" x={0} y={0}>
        <circle cx={0} cy={0} r={1} fill="var(--id-color-border)" />
      </pattern>
    </defs>
    <rect {...boxProps({ min: [view.x, view.y], max: [view.x + view.width, view.y + view.height] })}
      fill={showGrid ? `url(#${gridId})` : PAPER} data-background="" />

    {yielding?.length > 0 && layout.segments.filter(s => yielding.includes(s.netId)).map((s, i) =>
      <path key={i} data-yield-net={s.netId} d={wirePath(s, layout.jumps)} stroke={WARNING}
        strokeWidth={9} strokeOpacity={0.55} strokeDasharray="12 6" fill="none" pointerEvents="none" />)}
    {selectedNet && layout.segments.filter(s => s.netId === selectedNet).map((s, i) =>
      <path key={i} data-route-net={selectedNet} d={wirePath(s, layout.jumps)} stroke={ACCENT}
        strokeWidth={8} strokeOpacity={contextNet ? 0.45 : 0.22} fill="none" strokeLinecap="round" pointerEvents="none" />)}
    {hovered && !selectedWires.has(hovered) && <path d={wirePath(hovered, layout.jumps)}
      stroke={ACCENT} strokeWidth={8} strokeOpacity={0.35} fill="none" strokeLinecap="round" pointerEvents="none" />}
    {[...selectedWires].map((segment, index) => <path key={index} d={wirePath(segment, layout.jumps)}
      stroke={ACCENT} strokeWidth={8} strokeOpacity={0.9} fill="none" strokeLinecap="round" pointerEvents="none" />)}
    {labelPeers && layout.symbols.filter(symbol => labelPeers.has(symbol.id)).map(symbol =>
      <rect key={symbol.id} data-label-peer={symbol.id} {...boxProps(symbol.bounds, 4)}
        rx={3} fill={LABEL_PEER} fillOpacity={0.3} stroke={LABEL_PEER} strokeOpacity={1} strokeWidth={2} pointerEvents="none" />)}
    {layout.symbols.filter(symbol => selectedIds.includes(symbol.id)).map(symbol =>
      <rect key={symbol.id} {...boxProps(symbol.bounds, 6)} fill={ACCENT} fillOpacity={0.05}
        stroke={ACCENT} strokeWidth={1.5} strokeDasharray="4 3" pointerEvents="none" />)}
    {diagnosticParts && layout.symbols.filter(symbol => diagnosticParts.includes(symbol.id)).map(symbol =>
      <rect key={symbol.id} data-diagnostic-part={symbol.id} {...boxProps(symbol.bounds, 2)}
        rx={4} fill="none" stroke={WARNING} strokeWidth={2} pointerEvents="none" />)}
    {aimedWires.map((d, index) => <path key={index} d={d} data-aimed={joined ? "joined" : "current"}
      stroke={aimInk} strokeWidth={8} strokeOpacity={0.45} fill="none" strokeLinecap="round" pointerEvents="none" />)}

    {layout.symbols.filter(symbol => recordingHover === symbol.id || recordingMarks.get(symbol.id)?.highlighted).map(symbol =>
      <rect key={symbol.id} data-recording-highlight={symbol.id} {...boxProps(symbol.bounds, 5)}
        rx={6} fill={ACCENT} fillOpacity={0.12} stroke={ACCENT} strokeOpacity={0.5} pointerEvents="none" />)}
    {limitedIds?.size > 0 && layout.symbols.filter(symbol => limitedIds.has(symbol.id)).map(symbol => {
      const outline = symbol.strokes.find(({ kind, points }) => kind === "polyline" && points.length > 3 && join([points[0]]) === join([points.at(-1)]));
      return outline && <g key={symbol.id} data-limited-part={symbol.id} transform={symbolTransform(symbol)} pointerEvents="none">
        <polygon points={join(outline.points)} fill={LIMITED_FALLBACK} style={{ fill: LIMITED }} />
      </g>;
    })}
    {ink}
    {variableBlock && layout.symbols.filter(symbol => symbol.id === variableBlock).map(symbol =>
      <g key={symbol.id} data-variable-block={symbol.id} transform={symbolTransform(symbol)} pointerEvents="none">
        <polygon points={join(symbol.strokes[0].points)} fill={ACCENT} fillOpacity={0.07} stroke={ACCENT} strokeWidth={3} />
      </g>)}

    {marked.map(symbol => <RecordingBadge key={symbol.id} symbol={symbol} tag={recordingMarks.get(symbol.id).tag} />)}
    {tuningId && layout.symbols.filter(s => s.id === tuningId).map(symbol => {
      const box = boxProps(symbol.bounds, 9);
      for (const label of layout.labels) {
        if (label.partId !== tuningId || !shown(label)) continue;
        const extra = Math.max(0, box.y - label.bounds.min[1] + 3);
        box.y -= extra;
        box.height += extra;
      }
      // Keep the badge legible on white schematic paper in either theme.
      const color = `color-mix(in srgb, var(--id-color-accent-blue) 68%, ${INK})`;
      return <g pointerEvents="none" key={tuningId} data-tuning={tuningId}>
        <rect {...box} rx={5} stroke={color} strokeWidth={3} fill="none" />
        <g transform={`translate(${box.x + box.width / 2} ${box.y + box.height + 1})`}>
          <rect x={-28} width={56} height={18} rx={4} fill={color} />
          <text y={13} textAnchor="middle" style={SANS} fontSize={12} fontWeight={500} fill={PAPER}>튜닝 중</text>
        </g>
      </g>;
    })}
    {/* What the help of a part must not cover: its symbol and every label shown for it. */}
    {helpId && layout.symbols.filter(symbol => symbol.id === helpId).map(symbol =>
      <rect key={helpId} ref={helpRef} fill="none" pointerEvents="none"
        {...boxProps(drawnBounds(symbol, layout.labels.filter(label => label.partId === helpId && shown(label))))} />)}
    {acMarkers && <AcMarkers {...acMarkers} layout={layout} zoom={zoom} />}
    {/* Hit targets, drawn transparent above the ink. */}
    <g fill="none" stroke="transparent" strokeWidth={12} onPointerDown={onSegmentDown}>
      {wireHits}
    </g>
    <g fill="transparent">
      {layout.symbols.map(symbol => <rect key={symbol.id} data-part={symbol.id} data-selected={selectedIds.includes(symbol.id) || undefined}
        data-center={symbol.center.join(" ")} {...boxProps(symbol.bounds)}
        style={{ cursor: "move" }} onPointerDown={event => onSymbolDown(symbol.id, event)}
        tabIndex={onEditLabel && tagNames.has(symbol.id) ? 0 : undefined}
        role={onEditLabel && tagNames.has(symbol.id) ? "button" : undefined}
        aria-label={onEditLabel && tagNames.has(symbol.id)
          ? `${tagNames.get(symbol.id)} 이름 변경: ${layout.labels.find(label => label.partId === symbol.id)?.text}` : undefined}
        onKeyDown={onEditLabel && tagNames.has(symbol.id) ? event => {
          if (event.key !== "Enter" && event.key !== " ") return;
          event.preventDefault();
          event.stopPropagation();
          if (!event.repeat) onEditLabel(symbol.id, event.currentTarget);
        } : undefined}>
        {unpairedLabels.has(symbol.id) && <title>같은 이름의 라벨 없음</title>}
      </rect>)}
    </g>
    {/* Keep the original pointer target mounted while ContextMenu opens on a handle. */}
    <g stroke={ACCENT} strokeWidth={1.5 / zoom} visibility={contextNet ? "hidden" : undefined}>
      {handles.map(({ at: [x, y], segment, axis }, i) => segment
        ? <rect key={i} data-handle="segment" x={x - 4 / zoom} y={y - 4 / zoom} width={8 / zoom} height={8 / zoom}
          fill={PAPER} pointerEvents="visibleFill" style={{ cursor: axis ? "ns-resize" : "ew-resize" }} onPointerDown={onSegmentDown} />
        : <circle key={i} data-handle="junction" cx={x} cy={y} r={7 / zoom} fill="transparent" pointerEvents="visibleFill"
          style={{ cursor: "move" }} onPointerDown={onSegmentDown} />)}
    </g>
    <g onPointerDown={event => onPinDown(event.target.dataset.pin, event)}>
      {pinHits}
    </g>

    {preview?.handle && <RouteGuides op={preview.ops[0]} view={view} zoom={zoom} blocked={blocked} />}
    {cross && <path data-rejection={cross.join(" ")} transform={`translate(${cross.join(" ")}) scale(${1 / zoom})`}
      pointerEvents="none" stroke={WARNING} strokeWidth={2.5} d="M-6 -6L6 6M-6 6L6 -6" />}
    {moving.length > 0 && <g transform={`translate(${preview.dx} ${preview.dy})`} opacity={0.55} pointerEvents="none"
      stroke={blocked ? WARNING : ACCENT} strokeWidth={LINE} fill="none">
      {moving.map(symbol => <g key={symbol.id}>
        {!blocked && <g transform={symbolTransform(symbol)}>{symbol.strokes.map((stroke, index) => <Stroke key={index} stroke={stroke} />)}</g>}
        <rect {...boxProps(symbol.bounds, 6)} strokeWidth={blocked ? 2 : 1} strokeDasharray="4 3" />
      </g>)}
    </g>}
    {/* The dragged library part shows the symbol the core will place, at the drop grid point. */}
    {ghost && (ghost.symbol ? <g pointerEvents="none" stroke={ACCENT} fill="none" opacity={0.55}
      transform={`translate(${ghost.at[0]} ${ghost.at[1]})`} data-ghost="">
      <g strokeWidth={LINE}>{ghost.symbol.strokes.map((stroke, index) => <Stroke key={index} stroke={stroke} />)}</g>
      <rect {...boxProps(ghost.symbol.bounds, 6)} strokeWidth={1} strokeDasharray="4 3" />
    </g> : <g pointerEvents="none" stroke={ACCENT} fill="none" strokeDasharray="4 3" data-ghost="">
      <rect x={ghost.at[0] - 32} y={ghost.at[1] - 32} width={64} height={64} />
      <text x={ghost.at[0]} y={ghost.at[1]} textAnchor="middle" dominantBaseline="central" stroke="none"
        fill={ACCENT} fontSize={13} style={SANS}>{ghost.label}</text>
    </g>)}
    {suggestion && <g pointerEvents="none" stroke={ACCENT} fill="none">
      <line x1={suggestion.from[0]} y1={suggestion.from[1]} x2={suggestion.to[0]} y2={suggestion.to[1]}
        strokeWidth={2} strokeDasharray="5 4" />
      <circle cx={suggestion.from[0]} cy={suggestion.from[1]} r={7} strokeWidth={2} />
      <circle cx={suggestion.to[0]} cy={suggestion.to[1]} r={7} strokeWidth={2} />
    </g>}
    {wiring && <g pointerEvents="none" stroke={aimInk} fill="none" strokeWidth={2} data-wiring={aimed?.ambiguous ? "ambiguous" : verdict ?? (aimed ? "checking" : "free")}>
      {!joined && <polyline points={join([wiring.source.at, ...wiring.viaGrid.map(p => p.map(n => n * GRID)), wiring.end])} strokeDasharray="5 4" />}
      {!joined && wiring.viaGrid.map(([x, y], i) => <rect key={i} data-bend="" x={x * GRID - 3} y={y * GRID - 3} width={6} height={6} fill={PAPER} />)}
      <circle cx={wiring.source.at[0]} cy={wiring.source.at[1]} r={4} fill={ACCENT} stroke="none" />
      {aimed && <circle cx={aimed.at[0]} cy={aimed.at[1]} r={9} fill={aimInk} fillOpacity={0.2} />}
      {joined?.junctions.map(([x, y], index) => <circle key={index} cx={x} cy={y} r={5} fill={ACCENT} stroke="none" data-joined-junction="" />)}
      {!cross && (verdict === "refused" || aimed?.ambiguous) && <path d={`M${aimed.at[0] - 5} ${aimed.at[1] - 5}l10 10m0 -10l-10 10`} />}
    </g>}
    {marquee && <rect {...boxProps(marquee)} data-marquee="" fill={ACCENT} fillOpacity={0.08}
      stroke={ACCENT} strokeWidth={1.5} strokeDasharray="4 3" pointerEvents="none" />}
  </svg>;
}

/** Union of symbols, labels and wires in scene units, or null for an empty sheet. */
export function contentBounds(layout) {
  let box = null;
  const extend = ({ min, max }) => {
    box = box ? {
      min: [Math.min(box.min[0], min[0]), Math.min(box.min[1], min[1])],
      max: [Math.max(box.max[0], max[0]), Math.max(box.max[1], max[1])],
    } : { min, max };
  };
  layout.symbols.forEach(symbol => extend(symbol.bounds));
  layout.labels.forEach(label => extend(label.bounds));
  layout.segments.forEach(segment => [segment.from, segment.to].forEach(at => extend({ min: at, max: at })));
  return box;
}

/**
 * Scene rectangle covering the drawing plus a margin, never smaller than the
 * default sheet or than the pane at the current zoom (so any point can be centered).
 */
export function sheetView(layout, [paneWidth, paneHeight] = [0, 0]) {
  const grid = 32;
  let [x0, y0, x1, y1] = [-3 * grid, -3 * grid, 30 * grid, 18 * grid];
  const extend = ({ min, max }) => {
    x0 = Math.min(x0, min[0] - 4 * grid); y0 = Math.min(y0, min[1] - 4 * grid);
    x1 = Math.max(x1, max[0] + 4 * grid); y1 = Math.max(y1, max[1] + 4 * grid);
  };
  layout.symbols.forEach(symbol => extend(symbol.bounds));
  layout.labels.forEach(label => extend(label.bounds));
  layout.segments.forEach(segment => [segment.from, segment.to].forEach(at => extend({ min: at, max: at })));
  // Pad by a full pane on each side so fitting and wheel zoom can center any point.
  x0 -= paneWidth; x1 += paneWidth; y0 -= paneHeight; y1 += paneHeight;
  const snap = value => Math.floor(value / grid) * grid;
  return { x: snap(x0), y: snap(y0), width: snap(x1) - snap(x0) + grid, height: snap(y1) - snap(y0) + grid };
}
