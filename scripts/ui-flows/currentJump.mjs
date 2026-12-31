import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "같은 시각의 전류 급증 경고";
export const expected = "저장된 두 전류와 시각을 알리고, 반복을 소자별로 묶고, 보기로 스위치와 서브회로 안의 전류계를 선택한다";
export const files = ["plugin/editor.jsx", "plugin/rules.js"];

export async function run(page, work, log, expect, evidence) {
  const example = name => JSON.parse(readFileSync(resolve(import.meta.dirname, "../../examples", name + ".litzsim"), "utf8"));
  const timed = example("rc-load-step");
  delete timed.parts.R2;
  delete timed.layout.R2;
  delete timed.nets.branch;
  timed.nets.output = ["R1.n", "C1.p", "SW1.p"];
  const obc = example("obc-switch");
  obc.subcircuits.CLLC.parts.PWM.parameters.deadTime_s = 20e-9;
  obc.simulation.stopTime_s = 0.5e-3;
  delete obc.simulation.outputStep_s;
  for (const [name, data] of [["short", timed], ["bridge", obc]]) {
    writeFileSync(join(work, name + ".litzsim"), JSON.stringify(data));
  }

  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const viewports = [{ width: 1440, height: 900 }, { width: 1920, height: 1080 }];
  await start(page, work, "새 회로…");
  let circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const execute = async name => {
    circuit = await openCase(page, work, circuit, name);
    const parts = button(circuit, "부품");
    if (await parts.getAttribute("aria-pressed") === "true") await parts.click();
    await button(circuit, "실행").click();
    await waitForRun(circuit);
  };
  const closeCard = async card => {
    await button(page.getByRole("listitem").filter({ has: card }), "알림 닫기").click();
    await expect(card).toHaveCount(0);
  };

  await execute("short");
  const card = page.getByText(/SW1 전류 크기.*평균과 RMS/);
  await expect(card).toContainText(/755 µs에 264\.99 nA → 264\.99 kA.*다음 행까지 1 µs/);
  log(await card.innerText());
  const wave = page.getByRole("tabpanel", { name: "파형 · short.litzsim" });
  log(await checkTrace(page, wave, log, "SW1_A"));
  const fit = async viewport => {
    await page.setViewportSize(viewport);
    await button(circuit, "전체 보기").click();
    await expect(circuit.locator('[data-part="SW1"]')).toBeInViewport();
  };
  for (const viewport of viewports) {
    await fit(viewport);
    await expect(card).toBeVisible();
    await shot("notice-" + viewport.width);
  }
  await closeCard(card);
  await button(circuit, "SW1 보기").click();
  await expect(circuit.locator('[data-part="SW1"][data-selected]')).toBeInViewport();
  for (const viewport of viewports) {
    await fit(viewport);
    await expect(circuit.locator('[data-part="SW1"][data-selected]')).toBeInViewport();
    await expect(card).toHaveCount(0);
    await shot("selected-" + viewport.width);
  }

  await execute("bridge");
  const meter = page.getByText(/X2\/Dah 전류 크기.*평균과 RMS/);
  await expect(meter).toContainText(/51회 중 처음 .*최대 498\.595 µs에 -24\.51 µA → -121\.93 kA/);
  await expect(page.getByText(/X2\/D.. 전류 크기/)).toHaveCount(4);
  log(await meter.innerText());
  const bridge = page.getByRole("tabpanel", { name: "파형 · bridge.litzsim" });
  log(await checkTrace(page, bridge, log, "X2/Dah_A"));
  await shot("meters");
  await closeCard(meter);
  await button(circuit, "X2/Dah 보기").click();
  const selected = circuit.locator('[data-part="Dah"][data-selected]');
  await expect(selected).toBeInViewport();
  for (const close of (await button(page, "알림 닫기").all()).reverse()) await close.click();
  // Show both terminals and the direction of the selected ammeter.
  await selected.hover();
  await page.mouse.wheel(0, -950);
  await expect.poll(async () => (await selected.boundingBox())?.height).toBeGreaterThan(40);
  await expect(meter).toHaveCount(0);
}
