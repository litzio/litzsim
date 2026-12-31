import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkTrace, chooseFile, chooseRun, runPicker, start, waitForRun, stableFields } from "../ui-actions.mjs";

export const feature = "화면 밖에서 시작한 실행 표시와 새 결과 단추";
export const expected = "CLI로 시작한 실행이 회로 단추에 진행률과 중지로 나타나고, 최신 결과를 보던 파형 탭은 따라가며, 지난 실행을 고른 탭은 그대로 두고 끝난 뒤 새 결과 단추 하나로 알린다. 닫힌 파형 탭은 열지 않고 다시 열면 최신 결과가 나온다. 조건이 하나인 일괄 실행은 똑같이 다루고 조건이 여럿이면 알리지 않는다. 누르는 사이 뜻이 바뀐 단추와 지워진 결과는 아무것도 시작하거나 바꾸지 않는다";
export const files = [
  "plugin/editor-commands.js", "plugin/editor.jsx", "plugin/waveform.jsx", "plugin/recent-runs.js", "plugin/run-progress.js",
  "plugin/plot.js", "plugin/rules.js", "plugin/host.mjs",
];

export async function run(page, work, log, expect, evidence) {
  const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");
  const core = (...args) => JSON.parse(execFileSync(cli, args, { cwd: work, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }));
  const file = join(work, "buck.litzsim");
  const status = ({ runDirectory }) => core("status", runDirectory).state;
  const ended = outside => expect.poll(() => status(outside), { message: "바깥 실행의 끝", timeout: 60_000 }).toBe("completed");
  /** Change the saved circuit as the assistant does, then start it. */
  const edit = operations => {
    writeFileSync(join(work, "ops.json"), JSON.stringify(operations));
    const { revision } = core("inspect", file, "--json", "--only", "revision");
    core("apply", file, "--expect", revision, "--ops", join(work, "ops.json"), "--only", "receipt");
  };
  const outsideRun = operations => {
    if (operations) edit(operations);
    return core("start", file);
  };
  const capacitance = value => ({ op: "setParameter", id: "C1", key: "capacitance_F", value });
  const cases = values => {
    writeFileSync(join(work, "cases.json"), JSON.stringify({
      version: 1, targets: { c: { op: "setParameter", id: "C1", key: "capacitance_F" } },
      cases: values.map((c, index) => ({ caseId: "c" + index, values: { c } })),
      measures: [{ id: "v", channel: "VC_V", stat: "ripple", from_s: 0.0006, to_s: 0.001 }],
    }));
    return core("batch", file, "--cases", join(work, "cases.json")).rows;
  };

  const circuitName = /^buck\.litzsim(?:,|$)/, waveName = "파형 · buck.litzsim";
  const circuit = page.getByRole("tabpanel", { name: circuitName });
  const wave = page.getByRole("tabpanel", { name: waveName });
  const waveTab = page.getByRole("tab", { name: waveName, exact: true });
  const stop = circuit.getByRole("button", { name: /^■ 중지 \d+%$/ });
  const news = button(wave, "새 결과");
  const shows = ({ runId }, message) => expect(runPicker(wave), message).toHaveAttribute("data-run-id", runId);
  const shownRun = async () => ({ runId: await runPicker(wave).getAttribute("data-run-id") });
  /** The same state in both themes. */
  async function shots(name) {
    const html = page.locator("html");
    const before = await html.getAttribute("data-theme");
    const paint = mode => html.evaluate((element, mode) => {
      element.dataset.theme = mode;
      element.classList.toggle("dark", mode === "dark");
    }, mode);
    await page.mouse.move(2, 2);
    for (const mode of ["light", "dark"]) {
      await paint(mode);
      await page.waitForTimeout(250);
      await page.screenshot({ path: join(evidence, `${name}-${mode}.png`) });
    }
    await paint(before);
  }
  /** Every button of the waveform header is whole and on top. */
  async function headerFits(name) {
    const bounds = await wave.locator("[data-wave-toolbar]").evaluate(bar => {
      const pane = bar.closest('[role="tabpanel"]').getBoundingClientRect();
      const boxes = [...bar.querySelectorAll('button, [data-result-status]')]
        .map(element => ({ element, box: element.getBoundingClientRect() })).filter(({ box }) => box.width && box.height);
      return boxes.map(({ element, box }) => [
        element.ariaLabel || element.innerText.trim(), Math.round(box.left - pane.left), Math.round(box.right - pane.left),
        box.left >= pane.left - 0.5 && box.right <= pane.right + 0.5
          && (!element.matches("[data-new-result]") || element.scrollWidth <= element.clientWidth)
          && !boxes.some(other => !element.contains(other.element) && !other.element.contains(element)
            && other.box.left < box.right - 0.5 && box.left < other.box.right - 0.5
            && other.box.top < box.bottom - 0.5 && box.top < other.box.bottom - 0.5),
      ]);
    });
    log(`${name} ${JSON.stringify(bounds)}`);
    expect(bounds.filter(item => !item[3]), name + " 머리에서 잘리거나 겹친 자리").toEqual([]);
    const wide = await wave.evaluate(pane => [...pane.querySelectorAll("*")].filter(element =>
      element.scrollWidth > element.clientWidth && ["auto", "scroll"].includes(getComputedStyle(element).overflowX))
      .map(element => [element.className, element.clientWidth, element.scrollWidth]));
    expect(wide, name + " 가로 스크롤").toEqual([]);
  }

  await page.setViewportSize({ width: 1600, height: 900 });
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  await runPicker(wave).waitFor();
  const first = await shownRun();
  // More than ten runs follow. A name keeps this one.
  core("name", join(work, "runs", "buck", first.runId), "기준");
  log(await checkTrace(page, wave, log));
  await button(circuit, "전체 보기").click();

  // The newest result is shown: the waveform follows, with the progress of a run of this screen.
  const long = [{ op: "setSimulation", key: "stopTime_s", value: 0.4 }, { op: "setSimulation", key: "outputStep_s", value: 1e-6 }];
  const followed = outsideRun([...long, capacitance(440e-6)]);
  const at = performance.now();
  await expect(stop, "바깥 실행의 진행률과 중지").toBeVisible();
  await shows(followed, "최신 결과를 보던 파형 탭이 따라감");
  log(`Noticed after ${Math.round(performance.now() - at)} ms`);
  await expect(wave.getByText(/^기록 ([1-9].*)s까지$/), "채워지는 파형").toBeVisible();
  expect(status(followed), "실행 중에 알아챔").toBe("running");
  await shots("following-running");
  // The run ends between the press and the release: the button now says 실행, but nothing starts.
  await stop.focus();
  await page.keyboard.down("Space");
  await waitForRun(circuit);
  await expect(button(circuit, "실행"), "누르는 사이 바뀐 단추").toBeVisible();
  await page.waitForTimeout(600);
  await page.keyboard.up("Space");
  await page.waitForTimeout(500);
  expect(core("runs", file).runs[0].runId, "■ 중지를 눌러 시작된 실행 없음").toBe(followed.runId);
  await shows(followed);
  await expect(news).toHaveCount(0);
  await expect(button(circuit, "파형 보기")).toBeEnabled();
  await expect(wave.getByText(/^이전 결과/), "저장된 회로로 돌린 결과").toHaveCount(0);
  await shots("following-done");

  // The stop button stops it.
  const stopped = outsideRun();
  await expect(stop).toBeVisible();
  await stop.click();
  await expect(circuit.getByRole("status").filter({ hasText: /^중지됨/ }), "중지 결과").toBeAttached();
  expect(status(stopped)).toBe("canceled");
  await shows(stopped, "중지한 실행의 부분 파형");

  // An older run was picked: it stays, the header says nothing until the run ends, then one button.
  await chooseRun(wave, first.runId);
  const outside = outsideRun([capacitance(330e-6)]);
  await expect(stop, "지난 실행을 보는 동안의 진행률").toBeVisible();
  await shows(first, "진행 중에도 고른 실행");
  await expect(news, "진행 중에는 알리지 않음").toHaveCount(0);
  await shots("older-running");
  await stableFields(wave.locator("[data-wave-toolbar]"), expect, {
    selector: "button:not([data-new-result])",
    actions: [["새 결과", () => expect(news, "끝난 뒤의 단추").toBeVisible({ timeout: 60_000 })]],
  });
  expect(status(outside)).toBe("completed");
  await shows(first, "끝난 뒤에도 고른 실행");
  await shots("older-done");
  await headerFits("1600");

  // The split of the introduction, where the waveform pane is about 480 px wide.
  let narrow = 1100;
  for (let width = narrow, i = 0; i < 4; i++) {
    narrow = width;
    await page.setViewportSize({ width, height: 900 });
    await page.waitForTimeout(200);
    const pane = await wave.evaluate(element => element.clientWidth);
    if (Math.abs(pane - 480) <= 2) break;
    width = Math.round(width * 480 / pane);
  }
  log("Waveform pane " + await wave.evaluate(element => element.clientWidth) + " px");
  await headerFits("480");
  await shots("older-done-480");
  await page.setViewportSize({ width: 1600, height: 900 });
  const short = outsideRun([{ op: "setSimulation", key: "stopTime_s", value: 0.001 }]);
  await ended(short);
  await expect(circuit.getByRole("button", { name: /^실행$/ })).toBeEnabled();
  await page.waitForTimeout(4500);
  await expect(news, "여러 번 끝나도 단추 하나").toHaveCount(1);
  await news.click();
  await shows(short, "가장 최근에 끝난 실행");
  await expect(news).toHaveCount(0);
  await expect(runPicker(wave), "누른 뒤 초점").toBeFocused();

  // A comparison of two conditions, each a batch of one that gets a name before the next.
  const compare = values => values.map(value => {
    const [row] = cases([value]);
    expect(row.status).toBe("completed");
    core("name", row.runDirectory, `C1 = ${value * 1e6} µF`);
    return row;
  });
  const state = wave.locator("[data-result-status]");
  let [one, second] = compare([47e-6, 94e-6]);
  await shows(second, "비교의 마지막 조건");
  await expect(news).toHaveCount(0);
  await expect(circuit.getByRole("status").filter({ hasText: /^완료/ })).toBeAttached();
  await page.waitForTimeout(2500);
  await expect(state, "저장된 회로와 다른 값의 결과").toContainText("회로와 다른 값");
  await expect(state).toContainText("저장된 회로와 다른 값으로 실행한 결과입니다.");
  await expect(state).not.toContainText("이전 결과");
  await shots("comparison-done");
  await page.setViewportSize({ width: narrow, height: 900 });
  await headerFits("comparison 480");
  await shots("comparison-done-480");
  await chooseRun(wave, one.runId);
  [, second] = compare([150e-6, 220e-6]);
  await expect(news).toHaveCount(1);
  await page.waitForTimeout(4500);
  await shows(one);
  await expect(news).toHaveCount(1);
  await headerFits("comparison and new result 480");
  await shots("comparison-new-480");
  await page.setViewportSize({ width: 1600, height: 900 });
  await news.click();
  await shows(second, "비교 뒤 새 결과");
  await expect(state).toContainText("회로와 다른 값");
  edit([capacitance(300e-6)]);
  await expect(state, "비교한 뒤 바뀐 회로").toContainText("이전 결과 · 회로가 바뀜");

  // The runs of a batch of several stay in the list only.
  cases([68e-6, 100e-6, 330e-6]);
  await page.waitForTimeout(4500);
  await shows(second, "여러 조건의 일괄 실행은 따라가지 않음");
  await expect(news).toHaveCount(0);

  // A closed waveform tab stays closed and opens with the newest result.
  await button(page, waveName + " 닫기").click();
  await waveTab.waitFor({ state: "detached" });
  const unseen = outsideRun([{ op: "setSimulation", key: "stopTime_s", value: 0.5 }, capacitance(440e-6)]);
  await expect(stop).toBeVisible();
  await shots("closed-running");
  await waitForRun(circuit);
  await page.waitForTimeout(2500);
  await expect(waveTab, "파형 탭을 저절로 열지 않음").toHaveCount(0);
  await shots("closed-done");
  await button(circuit, "파형 보기").click();
  await shows(unseen, "파형 보기로 연 최신 결과");
  await shots("closed-opened");

  // Both tabs closed while a run starts and ends. A picked run comes back with the notice.
  const closeBoth = async () => {
    for (const name of [waveName, "buck.litzsim"]) {
      await button(page, name + " 닫기").click();
      await page.getByRole("tab", { name, exact: true }).waitFor({ state: "detached" });
    }
  };
  const reopenCircuit = async () => {
    await button(page, "열기…").click();
    await chooseFile(page, file);
    await circuit.locator('[data-part="R1"]').waitFor();
  };
  const reopen = async () => {
    await reopenCircuit();
    await button(circuit, /^파형/).click();
  };
  const finished = circuit.getByRole("status").filter({ hasText: /^완료/ });
  await closeBoth();
  const away = outsideRun([{ op: "setSimulation", key: "stopTime_s", value: 0.001 }]);
  await ended(away);
  await reopenCircuit();
  await expect(finished, "닫혀 있던 동안 끝난 실행의 완료 표시").toBeAttached();
  await shots("reopened");
  await button(circuit, "파형 보기").click();
  await shows(away, "닫혀 있던 동안 끝난 실행");
  await expect(news).toHaveCount(0);
  // Once shown it is old, like a run of this screen.
  await button(page, "buck.litzsim 닫기").click();
  await page.getByRole("tab", { name: circuitName }).waitFor({ state: "detached" });
  await reopenCircuit();
  await page.waitForTimeout(3000);
  await expect(button(circuit, "파형"), "이미 본 결과").toBeVisible();
  await expect(finished).toHaveCount(0);
  // The tab stores its choice shortly after the last change.
  const stored = page.waitForResponse(response => {
    const { operation, input } = response.request().postDataJSON() ?? {};
    return operation?.endsWith(".saveWaveView") && input.view.run?.runId === first.runId;
  });
  await chooseRun(wave, first.runId);
  await stored;
  await closeBoth();
  const later = outsideRun();
  await ended(later);
  await reopen();
  await shows(first, "골라 둔 지난 실행");
  await expect(news, "닫혀 있던 동안의 새 결과").toHaveCount(1);
  await news.click();
  await shows(later);

  // The result the button names was deleted: noticed within a reading, or by the click before that.
  const drop = ({ runDirectory }) => core("delete", runDirectory);
  const saved = [];
  page.on("request", request => {
    const { operation, input } = request.postDataJSON() ?? {};
    if (operation?.endsWith(".saveWaveView")) saved.push(input.view.run?.runId);
  });
  await chooseRun(wave, first.runId);
  let gone = outsideRun();
  await expect(news).toBeVisible();
  drop(gone);
  await expect(news, "지워진 새 결과").toHaveCount(0);
  await shows(first);
  gone = outsideRun();
  await expect(news).toBeVisible();
  drop(gone);
  await news.click();
  await expect(news).toHaveCount(0);
  await page.waitForTimeout(700);
  await shows(first, "없는 결과를 누른 뒤의 선택");
  expect(saved, "저장한 선택").not.toContain(gone.runId);
  await expect(page.getByText("unknownRun")).toHaveCount(0);
  await chooseRun(wave, later.runId);

  // The waveform tab alone.
  await button(page, "buck.litzsim 닫기").click();
  await page.getByRole("tab", { name: circuitName }).waitFor({ state: "detached" });
  const alone = outsideRun();
  await ended(alone);
  await shows(alone, "회로 탭 없이 따라감");

  // The list read after a removal arrives once a later run was noticed. Then the reading for that run fails as well.
  let last = alone;
  for (const failing of [false, true]) {
    const lists = [];
    let arrived;
    const hold = async route => {
      if (!route.request().postDataJSON()?.operation?.endsWith(".runs") || lists.push(route) > 2) return route.fallback();
      if (lists.length === 1) arrived = await route.fetch();
      else if (failing) await route.abort();
      else await route.fallback();
    };
    await page.route("**/api/plugins*", hold);
    drop(last);
    await expect.poll(() => Boolean(arrived), "삭제 뒤의 목록").toBe(true);
    last = outsideRun();
    await expect.poll(() => lists.length, "새 실행의 목록").toBeGreaterThan(1);
    if (!failing) await shows(last, "삭제 뒤의 새 실행");
    await page.waitForTimeout(500);
    await lists[0].fulfill({ response: arrived });
    await page.waitForTimeout(3000);
    await shows(last, failing ? "실패한 목록을 다시 읽음" : "늦게 온 이전 목록을 버림");
    await page.unroute("**/api/plugins*", hold);
  }

  // Slow lists and the new result: pressed twice, overtaken by the list of a later run, and given up for another run.
  for (const how of ["twice", "overtaken", "given up"]) {
    await chooseRun(wave, first.runId);
    last = outsideRun([{ op: "setSimulation", key: "stopTime_s", value: 0.001 }]);
    await expect(news).toBeVisible();
    let lists = 0, release;
    const held = new Promise(resolve => { release = resolve; });
    const slow = async route => {
      if (!route.request().postDataJSON()?.operation?.endsWith(".runs")) return route.fallback();
      const late = ++lists === 1 || how === "twice";
      const response = await route.fetch();
      if (late) await (how === "twice" ? page.waitForTimeout(230) : held);
      await route.fulfill({ response });
    };
    await page.route("**/api/plugins*", slow);
    if (how === "twice") {
      await news.dblclick({ delay: 50 });
      await shows(last, "두 번 누른 새 결과");
      await page.waitForTimeout(2500);
      expect(lists, "두 번 누른 뒤의 목록 요청").toBe(2);
    } else {
      await news.click();
      await expect.poll(() => lists).toBe(1);
      if (how === "overtaken") last = outsideRun([{ op: "setSimulation", key: "stopTime_s", value: 0.001 }]);
      else await chooseRun(wave, later.runId);
      if (how === "overtaken") await shows(last, "누른 사이 먼저 온 목록의 새 결과");
      release();
      await page.waitForTimeout(1000);
      await shows(how === "overtaken" ? last : later, "늦게 온 목록 뒤의 선택: " + how);
    }
    await expect(news).toHaveCount(how === "given up" ? 1 : 0);
    await page.unroute("**/api/plugins*", slow);
  }
  log("Saved stop time " + JSON.parse(readFileSync(file, "utf8")).simulation.stopTime_s);
}
