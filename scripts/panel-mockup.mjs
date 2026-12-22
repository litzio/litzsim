// SPIKE #959: captures and counts for the variable view mockups. Not a product flow.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { button, start, waitForRun } from "./ui-actions.mjs";

const CIRCUIT = join(import.meta.dirname, "../tmp/959/variables-20.litzsim");
const ADD = [["Vd", "0.7"], ["Ron", "20m"], ["Tj", "100"], ["kT", "Ron*(1 + 0.004*(Tj - 25))"], ["Pcond", "Iout**2*kT*D"]];
const LOADS = ["5", "1.5", "2.5"];
const GROUPED = `# 입력과 부하
Vin = 12        # 입력 전압
Vref = 5        # 출력 지령
Rload = 2.5
Rstep = 5       # 10 ms에 병렬로 붙는 부하
tstep = 10m

# 전력단
fsw = 100k
L = 100u
C = 220u
ESR = 10m
D = Vref/Vin
dIL = Vref*(1 - D)/(L*fsw)
fLC = 1/(2*pi*sqrt(L*C))
Ksk = 1.2
dV = Vref*(1 - Vref/Vin)/(8*L*C*fsw**2)
  + ESR*Vref*(1 - Vref/Vin)/(L*fsw)
  * sqrt(1 + (Rload/(2*pi*fsw*L*Ksk))**2)/(1 - D)*Ksk

# 손실
Iout = Vref/Rload
Pout = Vref*Iout
Vd = 0.7
Ron = 20m
Tj = 100
kT = Ron*(1 + 0.004*(Tj - 25))
Pcond = Iout**2*kT*D

# 제어기
Kp = 0.02
Ki = 50
wc = 2*pi*10k
Gc = Kp + Ki/s
Gf = wc/(s + wc)
`;

function measure([panel, wave]) {
  const vw = innerWidth;
  const clip = (el, box = { left: 0, right: vw }) => {
    if (!el) return 0;
    const r = el.getBoundingClientRect();
    if (!r.width || getComputedStyle(el).display === "none") return 0;
    return Math.max(0, Math.round(Math.min(r.right, box.right, vw) - Math.max(r.left, box.left, 0)));
  };
  const height = el => el ? Math.round(el.getBoundingClientRect().height) : 0;
  const frame = panel?.querySelector("section[aria-label='LitzSim 회로 편집기'] > div");
  const box = frame ? frame.getBoundingClientRect() : { left: 0, right: vw };
  const canvas = panel?.querySelector('[role="application"][aria-label="회로도 편집 영역"]');
  const variables = panel?.querySelector("[data-left-view='variables']");
  const props = panel?.querySelector("[data-panel='properties']");
  const input = [...(props?.querySelectorAll("input") ?? [])].find(item => item.getBoundingClientRect().width);
  return {
    editorTab: clip(panel), variables: clip(variables, box), variablesHeight: height(variables),
    canvas: clip(canvas, box), canvasHeight: height(canvas), properties: clip(props, box),
    input: input ? clip(input, box) : 0, frameScroll: frame ? frame.scrollWidth - frame.clientWidth : 0, wave: clip(wave),
  };
}

