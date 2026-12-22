import { button, checkTrace, cursorAverage, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "서브회로 만들기와 내부 편집";
export const expected = "선택한 부하를 서브회로로 묶고 포트 이름·단자 쪽과 내부 저항을 바꾸면 인덕터 전류가 바뀐 부하를 따른다";
export const files = [
  "plugin/editor.jsx", "plugin/field-edits.js", "plugin/value-fields.js", "plugin/parts.js", "plugin/subcircuit-view.jsx", "plugin/subcircuits.js", "plugin/schematic.jsx",
  "plugin/properties.jsx", "plugin/rules.js",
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
  await canvas.locator('[data-part^="X"]').dblclick();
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
  await expect(circuit.getByRole("combobox", { name: "단자 쪽" }), "속성의 단자 쪽").toHaveValue("bottom");
  await part("R1").click();
  await submit(circuit.getByRole("textbox", { name: /^저항 / }), "4");
  await expect(canvas.getByText("4 Ω", { exact: true }), "내부 도면의 저항값").toBeVisible();
  await button(path, "회로").click();
  await expect(path).toBeHidden();
  await expect(part("V1"), "바깥 도면").toBeVisible();

  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
  await button(wave, "커서").click();
  // The 5 V output drives 2.5 A through the original 2 Ω load and 1.25 A through 4 Ω.
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "4 Ω 부하의 평균 전류" }).toBeCloseTo(1.25, 0);
}
