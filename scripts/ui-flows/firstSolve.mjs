import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, start } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "첫 전기 해의 임시 구동 경고";
export const expected = "실행 뒤 알림에 임시로 끈 스위치와 판정이 달라지는 비교기가 함께 표시된다";
export const files = ["plugin/rules.js"];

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
}
