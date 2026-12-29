import { button, composeHangul, holdOperation, placeResistor, submit } from "../ui-actions.mjs";

export const feature = "회로 변수 추가와 편집";
export const expected = "변수를 키보드와 여러 줄 붙여넣기로 이어서 추가하고, 틀린 자리를 골라 고치며, 이름·값·줄바꿈·사용처가 목록과 넓은 표에서 그대로 남는다";
export const files = [
  "plugin/editor.jsx", "plugin/variable-panel.jsx", "plugin/formula-editor.jsx", "plugin/formula.js", "plugin/properties.jsx",
  "plugin/field-commit.jsx", "plugin/field-edits.js", "plugin/value-fields.js",
];

async function paste(input, text) {
  await input.evaluate((node, value) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", value);
    node.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }, text);
}

const selection = input => input.evaluate(node => node.value.slice(node.selectionStart, node.selectionEnd));

export async function run(page, work, log, expect) {
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  const resistance = await placeResistor(page, work);
  await button(page, "변수").click();
  const panel = page.locator("[data-left-view='variables']");
  const row = name => panel.locator(`[data-variable-row="${name}"]`);
  const source = name => panel.getByRole("textbox", { name: name + " 수식 또는 값", exact: true });
  const newName = panel.getByRole("textbox", { name: "새 변수 이름" });
  const newValue = panel.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  const undo = button(page, "되돌리기");
  const type = text => page.keyboard.type(text);
  const press = key => page.keyboard.press(key);

  // Name, Tab, value, Enter, five times from the keyboard only.
  await expect(newName, "열면 새 이름 칸").toBeFocused();
  for (const [name, value, result] of [
    ["Load", "120", "120"], ["Vin", "400", "400"], ["D", "0.12", "120 m"], ["Vout", "Vin*D", "48"], ["Iout", "Vout/Load", "400 m"],
  ]) {
    await type(name);
    await press("Tab");
    await type(value);
    await press("Enter");
    await expect(newName, name + " 뒤 다음 이름 칸").toBeFocused();
    await expect(row(name), name + "의 계산 결과").toContainText(result);
  }
  await expect(panel.locator("[data-variable-added]"), "방금 추가한 행 표시").toHaveCount(1);

  // The part that uses a variable follows its value and its name.
  const part = page.getByRole("application", { name: "회로도 편집 영역" }).locator('[data-part="R1"]');
  await part.dblclick();
  await submit(resistance, "2*Load");
  await part.dblclick();
  await expect(resistance).toHaveAttribute("title", "계산 결과 240 Ω");
  await row("Load").click();
  await expect(source("Load"), "행을 고르면 값 칸").toBeFocused();
  expect(await selection(source("Load")), "값 전체 선택").toBe("120");
  await expect(row("Iout"), "Load를 쓰는 변수").toContainText("사용");
  await type("150");
  await press("Enter");
  await part.dblclick();
  await expect(resistance, "변경된 R1 계산 결과").toHaveAttribute("title", "계산 결과 300 Ω");
  await expect(resistance).toHaveValue("2*Load");
  await button(panel, "Load 이름 바꾸기").click();
  await submit(panel.getByRole("textbox", { name: "Load 이름", exact: true }), "Rload");
  await expect(source("Rload"), "이름을 바꾼 변수가 골라진 채 남음").toHaveValue("150");
  await expect(source("Rload"), "이름을 바꾼 뒤 값 칸").toBeFocused();
  await expect(button(panel, "Iout"), "접힌 사용처 목록").toHaveCount(0);
  await button(panel, "Rload 삭제").click();
  await expect(panel.getByRole("alert"), "사용 중인 변수 삭제").toContainText("사용 중이라 삭제할 수 없습니다.");
  // The refusal opens the list of uses.
  await button(panel, "Iout").click();
  await expect(source("Iout"), "사용처의 변수로 이동").toHaveValue("Vout/Rload");
  await button(panel, "Iout 삭제").click();
  await expect(row("Iout"), "쓰지 않는 변수 삭제").toHaveCount(0);
  await undo.click();
  await expect(row("Iout"), "삭제 되돌리기").toHaveCount(1);
  await row("Rload").click();
  await button(panel, "사용처 2").click();
  await button(panel, "R1 · 저항").click();
  await expect(part, "사용처의 소자를 도면에서 고름").toHaveAttribute("data-selected", "true");
  await part.dblclick();
  await expect(resistance, "이름 변경이 소자 값에 반영").toHaveValue("2*Rload");
  await resistance.press("Escape");

  // Typing goes on while the core applies the previous variable.
  await newName.click();
  await type("fsw");
  await press("Tab");
  await type("100k");
  const held = await holdOperation(page, "apply", expect);
  await press("Enter");
  await held(() => type("Lr"));
  await expect(row("fsw"), "응답 전 입력이 앞 변수에 섞이지 않음").toContainText("100 k");
  await expect(newName, "응답 전에 친 다음 이름").toHaveValue("Lr");
  await expect(newValue).toHaveValue("");

  // A refused formula keeps its draft. Its message selects the wrong characters.
  await press("Tab");
  await type("2*이득 + 1");
  await press("Enter");
  await expect(newValue, "거절한 값").toHaveAttribute("aria-invalid", "true");
  await expect(newValue, "거절 뒤 초점").toBeFocused();
  await expect(newName).toHaveValue("Lr");
  await expect(row("Lr")).toHaveCount(0);
  const wrong = panel.getByRole("alert").getByRole("button");
  await expect(wrong, "거절 이유와 자리").toHaveText("1줄 3번째 글자 · 수식에 쓸 수 없는 글자입니다: 이득");
  await wrong.click();
  expect(await selection(newValue), "오류를 누르면 그 자리 선택").toBe("이득");
  await type("Rl");
  await press("Control+Space");
  const names = panel.getByRole("listbox", { name: "이름과 함수" });
  await expect(names.getByRole("option", { selected: true }), "이름 목록").toContainText("Rload");
  await press("Enter");
  await expect(names).toHaveCount(0);
  await expect(newValue, "고른 이름으로 바꿈").toHaveValue("2*Rload + 1");
  await press("Enter");
  await expect(row("Lr"), "고친 수식 추가").toContainText("301");

  // Enter and Tab that end a composition neither apply the value nor leave the field.
  await newName.fill("mix");
  for (const key of ["Enter", "Tab"]) {
    await composeHangul(newValue, expect, key);
    await expect(newValue, `조합 중 ${key}는 줄을 바꾸지 않음`).toHaveValue("한");
    await expect(newValue, `조합 중 ${key}는 조합만 끝냄`).toBeFocused();
    await expect(newName).toHaveValue("mix");
  }
  await press("Escape");
  await expect(newName, "Esc로 새 변수 취소").toHaveValue("");
  await expect(newValue).toHaveValue("");
  await newValue.focus();
  await press("Tab");
  await expect(newValue, "빈 칸의 Tab은 막지 않음").not.toBeFocused();

  // A pasted block is checked first. One undo removes all of it.
  const review = panel.getByRole("region", { name: "붙여넣은 변수 확인" });
  await newName.focus();
  await paste(newName, "# 공진\nCr = 22n  # 커패시터\n\nk = Lm/2\nLm = 50u\nVin = 1+\n");
  await expect(review.getByRole("alert"), "틀린 줄과 이유").toContainText("6번째 줄 (Vin): 수식 3번째 글자");
  await expect(button(review, "적용 (Enter)"), "한 줄이라도 틀리면 적용하지 않음").toBeDisabled();
  await press("Enter");
  await press("Escape");
  await expect(newName, "취소하면 이름 칸으로").toBeFocused();
  await expect(row("Cr")).toHaveCount(0);
  await expect(row("Vin")).toContainText("400");
  await paste(newName, "Cr = 22n  # 커패시터\n\nk = Lm/2\nLm = 50u\nVin = 380\nD = 0.12");
  await expect(review.getByRole("status"), "적용 전 요약").toHaveText("추가 3 · 값 변경 1 · 그대로 1");
  await expect(review.locator("[data-paste-change='changed']"), "이미 있는 이름의 이전 값").toContainText("400 →");
  await press("Enter");
  await expect(newName, "붙여넣은 뒤 다음 이름 칸").toBeFocused();
  await expect(row("k")).toContainText("25 µ");
  await expect(row("Vin")).toContainText("380");
  await undo.click();
  await expect(row("Cr"), "되돌리기 한 번").toHaveCount(0);
  await expect(row("Lm")).toHaveCount(0);
  await expect(row("Vin")).toContainText("400");
  await newName.focus();
  await paste(newName, "Cr\t22n\r\nLm\t50u\r\n");
  await expect(review.getByRole("status"), "표에서 복사한 줄").toHaveText("추가 2");
  await button(review, "적용 (Enter)").click();
  await expect(row("Lm")).toContainText("50 µ");

  // Line breaks survive edits in the list and in the wide table.
  await newName.fill("k2");
  await press("Tab");
  await type("Rload");
  await press("Shift+Enter");
  await type("+ 1");
  await press("Enter");
  await expect(row("k2")).toContainText("151");
  await row("k2").click();
  await expect(source("k2")).toHaveValue("Rload\n+ 1");
  await button(panel, "넓게 보기").click();
  await expect(panel.getByRole("grid", { name: "회로 변수" }).getByRole("columnheader", { name: "사용처" })).toBeVisible();
  await expect(source("k2"), "넓은 표의 행 아래 편집 칸").toBeFocused();
  await press("Control+End");
  await type("0");
  await button(panel, "왼쪽에 보기").click();
  await expect(source("k2"), "보기를 바꿔도 남는 입력").toHaveValue("Rload\n+ 10");
  await expect(row("k2"), "보기를 바꿀 때 적용하지 않음").toContainText("151");
  await button(panel, "넓게 보기").click();
  await press("Enter");
  await expect(row("k2")).toContainText("160");
  await expect(source("k2"), "값을 고쳐도 남는 줄바꿈").toHaveValue("Rload\n+ 10");

  // An s-expression has its own group, which opens again for a new one.
  await newName.fill("Gc");
  await submit(newValue, "1/s");
  await expect(row("Gc")).toBeVisible();
  await button(panel, "왼쪽에 보기").click();
  await button(panel, "숫자 접기").click();
  await expect(row("Vin")).toHaveCount(0);
  await newName.fill("k3");
  await submit(newValue, "3");
  await expect(row("k3"), "접힌 묶음을 펼침").toBeVisible();
  await expect(newName, "묶음을 펼쳐도 다음 이름 칸").toBeFocused();
  await row("Gc").click();
  await expect(panel.getByRole("img", { name: "조판된 s-수식" })).toBeVisible();
  await submit(source("Gc"), "5");
  await expect(source("Gc"), "종류가 바뀐 변수의 값 칸에 초점").toBeFocused();
  await expect(button(panel, "s-수식 접기"), "마지막 s-수식이 숫자가 됨").toHaveCount(0);

  // A missing variable can be defined without discarding the expression that needs it.
  await button(page, "변수").click();
  await button(page, "실행 설정").click();
  const step = page.locator('[data-parameter="timeStep_s"]');
  await submit(step, "Tnew");
  await expect(step).toHaveAttribute("aria-invalid", "true");
  await button(page, "변수").click();
  await newName.fill("Tnew");
  await submit(newValue, "20n");
  await expect(row("Tnew")).toBeVisible();
  await expect(step).toBeHidden();
  await button(page, "실행 설정").click();
  await expect(step).toHaveValue("Tnew");
  await step.press("Enter");
  await expect(step).toBeHidden();
  await expect(button(page, "실행 설정")).toContainText("20 ns");
  expect(errors, "변수와 실행 설정 사이에서 초점을 옮길 때 예외가 없어야 함").toEqual([]);
}
