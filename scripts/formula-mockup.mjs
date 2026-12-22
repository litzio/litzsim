// SPIKE #959: captures for the three formula entry mockups. Not a product flow.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "./ui-actions.mjs";

export const LONG = "Vout*(1 - Vout/Vin)/(8*L*C*fsw**2) + ESR*Vout*(1 - Vout/Vin)/(L*fsw)*sqrt(1 + (Rload/(2*pi*fsw*L*Ksk))**2)/(1 - D)";
const MULTI = "Vout*(1 - Vout/Vin)/(8*L*C*fsw**2)\n  + ESR*Vout*(1 - Vout/Vin)/(L*fsw)\n  * sqrt(1 + (Rload/(2*pi*fsw*L*Ksk))**2)/(1 - D)";
const BROKEN = "Vout*(1 - Vout/Vin)/(8*L*C*fsw**2)\n  + ESR*Vout*(1 - Vout/Vin)/(L*fsw)\n  * sqrt(1 + (Rload/(2*pi*fsw L*Ksk))**2)/(1 - D)";
const S_EXPR = "Kp + Ki/s\n  + Kd*s/(1 + s/(2*pi*fsw/10))";
const BASE = "Vin\t28\nVout\t15\nL\t22u\nC\t100u\nfsw\t100k\nESR\t10m\nRload\t5\nKsk\t1.2\nD\tVout/Vin\nKd\t2u";

async function paste(input, text) {
  await input.evaluate((node, value) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", value);
    node.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }, text);
}

function measure(page) {
  return page.evaluate(() => {
    const editor = document.querySelector("[data-formula-editor]");
    const canvas = document.querySelector('[aria-label="회로도 편집 영역"]').getBoundingClientRect();
    const area = editor?.querySelector("textarea");
    const box = editor?.closest('[role="dialog"]') ?? editor;
    const r = box?.getBoundingClientRect();
    const overlap = r ? Math.max(0, Math.min(r.right, canvas.right) - Math.max(r.left, canvas.left))
      * Math.max(0, Math.min(r.bottom, canvas.bottom) - Math.max(r.top, canvas.top)) : 0;
    const bar = document.querySelector('[aria-label="수식 줄"]')?.getBoundingClientRect();
    return {
      visible: area ? Math.min(1, area.clientHeight / area.scrollHeight) : null,
      editor: r && [Math.round(r.width), Math.round(r.height)], areaWidth: area?.clientWidth,
      covered: Math.round(overlap), canvas: [Math.round(canvas.width), Math.round(canvas.height)],
      bar: bar && [Math.round(bar.width), Math.round(bar.height)],
    };
  });
}

