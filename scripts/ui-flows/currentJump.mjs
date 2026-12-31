import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkTrace, start, waitForRun } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "같은 시각의 전류 급증 경고";
export const expected = "실행마다 한 장에 최대 전류 기록을 알리고, 보기로 스위치와 서브회로 안의 전류계를 선택한다";
export const files = ["plugin/screen.jsx", "plugin/editor.jsx", "plugin/rules.js"];

// Case 0 of first_sample_and_accepted_storage_jumps_are_distinct. C affects the
// first sample. At 5 µs the same transition on C2 has two CLI diagnostics.
function storageConflict() {
  const sampler = { type: "sampler", parameters: { soc: { mode: "fixed", frequency_Hz: 100000, phase_deg: 0 } }, record: { output: true } };
  const voltage = { type: "signalVoltage", parameters: {} };
  const capacitor = initialVoltage_V => ({ type: "capacitor", parameters: { initialVoltage_V, capacitance_F: 1e-5, esr_ohm: 0 } });
  return {
    version: 37, simulation: { timeStep_s: 1e-7, stopTime_s: 12e-6 },
    parts: {
      GND: { type: "ground", parameters: {} }, E: { type: "constant", parameters: { value: 10 } },
      K: sampler, SM: sampler, Y: voltage, M: { type: "currentSensor", parameters: { gain: 1 } }, C: capacitor(10),
      T: { type: "step", parameters: { before: 0, after: 5, stepTime_s: 5e-6 } }, V2: voltage, C2: { ...capacitor(0), record: { current: true } },
    },
    nets: {
      g: ["GND.ref", "C.n", "Y.n", "C2.n", "V2.n"], e: ["E.out", "K.in"], k: ["K.out", "Y.in"],
      y: ["Y.p", "M.p"], c: ["M.n", "C.p"], m: ["M.out", "SM.in"], sm: ["SM.out"], t: ["T.out", "V2.in"], c2: ["C2.p", "V2.p"],
    },
    layout: {
      E: { x: 0, y: 3 }, K: { x: 5, y: 3 }, Y: { x: 10, y: 3 }, M: { x: 14, y: 0 }, C: { x: 18, y: 3 },
      SM: { x: 20, y: -4 }, GND: { x: 18, y: 7 }, T: { x: 5, y: 12 }, V2: { x: 10, y: 12 }, C2: { x: 18, y: 12 },
    },
  };
}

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
  for (const [name, data] of [["short", timed], ["storage", storageConflict()], ["bridge", obc]]) {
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
  const language = async code => {
    await button(page, code === "en" ? "설정" : "Settings").click();
    await page.getByTestId("ui-language").selectOption(code);
    await expect(page.locator("html")).toHaveAttribute("lang", code);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("settings-dialog")).toHaveCount(0);
  };

  await execute("short");
  const card = page.getByText(/SW1 전류.*평균과 RMS/);
  await expect(card).toHaveText("SW1 전류가 같은 시각(755 µs)에 265 nA에서 265 kA로 1,000배 넘게 뛰어 평균과 RMS가 크게 달라질 수 있습니다.");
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

  await execute("storage");
  const initial = page.getByText(/0초의 첫 표본 값.*관련 소자 C$/);
  const capacitor = page.getByText(/C2 전류.*5 µs.*0 A에서 5 MA.*평균과 RMS/);
  await expect(initial).toBeVisible();
  await expect(capacitor).toBeVisible();
  await expect(button(page, "알림 닫기")).toHaveCount(2);
  log([await initial.innerText(), await capacitor.innerText()].join(" / "));
  const storage = page.getByRole("tabpanel", { name: "파형 · storage.litzsim" });
  log(await checkTrace(page, storage, log, "C2_A"));
  await button(circuit, "축소").click();
  await button(circuit, "축소").click();
  await shot("storage");
  await closeCard(initial);
  await closeCard(capacitor);

  await execute("bridge");
  const meter = page.getByText(/X2\/Dah, X2\/Dal, X2\/Dbh 외 1개.*평균과 RMS/);
  await expect(meter).toHaveText("X2/Dah, X2/Dal, X2/Dbh 외 1개의 전류가 같은 시각에 1,000배 넘게 뛰었습니다. 가장 큰 기록은 X2/Dah의 498.6 µs, −24.5 µA → −121.9 kA입니다. 평균과 RMS가 크게 달라질 수 있습니다.");
  await expect(page.getByText(/전류가 같은 시각/)).toHaveCount(1);
  await expect(button(page, "알림 닫기")).toHaveCount(2);
  log(await meter.innerText());
  const bridge = page.getByRole("tabpanel", { name: "파형 · bridge.litzsim" });
  log(await checkTrace(page, bridge, log, "X2/Dah_A"));
  for (const viewport of viewports) {
    await page.setViewportSize(viewport);
    await button(circuit, "전체 보기").click();
    await expect(meter).toBeVisible();
    await shot("meters-" + viewport.width);
  }
  await language("en");
  const english = page.getByText(/Current jumped.*mean and RMS/);
  await expect(english).toContainText(/X2\/Dah, X2\/Dal, X2\/Dbh and 1 more.*X2\/Dah at 498\.6 µs \(−24\.5 µA → −121\.9 kA\)/);
  log(await english.innerText());
  // Return focus to the diagram so the settings tooltip does not cover the card.
  await button(circuit, "전체 보기").click();
  await expect(page.getByRole("tooltip").filter({ hasText: "Settings" })).toHaveCount(0);
  await shot("meters-en");
  await language("ko");
  await expect(meter).toBeVisible();
  await closeCard(meter);
  await button(circuit, "X2/Dah 보기").click();
  const selected = circuit.locator('[data-part="Dah"][data-selected]');
  await expect(selected).toBeInViewport();
  for (const close of (await button(page, "알림 닫기").all()).reverse()) await close.click();
  await expect(button(page, "알림 닫기")).toHaveCount(0);
  // Show both terminals and the direction of the selected ammeter.
  await selected.hover();
  await page.mouse.wheel(0, -950);
  await expect.poll(async () => (await selected.boundingBox())?.height).toBeGreaterThan(40);
  await expect(meter).toHaveCount(0);
  await shot("meter-selected");
}
