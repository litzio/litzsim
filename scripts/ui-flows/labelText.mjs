import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "도면 글자의 폭과 맞춤";
export const expected = "이름·값·단자 이름을 늘이거나 누르지 않고 Pretendard의 제 폭으로 그리며, 그린 글자가 코어가 계산한 상자에 들어맞고, 부품 옆에 쌓인 이름과 값은 부품 쪽 가장자리가 맞는다. 넓은 이름·좁은 이름·긴 이름, 회전·반전한 부품, 세로로 선 네트 라벨, 서브회로 블록과 어두운 테마에서도 같다";
export const files = ["plugin/schematic.jsx", "plugin/vendor/litzsim-schematic-sans/font.js"];

// The core that this run's plugin bundle carries: the screen must draw what it measured.
const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");
// The characters of the font the core measures with. Other text counts one em a character.
const MEASURED = /^[\x20-\x7e°µ·Ωαβθφ–−→]*$/;
const TOLERANCE = 0.05;

function renameParts(circuit, names) {
  const pin = id => { const [part, ...rest] = id.split("."); return [names[part] ?? part, ...rest].join("."); };
  const keys = (object, name) => Object.fromEntries(Object.entries(object).map(([key, value]) => [name(key), value]));
  circuit.parts = keys(circuit.parts, id => names[id] ?? id);
  circuit.layout = keys(circuit.layout, id => names[id] ?? id);
  for (const [net, pins] of Object.entries(circuit.nets)) circuit.nets[net] = pins.map(pin);
}

