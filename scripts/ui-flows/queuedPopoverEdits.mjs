import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, settings, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "응답을 기다리는 동안 팝업에서 누른 단추와 체크";
export const expected = "권장 간격이 저장과 실행에 쓰이고, 두 표시를 연달아 끄고 도면을 눌러도 둘 다 꺼진다";
export const files = ["plugin/editor.jsx", "plugin/properties.jsx", "plugin/rules.js"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const saved = page.getByRole("tab", { name: "buck.litzsim", exact: true });
  const read = () => JSON.parse(readFileSync(join(work, "buck.litzsim"), "utf8"));
  const form = page.locator("[data-edit-fields]");
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const save = button(circuit, "저장");
  await button(circuit, "전체 보기").click();
  await part("L1").dblclick();
  const release = await holdOperation(page, "apply", expect);
  await form.getByRole("checkbox", { name: "이름 표시" }).click();
  await release(async () => {
    await form.getByRole("checkbox", { name: "값 표시" }).click();
    await canvas.click({ position: { x: 20, y: 20 } });
  });
  await expect(form).toBeHidden();
  await save.click();
  await expect(saved).toBeVisible();
  const { showName, showValue } = read().parts.L1;

  const started = [];
  page.on("request", request => {
    if (!request.url().includes("/api/plugins")) return;
    const { operation, input } = request.postDataJSON() ?? {};
    if (operation?.endsWith(".start")) started.push(input.document.simulation.timeStep_s);
  });
  const recommend = async action => {
    if (read().simulation.timeStep_s !== 1e-6) {
      await settings(circuit);
      await submit(form.locator('[data-parameter="timeStep_s"]'), "1u");
      await expect(form).toBeHidden();
      await save.click();
      await expect(saved).toBeVisible();
    }
    expect(read().simulation.timeStep_s).toBe(1e-6);
    await part("R1").click();
    const release = await holdOperation(page, "apply", expect);
    await canvas.press("Shift+f");
    await release(async () => {
      await settings(circuit);
      await button(form, "500 ns 적용").click();
      await button(circuit, action).click();
    });
  };
  await recommend("저장");
  await expect(saved).toBeVisible();
  const savedStep = read().simulation.timeStep_s;
  await recommend("실행");
  await waitForRun(circuit);
  expect({ showName, showValue, savedStep, started }).toEqual({
    showName: false, showValue: false, savedStep: 5e-7, started: [5e-7],
  });
}
