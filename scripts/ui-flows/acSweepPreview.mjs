import { copyFileSync } from "node:fs";
import { join } from "node:path";
import { button, stableFields, chooseFile, holdOperation, start } from "../ui-actions.mjs";

export const feature = "AC 스윕 측정 전 조건과 경로";
export const expected = "포인터·초점·우클릭으로 같은 도면을 미리 보고, 측정 조건을 묶음별로 유지한다. 식에서 이동하고 직접 선택은 길을 그리지 않는다";
export const files = ["plugin/ac-editor.jsx", "plugin/ac-drawing.js", "plugin/ac-markers.jsx", "plugin/response.js",
  "plugin/response-conditions.jsx", "plugin/response-bode.jsx", "plugin/response-screen.jsx", "plugin/editor.jsx", "plugin/host.mjs"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop/ });
  const response = page.getByRole("tabpanel", { name: /^응답/ });
  const group = name => page.getByRole("region", { name: "AC 스윕" }).getByRole("group", { name, exact: true });
  const inner = group("PI_I"), outer = group("PI_V");
  const marks = page.locator("[data-ac-marker]");
  const flow = page.locator("[data-ac-flow]");
  const preview = page.locator("[data-ac-flow][data-preview]");
  const form = page.getByRole("dialog", { name: "측정 조건" });
  const field = name => form.getByRole("textbox", { name });
  const resize = width => page.setViewportSize({ width, height: 900 });
  const theme = async name => {
    await page.getByRole("button", { name: /^색상 모드/ }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", name);
  };
  const visible = async () => expect.poll(() => marks.evaluateAll(nodes => nodes.length > 0 && nodes.every(node => {
    const pane = node.closest('[role="application"]');
    const r = pane.getBoundingClientRect(), b = node.querySelector("rect").getBoundingClientRect();
    return b.left >= r.left && b.top >= r.top && b.right <= r.left + pane.clientWidth && b.bottom <= r.top + pane.clientHeight;
  })), "표시가 도면 안에 있음").toBe(true);

  const loaded = await holdOperation(page, "acTarget", expect);
  await button(circuit, "AC 스윕").click();
  await stableFields(circuit.getByText("다른 위치는 도면에서 우클릭"), expect, {
    actions: [["주입 위치 조회", () => loaded(async () => {})]],
  });
  await button(circuit, "전체 보기").click();
  await inner.hover();
  await expect(preview.locator("polyline")).toHaveCount(9);
  await expect(marks).toHaveCount(4);
  await expect(inner).toContainText("I_REF 지령 고정");
  await visible();
  await shot("1-hover-inner");
  await canvas.hover();
  await outer.focus();
  await expect(preview.locator("polyline")).toHaveCount(13);
  await expect(marks).toHaveCount(3);
  await visible();
  await shot("2-focus-outer");
  await theme("dark");
  await inner.hover();
  await visible();
  async function captureConditions(name) {
    await inner.getByRole("button", { name: /^100 Hz–10 kHz/ }).click();
    await expect(form).toBeVisible();
    await visible();
    await shot(name);
    await page.keyboard.press("Escape");
    await expect(form).toBeHidden();
  }
  await shot("dark-preview");
  await captureConditions("dark-conditions");
  await resize(640);
  await inner.hover();
  await visible();
  await shot("dark-preview-640");
  await theme("light");
  await inner.hover();
  await visible();
  await shot("preview-640");
  await captureConditions("conditions-640");
  await resize(1440);
  await button(circuit, "전체 보기").click();
  await canvas.locator('[data-part="PI_I"]').click({ button: "right" });
  const menu = page.getByRole("menuitem", { name: "AC 스윕 조건…" });
  await expect(menu).toBeEnabled();
  await expect(preview.locator("polyline")).toHaveCount(9);
  await visible();
  await shot("menu");
  await menu.click();
  await expect(form).toBeVisible();
  await expect(preview.locator("polyline")).toHaveCount(9);
  await shot("3-conditions");
  await stableFields(form, expect, { input: field("측정점 수") });
  await field("측정점 수").fill("0");
  await expect(button(form, "이 조건으로 측정")).toBeDisabled();
  await field("측정점 수").fill("20000");
  await button(form, "이 조건으로 측정").click();
  await expect(form.getByRole("alert")).toContainText("측정점 수로 나눌 수 없습니다");
  await field("측정점 수").fill("12");
  await field("시작 주파수").fill("1000");
  await shot("4-typed");
  await button(form, "이 조건으로 측정").click();
  await expect(form).toBeHidden();
  const band = /^1 kHz–10 kHz · 12점 · 직접/;
  await expect(inner.getByRole("button", { name: band })).toBeVisible();
  await expect(outer).toContainText("100 Hz–10 kHz · 자동");
  await expect(response.getByRole("button", { name: band })).toBeVisible();
  await outer.hover();
  await expect(preview.locator("polyline")).toHaveCount(13);
  await shot("busy");
  await response.hover();
  const done = () => expect(button(response, "다시 측정")).toBeEnabled({ timeout: 60000 });
  await done();
  await expect(flow).toHaveAttribute("data-ac-flow", "loopGain");
  await expect(response.locator(".litzsim-response-pair")).toContainText(/루프 이득 =−분자.*주입 전단.*÷분모.*주입 후단/);
  await visible();
  await shot("5-measured");
  await canvas.evaluate(e => { e.scrollLeft = 0; });
  await expect.poll(() => canvas.evaluate(e => e.scrollLeft)).toBe(0);
  await response.getByRole("button", { name: /^분자.*주입 전단/ }).click();
  await visible();
  for (const [name, kind, image] of [["전력단", "plant", "6-plant"], ["보상기", "compensator", "6-comp"], ["직접 선택", "custom", "7-custom"]]) {
    await button(response, name).click();
    await expect(flow).toHaveAttribute("data-ac-flow", kind);
    await visible();
    await shot(image);
  }
  await expect(flow.locator("polyline")).toHaveCount(0);
  await response.getByRole("combobox", { name: "분자 신호" }).selectOption("L1 전류 (A)");
  await expect(marks.filter({ hasText: "L1 전류" })).toHaveCount(1);
  await shot("8-custom-pair");
  await button(response, "루프 이득").click();
  await expect(flow).toHaveAttribute("data-ac-flow", "loopGain");
  await theme("dark");
  await shot("dark-loop");
  await resize(640);
  await page.getByRole("tab", { name: /^응답/ }).first().click();
  await shot("dark-loop-640");
  await theme("light");
  await shot("loop-640");
  await resize(1440);
  await page.getByRole("tab", { name: /^buck-dual-loop/ }).first().click();
  const held = await holdOperation(page, "acSweepStart", expect);
  await button(inner, "측정").click();
  await held(({ settings, snapshot }) => {
    expect(settings).toEqual({ target: { blockId: "PI_I" }, from_Hz: 1000, points: 12 });
    expect(snapshot.points).toBe("12");
  });
  await expect(button(response, "■ 중지")).toBeVisible();
  await done();
  await page.getByRole("tab", { name: /^buck-dual-loop/ }).first().click();
  await inner.getByRole("button", { name: band }).click();
  await button(form, "모두 자동으로").click();
  await expect(field("시작 주파수")).toHaveValue("");
  await page.keyboard.press("Escape");

  // The outer loop plant measures voltage per ampere of current command.
  await button(outer, "측정").click();
  await expect(button(response, "■ 중지")).toBeVisible();
  await done();
  await button(response, "전력단").click();
  await expect(flow).toHaveAttribute("data-ac-flow", "plant");
  const chart = response.locator(".litzsim-response-chart");
  await chart.hover();
  await expect(response.getByRole("tooltip")).toContainText(/dB · .* V\/A/);
  await shot("plant-db");
  await button(response, "abs").click();
  await expect(chart.getByText("V/A", { exact: true })).toBeVisible();
  await chart.hover();
  await shot("plant-abs");
  await response.screenshot({ path: join(evidence, "plant-panel.png") });
  await theme("dark");
  await shot("plant-dark");
  await theme("light");
  await page.getByRole("tab", { name: /^buck-dual-loop/ }).first().click();

  // A different revision must not inherit an old preview while acTarget is pending.
  await button(circuit, "전체 보기").click();
  await canvas.locator('[data-part="PI_I"]').click();
  const changed = await holdOperation(page, "acTarget", expect);
  await page.keyboard.press("Shift+r");
  await changed(async () => { await expect(preview).toHaveCount(0); });
  await inner.hover();
  await expect(preview.locator("polyline")).toHaveCount(9);
  await button(circuit, "되돌리기").click();
  await expect(circuit.getByText("저장하지 않은 변경")).toHaveCount(0);
  const path = join(work, "cllc-stage.litzsim");
  copyFileSync(new URL("../../examples/cllc-stage.litzsim", import.meta.url), path);
  await button(circuit, "열기…").click();
  await chooseFile(page, path);
  const sub = page.getByRole("tabpanel", { name: /^cllc-stage/ });
  await group("X1/PI").hover();
  await expect(sub.locator("[data-ac-marker]")).toHaveCount(3);
  await shot("cllc-parent");
  await sub.locator('[data-part="X1"]').dblclick();
  await button(sub, "전체 보기").click();
  await group("X1/PI").hover();
  await expect(sub.locator("[data-preview] polyline")).toHaveCount(4);
  await expect(sub.locator("[data-ac-marker]")).toHaveCount(3);
  await shot("cllc-stage");
}
