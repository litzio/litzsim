import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "출력 충돌과 게이트 입력, 저항 없는 고리 안내";
export const expected = "배선 거절과 실행 실패 알림에 고칠 단자나 소자와 해결 방법이 한국어로 나온다";
export const files = ["plugin/editor.jsx", "plugin/rules.js"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const file = join(work, "buck.litzsim");
  const buck = JSON.parse(readFileSync(file, "utf8"));
  buck.parts.K = { type: "constant", parameters: { value: 1 } };
  buck.layout.K = { x: 4, y: 8 };
  buck.parts.V2 = { type: "dc", parameters: { voltage_V: 8 } };
  buck.layout.V2 = { x: -4, y: 4 };
  writeFileSync(file, JSON.stringify(buck));
  const pin = id => canvas.locator(`[data-pin="${id}"]`);
  await pin("V2.p").waitFor();
  await button(circuit, "전체 보기").click();

  async function connect(a, b) {
    await pin(a).click();
    await pin(b).click();
  }
  async function notice(name, text) {
    const card = page.getByRole("listitem").filter({ hasText: text });
    await expect(card).toBeVisible();
    await page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
    await button(card, "알림 닫기").click();
    await expect(card).toHaveCount(0);
  }
  const execute = button(circuit, "실행");
  await connect("K.out", "PWM.out");
  await notice("outputs", /K\.out, PWM\.out.*출력은 하나만 남기세요/);
  await connect("V2.p", "V1.p");
  await connect("V2.n", "V1.n");
  await execute.click();
  await notice("parallel", "실행 실패 — V2, V1 소자가 저항 없이 한 고리로 이어져 있습니다. 연결을 확인하거나 고리에 직렬 저항을 넣으세요.");

  async function remove(id) {
    await canvas.locator(`[data-part="${id}"]`).click();
    await canvas.press("Delete");
    await expect(canvas.locator(`[data-part="${id}"]`)).toHaveCount(0);
  }
  await remove("V2");
  await connect("V1.p", "V1.n");
  await button(page, "그래도 적용").click();
  await execute.click();
  await notice("short", "실행 실패 — V1의 양쪽 단자가 같은 마디에 연결되어 있습니다. 연결을 확인하거나 직렬 저항을 넣으세요.");
  await button(circuit, "되돌리기").click();
  await remove("PWM");
  await connect("K.out", "Q1.g");
  await execute.click();
  await notice("gate", /실행 실패 — Q1\.g.*K\.out.*PWM 또는 비교기 출력을 연결하세요/);
}
