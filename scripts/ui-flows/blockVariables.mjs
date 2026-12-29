import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, start, submit, waitForRun } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "변수 목록과 표에서 서브회로 블록 값 편집";
export const expected = "선택한 블록에서만 값이 바뀌고 속성·목록·저장·실행이 같은 값을 쓰며 거절된 값은 남는다";
export const files = ["plugin/variable-panel.jsx", "plugin/editor.jsx", "plugin/properties.jsx",
  "plugin/field-edits.js", "plugin/field-commit.jsx", "plugin/value-fields.js", "plugin/schematic.jsx"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "PFC와 CLLC 충전 시스템 사본 만들기");
  const file = join(work, "blocks.litzsim");
  const read = () => JSON.parse(readFileSync(file, "utf8"));
  const doc = JSON.parse(readFileSync(join(work, "pfc-cllc-system.litzsim"), "utf8"));
  doc.variables = { Cbus: "2.04m", fgrid: 50, Vdc: 400, Vgrid: 240 };
  doc.parts.X3 = structuredClone(doc.parts.X2);
  doc.layout.X3 = { x: 10, y: 8 };
  for (const pins of Object.values(doc.nets)) {
    for (const pin of pins.filter(pin => pin.startsWith("X2."))) pins.push(pin.replace("X2.", "X3."));
  }
  writeFileSync(file, JSON.stringify(doc));
  const from = page.getByRole("tabpanel", { name: /^pfc-cllc-system/ });
  const many = await checkMany(page, work, from, doc, log, expect);
  const circuit = await openCase(page, work, many, "blocks");
  if (!await circuit.locator("[data-left-view='variables']").count()) await button(circuit, "변수").click();
  await button(circuit, "전체 보기").click();
  const panel = circuit.locator("[data-left-view='variables']");
  const group = id => panel.getByRole("button", { name: new RegExp("^" + id + " ") });
  const row = key => panel.locator(`[data-variable-row="${key}"]`);
  await expect(row("Vdc")).toBeVisible();
  await expect(group("X2")).toHaveAttribute("aria-expanded", "false");
  await expect(row("X2/Lr")).toHaveCount(0);
  const canvas = circuit.getByRole("application");
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const field = panel.getByRole("textbox", { name: "X2 Lr 값" });
  const search = panel.getByRole("textbox", { name: "변수 찾기" });
  const form = page.locator("[data-edit-fields]");
  const popup = form.locator('[data-parameter="Lr"]');
  const save = button(circuit, "저장");
  const blocked = circuit.locator("[data-run-blocked]");
  const capture = async (name, show) => {
    for (const width of [1440, 1920]) {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 1080 });
      for (const mode of ["light", "dark"]) {
        if (await page.locator("html").getAttribute("data-theme") !== mode) {
          await page.getByRole("button", { name: /^색상 모드/ }).click();
          await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
        }
        if (show) await show();
        await page.screenshot({ path: join(evidence, `${name}-${width}-${mode}.png`), animations: "disabled" });
        if (await form.count()) await button(form, "닫기").click();
      }
    }
  };
  await capture("first");
  await group("X2").press("Space");
  await group("X3").click();
  await expect(row("X2/Lr")).toContainText("10 µ");
  await capture("open");
  await group("X2").press("Tab");
  await expect(row("X2/Coss")).toBeFocused();
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowDown");
  await expect(row("X2/Lr")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(field).toBeFocused();
  await expect(canvas.locator('[data-variable-block="X2"]')).toHaveCount(1);
  await submit(field, "zz");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await capture("refused", () => field.focus());
  await field.press("Escape");
  await expect(row("X2/Lr")).toBeFocused();
  await page.keyboard.press("Enter");
  await submit(field, "12u");
  await expect(group("X2")).toContainText("1개 지정");
  await expect(row("X2/Lr")).toContainText("X2만 바뀜 · 기본값 10 µ");
  await expect(row("X3/Lr")).toContainText("10 µ");
  await capture("edited", () => field.focus());
  await field.press("Control+z");
  await expect(field).toHaveValue("");
  await field.press("Control+Shift+z");
  await expect(field).toHaveValue("12u");
  const properties = async () => {
    await part("X2").hover();
    await button(canvas, "X2 속성 (Enter)").click();
    await expect(popup).toHaveValue("12u");
  };
  await capture("popover", properties);
  await properties();
  await popup.fill("14u");
  await expect(field).toHaveValue("14u");
  await expect(field).not.toBeEditable();
  await popup.press("Enter");
  await expect(field).toBeEditable();
  await expect(field).toHaveValue("14u");
  await canvas.press("Control+z");
  await expect(field).toHaveValue("12u");
  await button(panel, "기본값으로").click();
  await expect(field).toHaveValue("");
  await expect(group("X2")).not.toContainText("지정");
  await canvas.press("Control+z");
  await expect(field).toHaveValue("12u");
  await submit(field, "");
  await expect(group("X2")).not.toContainText("지정");
  await field.fill("Vdc*30n");
  await button(panel, "넓게 보기").click();
  await expect(field).toHaveValue("Vdc*30n");
  await save.click();
  await expect.poll(() => read().parts.X2.parameters.Lr).toBe("Vdc*30n");
  expect(read().parts.X3.parameters).toEqual({});
  expect(read().subcircuits.CLLC.variables.Lr).toBe("10uH");
  await expect(row("X2/Lr")).toContainText("12 µ");
  await capture("wide");
  await button(panel, "왼쪽에 보기").click();
  await field.fill("missing");
  await field.press("Control+[");
  await expect(panel).toHaveCount(0);
  await save.click();
  await expect(field).toHaveValue("missing");
  await expect(blocked).toContainText("저장 안 함");
  await field.press("Escape");
  await expect(blocked).toHaveCount(0);
  await expect(page.getByRole("tab", { name: "blocks.litzsim", exact: true })).toBeVisible();
  await submit(field, "missing+1");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await group("X2").click();
  await search.fill("X3");
  await expect(row("X2/Lr")).toHaveCount(0);
  await save.click();
  await expect(blocked).toContainText("저장 안 함");
  await expect(field).toHaveValue("missing+1");
  await expect(field).toBeFocused();
  await button(circuit, "부품").click();
  await button(circuit, "실행").click();
  await expect(blocked).toContainText("실행 안 함");
  await expect(field).toHaveValue("missing+1");
  await part("X1").dblclick();
  await expect(blocked).toContainText("진행 안 함");
  await button(page, "blocks.litzsim 닫기").click();
  await button(page.getByRole("dialog"), "저장").click();
  await expect(field).toHaveValue("missing+1");
  expect(read().parts.X2.parameters.Lr).toBe("Vdc*30n");
  await button(circuit, "되돌리기").click();
  await expect(field).toHaveValue("Vdc*30n");
  await group("X2").click();
  await search.fill("Lr");
  await expect(row("X2/Lr")).toBeVisible();
  await expect(row("X3/Lr")).toBeVisible();
  await expect(row("X2/Cr")).toHaveCount(0);
  await search.fill("f");
  await expect(row("fgrid")).toBeVisible();
  await expect(row("X3/fmax")).toBeVisible();
  await capture("search");
  await search.fill("CLLC");
  await expect(row("X2/Cr")).toBeVisible();
  await search.fill("Lr");
  await search.press("Enter");
  await expect(field).toBeFocused();
  await field.press("Escape");
  await search.fill("");
  await part("X2").dblclick();
  await row("Lr").click();
  await expect(panel.getByRole("textbox", { name: "Lr 수식 또는 값" })).toHaveValue("10uH");
  await capture("inside", () => button(circuit, "전체 보기").click());
  await button(circuit, "회로").click();
  await expect(part("X1")).toBeVisible();
  await part("X1").dblclick();
  await expect(row("Lphase")).toBeVisible();
  await group("X1").click();
  await expect(row("X1/Kpi")).toBeVisible();
  await capture("nested", () => button(circuit, "전체 보기").click());
  await row("X1/Kpi").click();
  await panel.getByRole("textbox", { name: "X1 Kpi 값" }).fill("0.009");
  await button(circuit, "회로").click();
  await save.click();
  await expect.poll(() => read().subcircuits.PFC.parts.X1.parameters.Kpi).toBe(0.009);

  await group("X2").click();
  await row("X2/Lr").click();
  const started = [];
  page.on("request", request => {
    if (!request.url().includes("/api/plugins")) return;
    const { operation, input } = request.postDataJSON() ?? {};
    if (operation?.endsWith(".start")) started.push(input.document.parts.X2.parameters.Lr);
  });
  for (const [first, last, action] of [["13u", "14u", "저장"], ["15u", "16u", "실행"]]) {
    const release = await holdOperation(page, "apply", expect);
    await submit(field, first);
    await release(async () => {
      await field.fill(last);
      await button(circuit, action).click();
    });
    if (action === "저장") await expect.poll(() => read().parts.X2.parameters.Lr).toBe(last);
    else {
      await expect.poll(() => started).toEqual([last]);
      await waitForRun(circuit);
    }
    await canvas.press("Control+z");
    await expect(field).toHaveValue(first);
  }
  await part("X2").click();
  await canvas.press("Enter");
  await submit(form.locator("[data-name]"), "Stage");
  await expect(group("Stage")).toBeVisible();
  await expect(group("X2")).toHaveCount(0);
  await part("Stage").click();
  await canvas.press("Delete");
  await expect(group("Stage")).toHaveCount(0);
  await canvas.press("Control+z");
  await expect(group("Stage")).toBeVisible();
  await canvas.press("Control+z");
  await expect(group("X2")).toBeVisible();
  if (!await field.count()) await row("X2/Lr").click();
  const closing = [];
  page.on("request", request => {
    if (!request.url().includes("/api/plugins")) return;
    const { operation, input } = request.postDataJSON() ?? {};
    if (operation?.endsWith(".save")) closing.push(input.document.parts.X2.parameters.Lr);
  });
  await field.fill("17u");
  await expect(field).toHaveValue("17u");
  await expect(page.getByRole("tab", { name: /^blocks\.litzsim, 저장하지 않은 변경 사항/ })).toBeVisible();
  await button(page, "blocks.litzsim 닫기").click();
  await button(page.getByRole("dialog"), "저장").click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByRole("tab", { name: /^blocks\.litzsim/ })).toHaveCount(0);
  expect(closing).toEqual(["17u"]);
  expect(read().parts.X2.parameters.Lr).toBe("17u");
}

