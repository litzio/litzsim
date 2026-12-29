import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "편집기 옆 패널 여닫기";
export const expected = "패널만 미끄러지고 도면은 고정된다. 닫는 즉시 초점이 빠지고 도중에 되돌릴 수 있다";
export const files = ["plugin/editor.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const editor = page.getByRole("region", { name: "LitzSim 회로 편집기" });
  const rail = editor.locator("[data-editor-rail]");
  const library = button(rail, "부품");
  const symbol = canvas.locator('[data-part="L1"]');
  const left = editor.locator("[data-left-view]");
  const right = editor.locator('[data-panel="properties"]');
  const hide = right.getByRole("button", { name: /^속성 패널 숨기기/ });
  const shot = name => page.screenshot({ path: join(evidence, name + ".png") });
  const key = side => canvas.press(side === "left" ? "Control+[" : "Control+]");
  const overflow = () => rail.evaluate(nav => nav.parentElement.scrollWidth - nav.parentElement.clientWidth);
  await symbol.waitFor();
  await button(editor, "전체 보기").click();

  // Pause in the same turn as the toggle, before the first paint even on a slow Host.
  await rail.evaluate(nav => {
    const frame = nav.parentElement;
    frame.slides = () => document.getAnimations().filter(({ effect }) =>
      frame.contains(effect.target) && effect.target.matches("[data-left-view], [data-panel], [inert], [data-left-panel-resize]"));
    new MutationObserver(() => {
      for (const animation of frame.slides()) {
        if (animation.playState === "running") animation.pause();
      }
    }).observe(frame, { childList: true, subtree: true });
  });
  const count = () => rail.evaluate(nav => nav.parentElement.slides().filter(a => !a.effect.target.matches("[data-left-panel-resize]")).length);
  log(await rail.evaluate(nav => "Panel duration " + getComputedStyle(nav).getPropertyValue("--duration-panel")));
  expect(await count()).toBe(0);
  const fixed = async before => {
    const after = await symbol.boundingBox();
    for (const axis of ["x", "y"]) expect(Math.abs(after[axis] - before[axis]), "L1 " + axis).toBeLessThanOrEqual(1);
  };
  const seek = fraction => rail.evaluate((nav, fraction) => {
    const frame = nav.parentElement;
    const slides = frame.slides();
    for (const slide of slides) slide.currentTime = fraction * slide.effect.getTiming().duration;
    const slide = slides.find(a => !a.effect.target.matches("[data-left-panel-resize]"));
    const panel = slide.effect.target;
    const { left, right, width, top } = panel.getBoundingClientRect();
    const edge = frame.getBoundingClientRect().left + frame.clientLeft + frame.clientWidth;
    if (panel.inert) panel.querySelector("button:not(:disabled), input")?.focus();
    // Hit the exposed strip on entry and through the inert panel on exit.
    const x = panel.inert ? (left < nav.getBoundingClientRect().right ? right - 6 : left + 6)
      : panel.hasAttribute("data-left-view") ? right + 6 : left - 6;
    return { left, right, width, edge, start: nav.getBoundingClientRect().right,
      drawing: Boolean(document.elementFromPoint(x, top + 100)?.closest("[data-background], [data-part]")),
      inert: panel.inert, focused: panel.contains(document.activeElement), overflow: frame.scrollWidth - frame.clientWidth };
  }, fraction);
  async function finish(before) {
    await rail.evaluate(nav => nav.parentElement.slides().forEach(a => a.finish()));
    await expect.poll(() => rail.evaluate(nav => nav.parentElement.slides().length)).toBe(0);
    await expect(editor.locator("[inert]")).toHaveCount(0);
    await expect(canvas).toHaveCSS("margin-left", "0px");
    await expect(canvas).toHaveCSS("margin-right", "0px");
    for (const panel of await editor.locator("[data-left-view], [data-panel]").all()) await expect(panel).toHaveCSS("transform", "none");
    await fixed(before);
  }

  async function slide(side, open, action, { capture, reverse, normalOverflow = 0 } = {}) {
    const before = await symbol.boundingBox();
    await action();
    expect(await count(), side + (open ? " 열기" : " 닫기")).toBe(1);
    const isLeft = side === "left";
    const panel = isLeft ? left : right;
    expect(await panel.count()).toBe(Number(open));
    if (isLeft) expect(await library.getAttribute("aria-pressed")).toBe(String(open));
    const visible = box => isLeft ? box.right - box.start : box.edge - box.left;
    const first = await seek(0);
    expect(Math.abs(visible(first) - (open ? 0 : first.width))).toBeLessThanOrEqual(1);
    await fixed(before);
    const mid = await seek(0.5);
    expect(visible(mid)).toBeGreaterThan(1);
    expect(visible(mid)).toBeLessThan(mid.width - 1);
    expect(mid.inert).toBe(!open);
    expect(mid.drawing, "패널이 지나가는 자리에서 도면 조작").toBe(true);
    if (!open) expect(mid.focused).toBe(false);
    if (isLeft) expect(await editor.locator("[data-left-panel-resize][aria-controls]").count()).toBe(Number(open));
    expect(first.overflow).toBe(normalOverflow);
    expect(mid.overflow).toBe(normalOverflow);
    await fixed(before);
    log(side + (open ? " open " : " close ") + JSON.stringify(mid));
    if (capture) await shot(capture);
    if (reverse) {
      await key(side);
      const reversed = await seek(0);
      expect(Math.abs(visible(mid) - visible(reversed))).toBeLessThanOrEqual(1);
      expect(reversed.inert).toBe(open);
      await fixed(before);
    }
    await finish(before);
    expect(await panel.count()).toBe(Number(reverse ? !open : open));
    expect(await overflow()).toBe(normalOverflow);
  }

  for (const mode of ["light", "dark"]) {
    if (mode === "dark") await page.getByRole("button", { name: /^색상 모드/ }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    await slide("left", false, () => library.click());
    await slide("left", true, () => key("left"), { capture: mode + "-left" });
    await slide("right", false, () => hide.click(), { capture: mode + "-right" });
    await slide("right", true, () => editor.locator("[data-properties-show]").click());
  }
  const resistance = right.locator('[data-parameter="resistance_ohm"]');
  await canvas.locator('[data-part="R1"]').click();
  await resistance.fill("470");
  await slide("right", false, () => resistance.press("Control+]"), { reverse: true });
  await expect(resistance).toHaveValue("470");
  await button(page, "되돌리기").click();
  await expect(resistance).toHaveValue("Rload");
  await slide("left", false, () => key("left"));
  await slide("left", true, () => library.click(), { reverse: true });

  // Use physical pointer coordinates while the drawing extends under the sliding panel.
  await library.click();
  await seek(0.5);
  const part = await symbol.boundingBox();
  const x = part.x + part.width / 2, y = part.y + part.height / 2;
  await page.mouse.click(x, y);
  await expect(symbol).toHaveAttribute("data-selected", "true");
  await page.mouse.wheel(0, -120);
  await expect.poll(async () => (await symbol.boundingBox()).width).toBeGreaterThan(part.width);
  const zoomed = await symbol.boundingBox();
  expect(Math.abs(zoomed.x + zoomed.width / 2 - x)).toBeLessThanOrEqual(1);
  expect(Math.abs(zoomed.y + zoomed.height / 2 - y)).toBeLessThanOrEqual(1);
  await page.mouse.move(x, y - 120);
  await page.mouse.down({ button: "middle" });
  await page.mouse.move(x + 40, y - 120);
  await page.mouse.up({ button: "middle" });
  await fixed({ ...zoomed, x: zoomed.x + 40 });
  await page.mouse.dblclick(x - 80, y - 120);
  const insert = editor.getByRole("dialog", { name: "빠른 소자 삽입" });
  await expect(insert).toBeVisible();
  expect(Math.abs((await insert.boundingBox()).x - (x - 80))).toBeLessThanOrEqual(1);
  await page.keyboard.press("Escape");
  await finish(await symbol.boundingBox());
  await button(editor, "전체 보기").click();
  await button(rail, "스윕").click();
  expect(await count()).toBe(0);
  await button(left, "넓게 보기").click();
  await button(rail, "스윕").click();
  expect(await count()).toBe(0);
  await slide("right", false, () => key("right"));
  await page.setViewportSize({ width: 640, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  // At this width the minimum drawing and panel widths already require horizontal scroll.
  await key("left");
  expect(await left.count()).toBe(1);
  expect(await count()).toBe(0);
  const normalOverflow = await overflow();
  await key("left");
  expect(await left.count()).toBe(0);
  expect(await count()).toBe(0);
  await key("right");
  expect(await right.count()).toBe(1);
  expect(await count()).toBe(0);
  await key("right");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await button(editor, "전체 보기").click();
  await slide("left", true, () => library.click(), { capture: "narrow-left", normalOverflow });
}
