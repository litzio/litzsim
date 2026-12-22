import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { button, start, submit } from "../ui-actions.mjs";

export const feature = "편집 화면의 예제…로 시작 화면의 예제 카드 열기";
export const expected = "최근 보기로 열린 시작 탭과 닫힌 시작 탭 모두 예제 카드로 열리고, 고른 예제의 사본이 새 탭에 열리며, 저장하지 않은 원래 회로로 돌아온다";
export const files = ["plugin/editor.jsx", "plugin/start-screen.jsx", "plugin/screen.jsx", "plugin/editor-commands.js"];

// UI_CAPTURES names a folder for the before, cards and back captures.
async function capture(page, name) {
  const folder = process.env.UI_CAPTURES;
  if (!folder) return;
  mkdirSync(folder, { recursive: true });
  await delay(300);
  await page.screenshot({ path: join(folder, name + ".png") });
}

export async function run(page, work, log, expect) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim/ });
  const circuitTab = page.getByRole("tab", { name: /^buck-dual-loop\.litzsim/ });
  await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  await button(circuit, "전체 보기").click();
  // An unsaved change that must survive the trip.
  await button(circuit, "변수").click();
  await circuit.locator('[data-variable-row="Imax"]').click();
  const imax = circuit.getByRole("textbox", { name: "Imax 수식 또는 값" });
  await submit(imax, "9");

  // The start tab is open on its recent view.
  const startTab = page.getByRole("tab", { name: "LitzSim", exact: true });
  const home = page.getByRole("tabpanel", { name: "LitzSim", exact: true });
  await startTab.click();
  await button(home, "최근").click();
  await expect(home.getByRole("table", { name: "최근 회로" }), "최근 보기").toBeVisible();
  await circuitTab.click();
  await capture(page, "1-before");

  const examples = home.getByRole("button", { name: "예제", exact: true });
  await button(circuit, "예제…").click();
  await expect(startTab, "예제…가 시작 탭으로 이동").toHaveAttribute("aria-selected", "true");
  await expect(examples, "최근 보기에서 예제 보기로 전환").toHaveAttribute("aria-pressed", "true");
  const card = button(home, "CLLLC 배터리 충전 전류 제어 사본 만들기");
  await card.waitFor();
  await home.getByText("도면 불러오는 중…").first().waitFor({ state: "detached", timeout: 8000 })
    .catch(() => log("미리보기 대기 시간 초과"));
  await capture(page, "2-cards");

  await card.click();
  await button(page.getByRole("dialog"), "만들기").click();
  const copy = page.getByRole("tabpanel", { name: /^clllc-current-loop\.litzsim/ });
  await copy.getByRole("application", { name: "회로도 편집 영역" }).waitFor({ timeout: 20_000 });
  await circuitTab.click();
  await expect(imax, "돌아온 회로의 저장하지 않은 값").toHaveValue("9");
  await capture(page, "3-back");

  // A closed start tab opens again on the examples, although recent circuits exist now.
  await button(page, "LitzSim 닫기").click();
  await startTab.waitFor({ state: "detached" });
  await button(circuit, "예제…").click();
  await expect(examples, "닫았던 시작 탭이 예제 보기로 열림").toHaveAttribute("aria-pressed", "true");
  await button(home, "최근").click();
  await circuitTab.click();
  await expect(imax, "다시 돌아온 회로의 저장하지 않은 값").toHaveValue("9");
  // The user's own choice in the start tab stays until 예제… asks again.
  await startTab.click();
  await expect(home.getByRole("table", { name: "최근 회로" }), "직접 고른 최근 보기 유지").toBeVisible();
}
