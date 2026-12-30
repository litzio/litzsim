import React, { useLayoutEffect, useRef, useState } from "react";
import { panRange, plotDragDelta, zoomAxis, zoomRange } from "./plot.js";

const WHEEL = 0.0015;
const hint = "휠로 가로축 확대·축소 · 끌어서 이동 · Shift+휠로 세로축 확대·축소 · Home 전체 보기 · +/− 가로축 확대·축소";

// Store only explicit choices. A new result can arrive in stages, with no curves at first.
export function responseRange([saved, save], ranges) {
  if (!ranges) return;
  const { key, fit, full, minimum } = ranges;
  const { x, levels } = saved?.key === key ? saved : {};
  const view = x ?? fit ?? full;
  const at = bounds => !levels && view.every((v, i) => Math.abs(v - bounds[i]) <= (full[1] - full[0]) * 1e-9);
  return { view, full, minimum, levels, fit, changed: saved && saved.key !== key, atFit: fit && at(fit), atFull: at(full),
    reset: x => save({ key, x }),
    move: x => save({ key, x, levels }),
    scale: (i, axis) => save({ key, x, levels: { ...levels, [i]: axis } }) };
}

export function ViewButtons({ ui, range }) {
  return <span className="litzsim-response-end">
    {range.fit && <ui.Button size="sm" variant="ghost" title="정착 시간의 2.5배까지 보기" disabled={range.atFit}
      onClick={() => range.reset()}>응답에 맞춤</ui.Button>}
    <span title={hint}><ui.Button size="sm" variant="ghost" disabled={range.atFull}
      onClick={() => range.reset(range.full)}>전체 보기</ui.Button></span>
  </span>;
}

// One shared time or log-frequency axis, two independent vertical axes.
export function usePlot(range, left, margin, panels) {
  const area = useRef(), drag = useRef(), dragged = useRef(false);
  const [dragging, setDragging] = useState(false);
  const [{ width, height }, resize] = useState({ width: 0, height: 0 });
  const right = width - margin;
  const { view, full, minimum } = range;
  const [from, to] = view;
  const zoom = (factor, part) => range.move(zoomRange(view, factor, from + part * (to - from), full, minimum));
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => resize(entry.contentRect));
    observer.observe(area.current);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    if (range.changed) range.reset();
    const node = area.current;
    function wheel(event) {
      const rect = node.getBoundingClientRect();
      const x = event.clientX - rect.left, y = event.clientY - rect.top;
      const i = panels.findIndex(p => y >= p.top && y <= p.bottom);
      const delta = event.deltaY || event.deltaX;
      if (!delta || i < 0 || x < left || x > right || event.target.closest("[data-chart-card]")) return;
      event.preventDefault();
      const factor = Math.exp(delta * WHEEL);
      if (!event.shiftKey) return zoom(factor, (x - left) / (right - left));
      const { top, bottom, axis } = panels[i];
      const next = zoomAxis(axis, factor, (bottom - y) / (bottom - top));
      if (next.every(Number.isFinite) && next[1] > next[0]) range.scale(i, next);
    }
    node.addEventListener("wheel", wheel, { passive: false });
    return () => node.removeEventListener("wheel", wheel);
  });
  function onPointerDown(event) {
    dragged.current = false;
    if (event.button || event.target.closest("[data-chart-card]")) return;
    area.current.focus({ preventScroll: true });
    drag.current = { x: event.clientX, view };
    area.current.setPointerCapture(event.pointerId);
  }
  function onPointerMoveCapture(event) {
    if (!drag.current) return;
    const delta = plotDragDelta(drag.current, event.clientX);
    if (delta === null) return;
    dragged.current = true;
    setDragging(true);
    const [a, b] = drag.current.view;
    range.move(panRange([a, b], -delta * (b - a) / (right - left), full));
  }
  function stop() {
    drag.current = null;
    setDragging(false);
  }
  function onKeyDown(event) {
    if (event.target !== area.current || event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === "Home") range.reset(full);
    else if (event.key === "+" || event.key === "=") zoom(.8, .5);
    else if (event.key === "-") zoom(1.25, .5);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }
  return { width, height, right, area, dragging, dragged, props: {
    ref: area, tabIndex: 0, "data-dragging": dragging || undefined, onKeyDown, onPointerDown,
    onPointerMoveCapture, onPointerUp: stop, onPointerCancel: stop, onLostPointerCapture: stop,
  } };
}
