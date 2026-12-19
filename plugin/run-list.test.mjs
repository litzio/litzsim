import assert from "node:assert/strict";
import path from "node:path";
import { test } from "node:test";
import { runCommands } from "./editor-commands.js";
import { waveformOpens } from "./host.mjs";
import { openCircuitWaveform } from "./rules.js";
import { runListReader } from "./run-progress.js";

function screen() {
  const requests = [], listings = [];
  const adapter = {
    call(op, { file }) {
      assert.equal(op, "runs");
      assert.equal(file, "buck.litzsim");
      const request = Promise.withResolvers();
      requests.push(request);
      return request.promise;
    },
  };
  return { ...runListReader(adapter, "buck.litzsim", item => listings.push(item)), requests, listings };
}

test("progress and repeated focus during a scan request only the latest list, even after failure", async () => {
  const { read, cancel, requests, listings } = screen();
  const first = read("1");
  cancel();
  read("2");
  cancel();
  read("done");
  read("done");
  assert.equal(requests.length, 1);
  requests[0].reject(Error("superseded"));
  await first;
  assert.deepEqual(listings, []);
  assert.equal(requests.length, 2);
  requests[1].resolve({ runs: [{ runId: "last" }] });
  await requests[1].promise;
  assert.equal(listings.length, 1);
  assert.equal(listings[0].key, "done");
  assert.ok(listings[0].runs.has("last"));

  const focus = read("done");
  read("done");
  cancel();
  requests[2].resolve({ runs: [] });
  await focus;
  assert.equal(requests.length, 3);
  assert.equal(listings.length, 1);
});

test("manual opens recheck immediately, supersede queued focus and honor only the last click", async () => {
  const { read, requests, listings } = screen();
  const focus = read("done");
  read("done");
  const opened = [];
  const click = id => read("done", runs => { if (runs.has(id)) opened.push(id); });
  const first = click("first");
  const last = click("last");
  assert.equal(requests.length, 3);
  requests[0].resolve({ runs: [] });
  await focus;
  assert.equal(requests.length, 3);
  requests[2].resolve({ runs: [{ runId: "last" }] });
  await last;
  requests[1].resolve({ runs: [{ runId: "first" }] });
  await first;
  assert.deepEqual(opened, ["last"]);
  assert.equal(listings.length, 1);
  assert.ok(listings[0].runs.has("last"));
});

test("focus refresh preserves one click but never restores a run missing from the latest list", async () => {
  for (const focusFirst of [true, false]) {
    for (const kept of [true, false]) {
      const { read, requests, listings } = screen();
      const opened = [];
      const runs = [{ runId: "1" }];
      const click = read("done", list => { if (list.has("1")) opened.push("1"); });
      const focus = read("done");
      assert.equal(requests.length, 2);
      for (const i of focusFirst ? [1, 0] : [0, 1]) {
        requests[i].resolve({ runs: i && !kept ? [] : runs });
        await requests[i].promise;
      }
      await Promise.all([click, focus]);
      assert.deepEqual(opened, kept ? ["1"] : []);
      assert.equal(listings.at(-1).runs.has("1"), kept);
    }
  }
});

test("progress and completion can finish a pending click with only the latest list", async () => {
  for (const kept of [true, false]) {
    const { read, requests, listings } = screen();
    const opened = [];
    const runs = [{ runId: "1" }];
    const click = read({ resultId: "A", revision: 1 }, () => opened.push("1"), list => list.has("1"));
    const progress = read({ resultId: "A", revision: 2 });
    const done = { resultId: "A", revision: "done" };
    read(done);
    read(done);
    assert.equal(requests.length, 2);
    requests[1].resolve({ runs });
    await progress;
    assert.equal(requests.length, 3);
    assert.deepEqual(listings, []);
    requests[2].resolve({ runs: kept ? runs : [] });
    await requests[2].promise;
    requests[0].resolve({ runs });
    await click;
    assert.deepEqual(opened, kept ? ["1"] : []);
    assert.equal(listings.length, 1);
    assert.equal(listings[0].key, done);
    assert.equal(listings[0].runs.has("1"), kept);
  }
});

