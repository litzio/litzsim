import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "흰 도면 위의 선택·경고 표시 색";
export const expected = "소자·네트 라벨·여러 개·도선을 고른 표시와 짝 없는 라벨의 경고색이 다크 모드의 흰 도면에서도 라이트 모드와 같은 정도로 읽히고, 고른 강조색의 색상을 따른다";
export const files = ["plugin/schematic.jsx"];

// Fixed before the change: the usual limits for shapes and for text, and the drift allowed from light mode.
const SHAPE = 3, TEXT = 4.5, DRIFT = 1.2;

// Runs in the page: the contrast of each mark as painted over the white sheet.
function measure(svg) {
  const context = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
  const paint = (color, opacity, under = "#fff") => {
    Object.assign(context, { globalAlpha: 1, fillStyle: under });
    context.fillRect(0, 0, 1, 1);
    Object.assign(context, { globalAlpha: Number(opacity), fillStyle: color });
    context.fillRect(0, 0, 1, 1);
    return [...context.getImageData(0, 0, 1, 1).data].slice(0, 3);
  };
  const luminance = rgb => rgb.map(n => n / 255).map(n => n <= 0.04045 ? n / 12.92 : ((n + 0.055) / 1.055) ** 2.4)
    .reduce((sum, n, i) => sum + n * [0.2126, 0.7152, 0.0722][i], 0);
  const contrast = (a, b) => {
    const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
    return (high + 0.05) / (low + 0.05);
  };
  const white = [255, 255, 255];
  const marks = {};
  const box = svg.querySelector(":scope > rect[stroke-dasharray]");
  if (box) {
    const style = getComputedStyle(box);
    const fill = paint(style.fill, style.fillOpacity);
    marks.outline = contrast(paint(style.stroke, style.strokeOpacity), white);
    const label = svg.querySelector('[data-label="Tag_ff_1:id"]');
    marks.text = contrast(paint(getComputedStyle(label).fill, 1, `rgb(${fill})`), fill);
    marks.fill = contrast(fill, white);
  }
  const wire = svg.querySelector(':scope > path[stroke-width="8"][stroke-opacity="0.9"]');
  if (wire) marks.wire = contrast(paint(getComputedStyle(wire).stroke, 0.9), white);
  marks.warning = contrast(paint(getComputedStyle(svg.querySelector('[data-label="Tag_aux:id"]')).fill, 1), white);
  return marks;
}

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "새 회로…");
  const pfc = JSON.parse(readFileSync(new URL("../../examples/pfc.litzsim", import.meta.url)));
  pfc.parts.Tag_aux = { type: "label", parameters: { text: "aux" } };
  pfc.layout.Tag_aux = { x: 28, y: 28 };
  writeFileSync(join(work, "circuit.litzsim"), JSON.stringify(pfc));
  const part = id => canvas.locator(`[data-part="${id}"]`);
  await part("Feed").waitFor({ timeout: 15000 });
  await button(page, "전체 보기").click();
  const center = async locator => {
    const box = await locator.boundingBox();
    return [box.x + box.width / 2, box.y + box.height / 2];
  };
  await page.mouse.move(...await center(part("Feed")));
  await page.keyboard.down("Control");
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -120);
  await page.keyboard.up("Control");

  const selected = canvas.locator("[data-part][data-selected]");
  const wire = canvas.locator('[data-segment][data-terminals~="Feed.out"]').first();
  const scenes = {
    part: async () => { await part("Feed").click(); await expect(selected).toHaveCount(1); },
    label: async () => { await part("Tag_ff_1").click(); await expect(selected).toHaveCount(1); },
    several: async () => {
      await part("Feed").click();
      await part("Tag_ff_1").click({ modifiers: ["Shift"] });
      await part("Tag_aux").click({ modifiers: ["Shift"] });
      await expect(selected).toHaveCount(3);
    },
    wire: async () => {
      await page.mouse.click(...await wire.evaluate(path => {
        const at = path.getPointAtLength(path.getTotalLength() / 2).matrixTransform(path.getScreenCTM());
        return [at.x, at.y];
      }));
      await expect(canvas.locator("[data-segment][data-selected]")).not.toHaveCount(0);
    },
  };
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  const setTheme = name => expect(async () => {
    if (await theme.getAttribute("aria-label") !== `색상 모드: ${name}`) await theme.click();
    await expect(theme).toHaveAccessibleName(`색상 모드: ${name}`, { timeout: 500 });
  }).toPass();
  const svg = canvas.locator("svg[data-revision]");
  const results = {};
  for (const [mode, name] of [["light", "라이트"], ["dark", "다크"]]) {
    await setTheme(name);
    for (const [scene, select] of Object.entries(scenes)) {
      await canvas.press("Escape");
      await select();
      await page.mouse.move(0, 0);
      for (const accent of ["blue", "plum", "violet", "teal", "green", "graphite"]) {
        // Settings changes the accent the same way.
        await page.evaluate(value => { document.documentElement.dataset.accent = value; }, accent);
        results[`${mode} ${accent} ${scene}`] = await svg.evaluate(measure);
        if (accent === "blue" || accent === "plum") {
          await canvas.screenshot({ path: join(evidence, `${mode}-${accent}-${scene}.png`) });
        }
      }
    }
  }
  for (const [name, marks] of Object.entries(results)) {
    log(name + " " + Object.entries(marks).map(([mark, value]) => `${mark} ${value.toFixed(2)}`).join(", "));
  }
  for (const [name, marks] of Object.entries(results)) {
    const light = results[name.replace("dark", "light")];
    for (const [mark, value] of Object.entries(marks)) {
      if (mark !== "fill") expect(value, `${name}: ${mark} 대비`).toBeGreaterThanOrEqual(mark === "text" || mark === "warning" ? TEXT : SHAPE);
      expect(Math.max(value / light[mark], light[mark] / value), `${name}: ${mark} 라이트 모드와의 차이`).toBeLessThanOrEqual(DRIFT);
    }
  }
}
