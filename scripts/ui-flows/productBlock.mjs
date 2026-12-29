import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "곱셈·나눗셈 배치와 입력 연산 편집";
export const expected = "두 타일이 각자의 초기 연산으로 놓이고, 잘못된 연산은 한국어로 거절되며, 입력 중 실행·저장·되돌리기·선택 변경과 모양 전환 뒤에도 연산과 연결이 맞는다";
export const files = [
  "plugin/editor.jsx", "plugin/parts.js", "plugin/part-tile.jsx", "plugin/properties.jsx", "plugin/value-fields.js",
  "plugin/rules.js", "plugin/schematic.jsx",
];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "분모가 0이 되는 나눗셈 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^divide\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const panel = page.locator("[data-edit-fields]");
  const inputs = panel.getByRole("textbox", { name: "입력 연산" });
  const shape = panel.getByRole("combobox", { name: "모양" });
  const tile = id => circuit.locator(`[data-library="${id}"]`);
  const undo = button(circuit, "되돌리기");
  const stored = id => JSON.parse(readFileSync(join(work, "divide.litzsim"), "utf8")).parts[id].parameters;
  const shot = name => page.screenshot({ path: join(evidence, `${name}.png`) });
  const alert = panel.getByRole("alert");

  // Both tiles place the block they show: by key, by dragging and from the quick insert.
  await expect(tile("multiply")).toContainText("곱셈");
  await expect(tile("divide")).toContainText("나눗셈");
  await tile("divide").press("Enter");
  await part("MUL1").waitFor();
  await part("MUL1").dblclick();
  await expect(inputs).toHaveValue("*/");
  await expect(shape).toHaveValue("rectangular");
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  const area = await canvas.boundingBox();
  const from = await tile("multiply").boundingBox();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(area.x + area.width * 0.75, area.y + area.height * 0.75, { steps: 8 });
  await expect(canvas.locator("[data-ghost]")).toBeVisible();
  await page.mouse.up();
  await part("MUL2").waitFor();
  await part("MUL2").dblclick();
  await expect(inputs).toHaveValue("**");
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await page.mouse.dblclick(area.x + area.width * 0.75, area.y + area.height * 0.25);
  const search = page.getByRole("textbox", { name: "삽입할 소자 검색" });
  await search.fill("divide");
  await expect(page.getByRole("dialog", { name: "빠른 소자 삽입" }).locator("[data-quick-index]")).toHaveText(["나눗셈"]);
  await search.press("Enter");
  await part("MUL3").waitFor();
  await part("MUL3").dblclick();
  await expect(inputs).toHaveValue("*/");
  await button(circuit, "전체 보기").click();
  await shot("placed");
  for (let i = 0; i < 3; i++) await undo.click();
  await expect(part("MUL1")).toHaveCount(0);

  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("*/");
  await expect(panel.getByText("곱셈·나눗셈")).toBeVisible();

  // An invalid list is refused in Korean and stops a save.
  await submit(inputs, "+/");
  await expect(inputs).toHaveAttribute("aria-invalid", "true");
  await expect(alert).toContainText("*, /, |와 양의 정수만 쓸 수 있습니다");
  await button(circuit, "저장").click();
  await expect(circuit.locator("[data-run-blocked]")).toHaveText("저장 안 함 · DIV1 입력 연산: 입력 오류");
  await shot("invalid");
  await inputs.press("Escape");
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("*/");
  // A connected input cannot disappear.
  await submit(inputs, "*");
  await expect(alert).toContainText("DIV1.in2");
  await inputs.press("Escape");

  // Leaving the field with a new list applies it before the action that took the focus.
  await part("DIV1").dblclick();
  await inputs.fill("/*");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("/*");
  await inputs.fill("//");
  await button(circuit, "저장").click();
  await expect.poll(() => stored("DIV1").inputs, { message: "저장한 입력 연산" }).toBe("//");
  // As in every value field, the first click on Undo only applies the new list.
  await part("DIV1").dblclick();
  await inputs.fill("**");
  await undo.click();
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("**");
  await expect(inputs).not.toHaveAttribute("data-circuit-draft");
  await undo.click();
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("//");
  await inputs.fill("**/");
  await part("NUM").click();
  await expect(inputs).toHaveCount(0);
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("**/");
  await button(circuit, "전체 보기").click();
  await shot("three-inputs");
  await undo.click();
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("//");
  await submit(inputs, "|*/");
  await part("DIV1").dblclick();
  await expect(inputs).toHaveValue("|*/");

  // Changing the shape moves the terminals. Undo restores them, with every connection kept.
  const terminals = () => canvas.locator('[data-pin^="DIV1."]').evaluateAll(pins =>
    pins.map(pin => [pin.dataset.pin, pin.getBoundingClientRect().x, pin.getBoundingClientRect().y]));
  const before = await terminals();
  expect(before).toHaveLength(3);
  await shape.selectOption("round");
  await expect.poll(terminals).not.toEqual(before);
  await shot("round");
  await undo.click();
  await part("DIV1").dblclick();
  await expect(shape).toHaveValue("rectangular");
  await expect.poll(terminals).toEqual(before);
  await button(circuit, "다시 실행").click();
  await part("DIV1").dblclick();
  await expect(shape).toHaveValue("round");
  await button(circuit, "저장").click();
  await expect.poll(() => stored("DIV1")).toEqual({ inputs: "|*/", iconShape: "round" });
  const { nets } = JSON.parse(readFileSync(join(work, "divide.litzsim"), "utf8"));
  expect(Object.values(nets).flat().filter(pin => pin.startsWith("DIV1.")).sort()).toEqual(["DIV1.in1", "DIV1.in2"]);
  await button(circuit, "실행").click();
  await waitForRun(circuit);
}
