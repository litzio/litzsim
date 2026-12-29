import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "소자마다 도면의 값 숨기기";
export const expected = "속성의 값 표시를 끈 R1 값만 숨고 도면 전체 값 표시를 다시 켜도 숨은 채로 남으며 저장 후 다시 연 도면에도 유지된다";
export const files = ["plugin/properties.jsx", "plugin/schematic.jsx"];

export async function run(page, work, log, expect) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const label = id => canvas.locator(`[data-label="${id}"]`);
  const values = canvas.locator('[data-label$=":value"]');
  const valueBox = page.getByRole("checkbox", { name: "값 표시" });
  const select = async id => {
    await button(circuit, "전체 보기").click();
    await canvas.locator(`[data-part="${id}"]`).dblclick();
  };
  await button(circuit, "전체 보기").click();
  await expect(label("R1:value"), "R1 저항값").toBeVisible();
  const all = await values.count();
  log(`value labels ${all}`);

  const hint = circuit.locator("[data-hint]");
  await select("GND");
  await expect(hint).toContainText("GND 선택");
  await expect(hint).not.toContainText("더블클릭");
  await expect(page.getByRole("checkbox", { name: "이름 표시" }), "접지는 열리지 않음").toHaveCount(0);
  await expect(valueBox, "값 라벨이 없는 접지").toHaveCount(0);

  await select("VC");
  await expect(hint).toContainText("VC 선택 · 더블클릭 또는 Enter 이름 변경");
  await page.getByRole("checkbox", { name: "이름 표시" }).uncheck();
  await expect(valueBox, "계측기는 값 라벨이 없음").toHaveCount(0);
  await button(page.getByRole("dialog"), "적용").click();
  await expect(label("VC:id")).toHaveCount(0);
  await select("R1");
  await expect(valueBox).toBeChecked();
  // The checkbox follows the document once the core applies the edit.
  await valueBox.click();
  await expect(valueBox).not.toBeChecked();
  await expect(label("R1:value"), "숨긴 R1 값").toHaveCount(0);
  await expect(label("R1:id"), "R1 이름은 그대로").toBeVisible();
  await expect(label("L1:value"), "다른 소자 값은 그대로").toBeVisible();
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await expect(values).toHaveCount(all - 1);

  // The sheet-wide view hides every value; turning it back on keeps R1 hidden.
  await canvas.press("Control+Shift+Quote");
  await expect(values, "도면 전체 값 표시를 끈 도면").toHaveCount(0);
  await canvas.press("Control+Shift+Quote");
  await expect(values, "다시 켠 도면").toHaveCount(all - 1);
  await expect(label("R1:value")).toHaveCount(0);

  await button(page, "저장").click();
  const file = join(work, "buck.litzsim");
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.R1.showValue,
    { message: "파일에 저장된 R1 값 표시" }).toBe(false);
  expect(JSON.parse(readFileSync(file, "utf8")).parts.VC.showName).toBe(false);
  const tab = page.getByRole("tab", { name: "buck.litzsim", exact: true });
  await tab.waitFor();
  await button(page, "buck.litzsim 닫기").click();
  await tab.waitFor({ state: "detached" });
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await select("R1");
  await expect(valueBox, "다시 연 R1 값 표시").not.toBeChecked();
  await expect(label("R1:value"), "다시 연 도면의 R1 값").toHaveCount(0);
  await expect(values).toHaveCount(all - 1);
}
