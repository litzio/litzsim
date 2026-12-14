import { axisUnits, plotSignalLabel } from "./plot.js";

const SCALE = 2;
const ROW = 22;
const INK = { text: "#20242c", muted: "#545c68", frame: "#cdd3dc", grid: "#e7eaf0", plot: "#fff" };

export function copyBlockReason(live, hasSignals, pending = live.waiting) {
  if (!hasSignals) return "복사할 신호가 없습니다.";
  if (live.streaming) return "실행이 끝난 뒤 복사할 수 있습니다.";
  if (pending || live.drag) return "선택한 범위의 파형을 불러오는 중입니다.";
  if (live.exact?.seq !== live.seq || live.exact?.runKey !== live.runKey) return "현재 범위의 파형을 다시 불러와 주세요.";
  return "";
}

// Measure before allocating. Both plot edges (including a right-hand scale)
// must line up even when an intervening graph has no signals.
export function waveImageLayout(graphs, live, width, height, measure) {
  const visible = graphs.filter(graph => graph.signals.length);
  if (!visible.length || !width || !height) throw new Error("표시할 파형이 없습니다.");
  const margin = side => 6 + Math.max(...visible.map(graph => live.axisLayout.get(graph.id)[side].margin));
  const x0 = margin("left"), x1 = width - margin("right");
  if (x1 - x0 < 64) throw new Error("파형 창을 넓힌 뒤 다시 복사하세요.");
  let top = 0;
  const panels = visible.map((graph, index) => {
    const timeAxis = index === visible.length - 1;
    let x = x0, y = index ? 14 : 38;
    const legend = graph.signals.map(signal => {
      const unit = axisUnits([signal]);
      const label = plotSignalLabel(signal) + (unit ? ` (${unit})` : "");
      const size = measure(label) + 20;
      if (x > x0 && x + size > x1) {
        x = x0;
        y += ROW;
      }
      const item = { x, y, label, color: signal.color };
      x += size + 18;
      return item;
    });
    const y0 = y + 14 + (live.cursorsOn ? 16 : 0);
    const bottom = timeAxis ? 26 : 10;
    const h = Math.max(height, y0 + 96 + bottom);
    const panel = { graph, top, legend, timeAxis, box: { w: width, h, x0, x1, y0, y1: h - bottom } };
    top += h;
    return panel;
  });
  const w = width * SCALE, h = top * SCALE;
  // Bound the RGBA buffer to 128 MiB before asking the browser to encode it.
  if (w > 16384 || h > 16384 || w * h > 32 * 1024 * 1024) {
    throw new Error(visible.length > 1 ? "전체 그림이 너무 큽니다. 그래프를 하나씩 복사하세요."
      : "그림이 너무 큽니다. 창 크기를 줄인 뒤 다시 복사하세요.");
  }
  return { w, h, panels };
}

export function wavePng(graphs, live, source, title, font, paintGraph) {
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("그림을 그릴 캔버스를 만들 수 없습니다.");
  ctx.font = font;
  const { w, h, panels } = waveImageLayout(graphs, live, source.clientWidth, source.clientHeight,
    text => ctx.measureText(text).width);
  canvas.width = w;
  canvas.height = h;
  ctx.scale(SCALE, SCALE);
  ctx.fillStyle = INK.plot;
  ctx.fillRect(0, 0, w / SCALE, h / SCALE);
  ctx.font = font;
  ctx.textBaseline = "middle";
  ctx.fillStyle = INK.text;
  ctx.fillText(title, panels[0].box.x0, 15, panels[0].box.x1 - panels[0].box.x0);
  const colors = { ...INK, font };
  for (const { top, legend, box, timeAxis, graph } of panels) {
    ctx.save();
    ctx.translate(0, top);
    for (const { x, y, label, color } of legend) {
      ctx.fillStyle = color;
      ctx.fillRect(x, y - 1, 14, 2);
      ctx.fillText(label, x + 20, y, box.x1 - x - 20);
    }
    paintGraph(ctx, box, colors, timeAxis, graph, live);
    ctx.restore();
  }
  return new Promise((resolve, reject) => {
    canvas.toBlob(blob => {
      if (blob) resolve(blob);
      else reject(new Error(panels.length > 1 ? "PNG 생성에 실패했습니다. 그래프를 하나씩 복사하세요." : "PNG 생성에 실패했습니다."));
    }, "image/png");
  });
}
