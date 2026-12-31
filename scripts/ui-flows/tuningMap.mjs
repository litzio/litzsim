import { readdirSync } from "node:fs";
import { join } from "node:path";
import { checkResponseZoom, responseSizes, button, holdOperation, start } from "../ui-actions.mjs";

export const feature = "응답 탭의 PI 응답 지도에서 후보 적용과 되돌리기";
export const expected = "우클릭한 PI의 지도가 응답 탭에서 만들어지고, 고른 후보를 적용하면 도면의 PI 이득이 바뀌고 한 번에 복원되며 주변 지도에서 이전 지도로 돌아온다. 측정한 루프가 있으면 후보를 보드선도에서 미리 보고, 지도에서 적용하며 다시 측정할 수 있다";
export const files = [
  "plugin/response-zoom.jsx",
  "plugin/editor.jsx", "plugin/ac-editor.jsx", "plugin/schematic.jsx", "plugin/response-screen.jsx", "plugin/response-map.jsx", "plugin/tuning-map.js",
  "plugin/response-step-chart.jsx", "plugin/response-parts.jsx", "plugin/map-session.mjs", "plugin/properties.jsx",
];

export async function run(page, work, log, expect, evidence) {
  const drawing = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  await button(page, "전체 보기").click();
  const pi = drawing.locator('[data-part="PI"]');
  await pi.dblclick();
  const kp = page.getByRole("textbox", { name: /^비례 이득/ });
  const ki = page.getByRole("textbox", { name: /^적분 이득/ });
  const before = [await kp.inputValue(), await ki.inputValue()];
  await pi.click({ button: "right" });
  await page.getByRole("menuitem", { name: "튜닝", exact: true }).click();
  const map = page.getByRole("tabpanel", { name: /^응답/ });
  await expect(button(map, "PI 응답 지도")).toHaveAttribute("aria-pressed", "true");
  const again = button(map, "다시 측정");
  await again.waitFor({ timeout: 60_000 });
  const cell = { name: /Hz · .*° · .*% · .* ms$/ };
  const candidate = map.getByRole("button", { ...cell, pressed: false }).first();
  const goal = (await candidate.getAttribute("aria-label")).split(" · ").slice(0, 2).join(" · ");
  await checkResponseZoom(page, map, expect, shot);
  const times = map.getByText(/^가로 목표 교차/);
  const first = await times.textContent();
  const curve = map.locator(".litzsim-response-cell svg path").first();
  const path = await curve.getAttribute("d");
  await map.locator(".litzsim-response-plot").press("+");
  await expect(times).not.toHaveText(first);
  await expect(curve).not.toHaveAttribute("d", path);
  const current = await times.textContent();
  await candidate.hover();
  await expect(times).toHaveText(current);
  await candidate.click();
  await expect(times).toHaveText(current);
  await button(map, "응답에 맞춤").click();
  await expect(times).toHaveText(first);
  expect(readdirSync(join(work, "runs/buck-ac-sweep/map-sweeps")).some(name => name.endsWith(".json"))).toBe(true);
  await expect(map.getByText(/^선택 · 목표/)).toContainText(goal);
  await expect(map.locator('[data-metric="오버슈트"]')).toContainText("→");
  // The goal is one crossing. The margin shown is the smallest over three, and says where it is.
  await expect(map.locator('[data-metric="예상 최소 위상 여유"]')).toContainText(/여유93\.8° → \d+\.\d° ?\d+ Hz · 3곳 중 최소$/);
  // The row shows four digits. The exact value is what goes into the circuit.
  const gain = name => map.getByRole("textbox", { name, exact: true });
  const fits = async name => expect(await gain(name).evaluate(e => e.scrollWidth <= e.clientWidth), name + " 칸에 다 보임").toBe(true);
  const shorter = value => String(Number(Number(value).toPrecision(7)));
  const gains = [await gain("Kp").getAttribute("title"), await gain("Ki").getAttribute("title")];
  for (const [i, name] of ["Kp", "Ki"].entries()) {
    await expect(gain(name)).toHaveValue(String(Number(Number(gains[i]).toPrecision(4))));
    await fits(name);
  }
  await map.locator(".litzsim-response").evaluate(e => e.scrollTo(0, 0));
  await shot("map");

  // A chosen cell stays chosen while another view is open. The neighbours make a new map, and the old one is kept.
  await button(map, "계단 응답").click();
  await button(map, "PI 응답 지도").click();
  await expect(map.getByText(/^선택 · 목표/)).toContainText(goal);
  await button(map, "주변 더 보기").click();
  await expect(button(map, "이전 지도")).toBeEnabled({ timeout: 60_000 });
  await shot("nearby");
  await button(map, "이전 지도").click();
  await expect(button(map, "이전 지도")).toHaveCount(0);
  await expect(map.getByRole("button", { name: new RegExp("^" + goal) })).toBeVisible();
  await map.getByRole("button", { name: new RegExp("^" + goal) }).click();

  await button(map, "회로에 적용").click();
  await map.getByText(/^적용됨|^적용 전 지도/).waitFor();
  await button(map, "회로").click();
  await pi.dblclick();
  await expect(kp, "응답 지도 적용 후 Kp").not.toHaveValue(before[0]);
  await expect(ki, "응답 지도 적용 후 Ki").not.toHaveValue(before[1]);
  log(`Applied ${gains} as ${await kp.inputValue()}, ${await ki.inputValue()}`);
  await button(page, "되돌리기").click();
  await pi.dblclick();
  await expect(kp).toHaveValue(before[0]);
  await expect(ki).toHaveValue(before[1]);

  // With a measured loop, a cell can be looked at on the Bode plot first. Applying from the map measures again.
  const bode = button(map, "보드선도");
  await pi.click({ button: "right" });
  await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
  await expect(bode).toHaveAttribute("aria-pressed", "true");
  await expect(again).toBeEnabled({ timeout: 60_000 });
  await pi.click({ button: "right" });
  await page.getByRole("menuitem", { name: "튜닝", exact: true }).click();
  await expect(button(map, "PI 응답 지도")).toHaveAttribute("aria-pressed", "true");
  await expect(again).toBeEnabled({ timeout: 60_000 });
  await map.getByRole("button", { ...cell, pressed: false }).first().click();
  await responseSizes(page, map, expect, shot);
  await map.screenshot({ path: join(evidence, "map-panel.png") });
  const chosen = await gain("Kp").getAttribute("title");
  await button(map, "보드선도에서 예상 보기").click();
  await expect(bode).toHaveAttribute("aria-pressed", "true");
  await expect(gain("Kp")).toHaveValue(shorter(chosen));
  await fits("Kp");
  await gain("Kp").focus();
  await expect(gain("Kp"), "지도의 원래 값").toHaveValue(chosen);
  await gain("Kp").blur();
  await expect(map.locator('[data-metric="위상 여유"]')).toContainText("예상 최소");
  await shot("predicted");
  await button(map, "원래대로").click();
  await button(map, "PI 응답 지도").click();
  const held = await holdOperation(page, "acSweepStart", expect);
  await button(map, "적용하고 다시 측정").click();
  await held(input => { log("Applied exactly " + input.document.parts.PI.parameters.kp); expect(input.document.parts.PI.parameters.kp).toBe(Number(chosen)); });
  await expect(bode).toHaveAttribute("aria-pressed", "true");
  await button(map, "■ 중지").waitFor();
  await expect(again).toBeEnabled({ timeout: 60_000 });
  await expect(gain("Kp")).toHaveValue(shorter(chosen));
  await fits("Kp");
  await gain("Kp").focus();
  await expect(gain("Kp"), "지도의 원래 값").toHaveValue(chosen);
  await gain("Kp").blur();
  // Tab selects the whole number, so what is typed next takes its place.
  await gain("Ki").focus();
  await page.keyboard.press("Shift+Tab");
  await expect(gain("Kp")).toBeFocused();
  await page.keyboard.type("0.01");
  await expect(gain("Kp"), "Tab 뒤에 친 값").toHaveValue("0.01");
  await gain("Kp").fill(chosen);
  await gain("Kp").blur();
  await shot("applied");
}