export function mockupFlow(mode) {
  return async function run(page, work, log, expect) {
    const shots = join(import.meta.dirname, "../tmp/959/shots", mode);
    mkdirSync(shots, { recursive: true });
    const results = {};
    const shot = name => page.screenshot({ path: join(shots, name + ".png") });
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.evaluate(value => { globalThis.litzsimFormulaMockup = value; }, mode);
    await start(page, work, "s-수식으로 보상하는 벅 컨버터 사본 만들기");
    await button(page, "변수").click();
    const table = page.getByRole("table", { name: "회로 변수" });
    const newName = table.getByRole("textbox", { name: "새 변수 이름" });
    const newValue = table.getByRole("textbox", { name: "새 변수 수식 또는 값" });
    const editor = page.locator("[data-formula-editor] textarea");
    await paste(newName, BASE);
    await table.getByRole("textbox", { name: "Kd 수식 또는 값" }).waitFor();

    // Baseline: the visible width of the one-line value cell.
    results.cell = await newValue.evaluate(node => {
      const style = getComputedStyle(node);
      return { width: node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) };
    });

    // 1. Short values from the keyboard: name, Tab, value, Enter or Tab.
    let keys = 0;
    const type = async text => { await page.keyboard.type(text); keys += [...text].length; };
    const press = async key => { await page.keyboard.press(key); keys += 1; };
    await newName.focus();
    await type("Iout"); await press("Tab"); await type("3"); await press("Enter");
    await expect(table.getByRole("textbox", { name: "Iout 수식 또는 값" })).toHaveValue("3");
    await expect(newName).toBeFocused();
    results.shortKeys = keys;
    keys = 0;
    await type("Pout"); await press("Tab"); await type("15*Iout"); await press("Tab");
    await expect(table.getByRole("textbox", { name: "Pout 수식 또는 값" })).toHaveValue("15*Iout");
    await expect(newName).toBeFocused();
    results.shortFormulaKeys = keys;
    results.shortEditorOpened = await page.evaluate(() => !!document.querySelector("[data-formula-editor]"));
    await shot("1-short");

    // 2. A 114-character formula typed into the new row opens the editor once it no longer fits.
    await page.keyboard.type("dV");
    await page.keyboard.press("Tab");
    await page.keyboard.type(LONG);
    await expect(editor).toHaveValue(LONG);
    await page.waitForTimeout(400);
    results.long = await measure(page);
    await shot("2-long-typing");
    await page.keyboard.press("Enter");
    const dV = table.getByRole("textbox", { name: "dV 수식 또는 값" });
    await expect(dV).toHaveValue(LONG);
    // A short formula that refers to dV, so dV may not refer back to it.
    await expect(newName).toBeFocused();
    await page.keyboard.type("Irip");
    await page.keyboard.press("Tab");
    await page.keyboard.type("dV/ESR");
    await page.keyboard.press("Enter");
    await expect(table.getByRole("textbox", { name: "Irip 수식 또는 값" })).toHaveValue("dV/ESR");

    // Then break it into three lines in the existing row.
    await dV.click();
    await expect(editor).toBeFocused();
    await editor.fill(MULTI);
    await page.keyboard.press("Enter");
    await page.waitForTimeout(500);
    results.multi = await measure(page);
    await shot("3-multiline");

    // 3. Completion: Ctrl+Space lists every name, then a prefix narrows it.
    await page.keyboard.press("Control+End");
    await page.keyboard.press("Shift+Enter");
    await page.keyboard.type("  * ");
    await page.keyboard.press("Control+Space");
    await page.getByRole("listbox", { name: "이름 자동 완성" }).waitFor();
    await page.keyboard.press("ArrowDown");
    await page.waitForTimeout(200);
    await shot("4-complete-all");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("listbox", { name: "이름 자동 완성" })).toHaveCount(0);
    await page.keyboard.type("sq");
    await page.getByRole("listbox", { name: "이름 자동 완성" }).waitFor();
    await shot("5-complete-prefix");
    await page.keyboard.press("Tab");
    await expect(editor).toHaveValue(MULTI + "\n  * sqr(");
    await page.keyboard.press("Escape");

    // 4. A syntax error marks the place and says it in Korean.
    await dV.click();
    await editor.fill(BROKEN);
    await page.locator("[data-formula-editor] [role=alert]").waitFor();
    results.error = await page.locator("[data-formula-editor] [role=alert]").textContent();
    await shot("6-error");
    await page.keyboard.press("Escape");

    // 5. An s-expression variable.
    const gc = table.getByRole("textbox", { name: "Gc 수식 또는 값" });
    await gc.click();
    await gc.press("End");
    if (!await editor.count()) await gc.press("Control+Space");
    await editor.waitFor();
    await editor.fill(S_EXPR);
    await page.getByText("미리보기").first().waitFor();
    await page.waitForTimeout(300);
    await page.getByText("미리보기").first().evaluate(node => node.scrollIntoView({ block: "nearest" }));
    await shot("7-s-expression");
    await page.keyboard.press("Escape");

    // Wide view with the same multi-line edit.
    await button(page, "넓게 보기").click();
    await table.getByRole("textbox", { name: "dV 수식 또는 값" }).click();
    await editor.waitFor();
    await page.waitForTimeout(400);
    results.wide = await measure(page);
    await shot("8-wide");
    await page.keyboard.press("Escape");
    writeFileSync(join(shots, "results.json"), JSON.stringify(results, null, 2));
    return JSON.stringify(results);
  };
}
