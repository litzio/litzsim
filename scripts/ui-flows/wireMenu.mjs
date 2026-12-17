import { button, start, submit } from "../ui-actions.mjs";

export const feature = "서브회로 진단 뒤 선택과 도선 삭제";
export const expected = "진단 뒤 원래 선택만 회전하고 도선을 지우면 고른 가지만 사라진다";
export const files = ["plugin/editor.jsx", "plugin/schematic.jsx", "plugin/subcircuit-view.jsx"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const branch = '[data-segment][data-net="voltage_sample"]';
  const parts = async () => canvas.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part));

  await button(page, "전체 보기").click();
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const selectedIds = () => canvas.locator("[data-part][data-selected]").evaluateAll(nodes => nodes.map(node => node.dataset.part).sort());
  const diagnostic = canvas.locator("[data-diagnostic-part]");
  async function refuseGroup() {
    await part("PI_I").click({ button: "right" });
    await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
    await submit(page.getByRole("textbox", { name: "정의 이름" }), "Loop");
    await expect.poll(() => diagnostic.evaluateAll(nodes => nodes.map(node => node.dataset.diagnosticPart).sort()))
      .toEqual(["LOAD", "PI_I", "PWM", "REF", "ZOH_I", "ZOH_V"]);
    expect(await selectedIds()).toEqual(["PI_I", "REF"]);
  }
  await part("PI_I").click();
  await part("REF").click({ modifiers: ["Control"] });
  await refuseGroup();
  const rotate = page.waitForRequest(req => req.url().includes("/api/plugins") && req.postDataJSON()?.input?.ops?.[0].op === "rotateGroup");
  await canvas.press("Shift+r");
  expect((await rotate).postDataJSON().input.ops[0].ids.sort()).toEqual(["PI_I", "REF"]);
  await expect(diagnostic).toHaveCount(0);
  await button(page, "되돌리기").click();
  await refuseGroup();
  await part("PWM").click();
  await expect(diagnostic).toHaveCount(0);
  expect(await selectedIds()).toEqual(["PWM"]);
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