async function checkMany(page, work, from, { version, simulation }, log, expect) {
  const variables = Object.fromEntries(Array.from({ length: 80 }, (_, i) => ["p" + i, i]));
  variables.p78 = "2*p1";
  const empty = { parts: {}, layout: {}, nets: {} };
  const doc = { version, simulation,
    parts: {}, layout: {}, nets: {}, subcircuits: { Empty: empty, Many: { ...empty, variables: { ...variables, Curve: "1/s" } } } };
  for (let i = 0; i <= 24; i++) {
    doc.parts["X" + i] = { type: "subcircuit", definition: i ? "Many" : "Empty", parameters: {} };
    doc.layout["X" + i] = { x: (i % 5) * 8, y: Math.floor(i / 5) * 8 };
  }
  doc.parts.X1.parameters = { p1: 3, p78: 8 };
  writeFileSync(join(work, "many.litzsim"), JSON.stringify(doc));
  const many = await openCase(page, work, from, "many");
  await button(many, "변수").click();
  const panel = many.locator("[data-left-view='variables']");
  await expect(panel.getByRole("button", { name: /Many 변수 80개/ })).toHaveCount(24);
  await expect(panel.getByRole("button", { name: /Empty/ })).toHaveCount(0);
  const rows = panel.locator("[data-variable-row]");
  await expect(rows).toHaveCount(0);
  const start = performance.now();
  await panel.getByRole("button", { name: /^X1 Many/ }).click();
  await expect(rows).toHaveCount(80);
  const opened = performance.now();
  await panel.getByRole("textbox", { name: "변수 찾기" }).fill("p79");
  await expect(rows).toHaveCount(24);
  log(`24 × 80, 펼치기 ${Math.round(opened - start)} ms, 찾기 ${Math.round(performance.now() - opened)} ms (Playwright 포함)`);
  await panel.getByRole("textbox", { name: "변수 찾기" }).fill("p78");
  const dependent = panel.locator('[data-variable-row="X1/p78"]');
  await dependent.click();
  await expect(dependent).toContainText("기본값 6");
  await button(panel, "기본값으로").click();
  await expect(panel.getByRole("textbox", { name: "X1 p78 값" })).toHaveValue("");
  await expect(dependent).toContainText("기본값 6");
  await many.locator('[data-part="X1"]').dblclick();
  await panel.locator('[data-variable-row="p79"]').click();
  await button(panel, "p79 삭제").click();
  await expect(panel.locator('[data-variable-row="p79"]')).toHaveCount(0);
  await button(many, "회로").click();
  await expect(panel.getByRole("button", { name: /Many 변수 79개/ })).toHaveCount(24);
  await button(many, "되돌리기").click();
  await expect(panel.getByRole("button", { name: /Many 변수 80개/ })).toHaveCount(24);
  return many;
}
