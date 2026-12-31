import { renameSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { parseSI } from "../plugin/parts.js";

export const button = (scope, name) => scope.getByRole("button", { name, exact: true });

// Hide only this flow's completed runs, then put them back before opening the waveform.
export async function checkRunRefresh(page, work, circuit, expect, open, missing) {
  const runs = join(work, "runs", circuit);
  const hidden = join(work, "hidden");
  const focus = () => page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(open).toBeEnabled();
  renameSync(runs, hidden);
  try {
    await focus();
    await expect(missing, "초점 복귀 후 정리된 실행 표시").toBeVisible();
  } finally {
    renameSync(hidden, runs);
  }
  await focus();
  await expect(open, "초점 복귀 후 파형 열기 복원").toBeEnabled();
}

// Click an item that closes its own window. The window can be gone before Playwright finishes
// the click, which it reports as an error. Accept only that error, and only once the click was
// under way. The close event is required either way.
export async function clickToClose(item) {
  const closed = item.page().waitForEvent("close");
  closed.catch(() => {}); // A failed click is reported first. The wait is checked below.
  await item.click().catch(error => {
    if (!/has been closed[\s\S]*performing click action/.test(error.message)) throw error;
  });
  await closed;
}

export async function start(page, work, action) {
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

// The folder a Litzio path dialog is showing.
export const shownFolder = dialog => dialog.getByRole("navigation", { name: "폴더 위치" }).locator('[aria-current="location"]');

// Choose a file in Litzio's file dialog by typing its path.
export async function chooseFile(page, file) {
  const dialog = page.getByRole("dialog", { name: "파일 선택" });
  await button(dialog, "경로 입력").click();
  await dialog.getByRole("combobox", { name: "파일 경로" }).fill(file);
  await dialog.getByRole("option", { name: file.split("\\").at(-1), selected: true }).waitFor();
  await button(dialog, "선택").click();
  await dialog.waitFor({ state: "hidden" });
}

// Observe only this canvas, after the empty plot and before selecting a signal.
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

export async function waitForRun(circuit) {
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

/** The waveform header button that names the shown run; `data-run-id` holds its ID. */
export const runPicker = wave => wave.getByRole("button", { name: /^실행 기록/ });

/** Open the run table. It is in the window's overlay, not in the waveform panel. */
export async function openRuns(wave) {
  await runPicker(wave).click();
  const table = wave.page().getByRole("grid", { name: "실행 기록" });
  await table.waitFor();
  return table;
}

export async function chooseRun(wave, runId) {
  const table = await openRuns(wave);
  await table.locator(`[data-run-id="${runId}"]`).getByRole("gridcell").first().click();
  await table.waitFor({ state: "hidden" });
}

export async function runAgain(circuit, wave) {
  // A short run can replace "완료" between polls. The run selected in the waveform tab
  // tells the new result from the previous one. A failed run leaves it unchanged.
  const selected = runPicker(wave);
  const previous = await selected.getAttribute("data-run-id");
  await button(circuit, "실행").click();
  await wave.page().waitForFunction(([picker, value, editor]) => picker.dataset.runId !== value
    || [...editor.querySelectorAll('[role="status"]')].some(item => /^(실행 실패|중지됨)/.test(item.textContent)),
    [await selected.elementHandle(), previous, await circuit.elementHandle()], { timeout: 60_000 });
  await waitForRun(circuit);
}

export async function checkTrace(page, wave, log, signal = "VC_V", checkChannels) {
  const graph = wave.getByLabel(/^그래프 1:/);
  await graph.evaluate(observeTrace);
  await button(wave, "그래프 1에 신호 추가").click();
  const channel = name => page.getByRole("checkbox", { name, exact: true });
  await checkChannels?.(channel);
  await channel(signal).check();
  await page.keyboard.press("Escape");
  const canvas = await graph.elementHandle();
  log(`Checking ${signal} stroke in graph 1`);
  const points = await page.waitForFunction(([el, name]) =>
    el.checkVisibility({ opacityProperty: true, visibilityProperty: true }) &&
    el.getAttribute("aria-label").includes(name) && el.tracePoints, [canvas, signal]);
  return `${signal} stroke points ${await points.jsonValue()}`;
}

// The A–B average shown in the cursor table, in base units. NaN while the row is absent.
export async function cursorAverage(wave, signal) {
  const row = wave.getByRole("table", { name: "커서 값" }).getByRole("row")
    .filter({ has: wave.page().getByRole("rowheader", { name: signal, exact: true }) });
  const [text = ""] = await row.getByRole("cell").nth(3).allInnerTexts();
  return parseSI(text.slice(0, -1));
}

export async function pageClipboard(page) {
  // Keep a page clipboard instead of the desktop one. A denied read uses the copy kept on screen.
  await page.evaluate(() => {
    let text = "";
    const define = (name, value) => Object.defineProperty(navigator.clipboard, name, { configurable: true, value });
    define("writeText", async value => { text = value; });
    define("readText", () => Promise.reject(new DOMException("Denied in the flow", "NotAllowedError")));
    DataTransfer.prototype.getData = () => text;
  });
}

export async function submit(input, value) {
  await input.fill(value);
  await input.press("Enter");
}

export async function composeHangul(input, expect, key = "Enter") {
  const session = await input.page().context().newCDPSession(input.page());
  await input.fill("");
  await session.send("Input.imeSetComposition", { text: "한", selectionStart: 1, selectionEnd: 1 });
  await expect(input).toHaveValue("한");
  const code = { Enter: 13, Tab: 9, Escape: 27 }[key];
  await session.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key, code: key, windowsVirtualKeyCode: 229 });
  await session.send("Input.insertText", { text: "한" });
  await session.send("Input.dispatchKeyEvent", { type: "keyUp", key, code: key, windowsVirtualKeyCode: code });
  await session.detach();
}

export async function editPart(canvas, id) {
  const part = canvas.locator(`[data-part="${id}"]`);
  await part.click();
  await canvas.press("Enter");
  await canvas.page().locator("[data-edit-fields]").waitFor();
}

export async function settings(scope) {
  await button(scope, "실행 설정").click();
  await scope.page().getByRole("dialog", { name: "실행 설정" }).waitFor();
}

export async function placeResistor(page, work) {
  const canvas = await start(page, work, "새 회로…");
  await button(page, "저항 R").press("Enter");
  await editPart(canvas, "R1");
  const resistance = page.getByRole("textbox", { name: /^저항 / });
  await resistance.waitFor();
  return resistance;
}

export async function checkResponseZoom(page, panel, expect, shot, step = true) {
  const plot = panel.locator(".litzsim-response-plot");
  const full = button(panel, "전체 보기"), fit = button(panel, "응답에 맞춤");
  const curves = plot.locator(step ? "[data-curve=primary]" : "[data-curve=measured]");
  const paths = () => curves.evaluateAll(nodes => nodes.map(n => n.getAttribute("d")));
  await expect(curves).toHaveCount(2);
  await expect(step ? fit : full).toBeDisabled();
  await plot.scrollIntoViewIfNeeded();
  const box = await plot.boundingBox();
  const x = box.x + box.width * .4, y = box.y + box.height * .27;
  const initial = await paths();
  await page.mouse.move(x, y);
  await page.mouse.wheel(0, -650);
  await expect(full).toBeEnabled();
  await expect.poll(paths).not.toEqual(initial);
  const zoomed = await paths();
  expect(zoomed[1]).not.toBe(initial[1]);
  await page.mouse.down();
  await page.mouse.move(x + 65, y, { steps: 4 });
  await page.mouse.up();
  await expect.poll(paths).not.toEqual(zoomed);
  if (step) {
    await page.mouse.wheel(0, -2200);
    await expect(plot.locator("circle[r='2.2']").first()).toBeAttached();
  }
  await shot("zoom");
  const beforeShift = await paths();
  await page.keyboard.down("Shift");
  await page.mouse.wheel(0, -360);
  await page.keyboard.up("Shift");
  await expect.poll(async () => (await paths())[0]).not.toBe(beforeShift[0]);
  expect((await paths())[1]).toBe(beforeShift[1]);
  await page.keyboard.press("Home");
  await expect(full).toBeDisabled();
  await plot.press("+");
  await expect(full).toBeEnabled();
  await plot.press("-");
  await expect(full).toBeDisabled();
  await plot.press("+");
  await full.click();
  await expect(full).toBeDisabled();
  if (step && await fit.isEnabled()) await fit.click();
  await expect.poll(paths).toEqual(initial);
}

export async function responseSizes(page, panel, expect, shot) {
  const view = panel.locator(".litzsim-response");
  const theme = async name => {
    await page.getByRole("button", { name: /^색상 모드/ }).click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", name);
  };
  await theme("dark");
  await shot("dark");
  await page.setViewportSize({ width: 640, height: 1200 });
  await page.getByRole("tab", { name: /^응답/ }).first().click();
  await expect.poll(() => view.evaluate(e => e.scrollWidth <= e.clientWidth)).toBe(true);
  await shot("dark-640");
  await theme("light");
  await shot("light-640");
  await page.setViewportSize({ width: 640, height: 490 });
  await panel.locator(".litzsim-response-metrics").hover();
  await page.mouse.wheel(0, 300);
  await expect.poll(() => view.evaluate(e => e.scrollTop)).toBeGreaterThan(0);
  await view.evaluate(e => e.scrollTo(0, 0));
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect.poll(() => view.evaluate(e => e.clientWidth)).toBeGreaterThan(970);
  await shot("wide");
}

// Both plots draw sample series as SVG polylines, with markers and guides alongside.
export async function checkCurves(plot, expect, label) {
  const curves = plot.locator('path[fill="none"][stroke]:visible');
  await expect.poll(() => curves.evaluateAll(paths => paths.filter(path => {
    const box = path.getBBox();
    return path.getAttribute("d").split("L").length >= 3 && box.width > 0 && box.height > 0
      && getComputedStyle(path).stroke !== "none";
  }).length), { message: label }).toBe(2);
}

// Keep one core operation in flight while the user continues editing.
export async function holdOperation(page, operation, expect) {
  let held;
  const url = "**/api/plugins*";
  const intercept = async route => {
    if (held || !route.request().postDataJSON()?.operation?.endsWith("." + operation)) return route.fallback();
    held = route;
  };
  await page.route(url, intercept);
  return async during => {
    await expect.poll(() => Boolean(held), operation + " 요청").toBe(true);
    const data = held.request().postDataJSON();
    const before = JSON.stringify(data);
    await during(data.input);
    const postData = JSON.stringify(data);
    await held.continue(postData === before ? {} : { postData });
    await page.unroute(url, intercept);
  };
}

// Pass a selector for controls shared by all states. The scope itself is also measured.
export async function stableFields(scope, expect, {
  input = scope.locator("input[data-parameter]").first(),
  selector = "input, select, button:not([data-fill-default])",
  expression = "1+2", actions,
} = {}) {
  const boxes = () => scope.evaluate((root, selector) => [
    root, ...(selector ? root.querySelectorAll(selector) : []),
  ].map(element => {
    const { x, y, width, height } = element.getBoundingClientRect();
    return [x, y, width, height];
  }), selector);
  if (!actions) {
    await input.focus();
    const original = await input.inputValue();
    actions = [original, "", "?", "0", expression, "1+".repeat(35) + "1", original]
      .map(text => [text, () => input.fill(text)]);
  }
  // Only the baseline waits for opening motion. Later movement is what we test.
  await scope.evaluate(async root => {
    await document.fonts.ready;
    const frame = () => new Promise(resolve => requestAnimationFrame(() => resolve()));
    await frame();
    await frame();
    const pending = () => {
      const animations = root.getAnimations({ subtree: true });
      for (let parent = root.parentElement; parent; parent = parent.parentElement) {
        animations.push(...parent.getAnimations());
      }
      return animations.filter(a => a.playState !== "finished" && a.playState !== "idle"
        && Number.isFinite(a.effect?.getComputedTiming().endTime));
    };
    let timer;
    const deadline = new Promise(resolve => { timer = setTimeout(() => resolve(true), 3000); });
    try {
      for (let active = pending(); active.length; active = pending()) {
        const settled = Promise.allSettled(active.map(a => a.finished)).then(frame);
        if (await Promise.race([settled, deadline])) {
          const left = pending().map(a => [
            a.effect.target?.tagName, a.animationName || a.transitionProperty || a.id || "animation", a.playState,
          ].join(" "));
          if (left.length) throw Error("기준 좌표 측정 전 3초가 지나도 남은 애니메이션: " + left.join(", "));
          break;
        }
      }
    } finally {
      clearTimeout(timer);
    }
  });
  const before = await boxes();
  for (const [label, act] of actions) {
    await act();
    for (const ms of [0, 700]) {
      if (ms) await delay(ms);
      const after = await boxes();
      expect(after, label).toHaveLength(before.length);
      after.forEach((box, index) => {
        const delta = Math.max(...box.map((value, i) => Math.abs(value - before[index][i])));
        expect(delta, `${label} +${ms}ms #${index} [${before[index]}] → [${box}]`).toBeLessThanOrEqual(0.5);
      });
    }
  }
}
