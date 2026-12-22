import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { button, runAgain, start, submit, waitForRun } from "../ui-actions.mjs";

// Spike #972 only: the same runs for every mockup. Not a regression flow.
export const feature = "시안 #972: 실행 기록에서 바꾼 값";
export const expected = "같은 실행을 쌓고 장면마다 캡처한다";
export const files = [];

const plan = () => process.env.SPIKE_PLAN || "now";

export async function run(page, work, log, expect) {
  const dir = join(process.env.SPIKE_OUT, "972-" + plan());
  mkdirSync(dir, { recursive: true });
  const circuit = page.getByRole("tabpanel", { name: /^buck-dual-loop\.litzsim/ });
  const wave = page.getByRole("tabpanel", { name: "파형 · buck-dual-loop.litzsim" });
  const shot = async name => {
    await delay(400);
    await page.screenshot({ path: join(dir, name + ".png") });
    log("shot " + name);
  };
  // A native select list is drawn by the OS and never appears in a screenshot. Show its
  // options in place, at the size the open list would take, for this capture only.
  const shotList = async name => {
    const select = await wave.getByRole("combobox", { name: "실행 기록" }).elementHandle();
    const labels = await select.evaluate(node => [...node.options].map(option => option.text));
    log(name + " options:\n  " + labels.join("\n  "));
    await select.evaluate(node => {
      node.dataset.spikeStyle = node.getAttribute("style") ?? "";
      node.size = node.options.length;
      Object.assign(node.style, { position: "fixed", zIndex: 9999, width: "auto", height: "auto",
        top: node.getBoundingClientRect().bottom + "px", left: node.getBoundingClientRect().left + "px",
        padding: "0", background: "var(--id-color-surface)", boxShadow: "var(--shadow-overlay)" });
    });
    await shot(name);
    await select.evaluate(node => { node.size = 0; node.setAttribute("style", node.dataset.spikeStyle); });
  };
  const save = async () => {
    await button(circuit, "저장").click();
    await expect(button(circuit, "저장")).toBeEnabled();
    await delay(300);
  };
  let first = true;
  const runOnce = async () => {
    await save();
    if (first) {
      await button(circuit, "실행").click();
      await waitForRun(circuit);
      await wave.waitFor();
      await delay(800);
      await button(wave, "그래프 1에 신호 추가").click();
      for (const name of ["C1_V", "L1_A"]) await page.getByRole("checkbox", { name, exact: true }).check();
      await page.keyboard.press("Escape");
      first = false;
    } else if (plan() === "b") {
      // Plan b replaces the run select with a button whose text names the shown run.
      const head = button(wave, "실행 기록");
      const before = await head.innerText();
      await button(circuit, "실행").click();
      await expect(head).not.toHaveText(before, { timeout: 60_000 });
      await waitForRun(circuit);
    } else {
      await runAgain(circuit, wave);
    }
    await delay(600);
  };

  await start(page, work, "폐루프(이중루프) 벅 컨버터 사본 만들기");
  await circuit.getByRole("button", { name: "전체 보기" }).click();
  await button(circuit, "변수").click();
  const variable = name => circuit.getByRole("textbox", { name: name + " 수식 또는 값" });
  for (const value of ["8", "10", "12"]) {
    await submit(variable("Imax"), value);
    await runOnce();
  }
  // One part value and one variable together.
  await circuit.locator('[data-part="L1"]').first().click({ force: true });
  await submit(page.getByRole("textbox", { name: /^인덕턴스/ }).first(), "150u");
  await submit(variable("Imin"), "0.5");
  await runOnce();
  // Nothing changed.
  await runOnce();
  await shot("1-after-five");
  if (plan() === "b") {
    await button(wave, "실행 기록").click();
    await shot("2-table-previous");
    await page.getByRole("button", { name: "지금 회로", exact: true }).click();
    await shot("3-table-current");
    await page.getByRole("textbox", { name: /실행 이름/ }).nth(2).fill("Imax 10 기준");
    await shot("4-table-name");
    await page.keyboard.press("Escape");
  } else {
    await shotList("2-list");
  }
  // Pick the second run (Imax 10) to see how an older run reads against the circuit now.
  if (plan() !== "b") {
    const select = wave.getByRole("combobox", { name: "실행 기록" });
    const value = await select.evaluate(node => node.options[3].value);
    await select.selectOption(value);
    await delay(800);
    await shot("5-older-run");
  }

  // Wiring and a part: add a resistor across C1 in the saved file; the editor reloads it.
  const file = join(work, "buck-dual-loop.litzsim");
  const copy = JSON.parse(readFileSync(file, "utf8"));
  copy.parts.R_SPIKE = { type: "resistor", parameters: { resistance_ohm: 100 } };
  copy.nets.output.push("R_SPIKE.p");
  copy.nets.ground.push("R_SPIKE.n");
  copy.layout.R_SPIKE = { x: 23, y: 5 };
  delete copy.routes.output;
  delete copy.routes.ground;
  writeFileSync(file, JSON.stringify(copy, null, 2));
  await circuit.locator('[data-part="R_SPIKE"]').first().waitFor({ timeout: 15000 });
  await runOnce();

  // A sweep over Imax: two runs from one table.
  await button(circuit, "스윕").click();
  const panel = circuit.getByRole("region", { name: "스윕", exact: true });
  await button(panel, "바꿀 값").click();
  const picker = page.getByRole("dialog", { name: "바꿀 값 찾기" });
  await picker.getByRole("textbox", { name: "소자나 변수 검색" }).fill("Imax");
  await picker.getByRole("button", { name: /Imax/ }).click();
  await panel.getByRole("textbox", { name: "쉼표로 구분한 값" }).fill("6, 9");
  if (!/C1_V/.test(await button(panel, "측정 채널").innerText())) {
    await button(panel, "측정 채널").click();
    const channels = page.getByRole("dialog", { name: "측정 채널 찾기" });
    await channels.getByRole("textbox", { name: "채널이나 단위 검색" }).fill("C1");
    await channels.getByRole("button", { name: /^C1_V/ }).click();
  }
  await expect(button(panel, "2개 실행")).toBeEnabled({ timeout: 60_000 });
  await button(panel, "2개 실행").click();
  const finished = circuit.getByText(/^(스윕 완료|스윕 중지됨|스윕 확인 불가|\d+개 실패)$/);
  await finished.waitFor({ timeout: 90_000 });
  // Open the first case in the waveform, as a user would to compare it.
  const table = panel.getByRole("table", { name: "스윕 결과" });
  await button(table.getByRole("row").nth(1).getByRole("cell").nth(-1), "열기").click();
  await delay(2500);
  await shot("6-after-sweep");
  if (plan() === "b") {
    await button(wave, "실행 기록").click();
    await shot("7-table-sweep");
    await page.getByRole("button", { name: "지금 회로", exact: true }).click();
    await shot("8-table-sweep-current");
    await page.keyboard.press("Escape");
  } else {
    await shotList("7-list-sweep");
  }
}
