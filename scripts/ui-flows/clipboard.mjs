import { button, start, submit } from "../ui-actions.mjs";

export const feature = "소자 잘라내기·복사·붙여넣기";
export const expected = "Ctrl+X로 자른 소자는 되돌리기 한 번에 돌아오고, 우클릭한 자리와 서브회로 밖에 붙여넣을 수 있으며 숫자 저항값을 쓰는 소자는 다른 회로 탭에도 붙는다";
export const files = ["plugin/editor.jsx", "plugin/rules.js", "plugin/schematic.jsx"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  // Keep a page clipboard instead of the desktop one. A denied read uses the copy kept on screen.
  await page.evaluate(() => {
    let text = "";
    const define = (name, value) => Object.defineProperty(navigator.clipboard, name, { configurable: true, value });
    define("writeText", async value => { text = value; });
    define("readText", () => Promise.reject(new DOMException("Denied in the flow", "NotAllowedError")));
    DataTransfer.prototype.getData = () => text;
  });
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const ids = scope => scope.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part).sort());
  const original = await ids(canvas);

  await part("R1").click();
  await part("C1").click({ modifiers: ["Control"] });
  await canvas.press("Control+x");
  await expect(part("R1"), "자른 R1").toHaveCount(0);
  await expect(part("C1"), "자른 C1").toHaveCount(0);
  await button(circuit, "되돌리기").click();
  await expect.poll(() => ids(canvas), { message: "되돌리기 한 번 뒤의 소자" }).toEqual(original);

  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "복사 (Ctrl+C)" }).click();
  await expect(page.getByRole("menu")).toBeHidden();
  const box = await canvas.boundingBox();
  const at = { x: box.x + 80, y: box.y + 80 };
  await page.mouse.click(at.x, at.y, { button: "right" });
  await page.getByRole("menuitem", { name: "붙여넣기 (Ctrl+V)" }).click();
  await expect.poll(() => ids(canvas), { message: "붙여넣은 저항" }).toEqual([...original, "R2"].sort());
  const pasted = await part("R2").boundingBox();
  log(`pasted R2 at ${Math.round(pasted.x)},${Math.round(pasted.y)} for a click at ${Math.round(at.x)},${Math.round(at.y)}`);
  expect(Math.hypot(pasted.x - at.x, pasted.y - at.y), "우클릭한 자리 근처").toBeLessThan(60);

  // Cut inside a subcircuit and paste outside it.
  await part("R2").click({ button: "right" });
  await page.getByRole("menuitem", { name: "삭제 (Delete)" }).click();
  await expect(page.getByRole("menu")).toBeHidden();
  await part("C1").click();
  await part("R1").click({ modifiers: ["Control"] });
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Load");
  await naming.waitFor({ state: "hidden" });
  await canvas.locator('[data-part^="X"]').dblclick();
  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  await expect(path.getByText(/\(Load\)$/)).toBeVisible();
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "잘라내기 (Ctrl+X)" }).click();
  await expect(page.getByRole("menu")).toBeHidden();
  await expect(part("R1"), "정의 안에서 자른 R1").toHaveCount(0);
  await button(path, "회로").click();
  await expect(path).toBeHidden();
  await canvas.click({ position: { x: 80, y: 80 } });
  await page.keyboard.press("Control+v");
  await expect(part("R1"), "바깥에 붙인 R1").toHaveCount(1);

  // The new circuit has no Rload variable.
  await part("R1").dblclick();
  const resistance = page.locator('[data-parameter="resistance_ohm"]');
  await submit(resistance, "2");
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("2");
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await canvas.focus();
  await page.keyboard.press("Control+x");
  await expect(part("R1"), "바깥에서 다시 자른 R1").toHaveCount(0);
  await button(page, "LitzSim").click();
  await button(page, "새 회로…").click();
  await button(page.getByRole("dialog"), "만들기").click();
  const other = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ }).getByRole("application", { name: "회로도 편집 영역" });
  await other.waitFor();
  await other.click({ position: { x: 120, y: 120 } });
  await page.keyboard.press("Control+v");
  await expect.poll(() => ids(other), { message: "다른 탭에 붙인 소자" }).toEqual(["R1"]);
  return `Pasted R2 ${Math.round(Math.hypot(pasted.x - at.x, pasted.y - at.y))} px from the right click.`;
}
