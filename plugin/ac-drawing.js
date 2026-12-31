import { pinOwner, signalName } from "./ac-sweep.js";

const axes = [0, 1];
const same = (a, b) => a.every((v, i) => v === b[i]);
const distance = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
const on = (p, { from, to }) => axes.every(i => p[i] >= Math.min(from[i], to[i]) && p[i] <= Math.max(from[i], to[i]));

// Only walk the drawn net of a terminal pair supplied by the core. Split
// at endpoints on a shared trunk, never at an independent crossing.
export function wireRoute(layout, a, b) {
  const start = layout.pins[a], end = layout.pins[b];
  if (!start?.netId || start.netId !== end?.netId) return [];
  const wires = layout.segments.filter(w => w.netId === start.netId);
  const points = [end.at, ...wires.flatMap(w => [w.from, w.to])];
  const queue = [[start.at]], seen = new Set([String(start.at)]);
  for (const path of queue) {
    const at = path.at(-1);
    if (same(at, end.at)) return path;
    for (const wire of wires) if (on(at, wire)) {
      for (const p of points) if (!seen.has(String(p)) && on(p, wire)) {
        seen.add(String(p));
        queue.push([...path, p]);
      }
    }
  }
  return [];
}

function along(points, fraction) {
  const lengths = points.slice(1).map((p, i) => distance(p, points[i]));
  let left = fraction * lengths.reduce((a, b) => a + b, 0);
  for (const [i, length] of lengths.entries()) {
    if (length && left <= length) return points[i].map((v, k) => v + (points[i + 1][k] - v) * left / length);
    left -= length;
  }
  return points.at(-1);
}

const titles = { site: "AC 주입", output: "분자", reference: "분모", held: "지령 고정" };
const wide = text => [...text].reduce((n, c) => n + (/[가-힣]/.test(c) ? 11 : /[A-Z_]/.test(c) ? 8 : 6), 12);
const box = (x, y, w, h) => ({ min: [x - w / 2, y - h / 2], max: [x + w / 2, y + h / 2] });
const intersects = (a, b, gap) => axes.every(i => a.min[i] < b.max[i] + gap && a.max[i] > b.min[i] - gap);

// Work in screen pixels. Score the entire row, including each leader,
// against symbol and caption bounds (also the sampling position label).
function place(items, center, solid, wires, window) {
  const width = items.reduce((n, item) => n + item.w + 5, -5);
  let best, score = Infinity;
  for (let r = 38; r <= 270 && r < score; r += 10) {
    for (const sign of [1, -1]) for (const shift of [0, .25, -.25, .5, -.5, 1, -1]) {
      const x = Math.max(window[0] + width / 2, Math.min(window[1] - width / 2, center[0] + shift * width));
      const y = center[1] + sign * r;
      const bounds = box(x, y, width, 36);
      let cost = r + Math.abs(x - center[0]) + (items.length > 1 && sign < 0 ? 70 : 0)
        + (solid.some(b => intersects(bounds, b, 4)) ? 1000 : 0)
        + (wires.some(b => intersects(bounds, b, 3)) ? 160 : 0);
      if (cost >= score) continue;
      let left = bounds.min[0];
      const row = items.map(({ at, w }) => {
        const x = left + w / 2;
        left += w + 5;
        const end = [Math.max(x - w / 2 + 7, Math.min(x + w / 2 - 7, at[0])), y - sign * 18];
        const blocked = (start, finish) => solid.some(b => {
          if (intersects(box(...at, 1, 1), b, 0)) return false;
          let lo = 0, hi = 1;
          for (const k of axes) {
            const d = finish[k] - start[k];
            if (!d) {
              if (start[k] < b.min[k] - 2 || start[k] > b.max[k] + 2) return false;
            } else {
              const a = (b.min[k] - 2 - start[k]) / d, c = (b.max[k] + 2 - start[k]) / d;
              lo = Math.max(lo, Math.min(a, c));
              hi = Math.min(hi, Math.max(a, c));
            }
          }
          return lo <= hi;
        });
        let bend;
        if (blocked(at, end)) {
          // Leave the short injection wire through the gap beside the
          // sampler caption before fanning out to the badge.
          const reach = Math.min(54, r - 24);
          bend = [0, 4, -4, 7, -7, 9, -9, 12, -12].map(dx => [
            [at[0] + dx, at[1] + sign * Math.min(10, reach)],
            [at[0] + dx, at[1] + sign * reach],
          ]).find(([a, b]) => !blocked(at, a) && !blocked(a, b) && !blocked(b, end));
          if (!bend) cost += 100;
        }
        return { x, y, bend, end, bounds: box(x, y, w, 36) };
      });
      if (cost < score) { best = row; score = cost; }
    }
  }
  items.forEach((item, i) => { Object.assign(item, best[i]); solid.push(item.bounds); });
}

