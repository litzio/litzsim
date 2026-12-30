// Run after `cargo build --release`: node --test "plugin/*.test.mjs"
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { circuitStates, MAX_CIRCUITS, MAX_FOLDERS, MAX_STATE_BYTES, STATE_KEY } from "./circuit-state.js";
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

  const offline = runStorage(circuitStates(undefined), null, send);
  const unsaved = await searched(offline, (await offline.search(at("a"))).id);
  assert.deepEqual([unsaved.found, unsaved.added, unsaved.skipped], [1, 0, 1]);

  // The search finds a new folder but the existing list already fills the limit.
  const full = Array.from({ length: MAX_FOLDERS }, (_, i) => path.resolve("/", String(i)));
  assert.deepEqual(await states.changeFolders(() => full), full);
  const skipped = await searched(saved, (await saved.search(at("a"))).id);
  assert.deepEqual([skipped.found, skipped.added, skipped.skipped], [1, 0, 1]);
  assert.deepEqual(await states.readFolders(), full);
  await states.changeFolders(() => full.slice(1));
  writeRun(at("b", "runs"), "boost", "20260101-000001");
  const partial = await searched(saved, (await saved.search(folder)).id);
  assert.deepEqual([partial.found, partial.added, partial.skipped], [2, 1, 1]);
  assert.equal((await states.readFolders()).length, MAX_FOLDERS);
  await states.changeFolders(() => [at("a", "deep")]);

  for (let i = 0; i < 400; i++) mkdirSync(at("many", String(i % 20), String(i)), { recursive: true });
  const { id } = await saved.search(folder);
  await saved.stopSearch(id);
  const stopped = await searched(saved, id);
  assert.ok(stopped.stopped && stopped.visited < 400, JSON.stringify(stopped));

  // Stopping while one large `runs` is being read ends that too, and adds nothing it finds later.
  for (let i = 0; i < 1500; i++) mkdirSync(at("large", "runs", `a${String(i).padStart(4, "0")}`), { recursive: true });
  writeRun(at("large", "runs"), "z", "20260101-000001");
  const large = await saved.search(at("large"));
  await new Promise(resolve => setTimeout(resolve, 20));
  await saved.stopSearch(large.id);
  const cut = await searched(saved, large.id);
  assert.deepEqual([cut.stopped, cut.found, cut.added], [true, 0, 0]);
  assert.ok(!(await states.readFolders()).includes(at("large")));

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

  // The circuits nearly fill the value. Folders take only what they leave.
  const full = memoryStorage();
  const kept = circuitStates(full);
  const files = Array.from({ length: MAX_CIRCUITS }, (_, i) => path.resolve("/", `circuit-${i}.litzsim`));
  const graphs = i => Array.from({ length: 4 }, (_, g) => ({ signals: Array.from({ length: 3 }, (_, s) => ({ name: `V${i}_${g}_${s}`.padEnd(12, "x"), unit: "V" })) }));
  for (const [i, file] of files.entries()) {
    assert.equal(await kept.saveView(file, { graphs: graphs(i) }), true);
    assert.equal(await kept.saveResult({ file, runId: `20260101-0000${String(i).padStart(2, "0")}`, at: i }), true);
  }
  const size = () => Buffer.byteLength(JSON.stringify(full.kept.get(STATE_KEY)));
  assert.ok(size() > MAX_STATE_BYTES - 15_000 && size() < MAX_STATE_BYTES, String(size()));
  const circuits = full.kept.get(STATE_KEY).circuits;
  assert.equal(circuits.length, MAX_CIRCUITS);
  const many = Array.from({ length: MAX_FOLDERS }, (_, i) => path.resolve("/", `folder-${i}`.padEnd(80, "y")));
  const answered = await kept.changeFolders(() => many);
  assert.deepEqual(full.kept.get(STATE_KEY).circuits, circuits);
  assert.ok(answered.length > 0 && answered.length < MAX_FOLDERS && size() <= MAX_STATE_BYTES);
  const restarted = circuitStates(full);
  assert.deepEqual(await restarted.readFolders(), answered);
  // A circuit that grows takes the room back from the folders.
  assert.equal(await restarted.saveView(files[0], { graphs: [...graphs(0), ...graphs(99).slice(0, 2)] }), true);
  assert.equal(full.kept.get(STATE_KEY).circuits.length, MAX_CIRCUITS);
  assert.ok((await restarted.readFolders()).length < answered.length);
});

test("the clear dialog says which last runs go and which stay", () => {
  const circuit = (fileState, { keptRuns = 0, activeRuns = 0, batchRuns = 0, nestedRuns = 0 } = {}) => ({
    fileState, keptRuns, activeRuns, batchRuns, nestedRuns, runs: 2 + keptRuns + activeRuns + batchRuns + nestedRuns, lastRuns: fileState === "missing" ? [] : ["2"],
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
  // A single run does not make the finished rows of an earlier batch running ones.
  assert.deepEqual(notes([circuit("present", { activeRuns: 1, batchRuns: 2 })], true, true),
    ["", "진행 중인 실행 1개와 회로가 실행 중이라 비울 수 없는 일괄 실행 2개는 남깁니다."]);
  assert.deepEqual(notes([circuit("missing", { nestedRuns: 1 })]),
    ["회로 파일이 없어 마지막 실행도 따로 남기지 않습니다.", "폴더 안에 따로 실행한 결과가 있는 실행 1개는 남깁니다."]);
  assert.deepEqual(notes([present], true, true), ["", ""]);
  assert.deepEqual(notes([pinned, missing], false), ["", "고정하거나 이름을 붙인 실행 1개는 남깁니다."]);
});
