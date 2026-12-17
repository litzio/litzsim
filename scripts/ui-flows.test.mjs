import assert from "node:assert/strict";
import { statSync } from "node:fs";
import test from "node:test";
import { affectedFlows, flows } from "./ui-flows.mjs";

test("each UI flow names its feature, outcome and existing plugin files", () => {
  assert.ok(flows.size);
  for (const [id, flow] of flows) {
    assert.match(id, /^[a-zA-Z][\w-]*$/);
    assert.equal(typeof flow.run, "function", id);
    assert.ok(flow.feature.trim() && flow.expected.trim(), id);
    assert.ok(Array.isArray(flow.files) && flow.files.length, id);
    for (const file of flow.files) {
      assert.match(file, /^plugin\/(?:[\w-]+\/)*[\w.-]+$/, id);
      assert.ok(statSync(new URL("../" + file, import.meta.url)).isFile(), id + ": " + file);
    }
  }
});

test("changed files select every matching flow once and report gaps", () => {
  const { selected, uncovered } = affectedFlows(["plugin/editor.jsx", "plugin/measurement-view.jsx", "plugin/unmapped.jsx"]);
  assert.ok(selected.includes("recording") && selected.includes("quickInsert"));
  assert.equal(new Set(selected).size, selected.length);
  assert.deepEqual([...uncovered], ["plugin/unmapped.jsx"]);
  assert.ok(!affectedFlows(["plugin/measurement-view.jsx"]).selected.includes("quickInsert"));
});
