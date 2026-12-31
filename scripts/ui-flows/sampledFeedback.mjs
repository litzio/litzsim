import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "고정 시점의 전류 표본과 보상기 조정";
export const expected = "표본 리플을 보정한 직접 입력에는 안내가 없고, 보정하지 못하는 목표 계산에만 예상 값 옆에 이유가 나온다";
export const files = ["plugin/compensator.jsx", "plugin/response-compensator.jsx", "plugin/response-bode.jsx", "plugin/response.js"];

export async function run(page, work, log, expect) {
  const drawing = await start(page, work, "새 회로…");
  const doc = JSON.parse(readFileSync(new URL("../../examples/buck-ac-sweep.litzsim", import.meta.url)));
  delete doc.routes;
  const { parts, nets } = doc;
  parts.VS.type = "currentSensor";
  for (const id of ["C1", "R1", "VC"]) doc.layout[id].x += 5;
  doc.layout.VS = { x: 21, y: 2, mirror: "vertical" };
  doc.layout.Tag_vout_1 = { x: 22, y: 4 };
  for (const id of ["Tag_vout_1", "Tag_vout_2"]) parts[id].parameters.text = "iL";
  nets.sense = ["L1.n", "VS.p"];
  nets.output = ["VS.n", "C1.p", "R1.p", "VC.p"];
  nets.ground = nets.ground.filter(pin => pin !== "VS.n");
  parts.R1.parameters.resistance_ohm = 5;
  parts.REF.parameters.value = 0.5;
  parts.ZOH_V.parameters.soc.position = 0.4;
  Object.assign(parts.PI.parameters, { kp: 0.2, ki: 900 });
  writeFileSync(join(work, "circuit.litzsim"), JSON.stringify(doc));
  await drawing.locator('[data-part="PI"]').waitFor();
  await button(page, "전체 보기").click();
  await drawing.locator('[data-part="PI"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  await expect(page.getByText(/배선 실패/)).toHaveCount(0);
  const response = page.getByRole("tabpanel", { name: /^응답/ });
  await expect(button(response, "다시 측정")).toBeEnabled({ timeout: 60_000 });
  const kp = response.getByRole("textbox", { name: "Kp" });
  await kp.fill("0.78");
  await expect(button(response, "적용하고 다시 측정")).toBeEnabled();
  await expect(response.locator('[data-metric="위상 여유"]')).toContainText("예상");
  const note = response.getByRole("note");
  await expect(note, "보정한 직접 입력").toHaveCount(0);
  await button(response, "목표로 구하기").click();
  await response.getByRole("textbox", { name: "목표 교차" }).fill("600");
  await response.getByRole("textbox", { name: "목표 위상 여유" }).fill("45");
  await expect(note).toContainText("목표로 구하기는 보정하지 않습니다");
  log(await note.innerText());
}
