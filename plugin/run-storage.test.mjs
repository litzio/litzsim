// Run after `cargo build --release`: node --test "plugin/*.test.mjs"
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { circuitStates, MAX_FOLDERS } from "./circuit-state.js";
import { memoryStorage, send } from "./fixtures.mjs";
import { recentCircuits } from "./recent-circuits.mjs";
import { clearNotes, clearPlan } from "./rules.js";
import { runStorage } from "./run-storage.mjs";

function setup(t, storage = memoryStorage()) {
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-storage-"));
  const links = new Set();
  t.after(() => {
    // Take the links away first, never what they lead to.
    for (const link of links) unlinkSync(link);
    rmSync(folder, { recursive: true, force: true });
  });
  const linkTo = (target, link) => {
    if (links.has(link)) unlinkSync(link);
    symlinkSync(target, link, "junction");
    links.add(link);
  };
  const states = circuitStates(storage);
  const recent = recentCircuits(states);
  return { folder, linkTo, states, recent, saved: runStorage(states, recent, send) };
}

function writeRun(root, circuit, id, size = 0) {
  const run = path.join(root, circuit, id);
  mkdirSync(run, { recursive: true });
  writeFileSync(path.join(run, "status.json"), JSON.stringify({
    runId: id, circuit: `${circuit}.litzsim`, startedAt: Number(id.slice(9)), revision: "r", state: "failed",
    simulatedTime: 0, stopTime: 1, solverPid: null,
  }));
  writeFileSync(path.join(run, "status.lock"), "");
  writeFileSync(path.join(run, "notes.csv"), "x".repeat(size));
}

async function searched(saved, id) {
  for (;;) {
    const state = await saved.readSearch(id);
    assert.equal(state.ok, true, JSON.stringify(state.error));
    if (state.done) return state;
  }
}

test("folders sharing one results disk count each run once and drop out when their results are gone", async t => {
  const { folder, linkTo, states, recent, saved } = setup(t);
  const at = (...parts) => path.join(folder, ...parts);
  for (const name of ["disk", "one", "two", "plain", "empty"]) mkdirSync(at(name));
  for (const name of ["one", "two"]) linkTo(at("disk"), at(name, "runs"));
  writeFileSync(at("two", "shared.litzsim"), "{}");
  writeRun(at("disk"), "shared", "20260101-000001", 5000);
  writeRun(at("disk"), "shared", "20260101-000002", 5000);
  writeRun(at("plain", "runs"), "gone", "20260101-000003", 100);
  for (const name of ["one", "plain", "empty"]) saved.remember(at(name, "any.litzsim"));
  // `two` is known only as the folder of a recent circuit.
  await recent.remember(at("two", "shared.litzsim"));
  const away = at("away", "gone.litzsim");
  saved.remember(away);

  const { circuits, problems } = await saved.list();
  assert.deepEqual(problems, []);
  assert.deepEqual(circuits.map(row => [row.circuit, row.fileState, row.runs, row.folder]), [
    ["shared.litzsim", "present", 2, "one, two"], ["gone.litzsim", "missing", 1, "plain"],
  ]);
  assert.equal(circuits[0].file, at("two", "shared.litzsim"));
  assert.deepEqual(circuits[0].lastRuns, ["20260101-000002"]);
  assert.deepEqual((await states.readFolders()).sort(), [at("one"), at("plain"), at("two")].sort());

  const confirmed = row => row.removable.map(({ runId, identity }) => ({ runId, identity }));
  const { results } = await saved.clear({ keepLast: true, circuits: circuits.map(row => ({ file: row.file, confirmed: confirmed(row) })) });
  assert.deepEqual(results.map(result => [result.removed, result.left.map(run => run.reason)]), [
    [["20260101-000001"], ["last"]], [["20260101-000003"], []],
  ]);
  assert.deepEqual((await saved.list()).circuits.map(row => row.circuit), ["shared.litzsim"]);
  assert.deepEqual((await states.readFolders()).sort(), [at("one"), at("two")].sort());

  // A link whose target is away is not an empty folder.
  linkTo(at("absent"), at("one", "runs"));
  const broken = await saved.list();
  assert.deepEqual(broken.problems.map(problem => [problem.directory, problem.error.code]), [[at("one"), "ioError"]]);
  assert.ok((await states.readFolders()).includes(at("one")));
});

