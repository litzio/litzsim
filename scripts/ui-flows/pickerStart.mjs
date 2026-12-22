import { copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { button, chooseFile, shownFolder, start } from "../ui-actions.mjs";

export const feature = "열기·새 회로·가져오기를 지금 회로의 폴더에서 시작";
export const expected = "같은 폴더의 두 번째 새 회로는 circuit-2로 제안되고, 세 단계 아래 회로를 연 뒤 열기·새 회로·가져오기와 시작 화면의 열기·파형 열기·예제 사본이 그 폴더에서 시작한다. 즐겨찾기 밖 회로의 폴더에서도 시작하고 새 회로를 만든다";
export const files = [
  "plugin/screen.jsx", "plugin/editor.jsx", "plugin/editor-commands.js", "plugin/start-screen.jsx",
  "plugin/recent-circuits.mjs", "plugin/host.mjs",
];

export async function run(page, work, log, expect) {
  await start(page, work, "새 회로…");
  const dialog = page.getByRole("dialog");
  const name = dialog.getByRole("textbox", { name: "새 파일 이름" });
  const place = dialog.getByRole("combobox", { name: "위치" });
  const tools = page.getByRole("tabpanel", { name: /^circuit\.litzsim(?:,|$)/ });
  await button(tools, "새 회로…").click();
  await expect(name, "같은 폴더의 두 번째 새 회로 이름").toHaveValue("circuit-2");
  await expect(place, "지금 회로의 폴더").toHaveAttribute("title", work);
  await name.press("Enter");
  await page.getByRole("tab", { name: "circuit-2.litzsim", exact: true }).waitFor();

  const deep = join(work, "a", "b", "c");
  mkdirSync(deep, { recursive: true });
  copyFileSync(join(work, "circuit.litzsim"), join(deep, "deep.litzsim"));
  const second = page.getByRole("tabpanel", { name: /^circuit-2\.litzsim(?:,|$)/ });
  await button(second, "열기…").click();
  const picker = page.getByRole("dialog", { name: "파일 선택" });
  await expect(shownFolder(picker), "열기의 시작 폴더").toHaveAttribute("title", work);
  await chooseFile(page, join(deep, "deep.litzsim"));
  const circuit = page.getByRole("tabpanel", { name: /^deep\.litzsim(?:,|$)/ });
  await circuit.getByRole("application", { name: "회로도 편집 영역" }).waitFor();

  async function startsDeep(open, label) {
    await open();
    await expect(shownFolder(picker), label).toHaveAttribute("title", deep);
    await expect(picker.getByRole("option", { name: "deep.litzsim" }), label + "의 회로").toBeVisible();
    await button(picker, "취소").click();
    await picker.waitFor({ state: "hidden" });
  }
  await startsDeep(() => button(circuit, "열기…").click(), "세 단계 아래 회로의 열기");
  await button(circuit, "새 회로…").click();
  await expect(place, "세 단계 아래 회로의 새 회로 위치").toHaveAttribute("title", deep);
  await expect(name, "새 폴더의 기본 이름").toHaveValue("circuit");
  await button(dialog, "취소").click();
  await startsDeep(() => button(circuit, "가져오기…").click(), "서브회로 가져오기");

  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  const home = page.getByRole("tabpanel", { name: "LitzSim", exact: true });
  await startsDeep(() => button(home, "열기…").click(), "시작 화면의 열기");
  await button(home, "파형 열기…").click();
  await expect(shownFolder(picker), "시작 화면의 파형 열기").toHaveAttribute("title", deep);
  await button(picker, "취소").click();
  await button(home, "예제").click();
  await button(home, "개루프 벅 컨버터 사본 만들기").click();
  await expect(place, "예제 사본의 위치").toHaveAttribute("title", deep);
  await expect(name, "예제 사본의 이름").toHaveValue("buck");
  await button(dialog, "취소").click();

  // A favorite's sibling is inside the Host's root but outside the opened folders.
  const outside = join(work, "..", "outside");
  mkdirSync(outside);
  copyFileSync(join(work, "circuit.litzsim"), join(outside, "far.litzsim"));
  await button(home, "열기…").click();
  await chooseFile(page, join(outside, "far.litzsim"));
  const far = page.getByRole("tabpanel", { name: /^far\.litzsim(?:,|$)/ });
  await far.getByRole("application", { name: "회로도 편집 영역" }).waitFor();
  await button(far, "열기…").click();
  await expect(shownFolder(picker), "즐겨찾기 밖 회로의 열기").toHaveAttribute("title", outside);
  await button(picker, "취소").click();
  await button(far, "새 회로…").click();
  await expect(place, "즐겨찾기 밖 회로의 새 회로 위치").toHaveAttribute("title", outside);
  await name.press("Enter");
  await page.getByRole("tab", { name: /^circuit\.litzsim — outside$/ }).waitFor();
  log("Start folders followed " + deep.slice(work.length) + " and a folder outside the favorites");
}