export function acDrawing(layout, { trail, selection, targetPin, width = Infinity }, zoom) {
  const { site, signals, selected, heldCommand } = selection;
  const prefix = trail.map(t => t.id + "/").join("");
  const local = id => id?.startsWith(prefix) ? id.slice(prefix.length) : null;
  const pins = layout.pins;
  const symbol = id => layout.symbols.find(s => s.id === id);
  const anchor = id => {
    const key = local(id);
    return pins[key]?.at ?? symbol(key?.split("/")[0])?.center;
  };
  const path = selection.paths?.[selected.kind];
  const legs = [];
  for (const [i, pair] of (path?.segments ?? []).entries()) {
    const points = wireRoute(layout, ...pair.map(local));
    if (points.length > 1) legs.push({ points, arrows: (path.complete || i < path.segments.length - 1)
      && !(i === 0 && selected.loopGain && !site.reused) });
  }
  const block = symbol(local(site.reused));
  const input = local(site.to.includes(targetPin) ? targetPin : site.to[0]);
  const feedTo = block ? block.id + ".in" : input;
  const from = local(site.from);
  // The receiving side of a split label is where the injection is drawn.
  const label = layout.symbols.find(s => s.type === "label" && pins[s.id + ".p"]?.netId === pins[feedTo]?.netId);
  const feed = wireRoute(layout, pins[from]?.netId === pins[feedTo]?.netId ? from : label?.id + ".p", feedTo);
  const point = block?.center ?? along(feed, .5) ?? anchor(site.to[0]) ?? anchor(site.from);
  const scales = p => p.map(v => v * zoom);
  const items = [];
  function add(key, at, note) {
    if (at) items.push({ key, title: titles[key], note, at: scales(at), w: Math.max(70, wide(note)) });
  }
  add("site", point, site.reused ?? "측정할 때만");
  for (const role of ["output", "reference"]) {
    const channel = selected[role], s = signals[channel];
    if (!s) continue;
    let at = anchor(s.pin);
    if (s.kind === "before") at = along(feed, block ? .5 : .24) ?? at;
    else if (s.kind === "after") at = (block ? along(wireRoute(layout, block.id + ".out", input), .5) : along(feed, .76)) ?? at;
    else if (s.kind === "current") at = symbol(local(pinOwner(s.pin)))?.center ?? at;
    else if (!s.returnPin && pins[local(s.pin)]) {
      const wire = layout.segments.find(w => w.netId === pins[local(s.pin)].netId && on(at, w));
      if (wire) at = along([at, same(at, wire.from) ? wire.to : wire.from], .35);
    }
    add(role, at ?? point, signalName(selection, channel));
  }
  if (heldCommand) add("held", along(wireRoute(layout, local(heldCommand.from), local(heldCommand.to[0])), .5)
    ?? anchor(heldCommand.from) ?? anchor(heldCommand.to[0]) ?? point, "정상상태 값 유지");
  const solid = [...layout.symbols, ...layout.labels].map(({ bounds }) => ({ min: scales(bounds.min), max: scales(bounds.max) }));
  const wires = layout.segments.map(({ from, to }) => ({
    min: scales(axes.map(i => Math.min(from[i], to[i]))), max: scales(axes.map(i => Math.max(from[i], to[i]))),
  }));
  const row = items.filter(b => b.key !== "held" && selected.loopGain);
  const left = Math.min(...items.map(b => b.at[0])), right = Math.max(...items.map(b => b.at[0]));
  const span = Math.max(width - 16, right - left);
  const middle = point && row.length ? scales(point)[0] : (left + right) / 2;
  const start = Math.min(left, Math.max(right - span, middle - span / 2));
  const window = Number.isFinite(span) ? [start, start + span] : [-Infinity, Infinity];
  if (point && row.length > 1) {
    const available = (span - 5 * (row.length - 1)) / row.reduce((sum, b) => sum + b.w, 0);
    for (const b of row) b.w *= Math.min(1, available);
    place(row.sort((a, b) => a.at[0] - b.at[0]), scales(point), solid, wires, window);
  }
  for (const item of items) if (!item.bounds) place([item], item.at, solid, wires, window);
  return { legs, items, block };
}

// Smallest translation into a free rectangle. Try the current zoom first;
// badges keep a fixed pixel size, so repeat placement at smaller scales.
export function markerCamera(draw, zoom, origin, size, covers = [], focus, minimum = .25) {
  let rooms = [{ min: [6, 6], max: size.map(n => n - 6) }];
  for (const cover of covers) rooms = rooms.flatMap(room => !intersects(room, cover, 0) ? [room] :
    axes.flatMap(i => ["min", "max"].map(side => {
      const edge = [...room[side]];
      edge[i] = side === "min" ? cover.max[i] + 4 : cover.min[i] - 4;
      return { ...room, [side]: edge };
    }))).filter(r => axes.every(i => r.max[i] > r.min[i]));
  if (!rooms.length) return;
  for (let z = zoom; ; z = Math.max(minimum, z * .9)) {
    const items = draw(z).items;
    if (!items.length) return;
    if (z === zoom && items.every(b => rooms.some(r => axes.every(i =>
      Math.min(b.bounds.min[i], b.at[i]) - origin[i] * z >= r.min[i] &&
      Math.max(b.bounds.max[i], b.at[i]) - origin[i] * z <= r.max[i])))) return;
    const chosen = items.find(b => b.key === focus);
    const min = axes.map(i => Math.min(...items.map(b => Math.min(b.bounds.min[i], b.at[i]))));
    const max = axes.map(i => Math.max(...items.map(b => Math.max(b.bounds.max[i], b.at[i]))));
    const fits = rooms.filter(r => axes.every(i => max[i] - min[i] <= r.max[i] - r.min[i]));
    if (fits.length) {
      const moves = fits.map(r => axes.map(i => Math.min(min[i] - r.min[i], Math.max(origin[i] * z, max[i] - r.max[i]))));
      const next = moves.sort((a, b) => distance(a, origin.map(v => v * z)) - distance(b, origin.map(v => v * z)))[0];
      if (z === zoom && distance(next, origin.map(v => v * z)) < 1) return;
      return { zoom: z, scene: next.map(n => n / z), at: [0, 0] };
    }
    if (z <= minimum) {
      const room = rooms.sort((a, b) => distance(b.min, b.max) - distance(a.min, a.max))[0];
      const b = chosen ?? items[0];
      return { zoom: z, scene: [b.x / z, b.y / z], at: axes.map(i => (room.min[i] + room.max[i]) / 2) };
    }
  }
}
