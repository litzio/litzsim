// Each example card gets the small waveform of its own real run (data/examples.json).
import { dataUrl, formatTime, lang } from "./plot.js";

const SVG = "http://www.w3.org/2000/svg";
const COLORS = ["var(--trace-1)", "var(--trace-2)", "var(--trace-3)"];

export function examples() {
  const grid = document.querySelector("[data-examples]");
  if (!grid) return;
  const near = new IntersectionObserver(entries => {
    if (!entries.some(entry => entry.isIntersecting)) return;
    near.disconnect();
    fill(grid).catch(() => {}); // on failure the cards keep their text
  }, { rootMargin: "100% 0px" });
  near.observe(grid);
}

async function fill(grid) {
  const data = await (await fetch(dataUrl("examples.json"))).json();
  const rows = lang === "en" ? " rows" : "행";
  for (const card of grid.querySelectorAll("a[data-example]")) {
    const run = data[card.dataset.example];
    if (!run) continue;
    const svg = document.createElementNS(SVG, "svg");
    svg.setAttribute("viewBox", "0 -8 1000 116");
    svg.setAttribute("preserveAspectRatio", "none");
    svg.setAttribute("aria-hidden", "true");
    const base = document.createElementNS(SVG, "line");
    base.setAttribute("x1", "0"); base.setAttribute("x2", "1000"); base.setAttribute("y1", "100"); base.setAttribute("y2", "100");
    svg.append(base);
    run.traces.forEach((item, index) => {
      const line = document.createElementNS(SVG, "polyline");
      const points = [];
      for (let i = 0; i < item.d.length; i += 2) points.push(`${item.d[i]},${100 - item.d[i + 1]}`);
      line.setAttribute("points", points.join(" "));
      line.style.stroke = COLORS[index % COLORS.length];
      svg.append(line);
    });
    card.prepend(svg);
    const note = document.createElement("em");
    note.textContent = `${formatTime(run.stopTime)} · ${run.rows.toLocaleString("en-US")}${rows} · ${run.traces.map(item => item.name).join(", ")}`;
    card.append(note);
  }
}
