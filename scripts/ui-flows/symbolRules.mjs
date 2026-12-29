import { join } from "node:path";
import { button, start } from "../ui-actions.mjs";

export const feature = "기호 규칙과 포트 이름";
export const expected = "값과 단자 이름은 짙은 회색, 이름은 검정으로 보이고, 포트는 이름을 옅은 몸체 안에 담아 이름 표시를 꺼도 남으며 Enter로 이름을 바꾼다. 선택·회전·끌기·비활성·도움말과 어두운 테마에서도 같은 기호를 그린다";
export const files = ["plugin/schematic.jsx", "plugin/properties.jsx", "plugin/editor.jsx", "plugin/field-edits.js", "plugin/part-tile.jsx", "plugin/part-help.jsx"];

const QUIET = "rgb(51, 58, 68)";
const INK = "rgb(0, 0, 0)";
const TINT = "rgb(231, 234, 240)";
const PORTS = ["CS1", "CS2", "pol", "vlink", "Cmp1H", "Cmp1L", "Cmp2H", "Cmp2L", "Cmp3H", "Cmp3L"];

export async function run(page, work, log, expect, evidence) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  const canvas = await start(page, work, "PFC 서브회로 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^pfc-stage\.litzsim(?:,|$)/ });
  const path = circuit.getByRole("navigation", { name: "회로 경로" });
  const panel = page.getByRole("dialog");
  const part = id => canvas.locator(`[data-part="${id}"]`);
  const label = id => canvas.locator(`[data-label="${id}"]`);
  const fill = locator => locator.evaluate(node => getComputedStyle(node).fill);
  const shot = name => page.screenshot({ path: join(evidence, name + ".png") });
  const fit = () => button(circuit, "전체 보기").click();
  const revision = () => canvas.locator("svg[data-revision]").getAttribute("data-revision");
  const tinted = () => canvas.locator("polyline").evaluateAll((nodes, tint) =>
    nodes.filter(node => getComputedStyle(node).fill === tint).length, TINT);
  // Every tile of the library at once, in a window tall enough to hold the list.
  const library = circuit.getByRole("complementary", { name: "부품 라이브러리" });
  const tiles = async name => {
    await page.setViewportSize({ width: 1920, height: 4200 });
    expect(await button(library, "저항 R").locator("kbd").evaluate(node => getComputedStyle(node).color), `${name}: 흰 종이 위의 단축키 글자색`).toBe(QUIET);
    for (const tile of ["저항 R", "전압계 Shift+V"]) {
      const [key, paper] = await Promise.all(["kbd", "svg"].map(tag => button(library, tile).locator(tag).boundingBox()));
      expect(key.x >= paper.x && key.x + key.width <= paper.x + paper.width && key.y >= paper.y, `${name}: ${tile} 단축키가 흰 종이 안`).toBe(true);
    }
    await library.screenshot({ path: join(evidence, name + ".png") });
    await page.setViewportSize({ width: 1920, height: 1080 });
  };
  const theme = page.getByRole("button", { name: /^색상 모드: / });
  const setTheme = name => expect(async () => {
    if (await theme.getAttribute("aria-label") !== `색상 모드: ${name}`) await theme.click();
    await expect(theme).toHaveAccessibleName(`색상 모드: ${name}`, { timeout: 500 });
  }).toPass();

  // The top sheet: names in black, values in the quieter gray, no arrows beside block terminals.
  await fit();
  expect(await fill(label("Cdc:id")), "이름 글자색").toBe(INK);
  expect(await fill(label("Cdc:value")), "값 글자색").toBe(QUIET);
  await expect(canvas.locator("[data-block-pin]"), "블록 단자 옆의 옛 화살표").toHaveCount(0);
  expect(await tinted(), "바깥 도면에는 포트가 없음").toBe(0);
  await shot("editor-light");
  await tiles("parts-light");

  await part("X2").dblclick();
  await expect(path.getByText(/\(PFC\)$/), "열린 PFC 정의").toBeVisible();
  await fit();
  // The block draws a filled head at each signal input and names its terminals in gray.
  expect(await fill(label("X1.CS1:terminal")), "블록 단자 이름 글자색").toBe(QUIET);
  expect(await tinted(), "전기 포트 넷의 옅은 몸체").toBe(4);
  await shot("pfc-light");

  await part("X1").dblclick();
  await expect(path.getByText(/\(PfcControl\)$/), "열린 PfcControl 정의").toBeVisible();
  await fit();
  expect(await tinted(), "포트마다 옅은 몸체 하나").toBe(PORTS.length);
  const inside = async id => {
    const [name, body] = [await label(`${id}:id`).boundingBox(), await part(id).boundingBox()];
    return name.x >= body.x - 1 && name.x + name.width <= body.x + body.width + 1
      && name.y >= body.y - 1 && name.y + name.height <= body.y + body.height + 1;
  };
  for (const id of PORTS) {
    await expect(label(`${id}:id`), `${id}: 포트 이름`).toHaveText(id);
    expect(await inside(id), `${id}: 이름이 몸체 안`).toBe(true);
  }
  expect(await fill(label("PI1:value")), "PI 값 글자색").toBe(QUIET);
  await shot("control-light");

  // The sheet-wide switch hides part names. A port's name is its symbol and stays.
  await canvas.press("Control+Shift+Semicolon");
  await expect(label("PI1:id"), "이름 표시를 끈 PI").toHaveCount(0);
  for (const id of PORTS) await expect(label(`${id}:id`), `${id}: 이름 표시를 꺼도 남음`).toBeVisible();
  await shot("control-names-off");
  await canvas.press("Control+Shift+Semicolon");
  await expect(label("PI1:id"), "다시 켠 이름").toBeVisible();

  // A part has its own name switch; a port has none.
  const nameSwitch = panel.getByRole("checkbox", { name: "이름 표시" });
  await part("PI1").dblclick();
  await expect(nameSwitch, "PI 속성의 이름 표시").toBeVisible();
  await page.keyboard.press("Escape");
  await part("CS1").dblclick();
  await expect(panel.getByRole("combobox", { name: "단자 쪽" }), "포트 속성").toBeVisible();
  await expect(nameSwitch, "포트 속성의 이름 표시").toHaveCount(0);
  await shot("port-selected");
  await page.keyboard.press("Escape");

  // Keyboard rename, as for a net label: the body grows with the name and the terminal stays.
  const issues = await canvas.locator("[data-issue]").count();
  const before = await part("CS1").boundingBox();
  await canvas.getByRole("button", { name: "포트 이름 변경: CS1" }).focus();
  await page.keyboard.press("Enter");
  const edit = page.getByRole("dialog", { name: "신호 입력 포트 이름 변경" });
  const name = edit.getByRole("textbox", { name: "신호 입력 포트 이름" });
  await expect(name, "Enter로 연 이름 칸").toBeFocused();
  await page.keyboard.type("Isense_phase_1");
  await name.press("Enter");
  await expect(edit).toBeHidden();
  await expect(label("Isense_phase_1:id"), "바꾼 포트 이름").toHaveText("Isense_phase_1");
  const after = await part("Isense_phase_1").boundingBox();
  expect(after.width > before.width, "이름만큼 길어진 몸체").toBe(true);
  expect(Math.abs(after.x + after.width - before.x - before.width) < 1 && Math.abs(after.y - before.y) < 1, "단자 쪽 끝은 그대로").toBe(true);
  expect(await inside("Isense_phase_1"), "긴 이름도 몸체 안").toBe(true);
  await expect(canvas.locator("[data-issue]"), "새 겹침 없음").toHaveCount(issues);
  await shot("port-renamed");
  await canvas.getByRole("button", { name: "포트 이름 변경: Isense_phase_1" }).focus();
  await page.keyboard.press("Space");
  await expect(name, "Space로 연 이름 칸").toBeFocused();
  await page.keyboard.press("Escape");
  await expect(edit).toBeHidden();
  await button(page, "되돌리기").click();
  await expect(label("CS1:id"), "되돌린 포트 이름").toHaveText("CS1");
  log("ok ports");

  // Selection, a quarter turn, a drag preview and an inactive part draw the same strokes.
  await part("Cmp1H_inner").click();
  let was = await revision();
  await page.keyboard.press("Shift+R");
  await expect.poll(revision, { message: "회전한 비교기" }).not.toBe(was);
  await shot("comparator-rotated");
  await button(page, "되돌리기").click();
  await expect.poll(revision, { message: "되돌린 회전" }).toBe(was);
  const box = await part("PI1").boundingBox();
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 30, y + 24, { steps: 6 });
  await shot("dragging");
  await page.mouse.move(x, y, { steps: 6 });
  await page.mouse.up();
  await part("PI1").click({ button: "right" });
  await page.getByRole("menuitem", { name: /^비활성/ }).click();
  await expect(canvas.locator("g[opacity]"), "흐리게 그린 PI").toHaveCount(1);
  await shot("inactive");
  await button(page, "되돌리기").click();
  await expect(canvas.locator("g[opacity]"), "다시 진하게 그린 PI").toHaveCount(0);

  // The help of a part draws the same symbol, and so do the tiles of the quick insert.
  await part("PI1").click();
  await part("PI1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "도움말" }).click();
  await expect(page.locator("[data-part-help]"), "PI 도움말").toHaveAttribute("data-part-help", "pi");
  await shot("help");
  await page.keyboard.press("Escape");
  await expect(page.locator("[data-part-help]")).toHaveCount(0);
  const sheet = await canvas.boundingBox();
  await page.mouse.dblclick(sheet.x + 40, sheet.y + sheet.height - 40);
  const search = page.getByRole("textbox", { name: "삽입할 소자 검색" });
  await search.waitFor();
  await search.fill("pwm");
  await shot("quick-insert");
  await page.keyboard.press("Escape");
  await search.waitFor({ state: "hidden" });
  log("ok states");

  // The paper stays white in the dark theme, so the gray text and the tint keep their values.
  await setTheme("다크");
  try {
    await fit();
    expect(await fill(label("PI1:value")), "어두운 테마의 값 글자색").toBe(QUIET);
    expect(await tinted(), "어두운 테마의 옅은 몸체").toBe(PORTS.length);
    expect(await canvas.locator("svg[data-revision]").evaluate(node => getComputedStyle(node).backgroundColor), "어두운 테마의 종이").toBe("rgb(255, 255, 255)");
    await shot("control-dark");
    await button(path, "회로").click();
    await expect(path).toBeHidden();
    await fit();
    await shot("editor-dark");
    await tiles("parts-dark");
  } finally {
    await setTheme("라이트");
  }
  return `포트 ${PORTS.length}개, 값 글자 ${QUIET}, 포트 채움 ${TINT}`;
}
