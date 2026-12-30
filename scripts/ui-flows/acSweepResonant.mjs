import { copyFileSync } from "node:fs";
import { join } from "node:path";
import { button, chooseFile, start } from "../ui-actions.mjs";

export const feature = "공진 컨버터의 전류 루프와 위상 지령에서 AC 스윕";
export const expected = "고른 PI가 전체 곡선 뒤에도 조정 대상으로 남는다. 출력이 정착하지 않아 멈추면 다른 출력을 골라 다시 잴 수 있고, 해석 간격에 비해 약한 지령은 그 뜻과 할 일을 이유에 적는다";
export const files = ["plugin/response-screen.jsx", "plugin/response-bode.jsx", "plugin/response.js", "plugin/response-compensator.jsx", "plugin/compensator.jsx"];

const wait = { timeout: 60_000 };

export async function run(page, work, log, expect, evidence) {
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  await start(page, work, "새 회로…");
  const file = join(work, "resonant.litzsim");
  copyFileSync(new URL("../../examples/clllc-current-loop.litzsim", import.meta.url), file);
  await button(page.getByRole("tabpanel", { name: /^circuit\.litzsim/ }), "열기…").click();
  await chooseFile(page, file);
  const circuit = page.getByRole("tabpanel", { name: /^resonant/ }), response = page.getByRole("tabpanel", { name: /^응답/ });
  const trust = response.locator(".litzsim-response-trust"), again = button(response, "다시 재기");
  const sweep = async target => {
    await circuit.locator(target).first().click({ button: "right" });
    await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  };
  await button(circuit, "전체 보기").click();

  // The loop also holds a filter that could be tuned. The PI that was picked stays the one to change.
  await sweep('[data-part="PI"]');
  await expect(trust).toContainText("고역 0 / 11점", wait);
  await shot("1-high");
  await expect(trust).toContainText("교차 확인 0 / 1곳", wait);
  await expect(response.getByRole("combobox", { name: "보상기 선택" })).toHaveValue("PI");
  await expect(response.getByRole("textbox", { name: "Kp" })).toBeEnabled();
  await shot("2-curve");
  await expect(response.locator('[data-metric="위상 여유"]')).toHaveText("위상 여유 · 확정85.5°", wait);
  await shot("3-done");

  // The bridge voltage never settles, the sensed current does.
  await sweep('[data-pin="PWM.phase"]');
  await expect(response.getByRole("group", { name: "운전점이 정착하지 않아 재지 않음" })).toContainText("다른 출력을 고르고", wait);
  await expect(again).toBeDisabled();
  await button(response, "직접 선택").click();
  await response.getByRole("combobox", { name: "출력 신호" }).selectOption("CS 감지 전류 (A)");
  await expect(again).toBeEnabled();
  await shot("4-unsettled");
  await response.locator('[aria-haspopup="dialog"]').filter({ hasText: "Hz" }).click();
  const form = page.getByRole("dialog", { name: "측정 조건" });
  for (const [name, value] of [["시작 주파수", "30000"], ["끝 주파수", "30000"], ["교란 크기", "2"]]) await form.getByRole("textbox", { name }).fill(value);
  await button(form, "이 조건으로 재기").click();
  await expect(trust).toContainText("지령 변화가 해석 간격에 비해 작은 점 1개", wait);
  await button(trust, "이유").click();
  await expect(page.getByRole("dialog", { name: "믿기 어려운 이유" })).toContainText("해석 간격을 줄여 다시 재세요");
  await shot("5-weak-command");
}
