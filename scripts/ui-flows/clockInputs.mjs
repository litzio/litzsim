import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, holdOperation, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "제어기와 PWM을 다른 서브회로로 나누고 따르는 PWM 고르기";
export const expected = "블록 속성과 정의 안 소자에서 따르는 PWM을 보고 바꾸며 되돌리기 한 번에 돌아오고, PWM이 필요한 배치와 붙여넣기는 고르게 하고, 파형은 묶기 전과 같다";
export const files = [
  "plugin/clock-inputs.js", "plugin/editor.jsx", "plugin/properties.jsx", "plugin/rules.js", "plugin/subcircuit-view.jsx", "plugin/value-fields.js",
];

const CONTROLLER = ["REF", "ERR_V", "PI_V", "I_REF", "ERR_I", "PI_I", "ZOH_I", "ZOH_V"];
const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");

/** The power stage waveforms of the newest run: 4000 min/max columns and the measured values. */
function waveforms(work) {
  const runs = join(work, "runs", "buck-dual-loop");
  const run = join(runs, readdirSync(runs).filter(name => /^[\d-]+$/.test(name)).sort().at(-1));
  const read = (command, ...rest) => JSON.parse(execFileSync(cli, [command, run, "--channel", "C1_V", "--channel", "L1_A",
    "--from", "0", "--to", "0.012", ...rest], { encoding: "utf8", maxBuffer: 1 << 28 }));
  return [read("wave", "--pixels", "4000").channels, read("measure").channels];
}

