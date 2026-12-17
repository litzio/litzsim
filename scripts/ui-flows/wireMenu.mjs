import { button, start } from "../ui-actions.mjs";

export const feature = "복수 선택 중 도선 삭제";
export const expected = "선택한 가지가 사라지고 모든 소자가 남는다";
export const files = ["plugin/editor.jsx", "plugin/schematic.jsx"];

export async function run(page, work) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const branch = '[data-segment][data-net="voltage_sample"]';
  const parts = async () => canvas.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part));

  await button(page, "전체 보기").click();
  const before = await parts();
  await canvas.locator('[data-part="ERR_I"]').click();
  await canvas.locator('[data-part="PI_I"]').click({ modifiers: ["Control"] });

  // An SVG path's bounding-box center can miss the ink. Click its actual midpoint.
  const wire = await canvas.locator(branch).evaluateAll(paths => {
    const longest = paths.reduce((a, b) => a.getTotalLength() > b.getTotalLength() ? a : b);
    const midpoint = longest.getPointAtLength(longest.getTotalLength() / 2);
    const { x, y } = midpoint.matrixTransform(longest.getScreenCTM());
    return { x, y };
  });
  await page.keyboard.down("Control");
  await page.mouse.click(wire.x, wire.y);
  await page.keyboard.up("Control");
  // Horizontal SVG paths have zero bounding-box height. Check the painted hit target.
  const selected = canvas.locator(`${branch}[data-selected]`);
  await selected.waitFor({ state: "attached" });
  if (!await selected.evaluate((path, { x, y }) => document.elementsFromPoint(x, y).includes(path), wire)) {
    throw new Error("Selected branch is not under the pointer.");
  }
  const selectedParts = await canvas.locator("[data-part][data-selected]").count();
  if (selectedParts !== 2) throw new Error(`Expected two selected parts, got ${selectedParts}`);

  await page.mouse.click(wire.x, wire.y, { button: "right" });
  const remove = page.getByRole("menuitem", { name: /삭제/ });
  const label = await remove.innerText();
  await remove.click();
  await canvas.locator(branch).first().waitFor({ state: "detached" });
  const after = await parts();
  const missing = before.filter(id => !after.includes(id));
  if (label !== "도선 삭제" || missing.length) {
    throw new Error(`Expected only the wire branch to be removed, got “${label}” and missing parts [${missing}]`);
  }
  return "The voltage sample branch was removed and every part is still present.";
}
