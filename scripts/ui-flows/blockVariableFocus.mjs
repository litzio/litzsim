import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, start } from "../ui-actions.mjs";
import { openCase } from "./limitReport.mjs";

export const feature = "블록 이름과 편집 대상이 바뀔 때 변수 칸의 초점";
export const expected = "이름을 바꿔도 같은 값 칸에 이어 쓰고, 줄이 없어지면 목록에 머물며, 나중에 고친 값을 저장한다";
export const files = ["plugin/editor.jsx", "plugin/variable-panel.jsx", "plugin/field-edits.js",
  "plugin/formula.js", "plugin/properties.jsx"];

const scenarios = ["rename", "undo", "redo", "nested", "pending", "pendingUndo", "pendingRedo", "filtered", "removed", "deleteAgain", "instance", "return", "escape", "refused"];

export async function run(page, work, log, expect, evidence) {
  await start(page, work, "PFC와 CLLC 충전 시스템 사본 만들기");
  const original = JSON.parse(readFileSync(join(work, "pfc-cllc-system.litzsim"), "utf8"));
  const doc = structuredClone(original);
  doc.variables = { ...doc.variables, Lr: "3u" };
  doc.parts.X3 = structuredClone(doc.parts.X2);
  doc.layout.X3 = { x: 10, y: 8 };
  for (const pins of Object.values(doc.nets)) {
    for (const pin of pins.filter(pin => pin.startsWith("X2."))) pins.push(pin.replace("X2.", "X3."));
  }
  let from = page.getByRole("tabpanel", { name: /^pfc-cllc-system/ });
  for (const scenario of scenarios) {
    log("check " + scenario);
    const file = join(work, scenario + ".litzsim");
    writeFileSync(file, JSON.stringify(doc));
    const circuit = await openCase(page, work, from, scenario);
    from = circuit;
    const panel = circuit.locator("[data-left-view='variables']");
    if (!await panel.count()) await button(circuit, "변수").click();
    const canvas = circuit.getByRole("application");
    const part = id => canvas.locator(`[data-part="${id}"]`);
    const nested = scenario === "nested";
    const key = nested ? "Kpi" : "Lr";
    const id = nested ? "X1" : scenario === "removed" ? "X3" : "X2";
    if (nested) {
      await part("X1").dblclick();
      await expect(panel.locator('[data-variable-row="Lphase"]')).toBeVisible();
    }
    await button(circuit, "전체 보기").click();
    const row = name => panel.locator(`[data-variable-row="${name}/${key}"]`);
    const field = name => panel.getByRole("textbox", { name: name + " " + key + " 값" });
    const expand = async name => {
      const group = panel.getByRole("button", { name: new RegExp("^" + name + " ") });
      if (await group.getAttribute("aria-expanded") === "false") await group.click();
    };
    const form = page.locator("[data-edit-fields]");
    const popup = form.locator(`[data-parameter="${key}"]`);
    const press = key => page.keyboard.press(key);
    const type = text => page.keyboard.type(text);
    const replace = async (input, text) => {
      await input.click();
      await press("Control+a");
      await type(text);
    };
    const open = async name => {
      await part(name).click();
      await press("Enter");
      await expect(popup).toBeVisible();
    };
    const save = async (name, value) => {
      await button(circuit, "저장").click();
      await expect(page.getByRole("tab", { name: scenario + ".litzsim", exact: true })).toBeVisible();
      const saved = JSON.parse(readFileSync(file, "utf8"));
      const parts = nested ? saved.subcircuits.PFC.parts : saved.parts;
      const before = nested ? doc.subcircuits.PFC.parts : doc.parts;
      expect(Object.keys(parts).sort(), "입력으로 소자가 배치되지 않음").toEqual(Object.keys(before).map(k => k === id ? name : k).sort());
      expect(parts[name].parameters[key]).toBe(value);
    };
    await expand(id);
    if (scenario === "removed" || scenario === "deleteAgain") {
      if (scenario === "deleteAgain") {
        await part(id).click();
        await press("Delete");
        await expect(part(id)).toHaveCount(0);
        await press("Control+z");
        await expect(part(id)).toBeVisible();
        await expand(id);
      }
      await row(id).click();
      await expect(field(id)).toBeFocused();
      if (scenario === "removed") writeFileSync(file, JSON.stringify(original));
      else await press("Control+Shift+z");
      await expect(part(id)).toHaveCount(0);
      await type("Lr");
      await expect(panel.getByRole("grid")).toBeFocused();
      await expect(part("L1")).toHaveCount(0);
      await expect(part("R1")).toHaveCount(0);
      await part("X1").click();
      await press("Shift+f");
      await type("r");
      await expect(part("R1"), "도면에서 편집한 뒤 부품 단축키는 유지").toBeVisible();
      continue;
    }
    if (scenario === "instance") {
      await row(id).click();
      await type("0");
      await press("Enter");
      const reason = "X2/L1 · inductance_H must be positive";
      await expect(row(id).getByRole("alert")).toHaveText(reason);
      await page.screenshot({ path: join(evidence, "instance-list.png"), animations: "disabled" });
      await open(id);
      await expect(form.getByRole("alert")).toHaveText(reason);
      await page.screenshot({ path: join(evidence, "instance-popup.png"), animations: "disabled" });
      await press("Escape");
      continue;
    }
    if (scenario === "filtered") await replace(panel.getByRole("textbox", { name: "변수 찾기" }), id);
    await open(id);
    if (["return", "escape", "refused"].includes(scenario)) {
      await replace(popup, scenario === "refused" ? "zz" : "14u");
      const release = scenario === "refused" ? null : await holdOperation(page, "apply", expect);
      await row(id).click();
      if (release) await release(async () => {
        await type("Lr*2");
        await expect(field(id)).toHaveValue("Lr*2");
        if (scenario === "return") await replace(popup, "18u");
        else await press("Escape");
      });
      if (scenario === "refused") {
        await expect(popup).toBeHidden();
        await expect(field(id)).toHaveValue("zz");
        await expect(field(id)).toBeFocused();
        await type("Lr*2");
        await expect(field(id)).toHaveValue("Lr*2");
      }
      await save(id, scenario === "return" ? "18u" : scenario === "escape" ? "14u" : "Lr*2");
      await expect(popup).toBeHidden();
      continue;
    }
    await replace(form.locator("[data-name]"), "Stage");
    const undo = scenario === "undo" || scenario === "pendingUndo";
    const redo = scenario === "redo" || scenario === "pendingRedo";
    const text = nested ? "0.009" : "Lr*2";
    async function restore(operation, shortcut) {
      const release = scenario.startsWith("pending") && (operation === "undo" ? undo : redo)
        ? await holdOperation(page, operation, expect) : null;
      await press(shortcut);
      if (release) await release(() => type(text));
    }
    if (undo || redo) {
      await press("Enter");
      await expect(form).toBeHidden();
      await expand("Stage");
      await row("Stage").click();
      await expect(field("Stage")).toBeFocused();
      await restore("undo", "Control+z");
      await expect(part(id)).toBeVisible();
      if (redo) {
        await expand(id);
        await row(id).locator("[data-variable-head]").first().click();
        await expect(field(id)).toBeFocused();
        await restore("redo", "Control+Shift+z");
      }
    } else {
      const release = scenario === "pending" ? await holdOperation(page, "apply", expect) : null;
      await row(id).click();
      if (release) await release(() => type(text));
    }
    const name = undo ? id : "Stage";
    await expect(part(name)).toBeVisible();
    await expect(field(name), scenario + " 뒤 값 칸의 초점").toBeFocused();
    if (!scenario.startsWith("pending")) await type(text);
    await expect(field(name)).toHaveValue(text);
    await press("Enter");
    await save(name, nested ? 0.009 : text);
  }
}
