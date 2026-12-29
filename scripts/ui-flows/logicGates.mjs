import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start, submit, waitForRun } from "../ui-actions.mjs";
import { GRID } from "../../plugin/rules.js";

export const feature = "AND·OR·XOR 게이트 배치와 입력 개수 편집";
export const expected = "세 타일이 PWM·변조·논리 묶음에 보이고 배치한 AND가 PWM과 허용 신호로 NMOS를 구동해 실행된다. 입력 개수는 2~8만 받고, 연결된 입력은 줄이지 못하며, 입력 중 실행·저장·되돌리기·선택 변경과 탭 닫기 뒤에도 값과 연결이 맞는다";
export const files = [
  "plugin/editor.jsx", "plugin/parts.js", "plugin/part-help.js", "plugin/part-tile.jsx", "plugin/properties.jsx",
  "plugin/value-fields.js", "plugin/rules.js", "plugin/schematic.jsx",
];

// A resistor switched by one NMOS. The gate, the PWM and the enable signal wait for the logic block.
const circuitFile = {
  version: 36,
  simulation: { timeStep_s: 1e-7, stopTime_s: 5e-5 },
  parts: {
    V1: { type: "dc", parameters: { voltage_V: 10 } },
    R1: { type: "resistor", parameters: { resistance_ohm: 10 } },
    Q1: { type: "nmos", parameters: {} },
    GND: { type: "ground", parameters: {} },
    PWM: { type: "pwm", parameters: { frequency_Hz: 100000, duty: 0.5 } },
    EN: { type: "constant", parameters: { value: 1 } },
    RAMP: { type: "ramp", parameters: { finalValue: 1, startTime_s: 0, slope_per_s: 40000 } },
  },
  nets: { input: ["V1.p", "R1.p"], drain: ["R1.n", "Q1.d"], ground: ["V1.n", "Q1.s", "GND.ref"] },
  layout: {
    V1: { x: 22, y: 6 }, R1: { x: 26, y: 3 }, Q1: { x: 30, y: 6 }, GND: { x: 30, y: 12 },
    PWM: { x: 2, y: 2 }, EN: { x: 2, y: 6 }, RAMP: { x: 2, y: 10 },
  },
};

// A comparator, a NOT and every logic block with 2, 3, 4 and 8 inputs side by side.
const shapes = { ...circuitFile, parts: { CMP: { type: "comparator", parameters: {} }, NOT: { type: "not", parameters: {} } },
  nets: {}, layout: { CMP: { x: 0, y: 4 }, NOT: { x: 0, y: 10 } } };