/** Largest difference between two results of the same shape. A missing or extra entry fails. */
function difference(a, b, expect) {
  if (typeof a === "number") return Math.abs(a - b);
  if (a === null || typeof a !== "object") {
    expect(b).toBe(a);
    return 0;
  }
  expect(Object.keys(b)).toEqual(Object.keys(a));
  return Object.keys(a).reduce((most, key) => Math.max(most, difference(a[key], b[key], expect)), 0);
}

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const select = name => page.getByRole("combobox", { name: name.startsWith("sync") ? "따르는 PWM " + name : name, exact: true });
  const options = locator => locator.locator("option").allTextContents();
  const saved = () => JSON.parse(readFileSync(join(work, "buck-dual-loop.litzsim"), "utf8"));
  await page.evaluate(() => {
    let text = "";
    Object.defineProperty(navigator.clipboard, "writeText", { configurable: true, value: async value => { text = value; } });
    DataTransfer.prototype.getData = () => text;
  });
  async function fold(id, name) {
    await part(id).click({ button: "right" });
    await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
    const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
    await submit(naming.getByRole("textbox", { name: "정의 이름" }), name);
    await naming.waitFor({ state: "hidden" });
    await expect(part(id), `${name}(으)로 묶은 ${id}`).toHaveCount(0);
  }

  async function insert(name, position) {
    await canvas.dblclick({ position });
    await submit(page.getByRole("textbox", { name: "삽입할 소자 검색" }), name);
  }

  await page.setViewportSize({ width: 1920, height: 1080 });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const before = waveforms(work);

  // The waveform tab opened beside the circuit. Close it for room to place more blocks.
  await button(page, "파형 · buck-dual-loop.litzsim 닫기").click();
  await button(circuit, "전체 보기").click();
  await part(CONTROLLER[0]).click();
  for (const id of CONTROLLER.slice(1)) await part(id).click({ modifiers: ["Control"] });
  await fold("ERR_V", "Controller");
  await part("PWM").click();
  await fold("PWM", "Modulator");

  await part("X1").click();
  await canvas.press("Enter");
  await expect(select("따르는 PWM"), "제어기 블록이 따르는 PWM").toHaveValue("X2/PWM");
  await part("LOAD").dblclick();
  await expect(select("기준 PWM"), "바깥 소자가 따르는 블록 안 PWM").toHaveValue("X2/PWM");
  expect(await options(select("기준 PWM"))).toContain("X2/PWM (X2 블록 안)");

  // A second modulator gives the controller something else to follow.
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await insert("Modulator", { x: 100, y: 60 });
  await part("X3").waitFor();
  await part("X1").click();
  await canvas.press("Enter");
  await select("따르는 PWM").selectOption("X3/PWM");
  await expect(button(circuit, "되돌리기")).toBeEnabled();
  await expect(select("따르는 PWM"), "바꾼 PWM").toHaveValue("X3/PWM");
  await button(circuit, "되돌리기").click();
  await canvas.press("Enter");
  await expect(select("따르는 PWM"), "되돌리기 한 번 뒤의 PWM").toHaveValue("X2/PWM");

  // Inside, the clock input reads as words and names the PWM each block follows.
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await part("X1").dblclick();
  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  await expect(path.getByText(/\(Controller\)$/)).toBeVisible();
  await part("ZOH_V").dblclick();
  await expect(select("기준 PWM"), "안쪽 샘플러의 기준").toHaveValue("@sync");
  expect(await options(select("기준 PWM"))).toEqual(["블록의 시계 입력 sync", "새 시계 입력…"]);
  const followers = page.getByRole("region", { name: "블록마다 따르는 PWM" });
  await expect(followers.getByRole("listitem")).toHaveText(["X1 → X2/PWM"]);
  // The new input is asked for while the position is still being applied.
  const placed = await holdOperation(page, "apply", expect);
  await submit(page.locator('[data-parameter="position"]'), "0.37");
  await placed(() => select("기준 PWM").selectOption({ label: "새 시계 입력…" }));
  const choice = page.getByRole("dialog", { name: "새 시계 입력 sync2" });
  await expect(button(choice, "적용"), "PWM을 고르기 전").toBeDisabled();
  await choice.getByRole("combobox", { name: "X1 블록" }).selectOption("X3/PWM");
  await button(choice, "적용").click();
  await expect(choice).toBeHidden();
  await part("ZOH_V").dblclick();
  await expect(select("기준 PWM"), "새 시계 입력").toHaveValue("@sync2");
  await expect(followers.getByRole("listitem")).toHaveText(["X1 → X3/PWM"]);
  await button(circuit, "저장").click();
  await expect.poll(() => saved().subcircuits?.Controller.parts.ZOH_V.parameters.soc, { message: "대기 중이던 위치와 새 시계 입력" })
    .toEqual({ mode: "pwm", pwm: "@sync2", position: 0.37 });
  await button(path, "회로").click();
  await part("X1").click();
  await canvas.press("Enter");
  await expect(select("sync"), "입력이 둘인 블록").toHaveValue("X2/PWM");
  await expect(select("sync2")).toHaveValue("X3/PWM");
  // Two inputs and two values of one block, each changed while the one before is pending.
  const swapping = await holdOperation(page, "apply", expect);
  await select("sync").selectOption("X3/PWM");
  await swapping(() => select("sync2").selectOption("X2/PWM"));
  await expect(button(circuit, "되돌리기")).toBeEnabled();
  const limiting = await holdOperation(page, "apply", expect);
  await submit(page.locator('[data-parameter="Imax"]'), "5");
  await limiting(() => submit(page.locator('[data-parameter="Imin"]'), "0.3"));
  await button(circuit, "저장").click();
  await expect.poll(() => [saved().parts.X1?.clockInputs, saved().parts.X1?.parameters], { message: "이어서 바꾼 블록의 시계 입력과 값" })
    .toEqual([{ sync: "X3/PWM", sync2: "X2/PWM" }, { Imax: 5, Imin: 0.3 }]);
  for (const [field, value] of [['[data-parameter="Imin"]', "Imin"], ['[data-parameter="Imax"]', "Imax"]]) {
    await button(circuit, "되돌리기").click();
    await canvas.press("Enter");
    await expect(page.locator(field)).toHaveValue(value);
  }
  for (const [name, value] of [["sync2", "X3/PWM"], ["sync", "X2/PWM"]]) {
    await button(circuit, "되돌리기").click();
    await canvas.press("Enter");
    await expect(select(name)).toHaveValue(value);
  }
  await button(circuit, "되돌리기").click();
  await canvas.press("Enter");
  await expect(select("따르는 PWM"), "새 입력까지 한 번에 되돌린 블록").toHaveValue("X2/PWM");
  await expect(select("sync2")).toHaveCount(0);
  await button(circuit, "되돌리기").click();
  await expect(button(circuit, "되돌리기")).toBeEnabled();

  // Placing the definition again asks instead of failing.
  await insert("Controller", { x: 650, y: 60 });
  const placing = page.getByRole("dialog", { name: "Controller 블록이 따를 PWM" });
  await placing.getByRole("combobox", { name: "따르는 PWM" }).selectOption("X3/PWM");
  await button(placing, "배치").click();
  await part("X4").waitFor();
  await canvas.press("Enter");
  await expect(select("따르는 PWM"), "배치한 블록의 PWM").toHaveValue("X3/PWM");
  await button(circuit, "되돌리기").click();
  await expect(part("X4")).toHaveCount(0);
  await part("X3").click();
  await canvas.press("Delete");
  await expect(part("X3")).toHaveCount(0);

  // With one PWM left there is nothing to ask.
  await insert("Controller", { x: 650, y: 60 });
  await part("X3").waitFor();
  await canvas.press("Enter");
  await expect(select("따르는 PWM"), "하나뿐인 PWM으로 배치한 블록").toHaveValue("X2/PWM");
  await button(circuit, "되돌리기").click();
  await expect(part("X3")).toHaveCount(0);

  await button(circuit, "저장").click();
  await expect.poll(() => saved().parts.X1?.clockInputs, { message: "저장한 블록의 PWM" }).toEqual({ sync: "X2/PWM" });
  await button(circuit, "실행").click();
  await expect.poll(() => readdirSync(join(work, "runs", "buck-dual-loop")).filter(name => /^[\d-]+$/.test(name)).length).toBe(2);
  await waitForRun(circuit);
  const worst = difference(before, waveforms(work), expect);
  // The limit of the subcircuit clock design: 1e-9 of the largest value, about 5 V here.
  expect(worst, "묶기 전과의 최대 차이").toBeLessThanOrEqual(5e-9);

  // Another circuit has no X2/PWM, so the paste asks which PWM to follow there.
  await part("LOAD").click();
  await canvas.press("Control+c");
  await button(page, "LitzSim").click();
  await button(page, "새 회로…").click();
  await button(page.getByRole("dialog"), "만들기").click();
  const other = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const sheet = other.getByRole("application", { name: "회로도 편집 영역" });
  await sheet.waitFor();
  await sheet.click({ position: { x: 300, y: 300 } });
  await page.keyboard.press("Control+v");
  await expect(page.getByText(/^LOAD의 샘플링 기준이 복사한 도면에만 있습니다/).first(), "PWM이 없는 도면의 안내").toBeVisible();
  await button(other, "듀티 입력 PWM").press("Enter");
  await sheet.locator('[data-part="PWM1"]').waitFor();
  await sheet.click({ position: { x: 300, y: 300 } });
  await page.keyboard.press("Control+v");
  const pasting = page.getByRole("dialog", { name: "붙여넣을 소자가 따를 PWM" });
  await expect(pasting.getByRole("combobox", { name: "X2/PWM 대신" }), "하나뿐인 PWM").toHaveValue("PWM1");
  await button(pasting, "붙여넣기").click();
  await sheet.locator('[data-part="STEP1"]').waitFor();
  await sheet.locator('[data-part="STEP1"]').dblclick();
  await expect(page.getByRole("combobox", { name: "기준 PWM" }), "붙여넣은 소자의 PWM").toHaveValue("PWM1");
  // Cancelling the clock choice for a whole block must leave no imports.
  await button(page.locator("[data-edit-fields]"), "닫기").click();
  await page.getByRole("tab", { name: /^buck-dual-loop\.litzsim/ }).click();
  await part("X1").click();
  await canvas.press("Control+c");
  await page.getByRole("tab", { name: /^circuit\.litzsim/ }).click();
  await sheet.click({ position: { x: 200, y: 150 } });
  await page.keyboard.press("Control+v");
  await expect(pasting).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(pasting).toBeHidden();
  await button(other, "저장").click();
  const stored = () => JSON.parse(readFileSync(join(work, "circuit.litzsim"), "utf8"));
  await expect.poll(() => Object.keys(stored().parts).sort()).toEqual(["PWM1", "STEP1"]);
  expect(stored().variables ?? {}).toEqual({});
  expect(stored().subcircuits ?? {}).toEqual({});
  return `Largest difference from the unfolded run ${worst}`;
}
