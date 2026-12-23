import { readFileSync } from "node:fs";
import { join } from "node:path";
import { button, holdOperation, start, submit, waitForRun } from "../ui-actions.mjs";

export const feature = "변수 편집이 응답을 기다리는 동안의 다음 조작";
export const expected = "값을 적용하는 동안 다른 줄·추가 칸·찾기·묶음 접기·이름 바꾸기·삭제·되돌리기·저장·실행·보기 전환이 이어져도 친 값이 남고, 거절된 값은 통과하지 않고 숨은 줄까지 다시 보인다";
export const files = ["plugin/editor.jsx", "plugin/variable-panel.jsx", "plugin/formula-editor.jsx", "plugin/field-edits.js", "plugin/formula.js"];

export async function run(page, work, log, expect) {
  await start(page, work, "s-수식으로 보상하는 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck-s-variables\.litzsim/ });
  const panel = circuit.locator("[data-left-view='variables']");
  const row = name => panel.locator(`[data-variable-row="${name}"]`);
  const value = name => panel.getByRole("textbox", { name: name + " 수식 또는 값", exact: true });
  const nameOf = name => panel.getByRole("textbox", { name: name + " 이름", exact: true });
  const newName = panel.getByRole("textbox", { name: "새 변수 이름" });
  const newValue = panel.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  const find = panel.getByRole("textbox", { name: "변수 찾기" });
  const blocked = circuit.locator("[data-run-blocked]");
  const saved = () => JSON.parse(readFileSync(join(work, "buck-s-variables.litzsim"), "utf8")).variables;
  const type = text => page.keyboard.type(text);
  const press = key => page.keyboard.press(key);
  const middle = locator => locator.evaluate(node => { const { top, height } = node.getBoundingClientRect(); return top + height / 2; });
  const title = name => row(name).locator(`[title="${name}"]`);
  const below = async name => await middle(value(name)) - await middle(title(name));
  const settled = async name => {
    await expect(value(name)).not.toHaveAttribute("data-circuit-draft");
    await expect(button(circuit, "저장")).toBeEnabled();
  };
  const save = async () => { await button(circuit, "저장").click(); await expect(button(circuit, "저장")).toBeEnabled(); };
  const problems = [];
  const check = async (label, action) => {
    try { await action(); log("ok " + label); } catch (error) { problems.push(label); log(`NG ${label}: ${error.message.split("\n").slice(0, 6).join(" ")}`); }
  };
  await button(circuit, "변수").click();

  // What follows an edit before its outcome, and where that leaves the draft.
  const next = {
    "다른 줄": () => title("Ki").click(),
    "추가 칸": async () => { await newName.click(); await type("later"); },
    찾기: async () => { await find.click(); await type("wc"); },
    "묶음 접기": () => button(panel, "숫자 접기").click(),
    "왼쪽 보기 전환": () => button(circuit, "부품").click(),
    "넓게 보기": () => button(panel, "넓게 보기").click(),
    저장: () => button(circuit, "저장").click(),
    실행: () => button(circuit, "실행").click(),
  };
  const back = async () => {
    if (!await panel.count()) await button(circuit, "변수").click();
    if (await button(panel, "왼쪽에 보기").count()) await button(panel, "왼쪽에 보기").click();
    if (await find.inputValue()) await find.fill("");
    if (await button(panel, "숫자 펼치기").count()) await button(panel, "숫자 펼치기").click();
    await newName.press("Escape");
  };
  let number = 0.02;
  for (const [label, go] of Object.entries(next)) for (const sent of [true, false]) {
    await check(`${sent ? "적용 대기 중" : "Enter 없이"} ${label}`, async () => {
      number = +(number + 0.001).toFixed(3);
      await title("Kp").click();
      await value("Kp").fill(String(number));
      const held = await holdOperation(page, "apply", expect);
      if (sent) await press("Enter");
      else if (["왼쪽 보기 전환", "넓게 보기"].includes(label)) {
        // Leaving for another view keeps the draft for the next command.
        await go();
        await back();
        await expect(value("Kp"), "남은 초안").toHaveValue(String(number));
        await value("Kp").focus();
        await press("Enter");
        await held(() => {});
        return settled("Kp");
      }
      if (sent) await held(go);
      else { await go(); await held(() => {}); }
      if (label === "추가 칸") {
        await expect(newName, "이어서 친 새 이름").toHaveValue("later");
        await expect(newName).toBeFocused();
      }
      if (label === "찾기") {
        await expect(find, "이어서 친 찾기 글자").toHaveValue("wc");
        await expect(find).toBeFocused();
        await expect(row("Kp"), "찾는 동안 숨은 줄").toHaveCount(0);
      }
      if (label === "다른 줄") await expect(value("Ki"), "나중에 고른 줄").toBeFocused();
      if (label === "실행") await waitForRun(circuit);
      await back();
      await save();
      expect(saved().Kp, "저장한 값").toBe(number);
    });
  }

  for (const [label, go] of Object.entries(next)) await check(`거절 대기 중 ${label}`, async () => {
    const before = saved().Kp;
    await title("Kp").click();
    await value("Kp").fill("1+");
    const held = await holdOperation(page, "apply", expect);
    await press("Enter");
    await held(go);
    if (label === "다른 줄") {
      await expect(row("Kp"), "다른 줄을 골라도 남는 표시").toContainText("오류");
      await expect(value("Ki"), "거절이 초점을 옮기지 않음").toBeFocused();
    }
    if (label === "찾기") await expect(find).toBeFocused();
    // Whatever hides the row, the command stops there and shows it again.
    if (!["저장", "실행"].includes(label)) await button(circuit, "저장").click();
    await expect(blocked).toHaveText(`${label === "실행" ? "실행" : "저장"} 안 함 · 변수 Kp: 입력 오류`);
    await expect(value("Kp"), "막은 값의 칸").toBeFocused();
    await expect(value("Kp"), "거절된 초안").toHaveValue("1+");
    expect(saved().Kp, "파일의 값").toBe(before);
    await press("Escape");
    await back();
    await expect(blocked).toHaveCount(0);
  });

  await check("거절될 값을 두고 다른 줄·단추를 바로 누름", async () => {
    await title("Kp").click();
    await value("Kp").fill("");
    // The error below the first row moves the second one only after the click has landed.
    await title("wc").click();
    await expect(value("wc"), "누른 줄").toBeFocused();
    await expect(row("Kp")).toContainText("입력 중");
    await title("Kp").click();
    await expect(row("Kp").getByRole("alert")).toContainText("수식 또는 값을 입력하세요.");
    await press("Escape");
    await value("Kp").fill("");
    await button(panel, "Kp 이름 바꾸기").click();
    await expect(nameOf("Kp"), "누른 단추").toBeFocused();
    await press("Escape");
    await expect(value("Kp")).toBeFocused();
    await press("Escape");
  });

  await check("이름을 바꾸는 중의 값 적용", async () => {
    await title("Kp").click();
    await value("Kp").fill("0.05");
    const held = await holdOperation(page, "apply", expect);
    await press("Enter");
    await held(async () => {
      await button(panel, "Kp 이름 바꾸기").click();
      await expect(nameOf("Kp")).toBeFocused();
      await type("Kgain");
    });
    await settled("Kp");
    await expect(nameOf("Kp"), "값이 적용된 뒤에도 치던 이름").toHaveValue("Kgain");
    await expect(nameOf("Kp")).toBeFocused();
    await press("Enter");
    await expect(value("Kgain"), "새 이름의 값").toHaveValue("0.05");
    await expect(value("Kgain"), "이름을 바꾼 뒤 값 칸").toBeFocused();
    await button(panel, "Kgain 이름 바꾸기").click();
    await submit(nameOf("Kgain"), "Ki");
    await expect(row("Kgain").getByRole("alert"), "이미 쓰는 이름").toContainText("이미 정의된 변수 이름입니다.");
    await title("Ki").click();
    await expect(row("Kgain"), "다른 줄을 골라도 남는 표시").toContainText("오류");
    await title("Kgain").click();
    await expect(nameOf("Kgain"), "거절된 이름").toHaveValue("Ki");
    await submit(nameOf("Kgain"), "Kp");
    await expect(value("Kp")).toBeFocused();
    await save();
    expect(saved().Gc, "이름을 따라간 식").toBe("Kp + Ki/s");
  });

  await newName.fill("extra2");
  await newValue.fill("7");
  await newValue.press("Enter");
  await expect(row("extra2")).toBeVisible();
  await check("적용 대기 중 삭제와 되돌리기", async () => {
    await title("extra2").click();
    await value("extra2").fill("10");
    let held = await holdOperation(page, "apply", expect);
    await press("Enter");
    await held(() => button(panel, "extra2 삭제").click());
    await expect(row("extra2"), "값을 적용한 뒤 삭제").toHaveCount(0);
    await button(circuit, "되돌리기").click();
    await expect(value("extra2"), "삭제만 되돌림").toHaveValue("10");
    await value("extra2").fill("11");
    held = await holdOperation(page, "apply", expect);
    await press("Enter");
    await held(async () => { await press("Shift+Tab"); await press("Control+z"); });
    await expect(value("extra2"), "적용한 뒤 되돌림").toHaveValue("10");
    await settled("extra2");
  });

  await check("묶음이 바뀌는 줄에 이어서 친 글", async () => {
    await title("extra2").click();
    await value("extra2").fill("1/s");
    const held = await holdOperation(page, "apply", expect);
    await press("Enter");
    await held(async () => { await press("End"); await type(" + 1"); });
    await expect(row("extra2"), "s-수식으로 적용").toContainText("1차");
    await expect(value("extra2"), "이어서 친 글").toHaveValue("1/s + 1");
    await expect(value("extra2"), "옮겨진 줄의 초점").toBeFocused();
    await press("Escape");
  });

  expect(problems, "실패한 순서").toEqual([]);
}