["and", "or", "xor"].forEach((type, row) => [8, 4, 3, 2].forEach((inputCount, column) => {
  const id = type.toUpperCase() + inputCount;
  shapes.parts[id] = { type, parameters: { inputCount } };
  shapes.layout[id] = { x: 6 + 6 * column, y: 4 + 11 * row };
}));

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "새 회로…");
  const file = join(work, "circuit.litzsim");
  const circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const pin = name => canvas.locator(`[data-pin="${name}"]`);
  const pins = id => canvas.locator(`[data-pin^="${id}."]`);
  const panel = page.locator("[data-edit-fields]");
  const count = panel.getByRole("textbox", { name: "입력 개수" });
  const alert = panel.getByRole("alert");
  const tile = type => circuit.locator(`[data-library="${type}"]`);
  const undo = button(circuit, "되돌리기");
  const save = button(circuit, "저장");
  const execute = button(circuit, "실행");
  const stored = () => JSON.parse(readFileSync(file, "utf8"));
  const revision = () => canvas.locator("svg[data-revision]").getAttribute("data-revision");
  const shot = name => page.screenshot({ path: join(evidence, `${name}.png`) });
  writeFileSync(file, JSON.stringify(shapes));
  await part("XOR8").waitFor();
  await button(circuit, "전체 보기").click();
  // With two inputs a logic block has the terminals and the size of the comparator.
  const outline = async id => {
    const box = await part(id).boundingBox();
    const terminals = await pins(id).evaluateAll(nodes => nodes.map(node => node.getBoundingClientRect()).map(({ x, y }) => [x, y]));
    const offsets = terminals.map(([x, y]) => [x - box.x, y - box.y].map(Math.round)).sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    return [Math.round(box.width), Math.round(box.height), offsets];
  };
  const comparator = await outline("CMP");
  for (const id of ["AND2", "OR2", "XOR2"]) expect(await outline(id), `${id}와 비교기의 크기와 단자`).toEqual(comparator);
  await shot("sizes");
  writeFileSync(file, JSON.stringify(circuitFile));
  await part("RAMP").waitFor();
  await button(circuit, "전체 보기").click();

  // Client position of a grid point, measured from a part whose place is known.
  const at = (x, y) => pin("GND.ref").evaluate((node, coords) => {
    const point = new DOMPoint(...coords).matrixTransform(node.getScreenCTM());
    return [point.x, point.y];
  }, [x * GRID, y * GRID]);
  const connect = async (from, to) => {
    await pin(from).click();
    await pin(to).click();
    await expect(canvas.locator("[data-wiring]"), `${from}–${to} 연결`).toHaveCount(0);
  };

  // The three tiles stand after NOT and show their own symbols and names.
  const order = await circuit.locator("[data-library]").evaluateAll(nodes => nodes.map(node => node.dataset.library));
  expect(order.slice(order.indexOf("not"), order.indexOf("not") + 4)).toEqual(["not", "and", "or", "xor"]);
  for (const [type, name] of [["and", "AND 게이트"], ["or", "OR 게이트"], ["xor", "XOR 게이트"]]) {
    await expect(tile(type)).toContainText(name);
  }
  await tile("xor").scrollIntoViewIfNeeded();
  await shot("tiles");

  const drop = async (type, x, y) => {
    await tile(type).scrollIntoViewIfNeeded();
    const from = await tile(type).boundingBox();
    await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(...await at(x, y), { steps: 8 });
    await expect(canvas.locator("[data-ghost]")).toBeVisible();
    await page.mouse.up();
  };
  await drop("and", 13, 5);
  await part("AND1").waitFor();
  await part("AND1").dblclick();
  await expect(count).toHaveValue("2");
  await expect(panel.getByText("AND 게이트")).toBeVisible();
  await expect(pins("AND1")).toHaveCount(3);
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await part("AND1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "도움말" }).click();
  const help = page.locator('[data-part-help="and"]');
  await expect(help).toContainText("모든 입력이 0이 아니면 1");
  await shot("help");
  await page.keyboard.press("Escape");
  await expect(help).toHaveCount(0);

  // A PWM and an enable signal drive the gate through AND.
  await connect("PWM.out", "AND1.in1");
  await connect("EN.out", "AND1.in2");
  await connect("AND1.out", "Q1.g");
  await part("AND1").click();
  await button(circuit, "전체 보기").click();
  await shot("connected");
  await execute.click();
  await waitForRun(circuit);
  await save.click();
  await expect.poll(() => Object.values(stored().nets).filter(net => net.some(name => name.startsWith("AND1."))).map(net => [...net].sort()).sort(),
    { message: "저장한 연결" }).toEqual([["AND1.in1", "PWM.out"], ["AND1.in2", "EN.out"], ["AND1.out", "Q1.g"]]);

  // Only whole numbers from 2 to 8 are accepted, and a refused value stops a save.
  await part("AND1").dblclick();
  for (const refused of ["1", "9", "2.5"]) {
    await submit(count, refused);
    await expect(count, refused).toHaveAttribute("aria-invalid", "true");
    await expect(alert, refused).toBeVisible();
    log(`입력 개수 ${refused}: ${await alert.innerText()}`);
    await expect(pins("AND1")).toHaveCount(3);
    if (refused === "9") {
      await save.click();
      await expect(circuit.locator("[data-run-blocked]")).toContainText("AND1 입력 개수: 입력 오류");
      await shot("refused");
    }
    await count.press("Escape");
    await part("AND1").dblclick();
    await expect(count).toHaveValue("2");
  }

  // Leaving the field with a new count applies it before the action that took the focus.
  await count.fill("3");
  await save.click();
  await expect.poll(() => stored().parts.AND1.parameters.inputCount, { message: "저장한 입력 개수" }).toBe(3);
  await expect(pins("AND1")).toHaveCount(4);
  await connect("PWM.out", "AND1.in3");
  await part("AND1").dblclick();
  await count.fill("4");
  await undo.click();
  await part("AND1").dblclick();
  await expect(count).toHaveValue("4");
  await expect(count).not.toHaveAttribute("data-circuit-draft");
  await undo.click();
  await part("AND1").dblclick();
  await expect(count).toHaveValue("3");
  await expect(pins("AND1")).toHaveCount(4);
  // A connected input cannot disappear.
  await submit(count, "2");
  await expect(alert).toContainText("AND1.in3");
  await shot("connected-input");
  await count.press("Escape");
  await part("AND1").dblclick();
  await count.fill("8");
  await part("EN").click();
  await expect(count).toHaveCount(0);
  await part("AND1").dblclick();
  await expect(count).toHaveValue("8");
  await expect(pins("AND1")).toHaveCount(9);
  await undo.click();
  await expect(pins("AND1")).toHaveCount(4);
  await part("AND1").dblclick();
  await count.fill("3");
  await execute.click();
  await waitForRun(circuit);

  // A ramp is not a switching signal. The run stops before it starts and names the block and the signal.
  await undo.click();
  await expect(canvas.locator('[data-terminals~="AND1.in3"]')).toHaveCount(0);
  await connect("RAMP.out", "AND1.in3");
  await execute.click();
  await expect(circuit.getByRole("status").filter({ hasText: /^실행 실패/ })).toBeVisible();
  await expect(page.getByText(/AND1.*RAMP\.out/).first()).toBeVisible();
  await shot("gate-refused");
  await undo.click();
  await expect(canvas.locator('[data-terminals~="AND1.in3"]')).toHaveCount(0);

  // The first run opened the waveform beside the circuit. Give the drawing the whole window again.
  await button(page, "파형 · circuit.litzsim 닫기").click();
  await button(circuit, "전체 보기").click();
  // OR and XOR, with more inputs than the body is tall, upright and turned.
  await drop("or", 11, 13);
  await part("OR1").waitFor();
  await part("OR1").dblclick();
  await submit(count, "5");
  await expect(pins("OR1")).toHaveCount(6);
  await drop("xor", 18, 13);
  await part("XOR1").waitFor();
  await part("XOR1").dblclick();
  await submit(count, "3");
  await expect(pins("XOR1")).toHaveCount(4);
  await button(circuit, "전체 보기").click();
  await shot("symbols");
  for (const id of ["AND1", "OR1", "XOR1"]) {
    await part(id).click();
    const before = await revision();
    await canvas.press("Shift+r");
    await expect.poll(revision, { message: `${id} 회전` }).not.toBe(before);
  }
  await button(circuit, "전체 보기").click();
  await shot("symbols-turned");
  for (let i = 0; i < 3; i++) await undo.click();

  await part("XOR1").dblclick();
  await expect(count).toHaveValue("3");

  // Closing the tab while a count is being typed offers to save, and saving includes that count.
  await part("XOR1").dblclick();
  await count.fill("4");
  await button(page, "circuit.litzsim 닫기").click();
  await button(page.getByRole("dialog"), "저장").click();
  await expect(circuit).toHaveCount(0);
  await expect.poll(() => stored().parts.XOR1?.parameters.inputCount, { message: "탭을 닫으며 저장한 입력 개수" }).toBe(4);
  expect(stored().parts.OR1.parameters.inputCount).toBe(5);
  expect(stored().version).toBe(36);
}
