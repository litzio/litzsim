import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "위상천이 PWM의 셋째 이후 위상에서 AC 스윕";
export const expected = "phase3 단자에서 시작하면 그 입력만 교란 위치가 되고 위상 지령이 도 단위로 나오며 한 점이 측정된다. 두 위상을 함께 움직이는 PI는 이유와 함께 거절되고 PI의 출력 단자에서는 시작할 수 있다";
export const files = ["plugin/ac-sweep.jsx", "plugin/ac-sweep.js", "plugin/bode-screen.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "단일단 OBC · 매트릭스형 DAB 사본 만들기");
  const panel = page.getByRole("region", { name: "AC 스윕" });
  const shot = name => page.screenshot({ path: join(evidence, `${name}.png`) });
  const menu = async target => {
    await canvas.locator(target).click({ button: "right" });
    return page.getByRole("menuitem", { name: /^AC 스윕/ });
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
  await common.click();
  await expect(panel.getByText("PI.out → Xmod/MATH_PHI.in2")).toBeVisible();
  log("ok common angle");

  await (await menu('[data-pin="PSPWM.phase3"]')).click();
  await expect(panel.getByText("Xmod/MATH_P3.out → PSPWM.phase3")).toBeVisible();
  const reference = panel.getByRole("combobox", { name: "기준 신호" });
  await expect(reference.locator("option:checked")).toHaveText("교란 직후 (deg)");
  for (const name of ["Xmod/MATH_P3 위상 지령 (deg)", "Xmod/MATH_P4 위상 지령 (deg)"]) {
    await expect(reference.getByRole("option", { name, exact: true })).toHaveCount(1);
  }
  await shot("third-leg");

  // The line voltage keeps moving the operating point, so a settled response is not expected here.
  // One attempt after a short start-up is enough to see a measured point.
  await panel.getByRole("textbox", { name: "시작 주파수" }).fill("2000");
  await panel.getByRole("textbox", { name: "끝 주파수" }).fill("2000");
  await panel.getByRole("textbox", { name: "측정점 수" }).fill("1");
  await button(panel, "› 고급 설정").click();
  await panel.getByRole("textbox", { name: "기동 대기" }).fill("4");
  await panel.getByRole("combobox", { name: "최소 정착 방식" }).selectOption("manual");
  await panel.getByRole("textbox", { name: "최소 정착" }).fill("0");
  await button(panel, "AC 스윕 실행 · 1점").click();
  await button(panel, "보드선도 보기 · 완료").waitFor();
  const bode = page.getByRole("tabpanel", { name: /^보드선도/ });
  await expect(bode.getByText("완료 · 1점", { exact: true })).toBeVisible();
  await expect(bode.getByText("Xmod/MATH_P3.out → PSPWM.phase3")).toBeVisible();
  await shot("measured");
}
