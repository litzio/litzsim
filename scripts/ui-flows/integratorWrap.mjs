import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkTrace, holdOperation, start, waitForRun } from "../ui-actions.mjs";

export const feature = "적분기 한계 동작과 단상 SOGI-PLL";
export const expected = "상한 inf를 넣고 되돌리며, 새 PI는 제한 없이 시작하고, 무한대 한계에서 순환을 고르면 먼저 고칠 칸을 알리며 되돌리기나 Esc로 버린 뒤 저장되고, 한계 동작을 바꾸거나 되돌리면 도면의 톱니파가 바로 따라 바뀌며, 순환으로 실행한 위상과 추정 주파수를 두 그래프에 표시한다";
export const files = ["plugin/editor.jsx", "plugin/properties.jsx", "plugin/parts.js", "plugin/rules.js", "plugin/schematic.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const canvas = await start(page, work, "단상 SOGI-PLL의 위상 추적 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^sogi-pll\.litzsim(?:,|$)/ });
  await button(circuit, "부품").click();
  await button(circuit, "전체 보기").click();
  await page.screenshot({ path: join(evidence, "circuit.png") });
  await canvas.locator('[data-part="TH"]').dblclick();
  const mode = page.getByRole("combobox", { name: "한계 동작" });
  await expect(mode).toHaveValue("wrap");
  await expect(mode.locator("option")).toHaveText(["제한 (Clamp)", "순환 (Wrap)"]);
  // The sawtooth is the only thin line inside the block.
  const teeth = () => canvas.locator('[data-part="TH"]').evaluate(part => {
    const box = part.getBoundingClientRect();
    return [...part.ownerSVGElement.querySelectorAll('polyline[stroke-width="1"]')].filter(line => {
      const { left, right, top, bottom } = line.getBoundingClientRect();
      return left > box.left && right < box.right && top > box.top && bottom < box.bottom;
    }).length;
  });
  expect(await teeth(), "순환 기호의 톱니파").toBe(1);
  await mode.selectOption("clamp");
  await expect.poll(teeth, { message: "제한으로 바꾼 기호의 톱니파" }).toBe(0);
  await page.screenshot({ path: join(evidence, "clamp-symbol.png") });
  await button(circuit, "되돌리기").click();
  await canvas.locator('[data-part="TH"]').dblclick();
  await expect(mode).toHaveValue("wrap");
  await expect.poll(teeth, { message: "되돌린 순환 기호의 톱니파" }).toBe(1);
  await mode.selectOption("clamp");
  const min = page.locator('[data-parameter="min"]');
  const max = page.locator('[data-parameter="max"]');
  const turn = await max.inputValue();
  await max.fill("2*inf");
  await expect(page.getByText(/상한에는 inf, 하한에는 -inf만 단독으로 입력하세요/), "식에 넣은 inf").toBeVisible();
  await page.screenshot({ path: join(evidence, "inf-expression.png") });
  await max.fill("inf");
  await max.press("Enter");
  await expect(max).toBeHidden();
  await canvas.locator('[data-part="TH"]').dblclick();
  await expect(max).toHaveValue("inf");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await mode.selectOption("wrap");
  await expect(page.getByText("상한을 먼저 숫자로 바꾸세요.", { exact: false }), "먼저 고칠 칸").toBeVisible();
  await expect(mode).toHaveValue("clamp");
  await page.screenshot({ path: join(evidence, "wrap-refused.png") });
  // The refused choice goes first, by undo or Esc. Only the next undo takes back the accepted limit.
  const alerts = page.getByRole("alert");
  await mode.press("Escape");
  await expect(alerts, "Esc로 버린 순환").toHaveCount(0);
  await canvas.locator('[data-part="TH"]').dblclick();
  await mode.selectOption("wrap");
  await expect(alerts).toHaveCount(1);
  await button(circuit, "저장").click();
  await expect(circuit.locator("[data-run-blocked]")).toHaveText("저장 안 함 · TH 한계 동작: 입력 오류");
  await button(circuit, "되돌리기").click();
  await expect(alerts, "되돌리기로 버린 순환").toHaveCount(0);
  await expect(max).toHaveValue("inf");
  await button(circuit, "저장").click();
  await expect.poll(() => JSON.parse(readFileSync(join(work, "sogi-pll.litzsim"), "utf8")).parts.TH.parameters.max,
    { message: "버린 뒤의 저장" }).toBe("inf");
  await button(circuit, "되돌리기").click();
  await canvas.locator('[data-part="TH"]').dblclick();
  await expect(max, "되돌린 상한").toHaveValue(turn);
  await expect(min).toHaveValue("0");
  const area = await canvas.boundingBox();
  await page.mouse.dblclick(area.x + area.width - 80, area.y + 80);
  await page.getByRole("textbox", { name: "삽입할 소자 검색" }).fill("PI");
  await page.keyboard.press("Enter");
  await canvas.locator("[data-part][data-selected]").dblclick();
  await expect(page.locator('[data-parameter="kp"]'), "새 PI의 속성").toBeVisible();
  await expect(min, "새 PI의 하한").toHaveValue("-inf");
  await expect(max, "새 PI의 상한").toHaveValue("inf");
  await page.screenshot({ path: join(evidence, "new-pi.png") });
  await button(page.getByRole("dialog"), "닫기").click();
  await expect(page.locator("[data-edit-fields]")).toBeHidden();
  const pi = canvas.locator('[data-part="PI1"]');
  await pi.click();
  const mirror = await holdOperation(page, "apply", expect);
  await canvas.press("Shift+f");
  const undo = await holdOperation(page, "undo", expect);
  await mirror(async input => {
    // Refuse the mirror so the queued undo will remove the PI instead.
    input.expectedRevision = "stale";
    await canvas.press("Control+z");
    await canvas.locator('[data-part="TH"]').dblclick();
    await expect(mode, "앞선 편집을 기다리는 되돌리기").toBeDisabled();
  });
  await undo(async () => {
    await expect(mode, "PI 추가를 되돌리는 동안 한계 동작 선택 대기").toBeDisabled();
    await page.screenshot({ path: join(evidence, "undo-pending.png") });
  });
  await expect(pi).toHaveCount(0);
  await expect(mode).toBeEnabled();
  await mode.selectOption("wrap");
  await page.screenshot({ path: join(evidence, "properties.png") });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  expect(await teeth(), "실행에 적용된 순환 기호의 톱니파").toBe(1);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · sogi-pll.litzsim" });
  await expect(wave.getByText(/3개 신호 · 원본/)).toBeVisible();
  await button(circuit, "전체 보기").click();
  log(await checkTrace(page, wave, log, "TH_out"));
  await button(wave, "그래프 추가").click();
  await button(wave, "그래프 2에 신호 추가").click();
  await page.getByRole("checkbox", { name: "Hz_out", exact: true }).check();
  await page.keyboard.press("Escape");
  await expect(wave.getByLabel(/^그래프 2:.*Hz_out/)).toBeVisible();
}
