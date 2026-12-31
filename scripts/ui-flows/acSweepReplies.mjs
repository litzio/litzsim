import { join } from "node:path";
import { button, stableFields, start } from "../ui-actions.mjs";
import { fakeAcCore } from "../ui-fixtures/ac-core.mjs";
import { digitalSteps } from "../ui-fixtures/ac-response.mjs";

export const feature = "AC 스윕에서 드문 결과 보기";
export const expected = "늦게 온 옛 응답은 버리고, 측정하지 못한 점, 정착하지 않은 점, 구간으로 확인한 교차, 확인하지 못한 교차는 이유와 함께 보인다. 교차가 없는 루프는 여유 대신 교차 없음을 보인다";
export const files = [
  "plugin/response.js", "plugin/response-session.jsx", "plugin/response-bode.jsx", "plugin/response-chart.jsx", "plugin/response-compensator.jsx",
];

// The core stands still here, because none of these results can be measured at will.
export async function run(page, work, log, expect, evidence) {
  const steps = digitalSteps();
  const at = type => steps.find(step => step.event.type === type);
  const done = steps.at(-1), confirmed = steps.find(step => step.crossings.some(c => c.status === "confirmed"));
  const core = await fakeAcCore(page, at("startup"));
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const drawing = await start(page, work, "디지털 PWM 동기 벅 컨버터 사본 만들기");
  await button(page, "전체 보기").click();
  const response = page.getByRole("tabpanel", { name: /^응답/ });
  const metric = name => response.locator(`[data-metric="${name}"]`);
  const trust = response.locator(".litzsim-response-trust");
  const chart = response.locator(".litzsim-response-chart > svg");
  await drawing.locator('[data-part="PI_V"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  await expect.poll(() => core.starts.length).toBe(1);

  // An old reply is dropped, and the events in between may never arrive.
  await expect(trust).toContainText("기동");
  await stableFields(response, expect, {
    selector: ".litzsim-response-chart, .litzsim-response-trust, .litzsim-response-hold button",
    actions: [["첫 곡선", async () => {
      core.show(confirmed);
      await expect(metric("위상 여유")).toHaveText("위상 여유 · 지금까지 최소9.0°");
    }]],
  });
  await expect(chart.locator('[data-status="confirmed"]')).toHaveCount(1);
  const gainArrow = chart.locator('[data-margin="gain"] path').first();
  expect(await gainArrow.evaluate(path => path.getTotalLength()), "확인 전 이득 여유 화살표 길이").toBeGreaterThan(0);
  const full = button(response, "전체 보기");
  await response.locator(".litzsim-response-chart").press("+");
  await expect(full).toBeEnabled();
  core.show(at("high"));
  const { reads } = core;
  await expect.poll(() => core.reads).toBeGreaterThan(reads + 4);
  await expect(chart.locator('[data-status="confirmed"]'), "늦게 온 응답").toHaveCount(1);

  const doubtful = structuredClone(done);
  const crossing = kind => doubtful.crossings.find(c => c.kind === kind);
  for (const row of doubtful.rows.slice(-4, -1)) row.reasons = ["unsettled"];
  Object.assign(doubtful.rows[3], { status: "failed", gain_dB: null, phase_deg: null, error: { code: "noResponse", message: "No response." } });
  Object.assign(crossing("phase"), { status: "unchecked", frequency_Hz: null, gainMargin_dB: null, marginPointId: null, diagnostic: "uncertain" });
  Object.assign(doubtful.crossings.at(-1), { status: "range", frequency_Hz: null, range_Hz: [1200, 1700], reasons: ["unsettled"] });
  Object.assign(doubtful.summary, { gainMarginStatus: "unchecked", gainMargin_dB: null, phaseCrossover_Hz: null, gainMarginId: null });
  core.show(doubtful);
  await expect(trust).toContainText("△ 정착하지 않은 점 3개");
  await expect(full, "측정 완료 뒤에도 확대 유지").toBeEnabled();
  await full.click();
  await expect(metric("이득 여유")).toHaveText(/확인 못함$/);
  await expect(chart.locator('[data-status="range"]')).toHaveCount(1);
  await button(response, "이유").click();
  const reasons = page.getByRole("dialog", { name: "믿기 어려운 이유" });
  await expect(reasons).toContainText("−180° 교차 확인 못함");
  await expect(reasons).toContainText("측정하지 못한 점 1개");
  const fits = dialog => expect.poll(() => dialog.evaluate(e => e.scrollWidth <= e.clientWidth)).toBe(true);
  await fits(reasons);
  await shot("1-reasons");
  await page.keyboard.press("Escape");
  const flagged = response.locator('[data-point] path[stroke="var(--id-color-warning)"]').last();
  const point = page.getByRole("dialog", { name: "측정점" });
  const box = await flagged.boundingBox();
  await page.mouse.move(box.x + 5, box.y + 5);
  await page.mouse.down();
  await page.mouse.move(box.x - 24, box.y + 5);
  await page.mouse.move(box.x + 5, box.y + 5);
  await page.mouse.up();
  await expect(point).toBeHidden();
  await flagged.click();
  await expect(point).toContainText("정착하지 않음");
  await fits(point);
  await page.keyboard.press("Escape");

  // A range that holds the smallest margin has no single frequency.
  const ranged = structuredClone(done);
  const least = ranged.crossings.find(c => c.id === ranged.summary.phaseMarginId);
  Object.assign(least, { status: "range", frequency_Hz: null, range_Hz: [9800, 10900] });
  Object.assign(ranged.summary, { phaseMarginStatus: "range", gainCrossover_Hz: null, gainCrossoverRange_Hz: least.range_Hz });
  await button(response, "다시 측정").click();
  await expect.poll(() => core.starts.length).toBe(2);
  core.show(ranged);
  await expect(metric("0 dB 교차")).toHaveText("0 dB 교차 · 3곳 중 여유 최소10.3 kHz → 9.8–10.9 kHz");
  await shot("2-range");

  // A loop that never crosses says so.
  await button(response, "다시 측정").click();
  await expect.poll(() => core.starts.length).toBe(3);
  const low = structuredClone(done);
  for (const row of [...low.rows, ...low.extra]) row.gain_dB -= 60;
  Object.assign(low, { crossings: [], extra: [], summary: { ...low.summary, phaseMarginStatus: "none", gainMarginStatus: "none" } });
  core.show(low);
  for (const name of ["0 dB 교차", "위상 여유", "이득 여유"]) await expect(metric(name)).toHaveText(/교차 없음$/);
  await expect(chart.locator("[data-margin]")).toHaveCount(0);
  await expect(trust).toContainText("완료 · 측정점 21개");
  await shot("3-no-crossing");
  log("Reads " + core.reads);
}
