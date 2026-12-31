import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "필터와 보상기의 이름과 도면 기호";
export const expected = "다섯 종류가 부품 목록에 있고 차수와 영점·극점 순서에 따라 도면의 값과 곡선이 달라진다";
export const files = ["plugin/parts.js", "plugin/part-help.js", "plugin/schematic.jsx"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "새 회로…");
  const sheet = { version: 37, simulation: { timeStep_s: 1e-6, stopTime_s: 1e-3 }, parts: {}, layout: {}, nets: {} };
  const pair = { gain: 1, zeroFrequency_Hz: "1k", poleFrequency_Hz: "50k" };
  const low = { order: 1, frequency_Hz: "100k", dampingRatio: 0.707, gain: 1 };
  for (const [id, name, type, parameters, x, y] of [
    ["LPF1", "저역 통과 필터", "lowPassFilter", low, 0, 0],
    ["LPF2", "저역 통과 필터", "lowPassFilter", { ...low, order: 2, frequency_Hz: "20k" }, 6, 0],
    ["NOTCH1", "노치 필터", "notchFilter", { frequency_Hz: 100, bandwidth_Hz: 50, gain: 1 }, 12, 0],
    ["PR1", "PR 제어기", "prController", { frequency_Hz: 50, bandwidth_rad_s: 5, kp: 1, kr: 10 }, 18, 0],
    ["TYPE2", "Type II 보상기", "type2", { ...pair, min: "-inf", max: "inf" }, 0, 5],
    ["LEAD1", "Lead–Lag 보상기", "leadLag", pair, 6, 5],
    ["LEAD2", "Lead–Lag 보상기", "leadLag", { gain: 1, zeroFrequency_Hz: "50k", poleFrequency_Hz: "1k" }, 12, 5],
  ]) {
    await expect(button(page, name)).toBeAttached();
    sheet.parts[id] = { type, parameters };
    sheet.layout[id] = { x, y };
  }
  writeFileSync(join(work, "circuit.litzsim"), JSON.stringify(sheet));
  await canvas.locator('[data-part="LEAD2"]').waitFor();
  await button(page, "전체 보기").click();
  for (const id of Object.keys(sheet.parts)) {
    await expect(canvas.locator(`[data-part="${id}"]`)).toBeVisible();
    for (const pin of ["in", "out"]) await expect(canvas.locator(`[data-pin="${id}.${pin}"]`)).toBeAttached();
  }
  await expect(canvas.getByText("2nd · 20 kHz", { exact: true })).toBeVisible();
  await expect(canvas.getByText("50 kHz / 1 kHz", { exact: true })).toBeVisible();
  return "Checked five library names, seven symbols and their terminals and captions.";
}
