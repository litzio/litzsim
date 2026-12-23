import { join } from "node:path";
import { button, start, submit } from "../ui-actions.mjs";

export const feature = "블록 도움말";
export const expected = "타일 툴팁·타일과 도면의 우클릭 메뉴·속성의 ?가 도움말을 열고, 1366×768에서 스크롤 없이 속성 칸과 소자 글자를 가리지 않으며, 다른 소자 선택·되돌리기·탭 전환 뒤에 남지 않으며, 입력하던 값은 그대로 있다";
export const files = ["plugin/part-help.js", "plugin/part-help.jsx", "plugin/part-tile.jsx", "plugin/schematic.jsx", "plugin/properties.jsx", "plugin/editor.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1366, height: 768 });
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

  const shot = name => page.screenshot({ path: join(evidence, name + ".png") });
  // Positions settle after the popover opens, so each check waits for the box it expects.
  const besidePanel = async name => {
    await expect.poll(async () => {
      const [box, edge] = [await help.boundingBox(), await panel.boundingBox()];
      return box.x + box.width <= edge.x;
    }, { message: `${name}: 속성 칸을 가리지 않음` }).toBe(true);
    await expect.poll(() => help.evaluate(page => {
      const popup = page.closest('[data-slot="popover-content"]');
      const { top, bottom } = popup.getBoundingClientRect();
      return popup.scrollHeight <= popup.clientHeight && top >= 0 && bottom <= innerHeight;
    }), { message: `${name}: 스크롤 없이 들어감` }).toBe(true);
    await shot(name);
  };

  const sinTile = button(page, "사인 (sin)");
  await expect(sinTile).toHaveAttribute("title", /입력 각도의 사인을 출력합니다\.\n입력 in: 각도 \[rad\]\n.*배치$/);
  await sinTile.click({ button: "right" });
  await menuHelp.click();
  await expect(help, "놓기 전 타일의 도움말").toHaveAttribute("data-part-help", "sin");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect.poll(async () => {
    const [box, tile] = [await help.boundingBox(), await sinTile.boundingBox()];
    return box.x >= tile.x + tile.width;
  }, { message: "타일을 가리지 않음" }).toBe(true);
  await shot("tile-menu");
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);
  await expect(canvas.locator("[data-part]"), "도움말만 보고 배치하지 않음").toHaveCount(0);
  log("ok tile");

  await place("저항 R", "R1");
  await place("사인 (sin)", "SIN1");
  await expect(canvas.getByText("rad", { exact: true })).toBeVisible();
  await question.click();
  await expect(help).toHaveAttribute("data-part-help", "sin");
  await expect(help.locator('[data-help-pin="in"]')).toContainText("각도 [rad]");
  await expect(help.locator("math"), "화면 낭독기가 읽을 식").toHaveCount(1);
  await besidePanel("sin");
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
  await part("R1").click();
  await expect(help, "다른 소자 선택").toHaveCount(0);
  await part("SIN1").click();
  await expect(question).toBeVisible();
  await expect(help, "다시 선택").toHaveCount(0);
  log("ok selection");

  await part("SIN1").click({ button: "right" });
  await menuHelp.click();
  await expect(help, "우클릭 메뉴").toHaveAttribute("data-part-help", "sin");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect.poll(async () => {
    const box = await help.boundingBox();
    const drawn = [await part("SIN1").boundingBox(), await canvas.getByText("rad", { exact: true }).boundingBox(),
      await canvas.getByText("SIN1", { exact: true }).boundingBox()];
    return drawn.every(item => box.x + box.width <= item.x || item.x + item.width <= box.x);
  }, { message: "소자와 글자를 가리지 않음" }).toBe(true);
  await shot("menu");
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
  await besidePanel("phase-shift");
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

  // A tile with a help menu still drags onto the sheet.
  await button(page, "코사인 (cos)").dragTo(canvas, { targetPosition: { x: 120, y: 480 } });
  await part("COS1").waitFor();
  await place("파크 변환 (αβ → dq)", "AB2DQ1");
  await question.click();
  await expect(help.getByRole("group", { name: "출력" }).locator("[data-help-pin]")).toHaveCount(2);
  const alignment = await panel.getByRole("combobox", { name: "축 정렬" }).locator("option").allTextContents();
  for (const choice of alignment) await expect(help.getByText(choice, { exact: true })).toBeVisible();
  await besidePanel("park");
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);

  // The longest helps still fit without scrolling.
  for (const [name, id, type] of [["전류 센서", "CS1", "currentSensor"], ["곱셈", "MUL1", "multiply"], ["적분기", "INT1", "integrator"],
    ["PI 제어기", "PI1", "pi"], ["전달함수", "TF1", "transferFunction"], ["디지털 PWM", "DPWM1", "digitalPwm"],
    ["N채널 MOSFET M", "Q1", "nmos"], ["다이오드 D", "D1", "diode"], ["이상 변압기", "T1", "idealTransformer"],
    ["사인 전압원 S", "V1", "sine"], ["신호 입력 전류원", "I1", "signalCurrent"]]) {
    await place(name, id);
    await question.click();
    await expect(help).toHaveAttribute("data-part-help", type);
    await besidePanel(type);
    await page.keyboard.press("Escape");
    await expect(help).toHaveCount(0);
  }
  log("ok long helps");

  // A subcircuit block has no drawing of its type and no terminals of its own to list.
  await part("R1").click();
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Load");
  await naming.waitFor({ state: "hidden" });
  await part("X1").click();
  await question.click();
  await expect(help).toHaveAttribute("data-part-help", "subcircuit");
  await expect(help.locator("[data-help-pin]")).toHaveCount(0);
  await besidePanel("subcircuit");
  await page.keyboard.press("Escape");
  await expect(button(page, "Load")).toHaveAttribute("title", /^Load\n.+\n.*배치$/);
  await part("AB2DQ1").click();
  log("ok subcircuit");

  await button(page, "색상 모드: 라이트").click();
  await question.click();
  await besidePanel("park-dark");
  await page.setViewportSize({ width: 1366, height: 420 });
  await expect.poll(() => help.evaluate(page => {
    const popup = page.closest('[data-slot="popover-content"]');
    return popup.scrollHeight > popup.clientHeight && popup.scrollWidth <= popup.clientWidth && popup.getBoundingClientRect().bottom <= innerHeight;
  }), { message: "낮은 창에서는 팝오버 안에서만 세로 스크롤" }).toBe(true);
  await shot("park-low");
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1366, height: 768 });
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  await expect(async () => {
    if (await theme.getAttribute("aria-label") !== "색상 모드: 라이트") await theme.click();
    await expect(theme).toHaveAccessibleName("색상 모드: 라이트", { timeout: 500 });
  }).toPass();
  return "SIN1·PSPWM1·AB2DQ1, 긴 도움말 11종과 서브회로 확인";
}
