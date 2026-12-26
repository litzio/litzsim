import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "되먹임 고리 안 블록의 갱신 시점 안내";
export const expected = "두 적분기 진동자와 SOGI-PLL의 적분기·PI는 고리 안의 갱신 방식을 보이고, 고리가 끊기면 열린 입력 단자를 보이고, 통과시킨 블록에는 안내가 없고, 고리로 들어오는 센서를 지우거나 비활성으로 바꾸면 신호 연결을 확인하라고 안내하며, 되돌리면 갱신 방식이 돌아온다";
export const files = ["plugin/properties.jsx", "plugin/rules.js"];

const FEEDBACK = "현재: 매 해석 스텝 · 되먹임 고리 안에서 예측한 뒤 한 번 수정";
const CHECK_WIRING = "따를 샘플링 시점을 확인할 수 없습니다. 신호 연결을 확인하세요.";

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  function sheet(name) {
    const circuit = page.getByRole("tabpanel", { name: new RegExp(`^${name}\\.litzsim(?:,|$)`) });
    const part = id => circuit.locator(`[data-part="${id}"]`);
    async function shows(id, text, capture) {
      await part(id).click();
      await expect(circuit.getByText(text, { exact: true }), `${name} ${id}`).toBeVisible();
      await expect(circuit.getByText(text === FEEDBACK ? CHECK_WIRING : FEEDBACK, { exact: true })).toHaveCount(0);
      await page.screenshot({ path: join(evidence, capture + ".png") });
    }
    return { circuit, part, shows };
  }

  await start(page, work, "두 적분기로 만든 조화 진동자 사본 만들기");
  const oscillator = sheet("integrator-oscillator");
  await button(oscillator.circuit, "전체 보기").click();
  await oscillator.shows("Velocity", FEEDBACK, "oscillator-velocity");
  await oscillator.shows("Position", FEEDBACK, "oscillator-position");

  await oscillator.part("Acceleration").click();
  await page.keyboard.press("Delete");
  await expect(oscillator.part("Acceleration")).toHaveCount(0);
  await oscillator.shows("Velocity", "갱신 시점을 알 수 없습니다. Velocity.in 단자의 연결을 확인하세요.", "oscillator-open");
  await button(oscillator.circuit, "되돌리기").click();
  await oscillator.shows("Velocity", FEEDBACK, "oscillator-restored");

  // A bypassed integrator is not in the run. The other one still holds the loop.
  await oscillator.part("Velocity").click();
  await oscillator.circuit.getByRole("combobox", { name: "상태", exact: true }).selectOption("bypassed");
  await expect(oscillator.circuit.getByText(FEEDBACK, { exact: true })).toHaveCount(0);
  await expect(oscillator.circuit.getByText(CHECK_WIRING, { exact: true })).toHaveCount(0);
  await page.screenshot({ path: join(evidence, "oscillator-bypassed.png") });
  await oscillator.shows("Position", FEEDBACK, "oscillator-other");

  await button(oscillator.circuit, "예제…").click();
  await button(page, "단상 SOGI-PLL의 위상 추적 사본 만들기").click();
  await button(page.getByRole("dialog"), "만들기").click();
  const pll = sheet("sogi-pll");
  await button(pll.circuit, "전체 보기").click();
  await pll.shows("V1", FEEDBACK, "pll-integrator");
  await pll.shows("PIB", FEEDBACK, "pll-pi");
  // Without the sensor the loop's error block has an open input.
  await pll.part("U").click();
  await page.keyboard.press("Delete");
  await expect(pll.part("U")).toHaveCount(0);
  await pll.shows("V1", CHECK_WIRING, "pll-open-input");
  await button(pll.circuit, "되돌리기").click();
  await expect(pll.part("U")).toHaveCount(1);
  await pll.shows("V1", FEEDBACK, "pll-restored");
  await pll.part("U").click();
  await pll.circuit.getByRole("combobox", { name: "상태", exact: true }).selectOption("disabled");
  await pll.shows("V1", CHECK_WIRING, "pll-disabled-sensor");
}
