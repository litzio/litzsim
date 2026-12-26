import { button, start, submit } from "../ui-actions.mjs";

export const feature = "표현할 수 없는 해석 스텝 수";
export const expected = "작은 간격은 적용되고 실행 실패 알림에 적용 간격과 종료 시각이 표시된다";
export const files = ["plugin/rules.js", "plugin/editor.jsx"];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const time = circuit.locator('[data-parameter="timeStep_s"]');
  await submit(time, "1e-30");
  await expect(time).not.toHaveAttribute("data-circuit-draft");
  await button(circuit, "실행").click();
  await expect(page.getByText(/적용 해석 간격 1e-30 s로 종료 시각 .*스텝 수/).first()).toBeVisible();
}
