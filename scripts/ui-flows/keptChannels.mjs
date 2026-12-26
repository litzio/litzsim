import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, chooseRun, openRuns, runAgain, runPicker, start, waitForRun } from "../ui-actions.mjs";

export const feature = "전환 직전 값의 기록 방식";
export const expected = "실행 기록과 커서 값 표에서 왼쪽 값을 따로 계산하지 않은 신호를 구별하고 색상 모드를 바꾸면 그래프 배경도 바뀐다";
export const files = ["plugin/plot.js", "plugin/run-table.jsx", "plugin/waveform.jsx"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "단상 SOGI-PLL의 위상 추적 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^sogi-pll\.litzsim/ });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: /^파형 · sogi-pll/ });
  await button(wave, "그래프 1에 신호 추가").click();
  await page.getByRole("checkbox", { name: "TH_out", exact: true }).check();
  await page.keyboard.press("Escape");
  await button(wave, "커서").click();
  const table = wave.getByRole("table", { name: "커서 값" });
  await expect(table.getByText("TH_out")).toBeVisible();
  const id = await runPicker(wave).getAttribute("data-run-id");
  const status = JSON.parse(readFileSync(join(work, "runs", id, "status.json"), "utf8"));
  const names = ["Hz_out", "PD_out", "TH_out"];
  expect(status.recording.keptChannels).toEqual(names);
  const marker = table.getByRole("img", { name: "TH_out 파형 기록" });
  const hint = table.getByRole("tooltip").filter({ hasText: "전환 직전" });
  await expect(marker).toBeVisible();
  const dimensions = () => table.evaluate(t => [t.offsetWidth, ...Array.from(t.rows, r => r.offsetHeight)]);
  const before = await dimensions();
  log(JSON.stringify(before));
  for (const mode of ["light", "dark"]) {
    if (mode === "dark") {
      const theme = page.getByRole("button", { name: /^색상 모드/ });
      await theme.click();
      await expect(theme).toHaveAccessibleName(/다크/);
    }
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    await expect.poll(() => wave.getByLabel(/^그래프 1:/).evaluate(canvas => {
      // Resolve the surface token through a 1px canvas so any CSS color syntax works.
      const sample = document.createElement("canvas").getContext("2d");
      sample.fillStyle = getComputedStyle(canvas).getPropertyValue("--id-color-surface").trim();
      sample.fillRect(0, 0, 1, 1);
      const [surface] = new Uint32Array(sample.getImageData(0, 0, 1, 1).data.buffer);
      const { width, height } = canvas;
      const center = canvas.getContext("2d").getImageData(width / 4, height * 0.4, width / 2, height / 3);
      const pixels = new Uint32Array(center.data.buffer);
      let matches = 0;
      for (let i = 0; i < pixels.length; i += 37) if (pixels[i] === surface) matches++;
      return matches / Math.ceil(pixels.length / 37);
    }), { message: mode + " 그래프 배경" }).toBeGreaterThan(0.5);
    await marker.hover();
    await expect(hint).toBeVisible();
    const message = await hint.innerText();
    expect(message).toContain("어느 시각");
    await page.mouse.move(0, 0);
    await expect(hint).toBeHidden();
    await marker.focus();
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Tab");
    await expect(marker).toBeFocused();
    await expect(hint).toHaveText(message);
    await expect(hint).toBeVisible();
    expect(await dimensions()).toEqual(before);
    await page.screenshot({ path: join(evidence, mode + "-hint.png"), animations: "disabled" });
    await openRuns(wave);
    await expect(page.getByText(names.join(", ") + " · " + message)).toBeVisible();
    await page.mouse.move(0, 0);
    await page.screenshot({ path: join(evidence, mode + ".png"), animations: "disabled" });
    await page.keyboard.press("Escape");
  }

  // Simulate a run saved before the recording metadata was introduced.
  delete status.recording;
  writeFileSync(join(work, "runs", id, "status.json"), JSON.stringify(status));
  await runAgain(circuit, wave);
  await chooseRun(wave, id);
  await expect(table.getByText("TH_out")).toBeVisible();
  await expect(marker).toHaveCount(0);
  expect(await dimensions()).toEqual(before);
  await openRuns(wave);
  await expect(page.getByText("이 실행의 파형 기록 방식을 알 수 없습니다.")).toBeVisible();
  await page.screenshot({ path: join(evidence, "unknown.png"), animations: "disabled" });
}
