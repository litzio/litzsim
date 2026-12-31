import React from "react";
import { acDrawing } from "./ac-drawing.js";

const ink = {
  site: "var(--id-color-accent-plum-paper)", output: "var(--id-color-accent-blue-paper)",
  reference: "var(--id-color-success-paper, var(--id-color-highlight-green-paper))", held: "var(--id-color-warning-paper)",
};

const glow = "var(--id-color-accent-blue-paper)";
const deep = key => "color-mix(in srgb, " + ink[key] + " 73%, black)";

export function AcMarkers({ layout, trail, selection, zoom, pick, targetPin, preview, width }) {
  const { legs, items, block } = acDrawing(layout, { trail, selection, targetPin, width }, zoom);
  const bounds = block?.bounds;
  return <g pointerEvents="none" data-ac-flow={selection.selected.kind} data-preview={preview || undefined}>
    {legs.map(({ points, arrows }, i) => <g key={i}>
      <polyline points={points.join(" ")} stroke={glow} strokeWidth={Math.max(8, 7 / zoom)} strokeLinejoin="round" opacity=".24" fill="none" />
      {arrows && points.slice(1).map(([x,y], j) => {
        const [a,b] = points[j], angle = Math.atan2(y-b, x-a) * 180 / Math.PI;
        if (Math.hypot(x-a, y-b) * zoom < 20) return null;
        return <path key={j} d="M-4 -5L6 0L-4 5Z" fill={deep("output")}
          transform={`translate(${(a+x)/2} ${(b+y)/2}) rotate(${angle}) scale(${1/zoom})`} />;
      })}
    </g>)}
    {bounds && <rect x={bounds.min[0]-4} y={bounds.min[1]-4} width={bounds.max[0]-bounds.min[0]+8} height={bounds.max[1]-bounds.min[1]+8}
      rx={5} stroke={deep("site")} strokeWidth={2/zoom} fill="none" />}
    <g transform={`scale(${1 / zoom})`}>
      {items.map(({ key, title, note, w, x, y, at, bend, end }) => {
        const color = deep(key), clickable = pick && (key === "output" || key === "reference");
        const start = key === "site" && bounds ? [at[0], (y < at[1] ? bounds.min[1]-4 : bounds.max[1]+4)*zoom] : at;
        return <g key={key} data-ac-marker={key} stroke={color} strokeWidth={1.4}>
          <path d={"M" + [start, ...(bend ?? []), end].join("L")} fill="none" />
          {key !== "site" ? <circle cx={at[0]} cy={at[1]} r={4} stroke="white" fill={color} />
            : !block && <g transform={`translate(${at})`}><circle r={7} fill="white" /><path d="M-5 0 Q-2 -5 0 0 T5 0" fill="none" /></g>}
          <g transform={`translate(${x} ${y})`} strokeWidth={1} pointerEvents={clickable ? "all" : "none"}
            style={{ cursor: clickable ? "pointer" : undefined, fontFamily: "var(--font-family-sans)" }}
            onPointerDown={e => e.stopPropagation()} onClick={clickable ? () => pick(key) : undefined}>
            <rect x={-w/2} y={-18} width={w} height={36} rx={5} fill={`color-mix(in srgb, ${color} 7%, white)`} />
            <g stroke="none" fill={color} textAnchor="middle">
              <text y={-3} fontWeight={700} fontSize={12.5}>{title}</text>
              <text y={12} fontSize={11} textLength={note.length < 6 ? undefined : w - 12} lengthAdjust="spacingAndGlyphs">{note}</text>
            </g>
          </g>
        </g>;
      })}
    </g>
  </g>;
}
