import { button, start, submit } from "../ui-actions.mjs";

export const feature = "표현할 수 없는 해석 스텝 수";
export const expected = "스텝 수를 표현할 수 없어도 적용 해석 간격과 종료 시각은 표시한다";
export const files = ["plugin/rules.js", "plugin/editor.jsx"];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const time = page.locator('[data-parameter="timeStep_s"]');
  await button(circuit, "실행 설정").click();
  await submit(time, "1e-30");
  await expect(time).toBeHidden();
  await button(circuit, "실행").click();
  const first = page.getByText(/적용 해석 간격 1e-30 s로 종료 시각 .*스텝 수/).first();
  await expect(first).toBeVisible();
  await button(page.getByRole("listitem").filter({ has: first }), "알림 닫기").click();
  await expect(first).toBeHidden();
  await button(circuit, "실행 설정").click();
  await submit(time, "1e-315");
  await expect(time).toBeHidden();
  await button(circuit, "실행").click();
  await expect(page.getByText("적용 해석 간격 1e-315 s로 종료 시각 0.0012 s까지 계산하면 필요한 스텝 수가 정확히 표현할 수 있는 범위를 넘습니다. 해석 간격을 늘리거나 종료 시각을 줄이세요.").first()).toBeVisible();
}
