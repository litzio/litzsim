// The zoom scene: one PFC run from all 140 ms down to a few switching periods.
// Each nested window in data/scope.json is a `litzsim wave` answer for that window, so zooming
// swaps in finer real data the way the product's waveform screen does.
import { dataUrl, fitCanvas, formatTime, lang, lowerBound, niceStep, palette, reducedMotion, tickFormatter, trace, unpack } from "./plot.js";

const MIN_SPAN = 64e-6; // four periods of the 62.5 kHz carriers
const STEP_AT = [0, 0.27, 0.56, 0.82];

export function scope() {
  const section = document.querySelector(".scope");
  const track = document.querySelector("[data-scope]");
  if (!section || !track) return;
  // Fetch when the scene comes near, not on first paint.
  const near = new IntersectionObserver(entries => {
    if (!entries.some(entry => entry.isIntersecting)) return;
    near.disconnect();
    start(section, track).catch(() => {}); // on failure the static picture stays
  }, { rootMargin: "100% 0px" });
  near.observe(section);
}

async function start(section, track) {
  const data = await (await fetch(dataUrl("scope.json"))).json();
  const levels = data.levels.map(level => ({ from: level.from, to: level.to, traces: level.traces.map(packed => unpack(packed, data.tq, data.vq)) }));
  const stop = data.stopTime, focus = data.focus;
  const canvas = section.querySelector("[data-scope-canvas]");
  const range = section.querySelector("[data-scope-range]");
  const steps = [...section.querySelectorAll("[data-scope-steps] li")];
  const spanText = section.querySelector("[data-scope-span]"), divText = section.querySelector("[data-scope-div]");

  const extent = series => { let min = Infinity, max = -Infinity; for (const value of series.value) { if (value < min) min = value; if (value > max) max = value; } return [min, max]; };
  const [i1Min, i1Max] = extent(levels[0].traces[0]);
  const fullCurrent = Math.ceil(Math.max(Math.abs(i1Min), Math.abs(i1Max)) / 10) * 10;
  const [vMin, vMax] = extent(levels[0].traces[2]);
  const voltageRange = [Math.floor(vMin / 10) * 10, Math.ceil(vMax / 10) * 10];

  let progress = 0;
  const view = () => {
    const span = stop * (MIN_SPAN / stop) ** progress;
    const from = Math.max(0, Math.min(stop - span, focus - span / 2));
    return { from, to: from + span, span };
  };

  const render = fitCanvas(canvas, (ctx, width, height) => {
    const colors = palette();
    const { from, to, span } = view();
    const level = levels.findLast(level => level.from <= from + span * 1e-6 && level.to >= to - span * 1e-6) ?? levels[0];
    const gutter = Math.max(20, Math.min(56, width * 0.035));
    const pad = { left: gutter + 34, right: gutter, top: 30, bottom: 26 };
    const plotWidth = width - pad.left - pad.right, plotHeight = height - pad.top - pad.bottom;
    const voltageHeight = Math.max(54, plotHeight * 0.24), gap = 22;
    const currentTop = pad.top + voltageHeight + gap, currentHeight = plotHeight - voltageHeight - gap;
    const x = t => pad.left + ((t - from) / span) * plotWidth;

    // Current axis: the full ±range at first, easing to what is on screen as the ripple opens up.
    let low = Infinity, high = -Infinity;
    for (const series of level.traces.slice(0, 2)) {
      for (let i = Math.max(0, lowerBound(series.time, from) - 1); i < series.time.length && series.time[i] <= to; i++) {
        if (series.value[i] < low) low = series.value[i];
        if (series.value[i] > high) high = series.value[i];
      }
    }
    const margin = Math.max(0.4, (high - low) * 0.18);
    const fit = Math.min(1, Math.max(0, (progress - 0.18) / 0.3));
    const ease = fit * fit * (3 - 2 * fit);
    const currentMin = -fullCurrent + (low - margin + fullCurrent) * ease, currentMax = fullCurrent + (high + margin - fullCurrent) * ease;
    const yCurrent = value => currentTop + currentHeight - ((value - currentMin) / (currentMax - currentMin)) * currentHeight;
    const yVoltage = value => pad.top + voltageHeight - ((value - voltageRange[0]) / (voltageRange[1] - voltageRange[0])) * voltageHeight;

    ctx.clearRect(0, 0, width, height);
    ctx.font = `11px ${colors.mono}`;
    ctx.textBaseline = "middle";
    ctx.lineWidth = 1;

    // Time grid and labels, shared by both lanes.
    const timeStep = niceStep(span, Math.max(3, Math.min(10, Math.round(plotWidth / 130))));
    const label = tickFormatter(from, to, timeStep);
    ctx.textAlign = "center";
    for (let t = Math.ceil(from / timeStep) * timeStep; t <= to + timeStep * 1e-6; t += timeStep) {
      const px = Math.round(x(t)) + .5;
      ctx.strokeStyle = colors.line;
      ctx.beginPath(); ctx.moveTo(px, pad.top); ctx.lineTo(px, pad.top + voltageHeight); ctx.moveTo(px, currentTop); ctx.lineTo(px, currentTop + currentHeight); ctx.stroke();
      ctx.fillStyle = colors.faint;
      if (px > pad.left + 24 && px < width - pad.right - 24) ctx.fillText(label(t), px, height - 10);
    }
    const lane = (top, laneHeight, min, max, y, name) => {
      const step = niceStep(max - min, Math.max(2, Math.round(laneHeight / 60)));
      ctx.textAlign = "right";
      for (let value = Math.ceil(min / step - 1e-9) * step; value <= max + step * 1e-6; value += step) {
        const py = Math.round(y(value)) + .5;
        ctx.strokeStyle = Math.abs(value) < step * 1e-6 ? colors.line2 : colors.line;
        ctx.beginPath(); ctx.moveTo(pad.left, py); ctx.lineTo(width - pad.right, py); ctx.stroke();
        ctx.fillStyle = colors.faint;
        ctx.fillText(`${+value.toFixed(4)}`, pad.left - 8, py);
      }
      ctx.textAlign = "left";
      let offset = pad.left;
      for (const [text, color] of name) { ctx.fillStyle = color; ctx.fillText(text, offset, top - 12); offset += ctx.measureText(text).width + 14; }
    };
    lane(pad.top, voltageHeight, voltageRange[0], voltageRange[1], yVoltage, [["Cdc_V (V)", colors.traces[2]]]);
    lane(currentTop, currentHeight, currentMin, currentMax, yCurrent, [["L1_A (A)", colors.traces[0]], ["L2_A (A)", colors.traces[1]]]);

    const glow = colors.dark ? 6 : 0;
    ctx.save();
    ctx.beginPath(); ctx.rect(pad.left, pad.top - 2, plotWidth, voltageHeight + 4); ctx.clip();
    trace(ctx, level.traces[2], from, to, x, yVoltage, colors.traces[2], { width: 1.4, glow });
    ctx.restore();
    ctx.save();
    ctx.beginPath(); ctx.rect(pad.left, currentTop - 2, plotWidth, currentHeight + 4); ctx.clip();
    // Same order as the product's waveform screen: the later signal is drawn on top.
    trace(ctx, level.traces[0], from, to, x, yCurrent, colors.traces[0], { width: 1.25, glow });
    trace(ctx, level.traces[1], from, to, x, yCurrent, colors.traces[1], { width: 1.25, glow });
    ctx.restore();

    spanText.textContent = formatTime(span);
    divText.textContent = formatTime(timeStep);
    const active = STEP_AT.findLastIndex(at => progress >= at - 1e-9);
    steps.forEach((step, index) => step.classList.toggle("on", index === active));
  });

  section.classList.add("live");
  range.disabled = false;
  const pinned = !reducedMotion();
  section.classList.toggle("pinned", pinned);

  const set = value => { progress = Math.min(1, Math.max(0, value)); range.value = String(Math.round(progress * 1000)); render(); };
  if (pinned) {
    // Scrolling through the tall track is the zoom; the slider moves the same scroll position.
    const room = () => track.offsetHeight - window.innerHeight;
    let queued = false;
    const onScroll = () => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(() => { queued = false; set(-track.getBoundingClientRect().top / Math.max(1, room())); });
    };
    addEventListener("scroll", onScroll, { passive: true });
    addEventListener("resize", onScroll);
    range.addEventListener("input", () => scrollTo({ top: track.getBoundingClientRect().top + scrollY + (range.value / 1000) * room(), behavior: "instant" }));
    onScroll();
  } else {
    range.addEventListener("input", () => set(range.value / 1000));
    set(0);
  }
  range.setAttribute("aria-valuetext", lang === "en" ? "time span" : "보이는 구간");
}
