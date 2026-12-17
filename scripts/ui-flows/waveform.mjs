import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";

export const feature = "예제 실행과 파형 표시";
export const expected = "완료 후 첫 그래프에 VC_V 선이 그려진다";
export const files = [
  "plugin/start-screen.jsx", "plugin/editor.jsx", "plugin/run-progress.jsx", "plugin/run-progress.js",
  "plugin/waveform-screen.jsx", "plugin/waveform.jsx", "plugin/plot.js",
];

export async function run(page, work, log) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  await button(circuit, "부품").click();
  await circuit.getByRole("button", { name: /^속성 패널 숨기기/ }).click();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  await button(circuit, "전체 보기").click();
  return checkTrace(page, wave, log);
}
