import { join } from "node:path";
import { button, checkRunRefresh, checkCurves, openRuns, runPicker, start, submit } from "../ui-actions.mjs";

export const feature = "계단 응답 실행과 중지";
export const expected = "완료 후 주기 평균과 편차가 그려지고 원본 파형이 열리며 긴 관찰을 중지하면 중지됨으로 끝나고, 서브회로 정의 안의 PI를 바꾼 비교는 실행 표에 정의 이름과 함께 한 번만 나온다";
export const files = [
  "plugin/editor.jsx", "plugin/step-screen.jsx", "plugin/step-response.js",
  "plugin/run-progress.jsx", "plugin/run-progress.js", "plugin/run-table.jsx", "plugin/run-changes.js",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  await button(page, "계단 응답").click();
  const step = page.getByRole("tabpanel", { name: /^계단 응답/ });
  const execute = button(step, "실행");
  await execute.click();
  await step.getByRole("status").filter({ hasText: /^완료$/ }).waitFor();
  await checkCurves(step.getByRole("img", { name: "출력의 주기 평균과 목표 대비 편차" }), expect, "계단 응답과 편차 곡선");

  const open = button(step, "현재 회로 파형");
  await checkRunRefresh(page, work, "buck-ac-sweep", expect, open, button(step, "현재 회로 원본 없음"));
  await open.click();
  const wave = page.getByRole("tabpanel", { name: /^파형 · buck-ac-sweep/ });
  await expect(wave.getByText(/개 신호 · 원본 .*행/), "계단 응답 원본 파형 열기").toBeVisible();
  await page.getByRole("tab", { name: /^계단 응답/ }).click();

  await step.getByRole("textbox", { name: "관찰" }).fill("1000");
  await execute.click();
  await step.getByRole("button", { name: /^■ 중지/ }).click();
  await expect(step.getByRole("status").filter({ hasText: /^중지됨$/ }), "계단 응답 중지 결과").toBeVisible();
  await expect(execute).toBeEnabled();

  // The compared PI is inside a definition: the run says so, and only once.
  await step.getByRole("textbox", { name: "관찰" }).fill("2");
  await page.getByRole("tab", { name: /^buck-ac-sweep\.litzsim/ }).click();
  await canvas.locator('[data-part="PI"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Loop");
  await naming.waitFor({ state: "hidden" });
  await page.getByRole("tab", { name: /^계단 응답/ }).click();
  await step.getByRole("textbox", { name: "Ki", exact: true }).fill("62.5");
  await button(step, "비교 실행").click();
  await expect(step.getByRole("status").filter({ hasText: /^완료$/ })).toBeVisible({ timeout: 60_000 });
  await button(step, "조정 후 파형").click();
  const described = "계단 응답 Loop 정의의 PI 적분 이득 (Ki) = 62.5";
  await expect(runPicker(wave), "파형 머리의 설명").toContainText(described);
  const table = await openRuns(wave);
  const id = await runPicker(wave).getAttribute("data-run-id");
  const lines = table.locator(`[data-run-id="${id}"]`).getByRole("gridcell").nth(2).locator(":scope > *");
  await expect(lines, "실행 표의 바꾼 값").toHaveText([described]);
  await page.waitForTimeout(300);
  await page.screenshot({ path: join(evidence, "definition-step.png") });
}
