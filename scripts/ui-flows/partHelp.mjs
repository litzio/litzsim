import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "블록 도움말";
export const expected = "타일 툴팁·속성의 ?·우클릭 메뉴가 같은 도움말을 열고, 다른 소자 선택·되돌리기·탭 전환 뒤에 남지 않으며, 입력하던 값은 그대로 있다";
export const files = ["plugin/part-help.js", "plugin/part-help.jsx", "plugin/part-tile.jsx", "plugin/properties.jsx", "plugin/editor.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "새 회로…");
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const panel = page.getByRole("complementary", { name: "속성" });
  const question = button(panel, "도움말");
  const help = page.locator("[data-part-help]");
  const menuHelp = page.getByRole("menuitem", { name: "도움말", exact: true });
  const place = async (name, id) => {
    // Enter would accept the connection suggested for the part placed before.
    await button(page, name).click();
    await part(id).waitFor();
  };

  await expect(button(page, "사인 (sin)")).toHaveAttribute("title", /입력 각도의 사인을 출력합니다\.\n입력 in: 각도, 단위 rad\n.*배치$/);

  await place("이득", "GAIN1");
  await expect(button(panel, "삭제")).toBeVisible();
  await expect(question, "도움말이 없는 블록의 단추").toHaveCount(0);
  await part("GAIN1").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "삭제 (Delete)" })).toBeVisible();
  await expect(menuHelp, "도움말이 없는 블록의 메뉴").toHaveCount(0);
  await page.keyboard.press("Escape");

  await place("사인 (sin)", "SIN1");
  await expect(canvas.getByText("rad", { exact: true })).toBeVisible();
  await question.click();
  await expect(help).toHaveAttribute("data-part-help", "sin");
  await expect(help.locator('[data-help-pin="in"]')).toHaveText("in각도 [rad]");
  await page.screenshot({ path: join(evidence, "sin.png") });
  const opened = page.waitForEvent("popup");
  await help.getByRole("link").click();
  const guide = await opened;
  await expect.poll(() => decodeURIComponent(guide.url())).toBe("https://github.com/litzio/litzsim/blob/main/docs/guide/control.md#삼각함수");
  await guide.close();
  log("ok ? and guide link");

  await page.bringToFront();
  if (!await help.count()) await question.click();
  await question.click();
  await expect(help, "?를 다시 누르면 닫힘").toHaveCount(0);
  await question.click();
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);
  await expect(question, "Esc 뒤 초점").toBeFocused();

  // A quick Esc arrives while the focus is still on the button, before the popover takes it.
  await question.click();
  await expect(help).toBeVisible();
  await question.dispatchEvent("keydown", { key: "Escape" });
  await expect(help, "?에 초점이 있을 때의 Esc").toHaveCount(0);
  await expect(question, "Esc 뒤에도 남는 선택").toBeVisible();

  await question.click();
  await expect(help).toBeVisible();
  await part("GAIN1").click();
  await expect(help, "다른 소자 선택").toHaveCount(0);
  await part("SIN1").click();
  await expect(question).toBeVisible();
  await expect(help, "다시 선택").toHaveCount(0);
  log("ok selection");

  await part("SIN1").click({ button: "right" });
  await menuHelp.click();
  await expect(help, "우클릭 메뉴").toHaveAttribute("data-part-help", "sin");
  await page.screenshot({ path: join(evidence, "menu.png") });
  // The open help survives an edit elsewhere only while its part exists.
  await button(page, "되돌리기").click();
  await expect(part("SIN1")).toHaveCount(0);
  await expect(help, "되돌리기로 사라진 소자").toHaveCount(0);
  await button(page, "다시 실행").click();
  await part("SIN1").click();
  await expect(help).toHaveCount(0);
  log("ok menu and undo");

  await question.click();
  await expect(help).toBeVisible();
  const tabs = page.getByRole("tab");
  await expect(tabs).not.toHaveCount(0);
  const circuitTab = page.getByRole("tab", { name: /\.litzsim/ });
  await button(page, "예제…").click();
  await expect(canvas).toBeHidden();
  await expect(help, "탭 전환").toHaveCount(0);
  await circuitTab.click();
  await expect(canvas).toBeVisible();
  await expect(help, "탭 복귀").toHaveCount(0);
  log("ok tab");

  await place("가변 주파수·위상천이 PWM", "PSPWM1");
  const minimum = panel.locator('[data-parameter="minFrequency_Hz"]');
  await minimum.fill("60k");
  await question.click();
  await expect(help).toHaveAttribute("data-part-help", "phaseShiftPwm");
  await expect(minimum, "값 입력 중 도움말").toHaveValue("60k");
  await expect(minimum).not.toHaveAttribute("data-circuit-draft");
  await expect(help.locator('[data-help-pin="phase"]')).toContainText("[°]");
  await page.screenshot({ path: join(evidence, "phase-shift.png") });
  await page.keyboard.press("Escape");
  await minimum.fill("-1");
  await question.click();
  await expect(help).toBeVisible();
  await expect(minimum, "거절된 값 유지").toHaveValue("-1");
  await expect(minimum).toHaveAttribute("aria-invalid", "true");
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);
  await expect(minimum).toHaveValue("-1");
  await minimum.press("Escape");
  await expect(minimum).toHaveValue("60k");
  log("ok values");

  await place("파크 변환 (αβ → dq)", "AB2DQ1");
  await question.click();
  await expect(help.getByRole("group", { name: "출력 단자" }).locator("[data-help-pin]")).toHaveCount(2);
  await page.screenshot({ path: join(evidence, "park.png") });
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);
  return "SIN1·PSPWM1·AB2DQ1 도움말 확인";
}
