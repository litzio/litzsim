import { button, start } from "../ui-actions.mjs";

export const feature = "도면 전체 값 표시 켜기·끄기";
export const expected = "우클릭 메뉴와 Ctrl+Shift+'로 소자 값 라벨만 숨기고 다시 보이며 이름·네트 라벨은 그대로다";
export const files = ["plugin/editor.jsx", "plugin/rules.js", "plugin/schematic.jsx"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const label = id => canvas.locator(`[data-label="${id}"]`);
  await button(page, "전체 보기").click();
  await expect(label("PI_I:value"), "PI 계수").toHaveText("0.262+823/s");
  await expect(label("LOAD:value"), "계단의 전후 값과 시각").toHaveText("2.5→1.667 @6 ms");
  const values = await canvas.locator('[data-label$=":value"]').count();
  log(`value labels ${values}`);

  const box = await canvas.boundingBox();
  await page.mouse.click(box.x + 12, box.y + 12, { button: "right" });
  await page.getByRole("menuitem", { name: "값 표시 (Ctrl+Shift+')" }).click();
  await expect(canvas.locator('[data-label$=":value"]'), "값 표시를 끈 도면").toHaveCount(0);
  await expect(label("PI_I:id"), "이름은 그대로").toBeVisible();
  await expect(label("Tag_gate_1:id"), "네트 라벨은 그대로").toBeVisible();

  await canvas.press("Control+Shift+Quote");
  await expect(canvas.locator('[data-label$=":value"]'), "단축키로 다시 켠 값").toHaveCount(values);
}
