import { join } from "node:path";
import { readFileSync } from "node:fs";
import { openRuns, chooseRun, runPicker, button, checkTrace, cursorAverage, editPart, runAgain, start, submit, waitForRun } from "../ui-actions.mjs";
import { parseSI } from "../../plugin/parts.js";

export const feature = "파형 커서와 이전 실행 결과";
export const expected = "커서를 끌면 시각과 값이 바뀌고 이전 실행을 고르면 그 실행의 선과 값이 돌아온다";
export const files = ["plugin/editor.jsx", "plugin/waveform-screen.jsx", "plugin/waveform.jsx", "plugin/plot.js", "plugin/rules.js"];

// A new run replaces the canvas element, so the window holds the remembered pixels.
// Antialiasing can differ slightly between identical redraws, so count clearly changed pixels.
function pixelsChangedSince(canvas, remember) {
  const { data } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
  if (remember) window.rememberedPixels = data;
  const before = window.rememberedPixels;
  let changed = 0;
  for (let i = 0; i < data.length; i += 4) {
    if (Math.abs(data[i] - before[i]) > 64) changed++;
  }
  return changed;
}

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
  await button(wave, "커서").click();
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "2 Ω 부하의 평균 전류" }).toBeCloseTo(2.5, 0);

  const graph = wave.getByLabel(/^그래프 1:/);
  const label = wave.getByText(/^A \d/);
  const value = wave.getByRole("table", { name: "커서 값" }).getByRole("row").nth(1).getByRole("cell").first();
  const time = async () => parseSI((await label.innerText()).slice(2, -1));
  const [beforeTime, beforeValue] = [await time(), await value.innerText()];
  // Cursor A starts at one third of the visible time range.
  const box = await graph.boundingBox();
  const [left, right] = await graph.evaluate(el => [Number(el.dataset.plotLeft), Number(el.dataset.plotRight)]);
  const x = box.x + left + (box.width - left - right) / 3, y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await expect(graph, "커서 선 위의 포인터").toHaveCSS("cursor", "ew-resize");
  await page.mouse.down();
  await page.mouse.move(box.x + left + 12, y, { steps: 4 });
  await page.mouse.up();
  await expect.poll(time, { message: "왼쪽으로 옮긴 A 시각" }).toBeLessThan(beforeTime / 4);
  await expect(value, "옮긴 A 위치의 전류").not.toHaveText(beforeValue);
  log(`Cursor A ${beforeTime} s ${beforeValue} -> ${await time()} s ${await value.innerText()}`);

  const first = await runPicker(wave).getAttribute("data-run-id");
  const status = JSON.parse(readFileSync(join(work, "runs", "buck", first, "status.json"), "utf8"));
  expect(status.recording.keptChannels).toEqual([]);
  await expect(wave.getByRole("table", { name: "커서 값" }).getByRole("img")).toHaveCount(0);
  const history = await openRuns(wave);
  await expect(page.getByText(/파형 기록/)).toHaveCount(0);
  await page.mouse.move(0, 0);
  await page.screenshot({ path: join(evidence, "empty.png"), animations: "disabled" });
  await page.keyboard.press("Escape");
  await history.waitFor({ state: "hidden" });
  await button(circuit, "전체 보기").click();
  await graph.evaluate(pixelsChangedSince, true);
  const changed = () => graph.evaluate(pixelsChangedSince);
  const firstAverage = await cursorAverage(wave, "L1_A");
  await editPart(canvas, "R1");
  const properties = page.getByRole("dialog", { name: "R1 값 편집" });
  await submit(properties.getByRole("textbox", { name: /^저항 / }), "4");
  await expect(canvas.getByText("4 Ω", { exact: true })).toBeVisible();
  await runAgain(circuit, wave);
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "새 실행의 평균 전류" }).toBeLessThan(firstAverage - 0.5);
  log(`Pixels changed by the second run ${await changed()}`);
  await expect.poll(changed, { message: "새 실행의 그래프에서 바뀐 픽셀" }).toBeGreaterThan(1000);

  await chooseRun(wave, first);
  await expect(wave.getByText("이전 결과", { exact: true })).toBeVisible();
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "이전 실행의 평균 전류" }).toBe(firstAverage);
  await expect.poll(changed, { message: "이전 실행의 그래프에서 바뀐 픽셀" }).toBeLessThan(300);
  log(`Pixels changed after selecting the first run ${await changed()}`);
}
