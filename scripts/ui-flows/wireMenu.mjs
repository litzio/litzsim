import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, start, submit } from "../ui-actions.mjs";
import { GRID } from "../../plugin/rules.js";

export const feature = "서브회로 진단 뒤 선택과 도선 삭제";
export const expected = "진단 뒤 원래 선택만 회전하고 도선을 지우면 고른 가지만 사라진다";
export const files = ["plugin/editor.jsx", "plugin/rules.js", "plugin/schematic.jsx", "plugin/subcircuit-view.jsx"];

const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");
const drawing = file => JSON.parse(execFileSync(cli, ["layout", file, "--json"], { encoding: "utf8", maxBuffer: 1 << 26 }));

/** Fix the nets of these terminals to the wires that are drawn now. */
function fixWires(file, terminals) {
  const circuit = JSON.parse(readFileSync(file, "utf8"));
  const { segments, pins } = drawing(file);
  circuit.routes ??= {};
  for (const terminal of terminals) {
    const net = pins[terminal].netId;
    const points = [];
    const index = scene => {
      const [x, y] = scene.map(value => value / GRID);
      const found = points.findIndex(point => point[0] === x && point[1] === y);
      return found < 0 ? points.push([x, y]) - 1 : found;
    };
    circuit.routes[net] = {
      points,
      edges: segments.filter(segment => segment.netId === net).map(({ from, to }) => [index(from), index(to)]),
      pins: Object.fromEntries(circuit.nets[net].map(pin => [pin, index(pins[pin].at)])),
    };
  }
  writeFileSync(file, JSON.stringify(circuit, null, 2));
}

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "디지털 PWM 동기 벅 컨버터 사본 만들기");
  // The core joins the two "load" nets with a wire when it finds a way, which depends on where the
  // parts stand. It never joins two fixed wires, so fix both: the refusal below then holds
  // wherever the example places its parts.
  const file = join(work, "digital-pwm-buck.litzsim");
  fixWires(file, ["Tag_load_1.p", "Tag_load_2.p"]);
  await canvas.locator(`[data-revision="${drawing(file).revision}"]`).waitFor();
  const branch = '[data-segment][data-net="feedback"]';
  const parts = async () => canvas.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part));

  await button(page, "전체 보기").click();
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const selectedIds = () => canvas.locator("[data-part][data-selected]").evaluateAll(nodes => nodes.map(node => node.dataset.part).sort());
  const diagnostic = canvas.locator("[data-diagnostic-part]");
  // Folding one "load" label away from the other would disconnect RLOAD, so the core refuses
  // and names the parts left behind. Neither of them is selected.
  async function refuseGroup() {
    await part("C1").click({ button: "right" });
    await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
    await submit(page.getByRole("textbox", { name: "정의 이름" }), "Output");
    await expect.poll(() => diagnostic.evaluateAll(nodes => nodes.map(node => node.dataset.diagnosticPart).sort()))
      .toEqual(["RLOAD", "Tag_load_2"]);
    expect(await selectedIds()).toEqual(["C1", "Tag_load_1"]);
  }
  await part("C1").click();
  await part("Tag_load_1").click({ modifiers: ["Control"] });
  await refuseGroup();
  const refusal = page.getByRole("listitem").filter({ hasText: /같은 이름의 라벨을 일부만 골라 .*RLOAD\.r/ });
  await expect(refusal, "거절 이유").toBeVisible();
  await page.screenshot({ path: join(evidence, "label-split.png"), animations: "disabled" });
  const rotate = page.waitForRequest(req => req.url().includes("/api/plugins") && req.postDataJSON()?.input?.ops?.[0].op === "rotateGroup");
  await canvas.press("Shift+r");
  expect((await rotate).postDataJSON().input.ops[0].ids.sort()).toEqual(["C1", "Tag_load_1"]);
  await expect(diagnostic).toHaveCount(0);
  await button(page, "되돌리기").click();
  await refuseGroup();
  await part("RLOAD").click();
  await expect(diagnostic).toHaveCount(0);
  expect(await selectedIds()).toEqual(["RLOAD"]);
  const before = await parts();
  // The refusal and Litzio's update notice together can cover the wire.
  await button(refusal, "알림 닫기").click();
  await expect(refusal).toHaveCount(0);
  await canvas.locator('[data-part="ERR"]').click();
  await canvas.locator('[data-part="PI_V"]').click({ modifiers: ["Control"] });

  // A closing notice leaves the accessibility tree before its list stops intercepting clicks.
  let wire;
  await expect.poll(async () => {
    wire = await canvas.locator(branch).evaluateAll(paths => {
      if (!paths.length) return null;
      const longest = paths.reduce((a, b) => a.getTotalLength() > b.getTotalLength() ? a : b);
      const midpoint = longest.getPointAtLength(longest.getTotalLength() / 2);
      const { x, y } = midpoint.matrixTransform(longest.getScreenCTM());
      return document.elementFromPoint(x, y) === longest ? { x, y } : null;
    });
    return wire;
  }, { message: "feedback 도선의 중점을 클릭할 수 있음" }).not.toBeNull();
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
  return "The feedback branch was removed and every part is still present.";
}
