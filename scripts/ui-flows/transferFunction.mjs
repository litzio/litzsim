import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, stableFields, start, waitForRun } from "../ui-actions.mjs";

export const feature = "전달함수 대화상자 편집";
export const expected = "s-수식과 계수 전환, 원문 복원, 검증과 저장, 다시 열기, 서브회로의 계산 기준을 확인한다";
export const files = [
  "plugin/editor.jsx", "plugin/transfer-function-panel.jsx", "plugin/transfer-function.js", "plugin/source-preview.jsx",
  "plugin/formula.js", "plugin/frequency-response.js", "plugin/frequency-response.jsx", "plugin/guidance.jsx",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "전달함수 보상기 벅 컨버터 사본 만들기");
  const file = join(work, "buck-transfer-function.litzsim");
  const saved = () => JSON.parse(readFileSync(file, "utf8"));
  const original = saved().parts.TF1.parameters;
  const part = id => canvas.locator('[data-part="' + id + '"]');
  const dialog = page.getByRole("dialog", { name: "전달함수 편집" });
  const field = name => dialog.getByRole("textbox", { name, exact: true });
  const gain = dialog.getByRole("group", { name: "분자" }).getByRole("textbox", { name: "분자 상수" });
  const formula = field("s-수식");
  const apply = button(dialog, "적용"), cancel = button(dialog, "취소");
  const expression = button(dialog, "s-수식"), coefficients = button(dialog, "계수");
  const up = button(dialog, "차수 높이기"), down = button(dialog, "차수 낮추기");
  const ready = dialog.locator('[data-frequency-preview="ready"]');
  const alert = dialog.getByRole("alert");
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const close = async action => {
    await action();
    await dialog.waitFor({ state: "hidden" });
  };
  const theme = async mode => {
    if (await page.locator("html").getAttribute("data-theme") !== mode) {
      await page.getByRole("button", { name: /^색상 모드/ }).click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    }
  };
  const protectedInputs = async () => {
    const inputs = dialog.locator("input:visible:not([readonly]), textarea:visible");
    expect(await inputs.count()).toBeGreaterThan(0);
    for (const input of await inputs.all()) await expect(input).toHaveAttribute("data-circuit-draft", "true");
  };
  await page.setViewportSize({ width: 1440, height: 900 });
  await theme("light");
  await button(page, "전체 보기").click();
  await part("TF1").dblclick();
  await expect(page.locator("[data-hint]")).toContainText("TF1 선택 · 더블클릭 또는 Enter 전달함수 편집");
  await expect(gain).toHaveValue("1");
  await expect(apply).toBeDisabled();
  await expect(down).toBeDisabled();
  await expect(ready.locator("svg[role=img] path")).toHaveCount(2);
  await expect(ready.locator("line[stroke-dasharray]")).toHaveCount(0);
  await shot("coefficients");
  const selector = '[data-slot=dialog-footer] button, [data-name], summary, [data-value-guidance], figure';

  await stableFields(dialog, expect, { selector, actions: [
    ["수식으로", () => expression.click()],
    ["계수 원문", async () => {
      await expect(formula).toHaveValue("(0.00009362055475993844*s+1)/(0.00001097620297185485*s+1)");
      await expect(ready).toBeVisible();
      await shot("to-expression");
      await coefficients.click();
      await expect(apply).toBeDisabled();
    }],
    ["늦은 요청", async () => {
      const held = await holdOperation(page, "preview", expect);
      await gain.fill("2.5");
      await held(async () => {
        await expect(expression).toBeDisabled();
        await expect(apply).toBeDisabled();
        await expect(dialog.locator('[data-frequency-preview="stale"]')).toBeVisible();
      });
    }],
    ["늦은 응답", () => expect(ready).toContainText("2.5")],
  ] });
  const name = dialog.locator("[data-name]");
  await name.fill("Filter");
  for (const label of ["이름 표시", "값 표시"]) await dialog.getByRole("checkbox", { name: label }).uncheck();
  await protectedInputs();
  await expression.click();
  await expect(formula).toHaveValue(/2\.5/);
  await protectedInputs();
  await coefficients.click();
  await dialog.getByText("초기 상태", { exact: true }).click();
  const initial = dialog.getByRole("textbox", { name: /초기 상태 벡터/ });
  await initial.fill("7");
  await protectedInputs();
  await expect(ready).toContainText("2.5");
  await close(() => apply.click());
  await button(page, "저장").click();
  await expect.poll(() => saved().parts.Filter?.parameters.numerator.at(-1)).toBe(2.5);
  expect(saved().parts.Filter).toMatchObject({ showName: false, showValue: false,
    parameters: { denominator: original.denominator, initialState: [7] } });
  await part("Filter").dblclick();
  await expect(name).toHaveValue("Filter");
  await expect(ready).toContainText("2.5");
  await expect(gain).toHaveValue("2.5");
  await close(() => cancel.click());
  await button(page, "되돌리기").click();
  await part("TF1").waitFor();
  await button(page, "저장").click();
  await expect.poll(() => saved().parts.TF1?.parameters).toEqual(original);

  // A Host dialog is modal. Hit the actual toolbar and tab coordinates while apply is held.
  const circuit = page.getByRole("tabpanel", { name: /^buck-transfer-function/ });
  const tabClose = button(page, "buck-transfer-function.litzsim 닫기");
  const undo = button(page, "되돌리기");
  const targets = [button(page, "저장"), button(page, "실행"), tabClose, undo, part("V1")];
  const boxes = await Promise.all(targets.map(target => target.boundingBox()));
  await part("TF1").dblclick();
  await gain.fill("1.1");
  await expect(apply).toBeEnabled();
  const release = await holdOperation(page, "apply", expect);
  await apply.click();
  await release(async () => {
    await expect(apply).toBeDisabled();
    for (const box of boxes) {
      await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
      await expect(dialog).toBeVisible();
    }
    expect(saved().parts.TF1.parameters).toEqual(original);
    await expect(page.getByRole("progressbar", { name: "해석 진행" })).toHaveCount(0);
  });
  await dialog.waitFor({ state: "hidden" });
  await expect(page.locator("[data-hint]")).toContainText("TF1 선택");
  await button(page, "저장").click();
  await expect.poll(() => saved().parts.TF1.parameters.numerator.at(-1)).toBe(1.1);
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(page, "파형 · buck-transfer-function.litzsim 닫기").click();
  await undo.click();
  await button(page, "저장").click();
  await expect.poll(() => saved().parts.TF1.parameters).toEqual(original);
  await tabClose.click();
  await expect(circuit).toHaveCount(0);
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await part("TF1").waitFor();


  const source = "(1-s*T_d/2)/(1+s*T_d/2)";
  const sheet = saved();
  sheet.variables = { T_d: 75e-6, Gc: source, K: 2 };
  sheet.parts.TF1.parameters = { expression: source };

  sheet.parts.TF2 = { type: "transferFunction", parameters: { numerator: ["T_d*2"], denominator: [1, "T_d"] } };
  sheet.layout.TF2 = { x: 10, y: 16 };
  writeFileSync(file, JSON.stringify(sheet));
  await part("TF2").waitFor();
  await button(page, "전체 보기").click();
  await part("TF2").dblclick();
  await expect(gain).toHaveValue("T_d*2");
  await expression.click();
  await expect(dialog).toContainText("변수 T_d는");
  await coefficients.click();
  await expect(gain).toHaveValue("T_d*2");
  await expect(apply).toBeDisabled();
  await close(() => cancel.click());
  await part("TF1").dblclick();
  await expect(formula).toHaveValue(source);
  await shot("expression");
  await stableFields(dialog, expect, { selector, actions: [
    ["옮김", async () => {
      await coefficients.click();
      await expect(ready).toBeVisible();
      await expect(field("분모 s")).toHaveAttribute("title", "0.0000375");
      await expect(dialog).toContainText("같은 값을 계수로 옮겼습니다. 적용하면 변수 T_d는");
      await shot("moved");
    }],
    ["복원", async () => {
      await expression.click();
      await expect(formula).toHaveValue(source);
      await expect(apply).toBeDisabled();
    }],
    ["빈칸", async () => {
      await formula.fill("");
      await expect(alert).toBeVisible();
      await expect(coefficients).toBeDisabled();
    }],
    ["오류", async () => {
      await formula.fill("1/(s+");
      await expect(alert).toBeHidden();
      await expect(alert).toBeVisible();
      await expect(apply).toBeDisabled();
      await expect(alert).toContainText("여는 괄호");
      await expect(dialog.locator("figure path")).toHaveCount(2);
      await shot("bad");
    }],
    ["긴 식", async () => {
      await formula.fill("tf([1], [1, 2.123456, 3.123456, 4.123456, 5.123456, 6.123456, 7.123456, 8.123456, 9.123456])");
      await expect(ready).toContainText("분모 8차");
      const area = ready.locator("[data-transfer-formula]").first();
      expect(await area.evaluate(node => {
        node.scrollLeft = 100;
        return node.scrollLeft;
      })).toBeGreaterThan(0);
      expect(await dialog.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
      await shot("long");
    }],
    ["여러 변수", async () => {
      await formula.fill("Gc*K/(1+s*T_d)");
      await coefficients.click();
      await expect(dialog).toContainText("변수 Gc, K 외 1개는");
      await expression.click();
      await expect(formula).toHaveValue("Gc*K/(1+s*T_d)");
    }],
    ["s-수식 변수", async () => {
      await formula.fill("Gc");
      await coefficients.click();
      await expect(dialog).toContainText("변수 Gc는");
    }],
    ...Array.from({ length: 7 }, (_, i) => [i + 2 + "차", () => up.click()]),
    ["8차", async () => {
      await expect(up).toBeDisabled();
      await expect(field("분모 s⁸")).toHaveValue("");
      await expect(ready).toContainText("분모 1차");
      await field("분모 s⁸").fill("10n");
      await expect(ready).toContainText("분모 8차");
      await down.click();
      await up.click();
      await expect(field("분모 s⁸")).toHaveValue("10n");
      await expect(ready).toContainText("분모 8차");
      await shot("eighth");
    }],
    ...Array.from({ length: 7 }, (_, i) => [7 - i + "차", () => down.click()]),
  ] });
  await expect(down).toBeDisabled();
  await close(() => page.keyboard.press("Escape"));
  for (const [value, dismiss] of [["", () => button(dialog, "닫기").click()], ["?", () => cancel.click()], ["?", () => page.keyboard.press("Escape")]]) {
    await part("TF1").dblclick();
    await expect(formula).toHaveValue(source);
    await formula.fill(value);
    await close(dismiss);
  }
  await theme("dark");
  await part("TF1").dblclick();
  await shot("dark");
  await formula.fill("Gc");
  await formula.press("End");
  await formula.press("Shift+Enter");
  await expect(formula).toHaveValue("Gc\n");
  await formula.fill("Gc");
  await expect(apply).toBeEnabled();
  await formula.dispatchEvent("keydown", { key: "Enter", isComposing: true });
  await expect(dialog).toBeVisible();
  await formula.fill("Gc ");
  await formula.fill("Gc");
  await close(() => formula.press("Enter"));
  await button(page, "저장").click();
  await expect.poll(() => saved().parts.TF1.parameters).toEqual({ expression: "Gc" });
  await theme("light");
  await part("TF1").dblclick();
  await expect(formula).toHaveValue("Gc");
  await coefficients.click();
  await close(() => apply.click());
  await button(page, "저장").click();
  // Gc uses rational arithmetic: (2 - s*T_d)/2 divided by (2 + s*T_d)/2. No common factor is cancelled.
  await expect.poll(() => saved().parts.TF1.parameters).toEqual({ numerator: [-.00015, 4], denominator: [.00015, 4] });
  await part("TF1").dblclick();
  await expect(gain).toHaveValue("4");
  for (let i = 1; i < 8; i++) await up.click();
  await page.setViewportSize({ width: 640, height: 900 });
  await expect(apply).toBeInViewport();
  await expect(cancel).toBeInViewport();
  await shot("narrow");
  await page.setViewportSize({ width: 480, height: 900 });
  const table = dialog.getByRole("group", { name: "분자" });
  expect(await table.evaluate(row => {
    row.parentElement.scrollLeft = 100;
    return row.parentElement.scrollLeft;
  })).toBeGreaterThan(0);
  expect(await dialog.evaluate(node => node.scrollWidth <= node.clientWidth)).toBe(true);
  await page.setViewportSize({ width: 640, height: 400 });
  await cancel.scrollIntoViewIfNeeded();
  await expect(apply).toBeInViewport();
  await expect(cancel).toBeInViewport();
  await shot("short");
  await close(() => cancel.click());
  await page.setViewportSize({ width: 1440, height: 900 });
  await button(page, "전체 보기").click();
  const definition = { variables: { T_d: 75e-6 }, parts: { TF1: { type: "transferFunction", parameters: { expression: source } } },
    layout: { TF1: { x: 0, y: 0 } }, nets: {} };
  writeFileSync(file, JSON.stringify({ version: 37, simulation: sheet.simulation, subcircuits: { Delay: definition },
    parts: { X1: { type: "subcircuit", definition: "Delay", parameters: { T_d: .001 } } }, layout: { X1: { x: 0, y: 0 } }, nets: {} }));
  await part("X1").waitFor();
  await button(page, "전체 보기").click();
  await part("X1").dblclick();
  await part("TF1").dblclick();
  await expect(ready).toContainText("정의의 기본값 기준");
  await expect(ready).toContainText("37.5");
  await shot("definition");
  await close(() => cancel.click());
}
