import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { button, start, submit } from "../ui-actions.mjs";

export const feature = "외부 파일 변경 충돌 해결";
export const expected = "내 변경 유지는 작업값과 외부 파일을 보존하고 다시 불러오기는 새 디스크 값을 표시한다";
export const files = ["plugin/editor.jsx", "plugin/rules.js", "plugin/properties.jsx", "plugin/host.mjs"];

export async function run(page, work, log, expect) {
  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const file = join(work, "buck.litzsim");
  const disk = () => JSON.parse(readFileSync(file, "utf8"));
  const stop = page.getByRole("textbox", { name: /^종료 시각/ });
  await button(page, "실행 설정").click();
  await submit(stop, "2m");
  await expect(button(page, "되돌리기")).toBeEnabled();
  const prompt = page.getByText("디스크의 회로가 바뀌었습니다. 어느 버전을 사용할까요?");
  async function change(seconds, choice) {
    const copy = disk();
    copy.simulation.stopTime_s = seconds;
    writeFileSync(file, JSON.stringify(copy));
    await prompt.waitFor();
    await button(page, choice).click();
    await prompt.waitFor({ state: "hidden" });
    expect(disk().simulation.stopTime_s).toBe(seconds);
  }
  await change(0.003, "내 변경 유지");
  await button(page, "실행 설정").click();
  await expect(stop, "유지한 작업값").toHaveValue("2m");
  await change(0.004, "다시 불러오기");
  await button(page, "실행 설정").click();
  await expect(stop, "다시 불러온 디스크 값").toHaveValue("4m");
}