export function panelFlow(mode) {
  return async function run(page, work, log, expect) {
    const shots = join(import.meta.dirname, "../tmp/959/panel", mode);
    mkdirSync(shots, { recursive: true });
    const results = { mode, counts: {} };
    let keys = 0, clicks = 0;
    const count = name => { results.counts[name] = { keys, clicks }; keys = 0; clicks = 0; };
    const type = async text => { await page.keyboard.type(text); keys += [...text].length; };
    const press = async key => { await page.keyboard.press(key); keys += 1; };
    const click = async locator => { await locator.click(); clicks += 1; };
    const circuit = page.getByRole("tabpanel", { name: /^buck-s-variables\.litzsim/ });
    const wave = page.getByRole("tabpanel", { name: /^파형 · buck-s-variables/ });
    const shot = async name => {
      await delay(400);
      // The sheet keeps the caret column; show each line from its start in the captures.
      if (mode === "na" && name !== "2-long") await panel.getByRole("combobox", { name: "변수 시트" }).evaluate(node => { node.scrollLeft = 0; }).catch(() => {});
      const handles = [await circuit.elementHandle(), await wave.elementHandle({ timeout: 300 }).catch(() => null)];
      results[name] = await page.evaluate(measure, handles);
      await page.screenshot({ path: join(shots, name + ".png") });
    };

    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.evaluate(value => { globalThis.litzsimVariablePanel = value; }, mode);
    await start(page, work, "s-수식으로 보상하는 벅 컨버터 사본 만들기");
    writeFileSync(join(work, "buck-s-variables.litzsim"), readFileSync(CIRCUIT));
    const reload = button(page, "다시 불러오기");
    await page.waitForTimeout(1500);
    if (await reload.isVisible()) await reload.click();
    await button(circuit, "전체 보기").click();
    await button(circuit, "변수").click();
    const panel = circuit.locator("[data-left-view='variables']");
    if (mode === "na") await expect(panel.getByRole("combobox", { name: "변수 시트" })).toHaveValue(/dV = /);
    else await expect(panel.getByText("dV", { exact: true }).or(panel.getByRole("textbox", { name: "dV 이름" })).first()).toBeVisible();
    await shot("0-overview");

    // (1) Five variables in a row.
    if (mode === "na") {
      const sheet = panel.getByRole("combobox", { name: "변수 시트" });
      await click(sheet);
      await press("Control+End");
      for (const [name, value] of ADD) { await type(`${name} = ${value}`); await press("Enter"); }
      await expect(panel.getByLabel("줄별 계산 결과")).toContainText("43.3333 m");
    } else {
      const newName = panel.getByRole("textbox", { name: "새 변수 이름" });
      await click(newName);
      for (const [name, value] of ADD) { await type(name); await press("Tab"); await type(value); await press("Enter"); await delay(150); }
      if (mode === "ga") await expect(panel.getByRole("option").filter({ hasText: "Pcond" })).toBeVisible();
      else await expect(panel.getByRole("textbox", { name: "Pcond 수식 또는 값" })).toHaveValue(ADD[4][1]);
    }
    count("add5");
    await shot("1-add5");

    // (2) Edit the long formula: append *Ksk.
    if (mode === "na") {
      await click(panel.getByRole("combobox", { name: "변수 시트" }));
      const sheet = panel.getByRole("combobox", { name: "변수 시트" });
      const at = await sheet.evaluate(node => node.value.indexOf("\n", node.value.indexOf("dV = ")));
      await sheet.evaluate((node, position) => node.setSelectionRange(position, position), at);
      await type("*Ksk");
      await shot("2-long");
      await press("ArrowDown");
    } else {
      if (mode === "ga") {
        await click(panel.getByRole("option").filter({ hasText: /^dV/ }));
        await press("Enter");
      } else await click(panel.getByRole("textbox", { name: "dV 수식 또는 값" }));
      await press("Control+End");
      await type("*Ksk");
      await shot("2-long");
      await press("Enter");
    }
    await delay(500);
    count("longEdit");

    // (3) Find Rload, change it, run and look at the waveform. Three times.
    for (const [index, value] of LOADS.entries()) {
      if (mode === "na") {
        const sheet = panel.getByRole("combobox", { name: "변수 시트" });
        const lineText = await sheet.evaluate(node => node.value.split("\n").find(item => item.startsWith("Rload")));
        const y = await sheet.evaluate(node => node.value.split("\n").findIndex(item => item.startsWith("Rload")));
        await sheet.evaluate((node, line) => { node.focus(); node.scrollTop = Math.max(0, line * 20 - 100); }, y);
        await sheet.evaluate((node, line) => {
          const start = node.value.split("\n").slice(0, line).join("\n").length + (line ? 1 : 0);
          node.setSelectionRange(start + node.value.split("\n")[line].length, start + node.value.split("\n")[line].length);
        }, y);
        clicks += 1;
        for (let i = 0; i < lineText.length - "Rload = ".length; i += 1) await press("Backspace");
        await type(value);
        await press("ArrowDown");
      } else if (mode === "ga") {
        await click(panel.getByRole("textbox", { name: "변수 찾기" }));
        await press("Control+A");
        await type("Rl");
        await press("Enter");
        await press("Control+A");
        await type(value);
        await press("Enter");
      } else {
        const cell = panel.getByRole("textbox", { name: "Rload 수식 또는 값" });
        if (!await cell.evaluate(node => { const r = node.getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight && !!document.elementFromPoint(r.x + 5, r.y + 5)?.closest("input"); })) clicks += 1;
        await click(cell);
        await press("Control+A");
        await type(value);
        await press("Enter");
      }
      await delay(400);
      if (index === 1) await shot("3-edit-with-wave");
      await click(button(circuit, "실행"));
      // The previous run's "완료" stays until the new run is accepted.
      await circuit.getByRole("button", { name: /^■ 중지/ }).waitFor({ timeout: 5000 }).catch(() => {});
      await button(circuit, "실행").waitFor({ timeout: 120000 });
      await waitForRun(circuit);
      await wave.waitFor();
      if (index === 0) {
        await delay(800);
        await button(wave, "그래프 1에 신호 추가").click();
        await page.getByRole("checkbox", { name: "VC_V", exact: true }).check();
        await page.keyboard.press("Escape");
        await shot("3-run");
      }
    }
    count("runThree");

    // (4) Where is Rload used?
    if (mode === "ga") await click(panel.getByRole("option").filter({ hasText: /^Rload/ }));
    if (mode === "na") {
      const sheet = panel.getByRole("combobox", { name: "변수 시트" });
      await sheet.evaluate(node => { const at = node.value.indexOf("Rload = "); node.focus(); node.setSelectionRange(at, at); });
      await sheet.press("ArrowRight");
      clicks += 1;
    }
    count("uses");
    await shot("4-uses");

    // (5) Related variables of dV.
    if (mode === "ga") {
      await click(panel.getByRole("textbox", { name: "변수 찾기" }));
      await press("Control+A");
      await press("Backspace");
      await click(panel.getByRole("option").filter({ hasText: /^dV/ }));
    }
    if (mode === "na") {
      // Mocked arrangement: the user groups lines under notes and breaks dV into three lines.
      const sheet = panel.getByRole("combobox", { name: "변수 시트" });
      await sheet.fill(GROUPED);
      await sheet.evaluate(node => { const at = node.value.indexOf("dV = "); node.focus(); node.setSelectionRange(at, at); node.scrollTop = 0; });
      await sheet.press("ArrowRight");
      await delay(800);
    }
    count("related");
    await shot("5-related");
    writeFileSync(join(shots, "results.json"), JSON.stringify(results, null, 2));
    return JSON.stringify(results.counts);
  };
}
