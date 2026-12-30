import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, copyFileSync, existsSync, mkdirSync, openSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { button, checkTrace, chooseRun, openRuns, runPicker, start, waitForRun } from "../ui-actions.mjs";

export const feature = "저장 공간 보기와 파형 탭에서 실행 결과 비우기";
export const expected = "회로별 실행 결과가 큰 순서로 보이고, 확인한 실행만 지워지며 고정·이름·마지막 실행, 안에 다른 실행이 있는 실행과 회로 파일은 남는다. 회로 파일이 없는 결과는 모두 비운다. 지운 실행을 보던 파형 탭은 남은 실행으로 바뀌고, 폴더에서 찾기로 다른 폴더의 결과를 더한다. 안에 다른 실행이 있으면 실행 삭제도 거절하고 이유를 알린다";
export const files = [
  "plugin/run-storage.jsx", "plugin/run-storage.mjs", "plugin/run-clear.jsx", "plugin/run-table.jsx",
  "plugin/start-screen.jsx", "plugin/start-screen.css", "plugin/waveform.jsx", "plugin/screen.jsx",
  "plugin/circuit-state.js", "plugin/recent-circuits.mjs", "plugin/host.mjs",
];

const digest = file => createHash("sha256").update(readFileSync(file)).digest("hex");

/** Every file below a folder with its content, except locks. */
function stored(folder) {
  return Object.fromEntries(readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile() && !entry.name.endsWith(".lock"))
    .map(entry => join(entry.parentPath, entry.name)).map(file => [file, digest(file)]));
}

