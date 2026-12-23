// Draws a circuit as SVG from the core's `litzsim layout FILE --json` output.
// Geometry comes from the core only; wires use the same pieces the editor draws (plugin/rules.js).
import { wirePath } from "../../plugin/rules.js";

const round = value => Math.round(value * 100) / 100;
const join = points => points.map(([x, y]) => `${round(x)},${round(y)}`).join(" ");
const escape = text => String(text).replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

function stroke(item) {
  switch (item.kind) {
    case "polyline": return `<polyline points="${join(item.points)}"${item.width ? ` stroke-width="${item.width}"` : ""}/>`;
    case "filledTriangle": return `<polygon class="f" points="${join(item.points)}"/>`;
    case "circle": return `<circle${item.filled ? ' class="f"' : ""} cx="${item.center[0]}" cy="${item.center[1]}" r="${item.radius}"/>`;
    case "upperArc": {
      const [[x, y], [rx, ry]] = [item.center, item.radii];
      return `<path d="M${x - rx} ${y}A${rx} ${ry} 0 0 1 ${x + rx} ${y}"/>`;
    }
    case "cubic": {
      const [a, b, c, d] = item.points;
      return `<path d="M${a.join(" ")}C${b.join(" ")} ${c.join(" ")} ${d.join(" ")}"${item.round ? ' stroke-linecap="round"' : ""}/>`;
    }
    default: throw new Error(`Unknown stroke kind: ${item.kind}`);
  }
}

function transform(symbol) {
  const sx = symbol.mirror === "horizontal" ? -1 : 1;
  const sy = symbol.mirror === "vertical" ? -1 : 1;
  const parts = [`translate(${symbol.center[0]} ${symbol.center[1]})`];
  if (sx !== 1 || sy !== 1) parts.push(`scale(${sx} ${sy})`);
  if (symbol.rotation) parts.push(`rotate(${symbol.rotation})`);
  return parts.join(" ");
}

/**
 * `order` (0..1) on every drawn element is its left-to-right position, so the page can stagger
 * a drawing animation without measuring anything.
 */
export function schematicSvg(layout, { title, labels = true, pad = 24 } = {}) {
  const boxes = [
    ...layout.symbols.map(symbol => symbol.bounds),
    ...(labels ? layout.labels.map(label => label.bounds) : []),
    ...layout.segments.map(segment => ({
      min: [Math.min(segment.from[0], segment.to[0]), Math.min(segment.from[1], segment.to[1])],
      max: [Math.max(segment.from[0], segment.to[0]), Math.max(segment.from[1], segment.to[1])],
    })),
  ];
  const left = Math.min(...boxes.map(box => box.min[0])) - pad;
  const top = Math.min(...boxes.map(box => box.min[1])) - pad;
  const right = Math.max(...boxes.map(box => box.max[0])) + pad;
  const bottom = Math.max(...boxes.map(box => box.max[1])) + pad;
  const width = right - left;
  const order = x => ` style="--o:${Math.max(0, Math.min(1, (x - left) / width)).toFixed(3)}"`;
  const signal = new Set(layout.signalNets);

  const wires = layout.segments.map(segment =>
    `<path class="${signal.has(segment.netId) ? "s" : "w"}" pathLength="1"${order(Math.min(segment.from[0], segment.to[0]))} d="${wirePath(segment, layout.jumps)}"/>`);
  const dots = layout.junctions.map(junction =>
    `<circle class="${signal.has(junction.netId) ? "ds" : "d"}"${order(junction.at[0])} cx="${junction.at[0]}" cy="${junction.at[1]}" r="3.5"/>`);
  const symbols = layout.symbols.map(symbol => {
    const arrow = symbol.currentArrow
      ? `<line x1="${symbol.currentArrow.from[0]}" y1="${symbol.currentArrow.from[1]}" x2="${symbol.currentArrow.to[0]}" y2="${symbol.currentArrow.to[1]}"/>`
        + `<polyline points="${join([symbol.currentArrow.head[0], symbol.currentArrow.to, symbol.currentArrow.head[1]])}"/>`
      : "";
    const mark = symbol.meterMark
      ? `<text class="m" x="${symbol.meterMark.at[0]}" y="${symbol.meterMark.at[1]}">${escape(symbol.meterMark.text)}</text>` : "";
    return `<g class="p" data-part="${escape(symbol.id)}"${order(symbol.bounds.min[0])}><g transform="${transform(symbol)}">${symbol.strokes.map(stroke).join("")}</g>${arrow}${mark}</g>`;
  });
  const texts = labels ? layout.labels.map(label => {
    const { min, max } = label.bounds;
    const [x, y] = [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2];
    const { fontSize, fontWeight } = label.metrics;
    const turn = label.rotation ? ` transform="rotate(${label.rotation} ${x} ${y})"` : "";
    return `<text class="l ${label.kind}"${order(min[0])} x="${round(x)}" y="${round(y)}" font-size="${fontSize}"${fontWeight === 400 ? "" : ` font-weight="${fontWeight}"`}${turn}>${escape(label.text)}</text>`;
  }) : [];

  // Colors default to a mid tone that reads on light and dark pages when the file is shown as
  // an image. Inlined into the page, the page's stylesheet overrides these classes.
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${left} ${top} ${width} ${bottom - top}" width="${width}" height="${bottom - top}" role="img" fill="none" stroke="#7d8794" stroke-width="2" stroke-linecap="square" stroke-linejoin="miter">
<title>${escape(title ?? "")}</title>
<style>.s{stroke:#4d8dff;stroke-width:1.5}.d,.f{fill:#7d8794;stroke:none}.ds{fill:#4d8dff;stroke:none}.f{stroke:#7d8794}text{fill:#7d8794;stroke:none;font-family:"Pretendard Variable",Pretendard,"Segoe UI",sans-serif;text-anchor:middle;dominant-baseline:central}.m{font-size:14px}</style>
<g class="wires">${wires.join("")}</g>
<g class="dots">${dots.join("")}</g>
<g class="parts">${symbols.join("")}</g>
<g class="labels">${texts.join("")}</g>
</svg>
`;
}
