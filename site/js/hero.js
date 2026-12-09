// The bench under the headline: the dual-loop buck's real run, next to its real schematic.
import { dataUrl, fitCanvas, formatTime, lang, lowerBound, niceStep, palette, reducedMotion, trace, unpack } from "./plot.js";

const TEXT = lang === "en" ? { hint: "Move across the plot to read values" } : { hint: "그래프 위에서 움직여 값을 읽습니다" };

export async function hero() {
  const canvas = document.querySelector("[data-hero-wave]");
  if (!canvas) return;
  const data = await (await fetch(dataUrl("hero.json"))).json();
  const traces = data.traces.map(packed => unpack(packed, data.tq, data.vq));
  const [voltage, current, reference] = traces;
  const stop = data.stopTime;
  const read = document.querySelector("[data-hero-read]");
  read.textContent = TEXT.hint;

  // Two lanes on one time axis: output voltage above, inductor current with its reference below.
  const lanes = [
    { traces: [[voltage, 0]], unit: "V", min: 0, max: Math.ceil(data.channels[0].max) },
    { traces: [[current, 1], [reference, 2]], unit: "A", min: Math.floor(Math.min(data.channels[1].min, 0)), max: Math.ceil(data.channels[1].max) },
  ];
  let progress = reducedMotion() ? 1 : 0;
  let cursor = null;

  const render = fitCanvas(canvas, (ctx, width, height) => {
    const colors = palette();
    const pad = { left: 38, right: 14, top: 16, bottom: 24 };
    const plotWidth = width - pad.left - pad.right;
    const laneHeight = (height - pad.top - pad.bottom - 14) / 2;
    const x = t => pad.left + (t / stop) * plotWidth;
    ctx.clearRect(0, 0, width, height);
    ctx.font = `11px ${colors.mono}`;
    ctx.textBaseline = "middle";

    const timeStep = niceStep(stop, plotWidth < 380 ? 3 : 6);
    lanes.forEach((lane, index) => {
      const top = pad.top + index * (laneHeight + 14);
      const y = value => top + laneHeight - ((value - lane.min) / (lane.max - lane.min)) * laneHeight;
      ctx.strokeStyle = colors.line; ctx.lineWidth = 1; ctx.fillStyle = colors.faint;
      const step = niceStep(lane.max - lane.min, 3);
      ctx.textAlign = "right";
      for (let value = Math.ceil(lane.min / step) * step; value <= lane.max + 1e-9; value += step) {
        const py = Math.round(y(value)) + .5;
        ctx.beginPath(); ctx.moveTo(pad.left, py); ctx.lineTo(width - pad.right, py); ctx.stroke();
        ctx.fillText(`${+value.toFixed(6)}`, pad.left - 7, py);
      }
      ctx.textAlign = "left";
      ctx.fillText(lane.unit, 6, top + 2);
      for (let t = 0; t <= stop + 1e-12; t += timeStep) {
        const px = Math.round(x(t)) + .5;
        ctx.beginPath(); ctx.moveTo(px, top); ctx.lineTo(px, top + laneHeight); ctx.stroke();
      }
      ctx.save();
      ctx.beginPath(); ctx.rect(pad.left, top - 4, plotWidth * progress, laneHeight + 8); ctx.clip();
      for (const [series, color] of lane.traces) {
        // The current is a band of 100 kHz ripple at this scale; its reference goes on top with a halo.
        if (color === 2) trace(ctx, series, 0, stop, x, y, colors.surface, { width: 4.5 });
        trace(ctx, series, 0, stop, x, y, colors.traces[color], { width: color === 2 ? 1.7 : color === 1 ? 1 : 1.5, glow: colors.dark && color === 0 ? 8 : 0 });
      }
      ctx.restore();
      lane.y = y; lane.top = top;
    });

    ctx.fillStyle = colors.faint; ctx.textAlign = "center";
    for (let t = 0; t <= stop + 1e-12; t += timeStep) ctx.fillText(formatTime(t), Math.max(pad.left + 10, Math.min(width - pad.right - 14, x(t))), height - 10);

    if (progress < 1) { // the sweep head
      const px = pad.left + plotWidth * progress;
      ctx.strokeStyle = colors.accent; ctx.lineWidth = 1.5; ctx.shadowColor = colors.accent; ctx.shadowBlur = 12;
      ctx.beginPath(); ctx.moveTo(px, pad.top - 4); ctx.lineTo(px, height - pad.bottom); ctx.stroke(); ctx.shadowBlur = 0;
    } else if (cursor !== null) {
      const px = x(cursor);
      ctx.strokeStyle = colors.line2; ctx.lineWidth = 1; ctx.setLineDash([3, 3]);
      ctx.beginPath(); ctx.moveTo(px, pad.top - 4); ctx.lineTo(px, height - pad.bottom); ctx.stroke(); ctx.setLineDash([]);
      lanes.forEach(lane => lane.traces.forEach(([series, color]) => {
        const value = series.value[nearest(series.time, cursor)];
        ctx.fillStyle = colors.traces[color];
        ctx.beginPath(); ctx.arc(px, lane.y(value), 3.2, 0, Math.PI * 2); ctx.fill();
      }));
    }
    canvas._x = { pad, plotWidth };
  });

  const nearest = (time, t) => {
    const i = Math.min(time.length - 1, lowerBound(time, t));
    return i > 0 && t - time[i - 1] < time[i] - t ? i - 1 : i;
  };
  const valueAt = (series, t) => series.value[nearest(series.time, t)];

  canvas.addEventListener("pointermove", event => {
    if (progress < 1 || !canvas._x) return;
    const box = canvas.getBoundingClientRect();
    const ratio = (event.clientX - box.left - canvas._x.pad.left) / canvas._x.plotWidth;
    if (ratio < 0 || ratio > 1) return;
    cursor = ratio * stop;
    read.textContent = `t ${formatTime(cursor, 4)} · C1_V ${valueAt(voltage, cursor).toFixed(3)} V · L1_A ${valueAt(current, cursor).toFixed(3)} A`;
    render();
  });
  canvas.addEventListener("pointerleave", () => { cursor = null; read.textContent = TEXT.hint; render(); });

  // Sweep in once, after the schematic has started drawing.
  if (progress < 1) {
    const started = performance.now() + 900, duration = 2200;
    const frame = now => {
      const k = Math.min(1, Math.max(0, (now - started) / duration));
      progress = 1 - (1 - k) ** 3;
      render();
      if (k < 1) requestAnimationFrame(frame);
    };
    requestAnimationFrame(frame);
  }

  // Legend entries point at their part in the schematic.
  for (const item of document.querySelectorAll("[data-hero-legend] [data-part]")) {
    const toggle = on => {
      const part = document.querySelector(`.bench-schematic svg [data-part="${item.dataset.part}"]`);
      if (!part) return;
      part.style.setProperty("--c", getComputedStyle(item).getPropertyValue("--c"));
      part.classList.toggle("hot", on);
    };
    item.style.pointerEvents = "auto";
    item.addEventListener("pointerenter", () => toggle(true));
    item.addEventListener("pointerleave", () => toggle(false));
  }
}
