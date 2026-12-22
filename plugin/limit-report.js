import { formatSI } from "./parts.js";

// Which blocks a run cut at a limit, and when, in words. The core records `limits`
// in the run's status; a run made before that has no such entry (docs/guide/runs.md).

export const shortTime = value => formatSI(value, { unit: "s", digits: 3 });
const times = count => `${count.toLocaleString("ko-KR")}번`;
const total = item => item.above_s + item.below_s;

/** Blocks still at a limit when the run ended come first, then the longest. */
export function limitedBlocks(run) {
  if (run?.state !== "completed" && run?.state !== "canceled") return [];
  return [...run.limits?.blocks ?? []].sort((a, b) => !!b.untilEnd - !!a.untilEnd || total(b) - total(a));
}

/** `brief` leaves out what happened before the cuts that lasted to the end. */
export function limitedWhen({ untilEnd, count, first_s, last_s }, canceled, brief) {
  if (untilEnd) {
    const from = untilEnd.from_s === 0 ? "처음" : shortTime(untilEnd.from_s);
    const earlier = count - untilEnd.count;
    return `${from}부터 ${canceled ? "중지할 때까지" : "끝까지"}${untilEnd.count > 1 ? ` ${times(untilEnd.count)}` : ""}`
      + (earlier && !brief ? `, 그 전 ${times(earlier)}` : "");
  }
  if (first_s === 0) return `처음 ${shortTime(last_s)}${count > 1 ? ` 동안 ${times(count)}` : ""}`;
  return `${shortTime(first_s)} ~ ${shortTime(last_s)}${count > 1 ? `, ${times(count)}` : ""}`;
}

export function limitedSides({ quantity, min, max, above_s, below_s }) {
  const [upper, lower] = quantity === "duty" ? ["듀티 1 초과", "듀티 0 미만"]
    : quantity === "frequency" ? [`최대 ${formatSI(max, { unit: "Hz" })} 초과`, `최소 ${formatSI(min, { unit: "Hz" })} 미만`]
    : [`상한 ${formatSI(max)}`, `하한 ${formatSI(min)}`];
  return [above_s > 0 && upper, below_s > 0 && lower].filter(Boolean).join(", ");
}

export function limitedTotal(item, end_s) {
  const percent = 100 * total(item) / end_s;
  return `${shortTime(total(item))} · ${percent < 1 ? "1% 미만" : `${Math.round(percent)}%`}`;
}

export function limitedSummary(run) {
  const [first, ...others] = limitedBlocks(run);
  if (!first) return null;
  return `한계에 걸림 · ${first.partId} ${limitedWhen(first, run.state === "canceled", true)}${others.length ? ` · 외 ${others.length}` : ""}`;
}

/** Drawn symbols to tint: a limited block, or the outermost block that contains it. */
export function limitedSymbols(blocks, trail) {
  const prefix = trail.map(step => step.id + "/").join("");
  return new Set(blocks.filter(item => item.partId.startsWith(prefix))
    .map(item => item.partId.slice(prefix.length).split("/")[0]));
}
