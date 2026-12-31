import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, settings as openSettings, start } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";
import { runResistanceSweep } from "./sweep.mjs";

export const feature = "파라미터 스윕의 조건별 해석 경고";
export const expected = "완료와 실패를 유지하고 경고가 있는 조건에서만 건수와 대상, 원인을 확인한다";
export const files = ["plugin/sweep.jsx", "plugin/rules.js"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "새 회로…");
  let circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  for (const [name, path, settings, values] of [
    ["chatter", "tests/fixtures/comparator-chatter.litzsim", { stopTime_s: 7.1e-6 }, "10, 11"],
    ["coarse", "examples/buck.litzsim", { timeStep_s: 2e-6 }, "2, 4"],
    ["source", "examples/buck.litzsim", { timeStep_s: 2e-6, stopTime_s: 100e-6 }, "2, 4"],
    ["mixed", "examples/buck.litzsim", { timeStep_s: 2e-6 }, "2, 0"],
  ]) {
    const doc = JSON.parse(readFileSync(path, "utf8"));
    Object.assign(doc.simulation, settings);
    if (name === "source") doc.parts.V1 = { type: "sine", parameters: { amplitude_V: 10, frequency_Hz: 100000 } };
    writeFileSync(join(work, name + ".litzsim"), JSON.stringify(doc));
    circuit = await openCase(page, work, circuit, name);
    if (name === "source") {
      await openSettings(circuit);
      const dialog = page.getByRole("dialog", { name: "실행 설정" });
      await expect(dialog.getByText("전원 · 100 ns 이하")).toBeVisible();
      await button(circuit, "실행 설정").click();
    }
    const { panel, table, cell } = await runResistanceSweep(page, circuit, expect, values, "0",
      name === "mixed" ? "1개 실패" : "스윕 완료");
    const count = name === "coarse" || name === "source" ? 2 : 1;
    const detail = panel.getByText(name === "chatter" ? /5,000번 이상 전환해 .*: CMP\./
      : name === "source" ? "해석 간격이 전원 주기에 비해 깁니다: V1. 100 ns 이하로 줄이세요."
      : "해석 간격이 스위칭 주기에 비해 깁니다: PWM. 500 ns 이하로 줄이세요.");
    log(await table.innerText());
    for (const [wide, dark] of [[false, false], [true, false], [true, true], [false, true]]) {
      if (wide && !dark) await button(panel, "넓게 보기").click();
      if (wide && dark) {
        await theme.click();
        await expect(theme).toHaveAccessibleName(/다크/);
      }
      if (!wide && dark) await button(panel, "왼쪽에 보기").click();
      await expect(panel.getByText(`조건 2개 가운데 ${count}개에서 해석 경고가 났습니다.`)).toBeVisible();
      if (name === "coarse" && !dark) {
        const viewport = page.viewportSize();
        await page.setViewportSize({ width: 640, height: viewport.height });
        await expect.poll(() => table.evaluate(node => node.parentElement.scrollWidth - node.parentElement.clientWidth),
          { message: "640px에서도 경고와 열기가 가로 스크롤 없이 보임" }).toBe(0);
        expect(await table.locator("th").evaluateAll(headers => headers.filter(node => node.scrollWidth > node.clientWidth)
          .map(node => node.textContent)), "단위까지 모두 보이는 열 머리글").toEqual([]);
        await expect(cell(1, 0).locator(":scope > div"), "숫자 간격이면 계산식 줄이 없음").toHaveCount(0);
        expect(await cell(1, 3).evaluate(node => node.scrollWidth - node.clientWidth), "경고 단추 전체 표시").toBe(0);
        await page.screenshot({ path: join(evidence, wide ? "wide-640.png" : "left-640.png") });
        await page.setViewportSize(viewport);
        await page.screenshot({ path: join(evidence, wide ? "wide-1440.png" : "left-1440.png") });
      }
      if (count === 1) await expect(cell(2, 3)).toHaveText(name === "mixed" ? "실패" : "완료");
      for (let i = 1; i <= count; i++) {
        await expect(cell(i, 3)).toContainText("완료");
        const warning = button(cell(i, 3), "경고 1");
        if (wide) await warning.click();
        else await warning.focus();
        await expect(detail).toBeVisible();
        await expect(warning).toHaveAttribute("aria-expanded", "true");
        await expect(warning).toBeFocused();
      }
      await page.screenshot({ path: join(evidence, name + (wide ? "-wide-" : "-left-") + (dark ? "dark" : "light") + ".png") });
      if (name === "chatter" && dark && !wide) {
        await button(cell(2, 0), "11").click();
        await expect(table.getByRole("row", { selected: true })).toContainText("11");
        await button(cell(1, 3), "경고 1").focus();
      }
      await page.keyboard.press("Escape");
      await expect(detail).toBeHidden();
      await expect(button(cell(count, 3), "경고 1")).toHaveAttribute("aria-expanded", "false");
    }
    await theme.click();
  }
}
