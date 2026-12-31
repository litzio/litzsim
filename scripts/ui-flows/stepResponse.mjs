import { copyFileSync } from "node:fs";
import { join } from "node:path";
import { checkResponseZoom, responseSizes, button, checkRunRefresh, checkCurves, chooseFile, openRuns, runPicker, start, submit, stableFields } from "../ui-actions.mjs";

export const feature = "응답 탭의 계단 응답 실행과 중지";
export const expected = "AC 스윕 없이도 실행되어 주기 평균과 편차가 그려지고 원본 파형이 열리며, 보기를 오가도 조건이 남고 긴 관찰을 중지하면 중지됨으로 끝난다. 서브회로 정의 안의 PI를 바꾼 비교는 실행 표에 정의 이름과 함께 한 번만 나오고, 루프가 없는 회로는 이유를 말한다";
export const files = [
  "plugin/response-zoom.jsx",
  "plugin/editor.jsx", "plugin/ac-editor.jsx", "plugin/response-screen.jsx", "plugin/response-step.jsx", "plugin/response-step-chart.jsx",
  "plugin/response-compensator.jsx", "plugin/response-conditions.jsx", "plugin/response-parts.jsx", "plugin/step-response.js",
  "plugin/run-progress.jsx", "plugin/run-progress.js", "plugin/run-table.jsx", "plugin/run-changes.js",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  await button(page, "계단 응답").click();
  const step = page.getByRole("tabpanel", { name: /^응답/ });
  const trust = step.locator(".litzsim-response-trust");
  const metric = name => step.locator(`[data-metric="${name}"]`);
  await expect(button(step, "계단 응답")).toHaveAttribute("aria-pressed", "true");
  const execute = button(step, "실행");
  await expect(execute).toBeEnabled();
  await shot("ready");
  const gains = step.locator(".litzsim-response-compensator");
  await stableFields(gains, expect, { input: gains.getByRole("textbox", { name: "Kp" }) });
  await button(gains, "원래대로").click();
  await expect(execute).toBeEnabled();
  await execute.click();
  await expect(trust).toContainText(/^완료/, { timeout: 60_000 });
  await checkCurves(step.getByRole("img", { name: "출력의 주기 평균과 목표 대비 편차" }), expect, "계단 응답과 편차 곡선");
  await expect(metric("오버슈트")).toHaveText(/mV$/);
  await expect(metric("정착 시간")).toHaveText(/ms$/);
  await expect(metric("지령")).toContainText("→");
  for (const name of ["언더슈트", "피크", "피크 시각"]) await expect(step.locator(".litzsim-response-line > span").filter({ hasText: new RegExp("^" + name + " [-0-9]") })).toBeVisible();

  const open = button(step, "현재 회로 파형");
  await checkRunRefresh(page, work, "buck-ac-sweep", expect, open, button(step, "현재 회로 원본 없음"));
  await shot("done");
  await step.screenshot({ path: join(evidence, "step-panel.png") });
  await checkResponseZoom(page, step, expect, shot);
  // The other views start empty without a sweep, and coming back finds the result and the conditions.
  const conditions = step.getByRole("button", { name: /관찰 .* ms$/ });
  const popover = page.getByRole("dialog", { name: "계단 조건" });
  const duration = popover.getByRole("textbox", { name: "관찰" });
  const viewport = page.viewportSize();
  for (const width of [1440, 640]) {
    await page.setViewportSize({ ...viewport, width });
    await conditions.click();
    if (width === 1440) await stableFields(popover, expect, { input: duration });
    const original = await duration.inputValue();
    await shot(`conditions-${width}-light`);
    const label = await popover.getByText("관찰 (ms)", { exact: true }).boundingBox();
    const field = await duration.boundingBox();
    const offset = Math.abs(label.y + label.height / 2 - field.y - field.height / 2);
    log(`${width}px 관찰 이름과 칸의 중심 높이 차이 ${offset}px`);
    expect(label.x + label.width < field.x && offset <= 0.5, `관찰 이름과 칸의 중심 높이 차이 ${offset}px`).toBe(true);
    await duration.fill("?");
    await duration.press("Enter");
    await expect(popover.getByRole("alert")).toBeVisible();
    await shot(`conditions-${width}-light-error`);
    await duration.fill(original);
    await page.keyboard.press("Escape");
  }
  await page.setViewportSize(viewport);
  const observe = async (text, run) => {
    await conditions.click();
    await popover.getByRole("textbox", { name: "관찰" }).fill(text);
    await popover.getByRole("textbox", { name: "허용대" }).fill("3");
    if (run) await popover.getByRole("button", { name: /^이 조건으로/ }).click();
    else await page.keyboard.press("Escape");
    await expect(popover).toBeHidden();
  };
  await observe("1000");
  await button(step, "보드선도").click();
  await expect(step.getByText("아직 측정한 응답이 없습니다")).toBeVisible();
  await expect(button(step, "보드선도"), "바뀐 보기의 초점").toBeFocused();
  await button(step, "PI 응답 지도").click();
  await expect(step.getByText("아직 만든 응답 지도가 없습니다")).toBeVisible();
  await button(step, "계단 응답").click();
  await expect(conditions).toContainText("관찰 1000 ms");
  await expect(trust).toContainText("이전 결과");

  await open.click();
  const wave = page.getByRole("tabpanel", { name: /^파형 · buck-ac-sweep/ });
  await expect(wave.getByText(/개 신호 · 원본 .*행/), "계단 응답 원본 파형 열기").toBeVisible();
  await page.getByRole("tab", { name: /^응답/ }).click();
  await expect(button(step, "계단 응답")).toHaveAttribute("aria-pressed", "true");

  // The load is a step of its own, with the drop named first.
  await button(step.getByRole("group", { name: "계단 종류" }), "부하").click();
  await expect(metric("언더슈트")).toHaveCount(0);
  await expect(conditions).toContainText(/^R1 /);
  await observe("40", true);
  await expect(metric("부하")).toContainText("10 → 5");
  await expect(trust).toContainText(/^완료/, { timeout: 60_000 });
  await expect(step.locator("[data-command]").first()).not.toHaveAttribute("d", /V/);
  await shot("load");
  await button(step.getByRole("group", { name: "계단 종류" }), "지령").click();
  await observe("1000", true);
  await step.getByRole("button", { name: /^■ 중지/ }).click();
  await expect(trust, "계단 응답 중지 결과").toContainText(/^중지됨/);
  await expect(execute).toBeEnabled();

  // Long values stay readable whole.
  for (const [name, value] of [["Kp", "24000000"], ["Ki", "0.0117775"]]) {
    const field = step.getByRole("textbox", { name, exact: true });
    await field.fill(value);
    expect(await field.evaluate(e => e.scrollWidth <= e.clientWidth), value).toBe(true);
  }
  await shot("long-values");
  await button(step, "원래대로").click();

  // The compared PI is inside a definition: the run says so, and only once.
  await observe("2");
  await page.getByRole("tab", { name: /^buck-ac-sweep\.litzsim/ }).click();
  await canvas.locator('[data-part="PI"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Loop");
  await naming.waitFor({ state: "hidden" });
  await page.getByRole("tab", { name: /^응답/ }).click();
  await step.getByRole("textbox", { name: "Ki", exact: true }).fill("62.5");
  await button(step, "비교 실행").click();
  await expect(trust).toContainText(/^완료/, { timeout: 60_000 });
  await expect(metric("오버슈트")).toContainText("→");
  await shot("compare");
  await button(step, "조정 후 파형").click();
  const described = "계단 응답 Loop 정의의 PI 적분 이득 (Ki) = 62.5";
  await expect(runPicker(wave), "파형 머리의 설명").toContainText(described);
  const table = await openRuns(wave);
  const id = await runPicker(wave).getAttribute("data-run-id");
  const lines = table.locator(`[data-run-id="${id}"]`).getByRole("gridcell").nth(2).locator(":scope > *");
  await expect(lines, "실행 표의 바꾼 값").toHaveText([described]);
  await page.waitForTimeout(300);
  await shot("definition-step");

  // A loop without a PI has the same view. A circuit without a loop says why nothing can be stepped.
  async function other(name) {
    const file = join(work, name + "-copy.litzsim");
    copyFileSync(new URL(`../../examples/${name}.litzsim`, import.meta.url), file);
    await button(page.getByRole("tabpanel", { name: /\.litzsim/ }).filter({ has: page.getByRole("application", { name: "회로도 편집 영역" }) }), "열기…").click();
    await chooseFile(page, file);
    const circuit = page.getByRole("tabpanel", { name: new RegExp("^" + name + "-copy") });
    await button(circuit, "계단 응답").click();
    await expect(page.getByRole("tab", { name: new RegExp("^응답 · " + name + "-copy") })).toBeVisible();
    await expect(button(step, "계단 응답")).toHaveAttribute("aria-pressed", "true");
  }
  await page.getByRole("tab", { name: /^buck-ac-sweep\.litzsim/ }).click();
  await other("buck-transfer-function");
  await expect(step.getByRole("combobox", { name: "보상기 선택" })).toBeVisible();
  await execute.click();
  await expect(trust).toContainText(/^완료/, { timeout: 60_000 });
  await shot("no-pi");
  await button(step, "PI 응답 지도").click();
  await expect(step.getByText("회로에서 PI를 우클릭해 튜닝을 고르세요.")).toBeVisible();
  await other("half-wave");
  await expect(step.getByRole("alert")).not.toBeEmpty();
  await expect(execute).toBeDisabled();
  await shot("no-loop");
  await page.getByRole("tab", { name: /^응답 · buck-ac-sweep/ }).click();
  await expect(metric("오버슈트")).toContainText("→");
  await responseSizes(page, step, expect, shot);
}
