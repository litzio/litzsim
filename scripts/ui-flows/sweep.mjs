import { button, checkRunRefresh, checkTrace, cursorAverage, holdOperation, stableFields, start } from "../ui-actions.mjs";

export const feature = "파라미터 스윕 실행과 결과 열기";
export const expected = "두 저항값의 측정값이 표에 채워지고 고른 조건의 파형이 같은 전류를 보인다";
export const files = [
  "plugin/run-progress.jsx",
  "plugin/editor.jsx", "plugin/sweep.jsx", "plugin/rules.js", "plugin/value-fields.js",
  "plugin/run-progress.js", "plugin/waveform.jsx",
];

export async function runResistanceSweep(page, circuit, expect, values, from, outcome, checkLayout = false) {
  if (await button(circuit, "스윕").getAttribute("aria-pressed") !== "true") await button(circuit, "스윕").click();
  const panel = circuit.getByRole("region", { name: "스윕", exact: true });
  await button(panel, "바꿀 값").click();
  const picker = page.getByRole("dialog", { name: "바꿀 값 찾기" });
  const search = picker.getByRole("textbox", { name: "소자나 변수 검색" });
  if (checkLayout) await stableFields(picker, expect, { input: search, selector: "input" });
  await search.fill("R1");
  await picker.getByRole("button", { name: /^R1/ }).click();
  const list = panel.getByRole("textbox", { name: "쉼표로 구분한 값" });
  await list.fill(values);
  if (checkLayout) await stableFields(panel, expect, { input: list });
  await button(panel, "측정 채널").click();
  const channels = page.getByRole("dialog", { name: "측정 채널 찾기" });
  const channelSearch = channels.getByRole("textbox", { name: "채널이나 단위 검색" });
  await expect(channelSearch, "바꿀 값과 같은 검색 칸").toBeFocused();
  await channelSearch.fill("A");
  await expect(channels.getByRole("button", { name: /^VC_V/ }), "단위로 거른 채널").toBeHidden();
  await channelSearch.fill("l1");
  await channels.getByRole("button", { name: /^L1_A/ }).click();
  await expect(button(panel, "측정 채널"), "고른 채널과 단위").toHaveText(/L1_A · A/);
  await panel.getByRole("textbox", { name: "구간 시작 (ms)" }).fill(from);
  const publish = checkLayout && await holdOperation(page, "batchStatus", expect);
  await button(panel, "2개 실행").click();

  const table = panel.getByRole("table", { name: "스윕 결과" });
  const cell = (row, column) => table.locator("tbody tr[aria-selected]").nth(row - 1).getByRole("cell").nth(column);
  const finished = circuit.getByText(/^(스윕 완료|스윕 중지됨|스윕 확인 불가|스윕 중단됨|\d+개 실패)$/);
  if (publish) {
    await table.waitFor();
    await stableFields(table, expect, { selector: "th", actions: [["조건 완료", async () => {
      await publish(async () => {});
      await finished.waitFor({ timeout: 60_000 });
    }]] });
    await expect(button(panel, "설정 ⌄")).toBeEnabled();
  } else await finished.waitFor({ timeout: 60_000 });
  await expect(finished, "스윕 종료 상태").toHaveText(outcome, { timeout: 0 });
  return { panel, table, cell };
}

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const { panel, cell } = await runResistanceSweep(page, circuit, expect, "2, 4", "0.6", "스윕 완료", true);
  await expect(panel.getByText(/해석 경고/)).toHaveCount(0);
  // Columns: value, average, ripple, state, waveform. 5 V drives 2.5 A through 2 Ω and 1.25 A through 4 Ω.
  for (const [row, current] of [[1, 2.5], [2, 1.25]]) {
    await expect(cell(row, 3), `조건 ${row} 상태`).toHaveText("완료");
    const average = Number(await cell(row, 1).innerText());
    expect(average, `조건 ${row} 평균 전류`).toBeCloseTo(current, 0);
    log(`Case ${row} average ${average} A`);
  }

  await checkRunRefresh(page, work, "buck", expect, button(cell(1, 4), "열기"), cell(1, 3).getByText("정리됨"));
  await button(cell(1, 4), "열기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
  await button(wave, "커서").click();
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "2 Ω 조건의 파형" }).toBeCloseTo(2.5, 0);
  await button(cell(2, 4), "열기").click();
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "4 Ω 조건의 파형" }).toBeCloseTo(1.25, 0);
}