export async function run(page, work, log, expect, evidence) {
  let checked = 0;
  // Compare every label on the sheet with the box the core gives the same saved file.
  async function check(circuit, file, scope, name) {
    const canvas = circuit.getByRole("application", { name: "회로도 편집 영역" });
    const { labels } = JSON.parse(execFileSync(cli, ["layout", file, "--json", ...scope], { encoding: "utf8", maxBuffer: 1 << 26 }));
    await button(circuit, "전체 보기").click();
    await expect.poll(() => page.evaluate(() => [...document.fonts].some(face => face.family.includes("LitzSim Schematic Sans") && face.status === "loaded")),
      "도면 글꼴을 읽음").toBe(true);
    // Where the letters start and how far they advance, in scene coordinates before a label's
    // turn. The bounding box is not used: it follows the ink, which can pass the advance.
    const drawn = await canvas.locator("text[data-label]").evaluateAll(nodes => Object.fromEntries(nodes.map(node => {
      const style = getComputedStyle(node);
      return [node.dataset.label, {
        x: node.getStartPositionOfChar(0).x, width: node.getComputedTextLength(), at: Number(node.getAttribute("x")),
        stretched: node.hasAttribute("textLength") || node.hasAttribute("lengthAdjust"), family: style.fontFamily,
        ligatures: style.fontVariantLigatures, features: style.fontFeatureSettings, weight: Number(style.fontWeight), size: parseFloat(style.fontSize),
      }];
    })));
    expect(Object.keys(drawn).sort(), `${name}: 코어와 같은 라벨`).toEqual(labels.map(label => label.id).sort());
    for (const label of labels) {
      const text = drawn[label.id];
      const { min, max } = label.bounds;
      const { padding, fontSize, fontWeight } = label.metrics;
      const where = `${name} ${label.id} "${label.text}"`;
      expect(text.stretched, `${where}: 늘이거나 누르지 않음`).toBe(false);
      expect([text.size, text.weight], `${where}: 코어가 정한 크기와 굵기`).toEqual([fontSize, fontWeight]);
      expect(text.family, `${where}: 코어가 잰 글꼴 먼저, 그다음 Litzio 본문 글꼴`).toMatch(/^"LitzSim Schematic Sans", "Pretendard Variable"/);
      expect(text.ligatures, `${where}: 문맥 대체 없음`).toContain("no-contextual");
      expect(text.features, `${where}: I와 l을 구별하는 모양`).toContain("cv08");
      const axis = label.rotation ? 1 : 0;
      const room = max[axis] - min[axis] - 2 * padding;
      expect(text.width, `${where}: 글자가 상자 안 (${text.width.toFixed(2)}/${room})`).toBeLessThanOrEqual(room + TOLERANCE);
      if (MEASURED.test(label.text)) {
        expect(room - text.width, `${where}: 상자가 글자 폭 그대로 (${text.width.toFixed(2)}/${room})`).toBeLessThan(2 + TOLERANCE);
      }
      if (label.rotation) {
        expect(Math.abs(text.at - (min[0] + max[0]) / 2), `${where}: 세로 글자는 상자 중심`).toBeLessThan(TOLERANCE);
        expect(Math.abs(text.x + text.width / 2 - text.at), `${where}: 세로 글자는 제 중심에서 돈다`).toBeLessThan(TOLERANCE);
      } else if (label.align === "start") {
        expect(Math.abs(text.x - (min[0] + padding)), `${where}: 왼쪽 가장자리에서 시작`).toBeLessThan(TOLERANCE);
      } else if (label.align === "end") {
        expect(Math.abs(text.x + text.width - (max[0] - padding)), `${where}: 오른쪽 가장자리에서 끝남`).toBeLessThan(TOLERANCE);
      } else {
        expect(Math.abs(text.x + text.width / 2 - (min[0] + max[0]) / 2), `${where}: 상자 가운데`).toBeLessThan(TOLERANCE);
      }
      checked += 1;
    }
    // A name and its value beside a part share the edge that faces the part.
    let stacks = 0;
    for (const name of labels.filter(label => label.kind === "id" && label.align)) {
      const value = labels.find(label => label.kind === "value" && label.partId === name.partId);
      if (!value) continue;
      expect(value.align, `${name.partId}: 값도 같은 쪽에 맞춤`).toBe(name.align);
      const edge = text => name.align === "start" ? text.x : text.x + text.width;
      expect(Math.abs(edge(drawn[name.id]) - edge(drawn[value.id])), `${name.partId}: 이름과 값의 부품 쪽 가장자리`).toBeLessThan(TOLERANCE);
      stacks += 1;
    }
    await canvas.screenshot({ path: join(evidence, name + ".png") });
    return { drawn, stacks, aligned: side => labels.filter(label => label.align === side).length };
  }

  await page.setViewportSize({ width: 1440, height: 900 });
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const buck = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  const file = join(work, "buck.litzsim");
  // Names of extreme width, a long name, mirrored and turned parts, a value under a mirrored
  // MOSFET and two net labels, one of them upright. The editor reloads the saved copy.
  const circuit = JSON.parse(readFileSync(file, "utf8"));
  renameParts(circuit, { L1: "WWWW", C1: "llll", R1: "Cmp1H_inner", D1: "Iref", VC: "PI_V" });
  circuit.parts.Q1.parameters.onResistance_ohm = 0.01;
  Object.assign(circuit.layout.Q1, { x: 8, y: 1, rotation: 0, mirror: "horizontal" });
  Object.assign(circuit.layout.llll, { rotation: 180 });
  Object.assign(circuit.layout.Iref, { mirror: "horizontal" });
  circuit.parts.TagWide = { type: "label", parameters: { text: "WWWW" } };
  circuit.parts.TagThin = { type: "label", parameters: { text: "llll" } };
  circuit.layout.TagWide = { x: 28, y: 1, rotation: 270 };
  circuit.layout.TagThin = { x: 28, y: 6 };
  circuit.nets.output.push("TagWide.p");
  circuit.nets.ground.push("TagThin.p");
  delete circuit.routes;
  writeFileSync(file, JSON.stringify(circuit, null, 2));
  await buck.locator('[data-label="WWWW:id"]').waitFor({ timeout: 15000 });

  const names = await check(buck, file, [], "names-light");
  // Four of each letter: the widest name is about four times the narrowest, not the same length.
  const width = id => names.drawn[id].width;
  expect(width("WWWW:id") / width("llll:id"), "WWWW와 llll의 폭 비").toBeGreaterThan(3.5);
  expect(width("TagWide:id") / width("TagThin:id"), "네트 라벨 WWWW와 llll의 폭 비").toBeGreaterThan(3.5);
  expect(names.stacks, "부품 옆에 쌓인 이름과 값").toBeGreaterThanOrEqual(3);
  expect(names.aligned("end"), "부품 왼쪽에 놓인 이름과 값").toBeGreaterThanOrEqual(2);
  log(`ok names: 쌓인 묶음 ${names.stacks}개`);

  // The paper and its letters are the same in the dark theme.
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  const setTheme = name => expect(async () => {
    if (await theme.getAttribute("aria-label") !== `색상 모드: ${name}`) await theme.click();
    await expect(theme).toHaveAccessibleName(`색상 모드: ${name}`, { timeout: 500 });
  }).toPass();
  await setTheme("다크");
  try {
    await check(buck, file, [], "names-dark");
  } finally {
    await setTheme("라이트");
  }

  // A subcircuit block names its terminals beyond their tips; ports carry their names inside.
  await button(buck, "예제…").click();
  const home = page.getByRole("tabpanel", { name: "LitzSim", exact: true });
  await button(home, "PFC 서브회로 사본 만들기").click();
  await button(page.getByRole("dialog"), "만들기").click();
  const pfc = page.getByRole("tabpanel", { name: /^pfc-stage\.litzsim(?:,|$)/ });
  const canvas = pfc.getByRole("application", { name: "회로도 편집 영역" });
  await canvas.waitFor({ timeout: 20000 });
  const path = pfc.getByRole("navigation", { name: "회로 경로" });
  const stage = join(work, "pfc-stage.litzsim");
  const top = await check(pfc, stage, [], "pfc-top");
  expect(top.aligned("end"), "블록 왼쪽 단자의 이름").toBeGreaterThanOrEqual(2);
  await canvas.locator('[data-part="X2"]').dblclick();
  await expect(path.getByText(/\(PFC\)$/), "열린 PFC 정의").toBeVisible();
  await check(pfc, stage, ["--in", "PFC"], "pfc-stage");
  await canvas.locator('[data-part="X1"]').dblclick();
  await expect(path.getByText(/\(PfcControl\)$/), "열린 PfcControl 정의").toBeVisible();
  await check(pfc, stage, ["--in", "PfcControl"], "pfc-control");
  return `라벨 ${checked}개가 코어 상자와 일치`;
}
