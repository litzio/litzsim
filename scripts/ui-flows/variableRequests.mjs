import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "편집 요청이 응답을 기다리는 동안의 실행과 닫기";
export const expected = "변수의 추가·값·이름·삭제·붙여넣기나 속성 칸의 값을 요청한 직후에도 미저장으로 보이고, 저장·실행·스윕·계단 응답·서브회로 이동·닫기가 결과를 기다리며, 거절되면 멈추고 단추 옆에 이유를 적고 그 칸으로 돌아가며, 거절된 속성 값이 남은 탭은 확인을 받고 닫는다";
export const files = ["plugin/editor.jsx", "plugin/editor-commands.js", "plugin/variable-panel.jsx", "plugin/field-edits.js", "plugin/rules.js", "plugin/ac-sweep.jsx"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "s-수식으로 보상하는 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-s-variables\.litzsim/ });
  const panel = circuit.locator("[data-left-view='variables']");
  const tab = page.getByRole("tab", { name: /^buck-s-variables\.litzsim/ });
  const unsaved = page.getByRole("tab", { name: "buck-s-variables.litzsim, 저장하지 않은 변경 사항", exact: true });
  const dialog = page.getByRole("dialog");
  const alert = panel.getByRole("alert");
  const newName = panel.getByRole("textbox", { name: "새 변수 이름" });
  const newValue = panel.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  const value = name => panel.getByRole("textbox", { name: name + " 수식 또는 값", exact: true });
  const review = panel.getByRole("region", { name: "붙여넣은 변수 확인" });
  const saved = () => JSON.parse(readFileSync(join(work, "buck-s-variables.litzsim"), "utf8")).variables;
  const problems = [];
  const check = async (label, action) => {
    try { await action(); log("ok " + label); } catch (error) { problems.push(label); log(`NG ${label}: ${error.message.split("\n").slice(0, 4).join(" ")}`); }
  };
  const show = async view => {
    const section = circuit.locator(`[data-left-view='${{ 변수: "variables", 스윕: "sweep", "AC 스윕": "ac" }[view]}']`);
    if (!await section.count()) await button(circuit, view).click();
  };
  const pick = name => panel.locator(`[data-variable-row="${name}"]`).click();

  // A failed expectation still lets the request go, so the next order starts clean.
  const holdApply = async () => {
    const held = await holdOperation(page, "apply", expect);
    return async during => {
      let failure;
      await held(input => during(input).catch(error => { failure = error; }));
      if (failure) throw failure;
    };
  };

  // Host notifications can cover the buttons at the bottom of the view, so those are pressed by key.
  // Each sends one edit. `wrong` makes the real core refuse it.
  const send = {
    async 추가(wrong) {
      await button(panel, "새 변수").click();
      await newName.fill("gain");
      await newValue.fill(wrong ? "1+" : "2*Kp");
      await newValue.press("Enter");
    },
    async 값(wrong) {
      await pick("Kp");
      await value("Kp").fill(wrong ? "1+" : "0.06");
      await value("Kp").press("Enter");
    },
    async 이름(wrong) {
      await pick("Ki");
      const field = panel.getByRole("textbox", { name: "Ki 이름", exact: true });
      await field.fill(wrong ? "Kp" : "Kint");
      await field.press("Enter");
    },
    async 삭제(wrong) {
      const name = wrong ? "Kp" : "gain";
      await pick(name);
      await button(panel, name + " 삭제").press("Enter");
    },
    async 붙여넣기() {
      await button(panel, "새 변수").click();
      await newName.evaluate(element => {
        const clipboardData = new DataTransfer();
        clipboardData.setData("text/plain", "pa = 1\npb = 2");
        element.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
      });
      await expect(button(review, "적용 (Enter)")).toBeEnabled();
      await review.press("Enter");
    },
  };
  const blocked = circuit.locator("[data-run-blocked]");
  const notes = {
    추가: "새 변수 gain: 입력 오류", 값: "변수 Kp: 입력 오류", 이름: "변수 Ki: 입력 오류", 삭제: "변수 Kp: 삭제할 수 없음", 붙여넣기: "붙여넣은 변수: 입력 오류",
  };
  const place = { 추가: newValue, 값: value("Kp"), 이름: panel.getByRole("textbox", { name: "Ki 이름", exact: true }), 삭제: value("Kp"), 붙여넣기: review };
  const stopped = { 저장: "저장", 닫기: "저장", 실행: "실행", 스윕: "실행", "AC 스윕": "실행" };
  const refusal = {
    추가: async () => { await expect(newName).toHaveValue("gain"); await expect(newValue).toHaveValue("1+"); await expect(alert.first()).toBeVisible(); },
    값: async () => { await expect(value("Kp")).toHaveValue("1+"); await expect(alert.first()).toBeVisible(); },
    이름: async () => { await expect(panel.getByRole("textbox", { name: "Ki 이름", exact: true })).toHaveValue("Kp"); await expect(alert.first()).toBeVisible(); },
    삭제: () => expect(alert).toContainText("사용 중이라 삭제할 수 없습니다."),
    붙여넣기: async () => { await expect(review).toBeVisible(); await expect(page.getByText(/revisionConflict/).first(), "거절 이유").toBeVisible(); },
  };
  const result = {
    추가: () => expect(saved().gain).toBe("2*Kp"),
    값: () => expect(saved().Kp).toBe(0.06),
    이름: () => expect(Object.keys(saved())).toContain("Kint"),
    삭제: () => expect(Object.keys(saved())).not.toContain("gain"),
    붙여넣기: () => expect([saved().pa, saved().pb]).toEqual([1, 2]),
  };

  // A sweep and a subcircuit to start from.
  await button(circuit, "전체 보기").click();
  await canvas.locator('[data-part="R2"]').click();
  await canvas.locator('[data-part="LOAD"]').click({ modifiers: ["Control"] });
  await canvas.locator('[data-part="LOAD"]').click({ button: "right" });
  await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
  const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
  await naming.getByRole("textbox", { name: "정의 이름" }).fill("Step");
  await naming.getByRole("textbox", { name: "정의 이름" }).press("Enter");
  await naming.waitFor({ state: "hidden" });
  await button(circuit, "저장").click();
  await expect(unsaved).toHaveCount(0);
  const sweep = circuit.getByRole("region", { name: "스윕", exact: true });
  const prepareSweep = async () => {
    await show("스윕");
    await button(sweep, "바꿀 값").click();
    const target = page.getByRole("dialog", { name: "바꿀 값 찾기" });
    await target.getByRole("textbox", { name: "소자나 변수 검색" }).fill("Ki");
    await target.getByRole("button", { name: /^변수 · Ki/ }).first().click();
    await sweep.getByRole("textbox", { name: "쉼표로 구분한 값" }).fill("40, 60");
    await button(sweep, "측정 채널").click();
    await page.getByRole("dialog", { name: "측정 채널 찾기" }).getByRole("button", { name: /_A|_V/ }).first().click();
    await expect(button(sweep, "2개 실행")).toBeEnabled();
  };
  await prepareSweep();
  const ac = circuit.getByRole("region", { name: "AC 스윕", exact: true });
  const prepareAc = async () => {
    // A straight wire has no area for a locator to click.
    const [x, y] = await canvas.locator('[data-net="duty"]').first().evaluate(wire => {
      const { left, right, top, bottom } = wire.getBoundingClientRect();
      return [(left + right) / 2, (top + bottom) / 2];
    });
    await page.mouse.click(x, y, { button: "right" });
    await page.getByRole("menuitem", { name: "AC 스윕", exact: true }).click();
    await ac.getByRole("textbox", { name: "측정점 수" }).fill("3");
    await expect(button(ac, "AC 스윕 실행 · 3점")).toBeEnabled();
  };
  await prepareAc();

  const sent = [];
  page.on("request", request => {
    const operation = request.url().includes("/api/plugins") ? request.postDataJSON()?.operation?.split(".").at(-1) : undefined;
    if (["save", "start", "batchStart", "acSweepStart"].includes(operation)) sent.push(operation);
  });
  const actions = {
    저장: () => button(circuit, "저장").click(),
    실행: () => button(circuit, "실행").click(),
    스윕: async () => { await show("스윕"); await button(sweep, "2개 실행").click(); },
    "AC 스윕": async () => { await show("AC 스윕"); await button(ac, "AC 스윕 실행 · 3점").click(); },
    "계단 응답": () => expect(button(circuit, "계단 응답"), "요청 중에는 잠김").toBeDisabled(),
    "서브회로 이동": () => canvas.locator('[data-part^="X"]').dblclick(),
    닫기: async () => {
      await button(page, "buck-s-variables.litzsim 닫기").click();
      await button(dialog, "저장").click();
    },
  };
  // Every edit takes one road and every command another, so each is crossed with one of the other kind.
  const crossed = [...Object.keys(send).map(path => [path, "실행"]), ...Object.keys(actions).filter(name => name !== "실행").map(name => ["추가", name])];
  for (const [path, action] of crossed) await check(`${path} 거절 전 ${action}`, async () => {
    await show("변수");
    sent.length = 0;
    const held = await holdApply();
    await send[path](true);
    await held(async input => {
      // The rows were checked before they were sent. Only a stale revision is refused.
      if (path === "붙여넣기") input.expectedRevision = "0".repeat(input.expectedRevision.length);
      await expect(unsaved, "요청 중 미저장 표시").toBeVisible();
      if (action === "실행") await button(circuit, "부품").click();
      await actions[action]();
    });
    await refusal[path]();
    if (stopped[action]) {
      await expect(blocked, "단추 옆 이유").toHaveText(`${stopped[action]} 안 함 · ${notes[path]}`);
      await expect(place[path], "막은 값의 칸").toBeFocused();
    }
    await expect(button(circuit, "저장")).toBeEnabled();
    expect(sent, "거절 뒤 보낸 요청").toEqual([]);
    await expect(tab).toHaveCount(1);
    await expect(dialog, "닫기 확인").toHaveCount(0);
    await expect(page.getByRole("tab", { name: /^계단 응답/ })).toHaveCount(0);
    await expect(circuit.getByRole("navigation", { name: "회로 경로" }).getByText(/\(Step\)$/)).toHaveCount(0);
  }).finally(async () => {
    // Leave the saved circuit without drafts for the next order.
    if (await button(dialog, "취소").count()) await button(dialog, "취소").click();
    if (!await tab.count()) await reopen();
    await show("변수");
    if (path === "붙여넣기" && await review.count()) await review.press("Escape");
    else for (const field of [newValue, value("Kp"), panel.getByRole("textbox", { name: "Ki 이름", exact: true })]) if (await field.count()) await field.press("Escape");
    await expect(unsaved).toHaveCount(0);
    await expect(blocked).toHaveCount(0);
  });

  async function reopen() {
    await expect(tab, "닫힌 탭").toHaveCount(0);
    await button(page, "최근").click();
    await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
    await canvas.locator('[data-part="R1"]').waitFor();
  }

  // 삭제 removes what 추가 saved.
  for (const path of Object.keys(send)) await check(`${path} 수락 전 닫기`, async () => {
    if (!await tab.count()) await reopen();
    await show("변수");
    const held = await holdApply();
    await send[path](false);
    await held(async () => {
      await expect(unsaved, "요청 중 미저장 표시").toBeVisible();
      await actions.닫기();
    });
    // The tab is hidden from roles while the dialog waits for the save.
    await expect(dialog).toHaveCount(0);
    await expect(tab, "저장한 뒤 닫힘").toHaveCount(0);
    await result[path]();
  });

  // A part's field waits in the same place as a variable.
  for (const [choice, resistance] of [["저장 안 함", 2.5], ["저장", 47]]) await check(`속성 칸 적용 전 닫기 → ${choice}`, async () => {
    if (!await tab.count()) await reopen();
    await canvas.locator('[data-part="R1"]').click();
    const field = circuit.locator('[data-panel="properties"]').getByRole("textbox", { name: /^저항/ });
    await field.fill("47");
    const held = await holdApply();
    await field.press("Enter");
    await held(async () => {
      await expect(unsaved, "요청 중 미저장 표시").toBeVisible();
      await button(page, "buck-s-variables.litzsim 닫기").click();
      await button(dialog, choice).click();
      if (choice === "저장 안 함") await expect(tab).toHaveCount(0);
    });
    await expect(dialog).toHaveCount(0);
    await expect(tab).toHaveCount(0);
    expect(JSON.parse(readFileSync(join(work, "buck-s-variables.litzsim"), "utf8")).parts.R1.parameters.resistance_ohm).toBe(resistance);
  });

  const resistance = circuit.locator('[data-panel="properties"] [data-parameter="resistance_ohm"]');
  await check("거절된 속성 값이 남은 탭 닫기", async () => {
    if (!await tab.count()) await reopen();
    await canvas.locator('[data-part="R1"]').click();
    await resistance.fill("47abcXYZ");
    await resistance.press("Enter");
    await expect(circuit.locator('[data-panel="properties"]').getByRole("alert")).toBeVisible();
    await canvas.locator('[data-part="C1"]').click();
    await expect(resistance).toHaveCount(0);
    await expect(unsaved, "거절된 값의 미저장 표시").toBeVisible();
    await actions.닫기();
    await expect(dialog).toHaveCount(0);
    await expect(blocked).toHaveText("저장 안 함 · R1 저항: 입력 오류");
    await expect(resistance, "막은 값의 칸").toBeFocused();
    await expect(resistance).toHaveValue("47abcXYZ");
    await button(page, "buck-s-variables.litzsim 닫기").click();
    await button(dialog, "저장 안 함").click();
    await expect(tab).toHaveCount(0);
    expect(JSON.parse(readFileSync(join(work, "buck-s-variables.litzsim"), "utf8")).parts.R1.parameters.resistance_ohm).toBe(47);
  });

  await check("거절된 값 편집 창이 남은 탭 닫기", async () => {
    if (!await tab.count()) await reopen();
    await canvas.locator('[data-part="R1"]').click();
    await canvas.locator('[data-part="R1"]').dblclick();
    const popover = page.getByRole("dialog", { name: "R1 값 편집" });
    const popoverValue = popover.locator('[data-parameter="resistance_ohm"]');
    await popoverValue.fill("");
    await popoverValue.press("Enter");
    await expect(unsaved, "거절된 값의 미저장 표시").toBeVisible();
    await popoverValue.press("Escape");
    await expect(popover).toBeHidden();
    await expect(unsaved, "Esc로 취소").toHaveCount(0);
  });

  for (const action of ["스윕", "AC 스윕"]) await check(`빈 저항으로 ${action}`, async () => {
    if (!await tab.count()) await reopen();
    if (action === "AC 스윕") await prepareAc();
    else await prepareSweep();
    sent.length = 0;
    await canvas.locator('[data-part="R1"]').click();
    await resistance.fill("");
    await actions[action]();
    await expect(blocked).toHaveText("실행 안 함 · R1 저항: 비어 있음");
    await expect(resistance, "막은 값의 칸").toBeFocused();
    await expect(resistance).toHaveValue("");
    expect(sent, "막힌 실행").toEqual([]);
  }).finally(async () => {
    await resistance.press("Escape");
    await expect(blocked).toHaveCount(0);
  });

  await check("추가 수락 전 AC 스윕", async () => {
    await show("변수");
    const applying = await holdOperation(page, "apply", expect);
    await button(panel, "새 변수").click();
    await newName.fill("late");
    await newValue.fill("3*Kp");
    await newValue.press("Enter");
    const starting = await holdOperation(page, "acSweepStart", expect);
    await applying(() => actions["AC 스윕"]());
    let variables;
    await starting(input => { ({ variables } = input.document); });
    await button(ac, "■ 중지").click();
    await expect(ac.getByRole("alert"), "회로 변경 안내").toHaveCount(0);
    expect(variables.late, "AC 스윕에 보낸 새 변수").toBe("3*Kp");
    await expect(button(circuit, "실행")).toBeEnabled();
  });

  // The carrier decides where the sweep ends, so Kp changes the previewed points or makes them impossible.
  const acCircuit = async () => {
    if (!await tab.count()) await reopen();
    await canvas.locator('[data-part="CAR1"]').click();
    await submit(circuit.locator('[data-panel="properties"] [data-parameter="frequency_Hz"]'), "Kp*5000000");
    await show("변수");
    await pick("Kp");
    await submit(value("Kp"), "0.02");
    // The wire menu belongs to the circuit it was opened on.
    await expect(panel.locator('[data-variable-row="Kp"]')).toContainText("20 m");
    await prepareAc();
    await expect(ac.getByRole("textbox", { name: "끝 주파수" })).toHaveAttribute("placeholder", "10000");
    await show("변수");
    await pick("Kp");
    sent.length = 0;
  };
  for (const [kp, label] of [["0.01", "주파수가 바뀌는"], ["0.0001", "미리보기가 거절되는"]]) await check(`${label} 값 수락 전 AC 스윕`, async () => {
    await acCircuit();
    await value("Kp").fill(kp);
    const applying = await holdOperation(page, "apply", expect);
    await value("Kp").press("Enter");
    await applying(async () => {
      await show("AC 스윕");
      await expect(ac.getByRole("textbox", { name: "끝 주파수" })).toHaveAttribute("placeholder", "10000");
      await button(ac, "AC 스윕 실행 · 3점").click();
    });
    await expect(ac.getByText("회로가 바뀌었습니다. 미리보기를 확인하고 다시 실행하세요.")).toBeVisible();
    expect(sent, "다른 조건의 실행").toEqual([]);
    if (kp !== "0.01") return;
    await expect(ac.getByRole("textbox", { name: "끝 주파수" })).toHaveAttribute("placeholder", "5000");
    const starting = await holdOperation(page, "acSweepStart", expect);
    await button(ac, "AC 스윕 실행 · 3점").click();
    let confirmed;
    await starting(input => {
      confirmed = input.document.variables.Kp;
      // Only the request matters here, so the core refuses it instead of running.
      input.expectedRevision = "0".repeat(input.expectedRevision.length);
    });
    expect(confirmed, "새 미리보기를 보고 다시 누른 실행").toBe(0.01);
  });

  await check("미리보기가 늦은 AC 스윕", async () => {
    await acCircuit();
    await button(circuit, "저장").click();
    await expect(unsaved).toHaveCount(0);
    await button(panel, "새 변수").click();
    await newName.fill("later");
    await newValue.fill("4*Kp");
    const applying = await holdOperation(page, "apply", expect);
    await newValue.press("Enter");
    const late = [];
    const hold = route => route.request().postDataJSON()?.operation?.endsWith(".acSweepPreview")
      && route.request().postDataJSON().input.document.variables.later ? void late.push(route) : route.fallback();
    await applying(async () => {
      await show("AC 스윕");
      await expect(button(ac, "AC 스윕 실행 · 3점")).toBeEnabled();
      await page.route("**/api/plugins*", hold);
      await button(ac, "AC 스윕 실행 · 3점").click();
    });
    await expect.poll(() => late.length, "새 미리보기 요청").toBeGreaterThan(1);
    expect(sent.filter(operation => operation !== "save"), "미리보기 전 실행").toEqual([]);
    await button(page, "buck-s-variables.litzsim 닫기").click();
    await button(dialog, "저장 안 함").click();
    await expect(tab).toHaveCount(0);
    await page.unroute("**/api/plugins*", hold);
    await Promise.all(late.map(route => route.continue().catch(() => {})));
    await reopen();
    expect(sent.filter(operation => operation !== "save"), "닫은 뒤 실행").toEqual([]);
  });

  await check("추가 수락 전 실행", async () => {
    if (!await tab.count()) await reopen();
    await show("변수");
    const applying = await holdOperation(page, "apply", expect);
    await send.추가(false);
    const starting = await holdOperation(page, "start", expect);
    await applying(() => actions.실행());
    let variables;
    await starting(input => { ({ variables } = input.document); });
    await waitForRun(circuit);
    expect(variables.gain, "실행에 보낸 새 변수").toBe("2*Kp");
  });
  expect(problems, "실패한 순서").toEqual([]);
}
