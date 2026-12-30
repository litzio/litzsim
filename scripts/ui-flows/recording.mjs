import { join } from "node:path";
import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";

export const feature = "측정 신호 기록 전환";
export const expected = "열어 둔 파형 탭이 완료 결과를 받고 L1_V를 그리며 신호 목록에서 L1_A가 빠진다. 패널에서 다시 기록한 전류를 기존 그래프에, 전압을 새 그래프에 넣는다";
export const files = [
  "plugin/editor.jsx", "plugin/measurement-view.jsx", "plugin/rules.js",
  "plugin/waveform-screen.jsx", "plugin/waveform.jsx", "plugin/plot.js",
];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "측정 신호").click();
  const group = circuit.getByRole("group", { name: "L1 기록" });
  const voltage = group.getByRole("checkbox", { name: "전압" });
  const current = group.getByRole("checkbox", { name: "전류" });
  await expect(voltage).not.toBeChecked();
  await expect(current).toBeChecked();
  const addVoltage = button(group, "L1 전압을 그래프에 추가");
  const addCurrent = button(group, "L1 전류를 그래프에 추가");
  await expect(addVoltage).toHaveCount(0);
  await expect(addCurrent).toBeVisible();
  await addCurrent.press("Enter");
  await expect(page.getByText("회로를 실행하면 신호를 넣을 수 있습니다.")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(addCurrent).toBeFocused();
  await voltage.click();
  await expect(voltage, "L1 전압 기록 켜기").toBeChecked();
  await current.click();
  await expect(current, "L1 전류 기록 끄기").not.toBeChecked();
  await button(circuit, "파형").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  const window = wave.getByRole("region", { name: "LitzSim 파형 창" });
  await window.getByText("완료된 실행이 없습니다", { exact: true }).waitFor();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  // Progress polling alone can populate the list. Only a result notification supplies the published run ID.
  await expect(window, "열린 파형 탭에 완료 결과 전달").toHaveAttribute("data-result", /"runId":"[^"]+"/);
  await window.getByText(/개 신호 · 원본 .*행/).waitFor();
  const trace = await checkTrace(page, wave, log, "L1_V", async channel => {
    await expect(channel("L1_V"), "파형 목록에 전압 포함").toBeVisible();
    await expect(channel("L1_A"), "파형 목록에서 전류 제외").toHaveCount(0);
  });

  await expect(addCurrent).toHaveCount(0);
  await current.click();
  await expect(current).toBeChecked();
  await expect(addCurrent).toBeVisible();
  const handle = circuit.locator("[data-left-panel-resize]");
  const min = await handle.getAttribute("aria-valuemin");
  for (let i = 0; i < 12 && await handle.getAttribute("aria-valuenow") !== min; i++) await handle.press("ArrowLeft");
  await expect(handle).toHaveAttribute("aria-valuenow", min);
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  await addCurrent.click();
  await expect(page.getByText("지금 보는 결과에 없는 신호입니다. 다시 실행하면 넣을 수 있습니다.")).toBeVisible();
  await shot("missing");
  await page.keyboard.press("Escape");
  await expect(addCurrent).toBeFocused();
  const previous = await window.getAttribute("data-result");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await expect(window).not.toHaveAttribute("data-result", previous);
  await addCurrent.press("Enter");
  const first = page.getByRole("button", { name: /^그래프 1 ·/ });
  await expect(first).toBeFocused();
  await shot("light");
  await page.keyboard.press("Enter");
  await expect(wave.getByLabel(/^그래프 1:.*L1_A/)).toBeVisible();
  await expect(addCurrent).toBeFocused();
  await button(circuit, "VC 신호를 그래프에 추가").click();
  await expect(page.getByText("VC_V", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await button(page, "파형 · buck.litzsim 닫기").click();
  await expect(wave).toHaveCount(0);
  await page.getByRole("button", { name: /^색상 모드/ }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await shot("dark-list");
  await addVoltage.click();
  await expect(page.getByText("L1_V", { exact: true })).toBeVisible();
  await shot("dark");
  await button(page, "새 그래프에 추가").click();
  await expect(wave.getByLabel(/^그래프 2:.*L1_V/)).toBeVisible();
  await expect(addVoltage).toBeFocused();
  return trace;
}
