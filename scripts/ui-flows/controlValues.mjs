import { button, stableFields, holdOperation, start, submit } from "../ui-actions.mjs";
import { checkValueDialog } from "./emptyValues.mjs";

export const feature = "제어 회로에서 응답 대기 중 값 편집";
export const expected = "합산기 원래 값 재제출과 샘플러 설정이 순서대로 적용되고 변수 추출이 초점을 뺏지 않는다";
export const files = [
  "plugin/editor.jsx", "plugin/properties.jsx", "plugin/value-fields.js", "plugin/field-edits.js",
  "plugin/extract-variable.jsx", "plugin/extract-variable.js",
];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const changes = [];
  page.on("request", request => {
    if (!request.url().includes("/api/plugins")) return;
    const data = request.postDataJSON();
    if (data?.operation?.endsWith(".apply")) changes.push(data.input.ops);
  });

  await button(page, "전체 보기").click();
  await part("PI_V").dblclick();
  await checkValueDialog(page.locator("[data-edit-fields]"), expect);
  await part("ERR_I").dblclick();
  const dialog = page.getByRole("dialog", { name: "ERR_I 값 편집" });
  const signs = dialog.locator('[data-parameter="inputs"]');
  await expect(signs).toHaveValue("|+-");
  const editing = await holdOperation(page, "apply", expect);
  await submit(signs, "|++");
  await editing(() => submit(signs, "|+-"));
  await expect(dialog).toBeHidden();
  expect(changes.map(ops => ops[0].value)).toEqual(["|++", "|+-"]);
  await part("ERR_I").dblclick();
  await expect(page.locator('[data-parameter="inputs"]')).toHaveValue("|+-");

  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await button(page, "PWM 신호 P").press("Enter");
  await part("PWM1").waitFor();
  await button(page, "전체 보기").click();
  await part("ZOH_V").dblclick();
  const position = page.getByRole("combobox", { name: "샘플링 위치" });
  const reference = page.getByRole("combobox", { name: "기준 PWM" });
  const moving = await holdOperation(page, "apply", expect);
  await stableFields(page.locator("[data-edit-title]"), expect, {
    selector: "button", actions: [["샘플링 위치", () => position.selectOption("onCenter")]],
  });
  await moving(() => reference.selectOption("PWM1"));
  await expect(button(page, "되돌리기")).toBeEnabled();
  expect(changes.slice(-2).map(ops => ops[0].value)).toEqual([
    { mode: "onCenter", pwm: "PWM" }, { mode: "onCenter", pwm: "PWM1" },
  ]);
  await expect(position).toHaveValue("onCenter");
  await expect(reference).toHaveValue("PWM1");

  const current = page.locator('[data-parameter="initialCurrent_A"]');
  const inductance = page.locator('[data-parameter="inductance_H"]');
  const name = page.getByRole("textbox", { name: "변수 이름", exact: true });
  for (const variable of ["pi", "L_ph"]) {
    await part("L1").click({ button: "right" });
    await page.getByRole("menuitem", { name: "값을 변수로 만들기…" }).click();
    const before = changes.length;
    const extraction = await holdOperation(page, "apply", expect);
    await submit(name, variable);
    await extraction(async () => {
      await part("L1").dblclick();
      await current.fill("12k");
    });
    if (variable === "pi") {
      await expect(page.getByText(/^Invalid or reserved variable name/)).toBeVisible();
      await expect(name).toBeVisible();
    } else {
      await expect(name).toBeHidden();
      await expect(inductance).toHaveValue(variable);
    }
    // A successful close can restore focus on the next animation frame.
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => resolve())));
    await expect(current).toBeFocused();
    await expect(current).toHaveValue("12k");
    expect(changes.length).toBe(before + 1);
    await current.press("Escape");
    await part("L1").dblclick();
    await expect(current).toHaveValue("0");
  }
}
