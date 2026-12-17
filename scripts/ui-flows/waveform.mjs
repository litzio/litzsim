import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";

export const feature = "예제 실행과 파형 확대·이동";
export const expected = "첫 그래프에 VC_V 선이 그려지고 확대와 이동마다 새 구간의 응답이 그려진다";
export const files = [
  "plugin/start-screen.jsx", "plugin/editor.jsx", "plugin/run-progress.jsx", "plugin/run-progress.js",
  "plugin/waveform-screen.jsx", "plugin/waveform.jsx", "plugin/plot.js", "plugin/rules.js",
];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  await button(circuit, "부품").click();
  await circuit.getByRole("button", { name: /^속성 패널 숨기기/ }).click();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  await button(circuit, "전체 보기").click();
  log(await checkTrace(page, wave, log));

  // The canvas redraws cached samples immediately. data-wave-frame advances only after
  // drawing the core's reply for that input. Wait for each gesture before starting the next.
  const plot = wave.getByRole("region", { name: "LitzSim 파형 창" });
  const graph = wave.getByLabel(/^그래프 1:/);
  await expect(button(wave, "그래프 1 그림 복사")).toBeEnabled();
  const box = await graph.boundingBox();
  const x = box.x + box.width / 2, y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.wheel(0, -240);
  await expect(plot, "확대한 구간의 파형 응답").toHaveAttribute("data-wave-frame", /"kind":"wheel"/);
  await page.mouse.down();
  await page.mouse.move(x + box.width / 10, y);
  await page.mouse.up();
  await expect(plot, "이동한 구간의 파형 응답").toHaveAttribute("data-wave-frame", /"kind":"drag"/);
  await button(wave, "전체 보기").click();
  await expect(plot, "전체 구간 복원").toHaveAttribute("data-wave-frame", /"kind":"full"/);
}
