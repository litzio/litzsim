import assert from "node:assert/strict";
import { test } from "node:test";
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
