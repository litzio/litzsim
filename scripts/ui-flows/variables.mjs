import { button, placeResistor, submit } from "../ui-actions.mjs";

export const feature = "회로 변수 추가와 편집";
export const expected = "R1에 연결한 변수를 바꾸면 사용처와 속성의 계산 결과가 갱신된다";
export const files = [
  "plugin/editor.jsx", "plugin/variable-table.jsx", "plugin/properties.jsx",
  "plugin/field-commit.jsx", "plugin/field-edits.js", "plugin/value-fields.js",
];

export async function run(page, work, log, expect) {
  const resistance = await placeResistor(page, work);
  await button(page, "변수").click();
  const table = page.getByRole("table", { name: "회로 변수" });
  await table.getByRole("textbox", { name: "새 변수 이름" }).fill("Load");
  await submit(table.getByRole("textbox", { name: "새 변수 수식 또는 값" }), "120");
  const value = table.getByRole("textbox", { name: "Load 수식 또는 값" });
  await expect(value).toHaveValue("120");
  await submit(resistance, "2*Load");
  await button(table, "R1 · 저항").waitFor();
  await page.getByText("계산 결과 240 Ω", { exact: true }).waitFor();
  await submit(value, "150");
  await expect(page.getByText("계산 결과 300 Ω", { exact: true }), "변경된 R1 계산 결과").toBeVisible();
  await expect(resistance).toHaveValue("2*Load");
}
