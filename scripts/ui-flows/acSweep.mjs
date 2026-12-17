import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkRunRefresh, checkCurves, start } from "../ui-actions.mjs";

export const feature = "도면에서 AC 스윕과 보상기 조정";
export const expected = "보드선도에 이득·위상과 여유가 나오고 Kp로 예상 여유가 바뀌며 측정점 파형이 열린다";
export const files = [
  "plugin/run-progress.jsx",
  "plugin/editor.jsx", "plugin/ac-sweep.jsx", "plugin/ac-sweep.js", "plugin/bode-screen.jsx",
  "plugin/compensator.jsx", "plugin/compensator.js", "plugin/waveform.jsx", "plugin/waveform-screen.jsx",
];

export async function run(page, work, log, expect) {
  const drawing = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  await button(page, "전체 보기").click();
  await drawing.locator('[data-part="PI"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  const panel = page.getByRole("region", { name: "AC 스윕" });
  await panel.getByRole("textbox", { name: "측정점 수" }).fill("9");
  await button(panel, "AC 스윕 실행 · 9점").click();
  await button(panel, "보드선도 보기 · 완료").waitFor();
  const bode = page.getByRole("tabpanel", { name: /^보드선도/ });
  await expect(bode.getByText("완료 · 9점", { exact: true }), "보드선도에 완료 결과 반영").toBeVisible();
  await checkCurves(bode.locator("svg").filter({ hasText: "주파수 (Hz) · 로그" }), expect, "이득과 위상 곡선");
  const phase = bode.getByText(/^위상 여유/).locator("b");
  await expect(phase).toHaveText(/^-?[\d.]+°$/);
  await expect(bode.getByText(/^이득 여유/)).toHaveText(/-?[\d.]+ dB$/);
  const measured = await phase.innerText();
  await button(bode, "보상기 조정").click();
  await bode.getByRole("textbox", { name: "Kp" }).fill("0.035");
  await bode.getByText(/측정 → ━ 예상/).waitFor();
  await expect(phase, "Kp 변경 후 예상 위상 여유").not.toHaveText(measured);
  await expect(phase).toHaveText(/^-?[\d.]+°$/);
  log(`Phase margin ${measured} → ${await phase.innerText()}`);
  const folder = join(work, "runs/sweeps/buck-ac-sweep.litzsim");
  const file = readdirSync(folder).find(name => name.endsWith(".json"));
  const [point] = JSON.parse(readFileSync(join(folder, file), "utf8")).rows;
  const row = bode.getByRole("row").filter({ has: page.getByRole("cell", { name: point.frequency_Hz.toFixed(2), exact: true }) });
  await checkRunRefresh(page, work, expect, button(row, "파형"), row.getByText("실행 정리됨"));
  await button(row, "파형").click();
  const wave = page.getByRole("tabpanel", { name: /^파형 · buck-ac-sweep/ });
  await expect(wave.getByText(/개 신호 · 원본 .*행/), "측정점 파형 열기").toBeVisible();
  await wave.getByRole("combobox", { name: "실행 기록" }).hover();
  await expect(wave.getByRole("tooltip"), "선택한 주파수의 실행 기록").toHaveText(new RegExp(point.runId + "$"));
}
