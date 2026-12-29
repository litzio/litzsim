import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, chooseFile, holdOperation, pageClipboard, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "소자 잘라내기·복사·붙여넣기";
export const expected = "Ctrl+X로 자른 소자는 되돌리기 한 번에 돌아오고, 우클릭한 자리와 서브회로 밖에 붙여넣을 수 있으며 다른 탭에서는 참조 변수와 정의를 함께 가져오고 동명 변수는 대상 값을 쓴다";
export const files = ["plugin/editor.jsx", "plugin/rules.js", "plugin/schematic.jsx"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  await pageClipboard(page);
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const ids = scope => scope.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part).sort());
  const original = await ids(canvas);
  const press = key => page.keyboard.press("Control+" + key);
  const capture = async (name, message) => {
    const notice = page.getByText(message).first();
    await notice.waitFor({ state: "attached" });
    // The Host keeps information from the active plugin in the bell menu.
    if (!await notice.isVisible()) await button(page, "알림").click();
    await expect(notice).toBeVisible();
    await page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
    await button(page.getByRole("listitem").filter({ has: page.getByText(message) }).first(), "알림 닫기").click();
    await page.getByRole("application", { name: "회로도 편집 영역" }).focus();
  };
  const buck = () => page.getByRole("tab", { name: /^buck\.litzsim/ }).click();
  let count = 0;
  async function destination() {
    const name = (++count === 1 ? "circuit" : "circuit-" + count) + ".litzsim";
    await button(page, "LitzSim").click();
    await button(page, "새 회로…").click();
    await button(page.getByRole("dialog"), "만들기").click();
    const panel = page.getByRole("tabpanel", { name: new RegExp("^" + name + "(?:,|$)") });
    const drawing = panel.getByRole("application", { name: "회로도 편집 영역" });
    await drawing.click({ position: { x: 120, y: 120 } });
    const saved = () => JSON.parse(readFileSync(join(work, name), "utf8"));
    async function reopen(parts, pending) {
      if (pending) {
        await pending(async () => {
          await button(page, name + " 닫기").click();
          await button(page.getByRole("dialog"), "저장").click();
        });
      } else {
        await button(panel, "저장").click();
        await page.getByRole("tab", { name, exact: true }).waitFor();
        await button(page, name + " 닫기").click();
      }
      await expect.poll(() => Object.keys(saved().parts).sort()).toEqual(parts);
      await panel.waitFor({ state: "detached" });
      await button(page, "LitzSim").click();
      await button(page, "최근").click();
      await button(page.getByRole("row").filter({ hasText: name }), "도면").click();
      await expect.poll(() => ids(drawing)).toEqual(parts);
    }
    return { panel, drawing, saved, reopen };
  }

  // A paste queued behind copy must not pick up stale system text.
  await part("R1").click();
  const copied = await holdOperation(page, "copy", expect);
  await press("c");
  await canvas.hover({ position: { x: 80, y: 80 } });
  await copied(() => press("v"));
  await expect(part("R2")).toBeVisible();
  await press("z");
  await expect(part("R2")).toHaveCount(0);

  await part("R1").click();
  await press("x");
  await expect(part("R1")).toHaveCount(0);
  const first = await destination();
  const saving = await holdOperation(page, "paste", expect);
  await press("v");
  await saving(input => {
    expect(JSON.parse(input.text).origin.documentId).toMatch(/^circuit:[0-9a-f]+$/);
    return press("s");
  });
  await capture("created", /변수 추가 .*Rload 2 Ω/);
  await expect.poll(() => first.saved().variables?.Rload).toBe("Vout^2/Pout");
  await press("z");
  await expect.poll(() => ids(first.drawing)).toEqual([]);
  await press("s");
  await expect.poll(() => first.saved().variables ?? {}).toEqual({});
  const closing = await holdOperation(page, "paste", expect);
  await press("v");
  await first.reopen(["R1"], closing);
  await expect(first.drawing.getByText("2 Ω", { exact: true })).toBeVisible();

  const conflict = await destination();
  await button(conflict.panel, "변수").click();
  await submit(conflict.panel.getByRole("textbox", { name: "새 변수 이름" }), "Rload");
  await submit(conflict.panel.getByRole("textbox", { name: "새 변수 수식 또는 값" }), "7");
  await expect(conflict.panel.locator('[data-variable-row="Rload"]')).toBeVisible();
  await conflict.drawing.focus();
  await press("v");
  await capture("local", /Rload · 이 회로의 값 7 Ω 사용 \(복사한 곳은 2 Ω\)/);
  await press("z");
  await expect.poll(() => ids(conflict.drawing)).toEqual([]);
  await expect(conflict.panel.locator('[data-variable-row="Rload"]')).toContainText("7");
  await press("v");
  await expect(conflict.drawing.getByText("7 Ω", { exact: true })).toBeVisible();
  await conflict.reopen(["R1"]);
  await expect(conflict.drawing.getByText("7 Ω", { exact: true })).toBeVisible();

  await buck();
  await canvas.focus();
  await press("z");
  await expect(part("R1")).toHaveCount(1);
  await canvas.click({ position: { x: 80, y: 80 } });
  for (const id of original) await part(id).click({ modifiers: ["Control"] });
  await press("c");
  const many = await destination();
  await press("v");
  await button(many.panel, "실행").click();
  await capture("many", /변수 추가 .*외 2개/);
  await waitForRun(many.panel);
  await button(page, "파형 · circuit-3.litzsim 닫기").click();
  await many.drawing.focus();
  await press("z");
  await expect.poll(() => ids(many.drawing)).toEqual([]);
  await buck();
  await canvas.click({ position: { x: 80, y: 80 } });

  await part("R1").click();
  await part("C1").click({ modifiers: ["Control"] });
  await canvas.press("Control+x");
  await expect(part("R1"), "자른 R1").toHaveCount(0);
  await expect(part("C1"), "자른 C1").toHaveCount(0);
  await button(circuit, "되돌리기").click();
  await expect.poll(() => ids(canvas), { message: "되돌리기 한 번 뒤의 소자" }).toEqual(original);

  // A wider imported child moves the end of a fixed wire inside Power.
  async function fold(name, [first, ...rest]) {
    await part(first).click();
    for (const id of rest) await part(id).click({ modifiers: ["Control"] });
    await part(first).click({ button: "right" });
    await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
    const dialog = page.getByRole("dialog", { name: "서브회로로 만들기" });
    await submit(dialog.getByRole("textbox", { name: "정의 이름" }), name);
    await dialog.waitFor({ state: "hidden" });
  }
  await fold("LoadStage", ["C1", "R1"]);
  await fold("Power", ["X1", "D1", "GND", "V1", "Q1"]);
  await button(circuit, "저장").click();
  await page.getByRole("tab", { name: "buck.litzsim", exact: true }).waitFor();
  const { version, simulation, subcircuits: { LoadStage, Power } } = JSON.parse(readFileSync(join(work, "buck.litzsim"), "utf8"));
  expect(Power.routes.ground.pins).toHaveProperty(["X1.ground"]);
  LoadStage.parts.R1.parameters.resistance_ohm = 9;
  const file = join(work, "stage.litzsim");
  writeFileSync(file, JSON.stringify({ version, simulation, subcircuits: { LoadStage }, parts: {}, layout: {}, nets: {} }));
  await part("X2").click();
  await press("c");
  await button(page, "열기…").click();
  await chooseFile(page, file);
  const stage = page.getByRole("tabpanel", { name: /^stage\.litzsim/ });
  const target = stage.getByRole("application", { name: "회로도 편집 영역" });
  await target.click({ position: { x: 120, y: 120 } });
  await press("v");
  await capture("power", /LoadStage → LoadStage_2.*자동 배선으로 변경한 네트 1개/);
  await press("s");
  const savedPower = () => JSON.parse(readFileSync(file, "utf8")).subcircuits.Power;
  await expect.poll(() => savedPower()?.parts.X1.definition).toBe("LoadStage_2");
  expect(savedPower().routes).toEqual({ input: Power.routes.input });
  await press("z");
  await expect.poll(() => ids(target)).toEqual([]);
  await press("s");
  await expect.poll(savedPower).toBeUndefined();
  // Include the external drive and load connections for a runnable circuit.
  await buck();
  await canvas.click({ position: { x: 80, y: 80 } });
  for (const id of ["X2", "L1", "PWM", "VC"]) await part(id).click({ modifiers: ["Control"] });
  await press("c");
  await page.getByRole("tab", { name: /^stage\.litzsim/ }).click();
  await target.focus();
  await press("v");
  await expect.poll(() => ids(target)).toEqual(["L1", "PWM1", "VM1", "X1"]);
  await press("s");
  await expect.poll(() => savedPower()?.parts.X1.definition).toBe("LoadStage_2");
  await button(stage, "실행").click();
  await waitForRun(stage);
  await button(page, "파형 · stage.litzsim 닫기").click();
  await buck();
  await button(circuit, "되돌리기").click();
  await part("X1").waitFor();
  await button(circuit, "되돌리기").click();
  await expect.poll(() => ids(canvas)).toEqual(original);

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
  await part("X1").click();
  await press("c");
  const blocks = await destination();
  await press("v");
  await capture("definition", /서브회로 가져옴 · Load/);
  await press("z");
  await expect.poll(() => ids(blocks.drawing)).toEqual([]);
  await press("s");
  await expect.poll(() => blocks.saved().subcircuits ?? {}).toEqual({});
  await press("v");
  const x1 = blocks.drawing.locator('[data-part="X1"]');
  await x1.waitFor();
  await blocks.reopen(["X1"]);
  await x1.dblclick();
  await blocks.drawing.locator('[data-part="R1"]').dblclick();
  await submit(page.locator('[data-parameter="resistance_ohm"]'), "9");
  await button(blocks.panel.getByRole("navigation", { name: "회로 경로" }), "회로").click();
  await x1.waitFor();
  await blocks.drawing.click({ position: { x: 250, y: 170 } });
  await press("v");
  await capture("renamed", /서브회로 가져옴 · Load → Load_2 \(같은 이름의 다른 서브회로가 있음\)/);
  await press("z");
  await expect.poll(() => ids(blocks.drawing)).toEqual(["X1"]);
  await press("v");
  await expect.poll(() => ids(blocks.drawing)).toEqual(["X1", "X2"]);
  await blocks.drawing.click({ position: { x: 250, y: 460 } });
  const undoing = await holdOperation(page, "paste", expect);
  await press("v");
  await undoing(() => press("z"));
  await expect(button(blocks.panel, "다시 실행")).toBeEnabled();
  await expect.poll(() => ids(blocks.drawing)).toEqual(["X1", "X2"]);
  await press("v");
  await expect.poll(() => ids(blocks.drawing)).toEqual(["X1", "X2", "X3"]);
  await blocks.reopen(["X1", "X2", "X3"]);
  expect(Object.keys(blocks.saved().subcircuits)).toEqual(["Load", "Load_2"]);
  expect(Object.values(blocks.saved().parts).map(p => p.definition)).toEqual(["Load", "Load_2", "Load_2"]);
  await buck();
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

  // A plain numeric value still travels without variable definitions.
  await part("R1").dblclick();
  const resistance = page.locator('[data-parameter="resistance_ohm"]');
  await submit(resistance, "2");
  await part("R1").dblclick();
  await expect(resistance).toHaveValue("2");
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await canvas.focus();
  await page.keyboard.press("Control+x");
  await expect(part("R1"), "바깥에서 다시 자른 R1").toHaveCount(0);
  const cut = await destination();
  await press("v");
  await expect.poll(() => ids(cut.drawing), { message: "다른 탭에 붙인 소자" }).toEqual(["R1"]);
  await press("z");
  await expect.poll(() => ids(cut.drawing)).toEqual([]);
  await press("v");
  await expect.poll(() => ids(cut.drawing)).toEqual(["R1"]);
  await cut.reopen(["R1"]);
  // Use the page clipboard for the full 61-part example. The target is
  // identical except for one definition, so GateDrive_2 is wider.
  const obc = JSON.parse(readFileSync("examples/obc-single-stage-primitive.litzsim", "utf8"));
  const input = { op: "copy", document: obc, partIds: Object.keys(obc.parts) };
  const copy = JSON.parse(execFileSync("target/plugin/litzsim/bin/litzsim.exe", ["serve"], { input: JSON.stringify(input) + "\n" }));
  expect(copy.ok).toBe(true);
  await page.evaluate(text => navigator.clipboard.writeText(text), copy.text);
  const bridge = join(work, "bridge.litzsim");
  obc.subcircuits.GateDrive.variables = { ...obc.subcircuits.GateDrive.variables, different: 42 };
  writeFileSync(bridge, JSON.stringify({ version, simulation: obc.simulation, subcircuits: obc.subcircuits, parts: {}, layout: {}, nets: {} }));
  await button(page, "열기…").click();
  await chooseFile(page, bridge);
  const bridgePanel = page.getByRole("tabpanel", { name: /^bridge\.litzsim/ });
  await bridgePanel.getByRole("application", { name: "회로도 편집 영역" }).focus();
  await press("v");
  await capture("undrawn", /GateDrive → GateDrive_2.*배선을 그리지 못한 연결 1개 · 블록을 옮겨 정리하세요/);
  await expect(bridgePanel.getByText(/배선 실패 1/).first()).toBeVisible();
  await press("s");
  await expect.poll(() => JSON.parse(readFileSync(bridge, "utf8")).nets.net7).toEqual(["X5.gateH", "X8.b"]);
  await press("z");
  await expect.poll(() => ids(bridgePanel)).toEqual([]);
  return `Pasted R2 ${Math.round(Math.hypot(pasted.x - at.x, pasted.y - at.y))} px from the right click.`;
}
