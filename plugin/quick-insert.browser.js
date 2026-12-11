// In a Litzio Host, open LitzSim and wait for the start screen's example preview.
// Create a fresh empty circuit from that screen and keep the start tab open.
// playwright-cli run-code --filename=plugin/quick-insert.browser.js
async (page) => {
  const canvas = page.getByRole("application", { name: "회로도 편집 영역" });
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
