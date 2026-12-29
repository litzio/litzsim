import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "전달함수 대화상자 편집";
export const expected = "분자 계수를 고쳐 적용하면 다시 연 대화상자, 저장한 파일이 새 계수를 쓴다";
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
  await expect(page.locator("[data-hint]")).toContainText("TF1 선택 · 더블클릭 또는 Enter 전달함수 편집");
  await expect(gain).toHaveValue("1");
  await expect(apply, "바꾼 값이 없는 대화상자").toBeDisabled();
  await gain.fill("2.5");
  const name = dialog.locator("[data-name]");
  await name.fill("Filter");
  for (const label of ["이름 표시", "값 표시"]) await dialog.getByRole("checkbox", { name: label }).uncheck();
  const mode = dialog.getByRole("combobox", { name: "입력 방식" });
  const protectedInputs = async () => {
    const inputs = dialog.locator("input:visible:not([readonly])");
    expect(await inputs.count()).toBeGreaterThan(0);
    for (const input of await inputs.all()) await expect(input).toHaveAttribute("data-circuit-draft", "true");
  };
  await protectedInputs();
  await mode.selectOption("preset");
  await dialog.getByRole("combobox", { name: "프리셋" }).selectOption("leadLag");
  await dialog.getByRole("checkbox", { name: /원점 극/ }).click();
  await protectedInputs();
  await mode.selectOption("expression");
  await dialog.getByRole("textbox", { name: /s-수식/ }).fill("1/(s+1)");
  await protectedInputs();
  await mode.selectOption("arrays");
  await dialog.getByRole("textbox", { name: "분자 계수" }).fill("3");
  await protectedInputs();
  await dialog.locator("summary").click();
  const initial = dialog.getByRole("textbox", { name: /초기 상태 벡터/ });
  const original = await initial.inputValue();
  await initial.fill("7");
  await protectedInputs();
  await initial.fill(original);
  await mode.selectOption("coefficients");
  await expect(dialog.getByRole("region", { name: "수식 미리보기" }), "새 계수의 미리보기").toContainText("2.5");
  await apply.click();
  await dialog.waitFor({ state: "hidden" });

  await button(page, "저장").click();
  const file = join(work, "buck-transfer-function.litzsim");
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.Filter?.parameters.numerator.at(-1),
    { message: "파일에 저장된 분자 상수" }).toBe(2.5);
  expect(JSON.parse(readFileSync(file, "utf8")).parts.Filter).toMatchObject({ showName: false, showValue: false });
  await canvas.locator('[data-part="Filter"]').dblclick();
  await expect(name).toHaveValue("Filter");
  await expect(dialog.getByRole("region", { name: "수식 미리보기" })).toContainText("2.5");
  await expect(gain, "다시 연 대화상자의 계수").toHaveValue("2.5");
}
