import assert from 'node:assert/strict';
import test from 'node:test';
import { clippy, compare, dependencies, screen } from './lint.mjs';

function rules(scan, file, source) {
  const result = [];
  scan(file, source, (_, rule) => result.push(rule));
  return result;
}

test('screen calls include interpolation, React aliases and optional calls, not text', () => {
  const source = [
    'import { useEffect as watch } from "react";',
    '// useEffect(); require("fs")',
    '/* window.litzio.invoke(); */ const s = "setTimeout()";',
    "const t = 'requestAnimationFrame()'; const p = /process/;",
    'const m = "`setInterval()`"; const n = ["Buffer"];',
    '`useEffect() ${`${React.useLayoutEffect()}`}`;',
    'watch /* run */ (); window?.setTimeout?.(f);',
    'setInterval(f); window["requestAnimationFrame"](f);',
  ].join('\n');
  assert.deepEqual(rules(screen, 'plugin/view.jsx', source),
    ['useLayoutEffect', 'useEffect', 'setTimeout', 'setInterval', 'requestAnimationFrame'].map(name => 'lifecycle/' + name));
});

test('only screen entries can call Host APIs directly, Node stays in host.mjs', () => {
  const source = 'invoke(); props.pickPath?.(); openScreen(); adapter.openScreen(); adapter.setUnsaved?.();';
  assert.deepEqual(rules(screen, 'plugin/view.jsx', source), ['litzio', 'litzio', 'litzio']);
  assert.deepEqual(rules(screen, 'plugin/step-screen.jsx', source), []);
  assert.deepEqual(rules(screen, 'plugin/other-screen.jsx', 'import "@litzio/sdk"; window.litzio;'), ['litzio', 'litzio']);
  for (const code of ['import fs from "fs";', 'import("node:path")', 'require("os")', 'process.env', 'Buffer.from(s)']) {
    assert.deepEqual(rules(screen, 'plugin/screen.jsx', code), ['node']);
  }
});

test('count cross-module paths, including grouped imports and production code after tests', () => {
  const source = [
    'use crate::{solver, waves::{self, Channel}, circuit::Error};',
    '// crate::layout',
    'let s = r#"crate::layout and "crate::waves""#;',
    '#[cfg(test)] mod tests { fn f() { crate::layout::f() } }',
    '#[test] fn example() { crate::waves::f() }',
    'fn g() { crate::solver::f(); super::super::layout::g() }',
  ].join('\n');
  const root = 'crates/litzsim-core/src/circuit/';
  assert.deepEqual(rules(dependencies, root + 'part.rs', source),
    ['dependency/solver', 'dependency/waves', 'dependency/solver', 'dependency/layout']);
  assert.deepEqual(rules(dependencies, root + 'tests.rs', source), []);
  assert.deepEqual(rules(dependencies, root + 'other.rs', '#![cfg(test)]\n' + source), []);
});

test('Clippy filters unrelated diagnostics and normalizes Windows input paths', () => {
  const input = 'crates/litzsim-core/src/circuit/mod.rs';
  const diagnostic = (code, file_name = input) => JSON.stringify({ message: {
    code: { code }, spans: [{ is_primary: true, file_name, line_start: 42 }],
  } });
  const results = [];
  clippy([
    diagnostic('clippy::unwrap_used', input.replaceAll('/', '\\')),
    diagnostic('clippy::indexing_slicing'), diagnostic('clippy::indexing_slicing', 'xtask/src/main.rs'),
    diagnostic('clippy::let_underscore_must_use'), diagnostic('unused_must_use'), diagnostic('dead_code'),
  ].join('\n'), (...args) => results.push(args));
  assert.deepEqual(results, ['unwrap_used', 'indexing_slicing', 'let_underscore_must_use', 'unused_must_use']
    .map(rule => [input, rule, 42]));
});

test('counts cannot move to another file or leave room after a reduction', () => {
  const expected = { 'old.js': { 'lifecycle/useEffect': 2 } };
  const actual = { 'old.js': { 'lifecycle/useEffect': [1] }, 'new.js': { 'lifecycle/useEffect': [2] } };
  const [lower, higher] = compare(expected, actual);
  assert.match(lower, /old.js.*useEffect.*2 → 1.*lint-counts.json.*1으로/);
  assert.match(higher, /new.js:2.*useEffect.*0 → 1.*watchCircuitRevision/);
  assert.match(compare(expected, {})[0], /2 → 0.*삭제/);
  assert.deepEqual(compare({ 'old.js': { 'lifecycle/useEffect': 1 } }, { 'old.js': actual['old.js'] }), []);
});
