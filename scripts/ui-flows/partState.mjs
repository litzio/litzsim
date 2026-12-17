import { button, checkTrace, cursorAverage, runAgain, start, waitForRun } from "../ui-actions.mjs";

export const feature = "소자 비활성·통과와 활성 복원";
export const expected = "비활성한 부하에는 전류가 흐르지 않고 인덕터를 통과하면 출력이 입력 전압 가까이 오른다";
export const files = [
  "plugin/editor.jsx", "plugin/rules.js", "plugin/schematic.jsx", "plugin/properties.jsx",
];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const faded = canvas.locator("g[opacity]");
  const state = circuit.getByRole("combobox", { name: "상태" });
  const choose = async (id, action) => {
    await button(circuit, "전체 보기").click();
    await canvas.locator(`[data-part="${id}"]`).click({ button: "right" });
    await page.getByRole("menuitem", { name: action }).click();
  };

  await choose("R1", /^비활성/);
  await expect(state, "R1 속성의 상태").toHaveValue("disabled");
  await expect(faded, "흐리게 그린 R1").toHaveCount(1);
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
  log(await checkTrace(page, wave, log, "VC_V"));
  await button(wave, "커서").click();
  // The 2 Ω load draws 2.5 A while active.
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "부하를 비활성한 평균 전류" }).toBeCloseTo(0, 0);

  await choose("R1", /^활성으로 되돌리기/);
  await expect(state).toHaveValue("active");
  await expect(faded, "다시 진하게 그린 R1").toHaveCount(0);
  await choose("L1", "통과");
  await expect(state, "L1 속성의 상태").toHaveValue("bypassed");
  await expect(canvas.locator('[data-bypass-line="L1"]'), "L1 통과선").toHaveCount(1);
  await runAgain(circuit, wave);
  // Filtering at 41.7% duty gives 5 V. Without L1 the capacitor charges to 12 V each
  // period and the restored load discharges it by up to 1.5 V.
  await expect.poll(() => cursorAverage(wave, "VC_V"), { message: "인덕터를 통과한 출력 전압" }).toBeCloseTo(11.3, 0);
}
