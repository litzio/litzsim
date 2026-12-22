import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { createInterface } from "node:readline";
import { after, before } from "node:test";
import { fileURLToPath } from "node:url";
import { circuitStates } from "./circuit-state.js";
import { coreTestTemp } from "./core-test-temp.mjs";

export const root = fileURLToPath(new URL("..", import.meta.url));
const executable = ["litzsim.exe", "litzsim"].map(name => `${root}target/release/${name}`).find(existsSync);
let core;
let lines;
let closed;
let temp;

before(() => {
  assert.ok(executable, "build the core first: cargo build --release");
  temp = coreTestTemp();
  core = spawn(executable, ["serve"], { stdio: ["pipe", "pipe", "inherit"], env: temp.env() });
  closed = once(core, "close");
  lines = createInterface({ input: core.stdout })[Symbol.asyncIterator]();
});
after(async () => {
  try {
    if (core) {
      core.stdin.end();
      await closed;
    }
  } finally {
    temp?.remove();
  }
});

export async function send(op, payload = {}) {
  core.stdin.write(JSON.stringify({ ...payload, op }) + "\n");
  return JSON.parse((await lines.next()).value);
}

export async function call(op, payload = {}) {
  const response = await send(op, payload);
  assert.equal(response.ok, true, JSON.stringify(response.error));
  return response;
}

export async function apply(sheet, ops) {
  const response = await call("apply", { document: sheet.document, expectedRevision: sheet.revision, ops });
  return { document: response.document, revision: response.layout.revision, layout: response.layout };
}

export function memoryStorage() {
  const kept = new Map();
  return {
    kept, get: async key => kept.get(key), set: async (key, value) => { kept.set(key, structuredClone(value)); },
    delete: async key => { kept.delete(key); },
  };
}

/**
 * The plugin host's per-circuit state operations as a screen's `adapter.call` reaches them.
 * A new call on the same storage is a restarted Host: it remembers only what was stored.
 */
export function stateCall(storage = memoryStorage()) {
  const states = circuitStates(storage);
  const operations = {
    readWaveView: async ({ file }) => ({ view: await states.readView(file) }),
    saveWaveView: async ({ file, view }) => ({ stored: await states.saveView(file, view) }),
    moveWaveView: async ({ from, to }) => { await states.move(from, to); return {}; },
    readCircuitResult: async ({ file }) => ({ result: await states.readResult(file) }),
    saveCircuitResult: async ({ result }) => ({ stored: await states.saveResult(result) }),
  };
  return Object.assign((operation, input) => operations[operation](input), { states, storage });
}
