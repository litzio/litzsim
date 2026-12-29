import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "위상천이 PWM의 레그 수";
export const expected = "배선된 블록의 레그 수를 늘리면 이미 있던 단자와 배선은 제자리에 남고 아래에 위상 입력과 게이트 쌍이 생기며, 범위를 벗어난 값은 거절되어 저장을 막고, 입력 중 저장·되돌리기·선택 변경·실행 뒤에도 값이 맞으며, 2로 돌아가 저장한 파일에는 legs가 남지 않는다";
export const files = ["plugin/parts.js", "plugin/properties.jsx", "plugin/value-fields.js", "plugin/schematic.jsx", "plugin/part-help.js"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "CLLLC 배터리 충전 전류 제어 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^clllc-current-loop\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const panel = page.locator("[data-edit-fields]");
  const legs = panel.locator('[data-parameter="legs"]');
  const undo = button(circuit, "되돌리기");
  const blocked = circuit.locator("[data-run-blocked]");
  const stored = () => JSON.parse(readFileSync(join(work, "clllc-current-loop.litzsim"), "utf8")).parts.PWM.parameters;
  const shot = name => page.screenshot({ path: join(evidence, `${name}.png`) });
  // The whole example is small on the sheet, so the block is captured at a size that shows its terminal names.
  const closeUp = async name => {
    for (let step = 0; step < 4; step++) await button(circuit, "확대").click();
    await part("PWM").scrollIntoViewIfNeeded();
    await shot(name);
    await button(circuit, "전체 보기").click();
  };
  // Each terminal from the frequency input, in tenths of a grid pitch: the view may move, the block does not change.
  const terminals = () => canvas.locator('[data-pin^="PWM."]').evaluateAll(pins => {
    const at = Object.fromEntries(pins.map(pin => [pin.dataset.pin, pin.getBoundingClientRect()]));
    const [origin, pitch] = [at["PWM.frequency"], (at["PWM.gateB"].x - at["PWM.frequency"].x) / 2];
    return Object.fromEntries(Object.entries(at).map(([pin, { x, y }]) =>
      [pin, [x - origin.x, y - origin.y].map(offset => Math.round(10 * offset / pitch) / 10)]));
  });

  await part("PWM").dblclick();
  await expect(panel.getByText("가변 주파수·위상천이 PWM")).toBeVisible();
  await expect(legs).toHaveValue("2");
  const two = await terminals();
  expect(two).toEqual({
    "PWM.frequency": [0, 0], "PWM.phase": [0, 2],
    "PWM.gateA": [2, -1], "PWM.gateB": [2, 0], "PWM.gateC": [2, 2], "PWM.gateD": [2, 3],
  });

  // A wired block takes two more legs: its own terminals stay and the new ones follow below.
  await submit(legs, "4");
  await expect.poll(async () => Object.keys(await terminals()).length, { message: "네 레그의 단자" }).toBe(12);
  const four = await terminals();
  expect(four, "이미 있던 단자는 제자리, 새 단자는 아래").toEqual({
    ...two, "PWM.phase3": [0, 4], "PWM.gateE": [2, 4], "PWM.gateF": [2, 5], "PWM.phase4": [0, 6], "PWM.gateG": [2, 6], "PWM.gateH": [2, 7],
  });
  await expect(canvas.getByText("φ4", { exact: true })).toBeVisible();
  await closeUp("four-legs");
  log("ok four legs");

  // A count outside 2 to 6 or with a fraction is refused and stops a save.
  await part("PWM").dblclick();
  for (const value of ["7", "1", "2.5"]) {
    await submit(legs, value);
    await expect(legs, value).toHaveAttribute("aria-invalid", "true");
    await expect(panel.getByRole("alert")).toContainText("legs must be an integer from 2 to 6");
  }
  await button(circuit, "저장").click();
  await expect(blocked).toHaveText("저장 안 함 · PWM 레그 수: 입력 오류");
  await shot("refused");
  await legs.press("Escape");
  await part("PWM").dblclick();
  await expect(legs).toHaveValue("4");
  await expect(panel.getByRole("alert")).toHaveCount(0);
  expect(Object.keys(await terminals())).toHaveLength(12);
  log("ok refused");

  // Leaving the field with a new count applies it before the action that took the focus.
  await legs.fill("3");
  await button(circuit, "저장").click();
  await expect.poll(() => stored().legs, { message: "저장한 레그 수" }).toBe(3);
  await part("PWM").dblclick();
  await expect(legs).toHaveValue("3");
  await legs.fill("5");
  await undo.click();
  await part("PWM").dblclick();
  await expect(legs).toHaveValue("5");
  await expect(legs).not.toHaveAttribute("data-circuit-draft");
  await undo.click();
  await part("PWM").dblclick();
  await expect(legs).toHaveValue("3");
  await legs.fill("6");
  await part("PH").click();
  await expect(legs).toHaveCount(0);
  await part("PWM").dblclick();
  await expect(legs).toHaveValue("6");
  await expect.poll(async () => Object.keys(await terminals()).length, { message: "여섯 레그의 단자" }).toBe(18);
  await expect(canvas.getByText("φ6", { exact: true })).toBeVisible();
  await closeUp("six-legs");
  log("ok drafts");

  // Back at two legs the block is the one it was, the file has no legs and the circuit runs.
  await part("PWM").dblclick();
  await legs.fill("2");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await part("PWM").dblclick();
  await expect(legs).toHaveValue("2");
  expect(await terminals()).toEqual(two);
  await button(circuit, "저장").click();
  await expect.poll(() => "legs" in stored(), { message: "기본값은 저장하지 않음" }).toBe(false);
  await shot("two-legs");
}
