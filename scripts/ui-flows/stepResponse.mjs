import { button, checkRunRefresh, checkCurves, start } from "../ui-actions.mjs";

export const feature = "계단 응답 실행과 중지";
export const expected = "완료 후 주기 평균과 편차가 그려지고 원본 파형이 열리며 긴 관찰을 중지하면 중지됨으로 끝난다";
export const files = [
  "plugin/editor.jsx", "plugin/step-screen.jsx", "plugin/step-response.js",
  "plugin/run-progress.jsx", "plugin/run-progress.js",
];

export async function run(page, work, log, expect) {
  await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  await button(page, "계단 응답").click();
  const step = page.getByRole("tabpanel", { name: /^계단 응답/ });
  const execute = button(step, "실행");
  await execute.click();
  await step.getByRole("status").filter({ hasText: /^완료$/ }).waitFor();
  await checkCurves(step.getByRole("img", { name: "출력의 주기 평균과 목표 대비 편차" }), expect, "계단 응답과 편차 곡선");

  const open = button(step, "현재 회로 파형");
  await checkRunRefresh(page, work, expect, open, button(step, "현재 회로 원본 없음"));
  await open.click();
  const wave = page.getByRole("tabpanel", { name: /^파형 · buck-ac-sweep/ });
  await expect(wave.getByText(/개 신호 · 원본 .*행/), "계단 응답 원본 파형 열기").toBeVisible();
  await page.getByRole("tab", { name: /^계단 응답/ }).click();

  await step.getByRole("textbox", { name: "관찰" }).fill("1000");
  await execute.click();
  await step.getByRole("button", { name: /^■ 중지/ }).click();
  await expect(step.getByRole("status").filter({ hasText: /^중지됨$/ }), "계단 응답 중지 결과").toBeVisible();
  await expect(execute).toBeEnabled();
}
