import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "계측기와 센서의 기호";
export const expected = "회전·반전한 센서의 V와 I, 90° 돌린 합산의 부호가 바로 서고 이중 루프 벅에서도 센서가 보인다";
export const files = ["plugin/schematic.jsx", "plugin/part-tile.jsx"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "새 회로…");
  const file = join(work, "circuit.litzsim");
  const sheet = JSON.parse(readFileSync(file));
  const add = (id, type, x, y, parameters = {}, rotation = 0, mirror) => {
    sheet.parts[id] = { type, parameters };
    sheet.layout[id] = { x, y, rotation, mirror };
  };
  add("VM", "voltmeter", 2, 2);
  add("AM", "ammeter", 6, 2);
  add("SUM", "sum", 10, 2, { inputs: "|+-", iconShape: "round" }, 90);
  for (let i = 0; i < 8; i++) {
    const mirror = i >= 4 ? "horizontal" : undefined;
    const x = 2 + 4 * (i % 4), y = i >= 4 ? 14 : 6;
    add("VS" + i, "voltageSensor", x, y, { gain: 1 }, i % 4 * 90, mirror);
    add("CS" + i, "currentSensor", x, y + 4, { gain: 1 }, i % 4 * 90, mirror);
  }
  const show = async (document, id) => {
    writeFileSync(file, JSON.stringify(document));
    await canvas.locator(`[data-part="${id}"]`).waitFor({ timeout: 15000 });
    await button(page, "전체 보기").click();
  };
  await show(sheet, "CS7");
  const library = page.getByRole("complementary", { name: "부품 라이브러리" });
  await library.getByRole("textbox", { name: "부품 검색" }).fill("센서");
  await expect(button(library, "전압 센서").locator("svg text:not([data-label])")).toHaveText("V");
  await expect(button(library, "전류 센서").locator("svg text:not([data-label])")).toHaveText("I");
  const svg = canvas.locator("svg[data-revision]");
  const marks = svg.locator("text").filter({ hasText: /^[VI]$/ });
  await expect(marks).toHaveCount(17);
  expect(await marks.evaluateAll(nodes => nodes.every(node => {
    const { a, b, c, d } = node.getScreenCTM();
    return a > 0 && d > 0 && b === 0 && c === 0;
  }))).toBe(true);
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  for (const [mode, name] of [["light", "라이트"], ["dark", "다크"]]) {
    await expect(async () => {
      if (await theme.getAttribute("aria-label") !== `색상 모드: ${name}`) await theme.click();
      await expect(theme).toHaveAccessibleName(`색상 모드: ${name}`, { timeout: 500 });
    }).toPass();
    const left = await library.boundingBox(), right = await canvas.boundingBox();
    const clip = { x: left.x, y: right.y, width: right.x + right.width - left.x, height: right.height };
    await page.screenshot({ path: join(evidence, mode + ".png"), clip });
  }
  const buck = JSON.parse(readFileSync(new URL("../../examples/buck-dual-loop.litzsim", import.meta.url)));
  await show(buck, "CS");
  await expect(svg.locator("text").filter({ hasText: /^I$/ }).first()).toBeVisible();
  await canvas.screenshot({ path: join(evidence, "buck.png") });
}
