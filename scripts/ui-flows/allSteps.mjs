import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { settings, start } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "저장 간격이 null인 회로 열기";
export const expected = "저장 간격이 빈칸이고 모든 스텝이 표시되며 숫자 간격에 수식 결과가 나오지 않는다";
export const files = ["plugin/properties.jsx"];

export async function run(page, work, log, expect) {
  await start(page, work, "새 회로…");
  const circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const rc = JSON.parse(readFileSync("examples/rc.litzsim", "utf8"));
  rc.simulation.outputStep_s = null;
  writeFileSync(join(work, "all-steps.litzsim"), JSON.stringify(rc));
  const numeric = await openCase(page, work, circuit, "all-steps");
  await settings(numeric);
  const blank = page.locator('[data-parameter="outputStep_s"]');
  await expect(blank).toHaveValue("");
  await expect(blank).toHaveAttribute("placeholder", "모든 스텝");
  const form = page.locator("[data-edit-fields]");
  await expect(form.getByText(/계산 결과/)).toHaveCount(0);
  await expect(form.getByText(/회마다/)).toHaveCount(0);
  await blank.fill("20u");
  await expect(form.getByText("해석 2회마다", { exact: true })).toBeVisible();
  await blank.fill("");
  await expect(form.getByText(/회마다/)).toHaveCount(0);
}
