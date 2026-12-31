import { copyFileSync } from "node:fs";
import { join } from "node:path";
import { button, chooseFile, start } from "../ui-actions.mjs";

export const feature = "공진 컨버터의 전류 루프와 위상 지령에서 AC 스윕";
export const expected = "고른 PI가 전체 곡선 뒤에도 조정 대상으로 남는다. 0인 지령은 주입 크기를 묻고, 해석 간격에 비해 약한 지령은 그 뜻과 할 일을 이유에 적는다";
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
  const trust = response.locator(".litzsim-response-trust");
  const sweep = async target => {
    await circuit.locator(target).first().click({ button: "right" });
    await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  };
  await button(circuit, "전체 보기").click();

  // The loop also holds a filter that could be tuned. The PI that was picked stays the one to change.
  await sweep('[data-part="PI"]');
  await expect(trust).toContainText("고주파 0 / 11점", wait);
  await shot("1-high");
  await expect(trust).toContainText("교차점 확인 0 / 1곳", wait);
  await expect(response.getByRole("combobox", { name: "보상기 선택" })).toHaveValue("PI");
  await expect(response.getByRole("textbox", { name: "Kp" })).toBeEnabled();
  await shot("2-curve");
  await expect(response.locator('[data-metric="위상 여유"]')).toHaveText("위상 여유 · 확정85.5°", wait);
  await shot("3-done");

  // A phase command of zero gives no size to start from.
  await sweep('[data-pin="PWM.phase"]');
  await button(response.getByRole("group", { name: "주입 크기를 정할 수 없음" }), "주입 크기 입력").click(wait);
  const form = page.getByRole("dialog", { name: "측정 조건" });
  for (const [name, value] of [["시작 주파수", "30000"], ["끝 주파수", "30000"], ["주입 크기", "2"]]) await form.getByRole("textbox", { name }).fill(value);
  await button(form, "이 조건으로 측정").click();
  await expect(trust).toContainText("지령 변화가 해석 간격에 비해 작은 점 1개", wait);
  await button(trust, "이유").click();
  await expect(page.getByRole("dialog", { name: "믿기 어려운 이유" })).toContainText("해석 간격을 줄여 다시 측정하세요");
  await shot("4-weak-command");
}
