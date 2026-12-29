import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkTrace, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "PWM에 맞춘 제어기를 서브회로로 묶기";
export const expected = "안쪽 샘플러의 위치를 바꾸고 복사해도 바깥 PWM을 계속 따르고, 그 PWM은 지울 수 없으며, 저장한 회로가 실행된다";
export const files = [
  "plugin/editor.jsx", "plugin/rules.js", "plugin/properties.jsx", "plugin/value-fields.js", "plugin/source-preview.jsx",
];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const saved = () => JSON.parse(readFileSync(join(work, "buck-dual-loop.litzsim"), "utf8"));
  await page.evaluate(() => {
    let text = "";
    Object.defineProperty(navigator.clipboard, "writeText", { configurable: true, value: async value => { text = value; } });
    DataTransfer.prototype.getData = () => text;
  });

  await button(page, "전체 보기").click();
  await part("ZOH_V").click();
  await part("REF").click({ modifiers: ["Control"] });
  await part("REF").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Sense");
  await naming.waitFor({ state: "hidden" });
  await expect(part("ZOH_V"), "묶은 샘플러").toHaveCount(0);

  await canvas.locator('[data-part^="X"]').dblclick();
  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  await expect(path.getByText(/\(Sense\)$/), "열린 정의").toBeVisible();
  await part("REF").dblclick();
  await expect(page.getByText("정의에서는 미리 볼 수 없습니다", { exact: false }), "지령 미리보기 안내").toBeVisible();
  await part("ZOH_V").dblclick();
  const reference = page.getByRole("combobox", { name: "기준 PWM" });
  await expect(reference, "안쪽 샘플러의 기준").toHaveValue("@sync");
  await page.getByRole("combobox", { name: "샘플링 위치" }).selectOption("offCenter");
  await expect(button(page, "되돌리기")).toBeEnabled();
  await expect(reference, "위치를 바꾼 뒤의 기준").toHaveValue("@sync");
  await button(page, "되돌리기").click();
  await part("ZOH_V").dblclick();
  await expect(page.getByRole("combobox", { name: "샘플링 위치" })).toHaveValue("pwm");
  await button(path, "회로").click();
  await expect(path).toBeHidden();

  // The copy stays on the sheet that has the PWM, so it needs no new choice.
  await part("ZOH_I").click();
  await canvas.press("Control+c");
  const box = await canvas.boundingBox();
  await page.mouse.move(box.x + 80, box.y + 80);
  await canvas.press("Control+v");
  await expect(part("ZOH1"), "붙여넣은 샘플러").toBeVisible();
  await button(page, "되돌리기").click();
  await expect(part("ZOH1")).toHaveCount(0);

  await part("PWM").click();
  await canvas.press("Delete");
  await expect(page.getByText(/^PWM에 샘플링을 맞춘 소자가 있어 지울 수 없습니다/).first(), "삭제 거절 이유").toBeVisible();
  await expect(part("PWM"), "거절된 삭제 뒤의 PWM").toBeVisible();

  await button(page, "저장").click();
  await expect.poll(() => saved().parts.X1?.clockInputs, { message: "저장한 블록의 PWM" }).toEqual({ sync: "PWM" });
  expect(saved().subcircuits.Sense.parts.ZOH_V.parameters.soc.pwm).toBe("@sync");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck-dual-loop.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
}
