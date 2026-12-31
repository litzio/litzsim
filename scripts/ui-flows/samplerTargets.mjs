import { join } from "node:path";
import { button, openRuns, runPicker, start, submit } from "../ui-actions.mjs";

export const feature = "샘플러의 고정 주파수와 위상 선택";
export const expected = "두 값을 각각 변수로 만들고 스윕한다";
export const files = ["plugin/extract-variable.js", "plugin/sweep.jsx", "plugin/value-fields.js",
  "plugin/run-changes.js", "plugin/variable-panel.jsx", "plugin/parts.js"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "폐루프 벅의 AC 스윕 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-ac-sweep\.litzsim(?:,|$)/ });
  const part = canvas.locator('[data-part="ZOH_V"]');
  const menu = page.getByRole("menuitem", { name: "값을 변수로 만들기…" });
  const panel = circuit.getByRole("region", { name: "스윕", exact: true });
  const picker = page.getByRole("dialog", { name: "바꿀 값 찾기" });
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled",
    clip: { x: 0, y: 75, width: 1440, height: 825 } });
  await page.setViewportSize({ width: 1440, height: 900 });
  const search = async () => {
    await button(panel, "바꿀 값").click();
    await picker.getByRole("textbox", { name: "소자나 변수 검색" }).fill("ZOH_V");
  };
  await part.click({ button: "right" });
  await expect(menu).toBeDisabled();
  await page.keyboard.press("Escape");
  await button(circuit, "스윕").click();
  await expect(button(panel, "측정 채널")).toBeVisible();
  await search();
  await expect(picker.getByText("선택할 값이 없습니다.")).toBeVisible();
  await page.keyboard.press("Escape");
  await button(circuit, "스윕").click();
  await part.dblclick();
  await page.getByRole("combobox", { name: "샘플링 시점" }).selectOption("fixed");
  const field = key => page.locator(`[data-parameter="${key}"]`);
  await expect(field("frequency_Hz")).toHaveValue("100k");
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  for (const [key, label, name] of [["frequency_Hz", "주파수", "sampleF"], ["phase_deg", "위상", "sampleP"]]) {
    await part.click({ button: "right" });
    await menu.click();
    const group = page.getByRole("group", { name: "변수로 만들 값" });
    await group.getByRole("button", { name: new RegExp("^" + label) }).click();
    await shot(key);
    await submit(page.getByRole("textbox", { name: "변수 이름", exact: true }), name);
    await part.dblclick();
    await expect(field(key)).toHaveValue(name);
    if (key === "frequency_Hz") {
      await theme.click();
      await expect(theme).toHaveAccessibleName(/다크/);
    }
  }
  await part.dblclick();
  await expect(field("frequency_Hz")).toHaveValue("sampleF");
  await shot("variables");
  await button(circuit, "변수").click();
  for (const [name, label] of [["sampleF", "주파수"], ["sampleP", "위상"]]) {
    await circuit.locator(`[data-variable-row="${name}"]`).click();
    await expect(circuit.getByRole("list", { name: "직접 사용처" })).toHaveText("ZOH_V · " + label);
  }
  await button(circuit, "넓게 보기").click();
  for (const mode of ["dark", "light"]) {
    for (const label of ["주파수", "위상"]) {
      await expect(circuit.getByText("ZOH_V · " + label, { exact: true })).toBeVisible();
    }
    await shot("uses-" + mode);
    await theme.click();
  }
  await button(circuit, "왼쪽에 보기").click();
  await button(circuit, "스윕").click();
  for (const [label, values] of [["주파수", "10000, 20000"], ["위상", "0, 90"]]) {
    if (label === "위상") await button(panel, "설정 ⌄").click();
    await search();
    const choice = text => picker.getByRole("button", { name: new RegExp("^ZOH_V · " + text) });
    await expect(choice("주파수")).toBeVisible();
    await expect(choice("위상")).toBeVisible();
    await shot(label === "주파수" ? "dark" : "light");
    await choice(label).click();
    await panel.getByRole("textbox", { name: "쉼표로 구분한 값" }).fill(values);
    if (label === "주파수") {
      await button(panel, "측정 채널").click();
      await page.getByRole("dialog", { name: "측정 채널 찾기" }).getByRole("button", { name: /^VC_V/ }).click();
    }
    await button(panel, label === "주파수" ? "2개 실행" : "2개 다시 실행").click();
    const table = panel.getByRole("table", { name: "스윕 결과" });
    await expect(table.getByRole("columnheader").first()).toHaveText(label === "주파수" ? "ZOH_V (Hz)" : "ZOH_V (°)");
    await expect(table.getByRole("cell", { name: "완료", exact: true })).toHaveCount(2, { timeout: 60000 });
    const averages = await table.getByRole("row").evaluateAll(rows => rows.slice(1).map(row => Number(row.cells[1].innerText)));
    expect(averages.every(Number.isFinite)).toBe(true);
    log(label + " " + averages.join(", "));
    expect(averages[0]).not.toBe(averages[1]);
    if (label === "주파수") await theme.click();
  }
  await button(panel, "90").click();
  await button(panel, "회로에 적용…").click();
  await button(page.getByRole("dialog", { name: "회로에 적용" }), "적용").click();
  await part.dblclick();
  await expect(field("phase_deg")).toHaveValue("90");
  await expect(field("frequency_Hz")).toHaveValue("sampleF");
  await button(circuit, "되돌리기").click();
  await part.dblclick();
  await expect(field("phase_deg")).toHaveValue("sampleP");
  await button(panel.getByRole("table", { name: "스윕 결과" }).getByRole("row").nth(2), "열기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck-ac-sweep.litzsim" });
  await expect(runPicker(wave)).toContainText("스윕 ZOH_V 위상 = 90 °");
  for (const mode of ["light", "dark"]) {
    const runs = await openRuns(wave);
    await expect(runs.locator("[data-run-id]")).toHaveCount(4);
    await expect(runs.getByText(/^스윕 ZOH_V 주파수 = /)).toHaveCount(2);
    await expect(runs.getByText(/^스윕 ZOH_V 위상 = /)).toHaveCount(2);
    await expect(runs).not.toContainText("샘플링 시점");
    await expect(runs.getByText(/^ZOH_V 주파수 .* → sampleF$/)).toHaveCount(1);
    await shot("runs-" + mode);
    if (mode === "dark") {
      await button(page.getByRole("group", { name: "바꾼 값 비교 기준" }), "지금 회로").click();
      await expect(runs.getByText(/^ZOH_V 샘플링 시점/).first()).toBeVisible();
      await expect(runs).not.toContainText("soc.");
      await shot("current");
    }
    await page.keyboard.press("Escape");
    await runs.waitFor({ state: "hidden" });
    if (mode === "light") await theme.click();
  }
}
