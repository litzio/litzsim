export function initialStep(catalog, sum = catalog.defaults.sum) {
  const { start_s, duration_s, tolerance } = catalog.defaults;
  const loop = catalog.loops.find(l => l.sum === sum);
  const stimulus = loop?.defaultStimulus;
  return { sum, kind: stimulus?.kind, id: stimulus?.id, after: String(stimulus?.after ?? ""),
    channel: loop?.defaultChannel, start: String(start_s * 1000), duration: String(duration_s * 1000),
    percent: String(tolerance * 100) };
}

export function stepSettings(form) {
  const { sum, kind, id, channel, after, start, duration, percent } = form;
  if (!sum || !kind || !id || !channel || ![after, start, duration, percent].every(v => v.trim() && Number.isFinite(+v))) return;
  return { sum, stimulus: { kind, id, after: +after }, channel,
    start_s: start / 1000, duration_s: duration / 1000, tolerance: percent / 100 };
}

export function stepStale({ step, snapshot }, revision, form, edit) {
  // Both operation lists come from the core. A pending preview has no edit yet.
  return !edit?.ops || step.baseRevision !== revision ||
    JSON.stringify([step.applyOps, step.in, step.blockId]) !== JSON.stringify([edit.ops, edit.in, edit.blockId]) ||
    JSON.stringify(stepSettings(form)) !== JSON.stringify(stepSettings(snapshot.form));
}

// All time labels are relative to the applied edge, in milliseconds.
// Keep extrema in each pixel column for long records. Metrics always come from the core.
export function stepTrace(row, period, from, to, width) {
  const pre = row.preAverages.length;
  const points = [];
  let column, first, low, high, last;
  function flush() {
    if (!first) return;
    for (const point of [first, ...(low.t < high.t ? [low, high] : [high, low]), last]) {
      if (point !== points.at(-1)) points.push(point);
    }
  }
  for (let i = -pre; i < row.averages.length; i++) {
    const t = (i + .5) * period;
    if (t < from || t > to) continue;
    const point = { t, v: i < 0 ? row.preAverages[i + pre] : row.averages[i] };
    const pixel = Math.floor((t - from) / (to - from) * width);
    if (pixel !== column) {
      flush();
      column = pixel;
      first = low = high = point;
    }
    if (point.v < low.v) low = point;
    if (point.v > high.v) high = point;
    last = point;
  }
  flush();
  return points;
}
