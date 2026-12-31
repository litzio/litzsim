import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "정착하지 않는 출력, 교류 전원, 느린 펄스 부하와 늦은 부하 계단, 과도한 주입 크기에서 AC 스윕";
export const expected = "출력이 정착하지 않아 멈추면 다른 분자 신호를 골라 다시 측정할 수 있다. 교류 전원 회로는 고정할 부하를 묻지 않고 그대로 측정만 준다. 25 Hz로 바뀌는 부하는 고정할 값만 고를 수 있다. 멈춘 뒤 회로 화면에 진행 표시가 남지 않는다. 측정과 겹치는 부하 계단은 부품과 시각, 종료 시각을 늘리라는 안내로 실패를 알리고 도면에서 그 부품을 찾아 준다. 주입 크기가 너무 커서 비교기가 끝없이 바뀌면 그 비교기와 주입 크기를 줄이라는 안내가 나온다";
export const files = ["plugin/response.js", "plugin/response-bode.jsx", "plugin/response-session.jsx", "plugin/ac-editor.jsx", "plugin/ac-sweep.js", "plugin/compensator.jsx"];

const wait = { timeout: 60_000 };
const example = name => JSON.parse(readFileSync(new URL(`../../examples/${name}.litzsim`, import.meta.url)));

export async function run(page, work, log, expect, evidence) {
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const drawing = await start(page, work, "새 회로…");
  const response = page.getByRole("tabpanel", { name: /^응답/ }), trust = response.locator(".litzsim-response-trust");
  const open = async (document, part) => {
    writeFileSync(join(work, "circuit.litzsim"), JSON.stringify(document));
    await drawing.locator(part).first().waitFor();
    await button(page.getByRole("tabpanel").filter({ has: drawing }), "전체 보기").click();
  };
  const sweep = async target => {
    await drawing.locator(target).first().click({ button: "right" });
    await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  };

  const status = page.locator('footer[aria-live="polite"]');
  const idle = () => expect(status).not.toContainText("AC 스윕", wait);

  // The bus voltage has not settled by the end of the circuit. Another output can be chosen without a curve.
  await open(example("pfc"), '[data-part="CS1"]');
  await sweep('[data-pin="Vset.out"]');
  await expect(response.getByRole("group", { name: "운전점이 정착하지 않아 측정하지 않음" })).toContainText("회로의 종료 시각을 늘리세요. 직접 선택에서 다른 분자 신호를 골라", wait);
  await expect(button(response, "다시 측정")).toBeDisabled();
  await response.getByRole("combobox", { name: "분자 신호" }).selectOption("Vs 감지 전압 (V)");
  await shot("0-unsettled");
  await button(response, "다시 측정").click();
  await expect(response.locator(".litzsim-response-card")).toContainText("Vs 감지 전압", wait);
  await expect(button(response, "■ 중지")).toHaveCount(0, wait);
  await idle();

  // The mains moves the operating point by itself, so there is no load to hold.
  await sweep('[data-pin="CS1.out"]');
  await expect(response.locator(".litzsim-response-site")).toContainText("CS1.out", wait);
  const card = response.getByRole("group", { name: "운전점이 20 ms 주기로 변함" });
  await expect(card).toContainText("교류 전원처럼", wait);
  await expect(response.getByText(/부하/)).toHaveCount(0);
  await idle();
  await shot("1-mains");
  await button(card, "그대로 측정").click();
  await expect(trust).toContainText("고주파 0 / ", wait);
  await button(response, "■ 중지").click();
  await expect(button(response, "다시 측정")).toBeEnabled(wait);
  await response.locator('[aria-haspopup="dialog"]').filter({ hasText: "Hz" }).click();
  const form = page.getByRole("dialog", { name: "측정 조건" });
  for (const name of ["시작 주파수", "끝 주파수"]) await form.getByRole("textbox", { name }).fill("1000");
  await button(form, "이 조건으로 측정").click();
  await expect(trust).toContainText("△ 운전점이 20 ms 주기로 변해 곡선 전체를 믿기 어려움", wait);
  await expect(response.getByText(/부하/)).toHaveCount(0);
  await button(trust, "이유").click();
  await expect(page.getByRole("dialog", { name: "믿기 어려운 이유" })).not.toContainText("부하");
  await shot("2-mains-measured");
  await page.keyboard.press("Escape");

  // The load stays at each value for longer than the measurement can follow, so it can only be held.
  const slow = example("digital-pwm-buck");
  slow.parts.LOAD.parameters.frequency_Hz = 25;
  await open(slow, '[data-part="PI_V"]');
  await sweep('[data-part="PI_V"]');
  const held = response.getByRole("group", { name: "부하가 25 Hz로 변함" });
  await expect(held).toContainText("그대로는 측정할 수 없습니다.", wait);
  await expect(button(held, "그대로 측정")).toBeDisabled();
  await idle();
  await shot("5-slow-load");
  await button(held, "5 Ω").click();
  await expect(trust).toContainText("고주파 0 / ", wait);
  await expect(response.getByRole("group", { name: "고정할 부하" }).getByRole("button", { name: "그대로" })).toBeDisabled();
  await button(response, "■ 중지").click();
  await expect(button(response, "다시 측정")).toBeEnabled(wait);
  await expect(response.getByRole("group", { name: "고정할 부하" }).getByRole("button", { name: "그대로" })).toBeDisabled();
  await idle();
  await shot("6-slow-load-held");

  // A load step planned after the end of the circuit falls into the measurement.
  const late = example("buck-dual-loop");
  late.simulation.stopTime_s = 0.04;
  late.parts.LOAD.parameters.stepTime_s = 0.05;
  await open(late, '[data-part="PI_V"]');
  await sweep('[data-part="PI_V"]');
  const alert = response.getByRole("alert");
  await expect(alert).toContainText("LOAD의 값이 50 ms부터 바뀌어 측정과 겹칩니다. 바뀐 뒤 정착할 때까지 회로의 종료 시각을 늘리고 다시 측정하세요.", wait);
  await shot("3-late-step");
  await button(alert, "LOAD 보기").click();
  await expect(drawing.locator(`[data-part="LOAD"][data-selected="true"]`)).toHaveCount(1);
  await shot("4-late-step-part");

  // The same circuit measures with the automatic size. A command far beyond the ripple makes the comparator chase itself.
  const chaser = JSON.parse(readFileSync(new URL("../../tests/fixtures/comparator-chatter.litzsim", import.meta.url)));
  chaser.parts.REF = { type: "carrier", parameters: { frequency_Hz: 100_000, phase_deg: 0, amplitude_pp: 10, offset: 5, waveform: 1 } };
  chaser.simulation = { ...chaser.simulation, timeStep_s: 1e-7, stopTime_s: 0.002 };
  await open(chaser, '[data-part="CMP"]');
  await sweep('[data-pin="REF.out"]');
  await expect(trust).toContainText("완료 · 측정점 21개", wait);
  await response.locator('[aria-haspopup="dialog"]').filter({ hasText: "Hz" }).click();
  await form.getByRole("textbox", { name: "주입 크기" }).fill("20");
  await button(form, "이 조건으로 측정").click();
  await expect(alert).toContainText("비교기 CMP가 해석 간격 하나에서 5,000번 넘게 바뀌어 측정을 멈췄습니다. 주입 크기를 크게 설정했다면 줄이세요.", wait);
  await shot("7-chatter");
  await button(alert, "CMP 보기").click();
  await expect(drawing.locator('[data-part="CMP"][data-selected="true"]')).toHaveCount(1);
}