test("the original preparation survives progress and completion only while its source is current", async () => {
  const file = path.resolve("buck.litzsim");
  for (const stage of ["delivery", "reply"]) {
    for (const change of ["kept", "pruned", "replaced", "disabled", "unmounted"]) {
      const { read, requests, cancel } = screen();
      const detach = () => cancel({ keepSelection: true });
      const broker = waveformOpens();
      const started = Promise.withResolvers(), resume = Promise.withResolvers();
      const prepared = [], opened = [];
      const adapter = {
        async call(op, input) {
          if (op === "clearWaveformOpen") return broker.clear(input);
          assert.equal(op, "prepareWaveformOpen");
          prepared.push(input.runId);
          started.resolve();
          if (stage === "delivery") await resume.promise;
          const reply = broker.prepare(input);
          if (stage === "reply") await resume.promise;
          return reply;
        },
        async openScreen(target) { opened.push(broker.read({ file: target }).selection.runId); return true; },
      };
      const runs = [{ runId: "1" }];
      const click = read({ resultId: "A", revision: 1 }, (_, selection) =>
        openCircuitWaveform(adapter, file, "1", undefined, selection), list => list.has("1"));
      requests[0].resolve({ runs });
      await started.promise;
      detach();
      const progress = read({ resultId: "A", revision: 2 });
      requests[1].resolve({ runs });
      await progress;
      detach();
      const done = read({ resultId: change === "replaced" ? "B" : "A", revision: "done" });
      requests[2].resolve({ runs: change === "pruned" ? [] : runs });
      await done;
      if (change === "unmounted") detach();
      if (change === "disabled") {
        cancel();
        const restored = read({ resultId: "A", revision: "done" });
        requests[3].resolve({ runs });
        await restored;
      }
      resume.resolve();
      await click;
      assert.deepEqual(prepared, ["1"]);
      assert.deepEqual(opened, change === "kept" ? ["1"] : [], stage + " " + change);
      if (change !== "kept") assert.equal(broker.read({ file }).selection, null);
    }
  }
});

test("a prepared tab waits for the latest outstanding list before opening its run", async t => {
  const file = path.resolve("buck.litzsim");
  let now = 0;
  t.mock.method(Date, "now", () => now);
  for (const change of ["kept", "expired", "pruned", "failed", "unmounted", "replaced", "next", "focus"]) {
    const { read, requests, listings, cancel } = screen();
    const broker = waveformOpens();
    const prepared = Promise.withResolvers(), resume = Promise.withResolvers();
    const opened = [], cleared = [];
    const adapter = {
      async call(op, input) {
        if (op === "clearWaveformOpen") {
          cleared.push(input.token);
          return broker.clear(input);
        }
        assert.equal(op, "prepareWaveformOpen");
        const reply = broker.prepare(input);
        prepared.resolve();
        await resume.promise;
        return reply;
      },
      async openScreen() { opened.push(broker.read({ file }).selection?.runId); return true; },
    };
    const runs = [{ runId: "1" }, { runId: "2" }];
    const key = { resultId: "A", revision: 1 };
    const click = id => read(key, (_, selection) =>
      openCircuitWaveform(adapter, file, id, undefined, selection), list => list.has(id));
    const first = click("1");
    requests[0].resolve({ runs });
    await prepared.promise;
    const progress = read({ ...key, revision: 2 });
    resume.resolve();
    await new Promise(setImmediate);
    assert.deepEqual(opened, []);
    assert.deepEqual(cleared, []);

    cancel({ keepSelection: true });
    const done = { resultId: change === "replaced" ? "B" : "A", revision: "done" };
    read(done);
    read(done);
    assert.equal(requests.length, 2);
    requests[1].reject(Error("superseded"));
    await progress;
    assert.equal(requests.length, 3);
    assert.deepEqual(opened, []);
    assert.deepEqual(cleared, []);
    if (change === "kept") now += 29_999;
    if (change === "expired") now += 30_000;
    if (change === "unmounted") cancel({ keepSelection: true });
    if (change === "next") {
      const last = click("2");
      requests[3].resolve({ runs });
      await last;
    }
    if (change === "failed") requests[2].reject(Error("latest"));
    else requests[2].resolve({ runs: change === "pruned" ? runs.slice(1) : runs });
    if (change === "focus") {
      // Focus can request another check between a successful read and the tab opening.
      await requests[2].promise;
      read(done);
      await new Promise(setImmediate);
      assert.deepEqual(opened, []);
      requests[3].resolve({ runs: [] });
    }
    await first;
    assert.deepEqual(opened, change === "kept" ? ["1"] : change === "next" ? ["2"] : [], change);
    assert.deepEqual(cleared, change === "kept" ? [] : [1], change);
    assert.equal(requests.length, change === "next" || change === "focus" ? 4 : 3);
    if (change === "failed") assert.equal(listings.at(-1).error.message, "latest");
  }
});

