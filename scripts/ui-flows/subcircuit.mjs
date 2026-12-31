import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, checkTrace, chooseFile, cursorAverage, holdOperation, pageClipboard, shownFolder, stableFields, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "서브회로 만들기와 내부 편집";
export const expected = "선택한 부하를 서브회로로 묶고 포트 이름·단자 쪽과 내부 저항을 정의의 변수로 바꾸면 인덕터 전류가 바뀐 부하를 따른다. 블록과 정의를 저장하고 첫 배치의 값과 다시 가져올 때 바뀔 하위 정의를 확인한다";
export const files = [
  "plugin/editor.jsx", "plugin/field-edits.js", "plugin/value-fields.js", "plugin/parts.js", "plugin/subcircuit-view.jsx", "plugin/subcircuits.js", "plugin/schematic.jsx",
  "plugin/properties.jsx", "plugin/rules.js", "plugin/variable-panel.jsx", "plugin/formula.js",
];

export async function run(page, work, log, expect, evidence) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const part = id => canvas.locator(`[data-part="${id}"]`);
  await part("C1").click();
  await part("R1").click({ modifiers: ["Control"] });
  await part("R1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  const definition = naming.getByRole("textbox", { name: "정의 이름" });
  await stableFields(naming, expect, { actions: [["이름 거절", async () => {
    await submit(definition, "bad/name");
    await expect(naming.getByRole("alert")).toBeVisible();
  }]] });
  await submit(definition, "Load");
  await naming.waitFor({ state: "hidden" });
  await expect(part("R1"), "묶은 소자는 바깥 도면에서 빠짐").toHaveCount(0);

  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  const block = canvas.locator('[data-part^="X"]');
  const box = await block.boundingBox();
  await part("VC").click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: /^회전/ })).toBeVisible();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2, { button: "right" });
  await expect(page.getByRole("menuitem", { name: "내부 보기" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(block).toHaveAttribute("data-selected", "true");
  await block.dblclick();
  await expect(path.getByText(/\(Load\)$/), "열린 정의").toBeVisible();
  await part("output").dblclick();
  const portEdit = page.getByRole("dialog", { name: "전기 포트 이름 변경" });
  const portName = portEdit.getByRole("textbox", { name: "전기 포트 이름" });
  await expect(portName, "더블클릭한 포트의 이름 칸").toBeFocused();
  expect(await portName.evaluate(input => input.value.slice(input.selectionStart, input.selectionEnd)), "선택된 이름").toBe("output");
  const side = portEdit.getByRole("combobox", { name: "단자 쪽" });
  expect(await side.locator("option").allTextContents()).toEqual(["왼쪽", "오른쪽", "위", "아래"]);
  await page.keyboard.type("Vout");
  await side.selectOption("bottom");
  await portName.press("Enter");
  await expect(portEdit).toBeHidden();
  await expect(part("Vout"), "이름을 바꾼 포트").toBeVisible();
  await part("Vout").dblclick();
  await expect(side, "다시 연 단자 쪽").toHaveValue("bottom");
  await portName.press("Escape");
  await part("R1").click();
  // The definition's own variables, with an error located in the definition.
  await button(circuit, "변수").click();
  const variables = circuit.locator("[data-left-view='variables']");
  await submit(variables.getByRole("textbox", { name: "새 변수 이름" }), "Rin");
  const value = variables.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  await submit(value, "8/이득");
  await expect(variables.getByRole("alert"), "정의 안 수식의 오류 자리").toHaveText("1줄 3번째 글자 · 수식에 쓸 수 없는 글자입니다: 이득");
  await submit(value, "8/2");
  await part("R1").dblclick();
  await submit(page.getByRole("textbox", { name: /^저항 / }), "Rin");
  await variables.locator('[data-variable-row="Rin"]').click();
  await expect(button(variables, "R1 · 저항"), "정의 안의 사용처").toBeVisible();
  await expect(canvas.getByText("4 Ω", { exact: true }), "내부 도면의 저항값").toBeVisible();
  await pageClipboard(page);
  await part("R1").click();
  await canvas.press("Control+c");
  await button(path, "회로").click();
  await expect(path).toBeHidden();
  await expect(part("V1"), "바깥 도면").toBeVisible();

  await canvas.click({ position: { x: 80, y: 80 } });
  await canvas.press("Control+v");
  await expect(canvas.getByText("4 Ω", { exact: true }), "안쪽 변수를 함께 붙인 저항").toBeVisible();
  await expect(variables.locator('[data-variable-row="Rin"]')).toBeVisible();
  await canvas.press("Control+z");
  await expect(variables.locator('[data-variable-row="Rin"]')).toHaveCount(0);
  await expect(part("R1")).toHaveCount(0);

  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  log(await checkTrace(page, wave, log, "L1_A"));
  await button(wave, "커서").click();
  // The 5 V output drives 2.5 A through the original 2 Ω load and 1.25 A through 4 Ω.
  await expect.poll(() => cursorAverage(wave, "L1_A"), { message: "4 Ω 부하의 평균 전류" }).toBeCloseTo(1.25, 0);
  await button(page, "파형 · buck.litzsim 닫기").click();
  await button(circuit, "부품").click();
  await button(circuit, "예제…").click();
  await button(page, "PFC와 CLLC 충전 시스템 사본 만들기").click();
  await button(page.getByRole("dialog"), "만들기").click();
  await checkFiles(page, work, expect, evidence);
}

async function checkFiles(page, work, expect, evidence) {
  const system = page.getByRole("tabpanel", { name: /^pfc-cllc-system\.litzsim/ });
  const drawing = panel => panel.getByRole("application", { name: "회로도 편집 영역" });
  const block = panel => drawing(panel).locator('[data-part="X1"]');
  const tile = (panel, name) => panel.locator(`[data-library][data-definition="${name}"]`);
  const menu = name => page.getByRole("menuitem", { name, exact: true });
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  const read = name => JSON.parse(readFileSync(join(work, name + ".litzsim"), "utf8"));
  const shot = name => page.screenshot({ path: join(evidence, name + ".png"), animations: "disabled" });
  const save = async (target, name, stem, capture) => {
    const box = capture?.startsWith("block-") && await target.boundingBox();
    await target.click({ button: "right", position: box ? { x: box.width * 0.72, y: box.height / 2 } : undefined });
    const item = menu("파일로 저장…");
    await expect(item).toBeEnabled();
    if (capture) await shot(capture);
    await item.click();
    const dialog = page.getByRole("dialog", { name: "서브회로 파일로 저장" });
    const input = dialog.getByRole("textbox", { name: "새 파일 이름" });
    await expect(input).toHaveValue(name);
    await expect(shownFolder(dialog)).toHaveAttribute("title", work);
    await submit(input, stem);
    await expect(system.getByText(stem + ".litzsim 파일로 저장했습니다.")).toBeVisible();
    await expect(page.getByRole("tab", { name: stem + ".litzsim", exact: true })).toHaveCount(0);
    return read(stem);
  };
  await block(system).waitFor();
  const original = read("pfc-cllc-system");
  for (const mode of ["light", "dark"]) {
    if (mode === "dark") await theme.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    const file = await save(block(system), "PFC", "전력단 " + mode, "block-" + mode);
    await shot("saved-" + mode);
    expect(Object.keys(file.parts)).toEqual(["X1"]);
    expect(file.simulation).toEqual(original.simulation);
    expect(Object.keys(file.subcircuits)).toEqual(["PFC", "PfcControl"]);
    for (const body of Object.values(file.subcircuits)) expect(body.source).toBeUndefined();
    await save(tile(system, "PFC"), "PFC", "기본값 " + mode, "tile-" + mode);
    await expect(button(system, "되돌리기")).toBeDisabled();
    await expect(page.getByRole("tab", { name: "pfc-cllc-system.litzsim", exact: true })).toBeVisible();
    expect(read("pfc-cllc-system")).toEqual(original);
  }

  await block(system).dblclick();
  await system.getByRole("navigation", { name: "회로 경로" }).waitFor();
  await save(block(system), "PfcControl", "제어기");
  await button(system.getByRole("navigation", { name: "회로 경로" }), "회로").click();
  await block(system).click();
  await drawing(system).press("Enter");
  const field = page.getByRole("textbox", { name: "Lphase" });
  await field.fill("undefinedValue");
  await field.press("Tab");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await tile(system, "PFC").click({ button: "right" });
  await menu("파일로 저장…").click();
  await expect(system.locator("[data-run-blocked]")).toContainText("저장 안 함");
  await expect(field).toBeFocused();
  await expect(page.getByRole("dialog", { name: "서브회로 파일로 저장" })).toHaveCount(0);
  await field.fill("500u");
  const stem = "입력 필터";
  const exported = await save(block(system), "PFC", stem);
  expect(exported.parts.X1.parameters.Lphase).toBeDefined();
  expect((await save(tile(system, "PFC"), "PFC", "기본 회로")).parts.X1.parameters).toEqual({});
  await drawing(system).press("Control+z");
  await expect(button(system, "되돌리기")).toBeDisabled();

  const cllc = drawing(system).locator('[data-part="X2"]');
  await cllc.click({ button: "right" });
  await menu("링크 끊기…").click();
  await submit(page.getByRole("textbox", { name: "새 정의 이름" }), "Bridge");
  await tile(system, "Bridge").waitFor();
  expect((await save(cllc, "Bridge", "브리지")).parts.X1.definition).toBe("Bridge");

  const file = join(work, stem + ".litzsim");
  await button(system, "열기…").click();
  await chooseFile(page, file);
  const standalone = page.getByRole("tabpanel", { name: /^입력 필터\.litzsim/ });
  await expect(drawing(standalone).locator("[data-part]")).toHaveCount(1);
  await button(standalone, "새 회로…").click();
  await button(page.getByRole("dialog"), "만들기").click();
  const target = page.getByRole("tabpanel", { name: /^circuit\.litzsim/ });
  await button(target, "가져오기…").click();
  await chooseFile(page, file);
  await button(page.getByRole("dialog", { name: "서브회로 가져오기" }), "가져오기").click();
  await tile(target, "PFC").click();
  await block(target).waitFor();
  await tile(target, "PFC").click();
  await drawing(target).locator('[data-part="X2"]').waitFor();
  await button(target, "저장").click();
  await page.getByRole("tab", { name: "circuit.litzsim", exact: true }).waitFor();
  const placed = read("circuit");
  expect(placed.parts.X1.parameters).toEqual({ Lphase: 0.0005 });
  expect(placed.parts.X2.parameters).toEqual({});
  expect(placed.subcircuits.PFC.parts).toEqual(exported.subcircuits.PFC.parts);

  const reopen = button(target, "PFC 다시 가져오기");
  const dialog = page.getByRole("dialog", { name: "서브회로 다시 가져오기" });
  const apply = button(dialog, "다시 가져오기");
  const warning = dialog.getByText(/고친 내용이 사라집니다/);
  const compare = await holdOperation(page, "prepareSubcircuitImport", expect);
  await reopen.click();
  await compare(async () => {
    await expect(dialog.getByText("파일과 비교하는 중…")).toBeVisible();
    await expect(apply).toBeDisabled();
  });
  await expect(apply).toBeEnabled();
  await expect(warning).toHaveCount(0);
  // A file that changed after the comparison needs another confirmation.
  exported.subcircuits.PFC.variables.Lphase = "600uH";
  writeFileSync(file, JSON.stringify(exported));
  await apply.click();
  await expect(warning).toBeVisible();
  await expect(dialog.getByText(/다시 비교했습니다/)).toBeVisible();
  await button(dialog, "파일 선택…").click();
  await chooseFile(page, join(work, "브리지.litzsim"));
  await expect(dialog.getByText(/파일과 비교할 수 없습니다/)).toBeVisible();
  await expect(apply).toBeDisabled();
  await button(dialog, "파일 선택…").click();
  await chooseFile(page, join(work, "기본 회로.litzsim"));
  await expect(apply).toBeEnabled();
  await expect(warning).toHaveCount(0);
  await button(dialog, "취소").click();
  exported.subcircuits.PFC.variables.Lphase = placed.subcircuits.PFC.variables.Lphase;
  writeFileSync(file, JSON.stringify(exported));

  // Change only the child in the receiving circuit.
  await block(target).dblclick();
  const path = target.getByRole("navigation", { name: "회로 경로" });
  await path.getByText(/\(PFC\)$/).waitFor();
  await block(target).dblclick();
  await path.getByText(/\(PfcControl\)$/).waitFor();
  await button(target, "변수").click();
  await target.locator('[data-variable-row="Kpi"]').click();
  await submit(target.getByRole("textbox", { name: "Kpi 수식 또는 값" }), "0.02");
  await button(path, "회로").click();
  await button(target, "부품").click();
  for (const mode of ["dark", "light"]) {
    if (mode === "light") await theme.click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    await reopen.click();
    await expect(warning).toBeVisible();
    await expect(dialog.getByText("함께 바뀌는 서브회로: PfcControl")).toBeVisible();
    await shot("warning-" + mode);
    if (mode === "dark") await button(dialog, "취소").click();
  }
  await apply.click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("tab", { name: "circuit.litzsim", exact: true })).toBeVisible();
  await drawing(target).press("Control+z");
  await button(target, "저장").click();
  await expect.poll(() => read("circuit").subcircuits.PfcControl.variables.Kpi).toBe(0.02);
  const last = await checkFirstPlacements(page, work, expect, target, read(stem), read("브리지"));
  await checkClockFiles(page, work, expect, evidence, last);
}

async function checkFirstPlacements(page, work, expect, previous, pfc, bridge) {
  const file = name => join(work, name + ".litzsim");
  pfc.variables = { ...pfc.variables, Lx: 0.00025 };
  pfc.parts.X1.parameters.Lphase = "Lx*2";
  bridge.parts.X1.parameters.Rcr = 0.77;
  writeFileSync(file("PFC"), JSON.stringify(pfc));
  writeFileSync(file("Bridge"), JSON.stringify(bridge));
  const later = structuredClone(pfc);
  later.parts.X1.parameters = { Lphase: 0.0006 };
  writeFileSync(file("larger"), JSON.stringify(later));
  later.parts.X1.parameters = {};
  writeFileSync(file("defaults"), JSON.stringify(later));
  const saved = {};
  const repeat = ["twice", "later", "noValues", "afterUndo", "reopened", "reopenedPlaced"];
  const cases = ["resistor", "undoPlacement", "importWhilePlaced", "redoImport", "twoImports",
    "invalidOverride", "same", "changed", "undoChange", "replacePlaced", ...repeat];
  for (const name of cases) {
    await button(previous, "새 회로…").click();
    await submit(page.getByRole("textbox", { name: "새 파일 이름" }), name);
    const panel = page.getByRole("tabpanel", { name: new RegExp("^" + name + "\\.litzsim") });
    const canvas = panel.getByRole("application", { name: "회로도 편집 영역" });
    const tile = key => panel.locator('[data-library][data-definition="' + key + '"]');
    const first = canvas.locator('[data-part="X1"]');
    async function bring(key, source = key) {
      await button(panel, "가져오기…").click();
      await chooseFile(page, file(source));
      const dialog = page.getByRole("dialog", { name: "서브회로 가져오기" });
      await button(dialog, "가져오기").click();
      await dialog.waitFor({ state: "hidden" });
      await tile(key).waitFor();
    }
    const remove = async block => {
      await block.click();
      await canvas.press("Delete");
      await expect(block).toHaveCount(0);
    };
    await bring("PFC");
    const reopen = name === "reopened" || name === "reopenedPlaced";
    if (name === "resistor") {
      await panel.locator('[data-library="resistor"]').click();
      await canvas.locator('[data-part="R1"]').waitFor();
    } else if (name === "undoPlacement" || name === "importWhilePlaced") {
      await tile("PFC").click();
      await first.waitFor();
      if (name === "importWhilePlaced") await bring("PFC", "larger");
      await canvas.press("Control+z");
      await expect(first).toHaveCount(0);
    } else if (name === "redoImport") {
      await button(panel, "되돌리기").click();
      await expect(tile("PFC")).toHaveCount(0);
      await button(panel, "다시 실행").click();
    } else if (name === "twoImports") {
      await bring("Bridge");
    } else if (repeat.includes(name)) {
      const tab = page.getByRole("tab", { name: name + ".litzsim", exact: true });
      const resistor = canvas.locator('[data-part="R1"]');
      if (name === "afterUndo") {
        await panel.locator('[data-library="resistor"]').click();
        await resistor.waitFor();
      } else if (name === "reopenedPlaced") {
        await tile("PFC").click();
        await first.waitFor();
      }
      await button(panel, "저장").click();
      await tab.waitFor();
      if (reopen) {
        await button(page, name + ".litzsim 닫기").click();
        await panel.waitFor({ state: "detached" });
        await button(previous, "열기…").click();
        await chooseFile(page, file(name));
        await tile("PFC").waitFor();
      }
      await bring("PFC", name === "later" ? "larger" : name === "noValues" ? "defaults" : "PFC");
      await expect(tab).toBeVisible();
      if (reopen) {
        await expect(button(panel, "되돌리기")).toBeDisabled();
        await expect(panel.locator("footer [data-hint]")).toHaveText("이미 있는 서브회로라 파일에 지정된 값은 쓰지 않습니다.");
        if (name === "reopenedPlaced") await remove(first);
      }
      if (name === "afterUndo") {
        await button(panel, "되돌리기").click();
        await expect(resistor).toHaveCount(0);
      }
    } else if (name === "invalidOverride") {
      await tile("PFC").click();
      await first.waitFor();
      await tile("PFC").click();
      const second = canvas.locator('[data-part="X2"]');
      await second.waitFor();
      await remove(first);
      await second.dblclick();
      const path = panel.getByRole("navigation", { name: "회로 경로" });
      await path.waitFor();
      await button(panel, "변수").click();
      await submit(panel.getByRole("textbox", { name: "새 변수 이름" }), "chk");
      await submit(panel.getByRole("textbox", { name: "새 변수 수식 또는 값" }), "1/(Lphase-0.0005)");
      await panel.locator('[data-variable-row="chk"]').waitFor();
      await button(path, "회로").click();
      await button(panel, "부품").click();
      await remove(second);
    } else {
      if (name === "replacePlaced") {
        await tile("PFC").click();
        await first.waitFor();
      }
      const changed = structuredClone(pfc);
      if (name !== "same") changed.subcircuits.PFC.variables.Lphase = "600uH";
      writeFileSync(file("PFC"), JSON.stringify(changed));
      await button(panel, "PFC 다시 가져오기").click();
      const dialog = page.getByRole("dialog", { name: "서브회로 다시 가져오기" });
      await button(dialog, "다시 가져오기").click();
      await dialog.waitFor({ state: "hidden" });
      writeFileSync(file("PFC"), JSON.stringify(pfc));
      if (name === "undoChange") await button(panel, "되돌리기").click();
      if (name === "replacePlaced") await remove(first);
    }
    await tile("PFC").click();
    await first.waitFor();
    const defaults = ["invalidOverride", "changed", "replacePlaced"].includes(name);
    const notice = panel.getByText(defaults
      ? "정의가 바뀌어 파일에 지정된 값 없이 놓았습니다."
      : "파일에 지정된 값으로 놓았습니다. 다음 블록은 기본값을 씁니다.", { exact: true });
    if (name === "noValues" || reopen) {
      await expect(panel.locator("footer [data-hint]")).not.toContainText("지정된 값");
    } else {
      await expect(notice).toBeVisible();
    }
    if (name === "twoImports") {
      await first.dblclick();
      await button(panel.getByRole("navigation", { name: "회로 경로" }), "회로").click();
      await tile("Bridge").click();
      await canvas.locator('[data-part="X2"]').waitFor();
      await expect(notice).toBeVisible();
    }
    await button(panel, "저장").click();
    await page.getByRole("tab", { name: name + ".litzsim", exact: true }).waitFor();
    const { X1, X2 } = JSON.parse(readFileSync(file(name), "utf8")).parts;
    saved[name] = X1.parameters;
    if (name === "twoImports") saved.bridge = X2.parameters;
    previous = panel;
  }
  const specified = { Lphase: 0.0005 };
  expect(saved).toEqual({
    resistor: specified, undoPlacement: specified, redoImport: specified, twoImports: specified, bridge: { Rcr: 0.77 },
    invalidOverride: {}, same: specified, changed: {}, undoChange: specified, replacePlaced: {},
    twice: specified, later: { Lphase: 0.0006 }, noValues: {}, afterUndo: specified, reopened: {},
    importWhilePlaced: { Lphase: 0.0006 }, reopenedPlaced: {},
  });
  return previous;
}

// A sampler with an external clock can travel as a definition. Its use in the
// destination must follow the destination's PWM, with no instance overrides.
async function checkClockFiles(page, work, expect, evidence, previous) {
  const panel = name => page.getByRole("tabpanel", { name: new RegExp("^" + name + "\\.litzsim(?:,|$)") });
  const canvas = owner => owner.getByRole("application", { name: "회로도 편집 영역" });
  const tile = owner => owner.locator('[data-library][data-definition="Sampler"]');
  const name = "digital-pwm-buck";
  const menu = label => page.getByRole("menuitem", { name: label, exact: true });
  const read = stem => JSON.parse(readFileSync(join(work, stem + ".litzsim"), "utf8"));
  async function example(from, suffix) {
    await button(from, "예제…").click();
    await button(page, "디지털 PWM 동기 벅 컨버터 사본 만들기").click();
    await button(page.getByRole("dialog"), "만들기").click();
    const result = panel(name + suffix);
    await canvas(result).waitFor();
    return result;
  }
  const source = await example(previous, "");
  const drawing = canvas(source);
  await drawing.locator('[data-part="ZOH_V"]').click({ button: "right" });
  await menu("서브회로로 만들기…").click();
  await submit(page.getByRole("textbox", { name: "정의 이름" }), "Sampler");
  const block = drawing.locator('[data-part="X1"]');
  await block.dblclick();
  const path = source.getByRole("navigation", { name: "회로 경로" });
  await path.waitFor();
  await button(source, "변수").click();
  await submit(source.getByRole("textbox", { name: "새 변수 이름" }), "Scale");
  await submit(source.getByRole("textbox", { name: "새 변수 수식 또는 값" }), "2");
  await source.locator('[data-variable-row="Scale"]').waitFor();
  await button(path, "회로").click();
  await button(source, "부품").click();

  const cases = ["기본 블록", "지정 블록", "정의 타일"];
  for (const [index, stem] of cases.entries()) {
    if (index === 1) {
      await block.click();
      await drawing.press("Enter");
      await submit(page.getByRole("textbox", { name: "Scale" }), "3");
    }
    await (index === 2 ? tile(source) : block).click({ button: "right" });
    await menu("파일로 저장…").click();
    await submit(page.getByRole("textbox", { name: "새 파일 이름" }), stem);
    const message = `바깥 PWM이 필요해 ${stem}.litzsim에 정의만 저장했습니다.`
      + (index === 1 ? " 블록에 지정한 값은 빠졌습니다." : "");
    await expect(source.getByText(message, { exact: true })).toBeVisible();
    await page.screenshot({ path: join(evidence, "clock-" + index + ".png"), animations: "disabled" });
    const saved = read(stem);
    expect(saved.parts).toEqual({});
    expect(saved.subcircuits.Sampler.source).toBeUndefined();
    expect(saved.subcircuits.Sampler.variables.Scale).toBe(2);
  }
  let current = source;
  for (const [index, stem] of cases.entries()) {
    const file = join(work, stem + ".litzsim");
    await button(current, "열기…").click();
    await chooseFile(page, file);
    const standalone = panel(stem);
    await tile(standalone).waitFor();
    await expect(canvas(standalone).locator("[data-part]")).toHaveCount(0);
    const suffix = "-" + (index + 2);
    current = await example(standalone, suffix);
    await button(current, "가져오기…").click();
    await chooseFile(page, file);
    await button(page.getByRole("dialog", { name: "서브회로 가져오기" }), "가져오기").click();
    await tile(current).dragTo(canvas(current), { targetPosition: { x: 85, y: 80 } });
    await canvas(current).locator('[data-part="X1"]').waitFor();
    await button(current, "저장").click();
    await expect.poll(() => read(name + suffix).parts.X1).toMatchObject({
      definition: "Sampler", clockInputs: { sync: "DPWM1" },
    });
    expect(read(name + suffix).parts.X1.parameters).toEqual({});
  }
}
