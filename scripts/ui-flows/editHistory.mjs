import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, composeHangul, placeResistor, submit } from "../ui-actions.mjs";

export const feature = "저항 배치와 값 편집·되돌리기·다시 실행·저장";
export const expected = "Enter로 적용한 470 Ω을 되돌리면 기본값이 되고 다시 실행한 값이 파일과 다시 연 탭에 남는다";
export const files = [
  "plugin/editor.jsx", "plugin/part-tile.jsx", "plugin/parts.js", "plugin/schematic.jsx",
  "plugin/properties.jsx", "plugin/field-commit.jsx", "plugin/field-edits.js", "plugin/value-fields.js",
];

export async function run(page, work, log, expect) {
  const resistance = await placeResistor(page, work);
  await expect(resistance).toHaveValue("1k");
  const name = page.locator('input[data-name="R1"]');
  let renames = 0;
  page.on("request", request => {
    if (request.url().includes("/api/plugins") && request.postDataJSON()?.input?.ops?.some(op => op.op === "rename")) renames++;
  });
  await composeHangul(name, expect);
  await name.press("Escape");
  await expect(name).toHaveValue("R1");
  await submit(resistance, "470");
  // Clicking Undo would also commit on blur. Check the drawing while the field still has focus.
  const drawing = page.getByRole("application", { name: "회로도 편집 영역" });
  await expect(drawing.getByText("470 Ω", { exact: true }), "Enter로 도면에 저항값 적용").toBeVisible();
  expect(renames, "조합 중 이름 변경 요청").toBe(0);
  await button(page, "되돌리기").click();
  await expect(resistance, "되돌린 저항").toHaveValue("1k");
  await button(page, "다시 실행").click();
  await expect(resistance, "다시 실행한 저항").toHaveValue("470");
  await button(page, "저장").click();
  const file = join(work, "circuit.litzsim");
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.R1?.parameters.resistance_ohm,
    { message: "파일에 저장된 R1 저항" }).toBe(470);

  const tab = page.getByRole("tab", { name: "circuit.litzsim", exact: true });
  await tab.waitFor();
  await button(page, "circuit.litzsim 닫기").click();
  await tab.waitFor({ state: "detached" });
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await drawing.locator('[data-part="R1"]').click();
  await expect(resistance, "다시 연 R1 저항").toHaveValue("470");
}
