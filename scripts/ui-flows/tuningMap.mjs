import { readdirSync } from "node:fs";
import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "PI 응답 지도에서 후보 적용과 되돌리기";
export const expected = "직접 고른 후보를 적용하면 도면의 PI 이득이 바뀌고 한 번에 복원된다";
export const files = [
  "plugin/editor.jsx", "plugin/schematic.jsx", "plugin/tuning-map.jsx", "plugin/tuning-map.js",
  "plugin/step-screen.jsx", "plugin/properties.jsx",
];

export async function run(page, work, log, expect) {
  const drawing = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  await button(page, "전체 보기").click();
  const pi = drawing.locator('[data-part="PI"]');
  await pi.dblclick();
  const kp = page.getByRole("textbox", { name: /^비례 이득/ });
  const ki = page.getByRole("textbox", { name: /^적분 이득/ });
  const before = [await kp.inputValue(), await ki.inputValue()];
  await pi.click({ button: "right" });
  await page.getByRole("menuitem", { name: "튜닝", exact: true }).click();
  const map = page.getByRole("tabpanel", { name: /^계단 응답/ });
  await button(map, "다시 측정").waitFor();
  const candidate = map.getByRole("button", { name: /Hz · .*° · .*% · .* ms$/, pressed: false }).first();
  const goal = (await candidate.getAttribute("aria-label")).split(" · ").slice(0, 2).join(" · ");
  await candidate.click();
  expect(readdirSync(join(work, "runs/buck-ac-sweep/map-sweeps")).some(name => name.endsWith(".json"))).toBe(true);
  await expect(map.getByText(/적용 대상/)).toContainText(goal);
  await button(map, "회로에 적용").click();
  await map.getByText(/^적용됨|^적용 전 지도/).waitFor();
  await button(map, "회로").click();
  await pi.dblclick();
  await expect(kp, "응답 지도 적용 후 Kp").not.toHaveValue(before[0]);
  await expect(ki, "응답 지도 적용 후 Ki").not.toHaveValue(before[1]);
  await button(page, "되돌리기").click();
  await pi.dblclick();
  await expect(kp).toHaveValue(before[0]);
  await expect(ki).toHaveValue(before[1]);
}
