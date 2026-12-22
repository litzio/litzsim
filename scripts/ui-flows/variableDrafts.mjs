import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, start, waitForRun } from "../ui-actions.mjs";

export const feature = "변수 초안과 저장·실행 순서";
export const expected = "보기를 바꾼 뒤 남은 초안도 저장·실행 전에 적용하고, 거절된 초안은 그 변수로 돌아가 막으며, 앞선 적용 응답이 새로 친 값을 지우지 않고, 초안이 남은 회로 탭은 확인을 받아 저장하거나 버린 뒤 닫는다";
export const files = ["plugin/editor.jsx", "plugin/editor-commands.js", "plugin/variable-panel.jsx", "plugin/field-edits.js", "plugin/rules.js", "plugin/tuning-map.jsx"];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "s-수식으로 보상하는 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-s-variables\.litzsim/ });
  const panel = circuit.locator("[data-left-view='variables']");
  const value = name => panel.getByRole("textbox", { name: name + " 수식 또는 값", exact: true });
  const file = join(work, "buck-s-variables.litzsim");
  const saved = name => String(JSON.parse(readFileSync(file, "utf8")).variables[name]);
  // The former table shows every variable at once.
  const pick = async name => {
    const row = panel.locator(`[data-variable-row="${name}"]`);
    if (await row.count()) await row.click();
    else await value(name).click();
  };
  const problems = [];
  const check = async (label, action) => {
    try { await action(); log("ok " + label); } catch (error) { problems.push(label); log(`NG ${label}: ${error.message.split("\n").slice(0, 4).join(" ")}`); }
  };
  const save = async () => { await button(circuit, "저장").click(); };
  await button(circuit, "변수").click();

  await check("넓게 보기 뒤 저장", async () => {
    await pick("Kp");
    await value("Kp").fill("0.07");
    await button(panel, "넓게 보기").click();
    await save();
    await expect.poll(() => saved("Kp")).toBe("0.07");
    await expect(value("Kp")).toHaveValue("0.07");
  });
  if (await button(panel, "왼쪽에 보기").count()) await button(panel, "왼쪽에 보기").click();

  await check("변수 보기를 닫고 실행", async () => {
    await pick("Ki");
    await value("Ki").fill("60");
    await button(circuit, "부품").click();
    const held = await holdOperation(page, "start", expect);
    await button(circuit, "실행").click();
    let sent;
    await held(input => { sent = String(input.document.variables.Ki); });
    await waitForRun(circuit);
    expect(sent, "실행에 보낸 값").toBe("60");
  });

  await check("거절된 초안은 닫힌 보기에서도 저장을 막음", async () => {
    if (!await panel.count()) await button(circuit, "변수").click();
    await pick("Kp");
    await value("Kp").fill("1+");
    await value("Kp").press("Enter");
    await expect(value("Kp")).toHaveAttribute("aria-invalid", "true");
    await button(circuit, "부품").click();
    let writes = 0;
    const count = request => { if (request.url().includes("/api/plugins") && /\.(save|start)$/.test(request.postDataJSON()?.operation)) writes++; };
    page.on("request", count);
    await save();
    await expect(value("Kp"), "그 변수로 돌아옴").toHaveValue("1+");
    await expect(panel.getByRole("alert").first(), "거절 이유").toBeVisible();
    await button(circuit, "실행").click();
    await expect(button(circuit, "실행")).toBeEnabled();
    expect(writes, "막은 동안 저장·실행 요청").toBe(0);
    page.off("request", count);
  });
  if (!await panel.count()) await button(circuit, "변수").click();
  await pick("Kp");
  await value("Kp").press("Escape");

  await check("앞선 응답이 새로 친 값을 남김", async () => {
    await pick("Kp");
    await value("Kp").fill("0.09");
    const held = await holdOperation(page, "apply", expect);
    await value("Kp").press("Enter");
    await held(() => value("Kp").fill("0.1"));
    await expect(circuit.locator('[data-variable-row="Kp"], tr:has([aria-label="Kp 이름"])').first(), "앞선 값 적용").toContainText("90 m");
    await expect(value("Kp"), "새로 친 값").toHaveValue("0.1");
    await save();
    await expect.poll(() => saved("Kp")).toBe("0.1");
  });

  await check("이름과 값을 함께 고친 뒤 보기 전환", async () => {
    await pick("Ki");
    await value("Ki").fill("70");
    await button(panel, "넓게 보기").click();
    await panel.getByRole("textbox", { name: "Ki 이름", exact: true }).fill("Kint");
    await button(panel, "왼쪽에 보기").click();
    await save();
    await expect.poll(() => saved("Kint")).toBe("70");
    expect(saved("Gc")).toBe("Kp + Kint/s");
  });

  await check("적용 대기 중 다른 변수 고르기", async () => {
    await pick("Kp");
    await value("Kp").fill("0.11");
    const held = await holdOperation(page, "apply", expect);
    await value("Kp").press("Enter");
    await held(async () => {
      await value("Kp").fill("0.12");
      await pick("wc");
      await value("wc").fill("2*pi*9k");
    });
    await expect(value("wc"), "다른 변수의 입력").toHaveValue("2*pi*9k");
    await save();
    await expect.poll(() => saved("Kp") + " " + saved("wc")).toBe("0.12 2*pi*9k");
  });

  await check("적용 대기 중 서브회로로 들어가기", async () => {
    await button(circuit, "전체 보기").click();
    await canvas.locator('[data-part="R2"]').click();
    await canvas.locator('[data-part="LOAD"]').click({ modifiers: ["Control"] });
    await canvas.locator('[data-part="LOAD"]').click({ button: "right" });
    await page.getByRole("menuitem", { name: "서브회로로 만들기…" }).click();
    const naming = page.getByRole("dialog", { name: "서브회로로 만들기" });
    await naming.getByRole("textbox", { name: "정의 이름" }).fill("Step");
    await naming.getByRole("textbox", { name: "정의 이름" }).press("Enter");
    await naming.waitFor({ state: "hidden" });
    await pick("Kp");
    await value("Kp").fill("0.13");
    const held = await holdOperation(page, "apply", expect);
    await value("Kp").press("Enter");
    await held(async () => {
      await value("Kp").fill("0.14");
      await canvas.locator('[data-part^="X"]').dblclick();
    });
    await expect(circuit.getByRole("navigation", { name: "회로 경로" }).getByText(/\(Step\)$/)).toBeVisible();
    await save();
    await expect.poll(() => saved("Kp")).toBe("0.14");
  });

  const tab = page.getByRole("tab", { name: /^buck-s-variables\.litzsim/ });
  const unsaved = page.getByRole("tab", { name: "buck-s-variables.litzsim, 저장하지 않은 변경 사항", exact: true });
  const dialog = page.getByRole("dialog");
  const newName = panel.getByRole("textbox", { name: "새 변수 이름" });
  const newValue = panel.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  const close = async choice => {
    await button(page, "buck-s-variables.litzsim 닫기").click();
    if (choice) await button(dialog, choice).click();
  };
  const reopen = async () => {
    await expect(tab, "닫힌 탭").toHaveCount(0);
    await open();
  };
  const open = async () => {
    if (await tab.count()) return;
    await button(page, "최근").click();
    await button(page.getByRole("table", { name: "최근 회로" }), "도면").click();
    await canvas.locator('[data-part="R1"]').waitFor();
    if (!await panel.count()) await button(circuit, "변수").click();
  };
  const leave = async (name, text) => {
    await open();
    await pick(name);
    await value(name).fill(text);
    await button(circuit, "부품").click();
  };

  await check("초안을 되돌리거나 취소하면 저장된 상태", async () => {
    await close();
    await reopen();
    await pick("Kp");
    await value("Kp").fill("0.2");
    await expect(unsaved).toBeVisible();
    await value("Kp").fill("0.14");
    await expect(unsaved, "같은 값으로 되돌림").toHaveCount(0);
    await value("Kp").fill("0.2");
    await expect(unsaved).toBeVisible();
    await value("Kp").press("Escape");
    await expect(unsaved, "Esc로 취소").toHaveCount(0);
  });
  await value("Kp").press("Escape");

  await check("초안을 저장하고 닫기", async () => {
    await leave("Kp", "0.15");
    await close("저장");
    await reopen();
    expect(saved("Kp")).toBe("0.15");
  });

  await check("초안을 저장하지 않고 닫기", async () => {
    await leave("Kp", "0.16");
    await close("저장 안 함");
    await reopen();
    expect(saved("Kp")).toBe("0.15");
    await pick("Kp");
    await expect(value("Kp")).toHaveValue("0.15");
  });

  await check("거절된 초안은 저장하고 닫기를 멈춤", async () => {
    await leave("Kp", "1+");
    await close("저장");
    await expect(value("Kp"), "그 변수로 돌아옴").toHaveValue("1+");
    await expect(panel.getByRole("alert").first(), "거절 이유").toBeVisible();
    await expect(unsaved, "남은 탭").toBeVisible();
    expect(saved("Kp")).toBe("0.15");
    await value("Kp").press("Escape");
  });

  await check("이름과 값을 친 새 변수도 저장하고 닫기", async () => {
    await open();
    await button(panel, "새 변수").click();
    await newName.fill("gain");
    await expect(unsaved, "이름만 친 새 변수").toHaveCount(0);
    await newValue.fill("2*Kp");
    await button(circuit, "부품").click();
    await close("저장");
    await reopen();
    expect(saved("gain")).toBe("2*Kp");
  });
  expect(problems, "실패한 순서").toEqual([]);
}
