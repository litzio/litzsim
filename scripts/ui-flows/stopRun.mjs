import { openRuns, button, checkTrace, start, submit } from "../ui-actions.mjs";
import { parseSI } from "../../plugin/parts.js";

export const feature = "실행 중지와 부분 파형";
export const expected = "중지됨 상태에서 기록 범위와 VC_V 선이 남는다";
export const files = [
  "plugin/editor.jsx", "plugin/run-progress.jsx", "plugin/run-progress.js", "plugin/rules.js",
  "plugin/waveform-screen.jsx", "plugin/waveform.jsx", "plugin/plot.js", "plugin/parts.js",
];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await submit(circuit.getByRole("textbox", { name: /^종료 시각/ }), "1");
  await expect(button(circuit, "되돌리기")).toBeEnabled();
  await button(circuit, "부품").click();
  await circuit.getByRole("button", { name: /^속성 패널 숨기기/ }).click();
  await button(circuit, "실행").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  const label = /^기록 ([1-9].*)s까지$/;
  const range = wave.getByText(label);
  const seconds = async () => parseSI((await range.innerText()).match(label)[1]);
  const before = await seconds();
  expect(before).toBeGreaterThan(0);
  await circuit.getByRole("button", { name: /^■ 중지/ }).click();
  await expect(circuit.getByRole("status").filter({ hasText: /^중지됨/ }), "중지 결과").toBeAttached();
  await wave.getByRole("status").filter({ hasText: /^중지됨/ }).waitFor({ state: "attached" });
  await expect(range, "중지 후 기록 범위").toBeVisible();
  const table = await openRuns(wave);
  await expect(table.getByRole("row").nth(1)).toContainText("중지됨");
  await page.keyboard.press("Escape");
  const after = await seconds();
  expect(after).toBeGreaterThanOrEqual(before);
  expect(after).toBeLessThan(1);
  log(`Recorded through ${before} s before stop, ${after} s after stop`);
  await button(circuit, "전체 보기").click();
  return checkTrace(page, wave, log);
}
