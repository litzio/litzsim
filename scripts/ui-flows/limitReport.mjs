import { copyFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, chooseFile, start, waitForRun } from "../ui-actions.mjs";

export const feature = "#992 시안: 한계에 걸린 블록";
export const expected = "네 경우와 걸리지 않은 실행을 두 안과 두 창 크기로 캡처한다";
export const files = ["plugin/limit-report.jsx"];

const cases = resolve(import.meta.dirname, "limit-cases");
const signals = { none: ["PI_out"], startup: ["PI_V_out"], held: ["PI_I_out"], cycle: ["PI1_out"], several: ["G_out"] };
const sizes = [[1920, 1080], [1366, 768]];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await start(page, work, "새 회로…");
  let from = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  for (const name of (process.env.LIMIT_CASES ?? "none,startup,held,cycle,several").split(",")) {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.evaluate(() => { globalThis.__limitPlan = "a"; });
    const file = join(work, name + ".litzsim");
    copyFileSync(join(cases, name + ".litzsim"), file);
    await button(from, "열기…").click();
    await chooseFile(page, file);
    const circuit = page.getByRole("tabpanel", { name: new RegExp(`^${name}\\.litzsim(?:,|$)`) });
    await circuit.getByRole("application", { name: "회로도 편집 영역" }).waitFor();
    from = circuit;
    const library = button(circuit, "부품");
    if (await library.getAttribute("aria-pressed") === "true") await library.click();
    await button(circuit, "실행").click();
    await waitForRun(circuit);
    const wave = page.getByRole("tabpanel", { name: `파형 · ${name}.litzsim` });
    await button(wave, "그래프 1에 신호 추가").click();
    const boxes = page.getByRole("checkbox");
    await boxes.first().waitFor();
    log("channels " + (await boxes.evaluateAll(all => all.map(b => b.getAttribute("aria-label") ?? b.closest("label")?.textContent))).join(" "));
    for (const channel of signals[name]) await page.getByRole("checkbox", { name: channel, exact: true }).check();
    await page.keyboard.press("Escape");
    await page.waitForTimeout(800);
    const popover = page.getByRole("table", { name: "한계에 걸린 블록" });
    const line = circuit.locator("[data-limit-line]");
    const badges = circuit.locator("[data-limit-badge]");
    for (const plan of ["a", "b"]) for (const [width, height] of sizes) {
      await page.evaluate(p => { globalThis.__limitPlan = p; }, plan);
      await page.setViewportSize({ width: width - 2, height });
      await page.setViewportSize({ width, height });
      await button(circuit, "전체 보기").click();
      await page.waitForTimeout(400);
      const shot = step => page.screenshot({ path: join(evidence, `${name}-${plan}${step}-${width}.png`) });
      await shot(1);
      if (plan === "a" && await line.count()) {
        log(`${name} ${width}: ${await line.innerText()}`);
        await line.click();
        await popover.waitFor();
        await page.waitForTimeout(200);
        await shot(2);
        log((await popover.innerText()).replaceAll("\n", " | "));
        const rows = popover.getByRole("button");
        await rows.last().click();
        await page.waitForTimeout(500);
        log(`list still open after a row: ${await popover.count()}`);
        await shot(3);
        if (await popover.count()) await page.keyboard.press("Escape");
      }
      if (plan === "b" && await badges.count()) {
        log(`${name} ${width}: ${await badges.evaluateAll(all => all.map(item => item.getAttribute("aria-label")).join(" / "))}`);
        await badges.last().locator("text").click();
        await popover.waitFor();
        await page.waitForTimeout(200);
        await shot(2);
        await popover.getByRole("button").last().click();
        await page.waitForTimeout(500);
        await shot(3);
        if (await popover.count()) await page.keyboard.press("Escape");
      }
      const up = circuit.getByRole("button", { name: "회로", exact: true });
      if (await up.count()) await up.first().click();
      await circuit.getByRole("application", { name: "회로도 편집 영역" }).click({ position: { x: 5, y: 5 } });
    }
  }
}
