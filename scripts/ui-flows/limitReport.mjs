import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, chooseFile, chooseRun, openRuns, runAgain, runPicker, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "한계에 걸린 블록 알림·목록·도면 강조";
export const expected = "여섯 경우의 문구와 목록이 계산한 구간과 맞고, 끝까지 걸린 블록만 실행 뒤 칠해지며, 회로가 달라지거나 기록이 없을 때 지난 상태를 현재 상태로 보이지 않는다";
export const files = [
  "plugin/limit-report.js", "plugin/limit-report.jsx", "plugin/editor.jsx", "plugin/schematic.jsx", "plugin/waveform.jsx",
];

const root = resolve(import.meta.dirname, "../..");
const TITLE = "한계에 걸린 블록";

/** Write the circuits of the six cases, made from the shipped examples, into `work`. */
export function writeCases(work) {
  const make = (name, example, change) => {
    const circuit = JSON.parse(readFileSync(join(root, "examples", example + ".litzsim"), "utf8"));
    change(circuit, (id, values) => Object.assign(circuit.parts[id].parameters, values));
    writeFileSync(join(work, name + ".litzsim"), JSON.stringify(circuit));
  };
  const open = { min: "-inf", max: "inf" };
  make("none", "buck-voltage-loop", () => {});
  make("startup", "buck-dual-loop", (_, set) => { set("REF", { slope_per_s: 25000 }); set("PI_I", open); });
  make("held", "buck-dual-loop", (_, set) => { set("V1", { voltage_V: 4.5 }); set("PI_I", open); set("PI_V", open); });
  make("long", "buck-dual-loop", (circuit, set) => {
    circuit.simulation.stopTime_s = 1;
    set("V1", { voltage_V: 4.5 }); set("PI_I", open); set("PI_V", open);
  });
  make("cycle", "pfc", (circuit, set) => { circuit.simulation.stopTime_s = 0.04; set("PI1", { min: -0.02, max: 0.02 }); });
  make("several", "pfc", (circuit, set) => {
    circuit.simulation.stopTime_s = 0.06;
    set("G", { max: 0.06 });
    for (const id of ["PI1", "PI2"]) set(id, { min: -0.1, max: 0.1 });
  });
  make("clocked", "buck-dual-loop", (_, set) => { set("V1", { voltage_V: 4.5 }); set("PI_I", open); });
  const core = (...args) => JSON.parse(execFileSync(join(root, "target/plugin/litzsim/bin/litzsim.exe"), args, { encoding: "utf8" }));
  const apply = (name, operations) => {
    const [file, ops] = [join(work, name + ".litzsim"), join(work, "ops.json")];
    writeFileSync(ops, JSON.stringify(operations));
    core("apply", file, "--expect", core("inspect", file, "--json", "--only", "revision").revision, "--ops", ops, "--only", "receipt");
  };
  apply("several", [
    { op: "createSubcircuit", name: "CurrentLoop",
      ids: ["Error1", "Error2", "PI1", "PI2", "Tag_i_l1_2", "Tag_i_l2_2", "Tag_iref_2", "Tag_iref_3"] },
    // Their counterparts are now inside the block.
    ...["Tag_i_l1_1", "Tag_i_l2_1", "Tag_iref_1"].map(id => ({ op: "delete", id })),
  ]);
  // The controller block X2 samples at the PWM inside the block X1.
  apply("clocked", [{ op: "createSubcircuit", name: "Modulator", ids: ["PWM"] }]);
  apply("clocked", [{ op: "createSubcircuit", name: "Controller",
    ids: ["REF", "ERR_V", "PI_V", "I_REF", "ERR_I", "PI_I", "ZOH_I", "ZOH_V"] }]);
}

/** Open a case in its own tab. */
export async function openCase(page, work, from, name) {
  await button(from, "열기…").click();
  await chooseFile(page, join(work, name + ".litzsim"));
  const circuit = page.getByRole("tabpanel", { name: new RegExp(`^${name}\\.litzsim(?:,|$)`) });
  await circuit.getByRole("application", { name: "회로도 편집 영역" }).waitFor();
  return circuit;
}

