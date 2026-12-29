import { button, holdOperation, start, submit } from "../ui-actions.mjs";

export const feature = "전원의 값 검증과 되돌리기 중 제출";
export const expected = "음수 피크와 되돌리기 전의 초안을 거절하고 Esc로 오류를 지운다";
export const files = ["plugin/editor.jsx", "plugin/properties.jsx", "plugin/field-edits.js", "plugin/value-fields.js"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "3상 평형 계통과 DQ 변환 사본 만들기");
  await button(page, "전체 보기").click();
  const part = id => canvas.locator(`[data-part="${id}"]`);
  await part("Ra").dblclick();
  const resistance = page.locator('[data-parameter="resistance_ohm"]');
  const checking = await holdOperation(page, "apply", expect);
  await resistance.fill("25");
  await resistance.press("Tab");
  await checking(() => part("Rb").dblclick());
  await expect(button(page, "되돌리기")).toBeEnabled();
  await expect(resistance).toHaveValue("Rphase");
  await part("Ra").dblclick();
  await expect(resistance).toHaveValue("25");
  await part("Va").dblclick();
  const peak = page.locator('[data-parameter="amplitude_V"]');
  await expect(peak).toHaveValue("Vpeak");
  const edits = [];
  page.on("request", request => {
    if (request.url().includes("/api/plugins") && request.postDataJSON()?.operation?.endsWith(".apply")) edits.push(request);
  });
  await submit(peak, "-100");
  await expect(page.getByText("0 이상의 유한한 전압을 입력하세요.", { exact: true })).toBeVisible();
  await peak.press("Escape");
  const undo = await holdOperation(page, "undo", expect);
  await button(page, "되돌리기").click();
  await part("Va").dblclick();
  await undo(async () => {
    await submit(peak, "150");
    await peak.press("Tab");
  });
  await expect(page.getByText("회로가 바뀌었습니다. 초안을 확인하고 다시 적용하세요.", { exact: true })).toBeVisible();
  await expect(peak).toHaveValue("150");
  await peak.press("Escape");
  await part("Va").dblclick();
  await expect(peak).toHaveValue("Vpeak");
  await expect(peak).toHaveAttribute("aria-invalid", "false");
  expect(edits).toHaveLength(0);
}
