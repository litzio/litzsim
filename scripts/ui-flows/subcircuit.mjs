import { button, checkTrace, cursorAverage, pageClipboard, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "서브회로 만들기와 내부 편집";
export const expected = "선택한 부하를 서브회로로 묶고 포트 이름·단자 쪽과 내부 저항을 정의의 변수로 바꾸면 인덕터 전류가 바뀐 부하를 따른다";
export const files = [
  "plugin/editor.jsx", "plugin/field-edits.js", "plugin/value-fields.js", "plugin/parts.js", "plugin/subcircuit-view.jsx", "plugin/subcircuits.js", "plugin/schematic.jsx",
  "plugin/properties.jsx", "plugin/rules.js", "plugin/variable-panel.jsx", "plugin/formula.js",
];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  await part("C1").click();
  await part("R1").click({ modifiers: ["Control"] });
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Load");
  await naming.waitFor({ state: "hidden" });
  await expect(part("R1"), "묶은 소자는 바깥 도면에서 빠짐").toHaveCount(0);

  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  const block = canvas.locator('[data-part^="X"]');
  const box = await block.boundingBox();
  await part("VC").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: /^회전/ })).toBeVisible();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2, { button: "right" });
  await expect(page.getByRole("menuitem", { name: "내부 보기" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(block).toHaveAttribute("data-selected", "true");
  await block.dblclick();
  await expect(path.getByText(/\(Load\)$/), "열린 정의").toBeVisible();
  await part("output").dblclick();
  const portEdit = page.getByRole("dialog", { name: "전기 포트 이름 변경" });
  const portName = portEdit.getByRole("textbox", { name: "전기 포트 이름" });
  await expect(portName, "더블클릭한 포트의 이름 칸").toBeFocused();
  expect(await portName.evaluate(input => input.value.slice(input.selectionStart, input.selectionEnd)), "선택된 이름").toBe("output");
  const side = portEdit.getByRole("combobox", { name: "단자 쪽" });
  expect(await side.locator("option").allTextContents()).toEqual(["왼쪽", "오른쪽", "위", "아래"]);
  await page.keyboard.type("Vout");
  await side.selectOption("bottom");
  await portName.press("Enter");
  await expect(portEdit).toBeHidden();
  await expect(part("Vout"), "이름을 바꾼 포트").toBeVisible();
  await part("Vout").dblclick();
  await expect(side, "다시 연 단자 쪽").toHaveValue("bottom");
  await portName.press("Escape");
  await part("R1").click();
  // The definition's own variables, with an error located in the definition.
  await button(circuit, "변수").click();
  const variables = circuit.locator("[data-left-view='variables']");
  await submit(variables.getByRole("textbox", { name: "새 변수 이름" }), "Rin");
  const value = variables.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  await submit(value, "8/이득");
  await expect(variables.getByRole("alert"), "정의 안 수식의 오류 자리").toHaveText("1줄 3번째 글자 · 수식에 쓸 수 없는 글자입니다: 이득");
  await submit(value, "8/2");
  await part("R1").dblclick();
  await submit(page.getByRole("textbox", { name: /^저항 / }), "Rin");
  await variables.locator('[data-variable-row="Rin"]').click();
  await expect(button(variables, "R1 · 저항"), "정의 안의 사용처").toBeVisible();
  await expect(canvas.getByText("4 Ω", { exact: true }), "내부 도면의 저항값").toBeVisible();
  await pageClipboard(page);
  await part("R1").click();
  await canvas.press("Control+c");
  await button(path, "회로").click();
  await expect(path).toBeHidden();
  await expect(part("V1"), "바깥 도면").toBeVisible();

  await canvas.click({ position: { x: 80, y: 80 } });
  await canvas.press("Control+v");
  await expect(canvas.getByText("4 Ω", { exact: true }), "안쪽 변수를 함께 붙인 저항").toBeVisible();
  await expect(variables.locator('[data-variable-row="Rin"]')).toBeVisible();
  await canvas.press("Control+z");
  await expect(variables.locator('[data-variable-row="Rin"]')).toHaveCount(0);
  await expect(part("R1")).toHaveCount(0);

  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
  await button(wave, "커서").click();
  // The 5 V output drives 2.5 A through the original 2 Ω load and 1.25 A through 4 Ω.
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "4 Ω 부하의 평균 전류" }).toBeCloseTo(1.25, 0);
}
