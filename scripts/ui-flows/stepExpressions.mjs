import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkTrace, holdOperation, start, submit } from "../ui-actions.mjs";

export const feature = "변수로 해석 간격과 저장 간격 정하기";
export const expected = "입력과 변수 변경에 따라 계산값이 바뀌고 저장·재열기와 되돌리기로 원문이 복원되며 오류는 실행을 막고 스윕은 점별 간격을 표시한다";
export const files = [
  "plugin/properties.jsx", "plugin/editor.jsx", "plugin/parts.js", "plugin/rules.js",
  "plugin/variable-panel.jsx", "plugin/sweep.jsx", "plugin/waveform.jsx",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const properties = circuit.locator('[data-panel="properties"]');
  const time = properties.locator('[data-parameter="timeStep_s"]');
  const output = properties.locator('[data-parameter="outputStep_s"]');
  const source = " 1 / (100 * fsw) ";
  const firstRecord = "1/(20*fsw)";
  const record = "1 / (20 * fsw)";
  const result = text => properties.getByText("계산 결과 " + text, { exact: true });
  const saved = () => JSON.parse(readFileSync(join(work, "buck.litzsim"), "utf8")).simulation;
  const shot = (panel, name) => panel.screenshot({ path: join(evidence, name + ".png") });
  const commit = async (field, value) => {
    await submit(field, value);
    await expect(field).not.toHaveAttribute("data-circuit-draft");
  };
  await expect(time).toHaveValue("50n");
  await expect(properties.getByText(/계산 결과/)).toHaveCount(0);
  await time.fill(source);
  await expect(result("100n s")).toBeVisible();
  await time.press("Enter");
  await expect(time).not.toHaveAttribute("data-circuit-draft");
  const held = await holdOperation(page, "apply", expect);
  await submit(output, firstRecord);
  await held(() => button(circuit, "저장").click());
  await expect.poll(saved).toMatchObject({ timeStep_s: source, outputStep_s: firstRecord });
  await expect(result("500n s · 해석 5회마다")).toBeVisible();

  await button(circuit, "변수").click();
  const variables = circuit.locator('[data-left-view="variables"]');
  await variables.locator('[data-variable-row="fsw"]').click();
  await submit(variables.getByRole("textbox", { name: "fsw 수식 또는 값" }), "62500");
  await expect(result("160n s")).toBeVisible();
  await expect(result("800n s · 해석 5회마다")).toBeVisible();
  await variables.getByRole("button", { name: /^사용처 / }).click();
  for (const label of ["해석 간격", "저장 간격"]) await expect(variables.getByText("해석 설정 · " + label)).toBeVisible();
  await button(circuit, "저장").click();
  await expect.poll(() => JSON.parse(readFileSync(join(work, "buck.litzsim"), "utf8")).variables.fsw).toBe(62500);
  const closing = await holdOperation(page, "apply", expect);
  await submit(output, record);
  await closing(async () => {
    await button(page, "buck.litzsim 닫기").click();
    await button(page.getByRole("dialog"), "저장").click();
  });
  await expect(circuit).toHaveCount(0);
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await expect(time).toHaveValue(source);
  await expect(output).toHaveValue(record);
  await expect(result("800n s · 해석 5회마다")).toBeVisible();
  // Editing only the outer spaces must keep the same result. Undo restores the exact saved source.
  await commit(time, source.trim());
  await expect(time).toHaveValue(source.trim());
  await expect(result("160n s")).toBeVisible();
  await shot(properties, "settings-light");
  await button(page, "색상 모드: 라이트").click();
  await expect(button(page, "색상 모드: 다크")).toBeVisible();
  await expect(properties.getByRole("combobox", { name: "적분법" })).toBeEnabled();
  await shot(properties, "settings-dark");
  log("Saved and reopened both sources");

  let starts = 0;
  page.on("request", request => {
    if (request.url().includes("/api/plugins") && request.postDataJSON()?.operation?.endsWith(".start")) starts++;
  });
  const reject = await holdOperation(page, "apply", expect);
  await submit(output, "1/(21*fsw)");
  await reject(() => button(circuit, "실행").click());
  await expect(circuit.locator("[data-run-blocked]")).toContainText("실행 안 함");
  await expect(output).toHaveAttribute("aria-invalid", "true");
  await expect(result("800n s · 해석 5회마다")).toHaveCount(0);
  expect(starts).toBe(0);
  await shot(properties, "invalid-grid");
  await output.press("Escape");
  await expect(output).toHaveValue(record);
  await button(circuit, "되돌리기").click();
  await expect(time).toHaveValue(source);
  await submit(time, "missing");
  await expect(time).toHaveAttribute("aria-invalid", "true");
  await expect(result("160n s")).toHaveCount(0);
  await time.press("Escape");
  await commit(output, "");
  await commit(time, "1/(16*fsw)");
  const convert = button(circuit, "숫자로 바꿔 적용");
  await expect(convert).toBeVisible();
  await shot(properties, "recommendation");
  await convert.click();
  await expect(time).toHaveValue("800n");
  await button(circuit, "되돌리기").click();
  await expect(time).toHaveValue("1/(16*fsw)");
  await button(circuit, "되돌리기").click();
  await expect(time).toHaveValue(source);
  const undoing = await holdOperation(page, "apply", expect);
  await submit(time, "1/(200*fsw)");
  const undo = button(circuit, "되돌리기");
  await undoing(() => expect(undo).toBeDisabled());
  await expect(time).toHaveValue("1/(200*fsw)");
  await undo.click();
  await expect(time).toHaveValue(source);
  const selecting = await holdOperation(page, "apply", expect);
  await submit(output, "800n");
  await selecting(() => canvas.locator('[data-part="R1"]').click());
  await expect(time).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(output).toHaveValue("800n");

  await button(circuit, "스윕").click();
  const panel = circuit.getByRole("region", { name: "스윕", exact: true });
  await button(panel, "바꿀 값").click();
  const picker = page.getByRole("dialog", { name: "바꿀 값 찾기" });
  await picker.getByRole("textbox", { name: "소자나 변수 검색" }).fill("fsw");
  await picker.getByRole("button", { name: /fsw/ }).click();
  const values = panel.getByRole("textbox", { name: "쉼표로 구분한 값" });
  await values.fill("62500, 60000");
  await button(panel, "2개 실행").click();
  await expect(panel.getByRole("alert")).toContainText(/조건 2 .*저장 간격/);
  await commit(output, record);
  await values.fill("62500, 100000");
  await button(panel, "넓게 보기").click();
  await button(panel, "2개 실행").click();
  await circuit.getByText("스윕 완료", { exact: true }).waitFor({ timeout: 60_000 });
  const table = panel.getByRole("table", { name: "스윕 결과" });
  await expect(table).toContainText("해석 160n s · 저장 800n s");
  await expect(table).toContainText("해석 100n s · 저장 500n s");
  await shot(panel, "sweep");
  await table.getByRole("button", { name: "열기" }).first().click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  await expect(wave.locator("footer")).toContainText("요청 160 ns (1 / (100 * fsw)) / 적용 160 ns");
  log(await checkTrace(page, wave, log, "L1_A"));
  await shot(wave, "waveform");
}