export async function run(page, work, log, expect, evidence) {
  const shot = async name => {
    await page.waitForTimeout(300);
    await page.screenshot({ path: join(evidence, name + ".png") });
  };
  const lineOf = scope => scope.locator("[data-limit-line]");
  const list = page.getByRole("table", { name: TITLE });
  const rows = () => list.locator("[data-limit-row]").evaluateAll(all => all.map(row => [...row.cells].slice(0, 4).map(cell => cell.textContent)));
  const marked = circuit => circuit.locator("[data-limited-part]").evaluateAll(all => all.map(item => item.dataset.limitedPart).sort());
  const marks = (circuit, wanted, message) => expect.poll(() => marked(circuit), { message }).toEqual(wanted);
  const waveOf = name => page.getByRole("tabpanel", { name: `파형 · ${name}.litzsim` });

  await page.setViewportSize({ width: 1920, height: 1080 });
  writeCases(work);
  await start(page, work, "새 회로…");
  let circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  const open = async name => {
    circuit = await openCase(page, work, circuit, name);
    await button(circuit, "실행").click();
    await waitForRun(circuit);
    await runPicker(waveOf(name)).waitFor();
    await button(circuit, "전체 보기").click();
    return circuit;
  };
  const check = async (name, summary, resting, blocks, opened) => {
    await open(name);
    const line = lineOf(circuit);
    await expect(line, name + " 문구").toHaveText(summary);
    await marks(circuit, resting, name + " 실행 뒤 강조");
    await shot(name + "-1920");
    await line.click();
    await expect.poll(rows, { message: name + " 목록" }).toEqual(blocks);
    await marks(circuit, opened, name + " 목록을 연 동안 강조");
    await shot(name + "-list-1920");
    log(`${name}: ${await line.innerText()} / ${JSON.stringify(await rows())}`);
  };

  await open("none");
  await expect(lineOf(circuit), "걸리지 않은 실행").toHaveCount(0);
  await marks(circuit, [], "걸리지 않은 실행의 강조");
  await expect(waveOf("none").getByText("한계에 걸렸는지 알 수 없음")).toHaveCount(0);

  await check("startup", "한계에 걸림 · PI_V 처음 320 µs 동안 2번", [],
    [["PI_V", "상한 4, 하한 250m", "처음 320 µs 동안 2번", "250 µs · 2%"]], ["PI_V"]);
  await page.keyboard.press("Escape");
  await marks(circuit, [], "목록을 닫으면 도중에만 걸린 블록의 강조가 사라짐");

  // The waveform screen still lists a block that the circuit no longer has, but does not go to it.
  await lineOf(waveOf("startup")).click();
  await button(list, "PI_V").click();
  await expect(circuit.locator('[data-part="PI_V"][data-selected]'), "이동한 도면의 PI_V 선택").toBeVisible();
  await expect(circuit.getByRole("application", { name: "회로도 편집 영역" }), "이동한 회로의 초점").toBeFocused();
  // The editor takes no edit while the move is still a pending command. The run button waits for it too.
  await expect(button(circuit, "실행")).toBeEnabled();
  await page.keyboard.press("Delete");
  await expect(circuit.locator('[data-part="PI_V"]')).toHaveCount(0);
  await lineOf(waveOf("startup")).click();
  await button(list, "PI_V").click();
  await expect(page.getByText("지금 회로에 PI_V 소자가 없습니다.").first(), "없는 블록 안내").toBeVisible();

  await check("cycle", "한계에 걸림 · PI1 944 µs ~ 39.2 ms, 1,415번", [],
    [["PI1", "하한 -20m", "944 µs ~ 39.2 ms, 1,415번", "9.28 ms · 23%"]], ["PI1"]);
  await page.keyboard.press("Escape");

  // A block inside a subcircuit marks the block seen from outside, then itself once inside.
  await check("several", "한계에 걸림 · G 41.2 ms부터 끝까지 39번 · 외 2", ["G"], [
    ["G", "상한 60m", "41.2 ms부터 끝까지 39번", "18.7 ms · 31%"],
    ["X1/PI1_inner", "상한 100m", "52.4 ms ~ 54.8 ms, 24번", "2.28 ms · 4%"],
    ["X1/PI2_inner", "상한 100m", "52.4 ms ~ 54.8 ms, 23번", "2.28 ms · 4%"],
  ], ["G", "X1"]);
  await button(list, "X1/PI1_inner").click();
  await expect(list, "블록을 누르면 목록이 닫힘").toHaveCount(0);
  await expect(circuit.locator('[data-part="PI1_inner"]').first(), "서브회로 안으로 이동").toBeVisible();
  await marks(circuit, [], "안쪽 블록은 도중에만 걸림");
  await lineOf(circuit).click();
  await marks(circuit, ["PI1_inner", "PI2_inner"], "안에서 목록을 연 동안 안쪽 블록 강조");
  await shot("several-inside-1920");
  await button(list, "G").click();
  await marks(circuit, ["G"], "바깥 회로로 돌아온 강조");

  // A PWM inside one block clocks a controller inside another.
  await check("clocked", "한계에 걸림 · X1/PWM 1.8 ms부터 끝까지 · 외 1", ["X1", "X2"], [
    ["X1/PWM", "듀티 1 초과", "1.8 ms부터 끝까지", "10.2 ms · 85%"],
    ["X2/PI_V", "상한 4, 하한 250m", "6.65 ms부터 끝까지 2번, 그 전 3번", "9.81 ms · 82%"],
  ], ["X1", "X2"]);
  await button(list, "X1/PWM").click();
  await expect(circuit.locator('[data-part="PWM"][data-selected]'), "이동한 도면의 PWM 선택").toBeVisible();
  await marks(circuit, ["PWM"], "블록 안 PWM의 강조");
  await lineOf(circuit).click();
  await button(list, "X2/PI_V").click();
  await expect(circuit.locator('[data-part="PI_V"][data-selected]'), "이동한 도면의 PI_V 선택").toBeVisible();
  await marks(circuit, ["PI_V"], "다른 블록 안 PI의 강조");
  await shot("clocked-inside-1920");

  // Keyboard only: the line, the list, a block, and Escape back to the line.
  await check("held", "한계에 걸림 · PWM 1.8 ms부터 끝까지", ["PWM"],
    [["PWM", "듀티 1 초과", "1.8 ms부터 끝까지", "10.2 ms · 85%"]], ["PWM"]);
  const line = lineOf(circuit);
  await page.keyboard.press("Escape");
  await expect(list, "Esc로 닫음").toHaveCount(0);
  await expect(line, "닫은 뒤 초점").toBeFocused();
  await page.keyboard.press("Enter");
  const row = button(list, "PWM");
  await row.waitFor();
  for (let i = 0; i < 3 && !await row.evaluate(element => element === document.activeElement); i++) await page.keyboard.press("Tab");
  await expect(row, "키보드로 고른 블록").toBeFocused();
  await page.keyboard.press("Enter");
  await expect(list).toHaveCount(0);
  await expect(circuit.locator('[data-part="PWM"][data-selected]'), "이동한 도면의 PWM 선택").toBeVisible();
  await shot("held-selected-1920");

  // Any change of the circuit takes the line and the marks away together; undo brings back the line, not the list.
  await line.click();
  await circuit.locator('[data-part="V1"]').first().click({ force: true });
  await circuit.getByRole("application").press("Enter");
  await submit(page.getByRole("textbox", { name: /^전압/ }), "12");
  await expect(line, "고친 회로의 문구").toHaveCount(0);
  await marks(circuit, [], "고친 회로의 강조");
  await button(circuit, "되돌리기").click();
  await expect(line, "되돌린 회로의 문구").toBeVisible();
  await expect(list).toHaveCount(0);
  await marks(circuit, ["PWM"], "되돌린 회로의 강조");
  await button(circuit, "다시 실행").click();
  const wave = waveOf("held");
  const newest = () => runPicker(wave).getAttribute("data-run-id");
  const editStatus = (runId, change) => {
    const path = join(work, "runs", "held", runId, "status.json");
    const status = JSON.parse(readFileSync(path, "utf8"));
    change(status);
    writeFileSync(path, JSON.stringify(status));
  };
  const limited = await newest();
  // Damaged entries are left out one by one.
  editStatus(limited, ({ limits: { blocks } }) => blocks.push({ partId: 5 }, { ...blocks[0], partId: "BAD", timelinePercent: "x" }));
  await runAgain(circuit, wave);
  await expect(line, "걸리지 않은 새 실행").toHaveCount(0);
  await expect(lineOf(wave), "걸리지 않은 새 실행의 파형").toHaveCount(0);

  // A past run keeps its own list in the waveform screen.
  await chooseRun(wave, limited);
  const past = lineOf(wave);
  await expect(past, "지난 실행의 문구").toHaveText("한계에 걸림 · PWM 1.8 ms부터 끝까지");
  await past.click();
  await expect.poll(rows, { message: "지난 실행의 목록" }).toEqual([["PWM", "듀티 1 초과", "1.8 ms부터 끝까지", "10.2 ms · 85%"]]);
  await shot("past-run-1920");
  await button(list, "PWM").click();
  await expect(circuit.locator('[data-part="PWM"][data-selected]'), "이동한 도면의 PWM 선택").toBeVisible();

  // A run without the record says so. It is not the same as a run that reached no limit.
  await chooseRun(wave, (await openRunIds(wave)).find(id => id !== limited));
  const unlimited = await newest();
  editStatus(unlimited, status => { delete status.limits; });
  await runAgain(circuit, wave);
  const unknown = wave.getByText("한계에 걸렸는지 알 수 없음");
  await expect(unknown).toHaveCount(0);
  await chooseRun(wave, unlimited);
  await expect(unknown, "기록이 없는 실행").toBeVisible();
  await expect(lineOf(wave)).toHaveCount(0);

  // A stopped run reports up to the stop.
  circuit = await openCase(page, work, circuit, "long");
  await button(circuit, "실행").click();
  await expect(waveOf("long").getByText(/^기록 (?:[2-9]|\d\d).*ms까지$/), "기록이 늘어남").toBeVisible();
  await circuit.getByRole("button", { name: /^■ 중지/ }).click();
  await expect(lineOf(circuit), "중지한 실행의 문구").toHaveText("한계에 걸림 · PWM 1.8 ms부터 중지할 때까지");
  await marks(circuit, ["PWM"], "중지한 실행의 강조");
  await lineOf(circuit).click();
  await shot("stopped-1920");
  await page.keyboard.press("Escape");

  // The narrow window and the dark theme.
  await page.setViewportSize({ width: 1366, height: 768 });
  circuit = await openCase(page, work, circuit, "several");
  await button(circuit, "전체 보기").click();
  await lineOf(circuit).click();
  await expect(list).toBeVisible();
  const bar = await lineOf(circuit).evaluate(element => element.closest("footer").getBoundingClientRect().height);
  expect(bar, "좁은 창의 상태 줄 높이").toBeLessThan(48);
  await shot("several-list-1366");
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1920, height: 1080 });
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  await theme.click();
  await expect(theme).toHaveAccessibleName(/다크/);
  await button(circuit, "전체 보기").click();
  await lineOf(circuit).click();
  await expect(list).toBeVisible();
  await shot("several-list-dark-1920");
}

/** Run IDs of the open run table, newest first. The table is closed again. */
async function openRunIds(wave) {
  const table = await openRuns(wave);
  const ids = await table.locator("[data-run-id]").evaluateAll(all => all.map(row => row.dataset.runId));
  await wave.page().keyboard.press("Escape");
  await table.waitFor({ state: "hidden" });
  return ids;
}
