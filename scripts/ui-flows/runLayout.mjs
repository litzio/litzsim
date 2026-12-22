import { appendFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { button, start, waitForRun } from "../ui-actions.mjs";

// Spike #960 only: captures and widths for the run layout mockups. Not a regression flow.
export const feature = "시안 #960: 실행 뒤 편집 탭 배치";
export const expected = "같은 순서로 다섯 장면을 찍고 도면·입력 칸·파형 폭을 적는다";
export const files = [];

const plan = () => process.env.RUN_LAYOUT_PLAN || "current";
const out = () => {
  const dir = join(process.env.RUN_LAYOUT_OUT, plan() + "-" + (process.env.VERIFY_UI_VIEWPORT ?? "1440x900"));
  mkdirSync(dir, { recursive: true });
  return dir;
};

// Visible widths, clipped to the editor frame and to the window.
function measure([panel, wave]) {
  const vw = innerWidth;
  const clip = (el, box) => {
    if (!el) return 0;
    const r = el.getBoundingClientRect();
    if (!r.width || getComputedStyle(el).display === "none") return 0;
    const left = Math.max(r.left, box.left, 0), right = Math.min(r.right, box.right, vw);
    return Math.max(0, Math.round(right - left));
  };
  const frame = panel?.querySelector("section[aria-label='LitzSim 회로 편집기'] > div");
  const box = frame ? frame.getBoundingClientRect() : { left: 0, right: vw };
  const canvas = panel?.querySelector('[role="application"][aria-label="회로도 편집 영역"]');
  const left = panel?.querySelector("[data-left-view]");
  const props = panel?.querySelector("[data-panel='properties']");
  const overlay = panel?.querySelector("[data-spike-overlay-properties]");
  const inputs = [...(props?.querySelectorAll("input") ?? []), ...(overlay?.querySelectorAll("input") ?? [])]
    .filter(input => input.getBoundingClientRect().width);
  const clipped = inputs.filter(input => input.getBoundingClientRect().right > Math.min(box.right, vw) + 1).length;
  const firstInput = inputs[0];
  const visible = el => el && el.checkVisibility() ? el : null;
  return {
    editorTab: clip(panel, { left: 0, right: vw }),
    leftView: left?.dataset.leftView ?? "없음",
    leftPanel: clip(left, box),
    canvas: clip(canvas, box),
    properties: clip(props, box) || clip(overlay, { left: 0, right: vw }),
    input: firstInput ? clip(firstInput, box) : 0,
    inputsClipped: `${clipped}/${inputs.length}`,
    frameScroll: frame ? frame.scrollWidth - frame.clientWidth : 0,
    wave: clip(visible(wave), { left: 0, right: vw }),
    focusedInput: document.activeElement?.tagName === "INPUT" ? clip(document.activeElement, { left: 0, right: vw }) : 0,
  };
}

export async function run(page, work, log, expect) {
  const dir = out();
  const record = (name, m) => {
    const line = `${plan()}\t${process.env.VERIFY_UI_VIEWPORT}\t${name}\t${JSON.stringify(m)}`;
    log(line);
    appendFileSync(join(process.env.RUN_LAYOUT_OUT, "widths.tsv"), line + "\n");
  };
  const shot = async name => {
    await delay(400);
    const handles = [await circuit.elementHandle(), await page.getByRole("tabpanel", { name: /^파형 · buck-dual-loop/ }).elementHandle({ timeout: 500 }).catch(() => null)];
    record(name, await page.evaluate(measure, handles));
    await page.screenshot({ path: join(dir, name + ".png") });
  };
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim/ });
  await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  await circuit.getByRole("button", { name: "전체 보기" }).click();

  // Before the run: the three left states.
  await shot("0a-before-library");
  await button(circuit, "부품").click();
  await shot("0b-before-none");
  await button(circuit, "변수").click();
  await shot("1-before");

  // Run with the variables view open.
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck-dual-loop.litzsim" });
  await wave.waitFor();
  await delay(1000);
  if (plan() === "c") {
    // Drag the Host's group boundary: the editor keeps room for variables, 480 px of drawing and properties.
    const handle = page.locator(".editor-group-resize");
    const box = await handle.boundingBox();
    const main = await page.evaluate(() => innerWidth);
    const target = Math.min(main - 432 - 4, 72 + 1290);
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(target, box.y + box.height / 2, { steps: 10 });
    await page.mouse.up();
    await delay(500);
  }
  await button(wave, "그래프 1에 신호 추가").click();
  for (const name of ["C1_V", "L1_A"]) await page.getByRole("checkbox", { name, exact: true }).check();
  await page.keyboard.press("Escape");
  await shot("2-after-run");

  // Change a variable.
  const value = circuit.getByRole("textbox", { name: "Imax 수식 또는 값" });
  await value.click();
  await value.fill("3");
  await shot("3-variable");
  await value.press("Enter");

  // Pick a part and edit a property.
  // Bring L1 into the drawing's own scroll area without scrolling the editor frame.
  await circuit.locator('[role="application"]').evaluate(canvas => {
    const part = canvas.querySelector('[data-part="L1"]');
    const a = canvas.getBoundingClientRect(), b = part.getBoundingClientRect();
    canvas.scrollLeft += b.left + b.width / 2 - (a.left + Math.min(a.width, innerWidth - a.left) / 2);
    canvas.scrollTop += b.top + b.height / 2 - (a.top + a.height / 2);
  });
  // Plan a folds the panel while narrow: the value popover beside the part edits the value.
  if (plan() === "a") await circuit.locator('[data-part="L1"]').first().dblclick({ force: true });
  else await circuit.locator('[data-part="L1"]').first().click({ force: true });
  const inductance = page.getByRole("textbox", { name: /^인덕턴스/ }).first();
  await inductance.click().catch(() => log("인덕턴스 칸을 누를 수 없음"));
  await shot("4-property");
  await page.keyboard.press("Escape");

  // Other left states while the waveform stays open.
  await button(circuit, "부품").click();
  await shot("6a-split-library");
  await button(circuit, "부품").click();
  await shot("6b-split-none");
  await button(circuit, "변수").click();

  // Close the waveform tab (Host tab close).
  await page.getByRole("tab", { name: /파형 · buck-dual-loop/ }).hover();
  const close = page.getByRole("button", { name: /파형 · buck-dual-loop.litzsim.*닫기|닫기.*파형/ }).first();
  if (await close.count()) await close.click();
  else log("파형 탭 닫기 단추를 찾지 못함");
  await shot("5-closed");
}
