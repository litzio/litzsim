import { button, start } from "../ui-actions.mjs";

export const feature = "PFC 이득 블록의 수식 값 표시";
export const expected = "Feed 옆에 1/Vref를 계산한 값 0.0025가 보인다";
export const files = ["plugin/schematic.jsx"];

export async function run(page, work, log, expect) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const canvas = await start(page, work, "2상 인터리브드 토템폴 PFC 사본 만들기");
  await button(page, "전체 보기").click();
  const value = canvas.locator('[data-label="Feed:value"]');
  await expect(value).toHaveText("0.0025");
  await canvas.locator('[data-part="Feed"]').hover();
  await page.mouse.wheel(0, -600);
  await expect(value).toBeInViewport();
}