test("a delayed prepare cannot replace a later selection before or after its tab reads it", async () => {
  const file = path.resolve("buck.litzsim");
  const alias = file.toUpperCase().replaceAll("\\", "/");
  for (const consumed of [false, true]) {
    const broker = waveformOpens();
    const prepared = Promise.withResolvers(), resume = Promise.withResolvers();
    const displayed = [];
    let duringDelivery;
    broker.read({ file });
    const adapter = {
      async call(op, input) {
        if (op === "clearWaveformOpen") return broker.clear(input);
        assert.equal(op, "prepareWaveformOpen");
        if (input.runId === "1") {
          prepared.resolve();
          await resume.promise;
        }
        const admission = broker.prepare(input);
        if (input.runId === "1") duringDelivery = broker.read({ file }).selection;
        return admission;
      },
      async openScreen(target) { displayed.push(target); return true; },
    };
    const { read, requests } = screen();
    function click(id) {
      const result = read("done", (runs, selection) =>
        openCircuitWaveform(adapter, id === "1" ? alias : file, id, undefined, selection));
      requests.at(-1).resolve({ runs: [{ runId: id }] });
      return result;
    }
    const first = click("1");
    await prepared.promise;
    await click("2");
    const { selection } = broker.read({ file });
    assert.equal(selection.runId, "2");
    if (consumed) broker.clear(selection);
    resume.resolve();
    await first;
    assert.deepEqual(duringDelivery, consumed ? null : selection);
    assert.deepEqual(broker.read({ file: alias }).selection, consumed ? null : selection);
    assert.deepEqual(displayed, [file]);
  }
});

test("a stale sweep open cannot retry an alias or clear another tab's token", async () => {
  const file = path.resolve("buck.litzsim"), alias = file.toUpperCase();
  const broker = waveformOpens();
  broker.read({ file });
  const fallback = Promise.withResolvers(), started = Promise.withResolvers();
  const displayed = [], errors = [];
  const adapter = {
    async call(op, input) {
      if (op === "clearWaveformOpen") return broker.clear(input);
      assert.equal(op, "prepareWaveformOpen");
      return broker.prepare(input);
    },
    async openScreen(target) {
      displayed.push(target);
      started.resolve();
      return fallback.promise;
    },
  };
  const { showWaveform } = runCommands({ adapter, setError: error => errors.push(error) });
  const { read, requests, cancel } = screen();
  const click = read("done", (_, selection) => showWaveform(alias, "1", undefined, selection));
  requests[0].resolve({ runs: [{ runId: "1" }] });
  await started.promise;
  cancel();
  const next = broker.prepare({ file, runId: "2" });
  fallback.resolve(false);
  await click;
  assert.deepEqual(displayed, [file]);
  assert.deepEqual(errors, []);
  assert.equal(broker.read({ file }).selection.token, next.token);
});
