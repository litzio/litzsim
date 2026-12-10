import assert from "node:assert/strict";
import childProcess from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { coreTestTemp } from "./core-test-temp.mjs";
import { activate } from "./host.mjs";

const release = fileURLToPath(new URL("../target/release/", import.meta.url));
const executable = ["litzsim.exe", "litzsim"].map(name => path.join(release, name)).find(existsSync);
const realSpawn = childProcess.spawn;

function trackCore(t, start = options => realSpawn(executable, ["serve"], options)) {
  const temp = coreTestTemp();
  const children = [];
  t.mock.method(childProcess, "spawn", (_file, args, options) => {
    assert.deepEqual(args, ["serve"]);
    const child = start({ ...options, env: temp.env(options.env) }, children.length);
    children.push({ child, closed: once(child, "close") });
    return child;
  });
  syncBuiltinESMExports();
  t.after(async () => {
    t.mock.restoreAll();
    syncBuiltinESMExports();
    try {
      for (const { child, closed } of children) {
        if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
        await closed;
      }
    } finally {
      temp.remove();
    }
  });
  return children;
}

function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if (error.code === "ESRCH") return false;
    throw error;
  }
}

async function waitFor(check) {
  const deadline = performance.now() + 5000;
  do {
    const done = await check();
    if (done) return done;
    await delay(20);
  } while (performance.now() < deadline);
  assert.fail("Timed out waiting for the run's process or status");
}

function fakeCore(script, options) {
  return realSpawn(process.execPath, ["--input-type=module", "-e", script], options);
}

test("Host respawns after the real core is killed, recovers the run status and saves the editor document", async t => {
  assert.ok(executable, "build the core first: cargo build --release");
  const children = trackCore(t);
  const folder = mkdtempSync(path.join(tmpdir(), "litzsim-host-"));
  const file = path.join(folder, "long.litzsim");
  const source = JSON.parse(readFileSync(new URL("../examples/rc.litzsim", import.meta.url), "utf8"));
  source.simulation.stopTime_s = 100_000;
  source.simulation.outputStep_s = 1;
  writeFileSync(file, JSON.stringify(source));
  const host = await activate();
  const call = async (op, payload) => {
    const response = await host.operations[op](payload);
    assert.equal(response.ok, true, JSON.stringify(response.error));
    return response;
  };
  try {
    const opened = await call("inspect", { file });
    const edited = await call("apply", {
      document: opened.document, expectedRevision: opened.revision,
      ops: [{ op: "setSimulation", key: "stopTime_s", value: 99_999 }],
    });
    const started = await call("start", { file, document: edited.document, expectedRevision: edited.layout.revision });
    const query = { file, runId: started.runId };
    const running = await waitFor(async () => {
      const status = await call("status", query);
      assert.equal(status.state, "running");
      return status.solverPid && status;
    });

    const original = children[0];
    assert.equal(original.child.kill("SIGKILL"), true);
    await original.closed;
    const readStatus = () => JSON.parse(readFileSync(path.join(started.runDirectory, "status.json"), "utf8"));
    const canceled = await waitFor(() => {
      const status = readStatus();
      return status.state === "canceled" && status;
    });
    assert.equal(canceled.revision, edited.layout.revision);
    await waitFor(() => !processAlive(running.solverPid));
    t.diagnostic("Force-killed serve: active run persisted as canceled and the solver exited.");

    await call("ping");
    assert.equal(children.length, 2);
    assert.equal((await call("status", query)).state, "canceled");
    const after = await call("apply", {
      document: edited.document, expectedRevision: edited.layout.revision,
      ops: [{ op: "setSimulation", key: "outputStep_s", value: 2 }],
    });
    const saved = await call("save", { file, document: after.document, expectedDiskRevision: opened.diskRevision });
    const reopened = await call("inspect", { file });
    assert.equal(reopened.diskRevision, saved.diskRevision);
    assert.equal(reopened.document.simulation.stopTime_s, 99_999);
    assert.equal(reopened.document.simulation.outputStep_s, 2);
  } finally {
    await host.dispose();
    rmSync(folder, { recursive: true, force: true });
  }
  assert.ok(children.every(({ child }) => !processAlive(child.pid)));
});

test("Host closes a timed-out core before the next request and never replays the failed call", async t => {
  const children = trackCore(t, (options, index) => {
    if (index !== 0) return realSpawn(executable, ["serve"], options);
    return fakeCore(`
      import { createInterface } from "node:readline";
      setInterval(() => {}, 1000); // Stay alive even after the Host closes stdin.
      for await (const line of createInterface({ input: process.stdin })) {
        const { op } = JSON.parse(line);
        if (op === "ping") console.log(JSON.stringify({ ok: true, version: "fixture" }));
        else setTimeout(() => console.log(JSON.stringify({ ok: true, late: op })), 3200);
      }
    `, options);
  });
  const host = await activate();
  try {
    assert.equal((await host.operations.ping()).version, "fixture");
    const startedAt = performance.now();
    const failed = host.operations.apply({});
    const failedCheck = assert.rejects(failed, /did not respond/);
    const queued = host.operations.ping();
    await failedCheck;
    assert.ok(performance.now() - startedAt >= 3000);
    const reply = await queued;
    assert.equal(reply.ok, true);
    assert.notEqual(reply.version, "fixture");
    assert.equal(children.length, 2);
    assert.equal(processAlive(children[0].child.pid), false);
  } finally {
    await host.dispose();
  }
  assert.ok(children.every(({ child }) => !processAlive(child.pid)));
});

test("Host reports the stderr tail on a failed restart ping and closes permanently on dispose", async t => {
  const children = trackCore(t, (options, index) => {
    if (index !== 1) return realSpawn(executable, ["serve"], options);
    return fakeCore(`
      import { createInterface } from "node:readline";
      for await (const line of createInterface({ input: process.stdin })) {
        const { op } = JSON.parse(line);
        console.error("old diagnostic\\n" + "x".repeat(8192) + "\\nfinal diagnostic (" + op + ")");
        process.exitCode = 2;
        break;
      }
      process.stdin.destroy();
    `, options);
  });
  const host = await activate();
  try {
    children[0].child.kill("SIGKILL");
    await children[0].closed;
    await assert.rejects(host.operations.apply({}), error => {
      assert.match(error.message, /core exited/i);
      assert.match(error.message, /final diagnostic \(ping\)/);
      assert.doesNotMatch(error.message, /old diagnostic/);
      assert.ok(error.message.length < 4500);
      return true;
    });
    assert.equal(children.length, 2, "a failed ping does not spawn again in the same call");
    assert.equal(host.status().available, false);
    assert.equal((await host.operations.ping()).ok, true);
    assert.equal(children.length, 3);
    children[2].child.kill("SIGKILL");
    await children[2].closed;
  } finally {
    await host.dispose();
  }
  await assert.rejects(host.operations.ping(), /stopping|unavailable/);
  assert.equal(children.length, 3);
  assert.ok(children.every(({ child }) => !processAlive(child.pid)));
});
