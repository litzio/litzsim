import { createHash } from "node:crypto";
import { copyFileSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkTrace, chooseFile, runAgain, start, waitForRun } from "../ui-actions.mjs";

export const feature = "파형 탭을 새 창으로 옮기고 주 창으로 돌려보내기";
export const expected = "설정을 읽는 동안 눌러도, 저장 항목 128개가 찬 설치본에서도 새 창과 주 창에 그래프·커서·고른 이전 실행이 이어지고, 저장하지 못하면 한 번 알린다";
export const files = ["plugin/waveform.jsx", "plugin/rules.js", "plugin/circuit-state.js", "plugin/recent-circuits.mjs", "plugin/host.mjs"];

const graphLabels = scope => scope.locator('[aria-label^="그래프 "]').evaluateAll(elements =>
  [...new Set(elements.map(element => element.getAttribute("aria-label")))].filter(label => /^그래프 \d+:/.test(label)));

// The Host keeps one storage file per plugin and reads it again for every request.
const storageFile = work => join(resolve(work, "../../../data/plugin-storage"), createHash("sha256").update("local.litzsim").digest("hex") + ".json");

// A filled install keeps its fixed keys and one key per circuit it ever showed.
function fillStorage(work) {
  const file = storageFile(work);
  const entries = JSON.parse(readFileSync(file, "utf8"));
  for (let i = 0; Object.keys(entries).length < 128; i++) {
    entries[(i % 2 ? "lastResult:" : "waveformView:") + (0xabc000000000 + i).toString(16)] = { file: `C:/old/c${i}.litzsim`, runId: "r" + i };
  }
  writeFileSync(file, JSON.stringify(entries));
  return Object.keys(entries).length;
}

