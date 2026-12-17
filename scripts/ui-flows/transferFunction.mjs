import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "전달함수 대화상자 편집";
export const expected = "분자 계수를 고쳐 적용하면 블록 속성과 다시 연 대화상자, 저장한 파일이 새 계수를 쓴다";
export const files = [
  "plugin/editor.jsx", "plugin/transfer-function-panel.jsx", "plugin/transfer-function.js", "plugin/source-preview.jsx",
];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "전달함수 보상기 벅 컨버터 사본 만들기");
  const block = canvas.locator('[data-part="TF1"]');
  const dialog = page.getByRole("dialog", { name: "전달함수 편집" });
  const gain = dialog.getByRole("group", { name: "분자" }).getByRole("textbox", { name: "분자 상수" });
  const apply = button(dialog, "적용");
  await button(page, "전체 보기").click();
  await block.dblclick();
  await expect(gain).toHaveValue("1");
  await expect(apply, "바꾼 값이 없는 대화상자").toBeDisabled();
  await gain.fill("2.5");
  await expect(dialog.getByRole("region", { name: "수식 미리보기" }), "새 계수의 미리보기").toContainText("2.5");
  await apply.click();
  await dialog.waitFor({ state: "hidden" });

  await expect(page.getByRole("region", { name: "전달함수" }), "속성의 전달함수").toContainText("2.5");
  await button(page, "저장").click();
  const file = join(work, "buck-transfer-function.litzsim");
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.TF1.parameters.numerator.at(-1),
    { message: "파일에 저장된 분자 상수" }).toBe(2.5);
  await block.dblclick();
  await expect(gain, "다시 연 대화상자의 계수").toHaveValue("2.5");
}
