import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, cursorAverage, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "직류 전류원의 방향과 부하 전압";
export const expected = "직류 전류원의 2 mA가 1 kΩ에 2 V를 만들고 다시 열어 회전·반전해도 화살표가 p에서 n을 향한다";
export const files = ["plugin/parts.js", "plugin/part-help.js", "plugin/rules.js", "plugin/schematic.jsx", "plugin/properties.jsx"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 960 });
  const canvas = await start(page, work, "새 회로…");
  const circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const pin = id => canvas.locator(`[data-pin="${id}"]`);
  const revision = () => canvas.locator("svg[data-revision]").getAttribute("data-revision");
  const change = async action => {
    const before = await revision();
    await action();
    await expect.poll(revision).not.toBe(before);
  };
  const drop = async (type, x, y) => {
    const tile = circuit.locator(`[data-library="${type}"]`);
    await tile.scrollIntoViewIfNeeded();
    const from = await tile.boundingBox();
    const box = await canvas.boundingBox();
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + x, box.y + box.height / 2 + y, { steps: 8 });
    await expect(canvas.locator("[data-ghost]")).toBeVisible();
    await change(() => page.mouse.up());
  };
  const arrow = async () => {
    const direction = await canvas.evaluate(el => {
      const head = el.querySelector("polygon");
      const point = i => head.points[i].matrixTransform(head.getScreenCTM());
      const [a, b, tip] = [0, 1, 2].map(point);
      const pos = name => el.querySelector(`[data-pin="I1.${name}"]`).getBoundingClientRect();
      const p = pos("p"), n = pos("n");
      const dx = tip.x - (a.x + b.x) / 2, dy = tip.y - (a.y + b.y) / 2;
      return (dx * (n.x - p.x) + dy * (n.y - p.y)) / (Math.hypot(dx, dy) * Math.hypot(n.x - p.x, n.y - p.y));
    });
    expect(direction).toBeCloseTo(1);
  };
  await drop("dcCurrent", -120, -60);
  await arrow();
  await change(() => canvas.press("Shift+f"));
  await drop("resistor", 120, -60);
  await change(() => canvas.press("Shift+r"));
  await drop("ground", -120, 120);
  await button(circuit, "전체 보기").click();
  for (const [a, b] of [["I1.n", "R1.p"], ["I1.p", "R1.n"], ["GND1.ref", "I1.p"]]) {
    await pin(a).click();
    await change(() => pin(b).click());
  }
  for (const [id, label] of [["R1", "전압"], ["I1", "전압"], ["I1", "전류"]]) {
    await part(id).click({ button: "right" });
    await page.getByRole("menuitem", { name: "기록", exact: true }).press("ArrowRight");
    const box = page.getByRole("menuitemcheckbox", { name: label, exact: true });
    if (!await box.isChecked()) await box.press("Space");
    await expect(box).toBeChecked();
    await page.keyboard.press("Escape");
    await page.keyboard.press("Escape");
  }
  await part("I1").dblclick();
  const field = page.getByRole("textbox", { name: /^전류 / });
  await change(() => submit(field, "0.002"));
  await expect(field).toBeHidden();
  await arrow();
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  for (const [mode, file] of [["라이트", "light"], ["다크", "dark"]]) {
    await expect(async () => {
      if (await theme.getAttribute("aria-label") !== `색상 모드: ${mode}`) await theme.click();
      await expect(theme).toHaveAccessibleName(`색상 모드: ${mode}`, { timeout: 500 });
    }).toPass();
    await circuit.screenshot({ path: join(evidence, file + ".png") });
  }
  await part("I1").dblclick();
  await submit(field, "1/0");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await button(circuit, "저장").click();
  await expect(circuit.locator("[data-run-blocked]")).toContainText("저장 안 함");
  await field.press("Escape");
  await part("I1").dblclick();
  await field.fill("3m");
  await part("R1").click();
  await expect(field).toHaveCount(0);
  await part("I1").dblclick();
  await expect(field).toHaveValue("3m");
  await field.fill("4m");
  await button(circuit, "되돌리기").click();
  await part("I1").dblclick();
  await expect(field).toHaveValue("4m");
  await expect(field).not.toHaveAttribute("data-circuit-draft");
  await button(circuit, "되돌리기").click();
  await part("I1").dblclick();
  await expect(field).toHaveValue("3m");
  await field.fill("0.002");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · circuit.litzsim" });
  await button(wave, "그래프 1에 신호 추가").click();
  for (const name of ["R1_V", "I1_V"]) await page.getByRole("checkbox", { name, exact: true }).check();
  await page.keyboard.press("Escape");
  await button(wave, "커서").click();
  await expect.poll(() => cursorAverage(wave, "R1_V")).toBeCloseTo(2);
  await expect.poll(() => cursorAverage(wave, "I1_V")).toBeCloseTo(-2);
  await wave.screenshot({ path: join(evidence, "wave.png") });
  await button(page, "파형 · circuit.litzsim 닫기").click();
  if (await button(circuit, "저장").isEnabled()) await button(circuit, "저장").click();
  const saved = () => JSON.parse(readFileSync(join(work, "circuit.litzsim"), "utf8"));
  await expect.poll(() => saved().parts.I1?.parameters.current_A).toBe(0.002);
  await button(page, "circuit.litzsim 닫기").click();
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await button(circuit, "전체 보기").click();
  await part("I1").dblclick();
  await expect(field).toHaveValue("2m");
  await arrow();
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  for (const key of ["Shift+r", "f"]) {
    await change(() => canvas.press(key));
    await arrow();
  }
  await change(() => button(circuit, "되돌리기").click());
  await arrow();
  await part("I1").dblclick();
  await expect(field).toHaveValue("2m");
  await field.fill("0.005");
  await button(circuit, "저장").click();
  await expect.poll(() => saved().parts.I1.parameters.current_A).toBe(0.005);
  await part("I1").dblclick();
  await field.fill("0.006");
  await button(page, "circuit.litzsim 닫기").click();
  await button(page.getByRole("dialog"), "저장").click();
  await expect.poll(() => saved().parts.I1.parameters.current_A).toBe(0.006);
  return "2 mA, R1_V = 2 V, I1_V = −2 V";
}
