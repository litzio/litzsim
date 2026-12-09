// Open a fresh copy of buck-dual-loop.litzsim in the Litzio Host, then run:
// playwright-cli run-code --filename=plugin/wire-context-menu.browser.js
async (page) => {
  const canvas = page.getByRole("application", { name: "회로도 편집 영역" });
  const branch = '[data-segment][data-net="voltage_sample"]';
  const parts = async () => canvas.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part));

  await page.getByRole("button", { name: "전체 보기", exact: true }).click();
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
  await canvas.locator(`${branch}[data-selected]`).waitFor();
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
