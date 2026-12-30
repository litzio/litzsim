import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkTrace, chooseFile, runPicker, start, waitForRun } from "../ui-actions.mjs";

export const feature = "시작 화면에서 최근 회로와 실행 열기";
export const expected = "검색한 최근 회로의 도면과 완료 실행이 보이고 외부 일괄 실행을 추가하고 지우면 목록이 갱신되며 두 실행의 파형과 회로가 다시 열린다. 이름이 같은 두 회로는 상위 폴더로 구분되고 상위 폴더 이름으로 찾는다";
export const files = [
  "plugin/start-screen.jsx", "plugin/recent-runs.js", "plugin/recent-circuits.mjs", "plugin/host.mjs",
  "plugin/editor.jsx", "plugin/waveform.jsx",
];

export async function run(page, work, log, expect) {
  const canvas = await start(page, work, "개루프 벅 컨버터 사본 만들기");
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  for (const name of ["파형 · buck.litzsim", "buck.litzsim"]) {
    await button(page, name + " 닫기").click();
    await page.getByRole("tab", { name, exact: true }).waitFor({ state: "detached" });
  }

  await button(page, "최근").click();
  const search = page.getByRole("textbox", { name: "검색", exact: true });
  const recent = page.getByRole("table", { name: "최근 회로" });
  await search.fill("없는 회로");
  await expect(recent, "일치하지 않는 검색").toBeHidden();
  await search.fill("buck");
  await expect(recent.getByRole("row", { name: /buck\.litzsim/ }), "최근 회로의 실행 상태").toContainText("완료");
  const preview = page.getByRole("region", { name: "도면 미리보기" });
  await expect(preview.getByText("R1", { exact: true }), "최근 회로의 도면").toBeVisible();

  const history = page.getByRole("table", { name: "최근 실행" });
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");
  const core = (...args) => JSON.parse(execFileSync(cli, args, { cwd: work, encoding: "utf8" }));
  await expect(history.locator("tbody tr")).toHaveCount(1);
  // An external batch does not notify the Host or create a new circuit folder.
  writeFileSync(join(work, "cases.json"), JSON.stringify({
    version: 1, targets: { r: { op: "setParameter", id: "R1", key: "resistance_ohm" } },
    cases: [{ caseId: "light", values: { r: 4 } }],
    measures: [{ id: "i", channel: "L1_A", stat: "average", from_s: 0.0006, to_s: 0.001 }],
  }));
  const [row] = core("batch", "buck.litzsim", "--cases", "cases.json").rows;
  expect(row.status).toBe("completed");
  expect(row.runDirectory.endsWith(join("runs", "buck", row.runId))).toBe(true);
  await expect(history.locator("tbody tr")).toHaveCount(2);
  await button(history.locator("tr").filter({ has: page.locator('td[title$="' + row.runId + '"]') }), "파형").click();
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", row.runId);
  log(await checkTrace(page, wave, log, "L1_A"));
  await button(page, "파형 · buck.litzsim 닫기").click();
  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  await expect(history.locator("tbody tr")).toHaveCount(2);
  core("delete", row.runDirectory);
  await expect(history.locator("tbody tr")).toHaveCount(1);
  await button(history, "파형").click();
  log(await checkTrace(page, wave, log, "L1_A"));
  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  await button(preview, "도면 열기").click();
  await expect(canvas.locator('[data-part="R1"]'), "다시 연 회로").toBeVisible();

  // Two more buck.litzsim in x\work and y\work. The open folder is also named work, so the
  // folder column shows each parent that tells the three apart.
  for (const parent of ["x", "y"]) {
    const folder = join(work, parent, "work");
    mkdirSync(folder, { recursive: true });
    copyFileSync(join(work, "buck.litzsim"), join(folder, "buck.litzsim"));
    await button(circuit, "열기…").click();
    await chooseFile(page, join(folder, "buck.litzsim"));
    // Litzio names tabs of files with the same name by their folders.
    const copy = page.getByRole("tab", { name: `buck.litzsim — ${parent}/work`, exact: true });
    await copy.waitFor();
    const opened = page.getByRole("tabpanel", { name: `buck.litzsim — ${parent}/work` });
    await opened.locator('[data-part="R1"]').waitFor();
    await button(page, `buck.litzsim — ${parent}/work 닫기`).click();
    await copy.waitFor({ state: "detached" });
  }
  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  await search.fill("");
  const folders = recent.locator("tbody td:nth-child(2)");
  await expect(folders, "같은 이름 회로의 폴더 칸").toHaveText(["y\\work", "x\\work", "recentCircuit\\work"]);
  await expect(folders.first(), "폴더 칸 도움말의 전체 경로").toHaveAttribute("title", join(work, "y", "work"));
  await search.fill("\\x\\");
  await expect(folders, "상위 폴더 이름으로 찾기").toHaveText(["x\\work"]);
  await search.fill("");
  await expect(recent.getByRole("row"), "검색을 지운 최근 표").toHaveCount(4);
}
