// Regenerates the landing page's waveform data and schematics from the bundled examples.
//
//   cargo build --release -p litzsim
//   node tools/site/build-data.mjs
//
// Every number the page draws comes from here: `litzsim run` on examples/*.litzsim, then
// `litzsim wave` (the query the waveform screen uses) and `litzsim layout`. Nothing is synthesized.
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { schematicSvg } from "./schematic.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const SITE = path.join(ROOT, "site");
const cliArgument = process.argv.indexOf("--cli");
const CLI = cliArgument > 0 ? path.resolve(process.argv[cliArgument + 1])
  : path.join(ROOT, "target/release", process.platform === "win32" ? "litzsim.exe" : "litzsim");
const WORK = mkdtempSync(path.join(tmpdir(), "litzsim-site-"));

const cli = (...args) => JSON.parse(execFileSync(CLI, args, { encoding: "utf8", maxBuffer: 1 << 29 }));
const example = name => path.join(ROOT, "examples", `${name}.litzsim`);

/** Run an example once; returns the wave file and the CLI's own summary. */
function run(name) {
  const waveFile = path.join(WORK, `${name}.litzwave`);
  const started = process.hrtime.bigint();
  const result = cli("run", example(name), waveFile);
  const seconds = Number(process.hrtime.bigint() - started) / 1e9;
  if (!result.ok) throw new Error(`${name}: run failed`);
  return { waveFile, seconds, rows: result.rows, stopTime: result.stopTime_s, warnings: result.warnings.length, channels: result.channels };
}

const wave = (waveFile, channels, from, to, pixels) =>
  cli("wave", waveFile, ...channels.flatMap(name => ["--channel", name]), "--from", String(from), "--to", String(to), "--pixels", String(pixels)).channels;

/** Delta-coded integers keep the JSON small: t in `tq` seconds, values in 1/`vq` units. */
function pack(points, tq, vq) {
  const t = [], v = [];
  let lastT = 0, lastV = 0;
  for (const point of points) {
    const qt = Math.round(point.t_s / tq), qv = Math.round(point.value * vq);
    t.push(qt - lastT); v.push(qv - lastV);
    lastT = qt; lastV = qv;
  }
  return { t, v };
}

const write = (file, value) => {
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, typeof value === "string" ? value : JSON.stringify(value));
  console.log(path.relative(ROOT, file).replaceAll("\\", "/"), (typeof value === "string" ? value.length : JSON.stringify(value).length), "bytes");
};

