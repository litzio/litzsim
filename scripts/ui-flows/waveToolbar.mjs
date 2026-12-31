import { copyFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { button, start, waitForRun, runPicker, stableFields } from "../ui-actions.mjs";

export const feature = "파형 머리 폭";
export const expected = "실행 기록과 파형 도구가 좁은 창에서도 보인다";
export const files = ["plugin/waveform.jsx"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();

  async function inspect(name, kind) {
    await page.getByRole("tab", { name, exact: true }).click({ button: "right" });
    const opened = page.waitForEvent("popup");
    await page.getByRole("menuitem", { name: "새 창으로 옮기기" }).click();
    const popup = await opened;
    const tab = popup.getByRole("tabpanel");
    const more = button(popup, "파형 도구");
    await button(popup, "그래프 1에 신호 추가").click();
    await popup.getByRole("checkbox", { name: "VC_V", exact: true }).check();
    await popup.keyboard.press("Escape");
    await expect(button(popup, "그래프 1 그림 복사")).toBeEnabled();
    if (kind === "run") await expect(runPicker(popup)).toBeVisible();
    const bar = popup.locator("[data-wave-toolbar]");
    const from = popup.getByLabel("X축 시작 (s)");
    const menu = popup.getByRole("dialog", { name: "파형 도구" });
    const axis = button(menu, "각 그래프에 X축 표시");
    let top;
    for (const width of [1440, 1024, 800, 720, 640, 560, 480]) {
      if (kind === "run" && width === 480) await button(bar, "전체 보기").focus();
      await popup.setViewportSize({ width, height: 800 });
      await expect.poll(() => tab.evaluate(el => el.clientWidth)).toBe(width);
      await popup.mouse.move(2, 2);
      const shot = suffix => popup.screenshot({ path: join(evidence, kind + width + suffix + ".png"), animations: "disabled" });
      await expect(more).toBeInViewport({ ratio: 1 });
      if (kind === "run") {
        await expect(runPicker(popup)).toBeInViewport({ ratio: 1 });
        if (width === 480) await expect(more).toBeFocused();
      }
      if (width === 1440) {
        await expect(button(bar, "각 그래프에 X축 표시")).toBeVisible();
        await expect(button(bar, "전체 그래프 그림 복사")).toBeVisible();
      }
      top ??= (await more.boundingBox()).y;
      await expect.poll(async () => (await more.boundingBox()).y).toBe(top);
      await shot("");
      if (kind === "run" && (width === 1440 || width === 640)) {
        await button(popup, "그래프 1에 신호 추가").click();
        const search = popup.getByLabel("신호 검색");
        await stableFields(popup.getByRole("dialog").filter({ has: search }), expect, {
          input: search, selector: "input[type=search]",
        });
        await popup.keyboard.press("Escape");
        await button(popup, "그래프 1 축·격자").click();
        const dialog = popup.getByRole("dialog", { name: "그래프 1 축·격자" });
        await dialog.getByRole("checkbox", { name: "자동" }).first().uncheck();
        const min = dialog.getByLabel("최소").first();
        await stableFields(dialog, expect, { input: min });
        await min.fill("?");
        await stableFields(dialog, expect, { actions: [["잘못된 최소", () => button(dialog, "적용").click()]] });
        await expect(dialog.getByRole("alert")).toBeVisible();
        await shot("-invalid-axis");
        await popup.keyboard.press("Escape");
      }
      const bounds = await bar.evaluate(el => [...el.querySelectorAll("button")].map(b => {
        const { left, right, top, width, height } = b.getBoundingClientRect();
        return [b.ariaLabel || b.textContent, Math.round(left), Math.round(right), top,
          left >= 0 && right <= innerWidth && (b.disabled || b.contains(document.elementFromPoint(left + width / 2, top + height / 2)))];
      }));
      log(kind + width + " " + JSON.stringify(bounds));
      expect(bounds.every(b => b[4])).toBe(true);
      await more.press("Enter");
      await expect(from).toBeInViewport({ ratio: 1 });
      await expect(button(popup, "전체 그래프 그림 복사")).toBeInViewport({ ratio: 1 });
      await shot("-menu");
      if (kind === "run" && (width === 1440 || width === 640)) {
        await stableFields(menu, expect, { input: from });
        await from.fill("?");
        await stableFields(menu, expect, { actions: [["잘못된 시작", () => from.press("Enter")]] });
        await expect(menu.getByRole("alert")).toBeVisible();
        await shot("-invalid-time");
      }
      if (width === 640 || width === 480) {
        const pressed = await axis.getAttribute("aria-pressed");
        await axis.press("Space");
        await expect(axis).toHaveAttribute("aria-pressed", String(pressed !== "true"));
        await axis.press("Space");
        await expect(axis).toHaveAttribute("aria-pressed", pressed);
      }
      if (kind === "run" && width === 480) {
        await from.fill("100u");
        await from.press("Enter");
        await expect(from).not.toHaveValue("0");
        await button(menu, "전체 보기").press("Enter");
        await expect(more).toBeFocused();
        await more.press("Enter");
        await expect(from).toHaveValue("0");
      }
      await popup.keyboard.press("Escape");
      await expect(from).toBeHidden();
    }
  }
  await inspect("파형 · buck.litzsim", "run");
  const wave = readdirSync(join(work, "runs"), { recursive: true }).find(name => name.endsWith(".litzwave"));
  copyFileSync(join(work, "runs", wave), join(work, "buck.litzwave"));
  await button(page, "탐색기 펼치기").click();
  await page.getByRole("treeitem").filter({ hasText: "buck.litzwave" }).click();
  await inspect(/buck\.litzwave/, "file");
}
