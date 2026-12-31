import { join } from "node:path";
import { button, stableFields, runAgain, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "변수를 찾아 고치고 다시 실행하기";
export const expected = "찾은 Kp에 값을 세 번 이어 넣어 실행하고, 새 s-수식을 전달함수 블록에 쓰며, 틀린 값이 남으면 실행하지 않고 그 변수를 다시 고른다";
export const files = [
  "plugin/editor.jsx", "plugin/variable-panel.jsx", "plugin/formula-editor.jsx", "plugin/formula.js", "plugin/field-commit.jsx",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "s-수식으로 보상하는 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-s-variables\.litzsim/ });
  const wave = page.getByRole("tabpanel", { name: /^파형 · buck-s-variables/ });
  const panel = circuit.locator("[data-left-view='variables']");
  const row = name => panel.locator(`[data-variable-row="${name}"]`);
  const source = name => panel.getByRole("textbox", { name: name + " 수식 또는 값", exact: true });
  const find = panel.getByRole("textbox", { name: "변수 찾기" });
  const viewport = page.viewportSize();
  const title = circuit.getByRole("heading", { name: "LitzSim", exact: true });
  await expect(title).toBeVisible();
  expect(await title.evaluate(node => node.scrollWidth - node.clientWidth), "제목 전체 표시").toBe(0);
  await page.setViewportSize({ width: 640, height: viewport.height });
  await expect.poll(async () => {
    const run = await button(circuit, "실행").boundingBox();
    const wave = await circuit.locator("[data-open-waveform]").boundingBox();
    return run && wave && Math.abs(run.y - wave.y) <= 0.5;
  }, { message: "긴 실행 설정 옆 파형 단추도 둘째 줄에 표시" }).toBe(true);
  await page.setViewportSize(viewport);
  await button(circuit, "전체 보기").click();
  await button(circuit, "변수").click();

  await row("Gc").click();
  await expect(panel.getByRole("img", { name: "조판된 s-수식" })).toBeVisible();
  const gc = source("Gc");
  const original = await gc.inputValue();
  // Line wrapping and moving to the full-width editor are covered separately by variableInline.
  await stableFields(row("Gc"), expect, { selector: "textarea, button[aria-label]", actions:
    [original, "", "?", "1+2", original].map(value => [value, () => gc.fill(value)]) });
  await gc.press("Escape");

  // Find once. After each run the value is still selected, so only the next value is typed.
  await find.click();
  await page.keyboard.type("kp");
  await page.keyboard.press("Enter");
  for (const [index, value] of ["0.03", "0.04", "0.05"].entries()) {
    await expect(source("Kp"), `${index + 1}번째 값을 칠 칸`).toBeFocused();
    await page.keyboard.type(value);
    await expect(source("Kp"), "이전 값을 바꿔 넣음").toHaveValue(value);
    if (index !== 1) await page.keyboard.press("Enter");
    if (index) await runAgain(circuit, wave);
    else {
      await button(circuit, "실행").click();
      await waitForRun(circuit);
      await wave.waitFor();
    }
    await expect(source("Kp"), "실행하면서 적용한 값").not.toHaveAttribute("data-circuit-draft");
    await expect(find, "찾은 글자를 지우지 않음").toHaveValue("kp");
  }

  // Define an s-expression, use it in the block, then reach the block from the variable.
  await find.fill("");
  await panel.getByRole("textbox", { name: "새 변수 이름" }).click();
  await page.keyboard.type("Gnew");
  await page.keyboard.press("Tab");
  await page.keyboard.type("Kp + 2*Ki/s");
  await page.keyboard.press("Enter");
  await expect(row("Gnew"), "s-수식의 차수").toContainText("1차");
  await canvas.locator('[data-part="TF1"]').dblclick();
  const dialog = page.getByRole("dialog", { name: "전달함수 편집" });
  await dialog.getByRole("textbox").first().fill("Gnew*Gf");
  await button(dialog, "적용").click();
  await dialog.waitFor({ state: "hidden" });
  await canvas.locator('[data-part="R1"]').click();
  await row("Gnew").click();
  await expect(panel.getByRole("img", { name: "조판된 s-수식" })).toBeVisible();
  await panel.getByRole("list", { name: "직접 사용처" }).getByRole("button", { name: /^TF1/ }).click();
  await expect(circuit.locator('[data-part="TF1"][data-selected]'), "사용하는 블록을 도면에서 고름").toBeVisible();

  // A wrong value keeps blocking the run after another variable is selected.
  await submit(source("Gnew"), "Kp + 이득/s");
  await expect(source("Gnew")).toHaveAttribute("aria-invalid", "true");
  await row("Ki").click();
  await expect(row("Gnew"), "목록의 오류 표시").toContainText("오류");
  await button(circuit, "실행").click();
  await expect(source("Gnew"), "실행하지 않고 틀린 변수를 고름").toHaveValue("Kp + 이득/s");
  await expect(button(circuit, "실행"), "실행하지 않음").toBeVisible();
  await source("Gnew").press("Escape");
  await expect(source("Gnew")).toHaveValue("Kp + 2*Ki/s");
  await runAgain(circuit, wave);
  await button(page, "파형 · buck-s-variables.litzsim 닫기").click();
  await wave.waitFor({ state: "detached" });
  const finish = circuit.locator("[data-run-finish]");
  await expect(finish).toHaveText(/^완료 · .+/);
  await expect(circuit.getByText(/buck-s-variables.litzsim · 저장하지 않은 변경/)).toBeVisible();
  for (const width of [1440, 640]) {
    await page.setViewportSize({ width, height: viewport.height });
    await expect.poll(() => title.evaluate(node => node.scrollWidth - node.clientWidth),
      { message: "저장하지 않은 변경이 있는 회로 제목 전체 표시" }).toBe(0);
    const run = await button(circuit, "실행").boundingBox();
    const waveButton = await circuit.locator("[data-open-waveform]").boundingBox();
    expect(Math.abs(waveButton.y - run.y), "완료 표시 뒤에도 같은 줄").toBeLessThanOrEqual(0.5);
    expect(await finish.evaluate(node => node.scrollWidth - node.clientWidth), "걸린 시간 전체 표시").toBe(0);
    const clipped = await finish.evaluate(node => {
      const sample = node.cloneNode();
      Object.assign(sample.style, { position: "absolute", visibility: "hidden" });
      node.parentElement.append(sample);
      const overflow = ["완료 · 0.9초", "완료 · 12.3초", "완료 · 1분 23초"].filter(text => {
        sample.textContent = text;
        return sample.scrollWidth > sample.clientWidth;
      });
      sample.remove();
      return overflow;
    });
    expect(clipped, "완료와 시간 표시 폭").toEqual([]);
    await page.screenshot({ path: join(evidence, "completed-" + width + ".png") });
  }
}
