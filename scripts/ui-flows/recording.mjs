import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";

export const feature = "측정 신호 기록 전환";
export const expected = "다음 실행의 파형에 L1_V 선이 그려지고 신호 목록에서 L1_A가 빠진다";
export const files = ["plugin/editor.jsx", "plugin/measurement-view.jsx", "plugin/rules.js", "plugin/waveform.jsx", "plugin/plot.js"];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "측정 신호").click();
  const group = circuit.getByRole("group", { name: "L1 기록" });
  const voltage = group.getByRole("checkbox", { name: "전압" });
  const current = group.getByRole("checkbox", { name: "전류" });
  await expect(voltage).not.toBeChecked();
  await expect(current).toBeChecked();
  await voltage.click();
  await expect(voltage, "L1 전압 기록 켜기").toBeChecked();
  await current.click();
  await expect(current, "L1 전류 기록 끄기").not.toBeChecked();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  return checkTrace(page, wave, log, "L1_V", async channel => {
    await expect(channel("L1_V"), "파형 목록에 전압 포함").toBeVisible();
    await expect(channel("L1_A"), "파형 목록에서 전류 제외").toHaveCount(0);
  });
}
