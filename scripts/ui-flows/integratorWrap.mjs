import { join } from "node:path";
import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";

export const feature = "적분기 한계 동작과 단상 SOGI-PLL";
export const expected = "멈춤과 되감기를 전환한 뒤 위상과 추정 주파수를 두 그래프에 표시한다";
export const files = ["plugin/properties.jsx", "plugin/parts.js"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const canvas = await start(page, work, "단상 SOGI-PLL의 위상 추적 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "sogi-pll.litzsim", exact: true });
  await button(circuit, "부품").click();
  await button(circuit, "전체 보기").click();
  await page.screenshot({ path: join(evidence, "circuit.png") });
  await canvas.locator('[data-part="TH"]').click();
  const mode = page.getByRole("combobox", { name: "한계 동작" });
  await expect(mode).toHaveValue("wrap");
  const hint = page.getByText(/각도는 하한과 상한/);
  await mode.selectOption("clamp");
  await expect(hint).toBeHidden();
  await mode.selectOption("wrap");
  await expect(hint).toBeVisible();
  await page.screenshot({ path: join(evidence, "properties.png") });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · sogi-pll.litzsim" });
  await expect(wave.getByText(/3개 신호 · 원본/)).toBeVisible();
  await button(circuit, "전체 보기").click();
  log(await checkTrace(page, wave, log, "TH_out"));
  await button(wave, "그래프 추가").click();
  await button(wave, "그래프 2에 신호 추가").click();
  await page.getByRole("checkbox", { name: "Hz_out", exact: true }).check();
  await page.keyboard.press("Escape");
  await expect(wave.getByLabel(/^그래프 2:.*Hz_out/)).toBeVisible();
}
