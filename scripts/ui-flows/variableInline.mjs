import { button, start } from "../ui-actions.mjs";

export const feature = "목록의 그 줄에서 변수 고치기와 위쪽 추가 칸";
export const expected = "숫자는 고른 줄의 값 자리에서, 넘치거나 틀린 수식은 같은 입력 칸을 줄 아래로 옮겨 고치고, 한글 조합과 되돌리기 기록이 남으며, 추가 칸은 늘 위에 있고 키보드만으로 모두 된다";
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
  const type = text => page.keyboard.type(text);
  const press = key => page.keyboard.press(key);
  const middle = locator => locator.evaluate(node => { const { top, height } = node.getBoundingClientRect(); return top + height / 2; });
  const title = name => row(name).locator(`[title="${name}"]`);
  const below = async name => await middle(value(name)) - await middle(title(name));
  const selected = input => input.evaluate(node => node.value.slice(node.selectionStart, node.selectionEnd));
  const settled = async name => {
    await expect(value(name)).not.toHaveAttribute("data-circuit-draft");
    await expect(button(circuit, "저장")).toBeEnabled();
  };
  const problems = [];
  const check = async (label, action) => {
    try { await action(); log("ok " + label); } catch (error) { problems.push(label); log(`NG ${label}: ${error.message.split("\n").slice(0, 6).join(" ")}`); }
  };
  await button(circuit, "변수").click();

  await check("숫자는 값 자리에서, 수식은 줄 아래에서", async () => {
    const next = await middle(title("Ki")) - await middle(title("Kp"));
    await title("Kp").click();
    await expect(value("Kp")).toBeFocused();
    expect(Math.abs(await below("Kp")), "숫자 줄과 값 칸의 거리").toBeLessThanOrEqual(5);
    expect(Math.abs(await middle(title("Ki")) - await middle(title("Kp"))) - Math.abs(next), "숫자 줄 아래에 늘어난 높이").toBeLessThanOrEqual(25);
    await title("wc").click();
    await expect(value("wc")).toBeFocused();
    expect(await below("wc"), "수식 칸은 줄 바로 아래").toBeGreaterThan(15);
    expect(await below("wc")).toBeLessThan(40);
  });

  // The same element, caret and browser undo have to survive the move below the row.
  await check("넘치는 수식은 같은 칸으로 펼침", async () => {
    await title("Kp").click();
    const original = await value("Kp").inputValue();
    await value("Kp").evaluate(node => { node.moved = "same"; });
    await type("2*Ki");
    await page.waitForTimeout(400);
    expect(Math.abs(await below("Kp")), "짧은 수식은 옮기지 않음").toBeLessThanOrEqual(5);
    await expect(row("Kp"), "줄 아래의 미리보기").toContainText("미리보기");
    await type(" + 3*Ki + 4*Ki");
    expect(await below("Kp"), "넘치면 줄 아래").toBeGreaterThan(15);
    await press("ArrowLeft");
    await type("9");
    await expect(value("Kp"), "커서 자리").toHaveValue("2*Ki + 3*Ki + 4*K9i");
    expect(await value("Kp").evaluate(node => node.moved), "같은 입력 요소").toBe("same");
    for (let i = 0; i < 30 && await value("Kp").inputValue() !== original; i++) await press("Control+z");
    await expect(value("Kp"), "브라우저의 되돌리기 기록").toHaveValue(original);
    expect(Math.abs(await below("Kp")), "초안이 없으면 다시 값 자리").toBeLessThanOrEqual(5);
    await press("End");
    await press("Shift+Enter");
    await expect(value("Kp"), "Shift+Enter 뒤 초점").toBeFocused();
    expect(await below("Kp"), "줄을 바꾸면 줄 아래").toBeGreaterThan(15);
    await press("Escape");
    await expect(value("Kp")).toHaveValue(original);
    await type("2*");
    await press("Enter");
    await expect(value("Kp"), "틀린 수식").toHaveAttribute("aria-invalid", "true");
    await expect(row("Kp").getByRole("alert"), "고른 줄 아래의 이유").toBeVisible();
    await expect(value("Kp"), "거절 뒤 초점").toBeFocused();
    expect(await value("Kp").evaluate(node => node.moved), "거절된 뒤에도 같은 입력 요소").toBe("same");
    await press("Escape");
    // The preview may know the refusal before Enter, or the core reports it only afterwards.
    for (const wait of [0, 400]) {
      await value("Kp").fill("nope*2");
      await press("ArrowLeft");
      await page.waitForTimeout(wait);
      await press("Enter");
      await expect(value("Kp"), "없는 이름").toHaveAttribute("aria-invalid", "true");
      await type("1");
      await expect(value("Kp"), `${wait} ms 뒤 거절된 글에 이어 침`).toHaveValue("nope*12");
      await press("Escape");
    }
  });

  await check("한글 조합 중 펼침과 Enter·Tab·Esc", async () => {
    await title("Kp").click();
    const original = await value("Kp").inputValue();
    const session = await page.context().newCDPSession(page);
    await value("Kp").evaluate(node => { node.ended = 0; node.addEventListener("compositionend", () => { node.ended += 1; }); });
    await type("1");
    for (const text of ["가", "가나다라", "가나다라마바사아자차카타파하"]) {
      await session.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
    }
    await expect(value("Kp")).toHaveValue("1가나다라마바사아자차카타파하");
    expect(await below("Kp"), "조합하는 동안 펼침").toBeGreaterThan(15);
    for (const [key, code] of [["Enter", "Enter"], ["Tab", "Tab"], ["Escape", "Escape"]]) {
      await session.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key, code, windowsVirtualKeyCode: 229 });
      await expect(value("Kp"), `조합 중 ${key}`).toHaveValue("1가나다라마바사아자차카타파하");
      await expect(value("Kp"), `조합 중 ${key} 뒤 초점`).toBeFocused();
    }
    expect(await value("Kp").evaluate(node => node.ended), "펼치는 동안 끊긴 조합").toBe(0);
    await session.send("Input.insertText", { text: "가나" });
    await expect(value("Kp"), "조합을 끝낸 글").toHaveValue("1가나");
    await session.detach();
    await press("Escape");
    await expect(value("Kp")).toHaveValue(original);
  });

  // Only a scrolled list cuts names off and moves the pressed row.
  await check("스크롤된 목록의 누른 줄과 이름 목록", async () => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await newName.evaluate(node => {
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", Array.from({ length: 40 }, (_, at) => `m${at + 10} = ${at + 1}`).join("\n"));
      node.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
    });
    const review = panel.getByRole("region", { name: "붙여넣은 변수 확인" });
    await expect(button(review, "적용 (Enter)")).toBeEnabled();
    await review.press("Enter");
    await expect(review).toHaveCount(0);
    const grid = panel.getByRole("grid", { name: "회로 변수" });
    await grid.evaluate(node => { node.scrollTop = 300; });
    const shown = await grid.evaluate(node => {
      const { top, bottom } = node.getBoundingClientRect();
      return [...node.querySelectorAll("[data-variable-row]")].filter(row => {
        const box = row.getBoundingClientRect();
        return box.top >= top && box.bottom <= bottom;
      }).map(row => row.dataset.variableRow);
    });
    await title(shown[2]).click();
    await expect(value(shown[2])).toBeFocused();
    const before = await middle(title(shown[6]));
    await title(shown[6]).click();
    await expect(value(shown[6])).toBeFocused();
    expect(Math.abs(await middle(title(shown[6])) - before), "누른 줄의 자리").toBeLessThanOrEqual(1);
    const names = panel.getByRole("listbox", { name: "이름과 함수" });
    for (const target of [title(shown.at(-1)), newValue, title("wc")]) {
      await target.click();
      await press("Control+Space");
      await expect(names).toBeVisible();
      expect(await names.evaluate(node => {
        const { left, right, top, bottom } = node.getBoundingClientRect();
        const inside = left >= 0 && top >= 0 && right <= innerWidth && bottom <= innerHeight;
        return inside && [[left + 9, top + 9], [right - 24, top + 9], [left + 9, bottom - 9], [right - 24, bottom - 9]]
          .every(([x, y]) => node.contains(document.elementFromPoint(x, y)));
      }), "네 귀퉁이가 보임").toBe(true);
      await press("Escape");
    }
    await title(shown[6]).click();
    await press("Control+Space");
    // The list may cover either end of the grid. Wheel over the field itself.
    await value(shown[6]).hover();
    const scroll = await grid.evaluate(node => node.scrollTop);
    await page.mouse.wheel(0, 60);
    await expect.poll(() => grid.evaluate(node => node.scrollTop)).toBeGreaterThan(scroll);
    await expect(names, "입력 칸이 보이는 동안").toBeVisible();
    await value(shown[6]).hover();
    await page.mouse.wheel(0, 1000);
    await expect(names, "입력 칸이 가려진 뒤").toHaveCount(0);
    await expect(value(shown[6]), "가려진 뒤 초점").toBeFocused();
    await button(circuit, "되돌리기").click();
    await expect(row(shown[6]), "붙여넣기 되돌리기").toHaveCount(0);
    await page.setViewportSize({ width: 1440, height: 900 });
  });

  await check("찾은 줄의 이름이 바뀌어도 보임", async () => {
    await find.click();
    await type("Kp");
    await press("Enter");
    await expect(find, "찾은 글자를 지우지 않음").toHaveValue("Kp");
    await button(panel, "Kp 이름 바꾸기").click();
    await type("gain0");
    await press("Enter");
    await expect(value("gain0"), "찾기 결과에서 빠져도 다시 보임").toBeFocused();
    await button(panel, "gain0 이름 바꾸기").click();
    await type("Kp");
    await press("Enter");
    await expect(value("Kp")).toBeFocused();
  });

  await check("고치는 동안에도 남는 추가 칸", async () => {
    await newName.fill("extra");
    await newValue.fill("7");
    await title("Ki").click();
    await expect(newName).toHaveValue("extra");
    await press("Enter");
    await newValue.focus();
    await press("Enter");
    await expect(row("extra")).toContainText("7");
    await expect(newName, "추가한 뒤 이름 칸").toBeFocused();
    await expect(value("Ki"), "고르고 있던 줄").toBeVisible();
    await newName.fill("later");
    await press("Enter");
    await expect(newValue, "이름 칸의 Enter는 값 칸으로").toBeFocused();
    await type("1+");
    await press("Enter");
    await expect(newValue).toHaveAttribute("aria-invalid", "true");
    const [name, wide] = await Promise.all([newName, newValue].map(input => input.evaluate(node => node.getBoundingClientRect().width)));
    expect(Math.abs(name - wide), "오류일 때 전체 폭").toBeLessThanOrEqual(2);
    await press("Escape");
    await expect(newName).toBeFocused();
  });

  await check("키보드만으로 목록 이동·고치기·취소·이름 바꾸기·삭제", async () => {
    await find.focus();
    await type("Ki");
    await press("Enter");
    await expect(value("Ki")).toBeFocused();
    expect(await selected(value("Ki")), "값 전체 선택").toBe(await value("Ki").inputValue());
    await press("Shift+Tab");
    await expect(row("Ki"), "값 칸 앞은 그 줄").toBeFocused();
    await find.fill("");
    await row("extra").focus();
    await press("Enter");
    await type("8");
    await press("Escape");
    await expect(value("extra"), "취소").toHaveValue("7");
    await press("Control+a");
    await type("9");
    await press("Enter");
    await settled("extra");
    await press("Tab");
    await press("Enter");
    await expect(nameOf("extra"), "이름 바꾸기 단추").toBeFocused();
    await type("mid2");
    await press("Enter");
    await expect(value("mid2")).toHaveValue("9");
    await press("Tab");
    await press("Tab");
    await expect(button(panel, "mid2 삭제")).toBeFocused();
    await press("Enter");
    await expect(row("mid2")).toHaveCount(0);
    const at = panel.locator("[data-variable-row]:focus");
    await expect(at, "삭제한 뒤 다음 줄").toHaveCount(1);
    await expect(at, "Tab으로 돌아올 줄").toHaveAttribute("tabindex", "0");
    const from = await at.getAttribute("data-variable-row");
    await press("ArrowDown");
    await expect(at).not.toHaveAttribute("data-variable-row", from);
    await press("Control+z");
    await expect(row("mid2"), "삭제 되돌리기").toHaveCount(1);
  });

  await check("넓게 보기의 같은 규칙", async () => {
    await title("mid2").click();
    await button(panel, "넓게 보기").click();
    await expect(value("mid2")).toBeFocused();
    expect(Math.abs(await below("mid2")), "넓은 표의 값 자리").toBeLessThanOrEqual(5);
    await type("12");
    await press("Enter");
    await settled("mid2");
    await title("wc").click();
    expect(await below("wc"), "넓은 표의 수식은 줄 아래").toBeGreaterThan(15);
    expect(await panel.getByRole("row").evaluateAll(rows => [...new Set(rows.map(row => [...row.querySelectorAll("[role=gridcell], [role=columnheader]")]
      .reduce((sum, cell) => sum + Number(cell.getAttribute("aria-colspan") ?? 1), 0)))]), "머리글과 줄의 칸 수").toEqual([4]);
    await newName.fill("wide");
    await press("Tab");
    await type("2*Ki");
    await press("Enter");
    await expect(row("wide")).toContainText("fx");
    await expect(newName).toBeFocused();
  });
  expect(problems, "실패한 순서").toEqual([]);
}
