import { join } from "node:path";
import { writeFile } from "node:fs/promises";
import { button, chooseFile, start, submit } from "../ui-actions.mjs";

export const feature = "되먹임 고리 안 블록의 갱신 시점 안내";
export const expected = "두 적분기 진동자와 SOGI-PLL의 적분기·PI는 고리 안의 갱신 방식을 보이고, 고리가 끊기면 열린 입력 단자를 보이고, 통과시킨 블록에는 안내가 없고, 고리로 들어오는 센서를 지우거나 비활성으로 바꾸면 단선과 비활성을 구분하고 대수 루프와 샘플링이 섞인 고리의 고침을 안내하며, 되돌리면 갱신 방식이 돌아온다";
export const files = ["plugin/properties.jsx", "plugin/rules.js"];

const FEEDBACK = "현재: 매 해석 스텝 · 되먹임 고리 안에서 예측한 뒤 한 번 수정";
const CHECK_WIRING = "따를 샘플링 시점을 확인할 수 없습니다. 신호 연결을 확인하세요.";

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  function sheet(name) {
    const circuit = page.getByRole("tabpanel", { name: new RegExp(`^${name}\\.litzsim(?:,|$)`) });
    const part = id => circuit.locator(`[data-part="${id}"]`);
    async function shows(id, text, capture) {
      await part(id).dblclick();
      await expect(page.getByText(text, { exact: true }), `${name} ${id}`).toBeVisible();
      await expect(page.getByText(text === FEEDBACK ? CHECK_WIRING : FEEDBACK, { exact: true })).toHaveCount(0);
      await page.screenshot({ path: join(evidence, capture + ".png") });
      await page.keyboard.press("Escape");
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
  await oscillator.part("Velocity").click({ button: "right" });
  await page.getByRole("menuitem", { name: /^통과/ }).click();
  await oscillator.part("Velocity").dblclick();
  await expect(page.getByText(FEEDBACK, { exact: true })).toHaveCount(0);
  await expect(page.getByText(CHECK_WIRING, { exact: true })).toHaveCount(0);
  await page.screenshot({ path: join(evidence, "oscillator-bypassed.png") });
  await page.keyboard.press("Escape");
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
  await pll.shows("V1", "갱신 시점을 알 수 없습니다. ERR.in1 단자의 연결을 확인하세요.", "pll-open-input");
  await button(pll.circuit, "되돌리기").click();
  await expect(pll.part("U")).toHaveCount(1);
  await pll.shows("V1", FEEDBACK, "pll-restored");
  await pll.part("U").click({ button: "right" });
  await page.getByRole("menuitem", { name: /^비활성/ }).click();
  await pll.shows("V1", "U 블록이 ERR.in1 단자에 신호를 보내지 않습니다. U 블록의 상태를 활성으로 바꾸세요.", "pll-disabled-sensor");

  const loop = {
    version: 33, simulation: { timeStep_s: 0.001, stopTime_s: 0.02 },
    parts: {
      R: { type: "constant", parameters: { value: 2 } },
      Error: { type: "sum", parameters: { inputs: "|+-", iconShape: "round" } },
      PI: { type: "pi", parameters: { kp: 0.025, ki: 125, initialIntegral: 0, min: 0, max: 1 } },
      I: { type: "gain", parameters: { gain: -2 } },
    },
    nets: { r: ["R.out", "Error.in1"], e: ["Error.out", "PI.in"], p: ["PI.out", "I.in"], y: ["I.out", "Error.in2"] },
    layout: { R: { x: 0, y: 0 }, Error: { x: 10, y: 0 }, PI: { x: 20, y: 0 }, I: { x: 30, y: 0 } },
  };
  async function checkLoop(from, name, text) {
    const file = join(work, name + ".litzsim");
    await writeFile(file, JSON.stringify(loop));
    await button(from.circuit, "열기…").click();
    await chooseFile(page, file);
    const current = sheet(name);
    await button(current.circuit, "전체 보기").click();
    await current.shows("PI", text, name + "-light");
    const theme = page.getByRole("button", { name: /^색상 모드/ });
    await theme.click();
    await expect(theme).toHaveAccessibleName(/다크/);
    await page.screenshot({ path: join(evidence, name + "-dark.png"), animations: "disabled" });
    await theme.click();
    return current;
  }
  const direct = await checkLoop(pll, "algebraic",
    "Error, I, PI 고리에서 지연 없이 서로의 출력을 계산합니다. 고리 안에 샘플러를 넣으세요.");
  loop.parts.I = { type: "integrator", parameters: { initialValue: 1, min: -10, max: 10 } };
  loop.parts.R = { type: "step", parameters: {
    sampleClock: { mode: "fixed", frequency_Hz: 10, phase_deg: 0 }, stepTime_s: 0.625, before: 1, after: -1,
  } };
  const mixed = await checkLoop(direct, "mixed",
    "Error, I, PI 되먹임 고리에 R 블록의 샘플링 시점을 함께 쓸 수 없습니다. 고리 안에 입력 시점에 맞춘 샘플러를 넣거나 고리와 입력의 샘플링 설정을 해제하세요.");

  for (const id of ["Error", "I"]) await mixed.part(id).click({ modifiers: ["Control"] });
  await mixed.part("I").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Loop");
  await naming.waitFor({ state: "hidden" });
  await mixed.part("X1").dblclick();
  await mixed.shows("PI",
    "이 정의만 보면 매 해석 스텝마다 되먹임 고리 안에서 예측한 뒤 한 번 수정합니다. 블록에 들어오는 입력에 따라 달라질 수 있습니다.",
    "definition");
}
