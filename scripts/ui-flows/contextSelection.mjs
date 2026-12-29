import { join } from "node:path";
import { button, start, waitForRun } from "../ui-actions.mjs";

export const feature = "도면에서 연달아 우클릭";
export const expected = "열린 메뉴의 선택 표시와 동작이 마지막 소자·도선·빈 곳을 따르고 선택 안의 우클릭과 키보드는 선택을 유지한다";
export const files = ["plugin/editor.jsx", "plugin/schematic.jsx", "plugin/rules.js"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const item = name => page.getByRole("menuitem", { name });
  // An open menu hides the drawing from the accessibility tree and covers it with a backdrop.
  const drawing = page.getByRole("application", { name: "회로도 편집 영역", includeHidden: true });
  const part = id => drawing.locator(`[data-part="${id}"]`);
  const selected = () => drawing.locator("[data-part][data-selected]").evaluateAll(nodes => nodes.map(n => n.dataset.part).sort());
  const right = async target => {
    const [x, y] = await target.evaluate(node => {
      const box = node.getBoundingClientRect();
      return [box.x + box.width / 2, box.y + box.height / 2];
    });
    await page.mouse.click(x, y, { button: "right" });
  };
  const dismiss = async () => {
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toHaveCount(0);
  };

  await button(circuit, "전체 보기").click();
  await part("C1").click();
  await part("R1").click({ modifiers: ["Control"] });
  await part("R1").click({ button: "right" });
  await expect(item(/^선택 소자 비활성/)).toBeVisible();
  await right(part("C1"));
  await expect.poll(selected).toEqual(["C1", "R1"]);
  await right(part("L1"));
  await expect.poll(selected).toEqual(["L1"]);
  await expect(item(/^통과/)).toBeEnabled();
  await page.screenshot({ path: join(evidence, "outside.png"), animations: "disabled" });

  await right(drawing.locator('[data-segment][data-net="input"]').first());
  await expect(item("도선 삭제")).toBeVisible();
  await expect(drawing.locator('[data-net="input"][data-selected]').first()).toBeAttached();
  await expect(drawing.locator('[data-route-net="input"]').first()).toBeAttached();
  expect(await selected()).toEqual([]);
  await page.screenshot({ path: join(evidence, "wire.png"), animations: "disabled" });
  const box = await drawing.boundingBox();
  await page.mouse.click(box.x + 15, box.y + 15, { button: "right" });
  await expect(item(/격자 보기/)).toBeVisible();
  await expect(item(/삭제/)).toHaveCount(0);
  await expect(drawing.locator("[data-selected]")).toHaveCount(0);
  await dismiss();

  await part("L1").click();
  for (const key of ["Shift+F10", "ContextMenu"]) {
    await drawing.press(key);
    await expect(item(/^회전/)).toBeVisible();
    expect(await selected()).toEqual(["L1"]);
    await dismiss();
  }

  await page.setViewportSize({ width: 1920, height: 1080 });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "전체 보기").click();
  await part("C1").click({ button: "right" });
  await expect(item(/^통과/)).toBeDisabled();
  await right(part("L1"));
  await expect(item("파형에 추가")).toBeVisible();
  await expect(item(/^통과/)).toBeEnabled();
  await item("기록").hover();
  const current = page.getByRole("menuitemcheckbox", { name: "전류" });
  await expect(current).toBeChecked();
  await page.screenshot({ path: join(evidence, "recording.png"), animations: "disabled" });
  await page.keyboard.press("Escape");
  await expect(current).toBeHidden();
  await item("파형에 추가").hover();
  await item(/^그래프 1/).click();
  await expect(page.getByLabel(/^그래프 1:.*L1_A/)).toBeVisible();

  await part("C1").click({ button: "right" });
  await expect(item(/^통과/)).toBeDisabled();
  await right(part("L1"));
  await expect.poll(selected).toEqual(["L1"]);
  await item(/^삭제/).click();
  await expect(part("L1")).toHaveCount(0);
  await expect(part("C1")).toBeVisible();
  await expect(page.getByRole("menu", { includeHidden: true })).toHaveCount(0);
}
