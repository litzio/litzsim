import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkTrace, runAgain, runPicker, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "NMOS 바디 다이오드 순방향 전압";
export const expected = "속성에서 숫자와 변수를 받아 저장하고, 음수는 거절해 저장을 막으며, 입력 중 저장·되돌리기·선택 변경·실행 뒤에도 값이 맞고, 데드타임의 스위치 전압이 파형에 보이며, 0으로 돌아가면 파일에 남지 않는다";
export const files = ["plugin/parts.js", "plugin/properties.jsx", "plugin/value-fields.js", "plugin/part-help.js"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  const canvas = await start(page, work, "동기 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^synchronous-buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const panel = page.locator("[data-edit-fields]");
  const drop = panel.locator('[data-parameter="bodyDiodeForwardVoltage_V"]');
  const undo = button(circuit, "되돌리기");
  const key = "bodyDiodeForwardVoltage_V";
  const stored = () => JSON.parse(readFileSync(join(work, "synchronous-buck.litzsim"), "utf8")).parts.Q2.parameters;
  const shot = name => page.screenshot({ path: join(evidence, `${name}.png`) });

  await part("Q2").dblclick();
  await expect(panel.getByText("바디 다이오드 순방향 전압")).toBeVisible();
  await expect(drop).toHaveValue("0");
  await submit(drop, "0.7");
  await part("Q2").dblclick();
  await expect(drop).not.toHaveAttribute("data-circuit-draft");
  await shot("value");
  log("ok value");

  // A negative voltage is refused and stops a save.
  await submit(drop, "-0.7");
  await expect(drop).toHaveAttribute("aria-invalid", "true");
  await button(circuit, "저장").click();
  await expect(circuit.locator("[data-run-blocked]")).toContainText("저장 안 함");
  await shot("refused");
  await drop.press("Escape");
  await expect(panel.getByRole("alert")).toHaveCount(0);
  log("ok refused");

  // Leaving the field with a new value applies it before the action that took the focus.
  await part("Q2").dblclick();
  await drop.fill("0.8");
  await button(circuit, "저장").click();
  await expect.poll(() => stored()[key], { message: "저장한 순방향 전압" }).toBe(0.8);
  await part("Q2").dblclick();
  await drop.fill("0.9");
  await undo.click();
  await part("Q2").dblclick();
  await expect(drop).toHaveValue(/^900 ?m|^0\.9$/);
  await undo.click();
  await part("Q2").dblclick();
  await expect(drop).toHaveValue(/^800 ?m|^0\.8$/);
  await drop.fill("2*duty");
  await part("L1").click();
  await expect(drop).toHaveCount(0);
  await part("Q2").dblclick();
  await expect(drop).toHaveValue("2*duty");
  await button(circuit, "저장").click();
  await expect.poll(() => stored()[key], { message: "저장한 수식" }).toBe("2*duty");
  await shot("formula");
  log("ok drafts");

  await part("Q2").dblclick();
  await drop.fill("0.7");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await part("Q2").dblclick();
  await expect(drop).toHaveValue(/^700 ?m|^0\.7$/);
  await shot("run");
  await part("Q2").click({ button: "right" });
  await page.getByRole("menuitem", { name: "도움말" }).click();
  await expect(page.locator("[data-part-help]")).toHaveAttribute("data-part-help", "nmos");
  await shot("help");
  await page.keyboard.press("Escape");

  // Zero is the default, so the file has no value again.
  await part("Q2").dblclick();
  await submit(drop, "0");
  await button(circuit, "저장").click();
  await expect.poll(() => key in stored(), { message: "기본값은 저장하지 않음" }).toBe(false);

  // The recorded switch voltage of a run with the drop reaches the waveform.
  await part("Q2").dblclick();
  await submit(drop, "0.7");
  await button(circuit, "측정 신호").click();
  const voltage = circuit.getByRole("group", { name: "Q2 기록" }).getByRole("checkbox", { name: "전압" });
  await voltage.click();
  await expect(voltage).toBeChecked();
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · synchronous-buck.litzsim" });
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", /./);
  await runAgain(circuit, wave);
  return checkTrace(page, wave, log, "Q2_V");
}
