import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { createInterface } from "node:readline";
import { after, before } from "node:test";
import { fileURLToPath } from "node:url";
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

// Run the screen's JSX-free functions in isolation.
export function sourceFunction(source, name) {
  const head = new RegExp(`^ *(?:async )?function ${name}\\(`, "m").exec(source);
  assert.ok(head, name);
  const body = source.slice(head.index);
  const indent = /^ */.exec(body)[0];
  const end = new RegExp(`^${indent}}$`, "m").exec(body);
  assert.ok(end, name);
  return body.slice(0, end.index + end[0].length);
}

export function memoryStorage() {
  const kept = new Map();
  return { kept, get: async key => kept.get(key), set: async (key, value) => { kept.set(key, structuredClone(value)); } };
}
