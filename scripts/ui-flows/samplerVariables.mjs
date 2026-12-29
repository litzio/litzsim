import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "샘플러의 고정 주파수와 위상에 변수와 수식 쓰기";
export const expected = "수식과 계산한 값이 함께 보이고, 적용을 기다리는 중의 다음 값과 저장이 남으며, 범위 밖 값은 거절되고, 변수 하나로 PWM과 표본이 함께 바뀐다";
export const files = ["plugin/properties.jsx", "plugin/value-fields.js"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-ac-sweep\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const field = name => page.locator(`[data-parameter="${name}"]`);
  const result = text => page.getByTitle(text, { exact: true });
  const soc = () => JSON.parse(readFileSync(join(work, "buck-ac-sweep.litzsim"), "utf8")).parts.ZOH_V.parameters.soc;
  const save = button(circuit, "저장");

  await page.setViewportSize({ width: 1920, height: 1080 });
  await part("ZOH_V").dblclick();
  await page.getByRole("combobox", { name: "샘플링 시점" }).selectOption("fixed");
  await expect(field("frequency_Hz")).toHaveValue("100k");

  // The preview evaluates a draft before it is applied.
  await field("frequency_Hz").fill("2*fsw");
  await expect(result("계산 결과 20k Hz"), "적용 전 미리보기").toBeVisible();

  // The phase and the save follow while the frequency is still being applied.
  const held = await holdOperation(page, "apply", expect);
  await submit(field("frequency_Hz"), "fsw");
  await held(async () => {
    await submit(field("phase_deg"), "360/4");
    await save.click();
  });
  await expect.poll(soc, { message: "이어서 넣은 주파수와 위상" }).toEqual({ mode: "fixed", frequency_Hz: "fsw", phase_deg: "360/4" });
  await part("ZOH_V").dblclick();
  await expect(result("계산 결과 10k Hz")).toBeVisible();
  await expect(result("계산 결과 90")).toBeVisible();

  // A refused value stays in its field and stops a run.
  await submit(field("phase_deg"), "360");
  await expect(field("phase_deg")).toHaveAttribute("aria-invalid", "true");
  await expect(page.getByRole("alert").filter({ hasText: "위상은 0° 이상 360° 미만이어야 합니다." }).first(), "거절 이유").toBeVisible();
  await button(circuit, "실행").click();
  await expect(circuit.locator("[data-run-blocked]"), "거절된 값으로는 실행하지 않음").toContainText("실행 안 함");
  await field("phase_deg").press("Escape");
  await part("ZOH_V").dblclick();
  await expect(field("phase_deg")).toHaveValue("360/4");
  await submit(field("frequency_Hz"), "missing");
  await expect(field("frequency_Hz")).toHaveAttribute("aria-invalid", "true");
  await field("frequency_Hz").press("Escape");
  expect(soc()).toEqual({ mode: "fixed", frequency_Hz: "fsw", phase_deg: "360/4" });

  await part("PI").dblclick();
  await expect(page.getByText("현재: 고정 10 kHz · 위상 90°"), "PI가 따르는 시점").toBeVisible();

  // One variable changes the PWM and the sampler.
  await button(circuit, "변수").click();
  const panel = circuit.locator("[data-left-view='variables']");
  await panel.locator('[data-variable-row="fsw"]').click();
  await submit(panel.getByRole("textbox", { name: "fsw 수식 또는 값", exact: true }), "20kHz");
  await part("PI").dblclick();
  await expect(page.getByText("현재: 고정 20 kHz · 위상 90°"), "변수를 바꾼 뒤의 시점").toBeVisible();
  await part("ZOH_V").dblclick();
  await expect(result("계산 결과 20k Hz")).toBeVisible();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await circuit.screenshot({ path: join(evidence, "sampler-fields.png") });
}
