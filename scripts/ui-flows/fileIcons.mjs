import { copyFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { button, start, waitForRun } from "../ui-actions.mjs";

export const feature = "회로 파일과 파형 파일의 아이콘 구분";
export const expected = "탐색기·파일 창·우클릭 메뉴·탭에서 회로는 회로 기판, 파형은 파형 모양으로 보이고 작업 막대의 LitzSim은 회로 기판 모양이다";
export const files = ["plugin/litzio-plugin.json"];

// The SDK accepts any capitalized name and Litzio draws an unknown one as its default icon,
// so only the drawn shape tells whether the declared names exist.
const circuitIcon = "svg.lucide-circuit-board";
const waveIcon = "svg.lucide-audio-waveform";

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = readdirSync(join(work, "runs"), { recursive: true }).find(name => name.endsWith(".litzwave"));
  copyFileSync(join(work, "runs", wave), join(work, "buck.litzwave"));

  await expect(button(page, "LitzSim").locator(circuitIcon), "작업 막대").toBeVisible();
  await button(page, "탐색기 펼치기").click();
  const row = name => page.getByRole("treeitem").filter({ hasText: name });
  await expect(row("buck.litzsim").locator(circuitIcon), "탐색기의 회로").toBeVisible();
  await expect(row("buck.litzwave").locator(waveIcon), "탐색기의 파형").toBeVisible();
  await page.screenshot({ path: join(evidence, "explorer.png") });

  for (const [file, action, icon] of [
    ["buck.litzsim", "LitzSim에서 회로 열기", circuitIcon],
    ["buck.litzwave", "LitzSim 파형으로 열기", waveIcon],
  ]) {
    await row(file).click({ button: "right" });
    await expect(page.getByRole("menuitem", { name: action }).locator(icon), file + "의 우클릭 메뉴").toBeVisible();
    await page.screenshot({ path: join(evidence, file.split(".")[1] + "-menu.png"), animations: "disabled" });
    await page.keyboard.press("Escape");
    await page.getByRole("menuitem", { name: action }).waitFor({ state: "hidden" });
  }

  await row("buck.litzwave").click();
  await expect(page.getByRole("tab", { name: /buck\.litzwave/ }).locator(waveIcon), "파형 탭").toBeVisible();
  const tab = page.getByRole("tab", { name: "buck.litzsim", exact: true });
  await expect(tab.locator(circuitIcon), "회로 탭").toBeVisible();
  await tab.click();
  await button(circuit, "열기…").click();
  const picker = page.getByRole("dialog", { name: "파일 선택" });
  await expect(picker.getByRole("option", { name: "buck.litzsim" }).locator(circuitIcon), "파일 창의 회로").toBeVisible();
  await page.screenshot({ path: join(evidence, "circuit-dialog.png"), animations: "disabled" });
  await button(picker, "취소").click();
  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  await button(page.getByRole("tabpanel", { name: "LitzSim", exact: true }), "파형 열기…").click();
  await expect(picker.getByRole("option", { name: "buck.litzwave" }).locator(waveIcon), "파일 창의 파형").toBeVisible();
  await page.screenshot({ path: join(evidence, "wave-dialog.png"), animations: "disabled" });
  log("Icons matched in the activity bar, explorer, menus, tabs and file dialog");
}