export async function run(page, work, log, expect) {
  const problems = [];
  const check = (label, actual, wanted) => {
    log(`${label}: ${JSON.stringify(actual)}`);
    if (!wanted(actual)) problems.push(`${label}: ${JSON.stringify(actual)}`);
  };

  async function state(scope) {
    const select = scope.getByRole("combobox", { name: "실행 기록" });
    return {
      graphs: await graphLabels(scope),
      run: await select.inputValue(),
      cursor: await button(scope, "커서").getAttribute("aria-pressed"),
    };
  }

  async function moveOut(name, during) {
    await page.getByRole("tab", { name, exact: true }).click({ button: "right" });
    const opened = page.waitForEvent("popup");
    await page.getByRole("menuitem", { name: "새 창으로 옮기기" }).click();
    const popup = await opened;
    popup.setDefaultTimeout(10000);
    const region = popup.getByRole("region", { name: "LitzSim 파형 창" });
    await region.waitFor();
    await during?.(popup, region);
    await expect(popup.getByRole("combobox", { name: "실행 기록" })).toBeVisible();
    await popup.waitForTimeout(1500);
    return popup;
  }

  async function moveBack(popup, name) {
    await popup.getByRole("tab", { name, exact: true }).click({ button: "right" });
    const closed = popup.waitForEvent("close");
    await popup.getByRole("menuitem", { name: "주 창으로 돌려보내기" }).click();
    await closed;
    const wave = page.getByRole("tabpanel", { name });
    await expect(wave.getByRole("combobox", { name: "실행 기록" })).toBeVisible();
    await page.waitForTimeout(1500);
    return wave;
  }

  // A: free storage. The new window's view read is held 0.7 s and the window is clicked meanwhile.
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const name = "파형 · buck.litzsim";
  let wave = page.getByRole("tabpanel", { name });
  log(await checkTrace(page, wave, log));
  await runAgain(circuit, wave);
  const select = wave.getByRole("combobox", { name: "실행 기록" });
  const runs = await select.locator("option").evaluateAll(options => options.map(option => option.value));
  await select.selectOption(runs[1]);
  await expect(select).toHaveValue(runs[1]);
  await page.waitForTimeout(1000);
  // The last change goes out with the move, before its delayed save.
  await button(wave, "커서").click();
  const before = await state(wave);
  check("A before", before, value => value.graphs.some(label => label.includes("VC_V")) && value.run === runs[1] && value.cursor === "true");

  let held = 0;
  await page.context().route("**/api/plugins*", async route => {
    const body = route.request().postData() ?? "";
    if (/waveformView|readWaveView/.test(body) && /"get"|readWaveView/.test(body)) {
      held++;
      await new Promise(done => setTimeout(done, 700));
    }
    await route.continue();
  });
  const popup = await moveOut(name, async (popup, region) => {
    await popup.waitForTimeout(150);
    const box = await region.boundingBox();
    await popup.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  });
  log(`held view reads ${held}`);
  check("A new window", await state(popup), value => JSON.stringify(value) === JSON.stringify(before));
  await page.context().unroute("**/api/plugins*");
  wave = await moveBack(popup, name);
  check("A main window", await state(wave), value => JSON.stringify(value) === JSON.stringify(before));

  // B: a circuit first shown after the storage reached 128 keys.
  log(`storage keys ${fillStorage(work)}`);
  copyFileSync(join(work, "buck.litzsim"), join(work, "fresh.litzsim"));
  await page.getByRole("tab", { name: "buck.litzsim", exact: true }).click();
  await button(circuit, "열기…").click();
  await chooseFile(page, join(work, "fresh.litzsim"));
  const fresh = page.getByRole("tabpanel", { name: /^fresh\.litzsim(?:,|$)/ });
  await fresh.locator('[data-part="R1"]').waitFor();
  await button(fresh, "실행").click();
  await waitForRun(fresh);
  const freshName = "파형 · fresh.litzsim";
  let freshWave = page.getByRole("tabpanel", { name: freshName });
  if (!await freshWave.count()) await button(fresh, "파형 보기").click();
  log(await checkTrace(page, freshWave, log));
  await page.waitForTimeout(1000);
  // Each move follows a change still waiting for its delayed save, with no delay on the read.
  await button(freshWave, "커서").click();
  const full = await state(freshWave);
  check("B before", full, value => value.graphs.some(label => label.includes("VC_V")) && value.cursor === "true");
  const fullPopup = await moveOut(freshName);
  check("B new window", await state(fullPopup), value => JSON.stringify(value) === JSON.stringify(full));
  await button(fullPopup, "커서").click();
  const changed = await state(fullPopup);
  freshWave = await moveBack(fullPopup, freshName);
  check("B main window", await state(freshWave), value => JSON.stringify(value) === JSON.stringify(changed) && value.cursor === "false");
  await button(freshWave, "커서").click();
  check("B notices", await page.getByRole("alert").allTextContents(), value => !value.some(text => text.includes("저장")));
  const stored = JSON.parse(readFileSync(storageFile(work), "utf8"));
  const kept = Object.values(stored).flatMap(value => value?.circuits ?? []).find(entry => entry.file?.endsWith("fresh.litzsim"));
  check("B stored", { keys: Object.keys(stored).length, signals: kept?.view?.graphs.flatMap(graph => graph.signals.map(signal => signal.name)) },
    value => value.keys <= 128 && value.signals?.includes("VC_V"));

  // C: the plugin host cannot be reached for a save: one notice, however many changes follow.
  const refuse = route => (route.request().postDataJSON()?.operation?.endsWith(".saveWaveView") ? route.abort() : route.continue());
  await page.route("**/api/plugins*", refuse);
  const notice = page.getByRole("alert").filter({ hasText: "파형 설정을 저장하지 못했습니다." });
  await button(freshWave, "커서").click();
  await expect(notice, "저장 실패 알림").toHaveCount(1);
  await button(freshWave, "커서").click();
  await page.waitForTimeout(1000);
  check("C notices", await notice.count(), value => value === 1);
  await page.unroute("**/api/plugins*", refuse);

  if (problems.length) throw new Error("Moved waveform views differ:\n" + problems.join("\n"));
}