/** A still picture of the same traces, shown when script is off. Mid-tone colours read on both themes. */
const STILL = ["#4a8fe8", "#e2703f", "#2fa873"];
function stillSvg({ width, height, title, lanes }) {
  const gap = 18, laneHeight = (height - gap * (lanes.length - 1)) / lanes.length;
  const body = lanes.map((lane, index) => {
    const top = index * (laneHeight + gap) + 6, bottom = top + laneHeight - 12;
    const points = lane.flatMap(trace => trace.points);
    const from = Math.min(...points.map(point => point.t_s)), to = Math.max(...points.map(point => point.t_s));
    const low = Math.min(...points.map(point => point.value)), high = Math.max(...points.map(point => point.value));
    const paths = lane.map(trace => {
      const d = trace.points.map((point, at) => `${at ? "L" : "M"}${((point.t_s - from) / (to - from) * width).toFixed(1)} ${(bottom - (point.value - low) / (high - low || 1) * (bottom - top)).toFixed(1)}`).join("");
      return `<path d="${d}" stroke="${trace.color}" vector-effect="non-scaling-stroke"/>`;
    }).join("");
    return `<line x1="0" x2="${width}" y1="${(bottom + 6).toFixed(1)}" y2="${(bottom + 6).toFixed(1)}" stroke="#8a93a2" stroke-opacity=".35" vector-effect="non-scaling-stroke"/>${paths}`;
  }).join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" preserveAspectRatio="none" role="img"><title>${title}</title><g fill="none" stroke-width="1.4" stroke-linejoin="round">${body}</g></svg>
`;
}

try {
  const picks = JSON.parse(readFileSync(path.join(ROOT, "tools/site/example-channels.json"), "utf8"));
  const catalog = JSON.parse(readFileSync(path.join(ROOT, "examples/catalog.json"), "utf8"));
  const bundled = new Set(catalog.map(entry => entry.file));
  for (const name of Object.keys(picks)) {
    if (!bundled.has(`${name}.litzsim`)) throw new Error(`Gallery example missing from catalog: ${name}`);
  }

  // ── Zoom scene: PFC inductor currents from the whole run down to a few switching periods ──
  const pfc = run("pfc");
  const PFC_FOCUS = 0.1221; // s. Near 50% duty after the load step: the two phases' ripple is 180° apart.
  const TQ = 1e-6, VQ = 100;
  const levels = [];
  for (let span = pfc.stopTime; span > 50e-6; span /= 3) {
    const from = Math.max(0, Math.min(pfc.stopTime - span, PFC_FOCUS - span / 2));
    const to = from + span;
    const [l1, l2] = wave(pfc.waveFile, ["L1_A", "L2_A"], from, to, 1000);
    const [vdc] = wave(pfc.waveFile, ["Cdc_V"], from, to, 300);
    levels.push({ from, to, traces: [pack(l1.points, TQ, VQ), pack(l2.points, TQ, VQ), pack(vdc.points, TQ, VQ)] });
  }
  write(path.join(SITE, "data/scope.json"), {
    source: "examples/pfc.litzsim", rows: pfc.rows, stopTime: pfc.stopTime, focus: PFC_FOCUS, tq: TQ, vq: VQ,
    channels: [{ name: "L1_A", unit: "A" }, { name: "L2_A", unit: "A" }, { name: "Cdc_V", unit: "V" }], levels,
  });

  {
    const [l1, l2, vdc] = wave(pfc.waveFile, ["L1_A", "L2_A", "Cdc_V"], 0, pfc.stopTime, 360);
    write(path.join(SITE, "assets/wave-scope.svg"), stillSvg({
      width: 1200, height: 520, title: "examples/pfc.litzsim: L1_A, L2_A, Cdc_V over 140 ms",
      lanes: [[{ points: l1.points, color: STILL[0] }, { points: l2.points, color: STILL[1] }], [{ points: vdc.points, color: STILL[2] }]],
    }));
  }

  // ── Hero: the dual-loop buck's soft start and 6 ms load step ──
  const buck = run("buck-dual-loop");
  const heroChannels = ["C1_V", "L1_A", "I_REF_out"];
  const hero = wave(buck.waveFile, heroChannels, 0, buck.stopTime, 900);
  write(path.join(SITE, "data/hero.json"), {
    source: "examples/buck-dual-loop.litzsim", rows: buck.rows, stopTime: buck.stopTime, tq: 1e-9, vq: 1000,
    channels: hero.map(channel => ({ name: channel.name, unit: channel.unit, min: channel.minimum, max: channel.maximum })),
    traces: hero.map(channel => pack(channel.points, 1e-9, 1000)),
  });

  {
    const still = wave(buck.waveFile, heroChannels, 0, buck.stopTime, 300);
    write(path.join(SITE, "assets/wave-hero.svg"), stillSvg({
      width: 900, height: 360, title: "examples/buck-dual-loop.litzsim: C1_V, L1_A, I_REF_out over 12 ms",
      lanes: [[{ points: still[0].points, color: STILL[0] }], [{ points: still[1].points, color: STILL[1] }, { points: still[2].points, color: STILL[2] }]],
    }));
  }

  // ── Example gallery: only the examples featured on the page ──
  const gallery = {};
  let total = 0, warnings = 0;
  for (const [name, channels] of Object.entries(picks)) {
    const result = name === "pfc" ? pfc : name === "buck-dual-loop" ? buck : run(name);
    total += result.seconds; warnings += result.warnings;
    const signals = wave(result.waveFile, channels, 0, result.stopTime, 150);
    // Keep a common scale where the card compares ripple amplitudes or voltage polarity.
    const shared = name === "interleaved-buck" || name === "diode-bridge";
    const traces = signals.map(channel => {
      const low = shared ? Math.min(...signals.map(s => s.minimum)) : channel.minimum;
      const high = shared ? Math.max(...signals.map(s => s.maximum)) : channel.maximum;
      const d = channel.points.map(point => [Math.round(point.t_s / result.stopTime * 1000), high > low ? Math.round((point.value - low) / (high - low) * 100) : 50]);
      return { name: channel.name, unit: channel.unit, min: +channel.minimum.toPrecision(4), max: +channel.maximum.toPrecision(4), d: d.flat() };
    });
    gallery[name] = { stopTime: result.stopTime, rows: result.rows, traces };
  }
  write(path.join(SITE, "data/examples.json"), gallery);
  console.log(`ran ${Object.keys(gallery).length} examples in ${total.toFixed(2)} s wall time (process start to exit, including writing the wave file), ${warnings} warnings`);

  // ── Schematics, drawn by the core's layout ──
  for (const name of ["buck-dual-loop", "clllc-current-loop", "pfc"]) {
    const layout = cli("layout", example(name), "--json");
    if (layout.issues.length) throw new Error(`${name}: layout reported issues`);
    write(path.join(SITE, `assets/schematic-${name}.svg`), schematicSvg(layout, { title: `examples/${name}.litzsim` }));
  }
} finally {
  rmSync(WORK, { recursive: true, force: true });
}
