import { button, start } from "../ui-actions.mjs";

export const feature = "음수 이득 표시";
export const expected = "조화 진동자의 가속도 블록 옆에 음수 이득이 보인다";
export const files = ["plugin/schematic.jsx"];

export async function run(page, work, log, expect) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const canvas = await start(page, work, "두 적분기로 만든 조화 진동자 사본 만들기");
  await button(page, "전체 보기").click();
  const value = canvas.locator('[data-label="Acceleration:value"]');
  await expect(value).toHaveText("-1");
  await expect(value).toBeInViewport();
}
