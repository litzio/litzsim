import { button, composeHangul, holdOperation, placeResistor, submit } from "../ui-actions.mjs";

export const feature = "회로 변수 추가와 편집";
export const expected = "R1에 연결한 변수를 바꾸면 사용처와 속성의 계산 결과가 갱신되고, 키보드와 여러 줄 붙여넣기로 변수를 이어서 추가한다";
export const files = [
  "plugin/editor.jsx", "plugin/variable-table.jsx", "plugin/properties.jsx",
  "plugin/field-commit.jsx", "plugin/field-edits.js", "plugin/value-fields.js",
];

async function paste(input, text) {
  await input.evaluate((node, value) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", value);
    node.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }, text);
}

export async function run(page, work, log, expect) {
  const resistance = await placeResistor(page, work);
  await button(page, "변수").click();
  const table = page.getByRole("table", { name: "회로 변수" });
  const newName = table.getByRole("textbox", { name: "새 변수 이름" });
  const newValue = table.getByRole("textbox", { name: "새 변수 수식 또는 값" });
  await newName.fill("Load");
  await submit(newValue, "120");
  const value = table.getByRole("textbox", { name: "Load 수식 또는 값" });
  await expect(value).toHaveValue("120");
  await expect(newName, "추가 뒤 다음 빈 행의 이름 칸").toBeFocused();
  await expect(table.locator("tr[data-variable-added]"), "방금 추가한 행 표시").toHaveCount(1);
  await submit(resistance, "2*Load");
  await button(table, "R1 · 저항").waitFor();
  await page.getByText("계산 결과 240 Ω", { exact: true }).waitFor();
  await submit(value, "150");
  await expect(page.getByText("계산 결과 300 Ω", { exact: true }), "변경된 R1 계산 결과").toBeVisible();
  await expect(resistance).toHaveValue("2*Load");

  // Name, value, Enter or Tab, repeated from the keyboard only.
  await newName.focus();
  await page.keyboard.type("Vin");
  await page.keyboard.press("Tab");
  await page.keyboard.type("400");
  await page.keyboard.press("Enter");
  await expect(table.getByRole("textbox", { name: "Vin 수식 또는 값" })).toHaveValue("400");
  await expect(newName, "Enter 뒤 다음 빈 행").toBeFocused();
  await page.keyboard.type("Vout");
  await page.keyboard.press("Tab");
  await page.keyboard.type("48");
  await page.keyboard.press("Tab");
  await expect(table.getByRole("textbox", { name: "Vout 수식 또는 값" }), "값 칸 Tab으로 추가").toHaveValue("48");
  await expect(newName, "Tab 뒤 다음 빈 행").toBeFocused();
  await page.keyboard.type("fsw");
  await page.keyboard.press("Tab");
  await page.keyboard.type("100k");
  const held = await holdOperation(page, "apply", expect);
  await page.keyboard.press("Enter");
  await held(() => page.keyboard.type("Lr"));
  await expect(table.getByRole("textbox", { name: "fsw 이름" }), "응답 전 입력이 앞 변수에 섞이지 않음").toHaveValue("fsw");
  await expect(table.getByRole("textbox", { name: "fsw 수식 또는 값" })).toHaveValue("100k");
  await expect(newName, "응답 전에 친 다음 이름").toHaveValue("Lr");
  await expect(newValue).toHaveValue("");

  // A rejected addition keeps its draft and focus.
  await page.keyboard.press("Tab");
  await page.keyboard.type("1+");
  await page.keyboard.press("Enter");
  await expect(newValue, "거절 이유").toHaveAttribute("aria-invalid", "true");
  await expect(table.getByRole("alert").filter({ hasText: "/variables/Lr" }), "거절 이유").toBeVisible();
  await expect(newName).toHaveValue("Lr");
  await expect(newValue).toHaveValue("1+");
  await expect(newValue, "거절 뒤 초점").toBeFocused();
  await expect(table.getByRole("textbox", { name: "Lr 이름" })).toHaveCount(0);

  // Composition ends on Tab without adding the row.
  await composeHangul(newValue, expect, "Tab");
  await expect(newValue).toHaveValue("한");
  await expect(newValue, "조합 중 Tab은 조합만 끝냄").toBeFocused();
  await expect(table.getByRole("textbox", { name: "Lr 이름" })).toHaveCount(0);
  await newValue.press("Shift+Tab");
  await expect(newName, "Shift+Tab은 이름 칸으로").toBeFocused();
  await newName.press("Escape");
  await expect(newName).toHaveValue("");
  await expect(newValue).toHaveValue("");
  await newValue.focus();
  await newValue.press("Tab");
  await expect(newValue, "빈 행의 Tab은 막지 않음").not.toBeFocused();

  // Spreadsheet rows become one edit; one undo removes them all.
  await paste(newName, "Cr\t22n\r\nLm\t50u\r\nn\t8\r\n");
  for (const [name, source] of [["Cr", "22n"], ["Lm", "50u"], ["n", "8"]]) {
    await expect(table.getByRole("textbox", { name: name + " 수식 또는 값", exact: true }), "붙여넣은 " + name).toHaveValue(source);
  }
  await expect(newName).toHaveValue("");
  await expect(table.locator("tr[data-variable-added]"), "붙여넣은 행 표시").toHaveCount(3);
  await button(page, "되돌리기").click();
  await expect(table.getByRole("textbox", { name: /^(Cr|Lm|n) 이름$/ }), "되돌리기 한 번").toHaveCount(0);
  await expect(table.getByRole("textbox", { name: "fsw 이름" })).toHaveCount(1);
  await paste(newName, "Cr\t22n\nVin\t2\nk\t\n");
  const alert = table.getByRole("alert").filter({ hasText: "붙여넣은 변수를 추가하지 않았습니다." });
  await expect(alert, "거절한 줄").toContainText("2번째 줄 (Vin)");
  await expect(alert, "거절한 줄").toContainText("3번째 줄 (k)");
  await expect(table.getByRole("textbox", { name: "Cr 이름" }), "한 줄이라도 거절하면 추가하지 않음").toHaveCount(0);
  await paste(newName, "Cr\t22n\nLm\t1+\n");
  await expect(alert, "코어가 거절한 줄").toContainText("2번째 줄 (Lm)");
  await expect(table.getByRole("textbox", { name: "Cr 이름" })).toHaveCount(0);
  await newName.focus();
  await paste(newName, "Cr\t22n\nLm\t50u\nn\t8");
  await expect(alert, "추가하면 거절 안내를 지움").toHaveCount(0);
  await expect(table.locator("tr[data-variable-added]")).toHaveCount(3);
  await expect(newName).toBeFocused();

  // A folded group opens for the added row while focus stays on the next empty row.
  await newName.fill("Gc");
  await submit(newValue, "1/s");
  await expect(table.getByRole("textbox", { name: "Gc 수식 또는 값" })).toHaveValue("1/s");
  await button(table, "숫자 접기").click();
  await expect(table.getByRole("textbox", { name: "Vin 이름" })).toHaveCount(0);
  await newName.fill("k2");
  await submit(newValue, "3");
  await expect(table.getByRole("textbox", { name: "k2 수식 또는 값" }), "접힌 묶음을 펼침").toHaveValue("3");
  await expect(newName, "묶음을 펼쳐도 다음 빈 행").toBeFocused();
  await expect(table.locator("tr[data-variable-added]")).toHaveCount(1);
  const transfer = table.getByRole("textbox", { name: "Gc 수식 또는 값" });
  await submit(transfer, "5");
  await expect(table.getByRole("textbox", { name: "Gc 이름" }), "종류가 바뀐 행에 초점").toBeFocused();
}
