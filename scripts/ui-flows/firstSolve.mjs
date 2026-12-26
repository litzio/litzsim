import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, start, waitForRun } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "첫 전기 해의 임시 구동과 첫 표본 경고";
export const expected = "실행 뒤 알림에 임시 구동의 소자 경로와 저장 상태 변화에 따른 첫 표본 경고가 표시된다";
export const files = ["plugin/rules.js"];

// The clocked PI starts at 10 V while the capacitor holds 5 V.
// Sample the charging current at zero so both diagnostics name C.
const conflict = {
  version: 34, simulation: { timeStep_s: 1e-7, stopTime_s: 12e-6 },
  parts: {
    GND: { type: "ground", parameters: {} },
    E: { type: "constant", parameters: { value: 10 } },
    K: { type: "pi", parameters: { kp: 0, ki: 0, min: 0, max: 20, initialIntegral: 10,
      sampleClock: { mode: "fixed", frequency_Hz: 100000, phase_deg: 180 } } },
    Y: { type: "signalVoltage", parameters: {} },
    M: { type: "currentSensor", parameters: { gain: 1 } },
    C: { type: "capacitor", parameters: { initialVoltage_V: 5, capacitance_F: 1e-5, esr_ohm: 0 } },
    SM: { type: "sampler", parameters: { soc: { mode: "fixed", frequency_Hz: 100000, phase_deg: 0 } },
      record: { output: true } },
  },
  nets: { g: ["GND.ref", "C.n", "Y.n"], e: ["E.out", "K.in"], k: ["K.out", "Y.in"],
    y: ["Y.p", "M.p"], c: ["M.n", "C.p"], m: ["M.out", "SM.in"], sm: ["SM.out"] },
  layout: { E: { x: 0, y: 6 }, K: { x: 6, y: 6 }, Y: { x: 12, y: 6 }, M: { x: 18, y: 2 },
    C: { x: 24, y: 6 }, GND: { x: 12, y: 10 }, SM: { x: 25, y: -3 } },
};

export async function run(page, work, log, expect) {
  const circuit = JSON.parse(readFileSync(resolve(import.meta.dirname, "../../examples/obc-switch.litzsim"), "utf8"));
  circuit.simulation.stopTime_s = 10e-6;
  writeFileSync(join(work, "startup.litzsim"), JSON.stringify(circuit));
  await start(page, work, "새 회로…");
  const initial = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const tab = await openCase(page, work, initial, "startup");
  await button(tab, "실행").click();
  const notice = page.getByText(/0초에 임시로 끈 구동/);
  await expect(notice).toContainText("X1/FastL");
  await expect(notice).toContainText("X1/FastHcmd");
  await waitForRun(tab);
  writeFileSync(join(work, "conflict.litzsim"), JSON.stringify(conflict));
  const next = await openCase(page, work, tab, "conflict");
  await button(next, "실행").click();
  const combined = page.getByText(/첫 표본 값이 탐침 폭에 따라/);
  await expect(combined).toContainText("저장 소자의 상태");
  await expect(combined).toContainText("관련 소자 C");
}
