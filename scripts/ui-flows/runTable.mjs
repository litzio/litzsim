import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, openRuns, runAgain, runPicker, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "실행 표에서 바꾼 값 비교·이름 붙이기·지난 실행 고르기";
export const expected = "앞 실행과 지금 회로 기준의 바꾼 값이 맞고, 저장하지 않은 변경·새 창·닫힌 편집 탭에서도 기준이 틀리지 않으며, 키보드로 고르고 이름이 남는다";
export const files = ["plugin/run-table.jsx", "plugin/run-changes.js", "plugin/waveform.jsx", "plugin/host.mjs"];

export async function run(page, work, log, expect, evidence) {
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim/ });
  const waveName = "파형 · buck-dual-loop.litzsim";
  const wave = page.getByRole("tabpanel", { name: waveName });
  const file = join(work, "buck-dual-loop.litzsim");
  const shot = async (name, target = page) => {
    await target.waitForTimeout(300);
    await target.screenshot({ path: join(evidence, name + ".png") });
  };
  // The lines of the changes column, newest run first.
  const lines = table => table.locator("[data-run-id]").evaluateAll(rows =>
    rows.map(row => [...row.cells[2].children].map(line => line.textContent)));
  const changes = async (table, wanted, message) => {
    await expect.poll(() => lines(table), { message }).toEqual(wanted);
    log(`${message}: ${JSON.stringify(wanted)}`);
  };
  const base = (scope, name) => button(scope.getByRole("group", { name: "바꾼 값 비교 기준" }), name).click();
  const close = async table => {
    await table.page().keyboard.press("Escape");
    await table.waitFor({ state: "hidden" });
  };
  // The variable view edits the row picked in its list.
  const enterVariable = async (name, value) => {
    await circuit.locator(`[data-variable-row="${name}"]`).click();
    await submit(circuit.getByRole("textbox", { name: name + " 수식 또는 값" }), value);
  };
  const save = async () => {
    await button(circuit, "저장").click();
    await expect(button(circuit, "저장")).toBeEnabled();
  };

  await page.setViewportSize({ width: 1920, height: 1080 });
  await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  await button(circuit, "변수").click();
  await enterVariable("Imax", "8");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await runPicker(wave).waitFor();
  for (const value of ["10", "12"]) {
    await enterVariable("Imax", value);
    await runAgain(circuit, wave);
  }
  await circuit.locator('[data-part="L1"]').first().click({ force: true });
  await circuit.getByRole("application").press("Enter");
  await submit(page.getByRole("textbox", { name: /^인덕턴스/ }).first(), "150u");
  await enterVariable("Imin", "0.5");
  await runAgain(circuit, wave);
  await runAgain(circuit, wave);
  await expect(runPicker(wave)).toHaveText(/바뀐 것 없음/);

  let table = await openRuns(wave);
  const both = ["Imin 250m → 500m", "L1 인덕턴스 100 µH → 150 µH"];
  await changes(table, [["바뀐 것 없음"], both, ["Imax 10 → 12"], ["Imax 8 → 10"], ["첫 실행"]], "앞 실행 기준");
  await expect(table.getByText("현재 회로", { exact: true })).toHaveCount(2);
  await shot("previous-1920");
  await base(page, "지금 회로");
  await expect(page.getByText("편집 중인 회로와 비교", { exact: true })).toBeVisible();
  const same = ["지금 회로와 같음"];
  await changes(table, [same, same, both, ["Imax 10 → 12", ...both], ["Imax 8 → 12", ...both]], "지금 회로 기준");
  await shot("current-1920");

  // Names: Enter saves, Escape first drops the draft and then closes the table.
  const ids = await table.locator("[data-run-id]").evaluateAll(rows => rows.map(row => row.dataset.runId));
  const name = table.locator(`[data-run-id="${ids[3]}"]`).getByRole("textbox");
  await name.fill("Imax 10 기준");
  await shot("name-1920");
  await name.press("Enter");
  const label = join(work, "runs", "buck-dual-loop", ids[3], "label.json");
  await expect.poll(() => existsSync(label) && JSON.parse(readFileSync(label, "utf8")).name, { message: "저장한 이름" }).toBe("Imax 10 기준");
  await name.fill("버릴 이름");
  await name.press("Escape");
  await expect(name).toHaveValue("Imax 10 기준");
  await close(table);
  await expect(runPicker(wave), "닫은 뒤 초점").toBeFocused();

  // Keyboard only: from the newest run down to the second one.
  await page.keyboard.press("Enter");
  await table.waitFor();
  const row = index => table.locator(`[data-run-id="${ids[index]}"]`);
  await expect(row(0), "연 뒤 초점").toBeFocused();
  for (let index = 1; index <= 3; index++) {
    await page.keyboard.press("ArrowDown");
    await expect(row(index)).toBeFocused();
  }
  await page.keyboard.press("Enter");
  await table.waitFor({ state: "hidden" });
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", ids[3]);
  await expect(runPicker(wave)).toHaveText(/Imax 10 기준/);
  await expect(runPicker(wave)).toBeFocused();
  await expect(wave.getByText(/^이전 결과/).first()).toBeVisible();

  // A name does not pin. Deleting a run tells the next one that its base is gone.
  await button(wave, "파형 도구").click();
  await button(page, "고정").click();
  await button(page, "고정 해제").waitFor();
  await page.keyboard.press("Escape");
  await openRuns(wave);
  await expect(table.getByText("고정", { exact: true })).toHaveCount(1);
  await expect(row(3).getByText("고정", { exact: true })).toBeVisible();
  await row(4).getByRole("gridcell").first().click();
  await button(wave, "파형 도구").click();
  await button(page, "실행 삭제").click();
  await button(page.getByRole("alertdialog").or(page.getByRole("dialog")), "삭제").click();
  await openRuns(wave);
  await changes(table, [["바뀐 것 없음"], both, ["Imax 10 → 12"], ["앞 실행 기록 없음 (정리 또는 삭제됨)"]], "첫 실행 삭제 뒤");
  await close(table);

  // Wiring and a part, by another program: the editor reads the saved file again.
  await save();
  const copy = JSON.parse(readFileSync(file, "utf8"));
  copy.parts.R2 = { type: "resistor", parameters: { resistance_ohm: 100 } };
  copy.parts.PI_V.parameters.max = "inf";
  copy.nets.output.push("R2.p");
  copy.nets.ground.push("R2.n");
  copy.layout.R2 = { x: 40, y: 5 };
  delete copy.routes.output;
  delete copy.routes.ground;
  writeFileSync(file, JSON.stringify(copy, null, 2));
  await circuit.locator('[data-part="R2"]').first().waitFor();
  await runAgain(circuit, wave);

  await button(circuit, "스윕").click();
  const panel = circuit.getByRole("region", { name: "스윕", exact: true });
  await button(panel, "바꿀 값").click();
  const picker = page.getByRole("dialog", { name: "바꿀 값 찾기" });
  await picker.getByRole("textbox", { name: "소자나 변수 검색" }).fill("Imax");
  await picker.getByRole("button", { name: /Imax/ }).click();
  await panel.getByRole("textbox", { name: "쉼표로 구분한 값" }).fill("6, 9");
  if (!/C1_V/.test(await button(panel, "측정 채널").innerText())) {
    await button(panel, "측정 채널").click();
    const channels = page.getByRole("dialog", { name: "측정 채널 찾기" });
    await channels.getByRole("textbox", { name: "채널이나 단위 검색" }).fill("C1");
    await channels.getByRole("button", { name: /^C1_V/ }).click();
  }
  await button(panel, "2개 실행").click();
  await circuit.getByText("스윕 완료", { exact: true }).waitFor({ timeout: 90_000 });
  const results = panel.getByRole("table", { name: "스윕 결과" });
  await button(results.getByRole("row").nth(1).getByRole("cell").nth(-1), "열기").click();
  await expect(runPicker(wave)).toHaveText(/스윕 Imax = 6/);
  table = await openRuns(wave);
  await expect(table.locator("[data-run-id]")).toHaveCount(7);
  // The two sweep runs can start in the same millisecond.
  const [sixth, seventh, wired] = await lines(table);
  expect([sixth, seventh].sort(), "스윕").toEqual([["스윕 Imax = 6"], ["스윕 Imax = 9"]]);
  expect(wired, "한계·소자·배선").toEqual(["PI_V 상한 Imax → inf", "R2 추가", "배선 변경"]);
  await shot("wiring-sweep-1920");
  await page.setViewportSize({ width: 1366, height: 768 });
  await shot("previous-1366");
  await base(page, "지금 회로");
  await expect(table.getByText("스윕 Imax = 6")).toBeVisible();
  await expect(table.getByText("Imax 6 → 12", { exact: true })).toBeVisible();
  await shot("current-1366");
  await close(table);
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  await theme.click();
  await expect(theme).toHaveAccessibleName(/다크/);
  table = await openRuns(wave);
  await shot("dark-1366");
  await close(table);
  for (let i = 0; i < 3 && !/라이트/.test(await theme.getAttribute("aria-label")); i++) await theme.click();
  await page.setViewportSize({ width: 1920, height: 1080 });

  // An unsaved edit is the base while the editor is open, here and in another window.
  await button(circuit, "변수").click();
  await enterVariable("Imax", "14");
  table = await openRuns(wave);
  await base(page, "지금 회로");
  await expect(table.getByText("Imax 6 → 14", { exact: true }), "저장하지 않은 값").toBeVisible();
  await close(table);
  await enterVariable("Imax", "15");

  await page.getByRole("tab", { name: waveName, exact: true }).click({ button: "right" });
  const opened = page.waitForEvent("popup");
  await page.getByRole("menuitem", { name: "새 창으로 옮기기" }).click();
  const popup = await opened;
  popup.setDefaultTimeout(10000);
  await expect(runPicker(popup)).toHaveText(/스윕 Imax = 6/);
  table = await openRuns(popup.locator("body"));
  await base(popup, "지금 회로");
  await expect(popup.getByText("편집 중인 회로와 비교", { exact: true })).toBeVisible();
  await expect(table.getByText("Imax 6 → 15", { exact: true }), "새 창에서 저장하지 않은 값").toBeVisible();
  await popup.setViewportSize({ width: 720, height: 600 });
  await shot("narrow-720", popup);

  // Without the editor, only the saved circuit (Imax 12) is left to compare with.
  await button(page, "buck-dual-loop.litzsim 닫기").click();
  await button(page.getByRole("dialog"), "저장 안 함").click();
  await expect(popup.getByText("저장된 회로와 비교", { exact: true })).toBeVisible({ timeout: 15000 });
  await expect(table.getByText("Imax 6 → 12", { exact: true }), "편집 탭을 닫은 뒤").toBeVisible();
  await expect(table.getByText(/→ 15$/)).toHaveCount(0);
}
