import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "거절된 값을 버린 뒤의 저장과 실행";
export const expected = "되돌리기·Esc·기본값 단추·값 창·외부 수정으로 거절된 값이 사라지면 같은 소자를 고른 채로도 저장·실행·스윕·탭 닫기가 바로 되고, 변수 목록으로 옮겨 남긴 거절 값과 목록 선택은 저장과 실행을 막는다";
export const files = [
  "plugin/editor.jsx", "plugin/properties.jsx", "plugin/field-edits.js", "plugin/field-commit.jsx", "plugin/rules.js",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim(?:,|$)/ });
  const file = join(work, "buck-dual-loop.litzsim");
  const read = () => JSON.parse(readFileSync(file, "utf8"));
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const panel = page.locator("[data-edit-fields]");
  const field = name => panel.locator(`[data-parameter="${name}"]`);
  const undo = button(circuit, "되돌리기");
  const blocked = circuit.locator("[data-run-blocked]");
  const saves = [];
  const starts = [];
  page.on("request", request => {
    if (!request.url().includes("/api/plugins")) return;
    const { operation, input } = request.postDataJSON() ?? {};
    if (operation?.endsWith(".save")) saves.push(input.document);
    if (operation?.endsWith(".start")) starts.push(input.document);
  });
  // Every case is reported, so one run shows all the ways a dropped value still blocks.
  const failures = [];
  let redraw = ["L1", "ZOH_V"];
  async function check(name, action) {
    try {
      await action();
      log("ok " + name);
    } catch (error) {
      failures.push(`${name}: ${error.message.split("\n")[0]}`);
      log("FAILED " + error.stack);
      await page.screenshot({ path: join(evidence, `failed-${failures.length}.png`) });
      // A field drawn again has no outcome of its own.
      for (const id of redraw) await part(id).click();
    }
  }
  async function save() {
    const before = saves.length;
    await button(circuit, "저장").click();
    await expect.poll(async () => saves.length > before || await blocked.count() > 0, { message: "저장 결과" }).toBe(true);
    expect(await blocked.allTextContents(), "저장을 막은 이유").toEqual([]);
    await expect(button(circuit, "저장")).toBeEnabled();
  }
  async function stays(text) {
    const before = saves.length;
    await button(circuit, "저장").click();
    await expect(blocked).toHaveText(`저장 안 함 · ${text}`);
    expect(saves, "막힌 저장").toHaveLength(before);
  }

  await page.setViewportSize({ width: 1920, height: 1080 });
  await part("ZOH_V").dblclick();
  const position = field("position");
  const refusedPosition = "ZOH_V 주기 내 위치 (0–1): 입력 오류";
  async function refuse(value = "1.37") {
    await part("ZOH_V").dblclick();
    await position.fill(value);
    await position.press("Tab");
    await expect(position).toHaveAttribute("aria-invalid", "true");
    await expect(panel.getByRole("alert")).toBeVisible();
  }
  await submit(position, "0.25");
  await expect(position).toBeHidden();

  await check("되돌리기 → 저장", async () => {
    await refuse();
    await undo.click();
    await expect(position).toHaveValue("0.25");
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await save();
    await expect.poll(() => read().parts.ZOH_V.parameters.soc.position).toBe(0.25);
  });
  await check("막힌 저장 → 되돌리기 → 저장", async () => {
    await refuse();
    await stays(refusedPosition);
    await page.screenshot({ path: join(evidence, "blocked.png") });
    await undo.click();
    await expect(blocked).toHaveCount(0);
    await save();
    await page.screenshot({ path: join(evidence, "saved.png") });
  });
  await check("Esc → 저장", async () => {
    await refuse();
    await position.press("Escape");
    await part("ZOH_V").dblclick();
    await expect(position).toHaveValue("0.25");
    await save();
  });
  await check("이름 되돌리기 → 저장", async () => {
    await part("ZOH_V").dblclick();
    const name = panel.locator("[data-name]");
    await submit(name, "PWM");
    await expect(name).toHaveAttribute("aria-invalid", "true");
    await undo.click();
    await expect(name).toHaveValue("ZOH_V");
    await save();
  });
  await check("값 창에서 고친 값 → 저장", async () => {
    await refuse();
    await part("ZOH_V").dblclick();
    const popover = page.getByRole("dialog", { name: "ZOH_V 값 편집" });
    await submit(popover.locator('[data-parameter="position"]'), "0.3");
    await expect(popover).toBeHidden();
    await part("ZOH_V").dblclick();
    await expect(position).toHaveValue("0.3");
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await save();
  });
  await check("다시 실행 뒤 남은 거절 값", async () => {
    await part("ZOH_V").dblclick();
    await submit(position, "0.35");
    await expect(position).toBeHidden();
    await undo.click();
    await part("ZOH_V").dblclick();
    await expect(position).toHaveValue("0.3");
    // Redoing another change of the part keeps the draft on screen, and it still blocks.
    await refuse();
    await button(circuit, "다시 실행").click();
    await part("ZOH_V").dblclick();
    await expect(position, "다시 실행으로 바뀐 값").toHaveValue("0.35");
    await save();
    await part("ZOH_V").dblclick();
    await submit(panel.locator("[data-name]"), "ZOH_W");
    await undo.click();
    await part("ZOH_V").dblclick();
    await expect(panel.locator("[data-name]")).toHaveValue("ZOH_V");
    await refuse();
    await button(circuit, "다시 실행").click();
    await part("ZOH_W").dblclick();
    await expect(panel.locator("[data-name]")).toHaveValue("ZOH_W");
    await expect(position).toHaveValue("1.37");
    await stays("ZOH_W 주기 내 위치 (0–1): 입력 오류");
    await undo.click();
    await undo.click();
    await part("ZOH_V").dblclick();
    await expect(panel.locator("[data-name]")).toHaveValue("ZOH_V");
    await save();
  });
  await check("기본값 단추 → 되돌리기 → 저장", async () => {
    await part("L1").dblclick();
    const inductance = field("inductance_H");
    const original = await inductance.inputValue();
    await submit(inductance, "");
    await panel.locator("[data-fill-default]").click();
    await expect(inductance).toHaveValue("1m");
    await undo.click();
    await part("L1").dblclick();
    await expect(inductance).toHaveValue(original);
    await save();
    await part("L1").dblclick();
    await submit(inductance, "");
    await expect(panel.locator("[data-fill-default]")).toBeVisible();
    await undo.click();
    await expect(inductance).toHaveValue(original);
    await expect(panel.locator("[data-fill-default]")).toHaveCount(0);
    await save();
  });
  await page.keyboard.press("Escape");
  await canvas.click({ position: { x: 20, y: 20 } });
  await button(circuit, "실행 설정").click();
  const stopTime = field("stopTime_s");
  await expect(stopTime).toBeVisible();
  const originalStop = await stopTime.inputValue();
  await check("해석 설정 되돌리기 → 저장", async () => {
    await submit(stopTime, "");
    await undo.click();
    await expect(stopTime).toHaveValue(originalStop);
    await save();
  });
  await check("외부에서 다른 값과 같은 값을 고친 뒤", async () => {
    const change = edit => {
      const circuit = read();
      edit(circuit);
      writeFileSync(file, JSON.stringify(circuit, null, 2));
    };
    await button(circuit, "실행 설정").click();
    await submit(stopTime, "");
    // The file is not read again while the refused field has the focus.
    await part("L1").click();
    change(({ parts }) => { parts.L1.parameters.inductance_H = 0.00012; });
    await expect(canvas.getByText("120 µH", { exact: true })).toBeVisible();
    await button(circuit, "실행 설정").click();
    await expect(stopTime).toHaveValue("");
    await stays("종료 시각: 비어 있음");
    await part("L1").click();
    change(({ simulation }) => { simulation.stopTime_s = 0.004; });
    await expect(button(circuit, "실행 설정")).toContainText("4 ms");
    await button(circuit, "실행 설정").click();
    await expect(stopTime, "다시 읽은 종료 시각").toHaveValue("4m");
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await save();
    expect(read().simulation.stopTime_s).toBe(0.004);
  });

  await check("소자 값 거절 → 부품 배치", async () => {
    await refuse();
    await button(circuit, "저항 R").click();
    await expect(part("R1")).toBeVisible();
    await expect(panel).toBeHidden();
    await stays(refusedPosition);
    await expect(position).toHaveValue("1.37");
    await position.press("Escape");
    await expect(panel).toBeHidden();
    await undo.click();
    await expect(part("R1")).toHaveCount(0);
  });

  await check("변수 초안", async () => {
    await part("ZOH_V").click();
    await button(circuit, "변수").click();
    await circuit.locator('[data-variable-row="Imax"]').click();
    const variable = circuit.getByRole("textbox", { name: "Imax 수식 또는 값" });
    const value = await variable.inputValue();
    await submit(variable, "nope+1");
    await stays("변수 Imax: 입력 오류");
    await expect(variable).toHaveValue("nope+1");
    await variable.press("Escape");
    await expect(variable).toHaveValue(value);
    await save();
  });

  await check("되돌리기 → 실행", async () => {
    await part("ZOH_V").dblclick();
    // The example runs with the sample at the start of the period.
    await submit(position, "0");
    await refuse();
    await button(circuit, "실행").click();
    await expect(blocked).toHaveText(`실행 안 함 · ${refusedPosition}`);
    expect(starts, "막힌 실행").toHaveLength(0);
    await undo.click();
    await button(circuit, "실행").click();
    await waitForRun(circuit);
    expect(starts).toHaveLength(1);
    expect(starts[0].parts.ZOH_V.parameters.soc.position).toBe(0);
  });
  await check("되돌리기 → 스윕", async () => {
    await button(circuit, "스윕").click();
    const sweep = circuit.getByRole("region", { name: "스윕", exact: true });
    await button(sweep, "바꿀 값").click();
    const target = page.getByRole("dialog", { name: "바꿀 값 찾기" });
    await target.getByRole("textbox", { name: "소자나 변수 검색" }).fill("Imax");
    await target.getByRole("button", { name: /Imax/ }).click();
    await sweep.getByRole("textbox", { name: "쉼표로 구분한 값" }).fill("3, 4");
    await button(sweep, "측정 채널").click();
    const channels = page.getByRole("dialog", { name: "측정 채널 찾기" });
    await channels.getByRole("textbox", { name: "채널이나 단위 검색" }).fill("C1");
    await channels.getByRole("button", { name: /^C1_V/ }).click();
    await part("ZOH_V").click();
    await refuse();
    await undo.click();
    await button(sweep, "2개 실행").click();
    await expect(circuit.getByText("스윕 완료", { exact: true })).toBeVisible({ timeout: 60_000 });
  });
  await check("되돌리기 → 탭 닫기", async () => {
    await save();
    await refuse();
    await undo.click();
    await expect(panel.getByRole("alert")).toHaveCount(0);
    await button(page, "buck-dual-loop.litzsim 닫기").click();
    await expect(circuit, "확인 없이 닫힌 탭").toHaveCount(0);
  });

  // A choice in a list is a refused value like the others. This circuit starts as a copy of its own.
  await button(page, "LitzSim").click();
  await button(page, "예제").click();
  await button(page, "단상 SOGI-PLL의 위상 추적 사본 만들기").click();
  await button(page.getByRole("dialog"), "만들기").click();
  const pll = page.getByRole("tabpanel", { name: /^sogi-pll\.litzsim(?:,|$)/ });
  const drawing = pll.getByRole("application", { name: "회로도 편집 영역" });
  redraw = ["W0"];
  const symbol = id => drawing.locator(`[data-part="${id}"]`);
  const settings = page.locator("[data-edit-fields]");
  const mode = settings.getByRole("combobox", { name: "한계 동작" });
  const max = settings.locator('[data-parameter="max"]');
  const stop = settings.locator('[data-parameter="stopTime_s"]');
  const alert = settings.getByRole("alert");
  const reason = pll.locator("[data-run-blocked]");
  const refusedMode = "TH 한계 동작: 입력 오류";
  const undoPll = button(pll, "되돌리기");
  const pllFile = () => JSON.parse(readFileSync(join(work, "sogi-pll.litzsim"), "utf8"));
  async function refuseMode() {
    await symbol("TH").dblclick();
    await mode.selectOption("wrap");
    await expect(alert).toHaveText(/상한을 먼저 숫자로 바꾸세요/);
    await expect(mode).toHaveValue("clamp");
  }
  async function stopped(action, text) {
    const before = [saves.length, starts.length];
    await button(pll, action).click();
    await expect(reason).toHaveText(`${action} 안 함 · ${text}`);
    expect([saves.length, starts.length], "막힌 저장과 실행").toEqual(before);
  }
  async function savePll() {
    const before = saves.length;
    await button(pll, "저장").click();
    await expect.poll(() => saves.length, { message: "저장 요청" }).toBe(before + 1);
    await expect(reason).toHaveCount(0);
    // The request event precedes the disk write. As in save(), wait for the command to finish.
    await expect(button(pll, "저장")).toBeEnabled();
  }
  await symbol("TH").dblclick();
  const turn = await max.inputValue();
  await mode.selectOption("clamp");
  await expect(mode).toHaveValue("clamp");
  await submit(max, "inf");
  await expect(max).toBeHidden();
  await check("설정과 목록이 함께 거절 → 되돌리기 한 번에 하나씩", async () => {
    await pll.getByRole("button", { name: "전체 보기", exact: true }).click();
    await drawing.click({ position: { x: 20, y: 20 } });
    await button(pll, "실행 설정").click();
    const original = await stop.inputValue();
    await stop.fill("");
    await stop.press("Tab");
    await expect(alert).toBeVisible();
    await refuseMode();
    await undoPll.click();
    await expect(alert, "먼저 버린 목록 선택").toHaveCount(0);
    await stopped("저장", "종료 시각: 비어 있음");
    await undoPll.click();
    await expect(stop).toHaveValue(original);
    await savePll();
    expect(pllFile().parts.TH.parameters.max, "적용된 상한").toBe("inf");
  });
  await check("목록만 거절 → 변수 목록 이동 → 저장", async () => {
    await refuseMode();
    await button(pll, "변수").click();
    await expect(mode).toHaveCount(0);
    await stopped("저장", refusedMode);
    await expect(mode, "막은 목록").toBeFocused();
    await expect(alert).toHaveText(/상한을 먼저 숫자로 바꾸세요/);
    await page.screenshot({ path: join(evidence, "blocked-list.png") });
    await button(pll, "변수").click();
    await stopped("실행", refusedMode);
    await button(pll, "변수").click();
    await button(page, "sogi-pll.litzsim 닫기").click();
    const question = page.getByRole("dialog", { name: /변경 사항을 저장할까요/ });
    await button(question, "취소").click();
    await expect(question).toBeHidden();
    // Undo works from another part too.
    await undoPll.click();
    await expect(mode).toBeVisible();
    await expect(alert).toHaveCount(0);
    await savePll();
  });
  await check("거절된 목록에서 허용되는 값 고르기", async () => {
    await refuseMode();
    await max.fill(turn);
    await max.press("Tab");
    await expect(max).not.toHaveAttribute("data-circuit-draft");
    await stopped("저장", refusedMode);
    await mode.selectOption("wrap");
    await expect(mode).toHaveValue("wrap");
    await expect(alert).toHaveCount(0);
    await savePll();
    expect(saves.at(-1).parts.TH.parameters.limitMode, "저장 요청의 한계 동작").toBe("wrap");
    expect(pllFile().parts.TH.parameters.limitMode).toBe("wrap");
  });
  expect(failures, "실패한 순서").toEqual([]);
}
