import { existsSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkTrace, chooseRun, openRuns, runAgain, runPicker, start, waitForRun } from "../ui-actions.mjs";

export const feature = "결과 파일이 없거나 손상된 실행과 정상 파형을 함께 보기";
export const expected = "실행별 원인 표시와 안내, 정상 파형으로 전환, 회로 비교와 이름·고정·삭제가 동작한다";
export const files = ["plugin/waveform.jsx", "plugin/rules.js", "plugin/run-table.jsx"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  const picker = runPicker(wave);
  const id = () => picker.getAttribute("data-run-id");
  const result = key => join(work, "runs", key, "result.litzwave");
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  await button(circuit, "부품").click();
  await circuit.getByRole("button", { name: /^속성 패널 숨기기/ }).click();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const missing = await id();
  renameSync(result(missing), join(work, "saved.litzwave"));
  await runAgain(circuit, wave);
  const damaged = await id();
  writeFileSync(result(damaged), "invalid!");
  await runAgain(circuit, wave);
  const healthy = await id();
  await button(circuit, "전체 보기").click();
  log(await checkTrace(page, wave, log));

  for (const mode of ["light", "dark"]) {
    if (mode === "dark") {
      const theme = page.getByRole("button", { name: /^색상 모드/ });
      await theme.click();
      await expect(theme).toHaveAccessibleName(/다크/);
    }
    await expect(button(wave, "그래프 1 그림 복사")).toBeEnabled();
    await page.mouse.move(0, 0);
    await shot(mode + "-wave");
    const table = await openRuns(wave);
    const row = key => table.locator(`[data-run-id="${key}"]`);
    await expect(row(missing)).toContainText("결과 파일 없음");
    await expect(row(damaged)).toContainText("결과 파일 손상");
    await expect(row(healthy)).toContainText("바뀐 것 없음");
    await shot(mode + "-runs");
    await button(page, "지금 회로").click();
    await expect(row(missing)).toContainText("지금 회로와 같음");
    const name = row(missing).getByRole("textbox");
    if (mode === "light") {
      await name.fill("첫 실행");
      await name.press("Enter");
    } else {
      await expect(name).toHaveValue("첫 실행");
    }
    await row(missing).getByRole("gridcell").first().click();
    const title = wave.getByText("결과 파일 없음", { exact: true });
    await expect(title).toBeVisible();
    // Focus returns to the picker. Its tooltip must not cover the title.
    await expect.poll(() => title.evaluate(element => {
      const { x, y, width, height } = element.getBoundingClientRect();
      return element.contains(document.elementFromPoint(x + width / 2, y + height / 2));
    })).toBe(true);
    await expect(wave.getByText(/다른 실행을 고르거나/)).toBeVisible();
    await expect(wave.locator("canvas")).toHaveCount(0);
    await expect(picker).toBeEnabled();
    await page.mouse.move(0, 0);
    await shot(mode + "-missing");
    if (mode === "light") {
      await button(wave, "파형 도구").click();
      await button(page, "고정").click();
      await button(page, "고정 해제").waitFor();
      await page.keyboard.press("Escape");
      await chooseRun(wave, damaged);
      await expect(wave.getByText("결과 파일 손상", { exact: true })).toBeVisible();
      await chooseRun(wave, healthy);
      await expect(wave.getByLabel(/^그래프 1:.*VC_V/)).toBeVisible();
    }
  }
  await button(wave, "파형 도구").click();
  await button(page, "고정 해제").waitFor();
  await button(page, "실행 삭제").click();
  await button(page.getByRole("alertdialog").or(page.getByRole("dialog")), "삭제").click();
  await expect(picker).toHaveAttribute("data-run-id", healthy);
  expect(existsSync(join(work, "runs", missing))).toBe(false);
  await expect(button(wave, "그래프 1 그림 복사")).toBeEnabled();
}
