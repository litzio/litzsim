import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, start } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "비교기의 지나친 전환 알림";
export const expected = "실행 중에 알림 한 장과 비교기로 가는 단추가 나오고, 닫은 알림은 되풀이되지 않으며, 단추를 누르면 서브회로 안의 비교기도 선택된다";
export const files = ["plugin/editor.jsx", "plugin/rules.js"];

const root = resolve(import.meta.dirname, "../..");

export async function run(page, work, log, expect, evidence) {
  const circuitFile = name => join(work, name + ".litzsim");
  // Long enough that every check happens while the run is going.
  const circuit = JSON.parse(readFileSync(join(root, "tests/fixtures/comparator-chatter.litzsim"), "utf8"));
  circuit.simulation.stopTime_s = 1e-3;
  for (const name of ["flat", "nested"]) writeFileSync(circuitFile(name), JSON.stringify(circuit));
  const core = (...args) => JSON.parse(execFileSync(join(root, "target/plugin/litzsim/bin/litzsim.exe"), args, { encoding: "utf8" }));
  const ops = join(work, "ops.json");
  writeFileSync(ops, JSON.stringify([{ op: "createSubcircuit", name: "Trip", ids: ["CMP", "REF"] }]));
  const { revision } = core("inspect", circuitFile("nested"), "--json", "--only", "revision");
  core("apply", circuitFile("nested"), "--expect", revision, "--ops", ops, "--only", "receipt");

  await page.setViewportSize({ width: 1920, height: 1080 });
  await start(page, work, "새 회로…");
  let tab = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  for (const [name, id] of [["flat", "CMP"], ["nested", "X1/CMP"]]) {
    tab = await openCase(page, work, tab, name);
    await button(tab, "실행").click();
    const card = page.getByText(new RegExp(`5,000번 이상 전환해 .*: ${id}\\.`));
    await expect(card, name + " 실행 중 알림").toHaveCount(1);
    const stop = tab.getByRole("button", { name: /^■ 중지/ });
    await expect(stop, "알림이 나올 때 실행 중").toBeVisible();
    log(`${name}: ${await card.innerText()}`);
    await page.screenshot({ path: join(evidence, name + "-notice.png"), animations: "disabled" });
    // The card can cover the status bar. Later status replies must not bring it back.
    await button(page.getByRole("listitem").filter({ has: card }), "알림 닫기").click();
    await expect(card).toHaveCount(0);
    await button(tab, id + " 보기").click();
    await expect(tab.locator('[data-part="CMP"][data-selected]'), name + "의 선택된 비교기").toHaveCount(1);
    await page.waitForTimeout(1000);
    await expect(card, "되풀이하지 않는 알림").toHaveCount(0);
    await expect(stop, "비교기를 볼 때 실행 중").toBeVisible();
    await page.screenshot({ path: join(evidence, name + "-selected.png"), animations: "disabled" });
    await stop.click();
    await expect(tab.getByRole("status").filter({ hasText: /^중지됨/ }), "중지 결과").toBeAttached();
    await expect(button(tab, id + " 보기"), "중지한 뒤에도 남는 단추").toBeVisible();
  }
}
