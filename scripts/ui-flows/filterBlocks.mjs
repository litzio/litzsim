import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, stableFields, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "필터와 보상기의 배치·값 편집·주파수 특성";
export const expected = "다섯 블록의 기호와 단자, 식과 곡선, 닫기·저장 순서, 서브회로 정의의 기본값 표시를 확인한다";
export const files = ["plugin/parts.js", "plugin/part-help.js", "plugin/schematic.jsx", "plugin/editor.jsx", "plugin/properties.jsx",
  "plugin/value-fields.js", "plugin/field-commit.jsx", "plugin/rules.js", "plugin/part-help.jsx", "plugin/frequency-response.js", "plugin/frequency-response.jsx"];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "새 회로…");
  const sheet = { version: 37, simulation: { timeStep_s: 1e-6, stopTime_s: 1e-3 }, parts: {}, layout: {}, nets: {} };
  const pair = { gain: 1, zeroFrequency_Hz: "1k", poleFrequency_Hz: "50k" };
  const low = { order: 1, frequency_Hz: "100k", dampingRatio: "1/sqrt(2)", gain: 1 };
  for (const [id, name, type, parameters, x, y] of [
    ["LPF1", "저역 통과 필터", "lowPassFilter", low, 0, 0],
    ["LPF2", "저역 통과 필터", "lowPassFilter", { ...low, order: 2, frequency_Hz: "20k" }, 6, 0],
    ["NOTCH1", "노치 필터", "notchFilter", { frequency_Hz: 100, bandwidth_Hz: 50, gain: 1 }, 12, 0],
    ["PR1", "PR 제어기", "prController", { frequency_Hz: 50, bandwidth_rad_s: 5, kp: 1, kr: 10 }, 18, 0],
    ["TYPE2", "Type II 보상기", "type2", { ...pair, min: "-inf", max: "inf" }, 0, 5],
    ["LEAD1", "Lead–Lag 보상기", "leadLag", pair, 6, 5],
    ["LEAD2", "Lead–Lag 보상기", "leadLag", { gain: 1, zeroFrequency_Hz: "50k", poleFrequency_Hz: "1k" }, 12, 5],
  ]) {
    await expect(button(page, name)).toBeAttached();
    sheet.parts[id] = { type, parameters };
    sheet.layout[id] = { x, y };
  }
  const file = join(work, "circuit.litzsim");
  const ids = Object.keys(sheet.parts);
  sheet.variables = { fc: 1000 };
  sheet.nets.signal = ["REF.out", ...ids.map(id => id + ".in")];
  sheet.parts.REF = { type: "constant", parameters: { value: 1 } };
  sheet.layout.REF = { x: -6, y: 0 };
  writeFileSync(file, JSON.stringify(sheet));
  await canvas.locator('[data-part="LEAD2"]').waitFor();
  await button(page, "전체 보기").click();
  for (const id of ids) {
    await expect(canvas.locator(`[data-part="${id}"]`)).toBeVisible();
    for (const pin of ["in", "out"]) await expect(canvas.locator(`[data-pin="${id}.${pin}"]`)).toBeAttached();
  }
  await expect(canvas.getByText("2nd · 20 kHz", { exact: true })).toBeVisible();
  await expect(canvas.getByText("50 kHz / 1 kHz", { exact: true })).toBeVisible();
  const circuit = page.getByRole("tabpanel", { name: /^circuit\.litzsim/ });
  const part = id => canvas.locator('[data-part="' + id + '"]');
  const form = page.locator("[data-edit-fields]");
  const dialog = page.getByRole("dialog", { name: /값 편집$/ });
  const field = name => form.locator('input[data-parameter="' + name + '"]');
  const chart = form.getByRole("img", { name: "주파수 특성" });
  const ready = form.locator('[data-frequency-preview="ready"]');
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const open = async id => {
    await part(id).dblclick();
    await expect(ready.locator(".katex")).toBeVisible();
    await expect(chart.locator("path")).toHaveCount(2);
  };
  const cancel = async () => {
    await page.keyboard.press("Escape");
    await expect(form).toHaveCount(0);
  };
  const theme = async mode => {
    if (await page.locator("html").getAttribute("data-theme") !== mode) {
      await page.getByRole("button", { name: /^색상 모드/ }).click();
      await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    }
  };
  await page.setViewportSize({ width: 1440, height: 900 });
  await theme("light");
  await shot("symbols");
  const tile = circuit.locator('[data-library="lowPassFilter"]');
  await tile.scrollIntoViewIfNeeded();
  await tile.evaluate(node => node.scrollIntoView({ block: "center" }));
  await shot("library");
  const search = circuit.getByPlaceholder("부품 검색");
  await search.fill("LPF");
  await expect(tile).toBeVisible();
  await shot("search");
  await search.fill("");
  await open("LPF1");
  const frequency = field("frequency_Hz"), damping = field("dampingRatio");
  const order = form.locator("select");
  await expect(damping).toBeDisabled();
  await expect(damping).toHaveAttribute("placeholder", "2차에서 사용");
  await shot("LPF1");
  await field("gain").fill("0");
  await expect(ready).toContainText("이득 0");
  await expect(chart.locator("path")).toHaveCount(0);
  await expect(chart.locator("line[stroke-dasharray]")).toHaveCount(0);
  await shot("zero");
  await field("gain").fill("1");
  await expect(chart.locator("path")).toHaveCount(2);
  await stableFields(dialog, expect, { actions: [
    ["2차", () => order.selectOption("2")],
    ["1차", () => order.selectOption("1")],
    ["2차 복원", () => order.selectOption("2")],
  ] });
  await expect(damping).toHaveValue("1/sqrt(2)");
  await expect(form).toContainText("고유 주파수");
  await shot("second");
  await cancel();
  await open("LPF1");
  await expect(damping).toBeDisabled();
  await stableFields(dialog, expect, { input: frequency, expression: "fc/2" });
  const release = await holdOperation(page, "preview", expect);
  await stableFields(dialog, expect, { actions: [
    ["응답 대기", () => frequency.fill("fc/2")],
    ["미리보기 도착", () => release(() => expect(ready).toHaveCount(0))],
  ] });
  await expect(frequency).toHaveAttribute("title", "계산 결과 500 Hz");
  const curve = chart.locator("path").first();
  const good = await curve.getAttribute("d");
  await frequency.fill("-1");
  await expect(form.getByRole("alert")).toContainText("0보다 큰 값");
  await expect(ready).toHaveCount(0);
  await expect(curve).toHaveAttribute("d", good);
  await shot("invalid");
  await frequency.press("Enter");
  await expect(frequency).toHaveAttribute("aria-invalid", "true");
  await button(form, "닫기").click();
  await expect(circuit.getByText(/이전 값.*유지했습니다/)).toBeVisible();
  await open("LPF1");
  await expect(frequency).toHaveValue("100k");
  await cancel();

  const cases = [["LPF1", "frequency_Hz"], ["NOTCH1", "frequency_Hz"], ["PR1", "frequency_Hz"],
    ["TYPE2", "poleFrequency_Hz"], ["LEAD1", "poleFrequency_Hz"]];
  for (const [id, name] of cases) {
    await open(id);
    await expect(form).not.toContainText("정의의 기본값 기준");
    if (id === "NOTCH1") await expect(form).toContainText("Q = 2");
    if (id !== "LPF1") await shot(id);
    await chart.hover();
    await expect(form.locator("figcaption")).toContainText(/Hz.*dB.*°/);
    const input = field(name), original = await input.inputValue();
    await stableFields(dialog, expect, { actions: [["빈칸", () => input.fill("")]] });
    await expect(form.getByRole("alert")).toBeVisible();
    if (id === "TYPE2") {
      await shot("empty");
      await canvas.click({ position: { x: 20, y: 20 } });
    } else await button(form, "닫기").click();
    await expect(form).toHaveCount(0);
    await open(id);
    await expect(input).toHaveValue(original);
    await stableFields(dialog, expect, { actions: [["잘못된 값", () => input.fill("?")]] });
    await input.press("Enter");
    await expect(input).toHaveAttribute("aria-invalid", "true");
    await cancel();
    await open(id);
    await submit(input, "250");
    await expect(form).toHaveCount(0);
    await button(circuit, "되돌리기").click();
    await open(id);
    await expect(input).toHaveValue(original);
    await submit(input, "fc/2");
    await expect(form).toHaveCount(0);
  }
  await part("TYPE2").click({ button: "right" });
  await page.getByRole("menuitem", { name: "도움말" }).click();
  const help = page.locator('[data-part-help="type2"]');
  await expect(help).toContainText("내부 PI");
  await expect(help.locator(".katex")).toBeVisible();
  await shot("help");
  await page.keyboard.press("Escape");
  await theme("dark");
  for (const id of ["TYPE2", "NOTCH1"]) {
    await open(id);
    await shot(id + "-dark");
    await cancel();
  }
  await theme("light");
  await page.setViewportSize({ width: 640, height: 720 });
  await button(circuit, "전체 보기").click();
  await open("TYPE2");
  await shot("small");
  await page.setViewportSize({ width: 640, height: 400 });
  for (const item of [field("gain"), field("max"), form.locator("[data-name]"), button(form, "닫기")]) {
    await item.scrollIntoViewIfNeeded();
    await expect(item).toBeInViewport({ ratio: 1 });
  }
  await shot("short");
  await cancel();
  await page.setViewportSize({ width: 1440, height: 900 });
  await button(circuit, "전체 보기").click();

  const saved = () => JSON.parse(readFileSync(file, "utf8")).parts;
  const gain = field("gain");
  async function pending(value, action) {
    await open("LPF1");
    const held = await holdOperation(page, "apply", expect);
    await submit(gain, value);
    await held(action);
    await expect(form).toHaveCount(0);
  }
  await pending("2", () => button(circuit, "저장").click());
  await expect.poll(() => saved().LPF1.parameters.gain).toBe(2);
  await pending("3", () => button(circuit, "실행").click());
  await waitForRun(circuit);
  await button(page, "파형 · circuit.litzsim 닫기").click();
  await open("LPF1");
  await expect(gain).toHaveValue("3");
  await cancel();
  await pending("4", () => part("PR1").click());
  await open("LPF1");
  await expect(gain).toHaveValue("4");
  await cancel();
  const undo = button(circuit, "되돌리기");
  await pending("5", () => expect(undo).toBeDisabled());
  await open("LPF1");
  await expect(gain).toHaveValue("5");
  await undo.click();
  await open("LPF1");
  await expect(gain).toHaveValue("4");
  await cancel();
  await pending("6", async () => {
    await button(page, "circuit.litzsim 닫기").click();
    await button(page.getByRole("dialog"), "저장").click();
  });
  await expect(circuit).toHaveCount(0);
  expect(saved().LPF1.parameters.gain).toBe(6);
  await button(page, "최근").click();
  await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
  await button(circuit, "전체 보기").click();
  for (const [id, name] of cases) {
    await open(id);
    await expect(field(name)).toHaveValue("fc/2");
    await cancel();
  }

  const definition = { variables: { fc: 1000 }, parts: { LPF1: { type: "lowPassFilter", parameters: { ...low, frequency_Hz: "fc" } } },
    layout: { LPF1: { x: 0, y: 0 } }, nets: {} };
  const instance = fc => ({ type: "subcircuit", definition: "Filter", parameters: { fc } });
  writeFileSync(file, JSON.stringify({ version: 37, simulation: sheet.simulation, subcircuits: { Filter: definition },
    parts: { X1: instance(2000), X2: instance(5000) }, layout: { X1: { x: 0, y: 0 }, X2: { x: 8, y: 0 } }, nets: {} }));
  await part("X1").waitFor();
  for (const id of ["X1", "X2"]) {
    await button(circuit, "전체 보기").click();
    await part(id).dblclick();
    await open("LPF1");
    for (const [expression, result, hz] of [["fc", "1k", "1 kHz"], ["fc/2", "500", "500 Hz"]]) {
      await frequency.fill(expression);
      await expect(frequency).toHaveAttribute("title", "계산 결과 " + result + " Hz");
      await expect(ready).toContainText("정의의 기본값 기준");
      const mark = chart.locator("line[stroke-dasharray]").first();
      const box = await mark.boundingBox();
      await page.mouse.move(box.x, box.y + 10);
      await expect(form.locator("figcaption")).toContainText(hz);
      await expect(form.locator("figcaption")).toContainText("-3.0 dB-45.0°");
      await expect(form.locator("figcaption")).toContainText("정의의 기본값 기준");
      await shot(id + "-" + result);
    }
    await cancel();
    await button(circuit.getByRole("navigation", { name: "회로 경로" }), "회로").click();
    await part(id).waitFor();
  }

  for (const [term, id] of [["LPF", "LPF1"], ["band stop", "NOTCH1"], ["공진", "PR1"], ["type 2", "TYPE21"], ["진상", "LEAD1"]]) {
    const box = await canvas.boundingBox();
    await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 4);
    const insert = page.getByRole("textbox", { name: "삽입할 소자 검색" });
    await submit(insert, term);
    await part(id).waitFor();
    await button(circuit, "되돌리기").click();
    await expect(part(id)).toHaveCount(0);
  }
  return "Checked placement, terminals, edits, previews, pending actions, reopen and definition defaults.";
}
