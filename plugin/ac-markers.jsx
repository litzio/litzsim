import React from "react";
import { pinOwner, signalName, siteName } from "./ac-sweep.js";

const ink = {
  site: "var(--id-color-accent-plum-paper)", output: "var(--id-color-accent-blue-paper)",
  reference: "var(--id-color-success-paper, var(--id-color-highlight-green-paper))", held: "var(--id-color-warning-paper)",
};
const labels = { site: "+∿ 교란", output: "출력", reference: "기준", held: "지령 고정" };
const between = (x, a, b) => x >= Math.min(a, b) && x <= Math.max(a, b);

// Keep badge size in screen pixels, even on a large sheet fitted into a split tab.
export function badge(at, width, z, obstacles, bounds, solid) {
  const w = width / z, h = 24 / z;
  let best, score = Infinity;
  for (let r = 30; r <= 160; r += 10) {
    for (const dx of [0, 1, -1, 2, -2]) for (const dy of [1, -1, 0]) {
      if (!dx && !dy) continue;
      const x = at[0] + (dx * r + Math.sign(dx) * width / 2) / z;
      const y = at[1] + dy * r / z;
      const min = [x - w / 2, y - h / 2], max = [x + w / 2, y + h / 2];
      if (min.some((n, i) => n < bounds.min[i] || max[i] > bounds.max[i])) continue;
      if (obstacles.some(b => min.every((n, i) => n < b.max[i] + 4 / z && max[i] > b.min[i] - 4 / z))) continue;
      // Prefer a leader that does not run through a symbol or another badge.
      const blocked = solid.some(b => {
        if (at.every((n, i) => n >= b.min[i] && n <= b.max[i])) return false;
        for (let t = .1; t < 1; t += .1) {
          if ([x, y].every((v, i) => {
            const p = at[i] + (v - at[i]) * t;
            return p >= b.min[i] && p <= b.max[i];
          })) return true;
        }
        return false;
      });
      const distance = Math.hypot(at[0] - x, at[1] - y) + (blocked ? 80 / z : 0);
      if (distance < score) { best = { x, y, min, max }; score = distance; }
    }
    if (score <= r / z) break;
  }
  if (best) { obstacles.push(best); solid.push(best); }
  return best;
}

export function AcMarkers({ layout, trail, selection, zoom, pick, targetPin }) {
  const { site, signals, selected, heldCommand } = selection;
  const prefix = trail.map(t => t.id + "/").join("");
  const local = path => path?.startsWith(prefix) ? path.slice(prefix.length) : undefined;
  const symbol = id => layout.symbols.find(s => s.id === local(id));
  const pin = id => layout.pins[local(id)];
  const anchor = (id, fraction) => {
    const p = pin(id);
    if (!p) {
      const parent = local(pinOwner(id))?.split("/")[0];
      return layout.symbols.find(s => s.id === parent)?.center;
    }
    const seg = layout.segments.find(s => s.netId === p.netId && p.at.every((v, i) => between(v, s.from[i], s.to[i])));
    if (!seg || !fraction) return p.at;
    return p.at.map((v, i) => v + ((seg.from[i] === v ? seg.to[i] : seg.from[i]) - v) * fraction);
  };
  const obstacles = [...layout.symbols, ...layout.labels].map(s => s.bounds);
  const solid = [...obstacles];
  for (const { from, to } of layout.segments) obstacles.push({
    min: from.map((n, i) => Math.min(n, to[i])), max: from.map((n, i) => Math.max(n, to[i])),
  });
  const bounds = { min: [0, 1].map(i => Math.min(...obstacles.map(b => b.min[i])) - 44 / zoom),
    max: [0, 1].map(i => Math.max(...obstacles.map(b => b.max[i])) + 44 / zoom) };
  const target = symbol(site.reused);
  const points = { site: target ? [target.center[0], target.bounds.max[1]] : anchor(site.to.includes(targetPin) ? targetPin : site.from, .55) ?? anchor(site.to[0], .55) };
  for (const key of ["output", "reference"]) {
    const s = signals[selected[key]];
    if (s) points[key] = anchor(s.pin, s.returnPin ? 0 : s.pin === site.from ? .16 : .24);
  }
  if (heldCommand) points.held = anchor(heldCommand.from, .5) ?? anchor(heldCommand.to[0], .5);
  const nets = new Set([site.from, ...site.to].map(id => pin(id)?.netId).filter(Boolean));
  return <g pointerEvents="none">
    {layout.symbols.filter(s => s.type === "label" && nets.has(layout.pins[s.id + ".p"]?.netId)).map(({ id, bounds: b }) =>
      <rect key={id} x={b.min[0] - 4} y={b.min[1] - 4} width={b.max[0] - b.min[0] + 8} height={b.max[1] - b.min[1] + 8}
        rx={5} stroke={ink.site} strokeDasharray="5 3" fill="none" vectorEffect="non-scaling-stroke" />)}
    {Object.entries(points).map(([key, at]) => {
      if (!at) return null;
      const width = key === "site" || key === "held" ? 74 : 44;
      const box = badge(at, width, zoom, obstacles, bounds, solid);
      const color = "color-mix(in srgb, " + ink[key] + " 73%, black)";
      const clickable = pick && (key === "output" || key === "reference");
      return <g key={key} data-ac-marker={key} stroke={color} strokeWidth={1.3 / zoom}>
        {box && <line x1={at[0]} y1={at[1]} x2={box.x} y2={box.y} />}
        <circle cx={at[0]} cy={at[1]} r={3.7 / zoom} stroke="white" fill={color} />
        {box && <g transform={`translate(${box.x} ${box.y}) scale(${1 / zoom})`} strokeWidth={1}
          pointerEvents={clickable ? "all" : "none"} style={{ cursor: clickable ? "pointer" : undefined }}
          onPointerDown={e => e.stopPropagation()} onClick={clickable ? () => pick(key) : undefined}>
          <title>{key === "site" ? siteName(site) : key === "held" ? siteName(heldCommand) : signalName(selection, selected[key])}</title>
          <rect x={-width / 2} y={-12} width={width} height={24} rx={4} fill={`color-mix(in srgb, ${color} 7%, white)`} />
          <text y={4} fontSize={12} fontWeight={600} textAnchor="middle" stroke="none" fill={color}>{labels[key]}</text>
        </g>}
      </g>;
    })}
  </g>;
}
