import { join } from "node:path";
import { button, start, submit } from "../ui-actions.mjs";

export const feature = "회로를 그리다 거절된 실행과 편집의 안내";
export const expected = "접지 누락·연결되지 않은 단자·빠진 신호·바깥에서 연결한 포트 삭제가 소자와 단자 이름을 넣은 한국어 알림으로 나오고, 되돌리면 실행된다";
export const files = ["plugin/editor.jsx", "plugin/editor-commands.js", "plugin/rules.js", "plugin/subcircuits.js"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const undo = button(circuit, "되돌리기");
  const shown = async (text, name) => {
    await expect(page.getByText(text).first(), name).toBeVisible();
    await page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  };
  async function remove(id) {
    await part(id).click();
    await canvas.press("Delete");
    await expect(part(id)).toHaveCount(0);
  }

  await remove("GND");
  await button(circuit, "실행").click();
  await shown("실행 실패 — 기준 접지가 없습니다.", "missing-ground");
  await undo.click();
  await expect(part("GND")).toBeVisible();

  await button(circuit, "저항 R").press("Enter");
  await expect(part("R2")).toBeVisible();
  await button(circuit, "실행").click();
  await shown("실행 실패 — R2.n, R2.p 단자가 연결되어 있지 않습니다.", "unconnected-terminals");
  // Enter would take the offered connection for R2, so click the tile.
  await button(circuit, "저항 R").click();
  await expect(part("R3")).toBeVisible();
  await button(circuit, "실행").click();
  await shown("실행 실패 — R2.n, R2.p, R3.n 외 1개 단자가 연결되어 있지 않습니다.", "many-unconnected-terminals");
  await undo.click();
  await undo.click();
  await expect(part("R2")).toHaveCount(0);

  // A refused setting keeps its reason beside the field.
  await button(circuit, "실행 설정").click();
  await page.locator('[data-parameter="stopTime_s"]').fill("0");
  await page.locator('[data-parameter="stopTime_s"]').press("Enter");
  await shown("종료 시각은 0보다 큰 유한한 값이어야 합니다.", "setting");
  await page.locator('[data-parameter="stopTime_s"]').press("Escape");

  await remove("PWM");
  await button(circuit, "실행").click();
  await shown("실행 실패 — Q1.g에 입력 신호가 없습니다.", "missing-signal");
  await undo.click();
  await expect(part("PWM")).toBeVisible();

  await part("C1").click();
  await part("R1").click({ modifiers: ["Control"] });
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await submit(naming.getByRole("textbox", { name: "정의 이름" }), "Load");
  await naming.waitFor({ state: "hidden" });
  await canvas.locator('[data-part^="X"]').dblclick();
  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  await expect(path.getByText(/\(Load\)$/), "열린 정의").toBeVisible();
  await part("output").click();
  await canvas.press("Delete");
  await shown("output 포트는 바깥에서 연결되어 있어 지울 수 없습니다.", "connected-port");
  await expect(part("output"), "거절된 삭제 뒤의 포트").toBeVisible();

  await button(path, "회로").click();
  await expect(path).toBeHidden();
  await button(circuit, "실행").click();
  // The last refused run still reads "실행 실패" until this one starts.
  await expect(circuit.getByRole("status").filter({ hasText: /^완료/ }), "되돌린 회로의 실행").toBeVisible();
}
