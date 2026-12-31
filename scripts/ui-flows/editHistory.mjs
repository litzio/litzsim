import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, composeHangul, holdOperation, placeResistor, submit } from "../ui-actions.mjs";

export const feature = "저항 배치와 값 편집·되돌리기·다시 실행·저장";
export const expected = "Enter로 적용한 470 Ω을 되돌리면 기본값이 되고 다시 실행한 값이 파일과 다시 연 탭에 남는다";
export const files = [
  "plugin/editor-commands.js", "plugin/screen.jsx", "plugin/editor.jsx", "plugin/part-tile.jsx", "plugin/parts.js", "plugin/schematic.jsx",
  "plugin/properties.jsx", "plugin/field-commit.jsx", "plugin/field-edits.js", "plugin/value-fields.js",
];

export async function run(page, work, log, expect) {
  const resistance = await placeResistor(page, work);
  await expect(resistance).toHaveValue("1k");
  const drawing = page.getByRole("application", { name: "회로도 편집 영역" });
  const part = drawing.locator('[data-part="R1"]');
  const name = page.locator('input[data-name="R1"]');
  let renames = 0;
  page.on("request", request => {
    if (request.url().includes("/api/plugins") && request.postDataJSON()?.input?.ops?.some(op => op.op === "rename")) renames++;
  });
  await composeHangul(name, expect);
  await composeHangul(name, expect, "Escape");
  await expect(name).toBeFocused();
  await name.press("Escape");
  await expect(name).toBeHidden();
  await expect(drawing).toBeFocused();
  await part.dblclick();
  await expect(name).toHaveValue("R1");
  await submit(resistance, "470");

  await expect(drawing.getByText("470 Ω", { exact: true }), "Enter로 도면에 저항값 적용").toBeVisible();
  expect(renames, "조합 중 이름 변경 요청").toBe(0);
  await button(page, "되돌리기").click();
  await part.dblclick();
  await expect(resistance, "되돌린 저항").toHaveValue("1k");
  const popup = page.getByRole("dialog", { name: "R1 값 편집" });
  const field = popup.getByRole("textbox", { name: /^저항 / });
  const first = await holdOperation(page, "apply", expect);
  let restoring;
  await submit(field, "2200");
  await first(async () => {
    restoring = await holdOperation(page, "undo", expect);
    await field.press("Escape");
  });
  await restoring(() => submit(field, "3300"));
  await expect(popup).toBeHidden();
  await part.dblclick();
  await expect(resistance).toHaveValue("1k");
  await expect(button(page, "다시 실행"), "Esc 전의 다시 실행 이력").toBeEnabled();
  const redoing = await holdOperation(page, "redo", expect);
  await button(page, "다시 실행").click();
  await redoing(async () => {
    await part.dblclick();
    await expect(resistance).toHaveValue("1k");
  });
  await expect(resistance, "다시 실행한 저항").toHaveValue("470");
  await name.fill("Load");
  await name.press("Tab");
  await expect(drawing.locator('[data-part="Load"]')).toBeVisible();
  await expect(page.locator('input[data-name="Load"]')).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(part).toHaveAttribute("data-selected", "true");
  await expect(drawing).toBeFocused();
  const close = button(page, "circuit.litzsim 닫기");
  await expect(page.getByRole("tab", { name: /circuit\.litzsim, 저장하지 않은 변경 사항/ })).toBeVisible();
  await button(page, "저장").click();
  const file = join(work, "circuit.litzsim");
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.R1?.parameters.resistance_ohm,
    { message: "파일에 저장된 R1 저항" }).toBe(470);

  const tab = page.getByRole("tab", { name: "circuit.litzsim", exact: true });
  await tab.waitFor();
  await close.click();
  await tab.waitFor({ state: "detached" });
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await part.dblclick();
  await expect(resistance, "다시 연 R1 저항").toHaveValue("470");

  const pending = await holdOperation(page, "apply", expect);
  await submit(field, "2200");
  await pending(() => submit(field, "3300"));
  await expect(popup).toBeHidden();
  await part.dblclick();
  await expect(resistance).toHaveValue("3.3k");

  const applying = await holdOperation(page, "apply", expect);
  await submit(field, "2200");
  await applying(() => field.fill("4400"));
  await expect(drawing.getByText("2.2 kΩ", { exact: true })).toBeVisible();
  const refusal = await holdOperation(page, "undo", expect);
  await field.press("Escape");
  // Supply a stale revision so the real core refuses the undo.
  await refusal(input => { input.expectedAfter = input.expectedBefore; });
  await expect(button(page, "되돌리기")).toBeEnabled();
  await expect(field).toHaveValue("4400");
  await field.press("Enter");
  await expect(popup).toBeHidden();
  await part.dblclick();
  await expect(resistance).toHaveValue("4.4k");

  const dismiss = button(popup, "닫기");
  const saving = await holdOperation(page, "apply", expect);
  await field.fill("unknownVariable");
  await dismiss.click();
  await saving(() => button(page, "저장").click());
  await expect(popup).toBeHidden();
  await expect(tab).toBeVisible();
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.R1.parameters.resistance_ohm).toBe(4400);

  await part.dblclick();
  const changing = await holdOperation(page, "apply", expect);
  await field.fill("3300");
  await dismiss.click();
  await changing(async () => {
    await drawing.click({ position: { x: 20, y: 20 } });
    await expect(button(page, "되돌리기")).toBeDisabled();
  });
  await button(page, "되돌리기").click();
  await expect(drawing.getByText("4.4 kΩ", { exact: true })).toBeVisible();
  await part.dblclick();
  const closing = await holdOperation(page, "apply", expect);
  await field.fill("2200");
  await dismiss.click();
  await closing(async () => {
    await close.click();
    await button(page.getByRole("dialog").filter({ hasNot: field }), "저장").click();
  });
  await expect(drawing).toBeHidden();
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.R1.parameters.resistance_ohm).toBe(2200);
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await part.dblclick();
  await submit(field, "4400");
  await expect(popup).toBeHidden();
  await part.dblclick();

  // Closing an unsaved Host tab must invoke the editor's save callback.
  await close.click();
  await button(page.getByRole("dialog"), "저장").click();
  await expect(page.getByRole("dialog")).toBeHidden();
  await expect(drawing).toBeHidden();
  await expect.poll(() => JSON.parse(readFileSync(file, "utf8")).parts.R1.parameters.resistance_ohm).toBe(4400);
}
