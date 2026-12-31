import { join } from "node:path";
import { button, holdOperation, start } from "../ui-actions.mjs";

export const feature = "위상천이 PWM의 셋째 이후 위상에서 AC 스윕";
export const expected = "phase3 단자에서 시작하면 그 입력만 주입 위치로 보내고, 두 위상을 함께 움직이는 PI는 이유와 함께 거절되며 PI의 출력 단자에서는 시작할 수 있다";
export const files = ["plugin/ac-editor.jsx", "plugin/ac-sweep.js", "plugin/editor.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "단일단 OBC · 매트릭스형 DAB 사본 만들기");
  const shot = name => page.screenshot({ path: join(evidence, `${name}.png`) });
  const menu = async target => {
    await canvas.locator(target).click({ button: "right" });
    return page.getByRole("menuitem", { name: /^AC 스윕(?: ·|$)/ });
  };
  await button(page, "전체 보기").click();

  // One angle of this PI moves the third and fourth legs, so no single command stands for it.
  const refused = await menu('[data-part="PI"]');
  await expect(refused).toHaveText("AC 스윕 · 조작량이 여러 개입니다. 신호선을 선택하세요.");
  await expect(refused).toBeDisabled();
  await shot("two-phases-refused");
  await page.keyboard.press("Escape");
  const common = await menu('[data-pin="PI.out"]');
  await expect(common).toHaveText("AC 스윕");
  // Only the request is checked here. The core refuses it for its stale revision instead of measuring.
  async function starts(item, target) {
    const held = await holdOperation(page, "acSweepStart", expect);
    await item.click();
    let settings;
    await held(input => {
      ({ settings } = input);
      input.expectedRevision = "0".repeat(input.expectedRevision.length);
    });
    expect(settings).toEqual({ target });
    await expect(button(page, "실행")).toBeEnabled();
  }
  await starts(common, { pin: "PI.out" });
  log("ok common angle");
  await starts(await menu('[data-pin="PSPWM.phase3"]'), { pin: "PSPWM.phase3" });
  await shot("third-leg");
}
