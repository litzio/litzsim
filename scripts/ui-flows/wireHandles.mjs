import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";
import { GRID } from "../../plugin/rules.js";

export const feature = "RC 도선 가지 선택과 꺾은 배선";
export const expected = "분기점을 한 칸 옮기고 되돌릴 수 있으며, 고른 가지만 지우고 같은 격자에서 분기점과 직선 사이를 오갈 때 미리보기와 클릭이 일치한다";
export const files = ["plugin/editor.jsx", "plugin/schematic.jsx", "plugin/rules.js", "plugin/edit-preview.js"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "새 회로…");
  const file = join(work, "circuit.litzsim");
  const rc = JSON.parse(readFileSync(new URL("../../examples/rc.litzsim", import.meta.url)));
  rc.nets.output = rc.nets.output.filter(pin => pin !== "VC.p");
  writeFileSync(file, JSON.stringify(rc));
  const pin = name => canvas.locator(`[data-pin="${name}"]`);
  await pin("C1.n").waitFor();
  await button(page, "전체 보기").click();

  // Measure scene coordinates in the actual zoomed SVG, including fractional grid hits.
  const point = (x, y) => pin("C1.n").evaluate((node, coords) => {
    const p = new DOMPoint(...coords).matrixTransform(node.getScreenCTM());
    return [p.x, p.y];
  }, [x * GRID, y * GRID]);
  const click = async (x, y) => page.mouse.click(...await point(x, y));
  const selected = canvas.locator("[data-segment][data-selected]");
  const left = async () => {
    await click(1, 3);
    await expect(selected).toHaveAttribute("data-terminals", /V1\.n/);
    await expect(canvas.locator('[data-handle="junction"]')).toHaveCount(1);
  };
  const wiring = canvas.locator("[data-wiring]");
  await left();
  const junction = canvas.locator('[data-handle="junction"]');
  const drawing = canvas.locator("svg[data-revision]");
  const before = await drawing.getAttribute("data-revision");
  await page.mouse.move(...await point(4, 3));
  await page.mouse.down();
  await page.mouse.move(...await point(5, 3));
  await page.mouse.up();
  await expect(drawing).not.toHaveAttribute("data-revision", before);
  await left();
  await expect(junction, "놓은 분기점").toHaveAttribute("cx", String(5 * GRID));
  await canvas.press("Control+z");
  await expect(drawing).toHaveAttribute("data-revision", before);
  await left();
  await expect(junction, "되돌린 분기점").toHaveAttribute("cx", String(4 * GRID));
  await click(10, 3);
  await expect(selected).toHaveAttribute("data-terminals", /VC\.n/);
  await canvas.press("Delete");
  const branch = terminal => canvas.locator(`[data-net="ground"][data-terminals~="${terminal}"]`);
  await expect(branch("VC.n")).toHaveCount(0);
  await expect(branch("V1.n").first()).toBeAttached();
  await button(page, "되돌리기").click();
  await expect(branch("VC.n").first()).toBeAttached();
  await left();
  await click(4, 3);
  await expect(page.getByText(/도선 가지를 구분할 수 없습니다/).first()).toBeVisible();
  await expect(selected).toHaveCount(0);

  await left();
  await pin("C1.n").click();
  await expect(wiring).toHaveAttribute("data-wiring", "free");
  await canvas.press("Escape");
  await left();
  await page.mouse.move(...await point(8, 3));
  await page.mouse.down();
  await page.mouse.move(...await point(9, 4));
  await expect(wiring).toHaveAttribute("data-wiring", "free");
  await page.mouse.up();
  await expect(wiring).toHaveCount(0);

  for (const order of [[3.75, 4], [4, 3.75]]) {
    await pin("VC.p").click();
    await click(10, 0);
    await expect(canvas.locator("[data-bend]")).toHaveCount(1);
    for (const x of order) {
      await page.mouse.move(...await point(x, 3));
      await expect(wiring).toHaveAttribute("data-wiring", x === 4 ? "refused" : "ok");
    }
    await click(order[1], 3);
    await expect(wiring).toHaveCount(0);
    if (order[1] === 4) {
      await expect(page.getByText(/분기할 위치가 모호합니다/).first()).toBeVisible();
      await expect(branch("VC.p")).toHaveCount(0);
    } else {
      await expect(branch("VC.p").first()).toBeAttached();
      await button(page, "저장").click();
      await expect.poll(() => JSON.parse(readFileSync(file)).nets.ground).toContain("VC.p");
    }
  }
}
