import { setTimeout as delay } from "node:timers/promises";

const button = (scope, name) => scope.getByRole("button", { name, exact: true });

async function start(page, work, action) {
  await button(page.getByRole("navigation", { name: "앱" }), "폴더 열기…").click();
  const dialog = page.getByRole("dialog");
  await button(dialog, "경로 입력").click();
  await dialog.getByRole("combobox", { name: "폴더 경로" }).fill(work + "\\");
  await button(dialog, "“work” 열기").click();
  await button(page, "탐색기 접기").click();
  await button(page, "LitzSim").click();
  if (action === "새 회로…") {
    await button(page, "개루프 벅 컨버터 사본 만들기").locator("[data-background]").waitFor();
  }
  await button(page, action).click();
  await button(dialog, "만들기").click();
  const canvas = page.getByRole("application", { name: "회로도 편집 영역" });
  await canvas.waitFor();
  return canvas;
}

// Observe only this canvas, after the empty plot and before selecting VC_V.
// Grid lines start a new subpath each time. A trace joins successive samples.
function observeTrace(canvas) {
  const ctx = canvas.getContext("2d");
  const { clearRect, moveTo, lineTo, stroke } = ctx;
  let points = 0, firstX, firstY, varying;
  ctx.clearRect = function (...args) {
    canvas.tracePoints = 0;
    return clearRect.apply(this, args);
  };
  ctx.moveTo = function (x, y) {
    points = 1;
    firstX = x;
    firstY = y;
    varying = false;
    return moveTo.call(this, x, y);
  };
  ctx.lineTo = function (x, y) {
    if (x > firstX && Number.isFinite(x) && Number.isFinite(y)) {
      points++;
      if (y !== firstY) varying = true;
    }
    return lineTo.call(this, x, y);
  };
  ctx.stroke = function (...args) {
    stroke.apply(this, args);
    if (points >= 3 && varying) canvas.tracePoints = points;
    points = 0;
  };
}

async function waitForRun(circuit) {
  const status = circuit.getByRole("status").filter({ hasText: /^(완료|실행 실패|중지됨)/ });
  const progress = circuit.getByRole("progressbar", { name: "해석 진행", exact: true });
  const started = performance.now();
  let lastProgress = started, highest = 0;
  do {
    if (await status.count()) {
      const result = await status.textContent();
      if (!result.startsWith("완료")) throw new Error(result);
      return;
    }
    // The progress element appears only for longer runs. Its value retains
    // advances too small to change the rounded percentage on the button.
    const value = await progress.evaluateAll(elements => elements[0]?.value);
    if (value > highest) {
      highest = value;
      lastProgress = performance.now();
    }
    await delay(250);
  } while (performance.now() - lastProgress < 10_000 && performance.now() - started < 120_000);
  throw new Error(`Run timed out at ${highest * 100}% after ${Math.round(performance.now() - started)} ms`);
}

async function waveform(page, work, log) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: "buck.litzsim", exact: true });
  await button(circuit, "부품").click();
  await circuit.getByRole("button", { name: /^속성 패널 숨기기/ }).click();
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await button(circuit, "파형 보기").click();
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  await button(circuit, "전체 보기").click();
  const graph = wave.getByLabel(/^그래프 1:/);
  await graph.evaluate(observeTrace);
  await button(wave, "그래프 1에 신호 추가").click();
  await page.getByRole("checkbox", { name: "VC_V" }).check();
  await page.keyboard.press("Escape");
  const canvas = await graph.elementHandle();
  log("Checking VC_V stroke in graph 1");
  const points = await page.waitForFunction(el =>
    el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) &&
    el.getAttribute("aria-label").includes("VC_V") && el.tracePoints, canvas);
  return "VC_V stroke points " + await points.jsonValue();
}

async function quickInsert(page, work) {
  const canvas = await start(page, work, "새 회로…");
  const point = await canvas.evaluate(element => {
    const background = element.querySelector("[data-background]");
    if (element.querySelector("[data-part]")) throw new Error("Open a fresh empty circuit.");
    if (!background?.getAttribute("fill")?.startsWith("url(")) throw new Error("Turn on the schematic grid.");
    const preview = [...document.querySelectorAll("[data-background]")].find(node =>
      node !== background && node.ownerSVGElement?.querySelector("pattern")
      && node.getBoundingClientRect().width === 0);
    if (!preview) throw new Error("Keep the start screen with its preview open in the background.");

    const { left, top, width, height } = element.getBoundingClientRect();
    return { x: left + width / 2, y: top + height / 2 };
  });

  await page.mouse.dblclick(point.x, point.y);
  const search = page.getByRole("textbox", { name: "삽입할 소자 검색" });
  await search.waitFor({ timeout: 2000 });
  if (!await search.evaluate(element => element === document.activeElement)) {
    throw new Error("Expected focus in the quick-insert search.");
  }
  await page.keyboard.press("Escape");
  await search.waitFor({ state: "hidden" });
  return "Quick insert opened on the gridded canvas with the start screen in the background.";
}

async function wireMenu(page, work) {
  const canvas = await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  const branch = '[data-segment][data-net="voltage_sample"]';
  const parts = async () => canvas.locator("[data-part]").evaluateAll(nodes => nodes.map(node => node.dataset.part));

  await button(page, "전체 보기").click();
  const before = await parts();
  await canvas.locator('[data-part="ERR_I"]').click();
  await canvas.locator('[data-part="PI_I"]').click({ modifiers: ["Control"] });

  // An SVG path's bounding-box center can miss the ink. Click its actual midpoint.
  const wire = await canvas.locator(branch).evaluateAll(paths => {
    const longest = paths.reduce((a, b) => a.getTotalLength() > b.getTotalLength() ? a : b);
    const midpoint = longest.getPointAtLength(longest.getTotalLength() / 2);
    const { x, y } = midpoint.matrixTransform(longest.getScreenCTM());
    return { x, y };
  });
  await page.keyboard.down("Control");
  await page.mouse.click(wire.x, wire.y);
  await page.keyboard.up("Control");
  // Horizontal SVG paths have zero bounding-box height. Check the painted hit target.
  const selected = canvas.locator(`${branch}[data-selected]`);
  await selected.waitFor({ state: "attached" });
  if (!await selected.evaluate((path, { x, y }) => document.elementsFromPoint(x, y).includes(path), wire)) {
    throw new Error("Selected branch is not under the pointer.");
  }
  const selectedParts = await canvas.locator("[data-part][data-selected]").count();
  if (selectedParts !== 2) throw new Error(`Expected two selected parts, got ${selectedParts}`);

  await page.mouse.click(wire.x, wire.y, { button: "right" });
  const remove = page.getByRole("menuitem", { name: /삭제/ });
  const label = await remove.innerText();
  await remove.click();
  await canvas.locator(branch).first().waitFor({ state: "detached" });
  const after = await parts();
  const missing = before.filter(id => !after.includes(id));
  if (label !== "도선 삭제" || missing.length) {
    throw new Error(`Expected only the wire branch to be removed, got “${label}” and missing parts [${missing}]`);
  }
  return "The voltage sample branch was removed and every part is still present.";
}

export const flows = { waveform, quickInsert, wireMenu };
