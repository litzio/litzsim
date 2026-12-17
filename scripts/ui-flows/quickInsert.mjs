import { start } from "../ui-actions.mjs";

export const feature = "빈 격자에서 빠른 삽입";
export const expected = "검색 칸에 초점이 오고 Esc로 닫힌다";
export const files = ["plugin/editor.jsx", "plugin/start-screen.jsx", "plugin/schematic.jsx", "plugin/part-tile.jsx"];

export async function run(page, work) {
  const canvas = await start(page, work, "새 회로…");
  const point = await canvas.evaluate(element => {
    const background = element.querySelector("[data-background]");
    if (element.querySelector("[data-part]")) throw new Error("Open a fresh empty circuit.");
    if (!background?.getAttribute("fill")?.startsWith("url(")) throw new Error("Turn on the schematic grid.");
    const preview = [...document.querySelectorAll("[data-background]")].find(node =>
      node !== background && node.ownerSVGElement?.querySelector("pattern")
      && node.getBoundingClientRect().width === 0);
    if (!preview) throw new Error("Keep the start screen with its preview open in the background.");

    const { left, top, width, height } = element.getBoundingClientRect();
    return { x: left + width / 2, y: top + height / 2 };
  });

  await page.mouse.dblclick(point.x, point.y);
  const search = page.getByRole("textbox", { name: "삽입할 소자 검색" });
  await search.waitFor({ timeout: 2000 });
  if (!await search.evaluate(element => element === document.activeElement)) {
    throw new Error("Expected focus in the quick-insert search.");
  }
  await page.keyboard.press("Escape");
  await search.waitFor({ state: "hidden" });
  return "Quick insert opened on the gridded canvas with the start screen in the background.";
}