export async function run(page, work, log, expect, evidence) {
  const cli = resolve(import.meta.dirname, "../../target/plugin/litzsim/bin/litzsim.exe");
  const core = (...args) => JSON.parse(execFileSync(cli, args, { cwd: work, encoding: "utf8" }));
  const finish = async file => {
    const { runDirectory, runId } = core("start", file);
    await expect.poll(() => core("status", runDirectory).state, { message: file, timeout: 30_000 }).toBe("completed");
    return { runDirectory, runId };
  };
  const runs = circuit => readdirSync(join(work, "runs", circuit)).filter(name => /^\d{8}-/.test(name)).sort();
  const theme = page.getByRole("button", { name: /^색상 모드/ });
  /** The same state in both themes. A dialog covers the theme button, so it changes the attribute only. */
  async function shots(name) {
    const html = page.locator("html");
    const before = await html.getAttribute("data-theme");
    for (const mode of ["light", "dark"]) {
      await html.evaluate((element, mode) => {
        element.dataset.theme = mode;
        element.classList.toggle("dark", mode === "dark");
      }, mode);
      await page.waitForTimeout(250);
      await page.screenshot({ path: join(evidence, `${name}-${mode}.png`) });
    }
    await html.evaluate((element, mode) => {
      element.dataset.theme = mode;
      element.classList.toggle("dark", mode === "dark");
    }, before);
  }

  await start(page, work, "개루프 벅 컨버터 사본 만들기");
  await expect(theme).toBeVisible();
  const circuit = page.getByRole("tabpanel", { name: /^buck\.litzsim(?:,|$)/ });
  await button(circuit, "실행").click();
  await waitForRun(circuit);
  const wave = page.getByRole("tabpanel", { name: "파형 · buck.litzsim" });
  await runPicker(wave).waitFor();
  const [first] = runs("buck");
  const pinned = await finish("buck.litzsim");
  core("pin", pinned.runDirectory);
  await finish("buck.litzsim");
  let last = await finish("buck.litzsim");
  for (const name of ["boost-old", "llc-stage"]) {
    copyFileSync(join(work, "buck.litzsim"), join(work, name + ".litzsim"));
    for (let i = 0; i < 2; i++) await finish(name + ".litzsim");
  }
  rmSync(join(work, "boost-old.litzsim"));
  const far = join(work, "other", "nested");
  mkdirSync(far, { recursive: true });
  copyFileSync(join(work, "buck.litzsim"), join(far, "dab.litzsim"));
  await finish(join(far, "dab.litzsim"));

  // The waveform tab keeps the first run in view, which is cleared from the other tab.
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", last.runId);
  await chooseRun(wave, first);
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", first);
  await button(page, "LitzSim").first().waitFor();
  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  const home = page.getByRole("tabpanel", { name: "LitzSim", exact: true });
  await button(home, "저장 공간").click();
  const table = home.getByRole("table", { name: "회로별 실행 결과" });
  const row = name => table.getByRole("row").filter({ has: page.getByRole("checkbox", { name: name + ".litzsim 선택", exact: true }) });
  await expect(table.locator("tbody tr")).toHaveCount(3);
  await expect(table.locator("tbody tr").first(), "가장 큰 회로가 먼저").toContainText("buck.litzsim");
  await expect(row("boost-old")).toContainText("회로 파일 없음");
  await expect(button(home, "비우기…")).toBeDisabled();
  await shots("storage");
  await page.setViewportSize({ width: 760, height: 700 });
  await shots("storage-narrow");
  await page.setViewportSize({ width: 1440, height: 900 });

  await row("buck").click();
  await row("boost-old").getByRole("checkbox").click();
  await expect(home.getByText("회로 2개 선택", { exact: true })).toBeVisible();
  await shots("storage-selected");
  const clearing = page.getByRole("dialog", { name: "실행 결과 비우기" });
  await button(home, /^비우기 · .*…$/).click();
  await expect(clearing).toContainText(/회로 2개의 실행 4개, .+를 지웁니다\. 되돌릴 수 없습니다\./);
  await expect(clearing).toContainText("회로 파일이 없는 회로 1개는 마지막 실행도 지웁니다.");
  await expect(clearing).toContainText("나머지 회로의 마지막 실행과 고정하거나 이름을 붙인 실행 1개는 남깁니다.");
  await shots("storage-confirm");
  await button(clearing, "취소").click();
  await clearing.waitFor({ state: "hidden" });
  expect(runs("buck")).toHaveLength(4);

  // A run that ends while the dialog is open was not confirmed, so it stays.
  await button(home, /^비우기 · .*…$/).click();
  let newest = await finish("buck.litzsim");
  const before = stored(work);
  await button(clearing, "비우기").click();
  await expect(home.getByRole("status").filter({ hasText: /^실행 4개, .+를 비웠습니다\.$/ })).toBeVisible();
  expect(runs("buck")).toEqual([pinned.runId, last.runId, newest.runId].sort());
  expect(runs("boost-old")).toEqual([]);
  const after = stored(work);
  for (const [file, hash] of Object.entries(before)) {
    const [, name, id] = /[\\/]runs[\\/]([^\\/]+)[\\/](\d{8}-[^\\/]+)[\\/]/.exec(file) ?? [];
    const kept = !id || name !== "boost-old" && (name !== "buck" || [pinned.runId, last.runId, newest.runId].includes(id));
    if (after[file] !== (kept ? hash : undefined)) throw new Error(`Unexpected change of ${file}`);
  }
  await expect(table.locator("tbody tr"), "결과가 없는 회로는 목록에서 빠짐").toHaveCount(2);
  await shots("storage-cleared");

  // The waveform tab was showing `first`.
  await page.getByRole("tab", { name: "파형 · buck.litzsim", exact: true }).click();
  await expect(runPicker(wave), "남은 실행으로 바뀐 파형 탭").toHaveAttribute("data-run-id", newest.runId);
  expect(existsSync(join(work, "runs", "buck", first))).toBe(false);

  // The tab shows the newest run and is hidden. The list read after a clear holds a run started elsewhere since.
  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  await row("buck").click();
  await button(home, /^비우기 · .*…$/).click();
  await clearing.waitFor();
  const later = await finish("buck.litzsim");
  await button(clearing, "비우기").click();
  await expect(home.getByRole("status").filter({ hasText: /^실행 1개, .+를 비웠습니다\.$/ })).toBeVisible();
  expect(runs("buck")).toEqual([pinned.runId, newest.runId, later.runId].sort());
  [last, newest] = [newest, later];
  await page.getByRole("tab", { name: "파형 · buck.litzsim", exact: true }).click();
  await expect(runPicker(wave), "비우는 동안 끝난 실행으로 바뀐 파형 탭").toHaveAttribute("data-run-id", newest.runId);

  // Clear this circuit while its waveform file is open here.
  await chooseRun(wave, last.runId);
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", last.runId);
  log(await checkTrace(page, wave, log));
  await openRuns(wave);
  await expect(page.getByText(/^실행 3개 · /)).toBeVisible();
  await shots("wave-runs");
  await button(page, "이 회로 비우기…").click();
  await expect(clearing).toContainText(/buck\.litzsim의 실행 1개, /);
  await shots("wave-confirm");
  await clearing.getByRole("checkbox", { name: "마지막 실행 남기기" }).uncheck();
  await expect(clearing).toContainText(/buck\.litzsim의 실행 2개, /);
  await button(clearing, "비우기").click();
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", pinned.runId);
  expect(runs("buck")).toEqual([pinned.runId]);
  log("파형 탭이 연 실행까지 지움");

  await page.getByRole("tab", { name: "LitzSim", exact: true }).click();
  await button(home, "폴더에서 찾기…").click();
  const picker = page.getByRole("dialog", { name: "폴더 선택" });
  await button(picker, "경로 입력").click();
  await picker.getByRole("combobox", { name: "폴더 경로" }).fill(join(work, "other") + "\\");
  await button(picker, /선택$|열기$/).last().click();
  await expect(home.getByText("실행 결과가 있는 폴더 1개를 더했습니다.", { exact: true })).toBeVisible();
  await expect(row("dab")).toContainText("nested");
  await shots("storage-found");

  // Another program has a waveform open. The folder stays whole and the reason is shown.
  const [busy] = runs("llc-stage");
  const held = openSync(join(work, "runs", "llc-stage", busy, "result.litzwave"));
  try {
    await row("llc-stage").click();
    await button(home, /^비우기 · .*…$/).click();
    await button(clearing, "비우기").click();
    await expect(home.getByText("비운 실행이 없습니다. 1개는 남았습니다: 다른 프로그램에서 사용 중 1개.", { exact: true })).toBeVisible();
    await shots("storage-in-use");
    expect(runs("llc-stage")).toHaveLength(2);
  } finally {
    closeSync(held);
  }

  // The snapshot of a confirmed run is run again while the dialog is open. Both runs stay.
  await row("llc-stage").click();
  await button(home, /^비우기 · .*…$/).click();
  await clearing.waitFor();
  const inner = await finish(join("runs", "llc-stage", busy, "circuit.litzsim"));
  const whole = stored(join(work, "runs", "llc-stage"));
  await button(clearing, "비우기").click();
  await expect(home.getByText("비운 실행이 없습니다. 1개는 남았습니다: 폴더 안에 따로 실행한 결과가 있음 1개.", { exact: true })).toBeVisible();
  await expect(home.getByText(/실행 폴더 안에 따로 실행한 결과\(runs\)가 있어 비우지 않습니다/)).toBeVisible();
  await expect(row("llc-stage").getByRole("checkbox")).toBeDisabled();
  await shots("storage-nested");
  expect(existsSync(resolve(work, inner.runDirectory))).toBe(true);
  expect(stored(join(work, "runs", "llc-stage"))).toEqual(whole);

  // A direct delete must refuse even a pinned run when its snapshot was run again.
  const child = await finish(join(pinned.runDirectory, "circuit.litzsim"));
  core("pin", child.runDirectory);
  const saved = stored(pinned.runDirectory);
  await page.getByRole("tab", { name: "파형 · buck.litzsim", exact: true }).click();
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", pinned.runId);
  await button(wave, "파형 도구").click();
  await button(page, "실행 삭제").click();
  await button(page.getByRole("alertdialog").or(page.getByRole("dialog")), "삭제").click();
  await expect(page.getByText(/따로 실행한 결과가 있어 삭제할 수 없습니다.*안쪽 runs 폴더/)).toBeVisible();
  // The error opens the notification list, including the earlier clear receipt.
  const cleared = page.getByRole("listitem").filter({ hasText: /실행 2개, .+를 비웠습니다\./ });
  await button(cleared, "알림 닫기").click();
  await expect(cleared).toBeHidden();
  await shots("delete-nested");
  await expect(runPicker(wave)).toHaveAttribute("data-run-id", pinned.runId);
  expect(stored(pinned.runDirectory)).toEqual(saved);
  return "비우기 전후 파일과 해시가 일치함";
}