test("a folder search adds folders with runs, skips links and old layouts, and can be stopped", async t => {
  const { folder, linkTo, states, saved } = setup(t);
  const at = (...parts) => path.join(folder, ...parts);
  writeRun(at("a", "deep", "runs"), "buck", "20260101-000001");
  // Runs before circuits had folders, another program's `runs`, and a link back to the top.
  writeRun(at("old"), "runs", "20260101-000001");
  mkdirSync(at("other", "runs", "train", "epoch"), { recursive: true });
  writeRun(at("node_modules", "x", "runs"), "buck", "20260101-000001");
  linkTo(folder, at("a", "loop"));
  const first = await searched(saved, (await saved.search(folder)).id);
  assert.deepEqual([first.found, first.added, first.skipped, first.stopped], [1, 1, 0, false]);
  assert.deepEqual(await states.readFolders(), [at("a", "deep")]);
  // Choosing the `runs` folder itself finds the folder it is in, which is known by now.
  const again = await searched(saved, (await saved.search(at("a", "deep", "runs"))).id);
  assert.deepEqual([again.found, again.added], [1, 0]);

  for (let i = 0; i < 400; i++) mkdirSync(at("many", String(i % 20), String(i)), { recursive: true });
  const { id } = await saved.search(folder);
  await saved.stopSearch(id);
  const stopped = await searched(saved, id);
  assert.ok(stopped.stopped && stopped.visited < 400, JSON.stringify(stopped));

  const absent = await saved.search(at("absent"));
  assert.equal((await saved.readSearch(absent.id)).error.code, "ENOENT");
  assert.equal((await saved.readSearch(id)).error.code, "unknownSearch");
});

test("the remembered folders are bounded, latest first, and leave the circuits' views alone", async t => {
  const storage = memoryStorage();
  const { states, saved } = setup(t, storage);
  const file = path.resolve("viewed.litzsim");
  await states.saveView(file, { graphs: [] });
  const before = await states.readView(file);
  for (let i = 0; i < MAX_FOLDERS + 10; i++) saved.remember(path.resolve(`folder-${i}`, "a.litzsim"));
  const folders = await states.readFolders();
  assert.equal(folders.length, MAX_FOLDERS);
  assert.equal(folders[0], path.resolve(`folder-${MAX_FOLDERS + 9}`));
  assert.deepEqual(await circuitStates(storage).readView(file), before);
});

test("the clear dialog says which last runs go and which stay", () => {
  const circuit = (fileState, { keptRuns = 0, activeRuns = 0 } = {}) => ({
    fileState, keptRuns, activeRuns, lastRuns: fileState === "missing" ? [] : ["2"],
    removable: ["2", "1"].map(runId => ({ runId, sizeBytes: 1 })),
  });
  const notes = (circuits, keepLast = true, asksLast = false) => {
    const { removed, kept } = clearNotes(circuits.map(item => clearPlan(item, keepLast)), keepLast, asksLast);
    return [removed, kept];
  };
  const [present, missing, pinned] = [circuit("present"), circuit("missing"), circuit("present", { keptRuns: 1 })];
  assert.deepEqual(notes([present, circuit("unknown")]), ["", "회로마다 마지막 실행은 남깁니다."]);
  assert.deepEqual(notes([pinned, missing]),
    ["회로 파일이 없는 회로 1개는 마지막 실행도 지웁니다.", "나머지 회로의 마지막 실행과 고정하거나 이름을 붙인 실행 1개는 남깁니다."]);
  assert.deepEqual(notes([missing, missing]), ["회로 파일이 없는 회로 2개는 마지막 실행도 지웁니다.", ""]);
  assert.deepEqual(notes([missing]), ["회로 파일이 없어 마지막 실행도 지웁니다.", ""]);
  // The pinned run may be the last one.
  assert.deepEqual(notes([circuit("missing", { keptRuns: 1 })]),
    ["회로 파일이 없어 마지막 실행도 따로 남기지 않습니다.", "고정하거나 이름을 붙인 실행 1개는 남깁니다."]);
  assert.deepEqual(notes([present]), ["", "마지막 실행은 남깁니다."]);
  assert.deepEqual(notes([present], true, true), ["", ""]);
  assert.deepEqual(notes([pinned, missing], false), ["", "고정하거나 이름을 붙인 실행 1개는 남깁니다."]);
});
