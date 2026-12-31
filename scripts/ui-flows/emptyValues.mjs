import { join } from "node:path";
import { button, holdOperation, stableFields, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "지운 값과 기본값";
export const expected = "블록 값·저장 간격은 기본값으로 돌아가고 DCR은 기본값으로 채워지며, 빈 저항은 실행을 막지만 ×나 도면으로 닫으면 이전 값을 유지한다";
export const files = [
  "plugin/editor.jsx", "plugin/editor-commands.js", "plugin/properties.jsx", "plugin/field-edits.js", "plugin/field-commit.jsx",
  "plugin/guidance.jsx", "plugin/source-preview.jsx", "plugin/value-fields.js", "plugin/extract-variable.js",
];

export async function checkValueDialog(panel, expect) {
  const input = panel.locator("input[data-parameter]").first();
  await stableFields(panel.locator('xpath=ancestor::*[@role="dialog"][1]'), expect, { input });
  await input.press("Escape");
  await expect(panel).toBeHidden();
}

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const panel = page.locator("[data-edit-fields]");
  const field = name => panel.locator(`[data-parameter="${name}"]`);
  const undo = button(circuit, "되돌리기");
  const blocked = circuit.locator("[data-run-blocked]");
  const starts = [];
  const saves = [];
  page.on("request", request => {
    if (!request.url().includes("/api/plugins")) return;
    const { operation, input } = request.postDataJSON() ?? {};
    if (operation?.endsWith(".start")) starts.push(input.document);
    if (operation?.endsWith(".save")) saves.push(input.document);
  });
  async function shot(name) {
    for (const [width, height] of [[1920, 1080], [1366, 768]]) {
      await page.setViewportSize({ width, height });
      await page.screenshot({ path: join(evidence, `${name}-${width}x${height}.png`) });
    }
  }

  // A setting that can be left out goes back to its hint.
  const outputStep = field("outputStep_s");
  await button(circuit, "실행 설정").click();
  await submit(outputStep, "1u");
  await expect(undo).toBeEnabled();
  await button(circuit, "실행 설정").click();
  await submit(outputStep, "");
  await button(circuit, "실행 설정").click();
  await expect(outputStep).not.toHaveAttribute("data-circuit-draft");
  await expect(outputStep).toHaveValue("");
  await expect(outputStep).toHaveAttribute("placeholder", "모든 스텝");
  await expect(panel.getByRole("alert")).toHaveCount(0);
  await shot("output-step");
  await undo.click();
  await button(circuit, "실행 설정").click();
  await expect(outputStep, "되돌린 저장 간격").toHaveValue("1µ");
  await undo.click();
  // A required one stops the run and has no button.
  await button(circuit, "실행 설정").click();
  const stopTime = field("stopTime_s");
  const originalStop = await stopTime.inputValue();
  await stopTime.fill("");
  await stableFields(circuit, expect, {
    selector: 'button[title="Ctrl+Z"], button[aria-label="실행 설정"], [data-open-waveform], footer',
    actions: [["실행 거절", () => button(circuit, "실행").click()]],
  });
  await expect(blocked).toHaveText("실행 안 함 · 종료 시각: 비어 있음");
  await expect(circuit.locator("footer").getByRole("status").filter({ hasText: "실행 안 함" })).toHaveCount(1);
  await expect(circuit.getByText("실행 안 함", { exact: true })).toBeVisible();
  await expect(panel.locator("[data-fill-default]")).toHaveCount(0);
  await stopTime.press("Escape");
  await button(circuit, "실행 설정").click();
  await expect(stopTime).toHaveValue(originalStop);
  await expect(blocked).toHaveCount(0);

  // A secondary value is filled in when the field is left, never while typing.
  await part("L1").dblclick();
  const dcr = field("dcr_ohm");
  await submit(dcr, "50m");
  await part("L1").dblclick();
  await dcr.fill("");
  await expect(dcr).toHaveValue("");
  await part("C1").dblclick();
  await expect(field("capacitance_F")).toBeVisible();
  await part("L1").dblclick();
  await expect(dcr, "채워진 DCR").toHaveValue("0");
  await dcr.focus();
  await shot("dcr");
  await undo.click();
  await part("L1").dblclick();
  await expect(dcr, "되돌린 DCR").toHaveValue("50m");

  const close = button(panel, "닫기");
  const hint = circuit.locator("[data-hint]");
  const resistance = field("resistance_ohm");
  const fill = panel.getByRole("button", { name: "기본값 1k 넣기", exact: true });
  await close.click();
  await button(circuit, "실행 설정").click();
  await stopTime.fill("");
  await close.click();
  await expect(panel).toBeHidden();
  await button(circuit, "실행 설정").click();
  await expect(stopTime).toHaveValue(originalStop);
  await close.click();
  for (const id of ["R1", "D1", "V1"]) {
    const preview = id === "V1" && await holdOperation(page, "sourcePreview", expect);
    await part(id).dblclick();
    if (preview) await stableFields(panel, expect, { actions: [["출력 미리보기", async () => {
      await preview(async () => {});
      await expect(panel.locator("[data-source-preview]")).toBeVisible();
    }]] });
    await checkValueDialog(panel, expect);
  }

  await part("R1").dblclick();
  await resistance.fill("25k");
  await resistance.press("Tab");
  await expect(resistance).not.toHaveAttribute("data-circuit-draft");
  await resistance.press("End");
  for (let i = 0; i < 3; i++) await resistance.press("Backspace");
  await expect(resistance).toHaveValue("");
  await canvas.click({ position: { x: 20, y: 20 } });
  await expect(panel).toBeHidden();
  await expect(hint).toHaveText("R1 저항: 비어 있어 이전 값(25k)을 유지했습니다");
  await undo.click();
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("Rload");
  const name = panel.locator("[data-name]");
  await resistance.fill("12");
  await name.fill("C1");
  await close.click();
  await expect(panel).toBeHidden();
  await expect(hint).toContainText("이전 이름(R1)");
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("12");
  await close.click();
  await undo.click();

  const themeButton = page.getByRole("button", { name: /^색상 모드/ });
  for (const mode of ["light", "dark"]) {
    await page.setViewportSize({ width: 1440, height: 900 });
    if (mode === "dark") await themeButton.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    const capture = name => page.screenshot({ path: join(evidence, `${name}-${mode}.png`) });
    await part("R1").dblclick();
    await expect(hint).toHaveText("R1 편집 중 · Enter나 닫기로 적용, Esc로 취소");
    await expect(close).toHaveAttribute("title", "닫기 · 바꾼 값을 적용합니다 (취소는 Esc)");
    await resistance.fill("");
    expect(await fill.count()).toBe(0);
    await expect(fill).toBeVisible();
    await capture("empty");
    await resistance.fill("inf");
    expect(await fill.count()).toBe(0);
    await expect(panel.getByRole("alert")).toContainText("inf");
    const message = panel.locator("[data-value-guidance] [title]");
    await expect(message).toHaveAttribute("title", await message.textContent());
    expect(await message.evaluate(element => element.scrollWidth > element.clientWidth)).toBe(true);
    await capture("long");
    if (mode === "light") {
      await page.setViewportSize({ width: 640, height: 720 });
      await expect(close).toBeInViewport();
      await capture("narrow");
      await page.setViewportSize({ width: 1440, height: 900 });
    }
    await resistance.fill("");
    await close.click();
    await expect(panel).toBeHidden();
    await expect(hint).toHaveText("R1 저항: 비어 있어 이전 값(Rload)을 유지했습니다");
    await capture("closed");
  }
  await themeButton.click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("Rload");
  await resistance.fill("");
  await resistance.press("Enter");
  await expect(fill).toBeVisible();
  await shot("resistance");
  await part("C1").dblclick();
  await expect(field("capacitance_F")).toBeVisible();
  await close.click();
  await expect(panel).toBeHidden();
  await button(circuit, "저장").click();
  await expect.poll(() => saves.at(-1)?.parts.R1.parameters.resistance_ohm).toBe("Rload");
  await expect(blocked).toHaveCount(0);
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("Rload");
  await resistance.fill("");
  await button(circuit, "실행").click();
  await expect(blocked).toHaveText("실행 안 함 · R1 저항: 비어 있음");
  await expect(resistance, "막은 값의 칸").toBeFocused();
  await expect(resistance).toHaveValue("");
  for (const width of [1440, 640]) {
    await page.setViewportSize({ width, height: 900 });
    expect(await blocked.evaluate(node => node.scrollWidth - node.clientWidth), "거절 이유 전체 표시").toBe(0);
    await page.screenshot({ path: join(evidence, "blocked-" + width + ".png") });
  }
  await shot("blocked");
  await button(page, "색상 모드: 라이트").click();
  await expect(blocked).toHaveText("실행 안 함 · R1 저항: 비어 있음");
  await shot("blocked-dark");
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  await expect(async () => {
    await theme.click();
    await expect(theme).toHaveAccessibleName("색상 모드: 라이트", { timeout: 500 });
  }).toPass();
  await button(circuit, "저장").click();
  await expect(blocked).toHaveText("저장 안 함 · R1 저항: 비어 있음");
  expect(starts, "막힌 실행").toHaveLength(0);
  await undo.click();
  await expect(resistance, "비우기 전의 저항").toHaveValue("Rload");
  await expect(blocked).toHaveCount(0);

  // The value popover follows the same rules.
  await close.click();
  await part("R1").dblclick();
  const popover = page.getByRole("dialog", { name: "R1 값 편집" });
  const popoverValue = popover.locator('[data-parameter="resistance_ohm"]');
  await popoverValue.fill("");
  await popoverValue.press("Enter");
  await expect(popover.getByRole("button", { name: "기본값 1k 넣기", exact: true })).toBeVisible();
  await shot("popover");
  await button(circuit, "실행").click();
  await expect(blocked).toHaveText("실행 안 함 · R1 저항: 비어 있음");
  await popoverValue.press("Escape");
  await expect(popover).toBeHidden();
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("Rload");
  await expect(blocked).toHaveCount(0);

  await resistance.fill("");
  await resistance.press("Enter");
  await fill.click();
  await expect(resistance).toHaveValue("1k");

  // A block's variable goes back to its definition.
  await part("R1").click();
  await part("GND").click({ modifiers: ["Control"] });
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Load");
  await naming.waitFor({ state: "hidden" });
  const block = canvas.locator('[data-part^="X"]');
  await block.dblclick();
  await part("R1").click();
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "값을 변수로 만들기…" }).click();
  await submit(page.getByRole("textbox", { name: "변수 이름" }), "Rload");
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("Rload");
  await button(circuit.getByRole("navigation", { name: "회로 경로" }), "회로").click();
  await block.click();
  const variable = field("Rload");
  await canvas.press("Enter");
  await expect(variable).toHaveAttribute("placeholder", "기본값 1k");
  await checkValueDialog(panel, expect);
  await canvas.press("Enter");
  await submit(variable, "4");
  await expect(panel).toBeHidden();
  await canvas.press("Enter");
  await expect(variable).toHaveValue("4");
  await submit(variable, "");
  await expect(panel).toBeHidden();
  await canvas.press("Enter");
  await expect(variable).toHaveValue("");
  await expect(variable).not.toHaveAttribute("data-circuit-draft");
  await expect(variable).toHaveAttribute("placeholder", "기본값 1k");
  await expect(panel.getByRole("alert")).toHaveCount(0);
  await shot("block");
  await undo.click();
  await expect(panel).toBeHidden();
  await canvas.press("Enter");
  await expect(variable, "되돌린 블록 값").toHaveValue("4");
  await submit(variable, "");
  await expect(panel).toBeHidden();
  await canvas.press("Enter");
  await expect(variable).toHaveValue("");
  const pending = await holdOperation(page, "apply", expect);
  await variable.fill("unknownVariable");
  await close.click();
  await pending(() => button(circuit, "실행").click());
  await expect(panel).toBeHidden();
  await waitForRun(circuit);
  expect(starts).toHaveLength(1);
  expect(starts[0].subcircuits.Load.variables.Rload, "단추로 넣은 저항").toBe(1000);
  expect(starts[0].parts.L1.parameters.dcr_ohm).toBe("50m");
}
